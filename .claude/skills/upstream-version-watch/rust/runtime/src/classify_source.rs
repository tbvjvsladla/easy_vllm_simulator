//! The two public functions of `classify_failure.py` (`load_patterns`, `matched_lines`) over `fancy_regex` and the codec/text pieces of this crate.
//!
//! **`load_patterns(path)`** reads the registry as `open(path, encoding="utf-8")` does (8 KiB chunk decoding, universal newlines, the file's own
//! errno errors, a directory refused at `open`), recognises its three line forms with three `fancy_regex` patterns (the registry is a fixed
//! three-form text, not general YAML), and decodes each signature with `.encode().decode("unicode_escape")` ([`crate::unicode_escape`]). The
//! registry file is read from the file system; nothing about its content is embedded here.
//!
//! **`matched_lines(text, pattern, max_lines=5, max_chars=1000)`** keeps the source's order of operations: compile first, then the subject type check,
//! then the matches, the line bounds around each, `strip`, the de-duplication, the `>= max_lines` test after every candidate and the final
//! `[:max_chars]` slice, each with the exceptions CPython raises for the argument types the source does not guard. A pattern that does not
//! compile, a bytes pattern over bytes and a text with a lone surrogate are refused by name ([`SourceFailure::OutOfScope`]).
//!
//! **Identity.** CPython returns the very caller string in some cases (a full slice, a `strip` that removes nothing, a one-element `join`, a full
//! `[:n]`), and the one shared object for the empty string and for a one-character Latin-1 string. [`Origin`] tracks exactly those rules through the
//! string operations, so the public API can name the caller object a returned string *is*, without comparing values.

use recipe_runtime::error::ErrorKind;

use crate::http_direct::ErrorValue;
use crate::http_direct::PyException;
use crate::py_errors::{builtin, os_error_with_filename};
use crate::shell_json::strip;
use crate::tagged::Argument;
use crate::textfile::{StreamFailure, TextStream};
use crate::unicode_escape::{decode, EscapeFailure, InvalidEscape};
use fancy_regex::Regex;
use num_bigint::BigInt;
use num_traits::{Signed, ToPrimitive};
use std::collections::HashSet;
use std::sync::OnceLock;

/// What a source call ended in other than a value or a Python exception.
#[derive(Debug)]
pub enum SourceFailure {
    Raised(Box<PyException>),
    /// A situation outside the named profile (never an invented Python exception).
    OutOfScope {
        boundary: &'static str,
        detail: String,
    },
}

impl From<Box<PyException>> for SourceFailure {
    fn from(error: Box<PyException>) -> SourceFailure {
        SourceFailure::Raised(error)
    }
}

fn raised(error: PyException) -> SourceFailure {
    SourceFailure::Raised(Box::new(error))
}

fn out_of_scope(boundary: &'static str, detail: impl Into<String>) -> SourceFailure {
    SourceFailure::OutOfScope {
        boundary,
        detail: detail.into(),
    }
}

pub fn type_name(value: &Argument) -> &'static str {
    value.peel().type_name()
}

fn type_error(message: &str) -> SourceFailure {
    raised(builtin(ErrorKind::Type, message))
}

pub fn unicode_decode_exception(
    encoding: &'static str,
    object: &[u8],
    start: usize,
    end: usize,
    reason: &str,
) -> PyException {
    let subject = if end - start == 1 {
        format!("byte 0x{:02x} in position {start}", object[start])
    } else {
        format!("bytes in position {start}-{}", end - 1)
    };
    let message = format!("'{encoding}' codec can't decode {subject}: {reason}");
    PyException {
        kind: ErrorKind::TextDecode,
        module: "builtins",
        message: (&message).to_owned(),
        args: vec![
            ErrorValue::text(encoding),
            ErrorValue::bytes(object.to_vec()),
            ErrorValue::integer(start),
            ErrorValue::integer(end),
            ErrorValue::text(reason),
        ],
        attributes: vec![
            ("reason", ErrorValue::text(reason)),
            ("encoding", ErrorValue::text(encoding)),
            ("object", ErrorValue::bytes(object.to_vec())),
            ("start", ErrorValue::integer(start)),
            ("end", ErrorValue::integer(end)),
        ],
        http_headers: None,
        link: None,
    }
}

// ---------------------------------------------------------------------------------------------------------------------------------
// load_patterns

struct LineForms {
    signature: Regex,
    class: Regex,
    note: Regex,
}

