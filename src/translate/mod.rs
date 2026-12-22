//! Translation providers, the fallback chain, cooldowns and the in-memory cache.

pub mod bing_free;
pub mod cache;
pub mod custom;
pub mod deepl;
pub mod google_cloud;
pub mod google_free;
pub mod llm;
pub mod microsoft;
pub mod mymemory;

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::detect::Language;
use crate::http;
use cache::LruCache;

/// What a provider is asked to do.
pub struct Request<'a> {
    pub text: &'a str,
    pub source: &'static Language,
    pub target: &'static Language,
    /// How long this provider may take, at most.
    pub timeout: Duration,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Translation {
    pub text: String,
    /// The source language as detected by the service, if it reported one (ISO code, lowercase).
    pub detected: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ProviderError {
    /// DNS failure, connection refused/reset, TLS failure...
    Network(String),
    Timeout,
    /// HTTP 429 or the service said its quota is used up.
    RateLimited(String),
    /// HTTP 401/403 or the key was rejected.
    Auth(String),
    /// HTTP 5xx.
    Server(u16),
    /// Any other unexpected HTTP status.
    Status(u16, String),
    Empty,
    Parse(String),
    Unsupported(String),
    /// The provider can't run (e.g. no API key set).
    NotConfigured(String),
}

impl ProviderError {
    /// Errors after which the provider is skipped for `cooldown_minutes`.
    pub fn triggers_cooldown(&self) -> bool {
        matches!(self, ProviderError::RateLimited(_) | ProviderError::Auth(_))
    }

    fn is_connectivity(&self) -> bool {
        matches!(self, ProviderError::Network(_) | ProviderError::Timeout)
    }
}

impl fmt::Display for ProviderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ProviderError::Network(m) => write!(f, "network error: {m}"),
            ProviderError::Timeout => write!(f, "timed out"),
            ProviderError::RateLimited(m) => write!(f, "rate limited: {m}"),
            ProviderError::Auth(m) => write!(f, "authentication failed: {m}"),
            ProviderError::Server(code) => write!(f, "server error (HTTP {code})"),
            ProviderError::Status(code, m) => write!(f, "HTTP {code}: {m}"),
            ProviderError::Empty => write!(f, "empty result"),
            ProviderError::Parse(m) => write!(f, "unexpected response: {m}"),
            ProviderError::Unsupported(m) => write!(f, "not supported: {m}"),
            ProviderError::NotConfigured(m) => write!(f, "not configured: {m}"),
        }
    }
}

impl From<http::HttpError> for ProviderError {
    fn from(e: http::HttpError) -> Self {
        match e {
            http::HttpError::Timeout => ProviderError::Timeout,
            http::HttpError::Network(m) => ProviderError::Network(m),
        }
    }
}

/// Every translation backend implements this.
pub trait Translator: Send + Sync {
    /// The id used in config (`chain`, `[[providers]] id`).
    fn id(&self) -> &str;
    /// Short human name for the popup header, e.g. "Google".
    fn display_name(&self) -> &str;
    fn translate(&self, req: &Request) -> Result<Translation, ProviderError>;
}

/// Maps an HTTP status to an error, using `message` (usually extracted from the body) for context.
/// Returns `Ok(())` for 2xx.
pub fn check_status(status: u16, message: impl FnOnce() -> String) -> Result<(), ProviderError> {
    match status {
        200..=299 => Ok(()),
        401 | 403 => Err(ProviderError::Auth(message())),
        429 => Err(ProviderError::RateLimited(message())),
        500..=599 => Err(ProviderError::Server(status)),
        _ => Err(ProviderError::Status(status, message())),
    }
}

