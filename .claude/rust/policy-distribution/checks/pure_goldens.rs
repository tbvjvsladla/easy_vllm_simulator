use agent_runtime_support::serde_json::{self, Map, Value};
use policy_distribution::checks::{verify_with, Hooks};
use policy_distribution::{
    dict, json_int, json_str, list_ints, ordered_between_detail, shell_array,
};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}
fn repo() -> PathBuf {
    crate_dir().join("../../..").canonicalize().unwrap()
}
fn golden(name: &str) -> Value {
    let text = std::fs::read_to_string(crate_dir().join("checks/data").join(name)).unwrap();
    let text = text.replace("@TFN_SCRIPTS@/", concat!("terraforming", "_node/scripts/"));
    serde_json::from_str::<Value>(&text).unwrap()
}
fn get<'a>(v: &'a Value, k: &str) -> &'a Value {
    policy_distribution::get(v, k).unwrap_or_else(|| panic!("missing key {k}"))
}
fn st(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => panic!("not a str: {other:?}"),
    }
}
fn items(v: &Value) -> Vec<Value> {
    match v {
        Value::Array(l) => l.clone(),
        _ => panic!("not a list"),
    }
}
fn dumps(v: &Value) -> String {
    agent_runtime_support::json::pretty(v)
}
fn sh(cmd: &str, cwd: &Path) {
    let st = Command::new("sh")
        .arg("-c")
        .arg(cmd)
        .current_dir(cwd)
        .status()
        .unwrap();
    assert!(st.success(), "{cmd}");
}

struct Tree(PathBuf);
impl Drop for Tree {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn frozen_tree(rev: &str, tag: &str) -> Tree {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let dir = loop {
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!("vd-golden-rs-{tag}-{}-{n}", std::process::id()));
        match std::fs::create_dir(&p) {
            Ok(()) => break p,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => panic!("cannot create {}: {e}", p.display()),
        }
    };
    let r = repo();
    sh(
        &format!(
            "git -C '{}' archive {rev} | tar -x -C '{}'",
            r.display(),
            dir.display()
        ),
        &dir,
    );
    sh("git init -q -b single-node . && git add -A", &dir);
    Tree(dir)
}

fn norm_str(text: &str, tree: &Path, py: &str) -> String {
    text.replace(&tree.to_string_lossy().to_string(), "<REPO>")
        .replace(py, "<PY>")
}
fn norm(v: &Value, tree: &Path, py: &str) -> Value {
    match v {
        Value::String(s) => json_str(&norm_str(s, tree, py)),
        Value::Array(l) => Value::Array(l.iter().map(|x| norm(x, tree, py)).collect()),
        Value::Object(d) => {
            let mut out = Map::new();
            for (k, x) in d.iter() {
                out.insert(k.clone(), norm(x, tree, py));
            }
            Value::Object(out)
        }
        other => other.clone(),
    }
}

fn stub_report(tree: &Path, py: &str) -> Value {
    report_with_command_failure(tree, py, None)
}

fn report_with_command_failure(tree: &Path, py: &str, failed_command: Option<&str>) -> Value {
    let run = |name: &str,
               argv: &[String],
               expected: &[i64],
               cwd: &Path,
               env: &[(&str, &str)]|
     -> Value {
        let mut e: Vec<i64> = expected.to_vec();
        e.sort();
        let failed = failed_command == Some(name);
        let mut envd = Map::new();
        for (k, v) in env {
            envd.insert(k.to_string(), json_str(v));
        }
        dict(vec![
            ("name", json_str(name)),
            ("ok", Value::Bool(!failed)),
            ("rc", json_int(if failed { 1 } else { 0 })),
            ("expected_rc", list_ints(&e)),
            (
                "argv",
                Value::Array(argv.iter().map(|a| json_str(a)).collect()),
            ),
            ("cwd", json_str(&cwd.to_string_lossy())),
            ("env", Value::Object(envd)),
        ])
    };
    let gitless = |_: &Path| {
        vec![
            dict(vec![
                ("name", json_str("gitless_hint_match")),
                ("ok", Value::Bool(true)),
                ("stub", Value::Bool(true)),
            ]),
            dict(vec![
                ("name", json_str("gitless_hint_match_reads_index")),
                ("ok", Value::Bool(true)),
                ("stub", Value::Bool(true)),
            ]),
        ]
    };
    let flag = |_: &Path| false;
    let hooks = Hooks {
        run: &run,
        gitless: &gitless,
        flag_issued: &flag,
    };
    let report = verify_with(tree, &hooks).expect("no uncaught exception");
    norm(&report, tree, py)
}

