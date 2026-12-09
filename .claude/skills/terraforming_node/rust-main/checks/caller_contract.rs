//! What the shell scripts and the other packages read from the terraforming bins (evs-rust-261122 c3-contract-retire):
//! exit codes, the stdout records they parse, the files they write. The bins run through their launchers or as the
//! installed units run them, in scratch directories, with a `PATH` that holds only the tools a check lists (no docker,
//! no systemctl, no network, no GPU).
//!
//! This file holds the main-only programs; the node programs are checked by `../rust/checks/caller_contract.rs`
//! (plan_26120905 X3).

use agent_runtime_support::serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use terraforming_main::pyhelp::load_wire;

/// `.claude/skills/terraforming_node` (this crate is its `rust/`).
fn skill() -> PathBuf {
    std::fs::canonicalize(Path::new(env!("CARGO_MANIFEST_DIR")).join("..")).unwrap()
}

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        if let Err(e) = std::fs::remove_dir_all(&self.0) {
            if e.kind() != std::io::ErrorKind::NotFound && !std::thread::panicking() {
                panic!("removing {:?}: {e}", self.0);
            }
        }
    }
}

fn scratch(tag: &str) -> Scratch {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let p = loop {
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!("tn-caller-{tag}-{}-{n}", std::process::id()));
        match std::fs::create_dir(&p) {
            Ok(()) => break p,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => panic!("cannot create {}: {e}", p.display()),
        }
    };
    Scratch(std::fs::canonicalize(&p).unwrap())
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

fn write(path: &Path, body: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, body).unwrap();
}

fn json(body: &str) -> Value {
    load_wire(body).unwrap_or_else(|e| panic!("not JSON ({e:?}): {body}"))
}

fn field<'a>(v: &'a Value, key: &str) -> &'a Value {
    match v {
        Value::Object(d) => d
            .get(key)
            .unwrap_or_else(|| panic!("key {key:?} missing in {v:?}")),
        other => panic!("not an object: {other:?}"),
    }
}

fn bin_dir() -> PathBuf {
    Path::new(env!("CARGO_BIN_EXE_relay"))
        .parent()
        .unwrap()
        .to_path_buf()
}


