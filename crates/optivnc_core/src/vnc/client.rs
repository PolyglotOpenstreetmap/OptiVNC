use bytes::{BufMut, BytesMut};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::sync::{Mutex, Notify, OwnedMutexGuard, RwLock};
use tokio::task::JoinHandle;
use tracing::{debug, error, warn};

use super::apple_auth;
use super::auth;
use super::encodings::{self, SUPPORTED_ENCODINGS};
use super::pin_store::STORE_UNAVAILABLE;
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
    /// Why the reader task ended, once it has.
    reader_error: Arc<std::sync::Mutex<Option<VncError>>>,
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
#[derive(Default)]
struct UpdateCounter {
    count: AtomicU64,
    /// Those that brought pixels, not only a cursor or a size.
    pictures: AtomicU64,
    refresh: std::sync::Mutex<Refresh>,
    wake: Notify,
}

/// Requests for the whole screen, numbered from 1.
#[derive(Default)]
struct Refresh {
    requested: u32,
    /// The last one that was answered in full.
    done: u32,
    /// Pixels received since the last request. An update from before it, or
    /// one with only a size, does not add up to a whole screen.
    pixels: u64,
}

impl UpdateCounter {
    fn refresh(&self) -> std::sync::MutexGuard<'_, Refresh> {
        self.refresh.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Count an update that brought `pixels`, on a screen of `screen` pixels.
    fn bump(&self, pixels: u64, screen: u64) {
        if pixels > 0 {
            self.pictures.fetch_add(1, Ordering::Release);
            let mut refresh = self.refresh();
            refresh.pixels = refresh.pixels.saturating_add(pixels);
            if refresh.pixels >= screen {
                refresh.done = refresh.requested;
            }
        }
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

/// How long a server may take to say anything at all.
const GREETING_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);
/// For the whole login: someone may have to allow it at the other end.
const CONNECT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);

