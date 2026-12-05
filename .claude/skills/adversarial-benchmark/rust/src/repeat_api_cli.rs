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
use crate::error::ErrorKind;

use crate::campaign_record::{record_points, record_text};
use crate::cli::{on_large_stack, write_stderr, PrintFailure, Streams, TRACEBACK_HEADER};
use crate::guidellm::Failure;
use crate::repeat_axis::{
    band_pct, parse_repeats, repetition_established, summarize_record, SummarizeRequest,
    AGGREGATE_KEYS, BAND_FORMULA, BAND_METRIC, CAMPAIGN_INIT_REL, IMPLEMENTED_REPEAT_KINDS,
    REPEAT_KINDS, REPEAT_KIND_COLD, REPEAT_KIND_WARM, RUN_DIR_PATTERN, RUN_META_NAME,
    RUN_METRIC_KEYS, SCHEMA_REL, SIGNAL_RUN_FAILED, STOP_KIND_CLAMP, STOP_KIND_REPEAT_BREAK,
};
use crate::repeat_cli::Runtime;
use crate::repeat_fs::{aggregate_level, record_run, AggregateRequest, RunBoundary};
use crate::repeat_owner::{load_campaign_budgets, resolve_repeats, RepoRoot, ResolveRequest};
use crate::wire_text::{wire_text, WireText, WireTextExt as _};
use crate::FULL_REPEATS_MIN;
use agent_runtime_support::json::wire::{
    self, Document, Fields, Kind, Number, Record, Text, Value as WireValue,
};

const NATIVE_HELP: &str = "repeat_axis_api Rust-only commands:\n  repeat_axis_api evaluate-jsonl   JSON lines on stdin: {id, operation, arguments} (API differential transport)\n  repeat_axis_api constants        the module constants as one JSON object\n  repeat_axis_api native-help      this text\n";
/// Wire encoding of the opt-in `result_json` transport; a bridge checks it to fail loudly against an older binary.
pub(crate) const JSON_VALUES_ENCODING: &str = "json-values-v1";

/// Runs the program and returns its exit status. `args` excludes the program name.
pub fn run(args: &[WireText], runtime: &Runtime, io: &mut Streams<'_>) -> i32 {
    let status = match args.first().and_then(WireText::to_utf8).as_deref() {
        Some("evaluate-jsonl") if args.len() == 1 => run_jsonl(runtime, io),
        Some("constants") if args.len() == 1 => {
            print_text(io, &ascii_record(&constants()).unwrap_or_default())
        }
        Some("native-help") if args.len() == 1 => match io.print_lines(&wire_text(NATIVE_HELP)) {
            Ok(()) => 0,
            Err(failure) => print_failed(io, &failure),
        },
        _ => {
            write_stderr(io, &wire_text(NATIVE_HELP));
            2
        }
    };
    io.finish(status)
}

pub(crate) fn print_text(io: &mut Streams<'_>, text: &str) -> i32 {
    match io.print(&wire_text(text)) {
        Ok(()) => 0,
        Err(failure) => print_failed(io, &failure),
    }
}

pub(crate) fn print_failed(io: &mut Streams<'_>, failure: &PrintFailure) -> i32 {
    let mut text = wire_text(TRACEBACK_HEADER);
    text.push_str(&failure.line());
    text.push_str("\n");
    write_stderr(io, &text);
    1
}

/// The constants of the original module. The floor is the one compiled in from the campaign schema.
pub(crate) fn record_strings(names: &[&str]) -> Record {
    Record::Array(names.iter().map(|name| record_text(name)).collect())
}

pub fn constants() -> Record {
    let mut map = Record::Object(Vec::new());
    map.set(
        "FULL_REPEATS_MIN",
        Record::Integer((FULL_REPEATS_MIN).to_string()),
    );
    map.set("REPEAT_KIND_WARM", record_text(REPEAT_KIND_WARM));
    map.set("REPEAT_KIND_COLD", record_text(REPEAT_KIND_COLD));
    map.set("REPEAT_KINDS", record_strings(&REPEAT_KINDS));
    map.set(
        "IMPLEMENTED_REPEAT_KINDS",
        record_strings(&IMPLEMENTED_REPEAT_KINDS),
    );
    map.set("RUN_META_NAME", record_text(RUN_META_NAME));
    map.set("RUN_DIR_PATTERN", record_text(RUN_DIR_PATTERN));
    map.set("SIGNAL_RUN_FAILED", record_text(SIGNAL_RUN_FAILED));
    map.set(
        "STOP_KIND_REPEAT_BREAK",
        record_text(STOP_KIND_REPEAT_BREAK),
    );
    map.set("STOP_KIND_CLAMP", record_text(STOP_KIND_CLAMP));
    map.set("RUN_METRIC_KEYS", record_strings(&RUN_METRIC_KEYS));
    map.set("BAND_METRIC", record_text(BAND_METRIC));
    map.set("BAND_FORMULA", record_text(BAND_FORMULA));
    map.set("AGGREGATE_KEYS", record_strings(&AGGREGATE_KEYS));
    map.set("CAMPAIGN_INIT_REL", record_text(CAMPAIGN_INIT_REL));
    map.set("SCHEMA_REL", record_text(SCHEMA_REL));
    map
}