fn failed_checks(report: &Value) -> Vec<Value> {
    items(get(report, "checks"))
        .into_iter()
        .filter(|check| get(check, "ok") == &Value::Bool(false))
        .collect()
}

#[test]
fn missing_policy_launcher_fails_closed() {
    let tree = frozen_tree("HEAD", "nolauncher");
    std::fs::remove_file(tree.0.join(".claude/policies/runtime/policy_registry.sh")).unwrap();
    let report = stub_report(&tree.0, "/usr/bin/python3-golden-stub");
    let checks = items(get(&report, "checks"));
    let c = checks
        .iter()
        .find(|c| st(get(c, "name")) == "policy_registry_verify")
        .unwrap();
    assert_eq!(
        dumps(c),
        dumps(&dict(vec![
            ("name", json_str("policy_registry_verify")),
            ("ok", Value::Bool(false)),
            (
                "error",
                json_str("missing .claude/policies/runtime/policy_registry.sh")
            ),
        ]))
    );
    assert_eq!(st(get(&report, "verdict")), "FAIL");
}

#[test]
fn current_wiki_checks_have_ordered_native_commands_and_report_child_failure() {
    let tree = frozen_tree("HEAD", "native-wiki");
    let report = report_with_command_failure(&tree.0, "/unused-python-golden-stub", None);
    assert_eq!(
        st(get(&report, "verdict")),
        "PASS",
        "failed checks: {}",
        dumps(&Value::Array(failed_checks(&report)))
    );
    let checks = items(get(&report, "checks"));
    let names: Vec<_> = checks.iter().map(|check| st(get(check, "name"))).collect();
    let wiki_checks = [
        "wiki_native_shelf_and_transport",
        "wiki_native_format_check",
        "wiki_doc_naming_selftest",
    ];
    let first = names
        .iter()
        .position(|name| name == wiki_checks[0])
        .unwrap();
    assert_eq!(names[first..first + wiki_checks.len()], wiki_checks);
    let cargo_test = [
        "bash",
        ".claude/skills/terraforming_node/scripts/rust_bootstrap.sh",
        "exec",
        "--",
        "cargo",
        "test",
        "--locked",
        "--offline",
        "--release",
        "--manifest-path",
        ".claude/skills/wiki-desk/rust/Cargo.toml",
    ];
    let wiki_shelf = [
        "--lib",
        "--test",
        "shelf_checks",
        "--test",
        "search_cli_checks",
        "--test",
        "transport_checks",
    ];
    let wiki_format = ["--test", "format_checks"];
    let wiki_naming = [
        "bash",
        ".claude/skills/wiki-desk/rust/launch.sh",
        "wiki-doc-naming",
        "--self-test",
    ];
    for (index, argv) in [
        [&cargo_test[..], &wiki_shelf[..]].concat(),
        [&cargo_test[..], &wiki_format[..]].concat(),
        wiki_naming.to_vec(),
    ]
    .into_iter()
    .enumerate()
    {
        let check = &checks[first + index];
        assert_eq!(
            items(get(check, "argv")).iter().map(st).collect::<Vec<_>>(),
            argv
        );
        assert_eq!(st(get(check, "cwd")), "<REPO>");
        assert_eq!(items(get(check, "expected_rc")), [json_int(0)]);
    }
    for name in wiki_checks {
        let report = report_with_command_failure(&tree.0, "/unused-python-golden-stub", Some(name));
        assert_eq!(st(get(&report, "verdict")), "FAIL");
        let failed = failed_checks(&report);
        assert_eq!(failed.len(), 1, "{}", dumps(&Value::Array(failed.clone())));
        assert_eq!(st(get(&failed[0], "name")), name);
        assert_eq!(get(&failed[0], "rc"), &json_int(1));
    }

    let native_replacement = ".claude/skills/vllm-recipe-explorer/scripts/cleanup_docker.sh";
    let relocation = checks
        .iter()
        .find(|c| st(get(c, "name")) == "local_exact_relocation_replacements")
        .unwrap();
    assert_eq!(get(relocation, "ok"), &Value::Bool(true));
    let legacy = frozen_tree("HEAD", "missing-relocation");
    let script = legacy
        .0
        .join(".claude/skills/upstream-version-watch/scripts/sync_branches.sh");
    let text = std::fs::read_to_string(&script).unwrap();
    let line = format!("    {native_replacement}\n");
    assert!(text.contains(&line));
    std::fs::write(&script, text.replacen(&line, "", 1)).unwrap();
    let missing = stub_report(&legacy.0, "/unused-python-golden-stub");
    assert_eq!(st(get(&missing, "verdict")), "FAIL");
    let failed = failed_checks(&missing);
    let relocation = failed
        .iter()
        .find(|c| st(get(c, "name")) == "local_exact_relocation_replacements")
        .unwrap();
    assert!(items(get(relocation, "expected"))
        .iter()
        .any(|p| st(p) == native_replacement));
    assert!(!items(get(relocation, "actual"))
        .iter()
        .any(|p| st(p) == native_replacement));
}

