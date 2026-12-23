use super::*;
use std::io::{PipeReader, PipeWriter};
use std::os::unix::fs::{FileExt, PermissionsExt};
use std::os::unix::process::CommandExt;
use std::sync::atomic::{AtomicU32, Ordering};

const UNIT: &str = "evs-native-fixture.service";
const GROUP: &str = "app.slice/evs-native-fixture.service";
const PID: u32 = 4242;
/// A fixture node floor (manifest host_safety.mem_floor_mib is passed in; no GB10 value is assumed).
const FLOOR: u64 = 9216;
const HIGH_RAM: u64 = 32_768;
const SHOW: &str = concat!(
    "ActiveState=active\nMainPID=4242\nControlGroup=/app.slice/evs-native-fixture.service\n",
    "KillMode=control-group\nDelegate=no\nSendSIGKILL=yes\nFinalKillSignal=9\n",
    "WatchdogUSec=6s\nNotifyAccess=main\nOOMPolicy=stop\nExitType=main\nRestart=no\n",
    "TimeoutStopUSec=5s\nNoNewPrivileges=yes\nWatchdogSignal=9\nType=notify\n",
);
const RUNNER: &str = r#"#!/bin/sh
set -eu
f=$XDG_RUNTIME_DIR
printf '%s\n' "$@" > "$f/runner.argv"
printf 'GUARD 4242\n'
/usr/bin/dd bs=1 count=1 status=none > "$f/received"
if [ -s "$f/received" ]; then
    case "$(cat "$f/mode")" in
        wait) /bin/cat >/dev/null ;;
        delayed) printf 'EXIT OK\n'; exit 0 ;;
        undecidable) printf 'populated ?\n' > "$f/events"; exit 0 ;;
        abrupt) printf 'populated 0\n' > "$f/events"; exit 19 ;;
        ok) printf 'EXIT OK\n' ;;
    esac
fi
printf 'populated 0\n' > "$f/events"
"#;
const MANAGER_SHOW: &str = r#"#!/bin/sh
set -eu
printf '%s\n' "$@" > "$XDG_RUNTIME_DIR/show.argv"
exec /bin/cat "$XDG_RUNTIME_DIR/properties"
"#;
static RUN: AtomicU32 = AtomicU32::new(0);

struct Fixture {
    root: PathBuf,
    proc: PathBuf,
    cgroup: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let unique = RUN.fetch_add(1, Ordering::Relaxed);
        let root = env::temp_dir().join(format!("native-scope-check-{}-{unique}", process::id()));
        fs::create_dir(&root).unwrap();
        let proc = root.join("proc");
        let cgroup = root.join("cg");
        fs::create_dir_all(proc.join(PID.to_string())).unwrap();
        fs::create_dir_all(cgroup.join(GROUP)).unwrap();
        let f = Self { root, proc, cgroup };
        f.write("proc/4242/oom_score_adj", "800\n");
        f.write("proc/4242/cgroup", &format!("0::/{GROUP}\n"));
        f.write(
            "cg/app.slice/evs-native-fixture.service/cgroup.type",
            "domain\n",
        );
        f.write(
            "cg/app.slice/evs-native-fixture.service/cgroup.procs",
            "4242\n",
        );
        f.events("populated 1\nfrozen 0\n");
        fs::hard_link(
            f.cgroup.join(GROUP).join("cgroup.events"),
            f.root.join("events"),
        )
        .unwrap();
        f.ram(HIGH_RAM);
        f.write("properties", SHOW);
        f.write("mode", "ok");
        for (name, text) in [("runner", RUNNER), ("show", MANAGER_SHOW)] {
            f.write(name, text);
            fs::set_permissions(f.root.join(name), fs::Permissions::from_mode(0o700)).unwrap();
        }
        f
    }

    fn scope_report(&self, prefix: &str) -> String {
        let metadata = fs::metadata(self.root.join("events")).unwrap();
        format!("{prefix} /{GROUP} {} {}", metadata.dev(), metadata.ino())
    }

    fn kernel(&self) -> Kernel<'_> {
        Kernel {
            proc: &self.proc,
            cgroup: &self.cgroup,
        }
    }

    fn write(&self, name: &str, text: &str) {
        fs::write(self.root.join(name), text).unwrap();
    }

    fn ram(&self, mib: u64) {
        self.write(
            "proc/meminfo",
            &format!("MemTotal: 67108864 kB\nMemAvailable: {} kB\n", mib * 1024),
        );
    }

    fn events(&self, content: &str) {
        fs::write(self.cgroup.join(GROUP).join("cgroup.events"), content).unwrap();
    }

    fn clear_population(&self) {
        // The supervisor holds the original inode and may read it concurrently.
        // Change only the value so both the old and the new snapshot are valid.
        fs::OpenOptions::new()
            .write(true)
            .open(self.root.join("events"))
            .unwrap()
            .write_all_at(b"0", b"populated ".len() as u64)
            .unwrap();
    }

    fn request(&self, program: &str, args: &[&OsStr]) -> Request {
        let mut frame = vec![0; 4];
        append(&mut frame, self.root.as_os_str());
        frame.extend_from_slice(b"LC_ALL=C\0\0");
        append(&mut frame, OsStr::new(program));
        for arg in args {
            append(&mut frame, arg);
        }
        let size = (frame.len() - 4) as u32;
        frame[..4].copy_from_slice(&size.to_le_bytes());
        Request {
            ram_mib: 20_000,
            floor_mib: FLOOR,
            frame,
            serving: None,
        }
    }

    fn supervise(&self, input: &mut PipeReader, output: &mut impl Write) -> io::Result<()> {
        let request = self.request("/bin/true", &[]);
        let manager = Manager {
            pid: 3131,
            runtime: self.root.clone(),
        };
        let runner = manager.runner(
            &self.root.join("runner"),
            Path::new("/trusted/bin/native_vllm_scope"),
            UNIT,
            request.ram_mib,
            request.floor_mib,
        );
        let show = || manager.show(&self.root.join("show"), UNIT);
        supervise(runner, show, &self.kernel(), UNIT, &request, input, output)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.root).expect("remove only this fixture");
    }
}

