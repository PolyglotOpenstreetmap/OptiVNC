use std::sync::Arc;
use std::time::Duration;

use russh::client;
use russh::keys::{HashAlg, PrivateKeyWithHashAlg, PublicKeyOrCertificate};

pub use russh::keys::PublicKey;

use crate::SshKey;

/// A server that has not answered for four of these is given up, so that a
/// transfer over a dead link ends.
pub(crate) const KEEPALIVE_INTERVAL: Duration =
    if cfg!(test) { Duration::from_millis(300) } else { Duration::from_secs(15) };

/// Decides whether a server's host key is trusted.
///
/// There is no default: every caller of [`SshConnectOptions::new`] states
/// its policy.
pub trait HostKeyPolicy: Send + Sync + 'static {
    /// `host`/`port` are the address that was dialled.
    fn check(&self, host: &str, port: u16, key: &PublicKey) -> bool;
}

/// Accept any host key: no verification, so an impersonating server receives
/// the password. Only for links where that risk is accepted.
pub struct AcceptAllHostKeys;

impl HostKeyPolicy for AcceptAllHostKeys {
    fn check(&self, _host: &str, _port: u16, _key: &PublicKey) -> bool {
        true
    }
}

/// russh client handler that defers host-key decisions to a [`HostKeyPolicy`].
pub struct ClientHandler {
    host: String,
    port: u16,
    policy: Arc<dyn HostKeyPolicy>,
}

impl client::Handler for ClientHandler {
    type Error = russh::Error;

    /// A server may present an OpenSSH host certificate instead of a bare key.
    /// Every [`HostKeyPolicy`] here pins or accepts a specific key and trusts
    /// no certificate authority, so a certificate is judged by the key inside
    /// it; its CA signature is deliberately ignored. That is sound because
    /// russh has already verified the key-exchange signature with that same
    /// key, so the server has proven it holds it: a pin matches exactly as it
    /// would for a bare key, and nothing is trusted on a CA's word.
    async fn check_server_key(
        &mut self,
        server_key: &PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        Ok(self
            .policy
            .check(&self.host, self.port, &server_key.public_key()))
    }
}

/// Everything needed to open a session. Plain data, no application policy.
pub struct SshConnectOptions {
    pub host: String,
    pub port: u16,
    pub username: String,
    /// Candidate passwords, tried in the given order on ONE connection.
    pub passwords: Vec<String>,
    /// Tried before the passwords.
    pub key: Option<SshKey>,
    /// SSH identification string, e.g. `"SSH-2.0-MyApp_1.2"`.
    pub client_id: String,
    pub host_key_policy: Arc<dyn HostKeyPolicy>,
}

impl SshConnectOptions {
    pub fn new(
        host: impl Into<String>,
        port: u16,
        username: impl Into<String>,
        passwords: Vec<String>,
        client_id: impl Into<String>,
        host_key_policy: Arc<dyn HostKeyPolicy>,
    ) -> Self {
        Self {
            host: host.into(),
            port,
            username: username.into(),
            passwords,
            key: None,
            client_id: client_id.into(),
            host_key_policy,
        }
    }

    pub fn with_key(mut self, key: Option<SshKey>) -> Self {
        self.key = key;
        self
    }

    pub fn with_host_key_policy(mut self, policy: Arc<dyn HostKeyPolicy>) -> Self {
        self.host_key_policy = policy;
        self
    }
}

/// An authenticated SSH connection. Owns no runtime: it lives on whichever
/// Tokio runtime was current when [`SshSession::connect`] ran, and must be
/// used (and dropped) while that runtime is alive.
pub struct SshSession {
    pub(crate) handle: client::Handle<ClientHandler>,
    working_password: String,
}

impl SshSession {
    /// Open ONE TCP connection and try the key, if there is one, and then each
    /// candidate password on it in turn,
    /// stopping at the first that authenticates. The session carries the
    /// password that worked ([`Self::working_password`]) so the caller can
    /// offer to remember it.
    ///
    /// A server may also ask for the key *and* a password.
    ///
    /// Crucially this only ever *connects* once — every password is tried as
    /// an additional auth attempt on the same session (well within SSH's
    /// default MaxAuthTries of 6). Repeated *connections* are what trip
    /// firewall rate-limits / fail2ban, so we deliberately never reconnect: if
    /// the server drops the session mid-way (returns an auth error rather than
    /// a plain rejection), we stop and surface that instead of hammering it
    /// again.
    pub async fn connect(opts: SshConnectOptions) -> Result<Self, String> {
        if opts.passwords.is_empty() && opts.key.is_none() {
            return Err("No password or key to try".to_string());
        }
        let config = Arc::new(client::Config {
            client_id: russh::SshId::Standard(opts.client_id.into()),
            keepalive_interval: Some(KEEPALIVE_INTERVAL),
            ..client::Config::default()
        });
        let handler = ClientHandler {
            host: opts.host.clone(),
            port: opts.port,
            policy: opts.host_key_policy.clone(),
        };
        let mut handle = client::connect(config, (opts.host.as_str(), opts.port), handler)
            .await
            .map_err(|e| format!("Connect to {}:{} failed: {}", opts.host, opts.port, e))?;
        let mut key_accepted = false;
        if let Some(key) = &opts.key {
            let key = Arc::new(key.private());
            // RSA signatures come in several kinds; SHA-1 ones are refused by
            // current servers. A server that does not say knows at least SHA-256.
            let hash = if key.algorithm().is_rsa() {
                handle
                    .best_supported_rsa_hash()
                    .await
                    .map_err(|e| format!("Authentication failed: {e}"))?
                    .unwrap_or(Some(HashAlg::Sha256))
            } else {
                None
            };
            match handle
                .authenticate_publickey(&opts.username, PrivateKeyWithHashAlg::new(key, hash))
                .await
            {
                Ok(result) if result.success() => {
                    return Ok(Self {
                        handle,
                        working_password: String::new(),
                    });
                }
                Ok(client::AuthResult::Failure {
                    partial_success, ..
                }) => key_accepted = partial_success,
                Ok(client::AuthResult::Success) => {}
                Err(e) => return Err(format!("Authentication failed: {e}")),
            }
        }
        for password in &opts.passwords {
            match handle.authenticate_password(&opts.username, password).await {
                Ok(result) if result.success() => {
                    return Ok(Self {
                        handle,
                        working_password: password.clone(),
                    });
                }
                // Password rejected but the session is still alive — try the next.
                Ok(_) => {}
                // The session itself failed (server closed it, protocol error) —
                // don't reconnect; report it.
                Err(e) => return Err(format!("Authentication failed: {}", e)),
            }
        }
        Err(match (&opts.key, opts.passwords.is_empty()) {
            (Some(_), true) if key_accepted => {
                "The server accepted the key but also wants a password"
            }
            (Some(_), false) if key_accepted => "The server accepted the key but not the password",
            (Some(_), true) => "The server does not accept this key for this user",
            (Some(_), false) => "The server accepted neither the key nor the password",
            (None, _) => "Credentials rejected by server",
        }
        .to_string())
    }

    /// The password that authenticated; empty after a login with a key alone.
    pub fn working_password(&self) -> &str {
        &self.working_password
    }
}
