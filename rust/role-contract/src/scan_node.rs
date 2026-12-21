//! Scanner gate decisions and hardware comparisons. Saved replays supply lossless fixture values;
//! production callers pass observed facts and receive a typed report.

use crate::pyprofile::trim_space;
use crate::scan_node_fixture::{FixtureFields, FixtureValue};
use agent_runtime_support::decimal::BigInt;
use agent_runtime_support::decimal::{
    digit_value, int_from_points, is_decimal, parse_integer, NumberError, MAX_INT_DIGITS,
};
use agent_runtime_support::json::wire::{Record, Text};
use agent_runtime_support::repr_text::exact::{float_repr, repr_str};

/// `TOKEN_RE`, `PRESET_RE`, `CUDA_RE`, `HOST_LABEL_RE` are character-class patterns used with `fullmatch`; they are written as predicates.
pub const NCCL_KEYS: [&str; 3] = ["NCCL_IB_HCA", "NCCL_IB_GID_INDEX", "NCCL_SOCKET_IFNAME"];
pub const PLATFORM_PRESET_BY_GPU: [(&str, &str); 1] = [("GB10", "dgx-spark-gb10")];
pub const PLATFORM_PRESET_DEFAULT: &str = "generic";
const NVSMI_ABSENT: [&str; 5] = ["[n/a]", "n/a", "not supported", "[not supported]", ""];

/// An exception the original raises, as data the importer rebuilds: the class, its constructor arguments, and the `__cause__` of a
/// `raise ... from`. `context_is_cause` records that the exception was raised inside the handler of its cause (so `__context__` is the
/// same object). Frames are not carried (the importer's traceback is the adapter's, not the original's).
#[derive(Clone, Debug, PartialEq)]
pub struct Raised {
    pub class: &'static str,
    pub message: Text<'static>,
    pub ctor: Vec<FixtureValue>,
    /// Keyword arguments of the constructor (`AttributeError(msg, name=..., obj=...)`); `obj` is the actual object whose attribute
    /// access failed, carried as a value (a caller's object travels as the shared-identity plan of the bridge, never as a copy).
    pub ctor_kwargs: Vec<(String, FixtureValue)>,
    pub cause: Option<Box<Raised>>,
}

impl Raised {
    /// A built-in exception constructed from one message (`AttributeError`, `TypeError`, `ValueError`, `OverflowError`).
    pub fn with_message(class: &'static str, message: Text<'static>) -> Raised {
        Raised {
            class,
            ctor: vec![FixtureValue::Text(message.clone())],
            ctor_kwargs: Vec::new(),
            message,
            cause: None,
        }
    }

    /// `AttributeError("'T' object has no attribute 'name'", name=name, obj=obj)` as CPython 3.12 raises it for a failed attribute read.
    pub fn attribute(obj: &FixtureValue, name: &str) -> Raised {
        let message = Text::from(format!(
            "'{}' object has no attribute '{name}'",
            obj.type_name()
        ));
        Raised {
            class: "AttributeError",
            ctor: vec![FixtureValue::Text(message.clone())],
            ctor_kwargs: vec![
                ("name".to_string(), FixtureValue::text(name)),
                ("obj".to_string(), obj.clone()),
            ],
            message,
            cause: None,
        }
    }
}

/// How a P1 call ends other than by returning: the original raises, or the shape is not modelled (reported before the answer is built;
/// nothing is guessed).
#[derive(Clone, Debug, PartialEq)]
pub enum Failure {
    Raised(Raised),
    Unsupported(String),
}

pub type Res<T> = Result<T, Failure>;

impl From<NumberError> for Failure {
    fn from(error: NumberError) -> Self {
        Failure::Raised(Raised::with_message(error.class, Text::from(error.message)))
    }
}

pub fn raise(class: &'static str, message: &str) -> Failure {
    Failure::Raised(Raised::with_message(class, Text::from(message.to_owned())))
}

/// The `AttributeError` of `obj.name` where `obj` has no such attribute.
pub fn attribute_error(obj: &FixtureValue, name: &str) -> Failure {
    Failure::Raised(Raised::attribute(obj, name))
}

pub fn unsupported(reason: &str) -> Failure {
    Failure::Unsupported(reason.to_string())
}

// ── small Python operations over values ─────────────────────────────────────────────────────────────────────────────────────────

pub(crate) fn text(value: &str) -> FixtureValue {
    FixtureValue::text(value)
}

pub(crate) fn none_if_absent(value: Option<&FixtureValue>) -> FixtureValue {
    value.cloned().unwrap_or(FixtureValue::Null)
}

/// `value.get(key)` (`AttributeError` when the value is not a dict).
pub(crate) fn dict_get(value: &FixtureValue, key: &str) -> Res<FixtureValue> {
    match value.resolved() {
        FixtureValue::Object(map) => Ok(none_if_absent(map.get(key))),
        _ => Err(attribute_error(value, "get")),
    }
}

/// `value.get(key, default)`.
pub(crate) fn dict_get_or(
    value: &FixtureValue,
    key: &str,
    default: FixtureValue,
) -> Res<FixtureValue> {
    match value.resolved() {
        FixtureValue::Object(map) => Ok(map.get(key).cloned().unwrap_or(default)),
        _ => Err(attribute_error(value, "get")),
    }
}

/// `value[key]` for a string key (`KeyError(key)` when absent; the subscript errors of the other types).
pub(crate) fn subscript(value: &FixtureValue, key: &str) -> Res<FixtureValue> {
    match value.resolved() {
        FixtureValue::Object(map) => match map.get(key) {
            Some(found) => Ok(found.clone()),
            None => Err(Failure::Raised(Raised {
                class: "KeyError",
                message: Text::from(repr_str(key)),
                ctor: vec![text(key)],
                ctor_kwargs: Vec::new(),
                cause: None,
            })),
        },
        other => {
            let message = match other {
                FixtureValue::List(_) => "list indices must be integers or slices, not str".into(),
                FixtureValue::Tuple(_) => {
                    "tuple indices must be integers or slices, not str".into()
                }
                FixtureValue::Text(_) => "string indices must be integers, not 'str'".into(),
                FixtureValue::Bytes(_) => "byte indices must be integers or slices, not str".into(),
                _ => format!("'{}' object is not subscriptable", other.type_name()),
            };
            Err(raise("TypeError", &message))
        }
    }
}

/// `a or b`: the first operand when it is truthy, otherwise the second.
pub(crate) fn or(
    left: FixtureValue,
    right: impl FnOnce() -> Res<FixtureValue>,
) -> Res<FixtureValue> {
    if left.is_truthy() {
        Ok(left)
    } else {
        right()
    }
}

/// `str(value)` of any value (an f-string field without a format spec).
pub(crate) fn shown(value: &FixtureValue) -> Text<'static> {
    value.display_text()
}

pub(crate) fn as_str(value: &FixtureValue) -> Option<&Text<'static>> {
    match value.resolved() {
        FixtureValue::Text(text) => Some(text),
        _ => None,
    }
}

/// `value == "literal"` for a value of any type.
pub(crate) fn equals_text(value: &FixtureValue, literal: &str) -> bool {
    matches!(value.resolved(), FixtureValue::Text(own) if own.as_str() == Some(literal))
}

/// `value in ("a", "b", ...)`.
pub(crate) fn in_texts(value: &FixtureValue, literals: &[&str]) -> bool {
    literals.iter().any(|literal| equals_text(value, literal))
}

/// `value is False`.
pub(crate) fn is_false(value: &FixtureValue) -> bool {
    matches!(value.resolved(), FixtureValue::Bool(false))
}

pub(crate) fn is_none(value: &FixtureValue) -> bool {
    matches!(value.resolved(), FixtureValue::Null)
}

/// `isinstance(value, int) and not isinstance(value, bool)`.
pub(crate) fn plain_int(value: &FixtureValue) -> bool {
    matches!(value.resolved(), FixtureValue::Integer(_))
}

/// `value >= 0` / `value < 1` etc. for an `int` value (cannot raise).
fn int_at_least(value: &FixtureValue, bound: i64) -> bool {
    matches!(value.resolved(), FixtureValue::Integer(number) if number >= &BigInt::from(bound))
}

pub(crate) fn dict_of(entries: Vec<(&str, FixtureValue)>) -> FixtureValue {
    FixtureValue::Object(object_of(entries))
}

fn object_of(entries: Vec<(&str, FixtureValue)>) -> FixtureFields {
    let mut dict = FixtureFields::default();
    for (key, value) in entries {
        dict.set(key, value);
    }
    dict
}

