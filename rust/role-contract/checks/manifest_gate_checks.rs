//! Pure-gate checks of `manifest_gate` over values built by the common YAML loader: operator semantics of the owner on values it
//! does not control, the result key order, the uncaught-exception shapes (as data), and the branch helpers with a stub probe.
//! The byte-level replay of the actual ORIGINAL190 capture lives in the B program checks (`manifest_contract_cli`).

use agent_runtime_support::repr_text::exact::{float_repr, repr_str, repr_value};
use agent_runtime_support::serde_json::Value;
use agent_runtime_support::yaml;
use role_contract::manifest_gate::{
    branch_topology_conflict, evaluate_manifest_value, manifest_or_empty, manifest_tp_value,
    resolve_topology, BranchProbe, Evaluation, GateFailure, ManifestKey, CALL_MANIFEST_TP,
    ENUMERATE_NODES, GENEXPR_RSTRIP_ATTR, MAN_GET, NEXT_CALL, TP_LEN,
};

const OK: &str = "terraforming: {complete: true, branch_verified: true}\ntopology: single\ngpus_per_node: 1\nmodel_source: managed\nnodes: []\n";

fn eval(yaml: &str, topology: &str) -> Result<Evaluation, GateFailure> {
    let manifest = yaml::from_str(yaml).expect("fixture YAML");
    evaluate_manifest_value(&manifest, &Value::from(topology))
}

fn answered(yaml: &str, topology: &str) -> Evaluation {
    eval(yaml, topology).unwrap_or_else(|failure| panic!("an answer, got {failure:?}"))
}

fn reason(evaluation: &Evaluation) -> &str {
    evaluation.reason_text()
}

fn tp_text(evaluation: &Evaluation) -> String {
    evaluation
        .tp()
        .map_or_else(|| "None".to_owned(), ToString::to_string)
}

fn raised(yaml: &str, topology: &str) -> role_contract::manifest_gate::Raised {
    match eval(yaml, topology) {
        Err(GateFailure::Raised(raised)) => raised,
        other => panic!("an unhandled exception, got {other:?}"),
    }
}

#[test]
fn a_valid_manifest_answers_in_the_owners_key_order() {
    let evaluation = answered(OK, "single");
    assert!(evaluation.flag());
    assert_eq!(evaluation.exit_code(), 0);
    let keys: Vec<_> = evaluation.keys().collect();
    assert_eq!(
        keys,
        [
            "flag",
            "reason",
            "exit_code",
            "topology",
            "gpus_per_node",
            "nodes",
            "model_source",
            "nas_model_path",
            "custom_model_path",
            "quant_model_path",
            "tiktoken_host_path",
            "manifest_tp",
            "node_warnings",
            "effective_model_source"
        ]
    );
}

#[test]
fn the_flag_is_identity_true_not_truthiness() {
    for complete in ["1", "\"true\"", "false"] {
        let yaml = OK.replace("complete: true", &format!("complete: {complete}"));
        let evaluation = answered(&yaml, "single");
        assert_eq!(evaluation.exit_code(), 4, "complete: {complete}");
        assert_eq!(
            reason(&evaluation),
            "terraforming.complete != true (Flag 미발급 — info-only)"
        );
    }
    let sub = format!("self_role: sub\n{OK}");
    assert_eq!(answered(&sub, "single").exit_code(), 4);
}

