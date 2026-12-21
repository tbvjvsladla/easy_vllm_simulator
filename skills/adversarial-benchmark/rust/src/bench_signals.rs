//! Content signals of the bench loop (plan_26120919 §2 bench · lane C). Three pure judges, no wall clock, no count cap:
//!
//! * [`judge_stall`] — the Ralph loop's stop for full-bench re-exploration. The best-so-far moves only when a full
//!   measurement (repeats ≥ [`FULL_REPEATS_MIN`], measured `repro_band_pct`) beats it by more than the band; lite
//!   single points never move it. [`STALL_ROUNDS`] consecutive rounds without such a gain = `bench_stall`
//!   (a resumable checkpoint with the best-so-far and an honest negative). Explore authority is exempt: there the
//!   loop-until-done gate is off, so there is nothing to stop.
//! * [`server_death`] — when lite judged `server_failed`, whether the node blackbox recorded a `thermal_kill` of this
//!   model inside the measurement window. A thermal kill is a host-safety outcome (harness PASS · serving FAIL), not a
//!   server answering badly, so it leaves exit 7 and becomes `thermal_kill` (exit 9). Without an event source the
//!   cause is `unresolved` — never guessed.
//! * [`aggregate_lite`] — the multi-endpoint lite (one endpoint per model, sequential or simultaneous): per-endpoint
//!   verdicts and one aggregate verdict/exit.
//!
//! Every derived value carries its source next to it (`*_source` / `provenance`).
use crate::lite_metrics::{gen_tps_from_bench, load_json, LiteVerdict};
use crate::report_support::ReportValue;
use crate::verdict::Authority;
use crate::FULL_REPEATS_MIN;
use agent_runtime_support::fingerprint::StopReason;
use agent_runtime_support::json::wire::Record;
use agent_runtime_support::serde_json::{json, Map, Value};

/// Consecutive re-exploration rounds without a gain above the reproducibility band that make a stall. The user's
/// decision (plan_26120919 §2 bench · interview Q-bench); it is the definition of the signal, not a budget.
pub const STALL_ROUNDS: usize = 2;
/// How a candidate's gain is compared with noise: the wider of the two measured bands (incumbent and candidate),
/// so a gain must clear the noise of both measurements.
/// The band never reads finer than the value's reporting resolution: `decode_tps` is rounded to two places, so three
/// runs can share one rounded value (band 0 %) and the next round can move by one rounding step with no real change
/// (live 2026-12-09: median TPOT 76.4467 → 76.4463 ms read as 13.08 → 13.09 tok/s, a "gain" of 0.0765 %).
pub const BAND_RULE: &str =
    "gain_pct > max(candidate.repro_band_pct, incumbent.repro_band_pct, 100·value_resolution/incumbent.value)";
/// The relative margin on one reporting quantum (float subtraction error is ~1e-15 relative; a second quantum is +100 %).
pub const QUANTUM_MARGIN: f64 = 1e-6;
/// The metric whose reporting resolution the judge knows without a declaration (the repeat axis band metric).
pub const RESOLVED_METRIC: &str = crate::repeat_axis::BAND_METRIC;
/// The blackbox event kind a thermal-watchdog kill is recorded as (lane B emits `thermal_kill{soc_c,model,...}`).
pub const THERMAL_KILL_EVENT: &str = "thermal_kill";
/// `server_death.cause` values.
pub const CAUSE_THERMAL_KILL: &str = "thermal_kill";
pub const CAUSE_NO_THERMAL_EVENT: &str = "no_thermal_kill_event";
pub const CAUSE_UNRESOLVED: &str = "unresolved";
/// The lite verdicts in aggregate priority order (harness repair first, then re-entry, then the
/// host-safety kill, then pass). An unreadable member verdict is read as `measurement_path_failed` (absence is not a
/// pass).
pub const AGGREGATE_PRIORITY: [LiteVerdict; 4] = [
    LiteVerdict::MeasurementPathFailed,
    LiteVerdict::ServerFailed,
    LiteVerdict::ThermalKill,
    LiteVerdict::Pass,
];
pub const LOAD_MODES: [&str; 2] = ["sequential", "simultaneous"];

fn refuse(message: impl Into<String>) -> String {
    message.into()
}

fn finite(value: Option<&Value>) -> Option<f64> {
    value.and_then(Value::as_f64).filter(|v| v.is_finite())
}

// ── stall ───────────────────────────────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Direction {
    Higher,
    Lower,
}

impl Direction {
    fn parse(text: &str) -> Option<Self> {
        match text {
            "higher" => Some(Self::Higher),
            "lower" => Some(Self::Lower),
            _ => None,
        }
    }
    fn gain_pct(self, candidate: f64, incumbent: f64) -> f64 {
        match self {
            Self::Higher => (candidate - incumbent) * 100.0 / incumbent,
            Self::Lower => (incumbent - candidate) * 100.0 / incumbent,
        }
    }
}

