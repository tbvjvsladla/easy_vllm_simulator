//! The per-model serving share declaration shared by its writer and its reader (plan_26120919 §4 · S5).
//!
//! `terraforming_node` `serve_shares` (the node-side share files, `share declare-cell`) and the campaign declaration
//! (`campaign.yaml#concurrent_cells`, written only by `campaign_init --concurrent-set` and checked by the campaign
//! validator) compute the same split:
//!
//! ```text
//! share_mib = weights_mib + kv_mib + host_side_mib
//! ```
//!
//! The host side and the provenance grammar are declared **once, here**; `serve_shares` re-exports them (its public names
//! stay `serve_shares::{HOST_SIDE_MIB, HOST_SIDE_SOURCE, SOURCE_PREFIXES, source_ok}`), the campaign crate reads them from
//! here. Neither re-types the number.

/// The host-side memory one served model takes outside the KV clamp (CUDA context, allocator pools, the Python heap of
/// the container). Measured 2026-11-01 with the two OCR models resident on the single node (DeepSeek-OCR-2 ·
/// PepperOCR-VL, GB10 · plan_26110119, judgment testlog_26110119): the clamp counted the GPU share only and ≈6 GiB per
/// container stayed outside it; plan_26120919 §4 adopts it per model. Launchers ask `share defaults` for it instead of
/// re-typing the number; a campaign cell may declare its own value (`concurrent_cells.<cell>.host_overhead_mib_per_model`
/// + `host_overhead_source`), which then wins for that cell.
pub const HOST_SIDE_MIB: i64 = 6144;
/// The source of [`HOST_SIDE_MIB`] (a provenance token, [`source_ok`]).
pub const HOST_SIDE_SOURCE: &str = "measured:testlog_26110119/ocr2_dual_resident_host_side";

/// The accepted provenance prefixes of a `*_source` value (§결정론 규율 — 출처 표시).
pub const SOURCE_PREFIXES: [&str; 4] = ["measured:", "declared:", "derived:", "formula:"];

/// A value a share file can carry: 1..=128 bytes of `[A-Za-z0-9._:/+-]`.
pub fn value_ok(v: &str) -> bool {
    (1..=128).contains(&v.len())
        && v.bytes().all(|b| {
            b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b':' | b'/' | b'+' | b'-')
        })
}

/// A `*_source` value: one of [`SOURCE_PREFIXES`] followed by a non-empty reference.
pub fn source_ok(v: &str) -> bool {
    value_ok(v)
        && SOURCE_PREFIXES
            .iter()
            .any(|p| v.strip_prefix(p).is_some_and(|rest| !rest.is_empty()))
}

/// One model's planned share: weights + declared KV + host side (MiB, saturating).
pub fn share_mib(weights_mib: i64, kv_mib: i64, host_side_mib: i64) -> i64 {
    weights_mib.saturating_add(kv_mib).saturating_add(host_side_mib)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_host_side_carries_its_own_source() {
        assert!(source_ok(HOST_SIDE_SOURCE));
        assert!(source_ok("formula:config"));
        assert!(!source_ok("formula:"));
        assert!(!source_ok("plan"));
        assert!(!source_ok("formula:한글"));
        assert_eq!(share_mib(8192, 12288, HOST_SIDE_MIB), 26624);
    }
}
