use agent_runtime_support::repr_text::repr_float as float_repr;
use agent_runtime_support::serde_json::{self, Map, Value};
use policy_distribution::checks::{verify_with, Hooks};
use policy_distribution::{dict, json_int, json_str, list_ints, ordered_between_detail, shell_array, shipped_python_paths};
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
fn canon(v: &Value) -> String {
    match v {
        Value::Object(d) => {
            let mut parts: Vec<(String, String)> = d.iter().map(|(k, x)| (k.clone(), canon(x))).collect();
            parts.sort();
            format!("{{{}}}", parts.iter().map(|(k, x)| format!("{k:?}:{x}")).collect::<Vec<_>>().join(","))
        }
        Value::Array(l) => format!("[{}]", l.iter().map(canon).collect::<Vec<_>>().join(",")),
        other => agent_runtime_support::json::tight(other),
    }
}
fn toml_canon(v: &policy_distribution::toml::Value) -> String {
    use policy_distribution::toml::Value;
    match v {
        Value::Str(s) => agent_runtime_support::json::tight(&agent_runtime_support::serde_json::Value::String(s.clone())),
        Value::Int(n) => n.to_string(),
        Value::Float(f) => float_repr(*f),
        Value::Bool(b) => if *b { "true".into() } else { "false".into() },
        Value::Array(a) => format!("[{}]", a.iter().map(toml_canon).collect::<Vec<_>>().join(",")),
        Value::Table(t) => {
            let mut parts: Vec<(String, String)> = t.iter().map(|(k, x)| (k.clone(), toml_canon(x))).collect();
            parts.sort();
            format!("{{{}}}", parts.iter().map(|(k, x)| format!("{k:?}:{x}")).collect::<Vec<_>>().join(","))
        }
    }
}

fn sh(cmd: &str, cwd: &Path) {
    let st = Command::new("sh").arg("-c").arg(cmd).current_dir(cwd).status().unwrap();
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
    sh(&format!("git -C '{}' archive {rev} | tar -x -C '{}'", r.display(), dir.display()), &dir);
    sh("git init -q -b single-node . && git add -A", &dir);
    Tree(dir)
}

fn with_launcher(tree: &Path) {
    std::fs::write(tree.join(".claude/policies/runtime/policy_registry.sh"), "#!/bin/bash\n").unwrap();
}

