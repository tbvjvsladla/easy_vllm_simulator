//! What the shells and bins that call adversarial-benchmark read from it (evs-rust-261122 c3, decision h13):
//! the `<NAME>_BIN` launcher override (every script under `scripts/` that starts a bin), the `topology_parity.sh evaluate`
//! verdict that `sync_to_sub.sh` and `closing_sequence.sh` branch on, and the manifest block `scan_node --emit-manifest`
//! writes for `node_identity.sh` and `identity.rs` to grep. Observed behaviour only: exit codes, stdout, the files written.
//! Everything runs in scratch directories; `nvidia-smi` and `nvcc` are stand-ins on a private PATH.

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use agent_runtime_support::json::wire::{self, Record};
use sweep_stop::campaign_record::{record_int, record_text};

const TS: &str = ".claude/skills/terraforming_node/scripts";
const TOPOLOGY_PARITY_SH: &str = sweep_stop::inputs::TOPOLOGY_PARITY_LAUNCHER.rel;

/// Variables the launchers read: never inherited from the environment of the check run.
const PLUMBING: &[&str] = &[
    "SCAN_NODE_BIN",
    "SCAN_NODE_VALIDATE_ONLY",
    "SCAN_NODE_OWNER_PATH",
    "SCAN_NODE_CALLER_ENV",
    "SCAN_NODE_BRIDGE",
    "TOPOLOGY_PARITY_BIN",
    "EASY_VLLM_SOURCE_ROOT",
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
];

/// Launcher script and the override variable a consumer may set; one row per script that starts a bin.
const LAUNCHERS: [(&str, &str); 38] = [
    ("assemble_sweep_meta.sh", "ASSEMBLE_SWEEP_META_BIN"),
    ("bench_doc_naming.sh", "BENCH_DOC_NAMING_BIN"),
    ("bench_preset.sh", "BENCH_PRESET_BIN"),
    ("bench_preset_api.sh", "BENCH_PRESET_API_BIN"),
    ("bench_reporting_api.sh", "BENCH_REPORTING_API_BIN"),
    ("bench_shell.sh", "BENCH_SHELL_BIN"),
    ("classify_cell.sh", "CLASSIFY_CELL_BIN"),
    ("classify_cell_api.sh", "CLASSIFY_CELL_API_BIN"),
    ("conformance_full_superset_lite.sh", "CONFORMANCE_BIN"),
    ("conformance_full_superset_lite_api.sh", "CONFORMANCE_API_BIN"),
    ("dataset_prep.sh", "DATASET_PREP_BIN"),
    ("dataset_prep_api.sh", "DATASET_PREP_API_BIN"),
    ("lite_metrics.sh", "LITE_METRICS_BIN"),
    ("lite_metrics_api.sh", "LITE_METRICS_API_BIN"),
    ("parse_bench.sh", "PARSE_BENCH_BIN"),
    ("parse_guidellm.sh", "PARSE_GUIDELLM_BIN"),
    ("publish_benchmark_record.sh", "PUBLISH_BENCHMARK_RECORD_BIN"),
    ("render_max_report.sh", "RENDER_MAX_REPORT_BIN"),
    ("render_report.sh", "RENDER_REPORT_BIN"),
    ("render_sweep_map.sh", "RENDER_SWEEP_MAP_BIN"),
    ("repeat_axis.sh", "REPEAT_AXIS_BIN"),
    ("repeat_axis_api.sh", "REPEAT_AXIS_API_BIN"),
    ("resolve_bench_tool.sh", "RESOLVE_BENCH_TOOL_BIN"),
    ("resolve_bench_tool_api.sh", "RESOLVE_BENCH_TOOL_API_BIN"),
    ("resolve_guidellm.sh", "RESOLVE_GUIDELLM_BIN"),
    ("resolve_guidellm_api.sh", "RESOLVE_GUIDELLM_API_BIN"),
    ("resolve_topology.sh", "RESOLVE_TOPOLOGY_BIN"),
    ("resolve_topology_api.sh", "RESOLVE_TOPOLOGY_API_BIN"),
    ("roofline.sh", "ROOFLINE_BIN"),
    ("selftest_broad_search_cell_args.sh", "SELFTEST_BROAD_CELL_BIN"),
    ("selftest_broad_search_precheck.sh", "SELFTEST_BROAD_PRECHECK_BIN"),
    ("selftest_judge_bench.sh", "SELFTEST_JUDGE_BENCH_BIN"),
    ("selftest_lite_gate.sh", "SELFTEST_LITE_GATE_BIN"),
    ("selftest_lite_report.sh", "SELFTEST_LITE_REPORT_BIN"),
    ("selftest_sweep_meta.sh", "SELFTEST_SWEEP_META_BIN"),
    ("selftest_sweep_repeats.sh", "SELFTEST_SWEEP_REPEATS_BIN"),
    ("sweep_stop.sh", "SWEEP_STOP_BIN"),
    ("verdict_rule.sh", "VERDICT_RULE_BIN"),
];

