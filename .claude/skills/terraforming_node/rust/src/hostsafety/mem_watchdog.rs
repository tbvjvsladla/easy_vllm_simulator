//! `mem_watchdog` — the memory reflex of the host-safety layer: it watches `MemAvailable` and, below a threshold, kills
//! the serving. Two target kinds:
//!
//! * container mode (`<name_filter|@vllm> <threshold_mib> [interval_sec]`): `docker kill <ids>` on the running containers
//!   the filter selects (the resident unit runs `easy-vllm-memwatch @vllm <host_safety.mem_floor_mib> 1`, rendered by the
//!   installer from the manifest; the harness starts narrow instances with a container name through
//!   `scripts/host_safety/mem_watchdog.sh`).
//! * pgid mode (`--pgid N --starttime S --thresh-mib T [--interval-s I]`): a native serving that is one process group.
//!   TERM to the group, a grace period, then KILL to what is left. The leader's start time guards against a reused pid;
//!   the daemon ends by itself (exit 0) when the leader is gone.
//!
//! The threshold has no default (plan_26120817 D6'): the node value is manifest `host_safety.mem_floor_mib`, and every
//! caller passes it. An omitted threshold is a usage error (exit 2), never a silent number.
//!
//! Stop it with `kill <pid>` (TERM): it logs `stop rc=143 signal=TERM` and leaves. The log lines keep their original text:
//! `blackbox_events` and the operators read them.
use super::{clock, daemon, target};
use clap::{Arg, Command};
use std::path::{Path, PathBuf};

const P: &str = "[mem-watchdog]";
const USAGE: &str = "사용: mem_watchdog.sh --pgid <N> --starttime <S> --thresh-mib <T> [--interval-s <I>] | <name_filter|@vllm> <threshold_mib> [interval_sec] (임계 = manifest host_safety.mem_floor_mib · 기본값 없음)";

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Container,
    Pgid { pgid: i32, starttime: String },
}

#[derive(Clone, Debug)]
pub struct Cfg {
    pub filter: String,
    pub kind: Kind,
    pub thresh_mib: i64,
    pub interval_s: u64,
    pub hb_sec: i64,
    pub grace_s: u64,
    pub docker: String,
    pub proc_dir: PathBuf,
}

fn usage_fail(msg: &str) -> i32 {
    fail(msg, 2)
}

fn fail(msg: &str, code: i32) -> i32 {
    eprintln!("{P} FAIL: {msg} ({USAGE})");
    code
}

fn cli() -> Command {
    Command::new("mem_watchdog")
        .about("MemAvailable 가 임계 아래로 떨어지면 서빙(컨테이너 또는 프로세스 그룹)을 죽이는 메모리 반사 방어")
        .disable_version_flag(true)
        .arg(Arg::new("filter").index(1).value_name("name_filter|@vllm"))
        .arg(Arg::new("thresh").index(2).value_name("threshold_mib"))
        .arg(Arg::new("interval").index(3).value_name("interval_sec"))
        .arg(Arg::new("pgid").long("pgid").value_name("N"))
        .arg(Arg::new("starttime").long("starttime").value_name("S"))
        .arg(Arg::new("thresh_mib").long("thresh-mib").value_name("T"))
        .arg(Arg::new("interval_s").long("interval-s").value_name("I"))
        .arg(Arg::new("self_test").long("self-test").action(clap::ArgAction::SetTrue).help("결정론 점검(표·필터 기본값·임계 필수). 부수효과 없음"))
}

/// The environment the daemon reads: the heartbeat period and the TERM grace of pgid mode.
fn env_int(name: &str, default: i64) -> i64 {
    std::env::var(name)
        .ok()
        .and_then(|v| v.trim().parse::<i64>().ok())
        .filter(|v| *v >= 0)
        .unwrap_or(default)
}

