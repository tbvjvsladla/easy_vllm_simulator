//! The GuideLLM report parser: a Rust port of `.claude/skills/adversarial-benchmark/scripts/parse_guidellm.py`.
//!
//! [`build`] turns a loaded `benchmarks.json` into the measurement object the verdict rule consumes
//! (the same keys as `parse_bench`, plus the tool fingerprint, the error split and the declared limits).
//! The CLI borrows ordered native JSON when the decoded values can be represented there.
//! [`classify_errors`] separates the tool's own stream-parser rejections from server failures, and
//! [`inherit_accept_len`] takes the speculative-decoding axis from a `vllm bench serve` document.
//!
//! The domain follows the Python program line by line, including the order in which conversions run, because the
//! order decides which exception is reported when several inputs are odd. Documents come from `json.load`, so the
//! values are JSON types; a value of the wrong type fails the way the Python operation on it fails
//! (`AttributeError` for `.get` on a non-mapping, `TypeError` for `len` of a number, and so on), and the command
//! line decides which of those are `ValueError`s (exit 2) and which end the program (exit 1).
use crate::error::ErrorKind;

use crate::campaign_record::{CampaignField as JsonField, CampaignRecord as JsonRecord};
use agent_runtime_support::decimal::{float_from_int, round_to_two_places};

use crate::report_support::ReportValue;
use agent_runtime_support::json::wire::Record;
use agent_runtime_support::repr_text::format_fixed_decimal;
use agent_runtime_support::serde_json::Value;
use num_bigint::BigInt;
use num_traits::{Signed, ToPrimitive, Zero};

/// The measurement-tool token this parser puts into its output; `classify_cell` binds the full-bench tool
/// condition to the same token (queried with `parse_guidellm bench-tool`, never typed a second time).
pub const BENCH_TOOL: &str = "guidellm";
/// Only successful requests enter the statistics; errored/incomplete ones are counted separately.
const STAT_SET: &str = "successful";

/// Messages of the tool-boundary rejections that are not server faults (lower-case; matched against `lower()`).
const TOOL_BOUNDARY_ERROR_PATTERNS: [&str; 4] = [
    "while expecting start token",
    "unexpected token",
    "jsondecodeerror",
    "expecting value",
];

/// The keys carried over from the prefix-cache observation, in output order.
pub const PREFIX_CACHE_KEYS: [&str; 8] = [
    "provenance",
    "window_start_utc",
    "queries_delta",
    "hits_delta",
    "requests_delta",
    "hit_rate_run",
    "reason",
    "source",
];
/// Hit rate from which a warning is written (a file-local constant of the original).
const PREFIX_CACHE_WARN: f64 = 0.5;

/// The exception a Python-compatible operation raises: one nominal type shared with `agent-runtime-support` (plan_26111708 A2).
pub use crate::error::Failure;

type Outcome<T> = Result<T, Failure>;

fn report_object(value: JsonField<'_>) -> bool {
    value.is_object()
}

fn report_member<'a>(value: JsonField<'a>, key: &str) -> Option<JsonField<'a>> {
    if report_object(value) {
        value.get(key)
    } else {
        None
    }
}

enum ReportList<'a> {
    Open(&'a [Record]),
    Native(&'a [Value]),
}

impl<'a> ReportList<'a> {
    fn of(value: JsonField<'a>) -> Option<Self> {
        match value {
            JsonField::Native(Value::Array(items)) => Some(Self::Native(items)),
            JsonField::Open(Record::Array(items)) => Some(Self::Open(items)),
            _ => None,
        }
    }

    fn len(&self) -> usize {
        match self {
            Self::Native(items) => items.len(),
            Self::Open(items) => items.len(),
        }
    }

    fn get(&self, position: usize) -> Option<JsonField<'a>> {
        match self {
            Self::Native(items) => items.get(position).map(JsonField::Native),
            Self::Open(items) => items.get(position).map(JsonField::Open),
        }
    }
}

/// `parent.get(key)` where `None` stands for the `{}` of an `x or {}` that was falsy. A real value that is not a
/// mapping has no `get`.
fn dict_get<'a>(parent: Option<JsonField<'a>>, key: &str) -> Outcome<Option<JsonField<'a>>> {
    match parent {
        None => Ok(None),
        Some(object) if report_object(object) => Ok(object.get(key)),
        Some(other) => Err(Failure::builtin(
            ErrorKind::AttributeError,
            &format!("'{}' object has no attribute 'get'", other.type_name()),
        )),
    }
}

/// `parent.get(key) or {}`: the value when it is truthy, otherwise the empty mapping (`None`).
fn dict_get_or_empty<'a>(
    parent: Option<JsonField<'a>>,
    key: &str,
) -> Outcome<Option<JsonField<'a>>> {
    Ok(dict_get(parent, key)?.filter(|value| value.truthy()))
}

fn truthy(value: Option<JsonField<'_>>) -> bool {
    value.is_some_and(JsonField::truthy)
}

