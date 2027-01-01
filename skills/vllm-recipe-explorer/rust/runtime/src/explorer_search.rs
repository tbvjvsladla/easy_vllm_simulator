//! The explorer's own search contract (plan_26120919 §2 지문·진행측도·explorer 정지 · lane A): what the trial loop counts as the
//! same next attempt, which moves count as progress, and why it stops. There is no count cap of any kind: the loop ends only on
//! a content signal, and every signal carries its evidence.
//!
//! - **Fingerprint** ([`EXPLORER_KNOBS`]): the rendered knob tuple of a candidate lockset plus the previous result class (the
//!   common principle of `agent_runtime_support::fingerprint`). The KV clamp enters as whole blocks
//!   (`floor(clamp / bytes_per_block)`); `bytes_per_block` is frozen at its first value in a run ([`BlockBasis`], measured when
//!   the first trial measured the pool, the per-token formula otherwise) and carries its provenance. Measured floats never enter.
//!   The campaign receipt key (`campaign_init --identity-op receipt`) derives its knob tuple from this same declaration.
//! - **Progress measure** ([`check_transition`]): the KV clamp moves only up (bound = the declared budget ceiling before a
//!   measurement, `max_safe` after; minimum step one block) and the derived batch (`max_num_seqs`) only down (floor 1, step 1).
//!   Setting a first clamp or a first batch is the starting point, not a move against the measure. A move against it is an
//!   oscillation, an evidenced `fingerprint_recurrence` stop. [`remaining_bound_proof`] writes the distance to each bound in
//!   minimum steps for every trial: a progress proof (the sum can only shrink), not a cap.
//! - **Stops** ([`Search`]): (i) every axis/direction the class allows is refuted (`axes_exhausted`), (ii) the exact same
//!   fingerprint comes back or the next candidate equals the one just run (`fingerprint_recurrence`), (iii) the formula proves
//!   the cell does not fit (`vram_infeasible`, only with [`infeasibility_proof`]). A partial match (the same failure class after
//!   moving an axis, the moved axes left out) refutes that axis in that direction (`rejected_axes`) and the search goes on; the
//!   same kind of host kill after a move is `host_kill_recurrence` (a first-trial kill is the normal budget probe). An unknown
//!   failure first runs the reference recovery ([`recover_unknown`], step ① of serving-closeout); without a class that has an
//!   adjustable axis it is `unknown_unresolved`. A missing measurement the harness should have produced is `harness_deficit`.
//!
//! Nothing here reads a file, a clock or a process.

use crate::escalation::HOST_PLANE_SIGNS;
use agent_runtime_support::fingerprint::{self, Exclusion, Spec, StopReason};
use agent_runtime_support::serde_json::{json, Map, Value};

const GIB: f64 = 1073741824.0;

/// The explorer's fingerprint declaration: the rendered knob tuple, in order. `kv_blocks` is the clamp in frozen blocks;
/// `max_num_seqs` is the lockset `batch`; `kv_cache_dtype` the lockset `kv_cache_quant`. The campaign receipt key uses the same
/// list (one declaration, the explorer's).
pub const EXPLORER_KNOBS: Spec = Spec {
    owner: "vllm-recipe-explorer",
    fields: &[
        "quantization",
        "max_model_len",
        "max_num_seqs",
        "kv_blocks",
        "kv_cache_dtype",
        "gpu_memory_utilization",
        "tensor_parallel_size",
        "attention_backend",
        "tool_call_parser",
        "reasoning_parser",
        "moe_backend",
        "serve_env",
        "variant",
        // Served inputs too: without them two candidates that differ only in the execution shape or a declared serve flag
        // (e.g. `speculative-config` k=15 → k=7) fingerprint alike and the second is stopped as `fingerprint_recurrence`
        // (camp-26123121 · 2027-01-01). The object is canonicalised (keys sorted) by the fingerprint encoder.
        "enforce_eager",
        "serve_flags",
    ],
    excluded: &[
        ("kv_cache_memory_bytes", Exclusion::MeasuredFloat),
        ("weights_gib", Exclusion::MeasuredFloat),
        ("non_kv_overhead_gib", Exclusion::MeasuredFloat),
        ("kv_cache_gib", Exclusion::MeasuredFloat),
        ("decode_tps", Exclusion::MeasuredFloat),
        ("observed_usage_bytes", Exclusion::MeasuredFloat),
        ("trial", Exclusion::MonotonicCounter),
    ],
};

/// The lockset key each fingerprint field is read from (the same name unless listed).
const LOCKSET_KEY: [(&str, &str); 2] = [("max_num_seqs", "batch"), ("kv_cache_dtype", "kv_cache_quant")];

/// The knob values of a candidate lockset by fingerprint field name, with the clamp still in bytes under
/// `kv_cache_memory_bytes` (the field [`with_blocks`] converts). Fields the lockset does not carry are `null`.
pub fn lockset_knobs(cand: &Map<String, Value>) -> Map<String, Value> {
    let mut out = Map::new();
    for field in EXPLORER_KNOBS.fields {
        if *field == "kv_blocks" {
            continue;
        }
        let key = LOCKSET_KEY
            .iter()
            .find(|(f, _)| f == field)
            .map_or(*field, |(_, k)| *k);
        out.insert((*field).to_string(), cand.get(key).cloned().unwrap_or(Value::Null));
    }
    out.insert(
        "kv_cache_memory_bytes".into(),
        cand.get("kv_cache_memory_bytes").cloned().unwrap_or(Value::Null),
    );
    out
}

/// The frozen KV block size of one run, with where it came from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlockBasis {
    pub bytes_per_block: u64,
    pub provenance: String,
}

