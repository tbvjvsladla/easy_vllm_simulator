//! What the main and the sub read from `render_sub_env` once the sub assembles its own manifest (evs-rust-261122 b0a):
//! the bootstrap render's values file, the main's supervision command `--verify-sub-assembly`, and the sub manifest that
//! is delivered only when it is sub-issued and main-confirmed. Observed behaviour only: exit codes, the stdout record,
//! the files the render writes. No external command is needed; the renderer and `node_identity.sh` run from this build.

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

/// `.claude/skills/terraforming_node` (this crate is its `rust/`).
fn skill() -> PathBuf {
    std::fs::canonicalize(Path::new(env!("CARGO_MANIFEST_DIR")).join("..")).unwrap()
}

/// The repository root (`.claude/skills/terraforming_node` → three levels up).
fn root() -> PathBuf {
    skill().join("../../..").canonicalize().unwrap()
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
    Path::new(env!("CARGO_BIN_EXE_relay")).parent().unwrap().to_path_buf()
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

/// The topology this checkout's constitution declares (`**topology: <t>**`), the one render_sub_env lets through here.
fn rules_topology() -> String {
    let rules = std::fs::read_to_string(root().join(".claude/rules/strategy.topology.md")).unwrap();
    let head = "**topology: ";
    let at = rules.find(head).expect("the rules' topology header") + head.len();
    rules[at..].split("**").next().unwrap().trim().to_string()
}

/// A main manifest the renderer accepts (the fields its placeholders need), for `topology`.
fn render_main_manifest(topology: &str) -> String {
    format!("topology: {topology}\ncpu_arch: \"aarch64\"\ncuda_version: \"132\"\ngpus_per_node: 1\ngpu_model: \"TEST-GPU\"\nnas_model_path: /srv/test-models\nmodel_source: nas\ninterconnect:\n  type: RoCE v2\n  hca_devices: [testhca0, testhca1]\n  gid_index: 3\n  socket_iface: testif0\n  mtu: 9000\n  bandwidth_gbps: 200\n  platform_preset: test-preset\nnodes:\n  - role: main\n    host: main.invalid\n    ssh_user: tester\n    work_dir: /srv/tester/ws\n  - role: sub\n    host: sub.invalid\n    ssh_user: tester\n    work_dir: /srv/tester/ws\n")
}

/// A sub manifest as the sub assembles it and the main confirms it, for `topology`.
fn sub_manifest(topology: &str) -> String {
    format!("self_role: sub\ntopology: {topology}\ncpu_arch: aarch64\ngpus_per_node: 1\ngpu_model: SUB-GPU\nmodel_source: managed\nnas_model_path: /srv/test-models\nterraforming:\n  complete: true\n  branch_verified: true\n  issued_by: sub\n  confirmed_by: main\n  confirmed_at: '2026-11-22T13:40:00Z'\nnodes:\n  - role: main\n    host: main.invalid\n  - role: sub\n    host: sub.invalid\n")
}

/// The topology other than `t`.
fn other_topology(t: &str) -> &'static str {
    match t {
        "single" => "multi",
        "multi" => "single",
        other => panic!("the checkout's rules declare {other}, neither single nor multi"),
    }
}

