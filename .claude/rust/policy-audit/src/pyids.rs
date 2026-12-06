//! Executable assertion-id extraction per evidence file kind (`.rs`, `.ts`, `.sh`, `.yaml`/`.yml`, `.md`, `.json`).
//!
//! A `.py` evidence file has no extraction: no tracked `.py` remains and py_boundary_guard admits no new one, so the
//! registry reports one as `EVIDENCE_ASSERTION_KIND_UNSUPPORTED`, the reason of every kind without an extraction.

use agent_runtime_support::serde_json::{self, Value};
use fancy_regex::Regex;
use std::collections::BTreeSet;
use std::path::Path;
use std::sync::OnceLock;

pub type Ids = BTreeSet<String>;

/// `str.splitlines()` (the separators Python's `str` recognises).
pub fn py_splitlines(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut chars = text.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        let is_sep = matches!(
            c,
            '\n' | '\r'
                | '\x0b'
                | '\x0c'
                | '\x1c'
                | '\x1d'
                | '\x1e'
                | '\u{85}'
                | '\u{2028}'
                | '\u{2029}'
        );
        if is_sep {
            out.push(&text[start..i]);
            let mut end = i + c.len_utf8();
            if c == '\r' {
                if let Some(&(_, '\n')) = chars.peek() {
                    chars.next();
                    end += 1;
                }
            }
            start = end;
        }
    }
    if start < text.len() {
        out.push(&text[start..]);
    }
    out
}

/// `str.strip()` with no argument (Python whitespace).
pub fn py_strip(s: &str) -> &str {
    s.trim_matches(is_py_space)
}

/// Python's whitespace: the Unicode White_Space characters plus the four information separators U+001C..U+001F.
pub fn is_py_space(c: char) -> bool {
    c.is_whitespace() || ('\x1c'..='\x1f').contains(&c)
}

/// `open(path, encoding="utf-8").read()` on bytes: strict UTF-8, then universal newlines (`\r\n` and `\r` become `\n`).
/// The error is Rust's `Utf8Error` text.
pub fn decode_file_text(bytes: &[u8]) -> Result<String, std::str::Utf8Error> {
    let text = std::str::from_utf8(bytes)?;
    if !text.contains('\r') {
        return Ok(text.to_string());
    }
    Ok(text.replace("\r\n", "\n").replace('\r', "\n"))
}

/// `open(path, encoding="utf-8").read()`; `None` = OSError/UnicodeError.
fn read_text(path: &Path) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    read_text_bytes(&bytes)
}

pub fn read_text_bytes(bytes: &[u8]) -> Option<String> {
    decode_file_text(bytes).ok()
}

fn re(pattern: &str) -> Regex {
    Regex::new(pattern).expect("static regex")
}

fn findall_group1(re: &Regex, text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut pos = 0;
    while pos <= text.len() {
        match re.captures_from_pos(text, pos) {
            Ok(Some(c)) => {
                let m = c.get(0).unwrap();
                out.push(c.get(1).map(|g| g.as_str().to_string()).unwrap_or_default());
                pos = if m.end() == m.start() {
                    next_char(text, m.end())
                } else {
                    m.end()
                };
            }
            _ => break,
        }
    }
    out
}

fn next_char(text: &str, pos: usize) -> usize {
    match text[pos..].chars().next() {
        Some(c) => pos + c.len_utf8(),
        None => text.len() + 1,
    }
}

fn strip_block_comments(text: &str) -> String {
    // re.sub(r"/\*.*?\*/", "", text, flags=re.DOTALL)
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find("/*") {
        match rest[i + 2..].find("*/") {
            Some(j) => {
                out.push_str(&rest[..i]);
                rest = &rest[i + 2 + j + 2..];
            }
            None => break,
        }
    }
    out.push_str(rest);
    out
}

pub fn shell_ids_text(text: &str) -> Ids {
    static FUNC: OnceLock<Regex> = OnceLock::new();
    static VAR: OnceLock<Regex> = OnceLock::new();
    static LONGOPT: OnceLock<Regex> = OnceLock::new();
    let func =
        FUNC.get_or_init(|| re(r"(?m)^[ \t]*([A-Za-z_][A-Za-z0-9_]*)[ \t]*\([ \t]*\)[ \t]*\{"));
    let var = VAR.get_or_init(|| re(r"(?m)(?:^|[;() \t])([A-Za-z_][A-Za-z0-9_]*)="));
    let longopt = LONGOPT.get_or_init(|| re(r"--([a-z][a-z0-9-]*)\)"));
    let mut lines = Vec::new();
    for line in py_splitlines(text) {
        let mut out = String::new();
        let mut quote: Option<char> = None;
        let mut escaped = false;
        for ch in line.chars() {
            if escaped {
                out.push(ch);
                escaped = false;
                continue;
            }
            if ch == '\\' && quote != Some('\'') {
                out.push(ch);
                escaped = true;
                continue;
            }
            if ch == '\'' || ch == '"' {
                if quote.is_none() {
                    quote = Some(ch);
                } else if quote == Some(ch) {
                    quote = None;
                }
                out.push(ch);
                continue;
            }
            if ch == '#' && quote.is_none() {
                break;
            }
            out.push(ch);
        }
        lines.push(out);
    }
    let executable = lines.join("\n");
    let mut ids = Ids::new();
    ids.extend(findall_group1(func, &executable));
    ids.extend(findall_group1(var, &executable));
    ids.extend(findall_group1(longopt, &executable));
    ids
}

