use bytes::{BufMut, BytesMut};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::{Mutex, Notify, OwnedMutexGuard, RwLock};
use tokio::task::JoinHandle;
use tracing::{debug, error, warn};

use super::apple_auth;
use super::auth;
use super::encodings::{self, SUPPORTED_ENCODINGS};
use super::protocol::*;
use super::ra2;
use super::stream::{BoxedStream, VncReader, VncWriter};
use super::tight_auth;
use super::vencrypt;
use crate::error::{Result, VncError};
use crate::framebuffer::{CursorImage, Framebuffer};

pub struct VncClient {
    input: InputHandle,
    /// The only strong reference to the writer: handles hold a `Weak`, so
    /// dropping the client closes the socket even if a handle is cached.
    _writer: Arc<Mutex<VncWriter>>,
    pub framebuffer: Arc<RwLock<Framebuffer>>,
    pub fb_updated: Arc<Notify>,
    pub cursor: Arc<RwLock<Option<CursorImage>>>,
    pub server_info: ServerInfo,
    reader_task: JoinHandle<()>,
    /// Set to false when the background reader task exits (connection lost).
    reader_alive: Arc<AtomicBool>,
    /// Count of completed framebuffer updates; lets a caller wait for an
    /// update newer than a point in time instead of any stored notification.
    updates: Arc<UpdateCounter>,
    /// Latest text the server pushed via ServerCutText (its clipboard). Drained
    /// by the bridge into the local clipboard so a remote copy can be pasted with
    /// Ctrl+V — egui only emits a Paste event when the local clipboard is non-empty.
    server_clip: Arc<std::sync::Mutex<Option<String>>>,
    /// True when the session is encrypted (VeNCrypt TLS or RSA-AES).
    pub encrypted: bool,
}

/// Marks the connection lost and wakes any `wait_for_update` caller when the
/// reader task ends for any reason, including a panic or an abort.
struct ReaderExitGuard {
    alive: Arc<AtomicBool>,
    notify: Arc<Notify>,
    updates: Arc<UpdateCounter>,
}

/// Completed-update counter plus a broadcast wakeup, so every concurrent
/// `wait_for_update_after` caller is woken (a `Notify` permit wakes one).
struct UpdateCounter {
    count: AtomicU64,
    wake: Notify,
}

impl UpdateCounter {
    fn bump(&self) {
        self.count.fetch_add(1, Ordering::Release);
        self.wake.notify_waiters();
    }
}

impl Drop for ReaderExitGuard {
    fn drop(&mut self) {
        self.alive.store(false, Ordering::Relaxed);
        self.notify.notify_one();
        self.updates.wake.notify_waiters();
    }
}

impl Drop for VncClient {
    fn drop(&mut self) {
        // Abort the background reader so the TCP socket closes cleanly (FIN)
        // instead of waiting for the OS to RST it on process exit.
        self.reader_task.abort();
    }
}

/// Whether to use VeNCrypt (TLS) when the server offers it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum TlsPolicy {
    /// Legacy order: plaintext types first; VeNCrypt only if nothing else is offered.
    Off,
    /// Use encryption whenever the server offers it; if the TLS attempt fails
    /// (other than a changed certificate) reconnect without it. Not the
    /// default: the fallback lets a network attacker force a plaintext session.
    Prefer,
    /// Encryption or nothing: fail if the server offers neither VeNCrypt nor
    /// RSA-AES for the whole session. The
    /// default; pick `Off` or `Prefer` explicitly for servers without TLS.
    #[default]
    Require,
}

impl VncClient {
    /// Connects with the default [`TlsPolicy`] (`Require`).
    pub async fn connect(host: &str, port: u16, password: Option<&str>) -> Result<Self> {
        Self::connect_with_policy(host, port, password, TlsPolicy::default()).await
    }

    pub async fn connect_with_policy(
        host: &str,
        port: u16,
        password: Option<&str>,
        policy: TlsPolicy,
    ) -> Result<Self> {
        Self::connect_as(host, port, None, password, policy).await
    }

    /// Like [`Self::connect_with_policy`], for servers that may ask for a
    /// user name too (RealVNC with system logins).
    pub async fn connect_as(
        host: &str,
        port: u16,
        username: Option<&str>,
        password: Option<&str>,
        policy: TlsPolicy,
    ) -> Result<Self> {
        let connect_once = |tls_first, tls_only| {
            Self::connect_once(host, port, username, password, tls_first, tls_only)
        };
        match policy {
            TlsPolicy::Off => connect_once(false, false).await,
            TlsPolicy::Require => connect_once(true, true).await,
            TlsPolicy::Prefer => {
                match connect_once(true, false).await {
                    // A changed certificate is never downgraded to plaintext.
                    Err(VncError::TlsError(e)) => {
                        warn!("Encrypted connect failed ({e}); retrying without encryption");
                        connect_once(false, false).await
                    }
                    other => other,
                }
            }
        }
    }

