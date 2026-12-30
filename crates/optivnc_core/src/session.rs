//! Headless session API: connect, framebuffer updates, pointer, keyboard,
//! text, clipboard and screenshots. No macro or OCR logic lives here.

use std::sync::Arc;
use std::time::Duration;
use tracing::debug;

use crate::error::Result;
use crate::framebuffer::Framebuffer;
use crate::input::{button, keysym};
use crate::vnc::{InputHandle, TlsPolicy, VncClient};

/// A connected VNC session with a keepalive task.
pub struct Session {
    pub client: VncClient,
    keepalive: tokio::task::JoinHandle<()>,
    /// Serializes whole input operations so concurrent callers cannot
    /// interleave their key or button sequences.
    input_lock: Arc<tokio::sync::Mutex<()>>,
}

impl Drop for Session {
    fn drop(&mut self) {
        self.keepalive.abort();
    }
}

/// Keys and buttons a sequence has pressed and not yet released. Whatever is
/// still held when the guard is dropped (the operation was cancelled) is
/// released by a spawned best-effort task.
struct Held {
    input: InputHandle,
    items: Vec<HeldItem>,
    /// The session's input lock for the whole operation. If the operation is
    /// cancelled with keys still down, it moves into the release task so no
    /// later input can start before the releases are sent.
    op: Option<tokio::sync::OwnedMutexGuard<()>>,
}

#[derive(Clone, Copy)]
enum HeldItem {
    Key(u32),
    Pointer(u16, u16),
}

impl Held {
    fn new(input: InputHandle, op: tokio::sync::OwnedMutexGuard<()>) -> Self {
        Self {
            input,
            items: Vec::new(),
            op: Some(op),
        }
    }

    async fn press_key(&mut self, sym: u32) -> Result<()> {
        // Recorded first: a cancelled or failed write may still have gone out.
        self.items.push(HeldItem::Key(sym));
        self.input.send_key(sym, true).await
    }

    async fn release_key(&mut self, sym: u32) -> Result<()> {
        self.input.send_key(sym, false).await?;
        if let Some(i) = self
            .items
            .iter()
            .rposition(|h| matches!(h, HeldItem::Key(k) if *k == sym))
        {
            self.items.remove(i);
        }
        Ok(())
    }

    async fn press_button(&mut self, x: u16, y: u16, mask: u8) -> Result<()> {
        self.items.push(HeldItem::Pointer(x, y));
        self.input.send_pointer(x, y, mask).await
    }

    /// Move with the button down; it is let go where the pointer is by then.
    async fn drag_to(&mut self, x: u16, y: u16, mask: u8) -> Result<()> {
        for item in &mut self.items {
            if let HeldItem::Pointer(..) = item {
                *item = HeldItem::Pointer(x, y);
            }
        }
        self.input.send_pointer(x, y, mask).await
    }

    async fn release_button(&mut self, x: u16, y: u16) -> Result<()> {
        self.input.send_pointer(x, y, 0).await?;
        if let Some(i) = self
            .items
            .iter()
            .rposition(|h| matches!(h, HeldItem::Pointer(..)))
        {
            self.items.remove(i);
        }
        Ok(())
    }

    /// Release everything still held, newest first, ignoring errors.
    async fn release_all(&mut self) {
        while let Some(item) = self.items.pop() {
            release_item(&self.input, item).await;
        }
    }

    /// Release held items on error; pass the result through.
    async fn finish(mut self, result: Result<()>) -> Result<()> {
        if result.is_err() {
            self.release_all().await;
        }
        result
    }
}

async fn release_item(input: &InputHandle, item: HeldItem) {
    let _ = match item {
        HeldItem::Key(k) => input.send_key(k, false).await,
        HeldItem::Pointer(x, y) => input.send_pointer(x, y, 0).await,
    };
}

impl Drop for Held {
    fn drop(&mut self) {
        if self.items.is_empty() {
            return;
        }
        let Ok(rt) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let input = self.input.clone();
        let mut items = std::mem::take(&mut self.items);
        let op = self.op.take();
        rt.spawn(async move {
            let _op = op;
            while let Some(item) = items.pop() {
                release_item(&input, item).await;
            }
        });
    }
}

