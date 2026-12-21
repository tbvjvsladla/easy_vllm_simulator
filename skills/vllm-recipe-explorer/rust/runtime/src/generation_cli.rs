//! The two command lines of the generation owner, `gen_recipe_set.py` and `feedback_log.py`, as functions from arguments to
//! status and stream text (the programs' `main`s). Program names in usage and help are the original `.py` names. An exception
//! nothing handles ends the run with the complete final `Class: message` block of Python's report on standard error.
//!
//! `gen_recipe_set --check-parity` is looked for in the raw arguments before any parsing (so it wins over a malformed
//! command line) and reads the companion Rust trial sources of the deployed skill (see [`crate::anchor`]). `feedback_log
//! --record` still needs every estimated field on the command line: the parser requires them, as the original's does.

use crate::anchor::{default_log_path, trial_source_paths};
use crate::cli::Run;
use crate::cliparse::{parse as parse_arguments, Kind, Opt, Outcome, Spec, Value};
use crate::error::ErrorKind;
use crate::feedback::{self, Clock, ESTIMATED_FIELDS};
use crate::model_cli::{uncaught, Streams};
use crate::model_dyn::{json_float, json_int, Message};
use crate::model_files::{read_model_json, read_text};
use crate::operation_record::{self, integer, Members, ObjectFields};
use crate::pyexpr::Res;
use crate::recipe_set::{self, is_os_failure, Environment, Image, ServingModel};
use agent_runtime_support::json::wire::Record;
use agent_runtime_support::serde_json::{Map, Value as JsonValue};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

fn opt(
    flags: &'static [&'static str],
    dest: &'static str,
    kind: Kind,
    help: Option<&'static str>,
    required: bool,
) -> Opt {
    Opt {
        flags,
        dest,
        kind,
        help,
        required,
        group: None,
    }
}

fn exited(outcome: Outcome) -> Result<BTreeMap<&'static str, Value>, Run> {
    match outcome {
        Outcome::Values(values) => Ok(values),
        Outcome::Exit {
            status,
            stdout,
            stderr,
        } => {
            let writes = if stdout.is_empty() {
                Vec::new()
            } else {
                vec![stdout.as_bytes().to_vec()]
            };
            Err(Run {
                status,
                stdout,
                stderr,
                writes,
            })
        }
    }
}

fn text_value(values: &BTreeMap<&'static str, Value>, dest: &str) -> Option<String> {
    match values.get(dest) {
        Some(Value::Utf8(text)) => Some(text.clone()),
        _ => None,
    }
}

fn path_value(values: &BTreeMap<&'static str, Value>, dest: &str) -> Option<PathBuf> {
    match values.get(dest) {
        Some(Value::Text(path)) => Some(PathBuf::from(path)),
        _ => None,
    }
}

fn flag(values: &BTreeMap<&'static str, Value>, dest: &str) -> bool {
    matches!(values.get(dest), Some(Value::Flag))
}

// ── gen_recipe_set ──────────────────────────────────────────────────────────────────────────────

pub fn generator_spec() -> Spec {
    Spec {
        prog: "gen_recipe_set.sh",
        description: "DGX Spark 서빙용 3종 세트(.yaml+.sh+.env) 생성",
        options: vec![
            opt(&["-h", "--help"], "help", Kind::Help, None, false),
            opt(
                &["--parsed"],
                "parsed",
                Kind::Text,
                Some("parse_model_config 결과 JSON 경로"),
                true,
            ),
            opt(
                &["--recipe"],
                "recipe",
                Kind::Text,
                Some("선택된 레시피 후보 JSON 경로"),
                true,
            ),
            opt(
                &["--name"],
                "name",
                Kind::Utf8,
                Some("3종 세트 base 이름"),
                true,
            ),
            opt(
                &["--repo"],
                "repo",
                Kind::Text,
                Some("레포 루트(configs/, envs/)"),
                true,
            ),
            opt(&["--port"], "port", Kind::Int, Some("SERVING_PORT"), true),
            opt(
                &["--served-model-name"],
                "served_model_name",
                Kind::Utf8,
                Some("--served-model-name 값"),
                true,
            ),
            opt(
                &["--image"],
                "image",
                Kind::Utf8,
                Some("컨테이너 이미지 태그 → env 의 IMAGE_TAG"),
                false,
            ),
            opt(
                &["--topology"],
                "topology",
                Kind::Choice(&["single", "multi"]),
                Some("env 형태를 가른다. multi = master/slave 컨테이너 쌍 + 분산 키"),
                false,
            ),
            opt(
                &["--vllm-version"],
                "vllm_version",
                Kind::Utf8,
                Some("multi env 의 VLLM_VERSION(이미지 정체성)"),
                false,
            ),
            opt(
                &["--build-dockerfile"],
                "build_dockerfile",
                Kind::Utf8,
                Some("multi env 의 BUILD_DOCKERFILE"),
                false,
            ),
            opt(
                &["--force"],
                "force",
                Kind::Flag,
                Some("기존 파일 덮어쓰기 허용"),
                false,
            ),
        ],
        group_required: false,
        positional: None,
    }
}

