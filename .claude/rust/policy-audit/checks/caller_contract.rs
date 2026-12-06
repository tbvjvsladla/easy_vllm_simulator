//! The command lines the callers of `policy_registry.sh` and `harness_verify.sh` rely on (evs-rust-261122 c7,
//! decision h11). Callers: `harness_verify` stage 1 (`verify` plus the four passthrough options), `verify_distribution`
//! (`verify --repo-root <repo>`), the policy-selftest suite (`--self-test`), the README and help usage
//! (`check-removal --policy-id <ID>`), the entrypoint table (`--help` of both) and the completion procedure
//! (`harness_verify.sh` without arguments).
//!
//! Fixed here: `-h`/`--help` exit 0 on stdout; a `policy_registry` usage error is exit 2 with one `CLI_USAGE_ERROR`
//! envelope on stdout (its keys, `exit_code`, `violation_count`, the violation's keys); a `harness_verify` usage error is
//! exit 2 on stderr with no stage run; `--opt=value` = `--opt value`; the last of a repeated option wins; `--self-test` is
//! an option of the program, not of a subcommand. Help and message texts are not fixed.

use agent_runtime_support::serde_json::{self, Value};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

fn repo() -> PathBuf {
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

fn scratch(tag: &str) -> Scratch {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let p = loop {
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!(
            "policy-audit-caller-{tag}-{}-{n}",
            std::process::id()
        ));
        match std::fs::create_dir(&p) {
            Ok(()) => break p,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => panic!("cannot create {}: {e}", p.display()),
        }
    };
    Scratch(std::fs::canonicalize(&p).unwrap())
}

/// `bash <checkout>/.claude/policies/runtime/policy_registry.sh <args>` in `cwd` with `POLICY_REGISTRY_BIN` = this build.
fn registry(cwd: &Path, args: &[&str]) -> Output {
    Command::new("bash")
        .arg(repo().join(".claude/policies/runtime/policy_registry.sh"))
        .args(args)
        .env("POLICY_REGISTRY_BIN", env!("CARGO_BIN_EXE_policy_registry"))
        .current_dir(cwd)
        .output()
        .unwrap()
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

fn envelope(out: &Output) -> Value {
    let doc: Value = serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
        panic!(
            "stdout is not one JSON document ({e}): {}{}",
            text(&out.stdout),
            text(&out.stderr)
        )
    });
    let mut keys: Vec<&str> = doc
        .as_object()
        .expect("a JSON object")
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort();
    assert_eq!(
        keys,
        [
            "exit_code",
            "schema_version",
            "violation_count",
            "violations"
        ],
        "{doc}"
    );
    assert_eq!(
        doc["exit_code"].as_i64(),
        out.status.code().map(i64::from),
        "the envelope's exit_code is the process exit code: {doc}"
    );
    let violations = doc["violations"].as_array().expect("violations is a list");
    assert_eq!(
        doc["violation_count"].as_u64(),
        Some(violations.len() as u64),
        "{doc}"
    );
    doc
}