    async fn connect_once(
        host: &str,
        port: u16,
        username: Option<&str>,
        password: Option<&str>,
        tls_first: bool,
        tls_only: bool,
    ) -> Result<Self> {
        let stream = tokio::time::timeout(
            std::time::Duration::from_secs(10),
            // The tuple form also accepts an IPv6 literal, which `"host:port"`
            // text would mis-split.
            TcpStream::connect((host, port)),
        )
        .await
        .map_err(|_| VncError::Timeout(format!("TCP connect to {host}:{port}")))??;
        debug!("Connected to {host}:{port}");
        configure_socket(&stream);

        // Boxed as a type-erased stream from the start so a VeNCrypt (TLS)
        // upgrade mid-handshake can swap the underlying stream transparently.
        let boxed: BoxedStream = Box::new(stream);
        let (mut reader, mut writer) = tokio::io::split(boxed);

        // --- Version negotiation ---
        let mut ver_buf = [0u8; 12];
        reader.read_exact(&mut ver_buf).await?;
        let server_ver = String::from_utf8_lossy(&ver_buf).to_string();
        debug!("Server version: {}", server_ver.trim());

        // Pick highest version we share with the server
        let use_38 = speaks_rfb_38(&server_ver);
        let client_ver = if use_38 {
            "RFB 003.008\n"
        } else {
            "RFB 003.003\n"
        };
        writer.write_all(client_ver.as_bytes()).await?;

        // --- Security negotiation ---
        let security_type: u8 = if use_38 {
            // 3.7/3.8: server sends count + list
            let num = reader.read_u8().await?;
            if num == 0 {
                return Err(VncError::AuthFailed(read_reason(&mut reader).await?));
            }
            let mut types = vec![0u8; num as usize];
            reader.read_exact(&mut types).await?;
            debug!("Security types offered: {types:?}");
            // Strongest first; the last two encrypt only the login.
            let ra2 = [
                SECURITY_RA2_256,
                SECURITY_RA2R_256,
                SECURITY_RA2,
                SECURITY_RA2R,
                SECURITY_RA2NE_256,
                SECURITY_RA2NE,
            ]
            .into_iter()
            .find(|t| types.contains(t));
            let ra2_session = ra2.filter(|t| ra2::encrypts_session(*t));
            if tls_only && !types.contains(&SECURITY_VENCRYPT) && ra2_session.is_none() {
                return Err(VncError::TlsError(
                    "encryption required but the server offers neither VeNCrypt nor RSA-AES"
                        .into(),
                ));
            }
            if tls_first && types.contains(&SECURITY_VENCRYPT) {
                SECURITY_VENCRYPT
            } else if tls_first && let Some(ra2) = ra2_session {
                ra2
            } else if types.contains(&SECURITY_NONE) {
                SECURITY_NONE
            } else if types.contains(&SECURITY_APPLE) && username.is_some_and(|u| !u.is_empty()) {
                // Given a user name, log in as that user.
                SECURITY_APPLE
            } else if types.contains(&SECURITY_VNC_AUTH) {
                SECURITY_VNC_AUTH
            } else if types.contains(&SECURITY_TIGHT) {
                // Some TigerVNC/TightVNC servers only ever offer type 16 and
                // negotiate the real auth method (None/VNC-Auth) underneath
                // it via a capability exchange — see tight_auth::negotiate.
                SECURITY_TIGHT
            } else if types.contains(&SECURITY_VENCRYPT) {
                // TLS-only servers: negotiate VeNCrypt, then None/VNC-Auth
                // inside the tunnel — see vencrypt::negotiate.
                SECURITY_VENCRYPT
            } else if let Some(ra2) = ra2 {
                ra2
            } else if types.contains(&SECURITY_APPLE) {
                SECURITY_APPLE
            } else {
                return Err(VncError::UnsupportedSecurity(types[0]));
            }
        } else {
            // 3.3: server dictates as u32 (no VeNCrypt possible)
            match reader.read_u32().await? {
                // First, because a server that has blocked this client for a
                // while says so in 3.3, whatever version it speaks otherwise.
                0 => {
                    return Err(VncError::AuthFailed(read_reason(&mut reader).await?));
                }
                _ if tls_only => {
                    return Err(VncError::TlsError(
                        "encryption required but the server only speaks RFB 3.3".into(),
                    ));
                }
                1 => SECURITY_NONE,
                2 => SECURITY_VNC_AUTH,
                n => return Err(VncError::UnsupportedSecurity(n as u8)),
            }
        };

        // --- Perform auth ---
        match security_type {
            SECURITY_NONE => {
                if use_38 {
                    writer.write_u8(SECURITY_NONE).await?;
                }
                // No challenge for None
            }
            SECURITY_VNC_AUTH => {
                if use_38 {
                    writer.write_u8(SECURITY_VNC_AUTH).await?;
                }
                auth::vnc_challenge(&mut reader, &mut writer, password.unwrap_or("")).await?;
            }
            SECURITY_TIGHT => {
                // Only reachable via the 3.7/3.8 list path, so always send the choice.
                writer.write_u8(SECURITY_TIGHT).await?;
                let chosen = tight_auth::negotiate(&mut reader, &mut writer).await?;
                match chosen {
                    SECURITY_NONE => {}
                    SECURITY_VNC_AUTH => {
                        auth::vnc_challenge(&mut reader, &mut writer, password.unwrap_or(""))
                            .await?;
                    }
                    other => return Err(VncError::UnsupportedSecurity(other)),
                }
            }
            SECURITY_VENCRYPT => {
                // Only reachable via the 3.7/3.8 list path, so always send the choice.
                writer.write_u8(SECURITY_VENCRYPT).await?;
                let has_username = username.is_some_and(|name| !name.is_empty());
                let negotiated =
                    vencrypt::negotiate(reader, writer, host, port, has_username).await?;
                reader = negotiated.reader;
                writer = negotiated.writer;
                if vencrypt::subtype_uses_vnc_auth(negotiated.subtype) {
                    auth::vnc_challenge(&mut reader, &mut writer, password.unwrap_or("")).await?;
                } else if vencrypt::subtype_uses_plain(negotiated.subtype) {
                    vencrypt::plain_login(&mut writer, username, password.unwrap_or("")).await?;
                }
            }
            SECURITY_APPLE => {
                writer.write_u8(SECURITY_APPLE).await?;
                apple_auth::login(&mut reader, &mut writer, username, password.unwrap_or(""))
                    .await?;
            }
            // Only RSA-AES types are left, from the 3.7/3.8 list path.
            ra2_type => {
                writer.write_u8(ra2_type).await?;
                (reader, writer) = ra2::negotiate(
                    reader,
                    writer,
                    host,
                    port,
                    ra2_type,
                    username,
                    password.unwrap_or(""),
                )
                .await?;
            }
        }

        // --- SecurityResult (always in 3.8; in 3.3 only for VNC auth) ---
        let check_result = use_38 || security_type == SECURITY_VNC_AUTH;
        if check_result {
            let result = reader.read_u32().await?;
            if result != 0 {
                if use_38 {
                    return Err(VncError::AuthFailed(read_reason(&mut reader).await?));
                }
                return Err(VncError::AuthFailed("Authentication failed".into()));
            }
        }

        // ClientInit: request shared session
        writer.write_u8(1).await?;
        writer.flush().await?;

        // ServerInit
        let server_info = read_server_init(&mut reader).await?;
        if security_type == SECURITY_TIGHT {
            tight_auth::skip_features(&mut reader).await?;
        }
        debug!(
            "Server: {}x{} \"{}\"",
            server_info.width, server_info.height, server_info.name
        );

        // Request our pixel format and encodings
        let fmt = PixelFormat::rgba32();
        send_set_pixel_format(&mut writer, &fmt).await?;
        send_set_encodings(&mut writer, SUPPORTED_ENCODINGS).await?;

        Ok(Self::start(
            reader,
            writer,
            server_info,
            fmt,
            security_type == SECURITY_VENCRYPT || ra2::encrypts_session(security_type),
        ))
    }