fn observe(input: &mut PipeReader) -> String {
    line_before(input, Deadline::after(Duration::from_secs(4))).unwrap()
}

fn lease() -> (PipeReader, PipeWriter) {
    io::pipe().unwrap()
}

fn guard_command(f: &Fixture, control: &mut PipeReader, report: &mut PipeWriter) -> io::Result<()> {
    guard_loop(
        &f.kernel(),
        Guard {
            unit: UNIT,
            pid: PID,
            ram_mib: 20_000,
            floor_mib: FLOOR,
            report_payload: false,
        },
        control,
        report,
        |message| {
            use std::fs::OpenOptions;
            let mut notifications = OpenOptions::new()
                .create(true)
                .append(true)
                .open(f.root.join("notifications"))?;
            notifications.write_all(message)?;
            notifications.write_all(b"\n")
        },
    )
}

fn with_sentinel(action: impl FnOnce()) {
    let mut foreign = Command::new("/bin/sleep")
        .arg("15")
        .process_group(0)
        .spawn()
        .unwrap();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(action));
    let alive = foreign.try_wait().unwrap().is_none();
    if alive {
        foreign.kill().unwrap();
        foreign.wait().unwrap();
    }
    assert!(alive, "unrelated POSIX process group did not survive");
    if let Err(error) = result {
        std::panic::resume_unwind(error);
    }
}

