//! Settings: `%APPDATA%\<App>\config.toml`.
//!
//! Besides parsing, this module has small *line-based* editors for the config file, so the app
//! can change a value (e.g. replace a plain-text API key with `"<stored>"`) while keeping the
//! user's comments and formatting intact.

use std::collections::BTreeMap;

use serde::Deserialize;

use crate::hotkey::DEFAULT_HOTKEY;

/// The value written in place of an API key that was moved into the encrypted store.
pub const STORED: &str = "<stored>";

pub const BUILTIN_FREE: &[&str] = &["google_free", "bing_free", "mymemory"];
/// Provider types that take the user's own key (and can be set via "Set API key…").
pub const KEY_TYPES: &[&str] = &["google_cloud", "microsoft", "deepl", "llm", "custom"];

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Config {
    pub hotkey: String,
    pub chain: Vec<String>,
    pub cooldown_minutes: u64,
    /// Providers switched off from the tray menu (kept in the chain, but skipped).
    pub disabled_providers: Vec<String>,
    pub providers: Vec<ProviderConfig>,
    pub mymemory: MyMemoryConfig,
    pub max_chars: usize,
    pub show_original: bool,
    pub show_empty_hint: bool,
    pub auto_close_seconds: u64,
    pub font: String,
    pub font_size: f32,
    pub theme: String,
    pub disable_in_fullscreen: bool,
    pub excluded_apps: Vec<String>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            hotkey: DEFAULT_HOTKEY.into(),
            chain: BUILTIN_FREE.iter().map(|s| s.to_string()).collect(),
            cooldown_minutes: 10,
            disabled_providers: Vec::new(),
            providers: Vec::new(),
            mymemory: MyMemoryConfig::default(),
            max_chars: 5000,
            show_original: false,
            show_empty_hint: true,
            auto_close_seconds: 0,
            font: DEFAULT_FONT.into(),
            font_size: 15.0,
            theme: "system".into(),
            disable_in_fullscreen: true,
            excluded_apps: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct MyMemoryConfig {
    pub email: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct ProviderConfig {
    pub id: String,
    /// One of the built-in types (`deepl`, `llm`, `custom`, ...). Defaults to `id`.
    #[serde(rename = "type")]
    pub kind: String,
    pub enabled: bool,
    pub api_key: Option<String>,
    pub api_key_env: Option<String>,
    // llm
    pub base_url: String,
    pub model: String,
    // microsoft
    pub region: String,
    // custom
    pub method: String,
    pub url: String,
    pub headers: BTreeMap<String, String>,
    pub body: Option<String>,
    pub result_path: String,
    pub lang_map: BTreeMap<String, String>,
}

impl Default for ProviderConfig {
    fn default() -> Self {
        ProviderConfig {
            id: String::new(),
            kind: String::new(),
            enabled: true,
            api_key: None,
            api_key_env: None,
            base_url: String::new(),
            model: String::new(),
            region: String::new(),
            method: "POST".into(),
            url: String::new(),
            headers: BTreeMap::new(),
            body: None,
            result_path: String::new(),
            lang_map: BTreeMap::new(),
        }
    }
}

impl ProviderConfig {
    pub fn kind(&self) -> &str {
        if self.kind.is_empty() {
            &self.id
        } else {
            &self.kind
        }
    }
}

impl Config {
    pub fn parse(text: &str) -> Result<Config, String> {
        let mut cfg: Config = toml::from_str(text).map_err(|e| e.to_string().trim().to_owned())?;
        cfg.chain.retain(|id| !id.trim().is_empty());
        if !(6.0..=48.0).contains(&cfg.font_size) {
            cfg.font_size = 15.0;
        }
        if cfg.max_chars == 0 {
            cfg.max_chars = 5000;
        }
        for p in &mut cfg.providers {
            p.id = p.id.trim().to_owned();
        }
        Ok(cfg)
    }

    pub fn provider(&self, id: &str) -> Option<&ProviderConfig> {
        self.providers.iter().find(|p| p.id == id)
    }

    /// Whether `id` is switched on (not in `disabled_providers` and not `enabled = false`).
    pub fn is_enabled(&self, id: &str) -> bool {
        !self.disabled_providers.iter().any(|d| d == id) && self.provider(id).map_or(true, |p| p.enabled)
    }
}

#[cfg(windows)]
pub const DEFAULT_FONT: &str = "Segoe UI";
/// Resolved with fontconfig to the desktop's sans-serif font.
#[cfg(not(windows))]
pub const DEFAULT_FONT: &str = "sans-serif";

/// [`DEFAULT_CONFIG`] with this platform's hotkey and font.
pub fn default_config() -> String {
    DEFAULT_CONFIG
        .replacen("hotkey = \"Ctrl+Alt+T\"", &format!("hotkey = \"{DEFAULT_HOTKEY}\""), 1)
        .replacen("font = \"Segoe UI\"", &format!("font = \"{DEFAULT_FONT}\""), 1)
}

pub const DEFAULT_CONFIG: &str = r#"# Hamzaban settings
# Changes take effect after "Reload settings" in the tray menu.

hotkey = "Ctrl+Alt+T"            # modifiers: Ctrl, Alt, Shift, Win; key: A-Z, 0-9, F1-F24, Space, ...

# Providers are tried in this order until one works.
chain = ["google_free", "bing_free", "mymemory"]
disabled_providers = []          # switched off from the tray menu ("Translation providers")
cooldown_minutes = 10            # skip a provider for a while after it rate-limits or rejects the key

max_chars = 5000
show_original = false
show_empty_hint = true
auto_close_seconds = 0           # 0 = stay open until Esc / click outside
font = "Segoe UI"
font_size = 15
theme = "system"                 # "system", "light", "dark"
disable_in_fullscreen = true
excluded_apps = []               # e.g. ["valorant.exe", "cs2.exe"]

# ---------------------------------------------------------------------------------------------
# Tables go below this line: in TOML, every plain `key = value` after a [table] header belongs to
# that table, so keep the settings above.
#
# [mymemory]
# email = ""                     # optional, raises MyMemory's free daily limit
#
# Optional: your own providers. Add their id to `chain` to use them.
# [[providers]]
# id = "deepl"
# type = "deepl"
# api_key = "paste-your-key-here"   # will be encrypted and replaced with "<stored>" on next start
#
# [[providers]]
# id = "gpt"
# type = "llm"
# base_url = "https://api.openai.com/v1"
# model = "gpt-4o-mini"
# api_key_env = "OPENAI_API_KEY"
#
# [[providers]]
# id = "my_api"
# type = "custom"
# method = "POST"                                  # GET or POST
# url = "https://example.com/translate?to={target}"
# headers = { "Authorization" = "Bearer {key}", "Content-Type" = "application/json" }
# body = '{"text": {text_json}, "source": "{source}", "target": "{target}"}'
# result_path = "data.translation"                 # dot path; array indexes like "translations.0.text"
# lang_map = { fa = "pes" }                        # optional: other language codes
"#;

/// A provider that an API key can be set for ("Set API key…" in the tray menu).
#[derive(Clone, Debug)]
pub struct KeyTarget {
    pub id: String,
    pub kind: String,
    /// Not yet in config.toml: a `[[providers]]` block will be added when the key is stored.
    pub new: bool,
}

impl KeyTarget {
    pub fn label(&self) -> String {
        if self.new {
            format!("{} (add new)", self.id)
        } else if self.id == self.kind {
            self.id.clone()
        } else {
            format!("{} ({})", self.id, self.kind)
        }
    }
}

/// The configured providers that take a key, plus DeepL, Google Cloud and Microsoft if missing.
pub fn key_targets(cfg: &Config) -> Vec<KeyTarget> {
    let mut v: Vec<KeyTarget> = cfg
        .providers
        .iter()
        .filter(|p| !p.id.is_empty() && KEY_TYPES.contains(&p.kind()))
        .map(|p| KeyTarget { id: p.id.clone(), kind: p.kind().to_owned(), new: false })
        .collect();
    for kind in ["deepl", "google_cloud", "microsoft"] {
        if !v.iter().any(|e| e.id == kind) {
            v.push(KeyTarget { id: kind.into(), kind: kind.into(), new: true });
        }
    }
    v
}

/// Saves `key` in the key store and points the config at it. A new provider is added to the
/// config and put first in the chain. The caller reloads the settings afterwards.
pub fn store_api_key(target: &KeyTarget, key: &str) -> Result<(), String> {
    let key = key.trim();
    if key.is_empty() {
        return Err("Paste an API key first.".into());
    }
    let mut secrets = crate::secrets::Secrets::load();
    secrets.set(&target.id, key);
    secrets.save().map_err(|e| {
        crate::log_error!("could not save the API key: {e}");
        "Could not save the key. See the log for details.".to_owned()
    })?;
    let edited = edit_file(|text| {
        if target.new {
            let mut out = append_provider_block(text, &target.id, &target.kind);
            if let Ok(cfg) = Config::parse(text) {
                let mut chain = cfg.chain.clone();
                if !chain.contains(&target.id) {
                    chain.insert(0, target.id.clone());
                }
                out = set_top_level_array(&out, "chain", &chain);
            }
            out
        } else {
            set_provider_value(text, &target.id, "api_key", &format!("\"{STORED}\"")).unwrap_or_else(|| text.to_owned())
        }
    });
    if let Err(e) = edited {
        crate::log_error!("could not update config.toml: {e}");
    }
    crate::log_info!("API key saved for provider {}", target.id);
    Ok(())
}

/// Turns the provider at `index` in the chain on or off in config.toml (the tray's provider
/// list). `None` if there is no such provider. The caller reloads the settings afterwards.
pub fn toggle_provider(cfg: &Config, index: usize) -> Option<Result<(), String>> {
    let id = cfg.chain.get(index)?.clone();
    let enabled = cfg.is_enabled(&id);
    let block_disabled = cfg.provider(&id).is_some_and(|p| !p.enabled);
    let mut list: Vec<String> = cfg.disabled_providers.iter().filter(|d| **d != id).cloned().collect();
    if enabled {
        list.push(id.clone());
    }
    Some(edit_file(|text| {
        let mut out = set_top_level_array(text, "disabled_providers", &list);
        if !enabled && block_disabled {
            out = set_provider_value(&out, &id, "enabled", "true").unwrap_or(out);
        }
        out
    }))
}

/// Result of [`load`].
pub struct Loaded {
    pub config: Config,
    /// The config file didn't exist and was just created with defaults.
    pub first_run: bool,
    /// Why the file couldn't be used (the defaults are used instead).
    pub error: Option<String>,
}

/// Reads the config file, creating it with commented defaults on first run, and moves any
/// plain-text API keys into the encrypted store. Never fails: on any problem the defaults are used.
pub fn load() -> Loaded {
    let path = crate::paths::config_file();
    let mut first_run = false;
    if !path.exists() {
        first_run = true;
        let _ = std::fs::create_dir_all(crate::paths::data_dir());
        if let Err(e) = std::fs::write(&path, default_config()) {
            crate::log_error!("could not create {}: {e}", path.display());
        }
    }
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t.trim_start_matches('\u{FEFF}').to_owned(),
        Err(e) => {
            return Loaded { config: Config::default(), first_run, error: Some(format!("could not read config: {e}")) };
        }
    };
    let text = migrate_plain_keys(&path, text);
    match Config::parse(&text) {
        Ok(config) => Loaded { config, first_run, error: None },
        Err(e) => Loaded { config: Config::default(), first_run, error: Some(format!("invalid config.toml, using defaults: {e}")) },
    }
}

/// Moves `api_key = "..."` values into `secrets.bin` and rewrites them as `"<stored>"`.
fn migrate_plain_keys(path: &std::path::Path, text: String) -> String {
    let (rewritten, keys) = extract_plain_keys(&text);
    if keys.is_empty() {
        return text;
    }
    let mut secrets = crate::secrets::Secrets::load();
    for k in &keys {
        secrets.set(&k.provider_id, &k.key);
    }
    if let Err(e) = secrets.save() {
        crate::log_error!("could not save API keys to the encrypted store: {e}");
        return text;
    }
    match std::fs::write(path, &rewritten) {
        Ok(()) => {
            let ids: Vec<&str> = keys.iter().map(|k| k.provider_id.as_str()).collect();
            crate::log_info!("moved API key(s) for {} into the encrypted store", ids.join(", "));
            rewritten
        }
        Err(e) => {
            crate::log_error!("could not rewrite config after storing keys: {e}");
            text
        }
    }
}

/// Edits the config file in place with `edit`. Used by the tray menu and the API-key dialog.
pub fn edit_file(edit: impl FnOnce(&str) -> String) -> Result<(), String> {
    let path = crate::paths::config_file();
    let text = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
    let new_text = edit(text.trim_start_matches('\u{FEFF}'));
    std::fs::write(&path, new_text).map_err(|e| e.to_string())
}

/// The API key for a provider, in this order: a plain `api_key` (one that couldn't be moved to
/// the store yet), the encrypted store, then `api_key_env`.
pub fn resolve_key(cfg: &Config, secrets: &crate::secrets::Secrets, id: &str) -> Option<String> {
    let pc = cfg.provider(id);
    if let Some(k) = pc.and_then(|p| p.api_key.as_deref()) {
        if k != STORED && !k.trim().is_empty() {
            return Some(k.trim().to_owned());
        }
    }
    if let Some(k) = secrets.get(id) {
        return Some(k.to_owned());
    }
    let var = pc.and_then(|p| p.api_key_env.as_deref()).filter(|v| !v.is_empty())?;
    std::env::var(var).ok().map(|v| v.trim().to_owned()).filter(|v| !v.is_empty())
}

// ------------------------------------------------------------------------------------------------
// Line-based editing
// ------------------------------------------------------------------------------------------------

/// A plain-text API key found in the config.
#[derive(Debug, PartialEq)]
pub struct PlainKey {
    pub provider_id: String,
    pub key: String,
}

struct Line<'a> {
    text: &'a str,
    /// Index of the `[[providers]]` block this line belongs to, if any.
    block: Option<usize>,
    /// Whether the line is before the first table header (a top-level key).
    top_level: bool,
}

