//! The real docker session of `scripts/run_trial.py` (`run_trial()` after the dry-run/mock branch): stale-container teardown, the
//! measuring-trial gmu cap, the `docker run -d` command and its emit audit, the trial memory watchdog side process, the health
//! poll with the container-liveness check, the functional smoke, the log capture into the simlog, the log parse and the
//! always-run teardown (container, watchdog, page cache).
//!
//! Two neighbours are reached through their Rust owners' launchers (the session never launches an interpreter): the
//! serving-budget declaration (`terraforming_node/scripts/node_blackbox/blackbox_session.sh` — declare / skip / clear, with the
//! node directory from `node_identity.sh --resolve`, as `_budget_*` of the original) and, for the real-trial command line only,
//! the grounding backstop of an active campaign (`terraforming_node/scripts/campaign_init.sh --grounding-check`, status 4 on
//! refusal). An undeclarable budget is a warned, recorded `budget-skip` (the original's policy); `--no-budget` is the explicit
//! unprotected entry (a stderr line: with no node directory there is nowhere to record it, as in the original).
//! Progress lines go to stderr live, as in the original.

use crate::error::{Error, ErrorKind};
use crate::functional_smoke::{smoke_model, Plain, SmokeInputs};
use crate::model_dyn::json_float;
use crate::model_files::{ModelJson, ModelObject, ModelValue};
use crate::run_trial::{
    audit_fields, container_state, docker_cmd_for, host_floor_gmu_cap, poll_health, require_image,
    DockerOptions, CONTAINER_MODELS, DEFAULT_PORT, DEFAULT_TIMEOUT, HEALTH_POLL_INTERVAL,
    HOST_FLOOR_HEADROOM_MIB, PROVENANCE_MEASURED,
};
use agent_runtime_support::repr_text::exact::float_repr;
use agent_runtime_support::serde_json::{Map, Value};
use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

pub const BUDGET_OVERHEAD_ENV: &str = "TRIAL_BUDGET_OVERHEAD_MIB";

/// The options of the session (`opts` of the original; absent = `None`).
#[derive(Clone, Debug, Default)]
pub struct SessionOpts {
    pub image: Option<OsString>,
    pub timeout: Option<f64>,
    pub port: Option<i64>,
    pub smoke_timeout: Option<f64>,
    pub served_model_name: Option<String>,
    pub container_name: Option<OsString>,
    pub nas_mount: Option<OsString>,
    pub tiktoken_host_path: Option<OsString>,
    pub nas_container_root: Option<OsString>,
    pub jit_cache_root: Option<OsString>,
    pub max_jobs: Option<i64>,
    pub manifest: Option<PathBuf>,
    pub budget_node_dir: Option<PathBuf>,
    pub model_host_path: Option<PathBuf>,
    pub tp: Option<i64>,
    pub overhead_mib: Option<i64>,
    pub checkpoint_bytes: Option<i64>,
    pub unified_memory: Option<bool>,
    pub memwatch_thresh_mib: Option<i64>,
    pub no_budget: bool,
}

/// What stops a session before docker is touched (`status` is the process status).
#[derive(Debug)]
pub enum SessionError {
    /// A dependency without a Rust owner or a declaration refusal: status and the stderr text.
    Stop {
        status: i32,
        text: String,
    },
    Error(Error),
}

impl From<Error> for SessionError {
    fn from(f: Error) -> SessionError {
        SessionError::Error(f)
    }
}

fn err(line: &str) {
    let _ = std::io::stderr().write_all(line.as_bytes());
}

/// `_repo_root()`: the checkout that owns this program. The program path (the launcher's absolute `arg0`, else the executable)
/// is canonicalized — a `.claude/skills` discovery link or a `scripts/..` hop then leaves no trace — and the root is the first
/// ancestor holding `skills/vllm-recipe-explorer`, the owning skill. The old fixed count ("eight components up") was the
/// `.claude/skills/<skill>` layout; with the canonical `skills/<skill>` layout it named the checkout's parent, so the memory
/// watchdog and the budget declaration resolved nothing and the trial started unprotected (camp-26123121 · 2026-12-31).
pub fn repo_root() -> PathBuf {
    let program = std::env::args_os()
        .next()
        .map(PathBuf::from)
        .filter(|p| p.file_name().is_some_and(|n| n == "run_trial") && p.is_absolute())
        .or_else(|| std::env::current_exe().ok());
    program
        .and_then(|p| std::fs::canonicalize(p).ok())
        .and_then(|p| owning_root(&p))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// The first ancestor of `program` that holds the owning skill directory.
pub fn owning_root(program: &Path) -> Option<PathBuf> {
    program
        .ancestors()
        .skip(1)
        .find(|dir| dir.join("skills/vllm-recipe-explorer").is_dir())
        .map(Path::to_path_buf)
}

/// `_node_tool_path(plane, name)`: owner canonical location first, then the rendered sub runtime delivery.
pub fn node_tool_path(root: &Path, plane: &str, name: &str) -> Option<PathBuf> {
    let owner = root
        .join("skills/terraforming_node/scripts")
        .join(plane);
    let runtime = root.join("runtime").join(plane);
    [owner.join(name), runtime.join(name)]
        .into_iter()
        .find(|p| p.is_file())
}

fn read_meminfo_mib(key: &str) -> Option<i64> {
    let text = std::fs::read_to_string("/proc/meminfo").ok()?;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix(&format!("{}:", key)) {
            return rest
                .split_whitespace()
                .next()?
                .parse::<i64>()
                .ok()
                .map(|kib| kib / 1024);
        }
    }
    None
}

/// `require_overhead_mib(opts)`: the declared overhead only (option, then env); absence is fail-loud.
pub fn require_overhead_mib(overhead_opt: Option<i64>, env: Option<&str>) -> Result<i64, String> {
    let sources: [(Option<String>, String); 2] = [
        (
            overhead_opt.map(|v| v.to_string()),
            "config candidate `overhead_mib`".to_string(),
        ),
        (
            env.map(str::to_string),
            format!("env {}", BUDGET_OVERHEAD_ENV),
        ),
    ];
    for (value, wher) in sources {
        let Some(value) = value.filter(|v| !v.is_empty()) else {
            continue;
        };
        let mib: i64 = value.trim().parse().map_err(|_| {
            format!(
                "[trial] FAIL: overhead 선언이 정수가 아니다({} = {:?})",
                wher, value
            )
        })?;
        if mib <= 0 {
            return Err(format!(
                "[trial] FAIL: overhead 선언이 양수가 아니다({} = {:?})",
                wher, value
            ));
        }
        return Ok(mib);
    }
    Err(format!(
        "[trial] FAIL: 예산 overhead 가 선언되지 않았다 — 기본값을 쓰지 않는다(2026-09-05 · G-B1).\n  → 왜: overhead 를 낮게 잡으면 선언 바닥이 높아져 워치독 arm 상한이 정상 서빙 위로 올라간다.\n     옛 기본값 12288 MiB 는 gpt-oss-120b/GB10 실측(17,971)보다 5,683 작았고 정상 로드를 죽였다.\n  → 어떻게: 후보 config 에 `overhead_mib: <n>` 을 적거나 {}=<n> 으로 넘겨라.\n     모르면 재라: 로드 완료 후 (MemTotal − MemAvailable) − weights − kv.",
        BUDGET_OVERHEAD_ENV
    ))
}

