//! Shared building blocks of the report, certificate, map and naming ports: the value formatters the renderers
//! use (`na`, `fnum`, `scalar`, table cells), the small text readers (`_read_text`, the two key lookups, the
//! manifest path labels), the JSON loader that ends the program with status 2, and the repository-root walk.
//!
//! All of it mirrors Python on dynamically typed [`PyValue`]s: a wrong-typed argument fails with the exception
//! CPython raises, and text read from files keeps universal-newline translation and the decoder's error handling.

use crate::campaign_record::{CampaignField, CampaignRecord};
use crate::cli::os_error_text;
use crate::guidellm::Failure;
use crate::ospath;
use crate::pyfs;
use agent_runtime_support::text::{is_digit_point as is_python_digit, is_space_point as is_python_space, lit, CodePointString as PyStr};
use crate::pyvalue::{DumpError, PyValue};
use crate::repeat_api_cli::load_failure;
use agent_runtime_support::json::wire::{Record, Text};
use agent_runtime_support::repr_text::{exact, format_fixed_decimal};
use agent_runtime_support::serde_json::Value;

mod float_format;
use self::float_format::{float_remainder, percent_float};

pub type Res<T> = Result<T, Failure>;

pub fn py(text: &str) -> PyStr {
    PyStr::new(text)
}

/// `str(value)`.
pub fn display(value: &PyValue) -> PyStr {
    value.display_text()
}

