//! `mymemory`: the official free MyMemory API (no key; optional e-mail raises the daily limit).
//!
//! MyMemory accepts at most 500 bytes per request, so longer text is split into chunks at
//! line breaks / sentence ends / spaces and translated piece by piece.

use std::time::Instant;

use serde_json::Value;

use super::{check_status, ProviderError, Request, Translation, Translator};
use crate::encode::{html_unescape, url_encode};
use crate::http;

const ENDPOINT: &str = "https://api.mymemory.translated.net/get";
const MAX_CHUNK_BYTES: usize = 480;

pub struct MyMemory {
    pub email: Option<String>,
}

impl Translator for MyMemory {
    fn id(&self) -> &str {
        "mymemory"
    }

    fn display_name(&self) -> &str {
        "MyMemory"
    }

    fn translate(&self, req: &Request) -> Result<Translation, ProviderError> {
        let started = Instant::now();
        let mut out = String::new();
        for piece in split_chunks(req.text, MAX_CHUNK_BYTES) {
            match piece {
                Piece::Separator(s) => out.push_str(s),
                Piece::Text(s) => {
                    let remaining = req.timeout.checked_sub(started.elapsed()).ok_or(ProviderError::Timeout)?;
                    let r = build_request(s, req.source.code, req.target.code, self.email.as_deref());
                    let resp = http::send(&r, remaining)?;
                    out.push_str(&parse_response(resp.status, &resp.body)?.text);
                }
            }
        }
        Ok(Translation { text: out, detected: None })
    }
}

pub fn build_request(text: &str, source: &str, target: &str, email: Option<&str>) -> http::Request {
    let mut url = format!("{ENDPOINT}?q={}&langpair={}", url_encode(text), url_encode(&format!("{source}|{target}")));
    if let Some(email) = email.filter(|e| !e.trim().is_empty()) {
        url.push_str("&de=");
        url.push_str(&url_encode(email.trim()));
    }
    http::Request::get(url)
}

/// Response: `{"responseData":{"translatedText":".."},"responseStatus":200,"quotaFinished":false}`.
/// `responseStatus` is sometimes a number and sometimes a string.
pub fn parse_response(status: u16, body: &[u8]) -> Result<Translation, ProviderError> {
    check_status(status, || super::error_message(body))?;
    let v: Value = serde_json::from_slice(body).map_err(|e| ProviderError::Parse(e.to_string()))?;
    let inner_status = match v.get("responseStatus") {
        Some(Value::Number(n)) => n.as_u64().unwrap_or(0) as u16,
        Some(Value::String(s)) => s.trim().parse().unwrap_or(0),
        _ => 0,
    };
    let text = v.pointer("/responseData/translatedText").and_then(Value::as_str).unwrap_or("");
    let details = || v.get("responseDetails").and_then(Value::as_str).unwrap_or(text).to_owned();
    if v.get("quotaFinished").and_then(Value::as_bool) == Some(true) {
        return Err(ProviderError::RateLimited(details()));
    }
    if inner_status != 200 {
        return Err(match inner_status {
            429 => ProviderError::RateLimited(details()),
            401 | 403 if details().to_ascii_uppercase().contains("LANGUAGE") => ProviderError::Unsupported(details()),
            0 => ProviderError::Parse("missing responseStatus".into()),
            code => check_status(code, details).err().unwrap_or(ProviderError::Parse(details())),
        });
    }
    if text.trim().is_empty() {
        return Err(ProviderError::Empty);
    }
    Ok(Translation { text: html_unescape(text), detected: None })
}

