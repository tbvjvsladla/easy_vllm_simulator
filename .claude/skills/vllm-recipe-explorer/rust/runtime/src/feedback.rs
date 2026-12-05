//! `feedback_log.py`: the append-only JSONL feedback log of the recipe explorer. A record carries the estimated fields the
//! generation step fills and the nullable fields the serving and measuring steps will fill later; `append` normalizes a record
//! (timestamps, the reserved fields), creates the log's directory and appends one JSON line.
//!
//! The behaviour is the original's, including what it does not do: no lock, no repair of a missing final newline, no coercion of
//! fields, no atomic write. The record may be any value: it is read through `dict(record)`, so a list of pairs is a record and
//! a number is a `TypeError`. A line that cannot be encoded as UTF-8 fails after the log file was created or opened.
//!
//! Time comes from a [`Clock`]: the process's local clock in production (`datetime.now().isoformat()`), or one fixed text a
//! caller supplies for one call (the functional fixture of the API; nothing global is changed).

use agent_runtime_support::json::wire::Text;
use crate::error::{Error, ErrorKind};
use crate::model_dyn::{json_text, json_truthy, ModelKey};
use crate::model_files::{model_path, os_failure, ModelValue};
use crate::operation_record::{self, items, object, string, text, truthy, Layout, Members, ObjectFields};
use crate::pyexpr::Res;
use crate::recipe_set::{makedirs, split_path, write_text};
use agent_runtime_support::json::wire::Record;
use agent_runtime_support::serde_json::{Map, Value};
use std::os::unix::ffi::OsStrExt;

/// The fields the generation step estimates (`ESTIMATED_FIELDS`).
pub const ESTIMATED_FIELDS: [&str; 10] = [
    "timestamp",
    "model_id",
    "quantization",
    "max_model_len",
    "gpu_memory_utilization",
    "vram_budget_gb",
    "estimated_vram_gb",
    "tensor_parallel_size",
    "safety_margin_threshold",
    "selection_timestamp",
];

/// The fields the serving and measuring steps will fill, `null` until then (`NULLABLE_FIELDS`).
pub const NULLABLE_FIELDS: [&str; 12] = [
    "actual_vram_gb",
    "serve_success",
    "error_type",
    "tokens_per_sec",
    "batch",
    "kv_cache_memory_bytes",
    "attention_backend",
    "tool_call_parser",
    "reasoning_parser",
    "converged",
    "trial_count",
    "correction_history",
];

/// Where `datetime.now().isoformat()` comes from.
#[derive(Clone, Debug)]
pub enum Clock {
    /// The process's local time (the production clock).
    Local,
    /// One fixed text for the call.
    Fixed(Text<'static>),
}

impl Clock {
    pub fn now_iso(&self) -> Text<'static> {
        match self {
            Clock::Local => Text::from(local_now_iso().to_string()),
            Clock::Fixed(text) => text.clone(),
        }
    }
}

#[repr(C)]
struct BrokenDownTime {
    seconds: i32,
    minutes: i32,
    hours: i32,
    day: i32,
    month: i32,
    year: i32,
    weekday: i32,
    yearday: i32,
    daylight: i32,
    gmt_offset: i64,
    zone: *const u8,
}

extern "C" {
    fn localtime_r(seconds: *const i64, out: *mut BrokenDownTime) -> *mut BrokenDownTime;
}

