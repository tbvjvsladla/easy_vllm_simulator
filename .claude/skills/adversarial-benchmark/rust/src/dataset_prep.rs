//! Rust port of `adversarial-benchmark/scripts/dataset_prep.py` (the full-bench dataset axis): the pure helpers and the
//! two file readers the commands are built from. The commands themselves are in [`crate::dataset_commands`], the
//! command line in [`crate::dataset_prep_cli`], the Rust-only transport in [`crate::dataset_prep_api`].
//!
//! Everything follows the original's Python semantics on dynamically typed input (JSON fields are whatever the
//! document holds): `isinstance(c, int)` accepts a `bool`, a dictionary keeps the first of two equal keys (`True` and
//! `1`), `c == target` accepts a float equal to an integer, and every failing operation raises the exception
//! (class and message) CPython raises. Paths are `pathlib` paths: their text is normalised and an `OSError` names the
//! normalised text.

use crate::campaign_record::{CampaignField as JsonField, CampaignRecord as JsonRecord};
use crate::guidellm::Failure;
use crate::pyfs;
use crate::pyjson::{decode_file_text, loads_text_objects, LoadError};
use crate::pyops::{compare, subtract, Compare};
use crate::pysort::py_eq;
use agent_runtime_support::text::CodePointString as PyStr;
use crate::pyvalue::{DumpError, PyValue};
use crate::repeat_api_cli::load_failure;
use crate::report_support::{json_text, JsonText};
use agent_runtime_support::serde_json::Value;
use num_bigint::BigInt;
use num_traits::ToPrimitive;
use ring::digest::{Context, SHA256};
use std::borrow::Cow;
use std::collections::HashMap;

/// The prepared dataset and its key record inside a cache folder.
pub const PREP_NAME: &str = "prepared.jsonl";
pub const PREP_META: &str = "prepared_meta.json";
/// The columns `guidellm preprocess` adds.
pub const PROMPT_COUNT_COL: &str = "prompt_tokens_count";
pub const OUTPUT_COUNT_COL: &str = "output_tokens_count";
/// A target length farther than this from the requested one means the preprocessing missed it.
const TARGET_TOLERANCE: i64 = 8;

/// Where the original program writes `sys.stdout` and `sys.stderr` while a command runs.
pub trait Console {
    /// `print(line)`: the text is encoded for the stream first, so a lone surrogate is a `UnicodeEncodeError`.
    fn print(&mut self, line: &PyStr) -> Result<(), Failure>;
    /// `sys.stdout.write(text)`: the text as it is, no newline added (a partial line stays partial).
    fn write(&mut self, text: &PyStr) -> Result<(), Failure>;
    /// `sys.stdout.flush()`.
    fn flush(&mut self) -> Result<(), Failure>;
    /// `parser.print_help()`: one write of the whole text.
    fn help(&mut self, text: &str);
    /// `sys.stderr.write(text)`.
    fn error(&mut self, text: &PyStr);
}

/// A console that keeps what was written (the transport and the self-test use it).
#[derive(Default)]
pub struct Recorder {
    pub stdout: PyStr,
    pub stderr: PyStr,
}

impl Console for Recorder {
    fn flush(&mut self) -> Result<(), Failure> {
        Ok(())
    }

    fn write(&mut self, text: &PyStr) -> Result<(), Failure> {
        if let Err(failure) = text.to_surrogateescape_bytes() {
            return Err(Failure::new("UnicodeEncodeError", &failure.message()));
        }
        self.stdout.push_py(text);
        Ok(())
    }

    fn print(&mut self, line: &PyStr) -> Result<(), Failure> {
        if let Err(failure) = line.to_surrogateescape_bytes() {
            return Err(Failure::new("UnicodeEncodeError", &failure.message()));
        }
        self.stdout.push_py(line);
        self.stdout.push_str("\n");
        Ok(())
    }

    fn help(&mut self, text: &str) {
        self.stdout.push_str(text);
    }

    fn error(&mut self, text: &PyStr) {
        self.stderr.push_py(text);
    }
}

// ── Python plumbing shared by the commands ──────────────────────────────────────

