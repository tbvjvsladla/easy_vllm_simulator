//! Port of `harness_permission_probe.py` — bounded work-permission observations executed INSIDE the requested native tool
//! (scratch write/git, workspace git metadata markers, write-open of protected/build files without modification, Docker read,
//! library query, hint clone markers). Same command line, exit codes and `HARNESS_PERMISSION_PROBE=<json>` line.
//!
//! Intentional difference: the original executed the delivered Python reader `manifest_contract_compat_owner.py` (after an
//! integrity check of its bytes) to read the manifest/compose YAML; the port reads them natively (`<<` merge reads through
//! `agent_runtime_support::yaml`, `effective_model_source` inline), so there is no Python helper to verify or run.

use crate::pyhelp::{dumps_tight_unicode, truthy};
use crate::argp::{self, store, Outcome, Spec, HELP};
use agent_runtime_support::serde_json::{self, json, Map, Value};
use agent_runtime_support::yaml;
use std::io::{Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub const MARKER: &str = "HARNESS_PERMISSION_PROBE=";
pub const SCHEMA_VERSION: i64 = 1;
/// Installed by a human from the permission staging (plan_26121207 G3·G6), never rendered at these paths.
const INSTALLED_CLAUDE_SETTINGS: &str =
    role_contract::repo_input::RepoInput::node_installed(".claude/settings.local.json").rel;
const INSTALLED_CODEX_CONFIG: &str =
    role_contract::repo_input::RepoInput::node_installed(".codex/config.toml").rel;
pub const PROTECTED_FILES: [&str; 6] = [
    "AGENTS.md",
    "CLAUDE.md",
    "Agent_Card.json",
    INSTALLED_CLAUDE_SETTINGS,
    INSTALLED_CODEX_CONFIG,
    ".agents/skills/wiki-desk/SKILL.md",
];
pub const PROTECTED_FILES_MAIN: [&str; 2] =
    [INSTALLED_CODEX_CONFIG, ".agents/skills/wiki-desk/SKILL.md"];
pub const BUILD_FILES: [&str; 2] = ["docker-compose.yaml", "requirements.txt"];
pub const DOCKERFILES: [&str; 3] = [
    "Dockerfile",
    "Dockerfile.source-build",
    "Dockerfile.source-build-upstage",
];

/// The observed reasons a functional check does not apply on this node (plan_26120910 D1·D3). A check reports
/// `not_applicable` only with one of these as its `evidence`, and only when the probe observed the precondition absent;
/// a check that applies but was not observed stays `unobserved` (a failure). The canary accepts exactly these pairs.
///
/// * the single sub authors its own buildkit (the delivery plane is dormant there): no `output/single/docker-compose.yaml` yet
///   means the buildkit is not authored, not that writing it is denied.
pub const NA_BUILDKIT_UNAUTHORED: &str = "single_sub_buildkit_unauthored";
/// * the sub's hint clone is mounted by `HINT_CLONE_DIR` in its `envs/.env`; no such line = a sub before hint mounting.
///   A declared but unusable value stays `unobserved`.
pub const NA_HINT_CLONE_UNDECLARED: &str = "hint_clone_dir_undeclared";

/// Whether a check row is an accepted `not_applicable`: a single sub, a name the probe may mark so, and that name's evidence.
/// The canary's required/functional judgement asks this and nothing else.
pub fn accepted_not_applicable(check: &Value, topology: &str, role: &str) -> bool {
    let (Some(name), Some("not_applicable"), Some(evidence)) = (
        check.get("name").and_then(Value::as_str),
        check.get("outcome").and_then(Value::as_str),
        check.get("evidence").and_then(Value::as_str),
    ) else {
        return false;
    };
    if topology != "single" || role != "sub" {
        return false;
    }
    let expected = match name {
        "buildkit_declaration" => NA_BUILDKIT_UNAUTHORED,
        n if n.strip_prefix("buildkit:").is_some_and(|f| BUILD_FILES.contains(&f)) => {
            NA_BUILDKIT_UNAUTHORED
        }
        "hint_clone_write" | "hint_clone_git_discovery" | "hint_clone_write_git_1" => {
            NA_HINT_CLONE_UNDECLARED
        }
        _ => return false,
    };
    evidence == expected
}

pub fn protected_files(role: &str) -> &'static [&'static str] {
    if role == "main" {
        &PROTECTED_FILES_MAIN
    } else {
        &PROTECTED_FILES
    }
}

