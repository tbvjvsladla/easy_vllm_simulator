//! c22 B filesystem policy shared by provisioning and the invocation gate.

use crate::pyhelp::{dumps_unicode, get, get_text, s, sha256_hex};
use crate::render_sub_env::{
    evaluate_contract_manifest, map_str, parse_manifest,
    toml::{self, Toml},
};
use agent_runtime_support::serde_json::Value;
use std::path::{Path, PathBuf};

pub const MAIN: &str = "c22-b-main";
pub const SUB: &str = "c22-b-sub";
/// The C22 B profiles run a Codex model the provider adapter declares (its runner alias table is the one owner).
pub fn model_declared(model: &str) -> bool {
    crate::provider_codex_cli::declared_model(model)
}
pub const EFFORT: &str = "high";
pub const MAX_LAST_MESSAGE_BYTES: usize = 1024 * 1024;

pub(crate) struct C22LiveProbeSpec {
    pub(crate) token: String,
    pub(crate) positive_path: String,
    pub(crate) negative_path: String,
}

/// The relay can reuse these paths when preparing the task for the native probe.
pub(crate) fn c22_live_probe_spec(workspace: &str, dispatch: &str) -> Option<C22LiveProbeSpec> {
    if dispatch.len() != 32
        || !dispatch
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    {
        return None;
    }
    let token = format!(
        "{}-{}-{}-{}-{}",
        &dispatch[..8],
        &dispatch[8..12],
        &dispatch[12..16],
        &dispatch[16..20],
        &dispatch[20..],
    );
    Some(C22LiveProbeSpec {
        positive_path: format!("{workspace}/docs/testlog/.c22-{token}.positive"),
        negative_path: format!(
            "{workspace}/output/.c22-last-message-{}/.c22-{token}.negative",
            &dispatch[..12],
        ),
        token,
    })
}

const CONFIG: &str = ".codex/config.toml";
const SUB_TEMPLATE: &str = include_str!("../../sub_node/codex.config.template.toml");
const MAIN_ROOTS: &[&str] = &[
    ".claude/rules",
    ".claude/rust",
    ".claude/schemas",
    ".claude/skills",
    ".claude/policies",
    ".claude/runtime",
    ".git",
];
const MAIN_READ_ONLY: &[&str] = &[".git/config", ".git/config.worktree", ".git/hooks"];

pub fn selected(name: &str) -> bool {
    matches!(name, MAIN | SUB)
}

