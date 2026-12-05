//! The deterministic PASS/REFUTE gate: a Rust port of `.claude/skills/adversarial-benchmark/scripts/verdict_rule.py`.
//!
//! Ordinary measured data, roofline data and options use ordered S1 JSON.
//! The oracle also accepts numbers and text outside that model. The same rule
//! evaluates those values and nonfinite intermediate results at the historical
//! transport boundary.
//!
//! The ladder is the heart of the rule (see the original's header): the rubric candidates E (external reference),
//! c (user target) and expected (roofline × MBU) are admitted only through [`rubric_candidate`], the single
//! predicate that keeps a zero, negative, non-finite or non-numeric value from becoming a vacuous floor.

use crate::campaign_record::RecordNumber;
use crate::campaign_record::{CampaignField as JsonField, CampaignRecord as VerdictDocument};
use crate::wire_text::{wire_text, WireText, WireTextExt as _};
use agent_runtime_support::decimal::{
    float_from_code_points, float_from_text, round_to_places, NumberError,
};

use agent_runtime_support::json::wire::{Record, Text};
use agent_runtime_support::repr_text::format_fixed_decimal;
use agent_runtime_support::serde_json::{Map, Number, Value};
use num_bigint::BigInt;

/// Ladder slot labels (written once, as in the original).
pub const SRC_E: &str = "E(external_reference)";
pub const SRC_C: &str = "c(user_target)";
pub const SRC_EXPECTED: &str = "expected_achievable(roofline×MBU)";

pub const AUTHORITIES: [&str; 3] = [
    Authority::Weak.as_str(),
    Authority::Explicit.as_str(),
    Authority::Explore.as_str(),
];
pub const SPEC_DECLARED: [&str; 3] = ["on", "off", "unknown"];
/// Machine-readable reason, owned by this module.
pub const REASON_SPEC_ACCEPT_LEN_MISSING: &str = "SPEC_ACCEPT_LEN_MISSING";

/// The `accept_len` provenance vocabulary, owned by the roofline module and imported here.
pub use crate::roofline::{ACCEPT_LEN_SOURCES, ACCEPT_LEN_VALUE_SOURCES};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Authority {
    Weak,
    Explicit,
    Explore,
}

impl Authority {
    pub(crate) fn read(matches: impl FnMut(&str) -> bool) -> Option<Self> {
        let mut matches = matches;
        [Self::Weak, Self::Explicit, Self::Explore]
            .into_iter()
            .find(|authority| matches(authority.as_str()))
    }

    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Weak => "weak",
            Self::Explicit => "explicit",
            Self::Explore => "explore",
        }
    }

    fn note(self) -> &'static str {
        match self {
            Self::Weak => "weak(기본): 외부 레퍼런스(E)가 정본",
            Self::Explicit => "explicit: 사용자 HITL 목표(c)가 정본 — 판정은 성능 게이트(loop-until-done)이고 발행은 막지 않는다",
            Self::Explore => "explore: 목표 미설정(광범위 탐색) — 문턱을 세우지 않는다(성능·밸런스 축 **모두 서술**). loop-until-done 해제. 승격 자격은 성능 판정이 아니라 **서빙 성립(기능) + 유효 측정**이다(SKILL.md §2).",
        }
    }
}

// ── small helpers over untyped values ────────────────────────────────────────────

/// Concatenates display text, preserving any lone surrogates until encoding.
fn message(parts: &[&WireText]) -> WireText {
    let mut message = WireText::default();
    for part in parts {
        message.push_text(part);
    }
    message
}

fn t(text: &str) -> WireText {
    wire_text(text)
}

fn float_text(number: f64) -> WireText {
    wire_text(&agent_runtime_support::repr_text::exact::float_repr(number))
}

/// The text of one of the ladder's source labels, shared like a literal.
fn source_text(label: &str) -> WireText {
    match label {
        SRC_E => WireText::from(SRC_E),
        SRC_C => WireText::from(SRC_C),
        SRC_EXPECTED => WireText::from(SRC_EXPECTED),
        other => wire_text(other),
    }
}

/// `PASS` / `REFUTE` and the two strategy labels as shared text.
fn verdict_text(label: &str) -> WireText {
    match label {
        "PASS" => WireText::from("PASS"),
        "REFUTE" => WireText::from("REFUTE"),
        "strategy" => WireText::from("strategy"),
        "structural?" => WireText::from("structural?"),
        other => wire_text(other),
    }
}

// ── D1: ladder candidate validity ───────────────────────────────────────────────

/// A ladder slot's state: `unset`, `invalid` (with the offending value) or `valid` (a finite positive float).
#[derive(Clone, Debug, PartialEq)]
pub enum Candidate<V = Record> {
    Unset,
    Invalid(V),
    Valid(f64),
}

impl<V> Candidate<V> {
    pub fn state(&self) -> &'static str {
        match self {
            Candidate::Unset => "unset",
            Candidate::Invalid(_) => "invalid",
            Candidate::Valid(_) => "valid",
        }
    }

    pub fn state_text(&self) -> WireText {
        match self {
            Candidate::Unset => WireText::from("unset"),
            Candidate::Invalid(_) => WireText::from("invalid"),
            Candidate::Valid(_) => WireText::from("valid"),
        }
    }
}

impl Candidate<Record> {
    /// The `(state, value)` pair the original returns.
    pub fn to_value(&self) -> Record {
        let value = match self {
            Candidate::Unset => Record::Null,
            Candidate::Invalid(raw) => raw.clone(),
            Candidate::Valid(number) => Record::Float(*number),
        };
        Record::Array(vec![
            <Record as VerdictValue>::text(self.state_text()),
            value,
        ])
    }
}

/// `rubric_candidate(label, raw)`: the single predicate for a ladder slot. `OverflowError` (an `int` beyond the
/// double range) is not a rejection: it escapes, as in the original.
pub fn rubric_candidate(raw: &Record) -> Result<Candidate, NumberError> {
    candidate(raw).map_err(VerdictError::into_exception)
}

fn candidate<V: VerdictValue>(raw: &V) -> Result<Candidate<V>, VerdictError> {
    if raw.type_name() == "NoneType" {
        return Ok(Candidate::Unset);
    }
    if raw.type_name() == "bool" {
        return Ok(Candidate::Invalid(raw.clone()));
    }
    let number = match raw.to_float() {
        Ok(number) => number,
        Err(error) if error.is_type_or_value_error() => return Ok(Candidate::Invalid(raw.clone())),
        Err(error) => return Err(error.into()),
    };
    if !number.is_finite() {
        return Ok(Candidate::Invalid(raw.clone()));
    }
    if number <= 0.0 {
        return Ok(Candidate::Invalid(V::float(number)?));
    }
    Ok(Candidate::Valid(number))
}

/// `_finite_measure(raw)`: `(ok, value)` of a measurement.
pub fn finite_measure(raw: &Record) -> Result<(bool, Option<f64>), NumberError> {
    finite_value(raw)
}

fn finite_value<V: VerdictValue>(raw: &V) -> Result<(bool, Option<f64>), NumberError> {
    if matches!(raw.type_name(), "NoneType" | "bool") {
        return Ok((false, None));
    }
    let number = match raw.to_float() {
        Ok(number) => number,
        Err(error) if error.is_type_or_value_error() => return Ok((false, None)),
        Err(error) => return Err(error),
    };
    if number.is_nan() || number.is_infinite() {
        return Ok((false, None));
    }
    Ok((true, Some(number)))
}

