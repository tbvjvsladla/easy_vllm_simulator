//! `manifest_contract.py` as a pure library: the terraforming-complete Flag gate (`evaluate_contract`), the manifest-derived tensor
//! parallelism (`manifest_tp`), the per-node `model_source` resolution (`effective_model_source`) and the branch-to-topology
//! helpers (`resolve_topology`, `branch_topology_conflict`). Callers supply native YAML or JSON values. Results retain the
//! owner's ordered dictionary, including arbitrary-size TP integers and non-string role keys.
//!
//! **What is reproduced.** The owner's operator semantics on values it does not control (a manifest is YAML): truthiness of
//! `man.get(k) or default`, `is not True` (so `1` and `"true"` are not the flag), coercion of booleans, finite numbers and
//! numeric text, `len(nodes)` and `enumerate(nodes)` on native YAML values, `%r` of
//! arbitrary values and the key order of the result dictionary. An exception the owner does not handle is returned as data
//! ([`Raised`]) with the owner frames below `main` that Python 3.12 prints for it; the command line builds the traceback text.
//!
//! The frozen CLI corpus comes from Python 3.12.3 with PyYAML 6.0.1. Native callers reach this gate after parsing; the C12 reader
//! rejects nonfinite numbers and handles YAML scalars according to its own profile. Traceback rows preserve the captured owner
//! locations, including rows for input shapes available in the legacy corpus.

use crate::{repr, truthy};
use agent_runtime_support::decimal::int_from_float;
use agent_runtime_support::decimal::{parse_integer, BigInt, MAX_INT_DIGITS};
use agent_runtime_support::repr_text::exact::{float_repr, repr_str};
use agent_runtime_support::serde_json::{Map, Value};
use std::borrow::Cow;

pub const EXIT_OK: i32 = 0;
pub const EXIT_USAGE: i32 = 2;
pub const EXIT_NO_MANIFEST: i32 = 3;
pub const EXIT_NO_FLAG: i32 = 4;
pub const EXIT_MISSING_FIELD: i32 = 5;
pub const EXIT_TOPOLOGY_MISMATCH: i32 = 6;

pub const VALID_MODES: [&str; 3] = ["managed", "ephemeral", "custom"];

/// The owner's canonical redirect text for a Flag that is not issued.
pub const REDIRECT_TEMPLATE: &str = "HW스캔이 덜 되어(Flag 미발행) HW 스펙(GPU·OS)을 알기 어려워, 모델의 정확한 서빙전략을 세우기 어렵습니다. terraforming_node 로 ① HW스캔 + ② 모델 다운로드 전략(관리 NAS 경로? 컨테이너 임시 다운로드(컨테이너 down 시 삭제)? 특정 경로 저장·마운트?)을 먼저 정합시다.";

const MODES_TEXT: &str = "managed|ephemeral|custom";

// ── the owner's own source lines that appear in a traceback ──────────────────────────────

/// One owner frame: line, function, the stripped source line and the sub-expression Python marks with carets (`""`: none).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OwnerFrame {
    pub line: u32,
    pub function: &'static str,
    pub code: &'static str,
    pub expr: &'static str,
}

const fn owner(
    line: u32,
    function: &'static str,
    code: &'static str,
    expr: &'static str,
) -> OwnerFrame {
    OwnerFrame {
        line,
        function,
        code,
        expr,
    }
}

const NEXT_CODE: &str = "_owner = next((w for w in _local_of if w and (tik == w or tik.startswith(w.rstrip(\"/\") + \"/\"))), None)";
const NEXT_EXPR: &str = "next((w for w in _local_of if w and (tik == w or tik.startswith(w.rstrip(\"/\") + \"/\"))), None)";