/// The configuration of an invocation, or the exit code of a usage error (the message is already printed).
pub fn parse(argv: &[String]) -> Result<Option<Cfg>, i32> {
    let m = match cli().try_get_matches_from(
        std::iter::once("mem_watchdog".to_string()).chain(argv.iter().cloned()),
    ) {
        Ok(m) => m,
        Err(e) => {
            let code = if e.use_stderr() { 2 } else { 0 };
            let _ = e.print();
            return Err(code);
        }
    };
    let get = |k: &str| m.get_one::<String>(k).cloned();
    let pgid_flags = ["pgid", "starttime", "thresh_mib", "interval_s"]
        .iter()
        .any(|k| m.contains_id(k));
    let positional = ["filter", "thresh", "interval"]
        .iter()
        .any(|k| m.contains_id(k));
    if m.get_flag("self_test") {
        if pgid_flags || positional {
            return Err(usage_fail("--self-test 는 단독으로만 쓴다"));
        }
        return Ok(None);
    }
    if pgid_flags && positional {
        return Err(usage_fail("pgid 모드에 허용되지 않는 인자 — 컨테이너 필터(위치 인자)와 pgid 표적은 결합할 수 없다"));
    }
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let (filter, kind, thresh_s, interval_s) = if pgid_flags {
        let pgid_s = get("pgid").unwrap_or_default();
        let st = get("starttime").unwrap_or_default();
        if get("pgid").is_none() {
            return Err(usage_fail("--pgid 값 누락"));
        }
        if !digits(&pgid_s) || pgid_s.starts_with('0') {
            return Err(usage_fail(&format!(
                "--pgid 는 선행 0 없는 양의 정수여야 한다(got=[{pgid_s}])"
            )));
        }
        if pgid_s.len() > 9 {
            return Err(usage_fail(&format!("--pgid 가 너무 길다(got=[{pgid_s}])")));
        }
        let pgid: i32 = pgid_s.parse().unwrap_or(0);
        if pgid <= 1 {
            return Err(usage_fail("--pgid 1 은 금지(kill -- -1 = 전 프로세스)"));
        }
        if st.is_empty() {
            return Err(usage_fail(
                "--starttime 필수(PID 재사용 가드 없이 그룹을 죽이지 않는다)",
            ));
        }
        if !digits(&st) {
            return Err(usage_fail(&format!(
                "--starttime 은 정수여야 한다(got=[{st}])"
            )));
        }
        if st.starts_with('0') {
            return Err(usage_fail(&format!(
                "--starttime 에 선행 0 금지(got=[{st}])"
            )));
        }
        if st.len() > 20 {
            return Err(usage_fail("--starttime 이 너무 길다"));
        }
        let t = get("thresh_mib").unwrap_or_default();
        if !t.is_empty() && !digits(&t) {
            return Err(usage_fail(&format!(
                "--thresh-mib 는 정수여야 한다(got=[{t}])"
            )));
        }
        let i = get("interval_s").unwrap_or_default();
        if !i.is_empty() && (!digits(&i) || i.starts_with('0')) {
            return Err(usage_fail(&format!(
                "--interval-s 는 양의 정수여야 한다(got=[{i}])"
            )));
        }
        (
            format!("pgid:{pgid}"),
            Kind::Pgid {
                pgid,
                starttime: st,
            },
            t,
            i,
        )
    } else {
        let t = get("thresh").unwrap_or_default();
        if !t.is_empty() && !digits(&t) {
            return Err(usage_fail(&format!(
                "threshold_mib 는 정수여야 한다(got=[{t}])"
            )));
        }
        let i = get("interval").unwrap_or_default();
        if !i.is_empty() && (!digits(&i) || i.starts_with('0')) {
            return Err(usage_fail(&format!(
                "interval_sec 는 양의 정수여야 한다(got=[{i}])"
            )));
        }
        let filter = get("filter")
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| target::DEFAULT_FILTER.to_string());
        (filter, Kind::Container, t, i)
    };
    let thresh_mib = threshold_mib(&thresh_s).map_err(|msg| usage_fail(&msg))?;
    let interval_s = if interval_s.is_empty() {
        1
    } else {
        interval_s.parse::<u64>().map_err(|error| {
            usage_fail(&format!(
                "interval 을 해석할 수 없다(got=[{interval_s}]: {error})"
            ))
        })?
    };
    Ok(Some(Cfg {
        filter,
        kind,
        thresh_mib,
        interval_s,
        hb_sec: env_int("MEMWATCH_HEARTBEAT_SEC", 15),
        grace_s: env_int("MEMWATCH_PGID_GRACE_S", 2) as u64,
        docker: "docker".into(),
        proc_dir: PathBuf::from("/proc"),
    }))
}

