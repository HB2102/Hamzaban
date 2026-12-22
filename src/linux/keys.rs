//! Keys on X11: the global hotkey grab, and XTest key presses for Replace (Ctrl+V).
//!
//! Hotkeys are stored as Windows virtual-key codes (see `hotkey`); here they become keysyms.

use std::time::Duration;

use x11rb::connection::Connection;
use x11rb::protocol::xproto::*;
use x11rb::protocol::xtest::ConnectionExt as _;

use super::x11::{Keymap, X};
use crate::hotkey::Hotkey;

pub const XK_CONTROL_L: u32 = 0xFFE3;
pub const XK_ESCAPE: u32 = 0xFF1B;
pub const XK_RETURN: u32 = 0xFF0D;
pub const XK_KP_ENTER: u32 = 0xFF8D;
pub const XK_UP: u32 = 0xFF52;
pub const XK_DOWN: u32 = 0xFF54;
pub const XK_PAGE_UP: u32 = 0xFF55;
pub const XK_PAGE_DOWN: u32 = 0xFF56;
pub const XK_HOME: u32 = 0xFF50;
pub const XK_END: u32 = 0xFF57;
pub const XK_C: u32 = 0x0063;
pub const XK_V: u32 = 0x0076;

/// The X keysym for a Windows virtual-key code.
pub fn keysym(vk: u16) -> Option<u32> {
    Some(match vk {
        0x30..=0x39 => vk as u32,             // 0-9
        0x41..=0x5A => vk as u32 + 0x20,      // a-z (lowercase keysyms)
        0x70..=0x87 => 0xFFBE + (vk as u32 - 0x70), // F1-F24
        0x60..=0x69 => 0xFFB0 + (vk as u32 - 0x60), // keypad 0-9
        0x20 => 0x0020,
        0x0D => XK_RETURN,
        0x09 => 0xFF09,
        0x1B => XK_ESCAPE,
        0x08 => 0xFF08,
        0x2D => 0xFF63,
        0x2E => 0xFFFF,
        0x24 => XK_HOME,
        0x23 => XK_END,
        0x21 => XK_PAGE_UP,
        0x22 => XK_PAGE_DOWN,
        0x25 => 0xFF51,
        0x26 => XK_UP,
        0x27 => 0xFF53,
        0x28 => XK_DOWN,
        0x13 => 0xFF13,
        0x2C => 0xFF61,
        0xBB => 0x003D, // = (plus is Shift+=)
        0xBD => 0x002D,
        0xBC => 0x002C,
        0xBE => 0x002E,
        0xBA => 0x003B,
        0xBF => 0x002F,
        0xC0 => 0x0060,
        0xDB => 0x005B,
        0xDC => 0x005C,
        0xDD => 0x005D,
        0xDE => 0x0027,
        _ => return None,
    })
}

/// The X modifier mask of a hotkey (Win = Super = Mod4).
pub fn modifier_mask(hk: &Hotkey) -> ModMask {
    let mut m = ModMask::from(0u16);
    if hk.ctrl {
        m |= ModMask::CONTROL;
    }
    if hk.shift {
        m |= ModMask::SHIFT;
    }
    if hk.alt {
        m |= ModMask::M1;
    }
    if hk.win {
        m |= ModMask::M4;
    }
    m
}

/// Caps Lock and Num Lock (Mod2) must not stop the hotkey, so each combination is grabbed.
const LOCK_VARIANTS: [u16; 4] = [0, 0x02 /* Lock */, 0x10 /* Mod2 */, 0x12];

/// Modifiers that matter for matching a key event to the hotkey.
pub const RELEVANT_MODS: u16 = 0x01 | 0x04 | 0x08 | 0x40; // Shift, Control, Mod1, Mod4

pub struct Grab {
    pub keycode: u8,
    pub mods: u16,
}

/// Grabs `hk` on the root window. Fails if another client holds it.
pub fn grab(x: &X, keymap: &Keymap, hk: &Hotkey) -> Result<Grab, String> {
    let sym = keysym(hk.vk).ok_or_else(|| format!("{} can't be used as a hotkey on Linux", hk.display()))?;
    let keycode = keymap.keycode(sym).ok_or_else(|| format!("no key on this keyboard for {}", hk.display()))?;
    let mods = u16::from(modifier_mask(hk));
    for extra in LOCK_VARIANTS {
        let cookie = x
            .conn
            .grab_key(false, x.root, ModMask::from(mods | extra), keycode, GrabMode::ASYNC, GrabMode::ASYNC)
            .map_err(|e| e.to_string())?;
        if let Err(e) = cookie.check() {
            ungrab(x, &Grab { keycode, mods });
            return Err(match e {
                x11rb::errors::ReplyError::X11Error(err) if err.error_kind == x11rb::protocol::ErrorKind::Access => {
                    format!("{} is already used by another program", hk.display())
                }
                e => e.to_string(),
            });
        }
    }
    Ok(Grab { keycode, mods })
}

