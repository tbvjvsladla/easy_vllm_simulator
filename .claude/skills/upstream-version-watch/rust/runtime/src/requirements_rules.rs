//! The requirement filter of `regen_requirements` over typed values, and `_metadata_fields`: the distribution identity of a METADATA header.
//!
//! The filter itself is [`crate::ceiling_ledger::filter`] (PEP 508 names, base-provided drop, marker handling and the per-entry ceiling judgment
//! against the tracked ledger). This module keeps what the service needs around it: the typed elements of a `reqs` argument fail with the exceptions
//! CPython raises for that type at the element where they happen, and a version that is not text is a `TypeError`.

use crate::ceiling_ledger::{filter, Filtered, Ledger};
use crate::http_direct::PyException;
use crate::py_errors::{attribute_error, builtin, not_a_container, not_iterable};
use crate::tagged::{Argument, SpecialKind};
use recipe_runtime::error::ErrorKind;

pub use crate::ceiling_ledger::BASE_PROVIDED;

/// The `RuntimeError` text of an unusable METADATA identity.
pub const IDENTITY_FAILURE: &str = "vLLM METADATA Name/Version missing, malformed or ambiguous";

pub(crate) struct Metadata {
    pub(crate) requirements: Vec<String>,
    pub(crate) version: String,
}

impl Metadata {
    pub(crate) fn into_pair(self) -> (Vec<String>, String) {
        (self.requirements, self.version)
    }
}

fn trim(text: &str) -> &str {
    text.trim()
}

/// The elements `for r in reqs` yields. A `str` yields its characters, a `dict` its keys, a `set` its members in the order the caller observed,
/// `bytes` its integers; a value that is not iterable fails as the loop would.
fn elements(reqs: &Argument) -> Result<Vec<Argument>, Box<PyException>> {
    match reqs.peel() {
        Argument::List(items) | Argument::Tuple(items) => Ok(items.clone()),
        Argument::Dict(members) => Ok(members
            .iter()
            .map(|(key, _)| Argument::Str(key.clone()))
            .collect()),
        Argument::Str(text) => Ok(text
            .code_points()
            .map(|code| {
                Argument::Str(agent_runtime_support::json::wire::Text::from_code_points(
                    vec![code],
                ))
            })
            .collect()),
        Argument::Bytes(bytes) => Ok(bytes.iter().map(|&byte| Argument::int(byte)).collect()),
        Argument::Special(opaque) => match &opaque.typed {
            SpecialKind::Set(members) => Ok(members.clone()),
            _ => Err(Box::new(not_iterable(reqs))),
        },
        _ => Err(Box::new(not_iterable(reqs))),
    }
}

/// The text of one element, or the exception `";" in r` / `r.split(";")` raise for it.
fn element_text(element: &Argument) -> Result<String, Box<PyException>> {
    match element.peel() {
        Argument::Str(text) => text
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| Box::new(builtin(ErrorKind::Value, "requirement must be UTF-8"))),
        Argument::Bytes(_) => Err(Box::new(builtin(
            ErrorKind::Type,
            "a bytes-like object is required, not 'str'",
        ))),
        // a container answers `";" in r`, and then has no `split`
        Argument::List(_) | Argument::Tuple(_) | Argument::Dict(_) => {
            Err(Box::new(attribute_error(element, "split")))
        }
        Argument::Special(opaque) if matches!(opaque.typed, SpecialKind::Set(_)) => {
            Err(Box::new(attribute_error(element, "split")))
        }
        other => Err(Box::new(not_a_container(other))),
    }
}

/// `parse_requires(reqs, version)` for any typed arguments, judged against `ledger`: the elements must be text, the version a text that is a PEP 440
/// version; an unreadable upstream line for a ledger package is a `ValueError` (fail closed).
pub fn parse_requires(
    reqs: &Argument,
    version: &Argument,
    ledger: &Ledger,
) -> Result<Filtered, Box<PyException>> {
    let mut texts = Vec::new();
    for element in elements(reqs)? {
        texts.push(element_text(&element)?);
    }
    let version = match version.peel() {
        Argument::Str(text) => text
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| Box::new(builtin(ErrorKind::Value, "version must be UTF-8")))?,
        other => {
            return Err(Box::new(builtin(
                ErrorKind::Type,
                &format!(
                    "version must be the vLLM version text, not '{}'",
                    other.type_name()
                ),
            )))
        }
    };
    filter(&texts, &version, ledger).map_err(|message| Box::new(builtin(ErrorKind::Value, &message)))
}

/// `re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9.!+_-]*", text)`.
fn is_version_text(text: &str) -> bool {
    match text.as_bytes().split_first() {
        Some((&first, rest)) => {
            first.is_ascii_alphanumeric()
                && rest
                    .iter()
                    .all(|byte| byte.is_ascii_alphanumeric() || b".!+_-".contains(byte))
        }
        None => false,
    }
}

