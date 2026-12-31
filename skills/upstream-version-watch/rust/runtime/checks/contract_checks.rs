//! Contract checks of the upstream-runtime bins (plan 26111805 「보존 계약」, cell c21b): what their consumers read
//! (the sub-delivered crate: the main-only programs and the checks of what sync_to_sub.sh delivers are in
//! `../runtime-main/checks/contract_checks.rs`, plan_26120905 X3)
//! (runtime-support/contract/consumers.tsv L1·L2 rows of this crate) —
//! - every consumer starts a bin through its launcher (`scripts/*.sh`, `terraforming_node/scripts/node_role_contract.sh`);
//!   the launchers honour `EASY_VLLM_UPSTREAM_RUNTIME_ROOT` (sync_to_sub.sh, sync_branches.sh) and refuse an absent
//!   executable with exit 2; the documents and consumers name subcommands and long options;
//! - policy-distribution `checks.rs`: the `--help` loop and the self-tests need exit 0; smoke_clone.sh greps
//!   `render_dockerfile.sh --self-test`;
//! - sync_branches.sh·sync_to_sub.sh·multinode_serve_smoke.sh·single_serve_down.sh·container_inventory.sh: the
//!   `inline_json` lines (TAB fields, one word, integers, gate-shaped JSON, the inventory and serve-proof JSON);
//! - multinode_serve_smoke.sh·single_serve_up.sh·run_bench.sh: `budget_preflight --json` keys read by `sed`, exit 4,
//!   `--render`, `--floor-mib --bench-budget-mib`;
//! - terraforming `bootstrap_canary.rs`·sync_to_sub.sh: `node_role_contract evaluate --field --format value|json`;
//! - policy-predicates `claims_owner.rs`·`claims_tf.rs`, hint-publisher `a1.rs`·`a2.rs`, sync_to_sub.sh:
//!   `render_dockerfile` envfiles (KEY=VALUE lines), `--env-tier` JSON, the Flag gate exit 4, `--out` files;
//! - hint-publisher `a2.rs`·`a3/collect.rs`, policy-predicates `claims_owner.rs`, multinode_serve_smoke.sh:
//!   `slave_forward prefix|json`, `forwards[]`, `sub_recipe`, `[slave-forward] FAIL(<code>):` on stderr;
//! - policy-predicates `claims_text.rs`·`runtime_patch.rs`, sync_to_sub.sh: `validate_runtime_patch stamp|verify`;
//! - S1·S1.5 and the readers of `resolved.json` (hint-publisher `e1.rs`·`e3.rs`, recipe `cleanup_docker.rs`,
//!   `render_template.rs`): `judge_version_delta --write-resolved` keeps the keys it does not own and moves hand-written
//!   `upstream_delta_*` blocks aside; the `upstream_delta` and `resolve_build_track` fragment keys;
//! - text arguments that are not UTF-8: exit 2 where base refuses them (closed choices); the consumers' options no other
//!   check runs are probed against a renamed control.
//!
//! The bins run for real in scratch directories and throwaway local git repositories (a "remote" is a bare repository
//! on disk). Values (L2) and exit codes, option names, line shapes and codes (L1) are fixed; message texts are not (L3).
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use json::Json;

/// `skills/upstream-version-watch` (this crate is its `rust/runtime/`).
fn skill() -> PathBuf {
    std::fs::canonicalize(Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")).unwrap()
}

/// The repository root (`skills/upstream-version-watch` → three levels up).
fn root() -> PathBuf {
    skill().join("../..").canonicalize().unwrap()
}

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn scratch(tag: &str) -> Scratch {
    let n = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let p = std::env::temp_dir().join(format!(
        "upstream-contract-{tag}-{}-{n}",
        std::process::id()
    ));
    std::fs::create_dir_all(&p).unwrap();
    Scratch(std::fs::canonicalize(&p).unwrap())
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

fn write(path: &Path, body: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, body).unwrap();
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args([
            "-c",
            "user.email=contract@example.invalid",
            "-c",
            "user.name=contract",
            "-c",
            "commit.gpgSign=false",
        ])
        .arg("-C")
        .arg(dir)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {}", text(&out.stderr));
    text(&out.stdout)
}

/// The launchers (repository-relative) and the bin each one starts (`target/release/<bin>` of the runtime root).
const LAUNCHERS: [(&str, &str); 17] = [
    (
        "skills/upstream-version-watch/scripts/budget_preflight.sh",
        "budget_preflight",
    ),
    (
        "skills/upstream-version-watch/scripts/check_smoke_model.sh",
        "check_smoke_model",
    ),
    (
        "skills/upstream-version-watch/scripts/check_spec_layout.sh",
        "check_spec_layout",
    ),
    (
        "skills/upstream-version-watch/scripts/classify_failure.sh",
        "classify_failure",
    ),
    (
        "skills/upstream-version-watch/scripts/inline_json.sh",
        "inline_json",
    ),
    (
        "skills/upstream-version-watch/scripts/judge_version_delta.sh",
        "judge_version_delta",
    ),
    (
        "skills/upstream-version-watch/scripts/regen_build_patches_src.sh",
        "regen_build_patches_src",
    ),
    (
        "skills/upstream-version-watch/scripts/regen_requirements.sh",
        "regen_requirements",
    ),
    (
        "skills/upstream-version-watch/scripts/render_dockerfile.sh",
        "render_dockerfile",
    ),
    (
        "skills/upstream-version-watch/scripts/render_native_triplet.sh",
        "render_native_triplet",
    ),
    (
        "skills/upstream-version-watch/scripts/resolve_build_track.sh",
        "resolve_build_track",
    ),
    (
        "skills/upstream-version-watch/scripts/resolve_ngc_tag.sh",
        "resolve_ngc_tag",
    ),
    (
        "skills/upstream-version-watch/scripts/resolve_torch_pin.sh",
        "resolve_torch_pin",
    ),
    (
        "skills/upstream-version-watch/scripts/resolve_wheel.sh",
        "resolve_wheel",
    ),
    (
        "skills/upstream-version-watch/scripts/slave_forward.sh",
        "slave_forward",
    ),
    (
        "skills/upstream-version-watch/scripts/validate_runtime_patch.sh",
        "validate_runtime_patch",
    ),
    (
        "skills/terraforming_node/scripts/node_role_contract.sh",
        "node_role_contract",
    ),
];

/// This build's executable of a launcher's bin.
fn exe(bin: &str) -> &'static str {
    match bin {
        "budget_preflight" => env!("CARGO_BIN_EXE_budget_preflight"),
        "check_smoke_model" => env!("CARGO_BIN_EXE_check_smoke_model"),
        "check_spec_layout" => env!("CARGO_BIN_EXE_check_spec_layout"),
        "classify_failure" => env!("CARGO_BIN_EXE_classify_failure"),
        "inline_json" => env!("CARGO_BIN_EXE_inline_json"),
        "judge_version_delta" => env!("CARGO_BIN_EXE_judge_version_delta"),
        "native_wheelhouse" => env!("CARGO_BIN_EXE_native_wheelhouse"),
        "regen_build_patches_src" => env!("CARGO_BIN_EXE_regen_build_patches_src"),
        "regen_requirements" => env!("CARGO_BIN_EXE_regen_requirements"),
        "render_dockerfile" => env!("CARGO_BIN_EXE_render_dockerfile"),
        "render_native_triplet" => env!("CARGO_BIN_EXE_render_native_triplet"),
        "resolve_build_track" => env!("CARGO_BIN_EXE_resolve_build_track"),
        "resolve_ngc_tag" => env!("CARGO_BIN_EXE_resolve_ngc_tag"),
        "resolve_torch_pin" => env!("CARGO_BIN_EXE_resolve_torch_pin"),
        "resolve_wheel" => env!("CARGO_BIN_EXE_resolve_wheel"),
        "slave_forward" => env!("CARGO_BIN_EXE_slave_forward"),
        "validate_runtime_patch" => env!("CARGO_BIN_EXE_validate_runtime_patch"),
        "node_role_contract" => env!("CARGO_BIN_EXE_node_role_contract"),
        other => panic!("no bin {other}"),
    }
}

/// A runtime root (`EASY_VLLM_UPSTREAM_RUNTIME_ROOT`) whose `target/release/<bin>` are this build's executables.
fn runtime_root(s: &Scratch) -> PathBuf {
    let rt = s.0.join("runtime");
    let rel = rt.join("target/release");
    std::fs::create_dir_all(&rel).unwrap();
    for (_, bin) in LAUNCHERS {
        std::os::unix::fs::symlink(exe(bin), rel.join(bin)).unwrap();
    }
    rt
}

/// `bash <launcher> <args>` with the runtime root override and the given stdin.
fn launch_in(rt: &Path, cwd: &Path, launcher: &str, args: &[&str], stdin: Option<&str>) -> Output {
    use std::io::Write;
    let mut c = Command::new("bash");
    c.arg(root().join(launcher))
        .args(args)
        .env("EASY_VLLM_UPSTREAM_RUNTIME_ROOT", rt)
        .current_dir(cwd);
    c.stdin(if stdin.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    })
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    let mut child = c.spawn().unwrap();
    if let Some(input) = stdin {
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
    }
    child.wait_with_output().unwrap()
}

fn launch(rt: &Path, cwd: &Path, launcher: &str, args: &[&str]) -> Output {
    launch_in(rt, cwd, launcher, args, None)
}

fn scripts(name: &str) -> String {
    format!("skills/upstream-version-watch/scripts/{name}")
}

/// An empty `EASY_VLLM_UPSTREAM_RUNTIME_ROOT` is exit 2 and a missing executable is exit 127.
/// Both leave stdout empty. A root holding the build starts the binary.
#[test]
fn launchers_and_the_runtime_root_override() {
    let s = scratch("launch");
    let rt = runtime_root(&s);
    let empty_root = s.0.join("empty-root");
    std::fs::create_dir_all(&empty_root).unwrap();
    for (launcher, _) in LAUNCHERS {
        assert!(root().join(launcher).is_file(), "{launcher}");
        for (bad, expected) in [(Path::new(""), 2), (empty_root.as_path(), 127)] {
            let out = launch(bad, &s.0, launcher, &["--help"]);
            assert_eq!(
                out.status.code(),
                Some(expected),
                "{launcher} with runtime root {bad:?}"
            );
            assert_eq!(text(&out.stdout), "", "{launcher}");
        }
        if launcher.ends_with("/inline_json.sh") {
            continue; // no help: a subcommand reader
        }
        let out = launch(&rt, &s.0, launcher, &["--help"]);
        assert_eq!(
            out.status.code(),
            Some(0),
            "{launcher} --help: {}",
            text(&out.stderr)
        );
    }
    let out = launch_in(
        &rt,
        &s.0,
        &scripts("inline_json.sh"),
        &["allowed"],
        Some("{\"allowed\": true}"),
    );
    assert_eq!(
        (out.status.code(), text(&out.stdout).as_str()),
        (Some(0), "true\n")
    );
}

