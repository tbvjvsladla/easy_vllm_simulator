//! Contract checks of `bb_host` (the node blackbox installers, verifier and purger behind `install_node_blackbox.sh`,
//! `install_host_safety.sh`, `verify_node_blackbox.sh` and `purge_host_safety.sh`). They replace the text predicates of
//! policy:HOST_SAFETY_LAYERED_DEFENSE C2·C5·C6·C7·C9 with observed behaviour.
//!
//! Every case runs on a staging root (`--root <scratch>/root`) with a `PATH` holding only stub programs that log their
//! argv and answer from files; no real `systemctl`, `sudo`, `visudo`, `docker` or kernel interface is reached, nothing
//! needs the network, a GPU or sudo. Installer and verifier times are given with `--now`. Scratch names are the process
//! id and a counter.
use agent_runtime_support::serde_json;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use terraforming_runtime::hostsafety::daemon::emit_event;
use terraforming_runtime::hostsafety::host::{chown, chown_tree, Host};

#[path = "exec_gate.rs"]
mod exec_gate;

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
        let p =
            std::env::temp_dir().join(format!("tn-hostsafety-{tag}-{}-{n}", std::process::id()));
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
    exec_gate::write_exec(path, body);
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

/// The stub every faked program is: logs `name argv…` to `$BB_STUB_LOG`, prints the first existing
/// `$BB_STUB_DIR/<name>[.<a1>[.<a2>]].out` and exits with the matching `.rc` (default 0). The visudo stub also
/// records the modes of the candidate and its directory. `PATH` holds only fixture commands.
const STUB: &str = r#"#!/bin/sh
n=${0##*/}
printf '%s %s\n' "$n" "$*" >> "$BB_STUB_LOG"
d="$BB_STUB_DIR"
case "$n:$2" in
  "visudo:$TMPDIR/"*) /usr/bin/stat -c '%a' -- "${2%/*}" "$2" > "$d/visudo.candidate-modes" || exit 1 ;;
esac
for k in "$n.$1.$2" "$n.$1" "$n"; do
  if [ -f "$d/$k.out" ]; then while IFS= read -r l || [ -n "$l" ]; do printf '%s\n' "$l"; done < "$d/$k.out"; break; fi
done
for k in "$n.$1.$2" "$n.$1" "$n"; do
  if [ -f "$d/$k.rc" ]; then read -r rc < "$d/$k.rc"; exit "$rc"; fi
done
exit 0
"#;

