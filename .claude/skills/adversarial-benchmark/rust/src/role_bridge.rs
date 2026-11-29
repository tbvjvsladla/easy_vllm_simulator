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

use crate::campaign_record::CampaignField;
use crate::classify_cell_owner::{Descriptor, Raised};
use crate::guidellm::Failure;
use agent_runtime_support::text::CodePointString as PyStr;
use crate::pyvalue::{DictKey, Opaque, PyDict, PyValue};
use agent_runtime_support::text::CodePointString as QStr;
use agent_runtime_support::pyvalue::PyValue as QValue;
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
    pub message: PyStr,
}

impl RoleFailure {
    pub fn new(class: &'static str, message: &str) -> Self {
        RoleFailure {
            class,
            message: PyStr::new(message),
        }
    }
}

/// The two operations of the owner the classifier asks for. `load_yaml` answers the document, `evaluate_manifest` the
/// result for a document and a topology (with the owner's default `role`).
pub trait RoleSource: Send + Sync + Debug {
    fn load_yaml(&self, path: &PyStr) -> Result<QValue, RoleFailure>;
    fn evaluate_manifest(&self, document: &QValue, topology: &str) -> Result<QValue, RoleFailure>;
}

/// The production source: the `role-contract` library itself.
#[derive(Debug)]
pub struct FixedRoleContract;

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

fn failure_of(failure: LoadFailure<PathBuf>, path: &PyStr) -> RoleFailure {
    match failure {
        LoadFailure::EmbeddedNull => RoleFailure::new("ValueError", "embedded null byte"),
        LoadFailure::Os { error, .. } => RoleFailure {
            class: errno_class(error.raw_os_error().unwrap_or(0)),
            message: PyStr::new(&crate::cli::os_error_text(&error, path)),
        },
        LoadFailure::Yaml(error) => RoleFailure::new("YAMLError", &error.to_string()),
    }
}

