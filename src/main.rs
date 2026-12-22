#![cfg_attr(not(test), windows_subsystem = "windows")]
//! Select text anywhere in Windows, press a hotkey, see the translation (Persian <-> English).

mod app;
mod autostart;
mod cli;
mod clipboard;
mod config;
mod detect;
mod dialog;
mod encode;
mod gamemode;
mod hotkey;
mod http;
mod input;
mod logger;
mod paths;
mod popup;
mod secrets;
mod selection;
mod translate;
mod tray;
mod winutil;

use windows::core::HSTRING;
use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
use windows::Win32::System::Threading::CreateMutexW;

/// The app's display name. Set in Cargo.toml (`[package.metadata.app] display_name`).
pub const APP_NAME: &str = env!("APP_DISPLAY_NAME");
pub const REPO_URL: &str = env!("APP_REPO_URL");
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    logger::init();
    if args.first().map(String::as_str) == Some("--translate") {
        std::process::exit(cli::run(&args[1..]));
    }

    // Single instance: a second launch exits silently.
    let mutex_name = HSTRING::from(format!("Local\\{APP_NAME}-single-instance"));
    let _mutex = unsafe { CreateMutexW(None, false, &mutex_name) };
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        return;
    }

    let autostart = !args.iter().any(|a| a == "--no-autostart");
    std::process::exit(app::run(autostart));
}
