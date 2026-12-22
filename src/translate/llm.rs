//! `llm`: any OpenAI-compatible chat-completions API (OpenAI, Gemini's OpenAI-compatible
//! endpoint, OpenRouter, Groq, a local Ollama / LM Studio server, ...).

use serde_json::{json, Value};

use super::{check_status, ProviderError, Request, Translation, Translator};
use crate::detect::Language;
use crate::http;

pub struct Llm {
    pub id: String,
    pub base_url: String,
    pub model: String,
    /// Optional: local servers usually need no key.
    pub key: Option<String>,
}

impl Translator for Llm {
    fn id(&self) -> &str {
        &self.id
    }

    fn display_name(&self) -> &str {
        &self.id
    }

    fn translate(&self, req: &Request) -> Result<Translation, ProviderError> {
        if self.base_url.is_empty() || self.model.is_empty() {
            return Err(ProviderError::NotConfigured("base_url and model are required".into()));
        }
        let r = build_request(&self.base_url, &self.model, self.key.as_deref(), req.text, req.target);
        let resp = http::send(&r, req.timeout)?;
        parse_response(resp.status, &resp.body)
    }
}

pub fn system_prompt(target: &Language) -> String {
    format!(
        "You are a translation engine. Translate the user's text into {}. \
         Output only the translation, with no explanations, notes or quotes. \
         Keep the original line breaks and formatting. \
         Leave code, URLs, e-mail addresses and file paths unchanged.",
        target.name
    )
}

pub fn build_request(base_url: &str, model: &str, key: Option<&str>, text: &str, target: &Language) -> http::Request {
    let url = format!("{}/chat/completions", base_url.trim_end_matches('/'));
    let body = json!({
        "model": model,
        "temperature": 0,
        "messages": [
            { "role": "system", "content": system_prompt(target) },
            { "role": "user", "content": text },
        ],
    })
    .to_string();
    let mut r = http::Request::post(url, "application/json", body);
    if let Some(key) = key.filter(|k| !k.is_empty()) {
        r = r.header("Authorization", &format!("Bearer {key}"));
    }
    r
}

/// Response: `{"choices":[{"message":{"content":".."}}]}`.
pub fn parse_response(status: u16, body: &[u8]) -> Result<Translation, ProviderError> {
    check_status(status, || super::error_message(body))?;
    let v: Value = serde_json::from_slice(body).map_err(|e| ProviderError::Parse(e.to_string()))?;
    if let Some(msg) = v.pointer("/error/message").and_then(Value::as_str) {
        return Err(ProviderError::Parse(msg.to_owned()));
    }
    let text = v
        .pointer("/choices/0/message/content")
        .and_then(Value::as_str)
        .ok_or_else(|| ProviderError::Parse("missing choices[0].message.content".into()))?;
    let text = text.trim_matches(|c: char| c == '\n' || c == '\r' || c == ' ');
    if text.trim().is_empty() {
        return Err(ProviderError::Empty);
    }
    Ok(Translation { text: text.to_owned(), detected: None })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detect::PERSIAN;

    fn fixture(name: &str) -> Vec<u8> {
        std::fs::read(format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
    }

    #[test]
    fn success_trims_outer_whitespace_only() {
        let t = parse_response(200, &fixture("llm_ok.json")).unwrap();
        assert_eq!(t.text, "سطر اول\nسطر دوم");
    }

    #[test]
    fn errors() {
        assert!(matches!(parse_response(401, &fixture("llm_401.json")), Err(ProviderError::Auth(m)) if m.contains("Incorrect API key")));
        assert!(matches!(parse_response(429, b"{}"), Err(ProviderError::RateLimited(_))));
        assert!(matches!(parse_response(200, b"{\"choices\":[]}"), Err(ProviderError::Parse(_))));
        assert!(matches!(parse_response(200, b"{\"choices\":[{\"message\":{\"content\":\"\\n\"}}]}"), Err(ProviderError::Empty)));
        assert!(matches!(parse_response(200, b"{"), Err(ProviderError::Parse(_))));
    }

    #[test]
    fn request() {
        let r = build_request("http://localhost:11434/v1/", "qwen", None, "hi", &PERSIAN);
        assert_eq!(r.url, "http://localhost:11434/v1/chat/completions");
        assert!(!r.headers.iter().any(|(k, _)| k == "Authorization"));
        let body: Value = serde_json::from_slice(r.body.as_deref().unwrap()).unwrap();
        assert_eq!(body["temperature"], 0);
        assert_eq!(body["messages"][1]["content"], "hi");
        assert!(body["messages"][0]["content"].as_str().unwrap().contains("Persian"));

        let r = build_request("https://api.openai.com/v1", "gpt-4o-mini", Some("sk-x"), "hi", &PERSIAN);
        assert!(r.headers.contains(&("Authorization".into(), "Bearer sk-x".into())));
    }
}