/// `_die(rc, msg)`: the message on standard error, then `SystemExit(rc)`.
pub(crate) fn die(console: &mut dyn Console, rc: i32, message: &PyStr) -> Failure {
    let mut text = PyStr::new("[dataset_prep] ");
    text.push_py(message);
    text.push_str("\n");
    console.error(&text);
    Failure::new("SystemExit", &rc.to_string())
}

/// `Path(value)` rendered as `str(path)`: only a string (or path-like) is accepted, and the text is normalised.
pub(crate) fn path_text(value: &PyValue) -> Result<PyStr, Failure> {
    match value.peel() {
        PyValue::Str(text) => Ok(pyfs::normalize(text)),
        other => Err(Failure::new(
            "TypeError",
            &format!(
                "argument should be a str or an os.PathLike object where __fspath__ returns a str, not {}",
                PyStr::new(other.type_name()).repr()
            ),
        )),
    }
}

/// `Path.name`.
pub(crate) fn path_name(path: &PyStr) -> PyStr {
    let points = path.code_points();
    if points == [u32::from('.')] {
        return PyStr::default();
    }
    let start = points
        .iter()
        .rposition(|&point| point == u32::from('/'))
        .map_or(0, |at| at + 1);
    PyStr::from_code_points(points[start..].to_vec())
}

/// `Path / name` for a name that holds no separator.
pub(crate) fn child_path(base: &PyStr, name: &PyStr) -> PyStr {
    pyfs::join_text(base, name)
}

pub(crate) fn dump_failure(error: DumpError) -> Failure {
    let text = error.to_string();
    let prefix = format!("{}: ", error.python_type());
    Failure::new(
        error.python_type(),
        text.strip_prefix(&prefix).unwrap_or(&text),
    )
}

/// `json.dumps(value, ensure_ascii=False, indent=2) + "\n"`.
pub(crate) fn pretty_document(value: &JsonRecord) -> Result<PyStr, Failure> {
    let mut text = value.dumps_pretty().map_err(dump_failure)?;
    text.push_str("\n");
    Ok(text)
}

/// `Path.read_text(encoding="utf-8")`.
pub(crate) fn read_text(path: &PyStr) -> Result<PyStr, Failure> {
    let bytes = pyfs::read_bytes(path)?;
    decode_file_text(&bytes).map_err(|error| load_failure(&error))
}

/// `json.loads(path.read_text(encoding="utf-8"))`; the literal `NaN` is the decoder's shared object.
pub(crate) fn read_json(path: &PyStr) -> Result<JsonRecord, Failure> {
    let text = read_text(path)?;
    loads_text_objects(&text)
        .map(JsonRecord::from_wire)
        .map_err(|error: LoadError| load_failure(&error))
}

/// `except (OSError, ValueError)`: the exception classes that clause catches (`UnicodeError` and `JSONDecodeError`
/// are `ValueError`s).
pub(crate) fn is_os_or_value_error(class: &str) -> bool {
    matches!(
        class,
        "ValueError"
            | "UnicodeDecodeError"
            | "UnicodeEncodeError"
            | "JSONDecodeError"
            | "OSError"
            | "PermissionError"
            | "FileNotFoundError"
            | "ProcessLookupError"
            | "InterruptedError"
            | "ChildProcessError"
            | "BlockingIOError"
            | "FileExistsError"
            | "NotADirectoryError"
            | "IsADirectoryError"
            | "BrokenPipeError"
            | "ConnectionAbortedError"
            | "ConnectionResetError"
            | "TimeoutError"
            | "ConnectionRefusedError"
    )
}

/// `value.get(key)`: a dictionary answers, anything else has no such method.
pub(crate) fn dict_get(value: &PyValue, key: &str) -> Result<PyValue, Failure> {
    match value.peel() {
        PyValue::Dict(map) => Ok(map.get(key).cloned().unwrap_or(PyValue::None)),
        other => Err(Failure::new(
            "AttributeError",
            &format!("'{}' object has no attribute 'get'", other.type_name()),
        )),
    }
}

// ── _load_spec ──────────────────────────────────────────────────────────────────

/// `_load_spec(path)`: the dataset resolution document, which must be an object that has `dataset_kind`. An unreadable
/// or undecodable file and a document without the key end the program with `SystemExit(2)` and a message.
pub fn load_spec(path: &PyValue, console: &mut dyn Console) -> Result<PyValue, Failure> {
    load_spec_record(path, console).map(JsonRecord::into_wire)
}

