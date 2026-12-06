//! Native CLI contracts on small repositories with one tripwire condition each.
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;

fn checks() -> PathBuf {
    PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/checks"))
}

fn bin(name: &str) -> &'static str {
    match name {
        "runtime_selftest" => env!("CARGO_BIN_EXE_runtime_selftest"),
        "antipattern_scan" => env!("CARGO_BIN_EXE_antipattern_scan"),
        "constitution_lint" => env!("CARGO_BIN_EXE_constitution_lint"),
        other => panic!("unknown program {other}"),
    }
}

fn fixtures(args: &[&str]) -> String {
    let out = Command::new("bash")
        .arg(checks().join("fixtures.sh"))
        .args(args)
        .output()
        .expect("bash");
    assert!(
        out.status.success(),
        "fixtures.sh {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

fn scratch(case: &str) -> PathBuf {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    loop {
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!(
            "policy-selftest-cli-{case}-{}-{n}",
            std::process::id()
        ));
        if !p.exists() {
            return p;
        }
    }
}

fn run_case(case: &str, code: i32, channel: &str, marker: &str) {
    let base = scratch(case);
    std::fs::create_dir_all(&base).unwrap();
    let root = base.join("r");
    fixtures(&["build", case, root.to_str().unwrap()]);
    let argv = fixtures(&["argv", case]);
    let mut words = argv.split_whitespace();
    let prog = words.next().unwrap();
    let rest: Vec<&str> = words.collect();
    let real = std::fs::canonicalize(&root).unwrap();
    let out = Command::new(bin(prog))
        .arg0(
            real.join(".claude/policies/runtime")
                .join(format!("{prog}.sh")),
        )
        .args(&rest)
        .current_dir(&real)
        .env_remove("GIT_DIR")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_WORK_TREE")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(code), "{case}: {stdout}\n{stderr}");
    match channel {
        "stdout" => assert!(
            stdout.contains(marker) && stderr.is_empty(),
            "{case}: {stdout}\n{stderr}"
        ),
        "stderr" => assert!(
            stderr.contains(marker) && stdout.is_empty(),
            "{case}: {stdout}\n{stderr}"
        ),
        _ => assert!(
            stdout.is_empty() && stderr.is_empty(),
            "{case}: {stdout}\n{stderr}"
        ),
    }
    if case == "ap-inventory" {
        let inventory = std::fs::read_to_string(real.join("inv.jsonl")).unwrap();
        let rows: Vec<agent_runtime_support::serde_json::Value> = inventory
            .lines()
            .map(|line| agent_runtime_support::serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(rows.len(), 3);
        assert!(rows.iter().all(|row| {
            row["file"] == ".claude/skills/x/scripts/inv.sh" && row["disposition"] == "review"
        }));
        assert!(rows.iter().any(|row| {
            row["line"] == 1 && row["cat"] == "DEFAULT_FALLBACK" && row["value"] == 4096
        }));
        for kind in ["image", "version"] {
            assert!(rows.iter().any(|row| {
                row["line"] == 3 && row["cat"] == "HARDCODE_STR" && row["sub"] == kind
            }));
        }
    }
    std::fs::remove_dir_all(&base).unwrap();
}

#[test]
fn native_cli_cases() {
    let cases = [
        ("tw-pass", 0, "stderr", "[tripwire] PASS"),
        ("tw-noncanon", 0, "stderr", "SKIPPED (non-canonical repo"),
        (
            "tw-bak-file",
            1,
            "stderr",
            "backup artifact in working tree",
        ),
        ("tw-stray-branch", 1, "stderr", "refs/heads must be allowed"),
        ("tw-bad-tag", 1, "stderr", "tags must all be under 'hint/'"),
        (
            "tw-gitignore",
            1,
            "stderr",
            ".gitignore must not hide backup",
        ),
        ("tw-digest", 1, "stderr", "tracked data re-states a digest"),
        ("tw-retired-prose", 1, "stderr", "retired hash mechanism"),
        ("tw-dup-cert", 1, "stderr", "same measurement tracked"),
        ("tw-unkeyed-cert", 1, "stderr", "cannot be keyed"),
        ("tw-pii", 1, "stderr", "operator PII"),
        ("tw-revived", 1, "stderr", "REVIVED G-A2-grade-table"),
        ("tw-surface", 1, "stderr", "SURFACE"),
        ("tw-root-stray", 1, "stderr", "tracked root entries absent"),
        ("tw-tombstone", 1, "stderr", "retired root locations"),
        ("tw-topology-header", 1, "stderr", "LAYER_HEADER_MISMATCH"),
        ("tw-vocabulary", 1, "stderr", "토폴로지 전용 어휘"),
        ("tw-sync-literal", 1, "stderr", ":(exclude)*.topology.md"),
        ("tw-skill-edge", 1, "stderr", "base_to_skill_edges"),
        ("tw-router-anchor", 1, "stderr", "dangling references"),
        ("tw-literal-binding", 0, "stderr", "[tripwire] PASS"),
        ("tw-literal-binding-rs", 1, "stderr", "결속 리터럴 부재"),
        ("tw-ledger-reasonless", 1, "stderr", "phase/reason"),
        ("cl-text", 0, "stdout", "[constitution_lint]"),
        ("cl-json", 0, "stdout", "\"verdict\": \"INFO\""),
        ("cl-noclaude", 2, "stderr", "CLAUDE.md"),
        ("cl-findings-text", 0, "stdout", "[constitution_lint]"),
        ("cl-findings-json", 0, "stdout", "\"duplicate_sentences\""),
        (
            "ap-tripwire-staged",
            3,
            "stderr",
            "REVIVED G-B6-ready-max-default",
        ),
        ("ap-inventory", 0, "stdout", "inv.jsonl"),
        ("arg-ap-help", 0, "stdout", "antipattern_scan.sh"),
        ("arg-ap-unknown", 2, "stderr", "antipattern_scan.sh"),
        ("arg-ap-novalue", 2, "stderr", "--root"),
        ("arg-ap-explicit", 2, "stderr", "--tripwire"),
        ("arg-ap-prefix", 2, "stderr", "Usage:"),
        ("arg-ap-noaction", 2, "stdout", "antipattern_scan.sh"),
        ("arg-cl-help", 0, "stdout", "constitution_lint.sh"),
        ("arg-cl-choice", 2, "stderr", "--format"),
        ("arg-cl-ambiguous", 2, "stderr", "Usage:"),
        ("arg-rs-help", 0, "stdout", "runtime_selftest.sh"),
        ("arg-rs-unknown", 2, "stderr", "runtime_selftest.sh"),
    ];
    let listed = fixtures(&["list"]);
    assert_eq!(
        listed.lines().collect::<Vec<_>>(),
        cases.iter().map(|case| case.0).collect::<Vec<_>>()
    );
    for (case, code, channel, marker) in cases {
        run_case(case, code, channel, marker);
    }
}
