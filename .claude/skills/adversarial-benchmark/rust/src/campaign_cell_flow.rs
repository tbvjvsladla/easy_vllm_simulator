//! Cell flow between attempts: the harness-deficit blocking edge and the heartbeat (plan_26120919 §2 시간·unknown · D 갈래).
//!
//! **Blocking edge.** A campaign may declare `cell_dependencies: [{"upstream": A, "downstream": B}]` (B consumes what A
//! produces). A harness deficit is recorded as the existing resumable checkpoint with `stop_reason: harness_deficit`
//! (`--identity A --identity-op checkpoint`). It blocks A itself and every cell reachable downstream of A along declared
//! edges; cells not on such a path keep running. The block lifts only through the existing human gate: resuming A's
//! checkpoint (`--identity A --identity-op resume --approved-by …`). An undeclared edge blocks nothing (no inference).
//!
//! **Heartbeat.** `relay --supervise-step` hands a progress digest per active cell; this writer appends it to the cell's
//! identity ledger. The heartbeat period is derived, never a literal: the median observed trial time of the cell (receipt →
//! result of the same key, from this ledger) when the run has one, else the declared `budgets.ready_max_seconds`; the source
//! is written next to the value (`interval_source`). A digest handed before one period elapsed since the last heartbeat is
//! not a new observation (no line). Two consecutive unchanged digests raise `alert: hang_suspected` for the human. An alert
//! never writes a stop or verdict key and never closes or opens a checkpoint. Time is only read from the injected `--utc`.

use crate::campaign_identity::{fold, ledger_path, read_ledger, Identity, IDENTITY_V};
use crate::campaign_write::{Args, Ctx, Sinks, Stop};
use agent_runtime_support::fingerprint::StopReason;
use agent_runtime_support::serde_json::{self, json, Value};
use std::path::Path;

type R<T> = Result<T, Stop>;

pub const HEARTBEAT_EVENT: &str = "heartbeat";
pub const HANG_ALERT: &str = "hang_suspected";
/// "연속 2회 무변화" (plan_26120919 §2 시간): a digest equal to the previous heartbeat's is one unchanged observation; the
/// alert is raised from the second consecutive one on.
pub const HANG_UNCHANGED_RUNS: u64 = 2;

fn s(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(Value::as_str).map(str::to_string)
}

// ── blocking edge ───────────────────────────────────────────────────────────────────────────

/// The declared edges `(upstream, downstream)`.
pub fn edges(decl: &Value) -> Vec<(String, String)> {
    decl.get("cell_dependencies")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|e| Some((s(e, "upstream")?, s(e, "downstream")?)))
        .collect()
}

/// The declaration checks of `cell_dependencies` (shape, assigned cells, no self edge, no duplicate, no cycle).
pub fn dependency_reasons(decl: &Value) -> Vec<String> {
    let mut out = Vec::new();
    let Some(raw) = decl.get("cell_dependencies") else {
        return out;
    };
    let Some(items) = raw.as_array() else {
        out.push("cell_dependencies 는 {upstream, downstream} 목록이다".into());
        return out;
    };
    let assigned = crate::campaign_identity::assigned_in_value(decl);
    let mut seen: Vec<(String, String)> = Vec::new();
    for (i, e) in items.iter().enumerate() {
        let (Some(u), Some(d)) = (s(e, "upstream"), s(e, "downstream")) else {
            out.push(format!("cell_dependencies[{i}] 에 upstream·downstream 이 둘 다 있어야 한다"));
            continue;
        };
        for c in [&u, &d] {
            if !assigned.contains(c) {
                out.push(format!("cell_dependencies[{i}]: 셀 {c:?} 은 배정(assignments)에 없다"));
            }
        }
        if u == d {
            out.push(format!("cell_dependencies[{i}]: 자기 자신에 대한 간선이다"));
        }
        if seen.contains(&(u.clone(), d.clone())) {
            out.push(format!("cell_dependencies[{i}]: 중복 간선 {u}→{d}"));
        }
        seen.push((u, d));
    }
    for (u, _) in &seen {
        if downstream_of(&seen, u).contains(u) {
            out.push(format!("cell_dependencies: {u} 에서 출발한 간선이 자기에게 돌아온다(순환)"));
            break;
        }
    }
    out
}

