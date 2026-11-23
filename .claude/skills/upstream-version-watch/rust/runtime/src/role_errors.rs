//! The Python exceptions of the node-role owner as the shared exception graph ([`PyException`]) holds them: `ContractViolation(code, message, field)`,
//! the `yaml.*` marked errors with their typed six-field marks, `UnicodeDecodeError`, `OSError` subclasses and the `TypeError`/`ValueError` of the
//! argument types. Built from the library's data ([`role_contract`]); nothing is recovered from message text.

use crate::http_direct::{ErrorValue, PyException};
use crate::py_errors::{builtin, os_error_with_filename};
use agent_runtime_support::pystr::PyStr;
use agent_runtime_support::pyvalue::PyValue;
use agent_runtime_support::yaml::YamlError;
use role_contract::load::LoadFailure;
use role_contract::{ContractViolation, PathJoinError, SourceFrame};

/// The module name a native owner reports for its own classes.
pub const OWNER_MODULE: &str = "node_role_contract";

/// What a library call ended with besides a value: a Python exception (and whether it was raised `from None`), or a named boundary.
pub enum Raised {
    Exception {
        error: Box<PyException>,
        from_none: bool,
        /// The logical source-compatibility traceback (outermost first); `None` when the owner/loader has no mapped chain for this failure.
        frames: Option<Vec<SourceFrame>>,
    },
    OutOfScope {
        boundary: &'static str,
        detail: String,
    },
}

fn exception(error: PyException) -> Raised {
    Raised::Exception {
        error: Box::new(error),
        from_none: false,
        frames: None,
    }
}

fn with_frames(raised: Raised, frames: Option<Vec<SourceFrame>>) -> Raised {
    match raised {
        Raised::Exception {
            error, from_none, ..
        } => Raised::Exception {
            error,
            from_none,
            frames,
        },
        other => other,
    }
}

/// `ContractViolation(code, message, field)`: `args == (message,)`, public attributes `code`, `message`, `field`.
pub fn contract_violation(violation: &ContractViolation) -> PyException {
    PyException {
        class: "ContractViolation",
        module: OWNER_MODULE,
        message: violation.message.clone(),
        args: vec![ErrorValue::Plain(PyValue::Str(violation.message.clone()))],
        attributes: vec![
            ("code", PyValue::str(violation.code).into()),
            ("message", PyValue::Str(violation.message.clone()).into()),
            (
                "field",
                violation.field.map_or(PyValue::None, PyValue::str).into(),
            ),
        ],
        http_headers: None,
        link: None,
    }
}

/// The `TypeError` of `os.path.join`, raised by `_check_arg_types` `from None`.
pub fn path_join_error(error: &PathJoinError) -> Raised {
    Raised::Exception {
        error: Box::new(builtin("TypeError", &error.message())),
        from_none: true,
        frames: Some(error.frames()),
    }
}

/// A failure of `load_yaml`.
pub fn load_failure(failure: LoadFailure) -> Raised {
    let frames = failure.frames();
    with_frames(load_failure_graph(failure), frames)
}

fn load_failure_graph(failure: LoadFailure) -> Raised {
    match failure {
        LoadFailure::NotPathLike(name) => exception(builtin(
            "TypeError",
            &format!("expected str, bytes or os.PathLike object, not {name}"),
        )),
        LoadFailure::EmbeddedNull => exception(builtin("ValueError", "embedded null byte")),
        LoadFailure::Os { error, filename } => match os_error_with_filename(&error, &filename) {
            Some(raised) => exception(raised),
            None => Raised::OutOfScope {
                boundary: "open_failure",
                detail: error.to_string(),
            },
        },
        LoadFailure::Unsupported { boundary, detail } => Raised::OutOfScope { boundary, detail },
        LoadFailure::Yaml(error) => yaml_failure(*error),
    }
}

/// A YAML failure is one `YAMLError` carrying the reader's message with its line and column; the error has no marks and no frames.
fn yaml_failure(error: YamlError) -> Raised {
    let message = PyStr::new(&error.to_string());
    exception(PyException {
        class: "YAMLError",
        module: "yaml",
        args: vec![PyValue::Str(message.clone()).into()],
        message,
        attributes: Vec::new(),
        http_headers: None,
        link: None,
    })
}
