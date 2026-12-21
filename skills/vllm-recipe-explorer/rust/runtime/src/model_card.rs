//! `crosscheck_model_card.py`: the cross-check of a model directory's bundled README (the HF model card), `config.json`,
//! `inference/requirements.txt` and the safetensors headers, plus the external parameter-total check against the public
//! Hugging Face API. Open report fields retain their original exact values and messages.
//! Card searches preserve code-point boundaries and existing model-label identity.

use crate::error::{Error, ErrorKind};
use crate::model_config::{
    count_mxfp4_at, fixed, indexed_shard_paths, is_expert_tensor, Mxfp4Count, INDEX_NAME,
};
use crate::model_dyn::{
    int_over_float, int_over_int, is_os_error, is_value_error, KeyMap, Message, ModelKey,
};
use crate::model_files::{
    entries_ending_with, exists, is_dir, is_file, join, model_json_from_utf8, model_path,
    read_model_json, read_text_replacing, read_unbounded_header, ModelJson, ModelObject,
    ModelString, ModelValue,
};
use crate::operation_record::{
    display, ensure_hashable, float_gt, get, int_of, integer, item, items, mapping, string,
    subtract, truthy, Members, ObjectFields,
};
use crate::pyexpr::Res;
use crate::quant_table;
use agent_runtime_support::decimal::round_to_places;
use agent_runtime_support::json::wire::Record;
use agent_runtime_support::serde_json::Value;
use num_bigint::BigInt;
use num_traits::Zero;
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

/// `HF_API_BASE`: the public Hugging Face model API.
pub const HF_API_BASE: &str = "https://huggingface.co/api/models";

/// `KNOWN_SPECIAL_DEPS`: kernels and libraries a novel architecture may need installed, with why that matters.
pub const KNOWN_SPECIAL_DEPS: [(&str, &str); 12] = [
    (
        "deepgemm",
        "FP8 블록 GEMM / DeepSeek 희소어텐션(DSA) 커널 — 미설치 시 SparseAttnIndexer RuntimeError",
    ),
    ("tilelang", "타일 기반 커널 DSL(DeepSeek inference 커널)"),
    (
        "fast_hadamard_transform",
        "Hadamard 변환 커널(양자화/rotation)",
    ),
    ("flash_attn", "FlashAttention 커널"),
    ("flashinfer", "FlashInfer 어텐션/MoE 커널"),
    ("sgl_kernel", "SGLang 커널"),
    ("sgl-kernel", "SGLang 커널"),
    ("causal_conv1d", "Mamba/SSM 커널"),
    ("mamba_ssm", "Mamba SSM 커널"),
    ("triton", "Triton JIT 커널"),
    ("xformers", "xFormers 어텐션"),
    ("apex", "NVIDIA Apex(fused 커널/norm)"),
];

/// Precision classes of safetensors dtypes (the original's `_FP8`, `_SCALE`, `_HIGH`, `_INTPACK`).
pub const FP8_DTYPES: [&str; 4] = ["F8_E4M3", "F8_E5M2", "FLOAT8_E4M3FN", "FLOAT8_E5M2"];
pub const SCALE_DTYPES: [&str; 3] = ["F8_E8M0", "F8_UE8M0", "UE8M0"];
pub const HIGH_DTYPES: [&str; 6] = ["BF16", "F16", "F32", "FLOAT16", "BFLOAT16", "FLOAT32"];
pub const INTPACK_DTYPES: [&str; 6] = ["I8", "U8", "UINT8", "INT8", "I4", "U4"];

fn in_set(value: &ModelKey, set: &[&str]) -> bool {
    value.text().is_some_and(|text| set.contains(&text))
}

// ── the original's regular expressions, as matchers ─────────────────────────────────────────────

fn code(c: char) -> u32 {
    u32::from(c)
}

/// `sre_lower_unicode`: the first character of the lower-case mapping (the simple mapping the `re` module compares with).
fn fold(point: u32) -> u32 {
    if point < 128 {
        return u32::from((point as u8).to_ascii_lowercase());
    }
    match char::from_u32(point) {
        Some(c) => c.to_lowercase().next().map_or(point, u32::from),
        None => point,
    }
}

/// A literal pattern character against an input character under `re.IGNORECASE`: equal after lower-casing, plus the
/// extra equivalences `re` adds for the letters `i` and `s` (dotless i, long s).
fn ci_eq(input: u32, literal: char) -> bool {
    let wanted = fold(code(literal));
    let got = fold(input);
    got == wanted || (wanted == code('i') && got == 0x131) || (wanted == code('s') && got == 0x17F)
}

/// Whether the literal text matches at `at` under `re.IGNORECASE` (returns the end).
fn ci_literal(points: &[u32], at: usize, literal: &str) -> Option<usize> {
    let mut index = at;
    for c in literal.chars() {
        if index >= points.len() || !ci_eq(points[index], c) {
            return None;
        }
        index += 1;
    }
    Some(index)
}

fn skip_space(points: &[u32], mut at: usize) -> usize {
    while at < points.len() && char::from_u32(points[at]).is_some_and(char::is_whitespace) {
        at += 1;
    }
    at
}

fn word_at(points: &[u32], index: usize) -> bool {
    index < points.len()
        && char::from_u32(points[index])
            .is_some_and(|character| character == '_' || character.is_alphanumeric())
}

/// `\b` at `index`.
fn boundary(points: &[u32], index: usize) -> bool {
    let before = index > 0
        && char::from_u32(points[index - 1])
            .is_some_and(|character| character == '_' || character.is_alphanumeric());
    before != word_at(points, index)
}

/// `_PREC_KEYWORDS` at `at`: the first alternative that matches, in the original's order. Returns the end of the match.
fn precision_keyword_at(points: &[u32], at: usize) -> Option<usize> {
    // FP4\s*\+\s*FP8
    if let Some(after) = ci_literal(points, at, "FP4") {
        let plus = skip_space(points, after);
        if plus < points.len() && points[plus] == code('+') {
            if let Some(end) = ci_literal(points, skip_space(points, plus + 1), "FP8") {
                return Some(end);
            }
        }
    }
    for literal in ["NVFP4", "MXFP4"] {
        if let Some(end) = ci_literal(points, at, literal) {
            return Some(end);
        }
    }
    // FP8\s*Mixed
    if let Some(after) = ci_literal(points, at, "FP8") {
        if let Some(end) = ci_literal(points, skip_space(points, after), "Mixed") {
            return Some(end);
        }
    }
    for literal in [
        "FP8", "FP4", "BF16", "INT4", "INT8", "AWQ", "GPTQ", "W4A16", "W8A8",
    ] {
        if let Some(end) = ci_literal(points, at, literal) {
            return Some(end);
        }
    }
    None
}

/// `_PREC_KEYWORDS.search(text)` as a yes/no.
fn has_precision_keyword(text: &str) -> bool {
    let points = text.chars().map(u32::from).collect::<Vec<_>>();
    (0..points.len()).any(|at| precision_keyword_at(&points, at).is_some())
}

/// The texts `_PREC_KEYWORDS.finditer(text)` finds (non-overlapping, left to right).
fn precision_keywords(text: &str) -> Vec<String> {
    let points = text.chars().map(u32::from).collect::<Vec<_>>();
    let mut found = Vec::new();
    let mut at = 0;
    while at < points.len() {
        match precision_keyword_at(&points, at) {
            Some(end) => {
                found.push(crate::pyexpr::points_to_text(points[at..end].to_vec()));
                at = if end > at { end } else { at + 1 };
            }
            None => at += 1,
        }
    }
    found
}

/// `re.sub(r"\W", "", text)`: only the word characters stay.
fn remove_non_word(text: &str) -> String {
    // Surrogates are never word characters.
    text.chars()
        .map(u32::from)
        .filter_map(char::from_u32)
        .filter(|&character| character == '_' || character.is_alphanumeric())
        .collect()
}

/// `re.search(r"FP4\s*\+\s*FP8[^\n]*?(expert[^\n]*?FP4[^\n]*)", card, re.I)`: `group(0)` of the leftmost match.
fn mixed_note_match(card: &str) -> Option<String> {
    let points = card.chars().map(u32::from).collect::<Vec<_>>();
    for start in 0..points.len() {
        let Some(after_fp4) = ci_literal(&points, start, "FP4") else {
            continue;
        };
        let plus = skip_space(&points, after_fp4);
        if plus >= points.len() || points[plus] != code('+') {
            continue;
        }
        let Some(after_fp8) = ci_literal(&points, skip_space(&points, plus + 1), "FP8") else {
            continue;
        };
        let line_end = points[after_fp8..]
            .iter()
            .position(|&c| c == 0x0A)
            .map_or(points.len(), |offset| after_fp8 + offset);
        // The lazy runs stay on the line: the first `expert` decides, a later `FP4` must follow it.
        let Some(expert) = (after_fp8..=line_end)
            .find(|&at| ci_literal(&points, at, "expert").is_some_and(|end| end <= line_end))
        else {
            continue;
        };
        let after_expert = expert + "expert".len();
        let has_fp4 = (after_expert..=line_end)
            .any(|at| ci_literal(&points, at, "FP4").is_some_and(|end| end <= line_end));
        if has_fp4 {
            return Some(crate::pyexpr::points_to_text(
                points[start..line_end].to_vec(),
            ));
        }
    }
    None
}

