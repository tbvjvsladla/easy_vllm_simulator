//! The command line of `sim_classify.py` as a function from arguments to status and stream text (its `_main`): read a trial's
//! result from a JSON file, classify it and print the answer as JSON (indent 2, non-ASCII text kept) and a newline. Program
//! name in usage and help is the original `.py` name; an exception nothing handles ends the run with the complete final
//! `Class: message` block on standard error, status 1.

use crate::classifier::{classify, classify_wire};
use crate::cli::Run;
use crate::cliparse::{parse as parse_arguments, Kind, Opt, Outcome, Spec, Value};
use crate::error::ErrorKind;
use crate::model_cli::{uncaught, Streams};
use crate::model_dyn::json_int;
use crate::model_files::{read_model_json, ModelJson};
use crate::operation_record::{render, Layout};
use crate::pyexpr::Res;
use agent_runtime_support::json::wire::Record;
use agent_runtime_support::json::wire::Text;
use agent_runtime_support::serde_json::Value as Json;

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

/// The parser of the original `_main`.
pub fn spec() -> Spec {
    Spec {
        prog: "sim_classify.sh",
        description: "트라이얼 결과 결정론 분류기 (vllm-recipe-explorer Phase 2).",
        options: vec![
            opt(&["-h", "--help"], "help", Kind::Help, None, false),
            opt(&["--trial"], "trial", Kind::Text, Some("run_trial 출력 JSON 경로"), true),
            opt(&["--budget"], "budget", Kind::Float, Some("vram_budget_gib"), true),
            opt(
                &["--margin"],
                "margin",
                Kind::Float,
                Some("safety_margin = 예산 검증 게이트 승수(gate_margin · 배포 gmu 가 아니다)"),
                true,
            ),
            opt(
                &["--typical-request-tokens"],
                "typical_request_tokens",
                Kind::Int,
                Some("(선택) KV-fit 대표 요청 길이 — 주면 클램프 트라이얼의 batch 를 엔진 보고 KV-fit 으로 재검증"),
                false,
            ),
        ],
        group_required: false,
        positional: None,
    }
}

/// `sim_classify.py ...`: `_main(argv)`.
pub fn sim_classify_main(args: &[std::ffi::OsString], columns: Option<&str>) -> Run {
    let spec = spec();
    let values = match parse_arguments(&spec, args, columns) {
        Outcome::Values(values) => values,
        Outcome::Exit {
            status,
            stdout,
            stderr,
        } => {
            let writes = if stdout.is_empty() {
                Vec::new()
            } else {
                vec![Text::from(stdout.clone())]
            };
            return Run {
                status,
                stdout: stdout.into(),
                stderr,
                writes,
            };
        }
    };
    let streams = Streams::default();
    let Some(Value::Text(trial_path)) = values.get("trial") else {
        unreachable!("--trial is required")
    };
    let float_arg = |dest: &str| match values.get(dest) {
        Some(Value::Float(number)) => *number,
        _ => unreachable!("required float argument"),
    };
    let trial = match read_model_json(&crate::cliparse::argument_text(trial_path)) {
        Ok(trial) => trial,
        Err(failure) => return uncaught(streams, &failure),
    };
    let typical = match values.get("typical_request_tokens") {
        Some(Value::Int(number)) => Some(number),
        _ => None,
    };
    let text = match classify_file(trial, float_arg("budget"), float_arg("margin"), typical)
        .and_then(|value| render(&value, false, Layout::Pretty(2)))
    {
        Ok(text) => text,
        Err(failure) => return uncaught(streams, &failure),
    };
    let mut streams = streams;
    streams.print(&text);
    streams.finish(0)
}

fn classify_file(
    trial: ModelJson,
    budget: f64,
    margin: f64,
    typical: Option<&num_bigint::BigInt>,
) -> Res<Record> {
    if let (ModelJson::Native(trial), Ok(length)) =
        (&trial, typical.map_or(Ok(Json::Null), json_int))
    {
        match classify(trial, budget, margin, &length) {
            Ok(result) => return Ok(Record::from(Json::Object(result))),
            // KV-fit can be an exact integer outside native JSON, even when
            // its input was a string in an otherwise native trial document.
            Err(failure)
                if failure.kind() == ErrorKind::Overflow
                    && failure.message().eq("integer outside native JSON range") => {}
            Err(failure) => return Err(failure),
        }
    }
    let length = typical.map_or(Record::Null, |length| Record::Integer(length.to_string()));
    classify_wire(&trial.into_record(), budget, margin, &length)
}
