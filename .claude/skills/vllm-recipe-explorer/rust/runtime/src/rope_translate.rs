//! `rope_scaling_translate.py`: a context-extension declaration translated into the `--hf-overrides` a serve needs.
//!
//! `translate(cfg, target_len, factor=None)` finds the model's native `max_position_embeddings`, decides whether the target needs an
//! extension, finds the rope dictionary (the first container that is a dictionary, even an empty one), refuses a rope that already
//! declares an extension, derives or checks the YaRN factor, and returns the **merged** override: every existing rope key is carried,
//! with `rope_type`, `factor` and `original_max_position_embeddings` set. It states what is unverified (`unknowns`) instead of hiding it.
//!
//! The order of the original is kept, and so are its types and failures: the native size (an int or float, `bool` included, converted
//! with `int()`, which may fail before the target is looked at), then `int(target_len)`, then (no native size) the unknown verdict,
//! (target not above native) the no-extension verdict, the container search, the rope type test against `EXTENDABLE_ROPE_TYPES`
//! (tuple membership: `==`), the factor (`float(factor)` when it is truthy, otherwise the **integer** `ceil(int(target) / native)`),
//! the under-factor test (`native * f < int(target)`), the merge, the reasons, then the unknowns about mrope and partial rotary
//! factor. Nothing is bounded, defaulted or guarded that the original does not guard: a zero native size without a factor is its
//! `ZeroDivisionError`, a NaN is its `ValueError`, an infinity its `OverflowError`.
//!
//! The two module globals the declared profile may change are values given to each call ([`Profile`]); an alias or identity of a
//! caller's tuple is not modelled.

use crate::operation_record::{
    float_of, int_of, integer, string, text, truthy, Members, ObjectFields,
};
use crate::pyexpr::{exception, Res};
use agent_runtime_support::decimal::{float_from_int, int_from_float, int_true_divide};
use agent_runtime_support::json::wire::Record;
use agent_runtime_support::json::wire::Text;
use agent_runtime_support::repr_text::format_general_decimal;
use num_bigint::BigInt;

pub const MODULE: &str = "rope_scaling_translate";

/// `ROPE_CONTAINERS`: where the rope settings live (two layouts of transformers coexist).
pub const ROPE_CONTAINERS: [&[&str]; 4] = [
    &["text_config", "rope_parameters"],
    &["text_config", "rope_scaling"],
    &["rope_parameters"],
    &["rope_scaling"],
];

/// The two globals of the module the profile declares, as values for one call: ordered paths of string keys (an empty path is the
/// config itself) and the rope types an extension may start from (JSON scalars).
#[derive(Clone, Debug)]
pub struct Profile {
    pub containers: Vec<Vec<Text<'static>>>,
    pub extendable: Vec<Record>,
}

impl Profile {
    /// The globals as the module defines them: `EXTENDABLE_ROPE_TYPES = ("default", "linear", None)`.
    pub fn canonical() -> Profile {
        Profile {
            containers: ROPE_CONTAINERS
                .iter()
                .map(|path| path.iter().map(|key| Text::from(key.to_string())).collect())
                .collect(),
            extendable: vec![string("default"), string("linear"), Record::Null],
        }
    }

    /// The profile as JSON arrays (`{"ROPE_CONTAINERS": [[...], ...], "EXTENDABLE_ROPE_TYPES": [...]}`).
    pub fn to_value(&self) -> Record {
        let mut all = Vec::new();
        all.set(
            "ROPE_CONTAINERS",
            Record::Array(
                self.containers
                    .iter()
                    .map(|path| {
                        Record::Array(
                            path.iter()
                                .cloned()
                                .map(|value| Record::String(text(&value)))
                                .collect(),
                        )
                    })
                    .collect(),
            ),
        );
        all.set(
            "EXTENDABLE_ROPE_TYPES",
            Record::Array(self.extendable.clone()),
        );
        Record::Object(all)
    }

