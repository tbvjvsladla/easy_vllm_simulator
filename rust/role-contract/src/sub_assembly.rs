//! The sub node's own manifest assembly and the main's supervision of it (campaign evs-rust-261122, cell b0a-sub-manifest-fix, approval
//! ref `evs-rust-261122:h1` for the Flag change this flow rests on).
//!
//! Flow: the main installs the project (with a values file of the main facts the sub cannot measure) -> the sub's agent assembles its
//! own manifest ([`assemble_sub_manifest`], `terraforming.issued_by: sub`, no `confirmed_by` yet, so the Flag is not readiness) -> the
//! main compares the sub's report against its own measurement of `nodes[sub]` ([`verify_report`], the supervision) -> the main's
//! confirmation record travels back by relay and the sub writes it into its own manifest ([`apply_confirmation`]); the main never
//! writes a sub file. The comparison is by value; no file digest is involved (policy:GIT_SINGLE_AUTHORITY).

use crate::scan_node::{raise, Res, MULTI_HOMOGENEITY_RULE};
use crate::scan_node_manifest::{assemble_from_values, Clock};
use crate::truthy;
use agent_runtime_support::repr_text::exact::float_repr;
use agent_runtime_support::serde_json::{json, Map, Value};

/// The only role that may confirm a sub manifest.
pub const CONFIRMER: &str = "main";
/// The only role that may issue (assemble) a sub manifest.
pub const ISSUER: &str = "sub";
/// The sub-manifest fields the main compares against its own measurement and that the confirmation record carries.
pub const COMPARED_FIELDS: [&str; 5] = [
    "topology",
    "gpus_per_node",
    "gpu_model",
    "driver_version",
    "cuda_version",
];

fn field<'a>(value: &'a Value, key: &str) -> &'a Value {
    value.get(key).unwrap_or(&Value::Null)
}