// ── Python call binding ─────────────────────────────────────────────────────────

/// The named arguments of one benchmark operation. The owner applies its
/// defaults after binding, which distinguishes an omission from explicit null.
pub(crate) struct Signature {
    native: agent_runtime_support::json::call::Signature,
    positional: &'static [&'static str],
}

impl Signature {
    pub(crate) const fn new(
        name: &'static str,
        params: &'static [agent_runtime_support::json::call::Param],
        positional: &'static [&'static str],
    ) -> Self {
        Self {
            native: agent_runtime_support::json::call::Signature {
                name,
                params,
                rest: false,
            },
            positional,
        }
    }
}

macro_rules! owner_signature {
    ($name:expr; [$($positional:literal $(: $p_marker:ident)?),*], [$($keyword:literal $(: $k_marker:ident)?),*]) => {{
        const PARAMS: &[agent_runtime_support::json::call::Param] = &[
            $( $crate::repeat_api_cli::owner_signature!(@param $positional $(: $p_marker)?), )*
            $( $crate::repeat_api_cli::owner_signature!(@param $keyword $(: $k_marker)?), )*
        ];
        $crate::repeat_api_cli::Signature::new($name, PARAMS, &[$($positional),*])
    }};
    (@param $name:literal) => { agent_runtime_support::json::call::required($name) };
    (@param $name:literal : optional) => {
        agent_runtime_support::json::call::optional($name, || agent_runtime_support::serde_json::Value::Null)
    };
}
pub(crate) use owner_signature;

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
    pub(crate) fn bind_records<'a>(
        &self,
        arguments: RecordArguments<'a>,
    ) -> Result<BoundRecords<'a>, Failure> {
        match arguments {
            RecordArguments::Wire(args) => {
                self.check_keys(args.entries.iter().map(|entry| entry.name))?
            }
            RecordArguments::Records(entries) => {
                self.check_keys(entries.iter().map(|(key, _)| key))?
            }
        }
        Ok(BoundRecords(arguments))
    }

    fn check_keys<'a>(&self, keys: impl IntoIterator<Item = &'a Text<'a>>) -> Result<(), Failure> {
        use agent_runtime_support::json::call::ErrorKind as BindErrorKind;

        self.native.sources(0, keys).map(|_| ()).map_err(|error| {
            let message = match error.kind {
                BindErrorKind::UnexpectedKeyword(name) => format!(
                    "{}() got an unexpected keyword argument {}",
                    self.native.name,
                    agent_runtime_support::repr_text::exact::repr_code_points(
                        name.code_points(),
                        0
                    ),
                ),
                BindErrorKind::Missing { mut parameters } => {
                    let positional_count = parameters
                        .iter()
                        .take_while(|name| self.positional.contains(name))
                        .count();
                    let category = if positional_count == 0 {
                        "keyword-only"
                    } else {
                        parameters.truncate(positional_count);
                        "positional"
                    };
                    let count = parameters.len();
                    let plural = if count == 1 { "" } else { "s" };
                    format!(
                        "{}() missing {count} required {category} argument{plural}: {}",
                        self.native.name,
                        name_list(&parameters),
                    )
                }
                BindErrorKind::MultipleValues { .. } | BindErrorKind::TooManyPositionals { .. } => {
                    error.to_string()
                }
            };
            Failure::builtin(ErrorKind::TypeError, &message)
        })
    }
}

#[derive(Clone, Copy)]
pub(crate) enum RecordArguments<'a> {
    Wire(&'a PreparedArguments<'a>),
    Records(&'a [(Text<'static>, wire::Record)]),
}

pub(crate) struct BoundRecords<'a>(RecordArguments<'a>);

