//! The Draft-07 subset schema validator of `completion_gate.validate_against_schema`, as data in and violations out.
//!
//! Implements exactly: local `$ref`, `type` (union, bool-vs-int/number), `required`, `properties`, `additionalProperties`
//! (`false` and schema forms), `enum`, `const`, `minimum`, `minLength`, `minItems`, `items`, `allOf`, `if/then/else`.
//! Violations are `(reason_code, message)` pairs in the order the owner produces them. A schema the owner cannot read
//! (an unsupported `type`, an unresolved `$ref`, or evaluation that revisits an active state)
//! is the exception it raises: [`SchemaError`].

use crate::pyvalue::{PyDict, PyValue};
use crate::repr_text::exact::repr_str;
use std::borrow::Cow;
use std::collections::HashSet;
use std::{mem, ptr, slice};

/// An exception the owner raises on a schema it cannot read: Python class name and text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SchemaError {
    pub class: &'static str,
    pub message: String,
}

pub type Violation = (String, String);
type Out = Result<Vec<Violation>, SchemaError>;

/// `validate_against_schema(instance, schema)`.
pub fn validate_against_schema(instance: &PyValue, schema: &PyValue) -> Out {
    validate(instance, schema, schema, "")
}

/// `validate_against_schema(instance, schema, root_schema, path)`: a sub-schema checked against its document's root
/// (for local `$ref`), with violations labelled from `path` (the owner's four-argument form).
pub fn validate_against_schema_at(
    instance: &PyValue,
    schema: &PyValue,
    root: &PyValue,
    path: &str,
) -> Out {
    validate(instance, schema, root, path)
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
    Other,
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

    fn enum_items(&self) -> Cow<'_, [Self]> {
        Cow::Borrowed(self.array().unwrap_or_default())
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
            return Err(SchemaError {
                class: "ValueError",
                message: format!(
                    "completion_gate: schema uses unsupported type keyword {}",
                    repr_str(other)
                ),
            });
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
        return Err(SchemaError {
            class: "ValueError",
            message: format!(
                "completion_gate: only local $ref is supported, got {}",
                repr_str(reference)
            ),
        });
    };
    let mut node = root;
    for part in pointer.split('/') {
        node = node.member(part).ok_or_else(|| SchemaError {
            class: "KeyError",
            message: repr_str(part),
        })?;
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
                return Err(SchemaError {
                    class: "ValueError",
                    message: "completion_gate: cyclic local $ref chain".to_owned(),
                });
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
    let kind = kind.clone();
    let union = kind.array();
    let mut matched = false;
    for item in union.unwrap_or_else(|| std::slice::from_ref(&kind)) {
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
            .enum_items()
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
                    return Err(SchemaError {
                        class: "ValueError",
                        message: "completion_gate: cyclic schema evaluation at the same instance"
                            .to_owned(),
                    });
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

fn wire_object(value: &PyValue) -> Option<&PyDict> {
    match value.peel() {
        PyValue::Dict(dict) => Some(dict),
        _ => None,
    }
}

impl SchemaValue for PyValue {
    fn kind(&self) -> Kind {
        match self.peel() {
            PyValue::Dict(_) => Kind::Object,
            PyValue::List(_) => Kind::Array,
            PyValue::Str(_) => Kind::String,
            PyValue::Int(_) => Kind::Integer,
            PyValue::Float(_) => Kind::Float,
            PyValue::Bool(_) => Kind::Boolean,
            PyValue::None => Kind::Null,
            _ => Kind::Other,
        }
    }

    fn type_name(&self) -> &'static str {
        PyValue::type_name(self)
    }

    fn boolean(&self) -> Option<bool> {
        match self.peel() {
            PyValue::Bool(value) => Some(*value),
            _ => None,
        }
    }

    fn array(&self) -> Option<&[Self]> {
        match self.peel() {
            PyValue::List(items) => Some(items),
            _ => None,
        }
    }

    fn member(&self, key: &str) -> Option<&Self> {
        wire_object(self)?.get(key)
    }

    fn members(&self) -> impl Iterator<Item = (Cow<'_, str>, &Self)> {
        // A lone surrogate becomes the empty lookup key and path segment.
        wire_object(self)
            .into_iter()
            .flat_map(PyDict::iter)
            .map(|(key, value)| (Cow::Owned(key.to_utf8().unwrap_or_default()), value))
    }

    fn text(&self) -> Option<Cow<'_, str>> {
        match self.peel() {
            PyValue::Str(text) => text.to_utf8().map(Cow::Owned),
            _ => None,
        }
    }

    fn string_length(&self) -> Option<usize> {
        match self.peel() {
            PyValue::Str(text) => Some(text.len()),
            _ => None,
        }
    }

    fn number(&self) -> Option<f64> {
        match self.peel() {
            PyValue::Int(n) => n.to_string().parse().ok(),
            PyValue::Float(f) => Some(*f),
            _ => None,
        }
    }

    fn repr(&self) -> String {
        PyValue::repr(self)
    }

    fn numeric_display(&self) -> String {
        self.peel().repr()
    }

    fn equivalent(&self, other: &Self) -> bool {
        match (self.peel(), other.peel()) {
            (PyValue::Bool(flag), PyValue::Int(_) | PyValue::Float(_)) => {
                other.number() == Some(f64::from(*flag))
            }
            (PyValue::Int(_) | PyValue::Float(_), PyValue::Bool(flag)) => {
                self.number() == Some(f64::from(*flag))
            }
            (PyValue::Int(a), PyValue::Int(b)) => a == b,
            (PyValue::Int(_) | PyValue::Float(_), PyValue::Int(_) | PyValue::Float(_)) => {
                self.number() == other.number()
            }
            (PyValue::List(a), PyValue::List(b)) => {
                a.len() == b.len() && a.iter().zip(b).all(|(p, q)| p.equivalent(q))
            }
            (PyValue::Dict(a), PyValue::Dict(b)) => {
                a.len() == b.len()
                    && a.iter().all(|(k, v)| {
                        b.get(&k.to_utf8().unwrap_or_default())
                            .is_some_and(|w| v.equivalent(w))
                    })
            }
            (a, b) => a == b,
        }
    }

    fn enum_items(&self) -> Cow<'_, [Self]> {
        Cow::Owned(self.array().unwrap_or_default().to_vec())
    }
}
