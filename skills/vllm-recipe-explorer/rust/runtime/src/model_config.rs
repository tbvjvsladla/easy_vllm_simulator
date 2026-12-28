//! `parse_model_config.py`: the deterministic `config.json` parser (hybrid KV layer counts, MXFP4 header validation, weight
//! bytes from the index and the safetensors headers) with Python's argument and dynamic-typing behaviour, ported function by
//! function from the original source. The numeric dependencies (`dtype_bpw`, `vllm_quant_bpw_or_none`) are the in-process
//! functions of [`crate::quant_table`]. Inputs are borrowed; warnings lists are written to in place.

use agent_runtime_support::decimal;
use std::path::{Path, PathBuf};

use crate::error::{Error, ErrorKind};
use crate::model_dyn::{
    compare_text, int_over_float, is_os_value_or_struct_error, is_type_or_value_error,
    round_to_int, KeyMap, Message, ModelKey, Warnings,
};
use crate::model_files::{
    basename, entries_ending_with, exists, file_size, handle_size, is_dir, is_file, join,
    loads_header_unique, model_json_from_text, model_json_from_utf8, model_path, open_binary,
    read_model_json, read_unbounded_header, read_unique_model_json, read_up_to, ModelJson,
    ModelObject, ModelString, ModelValue,
};
use crate::operation_record::{
    display, ensure_hashable, integer, object, string, text, Members, ObjectFields,
};
use crate::pyexpr::Res;
use crate::quant_table;
use agent_runtime_support::json::wire::Record;
use agent_runtime_support::serde_json::{Map, Value};
use agent_runtime_support::sort_schedule::sort_indices;
use num_bigint::BigInt;
use num_traits::{ToPrimitive, Zero};

/// The refusal of a container model path with no host NAS root: the root is the node manifest's `nas_model_path` (or an
/// explicit `--nas-root`), never a default of this parser (plan_26120817 D12).
pub const NAS_ROOT_UNSET: &str = "NAS 호스트 루트 미지정 — 컨테이너 모델 경로를 호스트 경로로 옮기려면 노드 manifest nas_model_path 를 --nas-root 로 넘겨라(기본값 없음 · plan_26120817 D12)";
/// `_SAFETENSORS_MAX_HEADER` (safetensors `MAX_HEADER_SIZE`).
pub const SAFETENSORS_MAX_HEADER: u64 = 100_000_000;
// The safetensors header dtype widths are rows of the one dtype table (`crate::dtype_bytes` · plan_26120817 D12).
/// `_KV_FREE_LAYER_TYPES`: layer types that hold no standard KV cache (a closed list on purpose).
///
/// `moe` and `mlp` joined with plan_26111708 B L9: they are the FFN-only blocks of the NemotronH layer vocabulary
/// (transformers 5.19.0 `models/nemotron_h/configuration_nemotron_h.py:29-31,203` — `mlp`, `linear_attention`,
/// `full_attention`, `moe`), and in vLLM 0.32.0 only the `*` (attention) block builds an `Attention` (KV cache) —
/// `model_executor/models/nemotron_h.py:481`; the MLP (`:279-308`) and MoE (`:335-353`) mixers hold none.
pub const KV_FREE_LAYER_TYPES: [&str; 3] = ["linear_attention", "moe", "mlp"];
pub const KV_FULL_LAYER_TYPE: &str = "full_attention";

/// The sub-config names transformers' `PretrainedConfig.get_text_config()` searches when neither `decoder` nor `encoder` is
/// set: the encoder names, then the decoder names (transformers 5.19.0 `configuration_utils.py:1364-1373`).
pub const TEXT_CONFIG_KEYS: [&str; 4] = ["text_encoder", "decoder", "generator", "text_config"];

/// vLLM's config attribute remap, applied before that search: `_CONFIG_ATTRS_MAPPING = {"llm_config": "text_config"}`
/// (vllm 0.32.0 `transformers_utils/config.py:152-154`), applied by `_maybe_remap_hf_config_attrs` only when the config has no
/// `text_config` attribute (`config.py:744-751`, called at `:421`).
pub const CONFIG_ATTRS_MAPPING: [(&str, &str); 1] = [("llm_config", "text_config")];

/// transformers' legacy layer-type names and their current names (`_LEGACY_LAYER_TYPE_REMAP`, transformers 5.19.0
/// `configuration_utils.py:92-97`), applied to every config's `layer_types` at construction (`:398`).
pub const LEGACY_LAYER_TYPE_REMAP: [(&str, &str); 4] = [
    ("mamba", "linear_attention"),
    ("attention", "full_attention"),
    ("deepseek_sparse_attention", "indexed_attention"),
    ("qwen_sparse_attention", "indexed_attention"),
];

/// Where the language-model fields of a `config.json` live (see [`text_config_of`]).
pub type TextConfig<'a, M> = ResolvedConfig<&'a M>;

#[derive(Clone, Copy, Debug)]
pub struct ResolvedConfig<M> {
    /// The nested text config, or `None` for a flat config (transformers returns the config itself).
    pub nested: Option<M>,
    /// The name transformers found it under (one of [`TEXT_CONFIG_KEYS`]).
    pub key: Option<&'static str>,
    /// The `config.json` key it was read from when vLLM's remap supplied it (`llm_config` for `text_config`).
    pub remapped_from: Option<&'static str>,
}

/// `get_hf_text_config(config)` of vLLM 0.32.0 over a `config.json` mapping, with no CLI or file state (plan_26111708 B L9 —
/// the one owner of nested text-config resolution; the explorer parser and the adversarial-benchmark roofline both call it):
///
/// 1. vLLM's remap [`CONFIG_ATTRS_MAPPING`]: a config with `llm_config` and no `text_config` key reads `llm_config` as its
///    `text_config` (`transformers_utils/config.py:152-154,744-751` — the Nemotron omni VL layout).
/// 2. transformers' search over [`TEXT_CONFIG_KEYS`] (`configuration_utils.py:1364-1391`): more than one present is the same
///    `ValueError` as transformers'; exactly one is the text config; none is the flat config itself (`nested: None`).
///    vLLM's `get_hf_text_config` (`transformers_utils/config.py:1195-1209`) delegates to it.
///
/// A sub-config counts only when it is a mapping: transformers holds sub-configs as objects, and in `config.json` a
/// sub-config is an object; a value of another type (or `null`) is not a config (the parser always ignored a non-mapping
/// `text_config`). vLLM's extra `num_attention_heads` check on the sub-config is not repeated here — the parser reports a
/// missing field as a warning instead of stopping.
pub fn text_config_of(config: &Members) -> Res<TextConfig<'_, Members>> {
    resolve_text_config(
        |name| config.field(name).is_some(),
        |name| match config.field(name) {
            Some(Record::Object(fields)) => Some(fields),
            _ => None,
        },
    )
}

/// Resolve the language-model sub-config in an ordered native JSON object.
pub fn text_config_of_value(
    config: &Map<String, Value>,
) -> Res<TextConfig<'_, Map<String, Value>>> {
    resolve_text_config(
        |key| config.contains_key(key),
        |key| config.get(key).and_then(Value::as_object),
    )
}

fn resolve_text_config<M: Copy>(
    contains_key: impl Fn(&str) -> bool,
    mapping_at: impl Fn(&str) -> Option<M>,
) -> Res<ResolvedConfig<M>> {
    let mut found = Vec::new();
    for key in TEXT_CONFIG_KEYS {
        let remap = CONFIG_ATTRS_MAPPING
            .iter()
            .find(|(_, new)| *new == key && !contains_key(key))
            .filter(|(old, _)| contains_key(old));
        let (map, remapped_from) = match remap {
            Some((old, _)) => (mapping_at(old), Some(*old)),
            None => (mapping_at(key), None),
        };
        if let Some(map) = map {
            found.push((key, map, remapped_from));
        }
    }
    match found.as_slice() {
        [] => Ok(ResolvedConfig {
            nested: None,
            key: None,
            remapped_from: None,
        }),
        [(key, map, remapped_from)] => Ok(ResolvedConfig {
            nested: Some(*map),
            key: Some(key),
            remapped_from: *remapped_from,
        }),
        many => {
            let names: Vec<String> = many.iter().map(|(key, _, _)| format!("'{key}'")).collect();
            Err(Error::new(
                ErrorKind::Value,
                format!(
                    "Multiple valid text configs were found in the model config: [{}]. In this case, using `get_text_config()` would be ambiguous. Please specify the desired text config directly, e.g. `text_config = config.sub_config_name`",
                    names.join(", ")
                ),
            ))
        }
    }
}

fn remapped_layer_name(name: ModelString<'_>) -> Option<&'static str> {
    LEGACY_LAYER_TYPE_REMAP
        .iter()
        .find(|(old, _)| name.as_str().eq(&Some(old)))
        .map(|&(_, new)| new)
}
/// `MMAP_OFFLOADABLE_PATTERNS`: tensors an NVMe-mmap mechanism keeps out of residency, by the tensor-name pattern the
/// original compiles (kept as the pattern text; [`matches_offload_pattern`] is the matcher).
pub const MMAP_OFFLOADABLE_PATTERNS: [(&str, &str); 2] = [
    (
        "ple_mmap",
        r"\.ple\.ple_embedding\.ngram_embedding\.shard_\d+\.weight$",
    ),
    ("engram_file", r"\.engram\.embed\.(weight|scale)$"),
];

/// Bits per element of a safetensors header dtype, from the one dtype table (`crate::dtype_bytes`). An unknown dtype fails
/// closed: a guessed element size would corrupt the byte count every later estimate stands on (plan_26120817 stage 2 ·
/// workflow.md §4종 안티패턴 — a decision path does not swallow the cause).
fn elem_bits_of(dtype: ModelValue<'_>) -> Res<u32> {
    let known = match dtype.text() {
        Some(text) => text.as_str().and_then(crate::dtype_bytes::header_bits),
        None => {
            ensure_hashable(&dtype.to_record())?;
            None
        }
    };
    known.ok_or_else(|| {
        Error::new(
            ErrorKind::Value,
            format!(
                "unknown safetensors dtype {} — not in the dtype table (crate::dtype_bytes); the weight byte count cannot be formed (fail-closed)",
                dtype.to_record().repr()
            ),
        )
    })
}

/// `(storage, extra)` checkpoint widths of a `quantization_config`: the widest `config_groups.*.weights.num_bits` and
/// `kv_cache_scheme.num_bits` (compressed-tensors layout), each `None` when not declared.
fn checkpoint_bits(quant: ModelObject<'_>) -> (Option<u32>, Option<u32>) {
    let bits_of = |value: ModelValue<'_>| {
        value
            .object()?
            .get("num_bits")?
            .strict_integer()?
            .to_u32()
            .filter(|bits| *bits > 0)
    };
    let weights = quant
        .get("config_groups")
        .and_then(ModelValue::object)
        .and_then(|groups| {
            groups
                .iter()
                .filter_map(|(_, group)| group.object()?.get("weights").and_then(bits_of))
                .max()
        });
    let kv = quant.get("kv_cache_scheme").and_then(bits_of);
    (weights, kv)
}

/// What `resolve_kv_layers` returns: `(num_full_attention_layers, is_hybrid, counts, warnings)`.
pub struct KvLayers {
    pub num_full: Option<BigInt>,
    pub is_hybrid: bool,
    /// Layer type counts in order of first appearance (`None` when `layer_types` is absent or empty).
    pub counts: Option<Vec<(String, usize)>>,
    pub warnings: Vec<String>,
}