/// The subcommands and long options the consumers and the documents name are part of the parser: `--help` (of the
/// launcher, or of the subcommand) is exit 0 and lists them.
#[test]
fn documented_subcommands_and_long_options() {
    let s = scratch("argv");
    let rt = runtime_root(&s);
    let table: [(&str, &[&str], &[&str]); 15] = [
        (
            "budget_preflight.sh",
            &[],
            &[
                "--json",
                "--declared-gmu-yaml",
                "--mem-total-mib",
                "--weights-mib",
                "--kv-mib",
                "--overhead-mib",
                "--render",
                "--floor-mib",
                "--bench-budget-mib",
                "--self-test",
            ],
        ),
        (
            "check_smoke_model.sh",
            &[],
            &["--repo", "--topology", "--emit-gate-params"],
        ),
        ("classify_failure.sh", &[], &["--log"]),
        (
            "judge_version_delta.sh",
            &[],
            &["--check-fixture", "--self-test", "--write-resolved"],
        ),
        (
            "regen_build_patches_src.sh",
            &[],
            &["verify", "bundle", "unbundle", "derive", "--repo"],
        ),
        (
            "regen_requirements.sh",
            &[],
            &["--from-wheel-url", "--use-installed", "--self-test", "-o"],
        ),
        (
            "render_dockerfile.sh",
            &[],
            &[
                "--self-test",
                "--nccl-envfile",
                "--cluster-envfile",
                "--materialize-configs",
                "--materialize-env",
                "--topology",
                "--repo",
                "--template",
                "--canonical-kind",
                "--manifest",
                "--resolved",
                "-o",
                "--out",
                "--allow-unvalidated",
                "--env-tier",
            ],
        ),
        (
            "render_native_triplet.sh",
            &[],
            &["--apply", "--check", "--self-test"],
        ),
        (
            "resolve_build_track.sh",
            &[],
            &["--torch-pin", "--topology", "--sm-arch", "--self-test"],
        ),
        ("resolve_ngc_tag.sh", &[], &["--start", "--arch"]),
        ("resolve_torch_pin.sh", &[], &[]),
        ("resolve_wheel.sh", &[], &["--arch"]),
        (
            "slave_forward.sh",
            &[],
            &["prefix", "json", "default", "non-identity", "--self-test"],
        ),
        (
            "validate_runtime_patch.sh",
            &[],
            &[
                "stamp",
                "verify",
                "--patch",
                "--topology",
                "--config-dir",
                "--env-dir",
                "--resolution",
            ],
        ),
        (
            "../../terraforming_node/scripts/node_role_contract.sh",
            &["evaluate"],
            &["--manifest", "--topology", "--field", "--format"],
        ),
    ];
    for (launcher, sub, options) in table {
        let mut args: Vec<&str> = sub.to_vec();
        args.push("--help");
        let out = launch(&rt, &s.0, &scripts(launcher), &args);
        let help = format!("{}{}", text(&out.stdout), text(&out.stderr));
        assert_eq!(out.status.code(), Some(0), "{launcher} {sub:?}: {help}");
        for o in options {
            assert!(
                help.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
                    .any(|w| w == *o),
                "{launcher} {sub:?} lacks {o}:\n{help}"
            );
        }
    }
    let out = launch(
        &rt,
        &s.0,
        &scripts("budget_preflight.sh"),
        &["--bogus-option"],
    );
    assert_eq!(
        (out.status.code(), text(&out.stdout).as_str()),
        (Some(2), "")
    );
}

/// The check lines of a self-test's merged output: (`[PASS]`/`PASS` and `[SKIP]`/`SKIP` lines, `[FAIL]`/`FAIL` lines). A `[SKIP]` line is a check the self-test names but cannot run in this
/// checkout (its caller is absent there), so it counts toward the base the way a passed one does.
fn check_lines(out: &str) -> (usize, usize) {
    let starts = |l: &str, word: &str| {
        l.starts_with(&format!("[{word}]")) || l.starts_with(&format!("{word} "))
    };
    let lines: Vec<&str> = out.lines().map(str::trim_start).collect();
    (
        lines.iter().filter(|l| starts(l, "PASS") || starts(l, "SKIP")).count(),
        lines.iter().filter(|l| starts(l, "FAIL")).count(),
    )
}

/// policy-distribution runs these self-tests through the launchers and needs exit 0; smoke_clone.sh also greps the
/// merged output of `render_dockerfile.sh --self-test` for `self-test OK|render` (case-insensitive). A self-test that
/// prints one line per check keeps at least the checks it has at base (the second column; 0 = it prints no check lines)
/// and prints no failed check — a shrunken self-test still exits 0, so its exit code alone would not show it.
#[test]
fn consumer_self_tests_pass() {
    let s = scratch("selftest");
    let rt = runtime_root(&s);
    for (launcher, min_checks) in [
        (scripts("budget_preflight.sh"), 47),
        (scripts("render_dockerfile.sh"), 0),
        (scripts("slave_forward.sh"), 0),
        (
            "skills/terraforming_node/scripts/node_role_contract.sh".to_string(),
            33,
        ),
    ] {
        let out = launch(&rt, &s.0, &launcher, &["--self-test"]);
        let merged = format!("{}{}", text(&out.stdout), text(&out.stderr));
        assert_eq!(
            out.status.code(),
            Some(0),
            "{launcher} --self-test:\n{merged}"
        );
        let (passed, failed) = check_lines(&merged);
        assert!(passed >= min_checks && failed == 0, "{launcher} --self-test: {passed} passed or skipped (base {min_checks}), {failed} failed:\n{merged}");
        if launcher.ends_with("render_dockerfile.sh") {
            let low = merged.to_lowercase();
            assert!(
                low.contains("self-test ok") || low.contains("render"),
                "{merged}"
            );
        }
    }
}