fn norm_str(text: &str, tree: &Path, py: &str) -> String {
    text.replace(&tree.to_string_lossy().to_string(), "<REPO>").replace(py, "<PY>")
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

fn expected_argv(name: &str, golden_argv: &[String]) -> Vec<String> {
    let to_sh = |a: &str| a.replace(".py", ".sh");
    match name {
        "antipattern_scan_selftest" | "constitution_lint_selftest" | "doc_naming_shim_selftest" => {
            vec!["bash".into(), to_sh(&golden_argv[1]), golden_argv[2].clone()]
        }
        "runtime_regression_selftest" => vec!["bash".into(), ".claude/policies/runtime/runtime_selftest.sh".into()],
        "policy_registry_verify" => {
            let mut v = vec!["bash".into(), to_sh(&golden_argv[1])];
            v.extend(golden_argv[2..].iter().cloned());
            v
        }
        "production_claim_predicates" => vec!["bash".into(), to_sh(&golden_argv[1])],
        "production_companion_predicates" => vec![
            "bash".into(),
            "-c".into(),
            "set -u; n=0; for f in \"$1\"/*_predicate.sh; do [ -f \"$f\" ] || continue; n=$((n+1)); bash \"$f\" || exit $?; done; [ \"$n\" -gt 0 ] || exit 5".into(),
            "bash".into(),
            golden_argv[5].clone(),
        ],
        "hint_selftest" => vec!["bash".into(), ".claude/skills/hint-publisher/scripts/hint.sh".into(), "--self-test".into()],
        "hint_bench_section_selftest" => vec!["bash".into(), ".claude/skills/hint-publisher/scripts/render_bench_section.sh".into(), "--selftest".into()],
        "hint_image_git_release_selftest" => [
            "bash", ".claude/skills/terraforming_node/scripts/rust_bootstrap.sh", "exec", "--", "cargo", "test", "--offline", "--locked",
            "--release", "--manifest-path", ".claude/skills/hint-publisher/rust/Cargo.toml", "--target-dir",
            ".claude/skills/hint-publisher/rust/target", "--test", "artifacts_cases", "image_git_release",
        ].iter().map(|s| s.to_string()).collect(),
        n if LAUNCHER_SWITCHED.contains(&n) || n.starts_with("upstream_help:") => {
            let rest: Vec<&String> = golden_argv[1..].iter().skip_while(|a| a.as_str() == "-B").collect();
            let script = if n == "recipe_info_only_gate" {
                ".claude/skills/vllm-recipe-explorer/scripts/recipe.sh".to_string()
            } else {
                to_sh(rest[0])
            };
            let mut v = vec!["bash".into(), script];
            v.extend(rest[1..].iter().map(|a| (*a).clone()));
            v
        }
        _ => golden_argv.to_vec(),
    }
}

const LAUNCHER_SWITCHED: &[&str] = &[
    "upstream_slave_forward_selftest",
    "upstream_render_dockerfile_selftest",
    "recipe_info_only_gate",
    "recipe_serve_knob_parity",
    "recipe_parse_config_selftest",
    "recipe_estimate_vram_selftest",
    "recipe_run_trial_selftest",
    "upstream_budget_preflight_selftest",
    "upstream_layer_ledger_selftest",
    "upstream_push_branches_selftest",
    "upstream_branch_sync_mechanics_selftest",
    "recipe_preload_ram_gate_selftest",
    "recipe_escalation_predicate_selftest",
    "recipe_rope_translate_selftest",
    "recipe_gmu_roles_batch_selftest",
    "terraform_agent_guard_selftest",
    "blackbox_session_selftest",
    "terraform_render_selftest",
    "terraform_staleness_gate_selftest",
    "agent_control_selftest",
    "terraform_relay_selftest",
    "terraform_bootstrap_canary_selftest",
    "terraform_check_sub_hint_equip_selftest",
    "terraform_library_access_selftest",
    "harness_switch_integration_selftest",
    "claude_native_events_selftest",
    "terraform_bootstrap_permissions_selftest",
    "terraform_sub_hint_write_scopes_selftest",
    "campaign_lifecycle_selftest",
];

const ADDED_CHECKS: &[&str] = &[
    "inline_python_scan",
    "verdict_clock_scan",
    "verdict_clock_scan_selftest",
];

fn renamed(name: &str) -> String {
    match name.strip_prefix("upstream_help:") {
        Some(f) => format!("upstream_help:{}", f.replace(".py", ".sh")),
        None => name.to_string(),
    }
}

fn stub_report(tree: &Path, py: &str) -> Value {
    let run = |name: &str, argv: &[String], expected: &[i64], cwd: &Path, env: &[(&str, &str)]| -> Value {
        let mut e: Vec<i64> = expected.to_vec();
        e.sort();
        let mut envd = Map::new();
        for (k, v) in env {
            envd.insert(k.to_string(), json_str(v));
        }
        dict(vec![
            ("name", json_str(name)),
            ("ok", Value::Bool(true)),
            ("rc", json_int(0)),
            ("expected_rc", list_ints(&e)),
            ("argv", Value::Array(argv.iter().map(|a| json_str(a)).collect())),
            ("cwd", json_str(&cwd.to_string_lossy())),
            ("env", Value::Object(envd)),
        ])
    };
    let gitless = |_: &Path| {
        vec![
            dict(vec![("name", json_str("gitless_hint_match")), ("ok", Value::Bool(true)), ("stub", Value::Bool(true))]),
            dict(vec![("name", json_str("gitless_hint_match_reads_index")), ("ok", Value::Bool(true)), ("stub", Value::Bool(true))]),
        ]
    };
    let flag = |_: &Path| false;
    let hooks = Hooks { run: &run, gitless: &gitless, flag_issued: &flag };
    let report = verify_with(tree, &hooks).expect("no uncaught exception");
    norm(&report, tree, py)
}

fn port_single_up_calls(tree: &Path) {
    let p = tree.join(".claude/skills/upstream-version-watch/scripts/single_serve_up.sh");
    let Ok(t) = std::fs::read_to_string(&p) else { return };
    let t = t
        .replace("bash \"${_CI%.py}.sh\" --grounding-check", "bash \"$_CI\" --grounding-check")
        .replace("python3 \"$SESSION_PY\" \"${DECL_ARGS[@]}\"", "bash \"$SESSION_SH\" \"${DECL_ARGS[@]}\"");
    std::fs::write(&p, t).unwrap();
    sh("git add -A", tree);
}

fn compare_reports(golden_name: &str, mutate: bool) {
    let g = golden(golden_name);
    let rev = st(get(&g, "rev"));
    let tree = frozen_tree(&rev, if mutate { "mut" } else { "base" });
    port_single_up_calls(&tree.0);
    if mutate {
        apply_mutations(&tree.0);
        sh("git add -A", &tree.0);
    }
    with_launcher(&tree.0);
    let py = "/usr/bin/python3-golden-stub";
    let got = stub_report(&tree.0, py);
    let want = get(&g, "report");
    for key in ["schema_version", "repo", "verdict"] {
        assert_eq!(dumps(get(&got, key)), dumps(get(want, key)), "{golden_name}: top-level {key}");
    }
    let gc: Vec<Value> = items(get(&got, "checks")).into_iter().filter(|c| !ADDED_CHECKS.contains(&st(get(c, "name")).as_str())).collect();
    for added in ADDED_CHECKS {
        let n = items(get(&got, "checks")).iter().filter(|c| st(get(c, "name")) == *added).count();
        assert_eq!(n, 1, "{golden_name}: added check {added} appears exactly once");
    }
    let wc = items(get(want, "checks"));
    let names = |v: &[Value]| v.iter().map(|c| renamed(&st(get(c, "name")))).collect::<Vec<_>>();
    assert_eq!(names(&gc), names(&wc), "{golden_name}: check names/order");
    let mut argv_changed = 0;
    for (g1, w1) in gc.iter().zip(wc.iter()) {
        let mut w1 = w1.clone();
        let golden_name_of_check = st(get(&w1, "name"));
        let name = renamed(&golden_name_of_check);
        if name != golden_name_of_check {
            policy_distribution::update(&mut w1, vec![("name", json_str(&name))]);
        }
        if let Some(argv) = policy_distribution::get(&w1, "argv") {
            let wargv: Vec<String> = items(argv).iter().map(st).collect();
            let wargv: Vec<String> = wargv.iter().map(|a| a.replace("<PY>", py)).collect();
            let exp = expected_argv(&name, &wargv);
            if exp != wargv {
                argv_changed += 1;
            }
            let exp: Vec<String> = exp.iter().map(|a| a.replace(py, "<PY>")).collect();
            policy_distribution::update(&mut w1, vec![("argv", Value::Array(exp.iter().map(|a| json_str(a)).collect()))]);
        }
        if name == "hint_image_git_release_selftest" {
            policy_distribution::update(&mut w1, vec![("cwd", json_str("<REPO>"))]);
        }
        assert_eq!(dumps(g1), dumps(&w1), "{golden_name}: check {name}");
    }
    assert_eq!(argv_changed, 7 + LAUNCHER_SWITCHED.len() + 9 + 3, "the seven policy-program checks plus the ported upstream/recipe/blackbox launchers (17 named + 9 upstream_help) plus the three hint-publisher programs change their argv");
}

fn apply_mutations(tree: &Path) {
    let muts = golden("mutations.json");
    for m in items(&muts) {
        let p = tree.join(st(get(&m, "path")));
        match st(get(&m, "op")).as_str() {
            "append" => {
                let t = std::fs::read_to_string(&p).unwrap();
                std::fs::write(&p, t + &st(get(&m, "text"))).unwrap();
            }
            "write" => {
                std::fs::create_dir_all(p.parent().unwrap()).unwrap();
                std::fs::write(&p, st(get(&m, "text"))).unwrap();
            }
            "write_bytes_hex" => {
                let h = st(get(&m, "hex"));
                let bytes: Vec<u8> = (0..h.len()).step_by(2).map(|i| u8::from_str_radix(&h[i..i + 2], 16).unwrap()).collect();
                std::fs::write(&p, bytes).unwrap();
            }
            "delete" => std::fs::remove_file(&p).unwrap(),
            "replace" => {
                let t = std::fs::read_to_string(&p).unwrap();
                let count = match get(&m, "count") {
                    Value::Number(n) => n.as_u64().unwrap() as usize,
                    _ => 0,
                };
                let (old, new) = (st(get(&m, "old")), st(get(&m, "new")));
                let out = if count == 0 { t.replace(&old, &new) } else { t.replacen(&old, &new, count) };
                std::fs::write(&p, out).unwrap();
            }
            other => panic!("unknown op {other}"),
        }
    }
}

#[test]
fn verify_static_report_matches_original() {
    compare_reports("verify_static.json", false);
}

#[test]
fn missing_policy_launcher_fails_closed() {
    let tree = frozen_tree("b1f3563e", "nolauncher");
    let report = stub_report(&tree.0, "/usr/bin/python3-golden-stub");
    let checks = items(get(&report, "checks"));
    let c = checks.iter().find(|c| st(get(c, "name")) == "policy_registry_verify").unwrap();
    assert_eq!(dumps(c), dumps(&dict(vec![
        ("name", json_str("policy_registry_verify")),
        ("ok", Value::Bool(false)),
        ("error", json_str("missing .claude/policies/runtime/policy_registry.sh")),
    ])));
    assert_eq!(st(get(&report, "verdict")), "FAIL");
}

#[test]
fn verify_static_failing_branches_match_original() {
    compare_reports("verify_static_mutated.json", true);
}

#[test]
fn assert_detector_matches_ast() {
    let g = golden("asserts.json");
    let tree = frozen_tree("b1f3563e", "ast");
    let files = match get(&g, "files") {
        Value::Object(d) => d.clone(),
        _ => panic!(),
    };
    let paths = shipped_python_paths(&tree.0);
    let rels: Vec<String> = paths.iter().map(|p| p.strip_prefix(&tree.0).unwrap().to_string_lossy().into_owned()).collect();
    let want: Vec<String> = files.iter().map(|(k, _)| k.clone()).collect();
    assert_eq!(rels, want, "shipped python set and order");
    for (p, r) in paths.iter().zip(rels.iter()) {
        let text = std::fs::read_to_string(p).unwrap();
        let mut lines = policy_distribution::pyassert::assert_lines(&text, r).unwrap();
        lines.sort();
        let got = list_ints(&lines.iter().map(|&n| n as i64).collect::<Vec<_>>());
        assert_eq!(dumps(&got), dumps(files.get(r).unwrap()), "{r}");
    }
    let snippets = match get(&g, "snippets") {
        Value::Object(d) => d.clone(),
        _ => panic!(),
    };
    for (k, case) in snippets.iter() {
        let key = k.clone();
        let text = st(get(case, "text"));
        let res = policy_distribution::pyassert::assert_lines(&text, &key);
        match policy_distribution::get(case, "error") {
            Some(e) => assert_eq!(res.unwrap_err(), st(e), "{key}"),
            None => {
                let mut lines = res.unwrap();
                lines.sort();
                assert_eq!(dumps(&list_ints(&lines.iter().map(|&n| n as i64).collect::<Vec<_>>())), dumps(get(case, "lines")), "{key}");
            }
        }
    }
}

#[test]
fn toml_subset_matches_tomllib() {
    let g = golden("toml.json");
    let cases = match g {
        Value::Object(d) => d.clone(),
        _ => panic!(),
    };
    for (k, case) in cases.iter() {
        let key = k.clone();
        let res = policy_distribution::toml::loads(&st(get(case, "text")));
        match policy_distribution::get(case, "error") {
            Some(e) => assert_eq!(res.unwrap_err().0, st(e), "{key}"),
            None => {
                let table = res.unwrap_or_else(|e| panic!("{key}: {}", e.0));
                let got = toml_canon(&policy_distribution::toml::Value::Table(table));
                assert_eq!(got, canon(get(case, "value")), "{key}");
            }
        }
    }
}

#[test]
fn shell_arrays_and_order_detail_match() {
    let g = golden("shell.json");
    let tree = frozen_tree("b1f3563e", "sh");
    let sources = [
        ("sync_branches", ".claude/skills/upstream-version-watch/scripts/sync_branches.sh"),
        ("sync_to_sub", ".claude/skills/upstream-version-watch/scripts/sync_to_sub.sh"),
    ];
    for case in items(get(&g, "arrays")) {
        let source = st(get(&case, "source"));
        let text = match sources.iter().find(|(l, _)| *l == source) {
            Some((_, rel)) => policy_distribution::pytext::read_text(&tree.0.join(rel)).unwrap(),
            None => st(get(&case, "text")),
        };
        let got: Vec<String> = shell_array(&text, &st(get(&case, "name"))).into_iter().collect();
        assert_eq!(dumps(&policy_distribution::list_strs(&got)), dumps(get(&case, "value")), "{source} {}", st(get(&case, "name")));
    }
    for case in items(get(&g, "orders")) {
        let toks: Vec<String> = items(get(&case, "tokens")).iter().map(st).collect();
        let toks: Vec<&str> = toks.iter().map(|s| s.as_str()).collect();
        let (_, detail) = ordered_between_detail(&st(get(&case, "text")), &st(get(&case, "marker")), &st(get(&case, "end")), &toks);
        assert_eq!(dumps(&detail), dumps(get(&case, "value")));
    }
}

#[test]
fn the_retired_policy_as_of_option_is_a_usage_error() {
    for args in [&["--policy-as-of", "2026-11-16"][..], &["--policy-as-of=2026-11-16"][..], &["--pol", "2026-11-16"][..]] {
        let out = Command::new(env!("CARGO_BIN_EXE_verify_distribution"))
            .args(args)
            .env_remove("COLUMNS")
            .stdin(Stdio::null())
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(2), "{args:?}: {stderr}");
        assert!(stderr.ends_with(&format!(": error: unrecognized arguments: {}\n", args.join(" "))), "{args:?}: {stderr}");
        assert!(out.stdout.is_empty(), "{args:?}");
    }
}

