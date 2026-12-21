//! `blackbox_watchdog vram` — the discrete-GPU VRAM watchdog (plan_26120817 D6'''). **라이브 미검증(픽스처 합격만)**:
//! no discrete node has run it yet; the fixtures below are the only evidence.
//!
//! # What it watches and when it trips
//!
//! Per GPU it reads `memory.used/memory.total` (`nvidia-smi --query-gpu=index,uuid,memory.used,memory.total`) and the
//! compute processes (`--query-compute-apps=pid,gpu_uuid,used_memory`), and splits each GPU's process memory into the
//! serving's (the pids of the target: the container's `docker top` pids, or the live members of the native process
//! group) and the rest ("foreign").
//!
//! **Trip rule (b): the serving holds more than its applied budget plus the manifest margin on some GPU.**
//! `serving_used(g) > budget(g) + host_safety.vram_margin_mib`, where `budget(g)` is what the engine log says the
//! serving applied: `ceil(gpu_memory_utilization × memory.total(g))` (`--gmu`, the value the log reports — never a
//! default here) or an explicit per-GPU MiB (`--budget-mib`, e.g. derived from `--kv-cache-memory-bytes` plus the
//! logged non-KV memory). Rule (a), foreign growth, is *observed only* (`FOREIGN-GROWTH` line, no kill).
//!
//! Why (b) and not (a), from vLLM v0.34.0:
//! * The budget is a per-instance cap: `requested_memory = ceil(total_memory × resolved_gpu_memory_utilization)`
//!   (`vllm/v1/worker/utils.py::request_memory`, l.743); `gpu_memory_utilization` "is a per-instance limit, and only
//!   applies to the current vLLM instance" (`vllm/config/cache.py`, field doc l.216-223).
//! * The default on discrete CUDA is a *full* preallocation: unset `gpu_memory_utilization` resolves to 1.0 with the
//!   extensible KV cache (default on CUDA/ROCm) and to 0.92 otherwise (`cache.py::resolved_gpu_memory_utilization`
//!   l.495-501, `DEFAULT_GPU_MEMORY_UTILIZATION = 0.92` l.186); the extensible cache commits its pages after warmup from
//!   "the memory actually free after CUDA graph capture" (`cache.py`, `enable_extensible_kv_cache` doc). A device-level
//!   threshold (used ≥ total − x) would therefore trip on every normal serve. Rule (b) cannot: with gmu = 1.0 the budget
//!   is the whole card, which the process cannot exceed; with 0.92 the serving stays at its budget.
//! * CUDA graphs and activations are inside the budget in v0.34.0 (`available_kv_cache_memory_bytes = requested_memory −
//!   non_kv_cache_memory − cudagraph_memory_estimate`, `vllm/v1/worker/gpu_worker.py` l.776-779) but are estimates:
//!   vLLM itself notes "the memory profiling may slightly underestimate the memory consumption" and pads 150 MiB
//!   (`gpu_worker.py` l.1132-1135). The manifest margin absorbs that error (and allocator fragmentation); it is a node
//!   fact (`host_safety.vram_margin_mib`, human-approved), never a constant here.
//! * The teardown kills the serving, so the trip must point at the serving: a serving above its own cap is the culprit
//!   (it starves a co-resident instance that relies on the per-instance limit). Foreign growth makes the serving the
//!   *victim* — vLLM documents that it does not measure "other processes sharing the GPU (including ones that allocate
//!   after vLLM has started)" (`cache.py` l.228-233) — so killing it would punish the wrong process; it is logged.
//!
//! # Rule (d): device level, where no per-process accounting exists (WSL2 / WDDM · 2026-12-14)
//!
//! On WSL2 the driver reports every compute process as `[N/A]` and the reported pid is the container-namespace pid, so
//! rule (b) cannot attribute anything (live P2 finding, `docs/testlog/testlog_26121407_GMU캠페인_P2_VRAM워치독_무장판정.md`).
//! When every row of the arming read is `[N/A]` ([`Accounting::DeviceOnly`]) the watchdog arms rule (d) instead: the
//! device-wide `memory.used ≥ memory.total − host_safety.vram_device_headroom_mib` for [`device_trip_polls`] polls in a
//! row kills the target. A foreign process cannot be told apart there (a Windows-side app counts), so every line carries
//! `attribution=device-level(per-process [N/A]) cause_attribution=unknown(device-level)`. The headroom is read only when
//! rule (d) arms and has no default (exit 2 without it). A mixed answer (some rows numbers) stays a read error. The
//! watchdog reads only what WSL exposes inside it (`/usr/lib/wsl/lib/nvidia-smi`); it never reads the Windows side.
//!
//! # Inputs (no defaults)
//!
//! `--manifest` (must say `gpu_memory_model: discrete`; `host_safety.vram_margin_mib` + `vram_margin_source` are read by
//! the single owner `role_contract::host_safety_floor`), `--gmu G | --budget-mib B` with `--budget-source TEXT` (the
//! engine-log provenance), and the target: `<name_filter|@vllm>` or `--pgid N --starttime S`. A unified manifest, an
//! unknown memory model or a missing margin is a usage error (exit 2) — the watchdog does not arm. An unreadable or
//! unparsable `nvidia-smi` answer at arming refuses to arm (exit 1); while armed it is a loud `READ-FAIL` line and that
//! poll is not judged (never a silent pass).
//!
//! # Teardown
//!
//! The one of `mem_watchdog`: `daemon::docker_kill` on the filter's containers, or `mem_watchdog::kill_pgid_at`
//! (TERM → grace → KILL, start-time guarded) on the process group.
//!
//! Exit codes: 0 = pgid target gone / help / self-test pass · 1 = arming refused at run time, self-test fail · 2 = usage
//! or manifest input error · 128+N = stopped by signal N.
use super::{daemon, mem_watchdog as mw, target};
use clap::{Arg, ArgAction, Command};
use role_contract::host_safety_floor as floor;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

const P: &str = "[vram-watchdog]";
const QUERY_GPU: &str = "--query-gpu=index,uuid,memory.used,memory.total";
const QUERY_APPS: &str = "--query-compute-apps=pid,gpu_uuid,used_memory";

/// One GPU row of `--query-gpu=index,uuid,memory.used,memory.total` (MiB, `nounits`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Gpu {
    pub index: u32,
    pub uuid: String,
    pub used_mib: u64,
    pub total_mib: u64,
}

/// One compute process row of `--query-compute-apps=pid,gpu_uuid,used_memory` (MiB).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct App {
    pub pid: u32,
    pub gpu_uuid: String,
    pub used_mib: u64,
}

