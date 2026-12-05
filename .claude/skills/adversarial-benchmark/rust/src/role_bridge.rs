//! The bridge between `classify_cell` and the native node-role library (`role-contract`).
//!
//! `role-contract` owns the policy. Its YAML document and role evaluation stay in native values. Container
//! descriptors hold the shared root and path, and only fields the classifier requests enter its compatibility
//! descriptors. The check source can also supply historical values, including tuples and cycle markers.
//!
//! **Failures.** An exception the library raises keeps its Python class and text (`ValueError`, `ParserError`, ...); a
//! situation outside the library's named profile, a query on a value that is not what it was asked to be, and a
//! self-referencing value that is materialised on demand are the named [`BRIDGE_ERROR`], never a business error and
//! never a fallback to a Python owner.
//!
//! **Check-only seam.** [`RoleSource`] is the two operations the classifier needs (`load_yaml`, `evaluate_manifest`).
//! [`FixedRoleContract`] is the production source. A check may install another one (`Owners::with_role_source`) to hand
//! the classifier crafted typed values; no production path does.

use crate::classify_cell_owner::{Descriptor, Raised};
use crate::guidellm::Failure;
use crate::typed_wire::Argument;
use crate::wire_text::{wire_text, WireText, WireTextExt as _};
use agent_runtime_support::serde_json::Value;
use role_contract::load::LoadFailure;
use std::ffi::OsStr;
use std::fmt::Debug;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Exception class reported when the role bridge cannot answer: a situation outside the library's profile, a query on
/// the wrong kind of value, a self-referencing value that is materialised.
pub const BRIDGE_ERROR: &str = "RoleContractBridgeError";

/// An exception of the role owner: its Python class name and `str`.
#[derive(Clone, Debug)]
pub struct RoleFailure {
    pub class: &'static str,
    pub message: WireText,
}

impl RoleFailure {
    pub fn new(class: &'static str, message: &str) -> Self {
        RoleFailure {
            class,
            message: wire_text(message),
        }
    }
}

/// The two operations of the owner the classifier asks for. `load_yaml` answers the document, `evaluate_manifest` the
/// result for a document and a topology (with the owner's default `role`).
pub trait RoleSource: Send + Sync + Debug {
    fn load_yaml(&self, path: &WireText) -> Result<Argument, RoleFailure>;
    fn evaluate_manifest(
        &self,
        document: &Argument,
        topology: &str,
    ) -> Result<Argument, RoleFailure>;
}

/// The production source: the `role-contract` library itself.
#[derive(Debug)]
struct FixedRoleContract;

fn bridge(message: &str) -> RoleFailure {
    RoleFailure::new(BRIDGE_ERROR, message)
}

fn errno_class(errno: i32) -> &'static str {
    match errno {
        2 => "FileNotFoundError",
        13 => "PermissionError",
        20 => "NotADirectoryError",
        21 => "IsADirectoryError",
        _ => "OSError",
    }
}

fn failure_of(failure: LoadFailure<PathBuf>, path: &WireText) -> RoleFailure {
    match failure {
        LoadFailure::EmbeddedNull => RoleFailure::new("ValueError", "embedded null byte"),
        LoadFailure::Os { error, .. } => RoleFailure {
            class: errno_class(error.raw_os_error().unwrap_or(0)),
            message: wire_text(&crate::cli::os_error_text(&error, path)),
        },
        LoadFailure::Yaml(error) => RoleFailure::new("YAMLError", &error.to_string()),
    }
}

impl FixedRoleContract {
    fn load(path: &WireText) -> Result<Value, RoleFailure> {
        let bytes = path.os_bytes().map_err(|_| {
            bridge("outside the role-contract profile (path_encoding): the path cannot be encoded for the file system")
        })?;
        role_contract::load::load_yaml_at(Path::new(OsStr::from_bytes(&bytes)))
            .map_err(|failure| failure_of(failure, path))
    }

    fn evaluate(document: &Value, topology: &str) -> Value {
        role_contract::evaluate_manifest(
            document,
            &Value::from(topology),
            &Value::from(role_contract::SUB_ROLE),
        )
        .to_value()
    }
}

/// One step from a value to a value inside it.
#[derive(Clone, Debug)]
enum Step {
    Key(String),
    Index(usize),
}

#[derive(Debug)]
enum RoleDocument {
    Native(Value),
    Fixture(Argument),
}

/// A value inside a document the role library holds: the shared root and the way down to it. Cloning a node clones the
/// pointer and the path, never the document.
#[derive(Clone, Debug)]
pub struct Node {
    root: Arc<RoleDocument>,
    path: Vec<Step>,
}