const STUBS: [&str; 18] = [
    "systemctl",
    "visudo",
    "apt-get",
    "dpkg",
    "dpkg-query",
    "sysctl",
    "kdump-config",
    "update-grub",
    "grub-mkconfig",
    "modprobe",
    "ufw",
    "ip",
    "docker",
    "nvidia-smi",
    "earlyoom",
    "sudo",
    "uname",
    "modinfo",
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
    for d in [
        repo.join(".claude"),
        repo.join("docs/logs"),
        root.join("run/systemd/system"),
        // An EFI host (the platform L3 was built on); a test models WSL2 by removing it.
        root.join("sys/firmware/efi"),
        answers.clone(),
        s.0.join("tmp"),
    ] {
        std::fs::create_dir_all(d).unwrap();
    }
    let hs = repo.join("scripts/host_safety");
    let nb = repo.join("scripts/node_blackbox");
    write_exec(
        &hs.join("mem_watchdog.sh"),
        "#!/bin/bash\n# memwatch asset\n",
    );
    write_exec(
        &nb.join("mem_watchdog_eta.sh"),
        "#!/bin/bash\n# eta watchdog asset\n",
    );
    write_exec(
        &nb.join("thermal_watchdog.sh"),
        "#!/bin/bash\n# thermal watchdog asset\n",
    );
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
    Fx {
        _s: s,
        repo,
        root,
        bin,
        answers,
        log,
    }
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

    fn tmp(&self) -> PathBuf {
        self._s.0.join("tmp")
    }

    /// The node manifest host-safety reads (`--manifest`), outside the staging root and the repository. A unified GB10-like
    /// fixture with a floor (9216) that differs from any historical literal, so the rendered unit proves where it came from.
    fn manifest(&self) -> PathBuf {
        let p = self._s.0.join("node-manifest.yaml");
        if !p.exists() {
            write(&p, FX_UNIFIED_MANIFEST);
        }
        p
    }

    /// `bb_host <sub> --root <root> <args…>` as the launcher in `dir` starts it. `install` requires the node manifest (the
    /// ETA band is its host_safety.mem_floor_mib, plan_26120817 D12): it gets the fixture manifest unless the test names
    /// its own `--manifest` or passes [`NO_MANIFEST`] to run it without one.
    fn run(&self, launcher: &str, sub: &str, args: &[&str]) -> Output {
        let mut args: Vec<&str> = args.to_vec();
        if sub == "install" && !args.contains(&"--manifest") && !args.contains(&NO_MANIFEST) {
            args.extend(["--manifest", FX_MANIFEST]);
        }
        args.retain(|a| *a != NO_MANIFEST);
        exec_gate::output(
            Command::new(env!("CARGO_BIN_EXE_bb_host"))
                .arg(sub)
                .arg("--root")
                .arg(&self.root)
                .args(args.iter().map(|a| {
                    if *a == FX_MANIFEST {
                        self.manifest().display().to_string()
                    } else {
                        (*a).to_string()
                    }
                }))
                .env_clear()
                .env("PATH", &self.bin)
                .env("TMPDIR", self.tmp())
                .env("BB_STUB_LOG", &self.log)
                .env("BB_STUB_DIR", &self.answers)
                .env(
                    "TERRAFORMING_OWNER_PATH",
                    self.repo.join("scripts").join(launcher),
                )
                .env("SUDO_USER", user()),
        )
    }

    fn calls(&self) -> Vec<String> {
        std::fs::read_to_string(&self.log)
            .unwrap()
            .lines()
            .map(String::from)
            .collect()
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
    let out = exec_gate::output(Command::new("/usr/bin/id").arg("-un"));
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
/// The `--manifest` placeholder [`Fx::run`] replaces with the fixture manifest path.
const FX_MANIFEST: &str = "@fixture-manifest";
/// A `Fx::run` argument that keeps `install` from getting the fixture manifest (the argument itself is dropped).
const NO_MANIFEST: &str = "@no-manifest";
const FX_UNIFIED_MANIFEST: &str = "gpu_memory_model: unified\nhost_safety:\n  mem_floor_mib: 9216\n  mem_floor_source: \"fixture(unified)\"\n  vram_margin_mib: null\n  vram_margin_source: \"not-applicable(gpu_memory_model=unified: the VRAM watchdog is discrete-only)\"\n";

/// The kernel facts an L1/L3 apply reads on a disarmed node, and today's sample file.
fn healthy(f: &Fx) {
    f.put("/sys/kernel/kexec_crash_size", "0\n");
    f.put("/sys/kernel/kexec_crash_loaded", "0\n");
    f.put(
        "/boot/grub/grub.cfg",
        "menuentry 'x' { linux /vmlinuz ro }\n",
    );
    for (k, v) in [
        ("kernel.hung_task_panic", "1"),
        ("kernel.hung_task_timeout_secs", "60"),
        ("kernel.softlockup_panic", "1"),
        ("kernel.panic", "10"),
    ] {
        f.answer(&format!("sysctl.-n.{k}"), Some(v), None);
    }
    f.answer("systemctl.is-enabled", Some("enabled"), None);
    let samples = f.node_dir().join("samples");
    write(&samples.join(format!("{DAY}.csv")), "ts,mem\n1,2\n");
}

// ── C2: dry-run by default · --apply needs privilege ─────────────────────────────────────────────────────────────────

#[test]
fn without_apply_nothing_is_written_and_nothing_is_run() {
    for (launcher, sub, extra) in [
        (NB, "install", vec!["--node-id", NODE, "--level", "L3"]),
        (HS, "host-safety", vec!["--manifest", FX_MANIFEST]),
    ] {
        let f = fx("dry");
        f.put("/sys/class/watchdog/watchdog0/state", "inactive\n");
        let before = f.tree();
        let o = f.run(launcher, sub, &extra);
        assert_eq!(code(&o), 0, "{sub}: {}", both(&o));
        assert!(text(&o.stdout).contains("DRY-RUN"), "{sub}: {}", both(&o));
        assert_eq!(
            f.tree(),
            before,
            "{sub}: the staging root changed in a dry-run"
        );
        assert_eq!(
            f.calls(),
            Vec::<String>::new(),
            "{sub}: a dry-run ran programs"
        );
    }
}

#[test]
fn apply_refuses_without_privilege() {
    for (launcher, sub, extra) in [
        (NB, "install", vec!["--apply", "--node-id", NODE]),
        (
            HS,
            "host-safety",
            vec!["--apply", "--manifest", FX_MANIFEST],
        ),
    ] {
        let f = fx("unpriv");
        std::fs::set_permissions(&f.root, std::fs::Permissions::from_mode(0o555)).unwrap();
        let o = f.run(launcher, sub, &extra);
        assert_eq!(code(&o), 1, "{sub}: {}", both(&o));
        assert!(
            text(&o.stdout).contains("FAIL: --apply 는"),
            "{sub}: {}",
            both(&o)
        );
        assert_eq!(f.calls(), Vec::<String>::new(), "{sub}");
    }
    // The live host (`--root /`) as a non-root user: refused before anything happens (skipped when run as root).
    if user() != "root" {
        let f = fx("live");
        let o = exec_gate::output(
            Command::new(env!("CARGO_BIN_EXE_bb_host"))
                .args(["host-safety", "--apply", "--manifest"])
                .arg(f.manifest())
                .env_clear()
                .env("PATH", &f.bin)
                .env("BB_STUB_LOG", &f.log)
                .env("BB_STUB_DIR", &f.answers)
                .env("TERRAFORMING_OWNER_PATH", f.repo.join("scripts").join(HS)),
        );
        assert_eq!(code(&o), 1, "{}", both(&o));
        assert!(
            text(&o.stdout).contains("FAIL: --apply 는 root 필요"),
            "{}",
            both(&o)
        );
        assert_eq!(f.calls(), Vec::<String>::new());
    }
}

#[test]
fn apply_refuses_when_pid1_is_not_systemd() {
    let f = fx("nosystemd");
    std::fs::remove_dir_all(f.at("/run/systemd")).unwrap();
    let o = f.run(NB, "install", &["--apply", "--node-id", NODE]);
    assert_eq!(code(&o), 1, "{}", both(&o));
    assert!(
        text(&o.stdout).contains("PID 1 이 systemd 가 아니다"),
        "{}",
        both(&o)
    );
}

// ── C6: one fixed NOPASSWD line, placed 0440 and re-verified ─────────────────────────────────────────────────────────

fn sudoers_candidate_cleaned(f: &Fx) {
    assert_eq!(
        std::fs::read_to_string(f.answers.join("visudo.candidate-modes")).unwrap(),
        "700\n600\n"
    );
    assert_eq!(std::fs::read_dir(f.tmp()).unwrap().count(), 0);
}

fn sudoers_placed(f: &Fx) {
    let frag = f.at("/etc/sudoers.d/easy-vllm-host-safety");
    let body = std::fs::read_to_string(&frag).unwrap();
    assert_eq!(
        body,
        format!(
            "{} ALL=(root) NOPASSWD: /usr/local/sbin/vllm-drop-caches\n",
            user()
        )
    );
    assert_eq!(
        std::fs::metadata(&frag).unwrap().permissions().mode() & 0o7777,
        0o440
    );
    let visudo: Vec<String> = f
        .calls()
        .into_iter()
        .filter(|c| c.starts_with("visudo "))
        .collect();
    assert_eq!(
        visudo.len(),
        2,
        "the candidate and the placed fragment: {visudo:?}"
    );
    assert!(
        visudo[1].ends_with(&frag.display().to_string()),
        "{visudo:?}"
    );
    sudoers_candidate_cleaned(f);
}

#[test]
fn install_l1_apply_places_copies_units_and_one_sudoers_line() {
    let f = fx("l1");
    healthy(&f);
    let o = f.run(
        NB,
        "install",
        &["--apply", "--level", "L1", "--node-id", NODE, "--now", NOW],
    );
    assert_eq!(code(&o), 0, "{}", both(&o));
    let out = text(&o.stdout);
    assert!(out.contains("INSTALL PASS (L1)"), "{out}");
    sudoers_placed(&f);
    for name in [
        "easy-vllm-bb-collect",
        "easy-vllm-bb-eta",
        "easy-vllm-bb-watchdog",
        "easy-vllm-bb-tp-watchdog",
        "vllm-drop-caches",
    ] {
        let p = f.at(&format!("/usr/local/sbin/{name}"));
        assert!(
            std::fs::metadata(&p).unwrap().permissions().mode() & 0o111 != 0,
            "{name}"
        );
    }
    // the two watchdog copies are byte copies of the one `blackbox_watchdog` executable; their units name the sub-command
    let elf = std::fs::read(env!("CARGO_BIN_EXE_blackbox_watchdog")).unwrap();
    for name in ["easy-vllm-bb-watchdog", "easy-vllm-bb-tp-watchdog"] {
        assert_eq!(
            std::fs::read(f.at(&format!("/usr/local/sbin/{name}"))).unwrap(),
            elf,
            "{name}"
        );
    }
    assert_eq!(
        std::fs::read(f.at("/usr/local/sbin/vllm-drop-caches")).unwrap(),
        std::fs::read(env!("CARGO_BIN_EXE_vllm_drop_caches")).unwrap()
    );
    let unit = |n: &str| {
        std::fs::read_to_string(f.at(&format!("/etc/systemd/system/{n}.service"))).unwrap()
    };
    assert!(unit("easy-vllm-blackbox-watchdog")
        .lines()
        .any(|l| l == "ExecStart=/usr/local/sbin/easy-vllm-bb-watchdog mem @vllm 1"));
    assert!(unit("easy-vllm-blackbox-thermal")
        .lines()
        .any(|l| l == "ExecStart=/usr/local/sbin/easy-vllm-bb-tp-watchdog thermal @vllm 1"));
    let collect =
        std::fs::read_to_string(f.at("/etc/systemd/system/easy-vllm-blackbox-collect.service"))
            .unwrap();
    assert!(collect.contains(&format!("ExecStart=/usr/local/sbin/easy-vllm-bb-collect --node-dir {}/docs/logs/{NODE} --interval 1", f.repo.display())), "{collect}");
    let calls = f.calls();
    for u in [
        "easy-vllm-blackbox-collect.service",
        "easy-vllm-blackbox-watchdog.service",
        "easy-vllm-blackbox-thermal.service",
        "easy-vllm-blackbox-events.timer",
        "easy-vllm-blackbox-lifecycle.timer",
    ] {
        assert!(
            calls.contains(&format!("systemctl enable --now {u}")),
            "{u}: {calls:?}"
        );
    }
    let earlyoom = std::fs::read_to_string(f.at("/etc/default/earlyoom")).unwrap();
    assert!(
        earlyoom
            .contains("--avoid '(systemd|sshd|dockerd|containerd|journald|earlyoom|easy-vllm|tailscaled|NetworkManager)'") && earlyoom.contains("-s 100,100"),
        "{earlyoom}"
    );
    assert!(!calls.iter().any(|c| c.contains("reboot")), "{calls:?}");
    // the ETA band is the manifest floor (plan_26120817 D12): passed to the emitter with its source, and the lifecycle
    // unit's envelope regen reads the same manifest
    assert!(
        calls.iter().any(|c| c.starts_with("blackbox_eta.sh ")
            && c.contains("--set abs_band_mib=9216 --abs-band-source manifest:host_safety.mem_floor_mib(fixture(unified))")),
        "{calls:?}"
    );
    let lifecycle =
        std::fs::read_to_string(f.at("/etc/systemd/system/easy-vllm-blackbox-lifecycle.service")).unwrap();
    let manifest = std::fs::canonicalize(f.manifest()).unwrap();
    assert!(
        lifecycle.contains(&format!(" --manifest {}'", manifest.display())),
        "{lifecycle}"
    );
    assert!(
        !calls.iter().any(|c| c.starts_with("docker ")),
        "an installer never runs docker: {calls:?}"
    );
}

#[test]
fn install_reads_the_band_from_the_manifest_or_refuses() {
    // no manifest: a usage error before anything happens
    let f = fx("no-manifest");
    let before = f.tree();
    let o = f.run(NB, "install", &["--apply", "--node-id", NODE, NO_MANIFEST]);
    assert_eq!(code(&o), 2, "{}", both(&o));
    assert!(text(&o.stderr).contains("--manifest"), "{}", both(&o));
    assert_eq!(f.tree(), before);
    assert_eq!(f.calls(), Vec::<String>::new());
    // a manifest without the floor: refused, nothing changed (no default band)
    let f = fx("no-floor");
    let incomplete = f._s.0.join("incomplete.yaml");
    write(&incomplete, "gpu_memory_model: unified\nhost_safety:\n  mem_floor_mib: __REQUIRED__\n");
    let before = f.tree();
    let o = f.run(
        NB,
        "install",
        &["--apply", "--node-id", NODE, "--manifest", incomplete.to_str().unwrap()],
    );
    assert_eq!(code(&o), 1, "{}", both(&o));
    assert!(text(&o.stderr).contains("mem_floor_mib"), "{}", both(&o));
    assert_eq!(f.tree(), before);
    assert_eq!(f.calls(), Vec::<String>::new());
}

#[test]
fn install_forwards_explicit_floor_and_rejects_invalid_before_changes() {
    let f = fx("explicit-hard-floor");
    healthy(&f);
    let manifest = f._s.0.join("explicit.yaml");
    write(&manifest, "gpu_memory_model: discrete\nhost_safety:\n  mem_floor_mib: 4096\n  mem_floor_source: approved\n  hard_floor_mib: 3072\n  hard_floor_source: approved\n  vram_margin_mib: 1024\n  vram_margin_source: approved\n");
    let o = f.run(NB, "install", &["--apply", "--level", "L1", "--node-id", NODE, "--now", NOW, "--manifest", manifest.to_str().unwrap()]);
    assert_eq!(code(&o), 0, "{}", both(&o));
    assert!(f.calls().iter().any(|c| c.starts_with("blackbox_eta.sh ") && c.contains("--set hard_floor_mib=3072")), "{:?}", f.calls());
    let f = fx("invalid-hard-floor");
    let manifest = f._s.0.join("invalid.yaml");
    write(&manifest, "host_safety:\n  mem_floor_mib: 4096\n  mem_floor_source: approved\n  hard_floor_mib: 4096\n  hard_floor_source: approved\n");
    let before = f.tree();
    let o = f.run(NB, "install", &["--apply", "--node-id", NODE, "--manifest", manifest.to_str().unwrap()]);
    assert_eq!(code(&o), 1, "{}", both(&o));
    assert_eq!(f.tree(), before);
    assert!(f.calls().is_empty());
}

// Linux clears setgid on an executable regular file on chown, even when an unprivileged owner keeps the same ids.
fn ownership_probe(path: &Path) {
    write(path, "scratch canary\n");
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o2750)).unwrap();
    assert!(has_setgid(path));
}

fn has_setgid(path: &Path) -> bool {
    std::fs::symlink_metadata(path)
        .unwrap()
        .permissions()
        .mode()
        & 0o2000
        != 0
}

#[test]
fn install_l1_changes_ownership_of_links_without_following_them() {
    let f = fx("l1-links");
    healthy(&f);
    let outside = f._s.0.join("outside");
    let target = outside.join("canary");
    ownership_probe(&target);
    let samples = f.node_dir().join("samples");
    let sibling = samples.join("ordinary");
    ownership_probe(&sibling);
    symlink(&target, samples.join("file-link")).unwrap();
    symlink(&outside, samples.join("dir-link")).unwrap();
    symlink(outside.join("absent"), samples.join("dangling")).unwrap();

    let o = f.run(
        NB,
        "install",
        &["--apply", "--level", "L1", "--node-id", NODE, "--now", NOW],
    );
    assert_eq!(code(&o), 0, "{}", both(&o));
    assert!(
        !has_setgid(&sibling),
        "an ordinary sibling must still be processed"
    );
    assert!(has_setgid(&target), "ownership changed on the link target");
    assert!(!outside.join("absent").exists());
}

