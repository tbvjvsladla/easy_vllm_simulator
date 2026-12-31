//! Registered external spaces: the permission ladder over absolute paths outside a node's workspace
//! (plan_26121209 D2·D3·D4 · owner `terraforming_node` supervision).
//!
//! The ledger is the field `registered_external_spaces` of the common-layer file [`COMMON_FILE`] (one per node, shared by
//! every topology and checkout · plan_26121214), keyed by `node_id` (the main included). Each entry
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
/// The purpose of a CUSTOM model root (`custom_model_path` must sit under one of the node's entries with it).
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

/// Parse a manifest (or values) file as written, without the common ledger. Readers of the ledger use
/// [`read_manifest_with_common`].
pub fn read_manifest(path: &Path) -> Result<Value, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    yaml::from_slice(&bytes).map_err(|e| format!("{}: {e}", path.display()))
}

// ── the common-layer home (plan_26121214) ─────────────────────────────────────────────────────────

/// The one home of the ledger, relative to the main work tree. The ledger is common-layer: a branch switch
/// (single ↔ multi) changes which skills and constitution layer are visible, never which external spaces a node holds,
/// so the ledger does not live in a topology's `output/<t>/manifest.yaml`. The file is untracked (`output/*` is runtime
/// data) and a checkout never touches it.
pub const COMMON_FILE: &str = "output/registered_external_spaces.yaml";

/// The workspace a manifest or values file belongs to: `W/output/<t>/<file>` → `W`.
pub fn workspace_of(file: &Path) -> Option<PathBuf> {
    let topo_dir = file.parent()?;
    let output = topo_dir.parent()?;
    (output.file_name()? == "output").then(|| output.parent().map(Path::to_path_buf)).flatten()
}

/// The main work tree of a checkout. A linked worktree (`.git` is a file `gitdir: <common>/worktrees/<name>`) resolves to
/// the work tree that owns the common git dir, so every checkout of one node reads one ledger; any other workspace is
/// its own main work tree.
pub fn main_work_tree(ws: &Path) -> PathBuf {
    let dot_git = ws.join(".git");
    let Ok(text) = std::fs::read_to_string(&dot_git) else {
        return ws.to_path_buf();
    };
    let Some(gitdir) = text.lines().find_map(|l| l.strip_prefix("gitdir:")).map(str::trim) else {
        return ws.to_path_buf();
    };
    let gitdir = if Path::new(gitdir).is_absolute() { PathBuf::from(gitdir) } else { ws.join(gitdir) };
    let common = match std::fs::read_to_string(gitdir.join("commondir")) {
        Ok(c) if Path::new(c.trim()).is_absolute() => PathBuf::from(c.trim()),
        Ok(c) => gitdir.join(c.trim()),
        Err(_) => return ws.to_path_buf(),
    };
    let common = std::fs::canonicalize(&common).unwrap_or(common);
    match (common.file_name(), common.parent()) {
        (Some(n), Some(p)) if n == ".git" => p.to_path_buf(),
        _ => ws.to_path_buf(),
    }
}

/// The ledger file of a workspace.
pub fn common_path(ws: &Path) -> PathBuf {
    main_work_tree(ws).join(COMMON_FILE)
}