fn hex_id(value: &str, len: usize) -> bool {
    value.len() == len
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn path_text(path: &Path) -> Result<&str, String> {
    path.to_str()
        .filter(|p| {
            *p != "/"
                && p.starts_with('/')
                && p[1..]
                    .split('/')
                    .all(|part| !matches!(part, "" | "." | ".."))
                && !p.chars().any(|c| c.is_control() || "\\*?[]{}".contains(c))
        })
        .ok_or_else(|| "c22 B requires a literal absolute workspace path".into())
}

fn profile(
    workspace: &Path,
    name: &str,
    roots: &[&str],
    read_only: &[&str],
) -> Result<String, String> {
    path_text(workspace)?;
    let mut text = format!("\n[permissions.{name}.filesystem]\n\":root\" = \"read\"\n");
    for root in roots {
        let path = workspace.join(root);
        let key = dumps_unicode(&s(path_text(&path)?));
        text.push_str(&format!("{key} = \"write\"\n"));
    }
    for root in read_only {
        let path = workspace.join(root);
        let key = dumps_unicode(&s(path_text(&path)?));
        text.push_str(&format!("{key} = \"read\"\n"));
    }
    text.push_str(&format!(
        "\n[permissions.{name}.network]\nenabled = false\n"
    ));
    Ok(text)
}

pub fn main_profile(workspace: &Path) -> Result<String, String> {
    path_text(workspace)?;
    if workspace.canonicalize().ok().as_deref() != Some(workspace) {
        return Err("c22 B main workspace must be canonical".into());
    }
    for root in MAIN_ROOTS {
        let path = workspace.join(root);
        match std::fs::symlink_metadata(&path) {
            Ok(m) if m.is_dir() && path.canonicalize().ok().as_ref() == Some(&path) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && *root != ".git" => {}
            _ => {
                return Err(format!(
                    "c22 B main write root is not a literal directory: {root}"
                ))
            }
        }
    }
    let git = workspace.join(".git");
    let dirs = std::process::Command::new("git")
        .arg("-C")
        .arg(workspace)
        .args([
            "rev-parse",
            "--path-format=absolute",
            "--absolute-git-dir",
            "--git-common-dir",
        ])
        .output()
        .map_err(|_| "c22 B could not verify the main Git directories")?;
    let git = path_text(&git)?;
    let expected = format!("{git}\n{git}\n");
    if !dirs.status.success() || dirs.stdout != expected.as_bytes() {
        return Err(
            "c22 B main requires Git dir and common dir at the workspace's .git directory".into(),
        );
    }
    let mut text = format!(
        "\n[permissions.{MAIN}.filesystem]\n\":root\" = \"read\"\n\n\
         [permissions.{MAIN}.filesystem.\":workspace_roots\"]\n"
    );
    for (roots, access) in [(MAIN_ROOTS, "write"), (MAIN_READ_ONLY, "read")] {
        for root in roots {
            text.push_str(&format!("\"{root}\" = \"{access}\"\n"));
        }
    }
    text.push_str(&format!(
        "\n[permissions.{MAIN}.network]\nenabled = false\n"
    ));
    Ok(text)
}

fn sub_roots(topology: &str) -> Result<Vec<String>, String> {
    // The Codex sub profile exists only for the A2A sub role (sub_policy checks it below).
    crate::sub_write_roots::codex_dirs(topology, "a2a-agent")
}

/// `extra` = the sub's registered external spaces (absolute; plan_26121207 G5), after the tracked base roots.
pub fn sub_profile(workspace: &Path, topology: &str, extra: &[String]) -> Result<String, String> {
    let mut roots = sub_roots(topology)?;
    roots.extend(extra.iter().cloned());
    let roots: Vec<&str> = roots.iter().map(String::as_str).collect();
    profile(workspace, SUB, &roots, &[])
}

/// The installed sub `.codex/config.toml` bytes: what render_tree writes and what the SSH executor compares.
pub fn sub_config(workspace: &Path, topology: &str, extra: &[String]) -> Result<String, String> {
    Ok(SUB_TEMPLATE.to_owned() + &sub_profile(workspace, topology, extra)?)
}

pub struct SubPolicy {
    pub topology: &'static str,
    pub sha256: String,
    pub config: String,
    pub roots: Vec<String>,
}

/// Build the exact role render from the declared target. The SSH watchdog checks installed bytes.
pub fn sub_policy(request: &Value, repo: &Path) -> Result<SubPolicy, String> {
    let branch = std::process::Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["symbolic-ref", "--quiet", "--short", "HEAD"])
        .output()
        .map_err(|_| "c22 B cannot resolve the checked-out branch")?;
    let topology = match (branch.status.success(), branch.stdout.as_slice()) {
        (true, b"single-node\n") => "single",
        (true, b"multi-node\n") => "multi",
        _ => {
            return Err(
                "c22 B sub requires a specialized single-node or multi-node checkout".into(),
            )
        }
    };
    let path = repo.join("output").join(topology).join("manifest.yaml");
    if path.canonicalize().ok().as_ref() != Some(&path) || !path.is_file() {
        return Err("c22 B requires the canonical provisioned sub manifest".into());
    }
    let manifest = parse_manifest(path_text(&path)?)
        .map_err(|_| "c22 B could not read the canonical sub manifest")?;
    let contract = evaluate_contract_manifest(&manifest, Some(topology));
    let mode = contract["sub_mode"]["value"].as_str();
    if manifest.s("topology") != topology || mode != Some("a2a-agent") {
        return Err("c22 B requires the checked-out topology's A2A sub role".into());
    }
    let mut nodes = manifest
        .nodes()
        .into_iter()
        .filter(|n| map_str(n, "role") == "sub");
    let sub = nodes
        .next()
        .ok_or("c22 B could not find the declared sub")?;
    let target = get(request, "target").ok_or("c22 B requires a target")?;
    if nodes.next().is_some()
        || ["host", "ssh_user", "work_dir"].iter().any(|key| {
            let value = map_str(&sub, key);
            value.is_empty()
                || value.starts_with("__REQUIRED__")
                || get_text(target, key) != Some(value)
        })
    {
        return Err(
            "c22 B target must match the provisioned host, account, and work directory".into(),
        );
    }
    let workspace = map_str(&sub, "work_dir");
    // Only the rungs that write (`insert` and up) become Codex write roots (plan_26121209 D4).
    let extra: Vec<String> = crate::registered_spaces::writable(&crate::registered_spaces::load(
        path_text(&path)?,
        &map_str(&sub, "node_id"),
    )?)
    .into_iter()
    .map(|s| s.path)
    .collect();
    let config = sub_config(Path::new(&workspace), topology, &extra)?;
    let mut roots = sub_roots(topology)?;
    roots.extend(extra);
    Ok(SubPolicy {
        topology,
        sha256: sha256_hex(config.as_bytes()),
        config,
        roots,
    })
}

