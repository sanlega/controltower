//! Keyboard translation for AMT KVM.
//!
//! AMT only accepts keysyms from XK_LATIN1 and XK_MISCELLANY (plus a few Intel extras) and maps
//! them to a US layout. Modes:
//! - `physical` / `es`: the browser's physical key (XT scancode, via the QEMU extended key event
//!   that noVNC sends once the server advertises it) is mapped to the US keysym of that key, so the
//!   remote layout decides the character (same idea as MeshCommander's e.code mapping).
//!   `es` is physical mode for a Spanish keyboard on both ends; it also maps the ISO 102nd key (<>).
//! - `us`: keysym passthrough (characters), for a remote using a US layout.

use std::collections::HashSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    Physical,
    Us,
    Es,
}

impl Layout {
    pub fn parse(s: &str) -> Layout {
        match s {
            "us" => Layout::Us,
            "es" => Layout::Es,
            _ => Layout::Physical,
        }
    }
    pub fn uses_scancodes(self) -> bool {
        self != Layout::Us
    }
}

/// Intel AMT extra keysym for the European 102-key backslash/pipe (the `<>` key on ES keyboards).
pub const XK_INTEL_EU_102: u32 = 0x1717_0056;

/// Keysyms AMT firmware accepts.
pub fn amt_accepts(k: u32) -> bool {
    (0x20..=0xff).contains(&k) || (0xff00..=0xffff).contains(&k) || k == XK_INTEL_EU_102
}

/// XT scancode (noVNC/QEMU encoding: extended keys are 0x80 | code) -> US keysym (unshifted).
pub fn scancode_to_keysym(code: u32) -> Option<u32> {
    let c = code as u8;
    let ext = (0x80..=0xff).contains(&code);
    if code > 0xff {
        return None;
    }
    Some(if ext {
        match c & 0x7f {
            0x1c => 0xff0d, // KP Enter
            0x1d => 0xffe4, // Right Ctrl
            0x35 => b'/' as u32,
            0x37 => 0xff61, // Print
            0x38 => 0xffea, // Right Alt / AltGr
            0x47 => 0xff50,
            0x48 => 0xff52,
            0x49 => 0xff55,
            0x4b => 0xff51,
            0x4d => 0xff53,
            0x4f => 0xff57,
            0x50 => 0xff54,
            0x51 => 0xff56,
            0x52 => 0xff63,
            0x53 => 0xffff,
            0x5b => 0xffe7, // Left Meta
            0x5c => 0xffe8, // Right Meta
            0x5d => 0xff67, // Menu
            _ => return None,
        }
    } else {
        const ROW: &[u8] = b"\x1b1234567890-=\x08\tqwertyuiop[]\r\x00asdfghjkl;'`\x00\\zxcvbnm,./";
        match c {
            0x01..=0x35 => match c {
                0x01 => 0xff1b,
                0x0e => 0xff08,
                0x0f => 0xff09,
                0x1c => 0xff0d,
                0x1d => 0xffe3,
                0x2a => 0xffe1,
                _ => ROW[(c - 1) as usize] as u32,
            },
            0x36 => 0xffe2,
            0x37 => b'*' as u32,
            0x38 => 0xffe9,
            0x39 => 0x20,
            0x3a => 0xffe5,
            0x3b..=0x44 => 0xffbe + (c - 0x3b) as u32, // F1-F10
            0x45 => 0xff7f,
            0x46 => 0xff14,
            // Numpad sends digits like MeshCommander, independent of NumLock.
            0x47 => b'7' as u32,
            0x48 => b'8' as u32,
            0x49 => b'9' as u32,
            0x4a => b'-' as u32,
            0x4b => b'4' as u32,
            0x4c => b'5' as u32,
            0x4d => b'6' as u32,
            0x4e => b'+' as u32,
            0x4f => b'1' as u32,
            0x50 => b'2' as u32,
            0x51 => b'3' as u32,
            0x52 => b'0' as u32,
            0x53 => b'.' as u32,
            0x56 => XK_INTEL_EU_102,
            0x57 => 0xffc8, // F11
            0x58 => 0xffc9, // F12
            _ => return None,
        }
    })
}

