//! Dev-only fault injection for the live (b)/(c) stages of plan_26120919 §5.
//!
//! Every line this crate writes carries `provenance: injected` and `writer: campaign_inject`, so a reader can always tell an
//! injected event from a measured or recorded one (결정론 규율: 모의는 금지가 아니라 실측인 척이 금지다). It has no launcher and
//! no operational source names it (`checks/isolation_checks.rs` proves that). The injections:
//!
//! - `replay-line` — copy one line of an upstream same-failure ledger (the same fingerprint again: an oscillation `A,B,A`
//!   or a plain repeat), so the next real judgement of the comparator meets a repeat.
//! - `stale-report` — a task report echoing the cell's *previous* dispatch (a replayed old report) for a stub runner to
//!   return; the relay must record it `stale_report` and exclude it.
//! - `harness-deficit` — an open `harness_deficit` checkpoint on a cell's identity ledger (the blocking edge then holds the
//!   cell and its declared downstream cells).
//! - `lite-server-failed` — a copy of a real lite raw turned into a lite ② `server_failed` verdict, for the cell-state writer
//!   (`campaign_init --cell-set --lite-raw`) to record the served input as refused. The explorer reads only that record across
//!   runs besides its cell trial ledger: the next convergence on the same served input is the same failure fingerprint
//!   (`fingerprint_recurrence`).
//! - `copy-trial-line` — an earlier trial line (its knobs and result class) onto a cell trial ledger
//!   (`campaigns/<id>/cells/<cell>/trial_ledger.jsonl`), which a bound `simulate` reads at start: the same decision
//!   fingerprint comes back before the first load and the run stops with `fingerprint_recurrence` (plan §5 진동).

use agent_runtime_support::fingerprint::{canonical, StopReason};
use agent_runtime_support::serde_json::{self, json, Value};
use std::io::Write;
use std::path::Path;

pub const PROVENANCE: &str = "injected";
pub const WRITER: &str = "campaign_inject";

fn read_lines(path: &Path) -> Result<Vec<Value>, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .enumerate()
        .map(|(i, l)| serde_json::from_str::<Value>(l).map_err(|e| format!("{}:{} {e}", path.display(), i + 1)))
        .collect()
}

fn append(path: &Path, line: &Value) -> Result<(), String> {
    let text = serde_json::to_string(&canonical(line)).map_err(|e| e.to_string())?;
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    f.write_all((text + "\n").as_bytes()).map_err(|e| e.to_string())?;
    f.sync_all().map_err(|e| e.to_string())
}

fn mark(mut v: Value, utc: &str, source: &str) -> Value {
    v["provenance"] = json!(PROVENANCE);
    v["writer"] = json!(WRITER);
    v["utc"] = json!(utc);
    v["injected_from"] = json!(source);
    v
}

/// Copy line `index` (0-based) of a same-failure ledger to its end, marked injected.
pub fn replay_line(ledger: &Path, index: usize, utc: &str) -> Result<Value, String> {
    let lines = read_lines(ledger)?;
    let src = lines.get(index).ok_or(format!("{} 에 {index}번 줄이 없다", ledger.display()))?;
    let line = mark(src.clone(), utc, &format!("{}#{index}", ledger.display()));
    append(ledger, &line)?;
    Ok(line)
}

