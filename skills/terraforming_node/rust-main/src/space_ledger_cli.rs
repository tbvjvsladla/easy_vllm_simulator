//! `space_ledger.sh` — the one writer of the registered external spaces ledger (plan_26121209 D4 · owner
//! `terraforming_node` supervision). The rules live in `role_contract::space_ledger`.
//!
//! ```text
//! space_ledger.sh [--repo R] --show [--node ID]
//! space_ledger.sh [--repo R] --register --node ID --path P --level L --purpose X --source user|orchestrator --reason R [--approval TEXT]
//! space_ledger.sh [--repo R] --set-level --node ID --path P --level L [--approval TEXT]
//! space_ledger.sh [--repo R] --remove --node ID --path P
//! space_ledger.sh [--repo R] --migrate
//! space_ledger.sh [--repo R] --render-main-staging
//! ```
//!
//! The ledger is one common-layer file, `role_contract::space_ledger::COMMON_FILE` under the main work tree of `R`
//! (plan_26121214): not a value of a topology, so a branch switch changes nothing and the multi worktree writes the same
//! file. It is runtime data — registering, adjusting a rung and removing take effect through this writer and the A2A
//! delivery alone, with no permission install (the sub's installed files carry no space; its managed hook and
//! `scoped_rm` read this ledger when they run). The model-store roots it guards come from every
//! `R/output/{single,multi}/manifest.yaml`.
//!
//! `--migrate` moves the per-topology copies an older writer left inside `R/output/{single,multi}/manifest.yaml` into the
//! common file (the union; one path held with two different entries is refused) and removes the block from each
//! manifest. Every other action refuses while such a copy remains, so no copy is ever silently ignored.
//!
//! `--render-main-staging` writes the main's own Claude permission staging
//! (`R/permission_staging/main/settings.local.json`, ignored by git) from the main node's ledger entries: the
//! `scoped_rm` door, the rules each rung needs, the model-store layer (read, no edit) and the edit floor. A human
//! installs it as `.claude/settings.local.json`; `harness_permission_probe.sh --permission-drift --surface claude`
//! compares the two. Bare `rm` is not denied here: the main's workspace deletion policy is unchanged (plan_26121209;
//! the main permission plane is outside plan_26121214).
//!
//! Moving between `read`, `insert` and `modify`, and lowering any rung, needs nothing. Reaching `delete` needs
//! `--approval`: the transcribed human utterance (a direct instruction in the conversation session, or the answer to the
//! HITL a held delete raised). An orchestrator instruction is never an approval.
//!
//! Exit: 0 written or shown · 1 refused by a ledger rule (nothing written) · 2 usage or an unreadable file.

use agent_runtime_support::json;
use role_contract::space_ledger::{self as ledger, Change, Level, Source, Space};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const EXIT_REFUSED: i32 = 1;
const EXIT_USAGE: i32 = 2;
const USAGE: &str = "usage: space_ledger.sh [--repo R] (--show [--node ID] | --register --node ID --path P --level read|insert|modify|delete --purpose X --source user|orchestrator --reason R [--approval TEXT] | --set-level --node ID --path P --level L [--approval TEXT] | --remove --node ID --path P | --migrate | --render-main-staging | --check-main-staging)";

#[derive(Default)]
struct Args {
    action: Option<String>,
    opts: BTreeMap<String, String>,
}

const ACTIONS: [&str; 7] = ["--check-main-staging", "--show", "--register", "--set-level", "--remove", "--migrate", "--render-main-staging"];
/// The edit floor shared with the sub template (credentials, harness homes, system trees).
pub const EDIT_FLOOR: [&str; 8] = [
    "Edit(//etc/**)",
    "Edit(//usr/**)",
    "Edit(//boot/**)",
    "Edit(//var/lib/**)",
    "Edit(~/.ssh/**)",
    "Edit(~/.claude/**)",
    "Edit(~/.codex/**)",
    "Edit(~/.config/gh/**)",
];
pub const SCOPED_RM_RULE: &str = "Bash(bash skills/terraforming_node/scripts/scoped_rm.sh *)";