fn docker_logs(name: &str) -> String {
    match Command::new("docker")
        .args(["logs", name])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
    {
        Ok(out) => {
            // stdout+stderr merged; the original interleaves through one pipe, here the two are appended (vLLM logs to stderr).
            let mut bytes = out.stdout;
            bytes.extend_from_slice(&out.stderr);
            String::from_utf8_lossy(&bytes).into_owned()
        }
        Err(_) => String::new(),
    }
}

fn docker_teardown(name: &str) {
    let _ = Command::new("docker")
        .args(["rm", "-f", name])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

fn start_memwatch(
    root: &Path,
    container: &str,
    simlog_dir: &Path,
    trial: i64,
    thresh_mib: i64,
) -> Option<Child> {
    let Some(script) = node_tool_path(root, "host_safety", "mem_watchdog.sh") else {
        err("[run_trial] ⚠ host-safety mem_watchdog asset 부재 — 협역 워치독 생략(상시 systemd 층만)\n");
        return None;
    };
    let log_path = simlog_dir.join(format!("trial{:02}_memwatch.log", trial));
    let file = std::fs::File::create(&log_path).ok()?;
    let file2 = file.try_clone().ok()?;
    match Command::new("bash")
        .arg(&script)
        .arg(container)
        .arg(thresh_mib.to_string())
        .arg("2")
        .stdout(Stdio::from(file))
        .stderr(Stdio::from(file2))
        .spawn()
    {
        Ok(child) => Some(child),
        Err(e) => {
            err(&format!(
                "[run_trial] ⚠ 협역 워치독 기동 실패({}) — 상시 systemd 층만\n",
                e
            ));
            None
        }
    }
}

/// PID-based stop (never `pkill -f`).
fn stop_memwatch(child: Option<Child>) {
    let Some(mut child) = child else { return };
    let _ = Command::new("kill")
        .arg("-TERM")
        .arg(child.id().to_string())
        .status();
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => return,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return;
            }
        }
    }
}

fn drop_caches_best_effort() {
    let helper = "/usr/local/sbin/vllm-drop-caches";
    if !Path::new(helper).exists() {
        return;
    }
    let _ = Command::new("sudo")
        .args(["-n", helper])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

fn error_excerpt(text: &str) -> Value {
    // The last 2000 code points; an empty text is the empty string (the original returns "").
    let chars: Vec<char> = text.chars().collect();
    let start = chars.len().saturating_sub(2000);
    Value::String(chars[start..].iter().collect())
}

/// The campaign writer's launcher (its Rust `campaign_init` owns `--grounding-check`).
pub const CAMPAIGN_WRITER_REL: &str = "skills/terraforming_node/scripts/campaign_init.sh";

/// The grounding entry backstop of `run_trial.py main()` (policy:LIBRARY_GROUNDING_FAIL_CLOSED C2): the campaign writer's
/// `--grounding-check` runs with this process's streams; a non-zero status stops the trial with status 4 before any docker
/// action. A missing writer is reported (silent omission ✗) and does not stop, as in the original. Only the real-trial command
/// line calls this (the original's backstop sat in `main()`, not in `run_trial()` that `recipe.py simulate` calls).
pub fn pre_session_gates(root: &Path, _opts: &SessionOpts) -> Result<(), SessionError> {
    let writer = root.join(CAMPAIGN_WRITER_REL);
    if !writer.is_file() {
        err(&format!(
            "[run_trial] ⚠ campaigns writer 부재({}) — 그라운딩 백스톱이 돌지 않았다(침묵 누락 ✗).\n",
            writer.display()
        ));
        return Ok(());
    }
    let status = Command::new("bash")
        .arg(&writer)
        .arg("--grounding-check")
        .status();
    if !matches!(status, Ok(s) if s.success()) {
        return Err(SessionError::Stop {
            status: 4,
            text: format!(
                "[run_trial] STOP: 그라운딩 기록 없이 트라이얼에 진입하지 않는다(policy:LIBRARY_GROUNDING_FAIL_CLOSED C2).\n  → bash {} --ground --utc <UTC> 로 사서에게 먼저 물어라.\n  → 사서가 못 찾으면 그 사실이 기록에 남고 그대로 통과한다(공백은 차단이 아니다).\n",
                writer.display()
            ),
        });
    }
    Ok(())
}

// ── serving budget declaration (blackbox plane · `_budget_*` of the original) ─────────────────────────────────────────────

/// The blackbox session sidecar's launcher (Rust `blackbox_session`, same command line as `blackbox_session.py`).
pub const BLACKBOX_SESSION: &str = "blackbox_session.sh";
const BUDGET_CALL_SECONDS: u64 = 60;

/// `time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())` of `seconds` since the epoch (civil-from-days, proleptic Gregorian).
pub fn utc_iso(seconds: i64) -> String {
    let days = seconds.div_euclid(86_400);
    let rem = seconds.rem_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
        year,
        month,
        day,
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

fn now_iso() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    utc_iso(secs)
}

/// A bounded child: `(status, stdout, stderr)`, or the reason it did not complete (`Type: message`, as the original's `%s: %s`).
fn bounded(cmd: &mut Command, seconds: u64) -> Result<(Option<i32>, Vec<u8>, Vec<u8>), String> {
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("OSError: {}", e))?;
    let (mut out, mut er) = (child.stdout.take(), child.stderr.take());
    let reader = std::thread::spawn(move || {
        use std::io::Read;
        let mut buf = Vec::new();
        if let Some(o) = out.as_mut() {
            let _ = o.read_to_end(&mut buf);
        }
        buf
    });
    let ereader = std::thread::spawn(move || {
        use std::io::Read;
        let mut buf = Vec::new();
        if let Some(e) = er.as_mut() {
            let _ = e.read_to_end(&mut buf);
        }
        buf
    });
    let deadline = Instant::now() + Duration::from_secs(seconds);
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!(
                    "TimeoutExpired: Command timed out after {} seconds",
                    seconds
                ));
            }
            Err(e) => return Err(format!("OSError: {}", e)),
        }
    };
    Ok((
        status.code(),
        reader.join().unwrap_or_default(),
        ereader.join().unwrap_or_default(),
    ))
}

fn blackbox_session_path(root: &Path) -> PathBuf {
    // the blackbox placements (role_contract::repo_input · plan_26120905 X5); absent from both = the owner path, run fail-loud
    role_contract::repo_input::node_blackbox_file(root, BLACKBOX_SESSION)
        .unwrap_or_else(|| role_contract::repo_input::NODE_BLACKBOX_SOURCE.at(root).join(BLACKBOX_SESSION))
}