pub(crate) fn load_spec_record(
    path: &PyValue,
    console: &mut dyn Console,
) -> Result<JsonRecord, Failure> {
    let normalised = path_text(path)?;
    let spec = match read_json(&normalised) {
        Ok(spec) => spec,
        Err(failure) if is_os_or_value_error(failure.class) => {
            let message = crate::pydyn::Text::new()
                .lit("데이터셋 해소값(")
                .val(path)
                .lit(")을 읽지 못했다: ")
                .str(&failure.message)
                .done();
            return Err(die(console, 2, &message));
        }
        Err(failure) => return Err(failure),
    };
    if spec.value().get("dataset_kind").is_none() {
        let message = crate::pydyn::Text::new()
            .lit("데이터셋 해소값에 dataset_kind 가 없다: ")
            .val(path)
            .done();
        return Err(die(console, 2, &message));
    }
    Ok(spec)
}

// ── _dir_digest ─────────────────────────────────────────────────────────────────

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// `_dir_digest(d)`: SHA-256 over, for each regular file directly inside the folder in name order (code point order),
/// the file name and the SHA-256 digest of the whole file. `d` is a `pathlib.Path` (a string on the wire); anything
/// else has no `iterdir`.
pub fn dir_digest(folder: &PyValue) -> Result<String, Failure> {
    let PyValue::Str(text) = folder.peel() else {
        return Err(Failure::new(
            "AttributeError",
            &format!(
                "'{}' object has no attribute 'iterdir'",
                folder.peel().type_name()
            ),
        ));
    };
    let base = pyfs::normalize(text);
    let mut names = pyfs::list_dir(&base)?;
    names.sort_by(|left, right| left.code_points().cmp(right.code_points()));
    let mut outer = Context::new(&SHA256);
    for name in &names {
        let path = child_path(&base, name);
        if !pyfs::is_file(&path)? {
            continue;
        }
        let encoded = pyfs::strict_utf8(name)
            .map_err(|failure| Failure::new("UnicodeEncodeError", &failure.message()))?;
        outer.update(&encoded);
        let mut inner = Context::new(&SHA256);
        pyfs::read_in_blocks(&path, |block| inner.update(block))?;
        outer.update(inner.finish().as_ref());
    }
    Ok(hex(outer.finish().as_ref()))
}

// ── argument builders ───────────────────────────────────────────────────────────

/// `json.dumps(value, separators=(",", ":"))` (ASCII output).
pub(crate) fn tight_dumps(value: JsonRecord) -> Result<PyStr, Failure> {
    match value {
        JsonRecord::Native(value) => Ok(json_text(&value, JsonText::AsciiTight)),
        JsonRecord::Open(value) => JsonRecord::open_ascii(&value, true).map_err(dump_failure),
        JsonRecord::Wire(value) => value
            .dumps_ascii_tight()
            .map(|text| PyStr::new(&text))
            .map_err(dump_failure),
    }
}

/// `column_mapper_arg(spec, with_counts)`: the GuideLLM column mapper as one JSON object. Giving
/// `column_mappings` replaces GuideLLM's whole default mapping, so the measuring form names all three columns.
pub fn column_mapper_arg(spec: &PyValue, with_counts: &PyValue) -> Result<PyStr, Failure> {
    column_mapper(JsonField::Wire(spec), with_counts.is_truthy())
}

pub(crate) fn column_mapper(spec: JsonField<'_>, with_counts: bool) -> Result<PyStr, Failure> {
    let text_column = spec.required("column_map")?.required("text_column")?;
    let mut mappings = JsonRecord::object();
    mappings.set_record("text_column", text_column.to_record());
    if with_counts {
        mappings.set("prompt_tokens_count_column", PROMPT_COUNT_COL.into());
        mappings.set("output_tokens_count_column", OUTPUT_COUNT_COL.into());
    }
    let mut mapper = JsonRecord::object();
    mapper.set("kind", "generative_column_mapper".into());
    mapper.set_record("column_mappings", mappings);
    tight_dumps(mapper)
}

