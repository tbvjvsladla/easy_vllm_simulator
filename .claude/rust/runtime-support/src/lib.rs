//! `agent-runtime-support`: the Python-compatible value, text, number, JSON and YAML semantics that several owner
//! packages need, as plain typed data and functions. Nothing here knows a skill, a node, a topology or a serving rule,
//! starts a process, opens a network connection or reads a credential; the YAML reader takes the bytes its caller read.
//!
//! Owner packages use these shared module paths directly, so their callers share the same nominal types.

/// The one `serde_json` (feature `preserve_order`) every consumer shares: `agent_runtime_support::serde_json::{Value, Map, Number}`.
/// A consumer that names `serde_json` itself must turn on the same feature, or the lock and the feature union diverge.
pub use serde_json;

pub mod decimal;
pub mod failure;
pub mod json;
pub mod pycall;
pub mod pydyn;
pub mod pyjson;
pub mod pylower;
pub mod pynumber;
pub mod pyops;
pub mod pysort;
pub mod pystr;
pub mod schema;
pub mod schema_value;
pub mod sort_schedule;
pub mod pyvalue;
pub mod repr_text;
pub mod text;
pub mod value_bridge;
pub mod yaml;
mod unicode_alnum_table;
mod unicode_lower_table;
mod unicode_tables;

#[inline]
fn in_ranges(table: &[(u32, u32)], code_point: u32) -> bool {
    table
        .binary_search_by(|&(first, last)| {
            if code_point < first {
                std::cmp::Ordering::Greater
            } else if code_point > last {
                std::cmp::Ordering::Less
            } else {
                std::cmp::Ordering::Equal
            }
        })
        .is_ok()
}
