//! VeNCrypt (security type 19) — a widely-implemented TLS-wrapping RFB
//! protocol extension. Supported subtypes (wire values in brackets):
//!
//! - **X509Vnc** (261) / **X509None** (260): certificate TLS, with / without VNC-Auth inside.
//! - **TLSVnc** (258) / **TLSNone** (257): anonymous-DH TLS; rustls has no
//!   anonymous suites, so these will fail the handshake in practice.
//!
//! The server certificate is verified via **trust-on-first-use (TOFU)**:
//! since these subtypes have no CA chain to check against, we pin the
//! server's certificate fingerprint (SHA-256, stored in the installed `PinStore` under
//! service `optivnc_tls`, keyed by `host:port`) the first time we connect,
//! and require an exact match on every later connection. A mismatch is
//! refused outright — it means either a man-in-the-middle, or the server's
//! certificate was legitimately renewed (in which case delete the matching
//! pin to re-pin). We still perform full cryptographic signature
//! verification against the pinned cert (not just a bytes-equal check) so
//! the pin can't be satisfied by replaying public certificate bytes without
//! the corresponding private key.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, Once, OnceLock};

use sha2::{Digest, Sha256};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio_rustls::TlsConnector;
use tokio_rustls::rustls::client::danger::{
    HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier,
};
use tokio_rustls::rustls::crypto::{
    WebPkiSupportedAlgorithms, verify_tls12_signature, verify_tls13_signature,
};
use tokio_rustls::rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use tokio_rustls::rustls::{
    ClientConfig, DigitallySignedStruct, Error as TlsError, SignatureScheme,
};
use tracing::{info, warn};

use super::pin_store::pin_store;
use super::stream::{BoxedStream, VncReader, VncWriter};
use crate::error::{Result, VncError};

/// Pins made during this process, keyed by `host:port`. They back up the OS
/// keyring: when it is unavailable (locked, no service, headless) the pin would
/// otherwise never be found again and every connection would be a "first" one.
fn session_pins() -> &'static Mutex<HashMap<String, String>> {
    static PINS: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
    PINS.get_or_init(Mutex::default)
}

fn session_pin(target: &str) -> Option<String> {
    session_pins().lock().ok()?.get(target).cloned()
}

fn set_session_pin(target: &str, fingerprint: Option<&str>) {
    if let Ok(mut pins) = session_pins().lock() {
        match fingerprint {
            Some(f) => pins.insert(target.to_string(), f.to_string()),
            None => pins.remove(target),
        };
    }
}
const PIN_MISMATCH_MARKER: &str = "certificate does not match the previously pinned certificate";

// VeNCrypt subtype numbers as defined by the protocol (not small integers).
pub const SUBTYPE_TLS_NONE: u32 = 257;
pub const SUBTYPE_TLS_VNC: u32 = 258;
pub const SUBTYPE_X509_NONE: u32 = 260;
pub const SUBTYPE_X509_VNC: u32 = 261;

/// Subtypes after which VNC-Auth runs inside the tunnel.
pub fn subtype_uses_vnc_auth(subtype: u32) -> bool {
    matches!(subtype, SUBTYPE_TLS_VNC | SUBTYPE_X509_VNC)
}

/// Result of a successful VeNCrypt negotiation: the new (TLS-wrapped) reader
/// and writer halves, plus which subtype was chosen (so the caller knows
/// whether to still perform VNC-Auth inside the tunnel).
pub struct Negotiated {
    pub reader: VncReader,
    pub writer: VncWriter,
    pub subtype: u32,
}

static INSTALL_CRYPTO_PROVIDER: Once = Once::new();