/// Text used by the existing reports for S1 JSON values. Only nested strings are quoted.
pub(crate) fn display_json(value: &Value) -> PyStr {
    json_text(value, JsonText::Display)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum JsonText {
    Display,
    Wire,
    AsciiWire,
    AsciiTight,
    AsciiSorted,
    Pretty,
}

/// Preserve the established JSON spelling while walking native ordered values.
pub(crate) fn json_text(value: &Value, style: JsonText) -> PyStr {
    format_json_text(value, style, None).expect("unbounded JSON layout")
}

/// The CLI pretty encoder has the same generator and float-call limits as the wire encoder.
pub(crate) fn cli_pretty_json(value: &Value) -> Result<PyStr, DumpError> {
    format_json_text(
        value,
        JsonText::Pretty,
        Some(crate::json_stream::PYTHON_RECURSION_LIMIT - 5),
    )
}

fn format_json_text(
    value: &Value,
    style: JsonText,
    max_depth: Option<usize>,
) -> Result<PyStr, DumpError> {
    fn write_string(value: &str, text: &mut PyStr, style: JsonText) {
        if style == JsonText::Display {
            text.push_str(&exact::repr_str(value));
        } else {
            py(value).write_json(
                text,
                matches!(
                    style,
                    JsonText::AsciiWire | JsonText::AsciiTight | JsonText::AsciiSorted
                ),
            );
        }
    }

    fn newline(text: &mut PyStr, depth: usize) {
        text.push_str("\n");
        for _ in 0..depth {
            text.push_str("  ");
        }
    }

    fn separator(text: &mut PyStr, position: usize, depth: usize, style: JsonText) {
        if position != 0 {
            text.push_str(
                if matches!(style, JsonText::Pretty | JsonText::AsciiTight) {
                    ","
                } else {
                    ", "
                },
            );
        }
        if style == JsonText::Pretty {
            newline(text, depth);
        }
    }

    fn write(
        value: &Value,
        text: &mut PyStr,
        depth: usize,
        style: JsonText,
        max_depth: Option<usize>,
    ) -> Result<(), DumpError> {
        if max_depth.is_some_and(|limit| {
            depth >= limit
                && (value.is_array()
                    || value.is_object()
                    || value.as_number().is_some_and(|number| number.is_f64()))
        }) {
            return Err(DumpError::TooDeep);
        }
        match value {
            Value::Null => text.push_str(if style == JsonText::Display {
                "None"
            } else {
                "null"
            }),
            Value::Bool(true) => text.push_str(if style == JsonText::Display {
                "True"
            } else {
                "true"
            }),
            Value::Bool(false) => text.push_str(if style == JsonText::Display {
                "False"
            } else {
                "false"
            }),
            Value::Number(number) => {
                let spelling = if number.is_f64() {
                    // Reports display historical exponents such as `1e-05` and `1e+16`.
                    exact::float_repr(number.as_f64().expect("finite JSON number"))
                } else {
                    number.to_string()
                };
                text.push_str(&spelling);
            }
            Value::String(value) if depth != 0 || style != JsonText::Display => {
                write_string(value, text, style);
            }
            Value::String(value) => text.push_str(value),
            Value::Array(items) => {
                text.push_str("[");
                for (position, item) in items.iter().enumerate() {
                    separator(text, position, depth + 1, style);
                    write(item, text, depth + 1, style, max_depth)?;
                }
                if style == JsonText::Pretty && !items.is_empty() {
                    newline(text, depth);
                }
                text.push_str("]");
            }
            Value::Object(fields) => {
                text.push_str("{");
                let mut write_member = |position, key: &str, value| {
                    separator(text, position, depth + 1, style);
                    write_string(key, text, style);
                    text.push_str(if style == JsonText::AsciiTight {
                        ":"
                    } else {
                        ": "
                    });
                    write(value, text, depth + 1, style, max_depth)
                };
                if style == JsonText::AsciiSorted {
                    let mut ordered: Vec<_> = fields.iter().collect();
                    ordered.sort_unstable_by_key(|(key, _)| *key);
                    for (position, (key, value)) in ordered.into_iter().enumerate() {
                        write_member(position, key, value)?;
                    }
                } else {
                    for (position, (key, value)) in fields.iter().enumerate() {
                        write_member(position, key, value)?;
                    }
                }
                if style == JsonText::Pretty && !fields.is_empty() {
                    newline(text, depth);
                }
                text.push_str("}");
            }
        }
        Ok(())
    }
    let mut text = PyStr::default();
    write(value, &mut text, 0, style, max_depth)?;
    Ok(text)
}

/// `SystemExit(code)` as the failure the API transport reports (`type` `SystemExit`, `message` the code).
pub fn system_exit(code: i32) -> Failure {
    Failure::new("SystemExit", &code.to_string())
}

/// What a program writes to `sys.stderr` while it runs. Kept apart from stdout so a failing call still reports
/// everything written before it failed.
#[derive(Default, Clone)]
pub struct Diagnostics {
    text: PyStr,
}

impl Diagnostics {
    pub fn write(&mut self, text: &PyStr) {
        self.text.push_py(text);
    }

    pub fn write_str(&mut self, text: &str) {
        self.text.push_str(text);
    }

    pub fn text(&self) -> &PyStr {
        &self.text
    }

    pub fn into_text(self) -> PyStr {
        self.text
    }
}

/// `text.strip().upper()` is one of the given upper-case ASCII spellings (no non-ASCII character upper-cases to an
/// ASCII letter or `/`, so comparing the ASCII-folded form is exact). Nothing is allocated.
fn stripped_upper_is(text: &PyStr, spellings: &[&str]) -> bool {
    let points = text.code_points();
    let start = points
        .iter()
        .position(|&p| !is_python_space(p))
        .unwrap_or(points.len());
    let end = points
        .iter()
        .rposition(|&p| !is_python_space(p))
        .map_or(start, |last| last + 1);
    let core = &points[start..end];
    spellings.iter().any(|spelling| {
        spelling.len() == core.len()
            && spelling
                .bytes()
                .zip(core)
                .all(|(expected, &actual)| fold_ascii_upper(actual) == u32::from(expected))
    })
}

fn fold_ascii_upper(code_point: u32) -> u32 {
    if (u32::from('a')..=u32::from('z')).contains(&code_point) {
        code_point - 32
    } else {
        code_point
    }
}

/// `v is None or (isinstance(v, str) and v.strip().upper() in ("", "NA", "N/A"))`.
fn is_missing(value: &PyValue) -> bool {
    match value.peel() {
        PyValue::None => true,
        PyValue::Str(text) => stripped_upper_is(text, &["", "NA", "N/A"]),
        _ => false,
    }
}

/// `na(v, suffix)` of `render_report`: `N/A` for a missing value, else `"%s%s" % (v, suffix)`.
pub fn na_with_suffix(value: &PyValue, suffix: &PyValue) -> PyStr {
    if is_missing(value) {
        return lit!("N/A");
    }
    let mut text = display(value);
    text.push_py(&display(suffix));
    text
}

/// `na(v)` of `render_report`/`render_max_report` without a suffix: `N/A` or `str(v)`.
pub fn na(value: &PyValue) -> PyStr {
    if is_missing(value) {
        lit!("N/A")
    } else {
        display(value)
    }
}

pub(crate) fn na_field(value: CampaignField<'_>) -> PyStr {
    if value.is_null()
        || value
            .text_points()
            .is_some_and(|text| stripped_upper_is(&text, &["", "NA", "N/A"]))
    {
        lit!("N/A")
    } else {
        value.display_text()
    }
}

pub(crate) fn na_json(value: &Value) -> PyStr {
    let missing = value.is_null()
        || value.as_str().is_some_and(|text| {
            let text = text.trim_matches(|ch: char| is_python_space(u32::from(ch)));
            text.is_empty() || text.eq_ignore_ascii_case("NA") || text.eq_ignore_ascii_case("N/A")
        });
    if missing {
        lit!("N/A")
    } else {
        display_json(value)
    }
}

/// `_cell(v)`: `N/A` or the text with whitespace runs collapsed and `|` escaped, so a table row cannot break.
pub fn table_cell(value: &PyValue) -> PyStr {
    collapse_cell(na(value))
}

fn collapse_cell(shown: PyStr) -> PyStr {
    let mut out: Vec<u32> = Vec::with_capacity(shown.len());
    let mut first = true;
    for word in shown
        .code_points()
        .split(|&p| is_python_space(p))
        .filter(|word| !word.is_empty())
    {
        if !first {
            out.push(u32::from(' '));
        }
        first = false;
        for &p in word {
            if p == u32::from('|') {
                out.push(u32::from('\\'));
            }
            out.push(p);
        }
    }
    PyStr::from_code_points(out)
}

/// `fnum(v, fmt, suffix)`: `(fmt % float(v)) + suffix`, or `N/A` when that raises `TypeError` or `ValueError`.
/// Any other exception (an integer too large for a float, a zero divisor, ...) is not caught by the original.
pub fn fnum(value: &PyValue, fmt: &PyValue, suffix: &PyValue) -> Res<PyValue> {
    format_numeric(
        CampaignField::Wire(value),
        CampaignField::Wire(fmt),
        CampaignField::Wire(suffix),
    )
    .map(CampaignRecord::into_wire)
}

pub(crate) fn format_numeric(
    value: CampaignField<'_>,
    fmt: CampaignField<'_>,
    suffix: CampaignField<'_>,
) -> Res<CampaignRecord> {
    let not_available = || Ok(CampaignRecord::from_text(lit!("N/A")));
    let number = match value.coerce_float() {
        Ok(number) => number,
        Err(error) if error.is_type_or_value_error() => return not_available(),
        Err(error) => return Err(error.into()),
    };
    if let Some(layout) = fmt.text_points() {
        let mut head = match percent_float(&layout, number) {
            Ok(text) => text,
            Err(failure) if is_type_or_value(&failure) => return not_available(),
            Err(failure) => return Err(failure),
        };
        let Some(tail) = suffix.text_points() else {
            return not_available();
        };
        head.push_py(&tail);
        Ok(CampaignRecord::from_text(head))
    } else if let Some(left) = fmt.number() {
        let head = float_remainder(&left, number)?;
        match suffix.number() {
            Some(addend) => Ok(CampaignRecord::from_float(head + addend.to_f64()?)),
            None => not_available(),
        }
    } else {
        not_available()
    }
}

fn is_type_or_value(failure: &Failure) -> bool {
    matches!(failure.class, "TypeError" | "ValueError")
}

/// `fnum(v)` with the default format `%.2f` and no suffix, as a string.
pub fn fnum_default(value: &PyValue) -> Res<PyStr> {
    format_report_number(CampaignField::Wire(value))
}

fn format_report_number(value: CampaignField<'_>) -> Res<PyStr> {
    match value.coerce_float() {
        Ok(number) => Ok(py(&format_fixed_decimal(number, 2))),
        Err(error) if error.is_type_or_value_error() => Ok(lit!("N/A")),
        Err(error) => Err(error.into()),
    }
}

fn report_dump_error(error: DumpError) -> Failure {
    let text = error.to_string();
    Failure::new(
        error.python_type(),
        text.strip_prefix(&format!("{}: ", error.python_type()))
            .unwrap_or(&text),
    )
}

/// `scalar(v)` of the certificate writer: a flat-YAML scalar. `N/A` for missing, `true`/`false` for booleans, the
/// text otherwise, double-quoted when it holds a character YAML would read as syntax (and is not a plain number).
pub fn yaml_scalar(value: &PyValue) -> PyStr {
    match value.peel() {
        PyValue::None => return lit!("N/A"),
        PyValue::Bool(flag) => return py(if *flag { "true" } else { "false" }),
        _ => {}
    }
    yaml_scalar_text(display(value))
}

fn yaml_scalar_text(text: PyStr) -> PyStr {
    if stripped_upper_is(&text, &["", "NA"]) {
        return lit!("N/A");
    }
    let needs_quote = text
        .code_points()
        .iter()
        .any(|&p| matches!(char::from_u32(p), Some(':' | '#' | ' ' | '\'' | '"')));
    if needs_quote {
        let digits_only: Vec<u32> = text
            .code_points()
            .iter()
            .copied()
            .filter(|&p| p != u32::from('.') && p != u32::from('-'))
            .collect();
        let is_plain_number =
            !digits_only.is_empty() && digits_only.iter().copied().all(is_python_digit);
        if !is_plain_number {
            let mut out = vec![u32::from('"')];
            for &p in text.code_points() {
                if p == u32::from('"') {
                    out.push(u32::from('\\'));
                }
                out.push(p);
            }
            out.push(u32::from('"'));
            return PyStr::from_code_points(out);
        }
    }
    text
}

// ── paths ─────────────────────────────────────────────────────────────────────

/// `os.stat(value)`'s argument check for a value that is not a string: integers are file descriptors (never a
/// directory here), anything else is the `TypeError` `os.path.isdir` lets through.
pub fn stat_path_argument(value: &PyValue) -> Res<()> {
    match value.peel() {
        PyValue::Int(_) | PyValue::Bool(_) => Ok(()),
        other => Err(Failure::new(
            "TypeError",
            &format!(
                "stat: path should be string, bytes, os.PathLike or integer, not {}",
                other.type_name()
            ),
        )),
    }
}

fn current_directory() -> PyStr {
    use std::os::unix::ffi::OsStrExt;
    std::env::current_dir()
        .map(|dir| PyStr::from_surrogateescape(dir.as_os_str().as_bytes()))
        .unwrap_or_default()
}

/// `repo_root(start)`: the nearest ancestor of `abspath(start)` holding a `.git` directory, else the working
/// directory. (The original loops forever on a path whose parent is itself, such as `//x`; this stops and returns
/// the working directory.)
pub fn repo_root(start: &PyValue) -> Res<PyStr> {
    let mut directory = ospath::abspath(&ospath::fspath(start)?)?;
    while !directory.equals("/") {
        if ospath::isdir(&ospath::join_all(&directory, &[".git"])) {
            return Ok(directory);
        }
        let parent = ospath::dirname(&directory);
        if parent == directory {
            break;
        }
        directory = parent;
    }
    Ok(current_directory())
}

// ── reading text ──────────────────────────────────────────────────────────────

/// Universal newlines: `\r\n` and a lone `\r` read as `\n`.
fn universal_newlines(points: Vec<u32>) -> PyStr {
    let mut out = Vec::with_capacity(points.len());
    let mut index = 0;
    while index < points.len() {
        if points[index] == 13 {
            out.push(10);
            if points.get(index + 1) == Some(&10) {
                index += 1;
            }
        } else {
            out.push(points[index]);
        }
        index += 1;
    }
    PyStr::from_code_points(out)
}

/// `open(path, encoding="utf-8", errors="ignore").read()`: undecodable bytes are dropped.
pub fn lossy_text_ignoring_errors(bytes: &[u8]) -> PyStr {
    let mut points = Vec::with_capacity(bytes.len());
    let mut rest = bytes;
    loop {
        match std::str::from_utf8(rest) {
            Ok(text) => {
                points.extend(text.chars().map(u32::from));
                break;
            }
            Err(error) => {
                let (valid, after) = rest.split_at(error.valid_up_to());
                points.extend(
                    std::str::from_utf8(valid)
                        .expect("prefix is valid")
                        .chars()
                        .map(u32::from),
                );
                match error.error_len() {
                    Some(length) => rest = &after[length..],
                    None => break,
                }
            }
        }
    }
    universal_newlines(points)
}

/// `open(path, encoding="utf-8", errors="replace").read()`: each undecodable run becomes `U+FFFD`.
pub fn lossy_text_replacing_errors(bytes: &[u8]) -> PyStr {
    let text = String::from_utf8_lossy(bytes);
    universal_newlines(text.chars().map(u32::from).collect())
}

/// `_read_text(path)`: the file's text (undecodable bytes replaced), or `""` for anything that is an `OSError` or a
/// `TypeError` (a missing file, a directory, a path that is not text).
pub fn read_text_or_empty(path: &PyValue) -> Res<PyStr> {
    let Ok(path) = ospath::fspath(path) else {
        return Ok(PyStr::default());
    };
    match pyfs::read_bytes(&path) {
        Ok(bytes) => Ok(lossy_text_replacing_errors(&bytes)),
        Err(failure) if failure.class == "ValueError" => Err(failure),
        Err(_) => Ok(PyStr::default()),
    }
}

/// `open(path, encoding="utf-8").read()` with strict decoding: `Ok(None)` for an `OSError`, the decoder's failure
/// otherwise.
pub fn read_text_strict_or_none(path: &PyValue) -> Res<Option<PyStr>> {
    let path = ospath::fspath(path)?;
    match pyfs::read_bytes(&path) {
        Ok(bytes) => match crate::pyjson::decode_file_text(&bytes) {
            Ok(text) => Ok(Some(text)),
            Err(error) => Err(load_failure(&error)),
        },
        Err(failure) if failure.class == "ValueError" => Err(failure),
        Err(_) => Ok(None),
    }
}

fn read_report_bytes(path: &PyStr) -> Res<Vec<u8>> {
    match path.to_utf8() {
        Some(path) => pyfs::read_bytes_utf8(&path),
        None => pyfs::read_bytes(path),
    }
}

fn parse_report_record(bytes: &[u8]) -> Res<CampaignRecord> {
    let text = crate::pyjson::decode_file_utf8(bytes).map_err(|error| load_failure(&error))?;
    // A decimal may need the exact wire decoder and still fit the native renderer afterward.
    CampaignRecord::parse(&text)
        .map(CampaignRecord::into_native_if_lossless)
        .map_err(|error| load_failure(&error))
}

pub(crate) fn read_report_record(path: &PyStr) -> Res<CampaignRecord> {
    parse_report_record(&read_report_bytes(path)?)
}

pub(crate) fn load_report_record_or_exit(
    path: &PyStr,
    tag: &str,
    label: &str,
    diagnostics: &mut Diagnostics,
) -> Res<CampaignRecord> {
    report_load_outcome(
        load_report_file(path, parse_report_record),
        tag,
        || py(label),
        diagnostics,
    )
}

/// `load(path, label)` of the three renderers: the JSON document of a file, or — for any exception — a line
/// `"<tag> ERROR <label>: <reason>"` on stderr and `SystemExit(2)`.
pub fn load_json_or_exit(
    path: &PyValue,
    tag: &str,
    label: &PyValue,
    diagnostics: &mut Diagnostics,
) -> Res<PyValue> {
    let result = ospath::fspath(path).and_then(|path| {
        load_report_file(&path, |bytes| {
            let text =
                crate::pyjson::decode_file_utf8(bytes).map_err(|error| load_failure(&error))?;
            crate::pyjson::loads(&text).map_err(|error| load_failure(&error))
        })
    });
    report_load_outcome(result, tag, || display(label), diagnostics)
}

fn load_report_file<T>(path: &PyStr, decode: impl FnOnce(&[u8]) -> Res<T>) -> Res<T> {
    let bytes = read_report_bytes(path).map_err(|mut failure| {
        if failure.class != "ValueError" {
            // Keep the historical second read for the str(OSError) diagnostic.
            if let Some(error) = pyfs::os_string(path)
                .ok()
                .and_then(|os| std::fs::read(os).err())
            {
                failure.message = py(&os_error_text(&error, path));
            }
        }
        failure
    })?;
    decode(&bytes)
}

fn report_load_outcome<T>(
    result: Res<T>,
    tag: &str,
    label: impl FnOnce() -> PyStr,
    diagnostics: &mut Diagnostics,
) -> Res<T> {
    let failure = match result {
        Ok(document) => return Ok(document),
        Err(failure) => failure,
    };
    let mut line = py(tag);
    line.push_str(" ERROR ");
    line.push_py(&label());
    line.push_str(": ");
    line.push_py(&failure.message);
    line.push_str("\n");
    diagnostics.write(&line);
    Err(system_exit(2))
}

// ── key lookups in YAML-ish and env-ish text ──────────────────────────────────

fn at_line_start(text: &[u32], position: usize) -> bool {
    position == 0 || text[position - 1] == 10
}

fn skip_space(text: &[u32], mut position: usize) -> usize {
    while position < text.len() && is_python_space(text[position]) {
        position += 1;
    }
    position
}

fn strip_quote_chars(text: &[u32], quote: u32) -> &[u32] {
    let start = text.iter().position(|&p| p != quote).unwrap_or(text.len());
    let end = text
        .iter()
        .rposition(|&p| p != quote)
        .map_or(start, |i| i + 1);
    &text[start..end.max(start)]
}

/// The value text with the surrounding blanks and one pass each of `"` and `'` stripped, as
/// `.strip().strip('"').strip("'")` leaves it.
fn unquoted(points: &[u32]) -> PyStr {
    let stripped = PyStr::from_code_points(points.to_vec()).strip();
    let inner = strip_quote_chars(stripped.code_points(), u32::from('"'));
    PyStr::from_code_points(strip_quote_chars(inner, u32::from('\'')).to_vec())
}

/// Where `^\s*KEY\s*SEP\s*` ends for the first line start that has it, with the whitespace-run limits needed to
/// backtrack: `(value_start_max, value_start_min)`.
fn after_key_and_separator(
    text: &[u32],
    start: usize,
    key: &[u32],
    separator: char,
) -> Option<(usize, usize)> {
    let key_at = skip_space(text, start);
    if !text[key_at..].starts_with(key) {
        return None;
    }
    let separator_at = skip_space(text, key_at + key.len());
    if text.get(separator_at) != Some(&u32::from(separator)) {
        return None;
    }
    let after = separator_at + 1;
    Some((skip_space(text, after), after))
}

/// `_grep_yaml(text, key)`: the first `KEY: value` (value = what is left of `#` on the line, at least one
/// character) as stripped text, or `None`. Whitespace between the colon and the value may include line breaks, as
/// the original's `\s*` does.
pub fn grep_yaml(text: &PyStr, key: &PyStr) -> Option<PyStr> {
    let text = text.code_points();
    for start in (0..=text.len()).filter(|&p| at_line_start(text, p)) {
        let Some((value_max, value_min)) =
            after_key_and_separator(text, start, key.code_points(), ':')
        else {
            continue;
        };
        let is_value_char = |p: u32| p != 10 && p != u32::from('#');
        let value_start = if value_max < text.len() && is_value_char(text[value_max]) {
            Some(value_max)
        } else {
            (value_min..value_max).rev().find(|&at| text[at] != 10)
        };
        if let Some(at) = value_start {
            let end = text[at..]
                .iter()
                .position(|&p| !is_value_char(p))
                .map_or(text.len(), |offset| at + offset);
            return Some(unquoted(&text[at..end]));
        }
    }
    None
}

/// `_grep_env(text, key)`: the first `KEY=value` (value possibly empty) as stripped text, `None` when absent or
/// empty after stripping.
pub fn grep_env(text: &PyStr, key: &PyStr) -> Option<PyStr> {
    let text = text.code_points();
    for start in (0..=text.len()).filter(|&p| at_line_start(text, p)) {
        let Some((value_start, _)) = after_key_and_separator(text, start, key.code_points(), '=')
        else {
            continue;
        };
        let end = text[value_start..]
            .iter()
            .position(|&p| p == 10 || p == u32::from('#'))
            .map_or(text.len(), |offset| value_start + offset);
        let value = unquoted(&text[value_start..end]);
        return if value.is_empty() { None } else { Some(value) };
    }
    None
}

/// `manifest_path_labels(manifest_path)`: for each top-level `<name>_path: /absolute/value` of a manifest, the
/// pair `(value without trailing slashes, "<manifest.<name>>")`, longest value first. A manifest that cannot be
/// opened gives no labels; one that is not UTF-8 is the decoder's failure.
pub fn manifest_path_labels(manifest_path: &PyValue) -> Res<Vec<(PyStr, PyStr)>> {
    let Some(text) = read_text_strict_or_none(manifest_path)? else {
        return Ok(Vec::new());
    };
    let text = text.code_points();
    let mut found: Vec<(PyStr, PyStr)> = Vec::new();
    let mut position = 0;
    while position <= text.len() {
        if !at_line_start(text, position) {
            position += 1;
            continue;
        }
        match label_match_at(text, position) {
            Some((name, value, end)) => {
                let mut prefix = value.to_vec();
                while prefix.last() == Some(&u32::from('/')) {
                    prefix.pop();
                }
                let mut label = lit!("<manifest.");
                label.push_py(&PyStr::from_code_points(name.to_vec()));
                label.push_str(">");
                found.push((PyStr::from_code_points(prefix), label));
                position = end;
            }
            None => position += 1,
        }
    }
    found.sort_by_key(|(prefix, _)| std::cmp::Reverse(prefix.len()));
    Ok(found)
}

/// `^([a-z_]+_path):\s*"?(/[^"#\s]+)` at a line start: (name, value, end).
fn label_match_at(text: &[u32], start: usize) -> Option<(&[u32], &[u32], usize)> {
    let is_name_char =
        |p: u32| p == u32::from('_') || (u32::from('a')..=u32::from('z')).contains(&p);
    let name_end = start
        + text[start..]
            .iter()
            .take_while(|&&p| is_name_char(p))
            .count();
    let name = &text[start..name_end];
    let suffix: Vec<u32> = "_path".chars().map(u32::from).collect();
    if name.len() <= suffix.len()
        || !name.ends_with(&suffix)
        || text.get(name_end) != Some(&u32::from(':'))
    {
        return None;
    }
    let mut at = skip_space(text, name_end + 1);
    if text.get(at) == Some(&u32::from('"')) {
        at += 1;
    }
    if text.get(at) != Some(&u32::from('/')) {
        return None;
    }
    let is_value_char = |p: u32| p != u32::from('"') && p != u32::from('#') && !is_python_space(p);
    let run = text[at + 1..]
        .iter()
        .take_while(|&&p| is_value_char(p))
        .count();
    if run == 0 {
        return None;
    }
    let end = at + 1 + run;
    Some((name, &text[at..end], end))
}

// The report layouts also accept the historical wire domain. Both implementations
// below keep the same field access order and render the same layout.
pub(crate) trait ReportValue: Clone + 'static {
    fn null() -> &'static Self;
    fn empty_object() -> &'static Self;
    fn empty_array() -> &'static Self;
    fn string(text: &str) -> Self;
    fn from_text(text: PyStr) -> Self;
    fn int(number: i64) -> Self;
    fn flag(value: bool) -> Self;
    fn object<'a>(fields: impl IntoIterator<Item = (&'a str, Self)>) -> Self;
    fn array(values: Vec<Self>) -> Self;

    fn field(&self, key: &str) -> Option<&Self>;
    fn visit_fields(&self, visit: impl FnMut(Option<&str>, &Self) -> Res<()>) -> Res<()>;
    fn is_object(&self) -> bool;
    fn as_array(&self) -> Option<&[Self]>;
    fn as_text(&self) -> Option<PyStr>;
    fn is_null(&self) -> bool;
    fn truthy(&self) -> bool;
    fn type_name(&self) -> &'static str;
    fn items(&self) -> Res<std::borrow::Cow<'_, [Self]>>;
    fn length(&self) -> Option<usize>;
    fn display(&self) -> PyStr;
    fn na(&self) -> PyStr;
    fn format_number(&self) -> Res<PyStr>;
    fn decimal(&self) -> Res<PyStr>;
    fn dumps(&self) -> Res<PyStr>;
    fn same_value(&self, other: &Self) -> bool;
    fn bench_mode_kind(&self) -> &'static str;
    fn to_legacy(&self) -> std::borrow::Cow<'_, PyValue>;
    fn as_record_field(&self) -> crate::campaign_record::CampaignField<'_>;

    fn checked_field(&self, key: &str) -> Res<Option<&Self>> {
        if self.is_object() {
            Ok(self.field(key))
        } else {
            Err(Failure::new(
                "AttributeError",
                &format!("'{}' object has no attribute 'get'", self.type_name()),
            ))
        }
    }

    fn required(&self, key: &str) -> Res<&Self> {
        match self.type_name() {
            "dict" => self.field(key).ok_or_else(|| crate::pydyn::key_error(key)),
            "list" => Err(Failure::new(
                "TypeError",
                "list indices must be integers or slices, not str",
            )),
            "str" => Err(Failure::new(
                "TypeError",
                "string indices must be integers, not 'str'",
            )),
            kind => Err(Failure::new(
                "TypeError",
                &format!("'{kind}' object is not subscriptable"),
            )),
        }
    }

    fn get_or_null(&self, key: &str) -> Res<&Self> {
        Ok(self.checked_field(key)?.unwrap_or_else(|| Self::null()))
    }

    fn text_is(&self, expected: &str) -> bool {
        self.as_text().is_some_and(|text| text.equals(expected))
    }

    fn table_cell(&self) -> PyStr {
        collapse_cell(self.na())
    }

    fn na_with_suffix(&self, suffix: &str) -> PyStr {
        if self.is_missing() {
            return lit!("N/A");
        }
        let mut text = self.display();
        text.push_str(suffix);
        text
    }

    fn is_missing(&self) -> bool {
        self.is_null()
            || self
                .as_text()
                .is_some_and(|text| stripped_upper_is(&text, &["", "NA", "N/A"]))
    }

    fn yaml_scalar(&self) -> PyStr {
        match self.type_name() {
            "NoneType" => lit!("N/A"),
            "bool" if self.truthy() => lit!("true"),
            "bool" => lit!("false"),
            _ => yaml_scalar_text(self.display()),
        }
    }
}

