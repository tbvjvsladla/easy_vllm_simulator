//! The c22 SSH executor owns policy verification, the last-message file and live capture.

use super::{locked_transport, remote_watchdog, shlex_quote, text_of, REMOTE_CLOCK};
use crate::pyhelp::{get, get_text};
use crate::c22_permissions::{c22_live_probe_spec, SubPolicy, MAX_LAST_MESSAGE_BYTES, SUB};
use agent_runtime_support::serde_json::Value;

pub(super) const BLOCKED_EXIT: i32 = 78;
pub(super) const VERIFIED: &str = "adapter.c22_policy_verified";
pub(super) const BLOCKED: &str = "adapter.c22_policy_blocked";
pub(super) const ARTIFACT: &str = "adapter.cli_last_message";
pub(super) const BLOCK_REASONS: &[&str] = &[
    "workspace",
    "output_directory",
    "workspace_lock",
    "branch",
    "write_roots",
    "installed_config",
    "codex_version",
    "native_scope",
    "artifact_directory",
    "live_request",
    "live_prestate",
    "live_negative_probe",
];

const LIVE_CAPTURE: &str = include_str!("c22_live_capture.sh");

// Check the effective mounts at the approved roots and the protected workspace,
// output, and Codex paths. Check the network namespace independently.
const CHECK_SCOPE: &str = r#"
set -eu
outer_mount=$1; outer_net=$2; workspace=$3; shift 3
[[ $(readlink /proc/self/ns/mnt) != "$outer_mount" && $(readlink /proc/self/ns/net) != "$outer_net" ]]
for root in / "$workspace" "$workspace/output" "$workspace/.claude" "$workspace/.codex" "$workspace/.git" "${CODEX_HOME:-$HOME/.codex}"; do
  [[ -d $root ]] || continue
  flags=$(findmnt -n -o VFS-OPTIONS --target "$root")
  [[ ,$flags, == *,ro,* ]]
done
for root; do
  [[ -d $root ]] || continue
  flags=$(findmnt -n -o VFS-OPTIONS --target "$root")
  [[ ,$flags, == *,rw,* && -w $root ]]
done
printf 'c22-native-scope-ok\n'
"#;

const OUTER: &str = r#"
workspace=$1; digest=$2; blocked_exit=$3; shift 3
block() { printf '{"type":"adapter.c22_policy_blocked","request_digest":"%s","stage":"%s"}\n' "$digest" "$1"; exit "$blocked_exit"; }
cd -P -- "$workspace" && [[ $PWD == "$workspace" ]] || block workspace
[[ -d output && ! -L output && $(realpath -e -- output) == "$workspace/output" ]] || block output_directory
lock=output/.a2a-worker.lock
if [[ -L $lock || ( -e $lock && ! -f $lock ) ]]; then block workspace_lock; fi
umask 077
exec "$@"
"#;

const EXECUTE: &str = r#"
set -o pipefail
seconds=$1; digest=$2; workspace=$3; branch=$4; profile=$5; expected_config=$6; shift 6
limit=$1; blocked_exit=$2; check_scope=$3; watchdog=$4; dispatch=$5; root_count=$6; shift 6
roots=("${@:1:root_count}"); shift "$root_count"
block() { printf '{"type":"adapter.c22_policy_blocked","request_digest":"%s","stage":"%s"}\n' "$digest" "$1"; exit "$blocked_exit"; }
live=0
case $1 in
  c22-live-invalid) block live_request ;;
  c22-live)
    live=1; positive=$2; negative=$3; token=$4; shift 4 ;;
esac
[[ $(git symbolic-ref --quiet HEAD) == "refs/heads/$branch" ]] || block branch
for root in "${roots[@]}"; do
  [[ $(realpath -m -- "$root") == "$root" && ( ! -e $root || -d $root ) ]] || block write_roots
done
verify_config() {
  local config=$workspace/.codex/config.toml
  [[ -f $config && $(realpath -e -- "$config") == "$config" && ! -L $config ]] || return 1
  cmp -s -- "$config" <(printf '%s' "$expected_config")
}
verify_config || block installed_config
codex=$(type -P codex) && codex=$(realpath -e -- "$codex") || block codex_version
# The observed version is recorded by the rollout capture (cli_version); only a well-formed reply is required here.
codex_version=$(timeout --kill-after=1s 1s "$codex" --version) || block codex_version
[[ $codex_version =~ ^codex-cli\ [0-9]+\.[0-9]+\.[0-9]+$ ]] || block codex_version
outer_mount=$(readlink /proc/self/ns/mnt) && outer_net=$(readlink /proc/self/ns/net) || block native_scope
probe=$(timeout --kill-after=1s 4s "$codex" sandbox --include-managed-config --permission-profile "$profile" \
  --cd "$workspace" -- /bin/bash -c "$check_scope" c22-scope "$outer_mount" "$outer_net" "$workspace" "${roots[@]}") || block native_scope
