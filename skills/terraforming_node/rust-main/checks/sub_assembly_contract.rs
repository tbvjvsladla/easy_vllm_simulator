//! What the main and the sub read from `render_sub_env` once the sub assembles its own manifest (evs-rust-261122 b0a):
//! the bootstrap render's values file, the main's supervision command `--verify-sub-assembly`, and the manifest the sub
//! writes itself (the render never delivers one). Observed behaviour only: exit codes, the stdout record,
//! the files the render writes. No external command is needed; the renderer and `node_identity.sh` run from this build.
//!
//! The renders run through `render_sub_env::run_with` on a fixture tree this file builds in scratch (the files the render
//! reads, copied from this checkout, and a constitution rules file declaring the topology under test), so both topologies
//! are checked from one checkout whatever its own rules declare.

use agent_runtime_support::serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use terraforming_main::render_sub_env::{run_with, Ctx};

/// `skills/terraforming_node` (this crate is its `rust/`).
fn skill() -> PathBuf {
    std::fs::canonicalize(Path::new(env!("CARGO_MANIFEST_DIR")).join("..")).unwrap()
}

/// The repository root (`skills/terraforming_node` → two levels up).
fn root() -> PathBuf {
    skill().join("../..").canonicalize().unwrap()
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
        let p = std::env::temp_dir().join(format!("sub-assembly-{tag}-{}-{n}", std::process::id()));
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

/// The directory of this build's executables (`TERRAFORMING_BIN_DIR`).
fn bin_dir() -> PathBuf {
    Path::new(env!("CARGO_BIN_EXE_relay"))
        .parent()
        .unwrap()
        .to_path_buf()
}

/// `bash scripts/<launcher> <args>` with the launcher pointed at this build's executables, stdin closed.
fn launch(cwd: &Path, launcher: &str, args: &[&str]) -> Output {
    Command::new("bash")
        .arg(skill().join("scripts").join(launcher))
        .args(args)
        .env("TERRAFORMING_BIN_DIR", bin_dir())
        .env_remove("TERRAFORMING_OWNER_PATH")
        .current_dir(cwd)
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

fn report_fixture(artifact_kind: &str) -> Value {
    json!({
        "task_id": "assemble-1",
        "context_id": "assemble-1",
        "turn": 1,
        "phase": "inspect",
        "status": "completed",
        "node_id": "sub",
        "self_verification": {"checks_run": ["schema"], "schema_valid": true},
        "artifacts": [{"kind": artifact_kind, "path": "output/single/manifest.yaml"}]
    })
}

#[test]
fn relay_checks_extracted_reports_against_the_task_report_schema() {
    use terraforming_main::relay::core::checked_task_report;

    let schema = skill().join("sub_node/task-report.schema.json");
    let invalid = Value::from(report_fixture("manifest").to_string());
    let valid = report_fixture("other");
    let fenced = Value::from(format!("```json\n{valid}\n```"));

    for historical in [false, true] {
        let (report, errors) = checked_task_report(&invalid, &schema, historical).unwrap();
        assert!(report.is_null(), "{report:?}");
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(errors[0].starts_with("$.artifacts[0].kind:"), "{errors:?}");

        let (report, errors) = checked_task_report(&fenced, &schema, historical).unwrap();
        assert_eq!(*report, valid);
        assert!(errors.is_empty(), "{errors:?}");
    }
}

#[test]
fn canary_verifies_the_extracted_task_report() {
    let s = scratch("canary-report");
    let request = json!({
        "schema_version": 1,
        "provider": "claude_code",
        "intent": "bootstrap_canary",
        "model": "sonnet",
        "task": "Inspect the subnode",
        "target": {
            "role": "sub",
            "transport": "ssh",
            "host": "sub.invalid",
            "ssh_user": "tester",
            "work_dir": "/srv/ws"
        },
        "capabilities": ["read", "execute"],
        "timeout_seconds": 600,
        "max_turns": 10
    });
    write(&s.0.join("r.json"), &request.to_string());
    let mut result = json!({
        "status": "completed",
        "exit_code": 0,
        "provider": "claude_code",
        "model_requested": "sonnet"
    });

    for (output, status, error_path) in [
        (
            format!("```json\n{}\n```", report_fixture("other")),
            "PASS",
            None,
        ),
        (
            format!("```json\n{}\n```", report_fixture("manifest")),
            "unproven",
            Some("$.artifacts[0].kind:"),
        ),
        ("not json".into(), "unproven", Some("$: expected type")),
    ] {
        result["output"] = Value::from(output);
        write(&s.0.join("s.json"), &result.to_string());
        let out = launch(
            &s.0,
            "bootstrap_canary.sh",
            &["--verify-request", "r.json", "--verify-result", "s.json"],
        );
        assert_eq!(out.status.code(), Some(4), "{}", text(&out.stderr));
        let verification: Value =
            agent_runtime_support::serde_json::from_slice(&out.stdout).unwrap();
        let report = &verification["task_report"];
        assert_eq!(report["status"], status, "{verification}");
        let errors = report["schema_errors"].as_array().unwrap();
        if let Some(path) = error_path {
            assert_eq!(errors.len(), 1, "{errors:?}");
            assert!(errors[0].as_str().unwrap().starts_with(path), "{errors:?}");
        } else {
            assert!(errors.is_empty(), "{errors:?}");
        }
    }
}

/// What a `--no-runtime-block` render reads from its tree, relative to the root: the scripts directory (the launcher's
/// home, the campaign tools, host safety and node blackbox files), the sub templates, the document skeletons, the Rust
/// runtime reference and the campaign skeleton.
const FIXTURE_COPIES: [&str; 6] = [
    "skills/terraforming_node/scripts",
    "skills/terraforming_node/sub_node",
    "skills/terraforming_node/templates",
    "skills/terraforming_node/references/install/rust_runtime.md",
    "campaigns/README.md",
    "campaigns/_template",
];

/// Copies `rel` (a file or a directory) from this checkout to `dst_root/rel`, returning the copied files' relative paths.
fn copy_from_checkout(rel: &str, dst_root: &Path) -> Vec<String> {
    let src = root().join(rel);
    let meta = std::fs::symlink_metadata(&src).unwrap_or_else(|e| panic!("{}: {e}", src.display()));
    if meta.is_file() {
        let dst = dst_root.join(rel);
        std::fs::create_dir_all(dst.parent().unwrap()).unwrap();
        std::fs::copy(&src, &dst).unwrap_or_else(|e| panic!("copy {}: {e}", src.display()));
        return vec![rel.to_string()];
    }
    assert!(
        meta.is_dir(),
        "{} is neither a file nor a directory",
        src.display()
    );
    let mut names: Vec<String> = std::fs::read_dir(&src)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
        .iter()
        .flat_map(|n| copy_from_checkout(&format!("{rel}/{n}"), dst_root))
        .collect()
}

/// A tree to render from: `repo/` with [`FIXTURE_COPIES`] and `rules/strategy.topology.md` declaring `topology`,
/// and `tracked.txt` beside it naming the copied files (the render's `--tracked-list`; the fixture has no git index).
struct Fixture {
    s: Scratch,
    ctx: Ctx,
    tracked: PathBuf,
}

fn fixture(tag: &str, topology: &str) -> Fixture {
    let s = scratch(tag);
    let repo = s.0.join("repo");
    let mut copied: Vec<String> = FIXTURE_COPIES
        .iter()
        .flat_map(|rel| copy_from_checkout(rel, &repo))
        .collect();
    let rules = "rules/strategy.topology.md";
    write(&repo.join(rules), &format!("# fixture constitution layer\n\n**topology: {topology}** · layer: topology · written by sub_assembly_contract\n"));
    copied.push(rules.to_string());
    let tracked = s.0.join("tracked.txt");
    write(&tracked, &(copied.join("\n") + "\n"));
    let here = repo.join("skills/terraforming_node/scripts");
    let ctx = Ctx {
        here: here.display().to_string(),
        repo: repo.display().to_string(),
    };
    Fixture { s, ctx, tracked }
}

impl Fixture {
    /// `render_sub_env --topology T --manifest M --out O --no-runtime-block --tracked-list <fixture list>`.
    fn render(&self, topology: &str, main: &Path, out: &Path) -> i32 {
        let argv: Vec<String> = [
            "--topology",
            topology,
            "--manifest",
            main.to_str().unwrap(),
            "--out",
            out.to_str().unwrap(),
            "--no-runtime-block",
            "--tracked-list",
            self.tracked.to_str().unwrap(),
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        run_with(&self.ctx, &argv)
    }
}

/// A main manifest the renderer accepts (the fields its placeholders need), for `topology`.
fn render_main_manifest(topology: &str) -> String {
    format!("topology: {topology}\ncpu_arch: \"aarch64\"\ncuda_version: \"132\"\ngpus_per_node: 1\ngpu_model: \"TEST-GPU\"\nnas_model_path: /srv/test-models\nmodel_source: nas\ninterconnect:\n  type: RoCE v2\n  hca_devices: [testhca0, testhca1]\n  gid_index: 3\n  socket_iface: testif0\n  mtu: 9000\n  bandwidth_gbps: 200\n  platform_preset: test-preset\nnodes:\n  - role: main\n    host: main.invalid\n    ssh_user: tester\n    work_dir: /srv/tester/ws\n  - role: sub\n    host: sub.invalid\n    ssh_user: tester\n    work_dir: /srv/tester/ws\n")
}

/// The topology other than `t`.
fn other_topology(t: &str) -> &'static str {
    match t {
        "single" => "multi",
        "multi" => "single",
        other => panic!("{other} is neither single nor multi"),
    }
}

/// The render, for a tree whose rules declare `single` and for one whose rules declare `multi` (plan_26120914 F3: one flow).
/// Both topologies: no manifest is delivered (the sub assembles its own), the main values file is
/// (`output/<topology>/sub_main_values.yaml`: the main facts the sub cannot measure, no secret), and `--topology` of the other
/// topology is refused (exit 5, the TOPOLOGY_RULES_MISMATCH stop, nothing written).
/// single: no main hardware fact is written into the sub's identity (the placeholders point at the sub's own manifest).
/// multi: the identity carries the main manifest's hardware (the main confirms a multi sub only when it is homogeneous).
#[test]
fn render_follows_the_trees_topology_and_delivers_the_values_file() {
    for t in ["single", "multi"] {
        let f = fixture("bootstrap", t);
        let main = f.s.0.join("manifest.yaml");
        write(&main, &render_main_manifest(t));
        let wrong = other_topology(t);
        let refused_out = f.s.0.join("out-refused");
        assert_eq!(
            f.render(wrong, &main, &refused_out),
            5,
            "--topology {wrong} on a {t} tree"
        );
        assert!(
            !refused_out.exists(),
            "{t}: a refused render writes nothing"
        );
        let o = f.s.0.join("out");
        assert_eq!(f.render(t, &main, &o), 0, "{t}");
        assert!(
            !o.join("output").join(t).join("manifest.yaml").exists(),
            "{t}: no manifest is delivered"
        );
        let delivered_rules =
            std::fs::read_to_string(o.join("rules/strategy.topology.md")).unwrap();
        assert!(
            delivered_rules.contains(&format!("**topology: {t}**")),
            "{t}: the tree's own rules are delivered: {delivered_rules}"
        );
        let values =
            std::fs::read_to_string(o.join("output").join(t).join("sub_main_values.yaml")).unwrap();
        assert!(
            values.contains("nas_model_path: /srv/test-models"),
            "{t}: {values}"
        );
        assert!(values.contains("role: sub"), "{t}: {values}");
        assert!(values.contains(&format!("topology: {t}")), "{t}: {values}");
        assert!(
            values.contains("socket_iface: testif0"),
            "{t}: the interconnect travels in the values file: {values}"
        );
        assert!(
            !values.contains("gpu_model"),
            "{t}: main hardware facts are not in the values file: {values}"
        );
        assert_eq!(std::fs::read_to_string(o.join("CLAUDE.md")).unwrap(), "@AGENTS.md\n");
        let identity = std::fs::read_to_string(o.join("AGENTS.md")).unwrap();
        if t == "single" {
            assert!(
                !identity.contains("TEST-GPU"),
                "the main's GPU model is not written into the sub identity"
            );
        } else {
            assert!(
                identity.contains("TEST-GPU"),
                "multi: the homogeneous main's GPU model is the sub's"
            );
        }
    }
}

/// The main's supervision command: a matching report yields the confirmation record (exit 0); a differing field is exit 1 and named;
/// a missing input is usage (exit 2). The confirmation time is an input.
#[test]
fn verify_sub_assembly_confirms_by_value_comparison() {
    let s = scratch("verify");
    let main = s.0.join("manifest.yaml");
    write(
        &main,
        &render_main_manifest("single").replace(
            "    host: sub.invalid\n",
            "    host: sub.invalid\n    hw_verified: true\n",
        ),
    );
    let report = s.0.join("report.json");
    let peer = s.0.join("peer.json");
    let summary_body = |driver: &str| {
        format!("{{\"self_role\":\"sub\",\"topology\":\"single\",\"gpus_per_node\":1,\"gpu_model\":\"SUB-GPU\",\"driver_version\":\"{driver}\",\"cuda_version\":\"132\",\"terraforming\":{{\"complete\":true,\"branch_verified\":true,\"issued_by\":\"sub\"}}}}")
    };
    let relay_report = |extra: &str| {
        format!("{{\"task_id\":\"t1\",\"context_id\":\"c1\",\"turn\":1,\"phase\":\"inspect\",\"status\":\"completed\",\"node_id\":\"sub\",\"self_verification\":{{\"checks_run\":[\"identity\"]}}{extra}}}")
    };
    // The relay stores each attempt as {attempt, control, raw_output, report}; --verify-sub-assembly takes that stored file as it is.
    let stored = |report: &str| {
        format!("{{\"attempt\":1,\"control\":{{}},\"raw_output\":\"\",\"report\":{report}}}")
    };
    let summary = |driver: &str| {
        stored(&relay_report(&format!(
            ",\"assembly_summary\":{}",
            summary_body(driver)
        )))
    };
    write(&peer, "{\"homogeneity\":{\"peer\":{\"gpu_model\":\"SUB-GPU\",\"gpus_per_node\":1,\"cuda\":\"13.2\",\"driver\":\"580.0.1\"}}}");
    let run = |extra: &[&str]| {
        let mut args = vec![
            "--verify-sub-assembly",
            report.to_str().unwrap(),
            "--manifest",
            main.to_str().unwrap(),
            "--peer-facts",
            peer.to_str().unwrap(),
        ];
        args.extend_from_slice(extra);
        launch(&s.0, "render_sub_env.sh", &args)
    };
    write(&report, &summary("580.0.1"));
    let relay_schema = terraforming_main::agent_control::load_schema(
        &skill().join("sub_node/task-report.schema.json"),
    )
    .unwrap();
    let stored_file: agent_runtime_support::serde_json::Value =
        agent_runtime_support::serde_json::from_slice(&std::fs::read(&report).unwrap()).unwrap();
    let parsed = stored_file
        .get("report")
        .expect("stored attempt has a report");
    assert_eq!(
        terraforming_main::agent_control::schema_violations(parsed, &relay_schema, "$"),
        Vec::<String>::new(),
        "the verify input is a report the relay's own schema validation accepts"
    );
    let ok = run(&["--confirmed-at", "2026-11-22T13:40:00Z"]);
    assert_eq!(ok.status.code(), Some(0), "{}", text(&ok.stderr));
    let record = text(&ok.stdout);
    assert!(
        record.contains("\"confirmed_by\": \"main\"") && record.contains("2026-11-22T13:40:00Z"),
        "{record}"
    );
    write(&report, &summary("999.9.9"));
    let bad = run(&["--confirmed-at", "2026-11-22T13:40:00Z"]);
    assert_eq!(bad.status.code(), Some(1), "{}", text(&bad.stderr));
    assert!(
        text(&bad.stderr).contains("driver_version"),
        "{}",
        text(&bad.stderr)
    );
    assert_eq!(
        text(&bad.stdout),
        "",
        "a mismatch produces no confirmation record"
    );
    write(&report, &summary_body("580.0.1"));
    let bare = run(&["--confirmed-at", "2026-11-22T13:40:00Z"]);
    assert_eq!(
        bare.status.code(),
        Some(2),
        "a bare summary is not a stored relay attempt: {}",
        text(&bare.stderr)
    );
    assert_eq!(
        text(&bare.stdout),
        "",
        "no confirmation record for an input outside the stored shape"
    );
    write(
        &report,
        &stored(&format!(
            "{{\"assembly_summary\":{},\"task_id\":\"t1\"}}",
            summary_body("580.0.1")
        )),
    );
    let off_schema = run(&["--confirmed-at", "2026-11-22T13:40:00Z"]);
    assert_eq!(
        off_schema.status.code(),
        Some(2),
        "a report missing the schema's required fields is not confirmed: {}",
        text(&off_schema.stderr)
    );
    assert_eq!(text(&off_schema.stdout), "");
    write(&report, &stored(&relay_report("")));
    let missing = run(&["--confirmed-at", "2026-11-22T13:40:00Z"]);
    assert_eq!(missing.status.code(), Some(2), "{}", text(&missing.stderr));
    assert!(
        text(&missing.stderr).contains("assembly_summary"),
        "{}",
        text(&missing.stderr)
    );
    assert_eq!(
        text(&missing.stdout),
        "",
        "no confirmation record without the summary"
    );
    write(&report, &summary("580.0.1"));
    assert_eq!(
        run(&[]).status.code(),
        Some(2),
        "the confirmation time is required"
    );
}

/// A sub manifest shape with addresses and a dotted version, written by the YAML writer the sub's assembly and the main's
/// values file use: `netconsole::manifest_host` (it strips only `"`) reads the address back unquoted, so the cross-streaming
/// install still matches the route it finds.
#[test]
fn written_manifests_keep_addresses_readable_to_the_netconsole_reader() {
    use agent_runtime_support::serde_json::json;
    use terraforming_main::hostsafety::netconsole::manifest_host;
    let assembled = json!({
        "self_role": "sub", "topology": "single", "vllm_version": "0.31.0", "cuda_version": "13.2",
        "nodes": [{"role": "main", "host": "192.0.2.1"}, {"role": "sub", "host": "192.0.2.2"}],
    });
    let text = agent_runtime_support::yaml::to_block_text(&assembled);
    assert_eq!(
        manifest_host(&text, "main").as_deref(),
        Some("192.0.2.1"),
        "{text}"
    );
    assert_eq!(
        manifest_host(&text, "sub").as_deref(),
        Some("192.0.2.2"),
        "{text}"
    );
    let s = scratch("values-ip");
    let main = s.0.join("manifest.yaml");
    write(
        &main,
        &render_main_manifest("single")
            .replace("main.invalid", "192.0.2.1")
            .replace("sub.invalid", "192.0.2.2"),
    );
    let values =
        terraforming_main::sub_supervision::values_file_text(main.to_str().unwrap(), "single")
            .unwrap();
    assert_eq!(
        manifest_host(&values, "main").as_deref(),
        Some("192.0.2.1"),
        "{values}"
    );
    assert_eq!(
        manifest_host(&values, "sub").as_deref(),
        Some("192.0.2.2"),
        "{values}"
    );
}

/// A main manifest whose anchors alias one another into a value far deeper than the reader's cap (a small file) ends the
/// values file the way a malformed manifest does: the same refusal, no crash.
#[test]
fn an_alias_chain_manifest_fails_the_values_file_like_malformed_yaml() {
    let s = scratch("values-chain");
    let main = s.0.join("manifest.yaml");
    let wrap = |inner: &str| format!("{}{inner}{}", "[".repeat(200), "]".repeat(200));
    let mut chain = format!("topology: single\na0: &a0 {}\n", wrap("1"));
    for n in 1..90 {
        chain.push_str(&format!("a{n}: &a{n} {}\n", wrap(&format!("*a{}", n - 1))));
    }
    write(&main, &chain);
    let chained =
        terraforming_main::sub_supervision::values_file_text(main.to_str().unwrap(), "single");
    write(&main, "topology: single\nnodes: [\n");
    let malformed =
        terraforming_main::sub_supervision::values_file_text(main.to_str().unwrap(), "single");
    assert!(malformed.is_err(), "{malformed:?}");
    assert_eq!(chained, malformed);
}

/// The manifest the sub writes for itself (`scan_node --assemble-sub-manifest` → the YAML writer) carries the top-level
/// `self_role: sub` line `node_identity.sh --resolve` reads: it prints `sub` (without the line the `- role: main` item would make
/// the sub `main`). Both topologies, from the values file the render delivers for each.
#[test]
fn the_self_assembled_manifest_resolves_as_sub() {
    struct Hour;
    impl role_contract::scan_node_manifest::Clock for Hour {
        fn local_hour(&self) -> String {
            "2026120915".to_owned()
        }
    }
    for t in ["single", "multi"] {
        let f = fixture("selfrole", t);
        let main = f.s.0.join("manifest.yaml");
        write(&main, &render_main_manifest(t));
        let o = f.s.0.join("out");
        assert_eq!(f.render(t, &main, &o), 0, "{t}");
        let values_path = o.join("output").join(t).join("sub_main_values.yaml");
        let values = role_contract::load::load_yaml_at(&values_path).expect("values file");
        let hw = json!({"cpu_arch": "aarch64", "gpu_model": "TEST-GPU", "gpus_per_node": 1, "cuda": "13.2", "driver": "580.0.1"});
        let manifest = role_contract::sub_assembly::assemble_sub_manifest(&values, &hw, &Hour)
            .expect("assembly");
        let body = agent_runtime_support::yaml::to_block_text(&manifest);
        assert_eq!(
            body.lines().find(|l| l.starts_with("self_role:")),
            Some("self_role: sub"),
            "{t}: {body}"
        );
        assert_eq!(
            body.lines().find(|l| l.starts_with("topology:")),
            Some(format!("topology: {t}").as_str()),
            "{t}"
        );
        write(&o.join("output").join(t).join("manifest.yaml"), &body);
        let resolved = Command::new("bash")
            .arg(skill().join("scripts/node_blackbox/node_identity.sh"))
            .args(["--resolve", "--repo", o.to_str().unwrap()])
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert_eq!(
            (resolved.status.code(), text(&resolved.stdout).trim().to_string()),
            (Some(0), "sub".to_string()),
            "{t}: {}",
            text(&resolved.stderr)
        );
    }
}

/// `render_sub_env.sh --help` shows the `--verify-sub-assembly` entry with the same usage text that entry prints when
/// it is called without its arguments (plan_26120910 step 4 · one text, two readers).
#[test]
fn render_sub_env_help_shows_the_verify_entry() {
    let s = scratch("help");
    let help = launch(&s.0, "render_sub_env.sh", &["--help"]);
    assert_eq!(help.status.code(), Some(0), "{}", text(&help.stderr));
    let bare = launch(&s.0, "render_sub_env.sh", &["--verify-sub-assembly"]);
    assert_eq!(bare.status.code(), Some(2), "{}", text(&bare.stderr));
    let usage = text(&bare.stderr);
    let usage = usage
        .trim()
        .strip_prefix("[verify-sub-assembly] ")
        .unwrap_or_else(|| panic!("{usage}"));
    assert!(usage.starts_with("usage: render_sub_env.sh --verify-sub-assembly "), "{usage}");
    assert!(text(&help.stdout).contains(usage), "{}", text(&help.stdout));
}

/// multi through the same supervision command: the main's own scan envelope of the sub must carry its hard homogeneity judgement
/// (`multi:homogeneity-hard`, `verified: true`); a bare peer measurement is a mismatch named `homogeneity` (exit 1, no record).
#[test]
fn verify_sub_assembly_needs_the_homogeneity_judgement_for_multi() {
    let s = scratch("verify-multi");
    let main = s.0.join("manifest.yaml");
    write(
        &main,
        &render_main_manifest("multi").replace(
            "    host: sub.invalid\n",
            "    host: sub.invalid\n    hw_verified: true\n",
        ),
    );
    let report = s.0.join("report.json");
    write(&report, "{\"attempt\":1,\"control\":{},\"raw_output\":\"\",\"report\":{\"task_id\":\"t1\",\"context_id\":\"c1\",\"turn\":1,\"phase\":\"inspect\",\"status\":\"completed\",\"node_id\":\"sub\",\"self_verification\":{\"checks_run\":[\"identity\"]},\"assembly_summary\":{\"self_role\":\"sub\",\"topology\":\"multi\",\"gpus_per_node\":1,\"gpu_model\":\"TEST-GPU\",\"driver_version\":\"580.0.1\",\"cuda_version\":\"132\",\"terraforming\":{\"complete\":true,\"branch_verified\":true,\"issued_by\":\"sub\"}}}}");
    let peer_hw = "\"peer\":{\"gpu_model\":\"TEST-GPU\",\"gpus_per_node\":1,\"cuda\":\"13.2\",\"driver\":\"580.0.1\"}";
    let run = |peer_body: &str| {
        let peer = s.0.join("peer.json");
        write(&peer, peer_body);
        launch(
            &s.0,
            "render_sub_env.sh",
            &[
                "--verify-sub-assembly",
                report.to_str().unwrap(),
                "--manifest",
                main.to_str().unwrap(),
                "--peer-facts",
                peer.to_str().unwrap(),
                "--confirmed-at",
                "2026-12-09T15:00:00Z",
            ],
        )
    };
    let ok = run(&format!("{{\"homogeneity\":{{\"verified\":true,\"verified_rule\":\"multi:homogeneity-hard\",{peer_hw}}}}}"));
    assert_eq!(ok.status.code(), Some(0), "{}", text(&ok.stderr));
    assert!(text(&ok.stdout).contains("\"topology\": \"multi\""), "{}", text(&ok.stdout));
    let bare = run(&format!("{{\"homogeneity\":{{{peer_hw}}}}}"));
    assert_eq!(bare.status.code(), Some(1), "{}", text(&bare.stderr));
    assert!(text(&bare.stderr).contains("homogeneity"), "{}", text(&bare.stderr));
    assert_eq!(text(&bare.stdout), "", "no confirmation record");
}
