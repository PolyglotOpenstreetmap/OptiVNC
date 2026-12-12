//! Hextile encoding (type 5) — RFC 6143 §7.7.4. The rectangle is divided
//! into 16x16 tiles (edge tiles may be smaller), each independently encoded
//! as either raw pixels, or a background fill plus a list of coloured
//! sub-rectangles. Background/foreground colours persist across tiles
//! within the same rectangle until overridden by a later tile.

use tokio::io::{AsyncRead, AsyncReadExt};

use super::common::{decode_pixel, fill_rect, set_pixel};
use crate::error::Result;
use crate::vnc::protocol::PixelFormat;

const RAW: u8 = 0x01;
const BACKGROUND_SPECIFIED: u8 = 0x02;
const FOREGROUND_SPECIFIED: u8 = 0x04;
const ANY_SUBRECTS: u8 = 0x08;
const SUBRECTS_COLOURED: u8 = 0x10;

/// Decode a Hextile-encoded rectangle into an RGBA8 buffer (`w * h * 4`).
pub async fn decode(
    reader: &mut (impl AsyncRead + Unpin),
    w: u16,
    h: u16,
    fmt: &PixelFormat,
) -> Result<Vec<u8>> {
    let bpp = fmt.bytes_per_pixel();
    let (w, h) = (w as usize, h as usize);
    let mut out = vec![0u8; w * h * 4];

    // Background/foreground carry over from the previous tile (RFC 6143 §7.7.4).
    let mut background = (0u8, 0u8, 0u8);
    let mut foreground = (0u8, 0u8, 0u8);
    let mut pixel_buf = [0u8; 4];

    let mut ty = 0usize;
    while ty < h {
        let tile_h = (h - ty).min(16);
        let mut tx = 0usize;
        while tx < w {
            let tile_w = (w - tx).min(16);
            let mask = reader.read_u8().await?;

            if mask & RAW != 0 {
                let mut data = vec![0u8; tile_w * tile_h * bpp];
                reader.read_exact(&mut data).await?;
                for row in 0..tile_h {
                    for col in 0..tile_w {
                        let i = (row * tile_w + col) * bpp;
                        let rgb = decode_pixel(&data[i..i + bpp], fmt);
                        set_pixel(&mut out, w, tx + col, ty + row, rgb);
                    }
                }
                tx += 16;
                continue;
            }

            if mask & BACKGROUND_SPECIFIED != 0 {
                reader.read_exact(&mut pixel_buf[..bpp]).await?;
                background = decode_pixel(&pixel_buf[..bpp], fmt);
            }
            fill_rect(&mut out, w, tx, ty, tile_w, tile_h, background);

            if mask & FOREGROUND_SPECIFIED != 0 {
                reader.read_exact(&mut pixel_buf[..bpp]).await?;
                foreground = decode_pixel(&pixel_buf[..bpp], fmt);
            }

            if mask & ANY_SUBRECTS != 0 {
                let n = reader.read_u8().await?;
                for _ in 0..n {
                    let colour = if mask & SUBRECTS_COLOURED != 0 {
                        reader.read_exact(&mut pixel_buf[..bpp]).await?;
                        decode_pixel(&pixel_buf[..bpp], fmt)
                    } else {
                        foreground
                    };
                    let xy = reader.read_u8().await?;
                    let wh = reader.read_u8().await?;
                    let sx = (xy >> 4) as usize;
                    let sy = (xy & 0x0f) as usize;
                    let sw = ((wh >> 4) + 1) as usize;
                    let sh = ((wh & 0x0f) + 1) as usize;
                    // A conforming server keeps sub-rectangles inside the tile,
                    // but x/y/w/h are 4-bit fields that can reach 15 + 16, and
                    // an edge tile may be smaller than 16x16. Clamp so a buggy
                    // or hostile server can't write outside the tile (and so
                    // outside `out`, which would panic).
                    let sw = sw.min(tile_w.saturating_sub(sx));
                    let sh = sh.min(tile_h.saturating_sub(sy));
                    fill_rect(&mut out, w, tx + sx, ty + sy, sw, sh, colour);
                }
            }

            tx += 16;
        }
        ty += 16;
    }

    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Matches `rfb_encodings::PixelFormat::rgba32()` (R,G,B,pad byte order)
    /// so our decoder is tested against the byte order the reference
    /// encoder actually emits, not our own client's default.
    fn reference_fmt() -> PixelFormat {
        PixelFormat {
            bits_per_pixel: 32,
            depth: 24,
            big_endian: false,
            true_colour: true,
            red_max: 255,
            green_max: 255,
            blue_max: 255,
            red_shift: 0,
            green_shift: 8,
            blue_shift: 16,
        }
    }

    /// Solid blocks + a noisy strip, big enough to span several tiles and
    /// exercise both the background/subrect path and the raw-tile fallback.
    fn synthetic_image(w: usize, h: usize) -> Vec<u8> {
        let mut buf = vec![0u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) * 4;
                let (r, g, b) = if x % 17 == 0 || y % 13 == 0 {
                    (
                        (x * 7 % 256) as u8,
                        (y * 13 % 256) as u8,
                        ((x + y) % 256) as u8,
                    )
                } else if (x / 8 + y / 8) % 2 == 0 {
                    (200, 50, 50)
                } else {
                    (30, 30, 200)
                };
                buf[i] = r;
                buf[i + 1] = g;
                buf[i + 2] = b;
                buf[i + 3] = 255;
            }
        }
        buf
    }

    /// A sub-rectangle running past the tile (and the rectangle) used to index
    /// outside the output buffer and panic; it must be clipped instead.
    #[tokio::test]
    async fn clips_subrects_that_overflow_the_tile() {
        // 20x20 rect: tiles are 16x16, 4x16, 16x4 and 4x4. Every tile asks for
        // a background, a foreground and one subrect at (15,15) sized 16x16.
        let mut stream = Vec::new();
        for _ in 0..4 {
            stream.push(BACKGROUND_SPECIFIED | FOREGROUND_SPECIFIED | ANY_SUBRECTS);
            stream.extend_from_slice(&[10, 20, 30, 0]); // background
            stream.extend_from_slice(&[200, 100, 50, 0]); // foreground
            stream.push(1); // one subrect
            stream.extend_from_slice(&[0xFF, 0xFF]); // x=15 y=15 w=16 h=16
        }
        let mut cursor: &[u8] = &stream;
        let out = decode(&mut cursor, 20, 20, &reference_fmt()).await.unwrap();
        assert_eq!(out.len(), 20 * 20 * 4);
        // In the full 16x16 tile only the single in-tile pixel (15,15) is
        // foreground. The 4-wide/4-tall edge tiles start the subrect outside
        // themselves, so they stay background rather than spilling over.
        let px = |x: usize, y: usize| {
            let i = (y * 20 + x) * 4;
            (out[i], out[i + 1], out[i + 2])
        };
        assert_eq!(px(15, 15), (200, 100, 50));
        assert_eq!(px(0, 0), (10, 20, 30));
        assert_eq!(px(14, 15), (10, 20, 30));
        assert_eq!(px(16, 15), (10, 20, 30));
        assert_eq!(px(19, 19), (10, 20, 30));
    }

    #[tokio::test]
    async fn round_trips_against_reference_encoder() {
        let (w, h) = (37u16, 41u16); // deliberately not tile-aligned
        let original = synthetic_image(w as usize, h as usize);

        let encoder = rfb_encodings::get_encoder(rfb_encodings::ENCODING_HEXTILE).unwrap();
        let encoded = encoder.encode(&original, w, h, 0, 0);

        let mut cursor: &[u8] = &encoded;
        let decoded = decode(&mut cursor, w, h, &reference_fmt()).await.unwrap();

        assert_eq!(decoded, original);
    }
}