fn lines_with_blocks(text: &str) -> (Vec<Line<'_>>, Vec<Option<String>>) {
    let mut lines = Vec::new();
    let mut block_ids: Vec<Option<String>> = Vec::new();
    let mut current: Option<usize> = None;
    let mut top_level = true;
    for raw in text.split_inclusive('\n') {
        let t = raw.trim();
        if t.starts_with('[') {
            top_level = false;
            current = if t.starts_with("[[") && t.trim_start_matches('[').trim_start().starts_with("providers") {
                block_ids.push(None);
                Some(block_ids.len() - 1)
            } else {
                None
            };
        } else if let (Some(b), Some(("id", v))) = (current, key_value(raw)) {
            block_ids[b] = parse_toml_string(v);
        }
        lines.push(Line { text: raw, block: current, top_level });
    }
    (lines, block_ids)
}

/// Splits `key = value  # comment` into `("key", "value  # comment")`.
fn key_value(line: &str) -> Option<(&str, &str)> {
    let t = line.trim_start();
    if t.starts_with('#') {
        return None;
    }
    let (k, v) = t.split_once('=')?;
    Some((k.trim().trim_matches('"'), v.trim_end_matches(['\n', '\r'])))
}

/// Parses a TOML value that should be a string (handles escapes, literal strings, comments).
fn parse_toml_string(value: &str) -> Option<String> {
    let table: toml::Table = toml::from_str(&format!("v = {value}")).ok()?;
    table.get("v")?.as_str().map(str::to_owned)
}

