//! Pure numerics of `recipe.py simulate` (chunk 2 of the port): `_kv_dtype_bytes`, `_enrich_overhead`, `_kv_fit_tokens`,
//! `derive_batch`, `_resolve_clamp_kv`. Plain Rust types (no Python-value emulation): the caller reads the dict inputs and
//! passes numbers. Nothing here touches the disk or docker. Truncations follow Python's `int()` (toward zero).

use crate::estimate_vram::KV_BLOCK_ALIGN_BUFFER;

const GIB: f64 = 1073741824.0;

// `_kv_dtype_bytes` moved to `crate::dtype_bytes::kv_cache_bytes` (one dtype table, provenance instead of a silent 2).

/// The measured `vllm_profile` fields the numerics read (GiB values and engine-reported tokens).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Profile {
    pub weights_gib: Option<f64>,
    pub kv_cache_gib: Option<f64>,
    pub kv_cache_tokens: Option<i64>,
    pub non_kv_overhead_gib: Option<f64>,
    pub gmu_trial: Option<f64>,
    pub device_total_gib: Option<f64>,
    pub gmu_used: Option<f64>,
    pub gmu_source: Option<String>,
    /// The engine's `Maximum concurrency for <max_model_len> tokens per request` (plan_26111708 B L2).
    pub max_concurrency: Option<f64>,
    /// The attention block size the engine set for a hybrid model, from its log (`vllm_log::attention_block_size` · L2).
    pub block_tokens: Option<i64>,
}

/// `max_safe_kv_bytes(budget, gmu, weights, overhead)`: `int(budget*gmu*GIB) - int(weights) - int(overhead)`.
pub fn max_safe_kv_bytes(budget_gib: f64, gmu: f64, weights_bytes: f64, overhead_bytes: f64) -> i64 {
    (budget_gib * gmu * GIB) as i64 - weights_bytes as i64 - overhead_bytes as i64
}

/// `_enrich_overhead`: derive `non_kv_overhead_gib = gmu × device_total − weights − kv` in place when the log gave none
/// (skipped for an explicit-clamp trial, whose residual includes the deliberately unused pool).
pub fn enrich_overhead(p: &mut Profile, device_total_gib: f64, gmu_fallback: Option<f64>, kv_was_explicit: bool) {
    if p.non_kv_overhead_gib.is_some() || kv_was_explicit {
        return;
    }
    let from_log = p.gmu_trial.is_some();
    let gmu = p.gmu_trial.or(gmu_fallback);
    let (Some(gmu), Some(w), Some(kv)) = (gmu, p.weights_gib, p.kv_cache_gib) else { return };
    if device_total_gib == 0.0 {
        return;
    }
    let overhead = gmu * device_total_gib - w - kv;
    if overhead > 0.0 {
        p.non_kv_overhead_gib = Some(overhead);
        p.device_total_gib = Some(device_total_gib);
        p.gmu_used = Some(gmu);
        p.gmu_source = Some(
            if from_log { "log" } else { "known-input(candidate.gpu_memory_utilization)" }.to_string(),
        );
    }
}

/// `_kv_fit_tokens`: tokens the deployed KV holds and the source sentence. `None` tokens carry the reason.
pub fn kv_fit_tokens(
    p: &Profile,
    budget: f64,
    deploy_gmu: f64,
    tp_divisor: i64,
    clamp_bytes: Option<i64>,
) -> (Option<i64>, String) {
    let tok = p.kv_cache_tokens.unwrap_or(0);
    if tok == 0 {
        return (None, "엔진 보고 kv_cache_tokens 부재(로그 키 미관측 · mock 프로파일에 없음)".to_string());
    }
    if clamp_bytes.is_some() {
        return (Some(tok), format!("engine kv_cache_tokens={} (배포 클램프 트라이얼 — 환산 없음)", tok));
    }
    let kv_gib = p.kv_cache_gib.unwrap_or(0.0);
    let (Some(w), Some(o)) = (p.weights_gib, p.non_kv_overhead_gib) else {
        return (None, "언클램프 트라이얼인데 kv_cache_gib·weights·overhead 실측 중 부재 — 배포 천장으로 환산 불가".to_string());
    };
    if kv_gib == 0.0 {
        return (None, "언클램프 트라이얼인데 kv_cache_gib·weights·overhead 실측 중 부재 — 배포 천장으로 환산 불가".to_string());
    }
    let (mut wb, mut ob) = (w * GIB, o * GIB);
    if tp_divisor > 1 {
        wb /= tp_divisor as f64;
        ob /= tp_divisor as f64;
    }
    let max_safe = max_safe_kv_bytes(budget, deploy_gmu, wb, ob);
    let per_token = kv_gib * GIB / tok as f64;
    if max_safe <= 0 {
        return (Some(0), format!("배포 KV 천장 max_safe={} ≤ 0 (weights+overhead 가 budget×deploy_gmu 를 채운다)", max_safe));
    }
    let mut tokens = (max_safe as f64 / (per_token * KV_BLOCK_ALIGN_BUFFER)).floor() as i64;
    while tokens > 0 && ((per_token * tokens as f64 * KV_BLOCK_ALIGN_BUFFER) as i64) > max_safe {
        tokens -= 1;
    }
    (
        Some(tokens),
        format!(
            "언클램프 측정 환산: 배포 KV 천장 {} B ÷ (per_token {:.1} B × 블록정렬 버퍼 {:.2}) — per_token = 측정 KV {} B ÷ engine kv_cache_tokens {}",
            max_safe,
            per_token,
            KV_BLOCK_ALIGN_BUFFER,
            (kv_gib * GIB) as i64,
            tok
        ),
    )
}

