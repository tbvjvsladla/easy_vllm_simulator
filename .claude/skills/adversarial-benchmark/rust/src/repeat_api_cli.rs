//! `repeat_axis_api`: the Rust-only surface of the repeat axis, a separate program so that the `repeat_axis`
//! command line keeps answering exactly what the original did.
//!
//! * `evaluate-jsonl` - every public operation of the original module as a differential and bridge transport.
//!   Each stdin line is `{id, operation, arguments}`; each yields one line `{id, kind: value, value}` or
//!   `{id, kind: exception, type, message}`. Operations: `band_pct`, `parse_repeats`, `summarize`,
//!   `repetition_established`, `load_campaign_budgets`, `resolve_repeats`, `record_run`, `aggregate_level` and
//!   `constants`. Arguments follow the Python signatures (names, defaults, keyword-only parameters and the
//!   `TypeError` a wrong call raises). The operations that read the repository (`load_campaign_budgets`,
//!   `resolve_repeats`) take an optional `repo_root` argument, else `REPEAT_AXIS_REPO_ROOT`; path arguments are
//!   relative to the process's working directory.
//!   Opt-in: `arguments_json` (each argument as raw JSON text, decoded separately) and `result_json: true` (the
//!   result as compact ASCII JSON text in `value_json`), so the envelope never adds depth to a deep document.
//! * `constants` - the module constants as one JSON object, read from this crate (consumers' thin bridges ask
//!   here; no number or text is copied into a bridge).
//! * `native-help` - this list.

use crate::cli::{on_large_stack, write_stderr, PrintFailure, Streams, TRACEBACK_HEADER};
use crate::guidellm::Failure;
use crate::pyjson::{loads_text, loads_text_objects, LoadError};
use crate::pystr::PyStr;
use crate::pyvalue::{PyDict, PyValue};
use crate::repeat_axis::{
    band_pct, repetition_established, summarize_compat, SummarizeRequest, AGGREGATE_KEYS,
    BAND_FORMULA, BAND_METRIC, CAMPAIGN_INIT_REL, IMPLEMENTED_REPEAT_KINDS, REPEAT_KINDS,
    REPEAT_KIND_COLD, REPEAT_KIND_WARM, RUN_DIR_PATTERN, RUN_META_NAME, RUN_METRIC_KEYS,
    SCHEMA_REL, SIGNAL_RUN_FAILED, STOP_KIND_CLAMP, STOP_KIND_REPEAT_BREAK,
};
use crate::repeat_cli::Runtime;
use crate::repeat_fs::{aggregate_level, record_run, AggregateRequest, RunBoundary};
use crate::repeat_owner::{
    load_campaign_budgets, resolve_repeats, RepoRoot, ResolveRequest, CONFIGURATION_ERROR,
};
use crate::FULL_REPEATS_MIN;
use agent_runtime_support::json::wire::{
    self, Document, Fields, Kind, Number, Text, Value as WireValue,
};
use std::cell::OnceCell;

const NATIVE_HELP: &str = "repeat_axis_api Rust-only commands:\n  repeat_axis_api evaluate-jsonl   JSON lines on stdin: {id, operation, arguments} (API differential transport)\n  repeat_axis_api constants        the module constants as one JSON object\n  repeat_axis_api native-help      this text\n";
/// Wire encoding of the opt-in `result_json` transport; a bridge checks it to fail loudly against an older binary.
pub(crate) const JSON_VALUES_ENCODING: &str = "json-values-v1";

/// Runs the program and returns its exit status. `args` excludes the program name.
pub fn run(args: &[PyStr], runtime: &Runtime, io: &mut Streams<'_>) -> i32 {
    let status = match args.first().and_then(PyStr::to_utf8).as_deref() {
        Some("evaluate-jsonl") if args.len() == 1 => run_jsonl(runtime, io),
        Some("constants") if args.len() == 1 => {
            print_text(io, &constants().dumps_ascii().unwrap_or_default())
        }
        Some("native-help") if args.len() == 1 => match io.print_lines(&PyStr::new(NATIVE_HELP)) {
            Ok(()) => 0,
            Err(failure) => print_failed(io, &failure),
        },
        _ => {
            write_stderr(io, &PyStr::new(NATIVE_HELP));
            2
        }
    };
    io.finish(status)
}

pub(crate) fn print_text(io: &mut Streams<'_>, text: &str) -> i32 {
    match io.print(&PyStr::new(text)) {
        Ok(()) => 0,
        Err(failure) => print_failed(io, &failure),
    }
}

