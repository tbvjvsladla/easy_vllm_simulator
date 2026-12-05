//! `norm_prefix(v)` and `pick_bound(versions, newest)` of `resolve_torch_pin.py` (stage A of that module; `fetch` and `main` are not ported).
//!
//! Each function is ONE business function that returns the typed result of the call: the Python return value and, in the same evaluation,
//! its **origin** in the call's argument graph (the path of the original input node that the returned object is, or none for a new value).
//! The JSON service and the benchmark both run exactly these functions.
//!
//! * `norm_prefix`: `Version(v)` is built (every field, in the original's order, so a digit-limit `ValueError` of any field is raised before the
//!   release is read); `InvalidVersion` alone is caught and gives back the ORIGINAL `v`; everything else (`TypeError` for a non-text, `ValueError`)
//!   propagates. The result is the whole release tuple joined with `.` (no padding, no truncation, leading zeros gone).
//! * `pick_bound`: a falsy `versions` is `None`; otherwise `sorted(versions, key=Version)` consumes the iterable, then builds the keys in order (the
//!   first `InvalidVersion` ends it and gives `versions[0]` of the original container, anything else propagates), sorts them stably in PEP 440 order and
//!   returns the RAW original element at the end (`newest` true) or the start of that order.

use agent_runtime_support::json::wire::Text;
use recipe_runtime::error::{Error as OperationError, ErrorKind};

use crate::dto_decode::bind_required;
use crate::pep440::{Refusal, Version};
use crate::tagged::{Argument, ArgumentMap, SpecialKind as PyTyped};

use agent_runtime_support::json::call::{required, Param, Signature, Source};
use agent_runtime_support::json::wire::Record;
use recipe_runtime::operation_record::{integer, string};
use std::borrow::Cow;

pub const MODULE: &str = "resolve_torch_pin";

