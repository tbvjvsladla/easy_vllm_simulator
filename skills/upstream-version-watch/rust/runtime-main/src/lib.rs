//! Main-only upstream-version-watch programs: the branch-sync self-test, the branch-layer ledger, the branch push, the
//! multinode serve driver's command line.
//!
//! This crate is never delivered to a sub (plan_26120905 X3): the sub's delivered closure is the sibling crate
//! `../runtime` (`upstream_runtime`). That crate's public modules are re-exported here so the code below keeps naming
//! them as `crate::<module>`.

pub use upstream_runtime::*;

pub mod branch_sync_selftest;
pub mod layer_ledger;
pub mod push_branches;
pub mod push_branches_selftest;