/// `re.search(r"\b1\s*M(illion)?\b|1,?048,?576|one million", text, re.I)` as a yes/no.
fn mentions_one_million(text: &str) -> bool {
    let points = text.chars().map(u32::from).collect::<Vec<_>>();
    (0..points.len()).any(|at| {
        // \b1\s*M(illion)?\b
        let first = boundary(&points, at) && points[at] == code('1') && {
            let m = skip_space(&points, at + 1);
            ci_literal(&points, m, "M").is_some_and(|after_m| {
                ci_literal(&points, after_m, "illion").is_some_and(|end| boundary(&points, end))
                    || boundary(&points, after_m)
            })
        };
        // 1,?048,?576
        let second = points[at] == code('1') && {
            let mut index = at + 1;
            if points.get(index) == Some(&code(',')) {
                index += 1;
            }
            let digits = |mut index: usize, text: &str| -> Option<usize> {
                for c in text.chars() {
                    if points.get(index) != Some(&code(c)) {
                        return None;
                    }
                    index += 1;
                }
                Some(index)
            };
            digits(index, "048").is_some_and(|after| {
                let mut index = after;
                if points.get(index) == Some(&code(',')) {
                    index += 1;
                }
                digits(index, "576").is_some()
            })
        };
        first || second || ci_literal(&points, at, "one million").is_some()
    })
}

/// `re.search(r"reasoning effort|thinking budget|<think>|reasoning mode", text, re.I)` as a yes/no.
fn mentions_reasoning(text: &str) -> bool {
    let points = text.chars().map(u32::from).collect::<Vec<_>>();
    (0..points.len()).any(|at| {
        [
            "reasoning effort",
            "thinking budget",
            "<think>",
            "reasoning mode",
        ]
        .iter()
        .any(|literal| ci_literal(&points, at, literal).is_some())
    })
}

/// `re.search(r"\b" + re.escape(keyword) + r"\b", text, re.I)` as a yes/no.
fn mentions_word(text: &str, keyword: &str) -> bool {
    let points = text.chars().map(u32::from).collect::<Vec<_>>();
    (0..points.len()).any(|at| {
        boundary(&points, at)
            && ci_literal(&points, at, keyword).is_some_and(|end| boundary(&points, end))
    })
}

fn attribute_error(value: &Record, name: &str) -> Error {
    Error::new(
        ErrorKind::Attribute,
        format!("'{}' object has no attribute '{name}'", value.type_name()),
    )
}

fn text_arg(value: &Record, method: &str) -> Res<String> {
    match value {
        Record::String(text) => Ok(((text).clone().into_owned()).to_string()),
        other => Err(attribute_error(other, method)),
    }
}

/// `os.path.isdir(x)` / `isfile(x)` of a value: a non-path is the `TypeError` of `os.stat`.
fn stat_path(value: &Record) -> Res<PathBuf> {
    crate::operation_record::os_operand(value)?
        .map(PathBuf::from)
        .ok_or_else(|| {
            Error::new(
                ErrorKind::Type,
                format!(
                    "stat: path should be string, bytes, os.PathLike or integer, not {}",
                    value.type_name()
                ),
            )
        })
}

fn item_of(dict: &Record, key: &str) -> Res<Record> {
    item(dict, key).cloned()
}

fn caught_in_reader(failure: &Error) -> bool {
    is_os_error(failure.kind()) || is_value_error(failure.kind())
}

/// `_read_st_header(path)`: the header JSON of a safetensors file, read without any bound or handler.
pub fn read_st_header(path: &Record) -> Res<Record> {
    read_unbounded_header(&model_path(ModelValue::Wire(path), false)?).map(ModelJson::into_record)
}

fn sorted_texts(mut items: Vec<String>) -> Vec<String> {
    items.sort();
    items
}

/// `_canonical_shards(model_dir)`: the shards the loader reads (the index's, when all exist), else every `*.safetensors`.
pub fn canonical_shards(model_dir: &Record) -> Res<Vec<PathBuf>> {
    canonical_shards_at(&model_path(ModelValue::Wire(model_dir), true)?)
}

fn canonical_shards_at(dir: &Path) -> Res<Vec<PathBuf>> {
    let index_path = join(dir, INDEX_NAME);
    if is_file(&index_path) {
        match indexed_shard_paths(dir, &index_path) {
            Ok(Some(reference)) if reference.iter().all(|path| is_file(path)) => {
                return Ok(reference)
            }
            Ok(_) => {}
            Err(failure) if caught_in_reader(&failure) => {}
            Err(failure) => return Err(failure),
        }
    }
    let mut paths = entries_ending_with(dir, ".safetensors");
    paths.sort_by(|a, b| a.as_os_str().cmp(b.as_os_str()));
    Ok(paths)
}

enum OffsetBytes {
    Integer(BigInt),
    Float(f64),
}

impl OffsetBytes {
    fn zero() -> Self {
        Self::Integer(BigInt::ZERO)
    }

    fn add(&mut self, other: &Self) -> Res<()> {
        if let (Self::Integer(left), Self::Integer(right)) = (&mut *self, other) {
            *left += right;
        } else {
            *self = Self::Float(self.as_float()? + other.as_float()?);
        }
        Ok(())
    }

    fn as_float(&self) -> Res<f64> {
        match self {
            Self::Integer(bytes) => agent_runtime_support::decimal::float_from_int(bytes)
                .map_err(crate::pyexpr::exception),
            Self::Float(bytes) => Ok(*bytes),
        }
    }

    fn in_gib(&self) -> Res<f64> {
        match self {
            Self::Integer(bytes) => int_over_int(bytes, &BigInt::from(1u64 << 30)),
            Self::Float(bytes) => Ok(bytes / f64::from(1u32 << 30)),
        }
    }

    fn is_zero(&self) -> bool {
        match self {
            Self::Integer(bytes) => bytes == &BigInt::ZERO,
            Self::Float(bytes) => *bytes == 0.0,
        }
    }

    fn between(stop: ModelValue<'_>, start: ModelValue<'_>) -> Res<Self> {
        // Both operands must be numeric before either integer is coerced to f64.
        match (Self::from_scalar(stop), Self::from_scalar(start)) {
            (Some(Self::Integer(stop)), Some(Self::Integer(start))) => {
                Ok(Self::Integer(stop - start))
            }
            (Some(stop), Some(start)) => Ok(Self::Float(stop.as_float()? - start.as_float()?)),
            _ => Err(Self::unsupported_subtraction(
                stop.type_name(),
                start.type_name(),
            )),
        }
    }

    fn from_scalar(value: ModelValue<'_>) -> Option<Self> {
        value
            .integer()
            .map(Self::Integer)
            .or_else(|| value.floating().map(Self::Float))
    }

    fn unsupported_subtraction(stop_type: &str, start_type: &str) -> Error {
        Error::new(
            ErrorKind::Type,
            format!("unsupported operand type(s) for -: '{stop_type}' and '{start_type}'"),
        )
    }
}

fn counter_dict(map: &KeyMap<usize, ModelKey>) -> Record {
    let mut dict = Members::new();
    for (key, count) in map.iter() {
        dict.push((key.json_key(), integer(*count)));
    }
    Record::Object(dict)
}

fn offset_bytes(offsets: Option<ModelValue<'_>>) -> Res<OffsetBytes> {
    let Some(offsets) = offsets else {
        return Ok(OffsetBytes::zero());
    };
    if let Some(mut pair) = offsets.array() {
        if pair.len() != 2 {
            return Ok(OffsetBytes::zero());
        }
        let start = pair.next().expect("first offset");
        let stop = pair.next().expect("second offset");
        return OffsetBytes::between(stop, start);
    }
    if let Some(fields) = offsets.object() {
        if fields.len() == 2 {
            // The stop lookup uses integer key 1. JSON object keys are strings.
            return Err(Error::new(ErrorKind::MissingKey, "1"));
        }
        return Ok(OffsetBytes::zero());
    }
    let length = match offsets.text() {
        Some(ModelString::Native(text)) => text.chars().count(),
        Some(ModelString::Wire(text)) => text.code_points().count(),
        None => {
            return Err(Error::new(
                ErrorKind::Type,
                format!("object of type '{}' has no len()", offsets.type_name()),
            ));
        }
    };
    if length == 2 {
        return Err(OffsetBytes::unsupported_subtraction("str", "str"));
    }
    Ok(OffsetBytes::zero())
}

