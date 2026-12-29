//! Per-encoding decoders for FramebufferUpdate rectangles.
//!
//! No GUI (egui/eframe) dependencies belong in this module — it must stay
//! usable from a headless core so a future UI shell (e.g. a Flutter front-end
//! over FFI) can link against it directly.

pub mod common;
pub mod copyrect;
pub mod cursor;
pub mod hextile;
pub mod raw;
pub mod tight;
pub mod zlib;
pub mod zrle;

use super::protocol::{
    ENCODING_COPY_RECT, ENCODING_CURSOR, ENCODING_DESKTOP_SIZE, ENCODING_EXT_DESKTOP_SIZE,
    ENCODING_HEXTILE, ENCODING_LAST_RECT, ENCODING_RAW, ENCODING_TIGHT, ENCODING_ZLIB, ENCODING_ZRLE,
};

/// Encodings we advertise via SetEncodings, most-preferred first. This is the
/// single source of truth for both what we request and what the dispatch
/// loop in `client.rs` can decode — keeping them in sync means a compliant
/// server will never hand us an encoding we can't parse.
pub const SUPPORTED_ENCODINGS: &[i32] = &[
    ENCODING_TIGHT,
    ENCODING_ZRLE,
    ENCODING_HEXTILE,
    ENCODING_ZLIB,
    ENCODING_COPY_RECT,
    ENCODING_RAW,
    ENCODING_CURSOR,
    ENCODING_LAST_RECT,
    ENCODING_EXT_DESKTOP_SIZE,
    // For servers that do not know the extended one.
    ENCODING_DESKTOP_SIZE,
];

/// Decoder-side state that must persist for the lifetime of a connection
/// (as opposed to being recreated per-rectangle or per-update): the Zlib and
/// ZRLE encodings each keep their own independent persistent zlib stream, and
/// Tight keeps 4 of its own (selected per-rectangle by the server).
pub struct DecoderState {
    pub zlib: zlib::ZlibStream,
    pub zrle: zrle::ZrleStream,
    pub tight: tight::TightStreams,
}

impl DecoderState {
    pub fn new() -> Self {
        Self {
            zlib: zlib::ZlibStream::new(),
            zrle: zrle::ZrleStream::new(),
            tight: tight::TightStreams::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A server may only use what the client asks for.
    #[test]
    fn both_ways_to_announce_a_new_size_are_asked_for() {
        assert!(SUPPORTED_ENCODINGS.contains(&ENCODING_DESKTOP_SIZE));
        assert!(SUPPORTED_ENCODINGS.contains(&ENCODING_EXT_DESKTOP_SIZE));
    }
}
