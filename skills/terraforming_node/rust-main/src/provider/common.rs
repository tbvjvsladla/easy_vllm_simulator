//! Shared HTTP status classification, diagnostic text scanners, and validation helpers
//! reused across inner-harness provider adapters.

/// HTTP status codes indicating a runner/backend failure eligible for runner rotation.
/// Mirrors Campaign A `hermes-subagent-control-plane` `ROTATABLE_HTTP_STATUSES` and
/// `provider_claude_code::ROTATE_ON_STATUS`.
pub const ROTATE_ON_HTTP_STATUS: &[u16] = &[401, 402, 403, 408, 429, 500, 502, 503, 504, 529];

/// HTTP status codes indicating a rejected request that must not trigger runner rotation.
pub const REQUEST_REJECTED_HTTP_STATUS: &[u16] = &[400, 404, 413, 422];

/// Dangerous bypass or implicit-resume CLI tokens forbidden across all provider templates.
pub const COMMON_FORBIDDEN_TOKENS: &[&str] = &[
    "--last",
    "--dangerously-skip-permissions",
    "--dangerously-bypass-approvals-and-sandbox",
    "--ignore-user-config",
    "--ignore-rules",
    "--yolo",
    "bypassPermissions",
];

/// Classification outcome for an observed HTTP error status code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HttpStatusClassification {
    pub status: u16,
    pub rotate: bool,
    pub signal: &'static str,
}

/// Classifies an HTTP error status code into a rotatable runner failure or non-rotating request rejection.
#[must_use]
pub fn classify_http_status(status: u16) -> Option<HttpStatusClassification> {
    if ROTATE_ON_HTTP_STATUS.contains(&status) || (500..=599).contains(&status) {
        return Some(HttpStatusClassification {
            status,
            rotate: true,
            signal: "api_error",
        });
    }
    if REQUEST_REJECTED_HTTP_STATUS.contains(&status) {
        return Some(HttpStatusClassification {
            status,
            rotate: false,
            signal: "request_rejected",
        });
    }
    None
}

fn is_word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn has_word_boundary_before(bytes: &[u8], start: usize) -> bool {
    start == 0 || !is_word_byte(bytes[start - 1])
}

fn has_word_boundary_after(bytes: &[u8], end: usize) -> bool {
    end >= bytes.len() || !is_word_byte(bytes[end])
}

fn parse_http_error_code(bytes: &[u8], pos: usize) -> Option<u16> {
    if pos + 3 > bytes.len() {
        return None;
    }
    if !bytes[pos..pos + 3].iter().all(u8::is_ascii_digit) {
        return None;
    }
    if !has_word_boundary_after(bytes, pos + 3) {
        return None;
    }
    let code = std::str::from_utf8(&bytes[pos..pos + 3])
        .ok()?
        .parse::<u16>()
        .ok()?;
    (400..=599).contains(&code).then_some(code)
}

fn skip_sep(bytes: &[u8], mut pos: usize, extra: &[u8]) -> usize {
    while pos < bytes.len() && (bytes[pos].is_ascii_whitespace() || extra.contains(&bytes[pos])) {
        pos += 1;
    }
    pos
}

fn match_http_prefix_status(lower: &str) -> Option<u16> {
    let bytes = lower.as_bytes();
    let prefixes = [
        "api error",
        "http_status",
        "httpstatus",
        "status_code",
        "statuscode",
        "status",
        "http",
    ];
    for i in 0..bytes.len() {
        if !has_word_boundary_before(bytes, i) {
            continue;
        }
        let rest = &bytes[i..];
        for prefix in prefixes {
            let Some(after) = rest.strip_prefix(prefix.as_bytes()) else {
                continue;
            };
            let mut pos = i + prefix.len();
            if prefix == "http" && after.starts_with(b"/") {
                pos += 1;
                if pos < bytes.len() && bytes[pos].is_ascii_digit() {
                    pos += 1;
                    if pos + 1 < bytes.len()
                        && bytes[pos] == b'.'
                        && bytes[pos + 1].is_ascii_digit()
                    {
                        pos += 2;
                    }
                }
            }
            if !has_word_boundary_after(bytes, pos) {
                continue;
            }
            let code_pos = skip_sep(bytes, pos, b":=(");
            if code_pos > pos {
                if let Some(code) = parse_http_error_code(bytes, code_pos) {
                    return Some(code);
                }
            }
        }
    }
    None
}