// ── D3: CLI input contract ──────────────────────────────────────────────────────

/// The arguments `_validate_cli` takes, untyped as the API passes them.
#[derive(Clone, Debug)]
pub struct CliArguments<V = Record> {
    pub authority: V,
    pub reference_tps: V,
    pub target_tps: V,
    pub tolerance: V,
    pub node_vram_gib: V,
    pub balance_tol: V,
    pub spec_declared: V,
}

impl Default for CliArguments {
    /// The defaults of the self-test helper `_st_opts` (which are also the CLI defaults).
    fn default() -> Self {
        CliArguments {
            authority: Record::String("weak".to_owned().into()),
            reference_tps: Record::Null,
            target_tps: Record::Null,
            tolerance: Record::Float(0.15),
            node_vram_gib: Record::Null,
            balance_tol: Record::Float(0.10),
            spec_declared: Record::String("unknown".to_owned().into()),
        }
    }
}

/// The validated option object in its field order.
pub fn validate_cli(arguments: &CliArguments) -> Result<(Record, Vec<WireText>), NumberError> {
    validate_cli_record(arguments).map(|(options, errors)| (options.into_open(), errors))
}

pub(crate) fn validate_cli_record(
    arguments: &CliArguments,
) -> Result<(VerdictDocument, Vec<WireText>), NumberError> {
    let native = || -> Option<CliArguments<Value>> {
        Some(CliArguments {
            authority: arguments.authority.project()?,
            reference_tps: arguments.reference_tps.project()?,
            target_tps: arguments.target_tps.project()?,
            tolerance: arguments.tolerance.project()?,
            node_vram_gib: arguments.node_vram_gib.project()?,
            balance_tol: arguments.balance_tol.project()?,
            spec_declared: arguments.spec_declared.project()?,
        })
    };
    if let Some(arguments) = native() {
        match validate_values(&arguments) {
            Ok((value, errors)) => return Ok((VerdictDocument::Native(value), errors)),
            Err(VerdictError::Input(error)) => return Err(error),
            Err(VerdictError::OutsideJson) => {}
        }
    }
    let (value, errors) = validate_values(arguments).map_err(VerdictError::into_exception)?;
    Ok((VerdictDocument::Open(value), errors))
}

/// `_validate_cli`: the options and the (possibly empty) list of input errors.
fn validate_values<V: VerdictValue>(
    arguments: &CliArguments<V>,
) -> Result<(V, Vec<WireText>), VerdictError> {
    let mut errors: Vec<WireText> = Vec::new();
    let authority = &arguments.authority;
    let selected = Authority::read(|name| authority.equals_text(name));
    let r = |value: &V| wire_text(&value.repr());

    if selected.is_none() {
        errors.push(message(&[
            &WireText::from("--authority 는 "),
            &t(&AUTHORITIES.join("|")),
            &WireText::from(" 중 하나여야 한다(받은 값: "),
            &r(authority),
            &WireText::from(")"),
        ]));
    }
    if selected == Some(Authority::Explore) && arguments.target_tps.type_name() != "NoneType" {
        errors.push(WireText::from("--authority explore 인데 --target-tps 가 주어졌다 — explore 는 정의상 **목표를 세우지 않는 상태**다(모순). 목표를 세우려면 --authority explicit 을 쓰라."));
    }
    if selected == Some(Authority::Explicit) && arguments.target_tps.type_name() == "NoneType" {
        errors.push(WireText::from("--authority explicit 인데 --target-tps 부재 — 명시적 권한은 사용자 목표(c)를 정본으로 요구한다(fail-closed)."));
    }
    for (flag, raw) in [
        ("--target-tps", &arguments.target_tps),
        ("--reference-tps", &arguments.reference_tps),
    ] {
        if raw.type_name() == "NoneType" {
            continue;
        }
        if !matches!(candidate(raw)?, Candidate::Valid(_)) {
            errors.push(message(&[
                &t(flag),
                &WireText::from("="),
                &r(raw),
                &WireText::from(" 은 루브릭이 될 수 없다(유한 양수 아님) — 이 값이 정본으로 낙찰되면 floor=0 인 **공허 PASS**(어떤 측정치도 통과)가 만들어진다. 목표 미설정(광범위 탐색)을 원하면 `--authority explore` 를 쓰고 --target-tps 는 넘기지 마십시오."),
            ]));
        }
    }

    let (tolerance_ok, tolerance_value) = finite_value(&arguments.tolerance)?;
    let tolerance = match tolerance_value {
        Some(value) if tolerance_ok && (0.0..1.0).contains(&value) => Some(value),
        _ => {
            errors.push(message(&[
                &WireText::from("--tolerance="),
                &r(&arguments.tolerance),
                &WireText::from(" 는 0 ≤ tol < 1 이어야 한다 — tol=1 이면 floor=primary×0=0 이라 루브릭 값과 무관하게 **공허 PASS** 가 된다(같은 결함의 두 번째 입구)."),
            ]));
            None
        }
    };

    if !one_of(&arguments.spec_declared, &SPEC_DECLARED) {
        errors.push(message(&[
            &WireText::from("--spec-declared 는 "),
            &t(&SPEC_DECLARED.join("|")),
            &WireText::from(" 중 하나여야 한다(받은 값: "),
            &r(&arguments.spec_declared),
            &WireText::from(")"),
        ]));
    }

    let mut node_values: Option<Vec<f64>> = None;
    if arguments.node_vram_gib.is_truthy() {
        let text = arguments.node_vram_gib.display_text();
        let mut parsed = Vec::new();
        let mut failed = false;
        for piece in split_on(&text, ',') {
            if piece.strip().is_empty() {
                continue;
            }
            match float_from_code_points(piece.code_points()) {
                Ok(number) => parsed.push(number),
                Err(_) => {
                    failed = true;
                    break;
                }
            }
        }
        if failed {
            errors.push(message(&[
                &WireText::from("--node-vram-gib 파싱 실패: "),
                &r(&arguments.node_vram_gib),
            ]));
        } else if parsed.len() < 2 {
            errors.push(WireText::from(
                "--node-vram-gib 은 2개 이상 노드값 필요(멀티노드 전용)",
            ));
        } else {
            node_values = Some(parsed);
        }
    }

    let node_vram = match node_values {
        Some(values) => V::list(
            values
                .into_iter()
                .map(V::float)
                .collect::<Result<Vec<_>, _>>()?,
        ),
        None => V::null(),
    };
    let opts = V::object([
        (WireText::from("authority"), authority.clone()),
        (
            WireText::from("reference_tps"),
            arguments.reference_tps.clone(),
        ),
        (WireText::from("target_tps"), arguments.target_tps.clone()),
        (
            WireText::from("tolerance"),
            tolerance.map(V::float).transpose()?.unwrap_or_else(V::null),
        ),
        (WireText::from("node_vram"), node_vram),
        (WireText::from("balance_tol"), arguments.balance_tol.clone()),
        (
            WireText::from("spec_declared"),
            arguments.spec_declared.clone(),
        ),
    ]);
    Ok((opts, errors))
}

fn split_on(text: &WireText, separator: char) -> Vec<WireText> {
    let mut pieces = vec![Vec::new()];
    for point in text.code_points() {
        if point == u32::from(separator) {
            pieces.push(Vec::new());
        } else {
            pieces.last_mut().expect("never empty").push(point);
        }
    }
    pieces.into_iter().map(WireText::from_code_points).collect()
}

enum VerdictError {
    Input(NumberError),
    OutsideJson,
}