fn null_record() -> JsonRecord {
    JsonRecord::Native(Value::Null)
}

fn optional_float(number: Option<f64>) -> JsonRecord {
    number.map_or_else(null_record, JsonRecord::from_float)
}

/// `float(value)` for a value that is an `int` or `float` (never a `bool`): `None` for anything else.
fn real_number(value: Option<JsonField<'_>>) -> Outcome<Option<f64>> {
    match value {
        Some(JsonField::Native(Value::Number(number))) if number.is_f64() => Ok(number.as_f64()),
        Some(JsonField::Open(Record::Float(number))) => Ok(Some(*number)),
        other => other
            .and_then(report_integer)
            .as_ref()
            .map(float_from_int)
            .transpose()
            .map_err(Into::into),
    }
}

fn report_integer(value: JsonField<'_>) -> Option<BigInt> {
    value.plain_integer()
}

// ── metric readers ──────────────────────────────────────────────────────────────

/// `_stat`: `metrics[path]["successful"][field]` as a float, `None` when absent or not a number.
fn stat(metrics: JsonField<'_>, path: &str, field: &str) -> Outcome<Option<f64>> {
    real_number(
        metrics
            .get(path)
            .and_then(|node| report_member(node, STAT_SET))
            .and_then(|bucket| report_member(bucket, field)),
    )
}

/// `_pct`: `metrics[path]["successful"]["percentiles"]["p99"]` as a float, `None` when absent or not a number.
pub(crate) fn p99(metrics: &Record, path: &str) -> Outcome<Option<f64>> {
    p99_at(metrics.get(path).map(JsonField::Open))
}

fn p99_at(node: Option<JsonField<'_>>) -> Outcome<Option<f64>> {
    real_number(
        node.and_then(|node| report_member(node, STAT_SET))
            .and_then(|bucket| report_member(bucket, "percentiles"))
            .and_then(|percentiles| report_member(percentiles, "p99")),
    )
}

/// `_count`: `metrics["request_totals"][key]` when it is an `int` (not a `bool`).
fn count(metrics: JsonField<'_>, key: &str) -> Option<BigInt> {
    report_integer(report_member(metrics.get("request_totals")?, key)?)
}

/// `_inv`: `round(1000.0 / ms, 2)` for a positive time per token.
/// The reporting quantum of [`inverse_rate`] (it rounds to two places): two `decode_tps` values that differ by less than
/// this cannot be told apart, and a run-to-run band computed from them can read 0 % without the runs being identical.
/// The bench stall judge reads it as the floor of a meaningful gain (plan_26120919 lane C · live (bench) 2026-12-09).
pub const DECODE_TPS_RESOLUTION: f64 = 0.01;

fn inverse_rate(milliseconds: Option<f64>) -> Option<f64> {
    match milliseconds {
        Some(value) if value > 0.0 => Some(round_to_two_places(1000.0 / value)),
        _ => None,
    }
}

// ── error classification ────────────────────────────────────────────────────────

/// What [`classify_errors`] found: tool-boundary rejections against server faults.
#[derive(Clone, Debug, PartialEq)]
pub struct ErrorSplit {
    pub tool_boundary: usize,
    pub server: usize,
    /// Up to three reasons (first 200 characters) of the requests counted as server faults.
    pub unclassified_samples: Vec<String>,
    /// The observation exactly as the caller gave it (the original stores whatever value arrived).
    pub server_alive_at_bench_end: Record,
}

/// What a liveness observation says. The original compares by identity (`is False`, `is True`), so only the JSON
/// booleans classify; `0`, `1`, `""`, `null` and every other value are an unobserved server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Liveness {
    Dead,
    Alive,
    Unobserved,
}

impl Liveness {
    pub fn of(observation: &Record) -> Self {
        match observation {
            Record::Bool(false) => Liveness::Dead,
            Record::Bool(true) => Liveness::Alive,
            _ => Liveness::Unobserved,
        }
    }

    fn boundary_exemption(self) -> &'static str {
        match self {
            Self::Dead => "disabled(server dead at bench end)",
            Self::Alive => "enabled(server alive)",
            Self::Unobserved => "enabled(liveness unobserved)",
        }
    }
}

impl ErrorSplit {
    /// The `boundary_exemption` label: whether the tool-boundary exemption was allowed to apply.
    pub fn boundary_exemption(&self) -> &'static str {
        Liveness::of(&self.server_alive_at_bench_end).boundary_exemption()
    }

    pub fn to_value(&self) -> Record {
        Record::object([
            (
                "tool_boundary",
                Record::Integer(self.tool_boundary.to_string()),
            ),
            ("server", Record::Integer(self.server.to_string())),
            (
                "unclassified_samples",
                Record::Array(
                    self.unclassified_samples
                        .iter()
                        .map(|text| Record::string(text))
                        .collect(),
                ),
            ),
            (
                "server_alive_at_bench_end",
                self.server_alive_at_bench_end.clone(),
            ),
            (
                "boundary_exemption",
                Record::string(self.boundary_exemption()),
            ),
        ])
    }
}

