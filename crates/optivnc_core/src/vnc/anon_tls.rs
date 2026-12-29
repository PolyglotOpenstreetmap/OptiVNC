//! TLS without a certificate, for the TLS* subtypes of VeNCrypt. It keeps
//! listeners out but does not identify the server. rustls leaves these cipher
//! suites out on purpose, so this one use goes through OpenSSL.

use super::stream::BoxedStream;
use crate::error::{Result, VncError};

pub(super) const AVAILABLE: bool = cfg!(not(windows));

/// Anonymous Diffie-Hellman with AES only; level 0 is what admits suites
/// without authentication. They ended with TLS 1.2.
#[cfg(not(windows))]
const CIPHERS: &str = "ADH-AES256-GCM-SHA384:ADH-AES128-GCM-SHA256:AECDH-AES256-SHA:\
                       AECDH-AES128-SHA:ADH-AES256-SHA256:ADH-AES128-SHA256:ADH-AES256-SHA:\
                       ADH-AES128-SHA:@SECLEVEL=0";

#[cfg(not(windows))]
pub(super) async fn connect(stream: BoxedStream) -> Result<BoxedStream> {
    use openssl::ssl::{Ssl, SslContext, SslMethod, SslVerifyMode, SslVersion};

    let setup = || {
        let mut context = SslContext::builder(SslMethod::tls_client())?;
        context.set_min_proto_version(Some(SslVersion::TLS1_2))?;
        context.set_max_proto_version(Some(SslVersion::TLS1_2))?;
        context.set_cipher_list(CIPHERS)?;
        // There is no certificate to verify.
        context.set_verify(SslVerifyMode::NONE);
        tokio_openssl::SslStream::new(Ssl::new(&context.build())?, stream)
    };
    let mut tls =
        setup().map_err(|e| VncError::TlsError(format!("cannot set up anonymous TLS: {e}")))?;
    std::pin::Pin::new(&mut tls)
        .connect()
        .await
        .map_err(|e| VncError::TlsError(format!("anonymous TLS handshake failed: {e}")))?;
    Ok(Box::new(tls))
}

#[cfg(windows)]
pub(super) async fn connect(_stream: BoxedStream) -> Result<BoxedStream> {
    Err(VncError::TlsError(
        "TLS without a certificate is not supported on Windows".into(),
    ))
}
