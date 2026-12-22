//! Game mode: the hotkey is unregistered while a fullscreen application (a game, a video) or an
//! excluded app is in front, so the key combination always reaches it.
//!
//! Event-driven: `SetWinEventHook(EVENT_SYSTEM_FOREGROUND, WINEVENT_OUTOFCONTEXT)` delivers
//! foreground changes through our message loop. No polling.

use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST};
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::Shell::{SHQueryUserNotificationState, QUNS_BUSY, QUNS_RUNNING_D3D_FULL_SCREEN};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClassNameW, GetWindowLongW, GetWindowRect, GetWindowThreadProcessId, EVENT_SYSTEM_FOREGROUND, GWL_STYLE,
    WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS, WS_CAPTION,
};

use crate::config::Config;

/// The installed hook; removed when dropped.
pub struct Hook(HWINEVENTHOOK);

impl Hook {
    pub fn install() -> Option<Hook> {
        let h = unsafe {
            SetWinEventHook(
                EVENT_SYSTEM_FOREGROUND,
                EVENT_SYSTEM_FOREGROUND,
                None,
                Some(on_event),
                0,
                0,
                WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
            )
        };
        if h.is_invalid() {
            crate::log_error!("could not install the foreground hook; game mode is inactive");
            None
        } else {
            Some(Hook(h))
        }
    }
}

impl Drop for Hook {
    fn drop(&mut self) {
        unsafe {
            let _ = UnhookWinEvent(self.0);
        }
    }
}

unsafe extern "system" fn on_event(_: HWINEVENTHOOK, _event: u32, hwnd: HWND, _: i32, _: i32, _: u32, _: u32) {
    crate::app::on_foreground_changed(hwnd);
}

pub fn is_own_window(hwnd: HWND) -> bool {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    pid == unsafe { GetCurrentProcessId() }
}

fn class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 128];
    let n = unsafe { GetClassNameW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

/// Desktop and taskbar windows are never treated as fullscreen.
fn is_shell_window(hwnd: HWND) -> bool {
    matches!(class_name(hwnd).as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd")
}

/// Whether `rect` covers all of `monitor`.
pub fn covers(rect: &RECT, monitor: &RECT) -> bool {
    rect.left <= monitor.left && rect.top <= monitor.top && rect.right >= monitor.right && rect.bottom >= monitor.bottom
}

fn is_fullscreen(hwnd: HWND) -> bool {
    if let Ok(state) = unsafe { SHQueryUserNotificationState() } {
        if state == QUNS_RUNNING_D3D_FULL_SCREEN || state == QUNS_BUSY {
            return true;
        }
    }
    unsafe {
        let mut rect = RECT::default();
        if GetWindowRect(hwnd, &mut rect).is_err() {
            return false;
        }
        let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut info).as_bool() {
            return false;
        }
        // A maximized window with a title bar can cover the monitor when the taskbar auto-hides;
        // that is not "fullscreen".
        let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
        let has_caption = style & WS_CAPTION.0 == WS_CAPTION.0;
        covers(&rect, &info.rcMonitor) && !has_caption
    }
}

/// Whether the hotkey should be off while `fg` is the foreground window.
pub fn should_block(fg: HWND, cfg: &Config) -> bool {
    if fg.is_invalid() || is_shell_window(fg) || is_own_window(fg) {
        return false;
    }
    if !cfg.excluded_apps.is_empty() {
        if let Some(name) = crate::input::process_name(fg) {
            if cfg.excluded_apps.iter().any(|e| e.trim().eq_ignore_ascii_case(&name)) {
                return true;
            }
        }
    }
    cfg.disable_in_fullscreen && is_fullscreen(fg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coverage() {
        let mon = RECT { left: 0, top: 0, right: 1920, bottom: 1080 };
        assert!(covers(&mon, &mon));
        assert!(covers(&RECT { left: -8, top: -8, right: 1928, bottom: 1088 }, &mon));
        assert!(!covers(&RECT { left: 0, top: 0, right: 1920, bottom: 1040 }, &mon));
    }
}
