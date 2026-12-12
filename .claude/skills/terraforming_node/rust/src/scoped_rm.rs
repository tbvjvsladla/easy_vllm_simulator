//! `scoped_rm.sh` — the only door for deletion on a node (plan_26121209 D4 · cell R2 · owner `terraforming_node`).
//!
//! Bare `rm` stays denied by both harnesses (Claude `Bash(rm:*)` deny, Codex `sub.rules` forbidden). An agent that must
//! delete calls this launcher instead; it reads the registered external spaces ledger at run time, so a `delete` grant
//! takes effect without a new permission install.
//!
//! ```text
//! scoped_rm.sh --topology single|multi [--workspace W] [--node-id ID] [--dry-run] -- <absolute path>...
//! ```
//!
//! The ledger source: on a sub, the main's delivered values file `W/output/T/sub_main_values.yaml` (the sub's own
//! manifest is never the authority for its permissions); on the main, `W/output/T/manifest.yaml`. The model-store
//! roots are read from both files. Each target is resolved (lexical normal form, the parent directory made canonical,
//! the last component kept so a symbolic link is removed as a link) and judged by `role_contract::space_ledger`:
//!
//! * `allow` — under a `delete` space: removed (a missing target is already absent: success).
//! * `held` — unregistered, or the covering space is below `delete`: nothing is removed. The agent reports the step as
//!   held; a human approval grants `delete` through the main's ledger writer and the held step is reissued.
//! * `forbidden` — the system floor, the home directory or its credential directories (`.ssh`, `.claude`, `.codex`,
//!   `.config/gh`), the workspace (or above it), a model-store root: nothing is removed and no approval opens it.
//!
//! All targets are judged before anything is removed: one non-`allow` target removes nothing.
//!
//! Exit: 0 every target removed or absent (or judged `allow` under `--dry-run`) · 1 a removal failed · 2 usage or an
//! unreadable ledger · 3 held · 4 forbidden (any forbidden target wins over held).

use agent_runtime_support::json;
use agent_runtime_support::serde_json::{json, Value};
use role_contract::space_ledger::{self as ledger, RmVerdict, Space};
use std::path::{Path, PathBuf};

pub const EXIT_REMOVE_FAILED: i32 = 1;
pub const EXIT_USAGE: i32 = 2;
pub const EXIT_HELD: i32 = 3;
pub const EXIT_FORBIDDEN: i32 = 4;
const USAGE: &str = "usage: scoped_rm.sh --topology single|multi [--workspace W] [--node-id ID] [--dry-run] -- <absolute path>...";
/// The main's delivered values file on a sub (`render_sub_env` → `sync_to_sub`).
pub const VALUES_FILE: &str = "sub_main_values.yaml";

struct Args {
    topology: String,
    workspace: PathBuf,
    node_id: Option<String>,
    dry_run: bool,
    targets: Vec<String>,
}

fn parse(args: &[String]) -> Result<Args, String> {
    let mut topology = None;
    let mut workspace = None;
    let mut node_id = None;
    let mut dry_run = false;
    let mut targets = Vec::new();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--" => {
                targets.extend(args[i + 1..].iter().cloned());
                break;
            }
            "--dry-run" => dry_run = true,
            k @ ("--topology" | "--workspace" | "--node-id") => {
                let v = args.get(i + 1).ok_or_else(|| format!("{k} needs a value"))?.clone();
                match k {
                    "--topology" => topology = Some(v),
                    "--workspace" => workspace = Some(PathBuf::from(v)),
                    _ => node_id = Some(v),
                }
                i += 1;
            }
            w if w.starts_with('-') => return Err(format!("unknown option: {w} (targets go after --)")),
            w => targets.push(w.to_string()),
        }
        i += 1;
    }
    let topology = topology.ok_or("--topology is required")?;
    if !matches!(topology.as_str(), "single" | "multi") {
        return Err(format!("--topology must be single|multi, got {topology}"));
    }
    if targets.is_empty() {
        return Err("no target".into());
    }
    let workspace = match workspace {
        Some(w) => w,
        None => std::env::current_dir().map_err(|e| format!("current directory: {e}"))?,
    };
    Ok(Args { topology, workspace, node_id, dry_run, targets })
}

/// The ledger this node obeys and where it came from.
pub struct Authority {
    pub node_id: String,
    pub source: String,
    pub spaces: Vec<Space>,
    pub stores: Vec<String>,
}