fn reason_codes(doc: &Value) -> Vec<String> {
    doc["violations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v["reason_code"].as_str().unwrap_or_default().to_string())
        .collect()
}

fn assert_usage_error(args: &[&str]) {
    let s = scratch("usage");
    let out = registry(&s.0, args);
    assert_eq!(
        out.status.code(),
        Some(2),
        "{args:?}: {}{}",
        text(&out.stdout),
        text(&out.stderr)
    );
    let doc = envelope(&out);
    assert_eq!(reason_codes(&doc), ["CLI_USAGE_ERROR"], "{args:?}: {doc}");
    let v = &doc["violations"][0];
    let mut keys: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
    keys.sort();
    assert_eq!(
        keys,
        ["clause_id", "message", "path", "policy_id", "reason_code"],
        "{args:?}: {doc}"
    );
    let message = v["message"].as_str().unwrap_or_default();
    assert!(
        !message.is_empty() && !message.contains('\n'),
        "{args:?}: the message is one non-empty line: {doc}"
    );
}

#[test]
fn registry_help_is_exit_0_on_stdout() {
    let s = scratch("help");
    for args in [
        &["-h"][..],
        &["--help"],
        &["verify", "-h"],
        &["verify", "--help"],
        &["check-removal", "-h"],
        &["check-removal", "--help"],
    ] {
        let out = registry(&s.0, args);
        assert_eq!(
            out.status.code(),
            Some(0),
            "{args:?}: {}",
            text(&out.stderr)
        );
        let help = text(&out.stdout);
        assert!(
            !help.trim().is_empty() && out.stderr.is_empty(),
            "{args:?}: {help}{}",
            text(&out.stderr)
        );
        assert!(
            serde_json::from_slice::<Value>(&out.stdout).is_err(),
            "{args:?}: help is not an envelope"
        );
    }
    let top = text(&registry(&s.0, &["--help"]).stdout);
    for word in ["verify", "check-removal", "--self-test"] {
        assert!(top.contains(word), "--help lacks {word:?}:\n{top}");
    }
    for (sub, options) in [
        (
            "verify",
            &["--registry", "--schema", "--claim-bindings", "--repo-root"][..],
        ),
        (
            "check-removal",
            &[
                "--policy-id",
                "--registry",
                "--schema",
                "--claim-bindings",
                "--repo-root",
            ],
        ),
    ] {
        let help = text(&registry(&s.0, &[sub, "--help"]).stdout);
        for o in options {
            assert!(help.contains(o), "{sub} --help lacks {o:?}:\n{help}");
        }
    }
}

#[test]
fn registry_usage_errors_are_one_cli_usage_error_envelope_and_exit_2() {
    for args in [
        &[][..],
        &["frobnicate"],
        &["verify", "--bogus"],
        &["verify", "zzz"],
        &["verify", "--registry"],
        &["verify", "--", "x"],
        &["verify", "--self-test"],
        &["check-removal"],
        &["check-removal", "--registry", "r.json"],
        &["check-removal", "--policy-id"],
        &["--bogus"],
    ] {
        assert_usage_error(args);
    }
}

/// `--registry=X` and `--registry X` are one option; the last of a repeated option wins.
#[test]
fn registry_option_forms_agree_and_the_last_repeat_wins() {
    let s = scratch("forms");
    let missing = s.0.join("absent.json");
    let m = missing.to_str().unwrap();
    let spaced = registry(&s.0, &["verify", "--registry", m]);
    let joined = registry(&s.0, &["verify", &format!("--registry={m}")]);
    assert_eq!(spaced.status.code(), Some(2), "{}", text(&spaced.stdout));
    assert_eq!(reason_codes(&envelope(&spaced)), ["REGISTRY_LOAD_ERROR"]);
    assert_eq!(
        (spaced.status.code(), &spaced.stdout),
        (joined.status.code(), &joined.stdout)
    );
    let repeated = registry(
        &s.0,
        &[
            "verify",
            "--registry",
            "first.json",
            &format!("--registry={m}"),
        ],
    );
    assert_eq!(
        (repeated.status.code(), &repeated.stdout),
        (spaced.status.code(), &spaced.stdout)
    );
    let removal = registry(
        &s.0,
        &[
            "check-removal",
            "--policy-id=NO_SUCH_POLICY",
            "--registry",
            m,
        ],
    );
    assert_eq!(reason_codes(&envelope(&removal)), ["REGISTRY_LOAD_ERROR"]);
}

/// harness_verify stage 1 passes all four options; a missing registry is the loader's refusal, not a usage error.
#[test]
fn registry_accepts_the_harness_passthrough_options() {
    let s = scratch("passthrough");
    let out = registry(
        &s.0,
        &[
            "verify",
            "--registry",
            "absent.json",
            "--schema",
            "s.json",
            "--claim-bindings",
            "c.json",
            "--repo-root",
            ".",
        ],
    );
    assert_eq!(out.status.code(), Some(2), "{}", text(&out.stdout));
    assert_eq!(reason_codes(&envelope(&out)), ["REGISTRY_LOAD_ERROR"]);
}

/// verify_distribution: `verify --repo-root <repo>` is the same verdict as `verify`; the policy-selftest suite:
/// `--self-test` is exit 0 with its PASS line, also before a subcommand; `check-removal --policy-id` of an unknown id is
/// exit 2 with `UNKNOWN_POLICY_ID`.
#[test]
fn the_callers_command_shapes_run_on_the_checkout() {
    let r = repo();
    let plain = registry(&r, &["verify"]);
    let rooted = registry(&r, &["verify", "--repo-root", r.to_str().unwrap()]);
    let plain_doc = envelope(&plain);
    assert_eq!(plain_doc, envelope(&rooted));
    assert!(matches!(plain.status.code(), Some(0 | 1)), "{plain_doc}");
    for args in [&["--self-test"][..], &["--self-test", "verify"]] {
        let out = registry(&r, args);
        assert_eq!(
            out.status.code(),
            Some(0),
            "{args:?}: {}{}",
            text(&out.stdout),
            text(&out.stderr)
        );
        assert_eq!(
            text(&out.stdout).trim_end(),
            "[policy_registry] --self-test PASS",
            "{args:?}"
        );
    }
    let out = registry(&r, &["check-removal", "--policy-id", "NO_SUCH_POLICY"]);
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(reason_codes(&envelope(&out)), ["UNKNOWN_POLICY_ID"]);
}

/// A tree with the real `harness_verify.sh` and fake stage launchers that log their arguments.
fn harness_tree() -> Scratch {
    let s = scratch("hv");
    for d in [".claude/policies/runtime", ".claude/policies/predicates"] {
        std::fs::create_dir_all(s.0.join(d)).unwrap();
    }
    std::fs::copy(
        repo().join(".claude/policies/runtime/harness_verify.sh"),
        s.0.join(".claude/policies/runtime/harness_verify.sh"),
    )
    .unwrap();
    for (rel, name) in [
        ("runtime/policy_registry.sh", "registry"),
        ("runtime/runtime_selftest.sh", "runtime"),
        ("predicates/claim_predicates.sh", "claim"),
        ("predicates/companion_predicate.sh", "companion"),
        ("predicates/runtime_patch_predicate.sh", "patch"),
    ] {
        std::fs::write(
            s.0.join(".claude/policies").join(rel),
            format!("#!/bin/bash\necho \"{name} $*\" >>\"$HV_LOG\"\n"),
        )
        .unwrap();
    }
    s
}

fn harness(t: &Scratch, args: &[&str]) -> (Output, String) {
    let log = t.0.join("log");
    let _ = std::fs::remove_file(&log);
    let out = Command::new("bash")
        .arg(t.0.join(".claude/policies/runtime/harness_verify.sh"))
        .args(args)
        .env("HARNESS_VERIFY_BIN", env!("CARGO_BIN_EXE_harness_verify"))
        .env("HV_LOG", &log)
        .current_dir(&t.0)
        .output()
        .unwrap();
    let log = match std::fs::read_to_string(&log) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => panic!("reading the stage log: {e}"),
    };
    (out, log)
}

