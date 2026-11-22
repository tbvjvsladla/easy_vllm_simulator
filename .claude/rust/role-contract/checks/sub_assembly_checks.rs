//! Contract checks of the sub self-assembly flow (evs-rust-261122 b0a-sub-manifest-fix; Flag approval ref `evs-rust-261122:h1`).

use agent_runtime_support::pyjson;
use agent_runtime_support::pystr::PyStr;
use agent_runtime_support::pyvalue::PyValue;
use role_contract::manifest_gate::evaluate_contract_value;
use role_contract::scan_node_manifest::Clock;
use role_contract::sub_assembly::{apply_confirmation, assemble_sub_manifest, assembly_summary, verify_report};

struct Hour;
impl Clock for Hour {
    fn local_hour(&self) -> PyStr {
        PyStr::new("2026112213")
    }
}

fn j(text: &str) -> PyValue {
    pyjson::loads(text).expect("fixture json")
}

fn field(value: &PyValue, key: &str) -> PyValue {
    match value.peel() {
        PyValue::Dict(map) => map.get(key).cloned().unwrap_or(PyValue::None),
        _ => PyValue::None,
    }
}

const VALUES: &str = r#"{"topology":"single","model_source":"managed","nas_model_path":"/srv/models","custom_model_paths":{},
 "quant_model_path":"/srv/quant","tiktoken_host_path":"/srv/tok","interconnect":{"type":"generic-ethernet"},
 "nodes":[{"role":"main","node_id":"main","host":"203.0.113.10","ssh_user":"u","work_dir":"/w"},
          {"role":"sub","node_id":"sub","host":"203.0.113.11","ssh_user":"u","work_dir":"/w","hw_verified":true}]}"#;
const HW: &str = r#"{"cpu_arch":"aarch64","gpu_model":"NVIDIA TEST","gpus_per_node":1,"cuda":"13.2","driver":"580.0.1"}"#;
const PEER: &str = r#"{"homogeneity":{"peer":{"cpu_arch":"aarch64","gpu_model":"NVIDIA TEST","gpus_per_node":1,"cuda":"13.2","driver":"580.0.1"}}}"#;

fn assembled() -> PyValue {
    assemble_sub_manifest(&j(VALUES), &j(HW), &Hour).expect("assembly")
}

fn flag(manifest: &PyValue) -> bool {
    evaluate_contract_value(manifest, &PyValue::str("single")).expect("evaluation").flag()
}

#[test]
fn assembly_is_issued_by_the_sub_and_is_not_readiness_before_confirmation() {
    let manifest = assembled();
    let terra = field(&manifest, "terraforming");
    assert_eq!(field(&manifest, "self_role"), PyValue::str("sub"));
    assert_eq!(field(&terra, "issued_by"), PyValue::str("sub"));
    assert_eq!(field(&terra, "confirmed_by"), PyValue::None);
    assert!(!flag(&manifest));
    let verdict = evaluate_contract_value(&manifest, &PyValue::str("single")).expect("evaluation");
    assert_eq!(verdict.exit_code(), 4);
}

#[test]
fn the_main_confirms_a_matching_report_and_the_sub_writes_it() {
    let manifest = assembled();
    let record = verify_report(&assembly_summary(&manifest), &j(VALUES), &j(PEER), "2026-11-22T13:40:00Z").expect("confirmed");
    assert_eq!(field(&record, "confirmed_by"), PyValue::str("main"));
    let confirmed = apply_confirmation(&manifest, &record).expect("applied");
    assert!(flag(&confirmed));
    assert_eq!(field(&field(&confirmed, "terraforming"), "confirmed_at"), PyValue::str("2026-11-22T13:40:00Z"));
}

#[test]
fn a_mismatching_report_is_not_confirmed_and_names_the_field() {
    let summary = assembly_summary(&assembled());
    let other_peer = j(&PEER.replace("580.0.1", "581.9.9"));
    let bad = verify_report(&summary, &j(VALUES), &other_peer, "2026-11-22T13:40:00Z").expect_err("driver differs");
    assert!(bad.iter().any(|line| line.starts_with("driver_version")), "{bad:?}");
    let topology = j(&VALUES.replace("\"topology\":\"single\"", "\"topology\":\"multi\""));
    let bad = verify_report(&summary, &topology, &j(PEER), "2026-11-22T13:40:00Z").expect_err("topology differs");
    assert!(bad.iter().any(|line| line.starts_with("topology")), "{bad:?}");
    let unverified = j(&VALUES.replace("\"hw_verified\":true", "\"hw_verified\":false"));
    assert!(verify_report(&summary, &unverified, &j(PEER), "2026-11-22T13:40:00Z").is_err());
    assert!(verify_report(&summary, &j(VALUES), &j(PEER), "").is_err(), "a confirmation needs its time");
}

#[test]
fn a_report_that_is_not_the_subs_own_issuance_is_not_confirmed() {
    let mut summary = assembly_summary(&assembled());
    if let PyValue::Dict(map) = &mut summary {
        if let Some(PyValue::Dict(terra)) = map.get_mut("terraforming") {
            terra.set("issued_by", PyValue::str("main"));
        }
    }
    let bad = verify_report(&summary, &j(VALUES), &j(PEER), "2026-11-22T13:40:00Z").expect_err("main issuance");
    assert!(bad.iter().any(|line| line.starts_with("terraforming.issued_by")), "{bad:?}");
}

#[test]
fn the_sub_refuses_a_record_that_differs_from_its_own_manifest_or_is_not_the_mains() {
    let manifest = assembled();
    let good = verify_report(&assembly_summary(&manifest), &j(VALUES), &j(PEER), "2026-11-22T13:40:00Z").expect("confirmed");
    let mut forged = good.clone();
    if let PyValue::Dict(map) = &mut forged {
        map.set("gpu_model", PyValue::str("NVIDIA OTHER"));
    }
    let bad = apply_confirmation(&manifest, &forged).expect_err("value differs");
    assert!(bad.iter().any(|line| line.starts_with("gpu_model")), "{bad:?}");
    let mut by_sub = good.clone();
    if let PyValue::Dict(map) = &mut by_sub {
        map.set("confirmed_by", PyValue::str("sub"));
    }
    assert!(apply_confirmation(&manifest, &by_sub).is_err(), "only the main confirms");
    let mut no_time = good;
    if let PyValue::Dict(map) = &mut no_time {
        map.set("confirmed_at", PyValue::str(""));
    }
    assert!(apply_confirmation(&manifest, &no_time).is_err());
}

#[test]
fn no_gpu_observed_gives_no_readiness_even_when_confirmed_by_hand() {
    let hw = j(&HW.replace("\"gpus_per_node\":1", "\"gpus_per_node\":0"));
    let manifest = assemble_sub_manifest(&j(VALUES), &hw, &Hour).expect("assembly");
    let mut confirmed = manifest.clone();
    if let PyValue::Dict(map) = &mut confirmed {
        if let Some(PyValue::Dict(terra)) = map.get_mut("terraforming") {
            terra.set("confirmed_by", PyValue::str("main"));
            terra.set("confirmed_at", PyValue::str("2026-11-22T13:40:00Z"));
        }
    }
    let verdict = evaluate_contract_value(&confirmed, &PyValue::str("single")).expect("evaluation");
    assert!(!verdict.flag(), "the GPU defect alone must refuse readiness");
    assert_eq!(verdict.exit_code(), 5, "missing hardware field (EXIT_MISSING_FIELD), not the unconfirmed state (4)");
}