/// `man.get("topology")` while the result dictionary is built: the first use of a manifest that is not a mapping.
pub const MAN_GET: OwnerFrame = owner(
    132,
    "evaluate_contract",
    "\"topology\": man.get(\"topology\"),",
    "man.get",
);
pub const CALL_MANIFEST_TP: OwnerFrame = owner(
    142,
    "evaluate_contract",
    "res[\"manifest_tp\"] = manifest_tp(man, topology)",
    "manifest_tp(man, topology)",
);
pub const TP_STARTSWITH: OwnerFrame = owner(
    117,
    "manifest_tp",
    "if (topology or \"\").startswith(\"single\"):",
    "(topology or \"\").startswith(\"single\")",
);
pub const TP_INT: OwnerFrame = owner(112, "manifest_tp", "gpus = int(raw)", "int(raw)");
pub const TP_LEN: OwnerFrame = owner(
    121,
    "manifest_tp",
    "return max(1, len(nodes)) * gpus",
    "len(nodes)",
);
pub const TERRA_GET: OwnerFrame = owner(
    149,
    "evaluate_contract",
    "if terra.get(\"complete\") is not True:",
    "terra.get",
);
pub const ENUMERATE_NODES: OwnerFrame = owner(
    191,
    "evaluate_contract",
    "for idx, node in enumerate(res[\"nodes\"]):",
    "enumerate(res[\"nodes\"])",
);
/// The `next(...)` call in `evaluate_contract`; the generator frames below it are `<genexpr>` rows on the same line.
pub const NEXT_CALL: OwnerFrame = owner(228, "evaluate_contract", NEXT_CODE, NEXT_EXPR);
/// `tik.startswith` on a `tiktoken_host_path` that is not text (the attribute does not exist).
pub const GENEXPR_STARTSWITH_ATTR: OwnerFrame =
    owner(228, "<genexpr>", NEXT_CODE, "tik.startswith");
/// `w.rstrip` on a `work_dir` that is not text.
pub const GENEXPR_RSTRIP_ATTR: OwnerFrame = owner(228, "<genexpr>", NEXT_CODE, "w.rstrip");
pub const GENEXPR_RSTRIP_CALL: OwnerFrame = owner(228, "<genexpr>", NEXT_CODE, "w.rstrip(\"/\")");
pub const GENEXPR_STARTSWITH_CALL: OwnerFrame = owner(
    228,
    "<genexpr>",
    NEXT_CODE,
    "tik.startswith(w.rstrip(\"/\") + \"/\")",
);

/// The key expression of the `effective_model_source` dictionary comprehension (Python 3.12 inlines comprehensions, so there is
/// no `<dictcomp>` frame). The marked span of an unhashable key is the key-value text without its first character (the opening parenthesis),
/// as the captured original shows (extra-original X03/X04).
pub const EFFECTIVE_KEY: OwnerFrame = owner(
    237,
    "evaluate_contract",
    "(node.get(\"role\") or \"node%d\" % i): effective_model_source(node, ms)",
    "node.get(\"role\") or \"node%d\" % i): effective_model_source(node, ms)",
);

/// Every row above, for the source-binding check.
pub const OWNER_FRAMES: [&OwnerFrame; 12] = [
    &MAN_GET,
    &CALL_MANIFEST_TP,
    &TP_INT,
    &TP_LEN,
    &TERRA_GET,
    &ENUMERATE_NODES,
    &NEXT_CALL,
    &GENEXPR_STARTSWITH_ATTR,
    &GENEXPR_RSTRIP_ATTR,
    &GENEXPR_RSTRIP_CALL,
    &GENEXPR_STARTSWITH_CALL,
    &EFFECTIVE_KEY,
];

// ── results ─────────────────────────────────────────────────────────────────────────────

/// An exception the owner does not handle: its class, `str(exception)` and the owner frames below `main` (outermost first).
#[derive(Clone, Debug, PartialEq)]
pub struct Raised {
    pub class: &'static str,
    pub message: String,
    pub frames: Vec<OwnerFrame>,
    /// `AttributeError.name`, when the exception carries one.
    pub name: Option<String>,
    /// `AttributeError.obj`: where the object sits in the ARGUMENTS of the call (the in-process importer hands over its own object).
    pub obj: Option<Vec<Step>>,
}

/// One step of the way from a call's arguments to an object they hold.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    Arg(usize),
    Key(String),
    Index(usize),
}

fn at(failure: GateFailure, path: Vec<Step>) -> GateFailure {
    match failure {
        GateFailure::Raised(mut raised) => {
            raised.obj = Some(path);
            GateFailure::Raised(raised)
        }
        other => other,
    }
}