/// Pulls a human-readable error message out of a JSON error body, trying the common shapes
/// (`{"error":{"message":..}}`, `{"error":".."}`, `{"message":..}`, `{"detail":..}`).
pub fn error_message(body: &[u8]) -> String {
    let fallback = || {
        let s = String::from_utf8_lossy(body);
        let s = s.trim();
        let mut short: String = s.chars().take(200).collect();
        if short.is_empty() {
            short = "(empty body)".into();
        }
        short
    };
    let Ok(v) = serde_json::from_slice::<serde_json::Value>(body) else {
        return fallback();
    };
    let candidates = [
        v.pointer("/error/message"),
        v.pointer("/error"),
        v.pointer("/message"),
        v.pointer("/detail"),
        v.pointer("/0/error/message"),
    ];
    let found = candidates.into_iter().flatten().find_map(|x| x.as_str().map(str::to_owned));
    found.unwrap_or_else(fallback)
}

/// Builds a provider from config. `key` is the already-resolved API key, if any.
/// Returns `Err` with a reason when the provider can't be used.
pub fn build_provider(
    id: &str,
    cfg: &crate::config::Config,
    key: Option<String>,
) -> Result<Arc<dyn Translator>, String> {
    let pc = cfg.provider(id);
    let kind = pc.map(|p| p.kind()).unwrap_or(id);
    let need_key = |key: Option<String>| key.filter(|k| !k.trim().is_empty()).ok_or_else(|| "no API key set".to_owned());
    let p: Arc<dyn Translator> = match kind {
        "google_free" => Arc::new(google_free::GoogleFree::default()),
        "bing_free" => Arc::new(bing_free::BingFree::default()),
        "mymemory" => Arc::new(mymemory::MyMemory {
            email: Some(cfg.mymemory.email.clone()).filter(|e| !e.trim().is_empty()),
        }),
        "google_cloud" => Arc::new(google_cloud::GoogleCloud { id: id.into(), key: Some(need_key(key)?) }),
        "microsoft" => Arc::new(microsoft::Microsoft {
            id: id.into(),
            key: Some(need_key(key)?),
            region: pc.map(|p| p.region.clone()).filter(|r| !r.is_empty()),
        }),
        "deepl" => Arc::new(deepl::DeepL { id: id.into(), key: Some(need_key(key)?) }),
        "llm" => {
            let pc = pc.ok_or("needs a [[providers]] entry with base_url and model")?;
            Arc::new(llm::Llm { id: id.into(), base_url: pc.base_url.clone(), model: pc.model.clone(), key })
        }
        "custom" => {
            let pc = pc.ok_or("needs a [[providers]] entry")?;
            Arc::new(custom::Custom {
                id: id.into(),
                method: pc.method.clone(),
                url: pc.url.clone(),
                headers: pc.headers.clone(),
                body: pc.body.clone(),
                result_path: pc.result_path.clone(),
                lang_map: pc.lang_map.clone(),
                key,
            })
        }
        other if pc.is_none() => return Err(format!("unknown provider \"{other}\" (add a [[providers]] entry)")),
        other => return Err(format!("unknown provider type \"{other}\"")),
    };
    Ok(p)
}

/// Builds the engine for `cfg`: the enabled providers of `chain`, in order.
/// Providers that can't be used are left out and reported in the returned warnings.
pub fn build_engine(
    cfg: &crate::config::Config,
    resolve_key: &dyn Fn(&str) -> Option<String>,
) -> (Engine, Vec<String>) {
    let mut providers = Vec::new();
    let mut warnings = Vec::new();
    for id in &cfg.chain {
        if !cfg.is_enabled(id) {
            continue;
        }
        if providers.iter().any(|p: &Arc<dyn Translator>| p.id() == id) {
            continue;
        }
        match build_provider(id, cfg, resolve_key(id)) {
            Ok(p) => providers.push(p),
            Err(reason) => warnings.push(format!("provider \"{id}\" skipped: {reason}")),
        }
    }
    (Engine::new(providers, Duration::from_secs(cfg.cooldown_minutes * 60)), warnings)
}

