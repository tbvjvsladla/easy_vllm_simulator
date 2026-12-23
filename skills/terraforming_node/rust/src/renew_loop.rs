//! `blackbox_session renew-loop` — the resident sidecar that keeps a serving's budget declaration alive (the logic of
//! `budget_renew_loop.sh`, whose launcher starts it). Without it a `--keep-up` serving outlives its declaration: after
//! the expiry the watchdog falls back to the old rules that do not know the declared floor, and a heavy request on a
//! low-headroom resident serving reads as a trip.
//!
//! * The target is a container (`--container`, exact name) or a process group (`--pgid` + `--starttime`, the leader's
//!   `/proc/<pgid>/stat` start time: a changed value is PID reuse). Names are never pattern-matched. When the target is
//!   gone the loop ends by itself WITHOUT renewing (a declaration must not outlive its serving) and says why.
//! * A refused renewal is loud (exit 5); an expired declaration is never revived (`renew-budget` refuses it).
//! * It pins the label of the declaration at start and renews with that expectation: when a co-resident model has
//!   stacked its declaration on top, `renew-budget` answers "superseded" (3), and the loop ends with exit 0.
//! * A container whose state cannot be read (`docker ps` fails) is NOT absent: the loop keeps renewing, because an
//!   expired declaration is the larger danger.
//!
//! * `--share-label L` (plan_26120919 B2): the model's per-node share (`serve_shares/<L>.env`) is renewed in the same
//!   turn and with the same TTL — the watchdog attribution ignores an expired share, so a renewed node declaration with
//!   a lapsed share would leave every trip unresolved. A refused share renewal is loud (exit 5, never revived). With a
//!   share the node declaration is renewed **without a label expectation** (plan_26120919 B3): it is one per node and
//!   shared by every resident model (`share release` removes it only with the last share), so whichever model stacked
//!   it last, every live model's loop keeps it alive — taking the stacking model down does not let it lapse.
//!
//! Exit: 0 = target gone / `--once` renewed / declaration superseded · 2 = usage error · 5 = renewal failed.
//! The wall clock is read once per renewal through `hostsafety::clock` (the record time of the renewal); `--now`
//! injects that instant instead, so a check never reads the clock.
use crate::bb::Fail;
use crate::blackbox_session::{self, A};
use crate::hostsafety::clock;
use clap::{Arg, ArgAction, Command};
use std::io::Write;
use std::path::{Path, PathBuf};

pub const TAG: &str = "[budget-renew]";
const MIN_INTERVAL_S: i64 = 60;
pub const EXIT_RENEW_FAILED: i32 = 5;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Container(String),
    Pgid { pgid: String, starttime: String },
}

#[derive(Clone, Debug)]
pub struct Cfg {
    pub node_dir: String,
    pub target: Target,
    pub ttl_s: i64,
    pub interval_s: i64,
    pub once: bool,
    /// The per-model share renewed with the declaration (`None` = node declaration only).
    pub share_label: Option<String>,
}

/// The answer of a liveness probe. `Unknown` is a read failure, never "gone".
#[derive(Debug, PartialEq, Eq)]
pub enum Alive {
    Yes,
    Gone(String),
    Unknown(String),
}

/// What the loop asks of the world: liveness, the instant to record, and waiting.
pub trait Env {
    fn alive(&mut self, target: &Target) -> Alive;
    fn now(&mut self) -> String;
    fn sleep(&mut self, secs: i64);
}

