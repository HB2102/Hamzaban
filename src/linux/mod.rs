//! The Linux app: one thread runs an X11 event loop (also under XWayland in a Wayland session),
//! and sleeps until an X event or a message from another thread (translation result, tray
//! menu, timer, portal shortcut) arrives.

mod desktop;
mod keys;
mod popup;
mod portal;
mod selection;
mod tray;
mod x11;

use std::collections::HashMap;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::Duration;

use x11rb::connection::Connection;
use x11rb::protocol::xproto::*;
use x11rb::protocol::Event;
use x11rb::NONE;

use crate::config::{self, Config};
use crate::detect;
use crate::hotkey::{self, Hotkey};
use crate::translate::{self, ChainFailure, Engine, Outcome};
use crate::view::{Body, Content, Style};
use crate::{log_error, log_info, paths, secrets, APP_NAME, VERSION};
use desktop::{Desktop, Session};
use popup::{Action, Bubble, BubblePlace, Fonts, Popup};
use portal::ShortcutEvent;
use x11::{Keymap, Waker, X};

/// Commands from the tray menu, and from `hamzaban --show` etc. through the X server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Show,
    TogglePause,
    Reload,
    OpenSettings,
    SetApiKey,
    OpenLogFolder,
    ToggleAutostart,
    About,
    Quit,
    ToggleProvider(usize),
}

impl Command {
    fn code(self) -> u32 {
        match self {
            Command::Show => 1,
            Command::TogglePause => 2,
            Command::Reload => 3,
            Command::OpenSettings => 4,
            Command::SetApiKey => 5,
            Command::OpenLogFolder => 6,
            Command::ToggleAutostart => 7,
            Command::About => 8,
            Command::Quit => 9,
            Command::ToggleProvider(i) => 1000 + i as u32,
        }
    }

    fn from_code(code: u32) -> Option<Command> {
        Some(match code {
            1 => Command::Show,
            2 => Command::TogglePause,
            3 => Command::Reload,
            4 => Command::OpenSettings,
            5 => Command::SetApiKey,
            6 => Command::OpenLogFolder,
            7 => Command::ToggleAutostart,
            8 => Command::About,
            9 => Command::Quit,
            c if (1000..2000).contains(&c) => Command::ToggleProvider((c - 1000) as usize),
            _ => return None,
        })
    }
}

