//! `google_free`: the unofficial `translate_a/single?client=gtx` endpoint.
//!
//! Undocumented and without guarantees — it may change or disappear at any time,
//! which is why it is only one link in the fallback chain.
//!
//! On some networks Google answers this endpoint with HTTP 429 ("unusual traffic") for Windows'
//! own TLS stack while its `clients5 … client=dict-chrome-ex` endpoint keeps working, so that one
//! is tried as a second endpoint before giving up.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::Value;

use super::{check_status, ProviderError, Request, Translation, Translator};
use crate::encode::{form_encode, url_encode};
use crate::http;

const ENDPOINT: &str = "https://translate.googleapis.com/translate_a/single";
const ALT_ENDPOINT: &str = "https://clients5.google.com/translate_a/t";
/// After the main endpoint refuses us, go straight to the second one for this long.
const PREFER_ALT_FOR: Duration = Duration::from_secs(30 * 60);
/// Above this many encoded bytes the text goes into a POST body instead of the URL.
const MAX_GET_QUERY: usize = 1800;

#[derive(Default)]
pub struct GoogleFree {
    main_refused_at: Mutex<Option<Instant>>,
}

impl Translator for GoogleFree {
    fn id(&self) -> &str {
        "google_free"
    }

    fn display_name(&self) -> &str {
        "Google"
    }

    fn translate(&self, req: &Request) -> Result<Translation, ProviderError> {
        let deadline = Instant::now() + req.timeout;
        let mut refused = self.main_refused_at.lock().unwrap_or_else(|e| e.into_inner());
        let prefer_alt = refused.is_some_and(|t| t.elapsed() < PREFER_ALT_FOR);
        if !prefer_alt {
            drop(refused);
            let resp = http::send(&build_request(req.text, req.target.code), req.timeout)?;
            match parse_response(resp.status, &resp.body) {
                Err(ProviderError::RateLimited(_) | ProviderError::Auth(_) | ProviderError::Parse(_) | ProviderError::Status(..)) => {}
                other => return other,
            }
            refused = self.main_refused_at.lock().unwrap_or_else(|e| e.into_inner());
            *refused = Some(Instant::now());
        }
        drop(refused);
        let left = deadline.checked_duration_since(Instant::now()).ok_or(ProviderError::Timeout)?;
        let resp = http::send(&build_alt_request(req.text, req.target.code), left)?;
        parse_alt_response(resp.status, &resp.body)
    }
}

pub fn build_request(text: &str, target: &str) -> http::Request {
    let base = format!("{ENDPOINT}?client=gtx&sl=auto&tl={}&dt=t", url_encode(target));
    let q = url_encode(text);
    if q.len() <= MAX_GET_QUERY {
        http::Request::get(format!("{base}&q={q}"))
    } else {
        http::Request::post(base, "application/x-www-form-urlencoded;charset=UTF-8", form_encode(&[("q", text)]))
    }
}

pub fn build_alt_request(text: &str, target: &str) -> http::Request {
    let base = format!("{ALT_ENDPOINT}?client=dict-chrome-ex&sl=auto&tl={}", url_encode(target));
    let q = url_encode(text);
    if q.len() <= MAX_GET_QUERY {
        http::Request::get(format!("{base}&q={q}"))
    } else {
        http::Request::post(base, "application/x-www-form-urlencoded;charset=UTF-8", form_encode(&[("q", text)]))
    }
}

/// Second endpoint, response shape with `sl=auto`: `[["translated","en"]]`
/// (or `["translated"]` when the source language was given).
pub fn parse_alt_response(status: u16, body: &[u8]) -> Result<Translation, ProviderError> {
    check_status(status, || super::error_message(body))?;
    let v: Value = serde_json::from_slice(body).map_err(|e| ProviderError::Parse(e.to_string()))?;
    let first = v.get(0).ok_or_else(|| ProviderError::Parse("expected a JSON array".into()))?;
    let (text, detected) = match first {
        Value::String(s) => (s.as_str(), None),
        Value::Array(a) => (
            a.first().and_then(Value::as_str).ok_or_else(|| ProviderError::Parse("missing translation".into()))?,
            a.get(1).and_then(Value::as_str).map(str::to_ascii_lowercase),
        ),
        _ => return Err(ProviderError::Parse("unexpected item".into())),
    };
    if text.trim().is_empty() {
        return Err(ProviderError::Empty);
    }
    Ok(Translation { text: text.to_owned(), detected })
}