impl KvLayers {
    pub fn into_record(self) -> Record {
        object([(
            "__tuple__",
            Record::Array(vec![
                self.num_full.map_or(Record::Null, integer),
                Record::Bool(self.is_hybrid),
                layer_counts_record(self.counts),
                Record::Array(
                    self.warnings
                        .into_iter()
                        .map(|warning| crate::operation_record::string(&warning))
                        .collect(),
                ),
            ]),
        )])
    }
}

fn layer_counts_record(counts: Option<Vec<(String, usize)>>) -> Record {
    counts.map_or(Record::Null, |counts| {
        Record::Object(
            counts
                .into_iter()
                .map(|(name, count)| (text(&name.to_owned().into()), integer(count)))
                .collect(),
        )
    })
}

/// Resolves the full-attention layers from the historical call arguments.
pub fn resolve_kv_layers(
    layer_types: &Record,
    num_hidden_layers: &Record,
    full_attention_interval: &Record,
) -> Res<KvLayers> {
    resolve_kv_layers_for(
        ModelValue::Wire(layer_types),
        ModelValue::Wire(num_hidden_layers),
        ModelValue::Wire(full_attention_interval),
        false,
    )
}

fn resolve_kv_layers_for(
    layer_types: ModelValue<'_>,
    num_hidden_layers: ModelValue<'_>,
    full_attention_interval: ModelValue<'_>,
    remap_legacy_names: bool,
) -> Res<KvLayers> {
    let mut warnings: Vec<String> = Vec::new();
    let Some(types) = layer_types.array().filter(|types| types.len() != 0) else {
        return Ok(KvLayers {
            num_full: None,
            is_hybrid: false,
            counts: None,
            warnings,
        });
    };
    let layer_count = types.len();
    let mut counts: Vec<(String, usize)> = Vec::new();
    for item in types {
        let key = match item.text() {
            Some(name) if remap_legacy_names => {
                remapped_layer_name(name).map_or_else(|| String::from(name), str::to_owned)
            }
            Some(name) => String::from(name),
            None => item.display_text(),
        };
        match counts.iter_mut().find(|(name, _)| *name == key) {
            Some((_, count)) => *count += 1,
            None => counts.push((key, 1)),
        }
    }
    let is_free = |name: &str| KV_FREE_LAYER_TYPES.contains(&name);
    let kv_bearing: usize = counts
        .iter()
        .filter(|(name, _)| !is_free(name))
        .map(|(_, count)| *count)
        .sum();
    let mut unknown: Vec<String> = counts
        .iter()
        .filter(|(name, _)| !is_free(name) && name != KV_FULL_LAYER_TYPE)
        .map(|(name, _)| name.clone())
        .collect();
    unknown.sort();
    if !unknown.is_empty() {
        let mut joined = String::new();
        for (index, name) in unknown.iter().enumerate() {
            if index > 0 {
                joined.push_str(", ");
            }
            joined.push_str(name);
        }
        warnings.push(
            Message::new()
                .lit("layer_types 에 미지 타입 ")
                .text(&joined)
                .lit(" → KV 보유로 계산(보수적·과대추정). KV-무보유가 맞다면 parse_model_config._KV_FREE_LAYER_TYPES 에 근거와 함께 등재하라")
                .done(),
        );
    }
    let kv_bearing_big = BigInt::from(kv_bearing);
    let declared = !num_hidden_layers.is_null();
    if declared && BigInt::from(layer_count) != num_hidden_layers.int()? {
        warnings.push(
            Message::new()
                .lit("layer_types 길이(")
                .count(layer_count)
                .lit(") != num_hidden_layers(")
                .field(num_hidden_layers)
                .lit(") → 층수 인지 포기, 전층 폴백(보수적)")
                .done(),
        );
        return Ok(KvLayers {
            num_full: None,
            is_hybrid: false,
            counts: Some(counts),
            warnings,
        });
    }
    if kv_bearing == 0 {
        warnings.push(
            ("layer_types 에 KV 보유층이 0 개 → 층수 인지 포기, 전층 폴백(과소추정 방지)")
                .to_owned(),
        );
        return Ok(KvLayers {
            num_full: None,
            is_hybrid: false,
            counts: Some(counts),
            warnings,
        });
    }
    let is_hybrid = declared && kv_bearing_big < num_hidden_layers.int()?;
    if full_attention_interval.is_truthy() && declared {
        let expected = (|| -> Res<Option<BigInt>> {
            let layers = num_hidden_layers.int()?;
            let interval = full_attention_interval.int()?;
            crate::model_dyn::int_floor_div(&layers, &interval).map(Some)
        })();
        let expected = match expected {
            Ok(value) => value,
            Err(failure)
                if is_type_or_value_error(failure.kind())
                    || failure.kind() == ErrorKind::DivisionByZero =>
            {
                None
            }
            Err(failure) => return Err(failure),
        };
        if let Some(expected) = expected {
            if expected != kv_bearing_big {
                warnings.push(
                    Message::new()
                        .lit("full_attention_interval(")
                        .field(full_attention_interval)
                        .lit(")로 기대한 full 층수(")
                        .int(&expected)
                        .lit(") != layer_types 집계(")
                        .count(kv_bearing)
                        .lit(") — layer_types 를 권위로 쓴다(interval 은 참고값)")
                        .done(),
                );
            }
        }
    }
    Ok(KvLayers {
        num_full: Some(kv_bearing_big),
        is_hybrid,
        counts: Some(counts),
        warnings,
    })
}

/// A value on which the model operation calls a path method.
fn path_of(value: &Record, method: &str) -> Res<PathBuf> {
    crate::operation_record::os_operand(value)?
        .map(PathBuf::from)
        .ok_or_else(|| {
            Error::new(
                ErrorKind::Attribute,
                format!("'{}' object has no attribute '{method}'", value.type_name()),
            )
        })
}

pub fn resolve_host_path(
    model: &Record,
    nas_host_root: &Record,
    nas_container_root: &Record,
) -> Res<PathBuf> {
    let prefix = path_of(nas_container_root, "rstrip")?;
    let path = path_of(model, "startswith")?;
    match relative_model_path(&path, &prefix) {
        Some(_) if matches!(nas_host_root, Record::Null) => {
            Err(Error::new(ErrorKind::Value, NAS_ROOT_UNSET))
        }
        Some(relative) => Ok(join(
            &model_path(ModelValue::Wire(nas_host_root), true)?,
            relative,
        )),
        None => Ok(path),
    }
}

fn relative_model_path<'a>(path: &'a Path, prefix: &Path) -> Option<&'a Path> {
    use std::os::unix::ffi::OsStrExt;
    let trim_slashes = |bytes: &[u8]| bytes.iter().rposition(|&b| b != b'/').map_or(0, |i| i + 1);
    let prefix = prefix.as_os_str().as_bytes();
    let prefix = &prefix[..trim_slashes(prefix)];
    let path = path.as_os_str().as_bytes();
    let tail = path.strip_prefix(prefix)?;
    if tail.is_empty() {
        return Some(Path::new(""));
    }
    let tail = tail.strip_prefix(b"/")?;
    let start = tail.iter().position(|&b| b != b'/').unwrap_or(tail.len());
    Some(Path::new(std::ffi::OsStr::from_bytes(&tail[start..])))
}

/// `_model_id_from_path(model_path)`: use the last two components as `<Org>/<Name>`.
pub fn model_id_from_path(model_path: &Record) -> Res<Record> {
    Ok(crate::operation_record::os_value(model_id_of(&path_of(
        model_path, "rstrip",
    )?)))
}

fn model_id_of(path: &Path) -> std::ffi::OsString {
    use std::os::unix::ffi::OsStrExt;
    let value = path.as_os_str();
    let mut parts = value
        .as_bytes()
        .rsplit(|&byte| byte == b'/')
        .filter(|part| !part.is_empty());
    match (parts.next(), parts.next()) {
        (Some(name), Some(org)) => {
            let mut id = std::ffi::OsStr::from_bytes(org).to_owned();
            id.push("/");
            id.push(std::ffi::OsStr::from_bytes(name));
            id
        }
        (Some(name), None) => std::ffi::OsStr::from_bytes(name).to_owned(),
        _ => value.to_owned(),
    }
}

/// `_read_safetensors_header(st_path)`: the header JSON of a safetensors file, or `None` for any problem reading it
/// (short file, length beyond the cap or the file, undecodable or invalid JSON). A header that is not an object is
/// returned as it is.
pub fn read_safetensors_header(st_path: &Record) -> Res<Option<Record>> {
    read_header_value(&model_path(ModelValue::Wire(st_path), false)?)
        .map(|header| header.map(ModelJson::into_record))
}

fn read_header_value(path: &Path) -> Res<Option<ModelJson>> {
    let soft = |failure: Error| {
        if is_os_value_or_struct_error(failure.kind()) {
            Ok(None)
        } else {
            Err(failure)
        }
    };
    let mut file = match open_binary(path) {
        Ok(file) => file,
        Err(failure) => return soft(failure),
    };
    let length_bytes = match read_up_to(&mut file, 8) {
        Ok(bytes) => bytes,
        Err(failure) => return soft(failure),
    };
    if length_bytes.len() != 8 {
        return Ok(None);
    }
    let header_len = u64::from_le_bytes(length_bytes.as_slice().try_into().expect("8 bytes"));
    let size = match handle_size(&file) {
        Ok(size) => size,
        Err(failure) => return soft(failure),
    };
    if header_len > SAFETENSORS_MAX_HEADER || header_len > size.saturating_sub(8) {
        return Ok(None);
    }
    let header_bytes = match read_up_to(&mut file, header_len) {
        Ok(bytes) => bytes,
        Err(failure) => return soft(failure),
    };
    if header_bytes.len() as u64 != header_len {
        return Ok(None);
    }
    match model_json_from_utf8(&header_bytes) {
        Ok(value) => Ok(Some(value)),
        Err(failure) => soft(failure),
    }
}

/// `int(d)` for one shape entry, `0` when `int()` raises `TypeError`/`ValueError` (the loop stops there).
fn numel_of<'a>(shape: impl Iterator<Item = ModelValue<'a>>) -> Res<BigInt> {
    let mut numel = BigInt::from(1);
    for dimension in shape {
        match dimension.int() {
            Ok(value) => numel *= value,
            Err(failure) if is_type_or_value_error(failure.kind()) => return Ok(BigInt::zero()),
            Err(failure) => return Err(failure),
        }
    }
    Ok(numel)
}

/// `_measure_disk_dtype(st_path)`: `(dtype, disk_bpw)` of the largest tensor (elements x bytes) of the header, or
/// `(None, None)`.
pub fn measure_disk_dtype(st_path: &Record) -> Res<(Option<Record>, Option<f64>)> {
    measure_disk_dtype_at(&model_path(ModelValue::Wire(st_path), false)?)
}

