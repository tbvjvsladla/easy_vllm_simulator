//! `bb_host verify` — the proof-of-capture gate (plan_26073109 §Phase 5), formerly `verify_node_blackbox.sh` (that path
//! is now its launcher).
//!
//! It exists because on 2026-07-30 kdump said `ready to kdump` on both nodes and wrote 0 vmcores: "ready" was a claim,
//! not evidence. The state authority is therefore `capture_proven` in `capture_verified.json`, written only by
//! `--post-crash`; `--check` and `--crash-test` carry a previous proof forward and never create or delete one.
//!
//! Modes: `--check` (default, non-destructive; checks that need a crash stay pending) · `--crash-test` (DESTRUCTIVE:
//! forced kernel panic and reboot, behind three gates) · `--post-crash` (after the reboot: efi_pstore landing confirmed).
//! Since the five crash tests of 2026-07-31 (testlog_26073113) an armed kdump is a defect (it blocks pstore and reserves
//! 2.25 GiB); post-mortem capture is netconsole on multi (4/4) and efi_pstore on single (1/1); ramoops is impossible here.
//!
//! Exit codes: 0 = no failed checks or help · 1 = precondition or check failure · 2 = invalid arguments ·
//! 3 = crash test refused.
use super::clock;
use super::common::{self, Assets};
use super::host::{invoking_user, Host};
use super::units;
use crate::bb::{JsonRef, OpenJson};
use agent_runtime_support::serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub struct Args {
    pub root: PathBuf,
    pub mode: Mode,
    pub node_id: Option<String>,
    pub logs_root: Option<String>,
    pub peer: Option<String>,
    pub confirm: Option<String>,
    pub now: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Check,
    Crash,
    Post,
}

impl Mode {
    fn name(self) -> &'static str {
        match self {
            Mode::Check => "check",
            Mode::Crash => "crash",
            Mode::Post => "post",
        }
    }
}

const PREFIX: &str = "bb-verify";

fn say(m: impl AsRef<str>) {
    println!("[{PREFIX}] {}", m.as_ref());
}

/// The verdicts of one run, in order, and their counts.
#[derive(Default)]
struct Tally {
    pass: u32,
    fail: u32,
    pend: u32,
    results: Vec<(String, &'static str)>,
    /// The capture platform the L3 section judged: `efi`, or `no-efi-plane` where efi_pstore cannot exist.
    capture_platform: Option<&'static str>,
}

/// The EFI variable plane efi_pstore writes to. Without it (WSL2, a BIOS boot) there is no L3 capture path.
const EFI_PLANE: &str = "/sys/firmware/efi";

/// What `/sys/module/pstore/parameters/backend` reads when no backend is registered. WSL2 prints the kernel's NULL as
/// `(null)`; that is no capture path, and the crash test must not panic a node on it.
const NO_PSTORE_BACKEND: [&str; 4] = ["", "(none)", "null", "(null)"];

impl Tally {
    fn ok(&mut self, msg: impl AsRef<str>, id: impl Into<String>) {
        self.pass += 1;
        println!("  ✓ {}", msg.as_ref());
        self.results.push((id.into(), "pass"));
    }
    fn bad(&mut self, msg: impl AsRef<str>, id: impl Into<String>) {
        self.fail += 1;
        println!("  ✗ {}", msg.as_ref());
        self.results.push((id.into(), "fail"));
    }
    fn pend(&mut self, msg: impl AsRef<str>, id: impl Into<String>) {
        self.pend += 1;
        println!("  … {}", msg.as_ref());
        self.results.push((id.into(), "pending"));
    }
    fn na(&mut self, msg: impl AsRef<str>, id: impl Into<String>) {
        println!("  – {} (해당 없음)", msg.as_ref());
        self.results.push((id.into(), "n/a"));
    }
}

/// The carried-forward `capture_proven` of a previous `capture_verified.json` as one JSON line, or `null`. A schema-1
/// record (no `capture_proven`, `mode == "post"` with a `verified_utc`) is converted; any read or parse failure is `null`.
pub fn carried_proof(path: &Path) -> String {
    fn proof(path: &Path) -> Option<OpenJson> {
        let text = std::fs::read_to_string(path).ok()?;
        let record = OpenJson::parse(&text).ok()?;
        let record = record.as_ref();
        if let Some(proof) = record
            .get("capture_proven")
            .filter(|value| value.is_object())
        {
            return proof.truthy().then(|| proof.to_owned());
        }
        let verified = record.get("verified_utc").is_some_and(JsonRef::truthy);
        if record.get("mode").and_then(JsonRef::text).as_deref() != Some("post") || !verified {
            return None;
        }
        Some(OpenJson::object(
            [
                ("proven_utc", "verified_utc"),
                ("pass", "pass"),
                ("fail", "fail"),
                ("pending", "pending"),
            ]
            .into_iter()
            .map(|(to, from)| {
                (
                    to,
                    record
                        .get(from)
                        .map_or(OpenJson::Native(Value::Null), JsonRef::to_owned),
                )
            }),
        ))
    }
    match proof(path) {
        Some(OpenJson::Native(proof)) => crate::pyhelp::dumps_unicode(&proof),
        Some(OpenJson::Historical(proof)) => {
            if proof.as_ref().has_surrogate() {
                "null".into()
            } else {
                crate::pyhelp::record_spaced(proof.as_ref(), false)
            }
        }
        None => "null".into(),
    }
}

fn hostname() -> String {
    let mut buf = [0u8; 256];
    // SAFETY: the buffer is writable for its full length; the result is NUL-terminated within it on success.
    let rc = unsafe { libc::gethostname(buf.as_mut_ptr().cast(), buf.len()) };
    if rc != 0 {
        return String::new();
    }
    let end = buf.iter().position(|b| *b == 0).unwrap_or(buf.len());
    String::from_utf8_lossy(&buf[..end]).into_owned()
}

/// `KEY=VALUE` lines of an env file (the subset the params files use: no quoting, `#` comments).
fn env_file(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|l| {
            let l = l.trim();
            if l.is_empty() || l.starts_with('#') {
                return None;
            }
            let (k, v) = l.strip_prefix("export ").unwrap_or(l).split_once('=')?;
            Some((
                k.trim().to_string(),
                v.trim().trim_matches('"').trim_matches('\'').to_string(),
            ))
        })
        .collect()
}

