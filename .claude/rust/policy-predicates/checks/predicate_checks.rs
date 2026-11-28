//! Goldens of the original Python predicates (captured by `checks/capture_goldens.sh` [retired with the originals · frozen · plan_26111717]; nothing here runs Python):
//!   * the real tree (derived from the registry, no frozen verdict is compared): every ported clause passes, the mapping
//!     equals the registry clauses that admit the predicate evidence kind, the payload says PASS / failed_count 0 /
//!     predicate_count = that clause count, and every clause that is not ported is reported as a failure (never a silent pass);
//!   * negative controls: each mutation of `checks/data/mutations.json`, applied to a copy of the tracked tree, makes
//!     the targeted clause fail with exactly the original's `<Class>: <message>` (or, for the unittest suites, fails
//!     the targeted test case with exit code 1).
//! One sequential test: the predicates read the repository root from `POLICY_PREDICATES_REPO`.
use agent_runtime_support::serde_json::{self, Value};
use policy_predicates::claims::{self, Impl};
use policy_predicates::support::TempDir;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

static REPO_ENV: Mutex<()> = Mutex::new(());

fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}
fn repo() -> PathBuf {
    crate_dir().join("../../..").canonicalize().unwrap()
}
fn load(name: &str) -> Value {
    let text = std::fs::read_to_string(crate_dir().join("checks/data").join(name)).unwrap();
    serde_json::from_str(&text).unwrap()
}
fn get<'a>(v: &'a Value, k: &str) -> &'a Value {
    v.as_object().expect("not a dict").get(k).unwrap_or_else(|| panic!("key {k}"))
}
fn s(v: &Value) -> &str {
    v.as_str().unwrap_or_else(|| panic!("not a str: {v:?}"))
}

/// A copy of the tracked tree (working-tree bytes) with the ignored Rust build outputs linked in, so the launchers
/// the ported predicates call find their binaries.
fn tracked_copy(dst: &Path) {
    let out = Command::new("git").arg("-C").arg(repo()).args(["ls-files", "-z"]).output().unwrap();
    for rel in String::from_utf8(out.stdout).unwrap().split('\0').filter(|r| !r.is_empty()) {
        let src = repo().join(rel);
        let meta = match std::fs::symlink_metadata(&src) { Ok(m) => m, Err(_) => continue };
        if !meta.is_file() {
            continue;
        }
        let d = dst.join(rel);
        std::fs::create_dir_all(d.parent().unwrap()).unwrap();
        std::fs::copy(&src, &d).unwrap();
    }
    for target in [".claude/skills/upstream-version-watch/rust/runtime/target", ".claude/skills/adversarial-benchmark/rust/target",
                   ".claude/skills/vllm-recipe-explorer/rust/runtime/target"] {
        let src = repo().join(target);
        if src.is_dir() {
            std::fs::create_dir_all(dst.join(target).parent().unwrap()).unwrap();
            std::os::unix::fs::symlink(&src, dst.join(target)).unwrap();
        }
    }
}

fn scratch(tag: &str) -> PathBuf {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    loop {
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!("pp-check-{tag}-{}-{n}", std::process::id()));
        match std::fs::create_dir(&p) {
            Ok(()) => return p,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => panic!("cannot create {}: {e}", p.display()),
        }
    }
}

fn run_clause(clause: &str) -> Option<String> {
    let e = claims::predicates().into_iter().find(|e| e.clause_id == clause).unwrap();
    match e.imp {
        Impl::Ported(f) => f().err().map(|x| format!("{}: {}", x.kind, x.message)),
        Impl::NotPorted(_) => panic!("{clause} is not ported"),
    }
}