/// Why a gate evaluation produced no answer.
#[derive(Clone, Debug, PartialEq)]
pub enum GateFailure {
    Raised(Raised),
    /// A shape with no captured original: stated, never answered by guessing.
    Unsupported {
        boundary: &'static str,
        detail: String,
    },
}

fn raised(class: &'static str, message: String, frames: Vec<OwnerFrame>) -> GateFailure {
    GateFailure::Raised(Raised {
        class,
        message,
        frames,
        name: None,
        obj: None,
    })
}

fn no_attribute(type_name: &str, name: &str, frames: Vec<OwnerFrame>) -> GateFailure {
    match raised(
        "AttributeError",
        format!("'{type_name}' object has no attribute '{name}'"),
        frames,
    ) {
        GateFailure::Raised(mut raised) => {
            raised.name = Some(name.to_string());
            GateFailure::Raised(raised)
        }
        other => other,
    }
}

/// File readers apply the owner's `yaml.safe_load(...) or {}` before evaluating the gate.
pub fn manifest_or_empty(value: Value) -> Value {
    if truthy(&value) {
        value
    } else {
        Value::Object(Map::new())
    }
}

fn type_name(value: &Value) -> &'static str {
    match value {
        Value::Null => "NoneType",
        Value::Bool(_) => "bool",
        Value::Number(number) if number.is_f64() => "float",
        Value::Number(_) => "int",
        Value::String(_) => "str",
        Value::Array(_) => "list",
        Value::Object(_) => "dict",
    }
}

fn sized_len(value: &Value) -> Option<usize> {
    match value {
        Value::String(text) => Some(text.chars().count()),
        Value::Array(items) => Some(items.len()),
        Value::Object(map) => Some(map.len()),
        _ => None,
    }
}

// MODEL_ACQUISITION_TERNARY_GATE.C1 and the companion predicate match this expression.
#[rustfmt::skip]
fn valid_mode(value: &Value) -> bool {
    value.as_str().is_some_and(|text| VALID_MODES.contains(&text))
}

fn display(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        _ => repr(value),
    }
}

/// Enumerate only dictionary items, preserving their positions in the original sequence.
fn dict_members(value: &Value) -> Option<Vec<(usize, &Map<String, Value>)>> {
    match value {
        Value::Array(items) => Some(
            items
                .iter()
                .enumerate()
                .filter_map(|(index, item)| item.as_object().map(|node| (index, node)))
                .collect(),
        ),
        Value::String(_) | Value::Object(_) => Some(Vec::new()),
        _ => None,
    }
}

// ── branch helpers ──────────────────────────────────────────────────────────────────────

/// `_git_branch(repo)`: the stripped branch name of the checkout, `None` for every failure.
pub trait BranchProbe {
    fn branch(&mut self, repo: &[u8]) -> Option<String>;
}

/// `resolve_topology(repo, explicit)`: the explicit topology wins; otherwise the branch picks the lane.
pub fn resolve_topology(
    probe: &mut dyn BranchProbe,
    repo: &[u8],
    explicit: Option<&str>,
) -> Option<String> {
    if let Some(explicit) = explicit.filter(|text| !text.is_empty()) {
        return Some(explicit.to_string());
    }
    let branch = probe.branch(repo)?;
    if branch == "single-node" {
        Some("single".to_string())
    } else if branch == "multi-node" {
        Some("multi".to_string())
    } else {
        None
    }
}

/// `branch_topology_conflict(repo, explicit)`: the reason when an explicit topology disagrees with the branch's lane.
pub fn branch_topology_conflict(
    probe: &mut dyn BranchProbe,
    repo: &[u8],
    explicit: Option<&str>,
) -> Option<String> {
    let explicit = explicit.filter(|text| !text.is_empty())?;
    let derived = resolve_topology(probe, repo, None)?;
    if derived == explicit {
        return None;
    }
    Some(format!(
        "요청 topology={} 이 체크아웃 브랜치가 고르는 통로 {} 와 다르다 — 브랜치를 바꾸거나 요청을 바꿔라(자동 교정하지 않는다). 정본 술어: topology_parity.sh",
        repr_str(explicit),
        repr_str(&derived)
    ))
}

