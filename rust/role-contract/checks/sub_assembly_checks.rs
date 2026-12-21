//! Contract checks of the sub self-assembly flow (evs-rust-261122 b0a-sub-manifest-fix; Flag approval ref `evs-rust-261122:h1`).

use agent_runtime_support::serde_json::{self, Value};
use role_contract::manifest_gate::evaluate_manifest_value;
use role_contract::scan_node_manifest::Clock;
use role_contract::sub_assembly::{
    apply_confirmation, assemble_sub_manifest, assembly_summary, verify_report,
};

struct Hour;
impl Clock for Hour {
    fn local_hour(&self) -> String {
        "2026112213".to_owned()
    }
}

fn j(text: &str) -> Value {
    serde_json::from_str(text).expect("fixture json")
}

fn field(value: &Value, key: &str) -> Value {
    value.get(key).cloned().unwrap_or(Value::Null)
}

const VALUES: &str = r#"{"topology":"single","model_source":"managed","nas_model_path":"/srv/models","custom_model_paths":{},
 "quant_model_path":"/srv/quant","tiktoken_host_path":"/srv/tok","interconnect":{"type":"generic-ethernet"},
 "nodes":[{"role":"main","node_id":"main","host":"203.0.113.10","ssh_user":"u","work_dir":"/w"},
          {"role":"sub","node_id":"sub","host":"203.0.113.11","ssh_user":"u","work_dir":"/w","hw_verified":true}]}"#;
const HW: &str = r#"{"cpu_arch":"aarch64","gpu_model":"NVIDIA TEST","gpus_per_node":1,"cuda":"13.2","driver":"580.0.1"}"#;
const PEER: &str = r#"{"homogeneity":{"peer":{"cpu_arch":"aarch64","gpu_model":"NVIDIA TEST","gpus_per_node":1,"cuda":"13.2","driver":"580.0.1"}}}"#;

fn assembled() -> Value {
    assemble_sub_manifest(&j(VALUES), &j(HW), &Hour).expect("assembly")
}

fn flag(manifest: &Value) -> bool {
    evaluate_manifest_value(manifest, &Value::from("single"))
        .expect("evaluation")
        .flag()
}

#[test]
fn assembly_is_issued_by_the_sub_and_is_not_readiness_before_confirmation() {
    let manifest = assembled();
    let terra = field(&manifest, "terraforming");
    assert_eq!(field(&manifest, "self_role"), Value::from("sub"));
    assert_eq!(field(&terra, "issued_by"), Value::from("sub"));
    assert_eq!(field(&terra, "confirmed_by"), Value::Null);
    assert!(!flag(&manifest));
    let verdict = evaluate_manifest_value(&manifest, &Value::from("single")).expect("evaluation");
    assert_eq!(verdict.exit_code(), 4);
}

#[test]
fn the_main_confirms_a_matching_report_and_the_sub_writes_it() {
    let manifest = assembled();
    let record = verify_report(
        &assembly_summary(&manifest),
        &j(VALUES),
        &j(PEER),
        "2026-11-22T13:40:00Z",
    )
    .expect("confirmed");
    assert_eq!(field(&record, "confirmed_by"), Value::from("main"));
    let confirmed = apply_confirmation(&manifest, &record).expect("applied");
    assert!(flag(&confirmed));
    assert_eq!(
        field(&field(&confirmed, "terraforming"), "confirmed_at"),
        Value::from("2026-11-22T13:40:00Z")
    );
}

#[test]
fn a_mismatching_report_is_not_confirmed_and_names_the_field() {
    let summary = assembly_summary(&assembled());
    let other_peer = j(&PEER.replace("580.0.1", "581.9.9"));
    let bad = verify_report(&summary, &j(VALUES), &other_peer, "2026-11-22T13:40:00Z")
        .expect_err("driver differs");
    assert!(
        bad.iter().any(|line| line.starts_with("driver_version")),
        "{bad:?}"
    );
    let topology = j(&VALUES.replace("\"topology\":\"single\"", "\"topology\":\"multi\""));
    let bad = verify_report(&summary, &topology, &j(PEER), "2026-11-22T13:40:00Z")
        .expect_err("topology differs");
    assert!(
        bad.iter().any(|line| line.starts_with("topology")),
        "{bad:?}"
    );
    let unverified = j(&VALUES.replace("\"hw_verified\":true", "\"hw_verified\":false"));
    assert!(verify_report(&summary, &unverified, &j(PEER), "2026-11-22T13:40:00Z").is_err());
    assert!(
        verify_report(&summary, &j(VALUES), &j(PEER), "").is_err(),
        "a confirmation needs its time"
    );
}

#[test]
fn a_report_that_is_not_the_subs_own_issuance_is_not_confirmed() {
    let mut summary = assembly_summary(&assembled());
    if let Value::Object(map) = &mut summary {
        if let Some(Value::Object(terra)) = map.get_mut("terraforming") {
            terra.insert("issued_by".into(), Value::from("main"));
        }
    }
    let bad = verify_report(&summary, &j(VALUES), &j(PEER), "2026-11-22T13:40:00Z")
        .expect_err("main issuance");
    assert!(
        bad.iter()
            .any(|line| line.starts_with("terraforming.issued_by")),
        "{bad:?}"
    );
}

