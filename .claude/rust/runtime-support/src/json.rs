//! Native JSON layer on `serde_json::Value` (feature `preserve_order`, so object keys keep insertion order).
//!
//! What is here, and why each piece exists (`contract/types.md` 4절):
//!
//! - [`from_str_unique`] / [`from_slice_unique`]: a reader that refuses a repeated key inside one object. `serde_json`'s own
//!   `Value` reader lets the later value win. Use the unique readers at boundaries that reject duplicate keys.
//!   Keys in separate objects are independent.
//! - [`pretty`] / [`pretty_indent`] / [`tight`] / [`python_default`]: the three output shapes that other crates and shell
//!   scripts read as text (indent-2 with `"k": v` on one line; no whitespace at all; Python's default `", "` and `": "`).
//!   Non-ASCII text is written as UTF-8, never as `\uXXXX` (no consumer was found that depends on `ensure_ascii`).
//!
//! Things deliberately not here:
//!
//! - A non-finite-number check before writing: `Value` cannot hold NaN or an infinity (`Number::from_f64` refuses), so writing
//!   a `Value` cannot emit one. The check belongs to code that builds a `Value` from an `f64`, and `Number::from_f64` is that check.
//! - Big integers: an integer outside `i64`/`u64` is read by `serde_json` as an `f64` (feature `arbitrary_precision` is off on
//!   purpose). That is an accepted change of behaviour, not an error; a caller that must refuse it scans its input itself.
//!
//! Key order: with `preserve_order`, `Map::remove` is `swap_remove` (the last entry takes the removed one's place). A caller that
//! must keep the order of the remaining keys uses `Map::shift_remove`.

use serde::de::{self, DeserializeSeed, MapAccess, SeqAccess, Visitor};
use serde_json::ser::{CompactFormatter, Formatter, PrettyFormatter};
use serde_json::{Map, Number, Value};
use std::cell::RefCell;
use std::fmt;
use std::io;

pub mod call;
pub mod wire;

/// Why a text could not be read as one JSON value.
#[derive(Debug)]
pub enum JsonError {
    /// Not JSON (RFC 8259 strict: `NaN`, `Infinity`, trailing text, a number out of `f64` range all land here).
    Syntax(serde_json::Error),
    /// An object holds the same key twice; the first repeated key found, in reading order.
    DuplicateKey(String),
}

impl fmt::Display for JsonError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            JsonError::Syntax(err) => write!(f, "{err}"),
            JsonError::DuplicateKey(key) => write!(f, "duplicate key {key:?} in a JSON object"),
        }
    }
}

impl std::error::Error for JsonError {}

/// Reads one JSON value from `text`; a repeated key within one object is [`JsonError::DuplicateKey`].
pub fn from_str_unique(text: &str) -> Result<Value, JsonError> {
    read_unique(serde_json::Deserializer::from_str(text))
}

/// [`from_str_unique`] for bytes (UTF-8 is checked by the parser).
pub fn from_slice_unique(bytes: &[u8]) -> Result<Value, JsonError> {
    read_unique(serde_json::Deserializer::from_slice(bytes))
}

fn read_unique<'de, R: serde_json::de::Read<'de>>(
    mut reader: serde_json::Deserializer<R>,
) -> Result<Value, JsonError> {
    let duplicate = RefCell::new(None);
    let outcome = Unique {
        duplicate: &duplicate,
    }
    .deserialize(&mut reader)
    .and_then(|value| {
        reader.end()?;
        Ok(value)
    });
    match (outcome, duplicate.into_inner()) {
        (_, Some(key)) => Err(JsonError::DuplicateKey(key)),
        (Err(err), None) => Err(JsonError::Syntax(err)),
        (Ok(value), None) => Ok(value),
    }
}

/// Builds a `Value` and records the first repeated key (the visitor then stops the read with an error).
struct Unique<'a> {
    duplicate: &'a RefCell<Option<String>>,
}