    /// Wrap an already-negotiated connection and start the reader task.
    pub(crate) fn start(
        reader: VncReader,
        writer: VncWriter,
        server_info: ServerInfo,
        fmt: PixelFormat,
        encrypted: bool,
    ) -> Self {
        let framebuffer = Arc::new(RwLock::new(Framebuffer::new(
            server_info.width,
            server_info.height,
        )));
        let fb_updated = Arc::new(Notify::new());
        let cursor = Arc::new(RwLock::new(None));
        let writer = Arc::new(Mutex::new(writer));
        let input = InputHandle {
            writer: Arc::downgrade(&writer),
            broken: Arc::new(AtomicBool::new(false)),
        };
        let updates = Arc::new(UpdateCounter {
            count: AtomicU64::new(0),
            wake: Notify::new(),
        });
        let updates_clone = Arc::clone(&updates);

        let fb_clone = Arc::clone(&framebuffer);
        let notify_clone = Arc::clone(&fb_updated);
        let notify_dead = Arc::clone(&fb_updated); // to unblock wait_for_update on exit
        let cursor_clone = Arc::clone(&cursor);
        let fmt_clone = fmt.clone();
        let reader_alive = Arc::new(AtomicBool::new(true));
        let alive_clone = Arc::clone(&reader_alive);
        let server_clip: Arc<std::sync::Mutex<Option<String>>> = Arc::default();
        let clip_clone = Arc::clone(&server_clip);

        let reader_task = tokio::spawn(async move {
            // Runs on every exit path — an error, a decoder panic, or the task
            // being aborted when the client is dropped — which the statements
            // after `reader_loop` would not on the latter two.
            let _exit = ReaderExitGuard {
                alive: alive_clone,
                notify: notify_dead, // to unblock any pending wait_for_update
                updates: Arc::clone(&updates_clone),
            };
            if let Err(e) = reader_loop(
                reader,
                fb_clone,
                notify_clone,
                updates_clone,
                cursor_clone,
                fmt_clone,
                clip_clone,
            )
            .await
            {
                error!("Reader task exited: {e}");
            }
        });

        VncClient {
            input,
            _writer: writer,
            framebuffer,
            fb_updated,
            cursor,
            server_info,
            reader_task,
            reader_alive,
            updates,
            server_clip,
            encrypted,
        }
    }

    pub async fn request_update(&self, incremental: bool) -> Result<()> {
        let framebuffer = Arc::clone(&self.framebuffer);
        self.input
            .write_with("request_update", move |mut w| async move {
                let fb = framebuffer.read().await;
                send_fb_update_request(&mut *w, incremental, 0, 0, fb.width, fb.height).await
            })
            .await
    }

    pub async fn send_key(&self, keysym: u32, down: bool) -> Result<()> {
        self.input.send_key(keysym, down).await
    }

    pub async fn send_pointer(&self, x: u16, y: u16, buttons: u8) -> Result<()> {
        self.input.send_pointer(x, y, buttons).await
    }

    /// A cloneable sender for key and pointer events, usable from a task that
    /// outlives a borrow of the client (e.g. to release held keys).
    pub fn input_handle(&self) -> InputHandle {
        self.input.clone()
    }

