//! The one fingerprint principle every loop that decides "what to try next" shares (plan_26120919 §2 지문 · S0 L-core).
//!
//! A fingerprint is the **computed inputs that set the next attempt** plus the **class of the previous result**. Two kinds of
//! values never enter it: raw measured floats (a measurement jitters, so a fingerprint over it would never recur and a real
//! oscillation would hide) and monotonic counters (trial, attempt and dispatch numbers grow by construction, so a
//! fingerprint over them would never recur either). A skill declares only its own ordered field list ([`Spec`]); the
//! encoding, the digest and the partial fingerprint (one axis left out, for "this axis in this direction is refuted") live
//! here once.
//!
//! A KV clamp is a computed input but it is a byte count found by a search: two clamps inside the same KV block are the same
//! decision. [`kv_blocks`] quantizes it as `floor(clamp_bytes / bytes_per_block)`; `bytes_per_block` is frozen per
//! (model, image_digest) from its first measurement and carries its provenance ([`BlockSize`]).
//!
//! Nothing here reads a file, a clock or a process: callers hand in values and get text back.

use serde_json::{Map, Value};

/// The stable digest of a byte string: SHA-256, lowercase hex. Kept here (no hashing crate enters the lock of every owner
/// package that depends on this crate); FIPS 180-4, checked against its published vectors in the unit tests.
pub fn sha256_hex(bytes: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98, 0x12835b01,
        0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc,
        0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147,
        0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
        0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116, 0x1e376c08,
        0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208,
        0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
    ];
    let mut message = bytes.to_vec();
    let bit_len = (bytes.len() as u64).wrapping_mul(8);
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&bit_len.to_be_bytes());
    for block in message.chunks_exact(64) {
        let mut w = [0u32; 64];
        for (i, word) in block.chunks_exact(4).enumerate() {
            w[i] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ (!e & g);
            let t1 = hh.wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (slot, add) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *slot = slot.wrapping_add(add);
        }
    }
    h.iter().map(|word| format!("{word:08x}")).collect()
}

/// Why a value is kept out of every fingerprint.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Exclusion {
    /// A raw measurement (tokens/s, bytes observed in use, seconds): it jitters between identical decisions.
    MeasuredFloat,
    /// A number that grows by construction (trial, attempt, dispatch): it never recurs.
    MonotonicCounter,
}

/// Field names that are monotonic counters wherever they appear. A spec that lists one as a fingerprint field is refused.
pub const MONOTONIC_COUNTERS: [&str; 8] = [
    "attempt",
    "dispatch",
    "trial",
    "trial_index",
    "trial_no",
    "round",
    "rev",
    "seq",
];

/// One skill's fingerprint declaration: its ordered field list and the names it knowingly leaves out (with why).
#[derive(Clone, Copy, Debug)]
pub struct Spec {
    /// Who declares the list (a skill or crate name), for messages.
    pub owner: &'static str,
    /// The computed inputs, in the order they are encoded. The order is part of the declaration: reordering changes every
    /// digest, as any declaration change should.
    pub fields: &'static [&'static str],
    /// Names the owner's values may carry that never enter the fingerprint.
    pub excluded: &'static [(&'static str, Exclusion)],
}

