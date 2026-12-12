//! Cursor pseudo-encoding (-239). The rectangle header's x/y give the
//! cursor's hotspot offset, w/h give its size. Body: `w * h` raw pixels in
//! the negotiated pixel format, followed by a bitmask (1 bit per pixel, MSB
//! first, each row padded to a byte boundary) marking which pixels are
//! opaque — everything else is transparent.

use tokio::io::{AsyncRead, AsyncReadExt};

use super::common::decode_pixel;
use crate::error::Result;
use crate::vnc::protocol::PixelFormat;

/// Decode a Cursor pseudo-encoding rectangle into an RGBA8 buffer (`w * h * 4`).
pub async fn decode(
    reader: &mut (impl AsyncRead + Unpin),
    w: u16,
    h: u16,
    fmt: &PixelFormat,
) -> Result<Vec<u8>> {
    let bpp = fmt.bytes_per_pixel();
    let (w, h) = (w as usize, h as usize);

    let mut pixels = vec![0u8; w * h * bpp];
    reader.read_exact(&mut pixels).await?;

    let mask_row_bytes = w.div_ceil(8);
    let mut mask = vec![0u8; mask_row_bytes * h];
    reader.read_exact(&mut mask).await?;

    let mut out = vec![0u8; w * h * 4];
    for row in 0..h {
        for col in 0..w {
            let i = (row * w + col) * bpp;
            let (r, g, b) = decode_pixel(&pixels[i..i + bpp], fmt);
            let mask_byte = mask[row * mask_row_bytes + col / 8];
            let bit = 7 - (col % 8);
            let opaque = (mask_byte >> bit) & 0x01 != 0;
            let o = (row * w + col) * 4;
            out[o] = r;
            out[o + 1] = g;
            out[o + 2] = b;
            out[o + 3] = if opaque { 255 } else { 0 };
        }
    }
    Ok(out)
}
