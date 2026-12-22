//! Clipboard helpers: snapshot/restore, reading text, and placing text that stays out of the
//! Windows clipboard history (Win+V) and cloud clipboard.

use std::cell::RefCell;
use std::time::{Duration, Instant};

use windows::core::w;
use windows::Win32::Foundation::{HANDLE, HGLOBAL, HWND};
use windows::Win32::System::DataExchange::*;
use windows::Win32::Foundation::GlobalFree;
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::Ole::{CF_DIB, CF_DIBV5, CF_OEMTEXT, CF_TEXT, CF_UNICODETEXT};

/// Formats whose data is not a plain `HGLOBAL` (GDI handles, owner-display, private) and so
/// can't be copied byte-for-byte.
fn is_copyable(format: u32) -> bool {
    !matches!(format, 2 /*BITMAP*/ | 3 /*METAFILEPICT*/ | 9 /*PALETTE*/ | 14 /*ENHMETAFILE*/ | 0x80 /*OWNERDISPLAY*/ | 0x82 | 0x83 | 0x8E)
        && !(0x200..=0x3FF).contains(&format) // CF_PRIVATEFIRST..CF_GDIOBJLAST
}

/// Formats Windows synthesizes from each other; only the first one present is saved.
fn synth_group(format: u32) -> Option<u8> {
    match format {
        f if f == CF_TEXT.0 as u32 || f == CF_OEMTEXT.0 as u32 || f == CF_UNICODETEXT.0 as u32 => Some(0),
        f if f == CF_DIB.0 as u32 || f == CF_DIBV5.0 as u32 => Some(1),
        _ => None,
    }
}

/// Keeps the clipboard open; closes it when dropped.
struct Open;