/// One step of a path in the argument graph: `("args", None)`, `("kwargs", None)`, `("item", Some(i))`, `("key", Some(i))`, `("value", Some(i))`,
/// `("set_item", Some(i))`.
pub type Step = (&'static str, Option<usize>);

/// The path of an input node (`ABI.md`, `input_ref`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Origin(pub Vec<Step>);

impl Origin {
    fn with(&self, kind: &'static str, index: usize) -> Origin {
        let mut steps = self.0.clone();
        steps.push((kind, Some(index)));
        Origin(steps)
    }

    /// The path as the saved originals write it: a list of steps, each a list (`["item", 0]`).
    pub fn to_record(&self) -> Record {
        Record::Array(
            self.0
                .iter()
                .map(|(kind, index)| {
                    let mut step = vec![string(kind)];
                    if let Some(index) = index {
                        step.push(integer(*index));
                    }
                    Record::Array(step)
                })
                .collect(),
        )
    }
}

/// The typed result of a call.
#[derive(Clone, Debug)]
pub struct Returned {
    pub value: Argument,
    pub origin: Option<Origin>,
}

/// One exception of a chain: the class, its module, `str(exception)` and its constructor arguments.
#[derive(Clone, Debug)]
pub struct Row {
    pub kind: ErrorKind,
    pub module: String,
    pub message: String,
    pub args: Vec<Argument>,
}

/// An exception with its context chain, top exception first (every row but the last has the next one as its implicit `__context__`).
#[derive(Clone, Debug)]
pub struct Raised {
    pub rows: Vec<Row>,
}

impl Raised {
    fn builtin_text(kind: ErrorKind, message: String) -> Row {
        Row {
            kind,
            module: "builtins".to_string(),
            args: vec![Argument::str(&message)],
            message,
        }
    }

    pub fn builtin(kind: ErrorKind, message: &str) -> Raised {
        Raised {
            rows: vec![Raised::builtin_text(kind, message.to_owned())],
        }
    }

    fn from_failure(failure: OperationError) -> Raised {
        Raised {
            rows: vec![Raised::builtin_text(
                failure.kind(),
                failure.message().into_owned(),
            )],
        }
    }

    fn in_context_of(mut self, context: Row) -> Raised {
        self.rows.push(context);
        self
    }
}

fn invalid_version(text: &[u32]) -> Row {
    let mut message: Vec<u32> = "Invalid version: '".chars().map(u32::from).collect();
    message.extend_from_slice(text);
    message.push(u32::from('\''));
    let message = Text::from_code_points(message).to_string();
    Row {
        kind: ErrorKind::InvalidVersion,
        module: "packaging.version".to_string(),
        args: vec![Argument::str(&message)],
        message,
    }
}

const V: &[Param] = &[required("v")];
const VERSIONS_NEWEST: &[Param] = &[required("versions"), required("newest")];
static NORM_PREFIX: Signature = Signature {
    name: "norm_prefix",
    params: V,
    rest: false,
};
static PICK_BOUND: Signature = Signature {
    name: "pick_bound",
    params: VERSIONS_NEWEST,
    rest: false,
};

impl From<Source> for Origin {
    fn from(source: Source) -> Self {
        match source {
            Source::Positional(index) => Self(vec![("args", None), ("item", Some(index))]),
            Source::Keyword(index) => Self(vec![("kwargs", None), ("value", Some(index))]),
            Source::Default => unreachable!("required argument has no default"),
        }
    }
}

/// `Version(value)` for any Python value.
/// `None` is `InvalidVersion`.
fn version_points(points: &[u32]) -> Result<Option<Version>, Raised> {
    match Version::parse(points) {
        Ok(version) => Ok(Some(version)),
        Err(Refusal::Invalid) => Ok(None),
        Err(Refusal::Thrown(thrown)) => Err(Raised::builtin(
            thrown
                .raised
                .kind()
                .expect("PEP 440 conversion has an error kind"),
            thrown.raised.message.as_str().unwrap_or_default(),
        )),
    }
}

fn version_of(value: &Argument) -> Result<Option<Version>, Raised> {
    match value.peel() {
        Argument::Str(text) => version_points(&text.code_points().collect::<Vec<_>>()),
        Argument::Bytes(_) => Err(Raised::builtin(
            ErrorKind::Type,
            "cannot use a string pattern on a bytes-like object",
        )),
        other => Err(Raised::builtin(
            ErrorKind::Type,
            &format!(
                "expected string or bytes-like object, got '{}'",
                other.type_name()
            ),
        )),
    }
}

/// The normalized release for the CLI's string input, or the original invalid string.
pub(crate) fn prefix_text(text: &str) -> Result<String, Raised> {
    Ok(
        match version_points(&text.chars().map(u32::from).collect::<Vec<_>>())? {
            Some(version) => version.release_text(),
            None => text.to_owned(),
        },
    )
}

/// `norm_prefix(v)`.
pub fn norm_prefix(args: &[Argument], kwargs: &ArgumentMap) -> Result<Returned, Raised> {
    let [(v, source)] = bind_required(&NORM_PREFIX, args, kwargs).map_err(Raised::from_failure)?;
    match version_of(v)? {
        Some(version) => Ok(Returned {
            value: Argument::str(&version.release_text()),
            origin: None,
        }),
        None => Ok(Returned {
            value: v.clone(),
            origin: Some(source.into()),
        }),
    }
}

/// One element of the iterated container: the object and the step that reaches it in the graph (none: it is created by the iteration).
struct Element<'a> {
    value: Cow<'a, Argument>,
    step: Option<(&'static str, usize)>,
}

fn not_iterable(value: &Argument) -> Raised {
    Raised::builtin(
        ErrorKind::Type,
        &format!("'{}' object is not iterable", value.type_name()),
    )
}

/// `iter(versions)` consumed: the members in iteration order (a dict gives its keys, a set the order it was observed in).
fn elements(versions: &Argument) -> Result<Vec<Element<'_>>, Raised> {
    Ok(match versions {
        Argument::List(items) | Argument::Tuple(items) => items
            .iter()
            .enumerate()
            .map(|(at, item)| Element {
                value: Cow::Borrowed(item),
                step: Some(("item", at)),
            })
            .collect(),
        Argument::Str(text) => text
            .code_points()
            .map(|point| Element {
                value: Cow::Owned(Argument::Str(Text::from_code_points(vec![point]))),
                step: None,
            })
            .collect(),
        Argument::Bytes(bytes) => bytes
            .iter()
            .map(|&byte| Element {
                value: Cow::Owned(Argument::int(byte)),
                step: None,
            })
            .collect(),
        Argument::Dict(map) => map
            .keyed_entries()
            .enumerate()
            .map(|(at, (other, key, _))| Element {
                value: match other.and_then(|other| other.value.as_deref()) {
                    Some(typed) => Cow::Borrowed(typed),
                    None => Cow::Owned(Argument::Str(key.clone())),
                },
                step: Some(("key", at)),
            })
            .collect(),
        Argument::Special(opaque) => match &opaque.typed {
            PyTyped::Set(items) => items
                .iter()
                .enumerate()
                .map(|(at, item)| Element {
                    value: Cow::Borrowed(item),
                    step: Some(("set_item", at)),
                })
                .collect(),
            _ => return Err(not_iterable(versions)),
        },
        other => return Err(not_iterable(other)),
    })
}

