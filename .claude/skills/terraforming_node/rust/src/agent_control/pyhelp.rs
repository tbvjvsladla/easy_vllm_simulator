//! Native values and the existing agent-control JSON and diagnostic dialects.

use crate::bb::{Exact, JsonRef};
use agent_runtime_support::json::wire;
use agent_runtime_support::repr_text::exact::float_repr;
use agent_runtime_support::serde_json::{Number, Value};
use std::borrow::Cow;
use std::cmp::Ordering;
use std::fmt::{self, Write};

#[derive(Debug)]
pub enum WireReadError {
    Syntax(wire::Error),
    Value(crate::bb::record::ProjectionError),
}

impl fmt::Display for WireReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Syntax(error) => error.fmt(f),
            Self::Value(error) => error.fmt(f),
        }
    }
}

/// Read ordinary wire JSON directly. For spellings whose native parse would
/// change the value or its diagnostics, retain the exact ingress conversion.
pub fn load_wire(text: &str) -> Result<Value, WireReadError> {
    if let Some(value) = crate::bb::native_json(text) {
        return Ok(value);
    }
    let decoded = wire::from_str(text).map_err(WireReadError::Syntax)?;
    Exact::decode(decoded.root())
        .as_ref()
        .project()
        .map_err(WireReadError::Value)
}

/// A framed native event remains part of the result value. Preserve its
/// original decimal rounding while enforcing the existing unique-key rule.
pub(crate) fn load_wire_event(text: &str) -> Option<Value> {
    if crate::bb::native_json_numbers(text) {
        if let Ok(value) = agent_runtime_support::json::from_str_unique(text) {
            return Some(value);
        }
    }
    let decoded = wire::from_str_unique(text).ok()?;
    Exact::decode(decoded.root()).as_ref().project().ok()
}

pub(crate) fn file_text(text: &str) -> Cow<'_, str> {
    if text.contains('\r') {
        Cow::Owned(text.replace("\r\n", "\n").replace('\r', "\n"))
    } else {
        Cow::Borrowed(text)
    }
}

pub use crate::bb::repr as repr_str;

pub fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(flag) => *flag,
        Value::Number(n) => n.as_f64().is_some_and(|n| n != 0.0),
        Value::String(text) => !text.is_empty(),
        Value::Array(items) => !items.is_empty(),
        Value::Object(items) => !items.is_empty(),
    }
}

fn integer(n: &Number) -> Option<i128> {
    n.as_i64()
        .map(i128::from)
        .or_else(|| n.as_u64().map(i128::from))
}

fn integer_float_cmp(integer: i128, float: f64) -> Ordering {
    // All native integers fit in i128 with room to spare. Saturating at the
    // i128 limits for an outlying float still gives the correct comparison.
    integer.cmp(&(float as i128)).then_with(|| {
        0.0_f64
            .partial_cmp(&float.fract())
            .expect("finite JSON number")
    })
}

fn number_cmp(a: &Number, b: &Number) -> Ordering {
    match (integer(a), integer(b)) {
        (Some(a), Some(b)) => a.cmp(&b),
        (Some(a), None) => integer_float_cmp(a, b.as_f64().unwrap()),
        (None, Some(b)) => integer_float_cmp(b, a.as_f64().unwrap()).reverse(),
        (None, None) => a.as_f64().partial_cmp(&b.as_f64()).unwrap(),
    }
}

/// Numeric schema bounds only accept JSON numbers.
pub fn number_lt(a: &Value, b: &Value) -> bool {
    match (a.as_number(), b.as_number()) {
        (Some(a), Some(b)) => number_cmp(a, b).is_lt(),
        _ => false,
    }
}