/// Returns the trailing `# comment` (with its leading whitespace) of a value, if any.
fn trailing_comment(value: &str) -> &str {
    let mut in_basic = false;
    let mut in_literal = false;
    let mut escaped = false;
    for (i, c) in value.char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\\' if in_basic => escaped = true,
            '"' if !in_literal => in_basic = !in_basic,
            '\'' if !in_basic => in_literal = !in_literal,
            '#' if !in_basic && !in_literal => {
                let start = value[..i].trim_end().len();
                return &value[start..];
            }
            _ => {}
        }
    }
    ""
}

fn line_ending(line: &str) -> &str {
    if line.ends_with("\r\n") {
        "\r\n"
    } else if line.ends_with('\n') {
        "\n"
    } else {
        ""
    }
}

fn indent(line: &str) -> &str {
    &line[..line.len() - line.trim_start().len()]
}

/// Finds `api_key = "..."` lines inside `[[providers]]` blocks whose value is a real key,
/// returns the keys and the config text with those values replaced by `"<stored>"`.
/// Comments and formatting elsewhere are kept as they are.
pub fn extract_plain_keys(text: &str) -> (String, Vec<PlainKey>) {
    let (lines, ids) = lines_with_blocks(text);
    let mut out = String::with_capacity(text.len());
    let mut keys = Vec::new();
    for line in &lines {
        let found = line.block.and_then(|b| {
            let (k, v) = key_value(line.text)?;
            if k != "api_key" {
                return None;
            }
            let key = parse_toml_string(v)?;
            let id = ids[b].clone()?;
            (!key.trim().is_empty() && key != STORED).then_some((id, key.trim().to_owned(), v))
        });
        match found {
            Some((provider_id, key, value)) => {
                out.push_str(&format!(
                    "{}api_key = \"{STORED}\"{}{}",
                    indent(line.text),
                    trailing_comment(value),
                    line_ending(line.text)
                ));
                keys.push(PlainKey { provider_id, key });
            }
            None => out.push_str(line.text),
        }
    }
    (out, keys)
}