pub enum Msg {
    Command(Command),
    Done(u64, Result<Outcome, ChainFailure>),
    Shortcut(ShortcutEvent),
    Timer(Timer, u64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Timer {
    Anim,
    AutoClose,
    Tooltip,
    HintClose,
    Paste,
    Restore,
}

const USAGE: &str = "\
Usage: hamzaban [option]

  (no option)       start Hamzaban (tray icon + hotkey)
  --show            translate the selected text now (bind this to a key on Wayland)
  --pause           pause or resume the hotkey
  --reload          reload the settings
  --settings        open the settings file
  --quit            stop the running Hamzaban
  --translate TEXT [--provider ID]
                    translate TEXT in the terminal (for testing services)
  --no-autostart    don't turn on \"Start with the desktop\" on the first run
  --version, --help
";

pub fn main() -> i32 {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let first = args.first().map(String::as_str);
    match first {
        Some("--translate") => {
            crate::logger::init();
            return crate::cli::run(&args[1..]);
        }
        Some("--help" | "-h") => {
            print!("{USAGE}");
            return 0;
        }
        Some("--version" | "-V") => {
            println!("{APP_NAME} {VERSION}");
            return 0;
        }
        _ => {}
    }
    crate::logger::init();
    let remote = match first {
        Some("--show") => Some(Command::Show),
        Some("--pause") => Some(Command::TogglePause),
        Some("--reload") => Some(Command::Reload),
        Some("--settings") => Some(Command::OpenSettings),
        Some("--quit") => Some(Command::Quit),
        Some("--no-autostart") | None => None,
        Some(other) => {
            eprintln!("unknown option {other:?}\n\n{USAGE}");
            return 2;
        }
    };

    let x = match X::connect() {
        Ok(x) => x,
        Err(e) => {
            log_error!("{e}");
            eprintln!("{APP_NAME}: {e}");
            return 1;
        }
    };
    if let Some(command) = remote {
        let running = x.running_instance();
        if running != NONE {
            x11::post(&x.conn, running, x.atoms.HAMZABAN_WAKE, command.code());
            return 0;
        }
        if command != Command::Show {
            eprintln!("{APP_NAME} is not running.");
            return 1;
        }
        // --show without a running app (e.g. the GNOME shortcut after a crash): start it.
    }
    match x.acquire_single_instance() {
        Ok(true) => {}
        Ok(false) => return 0, // already running
        Err(e) => {
            log_error!("single instance check failed: {e}");
            return 1;
        }
    }
    let autostart = !args.iter().any(|a| a == "--no-autostart");
    match App::new(x, autostart) {
        Ok(mut app) => {
            if remote == Some(Command::Show) {
                app.command(Command::Show);
            }
            app.run()
        }
        Err(e) => {
            log_error!("could not start: {e}");
            1
        }
    }
}

/// How the hotkey reaches us.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum HotkeyMode {
    /// X11: a key grab on the root window.
    Grab,
    /// GNOME on Wayland: a custom shortcut that runs `hamzaban --show`.
    Gnome,
    /// Other Wayland desktops: the GlobalShortcuts portal.
    Portal,
}

struct App {
    x: X,
    keymap: Keymap,
    session: Session,
    waker: Waker,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    config: Config,
    engine: Arc<Engine>,
    hotkey: Hotkey,
    mode: HotkeyMode,
    grab: Option<keys::Grab>,
    warned_hotkey: bool,
    paused: bool,
    next_request: u64,
    popup: Option<Popup>,
    hint: Option<Bubble>,
    fonts: Option<Fonts>,
    clipboard: Option<selection::Owned>,
    /// The clipboard text before Replace, put back afterwards.
    restore: Option<Option<String>>,
    pending_paste: Option<String>,
    return_to: Window,
    tray: tray::Tray,
    timers: HashMap<Timer, u64>,
    timer_gen: u64,
    quit: bool,
}

impl App {
    fn new(x: X, first_run_autostart: bool) -> Result<App, x11::Error> {
        let session = Session::detect();
        let loaded = config::load();
        if let Some(e) = &loaded.error {
            log_error!("{e}");
        }
        let config = loaded.config;
        if loaded.first_run && first_run_autostart {
            if let Err(e) = desktop::set_autostart(true) {
                log_error!("could not turn on autostart: {e}");
            }
        }
        let keymap = Keymap::load(&x)?;
        let waker = Waker::new(&x)?;
        let (tx, rx) = channel();
        let hotkey = parse_hotkey(&config);
        let mode = match (session.wayland, session.desktop) {
            (false, _) => HotkeyMode::Grab,
            (true, Desktop::Gnome) => HotkeyMode::Gnome,
            (true, _) => HotkeyMode::Portal,
        };
        let engine = build_engine(&config);
        let tray = tray::Tray::new(waker.clone(), tx.clone(), tray::State::default());
        let mut app = App {
            x,
            keymap,
            session,
            waker,
            tx,
            rx,
            engine,
            hotkey,
            mode,
            grab: None,
            warned_hotkey: false,
            paused: false,
            next_request: 0,
            popup: None,
            hint: None,
            fonts: None,
            clipboard: None,
            restore: None,
            pending_paste: None,
            return_to: NONE,
            tray,
            timers: HashMap::new(),
            timer_gen: 0,
            quit: false,
            config,
        };
        log_info!("{APP_NAME} {VERSION} started on {}, hotkey {} via {:?}", session.describe(), app.hotkey.display(), mode);
        app.setup_hotkey();
        app.update_tray();
        if loaded.first_run {
            desktop::notify(APP_NAME, &format!("{APP_NAME} is running. Select text anywhere and press {}.", app.hotkey.display()));
        }
        Ok(app)
    }

    fn run(&mut self) -> i32 {
        while !self.quit {
            let event = match self.x.next_event() {
                Ok(e) => e,
                Err(e) => {
                    log_error!("lost the X server connection: {e}");
                    break;
                }
            };
            self.on_event(event);
        }
        self.shutdown();
        0
    }

