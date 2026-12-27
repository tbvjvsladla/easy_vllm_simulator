//! Main-only `terraforming_node` programs: the A2A caller plane (relay, agent_control and its providers, sub-env
//! rendering, canary), library gateway issuance, install requests, session audit and the staleness gate.
//!
//! This crate is never delivered to a sub (plan_26120905 X3): the sub's delivered closure is the sibling crate
//! `../rust` (`terraforming_runtime`). The modules of that crate are re-exported here so the code below keeps naming
//! them as `crate::<module>`.

pub use terraforming_runtime::{
    agent_guard, argp, bb, blackbox_collect, blackbox_eta, blackbox_events, blackbox_session,
    blackbox_thermal, check_sub_hint_equip, gz, harness_permission_probe, hostsafety, logs_lifecycle, owner, pathfmt,
    proc, py, pyhelp, pyre, pytime, raise, regen_envelope, renew_loop, seed_journal, stress, sysexit,
};

pub mod agent_card;
pub mod agent_control;
pub mod audit_ssh;
pub mod bootstrap_canary;
mod c22_permissions;
pub mod library_access;
pub mod provider;
pub mod provider_claude_code;
pub mod native_probes;
pub mod permission_surface;
pub mod provider_codex_cli;
pub mod provider_agy;
pub mod registered_spaces;
pub mod publish_install_request;
pub mod relay;
pub mod render_sub_env;
pub mod space_ledger_cli;
pub mod staleness_gate;
pub mod sub_supervision;
pub mod sub_write_roots;
pub mod transport;
// Rust self-test suites of the retired scripts/selftest_*.py programs (plan_26111615 pass 3).
pub mod selftests;