#[test]
fn shell_arrays_and_order_detail_match() {
    let text = "A=(\n  'x'  # c\n  \"y\"\n\n  # only comment\n  z\n)\nB=(\n)\nC=( inline )\n";
    assert_eq!(
        shell_array(text, "A").into_iter().collect::<Vec<_>>(),
        ["x", "y", "z"]
    );
    for name in ["B", "C"] {
        assert!(shell_array(text, name).is_empty(), "{name}");
    }
    let g = golden("shell.json");
    for case in items(get(&g, "orders")) {
        let toks: Vec<String> = items(get(&case, "tokens")).iter().map(st).collect();
        let toks: Vec<&str> = toks.iter().map(|s| s.as_str()).collect();
        let (_, detail) = ordered_between_detail(
            &st(get(&case, "text")),
            &st(get(&case, "marker")),
            &st(get(&case, "end")),
            &toks,
        );
        assert_eq!(dumps(&detail), dumps(get(&case, "value")));
    }
}

#[test]
fn the_retired_policy_as_of_option_is_a_usage_error() {
    for args in [
        &["--policy-as-of", "2026-11-16"][..],
        &["--policy-as-of=2026-11-16"][..],
        &["--pol", "2026-11-16"][..],
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_verify_distribution"))
            .args(args)
            .env_remove("COLUMNS")
            .stdin(Stdio::null())
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(2), "{args:?}: {stderr}");
        let option = args[0].split('=').next().unwrap();
        assert!(
            stderr.contains("unexpected argument") && stderr.contains(option),
            "{args:?}: {stderr}"
        );
        assert!(out.stdout.is_empty(), "{args:?}");
    }
}

#[test]
fn the_clock_scan_and_the_policy_audit_are_wired_as_documented() {
    let tree = frozen_tree("HEAD", "wiring");
    let report = stub_report(&tree.0, "/usr/bin/python3-golden-stub");
    let checks = items(get(&report, "checks"));
    let names: Vec<String> = checks.iter().map(|c| st(get(c, "name"))).collect();
    let scan = names
        .iter()
        .position(|n| n == "inline_python_scan")
        .expect("inline_python_scan");
    assert_eq!(
        names[scan + 1..scan + 3],
        ["verdict_clock_scan", "verdict_clock_scan_selftest"],
        "{names:?}"
    );
    let check = |name: &str| {
        checks
            .iter()
            .find(|c| st(get(c, "name")) == name)
            .unwrap_or_else(|| panic!("{name}"))
    };
    let argv = |name: &str| {
        items(get(check(name), "argv"))
            .iter()
            .map(st)
            .collect::<Vec<_>>()
    };
    let expected_rc = |name: &str| dumps(get(check(name), "expected_rc"));
    let launcher = ".claude/policies/runtime/verdict_clock_scan.sh";
    assert_eq!(
        argv("verdict_clock_scan"),
        ["bash", launcher, "check", "--repo", "."]
    );
    assert_eq!(
        argv("verdict_clock_scan_selftest"),
        ["bash", launcher, "--self-test"]
    );
    assert_eq!(
        argv("policy_registry_verify"),
        [
            "bash",
            "<REPO>/.claude/policies/runtime/policy_registry.sh",
            "verify",
            "--repo-root",
            "<REPO>"
        ]
    );
    for name in [
        "verdict_clock_scan",
        "verdict_clock_scan_selftest",
        "policy_registry_verify",
    ] {
        assert_eq!(expected_rc(name), dumps(&list_ints(&[0])), "{name}");
    }
    for name in ["verdict_clock_scan", "verdict_clock_scan_selftest"] {
        assert_eq!(st(get(check(name), "cwd")), "<REPO>", "{name}");
    }
    let Value::Object(row) = check("policy_registry_verify") else {
        panic!("a check row is an object")
    };
    assert!(
        row.iter().all(|(k, _)| !k.clone().starts_with("as_of")),
        "{}",
        dumps(check("policy_registry_verify"))
    );
    let Value::Object(top) = &report else {
        panic!("the report is an object")
    };
    assert!(
        top.iter().all(|(k, _)| k.clone() != "policy_as_of"),
        "{}",
        dumps(&report)
    );
}

