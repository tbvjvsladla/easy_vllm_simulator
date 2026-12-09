//! `sync_to_sub.sh` M1-③ (camp-26120915): when the overlay delivery changes a Rust crate source, the sub rebuilds its own ELFs
//! right after the delivery. The real shell functions are cut out of the script and run against a stand-in staging tree with
//! `rsync`, `sub_run` and the role contract replaced, so the derivation (changed file → crate root → build planes the sub
//! receives) and the failure path are exercised without a sub; the ordering against the delivery transaction is read from the
//! script text.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

const B: &str = ".claude/skills/adversarial-benchmark/scripts/build_rust.sh";
const PACKAGES: &str = ".claude/skills/terraforming_node/scripts/build_rust_packages.sh";

fn script_source() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/sync_to_sub.sh");
    fs::read_to_string(path).expect("sync_to_sub.sh")
}

/// The text of `name() { ... }` (brace matching; the functions under test hold no unbalanced brace in strings).
fn function(source: &str, name: &str) -> String {
    let start = source.find(&format!("\n{name}() {{")).unwrap_or_else(|| panic!("{name} missing")) + 1;
    let mut depth = 0;
    for (i, c) in source[start..].char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return source[start..start + i + 1].to_owned();
                }
            }
            _ => {}
        }
    }
    panic!("{name} unterminated")
}

fn assignment(source: &str, name: &str) -> String {
    source.lines().find(|l| l.starts_with(&format!("{name}="))).unwrap_or_else(|| panic!("{name} missing")).to_owned()
}

fn scratch(name: &str) -> PathBuf {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("sync_to_sub_rebuild").join(format!("{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).expect("scratch");
    path
}

fn touch(path: &Path) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, "x").unwrap();
}

/// A staging tree with one crate, one non-crate file and both build scripts; returns SRC.
fn staging(name: &str, with_packages: bool) -> PathBuf {
    let src = scratch(name);
    let st = src.join("output/single/sub_provision");
    touch(&st.join(".claude/rust/demo/Cargo.toml"));
    touch(&st.join(".claude/rust/demo/src/lib.rs"));
    touch(&st.join(".claude/skills/demo/SKILL.md"));
    touch(&st.join(B));
    if with_packages {
        touch(&st.join(PACKAGES));
    }
    let contract = src.join("role_contract");
    fs::write(&contract, "#!/bin/sh\n[ -n \"$ROLE_FAIL\" ] && exit 2\nprintf '%s\\n' \"$TOOL_PLANE\"\n").unwrap();
    fs::set_permissions(&contract, fs::Permissions::from_mode(0o755)).unwrap();
    src
}

struct Run {
    stdout: String,
    stderr: String,
}

/// Runs `body` after the extracted functions, with `rsync` printing `$RSYNC_OUT` (or failing on `RSYNC_FAIL`) and `sub_run`
/// recording its command (failing when it names `$SUB_FAIL`).
fn run(src: &Path, env: &[(&str, &str)], body: &str) -> Run {
    let source = script_source();
    let mut script = String::from("set -euo pipefail\n");
    script.push_str(&format!("SRC='{}/'\nSUB_HOST=sub; DEST=/w/; SSH_RSH=ssh; ROLE_CONTRACT='{}/role_contract'\n", src.display(), src.display()));
    script.push_str("OVERLAY_EXCLUDES=(--exclude '__pycache__')\n");
    script.push_str("staging_dir() { echo \"${SRC%/}/output/$1/sub_provision\"; }\n");
    script.push_str("rsync() { [ -z \"${RSYNC_FAIL:-}\" ] || return 23; printf '%b' \"${RSYNC_OUT:-}\"; }\n");
    script.push_str("sub_run() { echo \"SUB_RUN $1\"; case \"$1\" in *\"${SUB_FAIL:-<none>}\"*) return 3 ;; esac; }\n");
    for name in ["SUB_BUILD_B", "SUB_BUILD_PACKAGES", "SUB_REBUILD_SCRIPTS", "SUB_REBUILD_FAILED"] {
        script.push_str(&assignment(&source, name));
        script.push('\n');
    }
    for name in ["overlay_changed_crates", "sub_rebuild_scripts", "plan_sub_rebuild", "run_sub_rebuild"] {
        script.push_str(&function(&source, name));
        script.push('\n');
    }
    script.push_str(body);
    let out = Command::new("bash")
        .arg("-c")
        .arg(&script)
        .env_clear()
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .envs(env.iter().copied())
        .output()
        .expect("bash");
    Run { stdout: String::from_utf8_lossy(&out.stdout).into_owned(), stderr: String::from_utf8_lossy(&out.stderr).into_owned() }
}

