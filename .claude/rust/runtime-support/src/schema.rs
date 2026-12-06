//! The Draft-07 subset schema validator of `completion_gate.validate_against_schema`, as data in and violations out.
//!
//! Implements exactly: local `$ref`, `type` (union, bool-vs-int/number), `required`, `properties`, `additionalProperties`
//! (`false` and schema forms), `enum`, `const`, `minimum`, `minLength`, `minItems`, `items`, `allOf`, `if/then/else`.
//! Violations are `(reason_code, message)` pairs in the order the owner produces them. A schema the owner cannot read
//! (an unsupported `type`, an unresolved `$ref`, or evaluation that revisits an active state)
//! is the exception it raises: [`SchemaError`].

use crate::json::wire::Record;
use crate::repr_text::exact::repr_str;
use serde_json::Value;
use std::borrow::Cow;
use std::collections::HashSet;
use std::{mem, ptr, slice};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SchemaErrorKind {
    Value,
    Key,
}

impl SchemaErrorKind {
    fn class(self) -> &'static str {
        match self {
            Self::Value => "ValueError",
            Self::Key => "KeyError",
        }
    }
}

/// An exception the owner raises on a schema it cannot read: Python class name and text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SchemaError {
    kind: SchemaErrorKind,
    /// The diagnostic name used by existing callers.
    pub class: &'static str,
    pub message: String,
}

impl SchemaError {
    fn new(kind: SchemaErrorKind, message: String) -> Self {
        Self {
            kind,
            class: kind.class(),
            message,
        }
    }

    pub fn kind(&self) -> SchemaErrorKind {
        self.kind
    }
}

pub type Violation = (String, String);
type Out = Result<Vec<Violation>, SchemaError>;

/// `validate_against_schema(instance, schema)`.
pub fn validate_against_schema(instance: &Value, schema: &Value) -> Out {
    validate(instance, schema, schema, "")
}

/// `validate_against_schema(instance, schema, root_schema, path)`: a sub-schema checked against its document's root
/// (for local `$ref`), with violations labelled from `path` (the owner's four-argument form).
pub fn validate_against_schema_at(
    instance: &Value,
    schema: &Value,
    root: &Value,
    path: &str,
) -> Out {
    validate(instance, schema, root, path)
}

/// Validates a declaration that needs extended JSON numbers or text.
pub fn validate_wire(instance: &Record, schema: &Record) -> Out {
    validate(instance, schema, schema, "")
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Object,
    Array,
    String,
    Integer,
    Float,
    Boolean,
    Null,
}

/// Representation-specific access and diagnostics for the shared keyword walker.
pub(crate) trait SchemaValue: Clone {
    fn kind(&self) -> Kind;
    fn type_name(&self) -> &'static str;
    fn boolean(&self) -> Option<bool>;
    fn array(&self) -> Option<&[Self]>;
    fn member(&self, key: &str) -> Option<&Self>;
    fn members(&self) -> impl Iterator<Item = (Cow<'_, str>, &Self)>;
    fn text(&self) -> Option<Cow<'_, str>>;
    fn string_length(&self) -> Option<usize>;
    fn number(&self) -> Option<f64>;
    fn repr(&self) -> String;
    fn equivalent(&self, other: &Self) -> bool;

    fn numeric_display(&self) -> String {
        self.repr()
    }
}

fn type_matches(value: &impl SchemaValue, name: &str) -> Result<bool, SchemaError> {
    Ok(match name {
        "object" => value.kind() == Kind::Object,
        "array" => value.kind() == Kind::Array,
        "string" => value.kind() == Kind::String,
        "integer" => value.kind() == Kind::Integer,
        "number" => matches!(value.kind(), Kind::Integer | Kind::Float),
        "boolean" => value.kind() == Kind::Boolean,
        "null" => value.kind() == Kind::Null,
        other => {
            return Err(SchemaError::new(
                SchemaErrorKind::Value,
                format!(
                    "completion_gate: schema uses unsupported type keyword {}",
                    repr_str(other)
                ),
            ));
        }
    })
}

fn field(path: &str, key: &str) -> String {
    if path.is_empty() {
        key.to_string()
    } else {
        format!("{path}.{key}")
    }
}

fn resolve_ref<'a, V: SchemaValue>(reference: &str, root: &'a V) -> Result<&'a V, SchemaError> {
    let Some(pointer) = reference.strip_prefix("#/") else {
        return Err(SchemaError::new(
            SchemaErrorKind::Value,
            format!(
                "completion_gate: only local $ref is supported, got {}",
                repr_str(reference)
            ),
        ));
    };
    let mut node = root;
    for part in pointer.split('/') {
        node = node
            .member(part)
            .ok_or_else(|| SchemaError::new(SchemaErrorKind::Key, repr_str(part)))?;
    }
    Ok(node)
}

