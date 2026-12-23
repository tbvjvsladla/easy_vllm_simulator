//! The same-failure comparator of the reconciliation loop (plan_26120919 §2 upstream · D 갈래).
//!
//! Inside one human "업데이트" approval the requirements-fixable loop (adjust → rebuild → smoke) runs on its own. It does not
//! stop on a count: it stops when a failure **repeats**. A failure is identified by its fingerprint, built through the one
//! common fingerprint principle (`agent_runtime_support::fingerprint`): the computed inputs are the classifier's matched
//! signature and the core log signature, the previous result class is the classifier's reason (`class`). Two runs of the
//! same failure differ in timestamps, process ids, memory addresses and the directories of the paths they print; the core
//! log signature normalizes exactly those away (deterministic regular-expression rewrites, no model inference), so equal
//! failures meet and different failures stay apart.
//!
//! The ledger is append-only JSON lines (one per observed failure). The comparator never rewrites it. A fingerprint already
//! present under the same approval is `upstream_same_failure` (StopReason) → Model-C (HITL ③ stays a person). Anything else
//! continues the loop and is appended. No wall clock is read; the time stamp of a line is an input (`--utc`).

use agent_runtime_support::fingerprint::{self, Spec, StopReason};
use agent_runtime_support::serde_json::{self, json, Map, Value};
use fancy_regex::Regex;
use std::sync::OnceLock;

/// The fingerprint declaration of the upstream reconciliation loop.
pub const SPEC: Spec = Spec {
    owner: "upstream-version-watch",
    fields: &["matched_signature", "log_signature"],
    excluded: &[],
};

/// `loop_decision` values: keep reconciling, or hand the failure to Model-C.
pub const CONTINUE: &str = "continue_reconcile";
pub const MODEL_C: &str = "model_c";

/// The class the autonomous loop runs for; any other class leaves the loop by its own route (failure-recovery.md).
pub const LOOP_CLASS: &str = "requirements-fixable";

struct Rewrite {
    pattern: &'static str,
    with: &'static str,
}

/// The rewrites, in order. Order matters: timestamps before bare clock times, UUIDs and long hex before addresses.
const REWRITES: &[Rewrite] = &[
    // terminal colour escapes
    Rewrite { pattern: r"\x1b\[[0-9;]*[A-Za-z]", with: "" },
    // ISO-8601 date-time (with optional fraction and zone)
    Rewrite {
        pattern: r"\d{4}-\d{2}-\d{2}[T ]\d{2}:\d{2}:\d{2}(?:[.,]\d+)?(?:Z|[+-]\d{2}:?\d{2})?",
        with: "<ts>",
    },
    // glog prefix `W1209 08:33:22.474000`
    Rewrite { pattern: r"\b[IWEF]\d{4} \d{2}:\d{2}:\d{2}(?:\.\d+)?", with: "<ts>" },
    // vLLM prefix `12-09 08:35:16`
    Rewrite { pattern: r"\b\d{2}-\d{2} \d{2}:\d{2}:\d{2}(?:\.\d+)?", with: "<ts>" },
    // a bare clock time
    Rewrite { pattern: r"\b\d{2}:\d{2}:\d{2}(?:\.\d+)?\b", with: "<ts>" },
    // UUID
    Rewrite {
        pattern: r"\b[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}\b",
        with: "<uuid>",
    },
    // memory address
    Rewrite { pattern: r"\b0x[0-9a-fA-F]+\b", with: "<addr>" },
    // a long hex run (digests, container ids)
    Rewrite { pattern: r"\b[0-9a-f]{12,}\b", with: "<hex>" },
    // process ids in their usual spellings
    Rewrite { pattern: r"(?i)\bpid[= :]+\d+", with: "pid=<pid>" },
    Rewrite { pattern: r"(?i)\btid[= :]+\d+", with: "tid=<tid>" },
    // an absolute path keeps only its last component: the directory differs run to run, the file names the failure
    Rewrite { pattern: r"(?<![\w.])/(?:[\w.@+~-]+/)+(?=[\w.@+~-])", with: "<dir>/" },
    // whitespace runs
    Rewrite { pattern: r"[ \t]+", with: " " },
];

