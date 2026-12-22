//! The desktop around us: session type, GNOME shortcuts, autostart, theme, dialogs and helpers.
//! Programs we call (gsettings, notify-send, xdg-open, zenity, kdialog) are all optional.

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use x11rb::protocol::xproto::{AtomEnum, Window};
use x11rb::NONE;

use super::x11::X;
use crate::config::{self, Config, KeyTarget};
use crate::hotkey::Hotkey;
use crate::{log_error, log_info, paths, APP_NAME};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Desktop {
    Gnome,
    Kde,
    Other,
}

#[derive(Clone, Copy, Debug)]
pub struct Session {
    pub wayland: bool,
    pub desktop: Desktop,
}

impl Session {
    pub fn detect() -> Session {
        let env = |k: &str| std::env::var(k).unwrap_or_default();
        let wayland = env("XDG_SESSION_TYPE").eq_ignore_ascii_case("wayland") || !env("WAYLAND_DISPLAY").is_empty();
        let current = env("XDG_CURRENT_DESKTOP").to_ascii_uppercase();
        let desktop = if current.split(':').any(|d| matches!(d, "GNOME" | "UNITY" | "BUDGIE" | "PANTHEON")) {
            Desktop::Gnome
        } else if current.split(':').any(|d| d == "KDE") {
            Desktop::Kde
        } else {
            Desktop::Other
        };
        Session { wayland, desktop }
    }

    pub fn describe(&self) -> String {
        format!("{} ({:?})", if self.wayland { "Wayland" } else { "X11" }, self.desktop)
    }
}

/// Runs a program and returns its output if it succeeded.
fn output(program: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(program).args(args).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

/// Starts a program without waiting for it. The child is reaped by a thread.
pub fn spawn(program: &str, args: &[&str]) -> bool {
    match Command::new(program).args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
        Ok(mut child) => {
            std::thread::spawn(move || child.wait());
            true
        }
        Err(_) => false,
    }
}

pub fn has_program(name: &str) -> bool {
    std::env::var_os("PATH")
        .is_some_and(|path| std::env::split_paths(&path).any(|dir| dir.join(name).is_file()))
}

pub fn open(target: &str) {
    if !spawn("xdg-open", &[target]) {
        log_error!("could not run xdg-open to open {}", if target.starts_with("http") { "a web page" } else { target });
    }
}

pub fn notify(title: &str, body: &str) {
    if !spawn("notify-send", &["--app-name", APP_NAME, "--icon", "hamzaban", title, body]) {
        log_info!("notification (notify-send is not installed): {title}: {body}");
    }
}

// ---- Theme ----

/// True if the desktop prefers dark windows.
pub fn prefers_dark() -> bool {
    if let Some(dark) = super::portal::color_scheme_dark() {
        return dark;
    }
    if let Some(v) = output("gsettings", &["get", "org.gnome.desktop.interface", "color-scheme"]) {
        if v.contains("dark") {
            return true;
        }
    }
    output("gsettings", &["get", "org.gnome.desktop.interface", "gtk-theme"]).is_some_and(|t| t.to_ascii_lowercase().contains("dark"))
}

// ---- GNOME shortcut (Wayland: X11 apps can't grab keys there) ----

const MEDIA_KEYS: &str = "org.gnome.settings-daemon.plugins.media-keys";
const SHORTCUT_PATH: &str = "/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings/hamzaban/";

/// Makes GNOME run `hamzaban --show` for the hotkey. False if that failed.
pub fn gnome_add_shortcut(hk: &Hotkey) -> bool {
    let (Some(binding), Ok(exe)) = (super::keys::gnome_accelerator(hk), std::env::current_exe()) else {
        return false;
    };
    let command = format!("'{}' --show", exe.to_string_lossy().replace('\'', r"'\''"));
    let schema = format!("{MEDIA_KEYS}.custom-keybinding:{SHORTCUT_PATH}");
    let set = [("name", APP_NAME), ("command", command.as_str()), ("binding", binding.as_str())]
        .iter()
        .all(|(key, value)| output("gsettings", &["set", &schema, key, &gvariant_quote(value)]).is_some());
    let mut list = gnome_shortcut_paths();
    if !list.iter().any(|p| p == SHORTCUT_PATH) {
        list.push(SHORTCUT_PATH.into());
    }
    set && gnome_set_shortcut_paths(&list)
}