#[test]
fn harness_without_arguments_runs_every_stage_of_its_tree() {
    let t = harness_tree();
    let (out, log) = harness(&t, &[]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}{}",
        text(&out.stdout),
        text(&out.stderr)
    );
    assert_eq!(
        log,
        "registry verify\nruntime \nclaim \ncompanion \npatch \n"
    );
}

#[test]
fn harness_help_is_exit_0_on_stdout_and_runs_no_stage() {
    let t = harness_tree();
    for args in [&["-h"][..], &["--help"]] {
        let (out, log) = harness(&t, args);
        assert_eq!(
            out.status.code(),
            Some(0),
            "{args:?}: {}",
            text(&out.stderr)
        );
        let help = text(&out.stdout);
        assert!(
            out.stderr.is_empty() && log.is_empty(),
            "{args:?}: {}{log}",
            text(&out.stderr)
        );
        for o in ["--registry", "--schema", "--claim-bindings", "--repo-root"] {
            assert!(help.contains(o), "{args:?}: help lacks {o:?}:\n{help}");
        }
    }
}

#[test]
fn harness_usage_errors_are_exit_2_on_stderr_and_run_no_stage() {
    let t = harness_tree();
    for args in [&["--bogus"][..], &["extra"], &["--registry"], &["--", "x"]] {
        let (out, log) = harness(&t, args);
        assert_eq!(
            out.status.code(),
            Some(2),
            "{args:?}: {}{}",
            text(&out.stdout),
            text(&out.stderr)
        );
        assert!(
            out.stdout.is_empty() && !out.stderr.is_empty() && log.is_empty(),
            "{args:?}: {}{log}",
            text(&out.stdout)
        );
    }
}

/// The four options reach stage 1 in a fixed order whatever form or order they are given in; the last repeat wins.
#[test]
fn harness_passes_its_options_to_stage_1() {
    let t = harness_tree();
    let want = "registry verify --registry r.json --schema s.json --claim-bindings c.json --repo-root x\nruntime \nclaim \ncompanion \npatch \n";
    for args in [
        &[
            "--registry",
            "r.json",
            "--schema",
            "s.json",
            "--claim-bindings",
            "c.json",
            "--repo-root",
            "x",
        ][..],
        &[
            "--repo-root=x",
            "--claim-bindings=c.json",
            "--schema=s.json",
            "--registry=r.json",
        ],
        &[
            "--registry",
            "old.json",
            "--schema",
            "s.json",
            "--claim-bindings",
            "c.json",
            "--repo-root",
            "x",
            "--registry=r.json",
        ],
    ] {
        let (out, log) = harness(&t, args);
        assert_eq!(
            out.status.code(),
            Some(0),
            "{args:?}: {}",
            text(&out.stderr)
        );
        assert_eq!(log, want, "{args:?}");
    }
}