    /// Send text to the server's clipboard (ClientCutText; Latin-1 on the wire,
    /// characters outside it become `?`).
    pub async fn send_client_cut_text(&self, text: &str) -> Result<()> {
        // One output byte per character, so this bounds the frame before any
        // allocation.
        if text.chars().count() > MAX_TEXT_LEN {
            return Err(VncError::Protocol("clipboard text too large".into()));
        }
        let bytes: Vec<u8> = text
            .chars()
            .map(|c| u8::try_from(u32::from(c)).unwrap_or(b'?'))
            .collect();
        self.input
            .write_with("send_client_cut_text", move |mut w| async move {
                let mut buf = Vec::with_capacity(8 + bytes.len());
                buf.push(6); // ClientCutText
                buf.extend_from_slice(&[0, 0, 0]);
                buf.extend_from_slice(&(bytes.len() as u32).to_be_bytes());
                buf.extend_from_slice(&bytes);
                w.write_all(&buf).await?;
                w.flush().await?;
                Ok(())
            })
            .await
    }

    pub async fn wait_for_update(&self, timeout_ms: u64) -> Result<()> {
        tokio::time::timeout(
            std::time::Duration::from_millis(timeout_ms),
            self.fb_updated.notified(),
        )
        .await
        .map_err(|_| VncError::Timeout("framebuffer update".into()))
    }

    /// Number of framebuffer updates received so far. Sample it before sending
    /// a request, then pass it to [`Self::wait_for_update_after`].
    pub fn update_count(&self) -> u64 {
        self.updates.count.load(Ordering::Acquire)
    }

    /// Wait until an update newer than `seen` (from [`Self::update_count`])
    /// has been applied. Unlike `wait_for_update`, a stale notification cannot
    /// satisfy it, and a lost connection is an error rather than a success.
    pub async fn wait_for_update_after(&self, seen: u64, timeout_ms: u64) -> Result<()> {
        let wait = async {
            loop {
                // Register before checking so an update landing between the
                // check and the await still wakes this waiter.
                let notified = self.updates.wake.notified();
                tokio::pin!(notified);
                notified.as_mut().enable();
                if self.updates.count.load(Ordering::Acquire) > seen {
                    return Ok(());
                }
                if !self.is_connected() {
                    return Err(VncError::ConnectionClosed);
                }
                notified.await;
            }
        };
        tokio::time::timeout(std::time::Duration::from_millis(timeout_ms), wait)
            .await
            .map_err(|_| VncError::Timeout("framebuffer update".into()))?
    }

    /// Return a lightweight handle that can send keepalive pings on this connection.
    pub fn keepalive_handle(&self) -> KeepaliveHandle {
        KeepaliveHandle {
            input: self.input.clone(),
            reader_alive: Arc::clone(&self.reader_alive),
            framebuffer: Arc::clone(&self.framebuffer),
        }
    }

    /// Returns `false` once the background reader task has exited (connection broken).
    pub fn is_connected(&self) -> bool {
        self.reader_alive.load(Ordering::Relaxed) && !self.input.broken.load(Ordering::Relaxed)
    }

    #[cfg(test)]
    pub(crate) fn writer_for_test(&self) -> Arc<Mutex<VncWriter>> {
        Arc::clone(&self._writer)
    }

    /// Take any clipboard text the server has pushed since the last call.
    pub fn take_server_clip(&self) -> Option<String> {
        self.server_clip.lock().ok().and_then(|mut s| s.take())
    }
}

/// Make a dead peer show up as an error instead of a silent hang.
///
/// An idle VNC session can go minutes without a byte in either direction, and
/// routers, VPNs and firewalls drop idle flows without telling either end. The
/// next keypress then sits unacknowledged in the kernel's send buffer — our
/// write "succeeds" — and nothing fails until the OS gives up retransmitting,
/// which can take many minutes. TCP keep-alive probes the link while idle (and
/// keeps NAT entries fresh); on Linux/Android `TCP_USER_TIMEOUT` also bounds how
/// long sent data may stay unacknowledged. Both are best effort: a platform
/// that refuses an option still gets a working, if slower-to-fail, connection.
fn configure_socket(stream: &TcpStream) {
    use socket2::{SockRef, TcpKeepalive};
    use std::time::Duration;

    let sock = SockRef::from(stream);
    let ka = TcpKeepalive::new()
        .with_time(Duration::from_secs(15))
        .with_interval(Duration::from_secs(5));
    // Windows has no per-socket probe count before Windows 10 1703; there the
    // system default (10) applies.
    #[cfg(any(
        target_os = "linux",
        target_os = "android",
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd"
    ))]
    let ka = ka.with_retries(3);
    if let Err(e) = sock.set_tcp_keepalive(&ka) {
        warn!("TCP keep-alive not enabled: {e}");
    }
    #[cfg(any(target_os = "linux", target_os = "android"))]
    if let Err(e) = sock.set_tcp_user_timeout(Some(Duration::from_secs(30))) {
        debug!("TCP_USER_TIMEOUT not set: {e}");
    }
}

/// Every outgoing write (pointer/key events, update requests) shares one
/// writer mutex. Without a bound here, a single stalled TCP write — a flaky
/// link, a slow embedded VNC server, a lost ACK — hangs indefinitely, and
/// since everything else queues behind the same lock, *all* subsequent input
/// and every future frame-update request freeze with it until the OS's own
/// TCP timeout eventually fires (which can be tens of seconds). Bounding it
/// here means a stalled connection surfaces as a prompt error instead of a
/// silent multi-second-to-a-minute freeze of the whole VNC session.
const WRITE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