#[test]
fn launcher_help_and_usage_errors_have_distinct_channels() {
    let launcher = repo().join(".claude/policies/runtime/verify_distribution.sh");
    let cases = items(&golden("cli.json"));
    assert!(!cases.is_empty());
    for case in cases {
        let id = st(get(&case, "id"));
        let args: Vec<String> = items(get(&case, "args")).iter().map(st).collect();
        let out = Command::new("bash")
            .arg(&launcher)
            .args(&args)
            .env(
                "VERIFY_DISTRIBUTION_BIN",
                env!("CARGO_BIN_EXE_verify_distribution"),
            )
            .env_remove("COLUMNS")
            .stdin(Stdio::null())
            .output()
            .unwrap();
        let exit_code = get(&case, "exit_code").as_i64().unwrap() as i32;
        assert_eq!(out.status.code(), Some(exit_code), "{id}");
        if exit_code == 0 {
            let stdout = String::from_utf8_lossy(&out.stdout);
            assert!(
                stdout.contains("Usage: verify_distribution.sh") && stdout.contains("--json-out"),
                "{id}: {stdout}"
            );
            assert!(out.stderr.is_empty(), "{id}");
        } else {
            let stderr = String::from_utf8_lossy(&out.stderr);
            assert!(stderr.starts_with("error:"), "{id}: {stderr}");
            match id.as_str() {
                "PD-missing-value" => assert!(stderr.contains("--json-out"), "{id}: {stderr}"),
                "PD-json-out-value-looks-like-option" => {
                    assert!(stderr.contains("--bogus"), "{id}: {stderr}");
                }
                _ => {}
            }
            assert!(out.stdout.is_empty(), "{id}");
        }
    }
}

#[test]
fn child_run_reports_exit_status_and_output_tail() {
    let cwd = std::env::temp_dir();
    let shell = |name, script: &str, expected, env| {
        policy_distribution::run(
            name,
            &["sh".into(), "-c".into(), script.into()],
            expected,
            &cwd,
            env,
        )
    };

    let report = shell(
        "crlf",
        "printf 'a\\r\\nb\\rc'; printf 'e' >&2; exit 3",
        &[3, 0],
        &[],
    );
    assert_eq!(st(get(&report, "name")), "crlf");
    assert_eq!(get(&report, "ok"), &Value::Bool(true));
    assert_eq!(get(&report, "rc"), &json_int(3));
    assert_eq!(
        items(get(&report, "expected_rc")),
        [json_int(0), json_int(3)]
    );
    assert_eq!(st(get(&report, "stdout_tail")), "a\nb\nc");
    assert_eq!(st(get(&report, "stderr_tail")), "e");

    let report = shell(
        "tail",
        "i=0; while [ $i -lt 300 ]; do printf '가나다라'; i=$((i+1)); done",
        &[0],
        &[],
    );
    assert_eq!(get(&report, "ok"), &Value::Bool(true));
    assert_eq!(st(get(&report, "stdout_tail")), "가나다라".repeat(250));

    let report = shell("killed", "kill -9 $$", &[0], &[]);
    assert_eq!(get(&report, "ok"), &Value::Bool(false));
    assert_eq!(get(&report, "rc"), &json_int(-9));

    let report = shell(
        "env_override",
        "printf '%s|%s' \"$PYTHONDONTWRITEBYTECODE\" \"$X_OVR\"",
        &[0],
        &[("X_OVR", "v")],
    );
    assert_eq!(get(&report, "ok"), &Value::Bool(true));
    assert_eq!(st(get(&report, "stdout_tail")), "1|v");
}

#[test]
fn child_spawn_errors_report_the_program_and_working_directory() {
    let cwd = std::env::temp_dir();
    let missing = cwd
        .join("verify-distribution-missing-child")
        .join("missing");
    for (program, dir) in [
        (missing.to_str().unwrap(), cwd.as_path()),
        ("sh", missing.as_path()),
    ] {
        let report = policy_distribution::run("spawn", &[program.into()], &[0], dir, &[]);
        assert_eq!(get(&report, "ok"), &Value::Bool(false));
        assert_eq!(get(&report, "rc"), &Value::Null);
        assert_eq!(items(get(&report, "expected_rc")), [json_int(0)]);
        let error = st(get(&report, "error"));
        assert!(error.starts_with(&format!(
            "could not start {program:?} in {}: ",
            dir.display()
        )));
        assert!(
            error.contains(&std::io::Error::from_raw_os_error(2).to_string()),
            "{error}"
        );
    }
}