impl VerdictError {
    fn into_exception(self) -> NumberError {
        match self {
            Self::Input(error) => error,
            Self::OutsideJson => unreachable!("historical verdict accepts extended numbers"),
        }
    }
}

impl From<NumberError> for VerdictError {
    fn from(error: NumberError) -> Self {
        Self::Input(error)
    }
}

trait VerdictValue: Clone + 'static {
    fn null_ref() -> &'static Self;
    fn null() -> Self;
    fn boolean(value: bool) -> Self;
    fn integer(value: i64) -> Self;
    fn list(items: Vec<Self>) -> Self;
    fn text(text: WireText) -> Self;
    fn string(text: &str) -> Self {
        Self::text(wire_text(text))
    }
    fn from_number(number: RecordNumber) -> Result<Self, VerdictError>;
    fn float(value: f64) -> Result<Self, VerdictError> {
        Self::from_number(RecordNumber::Float(value))
    }
    fn object<const N: usize>(items: [(WireText, Self); N]) -> Self;
    fn number(&self) -> Option<RecordNumber>;
    fn field(&self, key: &str) -> Option<&Self>;
    fn set_field(&mut self, key: WireText, value: Self);
    fn push_field_list(&mut self, key: &str, value: Self);
    fn elements(&self) -> Result<Vec<Self>, NumberError>;
    fn repr(&self) -> String;
    fn type_name(&self) -> &'static str;
    fn is_truthy(&self) -> bool;
    fn equals_text(&self, label: &str) -> bool;
    fn display_text(&self) -> WireText;
    fn as_field(&self) -> JsonField<'_>;
    fn to_float(&self) -> Result<f64, NumberError>;
    fn required(&self, key: &str) -> Result<&Self, NumberError>;
}

impl VerdictValue for Value {
    fn null_ref() -> &'static Self {
        &Value::Null
    }
    fn null() -> Self {
        Value::Null
    }
    fn boolean(value: bool) -> Self {
        Self::Bool(value)
    }
    fn integer(value: i64) -> Self {
        Self::from(value)
    }
    fn list(items: Vec<Self>) -> Self {
        Self::Array(items)
    }
    fn text(text: WireText) -> Self {
        Self::String(
            text.to_utf8()
                .expect("native verdict only contains Unicode text"),
        )
    }
    fn string(text: &str) -> Self {
        Self::String(text.to_owned())
    }
    fn from_number(number: RecordNumber) -> Result<Self, VerdictError> {
        use num_traits::ToPrimitive;
        match number {
            RecordNumber::Int(integer) => integer
                .to_i64()
                .map(Number::from)
                .or_else(|| integer.to_u64().map(Number::from)),
            RecordNumber::Float(number) => Number::from_f64(number),
        }
        .map(Self::Number)
        .ok_or(VerdictError::OutsideJson)
    }
    fn object<const N: usize>(items: [(WireText, Self); N]) -> Self {
        Self::Object(
            items
                .into_iter()
                .map(|(key, value)| (key.to_utf8().expect("verdict field name"), value))
                .collect::<Map<_, _>>(),
        )
    }
    fn number(&self) -> Option<RecordNumber> {
        self.as_field().number()
    }
    fn field(&self, key: &str) -> Option<&Self> {
        self.get(key)
    }
    fn set_field(&mut self, key: WireText, value: Self) {
        self.as_object_mut()
            .expect("verdict record")
            .insert(key.to_utf8().expect("verdict field name"), value);
    }
    fn push_field_list(&mut self, key: &str, value: Self) {
        if let Some(values) = self.get_mut(key).and_then(Value::as_array_mut) {
            values.push(value);
        }
    }
    fn elements(&self) -> Result<Vec<Self>, NumberError> {
        match self {
            Self::Array(items) => Ok(items.clone()),
            Self::Object(map) => Ok(map.keys().cloned().map(Self::String).collect()),
            Self::String(text) => Ok(text
                .chars()
                .map(|ch| Self::String(ch.to_string()))
                .collect()),
            other => Err(not_iterable(other.type_name())),
        }
    }
    fn repr(&self) -> String {
        self.as_field().repr()
    }
    fn type_name(&self) -> &'static str {
        policy_publisher::json::type_name(self)
    }
    fn is_truthy(&self) -> bool {
        policy_gate::completion_gate::truthy(Some(self))
    }
    fn equals_text(&self, label: &str) -> bool {
        self.as_str() == Some(label)
    }
    fn display_text(&self) -> WireText {
        crate::report_support::display_json(self).into()
    }
    fn as_field(&self) -> JsonField<'_> {
        JsonField::Native(self)
    }
    fn to_float(&self) -> Result<f64, NumberError> {
        match self {
            Self::Bool(flag) => Ok(f64::from(u8::from(*flag))),
            Self::Number(number) => Ok(number.as_f64().expect("finite JSON number")),
            Self::String(text) => float_from_text(text),
            other => Err(NumberError::new(
                "TypeError",
                format!(
                    "float() argument must be a string or a real number, not '{}'",
                    other.type_name()
                ),
            )),
        }
    }
    fn required(&self, key: &str) -> Result<&Self, NumberError> {
        let message = match self {
            Self::Object(map) => {
                return map
                    .get(key)
                    .ok_or_else(|| NumberError::new("KeyError", wire_text(key).repr()))
            }
            Self::Array(_) => "list indices must be integers or slices, not str".into(),
            Self::String(_) => "string indices must be integers, not 'str'".into(),
            other => format!("'{}' object is not subscriptable", other.type_name()),
        };
        Err(NumberError::new("TypeError", message))
    }
}

impl VerdictValue for Record {
    fn null_ref() -> &'static Self {
        &Self::Null
    }

    fn null() -> Self {
        Self::Null
    }

    fn boolean(value: bool) -> Self {
        Self::Bool(value)
    }

    fn integer(value: i64) -> Self {
        Self::Integer(value.to_string())
    }

    fn list(items: Vec<Self>) -> Self {
        Self::Array(items)
    }

    fn text(text: WireText) -> Self {
        crate::report_support::ReportValue::from_text(text)
    }

    fn from_number(number: RecordNumber) -> Result<Self, VerdictError> {
        Ok(match number {
            RecordNumber::Int(number) => Self::Integer(number.to_string()),
            RecordNumber::Float(number) => Self::Float(number),
        })
    }

    fn object<const N: usize>(items: [(WireText, Self); N]) -> Self {
        Self::Object(
            items
                .into_iter()
                .map(|(key, value)| (Text::from_code_points(key.code_points().collect()), value))
                .collect(),
        )
    }

    fn number(&self) -> Option<RecordNumber> {
        self.as_field().number()
    }

    fn field(&self, key: &str) -> Option<&Self> {
        self.get(key)
    }

    fn set_field(&mut self, key: WireText, value: Self) {
        let Self::Object(fields) = self else {
            unreachable!("verdict record");
        };
        if let Some((_, previous)) = fields
            .iter_mut()
            .find(|(name, _)| name.code_points().eq(key.code_points()))
        {
            *previous = value;
        } else {
            fields.push((Text::from_code_points(key.code_points().collect()), value));
        }
    }

    fn push_field_list(&mut self, key: &str, value: Self) {
        let Self::Object(fields) = self else {
            unreachable!("verdict record");
        };
        if let Some((_, Self::Array(items))) = fields
            .iter_mut()
            .find(|(name, _)| name.as_str() == Some(key))
        {
            items.push(value);
        }
    }

    fn elements(&self) -> Result<Vec<Self>, NumberError> {
        crate::report_support::ReportValue::items(self)
            .map(|items| items.into_owned())
            .map_err(|_| not_iterable(self.type_name()))
    }

    fn repr(&self) -> String {
        Record::repr(self)
    }

    fn type_name(&self) -> &'static str {
        Record::type_name(self)
    }

    fn is_truthy(&self) -> bool {
        self.as_field().truthy()
    }

    fn equals_text(&self, label: &str) -> bool {
        self.as_field().text_is(label)
    }

    fn display_text(&self) -> WireText {
        self.as_field().display_text().into()
    }

    fn as_field(&self) -> JsonField<'_> {
        JsonField::Open(self)
    }

    fn to_float(&self) -> Result<f64, NumberError> {
        self.as_field().coerce_float()
    }

    fn required(&self, key: &str) -> Result<&Self, NumberError> {
        crate::report_support::ReportValue::required(self, key)
            .map_err(|error| NumberError::new(error.class(), error.message()))
    }
}

