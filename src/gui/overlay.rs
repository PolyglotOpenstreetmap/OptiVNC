use egui::{Pos2, Rect};

#[cfg(feature = "macros")]
mod verify;
#[cfg(feature = "macros")]
pub use verify::{DragState, RegionStatus, VerifyOverlay};

// ── Coordinate conversion ─────────────────────────────────────────────────────

/// Map a screen position (inside `img`) to VNC pixel coordinates.
pub fn screen_to_vnc(pos: Pos2, img: Rect, vnc_w: u16, vnc_h: u16) -> (u16, u16) {
    let local = pos - img.min;
    let x = (local.x / img.width() * vnc_w as f32).clamp(0.0, vnc_w as f32 - 1.0) as u16;
    let y = (local.y / img.height() * vnc_h as f32).clamp(0.0, vnc_h as f32 - 1.0) as u16;
    (x, y)
}
