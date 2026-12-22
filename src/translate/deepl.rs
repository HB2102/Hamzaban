//! `deepl`: DeepL API with the user's own key.
//!
//! Free-plan keys end in `:fx` and use `api-free.deepl.com`; other keys use `api.deepl.com`.
//! If DeepL doesn't support a language it answers with HTTP 400, which is reported as
//! "not supported" so the chain moves on.

use serde_json::{json, Value};

use super::{check_status, ProviderError, Request, Translation, Translator};
use crate::http;

pub struct DeepL {
    pub id: String,
    pub key: Option<String>,
}

impl Translator for DeepL {
    fn id(&self) -> &str {
        &self.id
    }

    fn display_name(&self) -> &str {
        "DeepL"
    }

    fn translate(&self, req: &Request) -> Result<Translation, ProviderError> {
        let key = self.key.as_deref().ok_or_else(|| ProviderError::NotConfigured("no API key".into()))?;
        let resp = http::send(&build_request(key, req.text, req.target.code), req.timeout)?;
        parse_response(resp.status, &resp.body)
    }
}

pub fn endpoint(key: &str) -> &'static str {
    if key.trim_end().ends_with(":fx") {
        "https://api-free.deepl.com/v2/translate"
    } else {
        "https://api.deepl.com/v2/translate"
    }
}

/// DeepL's target-language codes ("EN" alone is deprecated as a target).
pub fn target_code(code: &str) -> String {
    match code {
        "en" => "EN-US".to_owned(),
        other => other.to_ascii_uppercase(),
    }
}

pub fn build_request(key: &str, text: &str, target: &str) -> http::Request {
    let body = json!({ "text": [text], "target_lang": target_code(target) }).to_string();
    http::Request::post(endpoint(key), "application/json", body).header("Authorization", &format!("DeepL-Auth-Key {}", key.trim()))
}

/// Response: `{"translations":[{"detected_source_language":"EN","text":".."}]}`.
pub fn parse_response(status: u16, body: &[u8]) -> Result<Translation, ProviderError> {
    match status {
        456 => return Err(ProviderError::RateLimited("quota exceeded".into())),
        400 => {
            let msg = super::error_message(body);
            if msg.to_ascii_lowercase().contains("not supported") || msg.to_ascii_lowercase().contains("target_lang") {
                return Err(ProviderError::Unsupported(msg));
            }
            return Err(ProviderError::Status(400, msg));
        }
        _ => check_status(status, || super::error_message(body))?,
    }
    let v: Value = serde_json::from_slice(body).map_err(|e| ProviderError::Parse(e.to_string()))?;
    let first = v
        .pointer("/translations/0")
        .ok_or_else(|| ProviderError::Parse("missing translations[0]".into()))?;
    let text = first
        .get("text")
        .and_then(Value::as_str)
        .ok_or_else(|| ProviderError::Parse("missing text".into()))?;
    if text.trim().is_empty() {
        return Err(ProviderError::Empty);
    }
    let detected = first.get("detected_source_language").and_then(Value::as_str).map(str::to_ascii_lowercase);
    Ok(Translation { text: text.to_owned(), detected })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> Vec<u8> {
        std::fs::read(format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
    }

    #[test]
    fn picks_endpoint_from_key() {
        assert_eq!(endpoint("abc:fx"), "https://api-free.deepl.com/v2/translate");
        assert_eq!(endpoint("abc"), "https://api.deepl.com/v2/translate");
    }

    #[test]
    fn success() {
        let t = parse_response(200, &fixture("deepl_ok.json")).unwrap();
        assert_eq!(t.text, "Hello world\nSecond line");
        assert_eq!(t.detected.as_deref(), Some("fa"));
    }

    #[test]
    fn errors() {
        assert!(matches!(parse_response(400, &fixture("deepl_unsupported.json")), Err(ProviderError::Unsupported(_))));
        assert!(matches!(parse_response(456, b""), Err(ProviderError::RateLimited(_))));
        assert!(matches!(parse_response(403, b"{\"message\":\"Wrong key\"}"), Err(ProviderError::Auth(m)) if m == "Wrong key"));
        assert!(matches!(parse_response(200, b"{\"translations\":[]}"), Err(ProviderError::Parse(_))));
        assert!(matches!(parse_response(200, b"<html>"), Err(ProviderError::Parse(_))));
    }

    #[test]
    fn request() {
        let r = build_request("k:fx", "سلام", "en");
        assert!(r.headers.contains(&("Authorization".into(), "DeepL-Auth-Key k:fx".into())));
        let body: Value = serde_json::from_slice(r.body.as_deref().unwrap()).unwrap();
        assert_eq!(body, json!({"text":["سلام"],"target_lang":"EN-US"}));
    }
}
