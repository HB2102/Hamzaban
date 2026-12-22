#![cfg_attr(not(test), windows_subsystem = "windows")]
//! Select text anywhere, press a hotkey, see the translation (Persian <-> English).
//! Windows and Linux (X11, and Wayland through XWayland).

#[cfg(windows)]
mod app;
#[cfg(windows)]
mod autostart;
mod cli;
#[cfg(windows)]
mod clipboard;
mod config;
mod detect;
#[cfg(windows)]
mod dialog;
mod encode;
#[cfg(windows)]
mod gamemode;
mod hotkey;
mod http;
#[cfg(windows)]
mod input;
mod logger;
mod paths;
#[cfg(windows)]
mod popup;
mod secrets;
#[cfg(windows)]
mod selection;
mod translate;
mod view;
#[cfg(windows)]
mod tray;
#[cfg(windows)]
mod winutil;
#[cfg(target_os = "linux")]
mod linux;

#[cfg(windows)]
use windows::core::HSTRING;
#[cfg(windows)]
use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
#[cfg(windows)]
use windows::Win32::System::Threading::CreateMutexW;

/// The app's display name. Set in Cargo.toml (`[package.metadata.app] display_name`).
pub const APP_NAME: &str = env!("APP_DISPLAY_NAME");
pub const REPO_URL: &str = env!("APP_REPO_URL");
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[cfg(windows)]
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

#[cfg(target_os = "linux")]
fn main() {
    std::process::exit(linux::main());
}
