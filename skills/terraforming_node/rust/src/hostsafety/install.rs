//! `bb_host install` — the node blackbox installer (plan_26073109 §Phase 3·§Phase 5), formerly
//! `install_node_blackbox.sh` (that path is now its launcher).
//!
//! Files and units always arrive on the node; `--level` only chooses what is enabled:
//!   L1  no reboot     collector · ETA watchdog · thermal/power watchdog · events · lifecycle · drop-caches · earlyoom
//!   L2  no reboot     netconsole cross streaming (multi only — single is recorded as N/A)
//!   L3  one reboot    post-mortem capture = efi_pstore secured (crashkernel and ramoops removed)
//!
//! The L3 design was reversed by the five crash tests of 2026-07-31 (testlog_26073113): kdump wrote 0/4 vmcores
//! (makedumpfile lacks kernel 6.17), booted its crash kernel 1/4, and an armed kdump blocks pstore outright
//! (crash_kexec_post_notifiers=N: panic() jumps to kexec before kmsg_dump) while reserving 2.25 GiB; ramoops cannot
//! survive a reset on this platform (the firmware clears DRAM); efi_pstore caught a panic with kdump down. So L3 takes
//! things away.
//!
//! Exit codes: 0 = success or help · 1 = precondition, install or verification failure · 2 = invalid arguments. The default
//! is a dry-run; the reboot is a human step and this program never reboots.
use super::common::{self, Assets, Ctx, PANIC_PROMOTE_BODY};
use super::host::{chown_tree, invoking_user, owner_name, systemd_hint, Host};
use super::units::{self, BIN, ETC, UNIT_DIR};
use super::{clock, netconsole};

pub struct Args {
    pub root: std::path::PathBuf,
    pub apply: bool,
    pub level: String,
    pub suggest_ramoops: bool,
    pub logs_root: Option<String>,
    pub user: Option<String>,
    pub node_id: Option<String>,
    pub now: Option<String>,
    /// The node manifest (`output/<topology>/manifest.yaml`); required: the ETA band is its `host_safety.mem_floor_mib`.
    pub manifest: Option<String>,
}

const PREFIX: &str = "bb-install";