/// `_budget_session(node_dir, *args)`: one sidecar subcommand → `(succeeded, output stripped)`. The original merged stderr into
/// stdout through one pipe; here stdout and then stderr are joined (the text is only quoted in a progress line).
fn budget_session(root: &Path, node_dir: &Path, args: &[String]) -> (bool, String) {
    let mut cmd = Command::new("bash");
    cmd.arg(blackbox_session_path(root))
        .arg("--node-dir")
        .arg(node_dir)
        .args(args);
    match bounded(&mut cmd, BUDGET_CALL_SECONDS) {
        Ok((code, mut out, er)) => {
            out.extend_from_slice(&er);
            (
                code == Some(0),
                String::from_utf8_lossy(&out).trim().to_string(),
            )
        }
        Err(reason) => (false, reason),
    }
}

/// `budget_ttl_floor_s()`: the TTL floor asked from its single owner; an unreadable answer stops (no number is re-typed here).
fn budget_ttl_floor_s(root: &Path) -> Result<i64, SessionError> {
    let mut cmd = Command::new("bash");
    cmd.arg(blackbox_session_path(root)).args([
        "--node-dir",
        ".",
        "budget-defaults",
        "--field",
        "ttl_s",
    ]);
    let (code, out, er) =
        bounded(&mut cmd, BUDGET_CALL_SECONDS).unwrap_or((None, Vec::new(), Vec::new()));
    let text = String::from_utf8_lossy(&out).trim().to_string();
    if code != Some(0) || text.is_empty() || !text.chars().all(|c| c.is_ascii_digit()) {
        let stderr: String = String::from_utf8_lossy(&er)
            .trim()
            .chars()
            .take(200)
            .collect();
        return Err(SessionError::Stop {
            status: 1,
            text: format!(
                "[trial] FAIL: 예산 TTL 기본값을 blackbox_session 에서 읽지 못했다 — 여기에 숫자를 다시 적지 않는다(rc={} {})\n",
                code.map_or("None".to_string(), |c| c.to_string()),
                stderr
            ),
        });
    }
    text.parse::<i64>().map_err(|_| SessionError::Stop {
        status: 1,
        text: "[trial] FAIL: 예산 TTL 기본값이 범위를 넘는다\n".to_string(),
    })
}

/// `_budget_node_dir(opts)`: explicit > the node-identity resolver (`node_identity.sh --resolve`) > `None` (logged).
fn budget_node_dir(root: &Path, opts: &SessionOpts) -> Option<PathBuf> {
    if let Some(explicit) = opts
        .budget_node_dir
        .as_ref()
        .filter(|path| !path.as_os_str().is_empty())
        .cloned()
    {
        return Some(explicit);
    }
    let Some(resolver) = role_contract::repo_input::node_blackbox_file(root, "node_identity.sh") else {
        err(&format!(
            "[budget] node_id 해소기 부재 — {}(정본) · {}(서브 배달분) 어디에도 없다. 선언을 생략한다(추측하지 않는다).\n",
            role_contract::repo_input::NODE_BLACKBOX_SOURCE.at(root).join("node_identity.sh").display(),
            role_contract::repo_input::NODE_BLACKBOX_SUB
        ));
        return None;
    };
    let mut cmd = Command::new("bash");
    cmd.arg(&resolver).arg("--resolve").arg("--repo").arg(root);
    let (code, out, er) = match bounded(&mut cmd, BUDGET_CALL_SECONDS) {
        Ok(r) => r,
        Err(reason) => {
            err(&format!(
                "[budget] node_id 해소기 실행 실패({}) — 선언을 생략한다.\n",
                reason
            ));
            return None;
        }
    };
    if code != Some(0) {
        // the resolver's fail-loud reason goes up as it is (swallowing it would be a silent fallback)
        let _ = std::io::stderr().write_all(&er);
        err(&format!(
            "[budget] node_id 미해소(rc={}) — 선언을 생략한다.\n",
            code.unwrap_or(-1)
        ));
        return None;
    }
    let node_id = String::from_utf8_lossy(&out).trim().to_string();
    // the resolver enforces the scheme already; it becomes a path component, so the consumer checks again
    let mut chars = node_id.chars();
    let scheme_ok = node_id.len() <= 32
        && chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if !scheme_ok {
        err(&format!(
            "[budget] 해소기가 낸 node_id 가 스킴 위반이다({:?}) — 선언을 생략한다.\n",
            node_id
        ));
        return None;
    }
    Some(root.join("docs/logs").join(node_id))
}

/// The declaration inputs (`_budget_inputs`), all MiB.
#[derive(Clone, Debug, PartialEq)]
pub struct BudgetInputs {
    pub mem_total_mib: i64,
    pub weights_mib: i64,
    pub kv_mib: i64,
    pub overhead_mib: i64,
}

const MIB: i64 = 1024 * 1024;

fn ceil_div(a: i64, b: i64) -> i64 {
    -((-a).div_euclid(b))
}

/// `_budget_inputs(candidate, opts)` over the facts it reads (`mem_total_mib` = `/proc/meminfo` MemTotal ÷ 1024): `Ok(Ok(inputs))`,
/// `Ok(Err(skip reason))`, or the overhead declaration's fail-loud stop.
pub fn budget_inputs(
    kv_bytes: Option<i64>,
    mem_total_mib: Option<i64>,
    checkpoint_bytes: Option<i64>,
    tp: Option<i64>,
    overhead: Result<i64, String>,
) -> Result<Result<BudgetInputs, &'static str>, SessionError> {
    let Some(kv) = kv_bytes.filter(|k| *k != 0) else {
        return Ok(Err("kv_clamp_absent"));
    };
    let Some(mem_total_mib) = mem_total_mib else {
        return Ok(Err("mem_total_unavailable"));
    };
    let Some(ckpt) = checkpoint_bytes.filter(|c| *c > 0) else {
        return Ok(Err("checkpoint_size_unavailable"));
    };
    let overhead_mib = overhead.map_err(|m| SessionError::Stop {
        status: 1,
        text: format!("{}\n", m),
    })?;
    let tp = resolved_tp(tp)?;
    Ok(Ok(BudgetInputs {
        mem_total_mib,
        // `-(-int(ckpt) // tp // M)`: ceil(ceil(ckpt ÷ tp) ÷ MiB) (ceil-div, the RAM gate's axis)
        weights_mib: ceil_div(ceil_div(ckpt, tp), MIB),
        kv_mib: ceil_div(kv, MIB),
        overhead_mib,
    }))
}

