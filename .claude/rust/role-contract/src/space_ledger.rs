//! Registered external spaces: the permission ladder over absolute paths outside a node's workspace
//! (plan_26121209 D2·D3·D4 · owner `terraforming_node` supervision).
//!
//! The ledger is the main-manifest field `registered_external_spaces`, keyed by `node_id` (the main included). Each entry
//! is `{path, level, purpose, source, reason, approval?}`. `level` is one rung of the ladder `read < insert < modify <
//! delete`; a higher rung includes every lower one. Moving between `read`, `insert` and `modify`, and lowering any rung,
//! is free. Granting `delete` (at registration or later) needs a transcribed human approval (`approval`); an instruction
//! text that says "registered" or "approved" is not one.
//!
//! The NAS roots (`nas_model_path`, `quant_model_path`) are a separate special layer, `model-store`: derived from the
//! manifest, never written into the ledger, readable, loaded only through the model acquisition gate, never modified or
//! deleted by an agent. A ledger entry at or under a model-store root is refused.
//!
//! What is enforced where: `delete` is enforced at run time by `scoped_rm` (bare `rm` stays denied by both harnesses);
//! `read`/`insert`/`modify` are supervised (the sub reports the external paths it touched and the main's supervisor
//! compares them with the rung). This module is the one reader and the one writer of the ledger text.

use agent_runtime_support::serde_json::{json, Map, Value};
use agent_runtime_support::yaml;
use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

/// The manifest field.
pub const FIELD: &str = "registered_external_spaces";
/// The purpose of a CUSTOM model root (`custom_model_paths` must sit under one of the node's entries with it).
pub const MODEL_ROOT_PURPOSE: &str = "model-root";

/// One rung of the permission ladder, in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Read,
    Insert,
    Modify,
    Delete,
}

impl Level {
    pub const ALL: [Level; 4] = [Level::Read, Level::Insert, Level::Modify, Level::Delete];

    pub fn as_str(self) -> &'static str {
        match self {
            Level::Read => "read",
            Level::Insert => "insert",
            Level::Modify => "modify",
            Level::Delete => "delete",
        }
    }

    pub fn parse(text: &str) -> Option<Level> {
        Level::ALL.into_iter().find(|l| l.as_str() == text)
    }
}

/// Who asked for the registration. A human (`user`: an utterance in the conversation session or a HITL answer) or the
/// top orchestrator (`orchestrator`). The source never grants `delete` by itself; only `approval` does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    User,
    Orchestrator,
}

impl Source {
    pub fn as_str(self) -> &'static str {
        match self {
            Source::User => "user",
            Source::Orchestrator => "orchestrator",
        }
    }

    pub fn parse(text: &str) -> Option<Source> {
        [Source::User, Source::Orchestrator].into_iter().find(|s| s.as_str() == text)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Space {
    pub path: String,
    pub level: Level,
    pub purpose: String,
    pub source: Source,
    pub reason: String,
    /// The transcribed human approval. Required while `level` is `delete`; kept after a lowering.
    pub approval: Option<String>,
}

/// System roots no entry may be or sit under, and `scoped_rm` never deletes (the deny floor of the ladder).
const FLOOR_TREES: [&str; 11] = ["/etc", "/usr", "/boot", "/proc", "/sys", "/dev", "/bin", "/sbin", "/lib", "/lib64", "/var/lib"];
/// Directories that may hold entries below them but are never an entry or a delete target themselves.
const FLOOR_EXACT: [&str; 9] = ["/", "/home", "/root", "/var", "/opt", "/srv", "/mnt", "/media", "/tmp"];

/// A literal absolute directory: no `.`/`..`/empty component, no glob, quote or control character, not `/`.
pub fn literal_absolute(p: &str) -> bool {
    p != "/"
        && p.starts_with('/')
        && !p.ends_with('/')
        && p[1..].split('/').all(|part| !matches!(part, "" | "." | ".."))
        && !p
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || "\\*?[]{}\"'`$()".contains(c))
}

