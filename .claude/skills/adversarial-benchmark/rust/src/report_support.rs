//! Shared building blocks of the report, certificate, map and naming ports: the value formatters the renderers
//! use (`na`, `fnum`, `scalar`, table cells), the small text readers (`_read_text`, the two key lookups, the
//! manifest path labels), the JSON loader that ends the program with status 2, and the repository-root walk.
//!
//! Report values use ordered JSON records. A wrong-typed argument fails with the exception
//! CPython raises, and text read from files keeps universal-newline translation and the decoder's error handling.
use crate::error::ErrorKind;

use agent_runtime_support::decimal;

use crate::campaign_record::{CampaignField, CampaignRecord};
use crate::cli::os_error_text;
use crate::guidellm::Failure;
use crate::ospath;
use crate::pyfs;
use crate::wire_text::{os_text, wire_text, WireText, WireTextExt as _};
use agent_runtime_support::json::wire::{EncodeError, Record, Text};
use agent_runtime_support::repr_text::{exact, format_fixed_decimal};
use agent_runtime_support::serde_json::Value;

mod float_format;
use self::float_format::{float_remainder, percent_float};

pub type Res<T> = Result<T, Failure>;

pub fn py(text: &str) -> WireText {
    wire_text(text)
}

/// Text used by the existing reports for S1 JSON values. Only nested strings are quoted.
pub(crate) fn display_json(value: &Value) -> String {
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
pub(crate) fn json_text(value: &Value, style: JsonText) -> String {
    format_json_text(value, style, None).expect("unbounded JSON layout")
}

/// The CLI pretty encoder has the same generator and float-call limits as the wire encoder.
pub(crate) fn cli_pretty_json(value: &Value) -> Result<String, EncodeError> {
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
) -> Result<String, EncodeError> {
    fn write_string(value: &str, text: &mut String, style: JsonText) {
        if style == JsonText::Display {
            text.push_str(&exact::repr_str(value));
        } else {
            agent_runtime_support::json::wire::push_json_str(
                text,
                value,
                matches!(
                    style,
                    JsonText::AsciiWire | JsonText::AsciiTight | JsonText::AsciiSorted
                ),
            );
        }
    }

    fn newline(text: &mut String, depth: usize) {
        text.push('\n');
        for _ in 0..depth {
            text.push_str("  ");
        }
    }

    fn separator(text: &mut String, position: usize, depth: usize, style: JsonText) {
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
        text: &mut String,
        depth: usize,
        style: JsonText,
        max_depth: Option<usize>,
    ) -> Result<(), EncodeError> {
        if max_depth.is_some_and(|limit| {
            depth >= limit
                && (value.is_array()
                    || value.is_object()
                    || value.as_number().is_some_and(|number| number.is_f64()))
        }) {
            return Err(EncodeError::TooDeep);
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
                text.push('[');
                for (position, item) in items.iter().enumerate() {
                    separator(text, position, depth + 1, style);
                    write(item, text, depth + 1, style, max_depth)?;
                }
                if style == JsonText::Pretty && !items.is_empty() {
                    newline(text, depth);
                }
                text.push(']');
            }
            Value::Object(fields) => {
                text.push('{');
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
                text.push('}');
            }
        }
        Ok(())
    }
    let mut text = String::default();
    write(value, &mut text, 0, style, max_depth)?;
    Ok(text)
}

/// `SystemExit(code)` as the failure the API transport reports (`type` `SystemExit`, `message` the code).
pub fn system_exit(code: i32) -> Failure {
    Failure::Exit(code)
}

/// What a program writes to `sys.stderr` while it runs. Kept apart from stdout so a failing call still reports
/// everything written before it failed.
#[derive(Default, Clone)]
pub struct Diagnostics {
    text: WireText,
}

impl Diagnostics {
    pub fn write(&mut self, text: &WireText) {
        self.text.push_text(text);
    }

    pub fn write_str(&mut self, text: &str) {
        self.text.push_str(text);
    }

    pub fn text(&self) -> &WireText {
        &self.text
    }

    pub fn into_text(self) -> WireText {
        self.text
    }
}

