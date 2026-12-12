//! ZRLE encoding (type 16) — RFC 6143 §7.7.6. Body is a u32 length followed
//! by that many bytes of zlib-compressed data (its own persistent stream,
//! independent of the Zlib encoding's). Once inflated, the payload is a
//! sequence of 64x64 tiles (edge tiles may be smaller), each starting with a
//! subencoding byte describing how that tile's pixels are packed.
//!
//! Pixels are encoded as "CPIXEL": for the common 32bpp/depth<=24 truecolour
//! case the unused padding byte is dropped, so each pixel is 3 bytes instead
//! of 4 — everywhere else CPIXEL is just the full pixel.

use flate2::Decompress;
use tokio::io::{AsyncRead, AsyncReadExt};

use super::common::{decode_packed_pixel, fill_rect, packed_pixel_len, set_pixel};
use super::zlib::inflate_all;
use crate::error::{Result, VncError};
use crate::vnc::protocol::{ENCODING_ZRLE, MAX_PAYLOAD_LEN, PixelFormat, checked_len};

fn decode_err(message: impl Into<String>) -> VncError {
    VncError::DecodeError {
        encoding: ENCODING_ZRLE,
        message: message.into(),
    }
}

pub struct ZrleStream {
    inflater: Decompress,
}

impl ZrleStream {
    pub fn new() -> Self {
        Self {
            inflater: Decompress::new(true),
        }
    }

    /// Decode a ZRLE-encoded rectangle into an RGBA8 buffer (`w * h * 4`).
    pub async fn decode(
        &mut self,
        reader: &mut (impl AsyncRead + Unpin),
        w: u16,
        h: u16,
        fmt: &PixelFormat,
    ) -> Result<Vec<u8>> {
        let len = checked_len(reader.read_u32().await?, MAX_PAYLOAD_LEN, "ZRLE payload")?;
        let mut compressed = vec![0u8; len];
        reader.read_exact(&mut compressed).await?;

        // Worst case a tile inflates to: every pixel as its own (CPIXEL + run
        // byte) RLE pair, plus a palette and subencoding byte per tile. Anything
        // larger than this is a decompression bomb, not a valid rectangle.
        let cpx_len = packed_pixel_len(fmt);
        let tiles = (w as usize).div_ceil(64) * (h as usize).div_ceil(64);
        let max_inflated =
            w as usize * h as usize * (cpx_len + 2) + tiles * (128 * cpx_len + 8) + 64;
        let data = inflate_all(&mut self.inflater, &compressed, max_inflated, ENCODING_ZRLE)?;
        tracing::trace!(
            "ZRLE rect {w}x{h}: {} bytes compressed, {} bytes inflated",
            compressed.len(),
            data.len()
        );
        let (w, h) = (w as usize, h as usize);
        let mut out = vec![0u8; w * h * 4];
        let cpx = packed_pixel_len(fmt);

        let mut pos = 0usize;
        let mut ty = 0usize;
        while ty < h {
            let tile_h = (h - ty).min(64);
            let mut tx = 0usize;
            while tx < w {
                let tile_w = (w - tx).min(64);
                pos = decode_tile(&data, pos, &mut out, w, tx, ty, tile_w, tile_h, fmt, cpx)
                    .map_err(|e| {
                        decode_err(format!(
                            "tile at ({tx},{ty}) size {tile_w}x{tile_h}, pos {pos}/{}: {e}",
                            data.len()
                        ))
                    })?;
                tx += 64;
            }
            ty += 64;
        }

        Ok(out)
    }
}

fn read_u8(data: &[u8], pos: &mut usize) -> Result<u8> {
    let b = *data
        .get(*pos)
        .ok_or_else(|| decode_err("unexpected end of tile data"))?;
    *pos += 1;
    Ok(b)
}

fn read_bytes<'a>(data: &'a [u8], pos: &mut usize, n: usize) -> Result<&'a [u8]> {
    let end = *pos + n;
    let slice = data
        .get(*pos..end)
        .ok_or_else(|| decode_err("unexpected end of tile data"))?;
    *pos = end;
    Ok(slice)
}

/// RFC 6143 §7.7.6 run-length encoding: keep adding 255 while the byte read
/// is 255, terminate on the first byte < 255 (added, plus the implicit +1).
fn read_run_length(data: &[u8], pos: &mut usize) -> Result<usize> {
    let mut run = 1usize;
    loop {
        let b = read_u8(data, pos)?;
        run += b as usize;
        if b != 255 {
            break;
        }
    }
    Ok(run)
}

/// Paint `run` consecutive pixels (row-major within the tile) starting at
/// linear offset `start`.
fn paint_run(
    out: &mut [u8],
    buf_w: usize,
    tx: usize,
    ty: usize,
    tw: usize,
    th: usize,
    start: usize,
    run: usize,
    rgb: (u8, u8, u8),
) {
    let end = (start + run).min(tw * th);
    for idx in start..end {
        let row = idx / tw;
        let col = idx % tw;
        set_pixel(out, buf_w, tx + col, ty + row, rgb);
    }
}