/// Every cell reachable downstream of `from` (not including `from` unless a cycle returns to it).
pub fn downstream_of(edges: &[(String, String)], from: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut frontier = vec![from.to_string()];
    while let Some(cur) = frontier.pop() {
        for (u, d) in edges {
            if *u == cur && !out.contains(d) {
                out.push(d.clone());
                frontier.push(d.clone());
            }
        }
    }
    out
}

/// The open harness-deficit checkpoint of a folded identity, if any.
pub fn open_deficit(id: &Identity) -> Option<&Value> {
    id.checkpoint
        .as_ref()
        .filter(|c| s(c, "stop_reason").as_deref() == Some(StopReason::HarnessDeficit.as_str()))
}

/// Which open harness deficits block `cell`: its own, and those of every declared upstream it is reachable from.
/// `identity_of` folds a cell's ledger (an unreadable ledger is a refusal, not "no deficit").
pub fn blocked_by(
    decl: &Value,
    cell: &str,
    identity_of: &mut dyn FnMut(&str) -> R<Identity>,
) -> R<Vec<Value>> {
    let edges = edges(decl);
    let mut candidates: Vec<String> = vec![cell.to_string()];
    for (u, _) in &edges {
        if !candidates.contains(u) && downstream_of(&edges, u).iter().any(|d| d == cell) {
            candidates.push(u.clone());
        }
    }
    let mut out = Vec::new();
    for c in candidates {
        let id = identity_of(&c)?;
        if let Some(cp) = open_deficit(&id) {
            out.push(json!({"cell_id": c, "stop_reason": StopReason::HarnessDeficit.as_str(), "source": cp.get("source"),
                "provenance": cp.get("provenance").cloned().unwrap_or(json!("recorded")), "utc": cp.get("utc")}));
        }
    }
    Ok(out)
}

// ── heartbeat ───────────────────────────────────────────────────────────────────────────────

/// `YYYY-MM-DDTHH:MM:SSZ` as seconds since the epoch (an injected stamp, never the clock).
pub fn utc_seconds(text: &str) -> Option<i64> {
    let b = text.as_bytes();
    if b.len() != 20 || b[4] != b'-' || b[7] != b'-' || b[10] != b'T' || b[13] != b':' || b[16] != b':' || b[19] != b'Z' {
        return None;
    }
    let n = |a: usize, z: usize| text.get(a..z)?.parse::<i64>().ok();
    let (y, m, d, hh, mm, ss) = (n(0, 4)?, n(5, 7)?, n(8, 10)?, n(11, 13)?, n(14, 16)?, n(17, 19)?);
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) || hh > 23 || mm > 59 || ss > 60 {
        return None;
    }
    let y2 = if m <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days * 86_400 + hh * 3_600 + mm * 60 + ss)
}

/// The heartbeat period of a cell and where it came from.
#[derive(Clone, Debug, PartialEq)]
pub struct Interval {
    pub seconds: Option<i64>,
    pub source: String,
}

/// Observed trial times of a cell: for every result, the time since the receipt of the same key (seconds, non-negative).
pub fn observed_trial_seconds(events: &[Value]) -> Vec<i64> {
    let mut out = Vec::new();
    for (i, e) in events.iter().enumerate() {
        if s(e, "event").as_deref() != Some("result") {
            continue;
        }
        let key = s(e, "receipt_key");
        let Some(end) = s(e, "utc").and_then(|u| utc_seconds(&u)) else { continue };
        let start = events[..i]
            .iter()
            .rev()
            .find(|r| s(r, "event").as_deref() == Some("receipt") && s(r, "receipt_key") == key)
            .and_then(|r| s(r, "utc"))
            .and_then(|u| utc_seconds(&u));
        if let Some(start) = start.filter(|st| *st <= end) {
            out.push(end - start);
        }
    }
    out
}

/// The lower median (an observed value, not an average that never happened).
pub fn median(values: &[i64]) -> Option<i64> {
    let mut v = values.to_vec();
    v.sort_unstable();
    v.get(v.len().checked_sub(1)? / 2).copied()
}