fn not_iterable(type_name: &str) -> NumberError {
    NumberError::new("TypeError", format!("'{type_name}' object is not iterable"))
}

fn field_or_none<'a, V: VerdictValue + 'static>(
    document: &'a V,
    key: &str,
) -> Result<&'a V, NumberError> {
    let value = document;
    if value.type_name() != "dict" {
        return Err(NumberError::new(
            "AttributeError",
            format!("'{}' object has no attribute 'get'", value.type_name()),
        ));
    }
    Ok(value.field(key).unwrap_or_else(|| V::null_ref()))
}

fn required<'a, V: VerdictValue>(document: &'a V, key: &str) -> Result<&'a V, NumberError> {
    document.required(key)
}

fn display<V: VerdictValue>(value: &V) -> WireText {
    value.display_text()
}

fn equals_label<V: VerdictValue>(value: &V, label: &str) -> bool {
    value.equals_text(label)
}

fn one_of<V: VerdictValue>(value: &V, names: &[&str]) -> bool {
    names.iter().any(|label| value.equals_text(label))
}

fn positive<V: VerdictValue>(value: &V) -> bool {
    use num_bigint::Sign;
    match value.number() {
        Some(RecordNumber::Int(number)) => number.sign() == Sign::Plus,
        Some(RecordNumber::Float(number)) => number > 0.0,
        None => false,
    }
}

#[derive(Clone, Copy)]
enum Compare {
    Less,
    LessEqual,
    Greater,
}

impl Compare {
    fn symbol(self) -> &'static str {
        match self {
            Self::Less => "<",
            Self::LessEqual => "<=",
            Self::Greater => ">",
        }
    }
}

fn compare_values<V: VerdictValue>(op: Compare, left: &V, right: &V) -> Result<bool, NumberError> {
    let order = if let (Some(left), Some(right)) = (left.number(), right.number()) {
        left.order(&right)
    } else if let (Some(left), Some(right)) = (
        left.as_field().text_points(),
        right.as_field().text_points(),
    ) {
        Some(left.code_points().cmp(right.code_points()))
    } else {
        return Err(NumberError::new(
            "TypeError",
            format!(
                "'{}' not supported between instances of '{}' and '{}'",
                op.symbol(),
                left.type_name(),
                right.type_name()
            ),
        ));
    };
    Ok(order.is_some_and(|order| match op {
        Compare::Less => order.is_lt(),
        Compare::LessEqual => order.is_le(),
        Compare::Greater => order.is_gt(),
    }))
}

fn arithmetic_error(operator: &str, left: &str, right: &str) -> NumberError {
    NumberError::new(
        "TypeError",
        format!("unsupported operand type(s) for {operator}: '{left}' and '{right}'"),
    )
}

fn multiply_values<V: VerdictValue>(left: &V, right: &V) -> Result<V, VerdictError> {
    let number = match (left.number(), right.number()) {
        (Some(RecordNumber::Int(a)), Some(RecordNumber::Int(b))) => RecordNumber::Int(a * b),
        (Some(a), Some(b)) => RecordNumber::Float(a.to_f64()? * b.to_f64()?),
        _ => {
            let (left, right) = (left.type_name(), right.type_name());
            if (matches!(left, "str" | "list") && right == "float")
                || (matches!(right, "str" | "list") && left == "float")
            {
                return Err(NumberError::new(
                    "TypeError",
                    "can't multiply sequence by non-int of type 'float'",
                )
                .into());
            }
            return Err(arithmetic_error("*", left, right).into());
        }
    };
    V::from_number(number)
}

fn subtract_values<V: VerdictValue>(left: &V, right: &V) -> Result<V, VerdictError> {
    let number = match (left.number(), right.number()) {
        (Some(RecordNumber::Int(a)), Some(RecordNumber::Int(b))) => RecordNumber::Int(a - b),
        (Some(a), Some(b)) => RecordNumber::Float(a.to_f64()? - b.to_f64()?),
        _ => return Err(arithmetic_error("-", left.type_name(), right.type_name()).into()),
    };
    V::from_number(number)
}

fn divide_values<V: VerdictValue>(left: &V, right: &V) -> Result<f64, NumberError> {
    let (Some(a), Some(b)) = (left.number(), right.number()) else {
        return Err(arithmetic_error("/", left.type_name(), right.type_name()));
    };
    let (a, b) = (a.to_f64()?, b.to_f64()?);
    if b == 0.0 {
        return Err(NumberError::new(
            "ZeroDivisionError",
            "float division by zero",
        ));
    }
    Ok(a / b)
}

fn format_percent<V: VerdictValue>(value: &V, places: u32) -> Result<String, NumberError> {
    let number = value.number().ok_or_else(|| {
        NumberError::new(
            "TypeError",
            format!("must be real number, not {}", value.type_name()),
        )
    })?;
    Ok(format_fixed_decimal(number.to_f64()?, places))
}

pub(crate) fn compute_verdict(
    measured: &VerdictDocument,
    roofline: &VerdictDocument,
    opts: &VerdictDocument,
) -> Result<VerdictDocument, NumberError> {
    if let (
        VerdictDocument::Native(measured),
        VerdictDocument::Native(roofline),
        VerdictDocument::Native(opts),
    ) = (measured, roofline, opts)
    {
        match evaluate_verdict(measured, roofline, opts) {
            Ok(verdict) => return Ok(VerdictDocument::Native(verdict)),
            Err(VerdictError::Input(error)) => return Err(error),
            Err(VerdictError::OutsideJson) => {}
        }
    }
    evaluate_verdict(
        &measured.clone().into_open(),
        &roofline.clone().into_open(),
        &opts.clone().into_open(),
    )
    .map(VerdictDocument::Open)
    .map_err(VerdictError::into_exception)
}

/// The verdict at the ordered library and JSONL boundary.
pub fn build_verdict(
    measured: &Record,
    roofline: &Record,
    opts: &Record,
) -> Result<Record, NumberError> {
    evaluate_verdict(measured, roofline, opts).map_err(VerdictError::into_exception)
}

/// The declaration and provenance record.
pub fn resolve_spec_axis(
    spec_declared: &Record,
    roofline: &Record,
    measured: &Record,
) -> Result<Record, NumberError> {
    spec_axis(spec_declared, roofline, measured).map_err(VerdictError::into_exception)
}

// ── spec axis ───────────────────────────────────────────────────────────────────

use crate::roofline::AcceptanceLength;
/// `roofline.accept_len_state`, re-exported where the verdict uses it.
pub use crate::roofline::{accept_len_state, AcceptLenState};

