//! The translation popup: a borderless, topmost tool window drawn with Direct2D + DirectWrite.
//!
//! Only one popup exists at a time. All graphics resources are created when it opens and released
//! when it closes, so nothing is kept in memory while idle.

use std::cell::RefCell;

use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{COLORREF, D2DERR_RECREATE_TARGET, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE,
    DWMWCP_ROUND,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_UNKNOWN;
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, InvalidateRect, MonitorFromPoint, ValidateRect, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{
    InitCommonControlsEx, ICC_BAR_CLASSES, INITCOMMONCONTROLSEX, TOOLTIPS_CLASSW, TTF_SUBCLASS, TTM_ADDTOOLW,
    TTM_NEWTOOLRECTW, TTM_SETMAXTIPWIDTH, TTS_ALWAYSTIP, TTS_NOPREFIX, TTTOOLINFOW,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_CONTROL, VK_DOWN, VK_END, VK_ESCAPE, VK_HOME,
    VK_NEXT, VK_PRIOR, VK_RETURN, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_numerics::Vector2;

use crate::detect::Language;
use crate::encode::url_encode;
use crate::winutil::{self, hiword, loword, point_from_lparam};

// ------------------------------------------------------------------------------------------------
// Public API
// ------------------------------------------------------------------------------------------------

/// Appearance settings (from config).
#[derive(Clone)]
pub struct Style {
    pub font: String,
    pub font_size: f32,
    pub dark: bool,
    pub show_original: bool,
    pub auto_close_seconds: u64,
}

pub enum Body {
    Loading,
    Text(String),
    Error(String),
}

/// What the main popup shows.
pub struct Content {
    pub request_id: u64,
    /// Source language label for the header (the service's detected language if it reported one).
    pub source_label: String,
    pub source: &'static Language,
    pub target: &'static Language,
    pub provider: Option<String>,
    pub body: Body,
    /// The (possibly shortened) selected text.
    pub original: String,
    /// Set when the selection was shortened to `max_chars`.
    pub truncated_to: Option<usize>,
}

/// Opens the main popup near `anchor` (screen coordinates), taking keyboard focus.
/// `prev_focus` gets the focus back when the popup is closed with Esc / Copy / the hotkey.
pub fn show(content: Content, style: Style, anchor: POINT, prev_focus: HWND) {
    close(false);
    if let Err(e) = Popup::open(Kind::Main, content, style, anchor, prev_focus) {
        crate::log_error!("could not open the popup: {e}");
    }
}

/// Shows a small message near `anchor` that doesn't take focus and closes by itself.
pub fn show_hint(message: &str, style: Style, anchor: POINT, seconds: f32) {
    close(false);
    let content = Content {
        request_id: 0,
        source_label: String::new(),
        source: crate::detect::PAIR.0,
        target: crate::detect::PAIR.1,
        provider: None,
        body: Body::Text(message.to_owned()),
        original: String::new(),
        truncated_to: None,
    };
    match Popup::open(Kind::Hint, content, style, anchor, HWND::default()) {
        Ok(hwnd) => unsafe {
            SetTimer(Some(hwnd), TIMER_AUTOCLOSE, (seconds * 1000.0) as u32, None);
        },
        Err(e) => crate::log_error!("could not open the hint: {e}"),
    }
}

/// Whether the open popup is the interactive one (not a hint).
pub fn is_main_open() -> bool {
    POPUP.with(|p| p.try_borrow().map(|p| p.as_ref().is_some_and(|p| p.kind == Kind::Main)).unwrap_or(false))
}

/// Updates the popup with the result of request `request_id` (ignored if that popup is gone).
pub fn set_result(request_id: u64, source_label: Option<String>, provider: Option<String>, body: Body) {
    let hwnd = POPUP.with(|p| {
        let mut p = p.try_borrow_mut().ok()?;
        let popup = p.as_mut().filter(|p| p.kind == Kind::Main && p.content.request_id == request_id)?;
        if let Some(label) = source_label {
            popup.content.source_label = label;
        }
        popup.content.provider = provider;
        popup.content.body = body;
        unsafe {
            let _ = KillTimer(Some(popup.hwnd), TIMER_ANIM);
        }
        popup.relayout();
        Some(popup.hwnd)
    });
    if let Some(hwnd) = hwnd {
        unsafe {
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
    }
}

/// Closes the popup. With `restore_focus`, the previously focused window gets the focus back.
pub fn close(restore_focus: bool) {
    let Some(popup) = POPUP.with(|p| p.try_borrow_mut().ok().and_then(|mut p| p.take())) else {
        return;
    };
    unsafe {
        let _ = DestroyWindow(popup.hwnd);
    }
    let prev = popup.prev_focus;
    drop(popup); // releases Direct2D / DirectWrite
    if restore_focus && !prev.is_invalid() {
        unsafe {
            let _ = SetForegroundWindow(prev);
        }
    }
    winutil::trim_working_set();
}

// ------------------------------------------------------------------------------------------------
// Implementation
// ------------------------------------------------------------------------------------------------

const CLASS_NAME: PCWSTR = w!("HamzabanPopup");
/// `WM_MOUSELEAVE` (defined in the Controls headers, which we don't otherwise need).
const WM_MOUSELEAVE: u32 = 0x02A3;
const TIMER_ANIM: usize = 1;
const TIMER_AUTOCLOSE: usize = 2;

// Layout, in DIPs.
const PAD: f32 = 14.0;
const HINT_PAD: f32 = 10.0;
const HEADER_H: f32 = 26.0;
const GAP: f32 = 8.0;
const BUTTON: f32 = 26.0;
const BUTTON_GAP: f32 = 2.0;
const MAX_W: f32 = 480.0;
const MIN_W: f32 = 280.0;
const HEADER_FONT: f32 = 12.0;
const SMALL_FONT: f32 = 12.5;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Main,
    Hint,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Button {
    Copy,
    Replace,
    Open,
}

const BUTTONS: [Button; 3] = [Button::Copy, Button::Replace, Button::Open];

impl Button {
    fn glyph(self) -> &'static str {
        match self {
            Button::Copy => "\u{E8C8}",
            Button::Replace => "\u{E77F}",
            Button::Open => "\u{E8A7}",
        }
    }
    /// Shown in a tooltip when the mouse rests on the button.
    fn tooltip(self) -> PCWSTR {
        match self {
            Button::Copy => w!("Copy translation (Ctrl+C)"),
            Button::Replace => w!("Replace selection (Enter)"),
            Button::Open => w!("Open in Google Translate"),
        }
    }
    fn fallback(self) -> &'static str {
        match self {
            Button::Copy => "⧉",
            Button::Replace => "⇄",
            Button::Open => "↗",
        }
    }
}

struct Palette {
    bg: D2D1_COLOR_F,
    text: D2D1_COLOR_F,
    muted: D2D1_COLOR_F,
    hover: D2D1_COLOR_F,
    pressed: D2D1_COLOR_F,
    border: D2D1_COLOR_F,
    error: D2D1_COLOR_F,
    scrollbar: D2D1_COLOR_F,
}

const fn rgb(hex: u32, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: ((hex >> 16) & 0xFF) as f32 / 255.0,
        g: ((hex >> 8) & 0xFF) as f32 / 255.0,
        b: (hex & 0xFF) as f32 / 255.0,
        a,
    }
}