/// The position `index` selects in a list of `length` items (`list[index]`), `None` where Python raises
/// `IndexError`/`TypeError`: only `int` and `bool` are valid list indices, and negative ones count from the end.
fn list_position(index: JsonField<'_>, length: usize) -> Option<usize> {
    let Real::Int(number) = Real::of(index)? else {
        return None;
    };
    let length = BigInt::from(length);
    let position = if number.is_negative() {
        number + &length
    } else {
        number
    };
    if position.is_negative() || position >= length {
        return None;
    }
    position.to_usize()
}

/// `run["benchmarks"][index]["requests"]["errored"]`, `None` where the original's `except (KeyError, IndexError,
/// TypeError)` would answer `None`. `index` is the caller's value as it is: a list needs an integer, a mapping
/// needs a (string) key.
fn errored_records<'a>(run: JsonField<'a>, index: JsonField<'_>) -> Option<JsonField<'a>> {
    let benchmarks = report_member(run, "benchmarks")?;
    let selected = if let Some(runs) = ReportList::of(benchmarks) {
        runs.get(list_position(index, runs.len())?)?
    } else {
        match benchmarks {
            JsonField::Native(Value::Object(map)) => {
                let key = index.text()?;
                JsonField::Native(map.get(key.as_ref())?)
            }
            JsonField::Open(Record::Object(map)) => {
                let key = index.text_points()?;
                JsonField::Open(
                    &map.iter()
                        .find(|(name, _)| name.code_points().eq(key.code_points()))?
                        .1,
                )
            }
            // A string indexes to a string that cannot be subscripted again.
            _ => return None,
        }
    };
    report_member(report_member(selected, "requests")?, "errored")
}

/// Rejection patterns are ASCII. A surrogate separates them just like any non-ASCII character.
/// `classify_errors`: splits `requests.errored[]` into tool-boundary rejections and server faults.
///
/// A rejection is the tool's only when its message matches the closed pattern list **and** the request produced
/// output tokens; with `server_alive_at_bench_end is False` (the JSON `false`, not any falsy value) the exemption is void altogether. A document
/// without `requests.errored` is not split (`None`): unknown is not exempt.
pub fn classify_errors(
    run: &Record,
    benchmark_index: &Record,
    server_alive_at_bench_end: &Record,
) -> Outcome<Option<ErrorSplit>> {
    let liveness = Liveness::of(server_alive_at_bench_end);
    Ok(split_errors(
        JsonField::Open(run),
        JsonField::Open(benchmark_index),
        liveness,
    )?
    .map(|split| ErrorSplit {
        tool_boundary: split.tool_boundary,
        server: split.server,
        unclassified_samples: split.samples,
        server_alive_at_bench_end: server_alive_at_bench_end.clone(),
    }))
}

#[derive(Default)]
struct ErrorCounts {
    tool_boundary: usize,
    server: usize,
    samples: Vec<String>,
}

fn split_errors(
    run: JsonField<'_>,
    benchmark_index: JsonField<'_>,
    liveness: Liveness,
) -> Outcome<Option<ErrorCounts>> {
    let Some(errored) = errored_records(run, benchmark_index) else {
        return Ok(None);
    };
    let exemption_allowed = liveness != Liveness::Dead;
    let mut counts = ErrorCounts::default();
    let Some(records) = ReportList::of(errored) else {
        return Ok(Some(counts));
    };
    for position in 0..records.len() {
        let record = records.get(position).expect("within errored records");
        let info = dict_get_or_empty(Some(record), "info")?;
        let message = match dict_get(info, "error")? {
            Some(value) if value.truthy() => value.display_text(),
            _ => String::new(),
        };
        let produced = if truthy(dict_get(Some(record), "output_tokens")?) {
            true
        } else {
            let metrics = dict_get_or_empty(Some(record), "output_metrics")?;
            truthy(dict_get(metrics, "text_tokens")?)
        };
        let lowered = message.to_lowercase();
        let hit = TOOL_BOUNDARY_ERROR_PATTERNS
            .iter()
            .any(|pattern| lowered.contains(pattern));
        if hit && produced && exemption_allowed {
            counts.tool_boundary += 1;
        } else {
            counts.server += 1;
            if !message.is_empty() && counts.samples.len() < 3 {
                counts.samples.push(message.chars().take(200).collect());
            }
        }
    }
    Ok(Some(counts))
}

// ── speculative-decoding axis ───────────────────────────────────────────────────

/// The `spec` argument of [`build`]: the acceptance length (verbatim) and where it came from.
#[derive(Clone, Debug, PartialEq)]
pub struct SpecAxis {
    pub accept_len: Record,
    pub source: Record,
}

