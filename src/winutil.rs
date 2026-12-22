//! Small Win32 helpers shared by several modules.

use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Registry::{RegGetValueW, HKEY, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
use windows::Win32::System::Threading::{
    AttachThreadInput, GetCurrentProcess, GetCurrentThreadId, SetProcessWorkingSetSize,
};
use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, GetForegroundWindow, GetWindowThreadProcessId, MsgWaitForMultipleObjects, PeekMessageW,
    SetForegroundWindow, MSG, PM_NOREMOVE, PM_QS_SENDMESSAGE, QS_SENDMESSAGE, SW_SHOWNORMAL,
};

/// Waits up to `d` like `thread::sleep`, but keeps handling messages that other threads and
/// processes *send* to this thread's windows (posted messages stay queued, so nothing re-enters).
///
/// This matters for the clipboard: once our window owns it (after restoring the user's clipboard),
/// another app's `EmptyClipboard` sends `WM_DESTROYCLIPBOARD` to us and waits for the answer. A
/// plain sleep here would stall that app's Ctrl+C until our wait times out.
pub fn wait_handling_sent_messages(d: std::time::Duration) {
    let start = std::time::Instant::now();
    let mut msg = MSG::default();
    loop {
        // Peeking with PM_QS_SENDMESSAGE dispatches pending sent messages and returns nothing.
        unsafe {
            let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE | PM_QS_SENDMESSAGE);
        }
        let elapsed = start.elapsed();
        if elapsed >= d {
            return;
        }
        let left = (d - elapsed).as_millis().max(1) as u32;
        unsafe {
            MsgWaitForMultipleObjects(None, false, left, QS_SENDMESSAGE);
        }
    }
}

/// Reads a `REG_DWORD` value.
pub fn reg_dword(root: HKEY, subkey: &str, value: &str) -> Option<u32> {
    let mut data = 0u32;
    let mut size = std::mem::size_of::<u32>() as u32;
    let status = unsafe {
        RegGetValueW(
            root,
            &HSTRING::from(subkey),
            &HSTRING::from(value),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut data as *mut u32 as *mut _),
            Some(&mut size),
        )
    };
    status.is_ok().then_some(data)
}

const PERSONALIZE: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";

/// Whether apps should use the dark theme (Settings → Personalization → Colors → app mode).
pub fn apps_use_dark_theme() -> bool {
    reg_dword(HKEY_CURRENT_USER, PERSONALIZE, "AppsUseLightTheme") == Some(0)
}

/// Whether the taskbar/system uses the dark theme (decides the tray icon color).
pub fn system_uses_dark_theme() -> bool {
    reg_dword(HKEY_CURRENT_USER, PERSONALIZE, "SystemUsesLightTheme") != Some(1)
}

/// Brings `hwnd` to the foreground, working around the foreground lock if needed.
pub fn force_foreground(hwnd: HWND) {
    unsafe {
        if SetForegroundWindow(hwnd).as_bool() && GetForegroundWindow() == hwnd {
            return;
        }
        let fg = GetForegroundWindow();
        let fg_thread = GetWindowThreadProcessId(fg, None);
        let me = GetCurrentThreadId();
        if fg_thread != 0 && fg_thread != me {
            let _ = AttachThreadInput(me, fg_thread, true);
            let _ = BringWindowToTop(hwnd);
            let _ = SetForegroundWindow(hwnd);
            let _ = SetFocus(Some(hwnd));
            let _ = AttachThreadInput(me, fg_thread, false);
        }
    }
}

/// Returns memory that is no longer used to the system, so idle memory goes back down after the
/// popup closes (D2D/DWrite and the network stack touch a lot of pages while in use).
pub fn trim_working_set() {
    unsafe {
        let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
    }
}

/// Opens a URL, file or folder with its default handler. Returns `false` if that failed
/// (e.g. no application is associated with the file type).
pub fn shell_open(target: &str) -> bool {
    let r = unsafe { ShellExecuteW(None, &HSTRING::from("open"), &HSTRING::from(target), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL) };
    r.0 as isize > 32
}

/// Starts `exe` with `args`.
pub fn shell_run(exe: &str, args: &str) -> bool {
    let r = unsafe { ShellExecuteW(None, &HSTRING::from("open"), &HSTRING::from(exe), &HSTRING::from(args), PCWSTR::null(), SW_SHOWNORMAL) };
    r.0 as isize > 32
}

/// `LOWORD`/`HIWORD` helpers for message parameters.
pub fn loword(v: usize) -> u16 {
    (v & 0xFFFF) as u16
}

pub fn hiword(v: usize) -> u16 {
    ((v >> 16) & 0xFFFF) as u16
}

/// Signed x/y from an `LPARAM` (`GET_X_LPARAM` / `GET_Y_LPARAM`).
pub fn point_from_lparam(l: isize) -> (i32, i32) {
    ((l & 0xFFFF) as i16 as i32, ((l >> 16) & 0xFFFF) as i16 as i32)
}
