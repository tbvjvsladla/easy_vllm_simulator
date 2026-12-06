//! What an agent running `verify_distribution.sh` reads from it (evs-rust-261122 c3, decision h13; named in workflow.md
//! and the adversarial-benchmark SKILL.md): a failing checkout is exit 1 with one JSON report on stdout whose `verdict`
//! is FAIL, and `--json-out PATH` writes that same report to PATH. Observed behaviour only; no external command.

use agent_runtime_support::serde_json::{self, Value};
use std::path::{Path, PathBuf};
use std::process::Command;

const LAUNCHER_REL: &str = ".claude/policies/runtime/verify_distribution.sh";

fn root() -> PathBuf {
    std::fs::canonicalize(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")).unwrap()
}

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        if let Err(e) = std::fs::remove_dir_all(&self.0) {
            if e.kind() != std::io::ErrorKind::NotFound && !std::thread::panicking() {
                panic!("removing {}: {e}", self.0.display());
            }
        }
    }
}

fn scratch(prefix: &str) -> Scratch {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let p = loop {
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!("{prefix}-{}-{n}", std::process::id()));
        match std::fs::create_dir(&p) {
            Ok(()) => break p,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => panic!("cannot create {}: {e}", p.display()),
        }
    };
    Scratch(std::fs::canonicalize(&p).unwrap())
}

/// A scratch checkout holding a copy of the launcher and the two files the run reads before its first check
/// (`.dockerignore`, terraforming_node SKILL.md); everything else is absent, so the checks that need it fail.
fn failing_checkout() -> Scratch {
    let s = scratch("policy-distribution-caller");
    let launcher = s.0.join(LAUNCHER_REL);
    std::fs::create_dir_all(launcher.parent().unwrap()).unwrap();
    std::fs::copy(root().join(LAUNCHER_REL), &launcher).unwrap();
    std::fs::write(s.0.join(".dockerignore"), "").unwrap();
    let skill = s.0.join(".claude/skills/terraforming_node/SKILL.md");
    std::fs::create_dir_all(skill.parent().unwrap()).unwrap();
    std::fs::write(skill, "").unwrap();
    s
}

#[test]
fn a_failing_checkout_is_exit_1_with_the_fail_report_on_stdout_and_in_json_out() {
    let s = failing_checkout();
    let report = s.0.join("report.json");
    let out = Command::new("bash")
        .arg(s.0.join(LAUNCHER_REL))
        .args(["--json-out", report.to_str().unwrap()])
        .env(
            "VERIFY_DISTRIBUTION_BIN",
            env!("CARGO_BIN_EXE_verify_distribution"),
        )
        .current_dir(&s.0)
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(
        out.status.code(),
        Some(1),
        "stderr:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(stdout.contains("\"verdict\": \"FAIL\""), "{stdout}");
    let written = std::fs::read_to_string(&report).unwrap();
    assert_eq!(
        written.trim_end(),
        stdout.trim_end(),
        "--json-out holds the report printed on stdout"
    );
}

fn launch(s: &Scratch, args: &[&str]) -> std::process::Output {
    Command::new("bash")
        .arg(s.0.join(LAUNCHER_REL))
        .args(args)
        .env(
            "VERIFY_DISTRIBUTION_BIN",
            env!("CARGO_BIN_EXE_verify_distribution"),
        )
        .current_dir(&s.0)
        .output()
        .unwrap()
}

