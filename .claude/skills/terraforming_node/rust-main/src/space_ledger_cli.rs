//! `space_ledger.sh` — the one writer of the registered external spaces ledger in the main manifest
//! (plan_26121209 D4 · owner `terraforming_node` supervision). The rules live in `role_contract::space_ledger`.
//!
//! ```text
//! space_ledger.sh --topology T [--repo R] --show [--node ID]
//! space_ledger.sh --topology T [--repo R] --register --node ID --path P --level L --purpose X --source user|orchestrator --reason R [--approval TEXT]
//! space_ledger.sh --topology T [--repo R] --set-level --node ID --path P --level L [--approval TEXT]
//! space_ledger.sh --topology T [--repo R] --remove --node ID --path P
//! space_ledger.sh --topology T [--repo R] --render-main-staging
//! ```
//!
//! `--render-main-staging` writes the main's own Claude permission staging
//! (`R/.claude/permission_staging/T/settings.local.json`, ignored by git) from the main node's ledger entries: the
//! `scoped_rm` door, the rules each rung needs, the model-store layer (read, no edit) and the edit floor. A human
//! installs it as `.claude/settings.local.json`; `harness_permission_probe.sh --permission-drift --surface claude`
//! compares the two. Bare `rm` is not denied here: the main's workspace deletion policy is unchanged (plan_26121209).
//!
//! Moving between `read`, `insert` and `modify`, and lowering any rung, needs nothing. Reaching `delete` needs
//! `--approval`: the transcribed human utterance (a direct instruction in the conversation session, or the answer to the
//! HITL a held delete raised). An orchestrator instruction is never an approval. Only the ledger block is rewritten;
//! every other byte of the manifest, comments included, is kept.
//!
//! Exit: 0 written or shown · 1 refused by a ledger rule (nothing written) · 2 usage or unreadable manifest.

use agent_runtime_support::json;
use role_contract::space_ledger::{self as ledger, Change, Level, Source, Space};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const EXIT_REFUSED: i32 = 1;
const EXIT_USAGE: i32 = 2;
const USAGE: &str = "usage: space_ledger.sh --topology single|multi [--repo R] (--show [--node ID] | --register --node ID --path P --level read|insert|modify|delete --purpose X --source user|orchestrator --reason R [--approval TEXT] | --set-level --node ID --path P --level L [--approval TEXT] | --remove --node ID --path P | --render-main-staging)";

#[derive(Default)]
struct Args {
    action: Option<String>,
    opts: BTreeMap<String, String>,
}

const ACTIONS: [&str; 5] = ["--show", "--register", "--set-level", "--remove", "--render-main-staging"];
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
pub const SCOPED_RM_RULE: &str = "Bash(bash .claude/skills/terraforming_node/scripts/scoped_rm.sh *)";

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
const VALUED: [&str; 10] = ["--topology", "--repo", "--node", "--path", "--level", "--purpose", "--source", "--reason", "--approval", "--manifest"];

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