fn toml_array(values: &[String]) -> String {
    let items: Vec<String> = values.iter().map(|v| crate::encode::json_string(v)).collect();
    format!("[{}]", items.join(", "))
}

/// Sets a top-level array (e.g. `chain` or `disabled_providers`) to `values`, replacing the
/// existing assignment (even one spanning several lines) or inserting a new line.
pub fn set_top_level_array(text: &str, key: &str, values: &[String]) -> String {
    let (lines, _) = lines_with_blocks(text);
    let new_value = toml_array(values);
    let mut out = String::with_capacity(text.len() + 64);
    let mut i = 0;
    let mut replaced = false;
    while i < lines.len() {
        let line = &lines[i];
        if !replaced && line.top_level && key_value(line.text).is_some_and(|(k, _)| k == key) {
            // Find where the array ends (bracket balance outside strings/comments).
            let mut depth = 0i32;
            let mut end = i;
            for (j, l) in lines.iter().enumerate().skip(i) {
                let code = if j == i { key_value(l.text).map_or("", |(_, v)| v) } else { l.text };
                let code = &code[..code.len() - trailing_comment(code).len()];
                depth += bracket_balance(code);
                end = j;
                if depth <= 0 {
                    break;
                }
            }
            let first_value = key_value(line.text).map_or("", |(_, v)| v);
            let comment = if end == i { trailing_comment(first_value) } else { "" };
            let ending = line_ending(lines[end].text);
            out.push_str(&format!("{}{key} = {new_value}{comment}{ending}", indent(line.text)));
            i = end + 1;
            replaced = true;
            continue;
        }
        out.push_str(line.text);
        i += 1;
    }
    if replaced {
        return out;
    }
    // Not present: insert after the `chain` line if there is one, else before the first table.
    let (lines, _) = lines_with_blocks(text);
    let insert_after = lines
        .iter()
        .position(|l| l.top_level && key_value(l.text).is_some_and(|(k, v)| k == "chain" && bracket_balance(v) == 0));
    let insert_before = lines.iter().position(|l| !l.top_level);
    let new_line = format!("{key} = {new_value}\n");
    let mut out = String::with_capacity(text.len() + new_line.len());
    for (idx, l) in lines.iter().enumerate() {
        if insert_after.is_none() && insert_before == Some(idx) {
            out.push_str(&new_line);
        }
        out.push_str(l.text);
        if insert_after == Some(idx) {
            if !l.text.ends_with('\n') {
                out.push('\n');
            }
            out.push_str(&new_line);
        }
    }
    if insert_after.is_none() && insert_before.is_none() {
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        out.push_str(&new_line);
    }
    out
}