/// `data_arg(kind, path)`: the `--data` argument as one JSON object; a single file is read as a `Dataset`
/// (`split=train`).
pub fn data_arg(kind: &PyValue, path: &PyValue) -> Result<PyStr, Failure> {
    dataset_argument(JsonField::Wire(kind), JsonField::Wire(path))
}

pub(crate) fn dataset_argument(kind: JsonField<'_>, path: JsonField<'_>) -> Result<PyStr, Failure> {
    let mut split = JsonRecord::object();
    split.set("split", "train".into());
    let mut data = JsonRecord::object();
    data.set_record("kind", kind.to_record());
    data.set_record("path", path.to_record());
    data.set_record("load_kwargs", split);
    tight_dumps(data)
}

// ── target_rows ─────────────────────────────────────────────────────────────────

/// The most frequent integer count and its matching payloads in input order.
#[derive(Clone, Debug)]
pub struct TargetRows {
    pub target: Value,
    pub pool: Vec<Value>,
}

impl TargetRows {
    /// The wire return value `[target, pool]`. With no integer count, the target is null.
    pub fn into_value(self) -> Value {
        Value::Array(vec![self.target, Value::Array(self.pool)])
    }
}

fn json_integer(value: &Value) -> Option<i128> {
    match value {
        Value::Bool(flag) => Some(i128::from(*flag)),
        Value::Number(number) => number
            .as_i64()
            .map(i128::from)
            .or_else(|| number.as_u64().map(i128::from)),
        _ => None,
    }
}

fn json_items(value: &Value) -> Option<Cow<'_, [Value]>> {
    match value {
        Value::Array(items) => Some(Cow::Borrowed(items)),
        Value::Object(map) => Some(Cow::Owned(map.keys().cloned().map(Value::String).collect())),
        Value::String(text) => Some(Cow::Owned(
            text.chars()
                .map(|ch| Value::String(ch.to_string()))
                .collect(),
        )),
        _ => None,
    }
}

fn unpack_error(len: usize) -> Failure {
    let message = if len < 2 {
        format!("not enough values to unpack (expected 2, got {len})")
    } else {
        "too many values to unpack (expected 2)".to_string()
    };
    Failure::new("ValueError", &message)
}

fn non_iterable_row(type_name: &str) -> Failure {
    Failure::new(
        "TypeError",
        &format!("cannot unpack non-iterable {type_name} object"),
    )
}

fn unpack_pair<T: Clone>(items: Cow<'_, [T]>) -> Result<[Cow<'_, T>; 2], Failure> {
    match items {
        Cow::Borrowed([count, payload]) => Ok([Cow::Borrowed(count), Cow::Borrowed(payload)]),
        Cow::Borrowed(items) => Err(unpack_error(items.len())),
        Cow::Owned(items) => match <[_; 2]>::try_from(items) {
            Ok([count, payload]) => Ok([Cow::Owned(count), Cow::Owned(payload)]),
            Err(items) => Err(unpack_error(items.len())),
        },
    }
}

/// Selects the most frequent integer count, with the smallest count winning a tie.
/// The pool is empty when the chosen count is more than eight tokens from the requested length.
pub fn target_rows(rows: &Value, input_len: &Value) -> Result<TargetRows, Failure> {
    let items = json_items(rows).ok_or_else(|| {
        Failure::new(
            "TypeError",
            &format!(
                "'{}' object is not iterable",
                policy_publisher::json::type_name(rows)
            ),
        )
    })?;
    let pairs = items
        .iter()
        .map(|row| {
            let items = json_items(row)
                .ok_or_else(|| non_iterable_row(policy_publisher::json::type_name(row)))?;
            unpack_pair(items)
        })
        .collect::<Result<Vec<_>, _>>()?;
    let selected = select_native_counts(pairs.iter().map(|[count, _]| count.as_ref()), input_len)?;
    Ok(TargetRows {
        target: selected.target,
        pool: selected
            .indices
            .into_iter()
            .map(|index| pairs[index][1].as_ref().clone())
            .collect(),
    })
}

/// The selected rows refer to the original input so a prepared line can be emitted byte for byte.
pub(crate) struct RowSelection<T> {
    pub(crate) target: T,
    pub(crate) indices: Vec<usize>,
}