/// The three line forms of the registry, each anchored at the start of the line and compiled once.
fn line_forms() -> &'static LineForms {
    static FORMS: OnceLock<LineForms> = OnceLock::new();
    FORMS.get_or_init(|| {
        let build = |text: &str| {
            Regex::new(text)
                .unwrap_or_else(|error| panic!("the line form {text:?} must compile: {error}"))
        };
        LineForms {
            signature: build(r#"\A\s*-\s*signature:\s*"(.*)"\s*$"#),
            class: build(r"\A\s*class:\s*(\S+)"),
            note: build(r#"\A\s*note:\s*"(.*)"\s*$"#),
        }
    })
}

/// The text of group 1 when the line has the form.
fn form_group<'a>(form: &Regex, line: &'a str) -> Result<Option<&'a str>, SourceFailure> {
    let captures = form
        .captures(line)
        .map_err(|error| out_of_scope("line_form_failure", error.to_string()))?;
    Ok(captures
        .and_then(|found| found.get(1))
        .map(|group| group.as_str()))
}

#[derive(Debug)]
pub struct PatternRecord {
    pub(crate) signature: String,
    pub class: Option<String>,
    pub note: Option<String>,
    note_before_class: bool,
}

impl PatternRecord {
    /// Return the classifier's evidence lines using the normal CLI limits.
    pub fn evidence(&self, text: &str) -> Result<String, SourceFailure> {
        evidence_lines(&compile_text_pattern(&self.signature)?, text)
    }

    pub(crate) fn optional_fields(&self) -> impl Iterator<Item = (&'static str, &str)> {
        // The API observation preserves the first insertion order on repeated assignments.
        let mut fields = [
            ("class", self.class.as_deref()),
            ("note", self.note.as_deref()),
        ];
        if self.note_before_class {
            fields.swap(0, 1);
        }
        fields
            .into_iter()
            .filter_map(|(key, value)| value.map(|value| (key, value)))
    }
}

/// Read the ordered records used by the classifier and the policy predicates.
pub fn load_pattern_records(path: &str) -> Result<Vec<PatternRecord>, SourceFailure> {
    Ok(load_registry(std::path::Path::new(path))?.patterns)
}

#[derive(Debug)]
pub(crate) struct Registry {
    pub patterns: Vec<PatternRecord>,
    /// The first invalid escape whose warning is visible only when run as `__main__`.
    pub first_invalid_escape: Option<InvalidEscape>,
}

/// The path argument of `open`: a `str` here; the other types are told by their `TypeError` or named as outside the profile.
fn open_path(path: &Argument) -> Result<std::path::PathBuf, SourceFailure> {
    match path.peel() {
        Argument::Str(text) => {
            use std::os::unix::ffi::OsStringExt;
            let bytes = text.to_os_bytes().map_err(|_| {
                out_of_scope(
                    "path_encoding",
                    "the path cannot be encoded for the file system",
                )
            })?;
            Ok(std::ffi::OsString::from_vec(bytes.into_owned()).into())
        }
        Argument::Bool(_) | Argument::Int(_) => Err(out_of_scope(
            "open_file_descriptor",
            "an integer path is a file descriptor for open(); not modelled",
        )),
        Argument::Bytes(_) => Err(out_of_scope(
            "open_bytes_path",
            "a bytes path names its file in bytes in the errors; not modelled",
        )),
        other => Err(type_error(&format!(
            "expected str, bytes or os.PathLike object, not {}",
            type_name(other)
        ))),
    }
}

fn open_registry(name: &std::path::Path) -> Result<std::fs::File, SourceFailure> {
    use std::os::unix::ffi::OsStrExt;
    if name.as_os_str().as_bytes().contains(&0) {
        return Err(raised(builtin(ErrorKind::Value, "embedded null byte")));
    }
    let file =
        std::fs::File::open(name).map_err(|error| match os_error_with_filename(&error, name) {
            Some(exception) => raised(exception),
            None => out_of_scope("open_failure", error.to_string()),
        })?;
    let is_directory = file.metadata().map(|m| m.is_dir()).unwrap_or(false);
    if is_directory {
        let error = std::io::Error::from_raw_os_error(21);
        return Err(raised(
            os_error_with_filename(&error, name).expect("EISDIR has an errno"),
        ));
    }
    Ok(file)
}

/// `load_patterns(path)`.
pub(crate) fn load_patterns(path: &Argument) -> Result<Registry, SourceFailure> {
    load_registry(&open_path(path)?)
}

