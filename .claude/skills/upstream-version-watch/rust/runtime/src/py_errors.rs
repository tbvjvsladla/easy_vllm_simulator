//! Small constructors for the Python exceptions the `regen_requirements` owner raises or lets through, in the public shape of the saved originals
//! ([`PyException`]: class, module, `str()`, `args`, captured attributes, link), and the filename-aware mapping of an operating-system error to the
//! `OSError` subclass CPython picks for its `errno`.
//!
//! The errno table is the one of `OSError.__new__` on Linux (`errnomap`): the subclass depends on the number only, `strerror` is the C library's text,
//! and the file name travels as the `filename` attribute (it is not an element of `args`), as the saved `FileNotFoundError`/`IsADirectoryError` show.

use recipe_runtime::error::Error as OperationError;
use recipe_runtime::error::ErrorKind;

use crate::http_direct::failure::ErrorValue;
use crate::http_direct::{Link, PyException};
use crate::tagged::Argument;

/// An exception of `module` raised with only a message: `args == (message,)`, no captured attributes.
pub fn with_message(kind: ErrorKind, module: &'static str, message: &str) -> PyException {
    message_exception(kind, module, message)
}

fn message_exception(kind: ErrorKind, module: &'static str, message: &str) -> PyException {
    PyException {
        kind,
        module,
        message: message.to_owned(),
        args: vec![ErrorValue::text(message)],
        attributes: Vec::new(),
        http_headers: None,
        link: None,
    }
}

pub(crate) fn builtin_failure(failure: OperationError) -> PyException {
    message_exception(failure.kind(), "builtins", &failure.message())
}

/// The requirements and classifier wires historically project binding messages through UTF-8.
pub(crate) fn utf8_binding_error(failure: OperationError) -> PyException {
    let message = failure.wire_message();
    builtin(failure.kind(), message.as_str().unwrap_or_default())
}

/// A builtin exception raised with only a message.
pub fn builtin(kind: ErrorKind, message: &str) -> PyException {
    with_message(kind, "builtins", message)
}

/// `AttributeError("'T' object has no attribute 'name'")` with its `name` and `obj` attributes.
pub fn attribute_error(owner: &Argument, name: &str) -> PyException {
    let mut error = builtin(
        ErrorKind::Attribute,
        &format!(
            "'{}' object has no attribute '{name}'",
            owner.peel().type_name()
        ),
    );
    error.attributes = vec![
        ("name", ErrorValue::text(name)),
        ("obj", ErrorValue::Plain(owner.clone())),
    ];
    error
}

/// `TypeError("argument of type 'T' is not iterable")`: `"x" in value` for a value without `__contains__` or `__iter__`.
pub fn not_a_container(value: &Argument) -> PyException {
    builtin(
        ErrorKind::Type,
        &format!(
            "argument of type '{}' is not iterable",
            value.peel().type_name()
        ),
    )
}

/// `TypeError("'T' object is not iterable")`: `for x in value`.
pub fn not_iterable(value: &Argument) -> PyException {
    builtin(
        ErrorKind::Type,
        &format!("'{}' object is not iterable", value.peel().type_name()),
    )
}

/// The `OSError` subclass and spelling CPython gives an operating-system error number (Linux).
pub(crate) fn os_kind(errno: i32) -> ErrorKind {
    match errno {
        1 | 13 => ErrorKind::PermissionDenied,
        2 => ErrorKind::FileNotFound,
        3 => ErrorKind::ProcessLookup,
        4 => ErrorKind::Interrupted,
        10 => ErrorKind::ChildProcess,
        11 | 114 | 115 => ErrorKind::WouldBlock,
        17 => ErrorKind::FileExists,
        20 => ErrorKind::NotDirectory,
        21 => ErrorKind::IsDirectory,
        32 | 108 => ErrorKind::BrokenPipe,
        103 => ErrorKind::ConnectionAborted,
        104 => ErrorKind::ConnectionReset,
        110 => ErrorKind::Timeout,
        111 => ErrorKind::ConnectionRefused,
        _ => ErrorKind::Io,
    }
}

/// The C library's text for `errno` (`strerror`), as `std` reports it without its own ` (os error N)` suffix.
pub fn strerror(errno: i32) -> String {
    let shown = std::io::Error::from_raw_os_error(errno).to_string();
    shown
        .split(" (os error")
        .next()
        .unwrap_or(&shown)
        .to_string()
}

