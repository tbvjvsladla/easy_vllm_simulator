//! The typed value DTO read back into values (`r34_codec.py` `decode`): the same collision-free tag arrays [`crate::dto::encode`] writes. A call's
//! arguments arrive this way, so `bytes`, tuples, typed dict keys and the scalar distinctions (`True` is not `1`, `1.0` is not `1`) survive.
//!
//! A `set` arrives in its INPUT form `["set", members_sorted, order]`: the canonical members (sorted by their compact ASCII JSON, as every output
//! writes them) plus the order a `for x in the_set` loop yields them, which is an input fact of the caller's live set (the iteration order of a
//! Python `set` depends on hashes this program does not compute). `order` is a permutation of the member indexes or the string `"sorted"`.

use agent_runtime_support::json::wire::Text;
use recipe_runtime::error::{Error as OperationError, ErrorKind};

use crate::dto::decode_hex;
use crate::tagged::key_for;
use crate::tagged::{Argument, ArgumentMap, Key, SpecialKind, SpecialValue};
use agent_runtime_support::json::call::{Signature, Source};
use agent_runtime_support::json::wire::Record;
use num_bigint::BigInt;
use std::borrow::Cow;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Distinguishes the NaN objects of one process (a NaN key equals only itself).
static NAN_OBJECTS: AtomicUsize = AtomicUsize::new(0);

fn bad(message: &str) -> String {
    format!("not a valid DTO: {message}")
}

fn float_of(text: &str) -> Result<f64, String> {
    match text {
        "inf" => Ok(f64::INFINITY),
        "-inf" => Ok(f64::NEG_INFINITY),
        "nan" => Ok(f64::NAN),
        _ if !text.is_empty()
            && text
                .chars()
                .all(|c| matches!(c, '0'..='9' | '+' | '-' | '.' | 'e')) =>
        {
            text.parse::<f64>()
                .map_err(|_| bad("a float is its Python repr"))
        }
        _ => Err(bad("a float is its Python repr")),
    }
}

fn members(data: &Record) -> Result<&[Record], String> {
    match data {
        Record::Array(items) => Ok(items),
        _ => Err(bad("a list or tuple holds an array of DTOs")),
    }
}

fn pair_of(entry: &Record) -> Result<(&Record, &Record), String> {
    match entry {
        Record::Array(pair) if pair.len() == 2 => Ok((&pair[0], &pair[1])),
        _ => Err(bad("a dict entry is a [key, value] pair")),
    }
}

/// The identity of a set member under Python's `==` and `hash` (`1`, `1.0` and `True` are one member).
fn member_identity(member: &Argument) -> Result<String, String> {
    let held = key_for(member, NAN_OBJECTS.fetch_add(1, Ordering::Relaxed))?;
    Ok(match held {
        Key::Str(text) => format!("str:{}", text.repr()),
        Key::Other(other) => other.identity,
    })
}

/// The input form of a set: the canonical members, strictly ascending by compact ASCII JSON, hashable and pairwise unequal; the order, a
/// permutation of their indexes or `"sorted"`; the value holds the members in that order.
fn decode_set(parts: &[Record]) -> Result<Argument, String> {
    let [_, listed, order] = parts else {
        return Err(bad(
            "a set input is [\"set\", members_sorted, order]: its iteration order is an input fact",
        ));
    };
    let canonical = members(listed)?;
    let mut texts: Vec<String> = Vec::with_capacity(canonical.len());
    for member in canonical {
        texts.push(
            crate::protocol_record::ascii(member, recipe_runtime::operation_record::Layout::Tight)
                .map_err(|error| bad(&error.message()))?,
        );
    }
    if texts.windows(2).any(|pair| pair[0] >= pair[1]) {
        return Err(bad(
            "the members of a set are strictly ascending by their compact ASCII JSON",
        ));
    }
    let decoded: Vec<Argument> = canonical
        .iter()
        .map(decode_record)
        .collect::<Result<_, _>>()?;
    let mut identities: Vec<String> = Vec::with_capacity(decoded.len());
    for member in &decoded {
        let identity = member_identity(member)?;
        if identities.contains(&identity) {
            return Err(bad("two members of a set are equal under Python's =="));
        }
        identities.push(identity);
    }
    let sequence: Vec<usize> = match order {
        Record::String(text) if text.as_str() == Some("sorted") => (0..decoded.len()).collect(),
        Record::Array(indexes) => {
            let mut sequence = Vec::with_capacity(indexes.len());
            for index in indexes {
                let Record::Integer(number) = index else {
                    return Err(bad("the order of a set is integers"));
                };
                sequence.push(
                    number
                        .parse::<usize>()
                        .map_err(|_| bad("an index of the order of a set is out of range"))?,
                );
            }
            let mut seen = vec![false; decoded.len()];
            if sequence.len() != decoded.len()
                || sequence
                    .iter()
                    .any(|&index| index >= seen.len() || std::mem::replace(&mut seen[index], true))
            {
                return Err(bad(
                    "the order of a set is a permutation of its member indexes",
                ));
            }
            sequence
        }
        _ => return Err(bad("the order of a set is a permutation or \"sorted\"")),
    };
    let observed: Vec<Argument> = sequence
        .iter()
        .map(|&index| decoded[index].clone())
        .collect();
    let shown: Vec<String> = observed.iter().map(Argument::repr).collect();
    Ok(Argument::Special(SpecialValue {
        type_name: "set",
        repr: if shown.is_empty() {
            "set()".to_string()
        } else {
            format!("{{{}}}", shown.join(", "))
        },
        truthy: !shown.is_empty(),
        typed: SpecialKind::Set(observed),
        identity: None,
    }))
}