/// A declaration or call that breaks the principle.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SpecError {
    EmptyFields(&'static str),
    DuplicateField(&'static str, String),
    CounterAsField(&'static str, String),
    ExcludedAsField(&'static str, String),
    UnknownAxis(&'static str, String),
}

impl std::fmt::Display for SpecError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::EmptyFields(owner) => write!(f, "{owner}: fingerprint spec has no field"),
            Self::DuplicateField(owner, name) => write!(f, "{owner}: field {name:?} is listed twice"),
            Self::CounterAsField(owner, name) => {
                write!(f, "{owner}: {name:?} is a monotonic counter and cannot be a fingerprint field")
            }
            Self::ExcludedAsField(owner, name) => {
                write!(f, "{owner}: {name:?} is both a field and an exclusion")
            }
            Self::UnknownAxis(owner, name) => {
                write!(f, "{owner}: axis {name:?} to leave out is not a declared field")
            }
        }
    }
}

impl std::error::Error for SpecError {}

impl Spec {
    /// Whether the declaration keeps the principle: fields present, unique, no counter, no field also excluded.
    pub fn check(&self) -> Result<(), SpecError> {
        if self.fields.is_empty() {
            return Err(SpecError::EmptyFields(self.owner));
        }
        for (i, name) in self.fields.iter().enumerate() {
            if self.fields[..i].contains(name) {
                return Err(SpecError::DuplicateField(self.owner, name.to_string()));
            }
            if MONOTONIC_COUNTERS.contains(name) {
                return Err(SpecError::CounterAsField(self.owner, name.to_string()));
            }
            if self.excluded.iter().any(|(e, _)| e == name) {
                return Err(SpecError::ExcludedAsField(self.owner, name.to_string()));
            }
        }
        Ok(())
    }

    /// The ordered tuple of the declared fields taken from `values` (a missing field is `null`). Every other key of
    /// `values` (measured floats, counters, anything undeclared) is dropped here, so no caller can leak it into a digest.
    pub fn tuple(&self, values: &Map<String, Value>) -> Vec<(String, Value)> {
        self.fields
            .iter()
            .map(|name| (name.to_string(), values.get(*name).cloned().unwrap_or(Value::Null)))
            .collect()
    }
}

/// A computed fingerprint: the digest and what it was computed over.
#[derive(Clone, Debug, PartialEq)]
pub struct Fingerprint {
    /// `fp1:<sha256>` (full) or `fpp1:<sha256>` (partial).
    pub digest: String,
    /// The tuple the digest covers, in declaration order.
    pub fields: Vec<(String, Value)>,
    /// Declared fields whose value was absent or `null`.
    pub null_fields: Vec<String>,
    /// The previous result's class (`None` = no previous result).
    pub result_class: Option<String>,
    /// The axes left out (empty for a full fingerprint), sorted.
    pub left_out: Vec<String>,
}

/// A value with every object's keys sorted, so the encoding does not depend on insertion order.
pub fn canonical(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            let mut out = Map::new();
            for key in keys {
                out.insert(key.clone(), canonical(&map[key]));
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(items.iter().map(canonical).collect()),
        other => other.clone(),
    }
}

/// The preimage of an ordered field list: one `name=<compact canonical JSON>` line per field.
pub fn preimage(fields: &[(String, Value)]) -> String {
    let mut text = String::new();
    for (name, value) in fields {
        text.push_str(name);
        text.push('=');
        text.push_str(&serde_json::to_string(&canonical(value)).unwrap_or_else(|_| "null".to_string()));
        text.push('\n');
    }
    text
}

/// The stable digest of an ordered field list under a tag: `<tag>:<sha256 of the preimage>`. The tag is part of the
/// preimage too, so two derivations over the same fields cannot collide.
pub fn digest_fields(tag: &str, fields: &[(String, Value)]) -> String {
    let mut text = format!("#{tag}\n");
    text.push_str(&preimage(fields));
    format!("{tag}:{}", sha256_hex(text.as_bytes()))
}

fn build(
    spec: &Spec,
    values: &Map<String, Value>,
    result_class: Option<&str>,
    left_out: &[&str],
) -> Result<Fingerprint, SpecError> {
    spec.check()?;
    for axis in left_out {
        if !spec.fields.contains(axis) {
            return Err(SpecError::UnknownAxis(spec.owner, axis.to_string()));
        }
    }
    let mut left: Vec<String> = left_out.iter().map(|a| a.to_string()).collect();
    left.sort();
    left.dedup();
    let fields: Vec<(String, Value)> = spec
        .tuple(values)
        .into_iter()
        .filter(|(name, _)| !left.contains(name))
        .collect();
    let null_fields = fields
        .iter()
        .filter(|(_, v)| v.is_null())
        .map(|(n, _)| n.clone())
        .collect();
    let mut preimage_fields = fields.clone();
    preimage_fields.push((
        "_result_class".to_string(),
        result_class.map_or(Value::Null, |c| Value::String(c.to_string())),
    ));
    preimage_fields.push(("_spec".to_string(), Value::String(spec.owner.to_string())));
    let tag = if left.is_empty() {
        "fp1"
    } else {
        preimage_fields.push((
            "_left_out".to_string(),
            Value::Array(left.iter().cloned().map(Value::String).collect()),
        ));
        "fpp1"
    };
    Ok(Fingerprint {
        digest: digest_fields(tag, &preimage_fields),
        fields,
        null_fields,
        result_class: result_class.map(str::to_string),
        left_out: left,
    })
}

/// The full fingerprint: the declared fields of `values` plus the previous result's class.
pub fn fingerprint(
    spec: &Spec,
    values: &Map<String, Value>,
    result_class: Option<&str>,
) -> Result<Fingerprint, SpecError> {
    build(spec, values, result_class, &[])
}

/// The partial fingerprint with `axes` left out: equal partial fingerprints with the same result class mean "moving only
/// these axes did not change the outcome", which refutes that axis in that direction (not the whole search).
pub fn partial_fingerprint(
    spec: &Spec,
    values: &Map<String, Value>,
    result_class: Option<&str>,
    axes: &[&str],
) -> Result<Fingerprint, SpecError> {
    build(spec, values, result_class, axes)
}

/// The KV clamp as a decision: whole blocks, `floor(clamp_bytes / bytes_per_block)`. `None` when the block size is 0.
pub fn kv_blocks(clamp_bytes: u64, bytes_per_block: u64) -> Option<u64> {
    clamp_bytes.checked_div(bytes_per_block)
}

/// The KV block size of one (model, image_digest), frozen at its first measurement.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlockSize {
    pub model: String,
    pub image_digest: String,
    pub bytes_per_block: u64,
    /// Where the number came from (`measured:<log or file>` · `formula:<inputs>`): a value without its source is refused.
    pub provenance: String,
}