/// evs-rust-261122:h1 — a sub manifest is readiness only when the sub issued it AND the main confirmed it, with a time.
#[test]
fn a_sub_manifest_needs_sub_issuance_and_main_confirmation() {
    let sub = format!("self_role: sub\n{OK}");
    let with = |terra: &str| sub.replace("complete: true,", &format!("complete: true, {terra},"));
    let confirmed =
        with("issued_by: sub, confirmed_by: main, confirmed_at: '2026-11-22T13:40:00Z'");
    assert!(answered(&confirmed, "single").flag());
    for (label, yaml, needle) in [
        (
            "sub, unconfirmed",
            with("issued_by: sub"),
            "confirmed_by != 'main'",
        ),
        (
            "issued by main",
            with("issued_by: main, confirmed_by: main, confirmed_at: x"),
            "issued_by != 'sub'",
        ),
        (
            "no issuer",
            with("confirmed_by: main, confirmed_at: x"),
            "issued_by != 'sub'",
        ),
        (
            "confirmed by sub",
            with("issued_by: sub, confirmed_by: sub, confirmed_at: x"),
            "confirmed_by != 'main'",
        ),
        (
            "no time",
            with("issued_by: sub, confirmed_by: main"),
            "confirmed_at 누락",
        ),
    ] {
        let evaluation = answered(&yaml, "single");
        assert!(!evaluation.flag(), "{label}");
        assert_eq!(evaluation.exit_code(), 4, "{label}");
        assert!(
            reason(&evaluation).contains(needle),
            "{label}: {}",
            reason(&evaluation)
        );
    }
    assert!(
        answered(OK, "single").flag(),
        "a main manifest needs no confirmation"
    );
}

#[test]
fn missing_fields_are_judged_by_truthiness_before_the_tp_error() {
    let evaluation = answered(
        &OK.replace("gpus_per_node: 1", "gpus_per_node: 0"),
        "single",
    );
    assert_eq!(evaluation.exit_code(), 5);
    assert_eq!(
        reason(&evaluation),
        "Flag true 이나 필수 HW필드 누락: gpus_per_node"
    );
    let evaluation = answered(
        &OK.replace("gpus_per_node: 1", "gpus_per_node: \"0\""),
        "single",
    );
    assert_eq!(evaluation.exit_code(), 5);
    assert_eq!(
        reason(&evaluation),
        "Flag true 이나 gpus_per_node 부재/비정수('0') — TP 는 HW 사실이지 기본값이 아니다"
    );
    let mismatch = answered(&OK.replace("topology: single", "topology: multi"), "single");
    assert_eq!(mismatch.exit_code(), 6);
}

#[test]
fn gpus_per_node_coercion_follows_int_with_only_type_and_value_errors_caught() {
    for (raw, tp) in [
        ("\"2\"", "2"),
        ("2.9", "2"),
        ("true", "1"),
        ("\"1_0\"", "10"),
        ("\"\u{a0}+١_２\u{2003}\"", "12"),
    ] {
        let evaluation = answered(
            &OK.replace("gpus_per_node: 1", &format!("gpus_per_node: {raw}")),
            "single",
        );
        assert!(evaluation.flag(), "gpus_per_node: {raw}");
        assert_eq!(tp_text(&evaluation), tp);
    }
    for text in [".inf", ".nan"] {
        assert!(
            yaml::from_str(&OK.replace("gpus_per_node: 1", &format!("gpus_per_node: {text}")))
                .is_err()
        );
    }
}

#[test]
fn tp_multiplies_the_node_count_only_outside_single() {
    let two = OK
        .replace("topology: single", "topology: multi")
        .replace("nodes: []", "nodes: [{role: main}, {role: sub}]");
    let multi = answered(
        &two.replace("gpus_per_node: 1", "gpus_per_node: 2"),
        "multi",
    );
    assert_eq!(tp_text(&multi), "4");
    let single = answered(
        &OK.replace("nodes: []", "nodes: [{role: main}, {role: sub}]"),
        "single",
    );
    assert_eq!(tp_text(&single), "1");
    let empty = answered(&OK.replace("topology: single", "topology: multi"), "multi");
    assert_eq!(tp_text(&empty), "None");
    let failure = raised(
        &OK.replace("topology: single", "topology: multi")
            .replace("nodes: []", "nodes: 5"),
        "multi",
    );
    assert_eq!(failure.class, "TypeError");
    assert_eq!(failure.message, "object of type 'int' has no len()");
    assert_eq!(failure.frames, vec![CALL_MANIFEST_TP, TP_LEN]);
    let man = yaml::from_str(OK).unwrap();
    assert!(matches!(manifest_tp_value(&man, "single"), Ok(Ok(_))));
}