/// The command line (evs-rust-261122 c7, decision h11): `-h` is exit 0 with the help on stdout and stderr empty; a usage
/// error (unknown option — the retired `--policy-as-of` included —, `--json-out` without its value, a stray positional,
/// a value given to `--help`) is exit 2 with
/// the message on stderr, nothing on stdout and no check run; `--json-out=PATH` is `--json-out PATH`. Texts not fixed.
#[test]
fn help_usage_errors_and_the_equals_form() {
    let s = failing_checkout();
    for args in [&["-h"][..], &["--help"]] {
        let out = launch(&s, args);
        assert_eq!(out.status.code(), Some(0), "{args:?}");
        assert!(
            String::from_utf8_lossy(&out.stdout).contains("--json-out"),
            "{args:?}"
        );
        assert_eq!(String::from_utf8_lossy(&out.stderr), "", "{args:?}");
    }
    let retired: [&[&str]; 2] = [
        &["--policy-as-of", "2026-11-16"],
        &["--policy-as-of=2026-11-16"],
    ];
    for args in [
        &["--bogus"][..],
        &["--json-out"],
        &["extra"],
        &["--help=x"],
        &["--json-out", "a", "extra"],
    ]
    .into_iter()
    .chain(retired)
    {
        let out = launch(&s, args);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert_eq!(String::from_utf8_lossy(&out.stdout), "", "{args:?}");
        assert!(!out.stderr.is_empty(), "{args:?}");
    }
    let (a, b) = (s.0.join("a.json"), s.0.join("b.json"));
    let eq = format!("--json-out={}", b.to_str().unwrap());
    let x = launch(&s, &["--json-out", a.to_str().unwrap()]);
    let y = launch(&s, &[eq.as_str()]);
    assert_eq!(x.status.code(), Some(1));
    assert_eq!(y.status.code(), Some(1));
    assert_eq!(x.stdout, y.stdout);
    assert_eq!(std::fs::read(&a).unwrap(), std::fs::read(&b).unwrap());
}

