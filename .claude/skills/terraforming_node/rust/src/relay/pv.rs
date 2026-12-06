//! Value access and ordered mutations for relay documents.

use agent_runtime_support::serde_json::Map;
pub use agent_runtime_support::serde_json::Value as V;

use crate::agent_control::pyhelp;
pub use pyhelp::{
    dumps_ascii as dumps_a, dumps_pretty, dumps_sorted_ascii as dumps_sorted_a,
    dumps_sorted_pretty, dumps_sorted_tight_unicode as dumps_sorted_tight_u,
    dumps_unicode as dumps_u, int as i, py_eq as eq, repr as py_repr, repr_str as repr_s, s,
    sha256_hex, str_of as py_str, truthy,
};

pub static NONE: V = V::Null;

pub fn g<'a>(v: &'a V, key: &str) -> &'a V {
    v.get(key).unwrap_or(&NONE)
}

pub fn has(v: &V, key: &str) -> bool {
    v.get(key).is_some()
}

pub fn is_dict(v: &V) -> bool {
    v.is_object()
}

pub fn is_list(v: &V) -> bool {
    v.is_array()
}

pub fn is_none(v: &V) -> bool {
    v.is_null()
}

pub fn is_str(v: &V) -> bool {
    v.is_string()
}

pub fn is_int(v: &V) -> bool {
    pyhelp::is_plain_int(Some(v))
}

pub fn int(v: &V) -> Option<i64> {
    v.as_i64()
}

/// Relay's duration arithmetic accepts signed-range integers and floats.
pub fn num(v: &V) -> Option<f64> {
    if v.is_f64() {
        v.as_f64()
    } else {
        v.as_i64().map(|n| n as f64)
    }
}

pub fn st(v: &V) -> Option<String> {
    v.as_str().map(str::to_owned)
}

pub fn is_true(v: &V) -> bool {
    v.as_bool() == Some(true)
}

pub fn is_false(v: &V) -> bool {
    v.as_bool() == Some(false)
}

pub fn b(x: bool) -> V {
    V::Bool(x)
}

pub fn opt_s(t: Option<&str>) -> V {
    t.map_or(V::Null, s)
}

pub fn opt_i(n: Option<i64>) -> V {
    n.map_or(V::Null, i)
}

pub fn list(items: Vec<V>) -> V {
    V::Array(items)
}

pub fn strs(items: &[String]) -> V {
    V::Array(items.iter().cloned().map(V::String).collect())
}

pub use pyhelp::{dict as obj, set};

pub fn empty() -> V {
    V::Object(Map::new())
}

pub fn items(v: &V) -> &[V] {
    v.as_array().map_or(&[], Vec::as_slice)
}

pub fn entries(v: &V) -> impl Iterator<Item = (&String, &V)> {
    v.as_object().into_iter().flatten()
}

pub fn keys(v: &V) -> Vec<String> {
    entries(v).map(|(key, _)| key.clone()).collect()
}

pub fn pop(v: &mut V, key: &str) -> V {
    v.as_object_mut()
        .and_then(|object| object.shift_remove(key))
        .unwrap_or(V::Null)
}

pub fn setdefault<'a>(v: &'a mut V, key: &str, default: V) -> &'a mut V {
    v.as_object_mut()
        .expect("setdefault on a non-object")
        .entry(key)
        .or_insert(default)
}

pub fn get_mut<'a>(v: &'a mut V, key: &str) -> Option<&'a mut V> {
    v.get_mut(key)
}

pub fn update(v: &mut V, other: &V) {
    if let Some(object) = v.as_object_mut() {
        object.extend(entries(other).map(|(key, value)| (key.clone(), value.clone())));
    }
}

pub fn append(v: &mut V, x: V) {
    if let Some(items) = v.as_array_mut() {
        items.push(x);
    }
}

pub fn ne(a: &V, b: &V) -> bool {
    !eq(a, b)
}

pub fn contains(seq: &V, x: &V) -> bool {
    items(seq).iter().any(|y| eq(y, x))
}

pub fn contains_str(seq: &V, x: &str) -> bool {
    items(seq).iter().any(|y| is(y, x))
}

pub fn is(v: &V, t: &str) -> bool {
    v.as_str() == Some(t)
}

pub fn is_any(v: &V, ts: &[&str]) -> bool {
    v.as_str().is_some_and(|text| ts.contains(&text))
}

pub fn fmt_opt(t: &Option<String>) -> String {
    t.clone().unwrap_or_else(|| "None".into())
}

pub fn sorted_keys(v: &V) -> V {
    let mut sorted = v.clone();
    sorted.sort_all_objects();
    sorted
}

pub use pyhelp::load_wire as loads;

/// JSON file errors include the exception class for the relay diagnostic.
pub fn load_file(path: &std::path::Path) -> Result<V, (String, String)> {
    let text = load_text(path)?;
    loads(&text).map_err(|e| ("json.decoder.JSONDecodeError".into(), e.to_string()))
}

pub(super) fn load_text(path: &std::path::Path) -> Result<String, (String, String)> {
    let bytes = std::fs::read(path).map_err(|e| {
        (
            "OSError".into(),
            crate::pathfmt::os_error(&e, &path.display().to_string()),
        )
    })?;
    String::from_utf8(bytes).map_err(|e| ("UnicodeDecodeError".into(), e.to_string()))
}

/// Random UUID v4 as unhyphenated hex.
pub fn uuid4_hex() -> String {
    use std::io::Read;
    let mut r = [0u8; 16];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut r))
        .expect("read /dev/urandom for relay UUID");
    r[6] = (r[6] & 0x0f) | 0x40;
    r[8] = (r[8] & 0x3f) | 0x80;
    r.iter().map(|b| format!("{b:02x}")).collect()
}
