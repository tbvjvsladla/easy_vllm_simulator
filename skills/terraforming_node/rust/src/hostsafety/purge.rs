//! `bb_host purge` — removal of the legacy host-safety installation (plan_26073109 §Phase 1), formerly
//! `purge_host_safety.sh` (that path is now its launcher).
//!
//! Removal and installation stay separate programs so no partial state is made; reinstalling is `bb_host install`.
//! Removed: ① the memwatch unit and its copy ② the drop-caches helper and the sudoers line ③ earlyoom's defaults (and
//! the package with `--purge-packages`) ④ our GRUB drop-ins and sysctl files (kdump-tools with `--purge-packages`)
//! ⑤ netconsole (module, modprobe/modules-load/rsyslog/sysctl files, the ufw rule) ⑥ stray narrow watchdogs, by PID
//! through argv field anchors — never `pkill -f` ⑦ leftover telemetry files. The SBSA watchdog drop-in is kept unless
//! `--purge-watchdog` (the reinstall path does not put it back).
//!
//! Precondition: the Phase 0 journal harvest (`--require-seed`, the default): the memwatch journal is the envelope's only
//! initial data and is lost once the unit is gone. Every destructive step is re-read for its result; GRUB is
//! regenerated only after a backup verified byte for byte against the current grub.cfg; an unreadable grub.cfg is
//! undecidable, never clean.
//!
//! Exit codes: 0 = success or help · 1 = precondition, removal or verification failure · 2 = invalid arguments.
use super::common::{self, Assets, Ctx};
use super::host::{invoking_user, user_ids, Host};
use super::units;
use std::io::Write;
use std::process::{Command, Stdio};

pub struct Args {
    pub root: std::path::PathBuf,
    pub apply: bool,
    pub purge_packages: bool,
    pub purge_watchdog: bool,
    pub seed_dir: Option<String>,
    pub node_id: Option<String>,
    pub require_seed: bool,
}

const PREFIX: &str = "purge";
pub const GRUB_CFG: &str = "/boot/grub/grub.cfg";
pub const GRUB_BAK: &str = "/boot/grub/grub.cfg.easy-vllm-purge-backup";
/// Our GRUB drop-ins (legacy kdump ones and the blackbox one — leaving it would let old parameters survive a
/// purge→reinstall cycle), sysctl files and the ramoops autoload.
const DROPINS: [&str; 6] = [
    "/etc/default/grub.d/zz-easy-vllm-kdump.cfg",
    "/etc/default/grub.d/99-easy-vllm-kdump.cfg",
    "/etc/default/grub.d/zz-easy-vllm-blackbox.cfg",
    "/etc/sysctl.d/99-easy-vllm-kdump-trigger.conf",
    "/etc/sysctl.d/99-easy-vllm-panic-promote.conf",
    "/etc/modules-load.d/easy-vllm-ramoops.conf",
];
const NETCONSOLE_FILES: [&str; 4] = [
    "/etc/modules-load.d/netconsole.conf",
    "/etc/modprobe.d/netconsole.conf",
    "/etc/rsyslog.d/49-netconsole-remote.conf",
    "/etc/sysctl.d/90-netconsole-printk.conf",
];

fn rm_step(ctx: &mut Ctx, paths: &[&str]) {
    let what = format!("rm -f {}", paths.join(" "));
    ctx.step(&what, |h| {
        for p in paths {
            h.remove(p).map_err(|e| format!("{p}: {e}"))?;
        }
        Ok(())
    });
}

/// `apt-get purge` reports partial success as 0: the package state is re-read from dpkg-query.
fn verify_pkg_absent(ctx: &mut Ctx, pkg: &str) {
    if !ctx.apply {
        return;
    }
    let st = ctx
        .host
        .run(&["dpkg-query", "-W", "-f=${Status}", pkg])
        .stdout;
    if st.contains("install ok installed") {
        ctx.say(format!("   ✗ 패키지 잔존: {pkg} (status={st})"));
        ctx.fail = true;
    } else {
        ctx.say(format!("   ✓ 패키지 제거 확인: {pkg}"));
    }
}