#[test]
fn goldens() {
    let _env = REPO_ENV.lock().unwrap();
    std::env::set_var("POLICY_PREDICATES_REPO", repo());

    // ---- real tree: the contract is derived from the registry (decision 27a / Q4), not from a frozen verdict
    let entries = claims::predicates();
    let admitted = claims::registry_predicate_clause_ids().unwrap();
    let ids: std::collections::BTreeSet<String> = entries.iter().map(|e| e.clause_id.to_string()).collect();
    assert_eq!(ids, admitted, "mapping must equal the registry clauses that admit the predicate kind");
    assert_eq!(entries.len(), admitted.len());
    let ported: Vec<String> = entries.iter().filter(|e| matches!(e.imp, Impl::Ported(_))).map(|e| e.clause_id.to_string()).collect();
    let (payload, code) = claims::run_all(&ported);
    assert_eq!(code, 0, "every ported clause passes on the real tree: {payload}");
    let (full, full_code) = claims::run_all(&[]);
    let not_ported = entries.len() - ported.len();
    let derived_pass = |text: &str| {
        assert!(text.contains("\"verdict\": \"PASS\""), "{text}");
        assert!(text.contains("\"failed_count\": 0,"), "{text}");
        assert!(text.contains("\"failures\": [],"), "{text}");
        assert!(text.contains(&format!("\"predicate_count\": {},", admitted.len())), "{text}");
    };
    derived_pass(&payload);
    if not_ported == 0 {
        // Every clause is native: the full run passes the same derived facts (count = registry predicate-admitting clauses).
        assert_eq!(full_code, 0, "{full}");
        derived_pass(&full);
    } else {
        assert_eq!(full_code, 1, "not-ported clauses must fail closed");
        assert!(full.contains(&format!("\"failed_count\": {not_ported},")), "{full}");
    }
    assert_eq!(full.matches("NotPorted: ").count(), not_ported);
    for e in &entries {
        if matches!(e.imp, Impl::Ported(_)) {
            assert!(claims::direct_requires(e.name).unwrap_or(0) >= 1, "{} has no direct req", e.name);
        }
    }
    let units = load("orig_unit.json");
    for (module, cases) in [("companion_predicate", policy_predicates::companion::cases()), ("runtime_patch_predicate", policy_predicates::runtime_patch::cases())] {
        let want = get(&units, module).as_i64().unwrap();
        let bad: Vec<&str> = cases.iter().filter(|c| (c.f)().is_err()).map(|c| c.name).collect();
        assert_eq!(want, i64::from(!bad.is_empty()), "{module}: {bad:?}");
    }

    // ---- negative controls
    let muts = load("mutations.json");
    let goldens = load("negative_goldens.json");
    for m in muts.as_array().unwrap() {
        let id = s(get(m, "id"));
        let g = get(&goldens, id);
        let root = scratch(id);
        tracked_copy(&root);
        let file = root.join(s(get(m, "file")));
        let text = std::fs::read_to_string(&file).unwrap();
        let old = s(get(m, "old"));
        assert!(text.contains(old), "{id}: mutation anchor missing (re-capture the goldens)");
        std::fs::write(&file, text.replacen(old, s(get(m, "new")), 1)).unwrap();
        std::env::set_var("POLICY_PREDICATES_REPO", &root);
        if let Some(clause) = m.get("clause") {
            let got = run_clause(s(clause));
            assert_eq!(got.as_deref(), Some(s(get(g, "error"))), "{id}");
        } else {
            let unit = s(get(m, "unit"));
            let test = s(get(m, "test"));
            let cases = if unit == "companion_predicate" { policy_predicates::companion::cases() } else { policy_predicates::runtime_patch::cases() };
            let failed: Vec<&str> = cases.iter().filter(|c| (c.f)().is_err()).map(|c| c.name).collect();
            let golden_failed: Vec<&str> = get(g, "failed").as_array().unwrap().iter().map(s).collect();
            assert!(golden_failed.contains(&test), "{id}: golden must fail the targeted test");
            assert!(failed.contains(&test), "{id}: the targeted test must fail: {failed:?}");
            assert_eq!(get(g, "exit_code").as_i64(), Some(1));
        }
        std::env::set_var("POLICY_PREDICATES_REPO", repo());
        let _ = std::fs::remove_dir_all(&root);
    }
}

fn predicate_cli(root: &Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_claim_predicates"))
        .args(args)
        .env("POLICY_PREDICATES_REPO", root)
        .output()
        .unwrap()
}

fn selected_clause(root: &Path, clause: &str, expected_error: Option<&str>) {
    let output = predicate_cli(root, &["--clause", clause]);
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(output.stderr.is_empty(), "{output:?}");
    let failures = report["failures"].as_array().unwrap();
    match expected_error {
        None => {
            assert_eq!(output.status.code(), Some(0), "{report}");
            assert!(failures.is_empty(), "{report}");
        }
        Some(error) => {
            assert_eq!(output.status.code(), Some(1), "{report}");
            assert_eq!(failures.len(), 1, "{report}");
            assert_eq!(failures[0]["clause_id"], clause, "{report}");
            assert_eq!(failures[0]["error"], error, "{report}");
        }
    }
}

