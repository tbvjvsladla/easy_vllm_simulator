//! `bench_preset_api`: the Rust-only surface of the preset contract, a separate program so that the `bench_preset`
//! command line keeps answering exactly what the original did.
//!
//! * `evaluate-jsonl` - every public and needed private operation of the original module as a differential and bridge
//!   transport. Each stdin line is `{id, operation, arguments}`; each yields one line `{id, kind: value, value}` or
//!   `{id, kind: exception, type, message}`. Operations: `validate_preset`, `load_bindings`, `preset_path`,
//!   `load_preset`, `serving_caps`, `check_dataset_runtime`, `dataset_cross_problems`, `_dataset_shape_problem`,
//!   `_parse_cli_value`, `_norm`, `_parse_knob_reasons`, `_parse_pins`, `_campaign_pins`, `_grep_yaml_int`, `resolve`
//!   and `constants`. Arguments follow the Python signatures (names, defaults, keyword-only parameters and the
//!   `TypeError` a wrong call raises). Operations that read the repository take an optional `repo_root` (else
//!   `BENCH_PRESET_REPO_ROOT`, else `REPEAT_AXIS_REPO_ROOT`), operations that read the skill directory an optional
//!   `skill_dir` (else `BENCH_PRESET_SKILL_DIR`); path arguments are relative to the process's working directory.
//!   Opt-in: `arguments_json` (each argument as raw JSON text, decoded separately) and `result_json: true` (the result
//!   as compact ASCII JSON text in `value_json`), so the envelope never adds depth to a deep document.
//! * `constants` - the module constants as one JSON object, read from this crate.
//! * `native-help` - this list.
use crate::error::ErrorKind;

use crate::bench_preset::{
    campaign_pins, check_dataset_runtime, dataset_cross_problems, dataset_shape_problem,
    grep_yaml_int, load_bindings, load_preset, parse_cli_value, parse_knob_reasons, parse_pins,
    preset_path, repo_root_from_environment, resolve_transport, serving_caps, validate_preset,
    ResolveArguments, SkillDir, BINDINGS_REL, CAP_INPUT_PLUS_OUTPUT, CAP_LE_MAX_NUM_SEQS, CAP_NONE,
    COLUMN_MAP_KEYS, DATASET_KINDS, DATASET_KNOBS, DATASET_SOURCES, DATASET_SYNTHETIC,
    DEFAULT_PRESET, DEFAULT_REASON, FULL_BENCH, GRADES, HUMAN_PIN_REASON, KNOB_KEYS, KNOB_SPECS,
    KNOWN_TOOLS, OPTION_KEYS, OWNERS, PREPROCESS_STRATEGIES, SCHEMA_VERSION, TOP_KEYS,
    VERDICT_LEVEL,
};
use crate::bench_preset_cli::Runtime;
use crate::campaign_record::{record_int, record_points, record_text, CampaignField};
use crate::cli::{on_large_stack, write_stderr, Streams};
use crate::guidellm::Failure;
use crate::repeat_api_cli::owner_signature;
use crate::repeat_api_cli::{
    ascii_record, print_failed, print_text, record_exception, record_operation_lines,
    record_result, record_strings, BoundRecords, RecordArguments, RequestRow, Signature,
};
use crate::repeat_owner::RepoRoot;
use crate::wire_text::{wire_text, WireText, WireTextExt as _};
use crate::FULL_REPEATS_MIN;
use agent_runtime_support::json::wire::{Record, Text};

const NATIVE_HELP: &str = "bench_preset_api Rust-only commands:\n  bench_preset_api evaluate-jsonl   JSON lines on stdin: {id, operation, arguments} (API differential transport)\n  bench_preset_api constants        the module constants as one JSON object\n  bench_preset_api native-help      this text\n";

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