/// Value equality for legacy membership and echo comparisons, including bool/int equality.
pub fn py_eq(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| py_eq(a, b))
        }
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len()
                && a.iter()
                    .all(|(key, a)| b.get(key).is_some_and(|b| py_eq(a, b)))
        }
        (Value::Number(a), Value::Number(b)) => number_cmp(a, b).is_eq(),
        (Value::Number(n), Value::Bool(b)) | (Value::Bool(b), Value::Number(n)) => {
            number_cmp(n, &Number::from(u8::from(*b))).is_eq()
        }
        _ => a == b,
    }
}

pub fn py_in(value: &Value, items: &[Value]) -> bool {
    items.iter().any(|item| py_eq(value, item))
}

#[derive(Clone, Copy)]
enum Layout {
    Tight,
    Spaced,
    Pretty,
}

fn write_number(out: &mut String, number: &Number) {
    if number.is_f64() {
        out.push_str(&float_repr(number.as_f64().expect("finite JSON float")));
    } else {
        write!(out, "{number}").unwrap();
    }
}

fn quote_json(out: &mut String, text: crate::bb::TextRef<'_>, ascii: bool) {
    out.push('"');
    for point in text.code_points() {
        let c = char::from_u32(point).unwrap_or('\u{fffd}');
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\x08' => out.push_str("\\b"),
            '\x0c' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c < '\x20' || (ascii && c >= '\x7f') => {
                for unit in c.encode_utf16(&mut [0; 2]) {
                    write!(out, "\\u{unit:04x}").unwrap();
                }
            }
            _ => out.push(c),
        }
    }
    out.push('"');
}

fn write_json(
    out: &mut String,
    value: JsonRef<'_>,
    layout: Layout,
    sorted: bool,
    ascii: bool,
    depth: usize,
) {
    let separator = |out: &mut String, i: usize| {
        if i > 0 {
            out.push(',');
        }
        match layout {
            Layout::Pretty => {
                out.push('\n');
                out.extend(std::iter::repeat_n(' ', (depth + 1) * 2));
            }
            Layout::Spaced if i > 0 => out.push(' '),
            _ => {}
        }
    };
    let close = |out: &mut String, has_items: bool, end: char| {
        if has_items && matches!(layout, Layout::Pretty) {
            out.push('\n');
            out.extend(std::iter::repeat_n(' ', depth * 2));
        }
        out.push(end);
    };
    if value.is_array() {
        out.push('[');
        let mut has_items = false;
        for (i, item) in value.elements().enumerate() {
            has_items = true;
            separator(out, i);
            write_json(out, item, layout, sorted, ascii, depth + 1);
        }
        close(out, has_items, ']');
    } else if value.is_object() {
        out.push('{');
        let mut has_items = false;
        let write_entry = |(i, (key, item))| {
            has_items = true;
            separator(out, i);
            quote_json(out, key, ascii);
            out.push(':');
            if !matches!(layout, Layout::Tight) {
                out.push(' ');
            }
            write_json(out, item, layout, sorted, ascii, depth + 1);
        };
        if sorted {
            let mut entries: Vec<_> = value.entries().collect();
            entries.sort_unstable_by(|(a, _), (b, _)| a.code_points().cmp(b.code_points()));
            entries.into_iter().enumerate().for_each(write_entry);
        } else {
            value.entries().enumerate().for_each(write_entry);
        }
        close(out, has_items, '}');
    } else if let Some(text) = value.string() {
        quote_json(out, text, ascii);
    } else if let Some(number) = value.number() {
        match number {
            crate::bb::ScalarNumber::Float(n) if n.is_nan() => out.push_str("NaN"),
            crate::bb::ScalarNumber::Float(n) if n == f64::INFINITY => out.push_str("Infinity"),
            crate::bb::ScalarNumber::Float(n) if n == f64::NEG_INFINITY => {
                out.push_str("-Infinity")
            }
            _ => out.push_str(&number.repr()),
        }
    } else if let Some(flag) = value.boolean() {
        out.push_str(if flag { "true" } else { "false" });
    } else {
        out.push_str("null");
    }
}

