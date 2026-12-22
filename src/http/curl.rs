//! The Linux backend: the system's `curl`.
//!
//! Everything about the request (URL, headers with API keys, the text) goes to curl through its
//! standard input as a config file (`curl -q -K -`), never on the command line, so other programs
//! can't see it in the process list. `-q` makes curl ignore the user's `~/.curlrc`.

use std::io::Write;
use std::process::{Command, Stdio};
use std::time::Duration;

use super::{HttpError, Request, Response, MAX_BODY};

const DEFAULT_AGENT: &str =
    concat!("Mozilla/5.0 (X11; Linux x86_64) ", env!("CARGO_PKG_NAME"), "/", env!("CARGO_PKG_VERSION"));

/// Sends `req` and returns the status and body. `timeout` limits the whole transfer.
pub fn send(req: &Request, timeout: Duration) -> Result<Response, HttpError> {
    let config = curl_config(req, timeout);
    let mut child = Command::new("curl")
        .args(["-q", "-K", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => HttpError::Network("curl is not installed".into()),
            _ => HttpError::Network(format!("cannot run curl: {e}")),
        })?;
    if let Some(mut stdin) = child.stdin.take() {
        // Writing fails only if curl died at once; its exit status says why.
        let _ = stdin.write_all(config.as_bytes());
    }
    let out = child.wait_with_output().map_err(|e| HttpError::Network(format!("curl: {e}")))?;
    match out.status.code() {
        Some(0) => parse_output(out.stdout),
        Some(28) => Err(HttpError::Timeout),
        Some(code) => {
            let stderr = String::from_utf8_lossy(&out.stderr);
            let message = stderr.lines().last().unwrap_or("").trim();
            Err(HttpError::Network(match code {
                6 => "could not resolve the host name".into(),
                7 => "could not connect".into(),
                63 => "response too large".into(),
                _ if message.is_empty() => format!("curl failed (exit code {code})"),
                _ => format!("curl failed (exit code {code}): {message}"),
            }))
        }
        None => Err(HttpError::Network("curl was killed".into())),
    }
}

/// curl's config-file syntax: one option per line, values in double quotes with C escapes.
fn curl_config(req: &Request, timeout: Duration) -> String {
    let mut c = String::new();
    let mut opt = |name: &str, value: &str| {
        c.push_str(name);
        c.push_str(" = \"");
        for ch in value.chars() {
            match ch {
                '\\' => c.push_str("\\\\"),
                '"' => c.push_str("\\\""),
                '\n' => c.push_str("\\n"),
                '\r' => c.push_str("\\r"),
                '\t' => c.push_str("\\t"),
                '\u{0B}' => c.push_str("\\v"),
                _ => c.push(ch),
            }
        }
        c.push_str("\"\n");
    };
    opt("url", &req.url);
    opt("request", req.method);
    opt("proto", "=http,https");
    opt("max-time", &format!("{:.1}", timeout.as_secs_f32().max(0.5)));
    opt("max-filesize", &MAX_BODY.to_string());
    let agent = req.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("user-agent"));
    opt("user-agent", agent.map_or(DEFAULT_AGENT, |(_, v)| v.as_str()));
    for (k, v) in req.headers.iter().filter(|(k, _)| !k.eq_ignore_ascii_case("user-agent")) {
        opt("header", &format!("{k}: {v}"));
    }
    if let Some(body) = &req.body {
        // --data-raw: unlike --data, a body starting with '@' is not read as a file name.
        opt("data-raw", &String::from_utf8_lossy(body));
    }
    // The status code goes after the body, on a line of its own.
    opt("write-out", "\n%{http_code}");
    c.push_str("silent\nshow-error\ncompressed\n");
    c
}

fn parse_output(mut stdout: Vec<u8>) -> Result<Response, HttpError> {
    let split = stdout.iter().rposition(|&b| b == b'\n').ok_or_else(|| HttpError::Network("no status from curl".into()))?;
    let status = std::str::from_utf8(&stdout[split + 1..])
        .ok()
        .and_then(|s| s.trim().parse::<u16>().ok())
        .ok_or_else(|| HttpError::Network("no status from curl".into()))?;
    if status == 0 {
        return Err(HttpError::Network("no response".into()));
    }
    stdout.truncate(split);
    Ok(Response { status, body: stdout })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_escapes_everything() {
        let req = Request::post("https://example.com/t?a=1", "application/json", "{\"q\": \"سلام\\n\"}\nline2")
            .header("Authorization", "Bearer k\"ey");
        let c = curl_config(&req, Duration::from_secs(4));
        assert!(c.contains("url = \"https://example.com/t?a=1\"\n"));
        assert!(c.contains("request = \"POST\"\n"));
        assert!(c.contains("header = \"Authorization: Bearer k\\\"ey\"\n"));
        assert!(c.contains("data-raw = \"{\\\"q\\\": \\\"سلام\\\\n\\\"}\\nline2\"\n"));
        assert!(c.contains("max-time = \"4.0\"\n"));
        // Every value is on one line.
        assert!(c.lines().all(|l| l.ends_with('"') || !l.contains('=')));
    }

    #[test]
    fn parses_body_and_status() {
        let r = parse_output(b"{\"a\":1}\n\n200".to_vec()).unwrap();
        assert_eq!(r.status, 200);
        assert_eq!(r.body, b"{\"a\":1}\n");
        let r = parse_output(b"\n429".to_vec()).unwrap();
        assert_eq!((r.status, r.body.len()), (429, 0));
        assert!(parse_output(b"\n000".to_vec()).is_err());
        assert!(parse_output(b"garbage".to_vec()).is_err());
    }
}