/// A write that times out or fails may have left a partial message on the
/// shared writer, so the connection is marked broken and refuses further
/// writes instead of sending corrupt frames.
async fn timeout_write<T>(
    broken: &AtomicBool,
    what: &str,
    fut: impl std::future::Future<Output = Result<T>>,
) -> Result<T> {
    let result = match tokio::time::timeout(WRITE_TIMEOUT, fut).await {
        Ok(r) => r,
        Err(_) => Err(VncError::Timeout(format!("{what} (network write stalled)"))),
    };
    if result.is_err() {
        broken.store(true, Ordering::Relaxed);
    }
    result
}

/// Cloneable sender for key and pointer events on one connection.
#[derive(Clone)]
pub struct InputHandle {
    writer: std::sync::Weak<Mutex<VncWriter>>,
    broken: Arc<AtomicBool>,
}

impl InputHandle {
    /// Acquire the writer, then run `op` under the write deadline. Time spent
    /// waiting for the lock does not count against the deadline, and a failure
    /// to get the lock (client gone, connection already broken) neither starts
    /// a write nor marks the connection broken.
    async fn write_with<T, Fut>(
        &self,
        what: &str,
        op: impl FnOnce(OwnedMutexGuard<VncWriter>) -> Fut,
    ) -> Result<T>
    where
        Fut: std::future::Future<Output = Result<T>>,
    {
        if self.broken.load(Ordering::Relaxed) {
            return Err(VncError::ConnectionClosed);
        }
        let writer = self.writer.upgrade().ok_or(VncError::ConnectionClosed)?;
        let guard = writer.lock_owned().await;
        // An earlier holder may have timed out while we waited.
        if self.broken.load(Ordering::Relaxed) {
            return Err(VncError::ConnectionClosed);
        }
        timeout_write(&self.broken, what, op(guard)).await
    }

    pub async fn send_key(&self, keysym: u32, down: bool) -> Result<()> {
        self.write_with("send_key", move |mut w| async move {
            let mut buf = [0u8; 8];
            buf[0] = MSG_KEY_EVENT;
            buf[1] = down as u8;
            buf[4..8].copy_from_slice(&keysym.to_be_bytes());
            w.write_all(&buf).await?;
            w.flush().await?;
            Ok(())
        })
        .await
    }

    pub async fn send_pointer(&self, x: u16, y: u16, buttons: u8) -> Result<()> {
        self.write_with("send_pointer", move |mut w| async move {
            let mut buf = [0u8; 6];
            buf[0] = MSG_POINTER_EVENT;
            buf[1] = buttons;
            buf[2..4].copy_from_slice(&x.to_be_bytes());
            buf[4..6].copy_from_slice(&y.to_be_bytes());
            w.write_all(&buf).await?;
            w.flush().await?;
            Ok(())
        })
        .await
    }
}

/// Lightweight handle for sending periodic keepalive pings without owning the full client.
pub struct KeepaliveHandle {
    input: InputHandle,
    reader_alive: Arc<AtomicBool>,
    /// Read for the *current* size: the server can resize the desktop.
    framebuffer: Arc<RwLock<Framebuffer>>,
}

impl KeepaliveHandle {
    /// Returns false once the connection has been lost.
    pub fn is_connected(&self) -> bool {
        self.reader_alive.load(Ordering::Relaxed) && !self.input.broken.load(Ordering::Relaxed)
    }

    /// Send an incremental FramebufferUpdateRequest to keep the TCP connection alive.
    pub async fn ping(&self) -> Result<()> {
        if !self.reader_alive.load(Ordering::Relaxed) {
            return Err(VncError::ConnectionClosed);
        }
        let (width, height) = {
            let fb = self.framebuffer.read().await;
            (fb.width, fb.height)
        };
        self.input
            .write_with("keepalive", move |mut w| async move {
                let mut buf = [0u8; 10];
                buf[0] = MSG_FB_UPDATE_REQUEST;
                buf[1] = 1; // incremental
                buf[6..8].copy_from_slice(&width.to_be_bytes());
                buf[8..10].copy_from_slice(&height.to_be_bytes());
                w.write_all(&buf).await?;
                w.flush().await?;
                Ok(())
            })
            .await
    }
}

// --- Protocol helpers ---

/// Whether the server's 12-byte `RFB xxx.yyy\n` greeting means it speaks 3.7 or
/// later, so we answer with 3.8. A minor above 8 (RealVNC announces `003.889`)
/// is treated as 3.8, as RFC 6143 §7.1.1 directs; a missing or odd greeting
/// falls back to 3.3.
fn speaks_rfb_38(greeting: &str) -> bool {
    let Some(rest) = greeting.trim().strip_prefix("RFB ") else {
        return false;
    };
    let Some((major, minor)) = rest.split_once('.') else {
        return false;
    };
    match (major.parse::<u32>(), minor.parse::<u32>()) {
        (Ok(major), _) if major > 3 => true,
        (Ok(3), Ok(minor)) => minor >= 7,
        _ => false,
    }
}

#[cfg(test)]
mod version_tests {
    use super::speaks_rfb_38;

    #[test]
    fn picks_the_right_protocol_version() {
        assert!(speaks_rfb_38("RFB 003.008\n"));
        assert!(speaks_rfb_38("RFB 003.007\n"));
        assert!(speaks_rfb_38("RFB 003.889\n")); // RealVNC
        assert!(!speaks_rfb_38("RFB 003.003\n"));
        assert!(!speaks_rfb_38("RFB 003.006\n"));
        assert!(!speaks_rfb_38("garbage\n"));
    }

