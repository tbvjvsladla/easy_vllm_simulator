//! The injection tool stays off every operational path: no launcher, script, policy, crate source or config of the
//! repository names it (prose documents may describe it; they do not run anything).

use std::path::{Path, PathBuf};

fn repo() -> PathBuf {
    // .claude/rust/campaign-inject → repository root
    Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(3).unwrap().to_path_buf()
}

const OPERATIONAL_EXT: &[&str] = &["sh", "rs", "toml", "json", "tsv", "yaml", "yml", "ts", "py"];
/// Registries that name an owner without running it: the code table records the dev tool's own report word, and the
/// branch-sync ledger lists every synced path (this crate's included) as a record of what moved, not as an invocation.
const REGISTRIES: &[&str] = &[".claude/rules/codes.tsv", ".claude/policies/branch_layer_ledger.json"];
const SKIP_DIRS: &[&str] = &["target", "node_modules", ".git", "worktrees", "campaign-inject"];

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        let name = e.file_name().to_string_lossy().into_owned();
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_symlink() {
            continue;
        }
        if ft.is_dir() {
            if !SKIP_DIRS.contains(&name.as_str()) {
                walk(&p, out);
            }
        } else if p.extension().and_then(|x| x.to_str()).is_some_and(|x| OPERATIONAL_EXT.contains(&x)) {
            out.push(p);
        }
    }
}

#[test]
fn no_operational_file_invokes_the_injection_tool() {
    let root = repo();
    let mut files = Vec::new();
    for top in [".claude", "campaigns", "configs", "scripts"] {
        walk(&root.join(top), &mut files);
    }
    assert!(files.len() > 100, "the walk reached the operational tree ({} files)", files.len());
    let hits: Vec<String> = files
        .iter()
        .filter(|p| !REGISTRIES.iter().any(|r| p.ends_with(r)))
        .filter(|p| {
            std::fs::read_to_string(p)
                .map(|t| t.contains("campaign_inject") || t.contains("campaign-inject"))
                .unwrap_or(false)
        })
        .map(|p| p.strip_prefix(&root).unwrap_or(p).display().to_string())
        .collect();
    assert!(hits.is_empty(), "operational files name the dev-only injection tool: {hits:?}");
}

#[test]
fn the_crate_has_no_launcher() {
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    let launchers: Vec<_> = std::fs::read_dir(here)
        .unwrap()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "sh"))
        .collect();
    assert!(launchers.is_empty(), "a dev-only crate carries no launcher");
}