/// The checkpoint size the declaration uses: the caller's value, else the host model path's checkpoint files (`None` = the skip
/// reason `checkpoint_size_unavailable` / `model_host_path_absent`).
fn checkpoint_bytes(opts: &SessionOpts) -> Result<Option<i64>, &'static str> {
    if let Some(c) = opts.checkpoint_bytes.filter(|c| *c != 0) {
        return Ok(Some(c));
    }
    let Some(host) = opts.model_host_path.as_deref().filter(|path| path.is_dir()) else {
        return Err("model_host_path_absent");
    };
    match crate::memory::checkpoint_at(host, &mut Vec::new()) {
        Ok(bytes) => Ok(bytes.and_then(|n| i64::try_from(n).ok())),
        Err(_) => Err("checkpoint_size_unavailable"),
    }
}

/// `_budget_skip(node_dir, reason, label)`: an unprotected entry is recorded, never silent.
fn budget_skip(root: &Path, node_dir: Option<&Path>, reason: &str, label: &str) {
    err(&format!(
        "[trial] ⚠ 예산 선언 생략(무보호 진입): {}\n",
        reason
    ));
    if let Some(dir) = node_dir {
        let _ = budget_session(
            root,
            dir,
            &[
                "budget-skip".into(),
                "--reason".into(),
                reason.into(),
                "--label".into(),
                label.into(),
                "--now".into(),
                now_iso(),
            ],
        );
    }
}

/// A standing node declaration: where, from what inputs, for how long.
#[derive(Clone, Debug, PartialEq)]
pub struct Declared {
    pub node_dir: PathBuf,
    pub inputs: BudgetInputs,
    pub ttl_s: i64,
}

/// The declaration step of `run_trial()` (after the narrow watchdog starts, before the load): `Ok(Some(declared))` when a
/// declaration stands and must be cleared after teardown.
fn budget_declare_step(
    root: &Path,
    opts: &SessionOpts,
    candidate: ModelObject<'_>,
    label: &str,
    timeout: f64,
) -> Result<Option<Declared>, SessionError> {
    if opts.no_budget {
        budget_skip(root, None, "no_budget_flag", label);
        return Ok(None);
    }
    let Some(node_dir) = budget_node_dir(root, opts) else {
        // without a node directory there is nowhere to record the event — stderr only, honestly
        budget_skip(root, None, "node_dir_unresolved", label);
        return Ok(None);
    };
    let kv_bytes = candidate
        .get("kv_cache_memory_bytes")
        .filter(|kv| kv.is_truthy())
        .and_then(|kv| kv.float().ok())
        .map(|bytes| bytes as i64);
    let inputs = if kv_bytes.is_none() {
        Ok(Err("kv_clamp_absent"))
    } else {
        match read_meminfo_mib("MemTotal") {
            None => Ok(Err("mem_total_unavailable")),
            Some(total) => match checkpoint_bytes(opts) {
                Err(reason) => Ok(Err(reason)),
                Ok(ckpt) => budget_inputs(
                    kv_bytes,
                    Some(total),
                    ckpt,
                    opts.tp,
                    require_overhead_mib(
                        opts.overhead_mib,
                        std::env::var(BUDGET_OVERHEAD_ENV).ok().as_deref(),
                    ),
                ),
            },
        }
    }?;
    let inputs = match inputs {
        Ok(i) => i,
        Err(reason) => {
            budget_skip(root, Some(&node_dir), reason, label);
            return Ok(None);
        }
    };
    let ttl_s = budget_ttl_floor_s(root)?.max(timeout as i64 * 3);
    let (ok, out) = budget_session(
        root,
        &node_dir,
        &[
            "declare-budget".into(),
            "--mem-total-mib".into(),
            inputs.mem_total_mib.to_string(),
            "--weights-mib".into(),
            inputs.weights_mib.to_string(),
            "--kv-mib".into(),
            inputs.kv_mib.to_string(),
            "--overhead-mib".into(),
            inputs.overhead_mib.to_string(),
            "--ttl-s".into(),
            ttl_s.to_string(),
            "--expected-load-s".into(),
            (timeout as i64).to_string(),
            "--label".into(),
            label.into(),
            "--now".into(),
            now_iso(),
        ],
    );
    err(&format!(
        "[trial] 예산 선언: {}\n",
        if out.is_empty() {
            if ok {
                "ok"
            } else {
                "실패"
            }
        } else {
            &out
        }
    ));
    if !ok {
        budget_skip(root, Some(&node_dir), "declare_failed", label);
        return Ok(None);
    }
    Ok(Some(Declared {
        node_dir,
        inputs,
        ttl_s,
    }))
}

/// The share label of a trial: the budget label reduced to the share charset (`[A-Za-z0-9._-]`, ≤ 64).
pub fn share_label(budget_label: &str) -> String {
    budget_label
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || "._-".contains(c) { c } else { '_' })
        .take(64)
        .collect()
}

/// The `share declare` argument vector of a trial (plan_26120919 B2): the model's share on this node — weights from the
/// checkpoint formula, KV = the candidate's clamp, host side and its source from the single owner (`share defaults`).
#[allow(clippy::too_many_arguments)]
pub fn share_declare_args(
    label: &str,
    container: &str,
    port: i64,
    inputs: &BudgetInputs,
    host_side: (&str, &str),
    manifest: &Path,
    ttl_s: i64,
    now: &str,
) -> Vec<OsString> {
    let mut a: Vec<OsString> = [
        "share",
        "declare",
        "--label",
        label,
        "--container",
        container,
        "--weights-mib",
        &inputs.weights_mib.to_string(),
        "--weights-source",
        "formula:checkpoint_bytes/tp",
        "--kv-mib",
        &inputs.kv_mib.to_string(),
        "--host-side-mib",
        host_side.0,
        "--host-side-source",
        host_side.1,
        "--mem-total-mib",
        &inputs.mem_total_mib.to_string(),
        "--ttl-s",
        &ttl_s.to_string(),
        "--port",
        &port.to_string(),
        "--now",
        now,
        "--manifest",
    ]
    .iter()
    .map(OsString::from)
    .collect();
    a.push(manifest.as_os_str().to_owned());
    a
}

fn share_default(root: &Path, field: &str) -> Option<String> {
    let mut cmd = Command::new("bash");
    cmd.arg(blackbox_session_path(root))
        .args(["share", "defaults", "--field", field]);
    let (code, out, _) = bounded(&mut cmd, BUDGET_CALL_SECONDS).ok()?;
    let text = String::from_utf8_lossy(&out).trim().to_string();
    (code == Some(0) && !text.is_empty()).then_some(text)
}