// ── effective_model_source / manifest_tp ────────────────────────────────────────────────

/// `effective_model_source(node, top_level_ms)`: the node's own source when it has a truthy one, else the top-level value.
pub fn effective_model_source<'a>(node: &'a Value, top_level: &'a Value) -> &'a Value {
    node.as_object()
        .map_or(top_level, |node| effective_source(node, top_level))
}

fn effective_source<'a>(node: &'a Map<String, Value>, top_level: &'a Value) -> &'a Value {
    node.get("model_source")
        .filter(|value| truthy(value))
        .unwrap_or(top_level)
}

/// Outcome of `manifest_tp`: the TP (a number or `None`), or the owner's `ValueError` text.
enum Tp {
    Value(Option<BigInt>),
    ValueError(String),
}

fn manifest_tp(
    raw: Option<&Value>,
    nodes: Option<&Value>,
    topology: &Value,
) -> Result<Tp, GateFailure> {
    // Keep the original int coercion and arbitrary-size multiplication at the numeric boundary.
    let raw = raw.unwrap_or(&Value::Null);
    let gpus = match raw {
        Value::Bool(flag) => Some(u8::from(*flag).into()),
        Value::Number(number) => {
            if let Some(value) = number.as_i64() {
                Some(value.into())
            } else if let Some(value) = number.as_u64() {
                Some(value.into())
            } else {
                number
                    .as_f64()
                    .map(int_from_float)
                    .transpose()
                    .map_err(|error| {
                        raised(error.class, error.message, vec![CALL_MANIFEST_TP, TP_INT])
                    })?
            }
        }
        Value::String(text) => parse_integer(text, MAX_INT_DIGITS),
        _ => None,
    };
    let gpus = match gpus {
        Some(number) if number > 0.into() => number,
        _ => {
            return Ok(Tp::ValueError(format!(
                "gpus_per_node 부재/비정수({}) — TP 는 HW 사실이지 기본값이 아니다",
                repr(raw)
            )))
        }
    };
    // `(topology or "").startswith("single")`: the topology is whatever the caller passed
    let single = if !truthy(topology) {
        false
    } else if let Some(topology) = topology.as_str() {
        topology.starts_with("single")
    } else {
        return Err(at(
            no_attribute(
                type_name(topology),
                "startswith",
                vec![CALL_MANIFEST_TP, TP_STARTSWITH],
            ),
            vec![Step::Arg(1)],
        ));
    };
    if single {
        return Ok(Tp::Value(Some(gpus)));
    }
    let Some(nodes) = nodes.filter(|value| truthy(value)) else {
        return Ok(Tp::Value(None));
    };
    let Some(count) = sized_len(nodes) else {
        return Err(raised(
            "TypeError",
            format!("object of type '{}' has no len()", type_name(nodes)),
            vec![CALL_MANIFEST_TP, TP_LEN],
        ));
    };
    Ok(Tp::Value(Some(gpus * count)))
}

/// `manifest_tp(man, topology)` for a caller that only needs the number: `Ok(Ok(tp))` (a number or `None`), `Ok(Err(text))` for the
/// owner's `ValueError`, `Err` for an exception the owner does not handle.
pub fn manifest_tp_value(
    man: &Value,
    topology: &str,
) -> Result<Result<Option<BigInt>, String>, GateFailure> {
    let topology = Value::String(topology.to_owned());
    manifest_tp(man.get("gpus_per_node"), man.get("nodes"), &topology).map(|tp| match tp {
        Tp::Value(value) => Ok(value),
        Tp::ValueError(text) => Err(text),
    })
}

// ── evaluate_contract ───────────────────────────────────────────────────────────────────

#[derive(Clone, Debug)]
pub struct ManifestEvaluation<'a> {
    manifest: Cow<'a, Value>,
    tp: Option<BigInt>,
    pub(crate) reason: String,
    pub(crate) exit_code: i32,
    ready: Option<ReadyManifest>,
}

pub type Evaluation = ManifestEvaluation<'static>;

