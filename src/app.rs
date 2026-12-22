//! The application: a hidden main window that owns the hotkey, the tray icon and the game-mode
//! hook, and a Win32 message loop that sleeps until something happens.

use std::cell::RefCell;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::Arc;

use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::config::{self, Config};
use crate::detect;
use crate::hotkey::{self, Hotkey};
use crate::popup::{self, Body, Content, Style};
use crate::selection::{self, Capture};
use crate::translate::{self, ChainFailure, Engine, Outcome};
use crate::{autostart, dialog, gamemode, secrets, tray, winutil};

pub const WM_APP_RESULT: u32 = WM_APP + 1;
pub const WM_APP_TRAY: u32 = WM_APP + 2;

const CLASS_NAME: PCWSTR = w!("HamzabanMain");

static MAIN_HWND: AtomicIsize = AtomicIsize::new(0);

/// The hidden main window (clipboard owner, tray/hotkey target).
pub fn main_hwnd() -> HWND {
    HWND(MAIN_HWND.load(Ordering::Relaxed) as *mut _)
}

struct App {
    hwnd: HWND,
    config: Config,
    engine: Arc<Engine>,
    hotkey: Hotkey,
    registered: bool,
    paused: bool,
    blocked_by_game: bool,
    warned_hotkey_taken: bool,
    next_request: u64,
    taskbar_created: u32,
    tray: tray::Tray,
    hook: Option<gamemode::Hook>,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Runs `f` with the app state. Never hold this across calls that may dispatch messages.
fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|a| a.try_borrow_mut().ok().and_then(|mut a| a.as_mut().map(f)))
}

pub fn hotkey() -> Option<Hotkey> {
    with_app(|a| a.hotkey)
}

fn style_for(cfg: &Config) -> Style {
    let dark = match cfg.theme.to_ascii_lowercase().as_str() {
        "dark" => true,
        "light" => false,
        _ => winutil::apps_use_dark_theme(),
    };
    Style {
        font: if cfg.font.trim().is_empty() { "Segoe UI".into() } else { cfg.font.clone() },
        font_size: cfg.font_size,
        dark,
        show_original: cfg.show_original,
        auto_close_seconds: cfg.auto_close_seconds,
    }
}

fn parse_hotkey(cfg: &Config) -> Hotkey {
    Hotkey::parse(&cfg.hotkey).unwrap_or_else(|e| {
        crate::log_error!("{e}; using {}", hotkey::DEFAULT_HOTKEY);
        Hotkey::parse(hotkey::DEFAULT_HOTKEY).expect("default hotkey is valid")
    })
}

fn build_engine(cfg: &Config) -> Arc<Engine> {
    let secrets = secrets::Secrets::load();
    let (engine, warnings) = translate::build_engine(cfg, &|id| config::resolve_key(cfg, &secrets, id));
    for w in warnings {
        crate::log_info!("{w}");
    }
    Arc::new(engine)
}

/// Starts the app and runs the message loop until Exit.
/// Runs the tray app until Exit. `first_run_autostart`: turn on "Start with Windows" when the
/// config is created for the first time (off for `--no-autostart`, used by the installer, which
/// asks about it itself).
pub fn run(first_run_autostart: bool) -> i32 {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    let loaded = config::load();
    if let Some(e) = &loaded.error {
        crate::log_error!("{e}");
    }
    let config = loaded.config;

    let hwnd = match create_main_window() {
        Ok(h) => h,
        Err(e) => {
            crate::log_error!("could not create the main window: {e}");
            return 1;
        }
    };
    MAIN_HWND.store(hwnd.0 as isize, Ordering::Relaxed);

    if loaded.first_run && first_run_autostart {
        if let Err(e) = autostart::set_enabled(true) {
            crate::log_error!("could not enable start with Windows: {e}");
        }
    }

    let hotkey = parse_hotkey(&config);
    let engine = build_engine(&config);
    let taskbar_created = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
    let tray = tray::Tray::new(hwnd);
    let app = App {
        hwnd,
        config,
        engine,
        hotkey,
        registered: false,
        paused: false,
        blocked_by_game: false,
        warned_hotkey_taken: false,
        next_request: 0,
        taskbar_created,
        tray,
        hook: gamemode::Hook::install(),
    };
    APP.with(|a| *a.borrow_mut() = Some(app));

    with_app(|a| {
        a.tray.add(&tooltip(a));
        a.blocked_by_game = gamemode::should_block(unsafe { GetForegroundWindow() }, &a.config);
    });
    sync_hotkey();
    crate::log_info!("started ({} {})", crate::APP_NAME, crate::VERSION);
    winutil::trim_working_set();

    // The message loop: GetMessage blocks, so the process uses no CPU while idle.
    let mut msg = MSG::default();
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            if dialog::handle_dialog_message(&msg) {
                continue;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    0
}

fn create_main_window() -> windows::core::Result<HWND> {
    unsafe {
        let instance = GetModuleHandleW(None)?;
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: instance.into(),
            lpszClassName: CLASS_NAME,
            ..Default::default()
        };
        RegisterClassExW(&wc);
        // A normal (never shown) top-level window rather than a message-only one, so it receives
        // broadcasts like "TaskbarCreated" and WM_DISPLAYCHANGE.
        CreateWindowExW(
            WS_EX_TOOLWINDOW,
            CLASS_NAME,
            &HSTRING::from(crate::APP_NAME),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance.into()),
            None,
        )
    }
}

