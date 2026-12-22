//! Tray icon and menu (StatusNotifierItem over D-Bus, shown by KDE, most panels, and GNOME with
//! the AppIndicator extension). ksni runs it on a thread of its own; menu clicks go to the main
//! loop as commands.

use std::sync::mpsc::Sender;

use ksni::blocking::{Handle, TrayMethods};
use ksni::menu::{CheckmarkItem, MenuItem, StandardItem, SubMenu};
use ksni::{Icon, OfflineReason, ToolTip};

use super::x11::Waker;
use super::{Command, Msg};

/// The icon in several sizes, as raw ARGB (made by tools/make_icons.py).
const ICON: &[u8] = include_bytes!("../../assets/tray-linux.argb");
const ICON_SIZES: [usize; 3] = [22, 32, 48];

/// What the menu shows.
#[derive(Clone, Default)]
pub struct State {
    pub tooltip: String,
    pub paused: bool,
    pub autostart: bool,
    /// The chain: provider id and whether it is on.
    pub providers: Vec<(String, bool)>,
}

pub struct Tray(Option<Handle<Item>>);

impl Tray {
    /// Never fails: the app also works without a tray (the hotkey and `hamzaban --quit`).
    pub fn new(waker: Waker, channel: Sender<Msg>, state: State) -> Tray {
        let item = Item { waker, channel, state };
        // The panel may start after us.
        match item.assume_sni_available(true).spawn() {
            Ok(handle) => Tray(Some(handle)),
            Err(e) => {
                crate::log_info!("no tray icon: {e}");
                Tray(None)
            }
        }
    }

    pub fn update(&self, state: State) {
        if let Some(handle) = &self.0 {
            handle.update(|item| item.state = state);
        }
    }

    pub fn remove(&self) {
        if let Some(handle) = &self.0 {
            handle.shutdown().wait();
        }
    }
}

struct Item {
    waker: Waker,
    channel: Sender<Msg>,
    state: State,
}

impl Item {
    fn post(&self, command: Command) {
        self.waker.send(&self.channel, Msg::Command(command));
    }

    fn entry(label: &str, command: Command) -> MenuItem<Self> {
        StandardItem { label: label.into(), activate: Box::new(move |item: &mut Self| item.post(command)), ..Default::default() }.into()
    }
}

impl ksni::Tray for Item {
    const MENU_ON_ACTIVATE: bool = true;

    fn id(&self) -> String {
        "hamzaban".into()
    }

    fn title(&self) -> String {
        crate::APP_NAME.into()
    }

    fn icon_name(&self) -> String {
        // Installed by the package; the pixmaps below are used when it isn't found.
        String::new()
    }

    fn icon_pixmap(&self) -> Vec<Icon> {
        icons(self.state.paused)
    }

    fn tool_tip(&self) -> ToolTip {
        ToolTip { title: self.state.tooltip.clone(), ..Default::default() }
    }

    fn watcher_offline(&self, _reason: OfflineReason) -> bool {
        crate::log_info!("the desktop has no tray at the moment");
        true // keep waiting for one
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let mut providers: Vec<MenuItem<Self>> = self
            .state
            .providers
            .iter()
            .enumerate()
            .map(|(i, (id, on))| {
                CheckmarkItem {
                    label: id.replace('_', "__"), // a single underscore marks a mnemonic
                    checked: *on,
                    activate: Box::new(move |item: &mut Self| item.post(Command::ToggleProvider(i))),
                    ..Default::default()
                }
                .into()
            })
            .collect();
        if providers.is_empty() {
            providers.push(StandardItem { label: "(chain is empty)".into(), enabled: false, ..Default::default() }.into());
        }
        vec![
            StandardItem { label: self.state.tooltip.clone(), enabled: false, ..Default::default() }.into(),
            MenuItem::Separator,
            Self::entry(if self.state.paused { "Resume" } else { "Pause" }, Command::TogglePause),
            CheckmarkItem {
                label: "Start with the desktop".into(),
                checked: self.state.autostart,
                activate: Box::new(|item: &mut Self| item.post(Command::ToggleAutostart)),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            SubMenu { label: "Translation providers".into(), submenu: providers, ..Default::default() }.into(),
            Self::entry("Set API key…", Command::SetApiKey),
            MenuItem::Separator,
            Self::entry("Open settings", Command::OpenSettings),
            Self::entry("Reload settings", Command::Reload),
            Self::entry("Open log folder", Command::OpenLogFolder),
            Self::entry("About", Command::About),
            MenuItem::Separator,
            Self::entry("Exit", Command::Quit),
        ]
    }
}

fn icons(paused: bool) -> Vec<Icon> {
    let mut rest = ICON;
    ICON_SIZES
        .iter()
        .map(|&size| {
            let (pixels, tail) = rest.split_at(size * size * 4);
            rest = tail;
            let mut data = pixels.to_vec();
            if paused {
                // Dimmed: 40% of the opacity.
                data.iter_mut().step_by(4).for_each(|a| *a = (*a as u16 * 2 / 5) as u8);
            }
            Icon { width: size as i32, height: size as i32, data }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_file_has_all_sizes() {
        assert_eq!(ICON.len(), ICON_SIZES.iter().map(|s| s * s * 4).sum::<usize>());
        assert_eq!(icons(true).len(), ICON_SIZES.len());
    }
}