enum RoleField<'a> {
    Native(&'a Value),
    Fixture(&'a Argument),
}

impl<'a> RoleField<'a> {
    fn key(&self, key: &str) -> Option<Self> {
        match self {
            Self::Native(Value::Object(fields)) => fields.get(key).map(Self::Native),
            Self::Fixture(Argument::Dict(fields)) => fields.iter().find_map(|(field, value)| {
                let same = field
                    .text()
                    .is_some_and(|points| points.iter().copied().eq(key.chars().map(u32::from)));
                same.then(|| Self::Fixture(value.deref()))
            }),
            _ => None,
        }
    }

    fn item(&self, at: usize) -> Option<Self> {
        match self {
            Self::Native(Value::Array(items)) => items.get(at).map(Self::Native),
            Self::Fixture(Argument::List(items) | Argument::Tuple(items)) => {
                items.get(at).map(|item| Self::Fixture(item.deref()))
            }
            _ => None,
        }
    }
}

impl Node {
    fn value(&self) -> Option<RoleField<'_>> {
        let mut current = match &*self.root {
            RoleDocument::Native(value) => RoleField::Native(value),
            RoleDocument::Fixture(value) => RoleField::Fixture(value.deref()),
        };
        for step in &self.path {
            current = match step {
                Step::Key(key) => current.key(key)?,
                Step::Index(at) => current.item(*at)?,
            };
        }
        Some(current)
    }

    fn child(&self, step: Step) -> Node {
        let mut path = self.path.clone();
        path.push(step);
        Node {
            root: self.root.clone(),
            path,
        }
    }
}

fn native_scalar(value: &Value) -> Argument {
    match value {
        Value::Null => Argument::Null,
        Value::Bool(flag) => Argument::Bool(*flag),
        Value::String(text) => Argument::Text(text.chars().map(u32::from).collect()),
        Value::Number(number) => match (number.as_i64(), number.as_u64()) {
            (Some(number), _) => Argument::Integer(number.into()),
            (_, Some(number)) => Argument::Integer(number.into()),
            _ => Argument::Float(number.as_f64().expect("native JSON number")),
        },
        Value::Object(_) | Value::Array(_) => {
            unreachable!("container descriptors retain their path")
        }
    }
}

/// A cycle is rejected when a requested tuple needs the referenced value.
fn check_materializable(value: &Argument) -> Result<(), RoleFailure> {
    match value.deref() {
        Argument::List(items) | Argument::Tuple(items) | Argument::Set(items) => {
            items.iter().try_for_each(check_materializable)
        }
        Argument::Dict(fields) => fields.iter().try_for_each(|(_, value)| check_materializable(value)),
        Argument::Cycle { .. } => Err(bridge(
            "a value that contains itself cannot be materialised (the owner's process held it; this bridge refuses on demand)",
        )),
        _ => Ok(()),
    }
}

/// The descriptor of the value at `node`.
fn describe(node: Node) -> Result<Descriptor, RoleFailure> {
    use RoleField::{Fixture, Native};

    let Some(value) = node.value() else {
        return Err(bridge(
            "a path of the held document no longer leads to a value",
        ));
    };
    let (kind, len) = match value {
        Native(Value::Array(items)) => ("list", items.len()),
        Native(Value::Object(fields)) => ("dict", fields.len()),
        Fixture(Argument::List(items)) => ("list", items.len()),
        Fixture(Argument::Tuple(items)) => ("tuple", items.len()),
        Fixture(Argument::Dict(fields)) => ("dict", fields.len()),
        Native(scalar) => return Ok(Descriptor::Value(native_scalar(scalar))),
        Fixture(scalar) => return Ok(Descriptor::Value(scalar.clone())),
    };
    Ok(Descriptor::Container { kind, len, node })
}

fn root_descriptor(root: &Arc<RoleDocument>) -> Result<Descriptor, RoleFailure> {
    describe(Node {
        root: root.clone(),
        path: Vec::new(),
    })
}

fn failure(failure: RoleFailure) -> Failure {
    Failure::with_message(failure.class, failure.message)
}

/// A loaded role owner: the queries of the original's code against `node_role_contract`. The outer `Err` of a method is
/// a failure of the bridge; the inner `Err` of [`Raised`] is an exception the owner itself raised (class and `str`).
pub struct NativeRole {
    source: Option<Arc<dyn RoleSource>>,
    document: Option<Arc<RoleDocument>>,
}

impl NativeRole {
    pub fn new(source: Arc<dyn RoleSource>) -> Self {
        NativeRole {
            source: Some(source),
            document: None,
        }
    }

    pub(crate) fn fixed() -> Self {
        NativeRole {
            source: None,
            document: None,
        }
    }

    fn raised(
        result: Result<Arc<RoleDocument>, RoleFailure>,
    ) -> Result<Raised<Descriptor>, Failure> {
        match result {
            Ok(root) => root_descriptor(&root).map(Ok).map_err(failure),
            Err(owner) => Ok(Err(failure(owner))),
        }
    }

