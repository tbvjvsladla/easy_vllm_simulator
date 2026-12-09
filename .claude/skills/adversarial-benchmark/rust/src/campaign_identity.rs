//! Cell identity, input receipts and report acceptance (plan_26120919 §2 식별자·입력 영수증 · S0 L-core).
//!
//! `campaign_init` is the only writer of a cell's identity. The authority is one append-only ledger per cell,
//! `campaigns/<id>/cells/<cell>/identity.jsonl`; every number shown anywhere (`--identity-op show`, the migration journey line)
//! is folded from it, never written a second time.
//!
//! - `dispatch` grows on every hand-off (first launch, runner rotation, resume, approval continuation, migration).
//! - `attempt` grows only when the input changes: a model's receipt key differs from its key in the current attempt, or a
//!   person resumes a checkpoint (resume is a new attempt by definition). Several models of one concurrent cell recording
//!   their first receipts are one attempt.
//! - The receipt key is the render knob tuple (the fingerprint module's own tuple function over [`RECEIPT_KNOBS`], with the KV
//!   clamp in whole blocks) + digests of the served `.env`/yaml/runtime patch + image digest + git blob/tree ids of the
//!   result-affecting harness paths + node + (concurrent cell) the declared split and the co-resident models' knob digests
//!   and clamp bytes. The failure class is not in the key. Any null or uncommitted axis makes the receipt `reusable=false`.
//! - A reusable receipt whose same key already FAILed is refused (same input, same failure); the refusal is lifted by
//!   declaring the missing input (a new key) and invalidating the old receipts, or by a person resuming the checkpoint
//!   (`--identity-op resume --approved-by`, the existing approval gate). A reusable PASS with the same key is reported as
//!   reusable; the node is part of the key, so reuse never crosses nodes.
//! - A report is accepted only with the current (attempt, dispatch); otherwise it is appended as `stale_report` and left out
//!   of every verdict and reuse.
//!
//! No wall clock is read: every time is injected (`--utc`).

use crate::campaign_write::{
    append_journey, assigned_cells, read_declaration, read_journey, Args, Ctx, Sinks, Stop,
};
use agent_runtime_support::fingerprint::{
    self, digest_fields, frozen_block_size, BlockSize, ReportStatus, Spec, StopReason,
};
use agent_runtime_support::serde_json::{self, json, Map, Value};
use std::io::Write;
use std::path::{Path, PathBuf};

type R<T> = Result<T, Stop>;

fn refuse<T>(text: impl Into<String>) -> R<T> {
    Err(Stop::Refuse(text.into()))
}

pub const IDENTITY_V: u64 = 1;
pub const LEDGER_NAME: &str = "identity.jsonl";
pub const BLOCK_SIZES_NAME: &str = "block_sizes.jsonl";
pub const MIGRATION_JOURNEY_KIND: &str = "identity_migrated";
pub const DISPATCH_KINDS: [&str; 5] = ["initial", "rotation", "approval", "resume", "migration"];
/// Kinds a caller may ask `--identity-op dispatch` for; `resume` and `migration` have their own operations.
pub const CALLER_DISPATCH_KINDS: [&str; 3] = ["initial", "rotation", "approval"];
pub const IDENTITY_OPS: [&str; 11] = [
    "show",
    "dispatch",
    "receipt",
    "result",
    "report",
    "reject-axis",
    "checkpoint",
    "resume",
    "invalidate",
    "heartbeat",
    "blocked",
];

/// The render knob tuple of a receipt key, in order: the explorer's own fingerprint declaration
/// ([`recipe_runtime::explorer_search::EXPLORER_KNOBS`], plan_26120919 lane A), read through the same [`Spec::tuple`] so a
/// receipt key and an explorer fingerprint can never disagree on what a knob is. `kv_blocks` is the clamp after
/// [`fingerprint::kv_blocks`].
pub const RECEIPT_KNOBS: Spec = recipe_runtime::explorer_search::EXPLORER_KNOBS;

// ── ledger I/O ──────────────────────────────────────────────────────────────────────────────

pub fn ledger_path(base: &Path, cell: &str) -> PathBuf {
    base.join("cells").join(cell).join(LEDGER_NAME)
}

fn read_jsonl(path: &Path) -> R<Vec<Value>> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for (i, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        match serde_json::from_str::<Value>(line) {
            Ok(v) if v.is_object() => out.push(v),
            _ => {
                return refuse(format!(
                    "{}:{} 파손 — append-only 원장을 고쳐 쓰지 않는다(사람이 원인을 본다)",
                    path.display(),
                    i + 1
                ))
            }
        }
    }
    Ok(out)
}

pub(crate) fn append_jsonl(path: &Path, entry: &Value) -> R<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| Stop::Refuse(e.to_string()))?;
    }
    let line = serde_json::to_string(&fingerprint::canonical(entry)).map_err(|e| Stop::Refuse(e.to_string()))?;
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|e| Stop::Refuse(format!("{}: {e}", path.display())))?;
    file.write_all((line + "\n").as_bytes())
        .map_err(|e| Stop::Refuse(e.to_string()))
}

pub fn read_ledger(base: &Path, cell: &str) -> R<Vec<Value>> {
    read_jsonl(&ledger_path(base, cell))
}

// ── fold ────────────────────────────────────────────────────────────────────────────────────

fn s(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(Value::as_str).map(str::to_string)
}

fn u(v: &Value, key: &str) -> Option<u64> {
    v.get(key).and_then(Value::as_u64)
}

/// The identity of one cell, folded from its ledger.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Identity {
    pub attempt: u64,
    pub dispatch: u64,
    /// model -> receipt key in the current attempt.
    pub current_keys: Vec<(String, String)>,
    /// Every receipt event, in order.
    pub receipts: Vec<Value>,
    /// Every result event, in order (with its ledger index under `_index`).
    pub results: Vec<Value>,
    /// Receipt keys invalidated by a declared missing input.
    pub invalidated: Vec<String>,
    /// Reports accepted for the attempt/dispatch they carry.
    pub accepted_reports: Vec<Value>,
    /// Reports appended as `stale_report` (excluded from verdicts and reuse).
    pub stale_reports: Vec<Value>,
    /// Axis rejections still in force (released ones are gone).
    pub rejected_axes: Vec<Value>,
    /// The open checkpoint (a stop not yet resumed).
    pub checkpoint: Option<Value>,
    /// Ledger index of the last human resume (a deliberate rerun is allowed after it).
    pub last_resume_index: Option<usize>,
    pub migrated: bool,
}

impl Identity {
    pub fn current(&self) -> (u64, u64) {
        (self.attempt, self.dispatch)
    }

    fn key_of(&self, model: &str) -> Option<&String> {
        self.current_keys.iter().find(|(m, _)| m == model).map(|(_, k)| k)
    }

    /// The latest valid receipt of a model (any attempt), for co-resident derivation.
    pub fn latest_receipt(&self, model: &str) -> Option<&Value> {
        self.receipts
            .iter()
            .rev()
            .filter(|r| s(r, "model").as_deref() == Some(model))
            .find(|r| {
                s(r, "receipt_key").is_some_and(|k| !self.invalidated.contains(&k))
            })
    }

    fn results_for<'a>(&'a self, key: &'a str) -> impl Iterator<Item = &'a Value> + 'a {
        self.results
            .iter()
            .filter(move |r| s(r, "receipt_key").as_deref() == Some(key))
    }

    pub fn to_json(&self) -> Value {
        json!({
            "identity_v": IDENTITY_V,
            "attempt": self.attempt,
            "dispatch": self.dispatch,
            "current_keys": self.current_keys.iter().map(|(m, k)| json!({"model": m, "receipt_key": k})).collect::<Vec<_>>(),
            "receipts": self.receipts.len(),
            "invalidated": self.invalidated,
            "accepted_reports": self.accepted_reports,
            "stale_reports": self.stale_reports,
            "rejected_axes": self.rejected_axes,
            "checkpoint": self.checkpoint.clone().unwrap_or(Value::Null),
            "migrated": self.migrated,
        })
    }
}

