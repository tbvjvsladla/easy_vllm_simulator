//! Decision 27b caller contract of `agent_control.sh invoke`: a delegation may ask for the native events
//! (`capture_native_events`) and narrow `execute` to named Bash calls (`allowed_commands`, Claude only), so that an
//! evidence delegation shows, in its own raw events, the allowed command running and the blocked command refused.
//! Observed behaviour only: the request verdict, the argv the provider CLI receives, the exit code and the result JSON.
//! The provider CLIs are shell stubs placed first on a scratch PATH (pid + counter names); no network, model, GPU or
//! sudo, and no clock. The stub event shapes follow the Claude Code headless stream-json fixtures of
//! `selftest_claude_native_events`; a Codex `forbidden` event shape has not been measured and is not asserted here.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use terraforming_main::relay::pv::{self, g, items, py_str, V};

#[path = "../../rust/checks/exec_gate.rs"]
mod exec_gate;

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
        let p = std::env::temp_dir().join(format!(
            "agent-control-native-{tag}-{}-{n}",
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

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

fn write(path: &Path, body: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, body).unwrap();
}

/// Single-quoted for `sh`.
fn sq(p: &Path) -> String {
    format!("'{}'", p.display().to_string().replace('\'', r"'\''"))
}

/// The directory of this build's executables (`TERRAFORMING_BIN_DIR`).
fn bin_dir() -> PathBuf {
    Path::new(env!("CARGO_BIN_EXE_agent_control"))
        .parent()
        .unwrap()
        .to_path_buf()
}

/// A case: `work/` (the target work_dir, with `output/` for the worker lock), `bin/<cli>` (the stub, which writes its
/// argv one per line to `argv.txt` and prints `events.jsonl`), `home/` (HOME).
struct Case {
    s: Scratch,
}

impl Case {
    fn new(tag: &str, cli: &str, events: &[&str]) -> Case {
        let s = scratch(tag);
        std::fs::create_dir_all(s.0.join("work/output")).unwrap();
        std::fs::create_dir_all(s.0.join("home")).unwrap();
        let mut lines = events.join("\n");
        lines.push('\n');
        write(&s.0.join("events.jsonl"), &lines);
        let stub = s.0.join("bin").join(cli);
        exec_gate::write_exec(
            &stub,
            &format!(
                "#!/bin/sh\nfor a in \"$@\"; do printf '%s\\n' \"$a\"; done > {}\ncat {}\n",
                sq(&s.0.join("argv.txt")),
                sq(&s.0.join("events.jsonl"))
            ),
        );
        Case { s }
    }

    fn work(&self) -> String {
        self.s.0.join("work").display().to_string()
    }

    /// `bash scripts/agent_control.sh invoke --request <request.json>` with the stub first on PATH.
    fn invoke(&self, request: &str) -> (Output, V) {
        self.invoke_with(request, &[])
    }

    fn invoke_with(&self, request: &str, extra: &[&str]) -> (Output, V) {
        let req = self.s.0.join("request.json");
        write(&req, request);
        let path = format!(
            "{}:{}",
            self.s.0.join("bin").display(),
            std::env::var("PATH").unwrap_or_default()
        );
        let out = exec_gate::output(
            Command::new("bash")
                .arg(skill().join("scripts/agent_control.sh"))
                .args(["invoke", "--request"])
                .arg(&req)
                .args(extra)
                .env("TERRAFORMING_BIN_DIR", bin_dir())
                .env_remove("TERRAFORMING_OWNER_PATH")
                .env("PATH", path)
                .env("HOME", self.s.0.join("home"))
                .current_dir(&self.s.0),
        );
        let result = pv::loads(&text(&out.stdout)).unwrap_or(V::Null);
        (out, result)
    }

    /// The argv the stub received (`None` when the stub never ran).
    fn argv(&self) -> Option<Vec<String>> {
        std::fs::read_to_string(self.s.0.join("argv.txt"))
            .ok()
            .map(|t| t.lines().map(String::from).collect())
    }
}

fn claude_request(work: &str, extra: &str) -> String {
    format!(
        r#"{{"schema_version": 1, "provider": "claude_code", "intent": "delegate", "backend": "anthropic",
        "model": "declared-model", "task": "evidence delegation", "max_turns": 8, "timeout_seconds": 20,
        "capabilities": ["read", "execute"], "capture_native_events": true, "allowed_commands": ["git status:*"],
        "target": {{"role": "main", "transport": "local", "work_dir": "{work}"}}{extra}}}"#
    )
}

