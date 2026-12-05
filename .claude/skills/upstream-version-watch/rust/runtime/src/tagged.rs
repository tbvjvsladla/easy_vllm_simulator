//! Values supplied to the resolver call protocols. The tag arrays distinguish
//! tuples, bytes, and keys that ordinary JSON cannot express.

use agent_runtime_support::decimal::int_from_float;
use agent_runtime_support::json::wire::{Error, Record, Text};
use agent_runtime_support::repr_text::exact::float_repr;
use agent_runtime_support::serde_json::Value;
use agent_runtime_support::text::{CodePointString, Failure};
use num_bigint::BigInt;
use num_traits::Zero;
use recipe_runtime::operation_record::{integer, Layout};
use crate::protocol_record::text;
use std::sync::{Arc, OnceLock};

pub fn read(input: &str) -> Result<Argument, Error> {
    crate::protocol_record::read(input).map(Argument::from)
}

pub fn read_points(input: &CodePointString) -> Result<Argument, Error> {
    crate::protocol_record::read_points(input).map(Argument::from)
}

pub(crate) fn from_json_argument(value: Record) -> Argument {
    fn share_nan(value: &mut Argument) {
        static JSON_NAN: OnceLock<Arc<Argument>> = OnceLock::new();
        match value {
            Argument::Float(number) if number.is_nan() => {
                *value = Argument::Shared(
                    JSON_NAN
                        .get_or_init(|| Arc::new(Argument::Float(f64::NAN)))
                        .clone(),
                );
            }
            Argument::List(items) => items.iter_mut().for_each(share_nan),
            Argument::Dict(fields) => fields
                .fields
                .iter_mut()
                .for_each(|(_, value)| share_nan(value)),
            _ => {}
        }
    }
    let mut value = Argument::from(value);
    share_nan(&mut value);
    value
}

pub(crate) fn json_keywords(fields: recipe_runtime::operation_record::Members) -> ArgumentMap {
    let Argument::Dict(map) = from_json_argument(Record::Object(fields)) else {
        unreachable!("object record")
    };
    map
}

pub(crate) fn fspath(value: &Argument) -> Result<&CodePointString, Failure> {
    match value.peel() {
        Argument::Str(text) => Ok(text),
        other => Err(Failure::new(
            "TypeError",
            &format!(
                "expected str, bytes or os.PathLike object, not {}",
                other.type_name()
            ),
        )),
    }
}

/// Observed call results distinguish scalar types and preserve member order.
pub fn same_argument(left: &Argument, right: &Argument) -> bool {
    use Argument::*;
    match (left.peel(), right.peel()) {
        (Float(a), Float(b)) => a == b || (a.is_nan() && b.is_nan()),
        (List(a), List(b)) | (Tuple(a), Tuple(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same_argument(a, b))
        }
        (Dict(a), Dict(b)) => {
            a.len() == b.len()
                && a.iter()
                    .zip(b.iter())
                    .all(|((ka, a), (kb, b))| ka == kb && same_argument(a, b))
        }
        (left, right) => left == right,
    }
}

pub(crate) fn same_or_equal(left: &Argument, right: &Argument) -> bool {
    match (left, right) {
        (Argument::Shared(a), Argument::Shared(b))
            if Arc::ptr_eq(a, b)
                && matches!(a.peel(), Argument::Float(number) if number.is_nan()) =>
        {
            true
        }
        _ => equal(left, right),
    }
}

pub(crate) fn equal(left: &Argument, right: &Argument) -> bool {
    use Argument::*;
    let (left, right) = (left.peel(), right.peel());
    match (left, right) {
        (Int(number), other) | (other, Int(number)) => other.equals_int(number),
        (Bool(flag), Float(number)) | (Float(number), Bool(flag)) => f64::from(*flag) == *number,
        (List(a), List(b)) | (Tuple(a), Tuple(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same_or_equal(a, b))
        }
        (Dict(a), Dict(b)) => {
            a.len() == b.len()
                && a.iter().all(|(key, value)| {
                    b.iter()
                        .find(|(name, _)| key == name)
                        .is_some_and(|(_, other)| same_or_equal(value, other))
                })
        }
        (left, right) => left == right,
    }
}