impl SpecAxis {
    /// `spec=None`: both entries absent.
    pub fn unspecified() -> Self {
        SpecAxis {
            accept_len: Record::Null,
            source: Record::Null,
        }
    }

    /// The axis declared absent on the command line: no acceptance length, provenance `declared-absent`.
    pub fn declared_absent() -> Self {
        SpecAxis {
            accept_len: Record::Null,
            source: Record::from_text("declared-absent".into()),
        }
    }

    /// `spec = spec or {}; spec.get("accept_len"), spec.get("source")` for whatever value the caller passed: a
    /// falsy value is the empty mapping, a mapping is read, and any other value has no `get`.
    pub fn from_argument(spec: &Record) -> Outcome<Self> {
        if !spec.is_truthy() {
            return Ok(SpecAxis::unspecified());
        }
        Ok(SpecAxis {
            accept_len: spec.get_or_null("accept_len")?.clone(),
            source: spec.get_or_null("source")?.clone(),
        })
    }

    /// The mapping form a caller hands to the report builder.
    pub fn to_value(&self) -> Record {
        Record::object([
            ("accept_len", self.accept_len.clone()),
            ("source", self.source.clone()),
        ])
    }
}

/// A Python number as the comparison operators see it: `bool` is an `int`.
enum Real {
    Int(BigInt),
    Float(f64),
}

impl Real {
    fn of(value: JsonField<'_>) -> Option<Real> {
        match value.number()? {
            crate::campaign_record::RecordNumber::Int(number) => Some(Real::Int(number)),
            crate::campaign_record::RecordNumber::Float(number) => Some(Real::Float(number)),
        }
    }
}

/// `rate <= limit` for a float `rate` and any value the caller declared as the ceiling: exact float/int
/// comparison, `TypeError` for a value that does not order against a float (including `None`).
fn rate_within(rate: f64, limit: JsonField<'_>) -> Outcome<bool> {
    match Real::of(limit) {
        Some(Real::Float(limit)) => Ok(rate <= limit),
        Some(Real::Int(limit)) => Ok(if rate.is_nan() {
            false
        } else if rate.is_infinite() {
            rate < 0.0
        } else {
            // rate <= n  <=>  ceil(rate) <= n for an integer n.
            num_traits::FromPrimitive::from_f64(rate.ceil())
                .is_some_and(|ceiling: BigInt| ceiling <= limit)
        }),
        None => Err(Failure::builtin(
            ErrorKind::TypeError,
            &format!(
                "'<=' not supported between instances of 'float' and '{}'",
                limit.type_name()
            ),
        )),
    }
}

/// `bool(accept_len and accept_len > 1.05)`.
fn spec_enabled(accept_len: JsonField<'_>) -> Outcome<bool> {
    if !accept_len.truthy() {
        return Ok(false);
    }
    match Real::of(accept_len) {
        Some(Real::Float(number)) => Ok(number > 1.05),
        Some(Real::Int(number)) => Ok(number > BigInt::from(1)),
        None => Err(Failure::builtin(
            ErrorKind::TypeError,
            &format!(
                "'>' not supported between instances of '{}' and 'float'",
                accept_len.type_name()
            ),
        )),
    }
}

/// `inherit_accept_len`: the spec axis from a `vllm bench serve` document. `path` is only named in messages and
/// in the provenance.
///
/// The source must look like a bench result: a document without an acceptance length *and* without `completed`
/// (for example a lite raw pointer document) is refused, because inheriting `None` from it silently was the root
/// of every spec-declared sweep being recorded as missing.
pub fn inherit_accept_len(src: &Record, path: &Record) -> Outcome<SpecAxis> {
    inherit_result(JsonField::Open(src), &path.display())
}

pub(crate) fn inherit_result(src: JsonField<'_>, path: &str) -> Outcome<SpecAxis> {
    let with_path = |prefix: &str, suffix: &str| format!("{prefix}{path}{suffix}");
    if !report_object(src) {
        return Err(Failure::Builtin(
            ErrorKind::ValueError,
            with_path("--accept-len-src 는 JSON 객체여야 한다: ", ""),
        ));
    }
    let value = src
        .get("spec_decode_acceptance_length")
        .filter(|field| !field.is_null())
        .or_else(|| src.get("accept_len").filter(|field| !field.is_null()));
    if value.is_none() && src.get("completed").is_none() {
        let hint = match src.get("bench_warm_json") {
            Some(pointer) => format!(
                " — lite raw 포인터 문서로 보인다(bench_warm_json={}). 가리키는 warm JSON 을 넘겨라",
                pointer.repr()
            ),
            None => String::new(),
        };
        return Err(Failure::Builtin(ErrorKind::ValueError,
            with_path(
                "--accept-len-src 가 `vllm bench serve` 결과가 아니다(수용길이 키도 completed 도 없다): ",
                &hint,
            ),
        ));
    }
    let accept_len = match (value, real_number(value)?) {
        (None, _) => Record::Null,
        (_, Some(number)) => Record::Float(number),
        (Some(other), None) => {
            return Err(Failure::builtin(
                ErrorKind::ValueError,
                &format!(
                    "--accept-len-src 의 수용길이가 수가 아니다: {}",
                    other.repr()
                ),
            ))
        }
    };
    Ok(SpecAxis {
        accept_len,
        source: Record::string(&with_path("inherited(", ")")),
    })
}

