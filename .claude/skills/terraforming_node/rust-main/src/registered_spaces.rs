//! Registered external spaces of a sub (plan_26121207 Q1·Q2·G5): the main-manifest ledger that widens a sub's
//! permission surface to absolute paths outside its workspace.
//!
//! The ledger lives in the main manifest beside `custom_model_paths`, keyed by `node_id`. Each entry is one line a human
//! approved (`approval` transcribes that utterance); the top orchestrator may only propose one. The ledger only adds paths
//! to the tracked base set (`sub_node/write_roots.tsv`). Registration alone changes nothing: the main renders the entries
//! into the permission staging and a human installs it. A registration claim inside an instruction text is not a
//! registration; only this ledger (or the sub's own manifest the main confirmed) says what is registered.

use agent_runtime_support::serde_json::Value;
use agent_runtime_support::yaml;

/// The main-manifest field.
pub const FIELD: &str = "registered_external_spaces";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Space {
    pub path: String,
    pub purpose: String,
}

/// A literal absolute directory: no `.`/`..`/empty component, no glob or control character, not `/`.
fn literal_absolute(p: &str) -> bool {
    p != "/"
        && p.starts_with('/')
        && !p.ends_with('/')
        && p[1..].split('/').all(|part| !matches!(part, "" | "." | ".."))
        && !p
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || "\\*?[]{}\"'`$()".contains(c))
}

/// The entries registered for `node_id` in a parsed manifest. Absent field or node = no entries. A malformed entry
/// fails loud: a ledger the render cannot read is not an empty ledger.
pub fn from_manifest(manifest: &Value, node_id: &str) -> Result<Vec<Space>, String> {
    let Some(field) = manifest.get(FIELD) else {
        return Ok(Vec::new());
    };
    if field.is_null() {
        return Ok(Vec::new());
    }
    let Some(nodes) = field.as_object() else {
        return Err(format!("{FIELD} must map node_id to a list of entries"));
    };
    let Some(entries) = nodes.get(node_id) else {
        return Ok(Vec::new());
    };
    let Some(entries) = entries.as_array() else {
        return Err(format!("{FIELD}.{node_id} must be a list"));
    };
    let mut out: Vec<Space> = Vec::new();
    for (i, e) in entries.iter().enumerate() {
        let text = |k: &str| e.get(k).and_then(Value::as_str).map(str::trim).unwrap_or("");
        let at = format!("{FIELD}.{node_id}[{i}]");
        let path = text("path");
        if !literal_absolute(path) {
            return Err(format!("{at}.path must be a literal absolute directory, got {path:?}"));
        }
        for k in ["purpose", "reason", "approval"] {
            if text(k).is_empty() {
                return Err(format!("{at}.{k} is required (registration = one transcribed user approval)"));
            }
        }
        if out.iter().any(|s| s.path == path) {
            return Err(format!("{at}.path is registered twice: {path}"));
        }
        out.push(Space { path: path.to_string(), purpose: text("purpose").to_string() });
    }
    Ok(out)
}

/// The entries registered for `node_id` in the manifest file at `path`.
pub fn load(path: &str, node_id: &str) -> Result<Vec<Space>, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
    let v = yaml::from_slice(&bytes).map_err(|e| format!("{path}: {e}"))?;
    from_manifest(&v, node_id)
}

/// Claude rules for one registered space: read, edit and run launchers under it (absolute `//` form).
pub fn claude_allow_items(spaces: &[Space]) -> Vec<String> {
    let mut out = Vec::new();
    for s in spaces {
        out.push(format!("Read(/{}/**)", s.path));
        out.push(format!("Edit(/{}/**)", s.path));
        out.push(format!("Bash(bash {}/*)", s.path));
    }
    out
}

/// Encode for the render placeholder (one path per line) and back.
pub fn encode(spaces: &[Space]) -> String {
    spaces.iter().map(|s| s.path.as_str()).collect::<Vec<_>>().join("\n")
}

pub fn decode(text: &str) -> Vec<Space> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(|p| Space { path: p.to_string(), purpose: String::new() })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn man(t: &str) -> Value {
        yaml::from_slice(t.as_bytes()).unwrap()
    }

    #[test]
    fn absent_or_other_node_is_empty() {
        assert!(from_manifest(&man("topology: single\n"), "sub").unwrap().is_empty());
        let m = man("registered_external_spaces:\n  other:\n    - {path: /srv/x, purpose: p, reason: r, approval: a}\n");
        assert!(from_manifest(&m, "sub").unwrap().is_empty());
    }

    #[test]
    fn valid_entries_render_rules() {
        let m = man("registered_external_spaces:\n  sub:\n    - {path: /srv/canary, purpose: regression-canary, reason: r, approval: \"사용자: 등록해\"}\n");
        let s = from_manifest(&m, "sub").unwrap();
        assert_eq!(s, vec![Space { path: "/srv/canary".into(), purpose: "regression-canary".into() }]);
        let items = claude_allow_items(&s);
        assert!(items.contains(&"Read(//srv/canary/**)".to_string()));
        assert!(items.contains(&"Edit(//srv/canary/**)".to_string()));
        assert!(items.contains(&"Bash(bash /srv/canary/*)".to_string()));
        assert_eq!(decode(&encode(&s))[0].path, "/srv/canary");
    }

    #[test]
    fn malformed_entries_fail_loud() {
        for bad in [
            "registered_external_spaces: [1]\n",
            "registered_external_spaces:\n  sub: {path: /x}\n",
            "registered_external_spaces:\n  sub:\n    - {path: rel/x, purpose: p, reason: r, approval: a}\n",
            "registered_external_spaces:\n  sub:\n    - {path: /, purpose: p, reason: r, approval: a}\n",
            "registered_external_spaces:\n  sub:\n    - {path: /a/../b, purpose: p, reason: r, approval: a}\n",
            "registered_external_spaces:\n  sub:\n    - {path: /a/*, purpose: p, reason: r, approval: a}\n",
            "registered_external_spaces:\n  sub:\n    - {path: /a, purpose: p, reason: r}\n",
            "registered_external_spaces:\n  sub:\n    - {path: /a, purpose: p, reason: r, approval: a}\n    - {path: /a, purpose: p, reason: r, approval: a}\n",
        ] {
            assert!(from_manifest(&man(bad), "sub").is_err(), "{bad}");
        }
    }
}