/// `--check-parity`: the parity tripwire over the companion trial sources of the deployed skill (the Rust trial owner's
/// `run_trial.rs` and `run_trial_session.rs`, read in that order and joined; an unreadable one ends the check with status 2).
fn check_parity(skill_root: &std::path::Path) -> Run {
    let mut streams = Streams::default();
    let mut source = String::new();
    for path in trial_source_paths(skill_root) {
        match read_text(&path) {
            Ok(text) => {
                source.push_str(&text);
                source.push('\n');
            }
            Err(failure) if is_os_failure(&failure) => {
                streams.eprint(
                    &Message::new()
                        .lit("parity: run_trial 소스를 읽지 못했다 — ")
                        .text(&failure.message())
                        .done(),
                );
                return streams.finish(2);
            }
            Err(failure) => return uncaught(streams, &failure),
        }
    }
    let gaps = match recipe_set::rust_trial_serve_knob_gaps(&source) {
        Ok(gaps) => gaps,
        Err(failure) => return uncaught(streams, &failure),
    };
    if !gaps.is_empty() {
        let mut names = String::new();
        for (index, gap) in gaps.iter().enumerate() {
            if index > 0 {
                names.push_str(", ");
            }
            names.push_str(gap);
        }
        streams.eprint(
            &Message::new()
                .lit("parity FAIL — run_trial 이 candidate 에서 읽지만 3종 세트에 도달하지 않는 필드: ")
                .text(&names)
                .done(),
        );
        streams.eprint(&String::from("  → SERVE_KNOB_KEYS/_build_yaml 에 추가하거나, serve 노브가 아니면 candidate 를 읽지 말고 opts 로 받아라(평면 분리). 면제 등록은 마지막 수단이다."));
        return streams.finish(1);
    }
    streams.print(&String::from("parity ok — 3종 세트 도달 갭 0"));
    streams.finish(0)
}

/// `gen_recipe_set.py ...`: `main(argv)`.
pub fn generator_main(
    args: &[std::ffi::OsString],
    columns: Option<&str>,
    skill_root: &std::path::Path,
) -> Run {
    if args.iter().any(|arg| arg == "--check-parity") {
        return check_parity(skill_root);
    }
    let spec = generator_spec();
    let values = match exited(parse_arguments(&spec, args, columns)) {
        Ok(values) => values,
        Err(run) => return run,
    };
    let mut streams = Streams::default();
    let text = |dest: &str| text_value(&values, dest).expect("a required option is present");
    let parsed = match read_model_json(&path_value(&values, "parsed").expect("required path")) {
        Ok(parsed) => parsed,
        Err(failure) => return uncaught(streams, &failure),
    };
    let recipe = match read_model_json(&path_value(&values, "recipe").expect("required path")) {
        Ok(recipe) => recipe,
        Err(failure) => return uncaught(streams, &failure),
    };
    let name = text("name");
    let repo = path_value(&values, "repo").expect("required path");
    let Some(Value::Int(port)) = values.get("port") else {
        unreachable!("--port is a required integer");
    };
    let port = port.to_string();
    let served = text("served_model_name");
    let multi = text_value(&values, "topology").is_some_and(|text| text == "multi");
    let vllm_version = text_value(&values, "vllm_version").filter(|text| !text.is_empty());
    let build_dockerfile = text_value(&values, "build_dockerfile").filter(|text| !text.is_empty());
    let image = text_value(&values, "image")
        .as_deref()
        .and_then(Image::from_text);
    let env = Environment {
        name: &name,
        host_port: &port,
        served_model_name: &served,
        multi,
        vllm_version: vllm_version.as_ref(),
        build_dockerfile: build_dockerfile.as_ref(),
        image: image.as_ref(),
        // The original command line has no `--vllm-ref` (its help and argument errors are kept); a stock image tag still fills
        // the multi build coordinates (plan_26111708 B L10).
        vllm_ref: None,
        // This command line has no explorer config, so no tiktoken host directory: a harmony triplet generated here carries none
        // (recipe.sh generate / simulate are the paths that check and write it).
        tiktoken_host_path: None,
    };
    let mut warnings = String::new();
    let outcome = recipe_set::generate_triplet(
        ServingModel::Report(parsed.value()),
        recipe_set::Recipe::new(recipe.value()),
        &env,
        &repo,
        flag(&values, "force"),
        &mut warnings,
    );
    streams.stderr.push_str(&warnings);
    match outcome {
        Ok(paths) => {
            for path in &paths {
                streams.print_path("생성됨: ", path);
            }
            streams.finish(0)
        }
        Err(failure) if failure.kind() == ErrorKind::FileExists => {
            streams.eprint(
                &Message::new()
                    .lit("[gen_recipe_set] 중단: ")
                    .text(&failure.message())
                    .done(),
            );
            streams.finish(2)
        }
        Err(failure) => uncaught(streams, &failure),
    }
}

