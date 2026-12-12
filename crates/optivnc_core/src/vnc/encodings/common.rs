//! Shared pixel-format decoding used by more than one encoding.

use crate::vnc::protocol::PixelFormat;

/// Decode a single raw pixel (`fmt.bytes_per_pixel()` bytes) to 8-bit RGB
/// using the server's advertised shifts/maxes and endianness.
#[inline]
pub fn decode_pixel(px: &[u8], fmt: &PixelFormat) -> (u8, u8, u8) {
    let val = if fmt.big_endian {
        px.iter()
            .take(4)
            .fold(0u32, |acc, &b| (acc << 8) | b as u32)
    } else {
        px.iter()
            .take(4)
            .enumerate()
            .fold(0u32, |acc, (j, &b)| acc | (b as u32) << (j * 8))
    };
    let r = scale_channel((val >> fmt.red_shift) & fmt.red_max as u32, fmt.red_max);
    let g = scale_channel(
        (val >> fmt.green_shift) & fmt.green_max as u32,
        fmt.green_max,
    );
    let b = scale_channel((val >> fmt.blue_shift) & fmt.blue_max as u32, fmt.blue_max);
    (r, g, b)
}

/// Stretch a channel value in `0..=max` to `0..=255` (e.g. 5-bit 31 → 255), so
/// pixel formats with fewer than 8 bits per channel are not rendered dark.
#[inline]
fn scale_channel(value: u32, max: u16) -> u8 {
    match max {
        0 | 255 => value as u8,
        max => ((value * 255 + max as u32 / 2) / max as u32).min(255) as u8,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn narrow_channels_are_scaled_to_full_range() {
        // RGB565, little-endian.
        let fmt = PixelFormat {
            bits_per_pixel: 16,
            depth: 16,
            big_endian: false,
            true_colour: true,
            red_max: 31,
            green_max: 63,
            blue_max: 31,
            red_shift: 11,
            green_shift: 5,
            blue_shift: 0,
        };
        // 0xFFFF = white; 0x0000 = black; 0xF800 = pure red.
        assert_eq!(decode_pixel(&[0xFF, 0xFF], &fmt), (255, 255, 255));
        assert_eq!(decode_pixel(&[0x00, 0x00], &fmt), (0, 0, 0));
        assert_eq!(decode_pixel(&[0x00, 0xF8], &fmt), (255, 0, 0));
    }
}

/// Write a single RGB pixel into an RGBA8 buffer (`buf_w`-wide), forcing
/// alpha to opaque.
#[inline]
pub fn set_pixel(buf: &mut [u8], buf_w: usize, x: usize, y: usize, rgb: (u8, u8, u8)) {
    let (r, g, b) = rgb;
    let i = (y * buf_w + x) * 4;
    buf[i] = r;
    buf[i + 1] = g;
    buf[i + 2] = b;
    buf[i + 3] = 255;
}

/// Fill an axis-aligned sub-rectangle of an RGBA8 buffer (`buf_w`-wide) with
/// a solid colour.
#[inline]
pub fn fill_rect(
    buf: &mut [u8],
    buf_w: usize,
    x: usize,
    y: usize,
    w: usize,
    h: usize,
    rgb: (u8, u8, u8),
) {
    let (r, g, b) = rgb;
    for row in y..y + h {
        for col in x..x + w {
            let i = (row * buf_w + col) * 4;
            buf[i] = r;
            buf[i + 1] = g;
            buf[i + 2] = b;
            buf[i + 3] = 255;
        }
    }
}

/// Byte length of a "compressed pixel" (ZRLE's CPIXEL / Tight's TPIXEL): both
/// encodings drop the unused padding byte for the common 32bpp/depth<=24
/// truecolour case, sending 3 bytes per pixel instead of 4.
#[inline]
pub fn packed_pixel_len(fmt: &PixelFormat) -> usize {
    if fmt.bits_per_pixel == 32 && fmt.depth <= 24 {
        3
    } else {
        fmt.bytes_per_pixel()
    }
}

/// Reconstruct a full pixel from a CPIXEL/TPIXEL, re-inserting the dropped
/// padding byte at the position `decode_pixel`'s shift math expects it.
#[inline]
pub fn decode_packed_pixel(bytes: &[u8], fmt: &PixelFormat) -> (u8, u8, u8) {
    if bytes.len() == 4 {
        return decode_pixel(bytes, fmt);
    }
    let mut full = [0u8; 4];
    if fmt.big_endian {
        full[1..4].copy_from_slice(bytes);
    } else {
        full[0..3].copy_from_slice(bytes);
    }
    decode_pixel(&full, fmt)
}