struct Best {
    resolution: Option<f64>,
    id: Value,
    round: Value,
    value: f64,
    band: f64,
    source: Value,
}

/// Why a candidate cannot move the best-so-far, or `None` when it can.
fn ineligible(candidate: &Map<String, Value>) -> Option<String> {
    if candidate.get("bench_mode").and_then(Value::as_str) == Some("lite") {
        return Some("lite 단일점 — best-so-far 갱신 대상 아님".into());
    }
    let repeats = candidate.get("repeats_completed").and_then(Value::as_u64);
    match repeats {
        Some(n) if n >= u64::from(FULL_REPEATS_MIN) => {}
        Some(n) => return Some(format!("repeats_completed={n} < {FULL_REPEATS_MIN} — 재현대역 미성립")),
        None => return Some("repeats_completed 부재 — 재현대역 미성립".into()),
    }
    match finite(candidate.get("repro_band_pct")) {
        Some(b) if b >= 0.0 => {}
        _ => return Some("repro_band_pct 가 측정값(유한·≥0)이 아니다".into()),
    }
    match finite(candidate.get("value")) {
        Some(v) if v > 0.0 => None,
        _ => Some("value 가 양의 유한수가 아니다".into()),
    }
}

/// The stall judge over the declared rounds. Input:
/// `{"authority":"explicit|weak|explore","metric":NAME,"direction":"higher|lower","rounds":[{"round":ID,
/// "candidates":[{"id":ID,"value":X,"repeats_completed":N,"repro_band_pct":B,"bench_mode":"full|lite","source":S,"value_resolution":R?}]}]}` (R = absolute reporting quantum; `decode_tps` knows its own).
/// Refuses (Err) only when the input does not hold; every judgement is `Ok`.
pub fn judge_stall(input: &Value) -> Result<Value, String> {
    let doc = input.as_object().ok_or_else(|| refuse("입력이 JSON 객체가 아니다"))?;
    let authority_text = doc.get("authority").and_then(Value::as_str).unwrap_or("");
    let authority = Authority::read(|name| name == authority_text)
        .ok_or_else(|| refuse(format!("authority={authority_text:?} — explicit|weak|explore 중 하나여야 한다")))?;
    let metric = doc
        .get("metric")
        .and_then(Value::as_str)
        .filter(|m| !m.is_empty())
        .ok_or_else(|| refuse("metric 이 없다(무엇의 이득인지 선언해야 한다)"))?;
    // The reporting resolution: a candidate's own `value_resolution` (absolute, > 0) wins; the band metric's is known.
    let known_resolution = (metric == RESOLVED_METRIC).then_some(crate::guidellm::DECODE_TPS_RESOLUTION);
    let resolution_of = |c: &Map<String, Value>| -> Option<f64> {
        finite(c.get("value_resolution")).filter(|r| *r > 0.0).or(known_resolution)
    };
    let direction_text = doc.get("direction").and_then(Value::as_str).unwrap_or("");
    let direction = Direction::parse(direction_text)
        .ok_or_else(|| refuse(format!("direction={direction_text:?} — higher|lower 를 선언해야 한다")))?;
    let rounds = doc
        .get("rounds")
        .and_then(Value::as_array)
        .ok_or_else(|| refuse("rounds 배열이 없다"))?;

    let mut best: Option<Best> = None;
    let mut ledger = Vec::with_capacity(rounds.len());
    let mut streak = 0usize;
    for (index, round) in rounds.iter().enumerate() {
        let round_map = round
            .as_object()
            .ok_or_else(|| refuse(format!("rounds[{index}] 가 객체가 아니다")))?;
        let round_id = round_map.get("round").cloned().unwrap_or_else(|| json!(index + 1));
        let candidates = round_map
            .get("candidates")
            .and_then(Value::as_array)
            .ok_or_else(|| refuse(format!("rounds[{index}].candidates 배열이 없다")))?;
        let mut improved = false;
        let mut judged = Vec::with_capacity(candidates.len());
        for (ci, candidate) in candidates.iter().enumerate() {
            let cmap = candidate
                .as_object()
                .ok_or_else(|| refuse(format!("rounds[{index}].candidates[{ci}] 가 객체가 아니다")))?;
            let id = cmap.get("id").cloned().unwrap_or(Value::Null);
            if let Some(reason) = ineligible(cmap) {
                judged.push(json!({"id": id, "eligible": false, "excluded_reason": reason}));
                continue;
            }
            let value = finite(cmap.get("value")).expect("eligible value");
            let band = finite(cmap.get("repro_band_pct")).expect("eligible band");
            let source = cmap.get("source").cloned().unwrap_or(Value::Null);
            let entry = match &best {
                None => {
                    best = Some(Best { resolution: resolution_of(cmap), id: id.clone(), round: round_id.clone(), value, band, source });
                    improved = true;
                    json!({"id": id, "eligible": true, "updated": true, "gain_pct": Value::Null,
                           "gain_source": "first eligible full measurement establishes best-so-far"})
                }
                Some(incumbent) => {
                    let gain = direction.gain_pct(value, incumbent.value);
                    let resolution = match (resolution_of(cmap), incumbent.resolution) {
                        (Some(a), Some(b)) => Some(a.max(b)),
                        (a, b) => a.or(b),
                    };
                    // One quantum computed by subtraction can land a hair above or below `r` (13.09 − 13.08 < 0.01, but
                    // 0.31 − 0.30 > 0.01): the floor carries a relative margin far above that error and far below a second quantum.
                    let floor = resolution.map(|r| r * (1.0 + QUANTUM_MARGIN) * 100.0 / incumbent.value);
                    let threshold = band.max(incumbent.band).max(floor.unwrap_or(0.0));
                    let updated = gain > threshold;
                    let row = json!({"id": id, "eligible": true, "updated": updated,
                                     "gain_pct": gain, "threshold_pct": threshold, "resolution_floor_pct": floor,
                                     "value_resolution": resolution, "gain_source": BAND_RULE});
                    if updated {
                        best = Some(Best { resolution: resolution_of(cmap), id, round: round_id.clone(), value, band, source });
                        improved = true;
                    }
                    row
                }
            };
            judged.push(entry);
        }
        streak = if improved { 0 } else { streak + 1 };
        ledger.push(json!({"round": round_id, "improved": improved, "candidates": judged,
                           "non_improving_streak": streak}));
    }

    let best_value = best.as_ref().map_or(Value::Null, |b| {
        json!({"id": b.id, "round": b.round, "value": b.value, "repro_band_pct": b.band, "source": b.source})
    });
    let (verdict, stop_reason, note) = if authority == Authority::Explore {
        (
            "not_applicable",
            Value::Null,
            "explore 권한: loop-until-done 해제 — 정체 판정을 적용하지 않는다(벽 지도 서술)".to_string(),
        )
    } else if streak >= STALL_ROUNDS {
        (
            StopReason::BenchStall.as_str(),
            json!(StopReason::BenchStall.as_str()),
            format!(
                "재탐색 {streak} 라운드 연속 재현대역 초과 이득 없음 — 재개 가능 체크포인트 · best-so-far 발행 · 음성정직(이 셀의 관측 상한)"
            ),
        )
    } else {
        ("continue", Value::Null, "정체 아님 — 재탐색을 이어 간다".to_string())
    };
    Ok(json!({
        "judge": "bench_signals.stall",
        "verdict": verdict,
        "stop_reason": stop_reason,
        "resumable": stop_reason.is_string(),
        "authority": authority.as_str(),
        "metric": metric,
        "direction": direction_text,
        "stall_rounds": STALL_ROUNDS,
        "stall_rounds_source": "plan_26120919 §2 bench(사용자 결정)",
        "band_rule": BAND_RULE,
        "repeats_min": FULL_REPEATS_MIN,
        "non_improving_streak": streak,
        "best_so_far": best_value,
        "rounds": ledger,
        "note": note,
    }))
}

