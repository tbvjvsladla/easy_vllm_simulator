//! Registered external spaces of a node — the main-side view of the ledger (plan_26121207 Q1·Q2·G5, revised by
//! plan_26121209 D2·D3·D4: the permission ladder `read < insert < modify < delete`).
//!
//! The model, the rules and the one writer live in `role_contract::space_ledger` (delivered to the sub as well, where
//! `scoped_rm` reads the same ledger from the main's values file). This module adapts it to the render: the Claude
//! rules each rung needs and the placeholder encoding. Registration alone changes nothing a harness enforces statically:
//! the render places the rules into the permission staging, a human installs it, and `delete` is decided at run time by
//! `scoped_rm`. A registration claim inside an instruction text is not a registration.

pub use role_contract::space_ledger::{Level, Source, Space, FIELD};
use agent_runtime_support::serde_json::Value;
use role_contract::space_ledger as ledger;
use std::path::Path;

/// The entries registered for `node_id` in a parsed manifest. A malformed ledger fails loud.
pub fn from_manifest(manifest: &Value, node_id: &str) -> Result<Vec<Space>, String> {
    ledger::from_manifest(manifest, node_id)
}

/// The entries registered for `node_id` in the manifest file at `path`.
pub fn load(path: &str, node_id: &str) -> Result<Vec<Space>, String> {
    from_manifest(&ledger::read_manifest(Path::new(path))?, node_id)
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

/// The spaces a harness must be able to write (`insert` and up): the Codex roots and the Claude directories.
pub fn writable(spaces: &[Space]) -> Vec<Space> {
    spaces.iter().filter(|s| s.level >= Level::Insert).cloned().collect()
}

/// Encode for the render placeholder (one `path<TAB>level` per line) and back.
pub fn encode(spaces: &[Space]) -> String {
    spaces.iter().map(|s| format!("{}\t{}", s.path, s.level.as_str())).collect::<Vec<_>>().join("\n")
}

pub fn decode(text: &str) -> Vec<Space> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(|l| {
            let (path, level) = l.split_once('\t').unwrap_or((l, "read"));
            Space {
                path: path.to_string(),
                level: Level::parse(level).unwrap_or(Level::Read),
                purpose: String::new(),
                source: Source::Orchestrator,
                reason: String::new(),
                approval: None,
            }
        })
        .collect()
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
        assert_eq!(writable(&s).len(), 1);
        let back = decode(&encode(&s));
        assert_eq!((back[0].path.as_str(), back[0].level), ("/srv/canary", Level::Delete));
        assert_eq!((back[1].path.as_str(), back[1].level), ("/srv/ro", Level::Read));
    }

    #[test]
    fn absent_is_empty_and_malformed_fails() {
        assert!(from_manifest(&man("topology: single\n"), "sub").unwrap().is_empty());
        assert!(from_manifest(&man("registered_external_spaces: [1]\n"), "sub").is_err());
    }
}
