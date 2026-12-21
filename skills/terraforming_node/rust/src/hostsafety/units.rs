//! The files the installers place: systemd units, the earlyoom defaults, the sudoers line and the asset table.
//!
//! The units start installed copies under `/usr/local/sbin` (no repository path, no launcher). `blackbox_session`
//! reads the trip threshold back from the memwatch unit's `ExecStart` (`easy-vllm-memwatch <filter> <MiB> <interval>`),
//! so that line is spelled here once ([`memwatch_service`]); its MiB is the manifest's `host_safety.mem_floor_mib`, which
//! the installer reads and passes (plan_26120817 D6' — no default threshold).

pub const BIN: &str = "/usr/local/sbin";
pub const ETC: &str = "/etc/easy-vllm";
pub const UNIT_DIR: &str = "/etc/systemd/system";
pub const SUDOERS_FRAGMENT: &str = "/etc/sudoers.d/easy-vllm-host-safety";
pub const DROP_HELPER: &str = "/usr/local/sbin/vllm-drop-caches";
pub const MEMWATCH_BIN: &str = "/usr/local/sbin/easy-vllm-memwatch";
pub const MEMWATCH_UNIT: &str = "easy-vllm-memwatch.service";
/// The installed copy of the discrete-only VRAM watchdog (`blackbox_watchdog vram`); placed only when the manifest says
/// `gpu_memory_model: discrete`. No resident unit: its budget is the serving's applied one, known per serve.
pub const VRAMWATCH_BIN: &str = "/usr/local/sbin/easy-vllm-vramwatch";

/// The persistent wide memwatch unit (plan_26071019 §2.2 layer 1): `@vllm`, the node's `host_safety.mem_floor_mib`, 1 s.
/// `path_env` is `common::unit_path_env` (its attribution reads per-pid GPU memory through nvidia-smi).
pub fn memwatch_service(thresh_mib: u64, path_env: &str) -> String {
    format!(
        "\
# easy-vllm-memwatch.service — mem_watchdog 상시(광역) 인스턴스 (plan_26071019 §2.2 계층 방어 1층).
# 설치 = terraforming_node install_host_safety.sh (bb_host host-safety · HITL sudo). ExecStart 는 /usr/local/sbin 설치본을 가리킴
# (레포 경로 비의존 — 포인터 원칙: 갱신은 installer 재실행).
# 임계 = manifest host_safety.mem_floor_mib(설치기가 읽어 렌더 · 기본값 없음 · plan_26120817 D6').
# 하네스 협역 인스턴스(run_trial·multinode_serve_smoke.sh)와 병행 — 임계 동급이나 필터가 넓어
# 상시층이 최후 커버리지를 보장(δ2-1 \"미기동 상황이 유일한 실패 원인\" 교훈).
[Unit]
Description=easy-vllm mem watchdog (host MemAvailable hard-down guard)
After=docker.service
Wants=docker.service

[Service]
Type=simple
{path_env}ExecStart=/usr/local/sbin/easy-vllm-memwatch @vllm {thresh_mib} 1
Restart=always
RestartSec=5
# 메모리 압박 하에서도 워치독 자신은 살아남아야 함
Nice=-10
OOMScoreAdjust=-500

[Install]
WantedBy=multi-user.target
"
    )
}

/// The node blackbox's `/usr/local/sbin` copies: (installed name, executable of this crate it is a byte copy of, found in
/// `target/release`). Every row is an ELF; `easy-vllm-bb-watchdog` and `easy-vllm-bb-tp-watchdog` are two copies of one
/// executable whose units name the sub-command (`mem`, `thermal`).
pub const BLACKBOX_ASSETS: [(&str, &str); 9] = [
    ("easy-vllm-bb-collect", "blackbox_collect"),
    ("easy-vllm-bb-eta", "blackbox_eta"),
    ("easy-vllm-bb-events", "blackbox_events"),
    ("easy-vllm-bb-lifecycle", "logs_lifecycle"),
    ("easy-vllm-bb-regen-envelope", "regen_envelope"),
    ("easy-vllm-bb-watchdog", "blackbox_watchdog"),
    ("easy-vllm-bb-thermal", "blackbox_thermal"),
    ("easy-vllm-bb-tp-watchdog", "blackbox_watchdog"),
    ("vllm-drop-caches", "vllm_drop_caches"),
];

