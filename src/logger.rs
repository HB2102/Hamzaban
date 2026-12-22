//! Minimal file logger: errors and important events only.
//!
//! `%APPDATA%\<App>\<app>.log`, capped at ~256 KB with one backup (`.log.1`). The file is opened
//! only while writing a line, so no handle is kept open while idle.
//!
//! Never log selected text, translations or API keys.

use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use windows::Win32::System::SystemInformation::GetLocalTime;

use crate::paths;

const MAX_SIZE: u64 = 256 * 1024;

static ENABLED: AtomicBool = AtomicBool::new(false);
static LOCK: Mutex<()> = Mutex::new(());

/// Turns logging on (it is off in tests and until called).
pub fn init() {
    let _ = std::fs::create_dir_all(paths::data_dir());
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
    let t = unsafe { GetLocalTime() };
    let line = format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02} [{level}] {message}\r\n",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
    );
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let _ = f.write_all(line.as_bytes());
    }
}

#[macro_export]
macro_rules! log_info {
    ($($arg:tt)*) => { $crate::logger::write("INFO", &format!($($arg)*)) };
}

#[macro_export]
macro_rules! log_error {
    ($($arg:tt)*) => { $crate::logger::write("ERROR", &format!($($arg)*)) };
}