#[derive(Clone, Debug)]
struct ReadyManifest {
    warnings: Vec<String>,
    sources: Vec<(ManifestKey, String)>,
}

/// The original scalar key is retained even when two numeric keys compare equal.
#[derive(Clone, Debug, PartialEq)]
pub enum ManifestKey {
    Text(String),
    Bool(bool),
    Int(BigInt),
    Float(f64),
}

impl ManifestKey {
    fn integer(&self) -> Option<Cow<'_, BigInt>> {
        match self {
            Self::Bool(value) => Some(Cow::Owned(u8::from(*value).into())),
            Self::Int(value) => Some(Cow::Borrowed(value)),
            Self::Float(value) if value.fract() == 0.0 => {
                int_from_float(*value).ok().map(Cow::Owned)
            }
            _ => None,
        }
    }

    fn same_key(&self, other: &Self) -> bool {
        self == other || matches!((self.integer(), other.integer()), (Some(a), Some(b)) if a == b)
    }

    pub fn json_name(&self) -> Cow<'_, str> {
        match self {
            Self::Text(text) => Cow::Borrowed(text),
            Self::Bool(value) => Cow::Borrowed(if *value { "true" } else { "false" }),
            Self::Int(value) => Cow::Owned(value.to_string()),
            Self::Float(value) => Cow::Owned(float_repr(*value)),
        }
    }
}