/// `sysctl -w` may return 0 while the kernel ignored it: the live key is re-read.
fn verify_sysctl(ctx: &mut Ctx, key: &str, want: &str) {
    if !ctx.apply {
        return;
    }
    let o = ctx.host.run(&["sysctl", "-n", key]);
    let v = if o.ok() {
        o.stdout.trim().to_string()
    } else {
        String::new()
    };
    if v.is_empty() {
        ctx.say(format!(
            "   ✗ {key} 을 읽지 못했다 — 되돌림 여부를 **판정할 수 없다**"
        ));
        ctx.fail = true;
    } else if v == want {
        ctx.say(format!("   ✓ {key}={v}"));
    } else {
        ctx.say(format!(
            "   ✗ {key}={v} (기대 {want}) — sysctl -w 가 반영되지 않았다"
        ));
        ctx.fail = true;
    }
}

/// The GRUB tools a bootloader host regenerates grub.cfg with; the regeneration step tries them in this order.
const GRUB_TOOLS: [&str; 3] = ["update-grub", "update-grub2", "grub-mkconfig"];

/// No bootloader plane: grub.cfg is not there at all (not merely unreadable) and no GRUB tool is on PATH, as on WSL2
/// with its empty `/boot`. A missing grub.cfg beside a GRUB tool is still a bootloader host and is judged as before.
fn bootloader_absent(host: &Host) -> bool {
    matches!(std::fs::symlink_metadata(host.p(GRUB_CFG)), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
        && GRUB_TOOLS.iter().all(|t| host.which(t).is_none())
}

/// The distribution default the timeout returns to when the running value is the promoted one.
const HANG_TIMEOUT_DEFAULT: &str = "120";

/// The run-time hang-timeout revert undoes only the value the L3 promotion set (`common::PANIC_PROMOTE_BODY`). Any
/// other running value was not ours (WSL2 runs with 0, detector off), and writing the default would switch it on.
fn revert_hang_timeout(ctx: &mut Ctx) {
    let key = "kernel.hung_task_timeout_secs";
    let Some(promoted) = common::promoted_value(key) else {
        ctx.say(format!(
            "   ✗ 승격 설정에 {key} 가 없다 — 되돌림 기준을 정할 수 없다"
        ));
        ctx.fail = true;
        return;
    };
    if !ctx.apply {
        println!("            (dry-run) sysctl -w {key}={HANG_TIMEOUT_DEFAULT}   # 현재값이 승격값({promoted})일 때만");
        return;
    }
    let o = ctx.host.run(&["sysctl", "-n", key]);
    let cur = if o.ok() {
        o.stdout.trim().to_string()
    } else {
        String::new()
    };
    if cur.is_empty() {
        ctx.say(format!(
            "   ✗ {key} 을 읽지 못했다 — 되돌림 여부를 **판정할 수 없다**"
        ));
        ctx.fail = true;
    } else if cur == promoted {
        ctx.cmd(&["sysctl", "-w", &format!("{key}={HANG_TIMEOUT_DEFAULT}")]);
        verify_sysctl(ctx, key, HANG_TIMEOUT_DEFAULT);
    } else {
        ctx.say(format!(
            "   ⊘ {key}={cur} — 승격값({promoted}) 아님, 건드리지 않음"
        ));
    }
}

fn purge_package(ctx: &mut Ctx, pkg: &str) {
    let what = format!("env DEBIAN_FRONTEND=noninteractive apt-get purge -y {pkg}");
    ctx.step(&what, |_| {
        let st = Command::new("apt-get")
            .args(["purge", "-y", pkg])
            .env("DEBIAN_FRONTEND", "noninteractive")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map_err(|e| e.to_string())?;
        if st.success() {
            Ok(())
        } else {
            Err(format!("rc={}", st.code().unwrap_or(-1)))
        }
    });
    verify_pkg_absent(ctx, pkg);
}

/// The stray narrow watchdogs (argv anchor `units::NARROW_MEMWATCH_ARGV`; a process that only mentions the name is not
/// one). The persistent unit's `/usr/local/sbin/easy-vllm-memwatch` is not matched on purpose.
fn wd_pids(host: &Host) -> Vec<(i32, Vec<String>)> {
    units::narrow_memwatch_pids(&host.p("/proc"))
}

/// Gone = `kill -0` fails or the process is a zombie (`kill -0` succeeds on zombies).
fn gone(host: &Host, pid: i32) -> bool {
    // SAFETY: signal 0 only probes.
    if unsafe { libc::kill(pid, 0) } != 0 {
        return true;
    }
    host.read(&format!("/proc/{pid}/stat"))
        .and_then(|s| s.rfind(") ").map(|i| s[i + 2..].starts_with('Z')))
        .unwrap_or(false)
}

pub fn run(a: Args) -> i32 {
    let assets = match Assets::locate() {
        Ok(x) => x,
        Err(e) => {
            eprintln!("[{PREFIX}] FAIL: {e}");
            return 1;
        }
    };
    let me = assets.nb_launcher("purge_host_safety.sh");
    let mut ctx = Ctx {
        host: Host::new(&a.root),
        apply: a.apply,
        prefix: PREFIX,
        fail: false,
    };
    let repo = assets.repo();
    // No default node id: a hostname fallback made the seed search miss quietly and the gate below spin.
    let Some(node_id) = common::node_id(repo.as_deref(), a.node_id.as_deref()) else {
        return 1;
    };
    let seed_dir = a.seed_dir.clone().filter(|s| !s.is_empty()).or_else(|| {
        repo.as_ref()
            .map(|r| r.join(format!("docs/logs/{node_id}/seed")))
            .filter(|p| p.is_dir())
            .map(|p| p.display().to_string())
    });
    // 0. The Phase 0 seed (a seed path is a repository path, read as given).
    if a.require_seed {
        let journal = seed_dir
            .as_ref()
            .map(|d| std::path::Path::new(d).join("memwatch-journal.txt"));
        match journal
            .and_then(|j| std::fs::read_to_string(j).ok())
            .filter(|s| !s.is_empty())
        {
            Some(body) => ctx.say(format!(
                "✓ Phase 0 시드 확인: {} ({} 줄)",
                seed_dir.as_deref().unwrap_or(""),
                body.lines().count()
            )),
            None => {
                ctx.say("FAIL: Phase 0 시드 부재 — 저널 수확 전 제거 금지(포락선 초기 데이터 영구 소실).");
                ctx.say("      수확: journalctl -u easy-vllm-memwatch --no-pager -o short-iso | bash skills/terraforming_node/scripts/node_blackbox/seed_from_journal.sh ...");
                ctx.say("      시드가 다른 노드에 보관됐다면 --seed-dir=<path> 또는 --no-require-seed 로 명시 우회.");
                return 1;
            }
        }
    }
    if ctx.apply && !ctx.host.privileged() {
        ctx.say(common::privilege_refusal(
            &ctx,
            &format!("sudo bash {me} --apply"),
        ));
        return 1;
    }
    ctx.say(format!(
        "노드: {node_id} · 모드: {} · 패키지제거: {}",
        if ctx.apply { "APPLY" } else { "DRY-RUN" },
        if a.purge_packages {
            "YES"
        } else {
            "아니오(설정만)"
        }
    ));

    // ⑥ first, so no watchdog acts during the removal.
    ctx.say("⑥ 협역 mem_watchdog 프로세스 정리 (PID 기반 · pkill -f 금지)");
    let pids = wd_pids(&ctx.host);
    if pids.is_empty() {
        ctx.say("   (협역 인스턴스 없음)");
    }
    for (pid, argv) in pids {
        let shown: String = argv.join(" ").chars().take(120).collect();
        ctx.say(format!("   kill {pid} — {shown}"));
        if !ctx.apply {
            println!("        (dry-run) kill {pid}");
            continue;
        }
        // The kill rc is no verdict (an already dead target is what we want); disappearance is, sampled at t=0..5 s.
        // SAFETY: SIGTERM to a PID matched by its argv fields.
        unsafe { libc::kill(pid, libc::SIGTERM) };
        let mut dead = false;
        for i in 0..=5 {
            if i > 0 {
                std::thread::sleep(std::time::Duration::from_secs(1));
            }
            if gone(&ctx.host, pid) {
                dead = true;
                break;
            }
        }
        if dead {
            ctx.say(format!("   ✓ PID {pid} 종료 확인"));
        } else {
            ctx.say(format!(
                "   ✗ PID {pid} 가 kill 후에도 살아 있다 — 수동 확인 필요(ps -o pid,args -p {pid})"
            ));
            ctx.fail = true;
        }
    }

    // ① memwatch unit.
    ctx.say("① easy-vllm-memwatch systemd 유닛 + 바이너리");
    if ctx
        .host
        .run(&["systemctl", "list-unit-files", units::MEMWATCH_UNIT])
        .ok()
    {
        ctx.cmd(&["systemctl", "disable", "--now", units::MEMWATCH_UNIT]);
    }
    let unit = format!("{}/{}", units::UNIT_DIR, units::MEMWATCH_UNIT);
    rm_step(&mut ctx, &[&unit, units::MEMWATCH_BIN]);
    // the discrete-only VRAM watchdog copy (placed by host-safety on discrete nodes; absent elsewhere)
    rm_step(&mut ctx, &[units::VRAMWATCH_BIN]);
    ctx.cmd(&["systemctl", "daemon-reload"]);
    ctx.cmd(&["systemctl", "reset-failed"]);

    // ② helper + sudoers.
    ctx.say("② vllm-drop-caches 헬퍼 + sudoers.d 엔트리");
    rm_step(&mut ctx, &[units::DROP_HELPER, units::SUDOERS_FRAGMENT]);

    // ③ earlyoom.
    ctx.say("③ earlyoom");
    if ctx
        .host
        .run(&["systemctl", "list-unit-files", "earlyoom.service"])
        .ok()
    {
        ctx.cmd(&["systemctl", "disable", "--now", "earlyoom"]);
    }
    rm_step(&mut ctx, &["/etc/default/earlyoom"]);
    if a.purge_packages {
        purge_package(&mut ctx, "earlyoom");
    }

    // ④ kdump: GRUB drop-ins + sysctl. The backup counts only if it is THIS run's copy (a stale file left by an earlier
    // run is kept for a human restore but not accepted by the gate).
    ctx.say("④ kdump: 우리 GRUB drop-in + sysctl trigger");
    let no_bootloader = bootloader_absent(&ctx.host);
    if no_bootloader {
        ctx.say("   ⊘ 부트로더 평면 부재(grub.cfg·GRUB 도구 없음 — WSL2 등): GRUB 백업·재생성·crashkernel 판정 N/A");
    }
    let mut grub_ok = true;
    if ctx.host.is_file(GRUB_CFG) {
        if ctx.apply {
            let cur = ctx.host.backup_file(GRUB_CFG, GRUB_BAK);
            if let Err(e) = &cur {
                ctx.say(format!("   ✗ 실패({e}): cp -a {GRUB_CFG} {GRUB_BAK}"));
                ctx.fail = true;
            }
            // HOST_SAFETY_LAYERED_DEFENSE.C9 matches this statement.
            #[rustfmt::skip]
            let verified = cur.is_ok_and(|bytes| {
                !bytes.is_empty() && std::fs::read(ctx.host.p(GRUB_BAK)).is_ok_and(|bak| bak == bytes)
            });
            if verified {
                let size = std::fs::metadata(ctx.host.p(GRUB_BAK))
                    .map(|m| m.len())
                    .unwrap_or(0);
                ctx.say(format!(
                    "   ✓ 백업: {GRUB_BAK} ({size} bytes · 이번 실행 사본 확인)"
                ));
            } else {
                ctx.say(format!(
                    "   ✗ 백업 미확보: {GRUB_BAK} — 되돌릴 수단 없이 GRUB 을 재생성하지 않는다"
                ));
                ctx.say("      (파일이 남아 있어도 **이번 실행의 사본**이 아니면 백업으로 인정하지 않는다)");
                ctx.fail = true;
                grub_ok = false;
            }
        } else {
            println!("        (dry-run) cp -a {GRUB_CFG} {GRUB_BAK}");
        }
    }
    rm_step(&mut ctx, &DROPINS);
    if ctx
        .host
        .run(&["systemctl", "list-unit-files", "kdump-tools.service"])
        .ok()
    {
        ctx.cmd(&["systemctl", "disable", "--now", "kdump-tools"]);
    }
    if a.purge_packages {
        purge_package(&mut ctx, "kdump-tools");
    }
    // Removing the file leaves the running kernel promoted: revert at run time too, judged by re-reading.
    for k in ["kernel.hung_task_panic", "kernel.softlockup_panic"] {
        ctx.cmd(&["sysctl", "-w", &format!("{k}=0")]);
        verify_sysctl(&mut ctx, k, "0");
    }
    revert_hang_timeout(&mut ctx);

    // ④b SBSA hardware watchdog: kept by default (the reinstall path after a purge does not put it back).
    let wd_dropin = super::host_safety::WD_DROPIN;
    if a.purge_watchdog {
        ctx.say(format!(
            "④b 하드웨어 워치독 drop-in 제거(--purge-watchdog 명시) → {wd_dropin}"
        ));
        ctx.say("   ⚠ 제거 후 이 노드는 하드 락업 시 **자동 리셋되지 않는다**(수동 재부팅만).");
        rm_step(&mut ctx, &[wd_dropin]);
        ctx.cmd(&["systemctl", "daemon-reexec"]);
    } else if ctx.host.is_file(wd_dropin) {
        let st = ctx
            .host
            .read_trim(&format!("{}/state", super::host_safety::WD_SYS))
            .unwrap_or_else(|| "n/a".into());
        ctx.say(format!(
            "④b 하드웨어 워치독 drop-in **보존**: {wd_dropin} (state={st})"
        ));
        ctx.say("   근거: 이 purge 뒤의 재설치 경로가 그것을 되돌려놓지 않는다 — 지우면 복구 계층이 사라진 채 남는다.");
        ctx.say("   정말 지우려면: --purge-watchdog");
    }

    // ⑤ netconsole.
    ctx.say("⑤ netconsole 모듈 + rsyslog 수신 + printk + ufw");
    let loaded = |h: &Host| {
        h.read("/proc/modules")
            .is_some_and(|m| m.lines().any(|l| l.starts_with("netconsole ")))
    };
    if loaded(&ctx.host) {
        ctx.cmd(&["modprobe", "-r", "netconsole"]);
    }
    rm_step(&mut ctx, &NETCONSOLE_FILES);
    if ctx
        .host
        .run(&["systemctl", "is-active", "--quiet", "rsyslog"])
        .ok()
    {
        ctx.cmd(&["systemctl", "restart", "rsyslog"]);
    }
    if ctx.host.which("ufw").is_some()
        && ctx
            .host
            .run(&["ufw", "status"])
            .stdout
            .contains("Status: active")
    {
        // Only the rules commented 'netconsole peer', in reverse number order (numbers shift on each delete).
        let numbered = ctx.host.run(&["ufw", "status", "numbered"]).stdout;
        let mut nums: Vec<u32> = numbered
            .lines()
            .filter(|l| l.contains("netconsole peer"))
            .filter_map(|l| {
                l.split_once('[')
                    .and_then(|(_, r)| r.split_once(']'))
                    .and_then(|(n, _)| n.trim().parse().ok())
            })
            .collect();
        nums.sort_unstable_by(|x, y| y.cmp(x));
        for n in nums {
            ctx.step(&format!("yes | ufw delete {n}"), |_| {
                let mut c = Command::new("ufw")
                    .args(["delete", &n.to_string()])
                    .stdin(Stdio::piped())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                    .map_err(|e| e.to_string())?;
                if let Some(mut i) = c.stdin.take() {
                    let _ = i.write_all(b"y\n");
                }
                let st = c.wait().map_err(|e| e.to_string())?;
                if st.success() {
                    Ok(())
                } else {
                    Err(format!("rc={}", st.code().unwrap_or(-1)))
                }
            });
        }
    }

    // ⑦ leftover telemetry of the old hunt_telemetry.
    ctx.say("⑦ 임시 telemetry 잔재 (hunt_telemetry 산출물)");
    if let Some(home) = home_dir(&invoking_user()) {
        let dir = ctx.host.p(&home);
        let mut found: Vec<String> = std::fs::read_dir(&dir)
            .map(|rd| {
                rd.flatten()
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .filter(|n| {
                        n.starts_with("hunt_")
                            && (n.ends_with(".jsonl") || n.ends_with(".jsonl.mirror"))
                    })
                    .collect()
            })
            .unwrap_or_default();
        found.sort();
        for n in found {
            let abs = format!("{}/{n}", home.trim_end_matches('/'));
            ctx.say(format!("   rm {abs}"));
            rm_step(&mut ctx, &[&abs]);
        }
    }

    // GRUB regeneration, only behind a verified backup.
    ctx.say("GRUB 재생성 (crashkernel 제거 반영 — **재부팅 전 확인 필수**)");
    if no_bootloader {
        ctx.say("   ⊘ GRUB 재생성 N/A — 부트로더 평면 부재");
    } else if !grub_ok {
        ctx.say("   ⊘ GRUB 재생성 건너뜀(백업 미확보) — 백업을 확보한 뒤 재실행하라");
    } else {
        let cfg = ctx.host.p(GRUB_CFG).display().to_string();
        if ctx.host.which("update-grub").is_some() {
            ctx.cmd(&["update-grub"]);
        } else if ctx.host.which("update-grub2").is_some() {
            ctx.cmd(&["update-grub2"]);
        } else {
            ctx.cmd(&["grub-mkconfig", "-o", &cfg]);
        }
        if ctx.apply
            && !std::fs::metadata(ctx.host.p(GRUB_CFG))
                .map(|m| m.len() > 0)
                .unwrap_or(false)
        {
            ctx.say(format!(
                "   ✗ {GRUB_CFG} 가 비었거나 사라졌다 — 복원: cp -a {GRUB_BAK} {GRUB_CFG}"
            ));
            ctx.fail = true;
        }
    }

    println!();
    ctx.say("═══ 제거 검증 ═══");
    if !ctx.apply {
        println!();
        ctx.say(format!(
            "DRY-RUN 종료. 실제 제거: sudo bash {me} --apply [--purge-packages]"
        ));
        return 0;
    }
    for (what, p) in [
        ("memwatch 유닛", unit.as_str()),
        ("memwatch 바이너리", units::MEMWATCH_BIN),
        ("vramwatch 바이너리", units::VRAMWATCH_BIN),
        ("drop-caches 헬퍼", units::DROP_HELPER),
        ("sudoers 엔트리", units::SUDOERS_FRAGMENT),
        ("earlyoom 설정", "/etc/default/earlyoom"),
        ("kdump GRUB drop-in", DROPINS[0]),
        ("kdump sysctl", DROPINS[3]),
        ("netconsole modprobe", NETCONSOLE_FILES[1]),
        ("netconsole modules-load", NETCONSOLE_FILES[0]),
        ("netconsole rsyslog", NETCONSOLE_FILES[2]),
        ("netconsole printk", NETCONSOLE_FILES[3]),
    ] {
        if ctx.host.exists(p) {
            ctx.say(format!("  ✗ 잔존: {p} ({what})"));
            ctx.fail = true;
        } else {
            ctx.say(format!("  ✓ 부재: {p}"));
        }
    }
    if loaded(&ctx.host) {
        ctx.say("  ✗ netconsole 모듈 여전히 로드됨");
        ctx.fail = true;
    } else {
        ctx.say("  ✓ netconsole 모듈 언로드");
    }
    if ctx
        .host
        .run(&["systemctl", "is-active", "--quiet", "easy-vllm-memwatch"])
        .ok()
    {
        ctx.say("  ✗ easy-vllm-memwatch 여전히 active");
        ctx.fail = true;
    } else {
        ctx.say("  ✓ easy-vllm-memwatch 비활성");
    }
    let left: Vec<String> = wd_pids(&ctx.host)
        .into_iter()
        .filter(|(p, _)| !gone(&ctx.host, *p))
        .map(|(p, _)| p.to_string())
        .collect();
    if left.is_empty() {
        ctx.say("  ✓ 협역 워치독 프로세스 0");
    } else {
        ctx.say(format!("  ✗ 협역 워치독 프로세스 잔존: {}", left.join(" ")));
        ctx.fail = true;
    }
    // Unreadable is not absent (2026-07-31: a Permission denied read as "removed"). Absent with no GRUB tool at all is
    // the no-bootloader plane judged at ④, where there is no crashkernel to judge.
    match std::fs::read(ctx.host.p(GRUB_CFG)) {
        Err(_) if no_bootloader => {
            ctx.say("  ⊘ grub.cfg crashkernel 판정 N/A — 부트로더 평면 부재");
        }
        Err(_) => {
            ctx.say(format!("  ✗ {GRUB_CFG} 를 읽을 수 없다 — crashkernel 잔재를 **판정할 수 없다**(sudo 로 재실행)"));
            ctx.fail = true;
        }
        Ok(b) => {
            let text = String::from_utf8_lossy(&b);
            let mut left: Vec<&str> = text
                .split(|c: char| c.is_whitespace() || c == '"')
                .filter(|w| w.starts_with("crashkernel="))
                .collect();
            left.sort_unstable();
            left.dedup();
            if left.is_empty() {
                ctx.say("  ✓ grub.cfg crashkernel 제거됨");
            } else {
                ctx.say(format!(
                    "  ✗ grub.cfg 에 crashkernel 잔존: {}",
                    left.join(" ")
                ));
                ctx.say("    (kdump-tools 패키지를 남긴 경우 그 drop-in 이 원인 — --purge-packages 로 재실행하거나");
                ctx.say("     /etc/default/grub.d/kdump-tools.cfg 의 crashkernel= 를 지우고 update-grub)");
                ctx.fail = true;
            }
        }
    }
    println!();
    ctx.say("═══ 요약 ═══");
    if !no_bootloader {
        ctx.say(format!(
            "재부팅 **전** 필수 확인:  sudo grep -o 'crashkernel=[^ ]*' {GRUB_CFG}   # sudo 없이 금지"
        ));
        ctx.say(format!("백업:                    {GRUB_BAK}"));
    }
    if common::kexec_plane_absent(&ctx.host) {
        ctx.say("현재 커널의 예약: N/A — kexec 평면 부재(커널에 kexec/crash dump 미구성)");
    } else {
        ctx.say(format!(
            "현재 커널의 예약(재부팅 전까지는 살아있음): {} bytes",
            ctx.host
                .read_trim("/sys/kernel/kexec_crash_size")
                .unwrap_or_else(|| "판독 불가".into())
        ));
    }
    if ctx.fail {
        ctx.say("PURGE FAIL — 위 ✗ 항목 확인");
        1
    } else {
        ctx.say("PURGE PASS — 잔재 0");
        0
    }
}

fn home_dir(user: &str) -> Option<String> {
    user_ids(user)?;
    let c = std::ffi::CString::new(user).ok()?;
    // SAFETY: getpwnam reads a static entry; the directory is copied out at once.
    unsafe {
        let pw = libc::getpwnam(c.as_ptr());
        if pw.is_null() {
            None
        } else {
            Some(
                std::ffi::CStr::from_ptr((*pw).pw_dir)
                    .to_string_lossy()
                    .into_owned(),
            )
        }
    }
}