#[test]
fn manager_command_release_and_clean() {
    with_sentinel(|| {
        let f = Fixture::new();
        let (mut input, mut release) = lease();
        let (mut observations, mut report) = lease();
        thread::scope(|scope| {
            let owner = scope.spawn(|| f.supervise(&mut input, &mut report));
            assert_eq!(
                observe(&mut observations),
                format!("{} 800 {HIGH_RAM}", f.scope_report(&format!("ARMED {PID}")))
            );
            assert!(
                !f.root.join("received").exists()
                    || fs::metadata(f.root.join("received")).unwrap().len() == 0
            );
            release.write_all(b"G").unwrap();
            assert_eq!(observe(&mut observations), f.scope_report("CLEAN"));
            owner.join().unwrap().unwrap();
        });
        let expected = [
            "--user",
            "--wait",
            "--pipe",
            "--quiet",
            "--collect",
            "--no-ask-password",
            "--expand-environment=no",
            "--service-type=notify",
            "--property=ExitType=main",
            "--property=Restart=no",
            "--property=Delegate=no",
            "--property=KillMode=control-group",
            "--property=SendSIGKILL=yes",
            "--property=FinalKillSignal=SIGKILL",
            "--property=OOMPolicy=stop",
            "--property=NoNewPrivileges=yes",
            "--property=NotifyAccess=main",
            "--property=WatchdogSignal=SIGKILL",
            "--unit=evs-native-fixture.service",
            "--property=OOMScoreAdjust=800",
            "--property=TimeoutStartSec=30s",
            "--property=TimeoutStopSec=5s",
            "--property=WatchdogSec=6s",
            "--",
            "/trusted/bin/native_vllm_scope",
            "--guard",
            UNIT,
            "3131",
            "20000",
            "9216",
        ];
        assert_eq!(
            fs::read_to_string(f.root.join("runner.argv")).unwrap(),
            format!("{}\n", expected.join("\n"))
        );
        let show = fs::read_to_string(f.root.join("show.argv")).unwrap();
        assert!(show.starts_with("--user\n--no-pager\nshow\n--property="));
        assert!(show.ends_with(&format!("\n--\n{UNIT}\n")));
        assert_eq!(fs::metadata(f.root.join("received")).unwrap().len(), 1);
    });
}

#[test]
fn early_ram_refusal_creates_no_manager_command() {
    let f = Fixture::new();
    f.ram(19_999);
    let (mut input, _release) = lease();
    let mut report = Vec::new();
    assert!(f
        .supervise(&mut input, &mut report)
        .unwrap_err()
        .to_string()
        .contains("below required"));
    assert!(report.is_empty());
    for artifact in ["runner.argv", "show.argv", "received"] {
        assert!(!f.root.join(artifact).exists(), "{artifact}");
    }
}

#[test]
fn unsafe_targets_never_receive_payload() {
    with_sentinel(|| {
        for (file, content, message) in [
            ("proc/4242/oom_score_adj", "799\n", "oom_score_adj"),
            ("proc/4242/cgroup", "0::/foreign.service\n", "dedicated"),
            (
                "proc/4242/cgroup",
                "0::/../evs-native-fixture.service\n",
                "unified",
            ),
            (
                "proc/4242/cgroup",
                "9:memory:/old\n0::/app.slice/evs-native-fixture.service\n",
                "unified",
            ),
            (
                "cg/app.slice/evs-native-fixture.service/cgroup.procs",
                "4242\n92\n",
                "unexpected processes",
            ),
            (
                "cg/app.slice/evs-native-fixture.service/cgroup.type",
                "threaded\n",
                "not a domain",
            ),
            (
                "properties",
                &SHOW.replace("KillMode=control-group", "KillMode=process"),
                "KillMode",
            ),
            (
                "properties",
                &SHOW.replace("WatchdogUSec=6s", "WatchdogUSec=0"),
                "WatchdogUSec",
            ),
            (
                "properties",
                &SHOW.replace("MainPID=4242", "MainPID=4243"),
                "MainPID",
            ),
            (
                "properties",
                &SHOW.replace("ControlGroup=/app.slice", "ControlGroup=/foreign"),
                "ControlGroup",
            ),
            (
                "properties",
                &SHOW.replace("SendSIGKILL=yes", "SendSIGKILL=no"),
                "SendSIGKILL",
            ),
            ("properties", &format!("{SHOW}Delegate=no\n"), "Delegate"),
        ] {
            let f = Fixture::new();
            f.write(file, content);
            let (mut input, mut release) = lease();
            release.write_all(b"G").unwrap();
            let mut report = Vec::new();
            let error = f.supervise(&mut input, &mut report).unwrap_err();
            assert!(error.to_string().contains(message), "{file}: {error}");
            assert!(!report.starts_with(b"ARMED"), "{file}");
            assert_eq!(
                fs::metadata(f.root.join("received")).unwrap().len(),
                0,
                "{file}"
            );
        }
    });
}

