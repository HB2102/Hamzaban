//! The popups on Linux: the translation window, and small bubbles (hints and tooltips).
//!
//! Text is shaped with cosmic-text (Persian letter joining, right-to-left lines, wrapping) and
//! drawn with tiny-skia into a pixel buffer, which is copied into a plain X11 window. With a
//! compositor the window has a 32-bit visual, so its corners can be rounded.

use std::path::PathBuf;
use std::process::{Command, Stdio};

use cosmic_text::{fontdb, Attrs, Buffer, Family, FontSystem, Metrics, Shaping, SwashCache, Wrap};
use tiny_skia::{FillRule, LineCap, LineJoin, Paint, PathBuilder, Pixmap, Stroke, Transform};
use x11rb::connection::Connection;
use x11rb::protocol::randr::ConnectionExt as _;
use x11rb::protocol::xproto::*;
use x11rb::protocol::Event;
use x11rb::wrapper::ConnectionExt as _;
use x11rb::CURRENT_TIME;

use super::keys::{self, XK_C, XK_DOWN, XK_END, XK_ESCAPE, XK_HOME, XK_KP_ENTER, XK_PAGE_DOWN, XK_PAGE_UP, XK_RETURN, XK_UP};
use super::x11::{Error, Keymap, X};
use crate::encode::url_encode;
use crate::view::{Body, Content, Style};

// Layout, in logical pixels (multiplied by the desktop's scale).
const PAD: f32 = 14.0;
const HINT_PAD: f32 = 10.0;
const HEADER_H: f32 = 26.0;
const GAP: f32 = 8.0;
const BUTTON: f32 = 26.0;
const BUTTON_GAP: f32 = 2.0;
const MAX_W: f32 = 480.0;
const MIN_W: f32 = 280.0;
const HINT_MAX_W: f32 = 320.0;
const HEADER_FONT: f32 = 12.0;
const SMALL_FONT: f32 = 12.5;
const RADIUS: f32 = 8.0;

// ------------------------------------------------------------------------------------------------
// Fonts
// ------------------------------------------------------------------------------------------------

/// Only the fonts we need, found with fontconfig, rather than every font on the system: that
/// keeps opening the popup fast and the memory small. Dropped when no popup is open.
pub struct Fonts {
    system: FontSystem,
    cache: SwashCache,
    family: String,
}

impl Fonts {
    pub fn load(preferred: &str) -> Fonts {
        let mut db = fontdb::Database::new();
        let mut family = None;
        let patterns = [preferred, "sans-serif:lang=fa", "sans-serif:lang=ar", "sans-serif", "emoji"];
        let mut loaded = Vec::new();
        for pattern in patterns {
            let Some(file) = fc_match(pattern) else { continue };
            if loaded.contains(&file) {
                continue;
            }
            let before = db.len();
            if db.load_font_file(&file).is_ok() && family.is_none() {
                family = db.faces().nth(before).and_then(|f| f.families.first()).map(|(name, _)| name.clone());
            }
            loaded.push(file);
        }
        if db.is_empty() {
            // No fontconfig: every installed font.
            db.load_system_fonts();
        }
        let family = family.unwrap_or_else(|| {
            db.faces().next().and_then(|f| f.families.first()).map(|(n, _)| n.clone()).unwrap_or_else(|| "sans-serif".into())
        });
        let locale = std::env::var("LANG").ok().and_then(|l| l.split('.').next().map(|s| s.replace('_', "-"))).unwrap_or_else(|| "en-US".into());
        Fonts { system: FontSystem::new_with_locale_and_db(locale, db), cache: SwashCache::new(), family }
    }

    fn buffer(&mut self, text: &str, size: f32, max_w: f32) -> Buffer {
        let mut b = Buffer::new(&mut self.system, Metrics::new(size, (size * 1.4).round()));
        b.set_wrap(&mut self.system, Wrap::WordOrGlyph);
        b.set_size(&mut self.system, Some(max_w), None);
        let attrs = Attrs::new().family(Family::Name(&self.family));
        b.set_text(&mut self.system, text, &attrs, Shaping::Advanced, None);
        b
    }

    /// Width of the widest line and the total height.
    fn measure(b: &Buffer) -> (f32, f32) {
        let mut w: f32 = 0.0;
        let mut h: f32 = 0.0;
        for run in b.layout_runs() {
            w = w.max(run.line_w);
            h = h.max(run.line_top + run.line_height);
        }
        (w.ceil(), h.ceil())
    }

    fn set_width(&mut self, b: &mut Buffer, w: f32) {
        b.set_size(&mut self.system, Some(w), None);
    }
}

fn fc_match(pattern: &str) -> Option<PathBuf> {
    let out = Command::new("fc-match").args(["-f", "%{file}", pattern]).stderr(Stdio::null()).output().ok()?;
    let path = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim());
    (out.status.success() && path.is_file()).then_some(path)
}

// ------------------------------------------------------------------------------------------------
// Colors and drawing
// ------------------------------------------------------------------------------------------------

/// Straight (not premultiplied) RGBA.
type Rgba = [u8; 4];

const fn rgb(hex: u32, a: f32) -> Rgba {
    [(hex >> 16) as u8, (hex >> 8) as u8, hex as u8, (a * 255.0) as u8]
}