impl BlockSize {
    /// A frozen block size; `None` when the size is 0 or the provenance is blank (a number without its source).
    pub fn new(model: &str, image_digest: &str, bytes_per_block: u64, provenance: &str) -> Option<Self> {
        if bytes_per_block == 0 || provenance.trim().is_empty() || model.is_empty() || image_digest.is_empty() {
            return None;
        }
        Some(Self {
            model: model.to_string(),
            image_digest: image_digest.to_string(),
            bytes_per_block,
            provenance: provenance.to_string(),
        })
    }

    /// The clamp in this block size.
    pub fn blocks(&self, clamp_bytes: u64) -> u64 {
        clamp_bytes / self.bytes_per_block
    }
}

/// Freezing: the first block size recorded for (model, image_digest) wins; a later different value is not adopted.
pub fn frozen_block_size<'a>(history: &'a [BlockSize], model: &str, image_digest: &str) -> Option<&'a BlockSize> {
    history
        .iter()
        .find(|b| b.model == model && b.image_digest == image_digest)
}

/// Why a fingerprint-driven loop stopped. Every stop is a resumable checkpoint (a person resumes it); none is a count cap or
/// a wall-clock limit. The spelling is the table row (`.claude/rules/codes.tsv` `runtime-support status stop_reason`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StopReason {
    /// The formula proves the declared VRAM cannot hold the cell.
    VramInfeasible,
    /// The exact same full fingerprint came back: the loop is oscillating.
    FingerprintRecurrence,
    /// Every tunable axis in every direction is refuted.
    AxesExhausted,
    /// The same kind of host kill recurred after adjusting an axis (partial fingerprint match).
    HostKillRecurrence,
    /// Two consecutive bench rounds without a gain above the reproducibility band.
    BenchStall,
    /// The same upstream failure fingerprint (reason + key log signature) came back within one approved update.
    UpstreamSameFailure,
    /// An unknown failure that the reference recovery could not turn into a class with an axis to adjust.
    UnknownUnresolved,
    /// The harness itself is deficient (not the model): only the dependent downstream stops.
    HarnessDeficit,
}