#[test]
fn second_ram_gate_refuses_after_armed() {
    let f = Fixture::new();
    let (mut input, mut release) = lease();
    let (mut observations, mut report) = lease();
    thread::scope(|scope| {
        let owner = scope.spawn(|| f.supervise(&mut input, &mut report));
        assert!(observe(&mut observations).starts_with("ARMED "));
        f.ram(19_999);
        release.write_all(b"G").unwrap();
        assert_eq!(observe(&mut observations), f.scope_report("CLEAN"));
        assert!(owner
            .join()
            .unwrap()
            .unwrap_err()
            .to_string()
            .contains("below required"));
    });
    assert_eq!(fs::metadata(f.root.join("received")).unwrap().len(), 0);
}

#[test]
fn cancellation_before_and_after_release() {
    with_sentinel(|| {
        for should_release in [false, true] {
            let f = Fixture::new();
            f.write("mode", "wait");
            let (mut input, mut release) = lease();
            let (mut observations, mut report) = lease();
            thread::scope(|scope| {
                let owner = scope.spawn(|| f.supervise(&mut input, &mut report));
                assert!(observe(&mut observations).starts_with("ARMED "));
                if should_release {
                    release.write_all(b"G").unwrap();
                    let deadline = Deadline::after(Duration::from_secs(3));
                    while fs::metadata(f.root.join("received")).map_or(true, |m| m.len() == 0) {
                        assert!(deadline.pending());
                        thread::sleep(CHECK);
                    }
                }
                drop(release);
                assert_eq!(observe(&mut observations), f.scope_report("CLEAN"));
                assert!(owner.join().unwrap().is_err());
            });
            assert_eq!(
                fs::metadata(f.root.join("received")).unwrap().len(),
                u64::from(should_release)
            );
        }
    });
}

#[test]
fn terminated_leader_requires_scope_population_result() {
    with_sentinel(|| {
        let f = Fixture::new();
        f.write("mode", "delayed");
        let (mut input, mut release) = lease();
        let (mut observations, mut report) = lease();
        thread::scope(|scope| {
            let owner = scope.spawn(|| f.supervise(&mut input, &mut report));
            assert!(observe(&mut observations).starts_with("ARMED "));
            release.write_all(b"G").unwrap();
            assert!(!input_ready(&observations, Duration::from_millis(250)).unwrap());
            f.clear_population();
            assert_eq!(observe(&mut observations), f.scope_report("CLEAN"));
            owner.join().unwrap().unwrap();
        });
        for mode in ["abrupt", "undecidable"] {
            let diverging = Fixture::new();
            diverging.write("mode", mode);
            let (mut input, mut release) = lease();
            release.write_all(b"G").unwrap();
            let mut report = Vec::new();
            assert!(diverging.supervise(&mut input, &mut report).is_err());
            assert_eq!(
                String::from_utf8(report).unwrap().contains("CLEAN "),
                mode == "abrupt"
            );
        }
    });
}

#[test]
fn guard_arms_before_payload_and_transports_workdir_args() {
    let f = Fixture::new();
    let (mut control, mut writer) = lease();
    let (mut observations, mut report) = lease();
    let script = OsStr::new("printf '%s:%s:%s' \"$PWD\" \"$LC_ALL\" \"$1\" > payload");
    let request = f.request(
        "/bin/sh",
        &[
            OsStr::new("-c"),
            script,
            OsStr::new("fixture"),
            OsStr::new("arg $literal"),
        ],
    );
    thread::scope(|scope| {
        let guard = scope.spawn(|| guard_command(&f, &mut control, &mut report));
        assert_eq!(observe(&mut observations), format!("GUARD {PID}"));
        assert_eq!(
            fs::read_to_string(f.root.join("notifications")).unwrap(),
            "READY=1\nWATCHDOG=1\n"
        );
        assert!(!f.root.join("payload").exists());
        writer.write_all(&request.frame).unwrap();
        assert_eq!(observe(&mut observations), "EXIT OK");
        guard.join().unwrap().unwrap();
        assert_eq!(
            fs::read_to_string(f.root.join("payload")).unwrap(),
            format!("{}:C:arg $literal", f.root.display())
        );
    });
}

