//! The typed value DTO: the collision-free tag arrays of the declared profile (`r33_codec.py`). Scalar types, bytes, dates, tuples, dict
//! order and set membership stay observable; an alias is its value; a value that contains itself is outside the profile.

use agent_runtime_support::json::wire::Record;
use agent_runtime_support::repr_text::exact::float_repr;
use crate::tagged::{Argument, ArgumentMap, SpecialKind};
use recipe_runtime::operation_record::{string, Layout};
use crate::protocol_record::text;

pub(crate) fn tag(name: &str, data: Argument) -> Argument {
    Argument::List(vec![Argument::str(name), data])
}

pub(crate) fn encode_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub(crate) fn decode_hex(hex: &str) -> Option<Vec<u8>> {
    if !hex.len().is_multiple_of(2) || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    (0..hex.len())
        .step_by(2)
        .map(|offset| u8::from_str_radix(&hex[offset..offset + 2], 16).ok())
        .collect()
}

/// Project an open JSON document at a tagged DTO or exception boundary.
pub fn json_value(value: &Record) -> Argument {
    Argument::from(value.clone())
}

/// The refusal of a value outside the profile (a program's refusal, never a business value).
pub fn refusal(message: &str) -> String {
    message.to_string()
}

pub(crate) fn wire_tag(name: &str, value: Record) -> Record {
    Record::Array(vec![string(name), value])
}

/// Tag an open JSON value directly, preserving number kinds and member order.
pub fn encode_json(value: &Record) -> Record {
    match value {
        Record::Null => Record::Array(vec![string("none")]),
        Record::Bool(flag) => wire_tag("bool", Record::Bool(*flag)),
        Record::Integer(number) => wire_tag("int", string(number)),
        Record::Float(number) => wire_tag("float", string(&float_repr(*number))),
        Record::String(value) => wire_tag("str", Record::String(value.clone())),
        Record::Array(items) => wire_tag("list", Record::Array(items.iter().map(encode_json).collect())),
        Record::Object(fields) => wire_tag("dict", Record::Array(fields.iter().map(|(key, value)| {
            let key = wire_tag("str", Record::String(key.clone()));
            Record::Array(vec![key, encode_json(value)])
        }).collect())),
    }
}

pub fn encode(value: &Argument) -> Result<Argument, String> {
    encode_record(value).map(Argument::from)
}

fn wire_members(items: &[Argument]) -> Result<Record, String> {
    items.iter().map(encode_record).collect::<Result<Vec<_>, _>>().map(Record::Array)
}

/// `encode(value)`.
pub(crate) fn encode_record(value: &Argument) -> Result<Record, String> {
    Ok(match value.peel() {
        Argument::None => Record::Array(vec![string("none")]),
        Argument::Bool(flag) => wire_tag("bool", Record::Bool(*flag)),
        Argument::Int(number) => wire_tag("int", string(&number.to_string())),
        Argument::Float(number) => wire_tag("float", string(&float_repr(*number))),
        Argument::Str(text) => wire_tag("str", Record::String(crate::protocol_record::text(text))),
        Argument::Bytes(bytes) => wire_tag("bytes", string(&encode_hex(bytes))),
        Argument::List(items) => wire_tag("list", wire_members(items)?),
        Argument::Tuple(items) => wire_tag("tuple", wire_members(items)?),
        Argument::Dict(map) => {
            let mut pairs = Vec::new();
            for (other, key, item) in map.keyed_entries() {
                let key = match other {
                    None => wire_tag("str", Record::String(text(key))),
                    Some(other) => match &other.value {
                        Some(typed) => encode_record(typed)?,
                        None => {
                            return Err(refusal(
                                "a dict key without its typed value is outside the DTO profile",
                            ))
                        }
                    },
                };
                pairs.push(Record::Array(vec![key, encode_record(item)?]));
            }
            wire_tag("dict", Record::Array(pairs))
        }
        Argument::Special(opaque) => match &opaque.typed {
            SpecialKind::Date(iso) => wire_tag("date", string(iso)),
            SpecialKind::DateTime(iso) => wire_tag("datetime", string(iso)),
            SpecialKind::Set(items) => {
                let mut encoded = Vec::new();
                for item in items {
                    let one = encode_record(item)?;
                    let key = crate::protocol_record::ascii(&one, Layout::Tight)
                        .map_err(|error| refusal(&error.message.to_utf8().unwrap_or_default()))?;
                    encoded.push((key, one));
                }
                encoded.sort_by(|a, b| a.0.cmp(&b.0));
                wire_tag(
                    "set",
                    Record::Array(encoded.into_iter().map(|(_, one)| one).collect()),
                )
            }
            // The reader's marker of a value that contains itself (`&a [*a]`): an alias is its value, a self-containing value is outside the
            // R33 profile, so it gets the very refusal a cyclic `SpecialKind::Plain` repr gets (the marker's repr is `[...]`, `{...}` or `set(...)`).
            SpecialKind::Cycle(_) => return Err(refusal("cyclic value outside R33 DTO profile")),
            SpecialKind::Plain => {
                return Err(refusal(
                    if opaque.repr == "[...]" || opaque.repr == "{...}" || opaque.repr == "set(...)"
                    {
                        "cyclic value outside R33 DTO profile"
                    } else {
                        "undeclared DTO type"
                    },
                ))
            }
        },
        Argument::Shared(_) => unreachable!("peel removes the shared carrier"),
    })
}

/// `encode(&value)` for a value the caller OWNS and no longer needs (a call's fresh return value): the same tags and the same refusals, but a fresh
/// `str`, `list` or `tuple` is **moved** into its tag instead of copied, recursively. Every other value (dict, shared carrier, opaque value, set,
/// bytes, number, bool, `None`, date) goes through the borrowed [`encode`] unchanged, so its type, order, text, float repr, alias-as-value and
/// refusal wording are exactly the borrowed encoder's. An `Err` is the first refusal in member order, as in [`encode`]; the value is consumed
/// either way. Nothing is cached and no value is inspected beyond its type.
pub fn encode_owned(value: Argument) -> Result<Argument, String> {
    match value {
        Argument::Str(text) => Ok(tag("str", Argument::Str(text))),
        Argument::List(items) => Ok(tag("list", members_owned(items)?)),
        Argument::Tuple(items) => Ok(tag("tuple", members_owned(items)?)),
        other => encode(&other),
    }
}

fn members_owned(items: Vec<Argument>) -> Result<Argument, String> {
    items
        .into_iter()
        .map(encode_owned)
        .collect::<Result<Vec<_>, _>>()
        .map(Argument::List)
}

/// A dict as the original's globals hold it: `{name: value}` in the given order, each value a DTO.
pub fn dict_of(entries: Vec<(&str, Argument)>) -> Argument {
    let mut map = ArgumentMap::new();
    for (name, value) in entries {
        map.set(name, value);
    }
    Argument::Dict(map)
}
