//! Contract checks of `node_identity.sh` (the launcher of `bb_host identity`): who the node of a repository is, observed
//! as the exit status and the output of the launcher itself. They replace the shell's own `--self-test`.
//!
//! Each case builds a scratch repository holding only `output/<topology>/manifest.yaml` files; nothing reads the clock,
//! the network, a GPU or sudo. Scratch names are the process id and a counter.
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn scratch() -> Scratch {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let p = loop {
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!("tn-nodeid-{}-{n}", std::process::id()));
        match std::fs::create_dir(&p) {
            Ok(()) => break p,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => panic!("cannot create {}: {e}", p.display()),
        }
    };
    Scratch(std::fs::canonicalize(&p).unwrap())
}

fn manifest(repo: &Scratch, topology: &str, body: &str) {
    let dir = repo.0.join("output").join(topology);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("manifest.yaml"), body).unwrap();
}

/// A launcher (relative to the skill's `scripts/`) where this checkout holds it: the blackbox and host-safety launchers sit
/// under their source on the main and under the sub install placement on a sub (`role_contract::repo_input::placed`).
fn launcher_path(launcher: &str) -> PathBuf {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..");
    role_contract::repo_input::placed(&repo, &format!(".claude/skills/terraforming_node/scripts/{launcher}"))
        .unwrap_or_else(|| panic!("{launcher}: not in this checkout"))
}

fn launcher() -> PathBuf {
    launcher_path("node_blackbox/node_identity.sh")
}

/// `node_identity.sh --resolve --repo <repo> <extra…>`, through the launcher and the executable built with this test.
fn resolve(repo: &Scratch, extra: &[&str]) -> Output {
    let bin = Path::new(env!("CARGO_BIN_EXE_bb_host"))
        .parent()
        .unwrap()
        .to_path_buf();
    Command::new("bash")
        .arg(launcher())
        .args(["--resolve", "--repo"])
        .arg(&repo.0)
        .args(extra)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("TERRAFORMING_BIN_DIR", bin)
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

fn answer(o: &Output) -> (i32, String) {
    (
        o.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&o.stdout).trim_end().to_string(),
    )
}

const ROSTER: &str =
    "nodes:\n  - role: main\n    host: 10.0.0.1\n  - role: sub\n    host: 10.0.0.2\n";

#[test]
fn an_empty_repository_is_fail_loud() {
    let r = scratch();
    let o = resolve(&r, &[]);
    assert_eq!(answer(&o), (1, String::new()));
    assert!(String::from_utf8_lossy(&o.stderr).contains("hostname 으로 대체하지 않는다"));
}

#[test]
fn an_explicit_node_id_wins_and_must_fit_the_scheme() {
    let r = scratch();
    assert_eq!(
        answer(&resolve(&r, &["--node-id", "sub2"])),
        (0, "sub2".into())
    );
    assert_eq!(
        answer(&resolve(&r, &["--node-id=sub2"])),
        (0, "sub2".into())
    );
    assert_eq!(answer(&resolve(&r, &["--node-id", "Spark-A73E"])).0, 2);
    assert_eq!(
        answer(&resolve(
            &r,
            &["--node-id", &format!("a{}", "b".repeat(32))]
        ))
        .0,
        2
    );
    manifest(&r, "multi", &format!("self_role: sub\n{ROSTER}"));
    assert_eq!(
        answer(&resolve(&r, &["--node-id", "main"])),
        (0, "main".into()),
        "explicit beats self_role"
    );
}

#[test]
fn the_launcher_reports_usage_errors_and_prints_help() {
    let r = scratch();
    for arg in ["--bogus", "--node-id"] {
        assert_eq!(answer(&resolve(&r, &[arg])), (2, String::new()), "{arg}");
    }
    let o = resolve(&r, &["--help"]);
    assert_eq!(o.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&o.stdout).contains("2 인자 오류"));
}

#[test]
fn the_roster_names_the_main_node_and_self_role_names_a_sub() {
    let r = scratch();
    manifest(&r, "multi", ROSTER);
    assert_eq!(answer(&resolve(&r, &[])), (0, "main".into()));
    manifest(
        &r,
        "multi",
        &format!("self_role: sub   # terraforming 발급\n{ROSTER}"),
    );
    assert_eq!(
        answer(&resolve(&r, &[])),
        (0, "sub".into()),
        "self_role beats the roster's main"
    );
    manifest(&r, "multi", &format!("self_role: \"sub\"\n{ROSTER}"));
    assert_eq!(
        answer(&resolve(&r, &[])),
        (0, "sub".into()),
        "quotes around the slug are accepted"
    );
}

#[test]
fn an_agent_card_is_not_an_identity_authority() {
    let r = scratch();
    manifest(&r, "multi", "nodes:\n  - role: main\n  - role: sub\n");
    std::fs::write(
        r.0.join("Agent_Card.json"),
        "{\"node_identity\": {\"role\": \"sub\"}}",
    )
    .unwrap();
    assert_eq!(answer(&resolve(&r, &[])), (0, "main".into()));
}

#[test]
fn a_contract_violation_is_fail_loud_not_guessed() {
    let r = scratch();
    manifest(&r, "multi", "self_role: \"SUB!\"\nnodes:\n  - role: main\n");
    assert_eq!(
        answer(&resolve(&r, &[])).0,
        1,
        "self_role outside the slug scheme"
    );

    manifest(&r, "multi", "self_role: sub\nnodes:\n  - role: main\n");
    manifest(&r, "single", "self_role: main\nnodes:\n  - role: main\n");
    let o = resolve(&r, &[]);
    assert_eq!(answer(&o).0, 1, "manifests disagree on self_role");
    assert!(String::from_utf8_lossy(&o.stderr).contains("불일치"));
    std::fs::remove_dir_all(r.0.join("output/single")).unwrap();

    manifest(&r, "multi", "nodes:\n  - role: main\n  - role: main\n");
    let o = resolve(&r, &[]);
    assert_eq!(answer(&o).0, 1, "two `role: main` entries");
    assert!(String::from_utf8_lossy(&o.stderr).contains("2개다"));
}

#[test]
fn the_launcher_self_test_passes_through_the_executable() {
    let bin = Path::new(env!("CARGO_BIN_EXE_bb_host"))
        .parent()
        .unwrap()
        .to_path_buf();
    let o = Command::new("bash")
        .arg(launcher())
        .arg("--self-test")
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("TERRAFORMING_BIN_DIR", bin)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(answer(&o).0, 0);
    assert!(String::from_utf8_lossy(&o.stdout).contains("--self-test PASS"));
}

#[test]
fn a_missing_executable_is_an_explicit_error_not_a_silent_start() {
    let r = scratch();
    let o = Command::new("bash")
        .arg(launcher())
        .args(["--resolve", "--repo"])
        .arg(&r.0)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("TERRAFORMING_BIN_DIR", r.0.join("no-such-dir"))
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(answer(&o).0, 127);
    assert!(String::from_utf8_lossy(&o.stderr).contains("Rust 실행파일이 없다"));
}
