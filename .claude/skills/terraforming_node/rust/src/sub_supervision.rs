//! The main's side of the sub self-assembly flow (campaign evs-rust-261122, cell b0a-sub-manifest-fix; Flag approval ref `evs-rust-261122:h1`).
//!
//! * [`values_file_text`] — the main facts the sub cannot measure (shared model paths, origin, interconnect, library accessor, node
//!   roster), taken from the main manifest into the values file the install delivers (`output/<topology>/sub_main_values.yaml`). No secret
//!   value is carried (the manifest holds none; `HF_TOKEN` lives in the sub's own `envs/.env`).
//! * [`verify_main`] — `render_sub_env --verify-sub-assembly`: the supervision. The sub's reported assembly summary is compared with the
//!   main's own manifest and the main's own measurement of the sub (`scan_node --peer-ssh` envelope); a match yields the confirmation
//!   record the main sends back by relay (the sub writes it itself — the main never writes a sub file); a mismatch exits non-zero and names
//!   each differing field. The confirmation time is an input, never read from the clock.

use crate::agent_control::{load_schema, schema_violations};
use crate::relay::core::task_report_schema;
use agent_runtime_support::pyjson;
use agent_runtime_support::pyvalue::{PyDict, PyValue};
use agent_runtime_support::serde_json::Value;
use agent_runtime_support::yaml;
use role_contract::load::load_yaml_objects;
use role_contract::sub_assembly::verify_report;

pub const VERIFY_FLAG: &str = "--verify-sub-assembly";
/// The values file name inside `output/<topology>/` of the sub.
pub const VALUES_FILE: &str = "sub_main_values.yaml";
const VALUE_KEYS: [&str; 10] = [
    "topology",
    "model_source",
    "nas_model_path",
    "custom_model_paths",
    "quant_model_path",
    "tiktoken_host_path",
    "origin_url",
    "interconnect",
    "library",
    "nodes",
];

fn load_manifest(path: &str) -> Result<PyValue, String> {
    load_yaml_objects(&PyValue::str(path)).map_err(|_| format!("{path} 를 읽을 수 없다(YAML)"))
}

/// The values file text for `topology` from the main manifest at `manifest_path`.
pub fn values_file_text(manifest_path: &str, topology: &str) -> Result<String, String> {
    let main = load_manifest(manifest_path)?;
    let PyValue::Dict(map) = main.peel() else {
        return Err(format!("{manifest_path} 가 매핑이 아니다"));
    };
    let mut out = PyDict::new();
    for key in VALUE_KEYS {
        if let Some(value) = map.get(key) {
            out.set(key, value.clone());
        }
    }
    out.set("topology", PyValue::str(topology));
    let value = Value::try_from(&PyValue::Dict(out)).map_err(|error| format!("값 파일을 YAML 로 쓸 수 없다: {error}"))?;
    Ok(format!(
        "# 메인이 설치 때 배달하는 메인 값 파일 — 서브가 자기 manifest 를 조립할 때 읽는다(scan_node --assemble-sub-manifest). 비밀값 없음.\n{}",
        yaml::to_block_text(&value)
    ))
}

/// True when `argv` selects the supervision mode.
pub fn selects(argv: &[String]) -> bool {
    argv.first().is_some_and(|word| word == VERIFY_FLAG)
}

fn read_json(path: &str) -> Result<PyValue, String> {
    let raw = std::fs::read_to_string(path).map_err(|error| format!("{path} 를 읽을 수 없다: {error}"))?;
    pyjson::loads(&raw).map_err(|_| format!("{path} 가 JSON 이 아니다"))
}

fn field(value: &PyValue, key: &str) -> PyValue {
    match value.peel() {
        PyValue::Dict(map) => map.get(key).cloned().unwrap_or(PyValue::None),
        _ => PyValue::None,
    }
}

const USAGE: &str = "usage: render_sub_env.sh --verify-sub-assembly <relay attempt file as stored: campaigns/<camp-id>/relay/<context_id>.reports/attempt-NN.json (its `report` follows task-report.schema.json with a top-level assembly_summary)> --manifest <main manifest.yaml> --peer-facts <scan_node peer envelope.json> --confirmed-at <UTC text> [--out <record.json>]";