    /// As TightVNC does it: an authentication method we do not know comes
    /// first, and a list of features follows the server's description.
    #[tokio::test]
    async fn a_tight_login_reaches_the_screen() {
        use super::{TlsPolicy, VncClient};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let capability = |code: u32| [&code.to_be_bytes()[..], b"TGHTFEATURES"].concat();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            let (mut s, _) = listener.accept().await.unwrap();
            s.write_all(b"RFB 003.008\n").await.unwrap();
            let mut version = [0; 12];
            s.read_exact(&mut version).await.unwrap();
            s.write_all(&[1, 16]).await.unwrap();
            assert_eq!(s.read_u8().await.unwrap(), 16);
            // No tunnels; two ways to log in.
            s.write_all(&[0, 0, 0, 0, 0, 0, 0, 2]).await.unwrap();
            s.write_all(&capability(1133)).await.unwrap();
            s.write_all(&capability(2)).await.unwrap();
            assert_eq!(s.read_u32().await.unwrap(), 2);
            s.write_all(&[7; 16]).await.unwrap(); // challenge
            let mut answer = [0; 16];
            s.read_exact(&mut answer).await.unwrap();
            s.write_all(&[0; 4]).await.unwrap(); // accepted
            assert_eq!(s.read_u8().await.unwrap(), 1);
            // 2x1 pixels, a pixel format, and the name "pc".
            s.write_all(&[0, 2, 0, 1]).await.unwrap();
            s.write_all(&[32, 24, 0, 1, 0, 255, 0, 255, 0, 255, 16, 8, 0, 0, 0, 0])
                .await
                .unwrap();
            s.write_all(b"\0\0\0\x02pc").await.unwrap();
            // One server message, two client messages, one encoding.
            s.write_all(&[0, 1, 0, 2, 0, 1, 0, 0]).await.unwrap();
            for code in [100, 101, 102, 7] {
                s.write_all(&capability(code)).await.unwrap();
            }
            // An update with one raw rectangle.
            s.write_all(&[0, 0, 0, 1, 0, 0, 0, 0, 0, 2, 0, 1, 0, 0, 0, 0])
                .await
                .unwrap();
            s.write_all(&[9; 8]).await.unwrap();
            s
        });
        let client = VncClient::connect_as(
            "127.0.0.1",
            port,
            None,
            Some("secret"),
            TlsPolicy::Prefer,
        )
        .await
        .unwrap();
        client.wait_for_update_after(0, 2_000).await.unwrap();
        assert!(!client.encrypted);
        drop(server.await.unwrap());
    }

    #[tokio::test]
    async fn a_refusal_is_reported_even_when_encryption_is_required() {
        use super::{TlsPolicy, VncClient, VncError};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let (mut s, _) = listener.accept().await.unwrap();
            // What RealVNC and TigerVNC send to a client they have blocked.
            s.write_all(b"RFB 003.003\n\0\0\0\0\0\0\0\x1aToo many security failures")
                .await
                .unwrap();
            let _ = s.read_to_end(&mut Vec::new()).await;
        });
        let refused =
            VncClient::connect_with_policy("127.0.0.1", port, None, TlsPolicy::Require).await;
        assert!(
            matches!(refused, Err(VncError::AuthFailed(m)) if m == "Too many security failures")
        );
    }
}

/// Read a length-prefixed text field (a failure reason) from the server.
async fn read_reason(reader: &mut VncReader) -> Result<String> {
    let len = checked_len(reader.read_u32().await?, MAX_TEXT_LEN, "reason string")?;
    let mut msg = vec![0u8; len];
    reader.read_exact(&mut msg).await?;
    Ok(String::from_utf8_lossy(&msg).into())
}

async fn read_server_init(reader: &mut VncReader) -> Result<ServerInfo> {
    let width = reader.read_u16().await?;
    let height = reader.read_u16().await?;

    let bpp = reader.read_u8().await?;
    let depth = reader.read_u8().await?;
    let big_endian = reader.read_u8().await? != 0;
    let true_colour = reader.read_u8().await? != 0;
    let red_max = reader.read_u16().await?;
    let green_max = reader.read_u16().await?;
    let blue_max = reader.read_u16().await?;
    let red_shift = reader.read_u8().await?;
    let green_shift = reader.read_u8().await?;
    let blue_shift = reader.read_u8().await?;
    let mut _pad = [0u8; 3];
    reader.read_exact(&mut _pad).await?;

    check_dims(width, height, "framebuffer")?;
    let name_len = checked_len(reader.read_u32().await?, MAX_TEXT_LEN, "desktop name")?;
    let mut name_bytes = vec![0u8; name_len];
    reader.read_exact(&mut name_bytes).await?;

    Ok(ServerInfo {
        width,
        height,
        pixel_format: PixelFormat {
            bits_per_pixel: bpp,
            depth,
            big_endian,
            true_colour,
            red_max,
            green_max,
            blue_max,
            red_shift,
            green_shift,
            blue_shift,
        },
        name: String::from_utf8_lossy(&name_bytes).into(),
    })
}

async fn send_set_pixel_format(writer: &mut VncWriter, fmt: &PixelFormat) -> Result<()> {
    let mut buf = BytesMut::with_capacity(20);
    buf.put_u8(MSG_SET_PIXEL_FORMAT);
    buf.put_bytes(0, 3);
    buf.put_u8(fmt.bits_per_pixel);
    buf.put_u8(fmt.depth);
    buf.put_u8(fmt.big_endian as u8);
    buf.put_u8(fmt.true_colour as u8);
    buf.put_u16(fmt.red_max);
    buf.put_u16(fmt.green_max);
    buf.put_u16(fmt.blue_max);
    buf.put_u8(fmt.red_shift);
    buf.put_u8(fmt.green_shift);
    buf.put_u8(fmt.blue_shift);
    buf.put_bytes(0, 3);
    writer.write_all(&buf).await?;
    writer.flush().await?;
    Ok(())
}