/// `.claude/skills/adversarial-benchmark` (this crate is its `rust/`).
fn skill() -> PathBuf {
    std::fs::canonicalize(Path::new(env!("CARGO_MANIFEST_DIR")).join("..")).unwrap()
}

/// The repository root.
fn root() -> PathBuf {
    std::fs::canonicalize(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..")).unwrap()
}

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        if let Err(e) = std::fs::remove_dir_all(&self.0) {
            if e.kind() != std::io::ErrorKind::NotFound && !std::thread::panicking() {
                panic!("cannot remove {}: {e}", self.0.display());
            }
        }
    }
}

fn scratch(tag: &str) -> Scratch {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let p = loop {
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!("ab-caller-{tag}-{}-{n}", std::process::id()));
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

/// An executable created by `install -m 0755` in a child process: a file this process wrote itself could still be open for
/// writing in a child another check thread is forking, and executing it would then fail with ETXTBSY.
fn write_exe(path: &Path, body: &str) {
    let dir = path.parent().unwrap();
    let source = dir.join(format!(".{}.install-source", path.file_name().unwrap().to_str().unwrap()));
    write(&source, body);
    let st = Command::new("install")
        .arg("-m")
        .arg("0755")
        .arg(&source)
        .arg(path)
        .stdin(Stdio::null())
        .status()
        .unwrap();
    assert!(st.success(), "install {}", path.display());
}

/// A command with stdin closed and no inherited launcher plumbing.
fn clean(mut cmd: Command) -> Command {
    cmd.stdin(Stdio::null());
    for name in PLUMBING {
        cmd.env_remove(name);
    }
    cmd
}

fn assert_rc(out: &Output, rc: i32, what: &str) {
    assert_eq!(
        out.status.code(),
        Some(rc),
        "{what}\nstdout:\n{}\nstderr:\n{}",
        text(&out.stdout),
        text(&out.stderr)
    );
}

fn field<'a>(doc: &'a Record, key: &str) -> &'a Record {
    doc.get(key).unwrap_or_else(|| panic!("no key {key}: {doc:?}"))
}

fn items<'a>(doc: &'a Record, key: &str) -> &'a [Record] {
    field(doc, key).items().expect("fixture array")
}

fn stdout_json(out: &Output) -> Record {
    let so = text(&out.stdout);
    let doc = wire::from_str(&so).unwrap_or_else(|e| {
        panic!("stdout is not one JSON document ({e:?}):\n{so}\nstderr:\n{}", text(&out.stderr))
    });
    Record::decode(doc.root())
}

/// Every launcher script exists; an absent `<NAME>_BIN` executable is exit 127 with nothing on stdout (the consumers read an
/// empty stdout as "no answer"); a present one is started with the arguments as given and its exit code and stdout pass through.
#[test]
fn launchers_absent_bin_is_exit_127_and_a_present_one_passes_through() {
    let s = scratch("launchers");
    let stub = s.0.join("stub");
    write_exe(&stub, "#!/bin/sh\nprintf 'ARGS'; for a in \"$@\"; do printf '|%s' \"$a\"; done; printf '\\n'\nexit 7\n");
    for (file, var) in LAUNCHERS {
        let script = skill().join("scripts").join(file);
        assert!(script.is_file(), "{file} missing");
        let mut cmd = Command::new("bash");
        cmd.arg(&script).arg("--help").env(var, s.0.join("absent")).current_dir(&s.0);
        let out = clean(cmd).output().unwrap();
        assert_eq!(out.status.code(), Some(127), "{file}: absent {var}");
        assert_eq!(text(&out.stdout), "", "{file}: absent {var} prints nothing on stdout");
        let mut cmd = Command::new("bash");
        cmd.arg(&script).args(["a b", "--x"]).env(var, &stub).current_dir(&s.0);
        let out = clean(cmd).output().unwrap();
        assert_eq!(out.status.code(), Some(7), "{file}: {var} exit code passes through");
        assert_eq!(text(&out.stdout), "ARGS|a b|--x\n", "{file}: {var} receives the arguments");
    }
}

