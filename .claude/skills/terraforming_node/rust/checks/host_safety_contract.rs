//! Contract checks of `bb_host` (the node blackbox installers, verifier and purger behind `install_node_blackbox.sh`,
//! `install_host_safety.sh`, `verify_node_blackbox.sh` and `purge_host_safety.sh`). They replace the text predicates of
//! policy:HOST_SAFETY_LAYERED_DEFENSE C2·C5·C6·C7·C9 with observed behaviour.
//!
//! Every case runs on a staging root (`--root <scratch>/root`) with a `PATH` holding only stub programs that log their
//! argv and answer from files; no real `systemctl`, `sudo`, `visudo`, `docker` or kernel interface is reached, nothing
//! needs the network, a GPU or sudo, and no case reads the clock (times are given with `--now`). Scratch names are the
//! process id and a counter.
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = make_writable(&self.0);
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn make_writable(p: &Path) -> std::io::Result<()> {
    let meta = std::fs::symlink_metadata(p)?;
    if meta.is_dir() {
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755))?;
        for e in std::fs::read_dir(p)? {
            make_writable(&e?.path())?;
        }
    }
    Ok(())
}

fn scratch(tag: &str) -> Scratch {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let p = loop {
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!("tn-hostsafety-{tag}-{}-{n}", std::process::id()));
        match std::fs::create_dir(&p) {
            Ok(()) => break p,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => panic!("cannot create {}: {e}", p.display()),
        }
    };
    Scratch(std::fs::canonicalize(&p).unwrap())
}

fn write(path: &Path, body: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, body).unwrap();
}

