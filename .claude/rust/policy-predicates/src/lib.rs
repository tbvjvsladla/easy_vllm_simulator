//! `policy-predicates`: the registry clause predicates and the two companion suites behind
//! `.claude/policies/predicates/{claim_predicates,companion_predicate,runtime_patch_predicate}.sh`.
pub mod claims;
// The clause modules name each predicate `predicate_<POLICY>_C<n>`: that name is the registry's evidence id.
#[allow(non_snake_case)]
pub mod claims_lib;
#[allow(non_snake_case)]
pub mod claims_owner;
#[allow(non_snake_case)]
pub mod claims_text;
#[allow(non_snake_case)]
pub mod claims_hint;
#[allow(non_snake_case)]
pub mod claims_recipe;
#[allow(non_snake_case)]
pub mod claims_selftest;
#[allow(non_snake_case)]
pub mod claims_tf;
#[allow(non_snake_case)]
pub mod claims_upstream;
pub mod companion;
mod recipe_boundary;
pub mod runtime_patch;
pub mod support;
pub mod unit;