/// `a` is `b` or lies under it (both lexically normal absolute paths).
pub fn within(a: &Path, b: &Path) -> bool {
    a.starts_with(b)
}

/// The path is a floor root, or lies under a floor tree.
pub fn on_floor(p: &Path) -> bool {
    FLOOR_EXACT.iter().any(|f| p == Path::new(f)) || FLOOR_TREES.iter().any(|f| within(p, Path::new(f)))
}

fn text<'a>(e: &'a Value, k: &str) -> &'a str {
    e.get(k).and_then(Value::as_str).map(str::trim).unwrap_or("")
}

/// The model-store roots of a parsed manifest (the NAS special layer): `nas_model_path` and `quant_model_path` when they
/// are absolute.
pub fn model_store_roots(manifest: &Value) -> Vec<String> {
    ["nas_model_path", "quant_model_path"]
        .into_iter()
        .filter_map(|k| manifest.get(k).and_then(Value::as_str).map(str::trim))
        .filter(|p| p.starts_with('/') && *p != "/")
        .map(|p| p.trim_end_matches('/').to_string())
        .collect()
}

fn parse_entry(e: &Value, at: &str, stores: &[String]) -> Result<Space, String> {
    if !e.is_object() {
        return Err(format!("{at} must be a mapping"));
    }
    let path = text(e, "path");
    check_path(path, stores).map_err(|m| format!("{at}.path {m}"))?;
    let level = Level::parse(text(e, "level"))
        .ok_or_else(|| format!("{at}.level must be one of read|insert|modify|delete, got {:?}", text(e, "level")))?;
    let source = Source::parse(text(e, "source"))
        .ok_or_else(|| format!("{at}.source must be user|orchestrator, got {:?}", text(e, "source")))?;
    for k in ["purpose", "reason"] {
        if text(e, k).is_empty() {
            return Err(format!("{at}.{k} is required"));
        }
    }
    let approval = Some(text(e, "approval")).filter(|a| !a.is_empty()).map(str::to_string);
    if level == Level::Delete && approval.is_none() {
        return Err(format!("{at}: level delete needs a transcribed human approval (approval)"));
    }
    Ok(Space {
        path: path.to_string(),
        level,
        purpose: text(e, "purpose").to_string(),
        source,
        reason: text(e, "reason").to_string(),
        approval,
    })
}

/// A path an entry may hold: literal absolute, off the floor, not at or under (nor above) a model-store root.
pub fn check_path(path: &str, stores: &[String]) -> Result<(), String> {
    if !literal_absolute(path) {
        return Err(format!("must be a literal absolute directory, got {path:?}"));
    }
    let p = Path::new(path);
    if on_floor(p) {
        return Err(format!("is on the system floor: {path}"));
    }
    if let Some(s) = stores.iter().find(|s| within(p, Path::new(s)) || within(Path::new(s), p)) {
        return Err(format!("overlaps the model-store root {s} (the NAS layer is derived, never registered)"));
    }
    Ok(())
}

/// Every node's entries in a parsed manifest. Absent or null field = empty. A malformed entry fails loud: a ledger the
/// reader cannot read is not an empty ledger.
pub fn all_from_manifest(manifest: &Value) -> Result<BTreeMap<String, Vec<Space>>, String> {
    let mut out = BTreeMap::new();
    let field = match manifest.get(FIELD) {
        None | Some(Value::Null) => return Ok(out),
        Some(f) => f,
    };
    let nodes = field.as_object().ok_or_else(|| format!("{FIELD} must map node_id to a list of entries"))?;
    let stores = model_store_roots(manifest);
    for (node, entries) in nodes {
        let list = entries.as_array().ok_or_else(|| format!("{FIELD}.{node} must be a list"))?;
        let mut spaces: Vec<Space> = Vec::new();
        for (i, e) in list.iter().enumerate() {
            let s = parse_entry(e, &format!("{FIELD}.{node}[{i}]"), &stores)?;
            if let Some(o) = spaces.iter().find(|o| within(Path::new(&o.path), Path::new(&s.path)) || within(Path::new(&s.path), Path::new(&o.path))) {
                return Err(format!("{FIELD}.{node}[{i}].path {} overlaps {}", s.path, o.path));
            }
            spaces.push(s);
        }
        out.insert(node.clone(), spaces);
    }
    Ok(out)
}