impl BoundRecords<'_> {
    pub(crate) fn get_or(&self, name: &str, default: wire::Record) -> wire::Record {
        self.optional(name).unwrap_or(default)
    }

    pub(crate) fn optional(&self, name: &str) -> Option<Record> {
        match self.0 {
            RecordArguments::Wire(args) => args.find(name).map(PreparedArgument::open_record),
            RecordArguments::Records(fields) => fields
                .iter()
                .find(|(key, _)| key.as_str() == Some(name))
                .map(|(_, value)| value.clone()),
        }
    }

    pub(crate) fn get(&self, name: &str) -> wire::Record {
        self.get_or(name, wire::Record::Null)
    }
}

const BAND_PCT: Signature = owner_signature!("band_pct"; ["values"], []);
const PARSE_REPEATS: Signature = owner_signature!("parse_repeats"; ["raw", "where"], []);
const SUMMARIZE: Signature = owner_signature!("summarize"; ["levels"], ["requested": optional, "requested_source": optional, "kind": optional, "clamp_run": optional]);
const REPETITION_ESTABLISHED: Signature =
    owner_signature!("repetition_established"; ["summary", "judgment_level"], []);
const LOAD_CAMPAIGN_BUDGETS: Signature =
    owner_signature!("load_campaign_budgets"; ["campaign_id": optional], ["repo_root": optional]);
const RESOLVE_REPEATS: Signature = owner_signature!("resolve_repeats"; ["argv_value": optional], ["argv_source": optional, "campaign_id": optional, "repo_root": optional, "preset_default": optional, "preset_source": optional]);
const RECORD_RUN: Signature = owner_signature!("record_run"; ["run_dir"], ["level", "run", "started_utc", "ended_utc", "run_bench_rc", "parse_rc"]);
const AGGREGATE_LEVEL: Signature = owner_signature!("aggregate_level"; ["level_dir"], ["requested", "requested_source", "kind": optional]);
const CONSTANTS: Signature = owner_signature!("constants"; [], []);

