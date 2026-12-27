//! Unified SSH and local process-group transport for inner-harness provider adapters.
//!
//! Centralizes SSH hardening flags, nonblocking workspace `flock`, remote `setsid` deadline
//! watchdogs (`Framed`, `Passthrough`, `ClaudeLegacy`), and local `setsid` process-group reaping
//! (`SIGTERM` -> grace -> `SIGKILL`).

use crate::agent_control::process::{returncode, spawn, Completed, RunError};
use crate::pyhelp::shlex_quote;
use std::io::Read;
use std::time::{Duration, Instant};

/// Hardened non-interactive SSH flags shared by all remote provider transports.
/// Prevents TTY prompting, user config leakage, agent forwarding, and port forwarding.
pub const SSH_HARDENING: &[&str] = &[
    "-F",
    "/dev/null",
    "-o",
    "BatchMode=yes",
    "-o",
    "ConnectTimeout=8",
    "-o",
    "StrictHostKeyChecking=yes",
    "-o",
    "IdentitiesOnly=yes",
    "-o",
    "ForwardAgent=no",
    "-o",
    "ClearAllForwardings=yes",
    "-o",
    "RequestTTY=no",
];

/// Grace period (seconds) between process-group `SIGTERM` and `SIGKILL`.
pub const KILL_GRACE_SECONDS: f64 = 3.0;

/// Exit code emitted by `flock --nonblock` when another worker holds the workspace lock (`EX_TEMPFAIL`).
pub const LOCK_CONFLICT_EXIT: i32 = 75;

/// Microsecond wall-clock helper shared between the remote watchdogs and C22 evidence producer.
pub const REMOTE_CLOCK: &str =
    "now_us() { local t=$EPOCHREALTIME; t=${t//[.,]/}; echo $((10#$t)); }\n";

