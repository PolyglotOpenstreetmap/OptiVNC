use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use flutter_rust_bridge::frb;
use tokio::sync::Mutex as AsyncMutex;
use optivnc_ssh::{HashAlg, HostKeyPolicy, PublicKey, SftpConnection, SshConnectOptions};

const CLIENT_ID: &str = concat!("SSH-2.0-OptiVNC_", env!("CARGO_PKG_VERSION"));

/// An SFTP failure reported to Dart.
#[derive(Debug)]
pub enum SftpFfiError {
    InvalidArgument {
        message: String,
    },
    /// Compare `presented` with a trusted source before retrying with a pin.
    HostKeyUnknown {
        presented: String,
    },
    /// Abort the connection and investigate the mismatch before replacing a pin.
    HostKeyChanged {
        pinned: String,
        presented: String,
    },
    SessionClosed,
    OperationFailed {
        message: String,
    },
}

impl From<String> for SftpFfiError {
    fn from(message: String) -> Self {
        Self::OperationFailed { message }
    }
}

/// Metadata reported by the remote server.
pub struct SftpFileEntry {
    pub name: String,
    pub size: u64,
    pub is_directory: bool,
    /// Unix epoch seconds, when supplied by the server.
    pub modified_at: Option<u32>,
}

struct PinCheck {
    expected: Option<String>,
    rejected: Mutex<Option<String>>,
}

impl HostKeyPolicy for PinCheck {
    fn check(&self, _host: &str, _port: u16, key: &PublicKey) -> bool {
        let presented = key.fingerprint(HashAlg::Sha256).to_string();
        if self.expected.as_ref() == Some(&presented) {
            return true;
        }
        if let Ok(mut rejected) = self.rejected.lock() {
            *rejected = Some(presented);
        }
        false
    }
}

/// A connected SFTP client. Operations on a handle run one at a time.
#[frb(opaque)]
pub struct SftpSession {
    connection: AsyncMutex<Option<SftpConnection>>,
}

impl SftpSession {
    /// With no known pin, pass `None` to discover the fingerprint without
    /// authenticating. Store an approved fingerprint by host and port and
    /// provide it on every subsequent connection.
    pub async fn connect(
        host: String,
        port: u16,
        username: String,
        password: String,
        pinned_fingerprint: Option<String>,
    ) -> Result<Self, SftpFfiError> {
        if host.trim().is_empty() || username.trim().is_empty() || port == 0 {
            return Err(SftpFfiError::InvalidArgument {
                message: "Enter a host, username and nonzero SSH port".into(),
            });
        }
        let policy = Arc::new(PinCheck {
            expected: pinned_fingerprint,
            rejected: Mutex::new(None),
        });
        let options =
            SshConnectOptions::new(host.trim(), port, username, vec![password], CLIENT_ID)
                .with_host_key_policy(policy.clone());
        let result =
            tokio::time::timeout(Duration::from_secs(30), SftpConnection::connect(options)).await;
        if let Some(presented) = policy.rejected.lock().ok().and_then(|mut key| key.take()) {
            return Err(match policy.expected.as_ref() {
                None => SftpFfiError::HostKeyUnknown { presented },
                Some(pinned) => SftpFfiError::HostKeyChanged {
                    pinned: pinned.clone(),
                    presented,
                },
            });
        }
        let connection = result.map_err(|_| SftpFfiError::OperationFailed {
            message: "Timed out connecting to the SFTP server".into(),
        })??;
        Ok(Self {
            connection: AsyncMutex::new(Some(connection)),
        })
    }

    async fn connected(
        &self,
    ) -> Result<tokio::sync::MappedMutexGuard<'_, SftpConnection>, SftpFfiError> {
        let guard = self.connection.lock().await;
        tokio::sync::MutexGuard::try_map(guard, Option::as_mut)
            .map_err(|_| SftpFfiError::SessionClosed)
    }

    pub async fn list_dir(&self, remote_path: String) -> Result<Vec<SftpFileEntry>, SftpFfiError> {
        let entries = self
            .connected()
            .await?
            .files()
            .list_dir(&remote_path)
            .await?;
        Ok(entries
            .into_iter()
            .map(|entry| SftpFileEntry {
                name: entry.name,
                size: entry.size,
                is_directory: entry.is_dir,
                modified_at: entry.mtime,
            })
            .collect())
    }

    /// Upload from a local filesystem path, creating or replacing the remote file.
    pub async fn upload_file(
        &self,
        local_path: String,
        remote_path: String,
    ) -> Result<u64, SftpFfiError> {
        Ok(self
            .connected()
            .await?
            .files()
            .upload_file_streamed(Path::new(&local_path), &remote_path)
            .await?)
    }

    /// Download to a new local file; an existing destination is left intact.
    pub async fn download_file(
        &self,
        remote_path: String,
        local_path: String,
    ) -> Result<u64, SftpFfiError> {
        Ok(self
            .connected()
            .await?
            .files()
            .download_new_file(&remote_path, Path::new(&local_path))
            .await?)
    }

    pub async fn create_dir(&self, remote_path: String) -> Result<(), SftpFfiError> {
        Ok(self
            .connected()
            .await?
            .files()
            .create_dir(&remote_path)
            .await?)
    }

    pub async fn remove_file(&self, remote_path: String) -> Result<(), SftpFfiError> {
        Ok(self
            .connected()
            .await?
            .files()
            .remove_file(&remote_path)
            .await?)
    }

    /// Remove an empty remote directory.
    pub async fn remove_dir(&self, remote_path: String) -> Result<(), SftpFfiError> {
        Ok(self
            .connected()
            .await?
            .files()
            .remove_dir(&remote_path)
            .await?)
    }

    /// Close the connection. Calls made after closing report `SessionClosed`.
    pub async fn disconnect(&self) -> Result<(), SftpFfiError> {
        let connection = self.connection.lock().await.take();
        if let Some(connection) = connection {
            tokio::time::timeout(Duration::from_secs(3), connection.disconnect())
                .await
                .map_err(|_| SftpFfiError::OperationFailed {
                    message: "Timed out closing the SFTP session".into(),
                })??;
        }
        Ok(())
    }
}