#[test]
fn slice12_registry_cli_and_invalid_record() {
    let _env = REPO_ENV.lock().unwrap();
    let root = repo();
    let output = Command::new("bash")
        .arg(root.join(".claude/policies/runtime/policy_registry.sh"))
        .arg("verify")
        .output()
        .unwrap();
    let audit: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(output.status.code(), Some(0), "{audit}\n{output:?}");
    assert_eq!(audit["violations"].as_array().unwrap().len(), 0, "{audit}");

    let output = predicate_cli(&root, &["--list"]);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let listed: std::collections::BTreeSet<String> = std::str::from_utf8(&output.stdout)
        .unwrap()
        .lines()
        .map(|line| {
            let row: Value = serde_json::from_str(line).unwrap();
            s(&row["clause_id"]).to_owned()
        })
        .collect();
    assert_eq!(listed, claims::registry_predicate_clause_ids().unwrap());

    let temp = TempDir::new("pp-registry-record-").unwrap();
    let registry = temp.path().join(".claude/policies/registry.yaml");
    std::fs::create_dir_all(registry.parent().unwrap()).unwrap();
    for (input, error) in [
        (r#"{"policies": [}"#, r#"JSONDecodeError: Decode { message: "Expecting value", line: 1, column: 15, position: 14 }"#),
        ("{}", "KeyError: 'policies'"),
        ("null", "TypeError: not a dict while looking up 'policies'"),
    ] {
        std::fs::write(&registry, input).unwrap();
        let output = predicate_cli(temp.path(), &["--clause", "fixture"]);
        let report: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(output.status.code(), Some(1), "{report}");
        let failures = report["failures"].as_array().unwrap();
        assert_eq!(failures.len(), 1, "{report}");
        assert_eq!(failures[0]["clause_id"], "__mapping__", "{report}");
        assert_eq!(failures[0]["error"], error, "{report}");
    }
}

#[test]
fn slice12_permission_record_preserves_field_diagnostics() {
    const CLAUSE: &str = "SUB_GIT_LOCAL_ONLY.C4";
    let root = repo();
    selected_clause(&root, CLAUSE, None);

    let temp = TempDir::new("pp-permission-record-").unwrap();
    let sub = ".claude/skills/terraforming_node/sub_node";
    std::fs::create_dir_all(temp.path().join(sub)).unwrap();
    std::fs::create_dir_all(temp.path().join(".claude/policies")).unwrap();
    for file in [".claude/policies/registry.yaml", &format!("{sub}/CLAUDE.template.md")] {
        std::fs::copy(root.join(file), temp.path().join(file)).unwrap();
    }
    let settings = temp.path().join(sub).join("settings.local.template.json");
    for (input, error) in [
        ("{", r#"JSONDecodeError: Decode { message: "Expecting property name enclosed in double quotes", line: 1, column: 2, position: 1 }"#),
        (r#"{"permissions": {"deny": []}}"#, "KeyError: 'allow'"),
        (r#"{"permissions": null}"#, "TypeError: not a dict while looking up 'allow'"),
    ] {
        std::fs::write(&settings, input).unwrap();
        selected_clause(temp.path(), CLAUSE, Some(error));
    }
}

#[test]
fn slice12_forwarding_records() {
    selected_clause(&repo(), "VARIANT_IMAGE_BUILD_VS_SERVE_PLANE.C1", None);
}

#[test]
fn slice12_bench_tool_requires_explicit_null() {
    const CLAUSE: &str = "HOST_SAFETY_LAYERED_DEFENSE.C10";
    const BENCH: &str = ".claude/skills/adversarial-benchmark/scripts";
    let real = repo();
    selected_clause(&real, CLAUSE, None);

    let temp = TempDir::new("pp-bench-tool-record-").unwrap();
    let root = temp.path();
    std::fs::create_dir_all(root.join(BENCH)).unwrap();
    std::fs::create_dir_all(root.join(".claude/policies")).unwrap();
    for file in [".claude/policies/registry.yaml", &format!("{BENCH}/run_bench.sh"), &format!("{BENCH}/sweep_bench.sh")] {
        std::fs::copy(real.join(file), root.join(file)).unwrap();
    }
    let resolver = format!("{BENCH}/resolve_bench_tool.sh");
    let launcher = policy_predicates::support::shlex_quote(&real.join(&resolver).to_string_lossy());
    let script = format!(
        r#"#!/bin/bash
out=$(bash {launcher} "$@")
status=$?
if [ "$status" = 3 ]; then
  printf '%s' "$out" | node -e 'let data = JSON.parse(require("node:fs").readFileSync(0, "utf8")); delete data.matches_record; console.log(JSON.stringify(data));'
else
  printf '%s\n' "$out"
fi
exit "$status"
"#
    );
    std::fs::write(root.join(resolver), script).unwrap();
    selected_clause(
        root,
        CLAUSE,
        Some("PredicateFailure: bench tool absent: matches_record must retain its boolean/null type"),
    );
}

#[test]
fn slice12_runtime_patch_records() {
    let _env = REPO_ENV.lock().unwrap();
    let old = std::env::var_os("POLICY_PREDICATES_REPO");
    let root = repo();
    let cases = policy_predicates::runtime_patch::cases();
    let check = |name: &str| (cases.iter().find(|case| case.name == name).unwrap().f)();
    let binding_case = "test_canonical_claim_bindings_are_production_owned";
    std::env::set_var("POLICY_PREDICATES_REPO", &root);
    let bindings = check(binding_case);
    let sidecar = check("test_validator_stamps_and_rejects_every_stale_dimension");

    let fixture = TempDir::new("pp-runtime-patch-bindings-").unwrap();
    let path = fixture.path().join(".claude/policies/claim_bindings.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, r#"{"bindings": {}}"#).unwrap();
    std::env::set_var("POLICY_PREDICATES_REPO", fixture.path());
    let missing = check(binding_case);
    match old {
        Some(path) => std::env::set_var("POLICY_PREDICATES_REPO", path),
        None => std::env::remove_var("POLICY_PREDICATES_REPO"),
    }

    assert_eq!(bindings, Ok(()));
    assert_eq!(sidecar, Ok(()));
    assert_eq!(missing, Err(policy_predicates::support::Fail::new("KeyError", "'TERRAFORM_FLAG_GATE.C4'")));
}
