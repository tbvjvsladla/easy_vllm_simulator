//! `resolve_build_track.py`: the build-track proposal, the torch CUDA arch mapping and the module's small helpers, as the original computes them
//! (Python truthiness, `str()`, tuple comparison, `str.isdigit`/`isalpha`/`strip`, `int()` of digit strings).

use recipe_runtime::escalation::Raised;

use crate::pytext::{argument_text, int_of_digits, is_alpha, is_digit, py_str};
use crate::shell_json::Field;
use crate::tagged::{Argument, ArgumentMap};
use crate::thrown::{Done, Thrown};
use agent_runtime_support::serde_json::Value;
use num_bigint::BigInt;

/// `_MANIFEST_SM_KEYS`: the manifest keys that may hold the compute capability, in priority order.
pub const MANIFEST_SM_KEYS: [&str; 4] = [
    "compute_capability",
    "sm_arch",
    "gpu_compute_capability",
    "cuda_arch",
];

fn text(value: &str) -> Argument {
    Argument::str(value)
}

/// `_MANIFEST_SM_KEYS` as the value Python holds.
pub fn manifest_sm_keys() -> Argument {
    Argument::Tuple(MANIFEST_SM_KEYS.iter().map(|key| text(key)).collect())
}

/// `norm_release(v)`: `(major, minor)` of a torch pin, `(major, 0)` for one number, `None` when nothing parses or `v` is falsy. Only the first two
/// numeric parts are read; a character that is a digit but not a decimal digit makes `int()` raise where it is read.
pub fn norm_release(v: &Argument) -> Done<Argument> {
    if !v.is_truthy() {
        return Ok(Argument::None);
    }
    Ok(
        release_parts(&argument_text(v)?)?.map_or(Argument::None, |(major, minor)| {
            Argument::Tuple(vec![Argument::Int(major), Argument::Int(minor)])
        }),
    )
}

fn release_parts(pin: &str) -> Done<Option<(BigInt, BigInt)>> {
    let head = pin.trim();
    let mut digits: Vec<BigInt> = Vec::new();
    let mut current: Vec<u32> = Vec::new();
    for ch in head.chars().map(u32::from) {
        if is_digit(ch) {
            current.push(ch);
        } else if ch == u32::from('.') && !current.is_empty() {
            digits.push(int_of_digits(&current)?);
            current.clear();
            if digits.len() == 2 {
                break;
            }
        } else {
            break;
        }
    }
    if !current.is_empty() && digits.len() < 2 {
        digits.push(int_of_digits(&current)?);
    }
    let mut digits = digits.into_iter();
    Ok(digits
        .next()
        .map(|major| (major, digits.next().unwrap_or_default())))
}

fn dict(entries: Vec<(&str, Argument)>) -> ArgumentMap {
    let mut map = ArgumentMap::new();
    for (key, value) in entries {
        map.set(key, value);
    }
    map
}

/// `propose_track(torch_pin)`: `{"decision", "rationale"}` (a proposal; the smoke arbitrates).
pub fn propose_track(torch_pin: &Argument) -> Done<Argument> {
    let pin = argument_text(torch_pin)?;
    let release = if torch_pin.is_truthy() {
        release_parts(&pin)?
    } else {
        None
    };
    let TrackProposal {
        decision,
        rationale,
    } = proposal(&pin, release, &Facts::default());
    Ok(Argument::Dict(dict(vec![
        ("decision", text(decision)),
        ("rationale", Argument::str(&rationale)),
    ])))
}

pub(crate) struct TrackProposal {
    pub(crate) decision: &'static str,
    pub(crate) rationale: String,
}

/// The facts the wheel track stands on (plan_26120817 D8): the NGC image's `PYTORCH_BUILD_VERSION`, whether a wheel asset exists for the
/// architecture, and a track the human named. Nothing here is a threshold: without the facts no wheel is proposed.
#[derive(Clone, Debug, Default)]
pub struct Facts {
    /// `PYTORCH_BUILD_VERSION` of the chosen NGC image (`resolve_ngc_tag.sh`).
    pub ngc_torch: Option<String>,
    /// The arch wheel asset (`resolve_wheel.sh`): `Some(name)`, `Some("none")` when the release has none, `None` when not supplied.
    pub wheel_asset: Option<String>,
    /// A track the human named (`wheel` or `source-build`); it wins.
    pub requested: Option<String>,
}

/// The release parts of a version text with trailing zeros removed (`2.10.0a0+x` → `[2, 10]`).
fn trimmed_release(text: &str) -> Option<Vec<String>> {
    let version = crate::pep440_spec::parse_version(text)?;
    let mut parts: Vec<String> = version
        .release_parts()
        .iter()
        .map(ToString::to_string)
        .collect();
    while parts.last().is_some_and(|part| part == "0") {
        parts.pop();
    }
    Some(parts)
}

/// Whether the declared torch pin's release is a prefix of the NGC build's release (`2.10.0` ↔ `2.10.0a0+a36e1d3`).
pub fn torch_prefix_matches(pin: &str, ngc_torch: &str) -> bool {
    match (trimmed_release(pin), trimmed_release(ngc_torch)) {
        (Some(pin), Some(ngc)) => !pin.is_empty() && ngc.starts_with(&pin),
        _ => false,
    }
}

