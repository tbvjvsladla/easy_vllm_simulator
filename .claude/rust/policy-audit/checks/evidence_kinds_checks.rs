//! Contract tests of the schema-version-4 evidence shape (decisions 27a / 28 / 29, Q4 / Q5 of evs-rust-261122 c1):
//! non-file evidence `{kind, ref, supports}`, the kinds a clause admits, the dedicated-predicate rule that binds only a
//! clause admitting `predicate`, the claim_bindings closure over non-file evidence, a removal artifact that carries no
//! digest, the h6 / h7 marks of the tracked registry, and the key lines of `--help`.
//! Every fixture is built inside the test (in memory or in a scratch git repo); no frozen golden is read or changed.

use agent_runtime_support::serde_json::{self, Map, Value};
use policy_audit::{evaluate_lifecycle, safe_load_json_object, schema_violations};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;

fn repo() -> PathBuf {
    std::fs::canonicalize(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")).unwrap()
}

fn schema() -> Value {
    safe_load_json_object(
        &repo().join(".claude/schemas/policy-registry.schema.json"),
        "SCHEMA",
    )
    .expect("tracked schema")
}

const PID: &str = "A2A_IDENTITY_PROOF_FAIL_CLOSED";
const SCHEMA_RS: &str = ".claude/rust/runtime-support/src/schema.rs";
const PREDICATE_SRC: &str = ".claude/rust/policy-predicates/src/claims_text.rs";
const COMMIT: &str = "edd644d452fea47922ba7281b2f0914851edac96";

fn file_entry() -> String {
    format!(
        r#"{{"path": "{SCHEMA_RS}", "supports": ["{PID}.C1"], "assertion_ids": ["validate_against_schema"]}}"#
    )
}
fn predicate_entry() -> String {
    format!(
        r#"{{"path": "{PREDICATE_SRC}", "supports": ["{PID}.C1"], "assertion_ids": ["predicate_A2A_IDENTITY_PROOF_FAIL_CLOSED_C1"]}}"#
    )
}
fn nonfile(kind: &str, reference: &str) -> String {
    format!(r#"{{"kind": "{kind}", "ref": "{reference}", "supports": ["{PID}.C1"]}}"#)
}
fn approval(reference: &str) -> String {
    nonfile("approval", reference)
}
fn e2e(reference: &str) -> String {
    nonfile("e2e_step", reference)
}

/// A one-policy, one-clause version-4 registry: `allowed` is the JSON array of admitted kinds, `evidence` the entries.
fn registry(allowed: &str, evidence: &[String]) -> Value {
    serde_json::from_str(&registry_text(allowed, evidence)).expect("fixture JSON")
}

fn registry_text(allowed: &str, evidence: &[String]) -> String {
    format!(
        r#"{{"schema_version": 4, "policies": [{{"policy_id": "{PID}", "owner": "x", "statement": "s", "scope": ["single-node"],
 "origin_failure": "plan_x",
 "clauses": [{{"clause_id": "{PID}.C1", "allowed_evidence_kinds": {allowed}, "protected": false, "statement": "a fixture clause"}}],
 "evidence": [{}],
 "remove_when": "Removable only once this contract test itself is deleted from the module.", "status": "candidate"}}]}}"#,
        evidence.join(", ")
    )
}

fn bindings(entries: &str) -> Value {
    serde_json::from_str(&format!(
        r#"{{"schema_version": 1, "bindings": {{{entries}}}}}"#
    ))
    .expect("bindings JSON")
}

