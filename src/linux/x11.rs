//! The X11 connection and the small helpers everything else uses.
//!
//! In a Wayland session the same code runs against XWayland, which GNOME, KDE and most other
//! compositors provide for X11 apps.

use std::collections::VecDeque;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use x11rb::connection::{Connection, RequestConnection};
use x11rb::protocol::xproto::*;
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;
use x11rb::{COPY_DEPTH_FROM_PARENT, CURRENT_TIME, NONE};

pub type Error = Box<dyn std::error::Error + Send + Sync>;

x11rb::atom_manager! {
    pub Atoms: AtomsCookie {
        UTF8_STRING,
        TEXT,
        TARGETS,
        MULTIPLE,
        TIMESTAMP,
        INCR,
        CLIPBOARD,
        HAMZABAN_SELECTION,
        HAMZABAN_INSTANCE,
        HAMZABAN_WAKE,
        WM_PROTOCOLS,
        WM_DELETE_WINDOW,
        _MOTIF_WM_HINTS,
        _NET_ACTIVE_WINDOW,
        _NET_WM_NAME,
        _NET_WM_PID,
        _NET_WM_USER_TIME,
        _NET_WM_STATE,
        _NET_WM_STATE_ABOVE,
        _NET_WM_STATE_FULLSCREEN,
        _NET_WM_STATE_SKIP_PAGER,
        _NET_WM_STATE_SKIP_TASKBAR,
        _NET_WM_WINDOW_TYPE,
        _NET_WM_WINDOW_TYPE_DIALOG,
        _NET_WM_WINDOW_TYPE_TOOLTIP,
        _NET_WM_WINDOW_OPACITY,
        _NET_WORKAREA,
        TEXT_PLAIN_UTF8: b"text/plain;charset=utf-8",
        TEXT_PLAIN: b"text/plain",
    }
}

/// A 32-bit visual for windows with transparent (rounded) corners.
#[derive(Clone, Copy)]
pub struct ArgbVisual {
    pub visual: Visualid,
    pub colormap: Colormap,
}

pub struct X {
    pub conn: RustConnection,
    pub root: Window,
    /// Hidden window: owns the instance selection and the clipboard, receives wakeups.
    pub window: Window,
    pub atoms: Atoms,
    pub root_depth: u8,
    pub root_visual: Visualid,
    pub argb: Option<ArgbVisual>,
    /// Events read while waiting for a specific one; handed out before new ones.
    pending: std::cell::RefCell<VecDeque<Event>>,
    max_request_bytes: usize,
}

impl X {
    pub fn connect() -> Result<X, Error> {
        let (conn, screen_num) = x11rb::connect(None).map_err(|e| {
            format!("cannot connect to the X server ({e}). Hamzaban needs X11, or XWayland in a Wayland session.")
        })?;
        let screen = conn.setup().roots[screen_num].clone();
        let atoms = Atoms::new(&conn)?.reply()?;
        let window = conn.generate_id()?;
        conn.create_window(
            COPY_DEPTH_FROM_PARENT,
            window,
            screen.root,
            -10,
            -10,
            1,
            1,
            0,
            WindowClass::INPUT_ONLY,
            x11rb::COPY_FROM_PARENT,
            &CreateWindowAux::new().event_mask(EventMask::PROPERTY_CHANGE),
        )?;
        conn.change_property8(PropMode::REPLACE, window, AtomEnum::WM_NAME, AtomEnum::STRING, crate::APP_NAME.as_bytes())?;
        let argb = find_argb_visual(&conn, &screen);
        let max_request_bytes = conn.maximum_request_bytes();
        Ok(X {
            root: screen.root,
            root_depth: screen.root_depth,
            root_visual: screen.root_visual,
            window,
            atoms,
            argb,
            conn,
            pending: Default::default(),
            max_request_bytes,
        })
    }

    /// The largest request the server takes, in bytes.
    pub fn max_request_bytes(&self) -> usize {
        self.max_request_bytes
    }

