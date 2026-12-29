use image::RgbaImage;
use std::time::{Duration, Instant};
use tracing::debug;

use crate::error::{Result, VncError};
use crate::framebuffer::Framebuffer;
use crate::input::{button, keysym};
use crate::vnc::{TlsPolicy, VncClient};

#[cfg(feature = "macros")]
use crate::macro_engine::{MacroRecorder, MacroStep};
#[cfg(feature = "macros")]
mod macros;


/// High-level automation session wrapping a VNC connection.
pub struct VncSession {
    pub client: VncClient,
    #[cfg(feature = "macros")]
    recorder: Option<MacroRecorder>,
    _keepalive: tokio::task::JoinHandle<()>,
}

impl Drop for VncSession {
    fn drop(&mut self) {
        // Dropping a JoinHandle detaches the task; without this the keepalive
        // would keep pinging (and keep the socket's write half alive) forever.
        self._keepalive.abort();
    }
}

impl VncSession {
    /// Connect, authenticate, and capture an initial full screenshot.
    pub async fn connect(host: &str, port: u16, password: Option<&str>) -> Result<Self> {
        Self::connect_with_policy(host, port, password, TlsPolicy::default()).await
    }

    /// Like [`Self::connect`], with an explicit encryption policy.
    pub async fn connect_with_policy(
        host: &str,
        port: u16,
        password: Option<&str>,
        policy: TlsPolicy,
    ) -> Result<Self> {
        crate::keyring_pins::install();
        let client = VncClient::connect_with_policy(host, port, password, policy).await?;
        client.fetch_screen(15_000).await?;
        let ka = client.keepalive_handle();
        let _keepalive = tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(30)).await;
                if ka.ping().await.is_err() {
                    break;
                }
            }
        });
        Ok(Self {
            client,
            #[cfg(feature = "macros")]
            recorder: None,
            _keepalive,
        })
    }

    pub fn width(&self) -> u16 {
        self.client.server_info.width
    }
    pub fn height(&self) -> u16 {
        self.client.server_info.height
    }
    pub fn name(&self) -> &str {
        &self.client.server_info.name
    }

    // ── Screenshot ───────────────────────────────────────────────────────────

    pub async fn screenshot(&self) -> Framebuffer {
        self.client.framebuffer.read().await.clone()
    }

    pub async fn save_screenshot(&self, path: &str) -> anyhow::Result<()> {
        self.client.framebuffer.read().await.save_png(path)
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

    /// Ask for changes and give them up to `ms` to arrive. A screen that does
    /// not change is fine; a lost connection is not.
    async fn poll_changes(&self, ms: u64) -> Result<()> {
        let seen = self.client.update_count();
        self.client.request_update(true).await?;
        match self.client.wait_for_update_after(seen, ms).await {
            Err(VncError::Timeout(_)) => Ok(()),
            other => other,
        }
    }

    // ── Mouse ────────────────────────────────────────────────────────────────

    pub async fn click(&mut self, x: u16, y: u16) -> Result<()> {
        debug!("Click ({x},{y})");
        self.client.send_pointer(x, y, button::LEFT).await?;
        tokio::time::sleep(Duration::from_millis(50)).await;
        self.client.send_pointer(x, y, 0).await?;
        #[cfg(feature = "macros")]
        self.rec(MacroStep::Click { x, y });
        Ok(())
    }

    pub async fn double_click(&mut self, x: u16, y: u16) -> Result<()> {
        debug!("Double-click ({x},{y})");
        for _ in 0..2 {
            self.client.send_pointer(x, y, button::LEFT).await?;
            tokio::time::sleep(Duration::from_millis(30)).await;
            self.client.send_pointer(x, y, 0).await?;
            tokio::time::sleep(Duration::from_millis(60)).await;
        }
        #[cfg(feature = "macros")]
        self.rec(MacroStep::DoubleClick { x, y });
        Ok(())
    }

    pub async fn right_click(&mut self, x: u16, y: u16) -> Result<()> {
        self.client.send_pointer(x, y, button::RIGHT).await?;
        tokio::time::sleep(Duration::from_millis(50)).await;
        self.client.send_pointer(x, y, 0).await?;
        #[cfg(feature = "macros")]
        self.rec(MacroStep::RightClick { x, y });
        Ok(())
    }

    pub async fn drag(&mut self, from_x: u16, from_y: u16, to_x: u16, to_y: u16) -> Result<()> {
        debug!("Drag ({from_x},{from_y}) → ({to_x},{to_y})");
        self.client
            .send_pointer(from_x, from_y, button::LEFT)
            .await?;
        tokio::time::sleep(Duration::from_millis(80)).await;
        for step in 1..=10usize {
            let t = step as f32 / 10.0;
            let x = lerp(from_x, to_x, t);
            let y = lerp(from_y, to_y, t);
            self.client.send_pointer(x, y, button::LEFT).await?;
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        self.client.send_pointer(to_x, to_y, 0).await?;
        #[cfg(feature = "macros")]
        self.rec(MacroStep::Drag {
            from_x,
            from_y,
            to_x,
            to_y,
        });
        Ok(())
    }

    pub async fn move_mouse(&self, x: u16, y: u16) -> Result<()> {
        self.client.send_pointer(x, y, 0).await
    }

    pub async fn scroll_up(&self, x: u16, y: u16) -> Result<()> {
        self.client.send_pointer(x, y, button::SCROLL_UP).await?;
        tokio::time::sleep(Duration::from_millis(30)).await;
        self.client.send_pointer(x, y, 0).await
    }

    pub async fn scroll_down(&self, x: u16, y: u16) -> Result<()> {
        self.client.send_pointer(x, y, button::SCROLL_DOWN).await?;
        tokio::time::sleep(Duration::from_millis(30)).await;
        self.client.send_pointer(x, y, 0).await
    }

    // ── Keyboard ─────────────────────────────────────────────────────────────

    pub async fn key_press(&mut self, sym: u32) -> Result<()> {
        self.client.send_key(sym, true).await?;
        tokio::time::sleep(Duration::from_millis(30)).await;
        self.client.send_key(sym, false).await?;
        #[cfg(feature = "macros")]
        self.rec(MacroStep::KeyPress { keysym: sym });
        Ok(())
    }

    /// Press a key while holding modifier keys (e.g. Ctrl+C).
    pub async fn key_combo(&mut self, modifiers: &[u32], key: u32) -> Result<()> {
        for &m in modifiers {
            self.client.send_key(m, true).await?;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
        self.client.send_key(key, true).await?;
        tokio::time::sleep(Duration::from_millis(20)).await;
        self.client.send_key(key, false).await?;
        for &m in modifiers.iter().rev() {
            self.client.send_key(m, false).await?;
        }
        #[cfg(feature = "macros")]
        self.rec(MacroStep::KeyCombo {
            modifiers: modifiers.to_vec(),
            key,
        });
        Ok(())
    }

    /// Type a UTF-8 string. Handles uppercase by synthesising Shift.
    pub async fn type_text(&mut self, text: &str) -> Result<()> {
        // Length only: typed text is often a password.
        debug!("Typing {} characters", text.chars().count());
        for c in text.chars() {
            let sym = keysym::from_char(c);
            if c.is_uppercase() {
                // Hold Shift and send the uppercase keysym itself (XK_A, not
                // XK_a): embedded RFB servers map a keysym straight to a glyph,
                // so lowercase + a separate Shift just types lowercase. Same
                // rule as the GUI's bridge.
                self.client.send_key(keysym::SHIFT_L, true).await?;
                self.client.send_key(sym, true).await?;
                self.client.send_key(sym, false).await?;
                self.client.send_key(keysym::SHIFT_L, false).await?;
            } else {
                self.client.send_key(sym, true).await?;
                self.client.send_key(sym, false).await?;
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
        #[cfg(feature = "macros")]
        self.rec(MacroStep::TypeText { text: text.into() });
        Ok(())
    }

    // ── Verification ─────────────────────────────────────────────────────────

    pub async fn pixel_color(&self, x: u16, y: u16) -> (u8, u8, u8) {
        let fb = self.client.framebuffer.read().await;
        let (r, g, b, _) = fb.get_pixel(x as usize, y as usize);
        (r, g, b)
    }

    pub async fn pixel_matches(&self, x: u16, y: u16, r: u8, g: u8, b: u8, tolerance: u8) -> bool {
        let (pr, pg, pb) = self.pixel_color(x, y).await;
        let t = tolerance as i32;
        (pr as i32 - r as i32).abs() <= t
            && (pg as i32 - g as i32).abs() <= t
            && (pb as i32 - b as i32).abs() <= t
    }

    /// Poll until a pixel matches the expected colour, or timeout elapses.
    /// Returns `true` if match found, `false` on timeout.
    pub async fn wait_for_pixel(
        &self,
        x: u16,
        y: u16,
        r: u8,
        g: u8,
        b: u8,
        tolerance: u8,
        timeout_ms: u64,
    ) -> Result<bool> {
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        loop {
            self.poll_changes(1_000).await?;
            if self.pixel_matches(x, y, r, g, b, tolerance).await {
                return Ok(true);
            }
            if Instant::now() >= deadline {
                return Ok(false);
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    /// Search for a template image in the current framebuffer.
    pub async fn find_image(&self, template: &RgbaImage, threshold: f64) -> Option<(u32, u32)> {
        self.client
            .framebuffer
            .read()
            .await
            .find_image(template, threshold)
    }

    /// Poll until a template image is found on screen, or timeout elapses.
    pub async fn wait_for_image(
        &self,
        template: &RgbaImage,
        threshold: f64,
        timeout_ms: u64,
    ) -> Result<Option<(u32, u32)>> {
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        loop {
            self.poll_changes(1_000).await?;
            if let Some(pos) = self.find_image(template, threshold).await {
                return Ok(Some(pos));
            }
            if Instant::now() >= deadline {
                return Ok(None);
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }

    /// Poll until the average colour of a region matches the target, or timeout elapses.
    pub async fn wait_for_region_color(
        &self,
        x: u16,
        y: u16,
        w: u16,
        h: u16,
        er: u8,
        eg: u8,
        eb: u8,
        tolerance: u8,
        timeout_ms: u64,
    ) -> Result<bool> {
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        loop {
            self.poll_changes(200).await?;
            let (r, g, b) = self
                .client
                .framebuffer
                .read()
                .await
                .region_avg_color(x, y, w, h);
            let t = tolerance as i32;
            if (r as i32 - er as i32).abs() <= t
                && (g as i32 - eg as i32).abs() <= t
                && (b as i32 - eb as i32).abs() <= t
            {
                return Ok(true);
            }
            if Instant::now() >= deadline {
                return Ok(false);
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
}

fn lerp(a: u16, b: u16, t: f32) -> u16 {
    (a as f32 + (b as f32 - a as f32) * t) as u16
}