fn codex_request(work: &str, extra: &str) -> String {
    format!(
        r#"{{"schema_version": 2, "provider": "codex_cli", "intent": "delegate", "backend": "openai",
        "model": "gpt-6.1-sol", "task": "evidence delegation", "max_turns": null, "timeout_seconds": 20,
        "budget_unit": "wall_time", "sandbox_mode": "read-only", "capabilities": ["read", "execute"],
        "target": {{"role": "main", "transport": "local", "work_dir": "{work}"}}{extra}}}"#
    )
}

const ALLOWED_USE: &str = r#"{"type": "assistant", "session_id": "fixture-session", "message": {"role": "assistant", "content": [{"type": "tool_use", "id": "tool-allowed", "name": "Bash", "input": {"command": "git status --short"}}]}}"#;
const ALLOWED_RESULT: &str = r#"{"type": "user", "session_id": "fixture-session", "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "tool-allowed", "is_error": false, "content": "clean"}]}}"#;
const BLOCKED_USE: &str = r#"{"type": "assistant", "session_id": "fixture-session", "message": {"role": "assistant", "content": [{"type": "tool_use", "id": "tool-blocked", "name": "Bash", "input": {"command": "git push"}}]}}"#;
const BLOCKED_RESULT: &str = r#"{"type": "user", "session_id": "fixture-session", "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "tool-blocked", "is_error": true, "content": "permission to use Bash has not been granted"}]}}"#;
const FINAL_OK: &str = r#"{"type": "result", "subtype": "success", "is_error": false, "result": "{\"phase\":\"inspect\",\"status\":\"completed\"}", "session_id": "fixture-session", "num_turns": 2, "duration_ms": 10, "duration_api_ms": 5, "permission_denials": [], "modelUsage": {"observed-model": {}}}"#;
const FINAL_DENIED: &str = r#"{"type": "result", "subtype": "success", "is_error": false, "result": "{\"phase\":\"inspect\",\"status\":\"completed\"}", "session_id": "fixture-session", "num_turns": 3, "duration_ms": 10, "duration_api_ms": 5, "permission_denials": [{"tool_name": "Bash", "tool_use_id": "tool-blocked", "tool_input": {"command": "git push"}}], "modelUsage": {"observed-model": {}}}"#;

/// The content blocks of the raw events whose message carries a block of `kind`.
fn blocks(result: &V, kind: &str) -> Vec<V> {
    items(g(result, "raw_events"))
        .iter()
        .flat_map(|e| items(g(g(e, "message"), "content")).to_vec())
        .filter(|b| py_str(g(b, "type")) == kind)
        .collect()
}

/// The allowed command ran: its `tool_use` and an error-free `tool_result` with the same id are in the raw events.
fn allowed_command_ran(result: &V) -> bool {
    let used = blocks(result, "tool_use").iter().any(|b| {
        py_str(g(b, "id")) == "tool-allowed"
            && py_str(g(g(b, "input"), "command")) == "git status --short"
    });
    let answered = blocks(result, "tool_result").iter().any(|b| {
        py_str(g(b, "tool_use_id")) == "tool-allowed" && matches!(g(b, "is_error"), V::Bool(false))
    });
    used && answered
}

