//! `sim_classify.py`: the deterministic classifier of a trial's result (Phase 2 of the recipe explorer). Given the output of a
//! trial (`load_ok`, `vllm_profile`, `functional`, `error_excerpt`, ...), the VRAM budget and the budget gate's margin, it names
//! the failure class (`none`, `vram_oom`, `vram_infeasible`, `functional`, `unknown`) and the one variable to adjust next; given a
//! representative request length it also re-checks the `max-num-seqs` formula against the KV tokens the engine reported.
//!
//! The runtime works on ordered JSON values. The JSONL v1 API uses the same
//! decision order with its wider legacy value representation.
use crate::model_dyn::{int_floor_div, json_int, json_member, json_text, json_truthy, Message};
use crate::model_files::ModelValue;
use crate::pyexpr::{exception, Res};
use agent_runtime_support::failure::Failure;
use agent_runtime_support::json::wire::{Record, Text};
use agent_runtime_support::pydyn::{as_get_target, ensure_hashable};
use agent_runtime_support::pyops::{compare, multiply, Compare};
use agent_runtime_support::pystr::PyStr;
use agent_runtime_support::pyvalue::{PyDict, PyValue};
use agent_runtime_support::serde_json::{Map, Value};
use fancy_regex::Regex;
use num_bigint::BigInt;
use num_traits::One;
use std::sync::LazyLock;
/// The unit of the VRAM figures: GiB = 1024 ** 3.
pub const GIB: u64 = 1 << 30;
/// The known out-of-memory signatures (literal text), searched in the error excerpt of a failed load in this order.
pub const OOM_SIGNATURES: [&str; 3] = [
    "CUDA out of memory",
    "No available memory for the cache blocks",
    "ValueError: To serve at least one request",
];
/// `float(value)`, including the legacy decoder's shared NaN object.
fn float_of(value: &PyValue) -> Res<f64> {
    crate::pyexpr::float_of(value.peel())
}
/// `_profile_gib(profile, key)`: a GiB figure of the engine's profile as a float; `None` when the profile is empty or does not
/// have the key. A profile that is not a dict has no `get`; a key that cannot be hashed is refused.
pub fn profile_gib(profile: &PyValue, key: &PyValue) -> Res<Option<f64>> {
    if !profile.is_truthy() {
        return Ok(None);
    }
    let members = as_get_target(profile)?;
    ensure_hashable(key)?;
    let found = match key.peel() {
        PyValue::Str(name) => members
            .keyed_entries()
            .find(|(other, held, _)| other.is_none() && *held == name)
            .map(|(_, _, value)| value),
        _ => None,
    };
    match found {
        Some(value) if !matches!(value.peel(), PyValue::None) => float_of(value).map(Some),
        _ => Ok(None),
    }
}
trait TrialValue: Clone {
    type Object: Default;
    fn member(&self, key: &str) -> Res<&Self>;
    fn put(map: &mut Self::Object, key: &str, value: Self);
    fn object(map: Self::Object) -> Self;
    fn boolean(&self) -> Option<bool>;
    fn truthy(&self) -> bool;
    fn is_null(&self) -> bool;
    fn null() -> Self;
    fn from_bool(flag: bool) -> Self;
    fn from_int(number: BigInt) -> Res<Self>;
    fn from_text(text: PyStr) -> Res<Self>;
    fn field_value(&self) -> ModelValue<'_>;
    fn or_empty<'a>(&'a self, empty: &'a Self) -> &'a Self {
        if self.truthy() {
            self
        } else {
            empty
        }
    }
    fn profile_gib(&self, key: &str) -> Res<Option<f64>> {
        if !self.truthy() {
            return Ok(None);
        }
        let value = self.member(key)?;
        if value.is_null() {
            Ok(None)
        } else {
            value.field_value().float().map(Some)
        }
    }
}
impl TrialValue for PyValue {
    type Object = PyDict;
    fn member(&self, key: &str) -> Res<&Self> {
        Ok(as_get_target(self)?.get(key).unwrap_or(&PyValue::None))
    }
    fn put(map: &mut PyDict, key: &str, value: Self) {
        map.set(key, value);
    }
    fn object(map: PyDict) -> Self {
        Self::Dict(map)
    }
    fn boolean(&self) -> Option<bool> {
        match self.peel() {
            Self::Bool(value) => Some(*value),
            _ => None,
        }
    }
    fn truthy(&self) -> bool {
        self.is_truthy()
    }
    fn is_null(&self) -> bool {
        matches!(self.peel(), Self::None)
    }
    fn null() -> Self {
        Self::None
    }
    fn from_bool(flag: bool) -> Self {
        Self::Bool(flag)
    }
    fn from_int(number: BigInt) -> Res<Self> {
        Ok(Self::Int(number))
    }
    fn from_text(text: PyStr) -> Res<Self> {
        Ok(Self::Str(text))
    }
    fn field_value(&self) -> ModelValue<'_> {
        ModelValue::Legacy(self.peel())
    }
}
impl TrialValue for Value {
    type Object = Map<String, Value>;
    fn member(&self, key: &str) -> Res<&Self> {
        json_member(self, key)
    }
    fn put(map: &mut Map<String, Value>, key: &str, value: Self) {
        map.insert(key.into(), value);
    }
    fn object(map: Map<String, Value>) -> Self {
        Self::Object(map)
    }
    fn boolean(&self) -> Option<bool> {
        self.as_bool()
    }
    fn truthy(&self) -> bool {
        json_truthy(self)
    }
    fn is_null(&self) -> bool {
        self.is_null()
    }
    fn null() -> Self {
        Self::Null
    }
    fn from_bool(flag: bool) -> Self {
        Self::Bool(flag)
    }
    fn from_int(number: BigInt) -> Res<Self> {
        json_int(&number)
    }
    fn from_text(text: PyStr) -> Res<Self> {
        json_text(&text).map(Self::String)
    }
    fn field_value(&self) -> ModelValue<'_> {
        ModelValue::Native(self)
    }
}
impl TrialValue for Record {
    type Object = Vec<(Text<'static>, Record)>;

    fn member(&self, key: &str) -> Res<&Self> {
        if !matches!(self, Self::Object(_)) {
            return Err(Failure::new("AttributeError",
                &format!("'{}' object has no attribute 'get'", self.type_name())));
        }
        Ok(self.get(key).unwrap_or(&Self::Null))
    }
    fn put(map: &mut <Self as TrialValue>::Object, key: &str, value: Self) {
        crate::model_files::set_record_field(map, key, value);
    }
    fn object(map: <Self as TrialValue>::Object) -> Self {
        Self::Object(map)
    }
    fn boolean(&self) -> Option<bool> {
        match self {
            Self::Bool(value) => Some(*value),
            _ => None,
        }
    }
    fn truthy(&self) -> bool {
        self.field_value().is_truthy()
    }
    fn is_null(&self) -> bool {
        matches!(self, Self::Null)
    }
    fn null() -> Self {
        Self::Null
    }
    fn from_bool(flag: bool) -> Self {
        Self::Bool(flag)
    }
    fn from_int(number: BigInt) -> Res<Self> {
        Ok(Self::Integer(number.to_string()))
    }
    fn from_text(text: PyStr) -> Res<Self> {
        Ok(Self::String(Text::from_code_points(text.code_points().to_vec())))
    }
    fn field_value(&self) -> ModelValue<'_> {
        ModelValue::Wire(self)
    }
}