/// The `OSError` of an operating-system failure on the file `filename`: subclass by errno, `args == (errno, strerror)`, `filename` attribute, message
/// `[Errno N] strerror: 'filename'`. `None` when the failure carries no errno (this component then refuses by name instead of inventing one).
pub fn os_error_with_filename(
    error: &std::io::Error,
    filename: &std::path::Path,
) -> Option<PyException> {
    let errno = error.raw_os_error()?;
    let text = strerror(errno);
    let message = format!("[Errno {errno}] {text}: {}", path_repr(filename));
    Some(PyException {
        kind: os_kind(errno),
        module: "builtins",
        message: (&message).to_owned(),
        args: vec![ErrorValue::integer(errno), ErrorValue::text(&text)],
        attributes: vec![
            ("errno", ErrorValue::integer(errno)),
            ("strerror", ErrorValue::text(&text)),
            (
                "filename",
                ErrorValue::Json(crate::gate_cli::path_record(filename)),
            ),
            ("filename2", ErrorValue::null()),
        ],
        http_headers: None,
        link: None,
    })
}

/// The same exception for a failure that names no file (a stream or a directory handle): no `filename`, message `[Errno N] strerror`.
pub fn os_error_without_filename(error: &std::io::Error) -> Option<PyException> {
    let errno = error.raw_os_error()?;
    let text = strerror(errno);
    let message = format!("[Errno {errno}] {text}");
    Some(PyException {
        kind: os_kind(errno),
        module: "builtins",
        message: (&message).to_owned(),
        args: vec![ErrorValue::integer(errno), ErrorValue::text(&text)],
        attributes: vec![
            ("errno", ErrorValue::integer(errno)),
            ("strerror", ErrorValue::text(&text)),
            ("filename", ErrorValue::null()),
            ("filename2", ErrorValue::null()),
        ],
        http_headers: None,
        link: None,
    })
}

/// `exception` raised while `context` was being handled (its `__context__`).
pub fn during(exception: PyException, context: PyException) -> PyException {
    PyException {
        link: Some(Link::Context(Box::new(context))),
        ..exception
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_subclass_follows_the_errno_and_the_file_name_is_an_attribute_not_an_argument() {
        let missing = std::io::Error::from_raw_os_error(2);
        let error = os_error_with_filename(&missing, std::path::Path::new("a/b.txt")).unwrap();
        assert_eq!(error.class(), "FileNotFoundError");
        assert_eq!(
            error.message.to_owned(),
            "[Errno 2] No such file or directory: 'a/b.txt'"
        );
        assert_eq!(error.args.len(), 2);
        let directory = std::io::Error::from_raw_os_error(21);
        assert_eq!(
            os_error_with_filename(&directory, std::path::Path::new("d"))
                .unwrap()
                .class(),
            "IsADirectoryError"
        );
        let denied = std::io::Error::from_raw_os_error(13);
        assert_eq!(
            os_error_with_filename(&denied, std::path::Path::new("d"))
                .unwrap()
                .class(),
            "PermissionError"
        );
        let loop_ = std::io::Error::from_raw_os_error(40);
        assert_eq!(
            os_error_with_filename(&loop_, std::path::Path::new("d"))
                .unwrap()
                .class(),
            "OSError"
        );
        assert!(os_error_with_filename(
            &std::io::Error::other("no errno"),
            std::path::Path::new("d")
        )
        .is_none());
    }

    #[test]
    fn container_and_iteration_errors_name_the_python_type() {
        assert_eq!(
            not_a_container(&Argument::int(3)).message.to_owned(),
            "argument of type 'int' is not iterable"
        );
        assert_eq!(
            not_iterable(&Argument::None).message.to_owned(),
            "'NoneType' object is not iterable"
        );
        let error = attribute_error(&Argument::List(Vec::new()), "split");
        assert_eq!(
            error.message.to_owned(),
            "'list' object has no attribute 'split'"
        );
        assert_eq!(error.attributes.len(), 2);
    }
}

pub(crate) fn path_repr(path: &std::path::Path) -> String {
    use agent_runtime_support::{encoding::surrogateescaped, repr_text::exact::repr_code_points};
    use std::os::unix::ffi::OsStrExt;
    repr_code_points(surrogateescaped(path.as_os_str().as_bytes()), 0)
}

pub(crate) fn path_failure(error: &std::io::Error, path: &std::path::Path) -> OperationError {
    let failure = recipe_runtime::model_files::os_failure(error, None);
    OperationError::new(
        failure.kind(),
        format!("{}: {}", failure.message(), path_repr(path)),
    )
}