/// The render without a sub manifest, for the topology this checkout's rules declare (render_sub_env reads the rules at
/// `.claude/rules/strategy.topology.md` and finds the repository from its launcher's path, src/render_sub_env.rs:355-367).
/// Both topologies: the main manifest is not delivered, and `--topology` of the other topology is refused (exit 5, nothing written).
/// single: the bootstrap render delivers the main values file (`output/single/sub_main_values.yaml`: the main facts the sub cannot
/// measure, no secret) and writes no main hardware fact into the sub's identity (the placeholders point at the sub's own manifest).
/// multi: there is no bootstrap (src/render_sub_env.rs:649), so no values file, and the identity carries the main manifest's hardware.
#[test]
fn render_without_a_sub_manifest_follows_the_checkouts_topology() {
    let t = rules_topology();
    let s = scratch("bootstrap");
    let main = s.0.join("manifest.yaml");
    write(&main, &render_main_manifest(&t));
    // an explicit sub manifest path that does not exist is "no sub manifest" (src/render_sub_env.rs:1839-1842): the
    // render does not look at `output/<topology>/sub_manifest.yaml` of the repository
    let absent_sub = s.0.join("no-sub-manifest.yaml");
    let render = |topology: &str, out: &Path| {
        launch(
            &s.0,
            "render_sub_env.sh",
            &[
                "--topology", topology, "--manifest", main.to_str().unwrap(), "--sub-manifest", absent_sub.to_str().unwrap(), "--out",
                out.to_str().unwrap(), "--no-runtime-block",
            ],
        )
    };
    let wrong = other_topology(&t);
    let refused_out = s.0.join("out-refused");
    let refused = render(wrong, &refused_out);
    assert_eq!(refused.status.code(), Some(5), "--topology {wrong} on a {t} checkout: {}", text(&refused.stderr));
    assert!(text(&refused.stderr).contains("TOPOLOGY_RULES_MISMATCH"), "{}", text(&refused.stderr));
    assert!(!refused_out.exists(), "a refused render writes nothing");
    let o = s.0.join("out");
    let out = render(&t, &o);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert!(!o.join("output").join(&t).join("manifest.yaml").exists(), "the main manifest is not delivered, and no sub manifest exists yet");
    let values = o.join("output").join(&t).join("sub_main_values.yaml");
    let identity = std::fs::read_to_string(o.join("CLAUDE.md")).unwrap();
    if t == "single" {
        let values = std::fs::read_to_string(&values).unwrap();
        assert!(values.contains("nas_model_path: /srv/test-models"), "{values}");
        assert!(values.contains("role: sub"), "{values}");
        assert!(!values.contains("gpu_model"), "main hardware facts are not in the values file: {values}");
        assert!(!identity.contains("TEST-GPU"), "the main's GPU model is not written into the sub identity");
    } else {
        assert!(!values.exists(), "only the single bootstrap render delivers a values file");
        assert!(identity.contains("TEST-GPU"), "without a bootstrap the sub identity carries the main manifest's GPU model");
    }
}