/// The entries registered for `node_id`.
pub fn from_manifest(manifest: &Value, node_id: &str) -> Result<Vec<Space>, String> {
    Ok(all_from_manifest(manifest)?.remove(node_id).unwrap_or_default())
}

/// Parse a manifest (or values) file.
pub fn read_manifest(path: &Path) -> Result<Value, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    yaml::from_slice(&bytes).map_err(|e| format!("{}: {e}", path.display()))
}

/// The `node_id` the manifest describes itself as: the node whose `role` is `self_role` (default `main`); its `node_id`,
/// else the role name.
pub fn self_node_id(manifest: &Value) -> String {
    let role = manifest.get("self_role").and_then(Value::as_str).map(str::trim).filter(|r| !r.is_empty()).unwrap_or("main");
    manifest
        .get("nodes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .find(|n| n.get("role").and_then(Value::as_str) == Some(role))
        .and_then(|n| n.get("node_id").and_then(Value::as_str))
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .unwrap_or(role)
        .to_string()
}

/// F3·F4 of the CUSTOM audit: with `model_source: custom`, every `custom_model_paths` value must be an absolute path
/// under one of `node_id`'s entries whose purpose is `model-root`. Returns the problems (empty = consistent).
pub fn custom_root_problems(manifest: &Value, node_id: &str) -> Vec<String> {
    if manifest.get("model_source").and_then(Value::as_str) != Some("custom") {
        return Vec::new();
    }
    let spaces = match from_manifest(manifest, node_id) {
        Ok(s) => s,
        Err(e) => return vec![e],
    };
    let roots: Vec<&Space> = spaces.iter().filter(|s| s.purpose == MODEL_ROOT_PURPOSE).collect();
    let mut out = Vec::new();
    if roots.len() != 1 {
        out.push(format!(
            "CUSTOM mode needs exactly one {MODEL_ROOT_PURPOSE} space on node {node_id} (it is the one /app/models mount source), found {}",
            roots.len()
        ));
    }
    let map = manifest.get("custom_model_paths").and_then(Value::as_object);
    for (model, path) in map.into_iter().flatten() {
        let p = path.as_str().map(str::trim).unwrap_or("");
        if !p.starts_with('/') {
            out.push(format!("custom_model_paths.{model} must be an absolute path, got {p:?}"));
        } else if !roots.iter().any(|r| within(Path::new(p.trim_end_matches('/')), Path::new(&r.path))) {
            out.push(format!(
                "custom_model_paths.{model} ({p}) is not under a registered {MODEL_ROOT_PURPOSE} space of node {node_id} — register it in {FIELD} first"
            ));
        }
    }
    out
}

/// The host root mounted at `/app/models` and its source (plan_26121209 F1): the node's one `model-root` space in
/// CUSTOM mode, `nas_model_path` otherwise. Empty when neither is declared (callers fail closed with their own text).
pub fn model_mount_root(manifest: &Value) -> Result<(String, &'static str), String> {
    if manifest.get("model_source").and_then(Value::as_str) != Some("custom") {
        let nas = manifest.get("nas_model_path").and_then(Value::as_str).unwrap_or("").trim().to_string();
        return Ok((nas, "manifest.nas_model_path"));
    }
    let node = self_node_id(manifest);
    if let Some(p) = custom_root_problems(manifest, &node).into_iter().next() {
        return Err(p);
    }
    let spaces = from_manifest(manifest, &node)?;
    let root = spaces.into_iter().find(|s| s.purpose == MODEL_ROOT_PURPOSE).map(|s| s.path).unwrap_or_default();
    Ok((root, "registered_external_spaces model-root"))
}

// ── the delete gate ───────────────────────────────────────────────────────────────────────────────

/// Why a delete is held for a human (a HITL, then a `delete` grant, then a reissue).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Held {
    /// No entry covers the target.
    Unregistered,
    /// The covering entry's rung is below `delete`.
    Below { space: String, level: Level },
}

