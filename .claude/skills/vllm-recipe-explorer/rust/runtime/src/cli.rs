//! The three command lines (`quant_table.py`, `estimate_vram.py`, `rank_recipes.py`) as functions from arguments to
//! status and stream text. Program names in usage and help are the original `.py` names. An exception nothing handles
//! ends the run with `ClassName: message` on standard error and status 1 (no traceback frames are invented).

use crate::cliparse::{parse, Kind, Opt, Outcome, Spec, Value};
use crate::error::{Error, ErrorKind};
use crate::estimate_vram::{
    estimate_candidate, self_test, Candidate, EstimateBudget, EstimateLimits, EstimateModel,
};
use crate::model_files::{read_model_json, ModelValue};
use crate::operation_record::{display, integer, render, string, Layout, Members, ObjectFields};
use crate::pyexpr::Res;
use crate::quant_table::{dtype_bpw_parts, vllm_quant_bpw};
use crate::gmu_policy::MemoryModel;
use crate::rank_recipes::{auto_candidates_for, rank_candidates, render_ranking};
use agent_runtime_support::json::wire::Record;
use num_bigint::BigInt;
use std::collections::BTreeMap;

/// What a command line produced.
pub struct Run {
    pub status: i32,
    pub stdout: String,
    pub stderr: String,
    /// The encoded `write` calls that produced `stdout`, in order; empty means one `print` of `stdout`. Python's help output and
    /// the self-test report are single writes, and `quant_table` without `--json` is one `print` per line; the buffering
    /// of a terminal depends on these boundaries.
    pub writes: Vec<Vec<u8>>,
}

impl Run {
    fn done(stdout: String) -> Run {
        Run {
            status: 0,
            stdout,
            stderr: String::new(),
            writes: Vec::new(),
        }
    }

    /// A run whose output is the given `print` lines (each the text and then its own newline).
    fn done_lines(lines: Vec<String>) -> Run {
        let mut stdout = String::new();
        let mut writes = Vec::new();
        for line in lines {
            stdout.push_str(&line);
            stdout.push('\n');
            writes.push(line.into_bytes());
            writes.push(b"\n".to_vec());
        }
        Run {
            status: 0,
            stdout,
            stderr: String::new(),
            writes,
        }
    }

    /// An exit whose standard output is one `write` of the given text (the help message, the self-test report).
    fn single_write(status: i32, stdout: String, stderr: String) -> Run {
        let writes = if stdout.is_empty() {
            Vec::new()
        } else {
            vec![stdout.as_bytes().to_vec()]
        };
        Run {
            status,
            stdout,
            stderr,
            writes,
        }
    }

    fn from_failure(failure: &Error) -> Run {
        let class = match failure.kind() {
            ErrorKind::JsonDecode => "json.decoder.JSONDecodeError",
            kind => kind.class(),
        };
        let mut line = class.to_string();
        if !failure.message().is_empty() {
            line.push_str(": ");
            line.push_str(&failure.message());
        }
        line.push('\n');
        Run {
            status: 1,
            stdout: String::new(),
            stderr: line,
            writes: Vec::new(),
        }
    }
}

fn opt(
    flags: &'static [&'static str],
    dest: &'static str,
    kind: Kind,
    help: Option<&'static str>,
) -> Opt {
    Opt {
        flags,
        dest,
        kind,
        help,
        required: false,
        group: None,
    }
}

fn help_option() -> Opt {
    opt(&["-h", "--help"], "help", Kind::Help, None)
}

fn exit_of(outcome: Outcome) -> Result<BTreeMap<&'static str, Value>, Run> {
    match outcome {
        Outcome::Values(values) => Ok(values),
        Outcome::Exit {
            status,
            stdout,
            stderr,
        } => Err(Run::single_write(status, stdout, stderr)),
    }
}

fn dumps(value: &Record) -> Res<String> {
    render(value, false, Layout::Pretty(2)).map_err(|error| {
        let message = error.message();
        let prefix = format!("{}: ", error.class());
        Error::new(
            error.kind(),
            message.strip_prefix(&prefix).unwrap_or(&message),
        )
    })
}

