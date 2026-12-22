//! Selections: reading the selected text (PRIMARY), and owning CLIPBOARD for Copy and Replace.
//!
//! On X11 every program that selects text owns PRIMARY, so the selection is read directly: no
//! simulated Ctrl+C and the clipboard is left alone. GNOME and KDE pass Wayland selections on to
//! XWayland, so this also works for Wayland apps there; elsewhere `wl-paste` is tried first.

use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use x11rb::connection::Connection;
use x11rb::protocol::xproto::*;
use x11rb::protocol::Event;
use x11rb::wrapper::ConnectionExt as _;
use x11rb::NONE;

use super::x11::X;

/// How long a program gets to answer a selection request.
const ANSWER_TIMEOUT: Duration = Duration::from_millis(500);
/// Selections larger than this are not read (the popup shows `max_chars` anyway).
const MAX_SELECTION: usize = 4 << 20;

/// The text of `selection` (PRIMARY or CLIPBOARD), if a program owns it and sends text.
pub fn read(x: &X, selection: Atom) -> Option<String> {
    let owner = x.conn.get_selection_owner(selection).ok()?.reply().ok()?.owner;
    if owner == NONE {
        return None;
    }
    let time = x.server_time();
    for target in [x.atoms.UTF8_STRING, x.atoms.TEXT_PLAIN_UTF8, u32::from(AtomEnum::STRING)] {
        if let Some(bytes) = convert(x, selection, target, time) {
            let text = if target == u32::from(AtomEnum::STRING) {
                bytes.iter().map(|&b| b as char).collect() // Latin-1
            } else {
                String::from_utf8_lossy(&bytes).into_owned()
            };
            return Some(text);
        }
    }
    None
}

fn convert(x: &X, selection: Atom, target: Atom, time: Timestamp) -> Option<Vec<u8>> {
    let (window, property) = (x.window, x.atoms.HAMZABAN_SELECTION);
    let _ = x.conn.delete_property(window, property);
    x.conn.convert_selection(window, selection, target, property, time).ok()?;
    let notify = x.wait_for(ANSWER_TIMEOUT, |e| {
        matches!(e, Event::SelectionNotify(n) if n.requestor == window && n.selection == selection)
    })?;
    let Event::SelectionNotify(n) = notify else { return None };
    if n.property == NONE {
        return None;
    }
    let reply = x.conn.get_property(true, window, property, AtomEnum::ANY, 0, (MAX_SELECTION / 4) as u32).ok()?.reply().ok()?;
    if reply.type_ != x.atoms.INCR {
        return Some(reply.value);
    }
    // Incremental transfer: the owner sends chunks, each one when we delete the last.
    let mut data = Vec::new();
    let start = Instant::now();
    loop {
        if start.elapsed() > Duration::from_secs(3) || data.len() > MAX_SELECTION {
            return None;
        }
        x.wait_for(ANSWER_TIMEOUT, |e| {
            matches!(e, Event::PropertyNotify(p) if p.window == window && p.atom == property && p.state == Property::NEW_VALUE)
        })?;
        let chunk = x.conn.get_property(true, window, property, AtomEnum::ANY, 0, (MAX_SELECTION / 4) as u32).ok()?.reply().ok()?;
        if chunk.value.is_empty() {
            return Some(data);
        }
        data.extend_from_slice(&chunk.value);
    }
}

/// PRIMARY from Wayland apps through `wl-paste`, if it is installed.
pub fn read_wayland_primary() -> Option<String> {
    let mut child = Command::new("wl-paste")
        .args(["--primary", "--no-newline", "--type", "text"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let mut out = Vec::new();
                child.stdout.take()?.take(MAX_SELECTION as u64).read_to_end(&mut out).ok()?;
                return (status.success() && !out.is_empty()).then(|| String::from_utf8_lossy(&out).into_owned());
            }
            Ok(None) if start.elapsed() < ANSWER_TIMEOUT => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

/// Text we offer on CLIPBOARD.
pub struct Owned {
    text: String,
    since: Timestamp,
}

/// Makes us the CLIPBOARD owner with `text`. `None` if the X server refused.
pub fn own_clipboard(x: &X, text: String) -> Option<Owned> {
    let since = x.server_time();
    x.conn.set_selection_owner(x.window, x.atoms.CLIPBOARD, since).ok()?;
    let owner = x.conn.get_selection_owner(x.atoms.CLIPBOARD).ok()?.reply().ok()?.owner;
    let _ = x.conn.flush();
    (owner == x.window).then_some(Owned { text, since })
}

/// Answers another program's request for our clipboard.
pub fn answer(x: &X, owned: Option<&Owned>, req: &SelectionRequestEvent) {
    let a = &x.atoms;
    // Old clients pass no property: the target name is used then (ICCCM 2.2).
    let property = if req.property == NONE { req.target } else { req.property };
    let mut reply_property = NONE;
    if let Some(owned) = owned.filter(|_| req.selection == a.CLIPBOARD) {
        let ok = if req.target == a.TARGETS {
            let targets = [a.TARGETS, a.TIMESTAMP, a.UTF8_STRING, a.TEXT_PLAIN_UTF8, a.TEXT_PLAIN, a.TEXT, AtomEnum::STRING.into()];
            x.conn.change_property32(PropMode::REPLACE, req.requestor, property, AtomEnum::ATOM, &targets).is_ok()
        } else if req.target == a.TIMESTAMP {
            x.conn.change_property32(PropMode::REPLACE, req.requestor, property, AtomEnum::INTEGER, &[owned.since]).is_ok()
        } else if [a.UTF8_STRING, a.TEXT_PLAIN_UTF8, a.TEXT_PLAIN, a.TEXT].contains(&req.target) {
            fits(x, owned.text.len())
                && x.conn.change_property8(PropMode::REPLACE, req.requestor, property, a.UTF8_STRING, owned.text.as_bytes()).is_ok()
        } else if req.target == u32::from(AtomEnum::STRING) {
            let latin1: Vec<u8> = owned.text.chars().map(|c| if (c as u32) < 256 { c as u8 } else { b'?' }).collect();
            fits(x, latin1.len())
                && x.conn.change_property8(PropMode::REPLACE, req.requestor, property, AtomEnum::STRING, &latin1).is_ok()
        } else {
            false
        };
        if ok {
            reply_property = property;
        }
    }
    let notify = SelectionNotifyEvent {
        response_type: SELECTION_NOTIFY_EVENT,
        sequence: 0,
        time: req.time,
        requestor: req.requestor,
        selection: req.selection,
        target: req.target,
        property: reply_property,
    };
    let _ = x.conn.send_event(false, req.requestor, EventMask::NO_EVENT, notify);
    let _ = x.conn.flush();
}

/// Translations are short; larger text would need an incremental transfer, which isn't done.
fn fits(x: &X, len: usize) -> bool {
    len + 64 < x.max_request_bytes()
}