#[allow(clippy::too_many_arguments)]
fn decode_tile(
    data: &[u8],
    mut pos: usize,
    out: &mut [u8],
    buf_w: usize,
    tx: usize,
    ty: usize,
    tw: usize,
    th: usize,
    fmt: &PixelFormat,
    cpx: usize,
) -> Result<usize> {
    let sub = read_u8(data, &mut pos)?;
    match sub {
        0 => {
            // Raw: tw*th CPIXELs, row-major.
            for row in 0..th {
                for col in 0..tw {
                    let px = read_bytes(data, &mut pos, cpx)?;
                    let rgb = decode_packed_pixel(px, fmt);
                    set_pixel(out, buf_w, tx + col, ty + row, rgb);
                }
            }
        }
        1 => {
            // Solid: one CPIXEL fills the whole tile.
            let px = read_bytes(data, &mut pos, cpx)?;
            let rgb = decode_packed_pixel(px, fmt);
            fill_rect(out, buf_w, tx, ty, tw, th, rgb);
        }
        2..=16 => {
            // Packed Palette: `sub` palette entries, then bit-packed indices
            // (1/2/4 bits per pixel depending on palette size), each row
            // byte-aligned.
            let palette_size = sub as usize;
            let mut palette = Vec::with_capacity(palette_size);
            for _ in 0..palette_size {
                let px = read_bytes(data, &mut pos, cpx)?;
                palette.push(decode_packed_pixel(px, fmt));
            }
            let bits: u32 = if palette_size <= 2 {
                1
            } else if palette_size <= 4 {
                2
            } else {
                4
            };
            for row in 0..th {
                let mut byte = 0u8;
                let mut bitpos = 0u32;
                for col in 0..tw {
                    if bitpos == 0 {
                        byte = read_u8(data, &mut pos)?;
                        bitpos = 8;
                    }
                    bitpos -= bits;
                    let idx = ((byte >> bitpos) & ((1u8 << bits) - 1)) as usize;
                    let rgb = palette.get(idx).copied().unwrap_or((0, 0, 0));
                    set_pixel(out, buf_w, tx + col, ty + row, rgb);
                }
            }
        }
        128 => {
            // Plain RLE: (CPIXEL, run-length) pairs until the tile is full.
            let mut count = 0usize;
            let total = tw * th;
            while count < total {
                let px = read_bytes(data, &mut pos, cpx)?;
                let rgb = decode_packed_pixel(px, fmt);
                let run = read_run_length(data, &mut pos)?;
                paint_run(out, buf_w, tx, ty, tw, th, count, run, rgb);
                count += run;
            }
        }
        130..=255 => {
            // Palette RLE: palette, then (index[+run-length if high bit set]) entries.
            let palette_size = sub as usize - 128;
            let mut palette = Vec::with_capacity(palette_size);
            for _ in 0..palette_size {
                let px = read_bytes(data, &mut pos, cpx)?;
                palette.push(decode_packed_pixel(px, fmt));
            }
            let mut count = 0usize;
            let total = tw * th;
            while count < total {
                let idx_byte = read_u8(data, &mut pos)?;
                let idx = (idx_byte & 0x7f) as usize;
                let run = if idx_byte & 0x80 != 0 {
                    read_run_length(data, &mut pos)?
                } else {
                    1
                };
                let rgb = palette.get(idx).copied().unwrap_or((0, 0, 0));
                paint_run(out, buf_w, tx, ty, tw, th, count, run, rgb);
                count += run;
            }
        }
        other => {
            return Err(decode_err(format!("unsupported tile subencoding {other}")));
        }
    }
    Ok(pos)
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::Compress;
    use rfb_encodings::zrle::encode_zrle_persistent;

    /// Matches `rfb_encodings::PixelFormat::rgba32()` (R,G,B,pad byte order).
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

    /// Solid blocks + a repeating stripe (palette/RLE-friendly) plus scattered
    /// noise (forces some tiles to Raw) — spans several 64x64 tiles.
    fn synthetic_image(w: usize, h: usize) -> Vec<u8> {
        let mut buf = vec![0u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) * 4;
                let (r, g, b) = if (x + y) % 23 == 0 {
                    (
                        (x * 31 % 256) as u8,
                        (y * 17 % 256) as u8,
                        ((x * y) % 256) as u8,
                    )
                } else if (x / 16) % 2 == 0 {
                    (10, 200, 10)
                } else {
                    (10, 10, 200)
                };
                buf[i] = r;
                buf[i + 1] = g;
                buf[i + 2] = b;
                buf[i + 3] = 255;
            }
        }
        buf
    }

    #[tokio::test]
    async fn round_trips_and_keeps_persistent_stream_in_sync_across_rects() {
        let (w, h) = (130u16, 90u16); // spans multiple 64x64 tiles, not tile-aligned
        let rfb_fmt = rfb_encodings::PixelFormat::rgba32();
        let mut compressor = Compress::new(flate2::Compression::default(), true);
        let mut stream = ZrleStream::new();

        for seed in [0usize, 1usize] {
            let mut original = synthetic_image(w as usize, h as usize);
            if seed == 1 {
                // Perturb the second rect so it's not byte-identical to the first.
                for px in original.chunks_exact_mut(4) {
                    px[0] = px[0].wrapping_add(40);
                }
            }
            let encoded =
                encode_zrle_persistent(&original, w, h, &rfb_fmt, &mut compressor).unwrap();
            let mut cursor: &[u8] = &encoded;
            let decoded = stream
                .decode(&mut cursor, w, h, &reference_fmt())
                .await
                .unwrap();
            assert_eq!(decoded, original);
        }
    }
}