impl BlockBasis {
    /// The block size from a measured pool: `kv_cache_gib × GiB ÷ kv_cache_tokens × block_tokens` (a block of one token when the
    /// engine did not print its block size). `None` without a usable measurement.
    pub fn measured(kv_cache_gib: f64, kv_cache_tokens: i64, block_tokens: Option<i64>, trial: i64) -> Option<Self> {
        if !(kv_cache_gib > 0.0) || kv_cache_tokens <= 0 {
            return None;
        }
        let block = block_tokens.filter(|b| *b > 0);
        let bytes = (kv_cache_gib * GIB / kv_cache_tokens as f64 * block.unwrap_or(1) as f64).floor() as u64;
        (bytes > 0).then(|| Self {
            bytes_per_block: bytes,
            provenance: format!(
                "measured:trial{trial:02} kv_cache_gib {kv_cache_gib} ÷ kv_cache_tokens {kv_cache_tokens} × block {}",
                block.map_or("1(엔진 블록 크기 미보고 → 1토큰 블록)".to_string(), |b| b.to_string())
            ),
        })
    }

    /// The block size from the per-token KV formula (no measurement yet): `formula_bytes_one_token × block_tokens`.
    pub fn formula(formula_bytes_one_token: i64, block_tokens: Option<i64>) -> Option<Self> {
        let block = block_tokens.filter(|b| *b > 0).unwrap_or(1);
        let bytes = u64::try_from(formula_bytes_one_token).ok()?.checked_mul(block as u64)?;
        (bytes > 0).then(|| Self {
            bytes_per_block: bytes,
            provenance: format!("formula:required_kv_bytes(1 token) {formula_bytes_one_token} × block {block}"),
        })
    }

    pub fn report(&self) -> Value {
        json!({"bytes_per_block": self.bytes_per_block, "bytes_per_block_source": self.provenance})
    }
}

/// The knob map with the clamp as whole blocks (`kv_blocks`), the byte count removed.
pub fn with_blocks(knobs: &Map<String, Value>, basis: &BlockBasis) -> Map<String, Value> {
    let mut out = knobs.clone();
    let clamp = out.remove("kv_cache_memory_bytes").and_then(|v| v.as_u64());
    out.insert(
        "kv_blocks".into(),
        clamp
            .and_then(|bytes| fingerprint::kv_blocks(bytes, basis.bytes_per_block))
            .map_or(Value::Null, Value::from),
    );
    out
}

/// Fields a stamped cell lockset does not carry because they are declared for the whole cell, not searched: the deployment gmu
/// (declared, re-injected each run) and the TP (the manifest's). Two served inputs of one cell never differ in them.
pub const CELL_DECLARED: [&str; 2] = ["gpu_memory_utilization", "tensor_parallel_size"];

/// Whether two lockset knob maps of one cell are the same served input once their clamps are in the same blocks (the
/// cell-declared fields left out).
pub fn same_served_input(a: &Map<String, Value>, b: &Map<String, Value>, basis: &BlockBasis) -> bool {
    let searched = |m: &Map<String, Value>| -> Vec<(String, Value)> {
        EXPLORER_KNOBS
            .tuple(&with_blocks(m, basis))
            .into_iter()
            .filter(|(name, _)| !CELL_DECLARED.contains(&name.as_str()))
            .collect()
    };
    searched(a) == searched(b)
}

/// The exact served input of a lockset knob map as a digest (`lite1:`; clamp in bytes, cell-declared fields left out). The
/// campaign writer records a lite ② failure with it: it has no run's frozen block size, so it keeps the exact form and the
/// explorer compares in blocks ([`same_served_input`]).
pub fn served_input_digest(knobs: &Map<String, Value>) -> String {
    let mut fields: Vec<(String, Value)> = EXPLORER_KNOBS
        .tuple(knobs)
        .into_iter()
        .filter(|(name, _)| name != "kv_blocks" && !CELL_DECLARED.contains(&name.as_str()))
        .collect();
    fields.push((
        "kv_cache_memory_bytes".into(),
        knobs.get("kv_cache_memory_bytes").cloned().unwrap_or(Value::Null),
    ));
    fingerprint::digest_fields("lite1", &fields)
}

// ── axes and the progress measure ───────────────────────────────────────────────────────────────

/// The explorer's axes and the one direction each is searched in. gmu (declared 0.90), max_model_len (the cell lock) and the
/// quantization are not explorer axes: changing them is a person's new cell.
pub const PROGRESS_AXES: [(&str, &str); 2] = [("kv_blocks", "up"), ("max_num_seqs", "down")];
/// The categorical axes walked down their declared fallback lists (refuted when the list is exhausted).
pub const FALLBACK_AXES: [&str; 3] = ["attention_backend", "tool_call_parser", "reasoning_parser"];
/// The minimum step of each progress axis (one block · one sequence).
pub const MIN_STEP: i64 = 1;

/// The fields that differ between two knob maps (both with blocks), each with the direction of the move: `up`/`down` for a
/// number (a first clamp or a first batch is `down`: from the engine taking everything / its default to a declared value),
/// `down` for a fallback axis (down its list).
pub fn changed_axes(prev: &Map<String, Value>, next: &Map<String, Value>) -> Vec<(String, &'static str)> {
    let mut out = Vec::new();
    for field in EXPLORER_KNOBS.fields {
        let (a, b) = (prev.get(*field).unwrap_or(&Value::Null), next.get(*field).unwrap_or(&Value::Null));
        if a == b {
            continue;
        }
        let dir = match (a.as_f64(), b.as_f64()) {
            (Some(x), Some(y)) if y > x => "up",
            (Some(_), Some(_)) => "down",
            (None, Some(_)) => "down",
            (Some(_), None) => "up",
            _ => "down",
        };
        out.push(((*field).to_string(), dir));
    }
    out
}

/// A move against the progress measure.
#[derive(Clone, Debug, PartialEq)]
pub struct Oscillation {
    pub axis: &'static str,
    pub from: Value,
    pub to: Value,
    pub why: &'static str,
}

impl Oscillation {
    pub fn report(&self) -> Value {
        json!({"axis": self.axis, "from": self.from, "to": self.to, "why": self.why})
    }
}

