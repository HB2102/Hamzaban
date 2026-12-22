//! `bing_free`: Microsoft's free (unofficial) translation endpoints.
//!
//! 1. The Microsoft Edge endpoint: a short-lived token from `edge.microsoft.com/translate/auth`,
//!    then the Translator v3 API.
//! 2. If that fails (the auth endpoint has been seen returning 404), the bing.com web translator:
//!    a token scraped from `bing.com/translator`, then `bing.com/ttranslatev3`.
//!
//! Both are undocumented and without guarantees. Tokens are kept in memory only.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::mymemory::{split_chunks, Piece};
use super::{microsoft, ProviderError, Request, Translation, Translator};
use crate::encode::{form_encode, url_encode};
use crate::http;

const EDGE_AUTH_URL: &str = "https://edge.microsoft.com/translate/auth";
const EDGE_ENDPOINT: &str = "https://api-edge.cognitive.microsofttranslator.com/translate?api-version=3.0";
/// Edge tokens live ~10 minutes; refresh a little early.
const EDGE_TOKEN_LIFETIME: Duration = Duration::from_secs(8 * 60);

const WEB_PAGE_URL: &str = "https://www.bing.com/translator";
const WEB_ENDPOINT: &str = "https://www.bing.com/ttranslatev3";
/// The bing.com web translator accepts up to 1000 characters per request.
const WEB_MAX_CHUNK_BYTES: usize = 1000;
/// After the Edge endpoint fails, don't try it again for this long.
const EDGE_RETRY_AFTER: Duration = Duration::from_secs(30 * 60);
const BROWSER_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

/// Token data scraped from the bing.com translator page.
#[derive(Debug, Clone, PartialEq)]
pub struct WebToken {
    pub ig: String,
    pub key: String,
    pub token: String,
}

#[derive(Default)]
struct State {
    edge: Option<(String, Instant)>,
    edge_failed_at: Option<Instant>,
    web: Option<(WebToken, Instant)>,
}

#[derive(Default)]
pub struct BingFree {
    state: Mutex<State>,
}

impl BingFree {
    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn edge_token(&self, timeout: Duration) -> Result<String, ProviderError> {
        if let Some((token, expires)) = self.state().edge.as_ref() {
            if Instant::now() < *expires {
                return Ok(token.clone());
            }
        }
        let resp = http::send(&http::Request::get(EDGE_AUTH_URL), timeout)?;
        let token = parse_edge_token(resp.status, &resp.body)?;
        self.state().edge = Some((token.clone(), Instant::now() + EDGE_TOKEN_LIFETIME));
        Ok(token)
    }

    fn translate_edge(&self, req: &Request, deadline: Instant) -> Result<Translation, ProviderError> {
        let token = self.edge_token(remaining(deadline)?)?;
        let r = microsoft::build_request(EDGE_ENDPOINT, req.text, req.target.code)
            .header("Authorization", &format!("Bearer {token}"));
        let resp = http::send(&r, remaining(deadline)?)?;
        let result = microsoft::parse_response(resp.status, &resp.body);
        if matches!(result, Err(ProviderError::Auth(_))) {
            self.state().edge = None;
        }
        result
    }

    fn web_token(&self, deadline: Instant) -> Result<WebToken, ProviderError> {
        if let Some((token, expires)) = self.state().web.as_ref() {
            if Instant::now() < *expires {
                return Ok(token.clone());
            }
        }
        let page = http::send(&http::Request::get(WEB_PAGE_URL).header("User-Agent", BROWSER_UA), remaining(deadline)?)?;
        super::check_status(page.status, || "could not load bing.com/translator".into())?;
        let (token, lifetime) = parse_web_token(&String::from_utf8_lossy(&page.body))?;
        // Refresh a few minutes before Bing's stated expiry.
        let lifetime = lifetime.saturating_sub(Duration::from_secs(300)).max(Duration::from_secs(60));
        self.state().web = Some((token.clone(), Instant::now() + lifetime));
        Ok(token)
    }

