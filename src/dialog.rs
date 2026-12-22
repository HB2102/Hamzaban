//! The "Set API key…" dialog: pick a provider, paste a key, save it to the encrypted store.
//!
//! A small modeless window built from standard controls. Keys are never shown back in full.

use std::cell::RefCell;

use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateFontIndirectW, DeleteObject, GetStockObject, MonitorFromPoint, COLOR_WINDOW, DEFAULT_GUI_FONT, HBRUSH, HFONT,
    HGDIOBJ, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, SystemParametersInfoForDpi, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, SetFocus};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::config::{self, Config, KEY_TYPES};
use crate::encode::mask_secret;
use crate::secrets::Secrets;
use crate::winutil::{self, loword};

const CLASS_NAME: PCWSTR = w!("HamzabanKeyDialog");
const ID_COMBO: i32 = 101;
const ID_EDIT: i32 = 102;
const ID_CURRENT: i32 = 103;
const ID_SAVE: i32 = 1; // IDOK
const ID_CANCEL: i32 = 2; // IDCANCEL

/// A provider the dialog can set a key for.
#[derive(Clone)]
struct Entry {
    id: String,
    kind: String,
    /// Not yet in config.toml: a `[[providers]]` block will be added on save.
    new: bool,
}

struct Dialog {
    hwnd: HWND,
    combo: HWND,
    edit: HWND,
    current: HWND,
    font: HFONT,
    entries: Vec<Entry>,
}

thread_local! {
    static DIALOG: RefCell<Option<Dialog>> = const { RefCell::new(None) };
}

/// Lets the dialog handle Tab / Enter / Esc. Call from the message loop.
pub fn handle_dialog_message(msg: &MSG) -> bool {
    let hwnd = DIALOG.with(|d| d.try_borrow().ok().and_then(|d| d.as_ref().map(|d| d.hwnd)));
    match hwnd {
        Some(h) => unsafe { IsDialogMessageW(h, msg).as_bool() },
        None => false,
    }
}

pub fn close() {
    let hwnd = DIALOG.with(|d| d.try_borrow().ok().and_then(|d| d.as_ref().map(|d| d.hwnd)));
    if let Some(h) = hwnd {
        unsafe {
            let _ = DestroyWindow(h);
        }
    }
}

fn entries(cfg: &Config) -> Vec<Entry> {
    let mut v: Vec<Entry> = cfg
        .providers
        .iter()
        .filter(|p| !p.id.is_empty() && KEY_TYPES.contains(&p.kind()))
        .map(|p| Entry { id: p.id.clone(), kind: p.kind().to_owned(), new: false })
        .collect();
    for kind in ["deepl", "google_cloud", "microsoft"] {
        if !v.iter().any(|e| e.id == kind) {
            v.push(Entry { id: kind.into(), kind: kind.into(), new: true });
        }
    }
    v
}

fn label(e: &Entry) -> String {
    if e.new {
        format!("{} (add new)", e.id)
    } else if e.id == e.kind {
        e.id.clone()
    } else {
        format!("{} ({})", e.id, e.kind)
    }
}

pub fn open(cfg: &Config) {
    let existing = DIALOG.with(|d| d.borrow().as_ref().map(|d| d.hwnd));
    if let Some(h) = existing {
        winutil::force_foreground(h);
        return;
    }
    if let Err(e) = create(cfg) {
        crate::log_error!("could not open the API key dialog: {e}");
    }
}