fn tooltip(a: &App) -> String {
    if a.paused {
        format!("{} — Paused", crate::APP_NAME)
    } else {
        format!("{} — {}", crate::APP_NAME, a.hotkey.display())
    }
}

/// Registers or unregisters the hotkey so that it is active only when not paused and no
/// fullscreen game / excluded app is in front.
fn sync_hotkey() {
    let warn = with_app(|a| {
        let want = !a.paused && !a.blocked_by_game;
        if want && !a.registered {
            match hotkey::register(a.hwnd, &a.hotkey) {
                Ok(()) => a.registered = true,
                Err(e) => {
                    crate::log_error!("could not register hotkey {}: {e}", a.hotkey.display());
                    if !a.warned_hotkey_taken {
                        a.warned_hotkey_taken = true;
                        return Some(a.hotkey.display());
                    }
                }
            }
        } else if !want && a.registered {
            hotkey::unregister(a.hwnd);
            a.registered = false;
        }
        None
    })
    .flatten();
    if let Some(hk) = warn {
        with_app(|a| {
            a.tray.balloon(
                "Hotkey unavailable",
                &format!("{hk} is already used by another application. Choose a different hotkey in Open settings, then Reload settings."),
            )
        });
    }
}

/// Called by the game-mode hook when the foreground window changes (and on display changes).
pub fn on_foreground_changed(fg: HWND) {
    if gamemode::is_own_window(fg) {
        return;
    }
    let changed = with_app(|a| {
        let blocked = gamemode::should_block(fg, &a.config);
        let changed = blocked != a.blocked_by_game;
        a.blocked_by_game = blocked;
        changed
    });
    if changed == Some(true) {
        sync_hotkey();
    }
}

fn hint(message: &str, anchor: POINT, seconds: f32) {
    if let Some(style) = with_app(|a| style_for(&a.config)) {
        popup::show_hint(message, style, anchor, seconds);
    }
}

fn on_hotkey() {
    // 1. Toggle: the hotkey again closes the popup.
    if popup::is_main_open() {
        popup::close(true);
        return;
    }
    popup::close(false);

    let fg = unsafe { GetForegroundWindow() };
    let Some((hk, cfg_snapshot)) = with_app(|a| (a.hotkey, (a.config.clone(), style_for(&a.config)))) else {
        return;
    };
    let (cfg, style) = cfg_snapshot;

    // Safety net for game mode: a fullscreen app came up without a foreground change.
    if gamemode::should_block(fg, &cfg) {
        with_app(|a| a.blocked_by_game = true);
        sync_hotkey();
        crate::input::replay_key(&hk);
        return;
    }

    let mut cursor = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut cursor);
    }

    // 2–5. Copy the selection with a simulated Ctrl+C and restore the clipboard.
    let text = match selection::capture(main_hwnd(), &hk, fg) {
        Capture::Text(t) => t,
        Capture::Nothing => {
            if cfg.show_empty_hint {
                hint("Nothing selected", cursor, 1.0);
            }
            return;
        }
        Capture::Elevated => {
            hint("Can't read selection from an admin window", cursor, 2.5);
            return;
        }
        Capture::Busy => {
            hint("The clipboard is busy — try again", cursor, 1.5);
            return;
        }
    };

    // 6–7. Trim and limit the length.
    let text = text.trim();
    let mut truncated_to = None;
    let text: String = if text.chars().count() > cfg.max_chars {
        truncated_to = Some(cfg.max_chars);
        text.chars().take(cfg.max_chars).collect()
    } else {
        text.to_owned()
    };

    // 8. Local language detection decides the direction.
    let Some(source) = detect::detect(&text) else {
        hint("Nothing to translate", cursor, 1.2);
        return;
    };
    let target = detect::target_for(source);

    // 9. Show the popup right away, translate on a worker thread.
    let Some((id, engine)) = with_app(|a| {
        a.next_request += 1;
        (a.next_request, a.engine.clone())
    }) else {
        return;
    };
    popup::show(
        Content {
            request_id: id,
            source_label: source.label(),
            source,
            target,
            provider: None,
            body: Body::Loading,
            original: text.clone(),
            truncated_to,
        },
        style,
        cursor,
        fg,
    );

    let main = main_hwnd().0 as isize;
    let spawned = std::thread::Builder::new().name("translate".into()).spawn(move || {
        let result = engine.translate(&text, source, target);
        let msg = Box::into_raw(Box::new(TranslationDone { id, result }));
        let posted = unsafe { PostMessageW(Some(HWND(main as *mut _)), WM_APP_RESULT, WPARAM(0), LPARAM(msg as isize)) };
        if posted.is_err() {
            drop(unsafe { Box::from_raw(msg) });
        }
    });
    if let Err(e) = spawned {
        crate::log_error!("could not start the translation thread: {e}");
        popup::set_result(id, None, None, Body::Error("Could not start the translation".into()));
    }
}