    /// `contract.load_yaml(manifest_path)`: the document, held as one shared value.
    pub fn load_yaml(&mut self, manifest_path: &WireText) -> Result<Raised<Descriptor>, Failure> {
        let loaded = match &self.source {
            Some(source) => source.load_yaml(manifest_path).map(RoleDocument::Fixture),
            None => FixedRoleContract::load(manifest_path).map(RoleDocument::Native),
        }
        .map(Arc::new);
        if let Ok(root) = &loaded {
            self.document = Some(root.clone());
        }
        Self::raised(loaded)
    }

    /// `contract.evaluate_manifest(doc, topology=topology)` on the document the last `load_yaml` returned.
    pub fn evaluate_manifest(&mut self, topology: &str) -> Result<Raised<Descriptor>, Failure> {
        let Some(document) = self.document.as_deref() else {
            return Err(failure(bridge(
                "evaluate_manifest asked before a document was loaded",
            )));
        };
        let evaluated = match (document, &self.source) {
            (RoleDocument::Native(value), None) => Ok(RoleDocument::Native(
                FixedRoleContract::evaluate(value, topology),
            )),
            (RoleDocument::Fixture(value), Some(source)) => source
                .evaluate_manifest(value, topology)
                .map(RoleDocument::Fixture),
            _ => unreachable!("the role source is fixed for a session"),
        };
        Self::raised(evaluated.map(Arc::new))
    }

    /// `value.get(key)` of a dict the owner holds (`None` when the key is absent).
    pub fn get(&mut self, value: &Descriptor, key: &str) -> Result<Option<Descriptor>, Failure> {
        let Descriptor::Container { node, kind, .. } = value else {
            return Err(failure(bridge(
                "get asked of a value that is not a container",
            )));
        };
        if *kind != "dict" {
            return Err(failure(bridge(&format!(
                "get asked of a {kind}, not a dict"
            ))));
        }
        let Some(dict) = node.value() else {
            return Err(failure(bridge("a held dict is no longer a dict")));
        };
        if dict.key(key).is_none() {
            return Ok(None);
        }
        describe(node.child(Step::Key(key.to_string())))
            .map(Some)
            .map_err(failure)
    }

    /// `for item in value`: a list's or tuple's elements, a dict's keys, as descriptors.
    pub fn items(&mut self, value: &Descriptor) -> Result<Vec<Descriptor>, Failure> {
        let sequence = |node: &Node, count| {
            (0..count)
                .map(|at| describe(node.child(Step::Index(at))).map_err(failure))
                .collect()
        };
        match value {
            Descriptor::Value(scalar) => match scalar.deref() {
                Argument::Text(points) => Ok(points
                    .iter()
                    .map(|&point| Descriptor::Value(Argument::Text(vec![point])))
                    .collect()),
                Argument::Bytes(bytes) => Ok(bytes
                    .iter()
                    .map(|&byte| Descriptor::Value(Argument::Integer(byte.into())))
                    .collect()),
                _ => Err(Failure::new(
                    "TypeError",
                    &format!("'{}' object is not iterable", scalar.type_name()),
                )),
            },
            Descriptor::Container { node, .. } => match node.value() {
                Some(RoleField::Native(Value::Array(items))) => sequence(node, items.len()),
                Some(RoleField::Fixture(Argument::List(items) | Argument::Tuple(items))) => {
                    sequence(node, items.len())
                }
                Some(RoleField::Native(Value::Object(fields))) => Ok(fields
                    .keys()
                    .map(|key| {
                        Descriptor::Value(Argument::Text(key.chars().map(u32::from).collect()))
                    })
                    .collect()),
                Some(RoleField::Fixture(Argument::Dict(fields))) => fields
                    .iter()
                    .map(|(key, _)| {
                        if let Some(text) = key.text() {
                            return Ok(Descriptor::Value(Argument::Text(text.to_vec())));
                        }
                        key.argument()
                            .cloned()
                            .map(Descriptor::Value)
                            .ok_or_else(|| {
                                failure(bridge("a dict key of a kind the document did not keep"))
                            })
                    })
                    .collect(),
                _ => Err(failure(bridge("a held container is no longer a container"))),
            },
        }
    }

    /// Inspect the contents of a role tuple only when its hashability must be checked.
    pub fn materialize_tuple(&self, value: &Descriptor) -> Result<Argument, Failure> {
        let Descriptor::Container {
            kind: "tuple",
            node,
            ..
        } = value
        else {
            return Err(failure(bridge("materialization requested for a non-tuple")));
        };
        let Some(RoleField::Fixture(tuple @ Argument::Tuple(_))) = node.value() else {
            return Err(failure(bridge("a held value is gone")));
        };
        check_materializable(tuple).map_err(failure)?;
        Ok(tuple.clone())
    }
}