/// Why a delete is never possible through the gate (no approval path).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Forbidden {
    NotAbsolute,
    Floor,
    Workspace,
    ModelStore(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RmVerdict {
    Allow { space: String },
    Held(Held),
    Forbidden(Forbidden),
}

impl RmVerdict {
    pub fn word(&self) -> &'static str {
        match self {
            RmVerdict::Allow { .. } => "allow",
            RmVerdict::Held(_) => "held",
            RmVerdict::Forbidden(_) => "forbidden",
        }
    }

    pub fn reason(&self) -> String {
        match self {
            RmVerdict::Allow { space } => format!("under delete space {space}"),
            RmVerdict::Held(Held::Unregistered) => "unregistered space: a human must approve a delete grant".into(),
            RmVerdict::Held(Held::Below { space, level }) => {
                format!("space {space} is at level {} (delete needs a human approval)", level.as_str())
            }
            RmVerdict::Forbidden(Forbidden::NotAbsolute) => "target is not an absolute path".into(),
            RmVerdict::Forbidden(Forbidden::Floor) => "target is on the system floor".into(),
            RmVerdict::Forbidden(Forbidden::Workspace) => "target is the workspace, inside it or above it".into(),
            RmVerdict::Forbidden(Forbidden::ModelStore(s)) => format!("target touches the model-store root {s} (NAS layer: no delete)"),
        }
    }
}

/// Lexical normal form of an absolute path (`.` dropped, `..` resolved; never above `/`). `None` if not absolute.
pub fn lexical(p: &Path) -> Option<PathBuf> {
    if !p.is_absolute() {
        return None;
    }
    let mut out = PathBuf::from("/");
    for c in p.components() {
        match c {
            Component::RootDir | Component::CurDir | Component::Prefix(_) => {}
            Component::ParentDir => {
                out.pop();
            }
            Component::Normal(n) => out.push(n),
        }
    }
    Some(out)
}

/// The verdict for deleting `target` (already resolved: parent canonical, final component kept). `workspace` is the
/// node's workspace; `stores` the model-store roots; `spaces` the node's entries.
pub fn rm_verdict(target: &Path, workspace: &Path, stores: &[String], spaces: &[Space]) -> RmVerdict {
    let Some(t) = lexical(target) else {
        return RmVerdict::Forbidden(Forbidden::NotAbsolute);
    };
    if on_floor(&t) {
        return RmVerdict::Forbidden(Forbidden::Floor);
    }
    if within(&t, workspace) || within(workspace, &t) {
        return RmVerdict::Forbidden(Forbidden::Workspace);
    }
    if let Some(s) = stores.iter().find(|s| within(&t, Path::new(s)) || within(Path::new(s), &t)) {
        return RmVerdict::Forbidden(Forbidden::ModelStore(s.clone()));
    }
    // A target above a registered space would delete the space with its surroundings: not covered by it.
    let cover = spaces
        .iter()
        .filter(|s| within(&t, Path::new(&s.path)))
        .max_by_key(|s| s.path.len());
    match cover {
        Some(s) if s.level == Level::Delete => RmVerdict::Allow { space: s.path.clone() },
        Some(s) => RmVerdict::Held(Held::Below { space: s.path.clone(), level: s.level }),
        None => RmVerdict::Held(Held::Unregistered),
    }
}

// ── the writer ────────────────────────────────────────────────────────────────────────────────────

/// A ledger change. `approval` is required to reach `delete`.
#[derive(Clone, Debug)]
pub enum Change {
    Register(Space),
    SetLevel { path: String, level: Level, approval: Option<String> },
    Remove { path: String },
}