pub(crate) fn print_failed(io: &mut Streams<'_>, failure: &PrintFailure) -> i32 {
    let mut text = PyStr::new(TRACEBACK_HEADER);
    text.push_str(&failure.line());
    text.push_str("\n");
    write_stderr(io, &text);
    1
}

pub(crate) fn strings(names: &[&str]) -> PyValue {
    PyValue::List(names.iter().map(|name| PyValue::str(name)).collect())
}

/// The constants of the original module. The floor is the one compiled in from the campaign schema.
pub fn constants() -> PyValue {
    let mut map = PyDict::new();
    map.set("FULL_REPEATS_MIN", PyValue::int(FULL_REPEATS_MIN));
    map.set("REPEAT_KIND_WARM", PyValue::str(REPEAT_KIND_WARM));
    map.set("REPEAT_KIND_COLD", PyValue::str(REPEAT_KIND_COLD));
    map.set("REPEAT_KINDS", strings(&REPEAT_KINDS));
    map.set(
        "IMPLEMENTED_REPEAT_KINDS",
        strings(&IMPLEMENTED_REPEAT_KINDS),
    );
    map.set("RUN_META_NAME", PyValue::str(RUN_META_NAME));
    map.set("RUN_DIR_PATTERN", PyValue::str(RUN_DIR_PATTERN));
    map.set("SIGNAL_RUN_FAILED", PyValue::str(SIGNAL_RUN_FAILED));
    map.set(
        "STOP_KIND_REPEAT_BREAK",
        PyValue::str(STOP_KIND_REPEAT_BREAK),
    );
    map.set("STOP_KIND_CLAMP", PyValue::str(STOP_KIND_CLAMP));
    map.set("RUN_METRIC_KEYS", strings(&RUN_METRIC_KEYS));
    map.set("BAND_METRIC", PyValue::str(BAND_METRIC));
    map.set("BAND_FORMULA", PyValue::str(BAND_FORMULA));
    map.set("AGGREGATE_KEYS", strings(&AGGREGATE_KEYS));
    map.set("CAMPAIGN_INIT_REL", PyValue::str(CAMPAIGN_INIT_REL));
    map.set("SCHEMA_REL", PyValue::str(SCHEMA_REL));
    PyValue::Dict(map)
}

// ── Python call binding ─────────────────────────────────────────────────────────

/// The parameters of one Python function: `positional` may be given by keyword here (there is no other way on the
/// wire), `keyword_only` follow `*`. The names of parameters with defaults are listed so that an absent one is fine.
pub(crate) struct Signature {
    pub(crate) function: &'static str,
    pub(crate) positional: &'static [&'static str],
    pub(crate) keyword_only: &'static [&'static str],
    /// Parameters (of either kind) that have a default.
    pub(crate) optional: &'static [&'static str],
}

fn name_list(names: &[&str]) -> String {
    let quoted: Vec<String> = names.iter().map(|name| format!("'{name}'")).collect();
    match quoted.len() {
        1 => quoted[0].clone(),
        2 => format!("{} and {}", quoted[0], quoted[1]),
        _ => format!(
            "{}, and {}",
            quoted[..quoted.len() - 1].join(", "),
            quoted[quoted.len() - 1]
        ),
    }
}