    fn shutdown(&mut self) {
        self.close_popup();
        self.close_hint();
        if self.mode == HotkeyMode::Gnome {
            desktop::gnome_remove_shortcut();
        }
        if let Some(g) = self.grab.take() {
            keys::ungrab(&self.x, &g);
        }
        self.tray.remove();
        log_info!("exit");
    }

    fn on_event(&mut self, event: Event) {
        if crate::logger::debug_enabled() {
            if let Some(w) = event_window(&event) {
                crate::log_debug!("event {} for {w:#x}", event_name(&event));
            }
        }
        match &event {
            Event::KeyPress(e) if e.event == self.x.root => {
                if let Some(g) = &self.grab {
                    if popup::is_hotkey_event(e, g.keycode, g.mods) {
                        self.on_hotkey(e.time);
                    }
                }
                return;
            }
            Event::SelectionRequest(e) => {
                selection::answer(&self.x, self.clipboard.as_ref(), e);
                return;
            }
            Event::SelectionClear(e) if e.selection == self.x.atoms.CLIPBOARD => {
                self.clipboard = None;
                return;
            }
            Event::ClientMessage(e) if e.window == self.x.window && e.type_ == self.x.atoms.HAMZABAN_WAKE => {
                match e.data.as_data32()[0] {
                    0 => self.drain(),
                    code => {
                        if let Some(c) = Command::from_code(code) {
                            self.command(c);
                        }
                    }
                }
                return;
            }
            Event::MappingNotify(e) if e.request != Mapping::POINTER => {
                crate::log_debug!("keyboard mapping changed");
                if let Ok(k) = Keymap::load(&self.x) {
                    self.keymap = k;
                }
                // Grab again only if the hotkey moved to another key: in between, a press
                // would be lost (XWayland changes the mapping on the first simulated key).
                let moved = self.grab.as_ref().is_some_and(|g| {
                    keys::keysym(self.hotkey.vk).and_then(|s| self.keymap.keycode(s)) != Some(g.keycode)
                });
                if moved {
                    if let Some(g) = self.grab.take() {
                        keys::ungrab(&self.x, &g);
                    }
                }
                self.sync_grab();
                return;
            }
            Event::Error(e) => {
                // Usually a window that went away while we talked to it.
                log_info!("X error {:?} (request {})", e.error_kind, e.major_opcode);
                return;
            }
            _ => {}
        }
        if let Some(hint) = &self.hint {
            if let Event::Expose(e) = &event {
                if e.window == hint.window() {
                    hint.redraw(&self.x);
                    return;
                }
            }
        }
        let action = match (&mut self.popup, &mut self.fonts) {
            (Some(p), Some(fonts)) if event_window(&event).is_some_and(|w| p.owns(w)) => p.handle(&self.x, fonts, &self.keymap, &event),
            _ => Action::None,
        };
        self.perform(action);
    }