fn manifest_path(a: &Args) -> Result<PathBuf, String> {
    if let Some(m) = a.opts.get("--manifest") {
        return Ok(PathBuf::from(m));
    }
    let t = need(a, "--topology")?;
    if !matches!(t, "single" | "multi") {
        return Err(format!("--topology must be single|multi, got {t}"));
    }
    let repo = a.opts.get("--repo").map(String::as_str).unwrap_or(".");
    Ok(Path::new(repo).join("output").join(t).join("manifest.yaml"))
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
    let path = match manifest_path(&a) {
        Ok(p) => p,
        Err(m) => {
            eprintln!("[space_ledger] {m}\n{USAGE}");
            return EXIT_USAGE;
        }
    };
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("[space_ledger] {}: {e}", path.display());
            return EXIT_USAGE;
        }
    };
    let manifest = match agent_runtime_support::yaml::from_str(&text) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("[space_ledger] {}: {e}", path.display());
            return EXIT_USAGE;
        }
    };
    let mut all = match ledger::all_from_manifest(&manifest) {
        Ok(l) => l,
        Err(m) => {
            eprintln!("[space_ledger] REFUSED: the ledger in {} is malformed: {m}", path.display());
            return EXIT_REFUSED;
        }
    };
    if action == "--render-main-staging" {
        let staged = match main_staging(&manifest) {
            Ok(v) => v,
            Err(m) => {
                eprintln!("[space_ledger] REFUSED: {m}");
                return EXIT_REFUSED;
            }
        };
        let t = a.opts.get("--topology").map(String::as_str).unwrap_or("single");
        let repo = a.opts.get("--repo").map(String::as_str).unwrap_or(".");
        let out = Path::new(repo).join(".claude/permission_staging").join(t).join("settings.local.json");
        if let Err(e) = out.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|_| std::fs::write(&out, json::pretty(&staged) + "\n")) {
            eprintln!("[space_ledger] {}: {e}", out.display());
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
    if let Err(m) = ledger::apply(&mut all, &node, ch, &ledger::model_store_roots(&manifest)) {
        eprintln!("[space_ledger] REFUSED: {m}");
        return EXIT_REFUSED;
    }
    let out = ledger::replace_block(&text, &ledger::render_block(&all));
    // Read back before writing: the new text must parse to exactly this ledger.
    match agent_runtime_support::yaml::from_str(&out).map_err(|e| e.to_string()).and_then(|v| ledger::all_from_manifest(&v)) {
        Ok(back) if back == all => {}
        Ok(_) => {
            eprintln!("[space_ledger] REFUSED: the rewritten manifest does not read back to the same ledger");
            return EXIT_REFUSED;
        }
        Err(m) => {
            eprintln!("[space_ledger] REFUSED: the rewritten manifest does not parse: {m}");
            return EXIT_REFUSED;
        }
    }
    if let Err(e) = std::fs::write(&path, out) {
        eprintln!("[space_ledger] {}: {e}", path.display());
        return EXIT_REFUSED;
    }
    let shown: BTreeMap<String, Vec<Space>> = all.into_iter().filter(|(k, _)| *k == node).collect();
    println!("{}", json::pretty(&ledger::to_json(&shown)));
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(m: &Path, extra: &[&str]) -> i32 {
        let mut v: Vec<String> = vec!["--manifest".into(), m.display().to_string()];
        v.extend(extra.iter().map(|s| s.to_string()));
        main(&v)
    }

    #[test]
    fn writer_keeps_comments_and_enforces_the_delete_grant() {
        let dir = std::env::temp_dir().join(format!("space_ledger_cli_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let m = dir.join("manifest.yaml");
        std::fs::write(&m, "topology: single  # 사람 승인 주석\nnas_model_path: /mnt/llm/Model\nnodes: []\n").unwrap();
        let reg = ["--register", "--node", "sub", "--path", "/data/kit", "--level", "modify", "--purpose", "orchestrator-space", "--source", "orchestrator", "--reason", "bm1"];
        assert_eq!(run(&m, &reg), 0);
        assert_eq!(run(&m, &["--set-level", "--node", "sub", "--path", "/data/kit", "--level", "delete"]), EXIT_REFUSED);
        let root = ["--register", "--node", "main", "--path", "/data/models", "--purpose", "model-root", "--source", "user", "--reason", "custom"];
        assert_eq!(run(&m, &root), 0);
        let man = agent_runtime_support::yaml::from_str(&std::fs::read_to_string(&m).unwrap()).unwrap();
        assert_eq!(ledger::from_manifest(&man, "main").unwrap()[0].level, Level::Insert);
        assert_eq!(run(&m, &["--set-level", "--node", "sub", "--path", "/data/kit", "--level", "delete", "--approval", "사용자: 삭제 허용"]), 0);
        assert_eq!(run(&m, &["--register", "--node", "sub", "--path", "/mnt/llm/Model/x", "--level", "read", "--purpose", "p", "--source", "user", "--reason", "r"]), EXIT_REFUSED);
        let text = std::fs::read_to_string(&m).unwrap();
        assert!(text.starts_with("topology: single  # 사람 승인 주석\n"));
        let v = agent_runtime_support::yaml::from_str(&text).unwrap();
        let s = ledger::from_manifest(&v, "sub").unwrap();
        assert_eq!((s[0].level, s[0].approval.as_deref()), (Level::Delete, Some("사용자: 삭제 허용")));
        assert_eq!(run(&m, &["--remove", "--node", "sub", "--path", "/data/kit"]), 0);
        let left = ledger::all_from_manifest(&agent_runtime_support::yaml::from_str(&std::fs::read_to_string(&m).unwrap()).unwrap()).unwrap();
        assert!(!left.contains_key("sub") && left["main"].len() == 1);
        assert_eq!(run(&m, &["--bogus"]), EXIT_USAGE);
        let v = agent_runtime_support::yaml::from_str("self_role: main\nnas_model_path: /mnt/llm/Model\nregistered_external_spaces:\n  main:\n    - {path: /data/bench, level: modify, purpose: orchestrator-space, source: orchestrator, reason: r}\n  sub:\n    - {path: /data/other, level: read, purpose: p, source: user, reason: r}\n").unwrap();
        let st = main_staging(&v).unwrap();
        let strs = |k: &str| -> Vec<String> { st["permissions"][k].as_array().unwrap().iter().map(|x| x.as_str().unwrap().to_string()).collect() };
        assert_eq!(strs("additionalDirectories"), vec!["/data/bench".to_string()]);
        assert!(strs("allow").contains(&SCOPED_RM_RULE.to_string()) && strs("allow").contains(&"Edit(//data/bench/**)".to_string()));
        assert!(strs("allow").contains(&"Read(//mnt/llm/Model/**)".to_string()) && strs("deny").contains(&"Edit(//mnt/llm/Model/**)".to_string()));
        assert!(!strs("allow").iter().any(|r| r.contains("/data/other")));
        std::fs::remove_dir_all(&dir).ok();
    }
}
