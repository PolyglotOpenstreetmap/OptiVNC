//! VeNCrypt (security type 19) — a widely-implemented TLS-wrapping RFB
//! protocol extension. Supported subtypes (wire values in brackets):
//!
//! - **X509Vnc** (261) / **X509None** (260): certificate TLS, with / without VNC-Auth inside.
//! - **TLSVnc** (258) / **TLSNone** (257): TLS without a certificate. Nobody
//!   can listen in, but the server is not identified; see `anon_tls`.
//! - **X509Plain** (262) / **TLSPlain** (259): the same two kinds of TLS with
//!   a user name and password inside.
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

use super::anon_tls;
use super::pin_store::{STORE_UNAVAILABLE, pin_store};
use super::stream::{BoxedStream, VncReader, VncWriter};
use crate::error::{Result, VncError};

/// Pins made during this process, keyed by `host:port`. They back up the OS
/// keyring: when it is unavailable (locked, no service, headless) the pin would
/// otherwise never be found again and every connection would be a "first" one.
/// The flag tells whether the store has the pin too.
fn session_pins() -> &'static Mutex<HashMap<String, (String, bool)>> {
    static PINS: OnceLock<Mutex<HashMap<String, (String, bool)>>> = OnceLock::new();
    PINS.get_or_init(Mutex::default)
}

fn session_pin(target: &str) -> Option<String> {
    Some(session_pins().lock().ok()?.get(target)?.0.clone())
}

/// A pin the store refused to save. It is newer than what the store has.
fn unsaved_pin(target: &str) -> Option<String> {
    match session_pins().lock().ok()?.get(target)? {
        (pin, false) => Some(pin.clone()),
        _ => None,
    }
}

/// Remember a pin for this process and save it. False if it was not saved.
fn save_pin(target: &str, fingerprint: &str) -> bool {
    let saved = pin_store().set(target, fingerprint).is_ok();
    set_session_pin(target, Some((fingerprint, saved)));
    saved
}

fn set_session_pin(target: &str, pin: Option<(&str, bool)>) {
    if let Ok(mut pins) = session_pins().lock() {
        match pin {
            Some((f, saved)) => pins.insert(target.to_string(), (f.to_string(), saved)),
            None => pins.remove(target),
        };
    }
}
const PIN_MISMATCH_MARKER: &str = "certificate does not match the previously pinned certificate";

// VeNCrypt subtype numbers as defined by the protocol (not small integers).
pub const SUBTYPE_TLS_NONE: u32 = 257;
pub const SUBTYPE_TLS_VNC: u32 = 258;
pub const SUBTYPE_TLS_PLAIN: u32 = 259;
pub const SUBTYPE_X509_NONE: u32 = 260;
pub const SUBTYPE_X509_VNC: u32 = 261;
pub const SUBTYPE_X509_PLAIN: u32 = 262;

/// Stands in for a fingerprint when the server shows no certificate. It is
/// never pinned unasked, but a user may accept it in place of a certificate.
const NO_CERTIFICATE: &str = "no certificate";

/// Subtypes after which VNC-Auth runs inside the tunnel.
pub fn subtype_uses_vnc_auth(subtype: u32) -> bool {
    matches!(subtype, SUBTYPE_TLS_VNC | SUBTYPE_X509_VNC)
}

/// Subtypes after which a user name and password are sent as they are.
pub fn subtype_uses_plain(subtype: u32) -> bool {
    matches!(subtype, SUBTYPE_TLS_PLAIN | SUBTYPE_X509_PLAIN)
}

fn is_anonymous(subtype: u32) -> bool {
    matches!(
        subtype,
        SUBTYPE_TLS_NONE | SUBTYPE_TLS_VNC | SUBTYPE_TLS_PLAIN
    )
}