/// Base64-framed remote deadline watchdog used by `codex_cli`.
///
/// `$1` timeout seconds, `$2` request digest, remaining args are the worker argv.
const REMOTE_WATCHDOG_FRAMED: &str = r#"seconds=$1; digest=$2; shift 2
emit() { printf '%s\n' "$1"; }
child_line() { emit "{\"type\":\"adapter.child_line\",\"data\":\"$(printf '%s' "$1" | base64 -w0)\"}"; }
case $seconds in *.*) whole=${seconds%%.*}; frac=${seconds#*.}000000; frac=${frac:0:6} ;; *) whole=$seconds; frac=0 ;; esac
emit "{\"type\":\"adapter.framing_started\",\"request_digest\":\"$digest\"}"
exec 3< <(exec setsid "$@" </dev/null)
pid=$!
exited() { local st; [ -r "/proc/$pid/stat" ] || return 0; st=$(< "/proc/$pid/stat") || return 0; st=${st##*) }; [ "${st%% *}" = Z ]; }
deadline=$(( $(now_us) + ${whole:-0} * 1000000 + 10#$frac ))
buf=; timed_out=0; open=1
while :; do
  exited && break
  if (( $(now_us) >= deadline )); then
    exited && break
    kill -TERM -- "-$pid" 2>/dev/null && timed_out=1
    if (( timed_out )); then
      w=$(( $(now_us) + 3000000 ))
      while ! exited && (( $(now_us) < w )); do sleep 0.05; done
      exited || kill -KILL -- "-$pid" 2>/dev/null
      kill -KILL -- "-$pid" 2>/dev/null
    fi
    break
  fi
  if (( open )); then
    line=; IFS= read -r -t 0.1 -u 3 line; rc=$?
    if (( rc == 0 )); then child_line "$buf$line"; buf=
    elif (( rc > 128 )); then buf+=$line
    else buf+=$line; open=0; fi
  else
    sleep 0.1
  fi
done
if (( open )); then
  while read -t 0 -u 3; do
    line=; IFS= read -r -t 0.05 -u 3 line; rc=$?
    if (( rc == 0 )); then child_line "$buf$line"; buf=
    elif (( rc > 128 )); then buf+=$line; break
    else buf+=$line; break; fi
  done
fi
[ -n "$buf" ] && child_line "$buf"
exec 3<&-
if (( timed_out )); then
  wait "$pid" 2>/dev/null
  emit "{\"type\":\"adapter.deadline_reaped\",\"request_digest\":\"$digest\"}"
  exit 124
fi
wait "$pid"; rc=$?
emit "{\"type\":\"adapter.worker_exited\",\"request_digest\":\"$digest\",\"exit_code\":$rc}"
exit "$rc"
"#;

/// Raw-stdout passthrough remote deadline watchdog used by `agy`.
///
/// Kept compact and single-quote-free so nested SSH shell quoting stays well below Linux
/// `MAX_ARG_STRLEN` even for near-limit prompts. `$1` timeout seconds; remaining args run inside
/// their own session (`setsid`) with stdout/stderr forwarded untouched.
const REMOTE_WATCHDOG_PASSTHROUGH: &str = r#"t=$1; shift
setsid "$@" </dev/null &
pid=$!
exited() { [ ! -r /proc/$pid/stat ] && return 0; local st; st=$(</proc/$pid/stat) || return 0; st=${st##*) }; [ "${st%% *}" = Z ]; }
end=$(( $(now_us) + t * 1000000 ))
to=0
while ! exited; do
  if (( $(now_us) >= end )); then
    exited && break
    kill -TERM -- "-$pid" 2>/dev/null && to=1
    if (( to )); then
      w=$(( $(now_us) + 3000000 ))
      while ! exited && (( $(now_us) < w )); do sleep 0.05; done
      kill -KILL -- "-$pid" 2>/dev/null
    fi
    break
  fi
  sleep 0.05
done
wait "$pid" 2>/dev/null; rc=$?
(( to )) && exit 124
exit "$rc""#;

/// Borrowed SSH endpoint metadata extracted from a request's `target` object.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SshTarget<'a> {
    pub host: &'a str,
    pub ssh_user: Option<&'a str>,
    pub work_dir: Option<&'a str>,
}

/// Remote watchdog packaging strategy selected by each provider adapter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WatchdogMode<'a> {
    /// Base64-framed stdout watchdog with `flock` + `adapter.lock_acquired` marker (`codex_cli`).
    Framed {
        timeout: &'a str,
        digest: &'a str,
        binary_check: Option<(&'a str, &'a str)>,
    },
    /// Raw-stdout passthrough `setsid` watchdog with `mkdir -p -- output`, optional `test -f`,
    /// and nonblocking `flock` (`agy`).
    Passthrough {
        timeout: u64,
        required_file: Option<&'a str>,
    },
    /// Legacy `ENV timeout <seconds> <cmd>` wrapper (`claude_code`).
    ClaudeLegacy {
        env: &'a [&'a str],
        timeout: Option<&'a str>,
    },
}

/// Joins argv tokens with POSIX shell quoting.
#[must_use]
pub fn shell_join(argv: &[String]) -> String {
    argv.iter()
        .map(|arg| shlex_quote(arg))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Formats `[user@]host` for `ssh`.
#[must_use]
pub fn ssh_destination(target: &SshTarget<'_>) -> String {
    match target.ssh_user {
        Some(user) if !user.is_empty() => format!("{user}@{}", target.host),
        _ => target.host.to_string(),
    }
}

/// Builds the full hardened `ssh` argv executing `script` via `bash -lc`.
#[must_use]
pub fn build_ssh_argv(target: &SshTarget<'_>, script: &str) -> Vec<String> {
    let mut argv = Vec::with_capacity(SSH_HARDENING.len() + 4);
    argv.push("ssh".into());
    argv.extend(SSH_HARDENING.iter().map(|flag| (*flag).to_string()));
    argv.push("--".into());
    argv.push(ssh_destination(target));
    argv.push(format!("bash -lc {}", shlex_quote(script)));
    argv
}

/// Canonical workspace exclusion lock file path (`<work_dir>/output/.a2a-worker.lock`).
#[must_use]
pub fn lock_path(work_dir: &str) -> String {
    if work_dir.ends_with('/') {
        format!("{work_dir}output/.a2a-worker.lock")
    } else {
        format!("{work_dir}/output/.a2a-worker.lock")
    }
}

/// Wraps `payload` in nonblocking `flock` with conflict exit code [`LOCK_CONFLICT_EXIT`].
#[must_use]
pub fn locked_transport(work_dir: &str, payload: &[String]) -> Vec<String> {
    let mut argv = Vec::with_capacity(payload.len() + 5);
    argv.extend([
        "flock".into(),
        "--nonblock".into(),
        "--conflict-exit-code".into(),
        LOCK_CONFLICT_EXIT.to_string(),
        lock_path(work_dir),
    ]);
    argv.extend_from_slice(payload);
    argv
}

/// Wraps `inner` with nonblocking `flock` and an `adapter.lock_acquired` stdout marker.
#[must_use]
pub fn locked_argv(inner: &[String], work_dir: &str) -> Vec<String> {
    let marker = r#"{"type":"adapter.lock_acquired"}"#;
    let script = format!("printf '%s\\n' {}; exec \"$@\"", shlex_quote(marker));
    let mut worker = Vec::with_capacity(inner.len() + 4);
    worker.extend(["bash".into(), "-c".into(), script, "a2a-worker".into()]);
    worker.extend_from_slice(inner);
    locked_transport(work_dir, &worker)
}

/// Returns the standalone bash program for the base64-framed remote deadline watchdog.
#[must_use]
pub fn framed_watchdog_program() -> String {
    format!("{REMOTE_CLOCK}{REMOTE_WATCHDOG_FRAMED}")
}

/// Returns the standalone bash program for the raw-stdout passthrough remote deadline watchdog.
#[must_use]
pub fn passthrough_watchdog_program() -> String {
    format!("{REMOTE_CLOCK}{REMOTE_WATCHDOG_PASSTHROUGH}")
}

/// Builds the remote `bash -lc` script for `inner` under the selected [`WatchdogMode`].
#[must_use]
pub fn remote_watchdog_script(
    work_dir: Option<&str>,
    inner: &[String],
    mode: WatchdogMode<'_>,
) -> String {
    match mode {
        WatchdogMode::Framed {
            timeout,
            digest,
            binary_check,
        } => {
            let cwd = work_dir.unwrap_or("");
            let mut tokens = vec![
                "bash".into(),
                "-c".into(),
                framed_watchdog_program(),
                "a2a-watchdog".into(),
                timeout.into(),
                digest.into(),
            ];
            tokens.extend(locked_argv(inner, cwd));
            let exec_body = format!("exec {}", shell_join(&tokens));
            let guarded = match binary_check {
                Some((bin, marker)) => format!(
                    "{{ command -v {} >/dev/null 2>&1 || {{ printf '%s\\n' {}; exit 127; }}; {exec_body}; }}",
                    shlex_quote(bin),
                    shlex_quote(marker),
                ),
                None => exec_body,
            };
            format!("cd {} && mkdir -p -- output && {guarded}", shlex_quote(cwd))
        }
        WatchdogMode::Passthrough {
            timeout,
            required_file,
        } => {
            let cwd = work_dir.unwrap_or("");
            let mut watchdog_cmd = Vec::with_capacity(inner.len() + 5);
            watchdog_cmd.extend([
                "bash".into(),
                "-c".into(),
                passthrough_watchdog_program(),
                "a2a-watchdog".into(),
                timeout.to_string(),
            ]);
            watchdog_cmd.extend_from_slice(inner);
            let locked = locked_transport(cwd, &watchdog_cmd);
            let file_check = match required_file {
                Some(path) => format!("test -f {} && ", shlex_quote(path)),
                None => String::new(),
            };
            format!(
                "cd -- {} && mkdir -p -- output && {file_check}exec {}",
                shlex_quote(cwd),
                shell_join(&locked),
            )
        }
        WatchdogMode::ClaudeLegacy { env, timeout } => {
            let mut remote_inner = shell_join(inner);
            if let Some(secs) = timeout {
                remote_inner = format!("timeout {secs} {remote_inner}");
            }
            if !env.is_empty() {
                remote_inner = format!("{} {remote_inner}", env.join(" "));
            }
            match work_dir {
                Some(w) if !w.is_empty() => format!("cd {} && {remote_inner}", shlex_quote(w)),
                _ => remote_inner,
            }
        }
    }
}

/// Sends POSIX signal `sig` to the process group whose PGID equals `pid`.
pub fn signal_process_group(pid: u32, sig: i32) {
    // SAFETY: `killpg` is a standard POSIX syscall taking a `pid_t` process-group ID and signal
    // number. `pid` comes from a live `std::process::Child` spawned in its own session (`setsid`),
    // so `pid > 0` and `-pid` addresses only that child's process group.
    unsafe {
        libc::killpg(pid as libc::pid_t, sig);
    }
}

fn pipe_reader<R: Read + Send + 'static>(mut reader: R) -> std::thread::JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = reader.read_to_end(&mut buf);
        buf
    })
}

/// Runs `argv` locally inside its own session (`setsid`). If `timeout_seconds` elapses before
/// exit, sends `SIGTERM` to the entire process group, waits up to `grace_seconds`, then sends
/// `SIGKILL` to the entire process group before returning [`RunError::Timeout`].
pub fn run_in_session(
    argv: &[String],
    cwd: Option<&str>,
    timeout_seconds: Option<f64>,
    grace_seconds: f64,
) -> Result<Completed, RunError> {
    let mut child = spawn(argv, cwd, true).map_err(RunError::Os)?;
    let stdout_handle = pipe_reader(
        child
            .stdout
            .take()
            .expect("spawn always attaches a stdout pipe"),
    );
    let stderr_handle = pipe_reader(
        child
            .stderr
            .take()
            .expect("spawn always attaches a stderr pipe"),
    );
    let started = Instant::now();
    loop {
        if let Ok(Some(status)) = child.try_wait() {
            return Ok(Completed {
                returncode: returncode(status),
                stdout: stdout_handle.join().unwrap_or_default(),
                stderr: stderr_handle.join().unwrap_or_default(),
            });
        }
        if let Some(limit) = timeout_seconds {
            if started.elapsed().as_secs_f64() >= limit {
                let pid = child.id();
                signal_process_group(pid, libc::SIGTERM);
                let grace_start = Instant::now();
                let mut exited = false;
                while grace_start.elapsed().as_secs_f64() < grace_seconds {
                    if let Ok(Some(_)) = child.try_wait() {
                        exited = true;
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
                if !exited {
                    signal_process_group(pid, libc::SIGKILL);
                }
                // Always sweep the process group so detached descendants cannot outlive the leader.
                signal_process_group(pid, libc::SIGKILL);
                let _ = child.wait();
                let stdout = stdout_handle.join().unwrap_or_default();
                let _ = stderr_handle.join();
                return Err(RunError::Timeout { stdout });
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pyhelp::shlex_split;
    use std::fs;
    use std::process::Command;

    #[test]
    fn ssh_hardening_and_argv_invariants() {
        for required in [
            "BatchMode=yes",
            "ConnectTimeout=8",
            "StrictHostKeyChecking=yes",
            "IdentitiesOnly=yes",
            "ForwardAgent=no",
            "ClearAllForwardings=yes",
            "RequestTTY=no",
        ] {
            assert!(SSH_HARDENING.contains(&required), "missing {required}");
        }
        let target = SshTarget {
            host: "192.0.2.10",
            ssh_user: Some("probe"),
            work_dir: Some("/tmp/work space"),
        };
        assert_eq!(ssh_destination(&target), "probe@192.0.2.10");
        let argv = build_ssh_argv(&target, "echo ok");
        assert_eq!(argv[0], "ssh");
        let dd = argv.iter().position(|t| t == "--").unwrap();
        assert_eq!(argv[dd + 1], "probe@192.0.2.10");
        assert_eq!(argv.last().unwrap(), "bash -lc 'echo ok'");

        let userless = SshTarget {
            host: "192.0.2.10",
            ssh_user: None,
            work_dir: None,
        };
        assert_eq!(ssh_destination(&userless), "192.0.2.10");
    }

    #[test]
    fn locked_transport_and_argv_format() {
        let inner = vec!["agy".to_string(), "-p".to_string(), "hi".to_string()];
        let locked = locked_transport("/srv/work", &inner);
        assert_eq!(
            &locked[..5],
            [
                "flock",
                "--nonblock",
                "--conflict-exit-code",
                "75",
                "/srv/work/output/.a2a-worker.lock",
            ]
        );
        assert_eq!(&locked[5..], inner.as_slice());
        assert_eq!(lock_path("/srv/work/"), "/srv/work/output/.a2a-worker.lock");

        let with_marker = locked_argv(&inner, "/srv/work");
        assert_eq!(with_marker[0], "flock");
        assert!(with_marker.iter().any(|t| t.contains("adapter.lock_acquired")));
    }

    #[test]
    fn remote_watchdog_script_modes() {
        let inner = vec!["agy".to_string(), "-p".to_string(), "hello world".to_string()];

        let passthrough = remote_watchdog_script(
            Some("/w"),
            &inner,
            WatchdogMode::Passthrough {
                timeout: 60,
                required_file: Some("/w/.agents/agy-settings.local.json"),
            },
        );
        assert!(passthrough.starts_with("cd -- /w && mkdir -p -- output && test -f /w/.agents/agy-settings.local.json && exec flock --nonblock --conflict-exit-code 75 /w/output/.a2a-worker.lock "));
        assert!(passthrough.contains("setsid"));
        assert!(passthrough.contains("kill -TERM"));
        assert!(passthrough.contains("kill -KILL"));
        assert!(!passthrough.contains("python3"));

        let claude = remote_watchdog_script(
            Some("/tmp/runtime probe"),
            &["claude".to_string(), "-p".to_string(), "hi".to_string()],
            WatchdogMode::ClaudeLegacy {
                env: &["CLAUDE_CODE_RETRY_WATCHDOG=1"],
                timeout: Some("60"),
            },
        );
        assert!(claude.starts_with("cd '/tmp/runtime probe' && CLAUDE_CODE_RETRY_WATCHDOG=1 timeout 60 claude "));

        let framed = remote_watchdog_script(
            Some("/tmp/sub"),
            &["codex".to_string(), "exec".to_string()],
            WatchdogMode::Framed {
                timeout: "30",
                digest: "abc123",
                binary_check: Some(("codex", r#"{"type":"adapter.runner_missing"}"#)),
            },
        );
        assert!(framed.contains("adapter.deadline_reaped"));
        assert!(framed.contains("adapter.runner_missing"));
        assert!(framed.contains("setsid"));
        assert!(framed.contains("kill -TERM"));
        assert!(!framed.contains("python3"));

        let target = SshTarget {
            host: "192.0.2.1",
            ssh_user: Some("sub"),
            work_dir: Some("/w"),
        };
        let ssh = build_ssh_argv(&target, &passthrough);
        let parsed = shlex_split(ssh.last().unwrap());
        assert_eq!(parsed[0], "bash");
        assert_eq!(parsed[1], "-lc");
        assert_eq!(parsed[2], passthrough);
    }

    struct TempDir(std::path::PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "a2a-transport-{tag}-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or(0)
            ));
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            if self.0.exists() {
                drop(fs::remove_dir_all(&self.0));
            }
        }
    }

    fn pid_is_reaped(pid: i64) -> bool {
        let state = fs::read_to_string(format!("/proc/{pid}/stat"))
            .ok()
            .and_then(|t| {
                t.rsplit_once(')')
                    .map(|x| x.1.split_whitespace().next().unwrap_or("").to_string())
            });
        state.is_none() || state.as_deref() == Some("Z")
    }

    #[test]
    fn passthrough_watchdog_forwards_raw_jsonl_and_reaps_term_ignoring_descendant() {
        let dir = TempDir::new("passthrough");
        let work = dir.0.to_str().unwrap();

        // 1. Raw JSONL stdout is forwarded untouched with exact exit status.
        let ok_inner = vec![
            "bash".to_string(),
            "-c".to_string(),
            r#"printf '{"event":"init"}\n{"event":"result"}\n'; exit 0"#.to_string(),
        ];
        let ok_script = remote_watchdog_script(
            Some(work),
            &ok_inner,
            WatchdogMode::Passthrough {
                timeout: 10,
                required_file: None,
            },
        );
        let out = Command::new("bash").args(["-lc", &ok_script]).output().unwrap();
        assert_eq!(out.status.code(), Some(0));
        assert_eq!(
            String::from_utf8(out.stdout).unwrap(),
            "{\"event\":\"init\"}\n{\"event\":\"result\"}\n"
        );

        // 2. Nonzero exit code is preserved.
        let fail_inner = vec!["bash".to_string(), "-c".to_string(), "exit 42".to_string()];
        let fail_script = remote_watchdog_script(
            Some(work),
            &fail_inner,
            WatchdogMode::Passthrough {
                timeout: 10,
                required_file: None,
            },
        );
        let out = Command::new("bash").args(["-lc", &fail_script]).output().unwrap();
        assert_eq!(out.status.code(), Some(42));

        // 3. Deadline expiry kills a TERM-ignoring descendant in the process group and exits 124.
        let pid_file = dir.0.join("descendant.pid");
        let fixture = dir.0.join("hang.sh");
        fs::write(
            &fixture,
            "( trap '' TERM; exec sleep 60 ) &\nprintf '%s' \"$!\" > \"$1\"\nsleep 60\n",
        )
        .unwrap();
        let hang_inner = vec![
            "bash".to_string(),
            fixture.display().to_string(),
            pid_file.display().to_string(),
        ];
        let hang_script = remote_watchdog_script(
            Some(work),
            &hang_inner,
            WatchdogMode::Passthrough {
                timeout: 1,
                required_file: None,
            },
        );
        let started = Instant::now();
        let out = Command::new("bash")
            .args(["-lc", &hang_script])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(124));
        assert!(started.elapsed() < Duration::from_secs(8));
        let desc_pid: i64 = fs::read_to_string(&pid_file)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        assert!(pid_is_reaped(desc_pid), "descendant {desc_pid} survived");
    }

    #[test]
    fn run_in_session_reaps_term_ignoring_descendant() {
        let dir = TempDir::new("local");
        let pid_file = dir.0.join("child.pid");
        let fixture = dir.0.join("hang.sh");
        fs::write(
            &fixture,
            "( trap '' TERM; exec sleep 60 ) &\nprintf '%s' \"$!\" > \"$1\"\nprintf 'partial\\n'\nsleep 60\n",
        )
        .unwrap();
        let argv = vec![
            "bash".to_string(),
            fixture.display().to_string(),
            pid_file.display().to_string(),
        ];
        let started = Instant::now();
        let err = run_in_session(&argv, dir.0.to_str(), Some(0.3), 0.15).unwrap_err();
        assert!(started.elapsed() < Duration::from_secs(4));
        match err {
            RunError::Timeout { stdout } => {
                assert!(String::from_utf8_lossy(&stdout).contains("partial"));
            }
            other => panic!("expected Timeout, got {other:?}"),
        }
        let desc_pid: i64 = fs::read_to_string(&pid_file)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        assert!(pid_is_reaped(desc_pid), "descendant {desc_pid} survived");
    }
}
