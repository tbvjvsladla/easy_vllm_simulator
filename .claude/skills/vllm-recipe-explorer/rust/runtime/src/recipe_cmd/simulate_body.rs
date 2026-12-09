//! `cmd_simulate` of recipe.py (the trial loop): lockset vocabulary, candidate, batch plan, trial loop (RAM gate → run_trial →
//! sim_classify → adjust → repeat, two-phase convergence), the converged path (three-file set, lockset stamp, summary, feedback)
//! and the Model-C HITL report. Numerics live in `simulate_math`; the rest wires the package's other ports.

use super::*;
use crate::classifier::{self, Adjustment, Classification, FailureClass};
use crate::error::{Error, ErrorKind};
use crate::estimate_vram::required_kv_bytes_for_model;
use crate::explorer_search as es;
use agent_runtime_support::fingerprint::StopReason;
use crate::memory::{self, Provider};
use crate::memory_system::System;
use crate::model_dyn::{json_float, json_int, json_to_float};
use crate::model_files::{load_lockset_json, read_model_json, ModelJson, ModelObject};
use crate::operation_record::{self, integer, object, string, Layout, Members, ObjectFields};
use crate::run_trial::{mock_trial_record, PROVENANCE_DRY_RUN, PROVENANCE_MOCK};
use crate::run_trial_session::{run_session_with_candidate, SessionError, SessionOpts};
use crate::simlog::{self, RunLog};
use crate::simulate_math::{self as sm, Plan, Profile};
use agent_runtime_support::json::wire::Record;
use agent_runtime_support::serde_json::{self, json, Map, Number, Value};
use std::collections::BTreeMap;

pub mod cell_campaign;
pub mod gmu_units;

const BATCH_DERIVED: [&str; 2] = ["declared-requirement", "kv-fit-measured"];
const KV_DERIVED: [&str; 1] = ["measured-clamp"];
const GIB: f64 = 1073741824.0;
// The vocabulary owner is the native campaign validator (the retired campaign_template_validator.py held the same tables).
const VOCAB_REL: &str = ".claude/skills/adversarial-benchmark/rust/src/campaign_validator.rs";

/// What ends the run early: a `_die` or a bare process exit (text already formatted for stderr).
pub enum Stop {
    Die(Die),
    Raw(i32, String),
}

impl From<Die> for Stop {
    fn from(d: Die) -> Stop {
        Stop::Die(d)
    }
}

type R<T> = Result<T, Stop>;

fn native_field<'a>(fields: &'a Map<String, Value>, key: &str) -> &'a Value {
    fields.get(key).unwrap_or(&Value::Null)
}

fn candidate_value(value: &Record) -> Step<Value> {
    operation_record::project(value)
        .map_err(|error| raised(Error::new(ErrorKind::Value, error.to_string())))
}

fn json_display(value: &Value) -> String {
    ModelValue::Native(value).display_text()
}

fn trial_integer(value: &Value) -> Option<i64> {
    match value {
        Value::Bool(flag) => Some(i64::from(*flag)),
        Value::Number(number) if number.is_f64() => {
            number.as_f64().map(|value| value.trunc() as i64)
        }
        Value::Number(number) => number.as_i64(),
        _ => None,
    }
}

fn lockset_integer(value: ModelValue<'_>) -> Option<i64> {
    match value {
        ModelValue::Native(value) => trial_integer(value),
        ModelValue::Wire(_) => value
            .floating()
            .map(|num| num.trunc() as i64)
            .or_else(|| i64::try_from(value.integer()?).ok()),
    }
}

fn sl<T>(r: simlog::Done<T>) -> R<T> {
    r.map_err(|t| Stop::Die(die(-1, &format!("simlog 기록 실패: {:?}", t.raised))))
}

fn raise<T>(r: Res<T>) -> R<T> {
    r.map_err(|f| Stop::Die(raised(f)))
}

// ── lockset vocabulary (owner: campaign_template_validator.py, read as text — no Python) ─────────────────────────────────

pub struct Vocab {
    provenance: Vec<String>,
    knobs: BTreeMap<String, Vec<String>>,
}

fn quoted(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut parts = text.split('"');
    parts.next();
    while let (Some(inside), _) = (parts.next(), parts.next()) {
        out.push(inside.to_string());
    }
    out
}

fn lockset_vocab(root: &Path) -> Step<Vocab> {
    let path = root.join(VOCAB_REL);
    if !is_file(&path) {
        return Err(die(5, &format!("lockset 출처 어휘의 소유자가 없다: {} — explorer 는 provenance·*_source 를 각인하므로 어휘 없이 진행하지 않는다(사본을 두지 않는다 · 메인이면 저장소 손상, explorer 가 tool_plane 으로 열린 서브면 재배달).", VOCAB_REL)));
    }
    let text = read_bytes(&path)
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .map_err(raised)?;
    let section = |marker: &str, close: &str| -> Option<String> {
        let at = text.find(marker)? + marker.len();
        let end = text[at..].find(close)?;
        Some(text[at..at + end].to_string())
    };
    let missing = |name: &str| {
        die(5, &format!("lockset 출처 어휘의 소유자({})에 {} 가 없다 — 옛 판 검증기다(explorer 와 캠페인 도구가 같은 배달로 수렴하지 않았다). explorer 는 어휘 없이 각인하지 않는다 — 메인이면 저장소를 확인하고, explorer 가 tool_plane 으로 열린 서브면 메인이 두 파일을 함께 재배달한다.", VOCAB_REL, name))
    };
    let prov = section("pub const LOCKSET_PROVENANCE: [&str; 2] = [", "]")
        .ok_or_else(|| missing("LOCKSET_PROVENANCE"))?;
    let knobs_text = section("pub const KNOB_SOURCES: [(&str, &[&str]); 3] = [", "\n];")
        .ok_or_else(|| missing("KNOB_SOURCES"))?;
    let mut knobs = BTreeMap::new();
    for line in knobs_text.lines() {
        if let Some(at) = line.find("\", &[") {
            let key = line[..at]
                .trim()
                .trim_start_matches('(')
                .trim_start_matches('"')
                .to_string();
            knobs.insert(key, quoted(&line[at + 4..]));
        }
    }
    Ok(Vocab {
        provenance: quoted(&prov),
        knobs,
    })
}

/// `(LOCKSET_PROVENANCE, LOCKSET_KNOB_SOURCES)` of the lockset vocabulary owner.
pub type LocksetVocabulary = (Vec<String>, BTreeMap<String, Vec<String>>);

/// The owner's lockset vocabulary below `root`, read the way `simulate` reads it; the stop text when it cannot be read (for the
/// self-test, which judges stamped locksets against the same owner).
pub fn lockset_vocabulary(root: &Path) -> Result<LocksetVocabulary, String> {
    lockset_vocab(root)
        .map(|v| (v.provenance, v.knobs))
        .map_err(|d| d.text)
}

impl Vocab {
    fn knob(&self, key: &str) -> Vec<String> {
        self.knobs.get(key).cloned().unwrap_or_default()
    }

    /// `_stamp(key, value)`: the value cross-checked against the owner's vocabulary (`None` stays `None`).
    fn stamp(&self, key: &str, value: Option<&str>) -> Step<Value> {
        let Some(v) = value else {
            return Ok(Value::Null);
        };
        let allowed = if key == "provenance" {
            self.provenance.clone()
        } else {
            self.knob(key)
        };
        if !allowed.iter().any(|a| a == v) {
            return Err(die(5, &format!("lockset 각인 값이 어휘 밖이다: {}='{}' (허용 {:?} · 소유 {}) — explorer 내부 결함이다.", key, v, allowed, VOCAB_REL)));
        }
        Ok(Value::from(v))
    }

    /// `_input_source(key, value)`: `(value in vocabulary or None, anomaly sentence)`.
    fn input_source(&self, key: &str, value: ModelValue<'_>) -> (Option<String>, Option<String>) {
        if value.is_null() {
            return (None, None);
        }
        let allowed = self.knob(key);
        if let Some(text) = value.text() {
            if let Some(source) = allowed
                .iter()
                .find(|source| text.as_str().eq(&Some(source)))
            {
                return (Some(source.clone()), None);
            }
        }
        (
            None,
            Some(format!("입력 lockset {}={} 는 어휘 밖이다(허용 {:?} · 소유 {}) — 출처 미상의 사람 값으로 본다", key, value.to_record().repr(), allowed, VOCAB_REL)),
        )
    }
}

// ── candidate · declared axes · batch plan ──────────────────────────────────────────────────────────────────────────

fn load_candidate(path: &Path) -> Step<ModelJson> {
    if !is_file(path) {
        return Err(die_py(
            1,
            Message::new()
                .lit("--candidate 파일 없음: ")
                .path(path)
                .done(),
        ));
    }
    let mut candidate = load_lockset_json(path).map_err(|failure| {
        let name = path.to_string_lossy();
        let hint = if name.ends_with(".yaml") || name.ends_with(".yml") {
            " — YAML 로 보인다. --candidate 는 **JSON** 만 받는다(simlog 의 trial*_candidate.yaml 은 사람이 읽으라고 만든 *산출물*이지 입력 형식이 아니다)."
        } else {
            ""
        };
        die_py(1, Message::new().lit("--candidate 파싱 실패: ").path(path).lit(" (").text(&failure.message()).lit(")").lit(hint).done())
    })?;
    let Some(fields) = candidate.value().object() else {
        return Err(die(1, "--candidate JSON 은 lock-set dict 여야 함"));
    };
    if fields.get("id").is_none() {
        candidate.set_field("id", Value::from("s1"));
    }
    Ok(candidate)
}

fn next_soft_value<'a>(candidate: &'a Map<String, Value>, knob: &str) -> Option<&'a Value> {
    let choices = native_field(candidate, &format!("{knob}_candidates")).as_array()?;
    let current = native_field(candidate, knob);
    let index = choices
        .iter()
        .position(|choice| same_soft_value(choice, current));
    choices.get(index.map_or(0, |index| index + 1))
}

fn same_soft_value(left: &Value, right: &Value) -> bool {
    match (left, right) {
        // The first matching choice determines the next one. Object order
        // matters even when the object is nested inside another choice.
        (Value::Object(left), Value::Object(right)) => {
            left.len() == right.len()
                && left
                    .iter()
                    .zip(right.iter())
                    .all(|((lk, lv), (rk, rv))| lk == rk && same_soft_value(lv, rv))
        }
        (Value::Array(left), Value::Array(right)) => {
            left.len() == right.len()
                && left
                    .iter()
                    .zip(right)
                    .all(|(left, right)| same_soft_value(left, right))
        }
        _ => left == right,
    }
}

/// `_declared_axis(cfg, key)` strict: `(value, state, source sentence)`.
fn declared_axis(cfg: &Value, key: &str) -> Step<(Option<i64>, &'static str, String)> {
    let axes = &cfg["declared_axes"];
    if axes.is_null() {
        return Ok((None, "absent", "config.declared_axes 블록 없음".into()));
    }
    let Some(d) = axes.as_object() else {
        return Err(die(5, "config.declared_axes 는 매핑이어야 한다(비매핑)"));
    };
    let Some(val) = d.get(key) else {
        return Ok((
            None,
            "absent",
            format!("config.declared_axes.{} 키 없음", key),
        ));
    };
    if val.is_null() {
        return Ok((
            None,
            "null",
            format!("config.declared_axes.{}=null(선언하지 않았다)", key),
        ));
    }
    match crate::model_dyn::json_integer(val) {
        Some(n) if n >= BigInt::from(1) => {
            Ok((i64::try_from(n).ok(), "declared", format!("config.declared_axes.{}", key)))
        }
        _ => Err(die_py(
            5,
            Message::new()
                .lit(&format!("config.declared_axes.{}={}", key, Record::from(val.clone()).repr()))
                .lit(" 는 양의 정수 또는 null 이어야 한다 — 모르면 null 로 '선언하지 않았다'를 적는다(campaigns/README.md §셀 값의 두 계층).")
                .done(),
        )),
    }
}

pub struct BatchPlan {
    derive: bool,
    hand_batch: Option<i64>,
    requirement: Option<i64>,
    requirement_state: &'static str,
    requirement_source: String,
    typical: Option<i64>,
    typical_state: &'static str,
    typical_source: String,
    prior_batch: Option<Record>,
    prior_kv: Option<Record>,
    anomalies: Vec<String>,
}

fn batch_plan(candidate: &mut ModelJson, cfg: &Value, vocab: &Vocab) -> Step<BatchPlan> {
    for (key, derived) in [
        ("batch_source", &BATCH_DERIVED[..]),
        ("kv_source", &KV_DERIVED[..]),
    ] {
        let knob = vocab.knob(key);
        if !derived.iter().all(|d| knob.iter().any(|k| k == d)) {
            return Err(die(5, &format!("explorer 파생 분류 {}={:?} 가 소유자 어휘 {:?} 밖이다 — 검증기 어휘가 바뀌었는데 분류가 따라가지 않았다({}).", key, derived, knob, VOCAB_REL)));
        }
    }
    let fields = candidate.value().object().expect("candidate lockset");
    let lock_batch = fields.field("batch");
    if !lock_batch.is_null() {
        let valid = match lock_batch.type_name() {
            "int" => lock_batch
                .strict_integer()
                .is_some_and(|batch| batch >= BigInt::from(1)),
            "float" => lock_batch
                .float()
                .is_ok_and(|batch| batch >= 1.0 && batch.trunc() == batch),
            _ => false,
        };
        if !valid {
            return Err(die_py(5, Message::new().lit(&format!("lockset batch={}", lock_batch.to_record().repr())).lit(" 는 양의 정수 또는 null 이어야 한다 — 비워 두면(null) explorer 가 min(concurrency_requirement, KV_fit@L) 로 산출하고, 사람이 적은 수는 손레버로 보존된다(references/kv-clamp.md §3).").done()));
        }
    }
    let (lock_src, src_anomaly) = vocab.input_source("batch_source", fields.field("batch_source"));
    let lock_kv = fields.field("kv_cache_memory_bytes");
    let (kv_src, kv_anomaly) = vocab.input_source("kv_source", fields.field("kv_source"));
    let (req, req_state, req_src) = declared_axis(cfg, "concurrency_requirement")?;
    let (typ, typ_state, typ_src) = declared_axis(cfg, "typical_request_tokens")?;
    let max_len = fields.field("max_model_len");
    if let (Some(t), false) = (typ, max_len.is_null()) {
        let m = lockset_integer(max_len).unwrap_or(0);
        if t > m {
            return Err(die_py(
                5,
                Message::new()
                    .lit(&format!(
                        "config.declared_axes.typical_request_tokens={} > max_model_len=",
                        t
                    ))
                    .field(max_len)
                    .lit(" — 요청 한 건은 max_model_len 을 넘을 수 없다(선언 결함).")
                    .done(),
            ));
        }
    }
    let mut plan = BatchPlan {
        derive: true,
        hand_batch: None,
        requirement: req,
        requirement_state: req_state,
        requirement_source: req_src,
        typical: typ,
        typical_state: typ_state,
        typical_source: typ_src,
        prior_batch: None,
        prior_kv: None,
        anomalies: [src_anomaly, kv_anomaly].into_iter().flatten().collect(),
    };
    let discard_batch = lock_src
        .as_deref()
        .is_some_and(|source| BATCH_DERIVED.contains(&source));
    let discard_kv = kv_src
        .as_deref()
        .is_some_and(|source| KV_DERIVED.contains(&source));
    if !lock_batch.is_null() && !discard_batch {
        plan.derive = false;
        plan.hand_batch = lockset_integer(lock_batch);
    } else if !lock_batch.is_null() {
        plan.prior_batch = Some(lock_batch.to_record());
    }
    if !lock_kv.is_null() && discard_kv {
        plan.prior_kv = Some(lock_kv.to_record());
    }
    if plan.prior_batch.is_some() {
        candidate.set_field("batch", Value::Null);
    }
    if plan.prior_kv.is_some() {
        candidate.set_field("kv_cache_memory_bytes", Value::Null);
    }
    Ok(plan)
}