pub(crate) enum ReportField<'a> {
    Json(Cow<'a, Value>),
    Tp(&'a BigInt),
    Warnings(&'a [String]),
    Sources(&'a [(ManifestKey, String)]),
}

impl ManifestEvaluation<'_> {
    pub fn flag(&self) -> bool {
        self.ready.is_some()
    }

    pub fn exit_code(&self) -> i32 {
        self.exit_code
    }

    pub fn reason_text(&self) -> &str {
        &self.reason
    }

    /// Compatibility spelling for callers that still format code-point text.
    pub fn tp(&self) -> Option<&BigInt> {
        self.tp.as_ref()
    }

    pub fn warnings(&self) -> Option<&[String]> {
        self.ready.as_ref().map(|ready| ready.warnings.as_slice())
    }

    pub fn sources(&self) -> Option<&[(ManifestKey, String)]> {
        self.ready.as_ref().map(|ready| ready.sources.as_slice())
    }

    pub fn text(&self, key: &str) -> Option<String> {
        self.field(key)?.as_str().map(str::to_owned)
    }

    pub fn field(&self, key: &str) -> Option<Value> {
        match self.fields().find(|(name, _)| *name == key)?.1 {
            ReportField::Json(value) => Some(value.into_owned()),
            ReportField::Tp(number) => i64::try_from(number)
                .map(Value::from)
                .or_else(|_| u64::try_from(number).map(Value::from))
                .ok(),
            ReportField::Warnings(warnings) => Some(Value::Array(
                warnings.iter().cloned().map(Value::String).collect(),
            )),
            ReportField::Sources(sources) => {
                let fields: Option<Map<String, Value>> = sources
                    .iter()
                    .map(|(key, mode)| {
                        let ManifestKey::Text(key) = key else {
                            return None;
                        };
                        Some((key.clone(), Value::String(mode.clone())))
                    })
                    .collect();
                fields.map(Value::Object)
            }
        }
    }

    pub fn contains_field(&self, key: &str) -> bool {
        self.fields().any(|(name, _)| name == key)
    }

    pub(crate) fn manifest_field(&self, key: &str) -> &Value {
        &self.manifest[key]
    }

    pub(crate) fn fields(&self) -> impl Iterator<Item = (&'static str, ReportField<'_>)> {
        let owned = |value| ReportField::Json(Cow::Owned(value));
        let raw = |key| ReportField::Json(Cow::Borrowed(self.manifest_field(key)));
        let get_or = |key, default| {
            if truthy(self.manifest_field(key)) {
                raw(key)
            } else {
                owned(default)
            }
        };
        [
            ("flag", owned(Value::Bool(self.flag()))),
            ("reason", owned(Value::String(self.reason.clone()))),
            ("exit_code", owned(Value::from(self.exit_code))),
            ("topology", raw("topology")),
            ("gpus_per_node", raw("gpus_per_node")),
            ("nodes", get_or("nodes", Value::Array(Vec::new()))),
            ("model_source", raw("model_source")),
            ("nas_model_path", raw("nas_model_path")),
            (
                "custom_model_path",
                get_or(
                    "custom_model_path",
                    Value::String(crate::space_ledger::effective_custom_root(&self.manifest)),
                ),
            ),
            (
                "quant_model_path",
                get_or("quant_model_path", Value::String(String::new())),
            ),
            (
                "tiktoken_host_path",
                get_or("tiktoken_host_path", Value::String(String::new())),
            ),
            (
                "manifest_tp",
                self.tp()
                    .map_or_else(|| owned(Value::Null), ReportField::Tp),
            ),
        ]
        .into_iter()
        .chain(self.ready.as_ref().into_iter().flat_map(|ready| {
            [
                ("node_warnings", ReportField::Warnings(&ready.warnings)),
                (
                    "effective_model_source",
                    ReportField::Sources(&ready.sources),
                ),
            ]
        }))
    }

    pub fn keys(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.fields().map(|(name, _)| name)
    }
}

fn finish(
    mut evaluation: ManifestEvaluation<'_>,
    reason: impl Into<String>,
    code: i32,
) -> Result<ManifestEvaluation<'_>, GateFailure> {
    evaluation.reason = reason.into();
    evaluation.exit_code = code;
    Ok(evaluation)
}

/// Evaluate a C12 YAML manifest directly over S1 values. The ordered result can carry
/// arbitrary-size TP integers and role keys whose JSON spelling is shared with a string key.
pub fn evaluate_manifest_value(man: &Value, topology: &Value) -> Result<Evaluation, GateFailure> {
    evaluate_contract(man, topology).map(|evaluation| Evaluation {
        manifest: Cow::Owned(evaluation.manifest.into_owned()),
        tp: evaluation.tp,
        reason: evaluation.reason,
        exit_code: evaluation.exit_code,
        ready: evaluation.ready,
    })
}

pub(crate) fn evaluate_contract<'a>(
    man: &'a Value,
    topology: &Value,
) -> Result<ManifestEvaluation<'a>, GateFailure> {
    if !man.is_object() {
        return Err(at(
            no_attribute(type_name(man), "get", vec![MAN_GET]),
            vec![Step::Arg(0)],
        ));
    }
    let (tp, tp_error) = match manifest_tp(man.get("gpus_per_node"), man.get("nodes"), topology)? {
        Tp::Value(value) => (value, None),
        Tp::ValueError(text) => (None, Some(text)),
    };
    let mut evaluation = ManifestEvaluation {
        manifest: Cow::Borrowed(man),
        tp,
        reason: String::new(),
        exit_code: EXIT_NO_FLAG,
        ready: None,
    };

    let terra = man.get("terraforming").filter(|value| truthy(value));
    if let Some(value) = terra {
        if !value.is_object() {
            return Err(at(
                no_attribute(type_name(value), "get", vec![TERRA_GET]),
                vec![Step::Arg(0), Step::Key("terraforming".to_string())],
            ));
        }
    }
    let terra_field = |key| terra.and_then(|value| value.get(key));
    if !terra_field("complete").is_some_and(|value| value.as_bool() == Some(true)) {
        return finish(
            evaluation,
            "terraforming.complete != true (Flag 미발급 — info-only)",
            EXIT_NO_FLAG,
        );
    }
    if !terra_field("branch_verified").is_some_and(|value| value.as_bool() == Some(true)) {
        return finish(
            evaluation,
            "terraforming.branch_verified != true (§1.5 3자일치 미통과 — info-only)",
            EXIT_NO_FLAG,
        );
    }
    if man.get("self_role").and_then(Value::as_str) == Some("sub") {
        if terra_field("issued_by").and_then(Value::as_str) != Some("sub") {
            return finish(
                evaluation,
                "self_role=sub 이지만 terraforming.issued_by != 'sub' — 서브가 자기 manifest 를 조립·발급해야 하므로 readiness를 인정하지 않는다",
                EXIT_NO_FLAG,
            );
        }
        if terra_field("confirmed_by").and_then(Value::as_str) != Some("main") {
            return finish(
                evaluation,
                "self_role=sub 이지만 terraforming.confirmed_by != 'main' — 메인 감독 대조 확인이 없는 서브 manifest 이므로 readiness를 인정하지 않는다(info-only)",
                EXIT_NO_FLAG,
            );
        }
        if !terra_field("confirmed_at").is_some_and(truthy) {
            return finish(
                evaluation,
                "self_role=sub 이지만 terraforming.confirmed_at 누락 — 메인 확인 시각이 없으므로 readiness를 인정하지 않는다",
                EXIT_NO_FLAG,
            );
        }
    }

    let missing: Vec<&str> = ["topology", "gpus_per_node"]
        .into_iter()
        .filter(|key| !man.get(key).is_some_and(truthy))
        .collect();
    if !missing.is_empty() {
        let reason = format!("Flag true 이나 필수 HW필드 누락: {}", missing.join(", "));
        return finish(evaluation, reason, EXIT_MISSING_FIELD);
    }
    if man
        .get("topology")
        .is_none_or(|declared| declared != topology)
    {
        let declared = man.get("topology").map_or_else(|| "None".to_string(), repr);
        let reason = format!(
            "manifest 선언 topology={} 과 요청 topology={} 이 다르다 — manifest 가 권위다",
            declared,
            repr(topology)
        );
        return finish(evaluation, reason, EXIT_TOPOLOGY_MISMATCH);
    }
    if let Some(text) = tp_error.filter(|text| !text.is_empty()) {
        return finish(
            evaluation,
            format!("Flag true 이나 {text}"),
            EXIT_MISSING_FIELD,
        );
    }

    let ms = man.get("model_source").filter(|value| valid_mode(value));
    let Some(ms) = ms else {
        let reason = format!(
            "model_source 미설정/오류: {} (기대 {MODES_TEXT})",
            repr(man.get("model_source").unwrap_or(&Value::Null))
        );
        return finish(evaluation, reason, EXIT_MISSING_FIELD);
    };

    let nodes = man.get("nodes").filter(|value| truthy(value));
    let members = if let Some(nodes) = nodes {
        dict_members(nodes).ok_or_else(|| {
            raised(
                "TypeError",
                format!("'{}' object is not iterable", type_name(nodes)),
                vec![ENUMERATE_NODES],
            )
        })?
    } else {
        Vec::new()
    };
    let mut warnings = Vec::new();
    let mut bad = Vec::new();
    for (idx, node) in &members {
        let Some(node_ms) = node.get("model_source").filter(|value| !value.is_null()) else {
            continue;
        };
        let role = node.get("role").map_or_else(|| "?".to_owned(), display);
        if !valid_mode(node_ms) {
            bad.push(format!(
                "nodes[{idx}]({role}).model_source={}",
                repr(node_ms)
            ));
        } else if topology.as_str() == Some("multi") {
            warnings.push(format!(
                "nodes[{idx}]({role}).model_source override 는 single-node sub-control 한정 — multi 는 무시(단일 정책)"
            ));
        }
    }
    if !bad.is_empty() {
        return finish(
            evaluation,
            format!(
                "per-node model_source 오류: {} (기대 {MODES_TEXT})",
                bad.join("; ")
            ),
            EXIT_MISSING_FIELD,
        );
    }

    // plan_26121209 D2·F3·F4: the registered external spaces ledger must read, and a CUSTOM model root must be a
    // registered `model-root` space of this node (an unregistered custom path is never mounted silently).
    if let Err(problem) = crate::space_ledger::all_from_manifest(man) {
        return finish(evaluation, format!("registered_external_spaces 판독 불가: {problem}"), EXIT_MISSING_FIELD);
    }
    let custom = crate::space_ledger::custom_root_problems(man, &crate::space_ledger::self_node_id(man));
    if !custom.is_empty() {
        return finish(evaluation, format!("CUSTOM 모델 루트 미등록: {}", custom.join("; ")), EXIT_MISSING_FIELD);
    }

    if let Some(tik) = man.get("tiktoken_host_path").filter(|value| truthy(value)) {
        if nodes.and_then(sized_len).is_some_and(|count| count > 1) {
            if let Some(found) = first_tiktoken_owner(tik, &members)? {
                warnings.push(format!(
                    "tiktoken_host_path={} 가 노드 작업경로({}) 안이다 — 사전적재 자산은 노드-로컬에 두면 다른 노드가 얻을 수 없다(서브는 curl/wget/hf deny). 공유 스토리지(nas_model_path 와 같은 마운트)로 옮기고 이 포인터를 그리로 돌려라.",
                    repr(tik), display(found),
                ));
            }
        }
    }

    evaluation.ready = Some(ReadyManifest {
        warnings,
        sources: effective_sources(&members, ms)?,
    });
    finish(
        evaluation,
        "Flag valid (complete + branch_verified + HW사실 + model_source)",
        EXIT_OK,
    )
}