/// The share step (right after the node declaration, before the load). `Ok(Some(label))` = a share stands and is cleared
/// after teardown; `Ok(None)` = no share (no declaration, or no manifest to read the node floor from — recorded loudly:
/// a trip then stays unresolved and kills every serving, the safe direction). A refused share (the split does not hold
/// with the co-resident models: `vram_infeasible`) stops the trial before the load.
fn share_declare_step(
    root: &Path,
    opts: &SessionOpts,
    declared: Option<&Declared>,
    label: &str,
    container: &str,
    port: i64,
) -> Result<Option<String>, SessionError> {
    let Some(d) = declared else {
        return Ok(None);
    };
    let Some(manifest) = opts.manifest.as_deref() else {
        err("[trial] ⚠ 모델 몫 선언 생략: --manifest 가 없어 노드 바닥을 읽을 수 없다 — 트립 귀속은 unresolved(전부 사살)로 남는다.\n");
        return Ok(None);
    };
    let (Some(hs), Some(hs_src)) = (
        share_default(root, "host_side_mib"),
        share_default(root, "host_side_source"),
    ) else {
        return Err(SessionError::Stop {
            status: 1,
            text: "[trial] FAIL: host_side 선언값을 blackbox_session(share defaults)에서 읽지 못했다 — 숫자를 여기 다시 적지 않는다\n".into(),
        });
    };
    let label = share_label(label);
    let args = share_declare_args(&label, container, port, &d.inputs, (&hs, &hs_src), manifest, d.ttl_s, &now_iso());
    let mut cmd = Command::new("bash");
    cmd.arg(blackbox_session_path(root)).args(&args[..2]).arg("--node-dir").arg(&d.node_dir).args(&args[2..]);
    let (ok, out) = match bounded(&mut cmd, BUDGET_CALL_SECONDS) {
        Ok((code, mut o, e)) => {
            o.extend_from_slice(&e);
            (code == Some(0), String::from_utf8_lossy(&o).trim().to_string())
        }
        Err(reason) => (false, reason),
    };
    err(&format!("[trial] 모델 몫 선언: {}\n", if out.is_empty() { if ok { "ok" } else { "실패" } } else { &out }));
    if !ok {
        return Err(SessionError::Stop {
            status: 1,
            text: format!("[trial] STOP: 모델 몫이 서지 않았다(vram_infeasible 또는 선언 거부) — 로드는 시작하지 않았다(분할 재선언은 사람): {out}\n"),
        });
    }
    Ok(Some(label))
}

/// `share release` after teardown (plan_26120919 B3, idempotent): the trial's share goes, and the node declaration goes
/// only when no co-resident model's share remains — a trial must not unprotect the models still serving on the node.
fn share_release(root: &Path, node_dir: &Path, label: &str) {
    let mut cmd = Command::new("bash");
    cmd.arg(blackbox_session_path(root)).args(["share", "release", "--node-dir"]).arg(node_dir).args([
        "--label",
        label,
        "--now",
        &now_iso(),
    ]);
    let (ok, out) = match bounded(&mut cmd, BUDGET_CALL_SECONDS) {
        Ok((code, mut o, e)) => {
            o.extend_from_slice(&e);
            (code == Some(0), String::from_utf8_lossy(&o).trim().to_string())
        }
        Err(reason) => (false, reason),
    };
    err(&format!("[trial] 몫·예산 회수: {}\n", if out.is_empty() { if ok { "ok" } else { "실패" } } else { &out }));
}

/// `run_trial(...)` for the real docker path. `candidate` is the loaded candidate; the result is the measured record.
pub fn run_session(
    candidate: Value,
    simlog_dir: &Path,
    trial_number: i64,
    opts: &SessionOpts,
) -> Result<Map<String, Value>, SessionError> {
    let trial = match run_session_with_candidate(
        ModelJson::Native(candidate),
        simlog_dir,
        trial_number,
        opts,
    )? {
        ModelJson::Native(trial) => trial,
        ModelJson::Wire(trial) => trial
            .project_checked()
            .map_err(|error| Error::new(ErrorKind::Value, error.to_string()))?,
    };
    let Value::Object(trial) = trial else {
        unreachable!("session returns a trial record")
    };
    Ok(trial)
}

