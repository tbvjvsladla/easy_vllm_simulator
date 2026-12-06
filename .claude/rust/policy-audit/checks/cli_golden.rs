use agent_runtime_support::serde_json::{self, Value};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn run_case(checks: &Path, scratch: &Path, case: &str) -> (i32, String, String) {
    let out = scratch.join(case);
    std::fs::create_dir_all(&out).unwrap();
    let status = Command::new("bash")
        .arg(checks.join("run_case.sh"))
        .arg(checks.join("data/cli").join(case))
        .arg(&out)
        .arg("rust")
        .env("POLICY_REGISTRY_BIN", env!("CARGO_BIN_EXE_policy_registry"))
        .env("HARNESS_VERIFY_BIN", env!("CARGO_BIN_EXE_harness_verify"))
        .status()
        .unwrap();
    assert!(status.success(), "{case}: fixture runner failed");
    let read = |name| std::fs::read_to_string(out.join(name)).unwrap();
    (
        read("exit_code").trim().parse().unwrap(),
        read("stdout"),
        read("stderr"),
    )
}

#[test]
fn policy_cli_reports_exit_codes_and_violation_identities() {
    let checks = Path::new(env!("CARGO_MANIFEST_DIR")).join("checks");
    let scratch =
        Scratch(std::env::temp_dir().join(format!("policy-audit-cli-{}", std::process::id())));
    std::fs::create_dir(&scratch.0).unwrap();
    let cases: &[(&[&str], i32, &[&str])] = &[
        (
            &["PA-arch-approval"],
            1,
            &[
                "ARCH_VARIANT_APPROVAL_GROUNDING_MISSING",
                "ARCH_VARIANT_APPROVAL_IDENTITY_MISSING",
                "ARCH_VARIANT_ARTIFACT_BINDING_MISMATCH",
            ],
        ),
        (
            &["PA-arch-candidate-ev"],
            1,
            &[
                "ARCH_VARIANT_CANDIDATE_EVIDENCE_INVALID",
                "ARCH_VARIANT_CANDIDATE_PREPROMOTED",
            ],
        ),
        (
            &["PA-arch-collision"],
            1,
            &["ARCH_VARIANT_IMAGE_TAG_COLLISION"],
        ),
        (
            &["PA-arch-compose", "PA-arch-smoke"],
            1,
            &["ARCH_VARIANT_PORT_SELECTOR_NOT_CLUSTER_WIDE"],
        ),
        (
            &["PA-arch-fork"],
            1,
            &[
                "ARCH_VARIANT_FIELD_MISSING",
                "ARCH_VARIANT_FORK_TRACK_NOT_FORK",
                "ARCH_VARIANT_PORT_MANIFEST_INVALID",
                "ARCH_VARIANT_REF_NOT_SHA",
            ],
        ),
        (&["PA-arch-ledger-bad"], 1, &["ARCH_VARIANT_LEDGER_INVALID"]),
        (
            &["PA-arch-ledger-shape"],
            1,
            &[
                "ARCH_VARIANT_ENTRY_INVALID",
                "ARCH_VARIANT_LEDGER_SHAPE_INVALID",
                "ARCH_VARIANT_METADATA_KEY_INVALID",
            ],
        ),
        (
            &["PA-arch-noslave"],
            1,
            &[
                "ARCH_VARIANT_PORT_SELECTOR_WIRING_UNREADABLE",
                "EVIDENCE_MISSING_FILE",
            ],
        ),
        (
            &["PA-arch-nosmoke"],
            1,
            &[
                "ARCH_VARIANT_PORT_SELECTOR_WIRING_UNREADABLE",
                "EVIDENCE_ASSERTION_ID_NOT_FOUND",
            ],
        ),
        (
            &["PA-arch-noworkflow"],
            1,
            &["ARCH_VARIANT_PROCEDURE_UNREADABLE", "EVIDENCE_MISSING_FILE"],
        ),
        (
            &["PA-arch-portmanifest"],
            1,
            &["ARCH_VARIANT_PORT_MANIFEST_INVALID"],
        ),
        (
            &["PA-arch-procedure"],
            1,
            &[
                "ARCH_VARIANT_LADDER_ORDER_MISSING",
                "ARCH_VARIANT_PROMOTION_GUARDS_MISSING",
            ],
        ),
        (
            &["PA-arch-promote"],
            1,
            &[
                "ARCH_VARIANT_ARTIFACT_POINTER_INVALID",
                "ARCH_VARIANT_REGRESSION_EVIDENCE_MISSING",
            ],
        ),
        (
            &["PA-arch-selector0"],
            1,
            &[
                "ARCH_VARIANT_PORT_SELECTORS_INVALID",
                "ARCH_VARIANT_PORT_SELECTOR_NOT_ENABLING",
            ],
        ),
        (
            &["PA-arch-status"],
            1,
            &[
                "ARCH_VARIANT_ACTIVE_NOT_VALIDATED",
                "ARCH_VARIANT_REGRESSION_EVIDENCE_MISSING",
                "ARCH_VARIANT_STATUS_INVALID",
            ],
        ),
        (
            &["PA-cb-dedicated-absent-fn"],
            1,
            &["EVIDENCE_ASSERTION_ID_NOT_FOUND"],
        ),
        (
            &["PA-cb-dedicated-legacy-py"],
            1,
            &[
                "CLAIM_BINDING_MISSING_DEDICATED_PREDICATE",
                "EVIDENCE_ASSERTION_KIND_UNSUPPORTED",
            ],
        ),
        (
            &[
                "PA-cb-dedicated-nested",
                "PA-cb-dedicated-wrong-id",
                "PA-cb-nodedicated",
            ],
            1,
            &["CLAIM_BINDING_MISSING_DEDICATED_PREDICATE"],
        ),
        (
            &[
                "PA-cb-dedicated-rust",
                "PA-real-now",
                "PA-rm-badfields",
                "PA-syn-ok",
            ],
            0,
            &[],
        ),
        (
            &["PA-cb-empty", "PA-cb-truever"],
            1,
            &["CLAIM_BINDINGS_INCOMPLETE"],
        ),
        (
            &["PA-cb-malformed"],
            1,
            &["CLAIM_BINDINGS_INVALID", "CLAIM_BINDING_MISMATCH"],
        ),
        (
            &["PA-cb-mismatch", "PA-cb-real-drop"],
            1,
            &["CLAIM_BINDINGS_INCOMPLETE", "CLAIM_BINDING_MISMATCH"],
        ),
        (&["PA-cb-version"], 1, &["CLAIM_BINDINGS_INVALID"]),
        (
            &["PA-hv-stage1-block", "PA-rm-lifecycle"],
            1,
            &["LAZY_REMOVE_WHEN"],
        ),
        (
            &["PA-hv-stage1-cb", "PA-in-cb-missing"],
            2,
            &["CLAIM_BINDINGS_LOAD_ERROR"],
        ),
        (
            &[
                "PA-hv-stage1-missing",
                "PA-in-reg-dir",
                "PA-in-reg-missing",
                "PA-use-verify-noasof",
            ],
            2,
            &["REGISTRY_LOAD_ERROR"],
        ),
        (
            &[
                "PA-in-asof-bad",
                "PA-in-asof-compact",
                "PA-in-asof-week",
                "PA-in-asof-word",
                "PA-real-early",
                "PA-real-late",
                "PA-use-abbrev",
                "PA-use-ambiguous",
                "PA-use-asof-novalue",
                "PA-use-dashdash",
                "PA-use-eq",
                "PA-use-extra",
                "PA-use-none",
                "PA-use-removal-asof",
                "PA-use-removal-missing",
                "PA-use-selftest-after-sub",
                "PA-use-sub-unknown-flag",
                "PA-use-unknown-flag",
                "PA-use-unknown-sub",
            ],
            2,
            &["CLI_USAGE_ERROR"],
        ),
        (&["PA-in-reg-array"], 2, &["REGISTRY_ROOT_NOT_OBJECT"]),
        (
            &["PA-in-reg-badjson", "PA-in-reg-bom", "PA-in-reg-empty"],
            2,
            &["REGISTRY_INVALID_JSON"],
        ),
        (&["PA-in-reg-utf8"], 2, &["REGISTRY_INVALID_UTF8"]),
        (&["PA-in-schema-empty"], 2, &["SCHEMA_META_EMPTY_ROOT"]),
        (
            &["PA-in-schema-enum"],
            2,
            &["SCHEMA:SCHEMA_ENUM_VIOLATION:policies[0].status"],
        ),
        (
            &["PA-in-schema-meta"],
            2,
            &[
                "SCHEMA_META_BAD_ADDITIONAL_PROPERTIES",
                "SCHEMA_META_BAD_ALLOF",
                "SCHEMA_META_BAD_DEFINITIONS",
                "SCHEMA_META_BAD_ENUM",
                "SCHEMA_META_BAD_NUMERIC_KEYWORD",
                "SCHEMA_META_BAD_REF",
                "SCHEMA_META_BAD_REQUIRED",
                "SCHEMA_META_BAD_TYPE_KEYWORD",
                "SCHEMA_META_NOT_OBJECT",
                "SCHEMA_META_UNSUPPORTED_KEYWORD",
                "SCHEMA_META_UNSUPPORTED_TYPE_VALUE",
            ],
        ),
        (
            &["PA-in-schema-required"],
            2,
            &["SCHEMA:SCHEMA_MISSING_REQUIRED_KEY:policies[0].owner"],
        ),
        (&["PA-real-evidence-drift"], 1, &["EVIDENCE_MISSING_FILE"]),
        (
            &["PA-real-removal", "PA-rm-candidate", "PA-rm-notgreen"],
            1,
            &["REMOVAL_NOT_ELIGIBLE"],
        ),
        (
            &["PA-rm-badjson"],
            1,
            &["REMOVAL_EVIDENCE_ARTIFACT_UNREADABLE"],
        ),
        (
            &["PA-rm-mismatch"],
            1,
            &[
                "REMOVAL_EVIDENCE_POLICY_ID_MISMATCH",
                "REMOVAL_EVIDENCE_RESULT_NOT_PASS",
            ],
        ),
        (&["PA-rm-unknown"], 2, &["UNKNOWN_POLICY_ID"]),
        (&["PA-rm-untracked"], 1, &["EVIDENCE_UNTRACKED"]),
        (
            &["PA-syn-evidence"],
            1,
            &[
                "CLAUSE_LACKS_EXECUTABLE_EVIDENCE",
                "CLAUSE_WITHOUT_EVIDENCE",
                "EVIDENCE_DANGLING_CLAUSE_REF",
                "EVIDENCE_EMPTY",
                "EVIDENCE_MISSING_FILE",
                "EVIDENCE_PATH_CONTAINS_SYMLINK",
                "EVIDENCE_PATH_ESCAPES_REPO",
                "EVIDENCE_UNTRACKED",
            ],
        ),
        (
            &["PA-syn-fixture-gitless"],
            1,
            &["EVIDENCE_GIT_UNAVAILABLE", "LAZY_REMOVE_WHEN"],
        ),
        (
            &["PA-syn-ids"],
            1,
            &[
                "EVIDENCE_ASSERTION_ID_NOT_FOUND",
                "EVIDENCE_ASSERTION_KIND_UNSUPPORTED",
            ],
        ),
        (
            &["PA-syn-lifecycle"],
            1,
            &[
                "BAD_CLAUSE_ID_PATTERN",
                "BAD_POLICY_ID_PATTERN",
                "CLAIM_BINDINGS_INCOMPLETE",
                "CLAUSE_ID_POLICY_MISMATCH",
                "DANGLING_SUPERSEDE",
                "DUPLICATE_POLICY_ID",
                "LAZY_REMOVE_WHEN",
                "PROVENANCE_VIOLATION",
                "RETIRED_WITHOUT_REASON",
                "RETIREMENT_METADATA_ON_LIVE_POLICY",
                "SUPERSEDE_CYCLE",
            ],
        ),
        (&["PA-syn-nogit"], 1, &["EVIDENCE_GIT_UNAVAILABLE"]),
    ];
    let mut exercised = BTreeSet::new();
    for &(names, expected_exit, reasons) in cases {
        for &case in names {
            assert!(exercised.insert(case), "duplicate fixture {case}");
            let (exit, stdout, stderr) = run_case(&checks, &scratch.0, case);
            assert_eq!(exit, expected_exit, "{case}: {stdout}\n{stderr}");
            let json = if case.starts_with("PA-hv-stage1-") {
                assert!(stderr.contains(&format!(
                    "[harness_verify] BLOCKED: policy audit exited {exit}"
                )));
                let (json, stages) = stdout.split_once("\n[harness_verify]").unwrap();
                assert!(stages.contains("stage 1/3") && !stages.contains("stage 2/3"));
                json
            } else {
                assert!(stderr.is_empty(), "{case}: {stderr}");
                stdout.as_str()
            };
            let report: Value = serde_json::from_str(json)
                .unwrap_or_else(|error| panic!("{case}: {error}: {json}"));
            assert_eq!(report["exit_code"], exit, "{case}: {json}");
            let violations = report["violations"].as_array().unwrap();
            assert_eq!(
                report["violation_count"],
                violations.len(),
                "{case}: {json}"
            );
            let observed: BTreeSet<_> = violations
                .iter()
                .map(|row| {
                    let code = row["reason_code"].as_str().unwrap();
                    assert!(row["message"].is_string(), "{case}: {row}");
                    code
                })
                .collect();
            assert_eq!(
                observed,
                reasons.iter().copied().collect(),
                "{case}: {json}"
            );
        }
    }

    for case in ["PA-hv-bad-asof", "PA-hv-bad-asof-shape"] {
        exercised.insert(case);
        let (exit, stdout, stderr) = run_case(&checks, &scratch.0, case);
        assert_eq!(exit, 2, "{case}: {stderr}");
        assert!(stdout.is_empty(), "{case}: {stdout}");
        assert!(stderr.contains("--as-of") && stderr.contains("Usage: harness_verify.sh"));
    }
    exercised.insert("PA-selftest");
    let (exit, stdout, stderr) = run_case(&checks, &scratch.0, "PA-selftest");
    assert_eq!(exit, 0, "{stdout}\n{stderr}");
    assert!(stdout.contains("[policy_registry] --self-test PASS"));
    assert!(stderr.is_empty(), "{stderr}");

    let available: BTreeSet<_> = std::fs::read_dir(checks.join("data/cli"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(
        available,
        exercised.into_iter().map(str::to_owned).collect()
    );
}
