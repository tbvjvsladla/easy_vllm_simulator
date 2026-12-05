//! The controlled run of the simlog writer for the checks: the same library over an owned root, with the original collector's control
//! record. Only with the `fixture` feature; no production program has it.
//!
//! A case is `{id, owner: "simlog_writer", function, args, kwargs, context}`; `context` may hold `yaml_enabled` (a bool: the module's
//! `_yaml` is `None` when it is `false`). `@CASE@` in a text is the root. The writes are the real ones (the process's working directory
//! and umask apply); the record's `trace` lists, in order, every `makedirs`, file open, failing write, close and error the library made.
//! Nothing here writes or compares anything: it is the library's own call.

use crate::error::{Error, ErrorKind};
use crate::escalation::Raised;
use crate::operation_record::{self, string, Members, ObjectFields};
use crate::pyexpr::Res;
use crate::simlog::{call, profile_value, Function, Host, MODULE};
use crate::simlog_api::exception_fields;
use agent_runtime_support::json::wire::Record;
use std::path::Path;

fn rebase(value: &Record, root: &Path) -> Record {
    crate::operation_record::rebase_records(value, &[("@CASE@", root.as_os_str())])
}

fn spec_error(message: &str) -> Error {
    Error::new(ErrorKind::FixtureSpec, message)
}

/// A case read from its JSON text.
pub struct Case {
    pub id: Record,
    function: String,
    args: Vec<Record>,
    kwargs: Members,
    yaml_enabled: bool,
}

impl Case {
    pub fn parse(text: &[u8]) -> Res<Case> {
        let Record::Object(members) = operation_record::parse_bytes(text)
            .map_err(|error| spec_error(&format!("the spec is not JSON: {}", error.message())))?
        else {
            return Err(spec_error("the spec is not an object"));
        };
        if !matches!(members.field("owner"), Some(Record::String(owner)) if owner.as_str() == Some(MODULE))
        {
            return Err(spec_error("the owner is simlog_writer"));
        }
        let list = |key: &str| match members.field(key) {
            Some(Record::Array(items)) => items.clone(),
            _ => Vec::new(),
        };
        let kwargs = match members.field("kwargs") {
            Some(Record::Object(map)) => map.clone(),
            _ => Members::new(),
        };
        let mut yaml_enabled = true;
        if let Some(Record::Object(context)) = members.field("context") {
            for (key, value) in context.iter() {
                match (key.as_str(), value) {
                    (Some("yaml_enabled"), Record::Bool(flag)) => yaml_enabled = *flag,
                    _ => return Err(spec_error("the context holds yaml_enabled (a bool) only")),
                }
            }
        }
        Ok(Case {
            id: members.field("id").cloned().unwrap_or(Record::Null),
            function: match members.field("function") {
                Some(Record::String(name)) => ((name).clone().into_owned()).to_string(),
                _ => return Err(spec_error("the spec names no function")),
            },
            args: list("args"),
            kwargs,
            yaml_enabled,
        })
    }
}

fn event(name: &str, fields: Vec<(&str, Record)>) -> Record {
    let mut row = Members::new();
    row.set("event", string(name));
    for (key, value) in fields {
        row.set(key, value);
    }
    Record::Object(row)
}

/// The recording host of one run.
struct Recorder {
    trace: Vec<Record>,
}

impl Host for Recorder {
    fn enabled(&self) -> bool {
        true
    }

    fn record(&mut self, name: &str, fields: Vec<(&str, Record)>) {
        self.trace.push(event(name, fields));
    }
}

/// Runs one case in `root`: the control record in the original collector's format.
pub fn run_case(case: &Case, root: &Path) -> Record {
    let mut row = Members::new();
    row.set("id", case.id.clone());
    row.set("owner", string(MODULE));
    let before = profile_value(case.yaml_enabled);
    let Record::Array(args) = rebase(&Record::Array(case.args.clone()), root) else {
        unreachable!("a list stays a list")
    };
    let Record::Object(kwargs) = rebase(&Record::Object(case.kwargs.clone()), root) else {
        unreachable!("a dict stays a dict")
    };
    let mut recorder = Recorder { trace: Vec::new() };
    let function = Function::named(&case.function).ok_or_else(|| {
        crate::simlog::Thrown::plain(Raised::plain(
            "AttributeError",
            &format!(
                "module '{MODULE}' has no attribute {}",
                agent_runtime_support::repr_text::exact::repr_str(&case.function)
            ),
        ))
    });
    let outcome = function
        .and_then(|function| call(function, &mut recorder, case.yaml_enabled, &args, &kwargs));
    match outcome {
        Ok(value) => {
            row.set("kind", string("value"));
            row.set("value", value);
        }
        Err(failure) => {
            for (name, value) in exception_fields(&failure) {
                row.set(name, value);
            }
        }
    }
    row.set("trace", Record::Array(recorder.trace));
    row.set("globals_before", before);
    row.set("globals_after", profile_value(case.yaml_enabled));
    row.set("stdout", string(""));
    row.set("stderr", string(""));
    row.set("args_after", Record::Array(args));
    row.set("kwargs_after", Record::Object(kwargs));
    Record::Object(row)
}