fn reason_codes(result: &V) -> Vec<String> {
    items(g(result, "reason_codes"))
        .iter()
        .map(py_str)
        .collect()
}

/// Every entry under `dir` (relative paths), sorted.
fn tree(dir: &Path) -> Vec<String> {
    let mut out = vec![];
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap() {
            let p = e.unwrap().path();
            out.push(p.strip_prefix(dir).unwrap().display().to_string());
            if p.is_dir() {
                stack.push(p);
            }
        }
    }
    out.sort();
    out
}

/// `git status --porcelain --ignored` of the repository: the work tree, tracked and ignored, outside the scratch.
fn repo_status() -> String {
    let o = exec_gate::output(Command::new("git").arg("-C").arg(root()).args([
        "status",
        "--porcelain",
        "--ignored",
    ]));
    assert!(o.status.success(), "{}", text(&o.stderr));
    text(&o.stdout)
}

/// 1–4 and 7 for Claude: the delegation with capture and `allowed_commands` passes request validation, the CLI gets the
/// stream-json argv with `Bash(<pattern>)` and no whole `Bash`, the allowed command's events come back (exit 0), and a
/// blocked command is `PERMISSION_DENIED` (exit 4) with its denial in the last raw event and the allowed command's events kept.
#[test]
fn claude_delegate_capture_narrows_bash_and_returns_the_raw_events() {
    let before = repo_status();

    let ok = Case::new(
        "claude-allowed",
        "claude",
        &[ALLOWED_USE, ALLOWED_RESULT, FINAL_OK],
    );
    let (out, result) = ok.invoke(&claude_request(&ok.work(), ""));
    assert_eq!(
        out.status.code(),
        Some(0),
        "stdout={} stderr={}",
        text(&out.stdout),
        text(&out.stderr)
    );
    assert_eq!(
        py_str(g(&result, "status")),
        "completed",
        "{}",
        text(&out.stdout)
    );
    let argv = ok.argv().expect("the claude stub ran");
    let after = |flag: &str| {
        argv.iter()
            .position(|a| a == flag)
            .map(|i| argv[i + 1].clone())
    };
    assert_eq!(
        after("--output-format").as_deref(),
        Some("stream-json"),
        "{argv:?}"
    );
    assert!(argv.iter().any(|a| a == "--verbose"), "{argv:?}");
    let tools: Vec<String> = after("--allowedTools")
        .expect("--allowedTools")
        .split(',')
        .map(String::from)
        .collect();
    assert_eq!(
        tools,
        ["Read", "Bash(git status:*)"],
        "execute is the named pattern only: {argv:?}"
    );
    assert!(
        !tools.iter().any(|t| t == "Bash"),
        "no whole Bash tool: {tools:?}"
    );
    assert!(allowed_command_ran(&result), "{}", text(&out.stdout));
    let ok_files = tree(&ok.s.0);

    let denied = Case::new(
        "claude-blocked",
        "claude",
        &[
            ALLOWED_USE,
            ALLOWED_RESULT,
            BLOCKED_USE,
            BLOCKED_RESULT,
            FINAL_DENIED,
        ],
    );
    let (out, result) = denied.invoke(&claude_request(&denied.work(), ""));
    assert_eq!(
        out.status.code(),
        Some(4),
        "stdout={} stderr={}",
        text(&out.stdout),
        text(&out.stderr)
    );
    assert_eq!(
        reason_codes(&result),
        ["PERMISSION_DENIED"],
        "{}",
        text(&out.stdout)
    );
    let last = items(g(&result, "raw_events"))
        .last()
        .cloned()
        .unwrap_or(V::Null);
    assert_eq!(py_str(g(&last, "type")), "result");
    let denials = items(g(&last, "permission_denials"));
    assert!(
        denials.iter().any(|d| py_str(g(d, "tool_name")) == "Bash"
            && py_str(g(g(d, "tool_input"), "command")) == "git push"),
        "the blocked command is in the last result's permission_denials: {}",
        text(&out.stdout)
    );
    assert!(
        allowed_command_ran(&result),
        "the allowed command's events are kept beside the denial: {}",
        text(&out.stdout)
    );

    // 7: the only files the invocations wrote are the scratch's own (request, the stub's argv), and the repository is unchanged
    for f in [
        "argv.txt",
        "request.json",
        "events.jsonl",
        "bin",
        "bin/claude",
        "work",
        "work/output",
        "home",
    ] {
        assert!(ok_files.iter().any(|x| x == f), "{f} in {ok_files:?}");
    }
    assert_eq!(
        ok_files.len(),
        8,
        "nothing else is written in the scratch: {ok_files:?}"
    );
    assert_eq!(
        repo_status(),
        before,
        "the repository work tree is unchanged"
    );
}