pub(crate) fn println_text(mut text: String) -> String {
    text.push('\n');
    text
}

fn as_value(value: &Value) -> Record {
    match value {
        Value::Utf8(text) => crate::operation_record::string(text),
        Value::Utf8s(items) => Record::Array(
            items
                .iter()
                .map(|item| crate::operation_record::string(item))
                .collect(),
        ),
        Value::Text(text) => crate::operation_record::os_value(text),
        Value::Texts(list) => {
            Record::Array(list.iter().map(crate::operation_record::os_value).collect())
        }
        Value::Int(number) => integer(number),
        Value::Float(number) => Record::Float(*number),
        Value::Flag => Record::Bool(true),
    }
}

fn arg(values: &BTreeMap<&'static str, Value>, dest: &str) -> Record {
    values.get(dest).map_or(Record::Null, as_value)
}

fn arg_or(values: &BTreeMap<&'static str, Value>, dest: &str, default: Record) -> Record {
    values.get(dest).map_or(default, as_value)
}

fn estimate_limits(values: &BTreeMap<&'static str, Value>) -> EstimateLimits {
    EstimateLimits {
        tp: match values.get("tp") {
            Some(Value::Int(tp)) => tp.clone(),
            _ => BigInt::from(1),
        },
        budget_gib: match values.get("budget") {
            Some(Value::Float(budget)) => *budget,
            _ => unreachable!("required by the parser"),
        },
        margin: match values.get("margin") {
            Some(Value::Float(margin)) => *margin,
            _ => 0.90,
        },
        kv_dtype_bytes: match values.get("kv_bytes") {
            Some(Value::Int(bytes)) => bytes.clone(),
            _ => BigInt::from(2),
        },
    }
}

// ── quant_table ──────────────────────────────────────────────────────────────

fn quant_table_spec() -> Spec {
    Spec {
        prog: "quant_table.sh",
        description: "quant 바이트 테이블 해소(벤더링) — quant/dtype → bpw.",
        options: vec![
            help_option(),
            opt(
                &["--quant"],
                "quant",
                Kind::Utf8,
                Some("vLLM quantization 플래그(none/fp8/awq/...). 미지정 시 serve_bpw 반환."),
            ),
            opt(
                &["--serve-bpw"],
                "serve_bpw",
                Kind::Float,
                Some("native dtype bytes-per-weight (none/null quant 주입용, 기본 2.0)."),
            ),
            opt(
                &["--dtype"],
                "dtype",
                Kind::Utf8,
                Some("dtype 문자열(bfloat16/float16/float32/...) → bpw 해소."),
            ),
            opt(&["--json"], "json", Kind::Flag, Some("JSON 출력.")),
        ],
        group_required: false,
        positional: None,
    }
}

fn quant_table_main(args: &[std::ffi::OsString], columns: Option<&str>) -> Res<Run> {
    let values = match exit_of(parse(&quant_table_spec(), args, columns)) {
        Ok(values) => values,
        Err(run) => return Ok(run),
    };
    let (quant, dtype) = (arg(&values, "quant"), arg(&values, "dtype"));
    let serve_bpw = arg_or(&values, "serve_bpw", Record::Float(2.0));
    let mut out = Members::new();
    if !matches!(dtype, Record::Null) {
        let (bpw, warning) = dtype_bpw_parts(&dtype)?;
        out.set("dtype", dtype.clone());
        out.set("dtype_bpw", Record::Float(bpw));
        out.set(
            "dtype_warning",
            warning.map_or(Record::Null, |warning| string(&warning)),
        );
    }
    if !matches!(quant, Record::Null) || matches!(dtype, Record::Null) {
        out.set("quant", quant.clone());
        out.set("serve_bpw", serve_bpw.clone());
        out.set("vllm_quant_bpw", vllm_quant_bpw(&quant, &serve_bpw)?);
    }
    let out = Record::Object(out);
    if matches!(values.get("json"), Some(Value::Flag)) {
        return Ok(Run::done(println_text(dumps(&out)?)));
    }
    let mut lines = Vec::new();
    if let Record::Object(map) = &out {
        for (key, value) in map.iter() {
            let mut line = String::new();
            line.push_str(&(key).clone().into_owned().to_string());
            line.push_str(": ");
            line.push_str(&display(value));
            lines.push(line);
        }
    }
    Ok(Run::done_lines(lines))
}