/// The wire-level part of VeNCrypt negotiation: agree on protocol version
/// 0.2, then pick a subtype from the server's offered list. Kept separate
/// from the actual TLS handshake (and generic over the stream type) so it
/// can be unit-tested with in-memory buffers.
async fn negotiate_subtype(
    reader: &mut (impl AsyncRead + Unpin),
    writer: &mut (impl AsyncWrite + Unpin),
) -> Result<u32> {
    let major = reader.read_u8().await?;
    let minor = reader.read_u8().await?;
    if major != 0 {
        return Err(VncError::TlsError(format!(
            "unsupported VeNCrypt version {major}.{minor}"
        )));
    }
    // We only support 0.2; ask for it regardless of the server's minor version.
    writer.write_u8(0).await?;
    writer.write_u8(2).await?;
    let ack = reader.read_u8().await?;
    if ack != 0 {
        return Err(VncError::TlsError(
            "server rejected VeNCrypt version 0.2".into(),
        ));
    }

    let num_subtypes = reader.read_u8().await?;
    let mut subtypes = Vec::with_capacity(num_subtypes as usize);
    for _ in 0..num_subtypes {
        subtypes.push(reader.read_u32().await?);
    }
    // Prefer certificate-based (X509) TLS: it is what rustls can actually
    // speak (the TLS* subtypes need anonymous-DH cipher suites), and the
    // *Vnc variants keep password authentication.
    let subtype = [
        SUBTYPE_X509_VNC,
        SUBTYPE_TLS_VNC,
        SUBTYPE_X509_NONE,
        SUBTYPE_TLS_NONE,
    ]
    .into_iter()
    .find(|s| subtypes.contains(s))
    .ok_or_else(|| {
        VncError::TlsError(format!(
            "server only offers unsupported VeNCrypt subtypes {subtypes:?} \
             (need X509Vnc/X509None/TLSVnc/TLSNone)"
        ))
    })?;
    writer.write_u32(subtype).await?;
    writer.flush().await?;
    // The server acknowledges the chosen subtype with one byte (0 = refused)
    // *before* the TLS handshake begins. Skipping it makes the ClientHello
    // answer look like garbage ("InvalidContentType").
    let ack = reader.read_u8().await?;
    if ack == 0 {
        return Err(VncError::TlsError(format!(
            "server refused VeNCrypt subtype {subtype}"
        )));
    }
    Ok(subtype)
}

/// Negotiate VeNCrypt over the given (still-plaintext) reader/writer halves,
/// then wrap the underlying stream in TLS (pinned via TOFU to `host:port`)
/// and re-split it. `host` is used as the TLS server name (SNI).
pub async fn negotiate(
    mut reader: VncReader,
    mut writer: VncWriter,
    host: &str,
    port: u16,
) -> Result<Negotiated> {
    let subtype = negotiate_subtype(&mut reader, &mut writer).await?;

    // Reunite the halves so we can wrap the whole stream in TLS.
    let stream: BoxedStream = reader.unsplit(writer);

    INSTALL_CRYPTO_PROVIDER.call_once(|| {
        let _ = tokio_rustls::rustls::crypto::ring::default_provider().install_default();
    });

    let verifier = Arc::new(TofuVerifier::new(host, port));
    let mismatch = Arc::clone(&verifier.mismatch);
    let config = ClientConfig::builder()
        .dangerous()
        .with_custom_certificate_verifier(verifier)
        .with_no_client_auth();
    let connector = TlsConnector::from(Arc::new(config));

    let server_name = ServerName::try_from(host.to_string())
        .map_err(|e| VncError::TlsError(format!("invalid TLS server name {host:?}: {e}")))?;

    let tls_stream = connector.connect(server_name, stream).await.map_err(|e| {
        let msg = e.to_string();
        let seen = mismatch.lock().ok().and_then(|mut m| m.take());
        match seen {
            Some((stored, presented)) if msg.contains(PIN_MISMATCH_MARKER) => {
                VncError::CertificateChanged {
                    target: format!("{host}:{port}"),
                    stored,
                    presented,
                }
            }
            _ => VncError::TlsError(format!("TLS handshake failed: {msg}")),
        }
    })?;

    let boxed: BoxedStream = Box::new(tls_stream);
    let (reader, writer) = tokio::io::split(boxed);

    Ok(Negotiated {
        reader,
        writer,
        subtype,
    })
}

/// Trust-on-first-use certificate verifier — see the module doc for the
/// rationale and the exact trust model.
#[derive(Debug)]
struct TofuVerifier {
    /// `host:port`, used both as the keyring lookup key and in log/error messages.
    target: String,
    /// Used for real signature verification (see `verify_tls12/13_signature`)
    /// even though we skip full CA-chain validation.
    supported_algs: WebPkiSupportedAlgorithms,
    /// Filled with `(pinned, presented)` fingerprints when a mismatch is
    /// refused, so the caller can show them to the user.
    mismatch: Arc<std::sync::Mutex<Option<(String, String)>>>,
}

/// Pin `fingerprint` (SHA-256 hex) as the trusted certificate for `host:port`,
/// replacing any earlier pin. Used after the user confirms a changed certificate.
pub fn pin_certificate(host: &str, port: u16, fingerprint: &str) -> bool {
    set_session_pin(&format!("{host}:{port}"), Some(fingerprint));
    pin_store()
        .set(&format!("{host}:{port}"), fingerprint)
        .is_ok()
}

/// Like [`pin_certificate`], but the in-process pin is installed only after the
/// store accepted the write, so a failed save leaves nothing trusted.
pub fn pin_certificate_persistent(host: &str, port: u16, fingerprint: &str) -> bool {
    let target = format!("{host}:{port}");
    if pin_store().set(&target, fingerprint).is_err() {
        return false;
    }
    set_session_pin(&target, Some(fingerprint));
    true
}

