//! Hides secrets in any text that may be logged, stored or shown as an error.
//! Use it on every error message and log line that could carry provider output.

const MASK: &str = "[REDACTED]";

/// Keys whose value is hidden in `key=value` and `"key":"value"` forms.
const KEYS: &[&str] = &[
    "access_token",
    "refresh_token",
    "id_token",
    "client_secret",
    "api_key",
    "apikey",
    "password",
    "token",
    "code",
];

/// Replaces bearer tokens, `sk-` keys, JWTs and token/code query or JSON
/// values with `[REDACTED]`.
#[must_use]
pub fn redact(input: &str) -> String {
    let mut text = replace_spans(input, bearer_span);
    text = replace_spans(&text, sk_span);
    text = replace_spans(&text, jwt_span);
    for key in KEYS {
        text = replace_spans(&text, |s, from| keyed_span(s, from, key));
    }
    text
}

fn replace_spans(s: &str, find: impl Fn(&str, usize) -> Option<(usize, usize)>) -> String {
    let mut out = String::with_capacity(s.len());
    let mut last = 0;
    let mut from = 0;
    while let Some((start, end)) = find(s, from) {
        if start < last || end <= start {
            break;
        }
        out.push_str(&s[last..start]);
        out.push_str(MASK);
        last = end;
        from = end;
    }
    out.push_str(&s[last..]);
    out
}

fn is_token_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~' | b'+' | b'/' | b'=')
}

fn boundary_before(bytes: &[u8], start: usize) -> bool {
    start == 0 || !(bytes[start - 1].is_ascii_alphanumeric() || bytes[start - 1] == b'_')
}

fn bearer_span(s: &str, from: usize) -> Option<(usize, usize)> {
    let lower = s.to_ascii_lowercase();
    let bytes = s.as_bytes();
    let mut at = from;
    while let Some(pos) = lower.get(at..)?.find("bearer") {
        let start = at + pos;
        at = start + 6;
        if !boundary_before(bytes, start) {
            continue;
        }
        let mut j = at;
        while j < bytes.len() && matches!(bytes[j], b' ' | b'\t') {
            j += 1;
        }
        if j == at {
            continue;
        }
        let token_start = j;
        while j < bytes.len() && is_token_byte(bytes[j]) {
            j += 1;
        }
        if j > token_start {
            return Some((token_start, j));
        }
    }
    None
}

fn sk_span(s: &str, from: usize) -> Option<(usize, usize)> {
    let bytes = s.as_bytes();
    let mut at = from;
    while let Some(pos) = s.get(at..)?.find("sk-") {
        let start = at + pos;
        at = start + 3;
        if !boundary_before(bytes, start) {
            continue;
        }
        let mut j = at;
        while j < bytes.len()
            && (bytes[j].is_ascii_alphanumeric() || matches!(bytes[j], b'-' | b'_'))
        {
            j += 1;
        }
        if j - at >= 8 {
            return Some((start, j));
        }
    }
    None
}

fn jwt_span(s: &str, from: usize) -> Option<(usize, usize)> {
    let bytes = s.as_bytes();
    let mut i = from;
    while i < bytes.len() {
        let is_run = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.');
        if !is_run(bytes[i]) {
            i += 1;
            continue;
        }
        let start = i;
        while i < bytes.len() && is_run(bytes[i]) {
            i += 1;
        }
        let mut end = i;
        while end > start && bytes[end - 1] == b'.' {
            end -= 1;
        }
        let parts: Vec<&[u8]> = bytes[start..end].split(|b| *b == b'.').collect();
        if parts.len() == 3
            && parts.iter().all(|p| {
                p.len() >= 10
                    && p.iter()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            })
        {
            return Some((start, end));
        }
    }
    None
}

fn keyed_span(s: &str, from: usize, key: &str) -> Option<(usize, usize)> {
    let lower = s.to_ascii_lowercase();
    let bytes = s.as_bytes();
    let mut at = from;
    while let Some(pos) = lower.get(at..)?.find(key) {
        let start = at + pos;
        at = start + key.len();
        if !boundary_before(bytes, start) {
            continue;
        }
        let mut j = at;
        let quoted_key = start > 0
            && matches!(bytes[start - 1], b'"' | b'\'')
            && j < bytes.len()
            && bytes[j] == bytes[start - 1];
        if quoted_key {
            j += 1;
        }
        while j < bytes.len() && bytes[j] == b' ' {
            j += 1;
        }
        let Some(&sep) = bytes.get(j) else { continue };
        if sep != b'=' && !(sep == b':' && quoted_key) {
            continue;
        }
        j += 1;
        while j < bytes.len() && bytes[j] == b' ' {
            j += 1;
        }
        let Some(&first) = bytes.get(j) else { continue };
        if first == b'"' || first == b'\'' {
            let value_start = j + 1;
            let value_end = s[value_start..]
                .find(first as char)
                .map_or(s.len(), |p| value_start + p);
            if value_end > value_start {
                return Some((value_start, value_end));
            }
        } else {
            if key == "code" && sep == b':' {
                continue;
            }
            let value_start = j;
            while j < bytes.len()
                && !bytes[j].is_ascii_whitespace()
                && !matches!(bytes[j], b'&' | b',' | b'"' | b'\'' | b'}' | b';' | b')')
            {
                j += 1;
            }
            if j > value_start {
                return Some((value_start, j));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::redact;

    #[test]
    fn hides_bearer_sk_jwt_and_keyed_values() {
        let jwt = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.abcdefghijSIGNATURE";
        let text = format!(
            "Authorization: Bearer abc123.def456 key sk-proj-ABCDEF123456 jwt {jwt} \
             ?code=xyz789&access_token=tok123 {{\"refresh_token\":\"r-1\",\"code\":\"c-2\"}}"
        );
        let out = redact(&text);
        for secret in [
            "abc123",
            "ABCDEF123456",
            jwt,
            "xyz789",
            "tok123",
            "r-1",
            "c-2",
        ] {
            assert!(!out.contains(secret), "{secret} sigue en: {out}");
        }
        assert!(out.contains("[REDACTED]"));
    }

    #[test]
    fn keeps_harmless_text() {
        let text = "error code: 500 en status_code=7 de la tarea sk-corta";
        assert_eq!(
            redact(text),
            "error code: 500 en status_code=7 de la tarea sk-corta"
        );
    }
}
