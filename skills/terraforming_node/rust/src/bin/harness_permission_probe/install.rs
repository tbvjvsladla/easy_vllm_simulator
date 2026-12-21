//! Human installation of the node-local permission staging, after official delivery.
use agent_runtime_support::{
    serde_json::{self, Value},
    yaml,
};
use role_contract::native_install::{fail, require};
use role_contract::repo_input::RepoInput;
use std::{
    env, fs,
    io::{self, IsTerminal, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
use terraforming_runtime::permission_drift::{check, SPACE_GATE_BIN};

const HELP: &str = "harness_permission_probe --install-permissions [--apply [--authenticated]]
Run from the project root as the node user after manifest assembly and offline build.
Preview first. Review Claude, Codex and agy staging. Type APPLY in your terminal to install.
Only a changed sub managed policy requires sudo. On failure or expiry preview again.
Preserve local edits for manual review. Start fresh sessions and repeat discovery and permission canaries.
Optional L1 after Flag only: sudo -v once, then sudo -n bash <dir>/install_node_blackbox.sh --level=L1 --manifest output/<topology>/manifest.yaml
Review dry-run before repeating with --apply, then bash <dir>/verify_node_blackbox.sh --check.
Main dir skills/terraforming_node/scripts/node_blackbox, sub dir runtime/node_blackbox.";
const GATE: &str = "skills/terraforming_node/scripts/space_gate.sh";
const MANAGED: &str = "/etc/claude-code/managed-settings.json";
const LEGACY_HOOK: &str = "/etc/claude-code/hooks/guard-settings.sh";
const LEDGER: &str = "skills/terraforming_node/rust-main/target/release/space_ledger";

fn uid() -> u32 {
    // SAFETY: geteuid has no arguments or preconditions.
    unsafe { libc::geteuid() }
}

// Group-writable checkouts are common on Ubuntu. Accept only the user's private group.
fn private_group(gid: u32) -> io::Result<bool> {
    let field = |line: &str, n| line.split(':').nth(n).and_then(|s| s.parse::<u32>().ok());
    let groups = fs::read_to_string("/etc/group")?;
    let users = fs::read_to_string("/etc/passwd")?;
    let user = users
        .lines()
        .find(|l| field(l, 2) == Some(uid()))
        .and_then(|l| l.split(':').next())
        .ok_or_else(|| fail("missing user"))?;
    Ok(groups.lines().any(|l| {
        field(l, 2) == Some(gid)
            && l.split(':')
                .nth(3)
                .is_some_and(|members| members.is_empty() || members == user)
    }) && users
        .lines()
        .filter(|l| field(l, 3) == Some(gid))
        .all(|l| field(l, 2) == Some(uid())))
}

fn inspect(path: &Path, owner: u32) -> io::Result<Option<fs::Metadata>> {
    let mut parts: Vec<_> = path.ancestors().collect();
    while let Some(p) = parts.pop() {
        let meta = match fs::symlink_metadata(p) {
            Ok(m) => m,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(fail(format!("{}: {e}", p.display()))),
        };
        let leaf = p == path;
        require(
            (meta.uid() == owner || (!leaf && meta.uid() == 0))
                && meta.mode() & 0o7002 == 0
                && (meta.mode() & 0o020 == 0
                    || (owner != 0 && meta.uid() == owner && private_group(meta.gid())?))
                && if leaf {
                    meta.is_file()
                        && (meta.nlink() == 1
                            || path.ends_with(SPACE_GATE_BIN)
                            || path.ends_with(LEDGER))
                } else {
                    meta.is_dir()
                },
            format!("unsafe path, owner, mode or link: {}", p.display()),
        )?;
        if leaf {
            return Ok(Some(meta));
        }
    }
    Ok(None)
}

fn read(path: &Path, owner: u32) -> io::Result<Option<Vec<u8>>> {
    inspect(path, owner)?.map(|_| fs::read(path)).transpose()
}

fn required(path: &Path) -> io::Result<Vec<u8>> {
    read(path, uid())?.ok_or_else(|| fail(format!("missing {}", path.display())))
}

fn executable(path: &Path, owner: u32) -> io::Result<()> {
    require(
        inspect(path, owner)?.is_some_and(|m| m.mode() & 0o111 != 0),
        format!(
            "missing executable {} (prepare on this node first)",
            path.display()
        ),
    )
}

fn git(root: &Path, args: &[&str]) -> io::Result<Vec<u8>> {
    let result = Command::new("/usr/bin/git")
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .current_dir(root)
        .args(args)
        .output()?;
    require(result.status.success(), format!("git {} failed", args[0]))?;
    Ok(result.stdout)
}

fn committed(root: &Path, rel: &str) -> io::Result<Vec<u8>> {
    let content = required(&root.join(rel))?;
    require(
        content == git(root, &["show", &format!("HEAD:{rel}")])?,
        format!("not HEAD: {rel}"),
    )?;
    Ok(content)
}

fn topology(root: &Path) -> io::Result<String> {
    let sub = role_contract::checkout::checkout_is_sub(root);
    let role = if sub { "sub" } else { "main" };
    let mut found = Vec::new();
    for t in ["single", "multi"] {
        if let Some(bytes) = read(&root.join(format!("output/{t}/manifest.yaml")), uid())? {
            let doc = yaml::from_str(std::str::from_utf8(&bytes).map_err(fail_text)?)
                .map_err(fail_text)?;
            require(
                doc["self_role"] == role && doc["topology"] == t,
                "manifest role/topology conflict",
            )?;
            found.push(t);
        }
    }
    require(!found.is_empty(), "assemble this node's manifest first")?;
    if !sub {
        require(
            inspect(&root.join("Agent_Card.json"), uid())?.is_none(),
            "unexpected sub card on main",
        )?;
        return Ok("main".into());
    }
    let card: Value = serde_json::from_slice(&committed(root, "Agent_Card.json")?)?;
    let roles: Vec<_> = card["capabilities"]["extensions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|v| v["uri"] == "urn:easy-vllm:ext:node-role:v1")
        .collect();
    require(roles.len() == 1, "expected one node-role extension")?;
    let t = roles[0]["params"]["topology"].as_str().unwrap_or_default();
    require(found.contains(&t), "sub card/manifest topology conflict")?;
    Ok(t.into())
}

fn fail_text(e: impl std::fmt::Display) -> io::Error {
    fail(e.to_string())
}

#[derive(PartialEq)]
struct Entry {
    path: PathBuf,
    source: PathBuf,
    current: Option<Vec<u8>>,
    desired: Vec<u8>,
    receipt: PathBuf,
    record: Vec<u8>,
    previous: Option<Vec<u8>>,
    system: bool,
}

impl Entry {
    fn changed(&self) -> bool {
        self.current.as_ref() != Some(&self.desired)
    }
    fn owner(&self) -> u32 {
        owner(&self.path)
    }
    fn unchanged(&self) -> io::Result<()> {
        require(
            read(&self.path, self.owner())? == self.current
                && required(&self.source)? == self.desired
                && read(&self.receipt, uid())? == self.previous,
            format!("changed during installation: {}", self.path.display()),
        )
    }
}

#[derive(PartialEq)]
struct Plan {
    stage: String,
    entries: Vec<Entry>,
    gate_ok: bool,
}

fn check_source(root: &Path, main: bool) -> io::Result<()> {
    committed(root, GATE)?;
    executable(&root.join(GATE), uid())?;
    executable(&root.join(SPACE_GATE_BIN), uid())?;
    require(
        required(&root.join(SPACE_GATE_BIN))?.starts_with(b"\x7fELF"),
        "build space_gate first",
    )?;
    if main {
        git(
            root,
            &[
                "diff",
                "--cached",
                "--quiet",
                "HEAD",
                "--",
                RepoInput::node_installed(".codex/config.toml").rel,
                RepoInput::node_installed(".codex/rules/main.rules").rel,
            ],
        )?;
        for name in ["agy-settings", "agy-hooks"] {
            committed(
                root,
                &format!("skills/terraforming_node/sub_node/{name}.template.json"),
            )?;
        }
        executable(&root.join(LEDGER), uid())?;
        require(
            Command::new(root.join(LEDGER))
                .current_dir(root)
                .env_clear()
                .env("PATH", "/usr/bin:/bin")
                .arg("--check-main-staging")
                .stdout(Stdio::null())
                .status()?
                .success(),
            "refresh main staging with space_ledger.sh --render-main-staging",
        )?;
    }
    Ok(())
}

fn owner(path: &Path) -> u32 {
    if path == Path::new(MANAGED) {
        0
    } else {
        uid()
    }
}

fn plan(root: &Path, managed: &Path, stage: String, show: bool) -> io::Result<Plan> {
    let main = stage == "main";
    // Never ask the drift reader to follow a link or open a non-regular file.
    let rules = if main { "main.rules" } else { "sub.rules" };
    for (active, source) in [
        (".claude/settings.local.json", "settings.local.json"),
        (
            RepoInput::node_installed(".codex/config.toml").rel,
            "codex/config.toml",
        ),
        (
            &format!(".codex/rules/{rules}"),
            &format!("codex/rules/{rules}"),
        ),
        (
            ".agents/agy-settings.local.json",
            "agy/agy-settings.local.json",
        ),
        (".agents/hooks.json", "agy/hooks.json"),
    ] {
        inspect(&root.join(active), uid())?;
        inspect(
            &root.join(format!("permission_staging/{stage}/{source}")),
            uid(),
        )?;
    }
    inspect(managed, owner(managed))?;
    inspect(
        &root.join(format!("permission_staging/{stage}/managed-settings.json")),
        uid(),
    )?;
    let report = check(root, &stage, managed);
    let mut entries = Vec::new();
    let mut gate_ok = main;
    let mut conflict = false;
    let head = git(root, &["rev-parse", "HEAD"])?;
    let metadata = git(root, &["rev-parse", "--absolute-git-dir"])?;
    let records = Path::new(
        std::str::from_utf8(&metadata)
            .map_err(fail_text)?
            .trim_end(),
    )
    .join("installed-permissions");
    if show {
        println!("permission_staging/{stage} → Claude, Codex, agy");
    }
    for row in report["rows"]
        .as_array()
        .ok_or_else(|| fail("missing drift report"))?
    {
        let active = row["path"].as_str().ok_or_else(|| fail("missing path"))?;
        let system = row["detect_only"] == true;
        if main && system {
            continue;
        }
        let verdict = row["verdict"].as_str().unwrap_or("unknown");
        if active == "space_gate" {
            gate_ok = verdict == "match";
            if show {
                println!("{verdict} space_gate");
            }
            require(
                !matches!(verdict, "no_staging" | "not_built"),
                "invalid space_gate staging or build",
            )?;
            continue;
        }
        let rel = row["staged"]
            .as_str()
            .ok_or_else(|| fail("missing staged path"))?;
        let source = root.join(rel);
        let desired = if main {
            required(&source)?
        } else {
            committed(root, rel)?
        };
        let path = root.join(active);
        let current = read(&path, owner(&path))?;
        let receipt = records.join(rel);
        let previous = read(&receipt, uid())?;
        let record = if main && !active.starts_with(RepoInput::node_installed(".codex/").rel) {
            desired.clone()
        } else {
            head.clone()
        };
        require(
            !desired.is_empty() && verdict != "no_staging",
            format!("invalid {rel}"),
        )?;
        if rel.ends_with(".json") {
            let v: Value = serde_json::from_slice(&desired)?;
            require(
                if rel.ends_with("/hooks.json") {
                    v["space_gate"]["PreToolUse"].is_array()
                } else {
                    v["permissions"]["deny"].is_array()
                },
                format!("invalid {rel}"),
            )?;
        }
        if rel.ends_with(".toml") {
            let config = std::str::from_utf8(&desired).map_err(fail_text)?;
            let profile = if main { "main" } else { "sub" };
            for expected in [
                "default_permissions = \":danger-full-access\"",
                "approval_policy = \"never\"",
                &format!("[permissions.c22-b-{profile}.filesystem]"),
            ] {
                require(
                    config.lines().any(|line| line.trim() == expected),
                    format!("invalid {rel}"),
                )?;
            }
        }
        if rel.ends_with(".rules") {
            let rules = std::str::from_utf8(&desired).map_err(fail_text)?;
            let lines: Vec<_> = rules
                .lines()
                .map(str::trim)
                .filter(|l| !l.starts_with('#') && !l.is_empty())
                .collect();
            require(
                !lines.is_empty()
                    && lines.iter().all(|l| {
                        l.starts_with("prefix_rule(")
                            && l.ends_with(')')
                            && l.contains("decision = ")
                    }),
                format!("invalid {rel}"),
            )?;
        }
        let state = match &current {
            None => "create",
            Some(c) if *c == desired => {
                require(verdict == "match", format!("drift mismatch: {active}"))?;
                "match"
            }
            Some(c) => {
                let old = match &previous {
                    Some(bytes) if !main => {
                        let rev = std::str::from_utf8(bytes).map_err(fail_text)?.trim_end();
                        require(
                            !rev.is_empty() && rev.bytes().all(|b| b.is_ascii_hexdigit()),
                            "invalid install receipt",
                        )?;
                        Some(git(root, &["show", &format!("{rev}:{rel}")])?)
                    }
                    other => other.clone(),
                };
                if old.as_ref() == Some(c)
                    && !(main && active.starts_with(RepoInput::node_installed(".codex/").rel))
                {
                    "update"
                } else {
                    conflict = true;
                    "CONFLICT"
                }
            }
        };
        if show {
            println!("{state} {active} (drift={verdict})");
        }
        entries.push(Entry {
            path,
            source,
            current,
            desired,
            receipt,
            record,
            previous,
            system,
        });
    }
    require(
        entries.len() == if main { 5 } else { 6 },
        "incomplete drift report",
    )?;
    require(
        !conflict,
        "preserve and review local edits before installing",
    )?;
    entries.sort_by_key(|item| !item.system);
    Ok(Plan {
        stage,
        entries,
        gate_ok,
    })
}

fn replace(path: &Path, content: &[u8], before: Option<&[u8]>) -> io::Result<()> {
    let dir = path.parent().ok_or_else(|| fail("missing parent"))?;
    fs::create_dir_all(dir)?;
    let temp = dir.join(format!(".permission-install-{}", std::process::id()));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&temp)?;
    file.write_all(content)?;
    file.sync_all()?;
    require(
        read(path, uid())?.as_deref() == before,
        format!("changed: {}", path.display()),
    )?;
    fs::rename(temp, path)
}

fn install_managed(entry: &Entry) -> io::Result<()> {
    let temp = format!("/etc/claude-code/.managed-{}", std::process::id());
    require(
        inspect(Path::new(&temp), 0)?.is_none(),
        "managed temporary file exists",
    )?;
    let mut child = Command::new("/usr/bin/sudo")
        .args([
            "-n",
            "/usr/bin/install",
            "-m",
            "0644",
            "-o",
            "root",
            "-g",
            "root",
            "/dev/stdin",
            &temp,
        ])
        .stdin(Stdio::piped())
        .spawn()?;
    child
        .stdin
        .take()
        .ok_or_else(|| fail("missing policy pipe"))?
        .write_all(&entry.desired)?;
    require(
        child.wait()?.success() && read(Path::new(&temp), 0)?.as_ref() == Some(&entry.desired),
        "managed staging failed or sudo expired",
    )?;
    entry.unchanged()?;
    require(
        Command::new("/usr/bin/sudo")
            .args(["-n", "/usr/bin/mv", "-T", &temp, MANAGED])
            .status()?
            .success(),
        "managed activation failed or sudo expired",
    )
}

fn apply(
    plan: &Plan,
    authenticate: impl FnOnce() -> io::Result<()>,
    system: impl Fn(&Entry) -> io::Result<()>,
    inspect_again: impl Fn() -> io::Result<Plan>,
) -> io::Result<()> {
    if plan.entries.iter().any(|e| e.system && e.changed()) {
        authenticate()?;
    }
    require(inspect_again()? == *plan, "inputs changed after preview")?;
    for item in &plan.entries {
        item.unchanged()?;
        if item.changed() {
            if item.system {
                system(item)?;
            } else {
                replace(&item.path, &item.desired, item.current.as_deref())?;
            }
            println!("installed {}", item.path.display());
        }
        require(
            read(&item.path, item.owner())?.as_ref() == Some(&item.desired),
            format!("verification failed: {}", item.path.display()),
        )?;
        if item.previous.as_ref() != Some(&item.record) {
            replace(&item.receipt, &item.record, item.previous.as_deref())?;
        }
    }
    let after = inspect_again()?;
    require(
        after.stage == plan.stage && after.gate_ok && after.entries.iter().all(|e| !e.changed()),
        "post-install drift",
    )?;
    println!("Claude, Codex and agy match. Start fresh sessions for discovery and permissions.");
    Ok(())
}

pub fn run(args: &[String]) -> io::Result<()> {
    let (apply_requested, cached) = match args {
        [] => (false, false),
        [flag] if flag == "--help" => {
            println!("{HELP}");
            return Ok(());
        }
        [flag] if flag == "--apply" => (true, false),
        [flag, auth] if flag == "--apply" && auth == "--authenticated" => (true, true),
        _ => return Err(fail(HELP)),
    };
    require(
        uid() != 0 && env::var_os("TERRAFORMING_OWNER_PATH").is_none(),
        "invoke the release executable directly as the node user",
    )?;
    let root = env::current_dir()?;
    require(
        git(&root, &["rev-parse", "--show-toplevel"])?
            == format!("{}\n", root.display()).as_bytes(),
        "run from the project root",
    )?;
    let preview = |show| {
        let stage = topology(&root)?;
        if stage != "main" {
            executable(Path::new(LEGACY_HOOK),0).map_err(|e|fail(format!("{e}. Ask the administrator for the approved guard-settings.sh. See references/install/rust_runtime.md")))?;
        }
        let draft = plan(&root, Path::new(MANAGED), stage, show)?;
        check_source(&root, draft.stage == "main")?;
        Ok::<_, io::Error>(draft)
    };
    let initial = preview(true)?;
    if !apply_requested {
        println!("Preview only. Review staged files before --apply.");
        return Ok(());
    }
    require(
        io::stdin().is_terminal() && io::stdout().is_terminal(),
        "interactive terminal required",
    )?;
    println!("Type APPLY to install these files and record their origin:");
    let mut answer = String::new();
    io::stdin().read_line(&mut answer)?;
    require(answer.trim() == "APPLY", "cancelled")?;
    apply(
        &initial,
        || {
            require(
                Command::new("/usr/bin/sudo")
                    .args(if cached {
                        &["-n", "-v"][..]
                    } else {
                        &["-v"][..]
                    })
                    .status()?
                    .success(),
                "sudo authentication failed",
            )
        },
        install_managed,
        || preview(false),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::Cell, os::unix::fs::symlink};

    fn put(path: &Path, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn commit(root: &Path) {
        git(root, &["add", "."]).unwrap();
        git(
            root,
            &[
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=test@example.invalid",
                "commit",
                "-qm",
                "fixture",
            ],
        )
        .unwrap();
    }

    #[test]
    fn install_resume_and_guard_local_changes() {
        for stage in ["main", "single"] {
            let system = stage == "single";
            let role = if system { "sub" } else { "main" };
            let root = env::current_dir().unwrap().join(format!(
                "target/permission-fixture-{stage}-{}",
                std::process::id()
            ));
            fs::create_dir(&root).unwrap();
            git(&root, &["init", "-q"]).unwrap();
            assert!(topology(&root).is_err());
            let manifest = root.join("output/single/manifest.yaml");
            put(&manifest, &format!("self_role: {role}\ntopology: single\n"));
            let staging = root.join("permission_staging").join(stage);
            let claude = r#"{"permissions":{"deny":["x"]}}"#;
            let hook = r#"{"PreToolUse":[{"hooks":[{"command":"space_gate"}]}]}"#;
            put(&staging.join("settings.local.json"), claude);
            put(&staging.join("agy/agy-settings.local.json"), claude);
            put(
                &staging.join("agy/hooks.json"),
                &format!(r#"{{"space_gate":{hook}}}"#),
            );
            put(&staging.join("codex/config.toml"),&format!("approval_policy = \"never\"\ndefault_permissions = \":danger-full-access\"\n[permissions.c22-b-{role}.filesystem]"));
            put(
                &staging.join(format!("codex/rules/{role}.rules")),
                "prefix_rule(pattern = [\"rm\"], decision = \"forbidden\")",
            );
            put(&root.join(SPACE_GATE_BIN), "\x7fELF");
            let managed = root.join("etc/managed-settings.json");
            if system {
                put(
                    &root.join("Agent_Card.json"),
                    r#"{"capabilities":{"extensions":[{"uri":"urn:easy-vllm:ext:node-role:v1","params":{"topology":"single"}}]}}"#,
                );
                put(
                    &staging.join("managed-settings.json"),
                    &format!(r#"{{"permissions":{{"deny":[]}},"hooks":{hook}}}"#),
                );
            }
            commit(&root);
            let preview = || plan(&root, &managed, topology(&root)?, false);
            let first = preview().unwrap();
            let auth_count = Cell::new(0);
            let auth = || {
                auth_count.set(auth_count.get() + 1);
                Ok(())
            };
            let activate = |e: &Entry| replace(&e.path, &e.desired, e.current.as_deref());
            if system {
                assert!(apply(&first, || Err(fail("expired")), activate, preview).is_err());
                assert!(
                    apply(&first, || Ok(()), |_| Err(fail("install failed")), preview).is_err()
                );
                assert!(!managed.exists());
            }
            let active = root.join(".agents/hooks.json");
            let altered = || {
                put(&active, "local");
                preview()
            };
            assert!(apply(&first, || Ok(()), activate, altered).is_err());
            assert_eq!(fs::read_to_string(&active).unwrap(), "local");
            fs::remove_file(&active).unwrap();
            symlink(&manifest, &active).unwrap();
            assert!(preview().is_err());
            fs::remove_file(&active).unwrap();
            apply(&first, auth, activate, preview).unwrap();
            let inode = fs::metadata(&active).unwrap().ino();
            apply(&preview().unwrap(), auth, activate, preview).unwrap();
            assert_eq!(fs::metadata(&active).unwrap().ino(), inode);
            fs::remove_file(&active).unwrap();
            apply(&preview().unwrap(), auth, activate, preview).unwrap();
            assert_eq!(auth_count.get(), i32::from(system));
            let policy = staging.join("settings.local.json");
            put(&policy, "invalid");
            assert!(preview().is_err());
            put(&policy, r#"{"permissions":{"deny":["y"]}}"#);
            if system {
                commit(&root);
            }
            apply(&preview().unwrap(), auth, activate, preview).unwrap();
            assert_eq!(
                required(&root.join(".claude/settings.local.json")).unwrap(),
                required(&policy).unwrap()
            );
            put(&manifest, "self_role: other\ntopology: single\n");
            assert!(preview().is_err());
            println!(
                "fixture {role} fresh/retry/partial/update/conflict/link/invalid PASS mock_auth={}",
                auth_count.get()
            );
            fs::remove_dir_all(root).unwrap();
        }
    }
}