struct DtypeScan {
    num_shards: usize,
    counts: Record,
    byte_gib: Members,
    total_gib: f64,
    expert_dtypes: Record,
    nonexpert_dtypes: Record,
    precision_classes: Vec<&'static str>,
    fourbit_experts: bool,
}

impl DtypeScan {
    fn is_mixed(&self) -> bool {
        self.precision_classes.len() >= 2
    }

    fn classes_value(&self) -> Record {
        Record::Array(
            self.precision_classes
                .iter()
                .map(|&class| string(class))
                .collect(),
        )
    }
}

fn dtype_scan_value(scan: Option<DtypeScan>, mxfp4: Option<Record>) -> Members {
    let mut out = Members::new();
    out.set("present", Record::Bool(scan.is_some()));
    if let Some(scan) = scan {
        let classes = scan.classes_value();
        let mixed = scan.is_mixed();
        out.set("num_shards", integer(BigInt::from(scan.num_shards)));
        out.set("tensor_counts", scan.counts);
        out.set("byte_gib", Record::Object(scan.byte_gib));
        out.set("total_gib", Record::Float(scan.total_gib));
        out.set("expert_dtypes", scan.expert_dtypes);
        out.set("nonexpert_dtypes", scan.nonexpert_dtypes);
        out.set("precision_classes", classes);
        out.set("is_mixed_precision", Record::Bool(mixed));
        out.set("fourbit_experts", Record::Bool(scan.fourbit_experts));
        if let Some(layout) = mxfp4 {
            out.set("mxfp4_layout", layout);
        }
    }
    out
}

enum LayoutEvidence<'a> {
    Verified(&'a Mxfp4Count),
    Caller(&'a Record),
}

impl LayoutEvidence<'_> {
    fn has_experts(&self) -> Res<bool> {
        match self {
            Self::Verified(layout) => Ok(layout.has_experts()),
            Self::Caller(layout) => Ok(truthy(&item_of(layout, "packed_expert_tensor_count")?)),
        }
    }
}

/// `scan_dtypes(model_dir, mxfp4=None)`: dtype statistics of the canonical shards' headers, the expert/non-expert split and
/// the precision signature.
pub fn scan_dtypes(model_dir: &Record, mxfp4: &Record) -> Res<Members> {
    let mxfp4 = (!matches!(mxfp4, Record::Null)).then_some(mxfp4);
    let scan = scan_dtypes_at(
        &model_path(ModelValue::Wire(model_dir), true)?,
        mxfp4.map(LayoutEvidence::Caller),
    )?;
    Ok(dtype_scan_value(scan, mxfp4.cloned()))
}

fn scan_dtypes_at(dir: &Path, mxfp4: Option<LayoutEvidence<'_>>) -> Res<Option<DtypeScan>> {
    let shards = canonical_shards_at(dir)?;
    if shards.is_empty() {
        return Ok(None);
    }
    let mut counts = KeyMap::new();
    let mut nbytes = KeyMap::new();
    let mut expert_dt = KeyMap::new();
    let mut other_dt = KeyMap::new();
    for shard in &shards {
        let header = match read_unbounded_header(shard) {
            Ok(header) => header,
            // An unreadable shard contributes no evidence. Errors after
            // header decoding are significant to the caller.
            Err(_) => continue,
        };
        for (key, meta) in header.value().mapping("items")?.iter() {
            let Some(meta) = meta.object() else {
                continue;
            };
            if key.as_str().eq(&Some("__metadata__")) {
                continue;
            }
            let dtype = meta.get("dtype").unwrap_or(ModelValue::NULL);
            let bytes = offset_bytes(meta.get("data_offsets"))?;
            let dtype = ModelKey::from_open_json(dtype)?;
            *counts.entry_model(&dtype, || 0) += 1;
            nbytes.entry_model(&dtype, OffsetBytes::zero).add(&bytes)?;
            let is_expert = is_expert_tensor(key);
            let target = if is_expert {
                &mut expert_dt
            } else {
                &mut other_dt
            };
            *target.entry_model(&dtype, || 0) += 1;
        }
    }
    let mut sum = OffsetBytes::zero();
    for (_, bytes) in nbytes.iter() {
        sum.add(bytes)?;
    }
    if sum.is_zero() {
        sum = OffsetBytes::Integer(BigInt::from(1));
    }
    let has_intpack = counts
        .iter()
        .any(|(dtype, _)| in_set(dtype, &INTPACK_DTYPES));
    let has_scale = counts.iter().any(|(dtype, _)| in_set(dtype, &SCALE_DTYPES));
    let has_fp8 = counts.iter().any(|(dtype, _)| in_set(dtype, &FP8_DTYPES));
    let has_high = counts.iter().any(|(dtype, _)| in_set(dtype, &HIGH_DTYPES));
    let fourbit = (has_intpack && has_scale) || mxfp4.is_some();
    let mut precision_classes = Vec::new();
    if fourbit {
        precision_classes.push("4bit(MXFP4-pack: int8+microscale)");
    }
    if has_fp8 {
        precision_classes.push("fp8");
    }
    if has_high {
        precision_classes.push("bf16/fp16");
    }
    let counts = counter_dict(&counts);
    let mut byte_gib = Members::new();
    for (key, bytes) in nbytes.iter() {
        byte_gib.push((
            key.json_key(),
            Record::Float(round_to_places(bytes.in_gib()?, 2)),
        ));
    }
    let total_gib = round_to_places(sum.in_gib()?, 2);
    let expert_dtypes = counter_dict(&expert_dt);
    let nonexpert_dtypes = counter_dict(&other_dt);
    let fourbit_experts = match mxfp4 {
        Some(layout) => layout.has_experts()?,
        None => {
            fourbit
                && expert_dt
                    .iter()
                    .any(|(dtype, _)| in_set(dtype, &INTPACK_DTYPES))
        }
    };
    Ok(Some(DtypeScan {
        num_shards: shards.len(),
        counts,
        byte_gib,
        total_gib,
        expert_dtypes,
        nonexpert_dtypes,
        precision_classes,
        fourbit_experts,
    }))
}

/// `config_precision(cfg)`: the config's declared precision as text.
pub fn config_precision(cfg: &Record) -> Res<String> {
    declared_precision(ModelValue::Wire(cfg))
}

/// The config's declared precision for a native JSON configuration.
pub fn config_precision_value(cfg: &Value) -> Res<String> {
    declared_precision(ModelValue::Native(cfg))
}

fn declared_precision(cfg: ModelValue<'_>) -> Res<String> {
    let map = cfg.mapping("get")?;
    let quant = map.get("quantization_config").and_then(ModelValue::object);
    config_precision_of(map, quant)
}

fn config_precision_of(map: ModelObject<'_>, quant: Option<ModelObject<'_>>) -> Res<String> {
    let display = |value: ModelValue<'_>| {
        value
            .text()
            .map_or_else(|| value.display_text(), String::from)
    };
    let Some(quant) = quant else {
        return Ok(map
            .get("torch_dtype")
            .map_or_else(|| "?".to_owned(), display));
    };
    let pick = |key| quant.get(key).filter(|value| value.is_truthy());
    let mut text = pick("quant_method")
        .or_else(|| pick("quant_algo"))
        .map_or_else(|| "?".to_owned(), display);
    if let Some(format) = pick("fmt").or_else(|| pick("weight_dtype")) {
        let Some(suffix) = format.text() else {
            return Err(Error::new(
                ErrorKind::Type,
                format!(
                    "can only concatenate str (not \"{}\") to str",
                    format.type_name()
                ),
            ));
        };
        text.push('/');
        text.push_str(&String::from(suffix));
    }
    Ok(text)
}

/// `card_precision(card, model_name)`: the precision cell of the model's table row (an exact name cell wins) and the
/// precision keywords of the card, with the FP4+FP8 definition sentence when there is one.
pub fn card_precision(card: &Record, model_name: &Record) -> Res<Members> {
    let name = text_arg(model_name, "split")?;
    let card = text_arg(card, "splitlines")?;
    let evidence = card_precision_of(&card, &name);
    let mut out = Members::new();
    out.set("table_row", optional_text(evidence.table_row));
    out.set("keywords", text_list(evidence.keywords));
    if let Some(note) = evidence.mixed_note {
        out.set("mixed_note", point_text(note));
    }
    Ok(out)
}

