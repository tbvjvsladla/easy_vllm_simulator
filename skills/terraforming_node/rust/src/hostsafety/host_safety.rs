//! `bb_host host-safety` — the host-safety installer (plan_26071019 §2.2·§2.5·§3·§4.1), formerly
//! `install_host_safety.sh` (that path is now its launcher).
//!
//! Installs: ① the persistent wide memwatch unit (`@vllm`) ② the drop-caches helper + the single sudoers NOPASSWD line
//! ③ earlyoom (the watchdog's watchdog) ⑤ the SBSA hardware watchdog (hard-lockup reset).
//! ④ kdump was removed (2026-07-31, testlog_26073114): armed, panic() jumps to kexec before kmsg_dump and blocks
//! efi_pstore while 2.25 GiB stay reserved; post-mortem capture is `bb_host install --level=L3` (efi_pstore) plus
//! netconsole on multi. `--with-kdump` is refused.
//!
//! ①–④ are userland: in a hard lockup the watcher freezes with the kernel. Only a hardware timer survives that, so ⑤ arms
//! the SBSA Generic Watchdog through systemd's `RuntimeWatchdogSec` (a recovery layer, not prevention — repeated resets
//! mean the thermal/power prevention failed). It brings one new failure mode: a healthy host whose PID 1 misses its ping
//! for the timeout is reset, hence the default of 60 s (systemd pings every 30 s) and a refused floor below 15 s (PID 1
//! stalls of seconds are normal during 100 GiB model loads). efi_pstore writes in under a second, so the timeout does
//! not cut the capture.
//!
//! The node values come from the manifest (`--manifest`, plan_26120817 D6'/D6'''): the memwatch unit's threshold is
//! `host_safety.mem_floor_mib`, and on a `gpu_memory_model: discrete` node the VRAM watchdog copy is placed, which needs
//! `host_safety.vram_margin_mib`. Unified = the VRAM watchdog is not applicable (said, not placed). An unknown memory
//! model, a missing floor or a discrete node without its margin refuses the whole install before anything changes.
//!
//! Exit codes: 0 = success or help · 1 = precondition, install or verification failure · 2 = invalid arguments.
use super::common::{self, Assets, Ctx};
use super::host::{invoking_user, systemd_hint, Host};
use super::units::{self, BIN, MEMWATCH_UNIT, UNIT_DIR};
use role_contract::host_safety_floor::{self as floor, GpuMemoryModel};

pub struct Args {
    pub root: std::path::PathBuf,
    pub apply: bool,
    pub with_kdump: bool,
    pub user: Option<String>,
    pub earlyoom_deb: Option<String>,
    pub watchdog_sec: String,
    pub no_watchdog: bool,
    /// The node manifest (`output/<topology>/manifest.yaml`); required.
    pub manifest: Option<String>,
}

/// What the installer takes from the manifest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NodeValues {
    pub mem_floor_mib: u64,
    pub mem_floor_source: String,
    /// `Some` on a discrete node (the margin is then required), `None` on unified (not applicable).
    pub vram: Option<floor::VramWatchdogInputs>,
}

/// Reads the installer's inputs from the manifest text; every gap is an error (no default, plan_26120817 D6').
pub fn node_values(manifest_text: &[u8]) -> Result<NodeValues, String> {
    let manifest = agent_runtime_support::yaml::from_slice(manifest_text)
        .map_err(|e| format!("manifest YAML 판독 실패: {e}"))?;
    let (mem_floor_mib, mem_floor_source) = floor::read_mem_floor_mib(&manifest)?;
    // The memory model decides the VRAM watchdog; unknown is refused here as well (D6'').
    let vram = match floor::read_gpu_memory_model(&manifest)? {
        GpuMemoryModel::Unified => None,
        GpuMemoryModel::Discrete => floor::read_vram_watchdog_inputs(&manifest)?,
    };
    Ok(NodeValues {
        mem_floor_mib,
        mem_floor_source,
        vram,
    })
}