pub(crate) fn run_session_with_candidate(
    mut candidate: ModelJson,
    simlog_dir: &Path,
    trial_number: i64,
    opts: &SessionOpts,
) -> Result<ModelJson, SessionError> {
    let root = repo_root();
    // plan_26111708 B L1: no default image — a missing one stops the session before docker is touched.
    let image = require_image(opts.image.as_deref()).map_err(|text| SessionError::Stop {
        status: 2,
        text: format!("[trial] 중단: {}\n", text),
    })?;
    let timeout = opts.timeout.unwrap_or(DEFAULT_TIMEOUT);
    let port = opts.port.unwrap_or(DEFAULT_PORT);
    let smoke_timeout = opts.smoke_timeout.unwrap_or(60.0);
    let container_name = opts
        .container_name
        .clone()
        .filter(|c| !c.is_empty())
        .unwrap_or_else(|| format!("vllm_trial{:02}", trial_number).into());
    let container = container_name.to_str().unwrap_or_default();
    let log_path = crate::model_files::join(simlog_dir, format!("trial{trial_number:02}_vllm.log"));

    // served_model_name: opts → candidate.served_model_name → model_id → model_path_container → model_path → /app/models.
    let served_model_name =
        if let Some(name) = opts.served_model_name.as_ref().filter(|s| !s.is_empty()) {
            match candidate {
                ModelJson::Native(_) => ModelJson::Native(Value::String(name.clone())),
                ModelJson::Wire(_) => ModelJson::Wire(crate::operation_record::string(name)),
            }
        } else {
            let fields = candidate.value().mapping("get")?;
            let name = [
                "served_model_name",
                "model_id",
                "model_path_container",
                "model_path",
            ]
            .into_iter()
            .filter_map(|key| fields.get(key))
            .find(|value| value.is_truthy());
            match name {
                Some(value) => value.to_owned(),
                None => ModelJson::Native(Value::from(CONTAINER_MODELS)),
            }
        };

    docker_teardown(container);

    // Node facts come from the manifest, the single owner (plan_26120817 D12): no `/mnt/models` or 10240 default here.
    let manifest_nas;
    let nas_mount = match opts.nas_mount.as_deref().filter(|mount| !mount.is_empty()) {
        Some(mount) => mount,
        None => {
            manifest_nas = OsString::from(manifest_nas_model_path(opts)?);
            manifest_nas.as_os_str()
        }
    };
    let memwatch_thresh = match opts.memwatch_thresh_mib {
        Some(floor) => floor,
        None => manifest_mem_floor_mib(opts)?,
    };

    let mut gmu_cap_info = Value::Null;
    let fields = candidate.value().mapping("get")?;
    let requested_gmu = fields.field("gpu_memory_utilization");
    if fields.field("kv_cache_memory_bytes").is_null() && opts.unified_memory == Some(true) {
        let tp = resolved_tp(opts.tp)?;
        let weights = opts.checkpoint_bytes.map(|ck| -(-ck / tp / (1024 * 1024)));
        let requested = if requested_gmu.is_null() {
            None
        } else {
            Some(requested_gmu.float()?)
        };
        let overhead = require_overhead_mib(
            opts.overhead_mib,
            std::env::var(BUDGET_OVERHEAD_ENV).ok().as_deref(),
        )
        .map_err(|m| SessionError::Stop {
            status: 1,
            text: format!("{}\n", m),
        })?;
        let info = host_floor_gmu_cap(
            requested,
            read_meminfo_mib("MemTotal"),
            read_meminfo_mib("MemAvailable"),
            memwatch_thresh,
            weights,
            Some(overhead),
        );
        let show = |v: Option<i64>| v.map_or("None".to_string(), |x| x.to_string());
        if info.applied {
            err(&format!(
                "[trial] gmu 캡 적용: {} → {} (호스트 바닥 {}MiB + 여유 {}MiB 준수, MemAvailable={}MiB/MemTotal={}MiB). 측정 트라이얼의 구조적 사살 회피 — 바닥을 낮춘 것이 아니라 요구를 깎았다.\n",
                float_repr(info.requested.unwrap_or(0.0)),
                float_repr(info.gmu.unwrap_or(0.0)),
                memwatch_thresh,
                HOST_FLOOR_HEADROOM_MIB,
                show(info.mem_available_mib),
                show(info.mem_total_mib),
            ));
            candidate.set_field(
                "gpu_memory_utilization",
                json_float(info.gmu.unwrap_or(0.0))?,
            );
        } else {
            err(&format!(
                "[trial] gmu 캡 미적용({}) — 요청값 {} 그대로 진입. 침묵 금지: 이 사유가 trial 산출물 gmu_cap.reason 에 남는다.\n",
                info.reason,
                info.requested.map_or_else(|| "None".to_owned(), float_repr),
            ));
        }
        gmu_cap_info = info.to_value()?;
    }

    let fields = candidate.value().mapping("get")?;
    let docker_cmd = docker_cmd_for(
        fields,
        &DockerOptions {
            image,
            container_name: &container_name,
            port,
            nas_mount,
            tiktoken_host_path: opts.tiktoken_host_path.as_deref(),
            jit_cache_root: opts.jit_cache_root.as_deref(),
            max_jobs: Some(opts.max_jobs.unwrap_or(4)),
            nas_container_root: opts.nas_container_root.as_deref(),
        },
    )?;
    audit_fields(fields, &docker_cmd)?;
    let command = docker_cmd;

    let watchdog = start_memwatch(
        &root,
        container,
        // Keep the watchdog log with the other trial evidence.
        simlog_dir,
        trial_number,
        memwatch_thresh,
    );

    // Serving budget declaration — right after the narrow watchdog, before the load (declare → honored → up, as the multi smoke).
    let served_text = served_model_name.value().display_text();
    let budget_label = format!(
        "trial{:02}-{}",
        trial_number,
        served_text.rsplit('/').next().unwrap_or("")
    );
    let budget = match budget_declare_step(&root, opts, fields, &budget_label, timeout) {
        Ok(b) => b,
        Err(stop) => {
            // the declaration's fail-loud stop happens before the load; the watchdog started above does not outlive it
            stop_memwatch(watchdog);
            return Err(stop);
        }
    };
    // The model's share (plan_26120919 B2) — after the node declaration, before the load; cleared after teardown.
    let share = match share_declare_step(&root, opts, budget.as_ref(), &budget_label, container, port) {
        Ok(s) => s,
        Err(stop) => {
            stop_memwatch(watchdog);
            if let Some(d) = &budget {
                share_release(&root, &d.node_dir, &share_label(&budget_label));
            }
            return Err(stop);
        }
    };
    let outcome = session_body(
        candidate.value(),
        &command,
        container,
        port,
        timeout,
        smoke_timeout,
        served_model_name.value(),
        &log_path,
    );

    // Always: container teardown, watchdog stop (PID based), page-cache drop, then the share release (node declaration with the last share) (after teardown: the
    // declaration covers the load, so it outlives the container).
    docker_teardown(container);
    stop_memwatch(watchdog);
    drop_caches_best_effort();
    if let Some(d) = &budget {
        // the share (when one stands) and the node declaration — the latter only with the node's last share (B3)
        let label = share.clone().unwrap_or_else(|| share_label(&budget_label));
        share_release(&root, &d.node_dir, &label);
    }

    let body = outcome?;
    let effective_gmu = fields.field("gpu_memory_utilization").to_owned();
    let exact = matches!(candidate, ModelJson::Wire(_))
        || matches!(body.functional, ModelJson::Wire(_))
        || log_path.to_str().is_none();
    let path_field = log_path.to_str().map_or_else(
        || ModelJson::Wire(crate::operation_record::path_value(&log_path)),
        |path| ModelJson::Native(Value::String(path.to_owned())),
    );
    let fields = [
        ("trial_number", ModelJson::Native(Value::from(trial_number))),
        ("candidate", candidate),
        ("load_ok", ModelJson::Native(Value::Bool(body.load_ok))),
        ("vllm_profile", ModelJson::Native(body.vllm_profile)),
        ("functional", body.functional),
        ("log_path", path_field),
        ("error_excerpt", ModelJson::Native(body.error_excerpt)),
        (
            "provenance",
            ModelJson::Native(Value::from(PROVENANCE_MEASURED)),
        ),
        ("health_wait", ModelJson::Native(body.health_wait)),
        ("effective_gmu", effective_gmu),
        ("gmu_cap", ModelJson::Native(gmu_cap_info)),
    ];
    if exact {
        Ok(ModelJson::Wire(
            agent_runtime_support::json::wire::Record::Object(
                fields
                    .into_iter()
                    .map(|(key, value)| (key.to_owned().into(), value.into_record()))
                    .collect(),
            ),
        ))
    } else {
        let mut trial = Map::new();
        for (key, value) in fields {
            let ModelJson::Native(value) = value else {
                unreachable!("a native candidate produces native trial fields");
            };
            trial.insert(key.into(), value);
        }
        Ok(ModelJson::Native(Value::Object(trial)))
    }
}

struct Body {
    load_ok: bool,
    vllm_profile: Value,
    functional: ModelJson,
    error_excerpt: Value,
    health_wait: Value,
}

fn write_log(path: &Path, text: &str) -> Result<(), Error> {
    std::fs::write(path, text).map_err(|e| Error::new(ErrorKind::Io, e.to_string()))
}