#[derive(Default)]
struct CardPrecision {
    table_row: Option<String>,
    keywords: Vec<String>,
    mixed_note: Option<String>,
}

/// Whether the card supplies a precision table cell or a mixed precision definition.
pub fn card_has_precision_evidence(card: &str, model_name: &str) -> bool {
    let precision = card_precision_of(&String::from(card), &String::from(model_name));
    precision.table_row.is_some_and(|row| !row.is_empty())
        || precision.mixed_note.is_some_and(|note| !note.is_empty())
}

fn card_precision_of(card: &str, name: &str) -> CardPrecision {
    let base = name.rsplit('/').next().unwrap_or(name);
    let nbase = remove_non_word(base).to_lowercase();
    let base_lower = base.to_lowercase();
    let mut candidates: Vec<(u8, String)> = Vec::new();
    for line in crate::model_files::splitlines(card) {
        if !line.contains('|') || !line.to_lowercase().contains(&base_lower) {
            continue;
        }
        let cells: Vec<&str> = line
            .trim()
            .trim_matches('|')
            .split('|')
            .map(str::trim)
            .collect();
        let Some(first) = cells.iter().find(|cell| has_precision_keyword(cell)) else {
            continue;
        };
        let exact = cells
            .iter()
            .any(|cell| remove_non_word(cell).to_lowercase() == nbase);
        candidates.push((if exact { 0 } else { 1 }, (*first).to_owned()));
    }
    let table_row = candidates
        .into_iter()
        .min_by_key(|(rank, _)| *rank)
        .map(|(_, row)| row);
    let mut keywords: Vec<String> = Vec::new();
    for keyword in precision_keywords(card) {
        if !keywords.contains(&keyword) {
            keywords.push(keyword);
        }
    }
    let mixed_note = mixed_note_match(card).map(|note| {
        let points: Vec<u32> = note.chars().map(u32::from).take(200).collect();
        crate::pyexpr::points_to_text(points)
    });
    CardPrecision {
        table_row,
        keywords: sorted_texts(keywords),
        mixed_note,
    }
}

/// `read_inference_deps(model_dir)`: the non-comment lines of `inference/requirements.txt` and `requirements.txt` with the
/// package name each one starts with.
const INFERENCE_REQUIREMENTS: &str = "inference/requirements.txt";

struct InferenceDependency {
    source: &'static str,
    spec: String,
    package: String,
}

pub fn read_inference_deps(model_dir: &Record) -> Res<Vec<Record>> {
    let dependencies = read_inference_deps_at(&model_path(ModelValue::Wire(model_dir), true)?)?;
    Ok(dependencies
        .into_iter()
        .map(|dep| {
            check(vec![
                ("src", string(dep.source)),
                ("spec", string(&dep.spec)),
                ("pkg", string(&dep.package)),
            ])
        })
        .collect())
}

fn read_inference_deps_at(dir: &Path) -> Res<Vec<InferenceDependency>> {
    let mut deps = Vec::new();
    for source in [INFERENCE_REQUIREMENTS, "requirements.txt"] {
        let path = join(dir, source);
        if !is_file(&path) {
            continue;
        }
        let text = read_text_replacing(&path)?;
        for line in text.split('\n') {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let package = line
                .split(['<', '>', '=', '!', '~', '[', ' '])
                .next()
                .unwrap_or_default();
            deps.push(InferenceDependency {
                source,
                spec: line.to_owned(),
                package: package.to_lowercase(),
            });
        }
    }
    Ok(deps)
}

/// What the fetch of the external parameter total needs from the network layer, so that one call can be pointed at one base
/// without any global setting.
pub struct Origin<'a> {
    pub api_base: &'a str,
}

/// `fetch_hf_safetensors_total(repo_id, timeout=8.0)`: asks the HF API for the parameter total of a repository (no model
/// is downloaded). `{"ok": True, "total": int, "parameters": {...}}`, or `{"ok": False, "reason": ...}` when the lookup
/// fails (never a made-up value).
pub fn fetch_hf_safetensors_total(
    repo_id: &Record,
    timeout: &Record,
    origin: &Origin<'_>,
) -> Res<Record> {
    if !truthy(repo_id) {
        return Ok(HfLookup::Unavailable("repo_id 미지정".to_owned()).wire());
    }
    fetch_hf_total(&display(repo_id), timeout, origin).map(HfLookup::wire)
}

pub(crate) enum HfLookup {
    Unavailable(String),
    Total {
        total: BigInt,
        parameters: Option<ModelJson>,
    },
}

impl HfLookup {
    pub(crate) fn wire(self) -> Record {
        match self {
            Self::Unavailable(reason) => {
                check([("ok", Record::Bool(false)), ("reason", point_text(reason))])
            }
            Self::Total { total, parameters } => check([
                ("ok", Record::Bool(true)),
                ("total", integer(total)),
                (
                    "parameters",
                    parameters
                        .map_or_else(|| Record::Object(Members::new()), ModelJson::into_record),
                ),
            ]),
        }
    }
}

pub(crate) fn fetch_hf_total(
    repo_id: &str,
    timeout: &Record,
    origin: &Origin<'_>,
) -> Res<HfLookup> {
    let mut url = origin.api_base.to_string();
    url.push('/');
    url.push_str(repo_id);
    let body = match crate::hf_http::get_json_bytes(&url, timeout) {
        Ok(body) => body,
        Err(crate::hf_http::HttpFailure::Raised(failure)) => return Err(failure),
        Err(crate::hf_http::HttpFailure::Value(message)) => {
            let mut reason = "응답 파싱 실패: ".to_owned();
            reason.push_str(&message.to_string());
            return Ok(HfLookup::Unavailable(reason));
        }
        Err(crate::hf_http::HttpFailure::Status(code)) => {
            return Ok(HfLookup::Unavailable(format!("HTTP {code}({})", url)));
        }
        Err(crate::hf_http::HttpFailure::Network(message)) => {
            let mut reason = "네트워크 오류: ".to_owned();
            reason.push_str(&message.to_string());
            reason.push('(');
            reason.push_str(&url);
            reason.push(')');
            return Ok(HfLookup::Unavailable(reason));
        }
    };
    hf_lookup_from_bytes(&body)
}

pub(crate) fn hf_lookup_from_bytes(body: &[u8]) -> Res<HfLookup> {
    let parsed = model_json_from_utf8(body);
    let data = match parsed {
        Ok(data) => data,
        Err(failure) if is_value_error(failure.kind()) => {
            let mut reason = "응답 파싱 실패: ".to_owned();
            reason.push_str(&failure.message());
            return Ok(HfLookup::Unavailable(reason));
        }
        Err(failure) => return Err(failure),
    };
    let st = data.value().get("safetensors")?.object();
    let Some(total) = st.and_then(|st| st.get("total")) else {
        return Ok(HfLookup::Unavailable(
            ("응답에 safetensors.total 필드 없음(비공개/게이트/구형 포맷 가능)").to_owned(),
        ));
    };
    let total = total.int()?;
    let parameters = data
        .into_field("safetensors")
        .and_then(|st| st.into_field("parameters"))
        .filter(|value| value.value().is_truthy());
    Ok(HfLookup::Total { total, parameters })
}

/// `f"{value:,}"` for a number.
pub fn with_commas(value: &Record) -> Res<String> {
    let group = |digits: &str| -> String {
        let (sign, digits) = match digits.strip_prefix('-') {
            Some(rest) => ("-", rest),
            None => ("", digits),
        };
        let mut out = String::new();
        for (index, c) in digits.chars().enumerate() {
            if index > 0 && (digits.len() - index) % 3 == 0 {
                out.push(',');
            }
            out.push(c);
        }
        format!("{sign}{out}")
    };
    Ok(match value {
        Record::Integer(digits) => group(digits).to_string(),
        Record::Bool(flag) => (if *flag { "1" } else { "0" }).to_owned(),
        Record::Float(number) => {
            let text = Record::Float(*number).repr();
            if text.contains('e') || text.contains("inf") || text.contains("nan") {
                text.to_string()
            } else {
                let (integer, fraction) = text.split_once('.').unwrap_or((text.as_str(), ""));
                format!("{}.{fraction}", group(integer))
            }
        }
        other => {
            return Err(Error::new(
                ErrorKind::Value,
                format!(
                    "Cannot specify ',' with '{}'.",
                    if matches!(other, Record::String(_)) {
                        "s"
                    } else {
                        "?"
                    }
                ),
            ))
        }
    })
}

/// The type of the fetch of the external total (the real HTTP lookup or a stand-in a self-test installs).
pub type Fetch<'a> = &'a dyn Fn(&Record) -> Res<Record>;

fn dict_get_value(dict: &Record, key: &str) -> Res<Record> {
    get(dict, key).cloned()
}