/// `kv_fit_check(trial_result, typical_request_tokens)`: the KV-fit of the batch against the engine's reported KV tokens, as the
/// original's dict. A check that cannot be made says so in `reason` (and leaves `checked` false).
pub fn kv_fit_check(trial: &PyValue, typical: &PyValue) -> Res<PyDict> {
    kv_fit_fields(check_kv_fit(trial, typical)?)
}

#[derive(Clone)]
pub(crate) struct KvFitCheck<V> {
    pub checked: bool,
    pub exceeds: bool,
    fit: Option<V>,
    batch: V,
    length: V,
    tokens: V,
    pub reason: PyStr,
}

fn kv_fit_fields<V: TrialValue>(check: KvFitCheck<V>) -> Res<V::Object> {
    let mut out = V::Object::default();
    V::put(&mut out, "checked", V::from_bool(check.checked));
    V::put(&mut out, "exceeds", V::from_bool(check.exceeds));
    V::put(&mut out, "kv_fit", check.fit.unwrap_or_else(V::null));
    V::put(&mut out, "batch", check.batch);
    V::put(&mut out, "kv_fit_length", check.length);
    V::put(&mut out, "kv_cache_tokens", check.tokens);
    V::put(&mut out, "reason", V::from_text(check.reason)?);
    Ok(out)
}