// ── server death (thermal kill vs server failed) ─────────────────────────────────

/// `YYYY-MM-DDTHH:MM:SS[.frac](Z|+00:00)` → a sortable key (fraction padded to 9 digits). Anything else is `None`.
pub fn instant_key(text: &str) -> Option<String> {
    let (body, _) = text
        .strip_suffix('Z')
        .map(|b| (b, ()))
        .or_else(|| text.strip_suffix("+00:00").map(|b| (b, ())))?;
    let (seconds, fraction) = match body.split_once('.') {
        Some((s, f)) if !f.is_empty() && f.len() <= 9 && f.bytes().all(|c| c.is_ascii_digit()) => (s, f),
        Some(_) => return None,
        None => (body, ""),
    };
    let b = seconds.as_bytes();
    let shape = b.len() == 19
        && b.iter().enumerate().all(|(i, c)| match i {
            4 | 7 => *c == b'-',
            10 => *c == b'T',
            13 | 16 => *c == b':',
            _ => c.is_ascii_digit(),
        });
    shape.then(|| format!("{seconds}.{fraction:0<9}"))
}

/// One events file as `(path, lines)`; the caller reads the files (this judge reads no file).
pub struct EventsFile {
    pub path: String,
    pub lines: Vec<String>,
}

/// Attributes a lite `server_failed` to a blackbox thermal kill. `raw` is the lite raw reading (after the lite
/// judge); `events` are the node's events files (`None` = the source itself is absent). Returns the `server_death`
/// block, and the verdict the raw should carry.
pub fn server_death(raw: &Value, events: Option<&[EventsFile]>, events_dir: &str) -> (Value, LiteVerdict) {
    let unresolved = |detail: &str| {
        (
            json!({"cause": CAUSE_UNRESOLVED, "provenance": "unresolved", "detail": detail,
                   "events_dir": events_dir, "judge": "bench_signals.server_death"}),
            LiteVerdict::ServerFailed,
        )
    };
    let start = raw.get("measured_utc").and_then(Value::as_str).and_then(instant_key);
    let end = raw.get("measured_end_utc").and_then(Value::as_str).and_then(instant_key);
    let (Some(start), Some(end)) = (start, end) else {
        return unresolved("raw 에 측정 창(measured_utc·measured_end_utc)이 없다 — 시각 대조 불가");
    };
    let identities: Vec<&str> = raw
        .get("kill_identities")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).filter(|s| !s.is_empty()).collect())
        .unwrap_or_default();
    if identities.is_empty() {
        return unresolved("raw 에 kill_identities 가 없다 — 어느 모델의 사살인지 대조 불가");
    }
    let Some(files) = events.filter(|f| !f.is_empty()) else {
        return unresolved("블랙박스 events 원천 부재(노드 정체 미해소 또는 events 파일 0) — 추측하지 않는다");
    };
    let mut unattributed = Vec::new();
    let mut unreadable = 0usize;
    for file in files {
        for line in &file.lines {
            if line.trim().is_empty() {
                continue;
            }
            let Ok(event) = agent_runtime_support::serde_json::from_str::<Value>(line) else {
                unreadable += 1;
                continue;
            };
            if event.get("kind").and_then(Value::as_str) != Some(THERMAL_KILL_EVENT)
                || event.get("mode").and_then(Value::as_str) == Some("dry-run")
            {
                continue;
            }
            let Some(at) = event.get("ts").and_then(Value::as_str).and_then(instant_key) else {
                unreadable += 1;
                continue;
            };
            if at < start || at > end {
                continue;
            }
            match event.get("model").and_then(Value::as_str) {
                Some(model) if identities.contains(&model) => {
                    return (
                        json!({"cause": CAUSE_THERMAL_KILL, "provenance": "blackbox_event",
                               "event": event, "events_file": file.path, "matched_identity": model,
                               "window": [raw["measured_utc"], raw["measured_end_utc"]],
                               "judge": "bench_signals.server_death"}),
                        LiteVerdict::ThermalKill,
                    );
                }
                Some(_) => {}
                None => unattributed.push(event),
            }
        }
    }
    if !unattributed.is_empty() {
        return (
            json!({"cause": CAUSE_UNRESOLVED, "provenance": "unresolved",
                   "detail": "측정 창 안 thermal_kill 이 있으나 model 필드가 없어 이 모델에 귀속할 수 없다",
                   "events": unattributed, "events_dir": events_dir, "judge": "bench_signals.server_death"}),
            LiteVerdict::ServerFailed,
        );
    }
    let paths: Vec<&str> = files.iter().map(|f| f.path.as_str()).collect();
    (
        json!({"cause": CAUSE_NO_THERMAL_EVENT, "provenance": "blackbox_events_scanned",
               "events_files": paths, "unreadable_lines": unreadable,
               "window": [raw["measured_utc"], raw["measured_end_utc"]],
               "judge": "bench_signals.server_death"}),
        LiteVerdict::ServerFailed,
    )
}