impl Signature {
    /// The call `function(**arguments)`: an unexpected name first (in argument order), then the missing
    /// parameters, as CPython reports them.
    pub(crate) fn bind<'a>(&self, arguments: &'a PyDict) -> Result<Bound<'a>, Failure> {
        self.bind_arguments(CallArguments::Compat(arguments))
    }

    pub(crate) fn bind_arguments<'a>(
        &self,
        arguments: CallArguments<'a>,
    ) -> Result<Bound<'a>, Failure> {
        let known = |name: Option<&str>| {
            self.positional
                .iter()
                .chain(self.keyword_only)
                .any(|parameter| Some(*parameter) == name)
        };
        let unexpected = match arguments {
            CallArguments::Compat(args) => args
                .iter()
                .find(|(name, _)| {
                    !self
                        .positional
                        .iter()
                        .chain(self.keyword_only)
                        .any(|parameter| name.equals(parameter))
                })
                .map(|(name, _)| name.repr()),
            CallArguments::Wire(args) => args
                .entries
                .iter()
                .find(|entry| !known(entry.name.as_str()))
                .map(|entry| {
                    agent_runtime_support::repr_text::exact::repr_code_points(
                        entry.name.code_points(),
                        0,
                    )
                }),
        };
        if let Some(name) = unexpected {
            return Err(Failure::new(
                "TypeError",
                &format!(
                    "{}() got an unexpected keyword argument {name}",
                    self.function
                ),
            ));
        }
        let missing = |names: &[&'static str]| -> Vec<&'static str> {
            names
                .iter()
                .copied()
                .filter(|name| !self.optional.contains(name) && !arguments.contains(name))
                .collect()
        };
        let lacking = missing(self.positional);
        if !lacking.is_empty() {
            return Err(Failure::new(
                "TypeError",
                &format!(
                    "{}() missing {} required positional argument{}: {}",
                    self.function,
                    lacking.len(),
                    if lacking.len() == 1 { "" } else { "s" },
                    name_list(&lacking)
                ),
            ));
        }
        let lacking = missing(self.keyword_only);
        if !lacking.is_empty() {
            return Err(Failure::new(
                "TypeError",
                &format!(
                    "{}() missing {} required keyword-only argument{}: {}",
                    self.function,
                    lacking.len(),
                    if lacking.len() == 1 { "" } else { "s" },
                    name_list(&lacking)
                ),
            ));
        }
        Ok(Bound(arguments))
    }
}

#[derive(Clone, Copy)]
pub(crate) enum CallArguments<'a> {
    Compat(&'a PyDict),
    Wire(&'a PreparedArguments<'a>),
}

impl<'a> CallArguments<'a> {
    fn contains(self, name: &str) -> bool {
        match self {
            Self::Compat(args) => args.contains_key(name),
            Self::Wire(args) => args.find(name).is_some(),
        }
    }

    pub(crate) fn get(self, name: &str) -> Option<&'a PyValue> {
        match self {
            Self::Compat(args) => args.get(name),
            Self::Wire(args) => args.find(name).map(|entry| entry.value(args.nan_objects)),
        }
    }
}

pub(crate) struct Bound<'a>(CallArguments<'a>);

impl Bound<'_> {
    pub(crate) fn record(&self, name: &str) -> crate::campaign_record::CampaignRecord {
        use crate::campaign_record::CampaignRecord;
        match self.0 {
            CallArguments::Wire(args) => args
                .find(name)
                .map_or(CampaignRecord::NULL, PreparedArgument::record),
            CallArguments::Compat(args) => args
                .get(name)
                .cloned()
                .map_or(CampaignRecord::NULL, CampaignRecord::Wire),
        }
    }

    pub(crate) fn get(&self, name: &str) -> PyValue {
        self.0.get(name).cloned().unwrap_or(PyValue::None)
    }

    /// The argument as the caller gave it, borrowed (a missing one is `None`): for operations that only read it.
    pub(crate) fn get_ref(&self, name: &str) -> &PyValue {
        static NONE: PyValue = PyValue::None;
        self.0.get(name).unwrap_or(&NONE)
    }

    /// [`Bound::get_ref`] with a default for a missing argument.
    pub(crate) fn get_or_ref<'a>(&'a self, name: &str, default: &'a PyValue) -> &'a PyValue {
        self.0.get(name).unwrap_or(default)
    }

    pub(crate) fn get_or(&self, name: &str, default: PyValue) -> PyValue {
        self.0.get(name).cloned().unwrap_or(default)
    }

    /// `repo_root`: the argument when given, else the process's configured root.
    pub(crate) fn repo_root(&self) -> RepoRoot {
        match self.0.get("repo_root") {
            Some(value) => RepoRoot::from_value(value),
            None => RepoRoot::from_environment(),
        }
    }
}

