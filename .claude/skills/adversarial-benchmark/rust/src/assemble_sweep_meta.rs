//! `assemble_sweep_meta`: the sweep index and its `meta` block, as the deployed `sweep_bench.sh` assembles them after a
//! sweep. This is the Rust owner of what used to be the Python program embedded in that script.
//!
//! The producer reads the serving files of one cell (config yaml, env file, node manifest, the engine log of the first
//! completed level and the per-level sidecars), decides every identity and provenance field once, and writes
//! `sweep_index.json`. Its contract is the original's:
//!
//! * The files are read with the original's naive expressions ([`crate::sweep_meta_scan`]); there is no YAML parser.
//! * Values measured by the run beat declared ones, and the declaration is kept beside them with a mismatch note.
//! * A reassembly (`REASSEMBLE=1`) inherits what the measurement made - its time, the measured image, the spec
//!   declaration, the repeat request, the measurement shape - and never reads Docker or the clock again.
//! * Naming (`gpu_key`), the repeat summary (`summarize`) and the lite figures (`build`, `read_lite_verdict`) are the
//!   crate's own owners, called directly; nothing here repeats their rules.
//! * The index is written with `json.dump(index, f, ensure_ascii=False, indent=2)` semantics: no final newline, UTF-8,
//!   the file is opened (and so emptied) before the text is produced, and text that cannot be encoded leaves the
//!   chunks that preceded it on disk.
//!
//! The environment is read through [`EnvSource`], and only the names the original reads (it never lists the
//! environment). `SDIR` is not among them: the original used it to import its Python helpers.

use crate::wire_text::{WireText, WireTextExt as _, wire_text, os_text};
use crate::campaign_record::{CampaignField as JsonField, CampaignRecord as JsonRecord};
use crate::guidellm::Failure;
use agent_runtime_support::decimal::{int_from_code_points, int_from_text};
use agent_runtime_support::text::is_digit_point as is_python_digit;
use crate::campaign_record::record_encode_failure as dump_failure;
use agent_runtime_support::json::wire::Record;
use crate::repeat_axis::SummarizeRequest;
use crate::repeat_text::cat;
use crate::report_support::ReportValue;
use crate::sweep_meta_scan as scan;
use agent_runtime_support::serde_json::Value;
use num_bigint::BigInt;
use std::os::unix::ffi::OsStrExt;

/// The program's name in its messages.
pub const PROGRAM: &str = "assemble_sweep_meta";

/// The number the interpreter refuses to print or parse beyond (`sys.get_int_max_str_digits()`).
const MAX_INT_DIGITS: usize = 4300;

/// Where the producer reads its environment variables from.
pub trait EnvSource {
    /// `os.environ.get(name)`: the value (an empty one is still a value), or `None` when the name is not set.
    fn get(&self, name: &str) -> Option<WireText>;
}

/// The environment variables the producer reads - the names the original program reads, in the order it first reads
/// them, and nothing else. The deployed boundary removes exactly these from an inherited environment before it sets
/// its own, and a check compares what a run actually asked for with this list.
pub const ENV_NAMES: [&str; 20] = [
    "CONFIG",
    "TOPO",
    "SWEEPDIR",
    "COMPLETED",
    "CFGYAML",
    "EF",
    "MANIFEST",
    "REASSEMBLE",
    "IMAGE_TAG_ACTUAL",
    "IMAGE_DIGEST_ACTUAL",
    "SERVE_PLANE",
    "VLLM_VER",
    "EASY_VLLM_VERSION",
    "LITE_RAW",
    "REPEATS",
    "REPEATS_SOURCE",
    "REPEAT_KIND",
    "CLAMP_LEVEL",
    "KNOB_RECORD",
    "ILEN",
];

/// `os.environ.get(name)`, for the names the producer is allowed to read.
fn var(env: &dyn EnvSource, name: &str) -> Option<WireText> {
    debug_assert!(
        ENV_NAMES.contains(&name),
        "{name} is not a producer variable"
    );
    env.get(name)
}

/// The environment of this process.
pub struct ProcessEnv;

impl EnvSource for ProcessEnv {
    fn get(&self, name: &str) -> Option<WireText> {
        std::env::var_os(name).map(|value| os_text(value.as_bytes()))
    }
}

/// A fixed set of variables (the self-test and the checks use it; nothing else is visible through it).
#[derive(Default)]
pub struct MapEnv {
    entries: Vec<(String, WireText)>,
}

impl MapEnv {
    pub fn new() -> Self {
        Self::default()
    }

    /// The variables as `(name, value)` text, in the order they were set.
    pub fn pairs(&self) -> Vec<(&str, String)> {
        self.entries
            .iter()
            .map(|(name, value)| (name.as_str(), value.to_utf8().unwrap_or_default()))
            .collect()
    }

    pub fn with(mut self, name: &str, value: &str) -> Self {
        self.entries.retain(|(own, _)| own != name);
        self.entries.push((name.to_string(), wire_text(value)));
        self
    }
}

impl EnvSource for MapEnv {
    fn get(&self, name: &str) -> Option<WireText> {
        self.entries
            .iter()
            .find(|(own, _)| own == name)
            .map(|(_, value)| value.clone())
    }
}

/// How a run ended.
#[derive(Debug, PartialEq)]
pub enum Ending {
    /// The index was written; the line to print on standard output (no newline).
    Done(WireText),
    /// `sys.exit(status)`: nothing more is printed.
    Status(i32),
    /// `raise SystemExit("reason")`: the reason goes to standard error with a newline, the status is 1.
    Reason(WireText),
    /// An exception nothing catches: the traceback and the status 1.
    Uncaught(Failure),
}

/// Everything a run produced: the standard-error text written before it ended, and how it ended.
#[derive(Debug, PartialEq)]
pub struct Produced {
    pub stderr: WireText,
    pub ending: Ending,
}

/// What stops the run before the index line.
enum Stop {
    Status(i32),
    Reason(WireText),
    Uncaught(Failure),
}

impl From<Failure> for Stop {
    fn from(failure: Failure) -> Self {
        Stop::Uncaught(failure)
    }
}

type Flow<T> = Result<T, Stop>;

const NULL: JsonRecord = JsonRecord::Native(Value::Null);

fn text(value: &str) -> Value {
    Value::String(value.to_owned())
}

fn na() -> JsonRecord {
    JsonRecord::Native(text("NA"))
}

fn key_error(name: &str) -> Failure {
    Failure::new("KeyError", &wire_text(name).repr())
}

fn required(env: &dyn EnvSource, name: &str) -> Flow<WireText> {
    var(env, name).ok_or_else(|| key_error(name).into())
}

/// `os.environ.get(name) or None`: an unset and an empty variable are both nothing.
fn non_empty(env: &dyn EnvSource, name: &str) -> Option<WireText> {
    var(env, name).filter(|value| !value.is_empty())
}

/// The `AttributeError` of `value.name` for a value that has no such attribute.
fn attribute_error(value: JsonField<'_>, name: &str) -> Failure {
    Failure::new(
        "AttributeError",
        &format!("'{}' object has no attribute '{name}'", value.type_name()),
    )
}

/// `value.get(key)` on a JSON value that should be an object.
fn get_of(value: JsonField<'_>, key: &str) -> Result<JsonRecord, Failure> {
    Ok(value.checked_get(key)?.map_or(NULL, JsonField::to_record))
}