fn dump_record(value: JsonRef<'_>, layout: Layout, sorted: bool, ascii: bool) -> String {
    let mut output = String::new();
    write_json(&mut output, value, layout, sorted, ascii, 0);
    output
}

fn dumps(value: &Value, layout: Layout, sorted: bool, ascii: bool) -> String {
    dump_record(JsonRef::Native(value), layout, sorted, ascii)
}

pub(crate) fn record_pretty(record: JsonRef<'_>, sorted: bool) -> String {
    dump_record(record, Layout::Pretty, sorted, false)
}

pub(crate) fn record_spaced(record: JsonRef<'_>, sorted: bool) -> String {
    dump_record(record, Layout::Spaced, sorted, false)
}

pub(crate) fn record_canonical(record: JsonRef<'_>) -> String {
    dump_record(record, Layout::Tight, true, false)
}

pub fn dumps_pretty(v: &Value) -> String {
    dumps(v, Layout::Pretty, false, false)
}

pub fn dumps_sorted_pretty(v: &Value) -> String {
    dumps(v, Layout::Pretty, true, false)
}

pub fn dumps_sorted_unicode(v: &Value) -> String {
    dumps(v, Layout::Spaced, true, false)
}

pub fn dumps_unicode(v: &Value) -> String {
    dumps(v, Layout::Spaced, false, false)
}

pub fn dumps_ascii(v: &Value) -> String {
    dumps(v, Layout::Spaced, false, true)
}

pub fn dumps_sorted_ascii(v: &Value) -> String {
    dumps(v, Layout::Spaced, true, true)
}

pub fn dumps_ascii_tight(v: &Value) -> String {
    dumps(v, Layout::Tight, false, true)
}

pub(crate) fn dumps_tight_unicode(v: &Value) -> String {
    dumps(v, Layout::Tight, false, false)
}

/// Existing provider digest preimage, with exact decimal spelling and UTF-8.
pub fn dumps_sorted_tight_unicode(v: &Value) -> String {
    dumps(v, Layout::Tight, true, false)
}

/// `hashlib.sha256(text.encode("utf-8")).hexdigest()`.
pub fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::Digest;
    let d = sha2::Sha256::digest(bytes);
    d.iter().map(|b| format!("{b:02x}")).collect()
}

/// `shlex.quote(s)`.
pub fn shlex_quote(s: &str) -> String {
    if s.is_empty() {
        return "''".into();
    }
    let safe = s
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "_@%+=:,./-".contains(c));
    if safe {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\"'\"'"))
    }
}

