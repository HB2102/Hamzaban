//! Keyboard helpers: waiting for keys to be released, sending Ctrl+C / Ctrl+V with `SendInput`,
//! and finding out whether a window belongs to an elevated (admin) process.

use std::time::{Duration, Instant};

use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND};
use windows::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY};
use windows::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;

use crate::hotkey::Hotkey;

fn is_down(vk: VIRTUAL_KEY) -> bool {
    unsafe { (GetAsyncKeyState(vk.0 as i32) as u16 & 0x8000) != 0 }
}

/// Waits (up to `timeout`) until the hotkey's keys and all modifiers are released, so a simulated
/// Ctrl+C isn't seen as e.g. Ctrl+Alt+C. Returns `false` on timeout.
pub fn wait_keys_released(hk: &Hotkey, timeout: Duration) -> bool {
    let keys = [VK_CONTROL, VK_MENU, VK_SHIFT, VK_LWIN, VK_RWIN, VIRTUAL_KEY(hk.vk)];
    let start = Instant::now();
    loop {
        if !keys.iter().any(|&k| is_down(k)) {
            return true;
        }
        if start.elapsed() >= timeout {
            return false;
        }
        crate::winutil::wait_handling_sent_messages(Duration::from_millis(10));
    }
}

fn key(vk: VIRTUAL_KEY, up: bool) -> INPUT {
    let scan = unsafe { MapVirtualKeyW(vk.0 as u32, MAPVK_VK_TO_VSC) } as u16;
    let mut flags = if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) };
    if matches!(vk, VK_LWIN | VK_RWIN | VK_RCONTROL | VK_RMENU | VK_INSERT | VK_DELETE | VK_HOME | VK_END | VK_PRIOR | VK_NEXT | VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN) {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT { wVk: vk, wScan: scan, dwFlags: flags, time: 0, dwExtraInfo: 0 },
        },
    }
}

fn send(inputs: &[INPUT]) -> bool {
    let sent = unsafe { SendInput(inputs, std::mem::size_of::<INPUT>() as i32) };
    sent as usize == inputs.len()
}

/// Sends Ctrl + `letter` (e.g. `b'C'`) to the focused window.
pub fn send_ctrl(letter: u8) -> bool {
    let k = VIRTUAL_KEY(letter as u16);
    send(&[key(VK_CONTROL, false), key(k, false), key(k, true), key(VK_CONTROL, true)])
}

/// Re-sends the hotkey's main key (its modifiers are still physically held), so an application
/// that uses the same combination still receives it after we gave up our registration.
pub fn replay_key(hk: &Hotkey) -> bool {
    let k = VIRTUAL_KEY(hk.vk);
    send(&[key(k, false), key(k, true)])
}

struct OwnedHandle(HANDLE);
impl Drop for OwnedHandle {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

fn token_elevated(process: HANDLE) -> Option<bool> {
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(process, TOKEN_QUERY, &mut token).ok()?;
        let token = OwnedHandle(token);
        let mut elevation = TOKEN_ELEVATION::default();
        let mut len = 0u32;
        GetTokenInformation(
            token.0,
            TokenElevation,
            Some(&mut elevation as *mut _ as *mut _),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut len,
        )
        .ok()?;
        Some(elevation.TokenIsElevated != 0)
    }
}

fn window_pid(hwnd: HWND) -> u32 {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    pid
}

/// Whether `hwnd` belongs to an elevated process while we are not elevated (then UIPI blocks
/// our simulated input). If the process can't be inspected, it is assumed to be elevated.
pub fn is_elevated_window(hwnd: HWND) -> bool {
    if token_elevated(unsafe { GetCurrentProcess() }) == Some(true) {
        return false;
    }
    let pid = window_pid(hwnd);
    if pid == 0 {
        return false;
    }
    match unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) } {
        Ok(h) => {
            let h = OwnedHandle(h);
            token_elevated(h.0).unwrap_or(true)
        }
        Err(_) => true,
    }
}

/// The executable file name of the process owning `hwnd`, lowercase (e.g. `"cs2.exe"`).
pub fn process_name(hwnd: HWND) -> Option<String> {
    let pid = window_pid(hwnd);
    unsafe {
        let h = OwnedHandle(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?);
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        QueryFullProcessImageNameW(h.0, PROCESS_NAME_WIN32, windows::core::PWSTR(buf.as_mut_ptr()), &mut len).ok()?;
        let path = String::from_utf16_lossy(&buf[..len as usize]);
        path.rsplit(['\\', '/']).next().map(str::to_ascii_lowercase)
    }
}