const APPLY: &str = "plan_sub_rebuild single 0; echo \"PLAN=${SUB_REBUILD_SCRIPTS[*]:-}\"; rc=0; run_sub_rebuild || rc=$?; echo \"RC=$rc FAILED=$SUB_REBUILD_FAILED\"\n";

#[test]
fn a_delivery_that_changes_no_crate_source_rebuilds_nothing() {
    let src = staging("no-crate", true);
    let got = run(&src, &[("RSYNC_OUT", ">f.st...... .claude/skills/demo/SKILL.md\\n.d..t...... .claude/rust/demo/\\n"), ("TOOL_PLANE", "wiki-desk")], APPLY);
    assert!(got.stdout.contains("Rust crate 소스 0 — 재빌드 없음"), "{}", got.stdout);
    assert!(got.stdout.contains("PLAN=\n") && got.stdout.contains("RC=0 FAILED=\n") && !got.stdout.contains("SUB_RUN"), "{}", got.stdout);
}

#[test]
fn a_changed_crate_source_rebuilds_on_the_sub_in_build_order() {
    let src = staging("crate", true);
    let got = run(&src, &[("RSYNC_OUT", ">f.st...... .claude/rust/demo/src/lib.rs\\n>f+++++++++ .claude/skills/demo/SKILL.md\\n"), ("TOOL_PLANE", "vllm-recipe-explorer,wiki-desk")], APPLY);
    assert!(got.stdout.contains("Rust crate 1개 — .claude/rust/demo"), "{}", got.stdout);
    let (b, p) = (got.stdout.find(&format!("SUB_RUN bash '{B}' --offline")), got.stdout.find(&format!("SUB_RUN bash '{PACKAGES}' --offline")));
    assert!(matches!((b, p), (Some(b), Some(p)) if b < p), "B builds before the packages: {}", got.stdout);
    assert!(got.stdout.contains("RC=0 FAILED=\n") && got.stdout.contains("sub-rebuild: 완료"), "{}", got.stdout);
}

#[test]
fn an_empty_tool_plane_receives_no_package_build() {
    let src = staging("ray-worker", true);
    let got = run(&src, &[("RSYNC_OUT", ">f.st...... .claude/rust/demo/Cargo.toml\\n"), ("TOOL_PLANE", "")], APPLY);
    assert!(got.stdout.contains(&format!("PLAN={B}\n")), "{}", got.stdout);
    assert!(!got.stdout.contains(PACKAGES), "{}", got.stdout);
}

#[test]
fn a_dry_run_announces_the_rebuild_and_runs_nothing() {
    let src = staging("dry", true);
    let got = run(&src, &[("RSYNC_OUT", ">f.st...... .claude/rust/demo/src/lib.rs\\n"), ("TOOL_PLANE", "wiki-desk")], "plan_sub_rebuild single 1; run_sub_rebuild; echo \"PLAN=${SUB_REBUILD_SCRIPTS[*]:-}\"\n");
    assert!(got.stdout.contains("--apply 는 배달 거래 마감 뒤 서브에서 실행한다") && got.stdout.contains("exit 14"), "{}", got.stdout);
    assert!(got.stdout.contains("PLAN=\n") && !got.stdout.contains("SUB_RUN"), "{}", got.stdout);
}