/// Attach the path spelling directly to the open JSON provenance field.
pub(crate) fn inherit_file_result(src: JsonField<'_>, path: &std::path::Path) -> Outcome<SpecAxis> {
    if let Some(path) = path.to_str() {
        return inherit_result(src, path);
    }
    let mut spec = inherit_result(src, &crate::cli::path_display(path))?;
    let mut provenance = std::ffi::OsString::from("inherited(");
    provenance.push(path.as_os_str());
    provenance.push(")");
    spec.source = crate::campaign_record::record_path(std::path::Path::new(&provenance));
    Ok(spec)
}

// ── build ───────────────────────────────────────────────────────────────────────

/// The arguments of [`build`] besides the document, each exactly as the Python caller passed it.
///
/// The original function takes arbitrary JSON values here and either uses them, stores them in the output or
/// fails at the operation that needs them, in a fixed order; nothing is validated up front. So every field is a
/// raw [`Record`] and the checks live at their operation (`benchmark_index` in the range test, `engine_max`
/// in the division, `spec` at its `.get`, `max_error_rate` in the validity comparison). The command line's own
/// typed values (`int`, `float`, `bool`, `None`) go through the same fields.
#[derive(Clone, Debug)]
pub struct BuildRequest<V = Record> {
    pub benchmark_index: V,
    /// The highest generation throughput the engine log reports (`None` when there is none).
    pub engine_max: V,
    pub spec: V,
    pub max_error_rate: V,
    pub server_alive_at_bench_end: V,
}

impl Default for BuildRequest {
    /// The original signature's defaults: `0`, `None`, `None`, `0.0`, `None`.
    fn default() -> Self {
        BuildRequest {
            benchmark_index: Record::int(0),
            engine_max: Record::Null,
            spec: Record::Null,
            max_error_rate: Record::Float(0.0),
            server_alive_at_bench_end: Record::Null,
        }
    }
}

/// `if not 0 <= benchmark_index < len(runs)` then `runs[benchmark_index]`, with the original's exceptions in
/// the original's order: `TypeError` when the value does not order against an int, `ValueError` for a number
/// out of range (its `%d` rendering truncates a float), `TypeError` from list indexing for a float that was
/// in range.
fn select_run(index: JsonField<'_>, length: usize) -> Outcome<BigInt> {
    let Some(number) = Real::of(index) else {
        return Err(Failure::builtin(
            ErrorKind::TypeError,
            &format!(
                "'<=' not supported between instances of 'int' and '{}'",
                index.type_name()
            ),
        ));
    };
    let length_big = BigInt::from(length);
    let inside = match &number {
        Real::Int(value) => !value.is_negative() && *value < length_big,
        Real::Float(value) => *value >= 0.0 && *value < length as f64,
    };
    if !inside {
        let shown = match &number {
            Real::Int(value) => value.to_string(),
            Real::Float(value) if value.is_nan() => {
                return Err(Failure::builtin(
                    ErrorKind::ValueError,
                    "cannot convert float NaN to integer",
                ))
            }
            Real::Float(value) if value.is_infinite() => {
                return Err(Failure::builtin(
                    ErrorKind::OverflowError,
                    "cannot convert float infinity to integer",
                ))
            }
            Real::Float(value) => {
                agent_runtime_support::decimal::int_from_float(*value)?.to_string()
            }
        };
        return Err(Failure::builtin(
            ErrorKind::ValueError,
            &format!("--benchmark-index {shown} 가 범위 밖이다(benchmarks {length}건)"),
        ));
    }
    match number {
        Real::Int(value) => Ok(value),
        Real::Float(_) => Err(Failure::builtin(
            ErrorKind::TypeError,
            "list indices must be integers or slices, not float",
        )),
    }
}

/// `streams[...]`: the declared concurrency of the selected run, where `streams` is whatever the document holds
/// (truthy). A list yields its element, a string its character, a mapping fails with `KeyError`.
fn declared_concurrency(
    streams: Option<JsonField<'_>>,
    index: &BigInt,
    index_repr: &str,
) -> Outcome<Option<JsonRecord>> {
    let Some(streams) = streams else {
        return Ok(None);
    };
    let length = streams.length().ok_or_else(|| {
        Failure::builtin(
            ErrorKind::TypeError,
            &format!("object of type '{}' has no len()", streams.type_name()),
        )
    })?;
    let (position, position_repr) = if *index < BigInt::from(length) {
        (
            index.to_usize().expect("index below stream length"),
            index_repr,
        )
    } else {
        (0, "0")
    };
    if let Some(items) = ReportList::of(streams) {
        return Ok(items
            .get(position)
            .filter(|item| !item.is_null())
            .map(JsonField::to_record));
    }
    if let Some(text) = streams.text_points() {
        Ok(text
            .code_points()
            .collect::<Vec<_>>()
            .get(position)
            .map(|&point| {
                JsonRecord::Open(Record::String(
                    agent_runtime_support::json::wire::Text::from_code_points(vec![point]),
                ))
            }))
    } else {
        Err(Failure::builtin(ErrorKind::KeyError, position_repr))
    }
}