fn measure_disk_dtype_at(st_path: &Path) -> Res<(Option<Record>, Option<f64>)> {
    let Some(header) = read_header_value(st_path)? else {
        return Ok((None, None));
    };
    if !header.value().is_truthy() {
        return Ok((None, None));
    }
    let mut best_dtype = None;
    let mut best_size = BigInt::from(-1);
    for (name, meta) in header.value().mapping("items")?.iter() {
        if name.as_str().eq(&Some("__metadata__")) {
            continue;
        }
        let Some(meta) = meta.object() else {
            continue;
        };
        let dtype = meta.get("dtype").unwrap_or(ModelValue::NULL);
        let Some(shape) = meta.get("shape").and_then(ModelValue::array) else {
            continue;
        };
        if !dtype.is_truthy() {
            continue;
        }
        let numel = numel_of(shape)?;
        let size = numel * BigInt::from(elem_bits_of(dtype)?);
        if size > best_size {
            best_size = size;
            best_dtype = Some(dtype);
        }
    }
    match best_dtype {
        None => Ok((None, None)),
        Some(dtype) => {
            let bpw = dtype
                .text()
                .and_then(|text| text.as_str().and_then(crate::dtype_bytes::header_weight_bpw));
            Ok((Some(dtype.to_record()), bpw))
        }
    }
}

pub(crate) const INDEX_NAME: &str = "model.safetensors.index.json";

/// The weight map of an index file, as `idx.get("weight_map")` after `json.load` (the index itself may be any JSON value;
/// a value that is not an object has no `get`).
pub(crate) fn read_shard_index(path: &Path) -> Res<ModelJson> {
    let index = read_model_json(path)?;
    index.value().mapping("get")?;
    Ok(index)
}

/// `sorted(set(values))` of the values of a weight map: unhashable values and unorderable mixes are `TypeError`s.
fn weight_map_of(index: &ModelJson) -> Option<ModelObject<'_>> {
    index
        .value()
        .object()?
        .get("weight_map")?
        .object()
        .filter(|map| !map.is_empty())
}

fn distinct_shard_names(weight_map: ModelObject<'_>) -> Res<Vec<PathBuf>> {
    if let ModelObject::Native(map) = weight_map {
        if let Some(mut shards) = map.values().map(Value::as_str).collect::<Option<Vec<_>>>() {
            shards.sort_unstable();
            shards.dedup();
            return Ok(shards.into_iter().map(PathBuf::from).collect());
        }
    }
    // Malformed indexes exposed hashing and sorting errors before path validation.
    let mut distinct = KeyMap::new();
    for (_, value) in weight_map.iter() {
        let key = ModelKey::from_open_json(value)?;
        distinct.entry_model(&key, || value);
    }
    let values: Vec<_> = distinct.iter().map(|(_, value)| *value).collect();
    sort_indices(values.len(), &|left, right| {
        model_key_less(values[left], values[right])
    })?
    .into_iter()
    .map(|index| model_path(values[index], true))
    .collect()
}

fn model_key_less(left: ModelValue<'_>, right: ModelValue<'_>) -> Res<bool> {
    if let (Some(left), Some(right)) = (left.text(), right.text()) {
        return Ok(compare_text(&String::from(left), &String::from(right)).is_lt());
    }
    match (
        left.integer(),
        left.floating(),
        right.integer(),
        right.floating(),
    ) {
        (Some(a), _, Some(b), _) => Ok(a < b),
        (Some(a), _, _, Some(b)) => {
            Ok(
                crate::operation_record::compare_integer(&Record::Float(b), &a, ">")?
                    .is_some_and(|order| order.is_gt()),
            )
        }
        (_, Some(a), Some(b), _) => {
            Ok(
                crate::operation_record::compare_integer(&Record::Float(a), &b, "<")?
                    .is_some_and(|order| order.is_lt()),
            )
        }
        (_, Some(a), _, Some(b)) => Ok(a < b),
        _ => Err(Error::new(
            ErrorKind::Type,
            format!(
                "'<' not supported between instances of '{}' and '{}'",
                left.type_name(),
                right.type_name()
            ),
        )),
    }
}

fn sorted_paths(mut items: Vec<PathBuf>) -> Vec<PathBuf> {
    items.sort_by(|a, b| a.as_os_str().cmp(b.as_os_str()));
    items
}

/// The ordered, deduplicated joined paths used for ordinary header counts
/// and dtype inspection. Callers choose whether every path must exist.
pub(crate) fn indexed_shard_paths(dir: &Path, index: &Path) -> Res<Option<Vec<PathBuf>>> {
    let index = read_shard_index(index)?;
    let Some(map) = weight_map_of(&index) else {
        return Ok(None);
    };
    let mut paths = Vec::new();
    for (_, shard) in map.iter() {
        let path = match shard.text() {
            Some(_) => join(dir, model_path(shard, true)?),
            None => join(dir, &model_path(shard, true)?),
        };
        if !paths.contains(&path) {
            paths.push(path);
        }
    }
    Ok(Some(sorted_paths(paths)))
}

fn caught_by_reader(failure: &Error) -> bool {
    // `except (OSError, ValueError, json.JSONDecodeError)`
    crate::model_dyn::is_os_error(failure.kind())
        || crate::model_dyn::is_value_error(failure.kind())
}

/// `_native_weight_bytes(host_path, warnings)`: the bytes of the files the loader will really read, in this order of
/// authority: the shards the index names, all `*.safetensors`, all `*.bin`; `None` with a warning when there are none.
pub fn native_weight_bytes(host_path: &Record, warnings: &mut Warnings<'_>) -> Res<Option<BigInt>> {
    native_weight_bytes_at(&model_path(ModelValue::Wire(host_path), true)?, |warning| {
        warnings.push(warning)
    })
}

pub(crate) fn native_weight_bytes_at(
    host: &Path,
    mut warn: impl FnMut(String) -> Res<()>,
) -> Res<Option<BigInt>> {
    let index_path = join(host, INDEX_NAME);
    if is_file(&index_path) {
        let attempt = (|| -> Res<Option<BigInt>> {
            let index = read_shard_index(&index_path)?;
            let Some(map) = weight_map_of(&index) else {
                return Ok(None);
            };
            let shards = distinct_shard_names(map)?;
            let paths: Vec<PathBuf> = shards.iter().map(|shard| join(host, shard)).collect();
            let missing: Vec<_> = shards
                .iter()
                .zip(&paths)
                .filter(|(_, path)| !is_file(path))
                .map(|(shard, _)| shard)
                .collect();
            if !missing.is_empty() {
                warn(
                    Message::new()
                        .lit("index weight_map 참조 샤드 ")
                        .count(missing.len())
                        .lit("개 부재(예: ")
                        .path(missing[0])
                        .lit(") → 글롭 폴백")
                        .done(),
                )?;
                return Ok(None);
            }
            let mut real = BigInt::zero();
            for path in &paths {
                real += file_size(path)?;
            }
            let total = match index.value().mapping("get")?.get("metadata") {
                Some(metadata) => metadata
                    .mapping("get")?
                    .get("total_size")
                    .unwrap_or(ModelValue::NULL),
                None => ModelValue::NULL,
            };
            if real.is_zero() {
                return Ok(Some(real));
            }
            let (total_float, total_integer) = match (total.integer(), total.floating()) {
                (Some(integer), _) if integer > BigInt::zero() => {
                    (crate::pyexpr::float_of_int(&integer)?, Some(integer))
                }
                (_, Some(number)) if number > 0.0 => (number, None),
                _ => return Ok(Some(real)),
            };
            let ratio = total_float / int_over_float(&real, 1.0)?;
            if !(0.9..=1.1).contains(&ratio) {
                let gib = BigInt::from(1u64 << 30);
                let total_gib = match total_integer {
                    Some(integer) => crate::model_dyn::int_over_int(&integer, &gib)?,
                    None => total_float / (1u64 << 30) as f64,
                };
                let real_gib = crate::model_dyn::int_over_int(&real, &gib)?;
                warn(
                    Message::new()
                        .lit("index metadata.total_size=")
                        .text(&fixed(total_gib, 2))
                        .lit(" GiB 가 실제 샤드 합 ")
                        .text(&fixed(real_gib, 2))
                        .lit(" GiB 의 ")
                        .text(&fixed(ratio, 2))
                        .lit("배 — 발행자가 다른 dtype 기준으로 적은 값이다. 실제 파일 크기를 채택한다.")
                        .done(),
                )?;
            }
            Ok(Some(real))
        })();
        match attempt {
            Ok(Some(real)) => return Ok(Some(real)),
            Ok(None) => {}
            Err(failure) if caught_by_reader(&failure) => {
                warn(
                    ("model.safetensors.index.json 읽기 실패 → 파일 크기 합으로 폴백").to_owned(),
                )?;
            }
            Err(failure) => return Err(failure),
        }
    }
    let sum_sizes = |paths: &[PathBuf]| -> Res<BigInt> {
        let mut total = BigInt::zero();
        for path in paths {
            total += file_size(path)?;
        }
        Ok(total)
    };
    let safetensors = sorted_paths(entries_ending_with(host, ".safetensors"));
    if !safetensors.is_empty() {
        match sum_sizes(&safetensors) {
            Ok(total) => return Ok(Some(total)),
            Err(failure) if crate::model_dyn::is_os_error(failure.kind()) => {
                warn(
                    Message::new()
                        .lit("*.safetensors 크기 합 실패: ")
                        .text(&failure.message())
                        .done(),
                )?;
            }
            Err(failure) => return Err(failure),
        }
    }
    let bins = sorted_paths(entries_ending_with(host, ".bin"));
    if !bins.is_empty() {
        match sum_sizes(&bins) {
            Ok(total) => return Ok(Some(total)),
            Err(failure) if crate::model_dyn::is_os_error(failure.kind()) => {
                warn(
                    Message::new()
                        .lit("*.bin 크기 합 실패: ")
                        .text(&failure.message())
                        .done(),
                )?;
            }
            Err(failure) => return Err(failure),
        }
    }
    warn(
        ("weight 파일(*.safetensors/*.bin/index.json)을 찾지 못함 → native_weight_bytes=None")
            .to_owned(),
    )?;
    Ok(None)
}

/// `'%.{places}f' % number`.
pub fn fixed(number: f64, places: u32) -> String {
    (agent_runtime_support::repr_text::format_fixed_decimal(number, places)).to_string()
}

/// Whether `name` matches the original's pattern for `mechanism` anywhere (`re.search`): the pattern's literal head, for
/// `ple_mmap` one or more Unicode decimal digits and `.weight`, for `engram_file` `weight` or `scale`, then `$` (the end, or
/// before a final newline).
pub fn matches_offload_pattern(mechanism: &str, name: &str) -> bool {
    let points = name.chars().map(u32::from).collect::<Vec<_>>();
    let literal = |text: &str| -> Vec<u32> { text.chars().map(u32::from).collect() };
    let at_end = |index: usize| {
        index == points.len() || (index + 1 == points.len() && points[index] == 0x0A)
    };
    let (head, tails): (Vec<u32>, Vec<Vec<u32>>) = match mechanism {
        "ple_mmap" => (
            literal(".ple.ple_embedding.ngram_embedding.shard_"),
            vec![literal(".weight")],
        ),
        _ => (
            literal(".engram.embed."),
            vec![literal("weight"), literal("scale")],
        ),
    };
    for start in 0..points.len() {
        if !points[start..].starts_with(&head) {
            continue;
        }
        let mut index = start + head.len();
        if mechanism == "ple_mmap" {
            let first = index;
            while index < points.len()
                && char::from_u32(points[index]).is_some_and(decimal::is_decimal)
            {
                index += 1;
            }
            if index == first {
                continue;
            }
        }
        for tail in &tails {
            if points[index..].starts_with(tail) && at_end(index + tail.len()) {
                return true;
            }
        }
    }
    false
}