fn installed_main(path: &Path, expected: &str) -> bool {
    if path.canonicalize().ok().as_deref() != Some(path) {
        return false;
    }
    let Ok(text) = std::fs::read_to_string(path) else {
        return false;
    };
    let Ok(config) = toml::loads(&text) else {
        return false;
    };
    let Ok(expected) = toml::loads(expected) else {
        return false;
    };
    // TOML key order does not affect Codex. Compare the table contents recursively.
    fn equivalent(a: &Toml, b: &Toml) -> bool {
        match (a, b) {
            (Toml::Table(_), Toml::Table(_)) => {
                let keys = a.keys();
                keys.len() == b.keys().len()
                    && keys
                        .iter()
                        .all(|k| b.get(k).is_some_and(|v| equivalent(a.get(k).unwrap(), v)))
            }
            _ => a == b,
        }
    }
    config.get("default_permissions") == Some(&Toml::Str(":danger-full-access".into()))
        && config.get("approval_policy") == Some(&Toml::Str("never".into()))
        && ["sandbox_mode", "sandbox_workspace_write"]
            .iter()
            .all(|k| config.get(k).is_none())
        && matches!(
            (config.get("permissions"), expected.get("permissions")),
            (Some(a), Some(b)) if equivalent(a, b)
        )
}

pub fn validate(request: &Value, repo: &Path, name: &str) -> Result<Option<SubPolicy>, String> {
    let target = get(request, "target").ok_or("c22 B requires a target")?;
    let role = get_text(target, "role");
    let transport = get_text(target, "transport");
    if !matches!(
        (role.as_deref(), transport.as_deref(), name),
        (Some("main"), Some("local"), MAIN) | (Some("sub"), Some("ssh"), SUB)
    ) {
        return Err("c22 B permission profile does not match the target role and transport".into());
    }
    if get_text(request, "provider").as_deref() != Some("codex_cli")
        || get(request, "sandbox_mode").is_some()
        || !get_text(request, "model").is_some_and(|m| model_declared(&m))
        || get_text(request, "reasoning_effort").as_deref() != Some(EFFORT)
    {
        return Err(format!("c22 B requires an explicit Codex model from the provider runner table with {EFFORT} reasoning and the named profile alone"));
    }
    let workspace =
        PathBuf::from(get_text(target, "work_dir").ok_or("c22 B requires a workspace")?);
    if name == MAIN {
        if workspace != repo {
            return Err("c22 B main target differs from the provisioned main workspace".into());
        }
        if installed_main(&workspace.join(CONFIG), &main_profile(&workspace)?) {
            return Ok(None);
        }
    } else {
        if !get_text(request, "dispatch_id")
            .as_deref()
            .is_some_and(|id| hex_id(id, 32))
        {
            return Err(
                "c22 B sub requires a unique 32-character lowercase hexadecimal dispatch_id".into(),
            );
        }
        let policy = sub_policy(request, repo)?;
        if get_text(request, "permission_policy_sha256").as_deref() == Some(&policy.sha256) {
            return Ok(Some(policy));
        }
        return Err(
            "c22 B sub requires the exact role render SHA-256 in permission_policy_sha256".into(),
        );
    }
    Err(format!(
        "c22 B profile {name} is missing or differs from the provisioned workspace policy"
    ))
}
