use agent_runtime_support::serde_json::{self, Value};
use std::path::Path;
use std::process::Command;

#[test]
fn policy_cli_reports_exit_codes_and_violation_identities() {
    let checks = Path::new(env!("CARGO_MANIFEST_DIR")).join("checks");
    let data = checks.join("data/cli");
    let mut ids: Vec<String> = std::fs::read_dir(&data).unwrap().filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    ids.sort();
    let only = std::env::var("PA_CASE").ok();
    let scratch = std::env::temp_dir().join(format!("policy-audit-cli-{}", std::process::id()));
    std::fs::create_dir_all(&scratch).unwrap();
    let mut failures = Vec::new();
    let mut ran = 0;
    for id in &ids {
        if let Some(o) = &only {
            if !id.contains(o.as_str()) {
                continue;
            }
        }
        let case = data.join(id);
        let out = scratch.join(id);
        std::fs::create_dir_all(&out).unwrap();
        let st = Command::new("bash")
            .arg(checks.join("run_case.sh"))
            .arg(&case)
            .arg(&out)
            .arg("rust")
            .env("POLICY_REGISTRY_BIN", env!("CARGO_BIN_EXE_policy_registry"))
            .env("HARNESS_VERIFY_BIN", env!("CARGO_BIN_EXE_harness_verify"))
            .status()
            .unwrap();
        assert!(st.success(), "runner failed for {id}");
        ran += 1;
        let read = |dir: &Path, name| std::fs::read_to_string(dir.join(name)).unwrap();
        let want_code = read(&case, "exit_code");
        let got_code = read(&out, "exit_code");
        assert_eq!(got_code.trim(), want_code.trim(), "{id}: exit code");
        let want_err = read(&case, "stderr");
        let got_err = read(&out, "stderr");
        if want_err.is_empty() != got_err.is_empty()
            || (id.starts_with("PA-hv-stage") && !got_err.contains("[harness_verify] BLOCKED"))
        {
            failures.push(format!("{id}: unexpected stderr {got_err:?}"));
        }
        let want = read(&case, "stdout");
        let got = read(&out, "stdout");
        let parse_report = |text: &str| {
            let json = text.split("\n[harness_verify]").next().unwrap();
            serde_json::from_str::<Value>(json)
        };
        if let Ok(expected) = parse_report(&want) {
            let result = parse_report(&got).unwrap_or_else(|e| panic!("{id}: {e}: {got}"));
            for key in ["schema_version", "exit_code", "violation_count", "result"] {
                assert_eq!(result.get(key), expected.get(key), "{id}: {key}");
            }
            if let Some(rows) = expected["violations"].as_array() {
                let identities = |rows: &[Value]| {
                    rows.iter().map(|row| {
                        (row["policy_id"].clone(), row["clause_id"].clone(), row["reason_code"].clone())
                    }).collect::<Vec<_>>()
                };
                assert_eq!(identities(result["violations"].as_array().unwrap()), identities(rows), "{id}");
            }
        } else if want.is_empty() != got.is_empty() {
            failures.push(format!("{id}: unexpected stdout {got:?}"));
        }
    }
    let _ = std::fs::remove_dir_all(&scratch);
    assert!(ran > 0);
    assert!(failures.is_empty(), "{} mismatches:\n{}", failures.len(), failures.join("\n"));
}
