//! Pure mapping helpers between the UI-facing types and the core's wire values.

use optivnc_core::input::button;

use crate::api::PointerButton;

/// Largest scroll burst accepted in one call; protects the server from a
/// runaway gesture value.
pub const MAX_SCROLL_STEPS: u32 = 50;

pub fn button_bit(b: PointerButton) -> u8 {
    match b {
        PointerButton::Left => button::LEFT,
        PointerButton::Middle => button::MIDDLE,
        PointerButton::Right => button::RIGHT,
    }
}

/// New held-button mask after a press or release of `b`.
pub fn apply_button(mask: u8, b: PointerButton, down: bool) -> u8 {
    if down {
        mask | button_bit(b)
    } else {
        mask & !button_bit(b)
    }
}

/// Pointer coordinates are unsigned 16-bit on the wire; a touch slightly
/// outside the view clamps to the edge instead of wrapping.
pub fn clamp_coord(v: i32) -> u16 {
    v.clamp(0, i32::from(u16::MAX)) as u16
}

/// Wheel bit and repeat count for a scroll of `steps` (positive = down).
pub fn scroll_wheel(steps: i32) -> (u8, u32) {
    let bit = if steps >= 0 {
        button::SCROLL_DOWN
    } else {
        button::SCROLL_UP
    };
    (bit, steps.unsigned_abs().min(MAX_SCROLL_STEPS))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn button_mask_tracks_chords() {
        let m = apply_button(0, PointerButton::Left, true);
        let m = apply_button(m, PointerButton::Right, true);
        assert_eq!(m, button::LEFT | button::RIGHT);
        let m = apply_button(m, PointerButton::Left, false);
        assert_eq!(m, button::RIGHT);
        assert_eq!(apply_button(m, PointerButton::Middle, false), button::RIGHT);
    }

    #[test]
    fn coords_clamp() {
        assert_eq!(clamp_coord(-5), 0);
        assert_eq!(clamp_coord(70_000), u16::MAX);
        assert_eq!(clamp_coord(1234), 1234);
    }

    #[test]
    fn scroll_direction_and_cap() {
        assert_eq!(scroll_wheel(3), (button::SCROLL_DOWN, 3));
        assert_eq!(scroll_wheel(-2), (button::SCROLL_UP, 2));
        assert_eq!(scroll_wheel(i32::MIN).1, MAX_SCROLL_STEPS);
    }
}