fn kv_fit_length(plan: &BatchPlan, cand: &Map<String, Value>) -> Option<i64> {
    if !plan.derive || native_field(cand, "batch").is_null() {
        return None;
    }
    plan.typical
        .or_else(|| trial_integer(native_field(cand, "max_model_len")))
}

fn math_plan(plan: &BatchPlan) -> Plan {
    Plan {
        derive_mode: plan.derive,
        requirement: plan.requirement,
        requirement_state: plan.requirement_state.to_string(),
        requirement_source: plan.requirement_source.clone(),
        typical: plan.typical,
        typical_source: plan.typical_source.clone(),
        prior_batch: plan
            .prior_batch
            .as_ref()
            .and_then(|value| lockset_integer(ModelValue::Wire(value))),
    }
}

/// Trial corrections extend this ordered report at the point each field is first observed.
fn derivation_record(plan: &BatchPlan, derived: &sm::Derivation) -> Map<String, Value> {
    [
        ("formula", Value::from("max_num_seqs = min(concurrency_requirement, KV_fit@L) · KV_fit@L = floor(kv_fit_tokens ÷ L)")),
        ("mode", Value::from(if plan.derive { "derive" } else { "hand-lever" })),
        ("applied", Value::from(derived.applied)),
        ("concurrency_requirement", Value::from(plan.requirement)),
        ("concurrency_requirement_state", Value::from(plan.requirement_state)),
        ("concurrency_requirement_source", Value::from(plan.requirement_source.as_str())),
        ("kv_fit_length", Value::from(derived.kv_fit_length)),
        ("kv_fit_length_source", Value::from(derived.kv_fit_length_source.as_str())),
        ("kv_fit_tokens", Value::from(derived.kv_fit_tokens)),
        ("kv_fit_tokens_source", Value::from(derived.kv_fit_tokens_source.as_str())),
        ("kv_fit", Value::from(derived.kv_fit)),
        ("batch", Value::from(derived.batch)),
        ("batch_source", Value::from(derived.batch_source)),
        ("verified", Value::from(derived.verified)),
        ("reason", Value::from(derived.reason.as_str())),
        // Reserve the original position for an arbitrary-precision prior batch.
        ("prior_batch", Value::Null),
    ].into_iter().map(|(key, value)| (key.into(), value)).collect()
}

// ── profile helpers ─────────────────────────────────────────────────────────────────────────────────────────────────

fn profile_of(profile: Option<ModelObject<'_>>) -> Profile {
    let f = |key| profile.and_then(|fields| fields.field(key).float().ok());
    Profile {
        weights_gib: f("weights_gib"),
        kv_cache_gib: f("kv_cache_gib"),
        kv_cache_tokens: f("kv_cache_tokens").map(|v| v as i64),
        non_kv_overhead_gib: f("non_kv_overhead_gib"),
        gmu_trial: f("gmu_trial"),
        device_total_gib: f("device_total_gib"),
        gmu_used: f("gmu_used"),
        gmu_source: None,
        max_concurrency: f("max_concurrency"),
        // set from the trial log by the loop (`vllm_log::attention_block_size`) — not a `parse_log` field
        block_tokens: None,
    }
}

/// `_enrich_overhead` in place on the dict (the added keys keep the original's order).
fn enrich_trial_profile(
    trial: &mut ModelJson,
    device_total: f64,
    gmu_fallback: Option<f64>,
    explicit: bool,
) {
    let fields = trial.value().object().expect("trial record");
    let mut profile = profile_of(fields.field("vllm_profile").object());
    if profile.non_kv_overhead_gib.is_some() {
        return;
    }
    sm::enrich_overhead(&mut profile, device_total, gmu_fallback, explicit);
    let Some(overhead) = profile.non_kv_overhead_gib else {
        return;
    };
    let numbers = [
        ("non_kv_overhead_gib", overhead),
        ("device_total_gib", device_total),
        ("gmu_used", profile.gmu_used.unwrap_or(0.0)),
    ];
    let source = profile.gmu_source.as_deref().unwrap_or("");
    // A profile can supply a string such as "inf" that the formula reads as a float.
    if numbers.iter().any(|(_, value)| !value.is_finite()) {
        if let ModelJson::Native(value) = trial {
            *trial = ModelJson::Wire(std::mem::take(value).into());
        }
    }
    match trial {
        ModelJson::Native(Value::Object(trial)) => {
            let Some(Value::Object(fields)) = trial.get_mut("vllm_profile") else {
                unreachable!("profile enrichment requires an object");
            };
            for (key, value) in numbers {
                fields.insert(key.into(), Value::from(value));
            }
            fields.insert("gmu_source".into(), Value::from(source));
        }
        ModelJson::Wire(agent_runtime_support::json::wire::Record::Object(trial)) => {
            use crate::model_files::set_record_field;
            use agent_runtime_support::json::wire::Record;

            let Some((_, Record::Object(fields))) = trial
                .iter_mut()
                .find(|(key, _)| key.as_str() == Some("vllm_profile"))
            else {
                unreachable!("profile enrichment requires an object");
            };
            for (key, value) in numbers {
                set_record_field(fields, key, Record::Float(value));
            }
            set_record_field(
                fields,
                "gmu_source",
                Record::String(source.to_owned().into()),
            );
        }
        _ => unreachable!("trial record"),
    }
}

/// The node's memory model from the manifest fact only (plan_26120817 D6''): no `/proc/meminfo` guess, absent = fail closed.
fn is_unified_memory(man: &Value) -> Step<Option<bool>> {
    let (mm, _) = memory_model(man)?;
    Ok(Some(mm == crate::gmu_policy::MemoryModel::Unified))
}

fn is_campaign_cell_lockset(root: &Path, path: &Path) -> bool {
    let Ok(path) = crate::model_files::checked_path(path) else {
        return false;
    };
    let real = |path: &Path| std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let (rp, rr) = (real(path), real(root));
    let Ok(rel) = rp.strip_prefix(&rr) else {
        return false;
    };
    let parts: Vec<String> = rel
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    parts.len() == 5
        && parts[0] == "campaigns"
        && parts[1] != "_template"
        && parts[2] == "cells"
        && parts[4] == "lockset.json"
}

/// The served inputs lite ② already refused on this cell (`cell.status.json` `lite_server_failed.events[].knobs`, the writer
/// `campaign_init --cell-set --lite-raw`): a converged candidate equal to one of them is the same failure fingerprint, not a
/// convergence (plan_26120919 lane A — no count deduction). Outside a campaign cell: none.
fn lite_failed_inputs(root: &Path, cand_path: &Path) -> Step<(Vec<Map<String, Value>>, Option<String>)> {
    if !is_cell_lockset(root, cand_path) {
        return Ok((Vec::new(), None));
    }
    let candidate = crate::model_files::checked_path(cand_path).map_err(raised)?;
    let real = std::fs::canonicalize(candidate).unwrap_or_else(|_| candidate.to_owned());
    let state = real.with_file_name("cell.status.json");
    let rel = state.strip_prefix(root).unwrap_or(&state);
    let rel = crate::model_files::os_display(rel.as_os_str());
    if !is_file(&state) {
        return Ok((Vec::new(), Some(format!("{} 부재(셀 상태 미기록 — lite ② 실패 입력 없음)", rel))));
    }
    let unreadable = |why: String| {
        die_py(
            5,
            Message::new()
                .lit(&format!("셀 상태 {} 를 읽을 수 없다(", rel))
                .lit(&why)
                .lit(") — lite ② 실패 입력을 모르면 수렴을 판정할 수 없다(없음으로 접지 않는다)")
                .done(),
        )
    };
    let text = std::fs::read_to_string(&state).map_err(|e| unreadable(e.to_string()))?;
    let status: Value = serde_json::from_str(&text).map_err(|e| unreadable(e.to_string()))?;
    let failed = status
        .get("lite_server_failed")
        .and_then(|r| r.get("events"))
        .and_then(Value::as_array)
        .map(|events| {
            events
                .iter()
                .filter_map(|e| e.get("knobs").and_then(Value::as_object).cloned())
                .collect()
        })
        .unwrap_or_default();
    Ok((failed, Some(format!("{} lite_server_failed.events", rel))))
}

/// The cell id of a campaign cell lockset (`campaigns/<id>/cells/<cell>/lockset.json`).
fn campaign_cell_of(root: &Path, path: &Path) -> Option<String> {
    if !is_campaign_cell_lockset(root, path) {
        return None;
    }
    std::fs::canonicalize(path)
        .ok()?
        .parent()?
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
}

/// A stop's resumable checkpoint: `<run_dir>/checkpoint.json` always, and inside a campaign the cell identity ledger through its
/// one writer (`campaign_init --identity CELL --identity-op checkpoint`). A ledger write that fails is said aloud (stderr and
/// the checkpoint file), never swallowed; the exit status stays the stop's.
#[allow(clippy::too_many_arguments)]
fn write_checkpoint(
    streams: &mut Streams,
    root: &Path,
    cand_path: &Path,
    run_dir: &Path,
    run_id: &str,
    model_id: &str,
    stop: &es::Stopped,
    search: &es::Search,
    cand: &Map<String, Value>,
) -> PathBuf {
    let path = run_dir.join("checkpoint.json");
    let mut record = es::checkpoint_record(stop, search, run_id, cand);
    let rel = |p: &Path| p.strip_prefix(root).unwrap_or(p).to_string_lossy().into_owned();
    if let Some(cell) = campaign_cell_of(root, cand_path) {
        let launcher = root.join(".claude/skills/terraforming_node/scripts/campaign_init.sh");
        // the checkpoint body is on disk before the ledger points at it
        let _ = std::fs::write(&path, serde_json::to_string_pretty(&record).unwrap_or_default());
        let out = std::process::Command::new("bash")
            .arg(&launcher)
            .args(["--identity", &cell, "--identity-op", "checkpoint", "--stop-reason", stop.reason.as_str()])
            .args(["--model", model_id, "--source"])
            .arg(format!("vllm-recipe-explorer simulate {}", rel(run_dir)))
            .arg("--best-so-far")
            .arg(rel(&path))
            .args(["--utc", &now_iso()])
            .current_dir(root)
            .output();
        let (ok, detail) = match out {
            Ok(o) => (
                o.status.success(),
                format!(
                    "rc={} {} {}",
                    o.status.code().unwrap_or(-1),
                    String::from_utf8_lossy(&o.stdout).trim(),
                    String::from_utf8_lossy(&o.stderr).trim()
                ),
            ),
            Err(e) => (false, format!("{}: {e}", launcher.display())),
        };
        if ok {
            streams.eprint(&format!("[recipe] 캠페인 셀 {cell} 체크포인트 기록({}) · {detail}", stop.reason.as_str()));
        } else {
            streams.eprint(&format!(
                "[recipe] ⚠ 캠페인 셀 {cell} 체크포인트 원장 기록 실패 — {detail} (체크포인트 본문은 {} 에 있다)",
                rel(&path)
            ));
        }
        record["campaign_checkpoint"] = json!({"cell": cell, "ok": ok, "detail": detail});
    }
    let _ = std::fs::write(&path, serde_json::to_string_pretty(&record).unwrap_or_default());
    path
}

/// One line of the run's trial ledger (`<run_dir>/trial_ledger.jsonl`, append-only raw vault). A failed write is returned to
/// the caller, which says it aloud.
fn ledger_append(run_dir: &Path, record: &Value) -> Result<(), String> {
    use std::io::Write as _;
    let path = run_dir.join("trial_ledger.jsonl");
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .and_then(|mut f| writeln!(f, "{}", serde_json::to_string(record).unwrap_or_default()))
        .map_err(|e| format!("{}: {e}", path.display()))
}

fn is_cell_lockset(root: &Path, p: &Path) -> bool {
    is_campaign_cell_lockset(root, p)
}

// ── RAM gate host ───────────────────────────────────────────────────────────────────────────────────────────────────

struct GateHost<'a> {
    system: System,
    streams: &'a mut Streams,
}

impl Provider for GateHost<'_> {
    fn mem_available_mib(&mut self) -> Res<agent_runtime_support::json::wire::Record> {
        self.system.mem_available_mib()
    }
    fn try_drop_caches(&mut self) -> Res<bool> {
        self.system.try_drop_caches()
    }
    fn available_mib(&mut self) -> Res<Option<BigInt>> {
        self.system.available_mib()
    }
}

impl memory::Host for GateHost<'_> {
    fn write_stderr(&mut self, text: &str) -> Res<()> {
        self.streams.stderr.push_str(text);
        Ok(())
    }
    fn call_log(&mut self, _message: &str) -> Res<()> {
        Ok(())
    }
}

// ── run_trial (mock / dry-run in process; the real docker session through run_trial_session) ──────────────────────────

struct TrialOpts {
    image: Option<std::ffi::OsString>,
    timeout: f64,
    dry_run: bool,
    mock_profile: Option<PathBuf>,
    served_model_name: Option<String>,
    port: Option<i64>,
    nas_mount: std::ffi::OsString,
    nas_container_root: std::ffi::OsString,
    tiktoken_host_path: Option<std::ffi::OsString>,
    jit_cache_root: std::ffi::OsString,
    max_jobs: Option<i64>,
    manifest: PathBuf,
    tp: i64,
    checkpoint_bytes: Option<i64>,
    unified_memory: Option<bool>,
    overhead_mib: Option<i64>,
}