    /// Claims the instance selection. `false`: another Hamzaban runs on this display.
    pub fn acquire_single_instance(&self) -> Result<bool, Error> {
        if self.running_instance() != NONE {
            return Ok(false);
        }
        self.conn.set_selection_owner(self.window, self.atoms.HAMZABAN_INSTANCE, CURRENT_TIME)?;
        Ok(self.conn.get_selection_owner(self.atoms.HAMZABAN_INSTANCE)?.reply()?.owner == self.window)
    }

    /// The hidden window of the running Hamzaban, or `NONE`.
    pub fn running_instance(&self) -> Window {
        self.conn
            .get_selection_owner(self.atoms.HAMZABAN_INSTANCE)
            .ok()
            .and_then(|c| c.reply().ok())
            .map_or(NONE, |r| r.owner)
    }

    /// The next event, waiting for one if necessary.
    pub fn next_event(&self) -> Result<Event, Error> {
        if let Some(e) = self.pending.borrow_mut().pop_front() {
            return Ok(e);
        }
        Ok(self.conn.wait_for_event()?)
    }

    /// Waits up to `timeout` for an event that `want` accepts. Other events are kept for
    /// [`X::next_event`]. Only used during an active operation (a few hundred ms at most).
    pub fn wait_for(&self, timeout: Duration, mut want: impl FnMut(&Event) -> bool) -> Option<Event> {
        let start = Instant::now();
        {
            let mut pending = self.pending.borrow_mut();
            if let Some(i) = pending.iter().position(&mut want) {
                return pending.remove(i);
            }
        }
        loop {
            let _ = self.conn.flush();
            match self.conn.poll_for_event() {
                Ok(Some(e)) if want(&e) => return Some(e),
                Ok(Some(e)) => self.pending.borrow_mut().push_back(e),
                Ok(None) => {
                    if start.elapsed() >= timeout {
                        return None;
                    }
                    std::thread::sleep(Duration::from_millis(2));
                }
                Err(_) => return None,
            }
        }
    }

    /// The X server's current time, needed by selection and focus requests.
    pub fn server_time(&self) -> Timestamp {
        let w = self.window;
        let _ = self.conn.change_property8(PropMode::APPEND, w, self.atoms.HAMZABAN_WAKE, AtomEnum::STRING, &[]);
        let atom = self.atoms.HAMZABAN_WAKE;
        match self.wait_for(Duration::from_millis(200), |e| matches!(e, Event::PropertyNotify(p) if p.window == w && p.atom == atom)) {
            Some(Event::PropertyNotify(p)) => p.time,
            _ => CURRENT_TIME,
        }
    }

    pub fn get_property_bytes(&self, window: Window, property: Atom, kind: impl Into<Atom>) -> Option<Vec<u8>> {
        let r = self.conn.get_property(false, window, property, kind, 0, 1 << 20).ok()?.reply().ok()?;
        (r.type_ != NONE).then_some(r.value)
    }

    pub fn get_property_u32(&self, window: Window, property: Atom, kind: impl Into<Atom>) -> Vec<u32> {
        self.conn
            .get_property(false, window, property, kind, 0, 1024)
            .ok()
            .and_then(|c| c.reply().ok())
            .and_then(|r| r.value32().map(|v| v.collect()))
            .unwrap_or_default()
    }

    /// `Xft.dpi` from the resource database, the desktop's font scaling on X11 (96 = 100%).
    pub fn dpi(&self) -> f32 {
        let resources = self.get_property_bytes(self.root, AtomEnum::RESOURCE_MANAGER.into(), AtomEnum::STRING);
        let from_xft = resources.and_then(|r| {
            String::from_utf8_lossy(&r)
                .lines()
                .find_map(|l| l.strip_prefix("Xft.dpi:").and_then(|v| v.trim().parse::<f32>().ok()))
        });
        from_xft.filter(|d| (48.0..=480.0).contains(d)).unwrap_or(96.0)
    }

