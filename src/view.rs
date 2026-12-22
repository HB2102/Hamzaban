//! What a popup shows, on every platform. The windows that show it are in `popup` (Windows)
//! and `linux::popup`.

use crate::detect::Language;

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
    #[cfg_attr(not(windows), allow(dead_code))]
    pub source: &'static Language,
    pub target: &'static Language,
    pub provider: Option<String>,
    pub body: Body,
    /// The (possibly shortened) selected text.
    pub original: String,
    /// Set when the selection was shortened to `max_chars`.
    pub truncated_to: Option<usize>,
}