fn evaluate_operation(
    operation: &str,
    arguments: RecordArguments<'_>,
    runtime: &Runtime,
) -> Result<Record, Failure> {
    let repo_root = |call: &BoundRecords<'_>| {
        call.optional("repo_root")
            .as_ref()
            .map_or_else(RepoRoot::from_environment, RepoRoot::from_value)
    };
    match operation {
        "band_pct" => {
            let call = BAND_PCT.bind_records(arguments)?;
            Ok(band_pct(&call.get("values"))?.to_value())
        }
        "parse_repeats" => {
            let call = PARSE_REPEATS.bind_records(arguments)?;
            Ok(Record::Integer(
                parse_repeats(&call.get("raw"), &call.get("where"))?.to_string(),
            ))
        }
        "summarize" => {
            let call = SUMMARIZE.bind_records(arguments)?;
            let [levels, requested, source, kind, clamp_run] = [
                "levels",
                "requested",
                "requested_source",
                "kind",
                "clamp_run",
            ]
            .map(|name| call.get(name));
            summarize_record(&SummarizeRequest {
                levels: &levels,
                requested: &requested,
                requested_source: &source,
                kind: &kind,
                clamp_run: &clamp_run,
            })
        }
        "repetition_established" => {
            let call = REPETITION_ESTABLISHED.bind_records(arguments)?;
            Ok(
                repetition_established(&call.get("summary"), &call.get("judgment_level"))?
                    .to_value(),
            )
        }
        "load_campaign_budgets" => {
            let call = LOAD_CAMPAIGN_BUDGETS.bind_records(arguments)?;
            Ok(
                load_campaign_budgets(&call.get("campaign_id"), &repo_root(&call), &runtime.owner)?
                    .to_value(),
            )
        }
        "resolve_repeats" => {
            let call = RESOLVE_REPEATS.bind_records(arguments)?;
            let request = ResolveRequest {
                argv_value: call.get("argv_value"),
                argv_source: call.get("argv_source"),
                campaign_id: call.get("campaign_id"),
                preset_default: call.get("preset_default"),
                preset_source: call.get("preset_source"),
            };
            Ok(resolve_repeats(&request, &repo_root(&call), &runtime.owner)?.to_value())
        }
        "record_run" => {
            let call = RECORD_RUN.bind_records(arguments)?;
            let boundary = RunBoundary {
                level: call.get("level"),
                run: call.get("run"),
                started_utc: call.get("started_utc"),
                ended_utc: call.get("ended_utc"),
                run_bench_rc: call.get("run_bench_rc"),
                parse_rc: call.get("parse_rc"),
            };
            Ok(record_points(record_run(&call.get("run_dir"), &boundary)?))
        }
        "aggregate_level" => {
            let call = AGGREGATE_LEVEL.bind_records(arguments)?;
            let requested = call.get("requested");
            let source = call.get("requested_source");
            let kind = call.get_or("kind", record_text(REPEAT_KIND_WARM));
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
            CONSTANTS.bind_records(arguments)?;
            Ok(constants())
        }
        other => Err(Failure::builtin(
            ErrorKind::ValueError,
            &format!("unknown operation {}", wire_text(other).repr()),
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

pub(crate) fn transport_error(message: &str) -> Failure {
    Failure::builtin(ErrorKind::TypeError, message)
}

pub(crate) fn wire_load_failure(error: &wire::Error) -> Failure {
    let text = error.to_string();
    let kind = match error {
        wire::Error::TooDeep { .. } => ErrorKind::RecursionError,
        wire::Error::Encoding(_) => ErrorKind::UnicodeDecodeError,
        wire::Error::Syntax { .. } => ErrorKind::JsonDecodeError,
        wire::Error::IntegerTooLong { .. } | wire::Error::DuplicateKey(_) => ErrorKind::ValueError,
    };
    Failure::builtin(kind, text.strip_prefix("RecursionError: ").unwrap_or(&text))
}

/// The benchmark JSONL envelope borrows its validated input for the duration
/// of the operation. Only an argument or an echoed ID crosses the existing owner API.
pub(crate) struct RequestRow<'a> {
    fields: Fields<'a>,
}

impl<'a> RequestRow<'a> {
    fn new(fields: Fields<'a>) -> Self {
        Self { fields }
    }

    pub(crate) fn record_field(&self, name: &str) -> Option<wire::Record> {
        self.fields.get(name).map(wire::Record::decode)
    }

    pub(crate) fn has_arguments(&self) -> bool {
        self.fields.get("arguments").is_some() || self.fields.get("arguments_json").is_some()
    }

    pub(crate) fn text_field(&self, name: &str) -> Option<&str> {
        match self.fields.get(name)?.kind() {
            Kind::String(text) => Some(text.as_str().unwrap_or_default()),
            _ => None,
        }
    }

    pub(crate) fn id_record(&self) -> wire::Record {
        self.fields
            .get("id")
            .map_or(wire::Record::Null, wire::Record::decode)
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
            .ok_or_else(|| Failure::builtin(ErrorKind::KeyError, "'operation'"))?;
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
                    let doc = wire::from_str(text).map_err(|error| wire_load_failure(&error))?;
                    Input::Encoded(doc)
                } else {
                    Input::CodePoints(
                        wire::from_code_points(text.code_points(), false)
                            .map_err(|error| wire_load_failure(&error))?,
                    )
                }
            } else {
                Input::Raw(value)
            };
            entries.push(PreparedArgument {
                name,
                input: argument,
            });
        }
        Ok(PreparedArguments { entries })
    }
}

pub(crate) struct PreparedArguments<'a> {
    entries: Vec<PreparedArgument<'a>>,
}

impl<'a> PreparedArguments<'a> {
    pub(crate) fn record(&self, name: &str) -> Option<crate::campaign_record::CampaignRecord> {
        self.find(name).map(PreparedArgument::record)
    }

    fn find(&self, name: &str) -> Option<&PreparedArgument<'a>> {
        self.entries
            .iter()
            .find(|entry| entry.name.as_str() == Some(name))
    }
}

struct PreparedArgument<'a> {
    name: &'a Text<'a>,
    input: Input<'a>,
}