#[test]
fn tp_keeps_exact_integers_beyond_the_json_number_range() {
    for (raw, tp) in [
        ("18446744073709551615", "36893488147419103230"),
        ("\"18_446_744_073_709_551_616\"", "36893488147419103232"),
        ("18446744073709551616.0", "36893488147419103232"),
    ] {
        let yaml = OK
            .replace("topology: single", "topology: multi")
            .replace("nodes: []", "nodes: [{role: main}, {role: sub}]")
            .replace("gpus_per_node: 1", &format!("gpus_per_node: {raw}"));
        let evaluation = answered(&yaml, "multi");
        assert!(evaluation.flag());
        assert_eq!(tp_text(&evaluation), tp);
    }
}

#[test]
fn native_yaml_keeps_missing_null_and_false_distinctions() {
    for input in ["", "null", "false", "0", "[]", "{}", "\"\""] {
        let manifest = manifest_or_empty(yaml::from_str(input).unwrap());
        let evaluation =
            evaluate_manifest_value(&manifest, &Value::String("single".into())).unwrap();
        assert_eq!(evaluation.exit_code(), 4, "{input}");
        assert_eq!(
            reason(&evaluation),
            "terraforming.complete != true (Flag 미발급 — info-only)"
        );
    }
    for (node, status) in [
        ("{role: sub}", 0),
        ("{role: sub, model_source: null}", 0),
        ("{role: sub, model_source: false}", 5),
    ] {
        let yaml = OK.replace("nodes: []", &format!("nodes: [{node}]"));
        assert_eq!(answered(&yaml, "single").exit_code(), status, "{node}");
    }
}

#[test]
fn values_that_are_not_mappings_end_in_the_owners_attribute_errors() {
    let failure = match eval("[a, b]", "single") {
        Err(GateFailure::Raised(raised)) => raised,
        other => panic!("{other:?}"),
    };
    assert_eq!(failure.class, "AttributeError");
    assert_eq!(failure.message, "'list' object has no attribute 'get'");
    assert_eq!(failure.frames, vec![MAN_GET]);
    let failure = raised(
        &OK.replace(
            "terraforming: {complete: true, branch_verified: true}",
            "terraforming: text",
        ),
        "single",
    );
    assert_eq!(failure.message, "'str' object has no attribute 'get'");
    let failure = raised(&OK.replace("nodes: []", "nodes: 5"), "single");
    assert_eq!(failure.message, "'int' object is not iterable");
    assert_eq!(failure.frames, vec![ENUMERATE_NODES]);
}

#[test]
fn per_node_model_source_errors_warnings_and_keys() {
    let bad = OK.replace(
        "nodes: []",
        "nodes: [{role: main, model_source: 123}, {role: sub, model_source: bad}]",
    );
    let evaluation = answered(&bad, "single");
    assert_eq!(evaluation.exit_code(), 5);
    assert_eq!(
        reason(&evaluation),
        "per-node model_source 오류: nodes[0](main).model_source=123; nodes[1](sub).model_source='bad' (기대 managed|ephemeral|custom)"
    );
    let multi = OK.replace("topology: single", "topology: multi").replace(
        "nodes: []",
        "nodes: [{role: main}, {role: sub, model_source: managed}]",
    );
    let evaluation = answered(&multi, "multi");
    assert!(evaluation.flag());
    assert_eq!(
        evaluation.field("node_warnings").as_ref().map(repr_value).as_deref(),
        Some("['nodes[1](sub).model_source override 는 single-node sub-control 한정 — multi 는 무시(단일 정책)']")
    );
    let unnamed = answered(
        &OK.replace(
            "nodes: []",
            "nodes: [{model_source: custom}, {role: sub}, 7]",
        ),
        "single",
    );
    assert_eq!(
        unnamed
            .field("effective_model_source")
            .as_ref()
            .map(repr_value)
            .as_deref(),
        Some("{'node0': 'custom', 'sub': 'managed'}")
    );
}

