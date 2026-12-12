//! CopyRect encoding (type 1) — RFC 6143 §7.7.2. Copies a rectangle from
//! elsewhere in the same framebuffer; carries no pixel data of its own.

use crate::framebuffer::Framebuffer;

/// Copy `w x h` pixels from `(src_x, src_y)` to `(dst_x, dst_y)` within `fb`.
pub fn apply(fb: &mut Framebuffer, dst_x: u16, dst_y: u16, w: u16, h: u16, src_x: u16, src_y: u16) {
    let (w, h) = (w as usize, h as usize);
    let mut buf = vec![(0u8, 0u8, 0u8, 0u8); w * h];
    for row in 0..h {
        for col in 0..w {
            buf[row * w + col] = fb.get_pixel(src_x as usize + col, src_y as usize + row);
        }
    }
    for row in 0..h {
        for col in 0..w {
            let (r, g, b, a) = buf[row * w + col];
            fb.set_pixel(dst_x as usize + col, dst_y as usize + row, r, g, b, a);
        }
    }
}