/// What one connection attempt may use.
#[derive(Clone, Copy)]
enum Security {
    /// Unencrypted types first.
    Any,
    /// Encrypted types first, or `only` those; VeNCrypt just if `tls`.
    Encrypted { only: bool, tls: bool },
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
        // One limit for all attempts together.
        let login = Self::connect_securely(host, port, username, password, policy);
        tokio::time::timeout(CONNECT_TIMEOUT, login)
            .await
            .map_err(|_| VncError::Timeout(format!("the login at {host}:{port}")))?
    }

    async fn connect_securely(
        host: &str,
        port: u16,
        username: Option<&str>,
        password: Option<&str>,
        policy: TlsPolicy,
    ) -> Result<Self> {
        // Set when the server also offers RSA-AES for the whole session.
        let rsa_aes = AtomicBool::new(false);
        let connect_once = |security: Security| {
            Self::connect_once(host, port, username, password, security, &rsa_aes)
        };
        if policy == TlsPolicy::Off {
            return connect_once(Security::Any).await;
        }
        let only = policy == TlsPolicy::Require;
        let mut result = connect_once(Security::Encrypted { only, tls: true }).await;
        // A changed certificate is never downgraded.
        if let Err(VncError::TlsError(e)) = &result
            && rsa_aes.load(Ordering::Relaxed)
        {
            warn!("TLS connect failed ({e}); retrying with RSA-AES");
            let retried = connect_once(Security::Encrypted { only, tls: false }).await;
            // What is saved may be the certificate, which no RSA key matches:
            // no reason to replace it, nor to go on without encryption.
            if let Err(VncError::CertificateChanged { target, stored, .. }) = &retried
                && stored != STORE_UNAVAILABLE
            {
                return Err(VncError::TlsError(format!(
                    "{e}. The server also offers RSA-AES, but with a key other than the \
                     certificate or key saved for {target}, so it was not used. If you know why \
                     the server's key changed, forget its saved certificate and connect again"
                )));
            }
            result = retried;
        }
        match result {
            Err(VncError::TlsError(e)) if !only => {
                warn!("Encrypted connect failed ({e}); retrying without encryption");
                connect_once(Security::Any).await
            }
            result => result,
        }
    }

    async fn connect_once(
        host: &str,
        port: u16,
        username: Option<&str>,
        password: Option<&str>,
        security: Security,
        rsa_aes: &AtomicBool,
    ) -> Result<Self> {
        let (tls_first, tls_only, use_vencrypt) = match security {
            Security::Any => (false, false, true),
            Security::Encrypted { only, tls } => (true, only, tls),
        };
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
        tokio::time::timeout(GREETING_TIMEOUT, reader.read_exact(&mut ver_buf))
            .await
            .map_err(|_| VncError::Timeout(format!("a VNC greeting from {host}:{port}")))??;
        let server_ver = String::from_utf8_lossy(&ver_buf).to_string();
        debug!("Server version: {}", server_ver.trim());

        // Pick highest version we share with the server
        let version = Version::of(&server_ver);
        let client_ver = match version {
            Version::V38 => "RFB 003.008\n",
            Version::V37 => "RFB 003.007\n",
            Version::V33 => "RFB 003.003\n",
        };
        // Since 3.7 the server lists its login types and the client picks one.
        let picks_type = version != Version::V33;
        writer.write_all(client_ver.as_bytes()).await?;

        // --- Security negotiation ---
        let security_type: u8 = if picks_type {
            // 3.7/3.8: server sends count + list
            let num = reader.read_u8().await?;
            if num == 0 {
                return Err(VncError::Refused(read_reason(&mut reader).await?));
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
            rsa_aes.store(
                ra2_session.is_some() && types.contains(&SECURITY_VENCRYPT),
                Ordering::Relaxed,
            );
            let vencrypt = use_vencrypt && types.contains(&SECURITY_VENCRYPT);
            // RealVNC's own login alone: no encryption setting helps here.
            if types.iter().all(|t| *t == 192) {
                return Err(VncError::UnsupportedSecurity(192));
            }
            if tls_only && !vencrypt && ra2_session.is_none() {
                return Err(VncError::TlsError(
                    "encryption required but the server offers neither VeNCrypt nor RSA-AES"
                        .into(),
                ));
            }
            if tls_first && vencrypt {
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
                    return Err(VncError::Refused(read_reason(&mut reader).await?));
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
        // Whether the server checked nothing, not even inside another type.
        let mut no_login = security_type == SECURITY_NONE;
        match security_type {
            SECURITY_NONE => {
                if picks_type {
                    writer.write_u8(SECURITY_NONE).await?;
                }
                // No challenge for None
            }
            SECURITY_VNC_AUTH => {
                if picks_type {
                    writer.write_u8(SECURITY_VNC_AUTH).await?;
                }
                auth::vnc_challenge(&mut reader, &mut writer, password.unwrap_or("")).await?;
            }
            SECURITY_TIGHT => {
                // Only reachable via the 3.7/3.8 list path, so always send the choice.
                writer.write_u8(SECURITY_TIGHT).await?;
                let chosen = tight_auth::negotiate(&mut reader, &mut writer).await?;
                match chosen {
                    SECURITY_NONE => no_login = true,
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
                    match vencrypt::negotiate(reader, writer, host, port, has_username).await {
                        // A server that hangs up has failed at encryption too.
                        Err(e @ (VncError::Io(_) | VncError::Protocol(_))) => {
                            return Err(VncError::TlsError(e.to_string()));
                        }
                        other => other?,
                    };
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
                let negotiated = ra2::negotiate(
                    reader,
                    writer,
                    host,
                    port,
                    ra2_type,
                    username,
                    password.unwrap_or(""),
                )
                .await;
                (reader, writer) = match negotiated {
                    Err(e @ (VncError::Io(_) | VncError::Protocol(_))) => {
                        return Err(VncError::TlsError(e.to_string()));
                    }
                    other => other?,
                };
            }
        }

        // --- SecurityResult (before 3.8 only after a login) ---
        if version == Version::V38 || !no_login {
            let result = reader.read_u32().await?;
            if result != 0 {
                // Only 3.8 gives a reason, and not every server does.
                let reason = match version {
                    Version::V38 => read_reason(&mut reader).await.ok(),
                    _ => None,
                };
                return Err(VncError::AuthFailed(
                    reason.unwrap_or_else(|| "the server refused the login".into()),
                ));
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
        let updates = Arc::new(UpdateCounter::default());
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
        let reader_error: Arc<std::sync::Mutex<Option<VncError>>> = Arc::default();
        let error_clone = Arc::clone(&reader_error);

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
                // Most fields are a few bytes, and each read is a system call.
                BufReader::with_capacity(64 * 1024, reader),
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
                // Before `_exit` marks the connection lost.
                *error_clone.lock().unwrap_or_else(|e| e.into_inner()) = Some(e);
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
            reader_error,
            updates,
            server_clip,
            encrypted,
        }
    }

    pub async fn request_update(&self, incremental: bool) -> Result<()> {
        // The size as it is once it is our turn to write, but read before the
        // write, whose deadline is not for waiting on this lock.
        let mut w = self.input.lock_writer().await?;
        let (width, height) = {
            let fb = self.framebuffer.read().await;
            (fb.width, fb.height)
        };
        timeout_write(
            &self.input.broken,
            "request_update",
            send_fb_update_request(&mut *w, incremental, 0, 0, width, height),
        )
        .await
    }

    /// Request the whole screen. Returns the number of this request, which
    /// [`Self::refreshed`] reaches once all of it has arrived.
    pub async fn request_refresh(&self) -> Result<u32> {
        let number = {
            let mut refresh = self.updates.refresh();
            refresh.requested = refresh.requested.wrapping_add(1);
            refresh.pixels = 0;
            refresh.requested
        };
        self.request_update(false).await?;
        Ok(number)
    }

    /// The last [`Self::request_refresh`] that was answered in full, 0 before
    /// the first.
    pub fn refreshed(&self) -> u32 {
        self.updates.refresh().done
    }

    /// Fetch the whole screen and wait until its pixels are here. A server may
    /// first answer with only a cursor or its screen size (TigerVNC does so
    /// every time); the pixels then come with the next request.
    pub async fn fetch_screen(&self, timeout_ms: u64) -> Result<()> {
        let pictures = || self.updates.pictures.load(Ordering::Acquire);
        let before = pictures();
        let fetch = async {
            let mut seen = self.update_count();
            self.request_update(false).await?;
            loop {
                self.wait_for_update_after(seen, timeout_ms).await?;
                seen = self.update_count();
                if pictures() > before {
                    return Ok(());
                }
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
                self.request_update(true).await?;
            }
        };
        tokio::time::timeout(std::time::Duration::from_millis(timeout_ms), fetch)
            .await
            .map_err(|_| VncError::Timeout("the screen".into()))?
    }

    /// Close the connection now, also for operations still running: they fail
    /// at their next step instead of going on until they are done.
    pub fn close(&self) {
        self.input.broken.store(true, Ordering::Relaxed);
        self.reader_task.abort();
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
        let mut buf = Vec::with_capacity(8 + bytes.len());
        buf.push(6); // ClientCutText
        buf.extend_from_slice(&[0, 0, 0]);
        buf.extend_from_slice(&(bytes.len() as u32).to_be_bytes());
        buf.extend_from_slice(&bytes);
        self.input.write_long("send_client_cut_text", &buf).await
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

    /// Why the connection was lost, for the user. Only means something once
    /// [`Self::is_connected`] is false.
    pub fn lost_reason(&self) -> String {
        match &*self.reader_error.lock().unwrap_or_else(|e| e.into_inner()) {
            Some(VncError::Io(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                "the server closed it".into()
            }
            Some(e) => e.to_string(),
            None => "the server stopped answering".into(),
        }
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
    let unfinished = BreakOnDrop(broken);
    let result = match tokio::time::timeout(WRITE_TIMEOUT, fut).await {
        Ok(r) => r,
        Err(_) => Err(VncError::Timeout(format!("{what} (network write stalled)"))),
    };
    if result.is_ok() {
        std::mem::forget(unfinished);
    }
    result
}

/// Marks the connection broken unless the write was finished; also when its
/// caller was cancelled halfway.
struct BreakOnDrop<'a>(&'a AtomicBool);

impl Drop for BreakOnDrop<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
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
        let guard = self.lock_writer().await?;
        timeout_write(&self.broken, what, op(guard)).await
    }

    async fn lock_writer(&self) -> Result<OwnedMutexGuard<VncWriter>> {
        if self.broken.load(Ordering::Relaxed) {
            return Err(VncError::ConnectionClosed);
        }
        let writer = self.writer.upgrade().ok_or(VncError::ConnectionClosed)?;
        let guard = writer.lock_owned().await;
        // An earlier holder may have timed out while we waited.
        if self.broken.load(Ordering::Relaxed) {
            return Err(VncError::ConnectionClosed);
        }
        Ok(guard)
    }

    /// Send a message that may be large. The deadline is for each part, so a
    /// slow link is not taken for a stalled one.
    async fn write_long(&self, what: &str, message: &[u8]) -> Result<()> {
        let mut w = self.lock_writer().await?;
        let unfinished = BreakOnDrop(&self.broken);
        for part in message.chunks(16 * 1024) {
            // Closed meanwhile.
            if self.broken.load(Ordering::Relaxed) {
                return Err(VncError::ConnectionClosed);
            }
            timeout_write(&self.broken, what, async {
                w.write_all(part).await?;
                w.flush().await?;
                Ok(())
            })
            .await?;
        }
        std::mem::forget(unfinished);
        Ok(())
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

/// The protocol version to speak with a server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Version {
    V33,
    V37,
    V38,
}

impl Version {
    /// From the server's 12-byte `RFB xxx.yyy\n` greeting. A minor above 8
    /// (RealVNC announces `003.889`) is treated as 3.8, as RFC 6143 §7.1.1
    /// directs; a missing or odd greeting falls back to 3.3.
    fn of(greeting: &str) -> Self {
        let numbers = greeting
            .trim()
            .strip_prefix("RFB ")
            .and_then(|rest| rest.split_once('.'));
        let Some((major, minor)) = numbers else {
            return Self::V33;
        };
        match (major.parse::<u32>(), minor.parse::<u32>()) {
            (Ok(major), _) if major > 3 => Self::V38,
            (Ok(3), Ok(minor)) if minor >= 8 => Self::V38,
            (Ok(3), Ok(7)) => Self::V37,
            _ => Self::V33,
        }
    }
}

#[cfg(test)]
mod version_tests {
    use super::Version;

    #[test]
    fn picks_the_right_protocol_version() {
        for (greeting, version) in [
            ("RFB 003.008\n", Version::V38),
            ("RFB 003.007\n", Version::V37),
            ("RFB 003.889\n", Version::V38), // RealVNC
            ("RFB 003.003\n", Version::V33),
            ("RFB 003.006\n", Version::V33),
            ("garbage\n", Version::V33),
        ] {
            assert_eq!(Version::of(greeting), version, "{greeting}");
        }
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
            matches!(refused, Err(VncError::Refused(m)) if m == "Too many security failures")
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
    mut reader: impl AsyncRead + Unpin,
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

/// Start over with an empty screen, unless the size is the one it has: servers
/// also announce that, and do not send the picture again.
async fn resize(framebuffer: &RwLock<Framebuffer>, w: u16, h: u16) {
    let mut fb = framebuffer.write().await;
    if (fb.width, fb.height) != (w, h) {
        *fb = Framebuffer::new(w, h);
    }
}

async fn handle_fb_update(
    reader: &mut (impl AsyncRead + Unpin),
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

    let mut pixels = 0u64;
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

        if !matches!(
            encoding,
            ENCODING_LAST_RECT
                | ENCODING_CURSOR
                | ENCODING_DESKTOP_SIZE
                | ENCODING_EXT_DESKTOP_SIZE
        ) {
            pixels += u64::from(w) * u64::from(h);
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
                debug!("DesktopSize pseudo-encoding: new size {w}×{h}");
                resize(framebuffer, w, h).await;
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
                    resize(framebuffer, w, h).await;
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

    let screen = {
        let fb = framebuffer.read().await;
        u64::from(fb.width) * u64::from(fb.height)
    };
    updates.bump(pixels, screen);
    notify.notify_one();
    Ok(())
}

/// Against scripted servers with a 2x1 screen.
#[cfg(test)]
mod hostile_tests;

#[cfg(test)]
// The guard of the pin store, which keeps other tests out until the end.
#[allow(clippy::await_holding_lock)]
mod scripted_tests {
    use super::*;
    use std::time::Duration;
    use tokio::net::TcpListener;

    async fn listen() -> (TcpListener, u16) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        (listener, port)
    }

    /// Greet, offer login `types` and return the one the client picks.
    async fn offer(listener: &TcpListener, greeting: &[u8; 12], types: &[u8]) -> (TcpStream, u8) {
        let (mut s, _) = listener.accept().await.unwrap();
        s.write_all(greeting).await.unwrap();
        let mut version = [0; 12];
        s.read_exact(&mut version).await.unwrap();
        assert_eq!(&version, greeting);
        s.write_u8(types.len() as u8).await.unwrap();
        s.write_all(types).await.unwrap();
        let picked = s.read_u8().await.unwrap();
        (s, picked)
    }

    async fn server_init(s: &mut TcpStream) {
        s.read_u8().await.unwrap();
        s.write_all(&[0, 2, 0, 1]).await.unwrap();
        s.write_all(&[32, 24, 0, 1, 0, 255, 0, 255, 0, 255, 16, 8, 0, 0, 0, 0])
            .await
            .unwrap();
        s.write_u32(0).await.unwrap();
        // Our pixel format and encodings.
        let mut setup = vec![0; 20 + 4 + 4 * SUPPORTED_ENCODINGS.len()];
        s.read_exact(&mut setup).await.unwrap();
    }

    /// The incremental flag of the next update request.
    async fn request(s: &mut TcpStream) -> u8 {
        let mut request = [0; 10];
        s.read_exact(&mut request).await.unwrap();
        assert_eq!(request[0], MSG_FB_UPDATE_REQUEST);
        request[1]
    }

    /// One update that only repeats the size of the screen.
    fn same_size() -> Vec<u8> {
        let mut update = vec![0, 0, 0, 1, 0, 0, 0, 0, 0, 2, 0, 1];
        update.extend(ENCODING_EXT_DESKTOP_SIZE.to_be_bytes());
        update.extend([1, 0, 0, 0]);
        update.extend([0; 16]);
        update
    }

    fn white() -> Vec<u8> {
        let mut update = vec![0, 0, 0, 1, 0, 0, 0, 0, 0, 2, 0, 1, 0, 0, 0, 0];
        update.extend([255; 8]);
        update
    }

    async fn connect(port: u16, policy: TlsPolicy) -> Result<VncClient> {
        VncClient::connect_as("127.0.0.1", port, None, Some("x"), policy).await
    }

    #[tokio::test]
    async fn a_realvnc_only_login_is_not_blamed_on_encryption() {
        for policy in [TlsPolicy::Require, TlsPolicy::Prefer, TlsPolicy::Off] {
            let (listener, port) = listen().await;
            let server = tokio::spawn(async move {
                let (mut s, _) = listener.accept().await.unwrap();
                s.write_all(b"RFB 003.008\n").await.unwrap();
                s.read_exact(&mut [0; 12]).await.unwrap();
                s.write_all(&[1, 192]).await.unwrap();
                // Until the client hangs up, without having picked anything.
                assert!(s.read_u8().await.is_err());
            });
            let refused = connect(port, policy).await.err();
            assert!(
                matches!(refused, Some(VncError::UnsupportedSecurity(192))),
                "{refused:?}"
            );
            server.await.unwrap();
        }
    }

    /// As TigerVNC does it: every full request is answered with the size
    /// first, and the pixels come with the next one.
    #[tokio::test]
    async fn fetching_the_screen_waits_for_pixels_and_keeps_the_old_ones() {
        let (listener, port) = listen().await;
        let server = tokio::spawn(async move {
            let (mut s, _) = offer(&listener, b"RFB 003.008\n", &[1]).await;
            s.write_u32(0).await.unwrap();
            server_init(&mut s).await;
            for _ in 0..2 {
                assert_eq!(request(&mut s).await, 0);
                s.write_all(&same_size()).await.unwrap();
                assert_eq!(request(&mut s).await, 1);
                tokio::time::sleep(Duration::from_millis(100)).await;
                s.write_all(&white()).await.unwrap();
            }
            s
        });
        let client = connect(port, TlsPolicy::Off).await.unwrap();
        let white = (255, 255, 255, 255);
        client.fetch_screen(5_000).await.unwrap();
        assert_eq!(client.framebuffer.read().await.get_pixel(1, 0), white);
        let seen = client.update_count();
        let (fetched, ()) = tokio::join!(client.fetch_screen(5_000), async {
            client.wait_for_update_after(seen, 5_000).await.unwrap();
            // Only the size has come yet; the picture must not go black.
            assert_eq!(client.framebuffer.read().await.get_pixel(1, 0), white);
        });
        fetched.unwrap();
        server.await.unwrap();
    }

    /// Only a whole screen answers a refresh: not the size, and not an area
    /// that was still under way when it was asked for.
    #[tokio::test]
    async fn a_refresh_is_done_when_the_whole_screen_has_arrived() {
        let (listener, port) = listen().await;
        let (go, mut next) = tokio::sync::mpsc::unbounded_channel::<Vec<u8>>();
        let server = tokio::spawn(async move {
            let (mut s, _) = offer(&listener, b"RFB 003.008\n", &[1]).await;
            s.write_u32(0).await.unwrap();
            server_init(&mut s).await;
            while let Some(update) = next.recv().await {
                s.write_all(&update).await.unwrap();
            }
        });
        let client = connect(port, TlsPolicy::Off).await.unwrap();
        let answer = async |update: Vec<u8>| {
            let seen = client.update_count();
            go.send(update).unwrap();
            client.wait_for_update_after(seen, 5_000).await.unwrap();
            client.refreshed()
        };
        let mut one_pixel = vec![0, 0, 0, 1, 0, 0, 0, 0, 0, 1, 0, 1, 0, 0, 0, 0];
        one_pixel.extend([9; 4]);
        assert_eq!(answer(white().to_vec()).await, 0, "nothing was asked for");
        assert_eq!(client.request_refresh().await.unwrap(), 1);
        assert_eq!(answer(same_size().to_vec()).await, 0);
        assert_eq!(answer(one_pixel).await, 0);
        assert_eq!(answer(white().to_vec()).await, 1);
        assert_eq!(client.request_refresh().await.unwrap(), 2);
        assert_eq!(client.refreshed(), 1);
        assert_eq!(answer(white().to_vec()).await, 2);
        drop(go);
        server.await.unwrap();
    }

    #[tokio::test]
    async fn a_connection_lost_before_the_picture_is_an_error() {
        let (listener, port) = listen().await;
        tokio::spawn(async move {
            let (mut s, _) = offer(&listener, b"RFB 003.008\n", &[1]).await;
            s.write_u32(0).await.unwrap();
            server_init(&mut s).await;
        });
        let client = connect(port, TlsPolicy::Off).await.unwrap();
        assert!(!matches!(
            client.fetch_screen(5_000).await,
            Ok(()) | Err(VncError::Timeout(_))
        ));
    }

    /// Stops the clock once connected, so that only the time limits pass.
    #[tokio::test]
    async fn a_silent_server_does_not_hang_the_client() {
        for greets in [false, true] {
            let (listener, port) = listen().await;
            let server = tokio::spawn(async move {
                let (mut s, _) = listener.accept().await.unwrap();
                if greets {
                    s.write_all(b"RFB 003.008\n").await.unwrap();
                    s.read_exact(&mut [0; 12]).await.unwrap();
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
                tokio::time::pause();
                std::future::pending::<()>().await;
                drop(s);
            });
            let error = connect(port, TlsPolicy::Require).await.err().unwrap();
            let expected = if greets { "login" } else { "greeting" };
            assert!(
                matches!(&error, VncError::Timeout(what) if what.contains(expected)),
                "{error}"
            );
            server.abort();
            tokio::time::resume();
        }
    }

    #[tokio::test]
    async fn rfb_37_sends_no_result_without_a_login_and_no_reason() {
        let (listener, port) = listen().await;
        let server = tokio::spawn(async move {
            let (mut s, _) = offer(&listener, b"RFB 003.007\n", &[1]).await;
            server_init(&mut s).await;
            let (mut s, picked) = offer(&listener, b"RFB 003.007\n", &[2]).await;
            assert_eq!(picked, SECURITY_VNC_AUTH);
            s.write_all(&[7; 16]).await.unwrap();
            s.read_exact(&mut [0; 16]).await.unwrap();
            s.write_u32(1).await.unwrap();
        });
        connect(port, TlsPolicy::Off).await.unwrap();
        let refused = connect(port, TlsPolicy::Off).await;
        assert!(matches!(refused, Err(VncError::AuthFailed(_))));
        server.await.unwrap();
    }

    /// The types picked when VeNCrypt fails, one per connection.
    async fn picks(policy: TlsPolicy, types: &'static [u8], hang_up: bool) -> Vec<u8> {
        let (listener, port) = listen().await;
        let server = tokio::spawn(async move {
            let mut picks = Vec::new();
            loop {
                let (mut s, picked) = offer(&listener, b"RFB 003.008\n", types).await;
                picks.push(picked);
                if picked != SECURITY_VENCRYPT {
                    return picks;
                }
                if !hang_up {
                    // A version of VeNCrypt that nobody speaks.
                    s.write_all(&[9, 9]).await.unwrap();
                }
            }
        });
        assert!(connect(port, policy).await.is_err());
        server.await.unwrap()
    }

    #[tokio::test]
    async fn other_encryption_is_tried_before_none() {
        let types = &[SECURITY_VENCRYPT, SECURITY_RA2, SECURITY_VNC_AUTH];
        for policy in [TlsPolicy::Prefer, TlsPolicy::Require] {
            let expected = [SECURITY_VENCRYPT, SECURITY_RA2];
            assert_eq!(picks(policy, types, false).await[..2], expected);
        }
    }

    #[tokio::test]
    async fn prefer_falls_back_when_rsa_aes_fails_too() {
        let (listener, port) = listen().await;
        let types = &[SECURITY_RA2, SECURITY_VNC_AUTH];
        let server = tokio::spawn(async move {
            let (s, first) = offer(&listener, b"RFB 003.008\n", types).await;
            drop(s);
            [first, offer(&listener, b"RFB 003.008\n", types).await.1]
        });
        assert!(connect(port, TlsPolicy::Prefer).await.is_err());
        assert_eq!(&server.await.unwrap(), types);
    }

    #[tokio::test]
    async fn prefer_falls_back_when_the_server_hangs_up() {
        let types = &[SECURITY_VENCRYPT, SECURITY_VNC_AUTH];
        assert_eq!(picks(TlsPolicy::Prefer, types, true).await, types);
    }

    /// The saved pin is the certificate's, so the server's RSA key never
    /// matches it. That says nothing about the certificate.
    #[tokio::test]
    async fn a_failed_tls_is_not_taken_for_a_changed_certificate() {
        let _store = vencrypt::test_store();
        for policy in [TlsPolicy::Prefer, TlsPolicy::Require] {
            let (listener, port) = listen().await;
            assert!(vencrypt::pin_certificate("127.0.0.1", port, "ab"));
            let server = async {
                let types = [SECURITY_VENCRYPT, SECURITY_RA2, SECURITY_NONE];
                let (mut s, _) = offer(&listener, b"RFB 003.008\n", &types).await;
                s.write_all(&[9, 9]).await.unwrap();
                rsa_key(&listener, &types).await
            };
            let (client, _) = tokio::join!(connect(port, policy), server);
            let error = client.err().unwrap();
            assert!(
                matches!(&error, VncError::TlsError(e) if e.contains("VeNCrypt version 9.9")),
                "{error}"
            );
            // The way on when the saved one was the server's old key.
            assert!(error.to_string().contains("forget its saved certificate"), "{error}");
            let again = tokio::time::timeout(Duration::from_millis(100), listener.accept()).await;
            assert!(again.is_err(), "connected a third time");
            // Still the certificate's.
            assert!(vencrypt::KeyPin::check("127.0.0.1", port, b"key").is_err());
            assert!(vencrypt::clear_pin("127.0.0.1", port));
        }
    }

    /// Without a failed TLS before it, a changed RSA key is reported as such.
    #[tokio::test]
    async fn a_changed_rsa_key_is_reported() {
        let _store = vencrypt::test_store();
        let (listener, port) = listen().await;
        assert!(vencrypt::pin_certificate("127.0.0.1", port, "ab"));
        let types = [SECURITY_RA2, SECURITY_NONE];
        let (client, _) =
            tokio::join!(connect(port, TlsPolicy::Prefer), rsa_key(&listener, &types));
        assert!(matches!(client.err(), Some(VncError::CertificateChanged { .. })));
        assert!(vencrypt::clear_pin("127.0.0.1", port));
    }

    /// Take a connection that picks RSA-AES and send some key for it.
    async fn rsa_key(listener: &TcpListener, types: &[u8]) {
        let (mut s, picked) = offer(listener, b"RFB 003.008\n", types).await;
        assert_eq!(picked, SECURITY_RA2);
        let mut modulus = [0xff; 256];
        modulus[0] = 0xc0;
        let mut exponent = [0; 256];
        exponent[253..].copy_from_slice(&[1, 0, 1]);
        s.write_u32(2048).await.unwrap();
        s.write_all(&modulus).await.unwrap();
        s.write_all(&exponent).await.unwrap();
        let _ = s.read_to_end(&mut Vec::new()).await;
    }

    /// The offer changes between the two attempts: no encryption the client can
    /// use is left, and `Require` must not settle for less.
    #[tokio::test]
    async fn require_never_settles_for_an_unencrypted_login() {
        let (listener, port) = listen().await;
        let server = tokio::spawn(async move {
            let greeting = b"RFB 003.008\n";
            let types = [SECURITY_VENCRYPT, SECURITY_RA2, SECURITY_NONE];
            let (mut s, _) = offer(&listener, greeting, &types).await;
            s.write_all(&[9, 9]).await.unwrap();
            let (mut s, _) = listener.accept().await.unwrap();
            s.write_all(greeting).await.unwrap();
            s.read_exact(&mut [0; 12]).await.unwrap();
            s.write_all(&[2, SECURITY_VENCRYPT, SECURITY_NONE]).await.unwrap();
            // The client leaves without picking anything.
            s.read_u8().await.is_err()
        });
        assert!(matches!(
            connect(port, TlsPolicy::Require).await,
            Err(VncError::TlsError(_))
        ));
        assert!(server.await.unwrap());
    }

    /// A server's key and certificate, self-signed.
    #[cfg(not(windows))]
    fn identity() -> (openssl::pkey::PKey<openssl::pkey::Private>, openssl::x509::X509) {
        use openssl::{asn1::Asn1Time, hash::MessageDigest, pkey::PKey, rsa::Rsa, x509};
        let key = PKey::from_rsa(Rsa::generate(2048).unwrap()).unwrap();
        let mut name = x509::X509Name::builder().unwrap();
        name.append_entry_by_text("CN", "test").unwrap();
        let name = name.build();
        let mut certificate = x509::X509::builder().unwrap();
        certificate.set_version(2).unwrap();
        certificate.set_subject_name(&name).unwrap();
        certificate.set_issuer_name(&name).unwrap();
        certificate.set_pubkey(&key).unwrap();
        certificate.set_not_before(&Asn1Time::days_from_now(0).unwrap()).unwrap();
        certificate.set_not_after(&Asn1Time::days_from_now(1).unwrap()).unwrap();
        certificate.sign(&key, MessageDigest::sha256()).unwrap();
        (key, certificate.build())
    }

    #[cfg(not(windows))]
    fn fingerprint(certificate: &openssl::x509::X509) -> String {
        let digest = certificate.digest(openssl::hash::MessageDigest::sha256()).unwrap();
        digest.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// Take one VeNCrypt connection with a certificate and show a screen.
    #[cfg(not(windows))]
    async fn serve_tls(
        listener: &TcpListener,
        (key, certificate): &(openssl::pkey::PKey<openssl::pkey::Private>, openssl::x509::X509),
    ) -> std::io::Result<()> {
        use openssl::ssl::{Ssl, SslAcceptor, SslMethod};
        let types = [SECURITY_VENCRYPT, SECURITY_NONE];
        let (mut s, picked) = offer(listener, b"RFB 003.008\n", &types).await;
        assert_eq!(picked, SECURITY_VENCRYPT);
        s.write_all(&[0, 2]).await?;
        s.read_exact(&mut [0; 2]).await?;
        s.write_all(&[0, 1]).await?;
        s.write_u32(vencrypt::SUBTYPE_X509_NONE).await?;
        s.read_u32().await?;
        s.write_u8(1).await?;
        let mut acceptor = SslAcceptor::mozilla_intermediate_v5(SslMethod::tls()).unwrap();
        acceptor.set_private_key(key).unwrap();
        acceptor.set_certificate(certificate).unwrap();
        let ssl = Ssl::new(acceptor.build().context()).unwrap();
        let mut s = tokio_openssl::SslStream::new(ssl, s).unwrap();
        std::pin::Pin::new(&mut s).accept().await.map_err(std::io::Error::other)?;
        s.write_u32(0).await?;
        s.read_u8().await?;
        s.write_all(&[0, 2, 0, 1]).await?;
        s.write_all(&[32, 24, 0, 1, 0, 255, 0, 255, 0, 255, 16, 8, 0, 0, 0, 0]).await?;
        s.write_u32(0).await?;
        let _ = s.read_to_end(&mut Vec::new()).await;
        Ok(())
    }

    #[cfg(not(windows))]
    #[tokio::test]
    async fn a_changed_certificate_is_reported_and_never_downgraded() {
        let _store = vencrypt::test_store();
        let (pinned, other) = (identity(), identity());
        let (listener, port) = listen().await;
        assert!(vencrypt::pin_certificate("127.0.0.1", port, &fingerprint(&pinned.1)));

        let (client, served) =
            tokio::join!(connect(port, TlsPolicy::Prefer), serve_tls(&listener, &other));
        assert!(served.is_err());
        match client.err() {
            Some(VncError::CertificateChanged { stored, presented, .. }) => {
                assert_eq!(stored, fingerprint(&pinned.1));
                assert_eq!(presented, fingerprint(&other.1));
            }
            other => panic!("{other:?}"),
        }
        let again = tokio::time::timeout(Duration::from_millis(100), listener.accept()).await;
        assert!(again.is_err(), "connected a second time");

        let (client, ()) = tokio::join!(
            async { connect(port, TlsPolicy::Prefer).await.map(|c| c.encrypted) },
            async { serve_tls(&listener, &pinned).await.unwrap() }
        );
        assert!(client.unwrap());
        assert!(vencrypt::clear_pin("127.0.0.1", port));
    }

    #[tokio::test]
    async fn closing_stops_a_large_clipboard() {
        let (client, mut peer) = piped();
        let client = Arc::new(client);
        let sender = Arc::clone(&client);
        let send = tokio::spawn(async move {
            sender.send_client_cut_text(&"x".repeat(200_000)).await
        });
        peer.read_exact(&mut [0; 100]).await.unwrap();
        client.close();
        let mut read = 0;
        while !send.is_finished() {
            let mut part = [0; 1000];
            tokio::select! {
                n = peer.read(&mut part) => read += n.unwrap(),
                () = tokio::time::sleep(Duration::from_millis(5)) => {}
            }
        }
        assert!(send.await.unwrap().is_err());
        assert!(read < 40_000, "{read} more bytes");
    }

    /// Gives what it holds and then nothing more; counts how often it is read.
    struct Counted {
        data: std::io::Cursor<Vec<u8>>,
        reads: Arc<AtomicU64>,
    }

    impl tokio::io::AsyncRead for Counted {
        fn poll_read(
            mut self: std::pin::Pin<&mut Self>,
            cx: &mut std::task::Context<'_>,
            buf: &mut tokio::io::ReadBuf<'_>,
        ) -> std::task::Poll<std::io::Result<()>> {
            if self.data.position() == self.data.get_ref().len() as u64 {
                return std::task::Poll::Pending;
            }
            self.reads.fetch_add(1, Ordering::Relaxed);
            std::pin::Pin::new(&mut self.data).poll_read(cx, buf)
        }
    }

    /// Each read is a system call, and an update can have thousands of fields.
    #[tokio::test]
    async fn many_small_rectangles_take_few_reads() {
        const RECTS: u16 = 1000;
        let mut update = vec![0, 0];
        update.extend(RECTS.to_be_bytes());
        for i in 0..RECTS {
            update.extend([0, (i % 2) as u8, 0, 0, 0, 1, 0, 1, 0, 0, 0, 0]);
            update.extend([255; 4]);
        }
        let reads = Arc::new(AtomicU64::new(0));
        let from = Counted {
            data: std::io::Cursor::new(update),
            reads: Arc::clone(&reads),
        };
        let stream = Box::new(tokio::io::join(from, tokio::io::sink())) as BoxedStream;
        let (r, w) = tokio::io::split(stream);
        let info = ServerInfo {
            width: 2,
            height: 1,
            name: String::new(),
            pixel_format: PixelFormat::rgba32(),
        };
        let client = VncClient::start(r, w, info, PixelFormat::rgba32(), false);
        client.wait_for_update_after(0, 5_000).await.unwrap();
        assert_eq!(client.framebuffer.read().await.get_pixel(1, 0), (255, 255, 255, 255));
        let reads = reads.load(Ordering::Relaxed);
        assert!(reads < 10, "{reads} reads");
    }

    fn piped() -> (VncClient, tokio::io::DuplexStream) {
        let (ours, theirs) = tokio::io::duplex(1024);
        let (r, w) = tokio::io::split(Box::new(ours) as BoxedStream);
        let info = ServerInfo {
            width: 2,
            height: 1,
            name: String::new(),
            pixel_format: PixelFormat::rgba32(),
        };
        let client = VncClient::start(r, w, info, PixelFormat::rgba32(), false);
        (client, theirs)
    }

    #[tokio::test(start_paused = true)]
    async fn a_large_clipboard_may_take_longer_than_one_write() {
        let (client, mut peer) = piped();
        let text = "x".repeat(200_000);
        let reader = tokio::spawn(async move {
            let mut message = vec![0; 200_008];
            for part in message.chunks_mut(10_000) {
                tokio::time::sleep(Duration::from_secs(1)).await;
                peer.read_exact(part).await.unwrap();
            }
            (message, peer)
        });
        client.send_client_cut_text(&text).await.unwrap();
        let (message, _peer) = reader.await.unwrap();
        assert_eq!(&message[8..], text.as_bytes());
        assert!(client.is_connected());
    }

    #[tokio::test]
    async fn a_send_cancelled_halfway_closes_the_connection() {
        let (client, _peer) = piped();
        let text = "x".repeat(200_000);
        let send = client.send_client_cut_text(&text);
        let cancelled = tokio::time::timeout(Duration::from_millis(50), send).await;
        assert!(cancelled.is_err());
        assert!(!client.is_connected());
        assert!(client.send_key(1, true).await.is_err());
    }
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