    fn drain(&mut self) {
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                Msg::Command(c) => self.command(c),
                Msg::Done(id, result) => self.on_translation_done(id, result),
                Msg::Shortcut(ShortcutEvent::Pressed) => {
                    let t = self.x.server_time();
                    self.on_hotkey(t);
                }
                Msg::Shortcut(ShortcutEvent::Bound(key)) => {
                    log_info!("global shortcut registered{}", if key.is_empty() { String::new() } else { format!(": {key}") });
                }
                Msg::Shortcut(ShortcutEvent::Failed(e)) => {
                    log_error!("global shortcut: {e}");
                    desktop::notify(
                        &format!("{APP_NAME}: no global hotkey"),
                        &format!("{e}. Add a keyboard shortcut in your desktop's settings that runs:  hamzaban --show"),
                    );
                }
                Msg::Timer(t, gen) => {
                    if self.timers.get(&t) == Some(&gen) {
                        self.timers.remove(&t);
                        self.on_timer(t);
                    }
                }
            }
        }
    }

    // ---- Timers: a sleeping thread per timer; a newer one of the same kind replaces it. ----

    fn after(&mut self, ms: u64, t: Timer) {
        self.timer_gen += 1;
        let gen = self.timer_gen;
        self.timers.insert(t, gen);
        let (waker, tx) = (self.waker.clone(), self.tx.clone());
        let spawned = std::thread::Builder::new().name("timer".into()).spawn(move || {
            std::thread::sleep(Duration::from_millis(ms));
            waker.send(&tx, Msg::Timer(t, gen));
        });
        if spawned.is_err() {
            self.timers.remove(&t);
        }
    }

    fn cancel(&mut self, t: Timer) {
        self.timers.remove(&t);
    }

    fn on_timer(&mut self, t: Timer) {
        match t {
            Timer::Anim => {
                if let (Some(p), Some(f)) = (&mut self.popup, &mut self.fonts) {
                    if p.is_loading() {
                        p.tick(&self.x, f);
                        self.after(160, Timer::Anim);
                    }
                }
            }
            Timer::AutoClose => self.close_popup(),
            Timer::Tooltip => {
                if let (Some(p), Some(f)) = (&mut self.popup, &mut self.fonts) {
                    p.show_tooltip(&self.x, f);
                }
            }
            Timer::HintClose => self.close_hint(),
            Timer::Paste => {
                if let Some(text) = self.pending_paste.take() {
                    self.paste(text);
                }
            }
            Timer::Restore => {
                if let Some(previous) = self.restore.take() {
                    if let Some(text) = previous {
                        self.clipboard = selection::own_clipboard(&self.x, text);
                    }
                }
            }
        }
    }

    // ---- The hotkey ----

    fn on_hotkey(&mut self, time: Timestamp) {
        crate::log_debug!("hotkey (popup open: {})", self.popup.is_some());
        // The hotkey again closes the popup.
        if self.popup.is_some() {
            self.close_popup();
            return;
        }
        self.close_hint();
        if self.paused {
            return;
        }
        let cfg = self.config.clone();
        if desktop::should_block(&self.x, &cfg) {
            return;
        }
        let style = style_for(&cfg);
        // The popup opens at the pointer, as on Windows. Under Wayland the pointer has to be
        // found first; if that fails, the popup is centered.
        let anchor = if self.session.wayland {
            let found = self.x.probe_pointer(Duration::from_millis(150));
            crate::log_debug!("pointer under Wayland: {}", if found.is_some() { "found" } else { "unknown, centering" });
            found
        } else {
            self.x.pointer()
        };

        let selected = self.read_selection();
        crate::log_debug!("selection: {} characters", selected.as_ref().map_or(0, |t| t.chars().count()));
        let Some(text) = selected.filter(|t| !t.trim().is_empty()) else {
            if cfg.show_empty_hint {
                self.hint("Nothing selected", anchor, &style, 1000);
            }
            return;
        };
        let text = text.trim();
        let mut truncated_to = None;
        let text: String = if text.chars().count() > cfg.max_chars {
            truncated_to = Some(cfg.max_chars);
            text.chars().take(cfg.max_chars).collect()
        } else {
            text.to_owned()
        };
        let Some(source) = detect::detect(&text) else {
            self.hint("Nothing to translate", anchor, &style, 1200);
            return;
        };
        let target = detect::target_for(source);

        self.next_request += 1;
        let id = self.next_request;
        self.return_to = desktop::active_window(&self.x);
        let content = Content {
            request_id: id,
            source_label: source.label(),
            source,
            target,
            provider: None,
            body: Body::Loading,
            original: text.clone(),
            truncated_to,
        };
        let fonts = self.fonts.get_or_insert_with(|| Fonts::load(&style.font));
        let auto_close = style.auto_close_seconds;
        match Popup::open(&self.x, fonts, content, style, anchor, !self.session.wayland, time) {
            Ok(p) => self.popup = Some(p),
            Err(e) => {
                log_error!("could not open the popup: {e}");
                return;
            }
        }
        self.after(160, Timer::Anim);
        if auto_close > 0 {
            self.after(auto_close * 1000, Timer::AutoClose);
        }

        let engine = self.engine.clone();
        let (waker, tx) = (self.waker.clone(), self.tx.clone());
        let spawned = std::thread::Builder::new().name("translate".into()).spawn(move || {
            let result = engine.translate(&text, source, target);
            waker.send(&tx, Msg::Done(id, result));
        });
        if let Err(e) = spawned {
            log_error!("could not start the translation thread: {e}");
            self.on_translation_done(id, Err(ChainFailure { message: "Could not start the translation", errors: Vec::new() }));
        }
    }

    /// The selected text: PRIMARY, from `wl-paste` first on Wayland desktops whose selections
    /// XWayland may not see (not GNOME: there it would flash a window).
    fn read_selection(&self) -> Option<String> {
        let wl = self.session.wayland && desktop::has_program("wl-paste");
        if wl && self.session.desktop != Desktop::Gnome {
            if let Some(t) = selection::read_wayland_primary() {
                return Some(t);
            }
        }
        selection::read(&self.x, AtomEnum::PRIMARY.into())
    }

    fn on_translation_done(&mut self, id: u64, result: Result<Outcome, ChainFailure>) {
        let (label, provider, body) = match result {
            Ok(out) => {
                for (pid, e) in &out.failures {
                    log_error!("provider {pid} failed: {e}");
                }
                let label = out.translation.detected.as_deref().map(str::to_ascii_uppercase);
                (label, Some(out.provider_name), Body::Text(out.translation.text))
            }
            Err(fail) => {
                for (pid, e) in &fail.errors {
                    log_error!("provider {pid} failed: {e}");
                }
                log_error!("translation failed: {}", fail.message);
                (None, None, Body::Error(fail.message.to_owned()))
            }
        };
        if let (Some(p), Some(f)) = (&mut self.popup, &mut self.fonts) {
            if p.content.request_id == id {
                p.set_result(&self.x, f, label, provider, body);
                self.cancel(Timer::Anim);
            }
        }
    }

    fn perform(&mut self, action: Action) {
        match action {
            Action::None => {}
            Action::Close => self.close_popup(),
            Action::HoverChanged => self.after(500, Timer::Tooltip),
            Action::Copy(text) => {
                self.copy(text);
                self.close_popup();
            }
            Action::Open(url) => {
                self.close_popup();
                desktop::open(&url);
            }
            Action::Replace(text) => {
                let style = style_for(&self.config);
                self.close_popup();
                if self.session.wayland {
                    // XTest only reaches X11 apps; on Wayland the user pastes.
                    self.copy(text);
                    self.hint("Copied — press Ctrl+V to paste", None, &style, 2000);
                } else {
                    self.start_replace(text);
                }
            }
        }
    }

    fn copy(&mut self, text: String) {
        self.clipboard = selection::own_clipboard(&self.x, text);
        if self.clipboard.is_none() {
            log_error!("copy: could not take the clipboard");
        }
    }

    /// Replace on X11: put the translation on the clipboard, give focus back, press Ctrl+V,
    /// then put the old clipboard text back.
    fn start_replace(&mut self, text: String) {
        let previous = match &self.clipboard {
            Some(_) => None, // ours: nothing worth restoring
            None => selection::read(&self.x, self.x.atoms.CLIPBOARD),
        };
        self.copy(text.clone());
        if self.clipboard.is_none() {
            return;
        }
        self.restore = Some(previous);
        if self.return_to != NONE {
            let a = &self.x.atoms;
            let msg = ClientMessageEvent::new(32, self.return_to, a._NET_ACTIVE_WINDOW, [2, x11rb::CURRENT_TIME, 0, 0, 0]);
            let _ = self.x.conn.send_event(false, self.x.root, EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY, msg);
            let _ = self.x.conn.flush();
        }
        self.pending_paste = Some(text);
        self.after(120, Timer::Paste);
    }

    fn paste(&mut self, _text: String) {
        keys::wait_modifiers_released(&self.x, Duration::from_millis(800));
        if !keys::tap(&self.x, &self.keymap, &[keys::XK_CONTROL_L], keys::XK_V) {
            log_error!("replace: could not press Ctrl+V (XTest)");
        }
        // Give the app time to ask for the clipboard before the old text comes back.
        self.after(800, Timer::Restore);
    }

    fn hint(&mut self, text: &str, anchor: Option<(i32, i32)>, style: &Style, ms: u64) {
        self.close_hint();
        let fonts = self.fonts.get_or_insert_with(|| Fonts::load(&style.font));
        match Bubble::show(&self.x, fonts, text, style, BubblePlace::Near(anchor)) {
            Ok(b) => {
                self.hint = Some(b);
                self.after(ms, Timer::HintClose);
            }
            Err(e) => log_error!("could not show a hint: {e}"),
        }
    }

    fn close_popup(&mut self) {
        if let Some(p) = self.popup.take() {
            crate::log_debug!("popup closed");
            p.destroy(&self.x);
        }
        for t in [Timer::Anim, Timer::AutoClose, Timer::Tooltip] {
            self.cancel(t);
        }
        self.release_fonts();
    }

    fn close_hint(&mut self) {
        if let Some(h) = self.hint.take() {
            h.destroy(&self.x);
        }
        self.cancel(Timer::HintClose);
        self.release_fonts();
    }

    /// The fonts take a few MB; they are loaded again for the next popup.
    fn release_fonts(&mut self) {
        if self.popup.is_none() && self.hint.is_none() {
            self.fonts = None;
        }
    }

    // ---- Hotkey registration ----

    fn setup_hotkey(&mut self) {
        match self.mode {
            HotkeyMode::Grab => self.sync_grab(),
            HotkeyMode::Gnome => {
                if !desktop::gnome_add_shortcut(&self.hotkey) {
                    log_error!("could not add the GNOME shortcut");
                    desktop::notify(
                        &format!("{APP_NAME}: no hotkey"),
                        "Could not add the keyboard shortcut. In Settings → Keyboard → Custom Shortcuts, add one that runs:  hamzaban --show",
                    );
                }
            }
            HotkeyMode::Portal => {
                let (waker, tx) = (self.waker.clone(), self.tx.clone());
                portal::start_global_shortcut(&self.hotkey, move |event| waker.send(&tx, Msg::Shortcut(event)));
            }
        }
    }

    /// X11: the grab is held only while not paused.
    fn sync_grab(&mut self) {
        if self.mode != HotkeyMode::Grab {
            return;
        }
        let want = !self.paused;
        if want && self.grab.is_none() {
            match keys::grab(&self.x, &self.keymap, &self.hotkey) {
                Ok(g) => {
                    self.grab = Some(g);
                    self.warned_hotkey = false;
                }
                Err(e) => {
                    log_error!("hotkey: {e}");
                    if !self.warned_hotkey {
                        self.warned_hotkey = true;
                        desktop::notify(&format!("{APP_NAME}: hotkey not available"), &format!("{e}. Choose another hotkey in the settings."));
                    }
                }
            }
        } else if !want {
            if let Some(g) = self.grab.take() {
                keys::ungrab(&self.x, &g);
            }
        }
    }

    // ---- Commands ----

    fn command(&mut self, c: Command) {
        match c {
            Command::Show => {
                let t = self.x.server_time();
                self.on_hotkey(t);
            }
            Command::TogglePause => {
                self.paused = !self.paused;
                self.sync_grab();
                self.update_tray();
            }
            Command::Reload => self.reload_settings(),
            Command::OpenSettings => {
                let path = paths::config_file();
                if !path.exists() {
                    let _ = config::load();
                }
                desktop::open(&path.to_string_lossy());
            }
            Command::SetApiKey => {
                let (cfg, waker, tx) = (self.config.clone(), self.waker.clone(), self.tx.clone());
                let _ = std::thread::Builder::new().name("api-key".into()).spawn(move || {
                    if desktop::ask_api_key(&cfg) {
                        waker.send(&tx, Msg::Command(Command::Reload));
                    }
                });
            }
            Command::OpenLogFolder => desktop::open(&paths::log_dir().to_string_lossy()),
            Command::ToggleAutostart => {
                if let Err(e) = desktop::set_autostart(!desktop::autostart_enabled()) {
                    log_error!("autostart: {e}");
                }
                self.update_tray();
            }
            Command::About => desktop::notify(
                &format!("{APP_NAME} {VERSION}"),
                &format!("Select text, press {}, read the translation.\n{}", self.hotkey.display(), crate::REPO_URL),
            ),
            Command::Quit => self.quit = true,
            Command::ToggleProvider(i) => match config::toggle_provider(&self.config, i) {
                Some(Ok(())) => self.reload_settings(),
                Some(Err(e)) => log_error!("could not update config.toml: {e}"),
                None => {}
            },
        }
    }

    fn reload_settings(&mut self) {
        let loaded = config::load();
        if let Some(e) = &loaded.error {
            log_error!("{e}");
        }
        let cfg = loaded.config;
        let hk = parse_hotkey(&cfg);
        self.engine = build_engine(&cfg);
        self.config = cfg;
        if hk != self.hotkey {
            self.hotkey = hk;
            match self.mode {
                HotkeyMode::Grab => {
                    if let Some(g) = self.grab.take() {
                        keys::ungrab(&self.x, &g);
                    }
                    self.warned_hotkey = false;
                    self.sync_grab();
                }
                HotkeyMode::Gnome => {
                    desktop::gnome_add_shortcut(&self.hotkey);
                }
                HotkeyMode::Portal => log_info!("the hotkey changed; change it in the desktop's shortcut settings too"),
            }
        }
        self.update_tray();
        log_info!("settings reloaded");
    }

    fn update_tray(&self) {
        let tooltip = if self.paused { format!("{APP_NAME} — Paused") } else { format!("{APP_NAME} — {}", self.hotkey.display()) };
        let providers = self.config.chain.iter().map(|id| (id.clone(), self.config.is_enabled(id))).collect();
        self.tray.update(tray::State { tooltip, paused: self.paused, autostart: desktop::autostart_enabled(), providers });
    }
}