/// Tracks modifier state and pressed keys so they can be released on focus loss / disconnect.
#[derive(Debug)]
pub struct KeyState {
    pub layout: Layout,
    shift: bool,
    pressed: HashSet<u32>,
}

impl KeyState {
    pub fn new(layout: Layout) -> Self {
        KeyState {
            layout,
            shift: false,
            pressed: HashSet::new(),
        }
    }

    /// Translate one key event into the keysym to send upstream (None = drop).
    pub fn translate(&mut self, down: bool, keysym: u32, scancode: Option<u32>) -> Option<u32> {
        let mut k = match (
            self.layout.uses_scancodes(),
            scancode.and_then(scancode_to_keysym),
        ) {
            (true, Some(k)) => k,
            _ => keysym,
        };
        if k == 0xffe1 || k == 0xffe2 {
            self.shift = down;
        }
        // Physical mode: letters follow Shift (MeshCommander behaviour); the firmware applies Shift itself.
        if self.layout.uses_scancodes()
            && scancode.is_some()
            && (b'a' as u32..=b'z' as u32).contains(&k)
            && self.shift
        {
            k -= 32;
        }
        if !amt_accepts(k) {
            return None;
        }
        // A key-up must release what was pressed, even if Shift changed in between.
        if !down {
            let alt = if (b'A' as u32..=b'Z' as u32).contains(&k) {
                k + 32
            } else if (b'a' as u32..=b'z' as u32).contains(&k) {
                k - 32
            } else {
                k
            };
            if !self.pressed.remove(&k) && self.pressed.remove(&alt) {
                k = alt;
            }
        } else {
            self.pressed.insert(k);
        }
        Some(k)
    }

    /// Keysyms to release (key-up) now.
    pub fn release_all(&mut self) -> Vec<u32> {
        self.shift = false;
        self.pressed.drain().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_physical_keys() {
        assert_eq!(scancode_to_keysym(0x1e), Some(b'a' as u32));
        assert_eq!(scancode_to_keysym(0x02), Some(b'1' as u32));
        assert_eq!(scancode_to_keysym(0x44), Some(0xffc7)); // F10
        assert_eq!(scancode_to_keysym(0x58), Some(0xffc9)); // F12
        assert_eq!(scancode_to_keysym(0x80 | 0x48), Some(0xff52)); // Up
        assert_eq!(scancode_to_keysym(0x80 | 0x53), Some(0xffff)); // Delete
        assert_eq!(scancode_to_keysym(0x56), Some(XK_INTEL_EU_102));
        assert_eq!(scancode_to_keysym(0x27), Some(b';' as u32)); // ñ position on ES
    }

    #[test]
    fn shift_and_release() {
        let mut s = KeyState::new(Layout::Physical);
        assert_eq!(s.translate(true, 0xffe1, Some(0x2a)), Some(0xffe1));
        assert_eq!(
            s.translate(true, b'A' as u32, Some(0x1e)),
            Some(b'A' as u32)
        );
        assert_eq!(s.translate(false, 0xffe1, Some(0x2a)), Some(0xffe1));
        // released without shift: must release the uppercase keysym that was pressed
        assert_eq!(
            s.translate(false, b'a' as u32, Some(0x1e)),
            Some(b'A' as u32)
        );
        assert!(s.release_all().is_empty());
        assert_eq!(
            s.translate(true, b'x' as u32, Some(0x2d)),
            Some(b'x' as u32)
        );
        assert_eq!(s.release_all(), vec![b'x' as u32]);
    }

    #[test]
    fn us_mode_filters_unsupported_keysyms() {
        let mut s = KeyState::new(Layout::Us);
        assert_eq!(s.translate(true, 0xf1, Some(0x27)), Some(0xf1)); // ñ is Latin-1
        assert_eq!(s.translate(true, 0x20ac, None), None); // € is not accepted by AMT
    }
}