pub(crate) fn load_registry(name: &std::path::Path) -> Result<Registry, SourceFailure> {
    let file = open_registry(name)?;
    let mut stream = TextStream::from_reader(file);
    let forms = line_forms();
    let mut patterns = Vec::new();
    let mut current: Option<PatternRecord> = None;
    let mut first_invalid_escape = None;
    loop {
        let line = match stream.next_line_checked() {
            Ok(Some(line)) => line,
            Ok(None) => break,
            Err(StreamFailure::Decode(failure)) => {
                return Err(raised(unicode_decode_exception(
                    "utf-8",
                    &failure.object,
                    failure.start,
                    failure.end,
                    failure.reason,
                )));
            }
            Err(StreamFailure::Read(error)) => {
                return Err(match os_error_with_filename(&error, name) {
                    Some(exception) => raised(exception),
                    None => out_of_scope("read_failure", error.to_string()),
                });
            }
        };
        if let Some(signature) = form_group(&forms.signature, &line)? {
            if let Some(done) = current.take() {
                patterns.push(done);
            }
            let decoded = match decode(signature.as_bytes()) {
                Ok(decoded) => decoded,
                Err(EscapeFailure::Error { start, end, reason }) => {
                    return Err(raised(unicode_decode_exception(
                        "unicodeescape",
                        signature.as_bytes(),
                        start,
                        end,
                        reason,
                    )));
                }
                Err(EscapeFailure::NamedCharacter) => {
                    return Err(out_of_scope(
                        "unicode_character_name",
                        "a \\N{...} escape needs the Unicode name database, which this port does not ship",
                    ));
                }
            };
            if first_invalid_escape.is_none() {
                first_invalid_escape = decoded.first_invalid_escape;
            }
            current = Some(PatternRecord {
                signature: decoded
                    .points
                    .into_iter()
                    .map(char::from_u32)
                    .collect::<Option<String>>()
                    .ok_or_else(|| {
                        out_of_scope("surrogate_signature", "a signature holds a lone surrogate")
                    })?,
                class: None,
                note: None,
                note_before_class: false,
            });
            continue;
        }
        let Some(record) = current.as_mut() else {
            continue;
        };
        if let Some(class) = form_group(&forms.class, &line)? {
            record.class = Some(class.to_owned());
        } else if let Some(note) = form_group(&forms.note, &line)? {
            if record.note.is_none() {
                record.note_before_class = record.class.is_none();
            }
            record.note = Some(note.to_owned());
        }
    }
    if let Some(done) = current.take() {
        patterns.push(done);
    }
    Ok(Registry {
        patterns,
        first_invalid_escape,
    })
}

// ---------------------------------------------------------------------------------------------------------------------------------
// matched_lines

/// Which object a returned string is, by CPython's own rules.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    /// A new object.
    Fresh,
    /// The caller's `text` object itself.
    Text,
    /// The interpreter's shared object for the empty string or a one-character Latin-1 string.
    Singleton,
}

fn singleton_like(text: &str) -> bool {
    let mut chars = text.chars();
    chars
        .next()
        .is_none_or(|ch| u32::from(ch) < 256 && chars.next().is_none())
}

#[derive(Debug)]
pub(crate) struct MatchedLines {
    pub text: String,
    pub origin: Origin,
}

pub(crate) const DEFAULT_MAX_LINES: usize = 5;
pub(crate) const DEFAULT_MAX_CHARS: usize = 1000;

/// `len(lines) >= max_lines` with the types Python compares.
fn at_least(count: usize, limit: &Argument) -> Result<bool, SourceFailure> {
    let count_big = BigInt::from(count);
    match limit.peel() {
        Argument::Int(value) => Ok(count_big >= *value),
        Argument::Bool(value) => Ok(count >= usize::from(*value)),
        Argument::Float(value) => Ok((count as f64) >= *value),
        other => Err(type_error(&format!(
            "'>=' not supported between instances of 'int' and '{}'",
            type_name(other)
        ))),
    }
}

/// The stop of `[:max_chars]`.
fn slice_stop(limit: &Argument, length: usize) -> Result<usize, SourceFailure> {
    let clamp = |value: &BigInt| -> usize {
        if value.is_negative() {
            let back = (-value).to_usize().unwrap_or(usize::MAX);
            length.saturating_sub(back)
        } else {
            value.to_usize().map_or(length, |v| v.min(length))
        }
    };
    match limit.peel() {
        Argument::None => Ok(length),
        Argument::Int(value) => Ok(clamp(value)),
        Argument::Bool(value) => Ok(usize::from(*value).min(length)),
        _ => Err(type_error(
            "slice indices must be integers or None or have an __index__ method",
        )),
    }
}

