/// X11 keysym constants used in VNC KeyEvent messages.
/// For printable ASCII/Latin-1 characters, the keysym equals the Unicode code point.
pub mod keysym {
    pub const BACKSPACE: u32 = 0xFF08;
    pub const TAB: u32 = 0xFF09;
    pub const RETURN: u32 = 0xFF0D;
    pub const ESCAPE: u32 = 0xFF1B;
    pub const DELETE: u32 = 0xFFFF;
    pub const HOME: u32 = 0xFF50;
    pub const LEFT: u32 = 0xFF51;
    pub const UP: u32 = 0xFF52;
    pub const RIGHT: u32 = 0xFF53;
    pub const DOWN: u32 = 0xFF54;
    pub const PAGE_UP: u32 = 0xFF55;
    pub const PAGE_DOWN: u32 = 0xFF56;
    pub const END: u32 = 0xFF57;
    pub const INSERT: u32 = 0xFF63;
    pub const F1: u32 = 0xFFBE;
    pub const F2: u32 = 0xFFBF;
    pub const F3: u32 = 0xFFC0;
    pub const F4: u32 = 0xFFC1;
    pub const F5: u32 = 0xFFC2;
    pub const F6: u32 = 0xFFC3;
    pub const F7: u32 = 0xFFC4;
    pub const F8: u32 = 0xFFC5;
    pub const F9: u32 = 0xFFC6;
    pub const F10: u32 = 0xFFC7;
    pub const F11: u32 = 0xFFC8;
    pub const F12: u32 = 0xFFC9;
    pub const SHIFT_L: u32 = 0xFFE1;
    pub const SHIFT_R: u32 = 0xFFE2;
    pub const CTRL_L: u32 = 0xFFE3;
    pub const CTRL_R: u32 = 0xFFE4;
    pub const ALT_L: u32 = 0xFFE9;
    pub const ALT_R: u32 = 0xFFEA;
    pub const SUPER_L: u32 = 0xFFEB;
    pub const SUPER_R: u32 = 0xFFEC;
    pub const SPACE: u32 = 0x0020;

    /// Convert a Unicode character to its X11 keysym.
    ///
    /// Latin-1 (up to U+00FF) keysyms equal the code point. Everything above —
    /// e.g. the Hungarian ő/ű or €, which have no Latin-1 keysym — uses the
    /// X11 "Unicode keysym" form, `0x0100_0000 + code point`.
    pub fn from_char(c: char) -> u32 {
        let cp = c as u32;
        if cp <= 0xFF { cp } else { 0x0100_0000 + cp }
    }

    /// The characters of `text` with the keysym that types each: a line break
    /// (LF, CR or CRLF) and a tab are the Return and Tab keys, whose code
    /// points are no keysyms.
    pub fn typed(text: &str) -> impl Iterator<Item = (char, u32)> + '_ {
        let mut chars = text.chars().peekable();
        std::iter::from_fn(move || {
            let c = chars.next()?;
            if c == '\r' {
                chars.next_if_eq(&'\n');
            }
            Some(match c {
                '\n' | '\r' => (c, RETURN),
                '\t' => (c, TAB),
                _ => (c, from_char(c)),
            })
        })
    }
}

/// Mouse button bit masks for VNC PointerEvent.
#[cfg(test)]
mod tests {
    use super::keysym::{RETURN, TAB, from_char, typed};

    #[test]
    fn line_breaks_and_tabs_are_typed_as_their_keys() {
        let keys: Vec<u32> = typed("a\tb\nc\r\nd\r").map(|(_, sym)| sym).collect();
        assert_eq!(keys, [0x61, TAB, 0x62, RETURN, 0x63, RETURN, 0x64, RETURN]);
    }

    #[test]
    fn latin1_keysym_is_the_code_point() {
        assert_eq!(from_char('a'), 0x61);
        assert_eq!(from_char('é'), 0xE9);
    }

    #[test]
    fn characters_above_latin1_use_the_unicode_keysym_form() {
        assert_eq!(from_char('ő'), 0x0100_0151);
        assert_eq!(from_char('€'), 0x0100_20AC);
    }
}

pub mod button {
    pub const LEFT: u8 = 0x01;
    pub const MIDDLE: u8 = 0x02;
    pub const RIGHT: u8 = 0x04;
    pub const SCROLL_UP: u8 = 0x08;
    pub const SCROLL_DOWN: u8 = 0x10;
}