enum Input<'a> {
    Raw(WireValue<'a>),
    Encoded(Document<'a>),
    CodePoints(wire::Record),
}

impl PreparedArgument<'_> {
    fn record(&self) -> crate::campaign_record::CampaignRecord {
        crate::campaign_record::CampaignRecord::Open(self.open_record())
    }

    fn open_record(&self) -> wire::Record {
        match &self.input {
            Input::Raw(value) => wire::Record::decode(*value),
            Input::Encoded(doc) => wire::Record::decode(doc.root()),
            Input::CodePoints(record) => record.clone(),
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

pub(crate) fn ascii_record(record: &wire::Record) -> Result<String, Failure> {
    record
        .encode_text(wire::Format::Ascii)
        .map(|points| points.to_utf8().expect("ASCII JSON"))
        .map_err(crate::campaign_record::record_encode_failure)
}

pub(crate) fn record_exception(
    id: wire::Record,
    failure: &Failure,
    encoding: Wire,
) -> wire::Record {
    use wire::{Record, Text};

    let mut fields = Record::Object(Vec::new());
    fields.set("id", id);
    if encoding == Wire::JsonText {
        fields.set(
            "encoding",
            Record::String(JSON_VALUES_ENCODING.to_owned().into()),
        );
    }
    fields.set("kind", Record::String("exception".to_owned().into()));
    fields.set("type", Record::String(failure.class().to_owned().into()));
    fields.set(
        "message",
        Record::String(Text::from_code_points(
            failure.message().code_points().collect(),
        )),
    );
    fields
}

pub(crate) fn record_result(id: wire::Record, value: wire::Record, encoding: Wire) -> wire::Record {
    use wire::Record;

    let mut fields = Record::Object(Vec::new());
    fields.set("id", id.clone());
    match encoding {
        Wire::Values => {
            fields.set("kind", Record::String("value".to_owned().into()));
            fields.set("value", value);
        }
        Wire::JsonText => match ascii_record(&value) {
            Ok(text) => {
                fields.set(
                    "encoding",
                    Record::String(JSON_VALUES_ENCODING.to_owned().into()),
                );
                fields.set("kind", Record::String("value".to_owned().into()));
                fields.set("value_json", Record::String(text.into()));
            }
            Err(failure) => return record_exception(id, &failure, encoding),
        },
    }
    fields
}

pub(crate) fn record_operation_lines(
    text: &str,
    mut evaluate: impl FnMut(RequestRow<'_>) -> wire::Record,
) -> String {
    let mut out = String::new();
    for line in text.lines().filter(|line| !line.trim().is_empty()) {
        let record = read_operation_row(line, &mut evaluate)
            .unwrap_or_else(|failure| record_exception(wire::Record::Null, &failure, Wire::Values));
        match ascii_record(&record) {
            Ok(json) => out.push_str(&json),
            Err(failure) => {
                let id = record.get("id").cloned().unwrap_or(wire::Record::Null);
                out.push_str(
                    &ascii_record(&record_exception(id, &failure, Wire::Values))
                        .unwrap_or_default(),
                );
            }
        }
        out.push('\n');
    }
    out
}

fn read_operation_row<T>(
    line: &str,
    evaluate: &mut impl FnMut(RequestRow<'_>) -> T,
) -> Result<T, Failure> {
    let document = wire::from_str(line).map_err(|error| wire_load_failure(&error))?;
    let fields = document
        .root()
        .as_object()
        .ok_or_else(|| transport_error("operation row is not an object"))?;
    Ok(evaluate(RequestRow::new(fields)))
}

fn evaluate_row(row: RequestRow<'_>, runtime: &Runtime) -> Record {
    let id = row.id_record();
    let wire = row.output();
    let outcome = (|| {
        let operation = row.operation()?;
        let args = row.arguments()?;
        evaluate_operation(&operation, RecordArguments::Wire(&args), runtime)
    })();
    match outcome {
        Ok(value) => record_result(id, value, wire),
        Err(failure) => record_exception(id, &failure, wire),
    }
}

fn run_jsonl(runtime: &Runtime, io: &mut Streams<'_>) -> i32 {
    let mut bytes = Vec::new();
    if let Err(error) = io.stdin.read_to_end(&mut bytes) {
        write_stderr(
            io,
            &wire_text(&format!("[repeat_axis_api] ERROR stdin: {error}\n")),
        );
        return 2;
    }
    let text = match agent_runtime_support::encoding::decode_file_utf8(&bytes) {
        Ok(text) => text,
        Err(error) => {
            write_stderr(
                io,
                &wire_text(&format!("[repeat_axis_api] ERROR stdin: {error}\n")),
            );
            return 2;
        }
    };
    let output = on_large_stack(|| record_operation_lines(&text, |row| evaluate_row(row, runtime)));
    match io.print_lines(&wire_text(&output)) {
        Ok(()) => 0,
        Err(failure) => print_failed(io, &failure),
    }
}

/// Whether a failure is the configuration refusal of a missing repository root (for callers that map it).
pub fn is_configuration_error(failure: &Failure) -> bool {
    matches!(failure, Failure::RepeatAxisConfiguration(_))
}