    /// Replaces what the object names: `ROPE_CONTAINERS` an array of arrays of strings, `EXTENDABLE_ROPE_TYPES` an array of JSON
    /// scalars (null, bool, number, string). Anything else, or another member, is the error text.
    pub fn replace_from(&mut self, given: &Record) -> Result<(), String> {
        let Record::Object(members) = given else {
            return Err("globals must be an object".to_string());
        };
        for (name, value) in members.iter() {
            match (name.as_str(), value) {
                (Some("ROPE_CONTAINERS"), Record::Array(paths)) => {
                    let mut parsed = Vec::new();
                    for path in paths {
                        let Record::Array(keys) = path else {
                            return Err("ROPE_CONTAINERS holds arrays of strings".to_string());
                        };
                        let mut one = Vec::new();
                        for key in keys {
                            match key {
                                Record::String(text) => one.push((text).clone().into_owned()),
                                _ => {
                                    return Err(
                                        "ROPE_CONTAINERS holds arrays of strings".to_string()
                                    )
                                }
                            }
                        }
                        parsed.push(one);
                    }
                    self.containers = parsed;
                }
                (Some("EXTENDABLE_ROPE_TYPES"), Record::Array(kinds)) => {
                    if kinds.iter().any(|kind| {
                        // The scalar's own kind: a literal `NaN` of a request arrives as the shared object carrier.
                        !matches!(
                            kind,
                            Record::Null
                                | Record::Bool(_)
                                | Record::Integer(_)
                                | Record::Float(_)
                                | Record::String(_)
                        )
                    }) {
                        return Err("EXTENDABLE_ROPE_TYPES holds JSON scalars".to_string());
                    }
                    self.extendable = kinds.clone();
                }
                _ => return Err(format!("globals member {} is not usable", repr(name))),
            }
        }
        Ok(())
    }
}

fn repr(text: &agent_runtime_support::json::wire::Text<'_>) -> String {
    agent_runtime_support::repr_text::exact::repr_code_points(text.code_points(), 0)
}

fn display(value: &Record) -> Text<'static> {
    match value {
        Record::String(text) => (text).clone().into_owned(),
        _ => Text::from(value.repr()),
    }
}

// Both settings come from JSON. NaN literals are the shared decoder constant,
// and finite integer/float comparisons compare the exact integral value.
fn rope_type_matches(left: &Record, right: &Record) -> bool {
    fn integral(value: &Record) -> Option<BigInt> {
        match value {
            Record::Bool(flag) => Some(BigInt::from(*flag)),
            Record::Integer(digits) => Some(digits.parse().expect("validated integer")),
            Record::Float(number) if number.is_finite() && number.fract() == 0.0 => {
                int_from_float(*number).ok()
            }
            _ => None,
        }
    }

    match (left, right) {
        (Record::Float(a), Record::Float(b)) => a == b || (a.is_nan() && b.is_nan()),
        (
            Record::Bool(_) | Record::Integer(_) | Record::Float(_),
            Record::Bool(_) | Record::Integer(_) | Record::Float(_),
        ) => integral(left)
            .zip(integral(right))
            .is_some_and(|(a, b)| a == b),
        _ => left == right,
    }
}

#[derive(Clone)]
pub(crate) enum Factor {
    Int(BigInt),
    Float(f64),
}

fn factor_record(value: Factor) -> Record {
    match value {
        Factor::Int(number) => integer(number),
        Factor::Float(number) => Record::Float(number),
    }
}