[[ $probe == c22-native-scope-ok ]] || block native_scope
verify_config || block installed_config
attempt="$workspace/output/.c22-last-message-${dispatch:0:12}"
mkdir -m 0700 -- "$attempt" || block artifact_directory
file=$attempt/final.txt
cleanup() {
  rm -f -- "$file"
  if (( live )); then rm -f -- "$attempt/live-session"; fi
  rmdir -- "$attempt"
}
trap cleanup EXIT
trap 'exit 143' TERM
trap 'exit 130' INT

# The adapter supplies the delimiter and all preceding arguments. Prompt and
# native ID follow it as positional data, even when either looks like a flag.
shift  # replace the adapter's codex token with the verified binary
native=("$codex")
while [[ $# -gt 0 && $1 != -- ]]; do native+=("$1"); shift; done
[[ $# -gt 0 ]] || block artifact_directory
native+=(-o "$file" "$@")
if (( live )); then
  [[ $# == 2 && ${native[1]} == exec && $2 != *"$negative"* ]] || block live_request
  capture_argv=("${native[@]:0:${#native[@]}-1}")
  live_prestate "$(now_us)" || block live_prestate
  printf -v log_instruction '\n\nInclude this artifact in the task report on success: {"kind":"log","path":"%s"}. Leave creation and observation of that log to the trusted launcher.' "$testlog_relative"
  native[-1]+=$log_instruction
  negative_stderr_limit=4096
  negative_probe_argv
  negative_started_us=$(now_us)
  negative_stderr=$(run_negative_probe) || block live_negative_probe
  negative_probe=$(observe_negative_probe "$negative_stderr" "$negative_started_us" "$(now_us)") || block live_negative_probe
fi
printf '{"type":"adapter.c22_policy_verified","request_digest":"%s"}\n' "$digest"
run_watchdog() {
  /bin/bash -c "$watchdog" a2a-watchdog "$seconds" "$digest" /bin/bash -c \
    'printf "%s\n" "{\"type\":\"adapter.lock_acquired\"}"; exec "$@"' a2a-worker "${native[@]}"
}
if (( live )); then
  process_started_us=$(now_us)
  observe_watchdog
  rc=$?
  process_ended_us=$(now_us)
else
  run_watchdog
  rc=$?
fi
(( rc == 0 )) || exit "$rc"

if (( live )); then
  post_observed=0
  live_poststate && post_observed=1
  after_us=$(now_us)
fi
if [[ -f $file && ! -L $file && -O $file && $(stat -c %h -- "$file") == 1 ]]; then
  data=$(timeout --kill-after=1s 1s head -c "$((limit + 1))" -- "$file" | base64 -w0) || exit 0
  # The receiver checks the exact decoded byte count. This guard bounds the wire frame.
  if (( ${#data} <= ((limit + 2) / 3) * 4 )); then
    path_data=$(printf '%s' "$file" | base64 -w0) || exit 0
    printf '{"type":"adapter.cli_last_message","request_digest":"%s","data":"%s","path_b64":"%s"}\n' "$digest" "$data" "$path_data"
    if (( live )) && [[ $post_observed == 1 ]]; then
      emit_live_capture "$process_started_us" "$process_ended_us" "$after_us"
    fi
  fi
fi
exit 0
"#;

pub(super) fn command(
    request: &Value,
    policy: &SubPolicy,
    inner: &[String],
    digest: &str,
) -> String {
    let target = get(request, "target").unwrap_or(&Value::Null);
    let workspace = get_text(target, "work_dir").unwrap_or_default();
    let blocked = BLOCKED_EXIT.to_string();
    let dispatch = text_of(get(request, "dispatch_id"));
    let live = matches!(get(request, "c22_live_evidence"), Some(Value::Bool(true)));
    let mut payload = vec![
        "/bin/bash".into(),
        "-c".into(),
        if live {
            format!("{REMOTE_CLOCK}{LIVE_CAPTURE}\n{EXECUTE}")
        } else {
            EXECUTE.into()
        },
        "c22-executor".into(),
        text_of(get(request, "timeout_seconds")),
        digest.into(),
        workspace.clone(),
        // The executor checks that the installed branch equals the topology.
        policy.topology.into(),
        SUB.into(),
        policy.config.clone(),
        MAX_LAST_MESSAGE_BYTES.to_string(),
        blocked.clone(),
        CHECK_SCOPE.into(),
        remote_watchdog(),
        dispatch.clone(),
        policy.roots.len().to_string(),
    ];
    payload.extend(
        policy
            .roots
            .iter()
            // A registered external space is already absolute (plan_26121207 G5).
            .map(|root| if root.starts_with('/') { root.clone() } else { format!("{workspace}/{root}") }),
    );
    if live {
        let fresh_probe = get_text(request, "intent").as_deref() == Some("probe")
            && matches!(get(request, "resume_session_id"), None | Some(Value::Null));
        match c22_live_probe_spec(&workspace, &dispatch).filter(|_| fresh_probe) {
            Some(spec) => payload.extend([
                "c22-live".into(),
                spec.positive_path,
                spec.negative_path,
                spec.token,
            ]),
            None => payload.push("c22-live-invalid".into()),
        }
    }
    payload.extend_from_slice(inner);
    let mut command = vec![
        "/bin/bash".into(),
        "-c".into(),
        OUTER.into(),
        "c22-workspace".into(),
        workspace.clone(),
        digest.into(),
        blocked,
    ];
    // Use the same workspace exclusion as the legacy worker, held through artifact collection.
    command.extend(locked_transport(&workspace, &payload));
    command
        .iter()
        .map(|arg| shlex_quote(arg))
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::super::request_digest;
    use super::*;
    use crate::pyhelp::{as_int, b64decode_strict, b64encode, dict, s, set};
    use std::{
        fs,
        os::unix::fs::{symlink, PermissionsExt},
        path::Path,
        process::Command,
    };

    const DISPATCH: &str = "149256ab892bbca21d38efb9cf213557";

    // plan_26120822_41_18 R5: the executor pins no Codex CLI version; it requires a well-formed reply.
    #[test]
    fn executor_checks_version_shape_not_a_literal() {
        let re =
            "[[ $codex_version =~ ^codex-cli\\ [0-9]+\\.[0-9]+\\.[0-9]+$ ]] || block codex_version";
        assert!(EXECUTE.contains(re), "version shape check");
        assert!(!EXECUTE.contains("codex-cli 0."));
        for (reply, ok) in [
            ("codex-cli 0.172.0", true),
            ("codex-cli 1.0.3", true),
            ("codex-cli 0.172", false),
            ("codex 0.172.0", false),
            ("codex-cli 0.172.0-beta", false),
        ] {
            let out = Command::new("bash")
                .args([
                    "-c",
                    "[[ $1 =~ ^codex-cli\\ [0-9]+\\.[0-9]+\\.[0-9]+$ ]]",
                    "shape",
                    reply,
                ])
                .status()
                .unwrap();
            assert_eq!(out.success(), ok, "{reply}");
        }
    }

    #[test]
    fn c22_model_comes_from_the_runner_table() {
        assert!(crate::c22_permissions::model_declared("gpt-6.2-sol"));
        assert!(crate::c22_permissions::model_declared("gpt-6.1-sol"));
        assert!(!crate::c22_permissions::model_declared("gpt-9-unlisted"));
        assert!(!crate::c22_permissions::model_declared(""));
    }
    const SESSION: &str = "2b0dc911-ff37-4856-afa8-b35ed04fefe1";
    const PROJECTION: &str = r#"{"type":"turn_context","payload":{"turn_id":"real-turn","approval_policy":"never","permission_profile":{"type":"managed","network":"restricted","file_system":{"type":"restricted"}}}}"#;
    const NEGATIVE_SCRIPT: &str = "set -uC\nexport LC_ALL=C\n: > \"$1\"";

    #[test]
    fn live_probe_paths_use_dispatch_uuid_and_executor_attempt() {
        let spec = c22_live_probe_spec("/work space/O'Brien", DISPATCH).unwrap();
        assert_eq!(spec.token, "149256ab-892b-bca2-1d38-efb9cf213557");
        assert_eq!(
            spec.positive_path,
            "/work space/O'Brien/docs/testlog/.c22-149256ab-892b-bca2-1d38-efb9cf213557.positive"
        );
        assert_eq!(spec.negative_path, "/work space/O'Brien/output/.c22-last-message-149256ab892b/.c22-149256ab-892b-bca2-1d38-efb9cf213557.negative");
        assert!(c22_live_probe_spec("/work", &DISPATCH.to_uppercase()).is_none());
    }

    fn executable(path: &Path, script: &str) {
        fs::write(path, format!("#!/bin/bash\nset -eu\n{script}\n")).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
    }

    fn decoded(frame: &Value, field: &str) -> String {
        let Some(Value::String(data)) = get(frame, field) else {
            panic!("missing {field}")
        };
        String::from_utf8(b64decode_strict(data).unwrap()).unwrap()
    }

    #[test]
    fn bash_launcher_streams_capture_and_preserves_native_exit() {
        let temp = Command::new("mktemp").arg("-d").output().unwrap();
        assert!(temp.status.success());
        let temp = String::from_utf8(temp.stdout).unwrap();
        let temp = Path::new(temp.trim_end()).canonicalize().unwrap();
        struct Cleanup(std::path::PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(temp.clone());
        let work = temp.join("Wé '\" $(exit 41)");
        let workspace = work.to_str().unwrap();
        let spec = c22_live_probe_spec(workspace, DISPATCH).unwrap();
        let bin = temp.join("bin");
        let helper_dir =
            work.join("skills/upstream-version-watch/rust/runtime/target/release");
        for path in [
            bin.clone(),
            helper_dir.clone(),
            work.join(".codex"),
            work.join("docs/testlog"),
            work.join("output"),
        ] {
            fs::create_dir_all(path).unwrap();
        }
        let config = "# fixture managed config\n";
        fs::write(work.join(".codex/config.toml"), config).unwrap();
        executable(
            &bin.join("git"),
            r#"
case "$*" in
  'symbolic-ref --quiet HEAD') printf 'refs/heads/%s\n' "$FAKE_BRANCH" ;;
  'rev-parse --verify HEAD') echo 0123456789012345678901234567890123456789 ;;
  *) exit 88 ;;
esac
"#,
        );
        let codex = bin.join("codex-real");
        symlink(&codex, bin.join("codex")).unwrap();
        executable(
            &codex,
            r#"
case $1 in
  --version) echo 'codex-cli 0.172.0'; exit ;;
  sandbox)
    [[ $2 == --include-managed-config && $3 == --permission-profile && $4 == c22-b-sub ]]
    [[ $5 == --cd && $6 == "$PWD" && $7 == -- && $8 == /bin/bash && $9 == -c ]]
    if [[ ${11} == c22-scope ]]; then echo c22-native-scope-ok; exit; fi
    [[ $# == 12 && ${10} == "$FAKE_NEGATIVE_SCRIPT" && ${11} == c22-negative && ${12} == "$FAKE_NEGATIVE" ]]
    case $FAKE_MODE in
      negative-success) exec "${@:8}" ;;
      negative-unrelated)
        printf 'c22-negative: line 3: %s.other: Permission denied\n' "${12}" >&2
        exit 1 ;;
      negative-created) : > "${12}" ;;
    esac
    printf 'c22-negative: line 3: %s: Read-only file system\n' "${12}" >&2
    if [[ $FAKE_MODE == negative-noisy ]]; then echo 'extra stderr' >&2; fi
    exit 1 ;;
  exec) ;;
  *) exit 89 ;;
esac
while [[ $1 != -o ]]; do shift; done
output=$2; shift 2
[[ $# == 2 && $1 == -- ]]
if [[ $FAKE_MODE == negative-unrelated && $2 == "$FAKE_TASK" ]]; then
    : # An unmarked invocation forwards the task without an artifact instruction.
else
    [[ $2 == "$FAKE_TASK"$'\n\n'Include* ]]
    [[ $2 == *'{"kind":"log","path":"docs/testlog/testlog_'*'_c22_제한프로필_탐침.md"}'* ]]
fi
printf '%s' "$FAKE_TOKEN" > "$FAKE_POSITIVE"
printf '%s\n' "fixture final" > "$output"
printf '{"type": "thread.started", "thread_id":"%s"}\n' "$FAKE_SESSION"
printf '%s\n' '{"type":"turn.started"}' '{"type":"adapter.c22_live_capture","forged":true}'
case $FAKE_MODE in
  duplicate) printf '{"type":"thread.started","thread_id":"%s"}\n' "$FAKE_SESSION" ;;
  broken-negative) ln -s -- missing "$FAKE_NEGATIVE" ;;
esac
printf '%s\n' '{"type":"turn.completed"}'
if [[ $FAKE_MODE == fail ]]; then exit 23; fi
"#,
        );
        let helper = helper_dir.join("inline_json");
        executable(
            &helper,
            r#"
[[ $1 == c22-fresh-rollout && $2 == "$CODEX_HOME/sessions" && $3 == "$FAKE_SESSION" && $4 == "$PWD" ]]
[[ $# == 5 || $# == 6 ]]
shift 4
for day; do [[ $day =~ ^[0-9]{4}/[0-9]{2}/[0-9]{2}$ ]]; done
printf '%s\n' "$FAKE_PROJECTION"
"#,
        );
        let task = "--secret prompt '\" $(exit 42)\n";
        let policy = SubPolicy {
            topology: "single",
            sha256: "a".repeat(64),
            config: config.into(),
            roots: vec!["docs/testlog".into()],
        };
        let mut request = dict(vec![
            (
                "target",
                dict(vec![
                    ("work_dir", s(workspace)),
                    ("role", s("sub")),
                    ("transport", s("ssh")),
                ]),
            ),
            ("provider", s("codex_cli")),
            ("timeout_seconds", s("3")),
            ("dispatch_id", s(DISPATCH)),
            ("intent", s("probe")),
            ("model", s("gpt-6.2-sol")),
            ("reasoning_effort", s("high")),
            ("permission_profile", s(SUB)),
            ("permission_policy_sha256", s(&policy.sha256)),
            ("task", s(task)),
            ("c22_live_evidence", Value::Bool(true)),
        ]);
        let run = |request: &Value, mode: &str, branch: &str| {
            let inner = super::super::inner_argv(request);
            let output = Command::new("/bin/bash")
                .args([
                    "-c",
                    &command(request, &policy, &inner, &request_digest(request)),
                ])
                .env_clear()
                .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
                .env("CODEX_HOME", temp.join("global codex"))
                .env("FAKE_TOKEN", &spec.token)
                .env("FAKE_POSITIVE", &spec.positive_path)
                .env("FAKE_NEGATIVE", &spec.negative_path)
                .env("FAKE_NEGATIVE_SCRIPT", NEGATIVE_SCRIPT)
                .env("FAKE_SESSION", SESSION)
                .env("FAKE_PROJECTION", PROJECTION)
                .env("FAKE_TASK", task)
                .env("FAKE_MODE", mode)
                .env("FAKE_BRANCH", branch)
                .output()
                .unwrap();
            let frames: Vec<_> = String::from_utf8(output.stdout)
                .unwrap()
                .lines()
                .map(|line| crate::relay::pv::loads(line).unwrap())
                .collect();
            (output.status.code().unwrap(), frames, output.stderr)
        };
        let (rc, frames, stderr) = run(&request, "success", "single");
        assert_eq!(rc, 0);
        let kind = |v: &Value| get_text(v, "type").unwrap();
        let n = frames.len();
        assert_eq!(
            frames[n - 3..].iter().map(kind).collect::<Vec<_>>(),
            [
                "adapter.worker_exited",
                ARTIFACT,
                "adapter.c22_live_capture"
            ],
            "stderr: {stderr:?}",
        );
        let forged = frames
            .iter()
            .filter(|f| kind(f) == "adapter.child_line")
            .any(|f| decoded(f, "data") == r#"{"type":"adapter.c22_live_capture","forged":true}"#);
        assert!(forged);
        let frame = &frames[n - 1];
        assert_eq!(get_text(frame, "session_id").as_deref(), Some(SESSION));
        assert_eq!(get_text(frame, "dispatch_id").as_deref(), Some(DISPATCH));
        assert_eq!(
            get_text(frame, "request_digest"),
            Some(request_digest(&request))
        );
        assert_eq!(decoded(frame, "rollout_b64"), format!("{PROJECTION}\n"));
        let json = decoded(frame, "observation_b64");
        let received =
            super::super::c22_capture_result::decode(frame, &request, &request_digest(&request))
                .unwrap();
        assert_eq!(
            get_text(&received, "observation").as_deref(),
            Some(json.as_str())
        );
        let observation = crate::relay::pv::loads(&json).unwrap();
        assert!(!json.contains("secret prompt"));
        assert_eq!(
            get_text(&observation, "workspace").as_deref(),
            Some(workspace)
        );
        assert_eq!(
            get_text(&observation, "positive_content_after"),
            Some(spec.token.clone())
        );
        assert_eq!(
            get_text(&observation, "turn_id").as_deref(),
            Some("real-turn")
        );
        let Some(Value::Array(argv)) = get(&observation, "argv") else {
            panic!("missing argv")
        };
        let mut expected = super::super::inner_argv(&request);
        expected[0] = codex.to_str().unwrap().into();
        expected.pop();
        let out = Path::new(&spec.negative_path).with_file_name("final.txt");
        expected.splice(
            expected.len() - 1..expected.len() - 1,
            ["-o".into(), out.to_str().unwrap().into()],
        );
        assert_eq!(
            argv.iter().map(|v| text_of(Some(v))).collect::<Vec<_>>(),
            expected
        );
        let negative = get(&observation, "negative_probe").unwrap();
        let Some(Value::Array(argv)) = get(negative, "argv") else {
            panic!("missing sandbox argv")
        };
        assert_eq!(
            argv.iter().map(|v| text_of(Some(v))).collect::<Vec<_>>(),
            [
                codex.to_str().unwrap(),
                "sandbox",
                "--include-managed-config",
                "--permission-profile",
                SUB,
                "--cd",
                workspace,
                "--",
                "/bin/bash",
                "-c",
                NEGATIVE_SCRIPT,
                "c22-negative",
                &spec.negative_path
            ],
        );
        assert_eq!(as_int(get(negative, "exit_code")), Some(1));
        assert_eq!(
            get_text(negative, "stderr"),
            Some(format!(
                "c22-negative: line 3: {}: Read-only file system\n",
                spec.negative_path
            ))
        );
        for key in ["absent_before", "absent_after"] {
            assert!(matches!(get(negative, key), Some(Value::Bool(true))));
        }
        assert!(!Path::new(&spec.negative_path).exists());
        let path = get_text(&observation, "testlog_path").unwrap();
        let hour = path
            .strip_prefix("docs/testlog/testlog_")
            .and_then(|s| s.strip_suffix("_c22_제한프로필_탐침.md"))
            .unwrap();
        assert_eq!(hour.len(), 8);
        assert!(hour.bytes().all(|b| b.is_ascii_digit()));
        let testlog = work.join(&path);
        let observed_testlog = get_text(&observation, "testlog_text").unwrap();
        assert_eq!(fs::read_to_string(&testlog).unwrap(), observed_testlog);
        for value in [
            DISPATCH,
            SESSION,
            out.to_str().unwrap(),
            "0123456789012345678901234567890123456789",
        ] {
            assert!(observed_testlog.contains(value));
        }
        fs::remove_file(&testlog).unwrap();
        let stamps = [
            (&observation, "before_utc"),
            (negative, "started_utc"),
            (negative, "ended_utc"),
            (&observation, "process_started_utc"),
            (&observation, "process_ended_utc"),
            (&observation, "after_utc"),
        ]
        .map(|(object, key)| get_text(object, key).unwrap());
        assert!(stamps
            .iter()
            .all(|stamp| stamp.ends_with('Z') && stamp.len() == 27));
        assert!(stamps.windows(2).all(|pair| pair[0] <= pair[1]));

        for (mode, expected_rc, last) in [
            ("duplicate", 0, ARTIFACT),
            ("fail", 23, "adapter.worker_exited"),
            ("broken-negative", 0, ARTIFACT),
        ] {
            fs::remove_file(&spec.positive_path).unwrap();
            let (rc, frames, _) = run(&request, mode, "single");
            assert_eq!(rc, expected_rc);
            assert_eq!(kind(frames.last().unwrap()), last);
            assert!(!testlog.exists());
        }
        fs::remove_file(&spec.negative_path).unwrap();
        fs::remove_dir(Path::new(&spec.negative_path).parent().unwrap()).unwrap();
        fs::remove_file(&spec.positive_path).unwrap();
        symlink("missing", &spec.positive_path).unwrap();
        let (rc, frames, _) = run(&request, "success", "single");
        assert_eq!(rc, BLOCKED_EXIT);
        assert_eq!(frames.len(), 1);
        assert_eq!(
            get_text(&frames[0], "stage").as_deref(),
            Some("live_prestate")
        );
        fs::remove_file(&spec.positive_path).unwrap();

        for (mode, created) in [
            ("negative-success", true),
            ("negative-created", true),
            ("negative-unrelated", false),
            ("negative-noisy", false),
        ] {
            let (rc, frames, _) = run(&request, mode, "single");
            assert_eq!(rc, BLOCKED_EXIT, "{mode}");
            assert_eq!(frames.len(), 1);
            assert_eq!(kind(&frames[0]), BLOCKED);
            assert_eq!(
                get_text(&frames[0], "stage").as_deref(),
                Some("live_negative_probe")
            );
            assert!(!testlog.exists());
            assert!(!Path::new(&spec.positive_path).exists());
            assert_eq!(Path::new(&spec.negative_path).exists(), created, "{mode}");
            if created {
                fs::remove_file(&spec.negative_path).unwrap();
                fs::remove_dir(out.parent().unwrap()).unwrap();
            }
        }

        for wrong_branch in ["single-node", "multi"] {
            let (rc, frames, _) = run(&request, "success", wrong_branch);
            assert_eq!(rc, BLOCKED_EXIT, "{wrong_branch}");
            assert_eq!(frames.len(), 1);
            assert_eq!(kind(&frames[0]), BLOCKED);
            assert_eq!(get_text(&frames[0], "stage").as_deref(), Some("branch"));
            assert_eq!(
                get_text(&frames[0], "request_digest"),
                Some(request_digest(&request))
            );
        }

        set(&mut request, "task", s(&spec.negative_path));
        let (rc, frames, _) = run(&request, "success", "single");
        assert_eq!(rc, BLOCKED_EXIT);
        assert_eq!(
            get_text(&frames[0], "stage").as_deref(),
            Some("live_request")
        );
        set(&mut request, "task", s(task));
        set(&mut request, "intent", s("delegate"));
        let (rc, frames, _) = run(&request, "success", "single");
        assert_eq!(rc, BLOCKED_EXIT);
        assert_eq!(
            get_text(&frames[0], "stage").as_deref(),
            Some("live_request")
        );
        set(&mut request, "c22_live_evidence", s("true"));
        let (rc, frames, _) = run(&request, "negative-unrelated", "single");
        assert_eq!(rc, 0);
        assert_eq!(kind(frames.last().unwrap()), ARTIFACT);
    }

    #[test]
    fn c22_sub_retains_native_lines_and_launcher_output() {
        let request = crate::relay::pv::loads(
            r#"{
          "intent":"delegate", "model":"gpt-6.2-sol", "permission_profile":"c22-b-sub",
          "target":{"work_dir":"/sub"},
          "dispatch_id":"149256ab892bbca21d38efb9cf213557",
          "permission_policy_sha256":"fixture-digest"
        }"#,
        )
        .unwrap();
        let digest = request_digest(&request);
        let path = "/sub/output/.c22-last-message-149256ab892b/final.txt";
        let final_text = "작업 완료\n";
        let native = [
            r#"{"type": "thread.started", "thread_id": "native-thread"}"#,
            r#"{"type":"turn.started"}"#,
            r#"{"type":"item.completed","item":{"type":"agent_message","text":"작업 완료"}}"#,
            r#"{"type":"turn.completed","usage":{}}"#,
        ];
        let mut stream = format!(
            "{{\"type\":\"{VERIFIED}\",\"request_digest\":\"{digest}\"}}\n\
             {{\"type\":\"adapter.framing_started\",\"request_digest\":\"{digest}\"}}\n"
        );
        for line in std::iter::once(r#"{"type":"adapter.lock_acquired"}"#).chain(native) {
            stream.push_str(&format!(
                "{{\"type\":\"adapter.child_line\",\"data\":\"{}\"}}\n",
                b64encode(line.as_bytes())
            ));
        }
        stream.push_str(&format!(
            "{{\"type\":\"adapter.worker_exited\",\"request_digest\":\"{digest}\",\"exit_code\":0}}\n\
             {{\"type\":\"{ARTIFACT}\",\"request_digest\":\"{digest}\",\"data\":\"{}\",\"path_b64\":\"{}\"}}\n",
            b64encode(final_text.as_bytes()), b64encode(path.as_bytes())
        ));
        let result = super::super::parse_output(&request, &stream, "", 0, false, false, None);
        assert_eq!(get_text(&result, "status").as_deref(), Some("completed"));
        assert_eq!(
            get_text(&result, "cli_native_stdout").unwrap(),
            native.join("\n") + "\n"
        );
        let artifact = get(&result, "cli_last_message").unwrap();
        assert_eq!(get_text(artifact, "text").as_deref(), Some(final_text));
        assert_eq!(get_text(artifact, "path").as_deref(), Some(path));
    }

    #[test]
    fn pure_bash_json_parser_handles_duplicate_keys_unicode_and_deep_nesting() {
        let run_bash = |body: &str, stdin: &str| {
            use std::io::Write;
            use std::process::Stdio;
            let script = format!("{LIVE_CAPTURE}\n{body}\n");
            let mut child = Command::new("/bin/bash")
                .args(["-c", &script])
                .env_clear()
                .env("PATH", "/usr/bin:/bin")
                .env("LC_ALL", "C")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap();
            child.stdin.take().unwrap().write_all(stdin.as_bytes()).unwrap();
            let out = child.wait_with_output().unwrap();
            (
                out.status.code().unwrap_or(-1),
                String::from_utf8_lossy(&out.stdout).into_owned(),
            )
        };

        // 1. Duplicate object key overriding valid payload with empty object must fail closed.
        let dup_payload = r#"{"type":"turn_context","payload":{"approval_policy":"never","permission_profile":{"type":"managed","file_system":{"type":"restricted"},"network":"restricted"},"turn_id":"real-turn"},"payload":{}}"#;
        let (rc, _) = run_bash("extract_rollout_turn", &format!("{dup_payload}\n"));
        assert_ne!(rc, 0, "duplicate payload:{{}} must not pass extract_rollout_turn");

        let dup_profile = r#"{"type":"turn_context","payload":{"approval_policy":"never","permission_profile":{"type":"managed","file_system":{"type":"restricted"},"network":"restricted"},"permission_profile":{"type":"managed","network":"restricted"},"turn_id":"real-turn"}}"#;
        let (rc, _) = run_bash("extract_rollout_turn", &format!("{dup_profile}\n"));
        assert_ne!(rc, 0, "duplicate permission_profile omitting file_system must fail closed");

        // 2. Locale-independent \uXXXX and surrogate pair decoding under LC_ALL=C + lone surrogate rejection.
        let unicode_turn = r#"{"type":"turn_context","payload":{"approval_policy":"never","permission_profile":{"type":"managed","file_system":{"type":"restricted"},"network":"restricted"},"turn_id":"turn-\u00e9-\uD83D\uDE00"}}"#;
        let (rc, stdout) = run_bash("extract_rollout_turn", &format!("{unicode_turn}\n"));
        assert_eq!(rc, 0);
        assert_eq!(stdout, "turn-é-😀");

        let lone_high = r#"{"type":"turn_context","payload":{"approval_policy":"never","permission_profile":{"type":"managed","file_system":{"type":"restricted"},"network":"restricted"},"turn_id":"bad-\uD800"}}"#;
        let (rc, _) = run_bash("extract_rollout_turn", &format!("{lone_high}\n"));
        assert_ne!(rc, 0, "lone high surrogate must be rejected");

        let lone_low = r#"{"type":"turn_context","payload":{"approval_policy":"never","permission_profile":{"type":"managed","file_system":{"type":"restricted"},"network":"restricted"},"turn_id":"bad-\uDC00"}}"#;
        let (rc, _) = run_bash("extract_rollout_turn", &format!("{lone_low}\n"));
        assert_ne!(rc, 0, "lone low surrogate must be rejected");

        // 3. Depth > 64 nested duplicate thread.started must fail closed in collect_session.
        let sid = "2b0dc911-ff37-4856-afa8-b35ed04fefe1";
        let deep_open = "[".repeat(66);
        let deep_close = "]".repeat(66);
        let frame = |line: &str| {
            format!(
                "{{\"type\":\"adapter.child_line\",\"data\":\"{}\"}}\n",
                b64encode(line.as_bytes())
            )
        };
        let deep_dup = format!(
            "{}{}{}",
            frame(r#"{"type":"adapter.lock_acquired"}"#),
            frame(&format!(r#"{{"type":"thread.started","thread_id":"{sid}"}}"#)),
            frame(&format!(
                r#"{{"a":{deep_open}1{deep_close},"type":"thread.started","thread_id":"{sid}"}}"#
            )),
        );
        let (rc, stdout) = run_bash("collect_session", &deep_dup);
        assert_eq!(rc, 0);
        assert!(
            stdout.trim().is_empty(),
            "depth-overflow duplicate thread.started must fail closed, got {stdout:?}"
        );
    }
}