/// `datetime.fromtimestamp(seconds + microseconds / 1e6).isoformat()`: the local civil time of an instant as
/// `YYYY-MM-DDTHH:MM:SS`, with `.ffffff` (six digits) only when the microseconds are not zero, and no time zone suffix.
pub fn iso_text(seconds: i64, microseconds: u32) -> String {
    let mut local = BrokenDownTime {
        seconds: 0,
        minutes: 0,
        hours: 0,
        day: 0,
        month: 0,
        year: 0,
        weekday: 0,
        yearday: 0,
        daylight: 0,
        gmt_offset: 0,
        zone: std::ptr::null(),
    };
    // SAFETY: `localtime_r` writes a complete `struct tm` (glibc, LP64 layout) into `local` and reads `seconds`; it keeps no
    // pointer to either.
    let filled = unsafe { localtime_r(&seconds, &mut local) };
    if filled.is_null() {
        return String::from("1970-01-01T00:00:00");
    }
    let mut text = format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
        local.year + 1900,
        local.month + 1,
        local.day,
        local.hours,
        local.minutes,
        local.seconds
    );
    if microseconds != 0 {
        text.push_str(&format!(".{microseconds:06}"));
    }
    text
}

/// `datetime.now().isoformat()`: [`iso_text`] of the system clock (the microseconds are floored from its nanoseconds).
pub fn local_now_iso() -> String {
    let since_epoch = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    iso_text(since_epoch.as_secs() as i64, since_epoch.subsec_micros())
}

/// `build_record(model_id, quantization, max_model_len, gpu_memory_utilization, vram_budget_gb, estimated_vram_gb,
/// tensor_parallel_size, safety_margin_threshold, selection_timestamp=None)`.
pub struct Estimate<'a> {
    pub model_id: &'a Record,
    pub quantization: &'a Record,
    pub max_model_len: &'a Record,
    pub gpu_memory_utilization: &'a Record,
    pub vram_budget_gb: &'a Record,
    pub estimated_vram_gb: &'a Record,
    pub tensor_parallel_size: &'a Record,
    pub safety_margin_threshold: &'a Record,
    pub selection_timestamp: &'a Record,
}

/// A complete record: the estimated fields filled and the nullable ones reserved.
pub fn build_record(estimate: &Estimate<'_>, clock: &Clock) -> Members {
    let now = Record::String(text(&clock.now_iso()));
    let mut record = Members::new();
    record.set("timestamp", now.clone());
    record.set("model_id", estimate.model_id.clone());
    record.set("quantization", estimate.quantization.clone());
    record.set("max_model_len", estimate.max_model_len.clone());
    record.set(
        "gpu_memory_utilization",
        estimate.gpu_memory_utilization.clone(),
    );
    record.set("vram_budget_gb", estimate.vram_budget_gb.clone());
    record.set("estimated_vram_gb", estimate.estimated_vram_gb.clone());
    record.set(
        "tensor_parallel_size",
        estimate.tensor_parallel_size.clone(),
    );
    record.set(
        "safety_margin_threshold",
        estimate.safety_margin_threshold.clone(),
    );
    record.set(
        "selection_timestamp",
        if matches!(estimate.selection_timestamp, Record::Null) {
            now
        } else {
            estimate.selection_timestamp.clone()
        },
    );
    for key in NULLABLE_FIELDS {
        record.set(key, Record::Null);
    }
    record
}

/// Normalization can accept pairs whose keys are JSON scalars. Keep the key
/// identity and its original spelling until the reply or append is rendered.
pub struct Normalized(Vec<(ModelKey, Record)>);

impl Normalized {
    pub fn wire(&self) -> Record {
        Record::Object(self.0.iter().map(|(key, value)| (key.json_key(), value.clone())).collect())
    }

    pub fn items(&self) -> Record {
        Record::Array(self.0.iter().map(|(key, value)| {
            let descriptor = match key.text() {
                Some(key) => object([("kind", string("str")), ("value", Record::String(text(key)))]),
                None => object([("kind", string("scalar")), ("repr", string(&key.repr()))]),
            };
            Record::Array(vec![descriptor, value.clone()])
        }).collect())
    }

    pub fn repr(&self) -> String {
        let pairs = self.0.iter().map(|(key, value)| {
            format!("{}: {}", key.repr(), value.repr())
        }).collect::<Vec<_>>();
        format!("{{{}}}", pairs.join(", "))
    }