/// `float(a) / float(b)` for ints, `b` non-zero.
fn quotient(numerator: &BigInt, denominator: &BigInt) -> Outcome<f64> {
    Ok(float_from_int(numerator)? / float_from_int(denominator)?)
}

/// `build`: a GuideLLM report document to the measurement object, in the program's key order.
pub fn build(doc: &Record, request: &BuildRequest) -> Outcome<Record> {
    build_record(
        JsonField::Open(doc),
        &BuildRequest {
            benchmark_index: JsonField::Open(&request.benchmark_index),
            engine_max: JsonField::Open(&request.engine_max),
            spec: JsonField::Open(&request.spec),
            max_error_rate: JsonField::Open(&request.max_error_rate),
            server_alive_at_bench_end: JsonField::Open(&request.server_alive_at_bench_end),
        },
    )
    .map(JsonRecord::into_open)
}

pub(crate) fn build_record(
    doc: JsonField<'_>,
    request: &BuildRequest<JsonField<'_>>,
) -> Outcome<JsonRecord> {
    if !report_object(doc) {
        return Err(Failure::builtin(
            ErrorKind::ValueError,
            "benchmarks.json 은 JSON 객체여야 한다",
        ));
    }
    let runs = match doc.get("benchmarks").and_then(ReportList::of) {
        Some(runs) if runs.len() != 0 => runs,
        _ => {
            return Err(Failure::builtin(
                ErrorKind::ValueError,
                "benchmarks[] 가 비었다 — 측정이 없다",
            ))
        }
    };
    let index = select_run(request.benchmark_index, runs.len())?;
    let run = runs
        .get(index.to_usize().expect("index is within the run list"))
        .expect("checked index");
    let Some(metrics) = dict_get(Some(run), "metrics")?.filter(|value| report_object(*value))
    else {
        return Err(Failure::builtin(
            ErrorKind::ValueError,
            &format!("benchmarks[{index}].metrics 가 없다"),
        ));
    };

    let tpot_median = stat(metrics, "time_per_output_token_ms", "median")?;
    let tpot_mean = stat(metrics, "time_per_output_token_ms", "mean")?;
    let request_latency_p99_s = p99_at(metrics.get("request_latency"))?;
    let decode_tps = inverse_rate(tpot_median);

    let successful = count(metrics, "successful");
    let errored = count(metrics, "errored");
    let incomplete = count(metrics, "incomplete");
    let total = count(metrics, "total");
    // `incomplete` is neither success nor failure: it counts as failed for validity, and stays listed apart.
    let failed = match (&errored, &incomplete) {
        (Some(errored), Some(incomplete)) => Some(errored + incomplete),
        _ => None,
    };

    let config = dict_get_or_empty(Some(run), "config")?;
    let profile = dict_get_or_empty(config, "profile")?;
    let streams = dict_get_or_empty(profile, "streams")?;
    let max_concurrency =
        match declared_concurrency(streams, &index, &request.benchmark_index.repr())? {
            Some(value) => value,
            None => optional_float(stat(metrics, "request_concurrency", "median")?),
        };

    // `if engine_max and decode_tps:` - the engine figure is whatever the caller gave (a number, a bool, or a
    // value that only fails when it is divided).
    let agreement = match decode_tps {
        Some(client) if request.engine_max.truthy() && client != 0.0 => {
            let engine = request
                .engine_max
                .number()
                .ok_or_else(|| {
                    Failure::builtin(
                        ErrorKind::TypeError,
                        &format!(
                            "unsupported operand type(s) for /: '{}' and 'float'",
                            request.engine_max.type_name()
                        ),
                    )
                })?
                .to_f64()?;
            let mut map = JsonRecord::object();
            map.set_record("engine_max", request.engine_max.to_record());
            map.set_record("client_decode_tps", JsonRecord::from_float(client));
            map.set_record(
                "ratio",
                JsonRecord::from_float(round_to_two_places(engine / client)),
            );
            map
        }
        _ => null_record(),
    };

    // A rate is known only when its counts are (plan_26120817 D5): a report without `errored`, `incomplete` or `total`
    // has no error rate, and an unknown rate is not 0 — it leaves the measurement invalid instead of passing it.
    // A zero total is a known empty run (rate 0; it has no successes, so it is invalid anyway).
    let known_rate = |failed: &Option<BigInt>| -> Result<Option<f64>, Failure> {
        match (failed, &total) {
            (Some(failed), Some(total)) if !total.is_zero() => Ok(Some(quotient(failed, total)?)),
            (Some(_), Some(_)) => Ok(Some(0.0)),
            _ => Ok(None),
        }
    };
    let error_rate = known_rate(&failed)?;
    // A tool-boundary rejection is not a server fault: split them, but swallow neither.
    let liveness = match request.server_alive_at_bench_end.boolean() {
        Some(false) => Liveness::Dead,
        Some(true) => Liveness::Alive,
        None => Liveness::Unobserved,
    };
    let split = split_errors(doc, request.benchmark_index, liveness)?;
    let (server_failed, error_split_source) = match &split {
        None => (
            failed.clone(),
            "unavailable(requests.errored 부재 — 전량을 서버 오류로 센다)",
        ),
        Some(split) => {
            // The list may be longer than the aggregate (warm-up requests are left out of the latter); summing
            // them over-counts server faults, which is the safe direction.
            // An absent `incomplete` count is unknown, not zero.
            (
                incomplete
                    .clone()
                    .map(|incomplete| BigInt::from(split.server) + incomplete),
                "measured(requests.errored[].info.error + output_tokens)",
            )
        }
    };
    let server_error_rate = known_rate(&server_failed)?;

    // `spec = spec or {}` and its `.get`s come after the error split and before anything of the output.
    let accept_len = request.spec.optional_member("accept_len")?;
    let spec_source = request.spec.optional_member("source")?;
    let tool_version = doc
        .get("metadata")
        .and_then(|metadata| report_member(metadata, "guidellm_version"));
    let version_known = truthy(tool_version);
    let tool_version = tool_version.map_or_else(null_record, JsonField::to_record);

    let int_or_none =
        |number: Option<BigInt>| number.map_or_else(null_record, JsonRecord::from_integer);
    let (tool_boundary_errors, server_errors, unclassified_samples, server_alive, exemption) =
        match split {
            None => (
                null_record(),
                null_record(),
                null_record(),
                null_record(),
                "n/a(분류 불가)",
            ),
            Some(split) => (
                JsonRecord::Native(split.tool_boundary.into()),
                JsonRecord::Native(split.server.into()),
                JsonRecord::array(
                    split
                        .samples
                        .into_iter()
                        .map(JsonRecord::from_text)
                        .collect(),
                ),
                request.server_alive_at_bench_end.to_record(),
                liveness.boundary_exemption(),
            ),
        };

    let mut record = JsonRecord::object();
    for (key, value) in [
        ("decode_tps", optional_float(decode_tps)),
        ("decode_tps_mean", optional_float(inverse_rate(tpot_mean))),
        (
            "output_throughput",
            optional_float(stat(metrics, "output_tokens_per_second", "mean")?),
        ),
        (
            "total_token_throughput",
            optional_float(stat(metrics, "tokens_per_second", "mean")?),
        ),
        (
            "ttft_ms_median",
            optional_float(stat(metrics, "time_to_first_token_ms", "median")?),
        ),
        (
            "ttft_ms_mean",
            optional_float(stat(metrics, "time_to_first_token_ms", "mean")?),
        ),
        (
            "itl_ms_median",
            optional_float(stat(metrics, "inter_token_latency_ms", "median")?),
        ),
        ("tpot_ms_median", optional_float(tpot_median)),
        (
            "ttft_ms_p99",
            optional_float(p99_at(metrics.get("time_to_first_token_ms"))?),
        ),
        (
            "ttft_ms_std",
            optional_float(stat(metrics, "time_to_first_token_ms", "std_dev")?),
        ),
        (
            "itl_ms_p99",
            optional_float(p99_at(metrics.get("inter_token_latency_ms"))?),
        ),
        (
            "itl_ms_std",
            optional_float(stat(metrics, "inter_token_latency_ms", "std_dev")?),
        ),
        (
            "tpot_ms_p99",
            optional_float(p99_at(metrics.get("time_per_output_token_ms"))?),
        ),
        (
            "tpot_ms_std",
            optional_float(stat(metrics, "time_per_output_token_ms", "std_dev")?),
        ),
        // GuideLLM reports request latency in seconds; the output contract is milliseconds.
        (
            "request_latency_ms_p99",
            optional_float(request_latency_p99_s.map(|seconds| seconds * 1000.0)),
        ),
        ("accept_len", accept_len.to_record()),
        (
            "spec_on",
            JsonRecord::Native(spec_enabled(accept_len)?.into()),
        ),
        ("completed", int_or_none(successful.clone())),
        ("failed", int_or_none(failed)),
        ("max_concurrency", max_concurrency),
        ("num_prompts", int_or_none(total)),
        ("engine_gen_throughput_max", request.engine_max.to_record()),
        ("client_engine_agreement", agreement),
        ("error_rate", error_rate.map_or_else(null_record, JsonRecord::from_float)),
        (
            "server_error_rate",
            server_error_rate.map_or_else(null_record, JsonRecord::from_float),
        ),
        ("tool_boundary_errors", tool_boundary_errors),
        ("server_errors", server_errors),
        ("unclassified_error_samples", unclassified_samples),
        (
            "error_split_source",
            JsonRecord::Native(error_split_source.into()),
        ),
        ("server_alive_at_bench_end", server_alive),
        (
            "boundary_exemption",
            JsonRecord::from_text(exemption.to_owned()),
        ),
        (
            "max_error_rate_declared",
            request.max_error_rate.to_record(),
        ),
        // `bool(successful and decode_tps is not None and server_error_rate <= max_error_rate)`: the ceiling is
        // compared only when the first two hold, so a ceiling that does not order fails only then. An unknown server
        // error rate (a count the report lacks) is invalid, never an implicit 0 (plan_26120817 D5).
        (
            "measurement_ok",
            JsonRecord::Native(Value::Bool(match (&successful, server_error_rate) {
                (Some(successful), Some(rate)) if !successful.is_zero() && decode_tps.is_some() => {
                    rate_within(rate, request.max_error_rate)?
                }
                _ => false,
            })),
        ),
        ("bench_tool", JsonRecord::Native(BENCH_TOOL.into())),
        ("bench_tool_version", tool_version),
        (
            "bench_tool_version_source",
            JsonRecord::Native(Value::from(if version_known {
                "measured(benchmarks.json metadata.guidellm_version)"
            } else {
                "unavailable"
            })),
        ),
        ("spec_axis_source", spec_source.to_record()),
        ("stat_set", JsonRecord::Native(STAT_SET.into())),
        ("errored", int_or_none(errored)),
        ("incomplete", int_or_none(incomplete)),
    ] {
        record.set_record(key, value);
    }
    Ok(record)
}