fn select_native_counts<'a>(
    counts: impl Iterator<Item = &'a Value> + Clone,
    input_len: &Value,
) -> Result<RowSelection<Value>, Failure> {
    let Some((index, count)) = modal_count(
        counts
            .clone()
            .enumerate()
            .filter_map(|(index, count)| json_integer(count).map(|count| (index, count))),
    ) else {
        return Ok(RowSelection {
            target: Value::Null,
            indices: Vec::new(),
        });
    };
    let target = counts
        .clone()
        .nth(index)
        .expect("the mode refers to an input row");
    let outside_tolerance = match json_integer(input_len) {
        Some(length) => count.abs_diff(length) > TARGET_TOLERANCE as u128,
        None => match input_len.as_f64() {
            Some(length) => (count as f64 - length).abs() > TARGET_TOLERANCE as f64,
            None => {
                return Err(Failure::new(
                    "TypeError",
                    &format!(
                        "unsupported operand type(s) for -: '{}' and '{}'",
                        policy_publisher::json::type_name(target),
                        policy_publisher::json::type_name(input_len)
                    ),
                ))
            }
        },
    };
    let indices = if outside_tolerance {
        Vec::new()
    } else {
        counts
            .enumerate()
            .filter_map(|(index, candidate)| {
                let matches = match json_integer(candidate) {
                    Some(candidate) => candidate == count,
                    None => candidate.as_f64().is_some_and(|candidate| {
                        // The target fits i64/u64. Casting a whole float to i128 keeps the
                        // comparison exact even when the target would round as f64.
                        candidate.fract() == 0.0 && candidate as i128 == count
                    }),
                };
                matches.then_some(index)
            })
            .collect()
    };
    Ok(RowSelection {
        target: target.clone(),
        indices,
    })
}

/// The key of `counts[c]` for an `int` or `bool` count: equal values are one key (`True` is `1`).
#[derive(Clone, PartialEq, Eq, Hash)]
enum CountKey {
    Small(i128),
    Large(BigInt),
}

impl CountKey {
    fn of(count: &PyValue) -> Option<CountKey> {
        match count.peel() {
            PyValue::Int(number) => Some(
                number
                    .to_i128()
                    .map_or_else(|| CountKey::Large(number.clone()), CountKey::Small),
            ),
            PyValue::Bool(flag) => Some(CountKey::Small(i128::from(*flag))),
            _ => None,
        }
    }

    fn big(&self) -> BigInt {
        match self {
            CountKey::Small(number) => BigInt::from(*number),
            CountKey::Large(number) => number.clone(),
        }
    }
}

impl Ord for CountKey {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        match (self, other) {
            (Self::Small(left), Self::Small(right)) => left.cmp(right),
            _ => self.big().cmp(&other.big()),
        }
    }
}