/// `python quant_table.py ...`.
pub fn quant_table(args: &[std::ffi::OsString], columns: Option<&str>) -> Run {
    quant_table_main(args, columns).unwrap_or_else(|failure| Run::from_failure(&failure))
}

// ── estimate_vram ────────────────────────────────────────────────────────────

fn estimate_spec() -> Spec {
    Spec {
        prog: "estimate_vram.sh",
        description: "결정론 VRAM 추정기 (vllm-recipe-explorer).",
        options: vec![
            help_option(),
            opt(
                &["--parsed"],
                "parsed",
                Kind::Text,
                Some("parse_model_config 출력 JSON 경로"),
            ),
            opt(
                &["--self-test"],
                "self_test",
                Kind::Flag,
                Some("하이브리드 KV 층수 인지 회귀(모델/하드웨어 불요)"),
            ),
            opt(
                &["--quant"],
                "quant",
                Kind::Utf8,
                Some("후보 quantization 플래그(none/fp8/awq/...)"),
            ),
            opt(&["--max-model-len"], "max_model_len", Kind::Int, None),
            opt(
                &["--gmu"],
                "gmu",
                Kind::Float,
                Some("gpu_memory_utilization (0~1)"),
            ),
            opt(&["--tp"], "tp", Kind::Int, Some("tensor_parallel_size")),
            opt(
                &["--budget"],
                "budget",
                Kind::Float,
                Some("vram_budget_gib"),
            ),
            opt(
                &["--margin"],
                "margin",
                Kind::Float,
                Some("safety_margin (하드게이트 임계)"),
            ),
            opt(
                &["--kv-bytes"],
                "kv_bytes",
                Kind::Int,
                Some("KV dtype 바이트(기본 2=fp16)"),
            ),
            opt(&["--id"], "id", Kind::Utf8, Some("후보 id (선택)")),
        ],
        group_required: false,
        positional: None,
    }
}

fn estimate_main(args: &[std::ffi::OsString], columns: Option<&str>) -> Res<Run> {
    let spec = estimate_spec();
    let values = match exit_of(parse(&spec, args, columns)) {
        Ok(values) => values,
        Err(run) => return Ok(run),
    };
    if matches!(values.get("self_test"), Some(Value::Flag)) {
        let outcome = self_test();
        return Ok(Run::single_write(
            outcome.status,
            outcome.stdout.to_string(),
            outcome.stderr.to_string(),
        ));
    }
    let missing: Vec<&str> = [
        ("--parsed", "parsed"),
        ("--max-model-len", "max_model_len"),
        ("--gmu", "gmu"),
        ("--tp", "tp"),
        ("--budget", "budget"),
        ("--margin", "margin"),
    ]
    .iter()
    .filter(|(_, dest)| !values.contains_key(dest))
    .map(|(flag, _)| *flag)
    .collect();
    if !missing.is_empty() {
        let width = crate::cliparse::terminal_width(columns);
        let usage = crate::cliparse::format_usage(&spec, width);
        return Ok(Run {
            status: 2,
            writes: Vec::new(),
            stdout: String::new(),
            stderr: format!(
                "{usage}{}: error: {} 는 필수다(--self-test 는 예외)\n",
                spec.prog,
                missing.join(", ")
            ),
        });
    }
    let parsed = read_model_json(&crate::model_files::record_path(
        &match values.get("parsed") {
            Some(Value::Text(path)) => crate::operation_record::os_value(path),
            _ => unreachable!("required above"),
        },
        false,
    )?)?;
    let (Some(Value::Int(max_model_len)), Some(Value::Float(gmu))) =
        (values.get("max_model_len"), values.get("gmu"))
    else {
        unreachable!("required above");
    };
    let candidate = Candidate {
        id: arg(&values, "id"),
        quantization: arg(&values, "quant"),
        max_model_len: max_model_len.clone(),
        gmu: Some(*gmu),
        gmu_source: None,
        max_model_len_source: None,
    };
    let result = estimate_candidate(
        EstimateModel::Report(parsed.value()),
        candidate,
        EstimateBudget::Configured(&estimate_limits(&values)),
    )?;
    Ok(Run::done(println_text(dumps(&Record::Object(
        result.to_record(),
    ))?)))
}

