//! The decode-performance suspicion threshold: a Rust port of
//! `.claude/skills/adversarial-benchmark/scripts/roofline.py`.
//!
//! `R_fp` is the forward passes per second a memory-bandwidth-bound decode could reach at 100 % utilisation,
//! `R_token = accept_len × R_fp` the token rate with speculative decoding, `expected_achievable` the MBU-corrected
//! acceptance line. The numbers are derived from a model directory (config + safetensors headers, never the
//! weights) and the hardware facts in a manifest. Every input problem is either a fatal [`Stop::Die`] (the
//! original's `_die`, exit 2) or an uncaught Python exception ([`Stop::Raise`], exit 1); nothing is silently
//! replaced by a default except where the original does so and says so in `notes` / `tp_source`.
//!
//! `accept_len` provenance (the closed vocabulary below) is owned here because this module emits the field; the
//! verdict module and the judge launcher import it.

use crate::campaign_record::{CampaignField as JsonField, CampaignRecord as JsonRecord};
use crate::guidellm::Failure;
use crate::pyjson::{decode_file_text, decode_utf8_strict, loads_text, LoadError};
use crate::pynumber::{
    float_call, float_from_int, float_from_str, int_call, int_from_float, int_from_str,
    round_to_places, PyException,
};
use crate::pyops::{compare, num_of, Compare, Num};
use agent_runtime_support::text::{is_decimal_point as is_decimal_digit, CodePointString as PyStr};
use crate::pyvalue::{PyDict, PyValue};
use crate::report_support::ReportValue;
use agent_runtime_support::repr_text::format_fixed_decimal;
use agent_runtime_support::serde_json::Value;
use num_bigint::{BigInt, Sign};
use num_traits::{Signed, ToPrimitive, Zero};
use std::path::PathBuf;

pub const GIB: u64 = 1024 * 1024 * 1024;

pub const ACCEPT_LEN_MEASURED: &str = "measured";
pub const ACCEPT_LEN_DECLARED: &str = "declared";
pub const ACCEPT_LEN_DECLARED_ABSENT: &str = "declared-absent";
pub const ACCEPT_LEN_ABSENT: &str = "absent";
pub const ACCEPT_LEN_SOURCES: [&str; 4] = [
    ACCEPT_LEN_MEASURED,
    ACCEPT_LEN_DECLARED,
    ACCEPT_LEN_DECLARED_ABSENT,
    ACCEPT_LEN_ABSENT,
];
/// The sources that carry a value; only these may build `R_token`.
pub const ACCEPT_LEN_VALUE_SOURCES: [&str; 2] = [ACCEPT_LEN_MEASURED, ACCEPT_LEN_DECLARED];

/// Peak memory bandwidth in GB/s (10^9 bytes/s) by case-insensitive substring of the GPU model, in lookup order.
pub const GPU_PEAK_BW_GBPS: [(&str, f64); 10] = [
    ("gb10", 273.0),
    ("rtx pro 6000", 1792.0),
    ("rtx 6000 ada", 960.0),
    ("rtx 4090", 1008.0),
    ("rtx 5090", 1792.0),
    ("h100", 3350.0),
    ("h200", 4800.0),
    ("a100", 2039.0),
    ("l40", 864.0),
    ("l40s", 864.0),
];

/// Why a run ended without a result.
#[derive(Debug)]
pub enum Stop {
    /// `_die`: `[roofline] ERROR: …` on stderr, exit 2.
    Die(PyStr),
    /// An exception nothing catches: traceback, exit 1.
    Raise(PyException),
}

impl From<PyException> for Stop {
    fn from(error: PyException) -> Self {
        Stop::Raise(error)
    }
}

fn die(text: PyStr) -> Stop {
    Stop::Die(text)
}

fn cat(parts: &[&PyStr]) -> PyStr {
    let mut out = PyStr::default();
    for part in parts {
        out.push_py(part);
    }
    out
}

fn lit(text: &str) -> PyStr {
    PyStr::new(text)
}

// ── accept_len ──────────────────────────────────────────────────────────────────

/// The state of an `accept_len` value (`accept_len_state`): valid means finite and at least 1.
#[derive(Clone, Debug, PartialEq)]
pub enum AcceptLenState {
    Unset,
    Invalid(PyValue),
    Valid(f64),
}

/// `accept_len_state(raw)`: the single predicate. A `bool` is not a number here; `OverflowError` escapes.
pub fn accept_len_state(raw: &PyValue) -> Result<AcceptLenState, PyException> {
    // Direct library callers can supply non-JSON values, including an unpeeled Shared.
    acceptance_length(
        matches!(raw, PyValue::None),
        matches!(raw, PyValue::Bool(_)),
        || float_call(raw),
    )
    .map(|state| match state {
        AcceptanceLength::Unset => AcceptLenState::Unset,
        AcceptanceLength::Invalid => AcceptLenState::Invalid(raw.clone()),
        AcceptanceLength::Valid(number) => AcceptLenState::Valid(number),
    })
}

#[derive(Clone, Copy)]
pub(crate) enum AcceptanceLength {
    Unset,
    Invalid,
    Valid(f64),
}

impl AcceptanceLength {
    pub(crate) fn read(raw: JsonField<'_>) -> Result<Self, PyException> {
        acceptance_length(raw.is_null(), raw.boolean().is_some(), || float_field(raw))
    }
}

fn acceptance_length(
    is_null: bool,
    is_bool: bool,
    to_float: impl FnOnce() -> Result<f64, PyException>,
) -> Result<AcceptanceLength, PyException> {
    if is_null {
        return Ok(AcceptanceLength::Unset);
    }
    if is_bool {
        return Ok(AcceptanceLength::Invalid);
    }
    let value = match to_float() {
        Ok(value) => value,
        Err(error) if error.is_type_or_value_error() => return Ok(AcceptanceLength::Invalid),
        Err(error) => return Err(error),
    };
    Ok(if value.is_finite() && value >= 1.0 {
        AcceptanceLength::Valid(value)
    } else {
        AcceptanceLength::Invalid
    })
}

