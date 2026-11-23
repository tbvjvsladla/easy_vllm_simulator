//! `scan_node --assemble-sub-manifest` and `--confirm-sub-manifest`: the sub node's own side of the install flow (campaign
//! evs-rust-261122, cell b0a-sub-manifest-fix; Flag approval ref `evs-rust-261122:h1`). Both run ON the sub, by the sub's agent.
//!
//! * `--assemble-sub-manifest <main-values.yaml> [--topology single|multi] [--out <path>]`: the sub measures itself, joins the main facts of
//!   the values file, and writes its manifest (`self_role: sub`, `terraforming.issued_by: sub`, no `confirmed_by`). That Flag is not
//!   readiness (info-only) until the main's confirmation is applied. The manifest is written only when the contract fails for that one
//!   reason; any other failure (no GPU observed, a missing field) writes nothing. stdout = the assembly summary the agent reports.
//! * `--confirm-sub-manifest <record.json> [--topology T] [--manifest <path>]`: writes the main's confirmation record into the sub's own
//!   manifest, only if the record's compared values equal the manifest's own; the result must pass the Flag contract, or nothing is written.
//!
//! Both are decided before the argparse interface of the original (like `--narrow-env-mode`), so the original usage and help stay as they were.

use crate::pystr::PyStr as BStr;
use crate::scan_node_cli::World;
use agent_runtime_support::pyjson;
use agent_runtime_support::pystr::PyStr;
use agent_runtime_support::pyvalue::{PyDict, PyValue};
use agent_runtime_support::yaml::to_block_text;
use role_contract::load::load_yaml_objects;
use role_contract::manifest_gate::{evaluate_contract_value, EXIT_NO_FLAG};
use role_contract::scan_node_probe as probe;
use role_contract::sub_assembly::{apply_confirmation, assemble_sub_manifest, assembly_summary};

pub const ASSEMBLE_FLAG: &str = "--assemble-sub-manifest";
pub const CONFIRM_FLAG: &str = "--confirm-sub-manifest";
const EXIT_OK: i32 = 0;
const EXIT_USAGE: i32 = 2;
const EXIT_REFUSED: i32 = 3;
const EXIT_NOT_VALID: i32 = 5;

/// True when the first argument selects one of the two sub-side modes.
pub fn selects(arguments: &[BStr]) -> bool {
    arguments
        .first()
        .and_then(|first| first.to_utf8())
        .is_some_and(|word| word == ASSEMBLE_FLAG || word == CONFIRM_FLAG)
}

struct Options {
    mode: String,
    input: String,
    topology: Option<String>,
    target: Option<String>,
}

fn parse(arguments: &[BStr]) -> Result<Options, String> {
    let words: Vec<String> = arguments
        .iter()
        .map(|argument| argument.to_utf8().ok_or_else(|| "인자가 UTF-8 이 아니다".to_string()))
        .collect::<Result<_, _>>()?;
    let target_flag = if words[0] == ASSEMBLE_FLAG { "--out" } else { "--manifest" };
    let input = words.get(1).cloned().unwrap_or_default();
    if input.is_empty() || input.starts_with("--") {
        return Err(format!("{} 는 입력 파일 경로가 필요하다", words[0]));
    }
    let mut options = Options { mode: words[0].clone(), input, topology: None, target: None };
    let mut index = 2;
    while index < words.len() {
        let word = &words[index];
        let value = words.get(index + 1).ok_or_else(|| format!("{word} 의 값이 없다"))?;
        if word == "--topology" {
            if value != "single" && value != "multi" {
                return Err("--topology 는 single|multi".into());
            }
            options.topology = Some(value.clone());
        } else if word == target_flag {
            options.target = Some(value.clone());
        } else {
            return Err(format!("알 수 없는 인자: {word}"));
        }
        index += 2;
    }
    Ok(options)
}

fn fail(io: &mut crate::cli::Streams<'_>, code: i32, message: &str) -> i32 {
    crate::cli::write_stderr(io, &BStr::new(&format!("[scan_node] {message}\n")));
    io.finish(code)
}

fn field(value: &PyValue, key: &str) -> PyValue {
    match value.peel() {
        PyValue::Dict(map) => map.get(key).cloned().unwrap_or(PyValue::None),
        _ => PyValue::None,
    }
}

fn text_of(value: &PyValue) -> String {
    value.display_text().to_utf8().unwrap_or_default()
}

