//! The typed graph wire of the in-process `manifest_contract` bridge: the SAME encoding the original-capture observer writes for a Python
//! value (`{"t":"str","utf8_surrogatepass_hex":..}`, `{"t":"int","sign":..,"hex":..}`, containers with a traversal-order `id`, `{"t":"ref","id":n}`
//! for sharing and cycles, `{"t":"float","repr":..,"nan_id":n}` for NaN objects). The decoder owns arguments for one call.
//!
//! A `ref` to a container that is still open decodes to a cycle marker (how many container
//! levels above the marker the target sits) and it encodes back to the `ref` of that ancestor. A `ref` to a finished container is the same
//! shared object. Nothing here normalises: lone surrogates, integer sizes, NaN identity and container order are carried as they are.

use agent_runtime_support::json::wire::{Array, Kind as JsonKind, Number, Value as JsonValue};
use agent_runtime_support::repr_text::exact::{float_repr, repr_code_points};
use num_bigint::{BigInt, Sign};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// The decode error of a `date`/`datetime` wire value: the YAML reader has no timestamp type, so the bridge cannot rebuild one and answers
/// `unsupported` (see `manifest_contract_bridge::serve`).
pub const TIMESTAMP_UNSUPPORTED: &str =
    "a date or datetime value is not carried by the YAML reader";

pub fn hex_encode(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub fn hex_decode(text: &str) -> Result<Vec<u8>, String> {
    if !text.len().is_multiple_of(2) || !text.is_ascii() {
        return Err("hex text must be ASCII of even length".into());
    }
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).map_err(|e| e.to_string()))
        .collect()
}

/// UTF-8 that also accepts the three-byte forms of lone surrogates (`utf-8` with `surrogatepass`).
pub fn wtf8_decode(bytes: &[u8]) -> Result<Vec<u32>, String> {
    let mut points = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let lead = bytes[at];
        let (need, init) = match lead {
            0x00..=0x7F => (0, u32::from(lead)),
            0xC2..=0xDF => (1, u32::from(lead & 0x1F)),
            0xE0..=0xEF => (2, u32::from(lead & 0x0F)),
            0xF0..=0xF4 => (3, u32::from(lead & 0x07)),
            _ => return Err(format!("invalid UTF-8 lead byte at {at}")),
        };
        let mut point = init;
        for step in 1..=need {
            let byte = *bytes.get(at + step).ok_or("truncated UTF-8 sequence")?;
            if byte & 0xC0 != 0x80 {
                return Err("invalid UTF-8 continuation".into());
            }
            point = (point << 6) | u32::from(byte & 0x3F);
        }
        points.push(point);
        at += need + 1;
    }
    Ok(points)
}

pub fn wtf8_encode(points: &[u32]) -> Vec<u8> {
    let mut out = Vec::new();
    for &point in points {
        match point {
            0..=0x7F => out.push(point as u8),
            0x80..=0x7FF => {
                out.push(0xC0 | (point >> 6) as u8);
                out.push(0x80 | (point & 0x3F) as u8);
            }
            0x800..=0xFFFF => {
                out.push(0xE0 | (point >> 12) as u8);
                out.push(0x80 | ((point >> 6) & 0x3F) as u8);
                out.push(0x80 | (point & 0x3F) as u8);
            }
            _ => {
                out.push(0xF0 | (point >> 18) as u8);
                out.push(0x80 | ((point >> 12) & 0x3F) as u8);
                out.push(0x80 | ((point >> 6) & 0x3F) as u8);
                out.push(0x80 | (point & 0x3F) as u8);
            }
        }
    }
    out
}

fn json_field<'a>(value: JsonValue<'a>, name: &str) -> Result<JsonValue<'a>, String> {
    value
        .as_object()
        .ok_or_else(|| format!("an object with {name:?} was expected"))?
        .get(name)
        .ok_or_else(|| format!("missing field {name:?}"))
}

fn json_text(value: JsonValue<'_>) -> Result<&str, String> {
    match value.kind() {
        JsonKind::String(text) => text
            .as_str()
            .ok_or_else(|| "text with a lone surrogate".into()),
        _ => Err("text expected".into()),
    }
}