fn over_gib(value: &Record) -> Res<f64> {
    match value {
        Record::Float(number) => Ok(number / f64::from(1u32 << 30)),
        other => int_over_int(&int_of(other)?, &BigInt::from(1u64 << 30)),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Verdict {
    Info,
    Ok,
    Warn,
    Mismatch,
    Unavailable,
}

impl Verdict {
    pub(crate) fn text(self) -> &'static str {
        match self {
            Self::Info => "INFO",
            Self::Ok => "OK",
            Self::Warn => "WARN",
            Self::Mismatch => "MISMATCH",
            Self::Unavailable => "UNAVAILABLE",
        }
    }

    fn wire(self) -> Record {
        string(self.text())
    }

    fn mark(self) -> &'static str {
        match self {
            Self::Ok => "✅",
            Self::Mismatch => "🔴",
            Self::Warn => "⚠\u{fe0f}",
            Self::Info | Self::Unavailable => "·",
        }
    }
}

pub(crate) enum ExternalReport {
    Unavailable {
        reason: Record,
        local: Record,
    },
    Ephemeral {
        total: Record,
        estimated_bytes: Record,
        estimated_gib: Option<f64>,
    },
    Managed {
        verdict: Verdict,
        local: Record,
        total: Record,
        relative_diff: f64,
        note: String,
    },
}

impl ExternalReport {
    pub(crate) fn verdict(&self) -> Verdict {
        match self {
            Self::Unavailable { .. } => Verdict::Unavailable,
            Self::Ephemeral { .. } => Verdict::Ok,
            Self::Managed { verdict, .. } => *verdict,
        }
    }

    pub(crate) fn wire(&self, repo: Record) -> Members {
        use Record::{Float, Null as None};
        match self {
            Self::Unavailable { reason, local } => ordered_dict([
                ("verdict", self.verdict().wire()),
                ("reason", reason.clone()),
                ("repo_id", repo),
                ("local_num_params", local.clone()),
                ("external_total", None),
            ]),
            Self::Ephemeral {
                total,
                estimated_bytes,
                estimated_gib,
            } => ordered_dict([
                ("verdict", self.verdict().wire()),
                ("mode", string("ephemeral-estimate")),
                ("repo_id", repo),
                ("external_total", total.clone()),
                ("external_native_weight_bytes_est", estimated_bytes.clone()),
                (
                    "external_native_weight_gib_est",
                    estimated_gib.map_or(None, Float),
                ),
            ]),
            Self::Managed {
                verdict,
                local,
                total,
                relative_diff,
                note,
            } => ordered_dict([
                ("verdict", verdict.wire()),
                ("mode", string("managed-doublecheck")),
                ("repo_id", repo),
                ("local_num_params", local.clone()),
                ("external_total", total.clone()),
                ("relative_diff", Float(*relative_diff)),
                ("note", point_text(note.clone())),
            ]),
        }
    }
}

fn managed_report(
    local: Record,
    total: Record,
    relative_diff: f64,
    mismatch: bool,
) -> Res<ExternalReport> {
    let note = Message::new()
        .lit("로컬 실측(")
        .text(&with_commas(&local)?)
        .lit(") vs 외부(")
        .text(&with_commas(&total)?)
        .lit(") 오차 ")
        .text(&fixed(relative_diff * 100.0, 1))
        .lit("% ")
        .lit(if mismatch {
            "허용범위 초과 — 로컬 파일 재확인 필요"
        } else {
            "(허용범위 내)"
        })
        .done();
    Ok(ExternalReport::Managed {
        verdict: if mismatch {
            Verdict::Mismatch
        } else {
            Verdict::Ok
        },
        local,
        total,
        relative_diff: round_to_places(relative_diff, 4),
        note,
    })
}

pub(crate) fn compare_hf_total(lookup: HfLookup, local: Option<&BigInt>) -> Res<ExternalReport> {
    let (total, parameters) = match lookup {
        HfLookup::Total { total, parameters } => (total, parameters),
        HfLookup::Unavailable(reason) => {
            return Ok(ExternalReport::Unavailable {
                reason: point_text(reason),
                local: local.map_or(Record::Null, |count| integer(count.clone())),
            });
        }
    };
    if let Some(local) = local {
        let rel = if total.is_zero() {
            1.0
        } else {
            int_over_int(&num_traits::Signed::abs(&(local - &total)), &total)?
        };
        return managed_report(integer(local.clone()), integer(total), rel, rel > 0.05);
    }

    let estimated_bytes = if let Some(parameters) = parameters {
        let mut sum = 0.0;
        for (dtype, count) in parameters.value().mapping("items")?.iter() {
            let (bpw, _) = quant_table::dtype_bpw_field(crate::model_files::ModelValue::Wire(
                &string(&dtype.to_string()),
            ))?;
            sum += crate::pyexpr::float_of_int(&count.int()?)? * bpw;
        }
        Some(sum)
    } else {
        None
    };
    Ok(ExternalReport::Ephemeral {
        total: integer(total),
        estimated_bytes: estimated_bytes.map_or(Record::Null, Record::Float),
        estimated_gib: estimated_bytes
            .filter(|bytes| *bytes != 0.0)
            .map(|bytes| round_to_places(bytes / f64::from(1u32 << 30), 2)),
    })
}

/// `crosscheck_external_vram(local_num_params, local_native_weight_bytes, repo_id, tolerance=0.05)`: the local parameter
/// count against the external total; beyond `tolerance` it is a MISMATCH, an unreachable lookup is UNAVAILABLE.
pub fn crosscheck_external_vram(
    local_num_params: &Record,
    repo_id: &Record,
    tolerance: &Record,
    fetch: Fetch<'_>,
) -> Res<Members> {
    Ok(external_report(local_num_params, repo_id, tolerance, fetch)?.wire(repo_id.clone()))
}

pub(crate) fn external_report(
    local_num_params: &Record,
    repo_id: &Record,
    tolerance: &Record,
    fetch: Fetch<'_>,
) -> Res<ExternalReport> {
    if !truthy(repo_id) {
        return Ok(ExternalReport::Unavailable {
            reason: string("repo_id 미지정"),
            local: local_num_params.clone(),
        });
    }
    let ext = fetch(repo_id)?;
    if !truthy(&dict_get_value(&ext, "ok")?) {
        return Ok(ExternalReport::Unavailable {
            reason: dict_get_value(&ext, "reason")?,
            local: local_num_params.clone(),
        });
    }
    let ext_total_value = item_of(&ext, "total")?;
    if matches!(local_num_params, Record::Null) {
        let mut est_bytes = Record::Null;
        let parameters = dict_get_value(&ext, "parameters")?;
        if truthy(&parameters) {
            let mut sum = 0.0;
            let Record::Object(parameters) = parameters else {
                return Err(attribute_error(&parameters, "items"));
            };
            for (dtype, count) in parameters.iter() {
                let (bpw, _) = quant_table::dtype_bpw_parts(
                    &agent_runtime_support::json::wire::Record::String(dtype.clone()),
                )?;
                sum += crate::pyexpr::float_of_int(&int_of(count)?)? * bpw;
            }
            est_bytes = Record::Float(sum);
        }
        let estimated_gib = truthy(&est_bytes)
            .then(|| over_gib(&est_bytes))
            .transpose()?;
        return Ok(ExternalReport::Ephemeral {
            total: ext_total_value,
            estimated_bytes: est_bytes,
            estimated_gib: estimated_gib.map(|gib| round_to_places(gib, 2)),
        });
    }
    let difference = subtract(local_num_params, &ext_total_value)?;
    let diff = match &difference {
        Record::Integer(digits) => integer(digits.trim_start_matches('-')),
        Record::Float(number) => Record::Float(number.abs()),
        other => other.clone(),
    };
    let rel = if truthy(&ext_total_value) {
        match &diff {
            Record::Float(number) => {
                let total = int_of(&ext_total_value)?;
                int_over_float(&total, 1.0).map(|total| number / total)?
            }
            other => int_over_int(&int_of(other)?, &int_of(&ext_total_value)?)?,
        }
    } else {
        1.0
    };
    let mismatch = float_gt(rel, tolerance)?;
    managed_report(local_num_params.clone(), ext_total_value, rel, mismatch)
}