fn as_text(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Bool(true) => Some("True".into()),
        Value::Bool(false) => Some("False".into()),
        Value::Number(number) if number.is_f64() => number.as_f64().map(float_repr),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

/// The main values file (a subset of the main manifest: `topology`, `model_source`, `nas_model_path`, `custom_model_paths`,
/// `quant_model_path`, `tiktoken_host_path`, `origin_url`, `interconnect`, `library`, `nodes`) + the sub's own measurement -> the sub manifest.
/// `local_hw` has the keys of the peer probe (`cpu_arch`, `gpu_model`, `gpus_per_node`, `cuda`, `driver`, memory facts).
pub fn assemble_sub_manifest(values: &Value, local_hw: &Value, clock: &dyn Clock) -> Res<Value> {
    if !values.is_object() {
        return Err(raise("ValueError", "the main values file is not a mapping"));
    }
    let topology = field(values, "topology");
    let rule = format!(
        "{}:self-observed(gpus>=1)",
        as_text(topology).unwrap_or_default()
    );
    let nodes = field(values, "nodes");
    let empty_nodes = Value::Array(Vec::new());
    let result = json!({
        "declared_topology": topology,
        "model_source": field(values, "model_source"),
        "nas_model_path": field(values, "nas_model_path"),
        "nodes": if truthy(nodes) { nodes } else { &empty_nodes },
        "homogeneity": {"verified_rule": rule},
    });
    assemble_from_values(ISSUER, &result, local_hw, values, clock)
}

/// The assembly result the sub's agent puts into its relay report (and the main reads back).
pub fn assembly_summary(manifest: &Value) -> Value {
    let terra = field(manifest, "terraforming");
    json!({
        "self_role": field(manifest, "self_role"),
        "topology": field(manifest, "topology"),
        "gpus_per_node": field(manifest, "gpus_per_node"),
        "gpu_model": field(manifest, "gpu_model"),
        "driver_version": field(manifest, "driver_version"),
        "cuda_version": field(manifest, "cuda_version"),
        "terraforming": {
            "complete": field(terra, "complete"),
            "branch_verified": field(terra, "branch_verified"),
            "issued_by": field(terra, "issued_by"),
        },
    })
}

/// Accept the scan envelope (`homogeneity.peer`) or the bare peer facts.
fn peer_vocabulary(facts: &Value) -> Value {
    let envelope_peer = field(field(facts, "homogeneity"), "peer");
    let peer = if truthy(envelope_peer) {
        envelope_peer
    } else {
        facts
    };
    let cuda = as_text(field(peer, "cuda")).map(|value| value.replace('.', ""));
    json!({
        "gpus_per_node": field(peer, "gpus_per_node"),
        "gpu_model": field(peer, "gpu_model"),
        "driver_version": field(peer, "driver"),
        "cuda_version": cuda,
    })
}

fn same(left: &Value, right: &Value) -> bool {
    match (as_text(left), as_text(right)) {
        (Some(a), Some(b)) => a == b,
        _ => false,
    }
}

fn shown(value: &Value) -> String {
    as_text(value).unwrap_or_else(|| "없음".into())
}

/// The main's supervision: the sub's reported assembly against the main's own manifest and its own measurement of the sub.
/// For a multi main manifest the peer facts must be the main's scan envelope whose homogeneity judgement is [`MULTI_HOMOGENEITY_RULE`]
/// with `verified: true`.
/// `Ok` = the confirmation record (`confirmed_by`, `confirmed_at`, the compared values); `Err` = every mismatching field, named.
pub fn verify_report(
    summary: &Value,
    main_manifest: &Value,
    peer_facts: &Value,
    confirmed_at: &str,
) -> Result<Value, Vec<String>> {
    let mut bad: Vec<String> = Vec::new();
    if as_text(field(summary, "self_role")).as_deref() != Some(ISSUER) {
        bad.push("self_role: 보고가 'sub' 가 아니다".into());
    }
    let terra = field(summary, "terraforming");
    for key in ["complete", "branch_verified"] {
        if field(terra, key).as_bool() != Some(true) {
            bad.push(format!("terraforming.{key}: 보고가 true 가 아니다"));
        }
    }
    if as_text(field(terra, "issued_by")).as_deref() != Some(ISSUER) {
        bad.push(format!(
            "terraforming.issued_by: 보고가 '{ISSUER}' 가 아니다"
        ));
    }
    let measured = peer_vocabulary(peer_facts);
    let main_topology = field(main_manifest, "topology");
    for key in COMPARED_FIELDS {
        let reported = field(summary, key);
        let expected = if key == "topology" {
            main_topology
        } else {
            field(&measured, key)
        };
        if !same(reported, expected) {
            bad.push(format!(
                "{key}: 서브 보고={} · 메인 대조값={}",
                shown(reported),
                shown(expected)
            ));
        }
    }
    // multi: TP spans both nodes, so the sub must be the main's hardware. The main's own scan of the sub (`scan_node --topology
    // multi --peer-ssh`) records that judgement; a bare peer measurement does not carry it.
    if as_text(main_topology).as_deref() == Some("multi") {
        let homogeneity = field(peer_facts, "homogeneity");
        let rule = as_text(field(homogeneity, "verified_rule"));
        if field(homogeneity, "verified").as_bool() != Some(true)
            || rule.as_deref() != Some(MULTI_HOMOGENEITY_RULE)
        {
            bad.push(format!(
                "homogeneity: multi 는 메인 실측 envelope 의 동질성 판정({MULTI_HOMOGENEITY_RULE} · verified=true)이 필요하다 — 대조값 rule={} · verified={}",
                rule.unwrap_or_else(|| "없음".into()),
                shown(field(homogeneity, "verified"))
            ));
        }
    }
    let registered = field(main_manifest, "nodes")
        .as_array()
        .is_some_and(|items| {
            items.iter().any(|node| {
                field(node, "role").as_str() == Some(ISSUER)
                    && field(node, "hw_verified").as_bool() == Some(true)
            })
        });
    if !registered {
        bad.push("메인 manifest nodes[sub] 가 없거나 hw_verified != true".into());
    }
    if confirmed_at.is_empty() {
        bad.push("confirmed_at: 확인 시각 인자가 비었다".into());
    }
    if !bad.is_empty() {
        return Err(bad);
    }
    let mut record = Map::new();
    record.insert("confirmed_by".into(), Value::from(CONFIRMER));
    record.insert("confirmed_at".into(), Value::from(confirmed_at));
    for key in COMPARED_FIELDS {
        record.insert(key.into(), field(summary, key).clone());
    }
    Ok(Value::Object(record))
}

/// The sub's own writer of the main's confirmation: the record must come from `main` and its compared values must equal this manifest's
/// own; otherwise nothing is written (`Err` = the differing fields). `Ok` = the manifest with `terraforming.confirmed_by/at` set.
pub fn apply_confirmation(manifest: &Value, record: &Value) -> Result<Value, Vec<String>> {
    let mut bad: Vec<String> = Vec::new();
    if as_text(field(manifest, "self_role")).as_deref() != Some(ISSUER) {
        bad.push("self_role: 이 manifest 는 서브 manifest 가 아니다".into());
    }
    if as_text(field(field(manifest, "terraforming"), "issued_by")).as_deref() != Some(ISSUER) {
        bad.push(format!(
            "terraforming.issued_by: 이 manifest 는 '{ISSUER}' 가 발급한 것이 아니다"
        ));
    }
    if as_text(field(record, "confirmed_by")).as_deref() != Some(CONFIRMER) {
        bad.push(format!(
            "confirmed_by: 확인 기록이 '{CONFIRMER}' 의 것이 아니다"
        ));
    }
    let at = as_text(field(record, "confirmed_at")).unwrap_or_default();
    if at.is_empty() {
        bad.push("confirmed_at: 확인 기록에 시각이 없다".into());
    }
    for key in COMPARED_FIELDS {
        let own = field(manifest, key);
        let recorded = field(record, key);
        if !same(own, recorded) {
            bad.push(format!(
                "{key}: 이 manifest={} · 확인 기록={}",
                shown(own),
                shown(recorded)
            ));
        }
    }
    if !bad.is_empty() {
        return Err(bad);
    }
    let Some(mut out) = manifest.as_object().cloned() else {
        return Err(vec!["manifest 가 매핑이 아니다".into()]);
    };
    let mut terra = field(manifest, "terraforming")
        .as_object()
        .cloned()
        .unwrap_or_default();
    terra.insert("confirmed_by".into(), Value::from(CONFIRMER));
    terra.insert("confirmed_at".into(), Value::from(at));
    out.insert("terraforming".into(), Value::Object(terra));
    Ok(Value::Object(out))
}