/// The host-safety installer's copies. `vllm-drop-caches` is the single-purpose helper the sudoers line delegates by
/// path without arguments, so it is an executable of its own (no sub-commands). `easy-vllm-vramwatch` (a copy of
/// `blackbox_watchdog`, run as `easy-vllm-vramwatch vram …`) is placed on discrete-memory nodes only.
pub const HOST_SAFETY_ASSETS: [(&str, &str); 3] = [
    ("easy-vllm-memwatch", "mem_watchdog"),
    ("vllm-drop-caches", "vllm_drop_caches"),
    ("easy-vllm-vramwatch", "blackbox_watchdog"),
];

/// The single sudoers line: `<user>` may run the drop-caches helper (that one fixed path, no arguments) as root
/// without a password. It is the only place the line is spelled.
pub fn sudoers_line(user: &str) -> String {
    format!("{user} ALL=(root) NOPASSWD: {DROP_HELPER}\n")
}

/// earlyoom defaults. The two installers protect different daemon name prefixes from earlyoom (`easy-vllm-memw` for
/// the host-safety memwatch, `easy-vllm` for every blackbox daemon); each keeps its own.
pub fn earlyoom_defaults(blackbox: bool) -> &'static str {
    if blackbox {
        "# easy-vllm node blackbox — ETA 워치독보다 낮은 프로세스-레벨 최후선.
# 워치독은 컨테이너 평면만 본다(docker ps) → 빌드 평면(buildkit·cicc·JIT)은 여기서만 잡힌다.
# -s 100,100 = SIGTERM·SIGKILL 양쪽 swap 조건 무력화(메모리 조건만으로 동작 · 2026-12-14 umr-measure). --avoid 에 tailscaled·NetworkManager 포함.
EARLYOOM_ARGS=\"-m 4 -s 100,100 -r 3600 --prefer '(VLLM|EngineCor|ray::|vllm)' --avoid '(systemd|sshd|dockerd|containerd|journald|earlyoom|easy-vllm|tailscaled|NetworkManager)'\"
"
    } else {
        "# easy-vllm host-safety (plan_26071019 §2.5) — 노드 메모리 워치독보다 낮은 최후선(≈4%).
# prefer = vLLM 계열 우선 희생 · avoid = 시스템 핵심 보호.
EARLYOOM_ARGS=\"-m 4 -r 3600 --prefer '(VLLM|EngineCor|ray::|vllm)' --avoid '(systemd|sshd|dockerd|containerd|journald|earlyoom|easy-vllm-memw)'\"
"
    }
}