/// `value.get(key) or default`.
fn get_or(
    value: JsonField<'_>,
    key: &str,
    default: impl FnOnce() -> JsonRecord,
) -> Result<JsonRecord, Failure> {
    Ok(value
        .checked_get(key)?
        .filter(|field| field.truthy())
        .map_or_else(default, JsonField::to_record))
}

/// `read(path)`: the text of a file (invalid UTF-8 replaced, newlines universal), or nothing for any `OSError`.
fn read(path: &WireText) -> Vec<char> {
    match crate::pyfs::read_bytes(path) {
        Ok(bytes) => crate::lite_engine_log::decode_log_text(&bytes),
        Err(_) => Vec::new(),
    }
}

/// A JSON file that may be absent or broken: `try: json.load(...) except (OSError, ValueError): ...`. Anything the
/// handler does not catch (a document nested beyond the recursion limit) is the failure.
fn load_json(path: &WireText) -> Flow<Option<JsonRecord>> {
    Ok(JsonRecord::load_optional(path)?)
}

fn join(base: &WireText, parts: &[&WireText]) -> WireText {
    crate::ospath::join(base, parts)
}

/// `"level_%02d" % level`.
fn level_dir(level: &BigInt) -> WireText {
    let shown = level.to_string();
    let (sign, digits) = match shown.strip_prefix('-') {
        Some(rest) => ("-", rest),
        None => ("", shown.as_str()),
    };
    let padding = 2usize.saturating_sub(sign.len() + digits.len());
    wire_text(&format!("level_{sign}{}{digits}", "0".repeat(padding)))
}

fn level_file(sweep_dir: &WireText, level: &BigInt, name: &WireText) -> WireText {
    join(sweep_dir, &[&level_dir(level), name])
}

/// `str.isdigit()`.
pub(crate) fn is_digit_text(value: &WireText) -> bool {
    !value.is_empty() && value.code_points().all(is_python_digit)
}

fn int_failure(error: agent_runtime_support::decimal::NumberError) -> Failure {
    Failure::new(error.class, &error.message)
}

fn scan_failure(failure: scan::ScanFailure) -> Failure {
    Failure::new(failure.class, &failure.message)
}

/// `or "NA"` over an optional text that is nothing when absent or empty.
fn or_na(value: Option<String>) -> Value {
    match value {
        Some(own) if !own.is_empty() => text(&own),
        _ => text("NA"),
    }
}

/// The four fields of a value that is measured first: value, source, declaration, mismatch note.
struct Measured {
    value: String,
    source: &'static str,
    declared: String,
    mismatch: String,
}

/// Existing checkpoint keys and measured labels preserve letters that had
/// no case in Unicode 15. Such letters also act as boundaries for final sigma.
fn lowercase_published_label(value: &str) -> String {
    let new_case_letter = |character: char| {
        !agent_runtime_support::text::is_printable(u32::from(character))
            && (character.is_uppercase() || character.is_lowercase())
    };
    let mut lowered = String::with_capacity(value.len());
    let mut start = 0;
    for (index, letter) in value.match_indices(new_case_letter) {
        lowered.push_str(&value[start..index].to_lowercase());
        lowered.push_str(letter);
        start = index + letter.len();
    }
    lowered.push_str(&value[start..].to_lowercase());
    lowered
}

fn model_key(model_path: &str) -> String {
    let basename = model_path
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or_default();
    lowercase_published_label(basename.trim_matches(agent_runtime_support::text::is_space))
}

#[cfg(test)]
mod case_tests {
    use super::{measured_first, model_key};

    #[test]
    fn checkpoint_keys_keep_existing_name_identity() {
        assert_eq!(model_key("/models/DeepSeek-V4-FLASH/"), "deepseek-v4-flash");
        assert_eq!(model_key("/models/ΟΣ"), "ος");
        assert_eq!(model_key("/models/AᲉΣ"), "aᲉσ");
        assert_ne!(model_key("/models/Ᲊ"), model_key("/models/ᲊ"));
    }

    #[test]
    fn measured_labels_compare_with_their_declarations() {
        for (observed, declared) in [("MXFP4", "mxfp4"), ("None", "NONE")] {
            let result = measured_first(Some(observed), Some(declared));
            assert_eq!(result.value, observed.to_ascii_lowercase());
            assert_eq!(result.declared, declared);
            assert_eq!(result.mismatch, "no");
        }
    }
}

/// `_measured_first(meas, decl)`: a measurement wins and the declaration is kept beside it; a mismatch is only judged
/// when both are known.
fn measured_first(measured: Option<&str>, declared: Option<&str>) -> Measured {
    let measured = measured.map(|value| {
        lowercase_published_label(value.trim_matches(agent_runtime_support::text::is_space))
    });
    let declared = declared
        .map(|value| value.trim_matches(agent_runtime_support::text::is_space))
        .filter(|value| !value.is_empty());
    let (value, source) = match (&measured, &declared) {
        (Some(own), _) => (own.clone(), "measured(engine log)"),
        (None, Some(own)) => ((*own).to_owned(), "declared(config yaml)"),
        (None, None) => ("NA".to_string(), "absent(both)"),
    };
    let mismatch = match (&measured, &declared) {
        (Some(m), Some(d)) => {
            if *m == lowercase_published_label(d) {
                "no".to_string()
            } else {
                format!("YES(measured={m} declared={d})")
            }
        }
        _ => "unknown".to_string(),
    };
    Measured {
        value,
        source,
        declared: declared.unwrap_or("NA").to_owned(),
        mismatch,
    }
}

fn append_measured(meta: &mut JsonRecord, name: &str, field: &Measured) {
    meta.set(name, text(&field.value));
    meta.set(&format!("{name}_source"), text(field.source));
    meta.set(&format!("{name}_declared"), text(&field.declared));
    meta.set(&format!("{name}_mismatch"), text(&field.mismatch));
}

/// `str(big)` for an integer the interpreter would print; beyond its digit limit it raises `ValueError`.
fn int_text(number: &BigInt) -> Option<String> {
    let shown = number.to_string();
    (shown.trim_start_matches('-').len() <= MAX_INT_DIGITS).then_some(shown)
}

/// The tensor-parallel size when the config does not declare one: from the manifest's per-node GPU count, with a
/// single-node topology counting one node (a `role: sub` entry of a single manifest is a control peer, not a worker).
fn derived_tensor_parallel(manifest: &[char], topology: &WireText) -> String {
    let gpus = scan::grep_yaml(manifest, "gpus_per_node");
    let manifest_topology = scan::grep_yaml(manifest, "topology")
        .filter(|own| !own.is_empty())
        .map_or_else(|| topology.clone(), |own| wire_text(&own));
    let parse = |value: &str| int_from_text(value);
    let derived = || -> Option<String> {
        let shown = manifest_topology.strip();
        let points = shown.code_points().collect::<Vec<_>>();
        let unquoted = points
            .iter()
            .position(|&p| p != u32::from('"'))
            .map_or(&points[points.len()..], |first| &points[first..]);
        let single = unquoted.starts_with(&"single".chars().map(u32::from).collect::<Vec<_>>());
        if single {
            return match gpus.as_deref().filter(|own| !own.is_empty()) {
                Some(count) => int_text(&parse(count).ok()?.max(BigInt::from(1))),
                None => Some("1".to_string()),
            };
        }
        let nodes = scan::role_entries(manifest);
        match gpus.as_deref().filter(|own| !own.is_empty()) {
            Some(count) if nodes > 0 => {
                int_text(&(BigInt::from(nodes.max(1)) * parse(count).ok()?))
            }
            _ => Some("1".to_string()),
        }
    };
    derived().unwrap_or_else(|| "1".to_string())
}