/// `offloadable_weight_bytes(host_path, mechanism, warnings)`: the bytes `mechanism` takes out of residency, read from the
/// index and the headers only. `None` = could not be computed (never corrected by a guess), `0` = computed, none present.
pub fn offloadable_weight_bytes(
    host_path: &Record,
    mechanism: &Record,
    warnings: &mut Warnings<'_>,
) -> Res<Option<BigInt>> {
    ensure_hashable(mechanism)?;
    let known = match mechanism {
        Record::String(text) => MMAP_OFFLOADABLE_PATTERNS
            .iter()
            .find(|(name, _)| text.as_str() == Some(name))
            .map(|&(name, _)| name),
        _ => None,
    };
    let Some(known) = known else {
        warnings.push(
            Message::new()
                .lit("mmap 기구 '")
                .text(&display(mechanism))
                .lit("' 이 닫힌 목록에 없다 → 보정 0(추측 ✗)")
                .done(),
        )?;
        return Ok(None);
    };
    let host = model_path(ModelValue::Wire(host_path), true)?;
    let index_path = join(&host, INDEX_NAME);
    if !is_file(&index_path) {
        warnings.push(("index.json 부재 → mmap 오프로드 바이트 산출 불가(보정 ✗)").to_owned())?;
        return Ok(None);
    }
    let index = match read_shard_index(&index_path) {
        Ok(index) => index,
        Err(failure)
            if crate::model_dyn::is_os_error(failure.kind())
                || crate::model_dyn::is_value_error(failure.kind()) =>
        {
            warnings.push(
                Message::new()
                    .lit("index.json 읽기 실패 → mmap 오프로드 산출 불가: ")
                    .text(&failure.message())
                    .done(),
            )?;
            return Ok(None);
        }
        Err(failure) => return Err(failure),
    };
    let Some(map) = weight_map_of(&index) else {
        warnings.push("weight_map 이 비었다 → mmap 오프로드 산출 불가(보정 ✗)".to_owned())?;
        return Ok(None);
    };
    let mut by_shard = KeyMap::new();
    for (name, shard) in map.iter() {
        let name = String::from(name);
        if matches_offload_pattern(known, &name) {
            let key = ModelKey::from_open_json(shard)?;
            by_shard
                .entry_model(&key, || (shard, Vec::new()))
                .1
                .push(name);
        }
    }
    if by_shard.is_empty() {
        return Ok(Some(BigInt::zero()));
    }
    let mut total = BigInt::zero();
    for (_, (shard, names)) in by_shard.iter() {
        let path = join(&host, &model_path(*shard, true)?);
        let header = read_unbounded_header(&path);
        let header = match header {
            Ok(header) => header,
            Err(failure) if is_os_value_or_struct_error(failure.kind()) => {
                warnings.push(
                    Message::new()
                        .lit("샤드 헤더 읽기 실패(")
                        .field(*shard)
                        .lit(") → mmap 오프로드 산출 불가: ")
                        .text(&failure.message())
                        .done(),
                )?;
                return Ok(None);
            }
            Err(failure) => return Err(failure),
        };
        for name in names {
            let entry = {
                header
                    .value()
                    .mapping("get")?
                    .get(name)
                    .filter(|value| value.is_truthy())
            };
            let offsets = match entry {
                None => None,
                Some(entry) => entry
                    .mapping("get")?
                    .get("data_offsets")
                    .and_then(ModelValue::array),
            };
            match offsets {
                Some(mut offsets) if offsets.len() == 2 => {
                    let start = offsets.next().expect("first offset");
                    let stop = offsets.next().expect("second offset");
                    total += stop.int()? - start.int()?;
                }
                _ => {
                    warnings.push(
                        Message::new()
                            .text(name)
                            .lit(": data_offsets 부재 → mmap 오프로드 산출 불가")
                            .done(),
                    )?;
                    return Ok(None);
                }
            }
        }
    }
    Ok(Some(total))
}

/// `_largest_safetensors(host_path)`: the largest `*.safetensors` file in directory order (the first of equals), or `None`.
pub fn largest_safetensors(host_path: &Record) -> Res<Option<PathBuf>> {
    largest_safetensors_at(&model_path(ModelValue::Wire(host_path), true)?)
}

fn largest_safetensors_at(host: &Path) -> Res<Option<PathBuf>> {
    let files = entries_ending_with(host, ".safetensors");
    if files.is_empty() {
        return Ok(None);
    }
    let mut best: Option<(u64, &PathBuf)> = None;
    for file in &files {
        match file_size(file) {
            Ok(size) => {
                if best.is_none_or(|(held, _)| size > held) {
                    best = Some((size, file));
                }
            }
            Err(failure) if crate::model_dyn::is_os_error(failure.kind()) => return Ok(None),
            Err(failure) => return Err(failure),
        }
    }
    Ok(best.map(|(_, file)| file.clone()))
}

/// `_count_params_from_headers(host_path)`: the sum of `numel` over the headers of the canonical shards (the index's, else
/// every `*.safetensors`); `None` when a shard header cannot be read or the sum is not positive.
pub fn count_params_from_headers(host_path: &Record) -> Res<Option<BigInt>> {
    count_params_from_headers_at(&model_path(ModelValue::Wire(host_path), true)?)
}

fn count_params_from_headers_at(host: &Path) -> Res<Option<BigInt>> {
    let index_path = join(host, INDEX_NAME);
    let mut referenced: Option<Vec<PathBuf>> = None;
    if is_file(&index_path) {
        referenced = match indexed_shard_paths(host, &index_path) {
            Ok(files) => files,
            Err(failure) if caught_by_reader(&failure) => None,
            Err(failure) => return Err(failure),
        };
    }
    let files = match referenced {
        Some(files) if !files.is_empty() => files,
        _ => sorted_paths(entries_ending_with(host, ".safetensors")),
    };
    if files.is_empty() {
        return Ok(None);
    }
    let mut total = BigInt::zero();
    for path in &files {
        let Some(header) = read_header_value(path)? else {
            return Ok(None);
        };
        if !header.value().is_truthy() {
            return Ok(None);
        }
        for (name, meta) in header.value().mapping("items")?.iter() {
            if name.as_str().eq(&Some("__metadata__")) {
                continue;
            }
            let Some(meta) = meta.object() else {
                continue;
            };
            let Some(shape) = meta.get("shape").and_then(ModelValue::array) else {
                continue;
            };
            total += numel_of(shape)?;
        }
    }
    Ok(if total > BigInt::zero() {
        Some(total)
    } else {
        None
    })
}

fn mxfp4_failure(reason: &str) -> Error {
    let mut message = "MXFP4_HEADER_LAYOUT_UNSUPPORTED: ".to_owned();
    message.push_str(reason);
    Error::new(ErrorKind::Value, message)
}

/// `fail(f"{prefix}{exc}")` for a caught exception.
fn mxfp4_rewrap(prefix: &str, caught: &Error) -> Error {
    let mut reason = prefix.to_owned();
    reason.push_str(&caught.message());
    mxfp4_failure(&reason)
}

struct Tensor {
    name: String,
    dtype: &'static str,
    shape: Vec<BigInt>,
    numel: BigInt,
}

pub(crate) fn is_expert_tensor(name: ModelString<'_>) -> bool {
    let lower = name.to_string().to_lowercase();
    lower.contains("expert") && !lower.contains("shared")
}

pub(crate) struct Mxfp4Count {
    num_shards: usize,
    tensor_count: usize,
    logical_params: BigInt,
    unpacked: BigInt,
    packed: BigInt,
    scales: BigInt,
    storage_numel: BigInt,
    payload_bytes: BigInt,
    file_bytes: BigInt,
    pairs: usize,
    expert_pairs: usize,
}

impl Mxfp4Count {
    pub(crate) fn has_experts(&self) -> bool {
        self.expert_pairs != 0
    }

    pub(crate) fn into_record(self) -> Members {
        let mut out = Members::new();
        out.set("format", string("mxfp4-blocks16-u8-scales-u8"));
        out.set("num_shards", integer(BigInt::from(self.num_shards)));
        out.set("tensor_count", integer(BigInt::from(self.tensor_count)));
        out.set("logical_params", integer(self.logical_params));
        out.set("unpacked_params", integer(self.unpacked));
        out.set("packed_storage_numel", integer(self.packed));
        out.set("scale_metadata_numel", integer(self.scales));
        out.set("storage_numel", integer(self.storage_numel));
        out.set("payload_bytes", integer(self.payload_bytes));
        out.set("file_bytes", integer(self.file_bytes));
        out.set("packed_tensor_count", integer(BigInt::from(self.pairs)));
        out.set(
            "packed_expert_tensor_count",
            integer(BigInt::from(self.expert_pairs)),
        );
        out
    }
}

/// `count_mxfp4_params(host_path)`: validates the headers of an explicitly declared MXFP4 checkpoint (every shard, every
/// tensor, offsets, payload coverage, blocks/scales pairing) and counts logical parameters; any unsupported structure is a
/// `ValueError` starting with `MXFP4_HEADER_LAYOUT_UNSUPPORTED`. Repeated JSON keys are rejected at every object level.
pub fn count_mxfp4_params(host_path: &Record) -> Res<Members> {
    count_mxfp4_at(&model_path(ModelValue::Wire(host_path), true)?).map(Mxfp4Count::into_record)
}