fn fields(line: &str, n: usize, what: &str) -> Result<Vec<String>, String> {
    let f: Vec<String> = line.split(',').map(|s| s.trim().to_string()).collect();
    if f.len() != n {
        return Err(format!(
            "{what}: 열 {n} 개가 아니다({}개) [{line}]",
            f.len()
        ));
    }
    Ok(f)
}

fn number(v: &str, what: &str, line: &str) -> Result<u64, String> {
    v.parse::<u64>()
        .map_err(|e| format!("{what} 판독 실패 [{v}] ({e}) — 행 [{line}]"))
}

/// Parses the `--query-gpu` answer. `[N/A]` totals (a unified device) and an empty answer are errors.
pub fn parse_gpus(text: &str) -> Result<Vec<Gpu>, String> {
    let mut out = Vec::new();
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let f = fields(line, 4, "query-gpu")?;
        let total_mib = number(&f[3], "memory.total", line)?;
        if total_mib == 0 {
            return Err(format!("memory.total 이 0 — 행 [{line}]"));
        }
        out.push(Gpu {
            index: number(&f[0], "index", line)? as u32,
            uuid: f[1].clone(),
            used_mib: number(&f[2], "memory.used", line)?,
            total_mib,
        });
    }
    if out.is_empty() {
        return Err("query-gpu 응답에 GPU 행이 없다".into());
    }
    Ok(out)
}

/// Parses the `--query-compute-apps` answer. An empty answer is a valid "no compute process"; an `[N/A]` memory
/// (no per-process accounting) is an error, because attribution is the whole rule.
pub fn parse_apps(text: &str) -> Result<Vec<App>, String> {
    let mut out = Vec::new();
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if line.starts_with("No running") {
            continue;
        }
        let f = fields(line, 3, "query-compute-apps")?;
        out.push(App {
            pid: number(&f[0], "pid", line)? as u32,
            gpu_uuid: f[1].clone(),
            used_mib: number(&f[2], "used_memory", line)?,
        });
    }
    Ok(out)
}

/// How the host accounts GPU memory per process.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Accounting {
    /// Per-process `used_memory` is readable: rule (b) attributes memory to the serving.
    PerProcess(Vec<App>),
    /// Every compute process reads `[N/A]` (WDDM: WSL2 reports no per-process GPU memory, 2026-12-14 P2 testlog): only
    /// the device total is observable, so only the device-level rule (d) can arm.
    DeviceOnly,
}

/// Parses the `--query-compute-apps` answer into its accounting mode. All rows `[N/A]` = [`Accounting::DeviceOnly`]; any
/// other shape is [`parse_apps`]'s (a mixed answer, where some rows are numbers, stays an error).
pub fn parse_accounting(text: &str) -> Result<Accounting, String> {
    let rows: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with("No running"))
        .collect();
    let na = |l: &str| fields(l, 3, "query-compute-apps").is_ok_and(|f| f[2] == "[N/A]");
    if !rows.is_empty() && rows.iter().all(|l| na(l)) {
        return Ok(Accounting::DeviceOnly);
    }
    parse_apps(text).map(Accounting::PerProcess)
}

/// The WSL2 GPU paravirtualization node (WDDM): a WSL-internal fact. Its presence means per-process GPU memory is never
/// attributable here, whatever one `--query-compute-apps` sample says. `VRAMWATCH_WDDM_NODE` overrides the path (test seam).
pub const WDDM_NODE: &str = "/dev/dxg";

/// The accounting mode from the host fact and the process list. A WDDM host is device-level even when the list is
/// empty: WSL2 answered an empty list for a live serve (2026-12-14 GMU ladder, cell 0.88 stage 2) and rule (b) then read
/// serving=0 for the whole run — no protection. Without the node the list decides as [`parse_accounting`] does.
pub fn select_accounting(wddm_node: bool, apps_text: &str) -> Result<Accounting, String> {
    if wddm_node {
        return Ok(Accounting::DeviceOnly);
    }
    parse_accounting(apps_text)
}

/// The GPUs whose device-wide `memory.used` reaches `memory.total − headroom` (rule d — no attribution exists).
pub fn device_over(gpus: &[Gpu], headroom_mib: u64) -> Vec<u32> {
    gpus.iter()
        .filter(|g| g.used_mib >= g.total_mib.saturating_sub(headroom_mib))
        .map(|g| g.index)
        .collect()
}

/// Consecutive over-ceiling polls before rule (d) trips: the blackbox debounce `debounce_polls`, derived from its single
/// owner `blackbox_eta::DEFAULTS` (never copied).
pub fn device_trip_polls() -> u32 {
    crate::blackbox_eta::DEFAULTS
        .iter()
        .find_map(|(k, v)| match (*k, v) {
            ("debounce_polls", crate::blackbox_eta::D::F(f)) => Some(*f as u32),
            ("debounce_polls", crate::blackbox_eta::D::I(i)) => Some(*i as u32),
            _ => None,
        })
        .expect("blackbox_eta::DEFAULTS names debounce_polls")
}

/// The over-ceiling streak of rule (d): a poll under the ceiling resets it; an unread poll leaves it (see the loop).
#[derive(Debug, Default)]
pub struct DeviceStreak {
    n: u32,
}

impl DeviceStreak {
    /// Records one judged poll; true when the streak reaches [`device_trip_polls`].
    pub fn step(&mut self, over: bool) -> bool {
        self.n = if over { self.n + 1 } else { 0 };
        self.n >= device_trip_polls()
    }
}

/// The applied budget the engine log reports.
#[derive(Clone, Debug, PartialEq)]
pub enum Budget {
    /// `gpu_memory_utilization` as applied: the per-GPU budget is `ceil(gmu × memory.total)`.
    Gmu(f64),
    /// An explicit per-GPU MiB (e.g. derived from `--kv-cache-memory-bytes`).
    Mib(u64),
}

impl Budget {
    pub fn mib(&self, total_mib: u64) -> u64 {
        match self {
            Budget::Gmu(g) => (g * total_mib as f64).ceil() as u64,
            Budget::Mib(m) => *m,
        }
    }
}

/// One GPU as judged.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reading {
    pub index: u32,
    pub uuid: String,
    pub total_mib: u64,
    pub serving_mib: u64,
    pub foreign_mib: u64,
    pub budget_mib: u64,
}