/// The recorded fields of the first level (in level order) whose sidecar can be read.
fn first_readable(
    sweep_dir: &WireText,
    levels: &[BigInt],
    name: &WireText,
) -> Flow<Option<JsonRecord>> {
    for level in levels {
        if let Some(found) = load_json(&level_file(sweep_dir, level, name))? {
            return Ok(Some(found));
        }
    }
    Ok(None)
}

/// The measurement-tool block: the tool the parser saw, its version, the declared error budget.
struct ToolMeasurement {
    tool: JsonRecord,
    version: JsonRecord,
    source: JsonRecord,
    error_rate: JsonRecord,
}

fn tool_fields(measured: Option<JsonField<'_>>) -> Flow<ToolMeasurement> {
    let Some(sidecar) = measured else {
        return Ok(ToolMeasurement {
            tool: na(),
            version: na(),
            source: JsonRecord::Native(text("unavailable")),
            error_rate: na(),
        });
    };
    Ok(ToolMeasurement {
        tool: get_or(sidecar, "bench_tool", || {
            JsonRecord::Native(text("vllm-bench-serve"))
        })?,
        version: get_or(sidecar, "bench_tool_version", na)?,
        source: get_or(sidecar, "bench_tool_version_source", || {
            JsonRecord::Native(text("declared(도구가 버전을 자기보고하지 않는다)"))
        })?,
        error_rate: sidecar
            .checked_get("max_error_rate_declared")?
            .filter(|field| !field.is_null())
            .map_or_else(na, JsonField::to_record),
    })
}

/// `json.dumps(value, ensure_ascii=False, sort_keys=True)`.
fn sorted_dumps(value: JsonField<'_>) -> Result<WireText, Failure> {
    fn sort_fields(record: &mut Record) {
        match record {
            Record::Object(fields) => {
                fields.sort_by(|(left, _), (right, _)| left.code_points().cmp(right.code_points()));
                fields.iter_mut().for_each(|(_, value)| sort_fields(value));
            }
            Record::Array(items) => items.iter_mut().for_each(sort_fields),
            _ => {}
        }
    }
    let mut record = value.to_record().into_open();
    sort_fields(&mut record);
    JsonRecord::Open(record).dumps_compact().map_err(dump_failure)
}


/// The dataset-provenance sidecars of every completed level: the first one that is not empty, whether any run sampled
/// with duplicates, and how many were read. Returns `None` when no sidecar exists.
struct DatasetScan {
    first: JsonRecord,
    duplicate: bool,
    runs: usize,
}

fn dataset_scan(
    sweep_dir: &WireText,
    levels: &[BigInt],
    cfg: &WireText,
) -> Flow<Option<DatasetScan>> {
    let file_name = cat!("dataset_", cfg, ".json");
    let mut first: Option<JsonRecord> = None;
    let mut duplicate = false;
    let mut runs = 0usize;
    for level in levels {
        let level_path = join(sweep_dir, &[&level_dir(level)]);
        let mut candidates = vec![join(&level_path, &[&file_name])];
        let mut run_files: Vec<WireText> = if crate::ospath::isdir(&level_path) {
            crate::pyfs::list_dir(&level_path)?
                .into_iter()
                .filter(|name| {
                    name.code_points()
                        .collect::<Vec<_>>()
                        .starts_with(&"run_".chars().map(u32::from).collect::<Vec<_>>())
                })
                .map(|name| join(&level_path, &[&name, &file_name]))
                .collect()
        } else {
            Vec::new()
        };
        run_files.sort_by(|left, right| left.code_points().cmp(right.code_points()));
        candidates.extend(run_files);
        for path in candidates {
            let Some(document) = load_json(&path)? else {
                continue;
            };
            runs += 1;
            if !duplicate {
                duplicate = document
                    .value()
                    .checked_get("duplicate_sampling")?
                    .is_some_and(JsonField::truthy);
            }
            if first.as_ref().is_none_or(|record| !record.value().truthy()) {
                first = Some(document);
            }
        }
    }
    Ok(first.map(|first| DatasetScan {
        first,
        duplicate,
        runs,
    }))
}

/// The lite block of the index: `lite_metrics` run on the lite leg's raw record, as the original does it. Any error
/// but `SystemExit` becomes a recorded failure instead of ending the run.
fn lite_block(env: &dyn EnvSource) -> Flow<JsonRecord> {
    let Some(raw_path) = non_empty(env, "LITE_RAW") else {
        return Ok(NULL);
    };
    if !crate::ospath::isfile(&raw_path) {
        return Ok(NULL);
    }
    match lite_attempt(&raw_path) {
        Ok(block) => Ok(block),
        Err(failure) if failure.class() == "SystemExit" => Err(Stop::Reason(failure.message())),
        Err(failure) => {
            let mut map = JsonRecord::object();
            map.set_record("raw_json", JsonRecord::from_text(raw_path));
            map.set_record(
                "error",
                JsonRecord::from_text(cat!("lite_metrics 산정 실패: ", failure.message())),
            );
            Ok(map)
        }
    }
}

fn lite_attempt(raw_path: &WireText) -> Result<JsonRecord, Failure> {
    let bytes = crate::pyfs::read_bytes(raw_path)?;
    let document = JsonRecord::parse_file(&bytes)
        .map_err(|error| crate::repeat_api_cli::wire_load_failure(&error))?;
    let reading = document.value();
    let built = crate::lite_metrics::build_reading(reading)?.to_record();
    let verdict = crate::lite_metrics::read_lite_verdict_record(reading);
    let verdict = verdict.map_or(Value::Null, |own| text(own.label()));
    let mut block = JsonRecord::object();
    block.set_record("raw_json", JsonRecord::from_text(raw_path.clone()));
    block.set("lite_verdict", verdict);
    for name in [
        "gen_tps",
        "gen_src",
        "cold_ttft_ms",
        "kv_gib",
        "capacity",
        "accept_len",
        "accept_len_src",
        "table",
        "engine",
    ] {
        block.set_record(
            name,
            built.value().get(name).map_or(NULL, JsonField::to_record),
        );
    }
    Ok(block)
}

/// The repeat request of this assembly. A reassembly takes it from the measurement-time index; a fresh one reads the
/// sweep driver's variables, and a level whose first run broke leaves its boundary fact to be read from that run.
struct RepeatRequest {
    requested: JsonRecord,
    source: JsonRecord,
    kind: JsonRecord,
    clamp: JsonRecord,
}

impl RepeatRequest {
    fn summarize(&self, levels: &JsonRecord) -> Result<JsonRecord, Failure> {
        let fields = [
            levels,
            &self.requested,
            &self.source,
            &self.kind,
            &self.clamp,
        ];
        if let [JsonRecord::Native(levels), JsonRecord::Native(requested), JsonRecord::Native(source), JsonRecord::Native(kind), JsonRecord::Native(clamp)] =
            fields
        {
            let summary = crate::repeat_axis::summarize(&SummarizeRequest {
                levels,
                requested,
                requested_source: source,
                kind,
                clamp_run: clamp,
            })?;
            if let Ok(summary) = summary.to_value() {
                return Ok(JsonRecord::Native(summary));
            }
        }
        let [levels, requested, source, kind, clamp] =
            fields.map(|record| record.clone().into_open());
        Ok(JsonRecord::Open(crate::repeat_axis::summarize_record(
            &SummarizeRequest {
                levels: &levels,
                requested: &requested,
                requested_source: &source,
                kind: &kind,
                clamp_run: &clamp,
            },
        )?))
    }
}