/// `render_sub_env --verify-sub-assembly ...` (`argv` starts with the flag). Exit 0 = confirmed · 2 = usage · 3 = mismatch.
pub fn verify_main(argv: &[String]) -> i32 {
    let report_path = match argv.get(1) {
        Some(word) if !word.starts_with("--") => word.clone(),
        _ => {
            eprintln!("[verify-sub-assembly] {USAGE}");
            return 2;
        }
    };
    let (mut manifest, mut peer, mut at, mut out) = (None, None, None, None);
    let mut index = 2;
    while index < argv.len() {
        let slot = match argv[index].as_str() {
            "--manifest" => &mut manifest,
            "--peer-facts" => &mut peer,
            "--confirmed-at" => &mut at,
            "--out" => &mut out,
            other => {
                eprintln!("[verify-sub-assembly] 알 수 없는 인자 {other} — {USAGE}");
                return 2;
            }
        };
        let Some(value) = argv.get(index + 1) else {
            eprintln!("[verify-sub-assembly] {} 의 값이 없다 — {USAGE}", argv[index]);
            return 2;
        };
        *slot = Some(value.clone());
        index += 2;
    }
    let (Some(manifest), Some(peer), Some(at)) = (manifest, peer, at) else {
        eprintln!("[verify-sub-assembly] --manifest·--peer-facts·--confirmed-at 가 필요하다 — {USAGE}");
        return 2;
    };
    let inputs = (|| -> Result<(PyValue, PyValue, PyValue), String> {
        Ok((read_json(&report_path)?, load_manifest(&manifest)?, read_json(&peer)?))
    })();
    let (report, main_manifest, peer_facts) = match inputs {
        Ok(inputs) => inputs,
        Err(message) => {
            eprintln!("[verify-sub-assembly] {message}");
            return 2;
        }
    };
    let stored = report;
    let report = field(&stored, "report");
    if !matches!(report.peel(), PyValue::Dict(_)) {
        eprintln!("[verify-sub-assembly] 입력에 'report' 객체가 없다 — relay 가 저장한 attempt 파일(campaigns/<camp-id>/relay/<context_id>.reports/attempt-NN.json)을 그대로 넣어라. 확인하지 않는다");
        return 3;
    }
    let schema = match load_schema(&task_report_schema()) {
        Ok(schema) => schema,
        Err(message) => {
            eprintln!("[verify-sub-assembly] task-report.schema.json 을 읽을 수 없다: {message}");
            return 2;
        }
    };
    let violations = schema_violations(&report, &schema, "$");
    if !violations.is_empty() {
        for line in &violations {
            eprintln!("[verify-sub-assembly] 리포트가 task-report 스키마에 맞지 않는다 — {line}");
        }
        eprintln!("[verify-sub-assembly] 확인하지 않는다 — relay 리포트 그대로를 넣어라(손으로 뽑은 파일 ✗)");
        return 3;
    }
    let summary = field(&report, "assembly_summary");
    if !matches!(summary.peel(), PyValue::Dict(_)) {
        eprintln!("[verify-sub-assembly] 리포트에 assembly_summary 가 없다 — 서브 자기조립 위임의 리포트가 아니다. 확인하지 않는다");
        return 3;
    }
    match verify_report(&summary, &main_manifest, &peer_facts, &at) {
        Ok(record) => {
            let Ok(text) = record.dumps_pretty() else {
                eprintln!("[verify-sub-assembly] 확인 기록을 JSON 으로 쓸 수 없다");
                return 3;
            };
            let text = format!("{}\n", text.to_utf8().unwrap_or_default());
            match out {
                Some(path) => {
                    if let Err(error) = std::fs::write(&path, &text) {
                        eprintln!("[verify-sub-assembly] {path} 를 쓸 수 없다: {error}");
                        return 3;
                    }
                    println!("[verify-sub-assembly] 확인 기록 → {path} (relay 로 서브에 보내라 — 서브가 자기 manifest 에 적는다)");
                }
                None => print!("{text}"),
            }
            0
        }
        Err(mismatches) => {
            for line in &mismatches {
                eprintln!("[verify-sub-assembly] 불일치 — {line}");
            }
            eprintln!("[verify-sub-assembly] 확인하지 않는다 — 서브에 조립 재실행을 지시하거나 원인을 문서로 회수하라(메인 대리 발급 ✗)");
            3
        }
    }
}