impl KvFitCheck<Record> {
    pub(crate) fn report(&self) -> PyValue {
        let fields = kv_fit_fields(self.clone()).expect("KV-fit fields are representable");
        crate::model_files::record_to_value(&Record::Object(fields))
    }
}

fn check_kv_fit<V: TrialValue>(trial: &V, typical: &V) -> Res<KvFitCheck<V>> {
    let empty = V::object(V::Object::default());
    let candidate = trial.member("candidate")?.or_empty(&empty);
    let profile = trial.member("vllm_profile")?.or_empty(&empty);
    let mut out = KvFitCheck {
        checked: false,
        exceeds: false,
        fit: None,
        batch: candidate.member("batch")?.clone(),
        length: typical.clone(),
        tokens: profile.member("kv_cache_tokens")?.clone(),
        reason: PyStr::default(),
    };
    let gap = if !typical.truthy() {
        Some("대표 길이 L 미지정(손레버 batch 이거나 batch 미정) — 재검증 대상 아님")
    } else if candidate.member("kv_cache_memory_bytes")?.is_null() {
        Some("클램프 미설정(측정 트라이얼) — 엔진 토큰이 배포 KV 가 아니다")
    } else if out.batch.is_null() {
        Some("batch 미정 — 재검증할 값이 없다")
    } else if !out.tokens.truthy() {
        Some("엔진 보고 kv_cache_tokens 미관측 — 재검증 불가(일치로 접지 않는다)")
    } else {
        None
    };
    if let Some(reason) = gap {
        out.reason = PyStr::new(reason);
        return Ok(out);
    }
    let tokens = out.tokens.field_value().int()?;
    let length = typical.field_value().int()?;
    let fit = int_floor_div(&tokens, &length)?;
    // Native JSON may refuse the exact fit before batch coercion.
    out.fit = Some(V::from_int(fit.clone())?);
    if fit < BigInt::one() {
        out.reason = Message::new()
            .lit("KV-fit 0 — 엔진 KV 토큰 ")
            .int(&tokens)
            .lit(" 가 대표 길이 ")
            .int(&length)
            .lit(" 보다 작다(판정 불가 · 선언을 확인하라)")
            .done();
        return Ok(out);
    }
    out.checked = true;
    let batch = out.batch.field_value().int()?;
    let exceeds = batch > fit;
    out.exceeds = exceeds;
    out.reason = Message::new()
        .lit("batch ")
        .int(&batch)
        .lit(" ")
        .lit(if exceeds { ">" } else { "≤" })
        .lit(" KV-fit ")
        .int(&fit)
        .lit(" (= 엔진 KV 토큰 ")
        .int(&tokens)
        .lit(" ÷ L ")
        .int(&length)
        .lit(")")
        .done();
    Ok(out)
}
// ── the error text ────────────────────────────────────────────────────────────────────────────────
fn points_of(literal: &str) -> Vec<u32> {
    literal.chars().map(u32::from).collect()
}
fn find_literal(haystack: &[u32], needle: &[u32]) -> bool {
    !needle.is_empty()
        && haystack
            .windows(needle.len())
            .any(|window| window == needle)
}
/// The five shapes of an error text that show an exception: a traceback header, the word `ERROR` followed on its line by `Error` or
/// `Exception`, an exception name with a colon at the start of a line, `CompilationError`, and the engine's initialization failure.
static EXCEPTION_SHAPES: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?m)Traceback \(most recent call last\)|\bERROR\b.*(Error|Exception)|^\s*\w*(Error|Exception):|CompilationError|Engine core initialization failed",
    )
    .expect("the fixed exception pattern compiles")
});
/// Whether the error excerpt shows an exception (see [`EXCEPTION_SHAPES`]). A code point that is not a scalar value (a lone
/// surrogate) is read as U+FFFD.
pub fn has_exception(excerpt: &PyStr) -> bool {
    let text: String = excerpt
        .code_points()
        .iter()
        .map(|&point| char::from_u32(point).unwrap_or('\u{fffd}'))
        .collect();
    EXCEPTION_SHAPES
        .is_match(&text)
        .expect("a pattern without look-around or back-references cannot fail while matching")
}
/// The text `re.search` is given: only a string can be searched.
fn searchable(value: ModelValue<'_>) -> Res<PyStr> {
    value.text().map(|text| text.to_pystr()).ok_or_else(|| {
        Failure::new(
            "TypeError",
            &format!(
                "expected string or bytes-like object, got '{}'",
                value.type_name()
            ),
        )
    })
}
// ── arithmetic on the caller's budget and margin ─────────────────────────────────────────────────
/// A string or a list: what `*` repeats.
fn is_repeatable(value: &PyValue) -> bool {
    matches!(value.peel(), PyValue::Str(_) | PyValue::List(_))
}
/// `value.__index__()` of an integer or a boolean as a signed index-sized integer (`PyNumber_AsSsize_t`): `None` for any other
/// type, the `OverflowError` of CPython for an integer outside the signed 64-bit range (whatever its sign).
fn index_of(count: &PyValue) -> Res<Option<i64>> {
    let number = match count.peel() {
        PyValue::Int(number) => number.clone(),
        PyValue::Bool(flag) => BigInt::from(u8::from(*flag)),
        _ => return Ok(None),
    };
    i64::try_from(number).map(Some).map_err(|_| {
        Failure::new(
            "OverflowError",
            "cannot fit 'int' into an index-sized integer",
        )
    })
}
/// The largest length CPython lets a sequence have (`PY_SSIZE_T_MAX`).
const MAX_LENGTH: usize = isize::MAX as usize;
/// `unit` repeated `times` times, built only after its whole length was reserved: `None` when that length cannot be addressed or
/// the allocation is refused (nothing is pushed in that case).
fn repeated<T: Clone>(unit: &[T], times: usize) -> Option<Vec<T>> {
    let mut out = Vec::new();
    out.try_reserve_exact(unit.len().checked_mul(times)?).ok()?;
    for _ in 0..times {
        out.extend_from_slice(unit);
    }
    Some(out)
}
/// `sequence * count` once `count` is a valid index. A negative count is zero repetitions and an empty sequence stays empty for any
/// count (nothing is built). Otherwise the result length is checked first, as CPython does: a string whose repetition would pass
/// the signed index limit is the `OverflowError` "repeated string is too long"; a list whose repetition would is the empty-message
/// `MemoryError`, which is also what a refused allocation of either is.
fn repeat_sequence(sequence: &PyValue, count: i64) -> Res<PyValue> {
    let memory_error = || Failure::new("MemoryError", "");
    let times = usize::try_from(count).unwrap_or(0);
    match sequence.peel() {
        PyValue::Str(own) => {
            let unit = own.code_points();
            if times == 0 || unit.is_empty() {
                return Ok(PyValue::Str(PyStr::default()));
            }
            if times > MAX_LENGTH / unit.len() {
                return Err(Failure::new("OverflowError", "repeated string is too long"));
            }
            let points = repeated(unit, times).ok_or_else(memory_error)?;
            Ok(PyValue::Str(PyStr::from_code_points(points)))
        }
        PyValue::List(items) => {
            if times == 0 || items.is_empty() {
                return Ok(PyValue::List(Vec::new()));
            }
            if items.len() > MAX_LENGTH / times {
                return Err(memory_error());
            }
            repeated(items, times)
                .map(PyValue::List)
                .ok_or_else(memory_error)
        }
        other => Ok(other.clone()),
    }
}
/// `left * right` as CPython evaluates it. Two numbers multiply as numbers, whatever their size (no index conversion is involved).
/// Otherwise a string or list on the left (and then on the right) is repeated by the other operand: that operand must be an
/// integer or boolean that fits a signed index-sized integer (`OverflowError` if it does not, checked before a negative count
/// becomes zero), or else the sequence's own `TypeError` names the other operand's type. Other operands are the common operator's
/// `TypeError`.
pub fn product(left: &PyValue, right: &PyValue) -> Res<PyValue> {
    let (left, right) = (left.peel(), right.peel());
    for (sequence, other) in [(left, right), (right, left)] {
        if is_repeatable(sequence) {
            return match index_of(other)? {
                Some(count) => repeat_sequence(sequence, count),
                None => Err(Failure::new(
                    "TypeError",
                    &format!(
                        "can't multiply sequence by non-int of type '{}'",
                        other.type_name()
                    ),
                )),
            };
        }
    }
    multiply(left, right).map_err(exception)
}
fn fixed_float(number: f64, places: u32) -> String {
    agent_runtime_support::repr_text::format_fixed_decimal(number, places)
}