fn repeat_request(
    env: &dyn EnvSource,
    prior: Option<JsonField<'_>>,
    sweep_dir: &WireText,
) -> Flow<RepeatRequest> {
    if let Some(prior) = prior {
        let empty = JsonRecord::object();
        let recorded = prior
            .get("repetition")
            .filter(|record| record.is_object())
            .unwrap_or_else(|| empty.value());
        return Ok(RepeatRequest {
            requested: get_of(recorded, "requested")?,
            source: get_or(recorded, "requested_source", || {
                JsonRecord::Native(text(
                    "absent(기존 index 에 반복 축 기록 없음 — 신설 전 조립)",
                ))
            })?,
            kind: get_of(recorded, "kind")?,
            clamp: get_of(recorded, "clamp_run")?,
        });
    }
    let requested = match non_empty(env, "REPEATS").filter(is_digit_text) {
        Some(digits) => JsonRecord::from_integer(
            int_from_code_points(digits.code_points()).map_err(int_failure)?,
        ),
        None => NULL,
    };
    let optional = |name: &str| non_empty(env, name).map_or(NULL, JsonRecord::from_text);
    let mut clamp = NULL;
    if let Some(level) = non_empty(env, "CLAMP_LEVEL").filter(is_digit_text) {
        let number = int_from_code_points(level.code_points()).map_err(int_failure)?;
        let record = join(
            sweep_dir,
            &[
                &level_dir(&number),
                &wire_text(crate::repeat_axis::RUN_META_NAME),
            ],
        );
        clamp = match read_clamp_record(&record)? {
            Ok(document) => document,
            Err(reason) => {
                let mut map = JsonRecord::object();
                map.set_record("level", JsonRecord::from_integer(number));
                map.set("run", 1.into());
                map.set_record(
                    "unreadable",
                    JsonRecord::from_text(cat!(record, ": ", reason)),
                );
                map
            }
        };
    }
    Ok(RepeatRequest {
        requested,
        source: optional("REPEATS_SOURCE"),
        kind: optional("REPEAT_KIND"),
        clamp,
    })
}

/// The boundary record of the first run of the clamped level: its object, or the text of the error that made it
/// unreadable (`OSError`, `ValueError`, or the object check).
fn read_clamp_record(path: &WireText) -> Flow<Result<JsonRecord, WireText>> {
    Ok(match read_json_file(path)? {
        Ok(document) if document.value().is_object() => Ok(document),
        Ok(_) => Err(wire_text("객체가 아니다")),
        Err(reason) => Err(reason),
    })
}

/// The measurement-shape record the sweep driver left (`bench_knobs`): a reassembly takes the recorded one, a fresh
/// assembly reads the record file and refuses to write an index without it.
fn knob_record(env: &dyn EnvSource, prior: Option<JsonField<'_>>) -> Flow<JsonRecord> {
    if let Some(prior) = prior {
        return Ok(get_or(prior, "bench_knobs", || {
            let mut absent = JsonRecord::object();
            absent.set(
                "absent",
                text("측정 시점 index 에 bench_knobs 없음(프리셋 신설 전 측정 · plan_26101011)"),
            );
            absent
        })?);
    }
    let reason = match var(env, "KNOB_RECORD") {
        None => wire_text(&wire_text("KNOB_RECORD").repr()),
        Some(path) => match read_json_file(&path)? {
            Ok(document) => return Ok(document),
            Err(reason) => reason,
        },
    };
    Err(Stop::Reason(cat!(
        "[sweep_bench] bench_knobs 기록을 읽지 못했다(",
        reason,
        ") — 해소 기록 없는 index 를 내지 않는다"
    )))
}

/// `json.load(open(path, encoding="utf-8"))` with the error text of what `except (OSError, ValueError)` catches. A
/// nesting beyond the recursion limit is not caught and ends the run.
fn read_json_file(path: &WireText) -> Flow<Result<JsonRecord, WireText>> {
    let os = match crate::pyfs::os_string(path) {
        Ok(os) => os,
        Err(failure) => return Ok(Err(failure.into_failure().message())),
    };
    let bytes = match std::fs::read(&os) {
        Ok(bytes) => bytes,
        Err(error) => return Ok(Err(wire_text(&crate::cli::os_error_text(&error, path)))),
    };
    match JsonRecord::parse_file(&bytes) {
        Ok(document) => Ok(Ok(document)),
        Err(error) if error.is_value_error() => Ok(Err(wire_text(&error.to_string()))),
        Err(error) => Err(crate::repeat_api_cli::wire_load_failure(&error).into()),
    }
}

/// `datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")` for the current call.
pub fn current_utc_text() -> String {
    crate::utc::UtcInstant::now().evaluated_text()
}

/// Assembles the sweep index of one cell and writes it. `clock` is called once, for a fresh measurement, and not at
/// all for a reassembly (which inherits the measurement time).
pub fn assemble(env: &dyn EnvSource, clock: &dyn Fn() -> String) -> Produced {
    let mut stderr = WireText::default();
    let ending = match assemble_inner(env, clock, &mut stderr) {
        Ok(line) => Ending::Done(line),
        Err(Stop::Status(status)) => Ending::Status(status),
        Err(Stop::Reason(reason)) => Ending::Reason(reason),
        Err(Stop::Uncaught(failure)) => Ending::Uncaught(failure),
    };
    Produced { stderr, ending }
}

/// What the engine said about itself, side by side with what the config declared: quantization, KV dtype, attention
/// and MoE backends (value, source, declaration, mismatch), and the attention candidates the engine chose among.
struct EngineAxes {
    quantization: Measured,
    kv_dtype: Measured,
    attention: Measured,
    moe: Measured,
    attention_candidates: Option<Vec<String>>,
}

/// The measured-first axes of the engine log. A disagreement between a declaration and the measurement, and an
/// attention axis with no choice, are said on standard error (never judged here).
fn engine_axes(
    cfg_text: &[char],
    engine_log: &[char],
    runner: &[char],
    stderr: &mut WireText,
) -> EngineAxes {
    // Quantization and KV dtype: the engine's own configuration line is the only authority.
    let engine_config: Vec<char> = scan::engine_config_line(engine_log)
        .map(|own| own.chars().collect())
        .unwrap_or_default();
    let config_value = |key: &str| scan::engine_config_value(&engine_config, key);
    let quantization = measured_first(
        config_value("quantization").as_deref(),
        scan::grep_yaml(cfg_text, "quantization").as_deref(),
    );
    let kv_dtype = measured_first(
        config_value("kv_cache_dtype").as_deref(),
        scan::grep_yaml(cfg_text, "kv-cache-dtype").as_deref(),
    );

    // Attention and MoE backends: the request and the effective choice can differ.
    let attention_measured = scan::attention_backend(engine_log);
    let attention_candidates = scan::attention_candidates(engine_log);
    let attention_declared_raw = scan::declared_attention_backend(runner);
    let attention = measured_first(
        attention_measured.as_deref(),
        attention_declared_raw.as_deref(),
    );
    let moe_measured = scan::moe_backend(engine_log);
    let moe = measured_first(
        moe_measured.as_deref(),
        scan::grep_yaml(cfg_text, "moe-backend").as_deref(),
    );
    if [&quantization, &kv_dtype, &attention, &moe]
        .iter()
        .any(|field| field.mismatch.starts_with("YES"))
    {
        stderr.push_str(&format!(
            "[sweep_bench] ⚠ 선언↔실측 불일치 — quantization:{} · kv_cache_dtype:{} · attention_backend:{} · moe_backend:{}\n",
            quantization.mismatch, kv_dtype.mismatch, attention.mismatch, moe.mismatch
        ));
    }
    if let Some(candidates) = &attention_candidates {
        if candidates.len() <= 1 {
            let shown = Value::Array(candidates.iter().map(|own| text(own)).collect()).display();
            let requested = attention_declared_raw
                .clone()
                .filter(|own| !own.is_empty())
                .unwrap_or_else(|| "미선언".to_string());
            stderr.push_text(&cat!(
                "[sweep_bench] ⓘ 어텐션 축 무선택 — 후보 ",
                shown,
                " (요청 ",
                requested,
                " 는 실효 없음)\n"
            ));
        }
    }
    EngineAxes {
        quantization,
        kv_dtype,
        attention,
        moe,
        attention_candidates,
    }
}