fn proposal(pin: &str, release: Option<(BigInt, BigInt)>, facts: &Facts) -> TrackProposal {
    if let Some(requested) = facts.requested.as_deref() {
        let decision = if requested == "wheel" { "wheel" } else { "source-build" };
        return TrackProposal {
            decision,
            rationale: format!("사람이 명시한 트랙 {decision} 우선(HITL). 스모크가 최종 중재."),
        };
    }
    let Some((major, minor)) = release else {
        let rationale = format!(
            "torch 핀 '{pin}' 파싱 실패 — 보수적으로 source-build 제안. 스모크가 최종 중재."
        );
        return TrackProposal {
            decision: "source-build",
            rationale,
        };
    };
    let source = |rationale: String| TrackProposal {
        decision: "source-build",
        rationale,
    };
    let (Some(ngc), Some(asset)) = (facts.ngc_torch.as_deref(), facts.wheel_asset.as_deref()) else {
        return source(format!(
            "torch {major}.{minor} — wheel 성립 사실(NGC PYTORCH_BUILD_VERSION·arch wheel 자산) 미제공 → source-build 제안(HITL ①). 스모크가 최종 중재."
        ));
    };
    if !torch_prefix_matches(pin, ngc) {
        return source(format!(
            "torch {pin} 이 NGC PYTORCH_BUILD_VERSION {ngc} 와 접두어 불일치 → prebuilt _C ABI 불성립 → source-build 제안(HITL ①). 스모크가 최종 중재."
        ));
    }
    if asset.is_empty() || asset == "none" {
        return source(format!(
            "torch {pin} ↔ NGC {ngc} 접두어 일치하나 arch wheel 자산 부재 → source-build 제안(HITL ①). 스모크가 최종 중재."
        ));
    }
    TrackProposal {
        decision: "wheel",
        rationale: format!(
            "torch {pin} ↔ NGC PYTORCH_BUILD_VERSION {ngc} 접두어 일치 + arch wheel 자산 {asset} 실재 → wheel 트랙 제안(--no-deps 설치). 스모크가 최종 중재."
        ),
    }
}

/// `map_torch_cuda_arch(sm)`: `sm_121a` → `12.1a`, `sm_90a` → `9.0a`, `89` → `8.9`; a dotted value passes; the last character of a digit string is the
/// minor version as written; anything unrecognised is returned as `str(sm).strip()`.
pub fn map_torch_cuda_arch(sm: &Argument) -> Done<Argument> {
    if !sm.is_truthy() {
        return Ok(Argument::None);
    }
    cuda_arch(&argument_text(sm)?).map(|text| Argument::str(&text))
}

fn cuda_arch(sm: &str) -> Done<String> {
    let original = sm.trim();
    let mut s: Vec<u32> = original.chars().map(u32::from).collect();
    // `s.lower().startswith("sm_")`: only ASCII `S`/`M` lower to `s`/`m`
    if s.len() >= 3
        && matches!(s[0], 0x53 | 0x73)
        && matches!(s[1], 0x4D | 0x6D)
        && s[2] == u32::from('_')
    {
        s.drain(..3);
    }
    let mut suffix: Vec<u32> = Vec::new();
    if let Some(&last) = s.last() {
        if is_alpha(last) {
            suffix.push(last);
            s.pop();
        }
    }
    let join = |parts: &[&[u32]]| {
        parts
            .iter()
            .flat_map(|part| part.iter().copied())
            .filter_map(char::from_u32)
            .collect::<String>()
    };
    let dot = [u32::from('.')];
    if s.contains(&dot[0]) {
        return Ok(join(&[&s, &suffix]));
    }
    if !s.is_empty() && s.iter().all(|&c| is_digit(c)) {
        if s.len() >= 2 {
            let (head, last) = (&s[..s.len() - 1], &s[s.len() - 1..]);
            let major = int_of_digits(head)?;
            return Ok(format!("{major}.{}", join(&[last, &suffix])));
        }
        let mut out = join(&[&s]);
        out.push_str(".0");
        out.push_str(&join(&[&suffix]));
        return Ok(out);
    }
    Ok(original.to_owned())
}

pub(crate) fn resolve_text(
    pin: &str,
    sm: Option<&str>,
    facts: &Facts,
) -> Done<(TrackProposal, Option<String>)> {
    let track = proposal(pin, release_parts(pin)?, facts);
    let arch = sm.filter(|sm| !sm.is_empty()).map(cuda_arch).transpose()?;
    Ok((track, arch))
}

pub(crate) fn native_manifest_arch(manifest: &Value) -> Done<Option<(String, &'static str)>> {
    let Some(fields) = manifest.as_object() else {
        return Err(Thrown::builtin(
            "AttributeError",
            &format!(
                "'{}' object has no attribute 'get'",
                Argument::from(manifest).type_name()
            ),
        ));
    };
    Ok(MANIFEST_SM_KEYS.iter().find_map(|&key| {
        let value = Field::Native(fields.get(key)?);
        value.truthy().then(|| (value.display(), key))
    }))
}