#[test]
fn guard_rejects_unverified_protection_and_failed_notify() {
    let f = Fixture::new();
    let (mut control, _writer) = lease();
    let mut report = Vec::new();
    assert_eq!(
        guard_loop(
            &f.kernel(),
            Guard {
                unit: UNIT,
                pid: PID,
                ram_mib: 20_000,
                floor_mib: FLOOR,
                report_payload: false
            },
            &mut control,
            &mut report,
            |_| Err(invalid("notify refused"))
        )
        .unwrap_err()
        .to_string(),
        "notify refused"
    );
    f.write("proc/4242/oom_score_adj", "0\n");
    assert!(guard_loop(
        &f.kernel(),
        Guard {
            unit: UNIT,
            pid: PID,
            ram_mib: 20_000,
            floor_mib: FLOOR,
            report_payload: false
        },
        &mut control,
        &mut report,
        |_| panic!("would announce readiness")
    )
    .unwrap_err()
    .to_string()
    .contains("oom_score_adj"));
    assert!(report.is_empty());
    assert!(!f.root.join("payload").exists());
}

#[test]
fn watchdog_pressure_stops_guard_for_manager_cleanup() {
    with_sentinel(|| {
        let f = Fixture::new();
        let script = format!("set -eu\npid_dir=proc/$$\nmkdir \"$pid_dir\"\nprintf '800\\n' > \"$pid_dir/oom_score_adj\"\nprintf '0::/{GROUP}\\n' > \"$pid_dir/cgroup\"\nprintf '%s' \"$\" > payload\nexec /bin/sleep 5");
        let request = f.request("/bin/sh", &[OsStr::new("-c"), OsStr::new(&script)]);
        let (mut control, mut writer) = lease();
        let (mut observations, mut report) = lease();
        thread::scope(|scope| {
            let guard = scope.spawn(|| guard_command(&f, &mut control, &mut report));
            assert_eq!(observe(&mut observations), format!("GUARD {PID}"));
            writer.write_all(&request.frame).unwrap();
            let deadline = Deadline::after(Duration::from_secs(3));
            while !f.root.join("payload").exists() {
                assert!(deadline.pending());
                thread::sleep(CHECK);
            }
            f.ram(FLOOR - 1);
            let error = guard.join().unwrap().unwrap_err();
            let pid = fs::read_to_string(f.root.join("payload")).unwrap();
            assert!(
                !Path::new(PROC).join(pid).exists(),
                "guard did not reap its payload leader"
            );
            assert!(error.to_string().contains("below required"), "{error}");
            assert_eq!(
                fs::read_to_string(f.root.join("notifications")).unwrap(),
                "READY=1\nWATCHDOG=1\nWATCHDOG=1\n"
            );
        });
    });
}

#[test]
fn replaced_scope_and_invalid_release_leave_payload_untouched() {
    for replaced_scope in [false, true] {
        let f = Fixture::new();
        let (mut input, mut release) = lease();
        let (mut observations, mut report) = lease();
        thread::scope(|scope| {
            let owner = scope.spawn(|| f.supervise(&mut input, &mut report));
            assert!(observe(&mut observations).starts_with("ARMED "));
            let (release_byte, expected) = if replaced_scope {
                fs::remove_file(f.cgroup.join(GROUP).join("cgroup.events")).unwrap();
                f.events("populated 1\n");
                (b"G", "service cgroup was replaced")
            } else {
                (b"X", "invalid producer release")
            };
            release.write_all(release_byte).unwrap();
            assert_eq!(observe(&mut observations), f.scope_report("CLEAN"));
            assert!(owner
                .join()
                .unwrap()
                .unwrap_err()
                .to_string()
                .contains(expected));
        });
        assert_eq!(fs::metadata(f.root.join("received")).unwrap().len(), 0);
    }
}

#[test]
fn capability_observation_refuses_before_dispatch() {
    let fixture = Fixture::new();
    fixture.write("proc/meminfo", "MemAvailable: 1 kB\n");
    let refused = check_capability(&fixture.kernel(), 20_000, FLOOR, || {
        panic!("manager probe after RAM refusal")
    });
    assert!(matches!(refused, Err(error) if error.to_string().contains("below required")));
    fixture.write("proc/meminfo", "MemAvailable: 33554432 kB\n");
    let unknown = check_capability(&fixture.kernel(), 20_000, FLOOR, || {
        Err(invalid("no verified user manager"))
    });
    assert!(matches!(unknown, Err(error) if error.to_string() == "no verified user manager"));
    assert!(!fixture.root.join("calls").exists());
    assert!(!fixture.root.join("payload").exists());
}
