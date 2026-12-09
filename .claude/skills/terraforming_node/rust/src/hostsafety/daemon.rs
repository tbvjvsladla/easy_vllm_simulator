//! What the resident watchdogs (`mem_watchdog`, `blackbox_watchdog`) share: stop signals, interruptible waits, the
//! time stamp of a log line, the event file, the parameter files and the external calls (`docker`, and `nvidia-smi` for
//! the VRAM watchdog).
//!
//! The only wall-clock read of the watchdogs is `clock::epoch_secs()`; it feeds log time stamps, the heartbeat period,
//! the budget-declaration expiry and the name and freshness of the collector's sample file (runtime facts and records).
use super::clock;
use super::host::dirfd;
use std::io::{self, Write};
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicI32, Ordering};

static SIGNAL: AtomicI32 = AtomicI32::new(0);

extern "C" fn on_signal(sig: libc::c_int) {
    SIGNAL.store(sig, Ordering::SeqCst);
}

/// Makes TERM, INT and HUP set a flag the loops read; no `SA_RESTART`, so a blocked call returns early.
pub fn install_stop_handlers() {
    for sig in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
        // SAFETY: the zeroed `sigaction` is filled with a valid handler (an `extern "C"` function that only stores into
        // an atomic) and an empty mask before it is passed to the kernel.
        unsafe {
            let mut sa: libc::sigaction = std::mem::zeroed();
            sa.sa_sigaction = on_signal as extern "C" fn(libc::c_int) as usize;
            libc::sigemptyset(&mut sa.sa_mask);
            sa.sa_flags = 0;
            libc::sigaction(sig, &sa, std::ptr::null_mut());
        }
    }
}

/// The stop signal received so far: (exit code `128 + signum`, name).
pub fn stop_requested() -> Option<(i32, &'static str)> {
    match SIGNAL.load(Ordering::SeqCst) {
        0 => None,
        s if s == libc::SIGTERM => Some((143, "TERM")),
        s if s == libc::SIGINT => Some((130, "INT")),
        s if s == libc::SIGHUP => Some((129, "HUP")),
        s => Some((128 + s, "SIG")),
    }
}

/// Waits `secs` seconds (a whole number or a quarter step), ending early when a stop signal arrives.
pub fn sleep_secs(secs: f64) {
    let mut left = (secs * 1000.0) as i64;
    while left > 0 && stop_requested().is_none() {
        let step = left.min(50);
        std::thread::sleep(std::time::Duration::from_millis(step as u64));
        left -= step;
    }
}

/// `date -u +%FT%TZ`.
pub fn ts() -> String {
    clock::iso(clock::epoch_secs())
}

/// One JSON string body: quotes, backslashes and control characters escaped.
pub fn json_escape(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o
}

/// Appends one event line `{"ts":…,"kind":…,"source":…,"mode":…[,<fragment>]}` to `path` (nothing when `path` is empty).
/// A file this call creates as root is handed to the owner of its directory: the root daemon and the user tools
/// append to the same file, and whoever creates it first would otherwise lock the other out.
pub fn emit_event(path: &str, source: &str, mode: &str, kind: &str, fragment: &str) {
    if path.is_empty() {
        return;
    }
    let line = format!(
        "{{\"ts\":\"{}\",\"kind\":\"{}\",\"source\":\"{}\",\"mode\":\"{}\"{}}}\n",
        ts(),
        kind,
        source,
        mode,
        if fragment.is_empty() {
            String::new()
        } else {
            format!(",{fragment}")
        }
    );
    if let Err(e) = append_event(Path::new(path), &line) {
        eprintln!("[watchdog] WARN 이벤트 기록 실패 {path}: {e}");
    }
}

fn append_event(path: &Path, line: &str) -> io::Result<()> {
    let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
        return Err(io::Error::from(io::ErrorKind::InvalidInput));
    };
    let dir = dirfd::open_dir(parent, false)?;
    // A non-regular entry must not block the watchdog or become its controlling terminal on open.
    let flags = libc::O_WRONLY | libc::O_APPEND | libc::O_NONBLOCK | libc::O_NOCTTY;
    let (mut file, created) =
        match dirfd::open_at(&dir, name, flags | libc::O_CREAT | libc::O_EXCL, 0o666) {
            Ok(file) => (file, true),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                (dirfd::open_at(&dir, name, flags, 0)?, false)
            }
            Err(e) => return Err(e),
        };
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.nlink() != 1 {
        return Err(io::Error::from(io::ErrorKind::InvalidInput));
    }
    file.write_all(line.as_bytes())?;

    // SAFETY: geteuid has no preconditions.
    if created && unsafe { libc::geteuid() } == 0 && file.metadata()?.nlink() == 1 {
        let owner = dir.metadata()?;
        std::os::unix::fs::fchown(&file, Some(owner.uid()), Some(owner.gid()))?;
    }
    Ok(())
}