/// `library_access --revoke --approved-by WHO --node ID --topology T` (SKILL.md §2.7.8; wiki-desk `accessor.rs` and
/// `gateway.rs` read the result): drops the authorized_keys line that ends with `wiki-desk-gateway:<id>` (other lines
/// stay), rewrites the manifest's `library` block after the rest of the manifest (two-space keys, JSON-string paths,
/// `access_points.<id>`), prints `{"mode": "revoke", "node_id", "approved_by"}`. Without `--approved-by` it is exit 3 and
/// changes nothing; without `--topology` exit 2. The tree is a copy of the launcher (the repository is found from it);
/// `HOME` is a scratch directory.
#[test]
fn library_access_revoke_rewrites_the_block_and_the_marked_line() {
    let s = scratch("library");
    let tree = s.0.join("tree");
    let launcher = tree.join(".claude/skills/terraforming_node/scripts/library_access.sh");
    std::fs::create_dir_all(launcher.parent().unwrap()).unwrap();
    std::fs::copy(skill().join("scripts/library_access.sh"), &launcher).unwrap();
    let home = s.0.join("home");
    let keys = home.join(".ssh/authorized_keys");
    let kept_key = "ssh-ed25519 AAAAkeep me@main";
    let other_gateway = r#"command="/w/repo/.claude/skills/wiki-desk/rust/target/release/wiki-desk-gateway --node sub2",restrict ssh-ed25519 AAAAsub2 wiki-desk-gateway:sub2"#;
    let gateway = r#"command="/w/repo/.claude/skills/wiki-desk/rust/target/release/wiki-desk-gateway --node sub",restrict ssh-ed25519 AAAAsub wiki-desk-gateway:sub"#;
    write(&keys, &format!("{kept_key}\n{gateway}\n{other_gateway}\n"));
    let rest = "# manifest fixture\ntopology: single\ngpus_per_node: 1\nnodes:\n  - role: main\n    host: main.invalid\n    ssh_user: u\n    work_dir: /w/repo\n  - role: sub\n    host: sub.invalid\n    ssh_user: u\n    work_dir: /w/sub\n    node_id: sub\n";
    let block = "library:\n  transport: local\n  wiki_dir: __llm-wiki\n  repo_root: \"/w/repo\"\n  access_points:\n    sub:\n      identity_file: \"/h/.ssh/k\"\n      known_hosts: \"/h/.ssh/kh\"\n    sub2:\n      identity_file: \"/h/.ssh/k2\"\n      known_hosts: \"/h/.ssh/kh2\"\n";
    let manifest = tree.join("output/single/manifest.yaml");
    write(
        &manifest,
        &format!("{rest}{block}terraforming:\n  complete: true\n"),
    );
    let la = |args: &[&str]| {
        Command::new("bash")
            .arg(&launcher)
            .args(args)
            .env("TERRAFORMING_BIN_DIR", bin_dir())
            .env_remove("TERRAFORMING_OWNER_PATH")
            .env("HOME", &home)
            .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
            .current_dir(&s.0)
            .stdin(Stdio::null())
            .output()
            .unwrap()
    };
    let state = || {
        (
            std::fs::read_to_string(&manifest).unwrap(),
            std::fs::read_to_string(&keys).unwrap(),
        )
    };
    let before = state();
    let out = la(&["--revoke", "--node", "sub", "--topology", "single"]);
    assert_eq!(
        out.status.code(),
        Some(3),
        "no approval: {}{}",
        text(&out.stdout),
        text(&out.stderr)
    );
    assert_eq!(state(), before);
    assert_eq!(
        la(&["--revoke", "--node", "sub"]).status.code(),
        Some(2),
        "no --topology"
    );
    let out = la(&[
        "--revoke",
        "--approved-by",
        "reviewer",
        "--node",
        "sub",
        "--topology",
        "single",
    ]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}{}",
        text(&out.stdout),
        text(&out.stderr)
    );
    let doc = json(&text(&out.stdout));
    assert_eq!(field(&doc, "mode"), &Value::from("revoke"));
    assert_eq!(field(&doc, "node_id"), &Value::from("sub"));
    assert_eq!(field(&doc, "approved_by"), &Value::from("reviewer"));
    assert_eq!(
        std::fs::read_to_string(&keys).unwrap(),
        format!("{kept_key}\n{other_gateway}\n")
    );
    let after = std::fs::read_to_string(&manifest).unwrap();
    let lines: Vec<&str> = after.lines().collect();
    let at = lines
        .iter()
        .position(|l| l.starts_with("library:"))
        .unwrap_or_else(|| panic!("{after}"));
    let outside: Vec<&str> = lines[..at]
        .iter()
        .copied()
        .filter(|l| !l.is_empty())
        .collect();
    let mut want_outside: Vec<&str> = rest.lines().collect();
    want_outside.extend(["terraforming:", "  complete: true"]);
    assert_eq!(
        outside, want_outside,
        "the rest of the manifest stays, before the block"
    );
    assert_eq!(
        &lines[at + 1..],
        [
            "  transport: local",
            "  wiki_dir: __llm-wiki",
            "  repo_root: \"/w/repo\"",
            "  access_points:",
            "    sub2:",
            "      identity_file: \"/h/.ssh/k2\"",
            "      known_hosts: \"/h/.ssh/kh2\""
        ],
        "{after}"
    );
}

/// The launchers (relative to `scripts/`); each starts `$TERRAFORMING_BIN_DIR/<file stem>`. The shells, hooks and the
/// policy-distribution loop start the bins only through these.
const LAUNCHERS: [&str; 14] = [
    "agent_card_contract.sh",
    "agent_control.sh",
    "audit_session_ssh.sh",
    "bootstrap_canary.sh",
    "library_access.sh",
    "relay.sh",
    "render_sub_env.sh",
    "selftest_bootstrap_permissions.sh",
    "selftest_campaign_lifecycle.sh",
    "selftest_claude_native_events.sh",
    "selftest_harness_switch.sh",
    "selftest_sub_hint_write_scopes.sh",
    "staleness_gate.sh",
    "node_blackbox/publish_install_request.sh",
];