impl Open {
    /// Opens the clipboard, retrying while another app holds it (up to `wait`).
    fn new(owner: Option<HWND>, wait: Duration) -> Option<Open> {
        let start = Instant::now();
        loop {
            if unsafe { OpenClipboard(owner) }.is_ok() {
                return Some(Open);
            }
            if start.elapsed() >= wait {
                return None;
            }
            crate::winutil::wait_handling_sent_messages(Duration::from_millis(10));
        }
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

pub const OPEN_WAIT: Duration = Duration::from_millis(100);

pub fn sequence_number() -> u32 {
    unsafe { GetClipboardSequenceNumber() }
}

unsafe fn read_global(handle: HANDLE) -> Option<Vec<u8>> {
    let h = HGLOBAL(handle.0);
    let size = GlobalSize(h);
    if size == 0 || size > 256 * 1024 * 1024 {
        return None;
    }
    let ptr = GlobalLock(h) as *const u8;
    if ptr.is_null() {
        return None;
    }
    let data = std::slice::from_raw_parts(ptr, size).to_vec();
    let _ = GlobalUnlock(h);
    Some(data)
}

unsafe fn put(format: u32, data: &[u8]) -> bool {
    let Ok(h) = GlobalAlloc(GMEM_MOVEABLE, data.len().max(1)) else {
        return false;
    };
    let ptr = GlobalLock(h) as *mut u8;
    if ptr.is_null() {
        let _ = GlobalFree(Some(h));
        return false;
    }
    std::ptr::copy_nonoverlapping(data.as_ptr(), ptr, data.len());
    let _ = GlobalUnlock(h);
    if SetClipboardData(format, Some(HANDLE(h.0))).is_err() {
        let _ = GlobalFree(Some(h));
        return false;
    }
    true
}

/// Marks the current clipboard content as excluded from clipboard history, cloud clipboard and
/// clipboard monitors. Must be called while the clipboard is open, after `EmptyClipboard`.
unsafe fn exclude_from_history() {
    let zero = 0u32.to_ne_bytes();
    put(RegisterClipboardFormatW(w!("ExcludeClipboardContentFromMonitorProcessing")), &zero);
    put(RegisterClipboardFormatW(w!("CanIncludeInClipboardHistory")), &zero);
    put(RegisterClipboardFormatW(w!("CanUploadToCloudClipboard")), &zero);
}

fn utf16_bytes(text: &str) -> Vec<u8> {
    text.encode_utf16().chain(std::iter::once(0)).flat_map(u16::to_ne_bytes).collect()
}

/// A copy of everything on the clipboard that can be safely copied (text, images, files, ...).
pub struct Snapshot {
    formats: Vec<(u32, Vec<u8>)>,
}

impl Snapshot {
    /// Saves the clipboard. Returns `None` if the clipboard couldn't be opened.
    pub fn take(owner: HWND) -> Option<Snapshot> {
        let _open = Open::new(Some(owner), OPEN_WAIT)?;
        let mut formats = Vec::new();
        let mut seen_groups = [false; 2];
        let mut f = 0u32;
        loop {
            f = unsafe { EnumClipboardFormats(f) };
            if f == 0 {
                break;
            }
            if !is_copyable(f) {
                continue;
            }
            if let Some(g) = synth_group(f) {
                if seen_groups[g as usize] {
                    continue;
                }
                seen_groups[g as usize] = true;
            }
            if let Ok(h) = unsafe { GetClipboardData(f) } {
                if let Some(data) = unsafe { read_global(h) } {
                    formats.push((f, data));
                }
            }
        }
        Some(Snapshot { formats })
    }

    /// Puts the saved content back (marked so it doesn't create a new clipboard-history entry).
    pub fn restore(&self, owner: HWND, wait: Duration) -> bool {
        let Some(_open) = Open::new(Some(owner), wait) else {
            crate::log_error!("could not reopen the clipboard to restore it");
            return false;
        };
        unsafe {
            let _ = EmptyClipboard();
            for (f, data) in &self.formats {
                put(*f, data);
            }
            exclude_from_history();
        }
        true
    }
}

/// Reads `CF_UNICODETEXT` from the clipboard.
pub fn read_text(owner: HWND, wait: Duration) -> Option<String> {
    let _open = Open::new(Some(owner), wait)?;
    unsafe {
        let h = GetClipboardData(CF_UNICODETEXT.0 as u32).ok()?;
        let bytes = read_global(h)?;
        let units: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_ne_bytes([c[0], c[1]])).collect();
        let end = units.iter().position(|&u| u == 0).unwrap_or(units.len());
        Some(String::from_utf16_lossy(&units[..end]))
    }
}

/// Puts `text` on the clipboard as a normal entry (used by the popup's Copy button).
pub fn set_text(owner: HWND, text: &str) -> bool {
    let Some(_open) = Open::new(Some(owner), OPEN_WAIT) else {
        return false;
    };
    unsafe {
        let _ = EmptyClipboard();
        put(CF_UNICODETEXT.0 as u32, &utf16_bytes(text))
    }
}

// ------------------------------------------------------------------------------------------------
// Delayed rendering, used by Replace: we learn exactly when the target app has read the text.
// ------------------------------------------------------------------------------------------------

struct Pending {
    text: String,
    rendered: bool,
}

thread_local! {
    static PENDING: RefCell<Option<Pending>> = const { RefCell::new(None) };
}

/// Offers `text` on the clipboard with delayed rendering (excluded from history). `owner` must be
/// a window whose procedure forwards `WM_RENDERFORMAT`/`WM_RENDERALLFORMATS` to [`render`].
pub fn offer_text(owner: HWND, text: &str) -> bool {
    let Some(_open) = Open::new(Some(owner), OPEN_WAIT) else {
        return false;
    };
    PENDING.with(|p| *p.borrow_mut() = Some(Pending { text: text.to_owned(), rendered: false }));
    unsafe {
        let _ = EmptyClipboard();
        let ok = SetClipboardData(CF_UNICODETEXT.0 as u32, None).is_ok();
        exclude_from_history();
        ok
    }
}

/// Handles `WM_RENDERFORMAT` (`all = false`) and `WM_RENDERALLFORMATS` (`all = true`).
pub fn render(owner: HWND, format: u32, all: bool) {
    if !all && format != CF_UNICODETEXT.0 as u32 {
        return;
    }
    let text = PENDING.with(|p| {
        let mut p = p.borrow_mut();
        p.as_mut().map(|p| {
            p.rendered = true;
            p.text.clone()
        })
    });
    let Some(text) = text else { return };
    unsafe {
        if all {
            // We must open the clipboard ourselves, and only if we still own it.
            if GetClipboardOwner().ok() != Some(owner) {
                return;
            }
            if let Some(_open) = Open::new(Some(owner), OPEN_WAIT) {
                put(CF_UNICODETEXT.0 as u32, &utf16_bytes(&text));
            }
        } else {
            put(CF_UNICODETEXT.0 as u32, &utf16_bytes(&text));
        }
    }
}

/// Whether the offered text has been requested by another application.
pub fn offered_text_taken() -> bool {
    PENDING.with(|p| p.borrow().as_ref().is_some_and(|p| p.rendered))
}

pub fn clear_offer() {
    PENDING.with(|p| *p.borrow_mut() = None);
}