/// `resolve_accept_len(value, source)`: the combination contract of the two options. A contradiction is a
/// fatal error, never silently repaired.
pub fn resolve_accept_len(value: Option<f64>, source: Option<&str>) -> Result<(f64, String), Stop> {
    if let Some(value) = value {
        let source = source.unwrap_or(ACCEPT_LEN_DECLARED);
        if !ACCEPT_LEN_VALUE_SOURCES.contains(&source) {
            return Err(die(lit(&format!(
                "--accept-len {} 과 --accept-len-source {source} 는 모순이다 — {source} 는 값이 없다는 뜻이다",
                crate::pyvalue::float_repr(value)
            ))));
        }
        return match acceptance_length(false, false, || Ok(value))? {
            AcceptanceLength::Valid(valid) => Ok((valid, source.to_string())),
            _ => Err(die(lit(&format!(
                "--accept-len={} 는 유효한 평균 수용길이가 아니다(유한 ∧ ≥1) — 조용히 1.0 으로 눕히지 않는다(accept_len 은 R_token 과 expected_achievable 양쪽에 곱해진다)",
                crate::pyvalue::float_repr(value)
            )))),
        };
    }
    let source = source.unwrap_or(ACCEPT_LEN_ABSENT);
    if ACCEPT_LEN_VALUE_SOURCES.contains(&source) {
        return Err(die(lit(&format!(
            "--accept-len-source {source} 는 값을 주장하는데 --accept-len 이 없다"
        ))));
    }
    Ok((1.0, source.to_string()))
}

// ── paths ───────────────────────────────────────────────────────────────────────

fn starts_with_points(text: &[u32], prefix: &[u32]) -> bool {
    text.starts_with(prefix)
}

fn points(text: &str) -> Vec<u32> {
    text.chars().map(u32::from).collect()
}

fn rstrip_slashes(text: &str) -> Vec<u32> {
    let mut chars = points(text);
    while chars.last() == Some(&u32::from('/')) {
        chars.pop();
    }
    chars
}

/// `os.path.join(a, b)` for strings.
pub fn path_join(first: &PyStr, second: &PyStr) -> PyStr {
    let slash = u32::from('/');
    let second_points = second.code_points();
    if second_points.first() == Some(&slash) {
        return second.clone();
    }
    let mut out = first.code_points().to_vec();
    if !out.is_empty() && out.last() != Some(&slash) {
        out.push(slash);
    }
    out.extend_from_slice(second_points);
    PyStr::from_code_points(out)
}

/// `_resolve_host_path`: container paths (`/app/models/…`, `/app/quant_models/…`) become host paths.
pub fn resolve_host_path(
    model_path: &PyStr,
    nas_host_root: &PyStr,
    quant_host_root: Option<&PyStr>,
) -> Result<PyStr, Stop> {
    let slash = u32::from('/');
    let model = model_path.code_points();
    let under = |root: &[u32]| {
        model == root || {
            let mut prefix = root.to_vec();
            prefix.push(slash);
            starts_with_points(model, &prefix)
        }
    };
    let quant_prefix = rstrip_slashes("/app/quant_models");
    if under(&quant_prefix) {
        let Some(quant_root) = quant_host_root.filter(|root| !root.is_empty()) else {
            return Err(die(cat(&[
                &lit("manifest quant_model_path 미전달 — /app/quant_models 매핑 불가(추측 금지): "),
                model_path,
            ])));
        };
        let relative = lstrip_slashes(&model[quant_prefix.len()..]);
        return Ok(path_join(quant_root, &PyStr::from_code_points(relative)));
    }
    let nas_prefix = rstrip_slashes("/app/models");
    if under(&nas_prefix) {
        let relative = lstrip_slashes(&model[nas_prefix.len()..]);
        return Ok(path_join(nas_host_root, &PyStr::from_code_points(relative)));
    }
    Ok(model_path.clone())
}

fn lstrip_slashes(text: &[u32]) -> Vec<u32> {
    let start = text
        .iter()
        .position(|&c| c != u32::from('/'))
        .unwrap_or(text.len());
    text[start..].to_vec()
}

fn fs_path(path: &PyStr) -> Result<PathBuf, PyException> {
    use std::os::unix::ffi::OsStringExt;
    let bytes = path
        .to_surrogateescape_bytes()
        .map_err(|failure| PyException::new("UnicodeEncodeError", failure.message()))?;
    Ok(PathBuf::from(std::ffi::OsString::from_vec(bytes)))
}

fn is_dir(path: &PyStr) -> bool {
    fs_path(path).map(|p| p.is_dir()).unwrap_or(false)
}

fn is_file(path: &PyStr) -> bool {
    fs_path(path).map(|p| p.is_file()).unwrap_or(false)
}

/// The exception `open()` raises for an I/O failure: `[Errno N] strerror: 'path'` with the errno's subclass.
pub(crate) fn open_error(error: &std::io::Error, path: &PyStr) -> PyException {
    let class = match error.raw_os_error() {
        Some(2) => "FileNotFoundError",
        Some(13) => "PermissionError",
        Some(21) => "IsADirectoryError",
        Some(20) => "NotADirectoryError",
        _ => "OSError",
    };
    PyException::new(class, crate::cli::os_error_text(error, path))
}

fn read_file(path: &PyStr) -> Result<Vec<u8>, PyException> {
    std::fs::read(fs_path(path)?).map_err(|error| open_error(&error, path))
}

fn load_error(error: LoadError) -> PyException {
    match error {
        LoadError::Decode { .. } => {
            PyException::new("json.decoder.JSONDecodeError", error.to_string())
        }
        LoadError::IntegerTooLong { .. } => PyException::new("ValueError", error.to_string()),
        LoadError::Encoding(message) => PyException::new("UnicodeDecodeError", message),
        LoadError::TooDeep { .. } => {
            let text = error.to_string();
            PyException::new(
                "RecursionError",
                text.strip_prefix("RecursionError: ")
                    .unwrap_or(&text)
                    .to_string(),
            )
        }
    }
}

/// `json.load(open(path, encoding="utf-8"))`.
fn json_file(path: &PyStr) -> Result<PyValue, PyException> {
    let bytes = read_file(path)?;
    let text = decode_file_text(&bytes).map_err(load_error)?;
    loads_text(&text).map_err(load_error)
}

pub(crate) fn json_record(path: &PyStr) -> Result<JsonRecord, PyException> {
    json_file(path).map(JsonRecord::from_wire)
}

const NULL_FIELD: JsonField<'static> = JsonField::Native(&Value::Null);

pub(crate) fn json_field<'a>(
    document: JsonField<'a>,
    key: &str,
) -> Result<JsonField<'a>, PyException> {
    Ok(object_field(document, key)?.unwrap_or(NULL_FIELD))
}

