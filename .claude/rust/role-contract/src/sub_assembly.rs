//! The sub node's own manifest assembly and the main's supervision of it (campaign evs-rust-261122, cell b0a-sub-manifest-fix, approval
//! ref `evs-rust-261122:h1` for the Flag change this flow rests on).
//!
//! Flow: the main installs the project (with a values file of the main facts the sub cannot measure) -> the sub's agent assembles its
//! own manifest ([`assemble_sub_manifest`], `terraforming.issued_by: sub`, no `confirmed_by` yet, so the Flag is not readiness) -> the
//! main compares the sub's report against its own measurement of `nodes[sub]` ([`verify_report`], the supervision) -> the main's
//! confirmation record travels back by relay and the sub writes it into its own manifest ([`apply_confirmation`]); the main never
//! writes a sub file. The comparison is by value; no file digest is involved (policy:GIT_SINGLE_AUTHORITY).

use crate::scan_node::{raise, Res};
use crate::scan_node_manifest::{build_sub_manifest_as, Clock};
use agent_runtime_support::pyvalue::{PyDict, PyValue};

/// The only role that may confirm a sub manifest.
pub const CONFIRMER: &str = "main";
/// The only role that may issue (assemble) a sub manifest.
pub const ISSUER: &str = "sub";
/// The sub-manifest fields the main compares against its own measurement and that the confirmation record carries.
pub const COMPARED_FIELDS: [&str; 5] = ["topology", "gpus_per_node", "gpu_model", "driver_version", "cuda_version"];

fn text(value: &str) -> PyValue {
    PyValue::str(value)
}

fn field(value: &PyValue, key: &str) -> PyValue {
    match value.peel() {
        PyValue::Dict(map) => map.get(key).cloned().unwrap_or(PyValue::None),
        _ => PyValue::None,
    }
}

fn as_text(value: &PyValue) -> Option<String> {
    match value.peel() {
        PyValue::Str(own) => own.to_utf8(),
        PyValue::Int(_) | PyValue::Bool(_) | PyValue::Float(_) => Some(value.display_text().to_utf8().unwrap_or_default()),
        _ => None,
    }
}

fn is_true(value: &PyValue) -> bool {
    matches!(value.peel(), PyValue::Bool(true))
}

fn dict(entries: Vec<(&str, PyValue)>) -> PyValue {
    let mut map = PyDict::new();
    for (key, value) in entries {
        map.set(key, value);
    }
    PyValue::Dict(map)
}

/// The main values file (a subset of the main manifest: `topology`, `model_source`, `nas_model_path`, `custom_model_paths`,
/// `quant_model_path`, `tiktoken_host_path`, `origin_url`, `interconnect`, `library`, `nodes`) + the sub's own measurement -> the sub manifest.
/// `local_hw` has the keys of the peer probe (`cpu_arch`, `gpu_model`, `gpus_per_node`, `cuda`, `driver`, memory facts).
pub fn assemble_sub_manifest(values: &PyValue, local_hw: &PyValue, clock: &dyn Clock) -> Res<PyValue> {
    if !matches!(values.peel(), PyValue::Dict(_)) {
        return Err(raise("ValueError", "the main values file is not a mapping"));
    }
    let topology = field(values, "topology");
    let rule = format!("{}:self-observed(gpus>=1)", as_text(&topology).unwrap_or_default());
    let mut result = PyDict::new();
    result.set("declared_topology", topology);
    result.set("model_source", field(values, "model_source"));
    result.set("nas_model_path", field(values, "nas_model_path"));
    let nodes = field(values, "nodes");
    result.set("nodes", if nodes.is_truthy() { nodes } else { PyValue::List(Vec::new()) });
    result.set("homogeneity", dict(vec![("verified_rule", text(&rule))]));
    build_sub_manifest_as(ISSUER, &PyValue::Dict(result), local_hw, values, &PyValue::None, &PyValue::None, clock)
}

/// The assembly result the sub's agent puts into its relay report (and the main reads back).
pub fn assembly_summary(manifest: &PyValue) -> PyValue {
    let terra = field(manifest, "terraforming");
    dict(vec![
        ("self_role", field(manifest, "self_role")),
        ("topology", field(manifest, "topology")),
        ("gpus_per_node", field(manifest, "gpus_per_node")),
        ("gpu_model", field(manifest, "gpu_model")),
        ("driver_version", field(manifest, "driver_version")),
        ("cuda_version", field(manifest, "cuda_version")),
        (
            "terraforming",
            dict(vec![
                ("complete", field(&terra, "complete")),
                ("branch_verified", field(&terra, "branch_verified")),
                ("issued_by", field(&terra, "issued_by")),
            ]),
        ),
    ])
}

/// The peer facts of `scan_node --peer-ssh` in the sub-manifest vocabulary. Accepts the scan envelope (`homogeneity.peer`) or the bare
/// facts (`gpu_model`, `gpus_per_node`, `cuda`, `driver`).
fn peer_vocabulary(facts: &PyValue) -> PyValue {
    let envelope_peer = field(&field(facts, "homogeneity"), "peer");
    let peer = if envelope_peer.is_truthy() { envelope_peer } else { facts.clone() };
    let cuda = as_text(&field(&peer, "cuda")).map_or(PyValue::None, |value| text(&value.replace('.', "")));
    dict(vec![
        ("gpus_per_node", field(&peer, "gpus_per_node")),
        ("gpu_model", field(&peer, "gpu_model")),
        ("driver_version", field(&peer, "driver")),
        ("cuda_version", cuda),
    ])
}

