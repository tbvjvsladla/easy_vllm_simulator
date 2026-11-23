//! Small Python-spelled `str` helpers over Rust `&str` (the texts here are strictly decoded UTF-8): whitespace strip,
//! `splitlines`, `repr`, truthiness and `pathlib.PurePosixPath` string normalization. Std only — the values are
//! `serde_json::Value` (`agent_runtime_support::serde_json`). The `repr`/`display` spellings exist because the gate's
//! reason messages carry Python-quoted values and the frozen goldens compare those bytes (L3 text, kept on purpose).

use agent_runtime_support::serde_json::{Map, Value};

pub fn is_space(c: char) -> bool {
    // Python `str.isspace()`: Unicode White_Space plus the information separators U+001C..U+001F.
    c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c)
}

/// `s.strip()` (no argument).
pub fn strip(s: &str) -> &str {
    s.trim_matches(is_space)
}

pub fn lstrip(s: &str) -> &str {
    s.trim_start_matches(is_space)
}

/// `s.splitlines()`.
pub fn splitlines(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let bytes: Vec<(usize, char)> = s.char_indices().collect();
    let mut start = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        let (pos, c) = bytes[i];
        let is_break = matches!(
            c,
            '\n' | '\r' | '\x0b' | '\x0c' | '\x1c' | '\x1d' | '\x1e' | '\u{85}' | '\u{2028}' | '\u{2029}'
        );
        if is_break {
            out.push(&s[start..pos]);
            let mut next = pos + c.len_utf8();
            if c == '\r' && i + 1 < bytes.len() && bytes[i + 1].1 == '\n' {
                next += 1;
                i += 1;
            }
            start = next;
        }
        i += 1;
    }
    if start < s.len() {
        out.push(&s[start..]);
    }
    out
}

/// `repr(s)` of a `str`.
pub fn repr(s: &str) -> String {
    let quote = if s.contains('\'') && !s.contains('"') { '"' } else { '\'' };
    let mut out = String::with_capacity(s.len() + 2);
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
            c if (c as u32) < 0x20 || c as u32 == 0x7f => out.push_str(&format!("\\x{:02x}", c as u32)),
            c if (c as u32) < 0x7f => out.push(c),
            c => {
                let printable = !(c.is_control() || c.is_whitespace() || c.escape_debug().to_string().starts_with("\\u{"));
                if printable {
                    out.push(c);
                } else if (c as u32) <= 0xff {
                    out.push_str(&format!("\\x{:02x}", c as u32));
                } else if (c as u32) <= 0xffff {
                    out.push_str(&format!("\\u{:04x}", c as u32));
                } else {
                    out.push_str(&format!("\\U{:08x}", c as u32));
                }
            }
        }
    }
    out.push(quote);
    out
}

/// `repr(list_of_str)`.
pub fn repr_list<S: AsRef<str>>(items: &[S]) -> String {
    let parts: Vec<String> = items.iter().map(|s| repr(s.as_ref())).collect();
    format!("[{}]", parts.join(", "))
}

/// `repr(float)` for a finite value (shortest round trip; the exponent spelling is Rust's).
pub fn float_repr(x: f64) -> String {
    format!("{x:?}")
}

fn number_repr(n: &agent_runtime_support::serde_json::Number) -> String {
    if n.is_f64() {
        float_repr(n.as_f64().unwrap_or(0.0))
    } else {
        n.to_string()
    }
}

/// `repr(value)` of a JSON value.
pub fn repr_value(v: &Value) -> String {
    match v {
        Value::Null => "None".into(),
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        Value::Number(n) => number_repr(n),
        Value::String(s) => repr(s),
        Value::Array(items) => format!("[{}]", items.iter().map(repr_value).collect::<Vec<_>>().join(", ")),
        Value::Object(m) => format!("{{{}}}", m.iter().map(|(k, x)| format!("{}: {}", repr(k), repr_value(x))).collect::<Vec<_>>().join(", ")),
    }
}

/// `repr(value)` of an optional JSON value (`None` when absent).
pub fn repr_opt(v: Option<&Value>) -> String {
    v.map(repr_value).unwrap_or_else(|| "None".to_string())
}

/// `str(value)`.
pub fn display(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => repr_value(other),
    }
}

/// Method spellings the gate reads off a JSON value.
pub trait ValueExt {
    fn repr(&self) -> String;
    /// Python truthiness of the JSON value.
    fn is_truthy(&self) -> bool;
}

impl ValueExt for Value {
    fn repr(&self) -> String {
        repr_value(self)
    }
    fn is_truthy(&self) -> bool {
        match self {
            Value::Null => false,
            Value::Bool(b) => *b,
            Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
            Value::String(s) => !s.is_empty(),
            Value::Array(a) => !a.is_empty(),
            Value::Object(m) => !m.is_empty(),
        }
    }
}

/// `Map::insert` with a `&str` key (the gate builds its objects key by key).
pub trait MapExt {
    fn set(&mut self, key: &str, value: Value);
}

impl MapExt for Map<String, Value> {
    fn set(&mut self, key: &str, value: Value) {
        self.insert(key.to_string(), value);
    }
}

/// Python `==` between two JSON values (numbers compare by value, `True == 1`).
pub fn py_eq(a: &Value, b: &Value) -> bool {
    fn num(v: &Value) -> Option<f64> {
        match v {
            Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
            Value::Number(n) => n.as_f64(),
            _ => None,
        }
    }
    match (a, b) {
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(p, q)| py_eq(p, q)),
        (Value::Object(x), Value::Object(y)) => x.len() == y.len() && x.iter().all(|(k, p)| y.get(k).is_some_and(|q| py_eq(p, q))),
        _ => match (num(a), num(b)) {
            (Some(p), Some(q)) => p == q,
            _ => a == b,
        },
    }
}

/// `str(PurePosixPath(s))`.
pub fn pure_path_str(s: &str) -> String {
    if s.is_empty() {
        return ".".to_string();
    }
    let leading = if s.starts_with("//") && !s.starts_with("///") {
        "//"
    } else if s.starts_with('/') {
        "/"
    } else {
        ""
    };
    let parts: Vec<&str> = s.split('/').filter(|p| !p.is_empty() && *p != ".").collect();
    let body = parts.join("/");
    if leading.is_empty() && body.is_empty() {
        return ".".to_string();
    }
    format!("{leading}{body}")
}