/// The ledger field as stored in the common file. An absent file is an empty ledger (nothing registered yet); an
/// unreadable one fails loud.
pub fn read_common(ws: &Path) -> Result<Value, String> {
    let path = common_path(ws);
    let bytes = match std::fs::read(&path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Value::Object(Map::new())),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    let v: Value = yaml::from_slice(&bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    match v.get(FIELD) {
        None | Some(Value::Null) => Ok(Value::Object(Map::new())),
        Some(f) => Ok(f.clone()),
    }
}

/// Put the common ledger into a parsed manifest (or values file) in place of whatever the file itself carries. A copy
/// left in a manifest by an older writer or assembly is not read: the common file is the one authority, and its absence
/// means an empty ledger, never the copy.
pub fn overlay_common(manifest: &mut Value, ws: &Path) -> Result<(), String> {
    let field = read_common(ws)?;
    if let Some(m) = manifest.as_object_mut() {
        m.insert(FIELD.to_string(), field);
        Ok(())
    } else {
        Err("manifest must be a mapping".into())
    }
}

/// Parse a manifest (or values) file `W/output/<t>/<file>` and put the common ledger of `W` into it. A file outside that
/// layout cannot name its workspace and is refused (the ledger would be silently empty).
pub fn read_manifest_with_common(path: &Path) -> Result<Value, String> {
    let ws = workspace_of(path).ok_or_else(|| format!("{}: not under <workspace>/output/<topology>/ — cannot find the common ledger", path.display()))?;
    let mut m = read_manifest(path)?;
    overlay_common(&mut m, &ws)?;
    Ok(m)
}

/// Write the ledger to the common file (atomic replace).
pub fn write_common(ws: &Path, ledger: &BTreeMap<String, Vec<Space>>) -> Result<PathBuf, String> {
    let path = common_path(ws);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let text = format!("# 등록 외부 공간 원장 — 공통층 단일 거처(plan_26121214). writer: space_ledger.sh 만.\n{}", render_block(ledger));
    let tmp = path.with_extension("yaml.tmp");
    std::fs::write(&tmp, text).map_err(|e| format!("{}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, &path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(path)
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

/// The manifest field that points at the one CUSTOM model index root (symmetric to `nas_model_path`).
pub const CUSTOM_ROOT_FIELD: &str = "custom_model_path";
/// The retired per-model map `{dir: host path}`. It is only read for compatibility, never written.
pub const LEGACY_CUSTOM_MAP_FIELD: &str = "custom_model_paths";

/// The common parent directory of the legacy map's values (each model directory's parent, component-wise). `None` when the
/// map is absent or empty, a value is not an absolute path, or the only common ancestor is `/` (too broad to be a root).
pub fn legacy_common_root(manifest: &Value) -> Option<String> {
    let map = manifest.get(LEGACY_CUSTOM_MAP_FIELD).and_then(Value::as_object)?;
    let mut common: Option<PathBuf> = None;
    for path in map.values() {
        let p = Path::new(path.as_str()?.trim().trim_end_matches('/'));
        if !p.is_absolute() {
            return None;
        }
        let parent = p.parent()?.to_path_buf();
        common = Some(match common {
            None => parent,
            Some(c) => c.components().zip(parent.components()).take_while(|(a, b)| a == b).map(|(a, _)| a).collect(),
        });
    }
    let root = common?;
    (root.components().count() > 1).then(|| root.to_string_lossy().into_owned())
}

/// The CUSTOM model index root of a manifest: `custom_model_path` when set, otherwise the common parent of a legacy
/// `custom_model_paths` map, otherwise empty. The individual models are indexed under it at run time, not listed.
pub fn effective_custom_root(manifest: &Value) -> String {
    let own = manifest.get(CUSTOM_ROOT_FIELD).and_then(Value::as_str).map(str::trim).unwrap_or("");
    if !own.is_empty() {
        return own.to_string();
    }
    legacy_common_root(manifest).unwrap_or_default()
}

/// F3·F4 of the CUSTOM audit: with `model_source: custom`, the `custom_model_path` root (and every value of a legacy
/// `custom_model_paths` map) must be an absolute path under one of `node_id`'s entries whose purpose is `model-root`.
/// Returns the problems (empty = consistent). An empty pointer is allowed: the model-root space is the mount source.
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
    let mut check = |label: &str, p: &str| {
        if !p.starts_with('/') {
            out.push(format!("{label} must be an absolute path, got {p:?}"));
        } else if !roots.iter().any(|r| within(Path::new(p.trim_end_matches('/')), Path::new(&r.path))) {
            out.push(format!(
                "{label} ({p}) is not under a registered {MODEL_ROOT_PURPOSE} space of node {node_id} — register it in {FIELD} first"
            ));
        }
    };
    let own = manifest.get(CUSTOM_ROOT_FIELD).and_then(Value::as_str).map(str::trim).unwrap_or("");
    if !own.is_empty() {
        check(CUSTOM_ROOT_FIELD, own);
    } else if let Some(map) = manifest.get(LEGACY_CUSTOM_MAP_FIELD).and_then(Value::as_object) {
        for (model, path) in map {
            check(&format!("{LEGACY_CUSTOM_MAP_FIELD}.{model}"), path.as_str().map(str::trim).unwrap_or(""));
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

pub fn custom_mount_root(base: &Path) -> Result<Option<String>, String> {
    let manifest = base.join("manifest.yaml");
    let doc = read_manifest(&manifest)?;
    if doc.get("model_source").and_then(|v| v.as_str()) != Some("custom") {
        return Ok(None);
    }
    let merged = read_manifest_with_common(&manifest)?;
    model_mount_root(&merged).map(|(root, _)| Some(root))
}

#[cfg(test)]
mod custom_root_tests {
    use super::*;
    #[test]
    fn custom_uses_common_ledger_and_missing_ledger_fails() {
        let dir = std::env::temp_dir().join(format!("evs-smoke-ledger-{}", std::process::id()));
        let base = dir.join("output/single");
        std::fs::create_dir_all(&base).unwrap();
        std::fs::write(
            base.join("manifest.yaml"),
            "model_source: custom\nregistered_external_spaces: {}\n",
        )
        .unwrap();
        assert!(custom_mount_root(&base).is_err());
        std::fs::write(dir.join("output/registered_external_spaces.yaml"), "registered_external_spaces:\n  main:\n    - {path: /data/models, level: insert, purpose: model-root, source: user, reason: approved}\n").unwrap();
        assert_eq!(
            custom_mount_root(&base).unwrap().as_deref(),
            Some("/data/models")
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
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

// ── the run-time gate (plan_26121214 · managed space gate hook) ──────────────────────────────────────────

/// The node a workspace obeys and its ledger: the common file, the node the checkout's manifests describe (or `node_id`),
/// and the model-store roots every manifest and values file under `W/output/{single,multi}/` names. Shared by
/// `scoped_rm` and the space gate hook, so the two read one authority the same way.
pub struct NodeAuthority {
    pub node_id: String,
    pub source: PathBuf,
    pub spaces: Vec<Space>,
    pub stores: Vec<String>,
}

/// The values file the main delivers to a sub (`output/<t>/sub_main_values.yaml`); read for model-store roots only.
pub const VALUES_FILE: &str = "sub_main_values.yaml";

pub fn node_authority(workspace: &Path, node_id: Option<&str>) -> Result<NodeAuthority, String> {
    let mut own_ids: Vec<String> = Vec::new();
    let mut stores: Vec<String> = Vec::new();
    for topology in ["single", "multi"] {
        let dir = workspace.join("output").join(topology);
        for (name, own) in [("manifest.yaml", true), (VALUES_FILE, false)] {
            let path = dir.join(name);
            if !path.is_file() {
                continue;
            }
            let m = read_manifest(&path)?;
            stores.extend(model_store_roots(&m));
            if own {
                own_ids.push(self_node_id(&m));
            }
        }
    }
    stores.sort();
    stores.dedup();
    own_ids.sort();
    own_ids.dedup();
    let node_id = match (node_id, own_ids.as_slice()) {
        (Some(n), _) => n.to_string(),
        (None, [one]) => one.clone(),
        (None, []) => return Err(format!("no manifest under {}/output/{{single,multi}} names this node (pass --node-id)", workspace.display())),
        (None, many) => return Err(format!("the manifests name different nodes {many:?} (pass --node-id)")),
    };
    let common = read_common(workspace)?;
    let mut m = Map::new();
    m.insert(FIELD.to_string(), common);
    let spaces = from_manifest(&Value::Object(m), &node_id)?;
    Ok(NodeAuthority { node_id, source: common_path(workspace), spaces, stores })
}

/// The space gate's answer for one write or one script run outside the workspace. `Silent` means the gate says
/// nothing and the installed static rules decide (a PreToolUse hook that answers nothing does not refuse — H0).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GateVerdict {
    Silent,
    Allow { space: String },
    Deny { reason: &'static str, detail: String },
}

/// The path a write or a run acts on: lexical normal form (relative paths against `cwd`), symbolic links of the
/// existing prefix resolved, so a link inside the workspace to an outside directory is judged where it lands.
pub fn resolve_target(target: &str, cwd: &Path) -> Option<PathBuf> {
    let p = Path::new(target);
    let abs = if p.is_absolute() { p.to_path_buf() } else { cwd.join(p) };
    let lex = lexical(&abs)?;
    let mut existing = lex.clone();
    let mut rest: Vec<std::ffi::OsString> = Vec::new();
    while !existing.exists() {
        match (existing.file_name().map(|n| n.to_os_string()), existing.parent()) {
            (Some(n), Some(parent)) => {
                rest.push(n);
                existing = parent.to_path_buf();
            }
            _ => break,
        }
    }
    let mut out = std::fs::canonicalize(&existing).unwrap_or(existing);
    for n in rest.into_iter().rev() {
        out.push(n);
    }
    Some(out)
}

fn covering<'a>(t: &Path, spaces: &'a [Space]) -> Option<&'a Space> {
    spaces.iter().filter(|s| within(t, Path::new(&s.path))).max_by_key(|s| s.path.len())
}

/// A write (`Edit`·`Write`·`MultiEdit`·`NotebookEdit`) to `target` (resolved). Inside the workspace the gate is silent
/// (the static rules own it); outside, a model-store root is denied, a space at `insert` and up is silent, a `read`
/// space is `level_exceeded`, anything else `unregistered_external_write`. `ledger` is the node's entries, or the reason
/// the ledger could not be read (then every outside write is denied). The ledger file itself is `ledger_write`.
pub fn write_verdict(target: &Path, workspace: &Path, stores: &[String], ledger: &Result<Vec<Space>, String>) -> GateVerdict {
    // The ledger has one writer (`space_ledger.sh` on the main); an agent's file tool never edits it, here or delivered.
    if target == workspace.join(COMMON_FILE) {
        return GateVerdict::Deny { reason: "ledger_write", detail: format!("{} is the registered external spaces ledger (writer: space_ledger.sh on the main)", target.display()) };
    }
    if within(target, workspace) {
        return GateVerdict::Silent;
    }
    if let Some(s) = stores.iter().find(|s| within(target, Path::new(s))) {
        return GateVerdict::Deny { reason: "model_store", detail: format!("{} is under the model-store root {s} (NAS layer: read only)", target.display()) };
    }
    let spaces = match ledger {
        Ok(s) => s,
        Err(m) => return GateVerdict::Deny { reason: "ledger_unreadable", detail: m.clone() },
    };
    match covering(target, spaces) {
        Some(s) if s.level >= Level::Insert => GateVerdict::Silent,
        Some(s) => GateVerdict::Deny {
            reason: "level_exceeded",
            detail: format!("{} is in the space {} at level {} (a write needs insert or above)", target.display(), s.path, s.level.as_str()),
        },
        None => GateVerdict::Deny {
            reason: "unregistered_external_write",
            detail: format!("{} is outside the workspace and no registered external space covers it", target.display()),
        },
    }
}

/// The one Bash form the gate judges: `bash <absolute script path> [args…]` with no shell control character. Any other
/// command is `None` (the gate stays silent and the static prefix rules decide).
pub fn script_run(command: &str) -> Option<String> {
    let c = command.trim();
    if c.chars().any(|ch| ";&|<>`$()\n\r{}".contains(ch)) {
        return None;
    }
    let mut words = c.split_whitespace();
    if words.next()? != "bash" {
        return None;
    }
    let script = words.next()?;
    script.starts_with('/').then(|| script.to_string())
}

/// A script run `bash <script>` (resolved) outside the workspace, judged on the `modify` rung (a run is a modify): allowed
/// under a space at `modify` and up; denied under a lower rung (`level_exceeded`), outside every space
/// (`unregistered_external_exec`), under a model-store root and when the ledger is unreadable. The relay grants the
/// execute capability as bare `Bash`, so a silent gate would let the run through (H9 R2 live, 2026-12-12): the rung is
/// enforced here, not left to the static prefix rules. Inside the workspace the gate is silent.
pub fn exec_verdict(script: &Path, workspace: &Path, stores: &[String], ledger: &Result<Vec<Space>, String>) -> GateVerdict {
    if within(script, workspace) {
        return GateVerdict::Silent;
    }
    if let Some(s) = stores.iter().find(|s| within(script, Path::new(s))) {
        return GateVerdict::Deny { reason: "model_store", detail: format!("{} is under the model-store root {s} (NAS layer: read only, no run)", script.display()) };
    }
    let spaces = match ledger {
        Ok(s) => s,
        Err(m) => return GateVerdict::Deny { reason: "ledger_unreadable", detail: m.clone() },
    };
    match covering(script, spaces) {
        Some(s) if s.level >= Level::Modify => GateVerdict::Allow { space: s.path.clone() },
        Some(s) => GateVerdict::Deny {
            reason: "level_exceeded",
            detail: format!("{} is in the space {} at level {} (a script run needs modify or above)", script.display(), s.path, s.level.as_str()),
        },
        None => GateVerdict::Deny {
            reason: "unregistered_external_exec",
            detail: format!("{} is outside the workspace and no registered external space covers it", script.display()),
        },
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
        let base = "model_source: custom\nself_role: main\ncustom_model_path: /data/models\n";
        assert_eq!(custom_root_problems(&man(base), "main").len(), 2);
        assert!(model_mount_root(&man(base)).is_err());
        let ok = format!("{base}registered_external_spaces:\n  main:\n    - {{path: /data/models, level: insert, purpose: model-root, source: user, reason: r}}\n");
        assert!(custom_root_problems(&man(&ok), "main").is_empty());
        assert_eq!(self_node_id(&man(&ok)), "main");
        assert_eq!(model_mount_root(&man(&ok)).unwrap(), ("/data/models".to_string(), "registered_external_spaces model-root"));
        let two = format!("{ok}    - {{path: /data/more, level: read, purpose: model-root, source: user, reason: r}}\n");
        assert!(custom_root_problems(&man(&two), "main").iter().any(|p| p.contains("exactly one")));
        let managed = "model_source: managed\nnas_model_path: /mnt/nas\ncustom_model_path: /x\n";
        assert!(custom_root_problems(&man(managed), "main").is_empty());
        assert_eq!(model_mount_root(&man(managed)).unwrap().0, "/mnt/nas");
    }

    #[test]
    fn custom_root_pointer_must_be_absolute_and_inside_the_model_root() {
        let spaces = "registered_external_spaces:\n  main:\n    - {path: /data/models, level: insert, purpose: model-root, source: user, reason: r}\n";
        let head = "model_source: custom\nself_role: main\n";
        let outside = format!("{head}custom_model_path: /elsewhere/models\n{spaces}");
        assert!(custom_root_problems(&man(&outside), "main").iter().any(|p| p.contains("is not under")));
        let relative = format!("{head}custom_model_path: models\n{spaces}");
        assert!(custom_root_problems(&man(&relative), "main").iter().any(|p| p.contains("absolute")));
        // An empty pointer is fine: the registered model-root space is the one mount source.
        let empty = format!("{head}custom_model_path: \"\"\n{spaces}");
        assert!(custom_root_problems(&man(&empty), "main").is_empty());
        assert_eq!(model_mount_root(&man(&empty)).unwrap().0, "/data/models");
    }

    #[test]
    fn legacy_custom_model_paths_map_still_reads() {
        let spaces = "registered_external_spaces:\n  main:\n    - {path: /data/models, level: insert, purpose: model-root, source: user, reason: r}\n";
        let head = "model_source: custom\nself_role: main\n";
        let legacy = format!("{head}custom_model_paths: {{a: /data/models/a, b: /data/models/b}}\n{spaces}");
        assert_eq!(legacy_common_root(&man(&legacy)).as_deref(), Some("/data/models"));
        assert_eq!(effective_custom_root(&man(&legacy)), "/data/models");
        assert!(custom_root_problems(&man(&legacy), "main").is_empty());
        assert_eq!(model_mount_root(&man(&legacy)).unwrap().0, "/data/models");
        // one model: its parent is the root
        assert_eq!(effective_custom_root(&man("custom_model_paths: {m1: /data/models/m1}\n")), "/data/models");
        // models in different subtrees: the nearest common parent
        assert_eq!(effective_custom_root(&man("custom_model_paths: {a: /d/x/a, b: /d/y/b}\n")), "/d");
        // only `/` in common (too broad), relative values, or an empty map: no root
        assert_eq!(effective_custom_root(&man("custom_model_paths: {a: /x/a, b: /y/b}\n")), "");
        assert_eq!(effective_custom_root(&man("custom_model_paths: {a: rel/a}\n")), "");
        assert_eq!(effective_custom_root(&man("custom_model_paths: {}\n")), "");
        // the new pointer wins over the legacy map
        let both = "custom_model_path: /new/root\ncustom_model_paths: {a: /old/a}\n";
        assert_eq!(effective_custom_root(&man(both)), "/new/root");
        // a legacy value outside the model-root is still caught
        let bad = format!("{head}custom_model_paths: {{a: /elsewhere/a}}\n{spaces}");
        assert!(custom_root_problems(&man(&bad), "main").iter().any(|p| p.contains("custom_model_paths.a")));
    }


    fn scratch(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("space_ledger_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn common_home_is_shared_by_topologies_and_worktrees() {
        let root = scratch("common");
        let main = root.join("main");
        let wt = root.join("wt");
        std::fs::create_dir_all(main.join(".git/worktrees/multi")).unwrap();
        std::fs::write(main.join(".git/worktrees/multi/commondir"), "../..\n").unwrap();
        for (ws, t) in [(&main, "single"), (&wt, "multi")] {
            std::fs::create_dir_all(ws.join(format!("output/{t}"))).unwrap();
            std::fs::write(ws.join(format!("output/{t}/manifest.yaml")), "nas_model_path: /mnt/llm/Model\nregistered_external_spaces:\n  sub:\n    - {path: /data/stale, level: delete, purpose: p, source: user, reason: r, approval: a}\n").unwrap();
        }
        std::fs::write(wt.join(".git"), format!("gitdir: {}\n", main.join(".git/worktrees/multi").display())).unwrap();
        assert_eq!(main_work_tree(&wt), std::fs::canonicalize(&main).unwrap());
        assert_eq!(workspace_of(&wt.join("output/multi/manifest.yaml")), Some(wt.clone()));
        assert_eq!(workspace_of(&wt.join("manifest.yaml")), None);
        // no common file: empty ledger, never the stale manifest copy
        let m = read_manifest_with_common(&main.join("output/single/manifest.yaml")).unwrap();
        assert!(all_from_manifest(&m).unwrap().is_empty());
        let mut l = BTreeMap::new();
        apply(&mut l, "sub", Change::Register(space("/data/kit", Level::Modify)), &[]).unwrap();
        write_common(&wt, &l).unwrap();
        assert!(main.join(COMMON_FILE).is_file());
        for f in [main.join("output/single/manifest.yaml"), wt.join("output/multi/manifest.yaml")] {
            let m = read_manifest_with_common(&f).unwrap();
            assert_eq!(all_from_manifest(&m).unwrap(), l, "{}", f.display());
        }
        assert!(read_manifest_with_common(&root.join("loose.yaml")).is_err());
        std::fs::write(main.join(COMMON_FILE), "registered_external_spaces: [1]\n").unwrap();
        let m = read_manifest_with_common(&main.join("output/single/manifest.yaml")).unwrap();
        assert!(all_from_manifest(&m).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }
}