/// Copy line `index` (0-based) of an explorer trial ledger (a run vault `trial_ledger.jsonl` or another cell's) onto a cell
/// trial ledger, marked injected: the earlier fingerprint again, so the next real `simulate` of that cell meets it before its
/// first load. `run_id` names the run the line came from (default: the source ledger's directory name), so a reader can find
/// the line's predecessor in the same run; the knobs and the result class are copied as they are (the reader recomputes the
/// decision fingerprint from them when the line carries none).
pub fn copy_trial_line(from: &Path, index: usize, to: &Path, run_id: Option<&str>, utc: &str) -> Result<Value, String> {
    let lines = read_lines(from)?;
    let src = lines.get(index).ok_or(format!("{} 에 {index}번 줄이 없다", from.display()))?;
    if !src.get("knobs").is_some_and(Value::is_object) || src.get("trial").and_then(Value::as_i64).is_none() {
        return Err(format!("{}#{index} 는 트라이얼 줄(knobs·trial)이 아니다", from.display()));
    }
    let mut line = mark(src.clone(), utc, &format!("{}#{index}", from.display()));
    if line.get("run_id").is_none() {
        let dir = from.parent().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned());
        line["run_id"] = json!(run_id.map(str::to_string).or(dir));
    } else if let Some(r) = run_id {
        line["run_id"] = json!(r);
    }
    append(to, &line)?;
    Ok(line)
}

/// A task report echoing the previous dispatch of a cell's identity ledger (`dispatch - 1`).
pub fn stale_report(identity_ledger: &Path, task_digest: &str) -> Result<Value, String> {
    let lines = read_lines(identity_ledger)?;
    let dispatches: Vec<&Value> = lines.iter().filter(|l| l["event"] == "dispatch").collect();
    let [.., prev, _current] = dispatches[..] else {
        return Err("직전 dispatch 가 없다 — stale 로 되돌릴 인계가 둘 이상 필요하다".into());
    };
    let cell = prev["cell_id"].as_str().unwrap_or_default();
    Ok(json!({
        "task_id": format!("injected-stale-{cell}"),
        "context_id": "injected",
        "turn": 1,
        "phase": "injected",
        "status": "completed",
        "self_verification": {"passed": true, "evidence": "campaign_inject stale-report (provenance=injected)"},
        "node_id": "injected",
        "task_digest_echo": task_digest,
        "cell_identity": {"cell": cell, "attempt": prev["attempt"], "dispatch": prev["dispatch"]},
    }))
}

/// The sidecar that says where an injected report came from (the report itself must stay schema-shaped).
pub fn provenance_sidecar(source: &Path, utc: &str) -> Value {
    json!({"provenance": PROVENANCE, "writer": WRITER, "utc": utc, "injected_from": source.display().to_string(),
        "kind": "stale-report"})
}

/// A real lite raw (`lite_raw_<config>.json`) re-marked as a lite ② `server_failed` verdict. `measured_utc` becomes the
/// injection time so the writer sees a new event (its key), and the original measurement time stays under `injected_from`.
pub fn lite_server_failed(raw: &Path, utc: &str) -> Result<Value, String> {
    let text = std::fs::read_to_string(raw).map_err(|e| format!("{}: {e}", raw.display()))?;
    let src: Value = serde_json::from_str(&text).map_err(|e| format!("{}: {e}", raw.display()))?;
    if !src.is_object() {
        return Err(format!("{} 는 lite raw 객체가 아니다", raw.display()));
    }
    let original = src.get("measured_utc").cloned().unwrap_or(Value::Null);
    let mut v = mark(src, utc, &raw.display().to_string());
    v["lite_verdict"] = json!("server_failed");
    v["measured_utc"] = json!(utc);
    v["injected_original_measured_utc"] = original;
    Ok(v)
}