struct TranslationDone {
    id: u64,
    result: Result<Outcome, ChainFailure>,
}

fn on_translation_done(done: TranslationDone) {
    match done.result {
        Ok(out) => {
            for (id, e) in &out.failures {
                crate::log_error!("provider {id} failed: {e}");
            }
            let label = out.translation.detected.as_deref().map(str::to_ascii_uppercase);
            popup::set_result(done.id, label, Some(out.provider_name), Body::Text(out.translation.text));
        }
        Err(fail) => {
            for (id, e) in &fail.errors {
                crate::log_error!("provider {id} failed: {e}");
            }
            crate::log_error!("translation failed: {}", fail.message);
            popup::set_result(done.id, None, None, Body::Error(fail.message.to_owned()));
        }
    }
}

// ------------------------------------------------------------------------------------------------
// Tray menu actions
// ------------------------------------------------------------------------------------------------

/// Re-reads config.toml and applies it.
pub fn reload_settings() {
    let loaded = config::load();
    if let Some(e) = &loaded.error {
        crate::log_error!("{e}");
    }
    let cfg = loaded.config;
    let hk = parse_hotkey(&cfg);
    let engine = build_engine(&cfg);
    with_app(|a| {
        if a.registered && hk != a.hotkey {
            hotkey::unregister(a.hwnd);
            a.registered = false;
        }
        if hk != a.hotkey {
            a.warned_hotkey_taken = false;
        }
        a.hotkey = hk;
        a.engine = engine;
        a.blocked_by_game = gamemode::should_block(unsafe { GetForegroundWindow() }, &cfg);
        a.config = cfg;
        a.tray.update(&tooltip(a), a.paused);
    });
    sync_hotkey();
    crate::log_info!("settings reloaded");
    winutil::trim_working_set();
}

fn toggle_pause() {
    with_app(|a| {
        a.paused = !a.paused;
        a.tray.update(&tooltip(a), a.paused);
    });
    sync_hotkey();
}

fn toggle_provider(index: usize) {
    let Some((id, enabled, block_disabled, disabled)) = with_app(|a| {
        let id = a.config.chain.get(index)?.clone();
        let enabled = a.config.is_enabled(&id);
        let block_disabled = a.config.provider(&id).is_some_and(|p| !p.enabled);
        Some((id, enabled, block_disabled, a.config.disabled_providers.clone()))
    })
    .flatten() else {
        return;
    };
    let mut list: Vec<String> = disabled.into_iter().filter(|d| d != &id).collect();
    if enabled {
        list.push(id.clone());
    }
    let result = config::edit_file(|text| {
        let mut out = config::set_top_level_array(text, "disabled_providers", &list);
        if !enabled && block_disabled {
            out = config::set_provider_value(&out, &id, "enabled", "true").unwrap_or(out);
        }
        out
    });
    match result {
        Ok(()) => reload_settings(),
        Err(e) => crate::log_error!("could not update config.toml: {e}"),
    }
}