/// Remove the pinned certificate for `host:port`; the next connection trusts
/// whatever the server presents (trust on first use).
pub fn forget_pin(host: &str, port: u16) -> bool {
    let target = format!("{host}:{port}");
    set_session_pin(&target, None);
    let store = pin_store();
    let existed = store.get(&target).is_some();
    let cleared = store.clear(&target).is_ok();
    existed && cleared
}

impl TofuVerifier {
    fn new(host: &str, port: u16) -> Self {
        Self {
            mismatch: Arc::default(),
            target: format!("{host}:{port}"),
            supported_algs: tokio_rustls::rustls::crypto::ring::default_provider()
                .signature_verification_algorithms,
        }
    }

    fn fingerprint_hex(cert: &CertificateDer<'_>) -> String {
        let digest = Sha256::digest(cert.as_ref());
        digest.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// The pinned fingerprint: the store's, or — when the store is
    /// unavailable or refused the write — the one pinned earlier in this process.
    fn stored_fingerprint(&self) -> Option<String> {
        pin_store()
            .get(&self.target)
            .or_else(|| session_pin(&self.target))
    }

    fn store_fingerprint(&self, fingerprint: &str) {
        // Always remember it for this process, so an unusable keyring cannot
        // turn "trust on first use" into "trust on every use".
        set_session_pin(&self.target, Some(fingerprint));
        let persisted = pin_store().set(&self.target, fingerprint).is_ok();
        if !persisted {
            warn!(
                "TLS: could not save the certificate pin for {} to the pin store; it is only \
                 remembered until this program exits",
                self.target
            );
        }
    }
}

impl ServerCertVerifier for TofuVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> std::result::Result<ServerCertVerified, TlsError> {
        let fingerprint = Self::fingerprint_hex(end_entity);
        match self.stored_fingerprint() {
            Some(expected) if expected == fingerprint => Ok(ServerCertVerified::assertion()),
            Some(expected) => {
                warn!(
                    "TLS certificate for {} does not match the pinned fingerprint — refusing to \
                     connect. This means either a man-in-the-middle, or the server's certificate \
                     was legitimately renewed; confirm the new certificate in the app to re-pin.",
                    self.target
                );
                if let Ok(mut m) = self.mismatch.lock() {
                    *m = Some((expected, fingerprint));
                }
                Err(TlsError::General(format!(
                    "{PIN_MISMATCH_MARKER} for {}",
                    self.target
                )))
            }
            None => {
                info!(
                    "TLS: trusting {} on first connection (fingerprint {fingerprint})",
                    self.target
                );
                self.store_fingerprint(&fingerprint);
                Ok(ServerCertVerified::assertion())
            }
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, TlsError> {
        verify_tls12_signature(message, cert, dss, &self.supported_algs)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, TlsError> {
        verify_tls13_signature(message, cert, dss, &self.supported_algs)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.supported_algs.supported_schemes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reports a pin but refuses to delete it.
    struct StuckStore;
    impl super::super::pin_store::PinStore for StuckStore {
        fn get(&self, _: &str) -> Option<String> {
            Some("ab".into())
        }
        fn set(&self, _: &str, _: &str) -> std::result::Result<(), String> {
            Ok(())
        }
        fn clear(&self, _: &str) -> std::result::Result<(), String> {
            Err("denied".into())
        }
    }

    /// The pin store is process-global; tests that swap it take this lock.
    static STORE_LOCK: Mutex<()> = Mutex::new(());

    struct RefusingStore;
    impl super::super::pin_store::PinStore for RefusingStore {
        fn get(&self, _: &str) -> Option<String> {
            None
        }
        fn set(&self, _: &str, _: &str) -> std::result::Result<(), String> {
            Err("denied".into())
        }
        fn clear(&self, _: &str) -> std::result::Result<(), String> {
            Ok(())
        }
    }

    #[test]
    fn persistent_pin_is_not_installed_when_the_write_fails() {
        let _g = STORE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        super::super::pin_store::set_pin_store(Arc::new(RefusingStore));
        assert!(!pin_certificate_persistent("refused.example", 5900, "cd"));
        assert_eq!(session_pin("refused.example:5900"), None);
        super::super::pin_store::set_pin_store(Arc::new(
            super::super::pin_store::MemoryPinStore::new(),
        ));
        assert!(pin_certificate_persistent("refused.example", 5900, "cd"));
        assert_eq!(session_pin("refused.example:5900").as_deref(), Some("cd"));
    }

    #[test]
    fn forget_pin_reports_a_failed_delete() {
        let _g = STORE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        super::super::pin_store::set_pin_store(Arc::new(StuckStore));
        assert!(!forget_pin("stuck.example", 5900));
        super::super::pin_store::set_pin_store(Arc::new(
            super::super::pin_store::MemoryPinStore::new(),
        ));
    }

    /// Drives `negotiate_subtype` against an in-memory duplex pair with a
    /// second task standing in for the server, so we can assert on our wire
    /// format without a real TLS handshake.
    async fn run_against_fake_server(
        server: impl FnOnce(tokio::io::DuplexStream) -> tokio::task::JoinHandle<()>,
    ) -> Result<u32> {
        let (client_side, server_side) = tokio::io::duplex(256);
        let server_task = server(server_side);
        let (mut r, mut w) = tokio::io::split(client_side);
        let result = negotiate_subtype(&mut r, &mut w).await;
        server_task.await.unwrap();
        result
    }

    #[tokio::test]
    async fn picks_tls_vnc_when_both_offered() {
        let subtype = run_against_fake_server(|mut server| {
            tokio::spawn(async move {
                server.write_u8(0).await.unwrap(); // major
                server.write_u8(2).await.unwrap(); // minor
                let major = server.read_u8().await.unwrap();
                let minor = server.read_u8().await.unwrap();
                assert_eq!((major, minor), (0, 2));
                server.write_u8(0).await.unwrap(); // ack
                server.write_u8(2).await.unwrap(); // 2 subtypes offered
                server.write_u32(SUBTYPE_TLS_NONE).await.unwrap();
                server.write_u32(SUBTYPE_TLS_VNC).await.unwrap();
                let chosen = server.read_u32().await.unwrap();
                server.write_u8(1).await.unwrap(); // subtype ack
                assert_eq!(chosen, SUBTYPE_TLS_VNC);
            })
        })
        .await
        .unwrap();
        assert_eq!(subtype, SUBTYPE_TLS_VNC);
    }

    #[tokio::test]
    async fn falls_back_to_tls_none_when_thats_all_thats_offered() {
        let subtype = run_against_fake_server(|mut server| {
            tokio::spawn(async move {
                server.write_u8(0).await.unwrap();
                server.write_u8(2).await.unwrap();
                let _ = server.read_u8().await.unwrap();
                let _ = server.read_u8().await.unwrap();
                server.write_u8(0).await.unwrap();
                server.write_u8(1).await.unwrap();
                server.write_u32(SUBTYPE_TLS_NONE).await.unwrap();
                let chosen = server.read_u32().await.unwrap();
                server.write_u8(1).await.unwrap(); // subtype ack
                assert_eq!(chosen, SUBTYPE_TLS_NONE);
            })
        })
        .await
        .unwrap();
        assert_eq!(subtype, SUBTYPE_TLS_NONE);
    }

    #[test]
    fn subtype_values_match_the_spec() {
        assert_eq!(SUBTYPE_TLS_NONE, 257);
        assert_eq!(SUBTYPE_TLS_VNC, 258);
        assert_eq!(SUBTYPE_X509_NONE, 260);
        assert_eq!(SUBTYPE_X509_VNC, 261);
    }

    #[tokio::test]
    async fn picks_x509_vnc_when_it_is_the_only_offer() {
        // The device in the field offers just [261].
        let subtype = run_against_fake_server(|mut server| {
            tokio::spawn(async move {
                server.write_u8(0).await.unwrap();
                server.write_u8(2).await.unwrap();
                let _ = server.read_u8().await.unwrap();
                let _ = server.read_u8().await.unwrap();
                server.write_u8(0).await.unwrap();
                server.write_u8(1).await.unwrap();
                server.write_u32(261).await.unwrap();
                assert_eq!(server.read_u32().await.unwrap(), 261);
                server.write_u8(1).await.unwrap(); // subtype ack
            })
        })
        .await
        .unwrap();
        assert_eq!(subtype, SUBTYPE_X509_VNC);
        assert!(subtype_uses_vnc_auth(subtype));
    }

    #[tokio::test]
    async fn errors_when_no_supported_subtype_is_offered() {
        let result = run_against_fake_server(|mut server| {
            tokio::spawn(async move {
                server.write_u8(0).await.unwrap();
                server.write_u8(2).await.unwrap();
                let _ = server.read_u8().await.unwrap();
                let _ = server.read_u8().await.unwrap();
                server.write_u8(0).await.unwrap();
                server.write_u8(1).await.unwrap();
                server.write_u32(99).await.unwrap(); // some unsupported subtype
                // Client should error out without sending a choice.
            })
        })
        .await;
        assert!(result.is_err());
    }
}