/// The threshold argument. It has no default (plan_26120817 D6'): an omitted one is an error, as is one that does not
/// parse (out of range) or is zero (a zero floor never trips: a silently disarmed watchdog).
pub fn threshold_mib(given: &str) -> Result<i64, String> {
    if given.is_empty() {
        return Err("임계 누락 — manifest host_safety.mem_floor_mib 를 넘겨라(기본값 없음 · 설치기·하네스가 manifest 에서 읽어 전달한다)".into());
    }
    let mib = given
        .parse::<i64>()
        .map_err(|error| format!("threshold_mib 를 해석할 수 없다(got=[{given}]: {error})"))?;
    if mib <= 0 {
        return Err(format!(
            "threshold_mib 는 양의 정수여야 한다(got=[{given}])"
        ));
    }
    Ok(mib)
}

/// What `/proc/<pid>/stat` says about a process: its process group, its start time (clock ticks since boot) and its state.
#[derive(Clone, Debug, PartialEq)]
pub struct Ident {
    pub pgrp: i32,
    pub starttime: String,
    pub state: char,
}

pub fn proc_ident(proc_dir: &Path, pid: i32) -> Option<Ident> {
    let s = std::fs::read_to_string(proc_dir.join(pid.to_string()).join("stat")).ok()?;
    let rest = &s[s.rfind(") ")? + 2..];
    let f: Vec<&str> = rest.split_whitespace().collect();
    if f.len() < 20 {
        return None;
    }
    Some(Ident {
        pgrp: f[2].parse().ok()?,
        starttime: f[19].to_string(),
        state: f[0].chars().next()?,
    })
}

/// The live (not zombie) members of a process group, by pid.
pub fn group_live_pids(proc_dir: &Path, pgid: i32) -> Vec<i32> {
    let mut found = Vec::new();
    let Ok(entries) = std::fs::read_dir(proc_dir) else {
        return found;
    };
    for e in entries.flatten() {
        let Some(pid) = e.file_name().to_str().and_then(|n| n.parse::<i32>().ok()) else {
            continue;
        };
        if let Some(id) = proc_ident(proc_dir, pid) {
            if id.pgrp == pgid && id.state != 'Z' {
                found.push(pid);
            }
        }
    }
    found.sort_unstable();
    found
}

#[derive(Clone, Debug, PartialEq)]
pub enum TargetState {
    Alive,
    /// The target ended (leader absent, or a zombie with no live member).
    Gone(String),
    /// A process with the leader's pid exists but is not the armed target (pid reuse, not a leader).
    Mismatch(String),
}

pub fn target_state(proc_dir: &Path, pgid: i32, starttime: &str) -> TargetState {
    let Some(id) = proc_ident(proc_dir, pgid) else {
        return TargetState::Gone(format!("리더 pid={pgid} 부재"));
    };
    if id.starttime != starttime {
        return TargetState::Mismatch(format!(
            "리더 starttime 불일치(want={starttime} got={} — PID 재사용)",
            id.starttime
        ));
    }
    if id.pgrp != pgid {
        return TargetState::Mismatch(format!(
            "pid={pgid} 이 그룹 리더가 아니다(pgrp={})",
            id.pgrp
        ));
    }
    if id.state == 'Z' && group_live_pids(proc_dir, pgid).is_empty() {
        return TargetState::Gone("리더 좀비 · 살아 있는 그룹 멤버 0".into());
    }
    TargetState::Alive
}