/// Fold a ledger. A number that does not follow its predecessor is a broken ledger, not a value to adopt.
pub fn fold(events: &[Value]) -> Result<Identity, String> {
    let mut id = Identity::default();
    for (index, event) in events.iter().enumerate() {
        let kind = s(event, "event").unwrap_or_default();
        let number = |key: &str| u(event, key).ok_or(format!("{index}:{kind} 에 {key} 가 없다"));
        match kind.as_str() {
            "dispatch" => {
                let d = number("dispatch")?;
                if d != id.dispatch + 1 {
                    return Err(format!("{index}:dispatch {d} 가 {} 다음이 아니다", id.dispatch));
                }
                id.dispatch = d;
                if s(event, "dispatch_kind").as_deref() == Some("migration") {
                    id.migrated = true;
                }
            }
            "receipt" => {
                let a = number("attempt")?;
                if a != id.attempt && a != id.attempt + 1 {
                    return Err(format!("{index}:receipt attempt {a} 가 {} 와 이어지지 않는다", id.attempt));
                }
                if a != id.attempt {
                    id.current_keys.clear();
                    id.attempt = a;
                }
                let model = s(event, "model").unwrap_or_default();
                let key = s(event, "receipt_key").ok_or(format!("{index}:receipt 에 receipt_key 가 없다"))?;
                id.current_keys.retain(|(m, _)| *m != model);
                id.current_keys.push((model, key));
                id.receipts.push(event.clone());
            }
            "result" => {
                let mut r = event.clone();
                r["_index"] = json!(index);
                id.results.push(r);
            }
            "invalidate" => {
                if let Some(key) = s(event, "receipt_key") {
                    if !id.invalidated.contains(&key) {
                        id.invalidated.push(key.clone());
                    }
                }
            }
            "report" => match s(event, "report_status").as_deref() {
                Some(x) if x == ReportStatus::Accepted.as_str() => id.accepted_reports.push(event.clone()),
                Some(x) if x == ReportStatus::StaleReport.as_str() => id.stale_reports.push(event.clone()),
                other => return Err(format!("{index}:report 의 report_status {other:?} 가 어휘 밖이다")),
            },
            "axis_rejected" => id.rejected_axes.push(event.clone()),
            // An observation line (campaign_cell_flow): it moves no counter and opens or closes nothing.
            "heartbeat" => {}
            "checkpoint" => id.checkpoint = Some(event.clone()),
            "resume" => {
                let a = number("attempt")?;
                let d = number("dispatch")?;
                if a != id.attempt + 1 || d != id.dispatch + 1 {
                    return Err(format!("{index}:resume ({a},{d}) 가 ({},{}) 다음이 아니다", id.attempt, id.dispatch));
                }
                id.attempt = a;
                id.dispatch = d;
                id.current_keys.clear();
                id.checkpoint = None;
                id.last_resume_index = Some(index);
                let released: Vec<(String, String, String)> = event
                    .get("released_axes")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .map(|x| {
                        (
                            s(x, "model").unwrap_or_default(),
                            s(x, "axis").unwrap_or_default(),
                            s(x, "direction").unwrap_or_default(),
                        )
                    })
                    .collect();
                id.rejected_axes.retain(|r| {
                    !released.iter().any(|(m, a, d)| {
                        s(r, "model").unwrap_or_default() == *m
                            && s(r, "axis").as_deref() == Some(a)
                            && s(r, "direction").as_deref() == Some(d)
                    })
                });
            }
            other => return Err(format!("{index}: 모르는 identity 사건 {other:?}")),
        }
    }
    Ok(id)
}

fn folded(base: &Path, cell: &str) -> R<(Vec<Value>, Identity)> {
    let events = read_ledger(base, cell)?;
    let id = fold(&events).map_err(|e| {
        Stop::Refuse(format!(
            "cells/{cell}/{LEDGER_NAME} 접기 실패 — {e} (append-only 원장을 고쳐 쓰지 않는다)"
        ))
    })?;
    Ok((events, id))
}

// ── concurrent cell declaration ─────────────────────────────────────────────────────────────

/// One model of a concurrent cell. Its planned split is derived ([`ConcurrentCell::split_mib`]), never declared as a number.
#[derive(Clone, Debug, PartialEq)]
pub struct CellModel {
    pub model: String,
    pub weights_mib: u64,
    pub weights_source: String,
    /// The KV the explorer starts the model at (MiB); the rendered triplet clamp is what `share declare-cell` charges.
    pub kv_declared_mib: u64,
}

/// A concurrent cell's declaration (`campaign.yaml#concurrent_cells.<cell>`).
#[derive(Clone, Debug, PartialEq)]
pub struct ConcurrentCell {
    pub node_budget_mib: u64,
    pub node_budget_source: String,
    /// The cell's own host side (`host_overhead_mib_per_model` + source), else `role_contract::serve_share::HOST_SIDE_MIB`.
    pub host_side_mib: u64,
    pub host_side_source: String,
    pub models: Vec<CellModel>,
}

impl ConcurrentCell {
    /// One model's planned share: `weights_mib + kv_declared_mib + host_side_mib` (the `serve_shares` formula).
    pub fn split_mib(&self, m: &CellModel) -> u64 {
        m.weights_mib
            .saturating_add(m.kv_declared_mib)
            .saturating_add(self.host_side_mib)
    }

    /// `Σ split_mib` over the cell's models.
    pub fn total_mib(&self) -> u64 {
        self.models.iter().fold(0u64, |t, m| t.saturating_add(self.split_mib(m)))
    }
}

/// The cell's host side: its own declared pair, else the one declaration in `role_contract::serve_share`.
fn host_side_of(entry: &Value) -> (u64, String) {
    match (u(entry, "host_overhead_mib_per_model"), s(entry, "host_overhead_source")) {
        (Some(n), Some(src)) => (n, src),
        _ => (
            role_contract::serve_share::HOST_SIDE_MIB.max(0) as u64,
            role_contract::serve_share::HOST_SIDE_SOURCE.to_string(),
        ),
    }
}

/// Read `concurrent_cells.<cell>` from a declaration (`None` = a single-model cell).
pub fn concurrent_cell(decl: &Value, cell: &str) -> Option<ConcurrentCell> {
    let entry = decl.get("concurrent_cells")?.get(cell)?;
    let models = entry
        .get("models")?
        .as_array()?
        .iter()
        .map(|m| CellModel {
            model: s(m, "model").unwrap_or_default(),
            weights_mib: u(m, "weights_mib").unwrap_or(0),
            weights_source: s(m, "weights_source").unwrap_or_default(),
            kv_declared_mib: u(m, "kv_declared_mib").unwrap_or(0),
        })
        .collect();
    let (host_side_mib, host_side_source) = host_side_of(entry);
    Some(ConcurrentCell {
        node_budget_mib: u(entry, "node_budget_mib").unwrap_or(0),
        node_budget_source: s(entry, "node_budget_source").unwrap_or_default(),
        host_side_mib,
        host_side_source,
        models,
    })
}

/// Every assigned cell of a declaration (all nodes).
pub fn assigned_in_value(decl: &Value) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for items in decl.get("assignments").and_then(Value::as_object).into_iter().flat_map(|m| m.values()) {
        for item in items.as_array().into_iter().flatten() {
            if let Some(cell) = s(item, "cell") {
                if !out.contains(&cell) {
                    out.push(cell);
                }
            }
        }
    }
    out
}

/// The declaration checks of `concurrent_cells` (validator · writer share them).
///
/// One shape serves the validator, `campaign_init --concurrent-set` and `share declare-cell`: per model
/// `{model, weights_mib, weights_source, kv_declared_mib}`; the split is derived
/// `weights_mib + kv_declared_mib + host_side_mib` (host side = the cell's `host_overhead_mib_per_model` +
/// `host_overhead_source` pair, else `role_contract::serve_share::HOST_SIDE_MIB`), and `Σ split ≤ node_budget_mib`.
pub fn concurrent_cell_reasons(decl: &Value) -> Vec<String> {
    use role_contract::serve_share::{source_ok, SOURCE_PREFIXES};
    let mut out = Vec::new();
    let Some(map) = decl.get("concurrent_cells") else {
        return out;
    };
    let Some(map) = map.as_object() else {
        out.push("concurrent_cells 는 셀 id → 선언 객체다".to_string());
        return out;
    };
    let assigned = assigned_in_value(decl);
    for (cell, entry) in map {
        if !assigned.contains(cell) {
            out.push(format!("concurrent_cells.{cell}: 배정(assignments)에 없는 셀이다"));
        }
        let budget = u(entry, "node_budget_mib");
        if budget.unwrap_or(0) == 0 {
            out.push(format!("concurrent_cells.{cell}.node_budget_mib 가 양의 정수가 아니다(선언 없으면 분할을 판정할 수 없다)"));
        }
        if s(entry, "node_budget_source").is_none_or(|t| t.trim().is_empty()) {
            out.push(format!("concurrent_cells.{cell}.node_budget_source 가 비었다 — 출처 없는 예산은 선언이 아니다"));
        }
        match (entry.get("host_overhead_mib_per_model"), entry.get("host_overhead_source")) {
            (None, None) => {}
            (Some(n), Some(src)) if n.as_u64().is_some() && src.as_str().is_some_and(source_ok) => {}
            _ => out.push(format!(
                "concurrent_cells.{cell}: host_overhead_mib_per_model(정수 ≥ 0) 와 host_overhead_source({SOURCE_PREFIXES:?} 접두) 는 함께만 선언한다"
            )),
        }
        let Some(models) = entry.get("models").and_then(Value::as_array) else {
            out.push(format!("concurrent_cells.{cell}.models[] 가 없다"));
            continue;
        };
        if models.is_empty() {
            out.push(format!("concurrent_cells.{cell}.models[] 가 비었다"));
        }
        let mut seen: Vec<String> = Vec::new();
        for (i, m) in models.iter().enumerate() {
            let name = s(m, "model").unwrap_or_default();
            if name.trim().is_empty() {
                out.push(format!("concurrent_cells.{cell}.models[{i}].model 이 비었다"));
            } else if seen.contains(&name) {
                out.push(format!("concurrent_cells.{cell}.models[{i}].model {name:?} 이 중복이다 — 귀속이 갈리지 않는다"));
            } else {
                seen.push(name);
            }
            for key in ["weights_mib", "kv_declared_mib"] {
                if !u(m, key).is_some_and(|n| n > 0) {
                    out.push(format!("concurrent_cells.{cell}.models[{i}].{key} 가 양의 정수가 아니다"));
                }
            }
            if !s(m, "weights_source").is_some_and(|t| source_ok(&t)) {
                out.push(format!(
                    "concurrent_cells.{cell}.models[{i}].weights_source 가 출처 토큰이 아니다({SOURCE_PREFIXES:?} 접두 · 첫 실측 전 formula:, 뒤 measured:)"
                ));
            }
            for retired in ["vram_split_mib", "split_source"] {
                if m.get(retired).is_some() {
                    out.push(format!(
                        "concurrent_cells.{cell}.models[{i}].{retired} 은 은퇴한 키다 — 분할은 weights_mib + kv_declared_mib + host_side 로 파생한다(손으로 적지 않는다)"
                    ));
                }
            }
        }
        if let (Some(b), Some(cc)) = (budget.filter(|b| *b > 0), concurrent_cell(decl, cell)) {
            let total = cc.total_mib();
            if total > b {
                out.push(format!(
                    "concurrent_cells.{cell}: 모델 분할 합 {total} MiB 가 노드 예산 {b} MiB 를 넘는다(vram_infeasible — 분할 재선언은 사람)"
                ));
            }
        }
    }
    out
}