/// `shlex.split(s)` (POSIX mode, no comments) — enough for the self-test's re-reading of emitted commands.
pub fn shlex_split(s: &str) -> Vec<String> {
    let mut out = vec![];
    let mut cur = String::new();
    let mut have = false;
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '\'' => {
                have = true;
                for d in it.by_ref() {
                    if d == '\'' {
                        break;
                    }
                    cur.push(d);
                }
            }
            '"' => {
                have = true;
                while let Some(d) = it.next() {
                    match d {
                        '"' => break,
                        '\\' => match it.peek() {
                            Some(&e) if "\\\"$`\n".contains(e) => {
                                cur.push(e);
                                it.next();
                            }
                            _ => cur.push('\\'),
                        },
                        _ => cur.push(d),
                    }
                }
            }
            '\\' => {
                have = true;
                if let Some(e) = it.next() {
                    cur.push(e);
                }
            }
            c if c.is_whitespace() => {
                if have {
                    out.push(std::mem::take(&mut cur));
                    have = false;
                }
            }
            c => {
                have = true;
                cur.push(c);
            }
        }
    }
    if have {
        out.push(cur);
    }
    out
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// `base64.b64encode(data).decode("ascii")`.
pub fn b64encode(data: &[u8]) -> String {
    let mut o = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        o.push(B64[(n >> 18) as usize & 63] as char);
        o.push(B64[(n >> 12) as usize & 63] as char);
        o.push(if chunk.len() > 1 {
            B64[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        o.push(if chunk.len() > 2 {
            B64[n as usize & 63] as char
        } else {
            '='
        });
    }
    o
}

/// `base64.b64decode(text, validate=True)` (strict: alphabet only, correct padding at the end); `None` = binascii.Error.
pub fn b64decode_strict(text: &str) -> Option<Vec<u8>> {
    let pts = text.as_bytes();
    if !pts.len().is_multiple_of(4) {
        return None;
    }
    let val = |p: u8| -> Option<u32> { B64.iter().position(|&b| b == p).map(|x| x as u32) };
    let mut out = vec![];
    for (ci, chunk) in pts.chunks(4).enumerate() {
        let last = ci + 1 == pts.len() / 4;
        let pad = chunk.iter().rev().take_while(|&&p| p == b'=').count();
        if pad > 2 || (pad > 0 && !last) {
            return None;
        }
        let mut n = 0u32;
        for (i, &p) in chunk.iter().enumerate() {
            let v = if i >= 4 - pad { 0 } else { val(p)? };
            n = (n << 6) | v;
        }
        out.push((n >> 16) as u8);
        if pad < 2 {
            out.push((n >> 8) as u8);
        }
        if pad < 1 {
            out.push(n as u8);
        }
    }
    Some(out)
}

pub fn s(t: &str) -> Value {
    Value::from(t)
}

pub fn int(n: i64) -> Value {
    Value::from(n)
}

pub fn dict(pairs: Vec<(&str, Value)>) -> Value {
    Value::Object(pairs.into_iter().map(|(k, v)| (k.into(), v)).collect())
}

pub fn get<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    v.get(key)
}

pub fn has(v: &Value, key: &str) -> bool {
    get(v, key).is_some()
}

pub fn get_text(v: &Value, key: &str) -> Option<String> {
    get(v, key)?.as_str().map(str::to_owned)
}

pub fn set(v: &mut Value, key: &str, value: Value) {
    if let Some(object) = v.as_object_mut() {
        object.insert(key.into(), value);
    }
}

pub fn without(v: &Value, key: &str) -> Value {
    let mut out = v.clone();
    if let Some(object) = out.as_object_mut() {
        object.shift_remove(key);
    }
    out
}

pub fn as_int(v: Option<&Value>) -> Option<i64> {
    v?.as_i64()
}

pub fn is_plain_int(v: Option<&Value>) -> bool {
    v.is_some_and(|v| v.is_i64() || v.is_u64())
}

pub fn str_of(v: &Value) -> String {
    v.as_str().map_or_else(|| repr(v), str::to_owned)
}

pub fn type_name(v: &Value) -> &'static str {
    match v {
        Value::Null => "NoneType",
        Value::Bool(_) => "bool",
        Value::Number(n) if n.is_f64() => "float",
        Value::Number(_) => "int",
        Value::String(_) => "str",
        Value::Array(_) => "list",
        Value::Object(_) => "dict",
    }
}

pub fn repr(v: &Value) -> String {
    match v {
        Value::Null => "None".into(),
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        Value::Number(n) => {
            let mut out = String::new();
            write_number(&mut out, n);
            out
        }
        Value::String(s) => repr_str(s),
        Value::Array(items) => {
            let items: Vec<_> = items.iter().map(repr).collect();
            format!("[{}]", items.join(", "))
        }
        Value::Object(items) => {
            let entries: Vec<_> = items
                .iter()
                .map(|(k, v)| format!("{}: {}", repr_str(k), repr(v)))
                .collect();
            format!("{{{}}}", entries.join(", "))
        }
    }
}

/// The `[-n:]` / `[:n]` code-point slices of a text.
pub fn tail_chars(t: &str, n: usize) -> String {
    let c: Vec<char> = t.chars().collect();
    c[c.len().saturating_sub(n)..].iter().collect()
}
pub fn head_chars(t: &str, n: usize) -> String {
    t.chars().take(n).collect()
}