const LIGHT: Palette = Palette {
    bg: rgb(0xFBFBFB, 1.0),
    text: rgb(0x1B1B1B, 1.0),
    muted: rgb(0x5F5F5F, 1.0),
    hover: rgb(0x000000, 0.06),
    pressed: rgb(0x000000, 0.10),
    border: rgb(0xDADADA, 1.0),
    error: rgb(0xC42B1C, 1.0),
    scrollbar: rgb(0x000000, 0.25),
};

const DARK: Palette = Palette {
    bg: rgb(0x2B2B2B, 1.0),
    text: rgb(0xF3F3F3, 1.0),
    muted: rgb(0xA6A6A6, 1.0),
    hover: rgb(0xFFFFFF, 0.08),
    pressed: rgb(0xFFFFFF, 0.12),
    border: rgb(0x454545, 1.0),
    error: rgb(0xFF99A4, 1.0),
    scrollbar: rgb(0xFFFFFF, 0.30),
};

#[derive(Default, Clone, Copy)]
struct Rect {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

impl Rect {
    fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
    fn d2d(&self) -> D2D_RECT_F {
        D2D_RECT_F { left: self.x, top: self.y, right: self.x + self.w, bottom: self.y + self.h }
    }
}

/// DirectWrite text layouts and computed geometry, rebuilt whenever the content changes.
#[derive(Default)]
struct Layout {
    width: f32,
    height: f32,
    header: Option<IDWriteTextLayout>,
    original: Option<(IDWriteTextLayout, f32, f32)>, // layout, y, height
    body: Option<IDWriteTextLayout>,
    body_rect: Rect,
    body_content_h: f32,
    note: Option<(IDWriteTextLayout, f32)>,
    buttons: [Rect; 3],
    icons: Vec<IDWriteTextLayout>,
}

struct Gfx {
    d2d: ID2D1Factory,
    dw: IDWriteFactory,
    target: Option<ID2D1HwndRenderTarget>,
    icon_font: Option<&'static str>,
}

struct Popup {
    hwnd: HWND,
    kind: Kind,
    content: Content,
    style: Style,
    prev_focus: HWND,
    anchor: POINT,
    dpi: u32,
    work: RECT,
    win11: bool,
    gfx: Gfx,
    layout: Layout,
    /// Top of the header label (vertically centered in the header row).
    header_y: f32,
    scroll: f32,
    hover: Option<Button>,
    pressed: Option<Button>,
    tracking_mouse: bool,
    anim_phase: u32,
    /// Tooltip window for the buttons (owned by the popup, destroyed with it).
    tooltip: HWND,
}

thread_local! {
    static POPUP: RefCell<Option<Box<Popup>>> = const { RefCell::new(None) };
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

fn register_class() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| unsafe {
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_DROPSHADOW,
            lpfnWndProc: Some(wndproc),
            hInstance: GetModuleHandleW(None).unwrap_or_default().into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: CLASS_NAME,
            ..Default::default()
        };
        RegisterClassExW(&wc);
    });
}