/// Applies [`server_death`] to a raw reading in place: only a `server_failed` raw is touched. Returns the verdict.
pub fn apply_server_death(raw: &mut Value, events: Option<&[EventsFile]>, events_dir: &str) -> String {
    let current = raw.get("lite_verdict").and_then(Value::as_str).unwrap_or("").to_string();
    if current != LiteVerdict::ServerFailed.label() {
        return current;
    }
    let (block, verdict) = server_death(raw, events, events_dir);
    if let Some(map) = raw.as_object_mut() {
        if verdict == LiteVerdict::ThermalKill {
            map.insert("lite_verdict".into(), json!(verdict.label()));
            map.insert("lite_exit".into(), json!(verdict.exit_code()));
            let mut reasons = map
                .get("lite_verdict_reasons")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            reasons.push(json!(
                "블랙박스 thermal_kill 이 측정 창 안에서 이 모델을 사살했다 — 서버 응답 실패(exit 7)가 아니라 열벽 사살(하네스 PASS · 서빙 FAIL)"
            ));
            map.insert("lite_verdict_reasons".into(), Value::Array(reasons));
            map.insert(
                "lite_verdict_refined_by".into(),
                json!("bench_signals.server_death(raw,events)"),
            );
        }
        map.insert("server_death".into(), block);
    }
    verdict.label().to_string()
}