impl<'de> DeserializeSeed<'de> for Unique<'_> {
    type Value = Value;

    fn deserialize<D: de::Deserializer<'de>>(self, deserializer: D) -> Result<Value, D::Error> {
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Unique<'_> {
    type Value = Value;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("any valid JSON value")
    }

    fn visit_bool<E>(self, flag: bool) -> Result<Value, E> {
        Ok(Value::Bool(flag))
    }

    fn visit_i64<E>(self, number: i64) -> Result<Value, E> {
        Ok(Value::Number(number.into()))
    }

    fn visit_u64<E>(self, number: u64) -> Result<Value, E> {
        Ok(Value::Number(number.into()))
    }

    fn visit_f64<E: de::Error>(self, number: f64) -> Result<Value, E> {
        // The parser never hands over a non-finite number; the check keeps that true for any other `Deserializer`.
        Number::from_f64(number)
            .map(Value::Number)
            .ok_or_else(|| E::custom("a non-finite number is not JSON"))
    }

    fn visit_str<E>(self, text: &str) -> Result<Value, E> {
        Ok(Value::String(text.to_owned()))
    }

    fn visit_string<E>(self, text: String) -> Result<Value, E> {
        Ok(Value::String(text))
    }

    fn visit_unit<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_none<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Value, A::Error> {
        let mut items = Vec::with_capacity(seq.size_hint().unwrap_or(0).min(4096));
        while let Some(item) = seq.next_element_seed(Unique {
            duplicate: self.duplicate,
        })? {
            items.push(item);
        }
        Ok(Value::Array(items))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut access: A) -> Result<Value, A::Error> {
        let mut object = Map::new();
        while let Some(key) = access.next_key::<String>()? {
            if object.contains_key(&key) {
                *self.duplicate.borrow_mut() = Some(key.clone());
                return Err(de::Error::custom(format!("duplicate key {key:?}")));
            }
            let value = access.next_value_seed(Unique {
                duplicate: self.duplicate,
            })?;
            object.insert(key, value);
        }
        Ok(Value::Object(object))
    }
}

/// `", "` between items and `": "` after a key: Python's default `json.dumps` separators.
#[derive(Clone, Copy, Debug, Default)]
pub struct PythonDefaultFormatter;

impl Formatter for PythonDefaultFormatter {
    fn begin_array_value<W: ?Sized + io::Write>(
        &mut self,
        writer: &mut W,
        first: bool,
    ) -> io::Result<()> {
        if first {
            Ok(())
        } else {
            writer.write_all(b", ")
        }
    }

    fn begin_object_key<W: ?Sized + io::Write>(
        &mut self,
        writer: &mut W,
        first: bool,
    ) -> io::Result<()> {
        if first {
            Ok(())
        } else {
            writer.write_all(b", ")
        }
    }

    fn begin_object_value<W: ?Sized + io::Write>(&mut self, writer: &mut W) -> io::Result<()> {
        writer.write_all(b": ")
    }
}

/// Writes `value` with `formatter`. A `Value` always serializes (string keys, finite numbers, no I/O failure into memory).
fn write_with<F: Formatter>(value: &Value, formatter: F) -> String {
    let mut buffer = Vec::new();
    let mut serializer = serde_json::Serializer::with_formatter(&mut buffer, formatter);
    serde::Serialize::serialize(value, &mut serializer)
        .expect("a serde_json::Value always serializes into memory");
    String::from_utf8(buffer).expect("serde_json writes UTF-8")
}

/// Indent 2, one `"key": value` per line (`json.dumps(indent=2)` layout; no trailing newline).
pub fn pretty(value: &Value) -> String {
    pretty_indent(value, 2)
}

/// [`pretty`] with `indent` spaces per level.
pub fn pretty_indent(value: &Value, indent: usize) -> String {
    let unit = " ".repeat(indent);
    write_with(value, PrettyFormatter::with_indent(unit.as_bytes()))
}

/// No whitespace at all (`json.dumps(separators=(",", ":"))`, minus `ensure_ascii`).
pub fn tight(value: &Value) -> String {
    write_with(value, CompactFormatter)
}

/// Python's default separators (`json.dumps(value)`, minus `ensure_ascii`): `{"a": 1, "b": [1, 2]}`.
pub fn python_default(value: &Value) -> String {
    write_with(value, PythonDefaultFormatter)
}
