//! Hotkey string parsing ("Ctrl+Alt+T"), and on Windows registration with `RegisterHotKey`.
//! Keys are stored as Windows virtual-key codes on every platform; Linux maps them to keysyms.

#[cfg(windows)]
use windows::Win32::Foundation::HWND;
#[cfg(windows)]
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT,
    MOD_SHIFT, MOD_WIN,
};

/// The id passed to `RegisterHotKey`; arrives as `wParam` of `WM_HOTKEY`.
#[cfg(windows)]
pub const HOTKEY_ID: i32 = 1;

#[cfg(windows)]
pub const DEFAULT_HOTKEY: &str = "Ctrl+Alt+T";
/// Ctrl+Alt+T opens a terminal on most Linux desktops.
#[cfg(not(windows))]
pub const DEFAULT_HOTKEY: &str = "Ctrl+Alt+E";

/// A parsed hotkey: `MOD_*` flags plus a virtual-key code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hotkey {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
    pub vk: u16,
}

impl Hotkey {
    /// Parses strings like `"Ctrl+Alt+T"`, `"win + shift + f2"`, `"Ctrl+Space"`.
    ///
    /// Modifiers: `Ctrl`/`Control`, `Alt`, `Shift`, `Win`/`Windows`/`Super`.
    /// Exactly one key is required. Unless the key is F1–F24, at least one modifier is required.
    pub fn parse(s: &str) -> Result<Hotkey, String> {
        let mut hk = Hotkey { ctrl: false, alt: false, shift: false, win: false, vk: 0 };
        let mut key: Option<u16> = None;
        // Split on '+' but allow the "+" key itself written as "Plus".
        for part in s.split('+').map(str::trim) {
            if part.is_empty() {
                return Err(format!("invalid hotkey \"{s}\": empty part"));
            }
            let flag = match part.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => Some(&mut hk.ctrl),
                "alt" => Some(&mut hk.alt),
                "shift" => Some(&mut hk.shift),
                "win" | "windows" | "super" => Some(&mut hk.win),
                _ => None,
            };
            match flag {
                Some(f) if *f => return Err(format!("invalid hotkey \"{s}\": repeated modifier")),
                Some(f) => *f = true,
                None => {
                    if key.is_some() {
                        return Err(format!("invalid hotkey \"{s}\": more than one key"));
                    }
                    key = Some(
                        key_code(part)
                            .ok_or_else(|| format!("invalid hotkey \"{s}\": unknown key \"{part}\""))?,
                    );
                }
            }
        }
        hk.vk = key.ok_or_else(|| format!("invalid hotkey \"{s}\": no key"))?;
        let is_function_key = (0x70..=0x87).contains(&hk.vk);
        if !(hk.ctrl || hk.alt || hk.shift || hk.win) && !is_function_key {
            return Err(format!("invalid hotkey \"{s}\": needs at least one modifier"));
        }
        Ok(hk)
    }

    /// Modifier flags for `RegisterHotKey`, always including `MOD_NOREPEAT`.
    #[cfg(windows)]
    pub fn modifiers(&self) -> HOT_KEY_MODIFIERS {
        let mut m = MOD_NOREPEAT;
        if self.ctrl {
            m |= MOD_CONTROL;
        }
        if self.alt {
            m |= MOD_ALT;
        }
        if self.shift {
            m |= MOD_SHIFT;
        }
        if self.win {
            m |= MOD_WIN;
        }
        m
    }

    /// Canonical display form, e.g. `"Ctrl+Alt+T"`.
    pub fn display(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        for (on, name) in [(self.ctrl, "Ctrl"), (self.alt, "Alt"), (self.shift, "Shift"), (self.win, "Win")] {
            if on {
                parts.push(name.to_owned());
            }
        }
        parts.push(key_name(self.vk));
        parts.join("+")
    }
}