fn monitor_for(pt: POINT) -> (RECT, u32) {
    unsafe {
        let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(mon, &mut info);
        let (mut dx, mut dy) = (96u32, 96u32);
        let _ = GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
        (info.rcWork, dx.max(96))
    }
}

fn font_exists(dw: &IDWriteFactory, family: &str) -> bool {
    unsafe {
        let mut collection = None;
        if dw.GetSystemFontCollection(&mut collection, false).is_err() {
            return false;
        }
        let Some(collection) = collection else { return false };
        let mut index = 0u32;
        let mut exists = windows::core::BOOL(0);
        collection.FindFamilyName(&HSTRING::from(family), &mut index, &mut exists).is_ok() && exists.as_bool()
    }
}

impl Popup {
    fn open(kind: Kind, content: Content, style: Style, anchor: POINT, prev_focus: HWND) -> windows::core::Result<HWND> {
        register_class();
        let (work, dpi) = monitor_for(anchor);
        let gfx = unsafe {
            let d2d: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let dw: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let icon_font = ["Segoe Fluent Icons", "Segoe MDL2 Assets"].into_iter().find(|f| font_exists(&dw, f));
            Gfx { d2d, dw, target: None, icon_font }
        };
        let mut popup = Box::new(Popup {
            hwnd: HWND::default(),
            kind,
            content,
            style,
            prev_focus,
            anchor,
            dpi,
            work,
            win11: false,
            gfx,
            layout: Layout::default(),
            header_y: PAD,
            scroll: 0.0,
            hover: None,
            pressed: None,
            tracking_mouse: false,
            anim_phase: 0,
            tooltip: HWND::default(),
        });
        popup.build_layout()?;
        let (x, y, w, h) = popup.placement();

        let mut ex_style = WS_EX_TOOLWINDOW | WS_EX_TOPMOST;
        if kind == Kind::Hint {
            ex_style |= WS_EX_NOACTIVATE;
        }
        let hwnd = unsafe {
            CreateWindowExW(
                ex_style,
                CLASS_NAME,
                &HSTRING::from(crate::APP_NAME),
                WS_POPUP,
                x,
                y,
                w,
                h,
                None,
                None,
                Some(GetModuleHandleW(None)?.into()),
                None,
            )?
        };
        popup.hwnd = hwnd;
        popup.apply_dwm_style();
        popup.create_target()?;
        if kind == Kind::Main {
            popup.sync_tooltips();
        }

        let loading = matches!(popup.content.body, Body::Loading);
        let auto_close = popup.style.auto_close_seconds;
        POPUP.with(|p| *p.borrow_mut() = Some(popup));

        unsafe {
            if kind == Kind::Main {
                let _ = ShowWindow(hwnd, SW_SHOW);
                winutil::force_foreground(hwnd);
                if loading {
                    SetTimer(Some(hwnd), TIMER_ANIM, 160, None);
                }
                if auto_close > 0 {
                    SetTimer(Some(hwnd), TIMER_AUTOCLOSE, (auto_close * 1000) as u32, None);
                }
            } else {
                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            }
        }
        Ok(hwnd)
    }

    fn scale(&self) -> f32 {
        self.dpi as f32 / 96.0
    }