// ── receipt key ─────────────────────────────────────────────────────────────────────────────

/// A computed receipt.
#[derive(Clone, Debug, PartialEq)]
pub struct Receipt {
    pub model: String,
    pub key: String,
    pub reusable: bool,
    pub null_axes: Vec<String>,
    pub axes: Vec<(String, Value)>,
    /// The knob tuple's own digest (what co-resident models of the same cell see of this model).
    pub knobs_digest: String,
    pub kv_cache_memory_bytes: Option<u64>,
    /// A block size this receipt froze for the first time (to append to the campaign's block-size ledger).
    pub froze: Option<BlockSize>,
}

/// The environment a receipt key reads: file digests and harness git object ids. Injectable for tests.
pub trait ReceiptEnv {
    /// SHA-256 of a file relative to the checkout; `None` when absent.
    fn file_digest(&self, rel: &str) -> Option<String>;
    /// The committed object id of a path at HEAD; `None` when absent from HEAD or changed in the work tree.
    fn committed_oid(&self, rel: &str) -> Option<String>;
    /// The text of a file relative to the checkout (the serve triplet the launcher is about to load); `None` when absent.
    fn read_text(&self, rel: &str) -> Option<String>;
    /// The local image id of a tag (`docker image inspect`); `None` when the image is not present.
    fn image_digest(&self, tag: &str) -> Option<String>;
}

/// The checkout as [`ReceiptEnv`].
pub struct CheckoutEnv<'a> {
    pub root: &'a Path,
}

impl ReceiptEnv for CheckoutEnv<'_> {
    fn file_digest(&self, rel: &str) -> Option<String> {
        let bytes = std::fs::read(self.root.join(rel)).ok()?;
        Some(format!("sha256:{}", fingerprint::sha256_hex(&bytes)))
    }

    fn committed_oid(&self, rel: &str) -> Option<String> {
        let git = |args: &[&str]| {
            std::process::Command::new("git")
                .arg("-C")
                .arg(self.root)
                .args(args)
                .output()
                .ok()
                .filter(|o| o.status.success())
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        };
        let oid = git(&["rev-parse", "--verify", "--quiet", &format!("HEAD:{rel}")])?;
        let dirty = git(&["status", "--porcelain", "--untracked-files=all", "--", rel])?;
        (!oid.is_empty() && dirty.is_empty()).then_some(oid)
    }

    fn read_text(&self, rel: &str) -> Option<String> {
        std::fs::read_to_string(self.root.join(rel)).ok()
    }

    fn image_digest(&self, tag: &str) -> Option<String> {
        let out = std::process::Command::new("docker")
            .args(["image", "inspect", "--format", "{{.Id}}", tag])
            .output()
            .ok()
            .filter(|o| o.status.success())?;
        let id = String::from_utf8_lossy(&out.stdout).trim().to_string();
        id.starts_with("sha256:").then_some(id)
    }
}

// ── serve triplet → receipt inputs (the launchers' path · plan_26120919 §5 "serve 요청 → 거절") ─────────────────────

/// The serve yaml keys that are knobs of the receipt tuple ([`RECEIPT_KNOBS`]), by tuple field. The yaml is what vLLM reads, so
/// the launcher's receipt reads the same file; the explorer's own trials hand their knob map in directly (`--receipt-inputs`).
pub const SERVE_YAML_KNOBS: [(&str, &str); 10] = [
    ("quantization", "quantization"),
    ("max-model-len", "max_model_len"),
    ("max-num-seqs", "max_num_seqs"),
    ("kv-cache-dtype", "kv_cache_dtype"),
    ("gpu-memory-utilization", "gpu_memory_utilization"),
    ("tensor-parallel-size", "tensor_parallel_size"),
    ("attention-backend", "attention_backend"),
    ("tool-call-parser", "tool_call_parser"),
    ("reasoning-parser", "reasoning_parser"),
    ("moe-backend", "moe_backend"),
];

/// One top-level `key: value` scalar of a serve yaml / one `KEY=VALUE` env line, typed the way YAML reads a plain scalar.
fn scalar(text: &str) -> Value {
    let t = text.trim();
    let t = t.split(" #").next().unwrap_or(t).trim();
    let unq = t
        .strip_prefix('"')
        .and_then(|x| x.strip_suffix('"'))
        .or_else(|| t.strip_prefix('\'').and_then(|x| x.strip_suffix('\'')));
    if let Some(u) = unq {
        return json!(u);
    }
    match t {
        "" | "~" | "null" => Value::Null,
        "true" => json!(true),
        "false" => json!(false),
        _ => t
            .parse::<i64>()
            .map(Value::from)
            .ok()
            .or_else(|| t.parse::<f64>().ok().and_then(|f| serde_json::Number::from_f64(f).map(Value::Number)))
            .unwrap_or_else(|| json!(t)),
    }
}

fn top_level(text: &str, sep: char) -> Vec<(String, Value)> {
    text.lines()
        .filter(|l| !l.starts_with([' ', '\t', '#']) && !l.trim().is_empty())
        .filter_map(|l| l.split_once(sep))
        .map(|(k, v)| (k.trim().to_string(), scalar(v)))
        .collect()
}

/// The receipt inputs of the serve triplet `yaml_rel` (`<out>/configs/<name>.yaml`; its env is `<out>/envs/.env.<name>`, its
/// runtime patch `<out>/configs/<name>_patch.py` when present). The model is `<name>`. The KV clamp of a served triplet is a
/// fixed input, not a search decision: it enters as exact bytes under `declared_inputs` (the yaml digest pins it too), so the
/// key never depends on whether a block size was frozen yet. Knob quantization in blocks is the explorer's (its clamps jitter
/// by re-measurement); the launcher serves one file.
pub fn serve_inputs(env: &dyn ReceiptEnv, yaml_rel: &str, harness: &[String]) -> R<Value> {
    let path = Path::new(yaml_rel);
    let (Some(name), Some(configs)) = (
        path.file_name().and_then(|n| n.to_str()).and_then(|n| n.strip_suffix(".yaml")),
        path.parent(),
    ) else {
        return refuse(format!("--receipt-serve {yaml_rel:?} 는 <out>/configs/<name>.yaml 이 아니다"));
    };
    if configs.file_name().and_then(|n| n.to_str()) != Some("configs") {
        return refuse(format!("--receipt-serve {yaml_rel:?} 는 configs/ 아래의 serve yaml 이 아니다"));
    }
    let Some(yaml) = env.read_text(yaml_rel) else {
        return refuse(format!("--receipt-serve {yaml_rel}: 읽을 수 없다"));
    };
    let out = configs.parent().unwrap_or(Path::new(""));
    let env_rel = out.join("envs").join(format!(".env.{name}")).to_string_lossy().into_owned();
    let patch_rel = configs.join(format!("{name}_patch.py")).to_string_lossy().into_owned();
    let yaml_pairs = top_level(&yaml, ':');
    let get = |k: &str| yaml_pairs.iter().rev().find(|(n, _)| n == k).map(|(_, v)| v.clone());
    let mut knobs = Map::new();
    for (key, field) in SERVE_YAML_KNOBS {
        knobs.insert(field.to_string(), get(key).unwrap_or(Value::Null));
    }
    let env_pairs = env.read_text(&env_rel).map(|t| top_level(&t, '=')).unwrap_or_default();
    let env_get = |k: &str| env_pairs.iter().rev().find(|(n, _)| n == k).map(|(_, v)| v.clone());
    // `.env.<model>` carries `VARIANT=<id>` only for a variant image (absent = stock · workflow.md §변종 좌표의 거처).
    knobs.insert("variant".into(), env_get("VARIANT").unwrap_or(Value::Null));
    let image_digest = env_get("IMAGE_TAG")
        .and_then(|t| t.as_str().map(str::to_string))
        .and_then(|t| env.image_digest(&t))
        .map_or(Value::Null, Value::String);
    let mut declared = Map::new();
    if let Some(clamp) = get("kv-cache-memory-bytes").filter(|v| !v.is_null()) {
        declared.insert("kv_cache_memory_bytes".into(), json!(clamp.to_string().trim_matches('"')));
    }
    let patch = if env.file_digest(&patch_rel).is_some() { json!(patch_rel) } else { Value::Null };
    Ok(json!({
        "model": name,
        "knobs": knobs,
        "served_files": {"env": env_rel, "yaml": yaml_rel, "runtime_patch": patch},
        "image_digest": image_digest,
        "harness_paths": harness,
        "declared_inputs": declared,
        "inputs_source": format!("serve:{yaml_rel}"),
    }))
}

fn knob_values(inputs: &Value) -> Map<String, Value> {
    inputs
        .get("knobs")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default()
}

fn put(axes: &mut Vec<(String, Value)>, nulls: &mut Vec<String>, name: &str, value: Value) {
    if value.is_null() {
        nulls.push(name.to_string());
    }
    axes.push((name.to_string(), value));
}