fn signal_group(pgid: i32, sig: i32) {
    // SAFETY: `kill` with a negative pid signals the process group; `pgid` is validated (> 1) and was confirmed to be the
    // armed group's leader by `target_state` just before.
    unsafe { libc::kill(-pgid, sig) };
}

fn pids_text(pids: &[i32], sep_after_each: bool) -> String {
    if sep_after_each {
        pids.iter().map(|p| format!("{p} ")).collect()
    } else {
        pids.iter()
            .map(|p| p.to_string())
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// Ends the armed group: TERM, a grace period, KILL for what is left. Returns 0 the group is gone · 4 the target had
/// already ended · 3 the identity no longer matches (nothing killed) · 1 members survived the KILL.
pub fn kill_pgid(cfg: &Cfg, pgid: i32, starttime: &str) -> i32 {
    kill_pgid_at(P, &cfg.proc_dir, cfg.grace_s, pgid, starttime)
}

/// [`kill_pgid`] for any watchdog: `p` is the log prefix of the caller (the VRAM watchdog reuses this teardown).
pub fn kill_pgid_at(p: &str, proc_dir: &Path, grace_s: u64, pgid: i32, starttime: &str) -> i32 {
    match target_state(proc_dir, pgid, starttime) {
        TargetState::Gone(why) => {
            println!(
                "{p} KILL-SKIP target_kind=pgid pgid={pgid} — 표적 이미 종료({why}) {}",
                daemon::ts()
            );
            return 4;
        }
        TargetState::Mismatch(why) => {
            eprintln!(
                "{p} KILL-REFUSED target_kind=pgid pgid={pgid} — {why}. 죽이지 않는다 {}",
                daemon::ts()
            );
            return 3;
        }
        TargetState::Alive => {}
    }
    println!(
        "{p} SIGTERM target_kind=pgid pgid={pgid} starttime={starttime} members={}{}",
        pids_text(&group_live_pids(proc_dir, pgid), true),
        daemon::ts()
    );
    signal_group(pgid, libc::SIGTERM);
    for _ in 0..grace_s * 4 {
        if group_live_pids(proc_dir, pgid).is_empty() {
            println!(
                "{p} GROUP-GONE target_kind=pgid pgid={pgid} after=SIGTERM {}",
                daemon::ts()
            );
            return 0;
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
    let live = group_live_pids(proc_dir, pgid);
    if live.is_empty() {
        println!(
            "{p} GROUP-GONE target_kind=pgid pgid={pgid} after=SIGTERM {}",
            daemon::ts()
        );
        return 0;
    }
    if proc_ident(proc_dir, pgid).is_some() {
        if let TargetState::Mismatch(why) = target_state(proc_dir, pgid, starttime) {
            eprintln!("{p} KILL-REFUSED target_kind=pgid pgid={pgid} — SIGKILL 직전 재확인: {why}. 죽이지 않는다 {}", daemon::ts());
            return 3;
        }
    }
    println!(
        "{p} SIGKILL target_kind=pgid pgid={pgid} (유예 {}s 뒤 잔존: {}){}",
        grace_s,
        pids_text(&live, false),
        daemon::ts()
    );
    signal_group(pgid, libc::SIGKILL);
    for _ in 0..8 {
        if group_live_pids(proc_dir, pgid).is_empty() {
            println!(
                "{p} GROUP-GONE target_kind=pgid pgid={pgid} after=SIGKILL {}",
                daemon::ts()
            );
            return 0;
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
    1
}

/// `MemAvailable` in MiB, or the raw text that could not be read as one.
fn mem_available_mib() -> Result<i64, String> {
    let text = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let raw = text
        .lines()
        .find_map(|l| l.strip_prefix("MemAvailable:"))
        .map(|r| r.split_whitespace().next().unwrap_or("").to_string())
        .unwrap_or_default();
    match raw.parse::<i64>() {
        Ok(kb) => Ok(kb / 1024),
        Err(_) => Err(raw),
    }
}

/// The daemon loop. Returns the exit code (0 pgid target gone · 128+signum on a stop signal).
fn watch(cfg: &Cfg) -> i32 {
    let mut last_hb: i64 = 0;
    let mut min_since_hb = i64::MAX;
    loop {
        if let Some((code, _)) = daemon::stop_requested() {
            return code;
        }
        if let Kind::Pgid { pgid, starttime } = &cfg.kind {
            if let state @ (TargetState::Gone(_) | TargetState::Mismatch(_)) =
                target_state(&cfg.proc_dir, *pgid, starttime)
            {
                let why = match state {
                    TargetState::Gone(w) | TargetState::Mismatch(w) => w,
                    TargetState::Alive => unreachable!(),
                };
                let left = pids_text(&group_live_pids(&cfg.proc_dir, *pgid), true);
                let extra = if left.is_empty() {
                    String::new()
                } else {
                    format!(" · ⚠ 그룹 잔존 멤버: {left}(정리는 down 의 몫)")
                };
                println!(
                    "{P} 표적 종료 target_kind=pgid pgid={pgid} — {why}{extra} {}",
                    daemon::ts()
                );
                return 0;
            }
        }
        let avail = match mem_available_mib() {
            Ok(v) => v,
            Err(raw) => {
                println!("{P} READ-FAIL /proc/meminfo MemAvailable 판독 실패(raw=[{raw}]) — 이 폴은 판정하지 않는다 {}", daemon::ts());
                daemon::sleep_secs(cfg.interval_s as f64);
                continue;
            }
        };
        min_since_hb = min_since_hb.min(avail);
        let now = clock::epoch_secs() as i64;
        if cfg.hb_sec > 0 && now - last_hb >= cfg.hb_sec {
            println!(
                "{P} HB MemAvailable={avail}MiB min={min_since_hb}MiB {}",
                daemon::ts()
            );
            last_hb = now;
            min_since_hb = avail;
        }
        if let Kind::Pgid { pgid, starttime } = &cfg.kind {
            if avail < cfg.thresh_mib {
                println!(
                    "{P} TRIP MemAvailable={avail}MiB < {}MiB → target_kind=pgid pgid={pgid} starttime={starttime} SIGTERM→{}s→SIGKILL {}",
                    cfg.thresh_mib,
                    cfg.grace_s,
                    daemon::ts()
                );
                match kill_pgid(cfg, *pgid, starttime) {
                    0 | 4 => {}
                    3 => {
                        println!("{P} 표적 종료 target_kind=pgid pgid={pgid} — 정체 불일치로 사살 거부(원 표적은 이미 없다) {}", daemon::ts());
                        return 0;
                    }
                    _ => eprintln!(
                        "{P} KILL-FAILED target_kind=pgid pgid={pgid} — SIGKILL 뒤에도 그룹 잔존: {}— 방어가 성립하지 않았다 {}",
                        pids_text(&group_live_pids(&cfg.proc_dir, *pgid), true),
                        daemon::ts()
                    ),
                }
                daemon::sleep_secs(cfg.interval_s as f64);
                continue;
            }
        } else if avail < cfg.thresh_mib {
            let ids: Vec<String> = daemon::targets(&cfg.docker, &cfg.filter)
                .into_iter()
                .map(|t| t.id)
                .collect();
            if ids.is_empty() {
                println!(
                    "{P} TRIP-nomatch MemAvailable={avail}MiB < {}MiB (filter='{}' 매칭 0) {}",
                    cfg.thresh_mib,
                    cfg.filter,
                    daemon::ts()
                );
                daemon::sleep_secs(5.0);
            } else {
                println!(
                    "{P} TRIP MemAvailable={avail}MiB < {}MiB → docker kill {} {}",
                    cfg.thresh_mib,
                    ids.join(" "),
                    daemon::ts()
                );
                let (rc, out) = daemon::docker_kill(&cfg.docker, &ids);
                for l in out.lines() {
                    println!("{P} {l}");
                }
                if rc != 0 {
                    eprintln!(
                        "{P} KILL-FAILED rc={rc} targets={} — 방어가 성립하지 않았다 {}",
                        ids.join(" "),
                        daemon::ts()
                    );
                }
            }
        }
        daemon::sleep_secs(cfg.interval_s as f64);
    }
}

/// The deterministic self-check: the kill-target table, the filter default and the mandatory threshold. No process, container or file is touched.
fn self_test() -> i32 {
    let mut fails = 0;
    let mut chk = |label: String, ok: bool| {
        println!("  [{}] {label}", if ok { "PASS" } else { "FAIL" });
        if !ok {
            fails += 1;
        }
    };
    for (label, image, names, want) in target::TARGET_CASES {
        chk(
            format!("킬 대상 술어: {label}"),
            target::bb_target_match(image, names) == want,
        );
    }
    chk("기본 필터 @vllm".into(), target::DEFAULT_FILTER == "@vllm");
    // The threshold has no default: an omitted or zero one is refused.
    chk(
        "임계 생략·0 = 오류(기본값 없음)".into(),
        threshold_mib("").is_err()
            && threshold_mib("0").is_err()
            && threshold_mib("8192") == Ok(8192),
    );
    println!("self-test: {}", if fails == 0 { "PASS" } else { "FAIL" });
    if fails == 0 {
        0
    } else {
        1
    }
}

/// Entry of the `mem_watchdog` executable (argv without the program name).
pub fn main_with(argv: Vec<String>) -> i32 {
    let cfg = match parse(&argv) {
        Ok(Some(c)) => c,
        Ok(None) => return self_test(),
        Err(code) => return code,
    };
    if let Ok(pidfile) = std::env::var("MEMWATCH_PIDFILE") {
        if !pidfile.is_empty() {
            if let Err(e) = std::fs::write(&pidfile, format!("{}\n", std::process::id())) {
                eprintln!("{P} WARN PID 파일 기록 실패 {pidfile}: {e}");
            }
        }
    }
    if let Kind::Pgid { pgid, starttime } = &cfg.kind {
        let Some(me) = proc_ident(&cfg.proc_dir, std::process::id() as i32) else {
            return fail(
                &format!("자기 /proc/{}/stat 판독 실패", std::process::id()),
                1,
            );
        };
        if me.pgrp == *pgid {
            return usage_fail(&format!("표적 pgid={pgid} 가 워치독 자신의 프로세스그룹이다 — 서빙은 setsid 로 별도 그룹에서 띄워라"));
        }
        match target_state(&cfg.proc_dir, *pgid, starttime) {
            TargetState::Alive => {}
            TargetState::Gone(why) | TargetState::Mismatch(why) => {
                return fail(&format!("무장 거부 — {why}"), 1)
            }
        }
    }
    daemon::install_stop_handlers();
    match &cfg.kind {
        Kind::Pgid { pgid, starttime } => println!(
            "{P} start filter='{}' target_kind=pgid pgid={pgid} starttime={starttime} threshold={}MiB interval={}s heartbeat={}s grace={}s pid={} {}",
            cfg.filter,
            cfg.thresh_mib,
            cfg.interval_s,
            cfg.hb_sec,
            cfg.grace_s,
            std::process::id(),
            daemon::ts()
        ),
        Kind::Container => println!(
            "{P} start filter='{}' threshold={}MiB interval={}s heartbeat={}s pid={} {}",
            cfg.filter,
            cfg.thresh_mib,
            cfg.interval_s,
            cfg.hb_sec,
            std::process::id(),
            daemon::ts()
        ),
    }
    let rc = watch(&cfg);
    let sig = daemon::stop_requested().map(|(_, n)| n).unwrap_or("EXIT");
    println!("{P} stop rc={rc} signal={sig} {}", daemon::ts());
    rc
}