// ── feedback_log ────────────────────────────────────────────────────────────────────────────────

pub fn feedback_spec() -> Spec {
    Spec {
        prog: "feedback_log.sh",
        description: "vllm-recipe-explorer 되먹임 로그(JSONL) append.",
        options: vec![
            opt(&["-h", "--help"], "help", Kind::Help, None, false),
            opt(
                &["--path"],
                "path",
                Kind::Text,
                Some("JSONL 로그 경로(기본=feedback/recipe_feedback.jsonl)"),
                false,
            ),
            opt(&["--model-id"], "model_id", Kind::Utf8, None, true),
            opt(&["--quantization"], "quantization", Kind::Utf8, None, true),
            opt(&["--max-model-len"], "max_model_len", Kind::Int, None, true),
            opt(
                &["--gpu-memory-utilization"],
                "gpu_memory_utilization",
                Kind::Float,
                None,
                true,
            ),
            opt(
                &["--vram-budget-gb"],
                "vram_budget_gb",
                Kind::Float,
                None,
                true,
            ),
            opt(
                &["--estimated-vram-gb"],
                "estimated_vram_gb",
                Kind::Float,
                None,
                true,
            ),
            opt(
                &["--tensor-parallel-size"],
                "tensor_parallel_size",
                Kind::Int,
                None,
                true,
            ),
            opt(
                &["--safety-margin-threshold"],
                "safety_margin_threshold",
                Kind::Float,
                None,
                true,
            ),
            opt(
                &["--selection-timestamp"],
                "selection_timestamp",
                Kind::Utf8,
                Some("미지정 시 now()"),
                false,
            ),
            opt(
                &["--record"],
                "record",
                Kind::Utf8,
                Some("완성 record JSON 문자열(주면 개별 인자 대신 이 record 를 append)"),
                false,
            ),
        ],
        group_required: false,
        positional: None,
    }
}

/// `feedback_log.py ...`: `main(argv)`. `clock` is the clock of the records the command line builds; `skill_root` gives the
/// default of `--path`.
pub fn feedback_main(
    args: &[std::ffi::OsString],
    columns: Option<&str>,
    skill_root: &std::path::Path,
    clock: &Clock,
) -> Run {
    let spec = feedback_spec();
    let values = match exited(parse_arguments(&spec, args, columns)) {
        Ok(values) => values,
        Err(run) => return run,
    };
    let mut streams = Streams::default();
    let path = path_value(&values, "path").unwrap_or_else(|| default_log_path(skill_root));
    let appended = match text_value(&values, "record") {
        Some(given) => operation_record::parse_str(&given)
            .and_then(|record| feedback::append_input(record, &path, clock)),
        None => append_feedback_arguments(&values, &path, clock),
    };
    if let Err(failure) = appended {
        return uncaught(streams, &failure);
    }
    streams.eprint(
        &Message::new()
            .lit("appended 1 record -> ")
            .path(&path)
            .done(),
    );
    streams.finish(0)
}

fn append_feedback_arguments(
    values: &BTreeMap<&'static str, Value>,
    path: &Path,
    clock: &Clock,
) -> Res<()> {
    let timestamp = Value::Utf8(clock.now_iso());
    let fields = ESTIMATED_FIELDS.into_iter().map(|key| {
        let value = match key {
            "timestamp" => &timestamp,
            "selection_timestamp" => values.get(key).unwrap_or(&timestamp),
            _ => &values[key],
        };
        (key, value)
    });
    let native = fields.clone().map(|(key, value)| {
        let value = match value {
            Value::Utf8(text) => Some(JsonValue::String(text.clone())),
            Value::Int(number) => json_int(number).ok(),
            Value::Float(number) => json_float(*number).ok(),
            _ => unreachable!("estimated fields take scalar values"),
        }?;
        Some((key.to_owned(), value))
    });
    if let Some(record) = native.collect::<Option<Map<_, _>>>() {
        return feedback::append_record(record, path, clock);
    }

    let mut record = Members::new();
    for (key, value) in fields {
        let value = match value {
            Value::Utf8(text) => operation_record::string(text),
            Value::Int(number) => integer(number),
            Value::Float(number) => Record::Float(*number),
            _ => unreachable!("estimated fields take scalar values"),
        };
        record.set(key, value);
    }
    feedback::append_exact(record, path, clock)
}