impl ReportValue for Value {
    fn null() -> &'static Self {
        &Value::Null
    }

    fn empty_object() -> &'static Self {
        static EMPTY: std::sync::LazyLock<Value> =
            std::sync::LazyLock::new(|| Value::Object(Default::default()));
        &EMPTY
    }

    fn empty_array() -> &'static Self {
        static EMPTY: Value = Value::Array(Vec::new());
        &EMPTY
    }

    fn string(text: &str) -> Self {
        Value::String(text.to_owned())
    }

    fn from_text(text: PyStr) -> Self {
        Value::String(text.to_utf8().expect("report text came from Unicode input"))
    }

    fn int(number: i64) -> Self {
        number.into()
    }

    fn flag(value: bool) -> Self {
        Value::Bool(value)
    }

    fn object<'a>(fields: impl IntoIterator<Item = (&'a str, Self)>) -> Self {
        Value::Object(
            fields
                .into_iter()
                .map(|(key, value)| (key.to_owned(), value))
                .collect(),
        )
    }

    fn array(values: Vec<Self>) -> Self {
        Value::Array(values)
    }

    fn field(&self, key: &str) -> Option<&Self> {
        self.as_object()?.get(key)
    }

    fn visit_fields(&self, mut visit: impl FnMut(Option<&str>, &Self) -> Res<()>) -> Res<()> {
        self.as_object()
            .expect("an object")
            .iter()
            .try_for_each(|(key, value)| visit(Some(key), value))
    }

    fn is_object(&self) -> bool {
        Value::is_object(self)
    }

    fn as_array(&self) -> Option<&[Self]> {
        Value::as_array(self).map(Vec::as_slice)
    }

    fn as_text(&self) -> Option<PyStr> {
        self.as_str().map(py)
    }

    fn text_is(&self, expected: &str) -> bool {
        self.as_str() == Some(expected)
    }

    fn is_null(&self) -> bool {
        Value::is_null(self)
    }

    fn truthy(&self) -> bool {
        policy_gate::completion_gate::truthy(Some(self))
    }

    fn type_name(&self) -> &'static str {
        policy_publisher::json::type_name(self)
    }

    fn items(&self) -> Res<std::borrow::Cow<'_, [Self]>> {
        use std::borrow::Cow;
        match self {
            Value::Array(items) => Ok(Cow::Borrowed(items)),
            Value::Object(fields) => Ok(Cow::Owned(
                fields.keys().map(|key| Self::string(key)).collect(),
            )),
            Value::String(text) => Ok(Cow::Owned(
                text.chars()
                    .map(|ch| Value::String(ch.to_string()))
                    .collect(),
            )),
            _ => Err(Failure::new(
                "TypeError",
                &format!("'{}' object is not iterable", self.type_name()),
            )),
        }
    }

    fn length(&self) -> Option<usize> {
        match self {
            Value::Array(items) => Some(items.len()),
            Value::Object(fields) => Some(fields.len()),
            Value::String(text) => Some(text.chars().count()),
            _ => None,
        }
    }

    fn display(&self) -> PyStr {
        display_json(self)
    }

    fn na(&self) -> PyStr {
        na_json(self)
    }

    fn format_number(&self) -> Res<PyStr> {
        let number = match self {
            Value::Number(number) => number.as_f64().expect("finite JSON number"),
            Value::Bool(flag) => f64::from(u8::from(*flag)),
            Value::String(text) => match crate::pynumber::float_from_str(&py(text)) {
                Ok(number) => number,
                Err(error) if error.is_type_or_value_error() => return Ok(lit!("N/A")),
                Err(error) => return Err(error.into()),
            },
            _ => return Ok(lit!("N/A")),
        };
        Ok(py(&format_fixed_decimal(number, 2)))
    }

    fn decimal(&self) -> Res<PyStr> {
        match self {
            Value::Bool(flag) => Ok(py(if *flag { "1" } else { "0" })),
            Value::Number(number) if number.is_f64() => {
                decimal_float(number.as_f64().expect("finite JSON number"))
            }
            Value::Number(number) => Ok(py(&number.to_string())),
            _ => Err(decimal_type_error(self.type_name())),
        }
    }

    fn dumps(&self) -> Res<PyStr> {
        // Markdown embeds the original JSON spelling, including Python float exponents.
        Ok(json_text(self, JsonText::Wire))
    }

    fn same_value(&self, other: &Self) -> bool {
        // A verdict point can historically be a boolean or a float, including in
        // nested arrays and objects. Compare with the original numeric equality.
        match (self, other) {
            (Value::Array(left), Value::Array(right)) => {
                left.len() == right.len()
                    && left
                        .iter()
                        .zip(right)
                        .all(|(left, right)| left.same_value(right))
            }
            (Value::Object(left), Value::Object(right)) => {
                left.len() == right.len()
                    && left.iter().all(|(key, value)| {
                        right.get(key).is_some_and(|other| value.same_value(other))
                    })
            }
            (Value::Number(_) | Value::Bool(_), Value::Number(_) | Value::Bool(_)) => {
                self == other || crate::pydyn::equals(&PyValue::from(self), &PyValue::from(other))
            }
            _ => self == other,
        }
    }

    fn to_legacy(&self) -> std::borrow::Cow<'_, PyValue> {
        std::borrow::Cow::Owned(PyValue::from(self))
    }

    fn as_record_field(&self) -> crate::campaign_record::CampaignField<'_> {
        crate::campaign_record::CampaignField::Native(self)
    }

    fn bench_mode_kind(&self) -> &'static str {
        crate::classify_cell::bench_mode_kind_value(self)
    }
}