/// Named keys accepted in hotkey strings, with their virtual-key codes.
const NAMED_KEYS: &[(&str, u16)] = &[
    ("space", 0x20),
    ("enter", 0x0D),
    ("return", 0x0D),
    ("tab", 0x09),
    ("esc", 0x1B),
    ("escape", 0x1B),
    ("backspace", 0x08),
    ("insert", 0x2D),
    ("ins", 0x2D),
    ("delete", 0x2E),
    ("del", 0x2E),
    ("home", 0x24),
    ("end", 0x23),
    ("pageup", 0x21),
    ("pgup", 0x21),
    ("pagedown", 0x22),
    ("pgdn", 0x22),
    ("left", 0x25),
    ("up", 0x26),
    ("right", 0x27),
    ("down", 0x28),
    ("pause", 0x13),
    ("printscreen", 0x2C),
    ("prtsc", 0x2C),
    ("plus", 0xBB),
    ("minus", 0xBD),
    ("comma", 0xBC),
    ("period", 0xBE),
    (";", 0xBA),
    ("/", 0xBF),
    ("`", 0xC0),
    ("[", 0xDB),
    ("\\", 0xDC),
    ("]", 0xDD),
    ("'", 0xDE),
    ("=", 0xBB),
    ("-", 0xBD),
    (",", 0xBC),
    (".", 0xBE),
];

fn key_code(name: &str) -> Option<u16> {
    let lower = name.to_ascii_lowercase();
    if lower.len() == 1 {
        let c = lower.as_bytes()[0];
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            return Some(c.to_ascii_uppercase() as u16);
        }
    }
    if let Some(n) = lower.strip_prefix('f').and_then(|n| n.parse::<u16>().ok()) {
        if (1..=24).contains(&n) {
            return Some(0x70 + n - 1);
        }
    }
    if let Some(n) = lower.strip_prefix("num").and_then(|n| n.parse::<u16>().ok()) {
        if n <= 9 {
            return Some(0x60 + n);
        }
    }
    NAMED_KEYS.iter().find(|(k, _)| *k == lower).map(|&(_, vk)| vk)
}

fn key_name(vk: u16) -> String {
    match vk {
        0x30..=0x39 | 0x41..=0x5A => (vk as u8 as char).to_string(),
        0x70..=0x87 => format!("F{}", vk - 0x70 + 1),
        0x60..=0x69 => format!("Num{}", vk - 0x60),
        _ => NAMED_KEYS
            .iter()
            .find(|&&(_, code)| code == vk)
            .map(|(name, _)| {
                let mut c = name.chars();
                c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
            })
            .unwrap_or_else(|| format!("0x{vk:02X}")),
    }
}

/// Registers `hk` for `hwnd`. Fails if another application already owns the combination.
#[cfg(windows)]
pub fn register(hwnd: HWND, hk: &Hotkey) -> windows::core::Result<()> {
    unsafe { RegisterHotKey(Some(hwnd), HOTKEY_ID, hk.modifiers(), hk.vk as u32) }
}

#[cfg(windows)]
pub fn unregister(hwnd: HWND) {
    unsafe {
        let _ = UnregisterHotKey(Some(hwnd), HOTKEY_ID);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_default() {
        let hk = Hotkey::parse("Ctrl+Alt+T").unwrap();
        assert!(hk.ctrl && hk.alt && !hk.shift && !hk.win);
        assert_eq!(hk.vk, b'T' as u16);
        assert_eq!(hk.display(), "Ctrl+Alt+T");
    }

    #[test]
    fn parses_case_spacing_and_order() {
        let hk = Hotkey::parse(" shift + WIN + f2 ").unwrap();
        assert!(hk.shift && hk.win);
        assert_eq!(hk.vk, 0x71);
        assert_eq!(hk.display(), "Shift+Win+F2");
        assert_eq!(Hotkey::parse("Control+Space").unwrap().vk, 0x20);
        assert_eq!(Hotkey::parse("Alt+9").unwrap().vk, b'9' as u16);
        assert_eq!(Hotkey::parse("Ctrl+PageDown").unwrap().display(), "Ctrl+Pagedown");
        assert_eq!(Hotkey::parse("Ctrl+Num5").unwrap().vk, 0x65);
    }

    #[test]
    fn function_key_alone_is_allowed() {
        assert_eq!(Hotkey::parse("F24").unwrap().vk, 0x87);
    }

    #[test]
    fn rejects_invalid() {
        for bad in ["", "Ctrl+", "Ctrl+Alt", "T", "Ctrl+Ctrl+T", "Ctrl+T+Y", "Ctrl+Foo", "Ctrl+F25", "Ctrl++T"] {
            assert!(Hotkey::parse(bad).is_err(), "{bad:?} should be rejected");
        }
    }

    #[test]
    #[cfg(windows)]
    fn modifiers_include_norepeat() {
        let m = Hotkey::parse("Ctrl+Shift+X").unwrap().modifiers();
        assert_eq!(m, MOD_NOREPEAT | MOD_CONTROL | MOD_SHIFT);
    }
}