/// Median observed trial time, else the declared ready bound, else no period (each supervisor step is one observation).
pub fn derive_interval(events: &[Value], decl: &Value) -> Interval {
    let trials = observed_trial_seconds(events);
    if let Some(m) = median(&trials).filter(|m| *m > 0) {
        return Interval { seconds: Some(m), source: format!("observed_median_trial_s(n={})", trials.len()) };
    }
    if let Some(r) = decl
        .get("budgets")
        .and_then(|b| b.get("ready_max_seconds"))
        .and_then(Value::as_i64)
        .filter(|r| *r > 0)
    {
        return Interval { seconds: Some(r), source: "declared:campaign.yaml#budgets.ready_max_seconds".into() };
    }
    Interval { seconds: None, source: "undeclared:each supervise-step is one observation".into() }
}

/// What a handed digest becomes.
#[derive(Clone, Debug, PartialEq)]
pub enum Beat {
    /// Inside the current period: not an observation.
    NotDue { next_due_utc_s: i64 },
    /// A heartbeat line to append.
    Record(Value),
}

/// Judge a digest against the cell's previous heartbeat.
pub fn beat(events: &[Value], decl: &Value, cell: &str, digest: &str, utc: &str) -> R<Beat> {
    let now = utc_seconds(utc).ok_or_else(|| Stop::Refuse(format!("--utc {utc:?} 는 YYYY-MM-DDTHH:MM:SSZ 가 아니다")))?;
    let interval = derive_interval(events, decl);
    let last = events.iter().rev().find(|e| s(e, "event").as_deref() == Some(HEARTBEAT_EVENT));
    if let (Some(last), Some(period)) = (last, interval.seconds) {
        if let Some(prev) = s(last, "utc").and_then(|u| utc_seconds(&u)) {
            if now < prev + period {
                return Ok(Beat::NotDue { next_due_utc_s: prev + period });
            }
        }
    }
    let unchanged = match last {
        Some(l) if s(l, "digest").as_deref() == Some(digest) => {
            l.get("unchanged_run").and_then(Value::as_u64).unwrap_or(0) + 1
        }
        _ => 0,
    };
    let alert = if unchanged >= HANG_UNCHANGED_RUNS { Some(HANG_ALERT) } else { None };
    Ok(Beat::Record(json!({
        "event": HEARTBEAT_EVENT, "identity_v": IDENTITY_V, "cell_id": cell, "digest": digest,
        "unchanged_run": unchanged, "alert": alert,
        "interval_s": interval.seconds, "interval_source": interval.source,
        "utc": utc, "writer": "campaign_init",
    })))
}

// ── operations ──────────────────────────────────────────────────────────────────────────────

fn fold_cell(base: &Path, cell: &str) -> R<(Vec<Value>, Identity)> {
    let events = read_ledger(base, cell)?;
    let id = fold(&events).map_err(|e| Stop::Refuse(format!("cells/{cell} 접기 실패 — {e}")))?;
    Ok((events, id))
}

/// The refusal of a hand-off to a blocked cell (`--identity-op dispatch` calls it before writing).
pub fn refuse_if_blocked(base: &Path, decl: &Value, cell: &str) -> R<()> {
    let by = blocked_by(decl, cell, &mut |c| fold_cell(base, c).map(|(_, id)| id))?;
    if by.is_empty() {
        return Ok(());
    }
    let names: Vec<String> = by.iter().filter_map(|b| s(b, "cell_id")).collect();
    Err(Stop::Refuse(format!(
        "셀 {cell} 은 하네스 결함(harness_deficit) 하류다 — 막은 셀: {} · 해제 = 그 셀의 체크포인트를 사람이 재개(--identity <셀> --identity-op resume --approved-by …). 의존 간선 밖의 셀은 계속 돈다",
        names.join(", ")
    )))
}

/// `--identity CELL --identity-op blocked`: the blocking status as JSON (read only).
pub fn op_blocked(base: &Path, decl: &Value, cell: &str, io: &mut Sinks<'_>) -> R<i32> {
    let by = blocked_by(decl, cell, &mut |c| fold_cell(base, c).map(|(_, id)| id))?;
    let out = json!({"cell_id": cell, "blocked": !by.is_empty(), "blocked_by": by,
        "release": "사람 승인 재개: --identity <막은 셀> --identity-op resume --approved-by …"});
    io.say(&serde_json::to_string(&agent_runtime_support::fingerprint::canonical(&out)).unwrap_or_default());
    Ok(0)
}

