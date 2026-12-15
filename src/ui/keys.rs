//! Which keys are held down, whichever window has the keyboard: for push to
//! talk and the other keybinds, while you're in a game. Only the keys that
//! are bound are ever looked at.
//!
//! Windows and X11 can be asked. Wayland only says so while the keyboard is
//! in a window of XWayland's (this one, say); macOS isn't done.

use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The browser's name for a key, which keybinds are kept by; Linux's number
/// for it; Windows's.
#[rustfmt::skip]
const KEYS: &[(&str, u16, u16)] = &[
    ("ControlLeft", 29, 0xA2), ("ControlRight", 97, 0xA3), ("ShiftLeft", 42, 0xA0), ("ShiftRight", 54, 0xA1), ("AltLeft", 56, 0xA4), ("AltRight", 100, 0xA5), ("MetaLeft", 125, 0x5B), ("MetaRight", 126, 0x5C),
    ("KeyA", 30, 0x41), ("KeyB", 48, 0x42), ("KeyC", 46, 0x43), ("KeyD", 32, 0x44), ("KeyE", 18, 0x45), ("KeyF", 33, 0x46), ("KeyG", 34, 0x47), ("KeyH", 35, 0x48), ("KeyI", 23, 0x49), ("KeyJ", 36, 0x4A), ("KeyK", 37, 0x4B), ("KeyL", 38, 0x4C), ("KeyM", 50, 0x4D),
    ("KeyN", 49, 0x4E), ("KeyO", 24, 0x4F), ("KeyP", 25, 0x50), ("KeyQ", 16, 0x51), ("KeyR", 19, 0x52), ("KeyS", 31, 0x53), ("KeyT", 20, 0x54), ("KeyU", 22, 0x55), ("KeyV", 47, 0x56), ("KeyW", 17, 0x57), ("KeyX", 45, 0x58), ("KeyY", 21, 0x59), ("KeyZ", 44, 0x5A),
    ("Digit1", 2, 0x31), ("Digit2", 3, 0x32), ("Digit3", 4, 0x33), ("Digit4", 5, 0x34), ("Digit5", 6, 0x35), ("Digit6", 7, 0x36), ("Digit7", 8, 0x37), ("Digit8", 9, 0x38), ("Digit9", 10, 0x39), ("Digit0", 11, 0x30),
    ("F1", 59, 0x70), ("F2", 60, 0x71), ("F3", 61, 0x72), ("F4", 62, 0x73), ("F5", 63, 0x74), ("F6", 64, 0x75), ("F7", 65, 0x76), ("F8", 66, 0x77), ("F9", 67, 0x78), ("F10", 68, 0x79), ("F11", 87, 0x7A), ("F12", 88, 0x7B),
    ("F13", 183, 0x7C), ("F14", 184, 0x7D), ("F15", 185, 0x7E), ("F16", 186, 0x7F), ("F17", 187, 0x80), ("F18", 188, 0x81), ("F19", 189, 0x82), ("F20", 190, 0x83), ("F21", 191, 0x84), ("F22", 192, 0x85), ("F23", 193, 0x86), ("F24", 194, 0x87),
    ("Escape", 1, 0x1B), ("Minus", 12, 0xBD), ("Equal", 13, 0xBB), ("Backspace", 14, 0x08), ("Tab", 15, 0x09), ("BracketLeft", 26, 0xDB), ("BracketRight", 27, 0xDD), ("Enter", 28, 0x0D), ("Semicolon", 39, 0xBA), ("Quote", 40, 0xDE), ("Backquote", 41, 0xC0),
    ("Backslash", 43, 0xDC), ("Comma", 51, 0xBC), ("Period", 52, 0xBE), ("Slash", 53, 0xBF), ("Space", 57, 0x20), ("CapsLock", 58, 0x14), ("IntlBackslash", 86, 0xE2), ("ContextMenu", 127, 0x5D),
    ("NumLock", 69, 0x90), ("ScrollLock", 70, 0x91), ("PrintScreen", 99, 0x2C), ("Pause", 119, 0x13), ("Home", 102, 0x24), ("ArrowUp", 103, 0x26), ("PageUp", 104, 0x21), ("ArrowLeft", 105, 0x25), ("ArrowRight", 106, 0x27), ("End", 107, 0x23), ("ArrowDown", 108, 0x28), ("PageDown", 109, 0x22), ("Insert", 110, 0x2D), ("Delete", 111, 0x2E),
    ("Numpad0", 82, 0x60), ("Numpad1", 79, 0x61), ("Numpad2", 80, 0x62), ("Numpad3", 81, 0x63), ("Numpad4", 75, 0x64), ("Numpad5", 76, 0x65), ("Numpad6", 77, 0x66), ("Numpad7", 71, 0x67), ("Numpad8", 72, 0x68), ("Numpad9", 73, 0x69),
    ("NumpadMultiply", 55, 0x6A), ("NumpadSubtract", 74, 0x6D), ("NumpadAdd", 78, 0x6B), ("NumpadDecimal", 83, 0x6E), ("NumpadEnter", 96, 0x0D), ("NumpadDivide", 98, 0x6F),
    ("AudioVolumeMute", 113, 0xAD), ("AudioVolumeDown", 114, 0xAE), ("AudioVolumeUp", 115, 0xAF), ("MediaTrackNext", 163, 0xB0), ("MediaPlayPause", 164, 0xB3), ("MediaTrackPrevious", 165, 0xB1), ("MediaStop", 166, 0xB2),
    ("Mouse3", 0, 0x04), ("Mouse4", 0, 0x05), ("Mouse5", 0, 0x06),
];

