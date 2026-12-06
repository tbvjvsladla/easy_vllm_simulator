//! Exercise the deployed topology resolver, argument parser and self-tests.

#[path = "resolve_topology_common.rs"]
mod common;

use common::*;
use std::process::{Command, Output};

const CLI: &str = env!("CARGO_BIN_EXE_resolve_topology");
const API: &str = env!("CARGO_BIN_EXE_resolve_topology_api");
fn run(scratch: &Scratch, argv: &[Record]) -> Output {
    let mut command = Command::new(CLI);
    command
        .args(argv.iter().map(|a| text(&fill(a, scratch))))
        .current_dir(&scratch.root)
        .env_remove("RESOLVE_TOPOLOGY_PYTHON")
        .env("RESOLVE_TOPOLOGY_API_BIN", API)
        .env_remove("RESOLVE_TOPOLOGY_BIN")
        .env_remove("COLUMNS")
        .env_remove("LINES");
    for name in SOURCES {
        command.env(name, source(name));
    }
    // the frozen resolutions that declare an owner answer are judged by the check-only stand-in of the native helper
    match helper_for(scratch) {
        Some(stub) => command.env("RESOLVE_TOPOLOGY_PARITY_BIN", stub),
        None => command.env_remove("RESOLVE_TOPOLOGY_PARITY_BIN"),
    };
    command.output().expect("run")
}

#[test]
fn the_self_test_reports_success_without_stderr() {
    let scratch = Scratch::new("selftest");
    let output = run(&scratch, &[record_text("--self-test")]);
    assert_eq!(
        output.status.code(),
        Some(0),
        "stdout {}\nstderr {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("[resolve_topology] --self-test OK"));
    assert!(
        output.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// The binary under test copied out of any installed layout: `current_exe()` of the copy has no `rust` ancestor, so the
/// self-test sources can only come from the environment. (`CARGO_BIN_EXE_...` may itself live in an installed
/// `.../adversarial-benchmark/rust/target/release`, where the layout supplies them.)
fn isolated_cli(scratch: &Scratch, folder: &str) -> std::path::PathBuf {
    let directory = scratch.root.join(folder);
    std::fs::create_dir_all(&directory).expect("folder");
    assert!(
        !directory
            .ancestors()
            .any(|ancestor| ancestor.file_name().is_some_and(|name| name == "rust")),
        "NOT_RUN: the scratch location must not lie inside a `rust` folder"
    );
    let copy = directory.join("resolve_topology");
    place_executable(&copy);
    copy
}

/// Places the binary under test at `to` so that it can be executed at once. A hard link opens no file for writing,
/// so no concurrent fork in another test thread can inherit a write handle of it (a forked child holds inherited
/// handles until its `exec`, and executing a file that any process holds open for writing fails with `ETXTBSY`:
/// the intermittent failure of a plain `std::fs::copy` followed by an immediate run). Where the scratch space is on
/// another file system a link is impossible and the binary is copied; [`output_after_busy`] covers that case.
fn place_executable(to: &std::path::Path) {
    if std::fs::hard_link(CLI, to).is_err() {
        std::fs::copy(CLI, to).expect("copy keeps the executable mode");
    }
}

/// `Command::output`, retrying only a *start* that failed with `ETXTBSY` (bounded: 100 tries 20 ms apart). Any other
/// start error is a failure at once, and a program that started is never run again, whatever its exit status.
fn output_after_busy(command: &mut Command) -> Output {
    const EXECUTABLE_FILE_BUSY: i32 = 26;
    for _ in 0..100 {
        match command.output() {
            Err(error) if error.raw_os_error() == Some(EXECUTABLE_FILE_BUSY) => {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            other => return other.expect("run"),
        }
    }
    panic!("the executable stayed busy for two seconds");
}

#[test]
fn the_abbreviated_and_repeated_options_follow_argparse() {
    let scratch = Scratch::new("argparse");
    // `--self` is an abbreviation of `--self-test`. The copied binary is outside any installed layout and its
    // environment names no source, so the run ends with the configuration error of this port (what the original read
    // from its own file location), as an uncaught exception.
    let isolated = isolated_cli(&scratch, "isolated");
    let output = output_after_busy(
        Command::new(&isolated)
            .arg("--self")
            .current_dir(&scratch.root)
            .env_remove("RESOLVE_TOPOLOGY_REPO_ROOT")
            .env_remove("RESOLVE_TOPOLOGY_SCRIPTS_DIR")
            .env_remove("RESOLVE_TOPOLOGY_RUNTIME_DIR")
            .env_remove("RESOLVE_TOPOLOGY_BIN")
            .env_remove("RESOLVE_TOPOLOGY_API_BIN"),
    );
    let shown = String::from_utf8_lossy(&output.stderr).into_owned();
    assert_eq!(output.status.code(), Some(1), "{shown}");
    assert!(
        shown.trim_end().lines().last().is_some_and(|line| line.starts_with("ResolveTopologyConfigurationError: the repository root is not configured; set RESOLVE_TOPOLOGY_REPO_ROOT")),
        "{shown}"
    );
    // the last of repeated `--repo` wins (store action)
    let twice = Command::new(CLI)
        .args(["--repo", "/nonexistent-one", "--repo", ""])
        .current_dir(&scratch.root)
        .output()
        .expect("run");
    assert_eq!(twice.status.code(), Some(2));
    assert_eq!(
        String::from_utf8_lossy(&twice.stderr),
        "[resolve_topology] ERROR --repo 가 필요하다\n"
    );
}

/// The other side of the same rule: inside the installed layout (`.../adversarial-benchmark/rust/target/release`) the
/// sources are found from the executable's own place with no environment at all. A deliberate fixture: a layout with no
/// native parity helper beside the copied binary, so the run gets past the source configuration and stops at the missing
/// helper (a named configuration error of the helper, never a Python fallback).
#[test]
fn an_executable_in_the_installed_layout_finds_its_sources_without_environment() {
    let scratch = Scratch::new("layout");
    let skill = scratch
        .root
        .join("layout/.claude/skills/adversarial-benchmark");
    std::fs::create_dir_all(skill.join("scripts")).expect("scripts");
    let release = skill.join("rust/target/release");
    std::fs::create_dir_all(&release).expect("release");
    place_executable(&release.join("resolve_topology"));
    let output = output_after_busy(
        Command::new(release.join("resolve_topology"))
            .arg("--self-test")
            .current_dir(&scratch.root)
            .env_remove("RESOLVE_TOPOLOGY_REPO_ROOT")
            .env_remove("RESOLVE_TOPOLOGY_SCRIPTS_DIR")
            .env_remove("RESOLVE_TOPOLOGY_RUNTIME_DIR")
            .env_remove("RESOLVE_TOPOLOGY_BIN")
            .env_remove("RESOLVE_TOPOLOGY_PYTHON")
            .env_remove("RESOLVE_TOPOLOGY_PARITY_BIN"),
    );
    let shown = String::from_utf8_lossy(&output.stderr).into_owned();
    let last = shown
        .trim_end()
        .lines()
        .last()
        .unwrap_or_default()
        .to_string();
    assert_eq!(output.status.code(), Some(1), "{shown}");
    assert!(
        !last.contains("the repository root is not configured"),
        "{shown}"
    );
    assert!(
        last.starts_with("ResolveTopologyConfigurationError: the native topology helper `topology_parity` is not installed"),
        "{shown}"
    );
}