fn list_of_texts(items: Vec<Text<'static>>) -> FixtureValue {
    FixtureValue::List(items.into_iter().map(FixtureValue::wire_text).collect())
}

/// `TOKEN_RE.fullmatch(text)`: `[A-Za-z0-9_.:-]+`.
pub(crate) fn token_matches(text: &str) -> bool {
    !text.is_empty()
        && text
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.' | b':' | b'-'))
}

/// `PRESET_RE.fullmatch(text)`: `[A-Za-z0-9][A-Za-z0-9._-]*`.
pub(crate) fn preset_matches(text: &str) -> bool {
    let mut bytes = text.bytes();
    bytes.next().is_some_and(|c| c.is_ascii_alphanumeric())
        && bytes.all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-'))
}

/// `CUDA_RE.fullmatch(text)`: `[0-9]{2,4}`.
pub(crate) fn cuda_matches(text: &str) -> bool {
    (2..=4).contains(&text.len()) && text.bytes().all(|c| c.is_ascii_digit())
}

/// `HOST_LABEL_RE.fullmatch(label)`: `[A-Za-z0-9](?:[A-Za-z0-9-]{0,61}[A-Za-z0-9])?`.
fn host_label_matches(label: &str) -> bool {
    let bytes = label.as_bytes();
    bytes.len() <= 63
        && bytes.first().is_some_and(u8::is_ascii_alphanumeric)
        && bytes.last().is_some_and(u8::is_ascii_alphanumeric)
        && bytes
            .iter()
            .all(|c| c.is_ascii_alphanumeric() || *c == b'-')
}

/// `ipaddress.ip_address(text)` succeeds (IPv4 dotted quad, or IPv6 with the optional `%scope` of Python 3.9+).
fn is_ip_address(text: &str) -> bool {
    if text.parse::<std::net::Ipv4Addr>().is_ok() {
        return true;
    }
    let (address, scope) = match text.split_once('%') {
        Some((address, scope)) => (address, Some(scope)),
        None => (text, None),
    };
    if let Some(scope) = scope {
        // `_split_scope_id`: the scope id is non-empty and holds no second `%`; Python also refuses `/` in it.
        if scope.is_empty() || scope.contains('%') || scope.contains('/') {
            return false;
        }
    }
    address.parse::<std::net::Ipv6Addr>().is_ok()
}

// ── pure P1 functions ───────────────────────────────────────────────────────────────────────────────────────────────────────────

/// `valid_host(value)`: an IP address, or dot-separated RFC 1123 labels (one optional trailing dot), at most 253 characters.
pub fn valid_host(value: &FixtureValue) -> bool {
    as_str(value)
        .and_then(Text::as_str)
        .is_some_and(valid_host_text)
}

fn valid_host_text(host: &str) -> bool {
    if host.is_empty() || host.chars().count() > 253 {
        return false;
    }
    if is_ip_address(host) {
        return true;
    }
    host.strip_suffix('.')
        .unwrap_or(host)
        .split('.')
        .all(host_label_matches)
}

/// `_ver_tuple(s)`: the first two `\d+` runs of `str(s)` as an int tuple; `None` for a falsy value or text without digits.
pub fn ver_tuple(value: &FixtureValue) -> Res<FixtureValue> {
    if !value.is_truthy() {
        return Ok(FixtureValue::Null);
    }
    let shown_text = shown(value);
    // A non-scalar code point separates digit runs just like a replacement character.
    let shown_text: String = shown_text
        .code_points()
        .map(|point| char::from_u32(point).unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect();
    let numbers = version_numbers(&shown_text)?;
    Ok(if numbers.is_empty() {
        FixtureValue::Null
    } else {
        FixtureValue::Tuple(numbers.iter().map(ExactInteger::report_value).collect())
    })
}

fn version_numbers(shown_text: &str) -> Res<Vec<ExactInteger>> {
    shown_text
        .split(|c| !is_decimal(c))
        .filter(|group| !group.is_empty())
        .take(2)
        .map(ExactInteger::parse)
        .collect()
}

/// `_yaml_str(value)`: `json.dumps(value, ensure_ascii=False)` of a non-blank string, otherwise `null`.
pub fn yaml_str(value: &FixtureValue) -> Text<'static> {
    yaml_text(as_str(value))
}