/// The `KEY=VALUE` lines of a settings file the `blackbox_eta`/`blackbox_thermal` `--emit-params` commands write, with a
/// pair of double quotes around the value removed. Comments, blank lines and anything that is not `NAME=value` are
/// skipped; the file is never executed.
pub fn read_settings(path: &str) -> Option<Vec<(String, String)>> {
    let text = std::fs::read_to_string(path).ok()?;
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('#') {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let k = k.trim();
        if k.is_empty() || !k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            continue;
        }
        let v = v.trim();
        let v = v
            .strip_prefix('"')
            .and_then(|x| x.strip_suffix('"'))
            .unwrap_or(v);
        out.push((k.to_string(), v.to_string()));
    }
    Some(out)
}

/// The value of `key` (the last assignment wins, as a sourced file would leave it).
pub fn setting<'a>(all: &'a [(String, String)], key: &str) -> Option<&'a str> {
    all.iter()
        .rev()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.as_str())
}

/// `${v%%.*}` then an integer: the whole part of a number a settings file may have written with a fraction.
pub fn whole_part(v: &str) -> Option<i64> {
    v.split('.').next().unwrap_or("").trim().parse::<i64>().ok()
}

/// One running kill target: the short id `docker kill` and the events use, the full id (its cgroup), the image and the
/// names (comma-separated, as `docker ps` prints them).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub id: String,
    pub full_id: String,
    pub image: String,
    pub names: String,
}

/// The running containers a watchdog may kill, with what the per-model attribution needs (plan_26120919 B1): with
/// `@vllm` the ones [`super::target::bb_target_match`] accepts, otherwise the ones whose name contains `filter`. A failing
/// `docker ps` is "no target" (the caller reports that as a trip without a match).
pub fn targets(docker: &str, filter: &str) -> Vec<Target> {
    let mut args: Vec<String> = vec!["ps".into(), "--no-trunc".into()];
    if filter != super::target::DEFAULT_FILTER {
        args.push("--filter".into());
        args.push(format!("name={filter}"));
    }
    args.extend([
        "--filter".into(),
        "status=running".into(),
        "--format".into(),
        "{{.ID}}|{{.Image}}|{{.Names}}".into(),
    ]);
    let out = Command::new(docker)
        .args(&args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output();
    let Ok(o) = out else { return Vec::new() };
    parse_target_rows(&String::from_utf8_lossy(&o.stdout), filter)
}

/// The rows of `docker ps --no-trunc --format '{{.ID}}|{{.Image}}|{{.Names}}'` that are targets under `filter` (a
/// name filter was already applied by `docker ps`; `@vllm` applies the predicate here).
pub fn parse_target_rows(text: &str, filter: &str) -> Vec<Target> {
    text.lines()
        .filter_map(|l| {
            let mut it = l.splitn(3, '|');
            let full = it.next().unwrap_or("").trim();
            let image = it.next().unwrap_or("");
            let names = it.next().unwrap_or("");
            let keep = !full.is_empty()
                && (filter != super::target::DEFAULT_FILTER
                    || super::target::bb_target_match(image, names));
            keep.then(|| Target {
                id: full.chars().take(12).collect(),
                full_id: full.to_string(),
                image: image.to_string(),
                names: names.to_string(),
            })
        })
        .collect()
}

/// `docker kill <ids>`: (exit code, its output). The only call a watchdog makes to kill a container; -1 when `docker`
/// could not be started.
pub fn docker_kill(docker: &str, ids: &[String]) -> (i32, String) {
    match Command::new(docker)
        .arg("kill")
        .args(ids)
        .stdin(Stdio::null())
        .output()
    {
        Ok(o) => {
            let mut text = String::from_utf8_lossy(&o.stdout).into_owned();
            text.push_str(&String::from_utf8_lossy(&o.stderr));
            (o.status.code().unwrap_or(-1), text)
        }
        Err(e) => (-1, format!("{docker}: {e}\n")),
    }
}

/// `docker top <id> -eo pid`: the host pids of a running container's processes (the VRAM watchdog attributes
/// `nvidia-smi` compute apps to the serving by them). A failed call or an unreadable row is an error, never an empty set.
pub fn container_pids(docker: &str, id: &str) -> Result<Vec<u32>, String> {
    let o = Command::new(docker)
        .args(["top", id, "-eo", "pid"])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("{docker} top {id}: {e}"))?;
    if !o.status.success() {
        return Err(format!(
            "{docker} top {id} rc={}: {}",
            o.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&o.stderr).trim()
        ));
    }
    String::from_utf8_lossy(&o.stdout)
        .lines()
        .skip(1) // the `PID` header
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(|l| {
            l.parse::<u32>()
                .map_err(|e| format!("{docker} top {id}: pid 행 판독 실패 [{l}]: {e}"))
        })
        .collect()
}

/// One `nvidia-smi` query (`--query-gpu=…` or `--query-compute-apps=…`, always `--format=csv,noheader,nounits`): its
/// stdout, or the reason it gave none. Parsing is the caller's (pure functions over this text).
pub fn nvidia_smi_query(nvidia_smi: &str, query: &str) -> Result<String, String> {
    let o = Command::new(nvidia_smi)
        .args([query, "--format=csv,noheader,nounits"])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("{nvidia_smi} {query}: {e}"))?;
    if !o.status.success() {
        return Err(format!(
            "{nvidia_smi} {query} rc={}: {}",
            o.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&o.stderr).trim()
        ));
    }
    String::from_utf8(o.stdout).map_err(|e| format!("{nvidia_smi} {query}: UTF-8 아님: {e}"))
}