fn fixed_number(value: ModelValue<'_>, places: u32) -> Res<String> {
    // Fixed-decimal interpolation accepts real numbers, while float() also parses text.
    match value {
        value if value.integer().is_some() || value.floating().is_some() => {
            Ok(fixed_float(value.float()?, places))
        }
        _ => Err(Failure::new(
            "TypeError",
            &format!("must be real number, not {}", value.type_name()),
        )),
    }
}

fn waited_seconds(waited: ModelValue<'_>) -> Res<String> {
    if !waited.is_truthy() {
        return Ok(fixed_float(0.0, 0));
    }
    fixed_number(waited, 0)
}

enum TrialBudget<'a> {
    Native {
        gib: f64,
        margin: f64,
    },
    Legacy {
        gib: &'a PyValue,
        margin: &'a PyValue,
    },
}

impl TrialBudget<'_> {
    fn watchdog_ceiling(&self) -> Res<Option<f64>> {
        match *self {
            Self::Native { gib, margin } if gib != 0.0 => {
                Ok(Some(gib * if margin != 0.0 { margin } else { 1.0 }))
            }
            Self::Legacy { gib, margin } if gib.is_truthy() => {
                let margin = if margin.is_truthy() {
                    margin
                } else {
                    &PyValue::Float(1.0)
                };
                Ok(Some(float_of(gib)? * float_of(margin)?))
            }
            _ => Ok(None),
        }
    }

    fn ceiling(&self) -> Res<Ceiling> {
        match *self {
            Self::Native { gib, margin } => Ok(Ceiling::Native(gib * margin)),
            Self::Legacy { gib, margin } => product(gib, margin).map(Ceiling::Legacy),
        }
    }
}

