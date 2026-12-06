//! Python `str` text helpers the originals rely on: `splitlines()`, `strip()`, code-point slicing, `re` wrappers.
use agent_runtime_support::serde_json::Value;
use fancy_regex::Regex;

/// `str.isspace()` for one code point (Python's whitespace set, wider than Rust's for the 0x1c..0x1f separators).
pub fn py_isspace(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n'
            | '\x0b'
            | '\x0c'
            | '\r'
            | '\x1c'
            | '\x1d'
            | '\x1e'
            | '\x1f'
            | ' '
            | '\u{85}'
            | '\u{a0}'
            | '\u{1680}'
            | '\u{2000}'
            ..='\u{200a}' | '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' | '\u{3000}'
    )
}

pub fn py_strip(s: &str) -> &str {
    s.trim_matches(py_isspace)
}

fn is_line_break(c: char) -> bool {
    matches!(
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
    )
}

/// `str.splitlines()` (no keepends).
pub fn py_splitlines(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut it = s.char_indices().peekable();
    while let Some((i, c)) = it.next() {
        if is_line_break(c) {
            out.push(&s[start..i]);
            let mut end = i + c.len_utf8();
            if c == '\r' {
                if let Some(&(j, '\n')) = it.peek() {
                    it.next();
                    end = j + 1;
                }
            }
            start = end;
        }
    }
    if start < s.len() {
        out.push(&s[start..]);
    }
    out
}

/// `s[:n]` by code points.
pub fn take_chars(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// `str.lower()` approximation good for the ASCII/Hangul text these tools see (Rust's Unicode lowercase).
pub fn py_lower(s: &str) -> String {
    s.to_lowercase()
}

pub fn re(pattern: &str) -> Regex {
    Regex::new(pattern).unwrap_or_else(|e| panic!("bad regex {pattern}: {e}"))
}

/// `re.search(p, s) is not None`.
pub fn search(rx: &Regex, s: &str) -> bool {
    rx.is_match(s).unwrap_or(false)
}

/// Compile `pattern` for `re.match` (anchored at the start only).
pub fn re_match(pattern: &str) -> Regex {
    re(&format!(r"\A(?:{pattern})"))
}

/// `re.findall` for a pattern without groups (whole matches) or with exactly one group (that group).
pub fn findall(rx: &Regex, s: &str) -> Vec<String> {
    let mut out = Vec::new();
    for c in rx.captures_iter(s).flatten() {
        if c.len() > 1 {
            out.push(c.get(1).map(|m| m.as_str().to_string()).unwrap_or_default());
        } else {
            out.push(c.get(0).map(|m| m.as_str().to_string()).unwrap_or_default());
        }
    }
    out
}

/// Python `repr(str)` (the quote choice and escapes of CPython).
pub fn py_repr_str(s: &str) -> String {
    let quote = if s.contains('\'') && !s.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut out = String::new();
    out.push(quote);
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == quote => {
                out.push('\\');
                out.push(c);
            }
            c if (c as u32) < 0x20 || c as u32 == 0x7f => {
                out.push_str(&format!("\\x{:02x}", c as u32))
            }
            c if !is_printable(c) => {
                let v = c as u32;
                if v <= 0xff {
                    out.push_str(&format!("\\x{v:02x}"));
                } else if v <= 0xffff {
                    out.push_str(&format!("\\u{v:04x}"));
                } else {
                    out.push_str(&format!("\\U{v:08x}"));
                }
            }
            c => out.push(c),
        }
    }
    out.push(quote);
    out
}

fn is_printable(c: char) -> bool {
    let v = c as u32;
    if (0x80..0xa0).contains(&v) || v == 0xad {
        return false;
    }
    if (0x2028..=0x2029).contains(&v) || (0xd800..0xe000).contains(&v) || v == 0xfeff {
        return false;
    }
    if c.is_whitespace() && c != ' ' {
        return false;
    }
    true
}

/// Python `repr(list_of_str)`.
pub fn py_repr_list(items: &[String]) -> String {
    format!(
        "[{}]",
        items
            .iter()
            .map(|s| py_repr_str(s))
            .collect::<Vec<_>>()
            .join(", ")
    )
}

/// Python `repr(value)` of a JSON value (message text only; a float's exponent spelling is Rust's).
pub fn repr_value(v: &Value) -> String {
    match v {
        Value::Null => "None".into(),
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        Value::Number(n) if n.is_f64() => {
            agent_runtime_support::repr_text::repr_float(n.as_f64().unwrap_or(0.0))
        }
        Value::Number(n) => n.to_string(),
        Value::String(s) => py_repr_str(s),
        Value::Array(a) => format!(
            "[{}]",
            a.iter().map(repr_value).collect::<Vec<_>>().join(", ")
        ),
        Value::Object(m) => format!(
            "{{{}}}",
            m.iter()
                .map(|(k, x)| format!("{}: {}", py_repr_str(k), repr_value(x)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

/// `value.repr()` spelling of [`repr_value`] (failure messages read it off the value).
pub trait ReprExt {
    fn repr(&self) -> String;
}

impl ReprExt for Value {
    fn repr(&self) -> String {
        repr_value(self)
    }
}

/// `str(value)` of a JSON value.
pub fn str_value(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => repr_value(other),
    }
}

/// Python truthiness of a JSON value.
pub fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(m) => !m.is_empty(),
    }
}

/// `os.path.normpath` for relative POSIX paths.
pub fn normpath(p: &str) -> String {
    let abs = p.starts_with('/');
    let mut parts: Vec<&str> = Vec::new();
    for seg in p.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                if parts.last().is_some_and(|l| *l != "..") {
                    parts.pop();
                } else if !abs {
                    parts.push("..");
                }
            }
            s => parts.push(s),
        }
    }
    let body = parts.join("/");
    if abs {
        format!("/{body}")
    } else if body.is_empty() {
        ".".into()
    } else {
        body
    }
}