/// Apply a change to the parsed ledger (`node_id`'s list), with the same rules the reader enforces.
pub fn apply(
    ledger: &mut BTreeMap<String, Vec<Space>>,
    node_id: &str,
    change: Change,
    stores: &[String],
) -> Result<(), String> {
    let mut list = ledger.get(node_id).cloned().unwrap_or_default();
    apply_to(&mut list, node_id, change, stores)?;
    if list.is_empty() {
        ledger.remove(node_id);
    } else {
        ledger.insert(node_id.to_string(), list);
    }
    Ok(())
}

fn apply_to(list: &mut Vec<Space>, node_id: &str, change: Change, stores: &[String]) -> Result<(), String> {
    match change {
        Change::Register(s) => {
            check_path(&s.path, stores)?;
            if s.level == Level::Delete && s.approval.as_deref().map(str::trim).unwrap_or("").is_empty() {
                return Err("delete needs a transcribed human approval (--approval)".into());
            }
            if let Some(o) = list.iter().find(|o| within(Path::new(&o.path), Path::new(&s.path)) || within(Path::new(&s.path), Path::new(&o.path))) {
                return Err(format!("{} overlaps the registered {}", s.path, o.path));
            }
            list.push(s);
        }
        Change::SetLevel { path, level, approval } => {
            let s = list.iter_mut().find(|s| s.path == path).ok_or_else(|| format!("{path} is not registered for {node_id}"))?;
            if level == Level::Delete && s.level != Level::Delete {
                let a = approval.as_deref().map(str::trim).unwrap_or("");
                if a.is_empty() {
                    return Err("raising to delete needs a transcribed human approval (--approval)".into());
                }
                s.approval = Some(a.to_string());
            }
            s.level = level;
        }
        Change::Remove { path } => {
            let before = list.len();
            list.retain(|s| s.path != path);
            if list.len() == before {
                return Err(format!("{path} is not registered for {node_id}"));
            }
        }
    }
    Ok(())
}

fn entry_json(s: &Space) -> Value {
    let mut m = Map::new();
    m.insert("path".into(), json!(s.path));
    m.insert("level".into(), json!(s.level.as_str()));
    m.insert("purpose".into(), json!(s.purpose));
    m.insert("source".into(), json!(s.source.as_str()));
    m.insert("reason".into(), json!(s.reason));
    if let Some(a) = &s.approval {
        m.insert("approval".into(), json!(a));
    }
    Value::Object(m)
}

/// The ledger as JSON (for reports and the values file).
pub fn to_json(ledger: &BTreeMap<String, Vec<Space>>) -> Value {
    Value::Object(ledger.iter().map(|(n, l)| (n.clone(), Value::Array(l.iter().map(entry_json).collect()))).collect())
}

/// The ledger block this writer owns: `FIELD:` then one JSON flow mapping per entry (valid YAML). An empty ledger is
/// `FIELD: {}`.
pub fn render_block(ledger: &BTreeMap<String, Vec<Space>>) -> String {
    if ledger.is_empty() {
        return format!("{FIELD}: {{}}\n");
    }
    let mut out = format!("{FIELD}:  # writer: space_ledger.sh only (plan_26121209)\n");
    for (node, list) in ledger {
        out.push_str(&format!("  {}:\n", json!(node)));
        for s in list {
            out.push_str(&format!("    - {}\n", entry_json(s)));
        }
    }
    out
}

fn top_level_key(line: &str) -> bool {
    !line.is_empty() && !line.starts_with([' ', '\t', '#', '-'])
}

