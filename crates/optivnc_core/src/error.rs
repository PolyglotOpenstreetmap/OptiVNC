use thiserror::Error;

#[derive(Debug, Error)]
pub enum VncError {
    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),
    #[error("Protocol error: {0}")]
    Protocol(String),
    #[error("Authentication failed: {0}")]
    AuthFailed(String),
    #[error("The server only offers login types OptiVNC does not support (first: {0})")]
    UnsupportedSecurity(u8),
    #[error("Unsupported encoding: {0}")]
    UnsupportedEncoding(i32),
    #[error("Decode error (encoding {encoding}): {message}")]
    DecodeError { encoding: i32, message: String },
    #[error("TLS error: {0}")]
    TlsError(String),
    /// The server's TLS certificate differs from the pinned one. Never retried
    /// without encryption: that would hand an interceptor a downgrade.
    #[error("{}", certificate_message(target, stored, presented))]
    CertificateChanged {
        target: String,
        /// SHA-256 (hex) of the certificate pinned earlier, or
        /// [`STORE_UNAVAILABLE`](crate::vnc::STORE_UNAVAILABLE).
        stored: String,
        /// SHA-256 (hex) of the certificate the server presented now.
        presented: String,
    },
    #[error("Connection closed unexpectedly")]
    ConnectionClosed,
    #[error("Timeout waiting for {0}")]
    Timeout(String),
}

fn certificate_message(target: &str, stored: &str, presented: &str) -> String {
    if stored == crate::vnc::STORE_UNAVAILABLE {
        format!(
            "The saved certificate of {target} cannot be read, so the server cannot be \
             recognised. It presented {presented}"
        )
    } else {
        format!("Certificate for {target} changed (pinned {stored}, server presented {presented})")
    }
}

pub type Result<T> = std::result::Result<T, VncError>;