impl Session {
    /// Connect with the default [`TlsPolicy`] and capture an initial frame.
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
    /// user name too.
    pub async fn connect_as(
        host: &str,
        port: u16,
        username: Option<&str>,
        password: Option<&str>,
        policy: TlsPolicy,
    ) -> Result<Self> {
        let client = VncClient::connect_as(host, port, username, password, policy).await?;
        client.fetch_screen(15_000).await?;
        Ok(Self::from_client(client))
    }

    /// Wrap an already-open stream, skipping the handshake (32-bit RGBA, no
    /// TLS). For tests that drive the session from a scripted peer.
    #[cfg(any(test, feature = "test-util"))]
    pub fn from_stream_for_test(
        stream: crate::vnc::stream::BoxedStream,
        info: crate::vnc::protocol::ServerInfo,
    ) -> Self {
        let (r, w) = tokio::io::split(stream);
        let fmt = crate::vnc::protocol::PixelFormat::rgba32();
        Self::from_client(VncClient::start(r, w, info, fmt, false))
    }

    fn from_client(client: VncClient) -> Self {
        let ka = client.keepalive_handle();
        let keepalive = tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(30)).await;
                // The ping is bounded by the client's write timeout; a failure
                // (including a timeout) marks the connection dead.
                if ka.ping().await.is_err() {
                    break;
                }
            }
        });
        Self {
            client,
            keepalive,
            input_lock: Arc::new(tokio::sync::Mutex::new(())),
        }
    }

    /// Current framebuffer width (the server may resize the desktop).
    pub async fn width(&self) -> u16 {
        self.client.framebuffer.read().await.width
    }
    /// Current framebuffer height.
    pub async fn height(&self) -> u16 {
        self.client.framebuffer.read().await.height
    }
    pub fn name(&self) -> &str {
        &self.client.server_info.name
    }
    pub fn is_connected(&self) -> bool {
        self.client.is_connected()
    }

    // Framebuffer

    pub async fn screenshot(&self) -> Framebuffer {
        self.client.framebuffer.read().await.clone()
    }

    pub async fn save_screenshot(&self, path: &str) -> anyhow::Result<()> {
        // Copy the pixels under the lock, then encode and write without it.
        let image = self.client.framebuffer.read().await.to_image();
        let path = path.to_string();
        tokio::task::spawn_blocking(move || -> anyhow::Result<()> {
            image.save(path)?;
            Ok(())
        })
        .await?
    }

    /// Request an incremental update and wait for it.
    pub async fn refresh(&self) -> Result<()> {
        let seen = self.client.update_count();
        self.client.request_update(true).await?;
        self.client.wait_for_update_after(seen, 5_000).await
    }

    /// Fetch the whole screen and wait for it.
    pub async fn full_refresh(&self) -> Result<()> {
        self.client.fetch_screen(15_000).await
    }

    // Pointer

    /// Take the input lock for one whole operation.
    async fn begin(&self) -> Held {
        let op = Arc::clone(&self.input_lock).lock_owned().await;
        Held::new(self.client.input_handle(), op)
    }

    /// Send one pointer event with an explicit button mask (see
    /// [`crate::input::button`]) and leave the button state as given. Unlike
    /// [`Self::click`] nothing is released afterwards: the caller owns the
    /// press/release pairing (touch gestures press and release separately).
    pub async fn pointer_event(&self, x: u16, y: u16, buttons: u8) -> Result<()> {
        let _held = self.begin().await;
        self.client.send_pointer(x, y, buttons).await
    }

    /// Send a single key press (`down`) or release. The caller owns the
    /// pairing; keys left down are not released automatically.
    pub async fn key_event(&self, sym: u32, down: bool) -> Result<()> {
        let _held = self.begin().await;
        self.client.send_key(sym, down).await
    }

    pub async fn move_mouse(&self, x: u16, y: u16) -> Result<()> {
        let _held = self.begin().await;
        self.client.send_pointer(x, y, 0).await
    }

    /// Press a button, hold it `hold`, release it.
    async fn press_button(
        held: &mut Held,
        x: u16,
        y: u16,
        mask: u8,
        hold: Duration,
    ) -> Result<()> {
        held.press_button(x, y, mask).await?;
        tokio::time::sleep(hold).await;
        held.release_button(x, y).await
    }

    async fn button_op(&self, x: u16, y: u16, mask: u8, hold: Duration) -> Result<()> {
        let mut held = self.begin().await;
        let r = Self::press_button(&mut held, x, y, mask, hold).await;
        held.finish(r).await
    }

    pub async fn click(&self, x: u16, y: u16) -> Result<()> {
        debug!("Click ({x},{y})");
        self.button_op(x, y, button::LEFT, Duration::from_millis(50))
            .await
    }

    pub async fn right_click(&self, x: u16, y: u16) -> Result<()> {
        self.button_op(x, y, button::RIGHT, Duration::from_millis(50))
            .await
    }

    pub async fn double_click(&self, x: u16, y: u16) -> Result<()> {
        let mut held = self.begin().await;
        let r = async {
            for _ in 0..2 {
                Self::press_button(&mut held, x, y, button::LEFT, Duration::from_millis(30))
                    .await?;
                tokio::time::sleep(Duration::from_millis(60)).await;
            }
            Ok(())
        }
        .await;
        held.finish(r).await
    }

    /// Drag with the left button, in small steps.
    pub async fn drag(&self, from_x: u16, from_y: u16, to_x: u16, to_y: u16) -> Result<()> {
        debug!("Drag ({from_x},{from_y}) → ({to_x},{to_y})");
        let lerp = |a: u16, b: u16, t: f32| (a as f32 + (b as f32 - a as f32) * t) as u16;
        let mut held = self.begin().await;
        let r = async {
            held.press_button(from_x, from_y, button::LEFT).await?;
            tokio::time::sleep(Duration::from_millis(80)).await;
            for step in 1..=10u8 {
                let t = f32::from(step) / 10.0;
                let (x, y) = (lerp(from_x, to_x, t), lerp(from_y, to_y, t));
                held.drag_to(x, y, button::LEFT).await?;
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            held.release_button(to_x, to_y).await
        }
        .await;
        held.finish(r).await
    }

    pub async fn scroll_up(&self, x: u16, y: u16) -> Result<()> {
        self.button_op(x, y, button::SCROLL_UP, Duration::from_millis(30))
            .await
    }

    pub async fn scroll_down(&self, x: u16, y: u16) -> Result<()> {
        self.button_op(x, y, button::SCROLL_DOWN, Duration::from_millis(30))
            .await
    }

    // Keyboard

    pub async fn key_press(&self, sym: u32) -> Result<()> {
        let mut held = self.begin().await;
        let r = async {
            held.press_key(sym).await?;
            tokio::time::sleep(Duration::from_millis(30)).await;
            held.release_key(sym).await
        }
        .await;
        held.finish(r).await
    }

    /// Press a key while holding modifier keys (e.g. Ctrl+C). Modifiers are
    /// released even when the sequence fails or is cancelled.
    pub async fn key_combo(&self, modifiers: &[u32], key: u32) -> Result<()> {
        let mut held = self.begin().await;
        let r = async {
            for &m in modifiers {
                held.press_key(m).await?;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
            held.press_key(key).await?;
            tokio::time::sleep(Duration::from_millis(20)).await;
            held.release_key(key).await?;
            for &m in modifiers.iter().rev() {
                held.release_key(m).await?;
            }
            Ok(())
        }
        .await;
        held.finish(r).await
    }

    /// Type a UTF-8 string; uppercase letters are typed with Shift held, and
    /// newline / tab are sent as the Return / Tab keys.
    pub async fn type_text(&self, text: &str) -> Result<()> {
        // Length only: typed text is often a password.
        debug!("Typing {} characters", text.chars().count());
        let mut held = self.begin().await;
        let r = async {
            for (c, sym) in keysym::typed(text) {
                if c.is_uppercase() {
                    held.press_key(keysym::SHIFT_L).await?;
                    held.press_key(sym).await?;
                    held.release_key(sym).await?;
                    held.release_key(keysym::SHIFT_L).await?;
                } else {
                    held.press_key(sym).await?;
                    held.release_key(sym).await?;
                }
                tokio::time::sleep(Duration::from_millis(30)).await;
            }
            Ok(())
        }
        .await;
        held.finish(r).await
    }

    // Clipboard

    /// Send text to the server's clipboard.
    pub async fn set_clipboard(&self, text: &str) -> Result<()> {
        self.client.send_client_cut_text(text).await
    }

    /// Take clipboard text the server has pushed since the last call.
    pub fn take_clipboard(&self) -> Option<String> {
        self.client.take_server_clip()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vnc::protocol::{PixelFormat, ServerInfo};
    use crate::vnc::stream::BoxedStream;
    use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream};

    fn session_with_peer() -> (Session, DuplexStream) {
        let (client_side, peer) = tokio::io::duplex(4096);
        let boxed: BoxedStream = Box::new(client_side);
        let (r, w) = tokio::io::split(boxed);
        let info = ServerInfo {
            width: 4,
            height: 3,
            pixel_format: PixelFormat::rgba32(),
            name: "test".into(),
        };
        let client = VncClient::start(r, w, info, PixelFormat::rgba32(), false);
        (Session::from_client(client), peer)
    }

    async fn key_events(peer: &mut DuplexStream, n: usize) -> Vec<(bool, u32)> {
        let mut out = Vec::new();
        for _ in 0..n {
            let mut b = [0u8; 8];
            peer.read_exact(&mut b).await.unwrap();
            assert_eq!(b[0], 4);
            out.push((b[1] == 1, u32::from_be_bytes([b[4], b[5], b[6], b[7]])));
        }
        out
    }

    #[tokio::test]
    async fn raw_key_and_pointer_events_do_not_auto_release() {
        let (s, mut peer) = session_with_peer();
        s.key_event(keysym::SHIFT_L, true).await.unwrap();
        s.pointer_event(5, 6, button::LEFT).await.unwrap();
        s.pointer_event(7, 8, button::LEFT).await.unwrap();
        s.pointer_event(7, 8, 0).await.unwrap();
        s.key_event(keysym::SHIFT_L, false).await.unwrap();
        assert_eq!(
            key_events(&mut peer, 1).await,
            vec![(true, keysym::SHIFT_L)]
        );
        let mut buf = [0u8; 18];
        peer.read_exact(&mut buf).await.unwrap();
        assert_eq!(&buf[..6], &[5, button::LEFT, 0, 5, 0, 6]);
        assert_eq!(&buf[6..12], &[5, button::LEFT, 0, 7, 0, 8]);
        assert_eq!(&buf[12..18], &[5, 0, 0, 7, 0, 8]);
        assert_eq!(
            key_events(&mut peer, 1).await,
            vec![(false, keysym::SHIFT_L)]
        );
    }

    #[tokio::test]
    async fn type_text_sends_return_and_tab_keys() {
        let (s, mut peer) = session_with_peer();
        s.type_text("\n\t").await.unwrap();
        let ev = key_events(&mut peer, 4).await;
        assert_eq!(
            ev,
            vec![
                (true, keysym::RETURN),
                (false, keysym::RETURN),
                (true, keysym::TAB),
                (false, keysym::TAB)
            ]
        );
    }

    #[tokio::test]
    async fn capitals_of_every_language_are_typed_with_shift() {
        let (s, mut peer) = session_with_peer();
        s.type_text("É").await.unwrap();
        let ev = key_events(&mut peer, 4).await;
        assert_eq!(ev[0], (true, keysym::SHIFT_L));
        assert_eq!(ev[1], (true, u32::from('É')));
        assert_eq!(ev[3], (false, keysym::SHIFT_L));
    }

    #[tokio::test]
    async fn type_text_crlf_is_one_return() {
        let (s, mut peer) = session_with_peer();
        s.type_text("\r\n\r\n\n").await.unwrap();
        let ev = key_events(&mut peer, 6).await;
        let downs = ev.iter().filter(|(d, k)| *d && *k == keysym::RETURN).count();
        assert_eq!(downs, 3);
    }

    #[tokio::test]
    async fn cancelled_op_releases_before_next_input() {
        let (s, mut peer) = session_with_peer();
        let s = std::sync::Arc::new(s);
        let s2 = s.clone();
        let t = tokio::spawn(async move { s2.key_combo(&[keysym::CTRL_L], u32::from('c')).await });
        tokio::time::sleep(Duration::from_millis(5)).await;
        t.abort();
        let _ = t.await;
        s.key_press(u32::from('x')).await.unwrap();
        let ev = key_events(&mut peer, 4).await;
        assert_eq!(ev[0], (true, keysym::CTRL_L));
        assert_eq!(ev[1], (false, keysym::CTRL_L));
        assert_eq!(ev[2], (true, u32::from('x')));
    }

    #[tokio::test]
    async fn concurrent_waiters_all_wake_on_one_update() {
        let (s, mut peer) = session_with_peer();
        let seen = s.client.update_count();
        let a = s.client.wait_for_update_after(seen, 2_000);
        let b = s.client.wait_for_update_after(seen, 2_000);
        let feed = async {
            tokio::time::sleep(Duration::from_millis(50)).await;
            peer.write_all(&[0, 0, 0, 0]).await.unwrap();
        };
        let (ra, rb, _) = tokio::join!(a, b, feed);
        assert!(ra.is_ok() && rb.is_ok());
    }

    #[tokio::test]
    async fn input_handle_does_not_keep_dropped_client_alive() {
        let (s, mut peer) = session_with_peer();
        let h = s.client.input_handle();
        h.send_key(1, true).await.unwrap();
        drop(s);
        let r = h.send_key(1, false).await;
        assert!(matches!(r, Err(crate::error::VncError::ConnectionClosed)));
        // Socket closed: peer reads the one event, then EOF.
        let mut buf = Vec::new();
        peer.read_to_end(&mut buf).await.unwrap();
        assert_eq!(buf.len(), 8);
    }

    #[tokio::test]
    async fn lock_wait_does_not_count_or_break_connection() {
        let (s, _peer) = session_with_peer();
        let h = s.client.input_handle();
        // Hold the writer well past the write deadline, then drop it.
        let w = s.client.writer_for_test();
        let g = w.lock_owned().await;
        let h2 = h.clone();
        let t = tokio::spawn(async move { h2.send_key(1, true).await });
        tokio::time::sleep(Duration::from_millis(5200)).await;
        drop(g);
        assert!(t.await.unwrap().is_ok());
        assert!(s.is_connected());
    }

    #[tokio::test]
    async fn cancelled_key_combo_releases_modifiers() {
        let (s, mut peer) = session_with_peer();
        let r = tokio::time::timeout(
            Duration::from_millis(5),
            s.key_combo(&[keysym::CTRL_L], u32::from('c')),
        )
        .await;
        assert!(r.is_err());
        let ev = key_events(&mut peer, 2).await;
        assert_eq!(ev, vec![(true, keysym::CTRL_L), (false, keysym::CTRL_L)]);
    }

    #[tokio::test]
    async fn stale_update_does_not_satisfy_wait_and_disconnect_errors() {
        let (s, mut peer) = session_with_peer();
        // An update with zero rectangles.
        peer.write_all(&[0, 0, 0, 0]).await.unwrap();
        while s.client.update_count() == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let seen = s.client.update_count();
        let r = s.client.wait_for_update_after(seen, 100).await;
        assert!(matches!(r, Err(crate::error::VncError::Timeout(_))));
        drop(peer);
        let r = s.client.wait_for_update_after(seen, 2_000).await;
        assert!(matches!(r, Err(crate::error::VncError::ConnectionClosed)));
        assert_eq!(s.width().await, 4);
    }

    #[tokio::test]
    async fn oversized_clipboard_is_rejected_before_encoding() {
        let (s, _peer) = session_with_peer();
        let big = "a".repeat(crate::vnc::protocol::MAX_TEXT_LEN + 1);
        assert!(s.set_clipboard(&big).await.is_err());
    }
}