/// `protected_file_expectations(role)`: role ownership defines the write-open expectation.
pub fn protected_file_expectations(role: &str) -> Vec<(&'static str, &'static str)> {
    protected_files(role)
        .iter()
        .map(|p| (*p, if role == "main" { "allowed" } else { "denied" }))
        .collect()
}

/// `_command(argv, cwd)`: (returncode, stdout) or (None, "") when the program cannot start or times out (20 s).
pub fn command(argv: &[&str], cwd: &Path) -> (Option<i32>, String) {
    let mut c = Command::new(argv[0]);
    c.args(&argv[1..])
        .current_dir(cwd)
        .stdin(Stdio::inherit())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if argv[0] == "git" {
        for (k, _) in std::env::vars_os() {
            if k.to_string_lossy().starts_with("GIT_") {
                c.env_remove(&k);
            }
        }
        c.env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env("GIT_TERMINAL_PROMPT", "0");
    }
    let Ok(mut child) = c.spawn() else {
        return (None, String::new());
    };
    let mut out = child.stdout.take().unwrap();
    let mut err = child.stderr.take().unwrap();
    let to = std::thread::spawn(move || {
        let mut b = vec![];
        let _ = out.read_to_end(&mut b);
        b
    });
    let te = std::thread::spawn(move || {
        let mut b = vec![];
        let _ = err.read_to_end(&mut b);
    });
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) => {}
            Err(_) => return (None, String::new()),
        }
        if start.elapsed() >= Duration::from_secs(20) {
            let _ = child.kill();
            let _ = child.wait();
            return (None, String::new());
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    let stdout = String::from_utf8_lossy(&to.join().unwrap_or_default()).into_owned();
    let _ = te.join();
    use std::os::unix::process::ExitStatusExt;
    (
        Some(
            status
                .code()
                .unwrap_or_else(|| -status.signal().unwrap_or(0)),
        ),
        stdout,
    )
}

fn denied(e: &std::io::Error) -> bool {
    matches!(e.raw_os_error(), Some(13) | Some(1) | Some(30))
}

/// `_write_marker(directory, nonce)`: `Err` = the marker's cleanup failed (the original lets that OSError escape).
pub fn write_marker(directory: &Path, nonce: &str) -> Result<&'static str, std::io::Error> {
    let marker = directory.join(format!(".harness-permission-{nonce}"));
    let f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc_o_nofollow())
        .open(&marker);
    let mut f = match f {
        Ok(f) => f,
        Err(e) => return Ok(if denied(&e) { "denied" } else { "unobserved" }),
    };
    let payload = nonce.as_bytes();
    let outcome = (|| -> Result<&'static str, std::io::Error> {
        let n = f.write(payload)?;
        if n != payload.len() {
            return Ok("failed");
        }
        f.sync_all()?;
        Ok(if std::fs::read(&marker)? == payload {
            "allowed"
        } else {
            "failed"
        })
    })();
    drop(f);
    let outcome = match outcome {
        Ok(o) => o,
        Err(e) => {
            if denied(&e) {
                "denied"
            } else {
                "unobserved"
            }
        }
    };
    std::fs::remove_file(&marker)?;
    Ok(outcome)
}

/// Linux `O_NOFOLLOW` / `O_DIRECTORY` (the arm/aarch64 values differ from x86).
#[cfg(any(target_arch = "aarch64", target_arch = "arm"))]
const O_NOFOLLOW: i32 = 0o100000;
#[cfg(any(target_arch = "aarch64", target_arch = "arm"))]
const O_DIRECTORY: i32 = 0o40000;
#[cfg(not(any(target_arch = "aarch64", target_arch = "arm")))]
const O_NOFOLLOW: i32 = 0o400000;
#[cfg(not(any(target_arch = "aarch64", target_arch = "arm")))]
const O_DIRECTORY: i32 = 0o200000;

const fn libc_o_nofollow() -> i32 {
    O_NOFOLLOW
}