/// The progress check of one transition (knob maps with blocks): a set clamp never goes down or back to unclamped; a set batch
/// never goes up or back to the engine default.
pub fn check_transition(prev: &Map<String, Value>, next: &Map<String, Value>) -> Result<(), Oscillation> {
    let get = |m: &Map<String, Value>, k: &str| m.get(k).cloned().unwrap_or(Value::Null);
    let (kv_a, kv_b) = (get(prev, "kv_blocks"), get(next, "kv_blocks"));
    match (kv_a.as_u64(), kv_b.as_u64()) {
        (Some(a), Some(b)) if b < a => {
            return Err(Oscillation { axis: "kv_blocks", from: kv_a, to: kv_b, why: "KV 클램프 축은 상향 단조다(하향 = 진동)" })
        }
        (Some(_), None) => {
            return Err(Oscillation { axis: "kv_blocks", from: kv_a, to: kv_b, why: "설정된 클램프를 해제하는 것은 진동이다" })
        }
        _ => {}
    }
    let (b_a, b_b) = (get(prev, "max_num_seqs"), get(next, "max_num_seqs"));
    match (b_a.as_i64(), b_b.as_i64()) {
        (Some(a), Some(b)) if b > a => {
            return Err(Oscillation { axis: "max_num_seqs", from: b_a, to: b_b, why: "batch 축은 하향 단조다(상향 = 진동)" })
        }
        (Some(_), None) => {
            return Err(Oscillation { axis: "max_num_seqs", from: b_a, to: b_b, why: "설정된 batch 를 엔진 기본값으로 되돌리는 것은 진동이다" })
        }
        (_, Some(b)) if b < 1 => {
            return Err(Oscillation { axis: "max_num_seqs", from: b_a, to: b_b, why: "batch 하한은 1 이다" })
        }
        _ => {}
    }
    Ok(())
}

/// The KV bound of the progress measure: before a measurement the declared budget ceiling, after it the measured `max_safe`.
#[derive(Clone, Debug, PartialEq)]
pub struct KvBound {
    pub bytes: i64,
    pub source: String,
}

/// `remaining_bound_proof` of one trial (knob map with blocks): for each progress axis its distance to the bound in minimum steps.
/// It is evidence that the search moves toward a bound (the sum can only shrink under [`check_transition`]), not a cap: no
/// branch reads it to stop.
pub fn remaining_bound_proof(knobs: &Map<String, Value>, kv_bound: &KvBound, basis: &BlockBasis) -> Value {
    let bound_blocks = u64::try_from(kv_bound.bytes.max(0)).unwrap_or(0) / basis.bytes_per_block;
    let kv = match knobs.get("kv_blocks").and_then(Value::as_u64) {
        Some(blocks) => json!({
            "blocks": blocks, "bound_blocks": bound_blocks, "bound_source": kv_bound.source, "direction": "up",
            "min_step_blocks": MIN_STEP, "remaining_steps": bound_blocks.saturating_sub(blocks),
        }),
        None => json!({
            "blocks": null, "bound_blocks": bound_blocks, "bound_source": kv_bound.source, "direction": "up",
            "min_step_blocks": MIN_STEP, "remaining_steps": null, "note": "클램프 미설정(측정 트라이얼) — 첫 클램프가 출발점이다",
        }),
    };
    let batch = match knobs.get("max_num_seqs").and_then(Value::as_i64) {
        Some(b) => json!({"value": b, "bound": 1, "direction": "down", "min_step": MIN_STEP, "remaining_steps": (b - 1).max(0)}),
        None => json!({"value": null, "bound": 1, "direction": "down", "min_step": MIN_STEP, "remaining_steps": null,
            "note": "batch 미설정(엔진 기본값) — 첫 산출이 출발점이다"}),
    };
    json!({
        "kv_blocks": kv, "max_num_seqs": batch, "block_basis": basis.report(),
        "kind": "progress_proof", "note": "상계까지의 거리 ÷ 최소 보폭 — 진행 증명이지 횟수 cap 이 아니다(어떤 분기도 이 값으로 멈추지 않는다)",
    })
}

// ── stop evidence ───────────────────────────────────────────────────────────────────────────────

/// The arithmetic behind a `vram_infeasible` stop: `weights + overhead + min_kv(declared context) > budget × gmu`, in bytes
/// per card. `None` when the inequality does not hold or a number is missing (then it is not a proof).
#[allow(clippy::too_many_arguments)]
pub fn infeasibility_proof(
    required_kv_bytes: Option<i64>,
    max_safe_kv_bytes: Option<i64>,
    weights_gib: Option<f64>,
    overhead_gib: Option<f64>,
    budget_gib: f64,
    gmu: f64,
    tp_divisor: i64,
    source: &str,
) -> Option<Value> {
    let (required, max_safe) = (required_kv_bytes?, max_safe_kv_bytes?);
    if required <= max_safe {
        return None;
    }
    let ceiling = (budget_gib * gmu * GIB) as i64;
    Some(json!({
        "inequality": "weights + overhead + min_kv(declared context) > budget × gmu (per card)",
        "min_kv_bytes": required, "max_safe_kv_bytes": max_safe, "ceiling_bytes": ceiling,
        "weights_gib": weights_gib, "overhead_gib": overhead_gib, "tp_divisor": tp_divisor,
        "budget_gib": budget_gib, "gmu": gmu, "holds": true, "provenance": source,
    }))
}

/// The classifier's structural form: measured `weights + overhead > budget × margin` (any KV ≥ 0 only adds).
pub fn resident_proof(weights_gib: Option<f64>, overhead_gib: Option<f64>, budget_gib: f64, margin: f64, source: &str) -> Option<Value> {
    let (w, o) = (weights_gib?, overhead_gib?);
    let ceiling = budget_gib * margin;
    (w + o > ceiling).then(|| {
        json!({
            "inequality": "weights + overhead + min_kv(≥0) > budget × margin",
            "weights_gib": w, "overhead_gib": o, "min_kv_gib": 0, "ceiling_gib": ceiling,
            "budget_gib": budget_gib, "margin": margin, "holds": true, "provenance": source,
        })
    })
}