/// The main's Claude permission staging for its own ledger entries (see the module text).
pub fn main_staging(manifest: &agent_runtime_support::serde_json::Value) -> Result<agent_runtime_support::serde_json::Value, String> {
    use agent_runtime_support::serde_json::json;
    let node = ledger::self_node_id(manifest);
    let spaces = ledger::from_manifest(manifest, &node)?;
    let stores = ledger::model_store_roots(manifest);
    let mut allow = vec![SCOPED_RM_RULE.to_string()];
    allow.extend(stores.iter().map(|s| format!("Read(/{s}/**)")));
    allow.extend(crate::registered_spaces::claude_allow_items(&spaces));
    let mut deny: Vec<String> = stores.iter().map(|s| format!("Edit(/{s}/**)")).collect();
    deny.extend(EDIT_FLOOR.iter().map(|s| s.to_string()));
    Ok(json!({
        "_note": format!("메인({node}) 권한 스테이징 — space_ledger.sh --render-main-staging 이 원장에서 파생(손편집 ✗ · plan_26121209 R3). 사람이 .claude/settings.local.json 으로 설치한다. 삭제는 scoped_rm 만, 등록 공간 Edit 은 칸별, NAS 는 model-store 특별 계층(읽기만)."),
        "permissions": {
            "additionalDirectories": spaces.iter().map(|s| s.path.clone()).collect::<Vec<_>>(),
            "allow": allow,
            "deny": deny,
        }
    }))
}
const VALUED: [&str; 8] = ["--repo", "--node", "--path", "--level", "--purpose", "--source", "--reason", "--approval"];

fn parse(args: &[String]) -> Result<Args, String> {
    let mut a = Args::default();
    let mut i = 0;
    while i < args.len() {
        let w = args[i].as_str();
        if ACTIONS.contains(&w) {
            if a.action.replace(w.to_string()).is_some() {
                return Err("one action only".into());
            }
            i += 1;
        } else if VALUED.contains(&w) {
            let v = args.get(i + 1).ok_or_else(|| format!("{w} needs a value"))?;
            a.opts.insert(w.to_string(), v.clone());
            i += 2;
        } else {
            return Err(format!("unknown argument: {w}"));
        }
    }
    Ok(a)
}

fn need<'a>(a: &'a Args, k: &str) -> Result<&'a str, String> {
    a.opts.get(k).map(String::as_str).filter(|v| !v.trim().is_empty()).ok_or_else(|| format!("{k} is required"))
}

/// The manifests of the checkout `R/output/{single,multi}/manifest.yaml` that exist: (path, text, parsed).
fn manifests(repo: &Path) -> Result<Vec<(PathBuf, String, agent_runtime_support::serde_json::Value)>, String> {
    let mut out = Vec::new();
    for t in ["single", "multi"] {
        let path = repo.join("output").join(t).join("manifest.yaml");
        if !path.is_file() {
            continue;
        }
        let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let v = agent_runtime_support::yaml::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        out.push((path, text, v));
    }
    Ok(out)
}

/// Fold the per-topology copies into `into`. One path held by two copies is one space when the rung, purpose and source
/// agree (the entry already held is kept — the copies were registered per topology with their own reason and
/// approval text); a path held at two different rungs or purposes is refused (a human decides which rung is meant).
fn merge(into: &mut BTreeMap<String, Vec<Space>>, from: BTreeMap<String, Vec<Space>>) -> Result<Vec<String>, String> {
    let mut kept = Vec::new();
    for (node, list) in from {
        let have = into.entry(node.clone()).or_default();
        for s in list {
            match have.iter().find(|h| h.path == s.path) {
                Some(h) if *h == s => {}
                Some(h) if (h.level, &h.purpose, h.source) == (s.level, &s.purpose, s.source) => {
                    kept.push(format!("{node} {}: kept the entry already held (same rung · purpose · source)", s.path));
                }
                Some(_) => return Err(format!("node {node} holds {} at two different rungs or purposes — reconcile by hand before --migrate", s.path)),
                None => have.push(s),
            }
        }
    }
    Ok(kept)
}

