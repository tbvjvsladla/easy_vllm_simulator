//! What the shells, hooks and other binaries of this repository read from the upstream-runtime executables (evs-rust-261122 c3,
//! decision h13): exit codes, stdout/stderr markers and the files they write. Each test names its callers. The executables run
//! for real in scratch directories and throwaway local git repositories; external commands (`nvidia-smi`, `ss`) are stand-ins
//! on a fake `PATH`, nothing reaches the network, a GPU or sudo, and each test finishes well inside 30 seconds.
//! Message texts are not part of the contract; the exit code, the line shapes and the JSON keys are.

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use agent_runtime_support::json::wire::{self, Record};

/// The repository root (this crate is `.claude/skills/upstream-version-watch/rust/runtime`).
fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../..").canonicalize().unwrap()
}

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        if let Err(e) = std::fs::remove_dir_all(&self.0) {
            if e.kind() != std::io::ErrorKind::NotFound && !std::thread::panicking() {
                panic!("cleanup of {}: {e}", self.0.display());
            }
        }
    }
}

fn scratch(tag: &str) -> Scratch {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let p = loop {
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!("upstream-caller-{tag}-{}-{n}", std::process::id()));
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

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(["-c", "user.email=caller@example.invalid", "-c", "user.name=caller", "-c", "commit.gpgSign=false"])
        .arg("-C")
        .arg(dir)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {}", text(&out.stderr));
    text(&out.stdout)
}

// ---- JSON reading over the native wire reader -------------------------------------------------------------

fn parse(t: &str) -> Record {
    let document = wire::from_str(t).unwrap_or_else(|e| panic!("{e:?}: {t}"));
    Record::decode(document.root())
}

fn get<'a>(v: &'a Record, key: &str) -> Option<&'a Record> {
    match v {
        Record::Object(_) => v.get(key),
        other => panic!("not an object ({other:?}) while reading {key}"),
    }
}

fn at<'a>(v: &'a Record, key: &str) -> &'a Record {
    get(v, key).unwrap_or_else(|| panic!("key {key} missing in {}", v.repr()))
}

fn keys(v: &Record) -> Vec<String> {
    match v {
        Record::Object(m) => m.iter().map(|(k, _)| k.as_str().unwrap().to_owned()).collect(),
        other => panic!("not an object: {other:?}"),
    }
}

fn kind(v: &Record) -> &'static str {
    match v {
        Record::Null => "null",
        Record::Bool(_) => "bool",
        Record::Integer(_) | Record::Float(_) => "number",
        Record::String(_) => "string",
        Record::Array(_) => "array",
        Record::Object(_) => "object",
    }
}

fn string(v: &Record) -> Option<String> {
    match v {
        Record::String(s) => s.as_str().map(str::to_owned),
        _ => None,
    }
}

fn strs(v: &Record) -> Vec<String> {
    match v {
        Record::Array(items) => items.iter().map(|i| string(i).unwrap_or_else(|| panic!("{i:?}"))).collect(),
        other => panic!("not an array: {other:?}"),
    }
}

/// The value with object members in key order, so two objects are equal whatever order their members were written in.
fn canon(v: &Record) -> String {
    match v {
        Record::Object(m) => {
            let mut members: Vec<(&str, String)> = m.iter().map(|(k, val)| (k.as_str().unwrap(), canon(val))).collect();
            members.sort();
            let body: Vec<String> = members.into_iter().map(|(k, val)| format!("{k:?}: {val}")).collect();
            format!("{{{}}}", body.join(", "))
        }
        Record::Array(items) => format!("[{}]", items.iter().map(canon).collect::<Vec<_>>().join(", ")),
        other => other.repr(),
    }
}

fn same(a: &Record, b: &Record) -> bool {
    canon(a) == canon(b)
}

// ---- launchers ---------------------------------------------------------------------------------------------------------

/// This build's executable of a launcher's bin.
fn exe(bin: &str) -> &'static str {
    match bin {
        "budget_preflight" => env!("CARGO_BIN_EXE_budget_preflight"),
        "check_spec_layout" => env!("CARGO_BIN_EXE_check_spec_layout"),
        "check_smoke_model" => env!("CARGO_BIN_EXE_check_smoke_model"),
        "inline_json" => env!("CARGO_BIN_EXE_inline_json"),
        "judge_version_delta" => env!("CARGO_BIN_EXE_judge_version_delta"),
        "node_role_contract" => env!("CARGO_BIN_EXE_node_role_contract"),
        "native_remote" => env!("CARGO_BIN_EXE_native_remote"),
        "regen_build_patches_src" => env!("CARGO_BIN_EXE_regen_build_patches_src"),
        "render_dockerfile" => env!("CARGO_BIN_EXE_render_dockerfile"),
        "resolve_build_track" => env!("CARGO_BIN_EXE_resolve_build_track"),
        "validate_runtime_patch" => env!("CARGO_BIN_EXE_validate_runtime_patch"),
        "slave_forward" => env!("CARGO_BIN_EXE_slave_forward"),
        "sub_runner" => env!("CARGO_BIN_EXE_sub_runner"),
        other => panic!("no bin {other}"),
    }
}

const RUNTIME_BINS: [&str; 11] = [
    "budget_preflight",
    "check_spec_layout",
    "check_smoke_model",
    "inline_json",
    "judge_version_delta",
    "node_role_contract",
    "regen_build_patches_src",
    "render_dockerfile",
    "resolve_build_track",
    "slave_forward",
    "validate_runtime_patch",
];

/// A runtime root (`EASY_VLLM_UPSTREAM_RUNTIME_ROOT`) whose `target/release/<bin>` are this build's executables.
fn runtime_root(s: &Scratch) -> PathBuf {
    let rel = s.0.join("runtime/target/release");
    std::fs::create_dir_all(&rel).unwrap();
    for bin in RUNTIME_BINS {
        std::os::unix::fs::symlink(exe(bin), rel.join(bin)).unwrap();
    }
    s.0.join("runtime")
}

fn launch_in(rt: &Path, cwd: &Path, launcher: &str, args: &[&str], stdin: Option<&str>) -> Output {
    use std::io::Write;
    let mut child = Command::new("bash")
        .arg(root().join(launcher))
        .args(args)
        .env("EASY_VLLM_UPSTREAM_RUNTIME_ROOT", rt)
        .current_dir(cwd)
        .stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    if let Some(input) = stdin {
        child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    }
    child.wait_with_output().unwrap()
}

fn launch(rt: &Path, cwd: &Path, launcher: &str, args: &[&str]) -> Output {
    launch_in(rt, cwd, launcher, args, None)
}

fn scripts(name: &str) -> String {
    format!(".claude/skills/upstream-version-watch/scripts/{name}")
}

const ROLE_LAUNCHER: &str = ".claude/skills/terraforming_node/scripts/node_role_contract.sh";

// ---- inline_json -------------------------------------------------------------------------------------------------------