fn bind_file(path: &str, id: &str) -> String {
    format!(r#""{PID}.C1": [{{"path": "{path}", "assertion_ids": ["{id}"]}}]"#)
}

/// Reason codes of the whole verification the CLI does: the schema shape first, then the lifecycle.
fn codes(doc: &Value, cb: &Value) -> Vec<String> {
    let shape = schema_violations(doc, &schema());
    if !shape.is_empty() {
        return shape
            .into_iter()
            .map(|v| format!("{} {}", v.reason_code, v.message))
            .collect();
    }
    evaluate_lifecycle(doc, &repo(), Some(cb))
        .into_iter()
        .map(|v| v.reason_code)
        .collect()
}

fn assert_clean(doc: &Value, cb: &Value) {
    let got = codes(doc, cb);
    assert!(got.is_empty(), "expected a clean verdict, got {got:?}");
}

fn assert_refused(doc: &Value, cb: &Value, needle: &str) {
    let got = codes(doc, cb);
    assert!(
        got.iter().any(|c| c.contains(needle)),
        "expected {needle}, got {got:?}"
    );
}

fn no_bindings() -> Value {
    bindings("")
}

fn skill_path() -> String {
    format!("{}{}", "skills", "/")
}

// accepted shapes

#[test]
fn an_approval_alone_supports_a_clause_that_admits_approval() {
    // The clause has no file tuple, so it has no claim_bindings key (the ledger is of file tuples).
    assert_clean(
        &registry(r#"["approval"]"#, &[approval("evs-rust-261122:h6")]),
        &no_bindings(),
    );
}

#[test]
fn an_e2e_step_supports_a_clause_that_admits_e2e_step() {
    let doc = registry(
        r#"["e2e_step"]"#,
        &[
            e2e(&format!("single:smoke:{COMMIT}")),
            e2e(&format!("multi:serve:{COMMIT}")),
        ],
    );
    assert_clean(&doc, &no_bindings());
}

#[test]
fn the_hint_step_ref_is_a_pushed_tag() {
    assert_clean(
        &registry(
            r#"["e2e_step"]"#,
            &[e2e(
                "multi:hint:hint/0.31.0/some-model/arm64/q4-len8192-kvfp8",
            )],
        ),
        &no_bindings(),
    );
}

#[test]
fn a_file_entry_beside_non_file_entries_keeps_its_binding() {
    let doc = registry(
        r#"["file", "approval"]"#,
        &[file_entry(), approval("evs-rust-261122:h7")],
    );
    assert_clean(
        &doc,
        &bindings(&bind_file(SCHEMA_RS, "validate_against_schema")),
    );
}

#[test]
fn a_clause_admitting_predicate_is_clean_with_its_dedicated_predicate() {
    let doc = registry(r#"["file", "predicate"]"#, &[predicate_entry()]);
    assert_clean(
        &doc,
        &bindings(&bind_file(
            PREDICATE_SRC,
            "predicate_A2A_IDENTITY_PROOF_FAIL_CLOSED_C1",
        )),
    );
}

// refused shapes

#[test]
fn a_kind_outside_the_closed_set_is_refused() {
    assert_refused(
        &registry(
            r#"["approval"]"#,
            &[nonfile("waiver", "evs-rust-261122:h6")],
        ),
        &no_bindings(),
        "SCHEMA:",
    );
    assert_refused(
        &registry(r#"["approval"]"#, &[nonfile("file", "evs-rust-261122:h6")]),
        &no_bindings(),
        "SCHEMA:",
    );
    let bad_admitted = registry(
        r#"["approval", "waiver"]"#,
        &[approval("evs-rust-261122:h6")],
    );
    assert_refused(&bad_admitted, &no_bindings(), "SCHEMA:");
}

#[test]
fn a_ref_outside_the_grammar_is_refused() {
    for bad in [
        "evs-rust-261122-h6",
        "evs-rust-261122:6",
        "evs-rust-261122:h0",
        "evs-rust-261122:h06",
        ":h6",
        "a:b:h6",
        "evs rust:h6",
    ] {
        assert_refused(
            &registry(r#"["approval"]"#, &[approval(bad)]),
            &no_bindings(),
            "EVIDENCE_REF_GRAMMAR",
        );
    }
    for bad in [
        format!("both:smoke:{COMMIT}"),
        format!("single:Smoke:{COMMIT}"),
        "single:smoke:edd644d4".to_string(),
        format!("single:smoke:{}", COMMIT.to_uppercase()),
        format!("single:{COMMIT}"),
        "single:hint:0.31.0/model".to_string(),
        "single:hint:hint/".to_string(),
        "single:hint:hint/a//b".to_string(),
        format!("single:smoke:{COMMIT}:extra"),
    ] {
        assert_refused(
            &registry(r#"["e2e_step"]"#, &[e2e(&bad)]),
            &no_bindings(),
            "EVIDENCE_REF_GRAMMAR",
        );
    }
}

#[test]
fn a_pending_notation_is_refused() {
    for bad in [
        "single:smoke:pending",
        "single:pending:pending",
        "multi:smoke:TBD",
        "single:smoke:대기",
    ] {
        assert_refused(
            &registry(r#"["e2e_step"]"#, &[e2e(bad)]),
            &no_bindings(),
            "EVIDENCE_REF_PENDING",
        );
    }
    assert_refused(
        &registry(r#"["approval"]"#, &[approval("evs-rust-261122:pending")]),
        &no_bindings(),
        "EVIDENCE_REF_PENDING",
    );
}

#[test]
fn a_skill_path_in_a_ref_is_refused() {
    let hint = format!("single:hint:hint/{}x", skill_path());
    for bad in [format!("single:smoke:{}x", skill_path()), hint] {
        assert_refused(
            &registry(r#"["e2e_step"]"#, &[e2e(&bad)]),
            &no_bindings(),
            "EVIDENCE_REF_SKILL_PATH",
        );
    }
}

#[test]
fn an_entry_of_a_kind_the_clause_does_not_admit_is_refused() {
    assert_refused(
        &registry(
            r#"["file", "predicate"]"#,
            &[file_entry(), approval("evs-rust-261122:h6")],
        ),
        &bindings(&bind_file(SCHEMA_RS, "validate_against_schema")),
        "EVIDENCE_KIND_NOT_ALLOWED",
    );
    assert_refused(
        &registry(
            r#"["file", "approval"]"#,
            &[file_entry(), e2e(&format!("single:smoke:{COMMIT}"))],
        ),
        &bindings(&bind_file(SCHEMA_RS, "validate_against_schema")),
        "EVIDENCE_KIND_NOT_ALLOWED",
    );
    // A file entry that is the dedicated predicate is of kind predicate, which a file-only clause does not admit.
    let predicate_only_file = registry(r#"["file"]"#, &[predicate_entry()]);
    assert_refused(
        &predicate_only_file,
        &bindings(&bind_file(
            PREDICATE_SRC,
            "predicate_A2A_IDENTITY_PROOF_FAIL_CLOSED_C1",
        )),
        "EVIDENCE_KIND_NOT_ALLOWED",
    );
}

#[test]
fn an_approval_alone_on_a_clause_that_does_not_admit_approval_is_refused() {
    // Decision 29: the registry's per-clause admitted kinds are the cap on which clause may rest on an approval.
    assert_refused(
        &registry(
            r#"["file", "predicate"]"#,
            &[approval("evs-rust-261122:h6")],
        ),
        &no_bindings(),
        "EVIDENCE_KIND_NOT_ALLOWED",
    );
}

#[test]
fn the_dedicated_predicate_is_required_only_of_a_clause_that_admits_predicate() {
    let cb = bindings(&bind_file(SCHEMA_RS, "validate_against_schema"));
    assert_refused(
        &registry(r#"["file", "predicate"]"#, &[file_entry()]),
        &cb,
        "CLAIM_BINDING_MISSING_DEDICATED_PREDICATE",
    );
    assert_clean(&registry(r#"["file"]"#, &[file_entry()]), &cb);
}

#[test]
fn an_approval_alone_on_a_clause_that_admits_predicate_loses_its_dedicated_predicate() {
    // Review round 1 r1-1: with no file entry the clause has no claim_bindings key, yet it still admits predicate.
    let doc = registry(
        r#"["file", "predicate", "approval"]"#,
        &[approval("evs-rust-261122:h7")],
    );
    assert_refused(
        &doc,
        &no_bindings(),
        "CLAIM_BINDING_MISSING_DEDICATED_PREDICATE",
    );
    let got = codes(&doc, &no_bindings());
    assert_eq!(
        got.iter()
            .filter(|c| c.as_str() == "CLAIM_BINDING_MISSING_DEDICATED_PREDICATE")
            .count(),
        1,
        "{got:?}"
    );
}

#[test]
fn an_approval_beside_the_dedicated_predicate_is_clean() {
    let doc = registry(
        r#"["file", "predicate", "approval"]"#,
        &[predicate_entry(), approval("evs-rust-261122:h7")],
    );
    assert_clean(
        &doc,
        &bindings(&bind_file(
            PREDICATE_SRC,
            "predicate_A2A_IDENTITY_PROOF_FAIL_CLOSED_C1",
        )),
    );
}

fn list_mut<'a>(v: &'a mut Value, key: &str) -> &'a mut Vec<Value> {
    let Value::Object(d) = v else {
        panic!("object")
    };
    let Some(Value::Array(l)) = d.get_mut(key) else {
        panic!("list {key}")
    };
    l
}

fn dict_value<'a>(v: &'a mut Value, key: &str) -> &'a mut Value {
    let Value::Object(d) = v else {
        panic!("object")
    };
    d.get_mut(key).unwrap_or_else(|| panic!("key {key}"))
}

fn text_of(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(|x| x.as_str()).map(str::to_string)
}

#[test]
fn the_tracked_c5_resting_on_an_approval_alone_is_refused() {
    // The reviewer's reproduction, built in memory from copies of the tracked files; the files themselves are not touched.
    const C5: &str = "HOST_SAFETY_LAYERED_DEFENSE.C5";
    let mut doc = tracked_registry();
    let mut cb = safe_load_json_object(&repo().join(".claude/policies/claim_bindings.json"), "CB")
        .expect("tracked claim_bindings");
    for p in list_mut(&mut doc, "policies").iter_mut() {
        if text_of(p, "policy_id").as_deref() != Some("HOST_SAFETY_LAYERED_DEFENSE") {
            continue;
        }
        for e in list_mut(p, "evidence").iter_mut() {
            let supports = list_mut(e, "supports");
            supports.retain(|c| c.as_str() != Some(C5));
        }
        // An entry that supported only C5 (the dedicated predicate) has nothing left to support: the schema wants one.
        list_mut(p, "evidence")
            .retain(|e| !matches!(e.get("supports"), Some(Value::Array(l)) if l.is_empty()));
        let approval_entry: Value = serde_json::from_str(&format!(
            r#"{{"kind": "approval", "ref": "evs-rust-261122:h7", "supports": ["{C5}"]}}"#
        ))
        .unwrap();
        list_mut(p, "evidence").push(approval_entry);
    }
    let Value::Object(bindings) = dict_value(&mut cb, "bindings") else {
        panic!("bindings object")
    };
    assert!(
        bindings.get(C5).is_some(),
        "the tracked C5 binding key is gone before the edit"
    );
    let kept: Vec<(String, Value)> = bindings
        .iter()
        .filter(|(k, _)| k.as_str() != C5)
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let mut rebuilt = Map::new();
    for (k, v) in kept {
        rebuilt.insert(k, v);
    }
    *bindings = rebuilt;
    assert_refused(&doc, &cb, "CLAIM_BINDING_MISSING_DEDICATED_PREDICATE");
}

#[test]
fn prose_alone_is_still_not_executable_evidence() {
    let md = r#"{"path": ".claude/rules/docs.md", "supports": ["A2A_IDENTITY_PROOF_FAIL_CLOSED.C1"], "assertion_ids": ["docs.md"]}"#.to_string();
    assert_refused(
        &registry(r#"["file"]"#, &[md]),
        &bindings(&bind_file(".claude/rules/docs.md", "docs.md")),
        "CLAUSE_LACKS_EXECUTABLE_EVIDENCE",
    );
}

#[test]
fn the_file_fields_and_the_ref_do_not_cross() {
    let nonfile_with_path = format!(
        r#"{{"kind": "approval", "ref": "evs-rust-261122:h6", "path": "{SCHEMA_RS}", "supports": ["{PID}.C1"]}}"#
    );
    assert_refused(
        &registry(r#"["approval"]"#, &[nonfile_with_path]),
        &no_bindings(),
        "EVIDENCE_NONFILE_HAS_FILE_FIELDS",
    );
    let file_with_ref = format!(
        r#"{{"path": "{SCHEMA_RS}", "ref": "evs-rust-261122:h6", "supports": ["{PID}.C1"], "assertion_ids": ["validate_against_schema"]}}"#
    );
    assert_refused(
        &registry(r#"["file"]"#, &[file_with_ref]),
        &bindings(&bind_file(SCHEMA_RS, "validate_against_schema")),
        "EVIDENCE_FILE_HAS_NONFILE_FIELDS",
    );
    // The schema asks a non-file entry for a ref and a file entry for its path and assertion ids.
    let no_ref = format!(r#"{{"kind": "approval", "supports": ["{PID}.C1"]}}"#);
    assert_refused(
        &registry(r#"["approval"]"#, &[no_ref]),
        &no_bindings(),
        "SCHEMA:",
    );
    let no_assertions = format!(r#"{{"path": "{SCHEMA_RS}", "supports": ["{PID}.C1"]}}"#);
    assert_refused(
        &registry(r#"["file"]"#, &[no_assertions]),
        &no_bindings(),
        "SCHEMA:",
    );
}

#[test]
fn a_clause_must_declare_its_admitted_kinds_and_its_mark() {
    for field in ["allowed_evidence_kinds", "protected"] {
        let text = registry_text(r#"["file"]"#, &[file_entry()]);
        let piece = match field {
            "allowed_evidence_kinds" => r#""allowed_evidence_kinds": ["file"], "#,
            _ => r#""protected": false, "#,
        };
        assert!(text.contains(piece), "fixture lacks {piece}");
        let doc: Value = serde_json::from_str(&text.replace(piece, "")).expect("fixture JSON");
        let got = schema_violations(&doc, &schema());
        assert!(
            got.iter()
                .any(|v| v.reason_code.starts_with("SCHEMA:") && v.message.contains(field)),
            "{field}: {:?}",
            got.iter().map(|v| &v.message).collect::<Vec<_>>()
        );
    }
}

// claim_bindings closure

#[test]
fn claim_bindings_hold_file_tuples_only() {
    // A clause with only non-file evidence has no key: a tuple bound to it is one its evidence does not carry.
    let doc = registry(r#"["approval"]"#, &[approval("evs-rust-261122:h6")]);
    assert_refused(
        &doc,
        &bindings(&bind_file(SCHEMA_RS, "validate_against_schema")),
        "CLAIM_BINDING_MISMATCH",
    );
    // A clause with a file entry keeps its key, and a tuple the evidence does not carry is still a mismatch.
    let mixed = registry(
        r#"["file", "approval"]"#,
        &[file_entry(), approval("evs-rust-261122:h7")],
    );
    assert_refused(&mixed, &no_bindings(), "CLAIM_BINDINGS_INCOMPLETE");
    assert_refused(
        &mixed,
        &bindings(&bind_file(SCHEMA_RS, "extract_assertion_ids")),
        "CLAIM_BINDING_MISMATCH",
    );
}

// the tracked registry

fn tracked_registry() -> Value {
    let text = std::fs::read_to_string(repo().join(".claude/policies/registry.yaml"))
        .expect("tracked registry");
    serde_json::from_str(&text).expect("registry JSON")
}

fn clause_ids_where(doc: &Value, pick: impl Fn(&Value) -> bool) -> BTreeSet<String> {
    let Value::Object(top) = doc else {
        panic!("object")
    };
    let Some(Value::Array(policies)) = top.get("policies") else {
        panic!("policies")
    };
    let mut out = BTreeSet::new();
    for p in policies {
        let Value::Object(pd) = p else { continue };
        let Some(Value::Array(clauses)) = pd.get("clauses") else {
            continue;
        };
        for c in clauses {
            let Value::Object(cd) = c else { continue };
            if pick(c) {
                if let Some(Value::String(id)) = cd.get("clause_id") {
                    out.insert(id.clone());
                }
            }
        }
    }
    out
}

fn field_has(c: &Value, field: &str, want: &str) -> bool {
    matches!(c.get(field), Some(Value::Array(l)) if l.iter().any(|k| k.as_str() == Some(want)))
}

fn is_true(c: &Value, field: &str) -> bool {
    matches!(c.get(field), Some(Value::Bool(true)))
}

/// The user-approved protection list h6 (2026-11-22T20:25Z): a closed tripwire list, so a change to the marks is a
/// change to this test and is reviewed as one.
const H6_PROTECTED: [&str; 41] = [
    "HOST_SAFETY_LAYERED_DEFENSE.C1",
    "HOST_SAFETY_LAYERED_DEFENSE.C2",
    "HOST_SAFETY_LAYERED_DEFENSE.C3",
    "HOST_SAFETY_LAYERED_DEFENSE.C4",
    "HOST_SAFETY_LAYERED_DEFENSE.C5",
    "HOST_SAFETY_LAYERED_DEFENSE.C6",
    "HOST_SAFETY_LAYERED_DEFENSE.C7",
    "HOST_SAFETY_LAYERED_DEFENSE.C8",
    "HOST_SAFETY_LAYERED_DEFENSE.C9",
    "HOST_SAFETY_LAYERED_DEFENSE.C10",
    "A2A_IDENTITY_PROOF_FAIL_CLOSED.C1",
    "A2A_IDENTITY_PROOF_FAIL_CLOSED.C2",
    "A2A_IDENTITY_PROOF_FAIL_CLOSED.C3",
    "A2A_IDENTITY_PROOF_FAIL_CLOSED.C4",
    "SUB_GIT_LOCAL_ONLY.C1",
    "SUB_GIT_LOCAL_ONLY.C2",
    "SUB_GIT_LOCAL_ONLY.C3",
    "SUB_GIT_LOCAL_ONLY.C4",
    "TERRAFORM_FLAG_GATE.C1",
    "TERRAFORM_FLAG_GATE.C2",
    "TERRAFORM_FLAG_GATE.C3",
    "HINT_TAG_ACTIVATION_GATE.C2",
    "HINT_TAG_ACTIVATION_GATE.C4",
    "HINT_TAG_ACTIVATION_GATE.C5",
    "HINT_TAG_ACTIVATION_GATE.C6",
    "MODEL_ACQUISITION_TERNARY_GATE.C2",
    "MODEL_ACQUISITION_TERNARY_GATE.C4",
    "ARCH_WALL_VARIANT_LADDER.C4",
    "GIT_SINGLE_AUTHORITY.C1",
    "ROOT_SURFACE_REGISTRY.C2",
    "LIBRARY_GROUNDING_FAIL_CLOSED.C5",
    "ENV_SECRET_KEY_LEDGER.C1",
    "ENV_SECRET_KEY_LEDGER.C2",
    "ENV_SECRET_KEY_LEDGER.C3",
    "SUB_SYNC_DIRTY_AUTOSAVE.C1",
    "SUB_SYNC_DIRTY_AUTOSAVE.C2",
    "SUB_SYNC_DIRTY_AUTOSAVE.C3",
    "SUB_SYNC_DIRTY_AUTOSAVE.C4",
    "KV_ABSOLUTE_CLAMP_PORTABILITY.C2",
    "ROOT_SURFACE_REGISTRY.C1",
    "BRANCH_CONSTITUTION_LAYERING.C3",
];

/// The approval-admitting clauses h7 (2026-11-22): the registry cap on approval (decision 29) is this list.
const H7_APPROVAL: [&str; 4] = [
    "HOST_SAFETY_LAYERED_DEFENSE.C5",
    "SUB_GIT_LOCAL_ONLY.C4",
    "HINT_TAG_ACTIVATION_GATE.C6",
    "ARCH_WALL_VARIANT_LADDER.C4",
];

#[test]
fn the_tracked_registry_marks_exactly_the_h6_list_and_admits_approval_only_for_h7() {
    let doc = tracked_registry();
    let protected = clause_ids_where(&doc, |c| is_true(c, "protected"));
    let want: BTreeSet<String> = H6_PROTECTED.iter().map(|s| s.to_string()).collect();
    assert_eq!(protected, want, "the protected marks are not the h6 list");
    let approval = clause_ids_where(&doc, |c| field_has(c, "allowed_evidence_kinds", "approval"));
    let want: BTreeSet<String> = H7_APPROVAL.iter().map(|s| s.to_string()).collect();
    assert_eq!(
        approval, want,
        "the clauses admitting approval are not the h7 list"
    );
}

#[test]
fn the_tracked_registry_verifies_clean() {
    let cb = safe_load_json_object(&repo().join(".claude/policies/claim_bindings.json"), "CB")
        .expect("tracked claim_bindings");
    assert_clean(&tracked_registry(), &cb);
}

// removal without a digest

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn scratch_repo(artifact: &str) -> Scratch {
    scratch_with(&[("r/art.json", artifact)])
}

/// A scratch git repository whose index holds `files` (repo-relative path, text).
fn scratch_with(files: &[(&str, &str)]) -> Scratch {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let dir = loop {
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("policy-audit-removal-{}-{n}", std::process::id()));
        match std::fs::create_dir(&dir) {
            Ok(()) => break dir,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => panic!("cannot create {}: {e}", dir.display()),
        }
    };
    let mut add = vec!["add"];
    for (rel, text) in files {
        let p = dir.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
        add.push(rel);
    }
    for args in [vec!["init", "-q"], add] {
        let st = Command::new("git")
            .args(&args)
            .current_dir(&dir)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .status()
            .unwrap();
        assert!(st.success(), "git {args:?}");
    }
    Scratch(std::fs::canonicalize(&dir).unwrap())
}

fn lifecycle_codes(root: &Path, evidence: &str) -> Vec<String> {
    evaluate_lifecycle(
        &registry(r#"["file"]"#, &[evidence.to_string()]),
        root,
        None,
    )
    .into_iter()
    .map(|v| v.reason_code)
    .collect()
}

/// A `.py` evidence file (none is tracked, and py_boundary_guard admits none) has no assertion-id extraction: the entry
/// is refused as an unsupported kind and is never read as Python. The same file as `.rs` is read.
#[test]
fn a_python_evidence_file_is_an_unsupported_kind() {
    let sc = scratch_with(&[
        ("r/a.py", "def f():\n    pass\n"),
        ("r/a.rs", "fn f() {}\n"),
    ]);
    let entry = |path: &str| {
        format!(r#"{{"path": "{path}", "supports": ["{PID}.C1"], "assertion_ids": ["f"]}}"#)
    };
    let py = lifecycle_codes(&sc.0, &entry("r/a.py"));
    assert!(
        py.iter()
            .any(|c| c == "EVIDENCE_ASSERTION_KIND_UNSUPPORTED"),
        "{py:?}"
    );
    assert!(
        !py.iter().any(|c| c == "EVIDENCE_ASSERTION_ID_NOT_FOUND"),
        "{py:?}"
    );
    let rs = lifecycle_codes(&sc.0, &entry("r/a.rs"));
    assert!(
        !rs.iter().any(|c| c.starts_with("EVIDENCE_ASSERTION")),
        "{rs:?}"
    );
}

fn retired_policy() -> Value {
    serde_json::from_str(r#"{"policy_id": "OLD_ONE", "status": "retired", "removal_evidence": {"status": "contract_e2e_green", "path": "r/art.json"}}"#).unwrap()
}

fn removal_codes(artifact: &str) -> Vec<String> {
    let sc = scratch_repo(artifact);
    policy_audit::check_removal_eligibility(&retired_policy(), &sc.0)
        .into_iter()
        .map(|v| v.reason_code)
        .collect()
}

#[test]
fn a_removal_artifact_needs_the_policy_id_and_a_pass_and_no_digest() {
    assert!(removal_codes(r#"{"policy_id": "OLD_ONE", "result": "PASS"}"#).is_empty());
    // A legacy digest field is ignored, whatever it holds.
    assert!(
        removal_codes(r#"{"policy_id": "OLD_ONE", "result": "PASS", "tree_sha256": "XYZ"}"#)
            .is_empty()
    );
    assert_eq!(
        removal_codes(r#"{"policy_id": "OLD_ONE", "result": "FAIL"}"#),
        ["REMOVAL_EVIDENCE_RESULT_NOT_PASS"]
    );
    assert_eq!(
        removal_codes(r#"{"policy_id": "OTHER", "result": "PASS"}"#),
        ["REMOVAL_EVIDENCE_POLICY_ID_MISMATCH"]
    );
}

/// A removal artifact that is not a JSON object, or that git does not track, is refused by its code with a message
/// naming what is checked (readable, tracked, a JSON object) and no digest.
#[test]
fn an_unreadable_or_untracked_removal_artifact_names_what_is_checked() {
    let want = "removal_evidence.path does not resolve to a readable, tracked JSON object artifact";
    let sc = scratch_repo("not json");
    let v = policy_audit::check_removal_eligibility(&retired_policy(), &sc.0);
    assert_eq!(
        v.iter()
            .map(|x| (x.reason_code.as_str(), x.message.as_str()))
            .collect::<Vec<_>>(),
        [("REMOVAL_EVIDENCE_ARTIFACT_UNREADABLE", want)]
    );
    let sc = scratch_repo(r#"{"policy_id": "OLD_ONE", "result": "PASS"}"#);
    std::fs::write(
        sc.0.join("r/untracked.json"),
        r#"{"policy_id": "OLD_ONE", "result": "PASS"}"#,
    )
    .unwrap();
    let policy: Value = serde_json::from_str(
        r#"{"policy_id": "OLD_ONE", "status": "retired", "removal_evidence": {"status": "contract_e2e_green", "path": "r/untracked.json"}}"#,
    )
    .unwrap();
    let v = policy_audit::check_removal_eligibility(&policy, &sc.0);
    assert_eq!(
        v.iter()
            .map(|x| (x.reason_code.as_str(), x.message.as_str()))
            .collect::<Vec<_>>(),
        [("EVIDENCE_UNTRACKED", want)]
    );
}

// the key lines of --help

fn help(args: &[&str]) -> String {
    let out = Command::new("bash")
        .arg(repo().join(".claude/policies/runtime/policy_registry.sh"))
        .args(args)
        .env("POLICY_REGISTRY_BIN", env!("CARGO_BIN_EXE_policy_registry"))
        .env("COLUMNS", "80")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

/// The help names both subcommands, `--self-test` and every option of each subcommand, and no digest. The wording is
/// clap's and not fixed here.
#[test]
fn the_help_keeps_its_command_and_option_lines_and_names_no_digest() {
    let top = help(&["--help"]);
    for word in [
        "policy_registry.sh",
        "verify",
        "check-removal",
        "--self-test",
    ] {
        assert!(top.contains(word), "--help lacks {word:?}:\n{top}");
    }
    assert!(
        !top.contains("tree_sha256"),
        "the help still names the removed digest"
    );
    let verify = help(&["verify", "--help"]);
    for option in ["--registry", "--schema", "--claim-bindings", "--repo-root"] {
        assert!(
            verify.contains(option),
            "verify --help lacks {option:?}:\n{verify}"
        );
    }
    let removal = help(&["check-removal", "--help"]);
    for option in [
        "--policy-id",
        "--registry",
        "--schema",
        "--claim-bindings",
        "--repo-root",
    ] {
        assert!(
            removal.contains(option),
            "check-removal --help lacks {option:?}:\n{removal}"
        );
    }
}

/// The usage examples of both programs' help name their launchers, never a Python interpreter.
#[test]
fn the_help_examples_name_the_launchers() {
    let registry = help(&["--help"]);
    // The description is reflowed to the terminal width: compare with whitespace runs collapsed.
    let flat = registry.split_whitespace().collect::<Vec<_>>().join(" ");
    for sub in ["verify", "check-removal", "--self-test"] {
        let example = format!("bash .claude/policies/runtime/policy_registry.sh {sub}");
        assert!(
            flat.contains(&example),
            "policy_registry --help lacks {example:?}:\n{registry}"
        );
    }
    let out = Command::new("bash")
        .arg(repo().join(".claude/policies/runtime/harness_verify.sh"))
        .arg("--help")
        .env("HARNESS_VERIFY_BIN", env!("CARGO_BIN_EXE_harness_verify"))
        .env("COLUMNS", "80")
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let hv = String::from_utf8(out.stdout).unwrap();
    assert!(
        hv.contains("    bash .claude/policies/runtime/harness_verify.sh\n"),
        "{hv}"
    );
    for text in [&registry, &hv] {
        assert!(!text.contains("python3"), "{text}");
    }
}