/// The `_batch_plan` fields `derive_batch` reads.
#[derive(Clone, Debug, Default)]
pub struct Plan {
    pub derive_mode: bool,
    pub requirement: Option<i64>,
    pub requirement_state: String,
    pub requirement_source: String,
    pub typical: Option<i64>,
    pub typical_source: String,
    pub prior_batch: Option<i64>,
}

/// The `derive_batch` record (the lockset `batch_derivation` body, minus the key order the writer owns).
#[derive(Clone, Debug, PartialEq)]
pub struct Derivation {
    pub applied: bool,
    pub kv_fit_length: Option<i64>,
    pub kv_fit_length_source: String,
    pub kv_fit_tokens: Option<i64>,
    pub kv_fit_tokens_source: String,
    pub kv_fit: Option<i64>,
    pub batch: Option<i64>,
    pub batch_source: Option<&'static str>,
    pub verified: Option<bool>,
    pub reason: String,
}

/// `derive_batch`: `max_num_seqs = min(concurrency_requirement, KV_fit@L)`; see the original for the per-state behavior.
pub fn derive_batch(plan: &Plan, max_model_len: Option<i64>, fit_tokens: Option<i64>, fit_source: &str) -> Derivation {
    let length = plan.typical.or(max_model_len);
    let mut rec = Derivation {
        applied: plan.derive_mode,
        kv_fit_length: length,
        kv_fit_length_source: if plan.typical.is_some() {
            plan.typical_source.clone()
        } else {
            format!(
                "max_model_len={} 대체 — {} · 최악 길이로 보수 산정",
                max_model_len.map(|v| v.to_string()).unwrap_or_else(|| "None".to_string()),
                plan.typical_source
            )
        },
        kv_fit_tokens: fit_tokens,
        kv_fit_tokens_source: fit_source.to_string(),
        kv_fit: None,
        batch: None,
        batch_source: None,
        verified: None,
        reason: String::new(),
    };
    let req = plan.requirement;
    let len = length.unwrap_or(0);
    if fit_tokens.is_none() || len == 0 {
        if let Some(r) = req {
            rec.batch = Some(r);
            rec.batch_source = Some("declared-requirement");
            rec.verified = Some(false);
            rec.reason = format!("KV-fit 산출 불가({}) — 선언 요구 {} 를 **검증 없이** 채택", fit_source, r);
        } else {
            rec.reason = format!(
                "KV-fit 산출 불가({}) ∧ 동시성 요구 {} — batch 미정(max-num-seqs 미emit · vLLM 기본 admission 상한)",
                fit_source, plan.requirement_state
            );
        }
        return rec;
    }
    let fit = fit_tokens.unwrap() / len;
    rec.kv_fit = Some(fit);
    let Some(r) = req else {
        rec.reason = format!(
            "동시성 요구 {} → batch 를 산출하지 않는다(max-num-seqs 미emit · vLLM 기본 admission 상한 · 클램프는 max_model_len 1건 기준). KV-fit {}(@L={})은 참고값으로만 기재한다 — 요구가 있으면 declared_axes.concurrency_requirement 로 선언하라",
            plan.requirement_state, fit, len
        );
        return rec;
    };
    let floor_note = if fit >= 1 {
        ""
    } else {
        " · KV-fit 0(대표 요청 1건도 배포 KV 에 들지 않는다 — 1 로 두고 클램프 산정이 판정한다)"
    };
    if r <= fit {
        rec.batch = Some(r);
        rec.batch_source = Some("declared-requirement");
        rec.reason = format!("요구 {} ≤ KV-fit {}(@L={}) → 요구 채택", r, fit, len);
    } else {
        rec.batch = Some(fit.max(1));
        rec.batch_source = Some("kv-fit-measured");
        rec.reason = format!(
            "요구 {} > KV-fit {}(@L={}) → KV-fit 으로 낮춤. 요구를 지키려면 context·KV dtype·예산을 재조정해 다시 돈다(loop-until-done){}",
            r, fit, len, floor_note
        );
    }
    rec
}