fn dotted(path: &[Text<'static>]) -> Text<'static> {
    let mut text = Text::default();
    for (position, key) in path.iter().enumerate() {
        if position > 0 {
            text.push_str(".");
        }
        text.push_text(key);
    }
    text
}

/// `cur[key]` when `cur` is a dictionary holding `key`.
fn step<'a>(current: &'a Record, key: &Text<'static>) -> Option<&'a Record> {
    match current {
        Record::Object(map) => map
            .iter()
            .find(|(name, _)| name.code_points().eq(key.code_points()))
            .map(|(_, value)| value),
        _ => None,
    }
}

/// `_get(cfg, path)`: the dictionary at the path, `None` for anything else.
fn container_at<'a>(cfg: &'a Record, path: &[Text<'static>]) -> Option<&'a Members> {
    let mut current = cfg;
    for key in path {
        current = step(current, key)?;
    }
    match current {
        Record::Object(map) => Some(map),
        _ => None,
    }
}

/// `_max_pos(cfg)`: the first of `text_config.max_position_embeddings` and `max_position_embeddings` that is an `int` or `float`
/// (a `bool` is an `int`), converted with `int()`, and the dotted path it came from.
fn native_size(cfg: &Record) -> Res<Option<(BigInt, &'static str)>> {
    for path in [
        &["text_config", "max_position_embeddings"][..],
        &["max_position_embeddings"][..],
    ] {
        let mut current = cfg;
        let mut found = true;
        for key in path {
            match step(current, &Text::from(key.to_string())) {
                Some(next) => current = next,
                None => {
                    found = false;
                    break;
                }
            }
        }
        if found
            && matches!(
                current,
                Record::Bool(_) | Record::Integer(_) | Record::Float(_)
            )
        {
            let name = if path.len() == 2 {
                "text_config.max_position_embeddings"
            } else {
                "max_position_embeddings"
            };
            return Ok(Some((int_of(current)?, name)));
        }
    }
    Ok(None)
}

fn get(container: &Members, key: &str) -> Record {
    container.field(key).cloned().unwrap_or(Record::Null)
}

/// `"%g" % f` of the factor (a float, or the derived int).
fn format_factor(value: &Factor) -> Res<String> {
    let number = match value {
        Factor::Int(number) => float_from_int(number).map_err(exception)?,
        Factor::Float(number) => *number,
    };
    Ok(format_general_decimal(number, 6, false))
}

fn message(parts: &[&Text<'static>]) -> Text<'static> {
    let mut text = Text::default();
    for part in parts {
        text.push_text(part);
    }
    text
}

fn plain(text: &str) -> Text<'static> {
    Text::from(text.to_string())
}

pub(crate) struct Translation {
    target: BigInt,
    native: Option<(BigInt, &'static str)>,
    pub needed: Option<bool>,
    pub overrides: Option<Members>,
    pub container_path: Option<Text<'static>>,
    pub factor: Option<Factor>,
    pub unknowns: Vec<Text<'static>>,
    pub reasons: Vec<Text<'static>>,
}

impl Translation {
    pub fn into_wire(self) -> Members {
        let mut out = Vec::new();
        out.set("target_len", integer(self.target));
        let (native, source) = self
            .native
            .map_or((Record::Null, Record::Null), |(size, name)| {
                (integer(size), string(name))
            });
        out.set("native_max_position_embeddings", native);
        out.set("native_source", source);
        out.set("needed", self.needed.map_or(Record::Null, Record::Bool));
        out.set(
            "hf_overrides",
            self.overrides.map_or(Record::Null, Record::Object),
        );
        out.set(
            "container_path",
            self.container_path
                .map_or(Record::Null, |value| Record::String(text(&value))),
        );
        out.set("factor", self.factor.map_or(Record::Null, factor_record));
        out.set(
            "unknowns",
            Record::Array(
                self.unknowns
                    .into_iter()
                    .map(|value| Record::String(text(&value)))
                    .collect(),
            ),
        );
        out.set(
            "reasons",
            Record::Array(
                self.reasons
                    .into_iter()
                    .map(|value| Record::String(text(&value)))
                    .collect(),
            ),
        );
        out
    }
}

/// Returns the reachable length, truncated for the error message, when the factor falls short.
fn undershoot(native: &BigInt, factor: &Factor, target: &BigInt) -> Res<Option<BigInt>> {
    match factor {
        Factor::Int(factor) => {
            let reach = native * factor;
            Ok((reach < *target).then_some(reach))
        }
        Factor::Float(factor) => {
            let reach = float_from_int(native).map_err(exception)? * factor;
            // NaN compares false, and positive infinity is above every integer.
            // Negative infinity falls short but cannot be truncated for the diagnostic.
            if reach.is_nan() || reach == f64::INFINITY {
                return Ok(None);
            }
            let whole = int_from_float(reach).map_err(exception)?;
            let below = whole < *target || (whole == *target && reach.fract() < 0.0);
            Ok(below.then_some(whole))
        }
    }
}

/// `translate(cfg, target_len, factor=None)`: converts external arguments in their original order.
pub fn translate(
    profile: &Profile,
    cfg: &Record,
    target_len: &Record,
    factor: &Record,
) -> Res<Members> {
    let native = native_size(cfg)?;
    let target = int_of(target_len)?;
    decide(profile, cfg, native, target, || {
        if truthy(factor) {
            float_of(factor).map(Some)
        } else {
            Ok(None)
        }
    })
    .map(Translation::into_wire)
}

pub(crate) fn translate_config(
    profile: &Profile,
    cfg: &Record,
    target: BigInt,
    factor: Option<f64>,
) -> Res<Translation> {
    let native = native_size(cfg)?;
    decide(profile, cfg, native, target, || {
        Ok(factor.filter(|&f| f != 0.0))
    })
}

fn decide(
    profile: &Profile,
    cfg: &Record,
    native: Option<(BigInt, &'static str)>,
    target: BigInt,
    explicit_factor: impl FnOnce() -> Res<Option<f64>>,
) -> Res<Translation> {
    let mut out = Translation {
        target,
        native,
        needed: None,
        overrides: None,
        container_path: None,
        factor: None,
        unknowns: Vec::new(),
        reasons: Vec::new(),
    };
    let Some((native, _)) = &out.native else {
        out.reasons.push(
            plain(
                "모델 config 에서 max_position_embeddings 를 찾지 못했다 — 확장 필요 여부를 판정할 수 없다(추측하지 않는다).",
            ),
        );
        return Ok(out);
    };
    let target = &out.target;
    if target <= native {
        out.needed = Some(false);
        out.reasons.push(message(&[
            &plain("목표 "),
            &plain(&target.to_string()),
            &plain(" ≤ 네이티브 "),
            &plain(&native.to_string()),
            &plain(" — 확장이 필요 없다. rope 인자를 넣지 않는 것이 옳다."),
        ]));
        return Ok(out);
    }
    out.needed = Some(true);

    let found = profile
        .containers
        .iter()
        .find_map(|path| container_at(cfg, path).map(|container| (container, path)));
    let Some((container, path)) = found else {
        let mut text = Text::from("rope 설정 딕셔너리를 찾지 못했다(");
        let mut joined = Text::default();
        for (position, path) in profile.containers.iter().enumerate() {
            if position > 0 {
                joined.push_str(" · ");
            }
            joined.push_text(&dotted(path));
        }
        text.push_text(&joined);
        text.push_str(
            " 어디에도 없다) — 어느 키에 얹어야 하는지 모른 채 override 를 만들면 조용히 무시된다.",
        );
        out.reasons.push(text);
        return Ok(out);
    };
    out.container_path = Some(dotted(path));

    let rope_type = {
        let first = get(container, "rope_type");
        if truthy(&first) {
            first
        } else {
            get(container, "type")
        }
    };
    if !profile
        .extendable
        .iter()
        .any(|kind| rope_type_matches(kind, &rope_type))
    {
        out.reasons.push(message(&[
                &plain("이미 rope_type="),
                &plain(&rope_type.repr()),
                &plain(
                    " 로 선언돼 있다 — 그 위에 YaRN 을 얹으면 **이중 적용**이다. 모델이 이미 확장된 것인지 먼저 확인하라.",
                ),
        ]));
        return Ok(out);
    }

    let factor = if let Some(factor) = explicit_factor()? {
        Factor::Float(factor)
    } else {
        let quotient = int_true_divide(target, native).map_err(exception)?;
        Factor::Int(int_from_float(quotient.ceil()).map_err(exception)?)
    };
    if let Some(reached) = undershoot(native, &factor, target)? {
        let shown = format_factor(&factor)?;
        out.reasons.push(message(&[
            &plain("factor "),
            &plain(&shown),
            &plain(" 로는 "),
            &plain(&target.to_string()),
            &plain(" 에 닿지 않는다("),
            &plain(&native.to_string()),
            &plain(" × "),
            &plain(&shown),
            &plain(" = "),
            &plain(&reached.to_string()),
            &plain("). 선언한 factor 가 목표와 어긋난다 — 둘 중 하나가 틀렸다."),
        ]));
        return Ok(out);
    }
    // The merge: every existing key is carried; a replaced key keeps its place, a new one is appended.
    let mut merged = container.clone();
    merged.set("rope_type", string("yarn"));
    merged.set("factor", factor_record(factor.clone()));
    merged.set("original_max_position_embeddings", integer(native));
    for key in path.iter().rev() {
        let mut wrapper = Vec::new();
        wrapper.push((text(key), Record::Object(merged)));
        merged = wrapper;
    }
    out.overrides = Some(merged);
    let mut names: Vec<Text<'static>> = container
        .iter()
        .map(|(name, _)| (name).clone().into_owned())
        .collect();
    names.sort_by(|a, b| a.code_points().cmp(b.code_points()));
    let mut listed = Text::default();
    for (position, name) in names.iter().enumerate() {
        if position > 0 {
            listed.push_str(", ");
        }
        listed.push_text(name);
    }
    if listed.is_empty() {
        listed = plain("없음");
    }
    out.reasons.push(message(&[
            &plain("네이티브 "),
            &plain(&native.to_string()),
            &plain(" → 목표 "),
            &plain(&target.to_string()),
            &plain(" 를 YaRN factor "),
            &plain(&format_factor(&factor)?),
            &plain(" 로 연다. 기존 rope 키("),
            &listed,
            &plain(")를 **전부 실어** 보낸다 — 딕셔너리를 갈아끼우면 그 키들이 조용히 사라지고 위치 인코딩이 바뀐다."),
    ]));
    out.factor = Some(factor);

    let (interleaved, section) = (
        get(container, "mrope_interleaved"),
        get(container, "mrope_section"),
    );
    if truthy(&interleaved) || truthy(&section) {
        out.unknowns.push(message(&[
                &plain("mrope(interleaved="),
                &plain(&interleaved.repr()),
                &plain(" · section="),
                &plain(&section.repr()),
                &plain(") 위에서 YaRN 이 어떻게 합성되는지 이 하드웨어·이 vLLM 에서 검증된 바 없다. 스모크가 유일한 중재자다."),
        ]));
    }
    let prf = get(container, "partial_rotary_factor");
    if !matches!(&prf, Record::Null) && float_of(&prf)? != 1.0 {
        out.unknowns.push(message(&[
                &plain("partial_rotary_factor="),
                &display(&prf),
                &plain(" — 회전 차원이 head_dim 의 일부다. YaRN 의 주파수 보간이 부분 회전 구간에만 적용되는지 전 차원에 걸리는지는 구현 의존이며 미검증이다."),
        ]));
    }
    Ok(out)
}