fn cli() -> Command {
    Command::new("renew-loop")
        .about("상주 서빙의 예산 선언 갱신 사이드카 — 표적(컨테이너·프로세스그룹)이 사라지면 갱신 없이 스스로 끝난다. 종료: 0 표적 소멸·--once 성공·선언 대체 · 2 사용 오류 · 5 갱신 실패")
        .disable_version_flag(true)
        .arg(Arg::new("node_dir").long("node-dir").value_name("DIR").help("docs/logs/<node_id> (예산 선언·events 가 사는 곳)"))
        .arg(Arg::new("container").long("container").value_name("NAME").help("감시할 컨테이너 이름(정확 일치). 사라지면 루프가 스스로 끝난다"))
        .arg(Arg::new("pgid").long("pgid").value_name("N").help("(컨테이너 대신) 감시할 프로세스 그룹 id — native 서빙. --starttime 필수"))
        .arg(Arg::new("starttime").long("starttime").value_name("S").help("그룹 리더의 /proc/<pgid>/stat starttime(22번 필드). 바뀌면 PID 재사용으로 보고 끝난다"))
        .arg(Arg::new("ttl_s").long("ttl-s").value_name("SEC").help("매 갱신이 미는 만료(미지정 시 blackbox_session 의 기본값 · 상한도 그쪽이 강제)"))
        .arg(Arg::new("interval_s").long("interval-s").value_name("SEC").help("갱신 주기(기본 ttl/4 · 최소 60 · 최대 ttl/2). 만료된 선언은 갱신되지 않는다(fail-closed)"))
        .arg(Arg::new("share_label").long("share-label").value_name("LABEL").help("이 서빙의 모델 몫(serve_shares/<LABEL>.env)도 같은 TTL 로 갱신한다 — 몫이 만료되면 워치독 귀속이 unresolved 가 된다"))
        .arg(Arg::new("once").long("once").action(ArgAction::SetTrue).help("한 번만 갱신하고 종료(배선 점검용)"))
        .arg(Arg::new("now").long("now").value_name("ISO").help("갱신 기록 시각 주입(YYYY-MM-DDTHH:MM:SSZ) — 주어지면 시계를 읽지 않는다"))
        .arg(Arg::new("self_test").long("self-test").action(ArgAction::SetTrue).help("표적 정체 판독·주기 산술 자체검사(부수효과 없음)"))
}

fn usage_fail(msg: impl AsRef<str>) -> i32 {
    eprintln!("{TAG} FAIL: {}", msg.as_ref());
    2
}

/// The interval after the floor (60 s) and the cap (TTL/2: one late renewal must not reach the expiry). The second value
/// says the cap was applied.
pub fn clamp_interval(ttl_s: i64, interval_s: Option<i64>) -> (i64, bool) {
    let want = interval_s.unwrap_or(ttl_s / 4).max(MIN_INTERVAL_S);
    if want > ttl_s / 2 {
        (ttl_s / 2, true)
    } else {
        (want, false)
    }
}

fn digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

/// `--main` entry: parses, validates (fail-closed: a loop with an empty value guards nothing) and runs. `argv` is
/// the command line after the sub-command name.
pub fn main(argv: &[String]) -> i32 {
    let m = match cli()
        .try_get_matches_from(std::iter::once("renew-loop".to_string()).chain(argv.iter().cloned()))
    {
        Ok(m) => m,
        Err(e) => {
            let code = if e.use_stderr() { 2 } else { 0 };
            let _ = e.print();
            return code;
        }
    };
    if m.get_flag("self_test") {
        return self_test();
    }
    let g = |k: &str| m.get_one::<String>(k).cloned();
    let Some(node_dir) = g("node_dir").filter(|s| !s.is_empty()) else {
        return usage_fail("--node-dir 필수");
    };
    let (container, pgid, starttime) = (g("container"), g("pgid"), g("starttime"));
    let target = if pgid.is_some() || starttime.is_some() {
        if container.as_deref().is_some_and(|c| !c.is_empty()) {
            return usage_fail("--container 와 --pgid/--starttime 은 결합할 수 없다(표적은 하나)");
        }
        let Some(pgid) = pgid else {
            return usage_fail("--starttime 은 --pgid 와 함께만 쓴다");
        };
        let Some(starttime) = starttime.filter(|s| !s.is_empty()) else {
            return usage_fail("--pgid 에는 --starttime 이 필수(PID 재사용 가드 · fail-closed)");
        };
        // Values reach only /proc paths and string comparisons: integer shapes are enforced.
        if !digits(&pgid) || pgid.starts_with('0') {
            return usage_fail(format!("--pgid 는 선행 0 없는 양의 정수(got=[{pgid}])"));
        }
        if pgid.len() > 9 || pgid.parse::<u64>().map_or(true, |n| n <= 1) {
            return usage_fail(format!("--pgid 범위 밖(got=[{pgid}])"));
        }
        if !digits(&starttime) || (starttime.len() > 1 && starttime.starts_with('0')) {
            return usage_fail(format!(
                "--starttime 은 선행 0 없는 정수(got=[{starttime}])"
            ));
        }
        if starttime.len() > 20 {
            return usage_fail("--starttime 이 너무 길다");
        }
        Target::Pgid { pgid, starttime }
    } else {
        match container.filter(|c| !c.is_empty()) {
            Some(c) => Target::Container(c),
            None => return usage_fail("--container 필수(감시 대상이 없으면 종료 조건도 없다)"),
        }
    };
    let ttl_s = match g("ttl_s") {
        Some(v) => v,
        None => blackbox_session::DEFAULT_TTL_S.to_string(),
    };
    if !digits(&ttl_s) {
        return usage_fail("--ttl-s 는 양의 정수");
    }
    let ttl_s: i64 = ttl_s.parse().unwrap_or(0);
    if ttl_s <= 0 {
        return usage_fail("--ttl-s 는 양의 정수");
    }
    let interval_arg = match g("interval_s") {
        Some(v) if digits(&v) => Some(v.parse::<i64>().unwrap_or(i64::MAX)),
        Some(_) => return usage_fail("--interval-s 는 양의 정수"),
        None => None,
    };
    let (interval_s, capped) = clamp_interval(ttl_s, interval_arg);
    if capped {
        println!("{TAG} interval 을 TTL 의 절반({interval_s} s)으로 낮춘다 — 만료 후 갱신은 거부되므로 여유가 필요하다.");
    }
    let fixed_now = g("now");
    let cfg = Cfg {
        node_dir,
        target,
        ttl_s,
        interval_s,
        once: m.get_flag("once"),
        share_label: g("share_label").filter(|l| !l.is_empty()),
    };
    let mut env = RealEnv {
        proc_root: PathBuf::from("/proc"),
        fixed_now,
    };
    run(&cfg, &mut env)
}