#[allow(clippy::too_many_arguments)]
fn session_body(
    candidate: ModelValue<'_>,
    command: &[OsString],
    container: &str,
    port: i64,
    timeout: f64,
    smoke_timeout: f64,
    served_model_name: ModelValue<'_>,
    log_path: &Path,
) -> Result<Body, Error> {
    let started = Command::new(&command[0])
        .args(&command[1..])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output();
    let run_out = match started {
        Ok(o) => o,
        Err(e) => {
            // The original lets the OSError propagate after the finally block (teardown still runs in the caller).
            return Err(Error::new(ErrorKind::FileNotFound, format!("{}", e)));
        }
    };
    if !run_out.status.success() {
        let stderr_text = String::from_utf8_lossy(&run_out.stderr).into_owned();
        write_log(log_path, &stderr_text)?;
        return Ok(Body {
            load_ok: false,
            vllm_profile: Value::Null,
            functional: ModelJson::Native(Value::Null),
            error_excerpt: error_excerpt(&stderr_text),
            health_wait: Value::Null,
        });
    }
    let mut sink = |line: &str| err(line);
    let wait = poll_health(
        port,
        timeout,
        Some(container),
        &mut container_state,
        HEALTH_POLL_INTERVAL,
        &mut sink,
    );
    let healthy = wait.healthy;
    let mut functional = ModelJson::Native(Value::Null);
    if healthy {
        let base_url = format!("http://127.0.0.1:{}", port);
        functional = smoke_model(
            &mut Plain,
            SmokeInputs {
                base_url: &base_url,
                model: served_model_name,
                candidate,
                mocks: ModelValue::NULL,
                timeout: smoke_timeout,
            },
        )
        .map_err(|r| Error::new(ErrorKind::Runtime, r.message))?;
    }
    let log_text = docker_logs(container);
    write_log(log_path, &log_text)?;
    let profile = crate::vllm_log::parse_log(&log_text)?;
    let excerpt = if healthy {
        Value::Null
    } else {
        error_excerpt(&log_text)
    };
    Ok(Body {
        load_ok: healthy,
        vllm_profile: Value::Object(profile),
        functional,
        error_excerpt: excerpt,
        health_wait: wait.to_value(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utc_text_is_the_gmtime_format() {
        assert_eq!(utc_iso(0), "1970-01-01T00:00:00Z");
        assert_eq!(utc_iso(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(utc_iso(1_709_251_199), "2024-02-29T23:59:59Z");
    }

    #[test]
    fn budget_inputs_follow_the_original_order_and_rounding() {
        let gib = 1024 * MIB;
        let ok = budget_inputs(
            Some(40 * gib + 1),
            Some(122_000),
            Some(65 * gib + 3),
            Some(2),
            Ok(17_971),
        )
        .ok()
        .unwrap();
        // weights = ceil(ceil(ckpt ÷ tp) ÷ MiB), the original's `-(-c // tp // M)`
        assert_eq!(
            ok,
            Ok(BudgetInputs {
                mem_total_mib: 122_000,
                weights_mib: 33_281,
                kv_mib: 40 * 1024 + 1,
                overhead_mib: 17_971
            })
        );
        assert_eq!(
            budget_inputs(None, Some(1), Some(1), None, Ok(1))
                .ok()
                .unwrap(),
            Err("kv_clamp_absent")
        );
        assert_eq!(
            budget_inputs(Some(1), None, Some(1), None, Ok(1))
                .ok()
                .unwrap(),
            Err("mem_total_unavailable")
        );
        assert_eq!(
            budget_inputs(Some(1), Some(1), Some(0), None, Ok(1))
                .ok()
                .unwrap(),
            Err("checkpoint_size_unavailable")
        );
        // an undeclared overhead is the fail-loud stop, not a skip
        assert!(matches!(
            budget_inputs(Some(1), Some(1), Some(1), None, Err("no".into())),
            Err(SessionError::Stop { status: 1, .. })
        ));
        // an unresolved TP is a stop (TP 1 is never guessed · plan_26120817 D12)
        for unresolved in [None, Some(0)] {
            assert!(matches!(
                budget_inputs(Some(MIB), Some(1), Some(3 * MIB), unresolved, Ok(1)),
                Err(SessionError::Stop { status: 2, .. })
            ));
        }
        let one = budget_inputs(Some(MIB), Some(1), Some(3 * MIB), Some(1), Ok(1))
            .ok()
            .unwrap()
            .unwrap();
        assert_eq!(one.weights_mib, 3);
        // ceil before ceil: (2 MiB + 1) ÷ 2 → 1 MiB + 1 byte → 2 MiB (a floor first would say 1)
        let two = budget_inputs(Some(MIB), Some(1), Some(2 * MIB + 1), Some(2), Ok(1))
            .ok()
            .unwrap()
            .unwrap();
        assert_eq!(two.weights_mib, 2);
    }

    #[test]
    fn the_budget_sidecar_is_the_rust_launcher_and_a_failing_call_is_reported() {
        let dir = std::env::temp_dir().join(format!("rts-budget-{}", std::process::id()));
        let plane = role_contract::repo_input::NODE_BLACKBOX_SOURCE.at(&dir);
        std::fs::create_dir_all(&plane).unwrap();
        assert_eq!(blackbox_session_path(&dir), plane.join(BLACKBOX_SESSION));
        // a stand-in launcher (test plane): echoes its argv, refuses declare-budget
        std::fs::write(
            plane.join(BLACKBOX_SESSION),
            "echo \"$*\"; case \" $* \" in *' declare-budget '*) echo refused >&2; exit 3;; esac\n",
        )
        .unwrap();
        let (ok, out) = budget_session(
            &dir,
            Path::new("/n"),
            &["clear-budget".into(), "--now".into(), "T".into()],
        );
        assert!(ok);
        assert_eq!(out, "--node-dir /n clear-budget --now T");
        let (ok, out) = budget_session(&dir, Path::new("/n"), &["declare-budget".into()]);
        assert!(!ok);
        assert_eq!(out, "--node-dir /n declare-budget\nrefused");
        // budget-defaults must answer digits, else the stop names the owner
        assert!(matches!(
            budget_ttl_floor_s(&dir),
            Err(SessionError::Stop { status: 1, .. })
        ));
        std::fs::write(plane.join(BLACKBOX_SESSION), "echo 7200\n").unwrap();
        assert_eq!(budget_ttl_floor_s(&dir).ok(), Some(7200));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_share_label_and_arguments_are_derived() {
        assert_eq!(share_label("trial03-Qwen/Qwen3 4B"), "trial03-Qwen_Qwen3_4B");
        assert_eq!(share_label(&"x".repeat(80)).len(), 64);
        let inputs = BudgetInputs { mem_total_mib: 124_608, weights_mib: 8192, kv_mib: 12_288, overhead_mib: 1 };
        let a: Vec<String> = share_declare_args("l", "c", 8001, &inputs, ("6144", "measured:t"), Path::new("/m.yaml"), 600, "T")
            .into_iter()
            .map(|o| o.into_string().unwrap())
            .collect();
        assert_eq!(&a[..2], ["share", "declare"]);
        let at = |k: &str| a[a.iter().position(|x| x == k).unwrap() + 1].clone();
        assert_eq!(
            (at("--weights-mib"), at("--kv-mib"), at("--host-side-mib"), at("--host-side-source"), at("--manifest")),
            ("8192".into(), "12288".into(), "6144".into(), "measured:t".into(), "/m.yaml".into())
        );
        assert!(at("--weights-source").starts_with("formula:"));
    }

    #[test]
    fn the_share_step_declares_through_the_launcher_and_a_refusal_stops_before_the_load() {
        let dir = std::env::temp_dir().join(format!("rts-share-{}", std::process::id()));
        let plane = role_contract::repo_input::NODE_BLACKBOX_SOURCE.at(&dir);
        std::fs::create_dir_all(&plane).unwrap();
        let log = dir.join("argv.log");
        // stand-in launcher: records argv; `share defaults` answers; `share declare` answers by $REFUSE
        std::fs::write(
            plane.join(BLACKBOX_SESSION),
            format!(
                "echo \"$*\" >> {log}\ncase \" $* \" in *' --field host_side_mib '*) echo 6144;; *' --field host_side_source '*) echo measured:t;; *' share declare '*) [ -f {refuse} ] && {{ echo split refused >&2; exit 1; }};; esac\nexit 0\n",
                log = log.display(),
                refuse = dir.join("refuse").display()
            ),
        )
        .unwrap();
        let declared = Declared {
            node_dir: PathBuf::from("/n"),
            inputs: BudgetInputs { mem_total_mib: 124_608, weights_mib: 8192, kv_mib: 12_288, overhead_mib: 1 },
            ttl_s: 600,
        };
        let opts = SessionOpts { manifest: Some(PathBuf::from("/m.yaml")), ..SessionOpts::default() };
        // no node declaration → no share; no manifest → no share (loud)
        assert_eq!(share_declare_step(&dir, &opts, None, "trial01-m", "c", 8001).ok(), Some(None));
        assert_eq!(share_declare_step(&dir, &SessionOpts::default(), Some(&declared), "trial01-m", "c", 8001).ok(), Some(None));
        let got = share_declare_step(&dir, &opts, Some(&declared), "trial01-m", "vllm_trial01", 8001).ok().flatten();
        assert_eq!(got.as_deref(), Some("trial01-m"));
        let calls = std::fs::read_to_string(&log).unwrap();
        let decl = calls.lines().find(|l| l.starts_with("share declare --node-dir /n ")).expect(&calls);
        assert!(decl.contains("--label trial01-m --container vllm_trial01"), "{decl}");
        assert!(decl.contains("--host-side-mib 6144 --host-side-source measured:t"), "{decl}");
        share_release(&dir, Path::new("/n"), "trial01-m");
        assert!(std::fs::read_to_string(&log).unwrap().lines().any(|l| l.starts_with("share release --node-dir /n --label trial01-m --now ")));
        std::fs::write(dir.join("refuse"), "").unwrap();
        assert!(matches!(
            share_declare_step(&dir, &opts, Some(&declared), "trial01-m", "c", 8001),
            Err(SessionError::Stop { status: 1, ref text }) if text.contains("vram_infeasible")
        ));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_session_declares_the_share_before_the_load_and_clears_it_after_teardown() {
        // The order is the contract: node declaration → share → load (session_body) → teardown → share release (B3: the
        // node declaration goes only with the last share — no unconditional clear-budget after the load).
        let src = include_str!("run_trial_session.rs");
        let body = &src[src.find("fn run_session_with_candidate(").unwrap()..];
        let body = &body[..body.find("\nstruct Body").unwrap()];
        let pos = |needle: &str| body.find(needle).unwrap_or_else(|| panic!("{needle} missing"));
        assert!(pos("budget_declare_step(") < pos("share_declare_step("));
        assert!(pos("share_declare_step(") < pos("let outcome = session_body("));
        let teardown = pos("let outcome = session_body(") + body[pos("let outcome = session_body(")..].find("docker_teardown(container)").unwrap();
        assert!(teardown < body.rfind("share_release(&root").unwrap());
        assert!(!body.contains("budget_clear(&root"), "no unconditional clear-budget in the session");
    }
}

/// The manifest this session reads its node facts from (`--manifest` / the simulate manifest); absent = fail closed.
fn session_manifest(opts: &SessionOpts, wanted: &str) -> Result<Value, SessionError> {
    let Some(path) = opts.manifest.as_deref() else {
        return Err(SessionError::Stop {
            status: 2,
            text: format!("[trial] 중단: {wanted} 를 정할 manifest 가 없다 — --manifest <output/<t>/manifest.yaml> 을 넘기거나 값을 명시하라(기본값 없음 · plan_26120817 D12)\n"),
        });
    };
    let bytes = std::fs::read(path).map_err(|e| SessionError::Stop {
        status: 2,
        text: format!("[trial] 중단: manifest {} 를 읽을 수 없다: {e}\n", path.display()),
    })?;
    agent_runtime_support::yaml::from_slice(&bytes).map_err(|e| SessionError::Stop {
        status: 2,
        text: format!("[trial] 중단: manifest {} 파싱 실패: {e:?}\n", path.display()),
    })
}

/// The host NAS model root: manifest `nas_model_path` (fail closed when absent or empty).
fn manifest_nas_model_path(opts: &SessionOpts) -> Result<String, SessionError> {
    let manifest = session_manifest(opts, "NAS 모델 루트(nas_model_path)")?;
    manifest["nas_model_path"]
        .as_str()
        .map(str::trim)
        .filter(|path| !path.is_empty() && !path.contains("__REQUIRED__"))
        .map(str::to_owned)
        .ok_or_else(|| SessionError::Stop {
            status: 2,
            text: "[trial] 중단: manifest nas_model_path 부재 — --nas-mount 를 넘기거나 terraforming_node 로 채워라(fail-closed)\n".to_owned(),
        })
}

/// The memory-watchdog floor: manifest `host_safety.mem_floor_mib` (D6' · fail closed when absent or not an integer).
fn manifest_mem_floor_mib(opts: &SessionOpts) -> Result<i64, SessionError> {
    let manifest = session_manifest(opts, "호스트 메모리 하한(host_safety.mem_floor_mib)")?;
    manifest["host_safety"]["mem_floor_mib"]
        .as_i64()
        .filter(|floor| *floor > 0)
        .ok_or_else(|| SessionError::Stop {
            status: 2,
            text: format!(
                "[trial] 중단: manifest host_safety.mem_floor_mib={} — 정수 하한이 없다. terraforming_node 초기화 갱신으로 채워라(기본값 없음 · plan_26120817 D6')\n",
                manifest["host_safety"]["mem_floor_mib"]
            ),
        })
}

/// The resolved tensor-parallel size passed down by the caller; absent or 0 = fail closed (TP 1 is never guessed).
fn resolved_tp(tp: Option<i64>) -> Result<i64, SessionError> {
    tp.filter(|t| *t > 0).ok_or_else(|| SessionError::Stop {
        status: 2,
        text: "[trial] 중단: TP 미해소 — 해소된 tensor_parallel_size 를 --tp 로 넘겨라(manifest 가 TP 의 권위 · 1 로 가정하지 않는다 · plan_26120817 D12)\n".to_owned(),
    })
}
