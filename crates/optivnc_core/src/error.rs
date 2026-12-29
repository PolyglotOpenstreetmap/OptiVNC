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
    #[error("Certificate for {target} changed (pinned {stored}, server presented {presented})")]
    CertificateChanged {
        target: String,
        /// SHA-256 (hex) of the certificate pinned earlier.
        stored: String,
        /// SHA-256 (hex) of the certificate the server presented now.
        presented: String,
    },
    #[error("Connection closed unexpectedly")]
    ConnectionClosed,
    #[error("Timeout waiting for {0}")]
    Timeout(String),
}

pub type Result<T> = std::result::Result<T, VncError>;