fn same(left: &PyValue, right: &PyValue) -> bool {
    match (as_text(left), as_text(right)) {
        (Some(a), Some(b)) => a == b,
        _ => false,
    }
}

fn shown(value: &PyValue) -> String {
    as_text(value).unwrap_or_else(|| "없음".into())
}

/// The main's supervision: the sub's reported assembly against the main's own manifest and its own measurement of the sub.
/// `Ok` = the confirmation record (`confirmed_by`, `confirmed_at`, the compared values); `Err` = every mismatching field, named.
pub fn verify_report(
    summary: &PyValue,
    main_manifest: &PyValue,
    peer_facts: &PyValue,
    confirmed_at: &str,
) -> Result<PyValue, Vec<String>> {
    let mut bad: Vec<String> = Vec::new();
    if as_text(&field(summary, "self_role")).as_deref() != Some("sub") {
        bad.push("self_role: 보고가 'sub' 가 아니다".into());
    }
    let terra = field(summary, "terraforming");
    for key in ["complete", "branch_verified"] {
        if !is_true(&field(&terra, key)) {
            bad.push(format!("terraforming.{key}: 보고가 true 가 아니다"));
        }
    }
    if as_text(&field(&terra, "issued_by")).as_deref() != Some(ISSUER) {
        bad.push(format!("terraforming.issued_by: 보고가 '{ISSUER}' 가 아니다"));
    }
    let measured = peer_vocabulary(peer_facts);
    let main_topology = field(main_manifest, "topology");
    for key in COMPARED_FIELDS {
        let reported = field(summary, key);
        let expected = if key == "topology" { main_topology.clone() } else { field(&measured, key) };
        if !same(&reported, &expected) {
            bad.push(format!("{key}: 서브 보고={} · 메인 대조값={}", shown(&reported), shown(&expected)));
        }
    }
    let registered = match field(main_manifest, "nodes").peel() {
        PyValue::List(items) => items
            .iter()
            .any(|node| as_text(&field(node, "role")).as_deref() == Some("sub") && is_true(&field(node, "hw_verified"))),
        _ => false,
    };
    if !registered {
        bad.push("메인 manifest nodes[sub] 가 없거나 hw_verified != true".into());
    }
    if confirmed_at.is_empty() {
        bad.push("confirmed_at: 확인 시각 인자가 비었다".into());
    }
    if !bad.is_empty() {
        return Err(bad);
    }
    let mut record = PyDict::new();
    record.set("confirmed_by", text(CONFIRMER));
    record.set("confirmed_at", text(confirmed_at));
    for key in COMPARED_FIELDS {
        record.set(key, field(summary, key));
    }
    Ok(PyValue::Dict(record))
}

/// The sub's own writer of the main's confirmation: the record must come from `main` and its compared values must equal this manifest's
/// own; otherwise nothing is written (`Err` = the differing fields). `Ok` = the manifest with `terraforming.confirmed_by/at` set.
pub fn apply_confirmation(manifest: &PyValue, record: &PyValue) -> Result<PyValue, Vec<String>> {
    let mut bad: Vec<String> = Vec::new();
    if as_text(&field(manifest, "self_role")).as_deref() != Some("sub") {
        bad.push("self_role: 이 manifest 는 서브 manifest 가 아니다".into());
    }
    if as_text(&field(&field(manifest, "terraforming"), "issued_by")).as_deref() != Some(ISSUER) {
        bad.push(format!("terraforming.issued_by: 이 manifest 는 '{ISSUER}' 가 발급한 것이 아니다"));
    }
    if as_text(&field(record, "confirmed_by")).as_deref() != Some(CONFIRMER) {
        bad.push(format!("confirmed_by: 확인 기록이 '{CONFIRMER}' 의 것이 아니다"));
    }
    let at = as_text(&field(record, "confirmed_at")).unwrap_or_default();
    if at.is_empty() {
        bad.push("confirmed_at: 확인 기록에 시각이 없다".into());
    }
    for key in COMPARED_FIELDS {
        let own = field(manifest, key);
        let recorded = field(record, key);
        if !same(&own, &recorded) {
            bad.push(format!("{key}: 이 manifest={} · 확인 기록={}", shown(&own), shown(&recorded)));
        }
    }
    if !bad.is_empty() {
        return Err(bad);
    }
    let mut out = match manifest.peel() {
        PyValue::Dict(map) => map.clone(),
        _ => return Err(vec!["manifest 가 매핑이 아니다".into()]),
    };
    let mut terra = match field(manifest, "terraforming").peel() {
        PyValue::Dict(map) => map.clone(),
        _ => PyDict::new(),
    };
    terra.set("confirmed_by", text(CONFIRMER));
    terra.set("confirmed_at", text(&at));
    out.set("terraforming", PyValue::Dict(terra));
    Ok(PyValue::Dict(out))
}