/// A scratch git checkout on `branch` whose constitution declares `layer`.
fn parity_repo(s: &Scratch, branch: &str, layer: &str) -> PathBuf {
    let repo = s.0.join("repo");
    write(
        &repo.join(".claude/rules/strategy.topology.md"),
        &format!("# strategy\n\n**topology: {layer}** · layer: topology\n"),
    );
    let git = |args: &[&str]| {
        let mut cmd = Command::new("git");
        cmd.args([
            "-c",
            "user.name=contract",
            "-c",
            "user.email=contract@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(args)
        .current_dir(&repo);
        let out = clean(cmd).output().unwrap();
        assert!(out.status.success(), "git {args:?}: {}", text(&out.stderr));
    };
    git(&["init", "-q"]);
    git(&["symbolic-ref", "HEAD", &format!("refs/heads/{branch}")]);
    git(&["add", ".claude/rules/strategy.topology.md"]);
    git(&["commit", "-q", "-m", "layer"]);
    repo
}

/// `topology_parity.sh evaluate --repo R …` run directly (no `bash`), as closing_sequence.sh and sync_to_sub.sh do.
fn parity(cwd: &Path, repo: &Path, extra: &[&OsStr]) -> Output {
    let mut cmd = Command::new(root().join(TOPOLOGY_PARITY_SH));
    cmd.arg("evaluate").arg("--repo").arg(repo).args(extra).current_dir(cwd);
    clean(cmd).env("TOPOLOGY_PARITY_BIN", env!("CARGO_BIN_EXE_topology_parity")).output().unwrap()
}

fn strs(args: &[&'static str]) -> Vec<&'static OsStr> {
    args.iter().map(|a| OsStr::new(*a)).collect()
}

/// `evaluate --repo --expect --format json|value`: PASS is exit 0 with `verdict` PASS and the topology; a contract violation
/// is exit 5 with `verdict` FAIL and the reason codes; `--format value` prints the bare topology line on PASS and nothing on
/// stdout on FAIL; a value outside the choices is usage (exit 2, nothing on stdout).
#[test]
fn topology_parity_evaluate_json_value_and_exit_codes() {
    let s = scratch("parity");
    let repo = parity_repo(&s, "single-node", "single");

    let out = parity(&s.0, &repo, &strs(&["--format", "json"]));
    assert_rc(&out, 0, "branch and layer agree");
    let doc = stdout_json(&out);
    assert_eq!(field(&doc, "verdict"), &record_text("PASS"));
    assert_eq!(field(&doc, "topology"), &record_text("single"));
    assert!(items(&doc, "reason_codes").is_empty());
    assert_eq!(stdout_json(&parity(&s.0, &repo, &[])), doc, "json is the default format");

    let out = parity(&s.0, &repo, &strs(&["--format", "value"]));
    assert_rc(&out, 0, "value");
    assert_eq!(text(&out.stdout), "single\n");

    let out = parity(&s.0, &repo, &strs(&["--expect", "multi", "--format", "json"]));
    assert_rc(&out, 5, "--expect multi on single-node");
    let doc = stdout_json(&out);
    assert_eq!(field(&doc, "verdict"), &record_text("FAIL"));
    assert!(items(&doc, "reason_codes").contains(&record_text("EXPECT_MISMATCH")), "{doc:?}");

    write(&repo.join("output/single/manifest.yaml"), "topology: multi\n");
    let out = parity(&s.0, &repo, &strs(&["--format", "json"]));
    assert_rc(&out, 5, "manifest mismatch");
    let doc = stdout_json(&out);
    assert!(items(&doc, "reason_codes").contains(&record_text("MANIFEST_MISMATCH")), "{doc:?}");
    let out = parity(&s.0, &repo, &strs(&["--format", "value"]));
    assert_rc(&out, 5, "value on FAIL");
    assert!(out.stdout.is_empty() && !out.stderr.is_empty(), "no topology line on FAIL, the reason on stderr");

    for bad in [&b"triple"[..], &b"sin\xffgle"[..]] {
        let out = parity(&s.0, &repo, &[OsStr::new("--expect"), OsStr::from_bytes(bad)]);
        assert_rc(&out, 2, "--expect outside the choices");
        assert!(out.stdout.is_empty());
    }
    let out = parity(&s.0, &repo, &strs(&["--format", "yaml"]));
    assert_rc(&out, 2, "--format outside the choices");
    assert!(out.stdout.is_empty());
}

/// The fourth leg: with the campaign writer's launcher in the checkout, the active campaign's `control_variables.topology`
/// is judged too. `sync_to_sub.sh` prints `legs_judged` and `legs_checked` from the verdict, so a multi-node checkout
/// agreeing on all four legs is PASS with `legs_checked` 4 and `legs_judged` naming the campaign; a campaign declared for the
/// other topology is exit 5 with `CAMPAIGN_MISMATCH`.
#[test]
fn topology_parity_judges_the_active_campaign_as_a_fourth_leg() {
    let s = scratch("parity4");
    let repo = parity_repo(&s, "multi-node", "multi");
    write(&repo.join("output/multi/manifest.yaml"), "topology: multi\n");
    let launcher = repo.join(TS).join("campaign_init.sh");
    std::fs::create_dir_all(launcher.parent().unwrap()).unwrap();
    std::fs::copy(root().join(TS).join("campaign_init.sh"), &launcher).unwrap();
    write(&repo.join("campaigns/ACTIVE"), "c1\n");
    let decl = |t: &str| {
        format!(r#"{{"id": "c1", "control_variables": {{"topology": "{t}"}}, "nodes": [{{"node_id": "main", "topology": "{t}"}}]}}"#)
    };
    write(&repo.join("campaigns/c1/campaign.yaml"), &decl("multi"));
    let out = parity(&s.0, &repo, &strs(&["--expect", "multi", "--format", "json"]));
    assert_rc(&out, 0, "four legs");
    let doc = stdout_json(&out);
    assert_eq!(field(&doc, "topology"), &record_text("multi"));
    assert_eq!(field(&doc, "legs_checked"), &record_int(4));
    let mut judged: Vec<Record> = items(&doc, "legs_judged").to_vec();
    judged.sort_by_key(|v| v.repr());
    assert_eq!(judged, ["branch", "campaign", "layer", "manifest"].map(record_text), "{doc:?}");
    let out = parity(&s.0, &repo, &strs(&["--format", "value"]));
    assert_rc(&out, 0, "value");
    assert_eq!(text(&out.stdout), "multi\n");

    write(&repo.join("campaigns/c1/campaign.yaml"), &decl("single"));
    let out = parity(&s.0, &repo, &strs(&["--format", "json"]));
    assert_rc(&out, 5, "campaign mismatch");
    let doc = stdout_json(&out);
    assert!(items(&doc, "reason_codes").contains(&record_text("CAMPAIGN_MISMATCH")), "{doc:?}");
}

/// The manifest block `scan_node --topology single --emit-manifest` writes (stdout after the JSON envelope and the
/// `# ===== manifest 기입 블록` line) has the line shapes its readers grep: exactly one top-level `self_role: main` line, one
/// `- role: main` node item, `topology: single` and the Flag lines. Placed at `output/single/manifest.yaml`, the real
/// `node_identity.sh --resolve` and `node_identity_resolve` resolve it to `main`.
#[test]
fn scan_node_manifest_block_line_shape() {
    let s = scratch("scan-manifest");
    let repo = s.0.join("repo");
    let launcher = repo.join(TS).join("scan_node.sh");
    std::fs::create_dir_all(launcher.parent().unwrap()).unwrap();
    std::fs::copy(root().join(TS).join("scan_node.sh"), &launcher).unwrap();
    let git = |args: &[&str]| {
        let mut cmd = Command::new("git");
        cmd.args(["-c", "user.name=contract", "-c", "user.email=contract@example.invalid"])
            .args(args)
            .current_dir(&repo);
        assert_rc(&clean(cmd).output().unwrap(), 0, &format!("git {args:?}"));
    };
    git(&["init", "-q", "-b", "single-node"]);
    git(&["commit", "-q", "--allow-empty", "-m", "init"]);
    let fake = s.0.join("fake-bin");
    write_exe(
        &fake.join("nvidia-smi"),
        "#!/bin/sh\ncase \"$*\" in\n\
         \"-L\") echo 'GPU 0: NVIDIA GB10 (UUID: GPU-contract)';;\n\
         \"--query-gpu=name --format=csv,noheader\") echo 'NVIDIA GB10';;\n\
         \"--query-gpu=driver_version --format=csv,noheader\") echo '580.95.05';;\n\
         \"--query-gpu=memory.total,compute_cap --format=csv,noheader,nounits\") echo '[N/A], 12.1';;\n\
         *) echo \"contract nvidia-smi stand-in: $*\" >&2; exit 9;;\nesac\n",
    );
    write_exe(&fake.join("nvcc"), "#!/bin/sh\necho 'Cuda compilation tools, release 13.0, V13.0.88'\n");
    let path = format!("{}:{}", fake.display(), std::env::var("PATH").unwrap_or_default());
    let mut cmd = Command::new("bash");
    cmd.arg(&launcher)
        .args(["--topology", "single", "--emit-manifest", "--model-source", "managed"])
        .current_dir(&repo);
    let out = clean(cmd)
        .env("SCAN_NODE_BIN", env!("CARGO_BIN_EXE_scan_node"))
        .env("PATH", &path)
        .output()
        .unwrap();
    assert_rc(&out, 0, "scan_node --emit-manifest");
    let so = text(&out.stdout);
    let (envelope, block) = so
        .split_once("\n# ===== manifest 기입 블록")
        .unwrap_or_else(|| panic!("no manifest block: {so}"));
    let doc = wire::from_str(envelope.trim_end()).unwrap_or_else(|e| panic!("the envelope before the block is not JSON ({e:?}): {envelope}"));
    let doc = Record::decode(doc.root());
    assert_eq!(field(field(&doc, "gate"), "status"), &record_text("ok"));
    let block = block.split_once('\n').map(|(_, rest)| rest).unwrap_or_default();
    let lines: Vec<&str> = block.lines().collect();
    let count = |pred: &dyn Fn(&str) -> bool| lines.iter().filter(|l| pred(l)).count();
    assert_eq!(count(&|l| l.starts_with("self_role:")), 1, "one top-level self_role line:\n{block}");
    assert!(lines.contains(&"self_role: main"), "{block}");
    let main_item = |l: &str| {
        l.trim_start()
            .strip_prefix('-')
            .map(str::trim_start)
            .and_then(|t| t.strip_prefix("role:"))
            .map(str::trim_start)
            .and_then(|t| t.strip_prefix("main"))
            .is_some_and(|rest| rest.is_empty() || rest.starts_with([' ', '\t', '#']))
    };
    assert_eq!(count(&main_item), 1, "one `- role: main` item:\n{block}");
    assert!(lines.contains(&"  - role: main"), "{block}");
    assert!(lines.contains(&"topology: single"), "{block}");
    assert!(lines.contains(&"terraforming:") && lines.contains(&"  complete: true"), "{block}");

    let target = s.0.join("target-checkout");
    write(&target.join("output/single/manifest.yaml"), block);
    let identity = role_contract::repo_input::node_blackbox_file(&root(), "node_identity.sh").expect("node_identity.sh at this checkout's blackbox placement");
    let mut cmd = Command::new("bash");
    cmd.arg(&identity).arg("--resolve").arg("--repo").arg(&target).current_dir(&s.0);
    let out = clean(cmd).output().unwrap();
    assert_rc(&out, 0, "node_identity.sh --resolve");
    assert_eq!(text(&out.stdout), "main\n");
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_node_identity_resolve"));
    cmd.arg("--repo").arg(&target).arg("--source-owner").arg(&identity).current_dir(&s.0);
    let out = clean(cmd).output().unwrap();
    assert_rc(&out, 0, "node_identity_resolve");
    assert_eq!(text(&out.stdout), "main\n");
}