pub fn gnome_remove_shortcut() {
    let mut list = gnome_shortcut_paths();
    if list.iter().any(|p| p == SHORTCUT_PATH) {
        list.retain(|p| p != SHORTCUT_PATH);
        gnome_set_shortcut_paths(&list);
    }
    let _ = output("gsettings", &["reset-recursively", &format!("{MEDIA_KEYS}.custom-keybinding:{SHORTCUT_PATH}")]);
}

fn gnome_shortcut_paths() -> Vec<String> {
    gvariant_strings(&output("gsettings", &["get", MEDIA_KEYS, "custom-keybindings"]).unwrap_or_default())
}

fn gnome_set_shortcut_paths(list: &[String]) -> bool {
    let items: Vec<String> = list.iter().map(|p| gvariant_quote(p)).collect();
    output("gsettings", &["set", MEDIA_KEYS, "custom-keybindings", &format!("[{}]", items.join(", "))]).is_some()
}

fn gvariant_quote(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

/// The strings of a GVariant text such as `['a', 'b']` (`@as []` has none).
fn gvariant_strings(value: &str) -> Vec<String> {
    let mut strings = Vec::new();
    let mut chars = value.chars();
    while let Some(open) = chars.by_ref().find(|c| matches!(c, '\'' | '"')) {
        let mut text = String::new();
        while let Some(c) = chars.next() {
            match c {
                '\\' => text.extend(chars.next()),
                _ if c == open => break,
                _ => text.push(c),
            }
        }
        strings.push(text);
    }
    strings
}

// ---- Autostart ----

fn autostart_file() -> PathBuf {
    paths::data_dir().parent().map_or_else(|| paths::home().join(".config"), PathBuf::from).join("autostart/hamzaban.desktop")
}

pub fn autostart_enabled() -> bool {
    fs::read_to_string(autostart_file())
        .is_ok_and(|e| !e.lines().any(|l| matches!(l.trim(), "Hidden=true" | "X-GNOME-Autostart-enabled=false")))
}

pub fn set_autostart(enabled: bool) -> Result<(), String> {
    let path = autostart_file();
    if !enabled {
        return match fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
            _ => Ok(()),
        };
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    fs::write(&path, autostart_entry(&exe.to_string_lossy())).map_err(|e| e.to_string())
}

fn autostart_entry(exe: &str) -> String {
    format!(
        "[Desktop Entry]\nType=Application\nName={APP_NAME}\nComment=Translate selected text with a hotkey\n\
         Exec={} --no-autostart\nIcon=hamzaban\nTerminal=false\nX-GNOME-Autostart-enabled=true\n",
        desktop_exec_quote(exe)
    )
}

/// A path quoted for the `Exec` key of a .desktop file.
fn desktop_exec_quote(path: &str) -> String {
    let mut s = String::from("\"");
    for c in path.chars() {
        match c {
            // Escaped for the quoted argument, then that backslash again for the string value.
            '"' | '`' | '$' => {
                s.push_str("\\\\");
                s.push(c);
            }
            '\\' => s.push_str("\\\\\\\\"),
            '%' => s.push_str("%%"),
            _ => s.push(c),
        }
    }
    s.push('"');
    s
}

// ---- "Set API key…" ----

/// Asks for a provider and a key with zenity or kdialog, then stores it. Blocks: run on a thread.
/// Returns true if a key was stored. Without either program, opens config.toml instead.
pub fn ask_api_key(cfg: &Config) -> bool {
    let targets = config::key_targets(cfg);
    let labels: Vec<String> = targets.iter().map(KeyTarget::label).collect();
    let title = format!("{APP_NAME} — Set API key");
    let (chosen, key) = if has_program("zenity") {
        let mut args = vec!["--list", "--title", &title, "--text", "Choose a translation service:", "--column", "Service", "--height", "320"];
        args.extend(labels.iter().map(String::as_str));
        let Some(choice) = output("zenity", &args) else { return false };
        let Some(target) = targets.iter().zip(&labels).find(|(_, l)| **l == choice).map(|(t, _)| t) else { return false };
        let text = format!("API key for {}:", target.id);
        let key = output("zenity", &["--entry", "--hide-text", "--title", &title, "--text", &text]);
        (target.clone(), key)
    } else if has_program("kdialog") {
        let mut args = vec!["--title", &title, "--combobox", "Choose a translation service:"];
        args.extend(labels.iter().map(String::as_str));
        let Some(choice) = output("kdialog", &args) else { return false };
        let Some(target) = targets.iter().zip(&labels).find(|(_, l)| **l == choice).map(|(t, _)| t) else { return false };
        let text = format!("API key for {}:", target.id);
        let key = output("kdialog", &["--title", &title, "--password", &text]);
        (target.clone(), key)
    } else {
        notify(APP_NAME, "Install zenity or kdialog to enter keys here. Opening the settings file instead.");
        open(&paths::config_file().to_string_lossy());
        return false;
    };
    let Some(key) = key.filter(|k| !k.trim().is_empty()) else { return false };
    match config::store_api_key(&chosen, &key) {
        Ok(()) => true,
        Err(e) => {
            notify(APP_NAME, &e);
            false
        }
    }
}

// ---- Game mode ----

/// The active X11 window, if any (Wayland apps don't show up here).
pub fn active_window(x: &X) -> Window {
    x.get_property_u32(x.root, x.atoms._NET_ACTIVE_WINDOW, AtomEnum::WINDOW).first().copied().unwrap_or(NONE)
}

/// True if the hotkey should be ignored for the active window (fullscreen, or an excluded app).
pub fn should_block(x: &X, cfg: &Config) -> bool {
    let w = active_window(x);
    if w == NONE {
        return false;
    }
    if !cfg.excluded_apps.is_empty() {
        let class = x.get_property_bytes(w, AtomEnum::WM_CLASS.into(), AtomEnum::STRING).unwrap_or_default();
        let names: Vec<String> = class.split(|&b| b == 0).map(|n| String::from_utf8_lossy(n).to_ascii_lowercase()).collect();
        if cfg.excluded_apps.iter().any(|e| {
            let e = e.trim().to_ascii_lowercase();
            !e.is_empty() && names.iter().any(|n| *n == e)
        }) {
            return true;
        }
    }
    cfg.disable_in_fullscreen
        && x.get_property_u32(w, x.atoms._NET_WM_STATE, AtomEnum::ATOM).contains(&x.atoms._NET_WM_STATE_FULLSCREEN)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gvariant_lists() {
        assert_eq!(gvariant_strings("@as []"), Vec::<String>::new());
        assert_eq!(gvariant_strings("['/a/', '/b\\'c/']"), vec!["/a/", "/b'c/"]);
        assert_eq!(gvariant_quote("a\"b"), "\"a\\\"b\"");
    }

    #[test]
    fn exec_quoting() {
        assert_eq!(desktop_exec_quote("/opt/my app/hamzaban"), "\"/opt/my app/hamzaban\"");
        assert_eq!(desktop_exec_quote("/x/$a%"), "\"/x/\\\\$a%%\"");
        assert!(autostart_entry("/usr/bin/hamzaban").contains("Exec=\"/usr/bin/hamzaban\" --no-autostart\n"));
    }
}
