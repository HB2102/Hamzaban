//! A small synchronous HTTP client: the request/response types shared by both platforms.
//!
//! Windows sends requests with WinHTTP (its own TLS stack, certificate store and proxy settings);
//! Linux runs the system's `curl`. Neither keeps a connection open between requests.

#[cfg(windows)]
mod winhttp;
#[cfg(windows)]
pub use winhttp::send;

#[cfg(target_os = "linux")]
mod curl;
#[cfg(target_os = "linux")]
pub use curl::send;

/// Responses larger than this are refused.
pub const MAX_BODY: usize = 8 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct Request {
    pub method: &'static str,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<Vec<u8>>,
}

impl Request {
    pub fn get(url: impl Into<String>) -> Request {
        Request { method: "GET", url: url.into(), headers: Vec::new(), body: None }
    }

    pub fn post(url: impl Into<String>, content_type: &str, body: impl Into<Vec<u8>>) -> Request {
        Request {
            method: "POST",
            url: url.into(),
            headers: vec![("Content-Type".into(), content_type.into())],
            body: Some(body.into()),
        }
    }

    pub fn header(mut self, name: &str, value: &str) -> Request {
        self.headers.retain(|(n, _)| !n.eq_ignore_ascii_case(name));
        self.headers.push((name.into(), value.into()));
        self
    }
}

#[derive(Debug, Clone)]
pub struct Response {
    pub status: u16,
    pub body: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum HttpError {
    Timeout,
    Network(String),
}

/// The parts of a URL WinHTTP needs.
#[derive(Debug, PartialEq)]
#[cfg_attr(not(windows), allow(dead_code))]
pub struct UrlParts<'a> {
    pub secure: bool,
    pub host: &'a str,
    pub port: u16,
    /// Path plus query, always starting with `/`.
    pub path: String,
}

#[cfg_attr(not(windows), allow(dead_code))]
pub fn parse_url(url: &str) -> Result<UrlParts<'_>, String> {
    let (secure, rest) = if let Some(r) = url.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = url.strip_prefix("http://") {
        (false, r)
    } else {
        return Err("URL must start with http:// or https://".into());
    };
    let split = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, path) = rest.split_at(split);
    let path = path.split('#').next().unwrap_or("");
    let path = if path.starts_with('/') { path.to_owned() } else { format!("/{path}") };
    if authority.contains('@') {
        return Err("credentials in URLs are not supported".into());
    }
    let default_port = if secure { 443 } else { 80 };
    let (host, port_str) = if let Some(v6) = authority.strip_prefix('[') {
        let (h, after) = v6.split_once(']').ok_or("unterminated IPv6 address")?;
        (h, after.strip_prefix(':'))
    } else {
        match authority.split_once(':') {
            Some((h, p)) => (h, Some(p)),
            None => (authority, None),
        }
    };
    let port = match port_str {
        Some(p) => p.parse::<u16>().map_err(|_| format!("invalid port \"{p}\""))?,
        None => default_port,
    };
    if host.is_empty() {
        return Err("URL has no host".into());
    }
    Ok(UrlParts { secure, host, port, path })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_urls() {
        assert_eq!(
            parse_url("https://translate.googleapis.com/translate_a/single?client=gtx&q=a").unwrap(),
            UrlParts { secure: true, host: "translate.googleapis.com", port: 443, path: "/translate_a/single?client=gtx&q=a".into() }
        );
        assert_eq!(
            parse_url("http://localhost:11434").unwrap(),
            UrlParts { secure: false, host: "localhost", port: 11434, path: "/".into() }
        );
        assert_eq!(parse_url("https://example.com?x=1").unwrap().path, "/?x=1");
        assert_eq!(parse_url("http://[::1]/").unwrap().port, 80);
        assert_eq!(parse_url("http://[::1]:8080/v1").unwrap().host, "::1");
        assert!(parse_url("ftp://x").is_err());
        assert!(parse_url("https://:80/").is_err());
        assert!(parse_url("https://h:notaport/").is_err());
    }
}