pub fn ungrab(x: &X, g: &Grab) {
    for extra in LOCK_VARIANTS {
        let _ = x.conn.ungrab_key(g.keycode, x.root, ModMask::from(g.mods | extra));
    }
    let _ = x.conn.flush();
}

/// Presses and releases a key, with modifiers held, through XTest.
pub fn tap(x: &X, keymap: &Keymap, modifiers: &[u32], key: u32) -> bool {
    let Some(code) = keymap.keycode(key) else { return false };
    let mods: Vec<u8> = modifiers.iter().filter_map(|&m| keymap.keycode(m)).collect();
    let send = |kind: u8, code: u8| x.conn.xtest_fake_input(kind, code, x11rb::CURRENT_TIME, x.root, 0, 0, 0).is_ok();
    let mut ok = true;
    for &m in &mods {
        ok &= send(KEY_PRESS_EVENT, m);
    }
    ok &= send(KEY_PRESS_EVENT, code);
    ok &= send(KEY_RELEASE_EVENT, code);
    for &m in mods.iter().rev() {
        ok &= send(KEY_RELEASE_EVENT, m);
    }
    let _ = x.conn.flush();
    ok
}

/// Waits until the user lets go of the hotkey's modifiers (up to `limit`), so a simulated Ctrl+V
/// isn't seen as Ctrl+Alt+V.
pub fn wait_modifiers_released(x: &X, limit: Duration) {
    let start = std::time::Instant::now();
    while start.elapsed() < limit {
        let Ok(Ok(p)) = x.conn.query_pointer(x.root).map(|c| c.reply()) else { return };
        if u16::from(p.mask) & RELEVANT_MODS == 0 {
            return;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
}

/// The hotkey in GNOME's accelerator syntax, e.g. `<Control><Alt>e`.
pub fn gnome_accelerator(hk: &Hotkey) -> Option<String> {
    let mut s = String::new();
    if hk.ctrl {
        s.push_str("<Control>");
    }
    if hk.alt {
        s.push_str("<Alt>");
    }
    if hk.shift {
        s.push_str("<Shift>");
    }
    if hk.win {
        s.push_str("<Super>");
    }
    s.push_str(&keysym_name(keysym(hk.vk)?)?);
    Some(s)
}

/// The hotkey in the XDG portal's shortcut syntax, e.g. `CTRL+ALT+e`.
pub fn portal_trigger(hk: &Hotkey) -> Option<String> {
    let mut parts = Vec::new();
    if hk.ctrl {
        parts.push("CTRL".to_owned());
    }
    if hk.alt {
        parts.push("ALT".to_owned());
    }
    if hk.shift {
        parts.push("SHIFT".to_owned());
    }
    if hk.win {
        parts.push("LOGO".to_owned());
    }
    parts.push(keysym_name(keysym(hk.vk)?)?);
    Some(parts.join("+"))
}

/// The keysym's name as GTK and the portal spell it.
fn keysym_name(sym: u32) -> Option<String> {
    Some(match sym {
        0x30..=0x39 | 0x61..=0x7A => char::from_u32(sym)?.to_string(),
        0xFFBE..=0xFFD5 => format!("F{}", sym - 0xFFBE + 1),
        0xFFB0..=0xFFB9 => format!("KP_{}", sym - 0xFFB0),
        0x0020 => "space".into(),
        XK_RETURN => "Return".into(),
        0xFF09 => "Tab".into(),
        XK_ESCAPE => "Escape".into(),
        0xFF08 => "BackSpace".into(),
        0xFF63 => "Insert".into(),
        0xFFFF => "Delete".into(),
        XK_HOME => "Home".into(),
        XK_END => "End".into(),
        XK_PAGE_UP => "Page_Up".into(),
        XK_PAGE_DOWN => "Page_Down".into(),
        0xFF51 => "Left".into(),
        XK_UP => "Up".into(),
        0xFF53 => "Right".into(),
        XK_DOWN => "Down".into(),
        0xFF13 => "Pause".into(),
        0xFF61 => "Print".into(),
        0x003D => "equal".into(),
        0x002D => "minus".into(),
        0x002C => "comma".into(),
        0x002E => "period".into(),
        0x003B => "semicolon".into(),
        0x002F => "slash".into(),
        0x0060 => "grave".into(),
        0x005B => "bracketleft".into(),
        0x005C => "backslash".into(),
        0x005D => "bracketright".into(),
        0x0027 => "apostrophe".into(),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accelerators() {
        let hk = Hotkey::parse("Ctrl+Alt+E").unwrap();
        assert_eq!(keysym(hk.vk), Some(0x65));
        assert_eq!(gnome_accelerator(&hk).as_deref(), Some("<Control><Alt>e"));
        assert_eq!(portal_trigger(&hk).as_deref(), Some("CTRL+ALT+e"));
        let hk = Hotkey::parse("Win+Shift+F2").unwrap();
        assert_eq!(gnome_accelerator(&hk).as_deref(), Some("<Shift><Super>F2"));
        assert_eq!(u16::from(modifier_mask(&hk)), 0x01 | 0x40);
    }
}