#[test]
fn ownership_walk_reports_alias_errors_and_continues_with_siblings() {
    let f = fx("chown-tree");
    healthy(&f);
    let tree = f.node_dir().join("samples/tree");
    for name in ["a", "b", "c"] {
        ownership_probe(&tree.join(name));
    }
    let entries: Vec<_> = std::fs::read_dir(&tree)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    for (index, entry) in entries[..2].iter().enumerate() {
        std::fs::hard_link(entry, f._s.0.join(format!("outside-{index}"))).unwrap();
    }

    let o = f.run(
        NB,
        "install",
        &["--apply", "--level", "L1", "--node-id", NODE, "--now", NOW],
    );
    let err = both(&o);
    assert_eq!(code(&o), 1, "{err}");
    for entry in &entries[..2] {
        assert!(err.contains(entry.to_str().unwrap()), "{err}");
        assert!(has_setgid(entry), "ownership changed through a hard link");
    }
    assert!(
        !has_setgid(&entries[2]),
        "the walk skipped a sibling after an error"
    );
}

#[test]
fn owned_directory_setup_and_chown_refuse_symlinked_parents() {
    let s = scratch("chown-parents");
    let outside = s.0.join("outside");
    let target = outside.join("canary");
    ownership_probe(&target);
    std::fs::set_permissions(&outside, std::fs::Permissions::from_mode(0o700)).unwrap();
    let alias = s.0.join("alias");
    symlink(&outside, &alias).unwrap();
    let owner = user();
    let host = Host::new(&s.0);

    assert!(host.mkdir("/alias", 0o775, Some(&owner)).is_err());
    assert!(host.mkdir("/alias/new", 0o775, Some(&owner)).is_err());
    assert!(chown(&alias.join("canary"), &owner).is_err());
    assert!(chown_tree(&alias.join("canary"), &owner).is_err());
    assert_eq!(
        std::fs::metadata(&outside).unwrap().permissions().mode() & 0o777,
        0o700
    );
    assert!(!outside.join("new").exists());
    assert!(has_setgid(&target));
}

#[test]
fn event_append_refuses_aliases_and_preserves_ordinary_appends() {
    let s = scratch("event-append");
    let events = s.0.join("events");
    std::fs::create_dir(&events).unwrap();
    let outside = s.0.join("outside");
    let canary = outside.join("canary");
    write(&canary, "scratch canary\n");
    symlink(&canary, events.join("file-link")).unwrap();
    symlink(outside.join("absent"), events.join("dangling")).unwrap();
    symlink(&outside, events.join("dir-link")).unwrap();
    std::fs::hard_link(&canary, events.join("hard-link")).unwrap();
    for alias in [
        "file-link",
        "dangling",
        "dir-link/canary",
        "dir-link/absent",
        "hard-link",
    ] {
        emit_event(
            events.join(alias).to_str().unwrap(),
            "fixture",
            "test",
            "ignored",
            "",
        );
    }
    assert_eq!(
        std::fs::read_to_string(&canary).unwrap(),
        "scratch canary\n"
    );
    assert!(!outside.join("absent").exists());

    let path = events.join("ordinary");
    let path = path.to_str().unwrap();
    let ready = std::sync::Barrier::new(4);
    std::thread::scope(|scope| {
        for kind in ["one", "two", "three", "four"] {
            let ready = &ready;
            scope.spawn(move || {
                ready.wait();
                emit_event(path, "fixture", "test", kind, "");
            });
        }
    });
    emit_event(path, "fixture", "test", "last", "");
    let text = std::fs::read_to_string(path).unwrap();
    let kinds: Vec<_> = text
        .lines()
        .map(|line| {
            serde_json::from_str::<serde_json::Value>(line).unwrap()["kind"]
                .as_str()
                .unwrap()
                .to_owned()
        })
        .collect();
    assert_eq!(kinds.last().unwrap(), "last");
    assert_eq!(text.lines().count(), 5);
    assert_eq!(
        kinds.into_iter().collect::<std::collections::BTreeSet<_>>(),
        ["one", "two", "three", "four", "last"]
            .into_iter()
            .map(str::to_owned)
            .collect()
    );
}

// The historical name is also the assertion ID in the protected C6 policy binding.
#[test]
fn a_failing_visudo_leaves_no_fragment_and_exits_2() {
    for (launcher, sub, extra) in [
        (
            NB,
            "install",
            vec!["--apply", "--node-id", NODE, "--now", NOW],
        ),
        (
            HS,
            "host-safety",
            vec!["--apply", "--no-watchdog", "--manifest", FX_MANIFEST],
        ),
    ] {
        let f = fx("visudo");
        healthy(&f);
        f.answer("visudo", None, Some(1));
        let o = f.run(launcher, sub, &extra);
        assert_eq!(code(&o), 1, "{sub}: {}", both(&o));
        let out = text(&o.stdout);
        assert!(!out.contains("✓ sudoers"), "{sub}: {out}");
        assert!(out.contains("visudo 검증 실패"), "{sub}: {out}");
        assert!(
            !f.at("/etc/sudoers.d/easy-vllm-host-safety").exists(),
            "{sub}"
        );
        sudoers_candidate_cleaned(&f);
    }
}

#[test]
fn a_placed_fragment_failing_visudo_is_a_failure() {
    let f = fx("visudo2");
    healthy(&f);
    let frag = f
        .at("/etc/sudoers.d/easy-vllm-host-safety")
        .display()
        .to_string();
    f.answer(&format!("visudo.-cf.{frag}"), None, Some(1));
    let o = f.run(NB, "install", &["--apply", "--node-id", NODE, "--now", NOW]);
    assert_eq!(code(&o), 1, "{}", both(&o));
    assert!(
        text(&o.stdout).contains("✗ sudoers 배치 실패"),
        "{}",
        both(&o)
    );
}

// ── C7: L3 disarms kdump and is judged by result state; no reboot ───────────────────────────────────────────────────

#[test]
fn l3_apply_is_judged_by_kernel_facts() {
    let f = fx("l3");
    healthy(&f);
    let grub = f.at("/boot/grub/grub.cfg");
    std::fs::set_permissions(&grub, std::fs::Permissions::from_mode(0o600)).unwrap();
    f.put(
        "/etc/default/grub.d/kdump-tools.cfg",
        "GRUB_CMDLINE_LINUX_DEFAULT=\"$GRUB_CMDLINE_LINUX_DEFAULT crashkernel=2G,high\"\n",
    );
    f.put("/etc/default/kdump-tools", "USE_KDUMP=1\nKDUMP_CMDLINE=x\n");
    let o = f.run(
        NB,
        "install",
        &["--apply", "--level=L3", "--node-id", NODE, "--now", NOW],
    );
    assert_eq!(code(&o), 0, "{}", both(&o));
    let dropin =
        std::fs::read_to_string(f.at("/etc/default/grub.d/zz-easy-vllm-blackbox.cfg")).unwrap();
    for tok in [
        "crashkernel=",
        "reserve_mem=",
        "ramoops.",
        "GRUB_CMDLINE_LINUX_DEFAULT",
    ] {
        assert!(!dropin.contains(tok), "{tok}: {dropin}");
    }
    assert!(
        !std::fs::read_to_string(f.at("/etc/default/grub.d/kdump-tools.cfg"))
            .unwrap()
            .contains("crashkernel=")
    );
    assert_eq!(
        std::fs::read_to_string(f.at("/etc/default/kdump-tools")).unwrap(),
        "USE_KDUMP=0\n"
    );
    let bak = f.at("/boot/grub/grub.cfg.easy-vllm-install-backup");
    assert_eq!(
        std::fs::metadata(&bak).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(std::fs::read(&bak).unwrap(), std::fs::read(&grub).unwrap());
    let calls = f.calls();
    assert!(
        calls.contains(&"systemctl disable --now kdump-tools".to_string()),
        "{calls:?}"
    );
    assert!(
        calls.contains(&"kdump-config unload".to_string()),
        "{calls:?}"
    );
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
        let o = f.run(
            NB,
            "install",
            &["--apply", "--level", "L3", "--node-id", NODE, "--now", NOW],
        );
        assert_eq!(code(&o), 1, "{}", both(&o));
        assert!(text(&o.stdout).contains(want), "{}", both(&o));
    }
}

#[test]
fn l3_sysctl_mismatch_is_a_failure() {
    let f = fx("l3sys");
    healthy(&f);
    f.answer("sysctl.-n.kernel.softlockup_panic", Some("0"), None);
    let o = f.run(
        NB,
        "install",
        &["--apply", "L3", "--node-id", NODE, "--now", NOW],
    );
    assert_eq!(code(&o), 1, "{}", both(&o));
    assert!(
        text(&o.stdout).contains("kernel.softlockup_panic=0(기대 1)"),
        "{}",
        both(&o)
    );
}

#[test]
fn l3_without_a_grub_backup_does_not_regenerate() {
    let f = fx("l3grub");
    healthy(&f);
    std::fs::remove_file(f.at("/boot/grub/grub.cfg")).unwrap();
    let o = f.run(
        NB,
        "install",
        &["--apply", "--level", "L3", "--node-id", NODE, "--now", NOW],
    );
    assert_eq!(code(&o), 1, "{}", both(&o));
    assert!(!f
        .calls()
        .iter()
        .any(|c| c.starts_with("update-grub") || c.starts_with("grub-mkconfig")));
}

#[test]
fn a_remaining_reservation_fails_the_install() {
    let f = fx("cks");
    healthy(&f);
    f.put("/sys/kernel/kexec_crash_size", "2415919104\n");
    let o = f.run(NB, "install", &["--apply", "--level", "L3", "--node-id", NODE, "--now", NOW]);
    assert_eq!(code(&o), 1, "{}", both(&o));
    assert!(text(&o.stdout).contains("kdump 예약 잔존"), "{}", both(&o));
}

/// A kernel without the kexec plane (WSL2: neither kexec_crash_size nor kexec_crash_loaded exists) cannot hold a
/// crash-kernel reservation, so the reservation check holds and says why; it is not "unreadable".
#[test]
fn an_l1_install_on_a_kernel_without_kexec_passes() {
    let f = fx("nokexec");
    healthy(&f);
    for p in [
        "/sys/kernel/kexec_crash_size",
        "/sys/kernel/kexec_crash_loaded",
    ] {
        std::fs::remove_file(f.at(p)).unwrap();
    }
    let o = f.run(
        NB,
        "install",
        &["--apply", "--level", "L1", "--node-id", NODE, "--now", NOW],
    );
    assert_eq!(code(&o), 0, "{}", both(&o));
    let out = text(&o.stdout);
    assert!(
        out.contains("kexec 평면 부재") && out.contains("INSTALL PASS (L1)"),
        "{out}"
    );
    assert!(!out.contains("판정할 수 없다"), "{out}");
}