/// The constants of the original module. The repeat floor is the one compiled in from the campaign schema.
pub fn constants() -> Record {
    let mut map = Record::Object(Vec::new());
    map.set("BINDINGS_REL", record_text(BINDINGS_REL));
    map.set("FULL_BENCH", record_text(FULL_BENCH));
    map.set("DEFAULT_PRESET", record_text(DEFAULT_PRESET));
    map.set("SCHEMA_VERSION", record_int(SCHEMA_VERSION));
    map.set("GRADES", record_strings(&GRADES));
    map.set("OWNERS", record_strings(&OWNERS));
    map.set("CAP_LE_MAX_NUM_SEQS", record_text(CAP_LE_MAX_NUM_SEQS));
    map.set("CAP_INPUT_PLUS_OUTPUT", record_text(CAP_INPUT_PLUS_OUTPUT));
    map.set("CAP_NONE", record_text(CAP_NONE));
    map.set("HUMAN_PIN_REASON", record_text(HUMAN_PIN_REASON));
    map.set("DEFAULT_REASON", record_text(DEFAULT_REASON));
    map.set("VERDICT_LEVEL", record_int(VERDICT_LEVEL));
    map.set("TOP_KEYS", record_strings(&TOP_KEYS));
    map.set("KNOB_KEYS", record_strings(&KNOB_KEYS));
    map.set("OPTION_KEYS", record_strings(&OPTION_KEYS));
    let mut specs = Record::Object(Vec::new());
    let mut flags = Record::Object(Vec::new());
    let mut shell_keys = Record::Object(Vec::new());
    for spec in &KNOB_SPECS {
        specs.set(
            spec.name,
            Record::Array(vec![
                record_text(spec.kind),
                record_text(spec.value_type.name()),
                record_strings(spec.caps),
                Record::Bool(spec.no_default),
            ]),
        );
        let flag = match spec.flag {
            Some(flag) => flag.to_string(),
            None => format!("--pin {}", spec.name),
        };
        flags.set(spec.name, record_text(&flag));
        if let Some(key) = spec.shell_key {
            shell_keys.set(spec.name, record_text(key));
        }
    }
    map.set("KNOB_SPECS", specs);
    map.set("DATASET_KNOBS", record_strings(&DATASET_KNOBS));
    map.set("DATASET_SYNTHETIC", record_text(DATASET_SYNTHETIC));
    map.set("DATASET_KINDS", record_strings(&DATASET_KINDS));
    map.set("DATASET_SOURCES", record_strings(&DATASET_SOURCES));
    map.set(
        "PREPROCESS_STRATEGIES",
        record_strings(&PREPROCESS_STRATEGIES),
    );
    map.set("COLUMN_MAP_KEYS", record_strings(&COLUMN_MAP_KEYS));
    map.set("KNOWN_TOOLS", record_strings(&KNOWN_TOOLS));
    map.set("FLAG_OF", flags);
    map.set("SHELL_KEY_OF", shell_keys);
    map.set("FULL_REPEATS_MIN", record_int(FULL_REPEATS_MIN));
    map
}

// ── Python call binding ─────────────────────────────────────────────────────────

const VALIDATE_PRESET: Signature = owner_signature!("validate_preset"; ["doc", "bindings"], []);
const LOAD_BINDINGS: Signature = owner_signature!("load_bindings"; ["skill_dir": optional], []);
const PRESET_PATH: Signature =
    owner_signature!("preset_path"; ["name", "skill_dir": optional, "bindings": optional], []);
const LOAD_PRESET: Signature =
    owner_signature!("load_preset"; ["name": optional, "skill_dir": optional], []);
const SERVING_CAPS: Signature = owner_signature!("serving_caps"; ["serving_yaml", "dry_run"], []);
const CHECK_DATASET_RUNTIME: Signature = owner_signature!("check_dataset_runtime"; ["values"], []);
const DATASET_CROSS_PROBLEMS: Signature =
    owner_signature!("dataset_cross_problems"; ["values"], []);
const DATASET_SHAPE_PROBLEM: Signature =
    owner_signature!("_dataset_shape_problem"; ["name", "value"], []);