struct Palette {
    bg: Rgba,
    text: Rgba,
    muted: Rgba,
    hover: Rgba,
    pressed: Rgba,
    border: Rgba,
    error: Rgba,
    scrollbar: Rgba,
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

fn palette(style: &Style) -> &'static Palette {
    if style.dark {
        &DARK
    } else {
        &LIGHT
    }
}

fn with_alpha(c: Rgba, a: f32) -> Rgba {
    [c[0], c[1], c[2], (c[3] as f32 * a) as u8]
}

#[derive(Clone, Copy, Default, Debug)]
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
}

fn paint(c: Rgba) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color_rgba8(c[0], c[1], c[2], c[3]);
    p.anti_alias = true;
    p
}

fn rounded(r: Rect, radius: f32) -> Option<tiny_skia::Path> {
    let k = 0.552_284_8 * radius; // cubic approximation of a quarter circle
    let (x0, y0, x1, y1) = (r.x, r.y, r.x + r.w, r.y + r.h);
    let mut pb = PathBuilder::new();
    pb.move_to(x0 + radius, y0);
    pb.line_to(x1 - radius, y0);
    pb.cubic_to(x1 - radius + k, y0, x1, y0 + radius - k, x1, y0 + radius);
    pb.line_to(x1, y1 - radius);
    pb.cubic_to(x1, y1 - radius + k, x1 - radius + k, y1, x1 - radius, y1);
    pb.line_to(x0 + radius, y1);
    pb.cubic_to(x0 + radius - k, y1, x0, y1 - radius + k, x0, y1 - radius);
    pb.line_to(x0, y0 + radius);
    pb.cubic_to(x0, y0 + radius - k, x0 + radius - k, y0, x0 + radius, y0);
    pb.close();
    pb.finish()
}

struct Canvas {
    pm: Pixmap,
}

impl Canvas {
    fn new(w: u32, h: u32) -> Option<Canvas> {
        Some(Canvas { pm: Pixmap::new(w.max(1), h.max(1))? })
    }

    fn fill_rounded(&mut self, r: Rect, radius: f32, c: Rgba) {
        if let Some(path) = rounded(r, radius) {
            self.pm.fill_path(&path, &paint(c), FillRule::Winding, Transform::identity(), None);
        }
    }

    fn stroke_rounded(&mut self, r: Rect, radius: f32, width: f32, c: Rgba) {
        if let Some(path) = rounded(r, radius) {
            let stroke = Stroke { width, ..Default::default() };
            self.pm.stroke_path(&path, &paint(c), &stroke, Transform::identity(), None);
        }
    }

    fn lines(&mut self, points: &[&[(f32, f32)]], width: f32, c: Rgba) {
        let mut pb = PathBuilder::new();
        for line in points {
            if let Some((&(x, y), rest)) = line.split_first() {
                pb.move_to(x, y);
                for &(x, y) in rest {
                    pb.line_to(x, y);
                }
            }
        }
        if let Some(path) = pb.finish() {
            let stroke = Stroke { width, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Default::default() };
            self.pm.stroke_path(&path, &paint(c), &stroke, Transform::identity(), None);
        }
    }

    fn circle(&mut self, x: f32, y: f32, r: f32, c: Rgba) {
        if let Some(path) = PathBuilder::from_circle(x, y, r) {
            self.pm.fill_path(&path, &paint(c), FillRule::Winding, Transform::identity(), None);
        }
    }

    /// Draws a laid-out text at (x, y), only inside `clip`.
    fn text(&mut self, fonts: &mut Fonts, b: &Buffer, x: f32, y: f32, c: Rgba, clip: Rect) {
        let (w, h) = (self.pm.width() as i32, self.pm.height() as i32);
        let (cx0, cy0) = (clip.x.max(0.0) as i32, clip.y.max(0.0) as i32);
        let (cx1, cy1) = (((clip.x + clip.w) as i32).min(w), ((clip.y + clip.h) as i32).min(h));
        let (ox, oy) = (x.round() as i32, y.round() as i32);
        let data = self.pm.data_mut();
        let color = cosmic_text::Color::rgba(c[0], c[1], c[2], c[3]);
        b.draw(&mut fonts.system, &mut fonts.cache, color, |gx, gy, gw, gh, col| {
            let a = col.a() as u32;
            if a == 0 {
                return;
            }
            for py in (oy + gy)..(oy + gy + gh as i32) {
                if py < cy0 || py >= cy1 {
                    continue;
                }
                for px in (ox + gx)..(ox + gx + gw as i32) {
                    if px < cx0 || px >= cx1 {
                        continue;
                    }
                    let i = (py * w + px) as usize * 4;
                    // Source over, premultiplied.
                    let src = [col.r() as u32 * a / 255, col.g() as u32 * a / 255, col.b() as u32 * a / 255, a];
                    for k in 0..4 {
                        data[i + k] = (src[k] + data[i + k] as u32 * (255 - a) / 255) as u8;
                    }
                }
            }
        });
    }

    /// The pixels as the X server wants them: BGRA, premultiplied.
    fn to_bgra(&self) -> Vec<u8> {
        let mut out = self.pm.data().to_vec();
        for px in out.chunks_exact_mut(4) {
            px.swap(0, 2);
        }
        out
    }
}

// ------------------------------------------------------------------------------------------------
// Windows
// ------------------------------------------------------------------------------------------------

/// A window of ours with its drawing state.
struct Surface {
    window: Window,
    gc: Gcontext,
    depth: u8,
    argb: bool,
    w: u16,
    h: u16,
    image: Vec<u8>,
}