fn write_exec(path: &Path, body: &str) {
    write(path, body);
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

/// The stub every faked program is: logs `name argv…` to `$BB_STUB_LOG`, prints the first existing
/// `$BB_STUB_DIR/<name>[.<a1>[.<a2>]].out` and exits with the matching `.rc` (default 0). Builtins only — `PATH` holds
/// nothing but stubs.
const STUB: &str = r#"#!/bin/sh
n=${0##*/}
printf '%s %s\n' "$n" "$*" >> "$BB_STUB_LOG"
d="$BB_STUB_DIR"
for k in "$n.$1.$2" "$n.$1" "$n"; do
  if [ -f "$d/$k.out" ]; then while IFS= read -r l || [ -n "$l" ]; do printf '%s\n' "$l"; done < "$d/$k.out"; break; fi
done
for k in "$n.$1.$2" "$n.$1" "$n"; do
  if [ -f "$d/$k.rc" ]; then read -r rc < "$d/$k.rc"; exit "$rc"; fi
done
exit 0
"#;

const STUBS: [&str; 18] = [
    "systemctl", "visudo", "apt-get", "dpkg", "dpkg-query", "sysctl", "kdump-config", "update-grub", "grub-mkconfig",
    "modprobe", "ufw", "ip", "docker", "nvidia-smi", "earlyoom", "sudo", "uname", "modinfo",
];

/// A fixture: a repository (`.claude/`, `docs/`) holding the launcher directories with stub assets, a staging root,
/// the stub `bin/` and its answer directory.
struct Fx {
    _s: Scratch,
    repo: PathBuf,
    root: PathBuf,
    bin: PathBuf,
    answers: PathBuf,
    log: PathBuf,
}

const NOW: &str = "2026-11-18T03:00:00Z";
const DAY: &str = "2026-11-18";
const NODE: &str = "probe";

fn fx(tag: &str) -> Fx {
    let s = scratch(tag);
    let repo = s.0.join("repo");
    let root = s.0.join("root");
    let bin = s.0.join("bin");
    let answers = s.0.join("answers");
    for d in [repo.join(".claude"), repo.join("docs/logs"), root.join("run/systemd/system"), answers.clone()] {
        std::fs::create_dir_all(d).unwrap();
    }
    let hs = repo.join("scripts/host_safety");
    let nb = repo.join("scripts/node_blackbox");
    write_exec(&hs.join("mem_watchdog.sh"), "#!/bin/bash\n# memwatch asset\n");
    write_exec(&hs.join("host/vllm-drop-caches.sh"), "#!/bin/bash\n# drop-caches asset\n");
    write_exec(&nb.join("mem_watchdog_eta.sh"), "#!/bin/bash\n# eta watchdog asset\n");
    write_exec(&nb.join("thermal_watchdog.sh"), "#!/bin/bash\n# thermal watchdog asset\n");
    // The params generators: write the file named after --emit-params (builtins only).
    let emit = "#!/bin/bash\nprintf '%s %s\\n' \"${0##*/}\" \"$*\" >> \"$BB_STUB_LOG\"\nwhile [ $# -gt 0 ]; do [ \"$1\" = --emit-params ] && printf 'K=1\\n' > \"$2\"; shift; done\n";
    write_exec(&nb.join("blackbox_eta.sh"), emit);
    write_exec(&nb.join("blackbox_thermal.sh"), emit);
    for name in STUBS {
        write_exec(&bin.join(name), STUB);
    }
    std::os::unix::fs::symlink("/bin/bash", bin.join("bash")).unwrap();
    let log = s.0.join("stub.log");
    write(&log, "");
    Fx { _s: s, repo, root, bin, answers, log }
}

impl Fx {
    fn answer(&self, key: &str, out: Option<&str>, rc: Option<i32>) {
        if let Some(o) = out {
            write(&self.answers.join(format!("{key}.out")), o);
        }
        if let Some(r) = rc {
            write(&self.answers.join(format!("{key}.rc")), &format!("{r}\n"));
        }
    }

    fn put(&self, abs: &str, body: &str) {
        write(&self.root.join(abs.trim_start_matches('/')), body);
    }

    fn at(&self, abs: &str) -> PathBuf {
        self.root.join(abs.trim_start_matches('/'))
    }

    fn node_dir(&self) -> PathBuf {
        self.at(&format!("{}/docs/logs/{NODE}", self.repo.display()))
    }

    /// `bb_host <sub> --root <root> <args…>` as the launcher in `dir` starts it.
    fn run(&self, launcher: &str, sub: &str, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_bb_host"))
            .arg(sub)
            .arg("--root")
            .arg(&self.root)
            .args(args)
            .env_clear()
            .env("PATH", &self.bin)
            .env("BB_STUB_LOG", &self.log)
            .env("BB_STUB_DIR", &self.answers)
            .env("TERRAFORMING_OWNER_PATH", self.repo.join("scripts").join(launcher))
            .env("SUDO_USER", user())
            .stdin(Stdio::null())
            .output()
            .unwrap()
    }

    fn calls(&self) -> Vec<String> {
        std::fs::read_to_string(&self.log).unwrap().lines().map(String::from).collect()
    }

    fn tree(&self) -> Vec<String> {
        fn walk(p: &Path, base: &Path, out: &mut Vec<String>) {
            for e in std::fs::read_dir(p).unwrap().flatten() {
                let q = e.path();
                out.push(q.strip_prefix(base).unwrap().display().to_string());
                if q.is_dir() && !q.is_symlink() {
                    walk(&q, base, out);
                }
            }
        }
        let mut v = Vec::new();
        walk(&self.root, &self.root, &mut v);
        v.sort();
        v
    }
}

/// The current user's name (the fixture's delegated user; `chown` to oneself needs no privilege).
fn user() -> String {
    let out = Command::new("/usr/bin/id").arg("-un").output().unwrap();
    text(&out.stdout).trim().to_string()
}

fn code(o: &Output) -> i32 {
    o.status.code().unwrap_or(-1)
}

fn both(o: &Output) -> String {
    format!("{}{}", text(&o.stdout), text(&o.stderr))
}

const NB: &str = "node_blackbox/install_node_blackbox.sh";
const HS: &str = "host_safety/install_host_safety.sh";

/// The kernel facts an L1/L3 apply reads on a disarmed node, and today's sample file.
fn healthy(f: &Fx) {
    f.put("/sys/kernel/kexec_crash_size", "0\n");
    f.put("/sys/kernel/kexec_crash_loaded", "0\n");
    f.put("/boot/grub/grub.cfg", "menuentry 'x' { linux /vmlinuz ro }\n");
    for (k, v) in [("kernel.hung_task_panic", "1"), ("kernel.hung_task_timeout_secs", "60"), ("kernel.softlockup_panic", "1"), ("kernel.panic", "10")] {
        f.answer(&format!("sysctl.-n.{k}"), Some(v), None);
    }
    f.answer("systemctl.is-enabled", Some("enabled"), None);
    let samples = f.node_dir().join("samples");
    write(&samples.join(format!("{DAY}.csv")), "ts,mem\n1,2\n");
}

// ── C2: dry-run by default · --apply needs privilege ─────────────────────────────────────────────────────────────────

#[test]
fn without_apply_nothing_is_written_and_nothing_is_run() {
    for (launcher, sub, extra) in [(NB, "install", vec!["--node-id", NODE, "--level", "L3"]), (HS, "host-safety", vec![])] {
        let f = fx("dry");
        f.put("/sys/class/watchdog/watchdog0/state", "inactive\n");
        let before = f.tree();
        let o = f.run(launcher, sub, &extra);
        assert_eq!(code(&o), 0, "{sub}: {}", both(&o));
        assert!(text(&o.stdout).contains("DRY-RUN"), "{sub}: {}", both(&o));
        assert_eq!(f.tree(), before, "{sub}: the staging root changed in a dry-run");
        assert_eq!(f.calls(), Vec::<String>::new(), "{sub}: a dry-run ran programs");
    }
}

#[test]
fn apply_refuses_without_privilege() {
    for (launcher, sub, extra) in [(NB, "install", vec!["--apply", "--node-id", NODE]), (HS, "host-safety", vec!["--apply"])] {
        let f = fx("unpriv");
        std::fs::set_permissions(&f.root, std::fs::Permissions::from_mode(0o555)).unwrap();
        let o = f.run(launcher, sub, &extra);
        assert_eq!(code(&o), 1, "{sub}: {}", both(&o));
        assert!(text(&o.stdout).contains("FAIL: --apply 는"), "{sub}: {}", both(&o));
        assert_eq!(f.calls(), Vec::<String>::new(), "{sub}");
    }
    // The live host (`--root /`) as a non-root user: refused before anything happens (skipped when run as root).
    if user() != "root" {
        let f = fx("live");
        let o = Command::new(env!("CARGO_BIN_EXE_bb_host"))
            .args(["host-safety", "--apply"])
            .env_clear()
            .env("PATH", &f.bin)
            .env("BB_STUB_LOG", &f.log)
            .env("BB_STUB_DIR", &f.answers)
            .env("TERRAFORMING_OWNER_PATH", f.repo.join("scripts").join(HS))
            .output()
            .unwrap();
        assert_eq!(code(&o), 1, "{}", both(&o));
        assert!(text(&o.stdout).contains("FAIL: --apply 는 root 필요"), "{}", both(&o));
        assert_eq!(f.calls(), Vec::<String>::new());
    }
}

#[test]
fn apply_refuses_when_pid1_is_not_systemd() {
    let f = fx("nosystemd");
    std::fs::remove_dir_all(f.at("/run/systemd")).unwrap();
    let o = f.run(NB, "install", &["--apply", "--node-id", NODE]);
    assert_eq!(code(&o), 1, "{}", both(&o));
    assert!(text(&o.stdout).contains("PID 1 이 systemd 가 아니다"), "{}", both(&o));
}

// ── C6: one fixed NOPASSWD line, placed 0440 and re-verified ─────────────────────────────────────────────────────────

fn sudoers_placed(f: &Fx) {
    let frag = f.at("/etc/sudoers.d/easy-vllm-host-safety");
    let body = std::fs::read_to_string(&frag).unwrap();
    assert_eq!(body, format!("{} ALL=(root) NOPASSWD: /usr/local/sbin/vllm-drop-caches\n", user()));
    assert_eq!(std::fs::metadata(&frag).unwrap().permissions().mode() & 0o7777, 0o440);
    let visudo: Vec<String> = f.calls().into_iter().filter(|c| c.starts_with("visudo ")).collect();
    assert_eq!(visudo.len(), 2, "the candidate and the placed fragment: {visudo:?}");
    assert!(visudo[1].ends_with(&frag.display().to_string()), "{visudo:?}");
}

#[test]
fn install_l1_apply_places_copies_units_and_one_sudoers_line() {
    let f = fx("l1");
    healthy(&f);
    let o = f.run(NB, "install", &["--apply", "--level", "L1", "--node-id", NODE, "--now", NOW]);
    assert_eq!(code(&o), 0, "{}", both(&o));
    let out = text(&o.stdout);
    assert!(out.contains("INSTALL PASS (L1)"), "{out}");
    sudoers_placed(&f);
    for name in ["easy-vllm-bb-collect", "easy-vllm-bb-eta", "easy-vllm-bb-watchdog", "easy-vllm-bb-tp-watchdog", "vllm-drop-caches"] {
        let p = f.at(&format!("/usr/local/sbin/{name}"));
        assert!(std::fs::metadata(&p).unwrap().permissions().mode() & 0o111 != 0, "{name}");
    }
    let collect = std::fs::read_to_string(f.at("/etc/systemd/system/easy-vllm-blackbox-collect.service")).unwrap();
    assert!(collect.contains(&format!("ExecStart=/usr/local/sbin/easy-vllm-bb-collect --node-dir {}/docs/logs/{NODE} --interval 1", f.repo.display())), "{collect}");
    let calls = f.calls();
    for u in ["easy-vllm-blackbox-collect.service", "easy-vllm-blackbox-watchdog.service", "easy-vllm-blackbox-thermal.service", "easy-vllm-blackbox-events.timer", "easy-vllm-blackbox-lifecycle.timer"] {
        assert!(calls.contains(&format!("systemctl enable --now {u}")), "{u}: {calls:?}");
    }
    let earlyoom = std::fs::read_to_string(f.at("/etc/default/earlyoom")).unwrap();
    assert!(earlyoom.contains("--avoid '(systemd|sshd|dockerd|containerd|journald|earlyoom|easy-vllm)'"), "{earlyoom}");
    assert!(!calls.iter().any(|c| c.contains("reboot")), "{calls:?}");
    assert!(!calls.iter().any(|c| c.starts_with("docker ")), "an installer never runs docker: {calls:?}");
}

#[test]
fn a_failing_visudo_leaves_no_fragment_and_exits_2() {
    for (launcher, sub, extra) in [(NB, "install", vec!["--apply", "--node-id", NODE, "--now", NOW]), (HS, "host-safety", vec!["--apply", "--no-watchdog"])] {
        let f = fx("visudo");
        healthy(&f);
        f.answer("visudo", None, Some(1));
        let o = f.run(launcher, sub, &extra);
        assert_eq!(code(&o), 2, "{sub}: {}", both(&o));
        let out = text(&o.stdout);
        assert!(!out.contains("✓ sudoers"), "{sub}: {out}");
        assert!(out.contains("visudo 검증 실패"), "{sub}: {out}");
        assert!(!f.at("/etc/sudoers.d/easy-vllm-host-safety").exists(), "{sub}");
    }
}

#[test]
fn a_placed_fragment_failing_visudo_is_a_failure() {
    let f = fx("visudo2");
    healthy(&f);
    let frag = f.at("/etc/sudoers.d/easy-vllm-host-safety").display().to_string();
    f.answer(&format!("visudo.-cf.{frag}"), None, Some(1));
    let o = f.run(NB, "install", &["--apply", "--node-id", NODE, "--now", NOW]);
    assert_eq!(code(&o), 2, "{}", both(&o));
    assert!(text(&o.stdout).contains("✗ sudoers 배치 실패"), "{}", both(&o));
}

// ── C7: L3 disarms kdump and is judged by result state; no reboot ───────────────────────────────────────────────────

#[test]
fn l3_apply_is_judged_by_kernel_facts() {
    let f = fx("l3");
    healthy(&f);
    f.put("/etc/default/grub.d/kdump-tools.cfg", "GRUB_CMDLINE_LINUX_DEFAULT=\"$GRUB_CMDLINE_LINUX_DEFAULT crashkernel=2G,high\"\n");
    f.put("/etc/default/kdump-tools", "USE_KDUMP=1\nKDUMP_CMDLINE=x\n");
    let o = f.run(NB, "install", &["--apply", "--level=L3", "--node-id", NODE, "--now", NOW]);
    assert_eq!(code(&o), 0, "{}", both(&o));
    let dropin = std::fs::read_to_string(f.at("/etc/default/grub.d/zz-easy-vllm-blackbox.cfg")).unwrap();
    for tok in ["crashkernel=", "reserve_mem=", "ramoops.", "GRUB_CMDLINE_LINUX_DEFAULT"] {
        assert!(!dropin.contains(tok), "{tok}: {dropin}");
    }
    assert!(!std::fs::read_to_string(f.at("/etc/default/grub.d/kdump-tools.cfg")).unwrap().contains("crashkernel="));
    assert_eq!(std::fs::read_to_string(f.at("/etc/default/kdump-tools")).unwrap(), "USE_KDUMP=0\n");
    assert!(f.at("/boot/grub/grub.cfg.easy-vllm-install-backup").is_file());
    let calls = f.calls();
    assert!(calls.contains(&"systemctl disable --now kdump-tools".to_string()), "{calls:?}");
    assert!(calls.contains(&"kdump-config unload".to_string()), "{calls:?}");
    assert!(calls.contains(&"update-grub ".to_string()), "{calls:?}");
    assert!(!calls.iter().any(|c| c.contains("reboot")), "{calls:?}");
    assert!(text(&o.stdout).contains("다음 단계(사람)"));
}

#[test]
fn l3_kdump_state_loaded_or_unreadable_is_a_failure() {
    for (loaded, want) in [(Some("1\n"), "여전히 적재됨"), (None, "판정할 수 없다")] {
        let f = fx("l3kl");
        healthy(&f);
        match loaded {
            Some(v) => f.put("/sys/kernel/kexec_crash_loaded", v),
            None => std::fs::remove_file(f.at("/sys/kernel/kexec_crash_loaded")).unwrap(),
        }
        let o = f.run(NB, "install", &["--apply", "--level", "L3", "--node-id", NODE, "--now", NOW]);
        assert_eq!(code(&o), 2, "{}", both(&o));
        assert!(text(&o.stdout).contains(want), "{}", both(&o));
    }
}

#[test]
fn l3_sysctl_mismatch_is_a_failure() {
    let f = fx("l3sys");
    healthy(&f);
    f.answer("sysctl.-n.kernel.softlockup_panic", Some("0"), None);
    let o = f.run(NB, "install", &["--apply", "L3", "--node-id", NODE, "--now", NOW]);
    assert_eq!(code(&o), 2, "{}", both(&o));
    assert!(text(&o.stdout).contains("kernel.softlockup_panic=0(기대 1)"), "{}", both(&o));
}

#[test]
fn l3_without_a_grub_backup_does_not_regenerate() {
    let f = fx("l3grub");
    healthy(&f);
    std::fs::remove_file(f.at("/boot/grub/grub.cfg")).unwrap();
    let o = f.run(NB, "install", &["--apply", "--level", "L3", "--node-id", NODE, "--now", NOW]);
    assert_eq!(code(&o), 2, "{}", both(&o));
    assert!(!f.calls().iter().any(|c| c.starts_with("update-grub") || c.starts_with("grub-mkconfig")));
}

#[test]
fn a_remaining_reservation_fails_the_install() {
    let f = fx("cks");
    healthy(&f);
    f.put("/sys/kernel/kexec_crash_size", "2415919104\n");
    let o = f.run(NB, "install", &["--apply", "--node-id", NODE, "--now", NOW]);
    assert_eq!(code(&o), 2, "{}", both(&o));
    assert!(text(&o.stdout).contains("kdump 예약 잔존"), "{}", both(&o));
}

#[test]
fn with_kdump_is_refused() {
    let f = fx("kdump");
    let o = f.run(HS, "host-safety", &["--with-kdump"]);
    assert_eq!(code(&o), 1, "{}", both(&o));
    assert!(text(&o.stderr).contains("거부: --with-kdump 는 폐지됐습니다"), "{}", both(&o));
    assert_eq!(f.calls(), Vec::<String>::new());
}

// ── C5: the persistent memwatch unit ─────────────────────────────────────────────────────────────────────────────────

#[test]
fn host_safety_apply_enables_the_memwatch_unit_and_arms_the_watchdog() {
    let f = fx("hs");
    f.put("/sys/class/watchdog/watchdog0/state", "active\n");
    f.put("/sys/class/watchdog/watchdog0/identity", "SBSA Generic Watchdog\n");
    f.put("/sys/class/watchdog/watchdog0/options", "0x81a0\n");
    f.put("/sys/class/watchdog/watchdog0/timeout", "60\n");
    let o = f.run(HS, "host-safety", &["--apply"]);
    assert_eq!(code(&o), 0, "{}", both(&o));
    let unit = std::fs::read_to_string(f.at("/etc/systemd/system/easy-vllm-memwatch.service")).unwrap();
    assert!(unit.lines().any(|l| l == "ExecStart=/usr/local/sbin/easy-vllm-memwatch @vllm 10240 1"), "{unit}");
    assert_eq!(std::fs::read_to_string(f.at("/usr/local/sbin/easy-vllm-memwatch")).unwrap(), "#!/bin/bash\n# memwatch asset\n");
    let calls = f.calls();
    assert!(calls.contains(&"systemctl enable --now easy-vllm-memwatch.service".to_string()), "{calls:?}");
    assert!(calls.contains(&"systemctl daemon-reexec".to_string()), "{calls:?}");
    assert!(!calls.iter().any(|c| c.starts_with("docker ")), "{calls:?}");
    assert!(!calls.iter().any(|c| c.starts_with("sudo ")), "no self-check on a staging root: {calls:?}");
    sudoers_placed(&f);
    let dropin = std::fs::read_to_string(f.at("/etc/systemd/system.conf.d/10-easy-vllm-watchdog.conf")).unwrap();
    assert!(dropin.ends_with("[Manager]\nRuntimeWatchdogSec=60s\n"), "no pretimeout key for options 0x81a0: {dropin}");
    let earlyoom = std::fs::read_to_string(f.at("/etc/default/earlyoom")).unwrap();
    assert!(earlyoom.contains("earlyoom|easy-vllm-memw)'"), "{earlyoom}");
}

#[test]
fn a_short_watchdog_timeout_is_refused() {
    let f = fx("wdsec");
    f.put("/sys/class/watchdog/watchdog0/state", "inactive\n");
    let o = f.run(HS, "host-safety", &["--apply", "--watchdog-sec=10"]);
    assert_eq!(code(&o), 2, "{}", both(&o));
    assert!(text(&o.stdout).contains("하한 15초 미만이라 거부한다"), "{}", both(&o));
    assert!(!f.at("/etc/systemd/system.conf.d/10-easy-vllm-watchdog.conf").exists());
}

// ── command line ─────────────────────────────────────────────────────────────────────────────────────────────────────

#[test]
fn the_level_is_accepted_in_three_spellings_and_unknown_flags_exit_1() {
    for args in [vec!["--level", "L2"], vec!["--level=L2"], vec!["L2"]] {
        let f = fx("lvl");
        let mut a = args.clone();
        a.extend(["--node-id", NODE]);
        let o = f.run(NB, "install", &a);
        assert_eq!(code(&o), 0, "{args:?}: {}", both(&o));
        assert!(text(&o.stdout).contains("레벨=L2"), "{args:?}: {}", both(&o));
        assert!(text(&o.stdout).contains("N/A: multi manifest 부재"), "{args:?}: {}", both(&o));
    }
    let f = fx("bogus");
    for (sub, launcher) in [("install", NB), ("host-safety", HS)] {
        assert_eq!(code(&f.run(launcher, sub, &["--bogus"])), 1, "{sub}");
    }
    assert_eq!(code(&f.run(NB, "install", &["--level", "L4", "--node-id", NODE])), 1);
    assert_eq!(code(&f.run(NB, "install", &["--node-id", "Bad_Slug"])), 1);
}

#[test]
fn help_names_the_flags_callers_use() {
    let out = Command::new(env!("CARGO_BIN_EXE_bb_host")).args(["install", "--help"]).output().unwrap();
    assert_eq!(code(&out), 0);
    let h = text(&out.stdout);
    for w in ["--apply", "--level", "L1|L2|L3", "--root", "--suggest-ramoops"] {
        assert!(h.contains(w), "{w}: {h}");
    }
}

/// C6: no blanket process-name matching anywhere in the Rust host-safety sources (a self-referential `pkill -f` killed
/// its own shell once); processes are matched by argv fields and signalled by PID.
#[test]
fn the_sources_never_run_pkill_or_pgrep() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/hostsafety");
    let mut n = 0;
    for e in std::fs::read_dir(&dir).unwrap().flatten() {
        let src = std::fs::read_to_string(e.path()).unwrap();
        n += 1;
        for banned in ["\"pkill\"", "\"pgrep\"", "\"killall\""] {
            assert!(!src.contains(banned), "{}: {banned}", e.path().display());
        }
    }
    assert!(n >= 5, "the host-safety sources were not found in {}", dir.display());
}