const PREFIX: &str = "host-safety";
pub const WATCHDOG_MIN_SEC: u64 = 15;
pub const WD_SYS: &str = "/sys/class/watchdog/watchdog0";
pub const WD_DROPIN: &str = "/etc/systemd/system.conf.d/10-easy-vllm-watchdog.conf";
/// WDIOF_PRETIMEOUT: only a device announcing it gets `RuntimeWatchdogPreSec` (an unsupported key rejects PID 1's
/// whole configuration). The GB10 hosts report `options=0x81a0`, so they get the one-stage reset.
const WDIOF_PRETIMEOUT: u64 = 0x0200;

/// `--with-kdump`: refused with the reason and the replacement.
pub fn kdump_refusal() -> [&'static str; 6] {
    [
        "[host-safety] 거부: --with-kdump 는 폐지됐습니다(2026-07-31).",
        "  근거: kdump 무장 시 panic() 이 kmsg_dump 보다 먼저 kexec 로 점프해(crash_kexec_post_notifiers=N)",
        "        efi_pstore 가 원리적으로 기록되지 못합니다. 게다가 vmcore 는 makedumpfile 이 커널 6.17 을",
        "        미지원해 구조적으로 불가하고(0/4), 크래시커널 부팅은 1/4 간헐이며, 예약 2.25 GiB 는",
        "        통합메모리 하드다운의 원인 자원 그 자체입니다. 증거: docs/testlog/testlog_26073114*.",
        "  대체: sudo bash skills/terraforming_node/scripts/node_blackbox/install_node_blackbox.sh --apply --level=L3",
    ]
}

/// The systemd drop-in arming the hardware watchdog (system.conf itself is left to the package).
pub fn watchdog_dropin(sec: u64, pretimeout: bool) -> String {
    let mut s = String::from(
        "# easy-vllm host-safety (plan_26082319 §5.1) — SBSA 하드웨어 워치독.
# 하드 락업(커널 완전 정지)에서 자동 리셋하는 **유일한** 기구다. userland 워치독은
# 정의상 이 클래스를 못 잡는다(감시자도 함께 얼어붙는다).
# 갱신: install_host_safety.sh --apply --watchdog-sec=<n> · 해제: --no-watchdog 후 이 파일 삭제
[Manager]
",
    );
    s.push_str(&format!("RuntimeWatchdogSec={sec}s\n"));
    if pretimeout {
        s.push_str(&format!("RuntimeWatchdogPreSec={}s\n", sec / 2));
    }
    s
}

fn parse_options(v: &str) -> u64 {
    let v = v.trim();
    match v.strip_prefix("0x").or_else(|| v.strip_prefix("0X")) {
        Some(h) => u64::from_str_radix(h, 16).unwrap_or(0),
        None => v.parse().unwrap_or(0),
    }
}

