//! Raw encoding (type 0) — RFC 6143 §7.7.1. Uncompressed pixel data,
//! `w * h * bytes_per_pixel` bytes, row-major.

use super::common::decode_pixel;
use crate::vnc::protocol::PixelFormat;

/// Decode a raw-encoded rectangle's bytes into an RGBA8 buffer (`w * h * 4`).
pub fn decode(data: &[u8], w: u16, h: u16, fmt: &PixelFormat) -> Vec<u8> {
    let bpp = fmt.bytes_per_pixel();
    let (w, h) = (w as usize, h as usize);
    let mut out = vec![0u8; w * h * 4];
    for row in 0..h {
        for col in 0..w {
            let i = (row * w + col) * bpp;
            let (r, g, b) = decode_pixel(&data[i..i + bpp], fmt);
            let o = (row * w + col) * 4;
            out[o] = r;
            out[o + 1] = g;
            out[o + 2] = b;
            out[o + 3] = 255;
        }
    }
    out
}