/// Replace the top-level `FIELD` block of a manifest text (up to the next top-level key), or append it. Every other
/// byte, comments included, is kept.
pub fn replace_block(manifest_text: &str, block: &str) -> String {
    let lines: Vec<&str> = manifest_text.split_inclusive('\n').collect();
    let start = lines.iter().position(|l| l.starts_with(&format!("{FIELD}:")));
    let Some(start) = start else {
        let mut out = manifest_text.to_string();
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        out.push_str(block);
        return out;
    };
    let end = lines[start + 1..]
        .iter()
        .position(|l| top_level_key(l.trim_end_matches(['\n', '\r'])))
        .map(|i| start + 1 + i)
        .unwrap_or(lines.len());
    let mut out: String = lines[..start].concat();
    out.push_str(block);
    out.push_str(&lines[end..].concat());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn man(t: &str) -> Value {
        yaml::from_slice(t.as_bytes()).unwrap()
    }

    fn space(path: &str, level: Level) -> Space {
        Space {
            path: path.into(),
            level,
            purpose: "orchestrator-space".into(),
            source: Source::Orchestrator,
            reason: "r".into(),
            approval: (level == Level::Delete).then(|| "사용자: 승인".to_string()),
        }
    }

    #[test]
    fn ladder_entries_parse_and_delete_needs_approval() {
        let m = man("registered_external_spaces:\n  sub:\n    - {path: /data/kit, level: modify, purpose: orchestrator-space, source: orchestrator, reason: r}\n    - {path: /data/canary, level: delete, purpose: regression-canary, source: user, reason: r, approval: \"사용자: 등록\"}\n");
        let s = from_manifest(&m, "sub").unwrap();
        assert_eq!(s[0].level, Level::Modify);
        assert_eq!(s[1].level, Level::Delete);
        assert!(from_manifest(&m, "main").unwrap().is_empty());
        let bad = man("registered_external_spaces:\n  sub:\n    - {path: /data/kit, level: delete, purpose: p, source: orchestrator, reason: r}\n");
        assert!(from_manifest(&bad, "sub").is_err());
    }

    #[test]
    fn malformed_entries_fail_loud() {
        let nas = "nas_model_path: /mnt/llm/Model\n";
        for bad in [
            "registered_external_spaces: [1]\n".to_string(),
            "registered_external_spaces:\n  sub: {path: /x}\n".into(),
            "registered_external_spaces:\n  sub:\n    - {path: rel/x, level: read, purpose: p, source: user, reason: r}\n".into(),
            "registered_external_spaces:\n  sub:\n    - {path: /data/x, level: all, purpose: p, source: user, reason: r}\n".into(),
            "registered_external_spaces:\n  sub:\n    - {path: /data/x, level: read, purpose: p, source: top, reason: r}\n".into(),
            "registered_external_spaces:\n  sub:\n    - {path: /etc/x, level: read, purpose: p, source: user, reason: r}\n".into(),
            "registered_external_spaces:\n  sub:\n    - {path: /home, level: read, purpose: p, source: user, reason: r}\n".into(),
            "registered_external_spaces:\n  sub:\n    - {path: /data/x, level: read, purpose: p, source: user, reason: r}\n    - {path: /data/x/y, level: read, purpose: p, source: user, reason: r}\n".into(),
            format!("{nas}registered_external_spaces:\n  sub:\n    - {{path: /mnt/llm/Model/x, level: read, purpose: p, source: user, reason: r}}\n"),
            format!("{nas}registered_external_spaces:\n  sub:\n    - {{path: /mnt/llm, level: read, purpose: p, source: user, reason: r}}\n"),
        ] {
            assert!(all_from_manifest(&man(&bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn rm_verdicts() {
        let ws = Path::new("/home/u/ws");
        let stores = vec!["/mnt/llm/Model".to_string()];
        let spaces = vec![space("/data/kit", Level::Modify), space("/data/canary", Level::Delete)];
        let v = |p: &str| rm_verdict(Path::new(p), ws, &stores, &spaces);
        assert_eq!(v("/data/canary/run1"), RmVerdict::Allow { space: "/data/canary".into() });
        assert_eq!(v("/data/canary"), RmVerdict::Allow { space: "/data/canary".into() });
        assert_eq!(v("/data/kit/a"), RmVerdict::Held(Held::Below { space: "/data/kit".into(), level: Level::Modify }));
        assert_eq!(v("/data/other"), RmVerdict::Held(Held::Unregistered));
        assert_eq!(v("/data"), RmVerdict::Held(Held::Unregistered));
        assert_eq!(v("/data/canary/../kit/a").word(), "held");
        assert_eq!(v("/data/canary/../../etc/x"), RmVerdict::Forbidden(Forbidden::Floor));
        assert_eq!(v("/home/u/ws/output"), RmVerdict::Forbidden(Forbidden::Workspace));
        assert_eq!(v("/home/u"), RmVerdict::Forbidden(Forbidden::Workspace));
        assert_eq!(v("/mnt/llm/Model/q"), RmVerdict::Forbidden(Forbidden::ModelStore("/mnt/llm/Model".into())));
        assert_eq!(v("/mnt"), RmVerdict::Forbidden(Forbidden::Floor));
        assert_eq!(v("rel"), RmVerdict::Forbidden(Forbidden::NotAbsolute));
    }

    #[test]
    fn writer_round_trip_and_grant_rule() {
        let mut l = BTreeMap::new();
        apply(&mut l, "sub", Change::Register(space("/data/kit", Level::Modify)), &[]).unwrap();
        assert!(apply(&mut l, "sub", Change::SetLevel { path: "/data/kit".into(), level: Level::Delete, approval: None }, &[]).is_err());
        apply(&mut l, "sub", Change::SetLevel { path: "/data/kit".into(), level: Level::Read, approval: None }, &[]).unwrap();
        apply(&mut l, "sub", Change::SetLevel { path: "/data/kit".into(), level: Level::Delete, approval: Some("사용자: 삭제 승인".into()) }, &[]).unwrap();
        let mut unapproved = space("/data/x", Level::Delete);
        unapproved.approval = None;
        assert!(apply(&mut l, "main", Change::Register(unapproved), &[]).is_err());
        assert!(apply(&mut l, "sub", Change::Register(space("/data/kit/in", Level::Read)), &[]).is_err());
        let text = "topology: single  # 사람 주석\nregistered_external_spaces: {}\nnodes: []\n";
        let out = replace_block(text, &render_block(&l));
        assert!(out.starts_with("topology: single  # 사람 주석\n"));
        assert!(out.ends_with("nodes: []\n"));
        let back = all_from_manifest(&man(&out)).unwrap();
        assert_eq!(back, l);
        apply(&mut l, "sub", Change::Remove { path: "/data/kit".into() }, &[]).unwrap();
        let out2 = replace_block(&out, &render_block(&l));
        assert!(all_from_manifest(&man(&out2)).unwrap().is_empty());
        assert!(out2.contains("nodes: []\n"));
        let appended = replace_block("topology: single", &render_block(&back));
        assert_eq!(all_from_manifest(&man(&appended)).unwrap(), back);
    }

    #[test]
    fn custom_roots_must_be_registered_model_roots() {
        let base = "model_source: custom\nself_role: main\ncustom_model_paths: {m1: /data/models/m1}\n";
        assert_eq!(custom_root_problems(&man(base), "main").len(), 2);
        assert!(model_mount_root(&man(base)).is_err());
        let ok = format!("{base}registered_external_spaces:\n  main:\n    - {{path: /data/models, level: insert, purpose: model-root, source: user, reason: r}}\n");
        assert!(custom_root_problems(&man(&ok), "main").is_empty());
        assert_eq!(self_node_id(&man(&ok)), "main");
        assert_eq!(model_mount_root(&man(&ok)).unwrap(), ("/data/models".to_string(), "registered_external_spaces model-root"));
        let two = format!("{ok}    - {{path: /data/more, level: read, purpose: model-root, source: user, reason: r}}\n");
        assert!(custom_root_problems(&man(&two), "main").iter().any(|p| p.contains("exactly one")));
        let managed = "model_source: managed\nnas_model_path: /mnt/nas\ncustom_model_paths: {m1: /x}\n";
        assert!(custom_root_problems(&man(managed), "main").is_empty());
        assert_eq!(model_mount_root(&man(managed)).unwrap().0, "/mnt/nas");
    }
}
