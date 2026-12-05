//! Native upstream resolution, rendering, and verification commands.
//! The shared runtime supplies ordered JSON records, YAML and diagnostics.
//! The typed call protocol keeps its tuple, byte and key distinctions at the service boundary.

use agent_runtime_support::json::wire::Text;

/// Owned text for protocol fields that can also carry escaped OS bytes or lone surrogates.
pub type WireText = Text<'static>;

pub fn wire_text(text: &str) -> WireText {
    WireText::from(text.to_owned())
}

pub fn os_text(bytes: &[u8]) -> WireText {
    Text::from_os_bytes(bytes).into_owned()
}

fn trim_wire(text: &WireText) -> WireText {
    use agent_runtime_support::text::{is_space, is_space_point};

    if let Some(text) = text.as_str() {
        return wire_text(text.trim_matches(is_space));
    }
    let points: Vec<_> = text.code_points().collect();
    let start = points
        .iter()
        .position(|&point| !is_space_point(point))
        .unwrap_or(points.len());
    let end = points
        .iter()
        .rposition(|&point| !is_space_point(point))
        .map_or(start, |index| index + 1);
    Text::from_code_points(points[start..end].to_vec())
}

pub mod api;
pub mod branch_sync_selftest;
pub mod budget_preflight;
pub mod business;
pub mod cli;
pub mod dto;
pub mod dto_decode;
pub mod events;
pub mod fetch_https;
#[cfg(feature = "fixture")]
pub mod fixture;
pub mod gate_cli;
pub mod smoke_model;
pub mod host;
pub mod http_direct;
pub mod jsonl_program;
pub mod layout_api;
pub mod layout_cli;
pub mod layout_events;
pub mod layout_files;
#[cfg(feature = "fixture")]
pub mod layout_fixture;
pub mod layout_main;
pub mod layout_rules;
pub mod layout_sites;
pub mod layout_traceback;
pub mod live;
pub mod main_cmd;
pub mod judge_delta;
pub mod mn_attest;
pub mod native_multinode;
pub mod native_triplet;
pub mod render_dockerfile;
pub mod render_template;
pub mod manifest;
pub mod ngc_api;
pub mod ngc_cli;
pub mod ngc_inspect;
pub mod ngc_main;
pub mod ngc_tag;
pub mod ngc_traceback;
mod parser_service;
mod pep440;
mod protocol_record;
pub mod pyhash;
pub mod pytext;
pub mod requirement;
mod resolver_json;
pub mod runtime_patch;
pub mod runtime_patch_args;
pub mod runtime_patch_cli;
pub mod runtime_patch_path;
pub mod runtime_patch_traceback;
pub mod textfile;
pub mod thrown;
pub mod tomllib;
pub mod torch_cli;
pub mod torch_main;
pub mod torch_pin;
pub mod torch_traceback;
pub mod version_api;
pub mod wheel_api;
pub mod wheel_asset;
pub mod wheel_cli;
pub mod wheel_fetch;
pub mod wheel_json;
pub mod wheel_main;
pub mod wheel_traceback;
// R39 `regen_requirements.py`
pub mod installed_dist;
pub mod mail_headers;
pub mod py_errors;
pub mod regen_api;
pub mod regen_cli;
pub mod regen_flow;
pub mod regen_main;
pub mod regen_derive;
pub mod regen_patches_src;
pub mod regen_sync;
pub mod regen_traceback;
pub mod requirements_rules;
pub mod tempdir;
pub mod urlretrieve;
pub mod zip_archive;
// R40 `classify_failure.py`
pub mod classify_api;
pub mod classify_cli;
pub mod classify_main;
pub mod classify_source;
pub mod classify_traceback;
pub mod unicode_escape;
// R41 `node_role_contract.py`
pub mod role_cli;
pub mod role_errors;
pub mod role_main;
pub mod layer_ledger;
pub mod shell_json;
pub mod tagged;
pub mod push_branches;
pub mod push_branches_selftest;
pub mod slave_forward;
pub mod wheelhouse_build;
pub mod wheelhouse_cli;
pub mod wheelhouse_selftest;
pub mod wheelhouse_source;
pub mod wheelhouse_util;
pub mod wheelhouse_verify;