/// The report's `checks` names in report order for the failing checkout: a closed list, so adding, dropping or
/// reordering a check is a change to this test. A full checkout adds the checks whose inputs exist (the `sub_*` group
/// stands as one `sub_relocation_contract` here). `shipped_python_has_no_bare_assert` is gone with the `.py` scan (no
/// tracked `.py` remains).
const CHECK_NAMES: &[&str] = &[
    "codex_entry_and_skill_closure",
    "codex_gitless_discovery_selftest",
    "codex_build_context_excludes",
    "scratch_dirs_untracked",
    "root_absent:scripts",
    "exact_public_skill_set",
    "trust_owner_paths:.claude/policies/registry.yaml",
    "trust_owner_paths:.claude/policies/claim_bindings.json",
    "local_exact_relocation_tombstones",
    "sub_relocation_contract",
    "terraform_owner_doc_skeletons",
    "upstream_owner_build_plane_assets",
    "upstream_owner_build_plane_content",
    "upstream_owner_runtime_patch_pairing",
    "shipped_arch_approval_provenance",
    "owner_host_safety_documentation",
    "owner_doc_naming_documentation",
    "hint_selftest",
    "hint_image_git_release_selftest",
    "hint_bench_section_selftest",
    "terraform_scan_selftest_legacy",
    "terraform_scan_p1_native_selfcheck",
    "terraform_render_selftest",
    "terraform_node_role_contract_selftest",
    "terraform_library_access_selftest",
    "terraform_staleness_gate_selftest",
    "terraform_manifest_contract_selftest",
    "antipattern_scan_selftest",
    "constitution_lint_selftest",
    "agent_control_selftest",
    "harness_switch_integration_selftest",
    "claude_native_events_selftest",
    "terraform_turn_budget_selftest",
    "terraform_relay_selftest",
    "terraform_bootstrap_canary_selftest",
    "terraform_bootstrap_permissions_selftest",
    "terraform_rust_bootstrap_selftest",
    "terraform_sub_hint_write_scopes_selftest",
    "terraform_check_sub_hint_equip_selftest",
    "terraform_agent_guard_selftest",
    "terraform_node_identity_selftest",
    "terraform_host_safety_mem_watchdog_selftest",
    "terraform_budget_renew_loop_selftest",
    "runtime_regression_selftest",
    "inline_python_scan",
    "verdict_clock_scan",
    "verdict_clock_scan_selftest",
    "code_table_scan",
    "code_table_scan_selftest",
    "gitless_hint_match",
    "upstream_slave_forward_selftest",
    "upstream_render_dockerfile_selftest",
    "upstream_help:resolve_torch_pin.sh",
    "upstream_help:resolve_ngc_tag.sh",
    "upstream_help:resolve_build_track.sh",
    "upstream_help:resolve_wheel.sh",
    "upstream_help:render_dockerfile.sh",
    "upstream_help:regen_requirements.sh",
    "upstream_help:classify_failure.sh",
    "upstream_help:check_smoke_model.sh",
    "upstream_help:slave_forward.sh",
    "recipe_info_only_gate",
    "benchmark_info_only_gate",
    "recipe_serve_knob_parity",
    "benchmark_verdict_fixture",
    "benchmark_verdict_selftest",
    "recipe_parse_config_selftest",
    "recipe_estimate_vram_selftest",
    "recipe_run_trial_selftest",
    "campaign_init_selftest",
    "campaign_lifecycle_selftest",
    "campaign_template_validator_selftest",
    "blackbox_session_selftest",
    "benchmark_sweep_meta_selftest",
    "benchmark_sweep_stop_selftest",
    "benchmark_parse_bench_native_selftest",
    "benchmark_roofline_native_selftest",
    "benchmark_judge_authority_required",
    "benchmark_judge_authority_accepted",
    "benchmark_judge_bench_selftest",
    "benchmark_bench_tool_pin_selftest",
    "benchmark_guidellm_version_selftest",
    "benchmark_parse_guidellm_selftest",
    "benchmark_classify_cell_selftest",
    "benchmark_sweep_map_selftest",
    "benchmark_naming_selftest",
    "benchmark_dataset_prep_selftest",
    "benchmark_repeat_axis_selftest",
    "benchmark_sweep_repeats_selftest",
    "benchmark_bench_preset_selftest",
    "benchmark_lite_report_selftest",
    "benchmark_lite_gate_conformance",
    "benchmark_lite_gate_selftest",
    "upstream_single_up_requires_config",
    "upstream_single_up_rejects_unknown_arg",
    "upstream_inventory_rejects_unknown_topology",
    "upstream_budget_preflight_selftest",
    "upstream_layer_ledger_selftest",
    "upstream_push_branches_selftest",
    "upstream_branch_sync_mechanics_selftest",
    "recipe_preload_ram_gate_selftest",
    "recipe_escalation_predicate_selftest",
    "recipe_rope_translate_selftest",
    "benchmark_broad_search_confirm_gate",
    "benchmark_broad_search_provenance_precheck",
    "benchmark_broad_search_cell_args",
    "benchmark_resolve_topology_selftest",
    "recipe_gmu_roles_batch_selftest",
    "wiki_native_shelf_and_transport",
    "wiki_native_format_check",
    "wiki_doc_naming_selftest",
    "doc_naming_shim_selftest",
    "policy_registry_verify",
    "single_up_grounding_before_any_state",
    "production_claim_predicates",
];

#[test]
fn the_report_lists_its_checks_by_name_in_a_fixed_order() {
    let s = failing_checkout();
    let out = Command::new("bash")
        .arg(s.0.join(LAUNCHER_REL))
        .env(
            "VERIFY_DISTRIBUTION_BIN",
            env!("CARGO_BIN_EXE_verify_distribution"),
        )
        .current_dir(&s.0)
        .output()
        .unwrap();
    let report: Value =
        serde_json::from_slice(&out.stdout).expect("the report is one JSON document");
    let names: Vec<&str> = report["checks"]
        .as_array()
        .expect("checks list")
        .iter()
        .map(|c| c["name"].as_str().expect("check name"))
        .collect();
    assert_eq!(names, CHECK_NAMES);
}