/// Which node measured, in the vocabulary of the hint tag's node axis (`main`, `sub`, `cluster`), and where the answer
/// came from: an absent `self_role` is a default and says so, never a derivation.
fn measuring_node(topology: &WireText, manifest: &[char]) -> (String, String) {
    let self_role = scan::grep_yaml(manifest, "self_role");
    if topology.matches_text("multi") {
        (
            "cluster".to_string(),
            "derived(topology=multi — 쌍이 하나의 측정 정체성)".to_string(),
        )
    } else if self_role.as_deref() == Some("sub") {
        (
            "sub".to_string(),
            "derived(manifest.self_role=sub)".to_string(),
        )
    } else if let Some(role) = self_role.as_deref().filter(|own| !own.is_empty()) {
        (
            "main".to_string(),
            format!("derived(manifest.self_role={role})"),
        )
    } else {
        (
            "main".to_string(),
            "defaulted(self_role absent)".to_string(),
        )
    }
}

/// The measurement-tool and dataset provenance the runs left beside their results: the tool the parser saw, the image
/// the tool really ran from, and the dataset sidecars. Each is read from the first level that has the sidecar; a level
/// without it is skipped, and a cell without any leaves the fields at their "unavailable" values (or, for the dataset
/// block, out of the index).
fn append_sidecar_provenance(
    meta: &mut JsonRecord,
    sweep_dir: &WireText,
    ordered: &[BigInt],
    cfg: &WireText,
) -> Flow<()> {
    // The measurement tool, as the parser saw it in the first readable `measured.json`.
    let measured_name = wire_text("measured.json");
    let measurement = first_readable(sweep_dir, ordered, &measured_name)?;
    let ToolMeasurement {
        tool,
        version,
        source,
        error_rate,
    } = tool_fields(measurement.as_ref().map(JsonRecord::value))?;
    meta.set_record("bench_tool", tool);
    meta.set_record("bench_tool_version", version);
    meta.set_record("bench_tool_version_source", source);
    // Whether the server was alive when the bench ended: a second, separate read of the first readable
    // `measured.json` (the original loops over the levels twice). The file is not declared immutable, so the first
    // read is not reused: a file that changed or broke in between is seen as the second read finds it.
    let (alive, exemption) = match first_readable(sweep_dir, ordered, &measured_name)? {
        Some(sidecar) => (
            get_of(sidecar.value(), "server_alive_at_bench_end")?,
            get_of(sidecar.value(), "boundary_exemption")?,
        ),
        None => (NULL, NULL),
    };
    meta.set_record("server_alive_at_bench_end", alive);
    meta.set_record("boundary_exemption", exemption);
    meta.set_record("bench_max_error_rate", error_rate);

    // The measurement tool of the run: the image it really used, read from the run's own sidecar.
    let tool_name = cat!("bench_tool_", cfg, ".json");
    let (image_ref, image_digest_tool, endpoint) =
        match first_readable(sweep_dir, ordered, &tool_name)? {
            Some(sidecar) => (
                get_or(sidecar.value(), "image_ref", na)?,
                get_or(sidecar.value(), "observed_digest", na)?,
                get_or(sidecar.value(), "endpoint", na)?,
            ),
            None => (na(), na(), na()),
        };
    meta.set_record("bench_tool_image_ref", image_ref);
    let tool_digest_known = !image_digest_tool.value().text_is("NA");
    meta.set_record("bench_tool_image_digest", image_digest_tool);
    meta.set(
        "bench_tool_image_digest_source",
        text(if tool_digest_known {
            "measured(docker image inspect .RepoDigests)"
        } else {
            "unavailable"
        }),
    );
    meta.set_record("bench_endpoint", endpoint);

    // The dataset provenance of the runs: inherited from the per-run sidecars; no sidecar leaves the keys out.
    if let Some(datasets) = dataset_scan(sweep_dir, ordered, cfg)? {
        let first = datasets.first.value();
        for (field, name) in [
            ("dataset_kind", "dataset_kind"),
            ("dataset_source", "dataset_source"),
            ("dataset_id", "dataset_id"),
            ("dataset_revision", "dataset_revision"),
            ("source_sha256", "dataset_source_sha256"),
            ("preprocess_strategy", "dataset_preprocess_strategy"),
            ("seed", "dataset_seed"),
        ] {
            meta.set_record(name, get_of(first, field)?);
        }
        let column_map = first.checked_get("column_map")?;
        meta.set_record(
            "dataset_column_map",
            if let Some(columns) = column_map.filter(|field| field.truthy()) {
                JsonRecord::from_text(sorted_dumps(columns)?)
            } else {
                NULL
            },
        );
        let synthetic = first
            .get("dataset_kind")
            .is_some_and(|field| field.text_is("synthetic"));
        meta.set(
            "dataset_duplicate_sampling",
            if synthetic {
                Value::Null
            } else {
                Value::Bool(datasets.duplicate)
            },
        );
        meta.set_record("dataset_tokenizer", get_of(first, "tokenizer")?);
        meta.set_record(
            "dataset_provenance",
            JsonRecord::from_text(cat!(
                "measured(런별 사이드카 dataset_",
                cfg,
                ".json · ",
                datasets.runs.to_string(),
                " 런)"
            )),
        );
    }
    Ok(())
}

/// One entry per completed level, in level order: its measurement (or none when unreadable) and the path of the
/// level's raw bench result.
fn level_records(sweep_dir: &WireText, cfg: &WireText, ordered: &[BigInt]) -> Flow<JsonRecord> {
    let measured_name = wire_text("measured.json");
    let mut levels = Vec::with_capacity(ordered.len());
    for level in ordered {
        let measured = load_json(&level_file(sweep_dir, level, &measured_name))?;
        let mut entry = JsonRecord::object();
        entry.set_record("level", JsonRecord::from_integer(level.clone()));
        entry.set("status", text("ok"));
        entry.set_record("measured", measured.unwrap_or(NULL));
        entry.set_record(
            "bench_json",
            JsonRecord::from_text(level_file(sweep_dir, level, &cat!("bench_", cfg, ".json"))),
        );
        levels.push(entry);
    }
    Ok(JsonRecord::array(levels))
}