fn resolve_refs<'a, V: SchemaValue>(mut schema: &'a V, root: &'a V) -> Result<&'a V, SchemaError> {
    // Brent's cycle detection follows each reference in order, with no lookahead or chain storage.
    let mut span = 1_usize;
    loop {
        let checkpoint = schema;
        for _ in 0..span {
            let Some(reference) = schema.member("$ref") else {
                return Ok(schema);
            };
            schema = resolve_ref(&reference.text().unwrap_or_default(), root)?;
            if ptr::eq(schema, checkpoint) {
                return Err(SchemaError::new(
                    SchemaErrorKind::Value,
                    "completion_gate: cyclic local $ref chain".to_owned(),
                ));
            }
        }
        span = span.saturating_mul(2);
    }
}

fn matches_value<V: SchemaValue>(instance: &V, expected: &V) -> bool {
    instance.equivalent(expected) && instance.boolean().is_some() == expected.boolean().is_some()
}

fn check_type<V: SchemaValue>(
    instance: &V,
    kind: &V,
    label: &str,
    violations: &mut Vec<Violation>,
) -> Result<bool, SchemaError> {
    let union = kind.array();
    let mut matched = false;
    for item in union.unwrap_or_else(|| std::slice::from_ref(kind)) {
        if type_matches(instance, &item.text().unwrap_or_default())? {
            matched = true;
            break;
        }
    }
    if !matched {
        let allowed = match union {
            Some(_) => kind.repr(),
            None => format!("[{}]", kind.repr()),
        };
        violations.push((
            format!("SCHEMA_TYPE_MISMATCH:{label}"),
            format!(
                "{label}: expected type {allowed}, got {} ({})",
                instance.type_name(),
                instance.repr()
            ),
        ));
        return Ok(false);
    }
    Ok(true)
}

fn check_allowed_values<V: SchemaValue>(
    instance: &V,
    schema: &V,
    label: &str,
    violations: &mut Vec<Violation>,
) {
    if let Some(expected) = schema.member("const") {
        if !matches_value(instance, expected) {
            violations.push((
                format!("SCHEMA_CONST_VIOLATION:{label}"),
                format!(
                    "{label}: must equal {}, got {}",
                    expected.repr(),
                    instance.repr()
                ),
            ));
        }
    }
    if let Some(allowed) = schema.member("enum") {
        if !allowed
            .array()
            .unwrap_or_default()
            .iter()
            .any(|v| matches_value(instance, v))
        {
            violations.push((
                format!("SCHEMA_ENUM_VIOLATION:{label}"),
                format!(
                    "{label}: {} is not one of {}",
                    instance.repr(),
                    allowed.repr()
                ),
            ));
        }
    }
}

fn check_minimums<V: SchemaValue>(
    instance: &V,
    schema: &V,
    instance_kind: Kind,
    label: &str,
    violations: &mut Vec<Violation>,
) {
    if instance_kind == Kind::String {
        if let Some(min) = schema.member("minLength") {
            let too_short = min.number().and_then(|limit| {
                instance
                    .string_length()
                    .filter(|&length| (length as f64) < limit)
            });
            if let Some(length) = too_short {
                violations.push((
                    format!("SCHEMA_MIN_LENGTH_VIOLATION:{label}"),
                    format!(
                        "{label}: length {length} < minLength {}",
                        min.numeric_display()
                    ),
                ));
            }
        }
    }
    if matches!(instance_kind, Kind::Integer | Kind::Float) {
        if let Some(min) = schema.member("minimum") {
            if let (Some(value), Some(limit)) = (instance.number(), min.number()) {
                if value < limit {
                    violations.push((
                        format!("SCHEMA_MINIMUM_VIOLATION:{label}"),
                        format!(
                            "{label}: {} < minimum {}",
                            instance.repr(),
                            min.numeric_display()
                        ),
                    ));
                }
            }
        }
    }
    if let (Some(items), Some(min)) = (instance.array(), schema.member("minItems")) {
        if let Some(limit) = min.number() {
            if (items.len() as f64) < limit {
                violations.push((
                    format!("SCHEMA_MIN_ITEMS_VIOLATION:{label}"),
                    format!(
                        "{label}: length {} < minItems {}",
                        items.len(),
                        min.numeric_display()
                    ),
                ));
            }
        }
    }
}

struct Node<'a, V> {
    instance: &'a V,
    schema: &'a V,
}