/// Derive the receipt of `inputs` for `cell` (pure apart from `env`).
///
/// `inputs` (JSON): `model` · `node` · `knobs{…}` · `served_files{env, yaml, runtime_patch}` (paths relative to the checkout;
/// `runtime_patch: null` = declared none) · `image_digest` · `harness_paths[]` · `declared_inputs{…}` ·
/// optional `bytes_per_block` + `bytes_per_block_source` (first measurement freezes it per (model, image_digest)).
pub fn derive_receipt(
    env: &dyn ReceiptEnv,
    decl: &Value,
    cell: &str,
    id: &Identity,
    block_history: &[BlockSize],
    inputs: &Value,
) -> R<Receipt> {
    let model = s(inputs, "model").filter(|m| !m.is_empty());
    let Some(model) = model else {
        return refuse("영수증 입력에 model 이 없다");
    };
    let concurrent = concurrent_cell(decl, cell);
    if let Some(cc) = &concurrent {
        if !cc.models.iter().any(|m| m.model == model) {
            return refuse(format!(
                "모델 {model:?} 은 동시 셀 {cell} 의 models[] 에 없다 — 귀속은 선언된 모델 단위다"
            ));
        }
    }
    let mut null_axes: Vec<String> = Vec::new();
    let mut axes: Vec<(String, Value)> = Vec::new();
    put(&mut axes, &mut null_axes, "model", json!(model));
    put(
        &mut axes,
        &mut null_axes,
        "node",
        s(inputs, "node").filter(|n| !n.is_empty()).map_or(Value::Null, Value::String),
    );

    // Knobs: the shared tuple function; the clamp becomes whole blocks of the frozen block size.
    let image_digest = s(inputs, "image_digest").filter(|d| !d.is_empty());
    let mut knobs = knob_values(inputs);
    let clamp = knobs.get("kv_cache_memory_bytes").and_then(Value::as_u64);
    let mut froze = None;
    if knobs.get("kv_blocks").is_some() {
        return refuse("knobs.kv_blocks 는 입력이 아니다 — kv_cache_memory_bytes 를 주면 동결된 블록 크기로 파생한다");
    }
    if let Some(bytes) = clamp {
        let offered = u(inputs, "bytes_per_block").and_then(|n| {
            BlockSize::new(
                &model,
                image_digest.as_deref().unwrap_or(""),
                n,
                &s(inputs, "bytes_per_block_source").unwrap_or_default(),
            )
        });
        let frozen = image_digest
            .as_deref()
            .and_then(|d| frozen_block_size(block_history, &model, d).cloned());
        let size = match (frozen, offered) {
            (Some(f), _) => Some(f),
            (None, Some(o)) => {
                froze = Some(o.clone());
                Some(o)
            }
            (None, None) => None,
        };
        match size {
            Some(b) => {
                knobs.insert("kv_blocks".into(), json!(b.blocks(bytes)));
            }
            None => {
                knobs.insert("kv_blocks".into(), Value::Null);
                null_axes.push("knobs.kv_blocks".to_string());
            }
        }
    }
    if inputs.get("knobs").and_then(Value::as_object).is_none() {
        null_axes.push("knobs".to_string());
    }
    let tuple = RECEIPT_KNOBS.tuple(&knobs);
    let knobs_digest = digest_fields("knobs1", &tuple);
    axes.push((
        "knobs".to_string(),
        Value::Array(tuple.iter().map(|(n, v)| json!([n, v])).collect()),
    ));

    let files = inputs.get("served_files").cloned().unwrap_or(Value::Null);
    for (axis, slot) in [("env_digest", "env"), ("yaml_digest", "yaml")] {
        let value = s(&files, slot)
            .and_then(|p| env.file_digest(&p))
            .map_or(Value::Null, Value::String);
        put(&mut axes, &mut null_axes, axis, value);
    }
    let patch = match files.get("runtime_patch") {
        Some(Value::Null) => json!("none"),
        Some(Value::String(p)) => env.file_digest(p).map_or(Value::Null, Value::String),
        _ => Value::Null,
    };
    put(&mut axes, &mut null_axes, "runtime_patch_digest", patch);
    put(
        &mut axes,
        &mut null_axes,
        "image_digest",
        image_digest.clone().map_or(Value::Null, Value::String),
    );
    let harness: Vec<String> = inputs
        .get("harness_paths")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|p| p.as_str().map(str::to_string))
        .collect();
    let harness_value = if harness.is_empty() {
        Value::Null
    } else {
        let mut sorted = harness.clone();
        sorted.sort();
        sorted.dedup();
        let mut map = Map::new();
        for path in sorted {
            match env.committed_oid(&path) {
                Some(oid) => {
                    map.insert(path, json!(oid));
                }
                None => {
                    null_axes.push(format!("harness_oid.{path}"));
                    map.insert(path, Value::Null);
                }
            }
        }
        // An uncommitted or absent path stays named (null) in the key and makes the receipt not reusable.
        Value::Object(map)
    };
    if harness_value.is_null() {
        null_axes.push("harness_oid".to_string());
    }
    axes.push(("harness_oid".to_string(), harness_value));
    axes.push((
        "declared_inputs".to_string(),
        inputs.get("declared_inputs").cloned().unwrap_or(json!({})),
    ));

    if let Some(cc) = &concurrent {
        axes.push((
            "split".to_string(),
            json!({
                "node_budget_mib": cc.node_budget_mib,
                "host_side_mib": cc.host_side_mib,
                "models": cc.models.iter().map(|m| json!({"model": m.model, "weights_mib": m.weights_mib,
                    "kv_declared_mib": m.kv_declared_mib, "vram_split_mib": cc.split_mib(m)})).collect::<Vec<_>>(),
            }),
        ));
        let mut co = Vec::new();
        for other in cc.models.iter().filter(|m| m.model != model) {
            match id.latest_receipt(&other.model) {
                Some(r) => co.push(json!({
                    "model": other.model,
                    "knobs_digest": r.get("knobs_digest").cloned().unwrap_or(Value::Null),
                    "kv_cache_memory_bytes": r.get("kv_cache_memory_bytes").cloned().unwrap_or(Value::Null),
                })),
                None => {
                    null_axes.push(format!("co_resident.{}", other.model));
                    co.push(json!({"model": other.model, "knobs_digest": null, "kv_cache_memory_bytes": null}));
                }
            }
        }
        axes.push(("co_resident".to_string(), Value::Array(co)));
    }
    Ok(Receipt {
        key: digest_fields("rk1", &axes),
        reusable: null_axes.is_empty(),
        model,
        null_axes,
        axes,
        knobs_digest,
        // A served triplet declares its clamp as exact bytes ([`serve_inputs`]): the record still says what was loaded.
        kv_cache_memory_bytes: clamp.or_else(|| {
            inputs
                .get("declared_inputs")
                .and_then(|d| d.get("kv_cache_memory_bytes"))
                .and_then(|v| v.as_u64().or_else(|| v.as_str().and_then(|t| t.parse().ok())))
        }),
        froze,
    })
}

/// What a newly derived receipt means against the ledger.
#[derive(Clone, Debug, PartialEq)]
pub enum ReceiptJudgement {
    /// Record it; `attempt` is the attempt it belongs to.
    Record { attempt: u64, reuse: Option<Value> },
    /// Same reusable input already FAILed and no person resumed since: refused.
    SameInputFail { failed: Value },
}

pub fn judge_receipt(id: &Identity, receipt: &Receipt) -> ReceiptJudgement {
    let valid = !id.invalidated.contains(&receipt.key);
    if receipt.reusable && valid {
        let after_resume = |r: &&Value| match id.last_resume_index {
            Some(i) => u(r, "_index").is_some_and(|x| x as usize > i),
            None => true,
        };
        if let Some(failed) = id
            .results_for(&receipt.key)
            .filter(after_resume)
            .filter(|r| s(r, "result").as_deref() == Some("FAIL"))
            .last()
        {
            return ReceiptJudgement::SameInputFail { failed: failed.clone() };
        }
    }
    let attempt = match id.key_of(&receipt.model) {
        _ if id.attempt == 0 => 1,
        None => id.attempt,
        Some(k) if *k == receipt.key => id.attempt,
        Some(_) => id.attempt + 1,
    };
    let reuse = (receipt.reusable && valid)
        .then(|| {
            id.results_for(&receipt.key)
                .filter(|r| s(r, "result").as_deref() == Some("PASS"))
                .last()
                .cloned()
        })
        .flatten();
    ReceiptJudgement::Record { attempt, reuse }
}

// ── operations ──────────────────────────────────────────────────────────────────────────────

fn need(args: &Args, name: &str, what: &str) -> R<String> {
    match args.get(name).filter(|v| !v.trim().is_empty()) {
        Some(v) => Ok(v.to_string()),
        None => refuse(format!("{what} 에는 {name} 가 필수다")),
    }
}