pub fn run(a: Args) -> i32 {
    if a.with_kdump {
        for l in kdump_refusal() {
            eprintln!("{l}");
        }
        return 2;
    }
    let sec = if a.no_watchdog {
        0
    } else {
        match a.watchdog_sec.parse::<u64>() {
            Err(_) => {
                eprintln!(
                    "[{PREFIX}] --watchdog-sec 는 정수여야 한다: '{}'",
                    a.watchdog_sec
                );
                return 2;
            }
            Ok(v) if v < WATCHDOG_MIN_SEC => {
                // A short timeout turns normal PID 1 stalls into reboots.
                eprintln!(
                    "[{PREFIX}] --watchdog-sec={v} 는 하한 {WATCHDOG_MIN_SEC}초 미만이라 거부한다."
                );
                eprintln!("[{PREFIX}] 100 GiB 급 모델 로드 중 PID1 수 초 스톨은 정상이며, 짧은 타임아웃은 정상 부하를 재부팅으로 바꾼다.");
                return 2;
            }
            Ok(v) => v,
        }
    };
    let Some(manifest_path) = a.manifest.as_deref().filter(|m| !m.is_empty()) else {
        eprintln!("[{PREFIX}] --manifest <output/<topology>/manifest.yaml> 필수 — 워치독 임계·GPU 메모리 모델은 manifest 에서만 읽는다(기본값 없음)");
        return 2;
    };
    let node = match std::fs::read(manifest_path)
        .map_err(|e| format!("{manifest_path} 판독 실패: {e}"))
        .and_then(|text| node_values(&text))
    {
        Ok(node) => node,
        Err(e) => {
            eprintln!("[{PREFIX}] FAIL(설치 거부 — 아무것도 바꾸지 않았다): {e}");
            return 1;
        }
    };
    let assets = match Assets::locate() {
        Ok(x) => x,
        Err(e) => {
            eprintln!("[{PREFIX}] FAIL: {e}");
            return 1;
        }
    };
    let me = assets
        .host_safety
        .join("install_host_safety.sh")
        .display()
        .to_string();
    let mut ctx = Ctx {
        host: Host::new(&a.root),
        apply: a.apply,
        prefix: PREFIX,
        fail: false,
    };
    let user = a.user.clone().unwrap_or_else(invoking_user);
    // Offline earlyoom: without --earlyoom-deb, the first earlyoom_*.deb beside the scripts directory.
    let deb = match a.earlyoom_deb.as_deref().filter(|d| !d.is_empty()) {
        Some(d) => Some(std::path::PathBuf::from(d)),
        None => assets.host_safety.parent().and_then(common::staged_deb),
    };
    if ctx.apply && !ctx.host.privileged() {
        ctx.say(common::privilege_refusal(
            &ctx,
            &format!("sudo bash {me} --apply --manifest {manifest_path}"),
        ));
        return 1;
    }
    if let Some(hint) = systemd_hint(&ctx.host) {
        if ctx.apply {
            ctx.say(format!("FAIL: PID 1 이 systemd 가 아니다(/run/systemd/system 부재) — 유닛이 돌지 않는다. {hint}"));
            return 1;
        }
        ctx.say(format!(
            "⚠ PID 1 이 systemd 가 아니다 — --apply 는 거부된다. {hint}"
        ));
    }
    for (_, src) in units::HOST_SAFETY_ASSETS {
        let p = assets.source(src);
        if !p.is_file() {
            ctx.say(format!("FAIL: {} 부재", p.display()));
            return 1;
        }
    }
    ctx.say(format!(
        "대상 사용자(sudoers 위임): {user} · 모드: {}",
        if ctx.apply { "APPLY" } else { "DRY-RUN" }
    ));

    // ① memwatch.
    ctx.say(format!(
        "① mem_watchdog → {} + systemd enable --now (임계 {} MiB · 출처 manifest host_safety.mem_floor_mib = {})",
        units::MEMWATCH_BIN,
        node.mem_floor_mib,
        node.mem_floor_source
    ));
    if ctx.apply {
        let src = assets.source(units::HOST_SAFETY_ASSETS[0].1);
        ctx.step(
            &format!("install -m 0755 {} {}", src.display(), units::MEMWATCH_BIN),
            |h| {
                h.install_file(&src, units::MEMWATCH_BIN, 0o755)
                    .map_err(|e| e.to_string())
            },
        );
        let unit = format!("{UNIT_DIR}/{MEMWATCH_UNIT}");
        ctx.step(&format!("install -m 0644 <memwatch unit> {unit}"), |h| {
            h.write(
                &unit,
                &units::memwatch_service(node.mem_floor_mib, &common::unit_path_env(h)),
                0o644,
            )
            .map_err(|e| e.to_string())
        });
        ctx.host.run(&["systemctl", "daemon-reload"]);
        ctx.host
            .run(&["systemctl", "enable", "--now", MEMWATCH_UNIT]);
        ctx.host.pause(1);
        if ctx
            .host
            .run(&["systemctl", "is-active", "--quiet", MEMWATCH_UNIT])
            .ok()
        {
            ctx.say("  ✓ easy-vllm-memwatch active");
        } else {
            ctx.say("  ✗ easy-vllm-memwatch 비활성 — journalctl -u easy-vllm-memwatch 확인");
            ctx.fail = true;
        }
    } else {
        println!("            (dry-run) systemctl enable --now {MEMWATCH_UNIT}");
    }

    // ② drop-caches helper + sudoers.
    ctx.say(format!(
        "② vllm-drop-caches → {BIN} + sudoers.d/easy-vllm-host-safety ({user} 단일 경로 NOPASSWD)"
    ));
    if ctx.apply {
        let src = assets.source(units::HOST_SAFETY_ASSETS[1].1);
        ctx.step(
            &format!("install -m 0755 {} {}", src.display(), units::DROP_HELPER),
            |h| {
                h.install_file(&src, units::DROP_HELPER, 0o755)
                    .map_err(|e| e.to_string())
            },
        );
    }
    common::place_sudoers(&mut ctx, &user, "  ");
    if ctx.apply {
        if ctx.host.staged {
            ctx.say("  ⚠ 스테이징 루트 — 무암호 실행 자기검증은 대상 호스트에서 'sudo -n /usr/local/sbin/vllm-drop-caches' 로 확인");
        } else if ctx
            .host
            .run(&["sudo", "-n", "-u", &user, "sudo", "-n", units::DROP_HELPER])
            .ok()
        {
            ctx.say(format!("  ✓ {user} 무암호 실행 검증"));
        } else {
            // In a root context this self-check can be a false negative; the user's shell decides.
            ctx.say("  ⚠ 무암호 자기검증 미통과 — 사용자 셸에서 'sudo -n /usr/local/sbin/vllm-drop-caches' 로 확인 필요");
        }
    }

    // ②b the discrete-only VRAM watchdog: the executable copy only (no resident unit — its budget is the serving's
    // applied one, known per serve). Unified = not applicable, said once.
    match &node.vram {
        None => ctx.say(format!(
            "②b VRAM 워치독: 미적용(gpu_memory_model=unified — discrete 전용) · {} 미배치",
            units::VRAMWATCH_BIN
        )),
        Some(vram) => {
            ctx.say(format!(
                "②b VRAM 워치독(discrete) → {} (여유 {} MiB · 출처 {}) · 상주 유닛 없음: 서빙마다 적용 예산과 함께 기동 · 라이브 미검증(픽스처 합격만)",
                units::VRAMWATCH_BIN,
                vram.vram_margin_mib,
                vram.vram_margin_source
            ));
            if ctx.apply {
                let src = assets.source(units::HOST_SAFETY_ASSETS[2].1);
                ctx.step(
                    &format!("install -m 0755 {} {}", src.display(), units::VRAMWATCH_BIN),
                    |h| {
                        h.install_file(&src, units::VRAMWATCH_BIN, 0o755)
                            .map_err(|e| e.to_string())
                    },
                );
            }
        }
    }

    // ③ earlyoom.
    let deb_desc = deb
        .as_ref()
        .map(|d| format!("로컬 .deb({})", d.display()))
        .unwrap_or_else(|| "apt".into());
    ctx.say(format!("③ earlyoom: {deb_desc} 설치 + '-m 4(≈4% · 노드 워치독 {} MiB 아래의 최후선) --prefer vLLM 계열 --avoid 핵심데몬'", node.mem_floor_mib));
    common::ensure_earlyoom(
        &mut ctx,
        deb.as_deref(),
        false,
        "  ",
        "오프라인이면 --earlyoom-deb=<path> 지정",
    );

    // ④ kdump: removed.
    ctx.say(
        "④ kdump: 폐지됨(2026-07-31) — 사후 포착은 node_blackbox --level=L3 의 efi_pstore 가 담당",
    );
    ctx.say("   기존 kdump 가 남아 있다면 그것이 efi_pstore 를 막고 있다: install_node_blackbox.sh --apply --level=L3");

    // ⑤ SBSA hardware watchdog.
    let mut arm = !a.no_watchdog;
    ctx.say(format!(
        "⑤ SBSA 하드웨어 워치독: {}",
        if arm {
            format!("RuntimeWatchdogSec={}s 무장", a.watchdog_sec)
        } else {
            "건너뜀(--no-watchdog)".into()
        }
    ));
    if arm && !ctx.host.exists(WD_SYS) {
        // Absent is not a failure, but it is said: this node has no hard-lockup recovery layer.
        ctx.say(format!(
            "  ⚠ {WD_SYS} 부재 — 이 플랫폼엔 하드웨어 워치독이 없다. **하드 락업 복구 계층 없음**."
        ));
        ctx.say("    (예방 계층 thermal_watchdog 은 여전히 유효하다 — install_node_blackbox.sh --level=L1)");
        arm = false;
    }
    if arm {
        let rd = |f: &str, d: &str| {
            ctx.host
                .read_trim(&format!("{WD_SYS}/{f}"))
                .unwrap_or_else(|| d.to_string())
        };
        let (id, state, tmo, opt) = (
            rd("identity", "unknown"),
            rd("state", "unknown"),
            rd("timeout", "unknown"),
            rd("options", "0"),
        );
        ctx.say(format!(
            "  장치: {id} · 현재 state={state} · timeout={tmo}s · options={opt}"
        ));
        let pre = parse_options(&opt) & WDIOF_PRETIMEOUT != 0;
        if pre {
            ctx.say(format!("  pretimeout 지원됨 → 2 단계(WS0 panic → WS1 reset) 사용: RuntimeWatchdogPreSec={}s", sec / 2));
        } else {
            ctx.say("  pretimeout 미지원(options 에 WDIOF_PRETIMEOUT 없음) → 1 단계 리셋만. RuntimeWatchdogPreSec 생략.");
        }
        ctx.say(format!("  drop-in → {WD_DROPIN} (system.conf 원본은 건드리지 않는다 — 패키지 갱신과 충돌하지 않게)"));
        if ctx.apply {
            if let Err(e) = ctx.host.write(WD_DROPIN, &watchdog_dropin(sec, pre), 0o644) {
                ctx.say(format!("  ✗ 실패({e}): {WD_DROPIN}"));
                ctx.fail = true;
            }
            // daemon-reload does not reach PID 1's own system.conf; daemon-reexec does. Without it the file is placed
            // and the watchdog stays off while the install looks complete.
            ctx.host.run(&["systemctl", "daemon-reexec"]);
            ctx.host.pause(1);
            let now = ctx
                .host
                .read_trim(&format!("{WD_SYS}/state"))
                .unwrap_or_else(|| "unknown".into());
            let usec = ctx
                .host
                .run(&["systemctl", "show", "-p", "RuntimeWatchdogUSec", "--value"]);
            let usec = if usec.ok() {
                usec.stdout.trim().to_string()
            } else {
                "unknown".into()
            };
            if now == "active" {
                let t = ctx
                    .host
                    .read_trim(&format!("{WD_SYS}/timeout"))
                    .unwrap_or_default();
                ctx.say(format!("  ✓ 하드웨어 워치독 active (timeout={t}s · systemd RuntimeWatchdogUSec={usec})"));
            } else {
                ctx.say(format!(
                    "  ✗ 무장 실패 — state={now} (systemd RuntimeWatchdogUSec={usec})"
                ));
                ctx.say(format!("    확인: cat {WD_DROPIN} · systemctl show -p RuntimeWatchdogUSec · journalctl -b -u init.scope"));
                ctx.fail = true;
            }
        }
    }

    if !ctx.apply {
        ctx.say(format!("DRY-RUN 종료 — 실제 설치: sudo bash {me} --apply --manifest {manifest_path}"));
        return 0;
    }
    let active = |u: &str| {
        ctx.host
            .run(&["systemctl", "is-active", u])
            .stdout
            .trim()
            .to_string()
    };
    let sudoers = if ctx.host.is_file(units::SUDOERS_FRAGMENT) {
        "ok"
    } else {
        "missing"
    };
    let hw = ctx
        .host
        .read_trim(&format!("{WD_SYS}/state"))
        .unwrap_or_else(|| "none".into());
    ctx.say(format!(
        "설치 요약: memwatch={} · earlyoom={} · sudoers={sudoers} · hw-watchdog={hw}",
        active(MEMWATCH_UNIT),
        active("earlyoom")
    ));
    if ctx.fail {
        1
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn dropin_and_options() {
        assert!(super::watchdog_dropin(60, false).ends_with("[Manager]\nRuntimeWatchdogSec=60s\n"));
        assert!(super::watchdog_dropin(60, true)
            .ends_with("RuntimeWatchdogSec=60s\nRuntimeWatchdogPreSec=30s\n"));
        assert_eq!(super::parse_options("0x81a0") & super::WDIOF_PRETIMEOUT, 0);
        assert_ne!(super::parse_options("0x0200") & super::WDIOF_PRETIMEOUT, 0);
    }
}