fn ordered_dict(entries: impl IntoIterator<Item = (&'static str, Record)>) -> Members {
    let mut out = Members::new();
    for (key, value) in entries {
        out.set(key, value);
    }
    out
}

fn check(entries: impl IntoIterator<Item = (&'static str, Record)>) -> Record {
    Record::Object(ordered_dict(entries))
}

fn point_text(value: String) -> Record {
    crate::operation_record::string(&value)
}

fn text_list(items: Vec<String>) -> Record {
    Record::Array(items.into_iter().map(point_text).collect())
}

fn optional_text(text: Option<String>) -> Record {
    text.map_or(Record::Null, point_text)
}

/// The managed report from the public model-card API.
pub fn crosscheck(
    model_dir: &Record,
    hf_repo_id: &Record,
    local_num_params: &Record,
    local_parse_error: &Record,
    fetch: Fetch<'_>,
) -> Res<Members> {
    let report = crosscheck_at(&stat_path(model_dir)?, || {
        if !truthy(hf_repo_id) {
            Ok(ExternalCheck::Skipped)
        } else if !matches!(local_parse_error, Record::Null) {
            Ok(ExternalCheck::LocalParseFailed {
                repo: hf_repo_id.clone(),
                note: local_parse_error.clone(),
            })
        } else {
            Ok(ExternalCheck::Compared {
                repo: hf_repo_id.clone(),
                report: external_report(local_num_params, hf_repo_id, &Record::Float(0.05), fetch)?,
            })
        }
    })?;
    Ok(report.wire(model_dir.clone()))
}

const EXTERNAL_SKIPPED: &str = "hf_repo_id 미지정 — 외부 이중검증 스킵";

pub(crate) enum ExternalCheck {
    Skipped,
    LocalParseFailed {
        repo: Record,
        note: Record,
    },
    Compared {
        repo: Record,
        report: ExternalReport,
    },
}

impl ExternalCheck {
    fn verdict(&self) -> Verdict {
        match self {
            Self::Skipped => Verdict::Info,
            Self::LocalParseFailed { .. } => Verdict::Mismatch,
            Self::Compared { report, .. } => report.verdict(),
        }
    }

    fn recommendation(&self) -> Option<String> {
        match self {
            Self::LocalParseFailed { .. } => Some(
                ("로컬 파라미터 관측 실패를 먼저 해소한다(외부 사전추정으로 대체하지 않음).")
                    .to_owned(),
            ),
            Self::Compared {
                report: ExternalReport::Unavailable { reason, .. },
                ..
            } if matches!(reason, Record::String(text) if text.as_str() == Some("local_parse_failed")) => {
                Some(
                    ("로컬 파라미터 관측 실패를 먼저 해소한다(외부 사전추정으로 대체하지 않음).")
                        .to_owned(),
                )
            }
            Self::Compared {
                report:
                    ExternalReport::Managed {
                        verdict: Verdict::Mismatch,
                        note,
                        ..
                    },
                ..
            } => Some(
                Message::new()
                    .lit("외부(HF API) 파라미터 총계와 로컬 실측 불일치(")
                    .text(note)
                    .lit(") — 로컬 safetensors 파일이 손상/변형됐을 가능성. 재검증 필요.")
                    .done(),
            ),
            _ => None,
        }
    }

    fn wire(&self) -> Record {
        let fields = match self {
            Self::Skipped => ordered_dict([
                ("verdict", Verdict::Info.wire()),
                ("reason", string(EXTERNAL_SKIPPED)),
            ]),
            Self::LocalParseFailed { repo, note } => ordered_dict([
                ("verdict", Verdict::Mismatch.wire()),
                ("mode", string("managed-doublecheck")),
                ("repo_id", repo.clone()),
                ("local_num_params", Record::Null),
                ("external_total", Record::Null),
                ("reason", string("local_parse_failed")),
                ("note", note.clone()),
            ]),
            Self::Compared { repo, report } => report.wire(repo.clone()),
        };
        let mut entry = ordered_dict([("name", string("external_vram"))]);
        for (key, value) in fields.iter() {
            entry.push((key.clone(), value.clone()));
        }
        Record::Object(entry)
    }
}

struct PrecisionCheck {
    config: String,
    card: CardPrecision,
    verdict: Verdict,
    note: String,
}

impl PrecisionCheck {
    fn card_value(&self) -> Record {
        match &self.card.table_row {
            Some(row) => point_text(row.clone()),
            None => text_list(self.card.keywords.clone()),
        }
    }
}

struct FlaggedDependency {
    dependency: InferenceDependency,
    why: &'static str,
}

pub(crate) struct CrosscheckReport {
    model: OsString,
    config: ModelJson,
    readme: bool,
    inference_requirements: bool,
    dtype_scan: Option<DtypeScan>,
    mxfp4: Option<Mxfp4Count>,
    layout_error: Option<String>,
    precision: PrecisionCheck,
    flagged: Vec<FlaggedDependency>,
    million_context: bool,
    arch_keywords: Vec<String>,
    reasoning: bool,
    external: ExternalCheck,
    recommendations: Vec<String>,
}

impl CrosscheckReport {
    fn sources(&self) -> [(&'static str, bool); 4] {
        [
            ("config.json", true),
            ("README.md", self.readme),
            ("inference_requirements", self.inference_requirements),
            ("safetensors_headers", self.dtype_scan.is_some()),
        ]
    }

    fn dtype_classes(&self) -> Record {
        self.dtype_scan
            .as_ref()
            .map_or_else(|| Record::Array(Vec::new()), DtypeScan::classes_value)
    }

    fn config_field(&self, key: &str) -> ModelValue<'_> {
        self.config
            .value()
            .object()
            .expect("checked config object")
            .get(key)
            .unwrap_or(ModelValue::NULL)
    }

    fn card_context(&self) -> Option<&'static str> {
        self.million_context.then_some("1M")
    }

    fn n_mismatch(&self) -> usize {
        usize::from(self.layout_error.is_some())
            + usize::from(self.precision.verdict == Verdict::Mismatch)
            + usize::from(self.external.verdict() == Verdict::Mismatch)
    }

    pub(crate) fn verdict(&self) -> Verdict {
        if self.n_mismatch() > 0 {
            Verdict::Mismatch
        } else if !self.flagged.is_empty() {
            Verdict::Warn
        } else {
            Verdict::Ok
        }
    }

    pub(crate) fn wire(self, dir: Record) -> Members {
        use Record::{Array as List, Bool, Null as None, Object as Dict};
        let mut checks = Vec::new();
        if let Some(reason) = &self.layout_error {
            checks.push(check([
                ("name", string("mxfp4_layout")),
                ("verdict", Verdict::Mismatch.wire()),
                ("reason", point_text(reason.clone())),
            ]));
        }
        checks.push(check([
            ("name", string("precision")),
            ("config", point_text(self.precision.config.clone())),
            ("dtype_evidence", self.dtype_classes()),
            ("card", self.precision.card_value()),
            ("verdict", self.precision.verdict.wire()),
            ("note", point_text(self.precision.note.clone())),
        ]));
        let deps_verdict = if self.flagged.is_empty() {
            Verdict::Info
        } else {
            Verdict::Warn
        };
        checks.push(check([
            ("name", string("special_deps")),
            ("verdict", deps_verdict.wire()),
            (
                "flagged",
                List(
                    self.flagged
                        .iter()
                        .map(|flagged| {
                            let dep = &flagged.dependency;
                            check([
                                ("pkg", string(&dep.package)),
                                ("spec", string(&dep.spec)),
                                ("src", string(dep.source)),
                                ("why", string(flagged.why)),
                            ])
                        })
                        .collect(),
                ),
            ),
        ]));
        checks.push(check([
            ("name", string("context")),
            (
                "config_max_position_embeddings",
                self.config_field("max_position_embeddings").to_record(),
            ),
            ("card", self.card_context().map_or(None, string)),
            ("verdict", Verdict::Info.wire()),
        ]));
        checks.push(check([
            ("name", string("arch")),
            ("config", self.config_field("architectures").to_record()),
            ("model_type", self.config_field("model_type").to_record()),
            ("card_keywords", text_list(self.arch_keywords.clone())),
            ("verdict", Verdict::Info.wire()),
        ]));
        checks.push(check([
            ("name", string("reasoning")),
            ("verdict", Verdict::Info.wire()),
            ("is_reasoning", Bool(self.reasoning)),
        ]));
        checks.push(self.external.wire());

        let sources = check(self.sources().map(|(source, read)| (source, Bool(read))));
        let verdict = self.verdict();
        let n_mismatch = self.n_mismatch();
        let layout = self.mxfp4.map(|counts| Dict(counts.into_record()));
        ordered_dict([
            ("model", crate::operation_record::os_value(self.model)),
            ("model_dir", dir),
            ("sources_read", sources),
            (
                "dtype_scan",
                Dict(dtype_scan_value(self.dtype_scan, layout)),
            ),
            ("checks", List(checks)),
            ("recommendations", text_list(self.recommendations)),
            ("verdict", verdict.wire()),
            ("n_mismatch", integer(BigInt::from(n_mismatch))),
        ])
    }

    pub(crate) fn human_bytes(&self) -> Vec<u8> {
        let mut lines = vec![format!(
            "  sources: {}",
            self.sources()
                .into_iter()
                .filter_map(|(source, read)| read.then_some(source))
                .collect::<Vec<_>>()
                .join(", ")
        )];
        if let Some(reason) = &self.layout_error {
            lines.push(
                human_check(Verdict::Mismatch.mark(), "mxfp4_layout: ")
                    .text(reason)
                    .done(),
            );
        }
        lines.push(
            human_check(self.precision.verdict.mark(), "precision: config=")
                .text(&self.precision.config)
                .lit(" | 실측=")
                .record(&self.dtype_classes())
                .lit(" | 카드=")
                .record(&self.precision.card_value())
                .done(),
        );
        if !self.precision.note.is_empty() {
            lines.push(
                Message::new()
                    .lit("       ")
                    .text(&self.precision.note)
                    .done(),
            );
        }
        if self.flagged.is_empty() {
            lines.push("  · special-deps: 없음".to_owned());
        }
        for flagged in &self.flagged {
            let dep = &flagged.dependency;
            lines.push(human_dependency(
                &dep.package,
                &dep.spec,
                dep.source,
                flagged.why,
            ));
        }
        lines.push(
            human_check(Verdict::Info.mark(), "context: config=")
                .field(self.config_field("max_position_embeddings"))
                .lit(" | 카드=")
                .lit(self.card_context().unwrap_or("None"))
                .done(),
        );
        lines.push(
            human_check(Verdict::Info.mark(), "arch: ")
                .field(self.config_field("architectures"))
                .lit(" / ")
                .field(self.config_field("model_type"))
                .lit(" | 카드=")
                .record(&text_list(self.arch_keywords.clone()))
                .done(),
        );
        lines.push(
            human_check(Verdict::Info.mark(), "reasoning: ")
                .lit(if self.reasoning { "True" } else { "False" })
                .done(),
        );
        let external = human_check(self.external.verdict().mark(), "external_vram: ");
        lines.push(match &self.external {
            ExternalCheck::Skipped => external.lit(EXTERNAL_SKIPPED).done(),
            ExternalCheck::LocalParseFailed { note, .. } => external.record(note).done(),
            ExternalCheck::Compared {
                report: ExternalReport::Managed { note, .. },
                ..
            } => external.text(note).done(),
            ExternalCheck::Compared { .. } => external.record(&self.external.wire()).done(),
        });
        append_recommendations(&mut lines, self.recommendations.iter().cloned());
        let mut report = "# 모델카드 교차검증: ".as_bytes().to_vec();
        report.extend_from_slice(self.model.as_bytes());
        report.extend_from_slice("  → ".as_bytes());
        report.extend_from_slice(self.verdict().text().as_bytes());
        report.push(b'\n');
        report.extend_from_slice(join_human_lines(lines).as_bytes());
        report
    }
}

pub(crate) fn crosscheck_at(
    dir: &Path,
    external_check: impl FnOnce() -> Res<ExternalCheck>,
) -> Res<CrosscheckReport> {
    if !is_dir(dir) {
        return Err(Error::new(
            ErrorKind::FileNotFound,
            Message::new()
                .lit("모델 디렉토리 부재(다운로드 금지): ")
                .path(dir)
                .done(),
        ));
    }
    let cfg_path = join(dir, "config.json");
    if !is_file(&cfg_path) {
        return Err(Error::new(
            ErrorKind::FileNotFound,
            Message::new()
                .lit("config.json 부재(다운로드 금지): ")
                .path(&cfg_path)
                .done(),
        ));
    }
    let config = read_model_json(&cfg_path)?;
    let card_path = ["README.md", "readme.md", "MODEL_CARD.md"]
        .iter()
        .map(|name| join(dir, name))
        .find(|path| is_file(path));
    let card = match &card_path {
        Some(path) => read_text_replacing(path)?,
        None => String::new(),
    };
    let cfg_map = config.value().mapping("get")?;
    let quant = cfg_map
        .get("quantization_config")
        .and_then(ModelValue::object);
    let precision = config_precision_of(cfg_map, quant)?;
    let mut mxfp4 = None;
    let mut layout_error = None;
    if quant
        .and_then(|quant| quant.get("quant_method"))
        .and_then(ModelValue::text)
        .is_some_and(|method| method.as_str().eq(&Some("mxfp4")))
    {
        match count_mxfp4_at(dir) {
            Ok(counts) => mxfp4 = Some(counts),
            Err(failure) if is_value_error(failure.kind()) => {
                layout_error = Some(failure.message().into_owned())
            }
            Err(failure) => return Err(failure),
        }
    }
    let dtype_scan = if layout_error.is_none() {
        scan_dtypes_at(dir, mxfp4.as_ref().map(LayoutEvidence::Verified))?
    } else {
        None
    };
    let deps = read_inference_deps_at(dir)?;
    let mut path = dir.as_os_str().as_bytes();
    while let Some(prefix) = path.strip_suffix(b"/") {
        path = prefix;
    }
    let model = path.rsplit(|&byte| byte == b'/').next().unwrap_or_default();
    let model = OsStr::from_bytes(model).to_owned();
    let card_precision = if card.is_empty() {
        CardPrecision::default()
    } else {
        card_precision_of(&card, &crate::model_files::os_display(&model))
    };
    let precision = check_precision(
        precision,
        card_precision,
        dtype_scan.as_ref(),
        quant.is_some(),
        mxfp4.is_some(),
    );
    let mut recommendations = Vec::new();
    if precision.verdict == Verdict::Mismatch
        && dtype_scan.as_ref().is_some_and(DtypeScan::is_mixed)
    {
        recommendations.push(("정밀도 = 실측 dtype·카드 기준으로 확정(config coarse 라벨 신뢰 금지). 메모리/적합성 재산정.").to_owned());
    }

    let inference_requirements = deps.iter().any(|dep| dep.source == INFERENCE_REQUIREMENTS);
    let flagged = flag_dependencies(deps, &card);
    if !flagged.is_empty() {
        recommendations.push(("novel-arch special-dep 발견 → serving 전 **vLLM dry-init(모델 클래스 import) + 해당 op 가용성** 확인(예: DSA SparseAttnIndexer→DeepGEMM). 분류(3+1+1 따름정리): **native lib/커널 = 빌드-바깥** → upstream-version-watch `build_patches/`(patch.py ✗ — 몽키패치로 native 설치 불가) · **Python 코드불일치 = `<model>_patch.py`**. 빌드-바깥은 recipe-explorer 발견·핸드오프만.").to_owned());
    }

    let million_context = mentions_one_million(&card);
    let card_lower = card.to_lowercase();
    let arch_keywords = sorted_texts(
        [
            "MoE",
            "Mixture-of-Experts",
            "Sparse Attention",
            "Multi-head Latent",
            "MTP",
            "Multi-Token",
        ]
        .into_iter()
        .filter(|keyword| !card.is_empty() && card_lower.contains(&keyword.to_lowercase()))
        .map(str::to_owned)
        .collect(),
    );
    let reasoning = !card.is_empty() && mentions_reasoning(&card);
    if reasoning {
        recommendations.push("reasoning 모델 — 스모크 max_tokens 충분히(finish_reason=stop) · reasoning-parser 검토.".to_owned());
    }
    let external = external_check()?;
    recommendations.extend(external.recommendation());

    Ok(CrosscheckReport {
        model,
        config,
        readme: card_path.is_some(),
        inference_requirements,
        dtype_scan,
        mxfp4,
        layout_error,
        precision,
        flagged,
        million_context,
        arch_keywords,
        reasoning,
        external,
        recommendations,
    })
}

fn check_precision(
    config: String,
    card: CardPrecision,
    scan: Option<&DtypeScan>,
    has_quant: bool,
    has_mxfp4: bool,
) -> PrecisionCheck {
    let mut result = PrecisionCheck {
        config,
        card,
        verdict: Verdict::Info,
        note: String::new(),
    };
    let Some(scan) = scan else { return result };
    let row = result.card.table_row.as_ref();
    let mixed_note = result.card.mixed_note.as_ref();
    let card_says_mixed = mixed_note.is_some() || row.is_some_and(|text| (text).contains("+"));
    let config = &result.config;
    let coarse_single = (!(config).contains("/") && {
        let lowered = config.to_lowercase();
        ["fp8", "fp16", "bf16"].iter().any(|name| lowered == *name)
    }) || (has_quant && !(config).contains("+"));
    let classes = scan.classes_value().repr().to_string();
    result.note = if scan.is_mixed() && coarse_single && !has_mxfp4 {
        result.verdict = Verdict::Mismatch;
        let mut message = Message::new()
            .lit("config quant='")
            .text(config)
            .lit("'(coarse) 가 실제 혼합정밀도를 과소표기. 실측 dtype classes=")
            .text(&classes);
        if scan.fourbit_experts {
            message = message.lit("; experts=4bit");
        }
        if let Some(shown) = row.or(mixed_note) {
            message = message.lit("; 카드='").text(shown).lit("'");
        }
        message.done()
    } else if card_says_mixed && !scan.is_mixed() {
        result.verdict = Verdict::Mismatch;
        Message::new()
            .lit("카드는 혼합정밀도('")
            .text(&row.cloned().unwrap_or_else(|| "None".to_owned()))
            .lit("') 인데 실측 dtype 단일(")
            .text(&classes)
            .lit(") — 다운로드본 변형 의심.")
            .done()
    } else {
        let mut message = Message::new()
            .lit("config='")
            .text(config)
            .lit("' · 실측=")
            .text(&classes)
            .lit(" · 카드='")
            .record(&result.card_value())
            .lit("'");
        if has_mxfp4 {
            message = message
                .lit("; 검증된 MXFP4 packed weights + 비패킹 부동소수 텐서(설명 가능한 혼합 저장)");
        }
        message.done()
    };
    result
}

fn flag_dependencies(deps: Vec<InferenceDependency>, card: &str) -> Vec<FlaggedDependency> {
    let mentioned: Vec<_> = KNOWN_SPECIAL_DEPS
        .iter()
        .copied()
        .filter(|(keyword, _)| {
            !card.is_empty()
                && mentions_word(card, keyword)
                && !deps.iter().any(|dep| dep.package == **keyword)
        })
        .collect();
    let mut flagged: Vec<_> = deps
        .into_iter()
        .filter_map(|dependency| {
            let &(_, why) = KNOWN_SPECIAL_DEPS
                .iter()
                .find(|(name, _)| dependency.package == *name)?;
            Some(FlaggedDependency { dependency, why })
        })
        .collect();
    flagged.extend(
        mentioned
            .into_iter()
            .map(|(keyword, why)| FlaggedDependency {
                dependency: InferenceDependency {
                    package: keyword.to_owned(),
                    spec: "(README 언급)".to_owned(),
                    source: "README.md",
                },
                why,
            }),
    );
    flagged
}

fn human_heading(model: &str, verdict: &str) -> String {
    Message::new()
        .lit("# 모델카드 교차검증: ")
        .text(model)
        .lit("  → ")
        .text(verdict)
        .done()
}

fn human_check(mark: &str, label: &str) -> Message {
    Message::new().lit("  ").lit(mark).lit(" ").lit(label)
}

fn human_dependency(package: &str, spec: &str, source: &str, why: &str) -> String {
    human_check(Verdict::Warn.mark(), "special-dep: ")
        .lit(package)
        .lit(" (")
        .lit(spec)
        .lit(", ")
        .lit(source)
        .lit(") — ")
        .lit(why)
        .done()
}

fn append_recommendations(lines: &mut Vec<String>, recommendations: impl Iterator<Item = String>) {
    let mut recommendations = recommendations.peekable();
    if recommendations.peek().is_some() {
        lines.push("  권고:".to_owned());
    }
    lines.extend(recommendations.map(|note| Message::new().lit("   → ").text(&note).done()));
}

fn join_human_lines(lines: Vec<String>) -> String {
    let mut out = String::new();
    for (index, line) in lines.iter().enumerate() {
        if index > 0 {
            out.push('\n');
        }
        out.push_str(line);
    }
    out
}

/// `_human(r)`: the report as text.
pub fn human(report: &Record) -> Res<String> {
    let mut lines = vec![human_heading(
        &display(&item_of(report, "model")?),
        &display(&item_of(report, "verdict")?),
    )];
    let sources = item_of(report, "sources_read")?;
    let Record::Object(sources) = sources else {
        return Err(attribute_error(&sources, "items"));
    };
    let mut read: Vec<String> = Vec::new();
    for (key, value) in sources.iter() {
        if truthy(value) {
            read.push(((key).clone().into_owned()).to_string());
        }
    }
    let mut joined = String::new();
    for (index, key) in read.iter().enumerate() {
        if index > 0 {
            joined.push_str(", ");
        }
        joined.push_str(key);
    }
    lines.push(Message::new().lit("  sources: ").text(&joined).done());
    let checks = item_of(report, "checks")?;
    for entry in items(&checks)?.iter() {
        let verdict = dict_get_value(entry, "verdict")?;
        ensure_hashable(&verdict)?;
        let mark = match &verdict {
            Record::String(text) if text.as_str() == Some("OK") => Verdict::Ok,
            Record::String(text) if text.as_str() == Some("MISMATCH") => Verdict::Mismatch,
            Record::String(text) if text.as_str() == Some("WARN") => Verdict::Warn,
            _ => Verdict::Info,
        }
        .mark();
        let name = item_of(entry, "name")?;
        let name_is =
            |text: &str| matches!(&name, Record::String(own) if own.as_str() == Some(text));
        if name_is("precision") {
            lines.push(
                human_check(mark, "precision: config=")
                    .record(&item_of(entry, "config")?)
                    .lit(" | 실측=")
                    .record(&item_of(entry, "dtype_evidence")?)
                    .lit(" | 카드=")
                    .record(&item_of(entry, "card")?)
                    .done(),
            );
            if truthy(&dict_get_value(entry, "note")?) {
                lines.push(
                    Message::new()
                        .lit("       ")
                        .record(&item_of(entry, "note")?)
                        .done(),
                );
            }
        } else if name_is("mxfp4_layout") {
            lines.push(
                human_check(mark, "mxfp4_layout: ")
                    .record(&item_of(entry, "reason")?)
                    .done(),
            );
        } else if name_is("special_deps") {
            let flagged = item_of(entry, "flagged")?;
            if truthy(&flagged) {
                for dep in items(&flagged)?.iter() {
                    lines.push(
                        human_check(Verdict::Warn.mark(), "special-dep: ")
                            .record(&item_of(dep, "pkg")?)
                            .lit(" (")
                            .record(&item_of(dep, "spec")?)
                            .lit(", ")
                            .record(&item_of(dep, "src")?)
                            .lit(") — ")
                            .record(&item_of(dep, "why")?)
                            .done(),
                    );
                }
            } else {
                lines.push("  · special-deps: 없음".to_owned());
            }
        } else if name_is("context") {
            lines.push(
                Message::new()
                    .lit("  · context: config=")
                    .record(&item_of(entry, "config_max_position_embeddings")?)
                    .lit(" | 카드=")
                    .record(&item_of(entry, "card")?)
                    .done(),
            );
        } else if name_is("arch") {
            lines.push(
                Message::new()
                    .lit("  · arch: ")
                    .record(&item_of(entry, "config")?)
                    .lit(" / ")
                    .record(&item_of(entry, "model_type")?)
                    .lit(" | 카드=")
                    .record(&item_of(entry, "card_keywords")?)
                    .done(),
            );
        } else if name_is("reasoning") {
            lines.push(
                Message::new()
                    .lit("  · reasoning: ")
                    .record(&item_of(entry, "is_reasoning")?)
                    .done(),
            );
        } else if name_is("external_vram") {
            let info = matches!(&verdict, Record::String(text) if text.as_str() == Some("INFO"));
            let reason = dict_get_value(entry, "reason")?;
            if info && truthy(&reason) {
                lines.push(
                    Message::new()
                        .lit("  · external_vram: ")
                        .record(&reason)
                        .done(),
                );
            } else if info {
                lines.push(
                    Message::new()
                        .lit("  · external_vram: 조회불가(")
                        .record(&reason)
                        .lit(") — 로컬 실측만으로 진행")
                        .done(),
                );
            } else {
                let shown = match mapping(entry)?.field("note") {
                    Some(note) => note.clone(),
                    None => entry.clone(),
                };
                lines.push(human_check(mark, "external_vram: ").record(&shown).done());
            }
        }
    }
    let recommendations = item_of(report, "recommendations")?;
    if truthy(&recommendations) {
        lines.push("  권고:".to_owned());
        for recommendation in items(&recommendations)?.iter() {
            lines.push(Message::new().lit("   → ").record(recommendation).done());
        }
    }
    Ok(join_human_lines(lines))
}

/// `str.endswith` convenience for callers outside this module.
pub fn text_ends_with(text: &str, suffix: &str) -> bool {
    (text).ends_with(suffix)
}

/// Whether a path exists (kept public for the command line).
pub fn path_exists(path: &Path) -> bool {
    exists(path)
}

#[allow(dead_code)]
fn unused_numbers(_: BigInt) -> bool {
    BigInt::zero().is_zero()
}