#[test]
fn the_tiktoken_warning_and_the_generator_exceptions() {
    let nodes =
        "nodes: [{role: main, work_dir: /fixture/proj}, {role: sub, work_dir: /fixture/proj}]";
    let warned = answered(
        &format!("{OK}tiktoken_host_path: /fixture/proj/tk\n").replace("nodes: []", nodes),
        "single",
    );
    assert_eq!(
        warned
            .field("node_warnings")
            .map(|value| repr_value(&value).contains("노드 작업경로(/fixture/proj)")),
        Some(true)
    );
    let outside = answered(
        &format!("{OK}tiktoken_host_path: /mnt/shared/tk\n").replace("nodes: []", nodes),
        "single",
    );
    assert_eq!(
        outside
            .field("node_warnings")
            .as_ref()
            .map(repr_value)
            .as_deref(),
        Some("[]")
    );
    let failure = raised(
        &format!("{OK}tiktoken_host_path: /fixture/proj/tk\n").replace(
            "nodes: []",
            "nodes: [{role: main, work_dir: 5}, {role: sub}]",
        ),
        "single",
    );
    assert_eq!(failure.message, "'int' object has no attribute 'rstrip'");
    assert_eq!(failure.frames, vec![NEXT_CALL, GENEXPR_RSTRIP_ATTR]);
}