impl FixedRoleContract {
    fn load(path: &PyStr) -> Result<Value, RoleFailure> {
        let bytes = path.to_surrogateescape_bytes().map_err(|_| {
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

impl RoleSource for FixedRoleContract {
    fn load_yaml(&self, path: &PyStr) -> Result<QValue, RoleFailure> {
        Self::load(path).map(QValue::from)
    }

    fn evaluate_manifest(&self, document: &QValue, topology: &str) -> Result<QValue, RoleFailure> {
        let document = Value::try_from(document).map_err(|error| bridge(&error.to_string()))?;
        Ok(QValue::from(Self::evaluate(&document, topology)))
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
    Fixture(QValue),
}

/// A value inside a document the role library holds: the shared root and the way down to it. Cloning a node clones the
/// pointer and the path, never the document.
#[derive(Clone, Debug)]
pub struct Node {
    root: Arc<RoleDocument>,
    path: Vec<Step>,
}

impl Node {
    fn value(&self) -> Option<CampaignField<'_>> {
        use CampaignField::{Native, Wire};
        let mut current = match &*self.root {
            RoleDocument::Native(value) => Native(value),
            RoleDocument::Fixture(value) => Wire(value.peel()),
        };
        for step in &self.path {
            current = match (step, current) {
                (Step::Key(key), Native(Value::Object(dict))) => Native(dict.get(key)?),
                (Step::Key(key), Wire(QValue::Dict(dict))) => Wire(dict.get(key)?.peel()),
                (Step::Index(at), Native(Value::Array(items))) => Native(items.get(*at)?),
                (Step::Index(at), Wire(QValue::List(items) | QValue::Tuple(items))) => {
                    Wire(items.get(*at)?.peel())
                }
                _ => return None,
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

fn text(value: &QStr) -> PyStr {
    PyStr::from_code_points(value.code_points().to_vec())
}

fn is_cycle_marker(opaque: &Opaque) -> bool {
    matches!(
        (opaque.type_name, opaque.repr.as_str()),
        ("list", "[...]") | ("dict", "{...}")
    )
}

fn opaque(value: &Opaque) -> PyValue {
    // One nominal value type since plan_26111708 A2: the library value is this crate's value, kept whole.
    PyValue::Opaque(value.clone())
}

/// A scalar of the library's value family as this crate's value (containers are handles, never passed here).
fn scalar(value: &QValue) -> PyValue {
    match value.peel() {
        QValue::None => PyValue::None,
        QValue::Bool(flag) => PyValue::Bool(*flag),
        QValue::Int(number) => PyValue::Int(number.clone()),
        QValue::Float(number) => PyValue::Float(*number),
        QValue::Str(string) => PyValue::Str(text(string)),
        QValue::Bytes(bytes) => PyValue::Bytes(bytes.clone()),
        QValue::Opaque(inner) => opaque(inner),
        // containers are described, not converted; an empty stand-in only keeps the function total
        QValue::List(_) => PyValue::List(Vec::new()),
        QValue::Tuple(_) => PyValue::Tuple(Vec::new()),
        QValue::Dict(_) => PyValue::Dict(PyDict::new()),
        QValue::Shared(inner) => scalar(inner),
    }
}

/// The whole value, for the few places that need its content (a tuple used as a node role). A self-referencing value
/// cannot be materialised and is reported on demand as a bridge failure.
fn materialize_value(value: &QValue) -> Result<PyValue, RoleFailure> {
    Ok(match value.peel() {
        QValue::List(items) => PyValue::List(
            items
                .iter()
                .map(materialize_value)
                .collect::<Result<_, _>>()?,
        ),
        QValue::Tuple(items) => PyValue::Tuple(
            items
                .iter()
                .map(materialize_value)
                .collect::<Result<_, _>>()?,
        ),
        QValue::Dict(dict) => {
            let mut out = PyDict::new();
            for (other, key, item) in dict.keyed_entries() {
                let item = materialize_value(item)?;
                match other {
                    None => out.insert(text(key), item),
                    Some(other) => out.insert_key(
                        DictKey::Other(other.clone()),
                        item,
                    ),
                }
            }
            PyValue::Dict(out)
        }
        QValue::Opaque(inner) if is_cycle_marker(inner) => {
            return Err(bridge(
                "a value that contains itself cannot be materialised (the owner's process held it; this bridge refuses on demand)",
            ))
        }
        other => scalar(other),
    })
}

/// The descriptor of the value at `node`.
fn describe(node: Node) -> Result<Descriptor, RoleFailure> {
    use CampaignField::{Native, Wire};
    let Some(value) = node.value() else {
        return Err(bridge(
            "a path of the held document no longer leads to a value",
        ));
    };
    let (kind, len) = match value {
        Native(Value::Array(items)) => ("list", items.len()),
        Native(Value::Object(dict)) => ("dict", dict.len()),
        Wire(QValue::List(items)) => ("list", items.len()),
        Wire(QValue::Tuple(items)) => ("tuple", items.len()),
        Wire(QValue::Dict(dict)) => ("dict", dict.len()),
        CampaignField::Open(_) | Native(_) => return Ok(Descriptor::Value(value.to_wire())),
        Wire(value) => return Ok(Descriptor::Value(scalar(value))),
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
    pub fn load_yaml(&mut self, manifest_path: &PyStr) -> Result<Raised<Descriptor>, Failure> {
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
        let Some(dict) = node.value().filter(|value| value.is_object()) else {
            return Err(failure(bridge("a held dict is no longer a dict")));
        };
        if dict.get(key).is_none() {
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
            Descriptor::Value(scalar) => crate::pydyn::iterate(scalar)
                .map(|items| items.into_iter().map(Descriptor::Value).collect()),
            Descriptor::Container { node, .. } => match node.value() {
                Some(CampaignField::Native(Value::Array(items))) => sequence(node, items.len()),
                Some(CampaignField::Wire(QValue::List(items) | QValue::Tuple(items))) => {
                    sequence(node, items.len())
                }
                Some(CampaignField::Native(Value::Object(dict))) => Ok(dict
                    .keys()
                    .map(|key| Descriptor::Value(PyValue::str(key)))
                    .collect()),
                Some(CampaignField::Wire(QValue::Dict(dict))) => dict
                    .keyed_entries()
                    .map(|(other, key, _)| match other {
                        None => Ok(Descriptor::Value(PyValue::Str(text(key)))),
                        Some(other) => match other.value.as_deref() {
                            Some(held) => Ok(Descriptor::Value(scalar(held))),
                            None => Err(failure(bridge(
                                "a dict key of a kind the document did not keep",
                            ))),
                        },
                    })
                    .collect(),
                _ => Err(failure(bridge("a held container is no longer a container"))),
            },
        }
    }

    /// The whole value as a [`PyValue`], for the few places that need its content (a tuple used as a node role).
    pub fn materialize(&mut self, value: &Descriptor) -> Result<PyValue, Failure> {
        match value {
            Descriptor::Value(scalar) => Ok(scalar.clone()),
            Descriptor::Container { node, .. } => {
                let Some(held) = node.value() else {
                    return Err(failure(bridge("a held value is gone")));
                };
                match held {
                    CampaignField::Native(_) | CampaignField::Open(_) => Ok(held.to_wire()),
                    CampaignField::Wire(value) => materialize_value(value).map_err(failure),
                }
            }
        }
    }
}