const PARSE_CLI_VALUE: Signature = owner_signature!("_parse_cli_value"; ["name", "raw"], []);
const NORM: Signature = owner_signature!("_norm"; ["v"], []);
const PARSE_KNOB_REASONS: Signature = owner_signature!("_parse_knob_reasons"; ["items"], []);
const PARSE_PINS: Signature = owner_signature!("_parse_pins"; ["items"], []);
const CAMPAIGN_PINS: Signature =
    owner_signature!("_campaign_pins"; ["campaign_id", "repo_root"], []);
const GREP_YAML_INT: Signature = owner_signature!("_grep_yaml_int"; ["text", "key"], []);
const RESOLVE: Signature = owner_signature!("resolve"; ["preset_doc", "preset_name"], ["tool", "cli", "cli_pins": optional, "pinned_by": optional, "knob_reasons": optional, "approved_by": optional, "campaign_id": optional, "serving", "repo_root": optional, "repeats_source": optional, "dry_run": optional]);
const CONSTANTS: Signature = owner_signature!("constants"; [], []);

/// The skill directory of a call: the argument when given, else the process's configured one.
fn skill_dir_of(call: &BoundRecords<'_>) -> SkillDir {
    match call.optional("skill_dir") {
        Some(value) => SkillDir::from_value(&value),
        None => SkillDir::from_environment(),
    }
}

/// The repository root of a call: the argument when given, else the process's configured one.
fn repo_root_of(call: &BoundRecords<'_>) -> RepoRoot {
    match call.optional("repo_root") {
        Some(value) => RepoRoot::from_value(&value),
        None => repo_root_from_environment(),
    }
}

fn problems_value(problems: Vec<WireText>) -> Record {
    Record::Array(problems.into_iter().map(record_points).collect())
}