pub fn run(a: Args) -> i32 {
    let assets = match Assets::locate() {
        Ok(x) => x,
        Err(e) => {
            eprintln!("[{PREFIX}] FAIL: {e}");
            return 1;
        }
    };
    let host = Host::new(&a.root);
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
    let me = assets.nb_launcher("verify_node_blackbox.sh");
    // The destructive confirmation token keeps the hostname on purpose (plan_26081514 §3.4 · G2): it is a volatile CLI
    // input typed by a human, never written to a file; a role-based token would be the same on every node and would not
    // stop a paste on the wrong node.
    let crash_token = format!("CRASH-{}", hostname());
    if a.mode == Mode::Crash {
        return crash_test(&host, &node_dir, a.confirm.as_deref(), &crash_token);
    }
    let mut t = Tally::default();
    say(format!(
        "노드={node_id} · 모드={} · 로그={node_dir}",
        a.mode.name()
    ));
    println!();
    engines(&host, &assets, &mut t);
    l1_runtime(&host, &assets, &node_dir, a.now.as_deref(), &mut t);
    offbox(&host, &repo, a.peer.as_deref(), &mut t);
    l3(&host, &mut t);
    if a.mode == Mode::Post {
        post_crash(&host, &node_dir, &mut t);
    }
    record(&host, &node_dir, &node_id, a.mode, a.now.as_deref(), &t);
    // The crash-test advice is for a platform that can capture; where it cannot, a forced crash only kills the node.
    if t.pend > 0 && t.fail == 0 && t.capture_platform == Some("efi") {
        println!();
        say("보류 항목이 남았다. 사후 포착(efi_pstore)은 **강제 크래시 없이는 증명 불가**다:");
        say(format!(
            "   sudo bash {me} --crash-test --confirm={crash_token}     # 노드가 죽고 재부팅됨"
        ));
        say(format!("   (재부팅 후)  sudo bash {me} --post-crash"));
    }
    if t.fail == 0 {
        0
    } else {
        1
    }
}

/// `--crash-test`: three gates, then a marker and the panic. Gate 1: no vLLM container may be running — `docker ps`
/// must answer (an unanswered query is "cannot judge", not "not serving") and the match covers ID, image and name
/// (serving containers named without "vllm" exist: `mn-hy3-master`). This gate is deliberately wider than the
/// watchdog's kill filter: here an over-match only postpones a test. Gate 2: a capture path must exist (kdump loaded or
/// a pstore backend). Gate 3: the typed confirmation token.
fn crash_test(host: &Host, node_dir: &str, confirm: Option<&str>, token: &str) -> i32 {
    say("★★ 파괴적 시험: 강제 커널 패닉을 일으켜 사후 포착(efi_pstore)의 실동작을 증명한다.");
    say("   이 노드는 즉시 죽고 재부팅된다. SSH 도 끊긴다.");
    if !host.privileged() {
        say("FAIL: root 필요(sudo)");
        return 1;
    }
    let dps = host.run(&[
        "docker",
        "ps",
        "--filter",
        "status=running",
        "--format",
        "{{.ID}} {{.Image}} {{.Names}}",
    ]);
    if !dps.ok() {
        say("거부: docker 상태를 조회할 수 없다(rc≠0) — 서빙 여부를 **판정할 수 없으므로** 진행하지 않는다.");
        say(format!(
            "      docker 출력: {}{}",
            dps.stdout.trim_end(),
            dps.stderr.trim_end()
        ));
        return 3;
    }
    if let Some(hit) = dps
        .stdout
        .lines()
        .find(|l| l.to_lowercase().contains("vllm"))
    {
        say("거부: vLLM 컨테이너가 실행 중이다(이미지 또는 이름 매칭). 먼저 serve 를 내려라.");
        say(format!("      매칭: {hit}"));
        return 3;
    }
    let cks = host
        .read_trim("/sys/kernel/kexec_crash_size")
        .unwrap_or_else(|| "0".into());
    let ckl = host
        .read_trim("/sys/kernel/kexec_crash_loaded")
        .unwrap_or_else(|| "0".into());
    let psb = host
        .read_trim("/sys/module/pstore/parameters/backend")
        .unwrap_or_default();
    let psb_ok = !NO_PSTORE_BACKEND.contains(&psb.as_str());
    let kdump_loaded = cks.parse::<i64>().unwrap_or(0) > 0 && ckl == "1";
    let psb_shown = if psb.is_empty() {
        "none".to_string()
    } else {
        psb.clone()
    };
    if !kdump_loaded && !psb_ok {
        say(format!("거부: 포착 수단 부재(kexec_crash_size={cks} loaded={ckl} pstore_backend='{psb_shown}')."));
        say("      kdump 적재 또는 pstore 백엔드 등록 중 최소 하나가 필요하다.");
        return 3;
    }
    say(format!(
        "포착 수단: kdump_loaded={ckl} · pstore_backend='{psb_shown}'"
    ));
    if confirm != Some(token) {
        say(format!(
            "거부: 확인 문자열 불일치. 정말 실행하려면 --confirm={token} 를 붙여라."
        ));
        say(format!("      (kexec_crash_size={cks} · loaded={ckl} · 서빙 컨테이너 없음 = 나머지 전제는 충족)"));
        return 3;
    }
    say("전제 충족. 마커를 남기고 3초 후 패닉한다.");
    let now = clock::iso(clock::epoch_secs());
    if let Err(e) = std::fs::create_dir_all(host.p(node_dir)) {
        say(format!("FAIL: {node_dir} 디렉터리 생성 실패: {e}"));
        return 1;
    }
    let marker = format!("{node_dir}/.crash_test_marker");
    if let Err(e) = std::fs::write(host.p(&marker), format!("{now}\n")) {
        say(format!("FAIL: {marker} 기록 실패: {e}"));
        return 1;
    }
    // SAFETY: sync has no preconditions.
    unsafe { libc::sync() };
    if let Err(e) = std::fs::write(
        host.p("/dev/kmsg"),
        format!("easy-vllm-bb CRASH-TEST marker {now}\n"),
    ) {
        say(format!("FAIL: /dev/kmsg 기록 실패: {e}"));
        return 1;
    }
    host.pause(3);
    if let Err(e) = std::fs::write(host.p("/proc/sys/kernel/sysrq"), "1\n") {
        say(format!("FAIL: sysrq 활성화 실패: {e}"));
        return 1;
    }
    match std::fs::write(host.p("/proc/sysrq-trigger"), "c\n") {
        Err(e) => say(format!("FAIL: 커널 패닉 요청 실패: {e}")),
        Ok(()) => say("FAIL: 커널 패닉 없이 제어가 돌아왔다."),
    }
    1
}