/// The verdict of one poll.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Verdict {
    pub readings: Vec<Reading>,
    /// GPUs where the serving exceeds budget + margin (rule b — kill).
    pub over_budget: Vec<u32>,
    /// GPUs where foreign memory grew by more than the margin since the baseline (rule a — observed only).
    pub foreign_growth: Vec<(u32, u64)>,
}

impl Verdict {
    pub fn trip(&self) -> bool {
        !self.over_budget.is_empty()
    }
}

/// The pure judgement: per GPU, the serving's and the foreign process memory, rule (b) and the rule (a) observation.
pub fn judge(
    gpus: &[Gpu],
    apps: &[App],
    serving: &BTreeSet<u32>,
    budget: &Budget,
    margin_mib: u64,
    foreign_baseline: &BTreeMap<String, u64>,
) -> Verdict {
    let mut readings = Vec::new();
    let mut over_budget = Vec::new();
    let mut foreign_growth = Vec::new();
    for g in gpus {
        let (mut serving_mib, mut foreign_mib) = (0u64, 0u64);
        for a in apps.iter().filter(|a| a.gpu_uuid == g.uuid) {
            if serving.contains(&a.pid) {
                serving_mib += a.used_mib;
            } else {
                foreign_mib += a.used_mib;
            }
        }
        let budget_mib = budget.mib(g.total_mib);
        if serving_mib > budget_mib.saturating_add(margin_mib) {
            over_budget.push(g.index);
        }
        if let Some(base) = foreign_baseline.get(&g.uuid) {
            let grew = foreign_mib.saturating_sub(*base);
            if grew > margin_mib {
                foreign_growth.push((g.index, grew));
            }
        }
        readings.push(Reading {
            index: g.index,
            uuid: g.uuid.clone(),
            total_mib: g.total_mib,
            serving_mib,
            foreign_mib,
            budget_mib,
        });
    }
    Verdict {
        readings,
        over_budget,
        foreign_growth,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Cfg {
    pub filter: String,
    pub container_id: Option<String>,
    pub strict: bool,
    pub kind: mw::Kind,
    pub budget: Budget,
    pub budget_source: String,
    pub margin_mib: u64,
    pub margin_source: String,
    /// Rule (d)'s `host_safety.vram_device_headroom_mib` and source; the error is kept and raised only if rule (d) arms.
    pub device_headroom: Result<(u64, String), String>,
    pub interval_s: u64,
    pub hb_sec: i64,
    pub grace_s: u64,
    pub docker: String,
    pub nvidia_smi: String,
    pub proc_dir: PathBuf,
    /// The WDDM node whose presence selects rule (d) ([`WDDM_NODE`] unless `VRAMWATCH_WDDM_NODE` says otherwise).
    pub wddm_node: PathBuf,
}

fn usage(msg: &str) -> i32 {
    eprintln!("{P} FAIL: {msg} (사용: blackbox_watchdog vram --manifest <manifest.yaml> (--gmu <G> | --budget-mib <B>) --budget-source <엔진로그 출처> [--interval-s <I>] (<name_filter|@vllm> | --pgid <N> --starttime <S>) | --self-test)");
    2
}

fn cli() -> Command {
    Command::new("vram")
        .about("discrete 전용 VRAM 워치독 — 서빙 프로세스의 GPU 메모리가 적용 예산 + manifest 여유를 넘으면 서빙을 죽인다(라이브 미검증 · 픽스처 합격만)")
        .disable_version_flag(true)
        .arg(Arg::new("filter").index(1).value_name("name_filter|@vllm"))
        .arg(Arg::new("container_id").long("container-id").value_name("FULL_DOCKER_ID"))
        .arg(Arg::new("strict").long("strict").action(ArgAction::SetTrue))
        .arg(Arg::new("manifest").long("manifest").value_name("PATH"))
        .arg(Arg::new("gmu").long("gmu").value_name("G"))
        .arg(Arg::new("budget_mib").long("budget-mib").value_name("B"))
        .arg(Arg::new("budget_source").long("budget-source").value_name("TEXT"))
        .arg(Arg::new("interval_s").long("interval-s").value_name("I"))
        .arg(Arg::new("pgid").long("pgid").value_name("N"))
        .arg(Arg::new("starttime").long("starttime").value_name("S"))
        .arg(Arg::new("self_test").long("self-test").action(ArgAction::SetTrue).help("픽스처 자체검사(부수효과 없음)"))
}

fn env_int(name: &str, default: i64) -> i64 {
    std::env::var(name)
        .ok()
        .and_then(|v| v.trim().parse::<i64>().ok())
        .filter(|v| *v >= 0)
        .unwrap_or(default)
}

/// The budget arguments: exactly one of `--gmu` (0 < G ≤ 1) and `--budget-mib` (> 0), plus a non-empty source.
pub fn budget_from(
    gmu: Option<&str>,
    mib: Option<&str>,
    source: Option<&str>,
) -> Result<(Budget, String), String> {
    let source = source
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or("--budget-source 필수 — 적용 예산의 엔진 로그 출처를 적어라")?
        .to_string();
    let budget = match (gmu, mib) {
        (Some(g), None) => {
            let v: f64 = g
                .parse()
                .map_err(|e| format!("--gmu 판독 실패 [{g}] ({e})"))?;
            if !(v > 0.0 && v <= 1.0) {
                return Err(format!("--gmu 는 0 < G ≤ 1 이어야 한다(got={g})"));
            }
            Budget::Gmu(v)
        }
        (None, Some(m)) => {
            let v: u64 = m
                .parse()
                .map_err(|e| format!("--budget-mib 판독 실패 [{m}] ({e})"))?;
            if v == 0 {
                return Err("--budget-mib 는 양의 정수여야 한다".into());
            }
            Budget::Mib(v)
        }
        _ => return Err(
            "--gmu 와 --budget-mib 중 정확히 하나가 필요하다(엔진 로그의 적용 예산 · 기본값 없음)"
                .into(),
        ),
    };
    Ok((budget, source))
}

/// The configuration of an invocation (`None` = `--self-test`), or the exit code of a usage error (already printed).
pub fn parse(argv: &[String]) -> Result<Option<Cfg>, i32> {
    let m = match cli()
        .try_get_matches_from(std::iter::once("vram".to_string()).chain(argv.iter().cloned()))
    {
        Ok(m) => m,
        Err(e) => {
            let code = if e.use_stderr() { 2 } else { 0 };
            let _ = e.print();
            return Err(code);
        }
    };
    let get = |k: &str| m.get_one::<String>(k).map(String::as_str);
    if m.get_flag("self_test") {
        return Ok(None);
    }
    let Some(manifest_path) = get("manifest").filter(|p| !p.is_empty()) else {
        return Err(usage("--manifest 필수 — gpu_memory_model·host_safety.vram_margin_mib 는 manifest 에서만 읽는다"));
    };
    let manifest = std::fs::read(manifest_path)
        .map_err(|e| format!("{manifest_path} 판독 실패: {e}"))
        .and_then(|b| {
            agent_runtime_support::yaml::from_slice(&b)
                .map_err(|e| format!("{manifest_path} YAML 판독 실패: {e}"))
        });
    let device_headroom = manifest
        .as_ref()
        .map_err(Clone::clone)
        .and_then(floor::read_vram_device_headroom_mib);
    let inputs = manifest.and_then(|v| floor::read_vram_watchdog_inputs(&v));
    let inputs = match inputs {
        Ok(Some(i)) => i,
        Ok(None) => {
            return Err(usage(
                "manifest gpu_memory_model=unified — VRAM 워치독은 discrete 전용이다(미적용 · 무장하지 않는다)",
            ))
        }
        Err(e) => return Err(usage(&e)),
    };
    let (budget, budget_source) =
        budget_from(get("gmu"), get("budget_mib"), get("budget_source")).map_err(|e| usage(&e))?;
    let interval_s = match get("interval_s") {
        None => 1,
        Some(i) => match i.parse::<u64>() {
            Ok(v) if v > 0 => v,
            _ => {
                return Err(usage(&format!(
                    "--interval-s 는 양의 정수여야 한다(got=[{i}])"
                )))
            }
        },
    };
    let pgid_given = m.contains_id("pgid") || m.contains_id("starttime");
    let container_id = match get("container_id") {
        Some(id)
            if !pgid_given
                && id.len() == 64
                && id
                    .bytes()
                    .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()) =>
        {
            Some(id.to_owned())
        }
        Some(_) => {
            return Err(usage(
                "--container-id requires a full lowercase Docker ID and container mode",
            ))
        }
        None => None,
    };
    let (filter, kind) = if pgid_given {
        if m.contains_id("filter") {
            return Err(usage(
                "컨테이너 필터(위치 인자)와 pgid 표적은 결합할 수 없다",
            ));
        }
        let pgid = get("pgid")
            .and_then(|s| s.parse::<i32>().ok())
            .filter(|p| *p > 1)
            .ok_or_else(|| usage("--pgid 는 1 보다 큰 정수여야 한다"))?;
        let st = get("starttime")
            .filter(|s| {
                !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) && !s.starts_with('0')
            })
            .ok_or_else(|| usage("--starttime 필수(선행 0 없는 정수 · PID 재사용 가드)"))?;
        (
            format!("pgid:{pgid}"),
            mw::Kind::Pgid {
                pgid,
                starttime: st.to_string(),
            },
        )
    } else {
        let filter = get("filter")
            .filter(|s| !s.is_empty())
            .unwrap_or(target::DEFAULT_FILTER)
            .to_string();
        (filter, mw::Kind::Container)
    };
    Ok(Some(Cfg {
        filter,
        container_id,
        strict: m.get_flag("strict"),
        kind,
        budget,
        budget_source,
        margin_mib: inputs.vram_margin_mib,
        margin_source: inputs.vram_margin_source,
        device_headroom,
        interval_s,
        hb_sec: env_int("VRAMWATCH_HEARTBEAT_SEC", 15),
        grace_s: env_int("VRAMWATCH_PGID_GRACE_S", 2) as u64,
        docker: "docker".into(),
        nvidia_smi: "nvidia-smi".into(),
        proc_dir: PathBuf::from("/proc"),
        wddm_node: PathBuf::from(
            std::env::var("VRAMWATCH_WDDM_NODE").unwrap_or_else(|_| WDDM_NODE.to_string()),
        ),
    }))
}