pub(crate) fn count_mxfp4_at(host: &Path) -> Res<Mxfp4Count> {
    let index_path = join(host, INDEX_NAME);
    let float_types = ["BF16", "F16", "F32", "F64"];
    let mut weight_map = None;
    let index;
    let files: Vec<PathBuf> = if exists(&index_path) {
        let loaded = read_unique_model_json(&index_path).and_then(|index| {
            index.value().mapping("get")?;
            Ok(index)
        });
        index = match loaded {
            Ok(map) => map,
            Err(failure)
                if crate::model_dyn::is_os_error(failure.kind())
                    || crate::model_dyn::is_value_error(failure.kind())
                    || failure.kind() == ErrorKind::Attribute =>
            {
                return Err(mxfp4_rewrap("index 읽기 실패: ", &failure));
            }
            Err(failure) => return Err(failure),
        };
        let Some(map) = weight_map_of(&index) else {
            return Err(mxfp4_failure("index weight_map 부재/부정합"));
        };
        let mut shards = Vec::new();
        for (key, value) in map.iter() {
            let shard = model_path(value, true).ok().filter(|name| {
                basename(name) == name.as_os_str()
                    && name
                        .as_os_str()
                        .as_encoded_bytes()
                        .ends_with(b".safetensors")
            });
            let Some(shard) = shard.filter(|_| !key.as_str().eq(&Some(""))) else {
                return Err(mxfp4_failure("index 텐서/샤드 이름 부정합"));
            };
            shards.push(shard);
        }
        weight_map = Some(map);
        shards.sort_unstable_by(|a, b| a.as_os_str().cmp(b.as_os_str()));
        shards.dedup();
        shards
    } else {
        let listed: Vec<PathBuf> = entries_ending_with(host, ".safetensors")
            .iter()
            .map(|path| PathBuf::from(basename(path)))
            .collect();
        sorted_paths(listed)
    };
    if files.is_empty() {
        return Err(mxfp4_failure("정본 safetensors 샤드 부재"));
    }
    let mut tensors: Vec<Tensor> = Vec::new();
    let mut positions = std::collections::HashMap::new();
    let (mut payload_bytes, mut file_bytes, mut storage_numel) =
        (BigInt::zero(), BigInt::zero(), BigInt::zero());
    for shard in &files {
        let path = join(host, shard);
        let prefix = {
            let mut text = crate::model_files::os_display(shard.as_os_str()).into_owned();
            text.push_str(": 헤더 읽기 실패: ");
            text
        };
        let read = (|| -> Res<(u64, u64, ModelJson)> {
            let size = file_size(&path)?;
            let mut file = open_binary(&path)?;
            let length = read_up_to(&mut file, 8)?;
            if length.len() != 8 {
                return Err(Error::new(
                    ErrorKind::BinaryLayout,
                    "unpack requires a buffer of 8 bytes",
                ));
            }
            let n = u64::from_le_bytes(length.as_slice().try_into().expect("8 bytes"));
            if n > SAFETENSORS_MAX_HEADER || size < 8 || n > size - 8 {
                return Err(mxfp4_failure(
                    &Message::new()
                        .path(shard)
                        .lit(": 헤더가 크기 상한/파일 경계를 초과")
                        .done(),
                ));
            }
            let bytes = read_up_to(&mut file, n)?;
            Ok((size, n, loads_header_unique(&bytes)?))
        })();
        let (size, n, header) = match read {
            Ok(parts) => parts,
            Err(failure) if is_os_value_or_struct_error(failure.kind()) => {
                return Err(mxfp4_rewrap(&prefix, &failure));
            }
            Err(failure) => return Err(failure),
        };
        let Some(header) = header.value().object() else {
            return Err(mxfp4_failure(
                &Message::new().path(shard).lit(": 헤더 객체 부재").done(),
            ));
        };
        let limit = i128::from(size) - 8 - i128::from(n);
        let mut spans: Vec<(BigInt, BigInt)> = Vec::new();
        for (name, meta) in header.iter() {
            if name.as_str().eq(&Some("__metadata__")) {
                continue;
            }
            let name = String::from(name);
            let Some(meta) = meta.object().filter(|_| {
                !positions.contains_key(&name.chars().map(u32::from).collect::<Vec<_>>())
            }) else {
                return Err(mxfp4_failure(
                    &Message::new()
                        .text(&name)
                        .lit(": 중복 텐서/헤더 부정합")
                        .done(),
                ));
            };
            if let Some(weight_map) = weight_map {
                if !weight_map
                    .get(&name)
                    .and_then(ModelValue::text)
                    .is_some_and(|held| String::from(held) == *shard)
                {
                    return Err(mxfp4_failure(
                        &Message::new()
                            .text(&name)
                            .lit(": index와 실제 샤드 불일치")
                            .done(),
                    ));
                }
            }
            let dtype = meta.get("dtype").unwrap_or(ModelValue::NULL);
            let dt = dtype.text().and_then(|text| {
                float_types
                    .iter()
                    .chain(["U8"].iter())
                    .find(|name| text.as_str().eq(&Some(name)))
                    .copied()
            });
            let Some(dt) = dt else {
                return Err(mxfp4_failure(
                    &Message::new()
                        .text(&name)
                        .lit(": 미지원 dtype ")
                        .lit(&dtype.to_record().repr())
                        .done(),
                ));
            };
            let shape_values: Option<Vec<BigInt>> = meta
                .get("shape")
                .and_then(ModelValue::array)
                .and_then(|shape| {
                    shape
                        .map(|d| d.strict_integer().filter(|number| number > &BigInt::zero()))
                        .collect()
                });
            let Some(shape_values) = shape_values else {
                return Err(mxfp4_failure(
                    &Message::new().text(&name).lit(": shape 부정합").done(),
                ));
            };
            let mut numel = BigInt::from(1);
            for d in &shape_values {
                numel *= d;
            }
            // `dt` is one of the float types or U8 checked above: every one is a whole-byte row of the dtype table.
            let elem = BigInt::from(
                crate::dtype_bytes::header_bits(dt)
                    .map(|bits| bits / 8)
                    .ok_or_else(|| mxfp4_failure(&format!("{name}: dtype {dt} 가 dtype 표에 없다")))?,
            );
            let span = meta
                .get("data_offsets")
                .and_then(ModelValue::array)
                .filter(|pair| pair.len() == 2)
                .and_then(|mut pair| {
                    let start = pair.next()?.strict_integer()?;
                    let stop = pair.next()?.strict_integer()?;
                    Some((start, stop))
                })
                .filter(|(start, stop)| {
                    start >= &BigInt::zero()
                        && stop >= &BigInt::zero()
                        && stop - start == &numel * &elem
                        && stop.to_i128().is_some_and(|stop| stop <= limit)
                });
            let Some(span) = span else {
                return Err(mxfp4_failure(
                    &Message::new()
                        .text(&name)
                        .lit(": dtype/shape/offset/파일 경계 불일치")
                        .done(),
                ));
            };
            spans.push(span);
            storage_numel += &numel;
            positions.insert(
                name.chars().map(u32::from).collect::<Vec<_>>(),
                tensors.len(),
            );
            tensors.push(Tensor {
                name,
                dtype: dt,
                shape: shape_values,
                numel,
            });
        }
        let mut end = BigInt::zero();
        spans.sort();
        for (start, stop) in spans {
            if start != end {
                return Err(mxfp4_failure(
                    &Message::new()
                        .path(shard)
                        .lit(": payload 중복/빈 구간")
                        .done(),
                ));
            }
            end = stop;
        }
        if end.to_i128() != Some(limit) {
            return Err(mxfp4_failure(
                &Message::new()
                    .path(shard)
                    .lit(": payload와 헤더 크기 불일치")
                    .done(),
            ));
        }
        payload_bytes += end;
        file_bytes += size;
    }
    if let Some(map) = weight_map {
        let declared_all_present = map.len() == tensors.len()
            && map.iter().all(|(key, _)| {
                positions
                    .contains_key(&String::from(key).chars().map(u32::from).collect::<Vec<_>>())
            });
        if !declared_all_present {
            return Err(mxfp4_failure("index가 선언한 텐서 누락"));
        }
    }
    let (mut unpacked, mut packed, mut scales) = (BigInt::zero(), BigInt::zero(), BigInt::zero());
    let (mut pairs, mut expert_pairs) = (0usize, 0usize);
    let mut consumed = std::collections::HashSet::new();
    for tensor in &tensors {
        let suffix = ["_blocks", ".blocks"]
            .into_iter()
            .find(|suffix| (tensor.name).ends_with(suffix));
        let Some(suffix) = suffix else {
            continue;
        };
        let stem_end = tensor.name.chars().map(u32::from).count() - suffix.len();
        let mut scale_name = crate::pyexpr::points_to_text(
            tensor.name.chars().map(u32::from).collect::<Vec<_>>()[..stem_end].to_vec(),
        );
        scale_name.push_str(if suffix == "_blocks" {
            "_scales"
        } else {
            ".scales"
        });
        let scale = positions
            .get(&scale_name.chars().map(u32::from).collect::<Vec<_>>())
            .map(|&at| &tensors[at]);
        let paired = tensor.dtype == "U8"
            && tensor.shape.len() >= 2
            && tensor.shape[tensor.shape.len() - 1] == BigInt::from(16)
            && scale.is_some_and(|scale| {
                scale.dtype == "U8" && scale.shape[..] == tensor.shape[..tensor.shape.len() - 1]
            });
        let Some(scale) = scale.filter(|_| paired) else {
            return Err(mxfp4_failure(
                &Message::new()
                    .text(&tensor.name)
                    .lit(": U8 blocks[...,16]/scales[...] 쌍 부정합")
                    .done(),
            ));
        };
        consumed.insert(&tensor.name);
        consumed.insert(&scale.name);
        packed += &tensor.numel;
        scales += &scale.numel;
        pairs += 1;
        expert_pairs += usize::from(is_expert_tensor(ModelString::Native(&tensor.name)));
    }
    if pairs == 0 {
        return Err(mxfp4_failure("지원하는 blocks/scales 쌍 부재"));
    }
    for tensor in &tensors {
        if consumed.contains(&tensor.name) {
            continue;
        }
        if !float_types.contains(&tensor.dtype)
            || (tensor.name).ends_with("_scales")
            || (tensor.name).ends_with(".scales")
        {
            return Err(mxfp4_failure(
                &Message::new()
                    .text(&tensor.name)
                    .lit(": 미확인 packed 텐서/고아 scale")
                    .done(),
            ));
        }
        unpacked += &tensor.numel;
    }
    Ok(Mxfp4Count {
        num_shards: files.len(),
        tensor_count: tensors.len(),
        logical_params: &unpacked + BigInt::from(2) * &packed,
        unpacked,
        packed,
        scales,
        storage_numel,
        payload_bytes,
        file_bytes,
        pairs,
        expert_pairs,
    })
}

pub(crate) struct ParsedModel {
    host_path: PathBuf,
    pub(crate) model_id: String,
    model_type: ModelJson,
    architectures: ModelJson,
    is_moe: bool,
    native_dtype: ModelJson,
    pub(crate) serve_bpw: f64,
    disk_dtype: Option<Record>,
    disk_bpw: f64,
    pub(crate) prequantized: bool,
    pub(crate) quant_method: ModelJson,
    pub(crate) num_hidden_layers: ModelJson,
    kv: KvLayers,
    full_attention_interval: ModelJson,
    num_attention_heads: ModelJson,
    pub(crate) num_key_value_heads: ModelJson,
    pub(crate) head_dim: ModelJson,
    hidden_size: ModelJson,
    vocab_size: ModelJson,
    pub(crate) max_position_embeddings: ModelJson,
    num_experts: ModelJson,
    num_experts_per_tok: ModelJson,
    pub(crate) native_weight_bytes: Option<BigInt>,
    pub(crate) num_params: Option<BigInt>,
    weight_basis: Option<&'static str>,
    parameter_count: Option<Mxfp4Count>,
    pub(crate) warnings: Vec<String>,
    /// The RoPE effect on the context vLLM derives (`context_length`); `None` = `max_position_embeddings` as is.
    pub(crate) context_scaling: Option<crate::context_length::ContextScaling>,
    /// `quantization_config.config_groups.*.weights.num_bits` (the widest group), when the checkpoint declares it.
    pub(crate) checkpoint_weight_bits: Option<u32>,
    /// `quantization_config.kv_cache_scheme.num_bits`, when the checkpoint declares it.
    pub(crate) kv_scheme_bits: Option<u32>,
}

impl ParsedModel {
    pub(crate) fn is_hybrid(&self) -> bool {
        self.kv.is_hybrid
    }

    pub(crate) fn full_attention_layers(&self) -> Option<&BigInt> {
        self.kv.num_full.as_ref()
    }

