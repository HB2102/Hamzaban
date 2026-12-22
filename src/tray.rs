//! Tray icon (`Shell_NotifyIconW`) and its right-click menu.

use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForSystem;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::app::WM_APP_TRAY;
use crate::winutil;

pub const NIN_SELECT: u32 = WM_USER;
pub const NIN_KEYSELECT: u32 = WM_USER + 1;

/// Icon resource ids (see build.rs).
const ICON_DARK_TASKBAR: u16 = 2; // light glyph, for a dark taskbar
const ICON_DARK_TASKBAR_PAUSED: u16 = 3;
const ICON_LIGHT_TASKBAR: u16 = 4; // dark glyph, for a light taskbar
const ICON_LIGHT_TASKBAR_PAUSED: u16 = 5;

const TRAY_ID: u32 = 1;

pub struct Tray {
    hwnd: HWND,
    paused: bool,
    icon: HICON,
}

fn copy_wide(dst: &mut [u16], s: &str) {
    let src: Vec<u16> = s.encode_utf16().take(dst.len() - 1).collect();
    dst[..src.len()].copy_from_slice(&src);
    dst[src.len()] = 0;
}

fn load_icon(paused: bool) -> HICON {
    let dark = winutil::system_uses_dark_theme();
    let id = match (dark, paused) {
        (true, false) => ICON_DARK_TASKBAR,
        (true, true) => ICON_DARK_TASKBAR_PAUSED,
        (false, false) => ICON_LIGHT_TASKBAR,
        (false, true) => ICON_LIGHT_TASKBAR_PAUSED,
    };
    unsafe {
        let dpi = GetDpiForSystem();
        let size = windows::Win32::UI::HiDpi::GetSystemMetricsForDpi(SM_CXSMICON, dpi);
        let instance = GetModuleHandleW(None).ok();
        let loaded = LoadImageW(
            instance.map(Into::into),
            PCWSTR(id as usize as *const u16),
            IMAGE_ICON,
            size,
            size,
            LR_DEFAULTCOLOR,
        );
        match loaded {
            Ok(h) => HICON(h.0),
            Err(_) => LoadIconW(None, IDI_APPLICATION).unwrap_or_default(),
        }
    }
}

impl Tray {
    pub fn new(hwnd: HWND) -> Tray {
        Tray { hwnd, paused: false, icon: HICON::default() }
    }

    fn data(&self) -> NOTIFYICONDATAW {
        NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: TRAY_ID,
            ..Default::default()
        }
    }

    fn set_icon(&mut self, paused: bool) {
        let old = self.icon;
        self.icon = load_icon(paused);
        self.paused = paused;
        if !old.is_invalid() {
            unsafe {
                let _ = DestroyIcon(old);
            }
        }
    }

    /// Adds the icon (also used after Explorer restarts).
    pub fn add(&mut self, tooltip: &str) {
        self.set_icon(self.paused);
        let mut d = self.data();
        d.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP;
        d.uCallbackMessage = WM_APP_TRAY;
        d.hIcon = self.icon;
        copy_wide(&mut d.szTip, tooltip);
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &d);
            if !Shell_NotifyIconW(NIM_ADD, &d).as_bool() {
                crate::log_error!("could not add the tray icon");
            }
            d.Anonymous.uVersion = NOTIFYICON_VERSION_4;
            let _ = Shell_NotifyIconW(NIM_SETVERSION, &d);
        }
    }

    /// Updates tooltip and icon (paused state, theme change).
    pub fn update(&mut self, tooltip: &str, paused: bool) {
        self.set_icon(paused);
        let mut d = self.data();
        d.uFlags = NIF_ICON | NIF_TIP | NIF_SHOWTIP;
        d.hIcon = self.icon;
        copy_wide(&mut d.szTip, tooltip);
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &d);
        }
    }

    /// Shows a balloon/toast. Used only once, when the hotkey can't be registered.
    pub fn balloon(&self, title: &str, text: &str) {
        let mut d = self.data();
        d.uFlags = NIF_INFO;
        d.dwInfoFlags = NIIF_WARNING;
        copy_wide(&mut d.szInfoTitle, title);
        copy_wide(&mut d.szInfo, text);
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &d);
        }
    }

    pub fn remove(&mut self) {
        let d = self.data();
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &d);
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        if !self.icon.is_invalid() {
            unsafe {
                let _ = DestroyIcon(self.icon);
            }
        }
    }
}