/// `next((w for w in _local_of if w and (tik == w or tik.startswith(w.rstrip("/") + "/"))), None)` over the `work_dir` values of
/// the dictionary nodes, including the exceptions the generator raises for values that are not text.
fn first_tiktoken_owner<'a>(
    tik: &Value,
    members: &[(usize, &'a Map<String, Value>)],
) -> Result<Option<&'a Value>, GateFailure> {
    let in_generator = |frame: OwnerFrame| vec![NEXT_CALL, frame];
    for (position, node) in members {
        let Some(work_dir) = node.get("work_dir").filter(|value| truthy(value)) else {
            continue;
        };
        if tik == work_dir {
            return Ok(Some(work_dir));
        }
        // Look up startswith before evaluating its argument, as the original does.
        let Some(path) = tik.as_str() else {
            return Err(at(
                no_attribute(
                    type_name(tik),
                    "startswith",
                    in_generator(GENEXPR_STARTSWITH_ATTR),
                ),
                vec![Step::Arg(0), Step::Key("tiktoken_host_path".to_string())],
            ));
        };
        let Some(work_text) = work_dir.as_str() else {
            return Err(at(
                no_attribute(
                    type_name(work_dir),
                    "rstrip",
                    in_generator(GENEXPR_RSTRIP_ATTR),
                ),
                vec![
                    Step::Arg(0),
                    Step::Key("nodes".to_string()),
                    Step::Index(*position),
                    Step::Key("work_dir".to_string()),
                ],
            ));
        };
        let prefix = work_text.trim_end_matches('/');
        if path
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.starts_with('/'))
        {
            return Ok(Some(work_dir));
        }
    }
    Ok(None)
}

