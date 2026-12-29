//! Tight encoding (type 7) — RFC 6143 §7.7.7. The most complex encoding:
//! a compression-control byte selects which of 4 independent, persistent
//! zlib streams to use (and which of them to reset), then one of several
//! "compression types" applies:
//!
//! - **Fill**: the whole rectangle is a single solid TPIXEL.
//! - **JPEG**: not implemented — servers only send this if the client
//!   requests a JPEG quality-level pseudo-encoding, which we never do, so a
//!   compliant server will never choose it.
//! - **Basic**: raw/filtered pixel data, optionally zlib-compressed (skipped
//!   for small payloads below [`MIN_TO_COMPRESS`]), with one of three pixel
//!   filters: Copy (raw TPIXELs), Palette (indexed), or Gradient (predictive
//!   delta coding).
//!
//! A TPIXEL drops the padding byte in the common 32bpp/depth<=24 truecolour
//! case, like ZRLE's CPIXEL. Unlike a CPIXEL its bytes are then always red,
//! green, blue, whatever the pixel format's shifts say.

use flate2::Decompress;
use tokio::io::{AsyncRead, AsyncReadExt};

use super::common::{decode_pixel, fill_rect, packed_pixel_len, set_pixel};
use super::zlib::inflate;
use crate::error::{Result, VncError};
use crate::vnc::protocol::{ENCODING_TIGHT, PixelFormat};

/// Below this many bytes, filtered pixel data is sent uncompressed with no
/// zlib framing at all (not worth the overhead) — a wire-format constant
/// both sides must agree on, not an implementation choice.
const MIN_TO_COMPRESS: usize = 12;

fn decode_err(message: impl Into<String>) -> VncError {
    VncError::DecodeError {
        encoding: ENCODING_TIGHT,
        message: message.into(),
    }
}

pub struct TightStreams {
    streams: [Decompress; 4],
}

impl TightStreams {
    pub fn new() -> Self {
        Self {
            streams: [
                Decompress::new(true),
                Decompress::new(true),
                Decompress::new(true),
                Decompress::new(true),
            ],
        }
    }