/// What the menu needs to know to show check marks.
pub struct MenuState {
    pub paused: bool,
    pub autostart: bool,
    /// Providers in chain order and whether each is enabled.
    pub providers: Vec<(String, bool)>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Command {
    Pause,
    Autostart,
    Provider(usize),
    SetApiKey,
    OpenSettings,
    ReloadSettings,
    OpenLogFolder,
    About,
    Exit,
}

const ID_PAUSE: usize = 1;
const ID_AUTOSTART: usize = 2;
const ID_SET_KEY: usize = 3;
const ID_SETTINGS: usize = 4;
const ID_RELOAD: usize = 5;
const ID_LOGS: usize = 6;
const ID_ABOUT: usize = 7;
const ID_EXIT: usize = 8;
const ID_PROVIDER_BASE: usize = 100;

fn checked(on: bool) -> MENU_ITEM_FLAGS {
    if on {
        MF_STRING | MF_CHECKED
    } else {
        MF_STRING | MF_UNCHECKED
    }
}

/// Shows the menu at the cursor and returns the chosen command.
pub fn show_menu(hwnd: HWND, state: &MenuState) -> Option<Command> {
    unsafe {
        let menu = CreatePopupMenu().ok()?;
        let providers = CreatePopupMenu().ok()?;
        for (i, (id, enabled)) in state.providers.iter().enumerate() {
            let _ = AppendMenuW(providers, checked(*enabled), ID_PROVIDER_BASE + i, &HSTRING::from(id.as_str()));
        }
        if state.providers.is_empty() {
            let _ = AppendMenuW(providers, MF_STRING | MF_GRAYED, 0, &HSTRING::from("(chain is empty)"));
        }
        let item = |flags: MENU_ITEM_FLAGS, id: usize, text: &str| {
            let _ = AppendMenuW(menu, flags, id, &HSTRING::from(text));
        };
        item(MF_STRING, ID_PAUSE, if state.paused { "Resume" } else { "Pause" });
        item(checked(state.autostart), ID_AUTOSTART, "Start with Windows");
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_POPUP, providers.0 as usize, &HSTRING::from("Translation providers"));
        item(MF_STRING, ID_SET_KEY, "Set API key…");
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        item(MF_STRING, ID_SETTINGS, "Open settings");
        item(MF_STRING, ID_RELOAD, "Reload settings");
        item(MF_STRING, ID_LOGS, "Open log folder");
        item(MF_STRING, ID_ABOUT, "About");
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        item(MF_STRING, ID_EXIT, "Exit");

        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        // Required so the menu closes when clicking elsewhere.
        let _ = SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenuEx(menu, (TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY).0, pt.x, pt.y, hwnd, None).0 as usize;
        let _ = PostMessageW(Some(hwnd), WM_NULL, Default::default(), Default::default());
        let _ = DestroyMenu(menu); // also destroys the submenu

        match cmd {
            ID_PAUSE => Some(Command::Pause),
            ID_AUTOSTART => Some(Command::Autostart),
            ID_SET_KEY => Some(Command::SetApiKey),
            ID_SETTINGS => Some(Command::OpenSettings),
            ID_RELOAD => Some(Command::ReloadSettings),
            ID_LOGS => Some(Command::OpenLogFolder),
            ID_ABOUT => Some(Command::About),
            ID_EXIT => Some(Command::Exit),
            c if c >= ID_PROVIDER_BASE && c < ID_PROVIDER_BASE + state.providers.len() => Some(Command::Provider(c - ID_PROVIDER_BASE)),
            _ => None,
        }
    }
}