async fn send_set_encodings(writer: &mut VncWriter, encodings: &[i32]) -> Result<()> {
    let mut buf = BytesMut::with_capacity(4 + encodings.len() * 4);
    buf.put_u8(MSG_SET_ENCODINGS);
    buf.put_u8(0);
    buf.put_u16(encodings.len() as u16);
    for &enc in encodings {
        buf.put_i32(enc);
    }
    writer.write_all(&buf).await?;
    writer.flush().await?;
    Ok(())
}

async fn send_fb_update_request(
    writer: &mut VncWriter,
    incremental: bool,
    x: u16,
    y: u16,
    w: u16,
    h: u16,
) -> Result<()> {
    let mut buf = [0u8; 10];
    buf[0] = MSG_FB_UPDATE_REQUEST;
    buf[1] = incremental as u8;
    buf[2..4].copy_from_slice(&x.to_be_bytes());
    buf[4..6].copy_from_slice(&y.to_be_bytes());
    buf[6..8].copy_from_slice(&w.to_be_bytes());
    buf[8..10].copy_from_slice(&h.to_be_bytes());
    writer.write_all(&buf).await?;
    writer.flush().await?;
    Ok(())
}

// --- Background reader loop ---

async fn reader_loop(
    mut reader: VncReader,
    framebuffer: Arc<RwLock<Framebuffer>>,
    notify: Arc<Notify>,
    updates: Arc<UpdateCounter>,
    cursor: Arc<RwLock<Option<CursorImage>>>,
    pixel_format: PixelFormat,
    server_clip: Arc<std::sync::Mutex<Option<String>>>,
) -> Result<()> {
    // Decoder state (e.g. the Zlib encoding's inflater) lives for the whole
    // connection — some encodings' compressed streams are never reset.
    let mut state = encodings::DecoderState::new();
    loop {
        let msg_type = reader.read_u8().await?;
        match msg_type {
            0 => {
                handle_fb_update(
                    &mut reader,
                    &framebuffer,
                    &notify,
                    &updates,
                    &cursor,
                    &pixel_format,
                    &mut state,
                )
                .await?
            }
            1 => {
                // SetColourMapEntries — skip
                let _pad = reader.read_u8().await?;
                let _first = reader.read_u16().await?;
                let num = reader.read_u16().await?;
                let mut skip = vec![0u8; num as usize * 6];
                reader.read_exact(&mut skip).await?;
            }
            2 => debug!("Bell"),
            3 => {
                // ServerCutText — the remote's clipboard changed. Latin-1 per the
                // RFB spec. Stash it so the bridge can mirror it into the local
                // clipboard, which is what lets a remote copy be pasted with Ctrl+V.
                let mut _pad = [0u8; 3];
                reader.read_exact(&mut _pad).await?;
                let len = checked_len(reader.read_u32().await?, MAX_TEXT_LEN, "clipboard text")?;
                let mut text = vec![0u8; len];
                reader.read_exact(&mut text).await?;
                let clip: String = text.iter().map(|&b| b as char).collect();
                // Length only: the clipboard often holds a password.
                debug!("Clipboard: {} characters", clip.chars().count());
                if let Ok(mut slot) = server_clip.lock() {
                    *slot = Some(clip);
                }
            }
            n => {
                return Err(VncError::Protocol(format!(
                    "Unknown server message type: {n}"
                )));
            }
        }
    }
}