#[test]
fn the_clock_scan_and_the_policy_audit_are_wired_as_documented() {
    let tree = frozen_tree("b1f3563e", "wiring");
    with_launcher(&tree.0);
    let report = stub_report(&tree.0, "/usr/bin/python3-golden-stub");
    let checks = items(get(&report, "checks"));
    let names: Vec<String> = checks.iter().map(|c| st(get(c, "name"))).collect();
    let scan = names.iter().position(|n| n == "inline_python_scan").expect("inline_python_scan");
    assert_eq!(names[scan + 1..scan + 3], ["verdict_clock_scan", "verdict_clock_scan_selftest"], "{names:?}");
    let check = |name: &str| checks.iter().find(|c| st(get(c, "name")) == name).unwrap_or_else(|| panic!("{name}"));
    let argv = |name: &str| items(get(check(name), "argv")).iter().map(st).collect::<Vec<_>>();
    let expected_rc = |name: &str| dumps(get(check(name), "expected_rc"));
    let launcher = ".claude/policies/runtime/verdict_clock_scan.sh";
    assert_eq!(argv("verdict_clock_scan"), ["bash", launcher, "check", "--repo", "."]);
    assert_eq!(argv("verdict_clock_scan_selftest"), ["bash", launcher, "--self-test"]);
    assert_eq!(argv("policy_registry_verify"), ["bash", "<REPO>/.claude/policies/runtime/policy_registry.sh", "verify", "--repo-root", "<REPO>"]);
    for name in ["verdict_clock_scan", "verdict_clock_scan_selftest", "policy_registry_verify"] {
        assert_eq!(expected_rc(name), dumps(&list_ints(&[0])), "{name}");
    }
    for name in ["verdict_clock_scan", "verdict_clock_scan_selftest"] {
        assert_eq!(st(get(check(name), "cwd")), "<REPO>", "{name}");
    }
    let Value::Object(row) = check("policy_registry_verify") else { panic!("a check row is an object") };
    assert!(row.iter().all(|(k, _)| !k.clone().starts_with("as_of")), "{}", dumps(check("policy_registry_verify")));
    let Value::Object(top) = &report else { panic!("the report is an object") };
    assert!(top.iter().all(|(k, _)| k.clone() != "policy_as_of"), "{}", dumps(&report));
}