fn event_name(e: &Event) -> &'static str {
    match e {
        Event::Expose(_) => "Expose",
        Event::MapNotify(_) => "MapNotify",
        Event::FocusIn(_) => "FocusIn",
        Event::FocusOut(_) => "FocusOut",
        Event::ClientMessage(_) => "ClientMessage",
        Event::MotionNotify(_) => "Motion",
        Event::LeaveNotify(_) => "Leave",
        Event::ButtonPress(_) => "ButtonPress",
        Event::ButtonRelease(_) => "ButtonRelease",
        Event::KeyPress(_) => "KeyPress",
        _ => "other",
    }
}

fn event_window(e: &Event) -> Option<Window> {
    Some(match e {
        Event::Expose(e) => e.window,
        Event::MapNotify(e) => e.window,
        Event::FocusIn(e) => e.event,
        Event::FocusOut(e) => e.event,
        Event::ClientMessage(e) => e.window,
        Event::MotionNotify(e) => e.event,
        Event::LeaveNotify(e) => e.event,
        Event::ButtonPress(e) => e.event,
        Event::ButtonRelease(e) => e.event,
        Event::KeyPress(e) => e.event,
        _ => return None,
    })
}

fn style_for(cfg: &Config) -> Style {
    let dark = match cfg.theme.to_ascii_lowercase().as_str() {
        "dark" => true,
        "light" => false,
        _ => desktop::prefers_dark(),
    };
    Style {
        font: if cfg.font.trim().is_empty() { config::DEFAULT_FONT.into() } else { cfg.font.clone() },
        font_size: cfg.font_size,
        dark,
        show_original: cfg.show_original,
        auto_close_seconds: cfg.auto_close_seconds,
    }
}

fn parse_hotkey(cfg: &Config) -> Hotkey {
    Hotkey::parse(&cfg.hotkey).unwrap_or_else(|e| {
        log_error!("{e}; using {}", hotkey::DEFAULT_HOTKEY);
        Hotkey::parse(hotkey::DEFAULT_HOTKEY).expect("default hotkey is valid")
    })
}

fn build_engine(cfg: &Config) -> Arc<Engine> {
    let secrets = secrets::Secrets::load();
    let (engine, warnings) = translate::build_engine(cfg, &|id| config::resolve_key(cfg, &secrets, id));
    for w in warnings {
        log_info!("{w}");
    }
    Arc::new(engine)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_codes_round_trip() {
        for c in [Command::Show, Command::TogglePause, Command::Quit, Command::ToggleProvider(3)] {
            assert_eq!(Command::from_code(c.code()), Some(c));
        }
        assert_eq!(Command::from_code(0), None);
    }
}