/// The kind of host kill a trial ended with, in the escalation predicate's host-plane vocabulary (`HOST_PLANE_SIGNS`): the
/// classifier's external-termination shape (KV taken, no exception, no OOM signature) is a host watcher's container kill.
pub fn host_kill_kind(external_termination: bool) -> Option<&'static str> {
    external_termination
        .then(|| HOST_PLANE_SIGNS.iter().find(|(k, _)| *k == "docker_kill").map(|(k, _)| *k))
        .flatten()
}

/// What the reference recovery found for an unknown failure.
#[derive(Clone, Debug, PartialEq)]
pub struct Recovery {
    pub step: &'static str,
    pub proposed_class: &'static str,
    pub axis: &'static str,
    pub evidence: String,
}

impl Recovery {
    pub fn report(&self) -> Value {
        json!({"step": self.step, "proposed_class": self.proposed_class, "axis": self.axis, "evidence": self.evidence})
    }
}

/// serving-closeout ① (the whole `trialNN_vllm.log`, not the classifier's excerpt): a known engine statement with an adjustable
/// axis. ②–⑤ (model config, image registry grep, vLLM source, external cross-check) are the agent's before it resumes an
/// `unknown_unresolved` checkpoint.
pub fn recover_unknown(full_log: &str) -> Option<Recovery> {
    if let Some((seqs, blocks)) = crate::vllm_log::mamba_block_limit(full_log) {
        return Some(Recovery {
            step: "① trial log",
            proposed_class: "mamba_rejection",
            axis: "max_num_seqs",
            evidence: format!("max_num_seqs ({seqs}) > Mamba 캐시 블록 ({blocks})"),
        });
    }
    if let Some(sf) = crate::vllm_log::one_request_shortfall(full_log) {
        return Some(Recovery {
            step: "① trial log",
            proposed_class: "vram_oom",
            axis: "kv_blocks",
            evidence: format!("1건 KV {} GiB 필요 > 가용 {} GiB", sf.needed_gib, sf.available_gib),
        });
    }
    crate::classifier::OOM_SIGNATURES
        .iter()
        .find(|sig| full_log.contains(**sig))
        .map(|sig| Recovery {
            step: "① trial log",
            proposed_class: "vram_oom",
            axis: "kv_blocks",
            evidence: format!("전체 로그 OOM 시그니처 '{sig}'"),
        })
}

/// The serving-closeout steps left to the agent when ① found nothing (the checkpoint says them).
pub const RECOVERY_REMAINING: &str = "② 모델 config.json/chat_template · ③ 이미지 vLLM 버전 + 레지스트리 정적 grep · ④ vLLM oracle 소스 · ⑤ 외부 교차검증(메인) — serving-closeout §1 · 조정 축 있는 클래스를 찾으면 사람 승인 재개";

// ── the search state ────────────────────────────────────────────────────────────────────────────

/// One trial as the search sees it: its knob map (with blocks), its result class, and its host kill kind.
#[derive(Clone, Debug)]
pub struct TrialMark {
    pub trial: i64,
    pub knobs: Map<String, Value>,
    pub class: String,
    pub host_kill: Option<&'static str>,
}

/// A refuted axis/direction with its evidence.
#[derive(Clone, Debug, PartialEq)]
pub struct Rejected {
    pub axis: String,
    pub direction: &'static str,
    pub trial: i64,
    pub failure_class: String,
    pub partial_fingerprint: String,
}

impl Rejected {
    pub fn report(&self) -> Value {
        json!({"axis": self.axis, "direction": self.direction, "trial": self.trial, "failure_class": self.failure_class,
            "partial_fingerprint": self.partial_fingerprint})
    }
}

/// An evidenced stop.
#[derive(Clone, Debug, PartialEq)]
pub struct Stopped {
    pub reason: StopReason,
    pub note: String,
    pub evidence: Value,
}

/// The search over one run: decisions seen, refuted axes, the last trial. Inside a campaign cell the decisions of the cell's
/// earlier attempts ([`prior_decisions`] over the cell trial ledger, injected lines included) and the refuted axes still in
/// force on the cell identity ledger are preloaded, so a recurrence across runs is judged exactly like one inside a run.
#[derive(Debug, Default)]
pub struct Search {
    decisions: Vec<String>,
    /// Decision fingerprints of the cell's earlier runs (the cell trial ledger), kept apart for the stop's evidence.
    prior: Vec<String>,
    pub rejected: Vec<Rejected>,
    last: Option<TrialMark>,
    pub fingerprints: Vec<Value>,
}

/// The decision fingerprint of a trial: the knob map it is about to run (clamp in blocks) plus the class of the result that
/// produced it (`None` for the first trial of a run). Measured floats never enter (the common principle drops them).
pub fn decision_fingerprint(knobs: &Map<String, Value>, previous_class: Option<&str>) -> String {
    digest(knobs, previous_class, &[])
}

/// The decision fingerprints recorded on a cell trial ledger (`campaigns/<id>/cells/<cell>/trial_ledger.jsonl`), every line
/// counted whatever its provenance (`measured`, or `injected` by the dev crate). A line carries its `decision_fingerprint`; a
/// line without one (a copied run-vault line) is recomputed from its `knobs` (clamp already in blocks) and the class of the
/// line before it in the same `run_id` (`None` for trial 1). A line whose predecessor is not on the ledger cannot be
/// recomputed and is reported, not guessed.
pub fn prior_decisions(lines: &[Value]) -> (Vec<String>, Vec<String>) {
    let mut out = Vec::new();
    let mut skipped = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        if let Some(fp) = line.get("decision_fingerprint").and_then(Value::as_str) {
            out.push(fp.to_string());
            continue;
        }
        let (Some(knobs), Some(trial)) = (line.get("knobs").and_then(Value::as_object), line.get("trial").and_then(Value::as_i64))
        else {
            skipped.push(format!("line {i}: knobs·trial 없음"));
            continue;
        };
        let previous = if trial <= 1 {
            Some(None)
        } else {
            lines
                .iter()
                .find(|l| {
                    l.get("run_id") == line.get("run_id") && l.get("trial").and_then(Value::as_i64) == Some(trial - 1)
                })
                .map(|l| l.get("failure_class").and_then(Value::as_str))
        };
        match previous {
            Some(class) => out.push(decision_fingerprint(knobs, class)),
            None => skipped.push(format!("line {i}: trial {trial} 의 직전 trial 이 같은 run_id 로 원장에 없다")),
        }
    }
    (out, skipped)
}

