//! Zlib encoding (type 6) — RFC 6143 §7.7.5. Body is a u32 length followed
//! by that many bytes of zlib-compressed data which, once inflated, is Raw
//! pixel data for the rectangle. The zlib stream is **persistent for the
//! whole connection** — it is never reset between rectangles or updates.

use flate2::{Decompress, FlushDecompress, Status};
use tokio::io::{AsyncRead, AsyncReadExt};

use super::raw;
use crate::error::{Result, VncError};
use crate::vnc::protocol::{ENCODING_ZLIB, MAX_PAYLOAD_LEN, PixelFormat, checked_len};

pub struct ZlibStream {
    inflater: Decompress,
}

impl ZlibStream {
    pub fn new() -> Self {
        Self {
            inflater: Decompress::new(true),
        }
    }

    /// Decode a Zlib-encoded rectangle into an RGBA8 buffer (`w * h * 4`).
    pub async fn decode(
        &mut self,
        reader: &mut (impl AsyncRead + Unpin),
        w: u16,
        h: u16,
        fmt: &PixelFormat,
    ) -> Result<Vec<u8>> {
        let len = checked_len(reader.read_u32().await?, MAX_PAYLOAD_LEN, "Zlib payload")?;
        let mut compressed = vec![0u8; len];
        reader.read_exact(&mut compressed).await?;

        let expected = w as usize * h as usize * fmt.bytes_per_pixel();
        let raw_data = inflate(&mut self.inflater, &compressed, expected, ENCODING_ZLIB)?;
        Ok(raw::decode(&raw_data, w, h, fmt))
    }
}

/// Run `inflater` (a persistent, connection-lifetime stream) over `compressed`
/// until `expected` bytes have been produced. `encoding` is only used to tag
/// any resulting [`VncError::DecodeError`].
pub(super) fn inflate(
    inflater: &mut Decompress,
    compressed: &[u8],
    expected: usize,
    encoding: i32,
) -> Result<Vec<u8>> {
    let mut out = vec![0u8; expected];
    let mut in_pos = 0usize;
    let mut out_pos = 0usize;

    // Keep calling even after all of `compressed` has been consumed: the
    // decompressor can buffer output internally and only emit it on a
    // *subsequent* call (possibly with no new input at all). Stopping as
    // soon as `in_pos == compressed.len()` risks returning short — the bug
    // that originally caused "unexpected end of tile data" downstream.
    while out_pos < expected {
        let before_in = inflater.total_in();
        let before_out = inflater.total_out();
        let status = inflater
            .decompress(
                &compressed[in_pos..],
                &mut out[out_pos..],
                FlushDecompress::None,
            )
            .map_err(|e| VncError::DecodeError {
                encoding,
                message: format!("zlib inflate error: {e}"),
            })?;
        let consumed = (inflater.total_in() - before_in) as usize;
        let produced = (inflater.total_out() - before_out) as usize;
        in_pos += consumed;
        out_pos += produced;
        if status == Status::StreamEnd || (consumed == 0 && produced == 0) {
            // Either the stream ended, or a call — including one with no
            // remaining input — produced nothing new: truly drained/stuck.
            break;
        }
    }

    if out_pos < expected {
        return Err(VncError::DecodeError {
            encoding,
            message: format!("zlib stream: expected {expected} bytes, inflated {out_pos}"),
        });
    }
    Ok(out)
}

