//! Small text-encoding helpers: URL/form encoding, JSON string literals, HTML entities.

/// Percent-encodes `s` for use in a URL query or an `application/x-www-form-urlencoded` body.
///
/// Only RFC 3986 unreserved characters are left as-is; everything else (including spaces,
/// `&`, `+`, `#`, newlines and all non-ASCII text) is encoded as UTF-8 `%XX` sequences.
pub fn url_encode(s: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(s.len() * 3);
    for &b in s.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push('%');
            out.push(HEX[(b >> 4) as usize] as char);
            out.push(HEX[(b & 0xF) as usize] as char);
        }
    }
    out
}

/// Encodes key/value pairs as a query string / form body (`a=1&b=2`).
pub fn form_encode(pairs: &[(&str, &str)]) -> String {
    pairs
        .iter()
        .map(|(k, v)| format!("{}={}", url_encode(k), url_encode(v)))
        .collect::<Vec<_>>()
        .join("&")
}

/// Returns `s` as a JSON string literal, including the surrounding quotes.
pub fn json_string(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_else(|_| "\"\"".to_owned())
}

/// Decodes the few HTML entities translation APIs commonly return
/// (`&amp;`, `&lt;`, `&gt;`, `&quot;`, `&apos;`, `&#39;`, `&#x27;`, ...).
pub fn html_unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.to_owned();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(pos) = rest.find('&') {
        out.push_str(&rest[..pos]);
        rest = &rest[pos..];
        let decoded = rest.find(';').filter(|&end| end <= 10).and_then(|end| {
            let entity = &rest[1..end];
            let c = match entity {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                "nbsp" => Some('\u{A0}'),
                _ => {
                    let num = entity.strip_prefix('#')?;
                    let code = match num.strip_prefix(['x', 'X']) {
                        Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                        None => num.parse().ok()?,
                    };
                    char::from_u32(code)
                }
            }?;
            Some((c, end + 1))
        });
        match decoded {
            Some((c, len)) => {
                out.push(c);
                rest = &rest[len..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Masks a secret for display: `sk-…abcd`. Short secrets are fully masked.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn mask_secret(secret: &str) -> String {
    let chars: Vec<char> = secret.chars().collect();
    if chars.len() < 10 {
        return "•".repeat(chars.len().max(4));
    }
    let head: String = chars[..3].iter().collect();
    let tail: String = chars[chars.len() - 4..].iter().collect();
    format!("{head}…{tail}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_encoding_special_characters() {
        assert_eq!(url_encode("a b&c+d#e\nf"), "a%20b%26c%2Bd%23e%0Af");
        assert_eq!(url_encode("safe-_.~AZaz09"), "safe-_.~AZaz09");
        assert_eq!(url_encode("en|fa"), "en%7Cfa");
        assert_eq!(url_encode("100%"), "100%25");
    }

    #[test]
    fn url_encoding_persian() {
        // "سلام" = U+0633 U+0644 U+0627 U+0645
        assert_eq!(url_encode("سلام"), "%D8%B3%D9%84%D8%A7%D9%85");
        // ZWNJ U+200C = E2 80 8C
        assert_eq!(url_encode("\u{200C}"), "%E2%80%8C");
    }

    #[test]
    fn form_encoding() {
        assert_eq!(form_encode(&[("q", "a&b=c"), ("tl", "fa")]), "q=a%26b%3Dc&tl=fa");
    }

    #[test]
    fn json_string_escapes() {
        assert_eq!(json_string("he said \"hi\"\nبعد"), "\"he said \\\"hi\\\"\\nبعد\"");
        assert_eq!(json_string("back\\slash\ttab"), "\"back\\\\slash\\ttab\"");
    }

    #[test]
    fn html_entities() {
        assert_eq!(html_unescape("It&#39;s &quot;fine&quot; &amp; ok"), "It's \"fine\" & ok");
        assert_eq!(html_unescape("&lt;b&gt; &#x27;x&#X27;"), "<b> 'x'");
        assert_eq!(html_unescape("AT&T & co; &unknown; &#zz;"), "AT&T & co; &unknown; &#zz;");
        assert_eq!(html_unescape("no entities"), "no entities");
        assert_eq!(html_unescape("trailing &"), "trailing &");
    }

    #[test]
    fn masking() {
        assert_eq!(mask_secret("sk-proj-1234567890abcd"), "sk-…abcd");
        assert_eq!(mask_secret("short"), "•••••");
        assert_eq!(mask_secret(""), "••••");
    }
}