pub(crate) fn yaml_text(value: Option<&Text<'_>>) -> Text<'static> {
    match value {
        Some(text)
            if text
                .code_points()
                .any(|point| !char::from_u32(point).is_some_and(trim_space)) =>
        {
            let mut out = Text::from(String::new());
            out.push_json_string(text, false);
            out
        }
        _ => Text::from("null"),
    }
}

/// `str.isdigit()` of the characters `int()` accepts: only decimal digits are modelled.
pub(crate) fn digits_only(value: &str) -> Res<bool> {
    let mut all_decimal = true;
    for digit in value.chars() {
        if digit_value(digit).is_none() {
            all_decimal = false;
            if digit.is_numeric() {
                return Err(unsupported(
                    "str.isdigit() of a non-decimal numeric character is not modelled",
                ));
            }
        }
    }
    Ok(!value.is_empty() && all_decimal)
}

pub(crate) fn scalar_text<'a>(value: &'a Text<'_>) -> Res<&'a str> {
    value
        .as_str()
        .ok_or_else(|| unsupported("str.lower() of a lone surrogate is not modelled"))
}

/// Arbitrary-size integer measurements stored as canonical decimal.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ExactInteger(String);

impl ExactInteger {
    pub(crate) fn parse(text: &str) -> Res<Self> {
        decimal_integer(text).map(|value| Self(value.to_string()))
    }

    /// An exact count already measured as a native integer.
    pub fn from_count(count: usize) -> Self {
        Self(count.to_string())
    }

    pub fn is_positive(&self) -> bool {
        self.0 != "0" && !self.0.starts_with('-')
    }

    pub fn as_decimal(&self) -> &str {
        &self.0
    }

    pub fn report_value<R: GateReportValue>(&self) -> R {
        R::integer(self.0.parse().expect("canonical decimal integer"))
    }
}

pub(crate) fn decimal_integer(text: &str) -> Res<BigInt> {
    if let Some(value) = parse_integer(text, MAX_INT_DIGITS) {
        return Ok(value);
    }
    // Retain the numeric boundary's exact limit and invalid-literal diagnostics.
    let points = text.chars().map(u32::from).collect::<Vec<_>>();
    int_from_points(&points).map_err(Failure::from)
}

#[derive(Default)]
pub struct GpuMemory {
    pub(crate) model: Option<&'static str>,
    pub(crate) vram_mib: Option<ExactInteger>,
    pub(crate) compute_capability: Option<String>,
}

impl GpuMemory {
    pub fn host_profile(&self) -> Option<&'static str> {
        crate::host_safety_floor::local_profile(self.model)
    }
    pub fn report_fields<R: GateReportValue>(&self) -> [(&'static str, R); 3] {
        [
            ("gpu_memory_model", self.model.map_or(R::NULL, R::literal)),
            (
                "gpu_vram_mib",
                self.vram_mib
                    .as_ref()
                    .map_or(R::NULL, ExactInteger::report_value),
            ),
            (
                "compute_capability",
                self.compute_capability
                    .as_deref()
                    .map_or(R::NULL, R::literal),
            ),
        ]
    }
}

/// Decode the first two CSV fields of a GPU memory probe, preserving integer precision.
pub(crate) fn parse_gpu_memory(whole: &str) -> Res<GpuMemory> {
    let mut parts = whole.split(',');
    let (Some(memory), Some(compute)) = (parts.next(), parts.next()) else {
        return Ok(GpuMemory::default());
    };
    gpu_memory_fields(
        memory.trim_matches(trim_space),
        Some(compute.trim_matches(trim_space)),
    )
}

fn gpu_memory_fields(memory: &str, compute: Option<&str>) -> Res<GpuMemory> {
    let lowered = memory.to_lowercase();
    let (model, vram_mib) = if NVSMI_ABSENT.contains(&lowered.as_str()) {
        (Some("unified"), None)
    } else if digits_only(memory)? {
        (Some("discrete"), Some(ExactInteger::parse(memory)?))
    } else {
        (None, None)
    };
    let compute_capability = compute
        .filter(|text| {
            text.split_once('.').is_some_and(|(major, minor)| {
                [major, minor]
                    .iter()
                    .all(|part| !part.is_empty() && part.chars().all(is_decimal))
            })
        })
        .map(str::to_owned);
    Ok(GpuMemory {
        model,
        vram_mib,
        compute_capability,
    })
}

/// Adapt the frozen fixture's dynamically typed CSV input.
pub fn parse_gpu_memory_line(line: &FixtureValue) -> Res<FixtureValue> {
    let memory = if line.is_truthy() {
        let whole = as_str(line).ok_or_else(|| attribute_error(line, "split"))?;
        if let Some(whole) = whole.as_str() {
            parse_gpu_memory(whole)?
        } else {
            let points: Vec<_> = whole.code_points().collect();
            let mut parts = points.split(|&point| point == u32::from(','));
            match (parts.next(), parts.next()) {
                (Some(memory), Some(compute)) => {
                    let memory = memory
                        .iter()
                        .copied()
                        .map(char::from_u32)
                        .collect::<Option<String>>()
                        .ok_or_else(|| {
                            unsupported("str.lower() of a lone surrogate is not modelled")
                        })?;
                    let compute = compute
                        .iter()
                        .copied()
                        .map(char::from_u32)
                        .collect::<Option<String>>();
                    gpu_memory_fields(
                        memory.trim_matches(trim_space),
                        compute.as_deref().map(|word| word.trim_matches(trim_space)),
                    )?
                }
                _ => GpuMemory::default(),
            }
        }
    } else {
        GpuMemory::default()
    };
    Ok(FixtureValue::record(memory.report_fields().into()))
}

/// Returns the blocking reason, if any. An unmeasured NAS or token is represented by `None`.
pub fn model_env_blocker(
    model_source: &str,
    egress: &str,
    nas_reachable: Option<bool>,
    hf_token_present: Option<bool>,
) -> Option<String> {
    if model_source == "managed" && nas_reachable == Some(false) {
        return Some("managed: 서브 모델 NAS 경로 도달 불가(fail-closed)".into());
    }
    if matches!(model_source, "ephemeral" | "custom")
        && egress == "restricted"
        && hf_token_present == Some(false)
    {
        return Some(format!(
            "{model_source}: HF_TOKEN 부재 ∧ egress-restricted → 다운로드 물리 불가(fail-closed)"
        ));
    }
    None
}

/// `derive_platform_preset(gpu_model)`: `(preset, source)` from the closed GPU table (`generic` is the default; there is no failure).
pub fn derive_platform_preset(gpu_model: &FixtureValue) -> Res<FixtureValue> {
    let model = as_str(gpu_model).map(scalar_text).transpose()?;
    let (preset, source) = platform_preset(model);
    Ok(FixtureValue::Tuple(vec![text(preset), text(&source)]))
}

pub(crate) fn platform_preset(gpu_model: Option<&str>) -> (&'static str, String) {
    if let Some(model) = gpu_model {
        let lowered = model.to_lowercase();
        for (needle, preset) in PLATFORM_PRESET_BY_GPU {
            if lowered.contains(&needle.to_lowercase()) {
                return (preset, format!("derived:gpu_model~{needle}"));
            }
        }
    }
    (PLATFORM_PRESET_DEFAULT, "default:no-gpu-model-match".into())
}

/// The rule the main's multi peer scan records when main and sub are the same hardware (the hard five-fact comparison);
/// the main's confirmation of a multi sub manifest requires it (`sub_assembly::verify_report`).
pub const MULTI_HOMOGENEITY_RULE: &str = "multi:homogeneity-hard";

/// `assert_homogeneity(local, peer)`: the five-fact main/sub comparison (three exact, two by version) as `{verified, blocks, warns, detail}`.
pub fn assert_homogeneity(local: &FixtureValue, peer: &FixtureValue) -> Res<FixtureValue> {
    if !peer.is_truthy() {
        return Ok(dict_of(vec![
            ("verified", FixtureValue::Bool(false)),
            ("warns", FixtureValue::List(vec![])),
            ("detail", FixtureValue::Object(FixtureFields::default())),
            (
                "blocks",
                FixtureValue::List(vec![text(
                    "서브 HW 수집 실패(SSH/nvidia-smi 미도달) — 동질성 미검증(fail-closed)",
                )]),
            ),
        ]));
    }
    let mut blocks = Vec::new();
    let mut warns = Vec::new();
    let mut detail = FixtureFields::default();
    for field in ["cpu_arch", "gpu_model", "gpus_per_node"] {
        let (lv, pv) = (dict_get(local, field)?, dict_get(peer, field)?);
        let matched = fixture_equal(&lv, &pv) && !is_none(&lv);
        detail.set(
            field,
            dict_of(vec![
                ("main", lv.clone()),
                ("sub", pv.clone()),
                ("match", FixtureValue::Bool(matched)),
            ]),
        );
        if is_none(&lv) || is_none(&pv) {
            blocks.push(gate_message(
                &format!("{field}{}", " 미상(하드): main="),
                &[
                    (&lv, " sub="),
                    (&pv, " — 수집 실패(None==None 은 동질 아님)"),
                ],
            ));
        } else if !fixture_equal(&lv, &pv) {
            blocks.push(gate_message(
                &format!("{field}{}", " 불일치(하드): main="),
                &[(&lv, " ≠ sub="), (&pv, "")],
            ));
        }
    }
    for field in ["cuda", "driver"] {
        let (lv, pv) = (dict_get(local, field)?, dict_get(peer, field)?);
        let (lt, pt) = (ver_tuple(&lv)?, ver_tuple(&pv)?);
        let (lhead, phead) = (tuple_head(&lt), tuple_head(&pt));
        let major_match = match (&lhead, &phead) {
            (Some(left), Some(right)) => fixture_equal(left, right),
            _ => false,
        };
        detail.set(
            field,
            dict_of(vec![
                ("main", lv.clone()),
                ("sub", pv.clone()),
                ("major_match", FixtureValue::Bool(major_match)),
            ]),
        );
        if !lt.is_truthy() || !pt.is_truthy() {
            blocks.push(gate_message(
                &format!("{field}{}", " 버전 미상(main="),
                &[(&lv, " sub="), (&pv, ") — 검증 불가(하드)")],
            ));
        } else if !heads_equal(&lhead, &phead) {
            blocks.push(gate_message(
                &format!("{field}{}", " major 불일치(하드): main="),
                &[(&lv, " ≠ sub="), (&pv, "")],
            ));
        } else if !fixture_equal(&lt, &pt) {
            warns.push(gate_message(
                &format!("{field}{}", " minor/patch drift(허용·경고): main="),
                &[(&lv, " sub="), (&pv, "")],
            ));
        }
    }
    Ok(dict_of(vec![
        ("verified", FixtureValue::Bool(blocks.is_empty())),
        ("blocks", list_of_texts(blocks)),
        ("warns", list_of_texts(warns)),
        ("detail", FixtureValue::Object(detail)),
    ]))
}

fn tuple_head(value: &FixtureValue) -> Option<FixtureValue> {
    match value.resolved() {
        FixtureValue::Tuple(items) => items.first().cloned(),
        _ => None,
    }
}

fn heads_equal(left: &Option<FixtureValue>, right: &Option<FixtureValue>) -> bool {
    match (left, right) {
        (Some(l), Some(r)) => fixture_equal(l, r),
        (None, None) => true,
        _ => false,
    }
}

enum HardwareFact<'a> {
    Text(Option<&'a str>),
    Count(Option<&'a ExactInteger>),
}

impl HardwareFact<'_> {
    fn as_text(&self) -> Option<&str> {
        match self {
            Self::Text(value) => *value,
            Self::Count(value) => value.map(ExactInteger::as_decimal),
        }
    }

    fn report_value<R: GateReportValue>(&self) -> R {
        match self {
            Self::Text(value) => value.map_or(R::NULL, R::literal),
            Self::Count(value) => value.map_or(R::NULL, ExactInteger::report_value),
        }
    }
}

struct HardwareCheck<'a> {
    field: &'static str,
    local: HardwareFact<'a>,
    peer: HardwareFact<'a>,
    version: bool,
    matches: bool,
}

pub struct HardwareVerdict<'a> {
    pub blocks: Vec<String>,
    pub warnings: Vec<String>,
    details: Vec<HardwareCheck<'a>>,
    single: bool,
    peer_measured: bool,
}