/// Like [`inflate`], but for callers (ZRLE) who don't know the decompressed
/// size ahead of time — grows the output buffer until all of `compressed`
/// has been consumed (a Z_SYNC_FLUSH boundary, since the encoder flushes
/// after every rectangle).
///
/// `max_out` bounds the inflated size: a small payload can expand enormously
/// (a decompression bomb), so exceeding it is an error rather than more memory.
pub(super) fn inflate_all(
    inflater: &mut Decompress,
    compressed: &[u8],
    max_out: usize,
    encoding: i32,
) -> Result<Vec<u8>> {
    // One byte of headroom lets us tell "exactly max_out" from "more than max_out".
    let limit = max_out.saturating_add(1);
    let mut out = vec![0u8; compressed.len().saturating_mul(4).max(4096).min(limit)];
    let mut in_pos = 0usize;
    let mut out_pos = 0usize;

    // Same reasoning as `inflate` above: don't stop the moment all of
    // `compressed` is consumed — keep calling (with an empty input slice
    // once exhausted) until a call truly produces nothing new, so any
    // output the decompressor was still buffering gets drained.
    loop {
        if out_pos == out.len() {
            if out.len() >= limit {
                return Err(VncError::DecodeError {
                    encoding,
                    message: format!("inflated data exceeds the {max_out}-byte limit"),
                });
            }
            let grown = out.len().saturating_mul(2).min(limit);
            out.resize(grown, 0);
        }
        let before_in = inflater.total_in();
        let before_out = inflater.total_out();
        let status = inflater
            .decompress(
                &compressed[in_pos..],
                &mut out[out_pos..],
                FlushDecompress::None,
            )
            .map_err(|e| VncError::DecodeError {
                encoding,
                message: format!("zlib inflate error: {e}"),
            })?;
        let consumed = (inflater.total_in() - before_in) as usize;
        let produced = (inflater.total_out() - before_out) as usize;
        in_pos += consumed;
        out_pos += produced;
        if status == Status::StreamEnd {
            break;
        }
        if consumed == 0 && produced == 0 {
            if in_pos < compressed.len() {
                return Err(VncError::DecodeError {
                    encoding,
                    message: "zlib inflate stalled".into(),
                });
            }
            // All input consumed and a drain call produced nothing new.
            break;
        }
    }

    if out_pos > max_out {
        return Err(VncError::DecodeError {
            encoding,
            message: format!("inflated data exceeds the {max_out}-byte limit"),
        });
    }
    out.truncate(out_pos);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::{Compress, Compression};
    use rfb_encodings::zlib::encode_zlib_persistent;

    /// Matches `rfb_encodings`' hardcoded R,G,B,pad byte order.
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

    /// A tiny payload that inflates far past the allowed size must be refused
    /// instead of growing the buffer without limit.
    #[test]
    fn inflate_all_rejects_a_decompression_bomb() {
        use flate2::FlushCompress;
        let zeros = vec![0u8; 8 * 1024 * 1024];
        let mut compressor = Compress::new(Compression::best(), true);
        let mut compressed = Vec::with_capacity(64 * 1024);
        compressor
            .compress_vec(&zeros, &mut compressed, FlushCompress::Sync)
            .unwrap();
        assert!(compressed.len() < 64 * 1024, "payload should be tiny");

        let mut inflater = Decompress::new(true);
        let err = inflate_all(&mut inflater, &compressed, 1024 * 1024, 16).unwrap_err();
        assert!(err.to_string().contains("exceeds"), "{err}");
    }

    /// Output of exactly the allowed size is fine.
    #[test]
    fn inflate_all_accepts_output_at_the_limit() {
        use flate2::FlushCompress;
        let data = vec![7u8; 5000];
        let mut compressor = Compress::new(Compression::default(), true);
        let mut compressed = Vec::with_capacity(8192);
        compressor
            .compress_vec(&data, &mut compressed, FlushCompress::Sync)
            .unwrap();
        let mut inflater = Decompress::new(true);
        let out = inflate_all(&mut inflater, &compressed, 5000, 16).unwrap();
        assert_eq!(out, data);
    }

    /// The Zlib encoding's whole point is a stream that's never reset
    /// between rectangles — verify two rects decoded back-to-back with the
    /// same `ZlibStream` both come back correct (not just the first).
    #[tokio::test]
    async fn round_trips_and_keeps_persistent_stream_in_sync_across_rects() {
        let (w, h) = (20u16, 15u16);
        let mut compressor = Compress::new(Compression::default(), true);
        let mut stream = ZlibStream::new();

        for rgb in [(10u8, 20u8, 30u8), (200, 100, 50)] {
            let original = solid_image(w as usize, h as usize, rgb);
            let encoded = encode_zlib_persistent(&original, &mut compressor).unwrap();
            let mut cursor: &[u8] = &encoded;
            let decoded = stream
                .decode(&mut cursor, w, h, &reference_fmt())
                .await
                .unwrap();
            assert_eq!(decoded, original);
        }
    }
}
