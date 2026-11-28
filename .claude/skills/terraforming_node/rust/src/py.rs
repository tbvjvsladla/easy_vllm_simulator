//! Small Python `str` behaviours the ported programs rely on (code-point semantics over Rust `String`s).

pub use agent_runtime_support::text::{is_space, is_word};

/// `str.splitlines()` (keepends=False).
pub fn splitlines(text: &str) -> Vec<String> {
    let mut out = vec![];
    let mut cur = String::new();
    let mut it = text.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '\n' | '\x0b' | '\x0c' | '\x1c' | '\x1d' | '\x1e' | '\u{85}' | '\u{2028}'
            | '\u{2029}' => {
                out.push(std::mem::take(&mut cur));
            }
            '\r' => {
                if it.peek() == Some(&'\n') {
                    it.next();
                }
                out.push(std::mem::take(&mut cur));
            }
            _ => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// `str.strip()`.
pub fn strip(text: &str) -> &str {
    text.trim_matches(is_space)
}

/// `str.split()` with no argument.
pub fn split_ws(text: &str) -> Vec<&str> {
    text.split(is_space).filter(|s| !s.is_empty()).collect()
}

/// The first `n` code points (`text[:n]` for n >= 0).
pub fn head(text: &str, n: usize) -> String {
    text.chars().take(n).collect()
}

/// `bytes.decode("utf-8", errors="replace")`.
pub fn decode_replace(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// Python slice bounds `[:k]` over a length (negative k counts from the end).
pub fn slice_end(len: usize, k: i64) -> usize {
    if k >= 0 {
        (k as usize).min(len)
    } else {
        len.saturating_sub(k.unsigned_abs() as usize)
    }
}