/// Whether holding a key can be noticed here, for the settings page.
pub fn works(name: &str) -> bool { cfg!(any(windows, target_os = "linux")) && KEYS.iter().any(|k| k.0 == name && (cfg!(windows) || k.1 > 0 || name == "Mouse3")) }

/// Watches the keys in `want` from a thread of its own (more often while
/// there's a call), telling `tell` whenever which are down changes.
pub fn watch(want: Arc<Mutex<(Vec<String>, bool)>>, tell: impl Fn(HashSet<String>) + Send + 'static) {
    let _ = std::thread::Builder::new().name("keys".into()).spawn(move || {
        let Some(look) = sys::open() else { return };
        let mut was = HashSet::new();
        loop {
            let (keys, call) = want.lock().unwrap().clone();
            let ks: Vec<_> = keys.iter().filter_map(|k| KEYS.iter().find(|x| x.0 == k)).copied().collect();
            let Some(now) = look(&ks) else { return };
            if now != was { was = now.clone(); tell(now); }
            std::thread::sleep(Duration::from_millis(if call { 12 } else if ks.is_empty() { 500 } else { 40 }));
        }
    });
}
type Look = Box<dyn Fn(&[(&'static str, u16, u16)]) -> Option<HashSet<String>>>;

#[cfg(windows)]
mod sys {
    use super::*;
    pub fn open() -> Option<Look> {
        #[link(name = "user32")]
        extern "system" { fn GetAsyncKeyState(k: i32) -> i16; }
        Some(Box::new(|ks| Some(ks.iter().filter(|k| unsafe { GetAsyncKeyState(k.2 as i32) } < 0).map(|k| k.0.into()).collect())))
    }
}
#[cfg(target_os = "linux")]
mod sys {
    use super::*;
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{ConnectionExt, KeyButMask};
    pub fn open() -> Option<Look> {
        let (c, n) = x11rb::connect(None).ok()?;
        let root = c.setup().roots.get(n)?.root;
        Some(Box::new(move |ks| {
            if ks.is_empty() { return Some(HashSet::new()); }
            let map = c.query_keymap().ok()?.reply().ok()?.keys;
            let middle = ks.iter().any(|k| k.0 == "Mouse3") && c.query_pointer(root).ok()?.reply().ok()?.mask.contains(KeyButMask::BUTTON2);
            Some(ks.iter().filter(|k| if k.1 > 0 { let x = k.1 as usize + 8; x < 256 && map[x / 8] >> (x % 8) & 1 == 1 } else { k.0 == "Mouse3" && middle }).map(|k| k.0.into()).collect())
        }))
    }
}
#[cfg(not(any(windows, target_os = "linux")))]
mod sys { pub fn open() -> Option<super::Look> { None } }
