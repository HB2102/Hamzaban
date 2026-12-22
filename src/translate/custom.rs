//! `custom`: an HTTP translation API defined entirely in config.
//!
//! ```toml
//! [[providers]]
//! id = "my_api"
//! type = "custom"
//! method = "POST"
//! url = "https://example.com/translate?to={target}"
//! headers = { "Authorization" = "Bearer {key}", "Content-Type" = "application/json" }
//! body = '{"text": {text_json}, "source": "{source}", "target": "{target}"}'
//! result_path = "data.translation"
//! lang_map = { fa = "pes" }
//! ```

use std::collections::BTreeMap;

use serde_json::Value;

use super::{check_status, ProviderError, Request, Translation, Translator};
use crate::encode::{json_string, url_encode};
use crate::http;

pub struct Custom {
    pub id: String,
    pub method: String,
    pub url: String,
    pub headers: BTreeMap<String, String>,
    pub body: Option<String>,
    pub result_path: String,
    pub lang_map: BTreeMap<String, String>,
    pub key: Option<String>,
}

/// Values substituted into the templates.
pub struct Vars<'a> {
    pub text: &'a str,
    pub source: &'a str,
    pub target: &'a str,
    pub key: &'a str,
}

impl Custom {
    fn map_lang<'a>(&'a self, code: &'a str) -> &'a str {
        self.lang_map.get(code).map(String::as_str).unwrap_or(code)
    }

    pub fn build_request(&self, text: &str, source: &str, target: &str) -> Result<http::Request, ProviderError> {
        let vars = Vars {
            text,
            source: self.map_lang(source),
            target: self.map_lang(target),
            key: self.key.as_deref().unwrap_or(""),
        };
        let method = match self.method.to_ascii_uppercase().as_str() {
            "GET" | "" => "GET",
            "POST" => "POST",
            other => return Err(ProviderError::NotConfigured(format!("unsupported method \"{other}\""))),
        };
        let mut req = http::Request {
            method,
            url: fill(&self.url, &vars),
            headers: Vec::new(),
            body: None,
        };
        for (k, v) in &self.headers {
            req = req.header(k, &fill(v, &vars));
        }
        if method == "POST" {
            let body = self.body.as_deref().map(|b| fill(b, &vars)).unwrap_or_default();
            if !req.headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("content-type")) {
                let ct = if body.trim_start().starts_with(['{', '[']) { "application/json" } else { "application/x-www-form-urlencoded" };
                req = req.header("Content-Type", ct);
            }
            req.body = Some(body.into_bytes());
        }
        Ok(req)
    }

    pub fn parse_response(&self, status: u16, body: &[u8]) -> Result<Translation, ProviderError> {
        check_status(status, || super::error_message(body))?;
        let v: Value = serde_json::from_slice(body).map_err(|e| ProviderError::Parse(e.to_string()))?;
        let text = lookup(&v, &self.result_path)?;
        if text.trim().is_empty() {
            return Err(ProviderError::Empty);
        }
        Ok(Translation { text, detected: None })
    }
}

impl Translator for Custom {
    fn id(&self) -> &str {
        &self.id
    }

    fn display_name(&self) -> &str {
        &self.id
    }

    fn translate(&self, req: &Request) -> Result<Translation, ProviderError> {
        if self.url.is_empty() || self.result_path.is_empty() {
            return Err(ProviderError::NotConfigured("url and result_path are required".into()));
        }
        let r = self.build_request(req.text, req.source.code, req.target.code)?;
        let resp = http::send(&r, req.timeout)?;
        self.parse_response(resp.status, &resp.body)
    }
}

