//! Where the app keeps its files: `%APPDATA%\<App>\`.

use std::path::PathBuf;

use crate::APP_NAME;

pub fn data_dir() -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::current_exe().ok().and_then(|p| p.parent().map(PathBuf::from)))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join(APP_NAME)
}

pub fn config_file() -> PathBuf {
    data_dir().join("config.toml")
}

pub fn log_file() -> PathBuf {
    data_dir().join(format!("{}.log", APP_NAME.to_ascii_lowercase()))
}