fn run_trial(candidate: &ModelJson, run_dir: &Path, n: i64, o: &TrialOpts) -> R<ModelJson> {
    let log_path = join(run_dir, format!("trial{n:02}_vllm.log"));
    if o.dry_run || o.mock_profile.is_some() {
        let mock = raise(o.mock_profile.as_deref().map(read_model_json).transpose())?
            .unwrap_or(ModelJson::Native(Value::Null));
        let prov = if o.mock_profile.is_some() {
            PROVENANCE_MOCK
        } else {
            PROVENANCE_DRY_RUN
        };
        return raise(mock_trial_record(
            candidate.clone(),
            n,
            mock,
            &log_path,
            prov,
        ));
    }
    let opts = SessionOpts {
        image: o.image.clone(),
        timeout: Some(o.timeout),
        port: o.port,
        served_model_name: o.served_model_name.clone(),
        nas_mount: Some(o.nas_mount.clone()),
        nas_container_root: Some(o.nas_container_root.clone()),
        tiktoken_host_path: o.tiktoken_host_path.clone(),
        jit_cache_root: Some(o.jit_cache_root.clone()),
        max_jobs: o.max_jobs,
        manifest: Some(o.manifest.clone()),
        tp: Some(o.tp),
        checkpoint_bytes: o.checkpoint_bytes,
        unified_memory: o.unified_memory,
        overhead_mib: o.overhead_mib,
        ..SessionOpts::default()
    };
    let stop = |e: SessionError| match e {
        SessionError::Stop { status, text } => Stop::Raw(status, text),
        SessionError::Error(f) => Stop::Die(raised(f)),
    };
    // `recipe.py` called `run_trial.run_trial()` directly: the grounding backstop of `run_trial.py main()` is not on this path; the
    // budget declaration is inside the session.
    run_session_with_candidate(candidate.clone(), run_dir, n, &opts).map_err(stop)
}

/// plan_26111708 B L2: a formula clamp never goes back under the clamp the engine's own one-request shortfall raised to
/// (`floor`) — it is lifted to the floor, or is structural when the floor is over the computed ceiling. The computed ceiling is
/// remembered for the next raise.
fn keep_measured_floor(
    mut res: sm::Clamp,
    floor: Option<i64>,
    last_max_safe: &mut Option<i64>,
) -> sm::Clamp {
    if res.max_safe.is_some() {
        *last_max_safe = res.max_safe;
    }
    if let (Some(kv), Some(f)) = (res.kv, floor) {
        if kv < f {
            match res.max_safe {
                Some(ceiling) if f > ceiling => {
                    res.kv = None;
                    res.fail = Some(("vram_infeasible", format!("엔진 실측 1건 하한 {} B > max_safe_kv={} → max_model_len 요청 1건도 배포 천장에 들지 않는다(HITL).", f, ceiling)));
                }
                _ => {
                    res.kv = Some(f);
                    res.note = format!("{} · 산식 클램프 {} B < 엔진 실측 1건 하한 {} B → 하한으로 올림(vllm-needed-measured).", res.note, kv, f);
                }
            }
        }
    }
    res
}

// ── the command ─────────────────────────────────────────────────────────────────────────────────────────────────────

pub struct Args {
    pub config: PathBuf,
    pub candidate: PathBuf,
    pub dry_run: bool,
    pub mock_profile: Option<PathBuf>,
    pub run_id: Option<String>,
    pub topic: Option<String>,
    /// `--image`; `None` only on the docker-free paths (the real trial requires it · plan_26111708 B L1).
    pub image: Option<std::ffi::OsString>,
    pub timeout: i64,
    pub overhead_mib: Option<i64>,
    pub force: bool,
    pub lockset_out: Option<PathBuf>,
}

fn trial_gmu<'a>(
    trial: ModelObject<'a>,
    cand: &'a Map<String, Value>,
) -> (ModelValue<'a>, &'static str) {
    let effective = trial.field("effective_gmu");
    if effective.is_null() {
        (
            ModelValue::Native(native_field(cand, "gpu_memory_utilization")),
            "candidate.gpu_memory_utilization(트라이얼 요청값)",
        )
    } else {
        (effective, "run_trial.effective_gmu(실제 emit 값)")
    }
}

fn report_float(key: &str, number: f64) -> Step<Value> {
    Number::from_f64(number).map(Value::Number).ok_or_else(|| {
        raised(Error::new(
            ErrorKind::Value,
            format!("$.{key}: a NaN or infinite float is not JSON"),
        ))
    })
}

fn gmu_roles_record(roles: &Roles, trial: Option<(ModelValue<'_>, &'static str)>) -> Step<Record> {
    let record: Map<String, Value> = [
        ("flow", Value::from(roles.flow)),
        ("deploy_gmu", report_float("deploy_gmu", roles.deploy_gmu)?),
        ("deploy_gmu_source", Value::from(roles.deploy_gmu_source.as_str())),
        ("deploy_gmu_declared", report_float("deploy_gmu_declared", roles.deploy_gmu_declared)?),
        ("deploy_gmu_role", Value::from("배포 yaml gpu-memory-utilization · 클램프 산식 per_card_vram × deploy_gmu − weights/TP − overhead/TP")),
        ("gate_margin", report_float("gate_margin", roles.gate_margin)?),
        ("gate_margin_source", Value::from(roles.gate_margin_source.as_str())),
        ("gate_margin_role", Value::from("예산 검증 게이트 승수(sim_classify 천장 = budget × gate_margin)")),
        ("budget_gib", report_float("budget_gib", roles.budget_gib)?),
        ("budget_source", Value::from(roles.budget_source.as_str())),
        ("gpu_model", Value::from(roles.gpu_model.as_str())),
        ("tp_divisor", Value::from(roles.tp_divisor)),
    ].into_iter().map(|(key, value)| (key.into(), value)).collect();
    let Record::Object(mut record) = Record::from(Value::Object(record)) else {
        unreachable!()
    };
    if let Some((gmu, source)) = trial {
        record.set("trial_gmu", gmu.to_record());
        record.set("trial_gmu_source", string(source));
    }
    Ok(Record::Object(record))
}

fn now_iso() -> String {
    crate::feedback::local_now_iso()
}

fn write_lockset(path: &Path, lockset: &Record) -> R<()> {
    let mut text = raise(
        operation_record::render(lockset, false, Layout::Pretty(2))
            .map_err(|error| Error::new(error.kind(), "json dump 실패")),
    )?;
    text.push('\n');
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    raise(crate::recipe_set::write_text(path, &text, false))
}

/// CHECK-ONLY engine seam (test plane): the F layer of `selftest_gmu_roles_batch` swaps the trial engine for a deterministic fake,
/// exactly where the retired Python self-test replaced `recipe.run_trial` / `preload_ram_gate` / `feedback_append`. It is reachable
/// only through the library ([`super::simulate_with_engine`]); the `recipe` command line never installs one (production passes
/// `None`), so no flag or environment variable can turn a deployed run into a fake one. A fake result must label itself
/// (`provenance` `mock`) — the loop's provenance check still applies.
pub trait TrialEngine {
    /// The trial result for `cand` (what `run_trial` returns): replaces the docker session, the mock profile and the RAM gate.
    fn run_trial(&mut self, cand: &Map<String, Value>, trial_number: i64) -> Map<String, Value>;
    /// The converged feedback record (what `feedback::append` would write): captured instead of written.
    fn feedback(&mut self, record: &Map<String, Value>);
}