/// The lines of `truncation.log` that name a truncated level.
fn truncation_lines(sweep_dir: &WireText) -> Vec<Value> {
    let log = read(&join(sweep_dir, &[&wire_text("truncation.log")]));
    scan::split_lines(&log)
        .iter()
        .map(|line| scan::to_string(line))
        .filter_map(|line| {
            let line = line.trim_matches(|c: char| agent_runtime_support::text::is_space_point(u32::from(c)));
            (line.starts_with("level ") && line.contains("truncated")).then(|| text(line))
        })
        .collect()
}

fn prior_index(env: &dyn EnvSource, sweep_dir: &WireText) -> Flow<Option<JsonRecord>> {
    if !env
        .get("REASSEMBLE")
        .is_some_and(|value| value.matches_text("1"))
    {
        return Ok(None);
    }
    let path = join(sweep_dir, &[&wire_text("sweep_index.json")]);
    let recorded = load_json(&path)?;
    if !recorded.as_ref().is_some_and(|record| {
        record
            .value()
            .get("generated_utc")
            .is_some_and(JsonField::truthy)
    }) {
        return Err(Stop::Reason(wire_text(
            "[sweep_bench] --reassemble-only: 기존 index 의 generated_utc 부재 — 측정시각 승계 불가(날조 금지) → 중단",
        )));
    }
    Ok(recorded)
}

const NATIVE_IMAGE_SOURCE: &str = "measured(native serve proof · wheelhouse 원천 이미지)";

struct ImageObservations {
    declared: Option<String>,
    tag: JsonRecord,
    digest: JsonRecord,
    native_source: Option<String>,
}

impl ImageObservations {
    fn version_hint(&self) -> &str {
        self.native_source
            .as_deref()
            .or(self.declared.as_deref())
            .unwrap_or_default()
    }

    fn append(self, meta: &mut JsonRecord) {
        let tag_measured = !self.tag.value().text_is("NA");
        let source = if tag_measured {
            "measured(docker inspect)"
        } else if self.native_source.is_some() {
            NATIVE_IMAGE_SOURCE
        } else {
            "declared(envfile)"
        };
        let tag = if tag_measured {
            self.tag
        } else {
            self.native_source
                .or_else(|| self.declared.clone())
                .map_or_else(na, |tag| JsonRecord::Native(Value::String(tag)))
        };
        meta.set_record("image_tag", tag);
        meta.set("image_tag_source", text(source));
        meta.set("image_tag_declared", or_na(self.declared));
        let digest_known = !self.digest.value().text_is("NA");
        meta.set_record("image_digest", self.digest);
        meta.set(
            "image_digest_source",
            text(if digest_known {
                "measured(docker inspect .Image)"
            } else {
                "unavailable"
            }),
        );
    }
}

fn observe_image(
    env: &dyn EnvSource,
    env_text: &[char],
    prior: Option<JsonField<'_>>,
    sweep_dir: &WireText,
    cfg: &WireText,
) -> Flow<ImageObservations> {
    let declared = scan::grep_env(env_text, "IMAGE_TAG");
    let measured_text = |name: &str| {
        var(env, name)
            .map(|value| value.strip())
            .filter(|value| !value.is_empty())
            .map_or_else(na, JsonRecord::from_text)
    };
    let mut tag = measured_text("IMAGE_TAG_ACTUAL");
    let mut digest = measured_text("IMAGE_DIGEST_ACTUAL");
    let mut inherited_native = None;
    if let Some(prior) = prior {
        let recorded = get_or(prior, "meta", JsonRecord::object)?;
        let inherited = |value_key, source_key| -> Flow<JsonRecord> {
            let source = recorded.value().checked_get(source_key)?;
            if source
                .and_then(|field| field.display_text().to_utf8())
                .is_some_and(|value| value.starts_with("measured"))
            {
                Ok(get_or(recorded.value(), value_key, na)?)
            } else {
                Ok(na())
            }
        };
        tag = inherited("image_tag", "image_tag_source")?;
        digest = inherited("image_digest", "image_digest_source")?;
        if recorded
            .value()
            .checked_get("image_tag_source")?
            .is_some_and(|source| source.text_is(NATIVE_IMAGE_SOURCE))
        {
            inherited_native = tag
                .value()
                .text_points()
                .and_then(|value| value.to_utf8())
                .filter(|value| value != "NA");
            tag = na();
        }
    }
    let native = var(env, "SERVE_PLANE").is_some_and(|plane| plane.matches_text("native"));
    let attached_tag = native
        .then(|| var(env, "IMAGE_TAG_ACTUAL"))
        .flatten()
        .filter(|tag| !tag.matches_text("NA"));
    let native_source = if prior.is_some() {
        inherited_native
    } else if let Some(attached_tag) = attached_tag {
        // A live Native sweep passes the source from its verified attachment.
        tag = na();
        attached_tag
            .strip()
            .to_utf8()
            .filter(|source| !source.is_empty())
    } else if native && tag.value().text_is("NA") {
        let proof_path = join(
            &crate::ospath::dirname(sweep_dir),
            &[&cat!("serve_proof_", cfg, ".json")],
        );
        native_image_source(&proof_path)?
    } else {
        None
    };
    Ok(ImageObservations {
        declared,
        tag,
        digest,
        native_source,
    })
}

fn native_image_source(path: &WireText) -> Flow<Option<String>> {
    let proof = load_json(path)?;
    let Some(proof) = proof
        .as_ref()
        .map(JsonRecord::value)
        .filter(|proof| proof.is_object())
    else {
        return Ok(None);
    };
    if !proof
        .get("plane")
        .is_some_and(|field| field.text_is("native"))
        || !proof
            .get("status")
            .is_some_and(|field| field.text_is("PASS"))
    {
        return Ok(None);
    }
    let wheelhouse = get_or(proof, "wheelhouse", JsonRecord::object)?;
    let tag = get_or(wheelhouse.value(), "source_image_tag", || {
        JsonRecord::Native(text(""))
    })?;
    let tag = tag.value();
    if tag.type_name() != "str" {
        return Err(attribute_error(tag, "strip").into());
    }
    let stripped = tag.display_text().strip().to_utf8().unwrap_or_default();
    Ok((!stripped.is_empty()).then_some(stripped))
}