enum Renewed {
    Done,
    Superseded,
    Failed,
}

fn prefixed(text: &str) {
    for line in text.lines() {
        println!("{TAG} {line}");
    }
}

fn renew_once(cfg: &Cfg, label: Option<&str>, now: &str) -> Renewed {
    let a = A {
        node_dir: cfg.node_dir.clone(),
        now: Some(now.to_string()),
        ttl_s: Some(cfg.ttl_s),
        expect_label: label.map(str::to_string),
        ..A::default()
    };
    let mut out = Vec::new();
    let r = blackbox_session::renew_budget_into(&a, &mut out);
    let text = String::from_utf8_lossy(&out).into_owned();
    let (rc, detail) = match r {
        Ok(rc) => (rc, text.clone()),
        Err(Fail::Exit(m)) => (1, m),
        Err(Fail::Code(c)) => (c, text.clone()),
        Err(Fail::Raise(r)) => (1, r.0),
    };
    // Exit 3 is "superseded" only when an expected label was passed (the renew-budget contract); otherwise it is a failure.
    if rc == blackbox_session::RENEW_SUPERSEDED_RC && label.is_some() {
        prefixed(&text);
        return Renewed::Superseded;
    }
    if rc != 0 {
        eprintln!("{TAG} FAIL: renew-budget 거부(rc={rc}) — 삼키지 않는다:");
        for line in detail.lines() {
            eprintln!("  {line}");
        }
        return Renewed::Failed;
    }
    prefixed(&text);
    Renewed::Done
}

