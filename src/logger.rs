//! Minimal file logger: errors and important events only.
//!
//! `<app>.log` in the log folder (see `paths`), capped at ~256 KB with one backup (`.log.1`). The file is opened
//! only while writing a line, so no handle is kept open while idle.
//!
//! Never log selected text, translations or API keys.

use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

#[cfg(windows)]
use windows::Win32::System::SystemInformation::GetLocalTime;

use crate::paths;

const MAX_SIZE: u64 = 256 * 1024;

static ENABLED: AtomicBool = AtomicBool::new(false);
static LOCK: Mutex<()> = Mutex::new(());

/// Turns logging on (it is off in tests and until called).
pub fn init() {
    let _ = std::fs::create_dir_all(paths::log_dir());
    ENABLED.store(true, Ordering::Relaxed);
}

pub fn write(level: &str, message: &str) {
    if !ENABLED.load(Ordering::Relaxed) {
        return;
    }
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let path = paths::log_file();
    if std::fs::metadata(&path).map(|m| m.len() > MAX_SIZE).unwrap_or(false) {
        let mut backup = path.clone().into_os_string();
        backup.push(".1");
        let _ = std::fs::rename(&path, backup);
    }
    let line = format!("{} [{level}] {message}{}", timestamp(), if cfg!(windows) { "\r\n" } else { "\n" });
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let _ = f.write_all(line.as_bytes());
    }
}

#[cfg(windows)]
fn timestamp() -> String {
    let t = unsafe { GetLocalTime() };
    format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond)
}

/// UTC: the standard library can't read the local time zone, and it isn't worth a dependency.
#[cfg(not(windows))]
fn timestamp() -> String {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let (days, rest) = ((secs / 86_400) as i64, secs % 86_400);
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02} UTC", rest / 3600, rest % 3600 / 60, rest % 60)
}

#[macro_export]
macro_rules! log_info {
    ($($arg:tt)*) => { $crate::logger::write("INFO", &format!($($arg)*)) };
}

#[macro_export]
macro_rules! log_error {
    ($($arg:tt)*) => { $crate::logger::write("ERROR", &format!($($arg)*)) };
}

/// True if `HAMZABAN_DEBUG` is set: then window and hotkey events are logged too (never text).
#[cfg_attr(windows, allow(dead_code))]
pub fn debug_enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("HAMZABAN_DEBUG").is_some_and(|v| !v.is_empty() && v != "0"))
}

#[macro_export]
macro_rules! log_debug {
    ($($arg:tt)*) => { if $crate::logger::debug_enabled() { $crate::logger::write("DEBUG", &format!($($arg)*)) } };
}