impl HardwareVerdict<'_> {
    /// Preserve the report's original key placement, including the missing-peer case.
    pub fn into_report_fields<R: GateReportValue>(self) -> Vec<(&'static str, R)> {
        let detail = R::record(
            self.details
                .into_iter()
                .map(|check| {
                    let comparison = if check.version {
                        "major_match"
                    } else {
                        "match"
                    };
                    let fields = vec![
                        ("main", check.local.report_value()),
                        ("sub", check.peer.report_value()),
                        (comparison, R::flag(check.matches)),
                    ];
                    (check.field, R::record(fields))
                })
                .collect(),
        );
        let verified = self.blocks.is_empty();
        let blocks = (
            "blocks",
            R::list(self.blocks.iter().map(|block| R::literal(block)).collect()),
        );
        let warns = (
            "warns",
            R::list(
                self.warnings
                    .iter()
                    .map(|warning| R::literal(warning))
                    .collect(),
            ),
        );
        let detail = ("detail", detail);
        let mut fields = vec![("verified", R::flag(verified))];
        if self.peer_measured || self.single {
            fields.extend([blocks, warns, detail]);
        } else {
            fields.extend([warns, detail, blocks]);
        }
        fields.push((
            "verified_rule",
            R::literal(if self.single {
                "single:peer-observed(gpus>=1)"
            } else {
                MULTI_HOMOGENEITY_RULE
            }),
        ));
        fields
    }
}

/// Judge the local and peer measurements. A single-node sub requires its own observed GPU.
pub fn compare_hardware<'a>(
    local: &'a crate::scan_node_probe::Hardware,
    peer: Option<&'a crate::scan_node_probe::Hardware>,
    single: bool,
) -> Res<HardwareVerdict<'a>> {
    use HardwareFact::{Count, Text as FieldText};

    let mut verdict = HardwareVerdict {
        blocks: Vec::new(),
        warnings: Vec::new(),
        details: Vec::new(),
        single,
        peer_measured: peer.is_some(),
    };
    if let Some(peer) = peer {
        for (field, local, peer) in [
            (
                "cpu_arch",
                FieldText(local.cpu_arch.as_deref()),
                FieldText(peer.cpu_arch.as_deref()),
            ),
            (
                "gpu_model",
                FieldText(local.gpu_model.as_deref()),
                FieldText(peer.gpu_model.as_deref()),
            ),
            (
                "gpus_per_node",
                Count(local.gpus_per_node.as_ref()),
                Count(peer.gpus_per_node.as_ref()),
            ),
        ] {
            let values = (local.as_text(), peer.as_text());
            let (main, sub) = (values.0.unwrap_or("None"), values.1.unwrap_or("None"));
            let matches = values.0.is_some() && values.0 == values.1;
            if values.0.is_none() || values.1.is_none() {
                verdict.blocks.push(format!("{field} 미상(하드): main={main} sub={sub} — 수집 실패(None==None 은 동질 아님)"));
            } else if !matches {
                verdict
                    .blocks
                    .push(format!("{field} 불일치(하드): main={main} ≠ sub={sub}"));
            }
            verdict.details.push(HardwareCheck {
                field,
                local,
                peer,
                version: false,
                matches,
            });
        }
        for (field, local, peer) in [
            ("cuda", local.cuda.as_deref(), peer.cuda.as_deref()),
            ("driver", local.driver.as_deref(), peer.driver.as_deref()),
        ] {
            let (main, sub) = (local.unwrap_or("None"), peer.unwrap_or("None"));
            let versions =
                |value: Option<&str>| value.map_or_else(|| Ok(Vec::new()), version_numbers);
            let (main_ver, sub_ver) = (versions(local)?, versions(peer)?);
            let matches = !main_ver.is_empty() && main_ver.first() == sub_ver.first();
            if main_ver.is_empty() || sub_ver.is_empty() {
                verdict.blocks.push(format!(
                    "{field} 버전 미상(main={main} sub={sub}) — 검증 불가(하드)"
                ));
            } else if !matches {
                verdict.blocks.push(format!(
                    "{field} major 불일치(하드): main={main} ≠ sub={sub}"
                ));
            } else if main_ver != sub_ver {
                verdict.warnings.push(format!(
                    "{field} minor/patch drift(허용·경고): main={main} sub={sub}"
                ));
            }
            verdict.details.push(HardwareCheck {
                field,
                local: FieldText(local),
                peer: FieldText(peer),
                version: true,
                matches,
            });
        }
    } else {
        verdict
            .blocks
            .push("서브 HW 수집 실패(SSH/nvidia-smi 미도달) — 동질성 미검증(fail-closed)".into());
    }
    if single {
        verdict.warnings.extend(
            verdict
                .blocks
                .drain(..)
                .map(|block| format!("single 동질성 정보(블록 아님): {block}")),
        );
        if !peer
            .and_then(|peer| peer.gpus_per_node.as_ref())
            .is_some_and(ExactInteger::is_positive)
        {
            verdict.blocks.push(
                "서브 HW 수집 실패 또는 GPU 0 — 관측되지 않은 노드에 위임하지 않는다(fail-closed)"
                    .into(),
            );
        }
    }
    Ok(verdict)
}

/// Apply POSIX dirname/join rules while preserving surrogate-escaped path bytes.
pub fn default_env_interconnect_path(compose_path: &Text<'_>) -> Text<'static> {
    let points: Vec<_> = compose_path.code_points().collect();
    let slash = u32::from(b'/');
    let cut = points
        .iter()
        .rposition(|&p| p == slash)
        .map_or(0, |i| i + 1);
    let mut head: Vec<u32> = points[..cut].to_vec();
    if !head.is_empty() && !head.iter().all(|&p| p == slash) {
        while head.last() == Some(&slash) {
            head.pop();
        }
    }
    let mut out = head;
    for part in ["envs", ".env.interconnect"] {
        if !out.is_empty() && out.last() != Some(&slash) {
            out.push(slash);
        }
        out.extend(part.chars().map(u32::from));
    }
    Text::from_code_points(out)
}

/// `emit_gate(emit_manifest, topology)`: `3` when `--emit-manifest` is asked while the topology is still `auto`, otherwise `0`.
pub fn emit_gate(emit_manifest: bool, topology: Option<&str>) -> i64 {
    if emit_manifest && topology == Some("auto") {
        3
    } else {
        0
    }
}

/// `not isinstance(x, (int, float)) or isinstance(x, bool) or not math.isfinite(x) or x < 0` for a number that must be finite and
/// non-negative. `OverflowError` for an `int` too large for `math.isfinite`.
pub(crate) fn invalid_number(value: &FixtureValue) -> Res<bool> {
    match value.resolved() {
        FixtureValue::Integer(number) => {
            let float = agent_runtime_support::decimal::float_from_int(number)?;
            Ok(float < 0.0)
        }
        FixtureValue::Float(number) => Ok(!number.is_finite() || *number < 0.0),
        _ => Ok(true),
    }
}

/// The arguments of `evaluate_gate` (keyword-only in the original), each of any type.
#[derive(Clone, Debug)]
pub struct GateArgs<V = Record> {
    pub declared: V,
    pub ic_present: V,
    pub peer_given: V,
    pub peer_reachable: V,
    pub bandwidth: V,
    pub bw_floor: V,
    pub per_port_gbps: V,
    pub per_port_floor: V,
    pub branch: V,
    pub branch_topo: V,
    pub mani_topo: V,
    pub mani_path: V,
    pub peer_ip: V,
    pub egress_self: V,
    pub egress_peer: V,
    pub model_env_ok: V,
    pub model_env_reason: V,
    pub manifest_read_error: V,
}

/// The scanner's validated topology argument.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ScanTopology {
    #[default]
    Auto,
    Single,
    Multi,
}

impl ScanTopology {
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "auto" => Some(Self::Auto),
            "single" => Some(Self::Single),
            "multi" => Some(Self::Multi),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Single => "single",
            Self::Multi => "multi",
        }
    }

    pub fn equals(self, mode: &str) -> bool {
        self.as_str() == mode
    }
}

/// Inputs observed by the scanner. Floats retain nonfinite CLI measurements for the report.
pub struct ObservedGate<'a> {
    pub declared: ScanTopology,
    pub ic_present: bool,
    pub peer_given: bool,
    pub peer_reachable: bool,
    pub bandwidth: Option<f64>,
    pub bw_floor: f64,
    pub per_port_gbps: Option<f64>,
    pub per_port_floor: Option<f64>,
    pub branch: Option<&'a str>,
    pub branch_topo: Option<&'a str>,
    pub mani_topo: Option<&'a str>,
    pub mani_path: &'a std::path::Path,
    pub peer_ip: Option<&'a std::ffi::OsStr>,
    pub egress_self: Option<&'a str>,
    pub egress_peer: Option<&'a str>,
    pub model_env_blocker: Option<&'a str>,
    pub manifest_read_error: Option<&'a Text<'static>>,
}