/// A scratch root holding what `codex_entry_and_skill_closure` reads, copied from this checkout.
fn codex_root() -> Scratch {
    let s = scratch("policy-distribution-codex");
    let mut paths: Vec<String> = [
        "AGENTS.md",
        "CLAUDE.md",
        ".codex/config.toml",
        ".claude/rules/workflow.md",
        ".claude/rules/docs.md",
        ".claude/rules/strategy.topology.md",
    ]
    .iter()
    .map(|p| p.to_string())
    .collect();
    for n in policy_distribution::checks::EXPECTED_SKILLS {
        paths.push(format!(".agents/skills/{n}/SKILL.md"));
        paths.push(format!(".claude/skills/{n}/SKILL.md"));
    }
    for p in &paths {
        let dst = s.0.join(p);
        std::fs::create_dir_all(dst.parent().unwrap()).unwrap();
        std::fs::copy(root().join(p), &dst).unwrap();
    }
    s
}

fn codex_defects(s: &Scratch, config: Option<&str>) -> Vec<String> {
    if let Some(text) = config {
        std::fs::write(s.0.join(".codex/config.toml"), text).unwrap();
    }
    let report = policy_distribution::codex_discovery_checks(&s.0);
    report["defects"]
        .as_array()
        .expect("defects list")
        .iter()
        .map(|d| d.as_str().expect("defect").to_string())
        .collect()
}

const PERMISSIONS: &str = "default_permissions = \":danger-full-access\"\n";
const APPROVAL: &str = "approval_policy = \"never\"\n";

#[test]
fn retired_policy_date_options_fail_before_creating_the_report() {
    let s = failing_checkout();
    let report = s.0.join("report.json");
    for old in [
        &["--policy-as-of", "2026-11-16"][..],
        &["--policy-as-of=2026-11-16"][..],
        &["--pol", "2026-11-16"][..],
    ] {
        let output = Command::new("/bin/bash")
            .arg(s.0.join(LAUNCHER_REL))
            .args(["--json-out", report.to_str().unwrap()])
            .args(old)
            .env_clear()
            .env("PATH", "")
            .env(
                "VERIFY_DISTRIBUTION_BIN",
                env!("CARGO_BIN_EXE_verify_distribution"),
            )
            .current_dir(&s.0)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2));
        assert!(output.stdout.is_empty());
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(stderr.contains("Usage: verify_distribution.sh"), "{stderr}");
        assert!(
            stderr.contains(old[0].split('=').next().unwrap()),
            "{stderr}"
        );
        assert!(!report.exists());
    }
}

/// The config retains the built-in default, disables approvals, and rejects legacy overrides and unapproved custom profiles.
#[test]
fn the_codex_config_facts_are_each_a_named_defect() {
    let s = codex_root();
    assert_eq!(
        codex_defects(&s, None),
        Vec::<String>::new(),
        "this checkout's .codex/config.toml"
    );
    let cases: [(String, &str); 10] = [
        (
            format!("default_permissions = \"vllm-main\"\n{APPROVAL}"),
            "main-permission-profile",
        ),
        (APPROVAL.to_string(), "main-permission-profile"),
        (
            format!("default_permissions = 1\n{APPROVAL}"),
            "main-permission-profile",
        ),
        (
            format!("{PERMISSIONS}approval_policy = \"on-request\"\n"),
            "main-approval-policy",
        ),
        (PERMISSIONS.to_string(), "main-approval-policy"),
        (
            format!("{PERMISSIONS}{APPROVAL}\n[permissions.vllm-main]\nextends = \":workspace\"\n"),
            "unexpected-custom-permission-profiles",
        ),
        (
            format!("{PERMISSIONS}{APPROVAL}permissions = {{}}\n"),
            "unexpected-custom-permission-profiles",
        ),
        (
            format!("sandbox_mode = \"workspace-write\"\n{PERMISSIONS}{APPROVAL}"),
            "legacy-sandbox-overrides-profile",
        ),
        (
            format!("{PERMISSIONS}{APPROVAL}\n[sandbox_workspace_write]\nnetwork_access = true\n"),
            "legacy-sandbox-overrides-profile",
        ),
        (
            format!("{PERMISSIONS}{APPROVAL}sandbox_workspace_write = {{}}\n"),
            "legacy-sandbox-overrides-profile",
        ),
    ];
    for (text, defect) in cases {
        assert_eq!(codex_defects(&s, Some(&text)), [defect], "{text}");
    }
}