fn object_field<'a>(
    document: JsonField<'a>,
    key: &str,
) -> Result<Option<JsonField<'a>>, PyException> {
    document
        .checked_get(key)
        .map_err(|Failure { class, message }| {
            PyException::new(class, message.to_utf8().expect("field type diagnostic"))
        })
}

fn float_field(value: JsonField<'_>) -> Result<f64, PyException> {
    match value {
        JsonField::Wire(value) => float_call(value),
        JsonField::Open(_) => value.coerce_float(),
        JsonField::Native(Value::String(text)) => float_from_str(&lit(text)),
        JsonField::Native(_) => value
            .number()
            .ok_or_else(|| {
                PyException::new(
                    "TypeError",
                    format!(
                        "float() argument must be a string or a real number, not '{}'",
                        value.type_name()
                    ),
                )
            })?
            .to_f64(),
    }
}

fn int_field(value: JsonField<'_>) -> Result<BigInt, PyException> {
    match value {
        JsonField::Wire(value) => int_call(value),
        JsonField::Open(_) => value.coerce_integer(),
        JsonField::Native(Value::String(text)) => int_from_str(&lit(text)),
        JsonField::Native(_) => match value.number() {
            Some(Num::Int(number)) => Ok(number),
            Some(Num::Float(number)) => int_from_float(number),
            None => Err(PyException::new(
                "TypeError",
                format!(
                "int() argument must be a string, a bytes-like object or a real number, not '{}'",
                value.type_name()
            ),
            )),
        },
    }
}

// ── model files ─────────────────────────────────────────────────────────────────

/// A safetensors header: `{name: {data_offsets: [start, end]}}` read from the first bytes only.
fn safetensors_header(path: &PyStr) -> Result<JsonRecord, PyException> {
    use std::io::Read;
    // Only the header is read - weight shards run to many gigabytes.
    let mut file = std::fs::File::open(fs_path(path)?).map_err(|error| open_error(&error, path))?;
    let mut first = Vec::new();
    (&mut file)
        .take(8)
        .read_to_end(&mut first)
        .map_err(|error| open_error(&error, path))?;
    if first.len() < 8 {
        return Err(PyException::new(
            "struct.error",
            "unpack requires a buffer of 8 bytes",
        ));
    }
    let length = u64::from_le_bytes(first[..8].try_into().expect("8 bytes"));
    // `f.read(n)` first allocates n bytes (`PyBytes_FromStringAndSize`): an n beyond ssize_t is an OverflowError,
    // an allocation that fails is a MemoryError. Whether n bytes can be had depends on the machine, so the same
    // question is asked of this one: reserve (not touch) n bytes and see. Only what the file holds is then read.
    read_request(length, |bytes| {
        Vec::<u8>::new().try_reserve_exact(bytes).is_ok()
    })?;
    let mut header = Vec::new();
    file.take(length)
        .read_to_end(&mut header)
        .map_err(|error| open_error(&error, path))?;
    let text = decode_utf8_strict(&header).map_err(load_error)?;
    loads_text(&text)
        .map(JsonRecord::from_wire)
        .map_err(load_error)
}

/// The checks `f.read(n)` makes before reading: `n` must fit a C `ssize_t`, and `n` bytes must be allocatable
/// (`can_allocate` answers that; it is injected so the decision is testable without exhausting memory).
pub(crate) fn read_request(
    n: u64,
    can_allocate: impl FnOnce(usize) -> bool,
) -> Result<(), PyException> {
    if n > i64::MAX as u64 {
        return Err(PyException::new(
            "OverflowError",
            "Python int too large to convert to C ssize_t",
        ));
    }
    match usize::try_from(n) {
        Ok(bytes) if can_allocate(bytes) => Ok(()),
        _ => Err(PyException::new("MemoryError", "")),
    }
}

fn is_mtp(name: &[u32]) -> bool {
    let dot = u32::from('.');
    let contains = |needle: &str| {
        let needle = points(needle);
        name.windows(needle.len())
            .any(|window| window == needle.as_slice())
    };
    let mtp = points("mtp");
    let mut at = 0;
    while at + mtp.len() < name.len() {
        if name[at..].starts_with(&mtp) && (at == 0 || name[at - 1] == dot) {
            let after = name[at + mtp.len()];
            if after == dot || after == u32::from('_') {
                return true;
            }
        }
        at += 1;
    }
    if contains(".mtp_block.") {
        return true;
    }
    let layers = points("model.layers.");
    let tail = points(".mtp");
    let mut start = 0;
    while start + layers.len() <= name.len() {
        if name[start..].starts_with(&layers) {
            let mut index = start + layers.len();
            let digits_from = index;
            while index < name.len() && is_decimal_digit(name[index]) {
                index += 1;
            }
            if index > digits_from && name[index..].starts_with(&tail) {
                return true;
            }
        }
        start += 1;
    }
    false
}

fn lookup_kind(name: &[u32]) -> Option<&'static str> {
    let contains = |needle: &str| {
        let needle = points(needle);
        name.windows(needle.len())
            .any(|window| window == needle.as_slice())
    };
    if contains(".ple.ple_embedding.") || contains(".ngram_embedding.") {
        return Some("ple");
    }
    // `\.engram\.embed\.(weight|scale)$` - `$` also matches before one trailing newline.
    let trimmed = name.strip_suffix(&[u32::from('\n')]).unwrap_or(name);
    for suffix in [".engram.embed.weight", ".engram.embed.scale"] {
        if name.ends_with(&points(suffix)) || trimmed.ends_with(&points(suffix)) {
            return Some("engram");
        }
    }
    None
}

/// `int(off[1]) - int(off[0])` for a header entry with a truthy `data_offsets` of length 2.
fn tensor_bytes(offsets: JsonField<'_>) -> Result<Option<BigInt>, PyException> {
    if json_length(offsets)? != 2 {
        return Ok(None);
    }
    let element = |index| match offsets {
        JsonField::Native(Value::Array(items)) => int_field(JsonField::Native(&items[index])),
        JsonField::Wire(PyValue::List(items)) => int_field(JsonField::Wire(&items[index])),
        JsonField::Native(Value::String(text)) => int_from_str(&lit(&text
            .chars()
            .nth(index)
            .expect("two characters")
            .to_string())),
        JsonField::Wire(PyValue::Str(text)) => {
            int_from_str(&PyStr::from_code_points(vec![text.code_points()[index]]))
        }
        _ => Err(PyException::new("KeyError", index.to_string())),
    };
    let end = element(1)?;
    let start = element(0)?;
    Ok(Some(end - start))
}