// ── multi-endpoint aggregate ─────────────────────────────────────────────────────

/// One member of a multi-endpoint lite: its config, its raw reading (`None` = absent/unreadable) and the child's
/// exit status.
pub struct Member {
    pub config: String,
    pub raw_path: String,
    pub raw: Option<Value>,
    pub exit: i64,
}

fn member_gen_tps(raw: &Value) -> (Value, String) {
    let Some(path) = raw.get("bench_warm_json").and_then(Value::as_str) else {
        return (Value::Null, "absent(bench_warm_json 없음)".into());
    };
    match load_json(&Record::string(path)) {
        Ok(Some(bench)) => match gen_tps_from_bench(&bench) {
            Ok(Some(tps)) => (json!(tps.tokens_per_second), format!("lite_metrics.gen_tps({})", tps.source.label())),
            _ => (Value::Null, "absent(warm 결과에 tpot·throughput 없음)".into()),
        },
        _ => (Value::Null, "absent(warm 결과 판독 불가)".into()),
    }
}

/// The aggregate of a multi-endpoint lite. Per member: verdict (from its raw — the single authority), the child's exit,
/// the warm gen tok/s; aggregate: the worst verdict by [`AGGREGATE_PRIORITY`] and, when every member has a figure,
/// the summed gen tok/s (`simultaneous` = concurrent throughput; `sequential` = sum of solo figures, labelled so).
pub fn aggregate_lite(mode: &str, cell: &str, members: &[Member]) -> Result<(Value, i64), String> {
    if !LOAD_MODES.contains(&mode) {
        return Err(format!("mode={mode:?} — sequential|simultaneous"));
    }
    if members.len() < 2 {
        return Err("다중 엔드포인트 집계는 멤버 2개 이상이다".into());
    }
    let mut rows = Vec::with_capacity(members.len());
    let mut worst: Option<usize> = None;
    let mut total = 0.0f64;
    let mut total_complete = true;
    for member in members {
        let verdict = member
            .raw
            .as_ref()
            .and_then(|r| r.get("lite_verdict"))
            .and_then(Value::as_str)
            .and_then(|v| AGGREGATE_PRIORITY.into_iter().find(|known| known.label() == v));
        let (effective, verdict_source) = match verdict {
            Some(v) => (v, "raw#lite_verdict"),
            None => (LiteVerdict::MeasurementPathFailed, "raw 부재·어휘 밖 — 불통과로 읽음(부재 ≠ 통과)"),
        };
        let rank = AGGREGATE_PRIORITY.iter().position(|known| *known == effective).expect("vocabulary");
        worst = Some(worst.map_or(rank, |w| w.min(rank)));
        let (tps, tps_source) = member.raw.as_ref().map_or((Value::Null, "absent(raw 없음)".to_string()), member_gen_tps);
        match tps.as_f64() {
            Some(v) => total += v,
            None => total_complete = false,
        }
        let provenance = member
            .raw
            .as_ref()
            .and_then(|r| r.get("provenance"))
            .cloned()
            .unwrap_or_else(|| json!("measured"));
        rows.push(json!({
            "config": member.config, "raw": member.raw_path, "host_endpoint": member.raw.as_ref().and_then(|r| r.get("host_endpoint")).cloned(),
            "lite_verdict": effective.label(), "lite_verdict_source": verdict_source, "child_exit": member.exit,
            "gen_tps": tps, "gen_tps_source": tps_source, "provenance": provenance,
        }));
    }
    let worst = AGGREGATE_PRIORITY[worst.expect("two members")];
    let (verdict, exit) = (worst.label(), worst.exit_code());
    let total_value = if total_complete { json!((total * 100.0).round() / 100.0) } else { Value::Null };
    let total_source = if !total_complete {
        "absent(멤버 중 gen_tps 없음 — 합산하지 않는다)".to_string()
    } else if mode == "simultaneous" {
        "Σ member gen_tps(동시 부하 · 엔드포인트당 동시성 1)".to_string()
    } else {
        "Σ member gen_tps(순차 단독 측정의 합 — 동시 처리량이 아니다)".to_string()
    };
    Ok((
        json!({
            "judge": "bench_signals.aggregate",
            "cell": cell,
            "mode": mode,
            "per_endpoint_load": {"max_concurrency": 1, "random_input_len": 512, "random_output_len": 128, "ignore_eos": true,
                                  "source": "lite_bench.sh _bench(엔드포인트마다 단일 lite 와 같은 부하)"},
            "members": rows,
            "lite_verdict": verdict,
            "lite_exit": exit,
            "lite_verdict_source": "worst member by AGGREGATE_PRIORITY(measurement_path_failed > server_failed > thermal_kill > PASS)",
            "total_gen_tps": total_value,
            "total_gen_tps_source": total_source,
        }),
        exit,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn full(id: &str, value: f64, band: f64) -> Value {
        json!({"id": id, "value": value, "repeats_completed": 3, "repro_band_pct": band, "bench_mode": "full"})
    }
    fn input(authority: &str, rounds: Vec<Vec<Value>>) -> Value {
        let rounds: Vec<Value> = rounds
            .into_iter()
            .enumerate()
            .map(|(i, c)| json!({"round": format!("r{}", i + 1), "candidates": c}))
            .collect();
        json!({"authority": authority, "metric": "decode_tps", "direction": "higher", "rounds": rounds})
    }

    #[test]
    fn two_non_improving_rounds_stall_with_best_so_far() {
        let out = judge_stall(&input(
            "explicit",
            vec![vec![full("a", 30.0, 2.0)], vec![full("b", 30.3, 2.0)], vec![full("c", 30.5, 2.0)]],
        ))
        .unwrap();
        assert_eq!(out["verdict"], "bench_stall");
        assert_eq!(out["stop_reason"], "bench_stall");
        assert_eq!(out["resumable"], true);
        assert_eq!(out["best_so_far"]["id"], "a");
        assert_eq!(out["non_improving_streak"], 2);
    }

    #[test]
    fn gain_equal_to_band_is_not_an_improvement_and_above_is() {
        // 64 → 80 is exactly 25 % (binary-exact): not strictly greater → no update.
        let out = judge_stall(&input("weak", vec![vec![full("a", 64.0, 25.0)], vec![full("b", 80.0, 25.0)]])).unwrap();
        assert_eq!(out["rounds"][1]["improved"], false);
        assert_eq!(out["verdict"], "continue");
        // 64 → 80.5 clears the band.
        let out = judge_stall(&input("weak", vec![vec![full("a", 64.0, 25.0)], vec![full("b", 80.5, 25.0)]])).unwrap();
        assert_eq!(out["rounds"][1]["improved"], true);
        assert_eq!(out["best_so_far"]["id"], "b");
    }

    #[test]
    fn the_wider_band_of_incumbent_and_candidate_rules() {
        // incumbent band 5 %, candidate band 1 %: a 3 % gain is noise of the incumbent.
        let out = judge_stall(&input("explicit", vec![vec![full("a", 100.0, 5.0)], vec![full("b", 103.0, 1.0)]])).unwrap();
        assert_eq!(out["rounds"][1]["candidates"][0]["threshold_pct"], 5.0);
        assert_eq!(out["rounds"][1]["improved"], false);
    }

    #[test]
    fn one_rounding_step_with_zero_bands_is_not_a_gain() {
        // live 2026-12-09: three runs rounded to one value (band 0) then a one-quantum move 13.08 → 13.09.
        let out = judge_stall(&input("weak", vec![vec![full("a", 13.08, 0.0)], vec![full("b", 13.09, 0.0764)], vec![full("c", 13.08, 0.0)]]))
            .unwrap();
        assert_eq!(out["rounds"][1]["improved"], false, "{}", out["rounds"][1]);
        assert_eq!(out["verdict"], "bench_stall");
        // a one-quantum step whose float difference exceeds the quantum (0.31 − 0.30 > 0.01) is still one step
        let out = judge_stall(&input("weak", vec![vec![full("a", 0.30, 0.0)], vec![full("b", 0.31, 0.0)]])).unwrap();
        assert_eq!(out["rounds"][1]["improved"], false, "{}", out["rounds"][1]);
        // two quanta clear the floor
        let out = judge_stall(&input("weak", vec![vec![full("a", 13.08, 0.0)], vec![full("b", 13.10, 0.0)]])).unwrap();
        assert_eq!(out["rounds"][1]["improved"], true);
        // another metric has no known resolution unless the candidate declares one
        let mut i = input("weak", vec![vec![full("a", 13.08, 0.0)], vec![full("b", 13.09, 0.0)]]);
        i["metric"] = json!("other");
        assert_eq!(judge_stall(&i).unwrap()["rounds"][1]["improved"], true);
        let mut declared = full("b", 13.09, 0.0);
        declared["value_resolution"] = json!(0.01);
        let mut i = input("weak", vec![vec![full("a", 13.08, 0.0)], vec![declared]]);
        i["metric"] = json!("other");
        assert_eq!(judge_stall(&i).unwrap()["rounds"][1]["improved"], false);
    }

    #[test]
    fn an_improvement_resets_the_streak() {
        let out = judge_stall(&input(
            "explicit",
            vec![vec![full("a", 30.0, 1.0)], vec![full("b", 30.1, 1.0)], vec![full("c", 33.0, 1.0)], vec![full("d", 33.1, 1.0)]],
        ))
        .unwrap();
        assert_eq!(out["verdict"], "continue");
        assert_eq!(out["non_improving_streak"], 1);
        assert_eq!(out["best_so_far"]["id"], "c");
    }

    #[test]
    fn lite_single_points_and_short_repeats_never_move_best() {
        let lite = json!({"id": "l", "value": 99.0, "bench_mode": "lite"});
        let two = json!({"id": "t", "value": 99.0, "repeats_completed": 2, "repro_band_pct": 1.0, "bench_mode": "full"});
        let no_band = json!({"id": "n", "value": 99.0, "repeats_completed": 3, "repro_band_pct": null});
        let out = judge_stall(&input("explicit", vec![vec![full("a", 30.0, 1.0)], vec![lite, two], vec![no_band]])).unwrap();
        assert_eq!(out["best_so_far"]["id"], "a");
        assert_eq!(out["verdict"], "bench_stall");
        let excluded = &out["rounds"][1]["candidates"];
        assert_eq!(excluded[0]["eligible"], false);
        assert!(excluded[0]["excluded_reason"].as_str().unwrap().contains("lite"));
        assert_eq!(excluded[1]["eligible"], false);
    }

    #[test]
    fn rounds_with_only_lite_and_no_best_still_stall_honestly() {
        let lite = json!({"id": "l", "value": 50.0, "bench_mode": "lite"});
        let out = judge_stall(&input("explicit", vec![vec![lite.clone()], vec![lite]])).unwrap();
        assert_eq!(out["verdict"], "bench_stall");
        assert_eq!(out["best_so_far"], Value::Null);
    }

    #[test]
    fn explore_authority_is_exempt() {
        let out = judge_stall(&input(
            "explore",
            vec![vec![full("a", 30.0, 2.0)], vec![full("b", 30.0, 2.0)], vec![full("c", 30.0, 2.0)]],
        ))
        .unwrap();
        assert_eq!(out["verdict"], "not_applicable");
        assert_eq!(out["stop_reason"], Value::Null);
        assert_eq!(out["best_so_far"]["id"], "a");
    }

    #[test]
    fn lower_is_better_metrics_and_input_refusals() {
        let mut doc = input("explicit", vec![vec![full("a", 100.0, 1.0)], vec![full("b", 90.0, 1.0)]]);
        doc["direction"] = json!("lower");
        doc["metric"] = json!("ttft_ms_median");
        let out = judge_stall(&doc).unwrap();
        assert_eq!(out["best_so_far"]["id"], "b");
        doc["direction"] = json!("up");
        assert!(judge_stall(&doc).is_err());
        assert!(judge_stall(&json!({"authority": "nope", "metric": "m", "direction": "higher", "rounds": []})).is_err());
        assert!(judge_stall(&json!({"authority": "weak", "direction": "higher", "rounds": []})).is_err());
    }

    fn raw_failed() -> Value {
        json!({"lite_verdict": "server_failed", "lite_verdict_reasons": ["x"],
               "measured_utc": "2026-12-09T10:00:00Z", "measured_end_utc": "2026-12-09T10:05:00Z",
               "kill_identities": ["vllm-qwen", "qwen3-4b-e2e-v035"]})
    }
    fn events(lines: &[&str]) -> Vec<EventsFile> {
        vec![EventsFile { path: "docs/logs/main/events/thermal.jsonl".into(), lines: lines.iter().map(|l| l.to_string()).collect() }]
    }

    #[test]
    fn thermal_kill_of_this_model_in_window_is_separated_from_server_failed() {
        let mut raw = raw_failed();
        let ev = events(&[r#"{"ts":"2026-12-09T10:02:00Z","kind":"thermal_kill","source":"thermal_watchdog","mode":"armed","soc_c":99,"model":"vllm-qwen"}"#]);
        let verdict = apply_server_death(&mut raw, Some(&ev), "docs/logs/main/events");
        assert_eq!(verdict, "thermal_kill");
        assert_eq!(raw["lite_verdict"], "thermal_kill");
        assert_eq!(raw["lite_exit"], 9);
        assert_eq!(raw["server_death"]["cause"], "thermal_kill");
        assert_eq!(raw["server_death"]["matched_identity"], "vllm-qwen");
    }

    #[test]
    fn other_model_outside_window_or_dry_run_stays_server_failed() {
        let mut raw = raw_failed();
        let ev = events(&[
            r#"{"ts":"2026-12-09T10:02:00Z","kind":"thermal_kill","mode":"armed","model":"vllm-granite"}"#,
            r#"{"ts":"2026-12-09T10:06:00Z","kind":"thermal_kill","mode":"armed","model":"vllm-qwen"}"#,
            r#"{"ts":"2026-12-09T10:03:00Z","kind":"thermal_kill","mode":"dry-run","model":"vllm-qwen"}"#,
            r#"{"ts":"2026-12-09T10:03:00Z","kind":"thermal_trip_nomatch","mode":"armed"}"#,
            "not json",
        ]);
        assert_eq!(apply_server_death(&mut raw, Some(&ev), "d"), "server_failed");
        assert_eq!(raw["lite_verdict"], "server_failed");
        assert_eq!(raw["server_death"]["cause"], "no_thermal_kill_event");
        assert_eq!(raw["server_death"]["unreadable_lines"], 1);
    }

    #[test]
    fn absent_event_source_or_unattributable_kill_is_unresolved_not_guessed() {
        let mut raw = raw_failed();
        assert_eq!(apply_server_death(&mut raw, None, "d"), "server_failed");
        assert_eq!(raw["server_death"]["cause"], "unresolved");
        assert_eq!(raw["server_death"]["provenance"], "unresolved");
        let mut raw = raw_failed();
        let ev = events(&[r#"{"ts":"2026-12-09T10:02:00Z","kind":"thermal_kill","mode":"armed","soc_c":99}"#]);
        assert_eq!(apply_server_death(&mut raw, Some(&ev), "d"), "server_failed");
        assert_eq!(raw["server_death"]["cause"], "unresolved");
        let mut raw = raw_failed();
        raw.as_object_mut().unwrap().remove("measured_end_utc");
        apply_server_death(&mut raw, Some(&events(&[])), "d");
        assert_eq!(raw["server_death"]["cause"], "unresolved");
    }

    #[test]
    fn non_server_failed_raws_are_untouched() {
        let mut raw = json!({"lite_verdict": "PASS"});
        assert_eq!(apply_server_death(&mut raw, None, "d"), "PASS");
        assert!(raw.get("server_death").is_none());
    }

    #[test]
    fn instant_keys_order_and_reject_other_shapes() {
        assert!(instant_key("2026-12-09T10:00:00Z") < instant_key("2026-12-09T10:00:00.5Z"));
        assert_eq!(instant_key("2026-12-09T10:00:00+00:00"), instant_key("2026-12-09T10:00:00Z"));
        assert_eq!(instant_key("2026-12-09 10:00:00Z"), None);
        assert_eq!(instant_key("2026-12-09T10:00:00+09:00"), None);
    }

    fn mock_member(dir: &std::path::Path, config: &str, verdict: &str, tpot: Option<f64>) -> Member {
        let warm = dir.join(format!("warm_{config}.json"));
        if let Some(t) = tpot {
            std::fs::write(&warm, json!({"median_tpot_ms": t}).to_string()).unwrap();
        }
        let raw = json!({"lite_verdict": verdict, "bench_warm_json": warm.to_string_lossy(),
                         "host_endpoint": format!("http://127.0.0.1:0/{config}"), "provenance": "mock"});
        Member { config: config.into(), raw_path: format!("{config}.json"), raw: Some(raw), exit: 0 }
    }

    #[test]
    fn aggregate_takes_worst_verdict_and_sums_when_complete() {
        let dir = std::env::temp_dir().join(format!("bench_signals_agg_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let members = vec![mock_member(&dir, "a", "PASS", Some(20.0)), mock_member(&dir, "b", "PASS", Some(40.0))];
        let (doc, exit) = aggregate_lite("simultaneous", "cc", &members).unwrap();
        assert_eq!((doc["lite_verdict"].as_str(), exit), (Some("PASS"), 0));
        assert_eq!(doc["total_gen_tps"], 75.0);
        assert_eq!(doc["members"][0]["provenance"], "mock");
        let members = vec![
            mock_member(&dir, "a", "thermal_kill", Some(20.0)),
            mock_member(&dir, "b2", "server_failed", None),
            mock_member(&dir, "c", "PASS", Some(40.0)),
        ];
        let (doc, exit) = aggregate_lite("sequential", "cc", &members).unwrap();
        assert_eq!((doc["lite_verdict"].as_str(), exit), (Some("server_failed"), 7));
        assert_eq!(doc["total_gen_tps"], Value::Null);
        let mut missing = mock_member(&dir, "z", "PASS", Some(1.0));
        missing.raw = None;
        let members = vec![mock_member(&dir, "a", "thermal_kill", Some(1.0)), missing];
        let (doc, exit) = aggregate_lite("simultaneous", "cc", &members).unwrap();
        assert_eq!((doc["lite_verdict"].as_str(), exit), (Some("measurement_path_failed"), 6));
        let members = vec![mock_member(&dir, "a", "thermal_kill", Some(1.0)), mock_member(&dir, "b", "PASS", Some(1.0))];
        assert_eq!(aggregate_lite("simultaneous", "cc", &members).unwrap().1, 9);
        assert!(aggregate_lite("parallel", "cc", &members).is_err());
        assert!(aggregate_lite("simultaneous", "cc", &members[..1]).is_err());
        std::fs::remove_dir_all(&dir).ok();
    }
}