/// A. The deterministic engines' self-tests (through their launchers), the stop contract of the two shell watchdogs,
/// and the installed copies: same bytes as their sources and, for the ELFs, a passing self-test run where installed.
fn engines(host: &Host, assets: &Assets, t: &mut Tally) {
    say("A. 결정론 엔진");
    let nb = &assets.node_blackbox;
    for (f, label) in [
        ("blackbox_eta.sh", "ETA 엔진"),
        ("blackbox_collect.sh", "수집기"),
        ("blackbox_events.sh", "이벤트 통합"),
        ("logs_lifecycle.sh", "수명 집행"),
        ("seed_from_journal.sh", "시드 임포터"),
        ("regen_envelope.sh", "포락선 재생성·키 정합"),
        ("blackbox_session.sh", "세션 사이드카"),
        ("blackbox_thermal.sh", "열·전력 포락선 엔진"),
    ] {
        let id = format!("selftest_{}", f.trim_end_matches(".sh"));
        let script = nb.join(f).display().to_string();
        if host.run(&["bash", &script, "--self-test"]).ok() {
            t.ok(format!("{label} self-test"), id);
        } else {
            t.bad(
                format!("{label} self-test 실패 — bash {script} --self-test"),
                id,
            );
        }
    }
    let eta = nb.join("mem_watchdog_eta.sh").display().to_string();
    if host.run(&["bash", &eta, "--self-test"]).ok() {
        t.ok("ETA 워치독 self-test", "selftest_watchdog");
    } else {
        t.bad("ETA 워치독 self-test 실패", "selftest_watchdog");
    }
    // The stop contract: a watchdog must die on SIGTERM (systemd stop) — `--self-test` cannot see this axis.
    for (p, label) in [
        (nb.join("mem_watchdog_eta.sh"), "ETA 워치독"),
        (assets.host_safety.join("mem_watchdog.sh"), "협역 워치독"),
    ] {
        if !p.is_file() {
            t.bad(
                format!("{label} 파일 부재 — {}", p.display()),
                "term_contract_missing",
            );
        } else if term_contract(&p) {
            t.ok(
                format!("{label} SIGTERM 정지 계약(2.5s 내)"),
                "term_contract",
            );
        } else {
            t.bad(format!("{label} 이 SIGTERM 으로 죽지 않는다 — 정지 불가(㉛ 회귀). 시그널 trap 에 exit 가 있는지 보라."), "term_contract");
        }
    }
    let tw = nb.join("thermal_watchdog.sh").display().to_string();
    if host.run(&["bash", &tw, "--self-test"]).ok() {
        t.ok("열·전력 워치독 self-test", "selftest_thermal_watchdog");
    } else {
        t.bad(
            format!("열·전력 워치독 self-test 실패 — bash {tw} --self-test"),
            "selftest_thermal_watchdog",
        );
    }
    // Freshness: the daemons run the copies, not the sources; a stale copy passes every source self-test.
    // The installer requires --manifest (the ETA band is read only from it); a remedy without it is refused by the very
    // command it names (2026-12-12). The checkout's own manifest is named when exactly one topology holds one.
    let manifest = match assets.repo() {
        Some(r) => {
            let found: Vec<String> = ["single", "multi"]
                .iter()
                .map(|t| r.join("output").join(t).join("manifest.yaml"))
                .filter(|p| p.is_file())
                .map(|p| p.display().to_string())
                .collect();
            if found.len() == 1 {
                found[0].clone()
            } else {
                "<output/<topology>/manifest.yaml>".to_string()
            }
        }
        None => "<output/<topology>/manifest.yaml>".to_string(),
    };
    let installer = format!(
        "{} --manifest {manifest}",
        assets.nb_launcher("install_node_blackbox.sh")
    );
    for (name, src) in units::BLACKBOX_ASSETS {
        if name == "vllm-drop-caches" {
            continue;
        }
        let dst = format!("{}/{name}", units::BIN);
        let id = format!("deployed_{name}");
        let src_p = assets.source(src);
        match (std::fs::read(host.p(&dst)), std::fs::read(&src_p)) {
            (Err(_), _) => t.bad(format!("배포본 부재: {dst}"), id),
            (Ok(a), Ok(b)) if a == b => t.ok(format!("배포본 최신 {name}"), id),
            _ => t.bad(
                format!(
                    "배포본 구버전 {name} — 소스≠{dst}. sudo bash {installer} --apply --level=L1"
                ),
                id,
            ),
        }
    }
    // Content equality does not prove the copy runs where it is installed (2026-09-01: a placement split); run it there.
    for name in DEPLOYED_EXEC {
        let d = host.p(&format!("{}/{name}", units::BIN));
        let id = format!("deployed_exec_{name}");
        let exec = std::fs::metadata(&d)
            .map(|m| std::os::unix::fs::PermissionsExt::mode(&m.permissions()) & 0o111 != 0)
            .unwrap_or(false);
        let elf = std::fs::read(&d)
            .map(|b| b.starts_with(b"\x7fELF"))
            .unwrap_or(false);
        if !exec {
            t.bad(format!("배포본 실행권한/부재: {}", d.display()), id);
        } else if elf
            && Command::new(&d)
                .arg("--self-test")
                .current_dir("/")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .map(|s| s.success())
                .unwrap_or(false)
        {
            t.ok(format!("배포본 실동작 {name} (Rust)"), id);
        } else {
            t.bad(format!("배포본이 **설치된 자리에서** 실패: {name} (Rust ELF 가 아니거나 self-test 실패 — 옛 Python 배포본이면 재설치). sudo bash {installer} --apply --level=L1"), id);
        }
    }
}

/// The installed ELF copies whose `--self-test` is run where they are installed, from `/` with no launcher.
pub const DEPLOYED_EXEC: [&str; 5] = [
    "easy-vllm-bb-eta",
    "easy-vllm-bb-collect",
    "easy-vllm-bb-events",
    "easy-vllm-bb-lifecycle",
    "easy-vllm-bb-regen-envelope",
];

