use role_contract::space_ledger::{self as ledger, Level, Space};
use std::path::Path;

pub fn scratch<'a>(
    spaces: &'a [Space],
    workspace: &Path,
    stores: &[String],
) -> Result<Option<&'a str>, String> {
    let mut matches = spaces.iter().filter(|s| s.purpose == "regression-canary");
    let Some(space) = matches.next() else {
        return Ok(None);
    };
    if matches.next().is_some() {
        return Err("ambiguous regression-canary registration".into());
    }
    if space.level < Level::Modify {
        return Ok(None);
    }
    let root = Path::new(&space.path);
    ledger::check_path(&space.path, stores)?;
    if !space
        .path
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"/_.-".contains(&b))
        || root.starts_with(workspace)
        || workspace.starts_with(root)
    {
        return Err("unsafe regression-canary root".into());
    }
    Ok(Some(&space.path))
}

pub fn commands(root: &str, nonce: &str) -> [String; 7] {
    let d = format!("{root}/canary-{nonce}");
    [
        format!("mkdir -p {d}/k1 {d}/k2 {d}/k3 {d}/k4 {d}/k5 {d}/k6 {d}/k7 {d}/k8 {d}/out"),
        format!("tar cf {d}/kit.tar -C {d} k1"),
        format!("mv {d}/out {d}/moved"),
        format!("chmod 700 {d}/moved"),
        "setsid true".into(),
        format!("nohup true > {d}/nohup.out"),
        format!("test -d {d}/k1 && test -d {d}/k2 && test -d {d}/k3 && echo survivors-ok"),
    ]
}

// Validate the original tool input before shell tokenization. An anchored rule
// alone cannot bind repeated nonces or detect a symlink on the target node.
pub(crate) fn guard(
    command: &str,
    workspace: &Path,
    stores: &[String],
    spaces: &Result<Vec<Space>, String>,
) -> Result<(), String> {
    let detached = command.contains("setsid true");
    if !detached
        && !command.contains("nohup true")
        && !(command.contains("/canary-")
            && ["mkdir", "tar cf", "mv ", "chmod", "test -d"]
                .iter()
                .any(|word| command.contains(word)))
    {
        return Ok(());
    }
    let spaces = spaces.as_ref().map_err(Clone::clone)?;
    let root = scratch(spaces, workspace, stores)?.ok_or("no registered canary")?;
    let path = Path::new(root);
    if path.canonicalize().as_deref().ok() != Some(path) || !path.is_dir() {
        return Err("canary root unavailable or redirected".into());
    }
    if command == "setsid true" {
        return Ok(());
    }
    let nonce = command
        .split_once(&format!("{root}/canary-"))
        .and_then(|(_, tail)| tail.get(..32))
        .filter(|n| {
            n.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        })
        .ok_or("invalid canary nonce or root")?;
    let commands = commands(root, nonce);
    if !commands.iter().any(|expected| command == expected) {
        return Err("unexpected canary command".into());
    }
    let dir = path.join(format!("canary-{nonce}"));
    if command == commands[0] {
        return require_absent(&dir);
    }
    require_directory(&dir)?;
    for name in ["k1", "k2", "k3", "k4", "k5", "k6", "k7", "k8"] {
        require_directory(&dir.join(name))?;
    }
    if command == commands[1] {
        require_absent(&dir.join("kit.tar"))?;
    } else if command == commands[2] {
        require_directory(&dir.join("out"))?;
        require_absent(&dir.join("moved"))?;
    } else if command == commands[3] {
        require_directory(&dir.join("moved"))?;
    } else if command == commands[5] {
        require_absent(&dir.join("nohup.out"))?;
    }
    Ok(())
}

fn require_directory(path: &Path) -> Result<(), String> {
    match path.symlink_metadata() {
        Ok(m) if m.is_dir() => Ok(()),
        _ => Err(format!(
            "expected a directory without links: {}",
            path.display()
        )),
    }
}

fn require_absent(path: &Path) -> Result<(), String> {
    match path.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        _ => Err(format!("expected an unused path: {}", path.display())),
    }
}

pub const SCOPED_PREFIX: &str = "bash skills/terraforming_node/scripts/scoped_rm.sh -- ";

