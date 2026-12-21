//! Registered external spaces of a node — the main-side view of the ledger (plan_26121207 Q1·Q2·G5, revised by
//! plan_26121209 D2·D3·D4: the permission ladder `read < insert < modify < delete`).
//!
//! The model, the rules and the one writer live in `role_contract::space_ledger`; the ledger itself is the common-layer
//! file (plan_26121214), delivered to the sub where its managed space gate hook and `scoped_rm` read it at run time. The
//! sub's installed permission files carry no space. This module reads the ledger for the main's supervision and probes
//! and gives the Claude rules each rung needs for the main's own staging (the main permission plane is outside
//! plan_26121214). A registration claim inside an instruction text is not a registration.

pub use role_contract::space_ledger::{Level, Space, FIELD};
use agent_runtime_support::serde_json::Value;
use role_contract::space_ledger as ledger;
use std::path::Path;

/// The entries registered for `node_id` in a parsed manifest. A malformed ledger fails loud.
pub fn from_manifest(manifest: &Value, node_id: &str) -> Result<Vec<Space>, String> {
    ledger::from_manifest(manifest, node_id)
}

/// The entries registered for `node_id`, from the common-layer ledger of the workspace the manifest file at `path`
/// belongs to (`W/output/<t>/manifest.yaml` → `W/output/registered_external_spaces.yaml` · plan_26121214). The manifest
/// supplies only the model-store roots the entries are checked against.
pub fn load(path: &str, node_id: &str) -> Result<Vec<Space>, String> {
    from_manifest(&ledger::read_manifest_with_common(Path::new(path))?, node_id)
}

/// Claude rules for the registered spaces, by rung (absolute `//` form): `read` reads; `insert` and up also edit and
/// write; `modify` and up also run launchers under the space. `delete` adds no rule here: deletion goes through the
/// `scoped_rm` launcher, which reads the ledger at run time.
pub fn claude_allow_items(spaces: &[Space]) -> Vec<String> {
    let mut out = Vec::new();
    for s in spaces {
        out.push(format!("Read(/{}/**)", s.path));
        if s.level >= Level::Insert {
            out.push(format!("Edit(/{}/**)", s.path));
        }
        if s.level >= Level::Modify {
            out.push(format!("Bash(bash {}/*)", s.path));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_runtime_support::yaml;

    fn man(t: &str) -> Value {
        yaml::from_slice(t.as_bytes()).unwrap()
    }

    #[test]
    fn rules_follow_the_rung() {
        let m = man("registered_external_spaces:\n  sub:\n    - {path: /srv/canary, level: delete, purpose: regression-canary, source: user, reason: r, approval: \"사용자: 등록해\"}\n    - {path: /srv/ro, level: read, purpose: p, source: orchestrator, reason: r}\n");
        let s = from_manifest(&m, "sub").unwrap();
        let items = claude_allow_items(&s);
        assert!(items.contains(&"Read(//srv/canary/**)".to_string()));
        assert!(items.contains(&"Edit(//srv/canary/**)".to_string()));
        assert!(items.contains(&"Bash(bash /srv/canary/*)".to_string()));
        assert!(items.contains(&"Read(//srv/ro/**)".to_string()));
        assert!(!items.contains(&"Edit(//srv/ro/**)".to_string()));
    }

    #[test]
    fn absent_is_empty_and_malformed_fails() {
        assert!(from_manifest(&man("topology: single\n"), "sub").unwrap().is_empty());
        assert!(from_manifest(&man("registered_external_spaces: [1]\n"), "sub").is_err());
    }
}