/// A text pattern compiled, or a bytes pattern (which is never compiled: the engine searches text only).
enum Pattern {
    Text(Regex),
    Bytes,
}

fn compile_text_pattern(source: &str) -> Result<Regex, SourceFailure> {
    Regex::new(source)
        .map_err(|error| out_of_scope("pattern_compile", format!("{source:?}: {error}")))
}

fn compiled_pattern(pattern: &Argument) -> Result<Pattern, SourceFailure> {
    match pattern.peel() {
        Argument::Str(text) => {
            compile_text_pattern(text.as_str().ok_or_else(|| {
                out_of_scope("surrogate_pattern", "a pattern with a lone surrogate")
            })?)
            .map(Pattern::Text)
        }
        Argument::Bytes(_) => Ok(Pattern::Bytes),
        Argument::List(_) | Argument::Dict(_) => Err(type_error(&format!(
            "unhashable type: '{}'",
            type_name(pattern)
        ))),
        Argument::Tuple(items) => {
            if let Some(inner) = items
                .iter()
                .find(|item| matches!(item.peel(), Argument::List(_) | Argument::Dict(_)))
            {
                return Err(type_error(&format!(
                    "unhashable type: '{}'",
                    type_name(inner)
                )));
            }
            Err(type_error(
                "first argument must be string or compiled pattern",
            ))
        }
        _ => Err(type_error(
            "first argument must be string or compiled pattern",
        )),
    }
}

/// `matched_lines(text, pattern, max_lines, max_chars)`.
pub(crate) fn matched_lines(
    text: &Argument,
    pattern: &Argument,
    max_lines: &Argument,
    max_chars: &Argument,
) -> Result<MatchedLines, SourceFailure> {
    let compiled = compiled_pattern(pattern)?;
    let (regex, subject) = match (compiled, text.peel()) {
        (Pattern::Text(regex), Argument::Str(subject)) => (regex, subject),
        (Pattern::Bytes, Argument::Bytes(_)) => {
            return Err(out_of_scope(
                "bytes_pattern",
                "a bytes pattern over bytes is not searched",
            ));
        }
        (Pattern::Text(_), Argument::Bytes(_)) => {
            return Err(type_error(
                "cannot use a string pattern on a bytes-like object",
            ));
        }
        (Pattern::Bytes, Argument::Str(_)) => {
            return Err(type_error(
                "cannot use a bytes pattern on a string-like object",
            ));
        }
        (_, other) => {
            return Err(type_error(&format!(
                "expected string or bytes-like object, got '{}'",
                type_name(other)
            )));
        }
    };
    let whole = subject.as_str().map(str::to_owned).ok_or_else(|| {
        out_of_scope(
            "surrogate_text",
            "a text with a lone surrogate cannot be searched",
        )
    })?;
    let (text, origin) = collect_matches(
        &regex,
        &whole,
        |count| at_least(count, max_lines),
        |length| slice_stop(max_chars, length),
    )?;
    Ok(MatchedLines { text, origin })
}

pub(crate) fn evidence_lines(regex: &Regex, text: &str) -> Result<String, SourceFailure> {
    collect_matches(
        regex,
        text,
        |count| Ok(count >= DEFAULT_MAX_LINES),
        |length| Ok(length.min(DEFAULT_MAX_CHARS)),
    )
    .map(|(text, _)| text)
}