async fn handle_fb_update(
    reader: &mut VncReader,
    framebuffer: &Arc<RwLock<Framebuffer>>,
    notify: &Arc<Notify>,
    updates: &UpdateCounter,
    cursor: &Arc<RwLock<Option<CursorImage>>>,
    pixel_format: &PixelFormat,
    state: &mut encodings::DecoderState,
) -> Result<()> {
    let _pad = reader.read_u8().await?;
    let num_rects = reader.read_u16().await?;
    // 0xFFFF means "unknown count" — the server signals the true end via the
    // LastRect pseudo-encoding instead of a rectangle count.
    let unbounded = num_rects == 0xFFFF;

    let mut i: u32 = 0;
    loop {
        if !unbounded && i >= num_rects as u32 {
            break;
        }
        let x = reader.read_u16().await?;
        let y = reader.read_u16().await?;
        let w = reader.read_u16().await?;
        let h = reader.read_u16().await?;
        let encoding = reader.read_i32().await?;
        tracing::trace!("rect {i}: {w}x{h} at ({x},{y}), encoding {encoding}");

        // Every size below sizes a buffer; refuse absurd ones up front. A cursor
        // is small by nature, and a screen-size change replaces the framebuffer.
        match encoding {
            ENCODING_LAST_RECT => {}
            ENCODING_CURSOR => {
                if w as usize * h as usize > MAX_CURSOR_PIXELS {
                    return Err(VncError::Protocol(format!("cursor size {w}x{h} too large")));
                }
            }
            ENCODING_DESKTOP_SIZE | ENCODING_EXT_DESKTOP_SIZE => {
                check_dims(w, h, "desktop")?;
            }
            _ => check_dims(w, h, "rectangle")?,
        }

        match encoding {
            ENCODING_LAST_RECT => break,
            ENCODING_RAW => {
                let bpp = pixel_format.bytes_per_pixel();
                let mut data = vec![0u8; w as usize * h as usize * bpp];
                reader.read_exact(&mut data).await?;
                let rgba = encodings::raw::decode(&data, w, h, pixel_format);
                let mut fb = framebuffer.write().await;
                fb.blit_rect(x, y, w, h, &rgba);
            }
            ENCODING_COPY_RECT => {
                let src_x = reader.read_u16().await?;
                let src_y = reader.read_u16().await?;
                let mut fb = framebuffer.write().await;
                encodings::copyrect::apply(&mut fb, x, y, w, h, src_x, src_y);
            }
            ENCODING_HEXTILE => {
                let rgba = encodings::hextile::decode(reader, w, h, pixel_format).await?;
                let mut fb = framebuffer.write().await;
                fb.blit_rect(x, y, w, h, &rgba);
            }
            ENCODING_ZLIB => {
                let rgba = state.zlib.decode(reader, w, h, pixel_format).await?;
                let mut fb = framebuffer.write().await;
                fb.blit_rect(x, y, w, h, &rgba);
            }
            ENCODING_ZRLE => {
                let rgba = state.zrle.decode(reader, w, h, pixel_format).await?;
                let mut fb = framebuffer.write().await;
                fb.blit_rect(x, y, w, h, &rgba);
            }
            ENCODING_TIGHT => {
                let rgba = state.tight.decode(reader, w, h, pixel_format).await?;
                let mut fb = framebuffer.write().await;
                fb.blit_rect(x, y, w, h, &rgba);
            }
            ENCODING_DESKTOP_SIZE => {
                // DesktopSize pseudo-encoding: new dimensions are in w/h, no body bytes.
                // Resize the framebuffer to avoid out-of-bounds access on future updates.
                debug!("DesktopSize pseudo-encoding: new size {w}×{h}");
                let mut fb = framebuffer.write().await;
                *fb = Framebuffer::new(w, h);
            }
            ENCODING_EXT_DESKTOP_SIZE => {
                // Rect header repurposed: x=reason, y=status (0=OK), w/h=new size.
                // Body: screen count + 3 pad bytes, then 16 bytes per screen —
                // we don't need the per-screen layout, just skip it.
                let num_screens = reader.read_u8().await?;
                let mut pad = [0u8; 3];
                reader.read_exact(&mut pad).await?;
                let mut skip = vec![0u8; num_screens as usize * 16];
                reader.read_exact(&mut skip).await?;
                if y == 0 {
                    debug!("ExtendedDesktopSize: new size {w}×{h}");
                    let mut fb = framebuffer.write().await;
                    *fb = Framebuffer::new(w, h);
                }
            }
            ENCODING_CURSOR => {
                if w == 0 || h == 0 {
                    *cursor.write().await = None;
                } else {
                    let rgba = encodings::cursor::decode(reader, w, h, pixel_format).await?;
                    *cursor.write().await = Some(CursorImage {
                        width: w,
                        height: h,
                        hotspot_x: x,
                        hotspot_y: y,
                        rgba,
                    });
                }
            }
            enc => {
                // Unknown / unsupported pseudo-encoding with no defined body length.
                // We cannot safely skip the bytes, so close the connection cleanly.
                warn!("Unsupported encoding {enc} — cannot skip, dropping connection");
                return Err(VncError::UnsupportedEncoding(enc));
            }
        }

        i += 1;
    }

    updates.bump();
    notify.notify_one();
    Ok(())
}

#[cfg(test)]
mod live_tests {
    use super::*;

    /// Log in to real servers and fetch the screen; each must also refuse a
    /// wrong password. `OPTIVNC_SERVERS` holds lines of
    /// `host port user password policy encrypted`, with `-` for no user or no
    /// password, and `true` or `false` for whether the session must be encrypted.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "needs running servers"]
    async fn servers() {
        let list = std::env::var("OPTIVNC_SERVERS").unwrap();
        let mut failed = 0;
        for line in list.lines().filter(|line| !line.trim().is_empty()) {
            let part: Vec<&str> = line.split_whitespace().collect();
            let given = |text: &'static str| (text != "-").then_some(text);
            let user = given(part[2].to_string().leak());
            let password = given(part[3].to_string().leak());
            let policy = match part[4] {
                "require" => TlsPolicy::Require,
                "prefer" => TlsPolicy::Prefer,
                _ => TlsPolicy::Off,
            };
            let port = part[1].parse().unwrap();
            let connect = |password| VncClient::connect_as(part[0], port, user, password, policy);
            let good = async {
                let client = connect(password).await?;
                client.request_update(false).await?;
                client.wait_for_update_after(0, 10_000).await?;
                Ok::<_, VncError>(client.encrypted)
            }
            .await;
            let bad = match password {
                Some(_) => matches!(connect(Some("wrong")).await, Err(VncError::AuthFailed(_))),
                None => true,
            };
            let ok = bad && matches!(good, Ok(encrypted) if encrypted.to_string() == part[5]);
            // Not the whole line: it holds the password.
            println!(
                "{} {}:{port} user {} {}: {good:?}, refuses: {bad}",
                if ok { "ok  " } else { "FAIL" },
                part[0],
                part[2],
                part[4],
            );
            failed += u32::from(!ok);
        }
        assert_eq!(failed, 0);
    }
}