/// Response shape: `[[["translated","original",...], ...], null, "en", ...]`.
pub fn parse_response(status: u16, body: &[u8]) -> Result<Translation, ProviderError> {
    check_status(status, || super::error_message(body))?;
    let v: Value = serde_json::from_slice(body).map_err(|e| ProviderError::Parse(e.to_string()))?;
    let segments = v
        .get(0)
        .and_then(Value::as_array)
        .ok_or_else(|| ProviderError::Parse("missing sentence list".into()))?;
    let text: String = segments
        .iter()
        .filter_map(|seg| seg.get(0).and_then(Value::as_str))
        .collect();
    if text.trim().is_empty() {
        return Err(ProviderError::Empty);
    }
    let detected = v.get(2).and_then(Value::as_str).map(str::to_ascii_lowercase);
    Ok(Translation { text, detected })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> Vec<u8> {
        std::fs::read(format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
    }

    #[test]
    fn single_sentence() {
        let t = parse_response(200, &fixture("google_free_ok.json")).unwrap();
        assert_eq!(t.text, "سلام دنیا");
        assert_eq!(t.detected.as_deref(), Some("en"));
    }

    #[test]
    fn multi_sentence_with_line_breaks() {
        let t = parse_response(200, &fixture("google_free_multi.json")).unwrap();
        assert_eq!(t.text, "Hello.\nHow are you?\n\nGoodbye.");
        assert_eq!(t.detected.as_deref(), Some("fa"));
    }

    #[test]
    fn errors_never_panic() {
        assert!(matches!(parse_response(200, b"{not json"), Err(ProviderError::Parse(_))));
        assert!(matches!(parse_response(200, b"{}"), Err(ProviderError::Parse(_))));
        assert!(matches!(parse_response(200, b"[[]]"), Err(ProviderError::Empty)));
        assert!(matches!(parse_response(200, b"[null]"), Err(ProviderError::Parse(_))));
        assert!(matches!(parse_response(200, b""), Err(ProviderError::Parse(_))));
        assert!(matches!(parse_response(429, &fixture("google_free_429.html")), Err(ProviderError::RateLimited(_))));
        assert_eq!(parse_response(503, b""), Err(ProviderError::Server(503)));
    }

    #[test]
    fn alt_endpoint() {
        let t = parse_alt_response(200, &fixture("google_free_alt_ok.json")).unwrap();
        assert_eq!(t.text, "سلام.\nچطوری؟\n\nخداحافظ");
        assert_eq!(t.detected.as_deref(), Some("en"));
        assert_eq!(parse_alt_response(200, b"[\"x\"]").unwrap().text, "x");
        assert!(matches!(parse_alt_response(200, b"[]"), Err(ProviderError::Parse(_))));
        assert!(matches!(parse_alt_response(200, b"[[\" \",\"en\"]]"), Err(ProviderError::Empty)));
        assert!(matches!(parse_alt_response(200, b"[{}]"), Err(ProviderError::Parse(_))));
        assert!(matches!(parse_alt_response(429, b""), Err(ProviderError::RateLimited(_))));
        assert!(build_alt_request("hi", "fa").url.ends_with("client=dict-chrome-ex&sl=auto&tl=fa&q=hi"));
    }

    #[test]
    fn short_text_uses_get_long_text_uses_post() {
        let r = build_request("hello & bye", "fa");
        assert_eq!(r.method, "GET");
        assert!(r.url.ends_with("&tl=fa&dt=t&q=hello%20%26%20bye"), "{}", r.url);
        let long = "سلام ".repeat(200);
        let r = build_request(&long, "en");
        assert_eq!(r.method, "POST");
        assert!(!r.url.contains("q="));
        assert!(String::from_utf8(r.body.unwrap()).unwrap().starts_with("q=%D8%B3"));
    }
}
