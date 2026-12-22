//! A small synchronous HTTP client on top of WinHTTP.
//!
//! Uses Windows' own TLS stack and certificate store and the system proxy settings.
//! Every call opens and closes its own WinHTTP session, so no connection outlives a request.

use std::time::Duration;

use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Networking::WinHttp::*;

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
pub struct UrlParts<'a> {
    pub secure: bool,
    pub host: &'a str,
    pub port: u16,
    /// Path plus query, always starting with `/`.
    pub path: String,
}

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

/// Closes a WinHTTP handle when dropped.
struct Handle(*mut core::ffi::c_void);

impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = WinHttpCloseHandle(self.0);
            }
        }
    }
}

fn last_error() -> HttpError {
    map_error(windows::core::Error::from_thread())
}

fn map_error(e: windows::core::Error) -> HttpError {
    let code = (e.code().0 as u32) & 0xFFFF;
    let what = match code {
        ERROR_WINHTTP_TIMEOUT => return HttpError::Timeout,
        12007 => "host name not resolved",
        12029 => "cannot connect",
        12030 => "connection aborted",
        12031 => "connection reset",
        12152 => "invalid server response",
        12175 => "TLS/certificate error",
        12038 | 12037 | 12044 | 12045 => "certificate problem",
        _ => "request failed",
    };
    HttpError::Network(format!("{what} (WinHTTP {code})"))
}

const DEFAULT_AGENT: &str = concat!("Mozilla/5.0 (Windows NT 10.0; Win64; x64) ", env!("CARGO_PKG_NAME"), "/", env!("CARGO_PKG_VERSION"));

const MAX_BODY: usize = 8 * 1024 * 1024;

/// Sends `req` and returns the status and body. `timeout` applies to each phase
/// (resolve, connect, send, receive).
pub fn send(req: &Request, timeout: Duration) -> Result<Response, HttpError> {
    let url = parse_url(&req.url).map_err(HttpError::Network)?;
    let ms = timeout.as_millis().clamp(500, i32::MAX as u128) as i32;
    // A User-Agent header in the request replaces the default agent string.
    let agent = req
        .headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("user-agent"))
        .map(|(_, v)| HSTRING::from(v.as_str()))
        .unwrap_or_else(|| HSTRING::from(DEFAULT_AGENT));

    unsafe {
        let session = Handle(WinHttpOpen(&agent, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0));
        if session.0.is_null() {
            return Err(last_error());
        }
        let _ = WinHttpSetTimeouts(session.0, ms, ms, ms, ms);
        let decompress = (WINHTTP_DECOMPRESSION_FLAG_GZIP | WINHTTP_DECOMPRESSION_FLAG_DEFLATE).to_ne_bytes();
        let _ = WinHttpSetOption(Some(session.0), WINHTTP_OPTION_DECOMPRESSION, Some(&decompress));

        let connect = Handle(WinHttpConnect(session.0, &HSTRING::from(url.host), url.port, 0));
        if connect.0.is_null() {
            return Err(last_error());
        }

        let flags = if url.secure { WINHTTP_FLAG_SECURE } else { WINHTTP_OPEN_REQUEST_FLAGS(0) };
        let request = Handle(WinHttpOpenRequest(
            connect.0,
            &HSTRING::from(req.method),
            &HSTRING::from(url.path.as_str()),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            flags,
        ));
        if request.0.is_null() {
            return Err(last_error());
        }

        let headers: String = req
            .headers
            .iter()
            .filter(|(k, _)| !k.eq_ignore_ascii_case("user-agent"))
            .map(|(k, v)| format!("{k}: {v}\r\n")).collect();
        let headers: Vec<u16> = headers.encode_utf16().collect();
        let body = req.body.as_deref().unwrap_or(&[]);
        WinHttpSendRequest(
            request.0,
            (!headers.is_empty()).then_some(&headers[..]),
            (!body.is_empty()).then_some(body.as_ptr() as *const _),
            body.len() as u32,
            body.len() as u32,
            0,
        )
        .map_err(map_error)?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut()).map_err(map_error)?;

        let mut status: u32 = 0;
        let mut size = std::mem::size_of::<u32>() as u32;
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(&mut status as *mut u32 as *mut _),
            &mut size,
            std::ptr::null_mut(),
        )
        .map_err(map_error)?;

        let mut out = Vec::new();
        loop {
            let mut available: u32 = 0;
            WinHttpQueryDataAvailable(request.0, &mut available).map_err(map_error)?;
            if available == 0 {
                break;
            }
            let start = out.len();
            out.resize(start + available as usize, 0);
            let mut read: u32 = 0;
            WinHttpReadData(request.0, out[start..].as_mut_ptr() as *mut _, available, &mut read).map_err(map_error)?;
            out.truncate(start + read as usize);
            if read == 0 {
                break;
            }
            if out.len() > MAX_BODY {
                return Err(HttpError::Network("response too large".into()));
            }
        }
        Ok(Response { status: status as u16, body: out })
    }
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