#[derive(Debug, PartialEq)]
pub enum Piece<'a> {
    /// Text to translate.
    Text(&'a str),
    /// Whitespace/line breaks kept as-is between chunks.
    Separator(&'a str),
}

/// Splits `text` into chunks of at most `max` bytes, preferring line breaks, then sentence
/// ends, then spaces. Line breaks are returned as separators so they survive translation.
pub fn split_chunks(text: &str, max: usize) -> Vec<Piece<'_>> {
    let mut pieces = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        // Leading line breaks become a separator.
        let nl = rest.len() - rest.trim_start_matches(['\n', '\r']).len();
        if nl > 0 {
            pieces.push(Piece::Separator(&rest[..nl]));
            rest = &rest[nl..];
            continue;
        }
        let line_end = rest.find(['\n', '\r']).unwrap_or(rest.len());
        let line = &rest[..line_end];
        let take = if line.len() <= max { line.len() } else { split_point(line, max) };
        let chunk = &line[..take];
        if !chunk.trim().is_empty() {
            pieces.push(Piece::Text(chunk));
        } else if !chunk.is_empty() {
            pieces.push(Piece::Separator(chunk));
        }
        rest = &rest[take..];
    }
    pieces
}

fn split_point(line: &str, max: usize) -> usize {
    let mut limit = max.min(line.len());
    while !line.is_char_boundary(limit) {
        limit -= 1;
    }
    let window = &line[..limit];
    let sentence = window.rfind(['.', '!', '?', '؟', '。']).map(|i| i + window[i..].chars().next().map_or(1, char::len_utf8));
    let space = window.rfind(' ').map(|i| i + 1);
    match sentence.or(space) {
        Some(p) if p > limit / 3 => p,
        _ => space.filter(|&p| p > 0).unwrap_or(limit.max(1)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> Vec<u8> {
        std::fs::read(format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
    }

    #[test]
    fn success_and_entities() {
        let t = parse_response(200, &fixture("mymemory_ok.json")).unwrap();
        assert_eq!(t.text, "It's a \"good\" day");
    }

    #[test]
    fn quota_and_errors() {
        assert!(matches!(parse_response(200, &fixture("mymemory_quota.json")), Err(ProviderError::RateLimited(_))));
        assert!(matches!(parse_response(200, &fixture("mymemory_bad_pair.json")), Err(ProviderError::Unsupported(_))));
        assert!(matches!(parse_response(200, br#"{"responseStatus":"200","responseData":{"translatedText":""}}"#), Err(ProviderError::Empty)));
        assert!(matches!(parse_response(200, b"nope"), Err(ProviderError::Parse(_))));
        assert!(matches!(parse_response(200, b"{}"), Err(ProviderError::Parse(_))));
        assert!(matches!(parse_response(500, b""), Err(ProviderError::Server(500))));
    }

    #[test]
    fn string_status_accepted() {
        let t = parse_response(200, br#"{"responseStatus":"200","responseData":{"translatedText":"x"}}"#).unwrap();
        assert_eq!(t.text, "x");
    }

    #[test]
    fn request_url() {
        let r = build_request("a&b", "en", "fa", Some(" me@example.com "));
        assert_eq!(r.url, "https://api.mymemory.translated.net/get?q=a%26b&langpair=en%7Cfa&de=me%40example.com");
        assert!(!build_request("a", "en", "fa", Some("")).url.contains("de="));
    }

    #[test]
    fn chunking_keeps_line_breaks() {
        let pieces = split_chunks("one\n\ntwo\r\nthree", 480);
        assert_eq!(
            pieces,
            vec![
                Piece::Text("one"),
                Piece::Separator("\n\n"),
                Piece::Text("two"),
                Piece::Separator("\r\n"),
                Piece::Text("three")
            ]
        );
    }

    #[test]
    fn chunking_long_lines() {
        let sentence = "این یک جمله نسبتاً طولانی فارسی است. ";
        let text = sentence.repeat(30);
        let pieces = split_chunks(&text, 480);
        let mut rebuilt = String::new();
        for p in &pieces {
            match p {
                Piece::Text(s) => {
                    assert!(s.len() <= 480, "chunk too long: {}", s.len());
                    rebuilt.push_str(s);
                }
                Piece::Separator(s) => rebuilt.push_str(s),
            }
        }
        assert_eq!(rebuilt, text, "no text may be lost");
        assert!(pieces.len() > 1);
    }

    #[test]
    fn chunking_without_spaces() {
        let text = "x".repeat(1000);
        let pieces = split_chunks(&text, 480);
        assert_eq!(pieces.len(), 3);
    }
}