/// The distribution identity of `_metadata_fields`: exactly one `Name` that is `vllm` after `strip().lower()`, exactly one `Version` of the ASCII
/// grammar after `strip()`; the `Requires-Dist` values are returned in header order. Never inferred from a file or URL name.
pub(crate) fn read_metadata_fields(
    names: &[String],
    versions: &[String],
    requirements: Vec<String>,
) -> Result<Metadata, Box<PyException>> {
    if let ([name], [version]) = (names, versions) {
        let version = trim(version);
        if trim(name).to_lowercase() == "vllm" && is_version_text(version) {
            return Ok(Metadata {
                requirements,
                version: version.to_owned(),
            });
        }
    }
    Err(Box::new(builtin(ErrorKind::Runtime, IDENTITY_FAILURE)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_runtime_support::serde_json::json;
    use std::path::Path;

    fn ledger() -> Ledger {
        Ledger::from_value(
            Path::new("fixture.json"),
            &json!({"schema_version": 1, "ceilings": [
                {"package": "fastapi", "ceiling": "<0.137.0", "applies_vllm": ">=0", "evidence": "e", "status": "active"}
            ]}),
        )
        .unwrap()
    }

    #[test]
    fn typed_arguments_fail_as_the_interpreter_does_at_the_element_that_fails() {
        let ledger = ledger();
        let version = Argument::str("0.34.0");
        let none = parse_requires(&Argument::None, &version, &ledger).unwrap_err();
        assert_eq!(none.message.to_owned(), "'NoneType' object is not iterable");
        let integer_element = Argument::List(vec![Argument::str("a"), Argument::int(3)]);
        let error = parse_requires(&integer_element, &version, &ledger).unwrap_err();
        assert_eq!(
            error.message.to_owned(),
            "argument of type 'int' is not iterable"
        );
        let bytes_element = Argument::List(vec![Argument::Bytes(b"a".to_vec())]);
        let error = parse_requires(&bytes_element, &version, &ledger).unwrap_err();
        assert_eq!(
            error.message.to_owned(),
            "a bytes-like object is required, not 'str'"
        );
        let list_element = Argument::List(vec![Argument::List(Vec::new())]);
        let error = parse_requires(&list_element, &version, &ledger).unwrap_err();
        assert_eq!(
            (error.class(), error.message.to_owned().as_str()),
            ("AttributeError", "'list' object has no attribute 'split'")
        );
        // a string iterates its characters
        let parsed = parse_requires(&Argument::str("ab"), &version, &ledger).unwrap();
        assert_eq!(parsed.lines, ["a", "b"]);
    }

    #[test]
    fn the_version_must_be_a_version_text() {
        let ledger = ledger();
        let reqs = Argument::List(vec![Argument::str("fastapi>=0.1")]);
        let error = parse_requires(&reqs, &Argument::None, &ledger).unwrap_err();
        assert_eq!(error.class(), "TypeError");
        let error = parse_requires(&reqs, &Argument::str("bad version"), &ledger).unwrap_err();
        assert_eq!(error.class(), "ValueError");
        let parsed = parse_requires(&reqs, &Argument::str("0.34.0"), &ledger).unwrap();
        assert_eq!(parsed.lines, ["fastapi>=0.1,<0.137.0"]);
    }

    #[test]
    fn identity_needs_one_name_one_ascii_version_and_keeps_the_header_order() {
        let strings = |items: &[&str]| items.iter().copied().map(str::to_owned).collect::<Vec<_>>();
        let ok = read_metadata_fields(
            &strings(&[" VLLM "]),
            &strings(&[" 0.32.0+cu130 "]),
            strings(&["b", "a"]),
        )
        .unwrap()
        .into_pair();
        assert_eq!(
            ok,
            (
                vec!["b".to_string(), "a".to_string()],
                "0.32.0+cu130".to_string()
            )
        );
        for (names, versions) in [
            (vec![], vec!["0.32.0"]),
            (vec!["vllm", "vllm"], vec!["0.32.0"]),
            (vec!["other"], vec!["0.32.0"]),
            (vec!["vllm"], vec![]),
            (vec!["vllm"], vec!["0.32.0", "0.31.0"]),
            (vec!["vllm"], vec!["bad version"]),
            (vec!["vllm"], vec!["+1"]),
            (vec!["vllm"], vec![""]),
        ] {
            let error = read_metadata_fields(&strings(&names), &strings(&versions), Vec::new())
                .err()
                .expect("invalid metadata identity");
            assert_eq!(error.message.to_owned(), IDENTITY_FAILURE);
        }
    }
}