impl ReportValue for Record {
    fn null() -> &'static Self {
        &Self::Null
    }

    fn empty_object() -> &'static Self {
        static EMPTY: Record = Record::Object(Vec::new());
        &EMPTY
    }

    fn empty_array() -> &'static Self {
        static EMPTY: Record = Record::Array(Vec::new());
        &EMPTY
    }

    fn string(text: &str) -> Self {
        Self::String(text.to_owned().into())
    }

    fn from_text(text: PyStr) -> Self {
        Self::String(Text::from_code_points(text.code_points().to_vec()))
    }

    fn int(number: i64) -> Self {
        Self::Integer(number.to_string())
    }

    fn flag(value: bool) -> Self {
        Self::Bool(value)
    }

    fn object<'a>(fields: impl IntoIterator<Item = (&'a str, Self)>) -> Self {
        Self::Object(
            fields
                .into_iter()
                .map(|(key, value)| (key.to_owned().into(), value))
                .collect(),
        )
    }

    fn array(values: Vec<Self>) -> Self {
        Self::Array(values)
    }

    fn field(&self, key: &str) -> Option<&Self> {
        self.get(key)
    }

    fn visit_fields(&self, mut visit: impl FnMut(Option<&str>, &Self) -> Res<()>) -> Res<()> {
        self.members()
            .iter()
            .try_for_each(|(key, value)| visit(key.as_str(), value))
    }

    fn is_object(&self) -> bool {
        matches!(self, Self::Object(_))
    }

    fn as_array(&self) -> Option<&[Self]> {
        Record::items(self)
    }

    fn as_text(&self) -> Option<PyStr> {
        CampaignField::Open(self).text_points()
    }

    fn is_null(&self) -> bool {
        matches!(self, Self::Null)
    }

    fn truthy(&self) -> bool {
        CampaignField::Open(self).truthy()
    }

    fn type_name(&self) -> &'static str {
        Record::type_name(self)
    }

    fn items(&self) -> Res<std::borrow::Cow<'_, [Self]>> {
        use std::borrow::Cow;
        match self {
            Self::Array(items) => Ok(Cow::Borrowed(items)),
            Self::Object(fields) => Ok(Cow::Owned(
                fields
                    .iter()
                    .map(|(key, _)| Self::String(key.clone()))
                    .collect(),
            )),
            Self::String(text) => Ok(Cow::Owned(
                text.code_points()
                    .map(|point| Self::String(Text::from_code_points(vec![point])))
                    .collect(),
            )),
            _ => Err(Failure::new(
                "TypeError",
                &format!("'{}' object is not iterable", self.type_name()),
            )),
        }
    }

    fn length(&self) -> Option<usize> {
        CampaignField::Open(self).length()
    }

    fn display(&self) -> PyStr {
        CampaignField::Open(self).display_text()
    }

    fn na(&self) -> PyStr {
        if self.is_missing() {
            lit!("N/A")
        } else {
            self.display()
        }
    }

    fn format_number(&self) -> Res<PyStr> {
        format_report_number(CampaignField::Open(self))
    }

    fn decimal(&self) -> Res<PyStr> {
        match self {
            Self::Bool(flag) => Ok(py(if *flag { "1" } else { "0" })),
            Self::Integer(number) => Ok(py(number)),
            Self::Float(number) => decimal_float(*number),
            _ => Err(decimal_type_error(self.type_name())),
        }
    }

    fn dumps(&self) -> Res<PyStr> {
        CampaignField::Open(self)
            .dumps_compact()
            .map_err(report_dump_error)
    }

    fn same_value(&self, other: &Self) -> bool {
        CampaignField::Open(self).same_value(CampaignField::Open(other))
    }

    fn bench_mode_kind(&self) -> &'static str {
        crate::classify_cell::bench_mode_kind_field(CampaignField::Open(self))
    }

    fn to_legacy(&self) -> std::borrow::Cow<'_, PyValue> {
        std::borrow::Cow::Owned(CampaignField::Open(self).to_wire())
    }

    fn as_record_field(&self) -> CampaignField<'_> {
        CampaignField::Open(self)
    }
}