fn write_manifest(path: &str, manifest: &PyValue) -> Result<(), String> {
    let value = agent_runtime_support::serde_json::Value::try_from(manifest).map_err(|error| format!("manifest 를 YAML 로 쓸 수 없다: {error}"))?;
    let body = to_block_text(&value);
    if let Some(parent) = std::path::Path::new(path).parent() {
        std::fs::create_dir_all(parent).map_err(|error| format!("{path} 의 디렉터리를 만들 수 없다: {error}"))?;
    }
    std::fs::write(path, body).map_err(|error| format!("{path} 를 쓸 수 없다: {error}"))
}

fn load(path: &str) -> Result<PyValue, String> {
    load_yaml_objects(&PyValue::str(path)).map_err(|_| format!("{path} 를 읽을 수 없다(YAML)"))
}

/// Runs one of the two modes; the caller has checked [`selects`].
pub fn run(arguments: &[BStr], io: &mut crate::cli::Streams<'_>, world: &World<'_>) -> i32 {
    let options = match parse(arguments) {
        Ok(options) => options,
        Err(message) => return fail(io, EXIT_USAGE, &format!("usage: scan_node {ASSEMBLE_FLAG} <main-values.yaml> [--topology T] [--out P] | {CONFIRM_FLAG} <record.json> [--topology T] [--manifest P] — {message}")),
    };
    if options.mode == ASSEMBLE_FLAG {
        assemble(&options, io, world)
    } else {
        confirm(&options, io)
    }
}

fn gate(manifest: &PyValue, topology: &PyValue) -> Result<(bool, i32, String), String> {
    let verdict = evaluate_contract_value(manifest, topology).map_err(|_| "Flag 계약을 평가할 수 없다".to_string())?;
    let reason = verdict.res.get("reason").map(text_of).unwrap_or_default();
    Ok((verdict.flag(), verdict.exit_code(), reason))
}

/// A copy of the assembled manifest with `terraforming.confirmed_by: main` and a non-empty `confirmed_at`, used only to evaluate the
/// rest of the Flag contract; the copy is never written.
fn with_stand_in_confirmation(manifest: &PyValue) -> PyValue {
    let mut out = match manifest.peel() {
        PyValue::Dict(map) => map.clone(),
        _ => PyDict::new(),
    };
    let mut terra = match field(manifest, "terraforming").peel() {
        PyValue::Dict(map) => map.clone(),
        _ => PyDict::new(),
    };
    terra.set("confirmed_by", PyValue::str("main"));
    terra.set("confirmed_at", PyValue::str("stand-in"));
    out.set("terraforming", PyValue::Dict(terra));
    PyValue::Dict(out)
}

fn assemble(options: &Options, io: &mut crate::cli::Streams<'_>, world: &World<'_>) -> i32 {
    let values = match load(&options.input) {
        Ok(values) => values,
        Err(message) => return fail(io, EXIT_USAGE, &message),
    };
    let topology_name = options.topology.clone().unwrap_or_else(|| text_of(&field(&values, "topology")));
    if topology_name != "single" && topology_name != "multi" {
        return fail(io, EXIT_USAGE, "값 파일에도 --topology 에도 single|multi 가 없다");
    }
    let mut hw = match probe::collect_local_hw(world.host) {
        PyValue::Dict(map) => map,
        _ => PyDict::new(),
    };
    match probe::scan_gpu_memory(world.host) {
        Ok(PyValue::Dict(memory)) => {
            for (key, value) in memory.iter() {
                hw.insert(key.clone(), value.clone());
            }
        }
        Ok(_) => {}
        Err(_) => return fail(io, EXIT_NOT_VALID, "GPU 메모리 측정 실패 — 서브 manifest 를 쓰지 않는다"),
    }
    let mut values = values;
    if let PyValue::Dict(map) = &mut values {
        map.set("topology", PyValue::str(&topology_name));
    }
    let manifest = match assemble_sub_manifest(&values, &PyValue::Dict(hw), world.clock) {
        Ok(manifest) => manifest,
        Err(_) => return fail(io, EXIT_NOT_VALID, "서브 manifest 조립 실패 — 값 파일 형식을 확인하라"),
    };
    let (flag, code, reason) = match gate(&manifest, &PyValue::str(&topology_name)) {
        Ok(verdict) => verdict,
        Err(message) => return fail(io, EXIT_NOT_VALID, &message),
    };
    let only_unconfirmed = !flag && code == EXIT_NO_FLAG && reason.contains("confirmed_by");
    if !only_unconfirmed {
        return fail(io, EXIT_NOT_VALID, &format!("조립 결과가 계약을 통과하지 못한다(확인 대기 외 사유) — exit {code}: {reason} — 아무것도 쓰지 않았다"));
    }
    // The gate stops at the first missing confirmation, so it cannot see a missing field or a GPU-less manifest behind it. Run it on a
    // copy that carries a stand-in confirmation: that copy must be a ready Flag, or nothing is written over the existing manifest.
    let (stand_in_flag, stand_in_code, stand_in_reason) = match gate(&with_stand_in_confirmation(&manifest), &PyValue::str(&topology_name)) {
        Ok(verdict) => verdict,
        Err(message) => return fail(io, EXIT_NOT_VALID, &message),
    };
    if !stand_in_flag {
        return fail(io, EXIT_NOT_VALID, &format!("확인을 가정해도 계약을 통과하지 못한다(GPU 미관측·필드 누락) — exit {stand_in_code}: {stand_in_reason} — 아무것도 쓰지 않았다"));
    }
    let target = options.target.clone().unwrap_or_else(|| format!("output/{topology_name}/manifest.yaml"));
    if let Err(message) = write_manifest(&target, &manifest) {
        return fail(io, EXIT_REFUSED, &message);
    }
    let mut report = PyDict::new();
    report.set("assembly_summary", assembly_summary(&manifest));
    report.set("written", PyValue::str(&target));
    report.set("readiness", PyValue::Bool(false));
    report.set("pending", PyValue::str("메인 감독 대조 확인(confirmed_by: main) 대기 — 확인 기록 적용 전에는 readiness 가 아니다"));
    emit(io, &PyValue::Dict(report))
}