fn compiled() -> &'static Vec<(Regex, &'static str)> {
    static CELL: OnceLock<Vec<(Regex, &'static str)>> = OnceLock::new();
    CELL.get_or_init(|| {
        REWRITES
            .iter()
            .map(|r| (Regex::new(r.pattern).expect("static rewrite compiles"), r.with))
            .collect()
    })
}

/// One log line with run-specific noise removed.
pub fn normalize_line(line: &str) -> String {
    let mut text = line.to_string();
    for (re, with) in compiled() {
        text = re.replace_all(&text, *with).into_owned();
    }
    text.trim().to_string()
}

fn exception_head() -> &'static Regex {
    static CELL: OnceLock<Regex> = OnceLock::new();
    CELL.get_or_init(|| {
        Regex::new(r"^\s*(?:[A-Za-z_][\w]*\.)*[A-Z]\w*(?:Error|Exception|Exit|Interrupt|Failure)\b(?::|$)")
            .expect("static pattern compiles")
    })
}

/// The core log signature: the normalized lines that carry the failure, deduplicated, in first-seen order.
///
/// With a matched classifier signature the core lines are the log lines that signature matches (the classifier's own
/// evidence selection). Without one (`unknown`), they are the exception head lines (`XxxError: …`). An empty selection falls
/// back to the classifier's evidence text, so an unmatched log still has a signature rather than an empty one.
pub fn log_signature(log: &str, matched_signature: Option<&str>, evidence: &str) -> Result<Vec<String>, String> {
    let matcher = match matched_signature.filter(|s| !s.is_empty()) {
        Some(sig) => Some(Regex::new(sig).map_err(|e| format!("matched_signature {sig:?} 컴파일 실패: {e}"))?),
        None => None,
    };
    let mut out: Vec<String> = Vec::new();
    for line in log.lines() {
        let hit = match &matcher {
            Some(re) => re.is_match(line).map_err(|e| format!("signature 검색 실패: {e}"))?,
            None => exception_head().is_match(line).unwrap_or(false),
        };
        if hit {
            let n = normalize_line(line);
            if !n.is_empty() && !out.contains(&n) {
                out.push(n);
            }
        }
    }
    if out.is_empty() {
        for line in evidence.lines() {
            let n = normalize_line(line);
            if !n.is_empty() && !out.contains(&n) {
                out.push(n);
            }
        }
    }
    Ok(out)
}

/// The classifier report fields the comparator reads (`classify_failure.sh` stdout JSON).
#[derive(Clone, Debug, PartialEq)]
pub struct Classified {
    pub class: String,
    pub matched_signature: Option<String>,
    pub evidence: String,
}

pub fn read_classified(text: &str) -> Result<Classified, String> {
    let v: Value = serde_json::from_str(text).map_err(|e| format!("classify 리포트가 JSON 이 아니다: {e}"))?;
    let class = v
        .get("class")
        .and_then(Value::as_str)
        .filter(|c| !c.is_empty())
        .ok_or("classify 리포트에 class 가 없다")?
        .to_string();
    Ok(Classified {
        class,
        matched_signature: v.get("matched_signature").and_then(Value::as_str).map(str::to_string),
        evidence: v.get("evidence").and_then(Value::as_str).unwrap_or_default().to_string(),
    })
}

/// The fingerprint of one failure.
pub fn failure_fingerprint(classified: &Classified, log: &str) -> Result<(String, Vec<String>), String> {
    let signature = log_signature(log, classified.matched_signature.as_deref(), &classified.evidence)?;
    let mut values = Map::new();
    values.insert(
        "matched_signature".into(),
        classified.matched_signature.clone().map_or(Value::Null, Value::String),
    );
    values.insert(
        "log_signature".into(),
        Value::Array(signature.iter().cloned().map(Value::String).collect()),
    );
    let fp = fingerprint::fingerprint(&SPEC, &values, Some(&classified.class)).map_err(|e| e.to_string())?;
    Ok((fp.digest, signature))
}

/// The comparator's judgement over the ledger lines of one approval.
#[derive(Clone, Debug, PartialEq)]
pub struct Judgement {
    pub loop_decision: &'static str,
    pub stop_reason: Option<StopReason>,
    /// The earlier ledger line with the same fingerprint (its 0-based line index).
    pub first_seen: Option<usize>,
    /// Whether the class is the one the autonomous loop runs for.
    pub loop_eligible: bool,
}

/// Compare one fingerprint with the earlier lines of the same approval. A fingerprint seen before = same failure.
pub fn judge(ledger: &[Value], approval: &str, digest: &str, class: &str) -> Judgement {
    let first_seen = ledger.iter().position(|line| {
        line.get("approval").and_then(Value::as_str) == Some(approval)
            && line.get("fingerprint").and_then(Value::as_str) == Some(digest)
    });
    let loop_eligible = class == LOOP_CLASS;
    match first_seen {
        Some(_) => Judgement {
            loop_decision: MODEL_C,
            stop_reason: Some(StopReason::UpstreamSameFailure),
            first_seen,
            loop_eligible,
        },
        None => Judgement {
            loop_decision: if loop_eligible { CONTINUE } else { MODEL_C },
            stop_reason: None,
            first_seen: None,
            loop_eligible,
        },
    }
}