pub fn yaml_ids_text(text: &str) -> Ids {
    static KEY: OnceLock<Regex> = OnceLock::new();
    let key = KEY.get_or_init(|| re(r"^[ \t]*([A-Za-z_][A-Za-z0-9_.\-]*)[ \t]*:[ \t]*(.*)$"));
    let mut ids = Ids::new();
    let mut block_indent: Option<usize> = None;
    for raw in py_splitlines(text) {
        let stripped = raw.trim_start_matches(' ');
        let indent = raw.chars().count() - stripped.chars().count();
        if let Some(bi) = block_indent {
            if stripped.is_empty() || indent > bi {
                continue;
            }
            block_indent = None;
        }
        if stripped.is_empty() || stripped.starts_with('#') {
            continue;
        }
        let line = match raw.find(" #") {
            Some(i) => &raw[..i],
            None => raw,
        };
        if let Ok(Some(c)) = key.captures(line) {
            ids.insert(c.get(1).unwrap().as_str().to_string());
            let value = py_strip(c.get(2).map(|m| m.as_str()).unwrap_or(""));
            if value.starts_with('|') || value.starts_with('>') {
                block_indent = Some(indent);
            }
        }
    }
    ids
}

pub fn markdown_ids_text(text: &str) -> Ids {
    let mut ids = Ids::new();
    for line in py_splitlines(text) {
        let stripped = py_strip(line);
        if stripped.starts_with('#') {
            let heading = py_strip(stripped.trim_start_matches('#'));
            if !heading.is_empty() {
                ids.insert(heading.to_string());
            }
        }
    }
    ids
}

pub fn typescript_ids_text(text: &str) -> Ids {
    static DECL: OnceLock<Regex> = OnceLock::new();
    let decl = DECL.get_or_init(|| {
        re(r"(?m)^(?:export[ \t]+)?(?:default[ \t]+)?(?:async[ \t]+)?(?:function\*?|class|const|let|type|interface)[ \t]+([A-Za-z_$][A-Za-z0-9_$]*)")
    });
    findall_group1(decl, &strip_block_comments(text))
        .into_iter()
        .collect()
}

pub fn rust_ids_text(text: &str) -> Ids {
    static DECL: OnceLock<Regex> = OnceLock::new();
    let decl = DECL.get_or_init(|| {
        re(r"(?m)^(?:pub(?:\([a-z]+\))?[ \t]+)?(?:const|static|fn|struct|enum|trait)[ \t]+([A-Za-z_][A-Za-z0-9_]*)")
    });
    findall_group1(decl, &strip_rust_block_comments(text))
        .into_iter()
        .collect()
}