impl PartialOrd for CountKey {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// How many distinct counts a row list may show before the lookup switches from a scan to a hash table.
const SCAN_LIMIT: usize = 8;

/// Keep the index of the first spelling of each count (for example, `true` and `1`).
fn modal_count<K: Clone + Ord + std::hash::Hash>(
    keys: impl Iterator<Item = (usize, K)>,
) -> Option<(usize, K)> {
    let mut counts: Vec<(K, usize, usize)> = Vec::new();
    let mut position: Option<HashMap<K, usize>> = None;
    for (row_index, key) in keys {
        let found = match &position {
            Some(table) => table.get(&key).copied(),
            None => counts.iter().position(|entry| entry.0 == key),
        };
        match found {
            Some(at) => counts[at].2 += 1,
            None => {
                let at = counts.len();
                if let Some(table) = position.as_mut() {
                    table.insert(key.clone(), at);
                }
                counts.push((key, row_index, 1));
                if position.is_none() && counts.len() > SCAN_LIMIT {
                    position = Some(
                        counts
                            .iter()
                            .enumerate()
                            .map(|(at, entry)| (entry.0.clone(), at))
                            .collect(),
                    );
                }
            }
        }
    }
    counts
        .into_iter()
        .max_by(|left, right| left.2.cmp(&right.2).then_with(|| right.0.cmp(&left.0)))
        .map(|(key, row_index, _)| (row_index, key))
}

/// Preserve the JSON-values codec's nonfinite numbers, wide integers, and lone surrogates.
pub(crate) fn target_rows_compat(rows: &PyValue, input_len: &PyValue) -> Result<PyValue, Failure> {
    if let (Ok(rows), Ok(input_len)) = (Value::try_from(rows), Value::try_from(input_len)) {
        let selected = target_rows(&rows, &input_len)?;
        return Ok(PyValue::Tuple(vec![
            PyValue::from(selected.target),
            PyValue::List(selected.pool.into_iter().map(PyValue::from).collect()),
        ]));
    }
    legacy_target_rows(rows, input_len)
}

/// Select the original prepared lines by index. Only their dynamic counts cross the value boundary.
pub(crate) fn select_prepared_rows(
    counts: &[PyValue],
    input_len: &PyValue,
) -> Result<RowSelection<PyValue>, Failure> {
    let native_counts = counts
        .iter()
        .map(Value::try_from)
        .collect::<Result<Vec<_>, _>>();
    if let (Ok(counts), Ok(input_len)) = (native_counts, Value::try_from(input_len)) {
        let selected = select_native_counts(counts.iter(), &input_len)?;
        return Ok(RowSelection {
            target: PyValue::from(selected.target),
            indices: selected.indices,
        });
    }
    select_legacy_counts(counts.iter(), input_len)
}

fn legacy_target_rows(rows: &PyValue, input_len: &PyValue) -> Result<PyValue, Failure> {
    use crate::pydyn::{iterate_borrowed, Items};

    let items = iterate_borrowed(rows)?;
    let pairs = items
        .as_slice()
        .iter()
        .map(|row| {
            let items =
                match iterate_borrowed(row).map_err(|_| non_iterable_row(row.type_name()))? {
                    Items::Borrowed(items) => Cow::Borrowed(items),
                    Items::Built(items) => Cow::Owned(items),
                };
            unpack_pair(items)
        })
        .collect::<Result<Vec<_>, _>>()?;
    let selected = select_legacy_counts(pairs.iter().map(|[count, _]| count.as_ref()), input_len)?;
    let pool = selected
        .indices
        .into_iter()
        .map(|index| pairs[index][1].as_ref().clone())
        .collect();
    Ok(PyValue::Tuple(vec![selected.target, PyValue::List(pool)]))
}

fn select_legacy_counts<'a>(
    counts: impl Iterator<Item = &'a PyValue> + Clone,
    input_len: &PyValue,
) -> Result<RowSelection<PyValue>, Failure> {
    let Some((index, _)) = modal_count(
        counts
            .clone()
            .enumerate()
            .filter_map(|(index, count)| CountKey::of(count).map(|count| (index, count))),
    ) else {
        return Ok(RowSelection {
            target: PyValue::None,
            indices: Vec::new(),
        });
    };
    let target = counts
        .clone()
        .nth(index)
        .expect("the mode refers to an input row")
        .peel();
    let distance = match subtract(target, input_len.peel())? {
        PyValue::Int(number) => PyValue::Int(num_traits::Signed::abs(&number)),
        PyValue::Float(number) => PyValue::Float(number.abs()),
        other => other,
    };
    let indices = if compare(Compare::Greater, &distance, &PyValue::int(TARGET_TOLERANCE))? {
        Vec::new()
    } else {
        counts
            .enumerate()
            .filter_map(|(index, count)| py_eq(count, target).then_some(index))
            .collect()
    };
    Ok(RowSelection {
        target: target.clone(),
        indices,
    })
}

// ── line reading ────────────────────────────────────────────────────────────────

/// `TextIOWrapper._CHUNK_SIZE`: the raw reads a line-by-line iteration decodes one after another.
const READ_CHUNK: usize = 8192;

/// The lines `for line in path.open(encoding="utf-8")` yields, and the error that ended the iteration early.
///
/// Iterating decodes the file one `_CHUNK_SIZE` read at a time (not all at once as `read()` does), so a bad byte
/// loses only its own chunk: complete lines before it are still produced, and the error's position counts from the
/// start of the pending bytes of that chunk. Universal newlines turn `\r\n` and `\r` into `\n`; a `\r` that ends a
/// chunk waits for the next chunk.
pub struct TextLines {
    pub lines: Vec<PyStr>,
    pub failure: Option<Failure>,
}