fn assemble_inner(
    env: &dyn EnvSource,
    clock: &dyn Fn() -> String,
    stderr: &mut WireText,
) -> Flow<WireText> {
    let cfg = required(env, "CONFIG")?;
    let topo = required(env, "TOPO")?;
    let sweep_dir = required(env, "SWEEPDIR")?;
    let mut completed: Vec<BigInt> = Vec::new();
    if let Some(listed) = var(env, "COMPLETED") {
        for word in split_words(&listed) {
            completed.push(int_from_code_points(word.code_points()).map_err(int_failure)?);
        }
    }

    let cfg_yaml = required(env, "CFGYAML")?;
    let cfg_text = read(&cfg_yaml);
    let env_file = required(env, "EF")?;
    let env_text = read(&env_file);
    let manifest_path = required(env, "MANIFEST")?;
    let manifest = read(&manifest_path);

    // A reassembly inherits what the measurement made; the clock is not read for it.
    let recorded = prior_index(env, &sweep_dir)?;
    let prior = recorded.as_ref().map(JsonRecord::value);
    let image = observe_image(env, &env_text, prior, &sweep_dir, &cfg)?;

    // The engine log of the first completed level that has one, and what the run said about itself.
    let mut ordered = completed.clone();
    ordered.sort();
    let mut engine_log: Vec<char> = Vec::new();
    for level in &ordered {
        let path = level_file(&sweep_dir, level, &cat!("engine_", cfg, ".log"));
        if crate::ospath::isfile(&path) {
            engine_log = read(&path);
            break;
        }
    }
    let engine_build = scan::engine_version(&engine_log);
    let vllm_build = engine_build.clone().unwrap_or_else(|| "NA".to_string());
    let image_chars: Vec<char> = image.version_hint().chars().collect();
    let mut vllm: Option<WireText> =
        non_empty(env, "VLLM_VER").or_else(|| non_empty(env, "EASY_VLLM_VERSION"));
    if vllm.is_none() {
        vllm = scan::image_line_version(&image_chars).map(WireText::from);
    }
    if vllm.is_none() {
        if let Some(build) = &engine_build {
            let build_chars: Vec<char> = build.chars().collect();
            vllm = scan::leading_version(&build_chars).map(WireText::from);
        }
    }
    let vllm = vllm
        .or_else(|| scan::comment_version(&cfg_text).map(WireText::from))
        .unwrap_or_else(|| wire_text("NA"));

    // The GPU model is the manifest's alone; without it the certificate key would be `NA`, so the run stops here.
    let gpu_model = scan::grep_yaml(&manifest, "gpu_model").filter(|own| !own.is_empty());
    let Some(gpu_model) = gpu_model else {
        // plan_26111708 B L8: the remedy names the live `scan_node.sh` launcher (scan_node.py is retired).
        stderr.push_text(&cat!(
            "[sweep_bench] FAIL: manifest(",
            var(env, "MANIFEST").unwrap_or_else(|| wire_text("?")),
            ") 에 gpu_model 이 없다 — 인증서 강한 키 gpu 를 NA 로 발행하지 않는다. terraforming_node 스캔(서브면 scan_node.sh --emit-sub-manifest)으로 채워라.\n"
        ));
        return Err(Stop::Status(2));
    };
    let gpu_key = crate::bench_naming::gpu_key_text(&wire_text(&gpu_model));

    let tensor_parallel = scan::grep_yaml(&cfg_text, "tensor-parallel-size")
        .unwrap_or_else(|| derived_tensor_parallel(&manifest, &topo));

    // The model axis is derived from the checkpoint directory name; the operating name is its own axis.
    let model_path = scan::grep_yaml(&cfg_text, "model").unwrap_or_default();
    let model_base = model_key(&model_path);
    let serving_name = scan::grep_env(&env_text, "SERVING_MODEL_NAME");
    let serving_config = serving_name
        .as_deref()
        .map_or_else(|| cfg.clone(), wire_text);
    let uses_fallback = model_base.is_empty();
    let (model_key, model_source) = if !uses_fallback {
        (
            WireText::from(model_base),
            "derived(model_path basename · lowercased)",
        )
    } else if let Some(name) = &serving_name {
        (wire_text(name), "fallback(serving_model_name)")
    } else {
        (cfg.clone(), "fallback(config_name)")
    };
    if uses_fallback {
        stderr.push_text(&cat!(
            "[sweep_bench] ⚠ config yaml 에 model 경로가 없어 강한키를 조합명으로 폴백했다 (model_source=",
            model_source,
            ") — 인증서 모델 축이 조합명이 된다\n"
        ));
    }

    let runner_path = join(&crate::ospath::dirname(&cfg_yaml), &[&cat!(cfg, ".sh")]);
    let runner = read(&runner_path);
    let EngineAxes {
        quantization,
        kv_dtype,
        attention,
        moe,
        attention_candidates,
    } = engine_axes(&cfg_text, &engine_log, &runner, stderr);

    // The speculative-decoding declaration; a reassembly inherits the one of the measurement time.
    let declaration = scan::spec_declaration(crate::ospath::isfile(&cfg_yaml), &cfg_text, &runner)
        .map_err(scan_failure)?;
    let mut spec_state = JsonRecord::Native(text(declaration.state));
    let mut spec_k = declaration.k.map_or(NULL, JsonRecord::from_integer);
    let mut spec_source = JsonRecord::Native(text(&declaration.source));
    if let Some(prior) = prior {
        let recorded = get_or(prior, "meta", JsonRecord::object)?;
        let state = get_of(recorded.value(), "spec_declared")?;
        if ["on", "off", "unknown"]
            .iter()
            .any(|name| state.value().text_is(name))
        {
            spec_state = state;
            spec_k = get_of(recorded.value(), "spec_declared_k")?;
            spec_source = get_or(recorded.value(), "spec_declared_source", || {
                JsonRecord::Native(text("inherited(기존 sweep_index · 출처 미기재)"))
            })?;
        } else {
            spec_source = JsonRecord::Native(text(&format!(
                "retro(reassemble · 현재 config 기준 · 측정 시점 보장 없음) {}",
                declaration.source
            )));
        }
    }

    let (measured_node, measured_node_source) = measuring_node(&topo, &manifest);

    let yaml_or_na = |key: &str| or_na(scan::grep_yaml(&cfg_text, key));
    let manifest_or_na = |key: &str| or_na(scan::grep_yaml(&manifest, key));
    let ple_mmap = scan::grep_env(&env_text, "VLLM_PLE_MMAP").as_deref() == Some("1");

    let mut meta = JsonRecord::object();
    meta.set_record("model", JsonRecord::from_text(model_key));
    meta.set("measured_node", text(&measured_node));
    meta.set("measured_node_source", text(&measured_node_source));
    meta.set("model_source", text(model_source));
    meta.set_record("serving_config", JsonRecord::from_text(serving_config));
    meta.set_record("config_name", JsonRecord::from_text(cfg.clone()));
    meta.set("gpu_model", text(&gpu_model));
    meta.set_record("gpu_key", JsonRecord::from_text(gpu_key));
    meta.set_record("vllm_version", JsonRecord::from_text(vllm));
    meta.set("vllm_build", text(&vllm_build));
    append_measured(&mut meta, "quantization", &quantization);
    meta.set_record("topology", JsonRecord::from_text(topo.clone()));
    meta.set("tensor_parallel_size", text(&tensor_parallel));
    meta.set("driver_version", manifest_or_na("driver_version"));
    meta.set("cuda_version", manifest_or_na("cuda_version"));
    image.append(&mut meta);
    meta.set("max_model_len", yaml_or_na("max-model-len"));
    meta.set("max_num_seqs", yaml_or_na("max-num-seqs"));
    meta.set("kv_cache_memory_bytes", yaml_or_na("kv-cache-memory-bytes"));
    append_measured(&mut meta, "kv_cache_dtype", &kv_dtype);
    meta.set(
        "gpu_memory_utilization",
        yaml_or_na("gpu-memory-utilization"),
    );
    meta.set("ple_mode", text(if ple_mmap { "mmap" } else { "resident" }));
    meta.set(
        "ple_mode_source",
        text(if ple_mmap {
            "declared(envfile VLLM_PLE_MMAP=1)"
        } else {
            "defaulted(envfile VLLM_PLE_MMAP absent/0 = stock resident)"
        }),
    );
    append_measured(&mut meta, "moe_backend", &moe);
    append_measured(&mut meta, "attention_backend", &attention);
    meta.set(
        "attention_backend_candidates",
        attention_candidates.map_or(Value::Null, |list| {
            Value::Array(list.into_iter().map(Value::String).collect())
        }),
    );
    meta.set("enforce_eager", yaml_or_na("enforce-eager"));
    meta.set_record("spec_declared", spec_state);
    meta.set_record("spec_declared_k", spec_k);
    meta.set_record("spec_declared_source", spec_source);
    meta.set("serving_model_name", or_na(serving_name));
    meta.set("model_path", yaml_or_na("model"));

    append_sidecar_provenance(&mut meta, &sweep_dir, &ordered, &cfg)?;

    let levels = level_records(&sweep_dir, &cfg, &ordered)?;
    let truncated = truncation_lines(&sweep_dir);

    let lite = lite_block(env)?;

    let repetition = repeat_request(env, prior, &sweep_dir)?.summarize(&levels)?;

    let bench_knobs = knob_record(env, prior)?;

    let (generated_utc, input_len) = match prior {
        Some(prior) => (get_of(prior, "generated_utc")?, get_of(prior, "input_len")?),
        None => {
            let generated_utc = JsonRecord::Native(Value::String(clock()));
            let given = required(env, "ILEN")?;
            (
                generated_utc,
                JsonRecord::from_integer(
                    int_from_code_points(given.code_points()).map_err(int_failure)?,
                ),
            )
        }
    };
    let level_numbers = JsonRecord::array(
        ordered
            .iter()
            .cloned()
            .map(JsonRecord::from_integer)
            .collect(),
    );
    let truncated_count = truncated.len();

    let mut index = JsonRecord::object();
    index.set_record("config", JsonRecord::from_text(cfg));
    index.set_record("topology", JsonRecord::from_text(topo));
    index.set_record("generated_utc", generated_utc);
    index.set(
        "reassembled_from_raw",
        if prior.is_some() {
            Value::Bool(true)
        } else {
            Value::Null
        },
    );
    index.set("verdict_point_level", 1.into());
    index.set_record("meta", meta);
    index.set_record("lite", lite);
    index.set_record("levels", levels);
    index.set_record("repetition", repetition);
    index.set("truncated", Value::Array(truncated));
    index.set_record("input_len", input_len);
    index.set_record("bench_knobs", bench_knobs);

    let output = join(&sweep_dir, &[&wire_text("sweep_index.json")]);
    write_pretty_document(&output, &index, false)?;
    Ok(cat!(
        "[sweep_bench] sweep_index.json → ",
        output,
        " (완료 레벨 ",
        level_numbers.value().display_text(),
        " · 절삭 ",
        truncated_count.to_string(),
        "건)"
    ))
}

