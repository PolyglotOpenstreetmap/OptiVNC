use std::sync::Arc;

use russh::client;
use russh::keys::PublicKeyOrCertificate;

pub use russh::keys::PublicKey;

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
            client_id: client_id.into(),
            host_key_policy,
        }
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
    /// Open ONE TCP connection and try each candidate password on it in turn,
    /// stopping at the first that authenticates. The session carries the
    /// password that worked ([`Self::working_password`]) so the caller can
    /// offer to remember it.
    ///
    /// Crucially this only ever *connects* once — every password is tried as
    /// an additional auth attempt on the same session (well within SSH's
    /// default MaxAuthTries of 6). Repeated *connections* are what trip
    /// firewall rate-limits / fail2ban, so we deliberately never reconnect: if
    /// the server drops the session mid-way (returns an auth error rather than
    /// a plain rejection), we stop and surface that instead of hammering it
    /// again.
    pub async fn connect(opts: SshConnectOptions) -> Result<Self, String> {
        if opts.passwords.is_empty() {
            return Err("No password to try".to_string());
        }
        let config = Arc::new(client::Config {
            client_id: russh::SshId::Standard(opts.client_id.into()),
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
        Err("Credentials rejected by server".to_string())
    }

    /// The password that authenticated.
    pub fn working_password(&self) -> &str {
        &self.working_password
    }
}