    fn palette(&self) -> &'static Palette {
        if self.style.dark {
            &DARK
        } else {
            &LIGHT
        }
    }

    fn apply_dwm_style(&mut self) {
        unsafe {
            let round = DWMWCP_ROUND;
            self.win11 = DwmSetWindowAttribute(
                self.hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                &round as *const _ as *const _,
                std::mem::size_of_val(&round) as u32,
            )
            .is_ok();
            let dark = windows::core::BOOL::from(self.style.dark);
            let _ = DwmSetWindowAttribute(self.hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark as *const _ as *const _, 4);
            if self.win11 {
                let c = self.palette().border;
                let color = COLORREF((c.r * 255.0) as u32 | (((c.g * 255.0) as u32) << 8) | (((c.b * 255.0) as u32) << 16));
                let _ = DwmSetWindowAttribute(self.hwnd, DWMWA_BORDER_COLOR, &color as *const _ as *const _, 4);
            }
        }
    }

    fn create_target(&mut self) -> windows::core::Result<()> {
        let mut rc = RECT::default();
        unsafe {
            GetClientRect(self.hwnd, &mut rc)?;
            let props = D2D1_RENDER_TARGET_PROPERTIES {
                // Software rendering: a small popup draws instantly on the CPU, and we avoid
                // loading GPU drivers into the process.
                r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_UNKNOWN, alphaMode: D2D1_ALPHA_MODE_UNKNOWN },
                dpiX: self.dpi as f32,
                dpiY: self.dpi as f32,
                ..Default::default()
            };
            let hwnd_props = D2D1_HWND_RENDER_TARGET_PROPERTIES {
                hwnd: self.hwnd,
                pixelSize: D2D_SIZE_U { width: rc.right as u32, height: rc.bottom as u32 },
                presentOptions: D2D1_PRESENT_OPTIONS_NONE,
            };
            self.gfx.target = Some(self.gfx.d2d.CreateHwndRenderTarget(&props, &hwnd_props)?);
        }
        Ok(())
    }

    fn text_format(&self, family: &str, size: f32, lang: Option<&Language>) -> windows::core::Result<IDWriteTextFormat> {
        let locale = match lang.map(|l| l.code) {
            Some("fa") => "fa-IR",
            _ => "en-US",
        };
        unsafe {
            self.gfx.dw.CreateTextFormat(
                &HSTRING::from(family),
                None,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                &HSTRING::from(locale),
            )
        }
    }

    /// Creates a wrapped text layout `max_w` wide with the reading direction of `lang`.
    fn text_layout(&self, text: &str, family: &str, size: f32, lang: Option<&Language>, max_w: f32) -> windows::core::Result<IDWriteTextLayout> {
        let format = self.text_format(family, size, lang)?;
        unsafe {
            let layout = self.gfx.dw.CreateTextLayout(&wide(text), &format, max_w, f32::MAX)?;
            layout.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP)?;
            if lang.is_some_and(|l| l.rtl) {
                layout.SetReadingDirection(DWRITE_READING_DIRECTION_RIGHT_TO_LEFT)?;
            }
            layout.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING)?;
            Ok(layout)
        }
    }

    fn metrics(layout: &IDWriteTextLayout) -> DWRITE_TEXT_METRICS {
        let mut m = DWRITE_TEXT_METRICS::default();
        unsafe {
            let _ = layout.GetMetrics(&mut m);
        }
        m
    }

    fn header_text(&self) -> String {
        let mut s = format!("{} → {}", self.content.source_label, self.content.target.label());
        if let Some(p) = &self.content.provider {
            s.push_str(" · ");
            s.push_str(p);
        }
        s
    }

    fn build_layout(&mut self) -> windows::core::Result<()> {
        if self.kind == Kind::Hint {
            return self.build_hint_layout();
        }
        let font = self.style.font.clone();
        let size = self.style.font_size;
        let text_max = MAX_W - 2.0 * PAD;
        let mut l = Layout::default();

        // Header label and buttons.
        let header = self.text_layout(&self.header_text(), &font, HEADER_FONT, None, text_max)?;
        let header_w = Self::metrics(&header).widthIncludingTrailingWhitespace;
        let buttons_w = 3.0 * BUTTON + 2.0 * BUTTON_GAP;

        // Body.
        let (body_text, body_lang) = match &self.content.body {
            Body::Loading => (String::new(), None),
            Body::Text(t) => (t.clone(), Some(self.content.target)),
            Body::Error(e) => (e.clone(), None),
        };
        let body = if body_text.is_empty() { None } else { Some(self.text_layout(&body_text, &font, size, body_lang, text_max)?) };
        let original = if self.style.show_original && !self.content.original.is_empty() {
            Some(self.text_layout(&self.content.original, &font, SMALL_FONT, Some(self.content.source), text_max)?)
        } else {
            None
        };
        let note = match self.content.truncated_to {
            Some(n) => Some(self.text_layout(&format!("Text was shortened to {n} characters."), &font, HEADER_FONT, None, text_max)?),
            None => None,
        };

        // Width: the widest piece, within [MIN_W, MAX_W].
        let mut content_w = header_w + 12.0 + buttons_w;
        for lay in [&body, &original, &note].into_iter().flatten() {
            content_w = content_w.max(Self::metrics(lay).widthIncludingTrailingWhitespace);
        }
        let content_w = content_w.ceil().clamp(MIN_W - 2.0 * PAD, text_max);
        for lay in [&body, &original, &note, &Some(header.clone())].into_iter().flatten() {
            unsafe {
                lay.SetMaxWidth(content_w)?;
            }
        }
        l.width = content_w + 2.0 * PAD;

        // Vertical stacking.
        let mut y = PAD;
        let header_h = Self::metrics(&header).height;
        let header_y = y + (HEADER_H - header_h) / 2.0;
        let mut bx = l.width - PAD + 4.0 - buttons_w;
        for (i, _) in BUTTONS.iter().enumerate() {
            l.buttons[i] = Rect { x: bx, y: y + (HEADER_H - BUTTON) / 2.0, w: BUTTON, h: BUTTON };
            bx += BUTTON + BUTTON_GAP;
        }
        y += HEADER_H + GAP;
        if let Some(o) = original {
            let h = Self::metrics(&o).height;
            l.original = Some((o, y, h));
            y += h + GAP;
        }
        let body_h = match &body {
            Some(b) => Self::metrics(b).height,
            None => size * 1.6, // loading dots
        };
        l.body_content_h = body_h;
        let body_y = y;
        y += body_h;
        let note_h = note.as_ref().map(|n| Self::metrics(n).height);
        if let Some(h) = note_h {
            y += GAP + h;
        }
        y += PAD;

        // Limit to 60% of the work area; the body scrolls if needed.
        let max_h = ((self.work.bottom - self.work.top) as f32 / self.scale() * 0.6).max(160.0);
        let mut viewport = body_h;
        if y > max_h {
            viewport = (body_h - (y - max_h)).max(size * 2.0);
            y = y - body_h + viewport;
        }
        l.body_rect = Rect { x: PAD, y: body_y, w: content_w, h: viewport };
        if let (Some(n), Some(_)) = (note, note_h) {
            l.note = Some((n, body_y + viewport + GAP));
        }
        l.height = y.ceil();
        l.header = Some(header);
        l.body = body;
        l.icons = self.icon_layouts()?;
        self.header_y = header_y;
        self.layout = l;
        self.clamp_scroll();
        Ok(())
    }

    fn icon_layouts(&self) -> windows::core::Result<Vec<IDWriteTextLayout>> {
        let mut v = Vec::new();
        for b in BUTTONS {
            let (text, family, size) = match self.gfx.icon_font {
                Some(f) => (b.glyph(), f, 14.0),
                None => (b.fallback(), self.style.font.as_str(), 14.0),
            };
            let layout = self.text_layout(text, family, size, None, BUTTON)?;
            unsafe {
                layout.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
                layout.SetMaxHeight(BUTTON)?;
                layout.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            }
            v.push(layout);
        }
        Ok(v)
    }

    fn build_hint_layout(&mut self) -> windows::core::Result<()> {
        let text = match &self.content.body {
            Body::Text(t) | Body::Error(t) => t.clone(),
            Body::Loading => String::new(),
        };
        let body = self.text_layout(&text, &self.style.font.clone(), SMALL_FONT + 0.5, None, 320.0)?;
        let m = Self::metrics(&body);
        let w = m.widthIncludingTrailingWhitespace.ceil();
        unsafe {
            body.SetMaxWidth(w)?;
        }
        let mut l = Layout { width: w + 2.0 * HINT_PAD, height: (m.height + 2.0 * HINT_PAD).ceil(), ..Default::default() };
        l.body_rect = Rect { x: HINT_PAD, y: HINT_PAD, w, h: m.height };
        l.body_content_h = m.height;
        l.body = Some(body);
        self.layout = l;
        Ok(())
    }

    /// Window position and size in physical pixels: below-right of the cursor, flipped
    /// above/left when there's no room, always inside the monitor's work area.
    fn placement(&self) -> (i32, i32, i32, i32) {
        let s = self.scale();
        let w = (self.layout.width * s).ceil() as i32;
        let h = (self.layout.height * s).ceil() as i32;
        let (ax, ay) = (self.anchor.x, self.anchor.y);
        let wk = self.work;
        let mut x = ax + (12.0 * s) as i32;
        let mut y = ay + (18.0 * s) as i32;
        if x + w > wk.right {
            x = ax - w - (4.0 * s) as i32;
        }
        if y + h > wk.bottom {
            y = ay - h - (8.0 * s) as i32;
        }
        x = x.min(wk.right - w).max(wk.left);
        y = y.min(wk.bottom - h).max(wk.top);
        (x, y, w, h)
    }

    /// Recomputes the layout after the content changed and resizes/moves the window.
    fn relayout(&mut self) {
        if let Err(e) = self.build_layout() {
            crate::log_error!("popup layout failed: {e}");
            return;
        }
        let (x, y, w, h) = self.placement();
        unsafe {
            let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), x, y, w, h, SWP_NOACTIVATE);
            if let Some(t) = &self.gfx.target {
                let _ = t.Resize(&D2D_SIZE_U { width: w as u32, height: h as u32 });
            }
        }
        self.sync_tooltips();
    }

    /// Creates the buttons' tooltips on first use, and moves them along with the buttons.
    fn sync_tooltips(&mut self) {
        if self.kind != Kind::Main {
            return;
        }
        let s = self.scale();
        let created = self.tooltip.is_invalid();
        unsafe {
            if created {
                let icc = INITCOMMONCONTROLSEX {
                    dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
                    dwICC: ICC_BAR_CLASSES,
                };
                let _ = InitCommonControlsEx(&icc);
                let Ok(tip) = CreateWindowExW(
                    WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
                    TOOLTIPS_CLASSW,
                    None,
                    WINDOW_STYLE(WS_POPUP.0 | TTS_ALWAYSTIP | TTS_NOPREFIX),
                    CW_USEDEFAULT,
                    CW_USEDEFAULT,
                    CW_USEDEFAULT,
                    CW_USEDEFAULT,
                    Some(self.hwnd),
                    None,
                    GetModuleHandleW(None).ok().map(Into::into),
                    None,
                ) else {
                    return;
                };
                self.tooltip = tip;
                SendMessageW(tip, TTM_SETMAXTIPWIDTH, None, Some(LPARAM((320.0 * s) as isize)));
            }
            for (i, b) in BUTTONS.iter().enumerate() {
                let r = self.layout.buttons[i];
                let mut info = TTTOOLINFOW {
                    cbSize: std::mem::size_of::<TTTOOLINFOW>() as u32,
                    uFlags: TTF_SUBCLASS,
                    hwnd: self.hwnd,
                    uId: i + 1,
                    rect: RECT {
                        left: (r.x * s).floor() as i32,
                        top: (r.y * s).floor() as i32,
                        right: ((r.x + r.w) * s).ceil() as i32,
                        bottom: ((r.y + r.h) * s).ceil() as i32,
                    },
                    lpszText: windows::core::PWSTR(b.tooltip().0 as *mut u16),
                    ..Default::default()
                };
                let message = if created { TTM_ADDTOOLW } else { TTM_NEWTOOLRECTW };
                SendMessageW(self.tooltip, message, None, Some(LPARAM(&mut info as *mut _ as isize)));
            }
        }
    }

    fn max_scroll(&self) -> f32 {
        (self.layout.body_content_h - self.layout.body_rect.h).max(0.0)
    }

    fn clamp_scroll(&mut self) {
        self.scroll = self.scroll.clamp(0.0, self.max_scroll());
    }

    fn scroll_by(&mut self, dy: f32) {
        let before = self.scroll;
        self.scroll += dy;
        self.clamp_scroll();
        if self.scroll != before {
            unsafe {
                let _ = InvalidateRect(Some(self.hwnd), None, false);
            }
        }
    }

    fn has_text(&self) -> bool {
        matches!(self.content.body, Body::Text(_))
    }

    fn button_enabled(&self, b: Button) -> bool {
        match b {
            Button::Copy | Button::Replace => self.has_text(),
            Button::Open => true,
        }
    }

    fn hit(&self, x: f32, y: f32) -> Option<Button> {
        if self.kind != Kind::Main {
            return None;
        }
        BUTTONS
            .iter()
            .enumerate()
            .find(|(i, b)| self.layout.buttons[*i].contains(x, y) && self.button_enabled(**b))
            .map(|(_, b)| *b)
    }

    fn paint(&mut self) {
        if self.gfx.target.is_none() && self.create_target().is_err() {
            return;
        }
        let Some(rt) = self.gfx.target.clone() else { return };
        let p = self.palette();
        let result = unsafe {
            rt.BeginDraw();
            rt.Clear(Some(&p.bg));
            self.draw(&rt, p);
            rt.EndDraw(None, None)
        };
        if let Err(e) = result {
            if e.code() == D2DERR_RECREATE_TARGET {
                self.gfx.target = None;
            } else {
                crate::log_error!("popup drawing failed: {e}");
            }
        }
    }

    unsafe fn draw(&self, rt: &ID2D1HwndRenderTarget, p: &Palette) {
        let brush = |c: &D2D1_COLOR_F| rt.CreateSolidColorBrush(c, None).ok();
        let (Some(text), Some(muted)) = (brush(&p.text), brush(&p.muted)) else { return };
        let l = &self.layout;

        if !self.win11 {
            if let Some(b) = brush(&p.border) {
                rt.DrawRectangle(&Rect { x: 0.5, y: 0.5, w: l.width - 1.0, h: l.height - 1.0 }.d2d(), &b, 1.0, None);
            }
        }

        if self.kind == Kind::Main {
            if let Some(h) = &l.header {
                rt.DrawTextLayout(Vector2 { x: PAD, y: self.header_y }, h, &muted, D2D1_DRAW_TEXT_OPTIONS_NONE);
            }
            for (i, b) in BUTTONS.iter().enumerate() {
                let r = l.buttons[i];
                let enabled = self.button_enabled(*b);
                if enabled && self.hover == Some(*b) {
                    let c = if self.pressed == Some(*b) { &p.pressed } else { &p.hover };
                    if let Some(hb) = brush(c) {
                        rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r.d2d(), radiusX: 4.0, radiusY: 4.0 }, &hb);
                    }
                }
                if let Some(icon) = l.icons.get(i) {
                    let color = if enabled { p.text } else { D2D1_COLOR_F { a: 0.35, ..p.muted } };
                    if let Some(ib) = brush(&color) {
                        rt.DrawTextLayout(Vector2 { x: r.x, y: r.y }, icon, &ib, D2D1_DRAW_TEXT_OPTIONS_NONE);
                    }
                }
            }
            if let Some((o, y, _)) = &l.original {
                rt.DrawTextLayout(Vector2 { x: PAD, y: *y }, o, &muted, D2D1_DRAW_TEXT_OPTIONS_NONE);
            }
        }

        let body = l.body_rect;
        match (&self.content.body, &l.body) {
            (Body::Loading, _) => self.draw_loading(rt, body, p),
            (b, Some(layout)) => {
                let color = if matches!(b, Body::Error(_)) && self.kind == Kind::Main { brush(&p.error) } else { Some(text.clone()) };
                if let Some(color) = color {
                    rt.PushAxisAlignedClip(&body.d2d(), D2D1_ANTIALIAS_MODE_ALIASED);
                    rt.DrawTextLayout(Vector2 { x: body.x, y: body.y - self.scroll }, layout, &color, D2D1_DRAW_TEXT_OPTIONS_NONE);
                    rt.PopAxisAlignedClip();
                }
                if self.max_scroll() > 0.0 {
                    if let Some(sb) = brush(&p.scrollbar) {
                        let track_h = body.h;
                        let thumb_h = (track_h * body.h / l.body_content_h).max(20.0);
                        let thumb_y = body.y + (track_h - thumb_h) * (self.scroll / self.max_scroll());
                        let r = Rect { x: l.width - 6.0, y: thumb_y, w: 3.0, h: thumb_h };
                        rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r.d2d(), radiusX: 1.5, radiusY: 1.5 }, &sb);
                    }
                }
            }
            _ => {}
        }

        if let Some((n, y)) = &l.note {
            rt.DrawTextLayout(Vector2 { x: PAD, y: *y }, n, &muted, D2D1_DRAW_TEXT_OPTIONS_NONE);
        }
    }

    unsafe fn draw_loading(&self, rt: &ID2D1HwndRenderTarget, body: Rect, p: &Palette) {
        let r = 3.5;
        let cy = body.y + body.h / 2.0;
        let start = if self.content.target.rtl { body.x + body.w - 40.0 } else { body.x + 4.0 };
        for i in 0..3u32 {
            let active = self.anim_phase % 3 == i;
            let color = D2D1_COLOR_F { a: if active { 1.0 } else { 0.35 }, ..p.muted };
            if let Ok(b) = rt.CreateSolidColorBrush(&color, None) {
                let e = D2D1_ELLIPSE { point: Vector2 { x: start + i as f32 * 14.0 + r, y: cy }, radiusX: r, radiusY: r };
                rt.FillEllipse(&e, &b);
            }
        }
    }

    fn body_text(&self) -> Option<String> {
        match &self.content.body {
            Body::Text(t) => Some(t.clone()),
            _ => None,
        }
    }

    fn google_url(&self) -> String {
        // Keep the URL a reasonable length; Google Translate's web UI caps input anyway.
        let text: String = self.content.original.chars().take(1500).collect();
        format!("https://translate.google.com/?sl=auto&tl={}&text={}&op=translate", self.content.target.code, url_encode(&text))
    }
}