// ── prefix-cache observation ────────────────────────────────────────────────────

/// What [`carry_prefix_cache`] decided: the record for the output and the warning, if one is due.
#[derive(Debug, PartialEq)]
pub struct PrefixCacheCarry {
    pub record: Record,
    pub warning: Option<String>,
}

/// `prefix_cache_run` after the file has been loaded: a mapping yields a record holding only the closed key list
/// (in that list's order); anything else yields `None`. A hit rate of at least 0.5 only warns (never blocks).
/// `isinstance(rate, (int, float))` includes `bool`, as in Python.
pub fn carry_prefix_cache(observation: &Record) -> Outcome<PrefixCacheCarry> {
    let (record, warning) = prefix_cache_record(JsonField::Open(observation))?;
    Ok(PrefixCacheCarry {
        record: record.into_open(),
        warning,
    })
}

pub(crate) fn prefix_cache_record(
    observation: JsonField<'_>,
) -> Outcome<(JsonRecord, Option<String>)> {
    if !report_object(observation) {
        return Ok((null_record(), None));
    }
    let mut record = JsonRecord::object();
    for key in PREFIX_CACHE_KEYS {
        if let Some(value) = observation.get(key) {
            record.set_record(key, value.to_record());
        }
    }
    let rate = match observation.get("hit_rate_run") {
        Some(JsonField::Native(Value::Bool(true)) | JsonField::Open(Record::Bool(true))) => {
            Some(1.0)
        }
        Some(field) if field.type_name() == "float" => {
            real_number(Some(field))?.filter(|rate| *rate >= PREFIX_CACHE_WARN)
        }
        field => field
            .and_then(report_integer)
            .filter(|number| *number >= BigInt::from(1))
            .as_ref()
            .map(float_from_int)
            .transpose()?,
    };
    let warning = rate.map(|rate| {
        format!(
            "[parse_guidellm] WARN prefix cache 실행 적중률 {} — 같은 프롬프트 반복 또는 다른 트래픽 혼입 의심(requests_delta={}). TTFT 가 cache 도움을 받았을 수 있다.\n",
            format_fixed_decimal(rate, 2),
            observation.get("requests_delta").map_or_else(|| "None".to_string(), JsonField::repr),
        )
    });
    Ok((record, warning))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boolean_hit_rate_warns_with_the_same_text_in_both_record_paths() {
        let native = agent_runtime_support::serde_json::json!({
            "hit_rate_run": true,
            "requests_delta": 5,
        });
        let observation = Record::Object(vec![
            ("hit_rate_run".into(), Record::Bool(true)),
            ("requests_delta".into(), Record::Integer("5".into())),
        ]);
        let carried = carry_prefix_cache(&observation).unwrap();
        let (native_record, native_warning) =
            prefix_cache_record(JsonField::Native(&native)).unwrap();

        assert_eq!(carried.record, native_record.into_open());
        assert_eq!(
            carried.record.get("hit_rate_run"),
            Some(&Record::Bool(true))
        );
        assert_eq!(carried.warning, native_warning);
        assert!(carried.warning.unwrap().contains("1.00"));
    }
}
