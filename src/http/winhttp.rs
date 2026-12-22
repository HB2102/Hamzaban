//! The Windows backend: WinHTTP. Every call opens and closes its own WinHTTP session.

use std::time::Duration;

use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Networking::WinHttp::*;

use super::{parse_url, HttpError, Request, Response, MAX_BODY};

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

