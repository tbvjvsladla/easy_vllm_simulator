//! The one dtype → bits table of the explorer (plan_26120817 stage 2 · D12). It replaces the three hand tables that used to
//! answer the same question separately (`quant_table::DTYPE_BPW`, `model_config::_SAFETENSORS_DTYPE_{BPW,ELEM_BYTES}` and the
//! KV `_KV_ONE_BYTE_DTYPES`), each with its own silent "else 2".
//!
//! Two spelling planes live in the one table, because the inputs spell the same dtype differently:
//! - [`Plane::Header`]: the safetensors header `dtype` strings, matched exactly (upper case, as the format writes them);
//! - [`Plane::Name`]: torch / vLLM / config names (`torch_dtype`, `--dtype`, `--kv-cache-dtype`), matched trimmed and lower case.
//!
//! What a caller does with an unknown spelling is the caller's decision, by consequence (workflow.md §4종 안티패턴): a weight
//! byte count fails closed (a wrong element size corrupts the count); a serving estimate takes the tracked conservative
//! substitute and records its provenance (`serving_substitute`).

/// Which spelling plane a row belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Plane {
    /// A safetensors header dtype. `weight` is false for a dtype that never stores model weights (`BOOL`), so it is not a
    /// disk-dtype candidate.
    Header { weight: bool },
    /// A torch / vLLM / config dtype name.
    Name,
}

/// `(spelling, plane, bits per element)`. Sources: safetensors `Dtype` enum (header plane) and torch / vLLM v0.34.0
/// `ModelDType` · `CacheDType` names (name plane). Sub-byte formats carry their bit width.
#[rustfmt::skip]
pub const DTYPE_BITS: [(&str, Plane, u32); 39] = [
    // safetensors header plane (exact spelling)
    ("F64", Plane::Header { weight: true }, 64),
    ("I64", Plane::Header { weight: true }, 64),
    ("U64", Plane::Header { weight: true }, 64),
    ("F32", Plane::Header { weight: true }, 32),
    ("I32", Plane::Header { weight: true }, 32),
    ("U32", Plane::Header { weight: true }, 32),
    ("F16", Plane::Header { weight: true }, 16),
    ("BF16", Plane::Header { weight: true }, 16),
    ("I16", Plane::Header { weight: true }, 16),
    ("U16", Plane::Header { weight: true }, 16),
    ("F8_E4M3", Plane::Header { weight: true }, 8),
    ("F8_E5M2", Plane::Header { weight: true }, 8),
    ("F8_E8M0", Plane::Header { weight: true }, 8),
    ("I8", Plane::Header { weight: true }, 8),
    ("U8", Plane::Header { weight: true }, 8),
    ("BOOL", Plane::Header { weight: false }, 8),
    ("F6_E2M3", Plane::Header { weight: true }, 6),
    ("F6_E3M2", Plane::Header { weight: true }, 6),
    ("F4", Plane::Header { weight: true }, 4),
    // torch / vLLM / config name plane (trimmed, lower case)
    ("float64", Plane::Name, 64),
    ("float32", Plane::Name, 32),
    ("fp32", Plane::Name, 32),
    ("f32", Plane::Name, 32),
    ("float", Plane::Name, 32),
    ("float16", Plane::Name, 16),
    ("fp16", Plane::Name, 16),
    ("f16", Plane::Name, 16),
    ("half", Plane::Name, 16),
    ("bfloat16", Plane::Name, 16),
    ("bf16", Plane::Name, 16),
    ("float8_e4m3fn", Plane::Name, 8),
    ("float8_e5m2", Plane::Name, 8),
    ("float8", Plane::Name, 8),
    ("fp8", Plane::Name, 8),
    ("f8", Plane::Name, 8),
    ("fp8_e4m3", Plane::Name, 8),
    ("fp8_e5m2", Plane::Name, 8),
    ("fp8_inc", Plane::Name, 8),
    ("fp8_ds_mla", Plane::Name, 8),
];

/// Bits per element of a safetensors header dtype (exact spelling), `None` when unknown.
pub fn header_bits(dtype: &str) -> Option<u32> {
    DTYPE_BITS
        .iter()
        .find(|(name, plane, _)| matches!(plane, Plane::Header { .. }) && *name == dtype)
        .map(|&(_, _, bits)| bits)
}

/// Bytes per weight of a safetensors header dtype that stores weights (the disk-dtype view), `None` otherwise.
pub fn header_weight_bpw(dtype: &str) -> Option<f64> {
    DTYPE_BITS
        .iter()
        .find(|(name, plane, _)| *plane == Plane::Header { weight: true } && *name == dtype)
        .map(|&(_, _, bits)| f64::from(bits) / 8.0)
}