/// Read an append-only JSON-lines ledger (absent = empty). A line that is not a JSON object is a broken ledger.
pub fn read_ledger(text: &str) -> Result<Vec<Value>, String> {
    let mut out = Vec::new();
    for (i, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let v: Value = serde_json::from_str(line).map_err(|e| format!("ledger {}행이 JSON 이 아니다: {e}", i + 1))?;
        if !v.is_object() {
            return Err(format!("ledger {}행이 객체가 아니다", i + 1));
        }
        out.push(v);
    }
    Ok(out)
}

/// The ledger line of one observed failure.
pub fn ledger_line(
    approval: &str,
    classified: &Classified,
    digest: &str,
    signature: &[String],
    log_path: &str,
    judgement: &Judgement,
    utc: &str,
) -> Value {
    json!({
        "approval": approval,
        "reason": classified.class,
        "matched_signature": classified.matched_signature,
        "fingerprint": digest,
        "log_signature": signature,
        "log": log_path,
        "provenance": "measured",
        "loop_decision": judgement.loop_decision,
        "stop_reason": judgement.stop_reason.map(StopReason::as_str),
        "first_seen_line": judgement.first_seen,
        "utc": utc,
        "writer": "upstream_same_failure",
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn noise_is_normalized_and_meaning_is_kept() {
        let a = "(APIServer pid=1) ERROR 12-09 08:35:16 [core.py:12] RuntimeError at 0x7f3a2b1c in /tmp/tmpab12/run/x.py";
        let b = "(APIServer pid=4071) ERROR 12-10 21:02:59 [core.py:12] RuntimeError at 0x7fffe001 in /var/lib/q/run/x.py";
        assert_eq!(normalize_line(a), normalize_line(b));
        assert!(normalize_line(a).contains("x.py"), "the file name stays");
        assert!(normalize_line(a).contains("core.py:12"), "code positions stay");
        let c = "ValueError: max_num_seqs (256) exceeds available Mamba cache blocks (68).";
        assert_eq!(normalize_line(c), c, "a message without run noise is unchanged");
    }

    #[test]
    fn same_failure_repeats_and_a_different_one_continues() {
        let cl = Classified {
            class: LOOP_CLASS.into(),
            matched_signature: Some(r"ModuleNotFoundError: No module named '([^']+)'".into()),
            evidence: String::new(),
        };
        let log1 = "W1209 08:00:00.1 x\nModuleNotFoundError: No module named 'uvloop'\n";
        let log2 = "W1210 09:11:12.9 y\nModuleNotFoundError: No module named 'uvloop'\n";
        let log3 = "ModuleNotFoundError: No module named 'setuptools_rust'\n";
        let (d1, _) = failure_fingerprint(&cl, log1).unwrap();
        let (d2, _) = failure_fingerprint(&cl, log2).unwrap();
        let (d3, _) = failure_fingerprint(&cl, log3).unwrap();
        assert_eq!(d1, d2);
        assert_ne!(d1, d3);
        let ledger = vec![json!({"approval": "upd-1", "fingerprint": d1})];
        let j = judge(&ledger, "upd-1", &d2, LOOP_CLASS);
        assert_eq!(j.stop_reason, Some(StopReason::UpstreamSameFailure));
        assert_eq!(j.loop_decision, MODEL_C);
        assert_eq!(judge(&ledger, "upd-1", &d3, LOOP_CLASS).loop_decision, CONTINUE);
        // another approval is another loop: its history does not stop this one
        assert_eq!(judge(&ledger, "upd-2", &d2, LOOP_CLASS).stop_reason, None);
    }

    #[test]
    fn the_reason_is_part_of_the_fingerprint() {
        let a = Classified { class: "requirements-fixable".into(), matched_signature: None, evidence: "E".into() };
        let b = Classified { class: "unknown".into(), ..a.clone() };
        assert_ne!(failure_fingerprint(&a, "").unwrap().0, failure_fingerprint(&b, "").unwrap().0);
    }

    #[test]
    fn a_class_outside_the_loop_leaves_by_its_own_route() {
        let j = judge(&[], "upd-1", "fp1:x", "source-build-class");
        assert!(!j.loop_eligible);
        assert_eq!(j.loop_decision, MODEL_C);
        assert_eq!(j.stop_reason, None, "not a repeat: its own route (failure-recovery.md §2), not upstream_same_failure");
    }
}