#[derive(Clone, Copy, PartialEq)]
enum Observation<'a> {
    Absent,
    Flag(bool),
    Scalar(&'a str),
    Os(&'a std::ffi::OsStr),
    Lossless(&'a Text<'static>),
    Number(f64),
}

trait GateFact {
    fn present(&self) -> bool;
    fn truthy(&self) -> bool;
    fn is_text(&self, target: &str) -> bool;
    fn is_false(&self) -> bool;
    fn equal(&self, other: &Self) -> bool;
    fn invalid_number(&self) -> Res<bool>;
    fn less_than(&self, other: &Self) -> Res<bool>;
    fn display(&self) -> Text<'_>;
}

impl GateFact for FixtureValue {
    fn present(&self) -> bool {
        !is_none(self)
    }
    fn truthy(&self) -> bool {
        self.is_truthy()
    }
    fn is_text(&self, target: &str) -> bool {
        equals_text(self, target)
    }
    fn is_false(&self) -> bool {
        is_false(self)
    }
    fn equal(&self, other: &Self) -> bool {
        fixture_equal(self, other)
    }
    fn invalid_number(&self) -> Res<bool> {
        invalid_number(self)
    }
    fn less_than(&self, other: &Self) -> Res<bool> {
        if let (FixtureValue::Text(a), FixtureValue::Text(b)) = (self.resolved(), other.resolved())
        {
            return Ok(a.code_points().cmp(b.code_points()).is_lt());
        }
        less_than_numbers(
            GateNumber::from_fixture(self),
            GateNumber::from_fixture(other),
            self.type_name(),
            other.type_name(),
        )
    }
    fn display(&self) -> Text<'_> {
        match self.resolved() {
            FixtureValue::Text(text) => text.clone(),
            other => Text::from(other.repr()),
        }
    }
}

enum GateNumber {
    Integer(BigInt),
    Float(f64),
}

impl GateNumber {
    fn from_fixture(value: &FixtureValue) -> Option<Self> {
        match value.resolved() {
            FixtureValue::Bool(flag) => Some(Self::Integer(BigInt::from(*flag))),
            FixtureValue::Integer(number) => Some(Self::Integer(number.clone())),
            FixtureValue::Float(number) => Some(Self::Float(*number)),
            _ => None,
        }
    }

    fn from_record(value: &Record) -> Option<Self> {
        match value {
            Record::Bool(flag) => Some(Self::Integer(BigInt::from(*flag))),
            Record::Integer(digits) => {
                Some(Self::Integer(digits.parse().expect("canonical integer")))
            }
            Record::Float(number) => Some(Self::Float(*number)),
            _ => None,
        }
    }

    fn compare(&self, other: &Self) -> Option<std::cmp::Ordering> {
        use std::cmp::Ordering;
        fn int_float(integer: &BigInt, float: f64) -> Option<Ordering> {
            if float.is_nan() {
                return None;
            }
            if float == f64::INFINITY {
                return Some(Ordering::Less);
            }
            if float == f64::NEG_INFINITY {
                return Some(Ordering::Greater);
            }
            let integral =
                agent_runtime_support::decimal::int_from_float(float).expect("finite float");
            Some(integer.cmp(&integral).then_with(|| {
                0.0_f64
                    .partial_cmp(&float.fract())
                    .expect("finite fraction")
            }))
        }
        match (self, other) {
            (Self::Integer(a), Self::Integer(b)) => Some(a.cmp(b)),
            (Self::Float(a), Self::Float(b)) => a.partial_cmp(b),
            (Self::Integer(a), Self::Float(b)) => int_float(a, *b),
            (Self::Float(a), Self::Integer(b)) => int_float(b, *a).map(Ordering::reverse),
        }
    }
}

fn less_than_numbers(
    a: Option<GateNumber>,
    b: Option<GateNumber>,
    left_type: &str,
    right_type: &str,
) -> Res<bool> {
    match (a, b) {
        (Some(a), Some(b)) => Ok(a.compare(&b).is_some_and(std::cmp::Ordering::is_lt)),
        _ => Err(raise(
            "TypeError",
            &format!("'<' not supported between instances of '{left_type}' and '{right_type}'"),
        )),
    }
}

pub(crate) fn fixture_equal(left: &FixtureValue, right: &FixtureValue) -> bool {
    use FixtureValue::{List, Object, Tuple};
    if let (Some(a), Some(b)) = (
        GateNumber::from_fixture(left),
        GateNumber::from_fixture(right),
    ) {
        return a.compare(&b) == Some(std::cmp::Ordering::Equal);
    }
    let same_element = |a: &FixtureValue, b: &FixtureValue| {
        if let (FixtureValue::Shared(a), FixtureValue::Shared(b)) = (a, b) {
            if std::sync::Arc::ptr_eq(a, b)
                && matches!(a.resolved(), FixtureValue::Float(n) if n.is_nan())
            {
                return true;
            }
        }
        fixture_equal(a, b)
    };
    match (left.resolved(), right.resolved()) {
        (List(a), List(b)) | (Tuple(a), Tuple(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same_element(a, b))
        }
        (Object(a), Object(b)) => {
            a.iter().len() == b.iter().len()
                && a.iter().all(|(key, value)| {
                    b.iter()
                        .find(|(other, _)| other == key)
                        .is_some_and(|(_, other)| same_element(value, other))
                })
        }
        (a, b) => a == b,
    }
}

pub(crate) fn fixture_less_than(left: &FixtureValue, right: &FixtureValue) -> Res<bool> {
    use FixtureValue::{Bytes, List, Text, Tuple};
    let (left, right) = (left.resolved(), right.resolved());
    match (left, right) {
        (Text(a), Text(b)) => Ok(a.code_points().cmp(b.code_points()).is_lt()),
        (Bytes(a), Bytes(b)) => Ok(a < b),
        (List(a), List(b)) | (Tuple(a), Tuple(b)) => {
            for (a, b) in a.iter().zip(b) {
                if !fixture_equal(a, b) {
                    return fixture_less_than(a, b);
                }
            }
            Ok(a.len() < b.len())
        }
        _ => less_than_numbers(
            GateNumber::from_fixture(left),
            GateNumber::from_fixture(right),
            left.type_name(),
            right.type_name(),
        ),
    }
}

fn equal_records(left: &Record, right: &Record) -> bool {
    if let (Some(a), Some(b)) = (
        GateNumber::from_record(left),
        GateNumber::from_record(right),
    ) {
        return a.compare(&b) == Some(std::cmp::Ordering::Equal);
    }
    match (left, right) {
        (Record::Array(a), Record::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(x, y)| equal_records(x, y))
        }
        (Record::Object(a), Record::Object(b)) => {
            a.len() == b.len()
                && a.iter().all(|(key, value)| {
                    b.iter()
                        .find(|(name, _)| name == key)
                        .is_some_and(|(_, other)| equal_records(value, other))
                })
        }
        _ => left == right,
    }
}

impl GateFact for Record {
    fn present(&self) -> bool {
        !matches!(self, Record::Null)
    }

    fn truthy(&self) -> bool {
        self.is_truthy()
    }

    fn is_text(&self, target: &str) -> bool {
        self.text().and_then(Text::as_str) == Some(target)
    }

    fn is_false(&self) -> bool {
        matches!(self, Record::Bool(false))
    }

    fn equal(&self, other: &Self) -> bool {
        equal_records(self, other)
    }

    fn invalid_number(&self) -> Res<bool> {
        match self {
            Record::Float(number) => Ok(!number.is_finite() || *number < 0.0),
            Record::Integer(digits) => {
                let integer = digits.parse().expect("canonical integer");
                let number = agent_runtime_support::decimal::float_from_int(&integer)?;
                Ok(number < 0.0)
            }
            _ => Ok(true),
        }
    }

    fn less_than(&self, other: &Self) -> Res<bool> {
        if let (Record::String(a), Record::String(b)) = (self, other) {
            return Ok(a.code_points().cmp(b.code_points()).is_lt());
        }
        less_than_numbers(
            GateNumber::from_record(self),
            GateNumber::from_record(other),
            self.type_name(),
            other.type_name(),
        )
    }

    fn display(&self) -> Text<'_> {
        match self {
            Record::String(text) => text.clone(),
            other => Text::from(other.repr()),
        }
    }
}