type ActiveVisit<V> = (*const V, *const V);

enum Work<'a, V, Members> {
    Visit(Node<'a, V>),
    Leave(ActiveVisit<V>),
    AllOf(&'a V, slice::Iter<'a, V>),
    Condition(Node<'a, V>),
    ChooseBranch(Node<'a, V>, Vec<Violation>),
    CheckValues(Node<'a, V>),
    DeclaredProperties(&'a V, Members),
    CheckAdditional(&'a V, Option<&'a V>, &'a V),
    AdditionalProperties(&'a V, Option<&'a V>, Members),
    Items(&'a V, std::iter::Enumerate<slice::Iter<'a, V>>),
    RestorePath(usize),
}

fn declared<V: SchemaValue>(properties: Option<&V>, key: &str) -> bool {
    properties.and_then(|props| props.member(key)).is_some()
}

fn visit_property<'a, V, Members>(
    pending: &mut Vec<Work<'a, V, Members>>,
    path: &mut String,
    key: &str,
    node: Node<'a, V>,
) {
    pending.push(Work::RestorePath(path.len()));
    if !path.is_empty() {
        path.push('.');
    }
    path.push_str(key);
    pending.push(Work::Visit(node));
}

pub(crate) fn validate<V: SchemaValue>(instance: &V, schema: &V, root: &V, path: &str) -> Out {
    let mut path = path.to_owned();
    let mut violations = Vec::new();
    let mut pending = vec![Work::Visit(Node { instance, schema })];
    let mut active = HashSet::new();

    // Each cursor schedules one child and resumes only after that child has finished.
    // The inputs own every node, including local reference targets and property maps.
    while let Some(work) = pending.pop() {
        match work {
            Work::Visit(Node { instance, schema }) => {
                let schema = resolve_refs(schema, root)?;
                let label = if path.is_empty() { "$" } else { &path };
                if let Some(kind) = schema.member("type") {
                    if !check_type(instance, kind, label, &mut violations)? {
                        continue;
                    }
                }
                // Only ancestors can prevent progress. Child instances and completed visits remain eligible.
                let visit = (ptr::from_ref(instance), ptr::from_ref(schema));
                if !active.insert(visit) {
                    return Err(SchemaError::new(
                        SchemaErrorKind::Value,
                        "completion_gate: cyclic schema evaluation at the same instance".to_owned(),
                    ));
                }
                pending.push(Work::Leave(visit));
                pending.push(Work::Condition(Node { instance, schema }));
                if let Some(subs) = schema.member("allOf").and_then(V::array) {
                    pending.push(Work::AllOf(instance, subs.iter()));
                }
            }
            Work::Leave(visit) => {
                active.remove(&visit);
            }
            Work::AllOf(instance, mut subs) => {
                if let Some(schema) = subs.next() {
                    pending.push(Work::AllOf(instance, subs));
                    pending.push(Work::Visit(Node { instance, schema }));
                }
            }
            Work::Condition(node) => {
                if let Some(schema) = node.schema.member("if") {
                    let instance = node.instance;
                    pending.push(Work::ChooseBranch(node, mem::take(&mut violations)));
                    pending.push(Work::Visit(Node { instance, schema }));
                } else {
                    pending.push(Work::CheckValues(node));
                }
            }
            Work::ChooseBranch(node, outer) => {
                let branch = if violations.is_empty() {
                    "then"
                } else {
                    "else"
                };
                violations = outer;
                let chosen = node.schema.member(branch);
                let instance = node.instance;
                pending.push(Work::CheckValues(node));
                if let Some(schema) = chosen {
                    pending.push(Work::Visit(Node { instance, schema }));
                }
            }
            Work::CheckValues(Node { instance, schema }) => {
                let label = if path.is_empty() { "$" } else { &path };
                let instance_kind = instance.kind();
                check_allowed_values(instance, schema, label, &mut violations);
                check_minimums(instance, schema, instance_kind, label, &mut violations);
                if instance_kind == Kind::Object {
                    let properties = schema
                        .member("properties")
                        .filter(|v| v.kind() == Kind::Object);
                    if let Some(required) = schema.member("required").and_then(V::array) {
                        for key in required {
                            let key = key.text().unwrap_or_default();
                            if instance.member(&key).is_none() {
                                let f = field(&path, &key);
                                violations.push((
                                    format!("SCHEMA_MISSING_REQUIRED_KEY:{f}"),
                                    format!("{f}: required property is missing"),
                                ));
                            }
                        }
                    }
                    if let Some(additional) = schema.member("additionalProperties") {
                        if additional.boolean() == Some(false) {
                            for (key, _) in instance.members() {
                                if !declared(properties, &key) {
                                    let f = field(&path, &key);
                                    violations.push((
                                        format!("SCHEMA_UNKNOWN_PROPERTY:{f}"),
                                        format!("{f}: unrecognized property (additionalProperties: false)"),
                                    ));
                                }
                            }
                        }
                        pending.push(Work::CheckAdditional(instance, properties, additional));
                    }
                    if let Some(properties) = properties {
                        pending.push(Work::DeclaredProperties(instance, properties.members()));
                    }
                } else if let (Some(items), Some(schema)) =
                    (instance.array(), schema.member("items"))
                {
                    pending.push(Work::Items(schema, items.iter().enumerate()));
                }
            }
            Work::DeclaredProperties(instance, mut members) => {
                if let Some((key, node)) = members.find_map(|(key, schema)| {
                    let instance = instance.member(&key)?;
                    Some((key, Node { instance, schema }))
                }) {
                    pending.push(Work::DeclaredProperties(instance, members));
                    visit_property(&mut pending, &mut path, &key, node);
                }
            }
            Work::CheckAdditional(instance, properties, schema) => {
                if schema.kind() == Kind::Object {
                    pending.push(Work::AdditionalProperties(
                        schema,
                        properties,
                        instance.members(),
                    ));
                }
            }
            Work::AdditionalProperties(schema, properties, mut members) => {
                if let Some((key, instance)) = members.find(|(key, _)| !declared(properties, key)) {
                    pending.push(Work::AdditionalProperties(schema, properties, members));
                    visit_property(&mut pending, &mut path, &key, Node { instance, schema });
                }
            }
            Work::Items(schema, mut items) => {
                if let Some((index, instance)) = items.next() {
                    pending.push(Work::Items(schema, items));
                    pending.push(Work::RestorePath(path.len()));
                    path.push_str(&format!("[{index}]"));
                    pending.push(Work::Visit(Node { instance, schema }));
                }
            }
            Work::RestorePath(length) => path.truncate(length),
        }
    }
    Ok(violations)
}

impl SchemaValue for Record {
    fn kind(&self) -> Kind {
        match self {
            Self::Object(_) => Kind::Object,
            Self::Array(_) => Kind::Array,
            Self::String(_) => Kind::String,
            Self::Integer(_) => Kind::Integer,
            Self::Float(_) => Kind::Float,
            Self::Bool(_) => Kind::Boolean,
            Self::Null => Kind::Null,
        }
    }

    fn type_name(&self) -> &'static str {
        Record::type_name(self)
    }

    fn boolean(&self) -> Option<bool> {
        match self {
            Self::Bool(value) => Some(*value),
            _ => None,
        }
    }

    fn array(&self) -> Option<&[Self]> {
        self.items()
    }

    fn member(&self, key: &str) -> Option<&Self> {
        self.get(key)
    }

    fn members(&self) -> impl Iterator<Item = (Cow<'_, str>, &Self)> {
        // A lone surrogate becomes the empty lookup key and path segment.
        self.members()
            .iter()
            .map(|(key, value)| (Cow::Borrowed(key.as_str().unwrap_or_default()), value))
    }

    fn text(&self) -> Option<Cow<'_, str>> {
        Record::text(self)?.as_str().map(Cow::Borrowed)
    }

    fn string_length(&self) -> Option<usize> {
        Record::text(self).map(|text| text.code_points().count())
    }

    fn number(&self) -> Option<f64> {
        match self {
            Self::Integer(n) => n.parse().ok(),
            Self::Float(n) => Some(*n),
            _ => None,
        }
    }

    fn repr(&self) -> String {
        Record::repr(self)
    }

    fn equivalent(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Bool(flag), Self::Integer(_) | Self::Float(_)) => {
                other.number() == Some(f64::from(*flag))
            }
            (Self::Integer(_) | Self::Float(_), Self::Bool(flag)) => {
                self.number() == Some(f64::from(*flag))
            }
            (Self::Integer(a), Self::Integer(b)) => a == b,
            (Self::Integer(_) | Self::Float(_), Self::Integer(_) | Self::Float(_)) => {
                self.number() == other.number()
            }
            (Self::Array(a), Self::Array(b)) => {
                a.len() == b.len() && a.iter().zip(b).all(|(p, q)| p.equivalent(q))
            }
            (Self::Object(a), Self::Object(b)) => {
                a.len() == b.len()
                    && a.iter().all(|(k, v)| {
                        other
                            .get(k.as_str().unwrap_or_default())
                            .is_some_and(|w| v.equivalent(w))
                    })
            }
            (a, b) => a == b,
        }
    }
}