/// `resolve_spec_axis`: the declaration × `accept_len` provenance → the physical limit and any gap.
fn spec_axis<V: VerdictValue>(
    spec_declared: &V,
    roofline: &V,
    measured: &V,
) -> Result<V, VerdictError> {
    let source = field_or_none(roofline, "accept_len_source")?;
    let raw = field_or_none(roofline, "accept_len")?;
    let state = AcceptanceLength::read(raw.as_field())?;
    let measured_spec_on = field_or_none(measured, "spec_on")?.is_truthy();
    let source_has_value = one_of(source, &ACCEPT_LEN_VALUE_SOURCES);
    let value = match state {
        AcceptanceLength::Valid(number) => Some(number),
        _ => None,
    };
    let has_value = source_has_value && value.is_some();
    let r = |v: &V| wire_text(&v.repr());
    let mut axis = V::object([
        (WireText::from("declared"), spec_declared.clone()),
        (WireText::from("accept_len"), raw.clone()),
        (WireText::from("accept_len_source"), source.clone()),
        (
            WireText::from("accept_len_evidence"),
            field_or_none(roofline, "accept_len_evidence")?.clone(),
        ),
        (
            WireText::from("measured_spec_on"),
            V::boolean(measured_spec_on),
        ),
        (WireText::from("limit"), V::null()),
        (WireText::from("basis"), V::null()),
        (WireText::from("missing"), V::boolean(false)),
        (WireText::from("mismatch"), V::null()),
    ]);
    if equals_label(spec_declared, "on") {
        if has_value {
            axis.set_field(WireText::from("limit"), V::text(WireText::from("R_token")));
            axis.set_field(
                WireText::from("basis"),
                V::text(message(&[
                    &WireText::from("spec 선언 on ∧ accept_len 출처="),
                    &display(source),
                ])),
            );
        } else {
            axis.set_field(WireText::from("missing"), V::boolean(true));
            let why = if !one_of(source, &ACCEPT_LEN_SOURCES) {
                WireText::from(
                    "roofline.accept_len_source 부재(구세대 산출물 — 값의 출처를 말하지 못한다)",
                )
            } else if source_has_value {
                message(&[
                    &WireText::from("accept_len="),
                    &r(raw),
                    &WireText::from(" 무효(유한 ∧ ≥1 아님)"),
                ])
            } else {
                message(&[
                    &WireText::from("accept_len 출처="),
                    &display(source),
                    &WireText::from("(실측·명시 없음)"),
                ])
            };
            axis.set_field(
                WireText::from("basis"),
                V::text(message(&[&WireText::from("spec 선언 on 인데 "), &why])),
            );
        }
    } else if equals_label(spec_declared, "off") {
        if measured_spec_on {
            axis.set_field(WireText::from("limit"), V::text(WireText::from("R_token")));
            axis.set_field(
                WireText::from("basis"),
                V::text(WireText::from("선언 off ↔ 실측 spec_on — 측정 우선")),
            );
            let accept = r(field_or_none(measured, "accept_len")?);
            axis.set_field(
                WireText::from("mismatch"),
                V::text(message(&[
                    &WireText::from("YES(declared=off · measured spec_on accept_len="),
                    &accept,
                    &WireText::from(")"),
                ])),
            );
        } else if has_value && value.is_some_and(|number| number > 1.0) {
            axis.set_field(WireText::from("limit"), V::text(WireText::from("R_fp")));
            axis.set_field(
                WireText::from("basis"),
                V::text(message(&[
                    &WireText::from("선언 off ∧ 실측 spec_off 인데 accept_len 출처="),
                    &display(source),
                    &WireText::from(" 값="),
                    &r(raw),
                    &WireText::from(" 이 R_token·expected_achievable 에 곱해졌다 — 상한은 R_fp"),
                ])),
            );
            axis.set_field(
                WireText::from("mismatch"),
                V::text(message(&[
                    &WireText::from("YES(declared=off · accept_len_source="),
                    &display(source),
                    &WireText::from(" accept_len="),
                    &r(raw),
                    &WireText::from(")"),
                ])),
            );
        } else {
            axis.set_field(WireText::from("limit"), V::text(WireText::from("R_fp")));
            axis.set_field(
                WireText::from("basis"),
                V::text(WireText::from(
                    "spec 미선언(off) — accept_len 1.0 이 정상(결손 아님)",
                )),
            );
        }
    } else {
        axis.set_field(
            WireText::from("limit"),
            V::text(if measured_spec_on {
                WireText::from("R_token")
            } else {
                WireText::from("R_fp")
            }),
        );
        axis.set_field(
            WireText::from("basis"),
            V::text(WireText::from(
                "spec 선언 지문 부재(unknown) — 종전 규율(measured.spec_on) 보존",
            )),
        );
    }
    Ok(axis)
}

// ── the ladder ──────────────────────────────────────────────────────────────────