impl ReportValue for PyValue {
    fn null() -> &'static Self {
        static NULL: PyValue = PyValue::None;
        &NULL
    }

    fn empty_object() -> &'static Self {
        static EMPTY: std::sync::LazyLock<PyValue> =
            std::sync::LazyLock::new(|| PyValue::Dict(Default::default()));
        &EMPTY
    }

    fn empty_array() -> &'static Self {
        static EMPTY: PyValue = PyValue::List(Vec::new());
        &EMPTY
    }

    fn string(text: &str) -> Self {
        PyValue::str(text)
    }

    fn from_text(text: PyStr) -> Self {
        PyValue::Str(text)
    }

    fn int(number: i64) -> Self {
        PyValue::int(number)
    }

    fn flag(value: bool) -> Self {
        PyValue::Bool(value)
    }

    fn object<'a>(fields: impl IntoIterator<Item = (&'a str, Self)>) -> Self {
        let mut map = crate::pyvalue::PyDict::new();
        for (key, value) in fields {
            map.set(key, value);
        }
        PyValue::Dict(map)
    }

    fn array(values: Vec<Self>) -> Self {
        PyValue::List(values)
    }

    fn field(&self, key: &str) -> Option<&Self> {
        crate::pydyn::as_get_target(self).ok()?.get(key)
    }

    fn visit_fields(&self, mut visit: impl FnMut(Option<&str>, &Self) -> Res<()>) -> Res<()> {
        crate::pydyn::as_get_target(self)?
            .iter()
            .try_for_each(|(key, value)| visit(key.to_utf8().as_deref(), value))
    }

    fn is_object(&self) -> bool {
        matches!(self.peel(), PyValue::Dict(_))
    }

    fn as_array(&self) -> Option<&[Self]> {
        match self.peel() {
            PyValue::List(items) => Some(items),
            _ => None,
        }
    }

    fn as_text(&self) -> Option<PyStr> {
        match self.peel() {
            PyValue::Str(text) => Some(text.clone()),
            _ => None,
        }
    }

    fn is_null(&self) -> bool {
        matches!(self.peel(), PyValue::None)
    }

    fn truthy(&self) -> bool {
        self.is_truthy()
    }

    fn type_name(&self) -> &'static str {
        PyValue::type_name(self)
    }

    fn required(&self, key: &str) -> Res<&Self> {
        crate::pydyn::subscript(self, key)
    }

    fn items(&self) -> Res<std::borrow::Cow<'_, [Self]>> {
        use crate::pydyn::Items;
        use std::borrow::Cow;
        match crate::pydyn::iterate_borrowed(self)? {
            Items::Borrowed(items) => Ok(Cow::Borrowed(items)),
            Items::Built(items) => Ok(Cow::Owned(items)),
        }
    }

    fn length(&self) -> Option<usize> {
        match self.peel() {
            PyValue::List(items) | PyValue::Tuple(items) => Some(items.len()),
            PyValue::Dict(fields) => Some(fields.len()),
            PyValue::Str(text) => Some(text.len()),
            PyValue::Bytes(bytes) => Some(bytes.len()),
            _ => None,
        }
    }

    fn display(&self) -> PyStr {
        display(self)
    }

    fn na(&self) -> PyStr {
        na(self)
    }

    fn format_number(&self) -> Res<PyStr> {
        fnum_default(self)
    }

    fn decimal(&self) -> Res<PyStr> {
        match self.peel() {
            PyValue::Int(number) => Ok(py(&number.to_string())),
            PyValue::Bool(flag) => Ok(py(if *flag { "1" } else { "0" })),
            PyValue::Float(number) => decimal_float(*number),
            _ => Err(decimal_type_error(self.type_name())),
        }
    }

    fn dumps(&self) -> Res<PyStr> {
        self.dumps_unicode().map_err(report_dump_error)
    }

    fn same_value(&self, other: &Self) -> bool {
        crate::pydyn::equals(self, other)
    }

    fn to_legacy(&self) -> std::borrow::Cow<'_, PyValue> {
        std::borrow::Cow::Borrowed(self)
    }

    fn as_record_field(&self) -> crate::campaign_record::CampaignField<'_> {
        crate::campaign_record::CampaignField::Wire(self)
    }

    fn bench_mode_kind(&self) -> &'static str {
        crate::classify_cell::bench_mode_kind(self)
    }
}