/// The share renewal of one turn: `false` = refused (loud).
fn renew_share(cfg: &Cfg, now: &str) -> bool {
    let Some(label) = cfg.share_label.as_deref() else {
        return true;
    };
    let argv: Vec<String> = [
        "renew",
        "--node-dir",
        &cfg.node_dir,
        "--label",
        label,
        "--ttl-s",
        &cfg.ttl_s.to_string(),
        "--now",
        now,
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    if crate::serve_shares::main(&argv) == 0 {
        return true;
    }
    eprintln!("{TAG} FAIL: 모델 몫(label={label}) 갱신 거부 — 삼키지 않는다(만료 몫은 되살리지 않는다).");
    false
}

/// One renewal; `Some(code)` = the loop ends with that exit code. `budget_live` turns false once the node declaration is
/// superseded: from then on only the share is renewed (and the loop ends at once when there is no share to keep).
fn renew_or_end(cfg: &Cfg, label: Option<&str>, budget_live: &mut bool, env: &mut dyn Env) -> Option<i32> {
    let now = env.now();
    // A share-bound loop renews the shared node declaration whatever its label (B3); only a share-less loop keeps the
    // supersede contract.
    let label = if cfg.share_label.is_some() { None } else { label };
    if *budget_live {
        match renew_once(cfg, label, &now) {
            Renewed::Done => {}
            Renewed::Superseded => {
                println!("{TAG} 선언이 다른 모델로 대체됐다(기대 label={}). 적층 선언의 갱신은 적층한 서빙의 루프가 맡는다.", label.unwrap_or(""));
                println!("{TAG} ⚠ 이 서빙만 남으면 그 몫으로 다시 declare-budget 해야 한다 — 이 루프는 노드 선언 갱신을 멈춘다.");
                *budget_live = false;
                if cfg.share_label.is_none() {
                    println!("{TAG} 종료 — 갱신할 모델 몫이 없다.");
                    return Some(0);
                }
                println!("{TAG} 모델 몫(label={})은 계속 갱신한다.", cfg.share_label.as_deref().unwrap_or(""));
            }
            Renewed::Failed => return Some(EXIT_RENEW_FAILED),
        }
    }
    if !renew_share(cfg, &now) {
        return Some(EXIT_RENEW_FAILED);
    }
    None
}

/// The label of the declaration at this moment: the loop starts after its own serving's declaration, so it is its own.
/// A missing or unreadable declaration pins nothing (the loop then renews without an expectation).
fn pin_label(node_dir: &str) -> Option<String> {
    let cur = blackbox_session::read_budget(node_dir).ok().flatten()?;
    cur.get("label")?
        .as_str()
        .filter(|label| !label.is_empty())
        .map(str::to_owned)
}

/// The loop proper. Returns the exit code.
pub fn run(cfg: &Cfg, env: &mut dyn Env) -> i32 {
    let label = pin_label(&cfg.node_dir);
    let shown = label.as_deref().unwrap_or("미고정");
    match &cfg.target {
        Target::Pgid { pgid, starttime } => println!(
            "{TAG} 시작 — node_dir={} target=pgid:{pgid} starttime={starttime} ttl={}s interval={}s label={shown}",
            cfg.node_dir, cfg.ttl_s, cfg.interval_s
        ),
        Target::Container(c) => println!(
            "{TAG} 시작 — node_dir={} container={c} ttl={}s interval={}s label={shown}",
            cfg.node_dir, cfg.ttl_s, cfg.interval_s
        ),
    }
    let mut budget_live = true;
    if cfg.once {
        if let Some(code) = renew_or_end(cfg, label.as_deref(), &mut budget_live, env) {
            return code;
        }
        println!("{TAG} --once 완료.");
        return 0;
    }
    loop {
        match env.alive(&cfg.target) {
            Alive::Gone(reason) => {
                match &cfg.target {
                    Target::Pgid { pgid, .. } => println!(
                        "{TAG} 종료 — 표적 프로세스그룹 종료(target=pgid:{pgid} · {reason}). 서빙이 없으면 선언도 유지하지 않는다."
                    ),
                    Target::Container(c) => println!("{TAG} 종료 — 컨테이너 부재({c}). 서빙이 없으면 선언도 유지하지 않는다."),
                }
                println!("{TAG} ⚠ 선언 자체의 회수(clear-budget)는 teardown 진입점이 한다 — 이 루프는 갱신만 멈춘다.");
                return 0;
            }
            // The safe default of an undecidable state is to keep renewing: an expired declaration returns the watchdog
            // to the old rules and can kill a healthy load; the absolute floor protects the host either way.
            Alive::Unknown(_) => println!("{TAG} ⚠ 컨테이너 생사 판정 불가 — 갱신을 계속한다(선언 만료가 더 위험하다). 부재로 접지 않는다."),
            Alive::Yes => {}
        }
        if let Some(code) = renew_or_end(cfg, label.as_deref(), &mut budget_live, env) {
            return code;
        }
        env.sleep(cfg.interval_s);
    }
}

/// The live world: `/proc` (a fixture root in checks), `docker ps` on `PATH`, the real wait.
pub struct RealEnv {
    pub proc_root: PathBuf,
    pub fixed_now: Option<String>,
}

impl Env for RealEnv {
    fn alive(&mut self, target: &Target) -> Alive {
        match target {
            Target::Pgid { pgid, starttime } => {
                match pgid_running(&self.proc_root, pgid, starttime) {
                    Ok(()) => Alive::Yes,
                    Err(why) => Alive::Gone(why),
                }
            }
            Target::Container(name) => container_running(name),
        }
    }

    fn now(&mut self) -> String {
        self.fixed_now
            .clone()
            .unwrap_or_else(|| clock::iso(clock::epoch_secs()))
    }

    fn sleep(&mut self, secs: i64) {
        std::thread::sleep(std::time::Duration::from_secs(secs.max(0) as u64));
    }
}

/// `docker ps --filter name=^NAME$ --filter status=running -q`: an empty answer is absence; a failing query is `Unknown`.
pub fn container_running(name: &str) -> Alive {
    container_running_via(Path::new("docker"), name)
}

/// [`container_running`] with the docker client given (looked up on `PATH` when it has no directory part).
pub fn container_running_via(docker: &Path, name: &str) -> Alive {
    let out = std::process::Command::new(docker)
        .args([
            "ps",
            "--filter",
            &format!("name=^{name}$"),
            "--filter",
            "status=running",
            "-q",
        ])
        .stdin(std::process::Stdio::null())
        .output();
    match out {
        Ok(o) if o.status.success() => {
            if String::from_utf8_lossy(&o.stdout).trim().is_empty() {
                Alive::Gone(String::new())
            } else {
                Alive::Yes
            }
        }
        Ok(o) => {
            let why = format!(
                "docker 조회 실패(rc={}): {}{}",
                o.status.code().unwrap_or(-1),
                String::from_utf8_lossy(&o.stdout),
                String::from_utf8_lossy(&o.stderr)
            );
            eprintln!("{TAG} READ-FAIL {}", why.trim_end());
            Alive::Unknown(why)
        }
        Err(e) => {
            let why = format!("docker 조회 실패: {e}");
            eprintln!("{TAG} READ-FAIL {why}");
            Alive::Unknown(why)
        }
    }
}

/// The fields of `/proc/<pid>/stat` after the command name (which may hold blanks and parentheses, so counting starts
/// after the LAST `)`): state, ppid, pgrp, … start time at index 19.
fn stat_fields(raw: &str) -> Option<Vec<&str>> {
    let rest = raw.rsplit_once(") ")?.1;
    Some(rest.split_whitespace().collect())
}

/// Process-group liveness from `/proc` only (no names): `Ok` = alive, `Err(reason)` = the serving ended — the leader is
/// absent, its start time changed (PID reuse), it is not a group leader, or it is a zombie with no live group member.
pub fn pgid_running(proc_root: &Path, pgid: &str, starttime: &str) -> Result<(), String> {
    let raw = std::fs::read_to_string(proc_root.join(pgid).join("stat"))
        .map_err(|_| format!("리더 pid={pgid} 부재"))?;
    let f = stat_fields(&raw)
        .filter(|f| f.len() >= 20)
        .ok_or_else(|| format!("/proc/{pgid}/stat 판독 불완전"))?;
    if f[19] != starttime {
        return Err(format!(
            "리더 starttime 변경(want={starttime} got={} — PID 재사용)",
            f[19]
        ));
    }
    if f[2] != pgid {
        return Err(format!("pid={pgid} 이 그룹 리더가 아니다(pgrp={})", f[2]));
    }
    if f[0] == "Z" {
        // A zombie leader: the serving is alive while a group member is.
        let member = std::fs::read_dir(proc_root)
            .map_err(|_| "리더 좀비 · 살아 있는 그룹 멤버 0".to_string())?
            .flatten()
            .any(|e| {
                let name = e.file_name();
                let name = name.to_string_lossy();
                digits(&name)
                    && std::fs::read_to_string(e.path().join("stat"))
                        .ok()
                        .is_some_and(|s| {
                            stat_fields(&s)
                                .is_some_and(|g| g.len() > 2 && g[2] == pgid && g[0] != "Z")
                        })
            });
        if !member {
            return Err("리더 좀비 · 살아 있는 그룹 멤버 0".into());
        }
    }
    Ok(())
}

fn self_test() -> i32 {
    let cases: [(&str, bool); 5] = [
        (
            "기본 interval = TTL/4",
            clamp_interval(7200, None) == (1800, false),
        ),
        (
            "interval 하한 60s",
            clamp_interval(7200, Some(1)) == (60, false),
        ),
        (
            "interval 상한 = TTL/2",
            clamp_interval(7200, Some(99999)) == (3600, true),
        ),
        (
            "stat 판독: comm 의 공백·괄호는 마지막 ')' 뒤부터 센다",
            stat_fields("42 (a) b) S 1 42 42").is_some_and(|f| f == ["S", "1", "42", "42"]),
        ),
        (
            "없는 /proc 리더 → 종료",
            pgid_running(Path::new("/nonexistent-proc-root"), "12345", "5").is_err(),
        ),
    ];
    let mut failed = false;
    for (name, ok) in cases {
        println!("{} {name}", if ok { "PASS" } else { "FAIL" });
        failed |= !ok;
    }
    println!("self-test: {}", if failed { "FAIL" } else { "PASS" });
    let _ = std::io::stdout().flush();
    i32::from(failed)
}