fn json_length(value: JsonField<'_>) -> Result<usize, PyException> {
    value.length().ok_or_else(|| {
        PyException::new(
            "TypeError",
            format!("object of type '{}' has no len()", value.type_name()),
        )
    })
}

fn dict_items<'a>(value: &'a PyValue, method: &str) -> Result<&'a PyDict, PyException> {
    match value {
        PyValue::Dict(map) => Ok(map),
        other => Err(PyException::new(
            "AttributeError",
            format!("'{}' object has no attribute '{method}'", other.type_name()),
        )),
    }
}

fn object_entries<'a>(
    value: JsonField<'a>,
    method: &str,
) -> Result<impl Iterator<Item = (PyStr, JsonField<'a>)>, PyException> {
    let (native, wire) = match value {
        JsonField::Native(Value::Object(fields)) => (Some(fields), None),
        JsonField::Wire(PyValue::Dict(fields)) => (None, Some(fields)),
        other => {
            return Err(PyException::new(
                "AttributeError",
                format!("'{}' object has no attribute '{method}'", other.type_name()),
            ))
        }
    };
    Ok(native
        .into_iter()
        .flatten()
        .map(|(key, value)| (lit(key), JsonField::Native(value)))
        .chain(wire.into_iter().flat_map(|fields| {
            fields
                .iter()
                .map(|(key, value)| (key.clone(), JsonField::Wire(value)))
        })))
}

/// `sorted(set(weight_map.values()))` as shard file names.
fn shard_names(weight_map: JsonField<'_>) -> Result<Vec<PyStr>, PyException> {
    let mut names: Vec<PyStr> = Vec::new();
    let mut others: Vec<&str> = Vec::new();
    for (_, value) in object_entries(weight_map, "values")? {
        match value.type_name() {
            "str" => {
                let name = value.display_text();
                if !names.contains(&name) {
                    names.push(name);
                }
            }
            "list" | "dict" => {
                return Err(PyException::new(
                    "TypeError",
                    format!("unhashable type: '{}'", value.type_name()),
                ))
            }
            other => others.push(other),
        }
    }
    if let Some(first) = others.first() {
        if !names.is_empty() || others.len() > 1 {
            let other_type = names.first().map_or_else(|| others[1], |_| "str");
            return Err(PyException::new(
                "TypeError",
                format!("'<' not supported between instances of '{other_type}' and '{first}'"),
            ));
        }
        return Err(PyException::new(
            "TypeError",
            format!("join() argument must be str, bytes, or os.PathLike object, not '{first}'"),
        ));
    }
    names.sort_by(|a, b| a.code_points().cmp(b.code_points()));
    Ok(names)
}