struct Lane(Option<&'static str>);

impl BranchProbe for Lane {
    fn branch(&mut self, _repo: &[u8]) -> Option<String> {
        self.0.map(str::to_owned)
    }
}

#[test]
fn branch_helpers_follow_the_owner() {
    assert_eq!(
        resolve_topology(&mut Lane(Some("single-node")), b"/r", None).as_deref(),
        Some("single")
    );
    assert_eq!(
        resolve_topology(&mut Lane(Some("multi-node")), b"/r", None).as_deref(),
        Some("multi")
    );
    assert_eq!(resolve_topology(&mut Lane(Some("HEAD")), b"/r", None), None);
    assert_eq!(resolve_topology(&mut Lane(None), b"/r", None), None);
    assert_eq!(
        resolve_topology(&mut Lane(Some("single-node")), b"/r", Some("multi")).as_deref(),
        Some("multi")
    );
    let conflict = branch_topology_conflict(&mut Lane(Some("single-node")), b"/r", Some("multi"))
        .expect("conflict");
    assert_eq!(
        conflict,
        "요청 topology='multi' 이 체크아웃 브랜치가 고르는 통로 'single' 와 다르다 — 브랜치를 바꾸거나 요청을 바꿔라(자동 교정하지 않는다). 정본 술어: topology_parity.sh"
    );
    assert!(
        branch_topology_conflict(&mut Lane(Some("single-node")), b"/r", Some("single")).is_none()
    );
    assert!(
        branch_topology_conflict(&mut Lane(Some("fixture-other")), b"/r", Some("multi")).is_none()
    );
    assert!(branch_topology_conflict(&mut Lane(Some("single-node")), b"/r", None).is_none());
}

fn effective_keys(nodes: &str) -> String {
    let evaluation = answered(
        &OK.replace("nodes: []", &format!("nodes: {nodes}")),
        "single",
    );
    let entries = evaluation.sources().expect("effective_model_source");
    let fields: Vec<_> = entries
        .iter()
        .map(|(key, value)| {
            let key = match key {
                ManifestKey::Text(text) => repr_str(text),
                ManifestKey::Bool(value) => if *value { "True" } else { "False" }.to_owned(),
                ManifestKey::Int(value) => value.to_string(),
                ManifestKey::Float(value) => float_repr(*value),
            };
            format!("{key}: {}", repr_str(value))
        })
        .collect();
    format!("{{{}}}", fields.join(", "))
}

#[test]
fn role_keys_follow_python_dictionary_semantics() {
    // 1, True and 1.0 are one key (the first key object and position, the last value); "1" is another key.
    assert_eq!(
        effective_keys(
            "[{role: 1}, {role: true, model_source: custom}, {role: 2.5}, {role: \"1\"}]"
        ),
        "{1: 'custom', 2.5: 'managed', '1': 'managed'}"
    );
    // A falsy role falls back to node<i> (the index counts every node).
    assert_eq!(
        effective_keys("[{role: null}, {role: false}, {role: 0}, {role: \"\"}, 7, {role: true}]"),
        "{'node0': 'managed', 'node1': 'managed', 'node2': 'managed', 'node3': 'managed', True: 'managed'}"
    );
    // A date-shaped role is text under YAML 1.2 core (h11: the 1.1 timestamp type is gone).
    assert!(effective_keys("[{role: 2026-11-08}]").starts_with("{'2026-11-08': "));
}

#[test]
fn an_unhashable_role_is_the_owners_type_error() {
    for (role, name) in [("[a, b]", "list"), ("{a: 1}", "dict")] {
        let failure = raised(
            &OK.replace("nodes: []", &format!("nodes: [{{role: {role}}}]")),
            "single",
        );
        assert_eq!(failure.class, "TypeError");
        assert_eq!(failure.message, format!("unhashable type: '{name}'"));
        assert_eq!(
            failure.frames,
            vec![role_contract::manifest_gate::EFFECTIVE_KEY]
        );
    }
}

#[test]
fn str_of_a_date_or_timestamp_role_is_not_its_repr() {
    let date = OK.replace(
        "nodes: []",
        "nodes: [{role: 2026-11-08, model_source: bad}]",
    );
    assert_eq!(
        reason(&answered(&date, "single")),
        "per-node model_source 오류: nodes[0](2026-11-08).model_source='bad' (기대 managed|ephemeral|custom)"
    );
    let stamp = OK.replace(
        "nodes: []",
        "nodes: [{role: 2026-11-08 12:30:00, model_source: bad}]",
    );
    assert_eq!(
        reason(&answered(&stamp, "single")),
        "per-node model_source 오류: nodes[0](2026-11-08 12:30:00).model_source='bad' (기대 managed|ephemeral|custom)"
    );
}

#[test]
fn a_nan_role_is_refused_by_the_reader_so_no_nan_key_reaches_the_gate() {
    // The YAML 1.2 reader refuses `.nan`; the manifest never carries a NaN role, so there is no NaN key identity to keep.
    let yaml = OK.replace("nodes: []", "nodes: [{role: .nan}]");
    let error = yaml::from_str(&yaml).expect_err(".nan is an error");
    assert!(!error.message.is_empty());
}

#[test]
fn a_merge_key_in_a_node_reaches_the_gate_as_plain_keys() {
    let yaml = OK.replace(
        "nodes: []",
        "nodes: [{role: main, model_source: custom}, {<<: {role: sub}}]",
    );
    let evaluation = answered(&yaml, "single");
    assert!(evaluation.sources().is_some());
}

#[test]
fn the_custom_root_pointer_is_reported_and_the_legacy_map_resolves_to_its_common_parent() {
    let managed = answered(OK, "single");
    assert_eq!(managed.text("custom_model_path").as_deref(), Some(""));
    let legacy = format!("{OK}custom_model_paths: {{a: /data/models/a, b: /data/models/b}}\n");
    assert_eq!(
        answered(&legacy, "single").text("custom_model_path").as_deref(),
        Some("/data/models")
    );
    let pointer = format!("{OK}custom_model_path: /data/models\ncustom_model_paths: {{a: /old/a}}\n");
    assert_eq!(
        answered(&pointer, "single").text("custom_model_path").as_deref(),
        Some("/data/models")
    );
}