/// `decode(dto)`.
pub(crate) fn decode_record(dto: &Record) -> Result<Argument, String> {
    let Record::Array(parts) = dto else {
        return Err(bad("a DTO is a [tag, data] array"));
    };
    let Some(Record::String(tag)) = parts.first() else {
        return Err(bad("a DTO starts with its tag"));
    };
    let tag = tag.as_str().unwrap_or_default();
    if tag == "none" {
        return if parts.len() == 1 {
            Ok(Argument::None)
        } else {
            Err(bad("none has no data"))
        };
    }
    if tag == "set" {
        return decode_set(parts);
    }
    let [_, data] = parts.as_slice() else {
        return Err(bad("a DTO is a [tag, data] array"));
    };
    match (tag, data) {
        ("bool", Record::Bool(flag)) => Ok(Argument::Bool(*flag)),
        ("int", Record::String(text)) => {
            let shown = text.as_str().unwrap_or_default();
            let digits = shown.strip_prefix('-').unwrap_or(&shown);
            if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
                return Err(bad("an int is a decimal string"));
            }
            BigInt::parse_bytes(shown.as_bytes(), 10)
                .map(Argument::Int)
                .ok_or_else(|| bad("an int is a decimal string"))
        }
        ("float", Record::String(text)) => {
            float_of(text.as_str().unwrap_or_default()).map(Argument::Float)
        }
        ("str", Record::String(text)) => Ok(Argument::Str(text.clone())),
        ("bytes", Record::String(hex)) => decode_hex(hex.as_str().unwrap_or_default())
            .map(Argument::Bytes)
            .ok_or_else(|| bad("bytes are an even number of hex digits")),
        ("list", data) => members(data)?
            .iter()
            .map(decode_record)
            .collect::<Result<_, _>>()
            .map(Argument::List),
        ("tuple", data) => members(data)?
            .iter()
            .map(decode_record)
            .collect::<Result<_, _>>()
            .map(Argument::Tuple),
        ("dict", data) => {
            let mut map = ArgumentMap::new();
            for entry in members(data)? {
                let (key, value) = pair_of(entry)?;
                let (key, value) = (decode_record(key)?, decode_record(value)?);
                let key = key_for(&key, NAN_OBJECTS.fetch_add(1, Ordering::Relaxed))?;
                map.insert_key(key, value);
            }
            Ok(Argument::Dict(map))
        }
        _ => Err(bad("unknown tag or data of the wrong type")),
    }
}

/// Reads a tagged value held by the fixture helpers.
pub fn decode(dto: &Argument) -> Result<Argument, String> {
    decode_record(&dto.wire().map_err(|error| error.message().into_owned())?)
}

/// The arguments of a call: `["list", [...]]` of DTOs.
pub fn decode_args(dto: &Argument) -> Result<Vec<Argument>, String> {
    decode_args_record(&dto.wire().map_err(|error| error.message().into_owned())?)
}

pub(crate) fn decode_args_record(dto: &Record) -> Result<Vec<Argument>, String> {
    match decode_record(dto)? {
        Argument::List(items) => Ok(items),
        _ => Err(bad("args_dto is a list DTO")),
    }
}

/// The keyword arguments of a call: `["dict", [...]]` of DTOs.
pub fn decode_kwargs(dto: &Argument) -> Result<ArgumentMap, String> {
    decode_kwargs_record(&dto.wire().map_err(|error| error.message().into_owned())?)
}

pub(crate) fn decode_kwargs_record(dto: &Record) -> Result<ArgumentMap, String> {
    match decode_record(dto)? {
        Argument::Dict(map) => Ok(map),
        _ => Err(bad("kwargs_dto is a dict DTO")),
    }
}