impl Surface {
    fn create(x: &X, rect: (i32, i32, u16, u16), override_redirect: bool, events: EventMask) -> Result<Surface, Error> {
        let window = x.conn.generate_id()?;
        let mut aux = CreateWindowAux::new().event_mask(events).override_redirect(u32::from(override_redirect)).border_pixel(0);
        let (depth, visual) = match x.argb {
            Some(v) => {
                aux = aux.colormap(v.colormap).background_pixel(0);
                (32, v.visual)
            }
            None => (x.root_depth, x.root_visual),
        };
        let (px, py, w, h) = rect;
        x.conn.create_window(depth, window, x.root, px as i16, py as i16, w.max(1), h.max(1), 0, WindowClass::INPUT_OUTPUT, visual, &aux)?;
        let gc = x.conn.generate_id()?;
        x.conn.create_gc(gc, window, &CreateGCAux::new().graphics_exposures(0))?;
        let class = b"hamzaban\0Hamzaban\0";
        x.conn.change_property8(PropMode::REPLACE, window, AtomEnum::WM_CLASS, AtomEnum::STRING, class)?;
        x.conn.change_property8(PropMode::REPLACE, window, x.atoms._NET_WM_NAME, x.atoms.UTF8_STRING, crate::APP_NAME.as_bytes())?;
        x.conn.change_property32(PropMode::REPLACE, window, x.atoms._NET_WM_PID, AtomEnum::CARDINAL, &[std::process::id()])?;
        Ok(Surface { window, gc, depth, argb: x.argb.is_some(), w, h, image: Vec::new() })
    }

    fn resize(&mut self, x: &X, rect: (i32, i32, u16, u16)) {
        let (px, py, w, h) = rect;
        self.w = w.max(1);
        self.h = h.max(1);
        let aux = ConfigureWindowAux::new().x(px).y(py).width(u32::from(self.w)).height(u32::from(self.h));
        let _ = x.conn.configure_window(self.window, &aux);
    }

    fn present(&mut self, x: &X, canvas: &Canvas) {
        self.image = canvas.to_bgra();
        self.blit(x);
    }

    /// Copies the image in strips that fit the server's request size.
    fn blit(&self, x: &X) {
        let stride = usize::from(self.w) * 4;
        if self.image.len() < stride * usize::from(self.h) || stride == 0 {
            return;
        }
        let rows_per = ((x.max_request_bytes() - 64) / stride).max(1);
        let mut y = 0usize;
        while y < usize::from(self.h) {
            let rows = rows_per.min(usize::from(self.h) - y);
            let data = &self.image[y * stride..(y + rows) * stride];
            let _ = x.conn.put_image(ImageFormat::Z_PIXMAP, self.window, self.gc, self.w, rows as u16, 0, y as i16, 0, self.depth, data);
            y += rows;
        }
        let _ = x.conn.flush();
    }

    fn destroy(&self, x: &X) {
        let _ = x.conn.free_gc(self.gc);
        let _ = x.conn.destroy_window(self.window);
        let _ = x.conn.flush();
    }
}

/// The monitor area (work area if known) that contains `point`, else the primary one.
fn monitor_area(x: &X, point: Option<(i32, i32)>) -> (i32, i32, i32, i32) {
    let setup_root = &x.conn.setup().roots;
    let screen = setup_root.iter().find(|s| s.root == x.root);
    let full = screen.map_or((0, 0, 1920, 1080), |s| (0, 0, i32::from(s.width_in_pixels), i32::from(s.height_in_pixels)));
    let monitors: Vec<(i32, i32, i32, i32, bool)> = x
        .conn
        .randr_get_monitors(x.root, true)
        .ok()
        .and_then(|c| c.reply().ok())
        .map(|r| r.monitors.iter().map(|m| (i32::from(m.x), i32::from(m.y), i32::from(m.width), i32::from(m.height), m.primary)).collect())
        .unwrap_or_default();
    let inside = |m: &&(i32, i32, i32, i32, bool), (px, py): (i32, i32)| px >= m.0 && px < m.0 + m.2 && py >= m.1 && py < m.1 + m.3;
    let mon = point
        .and_then(|p| monitors.iter().find(|m| inside(m, p)))
        .or_else(|| monitors.iter().find(|m| m.4))
        .or(monitors.first())
        .map_or(full, |m| (m.0, m.1, m.2, m.3));
    // _NET_WORKAREA leaves out panels (it spans all monitors; intersect with ours).
    let wa = x.get_property_u32(x.root, x.atoms._NET_WORKAREA, AtomEnum::CARDINAL);
    if wa.len() >= 4 {
        let (wx, wy, ww, wh) = (wa[0] as i32, wa[1] as i32, wa[2] as i32, wa[3] as i32);
        let x0 = mon.0.max(wx);
        let y0 = mon.1.max(wy);
        let x1 = (mon.0 + mon.2).min(wx + ww);
        let y1 = (mon.1 + mon.3).min(wy + wh);
        if x1 - x0 > 200 && y1 - y0 > 200 {
            return (x0, y0, x1 - x0, y1 - y0);
        }
    }
    mon
}