    pub(crate) fn into_record(self, model_path: Record) -> Members {
        let model_id = match crate::operation_record::os_operand(&model_path) {
            Ok(Some(path)) if path.to_str().is_none() => {
                crate::operation_record::os_value(model_id_of(Path::new(&path)))
            }
            _ => string(&self.model_id),
        };
        let mut out = Members::new();
        out.set("model_path_container", model_path);
        out.set(
            "model_path_host",
            crate::operation_record::path_value(&self.host_path),
        );
        out.set("model_id", model_id);
        out.set("model_type", self.model_type.into_record());
        out.set("architectures", self.architectures.into_record());
        out.set("is_moe", Record::Bool(self.is_moe));
        out.set("native_dtype", self.native_dtype.into_record());
        out.set("serve_bpw", Record::Float(self.serve_bpw));
        out.set("disk_dtype", self.disk_dtype.unwrap_or(Record::Null));
        out.set("disk_bpw", Record::Float(self.disk_bpw));
        out.set("prequantized", Record::Bool(self.prequantized));
        out.set("quant_method_native", self.quant_method.into_record());
        out.set("num_hidden_layers", self.num_hidden_layers.into_record());
        out.set(
            "num_full_attention_layers",
            self.kv.num_full.map_or(Record::Null, integer),
        );
        out.set("is_hybrid", Record::Bool(self.kv.is_hybrid));
        out.set("layer_type_counts", layer_counts_record(self.kv.counts));
        out.set(
            "full_attention_interval",
            self.full_attention_interval.into_record(),
        );
        out.set(
            "num_attention_heads",
            self.num_attention_heads.into_record(),
        );
        out.set(
            "num_key_value_heads",
            self.num_key_value_heads.into_record(),
        );
        out.set("head_dim", self.head_dim.into_record());
        out.set("hidden_size", self.hidden_size.into_record());
        out.set("vocab_size", self.vocab_size.into_record());
        // Emitted only when RoPE changes the context, so an unscaled model keeps its record (plan_26120817 D5).
        if let (Some(scaling), Some(native)) = (
            self.context_scaling.as_ref(),
            self.max_position_embeddings.value().strict_integer(),
        ) {
            let (tokens, source) = scaling.apply(&native);
            out.set("derived_max_model_len", integer(tokens));
            out.set("derived_max_model_len_source", string(&source));
        }
        out.set(
            "max_position_embeddings",
            self.max_position_embeddings.into_record(),
        );
        out.set("num_experts", self.num_experts.into_record());
        out.set(
            "num_experts_per_tok",
            self.num_experts_per_tok.into_record(),
        );
        out.set(
            "native_weight_bytes",
            self.native_weight_bytes.map_or(Record::Null, integer),
        );
        out.set("num_params", self.num_params.map_or(Record::Null, integer));
        out.set(
            "weight_basis",
            self.weight_basis.map_or(Record::Null, string),
        );
        if let Some(count) = self.parameter_count {
            out.set("parameter_count", Record::Object(count.into_record()));
        }
        out.set(
            "warnings",
            Record::Array(
                self.warnings
                    .into_iter()
                    .map(|warning| crate::operation_record::string(&warning))
                    .collect(),
            ),
        );
        out
    }
}

/// `parse(model_path, nas_host_root=None, nas_container_root="/app/models")` (no default root · plan_26120817 D12): the normalised description of
/// a model directory's `config.json` and weights, with warnings for everything inferred or missing.
pub fn parse(
    model_path: &Record,
    nas_host_root: &Record,
    nas_container_root: &Record,
) -> Res<Members> {
    let host_path = resolve_host_path(model_path, nas_host_root, nas_container_root)?;
    let result = parse_config_at(&path_of(model_path, "startswith")?, host_path)?;
    Ok(result.into_record(model_path.clone()))
}

/// `nas_host_root` is `None` when the caller gave none: a host path parses as before, a container path is refused.
pub(crate) fn parse_at(
    model_path: &Path,
    nas_host_root: Option<&Path>,
    nas_container_root: &Path,
) -> Res<ParsedModel> {
    let host_path = match relative_model_path(model_path, nas_container_root) {
        None => model_path.to_owned(),
        Some(relative) => join(
            nas_host_root.ok_or_else(|| Error::new(ErrorKind::Value, NAS_ROOT_UNSET))?,
            relative,
        ),
    };
    parse_config_at(model_path, host_path)
}

pub(crate) fn parse_for_serving(
    model_path: ModelValue<'_>,
    nas_host_root: ModelValue<'_>,
    nas_container_root: ModelValue<'_>,
) -> Res<(PathBuf, ParsedModel)> {
    let model = model_path.to_record();
    let path = path_of(&model, "startswith")?;
    let host = resolve_host_path(
        &model,
        &nas_host_root.to_record(),
        &nas_container_root.to_record(),
    )?;
    let parsed = parse_config_at(&path, host)?;
    Ok((path, parsed))
}
/// Normalize a Mistral-native `params.json` into HuggingFace `config.json`-compatible keys
/// so deterministic VRAM estimation and recipe ranking work without a `config.json`.
fn normalize_mistral_params_json(raw: &ModelJson) -> Res<ModelJson> {
    let params = raw.value().mapping("get")?;
    let mut out = Map::new();
    let copy_int = |out: &mut Map<String, Value>, src_key: &str, dst_key: &str| {
        if let Some(v) = params.get(src_key).and_then(|x| x.integer()).and_then(|n| n.to_i64()) {
            out.insert(dst_key.to_owned(), Value::from(v));
        }
    };
    copy_int(&mut out, "dim", "hidden_size");
    copy_int(&mut out, "n_layers", "num_hidden_layers");
    copy_int(&mut out, "n_heads", "num_attention_heads");
    copy_int(&mut out, "n_kv_heads", "num_key_value_heads");
    copy_int(&mut out, "head_dim", "head_dim");
    copy_int(&mut out, "hidden_dim", "intermediate_size");
    copy_int(&mut out, "vocab_size", "vocab_size");
    copy_int(&mut out, "max_position_embeddings", "max_position_embeddings");

    out.insert("model_type".to_owned(), Value::from("mistral_params"));
    out.insert("torch_dtype".to_owned(), Value::from("bfloat16"));
    let has_vision = params.get("vision_encoder").is_some_and(|v| !v.is_null());
    let arch = if has_vision {
        "Mistral3ForConditionalGeneration"
    } else {
        "MistralForCausalLM"
    };
    out.insert("architectures".to_owned(), Value::Array(vec![Value::from(arch)]));

    let mut is_mxfp4 = false;
    if let Some(moe) = params.get("moe").and_then(ModelValue::object) {
        if let Some(n) = moe.get("num_experts").and_then(|x| x.integer()).and_then(|n| n.to_i64()) {
            out.insert("num_local_experts".to_owned(), Value::from(n));
        }
        if let Some(n) = moe.get("num_experts_per_tok").and_then(|x| x.integer()).and_then(|n| n.to_i64()) {
            out.insert("num_experts_per_tok".to_owned(), Value::from(n));
        }
        if let Some(fq) = moe.get("experts_fake_quant").and_then(ModelValue::text) {
            if fq.as_str().unwrap_or("").eq_ignore_ascii_case("mxfp4") {
                is_mxfp4 = true;
            }
        }
    }
    if let Some(conv) = params.get("converted").and_then(ModelValue::object) {
        if conv.get("PackMxfp4RoutedExperts").is_some_and(ModelValue::is_truthy) {
            is_mxfp4 = true;
        }
    }
    if let Some(pattern) = params.get("hybrid_layer_pattern").and_then(ModelValue::text) {
        let layers: Vec<Value> = pattern
            .as_str()
            .unwrap_or("")
            .chars()
            .map(|ch| match ch {
                '*' => Value::from("full_attention"),
                'E' => Value::from("moe"),
                '-' => Value::from("mlp"),
                _ => Value::from("linear_attention"),
            })
            .collect();
        if !layers.is_empty() {
            out.insert("layer_types".to_owned(), Value::Array(layers));
        }
    }
    let mut quant_method: Option<&str> = None;
    if let Some(q) = params.get("quantization").and_then(ModelValue::object) {
        if let Some(fmt) = q.get("qformat_weight").and_then(ModelValue::text) {
            if fmt.as_str().unwrap_or("").to_ascii_lowercase().contains("fp8") {
                quant_method = Some("fp8");
            }
        }
    }
    if quant_method.is_none() && is_mxfp4 {
        quant_method = Some("mxfp4");
    }
    if let Some(method) = quant_method {
        let mut qc = Map::new();
        qc.insert("quant_method".to_owned(), Value::from(method));
        out.insert("quantization_config".to_owned(), Value::Object(qc));
    }
    let json_text = Value::Object(out).to_string();
    model_json_from_text(&json_text)
}