/// Reads positional arguments before keywords. Missing fields stand for empty collections.
pub(crate) fn decode_optional_record_call(
    members: &Record,
) -> Result<(Vec<Argument>, ArgumentMap), String> {
    let args = members
        .get("args_dto")
        .map(decode_args_record)
        .transpose()
        .map_err(|problem| format!("args_dto: {problem}"))?
        .unwrap_or_default();
    let kwargs = members
        .get("kwargs_dto")
        .map(decode_kwargs_record)
        .transpose()
        .map_err(|problem| format!("kwargs_dto: {problem}"))?
        .unwrap_or_default();
    Ok((args, kwargs))
}

/// Bind the names in a tagged call without re-encoding its values. The caller
/// still needs the original DTO objects for identity and after-call records.
pub(crate) fn bind_values<'a>(
    signature: &Signature,
    args: &'a [Argument],
    kwargs: &'a ArgumentMap,
) -> Result<Vec<Cow<'a, Argument>>, OperationError> {
    let keywords: Vec<_> = kwargs.iter().collect();
    let sources = signature
        .sources(args.len(), keywords.iter().map(|(key, _)| key))
        .map_err(|error| {
            OperationError::from_wire(
                ErrorKind::Type,
                Text::from_code_points(error.message_points()),
            )
        })?;
    Ok(signature
        .params
        .iter()
        .zip(sources)
        .map(|(parameter, source)| match source {
            Source::Positional(index) => Cow::Borrowed(&args[index]),
            Source::Keyword(index) => Cow::Borrowed(&keywords[index].1),
            Source::Default => {
                Cow::Owned(Argument::from(parameter.default.expect("bound default")()))
            }
        })
        .collect())
}

pub(crate) fn bind_required<'a, const N: usize>(
    signature: &Signature,
    args: &'a [Argument],
    kwargs: &'a ArgumentMap,
) -> Result<[(&'a Argument, Source); N], OperationError> {
    let keywords: Vec<_> = kwargs.iter().collect();
    let sources: [Source; N] = signature
        .sources(args.len(), keywords.iter().map(|(key, _)| key))
        .map_err(|error| {
            OperationError::from_wire(
                ErrorKind::Type,
                Text::from_code_points(error.message_points()),
            )
        })?
        .try_into()
        .expect("signature and required arguments have the same arity");
    Ok(sources.map(|source| {
        let value = match source {
            Source::Positional(index) => &args[index],
            Source::Keyword(index) => &keywords[index].1,
            Source::Default => unreachable!("required parameters have no default"),
        };
        (value, source)
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dto::encode;
    use crate::tagged::read as loads;

    fn dto(text: &str) -> Argument {
        loads(text).expect("JSON")
    }

    #[test]
    fn every_tag_is_read_back_and_written_the_same() {
        let text = r#"["list", [["none"], ["bool", true], ["int", "-12345678901234567890"], ["float", "1.0"], ["float", "-inf"], ["str", "a\udc80"], ["bytes", "00ff"], ["tuple", [["int", "1"], ["bool", false]]], ["dict", [[["str", "k"], ["int", "1"]], [["int", "1"], ["str", "one"]], [["tuple", [["int", "2"]]], ["none"]]]]]]"#;
        let value = decode(&dto(text)).expect("decodes");
        let again = encode(&value).expect("encodes");
        assert_eq!(
            again.dumps_ascii().unwrap(),
            dto(text).dumps_ascii().unwrap()
        );
        // the scalar distinctions survive: 1, 1.0 and True are three different values
        let one = decode(&dto(r#"["dict", [[["int", "1"], ["str", "a"]], [["float", "1.0"], ["str", "b"]], [["bool", true], ["str", "c"]]]]"#)).unwrap();
        let Argument::Dict(map) = &one else {
            panic!("a dict")
        };
        // Python holds ONE key for 1, 1.0 and True; the first object stays and the last value wins
        assert_eq!(map.len(), 1);
        assert_eq!(
            encode(&one).unwrap().dumps_ascii().unwrap(),
            r#"["dict", [[["int", "1"], ["str", "c"]]]]"#
        );
    }

    #[test]
    fn a_malformed_dto_an_unhashable_key_and_a_set_are_refused() {
        for text in [
            r#"["int", "1.5"]"#,
            r#"["int", 1]"#,
            r#"["float", "nope"]"#,
            r#"["bytes", "abc"]"#,
            r#"["bool", "true"]"#,
            r#"["none", 1]"#,
            r#"["dict", [[["list", []], ["none"]]]]"#,
            r#"["dict", [["str", "k"]]]"#,
            r#"["set", [["int", "1"]]]"#,
            r#"["unknown", 1]"#,
            r#""str""#,
        ] {
            assert!(decode(&dto(text)).is_err(), "{text}");
        }
    }
}