fn collect_matches(
    regex: &Regex,
    whole: &str,
    enough_lines: impl Fn(usize) -> Result<bool, SourceFailure>,
    character_limit: impl FnOnce(usize) -> Result<usize, SourceFailure>,
) -> Result<(String, Origin), SourceFailure> {
    let mut lines = Vec::new();
    let mut seen = HashSet::new();
    for found in regex.find_iter(whole) {
        let found = found.map_err(|error| out_of_scope("search_failure", error.to_string()))?;
        let start = whole[..found.start()].rfind('\n').map_or(0, |i| i + 1);
        let end = whole[found.end()..]
            .find('\n')
            .map_or(whole.len(), |i| found.end() + i);
        let slice = &whole[start..end];
        let line = strip(slice);
        let same_object = start == 0 && end == whole.len() && line.len() == slice.len();
        if !line.is_empty() && seen.insert(line) {
            let origin = if same_object {
                Origin::Text
            } else if singleton_like(line) {
                Origin::Singleton
            } else {
                Origin::Fresh
            };
            lines.push((line, origin));
        }
        if enough_lines(lines.len())? {
            break;
        }
    }
    let (mut text, mut origin) = match lines.as_slice() {
        [] => (String::new(), Origin::Singleton),
        [(line, origin)] => ((*line).to_owned(), *origin),
        _ => (
            lines
                .iter()
                .map(|(line, _)| *line)
                .collect::<Vec<_>>()
                .join("\n"),
            Origin::Fresh,
        ),
    };
    let stop = character_limit(text.chars().count())?;
    if let Some((byte_offset, _)) = text.char_indices().nth(stop) {
        text.truncate(byte_offset);
        origin = if singleton_like(&text) {
            Origin::Singleton
        } else {
            Origin::Fresh
        };
    }
    Ok((text, origin))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(text: &str) -> Argument {
        Argument::str(text)
    }
    fn lines(text: &str, pattern: &str) -> MatchedLines {
        matched_lines(
            &s(text),
            &s(pattern),
            &Argument::int(5),
            &Argument::int(1000),
        )
        .unwrap()
    }
    fn value(result: &MatchedLines) -> &str {
        &result.text
    }

    #[test]
    fn evidence_is_the_whole_stripped_line_deduplicated_and_ordered() {
        assert_eq!(
            value(&lines("  prefix FAIL suffix  ", "FAIL")),
            "prefix FAIL suffix"
        );
        assert_eq!(
            value(&lines("A FAIL\nA FAIL\nB FAIL\n", "FAIL")),
            "A FAIL\nB FAIL"
        );
        assert_eq!(
            value(&lines("pre alpha\nbeta post\n", "alpha\\nbeta")),
            "pre alpha\nbeta post"
        );
        assert_eq!(value(&lines("alpha\nbeta", "")), "alpha\nbeta");
        assert_eq!(value(&lines("a\nb", "a.b")), "");
    }

    #[test]
    fn identity_follows_the_cpython_object_rules() {
        assert_eq!(lines("ababa", "(?=aba)").origin, Origin::Text);
        assert_eq!(lines("prefixAB tail", "(?<=prefix)AB").origin, Origin::Text);
        assert_eq!(
            lines("  prefix FAIL suffix  ", "FAIL").origin,
            Origin::Fresh
        );
        assert_eq!(lines("A FAIL\nB FAIL", "FAIL").origin, Origin::Fresh);
        assert_eq!(lines("a\nb", "a.b").origin, Origin::Singleton);
        let cut =
            matched_lines(&s("한글x"), &s("x"), &Argument::int(5), &Argument::int(-1)).unwrap();
        assert_eq!(value(&cut), "한글");
        assert_eq!(cut.origin, Origin::Fresh);
    }

    #[test]
    fn limits_follow_the_source_order_and_the_python_types() {
        let two = |max_lines: Argument, max_chars: Argument| {
            matched_lines(&s("x\ny"), &s("x|y"), &max_lines, &max_chars)
        };
        assert_eq!(
            value(&two(Argument::int(0), Argument::int(1000)).unwrap()),
            "x"
        );
        assert_eq!(
            value(&two(Argument::int(-1), Argument::int(1000)).unwrap()),
            "x"
        );
        assert_eq!(value(&two(Argument::int(5), Argument::int(0)).unwrap()), "");
        match two(Argument::Bool(true), Argument::Float(1.0)) {
            Err(SourceFailure::Raised(error)) => assert_eq!(
                error.message.to_owned(),
                "slice indices must be integers or None or have an __index__ method"
            ),
            other => panic!("{other:?}"),
        }
        match two(Argument::str("2"), Argument::int(5)) {
            Err(SourceFailure::Raised(error)) => assert_eq!(
                error.message.to_owned(),
                "'>=' not supported between instances of 'int' and 'str'"
            ),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn type_errors_use_the_interpreters_text_and_undecidable_patterns_are_refused_by_name() {
        let message = |text: Argument, pattern: Argument| match matched_lines(
            &text,
            &pattern,
            &Argument::int(5),
            &Argument::int(1000),
        ) {
            Err(SourceFailure::Raised(error)) => error.message.to_owned(),
            other => panic!("{other:?}"),
        };
        assert_eq!(
            message(Argument::None, s("x")),
            "expected string or bytes-like object, got 'NoneType'"
        );
        assert_eq!(
            message(s("text"), Argument::Bytes(b"x".to_vec())),
            "cannot use a bytes pattern on a string-like object"
        );
        for (text, pattern, boundary) in [
            (
                Argument::Bytes(b"x\n".to_vec()),
                Argument::Bytes(b"x".to_vec()),
                "bytes_pattern",
            ),
            (s("text"), s("["), "pattern_compile"),
        ] {
            match matched_lines(&text, &pattern, &Argument::int(5), &Argument::int(1000)) {
                Err(SourceFailure::OutOfScope {
                    boundary: named, ..
                }) => {
                    assert_eq!(named, boundary)
                }
                other => panic!("{other:?}"),
            }
        }
    }

    fn registry(content: &[u8]) -> (std::path::PathBuf, Argument) {
        let dir = std::env::temp_dir().join(format!(
            "classify-source-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("patterns.yaml");
        std::fs::write(&path, content).unwrap();
        let name = Argument::str(&path.to_string_lossy());
        (dir, name)
    }

    fn ordered_fields(loaded: &Registry) -> Vec<Vec<(&'static str, String)>> {
        loaded
            .patterns
            .iter()
            .map(|record| {
                std::iter::once(("signature", record.signature.clone()))
                    .chain(
                        record
                            .optional_fields()
                            .map(|(key, value)| (key, value.to_owned())),
                    )
                    .collect()
            })
            .collect()
    }

    #[test]
    fn registry_blocks_follow_the_three_line_forms_and_last_assignment_wins() {
        let (dir, path) = registry(b"- signature: \"A\"\nclass: first\nclass: second\nnote: \"one\"\nnote: \"two\"\n- signature: \"B\"\nclass: x trailing\nnote: \"left \\\"inner\\\" right\"\n");
        let loaded = load_patterns(&path).unwrap();
        let rows = ordered_fields(&loaded);
        assert_eq!(
            rows[0],
            vec![
                ("signature", "A".to_string()),
                ("class", "second".into()),
                ("note", "two".into())
            ]
        );
        assert_eq!(rows[1][1], ("class", "x".to_string()));
        assert_eq!(rows[1][2].1, "left \\\"inner\\\" right");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn orphans_bom_and_escapes_are_decided_like_the_source() {
        let (dir, path) = registry(
            b"class: ignored\nnote: \"ignored\"\n- signature: \"A\"\nclass: requirements-fixable\n",
        );
        assert_eq!(load_patterns(&path).unwrap().patterns.len(), 1);
        let (dir2, path2) = registry(b"\xef\xbb\xbf- signature: \"A\"\nclass: arbitrary\n");
        assert_eq!(load_patterns(&path2).unwrap().patterns.len(), 0);
        let (dir3, path3) = registry(b"- signature: \"\\u0041\\nB\"\nclass: arbitrary\n");
        assert_eq!(
            ordered_fields(&load_patterns(&path3).unwrap())[0][0].1,
            "A\nB"
        );
        let (dir4, path4) = registry(b"- signature: \"\\x0\"\nclass: arbitrary\n");
        match load_patterns(&path4) {
            Err(SourceFailure::Raised(error)) => assert_eq!(
                error.message.to_owned(),
                "'unicodeescape' codec can't decode bytes in position 0-2: truncated \\xXX escape"
            ),
            other => panic!("{other:?}"),
        }
        let (dir5, path5) = registry(b"- signature: \"A\"\nclass: arbitrary\n\xff");
        match load_patterns(&path5) {
            Err(SourceFailure::Raised(error)) => assert_eq!(error.class(), "UnicodeDecodeError"),
            other => panic!("{other:?}"),
        }
        for dir in [dir, dir2, dir3, dir4, dir5] {
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    #[test]
    fn open_failures_carry_the_files_errno_and_the_type_error_of_a_bad_path() {
        match load_patterns(&s("/definitely/not/here.yaml")) {
            Err(SourceFailure::Raised(error)) => assert_eq!(error.class(), "FileNotFoundError"),
            other => panic!("{other:?}"),
        }
        match load_patterns(&Argument::str(&std::env::temp_dir().to_string_lossy())) {
            Err(SourceFailure::Raised(error)) => assert_eq!(error.class(), "IsADirectoryError"),
            other => panic!("{other:?}"),
        }
        match load_patterns(&Argument::None) {
            Err(SourceFailure::Raised(error)) => assert_eq!(
                error.message.to_owned(),
                "expected str, bytes or os.PathLike object, not NoneType"
            ),
            other => panic!("{other:?}"),
        }
    }
}