fn parse_config_at(model_path: &Path, host_path: PathBuf) -> Res<ParsedModel> {
    let mut warnings = Vec::new();
    let mut note = |text| warnings.push(text);
    if !is_dir(&host_path) {
        return Err(Error::new(
            ErrorKind::FileNotFound,
            Message::new()
                .lit("모델 디렉토리 없음: ")
                .path(&host_path)
                .lit(" (컨테이너 경로 ")
                .path(model_path)
                .lit("). 폐쇄망 — 모델 자체 다운로드 금지. NAS에 사전 배치 후 재시도.")
                .done(),
        ));
    }
    let config_path = join(&host_path, "config.json");
    let params_path = join(&host_path, "params.json");
    let config_value = if is_file(&config_path) {
        read_model_json(&config_path)?
    } else if is_file(&params_path) {
        let raw_params = read_model_json(&params_path)?;
        let normalized = normalize_mistral_params_json(&raw_params)?;
        note(
            "config.json 부재 → Mistral params.json 정규화 (config-format=mistral · tokenizer-mode=mistral)"
                .to_owned(),
        );
        normalized
    } else {
        return Err(Error::new(
            ErrorKind::FileNotFound,
            Message::new()
                .lit("config.json 없음: ")
                .path(&config_path)
                .lit(". 폐쇄망 — 다운로드 금지. 중단·보고.")
                .done(),
        ));
    };
    let config = config_value.value().mapping("get")?;
    let ResolvedConfig {
        nested: text_config,
        key,
        remapped_from,
    } = resolve_text_config(
        |key| config.get(key).is_some(),
        |key| config.get(key).and_then(ModelValue::object),
    )?;
    if let Some(key) = key.filter(|key| *key != "text_config" || remapped_from.is_some()) {
        let source = remapped_from.unwrap_or(key);
        note(
            Message::new()
                .lit("텍스트 config ← '")
                .lit(source)
                .lit("'")
                .lit(if remapped_from.is_some() {
                    " (vLLM _CONFIG_ATTRS_MAPPING llm_config→text_config · transformers_utils/config.py:152)"
                } else {
                    " (transformers get_text_config · configuration_utils.py:1366)"
                })
                .done(),
        );
    }
    let from_config = |key: &str| config.get(key).unwrap_or(ModelValue::NULL);
    let from_text = |key: &str| text_config.and_then(|text| text.get(key));
    let field = |key: &str| from_text(key).unwrap_or_else(|| from_config(key));

    let hidden_size = field("hidden_size");
    let mut num_hidden_layers = field("num_hidden_layers");
    // plan_26111708 B L9: a NemotronH text config names its layers `layers_block_type` (transformers aliases `layer_types` to
    // it — `configuration_nemotron_h.py:84` attribute_map) and derives the layer count from its length (`num_hidden_layers`
    // property, `:229-235`); its legacy names (`mamba`, `attention`) are remapped as transformers remaps every config.
    let mut layer_types = field("layer_types");
    let inferred_layer_count;
    if layer_types.is_null() {
        let blocks = field("layers_block_type");
        if let Some(items) = blocks.array().filter(|items| items.len() != 0) {
            let count = items.len();
            layer_types = blocks;
            note("layer_types ← layers_block_type (transformers NemotronH attribute_map · configuration_nemotron_h.py:84)".to_owned());
            if num_hidden_layers.is_null() {
                inferred_layer_count = Value::from(count);
                num_hidden_layers = ModelValue::Native(&inferred_layer_count);
                note(
                    Message::new()
                        .lit("num_hidden_layers ← len(layers_block_type)=")
                        .count(count)
                        .lit(" (transformers NemotronH num_hidden_layers property · configuration_nemotron_h.py:229)")
                        .done(),
                );
            }
        }
    }
    let num_attention_heads = field("num_attention_heads");
    if hidden_size.is_null() {
        note("hidden_size 누락 (필수)".to_owned());
    }
    if num_hidden_layers.is_null() {
        note("num_hidden_layers 누락 (필수)".to_owned());
    }
    if num_attention_heads.is_null() {
        note("num_attention_heads 누락 (필수)".to_owned());
    }
    let mut num_key_value_heads = field("num_key_value_heads");
    if num_key_value_heads.is_null() {
        num_key_value_heads = num_attention_heads;
        if !num_attention_heads.is_null() {
            note(("num_key_value_heads 누락 → num_attention_heads 사용 (MHA 가정)").to_owned());
        }
    }
    let qk_nope_head_dim = field("qk_nope_head_dim");
    let qk_rope_head_dim = field("qk_rope_head_dim");
    let kv_lora_rank = field("kv_lora_rank");
    let is_mla =
        !qk_nope_head_dim.is_null() || !qk_rope_head_dim.is_null() || !kv_lora_rank.is_null();

    let mut head_dim = field("head_dim").to_owned();
    if head_dim.value().is_null() {
        if is_mla && !qk_nope_head_dim.is_null() && !qk_rope_head_dim.is_null() {
            let sum = qk_nope_head_dim.int()? + qk_rope_head_dim.int()?;
            head_dim = ModelJson::from_integer(sum);
            note(
                Message::new()
                    .lit("MLA 감지(qk_nope=")
                    .field(qk_nope_head_dim)
                    .lit(", qk_rope=")
                    .field(qk_rope_head_dim)
                    .lit(", kv_lora_rank=")
                    .field(kv_lora_rank)
                    .lit(") → head_dim=")
                    .field(head_dim.value())
                    .lit(" 사용. KV_cache 공식은 MLA 압축 KV 미반영 → 과대추정(보수적·OOM 안전)")
                    .done(),
            );
        } else if !hidden_size.is_null() && num_attention_heads.is_truthy() {
            head_dim = match (hidden_size.integer(), num_attention_heads.integer()) {
                (Some(size), Some(heads)) => {
                    ModelJson::from_integer(crate::model_dyn::int_floor_div(&size, &heads)?)
                }
                _ => crate::model_dyn::floor_div_fields(hidden_size, num_attention_heads)?,
            };
            if is_mla {
                note(
                    Message::new()
                        .lit("head_dim 누락 + MLA 신호(kv_lora_rank=")
                        .field(kv_lora_rank)
                        .lit(") 감지지만 qk_nope/qk_rope_head_dim 불완전 → hidden_size // num_attention_heads =")
                        .field(head_dim.value())
                        .lit(" 폴백(근거 약함, KV_cache 과대/오추정 가능)")
                        .done(),
                );
            } else {
                note("head_dim 누락 → hidden_size // num_attention_heads 사용".to_owned());
            }
        } else {
            note(("head_dim 누락 + hidden_size/num_attention_heads 부족 → 산출 불가").to_owned());
        }
    }

    let full_attention_interval = field("full_attention_interval");
    let mut kv = resolve_kv_layers_for(
        layer_types,
        num_hidden_layers,
        full_attention_interval,
        true,
    )?;
    for warning in kv.warnings.drain(..) {
        note(warning);
    }

    let vocab_size = field("vocab_size");
    if vocab_size.is_null() {
        note("vocab_size 누락".to_owned());
    }
    let max_position_embeddings = field("max_position_embeddings");
    if max_position_embeddings.is_null() {
        note("max_position_embeddings 누락".to_owned());
    }
    let truthy_text_or_config = |key| {
        from_text(key)
            .filter(|value| value.is_truthy())
            .unwrap_or_else(|| from_config(key))
    };
    let model_type = truthy_text_or_config("model_type");
    let architectures = truthy_text_or_config("architectures");

    let default_dtype = Value::from("bfloat16");
    let native_dtype = [
        config.get("torch_dtype"),
        config.get("dtype"),
        from_text("dtype"),
    ]
    .into_iter()
    .flatten()
    .find(|value| value.is_truthy())
    .or_else(|| from_text("torch_dtype"));
    let native_dtype = match native_dtype {
        Some(dtype) if !dtype.is_null() => dtype,
        _ => {
            note("torch_dtype/dtype 누락 → 'bfloat16' 기본 가정".to_owned());
            ModelValue::Native(&default_dtype)
        }
    };
    let (serve_bpw, dtype_warn) = quant_table::dtype_bpw_field(native_dtype)?;
    if let Some(warning) = dtype_warn {
        note((warning).to_owned());
    }
    let quant_config = from_config("quantization_config")
        .object()
        .or_else(|| from_text("quantization_config").and_then(ModelValue::object));
    let prequantized = quant_config.is_some();
    let quant_method = quant_config
        .and_then(|quant| quant.get("quant_method"))
        .unwrap_or(ModelValue::NULL);
    let (checkpoint_weight_bits, kv_scheme_bits) =
        quant_config.map_or((None, None), checkpoint_bits);
    let context_scaling = crate::context_length::rope_scaling(
        field("model_type"),
        ["rope_parameters", "rope_scaling"]
            .into_iter()
            .map(field)
            .find(|rope| rope.object().is_some())
            .unwrap_or(ModelValue::NULL),
        field("original_max_position_embeddings"),
    );

    let num_experts = ["num_experts", "num_local_experts", "n_routed_experts"]
        .into_iter()
        .map(field)
        .find(|count| !count.is_null())
        .unwrap_or(ModelValue::NULL);
    let num_experts_per_tok = field("num_experts_per_tok");
    let is_moe = !num_experts.is_null()
        || model_type
            .text()
            .is_some_and(|text| text.contains_lower("moe"));

    let parameter_count = if quant_method
        .text()
        .is_some_and(|text| text.as_str().eq(&Some("mxfp4")))
    {
        Some(count_mxfp4_at(&host_path)?)
    } else {
        None
    };
    let native_weight_bytes = native_weight_bytes_at(&host_path, |warning| {
        warnings.push(warning);
        Ok(())
    })?;
    let mut note = |text| warnings.push(text);

    let (disk_dtype, measured_bpw) = match largest_safetensors_at(&host_path)? {
        Some(largest) => measure_disk_dtype_at(&largest)?,
        None => (None, None),
    };
    let disk_bpw = match measured_bpw {
        Some(bpw) => bpw,
        None => {
            note(
                ("safetensors 헤더에서 disk dtype 실측 실패 → disk_bpw=serve_bpw 폴백").to_owned(),
            );
            serve_bpw
        }
    };
    let mut disk_native_mismatch = false;
    if let Some(dtype) = &disk_dtype {
        if (disk_bpw - serve_bpw).abs() > 1e-9 {
            disk_native_mismatch = true;
            note(
                Message::new()
                    .lit("disk_dtype(")
                    .text(&display(dtype))
                    .lit(", bpw=")
                    .float(disk_bpw)
                    .lit(") != native_dtype(")
                    .field(native_dtype)
                    .lit(", bpw=")
                    .float(serve_bpw)
                    .lit(") — 저장 정밀도 ≠ config dtype. ")
                    .lit(if parameter_count.is_some() {
                        "num_params 는 MXFP4 blocks/scales 논리 원소 검증값(미지원 구조는 중단)"
                    } else {
                        "num_params 는 헤더 numel 합(정확) 우선, 불가 시 보수적 bpw 폴백"
                    })
                    .done(),
            );
        }
    }

    let (num_params, weight_basis) = if let Some(count) = &parameter_count {
        (
            Some(count.logical_params.clone()),
            Some("safetensors_mxfp4_logical_numel(exact)"),
        )
    } else if let Some(native) = native_weight_bytes.as_ref() {
        let (count, basis) = if prequantized {
            let quant_method = quant_method.to_record();
            let (bpw, qwarn) =
                quant_table::quant_bpw_or_warn(&quant_method, &Record::Float(serve_bpw))?;
            let unknown_bpw = matches!(bpw, Record::Null);
            if unknown_bpw && quant_table::is_mixed_precision_quant(&quant_method)? {
                // plan_26111708 B L9: a registered vLLM method with per-layer precision — a named reason, not "unknown".
                note(
                    Message::new()
                        .lit("quant_method ")
                        .lit(&quant_method.repr().to_string())
                        .lit(" = 층별 혼합 정밀도(vLLM ModelOptMixedPrecisionConfig · quantization/modelopt.py:1543 — quantization_config.quantized_layers 의 층별 quant_algo) → 단일 bpw 가 정의되지 않는다 → disk_bpw(")
                        .float(disk_bpw)
                        .lit(") 실측으로 num_params 폴백(best-effort · 가중치 바이트는 disk 실측 그대로)")
                        .done(),
                );
                (
                    round_to_int(int_over_float(native, disk_bpw)?)?,
                    "disk_total/disk_bpw(prequant_mixed_precision)",
                )
            } else if unknown_bpw {
                note(
                    Message::new()
                        .lit(qwarn.as_deref().unwrap_or("None"))
                        .lit(" → disk_bpw(")
                        .float(disk_bpw)
                        .lit(") 실측으로 num_params 폴백(best-effort)")
                        .done(),
                );
                (
                    round_to_int(int_over_float(native, disk_bpw)?)?,
                    "disk_total/disk_bpw(prequant_unknown_method)",
                )
            } else {
                let divisor = crate::operation_record::float_of(&bpw)?;
                (
                    round_to_int(int_over_float(native, divisor)?)?,
                    "disk_total_prequant",
                )
            }
        } else if let Some(exact) = count_params_from_headers_at(&host_path)? {
            (exact, "safetensors_numel_sum(exact)")
        } else if disk_native_mismatch {
            let np_disk = round_to_int(int_over_float(native, disk_bpw)?)?;
            let np_native = round_to_int(int_over_float(native, serve_bpw)?)?;
            if np_native >= np_disk {
                (np_native, "disk_total/serve_bpw(mixed_dtype_conservative)")
            } else {
                (np_disk, "disk_total/disk_bpw(mixed_dtype_conservative)")
            }
        } else {
            (
                round_to_int(int_over_float(native, disk_bpw)?)?,
                "disk_total/disk_bpw",
            )
        };
        (Some(count), Some(basis))
    } else {
        note(("native_weight_bytes 부재 → num_params=None (estimate 단계 에러표시)").to_owned());
        (None, None)
    };

    Ok(ParsedModel {
        host_path,
        model_id: model_id_of(model_path).to_string_lossy().into_owned(),
        model_type: model_type.to_owned(),
        architectures: architectures.to_owned(),
        is_moe,
        native_dtype: native_dtype.to_owned(),
        serve_bpw,
        disk_dtype,
        disk_bpw,
        prequantized,
        quant_method: quant_method.to_owned(),
        num_hidden_layers: num_hidden_layers.to_owned(),
        kv,
        full_attention_interval: full_attention_interval.to_owned(),
        num_attention_heads: num_attention_heads.to_owned(),
        num_key_value_heads: num_key_value_heads.to_owned(),
        head_dim,
        hidden_size: hidden_size.to_owned(),
        vocab_size: vocab_size.to_owned(),
        max_position_embeddings: max_position_embeddings.to_owned(),
        num_experts: num_experts.to_owned(),
        num_experts_per_tok: num_experts_per_tok.to_owned(),
        native_weight_bytes,
        num_params,
        weight_basis,
        parameter_count,
        warnings,
        context_scaling,
        checkpoint_weight_bits,
        kv_scheme_bits,
    })
}

