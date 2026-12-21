//! `policy-audit`: the registry validator/auditor (`policies/runtime/policy_registry.sh`) and the three-stage
//! completion gate (`policies/runtime/harness_verify.sh`). See README.md for the public API other packages use.

pub mod arch;
pub mod cli;
pub mod harness;
pub mod adapters;
pub mod pathutil;
pub mod pyids;
pub mod registry;
pub mod selftest;
pub mod value;

pub use arch::arch_variant_contract_violations;
pub use pyids::extract_assertion_ids;
pub use registry::{
    check_removal_eligibility, check_removal_full, citation_violations, claim_binding_violations,
    clause_allowed_kinds, clause_executable_evidence_violations, evaluate_lifecycle,
    evidence_structural_violations, git_available, resolve_evidence_path, safe_load_json_object,
    scan_policy_citations, schema_meta_violations, schema_violations, Violation,
};

/// `policy_registry._self_test()` over a repository root (prints `[policy_registry] --self-test PASS`, returns 0).
pub fn self_test(repo_root: &std::path::Path) -> i32 {
    selftest::self_test(repo_root)
}