fn create(cfg: &Config) -> windows::core::Result<()> {
    unsafe {
        let instance = GetModuleHandleW(None)?;
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(wndproc),
                hInstance: instance.into(),
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                hbrBackground: HBRUSH((COLOR_WINDOW.0 + 1) as isize as *mut _),
                lpszClassName: CLASS_NAME,
                ..Default::default()
            };
            RegisterClassExW(&wc);
        });

        let mut cursor = POINT::default();
        let _ = GetCursorPos(&mut cursor);
        let mon = MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST);
        let (mut dpi, mut dpi_y) = (96u32, 96u32);
        let _ = GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y);
        let s = |v: i32| v * dpi as i32 / 96;

        let font = {
            let mut ncm = NONCLIENTMETRICSW { cbSize: std::mem::size_of::<NONCLIENTMETRICSW>() as u32, ..Default::default() };
            if SystemParametersInfoForDpi(SPI_GETNONCLIENTMETRICS.0, ncm.cbSize, Some(&mut ncm as *mut _ as *mut _), 0, dpi).is_ok() {
                CreateFontIndirectW(&ncm.lfMessageFont)
            } else {
                HFONT(GetStockObject(DEFAULT_GUI_FONT).0)
            }
        };

        let (cw, ch) = (s(380), s(200));
        let mut rc = windows::Win32::Foundation::RECT { left: 0, top: 0, right: cw, bottom: ch };
        let style = WS_CAPTION | WS_SYSMENU | WS_POPUP;
        let _ = windows::Win32::UI::HiDpi::AdjustWindowRectExForDpi(&mut rc, style, false, WS_EX_DLGMODALFRAME, dpi);
        let (w, h) = (rc.right - rc.left, rc.bottom - rc.top);

        let hwnd = CreateWindowExW(
            WS_EX_DLGMODALFRAME | WS_EX_CONTROLPARENT | WS_EX_TOPMOST,
            CLASS_NAME,
            &HSTRING::from(format!("{} — Set API key", crate::APP_NAME)),
            style,
            cursor.x - w / 2,
            cursor.y - h / 2,
            w,
            h,
            None,
            None,
            Some(instance.into()),
            None,
        )?;

        let child = |class: PCWSTR, text: &str, style: WINDOW_STYLE, ex: WINDOW_EX_STYLE, x: i32, y: i32, cw: i32, chh: i32, id: i32| -> HWND {
            let c = CreateWindowExW(
                ex,
                class,
                &HSTRING::from(text),
                WS_CHILD | WS_VISIBLE | style,
                s(x),
                s(y),
                s(cw),
                s(chh),
                Some(hwnd),
                Some(HMENU(id as isize as *mut _)),
                Some(instance.into()),
                None,
            )
            .unwrap_or_default();
            SendMessageW(c, WM_SETFONT, Some(WPARAM(font.0 as usize)), Some(LPARAM(1)));
            c
        };

        child(w!("STATIC"), "Provider:", WINDOW_STYLE(0), WINDOW_EX_STYLE(0), 16, 18, 80, 20, -1);
        let combo = child(
            w!("COMBOBOX"),
            "",
            WS_TABSTOP | WS_VSCROLL | WINDOW_STYLE(CBS_DROPDOWNLIST as u32),
            WINDOW_EX_STYLE(0),
            100,
            14,
            264,
            200,
            ID_COMBO,
        );
        let current = child(w!("STATIC"), "", WINDOW_STYLE(0), WINDOW_EX_STYLE(0), 100, 48, 264, 20, ID_CURRENT);
        child(w!("STATIC"), "API key:", WINDOW_STYLE(0), WINDOW_EX_STYLE(0), 16, 80, 80, 20, -1);
        let edit = child(
            w!("EDIT"),
            "",
            WS_TABSTOP | WINDOW_STYLE((ES_PASSWORD | ES_AUTOHSCROLL) as u32),
            WS_EX_CLIENTEDGE,
            100,
            76,
            264,
            24,
            ID_EDIT,
        );
        child(
            w!("STATIC"),
            "Stored encrypted for your Windows account (DPAPI).",
            WINDOW_STYLE(0),
            WINDOW_EX_STYLE(0),
            16,
            112,
            348,
            20,
            -1,
        );
        child(w!("BUTTON"), "Save", WS_TABSTOP | WINDOW_STYLE(BS_DEFPUSHBUTTON as u32), WINDOW_EX_STYLE(0), 196, 152, 80, 28, ID_SAVE);
        child(w!("BUTTON"), "Cancel", WS_TABSTOP | WINDOW_STYLE(BS_PUSHBUTTON as u32), WINDOW_EX_STYLE(0), 284, 152, 80, 28, ID_CANCEL);

        let entries = entries(cfg);
        for e in &entries {
            let text: Vec<u16> = label(e).encode_utf16().chain(std::iter::once(0)).collect();
            SendMessageW(combo, CB_ADDSTRING, None, Some(LPARAM(text.as_ptr() as isize)));
        }
        SendMessageW(combo, CB_SETCURSEL, Some(WPARAM(0)), None);

        DIALOG.with(|d| *d.borrow_mut() = Some(Dialog { hwnd, combo, edit, current, font, entries }));
        update_current();
        let _ = ShowWindow(hwnd, SW_SHOW);
        winutil::force_foreground(hwnd);
        let _ = SetFocus(Some(edit));
        let _ = EnableWindow(hwnd, true);
    }
    Ok(())
}