/// Places a `w`×`h` box near `anchor` (below-right, flipped when there's no room), or centered
/// in the upper part of the monitor without an anchor. Always inside the area.
fn place(area: (i32, i32, i32, i32), anchor: Option<(i32, i32)>, w: i32, h: i32, s: f32) -> (i32, i32) {
    let (ax0, ay0, aw, ah) = area;
    let (mut px, mut py) = match anchor {
        Some((ax, ay)) => {
            let mut px = ax + (12.0 * s) as i32;
            let mut py = ay + (18.0 * s) as i32;
            if px + w > ax0 + aw {
                px = ax - w - (4.0 * s) as i32;
            }
            if py + h > ay0 + ah {
                py = ay - h - (8.0 * s) as i32;
            }
            (px, py)
        }
        None => (ax0 + (aw - w) / 2, ay0 + ah / 4),
    };
    px = px.min(ax0 + aw - w).max(ax0);
    py = py.min(ay0 + ah - h).max(ay0);
    (px, py)
}

// ------------------------------------------------------------------------------------------------
// The translation popup
// ------------------------------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Button {
    Copy,
    Replace,
    Open,
}

const BUTTONS: [Button; 3] = [Button::Copy, Button::Replace, Button::Open];

impl Button {
    pub fn tooltip(self, replace_pastes: bool) -> &'static str {
        match self {
            Button::Copy => "Copy translation (Ctrl+C)",
            Button::Replace if replace_pastes => "Replace selection (Enter)",
            Button::Replace => "Copy, then paste with Ctrl+V (Enter)",
            Button::Open => "Open in Google Translate",
        }
    }
}

/// What the main loop should do after an event.
pub enum Action {
    None,
    Close,
    Copy(String),
    Replace(String),
    Open(String),
    /// The pointer moved onto another button (or off them): restart the tooltip delay.
    HoverChanged,
}

#[derive(Default)]
struct Layout {
    w: f32,
    h: f32,
    header: Option<Buffer>,
    header_y: f32,
    buttons: [Rect; 3],
    original: Option<(Buffer, f32)>,
    body: Option<Buffer>,
    body_rect: Rect,
    body_content_h: f32,
    note: Option<(Buffer, f32)>,
}

pub struct Popup {
    surface: Surface,
    pub content: Content,
    style: Style,
    s: f32,
    layout: Layout,
    scroll: f32,
    hover: Option<Button>,
    pressed: Option<Button>,
    pub anim_phase: u32,
    anchor: Option<(i32, i32)>,
    area: (i32, i32, i32, i32),
    pos: (i32, i32),
    focused: bool,
    /// When focus first arrived, and whether it was taken back once after a quick loss.
    focused_at: Option<std::time::Instant>,
    refocused: bool,
    /// Replace types Ctrl+V for the user (X11); on Wayland it only copies.
    pub replace_pastes: bool,
    tooltip: Option<Bubble>,
}

impl Popup {
    pub fn open(
        x: &X,
        fonts: &mut Fonts,
        content: Content,
        style: Style,
        anchor: Option<(i32, i32)>,
        replace_pastes: bool,
        user_time: Timestamp,
    ) -> Result<Popup, Error> {
        let s = x.dpi() / 96.0;
        let area = monitor_area(x, anchor);
        let events = EventMask::EXPOSURE
            | EventMask::KEY_PRESS
            | EventMask::BUTTON_PRESS
            | EventMask::BUTTON_RELEASE
            | EventMask::POINTER_MOTION
            | EventMask::LEAVE_WINDOW
            | EventMask::FOCUS_CHANGE
            | EventMask::STRUCTURE_NOTIFY;
        let surface = Surface::create(x, (area.0, area.1, 1, 1), false, events)?;
        let mut p = Popup {
            surface,
            content,
            style,
            s,
            layout: Layout::default(),
            scroll: 0.0,
            hover: None,
            pressed: None,
            anim_phase: 0,
            anchor,
            area,
            pos: (0, 0),
            focused: false,
            focused_at: None,
            refocused: false,
            replace_pastes,
            tooltip: None,
        };
        p.window_hints(x, user_time)?;
        p.relayout(x, fonts);
        x.conn.map_window(p.surface.window)?;
        // Ask the window manager for focus. Source 2 ("pager") is not subject to focus-stealing
        // prevention; the hotkey press is the user's request.
        let a = &x.atoms;
        let msg = ClientMessageEvent::new(32, p.surface.window, a._NET_ACTIVE_WINDOW, [2, user_time, 0, 0, 0]);
        x.conn.send_event(false, x.root, EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY, msg)?;
        x.conn.flush()?;
        p.draw(x, fonts);
        Ok(p)
    }

    fn window_hints(&self, x: &X, user_time: Timestamp) -> Result<(), Error> {
        let (w, a) = (self.surface.window, &x.atoms);
        // No title bar or border (Motif hints: flags = decorations, decorations = none).
        x.conn.change_property32(PropMode::REPLACE, w, a._MOTIF_WM_HINTS, a._MOTIF_WM_HINTS, &[2, 0, 0, 0, 0])?;
        x.conn.change_property32(PropMode::REPLACE, w, a._NET_WM_WINDOW_TYPE, AtomEnum::ATOM, &[a._NET_WM_WINDOW_TYPE_DIALOG])?;
        let state = [a._NET_WM_STATE_ABOVE, a._NET_WM_STATE_SKIP_TASKBAR, a._NET_WM_STATE_SKIP_PAGER];
        x.conn.change_property32(PropMode::REPLACE, w, a._NET_WM_STATE, AtomEnum::ATOM, &state)?;
        x.conn.change_property32(PropMode::REPLACE, w, a.WM_PROTOCOLS, AtomEnum::ATOM, &[a.WM_DELETE_WINDOW])?;
        if user_time != CURRENT_TIME {
            x.conn.change_property32(PropMode::REPLACE, w, a._NET_WM_USER_TIME, AtomEnum::CARDINAL, &[user_time])?;
        }
        // WM_HINTS: input = true (we take keyboard focus).
        x.conn.change_property32(PropMode::REPLACE, w, AtomEnum::WM_HINTS, AtomEnum::WM_HINTS, &[1, 1, 0, 0, 0, 0, 0, 0, 0])?;
        Ok(())
    }