/// `text.strip().upper()` is one of the given upper-case ASCII spellings (no non-ASCII character upper-cases to an
/// ASCII letter or `/`, so comparing the ASCII-folded form is exact). Nothing is allocated.
fn stripped_upper_is(text: &WireText, spellings: &[&str]) -> bool {
    let points = text.code_points().collect::<Vec<_>>();
    let start = points
        .iter()
        .position(|&p| !char::from_u32(p).is_some_and(char::is_whitespace))
        .unwrap_or(points.len());
    let end = points
        .iter()
        .rposition(|&p| !char::from_u32(p).is_some_and(char::is_whitespace))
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

pub(crate) fn na_field(value: CampaignField<'_>) -> WireText {
    if value.is_null()
        || value
            .text_points()
            .is_some_and(|text| stripped_upper_is(&text, &["", "NA", "N/A"]))
    {
        WireText::from("N/A")
    } else {
        value.display_text()
    }
}

pub(crate) fn na_json(value: &Value) -> WireText {
    let missing = value.is_null()
        || value.as_str().is_some_and(|text| {
            let text = text.trim_matches(|ch: char| ch.is_whitespace());
            text.is_empty() || text.eq_ignore_ascii_case("NA") || text.eq_ignore_ascii_case("N/A")
        });
    if missing {
        WireText::from("N/A")
    } else {
        display_json(value).into()
    }
}

fn collapse_cell(shown: WireText) -> WireText {
    if let Some(text) = shown.as_str() {
        let mut out = String::with_capacity(text.len());
        for word in text
            .split(char::is_whitespace)
            .filter(|word| !word.is_empty())
        {
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(&word.replace('|', "\\|"));
        }
        return out.into();
    }
    let mut out: Vec<u32> = Vec::with_capacity(shown.code_point_len());
    let mut first = true;
    for word in shown
        .code_points()
        .collect::<Vec<_>>()
        .split(|&p| char::from_u32(p).is_some_and(char::is_whitespace))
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
    WireText::from_code_points(out)
}

pub(crate) fn format_numeric(
    value: CampaignField<'_>,
    fmt: CampaignField<'_>,
    suffix: CampaignField<'_>,
) -> Res<CampaignRecord> {
    let not_available = || Ok(CampaignRecord::from_text(WireText::from("N/A")));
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
        head.push_text(&tail);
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
    matches!(failure.class(), "TypeError" | "ValueError")
}

fn format_report_number(value: CampaignField<'_>) -> Res<WireText> {
    match value.coerce_float() {
        Ok(number) => Ok(py(&format_fixed_decimal(number, 2))),
        Err(error) if error.is_type_or_value_error() => Ok(WireText::from("N/A")),
        Err(error) => Err(error.into()),
    }
}

fn yaml_scalar_text(text: WireText) -> WireText {
    if stripped_upper_is(&text, &["", "NA"]) {
        return WireText::from("N/A");
    }
    let needs_quote = text
        .code_points()
        .collect::<Vec<_>>()
        .iter()
        .any(|&p| matches!(char::from_u32(p), Some(':' | '#' | ' ' | '\'' | '"')));
    if needs_quote {
        let digits_only: Vec<u32> = text
            .code_points()
            .filter(|&p| p != u32::from('.') && p != u32::from('-'))
            .collect();
        let is_plain_number = !digits_only.is_empty()
            && digits_only
                .iter()
                .copied()
                .all(|point| char::from_u32(point).is_some_and(decimal::is_digit));
        if !is_plain_number {
            let mut out = vec![u32::from('"')];
            for p in text.code_points() {
                if p == u32::from('"') {
                    out.push(u32::from('\\'));
                }
                out.push(p);
            }
            out.push(u32::from('"'));
            return WireText::from_code_points(out);
        }
    }
    text
}

// ── paths ─────────────────────────────────────────────────────────────────────

/// `os.stat(value)`'s argument check for a value that is not a string: integers are file descriptors (never a
/// directory here), anything else is the `TypeError` `os.path.isdir` lets through.
pub(crate) fn stat_path_argument(kind: &str) -> Res<()> {
    match kind {
        "int" | "bool" => Ok(()),
        other => Err(Failure::builtin(
            ErrorKind::TypeError,
            &format!(
                "stat: path should be string, bytes, os.PathLike or integer, not {}",
                other
            ),
        )),
    }
}

fn current_directory() -> WireText {
    use std::os::unix::ffi::OsStrExt;
    std::env::current_dir()
        .map(|dir| os_text(dir.as_os_str().as_bytes()))
        .unwrap_or_default()
}

/// `repo_root(start)`: the nearest ancestor of `abspath(start)` holding a `.git` directory, else the working
/// directory. (The original loops forever on a path whose parent is itself, such as `//x`; this stops and returns
/// the working directory.)
pub(crate) fn repo_root(start: &impl ReportValue) -> Res<WireText> {
    let mut directory = ospath::abspath(&ospath::fspath_field(start.as_record_field())?)?;
    while !directory.matches_text("/") {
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
fn universal_newlines(points: Vec<u32>) -> WireText {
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
    WireText::from_code_points(out)
}

/// `open(path, encoding="utf-8", errors="ignore").read()`: undecodable bytes are dropped.
pub fn lossy_text_ignoring_errors(bytes: &[u8]) -> WireText {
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
pub fn lossy_text_replacing_errors(bytes: &[u8]) -> WireText {
    let text = String::from_utf8_lossy(bytes);
    universal_newlines(text.chars().map(u32::from).collect())
}

/// `_read_text(path)`: the file's text (undecodable bytes replaced), or `""` for anything that is an `OSError` or a
/// `TypeError` (a missing file, a directory, a path that is not text).
pub(crate) fn read_text_or_empty(path: &impl ReportValue) -> Res<WireText> {
    let Ok(path) = ospath::fspath_field(path.as_record_field()) else {
        return Ok(WireText::default());
    };
    match pyfs::read_bytes(&path) {
        Ok(bytes) => Ok(lossy_text_replacing_errors(&bytes)),
        Err(failure @ Failure::Builtin(ErrorKind::ValueError, _)) => Err(failure),
        Err(_) => Ok(WireText::default()),
    }
}

/// `open(path, encoding="utf-8").read()` with strict decoding: `Ok(None)` for an `OSError`, the decoder's failure
/// otherwise.
pub(crate) fn read_text_strict_or_none(path: &impl ReportValue) -> Res<Option<WireText>> {
    let path = ospath::fspath_field(path.as_record_field())?;
    match pyfs::read_bytes(&path) {
        Ok(bytes) => crate::captured_process::captured_text(&bytes).map(Some),
        Err(failure @ Failure::Builtin(ErrorKind::ValueError, _)) => Err(failure),
        Err(_) => Ok(None),
    }
}

fn read_report_bytes(path: &WireText) -> Res<Vec<u8>> {
    match path.to_utf8() {
        Some(path) => pyfs::read_bytes_utf8(&path),
        None => pyfs::read_bytes(path),
    }
}

fn parse_report_record(bytes: &[u8]) -> Res<CampaignRecord> {
    CampaignRecord::parse_file(bytes)
        .map_err(|error| crate::repeat_api_cli::wire_load_failure(&error))
}

pub(crate) fn read_report_record(path: &WireText) -> Res<CampaignRecord> {
    parse_report_record(&read_report_bytes(path)?)
}

pub(crate) fn load_report_record_or_exit(
    path: &WireText,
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
pub(crate) fn load_json_or_exit(
    path: &Record,
    tag: &str,
    label: &Record,
    diagnostics: &mut Diagnostics,
) -> Res<Record> {
    let result = ospath::fspath_field(CampaignField::Open(path))
        .and_then(|path| load_report_file(&path, parse_report_record))
        .map(CampaignRecord::into_open);
    report_load_outcome(result, tag, || label.display(), diagnostics)
}

fn load_report_file<T>(path: &WireText, decode: impl FnOnce(&[u8]) -> Res<T>) -> Res<T> {
    let bytes = read_report_bytes(path).map_err(|failure| {
        if !matches!(failure, Failure::Builtin(ErrorKind::ValueError, _)) {
            // Keep the historical second read for the str(OSError) diagnostic.
            if let Some(error) = pyfs::os_string(path)
                .ok()
                .and_then(|os| std::fs::read(os).err())
            {
                return failure.with_diagnostic(os_error_text(&error, path));
            }
        }
        failure
    })?;
    decode(&bytes)
}

fn report_load_outcome<T>(
    result: Res<T>,
    tag: &str,
    label: impl FnOnce() -> WireText,
    diagnostics: &mut Diagnostics,
) -> Res<T> {
    let failure = match result {
        Ok(document) => return Ok(document),
        Err(failure) => failure,
    };
    let mut line = py(tag);
    line.push_str(" ERROR ");
    line.push_text(&label());
    line.push_str(": ");
    line.push_text(&crate::wire_text::wire_text(&failure.message()));
    line.push_str("\n");
    diagnostics.write(&line);
    Err(system_exit(2))
}

// ── key lookups in YAML-ish and env-ish text ──────────────────────────────────

fn at_line_start(text: &[u32], position: usize) -> bool {
    position == 0 || text[position - 1] == 10
}

fn skip_space(text: &[u32], mut position: usize) -> usize {
    while position < text.len() && char::from_u32(text[position]).is_some_and(char::is_whitespace) {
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
fn unquoted(points: &[u32]) -> WireText {
    let stripped = WireText::from_code_points(points.to_vec()).strip();
    let points = stripped.code_points().collect::<Vec<_>>();
    let inner = strip_quote_chars(&points, u32::from('"'));
    WireText::from_code_points(strip_quote_chars(inner, u32::from('\'')).to_vec())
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
pub fn grep_yaml(text: &WireText, key: &WireText) -> Option<WireText> {
    let text = text.code_points().collect::<Vec<_>>();
    for start in (0..=text.len()).filter(|&p| at_line_start(&text, p)) {
        let Some((value_max, value_min)) =
            after_key_and_separator(&text, start, &key.code_points().collect::<Vec<_>>(), ':')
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
pub fn grep_env(text: &WireText, key: &WireText) -> Option<WireText> {
    let text = text.code_points().collect::<Vec<_>>();
    for start in (0..=text.len()).filter(|&p| at_line_start(&text, p)) {
        let Some((value_start, _)) =
            after_key_and_separator(&text, start, &key.code_points().collect::<Vec<_>>(), '=')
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
pub(crate) fn manifest_path_labels(
    manifest_path: &impl ReportValue,
) -> Res<Vec<(WireText, WireText)>> {
    let Some(text) = read_text_strict_or_none(manifest_path)? else {
        return Ok(Vec::new());
    };
    let text = text.code_points().collect::<Vec<_>>();
    let mut found: Vec<(WireText, WireText)> = Vec::new();
    let mut position = 0;
    while position <= text.len() {
        if !at_line_start(&text, position) {
            position += 1;
            continue;
        }
        match label_match_at(&text, position) {
            Some((name, value, end)) => {
                let mut prefix = value.to_vec();
                while prefix.last() == Some(&u32::from('/')) {
                    prefix.pop();
                }
                let mut label = WireText::from("<manifest.");
                label.push_text(&WireText::from_code_points(name.to_vec()));
                label.push_str(">");
                found.push((WireText::from_code_points(prefix), label));
                position = end;
            }
            None => position += 1,
        }
    }
    found.sort_by_key(|(prefix, _)| std::cmp::Reverse(prefix.code_point_len()));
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
    let is_value_char = |p: u32| {
        p != u32::from('"')
            && p != u32::from('#')
            && !char::from_u32(p).is_some_and(char::is_whitespace)
    };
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
    fn from_text(text: WireText) -> Self;
    fn int(number: i64) -> Self;
    fn flag(value: bool) -> Self;
    fn object<'a>(fields: impl IntoIterator<Item = (&'a str, Self)>) -> Self;
    fn array(values: Vec<Self>) -> Self;

    fn field(&self, key: &str) -> Option<&Self>;
    fn entries(&self) -> Vec<(WireText, &Self)>;
    fn visit_fields(&self, visit: impl FnMut(Option<&str>, &Self) -> Res<()>) -> Res<()>;
    fn is_object(&self) -> bool;
    fn as_array(&self) -> Option<&[Self]>;
    fn as_text(&self) -> Option<WireText>;
    fn is_null(&self) -> bool;
    fn truthy(&self) -> bool;
    fn type_name(&self) -> &'static str;
    fn items(&self) -> Res<std::borrow::Cow<'_, [Self]>>;
    fn length(&self) -> Option<usize>;
    fn display(&self) -> WireText;
    fn na(&self) -> WireText;
    fn format_number(&self) -> Res<WireText>;
    fn decimal(&self) -> Res<WireText>;
    fn dumps(&self) -> Res<WireText>;
    fn same_value(&self, other: &Self) -> bool;
    fn bench_mode_kind(&self) -> &'static str;
    fn as_record_field(&self) -> crate::campaign_record::CampaignField<'_>;

    fn checked_field(&self, key: &str) -> Res<Option<&Self>> {
        if self.is_object() {
            Ok(self.field(key))
        } else {
            Err(Failure::builtin(
                ErrorKind::AttributeError,
                &format!("'{}' object has no attribute 'get'", self.type_name()),
            ))
        }
    }

    fn required(&self, key: &str) -> Res<&Self> {
        match self.type_name() {
            "dict" => self.field(key).ok_or_else(|| {
                Failure::builtin(
                    ErrorKind::KeyError,
                    &agent_runtime_support::repr_text::exact::repr_str(key),
                )
            }),
            "list" => Err(Failure::builtin(
                ErrorKind::TypeError,
                "list indices must be integers or slices, not str",
            )),
            "str" => Err(Failure::builtin(
                ErrorKind::TypeError,
                "string indices must be integers, not 'str'",
            )),
            kind => Err(Failure::builtin(
                ErrorKind::TypeError,
                &format!("'{kind}' object is not subscriptable"),
            )),
        }
    }

    fn get_or_null(&self, key: &str) -> Res<&Self> {
        Ok(self.checked_field(key)?.unwrap_or_else(|| Self::null()))
    }

    fn text_is(&self, expected: &str) -> bool {
        self.as_text()
            .is_some_and(|text| text.matches_text(expected))
    }

    fn table_cell(&self) -> WireText {
        collapse_cell(self.na())
    }

    fn na_with_suffix(&self, suffix: &str) -> WireText {
        if self.is_missing() {
            return WireText::from("N/A");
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

    fn yaml_scalar(&self) -> WireText {
        match self.type_name() {
            "NoneType" => WireText::from("N/A"),
            "bool" if self.truthy() => WireText::from("true"),
            "bool" => WireText::from("false"),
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

    fn from_text(text: WireText) -> Self {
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

    fn entries(&self) -> Vec<(WireText, &Self)> {
        self.as_object()
            .into_iter()
            .flatten()
            .map(|(key, value)| (wire_text(key), value))
            .collect()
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

    fn as_text(&self) -> Option<WireText> {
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
            _ => Err(Failure::builtin(
                ErrorKind::TypeError,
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

    fn display(&self) -> WireText {
        display_json(self).into()
    }

    fn na(&self) -> WireText {
        na_json(self)
    }

    fn format_number(&self) -> Res<WireText> {
        let number = match self {
            Value::Number(number) => number.as_f64().expect("finite JSON number"),
            Value::Bool(flag) => f64::from(u8::from(*flag)),
            Value::String(text) => match agent_runtime_support::decimal::float_from_text(text) {
                Ok(number) => number,
                Err(error) if error.is_type_or_value_error() => return Ok(WireText::from("N/A")),
                Err(error) => return Err(error.into()),
            },
            _ => return Ok(WireText::from("N/A")),
        };
        Ok(py(&format_fixed_decimal(number, 2)))
    }

    fn decimal(&self) -> Res<WireText> {
        match self {
            Value::Bool(flag) => Ok(py(if *flag { "1" } else { "0" })),
            Value::Number(number) if number.is_f64() => {
                decimal_float(number.as_f64().expect("finite JSON number"))
            }
            Value::Number(number) => Ok(py(&number.to_string())),
            _ => Err(decimal_type_error(self.type_name())),
        }
    }

    fn dumps(&self) -> Res<WireText> {
        // Markdown embeds the original JSON spelling, including Python float exponents.
        Ok(json_text(self, JsonText::Wire).into())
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
                use crate::campaign_record::CampaignField;

                CampaignField::Native(self)
                    .number()
                    .zip(CampaignField::Native(other).number())
                    .is_some_and(|(left, right)| {
                        left.order(&right).is_some_and(std::cmp::Ordering::is_eq)
                    })
            }
            _ => self == other,
        }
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

    fn from_text(text: WireText) -> Self {
        Self::String(Text::from_code_points(text.code_points().collect()))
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

    fn entries(&self) -> Vec<(WireText, &Self)> {
        self.members()
            .iter()
            .map(|(key, value)| {
                (
                    WireText::from_code_points(key.code_points().collect()),
                    value,
                )
            })
            .collect()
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

    fn as_text(&self) -> Option<WireText> {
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
            _ => Err(Failure::builtin(
                ErrorKind::TypeError,
                &format!("'{}' object is not iterable", self.type_name()),
            )),
        }
    }

    fn length(&self) -> Option<usize> {
        CampaignField::Open(self).length()
    }

    fn display(&self) -> WireText {
        CampaignField::Open(self).display_text()
    }

    fn na(&self) -> WireText {
        if self.is_missing() {
            WireText::from("N/A")
        } else {
            self.display()
        }
    }

    fn format_number(&self) -> Res<WireText> {
        format_report_number(CampaignField::Open(self))
    }

    fn decimal(&self) -> Res<WireText> {
        match self {
            Self::Bool(flag) => Ok(py(if *flag { "1" } else { "0" })),
            Self::Integer(number) => Ok(py(number)),
            Self::Float(number) => decimal_float(*number),
            _ => Err(decimal_type_error(self.type_name())),
        }
    }

    fn dumps(&self) -> Res<WireText> {
        crate::campaign_record::dump_open(self, None, false, false)
            .map_err(crate::campaign_record::record_encode_failure)
    }

    fn same_value(&self, other: &Self) -> bool {
        CampaignField::Open(self).same_value(CampaignField::Open(other))
    }

    fn bench_mode_kind(&self) -> &'static str {
        crate::classify_cell::bench_mode_kind_field(CampaignField::Open(self))
    }

    fn as_record_field(&self) -> CampaignField<'_> {
        CampaignField::Open(self)
    }
}

fn decimal_type_error(kind: &str) -> Failure {
    Failure::builtin(
        ErrorKind::TypeError,
        &format!("%d format: a real number is required, not {kind}"),
    )
}

fn decimal_float(number: f64) -> Res<WireText> {
    if number.is_nan() {
        return Err(Failure::builtin(
            ErrorKind::ValueError,
            "cannot convert float NaN to integer",
        ));
    }
    if number.is_infinite() {
        return Err(Failure::builtin(
            ErrorKind::OverflowError,
            "cannot convert float infinity to integer",
        ));
    }
    let integer = agent_runtime_support::decimal::int_from_float(number).map_err(Failure::from)?;
    Ok(py(&integer.to_string()))
}

pub(crate) fn join_text(separator: &str, lines: impl IntoIterator<Item = WireText>) -> WireText {
    let mut text = WireText::default();
    for (index, line) in lines.into_iter().enumerate() {
        if index != 0 {
            text.push_str(separator);
        }
        text.push_text(&line);
    }
    text
}

pub(crate) fn join_report_items<V: ReportValue>(separator: &str, value: &V) -> Res<WireText> {
    let items = value
        .items()
        .map_err(|_| Failure::builtin(ErrorKind::TypeError, "can only join an iterable"))?;
    let strings = items.iter().enumerate().map(|(index, item)| {
        item.as_text().ok_or_else(|| {
            Failure::builtin(
                ErrorKind::TypeError,
                &format!(
                    "sequence item {index}: expected str instance, {} found",
                    item.type_name()
                ),
            )
        })
    });
    Ok(join_text(separator, strings.collect::<Res<Vec<_>>>()?))
}
