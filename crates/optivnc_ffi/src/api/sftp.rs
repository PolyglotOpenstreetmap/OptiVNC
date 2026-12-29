use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use flutter_rust_bridge::frb;
use tokio::sync::{Mutex as AsyncMutex, watch};
use optivnc_ssh::{
    HashAlg, HostKeyPolicy, KeyError, PublicKey, SftpConnection, SshConnectOptions, SshKey,
};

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

/// Why a private key could not be read.
#[derive(Debug, PartialEq, Eq)]
pub enum SshKeyFfiError {
    /// Ask for the passphrase and try again.
    PassphraseNeeded,
    WrongPassphrase,
    Unusable {
        message: String,
    },
}

impl From<KeyError> for SshKeyFfiError {
    fn from(error: KeyError) -> Self {
        match error {
            KeyError::PassphraseNeeded => Self::PassphraseNeeded,
            KeyError::WrongPassphrase => Self::WrongPassphrase,
            KeyError::Unusable(message) => Self::Unusable { message },
        }
    }
}

/// A key pair for logging in over SSH.
pub struct SshKeyPair {
    /// Without a passphrase: keep it in secure storage only.
    pub private_text: String,
    /// The line for the server's `authorized_keys`.
    pub public_line: String,
    pub fingerprint: String,
}

fn describe(key: &SshKey) -> Result<SshKeyPair, SshKeyFfiError> {
    let unusable = |message| SshKeyFfiError::Unusable { message };
    Ok(SshKeyPair {
        private_text: key.private_text().map_err(unusable)?,
        public_line: key.public_line().map_err(unusable)?,
        fingerprint: key.fingerprint(),
    })
}

/// Create an Ed25519 key pair.
pub fn create_ssh_key(comment: String) -> Result<SshKeyPair, SshKeyFfiError> {
    let key = SshKey::generate(&comment).map_err(|message| SshKeyFfiError::Unusable { message })?;
    describe(&key)
}

/// Read a private key file, unlocking it if it has a passphrase.
pub fn read_ssh_key(
    text: String,
    passphrase: Option<String>,
) -> Result<SshKeyPair, SshKeyFfiError> {
    describe(&SshKey::read(&text, passphrase.as_deref())?)
}

fn stored_key(text: &str) -> Result<SshKey, SftpFfiError> {
    SshKey::read(text, None).map_err(|_| SftpFfiError::InvalidArgument {
        message: "The saved SSH key cannot be read. Remove it and add it again".into(),
    })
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
    /// Set by `disconnect` to abandon the operation in progress.
    closing: watch::Sender<bool>,
}

impl SftpSession {
    /// With no known pin, pass `None` to discover the fingerprint without
    /// authenticating. Store an approved fingerprint by host and port and
    /// provide it on every subsequent connection.
    ///
    /// `private_key` is a key without a passphrase, as in `SshKeyPair`. It is
    /// tried first; the password may then be empty.
    pub async fn connect(
        host: String,
        port: u16,
        username: String,
        password: String,
        private_key: Option<String>,
        pinned_fingerprint: Option<String>,
    ) -> Result<Self, SftpFfiError> {
        if host.trim().is_empty() || username.trim().is_empty() || port == 0 {
            return Err(SftpFfiError::InvalidArgument {
                message: "Enter a host, username and nonzero SSH port".into(),
            });
        }
        let key = private_key.as_deref().map(stored_key).transpose()?;
        let passwords = if key.is_some() && password.is_empty() {
            Vec::new()
        } else {
            vec![password]
        };
        let policy = Arc::new(PinCheck {
            expected: pinned_fingerprint,
            rejected: Mutex::new(None),
        });
        let options = SshConnectOptions::new(
            host.trim(),
            port,
            username,
            passwords,
            CLIENT_ID,
            policy.clone(),
        )
        .with_key(key);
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
            closing: watch::Sender::new(false),
        })
    }

    async fn connected(
        &self,
    ) -> Result<tokio::sync::MappedMutexGuard<'_, SftpConnection>, SftpFfiError> {
        let guard = self.connection.lock().await;
        tokio::sync::MutexGuard::try_map(guard, Option::as_mut)
            .map_err(|_| SftpFfiError::SessionClosed)
    }

    /// Run `operation` unless the session is closed while it is in progress.
    async fn until_closed<T>(
        &self,
        operation: impl Future<Output = Result<T, SftpFfiError>>,
    ) -> Result<T, SftpFfiError> {
        let mut closing = self.closing.subscribe();
        tokio::select! {
            biased;
            _ = closing.wait_for(|closing| *closing) => Err(SftpFfiError::SessionClosed),
            result = operation => result,
        }
    }

    pub async fn list_dir(&self, remote_path: String) -> Result<Vec<SftpFileEntry>, SftpFfiError> {
        let entries = self
            .until_closed(async {
                Ok(self
                    .connected()
                    .await?
                    .files()
                    .list_dir(&remote_path)
                    .await?)
            })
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
        self.until_closed(async {
            Ok(self
                .connected()
                .await?
                .files()
                .upload_file_streamed(Path::new(&local_path), &remote_path)
                .await?)
        })
        .await
    }

    /// Download to a new local file; an existing destination is left intact.
    pub async fn download_file(
        &self,
        remote_path: String,
        local_path: String,
    ) -> Result<u64, SftpFfiError> {
        self.until_closed(async {
            Ok(self
                .connected()
                .await?
                .files()
                .download_new_file(&remote_path, Path::new(&local_path))
                .await?)
        })
        .await
    }

    pub async fn create_dir(&self, remote_path: String) -> Result<(), SftpFfiError> {
        self.until_closed(async {
            Ok(self
                .connected()
                .await?
                .files()
                .create_dir(&remote_path)
                .await?)
        })
        .await
    }

    pub async fn remove_file(&self, remote_path: String) -> Result<(), SftpFfiError> {
        self.until_closed(async {
            Ok(self
                .connected()
                .await?
                .files()
                .remove_file(&remote_path)
                .await?)
        })
        .await
    }

    /// Remove an empty remote directory.
    pub async fn remove_dir(&self, remote_path: String) -> Result<(), SftpFfiError> {
        self.until_closed(async {
            Ok(self
                .connected()
                .await?
                .files()
                .remove_dir(&remote_path)
                .await?)
        })
        .await
    }

    /// Allow the key to log in to this account by adding it to
    /// `.ssh/authorized_keys`. Returns whether it had to be added. Connect
    /// with the key to find out whether the server accepts it.
    pub async fn install_key(&self, private_key: String) -> Result<bool, SftpFfiError> {
        let key = stored_key(&private_key)?;
        self.until_closed(async { Ok(self.connected().await?.files().install_key(&key).await?) })
            .await
    }

    /// Close the connection, abandoning any operation in progress. That
    /// operation and every later call, including another `disconnect`, report
    /// `SessionClosed`.
    pub async fn disconnect(&self) -> Result<(), SftpFfiError> {
        self.closing.send_replace(true);
        let connection = self.connection.lock().await.take();
        let connection = connection.ok_or(SftpFfiError::SessionClosed)?;
        tokio::time::timeout(Duration::from_secs(3), connection.disconnect())
            .await
            .map_err(|_| SftpFfiError::OperationFailed {
                message: "Timed out closing the SFTP session".into(),
            })??;
        Ok(())
    }
}