#[test]
fn launcher_help_and_usage_errors_match_goldens() {
    let launcher = repo().join(".claude/policies/runtime/verify_distribution.sh");
    let cases = items(&golden("cli.json"));
    assert!(!cases.is_empty());
    for case in cases {
        let id = st(get(&case, "id"));
        let args: Vec<String> = items(get(&case, "args")).iter().map(st).collect();
        let out = Command::new("bash")
            .arg(&launcher)
            .args(&args)
            .env("VERIFY_DISTRIBUTION_BIN", env!("CARGO_BIN_EXE_verify_distribution"))
            .env_remove("COLUMNS")
            .stdin(Stdio::null())
            .output()
            .unwrap();
        let exit_code = match get(&case, "exit_code") {
            Value::Number(n) => n.as_i64().unwrap() as i32,
            other => panic!("{id}: exit_code is not an int: {other:?}"),
        };
        assert_eq!(String::from_utf8_lossy(&out.stdout), st(get(&case, "stdout")), "{id}: stdout");
        assert_eq!(String::from_utf8_lossy(&out.stderr), st(get(&case, "stderr")), "{id}: stderr");
        assert_eq!(out.status.code(), Some(exit_code), "{id}: exit code");
    }
}

#[test]
fn child_run_result_matches_original_run() {
    let tree = frozen_tree("b1f3563e", "run");
    for row in items(&golden("run.json")) {
        let case = get(&row, "case");
        let argv: Vec<String> = items(get(case, "argv")).iter().map(st).collect();
        let expected: Vec<i64> = items(get(case, "expected"))
            .iter()
            .map(|v| match v {
                Value::Number(n) => n.as_i64().unwrap(),
                _ => panic!(),
            })
            .collect();
        let cwd = policy_distribution::get(case, "cwd").map(|c| PathBuf::from(st(c))).unwrap_or_else(|| tree.0.clone());
        let env_pairs: Vec<(String, String)> = match policy_distribution::get(case, "env").map(|e| e) {
            Some(Value::Object(d)) => d.iter().map(|(k, v)| (k.clone(), st(v))).collect(),
            _ => vec![],
        };
        let env: Vec<(&str, &str)> = env_pairs.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        let name = st(get(case, "name"));
        let got = policy_distribution::run(&name, &argv, &expected, &cwd, &env);
        assert_eq!(dumps(&got), dumps(get(&row, "result")), "{name}");
    }
}