    /// Decode a Tight-encoded rectangle into an RGBA8 buffer (`w * h * 4`).
    pub async fn decode(
        &mut self,
        reader: &mut (impl AsyncRead + Unpin),
        w: u16,
        h: u16,
        fmt: &PixelFormat,
    ) -> Result<Vec<u8>> {
        let (wu, hu) = (w as usize, h as usize);
        let mut out = vec![0u8; wu * hu * 4];
        let tpx = packed_pixel_len(fmt);

        let ccb = reader.read_u8().await?;
        for i in 0..4 {
            if ccb & (1 << i) != 0 {
                self.streams[i] = Decompress::new(true);
            }
        }
        let comp_ctl = (ccb >> 4) & 0x0f;

        if comp_ctl & 0x08 != 0 {
            match comp_ctl {
                0x08 => {
                    // Fill: one TPIXEL for the whole rectangle.
                    let mut px = [0u8; 4];
                    reader.read_exact(&mut px[..tpx]).await?;
                    let rgb = decode_tpixel(&px[..tpx], fmt);
                    fill_rect(&mut out, wu, 0, 0, wu, hu, rgb);
                    return Ok(out);
                }
                0x09 => {
                    return Err(decode_err(
                        "server sent JPEG data despite no JPEG quality level being requested",
                    ));
                }
                other => {
                    return Err(decode_err(format!(
                        "unsupported compression-control value 0x{other:x}"
                    )));
                }
            }
        }

        // Basic compression: bits 0-1 of comp_ctl select the zlib stream,
        // bit 2 says an explicit filter-id byte follows (default: Copy).
        let stream_id = (comp_ctl & 0x03) as usize;
        let explicit_filter = comp_ctl & 0x04 != 0;
        let filter = if explicit_filter {
            match reader.read_u8().await? {
                0 => Filter::Copy,
                1 => Filter::Palette,
                2 => Filter::Gradient,
                other => {
                    return Err(decode_err(format!("unsupported filter id {other}")));
                }
            }
        } else {
            Filter::Copy
        };

        let mut palette: Vec<(u8, u8, u8)> = Vec::new();
        if filter == Filter::Palette {
            let palette_size = reader.read_u8().await? as usize + 1;
            let mut px = [0u8; 4];
            for _ in 0..palette_size {
                reader.read_exact(&mut px[..tpx]).await?;
                palette.push(decode_tpixel(&px[..tpx], fmt));
            }
        }

        let data_len = match filter {
            Filter::Copy | Filter::Gradient => wu * hu * tpx,
            Filter::Palette => {
                let bits: usize = if palette.len() == 2 { 1 } else { 8 };
                let row_bytes = (wu * bits).div_ceil(8);
                row_bytes * hu
            }
        };

        let filtered = if data_len < MIN_TO_COMPRESS {
            let mut buf = vec![0u8; data_len];
            reader.read_exact(&mut buf).await?;
            buf
        } else {
            let len = read_compact_length(reader).await?;
            let mut compressed = vec![0u8; len];
            reader.read_exact(&mut compressed).await?;
            inflate(
                &mut self.streams[stream_id],
                &compressed,
                data_len,
                ENCODING_TIGHT,
            )?
        };

        match filter {
            Filter::Copy => {
                for row in 0..hu {
                    for col in 0..wu {
                        let i = (row * wu + col) * tpx;
                        let rgb = decode_tpixel(&filtered[i..i + tpx], fmt);
                        set_pixel(&mut out, wu, col, row, rgb);
                    }
                }
            }
            Filter::Palette => {
                let bits: u32 = if palette.len() == 2 { 1 } else { 8 };
                let row_bytes = (wu * bits as usize).div_ceil(8);
                for row in 0..hu {
                    let row_data = &filtered[row * row_bytes..(row + 1) * row_bytes];
                    if bits == 8 {
                        for col in 0..wu {
                            let idx = row_data[col] as usize;
                            let rgb = palette.get(idx).copied().unwrap_or((0, 0, 0));
                            set_pixel(&mut out, wu, col, row, rgb);
                        }
                    } else {
                        // 1-bit indices, MSB first, byte-aligned per row.
                        for col in 0..wu {
                            let byte = row_data[col / 8];
                            let bit = 7 - (col % 8);
                            let idx = ((byte >> bit) & 0x01) as usize;
                            let rgb = palette.get(idx).copied().unwrap_or((0, 0, 0));
                            set_pixel(&mut out, wu, col, row, rgb);
                        }
                    }
                }
            }
            Filter::Gradient => {
                for row in 0..hu {
                    for col in 0..wu {
                        let i = (row * wu + col) * tpx;
                        let residual = decode_tpixel(&filtered[i..i + tpx], fmt);
                        let left = if col > 0 {
                            get_pixel(&out, wu, col - 1, row)
                        } else {
                            (0, 0, 0)
                        };
                        let above = if row > 0 {
                            get_pixel(&out, wu, col, row - 1)
                        } else {
                            (0, 0, 0)
                        };
                        let above_left = if col > 0 && row > 0 {
                            get_pixel(&out, wu, col - 1, row - 1)
                        } else {
                            (0, 0, 0)
                        };
                        let rgb = (
                            gradient_channel(left.0, above.0, above_left.0, residual.0),
                            gradient_channel(left.1, above.1, above_left.1, residual.1),
                            gradient_channel(left.2, above.2, above_left.2, residual.2),
                        );
                        set_pixel(&mut out, wu, col, row, rgb);
                    }
                }
            }
        }

        Ok(out)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Filter {
    Copy,
    Palette,
    Gradient,
}

fn decode_tpixel(bytes: &[u8], fmt: &PixelFormat) -> (u8, u8, u8) {
    match *bytes {
        [r, g, b] => (r, g, b),
        _ => decode_pixel(bytes, fmt),
    }
}

fn get_pixel(buf: &[u8], buf_w: usize, x: usize, y: usize) -> (u8, u8, u8) {
    let i = (y * buf_w + x) * 4;
    (buf[i], buf[i + 1], buf[i + 2])
}

/// Tight's gradient predictor: clamp(left + above - above_left) per channel,
/// then add the (wrapping) residual the encoder sent.
fn gradient_channel(left: u8, above: u8, above_left: u8, residual: u8) -> u8 {
    let pred = (left as i32 + above as i32 - above_left as i32).clamp(0, 255) as u8;
    pred.wrapping_add(residual)
}

/// Tight's variable-length "compact length": up to 3 bytes, 7 bits per byte
/// with the high bit as a continuation flag (the final byte contributes all
/// 8 bits).
async fn read_compact_length(reader: &mut (impl AsyncRead + Unpin)) -> Result<usize> {
    let b0 = reader.read_u8().await?;
    let mut len = (b0 & 0x7f) as usize;
    if b0 & 0x80 == 0 {
        return Ok(len);
    }
    let b1 = reader.read_u8().await?;
    len |= ((b1 & 0x7f) as usize) << 7;
    if b1 & 0x80 == 0 {
        return Ok(len);
    }
    let b2 = reader.read_u8().await?;
    len |= (b2 as usize) << 14;
    Ok(len)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The format the client asks for; red is not in the lowest byte.
    fn reference_fmt() -> PixelFormat {
        PixelFormat::rgba32()
    }

    #[tokio::test]
    async fn a_red_fill_is_red() {
        let mut wire: &[u8] = &[0x80, 0xff, 0, 0];
        let px = TightStreams::new()
            .decode(&mut wire, 1, 1, &reference_fmt())
            .await
            .unwrap();
        assert_eq!(px, [255, 0, 0, 255]);
    }

    fn solid_image(w: usize, h: usize, rgb: (u8, u8, u8)) -> Vec<u8> {
        let mut buf = vec![0u8; w * h * 4];
        for px in buf.chunks_exact_mut(4) {
            px[0] = rgb.0;
            px[1] = rgb.1;
            px[2] = rgb.2;
            px[3] = 255;
        }
        buf
    }

    fn few_colour_image(w: usize, h: usize) -> Vec<u8> {
        let palette = [
            (200u8, 30u8, 30u8),
            (30, 200, 30),
            (30, 30, 200),
            (220, 220, 30),
        ];
        let mut buf = vec![0u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                let (r, g, b) = palette[(x / 4 + y / 4) % palette.len()];
                let i = (y * w + x) * 4;
                buf[i] = r;
                buf[i + 1] = g;
                buf[i + 2] = b;
                buf[i + 3] = 255;
            }
        }
        buf
    }

    fn noisy_image(w: usize, h: usize) -> Vec<u8> {
        let mut buf = vec![0u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) * 4;
                buf[i] = (x * 37 % 256) as u8;
                buf[i + 1] = (y * 53 % 256) as u8;
                buf[i + 2] = ((x + y) * 19 % 256) as u8;
                buf[i + 3] = 255;
            }
        }
        buf
    }

    async fn round_trip(w: u16, h: u16, original: &[u8]) -> Vec<u8> {
        let encoder = rfb_encodings::get_encoder(rfb_encodings::ENCODING_TIGHT).unwrap();
        let encoded = encoder.encode(original, w, h, 0, 6);
        let mut cursor: &[u8] = &encoded;
        let mut streams = TightStreams::new();
        streams
            .decode(&mut cursor, w, h, &reference_fmt())
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn round_trips_solid_fill() {
        let (w, h) = (24u16, 18u16);
        let original = solid_image(w as usize, h as usize, (77, 88, 99));
        let decoded = round_trip(w, h, &original).await;
        assert_eq!(decoded, original);
    }

    fn two_colour_image(w: usize, h: usize) -> Vec<u8> {
        let palette = [(15u8, 200u8, 15u8), (200, 15, 200)];
        let mut buf = vec![0u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                let (r, g, b) = palette[(x + y) % 2];
                let i = (y * w + x) * 4;
                buf[i] = r;
                buf[i + 1] = g;
                buf[i + 2] = b;
                buf[i + 3] = 255;
            }
        }
        buf
    }

    #[tokio::test]
    async fn round_trips_two_colour_mono_palette() {
        let (w, h) = (29u16, 23u16); // not byte-aligned, exercises row padding
        let original = two_colour_image(w as usize, h as usize);
        let decoded = round_trip(w, h, &original).await;
        assert_eq!(decoded, original);
    }

    #[tokio::test]
    async fn round_trips_few_colour_palette() {
        let (w, h) = (32u16, 32u16);
        let original = few_colour_image(w as usize, h as usize);
        let decoded = round_trip(w, h, &original).await;
        assert_eq!(decoded, original);
    }

    #[tokio::test]
    async fn round_trips_full_colour_copy() {
        let (w, h) = (48u16, 40u16);
        let original = noisy_image(w as usize, h as usize);
        let decoded = round_trip(w, h, &original).await;
        assert_eq!(decoded, original);
    }
}