/// Rust block comments removed with a minimal Rust lexer: `/*` inside a string/char literal or a `//` line comment does
/// not open a comment (the original's `re.sub(r"/\*.*?\*/", ...)` did, so a glob string like `"cells/*/x"` swallowed
/// every declaration up to the next `*/`; Rust evidence files became real ports only after the Python originals were
/// retired). Block comments nest, as in Rust. An unterminated block comment keeps the rest of the text (as before).
pub fn strip_rust_block_comments(text: &str) -> String {
    let b = text.as_bytes();
    let n = b.len();
    let mut out: Vec<u8> = Vec::with_capacity(n);
    let mut i = 0;
    while i < n {
        let c = b[i];
        if c == b'/' && i + 1 < n && b[i + 1] == b'/' {
            let end = b[i..].iter().position(|&x| x == b'\n').map_or(n, |p| i + p);
            out.extend_from_slice(&b[i..end]);
            i = end;
        } else if c == b'/' && i + 1 < n && b[i + 1] == b'*' {
            let mut depth = 1;
            let mut j = i + 2;
            while j < n && depth > 0 {
                if b[j] == b'/' && j + 1 < n && b[j + 1] == b'*' {
                    depth += 1;
                    j += 2;
                } else if b[j] == b'*' && j + 1 < n && b[j + 1] == b'/' {
                    depth -= 1;
                    j += 2;
                } else {
                    j += 1;
                }
            }
            if depth > 0 {
                out.extend_from_slice(&b[i..]);
                i = n;
            } else {
                i = j;
            }
        } else if c == b'r'
            && (i == 0 || !(b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'_'))
            && raw_string_open(b, i + 1).is_some()
        {
            let (hashes, body) = raw_string_open(b, i + 1).unwrap_or((0, i + 1));
            let close: Vec<u8> = std::iter::once(b'"')
                .chain(std::iter::repeat_n(b'#', hashes))
                .collect();
            let end = b[body..]
                .windows(close.len())
                .position(|w| w == close.as_slice())
                .map_or(n, |p| body + p + close.len());
            out.extend_from_slice(&b[i..end]);
            i = end;
        } else if c == b'"' {
            let mut j = i + 1;
            while j < n && b[j] != b'"' {
                j += if b[j] == b'\\' { 2 } else { 1 };
            }
            let end = (j + 1).min(n);
            out.extend_from_slice(&b[i..end]);
            i = end;
        } else if c == b'\'' {
            // char literal ('x', '\n', '\'', '\u{..}') vs lifetime ('a): copy a literal whole, a lifetime tick alone.
            let end = if i + 2 < n && b[i + 1] == b'\\' {
                b[i + 2..]
                    .iter()
                    .position(|&x| x == b'\'')
                    .map(|p| i + 2 + p + 1)
            } else {
                let ch_len = text[i + 1..].chars().next().map_or(0, |ch| ch.len_utf8());
                if ch_len > 0 && i + 1 + ch_len < n && b[i + 1 + ch_len] == b'\'' {
                    Some(i + 2 + ch_len)
                } else {
                    None
                }
            };
            let end = end.unwrap_or(i + 1);
            out.extend_from_slice(&b[i..end]);
            i = end;
        } else {
            out.push(c);
            i += 1;
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| text.to_string())
}

/// After an `r` at `start-1`: `#*"` opens a raw string -> (hash count, index of the first body byte).
fn raw_string_open(b: &[u8], start: usize) -> Option<(usize, usize)> {
    let mut j = start;
    while j < b.len() && b[j] == b'#' {
        j += 1;
    }
    if j < b.len() && b[j] == b'"' {
        Some((j - start, j + 1))
    } else {
        None
    }
}

/// `_json_assertion_ids`: the top-level keys of a JSON object file (`safe_load_json_object` failures -> None).
pub fn json_ids_bytes(bytes: &[u8]) -> Option<Ids> {
    let text = std::str::from_utf8(bytes).ok()?;
    match serde_json::from_str::<Value>(text) {
        Ok(Value::Object(d)) => Some(d.keys().cloned().collect()),
        _ => None,
    }
}

/// `Path.suffix.lower()`
pub fn suffix_lower(path: &Path) -> String {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    match name.rfind('.') {
        Some(i) if i > 0 && i < name.len() - 1 => name[i..].to_lowercase(),
        _ => String::new(),
    }
}

/// The file kinds with an assertion-id extraction.
const KINDS: [&str; 7] = [".rs", ".ts", ".sh", ".yaml", ".yml", ".md", ".json"];

/// `extract_assertion_ids(path)` over the bytes the caller read (the kind comes from `path`'s suffix).
pub fn extract_from_bytes(path: &Path, bytes: Option<&[u8]>) -> Option<Ids> {
    let kind = suffix_lower(path);
    if !KINDS.contains(&kind.as_str()) {
        return None;
    }
    let bytes = bytes?;
    if kind == ".json" {
        return json_ids_bytes(bytes);
    }
    let text = read_text_bytes(bytes)?;
    match kind.as_str() {
        ".rs" => Some(rust_ids_text(&text)),
        ".ts" => Some(typescript_ids_text(&text)),
        ".sh" => Some(shell_ids_text(&text)),
        ".yaml" | ".yml" => Some(yaml_ids_text(&text)),
        ".md" => Some(markdown_ids_text(&text)),
        _ => None,
    }
}

pub fn extract_assertion_ids(path: &Path) -> Option<Ids> {
    let kind = suffix_lower(path);
    if !KINDS.contains(&kind.as_str()) {
        return None;
    }
    if kind == ".json" {
        let bytes = std::fs::read(path).ok()?;
        return json_ids_bytes(&bytes);
    }
    let text = read_text(path)?;
    extract_from_bytes(path, Some(text.as_bytes()))
}

#[cfg(test)]
mod t {
    use super::*;
    #[test]
    fn rust_shapes() {
        // `/*` inside strings, raw strings and line comments opens no comment; real block comments (nested) hide decls.
        let src = "fn a() { let g = \"cells/*/x\"; }\n// see docs/*/y\nconst B: &str = r#\"q/*\"#;\nlet c = '\"'; fn x<'l>() {}\n/* outer /* inner */\nfn hidden() {}\n*/\npub fn d() {}\nstatic E: u8 = b'/';\npub(crate) fn f() {}\n    fn indented() {}\n";
        let ids = rust_ids_text(src);
        let want: Ids = ["a", "B", "d", "E", "f"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(ids, want);
        // an unterminated block comment keeps the rest
        assert!(rust_ids_text("/* open\nfn g() {}\n").contains("g"));
    }
    #[test]
    fn python_has_no_extraction() {
        assert_eq!(
            extract_from_bytes(Path::new("a.py"), Some(b"def f(): pass\n")),
            None
        );
    }
}