/// Resolve role keys in node order, retaining the first key and replacing its mode on a collision.
fn effective_sources(
    members: &[(usize, &Map<String, Value>)],
    top_level: &Value,
) -> Result<Vec<(ManifestKey, String)>, GateFailure> {
    let mut sources: Vec<(ManifestKey, String)> = Vec::with_capacity(members.len());
    for &(index, node) in members {
        let key = match node.get("role").filter(|value| truthy(value)) {
            None => ManifestKey::Text(format!("node{index}")),
            Some(Value::String(role)) => ManifestKey::Text(role.clone()),
            Some(Value::Bool(role)) => ManifestKey::Bool(*role),
            Some(Value::Number(role)) => {
                if let Some(value) = role.as_i64() {
                    ManifestKey::Int(value.into())
                } else if let Some(value) = role.as_u64() {
                    ManifestKey::Int(value.into())
                } else {
                    ManifestKey::Float(role.as_f64().expect("a JSON float"))
                }
            }
            Some(role) => {
                return Err(raised(
                    "TypeError",
                    format!("unhashable type: '{}'", type_name(role)),
                    vec![EFFECTIVE_KEY],
                ));
            }
        };
        let mode = effective_source(node, top_level)
            .as_str()
            .expect("validated model source");
        if let Some((_, previous)) = sources.iter_mut().find(|(role, _)| role.same_key(&key)) {
            mode.clone_into(previous);
        } else {
            sources.push((key, mode.to_owned()));
        }
    }
    Ok(sources)
}