#[test]
fn the_sub_refuses_a_record_that_differs_from_its_own_manifest_or_is_not_the_mains() {
    let manifest = assembled();
    let good = verify_report(
        &assembly_summary(&manifest),
        &j(VALUES),
        &j(PEER),
        "2026-11-22T13:40:00Z",
    )
    .expect("confirmed");
    let mut forged = good.clone();
    if let Value::Object(map) = &mut forged {
        map.insert("gpu_model".into(), Value::from("NVIDIA OTHER"));
    }
    let bad = apply_confirmation(&manifest, &forged).expect_err("value differs");
    assert!(
        bad.iter().any(|line| line.starts_with("gpu_model")),
        "{bad:?}"
    );
    let mut by_sub = good.clone();
    if let Value::Object(map) = &mut by_sub {
        map.insert("confirmed_by".into(), Value::from("sub"));
    }
    assert!(
        apply_confirmation(&manifest, &by_sub).is_err(),
        "only the main confirms"
    );
    let mut no_time = good;
    if let Value::Object(map) = &mut no_time {
        map.insert("confirmed_at".into(), Value::from(""));
    }
    assert!(apply_confirmation(&manifest, &no_time).is_err());
}

#[test]
fn no_gpu_observed_gives_no_readiness_even_when_confirmed_by_hand() {
    let hw = j(&HW.replace("\"gpus_per_node\":1", "\"gpus_per_node\":0"));
    let manifest = assemble_sub_manifest(&j(VALUES), &hw, &Hour).expect("assembly");
    let mut confirmed = manifest.clone();
    if let Value::Object(map) = &mut confirmed {
        if let Some(Value::Object(terra)) = map.get_mut("terraforming") {
            terra.insert("confirmed_by".into(), Value::from("main"));
            terra.insert("confirmed_at".into(), Value::from("2026-11-22T13:40:00Z"));
        }
    }
    let verdict = evaluate_manifest_value(&confirmed, &Value::from("single")).expect("evaluation");
    assert!(
        !verdict.flag(),
        "the GPU defect alone must refuse readiness"
    );
    assert_eq!(
        verdict.exit_code(),
        5,
        "missing hardware field (EXIT_MISSING_FIELD), not the unconfirmed state (4)"
    );
}

// ── multi: the same self-assembly flow; the main's confirmation additionally needs its own homogeneity judgement of the sub ──

fn multi_values() -> Value {
    j(&VALUES.replace("\"topology\":\"single\"", "\"topology\":\"multi\""))
}

const MULTI_PEER: &str = r#"{"homogeneity":{"verified":true,"verified_rule":"multi:homogeneity-hard",
 "peer":{"cpu_arch":"aarch64","gpu_model":"NVIDIA TEST","gpus_per_node":1,"cuda":"13.2","driver":"580.0.1"}}}"#;

fn multi_flag(manifest: &Value) -> bool {
    evaluate_manifest_value(manifest, &Value::from("multi"))
        .expect("evaluation")
        .flag()
}

#[test]
fn a_multi_sub_assembles_its_own_manifest_and_carries_the_main_multi_facts() {
    let manifest = assemble_sub_manifest(&multi_values(), &j(HW), &Hour).expect("assembly");
    let terra = field(&manifest, "terraforming");
    assert_eq!(field(&manifest, "topology"), Value::from("multi"));
    assert_eq!(field(&manifest, "self_role"), Value::from("sub"));
    assert_eq!(field(&terra, "issued_by"), Value::from("sub"));
    assert_eq!(field(&terra, "confirmed_by"), Value::Null);
    assert_eq!(
        field(&field(&manifest, "interconnect"), "type"),
        Value::from("generic-ethernet"),
        "the interconnect is the main's fact the values file carries"
    );
    assert_eq!(field(&manifest, "nodes").as_array().map(Vec::len), Some(2));
    let verdict = evaluate_manifest_value(&manifest, &Value::from("multi")).expect("evaluation");
    assert_eq!(verdict.exit_code(), 4, "unconfirmed is not readiness");
}

#[test]
fn the_main_confirms_a_multi_report_only_with_its_own_homogeneity_judgement() {
    let manifest = assemble_sub_manifest(&multi_values(), &j(HW), &Hour).expect("assembly");
    let summary = assembly_summary(&manifest);
    let record = verify_report(&summary, &multi_values(), &j(MULTI_PEER), "2026-12-09T15:00:00Z")
        .expect("confirmed");
    let confirmed = apply_confirmation(&manifest, &record).expect("applied");
    assert!(multi_flag(&confirmed));

    let bare = verify_report(&summary, &multi_values(), &j(PEER), "2026-12-09T15:00:00Z")
        .expect_err("a bare peer measurement carries no homogeneity judgement");
    assert!(bare.iter().any(|line| line.starts_with("homogeneity")), "{bare:?}");
    assert_eq!(bare.len(), 1, "only the homogeneity is missing: {bare:?}");

    let blocked = j(&MULTI_PEER.replace("\"verified\":true", "\"verified\":false"));
    let bad = verify_report(&summary, &multi_values(), &blocked, "2026-12-09T15:00:00Z")
        .expect_err("homogeneity blocked");
    assert!(bad.iter().any(|line| line.starts_with("homogeneity")), "{bad:?}");

    let single_rule = j(&MULTI_PEER.replace("multi:homogeneity-hard", "single:peer-observed(gpus>=1)"));
    assert!(
        verify_report(&summary, &multi_values(), &single_rule, "2026-12-09T15:00:00Z").is_err(),
        "a single scan's rule does not prove multi homogeneity"
    );
}

#[test]
fn a_single_confirmation_does_not_need_a_homogeneity_judgement() {
    let summary = assembly_summary(&assembled());
    assert!(verify_report(&summary, &j(VALUES), &j(PEER), "2026-11-22T13:40:00Z").is_ok());
}
