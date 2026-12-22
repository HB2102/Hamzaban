//! Where the app keeps its files.
//!
//! - Windows: everything in `%APPDATA%\<App>\`.
//! - Linux: settings and keys in `$XDG_CONFIG_HOME/<app>/` (`~/.config/<app>/`), the log in
//!   `$XDG_STATE_HOME/<app>/` (`~/.local/state/<app>/`).

use std::path::PathBuf;

use crate::APP_NAME;

#[cfg(windows)]
pub fn data_dir() -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::current_exe().ok().and_then(|p| p.parent().map(PathBuf::from)))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join(APP_NAME)
}

#[cfg(windows)]
pub fn log_dir() -> PathBuf {
    data_dir()
}

/// `$name` if it is an absolute path, else `~/<fallback>`.
#[cfg(not(windows))]
fn xdg_dir(name: &str, fallback: &str) -> PathBuf {
    match std::env::var_os(name).map(PathBuf::from) {
        Some(p) if p.is_absolute() => p,
        _ => home().join(fallback),
    }
}

#[cfg(not(windows))]
pub fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/tmp"))
}

#[cfg(not(windows))]
pub fn data_dir() -> PathBuf {
    xdg_dir("XDG_CONFIG_HOME", ".config").join(APP_NAME.to_ascii_lowercase())
}

#[cfg(not(windows))]
pub fn log_dir() -> PathBuf {
    xdg_dir("XDG_STATE_HOME", ".local/state").join(APP_NAME.to_ascii_lowercase())
}

pub fn config_file() -> PathBuf {
    data_dir().join("config.toml")
}

pub fn log_file() -> PathBuf {
    log_dir().join(format!("{}.log", APP_NAME.to_ascii_lowercase()))
}