/// The main's supervision command: a matching report yields the confirmation record (exit 0); a differing field is exit 3 and named;
/// a missing input is usage (exit 2). The confirmation time is an input.
#[test]
fn verify_sub_assembly_confirms_by_value_comparison() {
    let s = scratch("verify");
    let main = s.0.join("manifest.yaml");
    write(
        &main,
        &render_main_manifest("single").replace("    host: sub.invalid\n", "    host: sub.invalid\n    hw_verified: true\n"),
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
    let stored = |report: &str| format!("{{\"attempt\":1,\"control\":{{}},\"raw_output\":\"\",\"report\":{report}}}");
    let summary = |driver: &str| stored(&relay_report(&format!(",\"assembly_summary\":{}", summary_body(driver))));
    write(&peer, "{\"homogeneity\":{\"peer\":{\"gpu_model\":\"SUB-GPU\",\"gpus_per_node\":1,\"cuda\":\"13.2\",\"driver\":\"580.0.1\"}}}");
    let run = |extra: &[&str]| {
        let mut args = vec!["--verify-sub-assembly", report.to_str().unwrap(), "--manifest", main.to_str().unwrap(), "--peer-facts", peer.to_str().unwrap()];
        args.extend_from_slice(extra);
        launch(&s.0, "render_sub_env.sh", &args)
    };
    write(&report, &summary("580.0.1"));
    let relay_schema = terraforming_runtime::agent_control::load_schema(&skill().join("sub_node/task-report.schema.json")).unwrap();
    let stored_file = agent_runtime_support::pyjson::loads(&std::fs::read_to_string(&report).unwrap()).unwrap();
    let parsed = match stored_file.peel() {
        agent_runtime_support::pyvalue::PyValue::Dict(map) => map.get("report").cloned().expect("stored attempt has a report"),
        other => panic!("stored attempt is not an object: {other:?}"),
    };
    assert_eq!(
        terraforming_runtime::agent_control::schema_violations(&parsed, &relay_schema, "$"),
        Vec::<String>::new(),
        "the verify input is a report the relay's own schema validation accepts"
    );
    let ok = run(&["--confirmed-at", "2026-11-22T13:40:00Z"]);
    assert_eq!(ok.status.code(), Some(0), "{}", text(&ok.stderr));
    let record = text(&ok.stdout);
    assert!(record.contains("\"confirmed_by\": \"main\"") && record.contains("2026-11-22T13:40:00Z"), "{record}");
    write(&report, &summary("999.9.9"));
    let bad = run(&["--confirmed-at", "2026-11-22T13:40:00Z"]);
    assert_eq!(bad.status.code(), Some(3), "{}", text(&bad.stderr));
    assert!(text(&bad.stderr).contains("driver_version"), "{}", text(&bad.stderr));
    assert_eq!(text(&bad.stdout), "", "a mismatch produces no confirmation record");
    write(&report, &summary_body("580.0.1"));
    let bare = run(&["--confirmed-at", "2026-11-22T13:40:00Z"]);
    assert_eq!(bare.status.code(), Some(3), "a bare summary is not a stored relay attempt: {}", text(&bare.stderr));
    assert_eq!(text(&bare.stdout), "", "no confirmation record for an input outside the stored shape");
    write(&report, &stored(&format!("{{\"assembly_summary\":{},\"task_id\":\"t1\"}}", summary_body("580.0.1"))));
    let off_schema = run(&["--confirmed-at", "2026-11-22T13:40:00Z"]);
    assert_eq!(off_schema.status.code(), Some(3), "a report missing the schema's required fields is not confirmed: {}", text(&off_schema.stderr));
    assert_eq!(text(&off_schema.stdout), "");
    write(&report, &stored(&relay_report("")));
    let missing = run(&["--confirmed-at", "2026-11-22T13:40:00Z"]);
    assert_eq!(missing.status.code(), Some(3), "{}", text(&missing.stderr));
    assert!(text(&missing.stderr).contains("assembly_summary"), "{}", text(&missing.stderr));
    assert_eq!(text(&missing.stdout), "", "no confirmation record without the summary");
    write(&report, &summary("580.0.1"));
    assert_eq!(run(&[]).status.code(), Some(2), "the confirmation time is required");
}

/// The sub's manifest reaches the sub through render_sub_env: `--topology T --manifest M --sub-manifest S --out O
/// --no-runtime-block` refuses a sub manifest whose `self_role` is not `sub`, or that the main did not issue-confirm the
/// sub way (`issued_by: main`), and writes S unchanged to `O/output/T/manifest.yaml` otherwise. Its top-level `self_role: sub`
/// line is what `node_identity.sh --resolve --repo O` reads: it prints `sub`.
#[test]
fn render_sub_env_delivers_only_a_sub_issued_sub_manifest() {
    let s = scratch("submanifest");
    let t = rules_topology();
    let main = s.0.join("manifest.yaml");
    write(&main, &render_main_manifest(&t));
    let sub_text = sub_manifest(&t);
    let render = |sub: &Path, out: &Path| {
        launch(
            &s.0,
            "render_sub_env.sh",
            &["--topology", &t, "--manifest", main.to_str().unwrap(), "--sub-manifest", sub.to_str().unwrap(), "--out", out.to_str().unwrap(), "--no-runtime-block"],
        )
    };
    let delivered = |out: &Path| out.join("output").join(&t).join("manifest.yaml");
    for (name, body) in [
        ("sub-main", sub_text.replace("self_role: sub", "self_role: main")),
        ("main-issued", sub_text.replace("issued_by: sub", "issued_by: main")),
    ] {
        let bad = s.0.join(format!("{name}.yaml"));
        write(&bad, &body);
        let out_bad = s.0.join(format!("out-{name}"));
        let out = render(&bad, &out_bad);
        assert!(!matches!(out.status.code(), Some(0) | Some(5)), "{name}: {:?}: {}", out.status, text(&out.stderr));
        assert!(!delivered(&out_bad).exists(), "{name}: a refused sub manifest is not delivered");
    }
    let sub = s.0.join("sub_manifest.yaml");
    write(&sub, &sub_text);
    let o = s.0.join("out");
    let out = render(&sub, &o);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert_eq!(std::fs::read_to_string(delivered(&o)).unwrap(), sub_text, "the sub manifest is delivered as written");
    let resolved = Command::new("bash")
        .arg(skill().join("scripts/node_blackbox/node_identity.sh"))
        .args(["--resolve", "--repo", o.to_str().unwrap()])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!((resolved.status.code(), text(&resolved.stdout).trim()), (Some(0), "sub"), "{}", text(&resolved.stderr));
}