/// WSL2 keeps nvidia-smi in its driver store `/usr/lib/wsl/lib`, which is on neither systemd's nor sudo's PATH. The
/// collector then sampled no GPU at all and the thermal watchdog read an empty GPU column (2026-12-14 live finding).
const WSL_SMI: &str = "/usr/lib/wsl/lib/nvidia-smi";
const WSL_UNIT_PATH: &str =
    "Environment=PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin:/usr/lib/wsl/lib";

/// A distinct stub for the driver-store nvidia-smi, so its calls are told apart from the PATH stub's.
fn wsl_smi(f: &Fx) {
    write_exec(
        &f.at(WSL_SMI),
        "#!/bin/sh\nprintf 'wsl-nvidia-smi %s\\n' \"$*\" >> \"$BB_STUB_LOG\"\necho 'NVIDIA GeForce RTX 5090'\n",
    );
}

#[test]
fn blackbox_units_find_nvidia_smi_in_the_wsl_driver_store() {
    let f = fx("wslgpu");
    healthy(&f);
    wsl_smi(&f);
    let o = f.run(
        NB,
        "install",
        &["--apply", "--level", "L1", "--node-id", NODE, "--now", NOW],
    );
    assert_eq!(code(&o), 0, "{}", both(&o));
    for u in [
        "easy-vllm-blackbox-collect.service",
        "easy-vllm-blackbox-watchdog.service",
        "easy-vllm-blackbox-thermal.service",
    ] {
        let t = std::fs::read_to_string(f.at(&format!("/etc/systemd/system/{u}"))).unwrap();
        assert!(t.lines().any(|l| l == WSL_UNIT_PATH), "{u}: {t}");
    }
    // the installer's own GPU-name probe ran the driver-store nvidia-smi, not whatever sudo's PATH holds
    assert!(
        f.calls()
            .iter()
            .any(|c| c.starts_with("wsl-nvidia-smi --query-gpu=name")),
        "{:?}",
        f.calls()
    );
    // a host without that directory keeps its units byte for byte (no PATH line)
    let g = fx("nowslgpu");
    healthy(&g);
    let o = g.run(
        NB,
        "install",
        &["--apply", "--level", "L1", "--node-id", NODE, "--now", NOW],
    );
    assert_eq!(code(&o), 0, "{}", both(&o));
    let t = std::fs::read_to_string(g.at("/etc/systemd/system/easy-vllm-blackbox-collect.service"))
        .unwrap();
    assert!(!t.contains("Environment=PATH="), "{t}");
}

#[test]
fn the_memwatch_unit_finds_nvidia_smi_in_the_wsl_driver_store() {
    let f = fx("hswsl");
    wsl_smi(&f);
    let o = f.run(HS, "host-safety", &["--apply", "--manifest", FX_MANIFEST]);
    assert_eq!(code(&o), 0, "{}", both(&o));
    let unit =
        std::fs::read_to_string(f.at("/etc/systemd/system/easy-vllm-memwatch.service")).unwrap();
    assert!(unit.lines().any(|l| l == WSL_UNIT_PATH), "{unit}");
}

/// The verifier judges the GPU axis by its outcome: on a host with nvidia-smi, recent samples must carry gpu_temp.
#[test]
fn verify_fails_an_empty_gpu_axis_on_a_gpu_host() {
    let samples = |f: &Fx, row: &str| {
        write(
            &f.node_dir().join(format!("samples/{DAY}.csv")),
            &format!("ts,mem_avail,mem_rate,gpu_temp,gpu_pwr,gpu_sm,gpu_util,gpu_mem,load1,ctr_n,soc_temp,soc_zone\n{row}\n{row}\n"),
        );
    };
    for (gpu, row, want) in [
        (true, "1,50000,,,,,,,0.4,0,,", "fail"),
        (true, "1,50000,,45,87.25,2400,50,1234,0.4,0,,", "pass"),
        (false, "1,50000,,,,,,,0.4,0,,", "n/a"),
    ] {
        let f = fx("gpuaxis");
        std::fs::create_dir_all(f.node_dir()).unwrap();
        if gpu {
            wsl_smi(&f);
        }
        samples(&f, row);
        let o = f.run(VB, "verify", &["--check", "--node-id", NODE, "--now", NOW]);
        assert!(
            record(&f).contains(&format!(
                "{{\"check\":\"gpu_axis\",\"verdict\":\"{want}\"}}"
            )),
            "{gpu} {row}: {}",
            both(&o)
        );
    }
}

/// Only the whole plane being absent counts: a missing size beside a present loaded flag is still undecidable.
#[test]
fn a_missing_kexec_size_beside_the_loaded_flag_still_fails() {
    let f = fx("halfkexec");
    healthy(&f);
    std::fs::remove_file(f.at("/sys/kernel/kexec_crash_size")).unwrap();
    let o = f.run(
        NB,
        "install",
        &["--apply", "--level", "L1", "--node-id", NODE, "--now", NOW],
    );
    assert_eq!(code(&o), 1, "{}", both(&o));
    assert!(text(&o.stdout).contains("판정할 수 없다"), "{}", both(&o));
}

#[test]
fn with_kdump_is_refused() {
    let f = fx("kdump");
    let o = f.run(HS, "host-safety", &["--with-kdump"]);
    assert_eq!(code(&o), 2, "{}", both(&o));
    assert!(
        text(&o.stderr).contains("거부: --with-kdump 는 폐지됐습니다"),
        "{}",
        both(&o)
    );
    assert_eq!(f.calls(), Vec::<String>::new());
}

// ── C5: the persistent memwatch unit ─────────────────────────────────────────────────────────────────────────────────