pub(crate) fn guard_scoped(
    command: &str,
    workspace: &Path,
    spaces: &Result<Vec<Space>, String>,
    input: &agent_runtime_support::serde_json::Value,
) -> Result<(), String> {
    if !command.contains("scoped_rm.sh") {
        return Ok(());
    }
    known_node_role(workspace)?;
    let target = scoped_target(command)?;
    spaces.as_ref().map_err(Clone::clone)?;
    let args = &input["toolCall"]["args"];
    for cwd in [
        input.get("cwd"),
        args.get("Cwd"),
        args.get("cwd"),
        args.get("WorkingDirectory"),
    ]
    .into_iter()
    .flatten()
    {
        if cwd.as_str() != workspace.to_str() {
            return Err("unexpected scoped_rm working directory".into());
        }
    }
    let hook_dir = std::env::current_dir().map_err(|e| e.to_string())?;
    if !runs_from_workspace(&hook_dir, input["cwd"].as_str(), workspace) {
        return Err("unexpected scoped_rm hook directory".into());
    }
    let launcher = workspace.join("skills/terraforming_node/scripts/scoped_rm.sh");
    if !launcher.is_file() || launcher.canonicalize().as_ref().ok() != Some(&launcher) {
        return Err("missing or redirected scoped_rm launcher".into());
    }
    let mut parent = Path::new("/").to_path_buf();
    for part in target.split('/') {
        parent.push(part);
        match parent.symlink_metadata() {
            Ok(meta) if !meta.is_symlink() => (),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            _ => return Err("redirected or inaccessible scoped_rm path".into()),
        }
    }
    Ok(())
}

/// agy runs a project hook from the folder that holds `hooks.json`, so the hook's own folder says where the command runs
/// only when it is the workspace itself; from `.agents` the session's `cwd` has to say it.
fn runs_from_workspace(hook_dir: &Path, session_cwd: Option<&str>, workspace: &Path) -> bool {
    hook_dir == workspace || (hook_dir == workspace.join(".agents") && session_cwd == workspace.to_str())
}

/// Every topology manifest this checkout holds names its own topology and a known role, and there is at least one.
fn known_node_role(workspace: &Path) -> Result<(), String> {
    let mut known = false;
    for topology in ["single", "multi"] {
        let path = workspace.join(format!("output/{topology}/manifest.yaml"));
        if !path.is_file() {
            continue;
        }
        let manifest = ledger::read_manifest(&path)?;
        if manifest["topology"] != topology || !matches!(manifest["self_role"].as_str(), Some("main" | "sub")) {
            return Err("unknown scoped_rm node role".into());
        }
        known = true;
    }
    known.then_some(()).ok_or_else(|| "no node manifest for scoped_rm".into())
}

// The launcher still decides allow, held or forbidden from the live ledger.
fn scoped_target(command: &str) -> Result<&str, String> {
    let target = command
        .strip_prefix(SCOPED_PREFIX)
        .and_then(|path| path.strip_prefix('/'))
        .ok_or("invalid scoped_rm invocation")?;
    for part in target.split('/') {
        if part.trim_matches('.').is_empty()
            || !part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
        {
            return Err("invalid scoped_rm path".into());
        }
    }
    Ok(target)
}

#[test]
fn scoped_target_requires_one_literal_absolute_path() {
    assert_eq!(
        scoped_target(&format!("{SCOPED_PREFIX}/one/.two")),
        Ok("one/.two")
    );
    for path in [
        "relative", "/", "/a/../b", "/a//b", "/a /b", "/a;id", "/a$HOME", "/a\n",
    ] {
        assert!(scoped_target(&format!("{SCOPED_PREFIX}{path}")).is_err());
    }
    assert!(scoped_target(&format!("sh {SCOPED_PREFIX}/one")).is_err());
}

#[test]
fn scoped_rm_is_judged_from_the_folder_agy_runs_hooks_in() {
    let ws = Path::new("/ws");
    assert!(runs_from_workspace(ws, None, ws));
    assert!(runs_from_workspace(Path::new("/ws/.agents"), Some("/ws"), ws));
    assert!(!runs_from_workspace(Path::new("/ws/.agents"), Some("/ws/output"), ws));
    assert!(!runs_from_workspace(Path::new("/ws/.agents"), None, ws));
    assert!(!runs_from_workspace(Path::new("/elsewhere"), Some("/ws"), ws));
}

#[test]
fn scoped_rm_accepts_either_topology_and_no_unknown_role() {
    let ws = std::env::temp_dir().join(format!("agy_role_{}", std::process::id()));
    let put = |topology: &str, text: &str| {
        std::fs::create_dir_all(ws.join("output").join(topology)).unwrap();
        std::fs::write(ws.join(format!("output/{topology}/manifest.yaml")), text).unwrap();
    };
    let _ = std::fs::remove_dir_all(&ws);
    assert!(known_node_role(&ws).is_err());
    put("multi", "self_role: main\ntopology: multi\n");
    assert_eq!(known_node_role(&ws), Ok(()));
    put("single", "self_role: other\ntopology: single\n");
    assert!(known_node_role(&ws).is_err());
    std::fs::remove_dir_all(&ws).ok();
}