/// Active weight bytes per forward pass of a mixture-of-experts model, with the pieces that explain it.
pub struct MoeBytes {
    pub active: BigInt,
    pub dense: BigInt,
    pub routed: BigInt,
    pub experts_per_token: BigInt,
    pub experts: BigInt,
    pub lookup: BigInt,
    pub lookup_by_kind: Vec<(&'static str, BigInt)>,
}

fn add_kind(kinds: &mut Vec<(&'static str, BigInt)>, kind: &'static str, bytes: &BigInt) {
    match kinds.iter_mut().find(|(name, _)| *name == kind) {
        Some((_, total)) => *total += bytes,
        None => kinds.push((kind, bytes.clone())),
    }
}

/// `_active_bytes_moe`: categorise every tensor of the index (or single file) into per-token traffic.
pub fn active_bytes_moe(
    host_dir: &PyStr,
    num_experts: &PyValue,
    experts_per_token: &PyValue,
) -> Result<MoeBytes, Stop> {
    measure_moe_bytes(
        host_dir,
        JsonField::Wire(num_experts),
        JsonField::Wire(experts_per_token),
    )
}

pub(crate) fn measure_moe_bytes(
    host_dir: &PyStr,
    num_experts: JsonField<'_>,
    experts_per_token: JsonField<'_>,
) -> Result<MoeBytes, Stop> {
    let index_path = path_join(host_dir, &lit("model.safetensors.index.json"));
    let shards: Vec<PyStr> = if is_file(&index_path) {
        let blob = json_record(&index_path)?;
        // `.get("weight_map", {})`: only an absent key falls back to {}; an explicit null stays None.
        match object_field(blob.value(), "weight_map")? {
            Some(weight_map) => shard_names(weight_map)?,
            None => Vec::new(),
        }
    } else {
        let single = path_join(host_dir, &lit("model.safetensors"));
        if is_file(&single) {
            vec![lit("model.safetensors")]
        } else {
            return Err(die(cat(&[
                &lit("safetensors index/단일파일 없음: "),
                host_dir,
            ])));
        }
    };

    let (mut dense, mut routed, mut lookup) = (BigInt::zero(), BigInt::zero(), BigInt::zero());
    let mut kinds: Vec<(&'static str, BigInt)> = Vec::new();
    for shard in &shards {
        let header = safetensors_header(&path_join(host_dir, shard))?;
        for (name, meta) in object_entries(header.value(), "items")? {
            let name_points = name.code_points();
            if name.equals("__metadata__") {
                continue;
            }
            let Some(offsets) = meta.get("data_offsets").filter(|value| value.truthy()) else {
                continue;
            };
            let Some(bytes) = tensor_bytes(offsets)? else {
                continue;
            };
            if is_mtp(name_points) {
                continue;
            }
            if let Some(kind) = lookup_kind(name_points) {
                lookup += &bytes;
                add_kind(&mut kinds, kind, &bytes);
                continue;
            }
            let routed_name = name_points
                .windows(9)
                .any(|window| window == points(".experts.").as_slice())
                && !name_points
                    .windows(13)
                    .any(|window| window == points("shared_expert").as_slice());
            if routed_name {
                routed += &bytes;
            } else {
                dense += &bytes;
            }
        }
    }
    let nonpositive = |value| match value {
        JsonField::Wire(value) => compare(Compare::LessEqual, value, &PyValue::int(0)),
        JsonField::Native(_) | JsonField::Open(_) => match value.number() {
            Some(Num::Int(number)) => Ok(!number.is_positive()),
            Some(Num::Float(number)) => Ok(number <= 0.0),
            None => Err(PyException::new(
                "TypeError",
                format!(
                    "'<=' not supported between instances of '{}' and 'int'",
                    value.type_name()
                ),
            )),
        },
    };
    if !num_experts.truthy() || nonpositive(num_experts)? {
        return Err(die(lit("MoE 인데 num_experts 불명 — config 확인")));
    }
    let k = if experts_per_token.truthy() {
        int_field(experts_per_token)?
    } else {
        BigInt::zero()
    };
    let n = int_field(num_experts)?;
    if !k.is_positive() {
        return Err(die(lit("MoE 인데 top-k(num_experts_per_tok 류) 불명 — config 키를 확인하고 roofline.sh 의 pick 목록에 등재하라")));
    }
    let ratio = true_divide(&k, &n)?;
    let routed_float = float_from_int(&routed)?;
    let active_routed = crate::pynumber::int_from_float(routed_float * ratio)?;
    Ok(MoeBytes {
        active: &dense + &active_routed,
        dense,
        routed,
        experts_per_token: k,
        experts: n,
        lookup,
        lookup_by_kind: kinds,
    })
}

/// `_total_bytes_dense`: the sum of tensor bytes over the shards named by the index (the header offsets are the
/// authority; `metadata.total_size` is only cross-checked and a mismatch is announced on stderr).
pub fn total_bytes_dense(host_dir: &PyStr, stderr: &mut String) -> Result<BigInt, Stop> {
    let index_path = path_join(host_dir, &lit("model.safetensors.index.json"));
    let mut shard_list: Option<Vec<PyStr>> = None;
    let index = is_file(&index_path)
        .then(|| json_record(&index_path))
        .transpose()?;
    let mut total_size = NULL_FIELD;
    if let Some(index) = &index {
        let weight_map = json_field(index.value(), "weight_map")?;
        if weight_map.is_object() && weight_map.truthy() {
            let candidates = shard_names(weight_map)?;
            if candidates
                .iter()
                .all(|name| is_file(&path_join(host_dir, name)))
            {
                shard_list = Some(candidates);
            }
        }
        if let Some(metadata) = index.value().get("metadata") {
            total_size = json_field(metadata, "total_size")?;
        }
    }
    let names: Vec<PyStr> = match shard_list {
        Some(list) => list,
        None => {
            let mut listed: Vec<PyStr> = std::fs::read_dir(fs_path(host_dir)?)
                .map_err(|error| open_error(&error, host_dir))?
                .filter_map(Result::ok)
                .map(|entry| {
                    use std::os::unix::ffi::OsStrExt;
                    PyStr::from_surrogateescape(entry.file_name().as_bytes())
                })
                .collect();
            listed.sort_by(|a, b| a.code_points().cmp(b.code_points()));
            listed
        }
    };
    let mut total = BigInt::zero();
    for name in names {
        if !name.code_points().ends_with(&points(".safetensors")) {
            continue;
        }
        let header = safetensors_header(&path_join(host_dir, &name))?;
        for (key, meta) in object_entries(header.value(), "items")? {
            if key.equals("__metadata__") {
                continue;
            }
            let Some(offsets) = meta.get("data_offsets").filter(|value| value.truthy()) else {
                continue;
            };
            if let Some(bytes) = tensor_bytes(offsets)? {
                total += bytes;
            }
        }
    }
    if !total.is_positive() {
        return Err(die(cat(&[&lit("가중치 바이트 산출 실패: "), host_dir])));
    }
    if total_size.truthy() {
        let declared = float_field(total_size)?;
        let measured = float_from_int(&total)?;
        let ratio = declared / measured;
        if !(0.9..=1.1).contains(&ratio) {
            // The ratio coerces strings through float(), while the warning's division requires a number.
            let declared_gib = match total_size {
                JsonField::Wire(value) => crate::pyops::divide(value, &PyValue::int(GIB))?,
                JsonField::Native(_) if total_size.number().is_some() => declared / GIB as f64,
                _ => {
                    return Err(PyException::new(
                        "TypeError",
                        format!(
                            "unsupported operand type(s) for /: '{}' and 'int'",
                            total_size.type_name()
                        ),
                    )
                    .into())
                }
            };
            let measured_gib = true_divide(&total, &BigInt::from(GIB))?;
            stderr.push_str(&format!(
                "[roofline] ⚠ index metadata.total_size={} GiB 가 실제 텐서 합 {} GiB 의 {}배 — 발행자 오기재. 실측 헤더 합을 채택한다.\n",
                format_fixed_decimal(declared_gib, 2),
                format_fixed_decimal(measured_gib, 2),
                format_fixed_decimal(ratio, 2)
            ));
        }
    }
    Ok(total)
}

/// Python `int / int` (true division): correctly rounded, `ZeroDivisionError` on a zero divisor.
pub fn true_divide(numerator: &BigInt, denominator: &BigInt) -> Result<f64, PyException> {
    if denominator.is_zero() {
        return Err(PyException::new("ZeroDivisionError", "division by zero"));
    }
    let negative = (numerator.sign() == Sign::Minus) != (denominator.sign() == Sign::Minus);
    let (a, b) = (numerator.abs(), denominator.abs());
    if a.is_zero() {
        return Ok(if negative { -0.0 } else { 0.0 });
    }
    // Scale so the integer quotient has at least 66 significant bits, keep a sticky bit for the remainder.
    let shift = 66i64 - (a.bits() as i64 - b.bits() as i64);
    let (scaled_a, scaled_b) = if shift >= 0 {
        (a << shift as usize, b)
    } else {
        (a, b << (-shift) as usize)
    };
    let quotient = &scaled_a / &scaled_b;
    let sticky = !(&scaled_a % &scaled_b).is_zero();
    let mut integer = quotient;
    if sticky {
        integer = (integer << 1usize) | BigInt::from(1u8);
    } else {
        integer <<= 1usize;
    }
    let mantissa = integer.to_f64().expect("fits a double");
    let exponent = -(shift + 1);
    let value = scale_by_power_of_two(mantissa, exponent);
    if value.is_infinite() {
        return Err(PyException::new(
            "OverflowError",
            "integer division result too large for a float",
        ));
    }
    Ok(if negative { -value } else { value })
}

fn scale_by_power_of_two(mut value: f64, mut exponent: i64) -> f64 {
    while exponent > 1000 {
        value *= 2f64.powi(1000);
        exponent -= 1000;
    }
    while exponent < -1000 {
        value *= 2f64.powi(-1000);
        exponent += 1000;
    }
    value * 2f64.powi(exponent as i32)
}

// ── the run ─────────────────────────────────────────────────────────────────────

/// The command-line values of `roofline.py` after `argparse` conversion.
#[derive(Clone, Debug)]
pub struct RooflineOptions {
    pub model_path: PyStr,
    pub nas_root: PyStr,
    pub quant_root: Option<PyStr>,
    pub manifest: Option<PyStr>,
    pub tp: Option<BigInt>,
    pub accept_len: Option<f64>,
    pub accept_len_source: Option<String>,
    pub accept_len_evidence: Option<PyStr>,
    pub bandwidth_gbps: Option<f64>,
    pub interconnect_gbps: Option<f64>,
    pub act_dtype_bytes: BigInt,
    pub comm_latency_us_per_layer: f64,
    pub realistic_fraction: f64,
}

impl RooflineOptions {
    pub fn new(model_path: PyStr) -> Self {
        RooflineOptions {
            model_path,
            nas_root: lit("/mnt/models"),
            quant_root: None,
            manifest: None,
            tp: None,
            accept_len: None,
            accept_len_source: None,
            accept_len_evidence: None,
            bandwidth_gbps: None,
            interconnect_gbps: None,
            act_dtype_bytes: BigInt::from(2),
            comm_latency_us_per_layer: 0.0,
            realistic_fraction: 0.35,
        }
    }
}

/// What `roofline.py` produced before it finished or stopped: the stderr text written on the way and the result.
pub struct RooflineRun {
    pub stderr: String,
    pub result: Result<PyDict, Stop>,
}

/// Runs the whole computation (the original's `main` after argument parsing).
pub fn run(options: &RooflineOptions) -> RooflineRun {
    let (stderr, result) = run_record(options);
    let result = result.map(|record| record.into_wire_object().expect("roofline result object"));
    RooflineRun { stderr, result }
}

pub(crate) fn run_record(options: &RooflineOptions) -> (String, Result<JsonRecord, Stop>) {
    let mut stderr = String::new();
    let result = compute(options, &mut stderr);
    (stderr, result)
}

/// `yaml.safe_load(open(path, encoding="utf-8")) or {}`.
fn load_manifest(path: &PyStr) -> Result<Value, PyException> {
    let bytes = read_file(path)?;
    let document = agent_runtime_support::yaml::from_slice(&bytes)
        .map_err(|error| PyException::new("YAMLError", error.to_string()))?;
    Ok(if document.truthy() {
        document
    } else {
        Value::Object(Default::default())
    })
}

fn config_pick(tc: Option<&PyDict>, cfg: &PyDict, keys: &[&str]) -> JsonRecord {
    for key in keys {
        if let Some(value) = tc
            .and_then(|nested| nested.get(key))
            .into_iter()
            .chain(cfg.get(key))
            .find(|value| !matches!(value, PyValue::None))
        {
            return JsonRecord::from_wire(value.clone());
        }
    }
    JsonRecord::Native(Value::Null)
}

fn compute(options: &RooflineOptions, stderr: &mut String) -> Result<JsonRecord, Stop> {
    let (accept, accept_source) =
        resolve_accept_len(options.accept_len, options.accept_len_source.as_deref())?;

    let host_dir = resolve_host_path(
        &options.model_path,
        &options.nas_root,
        options.quant_root.as_ref(),
    )?;
    if !is_dir(&host_dir) {
        return Err(die(cat(&[
            &lit("모델 디렉토리 없음: "),
            &host_dir,
            &lit(" (다운로드 금지·중단)"),
        ])));
    }

    let config_path = path_join(&host_dir, &lit("config.json"));
    if !is_file(&config_path) {
        return Err(die(cat(&[
            &lit("config.json 없음: "),
            &config_path,
            &lit(" (모델 부재 — 다운로드 금지)"),
        ])));
    }
    let cfg_value = json_file(&config_path)?;
    let cfg = dict_items(&cfg_value, "get")?;
    // The nested language-model config through the config owner's one resolver (plan_26111708 B L9): `text_config` alone
    // missed an omni/VL config that nests it as `llm_config` (MoE undetected → full weights counted as active bytes). An
    // ambiguous config (two candidates) stops here instead of silently reading one.
    let tc = match recipe_runtime::model_config::text_config_of(cfg) {
        Ok(found) => found.nested,
        Err(failure) => {
            return Err(die(cat(&[
                &lit("config.json 텍스트 config 해소 불가: "),
                &failure.line(),
            ])))
        }
    };
    let hidden = config_pick(tc, cfg, &["hidden_size"]);
    let n_layers = config_pick(tc, cfg, &["num_hidden_layers"]);
    let num_experts = config_pick(
        tc,
        cfg,
        &["num_experts", "n_routed_experts", "num_local_experts"],
    );
    let experts_per_token = config_pick(
        tc,
        cfg,
        &[
            "num_experts_per_tok",
            "num_experts_per_token",
            "moe_topk",
            "top_k_experts",
            "experts_top_k",
        ],
    );
    let is_moe = num_experts.value().truthy();
    let mut notes = Vec::new();

    // --- hardware (manifest) ---
    let mut gpu_model = NULL_FIELD;
    let mut gpus_per_node = BigInt::from(1);
    let mut manifest_interconnect = NULL_FIELD;
    let mut manifest_topology = NULL_FIELD;
    let manifest_given = options.manifest.as_ref().filter(|path| !path.is_empty());
    let manifest_present = manifest_given.filter(|path| is_file(path));
    let manifest_data = manifest_present
        .map(|manifest| {
            load_manifest(manifest).map_err(|error| {
                die(cat(&[
                    &lit("manifest 파싱 실패("),
                    manifest,
                    &lit("): "),
                    &lit(error.class),
                    &lit(": "),
                    &lit(&error.message),
                    &lit(" — 기대치 산출의 HW 입력이 없다(fail-loud · audit_26090515 B4)"),
                ]))
            })
        })
        .transpose()?;
    if let (Some(manifest), Some(man)) = (manifest_present, &manifest_data) {
        let man = JsonField::Native(man);
        gpu_model = json_field(man, "gpu_model")?;
        let raw_gpus = json_field(man, "gpus_per_node")?;
        let parsed = match int_field(raw_gpus) {
            Ok(number) => Some(number),
            Err(error) if error.is_type_or_value_error() => None,
            Err(error) => return Err(error.into()),
        };
        match parsed {
            Some(number) if number >= BigInt::from(1) => gpus_per_node = number,
            _ => {
                return Err(die(cat(&[
                    &lit("manifest("),
                    manifest,
                    &lit(") 의 gpus_per_node 부재/비정수("),
                    &lit(&raw_gpus.repr()),
                    &lit(") — TP 는 HW 사실이지 기본값이 아니다. terraforming_node 스캔으로 채우세요(fail-loud · 침묵 폴백 ✗ · audit_26090515 B4)"),
                ])))
            }
        }
        manifest_topology = json_field(man, "topology")?;
        let interconnect = json_field(man, "interconnect")?;
        if interconnect.truthy() {
            manifest_interconnect = json_field(interconnect, "bandwidth_gbps")?;
        }
    }

    // --- tensor parallel size and where it came from ---
    let mut tp: Option<BigInt> = options.tp.clone();
    let mut tp_source: Option<String> = options.tp.as_ref().map(|_| "explicit(--tp)".to_string());
    if tp.is_none() {
        if let Some(manifest) = manifest_present {
            match derive_tp(manifest, manifest_topology, &gpus_per_node) {
                Ok((derived, source)) => {
                    tp = derived;
                    tp_source = source;
                }
                Err(error) => {
                    tp = None;
                    notes.push(format!(
                        "tp manifest 파싱 실패({}: {}) → tp 도출 불가",
                        error.class, error.message
                    ));
                    tp_source = Some("fallback(manifest 파싱 실패)".to_string());
                }
            }
        }
    }
    let tp = match tp {
        Some(tp) => tp,
        None => {
            let source = tp_source.clone().unwrap_or_else(|| {
                if manifest_given.is_none() {
                    "fallback(manifest 부재/미지정)".to_string()
                } else {
                    "fallback(manifest 에 tp 근거 없음)".to_string()
                }
            });
            tp_source = Some(source.clone());
            notes.push(format!(
                "tp 미지정 → 1 가정 [{source}] — TP 과소평가는 기대치를 낮춰 느린 서빙을 통과시킬 수 있다"
            ));
            BigInt::from(1)
        }
    };

    let (bandwidth_gbps, bandwidth_source) = bandwidth(gpu_model, options.bandwidth_gbps)?;
    let interconnect_gbps = match options.interconnect_gbps {
        Some(value) if value != 0.0 => JsonRecord::from_float(value),
        _ => manifest_interconnect.to_record(),
    };

    // --- active bytes per forward pass ---
    let (active_bytes, lookup_bytes, lookup_by_kind): (
        BigInt,
        BigInt,
        Vec<(&'static str, BigInt)>,
    );
    if is_moe {
        let moe = measure_moe_bytes(&host_dir, num_experts.value(), experts_per_token.value())?;
        notes.push(format!(
            "MoE active = dense {}GiB + ({}/{})×routed {}GiB",
            format_fixed_decimal(true_divide(&moe.dense, &BigInt::from(GIB))?, 2),
            moe.experts_per_token,
            moe.experts,
            format_fixed_decimal(true_divide(&moe.routed, &BigInt::from(GIB))?, 2)
        ));
        active_bytes = moe.active;
        lookup_bytes = moe.lookup;
        lookup_by_kind = moe.lookup_by_kind;
    } else {
        active_bytes = total_bytes_dense(&host_dir, stderr)?;
        notes.push("dense 모델 — active = 전 가중치".to_owned());
        lookup_bytes = BigInt::zero();
        lookup_by_kind = Vec::new();
    }
    if lookup_bytes.is_positive() {
        let mut kinds: Vec<&str> = lookup_by_kind.iter().map(|(kind, _)| *kind).collect();
        kinds.sort_unstable();
        notes.push(format!(
            "sparse lookup 테이블 {}GiB 는 active 제외(행 gather; 종류={}) — 전체 테이블을 합산하면 active 가 {}GiB 로 과대계산된다",
            format_fixed_decimal(true_divide(&lookup_bytes, &BigInt::from(GIB))?, 2),
            kinds.join(","),
            format_fixed_decimal(true_divide(&(&active_bytes + &lookup_bytes), &BigInt::from(GIB))?, 2)
        ));
    }
    let kind_bytes = |kind: &str| {
        lookup_by_kind
            .iter()
            .find(|(name, _)| *name == kind)
            .map_or_else(BigInt::zero, |(_, bytes)| bytes.clone())
    };
    let ple_bytes = kind_bytes("ple");
    let engram_bytes = kind_bytes("engram");

    let per_node_read = true_divide(&active_bytes, &tp)?;
    let bandwidth_bytes = bandwidth_gbps * 1e9;
    let t_weight = float_division(per_node_read, bandwidth_bytes)?;

    // --- communication (multi-node tensor parallelism) ---
    let (t_comm, _comm_bytes);
    if tp > BigInt::from(1)
        && hidden.value().truthy()
        && n_layers.value().truthy()
        && interconnect_gbps.value().truthy()
    {
        let tp_f = float_from_int(&tp)?;
        let tp_minus_one = float_from_int(&(&tp - 1))?;
        let mut comm = 2.0 * tp_minus_one;
        comm = float_division(comm, tp_f)?;
        comm *= float_field(hidden.value())?;
        comm *= float_from_int(&options.act_dtype_bytes)?;
        let layers = float_field(n_layers.value())?;
        comm *= layers;
        let ic_bytes = float_field(interconnect_gbps.value())? * 1e9 / 8.0;
        t_comm =
            float_division(comm, ic_bytes)? + options.comm_latency_us_per_layer * layers * 1e-6;
        _comm_bytes = comm;
    } else {
        _comm_bytes = 0.0;
        t_comm = 0.0;
        if tp > BigInt::from(1) && !interconnect_gbps.value().truthy() {
            notes.push("tp>1 인데 interconnect 대역폭 불명 → comm 무시(과소추정 주의)".to_owned());
        }
    }

    let denominator = t_weight + t_comm;
    if denominator <= 0.0 {
        return Err(die(lit("루프라인 분모 0 — 입력 확인")));
    }
    let r_fp = 1.0 / denominator;
    let r_token = accept * r_fp;
    let expected = options.realistic_fraction * r_token;
    let comm_bound = t_comm > t_weight;

    let float = JsonRecord::from_float;
    let integer = JsonRecord::from_integer;
    let rounded_gib = |bytes: &BigInt| -> Result<JsonRecord, PyException> {
        Ok(float(round_to_places(
            true_divide(bytes, &BigInt::from(GIB))?,
            3,
        )))
    };
    let mut out = JsonRecord::object();
    for (key, value) in [
        ("model_path", JsonRecord::from_text(options.model_path.clone())),
        ("is_moe", JsonRecord::Native(is_moe.into())),
        ("tp", integer(tp)),
        ("tp_source", JsonRecord::Native(tp_source.unwrap_or_default().into())),
        ("gpu_model", gpu_model.to_record()),
        ("bandwidth_gbps", float(bandwidth_gbps)),
        ("bandwidth_source", JsonRecord::Native(bandwidth_source.into())),
        ("interconnect_gbps", interconnect_gbps),
        ("active_bytes", integer(active_bytes.clone())),
        ("active_gib", rounded_gib(&active_bytes)?),
        ("ple_excluded_bytes", integer(ple_bytes.clone())),
        ("ple_excluded_gib", rounded_gib(&ple_bytes)?),
        ("engram_excluded_bytes", integer(engram_bytes.clone())),
        ("engram_excluded_gib", rounded_gib(&engram_bytes)?),
        ("sparse_lookup_excluded_bytes", integer(lookup_bytes)),
        ("sparse_lookup_excluded_source", JsonRecord::Native(Value::from(if is_moe {
            "measured:safetensors header data_offsets; row-lookup tensor name classification"
        } else {
            "not-applicable:dense total-weight accounting"
        }))),
        ("per_node_read_gib", float(round_to_places(per_node_read / GIB as f64, 3))),
        ("t_weight_ms", float(round_to_places(t_weight * 1e3, 4))),
        ("t_comm_ms", float(round_to_places(t_comm * 1e3, 4))),
        ("comm_bound", JsonRecord::Native(comm_bound.into())),
        ("accept_len", float(accept)),
        ("accept_len_source", JsonRecord::Native(accept_source.into())),
        ("accept_len_evidence", options.accept_len_evidence.clone()
            .map_or(JsonRecord::Native(Value::Null), JsonRecord::from_text)),
        ("R_fp", float(round_to_places(r_fp, 2))),
        ("R_token", float(round_to_places(r_token, 2))),
        ("realistic_fraction", float(options.realistic_fraction)),
        ("expected_achievable", float(round_to_places(expected, 2))),
        ("notes", JsonRecord::Native(Value::from(notes))),
        ("caveat", JsonRecord::Native(Value::from(
            "R 은 의심 임계(낙관적 천장). 측정 M·외부 레퍼런스 E 가 진실. spec on 이면 R_token 과, off 면 R_fp 와 비교.",
        ))),
    ] {
        out.set_record(key, value);
    }
    Ok(out)
}

/// `float / float` with Python's `ZeroDivisionError`.
fn float_division(numerator: f64, denominator: f64) -> Result<f64, PyException> {
    if denominator == 0.0 {
        Err(PyException::new(
            "ZeroDivisionError",
            "float division by zero",
        ))
    } else {
        Ok(numerator / denominator)
    }
}

/// The manifest-derived tensor-parallel size: single-topology manifests count only their own node.
fn derive_tp(
    manifest: &PyStr,
    topology: JsonField<'_>,
    gpus_per_node: &BigInt,
) -> Result<(Option<BigInt>, Option<String>), PyException> {
    let man = load_manifest(manifest)?;
    let single = match topology.text() {
        Some(text) => text.starts_with("single"),
        None if !topology.truthy() => false,
        None => {
            return Err(PyException::new(
                "AttributeError",
                format!(
                    "'{}' object has no attribute 'startswith'",
                    topology.type_name()
                ),
            ))
        }
    };
    let one = BigInt::from(1);
    let per_node = std::cmp::max(one.clone(), gpus_per_node.clone());
    if single {
        return Ok((
            Some(per_node),
            Some("manifest(single: gpus_per_node)".to_string()),
        ));
    }
    let nodes = json_field(JsonField::Native(&man), "nodes")?;
    if !nodes.truthy() {
        return Ok((None, None));
    }
    let count = json_length(nodes)?;
    let nodes = std::cmp::max(one, BigInt::from(count));
    Ok((
        Some(nodes * per_node),
        Some("manifest(nodes×gpus_per_node)".to_string()),
    ))
}

/// `_bandwidth_gbps(gpu_model, override)`.
fn bandwidth(gpu_model: JsonField<'_>, override_value: Option<f64>) -> Result<(f64, String), Stop> {
    if let Some(value) = override_value.filter(|value| *value != 0.0) {
        return Ok((value, "override".to_string()));
    }
    let model = if gpu_model.truthy() {
        match gpu_model.text() {
            Some(text) => text.to_lowercase(),
            None => {
                return Err(PyException::new(
                    "AttributeError",
                    format!(
                        "'{}' object has no attribute 'lower'",
                        gpu_model.type_name()
                    ),
                )
                .into())
            }
        }
    } else {
        String::new()
    };
    for (key, bandwidth) in GPU_PEAK_BW_GBPS {
        if model.contains(key) {
            return Ok((bandwidth, format!("lookup:{key}")));
        }
    }
    Err(die(lit(&format!(
        "gpu_model '{}' 대역폭 미상 — --bandwidth-gbps 로 명시(추측 금지)",
        gpu_model.display_text().to_utf8().unwrap_or_default()
    ))))
}

/// Whether `value` is a number that Python would accept where the original calls `float()` on a count
/// (used by the API layer's conversions).
pub fn is_real_number(value: &PyValue) -> bool {
    num_of(value).is_some()
}

#[cfg(test)]
mod request_tests {
    use super::*;

    #[test]
    fn read_request_models_ssize_t_and_allocation_failure() {
        assert!(read_request(0, |_| true).is_ok());
        assert!(
            read_request(1 << 62, |_| true).is_ok(),
            "an allocation the machine grants is not refused by a cap"
        );
        assert_eq!(
            read_request(1 << 62, |_| false).unwrap_err().class,
            "MemoryError"
        );
        assert_eq!(
            read_request(1 << 62, |_| false).unwrap_err().to_string(),
            "MemoryError"
        );
        assert_eq!(
            read_request(u64::MAX, |_| true).unwrap_err().class,
            "OverflowError"
        );
        assert_eq!(
            read_request(i64::MAX as u64 + 1, |_| true)
                .unwrap_err()
                .class,
            "OverflowError"
        );
        assert_eq!(
            read_request(i64::MAX as u64, |_| false).unwrap_err().class,
            "MemoryError"
        );
    }

    #[test]
    fn the_real_reservation_probe_refuses_an_absurd_request_without_touching_memory() {
        assert_eq!(
            read_request(1 << 62, |bytes| Vec::<u8>::new()
                .try_reserve_exact(bytes)
                .is_ok())
            .unwrap_err()
            .class,
            "MemoryError"
        );
    }
}