    pub fn matches(&self, expected: &Record) -> bool {
        if self.0.iter().any(|(key, _)| key.text().is_none()) {
            return false;
        }
        crate::observe::same_record(&self.wire(), expected)
    }

    fn get(&self, name: &str) -> Option<&Record> {
        self.0
            .iter()
            .find(|(key, _)| key.text().is_some_and(|key| key.as_str().eq(&Some(name))))
            .map(|(_, value)| value)
    }

    fn set(&mut self, key: ModelKey, value: Record) {
        if let Some((_, held)) = self.0.iter_mut().find(|(held, _)| held.same_key(&key)) {
            *held = value;
        } else {
            self.0.push((key, value));
        }
    }

    fn set_text(&mut self, name: &str, value: Record) {
        let key = ModelKey::from_open_json(ModelValue::Wire(&string(name))).expect("a text key");
        self.set(key, value);
    }
}

fn dict_of(record: &Record) -> Res<Normalized> {
    let mut out = Normalized(Vec::new());
    if let Record::Object(fields) = record {
        for (key, value) in fields {
            let key = Record::String(key.clone());
            out.0.push((ModelKey::from_open_json(ModelValue::Wire(&key))?, value.clone()));
        }
        return Ok(out);
    }
    for (index, item) in items(record)?.iter().enumerate() {
        let Ok(pair) = items(item) else {
            return Err(Error::new(
                ErrorKind::Type,
                format!("cannot convert dictionary update sequence element #{index} to a sequence"),
            ));
        };
        if pair.len() != 2 {
            return Err(Error::new(
                ErrorKind::Value,
                format!(
                    "dictionary update sequence element #{index} has length {}; 2 is required",
                    pair.len()
                ),
            ));
        }
        let key = ModelKey::from_open_json(ModelValue::Wire(&pair[0]))?;
        out.set(key, pair[1].clone());
    }
    Ok(out)
}

/// Fill timestamps and reserve nullable fields after reading the complete input.
pub fn normalize(record: &Record, clock: &Clock) -> Res<Normalized> {
    Ok(normalize_dict(dict_of(record)?, clock))
}

fn normalize_dict(mut out: Normalized, clock: &Clock) -> Normalized {
    let now = Record::String(text(&clock.now_iso()));
    if !out.get("timestamp").is_some_and(truthy) {
        out.set_text("timestamp", now);
    }
    if !out.get("selection_timestamp").is_some_and(truthy) {
        let timestamp = out.get("timestamp").cloned().expect("timestamp is set");
        out.set_text("selection_timestamp", timestamp);
    }
    for key in NULLABLE_FIELDS {
        if out.get(key).is_none() {
            out.set_text(key, Record::Null);
        }
    }
    out
}

/// `os.getcwd()`.
fn current_directory() -> Res<Text<'static>> {
    std::env::current_dir()
        .map(|path| Text::from_os_bytes(path.as_os_str().as_bytes()).into_owned())
        .map_err(|error| os_failure(&error, None))
}

/// `posixpath.normpath(path)`.
pub fn normpath(path: &Text<'static>) -> Text<'static> {
    let slash = u32::from('/');
    let dot = u32::from('.');
    let points = path.code_points().collect::<Vec<_>>();
    if points.is_empty() {
        return Text::from(".");
    }
    let leading = points.iter().take_while(|&&point| point == slash).count();
    // Exactly two leading slashes are kept; one, or three and more, are one.
    let initial = if leading == 2 { 2 } else { leading.min(1) };
    let mut parts: Vec<&[u32]> = Vec::new();
    for component in points.split(|&point| point == slash) {
        if component.is_empty() || component == [dot] {
            continue;
        }
        let dotdot = component == [dot, dot];
        if !dotdot
            || (initial == 0 && parts.is_empty())
            || parts.last().is_some_and(|last| *last == [dot, dot])
        {
            parts.push(component);
        } else if !parts.is_empty() {
            parts.pop();
        }
    }
    let mut out: Vec<u32> = vec![slash; initial];
    for (index, part) in parts.iter().enumerate() {
        if index > 0 {
            out.push(slash);
        }
        out.extend_from_slice(part);
    }
    if out.is_empty() {
        return Text::from(".");
    }
    Text::from_code_points(out)
}

/// `os.path.abspath(path)` for a path of any type (a non-path is the `TypeError` of `os.fspath`).
pub fn abspath(path: &Record) -> Res<Text<'static>> {
    absolute_text(&model_path(ModelValue::Wire(path), false)?)
}