/// `versions[0]` of the original container, as the `except InvalidVersion` branch returns it; `bad` is the text of the failing element.
fn first_of(versions: &Argument, base: &Origin, bad: &Argument) -> Result<Returned, Raised> {
    let text = |value: &Argument| match value.peel() {
        Argument::Str(text) => text.code_points().collect(),
        _ => Vec::new(),
    };
    let context = || invalid_version(&text(bad));
    match versions {
        Argument::List(items) | Argument::Tuple(items) => Ok(Returned {
            value: items[0].clone(),
            origin: Some(base.with("item", 0)),
        }),
        Argument::Str(characters) => Ok(Returned {
            value: Argument::Str(Text::from_code_points(vec![
                characters.code_points().collect::<Vec<_>>()[0],
            ])),
            origin: None,
        }),
        Argument::Bytes(bytes) => Ok(Returned {
            value: Argument::int(bytes[0]),
            origin: None,
        }),
        Argument::Dict(map) => {
            // `versions[0]`: the key `0` (an int, a float or a bool equal to it) gives its VALUE
            let found = map
                .keyed_entries()
                .enumerate()
                .find(|(_, (other, _, _))| other.is_some_and(|other| other.identity == "num:0"));
            match found {
                Some((at, (_, _, value))) => Ok(Returned {
                    value: value.clone(),
                    origin: Some(base.with("value", at)),
                }),
                None => {
                    let mut error = Raised::builtin(ErrorKind::MissingKey, "0");
                    error.rows[0].args = vec![Argument::int(0)];
                    Err(error.in_context_of(context()))
                }
            }
        }
        other => Err(Raised::builtin(
            ErrorKind::Type,
            &format!("'{}' object is not subscriptable", other.type_name()),
        )
        .in_context_of(context())),
    }
}

/// `pick_bound(versions, newest)`.
pub fn pick_bound(args: &[Argument], kwargs: &ArgumentMap) -> Result<Returned, Raised> {
    let [(versions, source), (newest, _)] =
        bind_required(&PICK_BOUND, args, kwargs).map_err(Raised::from_failure)?;
    let versions = versions.peel();
    let base = Origin::from(source);
    if !versions.is_truthy() {
        // `return None`: the singleton. When `versions` IS `None` the returned object is that very argument (the saved originals list it as an alias);
        // other `None` nodes of the graph (a `None` newest, a `None` inside a container) are not reported (see `ABI.md`, scope gaps).
        return Ok(Returned {
            value: Argument::None,
            origin: matches!(versions, Argument::None).then_some(base),
        });
    }
    let items = elements(versions)?;
    let mut keys = Vec::with_capacity(items.len());
    for item in &items {
        match version_of(&item.value)? {
            Some(version) => keys.push(version),
            None => return first_of(versions, &base, &item.value),
        }
    }
    let order = sort_indices(&keys);
    let picked = if newest.is_truthy() {
        order[order.len() - 1]
    } else {
        order[0]
    };
    let element = &items[picked];
    Ok(Returned {
        value: element.value.as_ref().clone(),
        origin: element.step.map(|(kind, at)| base.with(kind, at)),
    })
}

/// Picks from the CLI's string list. An invalid version returns the first input immediately.
pub(crate) fn bound_text(versions: &[String], newest: bool) -> Result<Option<&String>, Raised> {
    let mut keys = Vec::with_capacity(versions.len());
    for text in versions {
        match version_points(&text.chars().map(u32::from).collect::<Vec<_>>())? {
            Some(version) => keys.push(version),
            None => return Ok(versions.first()),
        }
    }
    let order = sort_indices(&keys);
    let index = if newest { order.last() } else { order.first() };
    Ok(index.map(|&index| &versions[index]))
}

fn sort_indices(keys: &[Version]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..keys.len()).collect();
    order.sort_by(|&a, &b| keys[a].order(&keys[b]));
    order
}