fn match_paren_code_status(lower: &str) -> Option<u16> {
    let bytes = lower.as_bytes();
    let tokens = ["resource_exhausted", "rate_limit", "error"];
    for i in 0..bytes.len() {
        if !has_word_boundary_before(bytes, i) {
            continue;
        }
        for tok in tokens {
            if !bytes[i..].starts_with(tok.as_bytes()) {
                continue;
            }
            let mut pos = i + tok.len();
            if !has_word_boundary_after(bytes, pos) {
                continue;
            }
            pos = skip_sep(bytes, pos, b"");
            if bytes.get(pos) != Some(&b'(') {
                continue;
            }
            pos = skip_sep(bytes, pos + 1, b"");
            if !bytes[pos..].starts_with(b"code") {
                continue;
            }
            pos += 4;
            let after_code = skip_sep(bytes, pos, b":=");
            if after_code == pos {
                continue;
            }
            if let Some(code) = parse_http_error_code(bytes, after_code) {
                let close = skip_sep(bytes, after_code + 3, b"");
                if bytes.get(close) == Some(&b')') {
                    return Some(code);
                }
            }
        }
    }
    None
}

fn match_json_field_status(text: &str) -> Option<u16> {
    let bytes = text.as_bytes();
    let keys = [
        "\"status\"",
        "\"status_code\"",
        "\"statuscode\"",
        "\"statusCode\"",
        "\"http_status\"",
        "\"httpstatus\"",
        "\"error_code\"",
        "\"errorcode\"",
    ];
    for key in keys {
        let mut search_from = 0;
        while let Some(rel) = text[search_from..].find(key) {
            let mut pos = search_from + rel + key.len();
            pos = skip_sep(bytes, pos, b"");
            if bytes.get(pos) == Some(&b':') {
                pos = skip_sep(bytes, pos + 1, b"");
                if let Some(code) = parse_http_error_code(bytes, pos) {
                    return Some(code);
                }
            }
            search_from += rel + key.len();
        }
    }
    None
}

fn match_status_reason_phrase(lower: &str) -> Option<u16> {
    let bytes = lower.as_bytes();
    const PHRASES: &[&str] = &[
        "bad request",
        "unauthorized",
        "payment required",
        "forbidden",
        "not found",
        "request timeout",
        "payload too large",
        "request entity too large",
        "unprocessable",
        "too many requests",
        "internal server error",
        "bad gateway",
        "service unavailable",
        "gateway timeout",
        "gateway time-out",
        "overloaded",
    ];
    for i in 0..bytes.len() {
        if !has_word_boundary_before(bytes, i) {
            continue;
        }
        let Some(code) = parse_http_error_code(bytes, i) else {
            continue;
        };
        if !(ROTATE_ON_HTTP_STATUS.contains(&code) || REQUEST_REJECTED_HTTP_STATUS.contains(&code)) {
            continue;
        }
        let after_num = i + 3;
        let next = skip_sep(bytes, after_num, b"");
        if next > after_num
            && PHRASES
                .iter()
                .any(|p| bytes[next..].starts_with(p.as_bytes()))
        {
            return Some(code);
        }
    }
    None
}

/// Extracts an HTTP error status code (`400..=599`) from diagnostic text when clearly marked as an
/// HTTP/API status code.
#[must_use]
pub fn extract_http_status_from_text(text: &str) -> Option<u16> {
    let lower = text.to_ascii_lowercase();
    match_http_prefix_status(&lower)
        .or_else(|| match_paren_code_status(&lower))
        .or_else(|| match_json_field_status(text))
        .or_else(|| match_status_reason_phrase(&lower))
}

/// Returns `true` when diagnostic text indicates a transient network or connection failure.
#[must_use]
pub fn is_connection_error_text(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    const ERRNO_CODES: &[&str] = &[
        "econnrefused",
        "econnreset",
        "etimedout",
        "enotfound",
        "eai_again",
        "epipe",
    ];
    for code in ERRNO_CODES {
        let mut from = 0;
        while let Some(rel) = lower[from..].find(code) {
            let start = from + rel;
            let end = start + code.len();
            if has_word_boundary_before(bytes, start) && has_word_boundary_after(bytes, end) {
                return true;
            }
            from = end;
        }
    }
    if ["socket hang up", "network error", "fetch failed"]
        .iter()
        .any(|needle| lower.contains(needle))
    {
        return true;
    }
    let mut from = 0;
    while let Some(rel) = lower[from..].find("connection") {
        let start = from + rel;
        let after = start + "connection".len();
        if has_word_boundary_before(bytes, start) {
            let next = skip_sep(bytes, after, b"");
            if next > after {
                let tail = &lower[next..];
                if ["error", "refused", "reset", "closed", "timed out", "timedout"]
                    .iter()
                    .any(|kw| tail.starts_with(kw))
                {
                    return true;
                }
            }
        }
        from = after;
    }
    false
}