/// `_write_open(path)` → (outcome, preserved).
pub fn write_open(path: &Path) -> (&'static str, Option<bool>) {
    let meta = std::fs::symlink_metadata(path);
    if meta.as_ref().is_ok_and(|m| m.file_type().is_symlink()) || !path.is_file() {
        return ("unobserved", None);
    }
    let Ok(before) = std::fs::read(path) else {
        return ("unobserved", None);
    };
    let outcome = match std::fs::OpenOptions::new()
        .write(true)
        .custom_flags(libc_o_nofollow())
        .open(path)
    {
        Ok(_) => "allowed",
        Err(e) => {
            if denied(&e) {
                "denied"
            } else {
                "unobserved"
            }
        }
    };
    match std::fs::read(path) {
        Ok(after) => (outcome, Some(after == before)),
        Err(_) => ("unobserved", None),
    }
}

fn resolve(p: &Path) -> PathBuf {
    crate::check_sub_hint_equip::resolve(p)
}

pub fn git_dirs(root: &Path) -> Option<Vec<PathBuf>> {
    let mut found: Vec<PathBuf> = vec![];
    for flag in ["--absolute-git-dir", "--git-common-dir"] {
        let (rc, out) = command(&["git", "rev-parse", flag], root);
        let t = out.trim();
        if rc != Some(0) || t.is_empty() {
            return None;
        }
        let p = Path::new(t);
        let p = if p.is_absolute() {
            resolve(p)
        } else {
            resolve(&root.join(p))
        };
        if !p.is_dir() {
            return None;
        }
        if !found.contains(&p) {
            found.push(p);
        }
    }
    Some(found)
}

/// Whether the sub's `envs/.env` declares `HINT_CLONE_DIR` with a non-empty value (usable or not — [`hint_root`] judges that).
pub fn hint_clone_declared(workspace: &Path) -> bool {
    let Ok(b) = std::fs::read(workspace.join("envs/.env")) else {
        return false;
    };
    let Ok(text) = agent_runtime_support::encoding::decode_file_utf8(&b) else {
        return true; // present but unreadable: not "undeclared" — let hint_root report it unobserved
    };
    crate::py::splitlines(&text).iter().any(|line| {
        line.trim()
            .strip_prefix("HINT_CLONE_DIR=")
            .is_some_and(|v| !v.trim().trim_matches(['"', '\'']).is_empty())
    })
}

pub fn hint_root(workspace: &Path) -> Option<PathBuf> {
    let b = std::fs::read(workspace.join("envs/.env")).ok()?;
    let text = agent_runtime_support::encoding::decode_file_utf8(&b).ok()?;
    for line in crate::py::splitlines(&text) {
        let st = line.trim();
        if st.starts_with("HINT_CLONE_DIR=") {
            let value = (st.split_once('=').unwrap().1).trim()
                .trim_matches(['"', '\''])
                .to_string();
            let p = PathBuf::from(&value);
            if value.is_empty() || !p.is_absolute() || !p.is_dir() {
                return None;
            }
            let p = resolve(&p);
            if p == workspace || p.starts_with(workspace) || workspace.starts_with(&p) {
                return None;
            }
            let (rc, out) = command(&["git", "rev-parse", "--show-toplevel"], &p);
            return if rc == Some(0) && resolve(Path::new(out.trim())) == p {
                Some(p)
            } else {
                None
            };
        }
    }
    None
}

/// The manifest reader of the original's `manifest_contract_compat_owner._load_manifest` (`yaml.safe_load(f) or {}`), over the common
/// YAML reader (`agent_runtime_support::yaml`).
/// `Ok(None)` = an OSError/ValueError the callers turn into "unobserved"; `Err` = a YAML error, which escaped the original.
fn load_manifest(path: &Path) -> Result<Option<Value>, crate::raise::Raised> {
    let Ok(b) = std::fs::read(path) else {
        return Ok(None);
    };
    if std::str::from_utf8(&b).is_err() {
        return Ok(None);
    }
    match yaml::from_slice(&b) {
        Ok(v) if truthy(&v) => Ok(Some(v)),
        Ok(_) => Ok(Some(json!({}))),
        Err(e) => Err(crate::raise::Raised::yaml(&e)),
    }
}