/// The node blackbox's units (file name, text) for the installed copies in `bin`, the settings in `etc`, the log tree
/// `node_dir` and the node `manifest` (the envelope regen reads its band from it, plan_26120817 D12). Always placed; the
/// level only decides which are enabled. `path_env` is `common::unit_path_env` (empty except on a WSL2 host,
/// where the three services that read the GPU need the driver-store directory on their PATH).
pub fn blackbox_units(
    bin: &str,
    etc: &str,
    node_dir: &str,
    manifest: &str,
    path_env: &str,
) -> Vec<(&'static str, String)> {
    vec![
        (
            "easy-vllm-blackbox-collect.service",
            format!(
                "[Unit]
Description=easy-vllm node blackbox: 1s sampler (crash-safe, no batching)
After=docker.service
[Service]
{path_env}Type=simple
ExecStart={bin}/easy-vllm-bb-collect --node-dir {node_dir} --interval 1
Restart=always
RestartSec=5
Nice=-5
OOMScoreAdjust=-500
[Install]
WantedBy=multi-user.target
"
            ),
        ),
        (
            "easy-vllm-blackbox-watchdog.service",
            format!(
                "[Unit]
Description=easy-vllm node blackbox: ETA reflex watchdog (unified-memory hard-down guard)
After=docker.service
Wants=docker.service
[Service]
{path_env}Type=simple
Environment=BB_PARAMS={etc}/eta_params.env
Environment=BB_EVENTS={node_dir}/events/watchdog.jsonl
ExecStart={bin}/easy-vllm-bb-watchdog mem @vllm 1
Restart=always
RestartSec=5
Nice=-10
OOMScoreAdjust=-500
[Install]
WantedBy=multi-user.target
"
            ),
        ),
        // The thermal/power watchdog stands behind the collector: it reads GPU power from the collector's CSV tail.
        (
            "easy-vllm-blackbox-thermal.service",
            format!(
                "[Unit]
Description=easy-vllm node blackbox: thermal/power envelope watchdog (hard-lockup prevention)
After=docker.service easy-vllm-blackbox-collect.service
Wants=docker.service easy-vllm-blackbox-collect.service
[Service]
{path_env}Type=simple
Environment=BB_TP_PARAMS={etc}/thermal_params.env
Environment=BB_TP_NODE_DIR={node_dir}
Environment=BB_TP_EVENTS={node_dir}/events/thermal.jsonl
ExecStart={bin}/easy-vllm-bb-tp-watchdog thermal @vllm 1
Restart=always
RestartSec=5
Nice=-10
OOMScoreAdjust=-500
[Install]
WantedBy=multi-user.target
"
            ),
        ),
        (
            "easy-vllm-blackbox-events.service",
            format!(
                "[Unit]
Description=easy-vllm node blackbox: unify kill paths into the event plane
[Service]
Type=oneshot
ExecStart={bin}/easy-vllm-bb-events --node-dir {node_dir}
"
            ),
        ),
        (
            "easy-vllm-blackbox-events.timer",
            "[Unit]
Description=easy-vllm node blackbox: event collection every 5 minutes
[Timer]
OnBootSec=2min
OnUnitActiveSec=5min
[Install]
WantedBy=timers.target
"
            .to_string(),
        ),
        // rollup → envelope regen (plan_26081415 C2-1): systemd runs the two ExecStart lines in order and stops at the
        // first failure. `blackbox_eta --emit-params` is deliberately absent: regenerating the constants is a rule
        // change and goes through a dry-run and HITL (C1), not a timer.
        (
            "easy-vllm-blackbox-lifecycle.service",
            format!(
                "[Unit]
Description=easy-vllm node blackbox: logs lifecycle (rollup -> envelope regen -> compress -> evict)
[Service]
Type=oneshot
ExecStart=/bin/sh -c '{bin}/easy-vllm-bb-lifecycle --node-dir {node_dir} --now \"$(date -u +%%Y-%%m-%%dT%%H:%%M:%%SZ)\" --apply'
ExecStart=/bin/sh -c '{bin}/easy-vllm-bb-regen-envelope --node-dir {node_dir} regen --now \"$(date -u +%%Y-%%m-%%dT%%H:%%M:%%SZ)\" --manifest {manifest}'
"
            ),
        ),
        (
            "easy-vllm-blackbox-lifecycle.timer",
            "[Unit]
Description=easy-vllm node blackbox: daily lifecycle enforcement
[Timer]
OnCalendar=daily
Persistent=true
RandomizedDelaySec=30min
[Install]
WantedBy=timers.target
"
            .to_string(),
        ),
    ]
}

/// The `ExecStart=` values of a unit text, in order.
pub fn exec_starts(unit: &str) -> Vec<&str> {
    unit.lines()
        .filter_map(|l| l.strip_prefix("ExecStart="))
        .collect()
}