/// `os.environ["COMPLETED"].split()`: the words between whitespace of any Unicode kind.
fn split_words(value: &WireText) -> Vec<WireText> {
    let mut words = Vec::new();
    let mut current: Vec<u32> = Vec::new();
    for point in value.code_points() {
        if agent_runtime_support::text::is_space_point(point) {
            if !current.is_empty() {
                words.push(WireText::from_code_points(std::mem::take(&mut current)));
            }
        } else {
            current.push(point);
        }
    }
    if !current.is_empty() {
        words.push(WireText::from_code_points(current));
    }
    words
}

// ── writing the index ─────────────────────────────────────────────────────────────

/// `with open(path, "w", encoding="utf-8") as f: json.dump(index, f, ensure_ascii=False, indent=2)`.
///
/// The file is opened (created or emptied) before anything is encoded. `json.dump` writes the encoder's chunks one by
/// one, and a chunk that holds a lone surrogate cannot be encoded: the chunks before it have been written when the
/// error ends the run, the chunk itself and everything after it have not. Some producers append a newline after the dump.
pub(crate) fn write_pretty_document(
    path: &WireText,
    record: &JsonRecord,
    final_newline: bool,
) -> Result<(), Failure> {
    use std::io::Write;
    let mut file = crate::json_stream::open_for_writing(path)?;
    let dumped = record.dumps_cli_pretty().map_err(dump_failure)?;
    let write_failure = |error: std::io::Error| {
        Failure::new(
            crate::pyfs::os_error_class(&error),
            &crate::cli::os_error_text(&error, path),
        )
    };
    match crate::pyfs::strict_utf8(&dumped) {
        Ok(mut bytes) => {
            if final_newline {
                bytes.push(b'\n');
            }
            file.write_all(&bytes).map_err(write_failure)
        }
        Err(_) => {
            let (kept, failing) = split_at_failing_chunk(&record.clone().into_open(), &dumped);
            let prefix = crate::pyfs::strict_utf8(&kept)
                .expect("the chunks before the first lone surrogate are encodable");
            file.write_all(&prefix).map_err(write_failure)?;
            let failure = crate::pyfs::strict_utf8(&failing)
                .expect_err("the failing chunk holds a lone surrogate");
            Err(Failure::new("UnicodeEncodeError", &failure.to_string()))
        }
    }
}

fn is_surrogate(point: u32) -> bool {
    (0xD800..=0xDFFF).contains(&point)
}

/// Whether the first string (in output order) that holds a lone surrogate is an element of a list. The encoder
/// yields such an element together with the separator that precedes it; a key or a dict value is a chunk of its own.
fn first_surrogate_is_list_element(value: &Record) -> Option<bool> {
    match value {
        Record::Array(items) => {
            for item in items {
                match item {
                    Record::String(own) if own.code_points().any(is_surrogate) => return Some(true),
                    other => {
                        if let Some(found) = first_surrogate_is_list_element(other) {
                            return Some(found);
                        }
                    }
                }
            }
            None
        }
        Record::Object(fields) => {
            for (key, member) in fields {
                if key.code_points().any(is_surrogate) {
                    return Some(false);
                }
                match member {
                    Record::String(own) if own.code_points().any(is_surrogate) => return Some(false),
                    other => {
                        if let Some(found) = first_surrogate_is_list_element(other) {
                            return Some(found);
                        }
                    }
                }
            }
            None
        }
        _ => None,
    }
}

/// The dumped text split where the failing chunk begins: what `json.dump` has written before it, and the chunk.
fn split_at_failing_chunk(index: &Record, dumped: &WireText) -> (WireText, WireText) {
    let points = dumped.code_points().collect::<Vec<_>>();
    let quote = u32::from('"');
    let backslash = u32::from('\\');
    let is_closing_quote = |at: usize| {
        points[at] == quote
            && points[..at]
                .iter()
                .rev()
                .take_while(|&&p| p == backslash)
                .count()
                % 2
                == 0
    };
    let surrogate_at = points
        .iter()
        .position(|&p| is_surrogate(p))
        .expect("the text holds a lone surrogate");
    let opening = (0..surrogate_at)
        .rev()
        .find(|&at| is_closing_quote(at))
        .expect("a string token opens before its content");
    let closing = (surrogate_at..points.len())
        .find(|&at| is_closing_quote(at))
        .expect("a string token closes after its content");
    let mut start = opening;
    if first_surrogate_is_list_element(index) == Some(true) {
        // `[` or `,`, a newline and the indent: the separator the encoder yields in the same chunk
        while start > 0 && points[start - 1] == u32::from(' ') {
            start -= 1;
        }
        if start > 0 && points[start - 1] == u32::from('\n') {
            start -= 1;
        }
        start = start.saturating_sub(1);
    }
    (
        WireText::from_code_points(points[..start].to_vec()),
        WireText::from_code_points(points[start..=closing].to_vec()),
    )
}