/// What a message handler decided to do once the popup state is no longer borrowed.
enum Action {
    None,
    Close { restore_focus: bool },
    Copy(String),
    Replace { text: String, target: HWND },
    Open(String),
}

fn perform(action: Action) {
    match action {
        Action::None => {}
        Action::Close { restore_focus } => close(restore_focus),
        Action::Copy(text) => {
            if !crate::clipboard::set_text(crate::app::main_hwnd(), &text) {
                crate::log_error!("copy: clipboard busy");
            }
            close(true);
        }
        Action::Replace { text, target } => {
            close(false);
            if let Some(hk) = crate::app::hotkey() {
                crate::selection::replace(crate::app::main_hwnd(), &hk, target, &text);
            }
        }
        Action::Open(url) => {
            close(false);
            winutil::shell_open(&url);
        }
    }
}

fn button_action(p: &Popup, b: Button) -> Action {
    match b {
        Button::Copy => p.body_text().map(Action::Copy).unwrap_or(Action::None),
        Button::Replace => p
            .body_text()
            .map(|text| Action::Replace { text, target: p.prev_focus })
            .unwrap_or(Action::None),
        Button::Open => Action::Open(p.google_url()),
    }
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // Messages that need no popup state.
    match msg {
        WM_ERASEBKGND => return LRESULT(1),
        WM_MOUSEACTIVATE => {
            let is_hint = POPUP.with(|p| p.try_borrow().ok().map(|p| p.as_ref().is_some_and(|p| p.kind == Kind::Hint)).unwrap_or(false));
            if is_hint {
                return LRESULT(MA_NOACTIVATE as isize);
            }
        }
        _ => {}
    }

    let mut result: Option<LRESULT> = None;
    let action = POPUP.with(|cell| {
        let Ok(mut guard) = cell.try_borrow_mut() else { return Action::None };
        let Some(p) = guard.as_mut().filter(|p| p.hwnd == hwnd) else { return Action::None };
        let s = p.scale();
        match msg {
            WM_PAINT => {
                p.paint();
                unsafe {
                    let _ = ValidateRect(Some(hwnd), None);
                }
                result = Some(LRESULT(0));
                Action::None
            }
            WM_SIZE => {
                if let Some(t) = &p.gfx.target {
                    let w = loword(lparam.0 as usize) as u32;
                    let h = hiword(lparam.0 as usize) as u32;
                    unsafe {
                        let _ = t.Resize(&D2D_SIZE_U { width: w, height: h });
                    }
                }
                Action::None
            }
            WM_TIMER => match wparam.0 {
                TIMER_ANIM => {
                    p.anim_phase = p.anim_phase.wrapping_add(1);
                    unsafe {
                        let _ = InvalidateRect(Some(hwnd), None, false);
                    }
                    Action::None
                }
                TIMER_AUTOCLOSE => Action::Close { restore_focus: false },
                _ => Action::None,
            },
            WM_ACTIVATE => {
                // Clicking anywhere else deactivates the popup: close it.
                if p.kind == Kind::Main && loword(wparam.0) == WA_INACTIVE as u16 {
                    Action::Close { restore_focus: false }
                } else {
                    Action::None
                }
            }
            WM_MOUSEMOVE => {
                let (x, y) = point_from_lparam(lparam.0);
                let hover = p.hit(x as f32 / s, y as f32 / s);
                if !p.tracking_mouse {
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    unsafe {
                        let _ = TrackMouseEvent(&mut tme);
                    }
                    p.tracking_mouse = true;
                }
                if hover != p.hover {
                    p.hover = hover;
                    unsafe {
                        let _ = InvalidateRect(Some(hwnd), None, false);
                    }
                }
                Action::None
            }
            WM_MOUSELEAVE => {
                p.tracking_mouse = false;
                p.hover = None;
                p.pressed = None;
                unsafe {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
                Action::None
            }
            WM_SETCURSOR => {
                if p.hover.is_some() {
                    unsafe {
                        SetCursor(LoadCursorW(None, IDC_HAND).ok());
                    }
                    result = Some(LRESULT(1));
                }
                Action::None
            }
            WM_LBUTTONDOWN => {
                let (x, y) = point_from_lparam(lparam.0);
                p.pressed = p.hit(x as f32 / s, y as f32 / s);
                unsafe {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
                Action::None
            }
            WM_LBUTTONUP => {
                let (x, y) = point_from_lparam(lparam.0);
                let hit = p.hit(x as f32 / s, y as f32 / s);
                let pressed = p.pressed.take();
                match hit {
                    Some(b) if Some(b) == pressed => button_action(p, b),
                    _ => Action::None,
                }
            }
            WM_MOUSEWHEEL => {
                let delta = hiword(wparam.0) as i16 as f32 / 120.0;
                p.scroll_by(-delta * p.style.font_size * 3.0);
                result = Some(LRESULT(0));
                Action::None
            }
            WM_KEYDOWN => {
                let vk = wparam.0 as u16;
                let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
                let line = p.style.font_size * 1.4;
                match vk {
                    v if v == VK_ESCAPE.0 => Action::Close { restore_focus: true },
                    v if v == VK_RETURN.0 => button_action(p, Button::Replace),
                    v if v == b'C' as u16 && ctrl => button_action(p, Button::Copy),
                    v if v == VK_DOWN.0 => {
                        p.scroll_by(line);
                        Action::None
                    }
                    v if v == VK_UP.0 => {
                        p.scroll_by(-line);
                        Action::None
                    }
                    v if v == VK_NEXT.0 => {
                        p.scroll_by(p.layout.body_rect.h * 0.9);
                        Action::None
                    }
                    v if v == VK_PRIOR.0 => {
                        p.scroll_by(-p.layout.body_rect.h * 0.9);
                        Action::None
                    }
                    v if v == VK_HOME.0 => {
                        p.scroll_by(-f32::MAX / 4.0);
                        Action::None
                    }
                    v if v == VK_END.0 => {
                        p.scroll_by(f32::MAX / 4.0);
                        Action::None
                    }
                    _ => Action::None,
                }
            }
            WM_DPICHANGED => {
                p.dpi = hiword(wparam.0) as u32;
                if let Some(t) = &p.gfx.target {
                    unsafe { t.SetDpi(p.dpi as f32, p.dpi as f32) };
                }
                p.relayout();
                result = Some(LRESULT(0));
                Action::None
            }
            _ => Action::None,
        }
    });

    if !matches!(action, Action::None) {
        perform(action);
        return LRESULT(0);
    }
    if let Some(r) = result {
        return r;
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}