/// One `nvidia-smi` read, parsed.
fn read(cfg: &Cfg) -> Result<(Vec<Gpu>, Vec<App>), String> {
    let gpus = parse_gpus(&daemon::nvidia_smi_query(&cfg.nvidia_smi, QUERY_GPU)?)?;
    let apps = parse_apps(&daemon::nvidia_smi_query(&cfg.nvidia_smi, QUERY_APPS)?)?;
    Ok((gpus, apps))
}

/// The serving's pids and, in container mode, its container ids (the kill list).
fn serving(cfg: &Cfg) -> Result<(BTreeSet<u32>, Vec<String>), String> {
    match &cfg.kind {
        mw::Kind::Pgid { pgid, .. } => Ok((
            mw::group_live_pids(&cfg.proc_dir, *pgid)
                .into_iter()
                .map(|p| p as u32)
                .collect(),
            Vec::new(),
        )),
        mw::Kind::Container => {
            let ids: Vec<String> = if let Some(id) = &cfg.container_id {
                vec![id.clone()]
            } else {
                daemon::targets(&cfg.docker, &cfg.filter)
                    .into_iter()
                    .map(|t| t.id)
                    .collect()
            };
            let mut pids = BTreeSet::new();
            for id in &ids {
                pids.extend(daemon::container_pids(&cfg.docker, id)?);
            }
            if cfg.container_id.is_some() && pids.is_empty() {
                return Err("exact target container has no observable processes".into());
            }
            Ok((pids, ids))
        }
    }
}

fn foreign_of(v: &Verdict) -> BTreeMap<String, u64> {
    v.readings
        .iter()
        .map(|r| (r.uuid.clone(), r.foreign_mib))
        .collect()
}

