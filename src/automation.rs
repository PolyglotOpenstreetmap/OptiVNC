use std::ops::Deref;
use std::time::{Duration, Instant};

use crate::error::{Result, VncError};
use crate::session::Session;
use crate::vnc::TlsPolicy;

#[cfg(feature = "macros")]
mod macros;

/// A [`Session`], which sends the input and takes the pictures, with the
/// desktop's pin store, checks of the screen, and macros.
pub struct VncSession {
    session: Session,
}

impl Deref for VncSession {
    type Target = Session;

    fn deref(&self) -> &Session {
        &self.session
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
        let session = Session::connect_with_policy(host, port, password, policy).await?;
        Ok(Self { session })
    }

    pub fn width(&self) -> u16 {
        self.client.server_info.width
    }
    pub fn height(&self) -> u16 {
        self.client.server_info.height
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

#[cfg(test)]
mod tests;