fn open_settings() {
    let path = crate::paths::config_file();
    if !path.exists() {
        let _ = std::fs::create_dir_all(crate::paths::data_dir());
        let _ = std::fs::write(&path, config::DEFAULT_CONFIG);
    }
    let path = path.to_string_lossy().into_owned();
    if !winutil::shell_open(&path) {
        // No app is associated with .toml files.
        winutil::shell_run("notepad.exe", &format!("\"{path}\""));
    }
}

fn about() {
    let text = format!(
        "{} {}\n\nSelect text anywhere and press your hotkey to translate between Persian and English.\n\n{}\n\nOpen the project page?",
        crate::APP_NAME,
        crate::VERSION,
        crate::REPO_URL
    );
    let answer = unsafe {
        MessageBoxW(Some(main_hwnd()), &HSTRING::from(text), &HSTRING::from(format!("About {}", crate::APP_NAME)), MB_YESNO | MB_ICONINFORMATION)
    };
    if answer == IDYES {
        winutil::shell_open(crate::REPO_URL);
    }
}

fn exit() {
    popup::close(false);
    dialog::close();
    with_app(|a| {
        if a.registered {
            hotkey::unregister(a.hwnd);
            a.registered = false;
        }
        a.tray.remove();
        a.hook = None;
    });
    crate::log_info!("exit");
    unsafe { PostQuitMessage(0) };
}

fn show_tray_menu() {
    let Some(state) = with_app(|a| tray::MenuState {
        paused: a.paused,
        autostart: autostart::is_enabled(),
        providers: a.config.chain.iter().map(|id| (id.clone(), a.config.is_enabled(id))).collect(),
    }) else {
        return;
    };
    let hwnd = main_hwnd();
    let cmd = tray::show_menu(hwnd, &state);
    match cmd {
        Some(tray::Command::Pause) => toggle_pause(),
        Some(tray::Command::Autostart) => {
            if let Err(e) = autostart::set_enabled(!state.autostart) {
                crate::log_error!("could not change start with Windows: {e}");
            }
        }
        Some(tray::Command::Provider(i)) => toggle_provider(i),
        Some(tray::Command::SetApiKey) => {
            if let Some(cfg) = with_app(|a| a.config.clone()) {
                dialog::open(&cfg);
            }
        }
        Some(tray::Command::OpenSettings) => open_settings(),
        Some(tray::Command::ReloadSettings) => reload_settings(),
        Some(tray::Command::OpenLogFolder) => {
            let _ = std::fs::create_dir_all(crate::paths::data_dir());
            winutil::shell_open(&crate::paths::data_dir().to_string_lossy());
        }
        Some(tray::Command::About) => about(),
        Some(tray::Command::Exit) => exit(),
        None => {}
    }
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_HOTKEY if wparam.0 as i32 == hotkey::HOTKEY_ID => {
            on_hotkey();
            LRESULT(0)
        }
        WM_APP_RESULT => {
            let done = unsafe { Box::from_raw(lparam.0 as *mut TranslationDone) };
            on_translation_done(*done);
            LRESULT(0)
        }
        WM_APP_TRAY => {
            let event = winutil::loword(lparam.0 as usize) as u32;
            if event == WM_CONTEXTMENU || event == tray::NIN_SELECT || event == tray::NIN_KEYSELECT {
                show_tray_menu();
            }
            LRESULT(0)
        }
        WM_RENDERFORMAT => {
            crate::clipboard::render(hwnd, wparam.0 as u32, false);
            LRESULT(0)
        }
        WM_RENDERALLFORMATS => {
            crate::clipboard::render(hwnd, 0, true);
            LRESULT(0)
        }
        WM_DISPLAYCHANGE => {
            on_foreground_changed(unsafe { GetForegroundWindow() });
            LRESULT(0)
        }
        WM_SETTINGCHANGE => {
            let s = PCWSTR(lparam.0 as *const u16);
            let is_theme = !s.is_null() && unsafe { s.to_string() }.is_ok_and(|s| s == "ImmersiveColorSet");
            if is_theme {
                with_app(|a| a.tray.update(&tooltip(a), a.paused));
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        // Sent by the installer and uninstaller to ask a running copy to quit.
        WM_CLOSE => {
            exit();
            LRESULT(0)
        }
        WM_ENDSESSION => {
            if wparam.0 != 0 {
                with_app(|a| a.tray.remove());
            }
            LRESULT(0)
        }
        _ => {
            let taskbar_created = with_app(|a| a.taskbar_created).unwrap_or(0);
            if msg != 0 && msg == taskbar_created {
                // Explorer restarted: put the tray icon back.
                with_app(|a| a.tray.add(&tooltip(a)));
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
    }
}