/// Successful result of the chain.
#[derive(Debug, Clone)]
pub struct Outcome {
    pub translation: Translation,
    pub provider_id: String,
    pub provider_name: String,
    pub from_cache: bool,
    /// Providers that failed before one succeeded (for the log).
    pub failures: Vec<(String, ProviderError)>,
}

/// Every provider failed (or none was available).
#[derive(Debug, Clone)]
pub struct ChainFailure {
    /// One friendly sentence for the popup.
    pub message: &'static str,
    /// Technical error per provider, for the log.
    pub errors: Vec<(String, ProviderError)>,
}

pub const MSG_NO_INTERNET: &str = "No internet connection";
pub const MSG_ALL_FAILED: &str = "All translation services failed — check settings";
pub const MSG_NONE_ENABLED: &str = "No translation service is enabled — check settings";
pub const MSG_COOLING_DOWN: &str = "Translation services are paused after errors — try again in a few minutes";

/// The ordered provider chain with cooldowns and a cache.
pub struct Engine {
    providers: Vec<Arc<dyn Translator>>,
    cooldown: Duration,
    per_provider_timeout: Duration,
    total_budget: Duration,
    cooldowns: Mutex<HashMap<String, Instant>>,
    cache: Mutex<LruCache<(String, &'static str, String), Translation>>,
}

impl Engine {
    pub fn new(providers: Vec<Arc<dyn Translator>>, cooldown: Duration) -> Engine {
        Engine {
            providers,
            cooldown,
            per_provider_timeout: Duration::from_secs(4),
            total_budget: Duration::from_secs(10),
            cooldowns: Mutex::new(HashMap::new()),
            cache: Mutex::new(LruCache::new(100)),
        }
    }

    pub fn translate(&self, text: &str, source: &'static Language, target: &'static Language) -> Result<Outcome, ChainFailure> {
        self.translate_with_clock(text, source, target, &Instant::now)
    }

    /// Like [`Engine::translate`] but with an injectable clock (for tests).
    pub fn translate_with_clock(
        &self,
        text: &str,
        source: &'static Language,
        target: &'static Language,
        now: &dyn Fn() -> Instant,
    ) -> Result<Outcome, ChainFailure> {
        if self.providers.is_empty() {
            return Err(ChainFailure { message: MSG_NONE_ENABLED, errors: Vec::new() });
        }

        // 1. Cache: any provider in the chain that already translated this text.
        {
            let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
            for p in &self.providers {
                if let Some(t) = cache.get(&(p.id().to_owned(), target.code, text.to_owned())) {
                    return Ok(Outcome {
                        translation: t,
                        provider_id: p.id().to_owned(),
                        provider_name: p.display_name().to_owned(),
                        from_cache: true,
                        failures: Vec::new(),
                    });
                }
            }
        }

        // 2. Network, in chain order.
        let start = now();
        let mut errors: Vec<(String, ProviderError)> = Vec::new();
        let mut skipped_for_cooldown = 0;
        for p in &self.providers {
            let t = now();
            if self.is_cooling_down(p.id(), t) {
                skipped_for_cooldown += 1;
                continue;
            }
            let elapsed = t.saturating_duration_since(start);
            let Some(remaining) = self.total_budget.checked_sub(elapsed).filter(|d| !d.is_zero()) else {
                errors.push((p.id().to_owned(), ProviderError::Timeout));
                break;
            };
            let req = Request { text, source, target, timeout: remaining.min(self.per_provider_timeout) };
            let result = p.translate(&req).and_then(|tr| {
                if tr.text.trim().is_empty() {
                    Err(ProviderError::Empty)
                } else {
                    Ok(tr)
                }
            });
            match result {
                Ok(tr) => {
                    self.cache
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .put((p.id().to_owned(), target.code, text.to_owned()), tr.clone());
                    return Ok(Outcome {
                        translation: tr,
                        provider_id: p.id().to_owned(),
                        provider_name: p.display_name().to_owned(),
                        from_cache: false,
                        failures: errors,
                    });
                }
                Err(e) => {
                    if e.triggers_cooldown() {
                        self.cooldowns
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .insert(p.id().to_owned(), now() + self.cooldown);
                    }
                    errors.push((p.id().to_owned(), e));
                }
            }
        }

        let message = if errors.is_empty() && skipped_for_cooldown > 0 {
            MSG_COOLING_DOWN
        } else if !errors.is_empty() && errors.iter().all(|(_, e)| e.is_connectivity()) {
            MSG_NO_INTERNET
        } else {
            MSG_ALL_FAILED
        };
        Err(ChainFailure { message, errors })
    }