fn bracket_balance(code: &str) -> i32 {
    let mut depth = 0;
    let mut in_basic = false;
    let mut in_literal = false;
    let mut escaped = false;
    for c in code.chars() {
        match c {
            _ if escaped => escaped = false,
            '\\' if in_basic => escaped = true,
            '"' if !in_literal => in_basic = !in_basic,
            '\'' if !in_basic => in_literal = !in_literal,
            '[' if !in_basic && !in_literal => depth += 1,
            ']' if !in_basic && !in_literal => depth -= 1,
            _ => {}
        }
    }
    depth
}

/// Sets `key = value_literal` inside the `[[providers]]` block with the given id, replacing an
/// existing line or adding one right after the `id` line. Returns `None` if there is no such block.
pub fn set_provider_value(text: &str, provider_id: &str, key: &str, value_literal: &str) -> Option<String> {
    let (lines, ids) = lines_with_blocks(text);
    let block = ids.iter().position(|id| id.as_deref() == Some(provider_id))?;
    let existing = lines
        .iter()
        .position(|l| l.block == Some(block) && key_value(l.text).is_some_and(|(k, _)| k == key));
    let id_line = lines
        .iter()
        .position(|l| l.block == Some(block) && key_value(l.text).is_some_and(|(k, _)| k == "id"))?;
    let mut out = String::with_capacity(text.len() + 32);
    for (i, l) in lines.iter().enumerate() {
        if Some(i) == existing {
            let comment = key_value(l.text).map_or("", |(_, v)| trailing_comment(v));
            out.push_str(&format!("{}{key} = {value_literal}{comment}{}", indent(l.text), line_ending(l.text)));
            continue;
        }
        out.push_str(l.text);
        if existing.is_none() && i == id_line {
            if !l.text.ends_with('\n') {
                out.push('\n');
            }
            out.push_str(&format!("{}{key} = {value_literal}{}", indent(l.text), match line_ending(l.text) { "" => "\n", e => e }));
        }
    }
    Some(out)
}