    fn translate_web(&self, req: &Request, deadline: Instant) -> Result<Translation, ProviderError> {
        let token = self.web_token(deadline)?;
        let mut out = String::new();
        let mut detected = None;
        for piece in split_chunks(req.text, WEB_MAX_CHUNK_BYTES) {
            match piece {
                Piece::Separator(s) => out.push_str(s),
                Piece::Text(s) => {
                    let r = build_web_request(&token, s, req.target.code);
                    let resp = http::send(&r, remaining(deadline)?)?;
                    let result = parse_web_response(resp.status, &resp.body);
                    if result.is_err() {
                        // A stale token usually shows up as an error or empty body; refetch next time.
                        self.state().web = None;
                    }
                    let t = result?;
                    detected = detected.or(t.detected);
                    out.push_str(&t.text);
                }
            }
        }
        Ok(Translation { text: out, detected })
    }
}

fn remaining(deadline: Instant) -> Result<Duration, ProviderError> {
    deadline
        .checked_duration_since(Instant::now())
        .filter(|d| *d >= Duration::from_millis(300))
        .ok_or(ProviderError::Timeout)
}

impl Translator for BingFree {
    fn id(&self) -> &str {
        "bing_free"
    }

    fn display_name(&self) -> &str {
        "Bing"
    }

    fn translate(&self, req: &Request) -> Result<Translation, ProviderError> {
        let deadline = Instant::now() + req.timeout;
        let edge_recently_failed = self.state().edge_failed_at.is_some_and(|t| t.elapsed() < EDGE_RETRY_AFTER);
        if !edge_recently_failed {
            match self.translate_edge(req, deadline) {
                Ok(t) => return Ok(t),
                // Rate limits apply to the whole service; let the chain cool down.
                Err(e @ ProviderError::RateLimited(_)) => return Err(e),
                Err(_) => self.state().edge_failed_at = Some(Instant::now()),
            }
        }
        self.translate_web(req, deadline)
    }
}

/// The Edge auth endpoint returns the bare JWT as text.
pub fn parse_edge_token(status: u16, body: &[u8]) -> Result<String, ProviderError> {
    super::check_status(status, || super::error_message(body))?;
    let token = std::str::from_utf8(body).map_err(|_| ProviderError::Parse("token is not UTF-8".into()))?.trim();
    // A JWT is three base64url parts separated by dots.
    let looks_like_jwt = token.split('.').count() == 3
        && token.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '='));
    if !looks_like_jwt {
        return Err(ProviderError::Parse("unexpected token format".into()));
    }
    Ok(token.to_owned())
}

/// Extracts `IG:"..."` and `params_AbusePreventionHelper = [key,"token",lifetime_ms]`
/// from the bing.com translator page.
pub fn parse_web_token(html: &str) -> Result<(WebToken, Duration), ProviderError> {
    let missing = |what: &str| ProviderError::Parse(format!("bing.com page: {what} not found"));
    let ig = html
        .split_once("IG:\"")
        .and_then(|(_, rest)| rest.split_once('"'))
        .map(|(ig, _)| ig.to_owned())
        .filter(|ig| !ig.is_empty() && ig.chars().all(|c| c.is_ascii_alphanumeric()))
        .ok_or_else(|| missing("IG"))?;
    let params = html
        .split_once("params_AbusePreventionHelper")
        .and_then(|(_, rest)| rest.split_once('['))
        .and_then(|(_, rest)| rest.split_once(']'))
        .map(|(inside, _)| inside)
        .ok_or_else(|| missing("token"))?;
    let parts: Vec<&str> = params.split(',').map(|p| p.trim().trim_matches('"')).collect();
    let (key, token) = match parts.as_slice() {
        [key, token, ..] if !key.is_empty() && !token.is_empty() => (key.to_string(), token.to_string()),
        _ => return Err(missing("token")),
    };
    let lifetime = parts.get(2).and_then(|ms| ms.parse::<u64>().ok()).map(Duration::from_millis).unwrap_or(Duration::from_secs(600));
    Ok((WebToken { ig, key, token }, lifetime))
}