/// Send the login of the Plain subtypes, inside the TLS session.
pub async fn plain_login(
    writer: &mut (impl AsyncWrite + Unpin),
    username: Option<&str>,
    password: &str,
) -> Result<()> {
    let username = username
        .filter(|name| !name.is_empty())
        .ok_or_else(|| VncError::AuthFailed("a user name is required".into()))?;
    let mut login = Vec::with_capacity(8 + username.len() + password.len());
    login.extend_from_slice(&(username.len() as u32).to_be_bytes());
    login.extend_from_slice(&(password.len() as u32).to_be_bytes());
    login.extend_from_slice(username.as_bytes());
    login.extend_from_slice(password.as_bytes());
    writer.write_all(&login).await?;
    writer.flush().await?;
    Ok(())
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
    has_username: bool,
    has_certificate: bool,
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
    // Prefer TLS with a certificate, which can be pinned, and a login over
    // none. The Plain subtypes come first or last, depending on whether there
    // is a user name to log in with.
    let plain = [SUBTYPE_X509_PLAIN, SUBTYPE_TLS_PLAIN];
    let others = [
        SUBTYPE_X509_VNC,
        SUBTYPE_TLS_VNC,
        SUBTYPE_X509_NONE,
        SUBTYPE_TLS_NONE,
    ];
    let order = if has_username {
        [&plain[..], &others[..]]
    } else {
        [&others[..], &plain[..]]
    };
    let mut order: Vec<u32> = order.into_iter().flatten().copied().collect();
    if has_certificate {
        // The server must show its pinned certificate, so a subtype with one
        // is worth more than the user name.
        order.sort_by_key(|s| is_anonymous(*s));
    }
    let subtype = order
    .into_iter()
    .find(|s| subtypes.contains(s) && (anon_tls::AVAILABLE || !is_anonymous(*s)))
    .ok_or_else(|| {
        VncError::TlsError(format!(
            "server only offers unsupported VeNCrypt subtypes {subtypes:?} \
             (need X509 or TLS with Vnc, Plain or None)"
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
    has_username: bool,
) -> Result<Negotiated> {
    // A certificate the server had before; it must not lose it silently, as
    // that is what an interceptor would make it look like.
    let certificate = TofuVerifier::new(host, port)
        .stored_fingerprint()
        .filter(|pin| pin != NO_CERTIFICATE);
    let subtype = negotiate_subtype(
        &mut reader,
        &mut writer,
        has_username,
        certificate.is_some(),
    )
    .await?;

    // Reunite the halves so we can wrap the whole stream in TLS.
    let stream: BoxedStream = reader.unsplit(writer);

    if is_anonymous(subtype) {
        if let Some(stored) = certificate {
            return Err(VncError::CertificateChanged {
                target: format!("{host}:{port}"),
                stored,
                presented: NO_CERTIFICATE.into(),
            });
        }
        let (reader, writer) = tokio::io::split(anon_tls::connect(stream).await?);
        return Ok(Negotiated {
            reader,
            writer,
            subtype,
        });
    }

    INSTALL_CRYPTO_PROVIDER.call_once(|| {
        let _ = tokio_rustls::rustls::crypto::ring::default_provider().install_default();
    });

    let verifier = Arc::new(TofuVerifier::new(host, port));
    let tofu = Arc::clone(&verifier);
    let config = ClientConfig::builder()
        .dangerous()
        .with_custom_certificate_verifier(verifier)
        .with_no_client_auth();
    let connector = TlsConnector::from(Arc::new(config));

    let server_name = server_name(host)?;

    let tls_stream = connector.connect(server_name, stream).await.map_err(|e| {
        let msg = e.to_string();
        let seen = tofu.mismatch.lock().ok().and_then(|mut m| m.take());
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
    // Only now has the server proved that the certificate is its own.
    if let Some(new) = tofu.first_seen.lock().ok().and_then(|mut m| m.take()) {
        tofu.store_first(&new)?;
    }

    let boxed: BoxedStream = Box::new(tls_stream);
    let (reader, writer) = tokio::io::split(boxed);

    Ok(Negotiated {
        reader,
        writer,
        subtype,
    })
}

/// The zone of an IPv6 address (`%eth0`) means nothing to the server.
fn server_name(host: &str) -> Result<ServerName<'static>> {
    let name = host.split_once('%').map_or(host, |(address, _)| address);
    ServerName::try_from(name.to_string())
        .map_err(|e| VncError::TlsError(format!("invalid TLS server name {host:?}: {e}")))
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
    mismatch: Mutex<Option<(String, String)>>,
    /// The fingerprint of a server without a pin, to save after the handshake.
    first_seen: Mutex<Option<String>>,
}

/// Pin `fingerprint` (SHA-256 hex) as the trusted certificate for `host:port`,
/// replacing any earlier pin. Used after the user confirms a certificate.
/// False if it could not be saved: it then holds until this program exits.
pub fn pin_certificate(host: &str, port: u16, fingerprint: &str) -> bool {
    save_pin(&format!("{host}:{port}"), fingerprint)
}

/// Like [`pin_certificate`], but the in-process pin is installed only after the
/// store accepted the write, so a failed save leaves nothing trusted.
pub fn pin_certificate_persistent(host: &str, port: u16, fingerprint: &str) -> bool {
    let target = format!("{host}:{port}");
    if pin_store().set(&target, fingerprint).is_err() {
        return false;
    }
    set_session_pin(&target, Some((fingerprint, true)));
    true
}

/// Remove the pinned certificate for `host:port`; the next connection trusts
/// whatever the server presents (trust on first use).
pub fn forget_pin(host: &str, port: u16) -> bool {
    let target = format!("{host}:{port}");
    let existed = session_pin(&target).is_some() || pin_store().get(&target).is_some();
    clear_pin(host, port) && existed
}

/// Like [`forget_pin`], but also true if there was nothing to remove: false
/// means that a pin may still be stored.
pub fn clear_pin(host: &str, port: u16) -> bool {
    let target = format!("{host}:{port}");
    set_session_pin(&target, None);
    pin_store().clear(&target).is_ok()
}

/// Trust on first use for a bare server key, sharing the pins of certificates.
pub(super) struct KeyPin {
    verifier: TofuVerifier,
    fingerprint: String,
    known: bool,
}

impl KeyPin {
    /// Refuse a `key` other than the one pinned for `host:port`.
    pub(super) fn check(host: &str, port: u16, key: &[u8]) -> Result<Self> {
        let verifier = TofuVerifier::new(host, port);
        let fingerprint = TofuVerifier::fingerprint_hex(key);
        let stored = verifier.stored_fingerprint();
        match stored {
            Some(stored) if stored != fingerprint => Err(VncError::CertificateChanged {
                target: verifier.target,
                stored,
                presented: fingerprint,
            }),
            stored => Ok(Self {
                verifier,
                fingerprint,
                known: stored.is_some(),
            }),
        }
    }

    /// Pin the key if it is new.
    pub(super) fn remember(self) -> Result<()> {
        if self.known {
            return Ok(());
        }
        self.verifier.store_first(&self.fingerprint)
    }
}

impl TofuVerifier {
    fn new(host: &str, port: u16) -> Self {
        Self {
            mismatch: Mutex::default(),
            first_seen: Mutex::default(),
            target: format!("{host}:{port}"),
            supported_algs: tokio_rustls::rustls::crypto::ring::default_provider()
                .signature_verification_algorithms,
        }
    }

    fn fingerprint_hex(cert: &[u8]) -> String {
        let digest = Sha256::digest(cert);
        digest.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// The pinned fingerprint: the store's, or the one pinned earlier in this
    /// process if the store lacks it or cannot be read. A store that cannot be
    /// read is not a store without a pin: it gives [`STORE_UNAVAILABLE`].
    fn stored_fingerprint(&self) -> Option<String> {
        if let Some(pin) = unsaved_pin(&self.target) {
            return Some(pin);
        }
        match pin_store().get(&self.target) {
            Some(pin) if pin != STORE_UNAVAILABLE => Some(pin),
            unknown => session_pin(&self.target).or(unknown),
        }
    }

    /// Pin a server seen for the first time, unless another connection pinned
    /// a different one since.
    fn store_first(&self, fingerprint: &str) -> Result<()> {
        static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
        let _guard = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        match self.stored_fingerprint() {
            None => self.store_fingerprint(fingerprint),
            Some(stored) if stored == fingerprint => {}
            Some(stored) => {
                return Err(VncError::CertificateChanged {
                    target: self.target.clone(),
                    stored,
                    presented: fingerprint.into(),
                });
            }
        }
        Ok(())
    }

    fn store_fingerprint(&self, fingerprint: &str) {
        // Always remember it for this process, so an unusable keyring cannot
        // turn "trust on first use" into "trust on every use".
        if !save_pin(&self.target, fingerprint) {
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
                if let Ok(mut m) = self.first_seen.lock() {
                    *m = Some(fingerprint);
                }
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

/// The pin store is process-global; tests that swap it take this lock.
#[cfg(test)]
static STORE_LOCK: Mutex<()> = Mutex::new(());

/// An empty in-memory pin store, kept from other tests while the guard lives.
#[cfg(test)]
pub(super) fn test_store() -> std::sync::MutexGuard<'static, ()> {
    let guard = STORE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    super::pin_store::set_pin_store(Arc::new(super::pin_store::MemoryPinStore::new()));
    guard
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
        assert!(!clear_pin("stuck.example", 5900));
        super::super::pin_store::set_pin_store(Arc::new(
            super::super::pin_store::MemoryPinStore::new(),
        ));
        assert!(!forget_pin("unknown.example", 5900));
        assert!(clear_pin("unknown.example", 5900));
    }

    /// Holds the pin `ab` but, like a locked keyring, neither gives nor takes.
    struct LockedStore;
    impl super::super::pin_store::PinStore for LockedStore {
        fn get(&self, _: &str) -> Option<String> {
            Some(STORE_UNAVAILABLE.into())
        }
        fn set(&self, _: &str, _: &str) -> std::result::Result<(), String> {
            Err("locked".into())
        }
        fn clear(&self, _: &str) -> std::result::Result<(), String> {
            Err("locked".into())
        }
    }

    #[test]
    fn an_unreadable_store_asks_before_trusting() {
        let _g = test_store();
        super::super::pin_store::set_pin_store(Arc::new(LockedStore));
        let check = |key: &[u8]| KeyPin::check("locked.example", 5900, key);
        let Err(VncError::CertificateChanged {
            stored, presented, ..
        }) = check(b"key")
        else {
            panic!("trusted unasked");
        };
        assert_eq!(stored, STORE_UNAVAILABLE);
        // The user confirms: good for this server key until the program exits.
        assert!(!pin_certificate("locked.example", 5900, &presented));
        assert!(check(b"key").is_ok());
        assert!(check(b"other").is_err());
        super::super::pin_store::set_pin_store(Arc::new(
            super::super::pin_store::MemoryPinStore::new(),
        ));
    }

    #[test]
    fn a_confirmed_certificate_holds_when_it_cannot_be_saved() {
        /// Still has the old pin and is read-only.
        struct ReadOnly;
        impl super::super::pin_store::PinStore for ReadOnly {
            fn get(&self, _: &str) -> Option<String> {
                Some("old".into())
            }
            fn set(&self, _: &str, _: &str) -> std::result::Result<(), String> {
                Err("read-only".into())
            }
            fn clear(&self, _: &str) -> std::result::Result<(), String> {
                Err("read-only".into())
            }
        }
        let _g = test_store();
        super::super::pin_store::set_pin_store(Arc::new(ReadOnly));
        let verifier = TofuVerifier::new("readonly.example", 5900);
        assert_eq!(verifier.stored_fingerprint().as_deref(), Some("old"));
        assert!(!pin_certificate("readonly.example", 5900, "new"));
        assert_eq!(verifier.stored_fingerprint().as_deref(), Some("new"));
        super::super::pin_store::set_pin_store(Arc::new(
            super::super::pin_store::MemoryPinStore::new(),
        ));
    }

    #[test]
    fn forgetting_a_pin_that_was_never_saved_counts() {
        let _g = test_store();
        super::super::pin_store::set_pin_store(Arc::new(RefusingStore));
        assert!(!pin_certificate("unsaved.example", 5900, "ab"));
        assert!(forget_pin("unsaved.example", 5900));
        assert!(!forget_pin("unsaved.example", 5900));
        super::super::pin_store::set_pin_store(Arc::new(
            super::super::pin_store::MemoryPinStore::new(),
        ));
    }

    #[test]
    fn a_certificate_is_not_pinned_before_the_handshake_is_done() {
        let _g = test_store();
        let verifier = TofuVerifier::new("unproven.example", 5900);
        let certificate = CertificateDer::from(vec![1, 2, 3]);
        let name = server_name("unproven.example").unwrap();
        verifier
            .verify_server_cert(&certificate, &[], &name, &[], UnixTime::now())
            .unwrap();
        assert_eq!(verifier.stored_fingerprint(), None);
        assert!(verifier.first_seen.lock().unwrap().is_some());
    }

    #[test]
    fn of_two_first_connections_only_one_server_is_trusted() {
        let _g = test_store();
        let check = |key: &[u8]| KeyPin::check("twice.example", 5900, key).unwrap();
        let (one, other, same) = (check(b"one"), check(b"other"), check(b"one"));
        one.remember().unwrap();
        assert!(other.remember().is_err());
        same.remember().unwrap();
    }

    #[test]
    fn an_ipv6_zone_is_no_part_of_the_server_name() {
        assert_eq!(
            server_name("fe80::1%eth0").unwrap(),
            server_name("fe80::1").unwrap()
        );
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
        let result = negotiate_subtype(&mut r, &mut w, false, false).await;
        // After an error the server may still be waiting for an answer.
        drop((r, w));
        server_task.await.unwrap();
        result
    }

    #[tokio::test]
    async fn a_pinned_certificate_comes_before_the_user_name() {
        for (has_certificate, expected) in [(false, SUBTYPE_TLS_PLAIN), (true, SUBTYPE_X509_VNC)] {
            if is_anonymous(expected) && !anon_tls::AVAILABLE {
                continue;
            }
            let (client, mut server) = tokio::io::duplex(256);
            let (mut r, mut w) = tokio::io::split(client);
            // Version, its acknowledgement, the offer and the acknowledged choice.
            server.write_all(&[0, 2, 0, 2]).await.unwrap();
            server.write_u32(SUBTYPE_TLS_PLAIN).await.unwrap();
            server.write_u32(SUBTYPE_X509_VNC).await.unwrap();
            server.write_u8(1).await.unwrap();
            let chosen = negotiate_subtype(&mut r, &mut w, true, has_certificate).await;
            assert_eq!(chosen.unwrap(), expected);
        }
    }

    #[cfg(not(windows))]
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

    #[cfg(not(windows))]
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