enum Ceiling {
    Native(f64),
    Legacy(PyValue),
}

impl Ceiling {
    fn is_exceeded_by(&self, resident: f64) -> Res<bool> {
        match self {
            Self::Native(ceiling) => Ok(resident > *ceiling),
            Self::Legacy(ceiling) => {
                compare(Compare::Greater, &PyValue::Float(resident), ceiling.peel())
                    .map_err(exception)
            }
        }
    }

    fn format(&self) -> Res<String> {
        match self {
            Self::Native(ceiling) => Ok(fixed_float(*ceiling, 2)),
            Self::Legacy(ceiling) => fixed_number(ModelValue::Legacy(ceiling), 2),
        }
    }
}

// ── classify ─────────────────────────────────────────────────────────────────────────────────────
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum FailureClass {
    Passed,
    VramOom,
    VramInfeasible,
    Functional,
    Unknown,
}

impl FailureClass {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Passed => "none",
            Self::VramOom => "vram_oom",
            Self::VramInfeasible => "vram_infeasible",
            Self::Functional => "functional",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Adjustment {
    KvCacheMemoryBytes,
    AttentionBackend,
    ToolCallParser,
    ReasoningParser,
    Batch,
}

impl Adjustment {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::KvCacheMemoryBytes => "kv_cache_memory_bytes",
            Self::AttentionBackend => "attention_backend",
            Self::ToolCallParser => "tool_call_parser",
            Self::ReasoningParser => "reasoning_parser",
            Self::Batch => "batch",
        }
    }
}

pub(crate) struct Classification<V> {
    pub class: FailureClass,
    pub adjustment: Option<Adjustment>,
    pub note: PyStr,
    pub kv_fit_check: Option<KvFitCheck<V>>,
}

impl<V> Classification<V> {
    pub(crate) fn new(class: FailureClass, adjustment: Option<Adjustment>, note: PyStr) -> Self {
        Self {
            class,
            adjustment,
            note,
            kv_fit_check: None,
        }
    }
}