/// `path.open(encoding="utf-8")` read to its end; the open itself can fail (`FileNotFoundError`, ...).
pub fn text_lines(path: &PyStr) -> Result<TextLines, Failure> {
    let bytes = pyfs::read_bytes(path)?;
    Ok(decode_lines(&bytes))
}

pub(crate) fn decode_lines(bytes: &[u8]) -> TextLines {
    let mut decoder = LineDecoder::default();
    for chunk in bytes.chunks(READ_CHUNK) {
        if let Err(failure) = decoder.feed(chunk) {
            return TextLines {
                lines: decoder.lines,
                failure: Some(failure),
            };
        }
    }
    let failure = decoder.finish().err();
    TextLines {
        lines: decoder.lines,
        failure,
    }
}

/// The chunk size of one raw read of a text file (`TextIOWrapper._CHUNK_SIZE`), for readers that stop early.
pub(crate) const TEXT_READ_CHUNK: usize = READ_CHUNK;

/// The incremental decoder behind `for line in path.open(encoding="utf-8")`: each [`LineDecoder::feed`] is one raw
/// read of at most [`TEXT_READ_CHUNK`] bytes and appends the lines that read completed to [`LineDecoder::lines`]. A
/// reader that needs only the first lines can stop feeding once it has them, as the interpreter's iteration does.
#[derive(Default)]
pub(crate) struct LineDecoder {
    pub(crate) lines: Vec<PyStr>,
    current: Vec<u32>,
    pending: Vec<u8>,
    held_return: bool,
}

impl LineDecoder {
    fn push_text(&mut self, text: &str) {
        let newline = u32::from('\n');
        let carriage_return = u32::from('\r');
        for character in text.chars() {
            let point = u32::from(character);
            if self.held_return {
                self.held_return = false;
                self.current.push(newline);
                self.lines
                    .push(PyStr::from_code_points(std::mem::take(&mut self.current)));
                if point == newline {
                    continue;
                }
            }
            if point == carriage_return {
                self.held_return = true;
            } else if point == newline {
                self.current.push(newline);
                self.lines
                    .push(PyStr::from_code_points(std::mem::take(&mut self.current)));
            } else {
                self.current.push(point);
            }
        }
    }

    /// One raw read: the bytes join the pending incomplete sequence of the previous read. A bad byte fails the whole
    /// read (its own lines are lost, the lines of earlier reads stay) and its position counts from the start of the
    /// pending bytes; an incomplete sequence at the end waits for the next read.
    pub(crate) fn feed(&mut self, chunk: &[u8]) -> Result<(), Failure> {
        let mut buffer = std::mem::take(&mut self.pending);
        buffer.extend_from_slice(chunk);
        let valid_to = match std::str::from_utf8(&buffer) {
            Ok(_) => buffer.len(),
            Err(error) if error.error_len().is_none() => error.valid_up_to(),
            Err(error) => {
                return Err(Failure::new(
                    "UnicodeDecodeError",
                    &crate::pyjson::utf8_error_text(&buffer, &error),
                ));
            }
        };
        let text = std::str::from_utf8(&buffer[..valid_to]).expect("validated prefix");
        self.push_text(text);
        self.pending = buffer[valid_to..].to_vec();
        Ok(())
    }

    /// End of file: an incomplete sequence is an error, a `\r` that ended the last read is a line end, and the last
    /// line without a newline is a line.
    pub(crate) fn finish(&mut self) -> Result<(), Failure> {
        if !self.pending.is_empty() {
            let error = std::str::from_utf8(&self.pending).expect_err("an incomplete sequence");
            return Err(Failure::new(
                "UnicodeDecodeError",
                &crate::pyjson::utf8_error_text(&self.pending, &error),
            ));
        }
        if self.held_return {
            self.current.push(u32::from('\n'));
            self.lines
                .push(PyStr::from_code_points(std::mem::take(&mut self.current)));
        }
        if !self.current.is_empty() {
            self.lines
                .push(PyStr::from_code_points(std::mem::take(&mut self.current)));
        }
        Ok(())
    }
}

/// `line.endswith("\n")`.
pub(crate) fn ends_with_newline(line: &PyStr) -> bool {
    line.ends_with_code_point(u32::from('\n'))
}