/// One operation of the module by name, with the arguments as a Python call gives them.
pub fn evaluate_operation(
    operation: &str,
    arguments: &[(Text<'static>, Record)],
    runtime: &Runtime,
) -> Result<Record, Failure> {
    evaluate_arguments(operation, RecordArguments::Records(arguments), runtime)
}

fn evaluate_arguments(
    operation: &str,
    arguments: RecordArguments<'_>,
    runtime: &Runtime,
) -> Result<Record, Failure> {
    match operation {
        "validate_preset" => {
            let call = VALIDATE_PRESET.bind_records(arguments)?;
            Ok(problems_value(validate_preset(
                &call.get("doc"),
                &call.get("bindings"),
            )?))
        }
        "load_bindings" => {
            let call = LOAD_BINDINGS.bind_records(arguments)?;
            load_bindings(&skill_dir_of(&call))
        }
        "preset_path" => {
            let call = PRESET_PATH.bind_records(arguments)?;
            Ok(record_points(preset_path(
                &call.get("name"),
                &skill_dir_of(&call),
                &call.get("bindings"),
            )?))
        }
        "load_preset" => {
            let call = LOAD_PRESET.bind_records(arguments)?;
            let loaded = load_preset(&call.get("name"), &skill_dir_of(&call))?;
            Ok(Record::Array(vec![
                record_points(loaded.path),
                loaded.document,
                loaded.bindings,
            ]))
        }
        "serving_caps" => {
            let call = SERVING_CAPS.bind_records(arguments)?;
            serving_caps(&call.get("serving_yaml"), &call.get("dry_run"))
        }
        "check_dataset_runtime" => {
            let call = CHECK_DATASET_RUNTIME.bind_records(arguments)?;
            check_dataset_runtime(&call.get("values"))
        }
        "dataset_cross_problems" => {
            let call = DATASET_CROSS_PROBLEMS.bind_records(arguments)?;
            Ok(problems_value(dataset_cross_problems(&call.get("values"))?))
        }
        "_dataset_shape_problem" => {
            let call = DATASET_SHAPE_PROBLEM.bind_records(arguments)?;
            let name = call.get("name");
            let name_text = match &name {
                Record::String(text) => text.as_str().unwrap_or_default().to_owned(),
                other => {
                    return Err(Failure::Builtin(
                        ErrorKind::KeyError,
                        wire_text(&other.repr()),
                    ))
                }
            };
            Ok(dataset_shape_problem(&name_text, &call.get("value"))?
                .map_or(Record::Null, record_points))
        }
        "_parse_cli_value" => {
            let call = PARSE_CLI_VALUE.bind_records(arguments)?;
            parse_cli_value(&call.get("name"), &call.get("raw"))
        }
        "_norm" => {
            let call = NORM.bind_records(arguments)?;
            crate::bench_preset::norm_value(&call.get("v"))
        }
        "_parse_knob_reasons" => {
            let call = PARSE_KNOB_REASONS.bind_records(arguments)?;
            parse_knob_reasons(&call.get("items"))
        }
        "_parse_pins" => {
            let call = PARSE_PINS.bind_records(arguments)?;
            parse_pins(&call.get("items"))
        }
        "_campaign_pins" => {
            let call = CAMPAIGN_PINS.bind_records(arguments)?;
            let found = campaign_pins(
                &call.get("campaign_id"),
                &repo_root_of(&call),
                &runtime.owner,
            )?;
            Ok(Record::Array(vec![
                found.campaign.unwrap_or(Record::Null),
                found.pins,
                record_points(found.note),
            ]))
        }
        "_grep_yaml_int" => {
            let call = GREP_YAML_INT.bind_records(arguments)?;
            let text = match call.get("text") {
                Record::String(text) => WireText::from_code_points(text.code_points().collect()),
                other => {
                    return Err(Failure::builtin(
                        ErrorKind::TypeError,
                        &format!(
                            "expected string or bytes-like object, got '{}'",
                            other.type_name()
                        ),
                    ))
                }
            };
            let key = CampaignField::Open(&call.get("key"))
                .display_text()
                .to_utf8()
                .unwrap_or_default();
            grep_yaml_int(&text, &key)
        }
        "resolve" => {
            let call = RESOLVE.bind_records(arguments)?;
            let (preset_doc, preset_name) = (call.get("preset_doc"), call.get("preset_name"));
            let (tool, cli, serving) = (call.get("tool"), call.get("cli"), call.get("serving"));
            let (cli_pins, pinned_by, knob_reasons) = (
                call.get("cli_pins"),
                call.get("pinned_by"),
                call.get("knob_reasons"),
            );
            let (approved_by, campaign_id, repeats_source) = (
                call.get("approved_by"),
                call.get("campaign_id"),
                call.get("repeats_source"),
            );
            let dry_run = call.get_or("dry_run", Record::Bool(false));
            let repo_root = repo_root_of(&call);
            resolve_transport(
                &ResolveArguments {
                    preset_doc: &preset_doc,
                    preset_name: &preset_name,
                    tool: &tool,
                    cli: &cli,
                    cli_pins: &cli_pins,
                    pinned_by: &pinned_by,
                    knob_reasons: &knob_reasons,
                    approved_by: &approved_by,
                    campaign_id: &campaign_id,
                    serving: &serving,
                    repo_root: &repo_root,
                    repeats_source: &repeats_source,
                    dry_run: &dry_run,
                },
                &runtime.owner,
                |resolution| {
                    Ok(Record::Array(vec![
                        Record::from(resolution.values),
                        Record::from(resolution.block),
                    ]))
                },
                |resolution| Ok(Record::Array(vec![resolution.values, resolution.block])),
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

fn evaluate_row(row: RequestRow<'_>, runtime: &Runtime) -> Record {
    let id = row.id_record();
    let wire = row.output();
    let outcome = (|| {
        let operation = row.operation()?;
        let args = row.arguments()?;
        evaluate_arguments(&operation, RecordArguments::Wire(&args), runtime)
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
            &wire_text(&format!("[bench_preset_api] ERROR stdin: {error}\n")),
        );
        return 2;
    }
    let text = match agent_runtime_support::encoding::decode_file_utf8(&bytes) {
        Ok(text) => text,
        Err(error) => {
            write_stderr(
                io,
                &wire_text(&format!("[bench_preset_api] ERROR stdin: {error}\n")),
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