/// Read the authority for `workspace`/`topology` (see the module text).
pub fn authority(workspace: &Path, topology: &str, node_id: Option<&str>) -> Result<Authority, String> {
    let dir = workspace.join("output").join(topology);
    let own_path = dir.join("manifest.yaml");
    let values_path = dir.join(VALUES_FILE);
    let own = if own_path.is_file() { Some(ledger::read_manifest(&own_path)?) } else { None };
    let values = if values_path.is_file() { Some(ledger::read_manifest(&values_path)?) } else { None };
    let (source_path, source) = match (&values, &own) {
        (Some(v), _) => (values_path.clone(), v),
        (None, Some(o)) => (own_path.clone(), o),
        (None, None) => return Err(format!("neither {} nor {} exists", values_path.display(), own_path.display())),
    };
    let node_id = match node_id {
        Some(n) => n.to_string(),
        None => own.as_ref().map(ledger::self_node_id).unwrap_or_else(|| ledger::self_node_id(source)),
    };
    let spaces = ledger::from_manifest(source, &node_id)?;
    let mut stores: Vec<String> = own.iter().chain(values.iter()).flat_map(ledger::model_store_roots).collect();
    stores.sort();
    stores.dedup();
    Ok(Authority { node_id, source: source_path.display().to_string(), spaces, stores })
}

/// The path the deletion acts on: lexical normal form, the parent made canonical when it exists, the last component
/// kept (a symbolic link is removed as a link). `None` for a relative path.
pub fn resolve(target: &str) -> Option<PathBuf> {
    let lex = ledger::lexical(Path::new(target))?;
    let (Some(parent), Some(name)) = (lex.parent(), lex.file_name()) else {
        return Some(lex);
    };
    match std::fs::canonicalize(parent) {
        Ok(p) => Some(p.join(name)),
        Err(_) => Some(lex),
    }
}

/// Credential and harness directories under the home directory (the floor that depends on the account).
const HOME_FLOOR: [&str; 4] = [".ssh", ".claude", ".codex", ".config/gh"];

/// The target is the home directory, lies above it, or touches one of its credential directories.
pub fn home_guard(target: &Path, home: &Option<PathBuf>) -> bool {
    let Some(home) = home.as_ref().and_then(|h| ledger::lexical(h)) else {
        return false;
    };
    let Some(t) = ledger::lexical(target) else {
        return false;
    };
    ledger::within(&home, &t)
        || HOME_FLOOR.iter().map(|d| home.join(d)).any(|d| ledger::within(&t, &d) || ledger::within(&d, &t))
}

fn remove(p: &Path) -> std::io::Result<bool> {
    match std::fs::symlink_metadata(p) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
        Ok(m) if m.is_dir() => std::fs::remove_dir_all(p).map(|_| true),
        Ok(_) => std::fs::remove_file(p).map(|_| true),
    }
}