impl GateFact for Observation<'_> {
    fn present(&self) -> bool {
        *self != Self::Absent
    }
    fn truthy(&self) -> bool {
        match self {
            Self::Absent => false,
            Self::Flag(value) => *value,
            Self::Number(value) => *value != 0.0,
            Self::Scalar(value) => !value.is_empty(),
            Self::Os(value) => !value.is_empty(),
            Self::Lossless(value) => !value.is_empty(),
        }
    }
    fn is_text(&self, target: &str) -> bool {
        match self {
            Self::Scalar(value) => *value == target,
            Self::Os(value) => *value == target,
            Self::Lossless(value) => value.as_str() == Some(target),
            _ => false,
        }
    }
    fn is_false(&self) -> bool {
        *self == Self::Flag(false)
    }
    fn equal(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Scalar(value), Self::Lossless(lossless))
            | (Self::Lossless(lossless), Self::Scalar(value)) => lossless.as_str() == Some(value),
            _ => self == other,
        }
    }
    fn invalid_number(&self) -> Res<bool> {
        Ok(!matches!(self, Self::Number(value) if value.is_finite() && *value >= 0.0))
    }
    fn less_than(&self, other: &Self) -> Res<bool> {
        match (self, other) {
            (Self::Number(left), Self::Number(right)) => Ok(left < right),
            _ => unreachable!("the scanner supplies numeric measurements and floors"),
        }
    }
    fn display(&self) -> Text<'_> {
        match self {
            Self::Absent => Text::from("None"),
            Self::Flag(flag) => Text::from(if *flag { "True" } else { "False" }),
            Self::Scalar(value) => Text::from(*value),
            Self::Os(value) => Text::from_os_bytes(value.as_encoded_bytes()),
            Self::Lossless(value) => (*value).clone(),
            Self::Number(value) => Text::from(float_repr(*value)),
        }
    }
}

impl Observation<'_> {
    fn report<R: GateReportValue>(&self) -> R {
        match self {
            Self::Absent => R::NULL,
            Self::Flag(value) => R::flag(*value),
            Self::Scalar(value) => R::literal(value),
            Self::Os(value) => R::wire_text(Text::from_os_bytes(value.as_encoded_bytes())),
            Self::Lossless(value) => R::wire_text((*value).clone()),
            Self::Number(value) => R::number(*value),
        }
    }
}