/// A tagged dictionary key uses the caller's scalar equality rules.
pub(crate) fn key_for(value: &Argument, fresh_nan: usize) -> Result<Key, String> {
    fn check(value: &Argument) -> Result<(), String> {
        match value.peel() {
            Argument::List(_) | Argument::Dict(_) => {
                Err(format!("unhashable type: '{}'", value.type_name()))
            }
            Argument::Special(value) if value.type_name == "set" => {
                Err("unhashable type: 'set'".into())
            }
            Argument::Tuple(items) => items.iter().try_for_each(check),
            _ => Ok(()),
        }
    }
    check(value)?;
    let identity = match value.peel() {
        Argument::Str(text) => return Ok(Key::Str(text.clone())),
        Argument::None => "none".into(),
        Argument::Bool(flag) => format!("num:{}", u8::from(*flag)),
        Argument::Int(number) => format!("num:{number}"),
        Argument::Float(number) if number.is_nan() => match value {
            Argument::Shared(shared) => format!("nan:shared:{:p}", Arc::as_ptr(shared)),
            _ => format!("nan:fresh:{fresh_nan}"),
        },
        Argument::Float(number) if number.is_finite() && number.fract() == 0.0 => {
            format!(
                "num:{}",
                int_from_float(*number).expect("finite integral float")
            )
        }
        Argument::Float(number) => format!("float:{}", float_repr(*number)),
        Argument::Special(value) if value.identity.is_some() => {
            value.identity.clone().unwrap_or_default()
        }
        other => format!("other:{}", other.repr()),
    };
    Ok(Key::Other(TypedKey {
        identity,
        repr: value.repr(),
        value: Some(Box::new(value.clone())),
    }))
}

impl SpecialValue {
    fn is_cycle(&self) -> bool {
        matches!(self.typed, SpecialKind::Cycle(_))
    }
}

#[derive(Clone, Debug)]
pub enum Argument {
    None,
    Bool(bool),
    Int(BigInt),
    Float(f64),
    Str(CodePointString),
    Bytes(Vec<u8>),
    List(Vec<Self>),
    Tuple(Vec<Self>),
    Dict(ArgumentMap),
    Special(SpecialValue),
    Shared(Arc<Self>),
}

/// Extra kinds used by the tagged call and fixture record.
#[derive(Clone, Debug, PartialEq, Default)]
pub enum SpecialKind {
    #[default]
    Plain,
    Date(String),
    DateTime(String),
    Set(Vec<Argument>),
    Cycle(usize),
}

#[derive(Clone, Debug)]
pub struct SpecialValue {
    pub type_name: &'static str,
    pub repr: String,
    pub truthy: bool,
    pub typed: SpecialKind,
    pub identity: Option<String>,
}

impl PartialEq for SpecialValue {
    fn eq(&self, other: &Self) -> bool {
        self.type_name == other.type_name && self.repr == other.repr && self.truthy == other.truthy
    }
}

#[derive(Clone, Debug)]
pub struct TypedKey {
    pub identity: String,
    pub repr: String,
    pub value: Option<Box<Argument>>,
}

impl PartialEq for TypedKey {
    fn eq(&self, other: &Self) -> bool {
        self.identity == other.identity && self.repr == other.repr
    }
}

pub enum Key {
    Str(CodePointString),
    Other(TypedKey),
}

/// Ordered call dictionary. String and typed keys can have the same display text.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ArgumentMap {
    fields: Vec<(CodePointString, Argument)>,
    typed: Vec<(usize, TypedKey)>,
}

impl ArgumentMap {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            fields: Vec::with_capacity(capacity),
            typed: Vec::new(),
        }
    }

    fn typed_at(&self, index: usize) -> Option<&TypedKey> {
        let position = self
            .typed
            .binary_search_by_key(&index, |(index, _)| *index)
            .ok()?;
        Some(&self.typed[position].1)
    }

    pub fn insert(&mut self, key: CodePointString, value: Argument) {
        match self
            .fields
            .iter()
            .enumerate()
            .position(|(i, (name, _))| *name == key && self.typed_at(i).is_none())
        {
            Some(index) => self.fields[index].1 = value,
            None => self.fields.push((key, value)),
        }
    }

    pub fn insert_key(&mut self, key: Key, value: Argument) {
        match key {
            Key::Str(key) => self.insert(key, value),
            Key::Other(key) => {
                if let Some((index, _)) = self
                    .typed
                    .iter()
                    .find(|(_, existing)| existing.identity == key.identity)
                {
                    self.fields[*index].1 = value;
                } else {
                    self.typed.push((self.fields.len(), key.clone()));
                    self.fields.push((CodePointString::new(&key.repr), value));
                }
            }
        }
    }

    pub fn set(&mut self, key: &str, value: Argument) {
        self.insert(CodePointString::new(key), value);
    }

    fn string_index(&self, key: &str) -> Option<usize> {
        self.fields
            .iter()
            .enumerate()
            .position(|(i, (name, _))| name.equals(key) && self.typed_at(i).is_none())
    }

    pub fn get(&self, key: &str) -> Option<&Argument> {
        self.string_index(key).map(|i| &self.fields[i].1)
    }

    pub fn get_mut(&mut self, key: &str) -> Option<&mut Argument> {
        self.string_index(key).map(|i| &mut self.fields[i].1)
    }

    pub fn contains_key(&self, key: &str) -> bool {
        self.get(key).is_some()
    }

    pub fn len(&self) -> usize {
        self.fields.len()
    }

    pub fn is_empty(&self) -> bool {
        self.fields.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = &(CodePointString, Argument)> {
        self.fields.iter()
    }

    pub(crate) fn keyed_entries(
        &self,
    ) -> impl Iterator<Item = (Option<&TypedKey>, &CodePointString, &Argument)> {
        let mut typed = self.typed.iter().peekable();
        self.fields
            .iter()
            .enumerate()
            .map(move |(i, (key, value))| {
                let meta = match typed.peek() {
                    Some((index, _)) if *index == i => typed.next().map(|(_, meta)| meta),
                    _ => None,
                };
                (meta, key, value)
            })
    }
}