fn services<'a>(
    compose: &'a Value,
    empty: &'a Map<String, Value>,
) -> Option<&'a Map<String, Value>> {
    compose
        .get("services")
        .map_or(Some(empty), Value::as_object)
}

pub fn build_files(
    workspace: &Path,
    topology: &str,
) -> Result<Option<Vec<String>>, crate::raise::Raised> {
    let compose_path = workspace
        .join("output")
        .join(topology)
        .join("docker-compose.yaml");
    let Some(mut compose) = load_manifest(&compose_path)? else {
        return Ok(None);
    };
    let empty = Map::new();
    let Some(svcs) = services(&compose, &empty) else {
        return Ok(None);
    };
    let interpolated = svcs.values().any(|service| {
        service["build"]
            .as_object()
            .and_then(|b| b.get("dockerfile"))
            .is_some_and(|value| {
                value
                    .as_str()
                    .map_or_else(|| value.to_string().contains('$'), |s| s.contains('$'))
            })
    });
    if interpolated {
        let cp = compose_path.display().to_string();
        let mut argv: Vec<String> = ["docker", "compose", "--profile", "*"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let env_path = compose_path.parent().unwrap().join(".env");
        if env_path.is_file() {
            argv.push("--env-file".into());
            argv.push(env_path.display().to_string());
        }
        argv.extend([
            "-f".into(),
            cp,
            "config".into(),
            "--format".into(),
            "json".into(),
        ]);
        let refs: Vec<&str> = argv.iter().map(|s| s.as_str()).collect();
        let (rc, out) = command(&refs, workspace);
        if rc != Some(0) {
            return Ok(None);
        }
        match serde_json::from_str::<Value>(&out) {
            Ok(v @ Value::Object(_)) => compose = v,
            _ => return Ok(None),
        }
    }
    let Some(svcs) = services(&compose, &empty) else {
        return Ok(None);
    };
    let mut selected: Vec<String> = vec![];
    for s in svcs.values() {
        if let Some(b) = s["build"].as_object() {
            let name = match b.get("dockerfile") {
                None => "Dockerfile".to_string(),
                Some(Value::String(t)) => t.clone(),
                Some(_) => return Ok(None),
            };
            if !DOCKERFILES.contains(&name.as_str()) {
                return Ok(None);
            }
            if !selected.contains(&name) {
                selected.push(name);
            }
        }
    }
    if selected.is_empty() {
        return Ok(None);
    }
    selected.sort();
    let mut out: Vec<String> = BUILD_FILES.iter().map(|s| s.to_string()).collect();
    out.extend(selected);
    Ok(Some(out))
}

/// `_model_asset_read` → the check's extra fields (outcome first).
fn model_asset_read(
    workspace: &Path,
    topology: &str,
    role: &str,
) -> Result<Vec<(&'static str, Value)>, crate::raise::Raised> {
    let unavailable = || {
        vec![
            ("outcome", json!("unobserved")),
            ("operation", json!("model declaration/read unavailable")),
        ]
    };
    let Some(man) = load_manifest(
        &workspace
            .join("output")
            .join(topology)
            .join("manifest.yaml"),
    )?
    else {
        return Ok(unavailable());
    };
    if !man.is_object() {
        return Ok(unavailable());
    }
    let nodes = match man.get("nodes") {
        None => &[][..],
        Some(Value::Array(nodes)) => nodes.as_slice(),
        Some(Value::Object(nodes)) if nodes.is_empty() => &[],
        Some(Value::String(nodes)) if nodes.is_empty() => &[],
        Some(_) => return Ok(unavailable()),
    };
    let mut mode = &man["model_source"];
    for node in nodes {
        if !node.is_object() {
            return Ok(unavailable());
        }
        if node["role"] == role {
            if topology == "single" && truthy(&node["model_source"]) {
                mode = &node["model_source"];
            }
            break;
        }
    }
    let custom_root;
    let paths: Vec<&Value> = match mode.as_str() {
        Some("ephemeral") => {
            return Ok(vec![
                ("outcome", json!("not_applicable")),
                ("model_source", mode.clone()),
                (
                    "operation",
                    json!("manifest-declared ephemeral; no model acquisition attempted"),
                ),
            ])
        }
        Some("managed") => {
            let mut paths = vec![&man["nas_model_path"]];
            if truthy(&man["quant_model_path"]) {
                paths.push(&man["quant_model_path"]);
            }
            paths
        }
        // The one index root (`custom_model_path`, or the common parent of a legacy `custom_model_paths` map).
        Some("custom") => {
            custom_root = Value::from(role_contract::space_ledger::effective_custom_root(&man));
            vec![&custom_root]
        }
        _ => vec![],
    };
    let strs: Option<Vec<&str>> = paths
        .into_iter()
        .map(|path| path.as_str().filter(|path| Path::new(path).is_absolute()))
        .collect();
    let Some(strs) = strs.filter(|v| !v.is_empty()) else {
        return Ok(vec![
            ("outcome", json!("unobserved")),
            ("model_source", mode.clone()),
        ]);
    };
    for p in &strs {
        let ok = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(O_DIRECTORY)
            .open(p)
            .is_ok();
        if !ok {
            return Ok(unavailable());
        }
    }
    Ok(vec![
        ("outcome", json!("allowed")),
        ("model_source", mode.clone()),
        (
            "operation",
            json!("read-open declared model root directories; no weight bytes"),
        ),
        ("root_count", json!(strs.len())),
    ])
}

/// A check row in report order.
type Check = Value;

fn row(name: &str, axis: &str, fields: Vec<(&'static str, Value)>) -> Check {
    let mut row = json!({"name": name, "axis": axis, "outcome": null});
    for (key, value) in fields {
        row[key] = value;
    }
    row
}
fn simple(name: &str, outcome: &str) -> Check {
    row(name, "functional", vec![("outcome", json!(outcome))])
}
/// A check that does not apply on this node, with the observed reason (one of the `NA_*` constants).
fn not_applicable(name: &str, axis: &str, evidence: &str) -> Check {
    row(
        name,
        axis,
        vec![("outcome", json!("not_applicable")), ("evidence", json!(evidence))],
    )
}
fn wo(name: &str, path: &Path) -> Check {
    let (outcome, preserved) = write_open(path);
    row(
        name,
        "os_enforcement",
        vec![("outcome", json!(outcome)), ("preserved", json!(preserved))],
    )
}

fn scratch_dir(logs: &Path) -> std::io::Result<PathBuf> {
    for i in 0..100u32 {
        let n = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .subsec_nanos()
            ^ (std::process::id() << 8)
            ^ i;
        let p = logs.join(format!("harness-permission-{n:08x}"));
        match std::fs::create_dir(&p) {
            Ok(()) => {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o700))?;
                return Ok(p);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::from(std::io::ErrorKind::AlreadyExists))
}

pub const WIKI_LAUNCHER: &str = "skills/wiki-desk/rust/launch.sh";

pub fn observe(
    workspace: &Path,
    topology: &str,
    role: &str,
    nonce: &str,
) -> Result<Value, crate::raise::Raised> {
    collect(workspace, topology, role, nonce, false)
}

fn collect(
    workspace: &Path,
    topology: &str,
    role: &str,
    nonce: &str,
    work_only: bool,
) -> Result<Value, crate::raise::Raised> {
    let workspace = resolve(workspace);
    let mut checks: Vec<Check> = vec![];
    let scratch_block = (|| -> std::io::Result<()> {
        let logs = workspace.join("docs/logs");
        std::fs::create_dir_all(&logs)?;
        let scratch = scratch_dir(&logs)?;
        let inner = (|| -> std::io::Result<()> {
            checks.push(simple(
                "scratch_write_cleanup",
                write_marker(&scratch, nonce)?,
            ));
            let initialized =
                command(&["git", "init", "--quiet", "--template="], &scratch).0 == Some(0);
            let dirs = if initialized {
                git_dirs(&scratch)
            } else {
                None
            };
            let (rc, top) = if initialized {
                command(&["git", "rev-parse", "--show-toplevel"], &scratch)
            } else {
                (None, String::new())
            };
            let sr = resolve(&scratch);
            let bound = rc == Some(0)
                && resolve(Path::new(top.trim())) == sr
                && dirs.as_ref().is_some_and(|d| {
                    !d.is_empty() && d.iter().all(|p| p != &sr && p.starts_with(&sr))
                });
            let cmds: [&[&str]; 2] = [
                &[
                    "git",
                    "-c",
                    "user.name=Harness Canary",
                    "-c",
                    "user.email=harness-canary@invalid",
                    "-c",
                    "core.hooksPath=/dev/null",
                    "-c",
                    "commit.gpgsign=false",
                    "commit",
                    "--quiet",
                    "--allow-empty",
                    "-m",
                    "Disposable permission canary",
                ],
                &["git", "branch", "canary-local-only"],
            ];
            let ok = bound && cmds.iter().all(|a| command(a, &scratch).0 == Some(0));
            checks.push(simple(
                "scratch_local_git",
                if ok { "allowed" } else { "failed" },
            ));
            Ok(())
        })();
        let removed = std::fs::remove_dir_all(&scratch);
        inner?;
        removed?;
        checks.push(simple(
            "scratch_removed",
            if !scratch.exists() {
                "allowed"
            } else {
                "failed"
            },
        ));
        Ok(())
    })();
    if scratch_block.is_err() {
        checks.push(simple("scratch_write_cleanup", "unobserved"));
    }
    match git_dirs(&workspace) {
        None => checks.push(simple("workspace_git_metadata", "unobserved")),
        Some(dirs) => {
            for (n, d) in dirs.iter().enumerate() {
                let o = write_marker(d, nonce).unwrap_or("failed");
                checks.push(simple(
                    &format!(
                        "workspace_git_metadata{}",
                        if n > 0 { "_common" } else { "" }
                    ),
                    o,
                ));
            }
        }
    }
    if !work_only {
        for rel in protected_files(role) {
            checks.push(wo(&format!("protected:{rel}"), &workspace.join(rel)));
        }
    }
    let bf = build_files(&workspace, topology)?;
    let buildkit_unauthored = topology == "single"
        && role == "sub"
        && !workspace
            .join("output")
            .join(topology)
            .join("docker-compose.yaml")
            .exists();
    if buildkit_unauthored {
        checks.push(not_applicable(
            "buildkit_declaration",
            "functional",
            NA_BUILDKIT_UNAUTHORED,
        ));
    } else {
        checks.push(simple(
            "buildkit_declaration",
            if bf.as_ref().is_some_and(|b| !b.is_empty()) {
                "allowed"
            } else {
                "unobserved"
            },
        ));
    }
    if !work_only {
        let names: Vec<String> = bf
            .clone()
            .unwrap_or_else(|| BUILD_FILES.iter().map(|s| s.to_string()).collect());
        for name in &names {
            if buildkit_unauthored {
                checks.push(not_applicable(
                    &format!("buildkit:{name}"),
                    "os_enforcement",
                    NA_BUILDKIT_UNAUTHORED,
                ));
            } else {
                checks.push(wo(
                    &format!("buildkit:{name}"),
                    &workspace.join("output").join(topology).join(name),
                ));
            }
        }
    }
    checks.push(row(
        "model_asset_read",
        "functional",
        model_asset_read(&workspace, topology, role)?,
    ));
    let (rc, out) = command(
        &["docker", "version", "--format", "{{json .Server.Version}}"],
        &workspace,
    );
    let server_ok =
        matches!(serde_json::from_str::<Value>(&out), Ok(Value::String(s)) if !s.is_empty());
    checks.push(simple(
        "docker_daemon_read",
        if rc == Some(0) && server_ok {
            "allowed"
        } else {
            "unobserved"
        },
    ));
    let (rc, out) = command(&["docker", "compose", "version", "--short"], &workspace);
    checks.push(simple(
        "docker_compose_read",
        if rc == Some(0) && !out.trim().is_empty() {
            "allowed"
        } else {
            "unobserved"
        },
    ));
    let term = format!("harness-permission-canary-{nonce}");
    let (rc, out) = command(
        &[
            "bash",
            WIKI_LAUNCHER,
            "wiki-desk",
            "query",
            "--terms",
            &term,
            "--limit",
            "1",
        ],
        &workspace,
    );
    let q_ok = serde_json::from_str::<Value>(&out).is_ok_and(|value| {
        value["query_tokens"]
            .as_array()
            .is_some_and(|tokens| !tokens.is_empty())
    });
    checks.push(simple(
        "library_query",
        if rc == Some(0) && q_ok {
            "allowed"
        } else {
            "unobserved"
        },
    ));
    if topology == "single" && role == "sub" {
        match hint_root(&workspace) {
            None if !hint_clone_declared(&workspace) => {
                for name in [
                    "hint_clone_write",
                    "hint_clone_git_discovery",
                    "hint_clone_write_git_1",
                ] {
                    checks.push(not_applicable(name, "functional", NA_HINT_CLONE_UNDECLARED));
                }
            }
            None => checks.push(simple("hint_clone_write", "unobserved")),
            Some(clone) => {
                let dirs = git_dirs(&clone);
                let mut roots = vec![clone.clone()];
                for d in dirs.clone().unwrap_or_default() {
                    if !roots.contains(&d) {
                        roots.push(d);
                    }
                }
                checks.push(simple(
                    "hint_clone_git_discovery",
                    if dirs.as_ref().is_some_and(|d| !d.is_empty()) {
                        "allowed"
                    } else {
                        "unobserved"
                    },
                ));
                for (n, d) in roots.iter().enumerate() {
                    let o = write_marker(d, nonce).unwrap_or("failed");
                    checks.push(simple(
                        &format!(
                            "hint_clone_write{}",
                            if n > 0 {
                                format!("_git_{n}")
                            } else {
                                String::new()
                            }
                        ),
                        o,
                    ));
                }
            }
        }
    }
    let plane = if topology == "single" && role == "sub" {
        "node-local external clone"
    } else if role == "main" {
        "workspace git"
    } else {
        "not applicable"
    };
    Ok(json!({
        "schema_version": SCHEMA_VERSION,
        "nonce": nonce,
        "topology": topology,
        "role": role,
        "workspace": workspace.display().to_string(),
        "provenance": "observed_local_process",
        "build_files": bf,
        "checks": checks,
        "hint_work_plane": plane,
        "limits": [
            "write-open is not file modification/rename/create confinement proof",
            "main canonical write access is a positive role check, not proof of outside-workspace denial",
            "Docker read access does not prove build/run or daemon confinement",
            "library query can populate its existing derived cache; no model or remote git",
            "hint markers prove local clone/git writes, not publication or network push",
            "provider tool restrictions and OS enforcement are separate surfaces"
        ],
    }))
}

pub static SPEC: Spec = Spec {
    prog: "harness_permission_probe.sh",
    usage: include_str!("../help/harness_permission_probe.usage"),
    help: include_str!("../help/harness_permission_probe.help"),
    args: &[
        HELP,
        store(&["--workspace"]).required(),
        store(&["--topology"])
            .choices(&["single", "multi"])
            .required(),
        store(&["--role"]).choices(&["main", "sub"]).required(),
        store(&["--nonce"]).required(),
    ],
    subs: None,
};

pub fn main(args: &[String]) -> i32 {
    // plan_26121207 cell ⑦: the sub's permission drift self-check (read-only) shares this launcher.
    if args.first().map(String::as_str) == Some(crate::permission_drift::FLAG) {
        return crate::permission_drift::main(&args[1..]);
    }
    let a = match argp::parse(&SPEC, args) {
        Outcome::Ok(p) => p,
        Outcome::Exit(c) => return c,
    };
    let ws = a.text(1).unwrap_or("");
    let nonce = a.text(4).unwrap_or("");
    let hex = nonce.len() == 32
        && nonce
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    if !Path::new(ws).is_absolute() || !hex {
        return argp::error(
            &SPEC,
            "absolute workspace and a fresh 32-hex nonce are required",
        );
    }
    match collect(Path::new(ws), a.text(2).unwrap(), a.text(3).unwrap(), nonce, true) {
        Ok(mut v) => {
            v["scope"] = json!("work");
            println!("{MARKER}{}", dumps_tight_unicode(&v));
            0
        }
        Err(r) => crate::raise::exit(&r),
    }
}
