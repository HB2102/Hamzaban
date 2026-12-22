//! `google_cloud`: Google Cloud Translation API v2 with the user's own key.

use serde_json::{json, Value};

use super::{check_status, ProviderError, Request, Translation, Translator};
use crate::encode::{html_unescape, url_encode};
use crate::http;

const ENDPOINT: &str = "https://translation.googleapis.com/language/translate/v2";

pub struct GoogleCloud {
    pub id: String,
    pub key: Option<String>,
}

impl Translator for GoogleCloud {
    fn id(&self) -> &str {
        &self.id
    }

    fn display_name(&self) -> &str {
        "Google Cloud"
    }

    fn translate(&self, req: &Request) -> Result<Translation, ProviderError> {
        let key = self.key.as_deref().ok_or_else(|| ProviderError::NotConfigured("no API key".into()))?;
        let resp = http::send(&build_request(key, req.text, req.target.code), req.timeout)?;
        parse_response(resp.status, &resp.body)
    }
}

pub fn build_request(key: &str, text: &str, target: &str) -> http::Request {
    let body = json!({ "q": text, "target": target, "format": "text" }).to_string();
    http::Request::post(format!("{ENDPOINT}?key={}", url_encode(key)), "application/json; charset=UTF-8", body)
}

/// Response: `{"data":{"translations":[{"translatedText":"..","detectedSourceLanguage":"en"}]}}`.
pub fn parse_response(status: u16, body: &[u8]) -> Result<Translation, ProviderError> {
    check_status(status, || super::error_message(body))?;
    let v: Value = serde_json::from_slice(body).map_err(|e| ProviderError::Parse(e.to_string()))?;
    let first = v
        .pointer("/data/translations/0")
        .ok_or_else(|| ProviderError::Parse("missing data.translations[0]".into()))?;
    let text = first
        .get("translatedText")
        .and_then(Value::as_str)
        .ok_or_else(|| ProviderError::Parse("missing translatedText".into()))?;
    if text.trim().is_empty() {
        return Err(ProviderError::Empty);
    }
    let detected = first.get("detectedSourceLanguage").and_then(Value::as_str).map(str::to_ascii_lowercase);
    Ok(Translation { text: html_unescape(text), detected })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> Vec<u8> {
        std::fs::read(format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
    }

    #[test]
    fn success_with_line_breaks() {
        let t = parse_response(200, &fixture("google_cloud_ok.json")).unwrap();
        assert_eq!(t.text, "سلام.\nحال شما چطور است؟");
        assert_eq!(t.detected.as_deref(), Some("en"));
    }

    #[test]
    fn errors() {
        assert!(matches!(parse_response(400, &fixture("google_cloud_error.json")), Err(ProviderError::Status(400, m)) if m.contains("API key not valid")));
        assert!(matches!(parse_response(403, &fixture("google_cloud_error.json")), Err(ProviderError::Auth(_))));
        assert!(matches!(parse_response(200, b"{\"data\":{}}"), Err(ProviderError::Parse(_))));
        assert!(matches!(parse_response(200, b"]["), Err(ProviderError::Parse(_))));
    }

    #[test]
    fn request() {
        let r = build_request("k+y", "hi", "fa");
        assert!(r.url.ends_with("?key=k%2By"));
        let body: Value = serde_json::from_slice(r.body.as_deref().unwrap()).unwrap();
        assert_eq!(body, json!({"q":"hi","target":"fa","format":"text"}));
    }
}