const BAND_PCT: Signature = Signature {
    function: "band_pct",
    positional: &["values"],
    keyword_only: &[],
    optional: &[],
};
const PARSE_REPEATS: Signature = Signature {
    function: "parse_repeats",
    positional: &["raw", "where"],
    keyword_only: &[],
    optional: &[],
};
const SUMMARIZE: Signature = Signature {
    function: "summarize",
    positional: &["levels"],
    keyword_only: &["requested", "requested_source", "kind", "clamp_run"],
    optional: &["requested", "requested_source", "kind", "clamp_run"],
};
const REPETITION_ESTABLISHED: Signature = Signature {
    function: "repetition_established",
    positional: &["summary", "judgment_level"],
    keyword_only: &[],
    optional: &[],
};
const LOAD_CAMPAIGN_BUDGETS: Signature = Signature {
    function: "load_campaign_budgets",
    positional: &["campaign_id"],
    keyword_only: &["repo_root"],
    optional: &["campaign_id", "repo_root"],
};
const RESOLVE_REPEATS: Signature = Signature {
    function: "resolve_repeats",
    positional: &["argv_value"],
    keyword_only: &[
        "argv_source",
        "campaign_id",
        "repo_root",
        "preset_default",
        "preset_source",
    ],
    optional: &[
        "argv_value",
        "argv_source",
        "campaign_id",
        "repo_root",
        "preset_default",
        "preset_source",
    ],
};
const RECORD_RUN: Signature = Signature {
    function: "record_run",
    positional: &["run_dir"],
    keyword_only: &[
        "level",
        "run",
        "started_utc",
        "ended_utc",
        "run_bench_rc",
        "parse_rc",
    ],
    optional: &[],
};
const AGGREGATE_LEVEL: Signature = Signature {
    function: "aggregate_level",
    positional: &["level_dir"],
    keyword_only: &["requested", "requested_source", "kind"],
    optional: &["kind"],
};
const CONSTANTS: Signature = Signature {
    function: "constants",
    positional: &[],
    keyword_only: &[],
    optional: &[],
};

fn evaluate_operation(
    operation: &str,
    arguments: CallArguments<'_>,
    runtime: &Runtime,
) -> Result<PyValue, Failure> {
    match operation {
        "band_pct" => {
            let call = BAND_PCT.bind_arguments(arguments)?;
            Ok(band_pct(&call.get("values"))?.to_value())
        }
        "parse_repeats" => {
            let call = PARSE_REPEATS.bind_arguments(arguments)?;
            let raw = call.record("raw");
            Ok(PyValue::Int(crate::repeat_axis::parse_repeat_count(
                raw.value(),
                || call.get_ref("where").display_text(),
            )?))
        }
        "summarize" => {
            let call = SUMMARIZE.bind_arguments(arguments)?;
            let (levels, requested, source, kind, clamp_run) = (
                call.get("levels"),
                call.get("requested"),
                call.get("requested_source"),
                call.get("kind"),
                call.get("clamp_run"),
            );
            summarize_compat(&SummarizeRequest {
                levels: &levels,
                requested: &requested,
                requested_source: &source,
                kind: &kind,
                clamp_run: &clamp_run,
            })
        }
        "repetition_established" => {
            let call = REPETITION_ESTABLISHED.bind_arguments(arguments)?;
            Ok(
                repetition_established(&call.get("summary"), &call.get("judgment_level"))?
                    .to_value(),
            )
        }
        "load_campaign_budgets" => {
            let call = LOAD_CAMPAIGN_BUDGETS.bind_arguments(arguments)?;
            Ok(
                load_campaign_budgets(&call.get("campaign_id"), &call.repo_root(), &runtime.owner)?
                    .to_value(),
            )
        }
        "resolve_repeats" => {
            let call = RESOLVE_REPEATS.bind_arguments(arguments)?;
            let request = ResolveRequest {
                argv_value: call.get("argv_value"),
                argv_source: call.get("argv_source"),
                campaign_id: call.get("campaign_id"),
                preset_default: call.get("preset_default"),
                preset_source: call.get("preset_source"),
            };
            Ok(resolve_repeats(&request, &call.repo_root(), &runtime.owner)?.to_value())
        }
        "record_run" => {
            let call = RECORD_RUN.bind_arguments(arguments)?;
            let boundary = RunBoundary {
                level: call.get("level"),
                run: call.get("run"),
                started_utc: call.get("started_utc"),
                ended_utc: call.get("ended_utc"),
                run_bench_rc: call.get("run_bench_rc"),
                parse_rc: call.get("parse_rc"),
            };
            Ok(PyValue::Str(record_run(&call.get("run_dir"), &boundary)?))
        }
        "aggregate_level" => {
            let call = AGGREGATE_LEVEL.bind_arguments(arguments)?;
            let (requested, source) = (call.get("requested"), call.get("requested_source"));
            let kind = call.get_or("kind", PyValue::str(REPEAT_KIND_WARM));
            aggregate_level(
                &call.get("level_dir"),
                &AggregateRequest {
                    requested: &requested,
                    requested_source: &source,
                    kind: &kind,
                },
            )
        }
        "constants" => {
            CONSTANTS.bind_arguments(arguments)?;
            Ok(constants())
        }
        other => Err(Failure::new(
            "ValueError",
            &format!("unknown operation {}", PyStr::new(other).repr()),
        )),
    }
}