fn confirm(options: &Options, io: &mut crate::cli::Streams<'_>) -> i32 {
    let raw = match std::fs::read_to_string(&options.input) {
        Ok(raw) => raw,
        Err(error) => return fail(io, EXIT_USAGE, &format!("{} 를 읽을 수 없다: {error}", options.input)),
    };
    let record = match pyjson::loads(&raw) {
        Ok(record) => record,
        Err(_) => return fail(io, EXIT_USAGE, "확인 기록이 JSON 이 아니다"),
    };
    let topology_name = options.topology.clone().unwrap_or_else(|| text_of(&field(&record, "topology")));
    if topology_name != "single" && topology_name != "multi" {
        return fail(io, EXIT_USAGE, "확인 기록에도 --topology 에도 single|multi 가 없다");
    }
    let target = options.target.clone().unwrap_or_else(|| format!("output/{topology_name}/manifest.yaml"));
    let own = match load(&target) {
        Ok(own) => own,
        Err(message) => return fail(io, EXIT_USAGE, &message),
    };
    let confirmed = match apply_confirmation(&own, &record) {
        Ok(confirmed) => confirmed,
        Err(mismatches) => return fail(io, EXIT_REFUSED, &format!("확인 기록을 적지 않는다 — {}", mismatches.join(" | "))),
    };
    match gate(&confirmed, &PyValue::str(&topology_name)) {
        Ok((true, _, _)) => {}
        Ok((false, code, reason)) => return fail(io, EXIT_NOT_VALID, &format!("확인 뒤에도 Flag 계약을 통과하지 못한다 — exit {code}: {reason} — 아무것도 쓰지 않았다")),
        Err(message) => return fail(io, EXIT_NOT_VALID, &message),
    }
    if let Err(message) = write_manifest(&target, &confirmed) {
        return fail(io, EXIT_REFUSED, &message);
    }
    let mut report = PyDict::new();
    report.set("assembly_summary", assembly_summary(&confirmed));
    report.set("written", PyValue::str(&target));
    report.set("readiness", PyValue::Bool(true));
    emit(io, &PyValue::Dict(report))
}

fn emit(io: &mut crate::cli::Streams<'_>, report: &PyValue) -> i32 {
    let Ok(rendered) = report.dumps_pretty() else {
        return fail(io, EXIT_NOT_VALID, "보고를 JSON 으로 쓸 수 없다");
    };
    let mut line: PyStr = rendered;
    line.push_str("\n");
    if let Err(failure) = io.write_plain(&BStr::new(&line.to_utf8().unwrap_or_default())) {
        return crate::cli::print_failed(io, &failure, "");
    }
    io.finish(EXIT_OK)
}