struct Ladder<V> {
    /// Admitted candidates in priority order.
    admitted: Vec<(&'static str, f64)>,
    /// Every slot with its state, for the output.
    candidates: Vec<V>,
}

fn build_ladder<V: VerdictValue>(
    authority: Authority,
    reference_tps: &V,
    target_tps: &V,
    expected: &V,
) -> Result<Ladder<V>, VerdictError> {
    let reference = (SRC_E, Some(candidate(reference_tps)?));
    let expected = (SRC_EXPECTED, Some(candidate(expected)?));
    let slots = if authority == Authority::Explore {
        [reference, (SRC_C, None), expected]
    } else {
        let target = (SRC_C, Some(candidate(target_tps)?));
        if authority == Authority::Explicit {
            [target, reference, expected]
        } else {
            [reference, target, expected]
        }
    };
    let mut admitted = Vec::new();
    let mut candidates = Vec::new();
    for (label, state) in slots {
        let mut entry = V::object([(WireText::from("source"), V::text(source_text(label)))]);
        match state {
            None => entry.set_field(
                WireText::from("state"),
                V::text(WireText::from("absent-by-authority")),
            ),
            Some(candidate) => {
                entry.set_field(WireText::from("state"), V::text(candidate.state_text()));
                match candidate {
                    Candidate::Valid(value) => {
                        admitted.push((label, value));
                        entry.set_field(WireText::from("value"), V::float(value)?);
                    }
                    Candidate::Invalid(value) => entry.set_field(WireText::from("value"), value),
                    Candidate::Unset => {}
                }
            }
        }
        candidates.push(entry);
    }
    Ok(Ladder {
        admitted,
        candidates,
    })
}

// ── build_verdict ───────────────────────────────────────────────────────────────

/// `dict(base)` followed by `.update(extra)`: existing keys keep their position, new keys are appended.
fn updated<V: VerdictValue, const N: usize>(mut map: V, extra: [(WireText, V); N]) -> V {
    for (key, value) in extra {
        map.set_field(key, value);
    }
    map
}

fn rounded<V: VerdictValue>(number: f64, places: u32) -> Result<V, VerdictError> {
    V::float(round_to_places(number, places))
}

/// The verdict object for validated options. Raises what the original raises on odd documents.
fn evaluate_verdict<V: VerdictValue>(
    measured: &V,
    roofline: &V,
    opts: &V,
) -> Result<V, VerdictError> {
    let authority = required(opts, "authority")?;
    let tolerance = required(opts, "tolerance")?;
    let e_search = opts
        .field("e_search")
        .cloned()
        .unwrap_or_else(|| V::string("no"));

    let (measure_ok, measure) = finite_value(field_or_none(measured, "decode_tps")?)?;
    let spec_on = field_or_none(measured, "spec_on")?.is_truthy();
    let accept_measured = field_or_none(measured, "accept_len")?.clone();
    let r_fp = field_or_none(roofline, "R_fp")?.clone();
    let r_token = field_or_none(roofline, "R_token")?.clone();
    let expected = field_or_none(roofline, "expected_achievable")?.clone();

    if !field_or_none(measured, "measurement_ok")?.is_truthy() || !measure_ok {
        let reason = message(&[
            &WireText::from("측정 실패(completed="),
            &display(field_or_none(measured, "completed")?),
            &WireText::from(" failed="),
            &display(field_or_none(measured, "failed")?),
            &WireText::from(" decode_tps="),
            &wire_text(&field_or_none(measured, "decode_tps")?.repr()),
            &WireText::from(") — 재측정 필요"),
        ]);
        return Ok(V::object([
            (
                WireText::from("verdict"),
                V::text(WireText::from("INVALID")),
            ),
            (WireText::from("failure_axis"), V::null()),
            (WireText::from("structural_or_strategy"), V::null()),
            (WireText::from("reason"), V::text(reason)),
            (
                WireText::from("measured_decode_tps"),
                field_or_none(measured, "decode_tps")?.clone(),
            ),
            (WireText::from("rubric"), V::null()),
            (WireText::from("reason_code"), V::null()),
            (WireText::from("e_search"), e_search),
        ]));
    }
    let measure = measure.expect("ok implies a value");

    let reference_tps = required(opts, "reference_tps")?;
    let target_tps = required(opts, "target_tps")?;
    let selected = Authority::read(|name| authority.equals_text(name));
    // Unrecognized authority is rejected after candidate evaluation, which can raise first.
    let mut ladder = build_ladder(
        selected.unwrap_or(Authority::Weak),
        reference_tps,
        target_tps,
        &expected,
    )?;
    let explore = selected == Some(Authority::Explore);
    let loop_until_done = !explore;
    let target_c_out = if explore {
        V::null()
    } else {
        required(opts, "target_tps")?.clone()
    };

    let mut rubric_common = V::object([
        (WireText::from("tolerance"), tolerance.clone()),
        (WireText::from("R_fp"), r_fp.clone()),
        (WireText::from("R_token"), r_token.clone()),
        (WireText::from("expected_achievable"), expected.clone()),
        (
            WireText::from("reference_E"),
            required(opts, "reference_tps")?.clone(),
        ),
        (WireText::from("target_c"), target_c_out),
        (WireText::from("authority"), authority.clone()),
    ]);
    let Some(selected) = selected else {
        return Err(match authority.type_name() {
            "list" | "dict" => NumberError::new(
                "TypeError",
                format!("unhashable type: '{}'", authority.type_name()),
            ),
            _ => NumberError::new("KeyError", authority.repr()),
        }
        .into());
    };
    rubric_common.set_field(WireText::from("authority_note"), V::string(selected.note()));
    rubric_common.set_field(
        WireText::from("loop_until_done"),
        V::boolean(loop_until_done),
    );
    rubric_common.set_field(
        WireText::from("candidates"),
        V::list(std::mem::take(&mut ladder.candidates)),
    );

    let spec_declared = opts
        .field("spec_declared")
        .cloned()
        .unwrap_or_else(|| V::string("unknown"));
    let spec_axis = spec_axis(&spec_declared, roofline, measured)?;
    let axis_text = |key: &str| spec_axis.field(key).cloned().unwrap_or_else(V::null);
    // read what the next steps need, then hand the axis itself to the rubric
    let axis_missing = axis_text("missing");
    let axis_basis = if axis_missing.is_truthy() {
        axis_text("basis")
    } else {
        V::null()
    };
    let axis_limit = axis_text("limit");
    rubric_common.set_field(WireText::from("spec_axis"), spec_axis);

    if axis_missing.is_truthy() {
        let rubric = updated(
            rubric_common,
            [
                (WireText::from("primary"), V::null()),
                (WireText::from("source"), V::null()),
                (WireText::from("floor"), V::null()),
                (WireText::from("ratio_M_over_primary"), V::null()),
            ],
        );
        let reason = message(&[
            &WireText::from("루브릭 못 세움("),
            &t(REASON_SPEC_ACCEPT_LEN_MISSING),
            &WireText::from("): "),
            &display(&axis_basis),
            &WireText::from(". accept_len 은 R_token 과 expected_achievable(= realistic_fraction × accept_len × R_fp) 양쪽에 곱해지므로 1.0 으로 메우면 물리 상한과 합격선이 함께 내려간다 — 자동 대체하지 않는다."),
        ]);
        return Ok(V::object([
            (WireText::from("verdict"), V::text(WireText::from("NEEDS_RUBRIC"))),
            (WireText::from("failure_axis"), V::text(WireText::from("establish"))),
            (WireText::from("reason_code"), V::string(REASON_SPEC_ACCEPT_LEN_MISSING)),
            (WireText::from("structural_or_strategy"), V::null()),
            (WireText::from("reason"), V::text(reason)),
            (WireText::from("measured_decode_tps"), V::float(measure)?),
            (WireText::from("measured_spec_on"), V::boolean(spec_on)),
            (WireText::from("measured_accept_len"), accept_measured),
            (WireText::from("rubric"), rubric),
            (WireText::from("authority"), authority.clone()),
            (WireText::from("e_search"), e_search),
            (WireText::from("ask_user"), V::text(WireText::from("spec(speculative) 이 선언된 서빙인데 accept_len 실측이 없습니다. 판정 레벨의 측정이 수용길이를 싣도록 재측정하거나(lite 레그 `vllm bench serve` 의 spec_decode_acceptance_length), 값을 알고 있으면 `judge_bench.sh --accept-len L` 로 명시하세요(출처는 declared 로 기록됩니다)."))),
        ]));
    }

    if ladder.admitted.is_empty() {
        let rubric = updated(
            rubric_common,
            [
                (WireText::from("primary"), V::null()),
                (WireText::from("source"), V::null()),
                (WireText::from("floor"), V::null()),
                (WireText::from("ratio_M_over_primary"), V::null()),
            ],
        );
        let ask = message(&[
            &WireText::from("동일 HW("),
            &display(field_or_none(roofline, "gpu_model")?),
            &WireText::from(", tp="),
            &display(field_or_none(roofline, "tp")?),
            &WireText::from(")에서 이 모델의 정상 디코드 t/s 레퍼런스를 제공해 주세요."),
        ]);
        return Ok(V::object([
            (WireText::from("verdict"), V::text(WireText::from("NEEDS_RUBRIC"))),
            (WireText::from("failure_axis"), V::text(WireText::from("establish"))),
            (WireText::from("structural_or_strategy"), V::null()),
            (WireText::from("reason"), V::text(WireText::from("루브릭 못 세움: 사다리의 유효 후보가 없다(부재 또는 invalid) → (c) 사용자 백스톱 필요"))),
            (WireText::from("reason_code"), V::null()),
            (WireText::from("measured_decode_tps"), V::float(measure)?),
            (WireText::from("rubric"), rubric),
            (WireText::from("authority"), authority.clone()),
            (WireText::from("e_search"), e_search),
            (WireText::from("ask_user"), V::text(ask)),
        ]));
    }

    let (primary_source, primary) = ladder.admitted[0];
    let limit_is_token = equals_label(&axis_limit, "R_token");
    let physical_limit = if limit_is_token {
        r_token.clone()
    } else {
        r_fp.clone()
    };
    let limit_source = if limit_is_token {
        WireText::from("R_token(spec on)")
    } else {
        WireText::from("R_fp(spec off)")
    };
    let mut physical = V::object([
        (
            WireText::from("limit_source"),
            V::text(limit_source.clone()),
        ),
        (WireText::from("limit_tps"), physical_limit.clone()),
        (WireText::from("exceeds"), V::boolean(false)),
        (WireText::from("required_bandwidth_gbps"), V::null()),
    ]);
    let primary_value = V::float(primary)?;
    if positive(&physical_limit)
        && compare_values(Compare::Greater, &primary_value, &physical_limit)?
    {
        physical.set_field(WireText::from("exceeds"), V::boolean(true));
        let bandwidth = field_or_none(roofline, "bandwidth_gbps")?;
        if positive(bandwidth) {
            let product = multiply_values(bandwidth, &primary_value)?;
            let required = divide_values(&product, &physical_limit)?;
            physical.set_field(
                WireText::from("required_bandwidth_gbps"),
                rounded(required, 1)?,
            );
        }
        let rubric = updated(
            rubric_common,
            [
                (WireText::from("primary"), primary_value.clone()),
                (
                    WireText::from("source"),
                    V::text(source_text(primary_source)),
                ),
                (WireText::from("floor"), V::null()),
                (WireText::from("ratio_M_over_primary"), V::null()),
                (WireText::from("physical"), physical.clone()),
            ],
        );
        let required = physical
            .field("required_bandwidth_gbps")
            .cloned()
            .unwrap_or_else(V::null);
        let required_text = if required.is_truthy() {
            message(&[
                &WireText::from(" — 달성하려면 "),
                &display(&required),
                &WireText::from(" GB/s 가 필요하나 이 HW 는 "),
                &display(field_or_none(roofline, "bandwidth_gbps")?),
                &WireText::from(" GB/s 다"),
            ])
        } else {
            WireText::default()
        };
        let reason = message(&[
            &WireText::from("루브릭 못 세움(물리 초과): 정본 문턱 "),
            &float_text(primary),
            &WireText::from(" t/s ["),
            &source_text(primary_source),
            &WireText::from("] 가 이 구성의 물리 상한 "),
            &display(&physical_limit),
            &WireText::from(" t/s ["),
            &limit_source,
            &WireText::from("] 를 넘는다"),
            &required_text,
            &WireText::from(
                ". 도달 불가능한 문턱으로 낸 REFUTE 는 측정이 아니라 루브릭의 결함이다.",
            ),
        ]);
        let ask = message(&[
            &WireText::from("문턱 "),
            &float_text(primary),
            &WireText::from(" t/s 의 출처가 **이 구성과 like-with-like** 인지 확인해 주세요 (같은 모델·HW 라도 양자화 범위·커널 백엔드가 다르면 active 바이트가 달라져 루프라인이 달라집니다). like-with-like 수치가 없으면 --e-search empty 로 재판정하세요."),
        ]);
        return Ok(V::object([
            (
                WireText::from("verdict"),
                V::text(WireText::from("NEEDS_RUBRIC")),
            ),
            (
                WireText::from("failure_axis"),
                V::text(WireText::from("establish")),
            ),
            (WireText::from("reason_code"), V::null()),
            (WireText::from("structural_or_strategy"), V::null()),
            (WireText::from("reason"), V::text(reason)),
            (WireText::from("measured_decode_tps"), V::float(measure)?),
            (WireText::from("rubric"), rubric),
            (WireText::from("authority"), authority.clone()),
            (WireText::from("e_search"), e_search),
            (WireText::from("ask_user"), V::text(ask)),
        ]));
    }

    let one_minus_tolerance = subtract_values(&V::float(1.0)?, tolerance)?;
    let floor_value = multiply_values(&primary_value, &one_minus_tolerance)?;
    let floor = floor_value.number().expect("float times number").to_f64()?;
    let passed = measure >= floor;
    let ratio = round_to_places(measure / primary, 3);
    rubric_common.set_field(WireText::from("physical"), physical);

    let mut notes: Vec<V> = Vec::new();
    let mut reasons: Vec<V> = Vec::new();
    let mut refuted_claims: Vec<V> = Vec::new();

    let mut spec_hint: Option<WireText> = None;
    let spec_supported = opts
        .field("spec_supported")
        .cloned()
        .unwrap_or_else(V::null);
    if spec_supported.is_truthy()
        && !spec_on
        && r_token.is_truthy()
        && r_fp.is_truthy()
        && compare_values(
            Compare::Greater,
            &r_token,
            &multiply_values(&r_fp, &V::float(1.1)?)?,
        )?
    {
        let hint = message(&[
            &WireText::from("speculative(MTP) OFF 감지(accept_len="),
            &display(&accept_measured),
            &WireText::from("). 지원 모델인데 미사용 → R_token("),
            &display(&r_token),
            &WireText::from(") 대비 단일패스 R_fp("),
            &display(&r_fp),
            &WireText::from(")에 묶임. enable 권장."),
        ]);
        notes.push(V::text(hint.clone()));
        spec_hint = Some(hint);
    }

    let tolerance_text = format_percent(tolerance, 2)?;
    let floor_text = format_fixed_decimal(floor, 2);
    let mut verdict = "PASS";
    let mut structural: Option<&str> = None;
    if passed {
        reasons.push(V::text(message(&[
            &WireText::from("M("),
            &float_text(measure),
            &WireText::from(") ≥ "),
            &float_text(primary),
            &WireText::from("×(1−"),
            &t(&tolerance_text),
            &WireText::from(")="),
            &t(&floor_text),
            &WireText::from(" ["),
            &source_text(primary_source),
            &WireText::from("] → 충족"),
        ])));
    } else {
        verdict = "REFUTE";
        reasons.push(V::text(message(&[
            &WireText::from("M("),
            &float_text(measure),
            &WireText::from(") < "),
            &float_text(primary),
            &WireText::from("×(1−"),
            &t(&tolerance_text),
            &WireText::from(")="),
            &t(&floor_text),
            &WireText::from(" ["),
            &source_text(primary_source),
            &WireText::from("] (ratio "),
            &float_text(ratio),
            &WireText::from(") → 기대 이하"),
        ])));
        let claim_reason = message(&[
            &WireText::from("단일스트림 디코드 "),
            &float_text(measure),
            &WireText::from(" t/s 가 루브릭 "),
            &float_text(primary),
            &WireText::from(" t/s("),
            &source_text(primary_source),
            &WireText::from(")의 "),
            &float_text(ratio),
            &WireText::from("배 — floor "),
            &t(&floor_text),
            &WireText::from(" 미달"),
        ]);
        let evidence = V::object([
            (
                WireText::from("measured"),
                field_or_none(measured, "decode_tps")?.clone(),
            ),
            (
                WireText::from("engine_cross"),
                field_or_none(measured, "engine_gen_throughput_max")?.clone(),
            ),
            (WireText::from("R_fp"), r_fp.clone()),
            (WireText::from("R_token"), r_token.clone()),
            (WireText::from("expected"), expected.clone()),
        ]);
        refuted_claims.push(V::object([
            (
                WireText::from("claim"),
                V::text(WireText::from(
                    "서빙이 충분히 빠르다(production/agent-ready)",
                )),
            ),
            (WireText::from("reason"), V::text(claim_reason)),
            (WireText::from("evidence"), evidence),
        ]));
        if spec_hint.is_some() {
            structural = Some("strategy");
            notes.push(V::string(
                "처방 후보: --speculative-config(MTP) 활성(recipe 재탐색).",
            ));
        } else if expected.is_truthy()
            && compare_values(
                Compare::Less,
                &V::float(measure)?,
                &multiply_values(&expected, &one_minus_tolerance)?,
            )?
            && spec_on
        {
            structural = Some("structural?");
            notes.push(V::text(message(&[
                &WireText::from("spec on 인데도 expected("),
                &display(&expected),
                &WireText::from(
                    ") 한참 아래 → 커널/이미지/백엔드 구조 의심(escalation 후보 — 외부 확증 필요).",
                ),
            ])));
        } else {
            structural = Some("strategy");
            notes.push(V::string(
                "처방 후보: recipe serve-config 재탐색(백엔드·플래그·KV).",
            ));
        }
        if !loop_until_done {
            notes.push(V::text(WireText::from("explore: loop-until-done 해제 상태 — 이 REFUTE 는 재탐색 강제가 아니라 **벽 지도 데이터**다(다음 항목으로 진행 가능). reconciliation_cap 규율은 불변.")));
        }
    }

    let mut warning: Option<&str> = None;
    if primary_source == SRC_EXPECTED {
        if equals_label(&e_search, "no") {
            warning = Some("E-not-attempted: 판정이 roofline-only로 강등됨 — 메인 인스턴스는 외부검색(E) 수행 후 판정(egress-restricted 서브만 예외·--e-search empty 로 기록)");
        } else if equals_label(&e_search, "empty") {
            warning =
                Some("E-attempted-empty: 외부 레퍼런스 부재 기록됨 — roofline-only 판정(음성정직)");
        }
    }

    let rubric = updated(
        rubric_common,
        [
            (WireText::from("primary"), primary_value),
            (
                WireText::from("source"),
                V::text(source_text(primary_source)),
            ),
            (WireText::from("floor"), rounded(floor, 2)?),
            (WireText::from("ratio_M_over_primary"), V::float(ratio)?),
        ],
    );
    let mut out = V::object([
        (WireText::from("verdict"), V::text(verdict_text(verdict))),
        (WireText::from("failure_axis"), V::text(WireText::from("meet"))),
        (WireText::from("reason_code"), V::null()),
        (
            WireText::from("structural_or_strategy"),
            if verdict == "REFUTE" { structural.map_or(V::null(), |label| V::text(verdict_text(label))) } else { V::null() },
        ),
        (WireText::from("measured_decode_tps"), V::float(measure)?),
        (WireText::from("measured_spec_on"), V::boolean(spec_on)),
        (WireText::from("measured_accept_len"), accept_measured),
        (WireText::from("rubric"), rubric),
        (WireText::from("e_search"), e_search),
        (WireText::from("reasons"), V::list(reasons)),
        (WireText::from("refuted_claims"), V::list(refuted_claims)),
        (WireText::from("diagnosis_hint"), V::list(notes)),
        (WireText::from("note"), V::text(WireText::from("게이트=결정론(이 규칙). LLM Devil's Advocate 는 E 외부검색·정성 진단·재탐색힌트만 보탠다(최종 structural/strategy = LLM+HITL)."))),
    ]);
    if verdict == "PASS" {
        out.set_field(
            WireText::from("failure_axis"),
            V::text(WireText::from("meet")),
        );
    }
    if let Some(text) = warning {
        out.set_field(WireText::from("warning"), V::string(text));
    }

    let node_values = opts.field("node_vram").cloned().unwrap_or_else(V::null);
    if node_values.is_truthy() {
        apply_balance(&mut out, &node_values, opts, explore)?;
    }
    Ok(out)
}

/// The node-to-node VRAM balance axis (orthogonal to the decode axis; a description, not a gate, under explore).
fn apply_balance<V: VerdictValue>(
    out: &mut V,
    node_values: &V,
    opts: &V,
    explore: bool,
) -> Result<(), VerdictError> {
    let gates = !explore;
    let items = node_values.elements()?;
    // Python's max()/min(): the first element wins unless a later one compares strictly greater/less.
    let mut maximum = items[0].clone();
    for item in &items[1..] {
        if compare_values(Compare::Greater, item, &maximum)? {
            maximum = item.clone();
        }
    }
    let mut minimum = items[0].clone();
    for item in &items[1..] {
        if compare_values(Compare::Less, item, &minimum)? {
            minimum = item.clone();
        }
    }
    let spread = subtract_values(&maximum, &minimum)?;
    let deviation = if maximum.is_truthy() {
        divide_values(&spread, &maximum)?
    } else {
        0.0
    };
    let balance_tol = required(opts, "balance_tol")?;
    let pass = compare_values(Compare::LessEqual, &V::float(deviation)?, balance_tol)?;
    let balance = V::object([
        (WireText::from("node_vram_gib"), node_values.clone()),
        (WireText::from("max_gib"), maximum.clone()),
        (WireText::from("min_gib"), minimum.clone()),
        (WireText::from("balance_dev"), rounded(deviation, 4)?),
        (WireText::from("tolerance"), balance_tol.clone()),
        (WireText::from("pass"), V::boolean(pass)),
        (WireText::from("gates_verdict"), V::boolean(gates)),
    ]);
    out.set_field(WireText::from("balance"), balance.clone());
    if !pass && gates {
        out.set_field(WireText::from("verdict"), V::text(WireText::from("REFUTE")));
        out.set_field(
            WireText::from("failure_axis"),
            V::text(WireText::from("balance")),
        );
        let percent = multiply_values(balance_tol, &V::integer(100))?
            .as_field()
            .coerce_integer()?;
        let dev4 = format_fixed_decimal(deviation, 4);
        let tolerance2 = format_percent(balance_tol, 2)?;
        let (max2, min2) = (format_percent(&maximum, 2)?, format_percent(&minimum, 2)?);
        let claim = wire_text(&format!(
            "멀티노드 VRAM 배분이 균형적이다(≤{percent}% 편차)"
        ));
        let reason = wire_text(&format!(
            "balance_dev={dev4} > tolerance={tolerance2} (max={max2}GiB min={min2}GiB)"
        ));
        out.push_field_list(
            "refuted_claims",
            V::object([
                (WireText::from("claim"), V::text(claim)),
                (WireText::from("reason"), V::text(reason)),
                (WireText::from("evidence"), balance),
            ]),
        );
        out.push_field_list( "diagnosis_hint", V::text(WireText::from("노드간 VRAM 편차 초과 → recipe-explorer 재탐색(per-GPU 클램프 재산정 — plan_26070809_47_07 §4.8).")));
    } else if !pass {
        let dev4 = format_fixed_decimal(deviation, 4);
        let tolerance2 = format_percent(balance_tol, 2)?;
        let (max2, min2) = (format_percent(&maximum, 2)?, format_percent(&minimum, 2)?);
        out.push_field_list( "diagnosis_hint", V::text(wire_text(&format!(
            "explore: 노드간 VRAM 편차 초과(balance_dev={dev4} > tol={tolerance2} · max={max2}GiB min={min2}GiB) — **서술**이다(게이트 ✗). verdict 를 뒤집지 않으며 벽 지도 데이터로만 기록된다(SKILL.md §2.1 — explore 의 승격 자격은 서빙 성립(기능) ∧ 유효 측정). 균형이 필요하면 recipe-explorer per-GPU 클램프 재산정."
        ))));
    }
    Ok(())
}

/// `BigInt` is re-exported for the API layer's convenience.
pub type Integer = BigInt;