/// Replaces `{text}`, `{text_json}`, `{source}`, `{target}` and `{key}` in `template`.
/// Any other braces (e.g. JSON syntax) are left untouched.
pub fn fill(template: &str, vars: &Vars) -> String {
    let mut out = String::with_capacity(template.len() + vars.text.len() * 3);
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let replacement = after.find('}').and_then(|close| {
            let value = match &after[..close] {
                "text" => url_encode(vars.text),
                "text_json" => json_string(vars.text),
                "source" => vars.source.to_owned(),
                "target" => vars.target.to_owned(),
                "key" => vars.key.to_owned(),
                _ => return None,
            };
            Some((value, close))
        });
        match replacement {
            Some((value, close)) => {
                out.push_str(&value);
                rest = &after[close + 1..];
            }
            None => {
                out.push('{');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// Follows a dot path such as `data.translations.0.text` into `v`. The target must be a string
/// (numbers are accepted too; an array of strings is joined).
pub fn lookup(v: &Value, path: &str) -> Result<String, ProviderError> {
    let mut cur = v;
    for seg in path.split('.').filter(|s| !s.is_empty()) {
        cur = match cur {
            Value::Array(items) => seg.parse::<usize>().ok().and_then(|i| items.get(i)),
            Value::Object(map) => map.get(seg),
            _ => None,
        }
        .ok_or_else(|| ProviderError::Parse(format!("result_path \"{path}\" not found (at \"{seg}\")")))?;
    }
    match cur {
        Value::String(s) => Ok(s.clone()),
        Value::Number(n) => Ok(n.to_string()),
        Value::Array(items) if items.iter().all(Value::is_string) => {
            Ok(items.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(""))
        }
        _ => Err(ProviderError::Parse(format!("result_path \"{path}\" is not a string"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn vars(text: &str) -> Vars<'_> {
        Vars { text, source: "en", target: "fa", key: "SECRET" }
    }

    #[test]
    fn fills_placeholders() {
        let t = r#"{"text": {text_json}, "source": "{source}", "target": "{target}"}"#;
        assert_eq!(fill(t, &vars("hi")), r#"{"text": "hi", "source": "en", "target": "fa"}"#);
        assert_eq!(fill("https://x/?q={text}&to={target}", &vars("a b&c")), "https://x/?q=a%20b%26c&to=fa");
        assert_eq!(fill("Bearer {key}", &vars("")), "Bearer SECRET");
    }

    #[test]
    fn text_json_escapes_quotes_newlines_and_keeps_persian() {
        let filled = fill("{\"t\": {text_json}}", &vars("گفت \"سلام\"\nخط دوم"));
        assert_eq!(filled, "{\"t\": \"گفت \\\"سلام\\\"\\nخط دوم\"}");
        let parsed: Value = serde_json::from_str(&filled).unwrap();
        assert_eq!(parsed["t"], "گفت \"سلام\"\nخط دوم");
    }

    #[test]
    fn unknown_and_unbalanced_braces_untouched() {
        assert_eq!(fill("{unknown} {text", &vars("x")), "{unknown} {text");
        assert_eq!(fill("{{target}}", &vars("x")), "{fa}");
        assert_eq!(fill("", &vars("x")), "");
    }

    #[test]
    fn result_path_lookup() {
        let v = json!({"data": {"translation": "ok", "list": [{"text": "first"}, {"text": "second"}], "n": 5, "parts": ["a", "b"]}});
        assert_eq!(lookup(&v, "data.translation").unwrap(), "ok");
        assert_eq!(lookup(&v, "data.list.1.text").unwrap(), "second");
        assert_eq!(lookup(&v, "data.n").unwrap(), "5");
        assert_eq!(lookup(&v, "data.parts").unwrap(), "ab");
        assert_eq!(lookup(&json!([["x"]]), "0.0").unwrap(), "x");
    }

    #[test]
    fn result_path_missing() {
        let v = json!({"data": {"list": [1]}});
        assert!(matches!(lookup(&v, "data.missing"), Err(ProviderError::Parse(_))));
        assert!(matches!(lookup(&v, "data.list.5"), Err(ProviderError::Parse(_))));
        assert!(matches!(lookup(&v, "data.list.x"), Err(ProviderError::Parse(_))));
        assert!(matches!(lookup(&v, "data"), Err(ProviderError::Parse(_))));
    }

    fn provider() -> Custom {
        Custom {
            id: "my_api".into(),
            method: "POST".into(),
            url: "https://example.com/translate?to={target}".into(),
            headers: BTreeMap::from([("Authorization".into(), "Bearer {key}".into())]),
            body: Some(r#"{"text": {text_json}, "source": "{source}", "target": "{target}"}"#.into()),
            result_path: "data.translation".into(),
            lang_map: BTreeMap::from([("fa".into(), "pes".into())]),
            key: Some("K".into()),
        }
    }

    #[test]
    fn builds_request_with_lang_map() {
        let r = provider().build_request("hello", "en", "fa").unwrap();
        assert_eq!(r.method, "POST");
        assert_eq!(r.url, "https://example.com/translate?to=pes");
        assert!(r.headers.contains(&("Authorization".into(), "Bearer K".into())));
        assert!(r.headers.contains(&("Content-Type".into(), "application/json".into())));
        let body: Value = serde_json::from_slice(r.body.as_deref().unwrap()).unwrap();
        assert_eq!(body, json!({"text": "hello", "source": "en", "target": "pes"}));
    }

    #[test]
    fn parses_custom_response() {
        let p = provider();
        let body = std::fs::read(format!("{}/tests/fixtures/custom_ok.json", env!("CARGO_MANIFEST_DIR"))).unwrap();
        assert_eq!(p.parse_response(200, &body).unwrap().text, "سلام\nدنیا");
        assert!(matches!(p.parse_response(200, b"{\"data\":{}}"), Err(ProviderError::Parse(_))));
        assert!(matches!(p.parse_response(401, b""), Err(ProviderError::Auth(_))));
        let mut get = provider();
        get.method = "get".into();
        assert!(get.build_request("x", "en", "fa").unwrap().body.is_none());
        get.method = "PUT".into();
        assert!(get.build_request("x", "en", "fa").is_err());
    }
}