/// Returns the first forbidden token present in `tokens`, if any.
#[must_use]
pub fn has_forbidden_token(tokens: &[String]) -> Option<&str> {
    for token in tokens {
        if COMMON_FORBIDDEN_TOKENS.contains(&token.as_str()) {
            return Some(token.as_str());
        }
        if token
            .to_ascii_lowercase()
            .starts_with("--permission-mode=bypass")
        {
            return Some(token.as_str());
        }
    }
    None
}

/// Validates an optional reasoning effort token against `allowed` levels (`None` and `"default"`
/// are always accepted).
#[must_use]
pub fn validate_effort(effort: Option<&str>, allowed: &[&str]) -> bool {
    match effort {
        None | Some("default") => true,
        Some(value) => allowed.contains(&value),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn http_status_classification_separates_rotatable_from_request_rejected() {
        for status in [401, 402, 403, 408, 429, 500, 502, 503, 504, 529, 599] {
            let cls = classify_http_status(status).expect("rotatable status");
            assert!(cls.rotate, "status {status} should rotate");
            assert_eq!(cls.signal, "api_error");
        }
        for status in [400, 404, 413, 422] {
            let cls = classify_http_status(status).expect("request rejected status");
            assert!(!cls.rotate, "status {status} must not rotate");
            assert_eq!(cls.signal, "request_rejected");
        }
        for status in [200, 302, 418, 499, 600] {
            assert!(classify_http_status(status).is_none(), "unexpected {status}");
        }
    }

    #[test]
    fn extract_http_status_covers_all_diagnostic_formats() {
        assert_eq!(extract_http_status_from_text("API Error: 429 quota"), Some(429));
        assert_eq!(extract_http_status_from_text("HTTP/1.1 503 Service Unavailable"), Some(503));
        assert_eq!(extract_http_status_from_text("RESOURCE_EXHAUSTED (code 429)"), Some(429));
        assert_eq!(extract_http_status_from_text(r#"{"status_code": 401}"#), Some(401));
        assert_eq!(extract_http_status_from_text("400 Bad Request: invalid prompt"), Some(400));
        assert_eq!(extract_http_status_from_text("502 Bad Gateway"), Some(502));
        assert_eq!(extract_http_status_from_text("exited 127"), None);
        assert_eq!(extract_http_status_from_text("port 5000 bound"), None);
        // Non-ASCII multi-byte UTF-8 diagnostics must never panic on byte-index scanning.
        assert_eq!(extract_http_status_from_text("한국어 오류 메시지 — 백엔드 응답 없음"), None);
        assert_eq!(
            extract_http_status_from_text("백엔드 호출 실패: API Error: 503 과부하"),
            Some(503)
        );
        assert_eq!(
            extract_http_status_from_text("할당량 초과: RESOURCE_EXHAUSTED (code 429) — 재시도"),
            Some(429)
        );
    }

    #[test]
    fn connection_error_detection_matches_transient_network_errors() {
        for text in [
            "Error: connect ECONNREFUSED 127.0.0.1:443",
            "getaddrinfo ENOTFOUND api.example.com",
            "ETIMEDOUT while dialing backend",
            "socket hang up",
            "Connection reset by peer",
            "fetch failed",
        ] {
            assert!(is_connection_error_text(text), "missed: {text}");
        }
        assert!(!is_connection_error_text("build failed with syntax error"));
        assert!(!is_connection_error_text("permission check failed for command"));
    }

    #[test]
    fn forbidden_tokens_and_effort_validation() {
        let bad = vec!["--model".into(), "--dangerously-skip-permissions".into()];
        assert_eq!(has_forbidden_token(&bad), Some("--dangerously-skip-permissions"));
        let bypass = vec!["--permission-mode=bypassPermissions".into()];
        assert_eq!(has_forbidden_token(&bypass), Some("--permission-mode=bypassPermissions"));
        let ok = vec!["-p".into(), "probe".into()];
        assert_eq!(has_forbidden_token(&ok), None);

        assert!(validate_effort(None, &["low", "high"]));
        assert!(validate_effort(Some("default"), &["low", "high"]));
        assert!(validate_effort(Some("high"), &["low", "high"]));
        assert!(!validate_effort(Some("minimal"), &["low", "high"]));
    }
}