/// Report construction for the scanner gate. Objects keep the supplied field
/// order, text keeps surrogate code points, and floats keep nonfinite values.
pub trait GateReportValue: Sized {
    type Object;
    const NULL: Self;
    fn flag(value: bool) -> Self;
    fn literal(value: &str) -> Self;
    fn wire_text(value: Text<'_>) -> Self;
    fn number(value: f64) -> Self;
    fn integer(value: BigInt) -> Self;
    fn list(values: Vec<Self>) -> Self;
    fn object(entries: Vec<(&'static str, Self)>) -> Self::Object;
    fn record(entries: Vec<(&'static str, Self)>) -> Self;
}

impl GateReportValue for FixtureValue {
    type Object = FixtureFields;
    const NULL: Self = Self::Null;

    fn flag(value: bool) -> Self {
        Self::Bool(value)
    }
    fn literal(value: &str) -> Self {
        text(value)
    }
    fn wire_text(value: Text<'_>) -> Self {
        Self::Text(value.into_owned())
    }
    fn number(value: f64) -> Self {
        Self::Float(value)
    }
    fn integer(value: BigInt) -> Self {
        Self::Integer(value)
    }
    fn list(values: Vec<Self>) -> Self {
        Self::List(values)
    }
    fn record(entries: Vec<(&'static str, Self)>) -> Self {
        Self::Object(Self::object(entries))
    }
    fn object(entries: Vec<(&'static str, Self)>) -> FixtureFields {
        object_of(entries)
    }
}

impl GateReportValue for Record {
    type Object = Record;
    const NULL: Self = Self::Null;

    fn flag(value: bool) -> Self {
        Self::Bool(value)
    }

    fn literal(value: &str) -> Self {
        Self::String(value.to_owned().into())
    }

    fn wire_text(value: Text<'_>) -> Self {
        Self::String(value.into_owned())
    }

    fn number(value: f64) -> Self {
        Self::Float(value)
    }

    fn integer(value: BigInt) -> Self {
        Self::Integer(value.to_string())
    }

    fn list(values: Vec<Self>) -> Self {
        Self::Array(values)
    }

    fn object(entries: Vec<(&'static str, Self)>) -> Self {
        Self::Object(
            entries
                .into_iter()
                .map(|(name, field)| (name.to_owned().into(), field))
                .collect(),
        )
    }

    fn record(entries: Vec<(&'static str, Self)>) -> Self {
        Self::object(entries)
    }
}

/// Evaluate measured scanner data as ordered wire records.
pub fn evaluate_observed_gate(args: &ObservedGate<'_>) -> Res<GateEvaluation<Record>> {
    evaluate_observed_gate_report::<Record>(args)
}

/// Evaluate measured scanner data and construct the report in the caller's record type.
pub fn evaluate_observed_gate_report<R: GateReportValue>(
    args: &ObservedGate<'_>,
) -> Res<GateEvaluation<R::Object>> {
    use Observation::{Absent, Flag, Lossless, Number, Os, Scalar};
    let facts = GateArgs {
        declared: Scalar(args.declared.as_str()),
        ic_present: Flag(args.ic_present),
        peer_given: Flag(args.peer_given),
        peer_reachable: Flag(args.peer_reachable),
        bandwidth: args.bandwidth.map_or(Absent, Number),
        bw_floor: Number(args.bw_floor),
        per_port_gbps: args.per_port_gbps.map_or(Absent, Number),
        per_port_floor: args.per_port_floor.map_or(Absent, Number),
        branch: args.branch.map_or(Absent, Scalar),
        branch_topo: args.branch_topo.map_or(Absent, Scalar),
        mani_topo: args.mani_topo.map_or(Absent, Scalar),
        mani_path: Os(args.mani_path.as_os_str()),
        peer_ip: args.peer_ip.map_or(Absent, Os),
        egress_self: args.egress_self.map_or(Absent, Scalar),
        egress_peer: args.egress_peer.map_or(Absent, Scalar),
        model_env_ok: Flag(args.model_env_blocker.is_none()),
        model_env_reason: args.model_env_blocker.map_or(Absent, Scalar),
        manifest_read_error: args.manifest_read_error.map_or(Absent, Lossless),
    };
    core_gate(&facts, Observation::report::<R>)
}

pub struct GateEvaluation<R = Record> {
    pub assertion: R,
    pub gate: R,
    pub exit_code: i32,
}

/// Evaluates the gate while preserving the original values carried in its report fields.
/// Evaluate scanner gate inputs from an ordered wire record.
pub fn evaluate_wire_gate(args: &GateArgs<Record>) -> Res<GateEvaluation<Record>> {
    core_gate(args, Record::clone)
}

pub fn evaluate_gate(args: &GateArgs<FixtureValue>) -> Res<GateEvaluation<FixtureFields>> {
    core_gate(args, FixtureValue::clone)
}

fn gate_message<V: GateFact>(prefix: &str, fields: &[(&V, &str)]) -> Text<'static> {
    let mut message = Text::from(prefix.to_owned());
    for (value, suffix) in fields {
        message.push_text(&value.display());
        message.push_str(suffix);
    }
    message
}

fn core_gate<V: GateFact, R: GateReportValue>(
    args: &GateArgs<V>,
    report: impl Fn(&V) -> R,
) -> Res<GateEvaluation<R::Object>> {
    let mut mism = Vec::new();
    let mut warns = Vec::new();
    let declared = &args.declared;
    if declared.is_text("single") || declared.is_text("multi") {
        if args.branch_topo.truthy() && !args.branch_topo.equal(declared) {
            mism.push(gate_message(
                "declared=",
                &[
                    (declared, " ≠ git branch("),
                    (&args.branch, ")⇒"),
                    (&args.branch_topo, ""),
                ],
            ));
        } else if !args.branch_topo.truthy() {
            mism.push(
                gate_message("git branch(", &[(&args.branch, ") 로 토폴로지를 해소하지 못했다 — 3자-일치(branch↔manifest↔scan)를 판정할 수 없다(fail-closed)")]),
            );
        }
        if declared.is_text("multi") && !args.ic_present.truthy() {
            mism.push(Text::from("declared=multi 인데 스캔: RoCE v2 미탐지"));
        }
        if declared.is_text("single") && args.ic_present.truthy() {
            warns.push(Text::from(
                "single 선언 + RoCE 하드웨어 존재 — 멀티 가능 머신의 단일노드 운용(정상·정보)",
            ));
        }
        if args.mani_topo.truthy() && !args.mani_topo.equal(declared) {
            mism.push(gate_message(
                "manifest(",
                &[
                    (&args.mani_path, ") topology="),
                    (&args.mani_topo, " ≠ declared="),
                    (declared, ""),
                ],
            ));
        }
        if args.mani_topo.truthy()
            && args.branch_topo.truthy()
            && !args.mani_topo.equal(&args.branch_topo)
        {
            mism.push(gate_message(
                "manifest(",
                &[
                    (&args.mani_path, ") topology="),
                    (&args.mani_topo, " ≠ branch⇒"),
                    (&args.branch_topo, ""),
                ],
            ));
        }
    }
    if args.egress_self.truthy()
        && args.egress_peer.truthy()
        && !args.egress_self.equal(&args.egress_peer)
    {
        warns.push(gate_message(
            "egress 능력차(정보·fail-open): main=",
            &[
                (&args.egress_self, " sub="),
                (&args.egress_peer, " — 서브는 자동 격하(루프라인-only)"),
            ],
        ));
    }
    let model_block = args.model_env_ok.is_false().then(|| {
        if args.model_env_reason.truthy() {
            report(&args.model_env_reason)
        } else {
            R::literal("모델 제반환경 불충족(fail-closed)")
        }
    });
    if args.manifest_read_error.truthy() {
        mism.push(gate_message(
            "manifest 판독 불가(부재 아님): ",
            &[(&args.manifest_read_error, "")],
        ));
    }
    let assertion = R::object(vec![
        ("git_branch", report(&args.branch)),
        ("branch_implies", report(&args.branch_topo)),
        ("manifest_path", report(&args.mani_path)),
        ("manifest_topology", report(&args.mani_topo)),
        ("declared", report(declared)),
        ("scan_interconnect_present", report(&args.ic_present)),
        ("egress_self", report(&args.egress_self)),
        ("egress_peer", report(&args.egress_peer)),
        ("consistent", R::flag(mism.is_empty())),
        (
            "mismatches",
            R::list(mism.iter().cloned().map(R::wire_text).collect()),
        ),
        (
            "warnings",
            R::list(warns.into_iter().map(R::wire_text).collect()),
        ),
        (
            "per_port_evaluated",
            R::flag(args.per_port_gbps.present() && args.per_port_floor.present()),
        ),
        ("per_port_gbps", report(&args.per_port_gbps)),
        ("per_port_floor", report(&args.per_port_floor)),
        (
            "bandwidth_source",
            R::literal(if !args.bandwidth.present() {
                "unmeasured"
            } else {
                "injected:--bandwidth-gbps"
            }),
        ),
    ]);
    let mut exit_code = 0;
    let gate;
    if declared.is_text("single") {
        let mut blockers: Vec<R> = mism.iter().cloned().map(R::wire_text).collect();
        if let Some(block) = model_block {
            blockers.push(block);
        }
        let blocked = !blockers.is_empty();
        gate = R::object(vec![
            ("branch", R::literal("alpha")),
            ("status", R::literal(if blocked { "blocked" } else { "ok" })),
            ("mismatches", R::list(blockers)),
            (
                "note",
                R::literal(if blocked {
                    "일관성 단언 실패 → blocked"
                } else {
                    "single-node: interconnect 스캔 skip(실패 아님)"
                }),
            ),
        ]);
        if blocked {
            exit_code = 2;
        }
    } else if declared.is_text("multi") {
        let mut struct_block: Vec<R> = Vec::new();
        if !args.ic_present.truthy() {
            struct_block.push(R::literal("RoCE v2 미탐지"));
        }
        if !args.peer_given.truthy() {
            struct_block.push(R::literal("peer-ip 미지정(도달성 미검증)"));
        } else if !args.peer_reachable.truthy() {
            struct_block.push(R::wire_text(gate_message(
                "peer ",
                &[(&args.peer_ip, " 미도달")],
            )));
        }
        if let Some(block) = model_block {
            struct_block.push(block);
        }
        if args.bw_floor.invalid_number()? {
            struct_block.push(R::literal(
                "대역폭 합격선이 finite non-negative number가 아님",
            ));
        }
        if args.bandwidth.present() && args.bandwidth.invalid_number()? {
            struct_block.push(R::literal(
                "대역폭 측정값이 finite non-negative number가 아님",
            ));
        }
        struct_block.extend(mism.iter().cloned().map(R::wire_text));
        if !struct_block.is_empty() {
            gate = R::object(vec![
                ("branch", R::literal("gamma")),
                ("status", R::literal("blocked")),
                ("reasons", R::list(struct_block)),
                (
                    "note",
                    R::literal("멀티-ready manifest 미생성. 구조/일관성 확보 후 재실행."),
                ),
            ]);
            exit_code = 2;
        } else if !args.bandwidth.present() {
            gate = R::object(vec![
                ("branch", R::literal("multi-ready-candidate")),
                ("status", R::literal("pending-perf")),
                ("pending", R::list(vec![R::literal("bandwidth_gbps")])),
                (
                    "note",
                    R::wire_text(gate_message(
                        "구조 충족·성능 미측정(fail-closed). ib_write_bw 로 포트당 ≥",
                        &[
                            (&args.per_port_floor, "Gb/s 및 합산 ≥"),
                            (
                                &args.bw_floor,
                                "Gb/s 를 측정해 --bandwidth-gbps(및 --per-port-gbps)로 주입하라.",
                            ),
                        ],
                    )),
                ),
            ]);
            exit_code = 2;
        } else {
            let per_port_present = args.per_port_gbps.present() && args.per_port_floor.present();
            let per_port_less = || args.per_port_gbps.less_than(&args.per_port_floor);
            // `bandwidth < bw_floor or (per_port_gbps is not None and per_port_floor is not None and per_port_gbps < per_port_floor)`
            let short =
                args.bandwidth.less_than(&args.bw_floor)? || (per_port_present && per_port_less()?);
            if short {
                let mut reasons: Vec<R> = Vec::new();
                if args.bandwidth.less_than(&args.bw_floor)? {
                    reasons.push(R::wire_text(gate_message(
                        "합산 대역폭 ",
                        &[
                            (&args.bandwidth, "Gb/s < 합격선 "),
                            (&args.bw_floor, "Gb/s"),
                        ],
                    )));
                }
                if per_port_present && per_port_less()? {
                    reasons.push(R::wire_text(gate_message(
                        "포트당 대역폭 ",
                        &[
                            (&args.per_port_gbps, "Gb/s < 합격선 "),
                            (&args.per_port_floor, "Gb/s"),
                        ],
                    )));
                }
                let note = gate_message("성능 미달 → 멀티-ready 거부(fail-closed). 오설정 점검(케이블 수/GID/MTU/GDR). 합격선 ", &[(&args.bw_floor, "은 200Gbps 플랫폼 파생 기본값 — 저속-그러나-정상 링크(예 100GbE)면 불가가 아니라 `--bw-floor <합산 line-rate×0.9>` 재설정 대상(HITL·시도-우선, SKILL §1.4).")]);
                gate = R::object(vec![
                    ("branch", R::literal("gamma")),
                    ("status", R::literal("blocked")),
                    ("reasons", R::list(reasons)),
                    ("note", R::wire_text(note)),
                ]);
                exit_code = 2;
            } else {
                let note = gate_message(
                    "구조+성능 통과(대역폭 ",
                    &[
                        (&args.bandwidth, " ≥ "),
                        (&args.bw_floor, "Gb/s). 멀티-ready."),
                    ],
                );
                gate = R::object(vec![
                    ("branch", R::literal("multi-ready")),
                    ("status", R::literal("ok")),
                    ("bandwidth_gbps", report(&args.bandwidth)),
                    ("note", R::wire_text(note)),
                ]);
            }
        }
    } else {
        gate = R::object(vec![
            ("branch", R::literal("auto")),
            ("status", R::literal("report-only")),
            (
                "note",
                R::literal("토폴로지 미선언 — single/multi 명시 시 게이트 판정. 스캔 사실만 보고."),
            ),
        ]);
    }
    Ok(GateEvaluation {
        assertion,
        gate,
        exit_code,
    })
}

fn sorted_texts(mut items: Vec<String>) -> Vec<String> {
    items.sort();
    items
}

fn count_equal(roles: &[FixtureValue], literal: &str) -> usize {
    roles
        .iter()
        .filter(|role| equals_text(role, literal))
        .count()
}

/// Block manifest emission when observed hardware or roster facts are incomplete.
pub fn observed_emission_blockers(
    scan: &crate::scan_node_manifest::ManifestScan<'_>,
) -> Vec<String> {
    let mut blockers = Vec::new();
    let hw = scan.hardware;
    if !matches!(hw.cpu_arch.as_deref(), Some("aarch64" | "x86_64" | "amd64")) {
        blockers.push("cpu_arch".into());
    }
    if hw
        .cuda
        .as_deref()
        .is_none_or(|version| !cuda_matches(version))
    {
        blockers.push("cuda_version".into());
    }
    if hw
        .gpu_model
        .as_deref()
        .is_none_or(|model| model.trim_matches(trim_space).is_empty())
    {
        blockers.push("gpu_model".into());
    }
    if !hw
        .gpus_per_node
        .as_ref()
        .is_some_and(ExactInteger::is_positive)
    {
        blockers.push("gpus_per_node".into());
    }
    if !scan.topology.equals("single") && !scan.topology.equals("multi") {
        blockers.push("topology_declared".into());
    }
    // unified|discrete decides the host-safety floor and the serving gmu rule: an unknown model is not emitted (plan_26120817 D6'').
    if !matches!(scan.memory.model, Some("unified" | "discrete")) {
        blockers.push("gpu_memory_model".into());
    }
    if scan
        .bandwidth
        .is_some_and(|value| !value.is_finite() || value < 0.0)
    {
        blockers.push("interconnect.bandwidth_gbps".into());
    }
    let ic = scan.interconnect;
    if (ic.present() && ic.hcas.is_empty()) || ic.hcas.iter().any(|name| !token_matches(name)) {
        blockers.push("interconnect.hca_devices".into());
    }
    if ic.present() && !ic.gid_is_valid() {
        blockers.push("interconnect.gid_index".into());
    }
    if ic.socket_iface().is_some_and(|iface| !token_matches(iface)) {
        blockers.push("interconnect.socket_iface".into());
    }
    if scan.topology.equals("multi") {
        let main = scan.nodes.iter().filter(|node| node.role == "main").count();
        let sub = scan.nodes.iter().any(|node| node.role == "sub");
        if main != 1 || !sub {
            blockers.push("nodes.roster".into());
        }
        for (index, node) in scan.nodes.iter().enumerate() {
            if !matches!(node.role, "main" | "sub") {
                blockers.push(format!("nodes[{index}].role"));
            }
            if !node.host.as_str().is_some_and(valid_host_text) {
                blockers.push(format!("nodes[{index}].host"));
            }
        }
    }
    sorted_texts(blockers)
}

/// `emission_blockers(result)`: the canonical scan facts that forbid a `complete: true` manifest emission, sorted.
pub fn emission_blockers(result: &FixtureValue) -> Res<FixtureValue> {
    let mut blockers: Vec<String> = Vec::new();
    for field in ["cpu_arch", "cuda_version", "gpu_model"] {
        let got = dict_get(result, field)?;
        match as_str(&got) {
            Some(own)
                if own
                    .code_points()
                    .any(|point| !char::from_u32(point).is_some_and(trim_space)) => {}
            _ => blockers.push(field.to_string()),
        }
    }
    if !in_texts(
        &dict_get(result, "cpu_arch")?,
        &["aarch64", "x86_64", "amd64"],
    ) {
        blockers.push("cpu_arch".into());
    }
    let cuda = dict_get(result, "cuda_version")?;
    if let Some(own) = as_str(&cuda) {
        if !own.as_str().is_some_and(cuda_matches) {
            blockers.push("cuda_version".into());
        }
    }
    let count = dict_get(result, "gpus_per_node")?;
    let count_bad = !plain_int(&count) || !int_at_least(&count, 1);
    if count_bad {
        blockers.push("gpus_per_node".into());
    }
    if !in_texts(
        &dict_get(result, "topology_declared")?,
        &["single", "multi"],
    ) {
        blockers.push("topology_declared".into());
    }
    let interconnect = dict_get(result, "interconnect")?;
    let FixtureValue::Object(ic) = interconnect.resolved() else {
        blockers.push("interconnect".into());
        return Ok(strings_value(sorted_texts(blockers)));
    };
    let bandwidth = none_if_absent(ic.get("bandwidth_gbps"));
    if !ic.contains_key("bandwidth_gbps") || (!is_none(&bandwidth) && invalid_number(&bandwidth)?) {
        blockers.push("interconnect.bandwidth_gbps".into());
    }
    let ic_type = none_if_absent(ic.get("type"));
    if !in_texts(&ic_type, &["generic-ethernet", "RoCE v2"]) {
        blockers.push("interconnect.type".into());
    }
    let hcas = none_if_absent(ic.get("hca_devices"));
    let hca_items: Option<&Vec<FixtureValue>> = match hcas.resolved() {
        FixtureValue::List(items) => Some(items),
        _ => None,
    };
    if hca_items.is_none_or(|items| {
        items
            .iter()
            .any(|item| as_str(item).is_none_or(|own| !own.as_str().is_some_and(token_matches)))
    }) {
        blockers.push("interconnect.hca_devices".into());
    }
    let gid_index = none_if_absent(ic.get("gid_index"));
    let gid_scalar_valid =
        is_none(&gid_index) || (plain_int(&gid_index) && int_at_least(&gid_index, 0));
    let gid_list_valid = match gid_index.resolved() {
        FixtureValue::List(items) if items.len() >= 2 => {
            items
                .iter()
                .all(|item| plain_int(item) && int_at_least(item, 0))
                && items.windows(2).all(|pair| {
                    matches!((pair[0].resolved(), pair[1].resolved()), (FixtureValue::Integer(a), FixtureValue::Integer(b)) if a < b)
                })
        }
        _ => false,
    };
    if !ic.contains_key("gid_index") || !(gid_scalar_valid || gid_list_valid) {
        blockers.push("interconnect.gid_index".into());
    }
    let socket_iface = none_if_absent(ic.get("socket_iface"));
    if !ic.contains_key("socket_iface")
        || (!is_none(&socket_iface)
            && as_str(&socket_iface).is_none_or(|own| !own.as_str().is_some_and(token_matches)))
    {
        blockers.push("interconnect.socket_iface".into());
    }
    let preset = none_if_absent(ic.get("platform_preset"));
    if !ic.contains_key("platform_preset")
        || (!is_none(&preset)
            && as_str(&preset).is_none_or(|own| !own.as_str().is_some_and(preset_matches)))
    {
        blockers.push("interconnect.platform_preset".into());
    }
    if equals_text(&ic_type, "RoCE v2") {
        if hca_items.is_none_or(|items| items.is_empty()) {
            blockers.push("interconnect.hca_devices".into());
        }
        if is_none(&gid_index) {
            blockers.push("interconnect.gid_index".into());
        }
        if is_none(&socket_iface) {
            blockers.push("interconnect.socket_iface".into());
        }
    }
    if equals_text(&dict_get(result, "topology_declared")?, "multi") {
        let nodes = dict_get(result, "nodes")?;
        let node_list: Option<&Vec<FixtureValue>> = match nodes.resolved() {
            FixtureValue::List(items) => Some(items),
            _ => None,
        };
        let roles: Vec<FixtureValue> = match node_list {
            Some(items) => items
                .iter()
                .filter(|node| matches!(node.resolved(), FixtureValue::Object(_)))
                .map(|node| dict_get(node, "role"))
                .collect::<Res<Vec<_>>>()?,
            None => Vec::new(),
        };
        if count_equal(&roles, "main") != 1 || count_equal(&roles, "sub") < 1 {
            blockers.push("nodes.roster".into());
        }
        if let Some(items) = node_list {
            for (index, node) in items.iter().enumerate() {
                if !matches!(node.resolved(), FixtureValue::Object(_)) {
                    blockers.push(format!("nodes[{index}]"));
                    continue;
                }
                if !in_texts(&dict_get(node, "role")?, &["main", "sub"]) {
                    blockers.push(format!("nodes[{index}].role"));
                }
                if !valid_host(&dict_get(node, "host")?) {
                    blockers.push(format!("nodes[{index}].host"));
                }
            }
        }
    }
    let unique: std::collections::BTreeSet<String> = blockers.into_iter().collect();
    Ok(strings_value(unique.into_iter().collect()))
}

fn strings_value(items: Vec<String>) -> FixtureValue {
    FixtureValue::List(items.iter().map(|item| text(item)).collect())
}

#[test]
fn gpu_profile_fixtures() {
    for (gpu, csv, wsl, expected) in [
        ("GB10", "[N/A], 12.1", false, "unified"),
        ("5090", "32607, 12.0", true, "wsl_discrete"),
        ("4090", "24564, 8.9", false, "linux_discrete"),
        ("PRO6000", "97887, 12.0", false, "linux_discrete"),
    ] {
        let observed = parse_gpu_memory(csv).unwrap();
        let profile = crate::host_safety_floor::host_profile(observed.model, wsl);
        assert_eq!(profile, Some(expected), "{gpu}");
        println!("PROFILE {gpu} {expected}");
    }
}