/// Appends a new `[[providers]]` block whose key lives in the encrypted store.
pub fn append_provider_block(text: &str, provider_id: &str, kind: &str) -> String {
    let mut out = text.to_owned();
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(&format!(
        "\n[[providers]]\nid = {}\ntype = {}\napi_key = \"{STORED}\"\n",
        crate::encode::json_string(provider_id),
        crate::encode::json_string(kind)
    ));
    if kind == "llm" {
        out.push_str("base_url = \"https://api.openai.com/v1\"\nmodel = \"gpt-4o-mini\"\n");
    }
    if kind == "microsoft" {
        out.push_str("region = \"\"                    # your Azure resource region, e.g. \"westeurope\"\n");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_parses_to_defaults() {
        let cfg = Config::parse(DEFAULT_CONFIG).unwrap();
        assert_eq!(cfg.hotkey, "Ctrl+Alt+T");
        assert_eq!(cfg.chain, vec!["google_free", "bing_free", "mymemory"]);
        assert_eq!(cfg.cooldown_minutes, 10);
        assert_eq!(cfg.font_size, 15.0);
        assert!(cfg.providers.is_empty());
        assert!(cfg.show_empty_hint && cfg.disable_in_fullscreen && !cfg.show_original);
    }

    #[test]
    fn invalid_config_is_an_error_not_a_panic() {
        assert!(Config::parse("hotkey = [").is_err());
        assert!(Config::parse("max_chars = \"lots\"").is_err());
        assert!(Config::parse("").is_ok());
    }

    #[test]
    fn parses_providers() {
        let text = r#"
chain = ["gpt", "google_free"]
[[providers]]
id = "gpt"
type = "llm"
base_url = "http://localhost:11434/v1"
model = "qwen"

[[providers]]
id = "deepl"
enabled = false
headers = { "X-A" = "1" }
"#;
        let cfg = Config::parse(text).unwrap();
        assert_eq!(cfg.providers.len(), 2);
        assert_eq!(cfg.provider("gpt").unwrap().kind(), "llm");
        assert_eq!(cfg.provider("deepl").unwrap().kind(), "deepl");
        assert!(!cfg.is_enabled("deepl"));
        assert!(cfg.is_enabled("google_free"));
    }

    const WITH_KEYS: &str = "# my settings\r\nhotkey = \"Ctrl+Alt+T\"   # keep me\r\n\r\n[[providers]]\r\napi_key = \"sk-abc123\"   # pasted today\r\nid = \"gpt\"\r\ntype = \"llm\"\r\n\r\n[[providers]]\r\nid = \"deepl\"\r\n  api_key = 'xyz:fx'\r\n\r\n[[providers]]\r\nid = \"done\"\r\napi_key = \"<stored>\"\r\n# api_key = \"commented-out\"\r\n";

    #[test]
    fn detects_plain_keys_and_keeps_comments() {
        let (rewritten, keys) = extract_plain_keys(WITH_KEYS);
        assert_eq!(
            keys,
            vec![
                PlainKey { provider_id: "gpt".into(), key: "sk-abc123".into() },
                PlainKey { provider_id: "deepl".into(), key: "xyz:fx".into() },
            ]
        );
        assert!(!rewritten.contains("sk-abc123"));
        assert!(!rewritten.contains("xyz:fx"));
        assert!(rewritten.contains("# my settings\r\n"));
        assert!(rewritten.contains("hotkey = \"Ctrl+Alt+T\"   # keep me\r\n"));
        assert!(rewritten.contains("api_key = \"<stored>\"   # pasted today\r\n"));
        assert!(rewritten.contains("  api_key = \"<stored>\"\r\n"));
        assert!(rewritten.contains("# api_key = \"commented-out\""));
        // Only the key lines changed.
        assert_eq!(rewritten.lines().count(), WITH_KEYS.lines().count());
        // Second run finds nothing.
        let (again, none) = extract_plain_keys(&rewritten);
        assert!(none.is_empty());
        assert_eq!(again, rewritten);
        // Result is still valid TOML.
        let cfg = Config::parse(&rewritten).unwrap();
        assert_eq!(cfg.provider("gpt").unwrap().api_key.as_deref(), Some(STORED));
    }

    #[test]
    fn keys_outside_provider_blocks_are_ignored() {
        let text = "api_key = \"top\"\n[mymemory]\napi_key = \"x\"\n";
        let (out, keys) = extract_plain_keys(text);
        assert!(keys.is_empty());
        assert_eq!(out, text);
    }

    #[test]
    fn set_array_replaces_single_and_multi_line() {
        let text = "a = 1\ndisabled_providers = []   # tray\nb = 2\n";
        let out = set_top_level_array(text, "disabled_providers", &["bing_free".into()]);
        assert_eq!(out, "a = 1\ndisabled_providers = [\"bing_free\"]   # tray\nb = 2\n");

        let text = "chain = [\n  \"a\", # first\n  \"b\",\n]\nx = 1\n[[providers]]\nid = \"a\"\n";
        let out = set_top_level_array(text, "chain", &["b".into(), "a".into()]);
        assert_eq!(out, "chain = [\"b\", \"a\"]\nx = 1\n[[providers]]\nid = \"a\"\n");
        assert_eq!(Config::parse(&out).unwrap().chain, vec!["b", "a"]);
    }

    #[test]
    fn set_array_inserts_when_missing() {
        let text = "chain = [\"a\"]\nfont = \"x\"\n[mymemory]\nemail = \"\"\n";
        let out = set_top_level_array(text, "disabled_providers", &["a".into()]);
        assert_eq!(out, "chain = [\"a\"]\ndisabled_providers = [\"a\"]\nfont = \"x\"\n[mymemory]\nemail = \"\"\n");

        let text = "font = \"x\"\n[mymemory]\nemail = \"\"\n";
        let out = set_top_level_array(text, "chain", &["a".into()]);
        assert_eq!(out, "font = \"x\"\nchain = [\"a\"]\n[mymemory]\nemail = \"\"\n");
        assert!(Config::parse(&out).is_ok());

        assert_eq!(set_top_level_array("x = 1", "chain", &[]), "x = 1\nchain = []\n");
    }

    #[test]
    fn set_array_ignores_keys_inside_tables() {
        let text = "[[providers]]\nid = \"p\"\nchain = [\"inner\"]\n";
        let out = set_top_level_array(text, "chain", &["x".into()]);
        assert!(out.starts_with("chain = [\"x\"]\n[[providers]]"));
        assert!(out.contains("chain = [\"inner\"]"));
    }

    #[test]
    fn provider_value_edit() {
        let text = "[[providers]]\nid = \"deepl\"\nenabled = false # off\n\n[[providers]]\nid = \"gpt\"\n";
        let out = set_provider_value(text, "deepl", "enabled", "true").unwrap();
        assert!(out.contains("enabled = true # off\n"));
        let out = set_provider_value(&out, "gpt", "enabled", "false").unwrap();
        assert!(out.ends_with("id = \"gpt\"\nenabled = false\n"));
        assert!(set_provider_value(text, "missing", "enabled", "true").is_none());
        let cfg = Config::parse(&out).unwrap();
        assert!(cfg.is_enabled("deepl") && !cfg.is_enabled("gpt"));
    }

    #[test]
    fn append_block() {
        let out = append_provider_block(DEFAULT_CONFIG, "deepl", "deepl");
        let cfg = Config::parse(&out).unwrap();
        let p = cfg.provider("deepl").unwrap();
        assert_eq!(p.api_key.as_deref(), Some(STORED));
        assert_eq!(p.kind(), "deepl");
        // Top-level settings are unaffected.
        assert_eq!(cfg.max_chars, 5000);
    }
}