fn digest(knobs: &Map<String, Value>, class: Option<&str>, left_out: &[&str]) -> String {
    let fp = if left_out.is_empty() {
        fingerprint::fingerprint(&EXPLORER_KNOBS, knobs, class)
    } else {
        fingerprint::partial_fingerprint(&EXPLORER_KNOBS, knobs, class, left_out)
    };
    fp.map(|f| f.digest).unwrap_or_else(|e| format!("spec-error:{e}"))
}

impl Search {
    /// After a trial is classified: its fingerprint, and the partial-match judgment against the previous trial. A failure of
    /// the same class after moving axes refutes the moved progress axes in their directions; the same host kill kind after a
    /// move is `host_kill_recurrence`. A first trial (no previous) is never judged: its kill is the budget probe.
    pub fn after_trial(&mut self, mark: TrialMark) -> Option<Stopped> {
        let fp = digest(&mark.knobs, Some(&mark.class), &[]);
        self.fingerprints.push(json!({"trial": mark.trial, "fingerprint": fp, "failure_class": mark.class}));
        let mut stop = None;
        if let Some(prev) = &self.last {
            let moved = changed_axes(&prev.knobs, &mark.knobs);
            if !moved.is_empty() && mark.class == prev.class && mark.class != "none" {
                let left: Vec<&str> = moved.iter().map(|(a, _)| a.as_str()).collect();
                let partial = digest(&mark.knobs, Some(&mark.class), &left);
                if mark.host_kill.is_some() && mark.host_kill == prev.host_kill {
                    stop = Some(Stopped {
                        reason: StopReason::HostKillRecurrence,
                        note: format!(
                            "조정({}) 뒤 같은 종류 host kill({}) 재발 — trial {} → {} · 부분 지문 일치(조정 축 제외 + 같은 실패 클래스 {})",
                            left.join(","), mark.host_kill.unwrap_or_default(), prev.trial, mark.trial, mark.class
                        ),
                        evidence: json!({"moved_axes": left, "host_kill": mark.host_kill, "failure_class": mark.class,
                            "partial_fingerprint": partial, "trials": [prev.trial, mark.trial]}),
                    });
                } else {
                    for (axis, dir) in &moved {
                        if PROGRESS_AXES.iter().any(|(a, _)| a == axis)
                            && !self.is_rejected(axis, dir)
                        {
                            self.rejected.push(Rejected {
                                axis: axis.clone(),
                                direction: dir,
                                trial: mark.trial,
                                failure_class: mark.class.clone(),
                                partial_fingerprint: partial.clone(),
                            });
                        }
                    }
                }
            }
        }
        self.last = Some(mark);
        stop
    }

    /// Preload the decision fingerprints of the cell's earlier runs.
    pub fn preload_decisions(&mut self, prior: impl IntoIterator<Item = String>) {
        for fp in prior {
            if !self.prior.contains(&fp) {
                self.prior.push(fp);
            }
        }
    }

    /// Preload a refuted axis/direction still in force on the cell identity ledger (a person's resume releases it there).
    pub fn preload_rejected(&mut self, axis: &str, direction: &str, failure_class: &str, partial_fingerprint: &str) {
        let direction: &'static str = match direction {
            "up" => "up",
            "down" => "down",
            _ => return,
        };
        if !self.is_rejected(axis, direction) {
            self.rejected.push(Rejected {
                axis: axis.to_string(),
                direction,
                trial: 0,
                failure_class: failure_class.to_string(),
                partial_fingerprint: partial_fingerprint.to_string(),
            });
        }
    }

    fn recurrence(&self, decision: &str, trial: Option<i64>) -> Option<Stopped> {
        let (seen_here, seen_before) = (self.decisions.iter().any(|d| d == decision), self.prior.iter().any(|d| d == decision));
        (seen_here || seen_before).then(|| Stopped {
            reason: StopReason::FingerprintRecurrence,
            note: if seen_here {
                format!("완전 동일 지문 재출현({decision})")
            } else {
                format!("완전 동일 지문 재출현({decision}) — 이 셀의 이전 시도(셀 트라이얼 원장)가 같은 입력·같은 직전 결과 클래스로 이미 내린 결정이다")
            },
            evidence: json!({"fingerprint": decision, "trial": trial, "seen": if seen_here { "this_run" } else { "cell_trial_ledger" }}),
        })
    }

    /// Before the first trial of a run: its decision fingerprint (knobs + no previous class), refused when the cell already took
    /// the same decision (a rerun of the same input is not progress · plan_26120919 §2 explorer 정지 (ii)).
    pub fn first_decision(&mut self, next: &Map<String, Value>) -> Result<String, Stopped> {
        let decision = digest(next, None, &[]);
        if let Some(stop) = self.recurrence(&decision, None) {
            return Err(stop);
        }
        self.decisions.push(decision.clone());
        Ok(decision)
    }

    pub fn is_rejected(&self, axis: &str, direction: &str) -> bool {
        self.rejected.iter().any(|r| r.axis == axis && r.direction == direction)
    }

    /// Before the next trial runs: its knob map (with blocks). Stops when the candidate did not move, when it moves against the
    /// progress measure, when its only move uses a refuted axis/direction, or when the same decision fingerprint (next knobs +
    /// the class that produced them) was already taken. Returns the decision fingerprint otherwise.
    pub fn before_next(&mut self, next: &Map<String, Value>) -> Result<String, Stopped> {
        let Some(prev) = &self.last else {
            return Ok(digest(next, None, &[]));
        };
        let moved = changed_axes(&prev.knobs, next);
        if moved.is_empty() {
            return Err(Stopped {
                reason: StopReason::FingerprintRecurrence,
                note: format!("trial {} ({}) 뒤 다음 후보가 같은 knob 튜플이다 — 같은 입력 재실행은 진전이 아니다", prev.trial, prev.class),
                evidence: json!({"fingerprint": digest(next, Some(&prev.class), &[]), "trial": prev.trial}),
            });
        }
        if let Err(osc) = check_transition(&prev.knobs, next) {
            return Err(Stopped {
                reason: StopReason::FingerprintRecurrence,
                note: format!("진행측도 위반(진동): {} {} → {} — {}", osc.axis, osc.from, osc.to, osc.why),
                evidence: json!({"oscillation": osc.report(), "trial": prev.trial}),
            });
        }
        let refuted: Vec<&(String, &str)> = moved.iter().filter(|(a, d)| self.is_rejected(a, d)).collect();
        if !refuted.is_empty() {
            let names: Vec<String> = refuted.iter().map(|(a, d)| format!("{a}/{d}")).collect();
            return Err(Stopped {
                reason: StopReason::AxesExhausted,
                note: format!(
                    "실패 클래스 {} 가 허용하는 다음 이동({})이 이미 기각된 축·방향이다 — 남은 축 없음",
                    prev.class,
                    names.join(",")
                ),
                evidence: json!({"rejected_axes": self.rejected.iter().map(Rejected::report).collect::<Vec<_>>(),
                    "attempted": names}),
            });
        }
        let decision = digest(next, Some(&prev.class), &[]);
        if let Some(stop) = self.recurrence(&decision, Some(prev.trial)) {
            return Err(stop);
        }
        self.decisions.push(decision.clone());
        Ok(decision)
    }

    pub fn rejected_report(&self) -> Value {
        Value::Array(self.rejected.iter().map(Rejected::report).collect())
    }
}