pub fn build_web_request(t: &WebToken, text: &str, target: &str) -> http::Request {
    let url = format!("{WEB_ENDPOINT}?isVertical=1&IG={}&IID=translator.5028.1", url_encode(&t.ig));
    let body = form_encode(&[("fromLang", "auto-detect"), ("to", target), ("text", text), ("token", &t.token), ("key", &t.key)]);
    http::Request::post(url, "application/x-www-form-urlencoded", body).header("User-Agent", BROWSER_UA)
}

/// Same JSON as Translator v3 on success; on errors bing.com answers e.g. `{"statusCode":400}`.
pub fn parse_web_response(status: u16, body: &[u8]) -> Result<Translation, ProviderError> {
    if let Ok(v) = serde_json::from_slice::<serde_json::Value>(body) {
        if let Some(code) = v.get("statusCode").and_then(serde_json::Value::as_u64) {
            super::check_status(code as u16, || "bing.com rejected the request".into())?;
        }
    }
    microsoft::parse_response(status, body)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> Vec<u8> {
        std::fs::read(format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
    }

    #[test]
    fn edge_token_parsing() {
        assert_eq!(parse_edge_token(200, b"eyJhbGciOi.eyJleHAiOjE3.abc_-123\n").unwrap(), "eyJhbGciOi.eyJleHAiOjE3.abc_-123");
        assert!(matches!(parse_edge_token(200, b"<html>blocked</html>"), Err(ProviderError::Parse(_))));
        assert!(matches!(parse_edge_token(200, b""), Err(ProviderError::Parse(_))));
        assert!(matches!(parse_edge_token(404, b""), Err(ProviderError::Status(404, _))));
        assert!(matches!(parse_edge_token(429, b""), Err(ProviderError::RateLimited(_))));
    }

    #[test]
    fn web_token_parsing() {
        let html = String::from_utf8(fixture("bing_web_page.html")).unwrap();
        let (t, lifetime) = parse_web_token(&html).unwrap();
        assert_eq!(t, WebToken { ig: "A43D8B5B91B348668F1549622E5A1720".into(), key: "1797927571103".into(), token: "4wHj9sGHb5Co1jJsC1dAiqDgeYXdlfEI".into() });
        assert_eq!(lifetime, Duration::from_secs(3600));
        assert!(parse_web_token("<html></html>").is_err());
        assert!(parse_web_token("IG:\"ABC\" params_AbusePreventionHelper = []").is_err());
    }

    #[test]
    fn web_request() {
        let t = WebToken { ig: "IG1".into(), key: "123".into(), token: "tok".into() };
        let r = build_web_request(&t, "a&b", "fa");
        assert_eq!(r.url, "https://www.bing.com/ttranslatev3?isVertical=1&IG=IG1&IID=translator.5028.1");
        assert_eq!(String::from_utf8(r.body.unwrap()).unwrap(), "fromLang=auto-detect&to=fa&text=a%26b&token=tok&key=123");
    }

    #[test]
    fn web_responses() {
        let t = parse_web_response(200, &fixture("bing_web_ok.json")).unwrap();
        assert_eq!(t.text, "سلام.\nحالت چطور است؟");
        assert_eq!(t.detected.as_deref(), Some("en"));
        assert!(matches!(parse_web_response(200, b"{\"statusCode\":400}"), Err(ProviderError::Status(400, _))));
        assert!(matches!(parse_web_response(200, b"{\"statusCode\":429}"), Err(ProviderError::RateLimited(_))));
        assert!(matches!(parse_web_response(200, b""), Err(ProviderError::Parse(_))));
    }

    #[test]
    fn edge_translation_uses_microsoft_v3_format() {
        let t = microsoft::parse_response(200, &fixture("bing_free_ok.json")).unwrap();
        assert_eq!(t.text, "Hello, how are you?");
        assert_eq!(t.detected.as_deref(), Some("fa"));
    }
}