/// `python estimate_vram.py ...`.
pub fn estimate_vram(args: &[std::ffi::OsString], columns: Option<&str>) -> Run {
    estimate_main(args, columns).unwrap_or_else(|failure| Run::from_failure(&failure))
}

// ── rank_recipes ─────────────────────────────────────────────────────────────

fn rank_spec() -> Spec {
    let mut parsed = opt(
        &["--parsed"],
        "parsed",
        Kind::Text,
        Some("parse_model_config.sh 의 JSON 출력 파일 경로"),
    );
    parsed.required = true;
    let mut candidates = opt(
        &["--candidates"],
        "candidates",
        Kind::Text,
        Some("후보 리스트 JSON 파일 (LLM 생성 candidates.json)"),
    );
    candidates.group = Some(0);
    let mut auto = opt(
        &["--auto"],
        "auto",
        Kind::Flag,
        Some("결정론 기본 그리드(auto_candidates) 사용"),
    );
    auto.group = Some(0);
    let mut budget = opt(
        &["--budget"],
        "budget",
        Kind::Float,
        Some("VRAM 예산 (GiB)"),
    );
    budget.required = true;
    Spec {
        prog: "rank_recipes.sh",
        description: "Rank vLLM serving recipes against a VRAM budget hard-gate.",
        options: vec![
            help_option(),
            parsed,
            candidates,
            auto,
            opt(&["--tp"], "tp", Kind::Int, Some("tensor_parallel_size")),
            budget,
            opt(
                &["--gpu-memory-model"],
                "gpu_memory_model",
                Kind::Text,
                Some("manifest gpu_memory_model (unified|discrete) — --auto 의 gmu 규칙 입력(plan_26120817 D6)"),
            ),
            opt(
                &["--margin"],
                "margin",
                Kind::Float,
                Some("안전마진 하드게이트 임계 (기본 0.90)"),
            ),
            opt(
                &["--kv-bytes"],
                "kv_bytes",
                Kind::Int,
                Some("KV cache dtype 바이트 (기본 2=fp16)"),
            ),
            opt(
                &["--json"],
                "json",
                Kind::Flag,
                Some("리포트 표 대신 랭킹 결과 JSON 출력"),
            ),
        ],
        group_required: true,
        positional: None,
    }
}

fn rank_main(args: &[std::ffi::OsString], columns: Option<&str>) -> Res<Run> {
    let values = match exit_of(parse(&rank_spec(), args, columns)) {
        Ok(values) => values,
        Err(run) => return Ok(run),
    };
    let path = |dest: &str| match values.get(dest) {
        Some(Value::Text(path)) => crate::operation_record::os_value(path),
        _ => unreachable!("required by the parser"),
    };
    let parsed = read_model_json(&crate::model_files::record_path(&path("parsed"), false)?)?;
    let model = EstimateModel::Report(parsed.value());
    let limits = estimate_limits(&values);
    let budget = EstimateBudget::Configured(&limits);
    let result = if matches!(values.get("auto"), Some(Value::Flag)) {
        let memory = match values.get("gpu_memory_model") {
            Some(Value::Text(text)) => text.to_str().and_then(MemoryModel::parse),
            _ => None,
        };
        let Some(memory) = memory else {
            return Ok(exit_of(crate::cliparse::exit_with(
                &rank_spec(),
                crate::cliparse::terminal_width(columns),
                "--auto requires --gpu-memory-model unified|discrete (the manifest gpu_memory_model · plan_26120817 D6)",
            ))
            .err()
            .expect("an exit outcome"));
        };
        rank_candidates(
            model,
            auto_candidates_for(model, memory)?.into_iter().map(Ok),
            budget,
        )?
    } else {
        let document = read_model_json(&crate::model_files::record_path(
            &path("candidates"),
            false,
        )?)?;
        let supplied = rank_input_rows(document.value())?;
        let inputs = supplied
            .into_iter()
            .enumerate()
            .map(|(index, value)| Candidate::from_rank_input(value, Some(index)));
        rank_candidates(model, inputs, budget)?
    };
    if matches!(values.get("json"), Some(Value::Flag)) {
        return Ok(Run::done(println_text(dumps(&Record::Object(
            result.to_record(),
        ))?)));
    }
    Ok(Run::done(println_text(render_ranking(
        &result, model, &limits,
    )?)))
}