/// `sm_from_manifest(manifest)`: `(str(value), key)` of the first truthy alias in priority order, else `(None, None)`; a manifest that is not a mapping has
/// no `.get`.
pub fn sm_from_manifest(manifest: &Argument) -> Done<Argument> {
    for key in MANIFEST_SM_KEYS {
        let Argument::Dict(map) = manifest.peel() else {
            return Err(Thrown::builtin(
                "AttributeError",
                &format!("'{}' object has no attribute 'get'", manifest.type_name()),
            ));
        };
        if let Some(value) = map.get(key) {
            if value.is_truthy() {
                return Ok(Argument::Tuple(vec![
                    Argument::Str(py_str(value)),
                    text(key),
                ]));
            }
        }
    }
    Ok(Argument::Tuple(vec![Argument::None, Argument::None]))
}

/// `resolve(torch_pin, sm_arch)`: the fragment merged into `resolved.json`.
pub fn resolve(torch_pin: &Argument, sm_arch: &Argument) -> Done<Argument> {
    let Argument::Dict(mut track) = propose_track(torch_pin)? else {
        unreachable!("propose_track returns a dict")
    };
    track.set("arbiter", text("smoke"));
    let arch = map_torch_cuda_arch(sm_arch)?;
    Ok(Argument::Dict(dict(vec![
        ("build_track", Argument::Dict(track)),
        (
            "source_build",
            Argument::Dict(dict(vec![("torch_cuda_arch", arch)])),
        ),
    ])))
}

/// `_require(condition, message)`: `AssertionError(message)` unless the condition is truthy.
pub fn require(condition: &Argument, message: &Argument) -> Done<Argument> {
    if condition.is_truthy() {
        return Ok(Argument::None);
    }
    let mut raised = Raised::new("AssertionError", "builtins", py_str(message).to_string());
    raised.module = "builtins".to_string();
    Err(Thrown::plain(raised))
}

/// `_strip_inline_comment(val)`: `val` without a `#` that is outside quotes and follows a space (not at index 0). The quote state toggles on
/// the same quote character and opens on either; there is no escape.
pub fn strip_inline_comment(val: &Argument) -> Done<Argument> {
    match val.peel() {
        Argument::Str(text) => Ok(
            text_comment_index(text.code_points().enumerate()).map_or_else(
                || val.clone(),
                |index| {
                    Argument::Str(agent_runtime_support::json::wire::Text::from_code_points(
                        text.code_points().take(index).collect(),
                    ))
                },
            ),
        ),
        Argument::List(items) | Argument::Tuple(items) => {
            let is_text = |item: &Argument, wanted: &str| matches!(item.peel(), Argument::Str(text) if text.as_str() == Some(wanted));
            let mut quote: Option<Argument> = None;
            for (index, item) in items.iter().enumerate() {
                if is_text(item, "'") || is_text(item, "\"") {
                    quote = match &quote {
                        Some(open) if open == item => None,
                        Some(open) => Some(open.clone()),
                        None => Some(item.clone()),
                    };
                } else if is_text(item, "#")
                    && quote.is_none()
                    && index > 0
                    && is_text(&items[index - 1], " ")
                {
                    let head = items[..index].to_vec();
                    return Ok(if matches!(val.peel(), Argument::Tuple(_)) {
                        Argument::Tuple(head)
                    } else {
                        Argument::List(head)
                    });
                }
            }
            Ok(val.clone())
        }
        Argument::Dict(map) => {
            // iterating a dict is its keys; `val[i - 1]` is a lookup by an integer, which a JSON object never holds
            let keys: Vec<Argument> = map
                .iter()
                .map(|(key, _)| Argument::Str(key.clone()))
                .collect();
            let mut quote: Option<Argument> = None;
            for (index, key) in keys.iter().enumerate() {
                let is = |wanted: &str| matches!(key, Argument::Str(text) if text.as_str() == Some(wanted));
                if is("'") || is("\"") {
                    quote = match &quote {
                        Some(open) if open == key => None,
                        Some(open) => Some(open.clone()),
                        None => Some(key.clone()),
                    };
                } else if is("#") && quote.is_none() && index > 0 {
                    return Err(Thrown::builtin("KeyError", &(index - 1).to_string()));
                }
            }
            Ok(val.clone())
        }
        other => Err(Thrown::builtin(
            "TypeError",
            &format!("'{}' object is not iterable", other.type_name()),
        )),
    }
}

pub(crate) fn text_comment_index(points: impl Iterator<Item = (usize, u32)>) -> Option<usize> {
    let mut quote = None;
    let mut previous = None;
    for (index, ch) in points {
        if ch == u32::from('\'') || ch == u32::from('"') {
            quote = if quote == Some(ch) {
                None
            } else {
                quote.or(Some(ch))
            };
        } else if ch == u32::from('#') && quote.is_none() && previous == Some(u32::from(' ')) {
            return Some(index);
        }
        previous = Some(ch);
    }
    None
}