#[test]
fn host_safety_apply_enables_the_memwatch_unit_and_arms_the_watchdog() {
    let f = fx("hs");
    f.put("/sys/class/watchdog/watchdog0/state", "active\n");
    f.put(
        "/sys/class/watchdog/watchdog0/identity",
        "SBSA Generic Watchdog\n",
    );
    f.put("/sys/class/watchdog/watchdog0/options", "0x81a0\n");
    f.put("/sys/class/watchdog/watchdog0/timeout", "60\n");
    let o = f.run(HS, "host-safety", &["--apply", "--manifest", FX_MANIFEST]);
    assert_eq!(code(&o), 0, "{}", both(&o));
    let unit =
        std::fs::read_to_string(f.at("/etc/systemd/system/easy-vllm-memwatch.service")).unwrap();
    // the threshold is the manifest's host_safety.mem_floor_mib (fixture 9216), rendered by the installer (no default)
    assert!(
        unit.lines()
            .any(|l| l == "ExecStart=/usr/local/sbin/easy-vllm-memwatch @vllm 9216 1"),
        "{unit}"
    );
    // unified: the discrete-only VRAM watchdog is not placed, and the run says so
    assert!(!f.at("/usr/local/sbin/easy-vllm-vramwatch").exists());
    assert!(
        text(&o.stdout).contains("VRAM 워치독: 미적용(gpu_memory_model=unified"),
        "{}",
        both(&o)
    );
    // the installed copies are byte copies of the built executables (not links), and the drop helper is its own executable
    let copy = std::fs::read(f.at("/usr/local/sbin/easy-vllm-memwatch")).unwrap();
    assert_eq!(
        copy,
        std::fs::read(env!("CARGO_BIN_EXE_mem_watchdog")).unwrap()
    );
    assert!(copy.starts_with(b"\x7fELF"));
    assert!(
        !std::fs::symlink_metadata(f.at("/usr/local/sbin/easy-vllm-memwatch"))
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(
        std::fs::read(f.at("/usr/local/sbin/vllm-drop-caches")).unwrap(),
        std::fs::read(env!("CARGO_BIN_EXE_vllm_drop_caches")).unwrap()
    );
    let calls = f.calls();
    assert!(
        calls.contains(&"systemctl enable --now easy-vllm-memwatch.service".to_string()),
        "{calls:?}"
    );
    assert!(
        calls.contains(&"systemctl daemon-reexec".to_string()),
        "{calls:?}"
    );
    assert!(!calls.iter().any(|c| c.starts_with("docker ")), "{calls:?}");
    assert!(
        !calls.iter().any(|c| c.starts_with("sudo ")),
        "no self-check on a staging root: {calls:?}"
    );
    sudoers_placed(&f);
    let dropin =
        std::fs::read_to_string(f.at("/etc/systemd/system.conf.d/10-easy-vllm-watchdog.conf"))
            .unwrap();
    assert!(
        dropin.ends_with("[Manager]\nRuntimeWatchdogSec=60s\n"),
        "no pretimeout key for options 0x81a0: {dropin}"
    );
    let earlyoom = std::fs::read_to_string(f.at("/etc/default/earlyoom")).unwrap();
    assert!(earlyoom.contains("earlyoom|easy-vllm-memw)'"), "{earlyoom}");
}

#[test]
fn a_short_watchdog_timeout_is_refused() {
    let f = fx("wdsec");
    f.put("/sys/class/watchdog/watchdog0/state", "inactive\n");
    let before = f.tree();
    let o = f.run(HS, "host-safety", &["--apply", "--watchdog-sec=10"]);
    assert_eq!(code(&o), 2, "{}", both(&o));
    assert!(
        text(&o.stderr).contains("하한 15초 미만이라 거부한다"),
        "{}",
        both(&o)
    );
    assert!(!f
        .at("/etc/systemd/system.conf.d/10-easy-vllm-watchdog.conf")
        .exists());
    let o = f.run(HS, "host-safety", &["--watchdog-sec=invalid"]);
    assert_eq!(code(&o), 2, "{}", both(&o));
    assert!(
        text(&o.stderr).contains("--watchdog-sec 는 정수여야 한다"),
        "{}",
        both(&o)
    );
    assert_eq!(f.calls(), Vec::<String>::new());
    assert_eq!(f.tree(), before);
}

// ── command line ─────────────────────────────────────────────────────────────────────────────────────────────────────

#[test]
fn the_level_is_accepted_in_three_spellings_and_invalid_arguments_exit_2() {
    for args in [vec!["--level", "L2"], vec!["--level=L2"], vec!["L2"]] {
        let f = fx("lvl");
        let mut a = args.clone();
        a.extend(["--node-id", NODE]);
        let o = f.run(NB, "install", &a);
        assert_eq!(code(&o), 0, "{args:?}: {}", both(&o));
        assert!(
            text(&o.stdout).contains("레벨=L2"),
            "{args:?}: {}",
            both(&o)
        );
        assert!(
            text(&o.stdout).contains("N/A: multi manifest 부재"),
            "{args:?}: {}",
            both(&o)
        );
    }
    let f = fx("bogus");
    for (sub, launcher) in [
        ("install", NB),
        ("host-safety", HS),
        ("verify", VB),
        ("purge", PG),
    ] {
        let o = f.run(launcher, sub, &["--bogus"]);
        assert_eq!(code(&o), 2, "{sub}: {}", both(&o));
    }
    assert_eq!(
        code(&f.run(NB, "install", &["--level", "L4", "--node-id", NODE])),
        2
    );
    assert_eq!(code(&f.run(NB, "install", &["L4"])), 2);
    assert_eq!(code(&f.run(NB, "install", &["--node-id", "Bad_Slug"])), 2);
    assert_eq!(f.calls(), Vec::<String>::new());
}



/// A launcher (relative to the skill's `scripts/`) where this checkout holds it: the blackbox and host-safety launchers sit
/// under their source on the main and under the sub install placement on a sub (`role_contract::repo_input::placed`).
fn launcher_path(launcher: &str) -> PathBuf {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    role_contract::repo_input::placed(&repo, &format!("skills/terraforming_node/scripts/{launcher}"))
        .unwrap_or_else(|| panic!("{launcher}: not in this checkout"))
}

#[test]
fn install_and_verify_validate_now_before_host_work() {
    let f = fx("now");
    let proof = f.node_dir().join("capture_verified.json");
    let previous = "{\"checked_utc\":\"2026-11-18T02:00:00Z\"}\n";
    write(&proof, previous);
    let before = f.tree();
    let bin = Path::new(env!("CARGO_BIN_EXE_bb_host")).parent().unwrap();
    for (launcher, expected_code) in [(NB, 0), (VB, 1)] {
        let source = launcher_path(launcher);
        let wrapper = f.repo.join("scripts").join(launcher);
        std::fs::copy(source, &wrapper).unwrap();
        let run = |now: &str| {
            exec_gate::output(
                Command::new("/bin/bash")
                    .arg(&wrapper)
                    .arg("--root")
                    .arg(&f.root)
                    .args(["--node-id", NODE, "--now", now])
                    .args(if launcher == NB {
                        vec!["--manifest".to_string(), f.manifest().display().to_string()]
                    } else {
                        vec![]
                    })
                    .env_clear()
                    .env("PATH", &f.bin)
                    .env("TMPDIR", f.tmp())
                    .env("BB_STUB_LOG", &f.log)
                    .env("BB_STUB_DIR", &f.answers)
                    .env("TERRAFORMING_BIN_DIR", bin)
                    .env("SUDO_USER", user()),
            )
        };

        for now in [
            "not-a-time",
            "0000-01-01T00:00:00Z",
            "1900-02-29T00:00:00Z",
            "2026-04-31T00:00:00Z",
            "2026-11-18T24:00:00Z",
            "2026-11-18T03:60:00Z",
            "2026-11-18T03:00:60Z",
            "2026-11- 8T03:00:00Z",
            "2026-11-18t03:00:00z",
            "2026-11-18T03:00:00+00:00",
            "2026-11-18T03:00:00Z\"",
        ] {
            let o = run(now);
            assert_eq!(code(&o), 2, "{launcher} {now:?}: {}", both(&o));
            let err = text(&o.stderr);
            assert!(
                err.contains("--now <ISO>") && err.contains("YYYY-MM-DDTHH:MM:SSZ"),
                "{err}"
            );
            assert!(o.stdout.is_empty(), "{launcher}: {}", both(&o));
            assert!(f.calls().is_empty(), "{launcher}: {:?}", f.calls());
            assert_eq!(f.tree(), before, "{launcher} changed the staging root");
            assert_eq!(std::fs::read_to_string(&proof).unwrap(), previous);
        }

        for now in [NOW, "0004-02-29T23:59:59Z"] {
            let o = run(now);
            assert_eq!(code(&o), expected_code, "{launcher} {now:?}: {}", both(&o));
            if launcher == VB {
                let value: serde_json::Value = serde_json::from_str(&record(&f)).unwrap();
                assert_eq!(value["checked_utc"], now);
            } else {
                assert!(text(&o.stdout).contains("DRY-RUN"), "{}", both(&o));
            }
        }
    }
}

#[test]
fn help_names_the_flags_callers_use() {
    let out =
        exec_gate::output(Command::new(env!("CARGO_BIN_EXE_bb_host")).args(["install", "--help"]));
    assert_eq!(code(&out), 0);
    let h = text(&out.stdout);
    for w in [
        "--apply",
        "--level",
        "L1|L2|L3",
        "--root",
        "--suggest-ramoops",
    ] {
        assert!(h.contains(w), "{w}: {h}");
    }
    for sub in ["install", "host-safety", "verify", "purge", "identity"] {
        let out =
            exec_gate::output(Command::new(env!("CARGO_BIN_EXE_bb_host")).args([sub, "--help"]));
        assert_eq!(code(&out), 0, "{sub}: {}", both(&out));
        let h = text(&out.stdout);
        assert!(h.contains("2 인자 오류"), "{sub}: {h}");
        if sub == "verify" {
            assert!(h.contains("3 크래시 시험 거부"), "{h}");
        }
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
    assert!(
        n >= 5,
        "the host-safety sources were not found in {}",
        dir.display()
    );
}

// ── C7 (verify): the crash test's gates and the proof record ─────────────────────────────────────────────────────────

const VB: &str = "node_blackbox/verify_node_blackbox.sh";

/// A staged `/proc/sysrq-trigger` that must stay empty: the crash test may only write it after all three gates.
fn sysrq_armed(f: &Fx) -> PathBuf {
    f.put("/proc/sysrq-trigger", "");
    f.put("/proc/sys/kernel/sysrq", "");
    f.at("/proc/sysrq-trigger")
}

fn untouched(f: &Fx, sysrq: &Path) {
    assert_eq!(
        std::fs::read_to_string(sysrq).unwrap(),
        "",
        "the staged sysrq trigger was written"
    );
    assert_eq!(
        std::fs::read_to_string(f.at("/proc/sys/kernel/sysrq")).unwrap(),
        ""
    );
    assert!(
        !f.node_dir().join(".crash_test_marker").exists(),
        "a marker was left before the gates passed"
    );
}

#[test]
fn the_crash_test_refuses_while_vllm_runs_or_docker_cannot_answer() {
    for (reply, rc, want) in [
        (
            Some("abc123 easy-vllm:0.31 single-serve"),
            None,
            "vLLM 컨테이너가 실행 중",
        ),
        // A serving container named without "vllm" is caught by its image.
        (
            Some("abc123 vllm/vllm-openai:v1 mn-hy3-master"),
            None,
            "vLLM 컨테이너가 실행 중",
        ),
        (None, Some(1), "docker 상태를 조회할 수 없다"),
    ] {
        let f = fx("crash");
        let sysrq = sysrq_armed(&f);
        f.put("/sys/module/pstore/parameters/backend", "efi_pstore\n");
        f.answer("docker.ps", reply, rc);
        let o = f.run(
            VB,
            "verify",
            &[
                "--crash-test",
                "--node-id",
                NODE,
                "--confirm=CRASH-anything",
            ],
        );
        assert_eq!(code(&o), 3, "{}", both(&o));
        assert!(text(&o.stdout).contains(want), "{}", both(&o));
        untouched(&f, &sysrq);
    }
}

#[test]
fn the_crash_test_refuses_without_a_capture_path_or_with_a_wrong_token() {
    let f = fx("crash2");
    let sysrq = sysrq_armed(&f);
    let o = f.run(VB, "verify", &["--crash-test", "--node-id", NODE]);
    assert_eq!(code(&o), 3, "{}", both(&o));
    assert!(text(&o.stdout).contains("포착 수단 부재"), "{}", both(&o));
    untouched(&f, &sysrq);
    f.put("/sys/module/pstore/parameters/backend", "efi_pstore\n");
    let o = f.run(
        VB,
        "verify",
        &[
            "--crash-test",
            "--node-id",
            NODE,
            "--confirm",
            "CRASH-not-this-host",
        ],
    );
    assert_eq!(code(&o), 3, "{}", both(&o));
    assert!(
        text(&o.stdout).contains("확인 문자열 불일치"),
        "{}",
        both(&o)
    );
    untouched(&f, &sysrq);
    std::fs::set_permissions(&f.root, std::fs::Permissions::from_mode(0o555)).unwrap();
    let o = f.run(VB, "verify", &["--crash-test", "--node-id", NODE]);
    assert_eq!(code(&o), 1, "{}", both(&o));
    assert!(
        f.calls()
            .iter()
            .all(|c| !c.starts_with("docker ") || c.starts_with("docker ps ")),
        "{:?}",
        f.calls()
    );
}

fn record(f: &Fx) -> String {
    std::fs::read_to_string(f.node_dir().join("capture_verified.json")).unwrap()
}

#[test]
fn term_contract_uses_absolute_bash_and_a_private_docker_stub() {
    let f = fx("term");
    // PATH-based bash remains available for the other verifier checks.
    std::fs::remove_file(f.bin.join("bash")).unwrap();
    write_exec(&f.bin.join("bash"), STUB);
    let unrelated = f.tmp().join("unrelated");
    write(&unrelated, "keep\n");
    let probe = r#"#!/bin/bash
[[ $BB_DRY_RUN == 1 ]] || exit 1
stub=$(command -v docker) || exit 1
printf '%s\n' "$stub" >> "$BB_STUB_DIR/term"
/usr/bin/stat -c '%a' -- "${stub%/*}" "$stub" >> "$BB_STUB_DIR/term" || exit 1
docker || exit 1
exec /bin/sleep 20
"#;
    for script in [
        "node_blackbox/mem_watchdog_eta.sh",
        "host_safety/mem_watchdog.sh",
    ] {
        write_exec(&f.repo.join("scripts").join(script), probe);
    }

    let o = f.run(VB, "verify", &["--check", "--node-id", NODE, "--now", NOW]);
    assert_eq!(
        text(&o.stdout)
            .matches("SIGTERM 정지 계약(2.5s 내)")
            .count(),
        2,
        "{}",
        both(&o)
    );
    let evidence = std::fs::read_to_string(f.answers.join("term")).unwrap();
    let lines: Vec<_> = evidence.lines().collect();
    assert_eq!(lines.len(), 6, "{evidence}");
    assert_ne!(lines[0], lines[3], "each probe needs a fresh stub");
    let (entries, _) = lines.as_chunks::<3>();
    for entry in entries {
        let docker = Path::new(entry[0]);
        let directory = docker.parent().unwrap();
        assert_eq!(directory.parent(), Some(f.tmp().as_path()), "{docker:?}");
        assert_eq!(&entry[1..], &["700", "700"]);
        assert!(!directory.exists(), "{directory:?}");
    }
    assert_eq!(std::fs::read_to_string(unrelated).unwrap(), "keep\n");
    assert_eq!(std::fs::read_dir(f.tmp()).unwrap().count(), 1);
}

#[test]
fn check_carries_a_previous_proof_and_never_creates_one() {
    let f = fx("record");
    std::fs::create_dir_all(f.node_dir()).unwrap();
    f.put(
        "/etc/easy-vllm/eta_params.env",
        "BB_KILL_LATENCY_S=6.0\nBB_DETECT_MARGIN_S=2.0\nBB_DEBOUNCE_POLLS=3.0\nBB_ABS_BAND_MIB=6144\nBB_MEM_TOTAL_MIB=124608\n",
    );
    let o = f.run(VB, "verify", &["--check", "--node-id", NODE, "--now", NOW]);
    assert_eq!(
        code(&o),
        1,
        "the stub node has failing checks: {}",
        both(&o)
    );
    let r = record(&f);
    assert!(r.starts_with("{\n  \"schema_version\": 2,\n  \"node_id\": \"probe\",\n  \"mode\": \"check\",\n  \"checked_utc\": \"2026-11-18T03:00:00Z\",\n  \"capture_proven\": null,\n"), "{r}");
    assert!(
        r.contains("{\"check\":\"kdump_disarmed\",\"verdict\":\"pass\"}")
            && r.contains("{\"check\":\"pstore_backend\",\"verdict\":\"fail\"}"),
        "{r}"
    );
    // A schema-1 post record is carried forward as the proof, unchanged by a --check.
    write(&f.node_dir().join("capture_verified.json"), "{\"mode\": \"post\", \"verified_utc\": \"2026-07-31T00:00:00Z\", \"pass\": 28, \"fail\": 0, \"pending\": 0}");
    let o = f.run(VB, "verify", &["--node-id", NODE, "--now", NOW]);
    assert_eq!(code(&o), 1, "{}", both(&o));
    let r = record(&f);
    assert!(r.contains("\"capture_proven\": {\"proven_utc\": \"2026-07-31T00:00:00Z\", \"pass\": 28, \"fail\": 0, \"pending\": 0},"), "{r}");
    assert!(text(&o.stdout).contains("이월했다"), "{}", both(&o));
    let calls = f.calls();
    assert!(
        calls.iter().any(|c| c.starts_with("blackbox_eta.sh ")
            && c.contains("--set abs_band_mib=6144")
            && c.contains("--mem-total-mib 124608")
            && c.contains("--explain 10000 100")),
        "the ETA guard needs the installed required band and MemTotal: {calls:?}"
    );
}

/// A host without the EFI variable plane (WSL2) has no efi_pstore: the L3 readiness checks are not applicable, the
/// record names the platform, and the closing line says the proof is impossible here rather than merely pending.
#[test]
fn verify_on_a_host_without_efi_marks_l3_not_applicable() {
    let f = fx("noefi");
    std::fs::create_dir_all(f.node_dir()).unwrap();
    std::fs::remove_dir(f.at("/sys/firmware/efi")).unwrap();
    f.put("/sys/module/pstore/parameters/backend", "(null)\n");
    let o = f.run(VB, "verify", &["--check", "--node-id", NODE, "--now", NOW]);
    let out = text(&o.stdout);
    let r = record(&f);
    for check in [
        "pstore_backend",
        "pstore_mount",
        "pstore_archive",
        "pstore_records",
        "panic_promote",
    ] {
        assert!(
            r.contains(&format!("{{\"check\":\"{check}\",\"verdict\":\"n/a\"}}")),
            "{check}: {r}"
        );
    }
    assert!(
        r.contains("{\"check\":\"kdump_disarmed\",\"verdict\":\"pass\"}"),
        "{r}"
    );
    assert!(r.contains("\"capture_platform\": \"no-efi-plane\","), "{r}");
    assert!(
        out.contains("EFI 평면 부재") && out.contains("이 플랫폼에서는 사후 포착을 증명할 수 없다"),
        "{out}"
    );
    // An EFI host records its platform too, so the field is never silently absent.
    let g = fx("efi");
    std::fs::create_dir_all(g.node_dir()).unwrap();
    g.run(VB, "verify", &["--check", "--node-id", NODE, "--now", NOW]);
    assert!(record(&g).contains("\"capture_platform\": \"efi\","));
}

/// The verifier no longer reads an unreadable kexec size as a reservation of 0.
#[test]
fn verify_reads_a_half_present_kexec_plane_as_undecidable() {
    let f = fx("vhalf");
    std::fs::create_dir_all(f.node_dir()).unwrap();
    f.put("/sys/kernel/kexec_crash_loaded", "0\n");
    let o = f.run(VB, "verify", &["--check", "--node-id", NODE, "--now", NOW]);
    assert!(
        record(&f).contains("{\"check\":\"kdump_disarmed\",\"verdict\":\"fail\"}"),
        "{}",
        both(&o)
    );
    assert!(text(&o.stdout).contains("판정할 수 없다"), "{}", both(&o));
}

/// WSL2 reports its pstore backend as "(null)": that is no capture path, so the crash test must not panic the VM.
#[test]
fn the_crash_test_refuses_a_null_pstore_backend() {
    let f = fx("crashnull");
    let sysrq = sysrq_armed(&f);
    f.put("/sys/module/pstore/parameters/backend", "(null)\n");
    let o = f.run(
        VB,
        "verify",
        &[
            "--crash-test",
            "--node-id",
            NODE,
            "--confirm=CRASH-anything",
        ],
    );
    assert_eq!(code(&o), 3, "{}", both(&o));
    assert!(text(&o.stdout).contains("포착 수단 부재"), "{}", both(&o));
    untouched(&f, &sysrq);
}

#[test]
fn post_crash_with_a_failure_carries_the_proof_and_reads_record_content() {
    let f = fx("post");
    std::fs::create_dir_all(f.node_dir()).unwrap();
    let marker = f.node_dir().join(".crash_test_marker");
    write(&marker, "2026-11-18T02:59:00Z\n");
    // The marker is older than the bundle (a fixed past time, not a clock reading).
    std::fs::File::options()
        .write(true)
        .open(&marker)
        .unwrap()
        .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000))
        .unwrap();
    // An archive bundle written after the marker, holding the panic text.
    write(
        &f.at("/var/lib/systemd/pstore/1763434800/001/dmesg.txt"),
        "<0>Kernel panic - not syncing: sysrq triggered crash\n",
    );
    let o = f.run(
        VB,
        "verify",
        &["--post-crash", "--node-id", NODE, "--now", NOW],
    );
    assert_eq!(code(&o), 1, "{}", both(&o));
    let r = record(&f);
    assert!(
        r.contains("\"mode\": \"post\"") && r.contains("\"capture_proven\": null,"),
        "a failing post-crash run proves nothing: {r}"
    );
    for check in ["crash_marker", "pstore_landed", "pstore_content"] {
        assert!(
            r.contains(&format!("{{\"check\":\"{check}\",\"verdict\":\"pass\"}}")),
            "{check}: {r}"
        );
    }
}

