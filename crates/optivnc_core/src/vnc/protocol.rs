use crate::error::{Result, VncError};

/// Upper bound for a compressed rectangle payload (Zlib / ZRLE / Tight).
pub const MAX_PAYLOAD_LEN: usize = 64 * 1024 * 1024;
/// Upper bound for a text field the server sends (failure reason, desktop
/// name, clipboard).
pub const MAX_TEXT_LEN: usize = 16 * 1024 * 1024;
/// Upper bound for a framebuffer, or any single rectangle, in pixels
/// (8192 x 8192 = 256 MiB of RGBA).
pub const MAX_FB_PIXELS: usize = 8192 * 8192;
/// Upper bound for a cursor image, in pixels (1024 x 1024).
pub const MAX_CURSOR_PIXELS: usize = 1024 * 1024;
/// Upper bound for the number of capabilities in a Tight negotiation list.
pub const MAX_CAPABILITIES: u32 = 256;

/// Validate a length the server sent before it is used to size an allocation,
/// so a hostile or corrupted peer cannot make us abort on out-of-memory.
pub fn checked_len(len: u32, max: usize, what: &str) -> Result<usize> {
    let len = len as usize;
    if len > max {
        return Err(VncError::Protocol(format!(
            "{what} length {len} exceeds the {max}-byte limit"
        )));
    }
    Ok(len)
}

/// Validate a server-supplied width x height before allocating a buffer for it.
pub fn check_dims(w: u16, h: u16, what: &str) -> Result<()> {
    if w as usize * h as usize > MAX_FB_PIXELS {
        return Err(VncError::Protocol(format!(
            "{what} size {w}x{h} exceeds the {MAX_FB_PIXELS}-pixel limit"
        )));
    }
    Ok(())
}

// Security types
pub const SECURITY_NONE: u8 = 1;
pub const SECURITY_VNC_AUTH: u8 = 2;
/// RSA-AES types (see `ra2`); "NE" ones encrypt only the login,
/// "R" ones change keys after it.
pub const SECURITY_RA2: u8 = 5;
pub const SECURITY_RA2NE: u8 = 6;
pub const SECURITY_RA2R: u8 = 13;
pub const SECURITY_APPLE: u8 = 30;
pub const SECURITY_RA2_256: u8 = 129;
pub const SECURITY_RA2NE_256: u8 = 130;
pub const SECURITY_RA2R_256: u8 = 133;
pub const SECURITY_TIGHT: u8 = 16;
pub const SECURITY_VENCRYPT: u8 = 19;

// Client -> Server message types
pub const MSG_SET_PIXEL_FORMAT: u8 = 0;
pub const MSG_SET_ENCODINGS: u8 = 2;
pub const MSG_FB_UPDATE_REQUEST: u8 = 3;
pub const MSG_KEY_EVENT: u8 = 4;
pub const MSG_POINTER_EVENT: u8 = 5;

// Encoding types
pub const ENCODING_RAW: i32 = 0;
pub const ENCODING_COPY_RECT: i32 = 1;
pub const ENCODING_HEXTILE: i32 = 5;
pub const ENCODING_ZLIB: i32 = 6;
pub const ENCODING_TIGHT: i32 = 7;
pub const ENCODING_ZRLE: i32 = 16;

// Pseudo-encodings
pub const ENCODING_DESKTOP_SIZE: i32 = -223;
pub const ENCODING_LAST_RECT: i32 = -224;
pub const ENCODING_CURSOR: i32 = -239;
pub const ENCODING_EXT_DESKTOP_SIZE: i32 = -308;

#[derive(Debug, Clone)]
pub struct PixelFormat {
    pub bits_per_pixel: u8,
    pub depth: u8,
    pub big_endian: bool,
    pub true_colour: bool,
    pub red_max: u16,
    pub green_max: u16,
    pub blue_max: u16,
    pub red_shift: u8,
    pub green_shift: u8,
    pub blue_shift: u8,
}

impl PixelFormat {
    /// 32bpp little-endian: pixel bytes are [B, G, R, X]
    pub fn rgba32() -> Self {
        Self {
            bits_per_pixel: 32,
            depth: 24,
            big_endian: false,
            true_colour: true,
            red_max: 255,
            green_max: 255,
            blue_max: 255,
            red_shift: 16,
            green_shift: 8,
            blue_shift: 0,
        }
    }

    pub fn bytes_per_pixel(&self) -> usize {
        (self.bits_per_pixel / 8) as usize
    }
}

#[derive(Debug, Clone)]
pub struct ServerInfo {
    pub width: u16,
    pub height: u16,
    pub pixel_format: PixelFormat,
    pub name: String,
}