#[cfg(test)]
mod text_config_tests {
    //! plan_26111708 B L9: the one owner of nested text-config resolution, and the Nemotron omni VL shape end to end
    //! (parse → `is_moe` · hybrid layers → estimate without an error).
    use super::*;
    use crate::operation_record::{parse_str, render_line};

    fn dict(json: &str) -> Members {
        let Record::Object(fields) = parse_str(json).expect("JSON") else {
            panic!("a config object");
        };
        fields
    }

    fn hidden(resolved: &TextConfig<'_, Members>) -> Option<Record> {
        resolved
            .nested
            .and_then(|map| map.field("hidden_size").cloned())
    }

    #[test]
    fn native_and_wire_text_config_select_the_same_section() {
        for source in [
            r#"{"llm_config":{"hidden_size":8},"vision_config":{"hidden_size":1}}"#,
            r#"{"text_config":null,"llm_config":{"hidden_size":8}}"#,
            r#"{"decoder":{"hidden_size":12},"decoder":{"hidden_size":9}}"#,
            r#"{"text_config":{},"text_encoder":{},"decoder":{}}"#,
        ] {
            let value = agent_runtime_support::serde_json::from_str::<Value>(source).unwrap();
            let native = text_config_of_value(value.as_object().unwrap());
            let wire_map = dict(source);
            let wire = text_config_of(&wire_map);
            match (native, wire) {
                (Ok(native), Ok(wire)) => {
                    assert_eq!(native.key, wire.key);
                    assert_eq!(native.remapped_from, wire.remapped_from);
                    let hidden_size = native.nested.and_then(|map| map.get("hidden_size"));
                    assert_eq!(hidden_size.cloned().map(Record::from), hidden(&wire));
                }
                (Err(native), Err(wire)) => {
                    assert_eq!(native.kind(), wire.kind());
                    assert_eq!(native.wire_message(), wire.wire_message());
                }
                other => panic!("different resolutions: {other:?}"),
            }
        }
    }

    #[test]
    fn the_nested_text_config_is_found_where_vllm_and_transformers_look() {
        // vLLM's remap: llm_config → text_config (no text_config key)
        let nemotron = dict(
            r#"{"model_type": "nemotron_h_omni", "llm_config": {"hidden_size": 4096}, "vision_config": {"hidden_size": 1}}"#,
        );
        let r = text_config_of(&nemotron).expect("one");
        assert_eq!(
            (r.key, r.remapped_from, hidden(&r)),
            (Some("text_config"), Some("llm_config"), Some(integer(4096)))
        );
        // text_config present → the remap does not apply (vLLM: `if not hasattr(config, new_attr)`)
        let both = dict(r#"{"text_config": {"hidden_size": 8}, "llm_config": {"hidden_size": 9}}"#);
        let r = text_config_of(&both).expect("one");
        assert_eq!(
            (r.key, r.remapped_from, hidden(&r)),
            (Some("text_config"), None, Some(integer(8)))
        );
        // transformers' other names
        let decoder = dict(r#"{"decoder": {"hidden_size": 7}}"#);
        assert_eq!(text_config_of(&decoder).expect("one").key, Some("decoder"));
        // flat, null, non-mapping → the config itself
        for flat in [
            r#"{"hidden_size": 5}"#,
            r#"{"text_config": null}"#,
            r#"{"text_config": ["nested"]}"#,
            r#"{"generator": "x"}"#,
        ] {
            let config = dict(flat);
            let r = text_config_of(&config).expect("flat");
            assert!(r.nested.is_none() && r.key.is_none(), "{flat}");
        }
        // negative: two text configs are transformers' ambiguity error
        let failure =
            text_config_of(&dict(r#"{"decoder": {}, "text_config": {}}"#)).expect_err("ambiguous");
        assert!(
            failure.is_value_error() && failure.message().contains("['decoder', 'text_config']")
        );
    }

    #[test]
    fn legacy_layer_names_are_remapped_and_others_kept() {
        for (source, expected) in [
            ("mamba", Some("linear_attention")),
            ("attention", Some("full_attention")),
            ("moe", None),
            ("full_attention", None),
            ("sliding_attention", None),
        ] {
            assert_eq!(remapped_layer_name(ModelString::Native(source)), expected);
        }
    }

    /// The Nemotron-3.5-Super-VL layout in miniature: the language model under `llm_config` (MoE · `layers_block_type` with
    /// wire names · no `num_hidden_layers`), a top-level ModelOpt MIXED_PRECISION `quantization_config`, one weight file.
    fn nemotron_dir(label: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("rx_nemotron_vl_{}_{label}", std::process::id()));
        let model = dir.join("nvidia/Nemotron-VL");
        std::fs::create_dir_all(&model).unwrap();
        let blocks: Vec<&str> = (0..11)
            .map(|i| match i % 11 {
                3 | 9 => "\"attention\"",
                i if i % 2 == 0 => "\"mamba\"",
                _ => "\"moe\"",
            })
            .collect();
        std::fs::write(
            model.join("config.json"),
            format!(
                r#"{{"architectures": ["NemotronH_Omni_Reasoning_V3"], "model_type": "nemotron_h_omni", "dtype": "bfloat16",
                    "quantization_config": {{"quant_method": "modelopt_mixed", "quant_algo": "MIXED_PRECISION",
                                             "quantized_layers": {{"language_model.backbone.layers.1.mixer": {{"quant_algo": "NVFP4"}}}}}},
                    "vision_config": {{"hidden_size": 1280, "num_attention_heads": 16}},
                    "llm_config": {{"model_type": "nemotron_h", "hidden_size": 4096, "num_attention_heads": 32, "num_key_value_heads": 2,
                                    "head_dim": 128, "n_routed_experts": 512, "num_experts_per_tok": 22, "vocab_size": 131072,
                                    "max_position_embeddings": 1048576, "layers_block_type": [{}]}}}}"#,
                blocks.join(", ")
            ),
        )
        .unwrap();
        let weights = std::fs::File::create(model.join("pytorch_model.bin")).unwrap();
        weights.set_len(64 << 20).unwrap();
        dir
    }

    #[test]
    fn a_nemotron_omni_config_parses_as_a_hybrid_moe_and_estimates_without_an_error() {
        let dir = nemotron_dir("parse");
        let parsed = parse(
            &string("/app/models/nvidia/Nemotron-VL"),
            &string(dir.to_str().unwrap()),
            &string("/app/models"),
        )
        .expect("parse");
        let at = |key: &str| parsed.field(key).cloned().unwrap_or(Record::Null);
        assert_eq!(at("is_moe"), Record::Bool(true));
        assert_eq!(at("num_experts"), integer(512));
        assert_eq!(at("num_hidden_layers"), integer(11));
        assert_eq!(at("num_full_attention_layers"), integer(2));
        assert_eq!(at("is_hybrid"), Record::Bool(true));
        assert_eq!(
            (at("num_key_value_heads"), at("head_dim")),
            (integer(2), integer(128))
        );
        assert_eq!(
            at("weight_basis"),
            string("disk_total/disk_bpw(prequant_mixed_precision)")
        );
        let warnings = render_line(&at("warnings")).unwrap();
        assert!(
            !warnings.contains("unknown quant_method")
                && !warnings.contains("hidden_size \\ub204\\ub77d"),
            "{warnings}"
        );
        let parsed = Record::Object(parsed);
        let candidate = |quant: &str| {
            Record::Object(dict(&format!(
                r#"{{"id": "r1", "quantization": "{quant}", "max_model_len": 4096, "gpu_memory_utilization": 0.9}}"#
            )))
        };
        let result = crate::estimate_vram::estimate(
            &parsed,
            &candidate("modelopt_mixed"),
            &crate::operation_record::integer(2),
            &Record::Float(96.0),
            &Record::Float(0.9),
            &crate::operation_record::integer(2),
        )
        .expect("estimate");
        assert_eq!(
            result.get("error").cloned().unwrap_or(Record::Null),
            Record::Null,
            "{}",
            render_line(&result).unwrap()
        );
        assert_eq!(result.get("kv_layers"), Some(&integer(2)));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// (b) the named reason: a non-prequantized checkpoint cannot be served as `modelopt_mixed`; an unregistered method keeps
    /// the generic `unknown_quant_method`.
    #[test]
    fn modelopt_mixed_without_a_prequantized_checkpoint_has_a_named_reason() {
        let parsed = Record::Object(dict(
            r#"{"prequantized": false, "num_params": 1000000, "serve_bpw": 2.0, "num_hidden_layers": 2,
                                         "num_key_value_heads": 2, "head_dim": 64}"#,
        ));
        let run = |quant: &str| {
            let candidate = Record::Object(dict(&format!(
                r#"{{"id": "r1", "quantization": "{quant}", "max_model_len": 4096, "gpu_memory_utilization": 0.9}}"#
            )));
            let result = crate::estimate_vram::estimate(
                &parsed,
                &candidate,
                &crate::operation_record::integer(1),
                &Record::Float(96.0),
                &Record::Float(0.9),
                &crate::operation_record::integer(2),
            )
            .unwrap();
            result.get("error").cloned().unwrap_or(Record::Null)
        };
        assert_eq!(
            run("modelopt_mixed"),
            string("mixed_precision_requires_prequantized_checkpoint")
        );
        assert_eq!(run("no-such-method"), string("unknown_quant_method"));
        let failure = crate::estimate_vram::weights_bytes_for(
            &parsed,
            &crate::operation_record::string("MODELOPT_MIXED"),
        )
        .expect_err("named");
        assert!(failure
            .message()
            .contains("mixed_precision_requires_prequantized_checkpoint"));
    }

    /// plan_26120817 stage 2: a linear-RoPE context is derived (vLLM `_get_and_verify_max_len`) and a compressed-tensors
    /// checkpoint carries its weight and KV widths into the parse (not emitted; read in process).
    #[test]
    fn rope_scaling_and_checkpoint_widths_are_derived_from_the_config() {
        let dir = std::env::temp_dir().join(format!("rx_rope_ct_{}", std::process::id()));
        let model = dir.join("org/Linear-CT");
        std::fs::create_dir_all(&model).unwrap();
        std::fs::write(
            model.join("config.json"),
            r#"{"model_type": "llama", "torch_dtype": "bfloat16", "hidden_size": 1024, "num_attention_heads": 8,
                "num_key_value_heads": 2, "num_hidden_layers": 4, "vocab_size": 1000, "max_position_embeddings": 8192,
                "rope_scaling": {"rope_type": "linear", "factor": 4.0},
                "quantization_config": {"quant_method": "compressed-tensors",
                    "config_groups": {"g0": {"weights": {"num_bits": 4}}, "g1": {"weights": {"num_bits": 8}}},
                    "kv_cache_scheme": {"num_bits": 8, "type": "float"}}}"#,
        )
        .unwrap();
        std::fs::File::create(model.join("pytorch_model.bin")).unwrap().set_len(1 << 20).unwrap();
        let (_, parsed) = parse_for_serving(
            ModelValue::Native(&agent_runtime_support::serde_json::json!(model.to_str().unwrap())),
            ModelValue::NULL,
            ModelValue::Native(&agent_runtime_support::serde_json::json!("/app/models")),
        )
        .expect("parse");
        assert_eq!((parsed.checkpoint_weight_bits, parsed.kv_scheme_bits), (Some(8), Some(8)));
        let report = parsed.into_record(string("x"));
        assert_eq!(report.field("derived_max_model_len"), Some(&integer(32768)));
        let source = render_line(report.field("derived_max_model_len_source").unwrap()).unwrap();
        assert!(source.contains("rope_type=linear"), "{source}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