impl Classification<Record> {
    pub(crate) fn lowered_batch(&self) -> Option<i64> {
        if self.adjustment != Some(Adjustment::Batch) {
            return None;
        }
        // The loop historically used 1 if the exact fit did not fit a serving batch.
        self.kv_fit_check.as_ref()?.fit.as_ref().map(|fit| {
            ModelValue::Wire(fit)
                .strict_integer()
                .and_then(|fit| i64::try_from(fit).ok())
                .unwrap_or(1)
        })
    }
}

fn classification_fields<V: TrialValue>(decision: Classification<V>) -> Res<V::Object> {
    let mut result = V::Object::default();
    V::put(
        &mut result,
        "failure_class",
        V::from_text(PyStr::new(decision.class.as_str()))?,
    );
    let target = decision
        .adjustment
        .map(|target| V::from_text(PyStr::new(target.as_str())));
    V::put(
        &mut result,
        "adjust_target",
        target.transpose()?.unwrap_or_else(V::null),
    );
    V::put(&mut result, "note", V::from_text(decision.note)?);
    if let Some(check) = decision.kv_fit_check {
        let fit = if check.checked && check.exceeds {
            check.fit.clone()
        } else {
            None
        };
        V::put(
            &mut result,
            "kv_fit_check",
            V::object(kv_fit_fields(check)?),
        );
        if let Some(fit) = fit {
            V::put(&mut result, "kv_fit", fit);
        }
    }
    Ok(result)
}
/// `classify(trial_result, budget_gib, safety_margin, typical_request_tokens=None)`: the failure class of one trial's result and
/// the variable to adjust. The result is `{failure_class, adjust_target, note}`, with `kv_fit_check` (and, when the batch is to be
/// lowered, `kv_fit`) when a representative request length is given and the trial passed.
pub fn classify(
    trial: &Value,
    budget_gib: f64,
    safety_margin: f64,
    typical: &Value,
) -> Res<Map<String, Value>> {
    classification_fields(classify_decision(
        trial,
        budget_gib,
        safety_margin,
        typical,
    )?)
}

pub(crate) fn classify_decision(
    trial: &Value,
    budget_gib: f64,
    safety_margin: f64,
    typical: &Value,
) -> Res<Classification<Value>> {
    classify_trial(
        trial,
        TrialBudget::Native {
            gib: budget_gib,
            margin: safety_margin,
        },
        typical,
    )
}

pub(crate) fn classify_model_decision(
    trial: &crate::model_files::ModelJson,
    gib: f64,
    margin: f64,
    typical: &Value,
) -> Res<Classification<Record>> {
    use crate::model_files::ModelJson;

    match trial {
        ModelJson::Wire(trial) => classify_trial(
            trial,
            TrialBudget::Native { gib, margin },
            &Record::from(typical.clone()),
        ),
        ModelJson::Native(trial) => {
            let decision = classify_decision(trial, gib, margin, typical)?;
            Ok(Classification {
                class: decision.class,
                adjustment: decision.adjustment,
                note: decision.note,
                kv_fit_check: decision.kv_fit_check.map(|check| KvFitCheck {
                    checked: check.checked,
                    exceeds: check.exceeds,
                    fit: check.fit.map(Record::from),
                    batch: Record::from(check.batch),
                    length: Record::from(check.length),
                    tokens: Record::from(check.tokens),
                    reason: check.reason,
                }),
            })
        }
    }
}

pub(crate) fn classify_wire(
    trial: &Record, gib: f64, margin: f64, typical: &Record,
) -> Res<Record> {
    classification_fields(classify_trial(trial, TrialBudget::Native { gib, margin }, typical)?)
        .map(Record::Object)
}