#[test]
fn c22_main_is_optional_and_requires_the_complete_restricted_profile() {
    let s = codex_root();
    let plain = format!("{PERMISSIONS}{APPROVAL}");
    assert!(codex_defects(&s, Some(&plain)).is_empty());
    let config = format!(
        "{plain}
[permissions.c22-b-main.filesystem]
\":root\" = \"read\"

[permissions.c22-b-main.filesystem.\":workspace_roots\"]
\".claude/rules\" = \"write\"
\".claude/rust\" = \"write\"
\".claude/schemas\" = \"write\"
\".claude/skills\" = \"write\"
\".claude/policies\" = \"write\"
\".claude/runtime\" = \"write\"
\".git\" = \"write\"
\".git/config\" = \"read\"
\".git/config.worktree\" = \"read\"
\".git/hooks\" = \"read\"

[permissions.c22-b-main.network]
enabled = false
"
    );
    assert!(codex_defects(&s, Some(&config)).is_empty());
    let makes_default = config.replace(":danger-full-access", "c22-b-main");
    assert_eq!(
        codex_defects(&s, Some(&makes_default)),
        ["main-permission-profile"]
    );
    let extra_profile = format!("{config}\n[permissions.c22-b-sub]\n");
    assert_eq!(
        codex_defects(&s, Some(&extra_profile)),
        ["unexpected-custom-permission-profiles"]
    );
    for (old, new) in [
        ("c22-b-main", "c22-b-sub"),
        ("enabled = false", "enabled = true"),
        ("enabled = false", "enabled = \"false\""),
        ("enabled = false", "enabled = false\nextra = true"),
        ("enabled = false", ""),
        ("\":root\" = \"read\"", "\":root\" = \"write\""),
        ("\".git/config\" = \"read\"", "\".git/config\" = \"write\""),
        ("\".git/config.worktree\" = \"read\"", ""),
        ("\".git/hooks\" = \"read\"", ""),
        ("\".claude/rust\" = \"write\"", ""),
        ("\".claude/rust\"", "\"/fixture/main/.claude/rust\""),
        ("\".claude/rust\"", "\"../.claude/rust\""),
        ("\".claude/rust\"", "\".claude/*\""),
        (".filesystem.\":workspace_roots\"", ".filesystem.\":other\""),
        (
            "[permissions.c22-b-main.network]",
            "[permissions.c22-b-main]\nextends = \":workspace\"\n[permissions.c22-b-main.network]",
        ),
        (
            "\":root\" = \"read\"",
            "\":root\" = \"read\"\n\"/fixture/main\" = \"write\"",
        ),
        (
            "\".git\" = \"write\"",
            "\".git\" = \"write\"\n\".\" = \"write\"",
        ),
    ] {
        let changed = config.replace(old, new);
        assert_ne!(changed, config);
        assert_eq!(
            codex_defects(&s, Some(&changed)),
            ["unexpected-custom-permission-profiles"],
            "changed {old:?} to {new:?}"
        );
    }
}

/// A config that is not TOML is one `main-config:` defect (the message after the prefix is not fixed) and none of the
/// four fact defects.
#[test]
fn an_undecodable_codex_config_is_one_main_config_defect() {
    let s = codex_root();
    let broken = [
        format!("{PERMISSIONS}{APPROVAL}{APPROVAL}"),
        format!("{PERMISSIONS}approval_policy = \"never\n"),
        format!("{PERMISSIONS}{APPROVAL}[permissions\n"),
    ];
    for text in broken {
        let defects = codex_defects(&s, Some(&text));
        assert_eq!(defects.len(), 1, "{text}: {defects:?}");
        assert!(
            defects[0].starts_with("main-config:"),
            "{text}: {defects:?}"
        );
        assert!(!defects[0].contains('\n'), "{text}: {defects:?}");
    }
}