fn readings_text(v: &Verdict) -> String {
    v.readings
        .iter()
        .map(|r| {
            format!(
                "gpu{}:serving={}MiB/budget={}MiB/foreign={}MiB/total={}MiB",
                r.index, r.serving_mib, r.budget_mib, r.foreign_mib, r.total_mib
            )
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn watch(cfg: &Cfg, baseline: BTreeMap<String, u64>) -> i32 {
    let mut last_hb: i64 = 0;
    loop {
        if let Some((code, _)) = daemon::stop_requested() {
            return code;
        }
        if let mw::Kind::Pgid { pgid, starttime } = &cfg.kind {
            if let mw::TargetState::Gone(why) | mw::TargetState::Mismatch(why) =
                mw::target_state(&cfg.proc_dir, *pgid, starttime)
            {
                println!(
                    "{P} 표적 종료 target_kind=pgid pgid={pgid} — {why} {}",
                    daemon::ts()
                );
                return 0;
            }
        }
        let polled = read(cfg).and_then(|(g, a)| serving(cfg).map(|(s, ids)| (g, a, s, ids)));
        let (gpus, apps, pids, ids) = match polled {
            Ok(x) => x,
            Err(e) => {
                println!(
                    "{P} READ-FAIL {e} — 이 폴은 판정하지 않는다(통과 아님) {}",
                    daemon::ts()
                );
                if cfg.strict {
                    eprintln!("{P} FAIL: strict guard lost visibility");
                    return 1;
                }
                daemon::sleep_secs(cfg.interval_s as f64);
                continue;
            }
        };
        let v = judge(&gpus, &apps, &pids, &cfg.budget, cfg.margin_mib, &baseline);
        let now = super::clock::epoch_secs() as i64;
        // The foreign baseline stays the arming read: rule (a) is growth since arming, said at each heartbeat.
        if cfg.hb_sec > 0 && now - last_hb >= cfg.hb_sec {
            println!("{P} HB {} {}", readings_text(&v), daemon::ts());
            for (idx, grew) in &v.foreign_growth {
                println!("{P} FOREIGN-GROWTH gpu{idx} +{grew}MiB(무장 이후) > margin {}MiB — 서빙은 피해자다: 관측만(사살 ✗) {}", cfg.margin_mib, daemon::ts());
            }
            last_hb = now;
        }
        if v.trip() {
            println!(
                "{P} TRIP serving > budget+margin({}MiB) on gpu{:?} · {} · budget_source={} {}",
                cfg.margin_mib,
                v.over_budget,
                readings_text(&v),
                cfg.budget_source,
                daemon::ts()
            );
            if kill_targets(cfg, &ids) {
                return 0;
            }
        }
        daemon::sleep_secs(cfg.interval_s as f64);
    }
}

/// The teardown both rules share: the pgid at its start time, or the container ids by `docker kill`. True when the pgid
/// target is already gone (the watch ends).
fn kill_targets(cfg: &Cfg, ids: &[String]) -> bool {
    match &cfg.kind {
        mw::Kind::Pgid { pgid, starttime } => {
            match mw::kill_pgid_at(P, &cfg.proc_dir, cfg.grace_s, *pgid, starttime) {
                0 | 4 => {}
                3 => return true,
                _ => eprintln!(
                    "{P} KILL-FAILED target_kind=pgid pgid={pgid} — 방어가 성립하지 않았다 {}",
                    daemon::ts()
                ),
            }
        }
        mw::Kind::Container => {
            let (rc, out) = daemon::docker_kill(&cfg.docker, ids);
            for l in out.lines() {
                println!("{P} {l}");
            }
            if rc == 0 && cfg.container_id.is_some() {
                return true;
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
    false
}

/// The rule (d) attribution note every device-level line carries: no per-process accounting exists on this host.
const DEVICE_ATTRIBUTION: &str =
    "attribution=device-level(per-process [N/A]) cause_attribution=unknown(device-level)";

fn device_text(gpus: &[Gpu], headroom_mib: u64) -> String {
    gpus.iter()
        .map(|g| {
            format!(
                "gpu{}:used={}MiB/ceiling={}MiB/total={}MiB",
                g.index,
                g.used_mib,
                g.total_mib.saturating_sub(headroom_mib),
                g.total_mib
            )
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Rule (d): the device-wide `memory.used` at or over `memory.total − headroom` for [`device_trip_polls`] polls in a row kills
/// the target. Foreign growth cannot be told apart here (a Windows-side app counts too) and the line says so. An unread
/// poll is not judged and leaves the streak as it was.
fn watch_device(cfg: &Cfg, headroom_mib: u64) -> i32 {
    let (mut last_hb, mut streak) = (0i64, DeviceStreak::default());
    loop {
        if let Some((code, _)) = daemon::stop_requested() {
            return code;
        }
        if let mw::Kind::Pgid { pgid, starttime } = &cfg.kind {
            if let mw::TargetState::Gone(why) | mw::TargetState::Mismatch(why) =
                mw::target_state(&cfg.proc_dir, *pgid, starttime)
            {
                println!(
                    "{P} 표적 종료 target_kind=pgid pgid={pgid} — {why} {}",
                    daemon::ts()
                );
                return 0;
            }
        }
        if cfg.container_id.is_some() && serving(cfg).is_err() {
            return 1;
        }
        let gpus = match daemon::nvidia_smi_query(&cfg.nvidia_smi, QUERY_GPU)
            .and_then(|t| parse_gpus(&t))
        {
            Ok(g) => g,
            Err(e) => {
                if cfg.strict {
                    eprintln!("{P} FAIL: {e}");
                    return 1;
                }
                println!(
                    "{P} READ-FAIL {e} — 이 폴은 판정하지 않는다(통과 아님) {}",
                    daemon::ts()
                );
                daemon::sleep_secs(cfg.interval_s as f64);
                continue;
            }
        };
        let over = device_over(&gpus, headroom_mib);
        let now = super::clock::epoch_secs() as i64;
        if cfg.hb_sec > 0 && now - last_hb >= cfg.hb_sec {
            println!(
                "{P} HB device {} {}",
                device_text(&gpus, headroom_mib),
                daemon::ts()
            );
            last_hb = now;
        }
        if streak.step(!over.is_empty()) {
            println!(
                "{P} TRIP device used >= total-headroom({headroom_mib}MiB) for {} polls on gpu{over:?} · {} · {DEVICE_ATTRIBUTION} {}",
                device_trip_polls(),
                device_text(&gpus, headroom_mib),
                daemon::ts()
            );
            let ids: Vec<String> = match &cfg.kind {
                mw::Kind::Container if cfg.container_id.is_some() => {
                    cfg.container_id.iter().cloned().collect()
                }
                mw::Kind::Container => daemon::targets(&cfg.docker, &cfg.filter)
                    .into_iter()
                    .map(|t| t.id)
                    .collect(),
                mw::Kind::Pgid { .. } => Vec::new(),
            };
            if kill_targets(cfg, &ids) {
                return 0;
            }
            streak = DeviceStreak::default();
        }
        daemon::sleep_secs(cfg.interval_s as f64);
    }
}

// ── fixtures (the self-test and the unit tests share them) ──────────────────────────────────────────────────────────

/// A 32 GiB discrete card (the numbers are fixture values, not a node's).
pub const FX_GPU_TOTAL: u64 = 32_607;
pub const FX_MARGIN: u64 = 1_024;

pub fn fx_gpus(used: u64) -> String {
    format!("0, GPU-aaaa, {used}, {FX_GPU_TOTAL}\n")
}

pub fn fx_apps(rows: &[(u32, u64)]) -> String {
    rows.iter()
        .map(|(pid, mib)| format!("{pid}, GPU-aaaa, {mib}\n"))
        .collect()
}

/// (label, gpu text, apps text, serving pids, budget, foreign baseline, expect trip, expect foreign growth).
type Case = (
    &'static str,
    String,
    String,
    Vec<u32>,
    Budget,
    Option<u64>,
    bool,
    bool,
);

pub fn fixture_cases() -> Vec<Case> {
    let full = FX_GPU_TOTAL - 300; // the extensible KV cache commits what is free after graph capture
    let g92 = Budget::Gmu(0.92).mib(FX_GPU_TOTAL);
    vec![
        (
            "정상 전량 선할당(gmu 1.0 · extensible KV) = 비발동",
            fx_gpus(full + 200),
            fx_apps(&[(100, full), (101, 0)]),
            vec![100, 101],
            Budget::Gmu(1.0),
            None,
            false,
            false,
        ),
        (
            "정상 선할당(gmu 0.92) + CUDA graph 오차 < 여유 = 비발동",
            fx_gpus(g92 + 500),
            fx_apps(&[(100, g92 + 400)]),
            vec![100],
            Budget::Gmu(0.92),
            None,
            false,
            false,
        ),
        (
            "예산(gmu 0.5) + 여유 초과 = 발동",
            fx_gpus(20_000),
            fx_apps(&[(100, Budget::Gmu(0.5).mib(FX_GPU_TOTAL) + FX_MARGIN + 1)]),
            vec![100],
            Budget::Gmu(0.5),
            None,
            true,
            false,
        ),
        (
            "명시 예산(--budget-mib) + 여유 초과 = 발동",
            fx_gpus(16_000),
            fx_apps(&[(100, 12_000 + FX_MARGIN + 1)]),
            vec![100],
            Budget::Mib(12_000),
            None,
            true,
            false,
        ),
        (
            "명시 예산 경계(= 예산+여유) = 비발동",
            fx_gpus(16_000),
            fx_apps(&[(100, 12_000 + FX_MARGIN)]),
            vec![100],
            Budget::Mib(12_000),
            None,
            false,
            false,
        ),
        (
            "타 프로세스 증가 = 관측만(서빙 사살 ✗)",
            fx_gpus(30_000),
            fx_apps(&[(100, 15_000), (200, 9_000)]),
            vec![100],
            Budget::Mib(16_000),
            Some(2_000),
            false,
            true,
        ),
    ]
}

fn run_case(c: &Case) -> Result<Verdict, String> {
    let (_, gpus, apps, pids, budget, base, _, _) = c;
    let gpus = parse_gpus(gpus)?;
    let apps = parse_apps(apps)?;
    let pids: BTreeSet<u32> = pids.iter().copied().collect();
    let baseline: BTreeMap<String, u64> = base
        .map(|b| ("GPU-aaaa".to_string(), b))
        .into_iter()
        .collect();
    Ok(judge(&gpus, &apps, &pids, budget, FX_MARGIN, &baseline))
}

/// nvidia-smi answers that must be errors, never a pass: (label, gpu text, apps text).
pub const UNPARSABLE: [(&str, &str, &str); 5] = [
    (
        "unified 장치(memory.total [N/A])",
        "0, GPU-aaaa, [N/A], [N/A]\n",
        "",
    ),
    ("빈 GPU 응답", "", ""),
    ("열 누락", "0, GPU-aaaa, 100\n", ""),
    (
        "프로세스 메모리 [N/A]",
        "0, GPU-aaaa, 100, 32607\n",
        "100, GPU-aaaa, [N/A]\n",
    ),
    (
        "쓰레기 텍스트",
        "NVIDIA-SMI has failed because it couldn't communicate with the NVIDIA driver\n",
        "",
    ),
];

/// Manifests the reader must refuse (fail-closed) or report not applicable.
pub const MANIFESTS: [(&str, &str, Option<bool>); 4] = [
    ("discrete + 여유 기입 = 무장", "gpu_memory_model: discrete\nhost_safety:\n  vram_margin_mib: 1024\n  vram_margin_source: \"fixture\"\n", Some(true)),
    ("unified = 미적용", "gpu_memory_model: unified\n", Some(false)),
    ("discrete + 여유 __REQUIRED__ = 거부", "gpu_memory_model: discrete\nhost_safety:\n  vram_margin_mib: __REQUIRED__\n  vram_margin_source: \"underivable(x)\"\n", None),
    ("gpu_memory_model 부재 = 거부", "host_safety:\n  vram_margin_mib: 1024\n  vram_margin_source: \"fixture\"\n", None),
];

fn manifest_outcome(text: &str) -> Option<bool> {
    let v = agent_runtime_support::yaml::from_str(text).ok()?;
    match floor::read_vram_watchdog_inputs(&v) {
        Ok(Some(_)) => Some(true),
        Ok(None) => Some(false),
        Err(_) => None,
    }
}

/// The fixture self-check: trip rule, parsers, manifest gate. No process, container or file is touched.
pub fn self_test() -> i32 {
    let mut fails = 0;
    let mut chk = |label: String, ok: bool| {
        println!("  [{}] {label}", if ok { "PASS" } else { "FAIL" });
        fails += usize::from(!ok);
    };
    for c in fixture_cases() {
        let ok = run_case(&c).is_ok_and(|v| v.trip() == c.6 && v.foreign_growth.is_empty() != c.7);
        chk(format!("판정: {}", c.0), ok);
    }
    for (label, gpus, apps) in UNPARSABLE {
        chk(
            format!("판독 오류 = 오류(통과 ✗): {label}"),
            parse_gpus(gpus).and_then(|_| parse_apps(apps)).is_err(),
        );
    }
    for (label, text, want) in MANIFESTS {
        chk(format!("manifest: {label}"), manifest_outcome(text) == want);
    }
    chk(
        "규칙(d): 프로세스 메모리 전 행 [N/A] = 장치 단위 모드 · 섞인 응답 = 오류".into(),
        parse_accounting("175, GPU-aaaa, [N/A]\n") == Ok(Accounting::DeviceOnly)
            && parse_accounting("100, GPU-aaaa, 2000\n175, GPU-aaaa, [N/A]\n").is_err(),
    );
    chk(
        "규칙(d): WDDM 노드가 있으면 빈 프로세스 목록이어도 장치 단위 모드 · 노드 없으면 빈 목록 = 프로세스 모드".into(),
        select_accounting(true, "") == Ok(Accounting::DeviceOnly)
            && select_accounting(false, "") == Ok(Accounting::PerProcess(vec![])),
    );
    chk(
        "규칙(d): 상한(total−headroom) 도달 = 초과 · 한 칸 아래 = 비초과".into(),
        parse_gpus(&fx_gpus(FX_GPU_TOTAL - FX_MARGIN))
            .is_ok_and(|g| device_over(&g, FX_MARGIN) == vec![0])
            && parse_gpus(&fx_gpus(FX_GPU_TOTAL - FX_MARGIN - 1))
                .is_ok_and(|g| device_over(&g, FX_MARGIN).is_empty()),
    );
    chk(
        format!(
            "규칙(d): 연속 {}폴에서만 발동(중간 미달은 연속을 끊는다)",
            device_trip_polls()
        ),
        {
            let mut s = DeviceStreak::default();
            let n = device_trip_polls();
            let early = (1..n).any(|_| s.step(true));
            let reset = s.step(false);
            let late = (1..n).any(|_| s.step(true));
            !early && !reset && !late && s.step(true)
        },
    );
    chk(
        "예산 인자 누락 = 오류".into(),
        budget_from(None, None, Some("x")).is_err()
            && budget_from(Some("0.9"), None, None).is_err(),
    );
    println!(
        "{P} self-test: {} (라이브 미검증 · 픽스처 합격만)",
        if fails == 0 { "PASS" } else { "FAIL" }
    );
    i32::from(fails != 0)
}

/// Entry of `blackbox_watchdog vram` (argv after the sub-command).
pub fn main_with(argv: Vec<String>) -> i32 {
    let cfg = match parse(&argv) {
        Ok(Some(c)) => c,
        Ok(None) => return self_test(),
        Err(code) => return code,
    };
    if let mw::Kind::Pgid { pgid, starttime } = &cfg.kind {
        if let mw::TargetState::Gone(why) | mw::TargetState::Mismatch(why) =
            mw::target_state(&cfg.proc_dir, *pgid, starttime)
        {
            eprintln!("{P} FAIL: 무장 거부 — {why}");
            return 1;
        }
    }
    // A host without per-process accounting arms rule (d) on the device total instead: a WDDM node (WSL2) decides by
    // itself — its process list can be empty for a live serve — otherwise every listed row reading `[N/A]` does.
    if cfg.container_id.is_some() && serving(&cfg).is_err() {
        eprintln!("{P} exact target unavailable");
        return 1;
    }
    let wddm = cfg.wddm_node.exists();
    let accounting = daemon::nvidia_smi_query(&cfg.nvidia_smi, QUERY_GPU)
        .and_then(|t| parse_gpus(&t))
        .and_then(|g| {
            if wddm {
                return select_accounting(true, "").map(|a| (g, a));
            }
            daemon::nvidia_smi_query(&cfg.nvidia_smi, QUERY_APPS)
                .and_then(|t| select_accounting(false, &t))
                .map(|a| (g, a))
        });
    let basis = if wddm {
        format!("wddm-node({})", cfg.wddm_node.display())
    } else {
        "per-process-na".to_string()
    };
    if let Ok((gpus, Accounting::DeviceOnly)) = &accounting {
        let (headroom_mib, headroom_source) = match &cfg.device_headroom {
            Ok(h) => h.clone(),
            Err(e) => {
                eprintln!("{P} FAIL: 무장 거부 — 프로세스별 GPU 메모리가 [N/A] 라 장치 규칙(d)만 가능한데 {e}");
                return 2;
            }
        };
        daemon::install_stop_handlers();
        println!(
            "{P} start mode=device-level accounting_basis={basis} filter='{}' headroom={headroom_mib}MiB headroom_source={headroom_source} trip_polls={} interval={}s {} {DEVICE_ATTRIBUTION} pid={} {}",
            cfg.filter,
            device_trip_polls(),
            cfg.interval_s,
            device_text(gpus, headroom_mib),
            std::process::id(),
            daemon::ts()
        );
        let rc = watch_device(&cfg, headroom_mib);
        let sig = daemon::stop_requested().map(|(_, n)| n).unwrap_or("EXIT");
        println!("{P} stop rc={rc} signal={sig} {}", daemon::ts());
        return rc;
    }
    // Arming needs one readable answer: a watchdog that cannot read is not armed (no silent pass).
    let first = match read(&cfg).and_then(|(g, a)| serving(&cfg).map(|(s, _)| (g, a, s))) {
        Ok(x) => x,
        Err(e) => {
            eprintln!("{P} FAIL: 무장 거부 — nvidia-smi/표적 판독 실패: {e}");
            return 1;
        }
    };
    let v0 = judge(
        &first.0,
        &first.1,
        &first.2,
        &cfg.budget,
        cfg.margin_mib,
        &BTreeMap::new(),
    );
    daemon::install_stop_handlers();
    println!(
        "{P} start filter='{}' budget={:?} budget_source={} margin={}MiB margin_source={} interval={}s {} pid={} {}",
        cfg.filter,
        cfg.budget,
        cfg.budget_source,
        cfg.margin_mib,
        cfg.margin_source,
        cfg.interval_s,
        readings_text(&v0),
        std::process::id(),
        daemon::ts()
    );
    let rc = watch(&cfg, foreign_of(&v0));
    let sig = daemon::stop_requested().map(|(_, n)| n).unwrap_or("EXIT");
    println!("{P} stop rc={rc} signal={sig} {}", daemon::ts());
    rc
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_target_requires_full_immutable_container_id() {
        let dir = std::env::temp_dir().join(format!("evs-vram-target-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("manifest.yaml");
        std::fs::write(&path, "gpu_memory_model: discrete\nhost_safety:\n  vram_margin_mib: 1024\n  vram_margin_source: approved\n").unwrap();
        let p = path.to_str().unwrap();
        let id = "a".repeat(64);
        let argv = |id: &str| {
            [
                "--manifest",
                p,
                "--budget-mib",
                "22108",
                "--budget-source",
                "guard-policy",
                "--container-id",
                id,
                "test-container",
            ]
            .iter()
            .map(|s| s.to_string())
            .collect::<Vec<_>>()
        };
        assert_eq!(
            parse(&argv(&id)).unwrap().unwrap().container_id.as_deref(),
            Some(id.as_str())
        );
        assert_eq!(parse(&argv("abc")), Err(2));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn exact_target_queries_only_its_immutable_id_and_fails_closed() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("evs-vram-exact-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let id = "a".repeat(64);
        let docker = dir.join("docker");
        std::fs::write(&docker, format!("#!/bin/sh\n[ \"$1\" = top ] && [ \"$2\" = {id} ] || exit 1\nprintf 'PID\\n1234\\n'\n")).unwrap();
        std::fs::set_permissions(&docker, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut cfg = Cfg {
            device_headroom: Err("unused".into()),
            wddm_node: PathBuf::from("/dev/dxg"),
            filter: "example".into(),
            container_id: Some(id.clone()),
            strict: true,
            kind: mw::Kind::Container,
            budget: Budget::Mib(22108),
            budget_source: "test".into(),
            margin_mib: 1024,
            margin_source: "test".into(),
            interval_s: 1,
            hb_sec: 0,
            grace_s: 1,
            docker: docker.to_string_lossy().into_owned(),
            nvidia_smi: "nvidia-smi".into(),
            proc_dir: PathBuf::from("/proc"),
        };
        let (pids, ids) = serving(&cfg).unwrap();
        assert_eq!(pids, BTreeSet::from([1234]));
        assert_eq!(ids, vec![id]);
        cfg.container_id = Some("b".repeat(64));
        assert!(serving(&cfg).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn fixtures_judge_as_declared() {
        for c in fixture_cases() {
            let v = run_case(&c).unwrap();
            assert_eq!(v.trip(), c.6, "{}: {v:?}", c.0);
            assert_eq!(!v.foreign_growth.is_empty(), c.7, "{}: {v:?}", c.0);
        }
    }

    #[test]
    fn full_preallocation_never_trips_at_any_fill() {
        // gmu 1.0: the budget is the card; the process can hold at most the card.
        for used in [0, FX_GPU_TOTAL / 2, FX_GPU_TOTAL] {
            let v = judge(
                &parse_gpus(&fx_gpus(used)).unwrap(),
                &parse_apps(&fx_apps(&[(7, used)])).unwrap(),
                &BTreeSet::from([7]),
                &Budget::Gmu(1.0),
                FX_MARGIN,
                &BTreeMap::new(),
            );
            assert!(!v.trip(), "{used}");
        }
    }

    #[test]
    fn unparsable_answers_are_errors() {
        for (label, gpus, apps) in UNPARSABLE {
            assert!(
                parse_gpus(gpus).and_then(|_| parse_apps(apps)).is_err(),
                "{label}"
            );
        }
        assert_eq!(parse_apps("").unwrap(), vec![]);
        assert_eq!(parse_apps("No running processes found\n").unwrap(), vec![]);
    }

    #[test]
    fn wddm_all_na_rows_mean_device_level_and_a_mixed_answer_is_an_error() {
        // WSL2 (WDDM) answered `175, GPU-…, [N/A]` for a live vLLM EngineCore on 2026-12-14 (P2 testlog).
        assert_eq!(
            parse_accounting("175, GPU-aaaa, [N/A]\n").unwrap(),
            Accounting::DeviceOnly
        );
        assert_eq!(
            parse_accounting("100, GPU-aaaa, 2000\n").unwrap(),
            Accounting::PerProcess(parse_apps("100, GPU-aaaa, 2000\n").unwrap())
        );
        assert_eq!(
            parse_accounting("").unwrap(),
            Accounting::PerProcess(vec![])
        );
        assert!(parse_accounting("100, GPU-aaaa, 2000\n175, GPU-aaaa, [N/A]\n").is_err());
        assert!(parse_accounting("175, GPU-aaaa, garbage\n").is_err());
    }

    #[test]
    fn a_wddm_host_is_device_level_whatever_the_process_list_says() {
        // 2026-12-14 GMU ladder: WSL2 answered an EMPTY compute-apps list for a live serve (cell 0.88 stage 2), and the
        // watchdog armed rule (b) reading serving=0 — no protection. The WDDM node decides, not one sample of the list.
        assert_eq!(select_accounting(true, ""), Ok(Accounting::DeviceOnly));
        assert_eq!(
            select_accounting(true, "175, GPU-aaaa, [N/A]\n"),
            Ok(Accounting::DeviceOnly)
        );
        assert_eq!(
            select_accounting(true, "100, GPU-aaaa, 2000\n"),
            Ok(Accounting::DeviceOnly)
        );
        // no WDDM node: the answer decides as before (an empty list stays per-process)
        assert_eq!(
            select_accounting(false, ""),
            Ok(Accounting::PerProcess(vec![]))
        );
        assert_eq!(
            select_accounting(false, "175, GPU-aaaa, [N/A]\n"),
            Ok(Accounting::DeviceOnly)
        );
    }

    #[test]
    fn the_device_rule_trips_at_the_ceiling_only_after_the_streak() {
        let h = FX_MARGIN;
        let below = parse_gpus(&fx_gpus(FX_GPU_TOTAL - h - 1)).unwrap();
        let at = parse_gpus(&fx_gpus(FX_GPU_TOTAL - h)).unwrap();
        assert!(device_over(&below, h).is_empty());
        assert_eq!(device_over(&at, h), vec![0]);
        let n = device_trip_polls();
        assert_eq!(n, 3, "derived from blackbox_eta DEFAULTS debounce_polls");
        let mut s = DeviceStreak::default();
        for _ in 1..n {
            assert!(!s.step(true));
        }
        assert!(!s.step(false), "a poll under the ceiling resets the streak");
        for _ in 1..n {
            assert!(!s.step(true));
        }
        assert!(s.step(true));
    }

    #[test]
    fn manifest_gate_is_fail_closed() {
        for (label, text, want) in MANIFESTS {
            assert_eq!(manifest_outcome(text), want, "{label}");
        }
    }

    #[test]
    fn arguments_have_no_defaults() {
        let argv = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(parse(&argv(&["@vllm"])), Err(2), "manifest required");
        assert_eq!(
            parse(&argv(&[
                "--manifest",
                "/nonexistent/manifest.yaml",
                "--gmu",
                "0.9",
                "--budget-source",
                "x"
            ])),
            Err(2)
        );
        assert!(budget_from(Some("0.9"), Some("100"), Some("x")).is_err());
        assert!(budget_from(Some("1.5"), None, Some("x")).is_err());
        assert!(budget_from(None, Some("0"), Some("x")).is_err());
        assert_eq!(
            budget_from(Some("0.92"), None, Some("engine-log"))
                .unwrap()
                .0,
            Budget::Gmu(0.92)
        );
        assert_eq!(parse(&argv(&["--self-test"])), Ok(None));
    }
}