/// `cmd_simulate(args)` — the exit status (0 converged · 3 Model-C), or what stops it — with an optional [`TrialEngine`] (the
/// self-test's fake engine; the command line always passes `None` = the real trial path).
pub fn cmd_simulate_engine(
    streams: &mut Streams,
    a: &Args,
    root: &Path,
    skill_root: &Path,
    mut engine: Option<&mut dyn TrialEngine>,
) -> R<i32> {
    let cfg = load_config(&a.config)?;
    let model_path = model_path(&cfg)?;
    let (man, mpath) = read_manifest(root)?;
    let nas_root = nas_root(&cfg, &man);
    if cfg["vram_budget_gb"].is_null() {
        return Err(die(1, "config.vram_budget_gb 누락").into());
    }
    let default_container_root = Value::from("/app/models");
    let container_root = cfg
        .get("nas_container_root")
        .unwrap_or(&default_container_root);
    let tp = resolve_tp(&cfg, root)?;
    guard_tp(tp, root)?;
    let vocab = lockset_vocab(root)?;
    let mut lockset_out = a.lockset_out.clone();
    if lockset_out.is_none() && is_campaign_cell_lockset(root, &a.candidate) {
        lockset_out = Some(a.candidate.clone());
        streams.eprint(&Message::new().lit("[recipe] ⓘ --candidate 가 캠페인 셀 lockset 이다 — 수렴 각인을 그 파일에 쓴다(--lockset-out 기본값): ").path(&a.candidate).done());
    }
    if let Some(out) = &lockset_out {
        let real = |p: &Path| std::fs::canonicalize(p).ok();
        if out.exists() && !a.force && real(out) != real(&a.candidate) {
            return Err(die_py(1, Message::new().lit("--lockset-out 대상이 이미 있다: ").path(out).lit(" — --candidate 와 같은 파일(셀 lockset materialize)이 아니면 --force 로만 덮어쓴다.").done()).into());
        }
    }

    let roles = gpu_roles(streams, &cfg, tp, root)?;
    let budget = roles.budget_gib;
    let gate_margin = roles.gate_margin;
    let deploy_gmu = roles.deploy_gmu;
    let tp_divisor = roles.tp_divisor;
    streams.eprint(&format!(
        "[recipe] gmu 역할({} 흐름): deploy_gmu={:.3} ({}) · gate_margin={:.3} ({}) · budget=per_card_vram {:.2} GiB ({}) · gpu_model={} · TP={}(÷{}) · lockset gmu_source={}",
        roles.flow, deploy_gmu, roles.deploy_gmu_source, gate_margin, roles.gate_margin_source, budget, roles.budget_source, roles.gpu_model, tp, tp_divisor, roles.gmu_source
    ));
    if roles.gmu_source != "target_gmu" {
        streams.eprint(&format!("[recipe] ⚠ 배포 gmu 가 정본 칸(target_gpu.target_gmu)에서 오지 않았다 — {}. lockset gmu_source={} 로 각인한다.", roles.deploy_gmu_source, roles.gmu_source));
    }
    if deploy_gmu > gate_margin + 1e-9 {
        streams.eprint(&format!("[recipe] ⓘ deploy_gmu {:.3} > gate_margin {:.3} — 클램프 산식 천장(budget×deploy_gmu)이 검증 게이트 천장(budget×gate_margin)보다 높다. 게이트는 weights+overhead 만 본다(기재 · 차단 ✗).", deploy_gmu, gate_margin));
    }
    let (dtp, dtp_state, dtp_src) = declared_axis_tp(&cfg);
    let declared_axes_check = json!({
        "tp": {
            "declared": dtp,
            "declared_state": dtp_state,
            "declared_source": &dtp_src,
            "resolved": tp,
            "resolved_source": "resolve_tp(config override > manifest)",
            "match": dtp.map(|declared| declared == tp),
        },
    });
    match dtp {
        Some(d) if d != tp => streams.eprint(&format!("[recipe] ⚠ declared_axes.tp={} ≠ 해소 TP={} — TP 의 권위는 manifest 다. 선언을 고쳐라(기재 · 차단 ✗).", d, tp)),
        None if dtp_state == "malformed" => streams.eprint(&format!("[recipe] ⚠ {} — 해소 TP={} 와 대조하지 못했다(기재 · 차단 ✗).", dtp_src, tp)),
        _ => {}
    }

    let (container_path, parsed) = parse_serving_model(model_path, &nas_root, container_root)?;

    let mut candidate = load_candidate(&a.candidate)?;
    let raw_lockset = candidate.clone();
    let fields = candidate.value().object().expect("candidate lockset");
    let quant = fields
        .field("kv_cache_quant")
        .text()
        .and_then(|text| text.as_str().map(str::to_owned));
    // KV bytes per element: the shared dtype table, the checkpoint kv_cache_scheme, else the tracked substitute (never a
    // silent 2 · plan_26120817 stage 2).
    let kv_bytes = crate::dtype_bytes::kv_cache_bytes(quant.as_deref(), parsed.kv_scheme_bits)
        .map_err(|message| die(5, &message))?;
    streams.eprint(&format!(
        "[recipe] KV 원소 바이트 = {} ← {}",
        kv_bytes.bytes, kv_bytes.source
    ));
    let kv_dtype_bytes = kv_bytes.bytes;
    let plan = batch_plan(&mut candidate, &cfg, &vocab)?;
    let mut kv_origin: Option<&str> = if !candidate
        .value()
        .get("kv_cache_memory_bytes")
        .expect("candidate lockset")
        .is_null()
    {
        Some("input")
    } else {
        None
    };
    {
        let tail1 = if !plan.derive {
            format!(
                " · 손레버 batch={} 유지(덮어쓰기 ✗ · KV-fit 은 대조 기재)",
                plan.hand_batch.unwrap_or(0)
            )
        } else if let Some(pb) = &plan.prior_batch {
            format!(
                " · 직전 산출 batch={} 는 승계하지 않는다",
                operation_record::display(pb)
            )
        } else {
            String::new()
        };
        let tail2 = plan.prior_kv.as_ref().map_or(String::new(), |kv| {
            format!(" · 직전 산출 KV 클램프={} 는 승계하지 않는다(trial1 을 언클램프 실측으로 되돌린다)",
                operation_record::display(kv))
        });
        let showi = |v: Option<i64>| v.map_or("None".to_string(), |x| x.to_string());
        streams.eprint(&format!(
            "[recipe] max-num-seqs 계획: mode={} · 요구={}({}) · 대표 길이={}({}){}{}",
            if plan.derive { "derive" } else { "hand-lever" },
            showi(plan.requirement),
            plan.requirement_state,
            showi(plan.typical),
            plan.typical_state,
            tail1,
            tail2
        ));
    }
    for an in &plan.anomalies {
        streams.eprint(&format!("[recipe] ⚠ {}(기재 · 차단 ✗)", an));
    }

    // trial inputs
    for (key, text) in [
        (
            "model_path_container",
            &container_path
                .to_str()
                .expect("model path came from UTF-8 YAML")
                .to_owned(),
        ),
        ("model_id", &parsed.model_id),
    ] {
        if candidate
            .value()
            .object()
            .expect("candidate lockset")
            .get(key)
            .is_none()
        {
            candidate.set_field(key, Value::String(text.clone()));
        }
    }
    // A harmony candidate (gpt-oss parsers) needs its tiktoken host directory before any trial runs: the trial would refuse it
    // anyway, and the converged env must carry it to the compose serve plane (camp-26120915).
    {
        let fields = candidate.value().object().expect("candidate lockset");
        let parser = |key: &str| {
            fields.get(key).and_then(|value| value.text()).and_then(|text| text.as_str().map(str::to_owned))
        };
        let harmony = recipe_set::harmony_needs_tiktoken(
            parser("reasoning_parser").as_deref(),
            parser("tool_call_parser").as_deref(),
        );
        let host_path = cfg["tiktoken_host_path"].as_str();
        if let Some(problem) = recipe_set::tiktoken_host_path_problem(harmony, host_path) {
            return Err(Stop::Die(die(1, &problem)));
        }
    }
    let serving = &cfg["serving"];
    let served = &serving["served_model_name"];
    if json_truthy(served)
        && candidate
            .value()
            .object()
            .expect("candidate lockset")
            .get("served_model_name")
            .is_none()
    {
        candidate.set_field("served_model_name", served.clone());
    }
    if candidate
        .value()
        .object()
        .expect("candidate lockset")
        .get("gpu_memory_utilization")
        .is_none()
    {
        candidate.set_field(
            "gpu_memory_utilization",
            candidate_value(&Record::Float(deploy_gmu))?,
        );
    }
    let (device_total, device_total_src) = resolve_device_total_gib(&cfg, root)?;
    streams.eprint(&format!(
        "[recipe] device_total_gib={:.2} ({})",
        device_total, device_total_src
    ));

    let run_id: String = if let Some(r) = &a.run_id {
        r.clone()
    } else {
        let topic = a.topic.clone().unwrap_or_else(|| {
            let t = if parsed.model_id.is_empty() {
                "sim".to_owned()
            } else {
                parsed.model_id.clone()
            };
            (t.replace('/', "_")).to_string()
        });
        let iso = now_iso();
        let stamp: String = format!(
            "{}{}{}{}",
            &iso[0..4],
            &iso[5..7],
            &iso[8..10],
            &iso[11..13]
        );
        let mut r = format!("{}_1_", stamp);
        r.push_str(&topic);
        r
    };
    let log = sl(RunLog::create(root, &run_id))?;
    let run_dir = log.path();
    streams.eprint(
        &Message::new()
            .lit("[recipe] simlog run_dir: ")
            .path(run_dir)
            .done(),
    );

    let overhead_cli = a.overhead_mib.filter(|v| *v != 0);
    let overhead_cfg = &cfg["budget_overhead_mib"];
    let topo = topology_of(root);
    let opts = TrialOpts {
        image: a.image.clone(),
        timeout: a.timeout as f64,
        dry_run: a.dry_run,
        mock_profile: a.mock_profile.clone(),
        served_model_name: served.as_str().map(|text| text.to_owned()),
        port: trial_integer(&serving["port"]),
        nas_mount: nas_root.as_str().unwrap_or_default().into(),
        nas_container_root: container_root.as_str().unwrap_or("/app/models").into(),
        tiktoken_host_path: cfg["tiktoken_host_path"]
            .as_str()
            .map(std::ffi::OsString::from),
        jit_cache_root: cfg["jit_cache_root"]
            .as_str()
            .filter(|path| !path.is_empty())
            .map_or_else(
                || {
                    root.join("output")
                        .join(topo)
                        .join("cache")
                        .into_os_string()
                },
                std::ffi::OsString::from,
            ),
        max_jobs: Some(trial_integer(&cfg["max_jobs"]).unwrap_or(4)),
        manifest: mpath.clone(),
        tp,
        checkpoint_bytes: parsed
            .native_weight_bytes
            .as_ref()
            .and_then(|bytes| i64::try_from(bytes).ok()),
        unified_memory: is_unified_memory(&man)?,
        overhead_mib: overhead_cli.or_else(|| {
            json_truthy(overhead_cfg)
                .then(|| trial_integer(overhead_cfg))
                .flatten()
        }),
    };

    let (lite_failed, lite_src) = lite_failed_inputs(root, &a.candidate)?;
    if !lite_failed.is_empty() {
        streams.eprint(&format!(
            "[recipe] ⓘ lite ② 실사용 불가 입력 {}건({}) — 같은 입력으로 수렴하면 같은 실패 지문(fingerprint_recurrence)으로 멈춘다(횟수 차감 ✗)",
            lite_failed.len(),
            lite_src.clone().unwrap_or_default()
        ));
    }

    let mut history: Vec<Value> = Vec::new();
    let mut converged = false;
    let mut final_trial = None;
    let mut final_class: Option<Classification<agent_runtime_support::json::wire::Record>> = None;
    let mut batch_decided = !plan.derive;
    let mut clamp_provisional = false;
    let mut derivation: Option<Map<String, Value>> = None;
    let mut engine_obs = Vec::new();
    let mut phase2_adjustments = Vec::new();
    let mplan = math_plan(&plan);
    // plan_26111708 B L2 · L3: what the engine logs measured — the hybrid attention block size (the one-request clamp floor),
    // the last computed deployed KV ceiling (the ceiling a raise is checked against) and the Mamba cache blocks it allows.
    let mut block_tokens: Option<i64> = None;
    // weights + non-KV overhead from the last trial that measured both. A clamped trial on vLLM 0.35.0 skips memory profiling
    // (no usage statement, so overhead is null); neither quantity depends on the KV clamp, so a later clamp is re-sized from
    // the run's own earlier measurement instead of stopping at Model-C (camp-26120915 qwen35-4b: trial01 8.54 + 4.04 GiB,
    // trial03 clamped and passing, re-size refused for want of the numbers trial01 already had).
    let mut measured_basis: Option<(f64, f64, i64)> = None;
    let mut last_max_safe: Option<i64> = None;
    let mut mamba_cap: Option<i64> = None;
    // the clamp the engine's own one-request shortfall raised to (a later formula clamp never goes back under it)
    let mut measured_floor: Option<i64> = None;

    // plan_26111708 B L3: a hybrid (Mamba-family) model must not reach the engine without a batch — vLLM refuses a
    // `max_num_seqs` above the Mamba cache blocks under full CUDA graphs (config/compilation.py:1503-1524), and its default
    // (256) exceeded the 83 blocks of camp P2 q36-27b. The declared concurrency requirement is the one grounded number before a
    // measurement, so the first trial carries it; without one, the engine's own refusal gives the limit (below).
    let is_hybrid = parsed.is_hybrid();
    if is_hybrid
        && plan.derive
        && candidate
            .value()
            .get("batch")
            .expect("candidate lockset")
            .is_null()
    {
        if let Some(r) = plan.requirement {
            candidate.set_field("batch", Value::from(r));
            streams.eprint(&format!("[recipe] ⓘ 하이브리드(Mamba 계열) 모델 — 첫 트라이얼부터 선언 요구 batch={} 를 넘긴다(vLLM max_num_seqs ≤ Mamba 캐시 블록 · config/compilation.py:1503-1524 · plan_26111708 B L3). 측정 뒤 min(요구, KV-fit) 로 다시 산출한다.", r));
        } else {
            streams.eprint(&String::from("[recipe] ⓘ 하이브리드(Mamba 계열) 모델 · 동시성 요구 미선언 — 첫 트라이얼은 batch 없이 간다. 엔진이 Mamba 캐시 블록 초과로 거부하면 그 보고값으로 batch 상한을 정한다(실측 · plan_26111708 B L3)."));
        }
    }

    // A derived batch or clamp from a previous run may have been cleared.
    // Keep any values still outside the native domain until the YAML writer.
    if let ModelJson::Wire(value) = &candidate {
        if let Some(native) = value.project() {
            candidate = ModelJson::Native(native);
        }
    }

    let clamp_of =
        |profile: &Profile, cand: &Map<String, Value>, block: Option<i64>| -> sm::Clamp {
            let max_len = trial_integer(native_field(cand, "max_model_len")).unwrap_or(0);
            // The clamp is sized by the requirement-derived batch; without a declared requirement it is one request even when a
            // Mamba admission cap (L3) put a `max-num-seqs` on the candidate.
            let batch = if plan.derive && plan.requirement.is_none() {
                None
            } else {
                trial_integer(native_field(cand, "batch"))
            };
            let formula = |tokens: i64| -> i64 {
                required_kv_bytes_for_model(&parsed, tokens, kv_dtype_bytes)
                    .ok()
                    .and_then(|b| i64::try_from(b).ok())
                    .unwrap_or(i64::MAX)
            };
            let mut profile = profile.clone();
            profile.block_tokens = block;
            sm::resolve_clamp_kv(
                &profile,
                max_len,
                batch,
                budget,
                deploy_gmu,
                tp_divisor,
                kv_fit_length(&plan, cand),
                &formula,
            )
        };
    let failure =
        |class, adjustment, note: &str| Classification::new(class, adjustment, note.to_string());
    // plan_26120919 lane A: the loop ends only on a content signal (no count cap). The search holds the fingerprints, the
    // refuted axes and the progress check; `basis` is the KV block size frozen at its first value in this run.
    let mut search = es::Search::default();
    let mut basis: Option<es::BlockBasis> = None;
    let mut stopped: Option<es::Stopped> = None;
    let mut infeasible: Option<Value> = None;
    let declared_bound = es::KvBound {
        bytes: (budget * deploy_gmu * GIB) as i64,
        source: format!("declared_budget(budget {budget:.2} GiB × deploy_gmu {deploy_gmu:.3})"),
    };
    let knob_map = |c: &Map<String, Value>| -> Map<String, Value> {
        let mut k = es::lockset_knobs(c);
        if k.get("tensor_parallel_size").is_none_or(Value::is_null) {
            k.insert("tensor_parallel_size".into(), Value::from(tp));
        }
        k
    };
    let stop_with = |reason: StopReason, note: &str, evidence: Value| es::Stopped { reason, note: note.to_string(), evidence };
    // A clamp the formula refused, as arithmetic: measured weights + overhead + the KV the declared context needs > the ceiling.
    let proof_of = |res: &sm::Clamp, profile: &Profile, trial: i64| -> Option<Value> {
        es::infeasibility_proof(
            res.required,
            res.max_safe,
            profile.weights_gib,
            profile.non_kv_overhead_gib,
            budget,
            deploy_gmu,
            tp_divisor,
            &format!("measured weights/overhead · trial{trial:02} · {}", res.fail.as_ref().map_or("", |f| f.1.as_str())),
        )
    };
    let append_record = |record: Map<String, Value>, history: &mut Vec<Value>| -> R<()> {
        let record = Value::Object(record);
        sl(log.append_correction(&record))?;
        history.push(record);
        Ok(())
    };

    // plan_26120919 §2·§5: a real run bound to a campaign cell judges recurrence against the cell's earlier runs, keeps the
    // cell's frozen KV block size and refuted axes, and asks the receipt gate before every load (`cell_campaign`).
    let real_run = !a.dry_run && a.mock_profile.is_none() && engine.is_none();
    let cell = if real_run {
        cell_campaign::Cell::of(root, &a.candidate, cfg["serving"]["config_name"].as_str().unwrap_or_default())
    } else {
        None
    };
    let cell_image = match &cell {
        Some(_) => a.image.as_ref().and_then(|i| i.to_str()).and_then(cell_campaign::image_digest),
        None => None,
    };
    if let Some(c) = &cell {
        let lines = c.read_ledger().map_err(|why| {
            die(5, &format!("셀 트라이얼 원장을 읽을 수 없다 — {why} (이전 결정을 모르면 재출현을 판정할 수 없다 · 없음으로 접지 않는다)"))
        })?;
        let (prior, skipped) = es::prior_decisions(&lines);
        let injected = lines.iter().filter(|l| l["provenance"].as_str() == Some("injected")).count();
        streams.eprint(&format!(
            "[recipe] 캠페인 셀 {}/{} 결속(모델 {}) — 셀 트라이얼 원장 {}줄(주입 {}) → 이전 결정 지문 {}개 · 같은 결정 재출현은 fingerprint_recurrence",
            c.campaign, c.cell, c.model, lines.len(), injected, prior.len()
        ));
        for why in &skipped {
            streams.eprint(&format!("[recipe] ⚠ 셀 트라이얼 원장 {why} — 재계산 불가 줄은 지문에 넣지 않는다(추측 ✗)"));
        }
        search.preload_decisions(prior);
        let rejected = c.rejected_axes().map_err(|why| die(5, &format!("셀 식별 원장의 기각 축을 읽을 수 없다 — {why}")))?;
        for r in &rejected {
            search.preload_rejected(
                r["axis"].as_str().unwrap_or_default(),
                r["direction"].as_str().unwrap_or_default(),
                r["reason"].as_str().unwrap_or_default(),
                r["partial_fingerprint"].as_str().unwrap_or_default(),
            );
        }
        if !rejected.is_empty() {
            streams.eprint(&format!("[recipe] 셀 식별 원장의 기각 축 {}개를 이어받는다(해제 = 사람 승인 재개)", rejected.len()));
        }
        match cell_image.as_deref().and_then(|d| c.frozen_basis(d)) {
            Some(b) => {
                streams.eprint(&format!("[recipe] KV 블록 크기 동결값 이어받음 {} B ({}) — 재실측 클램프도 같은 블록 격자로 판정", b.bytes_per_block, b.provenance));
                basis = Some(b);
            }
            None => streams.eprint(&format!(
                "[recipe] ⓘ (모델 {}, image {}) 의 동결 블록 크기 없음 — 이 run 의 첫 값으로 동결하고 영수증이 캠페인 원장에 남긴다",
                c.model,
                cell_image.as_deref().unwrap_or("미상")
            )),
        }
    }

    let mut trial_number: i64 = 0;
    loop {
        trial_number += 1;
        let mut decision_now: Option<String> = None;
        if let ModelJson::Native(Value::Object(next)) = &candidate {
            let judged = if trial_number > 1 {
                basis.as_ref().map(|b| search.before_next(&es::with_blocks(&knob_map(next), b)))
            } else {
                Some(search.first_decision(&cell_campaign::decision_knobs(&knob_map(next), basis.as_ref())))
            };
            match judged {
                Some(Ok(decision)) => decision_now = Some(decision),
                Some(Err(stop)) => {
                    streams.eprint(&format!("[recipe] ── 정지 {} — {}", stop.reason.as_str(), stop.note));
                    stopped = Some(stop);
                    break;
                }
                None => {}
            }
        }
        // The receipt gate: before any load of a cell-bound trial (the same input already FAILed = stop before the load).
        let mut receipt_key: Option<String> = None;
        if let (Some(c), ModelJson::Native(Value::Object(next))) = (&cell, &candidate) {
            match c.receipt(&knob_map(next), basis.as_ref(), cell_image.as_deref(), run_dir, trial_number, &now_iso()) {
                Ok(key) => {
                    streams.eprint(&format!("[recipe] 입력 영수증 trial {trial_number} → {key}"));
                    receipt_key = Some(key);
                }
                Err(why) => {
                    return Err(die(1, &format!("입력 영수증 거절(셀 {} · trial {trial_number}) — 로드 전에 멈춘다: {why}", c.cell)).into());
                }
            }
        }
        let fields = candidate.value().object().expect("candidate lockset");
        streams.eprint(
            &Message::new()
                .lit(&format!(
                    "[recipe] trial {} — candidate id=",
                    trial_number
                ))
                .field(fields.field("id"))
                .lit(" max_len=")
                .field(fields.field("max_model_len"))
                .lit(" batch=")
                .field(fields.field("batch"))
                .lit(" kv_bytes=")
                .field(fields.field("kv_cache_memory_bytes"))
                .done(),
        );

        if !a.dry_run && a.mock_profile.is_none() && engine.is_none() {
            // The gate's floor is the node manifest's watchdog threshold (single owner · no default, plan_26120817 D12).
            let (floor_mib, floor_source) =
                role_contract::host_safety_floor::read_mem_floor_mib(&man).map_err(|why| {
                    die(5, &format!("로드-전 RAM 게이트의 하한을 정할 수 없다: {why} ({})", mpath.display()))
                })?;
            streams.eprint(&format!(
                "[recipe] 로드-전 RAM 게이트 하한 floor={floor_mib}MiB (출처 manifest host_safety.mem_floor_mib · {floor_source})"
            ));
            let gate = {
                let mut host = GateHost {
                    system: System::new(),
                    streams,
                };
                raise(memory::gate_integers(
                    &mut host,
                    parsed.native_weight_bytes.as_ref(),
                    BigInt::from(tp),
                    Some(BigInt::from(floor_mib)),
                    true,
                    &memory::LogChoice::Default,
                ))?
            };
            if !gate.ok {
                let available = memory::show_mib(&gate.avail_after_mib);
                let required = memory::show_mib(&gate.required_mib);
                let note = format!("MemAvailable={available}MiB < required={required}MiB (ckpt÷tp={tp}+floor) @trial {trial_number} — 잔존 컨테이너/페이지캐시 정리 후 재시도");
                let fields = [
                    ("run_id", crate::operation_record::string(&run_id)),
                    ("converged", Record::Bool(false)),
                    ("failure_class", string("preload_ram_gate_refused")),
                    ("note", string(&note)),
                    ("trial_count", Record::from(Value::from(history.len()))),
                    ("candidate", candidate.into_record()),
                ];
                sl(log.write_ram_gate_summary(fields, gate, &history))?;
                let summary_path = run_dir.join("run_summary.json");
                return Err(die_py(7, Message::new().lit(&format!("로드-전 RAM 게이트 거부(trial {trial_number}): MemAvailable={available}MiB < required={required}MiB (ckpt÷tp+floor) — 잔존 컨테이너/페이지캐시 정리 후 재시도. 헌법 호스트 안전체계 따름정리 · plan_26071019 §2.6 · run_summary=")).path(&summary_path).done()).into());
            }
        }

        let mut trial = match (engine.as_mut(), &candidate) {
            (Some(fake), ModelJson::Native(Value::Object(cand))) => {
                ModelJson::Native(Value::Object(fake.run_trial(cand, trial_number)))
            }
            (Some(_), _) => unreachable!("the test engine uses native locksets"),
            (None, _) => run_trial(&candidate, run_dir, trial_number, &opts)?,
        };
        let trial_fields = trial.value().object().expect("trial record");
        let prov = trial_fields.field("provenance");
        if !prov.text().is_some_and(|text| {
            ["measured", "mock", "dry-run"]
                .iter()
                .any(|p| text.as_str().eq(&Some(p)))
        }) {
            return Err(die_py(7, Message::new().lit(&format!("trial provenance 미표기/미지값({})", prov.to_record().repr())).lit(" — run_trial 계약 위반. 출처 미상 결과는 판정에 쓰지 않는다(plan_26081314 D1).").done()).into());
        }
        let clamped = !fields.field("kv_cache_memory_bytes").is_null();
        let fallback_gmu = || fields.field("gpu_memory_utilization").float().ok();
        let fallback = trial_fields.field("effective_gmu").float().ok();
        enrich_trial_profile(
            &mut trial,
            device_total,
            fallback.or_else(fallback_gmu),
            clamped,
        );
        let trial_fields = trial.value().object().expect("trial record");
        let log_text = crate::model_files::model_path(trial_fields.field("log_path"), false)
            .ok()
            .and_then(|path| read_bytes(&path).ok())
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
            .unwrap_or_default();
        sl(log.write_trial(crate::simlog::TrialLog {
            number: trial_number,
            engine_log: &log_text,
            profile: trial_fields.field("vllm_profile"),
            candidate: candidate.value(),
            smoke: trial_fields.field("functional"),
        }))?;

        let ModelJson::Native(Value::Object(cand)) = &mut candidate else {
            unreachable!("the lockset YAML writer rejected the remaining exact values");
        };
        let profile = trial_fields.field("vllm_profile").object();
        let profile_field = |key| profile.map_or(ModelValue::NULL, |fields| fields.field(key));
        let max_concurrency = profile_field("max_concurrency");
        engine_obs.push(object([
            ("trial_number", integer(trial_number)),
            ("clamped", Record::Bool(clamped)),
            ("batch", Record::from(native_field(cand, "batch").clone())),
            ("max_concurrency", max_concurrency.to_record()),
            (
                "conservative_floor",
                lockset_integer(max_concurrency).map_or(Record::Null, integer),
            ),
            (
                "kv_cache_tokens",
                profile_field("kv_cache_tokens").to_record(),
            ),
        ]));
        let mut profile = profile_of(profile);
        if let Some(from) = sm::carry_measured(&mut profile, &mut measured_basis, trial_number) {
            let (w, o) = (profile.weights_gib.unwrap_or(0.0), profile.non_kv_overhead_gib.unwrap_or(0.0));
            streams.eprint(&format!(
                "[recipe] trial {trial_number} 은 weights/overhead 실측이 없다(클램프 트라이얼은 0.35.0 이 프로파일을 건너뛴다) → trial {from} 실측(weights {w:.2} · overhead {o:.2} GiB) 승계 · 출처 measured(trial{from:02})"
            ));
        }

        if let Some(block) = crate::vllm_log::attention_block_size(&log_text) {
            block_tokens = Some(block);
        }
        if basis.is_none() {
            basis = profile
                .kv_cache_gib
                .zip(profile.kv_cache_tokens)
                .and_then(|(g, t)| es::BlockBasis::measured(g, t, block_tokens, trial_number))
                .or_else(|| {
                    required_kv_bytes_for_model(&parsed, 1, kv_dtype_bytes)
                        .ok()
                        .and_then(|b| i64::try_from(b).ok())
                        .and_then(|b| es::BlockBasis::formula(b, block_tokens))
                });
            match &basis {
                Some(b) => streams.eprint(&format!("[recipe] KV 블록 크기 동결 {} B ({}) — 지문의 kv_blocks = ⌊클램프 ÷ 이 값⌋", b.bytes_per_block, b.provenance)),
                None => {
                    stopped = Some(stop_with(StopReason::HarnessDeficit, "KV 블록 크기를 실측·산식 어느 쪽으로도 정하지 못했다 — 지문을 만들 수 없다", json!({"trial": trial_number})));
                    break;
                }
            }
        }

        let typical_arg = if batch_decided {
            Value::from(kv_fit_length(&plan, cand))
        } else {
            Value::Null
        };
        let mut verdict = raise(classifier::classify_model_decision(
            &trial,
            budget,
            gate_margin,
            &typical_arg,
        ))?;
        // serving-closeout ① before an unknown stops: the whole trial log, not the excerpt (plan_26120919 lane A).
        let mut recovery: Option<es::Recovery> = None;
        if verdict.class == FailureClass::Unknown {
            if let Some(r) = es::recover_unknown(&log_text) {
                let (class, adjust) = if r.proposed_class == "mamba_rejection" {
                    (FailureClass::MambaRejection, Adjustment::Batch)
                } else {
                    (FailureClass::VramOom, Adjustment::KvCacheMemoryBytes)
                };
                verdict.note = format!(
                    "{} · 참조 복구 {}: {} → proposed_class={} (조정 축 {})",
                    verdict.note, r.step, r.evidence, r.proposed_class, r.axis
                );
                verdict.class = class;
                verdict.adjustment = Some(adjust);
                recovery = Some(r);
            }
        }
        let basis_now = basis.clone().expect("frozen above");
        let ran = es::with_blocks(&knob_map(cand), &basis_now);
        let rejected_before = search.rejected.len();
        let kill_recurred = search.after_trial(es::TrialMark {
            trial: trial_number,
            knobs: ran.clone(),
            class: verdict.class.as_str().to_string(),
            host_kill: es::host_kill_kind(verdict.host_kill),
        });
        let kv_bound = last_max_safe.map_or_else(
            || declared_bound.clone(),
            |bytes| es::KvBound {
                bytes,
                source: "max_safe(measured)".to_string(),
            },
        );
        let entry = json!({
            "trial": trial_number,
            "fingerprint": search.fingerprints.last().map_or(Value::Null, |f| f["fingerprint"].clone()),
            "failure_class": verdict.class.as_str(),
            "host_kill": es::host_kill_kind(verdict.host_kill),
            "knobs": ran,
            "remaining_bound_proof": es::remaining_bound_proof(&ran, &kv_bound, &basis_now),
            "rejected_axes": search.rejected_report(),
            "unknown_recovery": recovery.as_ref().map(es::Recovery::report),
            "stop_reason": kill_recurred.as_ref().map(|s| s.reason.as_str()),
            "trial_provenance": trial.value().object().expect("trial record").field("provenance").to_record().repr(),
        });
        if let Err(why) = ledger_append(run_dir, &entry) {
            streams.eprint(&format!("[recipe] ⚠ 트라이얼 원장 기록 실패 — {why}"));
        }
        if let Some(c) = &cell {
            let utc = now_iso();
            let mut line = entry.clone();
            line["run_id"] = json!(run_id);
            line["decision_fingerprint"] = json!(decision_now);
            line["receipt_key"] = json!(receipt_key);
            line["block_basis"] = basis_now.report();
            line["image_digest"] = json!(cell_image);
            line["provenance"] = json!("measured");
            line["utc"] = json!(utc);
            if let Err(why) = c.append_ledger(&line) {
                streams.eprint(&format!("[recipe] ⚠ 셀 트라이얼 원장 기록 실패 — {why} (다음 run 의 재출현 판정이 이 trial 을 못 본다)"));
            }
            if let Some(key) = &receipt_key {
                let source = format!("vllm-recipe-explorer simulate {}/trial{trial_number:02}_vllm.log", run_dir.strip_prefix(root).unwrap_or(run_dir).display());
                let (ok, said) = c.result(key, verdict.class.as_str(), &source, &utc);
                streams.eprint(&format!("[recipe] {} 셀 결과 기록({}) · {said}", if ok { "" } else { "⚠" }, verdict.class.as_str()));
            }
            for r in search.rejected[rejected_before..].to_vec() {
                let (ok, said) = c.reject_axis(&r, &utc);
                streams.eprint(&format!("[recipe] {} 셀 식별 원장 rejected_axes += {}/{} · {said}", if ok { "" } else { "⚠" }, r.axis, r.direction));
            }
        }
        if let Some(stop) = kill_recurred {
            streams.eprint(&format!("[recipe] ── 정지 {} — {}", stop.reason.as_str(), stop.note));
            final_class = Some(verdict);
            final_trial = Some(trial);
            stopped = Some(stop);
            break;
        }
        final_trial = Some(trial);
        let verdict = final_class.insert(verdict);
        let class = verdict.class;
        let fclass = class.as_str();
        let adjust = verdict.adjustment;
        streams.eprint(
            &Message::new()
                .lit(&format!("[recipe] classify → {} (adjust=", fclass))
                .lit(adjust.map_or("None", Adjustment::as_str))
                .lit(") :: ")
                .text(&verdict.note)
                .done(),
        );

        // plan_26111708 B L3: the engine's refusal `max_num_seqs (N) exceeds available Mamba cache blocks (M)` is a measured
        // batch limit (config/compilation.py:1503-1524), not an unknown failure: a derived batch is capped at M and re-verified;
        // a hand-lever batch is not overwritten (HITL with the measured M).
        if class != FailureClass::Passed {
            if let Some((seqs, blocks)) = crate::vllm_log::mamba_block_limit(&log_text) {
                let mut rec = Map::new();
                rec.insert("trial_number".into(), Value::from(trial_number));
                rec.insert("failure_class".into(), Value::from(fclass));
                rec.insert("adjust_target".into(), Value::from("batch"));
                rec.insert("note".into(), Value::from(format!("엔진 거부: max_num_seqs ({}) > Mamba 캐시 블록 ({}) — 디코드 시퀀스마다 Mamba 블록 1개(vLLM config/compilation.py:1503-1524) · batch 상한 실측(trial{:02} 로그).", seqs, blocks, trial_number)));
                let mut before = Map::new();
                before.insert("batch".into(), native_field(cand, "batch").clone());
                rec.insert("before".into(), Value::Object(before));
                if blocks < 1 || !plan.derive {
                    let why = if blocks < 1 {
                        "Mamba 캐시 블록 0 — 요청 1건도 받을 수 없다(HITL · KV 클램프·예산 재검토)."
                            .to_string()
                    } else {
                        format!("손레버 batch={} > 엔진 실측 Mamba 캐시 블록 {} — 손레버는 덮어쓰지 않는다: lockset batch 를 {} 이하로 고쳐 다시 돈다(HITL · plan_26111708 B L3).", json_display(native_field(cand, "batch")), blocks, blocks)
                    };
                    let class = if blocks < 1 {
                        infeasible = Some(json!({
                            "inequality": "Mamba 캐시 블록(엔진 실측) < 요청 1건이 쓰는 블록 1",
                            "mamba_cache_blocks": blocks, "needed_blocks": 1, "holds": true,
                            "provenance": format!("measured:trial{trial_number:02} 엔진 로그"),
                        }));
                        FailureClass::VramInfeasible
                    } else {
                        stopped = Some(stop_with(
                            StopReason::AxesExhausted,
                            &why,
                            json!({"axis": "max_num_seqs", "direction": "down", "hand_lever": true, "mamba_cache_blocks": blocks}),
                        ));
                        class
                    };
                    rec.insert("after_note".into(), Value::from(why.as_str()));
                    final_class = Some(failure(class, Some(Adjustment::Batch), &why));
                    append_record(rec, &mut history)?;
                    break;
                }
                let limit = mamba_cap.map_or(blocks, |c| c.min(blocks));
                mamba_cap = Some(limit);
                let new_batch =
                    trial_integer(native_field(cand, "batch")).map_or(limit, |b| b.min(limit));
                cand.insert("batch".into(), Value::from(new_batch));
                let mut after = Map::new();
                after.insert("batch".into(), Value::from(new_batch));
                rec.insert("after".into(), Value::Object(after));
                rec.insert("after_note".into(), Value::from(format!("batch → {} (Mamba 캐시 블록 상한 {} · 엔진 실측 · batch_source=kv-fit-measured) 재검증 트라이얼.", new_batch, limit)));
                if let Some(der) = derivation.as_mut() {
                    der.insert("batch".into(), Value::from(new_batch));
                    der.insert("batch_source".into(), Value::from("kv-fit-measured"));
                    der.insert("mamba_cache_cap".into(), Value::from(limit));
                }
                append_record(rec, &mut history)?;
                continue;
            }
        }

        if class == FailureClass::Passed {
            let clamp_arg = if clamp_provisional {
                None
            } else {
                trial_integer(native_field(cand, "kv_cache_memory_bytes"))
            };
            let (fit_tokens, fit_src) =
                sm::kv_fit_tokens(&profile, budget, deploy_gmu, tp_divisor, clamp_arg);
            let batch_before = native_field(cand, "batch").clone();
            if !batch_decided {
                let d = sm::derive_batch(
                    &mplan,
                    trial_integer(native_field(cand, "max_model_len")),
                    fit_tokens,
                    &fit_src,
                );
                derivation = Some(derivation_record(&plan, &d));
                batch_decided = true;
                cand.insert("batch".into(), serde_json::json!(d.batch));
                streams.eprint(
                    &Message::new()
                        .lit("[recipe] max-num-seqs 산출 → batch=")
                        .field(ModelValue::Native(native_field(cand, "batch")))
                        .lit(&format!(
                            " ({}) :: {}",
                            d.batch_source.unwrap_or("None"),
                            d.reason
                        ))
                        .done(),
                );
                // plan_26111708 B L3: a measured Mamba cache block limit caps the derived batch (and gives a batch where the
                // formula gives none — a hybrid serve without `max-num-seqs` is refused at the engine default).
                if let Some(limit) = mamba_cap {
                    if d.batch.is_none_or(|b| b > limit) {
                        cand.insert("batch".into(), Value::from(limit));
                        if let Some(der) = derivation.as_mut() {
                            der.insert("batch".into(), Value::from(limit));
                            der.insert("batch_source".into(), Value::from("kv-fit-measured"));
                            der.insert("mamba_cache_cap".into(), Value::from(limit));
                            der.insert("reason".into(), Value::from(format!("{} · 엔진 실측 Mamba 캐시 블록 상한 {} 으로 batch={} (max-num-seqs ≤ Mamba 블록 · config/compilation.py:1503-1524)", d.reason, limit, limit)));
                        }
                        streams.eprint(&format!("[recipe] max-num-seqs → batch={} (엔진 실측 Mamba 캐시 블록 상한 · plan_26111708 B L3)", limit));
                    }
                }
                if clamp_provisional && native_field(cand, "batch").is_null() {
                    converged = true;
                    break;
                }
                if clamp_provisional {
                    let clamp_before = native_field(cand, "kv_cache_memory_bytes").clone();
                    let res = keep_measured_floor(
                        clamp_of(&profile, cand, block_tokens),
                        measured_floor,
                        &mut last_max_safe,
                    );
                    let mut rec = Map::new();
                    rec.insert("trial_number".into(), Value::from(trial_number));
                    rec.insert("failure_class".into(), Value::from("measure"));
                    rec.insert("adjust_target".into(), Value::from("kv_cache_memory_bytes"));
                    rec.insert("note".into(), Value::from("잠정 클램프(batch 산출 전 vram_oom 재산정분) 트라이얼 통과 → max-num-seqs 산출 → 산출 batch 로 클램프 재산정 후 재검증 트라이얼."));
                    let mut before = Map::new();
                    before.insert("kv_cache_memory_bytes".into(), clamp_before.clone());
                    before.insert("batch".into(), batch_before.clone());
                    rec.insert("before".into(), Value::Object(before));
                    if res.fail.is_some() || res.kv.is_none() {
                        let fc = match &res.fail {
                            Some((_, note)) => {
                                infeasible = proof_of(&res, &profile, trial_number);
                                failure(FailureClass::VramInfeasible, None, note)
                            }
                            None => {
                                let note = "잠정 클램프 트라이얼 통과했으나 weights/overhead 실측 부재 → 클램프 재산정 불가(HITL).";
                                stopped = Some(stop_with(StopReason::HarnessDeficit, note, json!({"trial": trial_number, "missing": ["weights_gib", "non_kv_overhead_gib"]})));
                                failure(FailureClass::Unknown, None, note)
                            }
                        };
                        rec.insert("after_note".into(), Value::String(fc.note.to_owned()));
                        final_class = Some(fc);
                        append_record(rec, &mut history)?;
                        break;
                    }
                    clamp_provisional = false;
                    kv_origin = Some("trial-loop");
                    let kv = res.kv.unwrap();
                    if Some(kv) == trial_integer(&clamp_before)
                        && native_field(cand, "batch") == &batch_before
                    {
                        converged = true;
                        break;
                    }
                    cand.insert("kv_cache_memory_bytes".into(), Value::from(kv));
                    let mut after = Map::new();
                    after.insert("kv_cache_memory_bytes".into(), Value::from(kv));
                    after.insert("batch".into(), native_field(cand, "batch").clone());
                    rec.insert("after".into(), Value::Object(after));
                    rec.insert("after_note".into(), Value::from(res.note.as_str()));
                    append_record(rec, &mut history)?;
                    continue;
                }
                if !native_field(cand, "kv_cache_memory_bytes").is_null() {
                    if native_field(cand, "batch") != &batch_before {
                        let mut rec = Map::new();
                        rec.insert("trial_number".into(), Value::from(trial_number));
                        rec.insert("failure_class".into(), Value::from("measure"));
                        rec.insert("adjust_target".into(), Value::from("batch"));
                        rec.insert(
                            "note".into(),
                            Value::from(
                                "통과 트라이얼에서 max-num-seqs 산출 → batch 고정 재검증 트라이얼.",
                            ),
                        );
                        let mut b = Map::new();
                        b.insert("batch".into(), batch_before.clone());
                        rec.insert("before".into(), Value::Object(b));
                        let mut af = Map::new();
                        af.insert("batch".into(), native_field(cand, "batch").clone());
                        rec.insert("after".into(), Value::Object(af));
                        rec.insert("after_note".into(), Value::from(d.reason.as_str()));
                        append_record(rec, &mut history)?;
                        continue;
                    }
                    converged = true;
                    break;
                }
            } else if derivation.is_none() && !plan.derive {
                let d = sm::derive_batch(
                    &mplan,
                    trial_integer(native_field(cand, "max_model_len")),
                    fit_tokens,
                    &fit_src,
                );
                let mut dd = derivation_record(&plan, &d);
                let hand_batch = native_field(cand, "batch");
                dd.insert("derived_batch_would_be".into(), Value::from(d.batch));
                dd.insert(
                    "derived_batch_source_would_be".into(),
                    Value::from(d.batch_source),
                );
                dd.insert("batch".into(), hand_batch.clone());
                dd.insert("batch_source".into(), Value::from("hand-lever"));
                dd.insert("applied".into(), Value::Bool(false));
                dd.insert(
                    "reason".into(),
                    Value::from(format!(
                        "손레버 batch={} 유지(측정 산물 아님) · 산식 대조: {}",
                        json_display(hand_batch),
                        d.reason
                    )),
                );
                derivation = Some(dd);
            }
            // plan_26111708 B L3: without a declared requirement the batch is only the measured Mamba admission cap (not a
            // concurrency claim) — the KV-fit re-check does not lower it. Without a cap such a batch is None (unchanged).
            if let Some(kvf) = verdict
                .lowered_batch()
                .filter(|_| plan.derive && plan.requirement.is_some())
            {
                let new_batch = mamba_cap.map_or(kvf.max(1), |limit| kvf.max(1).min(limit));
                let mut rec = Map::new();
                rec.insert("trial_number".into(), Value::from(trial_number));
                rec.insert("failure_class".into(), Value::from(fclass));
                rec.insert("adjust_target".into(), Value::from("batch"));
                rec.insert("note".into(), Value::String(verdict.note.to_owned()));
                let mut b = Map::new();
                b.insert("batch".into(), batch_before.clone());
                rec.insert("before".into(), Value::Object(b));
                let mut af = Map::new();
                af.insert("batch".into(), Value::from(new_batch));
                rec.insert("after".into(), Value::Object(af));
                rec.insert(
                    "after_note".into(),
                    Value::from(format!(
                        "KV-fit 재검증 → batch {}→{} 하향 후 재검증 트라이얼.",
                        json_display(&batch_before),
                        new_batch
                    )),
                );
                cand.insert("batch".into(), Value::from(new_batch));
                let der = derivation.get_or_insert_with(Map::new);
                der.entry("phase2_adjustments").or_insert(Value::Null);
                phase2_adjustments.push(object([
                    ("trial_number", integer(trial_number)),
                    ("batch_before", Record::from(batch_before.clone())),
                    ("batch_after", integer(new_batch)),
                    (
                        "kv_fit_check",
                        verdict
                            .kv_fit_check
                            .as_ref()
                            .map_or(Record::Null, |check| check.report()),
                    ),
                ]));
                der.insert("batch".into(), Value::from(new_batch));
                der.insert("batch_source".into(), Value::from("kv-fit-measured"));
                der.insert("kv_fit".into(), Value::from(kvf));
                der.insert("verified".into(), Value::Null);
                let prev_reason = json_display(native_field(der, "reason"));
                der.insert("reason".into(), Value::from(format!(
                    "클램프 트라이얼 {} 의 엔진 보고 KV 토큰으로 KV-fit {} 재측정 → batch {} 에서 낮춤(위상 1: {})",
                    trial_number, kvf, json_display(&batch_before), prev_reason,
                )));
                append_record(rec, &mut history)?;
                continue;
            }
            if native_field(cand, "kv_cache_memory_bytes").is_null() {
                let res = keep_measured_floor(
                    clamp_of(&profile, cand, block_tokens),
                    measured_floor,
                    &mut last_max_safe,
                );
                let mut rec = Map::new();
                rec.insert("trial_number".into(), Value::from(trial_number));
                rec.insert("failure_class".into(), Value::from("measure"));
                rec.insert("adjust_target".into(), Value::from("kv_cache_memory_bytes"));
                rec.insert("note".into(), Value::from("측정 트라이얼 통과 → (max-num-seqs 산출) → 절대 KV 클램프 산정 후 검증 트라이얼."));
                let mut b = Map::new();
                b.insert("kv_cache_memory_bytes".into(), Value::Null);
                b.insert("batch".into(), batch_before);
                rec.insert("before".into(), Value::Object(b));
                if let Some((_, n)) = &res.fail {
                    rec.insert("after_note".into(), Value::from(n.as_str()));
                    infeasible = proof_of(&res, &profile, trial_number);
                    final_class = Some(failure(FailureClass::VramInfeasible, None, n));
                    append_record(rec, &mut history)?;
                    break;
                }
                let Some(kv) = res.kv else {
                    let note = "측정 트라이얼 통과했으나 weights/overhead 실측 부재 → 클램프 산정 불가(HITL).";
                    rec.insert("after_note".into(), Value::from(note));
                    stopped = Some(stop_with(StopReason::HarnessDeficit, note, json!({"trial": trial_number, "missing": ["weights_gib", "non_kv_overhead_gib"]})));
                    final_class = Some(failure(FailureClass::Unknown, None, note));
                    append_record(rec, &mut history)?;
                    break;
                };
                cand.insert("kv_cache_memory_bytes".into(), Value::from(kv));
                kv_origin = Some("trial-loop");
                let mut af = Map::new();
                af.insert("kv_cache_memory_bytes".into(), Value::from(kv));
                af.insert("batch".into(), native_field(cand, "batch").clone());
                rec.insert("after".into(), Value::Object(af));
                rec.insert("after_note".into(), Value::from(res.note.as_str()));
                append_record(rec, &mut history)?;
                continue;
            }
            converged = true;
            break;
        }

        if class == FailureClass::VramInfeasible {
            infeasible = es::resident_proof(
                profile.weights_gib,
                profile.non_kv_overhead_gib,
                budget,
                gate_margin,
                &format!("measured:trial{trial_number:02} vllm_profile"),
            );
            break;
        }
        if class == FailureClass::Unknown {
            // serving-closeout ① found no class with an adjustable axis (above): the agent's ②–⑤ come before a resume.
            let note = format!("{} — 참조 복구 ① 미해소 · 남은 단계: {}", verdict.note, es::RECOVERY_REMAINING);
            stopped = Some(stop_with(StopReason::UnknownUnresolved, &note, json!({"trial": trial_number, "recovery_step_done": "① trial log"})));
            break;
        }

        let mut rec = Map::new();
        rec.insert("trial_number".into(), Value::from(trial_number));
        rec.insert("failure_class".into(), Value::from(fclass));
        rec.insert(
            "adjust_target".into(),
            Value::from(adjust.map(Adjustment::as_str)),
        );
        rec.insert("note".into(), Value::String(verdict.note.to_owned()));
        let mut before = Map::new();
        for k in [
            "kv_cache_memory_bytes",
            "attention_backend",
            "tool_call_parser",
            "reasoning_parser",
        ] {
            before.insert(k.into(), native_field(cand, k).clone());
        }
        rec.insert("before".into(), Value::Object(before));

        match adjust {
            Some(Adjustment::KvCacheMemoryBytes) => {
                // plan_26111708 B L2: when the engine refused the clamp for one max-length request it printed what that request
                // needs — the clamp is raised by that measured shortfall (never shrunk: shrinking can only fail again).
                let current = trial_integer(native_field(cand, "kv_cache_memory_bytes"));
                let res = match (current, crate::vllm_log::one_request_shortfall(&log_text)) {
                    (Some(cur), Some(sf)) => {
                        rec.insert("note".into(), Value::from(format!("엔진 거부: max_model_len({}) 1건에 KV {} GiB 필요 > 가용 {} GiB(클램프 − 널 블록 · vLLM v1/core/kv_cache_utils.py:1003-1040) → 클램프를 엔진 실측 부족분만큼 올린다(축소 ✗).", sf.max_model_len, sf.needed_gib, sf.available_gib)));
                        let raised = sm::raise_to_one_request(
                            cur,
                            sf.needed_gib,
                            sf.available_gib,
                            last_max_safe,
                            sf.estimated_max_model_len,
                        );
                        if let Some(kv) = raised.kv {
                            measured_floor = Some(measured_floor.map_or(kv, |f| f.max(kv)));
                        }
                        raised
                    }
                    _ => keep_measured_floor(
                        clamp_of(&profile, cand, block_tokens),
                        measured_floor,
                        &mut last_max_safe,
                    ),
                };
                if let Some((_, n)) = &res.fail {
                    rec.insert("after_note".into(), Value::from(n.as_str()));
                    infeasible = proof_of(&res, &profile, trial_number);
                    final_class = Some(failure(FailureClass::VramInfeasible, None, n));
                    append_record(rec, &mut history)?;
                    break;
                }
                let new_kv: i64;
                match res.kv {
                    None => {
                        let cur = native_field(cand, "kv_cache_memory_bytes");
                        if cur.is_null() {
                            let note =
                                "OOM 인데 vllm_profile 실측 부재 + 기존 KV 미설정 → Model-C(HITL).";
                            stopped = Some(stop_with(StopReason::UnknownUnresolved, note, json!({"trial": trial_number, "missing": ["vllm_profile"], "kv_cache_memory_bytes": null})));
                            rec.insert("after_note".into(), Value::from(note));
                            final_class = Some(failure(FailureClass::Unknown, None, note));
                            append_record(rec, &mut history)?;
                            break;
                        }
                        new_kv = trial_integer(cur).unwrap_or(0).div_euclid(2);
                        rec.insert(
                            "after_note".into(),
                            Value::from("실측 부재 → 직전 KV 절반 축소(보수적)."),
                        );
                    }
                    Some(kv) => {
                        new_kv = kv;
                        rec.insert("after_note".into(), Value::from(res.note.as_str()));
                    }
                }
                cand.insert("kv_cache_memory_bytes".into(), Value::from(new_kv));
                kv_origin = Some("trial-loop");
                clamp_provisional = !batch_decided;
                let mut af = Map::new();
                af.insert("kv_cache_memory_bytes".into(), Value::from(new_kv));
                rec.insert("after".into(), Value::Object(af));
                if clamp_provisional {
                    let prev = json_display(native_field(&rec, "after_note"));
                    rec.insert("after_note".into(), Value::from(format!("{} (잠정 클램프 — batch 산출 전이다. 통과 트라이얼에서 산출 batch 로 재산정한다)", prev)));
                }
            }
            Some(
                target @ (Adjustment::AttentionBackend
                | Adjustment::ToolCallParser
                | Adjustment::ReasoningParser),
            ) => {
                let t = target.as_str();
                let Some(nxt) = next_soft_value(cand, t).cloned() else {
                    let note = format!("{} 폴백 후보 소진 → Model-C(HITL).", t);
                    stopped = Some(stop_with(StopReason::AxesExhausted, &note, json!({"axis": t, "direction": "down", "fallback_list": "exhausted", "trial": trial_number})));
                    rec.insert("after_note".into(), Value::from(note.as_str()));
                    final_class = Some(failure(FailureClass::Functional, Some(target), &note));
                    append_record(rec, &mut history)?;
                    break;
                };
                let mut af = Map::new();
                af.insert(t.into(), nxt.clone());
                let after_note = format!("{} → '{}' 폴백 후보로 교체.", t, json_display(&nxt));
                cand.insert(t.into(), nxt);
                rec.insert("after".into(), Value::Object(af));
                rec.insert("after_note".into(), Value::from(after_note));
            }
            _ => {
                stopped = Some(stop_with(StopReason::UnknownUnresolved, "조정 대상 미정 → Model-C(HITL).", json!({"trial": trial_number, "failure_class": fclass})));
                final_class = Some(failure(class, None, "조정 대상 미정 → Model-C(HITL)."));
                append_record(rec, &mut history)?;
                break;
            }
        }
        append_record(rec, &mut history)?;
    }

    let derivation = if let Some(mut der) = derivation {
        der.insert("engine_max_concurrency".into(), Value::Null);
        let check = final_class
            .as_ref()
            .and_then(|verdict| verdict.kv_fit_check.as_ref());
        der.insert("verification".into(), Value::Null);
        if plan.derive && plan.requirement.is_some() && !native_field(&der, "batch").is_null() {
            let verified = check.is_some_and(|check| check.checked && !check.exceeds);
            der.insert("verified".into(), Value::Bool(verified));
            if !verified {
                let reason = check
                    .map(|check| &check.reason)
                    .filter(|reason| !reason.is_empty());
                let gap = reason.cloned().unwrap_or_else(|| {
                    "클램프 트라이얼 재검증 기록이 없다(수렴 전 종료 또는 위상 2 미도달)".into()
                });
                der.insert("verified_gap".into(), Value::String(gap));
            }
        }
        if !plan.anomalies.is_empty() {
            der.insert("input_source_anomalies".into(), Value::from(plan.anomalies));
        }
        let Record::Object(mut report) = Record::from(Value::Object(der)) else {
            unreachable!()
        };
        if report.field("phase2_adjustments").is_some() {
            report.set("phase2_adjustments", Record::Array(phase2_adjustments));
        }
        report.set("engine_max_concurrency", object([
            ("note", string("엔진 보고 max_concurrency 는 max_model_len 최악 길이 기준이다 — 보수 하한으로 기재(산식 입력 ✗)")),
            ("trials", Record::Array(engine_obs)),
        ]));
        report.set(
            "verification",
            check.map_or(Record::Null, |check| check.report()),
        );
        if let Some(prior_batch) = plan.prior_batch {
            if report.field("prior_batch").is_some() {
                report.set("prior_batch", prior_batch);
            }
        }
        if let Some(prior_kv) = plan.prior_kv {
            report.set("prior_kv", prior_kv);
        }
        report.set("out_of_scope", string("무릎(동시성 대비 처리량 포화)·열벽은 explorer 가 재지 않는다 — adversarial-benchmark 스윕·노드 블랙박스가 재서 escalation_candidates / hint input 으로 넘긴다(트리플렛 직접 쓰기 ✗). max-num-batched-tokens 모델링 범위 밖."));
        Some(report)
    } else {
        None
    };

    let ModelJson::Native(Value::Object(cand)) = candidate else {
        unreachable!("a completed trial has a native lockset");
    };
    let ctx = Ctx {
        raw: raw_lockset,
        derivation,
        kv_origin,
        declared_axes_check,
        out: lockset_out,
        hand: !plan.derive,
    };
    let trial = final_trial
        .as_ref()
        .and_then(|trial| trial.value().object());
    // A converged candidate that lite ② already refused on this cell is the same failure fingerprint (plan_26120919 lane A).
    if converged {
        if let Some(b) = &basis {
            let mine = es::lockset_knobs(&cand);
            if let Some(i) = lite_failed.iter().position(|failed| es::same_served_input(&mine, failed, b)) {
                converged = false;
                stopped = Some(stop_with(
                    StopReason::FingerprintRecurrence,
                    "수렴 후보가 이 셀에서 lite ② 실사용 불가(server_failed)로 이미 실패한 입력과 같다 — 같은 실패 지문이므로 수렴으로 각인하지 않는다",
                    json!({"lite_server_failed_event": i, "source": lite_src, "knobs": mine, "block_basis": b.report()}),
                ));
            }
        }
    }
    if converged {
        converged_path(
            streams,
            a,
            &cfg,
            ServingModel::Parsed {
                container_path: &container_path,
                id: &parsed.model_id,
            },
            &parsed.model_id,
            &cand,
            trial.expect("convergence requires a trial"),
            tp,
            &roles,
            &log,
            &run_id,
            &history,
            &ctx,
            &vocab,
            root,
            skill_root,
            engine,
        )?;
        return Ok(0);
    }
    // Every stop is an evidenced, resumable checkpoint. A branch that broke without naming its stop is named here from its
    // class: a vram_infeasible only with its arithmetic, otherwise the harness owes the proof.
    let stop = stopped.unwrap_or_else(|| {
        let class = final_class.as_ref().map_or(FailureClass::Unknown, |v| v.class);
        let note = final_class.as_ref().map_or(String::new(), |v| v.note.clone());
        match (class, infeasible.take()) {
            (FailureClass::VramInfeasible, Some(proof)) => es::Stopped { reason: StopReason::VramInfeasible, note, evidence: json!({"proof": proof}) },
            (FailureClass::VramInfeasible, None) => es::Stopped {
                reason: StopReason::HarnessDeficit,
                note: format!("vram_infeasible 판정에 산식 증명이 없다(측정 수치 부재) — 증명 없이 불가를 말하지 않는다 · {note}"),
                evidence: json!({"failure_class": "vram_infeasible", "proof": null}),
            },
            _ => es::Stopped { reason: StopReason::UnknownUnresolved, note, evidence: json!({"failure_class": class.as_str()}) },
        }
    });
    let checkpoint = write_checkpoint(streams, root, &a.candidate, log.path(), &run_id, &parsed.model_id, &stop, &search, &cand);
    hitl(
        streams,
        &log,
        &run_id,
        &cand,
        trial,
        final_class.as_ref(),
        &history,
        &stop,
        &search,
        &checkpoint,
        &roles,
        &ctx,
    );
    Ok(3)
}

