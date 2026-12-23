//! Replay checks of the same-failure comparator over recorded vLLM logs.
//!
//! Fixtures (checks/data/same_failure/, provenance = recorded, copied from the main node's simlog vault):
//! - `recorded_qwen35_4b_mamba_trial02.vllm.txt` ← `docs/simlog/2026120917_1_qwen35-4b-verify/trial02_vllm.log`
//!   (vLLM 0.35.0 · Qwen3.5-4B · the Mamba cache-block refusal `max_num_seqs (256) exceeds available Mamba cache blocks`).
//! - `recorded_qwen35_4b_trial01.vllm.txt` ← `…/trial01_vllm.log` (the same campaign's earlier trial: no exception).
//!
//! The "rerun" of a recorded failure is derived in this file (provenance = derived: the recorded bytes with the run noise a
//! second run would change — glog/vLLM time stamps, pids — rewritten), never stored as if it were a second recording.

use std::path::PathBuf;
use std::process::Command;
use upstream_runtime::same_failure::{
    failure_fingerprint, judge, log_signature, read_classified, read_ledger, CONTINUE, MODEL_C,
};
use agent_runtime_support::fingerprint::StopReason;

fn data(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("checks/data/same_failure").join(name)
}

fn read(name: &str) -> String {
    String::from_utf8_lossy(&std::fs::read(data(name)).unwrap()).into_owned()
}

fn scratch(label: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("same-failure-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    root
}

/// The run noise of a second run: other clock times, other process ids.
fn rerun_of(recorded: &str) -> String {
    recorded
        .replace("08:3", "21:4")
        .replace("W1209", "W1210")
        .replace("12-09 ", "12-10 ")
        .replace("pid=1)", "pid=4071)")
        .replace(" 268 ", " 9312 ")
}

/// The real classifier over the registry of the skill (the comparator never classifies on its own).
fn classify(log: &PathBuf) -> String {
    let patterns = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../failure_patterns.yaml");
    let out = Command::new(env!("CARGO_BIN_EXE_classify_failure"))
        .args(["--log", &log.to_string_lossy(), "--patterns", &patterns.to_string_lossy()])
        .output()
        .unwrap();
    assert!(out.status.code().is_some_and(|c| c <= 2), "classifier ran: {:?}", out);
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn the_recorded_mamba_failure_has_a_stable_core_signature() {
    let log = read("recorded_qwen35_4b_mamba_trial02.vllm.txt");
    let sig = log_signature(&log, None, "").unwrap();
    assert!(sig.iter().any(|l| l.starts_with("ValueError: max_num_seqs (256) exceeds available Mamba cache blocks (68)")), "{sig:?}");
    assert!(sig.iter().any(|l| l.starts_with("RuntimeError: Engine core initialization failed")), "{sig:?}");
    assert!(sig.iter().all(|l| !l.contains("08:35")), "no time stamp survives: {sig:?}");
}

#[test]
fn replay_a_repeated_recorded_failure_stops_the_loop_and_a_different_one_continues() {
    let dir = scratch("replay");
    let first = data("recorded_qwen35_4b_mamba_trial02.vllm.txt");
    let rerun = dir.join("rerun.vllm.txt");
    std::fs::write(&rerun, rerun_of(&read("recorded_qwen35_4b_mamba_trial02.vllm.txt"))).unwrap();
    let other = data("recorded_qwen35_4b_trial01.vllm.txt");

    let c1 = read_classified(&classify(&first)).unwrap();
    let c2 = read_classified(&classify(&rerun)).unwrap();
    let c3 = read_classified(&classify(&other)).unwrap();
    assert_eq!(c1.class, c2.class, "the classifier agrees on the rerun");

    let (d1, _) = failure_fingerprint(&c1, &read("recorded_qwen35_4b_mamba_trial02.vllm.txt")).unwrap();
    let (d2, _) = failure_fingerprint(&c2, &std::fs::read_to_string(&rerun).unwrap()).unwrap();
    let (d3, _) = failure_fingerprint(&c3, &read("recorded_qwen35_4b_trial01.vllm.txt")).unwrap();
    assert_eq!(d1, d2, "time stamps and pids do not split one failure");
    assert_ne!(d1, d3, "another outcome is another fingerprint");

    // Through the command: first observation continues (or leaves by its class route), the repeat is upstream_same_failure.
    let ledger = dir.join("reconcile.jsonl");
    let run = |log: &PathBuf, report: &str, utc: &str| {
        let rp = dir.join(format!("classify-{utc}.json"));
        std::fs::write(&rp, report).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_upstream_same_failure"))
            .args([
                "--classify", &rp.to_string_lossy(),
                "--log", &log.to_string_lossy(),
                "--ledger", &ledger.to_string_lossy(),
                "--approval", "update-0.35.1-h1",
                "--utc", utc,
                "--record",
            ])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
        agent_runtime_support::serde_json::from_slice::<agent_runtime_support::serde_json::Value>(&out.stdout).unwrap()
    };
    let r1 = run(&first, &classify(&first), "2026-12-09T08:40:00Z");
    assert_eq!(r1["stop_reason"], agent_runtime_support::serde_json::Value::Null);
    let r3 = run(&other, &classify(&other), "2026-12-09T08:41:00Z");
    assert_eq!(r3["stop_reason"], agent_runtime_support::serde_json::Value::Null, "a different failure does not stop the loop");
    let r2 = run(&rerun, &classify(&rerun), "2026-12-09T08:42:00Z");
    assert_eq!(r2["stop_reason"], StopReason::UpstreamSameFailure.as_str());
    assert_eq!(r2["loop_decision"], MODEL_C);
    assert_eq!(r2["first_seen_line"], 0);

    // append-only: three lines, the first two unchanged after the third run
    let lines = read_ledger(&std::fs::read_to_string(&ledger).unwrap()).unwrap();
    assert_eq!(lines.len(), 3);
    assert_eq!(lines[0]["utc"], "2026-12-09T08:40:00Z");
    assert_eq!(lines[0]["provenance"], "measured");
}

#[test]
fn a_requirements_fixable_first_failure_continues_the_loop() {
    let ledger = Vec::new();
    let j = judge(&ledger, "update-x", "fp1:abc", "requirements-fixable");
    assert_eq!(j.loop_decision, CONTINUE);
    assert_eq!(j.stop_reason, None);
}

#[test]
fn a_broken_ledger_is_refused_not_rewritten() {
    let dir = scratch("broken");
    let ledger = dir.join("l.jsonl");
    std::fs::write(&ledger, "{\"approval\":\"a\"}\nnot json\n").unwrap();
    let rp = dir.join("c.json");
    std::fs::write(&rp, "{\"class\":\"unknown\",\"evidence\":\"x\"}").unwrap();
    let log = data("recorded_qwen35_4b_trial01.vllm.txt");
    let out = Command::new(env!("CARGO_BIN_EXE_upstream_same_failure"))
        .args(["--classify", &rp.to_string_lossy(), "--log", &log.to_string_lossy(), "--ledger",
            &ledger.to_string_lossy(), "--approval", "a", "--utc", "u", "--record"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(std::fs::read_to_string(&ledger).unwrap(), "{\"approval\":\"a\"}\nnot json\n");
}