// ── evaluate-jsonl ──────────────────────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Wire {
    /// `{id, kind: value, value}`: the result is a nested JSON value.
    Values,
    /// `result_json: true`: `{id, encoding, kind: value, value_json}`.
    JsonText,
}

pub(crate) fn exception_record(id: PyValue, failure: &Failure, wire: Wire) -> PyValue {
    let mut map = PyDict::new();
    map.set("id", id);
    if wire == Wire::JsonText {
        map.set("encoding", PyValue::str(JSON_VALUES_ENCODING));
    }
    map.set("kind", PyValue::str("exception"));
    map.set("type", PyValue::str(failure.class));
    map.set("message", PyValue::Str(failure.message.clone()));
    PyValue::Dict(map)
}

pub(crate) fn value_record(id: PyValue, value: PyValue, wire: Wire) -> PyValue {
    let mut map = PyDict::new();
    map.set("id", id.clone());
    match wire {
        Wire::Values => {
            map.set("kind", PyValue::str("value"));
            map.set("value", value);
        }
        Wire::JsonText => match value.dumps_ascii() {
            Ok(text) => {
                map.set("encoding", PyValue::str(JSON_VALUES_ENCODING));
                map.set("kind", PyValue::str("value"));
                map.set("value_json", PyValue::str(&text));
            }
            Err(error) => {
                let text = error.to_string();
                let message = text
                    .strip_prefix(&format!("{}: ", error.python_type()))
                    .unwrap_or(&text)
                    .to_string();
                return exception_record(id, &Failure::new(error.python_type(), &message), wire);
            }
        },
    }
    PyValue::Dict(map)
}

pub(crate) fn transport_error(message: &str) -> Failure {
    Failure::new("TypeError", message)
}

pub(crate) fn load_failure(error: &LoadError) -> Failure {
    let text = error.to_string();
    match error {
        LoadError::TooDeep { .. } => Failure::new(
            "RecursionError",
            text.strip_prefix("RecursionError: ").unwrap_or(&text),
        ),
        LoadError::Decode { .. } => Failure::new("JSONDecodeError", &text),
        LoadError::Encoding(_) => Failure::new("UnicodeDecodeError", &text),
        LoadError::IntegerTooLong { .. } => Failure::new("ValueError", &text),
    }
}

/// The arguments of a row: `arguments` (nested JSON) or `arguments_json` (each argument a raw JSON text decoded on
/// its own); the two are mutually exclusive.
/// `nan_objects`: decode `arguments_json` texts so that a `NaN` is the decoder's shared object (see
/// `pyjson::loads_objects`).
pub(crate) fn row_arguments(row: &PyDict, nan_objects: bool) -> Result<PyDict, Failure> {
    match (row.get("arguments"), row.get("arguments_json")) {
        (Some(_), Some(_)) => Err(transport_error(
            "arguments and arguments_json are mutually exclusive",
        )),
        (Some(PyValue::Dict(arguments)), None) => Ok(arguments.clone()),
        (Some(other), None) => Err(transport_error(&format!(
            "arguments must be an object, got {}",
            other.type_name()
        ))),
        (None, Some(PyValue::Dict(texts))) => {
            let mut decoded = PyDict::new();
            for (name, text) in texts.iter() {
                let PyValue::Str(text) = text else {
                    return Err(transport_error(&format!(
                        "arguments_json values must be JSON texts, got {}",
                        text.type_name()
                    )));
                };
                decoded.insert(
                    name.clone(),
                    if nan_objects {
                        loads_text_objects(text)
                    } else {
                        loads_text(text)
                    }
                    .map_err(|error| load_failure(&error))?,
                );
            }
            Ok(decoded)
        }
        (None, Some(other)) => Err(transport_error(&format!(
            "arguments_json must be an object, got {}",
            other.type_name()
        ))),
        (None, None) => Ok(PyDict::new()),
    }
}

/// The benchmark JSONL envelope borrows its validated input for the duration
/// of the operation. Only an argument or an echoed ID crosses the existing owner API.
pub(crate) struct RequestRow<'a> {
    fields: Fields<'a>,
    nan_objects: bool,
}