pub(crate) fn absolute_text(text: &Text<'static>) -> Res<Text<'static>> {
    if text.code_points().collect::<Vec<_>>().first() == Some(&u32::from('/')) {
        return Ok(normpath(text));
    }
    let mut joined = current_directory()?;
    if !joined
        .code_points()
        .collect::<Vec<_>>()
        .last()
        .is_some_and(|&p| p == u32::from('/'))
    {
        joined.push_str("/");
    }
    joined.push_text(text);
    Ok(normpath(&joined))
}

/// `os.path.dirname(path)` of a text.
pub fn dirname(path: &Text<'static>) -> Text<'static> {
    split_path(path).0
}

/// `append(record, path)`: normalizes the record, creates the log's directory and appends one JSON line (with a final newline,
/// UTF-8). The result is the `path` that was given.
pub fn append(record: &Record, path: &Record, clock: &Clock) -> Res<Record> {
    let normalized = normalize(record, clock)?;
    append_line(&model_path(ModelValue::Wire(path), false)?, &normalized.wire())?;
    Ok(path.clone())
}

pub(crate) fn append_input(record: Record, path: &Text<'static>, clock: &Clock) -> Res<()> {
    let was_dict = matches!(record, Record::Object(_));
    let fields = dict_of(&record)?;
    if (was_dict
        || !matches!(clock, Clock::Fixed(text) if text.as_str().map(str::to_owned).is_none()))
        && fields.0.iter().all(|(key, _)| key.text().is_some())
    {
        if let Some(Value::Object(record)) = fields.wire().project() {
            return append_record(record, path, clock);
        }
    }
    append_line(path, &normalize_dict(fields, clock).wire())
}

pub(crate) fn append_exact(fields: Members, path: &Text<'static>, clock: &Clock) -> Res<()> {
    let normalized = normalize(&Record::Object(fields), clock)?;
    append_line(path, &normalized.wire())
}

/// Normalize a production record and append it in the established JSONL layout.
pub fn append_record(
    mut record: Map<String, Value>,
    path: &Text<'static>,
    clock: &Clock,
) -> Res<()> {
    let now = clock.now_iso();
    if !record.get("timestamp").is_some_and(json_truthy) {
        record.insert("timestamp".into(), Value::String(json_text(&now)?));
    }
    if !record.get("selection_timestamp").is_some_and(json_truthy) {
        record.insert("selection_timestamp".into(), record["timestamp"].clone());
    }
    for key in NULLABLE_FIELDS {
        record.entry(key).or_insert(Value::Null);
    }
    append_line(path, &Record::from(Value::Object(record)))
}

fn append_line(path: &Text<'static>, value: &Record) -> Res<()> {
    let log_dir = dirname(&absolute_text(path)?);
    if !log_dir.is_empty() {
        makedirs(&log_dir)?;
    }
    let mut line = operation_record::render(value, false, Layout::Compact).map_err(|error| {
        let text = error
            .wire_message()
            .into_utf8()
            .expect("encoder diagnostics are UTF-8");
        let prefix = format!("{}: ", error.class());
        Error::new(error.kind(), text.strip_prefix(&prefix).unwrap_or(&text))
    })?;
    line.push_str("\n");
    // The absolute path is used for mkdir. The append opens the original path.
    write_text(path, &line, true)
}