fn selected() -> Option<(Entry, HWND, HWND)> {
    DIALOG.with(|d| {
        let d = d.try_borrow().ok()?;
        let d = d.as_ref()?;
        let i = unsafe { SendMessageW(d.combo, CB_GETCURSEL, None, None) }.0;
        let e = d.entries.get(usize::try_from(i).ok()?)?.clone();
        Some((e, d.edit, d.current))
    })
}

fn update_current() {
    let Some((entry, _, current)) = selected() else { return };
    let secrets = Secrets::load();
    let text = match secrets.get(&entry.id) {
        Some(k) => format!("Current key: {}", mask_secret(k)),
        None => "No key stored yet".to_owned(),
    };
    unsafe {
        let _ = SetWindowTextW(current, &HSTRING::from(text));
    }
}

fn save() -> bool {
    let Some((entry, edit, _)) = selected() else { return false };
    let mut buf = vec![0u16; 4096];
    let n = unsafe { GetWindowTextW(edit, &mut buf) };
    let key = String::from_utf16_lossy(&buf[..n.max(0) as usize]).trim().to_owned();
    buf.fill(0);
    if key.is_empty() {
        message("Paste an API key first.");
        return false;
    }
    let mut secrets = Secrets::load();
    secrets.set(&entry.id, &key);
    if let Err(e) = secrets.save() {
        crate::log_error!("could not save the API key: {e}");
        message("Could not save the key. See the log for details.");
        return false;
    }
    let edited = config::edit_file(|text| {
        if entry.new {
            let mut out = config::append_provider_block(text, &entry.id, &entry.kind);
            if let Ok(cfg) = Config::parse(text) {
                let mut chain = cfg.chain.clone();
                if !chain.contains(&entry.id) {
                    chain.insert(0, entry.id.clone());
                }
                out = config::set_top_level_array(&out, "chain", &chain);
            }
            out
        } else {
            config::set_provider_value(text, &entry.id, "api_key", &format!("\"{}\"", config::STORED)).unwrap_or_else(|| text.to_owned())
        }
    });
    if let Err(e) = edited {
        crate::log_error!("could not update config.toml: {e}");
    }
    crate::log_info!("API key saved for provider {}", entry.id);
    crate::app::reload_settings();
    true
}

fn message(text: &str) {
    let hwnd = DIALOG.with(|d| d.borrow().as_ref().map(|d| d.hwnd)).unwrap_or_default();
    unsafe {
        MessageBoxW(Some(hwnd), &HSTRING::from(text), &HSTRING::from(crate::APP_NAME), MB_OK | MB_ICONWARNING);
    }
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_COMMAND => {
            let id = loword(wparam.0) as i32;
            let code = winutil::hiword(wparam.0) as u32;
            match id {
                ID_SAVE => {
                    if save() {
                        unsafe {
                            let _ = DestroyWindow(hwnd);
                        }
                    }
                }
                ID_CANCEL => unsafe {
                    let _ = DestroyWindow(hwnd);
                },
                ID_COMBO if code == CBN_SELCHANGE => update_current(),
                _ => {}
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            LRESULT(0)
        }
        WM_NCDESTROY => {
            if let Some(d) = DIALOG.with(|d| d.try_borrow_mut().ok().and_then(|mut d| d.take())) {
                unsafe {
                    let _ = DeleteObject(HGDIOBJ(d.font.0));
                }
            }
            winutil::trim_working_set();
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}