/// `inline_json`, the readers the entry-point shells run (sync_branches.sh 313-326, sync_to_sub.sh 121,
/// multinode_serve_smoke.sh 67·338·1118·1131·1179, single_serve_down.sh 179, container_inventory.sh 43): their stdout lines
/// and the attestation and serve-proof files.
#[test]
fn inline_json_lines_for_the_shell_consumers() {
    let s = scratch("inline");
    let rt = runtime_root(&s);
    let ij = |args: &[&str], stdin: Option<&str>| {
        let out = launch_in(&rt, &s.0, &scripts("inline_json.sh"), args, stdin);
        (out.status.code(), text(&out.stdout))
    };
    // allowed: `true` only for a gate JSON whose allowed is true
    assert_eq!(
        ij(
            &["allowed"],
            Some(r#"{"allowed": true, "reason_codes": []}"#)
        ),
        (Some(0), "true\n".into())
    );
    assert_eq!(
        ij(&["allowed"], Some(r#"{"allowed": false}"#)),
        (Some(0), "false\n".into())
    );
    assert_eq!(
        ij(&["allowed"], Some("not json")),
        (Some(0), "false\n".into())
    );
    // gate-unreadable-*: a gate-shaped deny JSON with the unreadable reason code
    for (args, code, mode) in [
        (
            &["gate-unreadable-branches", "promotion", "m.yaml", "3"][..],
            "SYNC_BRANCHES_GATE_OUTPUT_UNREADABLE",
            Json::Str("promotion".into()),
        ),
        (
            &["gate-unreadable-sub"],
            "SYNC_TO_SUB_GATE_OUTPUT_UNREADABLE",
            Json::Null,
        ),
    ] {
        let (rc, out) = ij(args, None);
        assert_eq!(rc, Some(0), "{args:?}");
        let doc = Json::parse(&out).unwrap();
        assert_eq!(doc.at("allowed"), &Json::Bool(false));
        assert_eq!(doc.at("exit_code"), &Json::Num("2".into()));
        assert_eq!(doc.at("reason_codes").strs(), [code]);
        assert_eq!(doc.at("mode"), &mode);
        assert_eq!(doc.at("action").kind(), "string");
    }
    // divergence-summary: status, basis, base (12 chars), sync_point.status, absorbed count
    let d = r#"{"status": "clean", "basis": "ledger", "base": "0123456789abcdef", "sync_point": {"status": "ok"}, "absorbed": ["a", "b"]}"#;
    assert_eq!(
        ij(&["divergence-summary"], Some(d)),
        (Some(0), "clean\tledger\t0123456789ab\tok\t2\n".into())
    );
    let (_, line) = ij(&["divergence-summary"], Some("{}"));
    assert_eq!(
        line.trim_end_matches('\n').split('\t').count(),
        5,
        "{line:?}"
    );
    // parity-summary: `verdict\ttopology\tcodes\tlegs(checked/4)` then one reason per line
    let p = r#"{"verdict": "FAIL", "topology": "single", "reason_codes": ["EXPECT_MISMATCH"], "legs_judged": ["branch", "manifest"], "legs_checked": 2, "reasons": ["r1", "r2"]}"#;
    assert_eq!(
        ij(&["parity-summary"], Some(p)),
        (
            Some(0),
            "FAIL\tsingle\tEXPECT_MISMATCH\tbranch,manifest(2/4)\nr1\nr2\n".into()
        )
    );
    // delivery-source: one word (unknown when absent)
    assert_eq!(
        ij(
            &["delivery-source"],
            Some(r#"{"delivery_plane": {"value": "active", "source": "manifest"}}"#)
        ),
        (Some(0), "manifest\n".into())
    );
    assert_eq!(
        ij(&["delivery-source"], Some("{}")),
        (Some(0), "unknown\n".into())
    );
    // propagation-fields: status, topology, node_id, ssh_host, work_dir, planes (comma-joined)
    let g = r#"{"propagation_scope": {"status": "approved", "topology": "multi", "node_id": "n1", "ssh_host": "h", "work_dir": "/w", "planes": ["a", "b"]}}"#;
    assert_eq!(
        ij(&["propagation-fields"], Some(g)),
        (Some(0), "approved\tmulti\tn1\th\t/w\ta,b\n".into())
    );
    // chat-verdict: `verdict clen rlen finish_reason`; completions-len: an integer
    let chat = s.0.join("chat.json");
    write(
        &chat,
        r#"{"choices": [{"message": {"content": " hello "}, "finish_reason": "stop"}]}"#,
    );
    assert_eq!(
        ij(&["chat-verdict", chat.to_str().unwrap()], None),
        (Some(0), "content 5 0 stop\n".into())
    );
    write(
        &chat,
        r#"{"choices": [{"message": {"content": "", "reasoning_content": "abc"}, "finish_reason": "length"}]}"#,
    );
    assert_eq!(
        ij(&["chat-verdict", chat.to_str().unwrap()], None),
        (Some(0), "reasoning-only 0 3 length\n".into())
    );
    write(
        &chat,
        r#"{"choices": [{"message": {"content": ""}, "finish_reason": "stop"}]}"#,
    );
    assert_eq!(
        ij(&["chat-verdict", chat.to_str().unwrap()], None)
            .1
            .split(' ')
            .next(),
        Some("empty")
    );
    write(&chat, "not json");
    assert_eq!(
        ij(&["chat-verdict", chat.to_str().unwrap()], None)
            .1
            .split(' ')
            .next(),
        Some("unparsable")
    );
    write(&chat, r#"{"choices": [{"text": " four "}]}"#);
    assert_eq!(
        ij(&["completions-len", chat.to_str().unwrap()], None),
        (Some(0), "4\n".into())
    );
    // campaign-budget <repo> <key>: the positive integer budgets[key] of the active campaign, nothing otherwise
    let repo = s.0.join("repo");
    write(&repo.join("campaigns/ACTIVE"), "camp-1\n");
    write(
        &repo.join("campaigns/camp-1/campaign.yaml"),
        r#"{"budgets": {"serve_turns": 7}}"#,
    );
    assert_eq!(
        ij(
            &["campaign-budget", repo.to_str().unwrap(), "serve_turns"],
            None
        ),
        (Some(0), "7\n".into())
    );
    write(&repo.join("campaigns/ACTIVE"), "_bootstrap\n");
    assert_eq!(
        ij(
            &["campaign-budget", repo.to_str().unwrap(), "serve_turns"],
            None
        ),
        (Some(0), String::new())
    );
    // open-sessions <node_dir>: one open session id per line
    let node = s.0.join("node");
    write(
        &node.join("sessions/s1.json"),
        r#"{"session_id": "s1", "stopped_utc": null}"#,
    );
    write(
        &node.join("sessions/s2.json"),
        r#"{"session_id": "s2", "stopped_utc": "2026-11-18T00:00:00Z"}"#,
    );
    write(
        &node.join("sessions/s3.json"),
        r#"{"session_id": "s3", "stopped_utc": null}"#,
    );
    assert_eq!(
        ij(&["open-sessions", node.to_str().unwrap()], None),
        (Some(0), "s1\ns3\n".into())
    );
    // inventory (env REPO TOPO FILTER FMT IMG_RAW PS_RAW): FMT=json keys
    let out = Command::new("bash")
        .arg(root().join(scripts("inline_json.sh")))
        .arg("inventory")
        .env("EASY_VLLM_UPSTREAM_RUNTIME_ROOT", &rt)
        .env("REPO", &repo)
        .env("TOPO", "single")
        .env("FILTER", "")
        .env("FMT", "json")
        .env(
            "IMG_RAW",
            "easy-vllm:x\tsha256:1\t<none>\t2026-11-18\t1GB\n",
        )
        .env("PS_RAW", "")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    let doc = Json::parse(&text(&out.stdout)).unwrap();
    for key in [
        "schema_version",
        "topologies",
        "filter",
        "images",
        "running",
        "referenced_but_absent",
    ] {
        doc.at(key);
    }
    // serve-proof <out> <config> <ready> <http> <verdict> <evidence> <clen> <colen> <rlen> <fr> <image> <mc> <att>: a JSON file
    let proof = s.0.join("serve_proof_c1.json");
    let (rc, _) = ij(
        &[
            "serve-proof",
            proof.to_str().unwrap(),
            "cfg",
            "1",
            "200",
            "PASS",
            "chat.content",
            "5",
            "",
            "0",
            "stop",
            "img:1",
            "mc",
            "",
        ],
        None,
    );
    assert_eq!(rc, Some(0));
    let doc = Json::parse(&std::fs::read_to_string(&proof).unwrap()).unwrap();
    assert_eq!(doc.at("kind").str(), Some("multinode_serve_proof"));
    assert_eq!(doc.at("ready"), &Json::Bool(true));
    assert_eq!(doc.at("health_http"), &Json::Num("200".into()));
    assert_eq!(doc.at("content_len"), &Json::Num("5".into()));
    // attestation-write <out> <config> <image> build "" <rows> <sf> <main_id> <sub_id>: the build-phase attestation file
    let rows = s.0.join("rows.tsv");
    write(
        &rows,
        "vllm_version\tmain\t0.1.0\t\nvllm_version\tsub\t0.1.0\t0.1.0\n",
    );
    let att = s.0.join("attest/attestation.json");
    std::fs::create_dir_all(att.parent().unwrap()).unwrap();
    let (rc, line) = ij(
        &[
            "attestation-write",
            att.to_str().unwrap(),
            "cfg",
            "img:1",
            "build",
            "",
            rows.to_str().unwrap(),
            "sf",
            "main-1",
            "sub-1",
        ],
        None,
    );
    assert_eq!(rc, Some(0));
    assert_eq!(line.lines().count(), 1, "{line:?}");
    let doc = Json::parse(&std::fs::read_to_string(&att).unwrap()).unwrap();
    assert_eq!(
        doc.at("kind").str(),
        Some("multinode_node_parity_attestation")
    );
    assert_eq!(doc.at("schema_version"), &Json::Num("2".into()));
    assert_eq!(doc.at("phase").str(), Some("build"));
    assert_eq!(doc.at("parity_blocking"), &Json::Bool(false));
    let checks = doc.at("checks").arr().unwrap();
    assert_eq!(checks.len(), 2);
    for c in checks {
        for key in ["axis", "node", "observed", "expected", "phase"] {
            assert_eq!(c.at(key).kind(), "string", "{key}");
        }
    }
    // an unknown subcommand is a usage error
    assert_eq!(ij(&["no-such-subcommand"], None).0, Some(2));
}

/// The `"key": <int>` sed of multinode_serve_smoke.sh:883 on the merged output.
fn sed_int(out: &str, key: &str) -> Option<i64> {
    let pat = format!("\"{key}\": ");
    out.lines().find_map(|l| {
        let rest = &l[l.find(&pat)? + pat.len()..];
        let n: String = rest
            .chars()
            .enumerate()
            .take_while(|(i, c)| c.is_ascii_digit() || (*i == 0 && *c == '-'))
            .map(|(_, c)| c)
            .collect();
        n.parse().ok()
    })
}

/// `budget_preflight --json --declared-gmu-yaml --mem-total-mib --weights-mib --kv-mib --overhead-mib` (2>&1): exit 0 or 4
/// (the watchdog would reject the declaration), one JSON object whose integer keys `floor_mib`, `arm_ceiling_mib`,
/// `overhead_max_mib`, `decl_min_ceiling_mib` the shells read with `sed` (`"key": <int>`); `--render gmu|reasons|summary`
/// reads that JSON on stdin; run_bench.sh: `--floor-mib --bench-budget-mib` exit 0 when the bench fits.
#[test]
fn discrete_host_budget_is_explicit_and_rejects_unified_or_mixed_inputs() {
    let s = scratch("preflight-discrete");
    let rt = runtime_root(&s);
    let manifest = s.0.join("manifest.yaml");
    write(&manifest, "gpu_memory_model: discrete\nhost_safety:\n  mem_floor_mib: 4096\n  mem_floor_source: approved\n  hard_floor_mib: 3072\n  hard_floor_source: approved\n");
    let m = manifest.to_str().unwrap();
    let args = ["--json", "--manifest", m, "--mem-total-mib", "31218", "--host-resident-mib", "8192", "--host-resident-source", "trial-upper-bound"];
    let out = launch_in(&rt, &s.0, &scripts("budget_preflight.sh"), &args, None);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let body = text(&out.stdout);
    assert_eq!(sed_int(&body, "floor_mib"), Some(23026));
    assert!(body.contains("discrete-host-aggregate"));
    let mut mixed = args.to_vec();
    mixed.extend(["--kv-mib", "2734"]);
    let out = launch_in(&rt, &s.0, &scripts("budget_preflight.sh"), &mixed, None);
    assert_eq!(out.status.code(), Some(2), "{}", text(&out.stderr));
    write(&manifest, "gpu_memory_model: unified\nhost_safety:\n  mem_floor_mib: 4096\n  mem_floor_source: approved\n  hard_floor_mib: 3072\n  hard_floor_source: approved\n");
    let out = launch_in(&rt, &s.0, &scripts("budget_preflight.sh"), &args, None);
    assert_eq!(out.status.code(), Some(2), "{}", text(&out.stderr));
}

#[test]
fn budget_preflight_json_render_and_exit_4() {
    let s = scratch("preflight");
    let rt = runtime_root(&s);
    let serve = s.0.join("serve.yaml");
    write(&serve, "gpu-memory-utilization: 0.8\n");
    // the node band is the manifest floor (plan_26120817 D12 · no default): a fixture manifest, not the checkout's
    let manifest = s.0.join("manifest.yaml");
    write(&manifest, "host_safety:\n  mem_floor_mib: 10240\n  mem_floor_source: \"fixture(contract)\"\n");
    let m = manifest.to_str().unwrap();
    let pf = |weights: &str| {
        let out = Command::new("bash")
            .arg("-c")
            .arg("bash \"$0\" \"$@\" 2>&1")
            .arg(root().join(scripts("budget_preflight.sh")))
            .args([
                "--json",
                "--declared-gmu-yaml",
                serve.to_str().unwrap(),
                "--mem-total-mib",
                "131072",
                "--weights-mib",
                weights,
            ])
            .args(["--kv-mib", "10000", "--overhead-mib", "4000"])
            .args(["--manifest", m])
            .env("EASY_VLLM_UPSTREAM_RUNTIME_ROOT", &rt)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        (out.status.code(), text(&out.stdout))
    };
    for (weights, want) in [("20000", Some(0)), ("125000", Some(4))] {
        let (rc, merged) = pf(weights);
        assert_eq!(rc, want, "{merged}");
        let doc = Json::parse(&merged).unwrap_or_else(|e| panic!("{e}: {merged}"));
        for key in [
            "floor_mib",
            "arm_ceiling_mib",
            "overhead_max_mib",
            "decl_min_ceiling_mib",
        ] {
            assert_eq!(doc.at(key).kind(), "number", "{key}");
            assert_eq!(
                sed_int(&merged, key)
                    .map(|v| Json::Num(v.to_string()))
                    .as_ref(),
                Some(doc.at(key)),
                "{key}: sed reads the same value"
            );
        }
        doc.at("reasons").strs();
        for render in ["gmu", "reasons", "summary"] {
            let out = launch_in(
                &rt,
                &s.0,
                &scripts("budget_preflight.sh"),
                &["--render", render],
                Some(&merged),
            );
            assert_eq!(
                out.status.code(),
                Some(0),
                "--render {render}: {}",
                text(&out.stderr)
            );
        }
        if want == Some(4) {
            assert!(!doc.at("reasons").strs().is_empty());
            let out = launch_in(
                &rt,
                &s.0,
                &scripts("budget_preflight.sh"),
                &["--render", "reasons"],
                Some(&merged),
            );
            assert!(!text(&out.stdout).trim().is_empty());
        }
    }
    let out = launch(
        &rt,
        &s.0,
        &scripts("budget_preflight.sh"),
        &["--manifest", m, "--floor-mib", "30000", "--bench-budget-mib", "10000"],
    );
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    // a manifest without the floor: refused (exit 1), never a default band
    let incomplete = s.0.join("incomplete.yaml");
    write(&incomplete, "host_safety:\n  mem_floor_mib: __REQUIRED__\n");
    let out = launch(
        &rt,
        &s.0,
        &scripts("budget_preflight.sh"),
        &["--manifest", incomplete.to_str().unwrap(), "--floor-mib", "30000"],
    );
    assert_eq!(out.status.code(), Some(1), "{}", text(&out.stderr));
    assert!(text(&out.stderr).contains("mem_floor_mib"), "{}", text(&out.stderr));
}

const SINGLE_WITH_SUB: &str = "topology: single\ngpus_per_node: 1\nterraforming:\n  complete: true\n  branch_verified: true\nnodes:\n  - role: main\n    host: main.invalid\n    ssh_user: u\n    work_dir: /w\n  - role: sub\n    host: sub.invalid\n    ssh_user: u\n    work_dir: /w\n";

/// `node_role_contract evaluate --manifest M --topology T --field F --format value|json` (terraforming
/// `bootstrap_canary.rs`, sync_to_sub.sh): exit 0; `json` prints `{"<field>": {"value", "source"}}`, or
/// `{"<field>": null}` when the field does not apply (the canary then falls back to the top level) — which one it is,
/// per manifest and field, is the table below; `value` prints the bare value (an empty line for null). sync_to_sub.sh
/// compares `delivery_plane` with `active` (a single sub, a2a-agent, is dormant; a multi sub, ray-worker, is active),
/// reads its source through `inline_json delivery-source`, and splits the `tool_plane` value on every character outside
/// `[A-Za-z0-9-]` into skill names (none = no such character) — they must be the json value's names.
#[test]
fn node_role_contract_evaluate_value_and_json() {
    let s = scratch("role");
    let rt = runtime_root(&s);
    let launcher = "skills/terraforming_node/scripts/node_role_contract.sh";
    let none = s.0.join("none.yaml");
    write(&none, "topology: single\ngpus_per_node: 1\nterraforming:\n  complete: true\n  branch_verified: true\nnodes: []\n");
    let sub = s.0.join("sub.yaml");
    write(&sub, SINGLE_WITH_SUB);
    let multi = s.0.join("multi.yaml");
    write(
        &multi,
        &SINGLE_WITH_SUB.replace("topology: single", "topology: multi"),
    );
    let eval = |m: &Path, topology: &str, field: &str, format: &str| {
        let out = launch(
            &rt,
            &s.0,
            launcher,
            &[
                "evaluate",
                "--manifest",
                m.to_str().unwrap(),
                "--topology",
                topology,
                "--field",
                field,
                "--format",
                format,
            ],
        );
        assert_eq!(
            out.status.code(),
            Some(0),
            "{field} {format}: {}",
            text(&out.stderr)
        );
        text(&out.stdout)
    };
    // (manifest, topology, field, the JSON type of `value`, or None when the field is null; `value` when it is a string)
    let table: [(&Path, &str, &str, Option<&str>, Option<&str>); 9] = [
        (
            &none,
            "single",
            "delivery_plane",
            Some("string"),
            Some("dormant"),
        ),
        (&none, "single", "tool_plane", Some("array"), None),
        (&none, "single", "sub_mode", None, None),
        (
            &sub,
            "single",
            "delivery_plane",
            Some("string"),
            Some("dormant"),
        ),
        (&sub, "single", "tool_plane", Some("array"), None),
        (
            &sub,
            "single",
            "sub_mode",
            Some("string"),
            Some("a2a-agent"),
        ),
        (
            &multi,
            "multi",
            "delivery_plane",
            Some("string"),
            Some("active"),
        ),
        (&multi, "multi", "tool_plane", Some("array"), None),
        (
            &multi,
            "multi",
            "sub_mode",
            Some("string"),
            Some("ray-worker"),
        ),
    ];
    for (m, topology, field, kind, want) in table {
        let doc = Json::parse(&eval(m, topology, field, "json")).unwrap();
        assert_eq!(doc.keys(), [field], "{m:?} {field}");
        let v = doc.at(field);
        let value = eval(m, topology, field, "value");
        let Some(kind) = kind else {
            assert_eq!(v, &Json::Null, "{m:?} {field}: null");
            assert_eq!(value.trim_end(), "", "{m:?} {field}: value of null");
            continue;
        };
        assert_eq!(v.keys().len(), 2, "{m:?} {field}: {v:?}");
        assert_eq!(v.at("source").kind(), "string", "{m:?} {field}");
        assert!(!v.at("source").str().unwrap().is_empty(), "{m:?} {field}");
        assert_eq!(v.at("value").kind(), kind, "{m:?} {field}");
        if let Some(w) = want {
            assert_eq!(v.at("value").str(), Some(w), "{m:?} {field}");
            assert_eq!(
                value,
                format!("{w}\n"),
                "{m:?} {field}: value prints the json value"
            );
        } else {
            let names: Vec<&str> = value
                .split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
                .filter(|t| !t.is_empty())
                .collect();
            assert_eq!(
                names,
                v.at("value").strs(),
                "{m:?} {field}: the shell's skill names"
            );
        }
    }
    assert!(Json::parse(&eval(&none, "single", "tool_plane", "json"))
        .unwrap()
        .at("tool_plane")
        .at("value")
        .strs()
        .is_empty());
    assert!(!Json::parse(&eval(&sub, "single", "tool_plane", "json"))
        .unwrap()
        .at("tool_plane")
        .at("value")
        .strs()
        .is_empty());
    let json = eval(&sub, "single", "delivery_plane", "json");
    let source = Json::parse(&json)
        .unwrap()
        .at("delivery_plane")
        .at("source")
        .str()
        .unwrap()
        .to_string();
    let out = launch_in(
        &rt,
        &s.0,
        &scripts("inline_json.sh"),
        &["delivery-source"],
        Some(&json),
    );
    assert_eq!(text(&out.stdout), format!("{source}\n"));
}

/// `node_role_contract evaluate --field sub_workspace_shared [--repo R] [--format value|json]` (plan_26112012 #2b; the sub's
/// reinstall instruction carries this value): it reads the repo's two topology manifests (`output/{single,multi}/manifest.yaml`),
/// prints `shared`, `distinct` or `unknown` (json: `{"sub_workspace_shared": {"source": "measured:manifest-pair", "value"}}`), exit 0,
/// never a path or a manifest value; `--manifest`/`--topology` with it is a usage error (exit 2).
#[test]
fn node_role_contract_sub_workspace_shared_reads_the_manifest_pair() {
    let s = scratch("role-pair");
    let rt = runtime_root(&s);
    let launcher = "skills/terraforming_node/scripts/node_role_contract.sh";
    let repo = s.0.join("repo");
    let place = |topology: &str, work_dir: &str| {
        let body = SINGLE_WITH_SUB.replace("topology: single", &format!("topology: {topology}"));
        let body = body.replace("    host: sub.invalid\n", "    host: sub.invalid\n    node_id: sub-fixture-id\n");
        let body = body.replace("    work_dir: /w\n  - role: sub", "    work_dir: /main-w\n  - role: sub");
        write(&repo.join(format!("output/{topology}/manifest.yaml")), &body.replace("    work_dir: /w\n", &format!("    work_dir: {work_dir}\n")));
    };
    let ask = |format: &str, extra: &[&str]| {
        let mut args = vec!["evaluate", "--field", "sub_workspace_shared", "--repo", repo.to_str().unwrap(), "--format", format];
        args.extend_from_slice(extra);
        launch(&rt, &s.0, launcher, &args)
    };
    place("single", "/srv/pair-fixture-ws");
    place("multi", "/srv/pair-fixture-ws");
    let value = ask("value", &[]);
    assert_eq!((value.status.code(), text(&value.stdout)), (Some(0), "shared\n".to_string()), "{}", text(&value.stderr));
    let json = ask("json", &[]);
    assert_eq!(text(&json.stdout), "{\"sub_workspace_shared\": {\"source\": \"measured:manifest-pair\", \"value\": \"shared\"}}\n");
    place("multi", "/srv/pair-fixture-other");
    assert_eq!(text(&ask("value", &[]).stdout), "distinct\n");
    std::fs::remove_file(repo.join("output/multi/manifest.yaml")).unwrap();
    let missing = ask("json", &[]);
    assert_eq!(missing.status.code(), Some(0));
    assert!(text(&missing.stdout).contains("\"value\": \"unknown\""), "{}", text(&missing.stdout));
    for out in [&value, &json, &missing] {
        let all = format!("{}{}", text(&out.stdout), text(&out.stderr));
        assert!(!all.contains("/srv/") && !all.contains("sub-fixture-id") && !all.contains(repo.to_str().unwrap()), "{all}");
    }
    let refused = ask("value", &["--topology", "single"]);
    assert_eq!(refused.status.code(), Some(2));
    assert!(refused.stdout.is_empty());
}

/// A text argument that is not UTF-8 (types.md 2절): where base already refuses it — an option with closed choices — the
/// refusal is a usage error, exit 2 with nothing on stdout; the same command line with a valid choice is not exit 2.
#[test]
fn non_utf8_choice_arguments_are_usage_errors() {
    use std::ffi::{OsStr, OsString};
    use std::os::unix::ffi::OsStrExt;
    let s = scratch("nonutf8");
    let rt = runtime_root(&s);
    let manifest = s.0.join("m.yaml");
    write(&manifest, "topology: single\nnodes: []\n");
    let m = manifest.to_str().unwrap();
    let role = "skills/terraforming_node/scripts/node_role_contract.sh";
    for (launcher, args, option, valid) in [
        (
            role,
            vec!["evaluate", "--manifest", m, "--topology", "single"],
            "--field",
            "sub_mode",
        ),
        (
            role,
            vec!["evaluate", "--manifest", m, "--field", "sub_mode"],
            "--topology",
            "single",
        ),
    ] {
        let run = |value: &OsStr| {
            let mut all: Vec<OsString> = args.iter().map(OsString::from).collect();
            all.extend([OsString::from(option), value.to_os_string()]);
            Command::new("bash")
                .arg(root().join(launcher))
                .args(&all)
                .env("EASY_VLLM_UPSTREAM_RUNTIME_ROOT", &rt)
                .current_dir(&s.0)
                .stdin(Stdio::null())
                .output()
                .unwrap()
        };
        let out = run(OsStr::from_bytes(b"\xff"));
        assert_eq!(
            (out.status.code(), text(&out.stdout).as_str()),
            (Some(2), ""),
            "{launcher} {option}: {}",
            text(&out.stderr)
        );
        assert_ne!(
            run(OsStr::new(valid)).status.code(),
            Some(2),
            "{launcher} {option} {valid}"
        );
    }
}

const CLUSTER_MANIFEST: &str = "topology: multi\ngpus_per_node: 1\ncpu_arch: aarch64\nterraforming:\n  complete: true\n  branch_verified: true\ninterconnect:\n  type: RoCE v2\n  hca_devices: [rocep1s0f1]\n  gid_index: 3\n  socket_iface: enp1s0f1np1\n  mtu: 9000\n  bandwidth_gbps: null\n  platform_preset: dgx-spark-gb10\nnodes:\n  - role: main\n    host: main.invalid\n    ssh_user: u\n    work_dir: /w\n  - role: sub\n    host: sub.invalid\n    ssh_user: u\n    work_dir: /w\n";

fn env_lines(out: &str) -> Vec<(String, String)> {
    out.lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| {
            let (k, v) = l
                .split_once('=')
                .unwrap_or_else(|| panic!("not KEY=VALUE: {l:?}"));
            assert!(
                !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'),
                "{l:?}"
            );
            (k.to_string(), v.to_string())
        })
        .collect()
}

/// `render_dockerfile`: `--cluster-envfile --manifest M` and `--nccl-envfile --manifest M` print an envfile on stdout
/// (`KEY=VALUE` lines and `#` comments; claims_owner asserts `MAX_JOBS=4`), `--out F` writes it to F (sync_to_sub.sh);
/// `--env-tier KEY` prints `{"tier", "detail"}` for any key; a manifest without the Flag is exit 4 for
/// `--canonical-kind compose`, one with it exit 0.
#[test]
fn render_dockerfile_envfiles_env_tier_and_flag_gate() {
    let s = scratch("render");
    let rt = runtime_root(&s);
    let m = s.0.join("manifest.yaml");
    write(&m, CLUSTER_MANIFEST);
    let rd = |args: &[&str]| launch(&rt, &s.0, &scripts("render_dockerfile.sh"), args);
    let out = rd(&["--cluster-envfile", "--manifest", m.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let cluster = env_lines(&text(&out.stdout));
    assert!(
        cluster.contains(&("MAX_JOBS".into(), "4".into())),
        "{cluster:?}"
    );
    assert!(
        cluster.iter().any(|(k, _)| k == "MASTER_HOST_IP"),
        "{cluster:?}"
    );
    let out = rd(&["--nccl-envfile", "--manifest", m.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let nccl = env_lines(&text(&out.stdout));
    assert!(
        nccl.iter().any(|(k, _)| k == "NCCL_SOCKET_IFNAME"),
        "{nccl:?}"
    );
    for (flag, name) in [
        ("--nccl-envfile", ".env.interconnect"),
        ("--cluster-envfile", ".env.cluster"),
    ] {
        let file = s.0.join("envs").join(name);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let out = rd(&[
            flag,
            "--manifest",
            m.to_str().unwrap(),
            "--out",
            file.to_str().unwrap(),
        ]);
        assert_eq!(out.status.code(), Some(0), "{flag}: {}", text(&out.stderr));
        assert!(
            !env_lines(&std::fs::read_to_string(&file).unwrap()).is_empty(),
            "{flag}"
        );
    }
    // --env-tier KEY (hint-publisher a2.rs): exit 0 for every key, `tier` from the closed set, `detail` a string for the
    // env and preset tiers and null for an invariant or an unknown key
    for (key, tier, detail) in [
        ("NCCL_IB_HCA", "env", "string"),
        ("MAX_JOBS", "preset", "string"),
        ("NCCL_DEBUG", "invariant", "null"),
        ("NO_SUCH_KEY_XYZ", "unknown", "null"),
    ] {
        let out = rd(&["--env-tier", key]);
        assert_eq!(out.status.code(), Some(0), "{key}: {}", text(&out.stderr));
        let doc = Json::parse(&text(&out.stdout)).unwrap();
        assert_eq!(doc.keys().len(), 2, "{key}: {doc:?}");
        let got = doc
            .at("tier")
            .str()
            .unwrap_or_else(|| panic!("{key}: {doc:?}"));
        assert!(
            ["env", "preset", "invariant", "unknown"].contains(&got),
            "{key}: {got}"
        );
        assert_eq!(got, tier, "{key}");
        assert_eq!(doc.at("detail").kind(), detail, "{key}");
    }
    let flagless = s.0.join("flagless.yaml");
    write(
        &flagless,
        &CLUSTER_MANIFEST
            .replace("complete: true", "complete: false")
            .replace("topology: multi", "topology: single"),
    );
    let out = rd(&[
        "--canonical-kind",
        "compose",
        "--topology",
        "single",
        "--manifest",
        flagless.to_str().unwrap(),
    ]);
    assert_eq!(out.status.code(), Some(4), "{}", text(&out.stderr));
    // with the Flag the compose render is exit 0 and prints the compose text (policy-predicates `claims_tf.rs:567-568`
    // with `--topology single`, `support.rs:413-425` with `multi`, both from this minimal manifest: the facts the shared
    // templates read and the Flag fields the gate requires; the text itself is the predicates' golden, not fixed here)
    // the canonical render takes this bump's resolved.json explicitly (plan_26120817 D5) and the multi compose derives BUILD_JOBS from
    // the manifest host facts; without --resolved it is a usage error
    let resolved = s.0.join("canonical-resolved.json");
    write(&resolved, r#"{"vllm_version": "0.26.0", "torch": {"pin": "2.11.0"}, "ngc_base": {"tag": "26.05-py3", "cuda_version": "13.2.1.009"}, "build_track": {"decision": "source-build"}, "source_build": {"torch_cuda_arch": "12.1a"}, "requirements": {"declared_ray": null}}"#);
    for topology in ["single", "multi"] {
        let flagged = s.0.join(format!("flagged-{topology}.yaml"));
        write(&flagged, &format!("topology: {topology}\ncpu_arch: aarch64\ngpus_per_node: 1\nmodel_source: managed\nnas_model_path: /models\nterraforming:\n  complete: true\n  branch_verified: true\nhost_safety:\n  mem_floor_mib: 10240\n  host_ram_mib: 124608\n  host_cpu_count: 20\n"));
        let without = rd(&["--canonical-kind", "compose", "--topology", topology, "--manifest", flagged.to_str().unwrap()]);
        assert_eq!(without.status.code(), Some(2), "{topology}: {}", text(&without.stderr));
        let out = rd(&[
            "--canonical-kind",
            "compose",
            "--topology",
            topology,
            "--manifest",
            flagged.to_str().unwrap(),
            "--resolved",
            resolved.to_str().unwrap(),
        ]);
        assert_eq!(
            out.status.code(),
            Some(0),
            "{topology}: {}",
            text(&out.stderr)
        );
        assert!(!text(&out.stdout).trim().is_empty(), "{topology}");
    }
}

/// `slave_forward prefix|json --cell-env --project-env --compose [--cluster-env] [--group G]` (multinode_serve_smoke.sh,
/// hint-publisher `a2.rs`·`a3/collect.rs`, policy-predicates `claims_owner.rs`): `prefix` prints space-separated KEY=VALUE
/// tokens, `json` prints `forwards[]` rows with `key`·`group`·`value` and `sub_recipe`; a refusal is non-zero with
/// `[slave-forward] FAIL(<CODE>): ` on stderr and nothing on stdout.
#[test]
fn slave_forward_prefix_json_and_refusal() {
    let s = scratch("forward");
    let rt = runtime_root(&s);
    let (cell, project, compose, cluster) = (
        s.0.join("cell.env"),
        s.0.join("project.env"),
        s.0.join("compose.yaml"),
        s.0.join("cluster.env"),
    );
    write(&cell, "CONFIG_FILE=c1\nIMAGE_TAG=easy-vllm:x\nVLLM_REF=v1\nBUILD_JOBS=8\nSLAVE_CONTAINER_NAME=c1-slave\n");
    write(&project, "NAS_MODEL_PATH=/data/models\n");
    write(
        &cluster,
        "MASTER_HOST_IP=main.invalid\nSLAVE_HOST_IP=sub.invalid\nRAY_PORT=6379\n",
    );
    write(
        &compose,
        "x-gpu-common: &gpu-common\n  image: ${IMAGE_TAG:-easy-vllm:base}\n  build:\n    context: .\n    args:\n      VLLM_REF: ${VLLM_REF:-v0}\n      BUILD_JOBS: ${BUILD_JOBS:-16}\n  volumes:\n    - ${NAS_MODEL_PATH:-/data/x}:/app/models:ro\nservices:\n  vllm-master-serve:\n    <<: *gpu-common\n    environment:\n      CONFIG_FILE: ${CONFIG_FILE:-default}\n  vllm-slave-serve:\n    <<: *gpu-common\n    container_name: ${SLAVE_CONTAINER_NAME:-vllm-slave-serve-container}\n    environment:\n      VLLM_HOST_IP: ${SLAVE_HOST_IP}\n      HEAD_NODE_IP: ${MASTER_HOST_IP}\n      RAY_PORT: ${RAY_PORT:-6379}\n      CONFIG_FILE: ${CONFIG_FILE:-default}\n",
    );
    let paths = [
        "--cell-env",
        cell.to_str().unwrap(),
        "--project-env",
        project.to_str().unwrap(),
        "--compose",
        compose.to_str().unwrap(),
        "--cluster-env",
        cluster.to_str().unwrap(),
    ];
    let sf = |args: &[&str]| launch(&rt, &s.0, &scripts("slave_forward.sh"), args);
    let mut json_args = vec!["json"];
    json_args.extend(paths);
    let out = sf(&json_args);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let doc =
        Json::parse(&text(&out.stdout)).unwrap_or_else(|e| panic!("{e}: {}", text(&out.stdout)));
    let rows = doc.at("forwards").arr().unwrap().to_vec();
    assert!(!rows.is_empty(), "{doc:?}");
    for r in &rows {
        assert_eq!(
            (
                r.at("key").kind(),
                r.at("group").kind(),
                r.at("value").kind()
            ),
            ("string", "string", "string"),
            "{r:?}"
        );
        assert_ne!(
            r.at("key").str(),
            Some("CONFIG_FILE"),
            "CONFIG_FILE is never forwarded"
        );
    }
    doc.at("sub_recipe");
    let keys: Vec<&str> = rows.iter().filter_map(|r| r.at("key").str()).collect();
    assert!(
        keys.contains(&"IMAGE_TAG") && keys.contains(&"VLLM_REF"),
        "{keys:?}"
    );
    let mut prefix_args = vec!["prefix", "--group", "image_identity,cluster"];
    prefix_args.extend(paths);
    let out = sf(&prefix_args);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let prefix = text(&out.stdout);
    let tokens: Vec<&str> = prefix.split_whitespace().collect();
    assert!(
        !tokens.is_empty() && tokens.iter().all(|t| t.contains('=')),
        "{prefix:?}"
    );
    assert!(tokens.contains(&"IMAGE_TAG=easy-vllm:x"), "{prefix:?}");
    for group in ["build_tuning", "mount", "serve_env"] {
        let mut a = vec!["prefix", "--group", group];
        a.extend(paths);
        assert_eq!(sf(&a).status.code(), Some(0), "--group {group}");
    }
    let mut bad = vec!["json"];
    bad.extend(paths);
    let absent = s.0.join("absent.yaml");
    bad[6] = absent.to_str().unwrap();
    let out = sf(&bad);
    assert_ne!(out.status.code(), Some(0));
    assert_eq!(text(&out.stdout), "");
    assert!(
        text(&out.stderr)
            .lines()
            .any(|l| l.starts_with("[slave-forward] FAIL(SF_COMPOSE_ABSENT): ")),
        "{}",
        text(&out.stderr)
    );
}

/// `validate_runtime_patch stamp|verify --patch P --topology multi --config-dir C --env-dir E --resolution R`
/// (policy-predicates `runtime_patch.rs`, sync_to_sub.sh): stamp then verify are exit 0; a changed patch, a changed config
/// and a missing sidecar make verify non-zero.
#[test]
fn validate_runtime_patch_stamp_and_verify() {
    let s = scratch("patch");
    let rt = runtime_root(&s);
    let (configs, envs) = (s.0.join("configs"), s.0.join("envs"));
    let patch = configs.join("modelA_patch.py");
    write(&patch, "# current patch\n");
    write(&configs.join("modelA.yaml"), "model: A\nversion: 1\n");
    write(&envs.join(".env.modelA"), "MODEL=A\n");
    // the validator binds whatever resolution the serving node holds (a non-empty JSON object); the main's canonical file is
    // main-only (plan_26120905 X4) and never on a sub, so the contract runs on its own fixture
    let resolution = s.0.join("resolution.json");
    write(&resolution, "{\"vllm\": \"fixture\"}\n");
    let call = |action: &str| {
        let out = launch(
            &rt,
            &s.0,
            &scripts("validate_runtime_patch.sh"),
            &[
                action,
                "--patch",
                patch.to_str().unwrap(),
                "--topology",
                "multi",
                "--config-dir",
                configs.to_str().unwrap(),
                "--env-dir",
                envs.to_str().unwrap(),
                "--resolution",
                resolution.to_str().unwrap(),
            ],
        );
        (out.status.code(), text(&out.stderr))
    };
    assert_eq!(
        call("verify").0.map(|c| c != 0),
        Some(true),
        "no sidecar yet"
    );
    assert_eq!(call("stamp").0, Some(0));
    assert_eq!(call("verify").0, Some(0), "{}", call("verify").1);
    assert!(configs.join("modelA_patch.provenance.json").is_file());
    write(&patch, "# stale carried-forward patch\n");
    assert_ne!(call("verify").0, Some(0));
    write(&patch, "# current patch\n");
    assert_eq!(call("stamp").0, Some(0));
    write(&configs.join("modelA.yaml"), "model: A\nversion: 2\n");
    assert_ne!(call("verify").0, Some(0));
}

/// A closing-sequence entry an author has filled in: every required field, one classification row.

/// multinode_serve_smoke.sh·single_serve_up.sh: `check_smoke_model <CONFIG> --repo R --topology T --emit-gate-params`
/// (2>&1) is exit 2 when the model is absent on the host root the compose file mounts (no download), and another non-zero
/// code (3) when the triplet is missing — before any RAM gate.
#[test]
fn check_smoke_model_model_absent_is_exit_2() {
    let s = scratch("smoke");
    let rt = runtime_root(&s);
    let repo = s.0.join("repo");
    let base = repo.join("output/multi");
    let nas = s.0.join("nas");
    std::fs::create_dir_all(&nas).unwrap();
    write(
        &base.join("configs/cfg1.yaml"),
        "model: /app/models/org/absent-model\nmax-model-len: 4096\n",
    );
    write(
        &base.join("docker-compose.yaml"),
        &format!(
            "services:\n  vllm-master-serve:\n    volumes:\n      - {}:/app/models:ro\n",
            nas.display()
        ),
    );
    let run = |cfg: &str| {
        let out = Command::new("bash")
            .arg(root().join(scripts("check_smoke_model.sh")))
            .args([
                cfg,
                "--repo",
                repo.to_str().unwrap(),
                "--topology",
                "multi",
                "--emit-gate-params",
            ])
            .env("EASY_VLLM_UPSTREAM_RUNTIME_ROOT", &rt)
            .env_remove("NAS_MODEL_PATH")
            .current_dir(&s.0)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        (
            out.status.code(),
            format!("{}{}", text(&out.stdout), text(&out.stderr)),
        )
    };
    let (rc, merged) = run("cfg1");
    assert_eq!(rc, Some(2), "{merged}");
    assert!(
        !merged.contains("required_mib=") && !merged.contains("BUDGET_PARAMS"),
        "{merged}"
    );
    // exactly 3 (smoke_model.rs:620-623): the consumers tell 0, 2 and 7 apart from "anything else", and types.md 3절 has the
    // contract checks fix the codes a bin uses — "anything else" alone would also pass a panic (101)
    let (rc, merged) = run("no-such-config");
    assert_eq!(rc, Some(3), "{merged}");
}

/// A ledger entry whose `_note` key holds `null`, and the entry without that key (the same id otherwise).

/// `judge_version_delta --from-ref A --to-ref B --generated-kst K --repo-cache C --resolved R --write-resolved` (S1.5,
/// workflow.md; types.md 4절 3 (c)) rewrites `resolved.json`: each hand-written `upstream_delta_*` block moves to
/// `_superseded_manual_<key>`, the verdict is written as `upstream_delta`, and every other key stays as read — the S1
/// fragments the agent merged (`torch`·`ngc_base`·`build_track`·`source_build`) and keys the judge does not know. The
/// readers of the file: hint-publisher `e1.rs:1980-2027` (`vllm_version`, `torch.pin`,
/// `ngc_base.{tag,image,cuda_version,build_version}`, `build_track.decision`, `source_build.torch_cuda_arch`,
/// `upstream_delta.{to_sha,to_ref,from_ref,generated_kst}`), `e3.rs:1657`, recipe `cleanup_docker.rs:853-874` (image
/// strings) and this crate's `render_template.rs:145-200` (`upstream_delta.{schema_version,from_ref,to_ref,provenance,
/// verdict,unknown,axis_A_build_input,axis_B_port_scope}`). stdout is the same verdict object; exit 0 = `NO_IMPACT`,
/// 1 = `IMPACT` (a build-input file changed). The vLLM clone is a scratch repository (git-local, no network). Without
/// `--resolved` the flag is exit 2 and nothing is written.
#[test]
fn judge_version_delta_write_resolved_keeps_keys() {
    let s = scratch("judge");
    let rt = runtime_root(&s);
    let cache = s.0.join("vllm");
    std::fs::create_dir_all(&cache).unwrap();
    git(&cache, &["init", "-q"]);
    write(&cache.join("vllm/m.py"), "a = 1\n");
    git(&cache, &["add", "-A"]);
    git(&cache, &["commit", "-qm", "c1"]);
    git(&cache, &["tag", "v0.1.0"]);
    write(&cache.join("vllm/m.py"), "a = 1\nb = 2\n");
    git(&cache, &["commit", "-qam", "c2"]);
    git(&cache, &["tag", "v0.1.1"]);
    write(&cache.join("csrc/k.cu"), "// kernel\n");
    git(&cache, &["add", "-A"]);
    git(&cache, &["commit", "-qm", "c3"]);
    git(&cache, &["tag", "v0.1.2"]);
    let resolved = s.0.join("output/single/resolved.json");
    let original = r#"{"vllm_version": "0.1.1", "torch": {"pin": "2.11.0"}, "ngc_base": {"tag": "25.09-py3", "image": "nvcr.io/nvidia/pytorch:25.09-py3", "cuda_version": "13.0", "build_version": "2.9.0a0"}, "build_track": {"decision": "source-build", "arbiter": "smoke"}, "source_build": {"torch_cuda_arch": "12.1a"}, "_note": {"kept": [1, null]}, "upstream_delta_v0.1.0_to_v0.1.1": {"files": 1, "detail": [{"file": "vllm/m.py", "delta": "+1/-0"}]}, "upstream_delta": {"stale": true}}"#;
    write(&resolved, original);
    let judge = |from: &str, to: &str, with_resolved: bool| {
        let mut args = vec![
            "--from-ref",
            from,
            "--to-ref",
            to,
            "--generated-kst",
            "26111912",
            "--repo-cache",
            cache.to_str().unwrap(),
        ];
        if with_resolved {
            args.extend(["--resolved", resolved.to_str().unwrap()]);
        }
        args.push("--write-resolved");
        launch(&rt, &s.0, &scripts("judge_version_delta.sh"), &args)
    };
    let sha = |tag: &str| git(&cache, &["rev-parse", tag]).trim().to_string();
    let was = Json::parse(original).unwrap();
    let kept = |doc: &Json| {
        for key in was.keys() {
            if key == "upstream_delta" || key.starts_with("upstream_delta_") {
                continue;
            }
            assert!(doc.at(key).same(was.at(key)), "{key} kept: {doc:?}");
        }
    };
    let delta_keys = |delta: &Json, from: &str, to: &str, verdict: &str| {
        assert_eq!(delta.at("schema_version"), &Json::Num("1".into()));
        assert_eq!(delta.at("from_ref").str(), Some(from));
        assert_eq!(delta.at("to_ref").str(), Some(to));
        assert_eq!(delta.at("to_sha").str(), Some(sha(to).as_str()));
        assert_eq!(delta.at("generated_kst").str(), Some("26111912"));
        assert_eq!(delta.at("provenance").str(), Some("measured"));
        assert_eq!(delta.at("verdict").str(), Some(verdict), "{delta:?}");
        delta.at("unknown").strs();
        for axis in ["axis_A_build_input", "axis_B_port_scope"] {
            assert_eq!(delta.at(axis).at("verdict").kind(), "string", "{axis}");
        }
    };

    let out = judge("v0.1.0", "v0.1.1", true);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let shown = Json::parse(&text(&out.stdout)).unwrap();
    delta_keys(&shown, "v0.1.0", "v0.1.1", "NO_IMPACT");
    let doc = Json::parse(&std::fs::read_to_string(&resolved).unwrap()).unwrap();
    kept(&doc);
    assert!(doc.at("upstream_delta").same(&shown), "{doc:?}");
    assert!(
        doc.get("upstream_delta_v0.1.0_to_v0.1.1").is_none(),
        "{doc:?}"
    );
    assert!(
        doc.at("_superseded_manual_upstream_delta_v0.1.0_to_v0.1.1")
            .same(was.at("upstream_delta_v0.1.0_to_v0.1.1")),
        "{doc:?}"
    );
    assert_eq!(doc.keys().len(), was.keys().len(), "{doc:?}");

    let out = judge("v0.1.1", "v0.1.2", true);
    assert_eq!(out.status.code(), Some(1), "{}", text(&out.stderr));
    let shown = Json::parse(&text(&out.stdout)).unwrap();
    delta_keys(&shown, "v0.1.1", "v0.1.2", "IMPACT");
    assert_eq!(
        shown.at("axis_A_build_input").at("verdict").str(),
        Some("IMPACT")
    );
    let again = Json::parse(&std::fs::read_to_string(&resolved).unwrap()).unwrap();
    kept(&again);
    assert!(again.at("upstream_delta").same(&shown));
    assert!(again
        .at("_superseded_manual_upstream_delta_v0.1.0_to_v0.1.1")
        .same(doc.at("_superseded_manual_upstream_delta_v0.1.0_to_v0.1.1")));

    let before = std::fs::read(&resolved).unwrap();
    let out = judge("v0.1.0", "v0.1.1", false);
    assert_eq!(
        (out.status.code(), text(&out.stdout).as_str()),
        (Some(2), "")
    );
    assert_eq!(std::fs::read(&resolved).unwrap(), before);
}

/// `resolve_build_track --torch-pin P --sm-arch S` (S1, references/resolve-and-render.md:58) prints the JSON fragment the
/// agent merges into `resolved.json`: `build_track.decision` (`wheel` only when the NGC torch prefix matches and an arch wheel asset is
/// supplied, `source-build` otherwise or without the facts — plan_26120817 D8),
/// `build_track.arbiter` `smoke` and `source_build.torch_cuda_arch` — the keys hint-publisher `e1.rs:2021-2026` and this
/// crate's `render_template.rs:315`·`:334` read. Exit 0.
#[test]
fn resolve_build_track_fragment_keys() {
    let s = scratch("track");
    let rt = runtime_root(&s);
    for (pin, sm, facts, decision, arch) in [
        ("2.11.0", "sm_121a", &[][..], "source-build", "12.1a"),
        ("2.10.0", "121a", &[][..], "source-build", "12.1a"),
        ("2.10.0", "121a", &["--ngc-torch", "2.10.0a0+a36e1d3", "--wheel-asset", "vllm-0.18.0+cu130-cp38-abi3-manylinux_2_35_aarch64.whl"][..], "wheel", "12.1a"),
        ("2.14.0", "12.0", &["--ngc-torch", "2.12.0a0+5aff392", "--wheel-asset", "vllm-0.34.0+cu130-x.whl"][..], "source-build", "12.0"),
        ("2.14.0", "12.0", &["--ngc-torch", "2.14.0a0+x", "--wheel-asset", "none"][..], "source-build", "12.0"),
        ("2.14.0", "12.0", &["--track", "wheel"][..], "wheel", "12.0"),
    ] {
        let mut args = vec!["--torch-pin", pin, "--sm-arch", sm];
        args.extend_from_slice(facts);
        let out = launch(
            &rt,
            &s.0,
            &scripts("resolve_build_track.sh"),
            &args,
        );
        assert_eq!(out.status.code(), Some(0), "{pin}: {}", text(&out.stderr));
        let doc = Json::parse(&text(&out.stdout)).unwrap();
        assert_eq!(
            doc.at("build_track").at("decision").str(),
            Some(decision),
            "{pin}: {doc:?}"
        );
        assert_eq!(doc.at("build_track").at("arbiter").str(), Some("smoke"));
        assert_eq!(
            doc.at("source_build").at("torch_cuda_arch").str(),
            Some(arch),
            "{sm}: {doc:?}"
        );
    }
}

/// A usage error of the parsers: exit 2 with a usage block on stderr (`usage: …`).
fn usage_error(out: &Output) -> bool {
    out.status.code() == Some(2) && text(&out.stderr).to_ascii_lowercase().contains("usage")
}

/// The options sync_to_sub.sh passes to `regen_build_patches_src` (:508 `snapshot-modules --canonical --snapshot
/// --topology`, :548 `snapshot-post … --kind`, :1494 `verify --root` with `--provenance --files-root`) that no other check
/// runs are taken by the parser: the consumer's command line is not a usage error (a domain answer passes — exit 0 for an
/// absent canonical tree, exit 1 for an absent PROVENANCE.json), while the same line with that option renamed is one, with
/// nothing on stdout (review r2 C-N7: an argument probe, not the `--help` listing). The paths are in a scratch directory.
#[test]
fn consumer_options_are_taken_by_the_parser() {
    let s = scratch("probe");
    let rt = runtime_root(&s);
    let path = |name: &str| s.0.join(name).to_str().unwrap().to_string();
    let (canonical, snapshot, port) = (path("canonical"), path("snapshot"), path("port"));
    std::fs::create_dir_all(&port).unwrap();
    let (provenance, files) = (path("port/PROVENANCE.json"), path("port/files"));
    let lines: [(Vec<&str>, &[&str]); 3] = [
        (
            vec![
                "snapshot-modules",
                "--canonical",
                &canonical,
                "--snapshot",
                &snapshot,
                "--topology",
                "single",
            ],
            &["--canonical", "--snapshot", "--topology"],
        ),
        (
            vec![
                "snapshot-post",
                "--canonical",
                &canonical,
                "--snapshot",
                &snapshot,
                "--topology",
                "single",
                "--kind",
                "post",
            ],
            &["--kind"],
        ),
        (
            vec![
                "verify",
                "--root",
                &port,
                "--provenance",
                &provenance,
                "--files-root",
                &files,
            ],
            &["--root", "--provenance", "--files-root"],
        ),
    ];
    let regen = |args: &[&str]| launch(&rt, &s.0, &scripts("regen_build_patches_src.sh"), args);
    for (line, words) in lines {
        let out = regen(&line);
        assert!(
            !usage_error(&out),
            "{line:?} is a usage error:\n{}",
            text(&out.stderr)
        );
        for word in words {
            let mut control = line.clone();
            let at = control.iter().position(|w| w == word).unwrap();
            control[at] = "--contract-no-such-option";
            let out = regen(&control);
            assert!(
                usage_error(&out),
                "{control:?}: an unknown option must be a usage error: {:?}\n{}",
                out.status,
                text(&out.stderr)
            );
            assert_eq!(text(&out.stdout), "", "{control:?}");
        }
    }
    assert!(
        !Path::new(&snapshot).exists(),
        "nothing is snapshotted from an absent tree"
    );
}

/// A small RFC 8259 reader for the contract checks: the fixed surface is the parsed value (L2), so the checks read the
/// output as JSON instead of comparing bytes. Numbers keep their source text; no dependency of the crate is used.
mod json {
    // Each crate's checks use a different part of this shared reader.
    #![allow(dead_code)]

    #[derive(Debug, Clone, PartialEq)]
    pub enum Json {
        Null,
        Bool(bool),
        Num(String),
        Str(String),
        Arr(Vec<Json>),
        Obj(Vec<(String, Json)>),
    }

    impl Json {
        pub fn parse(text: &str) -> Result<Json, String> {
            let mut r = Reader {
                b: text.as_bytes(),
                i: 0,
            };
            let v = r.value()?;
            r.ws();
            if r.i != r.b.len() {
                return Err(format!("text after the JSON value at byte {}", r.i));
            }
            Ok(v)
        }
        pub fn get(&self, key: &str) -> Option<&Json> {
            match self {
                Json::Obj(m) => m.iter().find(|(k, _)| k == key).map(|(_, v)| v),
                _ => None,
            }
        }
        /// `self[key]`, failing the check when the key is absent.
        pub fn at(&self, key: &str) -> &Json {
            self.get(key)
                .unwrap_or_else(|| panic!("key {key:?} missing in {self:?}"))
        }
        pub fn keys(&self) -> Vec<&str> {
            match self {
                Json::Obj(m) => m.iter().map(|(k, _)| k.as_str()).collect(),
                _ => Vec::new(),
            }
        }
        pub fn str(&self) -> Option<&str> {
            match self {
                Json::Str(s) => Some(s),
                _ => None,
            }
        }
        pub fn arr(&self) -> Option<&[Json]> {
            match self {
                Json::Arr(a) => Some(a),
                _ => None,
            }
        }
        /// The JSON type name: null, bool, number, string, array, object.
        pub fn kind(&self) -> &'static str {
            match self {
                Json::Null => "null",
                Json::Bool(_) => "bool",
                Json::Num(_) => "number",
                Json::Str(_) => "string",
                Json::Arr(_) => "array",
                Json::Obj(_) => "object",
            }
        }
        /// The same parsed value, object keys in any order (key order is not part of an L2 value).
        pub fn same(&self, other: &Json) -> bool {
            match (self, other) {
                (Json::Obj(a), Json::Obj(b)) => {
                    a.len() == b.len()
                        && a.iter()
                            .all(|(k, v)| b.iter().any(|(k2, v2)| k == k2 && v.same(v2)))
                }
                (Json::Arr(a), Json::Arr(b)) => {
                    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.same(y))
                }
                _ => self == other,
            }
        }
        /// A list of strings (e.g. `reason_codes`), failing the check on any other shape.
        pub fn strs(&self) -> Vec<String> {
            let items = self
                .arr()
                .unwrap_or_else(|| panic!("not an array: {self:?}"));
            items
                .iter()
                .map(|v| {
                    v.str()
                        .unwrap_or_else(|| panic!("not a string: {v:?}"))
                        .to_string()
                })
                .collect()
        }
    }

    struct Reader<'a> {
        b: &'a [u8],
        i: usize,
    }

    impl Reader<'_> {
        fn ws(&mut self) {
            while self.i < self.b.len() && matches!(self.b[self.i], b' ' | b'\t' | b'\n' | b'\r') {
                self.i += 1;
            }
        }
        fn eat(&mut self, lit: &str) -> Result<(), String> {
            if self.b[self.i..].starts_with(lit.as_bytes()) {
                self.i += lit.len();
                Ok(())
            } else {
                Err(format!("expected {lit:?} at byte {}", self.i))
            }
        }
        fn value(&mut self) -> Result<Json, String> {
            self.ws();
            match self.b.get(self.i) {
                None => Err("unexpected end of input".into()),
                Some(b'{') => {
                    self.i += 1;
                    let mut m = Vec::new();
                    self.ws();
                    if self.b.get(self.i) == Some(&b'}') {
                        self.i += 1;
                        return Ok(Json::Obj(m));
                    }
                    loop {
                        self.ws();
                        let k = self.string()?;
                        self.ws();
                        self.eat(":")?;
                        let v = self.value()?;
                        m.push((k, v));
                        self.ws();
                        match self.b.get(self.i) {
                            Some(b',') => self.i += 1,
                            Some(b'}') => {
                                self.i += 1;
                                return Ok(Json::Obj(m));
                            }
                            _ => return Err(format!("expected ',' or '}}' at byte {}", self.i)),
                        }
                    }
                }
                Some(b'[') => {
                    self.i += 1;
                    let mut a = Vec::new();
                    self.ws();
                    if self.b.get(self.i) == Some(&b']') {
                        self.i += 1;
                        return Ok(Json::Arr(a));
                    }
                    loop {
                        a.push(self.value()?);
                        self.ws();
                        match self.b.get(self.i) {
                            Some(b',') => self.i += 1,
                            Some(b']') => {
                                self.i += 1;
                                return Ok(Json::Arr(a));
                            }
                            _ => return Err(format!("expected ',' or ']' at byte {}", self.i)),
                        }
                    }
                }
                Some(b'"') => Ok(Json::Str(self.string()?)),
                Some(b't') => self.eat("true").map(|_| Json::Bool(true)),
                Some(b'f') => self.eat("false").map(|_| Json::Bool(false)),
                Some(b'n') => self.eat("null").map(|_| Json::Null),
                Some(c) if *c == b'-' || c.is_ascii_digit() => {
                    let start = self.i;
                    while self.i < self.b.len()
                        && matches!(
                            self.b[self.i],
                            b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9'
                        )
                    {
                        self.i += 1;
                    }
                    let t = std::str::from_utf8(&self.b[start..self.i])
                        .unwrap()
                        .to_string();
                    t.parse::<f64>()
                        .map_err(|e| format!("bad number {t:?}: {e}"))?;
                    Ok(Json::Num(t))
                }
                Some(c) => Err(format!("unexpected byte {c:#x} at {}", self.i)),
            }
        }
        fn hex4(&mut self) -> Result<u32, String> {
            let h = self.b.get(self.i..self.i + 4).ok_or("short \\u escape")?;
            let v = u32::from_str_radix(std::str::from_utf8(h).map_err(|e| e.to_string())?, 16)
                .map_err(|e| e.to_string())?;
            self.i += 4;
            Ok(v)
        }
        fn string(&mut self) -> Result<String, String> {
            self.eat("\"")?;
            let mut out = Vec::new();
            loop {
                let c = *self.b.get(self.i).ok_or("unterminated string")?;
                self.i += 1;
                match c {
                    b'"' => return String::from_utf8(out).map_err(|e| e.to_string()),
                    b'\\' => {
                        let e = *self.b.get(self.i).ok_or("unterminated escape")?;
                        self.i += 1;
                        let ch = match e {
                            b'"' => '"',
                            b'\\' => '\\',
                            b'/' => '/',
                            b'b' => '\u{8}',
                            b'f' => '\u{c}',
                            b'n' => '\n',
                            b'r' => '\r',
                            b't' => '\t',
                            b'u' => {
                                let hi = self.hex4()?;
                                let code = if (0xD800..0xDC00).contains(&hi) {
                                    self.eat("\\u")?;
                                    let lo = self.hex4()?;
                                    0x10000 + ((hi - 0xD800) << 10) + (lo - 0xDC00)
                                } else {
                                    hi
                                };
                                char::from_u32(code).ok_or("lone surrogate")?
                            }
                            _ => return Err(format!("bad escape at byte {}", self.i)),
                        };
                        let mut buf = [0u8; 4];
                        out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
                    }
                    c if c < 0x20 => return Err(format!("control byte in string at {}", self.i)),
                    c => out.push(c),
                }
            }
        }
    }
}

/// plan_26120919 B2 — the per-model share wiring of the Docker serve paths, fixed by position in the launchers: a share
/// is declared after the node declaration and **before** the container starts (`compose up`), the renew loop carries
/// `--share-label`, and teardown clears the share of its own label (single_serve_down 4b · the multinode teardown) and
/// reaps only its own renew loop. A launcher change that moves the declaration after the load, or drops the clear,
/// fails here. The arithmetic itself is the owner's (`terraforming_node serve_shares`), checked there.
#[test]
fn docker_serve_paths_declare_the_share_before_up_and_clear_it_on_teardown() {
    let read = |n: &str| std::fs::read_to_string(root().join(scripts(n))).unwrap();
    let at = |text: &str, needle: &str| text.find(needle).unwrap_or_else(|| panic!("{needle:?} missing"));

    let up = read("single_serve_up.sh");
    let declare_budget = at(&up, "elif out=\"$(bash \"$SESSION_SH\" \"${DECL_ARGS[@]}\"");
    let share = at(&up, "share declare --node-dir \"$NODE_DIR\" --label \"$SHARE_LABEL\"");
    let compose_up = at(&up, "--profile serve up -d 2>&1)");
    assert!(declare_budget < share && share < compose_up, "single_serve_up: declare-budget → share declare → compose up");
    assert!(up[share..compose_up].contains("rollback; exit 4"), "a refused share stops before the load");
    assert!(up.contains("share defaults --field host_side_mib") && up.contains("share defaults --field host_side_source"));
    assert!(!up.contains("--host-side-mib 6144"), "host_side comes from its one owner, not a literal");
    assert!(up.contains("--ttl-s \"$TTL_S\" --share-label \"$SHARE_LABEL\""), "the renew loop renews the share");

    // B3: teardown releases its own share; the node declaration goes only with the node's last share (share release),
    // and only the sidecars bound to this container are reaped.
    let down = read("single_serve_down.sh");
    let release = at(&down, "share release --node-dir \"$NODE_DIR\" --label \"$CONFIG\"");
    assert!(at(&down, "1/5 컨테이너 down") < release);
    assert!(!down.contains("clear-budget --now \"$(NOW_ISO)\""), "no unconditional node clear");
    assert!(down.contains("reap_by_argv mem_watchdog.sh '협역 워치독' --token \"$CNAME\""));
    assert!(down.contains("reap_by_argv budget_renew_loop.sh '예산갱신 루프' --container \"$CNAME\""));
    assert!(down.contains("share select-procs --script"), "selection is the Rust owner's");
    assert!(!down.contains("awk -v self"), "no node-wide awk selection remains");

    let mn = read("multinode_serve_smoke.sh");
    let honored = at(&mn, "BUDGET_DECLARED=1\n  # ── 모델 몫 선언");
    let main_share = at(&mn, "share declare --node-dir \"$(budget_node_dir_main)\"");
    let sub_share = at(&mn, "share declare --node-dir $(budget_node_dir_sub)");
    let master_up = at(&mn, "--profile master up -d");
    assert!(honored < main_share && main_share < sub_share && sub_share < master_up, "both nodes declare before Ray starts");
    assert!(mn[sub_share..master_up].contains("teardown_serve smoke; exit 4"));
    assert!(mn.contains("--mem-floor-source declared:main-manifest/host_safety.mem_floor_mib"), "the sub floor carries its source");
    let teardown = &mn[at(&mn, "teardown_serve(){")..];
    let teardown = &teardown[..teardown.find("\n}\n").unwrap()];
    assert!(teardown.contains("share release --node-dir \"$(budget_node_dir_main)\" --label \"$CONFIG\""));
    assert!(teardown.contains("share release --node-dir $SUB_WORK_DIR/docs/logs/$SUB_NODE_ID --label $CONFIG"));
    assert!(!teardown.contains("clear-budget"), "the multi teardown never clears the node unconditionally");
    // a second Ray cluster stacks: the pre-declare clear is skipped while another cluster's shares are live
    let decl = &mn[at(&mn, "declare_one(){")..];
    let decl = &decl[..decl.find("\n  }\n").unwrap()];
    assert!(decl.find("share coresident").unwrap() < decl.find("--node-dir \"$nd\" clear-budget").unwrap());
    assert!(decl.contains("[ -n \"${others// /}\" ] || bash \"$py\" --node-dir \"$nd\" clear-budget"));
    // sidecar reaping is bound to the cell's containers
    assert!(mn.contains("_reap_bound \"$1\" mem_watchdog.sh --token") && mn.contains("_reap_bound \"$1\" budget_renew_loop.sh --container"));
    assert!(!mn.contains("awk -v self=\"$$\" \\\n      '$1 != self && (($2 ~ /(^|\\/)bash$/ && $3 ~ /mem_watchdog"));
    assert_eq!(mn.matches("echo \"--share-label $CONFIG\"").count(), 2, "both renew loops renew the share");
}

/// plan_26120919 S5 — the serve-time gmu of a concurrent cell. single_serve_up derives it (`share derive-gmu`, owner
/// `terraforming_node serve_shares`, arithmetic checked there) after the share declaration and before `compose up`, and
/// a refusal stops before the load (exit 4). Without `--concurrent-cell` the step is SKIPPED and compose is called with
/// the override variables removed, so a single serving gets the command and env it got before (`BASH_ENV:` without a
/// value is not put into the container when the caller's env has none). The compose shim (`configs.serve_time_gmu`)
/// appends `--gpu-memory-utilization` to `vllm serve` only when a value was interpolated; the triplet yaml is untouched.
#[test]
fn concurrent_cell_gmu_is_a_serve_time_override_and_single_serving_is_unchanged() {
    let read = |p: &str| std::fs::read_to_string(root().join(p)).unwrap();
    let at = |text: &str, needle: &str| text.find(needle).unwrap_or_else(|| panic!("{needle:?} missing"));
    let up = read(&scripts("single_serve_up.sh"));
    let share = at(&up, "share declare --node-dir \"$NODE_DIR\" --label \"$SHARE_LABEL\"");
    let derive = at(&up, "GMU_ARGS=(share derive-gmu --campaign \"$CAMPAIGN_YAML\" --cell \"$CONCURRENT_CELL\" --label \"$CONFIG\"");
    let compose_up = at(&up, "elif out=\"$(\"${COMPOSE_ENV[@]}\" docker compose -f \"$COMPOSE\"");
    assert!(share < derive && derive < compose_up, "share declare → derive-gmu → compose up");
    assert!(up[derive..compose_up].contains("rollback; exit 4"), "a refused gmu stops before the load");
    assert!(up.contains("COMPOSE_ENV=(env -u BASH_ENV -u SERVE_TIME_GMU -u SERVE_TIME_GMU_SOURCE)\n"));
    // camp-26123121: a value-less `BASH_ENV:` removes the image value in the container (docker API), so the launcher hands
    // the image's own BASH_ENV through, read from the image (no path literal), before the concurrent branch may replace it.
    let image_env = at(&up, "IMAGE_BASH_ENV=\"$(docker image inspect \"$IMAGE_TAG\"");
    let carry = at(&up, "COMPOSE_ENV+=(BASH_ENV=\"$IMAGE_BASH_ENV\" IMAGE_BASH_ENV=\"$IMAGE_BASH_ENV\")");
    assert!(image_env < carry && carry < at(&up, "if [ -z \"$CONCURRENT_CELL\" ]; then"));
    assert!(!up.contains("BASH_ENV=/etc/"), "the image bashrc path is derived, never written");
    assert!(up.contains("3c/7 serve-time gmu : SKIPPED"));
    assert!(up.contains("COMPOSE_ENV+=(BASH_ENV=/serve_time_gmu.sh SERVE_TIME_GMU=\"$SERVE_TIME_GMU\" SERVE_TIME_GMU_SOURCE=\"$SERVE_TIME_GMU_SOURCE\")"));
    assert!(!up.contains("gpu-memory-utilization 0.9"), "no literal gmu in the launcher");

    // The shim's source is the tracked single compose template the renderer reads (common layer, present on both
    // checkouts; `output/single/` is a single-only render). The renderer replaces only `{{ KEY }}` placeholders, so a
    // block without one reaches every rendered single compose byte for byte.
    let tpl = read("skills/upstream-version-watch/templates/docker-compose.single.template.yaml");
    let block = |t: &str| t[at(t, "configs:\n  serve_time_gmu:")..].to_string();
    assert!(!block(&tpl).contains("{{"), "the shim block carries no render placeholder");
    assert!(tpl.contains("      BASH_ENV:\n    configs:\n      - source: serve_time_gmu\n        target: /serve_time_gmu.sh\n"));

    // the shim as the container shell sees it (compose interpolation applied by hand), with a stand-in `vllm`
    let shim_of = |gmu: &str| -> String {
        block(&tpl)
            .lines()
            .skip(3)
            .map(|l| l.strip_prefix("      ").unwrap_or(l))
            .collect::<Vec<_>>()
            .join("\n")
            .replace("${SERVE_TIME_GMU_SOURCE:-}", "derived:concurrent_cell/cc")
            .replace("${IMAGE_BASH_ENV:-}", "")
            .replace("${SERVE_TIME_GMU:-}", gmu)
            .replace("$$", "$")
    };
    let s = std::env::temp_dir().join(format!("serve_time_gmu_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&s);
    std::fs::create_dir_all(s.join("bin")).unwrap();
    let fake = s.join("bin/vllm");
    std::fs::write(&fake, "#!/bin/bash\necho \"ARGV $*\"\n").unwrap();
    std::fs::set_permissions(&fake, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    std::fs::write(s.join("run.sh"), "vllm serve --config \"/app/configs/m.yaml\" \\\n    --served-model-name \"m\"\nvllm --version\n").unwrap();
    let run = |bash_env: Option<String>| -> String {
        let mut c = std::process::Command::new("bash");
        c.arg(s.join("run.sh")).env("PATH", format!("{}:/usr/bin:/bin", s.join("bin").display())).env_remove("BASH_ENV");
        if let Some(p) = bash_env {
            c.env("BASH_ENV", p);
        }
        String::from_utf8(c.output().unwrap().stdout).unwrap()
    };
    let plain = run(None);
    assert_eq!(plain, "ARGV serve --config /app/configs/m.yaml --served-model-name m\nARGV --version\n");
    std::fs::write(s.join("on.sh"), shim_of("0.19")).unwrap();
    assert_eq!(
        run(Some(s.join("on.sh").display().to_string())),
        "ARGV serve --config /app/configs/m.yaml --served-model-name m --gpu-memory-utilization 0.19\nARGV --version\n"
    );
    std::fs::write(s.join("off.sh"), shim_of("")).unwrap();
    assert_eq!(run(Some(s.join("off.sh").display().to_string())), plain, "no value interpolated → unchanged");
    // The shim takes the BASH_ENV slot, so it must source the image's own BASH_ENV first (camp-26123121).
    let marker = s.join("chained");
    let image_rc = s.join("image_bashrc.sh");
    std::fs::write(&image_rc, format!("echo yes > {}\n", marker.display())).unwrap();
    let chained = block(&tpl)
        .lines()
        .skip(3)
        .map(|l| l.strip_prefix("      ").unwrap_or(l))
        .collect::<Vec<_>>()
        .join("\n")
        .replace("${IMAGE_BASH_ENV:-}", &image_rc.display().to_string())
        .replace("${SERVE_TIME_GMU_SOURCE:-}", "derived:concurrent_cell/cc")
        .replace("${SERVE_TIME_GMU:-}", "")
        .replace("$$", "$");
    std::fs::write(s.join("chain.sh"), chained).unwrap();
    assert_eq!(run(Some(s.join("chain.sh").display().to_string())), plain);
    assert!(marker.exists(), "the shim sources the image's own BASH_ENV first");
    std::fs::remove_dir_all(&s).unwrap();
}

/// plan_26120919 S7 — the multi smoke carries the same serve-time gmu as single: with `--concurrent-cell` it derives the
/// gmu (`share derive-gmu`) after the model share declaration and before the master `compose up`, from the main free
/// (recorded) and again from the sub free (gate check only), and stops before the load on a refusal or when the two
/// derivations differ. Without it the master compose runs with the override variables removed. The multi template's
/// master service gets the same shim block as the single template, byte for byte. The main node's blackbox data plane
/// is the primary checkout's (git common dir), so a run from a git worktree declares where the host watchdog reads.
#[test]
fn multi_concurrent_cell_gmu_matches_single_and_main_data_plane_is_the_primary_checkout() {
    let read = |p: &str| std::fs::read_to_string(root().join(p)).unwrap();
    let at = |text: &str, needle: &str| text.find(needle).unwrap_or_else(|| panic!("{needle:?} missing"));
    let mn = read(&scripts("multinode_serve_smoke.sh"));
    assert!(mn.contains("MASTER_COMPOSE_ENV=(env -u BASH_ENV -u SERVE_TIME_GMU -u SERVE_TIME_GMU_SOURCE)\nif [ -n \"$CONCURRENT_CELL\" ]"));
    let share = at(&mn, "  SHARE_DECLARED=1\n");
    let derive = at(&mn, "_GMU_COMMON=(share derive-gmu --campaign \"$CAMPAIGN_YAML\" --cell \"$CONCURRENT_CELL\" --label \"$CONFIG\"");
    let up = at(&mn, "\"${MASTER_COMPOSE_ENV[@]}\" $MOUNTVARS docker compose -f \"$COMPOSE_MULTI\" --env-file \"$EFC\" --env-file \"$EF\" --profile master up -d");
    assert!(share < derive && derive < up, "share declare → derive-gmu → master up");
    let block = &mn[derive..up];
    assert!(block.contains("--free-source measured:proc_meminfo/MemAvailable --node-dir"), "main derivation is recorded");
    assert!(block.contains("--free-source measured:ssh_sub_proc_meminfo/MemAvailable"), "sub gate is checked");
    assert!(block.contains("[ \"$_GMU_SUB\" != \"$SERVE_TIME_GMU\" ]"), "one engine config, one gmu");
    assert_eq!(block.matches("teardown_serve smoke; exit 4").count(), 3, "every refusal after the derivation starts stops before the load");
    assert!(mn.contains("serve-time gmu: SKIPPED"));
    assert!(!mn.contains("env $MOUNTVARS docker compose -f \"$COMPOSE_MULTI\" --env-file \"$EFC\" --env-file \"$EF\" --profile master up"));
    assert!(mn.contains("rev-parse --path-format=absolute --git-common-dir"));
    assert!(mn.contains("budget_node_dir_main(){ printf '%s/docs/logs/%s' \"$MAIN_DATA_ROOT\" \"$MAIN_NODE_ID\"; }"));
    // A stacked declaration is honored -> honored: the watchdog logs no transition, so the stacked branch reads the
    // watchdog's last budget event (honored, on the label it stacked on) before the transition wait.
    let stacked = at(&mn, "budget_honored ✓(적층 · 전이 없음)");
    let wait = at(&mn, "if hon=$(wait_budget_event \"$ev\"");
    assert!(stacked < wait, "the stacked branch decides before the transition wait");
    let branch = &mn[at(&mn, "    if [ -n \"${others// /}\" ]; then\n      local on_label last")..stacked];
    assert!(branch.contains("grep -qF '\"kind\":\"budget_honored\"'"), "the watchdog state is honored");
    assert!(branch.contains("grep -qF \"\\\"label\\\":\\\"$on_label\\\"\""), "on the label the declaration stacked on");
    assert!(branch.contains("! printf '%s\\n' \"$out\" | grep -qF '워치독이 이 선언을 거부'"), "declare-budget's refusal warning blocks");

    let single = read("skills/upstream-version-watch/templates/docker-compose.single.template.yaml");
    let multi = read("skills/upstream-version-watch/templates/docker-compose.multi.template.yaml");
    let shim = |t: &str| t[at(t, "configs:\n  serve_time_gmu:")..].to_string();
    assert_eq!(shim(&multi), shim(&single), "the multi shim is the single shim");
    let master = &multi[at(&multi, "  vllm-master-serve:")..at(&multi, "  vllm-slave-serve:")];
    assert!(master.contains("      BASH_ENV:\n    configs:\n      - source: serve_time_gmu\n        target: /serve_time_gmu.sh\n"));
    let slave = &multi[at(&multi, "  vllm-slave-serve:")..];
    assert!(!slave[..at(slave, "\n# serve-time gpu-memory-utilization")].contains("BASH_ENV"), "the slave runs no vllm serve");
}