impl PartialEq for Argument {
    fn eq(&self, other: &Self) -> bool {
        match (self.peel(), other.peel()) {
            (Self::None, Self::None) => true,
            (Self::Bool(a), Self::Bool(b)) => a == b,
            (Self::Int(a), Self::Int(b)) => a == b,
            (Self::Float(a), Self::Float(b)) => a == b,
            (Self::Str(a), Self::Str(b)) => a == b,
            (Self::Bytes(a), Self::Bytes(b)) => a == b,
            (Self::List(a), Self::List(b)) | (Self::Tuple(a), Self::Tuple(b)) => a == b,
            (Self::Dict(a), Self::Dict(b)) => a == b,
            (Self::Special(a), Self::Special(b)) => a == b,
            _ => false,
        }
    }
}

impl Argument {
    pub fn int(value: impl Into<BigInt>) -> Self {
        Self::Int(value.into())
    }

    pub fn str(value: &str) -> Self {
        Self::Str(CodePointString::new(value))
    }

    pub fn peel(&self) -> &Self {
        let mut current = self;
        while let Self::Shared(inner) = current {
            current = inner;
        }
        current
    }

    pub fn type_name(&self) -> &'static str {
        match self.peel() {
            Self::None => "NoneType",
            Self::Bool(_) => "bool",
            Self::Int(_) => "int",
            Self::Float(_) => "float",
            Self::Str(_) => "str",
            Self::List(_) => "list",
            Self::Dict(_) => "dict",
            Self::Bytes(_) => "bytes",
            Self::Tuple(_) => "tuple",
            Self::Special(value) => value.type_name,
            Self::Shared(_) => unreachable!(),
        }
    }

    pub fn is_truthy(&self) -> bool {
        match self.peel() {
            Self::None => false,
            Self::Bool(flag) => *flag,
            Self::Int(number) => !number.is_zero(),
            Self::Float(number) => *number != 0.0,
            Self::Str(value) => !value.is_empty(),
            Self::List(items) | Self::Tuple(items) => !items.is_empty(),
            Self::Dict(fields) => !fields.is_empty(),
            Self::Bytes(bytes) => !bytes.is_empty(),
            Self::Special(value) => value.truthy,
            Self::Shared(_) => unreachable!(),
        }
    }

    pub fn as_plain_int(&self) -> Option<&BigInt> {
        match self.peel() {
            Self::Int(number) => Some(number),
            _ => None,
        }
    }

    pub fn equals_int(&self, number: &BigInt) -> bool {
        match self.peel() {
            Self::Int(own) => own == number,
            Self::Bool(flag) => BigInt::from(*flag) == *number,
            Self::Float(own) => own.fract() == 0.0 && int_from_float(*own).as_ref() == Ok(number),
            _ => false,
        }
    }

    pub fn repr(&self) -> String {
        fn sequence(items: &[Argument]) -> String {
            items
                .iter()
                .map(Argument::repr)
                .collect::<Vec<_>>()
                .join(", ")
        }

        match self.peel() {
            Self::None => "None".to_owned(),
            Self::Bool(flag) => if *flag { "True" } else { "False" }.to_owned(),
            Self::Int(number) => number.to_string(),
            Self::Float(number) => float_repr(*number),
            Self::Str(value) => value.repr(),
            Self::Bytes(bytes) => crate::pytext::bytes_repr(bytes),
            Self::List(items) => format!("[{}]", sequence(items)),
            Self::Tuple(items) if items.len() == 1 => format!("({},)", items[0].repr()),
            Self::Tuple(items) => format!("({})", sequence(items)),
            Self::Dict(fields) => {
                let members = fields
                    .keyed_entries()
                    .map(|(typed, key, value)| {
                        let key = typed.map_or_else(|| key.repr(), |typed| typed.repr.clone());
                        format!("{key}: {}", value.repr())
                    })
                    .collect::<Vec<_>>();
                format!("{{{}}}", members.join(", "))
            }
            Self::Special(value) => value.repr.clone(),
            Self::Shared(_) => unreachable!(),
        }
    }

    pub fn display_text(&self) -> CodePointString {
        match self.peel() {
            Self::Str(value) => value.clone(),
            value => CodePointString::new(&value.repr()),
        }
    }

    /// Untagged payload of an ordered JSON envelope.
    pub fn wire(&self) -> Result<Record, Failure> {
        Ok(match self.peel() {
            Self::None => Record::Null,
            Self::Bool(flag) => Record::Bool(*flag),
            Self::Int(number) => integer(number),
            Self::Float(number) => Record::Float(*number),
            Self::Str(value) => Record::String(text(value)),
            Self::List(items) | Self::Tuple(items) => {
                Record::Array(items.iter().map(Argument::wire).collect::<Result<_, _>>()?)
            }
            Self::Dict(fields) => Record::Object(
                fields
                    .keyed_entries()
                    .map(|(typed, key, value)| {
                        let name = match typed.map(|key| key.value.as_deref()) {
                            None => text(key),
                            Some(Some(Self::None)) => "null".to_owned().into(),
                            Some(Some(Self::Bool(flag))) => flag.to_string().into(),
                            Some(Some(Self::Int(number))) => number.to_string().into(),
                            Some(Some(Self::Float(number))) => {
                                let scalar = Record::Float(*number);
                                crate::protocol_record::ascii(&scalar, Layout::Tight)?.into()
                            }
                            Some(other) => {
                                let kind = other.map_or("object", Argument::type_name);
                                return Err(Failure::new(
                                    "TypeError",
                                    &format!(
                                "TypeError: keys must be str, int, float, bool or None, not {kind}"
                            ),
                                ));
                            }
                        };
                        Ok((name, value.wire()?))
                    })
                    .collect::<Result<_, Failure>>()?,
            ),
            Self::Special(value) if value.is_cycle() => {
                return Err(Failure::new(
                    "ValueError",
                    "ValueError: Circular reference detected",
                ))
            }
            value => {
                return Err(Failure::new(
                    "TypeError",
                    &format!(
                        "TypeError: Object of type {} is not JSON serializable",
                        value.type_name()
                    ),
                ))
            }
        })
    }

    pub fn dumps_ascii(&self) -> Result<String, Failure> {
        crate::protocol_record::ascii(&self.wire()?, Layout::Compact)
    }

    pub fn dumps_ascii_tight(&self) -> Result<String, Failure> {
        crate::protocol_record::ascii(&self.wire()?, Layout::Tight)
    }

    pub fn dumps_unicode(&self) -> Result<CodePointString, Failure> {
        crate::protocol_record::render(&self.wire()?, false, Layout::Compact)
    }
}

impl From<Record> for Argument {
    fn from(value: Record) -> Self {
        fn points(text: Text<'static>) -> CodePointString {
            CodePointString::from_code_points(text.code_points().collect())
        }
        match value {
            Record::Null => Self::None,
            Record::Bool(flag) => Self::Bool(flag),
            Record::Integer(number) => Self::Int(number.parse().expect("validated integer")),
            Record::Float(number) => Self::Float(number),
            Record::String(text) => Self::Str(points(text)),
            Record::Array(items) => Self::List(items.into_iter().map(Self::from).collect()),
            Record::Object(fields) => Self::Dict(ArgumentMap {
                fields: fields
                    .into_iter()
                    .map(|(key, value)| (points(key), Self::from(value)))
                    .collect(),
                typed: Vec::new(),
            }),
        }
    }
}

impl From<Value> for Argument {
    fn from(value: Value) -> Self {
        Self::from(Record::from(value))
    }
}

impl From<&Value> for Argument {
    fn from(value: &Value) -> Self {
        Self::from(value.clone())
    }
}