fn json_int(value: JsonValue<'_>) -> Result<i64, String> {
    match value.kind() {
        JsonKind::Number(Number::Integer(digits)) => {
            digits.parse().map_err(|_| "integer out of range".into())
        }
        _ => Err("integer expected".into()),
    }
}

fn json_items(value: JsonValue<'_>) -> Result<Array<'_>, String> {
    value.as_array().ok_or_else(|| "list expected".into())
}

pub(crate) fn bytes_repr(bytes: &[u8]) -> String {
    let quote = if bytes.contains(&b'\'') && !bytes.contains(&b'"') {
        '"'
    } else {
        '\''
    };
    let mut out = format!("b{quote}");
    for &byte in bytes {
        match byte {
            b'\\' => out.push_str("\\\\"),
            b'\t' => out.push_str("\\t"),
            b'\n' => out.push_str("\\n"),
            b'\r' => out.push_str("\\r"),
            b if char::from(b) == quote => {
                out.push('\\');
                out.push(quote);
            }
            0x20..=0x7E => out.push(char::from(byte)),
            _ => out.push_str(&format!("\\x{byte:02x}")),
        }
    }
    out.push(quote);
    out
}

fn scan_refs(value: JsonValue<'_>, out: &mut HashSet<i64>) {
    match value.kind() {
        JsonKind::Object(fields) => {
            if fields.get("t").and_then(|tag| json_text(tag).ok()) == Some("ref") {
                if let Some(Ok(id)) = fields.get("id").map(json_int) {
                    out.insert(id);
                }
            }
            for (_, item) in fields.iter() {
                scan_refs(item, out);
            }
        }
        JsonKind::Array(items) => items.iter().for_each(|item| scan_refs(item, out)),
        _ => {}
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Container {
    List,
    Dict,
    Set,
}

impl Container {
    pub fn name(self) -> &'static str {
        match self {
            Self::List => "list",
            Self::Dict => "dict",
            Self::Set => "set",
        }
    }

    fn cycle_repr(self) -> &'static str {
        match self {
            Self::List => "[...]",
            Self::Dict => "{...}",
            Self::Set => "set(...)",
        }
    }
}

#[derive(Clone, Debug)]
pub enum Argument {
    Null,
    Bool(bool),
    Integer(BigInt),
    Float(f64),
    Text(Vec<u32>),
    Bytes(Vec<u8>),
    List(Vec<Self>),
    Tuple(Vec<Self>),
    Dict(Vec<(EntryKey, Self)>),
    Set(Vec<Self>),
    Ref(Arc<Self>),
    Cycle { up: usize, container: Container },
}

#[derive(Clone, Debug)]
pub struct EntryKey {
    identity: KeyIdentity,
    repr: String,
    argument: Option<Arc<Argument>>,
}

impl EntryKey {
    /// Create an entry key for a fixture that may inspect the typed key itself.
    pub fn from_argument(value: Argument, index: usize) -> Result<Self, String> {
        let mut key = value.key(index)?;
        if key.text().is_none() {
            key.argument = Some(Arc::new(value));
        }
        Ok(key)
    }

    pub(crate) fn argument(&self) -> Option<&Argument> {
        self.argument.as_deref()
    }

    pub fn text(&self) -> Option<&[u32]> {
        match &self.identity {
            KeyIdentity::Text(points) => Some(points),
            _ => None,
        }
    }

    pub fn repr(&self) -> &str {
        &self.repr
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum KeyIdentity {
    Text(Vec<u32>),
    Null,
    Integer(BigInt),
    Float(u64),
    SharedNan(usize),
    FreshNan(usize),
    Other(String),
}

impl Argument {
    pub(crate) fn type_name(&self) -> &'static str {
        match self.deref() {
            Self::Null => "NoneType",
            Self::Bool(_) => "bool",
            Self::Integer(_) => "int",
            Self::Float(_) => "float",
            Self::Text(_) => "str",
            Self::Bytes(_) => "bytes",
            Self::List(_) => "list",
            Self::Tuple(_) => "tuple",
            Self::Dict(_) => "dict",
            Self::Set(_) => "set",
            Self::Cycle { container, .. } => container.name(),
            Self::Ref(_) => unreachable!("references dereference to their value"),
        }
    }

    pub(crate) fn is_truthy(&self) -> bool {
        match self.deref() {
            Self::Null => false,
            Self::Bool(flag) => *flag,
            Self::Integer(number) => number.sign() != Sign::NoSign,
            Self::Float(number) => *number != 0.0,
            Self::Text(points) => !points.is_empty(),
            Self::Bytes(bytes) => !bytes.is_empty(),
            Self::List(items) | Self::Tuple(items) | Self::Set(items) => !items.is_empty(),
            Self::Dict(fields) => !fields.is_empty(),
            Self::Cycle { .. } => true,
            Self::Ref(_) => unreachable!("references dereference to their value"),
        }
    }

    pub fn deref(&self) -> &Self {
        match self {
            Self::Ref(value) => value.deref(),
            value => value,
        }
    }

    pub(crate) fn repr(&self) -> String {
        let values = |items: &[Self]| items.iter().map(Self::repr).collect::<Vec<_>>().join(", ");
        match self.deref() {
            Self::Null => "None".into(),
            Self::Bool(flag) => if *flag { "True" } else { "False" }.into(),
            Self::Integer(number) => number.to_string(),
            Self::Float(number) => float_repr(*number),
            Self::Text(points) => repr_code_points(points.iter().copied(), 0),
            Self::Bytes(bytes) => bytes_repr(bytes),
            Self::List(items) => format!("[{}]", values(items)),
            Self::Tuple(items) if items.len() == 1 => format!("({},)", items[0].repr()),
            Self::Tuple(items) => format!("({})", values(items)),
            Self::Dict(entries) => format!(
                "{{{}}}",
                entries
                    .iter()
                    .map(|(key, value)| { format!("{}: {}", key.repr, value.repr()) })
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            Self::Set(items) if items.is_empty() => "set()".into(),
            Self::Set(items) => format!("{{{}}}", values(items)),
            Self::Cycle { container, .. } => container.cycle_repr().into(),
            Self::Ref(_) => unreachable!("references dereference to their value"),
        }
    }

    pub(crate) fn ensure_hashable(&self) -> Result<(), String> {
        match self.deref() {
            Self::List(_) => Err("unhashable type: 'list'".into()),
            Self::Dict(_) => Err("unhashable type: 'dict'".into()),
            Self::Set(_)
            | Self::Cycle {
                container: Container::Set,
                ..
            } => Err("unhashable type: 'set'".into()),
            Self::Tuple(items) => items.iter().try_for_each(Self::ensure_hashable),
            _ => Ok(()),
        }
    }

    fn key(&self, index: usize) -> Result<EntryKey, String> {
        self.ensure_hashable()?;
        let repr = self.repr();
        let identity = match self.deref() {
            Self::Text(points) => KeyIdentity::Text(points.clone()),
            Self::Null => KeyIdentity::Null,
            Self::Bool(flag) => KeyIdentity::Integer(u8::from(*flag).into()),
            Self::Integer(number) => KeyIdentity::Integer(number.clone()),
            Self::Float(number) if number.is_nan() => match self {
                Self::Ref(value) => KeyIdentity::SharedNan(Arc::as_ptr(value) as usize),
                _ => KeyIdentity::FreshNan(index),
            },
            Self::Float(number) if number.is_finite() && number.fract() == 0.0 => {
                let integer = agent_runtime_support::decimal::int_from_float(*number)
                    .expect("a finite integral float has an exact integer");
                KeyIdentity::Integer(integer)
            }
            Self::Float(number) => KeyIdentity::Float(number.to_bits()),
            _ => KeyIdentity::Other(repr.clone()),
        };
        Ok(EntryKey {
            identity,
            repr,
            argument: None,
        })
    }
}

/// Decoder state for one call. A finished reference shares its allocation, and
/// a reference into the active stack records the ancestor for cycle handling.
pub struct Decoder {
    refs: HashSet<i64>,
    done: HashMap<i64, Arc<Argument>>,
    nans: HashMap<i64, Arc<Argument>>,
    open: Vec<(i64, Container)>,
}

impl Decoder {
    pub fn new(documents: Array<'_>) -> Self {
        let mut refs = HashSet::new();
        documents.iter().for_each(|doc| scan_refs(doc, &mut refs));
        Self {
            refs,
            done: HashMap::new(),
            nans: HashMap::new(),
            open: Vec::new(),
        }
    }

    fn finish(&mut self, id: i64, value: Argument) -> Argument {
        if self.refs.contains(&id) {
            let shared = Arc::new(value);
            self.done.insert(id, shared.clone());
            Argument::Ref(shared)
        } else {
            value
        }
    }

    pub fn decode(&mut self, wire: JsonValue<'_>) -> Result<Argument, String> {
        let field = |name| json_field(wire, name);
        let tag = json_text(field("t")?)?;
        Ok(match tag {
            "none" => Argument::Null,
            "bool" => match field("v")?.kind() {
                JsonKind::Bool(flag) => Argument::Bool(flag),
                _ => return Err("bool expected".into()),
            },
            "int" => {
                let magnitude = BigInt::parse_bytes(json_text(field("hex")?)?.as_bytes(), 16)
                    .ok_or("hex integer expected")?;
                let negative = json_text(field("sign")?)? == "-";
                Argument::Integer(if negative { -magnitude } else { magnitude })
            }
            "float" => {
                let repr = json_text(field("repr")?)?;
                let number: f64 = repr.parse().map_err(|_| format!("float repr {repr:?}"))?;
                if let Some(id) = wire
                    .as_object()
                    .and_then(|fields| fields.get("nan_id"))
                    .filter(|_| number.is_nan())
                {
                    Argument::Ref(
                        self.nans
                            .entry(json_int(id)?)
                            .or_insert_with(|| Arc::new(Argument::Float(f64::NAN)))
                            .clone(),
                    )
                } else {
                    Argument::Float(number)
                }
            }
            "str" => Argument::Text(wtf8_decode(&hex_decode(json_text(field(
                "utf8_surrogatepass_hex",
            )?)?)?)?),
            "bytes" => Argument::Bytes(hex_decode(json_text(field("hex")?)?)?),
            "list" | "tuple" | "set" | "frozenset" => {
                let id = json_int(field("id")?)?;
                let set = matches!(tag, "set" | "frozenset");
                self.open
                    .push((id, if set { Container::Set } else { Container::List }));
                let items = json_items(field(if set { "members" } else { "v" })?)?
                    .iter()
                    .map(|item| self.decode(item))
                    .collect::<Result<_, _>>()?;
                self.open.pop();
                self.finish(
                    id,
                    match tag {
                        "list" => Argument::List(items),
                        "tuple" => Argument::Tuple(items),
                        _ => Argument::Set(items),
                    },
                )
            }
            "dict" => {
                let id = json_int(field("id")?)?;
                self.open.push((id, Container::Dict));
                let mut entries: Vec<(EntryKey, Argument)> = Vec::new();
                for (index, pair) in json_items(field("pairs")?)?.iter().enumerate() {
                    let pair = json_items(pair)?;
                    if pair.len() != 2 {
                        return Err("a pair has two elements".into());
                    }
                    let key = self.decode(pair.get(0).unwrap())?;
                    let value = self.decode(pair.get(1).unwrap())?;
                    let key = key.key(index)?;
                    if let Some((_, previous)) = entries
                        .iter_mut()
                        .find(|(own, _)| own.identity == key.identity)
                    {
                        *previous = value;
                    } else {
                        entries.push((key, value));
                    }
                }
                self.open.pop();
                self.finish(id, Argument::Dict(entries))
            }
            "date" | "datetime" => {
                let iso = json_text(field("iso")?)?;
                return Err(format!("{TIMESTAMP_UNSUPPORTED} ({tag} {iso:?})"));
            }
            "ref" => {
                let id = json_int(field("id")?)?;
                if let Some(at) = self.open.iter().position(|(open, _)| *open == id) {
                    Argument::Cycle {
                        up: self.open.len() - at,
                        container: self.open[at].1,
                    }
                } else {
                    Argument::Ref(
                        self.done
                            .get(&id)
                            .cloned()
                            .ok_or_else(|| format!("ref {id} points to nothing built yet"))?,
                    )
                }
            }
            other => {
                return Err(format!(
                    "wire tag {other:?} is outside the supported typed set"
                ))
            }
        })
    }
}