fn level(a: &Args) -> Result<Level, String> {
    let l = need(a, "--level")?;
    Level::parse(l).ok_or_else(|| format!("--level must be read|insert|modify|delete, got {l}"))
}

fn change(a: &Args, action: &str) -> Result<Change, String> {
    let path = need(a, "--path")?.trim_end_matches('/').to_string();
    let approval = a.opts.get("--approval").map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    Ok(match action {
        "--register" => {
            let src = need(a, "--source")?;
            let purpose = need(a, "--purpose")?.trim().to_string();
            // plan_26121209 F2: a CUSTOM model root starts at insert (store downloads · each download still goes
            // through the model acquisition gate); other spaces name their rung.
            let level = if purpose == ledger::MODEL_ROOT_PURPOSE && !a.opts.contains_key("--level") {
                Level::Insert
            } else {
                level(a)?
            };
            Change::Register(Space {
                path,
                level,
                purpose,
                source: Source::parse(src).ok_or_else(|| format!("--source must be user|orchestrator, got {src}"))?,
                reason: need(a, "--reason")?.trim().to_string(),
                approval,
            })
        }
        "--set-level" => Change::SetLevel { path, level: level(a)?, approval },
        _ => Change::Remove { path },
    })
}

/// Run with the arguments after the program name.
pub fn main(args: &[String]) -> i32 {
    let a = match parse(args) {
        Ok(a) => a,
        Err(m) => {
            eprintln!("[space_ledger] {m}\n{USAGE}");
            return EXIT_USAGE;
        }
    };
    let Some(action) = a.action.clone() else {
        eprintln!("[space_ledger] an action is required\n{USAGE}");
        return EXIT_USAGE;
    };
    let repo = PathBuf::from(a.opts.get("--repo").map(String::as_str).unwrap_or("."));
    let found = match manifests(&repo) {
        Ok(f) => f,
        Err(m) => {
            eprintln!("[space_ledger] {m}");
            return EXIT_USAGE;
        }
    };
    let mut stores: Vec<String> = found.iter().flat_map(|(_, _, v)| ledger::model_store_roots(v)).collect();
    stores.sort();
    stores.dedup();
    let common = match ledger::read_common(&repo) {
        Ok(c) => c,
        Err(m) => {
            eprintln!("[space_ledger] {m}");
            return EXIT_USAGE;
        }
    };
    let as_manifest = |field: agent_runtime_support::serde_json::Value| {
        let mut m = agent_runtime_support::serde_json::Map::new();
        m.insert(ledger::FIELD.to_string(), field);
        agent_runtime_support::serde_json::Value::Object(m)
    };
    let mut all = match ledger::all_from_manifest(&as_manifest(common)) {
        Ok(l) => l,
        Err(m) => {
            eprintln!("[space_ledger] REFUSED: the ledger in {} is malformed: {m}", ledger::common_path(&repo).display());
            return EXIT_REFUSED;
        }
    };
    let stale: Vec<&PathBuf> = found.iter().filter(|(_, _, v)| v.get(ledger::FIELD).is_some()).map(|(p, _, _)| p).collect();
    if action == "--migrate" {
        for (path, _, v) in &found {
            let copy = match ledger::all_from_manifest(v) {
                Ok(c) => c,
                Err(m) => {
                    eprintln!("[space_ledger] REFUSED: the copy in {} is malformed: {m}", path.display());
                    return EXIT_REFUSED;
                }
            };
            match merge(&mut all, copy) {
                Ok(kept) => kept.iter().for_each(|k| println!("merged: {k}")),
                Err(m) => {
                    eprintln!("[space_ledger] REFUSED: {m}");
                    return EXIT_REFUSED;
                }
            }
        }
        if let Err(m) = ledger::write_common(&repo, &all) {
            eprintln!("[space_ledger] {m}");
            return EXIT_REFUSED;
        }
        for (path, text, _) in found.iter().filter(|(p, _, _)| stale.contains(&p)) {
            if let Err(e) = std::fs::write(path, ledger::replace_block(text, "")) {
                eprintln!("[space_ledger] {}: {e}", path.display());
                return EXIT_REFUSED;
            }
            println!("migrated: {}", path.display());
        }
        println!("{}", ledger::common_path(&repo).display());
        return 0;
    }
    if !stale.is_empty() {
        eprintln!("[space_ledger] REFUSED: a per-topology copy of the ledger remains in {stale:?} — run --migrate first (plan_26121214)");
        return EXIT_REFUSED;
    }
    if action == "--render-main-staging" || action == "--check-main-staging" {
        let check = action == "--check-main-staging";
        // The main node is the one the checkout's manifests describe; its spaces come from the common ledger.
        let mut manifest = found.first().map(|(_, _, v)| v.clone()).unwrap_or_else(|| as_manifest(agent_runtime_support::serde_json::Value::Null));
        if let Some(m) = manifest.as_object_mut() {
            m.insert(ledger::FIELD.to_string(), ledger::to_json(&all));
        }
        let staged = match main_staging(&manifest) {
            Ok(v) => v,
            Err(m) => {
                eprintln!("[space_ledger] REFUSED: {m}");
                return EXIT_REFUSED;
            }
        };
        let out = repo.join("permission_staging/main/settings.local.json");
        if let Err(e) = stage_file(&out, (json::pretty(&staged) + "\n").as_bytes(), check) {
            eprintln!("[space_ledger] {}: {e}", out.display());
            return EXIT_REFUSED;
        }
        if let Err(e) = stage_main_harnesses(&repo, &manifest, check) {
            eprintln!("[space_ledger] permission staging: {e}");
            return EXIT_REFUSED;
        }
        println!("{}", out.display());
        return 0;
    }
    if action == "--show" {
        let shown = match a.opts.get("--node") {
            Some(n) => all.into_iter().filter(|(k, _)| k == n).collect(),
            None => all,
        };
        println!("{}", json::pretty(&ledger::to_json(&shown)));
        return 0;
    }
    let node = match need(&a, "--node") {
        Ok(n) => n.to_string(),
        Err(m) => {
            eprintln!("[space_ledger] {m}\n{USAGE}");
            return EXIT_USAGE;
        }
    };
    let ch = match change(&a, &action) {
        Ok(c) => c,
        Err(m) => {
            eprintln!("[space_ledger] {m}\n{USAGE}");
            return EXIT_USAGE;
        }
    };
    if let Err(m) = ledger::apply(&mut all, &node, ch, &stores) {
        eprintln!("[space_ledger] REFUSED: {m}");
        return EXIT_REFUSED;
    }
    let path = match ledger::write_common(&repo, &all) {
        Ok(p) => p,
        Err(m) => {
            eprintln!("[space_ledger] {m}");
            return EXIT_REFUSED;
        }
    };
    // Read back: the written file must parse to exactly this ledger.
    match ledger::read_common(&repo).map(as_manifest).and_then(|v| ledger::all_from_manifest(&v)) {
        Ok(back) if back == all => {}
        _ => {
            eprintln!("[space_ledger] REFUSED: {} does not read back to the same ledger", path.display());
            return EXIT_REFUSED;
        }
    }
    let shown: BTreeMap<String, Vec<Space>> = all.into_iter().filter(|(k, _)| *k == node).collect();
    println!("{}", json::pretty(&ledger::to_json(&shown)));
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(repo: &Path, extra: &[&str]) -> i32 {
        let mut v: Vec<String> = vec!["--repo".into(), repo.display().to_string()];
        v.extend(extra.iter().map(|s| s.to_string()));
        main(&v)
    }

    fn common(repo: &Path) -> BTreeMap<String, Vec<Space>> {
        let mut m = agent_runtime_support::serde_json::Map::new();
        m.insert(ledger::FIELD.into(), ledger::read_common(repo).unwrap());
        ledger::all_from_manifest(&agent_runtime_support::serde_json::Value::Object(m)).unwrap()
    }

    #[test]
    fn writer_keeps_one_common_ledger_and_enforces_the_delete_grant() {
        let dir = std::env::temp_dir().join(format!("space_ledger_cli_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for t in ["single", "multi"] {
            std::fs::create_dir_all(dir.join("output").join(t)).unwrap();
        }
        let m = dir.join("output/single/manifest.yaml");
        std::fs::write(&m, "topology: single  # 사람 승인 주석\nnas_model_path: /mnt/llm/Model\nnodes: []\n").unwrap();
        // The other topology names a store of its own: it is guarded too.
        std::fs::write(dir.join("output/multi/manifest.yaml"), "topology: multi\nnas_model_path: /mnt/multi/Model\nnodes: []\n").unwrap();
        let reg = ["--register", "--node", "sub", "--path", "/data/kit", "--level", "modify", "--purpose", "orchestrator-space", "--source", "orchestrator", "--reason", "bm1"];
        assert_eq!(run(&dir, &reg), 0);
        assert_eq!(run(&dir, &["--set-level", "--node", "sub", "--path", "/data/kit", "--level", "delete"]), EXIT_REFUSED);
        let root = ["--register", "--node", "main", "--path", "/data/models", "--purpose", "model-root", "--source", "user", "--reason", "custom"];
        assert_eq!(run(&dir, &root), 0);
        assert_eq!(common(&dir)["main"][0].level, Level::Insert);
        assert_eq!(run(&dir, &["--set-level", "--node", "sub", "--path", "/data/kit", "--level", "delete", "--approval", "사용자: 삭제 허용"]), 0);
        for store in ["/mnt/llm/Model/x", "/mnt/multi/Model/y"] {
            assert_eq!(run(&dir, &["--register", "--node", "sub", "--path", store, "--level", "read", "--purpose", "p", "--source", "user", "--reason", "r"]), EXIT_REFUSED);
        }
        // The manifests are untouched: the ledger lives only in the common file.
        assert_eq!(std::fs::read_to_string(&m).unwrap(), "topology: single  # 사람 승인 주석\nnas_model_path: /mnt/llm/Model\nnodes: []\n");
        let s = &common(&dir)["sub"];
        assert_eq!((s[0].level, s[0].approval.as_deref()), (Level::Delete, Some("사용자: 삭제 허용")));
        assert_eq!(run(&dir, &["--remove", "--node", "sub", "--path", "/data/kit"]), 0);
        let left = common(&dir);
        assert!(!left.contains_key("sub") && left["main"].len() == 1);
        assert_eq!(run(&dir, &["--bogus"]), EXIT_USAGE);
        assert_eq!(run(&dir, &["--topology", "single", "--show"]), EXIT_USAGE);
        // A copy left in a manifest blocks every action until --migrate folds it in and removes it.
        let entry = "    - {\"path\":\"/data/bench\",\"level\":\"modify\",\"purpose\":\"orchestrator-space\",\"source\":\"orchestrator\",\"reason\":\"r\"}\n";
        std::fs::write(&m, format!("topology: single\nregistered_external_spaces:\n  sub:\n{entry}nas_model_path: /mnt/llm/Model\n")).unwrap();
        std::fs::write(dir.join("output/multi/manifest.yaml"), format!("topology: multi\nregistered_external_spaces:\n  sub:\n{entry}")).unwrap();
        assert_eq!(run(&dir, &["--show"]), EXIT_REFUSED);
        assert_eq!(run(&dir, &["--migrate"]), 0);
        assert_eq!(std::fs::read_to_string(&m).unwrap(), "topology: single\nnas_model_path: /mnt/llm/Model\n");
        assert_eq!(common(&dir)["sub"].len(), 1);
        assert_eq!(run(&dir, &["--show"]), 0);
        // The same space registered per topology with its own reason is one space; the entry already held stays.
        std::fs::write(&m, "topology: single\nregistered_external_spaces:\n  sub:\n    - {\"path\":\"/data/bench\",\"level\":\"modify\",\"purpose\":\"orchestrator-space\",\"source\":\"orchestrator\",\"reason\":\"r (multi)\"}\n").unwrap();
        assert_eq!(run(&dir, &["--migrate"]), 0);
        assert_eq!(common(&dir)["sub"][0].reason, "r");
        // Two different rungs for one path are not merged.
        std::fs::write(&m, "topology: single\nregistered_external_spaces:\n  sub:\n    - {\"path\":\"/data/bench\",\"level\":\"read\",\"purpose\":\"orchestrator-space\",\"source\":\"orchestrator\",\"reason\":\"r\"}\n").unwrap();
        assert_eq!(run(&dir, &["--migrate"]), EXIT_REFUSED);
        std::fs::remove_dir_all(&dir).ok();
        let v = agent_runtime_support::yaml::from_str("self_role: main\nnas_model_path: /mnt/llm/Model\nregistered_external_spaces:\n  main:\n    - {path: /data/bench, level: modify, purpose: orchestrator-space, source: orchestrator, reason: r}\n  sub:\n    - {path: /data/other, level: read, purpose: p, source: user, reason: r}\n").unwrap();
        let st = main_staging(&v).unwrap();
        let strs = |k: &str| -> Vec<String> { st["permissions"][k].as_array().unwrap().iter().map(|x| x.as_str().unwrap().to_string()).collect() };
        assert_eq!(strs("additionalDirectories"), vec!["/data/bench".to_string()]);
        assert!(strs("allow").contains(&SCOPED_RM_RULE.to_string()) && strs("allow").contains(&"Edit(//data/bench/**)".to_string()));
        assert!(strs("allow").contains(&"Read(//mnt/llm/Model/**)".to_string()) && strs("deny").contains(&"Edit(//mnt/llm/Model/**)".to_string()));
        assert!(!strs("allow").iter().any(|r| r.contains("/data/other")));
    }
}

fn stage_file(path: &std::path::Path, bytes: &[u8], check: bool) -> std::io::Result<()> {
    if check {
        return role_contract::native_install::require(
            std::fs::read(path)? == bytes,
            format!("stale permission staging: {}", path.display()),
        );
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, bytes)
}

fn stage_main_harnesses(repo: &std::path::Path, manifest: &agent_runtime_support::serde_json::Value, check: bool) -> std::io::Result<()> {
    use std::io::Error;
    let stage = repo.join("permission_staging/main");
    for rel in ["config.toml", "rules/main.rules"] {
        let output = std::process::Command::new("git").current_dir(repo)
            .args(["show", &format!("HEAD:.codex/{rel}")]).output()?;
        if !output.status.success() {
            return Err(Error::other(format!("missing committed .codex/{rel}")));
        }
        stage_file(&stage.join("codex").join(rel), &output.stdout, check)?;
    }
    let workspace = repo.canonicalize()?;
    let path = workspace.to_str().ok_or_else(|| Error::other("workspace is not UTF-8"))?;
    if path.contains('\'') { return Err(Error::other("single quote in hook path")); }
    for (template, active) in [("agy-settings", "agy-settings.local.json"), ("agy-hooks", "hooks.json")] {
        let text = std::fs::read_to_string(repo.join(format!("skills/terraforming_node/sub_node/{template}.template.json")))?;
        let rendered = text.replace("{{ WORKSPACE_PATH }}", path);
        let mut value: agent_runtime_support::serde_json::Value = agent_runtime_support::serde_json::from_str(&rendered)?;
        if let Some(denies) = value["permissions"]["deny"].as_array_mut() {
            // Only the sub is local-Git-only.
            denies.retain(|d| !d.as_str().is_some_and(|s| s.starts_with("command(git ")));
        }
        if manifest["topology"] == "single" && template == "agy-settings" {
            crate::bootstrap_canary::stage_agy_canary(&mut value, path, "main").map_err(Error::other)?;
            if manifest["self_role"] == "main" {
                crate::bootstrap_canary::stage_agy_scoped(&mut value).map_err(Error::other)?;
            }
            let spaces = ledger::from_manifest(manifest, &ledger::self_node_id(manifest)).map_err(Error::other)?;
            crate::bootstrap_canary::stage_agy_directory(&mut value, path, &spaces, &ledger::model_store_roots(manifest))
                .map_err(Error::other)?;
        }
        stage_file(&stage.join("agy").join(active), (json::pretty(&value) + "\n").as_bytes(), check)?;
    }
    Ok(())
}