/// `--identity CELL --identity-op heartbeat --digest D --utc U`.
pub fn op_heartbeat(
    ctx: &Ctx,
    base: &Path,
    decl: &Value,
    cell: &str,
    args: &Args,
    io: &mut Sinks<'_>,
    append: &dyn Fn(&Path, &Value) -> R<()>,
) -> R<i32> {
    let digest = args
        .get("--digest")
        .filter(|d| !d.trim().is_empty())
        .ok_or_else(|| Stop::Refuse("--identity-op heartbeat 에는 --digest 가 필수다".into()))?
        .to_string();
    let utc = args
        .get("--utc")
        .filter(|u| !u.trim().is_empty())
        .ok_or_else(|| Stop::Refuse("--identity-op heartbeat 에는 --utc 가 필수다".into()))?
        .to_string();
    let (events, _) = fold_cell(base, cell)?;
    match beat(&events, decl, cell, &digest, &utc)? {
        Beat::NotDue { next_due_utc_s } => {
            io.say(&format!(
                "[campaign_init] identity {cell} heartbeat 주기 안 — 관측으로 세지 않는다(다음 주기 epoch {next_due_utc_s})"
            ));
            Ok(0)
        }
        Beat::Record(line) => {
            let path = ledger_path(base, cell);
            append(&path, &line)?;
            let alert = s(&line, "alert");
            io.say(&format!(
                "[campaign_init] identity {cell} heartbeat unchanged_run={} interval={}({}){} → {}",
                line["unchanged_run"],
                line["interval_s"],
                line["interval_source"].as_str().unwrap_or_default(),
                alert.map(|a| format!(" · ALERT {a} (사람에게 알림 · 정지·판정 아님)")).unwrap_or_default(),
                ctx.rel(&path)
            ));
            Ok(0)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decl_with(edges: Value) -> Value {
        json!({"assignments": {"main": [{"cell": "a"}, {"cell": "b"}, {"cell": "c"}, {"cell": "d"}]},
            "cell_dependencies": edges, "budgets": {"ready_max_seconds": 600}})
    }

    fn id_with_deficit() -> Identity {
        fold(&[json!({"event": "checkpoint", "stop_reason": StopReason::HarnessDeficit.as_str(), "source": "x", "utc": "2026-12-09T00:00:00Z"})])
            .unwrap()
    }

    #[test]
    fn a_deficit_blocks_only_its_downstream_path() {
        // a → b → c ; d independent
        let d = decl_with(json!([{"upstream": "a", "downstream": "b"}, {"upstream": "b", "downstream": "c"}]));
        assert!(dependency_reasons(&d).is_empty(), "{:?}", dependency_reasons(&d));
        let mut ids = |c: &str| -> R<Identity> { Ok(if c == "a" { id_with_deficit() } else { Identity::default() }) };
        assert_eq!(blocked_by(&d, "a", &mut ids).ok().map(|v| v.len()), Some(1), "the deficit cell itself waits");
        assert_eq!(blocked_by(&d, "b", &mut ids).ok().map(|v| v.len()), Some(1));
        assert_eq!(blocked_by(&d, "c", &mut ids).ok().map(|v| v.len()), Some(1), "transitively downstream");
        assert_eq!(blocked_by(&d, "d", &mut ids).ok().map(|v| v.len()), Some(0), "an independent cell continues");
    }

    #[test]
    fn a_resumed_deficit_releases_the_block() {
        let d = decl_with(json!([{"upstream": "a", "downstream": "b"}]));
        let resumed = fold(&[
            json!({"event": "checkpoint", "stop_reason": StopReason::HarnessDeficit.as_str(), "source": "x"}),
            json!({"event": "resume", "attempt": 1, "dispatch": 1, "approved_by": "user", "released_axes": []}),
        ])
        .unwrap();
        let mut ids = |c: &str| -> R<Identity> { Ok(if c == "a" { resumed.clone() } else { Identity::default() }) };
        assert_eq!(blocked_by(&d, "b", &mut ids).ok().map(|v| v.len()), Some(0));
    }

    #[test]
    fn another_stop_reason_is_not_a_harness_block() {
        let d = decl_with(json!([{"upstream": "a", "downstream": "b"}]));
        let other = fold(&[json!({"event": "checkpoint", "stop_reason": StopReason::AxesExhausted.as_str(), "source": "x"})]).unwrap();
        let mut ids = |c: &str| -> R<Identity> { Ok(if c == "a" { other.clone() } else { Identity::default() }) };
        assert_eq!(blocked_by(&d, "b", &mut ids).ok().map(|v| v.len()), Some(0));
    }

    #[test]
    fn dependency_declarations_are_checked() {
        let cyc = decl_with(json!([{"upstream": "a", "downstream": "b"}, {"upstream": "b", "downstream": "a"}]));
        assert!(dependency_reasons(&cyc).iter().any(|r| r.contains("순환")));
        let unknown = decl_with(json!([{"upstream": "a", "downstream": "zz"}]));
        assert!(dependency_reasons(&unknown).iter().any(|r| r.contains("배정")));
        let selfe = decl_with(json!([{"upstream": "a", "downstream": "a"}]));
        assert!(dependency_reasons(&selfe).iter().any(|r| r.contains("자기")));
        assert!(dependency_reasons(&json!({"assignments": {}})).is_empty(), "absent = no edge");
    }

    #[test]
    fn utc_parse_is_exact() {
        assert_eq!(utc_seconds("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(utc_seconds("2026-12-09T10:00:00Z").map(|s| s % 86_400), Some(36_000));
        assert_eq!(utc_seconds("2026-12-09 10:00:00"), None);
    }

    fn hb(digest: &str, utc: &str, run: u64) -> Value {
        json!({"event": "heartbeat", "digest": digest, "utc": utc, "unchanged_run": run})
    }

    #[test]
    fn two_unchanged_digests_raise_hang_suspected_without_a_stop_key() {
        let d = decl_with(json!([]));
        let mut ev: Vec<Value> = Vec::new();
        let push = |ev: &mut Vec<Value>, digest: &str, utc: &str| -> Value {
            match beat(ev, &d, "a", digest, utc).unwrap() {
                Beat::Record(l) => {
                    ev.push(l.clone());
                    l
                }
                Beat::NotDue { .. } => panic!("due expected at {utc}"),
            }
        };
        let l0 = push(&mut ev, "d1", "2026-12-09T10:00:00Z");
        assert_eq!(l0["alert"], Value::Null);
        let l1 = push(&mut ev, "d1", "2026-12-09T10:10:00Z");
        assert_eq!((l1["unchanged_run"].as_u64(), l1["alert"].clone()), (Some(1), Value::Null));
        let l2 = push(&mut ev, "d1", "2026-12-09T10:20:00Z");
        assert_eq!(l2["alert"], HANG_ALERT);
        for key in ["stop_reason", "verdict", "status", "result", "checkpoint"] {
            assert!(l2.get(key).is_none(), "an alert never writes {key}");
        }
        assert!(fold(&ev).unwrap().checkpoint.is_none(), "no checkpoint is opened");
        let l3 = push(&mut ev, "d2", "2026-12-09T10:30:00Z");
        assert_eq!((l3["unchanged_run"].as_u64(), l3["alert"].clone()), (Some(0), Value::Null), "progress resets");
    }

    #[test]
    fn a_digest_inside_the_period_is_not_an_observation() {
        let d = decl_with(json!([]));
        let ev = vec![hb("d1", "2026-12-09T10:00:00Z", 0)];
        assert!(matches!(beat(&ev, &d, "a", "d1", "2026-12-09T10:05:00Z").unwrap(), Beat::NotDue { .. }));
    }

    #[test]
    fn the_period_prefers_the_observed_median_trial() {
        let d = decl_with(json!([]));
        let ev = vec![
            json!({"event": "receipt", "receipt_key": "k1", "utc": "2026-12-09T10:00:00Z", "attempt": 1}),
            json!({"event": "result", "receipt_key": "k1", "utc": "2026-12-09T10:02:00Z"}),
            json!({"event": "receipt", "receipt_key": "k2", "utc": "2026-12-09T10:03:00Z", "attempt": 2}),
            json!({"event": "result", "receipt_key": "k2", "utc": "2026-12-09T10:07:00Z"}),
            json!({"event": "receipt", "receipt_key": "k3", "utc": "2026-12-09T10:08:00Z", "attempt": 3}),
            json!({"event": "result", "receipt_key": "k3", "utc": "2026-12-09T10:11:00Z"}),
        ];
        let i = derive_interval(&ev, &d);
        assert_eq!(i.seconds, Some(180));
        assert!(i.source.starts_with("observed_median_trial_s"));
        let declared = derive_interval(&[], &d);
        assert_eq!(declared.seconds, Some(600));
        assert!(declared.source.starts_with("declared:"));
        assert_eq!(derive_interval(&[], &json!({})).seconds, None);
    }
}