    /// Where the pointer is, in root coordinates.
    pub fn pointer(&self) -> Option<(i32, i32)> {
        let p = self.conn.query_pointer(self.root).ok()?.reply().ok()?;
        Some((i32::from(p.root_x), i32::from(p.root_y)))
    }

    /// Where the pointer is under Wayland. X11 programs there only learn the pointer position
    /// while it is over one of their windows, so a fully transparent window covers the screen for
    /// a moment: the compositor then reports the pointer entering it. `None` if no answer came
    /// (or without a compositor, where the window would not be transparent).
    pub fn probe_pointer(&self, timeout: Duration) -> Option<(i32, i32)> {
        let argb = self.argb?;
        let screen = self.conn.setup().roots.iter().find(|s| s.root == self.root)?;
        let (w, h) = (screen.width_in_pixels, screen.height_in_pixels);
        let window = self.conn.generate_id().ok()?;
        let aux = CreateWindowAux::new()
            .override_redirect(1)
            .background_pixel(0)
            .border_pixel(0)
            .colormap(argb.colormap)
            .event_mask(EventMask::ENTER_WINDOW | EventMask::POINTER_MOTION);
        self.conn.create_window(32, window, self.root, 0, 0, w, h, 0, WindowClass::INPUT_OUTPUT, argb.visual, &aux).ok()?;
        let _ = self.conn.map_window(window);
        let found = self.wait_for(timeout, |e| match e {
            Event::EnterNotify(n) => n.event == window,
            Event::MotionNotify(n) => n.event == window,
            _ => false,
        });
        let _ = self.conn.destroy_window(window);
        let _ = self.conn.flush();
        match found? {
            Event::EnterNotify(n) => Some((i32::from(n.root_x), i32::from(n.root_y))),
            Event::MotionNotify(n) => Some((i32::from(n.root_x), i32::from(n.root_y))),
            _ => None,
        }
    }
}

/// Wakes the main loop from another thread: the message goes through the channel, the
/// ClientMessage only interrupts `wait_for_event`.
#[derive(Clone)]
pub struct Waker {
    conn: std::sync::Arc<RustConnection>,
    window: Window,
    atom: Atom,
}

impl Waker {
    pub fn new(x: &X) -> Result<Waker, Error> {
        let (conn, _) = x11rb::connect(None)?;
        Ok(Waker { conn: std::sync::Arc::new(conn), window: x.window, atom: x.atoms.HAMZABAN_WAKE })
    }

    pub fn send<T>(&self, channel: &Sender<T>, message: T) {
        if channel.send(message).is_ok() {
            post(&self.conn, self.window, self.atom, 0);
        }
    }
}

/// Sends a ClientMessage with one number to `window`.
pub fn post(conn: &RustConnection, window: Window, atom: Atom, value: u32) {
    let event = ClientMessageEvent::new(32, window, atom, [value, 0, 0, 0, 0]);
    let _ = conn.send_event(false, window, EventMask::NO_EVENT, event);
    let _ = conn.flush();
}

fn find_argb_visual(conn: &RustConnection, screen: &Screen) -> Option<ArgbVisual> {
    // Without a compositor, transparent pixels would be black: use the normal visual then.
    let cm = conn.intern_atom(false, b"_NET_WM_CM_S0").ok()?.reply().ok()?.atom;
    if conn.get_selection_owner(cm).ok()?.reply().ok()?.owner == NONE {
        return None;
    }
    let visual = screen
        .allowed_depths
        .iter()
        .filter(|d| d.depth == 32)
        .flat_map(|d| d.visuals.iter())
        .find(|v| v.class == VisualClass::TRUE_COLOR && v.red_mask == 0xFF0000)?
        .visual_id;
    let colormap = conn.generate_id().ok()?;
    conn.create_colormap(ColormapAlloc::NONE, colormap, screen.root, visual).ok()?;
    Some(ArgbVisual { visual, colormap })
}