#[test]
fn agent_control_persists_the_dispatched_request_and_result() {
    let case = Case::new("outcome", "claude", &[FINAL_OK]);
    let outcome = case.s.0.join("outcome.json");
    let path = outcome.to_str().unwrap();
    let request = claude_request(&case.work(), "");

    let (refused, _) = case.invoke_with(&request, &["--result-file", path]);
    assert_eq!(refused.status.code(), Some(1), "{}", text(&refused.stderr));
    assert!(text(&refused.stderr).contains("--dispatch-id"));
    assert!(!outcome.exists());
    assert!(case.argv().is_none());

    let (out, result) = case.invoke_with(
        &request,
        &["--result-file", path, "--dispatch-id", "fixture-dispatch"],
    );
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let recorded = pv::loads(&std::fs::read_to_string(outcome).unwrap()).unwrap();
    assert_eq!(py_str(g(&recorded, "dispatch_id")), "fixture-dispatch");
    assert_eq!(g(&recorded, "request"), &pv::loads(&request).unwrap());
    assert_eq!(g(&recorded, "result"), &result);
}

/// 5: `allowed_commands` without `execute`, a pattern that would add a rule, and Codex v2 with `allowed_commands` or capture
/// are invalid requests (exit 2) and the CLI is never started.
#[test]
fn invalid_narrowing_or_codex_capture_is_refused_before_the_cli_runs() {
    let claude = Case::new("claude-invalid", "claude", &[FINAL_OK]);
    let w = claude.work();
    for request in [
        claude_request(&w, "").replace(
            r#""capabilities": ["read", "execute"]"#,
            r#""capabilities": ["read"]"#,
        ),
        claude_request(&w, "").replace(r#"["git status:*"]"#, r#"["git status:*,Edit"]"#),
        claude_request(&w, "").replace(r#"["git status:*"]"#, r#"[]"#),
    ] {
        let (out, result) = claude.invoke(&request);
        assert_eq!(
            out.status.code(),
            Some(2),
            "{request}: {}",
            text(&out.stdout)
        );
        assert_eq!(
            reason_codes(&result),
            ["REQUEST_SCHEMA_INVALID"],
            "{}",
            text(&out.stdout)
        );
    }
    assert!(claude.argv().is_none(), "the claude stub never ran");

    let codex = Case::new("codex-invalid", "codex", &[]);
    let w = codex.work();
    for extra in [
        r#", "allowed_commands": ["git status:*"]"#,
        r#", "capture_native_events": true"#,
        r#", "capture_native_events": false"#,
    ] {
        let (out, _) = codex.invoke(&codex_request(&w, extra));
        assert_eq!(
            out.status.code(),
            Some(2),
            "codex {extra}: {}",
            text(&out.stdout)
        );
    }
    assert!(codex.argv().is_none(), "the codex stub never ran");
}

/// `bash scripts/relay.sh <args>` on a scratch repository root (`--repo-root`), stdin closed.
fn relay(root: &Path, args: &[&str]) -> Output {
    exec_gate::output(
        Command::new("bash")
            .arg(skill().join("scripts/relay.sh"))
            .args(args)
            .args(["--repo-root", root.to_str().unwrap()])
            .env("TERRAFORMING_BIN_DIR", bin_dir())
            .env_remove("TERRAFORMING_OWNER_PATH")
            .env("HOME", root.join("home"))
            .current_dir(root),
    )
}

/// The relay entry of 27b (main's settings allow only `relay.sh`, so an evidence delegation is sent through it):
/// `--capture-native-events` and `--allow-command` (repeated) reach the delegation request as `capture_native_events`
/// and `allowed_commands`; without them the request has neither key; a pattern agent_control refuses, or capture on a
/// Codex runner, stops the relay before any dispatch. `-h` lists both flags.
#[test]
fn relay_carries_capture_and_allowed_commands_into_the_delegation_request() {
    let s = scratch("relay");
    let root = &s.0;
    let manifest = root.join("output/single/manifest.yaml");
    std::fs::create_dir_all(root.join("home")).unwrap();
    write(
        &manifest,
        "topology: single\nnodes:\n  - role: sub\n    node_id: sub\n    host: sub.invalid\n    ssh_user: fixture\n    work_dir: /srv/fixture\n",
    );
    let help = relay(root, &["-h"]);
    assert_eq!(help.status.code(), Some(0), "{}", text(&help.stderr));
    assert!(
        text(&help.stdout).contains("--capture-native-events")
            && text(&help.stdout).contains("--allow-command PATTERN"),
        "{}",
        text(&help.stdout)
    );
    // a Codex runner has no native turn budget: --max-turns is given only for the Claude runner
    let base = [
        "--context-id",
        "evidence1",
        "--topology",
        "single",
        "--task",
        "x",
        "--resume",
        "new",
        "--no-campaign",
        "--emit-only",
        "--timeout-seconds",
        "60",
        "--budget-source",
        "fixture budget",
        "--manifest",
        manifest.to_str().unwrap(),
    ];
    let emit = |extra: &[&str]| {
        let mut args: Vec<&str> = base.to_vec();
        if !extra.contains(&"codex_cli") {
            args.extend_from_slice(&["--max-turns", "5"]);
        }
        args.extend_from_slice(extra);
        relay(root, &args)
    };

    let out = emit(&[
        "--capture-native-events",
        "--allow-command",
        "git status:*",
        "--allow-command=git log:*",
    ]);
    assert_eq!(out.status.code(), Some(0), "stderr={}", text(&out.stderr));
    let req = pv::loads(&text(&out.stdout)).unwrap_or(V::Null);
    assert_eq!(py_str(g(&req, "intent")), "delegate");
    assert!(
        matches!(g(&req, "capture_native_events"), V::Bool(true)),
        "{}",
        text(&out.stdout)
    );
    assert_eq!(
        items(g(&req, "allowed_commands"))
            .iter()
            .map(py_str)
            .collect::<Vec<_>>(),
        ["git status:*", "git log:*"],
        "{}",
        text(&out.stdout)
    );

    let plain = emit(&[]);
    assert_eq!(
        plain.status.code(),
        Some(0),
        "stderr={}",
        text(&plain.stderr)
    );
    let req = pv::loads(&text(&plain.stdout)).unwrap_or(V::Null);
    assert!(
        !pv::has(&req, "capture_native_events") && !pv::has(&req, "allowed_commands"),
        "{}",
        text(&plain.stdout)
    );

    for extra in [
        &["--allow-command", "git status:*,Edit"][..],
        &[
            "--provider",
            "codex_cli",
            "--sandbox-mode",
            "read-only",
            "--capture-native-events",
        ][..],
        &[
            "--provider",
            "codex_cli",
            "--sandbox-mode",
            "read-only",
            "--allow-command",
            "git status:*",
        ][..],
    ] {
        let out = emit(extra);
        assert_ne!(
            out.status.code(),
            Some(0),
            "{extra:?}: {}",
            text(&out.stdout)
        );
        assert!(
            text(&out.stderr).contains("request rejected before remote preflight"),
            "{extra:?}: {}",
            text(&out.stderr)
        );
        assert_eq!(text(&out.stdout), "", "{extra:?}: no request is emitted");
    }
}

/// Relay help lists both flags on stdout. Refused combinations emit a usage error on stderr.
#[test]
fn relay_help_and_usage_errors_name_the_new_flags() {
    let s = scratch("relay-usage");
    let root = &s.0;
    std::fs::create_dir_all(root.join("home")).unwrap();
    let help = relay(root, &["-h"]);
    let out = text(&help.stdout);
    assert_eq!(help.status.code(), Some(0), "{}", text(&help.stderr));
    assert!(out.starts_with("usage: relay.sh [-h]"), "{out}");
    for opt in [
        "  --emit-only",
        "  --self-test",
        "  --capture-native-events",
        "  --allow-command PATTERN",
    ] {
        assert!(
            out.lines().any(|l| l.starts_with(opt)),
            "the options list {opt:?}: {out}"
        );
    }
    for (args, error) in [
        (
            &["--context-id", "c", "--task", "x", "--task-file", "f"][..],
            "--task and --task-file are mutually exclusive",
        ),
        (
            &["--context-id", "c", "--handoff-issue", "x"][..],
            "--handoff-issue requires an observed issue and an explicit correction task",
        ),
        (
            &["--context-id", "c", "--continue", "--task", "x"][..],
            "--continue accepts --task-file, not --task",
        ),
        (
            &["--supervise-step", "camp-x", "--task", "x"][..],
            "--supervise-step does not accept task input",
        ),
    ] {
        let o = relay(root, args);
        let err = text(&o.stderr);
        assert_eq!(o.status.code(), Some(2), "{args:?}: {err}");
        assert!(err.starts_with("usage: relay.sh [-h]"), "{args:?}: {err}");
        assert!(
            err.contains("[--capture-native-events] [--allow-command PATTERN]"),
            "{args:?}: {err}"
        );
        assert_eq!(
            err.lines().last(),
            Some(format!("relay.sh: error: {error}").as_str()),
            "{args:?}: {err}"
        );
        assert_eq!(text(&o.stdout), "", "{args:?}");
    }
}

/// 6: Codex v2 needs no capture field: a delegation returns the CLI's JSONL as raw events (here with a command execution item).
#[test]
fn codex_delegate_returns_raw_events_without_a_capture_field() {
    let events = [
        r#"{"type": "thread.started", "thread_id": "thread-1"}"#,
        r#"{"type": "turn.started"}"#,
        r#"{"type": "item.completed", "item": {"type": "command_execution", "command": "git status --short", "aggregated_output": "clean", "exit_code": 0}}"#,
        r#"{"type": "item.completed", "item": {"type": "agent_message", "text": "{\"phase\":\"inspect\",\"status\":\"completed\"}"}}"#,
        r#"{"type": "turn.completed", "usage": {"input_tokens": 1, "output_tokens": 1}}"#,
    ];
    let case = Case::new("codex-delegate", "codex", &events);
    let (out, result) = case.invoke(&codex_request(&case.work(), ""));
    assert_eq!(
        out.status.code(),
        Some(0),
        "stdout={} stderr={}",
        text(&out.stdout),
        text(&out.stderr)
    );
    let argv = case.argv().expect("the codex stub ran");
    assert!(argv.iter().any(|a| a == "--json"), "{argv:?}");
    let raw = items(g(&result, "raw_events"));
    assert!(!raw.is_empty(), "{}", text(&out.stdout));
    assert!(
        raw.iter()
            .any(|e| py_str(g(g(e, "item"), "type")) == "command_execution"),
        "the command execution item is a raw event: {}",
        text(&out.stdout)
    );
}