impl StopReason {
    pub const ALL: [StopReason; 8] = [
        Self::VramInfeasible,
        Self::FingerprintRecurrence,
        Self::AxesExhausted,
        Self::HostKillRecurrence,
        Self::BenchStall,
        Self::UpstreamSameFailure,
        Self::UnknownUnresolved,
        Self::HarnessDeficit,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::VramInfeasible => "vram_infeasible",
            Self::FingerprintRecurrence => "fingerprint_recurrence",
            Self::AxesExhausted => "axes_exhausted",
            Self::HostKillRecurrence => "host_kill_recurrence",
            Self::BenchStall => "bench_stall",
            Self::UpstreamSameFailure => "upstream_same_failure",
            Self::UnknownUnresolved => "unknown_unresolved",
            Self::HarnessDeficit => "harness_deficit",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|r| r.as_str() == text)
    }
}

/// Whether a returned report belongs to the current (attempt, dispatch). The spelling is the table row
/// (`runtime-support status report_status`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReportStatus {
    /// The report's (attempt, dispatch) is the current one: it may enter verdicts and reuse.
    Accepted,
    /// It carries an older (attempt, dispatch): kept on record, excluded from every verdict and reuse.
    StaleReport,
}

impl ReportStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Accepted => "accepted",
            Self::StaleReport => "stale_report",
        }
    }

    /// The judgement: equal identities only.
    pub fn of(report: (u64, u64), current: (u64, u64)) -> Self {
        if report == current {
            Self::Accepted
        } else {
            Self::StaleReport
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const SPEC: Spec = Spec {
        owner: "test",
        fields: &["quantization", "max_num_seqs", "kv_blocks", "gpu_memory_utilization"],
        excluded: &[
            ("decode_tps", Exclusion::MeasuredFloat),
            ("trial", Exclusion::MonotonicCounter),
        ],
    };

    fn values(v: Value) -> Map<String, Value> {
        v.as_object().unwrap().clone()
    }

    #[test]
    fn sha256_matches_the_published_vectors() {
        assert_eq!(sha256_hex(b""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
        assert_eq!(sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(
            sha256_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
        assert_eq!(
            sha256_hex(&[b'a'; 1000]),
            "41edece42d63e8d9bf515a9ba6932e1c20cbc9f5a5d134645adb5db1b9737ea3"
        );
    }

    #[test]
    fn measured_floats_and_counters_do_not_move_the_fingerprint() {
        let a = values(json!({"quantization": "fp8", "max_num_seqs": 4, "kv_blocks": 10, "gpu_memory_utilization": 0.9,
                               "decode_tps": 41.27, "trial": 3, "attempt": 1}));
        let b = values(json!({"gpu_memory_utilization": 0.9, "kv_blocks": 10, "max_num_seqs": 4, "quantization": "fp8",
                               "decode_tps": 39.8, "trial": 9, "attempt": 4}));
        let fa = fingerprint(&SPEC, &a, Some("vram_oom")).unwrap();
        let fb = fingerprint(&SPEC, &b, Some("vram_oom")).unwrap();
        assert_eq!(fa.digest, fb.digest);
        assert!(fa.digest.starts_with("fp1:"));
        assert_ne!(fa.digest, fingerprint(&SPEC, &a, Some("functional")).unwrap().digest, "the result class is in");
        assert_ne!(fa.digest, fingerprint(&SPEC, &a, None).unwrap().digest);
        let c = values(json!({"quantization": "fp8", "max_num_seqs": 3, "kv_blocks": 10, "gpu_memory_utilization": 0.9}));
        assert_ne!(fa.digest, fingerprint(&SPEC, &c, Some("vram_oom")).unwrap().digest);
    }

    #[test]
    fn a_missing_field_is_null_and_named() {
        let a = values(json!({"quantization": "fp8"}));
        let f = fingerprint(&SPEC, &a, None).unwrap();
        assert_eq!(f.null_fields, vec!["max_num_seqs", "kv_blocks", "gpu_memory_utilization"]);
    }

    #[test]
    fn partial_fingerprint_ignores_only_the_named_axis() {
        let a = values(json!({"quantization": "fp8", "max_num_seqs": 4, "kv_blocks": 10, "gpu_memory_utilization": 0.9}));
        let b = values(json!({"quantization": "fp8", "max_num_seqs": 4, "kv_blocks": 12, "gpu_memory_utilization": 0.9}));
        let pa = partial_fingerprint(&SPEC, &a, Some("host_kill"), &["kv_blocks"]).unwrap();
        let pb = partial_fingerprint(&SPEC, &b, Some("host_kill"), &["kv_blocks"]).unwrap();
        assert_eq!(pa.digest, pb.digest);
        assert!(pa.digest.starts_with("fpp1:"));
        assert_eq!(pa.left_out, vec!["kv_blocks"]);
        assert_ne!(
            fingerprint(&SPEC, &a, Some("host_kill")).unwrap().digest,
            fingerprint(&SPEC, &b, Some("host_kill")).unwrap().digest
        );
        let other = partial_fingerprint(&SPEC, &a, Some("host_kill"), &["max_num_seqs"]).unwrap();
        assert_ne!(pa.digest, other.digest, "the left-out axis is part of the partial preimage");
        assert_eq!(
            partial_fingerprint(&SPEC, &a, None, &["nope"]).unwrap_err(),
            SpecError::UnknownAxis("test", "nope".to_string())
        );
    }

    #[test]
    fn a_spec_that_breaks_the_principle_is_refused() {
        let counter = Spec { owner: "x", fields: &["kv_blocks", "trial"], excluded: &[] };
        assert_eq!(counter.check().unwrap_err(), SpecError::CounterAsField("x", "trial".to_string()));
        let both = Spec { owner: "x", fields: &["decode_tps"], excluded: &[("decode_tps", Exclusion::MeasuredFloat)] };
        assert!(matches!(both.check(), Err(SpecError::ExcludedAsField(..))));
        let dup = Spec { owner: "x", fields: &["a", "a"], excluded: &[] };
        assert!(matches!(dup.check(), Err(SpecError::DuplicateField(..))));
        let empty = Spec { owner: "x", fields: &[], excluded: &[] };
        assert!(matches!(empty.check(), Err(SpecError::EmptyFields(_))));
        assert!(SPEC.check().is_ok());
    }

    #[test]
    fn object_key_order_does_not_matter() {
        let a = vec![("serve_env".to_string(), json!({"B": "1", "A": "2"}))];
        let b = vec![("serve_env".to_string(), json!({"A": "2", "B": "1"}))];
        assert_eq!(digest_fields("k1", &a), digest_fields("k1", &b));
        assert_ne!(digest_fields("k1", &a), digest_fields("k2", &a));
    }

    #[test]
    fn kv_clamp_is_quantized_to_whole_blocks() {
        assert_eq!(kv_blocks(10 * 4096 + 4095, 4096), Some(10));
        assert_eq!(kv_blocks(10 * 4096, 4096), Some(10));
        assert_eq!(kv_blocks(1, 0), None);
        let first = BlockSize::new("m", "sha256:a", 4096, "measured:engine.log").unwrap();
        let later = BlockSize::new("m", "sha256:a", 8192, "measured:other.log").unwrap();
        let other_image = BlockSize::new("m", "sha256:b", 2048, "formula:config").unwrap();
        let history = vec![first.clone(), later, other_image];
        assert_eq!(frozen_block_size(&history, "m", "sha256:a"), Some(&first), "the first measurement is frozen");
        assert_eq!(frozen_block_size(&history, "m", "sha256:b").unwrap().bytes_per_block, 2048);
        assert_eq!(frozen_block_size(&history, "n", "sha256:a"), None);
        assert_eq!(first.blocks(5 * 4096 + 1), 5);
        assert!(BlockSize::new("m", "sha256:a", 4096, " ").is_none(), "no number without its source");
        assert!(BlockSize::new("m", "sha256:a", 0, "measured:x").is_none());
    }

    #[test]
    fn stop_reasons_and_report_status_round_trip() {
        for reason in StopReason::ALL {
            assert_eq!(StopReason::parse(reason.as_str()), Some(reason));
        }
        assert_eq!(StopReason::parse("cap_exhausted"), None);
        assert_eq!(ReportStatus::of((2, 3), (2, 3)), ReportStatus::Accepted);
        assert_eq!(ReportStatus::of((2, 2), (2, 3)), ReportStatus::StaleReport);
        assert_eq!(ReportStatus::of((1, 3), (2, 3)), ReportStatus::StaleReport);
        assert_eq!(ReportStatus::StaleReport.as_str(), "stale_report");
    }
}