/// Bits per element of a torch / vLLM / config name (already trimmed and lower-cased by the caller), `None` when unknown.
pub fn name_bits(key: &str) -> Option<u32> {
    DTYPE_BITS
        .iter()
        .find(|(name, plane, _)| *plane == Plane::Name && *name == key)
        .map(|&(_, _, bits)| bits)
}

/// The name plane as `(name, bytes per element)` rows, the view `quant_table::constants()` exposes as `DTYPE_BPW`.
pub fn name_rows() -> impl Iterator<Item = (&'static str, f64)> {
    DTYPE_BITS
        .iter()
        .filter(|(_, plane, _)| *plane == Plane::Name)
        .map(|&(name, _, bits)| (name, f64::from(bits) / 8.0))
}

/// The header plane as `(name, bits, stores weights)` rows.
pub fn header_rows() -> impl Iterator<Item = (&'static str, u32, bool)> {
    DTYPE_BITS.iter().filter_map(|&(name, plane, bits)| match plane {
        Plane::Header { weight } => Some((name, bits, weight)),
        Plane::Name => None,
    })
}

/// KV-cache bytes per element and where the number came from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KvBytes {
    pub bytes: i64,
    pub source: String,
}

/// KV-cache bytes per element for a `--kv-cache-dtype` spelling.
///
/// - a known name → its table width (rounded up to whole bytes: the estimate is a byte count);
/// - unset / empty / `auto` → the checkpoint's `quantization_config.kv_cache_scheme.num_bits` when declared;
/// - otherwise (auto without a scheme, or an unknown spelling) → the tracked conservative substitute, provenance recorded.
///
/// Only an unreadable substitute ledger is an error (fail-closed).
pub fn kv_cache_bytes(kv_cache_dtype: Option<&str>, kv_scheme_bits: Option<u32>) -> Result<KvBytes, String> {
    let key = kv_cache_dtype.unwrap_or("").trim().to_lowercase();
    if key.is_empty() || key == "auto" {
        if let Some(bits) = kv_scheme_bits.filter(|bits| *bits > 0) {
            return Ok(KvBytes {
                bytes: i64::from(bits.div_ceil(8)),
                source: format!("checkpoint(quantization_config.kv_cache_scheme.num_bits={bits})"),
            });
        }
    } else if let Some(bits) = name_bits(&key) {
        return Ok(KvBytes {
            bytes: i64::from(bits.div_ceil(8)),
            source: format!("dtype-table({key})"),
        });
    }
    let substitute = crate::serving_substitute::lookup("kv_cache_dtype_bytes")?;
    Ok(KvBytes {
        bytes: substitute.as_i64()?,
        source: if key.is_empty() || key == "auto" {
            format!("{} · kv dtype auto without kv_cache_scheme", substitute.source)
        } else {
            format!("{} · kv dtype {key:?} not in the dtype table", substitute.source)
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_one_table_answers_every_plane() {
        assert_eq!(header_bits("BF16"), Some(16));
        assert_eq!(header_bits("bf16"), None, "the header plane is exact");
        assert_eq!(header_weight_bpw("BOOL"), None);
        assert_eq!(header_bits("BOOL"), Some(8));
        assert_eq!(header_bits("F4"), Some(4));
        assert_eq!(name_bits("bfloat16"), Some(16));
        assert_eq!(name_bits("fp8_e5m2"), Some(8));
        assert_eq!(name_bits("mystery"), None);
    }

    #[test]
    fn kv_bytes_come_from_the_table_the_scheme_or_the_ledger() {
        assert_eq!(kv_cache_bytes(Some(" FP8_E5M2 "), None).unwrap().bytes, 1);
        assert_eq!(kv_cache_bytes(Some("bf16"), None).unwrap().bytes, 2);
        let scheme = kv_cache_bytes(Some("auto"), Some(8)).unwrap();
        assert_eq!(scheme.bytes, 1);
        assert!(scheme.source.contains("kv_cache_scheme"));
        let auto = kv_cache_bytes(None, None).unwrap();
        assert_eq!(auto.bytes, 2);
        assert!(auto.source.starts_with("derivation-failed-substitute("), "{}", auto.source);
        let unknown = kv_cache_bytes(Some("turboquant_k8v4"), None).unwrap();
        assert!(unknown.source.contains("not in the dtype table"));
    }
}