/// The keyboard mapping, to translate between key codes and keysyms.
pub struct Keymap {
    min: u8,
    per: usize,
    syms: Vec<u32>,
}

impl Keymap {
    pub fn load(x: &X) -> Result<Keymap, Error> {
        let setup = x.conn.setup();
        let (min, max) = (setup.min_keycode, setup.max_keycode);
        let r = x.conn.get_keyboard_mapping(min, max - min + 1)?.reply()?;
        Ok(Keymap { min, per: r.keysyms_per_keycode as usize, syms: r.keysyms })
    }

    /// A key code that produces `keysym` in any layout group, else the key at that letter's
    /// place on a US keyboard (with only a Persian layout, no key produces "e").
    pub fn keycode(&self, keysym: u32) -> Option<u8> {
        if self.per > 0 {
            if let Some(i) = self.syms.chunks(self.per).position(|c| c.contains(&keysym)) {
                return Some(self.min + i as u8);
            }
        }
        us_keycode(keysym)
    }

    /// The keysym of `keycode` for matching shortcuts: a Latin one if any layout group has it
    /// (or by its place on a US keyboard), else the first.
    pub fn keysym(&self, keycode: u8) -> u32 {
        let i = keycode.wrapping_sub(self.min) as usize * self.per;
        let row = self.syms.get(i..i + self.per).unwrap_or(&[]);
        let first = row.first().copied().unwrap_or(0);
        if first < 0x100 || (0xFF00..=0xFFFF).contains(&first) {
            return first;
        }
        row.iter()
            .copied()
            .find(|&s| (0x20..0x7F).contains(&s))
            .map(|s| if (0x41..=0x5A).contains(&s) { s + 0x20 } else { s })
            .or_else(|| US_KEYS.iter().find(|(_, code)| *code == keycode).map(|(sym, _)| *sym))
            .unwrap_or(first)
    }
}

/// X key codes (evdev + 8) of the keys that differ between layouts, by their US keysym.
const US_KEYS: &[(u32, u8)] = &[
    (0x31, 10), (0x32, 11), (0x33, 12), (0x34, 13), (0x35, 14), (0x36, 15), (0x37, 16), (0x38, 17), (0x39, 18), (0x30, 19),
    (0x2D, 20), (0x3D, 21),
    (0x71, 24), (0x77, 25), (0x65, 26), (0x72, 27), (0x74, 28), (0x79, 29), (0x75, 30), (0x69, 31), (0x6F, 32), (0x70, 33),
    (0x5B, 34), (0x5D, 35),
    (0x61, 38), (0x73, 39), (0x64, 40), (0x66, 41), (0x67, 42), (0x68, 43), (0x6A, 44), (0x6B, 45), (0x6C, 46),
    (0x3B, 47), (0x27, 48), (0x60, 49), (0x5C, 51),
    (0x7A, 52), (0x78, 53), (0x63, 54), (0x76, 55), (0x62, 56), (0x6E, 57), (0x6D, 58),
    (0x2C, 59), (0x2E, 60), (0x2F, 61),
];

fn us_keycode(keysym: u32) -> Option<u8> {
    US_KEYS.iter().find(|(sym, _)| *sym == keysym).map(|(_, code)| *code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn persian_only_layout_falls_back_to_us_places() {
        // Key code 26 (E) gives only Arabic-script letters, like a Persian layout.
        let mut syms = vec![0u32; 2 * 30];
        syms[2 * (26 - 8)] = 0x5CB;
        syms[2 * (26 - 8) + 1] = 0x5ED;
        syms[2 * (9 - 8)] = 0xFF1B;
        let km = Keymap { min: 8, per: 2, syms };
        assert_eq!(km.keycode(0x65), Some(26));
        assert_eq!(km.keysym(26), 0x65);
        assert_eq!(km.keysym(9), 0xFF1B);
        assert_eq!(km.keycode(0x76), Some(55));
    }
}