fn decimal_type_error(kind: &str) -> Failure {
    Failure::new(
        "TypeError",
        &format!("%d format: a real number is required, not {kind}"),
    )
}

fn decimal_float(number: f64) -> Res<PyStr> {
    if number.is_nan() {
        return Err(Failure::new(
            "ValueError",
            "cannot convert float NaN to integer",
        ));
    }
    if number.is_infinite() {
        return Err(Failure::new(
            "OverflowError",
            "cannot convert float infinity to integer",
        ));
    }
    let integer = crate::pynumber::int_from_float(number).map_err(Failure::from)?;
    Ok(py(&integer.to_string()))
}

pub(crate) fn join_text(separator: &str, lines: impl IntoIterator<Item = PyStr>) -> PyStr {
    let mut text = PyStr::default();
    for (index, line) in lines.into_iter().enumerate() {
        if index != 0 {
            text.push_str(separator);
        }
        text.push_py(&line);
    }
    text
}

pub(crate) fn join_report_items<V: ReportValue>(separator: &str, value: &V) -> Res<PyStr> {
    let items = value
        .items()
        .map_err(|_| Failure::new("TypeError", "can only join an iterable"))?;
    let strings = items.iter().enumerate().map(|(index, item)| {
        item.as_text().ok_or_else(|| {
            Failure::new(
                "TypeError",
                &format!(
                    "sequence item {index}: expected str instance, {} found",
                    item.type_name()
                ),
            )
        })
    });
    Ok(join_text(separator, strings.collect::<Res<Vec<_>>>()?))
}

pub(crate) fn native_inputs<const N: usize>(inputs: [&PyValue; N]) -> Option<[Value; N]> {
    let mut native = [const { Value::Null }; N];
    for (output, input) in native.iter_mut().zip(inputs) {
        *output = Value::try_from(input).ok()?;
    }
    Some(native)
}