/// An open harness-deficit checkpoint on a cell identity ledger.
pub fn harness_deficit(identity_ledger: &Path, cell: &str, source: &str, utc: &str) -> Result<Value, String> {
    let line = mark(
        json!({"event": "checkpoint", "identity_v": 1, "cell_id": cell,
            "stop_reason": StopReason::HarnessDeficit.as_str(), "source": source}),
        utc,
        source,
    );
    append(identity_ledger, &line)?;
    Ok(line)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(label: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("campaign-inject-{label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn a_replayed_line_is_the_same_fingerprint_marked_injected() {
        let d = dir("replay");
        let l = d.join("r.jsonl");
        std::fs::write(&l, "{\"approval\":\"a\",\"fingerprint\":\"fp1:x\",\"provenance\":\"measured\"}\n{\"approval\":\"a\",\"fingerprint\":\"fp1:y\"}\n").unwrap();
        let line = replay_line(&l, 0, "2026-12-09T00:00:00Z").unwrap();
        assert_eq!(line["fingerprint"], "fp1:x");
        assert_eq!(line["provenance"], PROVENANCE);
        let all = read_lines(&l).unwrap();
        assert_eq!(all.len(), 3);
        assert_eq!(all[0]["provenance"], "measured", "the source line is unchanged");
        assert!(replay_line(&l, 9, "u").is_err());
    }

    #[test]
    fn a_copied_trial_line_keeps_its_knobs_and_class_and_names_its_run() {
        let d = dir("copy");
        let from = d.join("run-a").join("trial_ledger.jsonl");
        std::fs::create_dir_all(from.parent().unwrap()).unwrap();
        std::fs::write(&from, "{\"trial\":1,\"knobs\":{\"kv_blocks\":null},\"failure_class\":\"vram_oom\"}\n{\"x\":1}\n").unwrap();
        let to = d.join("cell_trial_ledger.jsonl");
        let line = copy_trial_line(&from, 0, &to, None, "U").unwrap();
        assert_eq!(line["provenance"], PROVENANCE);
        assert_eq!(line["run_id"], "run-a");
        assert_eq!(line["failure_class"], "vram_oom");
        assert_eq!(read_lines(&to).unwrap().len(), 1);
        assert!(copy_trial_line(&from, 1, &to, None, "U").is_err(), "only a trial line");
    }

    #[test]
    fn a_stale_report_echoes_the_previous_dispatch() {
        let d = dir("stale");
        let l = d.join("identity.jsonl");
        std::fs::write(&l, "{\"event\":\"dispatch\",\"cell_id\":\"c1\",\"attempt\":0,\"dispatch\":1}\n{\"event\":\"dispatch\",\"cell_id\":\"c1\",\"attempt\":0,\"dispatch\":2}\n").unwrap();
        let r = stale_report(&l, "d").unwrap();
        assert_eq!(r["cell_identity"]["dispatch"], 1);
        std::fs::write(&l, "{\"event\":\"dispatch\",\"cell_id\":\"c1\",\"attempt\":0,\"dispatch\":1}\n").unwrap();
        assert!(stale_report(&l, "d").is_err(), "one dispatch has no previous one");
    }

    #[test]
    fn a_lite_server_failed_raw_is_a_new_event_marked_injected() {
        let d = dir("lite");
        let raw = d.join("lite_raw_m.json");
        // a passing lite raw (the verdict word comes from the owner's enum, not a literal here)
        let pass = agent_runtime_support::serde_json::to_string(&json!({"measured_utc": "2026-12-09T07:00:00Z", "config_name": "m"}))
            .unwrap()
            .replacen('{', &format!("{{\"lite_verdict\":{:?},", "PASS"), 1);
        std::fs::write(&raw, pass).unwrap();
        let v = lite_server_failed(&raw, "2026-12-09T14:00:00Z").unwrap();
        assert_eq!(v["lite_verdict"], "server_failed");
        assert_eq!(v["measured_utc"], "2026-12-09T14:00:00Z");
        assert_eq!(v["injected_original_measured_utc"], "2026-12-09T07:00:00Z");
        assert_eq!(v["provenance"], PROVENANCE);
        assert_eq!(v["config_name"], "m");
        std::fs::write(&raw, "[1]").unwrap();
        assert!(lite_server_failed(&raw, "u").is_err());
    }

    #[test]
    fn a_harness_deficit_is_an_open_checkpoint_marked_injected() {
        let d = dir("deficit");
        let l = d.join("identity.jsonl");
        let line = harness_deficit(&l, "c1", "live-(c)", "2026-12-09T00:00:00Z").unwrap();
        assert_eq!(line["event"], "checkpoint");
        assert_eq!(line["stop_reason"], "harness_deficit");
        assert_eq!(line["provenance"], PROVENANCE);
    }
}