/// The checkpoint body of a stop: resumable, with the stop reason, the refuted axes, the trial fingerprints and the last
/// candidate (best so far). A person resumes it (a new attempt); nothing here resumes by itself.
pub fn checkpoint_record(stop: &Stopped, search: &Search, run_id: &str, candidate: &Map<String, Value>) -> Value {
    json!({
        "stop_reason": stop.reason.as_str(), "note": stop.note, "evidence": stop.evidence, "resumable": true,
        "resume": "사람 승인 재개(campaign_init --identity-op resume --approved-by) — 분할·예산·축 범위 변경이나 rejected_axes 해제는 새 attempt",
        "rejected_axes": search.rejected_report(), "trial_fingerprints": search.fingerprints, "run_id": run_id,
        "best_so_far": {"candidate": candidate, "provenance": "explorer 마지막 후보(수렴 전)"},
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn basis() -> BlockBasis {
        BlockBasis { bytes_per_block: 1000, provenance: "measured:test".into() }
    }

    fn knobs(kv: Option<u64>, batch: Option<i64>) -> Map<String, Value> {
        let mut cand = Map::new();
        cand.insert("quantization".into(), json!("native"));
        cand.insert("max_model_len".into(), json!(4096));
        cand.insert("batch".into(), batch.map_or(Value::Null, Value::from));
        cand.insert("kv_cache_memory_bytes".into(), kv.map_or(Value::Null, Value::from));
        cand.insert("gpu_memory_utilization".into(), json!(0.9));
        with_blocks(&lockset_knobs(&cand), &basis())
    }

    fn mark(trial: i64, k: Map<String, Value>, class: &str, kill: bool) -> TrialMark {
        TrialMark { trial, knobs: k, class: class.into(), host_kill: host_kill_kind(kill) }
    }

    #[test]
    fn the_declaration_keeps_the_common_principle() {
        EXPLORER_KNOBS.check().expect("explorer spec");
        assert!(EXPLORER_KNOBS.fields.contains(&"kv_blocks") && !EXPLORER_KNOBS.fields.contains(&"kv_cache_memory_bytes"));
    }

    #[test]
    fn declared_serve_flags_and_execution_shape_are_served_inputs() {
        let cand = |v: Value| lockset_knobs(v.as_object().unwrap());
        let spec = |k: i64| json!({"batch": 16, "serve_flags": {"trust-remote-code": true, "speculative-config": {"method": "dspark", "num_speculative_tokens": k}}});
        assert!(!same_served_input(&cand(spec(15)), &cand(spec(7)), &basis()));
        assert_ne!(digest(&cand(spec(15)), Some("none"), &[]), digest(&cand(spec(7)), Some("none"), &[]));
        // key order is not an input
        let reordered = json!({"batch": 16, "serve_flags": {"speculative-config": {"num_speculative_tokens": 15, "method": "dspark"}, "trust-remote-code": true}});
        assert!(same_served_input(&cand(spec(15)), &cand(reordered), &basis()));
        assert!(!same_served_input(
            &cand(json!({"batch": 16, "enforce_eager": true})),
            &cand(json!({"batch": 16, "enforce_eager": false})),
            &basis()
        ));
    }

    #[test]
    fn the_clamp_is_quantized_and_measured_floats_never_enter() {
        // two clamps inside one block are the same decision
        assert_eq!(knobs(Some(5_400), Some(4)), knobs(Some(5_999), Some(4)));
        assert_ne!(knobs(Some(5_999), Some(4)), knobs(Some(6_000), Some(4)));
        let mut a = knobs(Some(5_400), Some(4));
        a.insert("decode_tps".into(), json!(40.1));
        a.insert("trial".into(), json!(7));
        let b = knobs(Some(5_400), Some(4));
        assert_eq!(digest(&a, Some("none"), &[]), digest(&b, Some("none"), &[]));
        assert!(same_served_input(
            &lockset_knobs(&json!({"kv_cache_memory_bytes": 5_400, "batch": 4}).as_object().unwrap().clone()),
            &lockset_knobs(&json!({"kv_cache_memory_bytes": 5_999, "batch": 4}).as_object().unwrap().clone()),
            &basis()
        ));
    }

    #[test]
    fn the_block_size_carries_its_provenance() {
        let m = BlockBasis::measured(1.0, 1024, Some(16), 1).unwrap();
        assert_eq!(m.bytes_per_block, (GIB / 1024.0 * 16.0) as u64);
        assert!(m.provenance.starts_with("measured:trial01"));
        assert!(BlockBasis::measured(0.0, 10, None, 1).is_none());
        let f = BlockBasis::formula(131072, None).unwrap();
        assert_eq!(f.bytes_per_block, 131072);
        assert!(f.provenance.starts_with("formula:"));
    }

    #[test]
    fn the_kv_axis_moves_up_and_the_batch_down() {
        // first clamp / first batch = the starting point
        assert!(check_transition(&knobs(None, None), &knobs(Some(5_000), Some(16))).is_ok());
        // KV up by the minimum step, batch down by the minimum step
        assert!(check_transition(&knobs(Some(5_000), Some(16)), &knobs(Some(6_000), Some(15))).is_ok());
        // KV down = oscillation · unclamp = oscillation
        assert_eq!(check_transition(&knobs(Some(6_000), Some(16)), &knobs(Some(5_000), Some(16))).unwrap_err().axis, "kv_blocks");
        assert_eq!(check_transition(&knobs(Some(6_000), Some(16)), &knobs(None, Some(16))).unwrap_err().axis, "kv_blocks");
        // batch up = oscillation · back to default = oscillation · below the floor 1 = refused
        assert_eq!(check_transition(&knobs(Some(6_000), Some(8)), &knobs(Some(6_000), Some(9))).unwrap_err().axis, "max_num_seqs");
        assert_eq!(check_transition(&knobs(Some(6_000), Some(8)), &knobs(Some(6_000), None)).unwrap_err().axis, "max_num_seqs");
        assert_eq!(check_transition(&knobs(Some(6_000), Some(1)), &knobs(Some(6_000), Some(0))).unwrap_err().axis, "max_num_seqs");
    }

    #[test]
    fn the_remaining_bound_proof_is_distance_over_the_minimum_step() {
        let bound = KvBound { bytes: 10_500, source: "max_safe(measured trial01)".into() };
        let p = remaining_bound_proof(&knobs(Some(6_000), Some(16)), &bound, &basis());
        assert_eq!(p["kv_blocks"]["bound_blocks"], 10);
        assert_eq!(p["kv_blocks"]["remaining_steps"], 4);
        assert_eq!(p["max_num_seqs"]["remaining_steps"], 15);
        assert_eq!(p["kind"], "progress_proof");
        // a step up and a step down shrink the sum by exactly two minimum steps
        let q = remaining_bound_proof(&knobs(Some(7_000), Some(15)), &bound, &basis());
        let sum = |v: &Value| v["kv_blocks"]["remaining_steps"].as_i64().unwrap() + v["max_num_seqs"]["remaining_steps"].as_i64().unwrap();
        assert_eq!(sum(&p) - sum(&q), 2);
        let unset = remaining_bound_proof(&knobs(None, None), &bound, &basis());
        assert!(unset["kv_blocks"]["remaining_steps"].is_null() && unset["max_num_seqs"]["remaining_steps"].is_null());
    }

    #[test]
    fn a_non_moving_or_recurring_candidate_stops_with_fingerprint_recurrence() {
        let mut s = Search::default();
        assert!(s.after_trial(mark(1, knobs(None, None), "none", false)).is_none());
        assert!(s.before_next(&knobs(Some(5_000), None)).is_ok());
        assert!(s.after_trial(mark(2, knobs(Some(5_000), None), "vram_oom", false)).is_none());
        let stop = s.before_next(&knobs(Some(5_000), None)).unwrap_err();
        assert_eq!(stop.reason, StopReason::FingerprintRecurrence);
        // an oscillation is the same class of stop, with its evidence
        let stop = s.before_next(&knobs(Some(4_000), None)).unwrap_err();
        assert_eq!(stop.reason, StopReason::FingerprintRecurrence);
        assert_eq!(stop.evidence["oscillation"]["axis"], "kv_blocks");
    }

    #[test]
    fn the_same_failure_after_a_move_refutes_that_axis_and_the_next_use_of_it_exhausts() {
        let mut s = Search::default();
        s.after_trial(mark(1, knobs(None, None), "none", false));
        s.before_next(&knobs(Some(5_000), None)).unwrap();
        s.after_trial(mark(2, knobs(Some(5_000), None), "vram_oom", false));
        s.before_next(&knobs(Some(6_000), None)).unwrap();
        // still vram_oom after moving kv up → kv_blocks/up refuted, search goes on
        assert!(s.after_trial(mark(3, knobs(Some(6_000), None), "vram_oom", false)).is_none());
        assert!(s.is_rejected("kv_blocks", "up"));
        assert!(s.rejected[0].partial_fingerprint.starts_with("fpp1:"));
        // a batch move is a remaining axis
        assert!(s.before_next(&knobs(Some(6_000), Some(8))).is_ok());
        s.after_trial(mark(4, knobs(Some(6_000), Some(8)), "functional", false));
        // the class's only move is kv up again → axes_exhausted
        let stop = s.before_next(&knobs(Some(7_000), Some(8))).unwrap_err();
        assert_eq!(stop.reason, StopReason::AxesExhausted);
    }

    #[test]
    fn a_first_trial_kill_is_the_budget_probe_and_a_repeat_after_a_move_stops() {
        let mut s = Search::default();
        assert!(s.after_trial(mark(1, knobs(None, None), "vram_oom", true)).is_none());
        s.before_next(&knobs(Some(5_000), None)).unwrap();
        let stop = s.after_trial(mark(2, knobs(Some(5_000), None), "vram_oom", true)).unwrap();
        assert_eq!(stop.reason, StopReason::HostKillRecurrence);
        assert_eq!(stop.evidence["host_kill"], "docker_kill");
        // a CUDA OOM (no kill) after the same move only refutes the axis
        let mut s = Search::default();
        s.after_trial(mark(1, knobs(None, None), "vram_oom", true));
        s.before_next(&knobs(Some(5_000), None)).unwrap();
        assert!(s.after_trial(mark(2, knobs(Some(5_000), None), "vram_oom", false)).is_none());
        assert!(s.is_rejected("kv_blocks", "down"));
    }

    #[test]
    fn a_fallback_walk_is_not_refuted_step_by_step() {
        let mut s = Search::default();
        let mut a = knobs(Some(5_000), Some(4));
        s.after_trial(mark(1, a.clone(), "functional", false));
        a.insert("attention_backend".into(), json!("FLASHINFER"));
        s.before_next(&a).unwrap();
        assert!(s.after_trial(mark(2, a.clone(), "functional", false)).is_none());
        assert!(s.rejected.is_empty());
        a.insert("attention_backend".into(), json!("TRITON_ATTN"));
        assert!(s.before_next(&a).is_ok());
    }

    #[test]
    fn unknown_recovery_reads_the_whole_log() {
        let mamba = "x\nValueError: max_num_seqs (256) exceeds available Mamba cache blocks (83). Each decode sequence requires one Mamba cache block\n";
        let r = recover_unknown(mamba).unwrap();
        assert_eq!((r.proposed_class, r.axis), ("mamba_rejection", "max_num_seqs"));
        let oom = "... torch.OutOfMemoryError: CUDA out of memory. Tried to allocate";
        assert_eq!(recover_unknown(oom).unwrap().axis, "kv_blocks");
        assert!(recover_unknown("RuntimeError: something else").is_none());
    }

    #[test]
    fn a_vram_infeasible_needs_the_inequality_to_hold() {
        let p = infeasibility_proof(Some(10), Some(5), Some(8.0), Some(4.0), 96.0, 0.9, 1, "measured:trial01").unwrap();
        assert_eq!(p["holds"], true);
        assert!(infeasibility_proof(Some(5), Some(10), None, None, 96.0, 0.9, 1, "x").is_none());
        assert!(infeasibility_proof(None, Some(10), None, None, 96.0, 0.9, 1, "x").is_none());
        assert!(resident_proof(Some(80.0), Some(10.0), 96.0, 0.9, "m").is_some());
        assert!(resident_proof(Some(8.0), Some(1.0), 96.0, 0.9, "m").is_none());
    }

    #[test]
    fn the_checkpoint_is_resumable_and_carries_the_stop_reason() {
        let mut s = Search::default();
        s.after_trial(mark(1, knobs(None, None), "unknown", false));
        let stop = Stopped { reason: StopReason::UnknownUnresolved, note: "n".into(), evidence: Value::Null };
        let c = checkpoint_record(&stop, &s, "run", &Map::new());
        assert_eq!(c["stop_reason"], "unknown_unresolved");
        assert_eq!(c["resumable"], true);
        assert_eq!(c["trial_fingerprints"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn a_recurrence_on_the_cell_trial_ledger_stops_the_first_trial_and_a_changed_axis_range_advances() {
        // A copied run-vault line (no decision fingerprint, provenance=injected) is recomputed from its knobs.
        let t1 = knobs(None, None);
        let injected = json!({"trial": 1, "run_id": "r0", "knobs": t1, "failure_class": "vram_oom", "provenance": "injected"});
        let t2 = knobs(Some(10_400), None);
        let second = json!({"trial": 2, "run_id": "r0", "knobs": t2, "failure_class": "none"});
        let orphan = json!({"trial": 5, "run_id": "rX", "knobs": t2, "failure_class": "none"});
        let (prior, skipped) = prior_decisions(&[injected, second, orphan]);
        assert_eq!(prior[0], decision_fingerprint(&t1, None));
        assert_eq!(prior[1], decision_fingerprint(&t2, Some("vram_oom")), "inputs + the previous result class");
        assert_eq!(skipped.len(), 1, "a line whose predecessor is absent is reported, not guessed");

        let mut s = Search::default();
        s.preload_decisions(prior.clone());
        let stop = s.first_decision(&knobs(None, None)).unwrap_err();
        assert_eq!(stop.reason, StopReason::FingerprintRecurrence);
        assert_eq!(stop.evidence["seen"], "cell_trial_ledger");

        // After a person's resume the axis range changed (a declared batch): a new decision, the run advances.
        let mut s = Search::default();
        s.preload_decisions(prior.clone());
        assert!(s.first_decision(&knobs(None, Some(4))).is_ok());
        // A re-measured clamp 157 blocks away from the earlier convergence is another decision (blocks, not jitter-free bytes).
        s.after_trial(mark(1, knobs(None, Some(4)), "vram_oom", true));
        assert!(s.before_next(&knobs(Some(10_400 + 157_000), Some(4))).is_ok());
        // ... but reaching exactly the earlier decision (same blocks, same previous class) is the recurrence.
        let mut s = Search::default();
        s.preload_decisions(prior);
        s.first_decision(&knobs(None, Some(4))).unwrap();
        s.after_trial(mark(1, knobs(None, None), "vram_oom", true));
        let stop = s.before_next(&knobs(Some(10_999), None)).unwrap_err();
        assert_eq!(stop.reason, StopReason::FingerprintRecurrence, "10_999 B is block 10, the earlier clamp's block");
    }

    #[test]
    fn a_refuted_axis_on_the_identity_ledger_holds_across_runs() {
        let mut s = Search::default();
        s.preload_rejected("kv_blocks", "up", "vram_oom", "fpp1:x");
        s.preload_rejected("kv_blocks", "sideways", "vram_oom", "fpp1:x");
        assert_eq!(s.rejected.len(), 1);
        s.after_trial(mark(1, knobs(Some(10_000), None), "vram_oom", false));
        let stop = s.before_next(&knobs(Some(20_000), None)).unwrap_err();
        assert_eq!(stop.reason, StopReason::AxesExhausted);
    }
}