fn rank_input_rows(loaded: ModelValue<'_>) -> Res<Vec<ModelValue<'_>>> {
    let setdefault_error = |kind| {
        Error::new(
            ErrorKind::Attribute,
            format!("'{kind}' object has no attribute 'setdefault'"),
        )
    };
    if let Some(candidates) = loaded.array() {
        let candidates: Vec<_> = candidates.collect();
        if let Some(item) = candidates.iter().find(|item| item.object().is_none()) {
            return Err(setdefault_error(item.type_name()));
        }
        return Ok(candidates);
    }
    if loaded.object().is_some() || loaded.text().is_some() {
        return if loaded.is_truthy() {
            Err(setdefault_error("str"))
        } else {
            Ok(Vec::new())
        };
    }
    Err(Error::new(
        ErrorKind::Type,
        format!("'{}' object is not iterable", loaded.type_name()),
    ))
}

/// `python rank_recipes.py ...`.
pub fn rank_recipes(args: &[std::ffi::OsString], columns: Option<&str>) -> Run {
    rank_main(args, columns).unwrap_or_else(|failure| Run::from_failure(&failure))
}

/// One `print` of text that already ends with its newline: the text, then the newline, as two writes.
fn print_writes(stdout: &str) -> Vec<Vec<u8>> {
    if let Some(line) = stdout.strip_suffix('\n') {
        vec![line.as_bytes().to_vec(), b"\n".to_vec()]
    } else {
        vec![stdout.as_bytes().to_vec()]
    }
}

/// Writes a finished [`Run`] to the inherited streams the way the interpreter ends a program and returns the exit status.
///
/// Standard output goes through [`TextStdout`](crate::stdio::TextStdout), so a failing descriptor reports at the same point
/// CPython does: inside the `print` for a result of 8192 bytes or more (the uncaught `OSError` line, status 1), or at exit for
/// a shorter one (the "Exception ignored" report and status 120). Standard error is written last-resort: its failures are
/// ignored, as the interpreter ignores them.
pub fn emit(run: &Run) -> i32 {
    use crate::stdio::{inherited_stdout, os_failure, TextStdout};
    use std::io::{IsTerminal, Write};
    let mut status = run.status;
    let mut stderr_text = run.stderr.clone();
    if !run.stdout.is_empty() {
        let (file, capacity) = match inherited_stdout() {
            Ok(pair) => pair,
            Err(error) => {
                stderr_text.push_str(&os_failure(&error).line());
                stderr_text.push('\n');
                let _ = std::io::stderr().write_all(stderr_text.as_bytes());
                return 1;
            }
        };
        // A terminal makes the text layer line-buffered, as `sys.stdout` is when `isatty()` is true.
        let mut out =
            TextStdout::new(file, capacity).line_buffered(std::io::stdout().is_terminal());
        let writes = if run.writes.is_empty() {
            print_writes(&run.stdout)
        } else {
            run.writes.clone()
        };
        let mut printing = Ok(());
        for text in &writes {
            if let Err(error) = out.write(text) {
                printing = Err(os_failure(&error));
                break;
            }
        }
        if let Err(failure) = printing {
            status = 1;
            stderr_text.push_str(&failure.line());
            stderr_text.push('\n');
        }
        if let Err(error) = out.finish() {
            stderr_text.push_str(
                "Exception ignored in: <_io.TextIOWrapper name='<stdout>' mode='w' encoding='utf-8'>\n",
            );
            stderr_text.push_str(&os_failure(&error).line());
            stderr_text.push('\n');
            status = 120;
        }
    }
    let _ = std::io::stderr().write_all(stderr_text.as_bytes());
    status
}