    fn is_cooling_down(&self, id: &str, now: Instant) -> bool {
        let mut map = self.cooldowns.lock().unwrap_or_else(|e| e.into_inner());
        match map.get(id) {
            Some(&until) if now < until => true,
            Some(_) => {
                map.remove(id);
                false
            }
            None => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detect::{ENGLISH, PERSIAN};
    use std::cell::Cell;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Mock {
        id: &'static str,
        result: Result<&'static str, ProviderError>,
        calls: AtomicUsize,
    }

    impl Mock {
        fn new(id: &'static str, result: Result<&'static str, ProviderError>) -> Arc<Mock> {
            Arc::new(Mock { id, result, calls: AtomicUsize::new(0) })
        }
        fn calls(&self) -> usize {
            self.calls.load(Ordering::SeqCst)
        }
    }

    impl Translator for Mock {
        fn id(&self) -> &str {
            self.id
        }
        fn display_name(&self) -> &str {
            self.id
        }
        fn translate(&self, _req: &Request) -> Result<Translation, ProviderError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            self.result.clone().map(|t| Translation { text: t.into(), detected: None })
        }
    }

    fn engine(mocks: &[Arc<Mock>]) -> Engine {
        let providers = mocks.iter().map(|m| m.clone() as Arc<dyn Translator>).collect();
        Engine::new(providers, Duration::from_secs(600))
    }

    #[test]
    fn first_fails_second_used() {
        let a = Mock::new("a", Err(ProviderError::Server(503)));
        let b = Mock::new("b", Ok("سلام"));
        let e = engine(&[a.clone(), b.clone()]);
        let out = e.translate("hello", &ENGLISH, &PERSIAN).unwrap();
        assert_eq!(out.provider_id, "b");
        assert_eq!(out.translation.text, "سلام");
        assert_eq!(out.failures.len(), 1);
        assert_eq!((a.calls(), b.calls()), (1, 1));
    }

    #[test]
    fn empty_result_moves_on() {
        let a = Mock::new("a", Ok("  "));
        let b = Mock::new("b", Ok("ok"));
        let out = engine(&[a, b]).translate("x", &ENGLISH, &PERSIAN).unwrap();
        assert_eq!(out.provider_id, "b");
        assert_eq!(out.failures[0].1, ProviderError::Empty);
    }

    #[test]
    fn rate_limited_provider_cools_down() {
        let a = Mock::new("a", Err(ProviderError::RateLimited("429".into())));
        let b = Mock::new("b", Ok("one"));
        let e = engine(&[a.clone(), b.clone()]);
        let t0 = Instant::now();
        let clock = Cell::new(t0);
        let now = || clock.get();

        e.translate_with_clock("first", &ENGLISH, &PERSIAN, &now).unwrap();
        assert_eq!(a.calls(), 1);

        // A minute later: "a" is skipped.
        clock.set(t0 + Duration::from_secs(60));
        let out = e.translate_with_clock("second", &ENGLISH, &PERSIAN, &now).unwrap();
        assert_eq!(out.provider_id, "b");
        assert_eq!(a.calls(), 1, "provider on cooldown must not be called");

        // After the cooldown it is tried again.
        clock.set(t0 + Duration::from_secs(601));
        e.translate_with_clock("third", &ENGLISH, &PERSIAN, &now).unwrap();
        assert_eq!(a.calls(), 2);
    }

    #[test]
    fn auth_error_cools_down_but_server_error_does_not() {
        let auth = Mock::new("auth", Err(ProviderError::Auth("bad key".into())));
        let server = Mock::new("server", Err(ProviderError::Server(500)));
        let ok = Mock::new("ok", Ok("fine"));
        let e = engine(&[auth.clone(), server.clone(), ok]);
        e.translate("one", &ENGLISH, &PERSIAN).unwrap();
        e.translate("two", &ENGLISH, &PERSIAN).unwrap();
        assert_eq!(auth.calls(), 1);
        assert_eq!(server.calls(), 2);
    }

    #[test]
    fn all_fail_gives_combined_error() {
        let a = Mock::new("a", Err(ProviderError::Server(500)));
        let b = Mock::new("b", Err(ProviderError::Parse("bad json".into())));
        let err = engine(&[a, b]).translate("x", &ENGLISH, &PERSIAN).unwrap_err();
        assert_eq!(err.message, MSG_ALL_FAILED);
        assert_eq!(err.errors.len(), 2);
        assert_eq!(err.errors[0].0, "a");
        assert_eq!(err.errors[1].0, "b");
    }

    #[test]
    fn all_network_errors_mean_no_internet() {
        let a = Mock::new("a", Err(ProviderError::Network("name not resolved".into())));
        let b = Mock::new("b", Err(ProviderError::Timeout));
        let err = engine(&[a, b]).translate("x", &ENGLISH, &PERSIAN).unwrap_err();
        assert_eq!(err.message, MSG_NO_INTERNET);
    }

    #[test]
    fn no_providers() {
        let err = engine(&[]).translate("x", &ENGLISH, &PERSIAN).unwrap_err();
        assert_eq!(err.message, MSG_NONE_ENABLED);
    }

    #[test]
    fn everything_cooling_down() {
        let a = Mock::new("a", Err(ProviderError::RateLimited("quota".into())));
        let e = engine(&[a]);
        e.translate("x", &ENGLISH, &PERSIAN).unwrap_err();
        let err = e.translate("y", &ENGLISH, &PERSIAN).unwrap_err();
        assert_eq!(err.message, MSG_COOLING_DOWN);
    }

    #[test]
    fn cache_hit_skips_network() {
        let a = Mock::new("a", Ok("cached"));
        let e = engine(&[a.clone()]);
        e.translate("same", &ENGLISH, &PERSIAN).unwrap();
        let out = e.translate("same", &ENGLISH, &PERSIAN).unwrap();
        assert!(out.from_cache);
        assert_eq!(a.calls(), 1);
        // Different target or text is a miss.
        e.translate("same", &PERSIAN, &ENGLISH).unwrap();
        assert_eq!(a.calls(), 2);
    }

    #[test]
    fn status_mapping() {
        assert_eq!(check_status(200, String::new), Ok(()));
        assert!(matches!(check_status(401, String::new), Err(ProviderError::Auth(_))));
        assert!(matches!(check_status(403, String::new), Err(ProviderError::Auth(_))));
        assert!(matches!(check_status(429, String::new), Err(ProviderError::RateLimited(_))));
        assert_eq!(check_status(502, String::new), Err(ProviderError::Server(502)));
        assert!(matches!(check_status(400, String::new), Err(ProviderError::Status(400, _))));
    }

    #[test]
    fn error_message_shapes() {
        assert_eq!(error_message(br#"{"error":{"message":"bad key"}}"#), "bad key");
        assert_eq!(error_message(br#"{"error":"nope"}"#), "nope");
        assert_eq!(error_message(br#"{"message":"m"}"#), "m");
        assert_eq!(error_message(b"plain text"), "plain text");
        assert_eq!(error_message(b""), "(empty body)");
    }
}