/// The declaration as JSON (`campaign.yaml` is JSON text); unreadable = `null` (the writer then knows no concurrent cell).
fn decl_value(base: &Path) -> Value {
    std::fs::read_to_string(base.join("campaign.yaml"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or(Value::Null)
}

fn read_block_sizes(base: &Path) -> R<Vec<BlockSize>> {
    Ok(read_jsonl(&base.join(BLOCK_SIZES_NAME))?
        .iter()
        .filter_map(|b| {
            BlockSize::new(
                &s(b, "model")?,
                &s(b, "image_digest")?,
                u(b, "bytes_per_block")?,
                &s(b, "provenance")?,
            )
        })
        .collect())
}

fn say_json(io: &mut Sinks<'_>, v: &Value) {
    io.say(&serde_json::to_string(&fingerprint::canonical(v)).unwrap_or_default());
}

/// `--identity CELL --identity-op OP …`.
pub fn op_identity(ctx: &Ctx, args: &Args, io: &mut Sinks<'_>) -> R<i32> {
    let cell = need(args, "--identity", "--identity")?;
    let op = args.get("--identity-op").unwrap_or("show").to_string();
    if !IDENTITY_OPS.contains(&op.as_str()) {
        return refuse(format!("--identity-op {op:?} 는 {IDENTITY_OPS:?} 밖이다"));
    }
    let Some((base, camp)) = crate::campaign_write::writer_target_pub(ctx, args.get("--campaign-id"))? else {
        if op == "show" || op == "blocked" {
            return refuse("활성 캠페인이 없다(_bootstrap) — 셀 식별자는 캠페인 안에만 있다");
        }
        io.warn("[campaign_init] no-op — ACTIVE=_bootstrap (캠페인 밖에서는 상태를 쓰지 않는다)");
        return Ok(0);
    };
    let decl = decl_value(&base);
    let fields = read_declaration(&base);
    if !assigned_cells(&fields, None).iter().any(|c| *c == cell) {
        return refuse(format!("셀 {cell:?} 은 {camp} 의 배정(assignments)에 없다"));
    }
    if op == "blocked" {
        return crate::campaign_cell_flow::op_blocked(&base, &decl, &cell, io);
    }
    if op != "show" {
        crate::campaign_write::guard_identity_write(ctx, &base, true)?;
    }
    if op == "heartbeat" {
        return crate::campaign_cell_flow::op_heartbeat(ctx, &base, &decl, &cell, args, io, &append_jsonl);
    }
    let (_, id) = folded(&base, &cell)?;
    let path = ledger_path(&base, &cell);
    let utc = || need(args, "--utc", &format!("--identity-op {op}"));
    let rel = ctx.rel(&path);
    match op.as_str() {
        "show" => {
            say_json(io, &id.to_json());
            Ok(0)
        }
        "dispatch" => {
            let kind = need(args, "--dispatch-kind", "--identity-op dispatch")?;
            if !CALLER_DISPATCH_KINDS.contains(&kind.as_str()) {
                return refuse(format!(
                    "--dispatch-kind {kind:?} 는 {CALLER_DISPATCH_KINDS:?} 밖이다(resume·migration 은 자기 연산이 올린다)"
                ));
            }
            // A hand-off to a cell on the downstream path of an open harness deficit is refused (plan_26120919 D6).
            crate::campaign_cell_flow::refuse_if_blocked(&base, &decl, &cell)?;
            let utc = utc()?;
            let entry = json!({"event": "dispatch", "identity_v": IDENTITY_V, "cell_id": cell, "dispatch_kind": kind,
                "attempt": id.attempt, "dispatch": id.dispatch + 1, "utc": utc, "writer": "campaign_init"});
            append_jsonl(&path, &entry)?;
            io.say(&format!("[campaign_init] identity {cell} attempt={} dispatch={} ({kind}) → {rel}", id.attempt, id.dispatch + 1));
            Ok(0)
        }
        "receipt" => op_receipt(ctx, &base, &decl, &cell, &id, args, io, &path),
        "result" => {
            let key = need(args, "--receipt-key", "--identity-op result")?;
            let result = need(args, "--result", "--identity-op result")?;
            if result != "PASS" && result != "FAIL" {
                return refuse(format!("--result {result:?} 는 PASS|FAIL 밖이다"));
            }
            let class = args.get("--failure-class").filter(|c| !c.is_empty()).map(str::to_string);
            if result == "FAIL" && class.is_none() {
                return refuse("FAIL 결과에는 --failure-class 가 필수다(지문은 직전 결과 클래스를 든다)");
            }
            let source = need(args, "--source", "--identity-op result")?;
            let Some(receipt) = id.receipts.iter().rev().find(|r| s(r, "receipt_key").as_deref() == Some(&key)) else {
                return refuse(format!("영수증 {key} 가 이 셀 원장에 없다 — 결과는 기록된 입력에만 붙는다"));
            };
            let model = s(receipt, "model").unwrap_or_default();
            let entry = json!({"event": "result", "identity_v": IDENTITY_V, "cell_id": cell, "model": model, "receipt_key": key,
                "result": result, "failure_class": class, "source": source, "attempt": id.attempt, "dispatch": id.dispatch,
                "utc": utc()?});
            append_jsonl(&path, &entry)?;
            io.say(&format!("[campaign_init] identity {cell} result {result} ({model}) → {rel}"));
            Ok(0)
        }
        "report" => {
            let attempt = need(args, "--attempt", "--identity-op report")?;
            let dispatch = need(args, "--dispatch", "--identity-op report")?;
            let (Ok(a), Ok(d)) = (attempt.trim().parse::<u64>(), dispatch.trim().parse::<u64>()) else {
                return refuse("--attempt·--dispatch 는 음 아닌 정수다");
            };
            let report_path = need(args, "--path", "--identity-op report")?;
            let status = ReportStatus::of((a, d), id.current());
            let entry = json!({"event": "report", "identity_v": IDENTITY_V, "cell_id": cell, "report_status": status.as_str(),
                "attempt": a, "dispatch": d, "current_attempt": id.attempt, "current_dispatch": id.dispatch,
                "model": args.get("--model"), "path": report_path, "utc": utc()?});
            append_jsonl(&path, &entry)?;
            io.say(&format!(
                "[campaign_init] identity {cell} report_status={} report=({a},{d}) current=({},{}) → {rel}",
                status.as_str(),
                id.attempt,
                id.dispatch
            ));
            Ok(0)
        }
        "reject-axis" => {
            let model = need(args, "--model", "--identity-op reject-axis")?;
            let axis = need(args, "--axis", "--identity-op reject-axis")?;
            let direction = need(args, "--direction", "--identity-op reject-axis")?;
            if direction != "up" && direction != "down" {
                return refuse(format!("--direction {direction:?} 는 up|down 밖이다"));
            }
            let reason = need(args, "--reason", "--identity-op reject-axis")?;
            if !RECEIPT_KNOBS.fields.contains(&axis.as_str()) {
                return refuse(format!("축 {axis:?} 는 knob 튜플 {:?} 밖이다", RECEIPT_KNOBS.fields));
            }
            if id.rejected_axes.iter().any(|r| {
                s(r, "model").as_deref() == Some(&model)
                    && s(r, "axis").as_deref() == Some(&axis)
                    && s(r, "direction").as_deref() == Some(&direction)
            }) {
                io.say(&format!("[campaign_init] identity {cell} {model} {axis}/{direction} 는 이미 기각돼 있다(멱등)"));
                return Ok(0);
            }
            let partial = partial_of(&id, &model, &axis)?;
            let entry = json!({"event": "axis_rejected", "identity_v": IDENTITY_V, "cell_id": cell, "model": model, "axis": axis,
                "direction": direction, "partial_fingerprint": partial, "reason": reason, "attempt": id.attempt,
                "dispatch": id.dispatch, "utc": utc()?});
            append_jsonl(&path, &entry)?;
            io.say(&format!("[campaign_init] identity {cell} rejected_axes += {model} {axis}/{direction} → {rel}"));
            Ok(0)
        }
        "checkpoint" => {
            let reason = need(args, "--stop-reason", "--identity-op checkpoint")?;
            let Some(stop) = StopReason::parse(&reason) else {
                return refuse(format!(
                    "--stop-reason {reason:?} 는 정지 사유 어휘 밖이다 ({:?})",
                    StopReason::ALL.map(StopReason::as_str)
                ));
            };
            if id.checkpoint.is_some() {
                return refuse("이미 열린 체크포인트가 있다 — 재개(--identity-op resume, 사람 승인) 전에 새 정지를 겹쳐 쓰지 않는다");
            }
            let source = need(args, "--source", "--identity-op checkpoint")?;
            let best = match args.get("--best-so-far").filter(|p| !p.is_empty()) {
                Some(p) => {
                    let text = std::fs::read_to_string(ctx.root.join(p))
                        .map_err(|e| Stop::Refuse(format!("--best-so-far {p}: {e}")))?;
                    let v: Value = serde_json::from_str(&text)
                        .map_err(|e| Stop::Refuse(format!("--best-so-far {p} 는 JSON 이 아니다: {e}")))?;
                    json!({"value": v, "path": p, "provenance": source})
                }
                None => Value::Null,
            };
            let entry = json!({"event": "checkpoint", "identity_v": IDENTITY_V, "cell_id": cell, "model": args.get("--model"),
                "stop_reason": stop.as_str(), "best_so_far": best, "source": source, "resumable": true,
                "attempt": id.attempt, "dispatch": id.dispatch, "utc": utc()?});
            append_jsonl(&path, &entry)?;
            io.say(&format!("[campaign_init] identity {cell} checkpoint {} (재개 = 사람 승인 → 새 attempt) → {rel}", stop.as_str()));
            Ok(0)
        }
        "resume" => {
            if id.checkpoint.is_none() {
                return refuse("열린 체크포인트가 없다 — 재개할 정지가 없다");
            }
            let approved = need(args, "--approved-by", "--identity-op resume")?;
            let mut released = Vec::new();
            if let Some(axis) = args.get("--axis").filter(|a| !a.is_empty()) {
                let direction = need(args, "--direction", "--axis 해제")?;
                let model = need(args, "--model", "--axis 해제")?;
                released.push(json!({"model": model, "axis": axis, "direction": direction}));
            }
            let entry = json!({"event": "resume", "identity_v": IDENTITY_V, "cell_id": cell, "approved_by": approved,
                "released_axes": released, "attempt": id.attempt + 1, "dispatch": id.dispatch + 1, "dispatch_kind": "resume",
                "utc": utc()?});
            append_jsonl(&path, &entry)?;
            io.say(&format!(
                "[campaign_init] identity {cell} resume attempt={} dispatch={} → {rel}",
                id.attempt + 1,
                id.dispatch + 1
            ));
            Ok(0)
        }
        "invalidate" => {
            let key = need(args, "--receipt-key", "--identity-op invalidate")?;
            let declared = need(args, "--declared-input", "--identity-op invalidate")?;
            if !declared.contains('=') {
                return refuse("--declared-input 은 K=V 다(빠진 입력을 선언해야 무효화가 성립한다)");
            }
            let reason = need(args, "--reason", "--identity-op invalidate")?;
            if !id.receipts.iter().any(|r| s(r, "receipt_key").as_deref() == Some(&key)) {
                return refuse(format!("영수증 {key} 가 이 셀 원장에 없다"));
            }
            if id.invalidated.contains(&key) {
                io.say(&format!("[campaign_init] identity {cell} {key} 는 이미 무효화돼 있다(멱등)"));
                return Ok(0);
            }
            let entry = json!({"event": "invalidate", "identity_v": IDENTITY_V, "cell_id": cell, "receipt_key": key,
                "declared_input": declared, "reason": reason, "utc": utc()?});
            append_jsonl(&path, &entry)?;
            io.say(&format!("[campaign_init] identity {cell} invalidate {key} → {rel}"));
            Ok(0)
        }
        _ => unreachable!("closed list checked above"),
    }
}

fn partial_of(id: &Identity, model: &str, axis: &str) -> R<Value> {
    let Some(receipt) = id.latest_receipt(model) else {
        return refuse(format!("모델 {model:?} 의 영수증이 없다 — 기각할 입력이 없다"));
    };
    let key = s(receipt, "receipt_key").unwrap_or_default();
    let class = id
        .results_for(&key)
        .last()
        .and_then(|r| s(r, "failure_class"));
    let mut values = Map::new();
    for pair in receipt.get("knobs").and_then(Value::as_array).into_iter().flatten() {
        if let (Some(n), Some(v)) = (pair.get(0).and_then(Value::as_str), pair.get(1)) {
            values.insert(n.to_string(), v.clone());
        }
    }
    let fp = fingerprint::partial_fingerprint(&RECEIPT_KNOBS, &values, class.as_deref(), &[axis])
        .map_err(|e| Stop::Refuse(e.to_string()))?;
    Ok(json!(fp.digest))
}

#[allow(clippy::too_many_arguments)]
fn op_receipt(
    ctx: &Ctx,
    base: &Path,
    decl: &Value,
    cell: &str,
    id: &Identity,
    args: &Args,
    io: &mut Sinks<'_>,
    path: &Path,
) -> R<i32> {
    let checkout = CheckoutEnv { root: &ctx.root };
    let serve = args.get("--receipt-serve").filter(|v| !v.is_empty());
    let mut inputs: Value = match (serve, args.get("--receipt-inputs").filter(|v| !v.is_empty())) {
        (Some(_), Some(_)) => return refuse("--receipt-serve 와 --receipt-inputs 는 함께 쓰지 않는다(입력은 한 자리에서 온다)"),
        (Some(yaml), None) => {
            let harness: Vec<String> = args.all("--receipt-harness").to_vec();
            serve_inputs(&checkout, yaml, &harness)?
        }
        (None, Some(inputs_path)) => {
            let text = std::fs::read_to_string(ctx.root.join(inputs_path))
                .map_err(|e| Stop::Refuse(format!("--receipt-inputs {inputs_path}: {e}")))?;
            serde_json::from_str(&text)
                .map_err(|e| Stop::Refuse(format!("--receipt-inputs {inputs_path} 는 JSON 이 아니다: {e}")))?
        }
        (None, None) => return refuse("--identity-op receipt 에는 --receipt-inputs 또는 --receipt-serve 가 필수다"),
    };
    if inputs.get("node").is_none() {
        // The node of the cell is the declaration's (a sub cell's identity is issued by the main).
        if let Some(node) = crate::campaign_write::node_of_cell_pub(base, cell) {
            inputs["node"] = json!(node);
        }
    }
    let utc = need(args, "--utc", "--identity-op receipt")?;
    let blocks = read_block_sizes(base)?;
    let receipt = derive_receipt(&checkout, decl, cell, id, &blocks, &inputs)?;
    match judge_receipt(id, &receipt) {
        ReceiptJudgement::SameInputFail { failed } => refuse(format!(
            "같은 입력 FAIL 재실행 거절 — 영수증 {} 가 이미 FAIL({}) 했다. 해제 = 빠진 입력 선언 + --identity-op invalidate, 또는 사람 승인 재개(--identity-op resume --approved-by)",
            receipt.key,
            s(&failed, "failure_class").unwrap_or_default()
        )),
        ReceiptJudgement::Record { attempt, reuse } => {
            if let Some(b) = &receipt.froze {
                append_jsonl(
                    &base.join(BLOCK_SIZES_NAME),
                    &json!({"model": b.model, "image_digest": b.image_digest, "bytes_per_block": b.bytes_per_block,
                        "provenance": b.provenance, "utc": utc}),
                )?;
            }
            let entry = json!({
                "event": "receipt", "identity_v": IDENTITY_V, "cell_id": cell, "model": receipt.model,
                "receipt_key": receipt.key, "reusable": receipt.reusable, "null_axes": receipt.null_axes,
                "knobs": receipt.axes.iter().find(|(n, _)| n == "knobs").map(|(_, v)| v.clone()).unwrap_or(Value::Null),
                "knobs_digest": receipt.knobs_digest, "kv_cache_memory_bytes": receipt.kv_cache_memory_bytes,
                "kv_cache_memory_bytes_source": "receipt-input",
                "key_axes": Value::Object(receipt.axes.iter().cloned().collect()),
                "attempt": attempt, "dispatch": id.dispatch, "utc": utc,
            });
            append_jsonl(path, &entry)?;
            say_json(
                io,
                &json!({"cell_id": cell, "model": receipt.model, "receipt_key": receipt.key, "reusable": receipt.reusable,
                    "null_axes": receipt.null_axes, "attempt": attempt, "dispatch": id.dispatch,
                    "reuse": reuse.map(|r| json!({"receipt_key": r.get("receipt_key"), "attempt": r.get("attempt"),
                        "dispatch": r.get("dispatch"), "source": r.get("source")}))}),
            );
            Ok(0)
        }
    }
}

// ── migration ───────────────────────────────────────────────────────────────────────────────

/// `--migrate`: seed the identity of every assigned cell of an existing campaign (one `migration` dispatch each) and mark
/// it in the journey. Nothing existing is rewritten: the journey after is the journey before plus one line.
pub fn op_migrate(ctx: &Ctx, args: &Args, io: &mut Sinks<'_>) -> R<i32> {
    let Some((base, camp)) = crate::campaign_write::writer_target_pub(ctx, args.get("--campaign-id"))? else {
        return refuse("활성 캠페인이 없다(_bootstrap) — 이관할 인스턴스가 없다");
    };
    crate::campaign_write::guard_identity_write(ctx, &base, false)?;
    let utc = need(args, "--utc", "--migrate")?;
    let journey = read_journey(&base);
    let already = journey.iter().any(|e| {
        crate::campaign_write::record_kind(e).as_deref() == Some(MIGRATION_JOURNEY_KIND)
    });
    if already {
        io.say(&format!("[campaign_init] {camp} 은 이미 identity 이관됨(멱등 no-op)"));
        return Ok(0);
    }
    let fields = read_declaration(&base);
    let cells = assigned_cells(&fields, None);
    let mut plan = Vec::new();
    for cell in &cells {
        let (_, id) = folded(&base, cell)?;
        plan.push((cell.clone(), id));
    }
    let apply = args.on("--apply");
    let mut summary = Map::new();
    for (cell, id) in &plan {
        let next = if id.migrated { id.dispatch } else { id.dispatch + 1 };
        summary.insert(cell.clone(), json!({"attempt": id.attempt, "dispatch": next}));
        if !apply {
            io.say(&format!("[campaign_init] DRY-RUN {cell}: dispatch {} → {next} (migration)", id.dispatch));
            continue;
        }
        if !id.migrated {
            append_jsonl(
                &ledger_path(&base, cell),
                &json!({"event": "dispatch", "identity_v": IDENTITY_V, "cell_id": cell, "dispatch_kind": "migration",
                    "attempt": id.attempt, "dispatch": next, "utc": utc, "writer": "campaign_init"}),
            )?;
        }
    }
    if !apply {
        io.say("[campaign_init] DRY-RUN — --apply 로 적용한다(원장 append 만 · 기존 줄 불변)");
        return Ok(0);
    }
    let event = json!({"kind": MIGRATION_JOURNEY_KIND, "identity_v": IDENTITY_V, "cells": Value::Object(summary), "utc": utc,
        "writer": "campaign_init"});
    let record = crate::campaign_write::record_from_value(&event)?;
    append_journey(&base, &record)?;
    io.say(&format!(
        "[campaign_init] APPLIED identity 이관 {camp}: 셀 {} 개 dispatch +1 · journey += {MIGRATION_JOURNEY_KIND}",
        plan.len()
    ));
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FakeEnv {
        files: Vec<(&'static str, &'static str)>,
        oids: Vec<(&'static str, &'static str)>,
        texts: Vec<(&'static str, &'static str)>,
    }

    impl ReceiptEnv for FakeEnv {
        fn file_digest(&self, rel: &str) -> Option<String> {
            self.files.iter().find(|(p, _)| *p == rel).map(|(_, d)| d.to_string())
        }
        fn committed_oid(&self, rel: &str) -> Option<String> {
            self.oids.iter().find(|(p, _)| *p == rel).map(|(_, d)| d.to_string())
        }
        fn read_text(&self, rel: &str) -> Option<String> {
            self.texts.iter().find(|(p, _)| *p == rel).map(|(_, t)| t.to_string())
        }
        fn image_digest(&self, tag: &str) -> Option<String> {
            (tag == "img:1").then(|| "sha256:img".to_string())
        }
    }

    fn env() -> FakeEnv {
        FakeEnv {
            files: vec![("e.env", "sha256:e"), ("s.yaml", "sha256:y")],
            oids: vec![("h/a.rs", "oid-a")],
            texts: vec![],
        }
    }

    fn inputs(model: &str, node: &str, clamp: u64) -> Value {
        json!({"model": model, "node": node,
            "knobs": {"quantization": "fp8", "max_num_seqs": 4, "kv_cache_memory_bytes": clamp, "decode_tps": 40.1, "trial": 7},
            "served_files": {"env": "e.env", "yaml": "s.yaml", "runtime_patch": null},
            "image_digest": "sha256:img", "harness_paths": ["h/a.rs"],
            "bytes_per_block": 1000, "bytes_per_block_source": "measured:log"})
    }

    fn decl() -> Value {
        json!({"assignments": {"main": [{"cell": "c1"}, {"cell": "cc"}]}})
    }

    fn record(events: &mut Vec<Value>, id: &Identity, r: &Receipt) -> u64 {
        let ReceiptJudgement::Record { attempt, .. } = judge_receipt(id, r) else { panic!("refused") };
        events.push(json!({"event": "receipt", "model": r.model, "receipt_key": r.key, "knobs_digest": r.knobs_digest,
            "kv_cache_memory_bytes": r.kv_cache_memory_bytes, "attempt": attempt, "dispatch": id.dispatch,
            "knobs": r.axes.iter().find(|(n, _)| n == "knobs").unwrap().1}));
        attempt
    }

    #[test]
    fn clamp_jitter_inside_a_block_and_measured_values_keep_the_key() {
        let id = Identity::default();
        let a = derive_receipt(&env(), &decl(), "c1", &id, &[], &inputs("m", "main", 10_100)).unwrap();
        let b = derive_receipt(&env(), &decl(), "c1", &id, &[], &inputs("m", "main", 10_900)).unwrap();
        assert_eq!(a.key, b.key);
        assert!(a.reusable, "{:?}", a.null_axes);
        let c = derive_receipt(&env(), &decl(), "c1", &id, &[], &inputs("m", "main", 11_000)).unwrap();
        assert_ne!(a.key, c.key, "one more block is another decision");
        let other_node = derive_receipt(&env(), &decl(), "c1", &id, &[], &inputs("m", "sub", 10_100)).unwrap();
        assert_ne!(a.key, other_node.key, "the node is in the key: PASS reuse never crosses nodes");
    }

    #[test]
    fn the_frozen_block_size_wins_over_a_later_offer() {
        let id = Identity::default();
        let frozen = vec![BlockSize::new("m", "sha256:img", 2000, "measured:first").unwrap()];
        let r = derive_receipt(&env(), &decl(), "c1", &id, &frozen, &inputs("m", "main", 10_100)).unwrap();
        assert!(r.froze.is_none());
        let knobs = r.axes.iter().find(|(n, _)| n == "knobs").unwrap().1.to_string();
        assert!(knobs.contains("[\"kv_blocks\",5]"), "{knobs}");
        let fresh = derive_receipt(&env(), &decl(), "c1", &id, &[], &inputs("m", "main", 10_100)).unwrap();
        assert_eq!(fresh.froze.unwrap().bytes_per_block, 1000);
    }

    #[test]
    fn null_or_uncommitted_axes_make_the_receipt_not_reusable() {
        let id = Identity::default();
        let mut i = inputs("m", "main", 10_100);
        i["harness_paths"] = json!(["h/a.rs", "h/dirty.rs"]);
        let r = derive_receipt(&env(), &decl(), "c1", &id, &[], &i).unwrap();
        assert!(!r.reusable);
        assert_eq!(r.null_axes, vec!["harness_oid.h/dirty.rs"]);
        let mut i = inputs("m", "main", 10_100);
        i.as_object_mut().unwrap().remove("bytes_per_block");
        let r = derive_receipt(&env(), &decl(), "c1", &id, &[], &i).unwrap();
        assert_eq!(r.null_axes, vec!["knobs.kv_blocks"]);
        let mut i = inputs("m", "main", 10_100);
        i["image_digest"] = Value::Null;
        i["served_files"]["yaml"] = json!("missing.yaml");
        let r = derive_receipt(&env(), &decl(), "c1", &id, &[], &i).unwrap();
        assert!(r.null_axes.contains(&"yaml_digest".to_string()) && r.null_axes.contains(&"image_digest".to_string()));
        // A non-reusable FAIL never refuses (it is not provably the same input).
        let mut events = Vec::new();
        record(&mut events, &id, &r);
        events.push(json!({"event": "result", "receipt_key": r.key, "result": "FAIL", "failure_class": "vram_oom"}));
        let id = fold(&events).unwrap();
        assert!(matches!(judge_receipt(&id, &r), ReceiptJudgement::Record { .. }));
    }

    #[test]
    fn same_input_fail_is_refused_until_invalidated_or_resumed() {
        let id0 = Identity::default();
        let r = derive_receipt(&env(), &decl(), "c1", &id0, &[], &inputs("m", "main", 10_100)).unwrap();
        let mut events = vec![json!({"event": "dispatch", "dispatch": 1, "dispatch_kind": "initial"})];
        let id = fold(&events).unwrap();
        assert_eq!(record(&mut events, &id, &r), 1);
        events.push(json!({"event": "result", "receipt_key": r.key, "result": "FAIL", "failure_class": "vram_oom"}));
        let id = fold(&events).unwrap();
        assert!(matches!(judge_receipt(&id, &r), ReceiptJudgement::SameInputFail { .. }));
        // The failure class is not in the key: a different class cannot unlock it.
        // Declaring the missing input gives a new key (no refusal) and the old key is invalidated.
        let mut declared = inputs("m", "main", 10_100);
        declared["declared_inputs"] = json!({"VLLM_X": "1"});
        let r2 = derive_receipt(&env(), &decl(), "c1", &id, &[], &declared).unwrap();
        assert_ne!(r2.key, r.key);
        assert_eq!(judge_receipt(&id, &r2), ReceiptJudgement::Record { attempt: 2, reuse: None }, "new input = new attempt");
        let mut inv = events.clone();
        inv.push(json!({"event": "invalidate", "receipt_key": r.key, "declared_input": "VLLM_X=1"}));
        let id_inv = fold(&inv).unwrap();
        assert!(matches!(judge_receipt(&id_inv, &r), ReceiptJudgement::Record { .. }));
        // A person resuming a checkpoint allows the deliberate rerun, as a new attempt.
        let mut res = events.clone();
        res.push(json!({"event": "checkpoint", "stop_reason": StopReason::FingerprintRecurrence.as_str()}));
        res.push(json!({"event": "resume", "attempt": 2, "dispatch": 2, "approved_by": "user"}));
        let id_res = fold(&res).unwrap();
        assert_eq!(id_res.current(), (2, 2));
        assert!(id_res.checkpoint.is_none());
        assert!(matches!(judge_receipt(&id_res, &r), ReceiptJudgement::Record { attempt: 2, .. }));
    }

    fn serve_env() -> FakeEnv {
        FakeEnv {
            files: vec![("o/envs/.env.m1", "sha256:e"), ("o/configs/m1.yaml", "sha256:y")],
            oids: vec![("h/up.sh", "oid-up")],
            texts: vec![
                (
                    "o/configs/m1.yaml",
                    "# comment\nmodel: /app/models/x\ngpu-memory-utilization: 0.9\nmax-model-len: 131072\nkv-cache-memory-bytes: 3475753600\nquantization: mxfp4\nattention-backend: TRITON_ATTN # note\n  nested: 1\n",
                ),
                ("o/envs/.env.m1", "IMAGE_TAG=img:1\nVARIANT=v-fork\n"),
            ],
        }
    }

    #[test]
    fn the_serve_triplet_is_read_into_the_same_receipt_tuple_and_a_same_input_fail_refuses_the_launch() {
        let env = serve_env();
        let inputs = serve_inputs(&env, "o/configs/m1.yaml", &["h/up.sh".to_string()]).unwrap();
        assert_eq!(inputs["model"], "m1");
        assert_eq!(inputs["knobs"]["max_model_len"], 131072);
        assert_eq!(inputs["knobs"]["gpu_memory_utilization"], 0.9);
        assert_eq!(inputs["knobs"]["attention_backend"], "TRITON_ATTN");
        assert_eq!(inputs["knobs"]["variant"], "v-fork");
        assert!(inputs["knobs"]["tool_call_parser"].is_null() && inputs["knobs"].get("nested").is_none());
        assert_eq!(inputs["declared_inputs"]["kv_cache_memory_bytes"], "3475753600");
        assert_eq!(inputs["image_digest"], "sha256:img");
        assert!(inputs["served_files"]["runtime_patch"].is_null(), "no patch file = declared none");
        let mut i = inputs.clone();
        i["node"] = json!("main");
        let id0 = Identity::default();
        let r = derive_receipt(&env, &decl(), "c1", &id0, &[], &i).unwrap();
        assert!(r.reusable, "{:?}", r.null_axes);
        assert_eq!(r.kv_cache_memory_bytes, Some(3475753600), "the record still names the loaded clamp");
        let again = derive_receipt(&env, &decl(), "c1", &id0, &[], &i).unwrap();
        assert_eq!(r.key, again.key, "the same files give the same key");
        let mut events = Vec::new();
        record(&mut events, &id0, &r);
        events.push(json!({"event": "result", "receipt_key": r.key, "result": "FAIL", "failure_class": "cuda_unsupported_ptx_toolchain"}));
        let id = fold(&events).unwrap();
        assert!(matches!(judge_receipt(&id, &again), ReceiptJudgement::SameInputFail { .. }));
        // An absent image (not pulled) is a null axis: the launch is not provably the same input and is never refused.
        let mut gone = serve_env();
        gone.texts[1] = ("o/envs/.env.m1", "IMAGE_TAG=img:2\n");
        let r = derive_receipt(&gone, &decl(), "c1", &id0, &[], &serve_inputs(&gone, "o/configs/m1.yaml", &[]).unwrap()).unwrap();
        assert!(!r.reusable && r.null_axes.contains(&"image_digest".to_string()), "{:?}", r.null_axes);
        assert!(serve_inputs(&env, "o/m1.yaml", &[]).is_err(), "only a configs/ serve yaml");
    }

    #[test]
    fn same_input_pass_is_reported_reusable() {
        let id0 = Identity::default();
        let r = derive_receipt(&env(), &decl(), "c1", &id0, &[], &inputs("m", "main", 10_100)).unwrap();
        let mut events = Vec::new();
        record(&mut events, &id0, &r);
        events.push(json!({"event": "result", "receipt_key": r.key, "result": "PASS", "source": "health"}));
        let id = fold(&events).unwrap();
        let ReceiptJudgement::Record { attempt, reuse } = judge_receipt(&id, &r) else { panic!() };
        assert_eq!(attempt, 1, "same input = same attempt");
        assert_eq!(reuse.unwrap()["source"], "health");
    }

    #[test]
    fn attempt_grows_only_with_the_input_and_dispatch_with_every_handoff() {
        let id0 = Identity::default();
        let mut events = vec![json!({"event": "dispatch", "dispatch": 1, "dispatch_kind": "initial"})];
        let r1 = derive_receipt(&env(), &decl(), "c1", &id0, &[], &inputs("m", "main", 10_100)).unwrap();
        let id = fold(&events).unwrap();
        record(&mut events, &id, &r1);
        events.push(json!({"event": "dispatch", "dispatch": 2, "dispatch_kind": "rotation"}));
        let id = fold(&events).unwrap();
        assert_eq!(id.current(), (1, 2), "a rotation is a hand-off, not a new input");
        assert_eq!(record(&mut events, &id, &r1), 1);
        let r2 = derive_receipt(&env(), &decl(), "c1", &id, &[], &inputs("m", "main", 20_100)).unwrap();
        let id = fold(&events).unwrap();
        assert_eq!(record(&mut events, &id, &r2), 2);
        assert_eq!(fold(&events).unwrap().current(), (2, 2));
        let mut broken = events.clone();
        broken.push(json!({"event": "dispatch", "dispatch": 5}));
        assert!(fold(&broken).is_err(), "a number that skips is a broken ledger");
    }

    #[test]
    fn reports_with_another_identity_are_stale() {
        let events = vec![
            json!({"event": "dispatch", "dispatch": 1}),
            json!({"event": "report", "report_status": ReportStatus::of((0, 1), (0, 1)).as_str(), "path": "a"}),
            json!({"event": "dispatch", "dispatch": 2}),
            json!({"event": "report", "report_status": ReportStatus::of((0, 1), (0, 2)).as_str(), "path": "b"}),
        ];
        let id = fold(&events).unwrap();
        assert_eq!(id.accepted_reports.len(), 1);
        assert_eq!(id.stale_reports.len(), 1);
        assert_eq!(id.stale_reports[0]["path"], "b");
    }

    fn concurrent_decl() -> Value {
        json!({"assignments": {"main": [{"cell": "cc"}]},
            "concurrent_cells": {"cc": {"node_budget_mib": 100, "node_budget_source": "manifest",
                "host_overhead_mib_per_model": 10, "host_overhead_source": "declared:test",
                "models": [{"model": "a", "weights_mib": 10, "weights_source": "formula:config", "kv_declared_mib": 20},
                           {"model": "b", "weights_mib": 20, "weights_source": "measured:log", "kv_declared_mib": 20}]}}})
    }

    #[test]
    fn concurrent_cell_keys_name_the_co_resident_models() {
        let d = concurrent_decl();
        assert!(concurrent_cell_reasons(&d).is_empty(), "{:?}", concurrent_cell_reasons(&d));
        let id0 = Identity::default();
        let ra = derive_receipt(&env(), &d, "cc", &id0, &[], &inputs("a", "main", 10_100)).unwrap();
        assert!(!ra.reusable, "b has no receipt yet");
        assert_eq!(ra.null_axes, vec!["co_resident.b"]);
        let mut events = Vec::new();
        assert_eq!(record(&mut events, &id0, &ra), 1);
        let id = fold(&events).unwrap();
        let rb = derive_receipt(&env(), &d, "cc", &id, &[], &inputs("b", "main", 10_100)).unwrap();
        assert!(rb.reusable, "{:?}", rb.null_axes);
        assert_eq!(record(&mut events, &id, &rb), 1, "co-launched models are one attempt");
        // b's clamp moves: a's key moves with it (co-resident clamp bytes are in a's key).
        let id = fold(&events).unwrap();
        let ra_again = derive_receipt(&env(), &d, "cc", &id, &[], &inputs("a", "main", 10_100)).unwrap();
        let mut moved = events.clone();
        let rb2 = derive_receipt(&env(), &d, "cc", &id, &[], &inputs("b", "main", 30_100)).unwrap();
        record(&mut moved, &id, &rb2);
        let id2 = fold(&moved).unwrap();
        let ra_after = derive_receipt(&env(), &d, "cc", &id2, &[], &inputs("a", "main", 10_100)).unwrap();
        assert_ne!(ra_again.key, ra_after.key);
        assert!(derive_receipt(&env(), &d, "cc", &id, &[], &inputs("z", "main", 1)).is_err(), "an undeclared model");
    }

    #[test]
    fn a_split_over_the_node_budget_is_refused() {
        let mut d = concurrent_decl();
        d["concurrent_cells"]["cc"]["models"][1]["kv_declared_mib"] = json!(40);
        d["concurrent_cells"]["cc"]["models"][0]["weights_source"] = json!("plan");
        let reasons = concurrent_cell_reasons(&d);
        // (10+20+10) + (20+40+10) = 110 > 100: the split is derived, not declared.
        assert!(reasons.iter().any(|r| r.contains("110 MiB") && r.contains("vram_infeasible")), "{reasons:?}");
        assert!(reasons.iter().any(|r| r.contains("weights_source")));
        let mut retired = concurrent_decl();
        retired["concurrent_cells"]["cc"]["models"][0]["vram_split_mib"] = json!(40);
        assert!(concurrent_cell_reasons(&retired).iter().any(|r| r.contains("은퇴")));
        let mut half = concurrent_decl();
        half["concurrent_cells"]["cc"].as_object_mut().unwrap().remove("host_overhead_source");
        assert!(concurrent_cell_reasons(&half).iter().any(|r| r.contains("함께만")));
        let mut default_host = concurrent_decl();
        let e = default_host["concurrent_cells"]["cc"].as_object_mut().unwrap();
        e.remove("host_overhead_source");
        e.remove("host_overhead_mib_per_model");
        let cc = concurrent_cell(&default_host, "cc").unwrap();
        assert_eq!(cc.host_side_mib as i64, role_contract::serve_share::HOST_SIDE_MIB);
        assert_eq!(cc.total_mib(), 70 + 2 * cc.host_side_mib);
        let mut unassigned = concurrent_decl();
        unassigned["assignments"] = json!({"main": [{"cell": "other"}]});
        assert!(concurrent_cell_reasons(&unassigned).iter().any(|r| r.contains("배정")));
        assert!(concurrent_cell_reasons(&decl()).is_empty(), "single-model cells stay valid");
    }

    #[test]
    fn resume_releases_axes_and_opens_a_new_attempt() {
        let events = vec![
            json!({"event": "dispatch", "dispatch": 1}),
            json!({"event": "axis_rejected", "model": "m", "axis": "kv_blocks", "direction": "up"}),
            json!({"event": "axis_rejected", "model": "m", "axis": "max_num_seqs", "direction": "down"}),
            json!({"event": "checkpoint", "stop_reason": StopReason::AxesExhausted.as_str()}),
            json!({"event": "resume", "attempt": 1, "dispatch": 2,
                "released_axes": [{"model": "m", "axis": "kv_blocks", "direction": "up"}]}),
        ];
        let id = fold(&events).unwrap();
        assert_eq!(id.current(), (1, 2));
        assert_eq!(id.rejected_axes.len(), 1);
        assert_eq!(id.rejected_axes[0]["axis"], "max_num_seqs");
        let mut skipped = events[..4].to_vec();
        skipped.push(json!({"event": "resume", "attempt": 3, "dispatch": 2}));
        assert!(fold(&skipped).is_err());
    }
}