/// A fixture process whose argv is `bash <scratch>/mem_watchdog.sh <filter>` (blocked on a FIFO, no child), and a decoy
/// that only mentions the name (`bash -c … mem_watchdog.sh`).
struct Procs(Vec<std::process::Child>);
impl Drop for Procs {
    fn drop(&mut self) {
        for c in &mut self.0 {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

fn watchdog_and_decoy(dir: &Path, filter: &str) -> Procs {
    let fifo = dir.join("hold");
    let c = std::ffi::CString::new(fifo.display().to_string()).unwrap();
    // SAFETY: a valid NUL-terminated path.
    assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
    let wd = dir.join("mem_watchdog.sh");
    write(&wd, &format!("read -r _ < '{}'\n", fifo.display()));
    let a = exec_gate::spawn(
        Command::new("/bin/bash")
            .arg(&wd)
            .arg(filter)
            .stdin(Stdio::null()),
    );
    let b = exec_gate::spawn(
        Command::new("/bin/bash")
            .args([
                "-c",
                &format!("read -r _ < '{}'", fifo.display()),
                "mem_watchdog.sh",
            ])
            .stdin(Stdio::null()),
    );
    // Both block in open(2) on the FIFO; give them the moment to get there.
    for _ in 0..50 {
        let ready = [a.id(), b.id()].iter().all(|p| {
            std::fs::read(format!("/proc/{p}/cmdline"))
                .map(|v| !v.is_empty())
                .unwrap_or(false)
        });
        if ready {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    Procs(vec![a, b])
}

/// The staged `/proc` holds only the fixture processes (links to their real entries): the host's own watchdogs are never
/// seen, so an `--apply` purge cannot signal them.
fn stage_procs(f: &Fx, procs: &Procs) {
    std::fs::create_dir_all(f.at("/proc")).unwrap();
    for c in &procs.0 {
        std::os::unix::fs::symlink(
            format!("/proc/{}", c.id()),
            f.at(&format!("/proc/{}", c.id())),
        )
        .unwrap();
    }
}

#[test]
fn no_zombie_counts_watchdogs_by_argv_fields_not_by_mention() {
    let f = fx("zombie");
    let filter = format!("tn-zombie-{}", std::process::id());
    let procs = watchdog_and_decoy(&f._s.0, &filter);
    stage_procs(&f, &procs);
    let o = f.run(VB, "verify", &["--node-id", NODE, "--now", NOW]);
    let out = text(&o.stdout);
    let line = out
        .lines()
        .find(|l| l.contains("협역 워치독 고아"))
        .unwrap_or_default()
        .to_string();
    assert!(
        line.contains(&format!("'{filter}'→0개(고아)")),
        "the narrow watchdog is an orphan (no container answers): {out}"
    );
    assert_eq!(
        line.matches(&filter).count(),
        1,
        "the decoy that only names the script is not counted: {line}"
    );
    assert!(
        f.calls().contains(&format!(
            "docker ps --filter name={filter} --filter status=running -q"
        )),
        "{:?}",
        f.calls()
    );
}

#[test]
fn no_zombie_counts_the_launcher_exec_shape_and_spares_a_decoy_that_only_names_it() {
    use std::os::unix::process::CommandExt;
    let f = fx("zombie-exec");
    // the launcher's `exec -a` shape: argv[0] is `<dir>/mem_watchdog.sh`, argv[1] the first argument (here `300`, which
    // `sleep` needs and the verifier reads as the instance's name filter)
    let filter = "300";
    let script = f._s.0.join("mem_watchdog.sh");
    let wd = exec_gate::spawn(
        Command::new("/bin/bash")
            .args([
                "-c",
                &format!("exec -a '{}' /bin/sleep {filter}", script.display()),
            ])
            .stdin(Stdio::null()),
    );
    // a program that merely carries the name in a later argument
    let decoy = exec_gate::spawn(
        Command::new("/bin/sleep")
            .arg0("sleep")
            .arg("301")
            .stdin(Stdio::null()),
    );
    // and one whose program name only starts like the script
    let near = exec_gate::spawn(
        Command::new("/bin/sleep")
            .arg0("mem_watchdog.sh.d/other")
            .arg("302")
            .stdin(Stdio::null()),
    );
    let procs = Procs(vec![wd, decoy, near]);
    for _ in 0..50 {
        if procs.0.iter().all(|c| {
            std::fs::read(format!("/proc/{}/cmdline", c.id()))
                .map(|v| !v.is_empty())
                .unwrap_or(false)
        }) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    stage_procs(&f, &procs);
    let o = f.run(VB, "verify", &["--node-id", NODE, "--now", NOW]);
    let out = text(&o.stdout);
    let line = out
        .lines()
        .find(|l| l.contains("협역 워치독 고아"))
        .unwrap_or_default()
        .to_string();
    assert!(
        line.contains(&format!("'{filter}'→0개(고아)")),
        "the exec-shape instance is found by its argv[0]: {out}"
    );
    assert!(
        !line.contains("301") && !line.contains("302"),
        "a process that is not an instance is not counted: {line}"
    );
}

// ── C9: purge ────────────────────────────────────────────────────────────────────────────────────────────────────────

const PG: &str = "node_blackbox/purge_host_safety.sh";

/// What a purge may run without `--apply`: read-only queries only.
fn mutating(calls: &[String]) -> Vec<String> {
    calls
        .iter()
        .filter(|c| {
            !(c.starts_with("systemctl list-unit-files ")
                || c.starts_with("systemctl is-active ")
                || c.starts_with("ufw status"))
        })
        .cloned()
        .collect()
}

fn purgeable(f: &Fx) {
    f.put(
        "/boot/grub/grub.cfg",
        "menuentry 'x' { linux /vmlinuz ro }\n",
    );
    for (k, v) in [
        ("kernel.hung_task_panic", "0"),
        ("kernel.softlockup_panic", "0"),
        ("kernel.hung_task_timeout_secs", "120"),
    ] {
        f.answer(&format!("sysctl.-n.{k}"), Some(v), None);
    }
    f.answer("systemctl.is-active", None, Some(3));
    f.put("/usr/local/sbin/easy-vllm-memwatch", "old\n");
    f.put("/etc/sudoers.d/easy-vllm-host-safety", "x\n");
    f.put("/etc/default/grub.d/zz-easy-vllm-blackbox.cfg", "x\n");
}

#[test]
fn a_purge_dry_run_changes_nothing() {
    let f = fx("pdry");
    purgeable(&f);
    let before = f.tree();
    let o = f.run(
        PG,
        "purge",
        &["--node-id", NODE, "--no-require-seed", "--purge-packages"],
    );
    assert_eq!(code(&o), 0, "{}", both(&o));
    let out = text(&o.stdout);
    assert!(
        out.contains("모드: DRY-RUN")
            && out.contains("DRY-RUN 종료")
            && !out.contains("PURGE PASS"),
        "{out}"
    );
    assert!(
        out.lines()
            .filter(|l| l.trim_start().starts_with("(dry-run) "))
            .count()
            >= 5,
        "{out}"
    );
    assert_eq!(f.tree(), before);
    assert_eq!(mutating(&f.calls()), Vec::<String>::new());
}

#[test]
fn the_seed_gate_refuses_before_any_step_and_apply_needs_privilege() {
    let f = fx("pseed");
    let o = f.run(
        PG,
        "purge",
        &["--node-id", NODE, "--seed-dir=/nonexistent-c4-probe"],
    );
    assert_eq!(code(&o), 1, "{}", both(&o));
    assert!(
        text(&o.stdout).contains("저널 수확 전 제거 금지")
            && !text(&o.stdout).contains("(dry-run)"),
        "{}",
        both(&o)
    );
    assert_eq!(f.calls(), Vec::<String>::new());
    let seed = f._s.0.join("seed");
    write(&seed.join("memwatch-journal.txt"), "a\nb\n");
    let o = f.run(
        PG,
        "purge",
        &["--node-id", NODE, "--seed-dir", seed.to_str().unwrap()],
    );
    assert_eq!(code(&o), 0, "{}", both(&o));
    assert!(
        text(&o.stdout).contains("✓ Phase 0 시드 확인") && text(&o.stdout).contains("(2 줄)"),
        "{}",
        both(&o)
    );
    std::fs::set_permissions(&f.root, std::fs::Permissions::from_mode(0o555)).unwrap();
    let o = f.run(
        PG,
        "purge",
        &["--apply", "--node-id", NODE, "--no-require-seed"],
    );
    assert_eq!(code(&o), 1, "{}", both(&o));
    assert_eq!(mutating(&f.calls()), Vec::<String>::new());
}

#[test]
fn purge_apply_removes_and_rereads_every_result() {
    let f = fx("papply");
    purgeable(&f);
    let grub = f.at("/boot/grub/grub.cfg");
    let bak = f.at("/boot/grub/grub.cfg.easy-vllm-purge-backup");
    std::fs::set_permissions(&grub, std::fs::Permissions::from_mode(0o640)).unwrap();
    write(
        &bak,
        "an older grub.cfg with extra bytes that must be removed\n",
    );
    std::fs::set_permissions(&bak, std::fs::Permissions::from_mode(0o644)).unwrap();
    let o = f.run(
        PG,
        "purge",
        &["--apply", "--node-id", NODE, "--no-require-seed"],
    );
    assert_eq!(code(&o), 0, "{}", both(&o));
    assert!(
        text(&o.stdout).contains("PURGE PASS — 잔재 0"),
        "{}",
        both(&o)
    );
    for p in [
        "/usr/local/sbin/easy-vllm-memwatch",
        "/etc/sudoers.d/easy-vllm-host-safety",
        "/etc/default/grub.d/zz-easy-vllm-blackbox.cfg",
    ] {
        assert!(!f.at(p).exists(), "{p}");
    }
    assert_eq!(
        std::fs::metadata(&bak).unwrap().permissions().mode() & 0o777,
        0o640
    );
    assert_eq!(std::fs::read(&bak).unwrap(), std::fs::read(&grub).unwrap());
    let calls = f.calls();
    assert!(calls.contains(&"update-grub ".to_string()), "{calls:?}");
    assert!(
        calls.contains(&"sysctl -w kernel.hung_task_panic=0".to_string()),
        "{calls:?}"
    );
    assert!(
        !calls
            .iter()
            .any(|c| c.contains("install_") || c.starts_with("pkill") || c.starts_with("pgrep")),
        "{calls:?}"
    );
}

#[test]
fn failing_package_and_sysctl_steps_fold_into_fail() {
    let f = fx("pfail");
    purgeable(&f);
    f.answer("apt-get", None, Some(100));
    f.answer("dpkg-query", Some("install ok installed"), None);
    f.answer("sysctl.-n.kernel.softlockup_panic", Some("1"), None);
    let o = f.run(
        PG,
        "purge",
        &[
            "--apply",
            "--purge-packages",
            "--node-id",
            NODE,
            "--no-require-seed",
        ],
    );
    assert_eq!(code(&o), 1, "{}", both(&o));
    let out = text(&o.stdout);
    assert!(
        out.contains(
            "✗ 실패(rc=100): env DEBIAN_FRONTEND=noninteractive apt-get purge -y earlyoom"
        ),
        "{out}"
    );
    assert!(
        out.contains("✗ 패키지 잔존: earlyoom")
            && out.contains("kernel.softlockup_panic=1 (기대 0)"),
        "{out}"
    );
    assert!(out.contains("PURGE FAIL"), "{out}");
}

#[test]
fn a_stale_backup_with_a_failed_copy_never_regenerates_grub() {
    let f = fx("pstale");
    purgeable(&f);
    let bak = f.at("/boot/grub/grub.cfg.easy-vllm-purge-backup");
    write(&bak, "an older grub.cfg\n");
    std::fs::set_permissions(&bak, std::fs::Permissions::from_mode(0o444)).unwrap();
    std::fs::set_permissions(
        bak.parent().unwrap(),
        std::fs::Permissions::from_mode(0o555),
    )
    .unwrap();
    let o = f.run(
        PG,
        "purge",
        &["--apply", "--node-id", NODE, "--no-require-seed"],
    );
    assert_eq!(code(&o), 1, "{}", both(&o));
    assert!(
        text(&o.stdout).contains("백업 미확보") && text(&o.stdout).contains("GRUB 재생성 건너뜀"),
        "{}",
        both(&o)
    );
    assert!(
        !f.calls()
            .iter()
            .any(|c| c.starts_with("update-grub") || c.starts_with("grub-mkconfig")),
        "{:?}",
        f.calls()
    );
    assert_eq!(
        std::fs::read_to_string(&bak).unwrap(),
        "an older grub.cfg\n",
        "the stale backup is kept for a human restore"
    );
}

#[test]
fn a_symlink_at_the_grub_backup_destination_is_refused() {
    let f = fx("pbackup-link");
    purgeable(&f);
    let grub = f.at("/boot/grub/grub.cfg");
    std::fs::set_permissions(&grub, std::fs::Permissions::from_mode(0o640)).unwrap();
    let target = f._s.0.join("harmless");
    write(&target, "keep these bytes\n");
    std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o600)).unwrap();
    let bak = f.at("/boot/grub/grub.cfg.easy-vllm-purge-backup");
    std::os::unix::fs::symlink(&target, &bak).unwrap();

    let o = f.run(
        PG,
        "purge",
        &["--apply", "--node-id", NODE, "--no-require-seed"],
    );
    assert_eq!(
        std::fs::read_to_string(&target).unwrap(),
        "keep these bytes\n"
    );
    assert_eq!(
        std::fs::metadata(&target).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(std::fs::read_link(&bak).unwrap(), target);
    assert_eq!(code(&o), 1, "{}", both(&o));
    assert!(
        text(&o.stdout).contains("GRUB 재생성 건너뜀"),
        "{}",
        both(&o)
    );
    assert!(
        !f.calls()
            .iter()
            .any(|c| c.starts_with("update-grub") || c.starts_with("grub-mkconfig")),
        "{:?}",
        f.calls()
    );
}

#[test]
fn an_unreadable_grub_cfg_is_undecidable() {
    let f = fx("punread");
    purgeable(&f);
    std::fs::set_permissions(
        f.at("/boot/grub/grub.cfg"),
        std::fs::Permissions::from_mode(0o000),
    )
    .unwrap();
    if std::fs::read(f.at("/boot/grub/grub.cfg")).is_ok() {
        return; // running as root: mode 000 does not stop the read, nothing to observe
    }
    let o = f.run(
        PG,
        "purge",
        &["--apply", "--node-id", NODE, "--no-require-seed"],
    );
    assert_eq!(code(&o), 1, "{}", both(&o));
    assert!(
        text(&o.stdout).contains("crashkernel 잔재를 **판정할 수 없다**"),
        "{}",
        both(&o)
    );
    assert!(
        !text(&o.stdout).contains("✓ grub.cfg crashkernel 제거됨"),
        "{}",
        both(&o)
    );
}

/// A host with no bootloader plane (WSL2: empty `/boot`, no GRUB tools) has no grub.cfg to back up, regenerate or judge.
/// That is not applicable, not undecidable: the purge passes and says so, and never runs a GRUB tool.
#[test]
fn a_host_without_a_bootloader_purges_cleanly() {
    let f = fx("pnoboot");
    purgeable(&f);
    std::fs::remove_file(f.at("/boot/grub/grub.cfg")).unwrap();
    for tool in ["update-grub", "grub-mkconfig"] {
        std::fs::remove_file(f.bin.join(tool)).unwrap();
    }
    let o = f.run(
        PG,
        "purge",
        &["--apply", "--node-id", NODE, "--no-require-seed"],
    );
    assert_eq!(code(&o), 0, "{}", both(&o));
    let out = text(&o.stdout);
    assert!(
        out.contains("부트로더 평면 부재") && out.contains("PURGE PASS — 잔재 0"),
        "{out}"
    );
    assert!(!out.contains("판정할 수 없다"), "{out}");
    assert!(
        !f.calls()
            .iter()
            .any(|c| c.starts_with("update-grub") || c.starts_with("grub-mkconfig")),
        "{:?}",
        f.calls()
    );
    assert!(!f.at("/boot/grub/grub.cfg.easy-vllm-purge-backup").exists());
}

/// A grub.cfg that is missing while GRUB tools exist is still a bootloader host: the absence is not taken as N/A.
#[test]
fn a_missing_grub_cfg_with_grub_tools_is_not_waved_through() {
    let f = fx("pnocfg");
    purgeable(&f);
    std::fs::remove_file(f.at("/boot/grub/grub.cfg")).unwrap();
    let o = f.run(
        PG,
        "purge",
        &["--apply", "--node-id", NODE, "--no-require-seed"],
    );
    let out = text(&o.stdout);
    assert!(!out.contains("부트로더 평면 부재"), "{out}");
    assert_eq!(code(&o), 1, "{}", both(&o));
}

/// The run-time hang-timeout revert undoes only the value the L3 promotion set. Any other running value (WSL2's 0 =
/// detector off) was not ours, and the purge leaves it alone instead of switching the detector on.
#[test]
fn purge_reverts_only_the_promoted_hung_task_timeout() {
    let f = fx("ptimeout");
    purgeable(&f);
    f.answer("sysctl.-n.kernel.hung_task_timeout_secs", Some("0"), None);
    let o = f.run(
        PG,
        "purge",
        &["--apply", "--node-id", NODE, "--no-require-seed"],
    );
    assert_eq!(code(&o), 0, "{}", both(&o));
    assert!(
        !f.calls()
            .iter()
            .any(|c| c.starts_with("sysctl -w kernel.hung_task_timeout_secs")),
        "{:?}",
        f.calls()
    );
    assert!(
        text(&o.stdout)
            .contains("kernel.hung_task_timeout_secs=0 — 승격값(60) 아님, 건드리지 않음"),
        "{}",
        both(&o)
    );

    let g = fx("ptimeout60");
    purgeable(&g);
    g.answer("sysctl.-n.kernel.hung_task_timeout_secs", Some("60"), None);
    g.run(
        PG,
        "purge",
        &["--apply", "--node-id", NODE, "--no-require-seed"],
    );
    assert!(
        g.calls()
            .contains(&"sysctl -w kernel.hung_task_timeout_secs=120".to_string()),
        "{:?}",
        g.calls()
    );
}

#[test]
fn purge_ends_narrow_watchdogs_by_argv_anchor_and_spares_a_decoy() {
    let f = fx("pwd");
    purgeable(&f);
    let filter = format!("tn-purge-{}", std::process::id());
    let mut procs = watchdog_and_decoy(&f._s.0, &filter);
    stage_procs(&f, &procs);
    let (wd, decoy) = (procs.0[0].id(), procs.0[1].id());
    let o = f.run(
        PG,
        "purge",
        &["--apply", "--node-id", NODE, "--no-require-seed"],
    );
    let out = text(&o.stdout);
    assert!(out.contains(&format!("✓ PID {wd} 종료 확인")), "{out}");
    assert!(
        !out.contains(&format!("kill {decoy} ")),
        "the decoy only names the script: {out}"
    );
    assert!(
        matches!(procs.0[0].try_wait(), Ok(Some(_))),
        "the watchdog fixture still runs"
    );
    assert!(
        matches!(procs.0[1].try_wait(), Ok(None)),
        "the decoy was killed"
    );
}

// ── plan_26120817 D6'/D6''': the node values come from the manifest; the VRAM watchdog only on discrete ─────────────

#[test]
fn host_safety_needs_the_manifest_and_refuses_before_any_change() {
    let f = fx("hs-manifest");
    f.put("/sys/class/watchdog/watchdog0/state", "inactive\n");
    let before = f.tree();
    // no --manifest: an argument error
    let o = f.run(HS, "host-safety", &["--apply"]);
    assert_eq!(code(&o), 2, "{}", both(&o));
    assert!(text(&o.stderr).contains("--manifest"), "{}", both(&o));
    // a floor left __REQUIRED__, a discrete node without its VRAM margin, an unknown memory model: refused, nothing changed
    for (name, body) in [
        ("required-floor", "gpu_memory_model: unified\nhost_safety:\n  mem_floor_mib: __REQUIRED__\n  mem_floor_source: \"underivable(x)\"\n"),
        ("discrete-no-margin", "gpu_memory_model: discrete\nhost_safety:\n  mem_floor_mib: 8192\n  mem_floor_source: \"fixture\"\n  vram_margin_mib: __REQUIRED__\n  vram_margin_source: \"underivable(x)\"\n"),
        ("unknown-model", "gpu_memory_model: unknown\nhost_safety:\n  mem_floor_mib: 8192\n  mem_floor_source: \"fixture\"\n"),
    ] {
        let p = f._s.0.join(format!("{name}.yaml"));
        write(&p, body);
        let o = f.run(HS, "host-safety", &["--apply", "--manifest", p.to_str().unwrap()]);
        assert_eq!(code(&o), 1, "{name}: {}", both(&o));
        assert!(text(&o.stderr).contains("설치 거부"), "{name}: {}", both(&o));
        assert_eq!(f.tree(), before, "{name}: the staging root changed");
        assert_eq!(f.calls(), Vec::<String>::new(), "{name}: programs ran");
    }
}

#[test]
fn a_discrete_node_gets_the_vram_watchdog_copy() {
    let f = fx("hs-discrete");
    f.put("/sys/class/watchdog/watchdog0/state", "inactive\n");
    let p = f._s.0.join("discrete.yaml");
    write(
        &p,
        "gpu_memory_model: discrete\nhost_safety:\n  mem_floor_mib: 8192\n  mem_floor_source: \"fixture\"\n  vram_margin_mib: 1024\n  vram_margin_source: \"fixture\"\n",
    );
    let o = f.run(
        HS,
        "host-safety",
        &[
            "--apply",
            "--no-watchdog",
            "--manifest",
            p.to_str().unwrap(),
        ],
    );
    assert_eq!(code(&o), 0, "{}", both(&o));
    let unit =
        std::fs::read_to_string(f.at("/etc/systemd/system/easy-vllm-memwatch.service")).unwrap();
    assert!(
        unit.lines()
            .any(|l| l == "ExecStart=/usr/local/sbin/easy-vllm-memwatch @vllm 8192 1"),
        "{unit}"
    );
    assert_eq!(
        std::fs::read(f.at("/usr/local/sbin/easy-vllm-vramwatch")).unwrap(),
        std::fs::read(env!("CARGO_BIN_EXE_blackbox_watchdog")).unwrap()
    );
    let out = text(&o.stdout);
    assert!(out.contains("라이브 미검증(픽스처 합격만)"), "{out}");
    // no resident unit for it: its budget is the serving's applied one, known per serve
    assert!(
        !f.calls().iter().any(|c| c.contains("vramwatch")),
        "{:?}",
        f.calls()
    );
}

#[test]
fn l1_does_not_require_disabling_kdump() {
    let f = fx("l1-kdump");
    healthy(&f);
    f.put("/sys/kernel/kexec_crash_size", "536870912\n");
    let o = f.run(NB, "install", &["--apply", "--level", "L1", "--node-id", NODE, "--now", NOW]);
    assert_eq!(code(&o), 0, "{}", both(&o));
    assert!(text(&o.stdout).contains("INSTALL PASS (L1)"), "{}", both(&o));
    assert!(!f.calls().iter().any(|c| c.contains("kdump-config") || c.contains("disable --now kdump")));
}