struct Ctx {
    raw: ModelJson,
    derivation: Option<Members>,
    kv_origin: Option<&'static str>,
    declared_axes_check: Value,
    out: Option<PathBuf>,
    hand: bool,
}

fn build_lockset(
    cand: &Map<String, Value>,
    ctx: &Ctx,
    trial: ModelObject<'_>,
    roles: &Roles,
    vocab: &Vocab,
) -> Step<Members> {
    let Record::Object(mut out) = ctx.raw.clone().into_record() else {
        unreachable!("candidate lockset")
    };
    for k in [
        "batch",
        "kv_cache_memory_bytes",
        "attention_backend",
        "tool_call_parser",
        "reasoning_parser",
    ] {
        out.set(k, Record::from(native_field(cand, k).clone()));
    }
    let derived_source = ctx
        .derivation
        .as_ref()
        .and_then(|d| d.field("batch_source"))
        .and_then(|source| {
            ModelValue::Wire(source)
                .text()
                .and_then(|text| text.as_str().map(str::to_owned))
        });
    let batch_source = if ctx.hand {
        Some("hand-lever")
    } else {
        derived_source.as_deref()
    };
    let kv_source = if native_field(cand, "kv_cache_memory_bytes").is_null() {
        None
    } else if ctx.kv_origin == Some("trial-loop") {
        Some("measured-clamp")
    } else {
        Some("hand")
    };
    out.set(
        "provenance",
        Record::from(vocab.stamp("provenance", Some("explorer-phase2"))?),
    );
    out.set(
        "batch_source",
        Record::from(vocab.stamp("batch_source", batch_source)?),
    );
    out.set(
        "kv_source",
        Record::from(vocab.stamp("kv_source", kv_source)?),
    );
    out.set(
        "gmu_source",
        Record::from(vocab.stamp("gmu_source", Some(roles.gmu_source))?),
    );
    out.set("_explorer_stamp_howto", string("recipe.sh simulate 수렴이 기계 각인한 칸(2026-09-14 · plan_26091407 §4.2·§4.3): provenance·batch·batch_source·kv_cache_memory_bytes·kv_source·gmu_source·trial_provenance·batch_derivation·gmu_roles. *_source 는 값을 낸 규칙이고, 그 규칙의 입력이 실측이었는지는 trial_provenance 가 말한다. kv_source=hand 는 입력 lockset 클램프를 트라이얼이 바꾸지 않고 검증만 했다는 뜻이다."));
    let provenance = trial.field("provenance");
    out.set("trial_provenance", provenance.to_record());
    out.set(
        "measured",
        Record::Bool(
            provenance
                .text()
                .is_some_and(|text| text.as_str().eq(&Some("measured"))),
        ),
    );
    out.set(
        "batch_derivation",
        ctx.derivation.clone().map_or(Record::Null, Record::Object),
    );
    out.set(
        "gmu_roles",
        gmu_roles_record(roles, Some(trial_gmu(trial, cand)))?,
    );
    out.set(
        "declared_axes_check",
        Record::from(ctx.declared_axes_check.clone()),
    );
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
fn converged_path(
    streams: &mut Streams,
    a: &Args,
    cfg: &Value,
    model: ServingModel<'_>,
    model_id: &str,
    cand: &Map<String, Value>,
    trial: ModelObject<'_>,
    tp: i64,
    roles: &Roles,
    log: &RunLog,
    run_id: &str,
    history: &[Value],
    ctx: &Ctx,
    vocab: &Vocab,
    root: &Path,
    skill_root: &Path,
    engine: Option<&mut dyn TrialEngine>,
) -> R<()> {
    let budget = roles.budget_gib;
    let deploy_gmu = roles.deploy_gmu;
    let profile = trial.field("vllm_profile").object();
    let measured = |key| profile.map_or(ModelValue::NULL, |fields| fields.field(key));
    let weights = measured("weights_gib");
    let overhead = measured("non_kv_overhead_gib");
    let clamp = native_field(cand, "kv_cache_memory_bytes");
    let clamped_gib =
        (!clamp.is_null()).then(|| breakdown_float(json_to_float(clamp).unwrap_or(0.0) / GIB));
    let kv_gib = clamped_gib
        .as_ref()
        .map_or(measured("kv_cache_gib"), ModelJson::value);
    let calculated_total = if [weights, overhead, kv_gib]
        .iter()
        .all(|value| !value.is_null())
    {
        let subtotal = add_breakdown(weights, overhead);
        Some(add_breakdown(subtotal.value(), kv_gib))
    } else {
        None
    };
    let total = calculated_total
        .as_ref()
        .map_or(measured("total_pool_gib"), ModelJson::value);

    let (name, port, served) = validate_serving(&cfg["serving"])?;
    // The trial plane mounted these encodings; the env carries the same directory to the compose serve plane.
    let tiktoken_host_path = cfg["tiktoken_host_path"].as_str().filter(|path| !path.is_empty()).map(str::to_owned);
    let port = port.to_string();

    let (trial_gmu, trial_gmu_source) = trial_gmu(trial, cand);
    if let Ok(tg) = trial_gmu.float() {
        if (tg - deploy_gmu).abs() > 1e-9 {
            streams.eprint(&Message::new().lit(&format!("[recipe] ⚠ gmu 분기: trial_gmu {:.3} (", tg)).lit(trial_gmu_source).lit(&format!(") ↔ deploy_gmu {:.3} ({}) — 검증한 값과 배포되는 값이 다르다. 의도한 것이 아니면 lockset 의 gpu_memory_utilization 을 지우거나 target_gpu.target_gmu 를 맞춰라.", deploy_gmu, roles.deploy_gmu_source)).done());
        }
    }
    let final_prov = trial.field("provenance");
    let lockset = build_lockset(cand, ctx, trial, roles, vocab)?;
    let budget_display = breakdown_float(budget);
    let headroom =
        (!total.is_null()).then(|| breakdown_float(budget - total.float().unwrap_or(0.0)));
    let breakdown = [
        weights,
        kv_gib,
        overhead,
        total,
        budget_display.value(),
        headroom.as_ref().map_or(ModelValue::NULL, ModelJson::value),
    ];
    let mut recipe_fields = recipe_set::project_candidate(cand);
    recipe_fields.insert(
        "gpu_memory_utilization".into(),
        raise(json_float(deploy_gmu))?,
    );
    for key in ["batch_source", "gmu_source"] {
        recipe_fields.insert(
            key.into(),
            candidate_value(lockset.field(key).expect("stamped source"))?,
        );
    }
    recipe_fields.insert("target_gpu".into(), cfg["target_gpu"].clone());

    // A campaign cell's converged recipe is the cell's own product: it goes to the cell's own place
    // (`campaigns/<id>/cells/<cell>/{configs,envs}/`), never onto the operational triplet in `output/<topology>/`. The
    // operational triplet is what `single_serve_up.sh`/compose serve; overwriting it is a person's promotion (explicit copy
    // or `--force` outside the cell), not a side effect of a search. Inside the cell a later convergence replaces an earlier
    // one (the run vault in docs/simlog keeps every run), so the overwrite guard does not apply there.
    let cell_dir = campaign_cell_of(root, &a.candidate).and_then(|_| {
        std::fs::canonicalize(&a.candidate).ok().and_then(|p| p.parent().map(Path::to_path_buf))
    });
    let (out_root, force) = match &cell_dir {
        Some(dir) => {
            streams.eprint(&Message::new().lit("[recipe] ⓘ 캠페인 셀 수렴 — 3종 세트를 셀 자리에 쓴다(운영 트리플렛 output/<topology>/ 불변 · 승격은 사람): ").path(dir).done());
            (dir.clone(), true)
        }
        None => (root.join("output").join(topology_of(root)), a.force),
    };
    let multi = manifest_topology(root)? == "multi";
    if multi {
        for note in apply_multi_knobs(&mut recipe_fields, tp)? {
            streams.eprint(&note);
        }
    }
    let recipe = Value::Object(recipe_fields);
    let image = Image::from_field(ModelValue::Native(native_field(cand, "image"))).or_else(|| {
        let image = a.image.as_ref()?;
        image.to_str().and_then(Image::from_text)
    });
    let env = Environment {
        name: &name,
        host_port: &port,
        served_model_name: &served,
        multi,
        image: image.as_ref(),
        vllm_version: None,
        build_dockerfile: None,
        vllm_ref: None,
        tiktoken_host_path: tiktoken_host_path.as_ref(),
    };
    let mut warnings = String::new();
    let outcome = recipe_set::generate_triplet(
        model,
        recipe_set::Recipe {
            knobs: ModelValue::Native(&recipe),
            breakdown: Some(breakdown),
        },
        &env,
        &out_root,
        force,
        &mut warnings,
    );
    streams.stderr.push_str(&warnings);
    let paths = match outcome {
        Ok(p) => p,
        Err(f) if f.kind() == ErrorKind::FileExists => {
            let mut t = f.message().into_owned();
            t.push_str(" (덮어쓰려면 --force)");
            return Err(die_py(1, t).into());
        }
        Err(f) => return Err(raised(f).into()),
    };
    streams.print(&String::from("[recipe] 수렴 — 생성된 3종 세트:"));
    for p in &paths {
        streams.print_path("  - ", p);
    }
    let lockset_fields = ModelObject::Wire(&lockset);
    if let Some(out) = &ctx.out {
        write_lockset(out, &Record::Object(lockset.clone()))?;
        let line = Message::new()
            .lit("[recipe] lockset 각인(provenance=explorer-phase2 · batch_source=")
            .field(lockset_fields.field("batch_source"))
            .lit(" · gmu_source=")
            .field(lockset_fields.field("gmu_source"))
            .lit(" · kv_source=")
            .field(lockset_fields.field("kv_source"))
            .lit(" · trial_provenance=")
            .field(final_prov)
            .lit("): ")
            .done();
        streams.print_path(&line, out);
    } else {
        streams.eprint(&String::from("[recipe] ⓘ --lockset-out 미지정 ∧ --candidate 가 캠페인 셀 lockset 이 아니다 — 각인된 lockset 은 run_summary.json 의 lockset 칸에만 남는다(셀 lockset 에 남기려면 --lockset-out 으로 경로를 넘겨라)."));
    }
    let measured = final_prov
        .text()
        .is_some_and(|text| text.as_str().eq(&Some("measured")));
    let mut sum = Members::new();
    sum.set("run_id", crate::operation_record::string(run_id));
    sum.set("converged", Record::Bool(true));
    sum.set("trial_count", integer(history.len() + 1));
    sum.set("candidate", Record::from(Value::Object(cand.clone())));
    let mut breakdown_fields = Members::new();
    for (key, value) in recipe_set::VRAM_BREAKDOWN_KEYS.into_iter().zip(breakdown) {
        breakdown_fields.set(key, value.to_record());
    }
    sum.set("vram_breakdown", Record::Object(breakdown_fields));
    sum.set(
        "generated_paths",
        Record::Array(
            paths
                .iter()
                .map(|path| crate::operation_record::path_value(path))
                .collect(),
        ),
    );
    sum.set(
        "correction_history",
        Record::Array(history.iter().cloned().map(Record::from).collect()),
    );
    sum.set("provenance", final_prov.to_record());
    sum.set("measured", Record::Bool(measured));
    sum.set("gmu_roles", lockset_fields.field("gmu_roles").to_record());
    sum.set(
        "batch_derivation",
        lockset_fields.field("batch_derivation").to_record(),
    );
    sum.set("lockset", Record::Object(lockset.clone()));
    sum.set(
        "lockset_out",
        ctx.out.as_ref().map_or(Record::Null, |path| {
            crate::operation_record::path_value(path)
        }),
    );
    if !measured {
        streams.eprint(
            &Message::new()
                .lit("[recipe] ⚠ 이 레시피는 실측이 아니다(provenance=")
                .field(final_prov)
                .lit(") — 서빙 판정·성능 인증의 근거로 쓰지 마라(plan_26081314 D1).")
                .done(),
        );
    }
    sl(log.write_summary(&Record::Object(sum)))?;
    let sp = log.path().join("run_summary.json");
    streams.eprint(
        &Message::new()
            .lit("[recipe] simlog 요약: ")
            .path(&sp)
            .done(),
    );

    if engine.is_none() && (a.dry_run || a.mock_profile.is_some()) {
        streams.eprint(&String::from(
            "[recipe] (dry-run) 되먹임 로그 기록 생략 — 실측 아님.",
        ));
        return Ok(());
    }
    let native_total = match total {
        ModelValue::Native(value) => value.clone(),
        value if engine.is_some() => candidate_value(&value.to_record())?,
        _ => Value::Null,
    };
    let rec = [
        ("timestamp", Value::from(now_iso())),
        ("model_id", Value::String(model_id.to_owned())),
        ("quantization", native_field(cand, "quantization").clone()),
        ("max_model_len", native_field(cand, "max_model_len").clone()),
        ("gpu_memory_utilization", raise(json_float(deploy_gmu))?),
        ("vram_budget_gb", raise(json_float(budget))?),
        ("estimated_vram_gb", native_total.clone()),
        ("tensor_parallel_size", Value::from(tp)),
        (
            "safety_margin_threshold",
            raise(json_float(roles.gate_margin))?,
        ),
        (
            "batch_source",
            candidate_value(lockset.field("batch_source").expect("stamped source"))?,
        ),
        (
            "gmu_source",
            candidate_value(lockset.field("gmu_source").expect("stamped source"))?,
        ),
        ("selection_timestamp", Value::from(now_iso())),
        ("actual_vram_gb", native_total),
        ("serve_success", Value::Bool(true)),
        ("error_type", Value::Null),
        ("tokens_per_sec", Value::Null),
        ("batch", native_field(cand, "batch").clone()),
        (
            "kv_cache_memory_bytes",
            native_field(cand, "kv_cache_memory_bytes").clone(),
        ),
        (
            "attention_backend",
            native_field(cand, "attention_backend").clone(),
        ),
        (
            "tool_call_parser",
            native_field(cand, "tool_call_parser").clone(),
        ),
        (
            "reasoning_parser",
            native_field(cand, "reasoning_parser").clone(),
        ),
        ("converged", Value::Bool(true)),
        ("trial_count", Value::from(history.len() + 1)),
        ("correction_history", Value::from(history.to_vec())),
    ]
    .into_iter()
    .map(|(key, value)| (key.into(), value))
    .collect();
    if let Some(fake) = engine {
        fake.feedback(&rec);
    } else {
        let jsonl = join(&skill_root.join("feedback"), "recipe_feedback.jsonl");
        match total {
            ModelValue::Native(_) => raise(feedback::append_record(rec, &jsonl, &Clock::Local))?,
            other => {
                use crate::operation_record::ObjectFields;
                use agent_runtime_support::json::wire::Record;
                let total = other.to_record();
                let Record::Object(mut fields) = Record::from(Value::Object(rec)) else {
                    unreachable!()
                };
                fields.set("estimated_vram_gb", total.clone());
                fields.set("actual_vram_gb", total);
                raise(feedback::append_input(
                    Record::Object(fields),
                    &jsonl,
                    &Clock::Local,
                ))?;
            }
        }
        streams.eprint(
            &Message::new()
                .lit("[recipe] 되먹임 로그 기록: ")
                .path(&jsonl)
                .done(),
        );
    }
    Ok(())
}

fn breakdown_float(number: f64) -> ModelJson {
    match Number::from_f64(number) {
        Some(number) => ModelJson::Native(Value::Number(number)),
        None => ModelJson::Wire(agent_runtime_support::json::wire::Record::Float(number)),
    }
}

fn add_breakdown(left: ModelValue<'_>, right: ModelValue<'_>) -> ModelJson {
    if let (Some(left), Some(right)) = (left.strict_integer(), right.strict_integer()) {
        let sum = left + right;
        return match json_int(&sum) {
            Ok(value) => ModelJson::Native(value),
            Err(_) => ModelJson::Wire(agent_runtime_support::json::wire::Record::Integer(
                sum.to_string(),
            )),
        };
    }
    breakdown_float(left.float().unwrap_or(0.0) + right.float().unwrap_or(0.0))
}

#[allow(clippy::too_many_arguments)]
fn hitl(
    streams: &mut Streams,
    log: &RunLog,
    run_id: &str,
    cand: &Map<String, Value>,
    trial: Option<ModelObject<'_>>,
    fc: Option<&Classification<agent_runtime_support::json::wire::Record>>,
    history: &[Value],
    stop: &es::Stopped,
    search: &es::Search,
    checkpoint: &Path,
    roles: &Roles,
    ctx: &Ctx,
) {
    let run_dir = log.path();
    let class = fc.map_or(FailureClass::Unknown, |verdict| verdict.class);
    let fclass = class.as_str();
    let class_note = fc.map_or(String::new(), |verdict| verdict.note.clone());
    let joined = if class_note.is_empty() || class_note == stop.note {
        stop.note.clone()
    } else {
        format!("{class_note} · 정지({}): {}", stop.reason.as_str(), stop.note)
    };
    let note = &joined;
    let log_path = trial.map_or(ModelValue::NULL, |trial| trial.field("log_path"));
    let prov = trial.map_or(ModelValue::NULL, |trial| trial.field("provenance"));
    let summary = || -> R<()> {
        let Record::Object(mut sum) = Record::from(json!({
            "run_id": run_id.to_owned(),
            "converged": false,
            "failure_class": fclass,
            "note": note.to_owned(),
            "trial_count": history.len() + usize::from(trial.is_some()),
            "candidate": cand,
            "last_trial_log": null,
            "correction_history": history,
            "provenance": null,
            "measured": prov.text().is_some_and(|text| text.as_str().eq(&Some("measured"))),
            "gmu_roles": null,
            "stop_reason": stop.reason.as_str(),
            "stop_evidence": stop.evidence,
            "rejected_axes": search.rejected_report(),
            "resumable": true,
            "checkpoint": checkpoint.file_name().map(|n| n.to_string_lossy().into_owned()),
            "trial_ledger": "trial_ledger.jsonl",
        })) else {
            unreachable!()
        };
        sum.set("last_trial_log", log_path.to_record());
        sum.set("provenance", prov.to_record());
        sum.set(
            "gmu_roles",
            gmu_roles_record(roles, trial.map(|trial| trial_gmu(trial, cand)))?,
        );
        sum.set(
            "batch_derivation",
            ctx.derivation.clone().map_or(Record::Null, Record::Object),
        );
        sl(log.write_summary(&Record::Object(sum)))
    };
    let _ = summary();
    streams.eprint(&format!(
        "[recipe] ── Model-C (HITL) — 근거 있는 정지 stop_reason={} (재개 가능 체크포인트 · 재개 = 사람 승인) ──",
        stop.reason.as_str()
    ));
    streams.eprint(
        &Message::new()
            .lit(&format!("[recipe] failure_class={} :: ", fclass))
            .text(note)
            .done(),
    );
    match stop.reason {
        StopReason::VramInfeasible => streams.eprint(&String::from("[recipe] 산식 증명 vram_infeasible — 예산 상향 / max_model_len·batch 하향 / KV quant(fp8) / weight quant 는 사람의 새 셀이다.")),
        StopReason::UnknownUnresolved => streams.eprint(&format!("[recipe] 알려진 시그니처 미매칭 · 참조 복구 ① 미해소 — {}", es::RECOVERY_REMAINING)),
        StopReason::HarnessDeficit => streams.eprint(&String::from("[recipe] 하네스 결함(측정·증명 부재) — 모델 음성이 아니다. 하네스를 고친 뒤 재개한다.")),
        _ => streams.eprint(&format!("[recipe] 탐색 정지(rejected_axes {}건) — 축 범위 변경·기각 해제는 사람 승인 재개(새 attempt).", search.rejected.len())),
    }
    streams.eprint(&Message::new().lit("[recipe]   체크포인트: ").path(checkpoint).done());
    streams.eprint(
        &Message::new()
            .lit("[recipe] 증거 simlog 경로: ")
            .path(run_dir)
            .done(),
    );
    if log_path.is_truthy() {
        streams.eprint(
            &Message::new()
                .lit("[recipe]   마지막 트라이얼 로그: ")
                .field(log_path)
                .done(),
        );
    }
    streams.eprint(
        &Message::new()
            .lit("[recipe]   요약: ")
            .path(run_dir)
            .lit("/run_summary.json")
            .done(),
    );
}
