//! Rust ports of `terraforming_node` programs that run on every node, the sub included (node blackbox, host safety,
//! agent guard, Agent Card, sub-side probes). Each module keeps the original program's command line, exit codes,
//! standard output/error text and written files; `src/bin/<program>.rs` is the executable the `scripts/<program>.sh`
//! launcher starts. No module starts a Python interpreter.
//!
//! Main-only programs (the A2A caller plane: relay, agent_control and its providers, sub-env rendering, canary,
//! library gateway issuance, install requests, session audit, staleness gate) live in the sibling crate
//! `../rust-main`, which depends on this one and is never delivered to a sub (plan_26120905 X3). This crate must not
//! depend on that one.

pub mod agent_guard;
pub mod argp;
pub mod bb;
pub mod blackbox_collect;
pub mod blackbox_eta;
pub mod blackbox_events;
pub mod blackbox_session;
pub mod blackbox_thermal;
pub mod check_sub_hint_equip;
pub mod gz;
pub mod harness_permission_probe;
pub mod permission_drift;
pub mod permission_measurement;
pub mod hostsafety;
pub mod logs_lifecycle;
pub mod owner;
pub mod pathfmt;
pub mod proc;
pub mod py;
pub mod pyhelp;
pub mod pyre;
pub mod pytime;
pub mod raise;
pub mod regen_envelope;
pub mod renew_loop;
pub mod scoped_rm;
pub mod seed_journal;
pub mod serve_shares;
pub mod agy_canary;
pub mod agy_policy;
pub mod space_gate;
pub mod stress;
pub mod sysexit;