/// A `TERRAFORMING_BIN_DIR` without the launcher's executable is exit 2 with nothing on stdout: the callers read an empty
/// stdout as "no answer" and exit 127 as "the tool is not installed".
#[test]
fn launchers_refuse_an_absent_bin_with_exit_127_and_nothing_on_stdout() {
    let s = scratch("absent-bin");
    let empty = s.0.join("empty");
    std::fs::create_dir_all(&empty).unwrap();
    for launcher in LAUNCHERS {
        let path = skill().join("scripts").join(launcher);
        assert!(path.is_file(), "{launcher}");
        let out = Command::new("bash")
            .arg(&path)
            .arg("--help")
            .env("TERRAFORMING_BIN_DIR", &empty)
            .env_remove("TERRAFORMING_OWNER_PATH")
            .current_dir(&s.0)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert_eq!(
            out.status.code(),
            Some(127),
            "{launcher}: {}",
            text(&out.stderr)
        );
        assert_eq!(text(&out.stdout), "", "{launcher}");
    }
}

/// The repository root (`.claude/skills/terraforming_node` → three levels up).
fn root() -> PathBuf {
    skill().join("../../..").canonicalize().unwrap()
}

/// A usage error of the parsers: exit 2 with a usage block on stderr.
fn usage_error(out: &Output) -> bool {
    out.status.code() == Some(2) && text(&out.stderr).to_ascii_lowercase().contains("usage")
}

/// The options other tools pass that no other check runs are taken by the parser: adversarial-benchmark `campaign_write`
/// prints `relay.sh --campaign-control reslice --campaign-id <c> --node <n>` for the agent, and sync_to_sub.sh runs
/// `render_sub_env.sh --topology <t> --tracked-list <f> [--hint-write-scopes <f>]`. Each line is not a usage error (a domain
/// answer passes: relay asks for `--context-id`, render_sub_env finds no manifest), while the same line with one of its
/// options renamed is one, with nothing on stdout. relay runs in a tree of copies; the render answers before it reads
/// anything of the checkout when the options parse, whichever topology the checkout's rules declare.
#[test]
fn consumer_options_are_taken_by_the_parser() {
    let s = scratch("probe");
    let tree = s.0.join("tree");
    for rel in [
        ".claude/skills/terraforming_node/scripts/relay.sh",
        ".claude/skills/terraforming_node/scripts/agent_control.sh",
        ".claude/schemas/agent-control-request.schema.json",
    ] {
        let to = tree.join(rel);
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::copy(root().join(rel), &to).unwrap();
    }
    let relay = tree.join(".claude/skills/terraforming_node/scripts/relay.sh");
    let render = skill().join("scripts/render_sub_env.sh");
    let (absent, list, scopes) = (
        s.0.join("absent.yaml"),
        s.0.join("tracked.list"),
        s.0.join("scopes.json"),
    );
    write(&list, "CLAUDE.md\n");
    write(&scopes, "{}\n");
    let run = |launcher: &Path, args: &[&str]| {
        Command::new("bash")
            .arg(launcher)
            .args(args)
            .env("TERRAFORMING_BIN_DIR", bin_dir())
            .env_remove("TERRAFORMING_OWNER_PATH")
            .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
            .current_dir(&s.0)
            .stdin(Stdio::null())
            .output()
            .unwrap()
    };
    let probes: [(&Path, Vec<&str>, &[&str]); 2] = [
        (
            &relay,
            vec![
                "--campaign-control",
                "reslice",
                "--campaign-id",
                "c1",
                "--node",
                "sub",
            ],
            &["--campaign-control", "--campaign-id", "--node"],
        ),
        (
            &render,
            vec![
                "--topology",
                "single",
                "--manifest",
                absent.to_str().unwrap(),
                "--tracked-list",
                list.to_str().unwrap(),
                "--hint-write-scopes",
                scopes.to_str().unwrap(),
            ],
            &["--tracked-list", "--hint-write-scopes"],
        ),
    ];
    for (launcher, line, words) in probes {
        let out = run(launcher, &line);
        assert!(
            !usage_error(&out),
            "{line:?} is a usage error:\n{}",
            text(&out.stderr)
        );
        for word in words {
            let mut control = line.clone();
            let at = control.iter().position(|w| w == word).unwrap();
            control[at] = "--contract-no-such-option";
            let out = run(launcher, &control);
            assert!(
                usage_error(&out),
                "{control:?}: an unknown option must be a usage error: {:?}\n{}",
                out.status,
                text(&out.stderr)
            );
            assert_eq!(text(&out.stdout), "", "{control:?}");
        }
    }
}