impl<'a> RequestRow<'a> {
    pub(crate) fn id(&self) -> PyValue {
        self.fields.get("id").map_or(PyValue::None, |value| {
            argument_value(value, self.nan_objects)
        })
    }

    pub(crate) fn output(&self) -> Wire {
        if self
            .fields
            .get("result_json")
            .is_some_and(|value| matches!(value.kind(), Kind::Bool(true)))
        {
            Wire::JsonText
        } else {
            Wire::Values
        }
    }

    pub(crate) fn operation(&self) -> Result<String, Failure> {
        let value = self
            .fields
            .get("operation")
            .ok_or_else(|| Failure::new("KeyError", "'operation'"))?;
        match value.kind() {
            Kind::String(text) => Ok(text.as_str().unwrap_or_default().to_owned()),
            _ => Ok(wire::Record::decode(value).repr()),
        }
    }

    pub(crate) fn arguments(&self) -> Result<PreparedArguments<'a>, Failure> {
        let (fields, encoded) = match (
            self.fields.get("arguments"),
            self.fields.get("arguments_json"),
        ) {
            (Some(_), Some(_)) => {
                return Err(transport_error(
                    "arguments and arguments_json are mutually exclusive",
                ))
            }
            (Some(fields), None) => (fields, false),
            (None, Some(fields)) => (fields, true),
            (None, None) => {
                return Ok(PreparedArguments {
                    entries: Vec::new(),
                    nan_objects: self.nan_objects,
                })
            }
        };
        let fields = fields.as_object().ok_or_else(|| {
            transport_error(&format!(
                "{} must be an object, got {}",
                if encoded {
                    "arguments_json"
                } else {
                    "arguments"
                },
                wire_type(fields),
            ))
        })?;
        let mut entries = Vec::new();
        for (name, value) in fields.iter() {
            let argument = if encoded {
                let Kind::String(text) = value.kind() else {
                    return Err(transport_error(&format!(
                        "arguments_json values must be JSON texts, got {}",
                        wire_type(value),
                    )));
                };
                if let Some(text) = text.as_str() {
                    let doc = wire::from_str(text).map_err(|error| {
                        load_failure(&crate::campaign_record::load_error(error))
                    })?;
                    Input::Encoded(doc)
                } else {
                    let text = PyStr::from_code_points(text.code_points().collect());
                    let load = if self.nan_objects {
                        loads_text_objects
                    } else {
                        loads_text
                    };
                    Input::Compat(load(&text).map_err(|error| load_failure(&error))?)
                }
            } else {
                Input::Raw(value)
            };
            entries.push(PreparedArgument {
                name,
                input: argument,
                projected: OnceCell::new(),
            });
        }
        Ok(PreparedArguments {
            entries,
            nan_objects: self.nan_objects,
        })
    }
}

pub(crate) struct PreparedArguments<'a> {
    entries: Vec<PreparedArgument<'a>>,
    nan_objects: bool,
}

impl<'a> PreparedArguments<'a> {
    fn find(&self, name: &str) -> Option<&PreparedArgument<'a>> {
        self.entries
            .iter()
            .find(|entry| entry.name.as_str() == Some(name))
    }
}

struct PreparedArgument<'a> {
    name: &'a Text<'a>,
    input: Input<'a>,
    projected: OnceCell<PyValue>,
}

enum Input<'a> {
    Raw(WireValue<'a>),
    Encoded(Document<'a>),
    Compat(PyValue),
}

impl PreparedArgument<'_> {
    fn value(&self, nan_objects: bool) -> &PyValue {
        match &self.input {
            Input::Raw(value) => self
                .projected
                .get_or_init(|| argument_value(*value, nan_objects)),
            Input::Encoded(doc) => self
                .projected
                .get_or_init(|| argument_value(doc.root(), nan_objects)),
            Input::Compat(value) => value,
        }
    }

    fn record(&self) -> crate::campaign_record::CampaignRecord {
        use crate::campaign_record::CampaignRecord;
        match &self.input {
            Input::Raw(value) => CampaignRecord::Open(wire::Record::decode(*value)),
            Input::Encoded(doc) => CampaignRecord::Open(wire::Record::decode(doc.root())),
            Input::Compat(value) => CampaignRecord::Wire(value.clone()),
        }
    }
}