/// The blackbox units L1 enables, and the long-running ones a reinstall restarts (`enable --now` does not restart a
/// running unit, so a replaced copy would keep running the old code).
pub const L1_ENABLE: [&str; 5] = [
    "easy-vllm-blackbox-collect.service",
    "easy-vllm-blackbox-watchdog.service",
    "easy-vllm-blackbox-thermal.service",
    "easy-vllm-blackbox-events.timer",
    "easy-vllm-blackbox-lifecycle.timer",
];
pub const L1_RESTART: [&str; 3] = [
    "easy-vllm-blackbox-collect.service",
    "easy-vllm-blackbox-watchdog.service",
    "easy-vllm-blackbox-thermal.service",
];

/// The argv anchor of a hand-started narrow memwatch instance, compared by base name: the launcher
/// `scripts/host_safety/mem_watchdog.sh` replaces itself with the `mem_watchdog` executable under its own name
/// (`exec -a`), so the instance is `<…>/mem_watchdog.sh [filter …]` (argv[0] the script). An instance started before that
/// change is `bash <…>/mem_watchdog.sh [filter …]` (argv[0] the interpreter, argv[1] the script); both shapes are
/// recognised. The persistent unit runs `/usr/local/sbin/easy-vllm-memwatch` and is not matched, and a process that only
/// mentions the name in a later argument is not either. verify (`no_zombie`) and purge (`wd_pids`) use this one test.
pub const NARROW_MEMWATCH_ARGV: (&str, &str) = ("bash", "mem_watchdog.sh");

/// The arguments of a narrow memwatch instance (what follows its program name), or `None` when `argv` is not one.
pub fn narrow_memwatch_args(argv: &[String]) -> Option<&[String]> {
    let base = |s: &str| s.rsplit('/').next().unwrap_or(s).to_string();
    let script = NARROW_MEMWATCH_ARGV.1;
    if argv.first().is_some_and(|a| base(a) == script) {
        return Some(&argv[1..]);
    }
    (argv.len() >= 2 && base(&argv[0]) == NARROW_MEMWATCH_ARGV.0 && base(&argv[1]) == script)
        .then(|| &argv[2..])
}

pub fn is_narrow_memwatch(argv: &[String]) -> bool {
    narrow_memwatch_args(argv).is_some()
}

/// The processes whose argv passes [`is_narrow_memwatch`]: (pid, argv), read from `<proc>/<pid>/cmdline`.
pub fn narrow_memwatch_pids(proc_dir: &std::path::Path) -> Vec<(i32, Vec<String>)> {
    let mut found = Vec::new();
    let Ok(entries) = std::fs::read_dir(proc_dir) else {
        return found;
    };
    for e in entries.flatten() {
        let Some(pid) = e.file_name().to_str().and_then(|s| s.parse::<i32>().ok()) else {
            continue;
        };
        let Ok(raw) = std::fs::read(e.path().join("cmdline")) else {
            continue;
        };
        let argv: Vec<String> = raw
            .split(|b| *b == 0)
            .filter(|s| !s.is_empty())
            .map(|s| String::from_utf8_lossy(s).into_owned())
            .collect();
        if is_narrow_memwatch(&argv) {
            found.push((pid, argv));
        }
    }
    found.sort_by_key(|(p, _)| *p);
    found
}

#[cfg(test)]
mod earlyoom_defaults_tests {
    use super::earlyoom_defaults;

    #[test]
    fn blackbox_matches_node_args() {
        let t = earlyoom_defaults(true);
        assert!(t.contains("-m 4 -s 100,100 -r 3600"));
        assert!(t.contains("tailscaled|NetworkManager"));
    }

    #[test]
    fn memwatch_is_unchanged() {
        let t = earlyoom_defaults(false);
        assert!(!t.contains("-s "));
        assert!(t.contains("easy-vllm-memw"));
    }
}