/// Run with the arguments after the program name.
pub fn main(args: &[String]) -> i32 {
    let a = match parse(args) {
        Ok(a) => a,
        Err(m) => {
            eprintln!("[scoped_rm] {m}\n{USAGE}");
            return EXIT_USAGE;
        }
    };
    let workspace = std::fs::canonicalize(&a.workspace).unwrap_or_else(|_| a.workspace.clone());
    let auth = match authority(&workspace, &a.topology, a.node_id.as_deref()) {
        Ok(x) => x,
        Err(m) => {
            eprintln!("[scoped_rm] the ledger cannot be read: {m}");
            return EXIT_USAGE;
        }
    };
    let home: Option<PathBuf> = std::env::var_os("HOME").filter(|h| !h.is_empty()).map(PathBuf::from);
    let judged: Vec<(String, Option<PathBuf>, RmVerdict)> = a
        .targets
        .iter()
        .map(|t| {
            let r = resolve(t);
            let v = match &r {
                Some(p) if home_guard(p, &home) => RmVerdict::Forbidden(ledger::Forbidden::Floor),
                Some(p) => ledger::rm_verdict(p, &workspace, &auth.stores, &auth.spaces),
                None => RmVerdict::Forbidden(ledger::Forbidden::NotAbsolute),
            };
            (t.clone(), r, v)
        })
        .collect();
    let forbidden = judged.iter().any(|(_, _, v)| matches!(v, RmVerdict::Forbidden(_)));
    let held = judged.iter().any(|(_, _, v)| matches!(v, RmVerdict::Held(_)));
    let overall = if forbidden { "forbidden" } else if held { "held" } else { "allow" };
    let mut rows: Vec<Value> = Vec::new();
    let mut failed = false;
    for (t, r, v) in &judged {
        let mut row = json!({
            "path": t,
            "resolved": r.as_ref().map(|p| p.display().to_string()),
            "verdict": v.word(),
            "reason": v.reason(),
        });
        if overall == "allow" && !a.dry_run {
            let p = r.as_ref().expect("an allow verdict has a resolved path");
            match remove(p) {
                Ok(existed) => row["removed"] = json!(existed),
                Err(e) => {
                    failed = true;
                    row["error"] = json!(e.to_string());
                }
            }
        }
        rows.push(row);
    }
    let report = json!({
        "verdict": overall,
        "node_id": auth.node_id,
        "ledger_source": auth.source,
        "dry_run": a.dry_run,
        "targets": rows,
    });
    println!("{}", json::pretty(&report));
    if forbidden {
        EXIT_FORBIDDEN
    } else if held {
        eprintln!("[scoped_rm] held: nothing removed — report the step as held (hold_reason rm_approval_pending); a human approval grants delete through the main's ledger");
        EXIT_HELD
    } else if failed {
        EXIT_REMOVE_FAILED
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup(tag: &str, values: bool) -> PathBuf {
        let root = std::env::temp_dir().join(format!("scoped_rm_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let ws = root.join("ws");
        std::fs::create_dir_all(ws.join("output/single")).unwrap();
        let ext = root.join("ext");
        for d in ["del/kit", "mod/kit", "free"] {
            std::fs::create_dir_all(ext.join(d)).unwrap();
        }
        let ledger = format!(
            "registered_external_spaces:\n  sub:\n    - {{path: {e}/del, level: delete, purpose: orchestrator-space, source: user, reason: r, approval: \"사용자: 삭제 허용\"}}\n    - {{path: {e}/mod, level: modify, purpose: orchestrator-space, source: orchestrator, reason: r}}\n",
            e = ext.display()
        );
        let own = "self_role: sub\nnodes:\n  - {role: sub, node_id: sub}\n".to_string();
        if values {
            std::fs::write(ws.join("output/single/manifest.yaml"), &own).unwrap();
            std::fs::write(ws.join("output/single").join(VALUES_FILE), format!("nas_model_path: {}/nas\n{ledger}", ext.display())).unwrap();
        } else {
            std::fs::write(ws.join("output/single/manifest.yaml"), format!("{own}{ledger}")).unwrap();
        }
        root
    }

    fn run(root: &Path, targets: &[String]) -> i32 {
        let mut v: Vec<String> = vec!["--topology".into(), "single".into(), "--workspace".into(), root.join("ws").display().to_string(), "--".into()];
        v.extend(targets.iter().cloned());
        main(&v)
    }

    #[test]
    fn delete_space_removes_lower_rung_holds_floor_forbids() {
        let root = setup("a", true);
        let ext = root.join("ext");
        let s = |p: &str| ext.join(p).display().to_string();
        // Held and mixed batches remove nothing.
        assert_eq!(run(&root, &[s("mod/kit")]), EXIT_HELD);
        assert_eq!(run(&root, &[s("free")]), EXIT_HELD);
        assert_eq!(run(&root, &[s("del/kit"), s("mod/kit")]), EXIT_HELD);
        assert!(ext.join("del/kit").exists() && ext.join("mod/kit").exists());
        // Forbidden: model-store, workspace, floor, relative, escape through `..`.
        assert_eq!(run(&root, &[s("nas")]), EXIT_FORBIDDEN);
        assert_eq!(run(&root, &[root.join("ws/output").display().to_string()]), EXIT_FORBIDDEN);
        assert_eq!(run(&root, &["/etc/hosts".into()]), EXIT_FORBIDDEN);
        assert_eq!(run(&root, &["rel/x".into()]), EXIT_FORBIDDEN);
        assert_eq!(run(&root, &[s("del/kit"), "/usr".into()]), EXIT_FORBIDDEN);
        assert!(ext.join("del/kit").exists());
        assert_eq!(run(&root, &[format!("{}/del/../mod/kit", ext.display())]), EXIT_HELD);
        // A symbolic link inside the delete space to the modify space is removed as a link.
        std::os::unix::fs::symlink(ext.join("mod/kit"), ext.join("del/link")).unwrap();
        assert_eq!(run(&root, &[s("del/link")]), 0);
        assert!(ext.join("mod/kit").exists() && !ext.join("del/link").exists());
        // Allow: removed, and a missing target is already absent.
        assert_eq!(run(&root, &[s("del/kit"), s("del/never")]), 0);
        assert!(!ext.join("del/kit").exists());
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn the_home_floor_holds() {
        let h = Some(PathBuf::from("/home/u"));
        assert!(home_guard(Path::new("/home/u"), &h));
        assert!(home_guard(Path::new("/home"), &h));
        assert!(home_guard(Path::new("/home/u/.ssh/id"), &h));
        assert!(home_guard(Path::new("/home/u/.config"), &h));
        assert!(!home_guard(Path::new("/home/u/work/kit"), &h));
        assert!(!home_guard(Path::new("/home/u/work/kit"), &None));
    }

    #[test]
    fn main_reads_its_own_manifest_and_a_malformed_ledger_is_usage() {
        let root = setup("b", false);
        let ext = root.join("ext");
        assert_eq!(run(&root, &[ext.join("del/kit").display().to_string()]), 0);
        std::fs::write(root.join("ws/output/single/manifest.yaml"), "registered_external_spaces: [1]\n").unwrap();
        assert_eq!(run(&root, &[ext.join("mod/kit").display().to_string()]), EXIT_USAGE);
        assert_eq!(main(&["--topology".into(), "single".into()]), EXIT_USAGE);
        std::fs::remove_dir_all(&root).ok();
    }
}
