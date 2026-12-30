use thiserror::Error;

#[derive(Debug, Error)]
pub enum VncError {
    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),
    #[error("Protocol error: {0}")]
    Protocol(String),
    #[error("Authentication failed: {0}")]
    AuthFailed(String),
    /// The server turned the connection down before any login, because it is
    /// busy or blocks this client for a while: later it may not.
    #[error("The server refused the connection: {0}")]
    Refused(String),
    #[error("{}", unsupported_message(*.0))]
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

/// RealVNC offers its own, unpublished type 192 next to the others, and alone
/// for 256-bit encryption (AlwaysMaximum) and for two logins in a row.
fn unsupported_message(security_type: u8) -> String {
    if security_type == 192 {
        "The server only offers a login that works with RealVNC's own viewer. In its settings, \
         choose an encryption other than AlwaysMaximum and a single authentication method"
            .into()
    } else {
        format!(
            "The server only offers login types OptiVNC does not support (first: {security_type})"
        )
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_realvnc_only_login_says_what_to_change() {
        assert!(
            VncError::UnsupportedSecurity(192)
                .to_string()
                .contains("AlwaysMaximum")
        );
        assert!(
            VncError::UnsupportedSecurity(77)
                .to_string()
                .contains("(first: 77)")
        );
    }
}