pub(crate) fn classify_legacy(
    trial: &PyValue,
    budget_gib: &PyValue,
    safety_margin: &PyValue,
    typical: &PyValue,
) -> Res<PyDict> {
    classification_fields(classify_trial(
        trial,
        TrialBudget::Legacy {
            gib: budget_gib,
            margin: safety_margin,
        },
        typical,
    )?)
}
// The legacy oracle exposes multiplication and coercion of arbitrary Python values.
// A runtime budget and margin are floats, including the CLI's float syntax.
fn classify_trial<V: TrialValue>(
    trial: &V,
    budget: TrialBudget<'_>,
    typical: &V,
) -> Res<Classification<V>> {
    let empty = V::object(V::Object::default());
    let load_ok = trial.member("load_ok")?.truthy();
    let profile = trial.member("vllm_profile")?.or_empty(&empty);
    let functional = trial.member("functional")?.or_empty(&empty);
    let error_excerpt = trial.member("error_excerpt")?;
    let health_wait = trial.member("health_wait")?.or_empty(&empty);
    let wait_outcome = health_wait.member("outcome")?.field_value().text();
    let mut wait_note = PyStr::default();
    if wait_outcome.is_some_and(|text| text.equals("container_died")) {
        let state = health_wait.member("container_state")?;
        let waited = health_wait.member("waited_s")?.field_value();
        wait_note = Message::new()
            .lit(" [준비대기 종단=container_died(")
            .field(state.field_value())
            .lit(", ")
            .lit(&waited_seconds(waited)?)
            .lit("s 경과 — 타임아웃 소진 아님)]")
            .done();
    } else if wait_outcome.is_some_and(|text| text.equals("timeout")) {
        let waited = health_wait.member("waited_s")?.field_value();
        wait_note = Message::new()
            .lit(" [준비대기 종단=timeout(")
            .lit(&waited_seconds(waited)?)
            .lit("s 전량 소진 — 컨테이너는 살아 있었다)]")
            .done();
    }
    // load failed
    if !load_ok {
        let excerpt = if error_excerpt.truthy() {
            searchable(error_excerpt.field_value())?
        } else {
            PyStr::default()
        };
        for signature in OOM_SIGNATURES {
            if find_literal(excerpt.code_points(), &points_of(signature)) {
                let note = Message::new()
                    .lit("OOM 시그니처 매칭('")
                    .lit(signature)
                    .lit("') → kv_cache_memory_bytes 축소 후 재시도.")
                    .text(&wait_note)
                    .done();
                return Ok(Classification::new(
                    FailureClass::VramOom,
                    Some(Adjustment::KvCacheMemoryBytes),
                    note,
                ));
            }
        }
        let exception_shown = has_exception(&excerpt);
        let kv_seen = profile.profile_gib("kv_cache_gib")?;
        if let (Some(kv), false) = (kv_seen, exception_shown) {
            let weights_seen = profile.profile_gib("weights_gib")?;
            let mut over = PyStr::default();
            if let Some(safe) = budget.watchdog_ceiling()? {
                let weights = match weights_seen {
                    Some(value) if value != 0.0 => value,
                    _ => 0.0,
                };
                let resident = kv + weights;
                let basis = if weights_seen.is_some() {
                    "KV+가중치"
                } else {
                    "KV(가중치 실측 부재)"
                };
                let shown_resident = fixed_float(resident, 2);
                let shown_safe = fixed_float(safe, 1);
                if safe == 0.0 {
                    return Err(Failure::new("ZeroDivisionError", "float division by zero"));
                }
                let shown_percent = fixed_float(100.0 * resident / safe, 0);
                over = Message::new()
                    .lit(" 상주 ")
                    .lit(basis)
                    .lit(" ")
                    .lit(&shown_resident)
                    .lit(" GiB / 안전예산 ")
                    .lit(&shown_safe)
                    .lit(" GiB (")
                    .lit(&shown_percent)
                    .lit("%).")
                    .done();
            }
            let note = Message::new()
                .lit("load 실패 + OOM 예외 없음 + vllm_profile.kv_cache_gib=")
                .lit(&fixed_float(kv, 2))
                .lit(" GiB 존재 → 엔진이 KV 를 잡은 뒤 **외부에서 종료**됨(호스트 워치독 SIGKILL 계열).")
                .text(&over)
                .lit(" CUDA OOM 은 예외를 남기므로 이 조합은 CUDA OOM 이 아니다. kv_cache_memory_bytes 축소 후 재시도.")
                .text(&wait_note)
                .done();
            return Ok(Classification::new(
                FailureClass::VramOom,
                Some(Adjustment::KvCacheMemoryBytes),
                note,
            ));
        }
        let log_path = trial.member("log_path")?;
        let mut why = PyStr::default();
        if exception_shown {
            why.push_str("엔진이 **예외를 남기고** 실패했다(외부 종료 아님) — 메모리 축이 아닐 가능성이 높다. 로그의 traceback 을 직접 읽어라. ");
            if let Some(kv) = kv_seen {
                why.push_str(&format!(
                    "참고: KV {} GiB 는 **정상 할당된 뒤** 실패했다 — KV 축소는 이 실패와 무관할 수 있다. ",
                    fixed_float(kv, 2)
                ));
            }
        }
        let mut note = Message::new()
            .lit("load 실패이나 알려진 OOM 시그니처 미매칭 → Model-C(HITL). ")
            .text(&why)
            .lit("시그니처 미매칭 = 미지 실패이지 불가 아님")
            .done();
        if log_path.truthy() {
            note.push_py(
                &Message::new()
                    .lit(" (raw log: ")
                    .field(log_path.field_value())
                    .lit(")")
                    .done(),
            );
        }
        note.push_py(&wait_note);
        return Ok(Classification::new(FailureClass::Unknown, None, note));
    }
    // load OK: the VRAM ceiling
    let weights_gib = profile.profile_gib("weights_gib")?;
    let overhead_gib = profile.profile_gib("non_kv_overhead_gib")?;
    let ceiling = budget.ceiling()?;
    if let (Some(weights), Some(overhead)) = (weights_gib, overhead_gib) {
        let total = weights + overhead;
        if ceiling.is_exceeded_by(total)? {
            let note = Message::new()
                .lit("weights+overhead=")
                .lit(&fixed_float(total, 2))
                .lit("GiB > ceiling=")
                .lit(&ceiling.format()?)
                .lit("GiB(budget*margin) → KV 조정 불가 구조적 초과(HITL).")
                .done();
            return Ok(Classification::new(
                FailureClass::VramInfeasible,
                None,
                note,
            ));
        }
    }
    // load OK, VRAM OK: the functional check
    if functional.truthy() && functional.member("passed")?.boolean() == Some(false) {
        let (target, note) = if functional.member("completion_ok")?.boolean() == Some(false) {
            (
                Adjustment::AttentionBackend,
                "completion 실패 → attention_backend 폴백 후보로 조정.",
            )
        } else if functional.member("tool_call_ok")?.boolean() == Some(false) {
            (
                Adjustment::ToolCallParser,
                "tool_call 실패 → tool_call_parser 폴백 후보로 조정.",
            )
        } else if functional.member("reasoning_ok")?.boolean() == Some(false) {
            (
                Adjustment::ReasoningParser,
                "reasoning 실패 → reasoning_parser 폴백 후보로 조정.",
            )
        } else {
            (
                Adjustment::AttentionBackend,
                "functional 실패(세부 미상) → attention_backend 폴백 후보로 조정.",
            )
        };
        return Ok(Classification::new(
            FailureClass::Functional,
            Some(target),
            PyStr::new(note),
        ));
    }
    // everything is fine
    if functional.truthy() && functional.member("passed")?.boolean() == Some(true) {
        let mut result = Classification::new(
            FailureClass::Passed,
            None,
            PyStr::new("load OK·VRAM OK·functional 통과 → 수렴."),
        );
        if typical.truthy() {
            let check = check_kv_fit(trial, typical)?;
            if check.checked && check.exceeds {
                result.adjustment = Some(Adjustment::Batch);
                result.note = Message::new()
                    .lit("load OK·VRAM OK·functional 통과 — 단 KV-fit 재검증: ")
                    .text(&check.reason)
                    .lit(" → batch 를 KV-fit 으로 낮춰 재검증(실패 아님 · 산식 재조정).")
                    .done();
            } else {
                result.note.push_str(" KV-fit 재검증: ");
                result.note.push_py(&check.reason);
                result.note.push_str(".");
            }
            result.kv_fit_check = Some(check);
        }
        return Ok(result);
    }
    Ok(Classification::new(
        FailureClass::Unknown,
        None,
        PyStr::new("load OK·VRAM OK 이나 functional 판정 불가 → Model-C(HITL)."),
    ))
}
