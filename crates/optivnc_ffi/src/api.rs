//! Public API exposed to Dart. Keep this file to types and thin wrappers; the
//! logic lives in `pump`, `pin` and `input` so it can be tested natively.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use flutter_rust_bridge::{DartFnFuture, frb};
use tokio::sync::Notify;
use tokio::task::JoinHandle;
use optivnc_core::Session;
use optivnc_core::error::VncError;
use optivnc_core::vnc::{self, TlsPolicy};

use crate::frb_generated::StreamSink;
use crate::{input, pin, pump};

pub mod sftp;

/// Whether to use VeNCrypt (TLS) when the server offers it.
pub enum TlsMode {
    /// Plaintext types first; TLS only if nothing else is offered.
    Off,
    /// TLS when offered, falling back to plaintext if the TLS attempt fails.
    Prefer,
    /// TLS or nothing (the safe default).
    Require,
}

impl From<TlsMode> for TlsPolicy {
    fn from(m: TlsMode) -> Self {
        match m {
            TlsMode::Off => TlsPolicy::Off,
            TlsMode::Prefer => TlsPolicy::Prefer,
            TlsMode::Require => TlsPolicy::Require,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PointerButton {
    Left,
    Middle,
    Right,
}

/// Typed failure thrown to Dart as an exception.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VncFfiError {
    Io {
        message: String,
    },
    Protocol {
        message: String,
    },
    AuthFailed {
        message: String,
    },
    Unsupported {
        message: String,
    },
    Tls {
        message: String,
    },
    /// The pinned certificate differs from the one presented. Show both
    /// fingerprints, and on user approval call `trust_certificate`.
    CertificateChanged {
        target: String,
        pinned: String,
        presented: String,
    },
    Timeout {
        what: String,
    },
    ConnectionClosed,
    /// The pin store (Dart side) could not be read, so the stored pin is
    /// unknown. The certificate was not judged; do NOT offer to trust or
    /// replace a pin here. Fix the store and retry.
    PinStoreUnavailable {
        target: String,
    },
    /// The session was already disconnected, or `listen` was called twice.
    SessionClosed,
    InvalidArgument {
        message: String,
    },
}

impl From<VncError> for VncFfiError {
    fn from(e: VncError) -> Self {
        match e {
            VncError::Io(e) => Self::Io {
                message: e.to_string(),
            },
            VncError::Protocol(m) => Self::Protocol { message: m },
            VncError::AuthFailed(m) | VncError::Refused(m) => Self::AuthFailed { message: m },
            e @ (VncError::UnsupportedSecurity(_) | VncError::UnsupportedEncoding(_)) => {
                Self::Unsupported {
                    message: e.to_string(),
                }
            }
            e @ VncError::DecodeError { .. } => Self::Protocol {
                message: e.to_string(),
            },
            VncError::TlsError(m) => Self::Tls { message: m },
            VncError::CertificateChanged { target, stored, .. }
                if stored == pin::STORE_UNAVAILABLE =>
            {
                Self::PinStoreUnavailable { target }
            }
            VncError::CertificateChanged {
                target,
                stored,
                presented,
            } => Self::CertificateChanged {
                target,
                pinned: stored,
                presented,
            },
            VncError::ConnectionClosed => Self::ConnectionClosed,
            VncError::Timeout(what) => Self::Timeout { what },
        }
    }
}

/// Events on the stream returned by [`VncSession::listen`].
#[derive(Clone)]
pub enum SessionEvent {
    /// Full RGBA frame (`width * height * 4` bytes, row-major). The size may
    /// change between frames when the remote desktop is resized.
    Frame {
        width: u32,
        height: u32,
        rgba: Vec<u8>,
        /// The last `request_full_refresh` this frame has the whole answer
        /// to, 0 before the first.
        refreshed: u32,
    },
    /// The server pushed clipboard text.
    Clipboard { text: String },
    /// Liveness probe while the screen is idle; ignore it.
    Heartbeat,
    /// Final event: the connection ended (`error` is `None` after a local
    /// `disconnect`).
    Closed { error: Option<VncFfiError> },
}

struct State {
    session: Option<Arc<Session>>,
    listening: bool,
    sink: Option<StreamSink<SessionEvent>>,
    pump: Option<JoinHandle<()>>,
}

struct Inner {
    /// One lock for everything `listen`/`disconnect` touch, so they cannot
    /// interleave.
    state: Mutex<State>,
    /// Held-button mask. The lock is held across the whole read, update and
    /// send, so pointer events reach the wire in the order masks were made.
    buttons: tokio::sync::Mutex<u8>,
    ack: Arc<Notify>,
    /// Set once the terminal `Closed` event has been sent (by the pump or by
    /// `disconnect`), so exactly one is ever delivered.
    closed_sent: Arc<AtomicBool>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        // The last handle is gone: stop the pump (which owns the session) so
        // the connection closes instead of polling forever.
        let st = self.state.get_mut().unwrap_or_else(|e| e.into_inner());
        if let Some(h) = st.pump.take() {
            h.abort();
        }
    }
}

/// Opaque handle to one VNC connection.
#[frb(opaque)]
pub struct VncSession {
    inner: Arc<Inner>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl VncSession {
    /// Connect, authenticate and fetch the first frame. `username` is only
    /// used by servers that ask for one.
    pub async fn connect(
        host: String,
        port: u16,
        username: Option<String>,
        password: Option<String>,
        tls_policy: TlsMode,
    ) -> Result<VncSession, VncFfiError> {
        if host.trim().is_empty() {
            return Err(VncFfiError::InvalidArgument {
                message: "host is empty".into(),
            });
        }
        let session =
            Session::connect_as(
                &host,
                port,
                username.as_deref(),
                password.as_deref(),
                tls_policy.into(),
            )
            .await?;
        Ok(Self::from_session(session))
    }

    pub(crate) fn from_session(session: Session) -> Self {
        Self {
            inner: Arc::new(Inner {
                state: Mutex::new(State {
                    session: Some(Arc::new(session)),
                    listening: false,
                    sink: None,
                    pump: None,
                }),
                buttons: tokio::sync::Mutex::new(0),
                ack: Arc::new(Notify::new()),
                closed_sent: Arc::new(AtomicBool::new(false)),
            }),
        }
    }

    fn session(&self) -> Result<Arc<Session>, VncFfiError> {
        lock(&self.inner.state)
            .session
            .clone()
            .ok_or(VncFfiError::SessionClosed)
    }

    /// Start the event stream (once per session). The first event is the
    /// current frame. A rejected call (already listening, or disconnected)
    /// reports its error as a single `Closed { error }` event on `sink`.
    /// The Dart side must call `ack_frame` after consuming each `Frame`; no
    /// further frame is sent until then.
    pub async fn listen(&self, sink: StreamSink<SessionEvent>) {
        let mut st = lock(&self.inner.state);
        let rejected = matches!((&st.session, st.listening), (None, _) | (_, true));
        if rejected {
            let _ = sink.add(SessionEvent::Closed {
                error: Some(VncFfiError::SessionClosed),
            });
            return;
        }
        let Some(session) = st.session.clone() else {
            return;
        };
        st.listening = true;
        st.sink = Some(sink.clone());
        let closed = Arc::clone(&self.inner.closed_sent);
        st.pump = Some(tokio::spawn(pump::run(
            session,
            Arc::clone(&self.inner.ack),
            move |ev| {
                if matches!(ev, SessionEvent::Closed { .. }) && closed.swap(true, Ordering::AcqRel)
                {
                    return false;
                }
                sink.add(ev).is_ok()
            },
        )));
    }

    /// Call after Dart has consumed a frame; lets the next one through.
    #[frb(sync)]
    pub fn ack_frame(&self) {
        self.inner.ack.notify_one();
    }

    /// Close the connection and end the stream with `Closed { error: None }`
    /// (unless the stream already ended with its own `Closed`).
    pub async fn disconnect(&self) {
        let (pump, sink, session) = {
            let mut st = lock(&self.inner.state);
            (st.pump.take(), st.sink.take(), st.session.take())
        };
        if let Some(h) = pump {
            h.abort();
            // No event may follow `Closed`.
            let _ = h.await;
        }
        if let Some(sink) = sink
            && !self.inner.closed_sent.swap(true, Ordering::AcqRel)
        {
            let _ = sink.add(SessionEvent::Closed { error: None });
        }
        // Something may still use the session, such as text being typed.
        if let Some(session) = session {
            session.client.close();
        }
    }

    #[frb(sync)]
    pub fn is_connected(&self) -> bool {
        lock(&self.inner.state)
            .session
            .as_ref()
            .is_some_and(|s| s.is_connected())
    }

    #[frb(sync)]
    pub fn server_name(&self) -> String {
        lock(&self.inner.state)
            .session
            .as_ref()
            .map(|s| s.name().to_string())
            .unwrap_or_default()
    }

    /// Ask the server for a full (non-incremental) refresh.
    /// Returns the number of this request: a frame whose `refreshed` is at
    /// least that shows the screen as it was after the request.
    pub async fn request_full_refresh(&self) -> Result<u32, VncFfiError> {
        Ok(self.session()?.client.request_refresh().await?)
    }

    /// Move the pointer, keeping any buttons currently held.
    pub async fn pointer_move(&self, x: i32, y: i32) -> Result<(), VncFfiError> {
        let mask = self.inner.buttons.lock().await;
        Ok(self
            .session()?
            .pointer_event(input::clamp_coord(x), input::clamp_coord(y), *mask)
            .await?)
    }

    /// Press (`down`) or release a button at `(x, y)`. Hold state is tracked
    /// here so chords and drags work across calls.
    pub async fn pointer_button(
        &self,
        x: i32,
        y: i32,
        button: PointerButton,
        down: bool,
    ) -> Result<(), VncFfiError> {
        let mut mask = self.inner.buttons.lock().await;
        let session = self.session()?;
        *mask = input::apply_button(*mask, button, down);
        Ok(session
            .pointer_event(input::clamp_coord(x), input::clamp_coord(y), *mask)
            .await?)
    }

    /// Wheel scroll at `(x, y)`; positive `steps` scroll down, negative up.
    pub async fn pointer_scroll(&self, x: i32, y: i32, steps: i32) -> Result<(), VncFfiError> {
        let session = self.session()?;
        let (x, y) = (input::clamp_coord(x), input::clamp_coord(y));
        // Hold the lock for the whole burst so other pointer events cannot
        // interleave with the wheel press/release pairs.
        let guard = self.inner.buttons.lock().await;
        let held = *guard;
        let (wheel, n) = input::scroll_wheel(steps);
        for _ in 0..n {
            session.pointer_event(x, y, held | wheel).await?;
            session.pointer_event(x, y, held).await?;
        }
        drop(guard);
        Ok(())
    }

    /// Press or release one X11 keysym (modifiers included).
    pub async fn key_event(&self, keysym: u32, down: bool) -> Result<(), VncFfiError> {
        Ok(self.session()?.key_event(keysym, down).await?)
    }

    /// Type text as key presses (newline = Return, tab = Tab).
    pub async fn type_text(&self, text: String) -> Result<(), VncFfiError> {
        Ok(self.session()?.type_text(&text).await?)
    }

    pub async fn set_clipboard(&self, text: String) -> Result<(), VncFfiError> {
        Ok(self.session()?.set_clipboard(&text).await?)
    }

    /// Clipboard text pushed by the server since the last call (the same text
    /// also arrives as a `Clipboard` event when a stream is active; whichever
    /// is read first consumes it).
    #[frb(sync)]
    pub fn take_clipboard(&self) -> Option<String> {
        lock(&self.inner.state)
            .session
            .as_ref()
            .and_then(|s| s.take_clipboard())
    }
}

/// Install the Dart-side TLS pin store (trust on first use). Until this is
/// called pins live in memory for the process only. Callbacks are keyed by
/// `host:port`; `get` returns the pinned SHA-256 hex or null; `set`/`clear`
/// return whether the write succeeded. Callbacks must not block on Rust.
///
/// `set` and `clear` carry a `generation` that increases with every write
/// Rust issues. Rust gives up waiting after a timeout, but the Dart write may
/// still finish later; Dart must remember the highest generation it has applied
/// per target and ignore (return false for) any write with a lower one, so a
/// stale late write can never overwrite newer trust.
pub async fn set_pin_store_callbacks(
    get: impl Fn(String) -> DartFnFuture<Option<String>> + Send + Sync + 'static,
    set: impl Fn(String, String, i64) -> DartFnFuture<bool> + Send + Sync + 'static,
    clear: impl Fn(String, i64) -> DartFnFuture<bool> + Send + Sync + 'static,
) {
    vnc::set_pin_store(Arc::new(pin::CallbackPinStore::new(
        Arc::new(get),
        Arc::new(set),
        Arc::new(clear),
    )));
}

/// Go back to the in-memory pin store.
#[frb(sync)]
pub fn use_memory_pin_store() {
    vnc::set_pin_store(Arc::new(vnc::MemoryPinStore::new()));
}

/// Accept a changed certificate: pin `fingerprint` for `host:port`.
/// Returns whether the pin was persisted; on failure nothing is pinned.
pub async fn trust_certificate(host: String, port: u16, fingerprint: String) -> bool {
    vnc::vencrypt::pin_certificate_persistent(&host, port, &fingerprint)
}

/// Forget the pin for `host:port`; returns false if it may still be stored.
pub async fn forget_certificate(host: String, port: u16) -> bool {
    vnc::vencrypt::clear_pin(&host, port)
}

#[frb(init)]
pub fn init_app() {
    flutter_rust_bridge::setup_default_user_utils();
}