/// `inline_json`, the readers the entry-point shells run (sync_branches.sh:313-326, sync_to_sub.sh:121,
/// multinode_serve_smoke.sh:67·338·1118·1131·1179, single_serve_down.sh:179, container_inventory.sh:43): their stdout lines and
/// the attestation and serve-proof files.
#[test]
fn inline_json_lines_for_the_shell_consumers() {
    let s = scratch("inline");
    let rt = runtime_root(&s);
    let ij = |args: &[&str], stdin: Option<&str>| {
        let out = launch_in(&rt, &s.0, &scripts("inline_json.sh"), args, stdin);
        (out.status.code(), text(&out.stdout))
    };
    assert_eq!(ij(&["allowed"], Some(r#"{"allowed": true, "reason_codes": []}"#)), (Some(0), "true\n".into()));
    assert_eq!(ij(&["allowed"], Some(r#"{"allowed": false}"#)), (Some(0), "false\n".into()));
    assert_eq!(ij(&["allowed"], Some("not json")), (Some(0), "false\n".into()));
    for (args, code, mode) in [
        (&["gate-unreadable-branches", "promotion", "m.yaml", "3"][..], "SYNC_BRANCHES_GATE_OUTPUT_UNREADABLE", Some("promotion")),
        (&["gate-unreadable-sub"], "SYNC_TO_SUB_GATE_OUTPUT_UNREADABLE", None),
    ] {
        let (rc, out) = ij(args, None);
        assert_eq!(rc, Some(0), "{args:?}");
        let doc = parse(&out);
        assert_eq!(at(&doc, "allowed").repr(), "False");
        assert_eq!(at(&doc, "exit_code").repr(), "2");
        assert_eq!(strs(at(&doc, "reason_codes")), [code]);
        assert_eq!(string(at(&doc, "mode")).as_deref(), mode);
        assert_eq!(kind(at(&doc, "action")), "string");
    }
    let d = r#"{"status": "clean", "basis": "ledger", "base": "0123456789abcdef", "sync_point": {"status": "ok"}, "absorbed": ["a", "b"]}"#;
    assert_eq!(ij(&["divergence-summary"], Some(d)), (Some(0), "clean\tledger\t0123456789ab\tok\t2\n".into()));
    let (_, line) = ij(&["divergence-summary"], Some("{}"));
    assert_eq!(line.trim_end_matches('\n').split('\t').count(), 5, "{line:?}");
    let p = r#"{"verdict": "FAIL", "topology": "single", "reason_codes": ["EXPECT_MISMATCH"], "legs_judged": ["branch", "manifest"], "legs_checked": 2, "reasons": ["r1", "r2"]}"#;
    assert_eq!(ij(&["parity-summary"], Some(p)), (Some(0), "FAIL\tsingle\tEXPECT_MISMATCH\tbranch,manifest(2/4)\nr1\nr2\n".into()));
    assert_eq!(
        ij(&["delivery-source"], Some(r#"{"delivery_plane": {"value": "active", "source": "manifest"}}"#)),
        (Some(0), "manifest\n".into())
    );
    assert_eq!(ij(&["delivery-source"], Some("{}")), (Some(0), "unknown\n".into()));
    let g = r#"{"propagation_scope": {"status": "approved", "topology": "multi", "node_id": "n1", "ssh_host": "h", "work_dir": "/w", "planes": ["a", "b"]}}"#;
    assert_eq!(ij(&["propagation-fields"], Some(g)), (Some(0), "approved\tmulti\tn1\th\t/w\ta,b\n".into()));
    let chat = s.0.join("chat.json");
    let chat_path = chat.to_str().unwrap();
    for (body, line) in [
        (r#"{"choices": [{"message": {"content": " hello "}, "finish_reason": "stop"}]}"#, "content 5 0 stop\n"),
        (r#"{"choices": [{"message": {"content": "", "reasoning_content": "abc"}, "finish_reason": "length"}]}"#, "reasoning-only 0 3 length\n"),
    ] {
        write(&chat, body);
        assert_eq!(ij(&["chat-verdict", chat_path], None), (Some(0), line.into()));
    }
    for (body, word) in [(r#"{"choices": [{"message": {"content": ""}, "finish_reason": "stop"}]}"#, "empty"), ("not json", "unparsable")] {
        write(&chat, body);
        assert_eq!(ij(&["chat-verdict", chat_path], None).1.split(' ').next(), Some(word));
    }
    write(&chat, r#"{"choices": [{"text": " four "}]}"#);
    assert_eq!(ij(&["completions-len", chat_path], None), (Some(0), "4\n".into()));
    let repo = s.0.join("repo");
    let repo_path = repo.to_str().unwrap();
    write(&repo.join("campaigns/ACTIVE"), "camp-1\n");
    write(&repo.join("campaigns/camp-1/campaign.yaml"), r#"{"budgets": {"serve_turns": 7}}"#);
    assert_eq!(ij(&["campaign-budget", repo_path, "serve_turns"], None), (Some(0), "7\n".into()));
    write(&repo.join("campaigns/ACTIVE"), "_bootstrap\n");
    assert_eq!(ij(&["campaign-budget", repo_path, "serve_turns"], None), (Some(0), String::new()));
    let node = s.0.join("node");
    write(&node.join("sessions/s1.json"), r#"{"session_id": "s1", "stopped_utc": null}"#);
    write(&node.join("sessions/s2.json"), r#"{"session_id": "s2", "stopped_utc": "2026-11-18T00:00:00Z"}"#);
    write(&node.join("sessions/s3.json"), r#"{"session_id": "s3", "stopped_utc": null}"#);
    assert_eq!(ij(&["open-sessions", node.to_str().unwrap()], None), (Some(0), "s1\ns3\n".into()));
    let out = Command::new("bash")
        .arg(root().join(scripts("inline_json.sh")))
        .arg("inventory")
        .env("EASY_VLLM_UPSTREAM_RUNTIME_ROOT", &rt)
        .env("REPO", &repo)
        .env("TOPO", "single")
        .env("FILTER", "")
        .env("FMT", "json")
        .env("IMG_RAW", "easy-vllm:x\tsha256:1\t<none>\t2026-11-18\t1GB\n")
        .env("PS_RAW", "")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    let doc = parse(&text(&out.stdout));
    for key in ["schema_version", "topologies", "filter", "images", "running", "referenced_but_absent"] {
        at(&doc, key);
    }
    let proof = s.0.join("serve_proof_c1.json");
    let (rc, _) = ij(
        &["serve-proof", proof.to_str().unwrap(), "cfg", "1", "200", "PASS", "chat.content", "5", "", "0", "stop", "img:1", "mc", ""],
        None,
    );
    assert_eq!(rc, Some(0));
    let doc = parse(&std::fs::read_to_string(&proof).unwrap());
    assert_eq!(string(at(&doc, "kind")).as_deref(), Some("multinode_serve_proof"));
    assert_eq!(at(&doc, "ready").repr(), "True");
    assert_eq!(at(&doc, "health_http").repr(), "200");
    assert_eq!(at(&doc, "content_len").repr(), "5");
    for (verdict, content_len) in [("not_attempted", "None"), ("pass", "0"), ("not-attempted", "0")] {
        let (rc, _) = ij(
            &["serve-proof", proof.to_str().unwrap(), "cfg", "1", "200", verdict, "chat.content", "5", "", "0", "stop", "img:1", "mc", ""],
            None,
        );
        assert_eq!(rc, Some(0), "{verdict}");
        let doc = parse(&std::fs::read_to_string(&proof).unwrap());
        assert_eq!(at(&doc, "content_len").repr(), content_len, "{verdict}: only the canonical words carry a length");
    }
    let rows = s.0.join("rows.tsv");
    write(&rows, "vllm_version\tmain\t0.1.0\t\nvllm_version\tsub\t0.1.0\t0.1.0\n");
    let att = s.0.join("attest/attestation.json");
    std::fs::create_dir_all(att.parent().unwrap()).unwrap();
    let (rc, line) = ij(
        &["attestation-write", att.to_str().unwrap(), "cfg", "img:1", "build", "", rows.to_str().unwrap(), "sf", "main-1", "sub-1"],
        None,
    );
    assert_eq!(rc, Some(0));
    assert_eq!(line.lines().count(), 1, "{line:?}");
    let doc = parse(&std::fs::read_to_string(&att).unwrap());
    assert_eq!(string(at(&doc, "kind")).as_deref(), Some("multinode_node_parity_attestation"));
    assert_eq!(at(&doc, "schema_version").repr(), "2");
    assert_eq!(string(at(&doc, "phase")).as_deref(), Some("build"));
    assert_eq!(at(&doc, "parity_blocking").repr(), "False");
    let checks = match at(&doc, "checks") {
        Record::Array(items) => items.clone(),
        other => panic!("{other:?}"),
    };
    assert_eq!(checks.len(), 2);
    for c in &checks {
        for key in ["axis", "node", "observed", "expected", "phase"] {
            assert_eq!(kind(at(c, key)), "string", "{key}");
        }
    }
    assert_eq!(ij(&["no-such-subcommand"], None).0, Some(2));
}

// ---- budget_preflight --------------------------------------------------------------------------------------------------

/// The `"key": <int>` sed of multinode_serve_smoke.sh:883 on the merged output.
fn sed_int(out: &str, key: &str) -> Option<String> {
    let pat = format!("\"{key}\": ");
    out.lines().find_map(|l| {
        let rest = &l[l.find(&pat)? + pat.len()..];
        let n: String = rest.chars().enumerate().take_while(|(i, c)| c.is_ascii_digit() || (*i == 0 && *c == '-')).map(|(_, c)| c).collect();
        (!n.is_empty()).then_some(n)
    })
}

/// `budget_preflight --json --declared-gmu-yaml … --weights-mib` (2>&1; multinode_serve_smoke.sh:805·929·943, single_serve_up.sh:136·234):
/// exit 0, or exit 4 when the watchdog would reject the declaration; one JSON object whose integer keys the shells read with `sed`;
/// `--render gmu|reasons|summary` reads that JSON on stdin; run_bench.sh:384·396 `--floor-mib --bench-budget-mib` is exit 0 when
/// the bench fits.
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
            .args(["--json", "--declared-gmu-yaml", serve.to_str().unwrap(), "--mem-total-mib", "131072", "--weights-mib", weights])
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
        let doc = parse(&merged);
        for key in ["floor_mib", "arm_ceiling_mib", "overhead_max_mib", "decl_min_ceiling_mib"] {
            assert_eq!(kind(at(&doc, key)), "number", "{key}");
            assert_eq!(sed_int(&merged, key), Some(at(&doc, key).repr()), "{key}: sed reads the same value");
        }
        strs(at(&doc, "reasons"));
        for render in ["gmu", "reasons", "summary"] {
            let out = launch_in(&rt, &s.0, &scripts("budget_preflight.sh"), &["--render", render], Some(&merged));
            assert_eq!(out.status.code(), Some(0), "--render {render}: {}", text(&out.stderr));
            if want == Some(4) && render == "reasons" {
                assert!(!strs(at(&doc, "reasons")).is_empty());
                assert!(!text(&out.stdout).trim().is_empty());
            }
        }
    }
    let out = launch(&rt, &s.0, &scripts("budget_preflight.sh"), &["--manifest", m, "--floor-mib", "30000", "--bench-budget-mib", "10000"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
}

// ---- node_role_contract ------------------------------------------------------------------------------------------------

const SINGLE_WITH_SUB: &str = "topology: single\ngpus_per_node: 1\nterraforming:\n  complete: true\n  branch_verified: true\nnodes:\n  - role: main\n    host: main.invalid\n    ssh_user: u\n    work_dir: /w\n  - role: sub\n    host: sub.invalid\n    ssh_user: u\n    work_dir: /w\n";

/// `node_role_contract evaluate --manifest M --topology T --field F --format value|json` (terraforming `bootstrap_canary.rs`,
/// sync_to_sub.sh) and `--field sub_workspace_shared --repo R` (the sub reinstall instruction, `TN/references/install/sub_agent_env.md:179-182`):
/// exit 0; `json` prints `{"<field>": {"value", "source"}}` or `{"<field>": null}`, `value` prints the bare value (an empty line for
/// null). sync_to_sub.sh compares `delivery_plane` with `active` and splits the `tool_plane` value on every character outside
/// `[A-Za-z0-9-]` into skill names. `sub_workspace_shared` is `shared`, `distinct` or `unknown`, never a path; `--manifest`/`--topology`
/// with it is a usage error (exit 2).
#[test]
fn node_role_contract_evaluate_value_and_json() {
    let s = scratch("role");
    let rt = runtime_root(&s);
    let none = s.0.join("none.yaml");
    write(&none, "topology: single\ngpus_per_node: 1\nterraforming:\n  complete: true\n  branch_verified: true\nnodes: []\n");
    let sub = s.0.join("sub.yaml");
    write(&sub, SINGLE_WITH_SUB);
    let multi = s.0.join("multi.yaml");
    write(&multi, &SINGLE_WITH_SUB.replace("topology: single", "topology: multi"));
    let eval = |m: &Path, topology: &str, field: &str, format: &str| {
        let out = launch(
            &rt,
            &s.0,
            ROLE_LAUNCHER,
            &["evaluate", "--manifest", m.to_str().unwrap(), "--topology", topology, "--field", field, "--format", format],
        );
        assert_eq!(out.status.code(), Some(0), "{field} {format}: {}", text(&out.stderr));
        text(&out.stdout)
    };
    let table: [(&Path, &str, &str, Option<&str>, Option<&str>); 9] = [
        (&none, "single", "delivery_plane", Some("string"), Some("dormant")),
        (&none, "single", "tool_plane", Some("array"), None),
        (&none, "single", "sub_mode", None, None),
        (&sub, "single", "delivery_plane", Some("string"), Some("dormant")),
        (&sub, "single", "tool_plane", Some("array"), None),
        (&sub, "single", "sub_mode", Some("string"), Some("a2a-agent")),
        (&multi, "multi", "delivery_plane", Some("string"), Some("active")),
        (&multi, "multi", "tool_plane", Some("array"), None),
        (&multi, "multi", "sub_mode", Some("string"), Some("ray-worker")),
    ];
    for (m, topology, field, want_kind, want) in table {
        let doc = parse(&eval(m, topology, field, "json"));
        assert_eq!(keys(&doc), [field], "{m:?} {field}");
        let v = at(&doc, field);
        let value = eval(m, topology, field, "value");
        let Some(want_kind) = want_kind else {
            assert_eq!(kind(v), "null", "{m:?} {field}");
            assert_eq!(value.trim_end(), "", "{m:?} {field}: value of null");
            continue;
        };
        assert_eq!(keys(v).len(), 2, "{m:?} {field}: {}", v.repr());
        assert!(!string(at(v, "source")).unwrap_or_default().is_empty(), "{m:?} {field}");
        assert_eq!(kind(at(v, "value")), want_kind, "{m:?} {field}");
        if let Some(w) = want {
            assert_eq!(string(at(v, "value")).as_deref(), Some(w), "{m:?} {field}");
            assert_eq!(value, format!("{w}\n"), "{m:?} {field}: value prints the json value");
        } else {
            let names: Vec<&str> = value.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-')).filter(|t| !t.is_empty()).collect();
            assert_eq!(names, strs(at(v, "value")), "{m:?} {field}: the shell's skill names");
        }
    }
    assert!(strs(at(at(&parse(&eval(&none, "single", "tool_plane", "json")), "tool_plane"), "value")).is_empty());
    assert!(!strs(at(at(&parse(&eval(&sub, "single", "tool_plane", "json")), "tool_plane"), "value")).is_empty());
    let json = eval(&sub, "single", "delivery_plane", "json");
    let source = string(at(at(&parse(&json), "delivery_plane"), "source")).unwrap();
    let out = launch_in(&rt, &s.0, &scripts("inline_json.sh"), &["delivery-source"], Some(&json));
    assert_eq!(text(&out.stdout), format!("{source}\n"));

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
        launch(&rt, &s.0, ROLE_LAUNCHER, &args)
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

/// h11 (evs-rust-261122): the command line of the entry point sync_to_sub.sh and `bootstrap_canary.rs` call. `-h` is exit 0 with
/// the usage on stdout, an unknown option is a usage error (exit 2, nothing on stdout), and `--opt=value` is read like `--opt value`.
#[test]
fn node_role_contract_command_line_h11() {
    let s = scratch("role-cli");
    let rt = runtime_root(&s);
    let m = s.0.join("m.yaml");
    write(&m, SINGLE_WITH_SUB);
    let run = |args: &[&str]| launch(&rt, &s.0, ROLE_LAUNCHER, args);
    for args in [&["-h"][..], &["evaluate", "-h"]] {
        let out = run(args);
        assert_eq!(out.status.code(), Some(0), "{args:?}: {}", text(&out.stderr));
        assert!(!out.stdout.is_empty(), "{args:?}: the help is on stdout");
    }
    let bad = run(&["evaluate", "--no-such-option", "x"]);
    assert_eq!((bad.status.code(), text(&bad.stdout)), (Some(2), String::new()), "{}", text(&bad.stderr));
    let spaced = run(&["evaluate", "--manifest", m.to_str().unwrap(), "--topology", "single", "--field", "sub_mode", "--format", "value"]);
    let manifest = format!("--manifest={}", m.to_str().unwrap());
    let joined = run(&["evaluate", &manifest, "--topology=single", "--field=sub_mode", "--format=value"]);
    assert_eq!(spaced.status.code(), Some(0), "{}", text(&spaced.stderr));
    assert_eq!((joined.status.code(), text(&joined.stdout)), (Some(0), text(&spaced.stdout)), "{}", text(&joined.stderr));
}

// ---- render_dockerfile -------------------------------------------------------------------------------------------------

const CLUSTER_MANIFEST: &str = "topology: multi\ngpus_per_node: 1\ncpu_arch: aarch64\nterraforming:\n  complete: true\n  branch_verified: true\ninterconnect:\n  type: RoCE v2\n  hca_devices: [rocep1s0f1]\n  gid_index: 3\n  socket_iface: enp1s0f1np1\n  mtu: 9000\n  bandwidth_gbps: null\n  platform_preset: dgx-spark-gb10\nnodes:\n  - role: main\n    host: main.invalid\n    ssh_user: u\n    work_dir: /w\n  - role: sub\n    host: sub.invalid\n    ssh_user: u\n    work_dir: /w\n";

fn env_lines(out: &str) -> Vec<(String, String)> {
    out.lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| {
            let (k, v) = l.split_once('=').unwrap_or_else(|| panic!("not KEY=VALUE: {l:?}"));
            assert!(!k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'), "{l:?}");
            (k.to_string(), v.to_string())
        })
        .collect()
}

/// `render_dockerfile --cluster-envfile|--nccl-envfile --manifest M [--out F]` prints or writes an envfile (`KEY=VALUE` lines and `#`
/// comments; sync_to_sub.sh writes `envs/.env.cluster` and `envs/.env.interconnect` from it) and `--env-tier KEY` prints
/// `{"tier", "detail"}` for any key (hint-publisher `a2.rs`). The Flag gate's exit 4 is read by policy-predicates `claims_tf.rs:583-586`.
#[test]
fn render_dockerfile_envfiles_and_env_tier() {
    let s = scratch("render");
    let rt = runtime_root(&s);
    let m = s.0.join("manifest.yaml");
    write(&m, CLUSTER_MANIFEST);
    let rd = |args: &[&str]| launch(&rt, &s.0, &scripts("render_dockerfile.sh"), args);
    let out = rd(&["--cluster-envfile", "--manifest", m.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let cluster = env_lines(&text(&out.stdout));
    assert!(cluster.contains(&("MAX_JOBS".into(), "4".into())), "{cluster:?}");
    assert!(cluster.iter().any(|(k, _)| k == "MASTER_HOST_IP"), "{cluster:?}");
    let out = rd(&["--nccl-envfile", "--manifest", m.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert!(env_lines(&text(&out.stdout)).iter().any(|(k, _)| k == "NCCL_SOCKET_IFNAME"));
    for (flag, name) in [("--nccl-envfile", ".env.interconnect"), ("--cluster-envfile", ".env.cluster")] {
        let file = s.0.join("envs").join(name);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let out = rd(&[flag, "--manifest", m.to_str().unwrap(), "--out", file.to_str().unwrap()]);
        assert_eq!(out.status.code(), Some(0), "{flag}: {}", text(&out.stderr));
        assert!(!env_lines(&std::fs::read_to_string(&file).unwrap()).is_empty(), "{flag}");
    }
    for (key, tier, detail) in [
        ("NCCL_IB_HCA", "env", "string"),
        ("MAX_JOBS", "preset", "string"),
        ("NCCL_DEBUG", "invariant", "null"),
        ("NO_SUCH_KEY_XYZ", "unknown", "null"),
    ] {
        let out = rd(&["--env-tier", key]);
        assert_eq!(out.status.code(), Some(0), "{key}: {}", text(&out.stderr));
        let doc = parse(&text(&out.stdout));
        assert_eq!(keys(&doc).len(), 2, "{key}: {}", doc.repr());
        assert_eq!(string(at(&doc, "tier")).as_deref(), Some(tier), "{key}");
        assert_eq!(kind(at(&doc, "detail")), detail, "{key}");
    }
}

// ---- slave_forward -----------------------------------------------------------------------------------------------------

/// `slave_forward prefix|json --cell-env --project-env --compose [--cluster-env] [--group G]` (multinode_serve_smoke.sh, hint-publisher
/// `a2.rs`·`a3/collect.rs`): `prefix` prints space-separated KEY=VALUE tokens, `json` prints `forwards[]` rows with `key`·`group`·`value`
/// and `sub_recipe`; a refusal is non-zero with `[slave-forward] FAIL(<CODE>): ` on stderr and nothing on stdout.
#[test]
fn slave_forward_prefix_json_and_refusal() {
    let s = scratch("forward");
    let rt = runtime_root(&s);
    let (cell, project, compose, cluster) = (s.0.join("cell.env"), s.0.join("project.env"), s.0.join("compose.yaml"), s.0.join("cluster.env"));
    write(&cell, "CONFIG_FILE=c1\nIMAGE_TAG=easy-vllm:x\nVLLM_REF=v1\nBUILD_JOBS=8\nSLAVE_CONTAINER_NAME=c1-slave\n");
    write(&project, "NAS_MODEL_PATH=/data/models\n");
    write(&cluster, "MASTER_HOST_IP=main.invalid\nSLAVE_HOST_IP=sub.invalid\nRAY_PORT=6379\n");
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
    let doc = parse(&text(&out.stdout));
    let rows = match at(&doc, "forwards") {
        Record::Array(items) => items.clone(),
        other => panic!("{other:?}"),
    };
    assert!(!rows.is_empty(), "{}", doc.repr());
    for r in &rows {
        for key in ["key", "group", "value"] {
            assert_eq!(kind(at(r, key)), "string", "{}", r.repr());
        }
        assert_ne!(string(at(r, "key")).as_deref(), Some("CONFIG_FILE"), "CONFIG_FILE is never forwarded");
    }
    at(&doc, "sub_recipe");
    let names: Vec<String> = rows.iter().map(|r| string(at(r, "key")).unwrap()).collect();
    assert!(names.iter().any(|k| k == "IMAGE_TAG") && names.iter().any(|k| k == "VLLM_REF"), "{names:?}");
    let mut prefix_args = vec!["prefix", "--group", "image_identity,cluster"];
    prefix_args.extend(paths);
    let out = sf(&prefix_args);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let prefix = text(&out.stdout);
    let tokens: Vec<&str> = prefix.split_whitespace().collect();
    assert!(!tokens.is_empty() && tokens.iter().all(|t| t.contains('=')), "{prefix:?}");
    assert!(tokens.contains(&"IMAGE_TAG=easy-vllm:x"), "{prefix:?}");
    let mut bad = vec!["json"];
    bad.extend(paths);
    let absent = s.0.join("absent.yaml");
    bad[6] = absent.to_str().unwrap();
    let out = sf(&bad);
    assert_ne!(out.status.code(), Some(0));
    assert_eq!(text(&out.stdout), "");
    assert!(text(&out.stderr).lines().any(|l| l.starts_with("[slave-forward] FAIL(SF_COMPOSE_ABSENT): ")), "{}", text(&out.stderr));
}

// ---- check_smoke_model -------------------------------------------------------------------------------------------------

/// multinode_serve_smoke.sh·single_serve_up.sh: `check_smoke_model <CONFIG> --repo R --topology T --emit-gate-params` (2>&1) is exit 2
/// when the model is absent on the host root the compose file mounts (no download), and exit 3 when the triplet is missing — before
/// any RAM gate. The shells tell 0, 2 and 7 apart from "anything else".
#[test]
fn check_smoke_model_model_absent_is_exit_2() {
    let s = scratch("smoke");
    let rt = runtime_root(&s);
    let repo = s.0.join("repo");
    let base = repo.join("output/multi");
    let nas = s.0.join("nas");
    std::fs::create_dir_all(&nas).unwrap();
    write(&base.join("configs/cfg1.yaml"), "model: /app/models/org/absent-model\nmax-model-len: 4096\n");
    write(&base.join("docker-compose.yaml"), &format!("services:\n  vllm-master-serve:\n    volumes:\n      - {}:/app/models:ro\n", nas.display()));
    let run = |cfg: &str| {
        let out = Command::new("bash")
            .arg(root().join(scripts("check_smoke_model.sh")))
            .args([cfg, "--repo", repo.to_str().unwrap(), "--topology", "multi", "--emit-gate-params"])
            .env("EASY_VLLM_UPSTREAM_RUNTIME_ROOT", &rt)
            .env_remove("NAS_MODEL_PATH")
            .current_dir(&s.0)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        (out.status.code(), format!("{}{}", text(&out.stdout), text(&out.stderr)))
    };
    let (rc, merged) = run("cfg1");
    assert_eq!(rc, Some(2), "{merged}");
    assert!(!merged.contains("required_mib=") && !merged.contains("BUDGET_PARAMS"), "{merged}");
    let (rc, merged) = run("no-such-config");
    assert_eq!(rc, Some(3), "{merged}");
}

// ---- the sub work tree: regen_build_patches_src, sub_runner, native_remote ---------------------------------------------

/// A sub work tree as sync_to_sub.sh leaves it: the main's delivered ELFs under the directory of `SUB_REMOTE_REL` (the path the
/// main's `native_multinode_serve` runs on the sub; sync_to_sub.sh delivers `sub_runner`, `regen_build_patches_src`, `inline_json`,
/// `native_remote` there). Returns the work tree and that directory relative to it.
fn sub_work_tree(s: &Scratch) -> (PathBuf, String) {
    let rel = upstream_runtime::native_multinode::SUB_REMOTE_REL.strip_suffix("/native_remote").expect("the remote runner sits in the ELF directory").to_string();
    let work = s.0.join("sub-work");
    let dir = work.join(&rel);
    std::fs::create_dir_all(&dir).unwrap();
    for bin in ["sub_runner", "regen_build_patches_src", "inline_json", "native_remote"] {
        let target = match bin {
            "inline_json" => exe("inline_json"),
            "native_remote" => exe("native_remote"),
            "sub_runner" => exe("sub_runner"),
            _ => exe("regen_build_patches_src"),
        };
        std::os::unix::fs::symlink(target, dir.join(bin)).unwrap();
    }
    (work, rel)
}

/// The sub-side call of sync_to_sub.sh (`sub_runner_run`, `sub_run`): `cd '<SUB_WORK_DIR>' && '<ELF dir>/<bin>' <args>` in a shell.
fn sub_call(work: &Path, rel: &str, bin: &str, args: &[&str], stdin: Option<&str>) -> Output {
    use std::io::Write;
    let mut child = Command::new("bash")
        .arg("-c")
        .arg(format!("cd '{}' && '{rel}/{bin}' \"$@\"", work.display()))
        .arg("sub-call")
        .args(args)
        .stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    if let Some(input) = stdin {
        child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    }
    child.wait_with_output().unwrap()
}

fn line_set(out: &str) -> Vec<String> {
    let mut v: Vec<String> = out.lines().filter(|l| !l.is_empty()).map(str::to_string).collect();
    v.sort();
    v
}

/// sync_to_sub.sh: `regen_build_patches_src modules-kind --manifest P` (exit 0 = script modules), `modules-files --manifest P` (one file
/// name per line, then `PROVENANCE.json`), `verify --root R` (exit 0, non-zero on a changed payload) and `bundle --root R --out F` (the
/// last stdout line is the bundle's sha256, passed on as `--expect-sha256`) on the main; on the sub, the delivered ELF's `unbundle
/// --root --bundle --expect-sha256` and `verify --root`. The payload hashes in the fixtures are fixed values of the fixed file contents.
#[test]
fn regen_build_patches_src_delivery_subcommands() {
    const SHA_X: &str = "9e26bf369911c45c243c684147b23fc9e1dcfcf257d299a1c632016a6fcd33f4"; // "x = 1\n"
    const SHA_ONE: &str = "0cb42bbdf016ecafd6c21ac6c4b1760bf5b346c70c4f96ba890ef3d74883c8c2"; // "echo one\n"
    const SHA_TWO: &str = "7d97a50c9b1eb3b6a49320a5238fd08280240d28befc12465e493d17d8bc8d56"; // "echo two\n"
    let s = scratch("regen");
    let rt = runtime_root(&s);
    let rb = |args: &[&str]| launch(&rt, &s.0, &scripts("regen_build_patches_src.sh"), args);
    let modules = s.0.join("modules");
    write(&modules.join("10-first.sh"), "echo one\n");
    write(&modules.join("20-second.sh"), "echo two\n");
    let prov = modules.join("PROVENANCE.json");
    write(
        &prov,
        &format!(
            r#"{{"source": {{"repo": "example/vllm", "ref": "v0"}}, "source_payload": {{"kind": "script-modules", "modules_sha256": {{"20-second.sh": "{SHA_TWO}", "10-first.sh": "{SHA_ONE}"}}}}}}"#
        ),
    );
    assert_eq!(rb(&["modules-kind", "--manifest", prov.to_str().unwrap()]).status.code(), Some(0));
    let out = rb(&["modules-files", "--manifest", prov.to_str().unwrap()]);
    assert_eq!((out.status.code(), text(&out.stdout).as_str()), (Some(0), "10-first.sh\n20-second.sh\nPROVENANCE.json\n"));
    let out = rb(&["verify", "--root", modules.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));

    let fm = s.0.join("filesmap");
    write(&fm.join("files/a/x.py"), "x = 1\n");
    let fprov = fm.join("PROVENANCE.json");
    let provenance = format!(r#"{{"source": {{"repo": "example/vllm", "ref": "v0"}}, "files": {{"a/x.py": "{SHA_X}"}}, "counts": {{"files": 1}}}}"#);
    write(&fprov, &provenance);
    assert_ne!(rb(&["modules-kind", "--manifest", fprov.to_str().unwrap()]).status.code(), Some(0));
    assert_eq!(rb(&["verify", "--root", fm.to_str().unwrap()]).status.code(), Some(0));
    let bundle = s.0.join("out/bundle.tar.gz");
    let out = rb(&["bundle", "--root", fm.to_str().unwrap(), "--out", bundle.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let last = text(&out.stdout).lines().last().unwrap_or_default().to_string();
    assert!(last.len() == 64 && last.chars().all(|c| c.is_ascii_hexdigit()), "the last stdout line is a sha256: {last:?}");

    let (work, rel) = sub_work_tree(&s);
    let port = "output/single/source_port";
    write(&work.join(port).join("PROVENANCE.json"), &provenance);
    let remote_bundle = work.join(port).join("bundle.tar.gz");
    std::fs::copy(&bundle, &remote_bundle).unwrap();
    let rb_sub = |args: &[&str]| sub_call(&work, &rel, "regen_build_patches_src", args, None);
    let unbundle = |expect: &str| rb_sub(&["unbundle", "--root", port, "--bundle", remote_bundle.to_str().unwrap(), "--expect-sha256", expect]);
    let wrong = "0".repeat(64);
    assert_ne!(unbundle(&wrong).status.code(), Some(0), "a bundle that is not the expected sha256 is refused");
    assert!(!work.join(port).join("files/a/x.py").exists(), "a refused bundle lays nothing out");
    let out = unbundle(&last);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert_eq!(std::fs::read_to_string(work.join(port).join("files/a/x.py")).unwrap(), "x = 1\n");
    assert_eq!(rb_sub(&["verify", "--root", port]).status.code(), Some(0));
    write(&fm.join("files/a/x.py"), "x = 2\n");
    assert_ne!(rb(&["verify", "--root", fm.to_str().unwrap()]).status.code(), Some(0));
    assert_ne!(rb(&["bundle", "--root", fm.to_str().unwrap(), "--out", bundle.to_str().unwrap()]).status.code(), Some(0));
}

/// sync_to_sub.sh runs the delivered `sub_runner` on the sub (:886-891, :1090, :1111, :2001):
/// - `prune-empty-dirs ROOT SKIP POST` removes every empty directory below ROOT, deepest first, except under a SKIP top entry and below
///   a POST top directory; stdout is one removed path (relative to ROOT) per line; a ROOT that is not a directory is exit 0, nothing.
/// - `validate-names ROOT SKIP POST` prints one path per line whose name holds a byte ≤ 0x20 or 0x7f (outside SKIP, not below the
///   subdirectories of POST); nothing when every name is clean; exit 0.
/// - `retirement-scan STALE`, stdin the active surface: stdout first line the number of regular files classified, then one
///   `<path>:<line>:<text>` per reference to STALE that is not the owner path; an empty list or a symbolic link in it is exit 1.
/// - a wrong argument count or an unknown subcommand is exit 2.
#[test]
fn sub_runner_delivered_subcommands() {
    let s = scratch("subrunner");
    let (work, rel) = sub_work_tree(&s);
    let sr = |args: &[&str], stdin: Option<&str>| sub_call(&work, &rel, "sub_runner", args, stdin);
    let tree = work.join("output/single");
    let r = tree.to_str().unwrap();
    let (skip, post) = ("manifest.yaml:cache", "build_patches:build_patches_src");
    for d in ["a/b/c", "a/keep", "empty_top", "cache/tmp", "build_patches/sub", "build_patches_src/x/y"] {
        std::fs::create_dir_all(tree.join(d)).unwrap();
    }
    write(&tree.join("a/keep/file.txt"), "x\n");
    let out = sr(&["prune-empty-dirs", r, skip, post], None);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert_eq!(line_set(&text(&out.stdout)), ["a/b", "a/b/c", "empty_top"]);
    for (d, kept) in [("a/b", false), ("empty_top", false), ("a/keep", true), ("cache/tmp", true), ("build_patches/sub", true), ("build_patches_src/x/y", true)] {
        assert_eq!(tree.join(d).is_dir(), kept, "{d}");
    }
    let out = sr(&["prune-empty-dirs", r, skip, post], None);
    assert_eq!((out.status.code(), line_set(&text(&out.stdout))), (Some(0), Vec::<String>::new()));
    let absent = work.join("output/absent");
    let out = sr(&["prune-empty-dirs", absent.to_str().unwrap(), skip, post], None);
    assert_eq!((out.status.code(), text(&out.stdout).as_str()), (Some(0), ""));
    assert_eq!(sr(&["prune-empty-dirs", r, skip], None).status.code(), Some(2));

    write(&tree.join("ok.txt"), "x\n");
    write(&tree.join("bad name.txt"), "x\n");
    write(&tree.join("tab\there/inner name"), "x\n");
    write(&tree.join("cache/skipped name"), "x\n");
    write(&tree.join("build_patches/top level.sh"), "x\n");
    write(&tree.join("build_patches/sub/below post"), "x\n");
    std::fs::create_dir_all(tree.join("build_patches/dir name")).unwrap();
    let out = sr(&["validate-names", r, skip, post], None);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert_eq!(line_set(&text(&out.stdout)), ["bad name.txt", "build_patches/top level.sh", "tab\there", "tab\there/inner name"]);
    let clean = work.join("output/multi");
    write(&clean.join("a/b.txt"), "x\n");
    let out = sr(&["validate-names", clean.to_str().unwrap(), skip, post], None);
    assert_eq!((out.status.code(), line_set(&text(&out.stdout))), (Some(0), Vec::<String>::new()));
    assert_eq!(sr(&["validate-names", r], None).status.code(), Some(2));

    let stale = "scripts/old_tool.sh";
    write(&work.join("docs/a.md"), "intro\nsee scripts/old_tool.sh here\n");
    write(&work.join("docs/crlf.md"), "x\r\nrun scripts/old_tool.sh\r\n");
    write(&work.join("docs/owner.md"), "canonical .claude/skills/upstream-version-watch/scripts/old_tool.sh\nalso ./.claude/skills/upstream-version-watch/scripts/old_tool.sh\n");
    write(&work.join("docs/other.md"), "scripts/old_tool.sh.bak xscripts/old_tool.sh\n");
    write(&work.join(".claude/rust/policy-gate/checks/t.rs"), "// scripts/old_tool.sh\n");
    std::fs::create_dir_all(work.join("docs/dir")).unwrap();
    // a Rust literal declared `RepoInput::main_only` is the main's file, never read on a sub: not a consumer (plan_26120905 X1);
    // a plain literal in the same source still is
    write(
        &work.join("src/lib.rs"),
        "const A: RepoInput = RepoInput::main_only(\n    \".claude/skills/main-only-owner/scripts/old_tool.sh\",\n);\nconst B: &str = \"x/scripts/old_tool.sh\";\n",
    );
    let list = "docs/a.md\ndocs/crlf.md\ndocs/owner.md\ndocs/other.md\n.claude/rust/policy-gate/checks/t.rs\nsrc/lib.rs\ndocs/absent.md\ndocs/dir\n";
    let out = sr(&["retirement-scan", stale], Some(list));
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let so = text(&out.stdout);
    let mut lines = so.lines();
    assert_eq!(lines.next(), Some("6"), "{so:?}");
    let mut hits: Vec<&str> = lines.filter(|l| !l.is_empty()).collect();
    hits.sort();
    assert_eq!(
        hits,
        [
            "docs/a.md:2:see scripts/old_tool.sh here",
            "docs/crlf.md:2:run scripts/old_tool.sh",
            "src/lib.rs:4:const B: &str = \"x/scripts/old_tool.sh\";",
        ]
    );
    let out = sr(&["retirement-scan", stale], Some("\n"));
    assert_eq!(out.status.code(), Some(1), "an empty surface list is a derivation failure");
    std::os::unix::fs::symlink(work.join("docs/a.md"), work.join("docs/link.md")).unwrap();
    assert_eq!(sr(&["retirement-scan", stale], Some("docs/a.md\ndocs/link.md\n")).status.code(), Some(1), "a symbolic link in the surface");
    // the retirement-declaring owners are the main's renderer (main-only): checked by ../runtime-main/checks/contract_checks.rs
    assert_eq!(sr(&["retirement-scan"], Some(list)).status.code(), Some(2));
    assert_eq!(sr(&["no-such-subcommand"], None).status.code(), Some(2));
}

/// Standard base64 (with padding) of a request, as the main's `Ssh` runner sends it.
fn base64(data: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            out.push(if i <= chunk.len() { A[(n >> (18 - 6 * i)) as usize & 63] as char } else { '=' });
        }
    }
    out
}

/// A JSON string literal.
fn js(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The main's `native_multinode_serve` drives its sub through the delivered `native_remote` (native_multinode.rs:724-760): `ssh … '<SUB_WORK_DIR>/<SUB_REMOTE_REL> -'`
/// with stdin one base64 line of a JSON object (the call's own keys and `op`·`root`·`run_id`·`marker`·`created_by`). One request is one operation:
/// exit 0 with the result object on stdout, or a refusal: non-zero, nothing on stdout, the reason on stderr (the main carries its tail).
/// The operations answer on this machine below a scratch root: `exists`·`init`·`put`·`text`·`run`·`tree`·`start`·`stop`·`remove_owned_tree`, and
/// `gpu`·`ports` through stand-in `nvidia-smi`·`ss` programs on a fake `PATH`.
#[test]
fn native_remote_stdin_request_protocol() {
    use std::os::unix::fs::PermissionsExt;
    use upstream_runtime::native_multinode::{CREATED_BY, MARKER, SUB_REMOTE_REL};
    let s = scratch("remote");
    let (work, _) = sub_work_tree(&s);
    let runs = s.0.join("runs");
    let tree = runs.join("run-20261119");
    let rs = tree.to_str().unwrap();
    let stand_in = s.0.join("stand-in");
    std::fs::create_dir_all(&stand_in).unwrap();
    for (name, body) in [
        ("nvidia-smi", "#!/bin/sh\nprintf '4242, vllm, 1024\\n'\n"),
        ("ss", "#!/bin/sh\nprintf 'LISTEN 0 4096 127.0.0.1:8000 0.0.0.0:*\\nLISTEN 0 128 [::]:22 [::]:*\\n'\n"),
    ] {
        // `install` creates the executable: a file this process wrote could still be open for writing in a child another check thread forks (ETXTBSY)
        let source = s.0.join(format!("{name}.body"));
        write(&source, body);
        let st = Command::new("install").arg("-m").arg("0755").arg(&source).arg(stand_in.join(name)).stdin(Stdio::null()).status().unwrap();
        assert!(st.success(), "install {name}");
    }
    let call_raw = |stdin: &str, path: Option<&Path>| {
        use std::io::Write;
        let mut c = Command::new(work.join(SUB_REMOTE_REL));
        c.arg("-");
        if let Some(p) = path {
            c.env("PATH", p);
        }
        let mut child = c.current_dir(&s.0).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        child.stdin.take().unwrap().write_all(stdin.as_bytes()).unwrap();
        child.wait_with_output().unwrap()
    };
    let request = |root: &str, fields: &str| {
        let run_id = Path::new(root).file_name().unwrap().to_str().unwrap();
        let sep = if fields.is_empty() { "" } else { ", " };
        format!(r#"{{{fields}{sep}"root": {}, "run_id": {}, "marker": {}, "created_by": {}}}"#, js(root), js(run_id), js(MARKER), js(CREATED_BY))
    };
    let send = |root: &str, fields: &str, path: Option<&Path>| call_raw(&base64(request(root, fields).as_bytes()), path);
    let ok = |fields: &str| {
        let out = send(rs, fields, None);
        assert_eq!(out.status.code(), Some(0), "{fields}: {}", text(&out.stderr));
        parse(&text(&out.stdout))
    };
    let refused = |out: Output, what: &str| {
        assert!(matches!(out.status.code(), Some(c) if c != 0), "{what}: {:?}", out.status);
        assert_eq!(text(&out.stdout), "", "{what}");
        assert!(!text(&out.stderr).trim().is_empty(), "{what}: a reason on stderr");
    };
    let is = |doc: &Record, expected: &str| assert!(same(doc, &parse(expected)), "{}", doc.repr());

    is(&ok(r#""op": "exists""#), r#"{"exists": false}"#);
    is(&ok(r#""op": "init", "ensure_parent": true"#), r#"{"ok": true}"#);
    assert!(tree.join(MARKER).is_file());
    refused(send(rs, r#""op": "init", "ensure_parent": true"#, None), "init of an existing root");
    is(&ok(r#""op": "exists""#), r#"{"exists": true}"#);
    let put = |data: &[u8]| format!(r#""op": "put", "rel": "bin/tool.sh", "data": {}, "mode": 493"#, js(&base64(data)));
    is(&ok(&put(b"hello\n")), r#"{"ok": true}"#);
    assert_eq!(std::fs::read_to_string(tree.join("bin/tool.sh")).unwrap(), "hello\n");
    assert_eq!(std::fs::metadata(tree.join("bin/tool.sh")).unwrap().permissions().mode() & 0o777, 0o755);
    refused(send(rs, &put(b"x"), None), "put over a file");
    is(&ok(r#""op": "text", "rel": "bin/tool.sh""#), r#"{"text": "hello\n"}"#);
    refused(send(rs, r#""op": "text", "rel": "../outside""#, None), "a path escaping the root");
    refused(send(rs, r#""op": "text", "rel": "/etc/hostname""#, None), "an absolute path");
    is(&ok(r#""op": "run", "argv": ["sh", "-c", "printf out; printf err >&2; exit 3"], "timeout": 30"#), r#"{"rc": 3, "out": "out", "err": "err"}"#);
    let me = std::process::id().to_string();
    let doc = ok(&format!(r#""op": "tree", "pids": [{me}], "pgids": []"#));
    let rows = match at(&doc, "processes") {
        Record::Array(items) => items.clone(),
        other => panic!("{other:?}"),
    };
    assert!(rows.iter().any(|r| at(r, "pid").repr() == me), "{}", doc.repr());
    for row in &rows {
        let mut row_keys = keys(row);
        row_keys.sort();
        assert_eq!(row_keys, ["argv", "pgid", "pid", "ppid", "starttime"].map(String::from), "{}", row.repr());
        for (key, want) in [("pid", "number"), ("ppid", "number"), ("pgid", "number"), ("starttime", "string"), ("argv", "string")] {
            assert_eq!(kind(at(row, key)), want, "{key}");
        }
    }
    let identity = ok(r#""op": "start", "argv": ["sleep", "30"], "log_rel": "logs/sleep.log", "role": "probe", "node": "sub""#);
    assert_eq!(keys(&identity).len(), 6, "{}", identity.repr());
    for (key, want) in [("node", "string"), ("role", "string"), ("pid", "number"), ("pgid", "number"), ("starttime", "string"), ("log_rel", "string")] {
        assert_eq!(kind(at(&identity, key)), want, "{key}");
    }
    assert_eq!(
        (string(at(&identity, "node")), string(at(&identity, "role")), string(at(&identity, "log_rel"))),
        (Some("sub".into()), Some("probe".into()), Some("logs/sleep.log".into()))
    );
    assert!(tree.join("logs/sleep.log").is_file());
    let identity_json = format!(
        r#"{{"node": {}, "role": {}, "pid": {}, "pgid": {}, "starttime": {}, "log_rel": {}}}"#,
        js(&string(at(&identity, "node")).unwrap()),
        js(&string(at(&identity, "role")).unwrap()),
        at(&identity, "pid").repr(),
        at(&identity, "pgid").repr(),
        js(&string(at(&identity, "starttime")).unwrap()),
        js(&string(at(&identity, "log_rel")).unwrap())
    );
    let doc = ok(&format!(r#""op": "stop", "identity": {identity_json}, "wait": 10, "pid_only": false"#));
    assert_eq!(keys(&doc).len(), 5, "{}", doc.repr());
    assert_eq!(at(&doc, "pid").repr(), at(&identity, "pid").repr());
    assert_eq!(string(at(&doc, "term_status")).as_deref(), Some("term-exited"), "{}", doc.repr());
    assert_eq!(at(&doc, "starttime_match").repr(), "True");
    let doc = ok(r#""op": "stop", "identity": {"node": "sub", "role": "gone", "pid": 2147483647, "pgid": 2147483647, "starttime": "1"}, "wait": 1"#);
    assert_eq!(string(at(&doc, "term_status")).as_deref(), Some("already-gone"), "{}", doc.repr());
    let out = send(rs, r#""op": "gpu""#, Some(&stand_in));
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    is(&parse(&text(&out.stdout)), r#"{"processes": ["4242, vllm, 1024"]}"#);
    let out = send(rs, r#""op": "ports""#, Some(&stand_in));
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    is(&parse(&text(&out.stdout)), r#"{"ports": [22, 8000]}"#);
    let empty_path = s.0.join("empty-path");
    std::fs::create_dir_all(&empty_path).unwrap();
    refused(send(rs, r#""op": "gpu""#, Some(&empty_path)), "gpu without its tool");
    write(&runs.join("other/").join(MARKER), "{}\n");
    let other = runs.join("other");
    refused(send(other.to_str().unwrap(), &put(b"x"), None), "a wrong marker");
    let mismatched = request(rs, r#""op": "remove_owned_tree""#).replace("\"run_id\": \"run-20261119\"", "\"run_id\": \"run-other\"");
    refused(call_raw(&base64(mismatched.as_bytes()), None), "a root that is not the run id");
    assert!(tree.is_dir());
    is(&ok(r#""op": "remove_owned_tree""#), r#"{"ok": true}"#);
    assert!(!tree.exists());
    refused(send(rs, r#""op": "rm_rf""#, None), "an operation outside the allowlist");
    refused(call_raw("not base64 !!\n", None), "not base64");
    refused(call_raw(&base64(b"not json"), None), "not JSON");
    refused(call_raw(&base64(br#"{"op": "exists", "run_id": "x", "marker": "m", "created_by": "c"}"#), None), "no root");
}

// ---- judge_version_delta, resolve_build_track --------------------------------------------------------------------------

/// `judge_version_delta --from-ref A --to-ref B --generated-kst K --repo-cache C --resolved R --write-resolved` (S1.5; closing_sequence.sh and
/// `UW/SKILL.md:41`) rewrites `resolved.json`: each hand-written `upstream_delta_*` block moves to `_superseded_manual_<key>`, the verdict is
/// written as `upstream_delta`, every other key stays as read. The readers: hint-publisher `e1.rs`·`e3.rs`, recipe `cleanup_docker.rs` and
/// this crate's `render_template.rs`. stdout is the same verdict object; exit 0 = `NO_IMPACT`, 1 = `IMPACT`; without `--resolved` the flag
/// is exit 2 and nothing is written. The vLLM clone is a scratch git repository (no network).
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
        let mut args = vec!["--from-ref", from, "--to-ref", to, "--generated-kst", "26111912", "--repo-cache", cache.to_str().unwrap()];
        if with_resolved {
            args.extend(["--resolved", resolved.to_str().unwrap()]);
        }
        args.push("--write-resolved");
        launch(&rt, &s.0, &scripts("judge_version_delta.sh"), &args)
    };
    let sha = |tag: &str| git(&cache, &["rev-parse", tag]).trim().to_string();
    let was = parse(original);
    let kept = |doc: &Record| {
        for key in keys(&was) {
            if key == "upstream_delta" || key.starts_with("upstream_delta_") {
                continue;
            }
            assert!(same(at(doc, &key), at(&was, &key)), "{key} kept: {}", doc.repr());
        }
    };
    let delta_keys = |delta: &Record, from: &str, to: &str, verdict: &str| {
        assert_eq!(at(delta, "schema_version").repr(), "1");
        assert_eq!(string(at(delta, "from_ref")).as_deref(), Some(from));
        assert_eq!(string(at(delta, "to_ref")).as_deref(), Some(to));
        assert_eq!(string(at(delta, "to_sha")), Some(sha(to)));
        assert_eq!(string(at(delta, "generated_kst")).as_deref(), Some("26111912"));
        assert_eq!(string(at(delta, "provenance")).as_deref(), Some("measured"));
        assert_eq!(string(at(delta, "verdict")).as_deref(), Some(verdict), "{}", delta.repr());
        strs(at(delta, "unknown"));
        for axis in ["axis_A_build_input", "axis_B_port_scope"] {
            assert_eq!(kind(at(at(delta, axis), "verdict")), "string", "{axis}");
        }
    };
    let out = judge("v0.1.0", "v0.1.1", true);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let shown = parse(&text(&out.stdout));
    delta_keys(&shown, "v0.1.0", "v0.1.1", "NO_IMPACT");
    let doc = parse(&std::fs::read_to_string(&resolved).unwrap());
    kept(&doc);
    assert!(same(at(&doc, "upstream_delta"), &shown), "{}", doc.repr());
    assert!(get(&doc, "upstream_delta_v0.1.0_to_v0.1.1").is_none(), "{}", doc.repr());
    assert!(same(at(&doc, "_superseded_manual_upstream_delta_v0.1.0_to_v0.1.1"), at(&was, "upstream_delta_v0.1.0_to_v0.1.1")), "{}", doc.repr());
    assert_eq!(keys(&doc).len(), keys(&was).len(), "{}", doc.repr());

    let out = judge("v0.1.1", "v0.1.2", true);
    assert_eq!(out.status.code(), Some(1), "{}", text(&out.stderr));
    let shown = parse(&text(&out.stdout));
    delta_keys(&shown, "v0.1.1", "v0.1.2", "IMPACT");
    assert_eq!(string(at(at(&shown, "axis_A_build_input"), "verdict")).as_deref(), Some("IMPACT"));
    let again = parse(&std::fs::read_to_string(&resolved).unwrap());
    kept(&again);
    assert!(same(at(&again, "upstream_delta"), &shown));
    assert!(same(at(&again, "_superseded_manual_upstream_delta_v0.1.0_to_v0.1.1"), at(&doc, "_superseded_manual_upstream_delta_v0.1.0_to_v0.1.1")));

    let before = std::fs::read(&resolved).unwrap();
    let out = judge("v0.1.0", "v0.1.1", false);
    assert_eq!((out.status.code(), text(&out.stdout).as_str()), (Some(2), ""));
    assert_eq!(std::fs::read(&resolved).unwrap(), before);
}

/// `resolve_build_track --torch-pin P --sm-arch S` (`references/resolve-and-render.md:58`) prints the JSON fragment the agent merges into
/// `resolved.json`: `build_track.decision` (`wheel` only with a matching NGC torch prefix and an arch wheel asset, else `source-build` — plan_26120817 D8), `build_track.arbiter` `smoke` and
/// `source_build.torch_cuda_arch`, the keys hint-publisher `e1.rs` and this crate's `render_template.rs` read. Exit 0.
#[test]
fn resolve_build_track_fragment_keys() {
    let s = scratch("track");
    let rt = runtime_root(&s);
    for (pin, sm, facts, decision, arch) in [
        ("2.11.0", "sm_121a", &[][..], "source-build", "12.1a"),
        ("2.10.0", "121a", &["--ngc-torch", "2.10.0a0+a36e1d3", "--wheel-asset", "vllm-0.18.0+cu130-x.whl"][..], "wheel", "12.1a"),
        ("2.14.0", "12.0", &["--ngc-torch", "2.12.0a0+5aff392", "--wheel-asset", "vllm-0.34.0+cu130-x.whl"][..], "source-build", "12.0"),
    ] {
        let mut args = vec!["--torch-pin", pin, "--sm-arch", sm];
        args.extend_from_slice(facts);
        let out = launch(&rt, &s.0, &scripts("resolve_build_track.sh"), &args);
        assert_eq!(out.status.code(), Some(0), "{pin}: {}", text(&out.stderr));
        let doc = parse(&text(&out.stdout));
        assert_eq!(string(at(at(&doc, "build_track"), "decision")).as_deref(), Some(decision), "{pin}: {}", doc.repr());
        assert_eq!(string(at(at(&doc, "build_track"), "arbiter")).as_deref(), Some("smoke"));
        assert_eq!(string(at(at(&doc, "source_build"), "torch_cuda_arch")).as_deref(), Some(arch), "{sm}: {}", doc.repr());
    }
}

/// The launchers the shells, hooks and policy-distribution start (relative to the repository root); each runs
/// `$EASY_VLLM_UPSTREAM_RUNTIME_ROOT/target/release/<file stem>`, except `node_role_contract.sh` (terraforming_node's).
/// The main-only launchers (`layer_ledger.sh`·`push_branches.sh`·`selftest_branch_sync.sh`·`native_multinode_serve.sh`·
/// `native_wheelhouse.sh` — its ELF is built here and put on a sub by the main, its launcher is the main's) are
/// checked by `../runtime-main/checks/contract_checks.rs` (plan_26120905 X3).
const LAUNCHER_SCRIPTS: [&str; 17] = [
    "budget_preflight.sh",
    "check_smoke_model.sh",
    "check_spec_layout.sh",
    "classify_failure.sh",
    "inline_json.sh",
    "judge_version_delta.sh",
    "regen_build_patches_src.sh",
    "regen_requirements.sh",
    "render_dockerfile.sh",
    "render_native_triplet.sh",
    "resolve_build_track.sh",
    "resolve_ngc_tag.sh",
    "resolve_torch_pin.sh",
    "resolve_wheel.sh",
    "slave_forward.sh",
    "validate_runtime_patch.sh",
    "node_role_contract.sh",
];

/// An empty `EASY_VLLM_UPSTREAM_RUNTIME_ROOT` is exit 2. A root without the executable is exit 127.
/// Both diagnostics leave stdout empty.
#[test]
fn launchers_distinguish_an_empty_runtime_root_from_a_missing_executable() {
    let s = scratch("absent-runtime");
    let empty_root = s.0.join("empty-root");
    std::fs::create_dir_all(&empty_root).unwrap();
    for name in LAUNCHER_SCRIPTS {
        let launcher = if name == "node_role_contract.sh" { ROLE_LAUNCHER.to_string() } else { scripts(name) };
        assert!(root().join(&launcher).is_file(), "{launcher}");
        for (bad, expected) in [(Path::new(""), 2), (empty_root.as_path(), 127)] {
            let out = launch(bad, &s.0, &launcher, &["--help"]);
            assert_eq!(out.status.code(), Some(expected), "{launcher} with runtime root {bad:?}: {}", text(&out.stderr));
            assert_eq!(text(&out.stdout), "", "{launcher}");
        }
    }
}

/// A usage error of the parsers: exit 2 with a usage block on stderr.
fn usage_error(out: &Output) -> bool {
    out.status.code() == Some(2) && text(&out.stderr).to_ascii_lowercase().contains("usage")
}

fn launch_without_host_tools(rt: &Path, cwd: &Path, launcher: &str, args: &[&str]) -> Output {
    Command::new("/bin/bash")
        .arg(root().join(launcher))
        .args(args)
        .env_clear()
        .env("PATH", "")
        .env("LC_ALL", "C.UTF-8")
        .env("COLUMNS", "80")
        .env("EASY_VLLM_UPSTREAM_RUNTIME_ROOT", rt)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .output()
        .expect("run upstream launcher")
}

#[test]
fn check_spec_layout_preserves_reports_parser_status_and_typed_failure() {
    let s = scratch("spec-layout");
    let rt = runtime_root(&s);
    let launcher = scripts("check_spec_layout.sh");
    let run = |args: &[&str]| launch_without_host_tools(&rt, &s.0, &launcher, args);

    let help = run(&["-h"]);
    assert_eq!(help.status.code(), Some(0));
    assert!(help.stderr.is_empty());
    assert!(text(&help.stdout).starts_with("usage: check_spec_layout.sh"));
    for option in ["--model-dir", "--method", "--config"] {
        assert!(text(&help.stdout).contains(option), "{option}");
    }
    for args in [&[][..], &["--model-dir"][..]] {
        let invalid = run(args);
        assert!(usage_error(&invalid));
        assert!(invalid.stdout.is_empty());
    }

    let model = s.0.join("model");
    let index = model.join("model.safetensors.index.json");
    let config = model.join("config.json");
    write(&index, r#"{"weight_map":{"mtp.0.attn.w":"s"}}"#);
    write(&config, r#"{"num_nextn_predict_layers":1}"#);
    let args = ["--model-dir=model", "--method", "mtp"];
    let compatible = run(&args);
    assert_eq!(compatible.status.code(), Some(0), "{}", text(&compatible.stderr));
    assert!(compatible.stderr.is_empty());
    assert!(text(&compatible.stdout).starts_with("[spec-layout] provenance=measured src=model.safetensors.index.json"));

    let index_text = r#"{"weight_map":{"mtp.0.main_norm.w":"s"}}"#;
    write(&index, index_text);
    let incompatible = run(&args);
    assert_eq!(incompatible.status.code(), Some(8));
    assert!(text(&incompatible.stdout).starts_with("[spec-layout] provenance=measured src=model.safetensors.index.json"));
    assert!(text(&incompatible.stderr).contains("[spec-layout] STOP:"));

    let invalid_config = r#"{"num_nextn_predict_layers":"2"}"#;
    write(&config, invalid_config);
    let invalid = run(&args);
    assert_eq!(invalid.status.code(), Some(1));
    assert!(text(&invalid.stdout).contains("[spec-layout] 부품집합=['main_norm']"));
    assert!(text(&invalid.stderr).contains(&format!("File \"{}\"", root().join(&launcher).display())));
    assert!(text(&invalid.stderr).ends_with("TypeError: unsupported operand type(s) for -: 'str' and 'int'\n"));
    assert_eq!(std::fs::read_to_string(&index).unwrap(), index_text);
    assert_eq!(std::fs::read_to_string(&config).unwrap(), invalid_config);
    assert_eq!(std::fs::read_dir(&model).unwrap().count(), 2);
}

#[test]
fn role_and_track_launchers_keep_help_and_build_track_results() {
    let s = scratch("role-track");
    let rt = runtime_root(&s);
    let run = |launcher: &str, args: &[&str]| launch_without_host_tools(&rt, &s.0, launcher, args);
    let track = scripts("resolve_build_track.sh");
    for (launcher, program, required) in [
        (ROLE_LAUNCHER, "node_role_contract.sh", "evaluate"),
        (track.as_str(), "resolve_build_track.sh", "--torch-pin"),
    ] {
        let help = run(launcher, &["--help"]);
        assert_eq!(help.status.code(), Some(0));
        assert!(help.stderr.is_empty());
        assert!(text(&help.stdout).starts_with(&format!("usage: {program}")));
        assert!(text(&help.stdout).contains(required));
    }

    let resolved = run(&track, &["--torch-pin=2.11.0", "--sm-arch", "12.1a"]);
    assert_eq!(resolved.status.code(), Some(0));
    assert!(resolved.stderr.is_empty());
    let record = parse(&text(&resolved.stdout));
    assert_eq!(string(at(at(&record, "build_track"), "decision")).as_deref(), Some("source-build"));
    assert_eq!(string(at(at(&record, "source_build"), "torch_cuda_arch")).as_deref(), Some("12.1a"));

    let missing = run(&track, &[]);
    assert_eq!(missing.status.code(), Some(2));
    assert!(missing.stdout.is_empty());
    let error = parse(&text(&missing.stderr));
    assert!(string(at(&error, "error")).unwrap().contains("--torch-pin"));
    assert_eq!(std::fs::read_dir(&s.0).unwrap().count(), 1, "only the runtime fixture");
}

#[test]
fn runtime_patch_usage_errors_have_exit_two_without_writing_files() {
    let s = scratch("patch-usage");
    let rt = runtime_root(&s);
    let launcher = scripts("validate_runtime_patch.sh");
    let run = |args: &[&str]| launch_without_host_tools(&rt, &s.0, &launcher, args);
    let help = run(&["--help"]);
    assert_eq!(help.status.code(), Some(0));
    assert!(help.stderr.is_empty());
    assert!(text(&help.stdout).starts_with("usage: validate_runtime_patch.sh"));
    for option in ["--patch", "--topology", "--config-dir", "--env-dir", "--resolution", "stamp", "verify"] {
        assert!(text(&help.stdout).contains(option), "{option}");
    }
    for args in [&[][..], &["--unknown"][..], &["stamp", "--topology=mesh"][..]] {
        let invalid = run(args);
        assert!(usage_error(&invalid), "{}", text(&invalid.stderr));
        assert!(invalid.stdout.is_empty());
    }
    assert_eq!(std::fs::read_dir(&s.0).unwrap().count(), 1, "only the runtime fixture");
}

/// The options sync_to_sub.sh passes to `regen_build_patches_src` (`snapshot-modules --canonical --snapshot --topology`,
/// `snapshot-post … --kind`, `verify --root` with `--provenance --files-root`) that no other check runs are taken by the
/// parser: the consumer's command line is not a usage error (a domain answer passes: exit 0 for an absent canonical tree,
/// exit 1 for an absent PROVENANCE.json), while the same line with that option renamed is one, with nothing on stdout.
#[test]
fn regen_build_patches_src_consumer_options_are_taken_by_the_parser() {
    let s = scratch("probe");
    let rt = runtime_root(&s);
    let path = |name: &str| s.0.join(name).to_str().unwrap().to_string();
    let (canonical, snapshot, port) = (path("canonical"), path("snapshot"), path("port"));
    std::fs::create_dir_all(&port).unwrap();
    let (provenance, files) = (path("port/PROVENANCE.json"), path("port/files"));
    let lines: [(Vec<&str>, &[&str]); 3] = [
        (
            vec!["snapshot-modules", "--canonical", &canonical, "--snapshot", &snapshot, "--topology", "single"],
            &["--canonical", "--snapshot", "--topology"],
        ),
        (
            vec!["snapshot-post", "--canonical", &canonical, "--snapshot", &snapshot, "--topology", "single", "--kind", "post"],
            &["--kind"],
        ),
        (
            vec!["verify", "--root", &port, "--provenance", &provenance, "--files-root", &files],
            &["--root", "--provenance", "--files-root"],
        ),
    ];
    let regen = |args: &[&str]| launch(&rt, &s.0, &scripts("regen_build_patches_src.sh"), args);
    for (line, words) in lines {
        let out = regen(&line);
        assert!(!usage_error(&out), "{line:?} is a usage error:\n{}", text(&out.stderr));
        for word in words {
            let mut control = line.clone();
            let at = control.iter().position(|w| w == word).unwrap();
            control[at] = "--contract-no-such-option";
            let out = regen(&control);
            assert!(usage_error(&out), "{control:?}: an unknown option must be a usage error: {:?}\n{}", out.status, text(&out.stderr));
            assert_eq!(text(&out.stdout), "", "{control:?}");
        }
    }
    assert!(!Path::new(&snapshot).exists(), "nothing is snapshotted from an absent tree");
}
