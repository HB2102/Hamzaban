//! `microsoft`: Azure AI Translator (Translator Text API v3) with the user's own key.
//!
//! The v3 response format is shared with `bing_free`, so its parser lives here.

use serde_json::{json, Value};

use super::{check_status, ProviderError, Request, Translation, Translator};
use crate::encode::url_encode;
use crate::http;

const ENDPOINT: &str = "https://api.cognitive.microsofttranslator.com/translate?api-version=3.0";

pub struct Microsoft {
    pub id: String,
    pub key: Option<String>,
    pub region: Option<String>,
}

impl Translator for Microsoft {
    fn id(&self) -> &str {
        &self.id
    }

    fn display_name(&self) -> &str {
        "Microsoft"
    }

    fn translate(&self, req: &Request) -> Result<Translation, ProviderError> {
        let key = self.key.as_deref().ok_or_else(|| ProviderError::NotConfigured("no API key".into()))?;
        let mut r = build_request(ENDPOINT, req.text, req.target.code).header("Ocp-Apim-Subscription-Key", key);
        if let Some(region) = self.region.as_deref().filter(|r| !r.is_empty()) {
            r = r.header("Ocp-Apim-Subscription-Region", region);
        }
        let resp = http::send(&r, req.timeout)?;
        parse_response(resp.status, &resp.body)
    }
}

/// Builds a Translator v3 request (without authentication headers).
pub fn build_request(endpoint: &str, text: &str, target: &str) -> http::Request {
    let body = json!([{ "Text": text }]).to_string();
    http::Request::post(format!("{endpoint}&to={}", url_encode(target)), "application/json; charset=UTF-8", body)
}

/// Response: `[{"detectedLanguage":{"language":"en"},"translations":[{"text":"..","to":"fa"}]}]`.
/// Errors: `{"error":{"code":401000,"message":".."}}`.
pub fn parse_response(status: u16, body: &[u8]) -> Result<Translation, ProviderError> {
    check_status(status, || super::error_message(body))?;
    let v: Value = serde_json::from_slice(body).map_err(|e| ProviderError::Parse(e.to_string()))?;
    if let Some(msg) = v.pointer("/error/message").and_then(Value::as_str) {
        return Err(ProviderError::Parse(msg.to_owned()));
    }
    let first = v.get(0).ok_or_else(|| ProviderError::Parse("expected a JSON array".into()))?;
    let text = first
        .pointer("/translations/0/text")
        .and_then(Value::as_str)
        .ok_or_else(|| ProviderError::Parse("missing translations[0].text".into()))?;
    if text.trim().is_empty() {
        return Err(ProviderError::Empty);
    }
    let detected = first
        .pointer("/detectedLanguage/language")
        .and_then(Value::as_str)
        .map(str::to_ascii_lowercase);
    Ok(Translation { text: text.to_owned(), detected })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> Vec<u8> {
        std::fs::read(format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
    }

    #[test]
    fn success() {
        let t = parse_response(200, &fixture("microsoft_ok.json")).unwrap();
        assert_eq!(t.text, "سلام دنیا");
        assert_eq!(t.detected.as_deref(), Some("en"));
    }

    #[test]
    fn line_breaks_preserved() {
        let t = parse_response(200, &fixture("microsoft_multi.json")).unwrap();
        assert_eq!(t.text, "First line.\nSecond line.\n\nThird paragraph.");
    }

    #[test]
    fn errors() {
        assert!(matches!(parse_response(401, &fixture("microsoft_401.json")), Err(ProviderError::Auth(m)) if m.contains("credentials")));
        assert!(matches!(parse_response(429, b"{}"), Err(ProviderError::RateLimited(_))));
        assert!(matches!(parse_response(200, b"[{\"translations\":[]}]"), Err(ProviderError::Parse(_))));
        assert!(matches!(parse_response(200, b"{\"error\":{\"message\":\"x\"}}"), Err(ProviderError::Parse(_))));
        assert!(matches!(parse_response(200, b"[1,2"), Err(ProviderError::Parse(_))));
        assert!(matches!(parse_response(200, b"[]"), Err(ProviderError::Parse(_))));
    }

    #[test]
    fn request_body() {
        let r = build_request(ENDPOINT, "a \"quote\"\nline", "fa");
        assert!(r.url.ends_with("api-version=3.0&to=fa"));
        assert_eq!(String::from_utf8(r.body.unwrap()).unwrap(), r#"[{"Text":"a \"quote\"\nline"}]"#);
    }
}