/// `_resolve_clamp_kv` result: the clamp bytes, or the structural failure (`vram_infeasible` note), plus the note.
#[derive(Clone, Debug, PartialEq)]
pub struct Clamp {
    pub kv: Option<i64>,
    /// `(failure_class, note)` of a structural infeasibility.
    pub fail: Option<(&'static str, String)>,
    pub note: String,
    /// The deployed KV ceiling `max_safe` when it was computed (weights and overhead measured) — the next raise checks it.
    pub max_safe: Option<i64>,
    /// The KV the declared context needs (bytes) when it was computed — with `max_safe`, the arithmetic of a `vram_infeasible`.
    pub required: Option<i64>,
}

/// `_resolve_clamp_kv`: `kv = min(required, max_safe)`. `formula_required(tokens)` is `required_kv_bytes(parsed, tokens, 1,
/// dtype_bytes)` — only consulted when the profile has no measured per-token KV (`kv_cache_gib` and `kv_cache_tokens`).
pub fn resolve_clamp_kv(
    p: &Profile,
    max_model_len: i64,
    batch: Option<i64>,
    budget: f64,
    deploy_gmu: f64,
    tp_divisor: i64,
    request_tokens: Option<i64>,
    formula_required: &dyn Fn(i64) -> i64,
) -> Clamp {
    let (Some(w), Some(o)) = (p.weights_gib, p.non_kv_overhead_gib) else {
        return Clamp { kv: None, fail: None, note: "weights/overhead 실측 부재.".to_string(), max_safe: None, required: None };
    };
    let (mut wb, mut ob) = (w * GIB, o * GIB);
    if tp_divisor > 1 {
        wb /= tp_divisor as f64;
        ob /= tp_divisor as f64;
    }
    let batch = batch.filter(|b| *b != 0).unwrap_or(1);
    let req_tokens = request_tokens.filter(|t| *t != 0).map(|t| max_model_len.max(t * batch));
    let mut required: i64 = match (p.kv_cache_gib.filter(|v| *v != 0.0), p.kv_cache_tokens.filter(|v| *v != 0)) {
        (Some(g), Some(t)) => {
            let per_token = g * GIB / t as f64;
            match req_tokens {
                None => (per_token * max_model_len as f64 * batch as f64 * KV_BLOCK_ALIGN_BUFFER) as i64,
                Some(rt) => (per_token * rt as f64 * KV_BLOCK_ALIGN_BUFFER) as i64,
            }
        }
        _ => match req_tokens {
            None => formula_required(max_model_len * batch),
            Some(rt) => formula_required(rt),
        },
    };
    let mut basis = match (req_tokens, request_tokens) {
        (Some(rt), Some(l)) => format!("max(max_model_len={}, L={}×batch={})={} tokens", max_model_len, l, batch, rt),
        _ => format!("max_model_len={}×batch={}", max_model_len, batch),
    };
    // plan_26111708 B L2: the clamp never goes below one max-length request as the engine itself measured it.
    if let Some((floor, why)) = one_request_floor_bytes(p, max_model_len) {
        if floor > required {
            required = floor;
            basis = format!("{} · 1건 하한 적용: {}", basis, why);
        }
    }
    let max_safe = max_safe_kv_bytes(budget, deploy_gmu, wb, ob);
    if max_safe <= 0 {
        return Clamp {
            kv: None,
            fail: Some(("vram_infeasible", "weights+overhead(실측) 만으로 천장 초과 → KV 조정 불가(HITL).".to_string())),
            note: String::new(),
            max_safe: Some(max_safe),
            required: Some(required),
        };
    }
    if required > max_safe {
        return Clamp {
            kv: None,
            fail: Some((
                "vram_infeasible",
                format!(
                    "required_kv={} > max_safe_kv={} (실측 기반 · {}) → max_model_len·batch 를 KV 로 만족 불가(HITL).",
                    required, max_safe, basis
                ),
            )),
            note: String::new(),
            max_safe: Some(max_safe),
            required: Some(required),
        };
    }
    let kv = required.min(max_safe);
    Clamp {
        kv: Some(kv),
        fail: None,
        note: format!("kv=min(required={}, max_safe={})={}. ({})", required, max_safe, kv, basis),
        max_safe: Some(max_safe),
        required: Some(required),
    }
}

/// Half the step of the engine's GiB figures (`format_gib` = `round(b / GiB, 2)`, vLLM 0.32.0 `utils/mem_utils.py:30-31`):
/// a printed figure is within this of the true one.
const GIB_FIGURE_HALF_STEP: f64 = 0.005;

/// The bytes one max-length request needs in a clamped pool, from the engine's own figures of a trial (plan_26111708 B L2 —
/// camp P2 q36-27b: the clamp held 1.32 GiB, the engine needed 1.29 GiB but had 1.27 GiB). vLLM refuses a pool unless
/// `pool − one block ≥ one request` (`v1/core/kv_cache_utils.py:1003-1040`, the held-back null block `:1123-1131`), and it
/// reports `Maximum concurrency for <max_model_len> tokens per request` = pool blocks ÷ blocks per request (`:1195-1227`), so
/// one request ≤ `(kv_gib + ½step) ÷ (concurrency − ½step)` and one block ≤ that ÷ ⌈max_model_len ÷ block⌉, where the block is
/// the size the engine set for a hybrid model (`platforms/interface.py:1094-1100`). Only when all three figures were measured
/// (`kv_cache_gib`, `max_concurrency`, `block_tokens`); otherwise `None` (the per-token formula and its buffer stand alone,
/// and a refused clamp is raised by [`raise_to_one_request`]).
pub fn one_request_floor_bytes(p: &Profile, max_model_len: i64) -> Option<(i64, String)> {
    let (Some(kv_gib), Some(concurrency), Some(block)) = (p.kv_cache_gib, p.max_concurrency, p.block_tokens) else {
        return None;
    };
    let lowest_concurrency = concurrency - GIB_FIGURE_HALF_STEP;
    if kv_gib <= 0.0 || lowest_concurrency <= 0.0 || block <= 0 || max_model_len <= 0 {
        return None;
    }
    let one_request = (kv_gib + GIB_FIGURE_HALF_STEP) * GIB / lowest_concurrency;
    let blocks = (max_model_len + block - 1) / block;
    let floor = (one_request * (1.0 + 1.0 / blocks as f64)).ceil() as i64;
    Some((
        floor,
        format!(
            "엔진 실측 1건 {:.0} B = KV {} GiB ÷ 동시성 {}x(@max_model_len={}) + 널 블록 ≤ 1건÷⌈{}÷block {}⌉ → {} B (vLLM kv_cache_utils.py:1003-1040,1123-1131)",
            one_request, kv_gib, concurrency, max_model_len, max_model_len, block, floor
        ),
    ))
}

/// The clamp after the engine refused it for one max-length request (plan_26111708 B L2 — measurement over formula): the
/// engine printed what one request needs and what the clamp left (`available = current − one block`, rounded to 0.01 GiB), so
/// `current + (needed − available + 2 × ½step) GiB` leaves at least `needed` after the block. Over a known deployed ceiling
/// `max_safe` it is a structural `vram_infeasible` (with the engine's estimated max length when it gave one).
pub fn raise_to_one_request(
    current: i64,
    needed_gib: f64,
    available_gib: f64,
    max_safe: Option<i64>,
    estimated_max_model_len: Option<i64>,
) -> Clamp {
    let shortfall_gib = needed_gib - available_gib + 2.0 * GIB_FIGURE_HALF_STEP;
    let next = current + (shortfall_gib.max(2.0 * GIB_FIGURE_HALF_STEP) * GIB).ceil() as i64;
    let measured = format!(
        "엔진 실측(vllm-needed-measured): needed {} GiB > available {} GiB @clamp {} B → {} + ({} − {} + 0.01) GiB = {} B",
        needed_gib, available_gib, current, current, needed_gib, available_gib, next
    );
    match max_safe {
        Some(ceiling) if next > ceiling => Clamp {
            kv: None,
            fail: Some((
                "vram_infeasible",
                format!(
                    "{} > max_safe_kv={} → max_model_len 요청 1건도 배포 천장에 들지 않는다(HITL · 엔진 추정 최대 길이 {}).",
                    measured,
                    ceiling,
                    estimated_max_model_len.map_or("미보고".to_string(), |n| n.to_string())
                ),
            )),
            note: String::new(),
            max_safe: Some(ceiling),
            required: Some(next),
        },
        Some(ceiling) => Clamp { kv: Some(next), fail: None, note: format!("{} ≤ max_safe {}.", measured, ceiling), max_safe: Some(ceiling), required: Some(next) },
        None => Clamp {
            kv: Some(next),
            fail: None,
            note: format!("{} (배포 천장 max_safe 미측정 — 다음 트라이얼의 예산 게이트가 판정한다).", measured),
            max_safe: None,
            required: Some(next),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn derive_requirement_wins_and_lowers() {
        let plan = Plan { derive_mode: true, requirement: Some(16), requirement_state: "declared".into(), typical: Some(1000), ..Default::default() };
        let r = derive_batch(&plan, Some(4096), Some(83_000), "s");
        assert_eq!((r.kv_fit, r.batch, r.batch_source), (Some(83), Some(16), Some("declared-requirement")));
        let r = derive_batch(&plan, Some(4096), Some(8_000), "s");
        assert_eq!((r.kv_fit, r.batch, r.batch_source), (Some(8), Some(8), Some("kv-fit-measured")));
        let r = derive_batch(&plan, Some(4096), Some(500), "s");
        assert_eq!(r.batch, Some(1));
    }

    #[test]
    fn clamp_measured_and_infeasible() {
        let p = Profile { weights_gib: Some(10.0), non_kv_overhead_gib: Some(2.0), kv_cache_gib: Some(1.0), kv_cache_tokens: Some(1000), ..Default::default() };
        let c = resolve_clamp_kv(&p, 2000, Some(2), 100.0, 0.9, 1, None, &|_| 0);
        let per = GIB / 1000.0;
        assert_eq!(c.kv, Some((per * 2000.0 * 2.0 * 1.02) as i64));
        let c = resolve_clamp_kv(&p, 2000, Some(2), 12.0, 0.9, 1, None, &|_| 0);
        assert_eq!(c.fail.as_ref().map(|f| f.0), Some("vram_infeasible"));
    }

    /// plan_26111708 B L2 (camp P2 q36-27b · simlog 2026111621_1 trial01/02): measured 4.0 GiB → 100,731 tokens · 3.07x at
    /// 32768 · attention block 1568; the formula clamp 1,415,837,142 B left 1.27 GiB against 1.29 GiB needed.
    fn q36_measured() -> Profile {
        Profile {
            weights_gib: Some(19.87),
            non_kv_overhead_gib: Some(4.0),
            kv_cache_gib: Some(4.0),
            kv_cache_tokens: Some(100_731),
            max_concurrency: Some(3.07),
            block_tokens: Some(1568),
            ..Default::default()
        }
    }

    #[test]
    fn the_clamp_floor_covers_one_max_len_request_and_its_block() {
        let p = q36_measured();
        let (floor, why) = one_request_floor_bytes(&p, 32768).expect("all three figures measured");
        // the engine's need (1.29 GiB) plus the held-back block it showed (1.3186 − 1.27 GiB) fits under the floor
        assert!(floor as f64 >= (1.29 + 0.005 + (1_415_837_142.0 / GIB - 1.27 + 0.005)) * GIB, "{floor} {why}");
        let c = resolve_clamp_kv(&p, 32768, Some(8), 121.0, 0.42, 1, Some(4096), &|_| 0);
        assert_eq!(c.kv, Some(floor), "{}", c.note);
        assert!(c.note.contains("1건 하한 적용") && c.max_safe.is_some());
        // negative: without the engine's block size there is no floor and the per-token formula stands alone (old clamp)
        let mut q = q36_measured();
        q.block_tokens = None;
        assert_eq!(one_request_floor_bytes(&q, 32768), None);
        let c = resolve_clamp_kv(&q, 32768, Some(8), 121.0, 0.42, 1, Some(4096), &|_| 0);
        assert_eq!(c.kv, Some((4.0 * GIB / 100_731.0 * 32768.0 * KV_BLOCK_ALIGN_BUFFER) as i64));
        assert!(!c.note.contains("1건 하한"));
    }

    #[test]
    fn a_refused_clamp_is_raised_by_the_engines_own_shortfall() {
        let raised = raise_to_one_request(1_415_837_142, 1.29, 1.27, Some(24_728_274_207), Some(31360));
        let want = 1_415_837_142 + (0.03 * GIB).ceil() as i64;
        assert_eq!((raised.kv, raised.fail.as_ref()), (Some(want), None), "{}", raised.note);
        assert!(raised.note.contains("vllm-needed-measured"));
        // what it leaves after the block the refused run lost (1.32 − 1.27 GiB, ± rounding) still covers the need
        assert!(want as f64 - (1_415_837_142.0 - (1.27 - 0.005) * GIB) >= (1.29 + 0.005) * GIB);
        // negative: over the deployed ceiling it is structural, with the engine's estimate in the note
        let refused = raise_to_one_request(1_415_837_142, 1.29, 1.27, Some(1_420_000_000), Some(31360));
        assert_eq!(refused.kv, None);
        assert_eq!(refused.fail.as_ref().map(|f| f.0), Some("vram_infeasible"));
        assert!(refused.fail.as_ref().is_some_and(|f| f.1.contains("31360")));
        // an unknown ceiling still raises, and says the next trial's gate decides
        let blind = raise_to_one_request(1_415_837_142, 1.29, 1.27, None, None);
        assert_eq!(blind.kv, Some(want));
        assert!(blind.note.contains("max_safe 미측정"));
    }

    #[test]
    fn enrich_skips_explicit_and_derives() {
        let mut p = Profile { weights_gib: Some(10.0), kv_cache_gib: Some(5.0), ..Default::default() };
        enrich_overhead(&mut p, 100.0, Some(0.5), true);
        assert_eq!(p.non_kv_overhead_gib, None);
        enrich_overhead(&mut p, 100.0, Some(0.5), false);
        assert_eq!(p.non_kv_overhead_gib, Some(35.0));
    }

    #[test]
    fn fit_tokens_clamp_trial_passthrough() {
        let p = Profile { kv_cache_tokens: Some(777), ..Default::default() };
        assert_eq!(kv_fit_tokens(&p, 1.0, 0.9, 1, Some(5)).0, Some(777));
        assert_eq!(kv_fit_tokens(&Profile::default(), 1.0, 0.9, 1, None).0, None);
    }
}

/// weights + non-KV overhead carried across a simulate run: `(weights_gib, overhead_gib, trial_number)` of the last trial
/// that measured both. A trial that lacks the overhead (a clamped trial on vLLM 0.35.0 skips memory profiling) takes them
/// from that trial; neither depends on the KV clamp. Returns the trial the numbers came from when they were carried.
pub fn carry_measured(profile: &mut Profile, basis: &mut Option<(f64, f64, i64)>, trial: i64) -> Option<i64> {
    match (profile.weights_gib, profile.non_kv_overhead_gib, *basis) {
        (Some(w), Some(o), _) => {
            *basis = Some((w, o, trial));
            None
        }
        (_, None, Some((w, o, from))) => {
            profile.weights_gib = profile.weights_gib.or(Some(w));
            profile.non_kv_overhead_gib = Some(o);
            Some(from)
        }
        _ => None,
    }
}

#[cfg(test)]
mod carry_tests {
    use super::*;

    #[test]
    fn a_clamped_trial_without_profiling_takes_the_runs_earlier_measurement() {
        // camp-26120915 qwen35-4b on 0.35.0: trial01 unclamped 8.54 + 4.04 GiB · trial03 clamped, overhead null.
        let mut basis = None;
        let mut t1 = Profile { weights_gib: Some(8.54), non_kv_overhead_gib: Some(4.04), ..Default::default() };
        assert_eq!(carry_measured(&mut t1, &mut basis, 1), None);
        let mut t3 = Profile { weights_gib: Some(8.54), non_kv_overhead_gib: None, ..Default::default() };
        assert_eq!(carry_measured(&mut t3, &mut basis, 3), Some(1));
        assert_eq!((t3.weights_gib, t3.non_kv_overhead_gib), (Some(8.54), Some(4.04)));
    }

    #[test]
    fn nothing_is_invented_before_any_trial_measured() {
        let mut basis = None;
        let mut t = Profile::default();
        assert_eq!(carry_measured(&mut t, &mut basis, 1), None);
        assert_eq!(t.non_kv_overhead_gib, None);
    }
}
