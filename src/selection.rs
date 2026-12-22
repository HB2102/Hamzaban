//! Reading the current selection of any application (via a simulated Ctrl+C) and replacing it
//! (via a simulated Ctrl+V), always leaving the user's clipboard as it was.

use std::time::{Duration, Instant};

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, MsgWaitForMultipleObjects, PeekMessageW, SetForegroundWindow, TranslateMessage, MSG,
    PM_REMOVE, QS_ALLINPUT,
};

use crate::clipboard::{self, Snapshot};
use crate::hotkey::Hotkey;
use crate::input;

pub enum Capture {
    Text(String),
    /// Nothing selected (or the selection isn't text).
    Nothing,
    /// The window belongs to an elevated process; Windows blocks our input to it.
    Elevated,
    /// The clipboard is locked by another application.
    Busy,
}

const COPY_TIMEOUT: Duration = Duration::from_millis(300);
const KEYS_TIMEOUT: Duration = Duration::from_millis(500);

/// Copies the selection of the foreground window `target` and restores the clipboard right away.
pub fn capture(owner: HWND, hk: &Hotkey, target: HWND) -> Capture {
    let Some(snapshot) = Snapshot::take(owner) else {
        return Capture::Busy;
    };
    let before = clipboard::sequence_number();

    input::wait_keys_released(hk, KEYS_TIMEOUT);
    if !input::send_ctrl(b'C') {
        return if input::is_elevated_window(target) { Capture::Elevated } else { Capture::Nothing };
    }

    let start = Instant::now();
    while clipboard::sequence_number() == before {
        if start.elapsed() >= COPY_TIMEOUT {
            return if input::is_elevated_window(target) { Capture::Elevated } else { Capture::Nothing };
        }
        crate::winutil::wait_handling_sent_messages(Duration::from_millis(10));
    }

    // The source app may still be writing; opening the clipboard waits until it is done.
    let text = clipboard::read_text(owner, Duration::from_millis(300));
    if !snapshot.restore(owner, Duration::from_millis(500)) {
        crate::log_error!("clipboard could not be restored after copying the selection");
    }
    match text {
        Some(t) if !t.trim().is_empty() => Capture::Text(t),
        _ => Capture::Nothing,
    }
}

/// Pumps messages for up to `timeout` or until `done()` returns true.
fn pump_until(timeout: Duration, done: impl Fn() -> bool) {
    let start = Instant::now();
    let mut msg = MSG::default();
    loop {
        unsafe {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        if done() {
            return;
        }
        let elapsed = start.elapsed();
        if elapsed >= timeout {
            return;
        }
        let wait = (timeout - elapsed).min(Duration::from_millis(20));
        unsafe {
            MsgWaitForMultipleObjects(None, false, wait.as_millis() as u32, QS_ALLINPUT);
        }
    }
}

/// Focuses `target` and pastes `text` over its selection, then restores the clipboard.
/// The temporary text is excluded from clipboard history.
pub fn replace(owner: HWND, hk: &Hotkey, target: HWND, text: &str) {
    unsafe {
        let _ = SetForegroundWindow(target);
    }
    // Let the focus change settle and any key that triggered Replace (Enter) be released.
    crate::winutil::wait_handling_sent_messages(Duration::from_millis(40));
    input::wait_keys_released(hk, KEYS_TIMEOUT);

    let Some(snapshot) = Snapshot::take(owner) else {
        crate::log_error!("replace: clipboard busy");
        return;
    };
    if !clipboard::offer_text(owner, text) {
        crate::log_error!("replace: could not put text on the clipboard");
        snapshot.restore(owner, Duration::from_millis(500));
        return;
    }
    if input::send_ctrl(b'V') {
        pump_until(Duration::from_millis(1500), clipboard::offered_text_taken);
    }
    if !clipboard::offered_text_taken() {
        crate::log_error!("replace: the target application did not paste (elevated window?)");
    }
    // Opening the clipboard waits until the target app has finished reading it.
    snapshot.restore(owner, Duration::from_millis(1000));
    clipboard::clear_offer();
}
