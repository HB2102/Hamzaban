//! XDG desktop portal (D-Bus): the light/dark setting, and global shortcuts on Wayland desktops
//! that offer them (KDE Plasma, Hyprland, GNOME 48+, …).

use std::collections::HashMap;
use std::sync::OnceLock;
use std::time::Duration;

use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::{ObjectPath, OwnedValue, Value};

use crate::hotkey::Hotkey;

const DEST: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const SHORTCUT_ID: &str = "translate";

fn session_bus() -> Option<&'static Connection> {
    static BUS: OnceLock<Option<Connection>> = OnceLock::new();
    BUS.get_or_init(|| Connection::session().ok()).as_ref()
}

/// The portal's `color-scheme` setting: `Some(true)` for dark, `None` if unknown.
pub fn color_scheme_dark() -> Option<bool> {
    let proxy = Proxy::new(session_bus()?, DEST, PATH, "org.freedesktop.portal.Settings").ok()?;
    let value: OwnedValue = proxy.call("ReadOne", &("org.freedesktop.appearance", "color-scheme")).ok()?;
    // 0: no preference, 1: dark, 2: light.
    match value.downcast_ref::<u32>().ok()? {
        1 => Some(true),
        2 => Some(false),
        _ => None,
    }
}

pub enum ShortcutEvent {
    /// The shortcut is bound; the text describes the key the desktop chose.
    Bound(String),
    Pressed,
    Failed(String),
}

/// Registers the hotkey with the GlobalShortcuts portal on a thread of its own and reports
/// through `report`. The desktop may ask the user to confirm, or let them pick another key.
pub fn start_global_shortcut(hk: &Hotkey, report: impl Fn(ShortcutEvent) + Send + 'static) {
    let trigger = super::keys::portal_trigger(hk).unwrap_or_default();
    let spawned = std::thread::Builder::new().name("portal-shortcut".into()).spawn(move || {
        if let Err(e) = run_global_shortcut(&trigger, &report) {
            report(ShortcutEvent::Failed(e));
        }
    });
    if let Err(e) = spawned {
        crate::log_error!("could not start the shortcut thread: {e}");
    }
}

fn run_global_shortcut(trigger: &str, report: &dyn Fn(ShortcutEvent)) -> Result<(), String> {
    let bus = session_bus().ok_or("no D-Bus session bus")?;
    let shortcuts = Proxy::new(bus, DEST, PATH, "org.freedesktop.portal.GlobalShortcuts").map_err(|e| e.to_string())?;
    let version: u32 = shortcuts.get_property("version").map_err(|_| "this desktop has no global shortcuts portal".to_owned())?;
    crate::log_info!("global shortcuts portal version {version}");

    // 1. A session.
    let token = format!("hamzaban{}", std::process::id());
    let mut options: HashMap<&str, Value> = HashMap::new();
    options.insert("handle_token", Value::from(format!("{token}a")));
    options.insert("session_handle_token", Value::from(token.clone()));
    let results = request(bus, &format!("{token}a"), || shortcuts.call_method("CreateSession", &(options,)))?;
    let session = results
        .get("session_handle")
        .and_then(|v| v.downcast_ref::<String>().ok().or_else(|| v.downcast_ref::<ObjectPath>().ok().map(|p| p.to_string())))
        .ok_or("the portal returned no session")?;
    let session_path = ObjectPath::try_from(session.as_str()).map_err(|e| e.to_string())?;

    // 2. The shortcut, with our hotkey as the suggestion.
    let mut props: HashMap<&str, Value> = HashMap::new();
    props.insert("description", Value::from("Translate the selected text"));
    if !trigger.is_empty() {
        props.insert("preferred_trigger", Value::from(trigger));
    }
    let list = vec![(SHORTCUT_ID, props)];
    let mut options: HashMap<&str, Value> = HashMap::new();
    options.insert("handle_token", Value::from(format!("{token}b")));
    let activated = shortcuts.receive_signal("Activated").map_err(|e| e.to_string())?;
    let results = request(bus, &format!("{token}b"), || shortcuts.call_method("BindShortcuts", &(&session_path, list, "", options)))?;
    let described = results
        .get("shortcuts")
        .and_then(|v| {
            let list = v.try_clone().ok()?;
            let list: Vec<(String, HashMap<String, OwnedValue>)> = list.try_into().ok()?;
            list.into_iter()
                .find(|(id, _)| id == SHORTCUT_ID)
                .and_then(|(_, p)| p.get("trigger_description").and_then(|d| d.downcast_ref::<String>().ok()))
        })
        .unwrap_or_default();
    report(ShortcutEvent::Bound(described));

    // 3. Presses, until the bus goes away.
    for signal in activated {
        let Ok((sess, id)) = signal.body().deserialize::<(ObjectPath, &str)>().map(|(s, i)| (s.to_string(), i.to_owned())) else {
            continue;
        };
        if sess == session && id == SHORTCUT_ID {
            report(ShortcutEvent::Pressed);
        }
    }
    Err("the portal connection closed".into())
}

/// Calls a portal method that answers with a `Request.Response` signal, and returns its results.
fn request(
    bus: &Connection,
    token: &str,
    call: impl FnOnce() -> zbus::Result<zbus::Message>,
) -> Result<HashMap<String, OwnedValue>, String> {
    // Subscribe before calling, at the path the portal will use, so the answer can't be missed.
    let sender = bus.unique_name().ok_or("no D-Bus name")?.trim_start_matches(':').replace('.', "_");
    let path = format!("{PATH}/request/{sender}/{token}");
    let req = Proxy::new(bus, DEST, path, "org.freedesktop.portal.Request").map_err(|e| e.to_string())?;
    let mut responses = req.receive_signal("Response").map_err(|e| e.to_string())?;
    call().map_err(|e| e.to_string())?;
    // The desktop may show a dialog first; give the user time.
    let deadline = std::time::Instant::now() + Duration::from_secs(300);
    let signal = loop {
        match responses.next() {
            Some(s) => break s,
            None if std::time::Instant::now() < deadline => continue,
            None => return Err("no answer from the portal".into()),
        }
    };
    let (code, results): (u32, HashMap<String, OwnedValue>) = signal.body().deserialize().map_err(|e| e.to_string())?;
    match code {
        0 => Ok(results),
        1 => Err("the shortcut was declined".into()),
        _ => Err("the portal could not set the shortcut".into()),
    }
}