    /// Position hints so the window manager keeps our position (WM_NORMAL_HINTS: USPosition,
    /// USSize, PMinSize, PMaxSize).
    fn size_hints(&self, x: &X) {
        let (w, h) = (u32::from(self.surface.w), u32::from(self.surface.h));
        let (px, py) = (self.pos.0 as u32, self.pos.1 as u32);
        let hints = [1 | 2 | 16 | 32, px, py, w, h, w, h, w, h, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        let _ = x.conn.change_property32(PropMode::REPLACE, self.surface.window, AtomEnum::WM_NORMAL_HINTS, AtomEnum::WM_SIZE_HINTS, &hints);
    }

    pub fn owns(&self, w: Window) -> bool {
        w == self.surface.window || self.tooltip.as_ref().is_some_and(|t| t.window() == w)
    }

    pub fn is_loading(&self) -> bool {
        matches!(self.content.body, Body::Loading)
    }

    pub fn set_result(&mut self, x: &X, fonts: &mut Fonts, label: Option<String>, provider: Option<String>, body: Body) {
        if let Some(l) = label {
            self.content.source_label = l;
        }
        self.content.provider = provider;
        self.content.body = body;
        self.scroll = 0.0;
        self.relayout(x, fonts);
        self.draw(x, fonts);
    }

    pub fn tick(&mut self, x: &X, fonts: &mut Fonts) {
        self.anim_phase = self.anim_phase.wrapping_add(1);
        self.draw(x, fonts);
    }

    fn header_text(&self) -> String {
        let mut s = format!("{} → {}", self.content.source_label, self.content.target.label());
        if let Some(p) = &self.content.provider {
            s.push_str(" · ");
            s.push_str(p);
        }
        s
    }

    fn relayout(&mut self, x: &X, fonts: &mut Fonts) {
        let s = self.s;
        let size = self.style.font_size * s;
        let text_max = (MAX_W - 2.0 * PAD) * s;
        let buttons_w = BUTTONS.len() as f32 * BUTTON * s + (BUTTONS.len() - 1) as f32 * BUTTON_GAP * s;
        let mut header = fonts.buffer(&self.header_text(), HEADER_FONT * s, text_max - buttons_w - 12.0 * s);
        let (header_w, header_h) = Fonts::measure(&header);
        let mut body = match &self.content.body {
            Body::Text(t) | Body::Error(t) => Some(fonts.buffer(t, size, text_max)),
            Body::Loading => None,
        };
        let mut original = (self.style.show_original && !self.content.original.is_empty())
            .then(|| fonts.buffer(&self.content.original, SMALL_FONT * s, text_max));
        let mut note = self.content.truncated_to.map(|n| fonts.buffer(&format!("Text was shortened to {n} characters."), HEADER_FONT * s, text_max));

        let mut content_w = header_w + 12.0 * s + buttons_w;
        for b in [&body, &original, &note].into_iter().flatten() {
            content_w = content_w.max(Fonts::measure(b).0);
        }
        let content_w = content_w.ceil().clamp((MIN_W - 2.0 * PAD) * s, text_max);
        for b in [&mut body, &mut original, &mut note].into_iter().flatten() {
            fonts.set_width(b, content_w);
        }
        fonts.set_width(&mut header, content_w - buttons_w - 4.0 * s);

        let mut l = Layout { w: (content_w + 2.0 * PAD * s).ceil(), ..Default::default() };
        let mut y = PAD * s;
        l.header_y = y + (HEADER_H * s - header_h) / 2.0;
        let mut bx = l.w - PAD * s + 4.0 * s - buttons_w;
        for r in &mut l.buttons {
            *r = Rect { x: bx, y: y + (HEADER_H - BUTTON) * s / 2.0, w: BUTTON * s, h: BUTTON * s };
            bx += (BUTTON + BUTTON_GAP) * s;
        }
        y += (HEADER_H + GAP) * s;
        if let Some(o) = original {
            let h = Fonts::measure(&o).1;
            l.original = Some((o, y));
            y += h + GAP * s;
        }
        let body_h = body.as_ref().map_or(size * 1.6, |b| Fonts::measure(b).1.max(size));
        l.body_content_h = body_h;
        let body_y = y;
        y += body_h;
        let note_h = note.as_ref().map(|n| Fonts::measure(n).1);
        if let Some(h) = note_h {
            y += GAP * s + h;
        }
        y += PAD * s;
        // At most 60% of the monitor's height; the body scrolls.
        let max_h = (self.area.3 as f32 * 0.6).max(160.0 * s);
        let mut viewport = body_h;
        if y > max_h {
            viewport = (body_h - (y - max_h)).max(size * 2.0);
            y = y - body_h + viewport;
        }
        l.body_rect = Rect { x: PAD * s, y: body_y, w: content_w, h: viewport };
        if let Some(n) = note {
            l.note = Some((n, body_y + viewport + GAP * s));
        }
        l.h = y.ceil();
        l.header = Some(header);
        l.body = body;
        self.layout = l;
        self.scroll = self.scroll.clamp(0.0, self.max_scroll());

        let (w, h) = (self.layout.w as i32, self.layout.h as i32);
        // Keep the top-left corner once shown, so the window doesn't jump when the result comes.
        self.pos = if self.surface.w > 1 {
            let (ax0, ay0, aw, ah) = self.area;
            (self.pos.0.min(ax0 + aw - w).max(ax0), self.pos.1.min(ay0 + ah - h).max(ay0))
        } else {
            place(self.area, self.anchor, w, h, s)
        };
        self.surface.resize(x, (self.pos.0, self.pos.1, w as u16, h as u16));
        self.size_hints(x);
    }

    fn max_scroll(&self) -> f32 {
        (self.layout.body_content_h - self.layout.body_rect.h).max(0.0)
    }

    fn scroll_by(&mut self, x: &X, fonts: &mut Fonts, dy: f32) {
        let before = self.scroll;
        self.scroll = (self.scroll + dy).clamp(0.0, self.max_scroll());
        if self.scroll != before {
            self.draw(x, fonts);
        }
    }

    fn button_enabled(&self, b: Button) -> bool {
        match b {
            Button::Copy | Button::Replace => matches!(self.content.body, Body::Text(_)),
            Button::Open => !self.content.original.is_empty(),
        }
    }

    fn draw(&mut self, x: &X, fonts: &mut Fonts) {
        let (w, h) = (self.surface.w, self.surface.h);
        let Some(mut c) = Canvas::new(u32::from(w), u32::from(h)) else { return };
        let p = palette(&self.style);
        let s = self.s;
        let l = &self.layout;
        let full = Rect { x: 0.0, y: 0.0, w: f32::from(w), h: f32::from(h) };
        background(&mut c, self.surface.argb, full, s, p);

        if let Some(header) = &l.header {
            c.text(fonts, header, PAD * s, l.header_y, p.muted, full);
        }
        for (i, b) in BUTTONS.iter().enumerate() {
            let r = l.buttons[i];
            let enabled = self.button_enabled(*b);
            if enabled && self.hover == Some(*b) {
                c.fill_rounded(r, 4.0 * s, if self.pressed == Some(*b) { p.pressed } else { p.hover });
            }
            let color = if enabled { p.text } else { with_alpha(p.muted, 0.35) };
            draw_icon(&mut c, *b, r, s, color);
        }
        if let Some((o, y)) = &l.original {
            c.text(fonts, o, PAD * s, *y, p.muted, full);
        }
        let body = l.body_rect;
        match (&self.content.body, &l.body) {
            (Body::Loading, _) => {
                let r = 3.5 * s;
                let cy = body.y + body.h / 2.0;
                let start = if self.content.target.rtl { body.x + body.w - 40.0 * s } else { body.x + 4.0 * s };
                for i in 0..3u32 {
                    let a = if self.anim_phase % 3 == i { 1.0 } else { 0.35 };
                    c.circle(start + i as f32 * 14.0 * s + r, cy, r, with_alpha(p.muted, a));
                }
            }
            (b, Some(layout)) => {
                let color = if matches!(b, Body::Error(_)) { p.error } else { p.text };
                c.text(fonts, layout, body.x, body.y - self.scroll, color, body);
                if self.max_scroll() > 0.0 {
                    let thumb_h = (body.h * body.h / l.body_content_h).max(20.0 * s);
                    let thumb_y = body.y + (body.h - thumb_h) * (self.scroll / self.max_scroll());
                    c.fill_rounded(Rect { x: l.w - 6.0 * s, y: thumb_y, w: 3.0 * s, h: thumb_h }, 1.5 * s, p.scrollbar);
                }
            }
            _ => {}
        }
        if let Some((n, y)) = &l.note {
            c.text(fonts, n, PAD * s, *y, p.muted, full);
        }
        self.surface.present(x, &c);
    }

    fn button_at(&self, px: f32, py: f32) -> Option<Button> {
        BUTTONS.iter().enumerate().find(|(i, _)| self.layout.buttons[*i].contains(px, py)).map(|(_, b)| *b)
    }

    fn activate(&self, b: Button) -> Action {
        if !self.button_enabled(b) {
            return Action::None;
        }
        match (b, &self.content.body) {
            (Button::Copy, Body::Text(t)) => Action::Copy(t.clone()),
            (Button::Replace, Body::Text(t)) => Action::Replace(t.clone()),
            (Button::Open, _) => Action::Open(self.google_url()),
            _ => Action::None,
        }
    }

    fn google_url(&self) -> String {
        let text: String = self.content.original.chars().take(1500).collect();
        format!("https://translate.google.com/?sl=auto&tl={}&text={}&op=translate", self.content.target.code, url_encode(&text))
    }

    /// Handles an event for one of our windows.
    pub fn handle(&mut self, x: &X, fonts: &mut Fonts, keymap: &Keymap, event: &Event) -> Action {
        match event {
            Event::Expose(e) if e.window == self.surface.window && e.count == 0 => self.surface.blit(x),
            Event::Expose(e) => {
                if let Some(t) = self.tooltip.as_ref().filter(|t| t.window() == e.window) {
                    t.surface.blit(x);
                }
            }
            Event::MapNotify(e) if e.window == self.surface.window => {
                crate::log_debug!("popup mapped at {:?}, {}x{}", self.pos, self.surface.w, self.surface.h);
                // Without a window manager nobody else gives us focus.
                let _ = x.conn.set_input_focus(InputFocus::PARENT, self.surface.window, CURRENT_TIME);
                let _ = x.conn.flush();
            }
            Event::FocusIn(e) if e.event == self.surface.window => {
                crate::log_debug!("popup focus in ({:?}, {:?})", e.mode, e.detail);
                self.focused = true;
                self.focused_at.get_or_insert_with(std::time::Instant::now);
            }
            Event::FocusOut(e) if e.event == self.surface.window => {
                let real = e.mode == NotifyMode::NORMAL && !matches!(e.detail, NotifyDetail::INFERIOR | NotifyDetail::POINTER);
                crate::log_debug!("popup focus out ({:?}, {:?})", e.mode, e.detail);
                // Some window managers hand focus back to the previous window right after
                // ours got it: take it back once instead of closing.
                let early = self.focused_at.is_some_and(|t| t.elapsed() < std::time::Duration::from_millis(400));
                if self.focused && real && early && !self.refocused {
                    self.refocused = true;
                    crate::log_debug!("focus lost right after opening: taking it back");
                    let _ = x.conn.set_input_focus(InputFocus::PARENT, self.surface.window, CURRENT_TIME);
                    let _ = x.conn.flush();
                    return Action::None;
                }
                if self.focused && real {
                    return Action::Close;
                }
            }
            Event::ClientMessage(e) if e.window == self.surface.window => {
                if e.format == 32 && e.data.as_data32()[0] == x.atoms.WM_DELETE_WINDOW {
                    return Action::Close;
                }
            }
            Event::MotionNotify(e) if e.event == self.surface.window => {
                let b = self.button_at(f32::from(e.event_x), f32::from(e.event_y));
                if b != self.hover {
                    self.hover = b;
                    if b.is_none() {
                        self.pressed = None;
                    }
                    self.hide_tooltip(x);
                    self.draw(x, fonts);
                    return Action::HoverChanged;
                }
            }
            Event::LeaveNotify(e) if e.event == self.surface.window => {
                if self.hover.take().is_some() {
                    self.pressed = None;
                    self.hide_tooltip(x);
                    self.draw(x, fonts);
                }
            }
            Event::ButtonPress(e) if e.event == self.surface.window => match e.detail {
                1 => {
                    self.hide_tooltip(x);
                    self.pressed = self.button_at(f32::from(e.event_x), f32::from(e.event_y));
                    if self.pressed.is_some() {
                        self.draw(x, fonts);
                    }
                }
                4 => self.scroll_by(x, fonts, -self.style.font_size * self.s * 3.0),
                5 => self.scroll_by(x, fonts, self.style.font_size * self.s * 3.0),
                _ => {}
            },
            Event::ButtonRelease(e) if e.event == self.surface.window && e.detail == 1 => {
                let at = self.button_at(f32::from(e.event_x), f32::from(e.event_y));
                let pressed = self.pressed.take();
                if pressed.is_some() {
                    self.draw(x, fonts);
                }
                if let (Some(b), true) = (at, at == pressed) {
                    return self.activate(b);
                }
            }
            Event::KeyPress(e) if e.event == self.surface.window => {
                let sym = keymap.keysym(e.detail);
                let ctrl = u16::from(e.state) & 0x04 != 0;
                let line = self.style.font_size * self.s * 1.4;
                let page = self.layout.body_rect.h * 0.9;
                match sym {
                    XK_ESCAPE => return Action::Close,
                    XK_RETURN | XK_KP_ENTER => return self.activate(Button::Replace),
                    XK_C if ctrl => return self.activate(Button::Copy),
                    XK_UP => self.scroll_by(x, fonts, -line),
                    XK_DOWN => self.scroll_by(x, fonts, line),
                    XK_PAGE_UP => self.scroll_by(x, fonts, -page),
                    XK_PAGE_DOWN => self.scroll_by(x, fonts, page),
                    XK_HOME => self.scroll_by(x, fonts, -f32::MAX / 4.0),
                    XK_END => self.scroll_by(x, fonts, f32::MAX / 4.0),
                    _ => {}
                }
            }
            _ => {}
        }
        Action::None
    }

    /// Shows the tooltip of the button under the pointer (after the hover delay).
    pub fn show_tooltip(&mut self, x: &X, fonts: &mut Fonts) {
        self.hide_tooltip(x);
        let Some(b) = self.hover else { return };
        let i = BUTTONS.iter().position(|x| *x == b).unwrap_or(0);
        let r = self.layout.buttons[i];
        let at = (self.pos.0 + (r.x + r.w / 2.0) as i32, self.pos.1 + (r.y + r.h) as i32 + (4.0 * self.s) as i32);
        match Bubble::show(x, fonts, b.tooltip(self.replace_pastes), &self.style, BubblePlace::Below(at)) {
            Ok(t) => self.tooltip = Some(t),
            Err(e) => crate::log_error!("tooltip: {e}"),
        }
    }

    fn hide_tooltip(&mut self, x: &X) {
        if let Some(t) = self.tooltip.take() {
            t.destroy(x);
        }
    }

    pub fn destroy(mut self, x: &X) {
        self.hide_tooltip(x);
        self.surface.destroy(x);
    }
}

fn background(c: &mut Canvas, argb: bool, full: Rect, s: f32, p: &Palette) {
    if argb {
        let r = Rect { x: 0.5, y: 0.5, w: full.w - 1.0, h: full.h - 1.0 };
        c.fill_rounded(r, RADIUS * s, p.bg);
        c.stroke_rounded(r, RADIUS * s, 1.0, p.border);
    } else {
        c.fill_rounded(full, 0.0, p.bg);
        c.stroke_rounded(Rect { x: 0.5, y: 0.5, w: full.w - 1.0, h: full.h - 1.0 }, 0.0, 1.0, p.border);
    }
}

/// The button icons, drawn as lines in a 12×12 box around the button's center.
fn draw_icon(c: &mut Canvas, b: Button, r: Rect, s: f32, color: Rgba) {
    let (cx, cy) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
    let p = |dx: f32, dy: f32| (cx + dx * s, cy + dy * s);
    let w = 1.4 * s;
    match b {
        Button::Copy => {
            // Back sheet (only the part not covered), front sheet.
            c.lines(&[&[p(-2.0, 3.5), p(-6.0, 3.5), p(-6.0, -6.0), p(2.5, -6.0), p(2.5, -2.0)]], w, color);
            c.stroke_rounded(Rect { x: cx - 2.0 * s, y: cy - 2.0 * s, w: 8.0 * s, h: 9.0 * s }, 1.5 * s, w, color);
        }
        Button::Replace => {
            c.lines(&[&[p(-6.0, -3.0), p(6.0, -3.0)], &[p(3.0, -6.0), p(6.0, -3.0), p(3.0, 0.0)]], w, color);
            c.lines(&[&[p(6.0, 3.0), p(-6.0, 3.0)], &[p(-3.0, 0.0), p(-6.0, 3.0), p(-3.0, 6.0)]], w, color);
        }
        Button::Open => {
            c.lines(&[&[p(-1.0, -6.0), p(-6.0, -6.0), p(-6.0, 6.0), p(6.0, 6.0), p(6.0, 1.0)]], w, color);
            c.lines(&[&[p(-1.0, 1.0), p(6.0, -6.0)], &[p(1.0, -6.0), p(6.0, -6.0), p(6.0, -1.0)]], w, color);
        }
    }
}

// ------------------------------------------------------------------------------------------------
// Bubbles: hints ("Nothing selected") and tooltips. They never take focus.
// ------------------------------------------------------------------------------------------------

pub enum BubblePlace {
    /// Centered below this point.
    Below((i32, i32)),
    /// Near the pointer, or centered on the monitor without one.
    Near(Option<(i32, i32)>),
}

pub struct Bubble {
    surface: Surface,
}

impl Bubble {
    pub fn show(x: &X, fonts: &mut Fonts, text: &str, style: &Style, place_at: BubblePlace) -> Result<Bubble, Error> {
        let s = x.dpi() / 96.0;
        let mut b = fonts.buffer(text, (SMALL_FONT + 0.5) * s, HINT_MAX_W * s);
        let (tw, th) = Fonts::measure(&b);
        fonts.set_width(&mut b, tw.max(1.0));
        let (w, h) = ((tw + 2.0 * HINT_PAD * s).ceil() as i32, (th + 2.0 * HINT_PAD * s).ceil() as i32);
        let (pos, area_point) = match place_at {
            BubblePlace::Below((bx, by)) => ((bx - w / 2, by), Some((bx, by))),
            BubblePlace::Near(p) => ((0, 0), p),
        };
        let area = monitor_area(x, area_point);
        let (px, py) = match place_at {
            BubblePlace::Below(_) => {
                let (ax0, ay0, aw, ah) = area;
                (pos.0.min(ax0 + aw - w).max(ax0), pos.1.min(ay0 + ah - h).max(ay0))
            }
            BubblePlace::Near(p) => place(area, p, w, h, s),
        };
        let mut surface = Surface::create(x, (px, py, w as u16, h as u16), true, EventMask::EXPOSURE)?;
        let a = &x.atoms;
        let _ = x.conn.change_property32(PropMode::REPLACE, surface.window, a._NET_WM_WINDOW_TYPE, AtomEnum::ATOM, &[a._NET_WM_WINDOW_TYPE_TOOLTIP]);
        x.conn.map_window(surface.window)?;
        let _ = x.conn.configure_window(surface.window, &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE));
        let Some(mut c) = Canvas::new(w as u32, h as u32) else { return Err("canvas".into()) };
        let p = palette(style);
        let full = Rect { x: 0.0, y: 0.0, w: w as f32, h: h as f32 };
        background(&mut c, surface.argb, full, s, p);
        c.text(fonts, &b, HINT_PAD * s, HINT_PAD * s, p.text, full);
        surface.present(x, &c);
        Ok(Bubble { surface })
    }

    pub fn window(&self) -> Window {
        self.surface.window
    }

    pub fn redraw(&self, x: &X) {
        self.surface.blit(x);
    }

    pub fn destroy(self, x: &X) {
        self.surface.destroy(x);
    }
}

/// `true` if the key event is the hotkey (with any Lock/NumLock state).
pub fn is_hotkey_event(e: &KeyPressEvent, keycode: u8, mods: u16) -> bool {
    e.detail == keycode && u16::from(e.state) & keys::RELEVANT_MODS == mods
}