fn wire_type(value: WireValue<'_>) -> &'static str {
    match value.kind() {
        Kind::Null => "NoneType",
        Kind::Bool(_) => "bool",
        Kind::Number(Number::Integer(_)) => "int",
        Kind::Number(Number::Float(_)) => "float",
        Kind::String(_) => "str",
        Kind::Array(_) => "list",
        Kind::Object(_) => "dict",
    }
}

fn argument_value(value: WireValue<'_>, nan_objects: bool) -> PyValue {
    match value.kind() {
        Kind::Null => PyValue::None,
        Kind::Bool(flag) => PyValue::Bool(flag),
        Kind::Number(Number::Integer(n)) => PyValue::Int(n.parse().expect("validated integer")),
        Kind::Number(Number::Float("NaN")) if nan_objects => {
            agent_runtime_support::pyvalue::json_nan_constant()
        }
        Kind::Number(Number::Float(n)) => PyValue::Float(n.parse().expect("validated float")),
        Kind::String(text) => PyValue::Str(PyStr::from_code_points(text.code_points().collect())),
        Kind::Array(items) => PyValue::List(
            items
                .iter()
                .map(|value| argument_value(value, nan_objects))
                .collect(),
        ),
        Kind::Object(fields) => {
            let mut out = PyDict::new();
            for (name, value) in fields.iter() {
                out.insert(
                    PyStr::from_code_points(name.code_points().collect()),
                    argument_value(value, nan_objects),
                );
            }
            PyValue::Dict(out)
        }
    }
}

pub(crate) fn operation_lines(
    text: &str,
    nan_objects: bool,
    mut evaluate: impl FnMut(RequestRow<'_>) -> PyValue,
) -> String {
    let mut out = String::new();
    for line in text.lines().filter(|line| !line.trim().is_empty()) {
        let record = match wire::from_str(line) {
            Ok(doc) => match doc.root().as_object() {
                Some(fields) => evaluate(RequestRow {
                    fields,
                    nan_objects,
                }),
                None => exception_record(
                    PyValue::None,
                    &transport_error("operation row is not an object"),
                    Wire::Values,
                ),
            },
            Err(error) => exception_record(
                PyValue::None,
                &load_failure(&crate::campaign_record::load_error(error)),
                Wire::Values,
            ),
        };
        match record.dumps_ascii() {
            Ok(json) => out.push_str(&json),
            Err(error) => {
                let id = match &record {
                    PyValue::Dict(map) => map.get("id").cloned().unwrap_or(PyValue::None),
                    _ => PyValue::None,
                };
                let text = error.to_string();
                let message = text
                    .strip_prefix(&format!("{}: ", error.python_type()))
                    .unwrap_or(&text);
                out.push_str(
                    &exception_record(
                        id,
                        &Failure::new(error.python_type(), message),
                        Wire::Values,
                    )
                    .dumps_ascii()
                    .unwrap_or_default(),
                );
            }
        }
        out.push('\n');
    }
    out
}

fn evaluate_row(row: RequestRow<'_>, runtime: &Runtime) -> PyValue {
    let id = row.id();
    let wire = row.output();
    let outcome = (|| {
        let operation = row.operation()?;
        let args = row.arguments()?;
        evaluate_operation(&operation, CallArguments::Wire(&args), runtime)
    })();
    match outcome {
        Ok(value) => value_record(id, value, wire),
        Err(failure) => exception_record(id, &failure, wire),
    }
}

fn run_jsonl(runtime: &Runtime, io: &mut Streams<'_>) -> i32 {
    let mut bytes = Vec::new();
    if let Err(error) = io.stdin.read_to_end(&mut bytes) {
        write_stderr(
            io,
            &PyStr::new(&format!("[repeat_axis_api] ERROR stdin: {error}\n")),
        );
        return 2;
    }
    let text = match agent_runtime_support::text::decode_file_utf8(&bytes) {
        Ok(text) => text,
        Err(error) => {
            write_stderr(
                io,
                &PyStr::new(&format!("[repeat_axis_api] ERROR stdin: {error}\n")),
            );
            return 2;
        }
    };
    let output = on_large_stack(|| operation_lines(&text, false, |row| evaluate_row(row, runtime)));
    match io.print_lines(&PyStr::new(&output)) {
        Ok(()) => 0,
        Err(failure) => print_failed(io, &failure),
    }
}

/// Whether a failure is the configuration refusal of a missing repository root (for callers that map it).
pub fn is_configuration_error(failure: &Failure) -> bool {
    failure.class == CONFIGURATION_ERROR
}