#[test]
fn a_failed_build_stops_and_is_recorded() {
    let src = staging("fail", true);
    let got = run(&src, &[("RSYNC_OUT", ">f.st...... .claude/rust/demo/src/lib.rs\\n"), ("TOOL_PLANE", "wiki-desk"), ("SUB_FAIL", B)], APPLY);
    assert!(got.stdout.contains(&format!("RC=1 FAILED={B} rc=3")), "{}", got.stdout);
    assert!(!got.stdout.contains(&format!("SUB_RUN bash '{PACKAGES}'")), "the first failure stops the rebuild: {}", got.stdout);
    assert!(got.stderr.contains("FAIL(sub-rebuild)"), "{}", got.stderr);
}

#[test]
fn an_unreadable_comparison_or_role_contract_fails_closed() {
    let src = staging("unreadable", true);
    let got = run(&src, &[("RSYNC_FAIL", "1")], "rc=0; plan_sub_rebuild single 0 || rc=$?; echo RC=$rc\n");
    assert!(got.stdout.contains("RC=9") && got.stderr.contains("오버레이 변경 대조 실패"), "{} {}", got.stdout, got.stderr);
    let got = run(&src, &[("RSYNC_OUT", ">f.st...... .claude/rust/demo/src/lib.rs\\n"), ("ROLE_FAIL", "1")], "rc=0; plan_sub_rebuild single 0 || rc=$?; echo RC=$rc\n");
    assert!(got.stdout.contains("RC=9") && got.stderr.contains("tool_plane 미해소"), "{} {}", got.stdout, got.stderr);
}

/// The rebuild runs only after the delivery transaction is closed (a failed build must not roll the delivery back), the change
/// list is taken before the overlay is delivered, and a failure ends the sync with 14.
#[test]
fn the_rebuild_runs_after_the_transaction_and_its_failure_exits_14() {
    let source = script_source();
    let b1 = source.find("# ── B1 per-branch 증분 싱크 ──").expect("B1");
    let planned = source[b1..].find("plan_sub_rebuild \"$t\" 0").expect("plan in B1") + b1;
    let delivered = source[b1..].find("deliver_overlay \"$t\" 0").expect("overlay in B1") + b1;
    assert!(planned < delivered, "the change list must be read before the overlay is delivered");
    let closed = source.rfind("\nfinalize_remote_transactions\n").expect("finalize");
    let rebuilt = source.rfind("run_sub_rebuild").expect("run_sub_rebuild call");
    let exited = source.rfind("exit 14").expect("exit 14");
    assert!(closed < rebuilt && rebuilt < exited, "rebuild after finalize, exit 14 after the rebuild");
    let dry = source.find("if [ \"$MODE\" = \"dryrun\" ]; then").expect("dry-run block");
    assert!(source[dry..].find("plan_sub_rebuild \"$t\" 1").is_some(), "the dry-run previews the rebuild");
}

/// Bash runs top to bottom: a function used by the dry-run preview must be defined above that call. The first version
/// defined these after the preview loop, and every live dry-run printed `plan_sub_rebuild: command not found`
/// (camp-26120915 · the extracted-function tests above could not see it).
#[test]
fn every_rebuild_function_is_defined_above_its_first_call() {
    let source = script_source();
    let lines: Vec<&str> = source.lines().collect();
    for name in ["overlay_changed_crates", "sub_rebuild_scripts", "plan_sub_rebuild", "run_sub_rebuild"] {
        let def = lines
            .iter()
            .position(|l| l.starts_with(&format!("{name}()")))
            .unwrap_or_else(|| panic!("{name} is not defined"));
        let first_call = lines
            .iter()
            .enumerate()
            .filter(|(i, l)| *i != def && l.contains(name) && !l.trim_start().starts_with('#'))
            .map(|(i, _)| i)
            .find(|i| *i > 0)
            .unwrap();
        assert!(def < first_call, "{name} defined at line {} but used at line {}", def + 1, first_call + 1);
    }
}