pub fn run(a: Args) -> i32 {
    if !matches!(a.level.as_str(), "L1" | "L2" | "L3") {
        eprintln!("[{PREFIX}] --level 은 L1|L2|L3");
        return 2;
    }
    let assets = match Assets::locate() {
        Ok(x) => x,
        Err(e) => {
            eprintln!("[{PREFIX}] FAIL: {e}");
            return 1;
        }
    };
    let mut ctx = Ctx {
        host: Host::new(&a.root),
        apply: a.apply,
        prefix: PREFIX,
        fail: false,
    };
    let me = assets.nb_launcher("install_node_blackbox.sh");
    if a.suggest_ramoops {
        return suggest_ramoops(&ctx);
    }
    // The ETA dual rule's absolute band is the node floor of the manifest (plan_26120817 D12 · no default); it is read
    // before anything happens so an incomplete manifest stops a dry-run as well.
    let Some(manifest_arg) = a.manifest.as_deref().filter(|m| !m.is_empty()) else {
        eprintln!("[{PREFIX}] --manifest <output/<topology>/manifest.yaml> 필수 — ETA 절대밴드(abs_band_mib)는 manifest host_safety.mem_floor_mib 에서만 읽는다(기본값 없음)");
        return 2;
    };
    let manifest_path = match std::fs::canonicalize(manifest_arg) {
        Ok(p) => p.display().to_string(),
        Err(e) => {
            eprintln!("[{PREFIX}] FAIL(설치 거부 — 아무것도 바꾸지 않았다): {manifest_arg} 판독 실패: {e}");
            return 1;
        }
    };
    let (band_mib, band_source) = match crate::blackbox_eta::manifest_band(&manifest_path) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("[{PREFIX}] FAIL(설치 거부 — 아무것도 바꾸지 않았다): {e}");
            return 1;
        }
    };
    let hard_floor = match crate::blackbox_eta::manifest_hard_floor(&manifest_path) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("[{PREFIX}] FAIL(설치 거부 — 아무것도 바꾸지 않았다): {e}");
            return 1;
        }
    };
    if hard_floor.is_none()
        && band_mib <= crate::blackbox_eta::default_float("hard_floor_mib") as i64
    {
        eprintln!("[{PREFIX}] FAIL(설치 거부 — 아무것도 바꾸지 않았다): mem_floor_mib must exceed legacy hard_floor_mib; declare an approved hard floor");
        return 1;
    }
    if ctx.apply && !ctx.host.privileged() {
        ctx.say(common::privilege_refusal(
            &ctx,
            &format!(
                "sudo bash {me} --apply --level={} --manifest {manifest_path}",
                a.level
            ),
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
    // L3 handles the host kernel and boot loader; under WSL2 those belong to Windows (Hyper-V).
    if super::host::is_wsl(&ctx.host) && a.level == "L3" {
        ctx.say(
            "FAIL: --level=L3 은 WSL2 에서 적용 불가(커널·부트로더가 Windows 소유) — L1 을 쓴다",
        );
        return 1;
    }
    // node_id: fail-loud, no default (a hostname fallback baked wrong paths into the units).
    let repo = assets.repo();
    let Some(node_id) = common::node_id(repo.as_deref(), a.node_id.as_deref()) else {
        return 1;
    };
    let logs_root = a.logs_root.clone().unwrap_or_else(|| {
        repo.as_ref()
            .map(|r| r.join("docs/logs").display().to_string())
            .unwrap_or_else(|| "docs/logs".into())
    });
    let node_dir = format!("{logs_root}/{node_id}");
    let user = a.user.clone().unwrap_or_else(invoking_user);

    // Preconditions: every installed copy is a byte copy of a built executable.
    for (_, src) in units::BLACKBOX_ASSETS {
        let p = assets.source(src);
        let ok = std::fs::metadata(&p).map(|m| m.is_file()).unwrap_or(false);
        if !ok {
            let build = assets.rust.join("../../../scripts/build_rust_packages.sh");
            ctx.say(format!(
                "FAIL: Rust 실행파일 부재: {} — 먼저 bash {}",
                p.display(),
                build.display()
            ));
            return 1;
        }
    }

    ctx.say(format!(
        "노드={node_id} · 레벨={} · 모드={}",
        a.level,
        if ctx.apply { "APPLY" } else { "DRY-RUN" }
    ));
    ctx.say(format!("로그 루트={node_dir} · 위임 사용자={user}"));

    // 0. placement (every level).
    ctx.say(format!(
        "0. 스크립트 배치 → {BIN} · 설정 → {ETC} · 로그 루트 준비"
    ));
    ctx.step(&format!("install -d -m 0755 {ETC}"), |h| {
        h.mkdir(ETC, 0o755, None).map_err(|e| e.to_string())
    });
    align_ancestors(&mut ctx, &node_dir, &user);
    for d in ["", "/samples", "/events", "/rollup"] {
        let dir = format!("{node_dir}{d}");
        ctx.step(
            &format!("install -d -m 0775 -o {user} -g {user} {dir}"),
            |h| h.mkdir(&dir, 0o775, Some(&user)).map_err(|e| e.to_string()),
        );
    }
    // Files already in the tree are re-owned too: whoever writes `events/<month>.jsonl` first owns it, and a root owner
    // makes `blackbox_session declare-budget` die with EACCES (2026-08-01 Sub).
    let nd = node_dir.clone();
    ctx.step(&format!("chown -R {user}:{user} {node_dir}"), |h| {
        chown_tree(&h.p(&nd), &user).map_err(|e| e.to_string())
    });
    for (name, src) in units::BLACKBOX_ASSETS {
        let p = assets.source(src);
        let dst = format!("{BIN}/{name}");
        ctx.step(&format!("install -m 0755 {} {dst}", p.display()), |h| {
            h.install_file(&p, &dst, 0o755).map_err(|e| e.to_string())
        });
    }
    // rc 0 is not "usable": read every copy back (present, executable, not empty).
    if ctx.apply {
        let mut missing = 0;
        for (name, _) in units::BLACKBOX_ASSETS {
            let dst = format!("{BIN}/{name}");
            let meta = std::fs::metadata(ctx.host.p(&dst));
            let reason = match &meta {
                Err(_) => Some("미설치"),
                Ok(m) if !m.is_file() => Some("미설치"),
                Ok(m) if std::os::unix::fs::PermissionsExt::mode(&m.permissions()) & 0o111 == 0 => {
                    Some("실행권한 없음")
                }
                Ok(m) if m.len() == 0 => Some("빈 파일"),
                Ok(_) => None,
            };
            if let Some(r) = reason {
                ctx.say(format!("   ✗ {r}: {}", ctx.host.p(&dst).display()));
                ctx.fail = true;
                missing += 1;
            }
        }
        if missing == 0 {
            ctx.say(format!(
                "   ✓ {BIN} 배치 {}종 실재·실행권한 확인",
                units::BLACKBOX_ASSETS.len()
            ));
        } else {
            ctx.say(format!("   ✗ {BIN} 배치 {missing} 종 결손 — 위 ✗ 확인"));
        }
    }

    // ETA constants from the envelope (feedback wiring, plan_26081415 C2-4); an unknown key is refused by blackbox_eta.
    let etc_eta = ctx
        .host
        .p(&format!("{ETC}/eta_params.env"))
        .display()
        .to_string();
    let etc_tp = ctx
        .host
        .p(&format!("{ETC}/thermal_params.env"))
        .display()
        .to_string();
    let node_dir_host = ctx.host.p(&node_dir).display().to_string();
    ctx.say(format!(
        "   ETA 상수 생성 → {ETC}/eta_params.env (envelope 환류 + 하한 가드 통과 시에만 기록 · 절대밴드 {band_mib} MiB = {band_source})"
    ));
    if ctx.apply {
        let eta = assets
            .node_blackbox
            .join("blackbox_eta.sh")
            .display()
            .to_string();
        let hard_set = hard_floor
            .as_ref()
            .map(|(mib, _)| format!("hard_floor_mib={mib}"));
        let band_set = format!("abs_band_mib={band_mib}");
        let mut args = vec![
            "bash",
            eta.as_str(),
            "--node-dir",
            node_dir_host.as_str(),
            "--emit-params",
            etc_eta.as_str(),
            "--set",
            band_set.as_str(),
            "--abs-band-source",
            band_source.as_str(),
        ];
        if let Some(ref setting) = hard_set {
            args.extend(["--set", setting.as_str()]);
        }
        if let Some((mib, source)) = &hard_floor {
            ctx.say(format!("   절대 바닥 {mib} MiB = {source}"));
        }
        if ctx.host.run(&args).ok() {
            ctx.say(format!(
                "   ✓ eta_params.env (envelope={node_dir}/envelope.json 반영)"
            ));
        } else {
            ctx.say("   ✗ ETA 파라미터 거부(하한 가드 또는 envelope 키 불일치) — 설치 중단");
            ctx.say(format!("     키 불일치면: {BIN}/easy-vllm-bb-regen-envelope --node-dir {node_dir} regen --now <ISO>"));
            return 1;
        }
    }
    ctx.say(format!(
        "   열·전력 상수 생성 → {ETC}/thermal_params.env (하한 가드 통과 시에만 기록)"
    ));
    if ctx.apply {
        // The GPU power axis is armed for the calibrated GPU only; the model name is a host fact (nvidia-smi). sudo's PATH
        // lacks the WSL2 driver store, so the host's own nvidia-smi is run by its path; elsewhere PATH decides as before.
        let smi = common::nvidia_smi_path(&ctx.host)
            .map(|abs| ctx.host.p(&abs).display().to_string())
            .unwrap_or_else(|| "nvidia-smi".to_string());
        let gpu = ctx
            .host
            .run(&[&smi, "--query-gpu=name", "--format=csv,noheader"]);
        let gpu_model = if gpu.ok() {
            gpu.stdout.lines().next().unwrap_or("").to_string()
        } else {
            String::new()
        };
        let thermal = assets
            .node_blackbox
            .join("blackbox_thermal.sh")
            .display()
            .to_string();
        let mut argv = vec!["bash", thermal.as_str(), "--emit-params", etc_tp.as_str()];
        if !gpu_model.is_empty() {
            argv.extend(["--gpu-model", gpu_model.as_str()]);
        }
        if ctx.host.run(&argv).ok() {
            ctx.say("   ✓ thermal_params.env");
        } else {
            ctx.say("   ✗ 열·전력 파라미터 거부(하한 가드) — 설치 중단");
            return 1;
        }
    }

    // Units (always placed).
    let unit_list = units::blackbox_units(
        BIN,
        ETC,
        &node_dir,
        &manifest_path,
        &common::unit_path_env(&ctx.host),
    );
    ctx.say("   systemd 유닛 6종 배치(collect·watchdog·thermal·events.timer·lifecycle.timer)");
    if ctx.apply {
        for (name, body) in &unit_list {
            let dst = format!("{UNIT_DIR}/{name}");
            if let Err(e) = ctx.host.write(&dst, body, 0o644) {
                ctx.say(format!("   ✗ 실패({e}): {dst}"));
                ctx.fail = true;
            }
        }
    } else {
        println!("            (dry-run) write_units");
    }

    // L1.
    ctx.say("L1. 수집기·ETA 워치독·열전력 워치독·이벤트·수명 활성화 + sudoers + earlyoom");
    ctx.cmd(&["systemctl", "daemon-reload"]);
    for u in units::L1_ENABLE {
        ctx.cmd(&["systemctl", "enable", "--now", u]);
    }
    for u in units::L1_RESTART {
        ctx.cmd(&["systemctl", "try-restart", u]);
    }
    ctx.say(format!(
        "   sudoers 단일 NOPASSWD 엔트리({user} → vllm-drop-caches)"
    ));
    common::place_sudoers(&mut ctx, &user, "   ");
    ctx.say("   earlyoom (프로세스-레벨 최후선 — 빌드 평면까지 커버)");
    let offline = assets.node_blackbox.join("offline");
    let deb = common::staged_deb(&offline);
    common::ensure_earlyoom(
        &mut ctx,
        deb.as_deref(),
        true,
        "   ",
        &format!("오프라인이면 {}/ 에 .deb 스테이징", offline.display()),
    );

    // L2.
    if a.level == "L2" || a.level == "L3" {
        ctx.say("L2. netconsole 교차 스트리밍 (multi 전용)");
        let multi = repo.as_ref().map(|r| r.join("output/multi/manifest.yaml"));
        match multi.filter(|m| m.is_file()) {
            Some(manifest) => {
                let ok = netconsole::install(&ctx.host, ctx.apply, &manifest);
                if ctx.apply && !ok {
                    ctx.say("   ✗ 실패: netconsole 설치");
                    ctx.fail = true;
                }
            }
            None => {
                ctx.say("   N/A: multi manifest 부재 = 단일노드 → netconsole 미적용(정직 기록)");
                ctx.say("        single 의 사후 포착은 L3 efi_pstore 가 담당한다(peer 불요 · 패닉 경로 한정)");
            }
        }
    }

    // L3.
    if a.level == "L3" {
        l3(&mut ctx);
    }

    // Immediate verification (fresh output, not a claim).
    println!();
    ctx.say("═══ 설치 직후 검증 ═══");
    if !ctx.apply {
        println!();
        ctx.say(format!(
            "DRY-RUN 종료. 실제 설치: sudo bash {me} --apply --level={} --manifest {manifest_path}",
            a.level
        ));
        return 0;
    }
    for u in ["easy-vllm-blackbox-collect", "easy-vllm-blackbox-watchdog"] {
        if ctx.host.run(&["systemctl", "is-active", "--quiet", u]).ok() {
            ctx.say(format!("  ✓ {u} active"));
        } else {
            ctx.say(format!("  ✗ {u} 비활성 — journalctl -u {u}"));
            ctx.fail = true;
        }
    }
    for t in [
        "easy-vllm-blackbox-events.timer",
        "easy-vllm-blackbox-lifecycle.timer",
    ] {
        if ctx.host.run(&["systemctl", "is-active", "--quiet", t]).ok() {
            ctx.say(format!("  ✓ {t} active"));
        } else {
            ctx.say(format!("  ✗ {t} 비활성"));
            ctx.fail = true;
        }
    }
    if std::fs::metadata(ctx.host.p(&format!("{ETC}/eta_params.env")))
        .map(|m| m.len() > 0)
        .unwrap_or(false)
    {
        ctx.say(format!("  ✓ {ETC}/eta_params.env"));
    } else {
        ctx.say("  ✗ eta_params.env 없음");
        ctx.fail = true;
    }
    ctx.host.pause(3);
    // Today's sample file: the collector names it by the current UTC date (a runtime fact).
    let day = match a.now.as_deref() {
        Some(now) => now.get(..10).unwrap_or(now).to_string(),
        None => clock::utc_date_today(),
    };
    let today = format!("{node_dir}/samples/{day}.csv");
    match ctx.host.read(&today).filter(|s| !s.is_empty()) {
        Some(body) => ctx.say(format!(
            "  ✓ 샘플 기록 확인: {} 줄 — {today}",
            body.lines().count()
        )),
        None => {
            ctx.say("  ✗ 샘플 미기록 — journalctl -u easy-vllm-blackbox-collect");
            ctx.fail = true;
        }
    }
    // The reservation is judged == 0, not printed for a human to read. A kernel with no kexec plane cannot hold one.
    let no_kexec = common::kexec_plane_absent(&ctx.host);
    match ctx
        .host
        .read_trim("/sys/kernel/kexec_crash_size")
        .filter(|s| !s.is_empty())
    {
        None if no_kexec => ctx.say(
            "  ✓ kexec 평면 부재(kexec_crash_size·kexec_crash_loaded 없음 — 커널에 kexec/crash dump 미구성 · WSL2 등): 크래시 커널 예약 불가",
        ),
        None => {
            ctx.say(
                "  ✗ /sys/kernel/kexec_crash_size 를 읽지 못했다 — 예약 여부를 **판정할 수 없다**",
            );
            ctx.fail = true;
        }
        Some(v) if a.level != "L3" && v.trim().parse::<u64>().is_ok() => {
            ctx.say(format!("  kdump 예약 {v} bytes 유지 (예약 해제는 L3 조건)"))
        }
        Some(v) if v.trim().parse::<i64>() == Ok(0) => {
            ctx.say("  ✓ kdump 예약 0 bytes (kexec_crash_size=0 — pstore 경로가 열려 있다)")
        }
        Some(v) => {
            ctx.say(format!("  ✗ kdump 예약 잔존: {v} bytes (kexec_crash_size≠0 — panic 이 kexec 로 점프해 pstore 차단)"));
            ctx.say("    L3 는 crashkernel 을 GRUB 에서 걷어냈으므로 **재부팅 1회** 뒤 0 이 되어야 한다.");
            ctx.say(format!(
                "    재부팅 뒤 재판정: bash {} --check",
                assets.nb_launcher("verify_node_blackbox.sh")
            ));
            ctx.fail = true;
        }
    }
    ctx.say("     ⚠ /proc/iomem grep 로 예약을 판정하지 말 것 — kptr_restrict 로 전 항목이 0 으로 보인다(위음성 함정)");

    println!();
    let verify = assets.nb_launcher("verify_node_blackbox.sh");
    if a.level == "L3" {
        ctx.say("★ 다음 단계(사람): 재부팅 전 아래 확인 → 재부팅 → verify_node_blackbox.sh");
        // sudo is required: grub.cfg is root-only and an unreadable file must not be read as "removed".
        ctx.say("   sudo grep -c 'crashkernel=\\|reserve_mem=\\|ramoops\\.' /boot/grub/grub.cfg    # **0 이어야 정상**");
        ctx.say("   (sudo 없이 돌리지 말 것 — Permission denied 를 '제거됨'으로 오독한다)");
        ctx.say("   재부팅 후 기대: kexec_crash_size=0 · pstore backend=efi_pstore · MemTotal 약 +2.25 GiB");
    } else {
        ctx.say(format!("★ 다음 단계: bash {verify}"));
    }
    if ctx.fail {
        ctx.say("INSTALL FAIL — 위 ✗ 확인");
        1
    } else {
        ctx.say(format!("INSTALL PASS ({})", a.level));
        0
    }
}

/// The project path's ancestors are the delegated user's: `install -d` creates missing parents as root, and a root daemon
/// re-creating `work_dir/docs/logs` as root:root after the user removed the project locked the user out (2026-09-03).
fn align_ancestors(ctx: &mut Ctx, node_dir: &str, user: &str) {
    let Some(idx) = node_dir.find("/docs/logs/") else {
        return;
    };
    let root_dir = &node_dir[..idx];
    if root_dir.is_empty() {
        return;
    }
    let chain = [
        root_dir.to_string(),
        format!("{root_dir}/docs"),
        format!("{root_dir}/docs/logs"),
    ];
    for x in &chain {
        if !ctx.host.exists(x) {
            ctx.step(
                &format!("install -d -m 0775 -o {user} -g {user} {x}"),
                |h| h.mkdir(x, 0o775, Some(user)).map_err(|e| e.to_string()),
            );
        }
    }
    for x in &chain {
        let p = ctx.host.p(x);
        if std::fs::symlink_metadata(&p).is_ok_and(|m| m.is_dir())
            && owner_name(&p).as_deref() != Some(user)
        {
            ctx.say(format!(
                "   소유권 정렬: {x} ({}) → {user}",
                owner_name(&p).unwrap_or_default()
            ));
            ctx.step(&format!("chown {user}:{user} {x}"), |_| {
                super::host::chown(&p, user).map_err(|e| e.to_string())
            });
        }
    }
}

const PANIC_PROMOTE: &str = "/etc/sysctl.d/99-easy-vllm-panic-promote.conf";
pub const GRUB_DROPIN: &str = "/etc/default/grub.d/zz-easy-vllm-blackbox.cfg";
/// The GRUB drop-in L3 writes: no kernel parameter at all, kept as a marker that it was emptied on purpose.
pub const GRUB_DROPIN_BODY: &str = "\
# easy-vllm 노드블랙박스 — 커널 파라미터 없음(의도적).
#   2026-07-31 크래시 시험 5회 결과 crashkernel/ramoops 는 제거가 정답이다. 이 파일은 \"우리가
#   판단해서 비워 뒀다\"는 표시로 남긴다 — 파일이 없으면 다음 사람이 \"아직 설정 안 했나?\" 로
#   오독하고 되돌릴 수 있다. 근거: testlog_26073113 · bb_host install(L3).
";
const GRUB_CFG: &str = "/boot/grub/grub.cfg";
const GRUB_BAK: &str = "/boot/grub/grub.cfg.easy-vllm-install-backup";

/// L3: kdump disarmed (judged by `kexec_crash_loaded`), hang→panic promotion (judged by re-reading each key), systemd-pstore
/// archival (judged by `is-enabled`), and the GRUB drop-in emptied — regenerated only after a backup was secured.
fn l3(ctx: &mut Ctx) {
    ctx.say("L3. 사후 포착(efi_pstore) 확보 — **재부팅 1회 필요**");
    ctx.say("    · crashkernel(2.25 GiB 예약) 제거 → kexec 가 kmsg_dump 를 선점하지 못하게 한다");
    ctx.say("    · ramoops/reserve_mem 제거 → 이 플랫폼은 리셋 때 DRAM 이 초기화된다(직접 반증됨)");
    ctx.say("    · efi_pstore + systemd-pstore 아카이브 경로 확보");
    if ctx.apply {
        // ① kdump disarm: USE_KDUMP=0 (the package stays), stale KDUMP_CMDLINE dropped.
        let kt = "/etc/default/kdump-tools";
        if let Some(body) = ctx.host.read(kt) {
            let mut lines: Vec<String> = Vec::new();
            let mut set = false;
            for l in body.lines() {
                if l.starts_with("USE_KDUMP=") {
                    lines.push("USE_KDUMP=0".into());
                    set = true;
                } else if !l.starts_with("KDUMP_CMDLINE=") {
                    lines.push(l.to_string());
                }
            }
            if !set {
                lines.push("USE_KDUMP=0".into());
            }
            if let Err(e) = ctx.host.write(kt, &(lines.join("\n") + "\n"), 0o644) {
                ctx.say(format!("   ✗ 실패({e}): {kt} USE_KDUMP=0"));
                ctx.fail = true;
            }
        }
        // These two rcs cannot tell "package absent" (fine) from "disarm failed"; the verdict is the result state.
        ctx.host
            .run(&["systemctl", "disable", "--now", "kdump-tools"]);
        ctx.host.run(&["kdump-config", "unload"]);
        match ctx.host.read_trim("/sys/kernel/kexec_crash_loaded").filter(|s| !s.is_empty()) {
            None => {
                ctx.say("   ✗ /sys/kernel/kexec_crash_loaded 를 읽지 못했다 — kdump 무장 상태를 **판정할 수 없다**");
                ctx.fail = true;
            }
            Some(v) if v == "0" => {
                ctx.say("   ✓ kdump 무장 해제(USE_KDUMP=0 · 서비스 disable · kexec unload · kexec_crash_loaded=0)")
            }
            Some(v) => {
                ctx.say(format!("   ✗ kexec 크래시 이미지가 여전히 적재됨(kexec_crash_loaded={v}) — panic 이 pstore 를 못 탄다"));
                ctx.say("     확인: systemctl status kdump-tools · kdump-config status · /etc/default/kdump-tools");
                ctx.fail = true;
            }
        }
        // ② hang→panic promotion kept: a silent hang reaches no capture path; promoted, efi_pstore catches it.
        if let Err(e) = ctx.host.write(PANIC_PROMOTE, PANIC_PROMOTE_BODY, 0o644) {
            ctx.say(format!("   ✗ 실패({e}): {PANIC_PROMOTE}"));
            ctx.fail = true;
        }
        if let Err(e) = ctx
            .host
            .remove("/etc/sysctl.d/99-easy-vllm-kdump-trigger.conf")
        {
            ctx.say(format!(
                "   ✗ 실패({e}): /etc/sysctl.d/99-easy-vllm-kdump-trigger.conf 제거"
            ));
            ctx.fail = true;
        }
        let pp = ctx.host.p(PANIC_PROMOTE).display().to_string();
        let sp = ctx.host.run(&["sysctl", "-p", &pp]);
        // Expected values are derived from the file just written (restating them by hand would split the two).
        let mut bad = String::new();
        for line in PANIC_PROMOTE_BODY.lines() {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((k, want)) = line.split_once('=') else {
                continue;
            };
            let got = ctx.host.run(&["sysctl", "-n", k]);
            let got = if got.ok() {
                got.stdout.trim().to_string()
            } else {
                String::new()
            };
            if got != want {
                let shown = if got.is_empty() {
                    "<읽기실패>".to_string()
                } else {
                    got
                };
                bad.push_str(&format!(" {k}={shown}(기대 {want})"));
            }
        }
        if !bad.is_empty() {
            ctx.say(format!(
                "   ✗ hang→panic 승격 미반영(sysctl -p rc={}):{bad}",
                sp.code
            ));
            ctx.say(
                "     무음 hang 이 panic 으로 승격되지 않으면 efi_pstore 가 잡을 순간 자체가 없다",
            );
            ctx.fail = true;
        } else if !sp.ok() {
            ctx.say(format!("   ✗ hang→panic 승격 값은 맞지만 sysctl -p 가 실패했다(rc={}) — 재부팅 후 재적용이 보장되지 않는다", sp.code));
            ctx.fail = true;
        } else {
            ctx.say("   ✓ hang→panic 승격 sysctl 적용 확인 (이제 efi_pstore 를 먹인다)");
        }
        // ③ systemd-pstore archives pstore at boot and empties NVRAM; judged by is-enabled.
        let en_rc = ctx
            .host
            .run(&["systemctl", "enable", "systemd-pstore"])
            .code;
        let en = ctx
            .host
            .run(&["systemctl", "is-enabled", "systemd-pstore"])
            .stdout
            .trim()
            .to_string();
        match en.as_str() {
            "enabled" | "enabled-runtime" | "static" | "indirect" | "generated" => ctx.say(
                format!("   ✓ systemd-pstore 아카이브 활성(is-enabled={en} · NVRAM 누적 방지)"),
            ),
            "" => {
                ctx.say(format!("   ✗ systemd-pstore 유닛을 찾을 수 없다(enable rc={en_rc}) — NVRAM 이 비워지지 않아"));
                ctx.say(
                    "     EFI 변수가 누적되면 결국 패닉 로그 기록 자체가 실패한다(2026-07-31 근거)",
                );
                ctx.fail = true;
            }
            _ => {
                ctx.say(format!(
                    "   ✗ systemd-pstore 미활성(is-enabled={en} · enable rc={en_rc})"
                ));
                ctx.say("     확인: systemctl status systemd-pstore");
                ctx.fail = true;
            }
        }
    }
    // ④ GRUB: our drop-in emptied and kdump-tools' crashkernel removed.
    ctx.say("   GRUB drop-in: (비움) — crashkernel·reserve_mem·ramoops.* 전부 제거");
    if !ctx.apply {
        return;
    }
    let mut grub_ok = true;
    if !ctx.host.is_file(GRUB_CFG) {
        ctx.say(format!(
            "   ✗ {GRUB_CFG} 부재 — GRUB 갱신 전제가 성립하지 않는다"
        ));
        ctx.fail = true;
        grub_ok = false;
    } else {
        let size = ctx
            .host
            .backup_file(GRUB_CFG, GRUB_BAK)
            .map(|bytes| bytes.len())
            .unwrap_or(0);
        if size > 0 {
            ctx.say(format!("   ✓ GRUB 백업 확보: {GRUB_BAK} ({size} bytes)"));
        } else {
            ctx.say(format!(
                "   ✗ GRUB 백업 실패: {GRUB_BAK} — 되돌릴 수단 없이 grub.cfg 를 갱신하지 않는다"
            ));
            ctx.fail = true;
            grub_ok = false;
        }
    }
    let ktc = "/etc/default/grub.d/kdump-tools.cfg";
    if let Some(body) = ctx.host.read(ktc) {
        let stripped = strip_crashkernel(&body);
        if let Err(e) = ctx.host.write(ktc, &stripped, 0o644) {
            ctx.say(format!("   ✗ 실패({e}): {ktc} crashkernel 제거"));
            ctx.fail = true;
        }
    }
    if let Err(e) = ctx.host.write(GRUB_DROPIN, GRUB_DROPIN_BODY, 0o644) {
        ctx.say(format!("   ✗ 실패({e}): {GRUB_DROPIN}"));
        ctx.fail = true;
    }
    if !grub_ok {
        ctx.say("   ⊘ GRUB 재생성 건너뜀(백업 미확보) — 백업을 확보한 뒤 재실행하라");
    } else {
        let cfg = ctx.host.p(GRUB_CFG).display().to_string();
        let gr = if ctx.host.which("update-grub").is_some() {
            ctx.host.run(&["update-grub"])
        } else {
            ctx.host.run(&["grub-mkconfig", "-o", &cfg])
        };
        let nonempty = std::fs::metadata(ctx.host.p(GRUB_CFG))
            .map(|m| m.len() > 0)
            .unwrap_or(false);
        if !gr.ok() {
            ctx.say(format!(
                "   ✗ GRUB 재생성 실패(rc={}) — 복원: cp -a {GRUB_BAK} {GRUB_CFG}",
                gr.code
            ));
            ctx.fail = true;
        } else if !nonempty {
            ctx.say(format!(
                "   ✗ 재생성 후 {GRUB_CFG} 가 비었다 — 복원: cp -a {GRUB_BAK} {GRUB_CFG}"
            ));
            ctx.fail = true;
        } else {
            ctx.say(format!("   ✓ GRUB 갱신 · 백업={GRUB_BAK}"));
        }
    }
    if let Err(e) = ctx
        .host
        .remove("/etc/modules-load.d/easy-vllm-ramoops.conf")
    {
        ctx.say(format!(
            "   ✗ 실패({e}): /etc/modules-load.d/easy-vllm-ramoops.conf 제거"
        ));
        ctx.fail = true;
    }
}

/// `sed 's/ *crashkernel=[^ "]*//g'`.
fn strip_crashkernel(body: &str) -> String {
    let mut out = String::with_capacity(body.len());
    let mut rest = body;
    while let Some(i) = rest.find("crashkernel=") {
        let head = rest[..i].trim_end_matches(' ');
        out.push_str(head);
        let tail = &rest[i + "crashkernel=".len()..];
        let end = tail.find([' ', '"', '\n']).unwrap_or(tail.len());
        rest = &tail[end..];
    }
    out.push_str(rest);
    out
}

/// `--suggest-ramoops`: whether a ramoops reservation is syntactically possible here, and whether it would survive a
/// reset (a separate axis — the one that decides). No change is made.
fn suggest_ramoops(ctx: &Ctx) -> i32 {
    if !ctx.host.privileged() {
        ctx.say("FAIL: --suggest-ramoops 는 /proc/iomem 실주소가 필요해 root 여야 합니다(sudo).");
        ctx.say("      (비-root 는 kptr_restrict 로 전 항목이 0 으로 보여 오판을 부릅니다.)");
        return 1;
    }
    ctx.say("ramoops 예약 방식 판정 (플랫폼 실측 — 주소를 고르지 않는다)");
    println!();
    let has_dt = ctx.host.is_dir("/proc/device-tree");
    let has_reserve = ctx
        .host
        .read("/proc/kallsyms")
        .is_some_and(|s| s.contains("reserve_mem_find_by_name"));
    let mi = ctx.host.run(&["modinfo", "ramoops"]).stdout;
    let has_mem_name = mi.lines().any(|l| {
        l.strip_prefix("parm:")
            .is_some_and(|r| r.trim_start().starts_with("mem_name"))
    });
    let yn = |b: bool, no: &str| {
        if b {
            "있음".to_string()
        } else {
            no.to_string()
        }
    };
    println!(
        "  device-tree(reserved-memory 경로) : {}",
        yn(has_dt, "없음 → ACPI 부팅")
    );
    println!(
        "  커널 reserve_mem 지원             : {}",
        yn(has_reserve, "없음")
    );
    println!(
        "  ramoops mem_name 파라미터         : {}",
        yn(has_mem_name, "없음")
    );
    let un = |f: &str| ctx.host.run(&["uname", f]).stdout.trim().to_string();
    println!(
        "  커널                              : {} / {}",
        un("-r"),
        un("-m")
    );
    println!();
    if has_reserve && has_mem_name {
        ctx.say("예약 문법 판정: reserve_mem 방식 사용 **가능**(reserve_mem=…:4096:oops + ramoops.mem_name=oops).");
        ctx.say("                주소를 우리가 고르지 않으므로 메모리 손상 위험은 없다.");
    } else if has_dt {
        ctx.say("예약 문법 판정: reserve_mem 미지원 · device-tree 있음 → DT reserved-memory 가 정본 경로.");
        ctx.say("                cmdline 생주소 지정은 금지(예약되지 않은 RAM 을 덮어쓴다).");
    } else {
        ctx.say("예약 문법 판정: **불가** — reserve_mem 미지원 + device-tree 부재(ACPI).");
        ctx.say(
            "                arm64 는 x86 의 memmap= 이 없어 생주소 지정은 커널 메모리를 덮어쓴다.",
        );
    }
    println!();
    ctx.say("★ 잔존성 판정(별개 축 — 이쪽이 실제 쓸모를 결정한다)");
    let product = ctx
        .host
        .read_trim("/sys/devices/virtual/dmi/id/product_name")
        .unwrap_or_else(|| "unknown".into());
    if product.contains("DGX_Spark") || product.contains("DGX Spark") {
        ctx.say("   이 플랫폼(DGX Spark/GB10) = **ramoops 사용 금지**. 2026-07-31 직접 반증:");
        ctx.say("     · 같은 물리주소(0x1f68f8c000)로 3회 부팅 · 마커 기록 후 **정상** 재부팅");
        ctx.say("     · 결과: 'ramoops: error in header' · pstore 비어있음 → DRAM 이 리셋에 소멸");
        ctx.say("   정본 = efi_pstore(NVRAM). 단 **kdump 를 내려야** 기록된다(kexec 가 kmsg_dump 선점).");
        ctx.say("   설치: --level=L3 (crashkernel·ramoops 를 제거하고 efi_pstore 를 확보한다)");
    } else {
        ctx.say("   미검증 플랫폼. ramoops 를 쓰려면 크래시 없이 먼저 확인하라(비용 0):");
        ctx.say(
            "     ① pstore.backend=ramoops 로 부팅 → ② echo MARKER > /dev/kmsg → ③ **정상** reboot",
        );
        ctx.say(
            "     ④ 부팅 로그에 'error in header' 가 없고 /sys/fs/pstore 에 내용이 있으면 잔존 OK.",
        );
        ctx.say("   확인 못 했으면 efi_pstore 를 쓰라 — NVRAM 이라 리셋·전원차단을 견딘다.");
    }
    0
}

#[cfg(test)]
mod tests {
    #[test]
    fn crashkernel_is_stripped_like_the_sed() {
        assert_eq!(
            super::strip_crashkernel("GRUB_CMDLINE_LINUX_DEFAULT=\"$GRUB_CMDLINE_LINUX_DEFAULT crashkernel=2G,high crashkernel=256M,low\"\n"),
            "GRUB_CMDLINE_LINUX_DEFAULT=\"$GRUB_CMDLINE_LINUX_DEFAULT\"\n"
        );
        assert_eq!(super::strip_crashkernel("a b\n"), "a b\n");
    }
}