/// Starts `/bin/bash <script>` with a `docker` that answers nothing and `BB_DRY_RUN=1`, waits 2 s, sends SIGTERM and gives it
/// 2.5 s to end.
fn term_contract(script: &Path) -> bool {
    let Ok(stub) =
        common::PrivateTempFile::write("bb-host-term", "docker", b"#!/bin/sh\nexit 0\n", 0o700)
    else {
        return false;
    };
    let inherited = std::env::var_os("PATH");
    let search = std::iter::once(stub.directory().to_path_buf())
        .chain(inherited.iter().flat_map(std::env::split_paths));
    let Ok(path) = std::env::join_paths(search) else {
        return false;
    };
    let Ok(mut child) = Command::new("/bin/bash")
        .arg(script)
        .env("PATH", path)
        .env("BB_DRY_RUN", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    else {
        return false;
    };
    std::thread::sleep(std::time::Duration::from_secs(2));
    // SAFETY: kill on the child's own pid.
    unsafe { libc::kill(child.id() as i32, libc::SIGTERM) };
    for _ in 0..25 {
        if matches!(child.try_wait(), Ok(Some(_))) {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    let _ = child.kill();
    let _ = child.wait();
    false
}

/// B. The L1 runtime: units, timers, earlyoom, the constants passing their floor guards, the hardware watchdog, a
/// growing sample file and no orphaned narrow watchdog.
fn l1_runtime(host: &Host, assets: &Assets, node_dir: &str, now: Option<&str>, t: &mut Tally) {
    println!();
    say("B. L1 런타임 (무재부팅 계층)");
    for u in [
        "easy-vllm-blackbox-collect",
        "easy-vllm-blackbox-watchdog",
        "easy-vllm-blackbox-thermal",
    ] {
        if host.run(&["systemctl", "is-active", "--quiet", u]).ok() {
            t.ok(format!("{u} active"), format!("unit_{u}"));
        } else {
            t.bad(
                format!("{u} 비활성 — journalctl -u {u}"),
                format!("unit_{u}"),
            );
        }
    }
    for u in [
        "easy-vllm-blackbox-events.timer",
        "easy-vllm-blackbox-lifecycle.timer",
    ] {
        if host.run(&["systemctl", "is-active", "--quiet", u]).ok() {
            t.ok(format!("{u} active"), format!("timer_{u}"));
        } else {
            t.bad(format!("{u} 비활성"), format!("timer_{u}"));
        }
    }
    if host
        .run(&["systemctl", "is-active", "--quiet", "earlyoom"])
        .ok()
    {
        t.ok("earlyoom active", "earlyoom");
    } else {
        t.bad("earlyoom 비활성", "earlyoom");
    }
    let etc = units::ETC;
    let get = |kv: &[(String, String)], k: &str, d: &str| {
        kv.iter()
            .rev()
            .find(|(a, _)| a == k)
            .map(|(_, v)| v.clone())
            .unwrap_or_else(|| d.to_string())
    };
    match host
        .read(&format!("{etc}/eta_params.env"))
        .filter(|s| !s.is_empty())
    {
        Some(body) => {
            t.ok(format!("ETA 상수 존재({etc}/eta_params.env)"), "eta_params");
            let kv = env_file(&body);
            let eta = assets
                .node_blackbox
                .join("blackbox_eta.sh")
                .display()
                .to_string();
            let sets = [
                format!("kill_latency_s={}", get(&kv, "BB_KILL_LATENCY_S", "4")),
                format!("detect_margin_s={}", get(&kv, "BB_DETECT_MARGIN_S", "2")),
                format!("debounce_polls={}", get(&kv, "BB_DEBOUNCE_POLLS", "3")),
                // abs_band has no default (plan_26120817 D12): forward the installed value instead of
                // asking blackbox_eta to judge without it. An absent value stays empty and is refused.
                format!("abs_band_mib={}", get(&kv, "BB_ABS_BAND_MIB", "")),
                format!("hard_floor_mib={}", get(&kv, "BB_HARD_FLOOR_MIB", "")),
            ];
            let mem_total = get(&kv, "BB_MEM_TOTAL_MIB", "");
            let o = host.run(&[
                "bash",
                &eta,
                "--set",
                &sets[0],
                "--set",
                &sets[1],
                "--set",
                &sets[2],
                "--set",
                &sets[3],
                "--set",
                &sets[4],
                "--mem-total-mib",
                &mem_total,
                "--explain",
                "10000",
                "100",
            ]);
            if o.ok() {
                t.ok("ETA 상수가 하한 가드 통과", "eta_guard");
            } else {
                t.bad("ETA 상수가 하한 가드 위반 — 재생성 필요", "eta_guard");
            }
        }
        None => t.bad(
            "ETA 상수 부재 — 워치독이 내장 기본값으로 동작 중",
            "eta_params",
        ),
    }
    match host
        .read(&format!("{etc}/thermal_params.env"))
        .filter(|s| !s.is_empty())
    {
        Some(body) => {
            t.ok(
                format!("열·전력 상수 존재({etc}/thermal_params.env)"),
                "thermal_params",
            );
            let kv = env_file(&body);
            let th = assets
                .node_blackbox
                .join("blackbox_thermal.sh")
                .display()
                .to_string();
            // A key the file does not set falls back to the canonical built-in value (blackbox_thermal::DEFAULTS, the
            // single source — plan_26120919 B4); no threshold number is written here.
            let builtin = |k: &str| {
                crate::blackbox_thermal::default_int(k)
                    .expect("a key of blackbox_thermal::DEFAULTS")
            };
            let fallback = |env_key: &str, k: &str| get(&kv, env_key, &builtin(k).to_string());
            let dw_default = builtin("gpu_pwr_w") * 10;
            let dw: i64 = get(&kv, "BB_TP_GPU_PWR_DW", &dw_default.to_string())
                .parse()
                .unwrap_or(dw_default);
            let sets = [
                format!("gpu_pwr_w={}", dw / 10),
                format!(
                    "gpu_sustain_s={}",
                    fallback("BB_TP_GPU_SUSTAIN_S", "gpu_sustain_s")
                ),
                format!("soc_warn_c={}", fallback("BB_TP_SOC_WARN_C", "soc_warn_c")),
                format!("soc_hard_c={}", fallback("BB_TP_SOC_HARD_C", "soc_hard_c")),
            ];
            let o = host.run(&[
                "bash",
                &th,
                "--set",
                &sets[0],
                "--set",
                &sets[1],
                "--set",
                &sets[2],
                "--set",
                &sets[3],
                "--explain",
                "90",
                "47",
            ]);
            if o.ok() {
                t.ok("열·전력 상수가 하한 가드 통과", "thermal_guard");
            } else {
                t.bad(
                    "열·전력 상수가 하한 가드 위반 — 재생성 필요",
                    "thermal_guard",
                );
            }
            // Uncalibrated parameters are not covered by a PASS (value beside its provenance).
            let unc = get(&kv, "BB_TP_UNCALIBRATED", "");
            if !unc.is_empty() {
                say(format!(
                    "   ⚠ 미교정 파라미터(외부 보고 역산 — 이 노드 실측 분포 없음): {unc}"
                ));
            }
        }
        None => t.bad(
            "열·전력 상수 부재 — 워치독이 내장 기본값으로 동작 중",
            "thermal_params",
        ),
    }
    // B2. The hardware watchdog = the hard-lockup recovery layer; "installed" and "armed" are told apart here.
    let wd = super::host_safety::WD_SYS;
    if !host.exists(wd) {
        say(format!(
            "   ⚠ {wd} 부재 — 이 플랫폼엔 하드웨어 워치독이 없다. **하드 락업 복구 계층 없음**"
        ));
        t.pend += 1;
        t.results.push(("hw_watchdog".into(), "n/a"));
    } else {
        let st = host
            .read_trim(&format!("{wd}/state"))
            .unwrap_or_else(|| "unknown".into());
        let to = host
            .read_trim(&format!("{wd}/timeout"))
            .unwrap_or_else(|| "?".into());
        let us = host.run(&["systemctl", "show", "-p", "RuntimeWatchdogUSec", "--value"]);
        let us = if us.ok() {
            us.stdout.trim().to_string()
        } else {
            "?".into()
        };
        if st == "active" {
            let id = host
                .read_trim(&format!("{wd}/identity"))
                .unwrap_or_default();
            t.ok(
                format!("하드웨어 워치독 무장({id} · timeout={to}s · RuntimeWatchdogUSec={us})"),
                "hw_watchdog",
            );
        } else {
            let hs = assets.host_safety.join("install_host_safety.sh");
            t.bad(format!("하드웨어 워치독 **미무장**(state={st} · RuntimeWatchdogUSec={us}) — 하드 락업 시 자동 리셋 없음. 무장: sudo bash {} --apply", hs.display()), "hw_watchdog");
        }
    }
    // The sample file must GROW (no batching), not merely exist.
    let day = match now {
        Some(n) => n.get(..10).unwrap_or(n).to_string(),
        None => clock::utc_date_today(),
    };
    let today = format!("{node_dir}/samples/{day}.csv");
    let size = || std::fs::metadata(host.p(&today)).map(|m| m.len()).ok();
    match size() {
        None => t.bad(format!("오늘 샘플 파일 없음: {today}"), "sample_growth"),
        Some(b1) => {
            host.pause(4);
            let b2 = size().unwrap_or(0);
            if b2 > b1 {
                t.ok(
                    format!("샘플 증가 확인(4초에 {}B — 배칭 없음)", b2 - b1),
                    "sample_growth",
                );
            } else {
                t.bad("샘플이 자라지 않음(수집기 정지 의심)", "sample_growth");
            }
        }
    }
    gpu_axis(host, &today, t);
    // A zombie is a narrow watchdog with nothing left to guard (living ones are a required defence layer, C1).
    let (mut total, mut orphan, mut guarding, mut detail) = (0, 0, 0, String::new());
    for (_, argv) in units::narrow_memwatch_pids(&host.p("/proc")) {
        total += 1;
        let target = watchdog_target(&argv);
        let n = live_targets(host, &target);
        if n > 0 {
            guarding += 1;
            detail.push_str(&format!(" '{target}'→{n}개(가동중)"));
        } else {
            orphan += 1;
            detail.push_str(&format!(" '{target}'→0개(고아)"));
        }
    }
    if orphan == 0 {
        if total == 0 {
            t.ok("레거시 협역 워치독 고아 0 (실행 중 0개)", "no_zombie");
        } else {
            t.ok(
                format!("레거시 협역 워치독 고아 0 ({guarding}개가 대상 보호 중 —{detail})"),
                "no_zombie",
            );
        }
    } else {
        t.bad(format!("레거시 협역 워치독 고아 {orphan} 개(전체 {total}) — 대상 컨테이너가 없는데 살아 있다. PID 기반으로 정리 필요:{detail}"), "no_zombie");
    }
}

/// The watchdog's own target from its argv: `pgid:<N>:<starttime>` for the pgid mode, else the name filter (argv[2];
/// absent = `@vllm`).
fn watchdog_target(argv: &[String]) -> String {
    let args = units::narrow_memwatch_args(argv).unwrap_or(&[]);
    let (mut pg, mut st) = (None, None);
    for w in args.windows(2) {
        if w[0] == "--pgid" {
            pg = Some(w[1].clone());
        }
        if w[0] == "--starttime" {
            st = Some(w[1].clone());
        }
    }
    if pg.is_some() || st.is_some() {
        return format!("pgid:{}:{}", pg.unwrap_or_default(), st.unwrap_or_default());
    }
    args.first().cloned().unwrap_or_else(|| "@vllm".into())
}

/// How many of a watchdog's targets are alive: the pgid leader with the same start time, else running containers.
fn live_targets(host: &Host, target: &str) -> usize {
    if let Some(rest) = target.strip_prefix("pgid:") {
        let (pg, st) = rest.split_once(':').unwrap_or((rest, ""));
        if pg.is_empty()
            || st.is_empty()
            || !pg.bytes().chain(st.bytes()).all(|b| b.is_ascii_digit())
        {
            return 0;
        }
        let Some(stat) = host.read(&format!("/proc/{pg}/stat")) else {
            return 0;
        };
        let Some(i) = stat.rfind(") ") else { return 0 };
        let f: Vec<&str> = stat[i + 2..].split_whitespace().collect();
        // Fields after the command: state(3) ppid(4) pgrp(5) … starttime(22) → indexes 2 and 19 here.
        return usize::from(f.get(2) == Some(&pg) && f.get(19) == Some(&st));
    }
    if target.is_empty() || target == "@vllm" {
        let o = host.run(&[
            "docker",
            "ps",
            "--filter",
            "status=running",
            "--format",
            "{{.ID}} {{.Image}} {{.Names}}",
        ]);
        o.stdout
            .lines()
            .filter(|l| l.to_lowercase().contains("vllm"))
            .count()
    } else {
        let o = host.run(&[
            "docker",
            "ps",
            "--filter",
            &format!("name={target}"),
            "--filter",
            "status=running",
            "-q",
        ]);
        o.stdout.lines().filter(|l| !l.is_empty()).count()
    }
}

/// C. The off-box path: a kmsg marker reaches the ring buffer; netconsole loaded and, with `--peer`, a token round
/// trip to the peer's rsyslog file.
fn offbox(host: &Host, repo: &Option<PathBuf>, peer: Option<&str>, t: &mut Tally) {
    println!();
    say("C. 오프박스 경로");
    let privileged = host.privileged();
    if privileged {
        let mark = format!(
            "easy-vllm-bb VERIFY {} {}",
            clock::iso(clock::epoch_secs()),
            std::process::id()
        );
        if std::fs::write(host.p("/dev/kmsg"), format!("{mark}\n")).is_ok() {
            host.pause(1);
            let dm = host.run(&["dmesg"]).stdout;
            let tail: Vec<&str> = dm.lines().rev().take(50).collect();
            if tail.iter().any(|l| l.contains(&mark)) {
                t.ok("kmsg 기록→커널 링버퍼 도달", "kmsg_write");
            } else {
                t.bad("kmsg 기록은 됐으나 링버퍼에서 확인 실패", "kmsg_write");
            }
        } else {
            t.bad("/dev/kmsg 기록 불가", "kmsg_write");
        }
    } else {
        t.pend("kmsg 검사는 root 필요 — sudo 로 재실행", "kmsg_write");
    }
    let loaded = host
        .read("/proc/modules")
        .is_some_and(|m| m.lines().any(|l| l.starts_with("netconsole ")));
    if loaded {
        t.ok("netconsole 모듈 로드됨", "netconsole_mod");
        match peer.filter(|p| !p.is_empty()) {
            None => t.pend(
                "peer 미지정 — --peer=<IP> 를 주면 kmsg 왕복을 실제로 시험한다",
                "netconsole_peer",
            ),
            Some(_) if !privileged => t.pend(
                "peer 왕복 시험은 root 필요(/dev/kmsg 쓰기) — sudo 로 재실행",
                "netconsole_peer",
            ),
            Some(p) => {
                let route = host.run(&["ip", "route", "get", p]);
                match super::netconsole::route_field(&route.stdout, "src").filter(|_| route.ok()) {
                    None => t.pend(
                        "peer 경로의 자기 IP 해소 실패 — 왕복 시험 생략",
                        "netconsole_peer",
                    ),
                    Some(self_ip) => {
                        // No blank in the token: it crosses ssh unquoted.
                        let tok = format!(
                            "easy-vllm-bb-peertest-{}-{}",
                            clock::epoch_secs(),
                            std::process::id()
                        );
                        let _ = std::fs::write(host.p("/dev/kmsg"), format!("{tok}\n"));
                        host.pause(3);
                        let rl = format!("/var/log/remote-kmsg-{self_ip}.log");
                        // Under sudo the ssh key is the caller's, not root's: drop to the caller.
                        let pu = invoking_user();
                        let remote = format!("grep -c {tok} {rl} 2>/dev/null | head -1");
                        let o = host.run(&[
                            "sudo",
                            "-u",
                            &pu,
                            "-n",
                            "timeout",
                            "12",
                            "ssh",
                            "-o",
                            "BatchMode=yes",
                            "-o",
                            "ConnectTimeout=5",
                            &format!("{pu}@{p}"),
                            &remote,
                        ]);
                        let hit = o.stdout.lines().next().unwrap_or("").trim().to_string();
                        if hit.is_empty() || hit == "0" {
                            t.bad(
                                format!(
                                    "kmsg 가 peer({p}:{rl})에 도달하지 않음 — 오프박스 경로 단절"
                                ),
                                "netconsole_peer",
                            );
                        } else {
                            t.ok(format!("kmsg 왕복 확인: 토큰이 peer 수신파일에 도착({hit} 건) — 오프박스 경로 실동작"), "netconsole_peer");
                        }
                    }
                }
            }
        }
    } else if repo
        .as_ref()
        .is_some_and(|r| r.join("output/multi/manifest.yaml").is_file())
    {
        t.bad("multi 노드인데 netconsole 미로드", "netconsole_mod");
    } else {
        t.na(
            "netconsole (단일노드 — peer 부재, efi_pstore 가 사후 포착 담당)",
            "netconsole_mod",
        );
    }
}

/// How many of the newest sample rows the GPU-axis check reads.
const GPU_AXIS_ROWS: usize = 5;

/// The GPU axis is judged by its outcome, not by the unit text: on a host with nvidia-smi (`common::nvidia_smi_path`), at
/// least one of today's newest rows must carry `gpu_temp`. All empty means the collector does not reach nvidia-smi — the
/// thermal watchdog then reads an empty GPU column too (2026-12-14: a WSL2 unit PATH without the driver store).
fn gpu_axis(host: &Host, today: &str, t: &mut Tally) {
    let Some(smi) = common::nvidia_smi_path(host) else {
        t.na("GPU 도구 없음(nvidia-smi 부재) — GPU 축 비대상", "gpu_axis");
        return;
    };
    let body = host.read(today).unwrap_or_default();
    let mut lines = body.lines();
    let col = lines
        .next()
        .and_then(|h| h.split(',').position(|c| c == "gpu_temp"));
    let rows: Vec<&str> = lines.collect();
    let seen = col.is_some_and(|i| {
        rows.iter()
            .rev()
            .take(GPU_AXIS_ROWS)
            .any(|r| r.split(',').nth(i).is_some_and(|v| !v.is_empty()))
    });
    if seen {
        t.ok(format!("GPU 축 기록 중(gpu_temp · {smi})"), "gpu_axis");
    } else {
        t.bad(format!("GPU 축 공백 — {smi} 가 있는데 최근 샘플의 gpu_temp 가 비었다(수집기 유닛 PATH 누락 의심 · install_node_blackbox.sh 재설치)"), "gpu_axis");
    }
}

/// D. L3 readiness (efi_pstore): kdump disarmed, no ramoops parameter, the efi_pstore backend, pstore mounted,
/// systemd-pstore archiving, earlier records, hang→panic promotion.
fn l3(host: &Host, t: &mut Tally) {
    println!();
    say("D. L3 사후 포착 준비상태 (efi_pstore)");
    let cks = host.read_trim("/sys/kernel/kexec_crash_size");
    let ckl = host.read_trim("/sys/kernel/kexec_crash_loaded");
    match (cks, ckl) {
        _ if common::kexec_plane_absent(host) => t.ok(
            "kexec 평면 부재(커널에 kexec/crash dump 미구성 — WSL2 등) — kdump 가 무장될 수 없다",
            "kdump_disarmed",
        ),
        (Some(cks), Some(ckl)) if cks.parse::<i64>() == Ok(0) && ckl != "1" => t.ok(
            "crashkernel 미예약 · kexec 미적재 — pstore 경로 확보(+약 2.25 GiB 가용)",
            "kdump_disarmed",
        ),
        (Some(cks), Some(ckl)) => {
            t.bad(format!("kdump 무장 중(size={cks} loaded={ckl}) — kexec 가 kmsg_dump 를 선점해 pstore 가 원천 차단된다"), "kdump_disarmed");
            say("     → install_node_blackbox.sh --apply --level=L3 후 재부팅");
        }
        // An unreadable fact is not a reservation of 0 (it was read that way before 2026-12-14).
        _ => t.bad(
            "kexec_crash_size·kexec_crash_loaded 를 읽지 못했다 — kdump 무장 여부를 **판정할 수 없다**",
            "kdump_disarmed",
        ),
    }
    say("   ⚠ /proc/iomem grep 으로 예약을 판정하지 말 것 — kptr_restrict=1 에서 전 항목이");
    say(
        "     00000000-00000000 으로 보인다(Crash kernel 뿐 아니라 GICD·NVDA 도). 위음성 함정이다.",
    );
    let cmdline = host.read("/proc/cmdline").unwrap_or_default();
    if cmdline.contains("ramoops.") || cmdline.contains("reserve_mem=") {
        t.bad("ramoops/reserve_mem 파라미터 잔존 — 이 플랫폼은 리셋 때 DRAM 이 초기화된다(직접 반증됨)", "ramoops_absent");
    } else {
        t.ok(
            "ramoops/reserve_mem 파라미터 없음(의도된 제거)",
            "ramoops_absent",
        );
    }
    if !host.is_dir(EFI_PLANE) {
        t.capture_platform = Some("no-efi-plane");
        for id in [
            "pstore_backend",
            "pstore_mount",
            "pstore_archive",
            "pstore_records",
            "panic_promote",
        ] {
            t.na(
                format!(
                    "{id}: EFI 평면 부재({EFI_PLANE} 없음 — WSL2 등) → efi_pstore 사후 포착 불가"
                ),
                id,
            );
        }
        return;
    }
    t.capture_platform = Some("efi");
    let be = host
        .read_trim("/sys/module/pstore/parameters/backend")
        .unwrap_or_default();
    match be.as_str() {
        "efi_pstore" => t.ok(
            "pstore 활성 백엔드 = efi_pstore(NVRAM — 리셋 생존)",
            "pstore_backend",
        ),
        "ramoops" => t.bad(
            "백엔드가 ramoops — 이 플랫폼에서는 리셋 때 내용이 소멸한다",
            "pstore_backend",
        ),
        s if NO_PSTORE_BACKEND.contains(&s) => t.bad(
            "pstore 백엔드 미등록 — 사후 포착 수단이 없다",
            "pstore_backend",
        ),
        other => t.pend(
            format!("pstore 백엔드 '{other}' — 미검증 백엔드"),
            "pstore_backend",
        ),
    }
    if host
        .read("/proc/mounts")
        .is_some_and(|m| m.contains("pstore"))
    {
        t.ok("pstore 마운트됨", "pstore_mount");
    } else {
        t.bad(
            "pstore 미마운트 — 기록돼도 회수 경로가 없다",
            "pstore_mount",
        );
    }
    // systemd-pstore archives at boot and empties NVRAM, so /sys/fs/pstore is ALWAYS empty in normal operation.
    if host
        .run(&["systemctl", "is-enabled", "systemd-pstore"])
        .ok()
    {
        t.ok(
            "systemd-pstore 아카이브 활성(NVRAM 누적 방지)",
            "pstore_archive",
        );
    } else {
        t.bad(
            "systemd-pstore 비활성 — EFI 변수가 누적돼 결국 기록 실패한다",
            "pstore_archive",
        );
    }
    let psa = "/var/lib/systemd/pstore";
    let n = archive_dirs(host, psa, None).len();
    if n > 0 {
        t.ok(
            format!("사후 포착 실적 {n} 건 — {psa} (평시 /sys/fs/pstore 가 비어있는 것이 정상)"),
            "pstore_records",
        );
    } else {
        t.pend(
            "포착 실적 0 — 아직 크래시가 없었거나 미검증(--crash-test 로 증명)",
            "pstore_records",
        );
    }
    let hp = host
        .read_trim("/proc/sys/kernel/hung_task_panic")
        .unwrap_or_else(|| "0".into());
    let sp = host
        .read_trim("/proc/sys/kernel/softlockup_panic")
        .unwrap_or_else(|| "0".into());
    if hp == "1" && sp == "1" {
        t.ok(
            "hang/softlockup → panic 승격 활성(무음 hang 도 pstore 가 잡는다)",
            "panic_promote",
        );
    } else {
        t.bad(format!("panic 승격 비활성(hung_task_panic={hp} softlockup_panic={sp}) — 무음 hang 은 무로그"), "panic_promote");
    }
}

/// The archive directories directly under `dir`, sorted; with `newer`, only those modified after it (`find -newer`).
fn archive_dirs(host: &Host, dir: &str, newer: Option<std::time::SystemTime>) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(host.p(dir))
        .map(|rd| {
            rd.flatten()
                .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
                .filter(|e| match newer {
                    None => true,
                    Some(m) => e
                        .metadata()
                        .and_then(|x| x.modified())
                        .map(|x| x > m)
                        .unwrap_or(false),
                })
                .map(|e| e.path())
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

/// E. After the crash: this crash's archive bundles (newer than the marker) exist and their content says `Kernel panic`
/// (a count is not proof).
fn post_crash(host: &Host, node_dir: &str, t: &mut Tally) {
    println!();
    say("E. 크래시 후 실착지 확인");
    let mark = format!("{node_dir}/.crash_test_marker");
    let marker = host.read_trim(&mark);
    match &marker {
        Some(m) => t.ok(format!("크래시 시험 마커 확인({m})"), "crash_marker"),
        None => t.pend(
            "크래시 시험 마커 없음 — 자연 발생 크래시 후 검사인가?",
            "crash_marker",
        ),
    }
    let psa = "/var/lib/systemd/pstore";
    let fresh = match std::fs::metadata(host.p(&mark)).and_then(|m| m.modified()) {
        Ok(m) => archive_dirs(host, psa, Some(m)),
        Err(_) => {
            let all = archive_dirs(host, psa, None);
            let k = all.len().saturating_sub(2);
            all[k..].to_vec()
        }
    };
    if fresh.is_empty() {
        t.bad(
            "efi_pstore 포착 0 — 패닉 로그가 NVRAM 에 남지 않았다",
            "pstore_landed",
        );
        say("     확인: kdump 가 무장돼 있으면(kexec_crash_size>0) kmsg_dump 가 아예 실행되지 않는다");
    } else {
        let mut files = Vec::new();
        for d in &fresh {
            walk_files(d, &mut files);
        }
        t.ok(
            format!(
                "efi_pstore 포착: 아카이브 {} 뭉치 · 레코드 {} 개 — {psa}",
                fresh.len(),
                files.len()
            ),
            "pstore_landed",
        );
        if host.privileged() {
            let panic = files.iter().any(|f| {
                std::fs::read(f)
                    .map(|b| String::from_utf8_lossy(&b).contains("Kernel panic"))
                    .unwrap_or(false)
            });
            if panic {
                t.ok(
                    "레코드 내용에 'Kernel panic' 확인(개수가 아니라 내용으로 확증)",
                    "pstore_content",
                );
            } else {
                t.bad(
                    "레코드는 있으나 'Kernel panic' 문자열 없음 — 다른 사건이거나 절단됐다",
                    "pstore_content",
                );
            }
        } else {
            t.pend(
                "레코드 내용 확인 생략(0600 — sudo 로 재실행하면 확증한다)",
                "pstore_content",
            );
        }
    }
    let crash_dir = host.p("/var/crash");
    let old = std::fs::read_dir(crash_dir)
        .map(|rd| {
            rd.flatten().any(|e| {
                e.file_type().map(|t| t.is_dir()).unwrap_or(false)
                    && e.file_name().to_string_lossy().starts_with("20")
            })
        })
        .unwrap_or(false);
    if old {
        say("   참고: /var/crash 에 과거 kdump 산출물이 남아 있다(현 설계에서는 미사용)");
    }
}

fn walk_files(d: &Path, out: &mut Vec<PathBuf>) {
    if let Ok(rd) = std::fs::read_dir(d) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                walk_files(&p, out);
            } else {
                out.push(p);
            }
        }
    }
}

/// The verdict record `capture_verified.json`. Only `--post-crash` with no failure writes a new `capture_proven`;
/// other modes carry the previous one forward (2026-07-31: a `--check` overwrote a post-crash proof).
fn record(host: &Host, node_dir: &str, node_id: &str, mode: Mode, now: Option<&str>, t: &Tally) {
    println!();
    say(format!(
        "═══ 판정: 통과 {} · 실패 {} · 보류 {} ═══",
        t.pass, t.fail, t.pend
    ));
    let now = now
        .map(String::from)
        .unwrap_or_else(|| clock::iso(clock::epoch_secs()));
    if !host.is_dir(node_dir) {
        return;
    }
    let out = host.p(&format!("{node_dir}/capture_verified.json"));
    let prev = if out.is_file() {
        carried_proof(&out)
    } else {
        "null".to_string()
    };
    let proven = if mode == Mode::Post && t.fail == 0 {
        format!(
            "{{\"proven_utc\": \"{now}\", \"pass\": {}, \"fail\": {}, \"pending\": {}}}",
            t.pass, t.fail, t.pend
        )
    } else {
        prev
    };
    let checks: Vec<String> = t
        .results
        .iter()
        .map(|(c, v)| format!("{{\"check\":\"{c}\",\"verdict\":\"{v}\"}}"))
        .collect();
    // The platform is written in both cases (null only when the L3 section did not judge it), never left out.
    let platform = t
        .capture_platform
        .map_or_else(|| "null".to_string(), |p| format!("\"{p}\""));
    let body = format!(
        "{{\n  \"schema_version\": 2,\n  \"node_id\": \"{node_id}\",\n  \"mode\": \"{}\",\n  \"checked_utc\": \"{now}\",\n  \"capture_proven\": {proven},\n  \"capture_platform\": {platform},\n  \"pass\": {}, \"fail\": {}, \"pending\": {},\n  \"checks\": [{}]\n}}\n",
        mode.name(),
        t.pass,
        t.fail,
        t.pend,
        checks.join(",")
    );
    match std::fs::write(&out, body) {
        Ok(()) => say(format!("기록: {}", out.display())),
        Err(e) => say(format!("기록 실패: {} ({e})", out.display())),
    }
    if proven == "null" && t.capture_platform == Some("no-efi-plane") {
        say("★ capture_proven = null — 이 플랫폼에서는 사후 포착을 증명할 수 없다(EFI 평면 부재 · L3 불가 · --crash-test 금지).");
    } else if proven == "null" {
        say("★ capture_proven = null — 포착이 아직 증명되지 않았다(--crash-test → --post-crash 필요).");
    } else if mode != Mode::Post {
        say("   capture_proven 은 이전 --post-crash 결과를 이월했다(이번 실행은 증명이 아니다).");
    }
    if t.fail != 0 {
        say("★ 이번 실행에 실패가 있다 — 준비상태가 깨졌다는 뜻이다(증명 이력과 별개).");
    }
}

#[cfg(test)]
mod tests {
    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }
    #[test]
    fn watchdog_targets_from_argv() {
        assert_eq!(
            super::watchdog_target(&v(&["bash", "/x/mem_watchdog.sh"])),
            "@vllm"
        );
        assert_eq!(
            super::watchdog_target(&v(&["bash", "/x/mem_watchdog.sh", "mn-hy3", "10240"])),
            "mn-hy3"
        );
        assert_eq!(
            super::watchdog_target(&v(&[
                "bash",
                "/x/mem_watchdog.sh",
                "--pgid",
                "12",
                "--starttime",
                "99"
            ])),
            "pgid:12:99"
        );
        // the launcher's `exec -a` shape: argv[0] is the script
        assert_eq!(super::watchdog_target(&v(&["/x/mem_watchdog.sh"])), "@vllm");
        assert_eq!(
            super::watchdog_target(&v(&["/x/mem_watchdog.sh", "mn-hy3", "10240"])),
            "mn-hy3"
        );
        assert_eq!(
            super::watchdog_target(&v(&[
                "/x/mem_watchdog.sh",
                "--pgid",
                "12",
                "--starttime",
                "99"
            ])),
            "pgid:12:99"
        );
        assert_eq!(
            super::env_file("# c\nBB_A=1\nexport BB_B=\"x\"\n"),
            vec![("BB_A".into(), "1".into()), ("BB_B".into(), "x".into())]
        );
    }
}
