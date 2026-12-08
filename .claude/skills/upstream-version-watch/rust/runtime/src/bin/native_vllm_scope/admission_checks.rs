use super::*;
use std::os::unix::fs::{symlink, PermissionsExt};

const HEADER: &str = "sl local_address rem_address st tx_queue tr retrnsmt uid timeout inode";
const LISTEN: &str = "0: 0100007F:1F90 00000000:0000 0A 0:0 00:0 0 1000 0 913";
const UNIT: &str = "evs-native-fixture.service";
const GROUP: &str = "/app.slice/evs-native-fixture.service";
const MANAGER: u32 = 966;
const GUARD: u32 = 967;
const PAYLOAD: u32 = 968;
const SOURCE: &str = "fixture:source";
const MODEL: &str = "fixture-model";
const NOW_US: u64 = 20_000_000;
/// A fixture node floor (not the GB10 value: the scope reads whatever the manifest says).
const FLOOR: u64 = 9216;

struct Fixture {
    root: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "native-admission-fixture-{}",
            fs::read_to_string("/proc/sys/kernel/random/uuid")
                .unwrap()
                .trim()
        ));
        fs::create_dir(&root).unwrap();
        Self { root }
    }

    fn write(&self, path: &str, data: impl AsRef<[u8]>) {
        let path = self.root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, data).unwrap();
    }

    fn run(&self) -> Run {
        self.write("campaigns/ACTIVE", "campaign\n");
        Run {
            repo: self.root.clone(),
            campaign: "campaign".into(),
            cell: "cell".into(),
            id: "run".into(),
            floor_mib: FLOOR,
        }
    }

    fn process(&self, pid: u32, parent: u32, starttime: u64) {
        let unused_fields = ["0"; 16].join(" ");
        self.write(
            &format!("proc/{pid}/stat"),
            format!("{pid} (fixture with ) name) S {parent} {pid} {unused_fields} {starttime}\n"),
        );
        self.write(&format!("proc/{pid}/oom_score_adj"), "800\n");
        self.write(&format!("proc/{pid}/cgroup"), format!("0::{GROUP}\n"));
    }

    fn scope(&self) -> Value {
        self.process(GUARD, MANAGER, 45);
        self.process(PAYLOAD, GUARD, 46);
        self.write("proc/meminfo", "MemAvailable: 33554432 kB\n");
        self.write(&format!("sys{GROUP}/cgroup.type"), "domain\n");
        self.write(
            &format!("sys{GROUP}/cgroup.events"),
            "populated 1\nfrozen 0\n",
        );
        let events = path_identity(&self.root.join(format!("sys{GROUP}/cgroup.events"))).unwrap();
        self.write(
            &format!("proc/{PAYLOAD}/net/tcp"),
            format!("{HEADER}\n{LISTEN}\n"),
        );
        self.write(&format!("proc/{PAYLOAD}/net/tcp6"), format!("{HEADER}\n"));
        let fd = self.root.join(format!("proc/{PAYLOAD}/fd"));
        fs::create_dir_all(&fd).unwrap();
        symlink("socket:[913]", fd.join("7")).unwrap();
        json!({
            "port": 8080, "model": MODEL, "guard_pid": GUARD, "guard_starttime": "45", "group": GROUP,
            "events_device": events.0, "events_inode": events.1,
            "process": {"pid": PAYLOAD, "pgid": PAYLOAD, "starttime": "46"},
        })
    }

    fn budget(&self, label: &str, floor: u64, expires: u64) {
        self.write(
            "docs/logs/node/serve_budget.env",
            format!("floor_mib={floor}\nexpires_epoch={expires}\nlabel={label}\n"),
        );
    }

    fn session(&self, stopped: Value) {
        self.write(
            "docs/logs/node/sessions/run.json",
            json!({
                "session_id": "run", "topology": "single", "config_file": "cell",
                "started_epoch": 5, "stopped_epoch": stopped, "stopped_utc": null,
                "image": SOURCE, "model": MODEL,
            })
            .to_string(),
        );
    }

    fn inspect(&self, record: &Value, observation: String) -> io::Result<Endpoint> {
        let proc = self.root.join("proc");
        let cgroup = self.root.join("sys");
        let kernel = Kernel {
            proc: &proc,
            cgroup: &cgroup,
        };
        let (leader, watchdog_ping) = verify_membership(&kernel, MANAGER, record, FLOOR, |unit| {
            assert_eq!(unit, UNIT);
            Ok(observation)
        })?;
        Ok(Endpoint {
            port: 8080,
            inode: listener(&proc, leader, 8080)?,
            watchdog_ping,
        })
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.root).unwrap();
    }
}

fn manager(ping: u64) -> String {
    format!(
        "ActiveState=active\nMainPID={GUARD}\nControlGroup={GROUP}\nKillMode=control-group\n\
        Delegate=no\nSendSIGKILL=yes\nFinalKillSignal=SIGKILL\nWatchdogUSec=6s\nWatchdogSignal=9\n\
        NotifyAccess=main\nOOMPolicy=stop\nExitType=main\nType=notify\nRestart=no\nTimeoutStopUSec=5s\n\
        NoNewPrivileges=yes\nWatchdogTimestampMonotonic={ping}\n"
    )
}

fn ready(url: &str, body: Option<&Value>, _: u64) -> io::Result<(u16, String)> {
    match (url, body) {
        ("http://127.0.0.1:8080/health", None) => Ok((200, String::new())),
        ("http://127.0.0.1:8080/v1/chat/completions", Some(request)) => {
            assert_eq!(request["model"], MODEL);
            Ok((
                200,
                json!({"choices":[{"message":{"content":"4"}}]}).to_string(),
            ))
        }
        other => panic!("unexpected fixture HTTP request {other:?}"),
    }
}

#[test]
fn fresh_witness_uses_owned_process_and_kernel_and_manager_observations_twice() {
    let fixture = Fixture::new();
    let record = fixture.scope();
    let reads = std::cell::Cell::new(0);
    let proof = verify_with(
        FLOOR,
        || {
            reads.set(reads.get() + 1);
            Ok((999, record.clone()))
        },
        |_, report| fixture.inspect(report, manager(NOW_US + reads.get())),
        ready,
    )
    .unwrap();
    assert_eq!(reads.get(), 2);
    assert_eq!(proof["kind"], "native_serve_admission");
    assert_eq!(proof["process"], record["process"]);
    assert_eq!(proof["protection"]["c1_active"], true);
    assert_eq!(
        proof["protection"]["host_mem_available_floor_mib"],
        FLOOR
    );
    assert_eq!(proof["health"]["http_status"], 200);
    assert_eq!(proof["inference"]["ok"], true);
}

#[test]
fn unknown_or_ineffective_protection_and_switched_listener_never_yield_proof() {
    let fixture = Fixture::new();
    let mut record = fixture.scope();
    record["protection"] = json!({"c1_active": true});
    for properties in [
        manager(0),
        manager(NOW_US).replace("WatchdogTimestampMonotonic=", "WrongKey="),
        manager(NOW_US - 1).replace("Delegate=no", "Delegate=yes"),
    ] {
        assert!(verify_with(
            FLOOR,
            || Ok((999, record.clone())),
            |_, report| fixture.inspect(report, properties.clone()),
            |_, _, _| panic!("probe must wait for live protection")
        )
        .is_err());
    }
    let inspection = std::cell::Cell::new(0);
    let result = verify_with(
        FLOOR,
        || Ok((999, record.clone())),
        |_, report| {
            let mut endpoint = fixture.inspect(report, manager(NOW_US - 1))?;
            inspection.set(inspection.get() + 1);
            endpoint.inode += u64::from(inspection.get() == 2);
            Ok(endpoint)
        },
        ready,
    );
    assert!(result
        .unwrap_err()
        .to_string()
        .contains("changed during readiness"));
    fixture.write(&format!("proc/{PAYLOAD}/oom_score_adj"), "0\n");
    assert!(fixture.inspect(&record, manager(NOW_US - 1)).is_err());
}

#[test]
fn ownership_checks_reject_reused_payload_and_foreign_socket_inode() {
    let fixture = Fixture::new();
    let record = fixture.scope();
    fixture.process(PAYLOAD, GUARD, 47);
    assert!(fixture
        .inspect(&record, manager(NOW_US - 1))
        .unwrap_err()
        .to_string()
        .contains("payload identity"));
    fixture.process(PAYLOAD, GUARD, 46);
    fixture.write(
        &format!("proc/{PAYLOAD}/net/tcp"),
        format!("{HEADER}\n{}\n", LISTEN.replace("913", "914")),
    );
    assert!(fixture
        .inspect(&record, manager(NOW_US - 1))
        .unwrap_err()
        .to_string()
        .contains("outside the exact Native payload"));
    let dual = format!("{HEADER}\n{LISTEN}\n{LISTEN}\n");
    assert!(tcp_listener(&dual, HEADER, 8080).is_err());
    assert!(tcp_listener(
        &format!("{HEADER}\n{}\n", LISTEN.replace("0100007F", "00000000")),
        HEADER,
        8080
    )
    .is_err());
}

#[test]
fn real_local_proc_identity_refuses_changed_parent() {
    let mut child = Command::new("/usr/bin/sleep").arg("20").spawn().unwrap();
    let pid = child.id();
    let parent = process::id();
    let observed = observed_payload(Path::new(PROC), pid, parent);
    let wrong = observed_payload(Path::new(PROC), pid, parent + 1);
    reap_owned(&mut child).unwrap();
    assert_eq!(observed.unwrap()["pid"], pid);
    assert!(wrong.is_err());
    assert!(observed_payload(Path::new(PROC), pid, parent).is_err());
}

#[test]
fn stale_budget_or_other_owner_or_closed_session_refuses() {
    let fixture = Fixture::new();
    let run = fixture.run();
    fixture.session(Value::Null);
    let check = || budget_and_session(&run, "node", MODEL, SOURCE, 10);
    fixture.budget("run", FLOOR + 1, 11);
    check().unwrap();
    fixture.budget("other", FLOOR + 1, 11);
    assert!(check().is_err());
    fixture.budget("run", FLOOR + 1, 10);
    assert!(check().is_err());
    fixture.budget("run", FLOOR, 11);
    assert!(check().is_err());
    fixture.budget("run", FLOOR + 1, 11);
    fixture.session(json!(9));
    assert!(check().is_err());
}

#[test]
fn stage_receipt_has_to_match_accepted_vllm_and_current_source() {
    let fixture = Fixture::new();
    let run = fixture.run();
    fixture.write("prep/venv/bin/vllm", b"fixture path, never executed\n");
    let client = fixture.root.join("prep/venv/bin/vllm");
    let venv = fixture.root.join("prep/venv");
    for path in [fixture.root.join("prep"), venv.clone(), venv.join("bin")] {
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
    }
    let receipt = fixture.root.join("prep/wheelhouse-verify.json");
    let mut report = json!({
        "schema_version": 1, "kind": "native_wheelhouse_verify", "venv": venv,
        "verdict": "PASS", "diagnostic_only": false,
        "gates": {"installed_set":{"result":"PASS"}, "ldd":{"result":"PASS"}, "import_cuda":{"result":"PASS"}},
        "accept": {"image_tag": SOURCE, "image_id": "fixture-id", "image_node": "main"},
    });
    fixture.write("prep/wheelhouse-verify.json", report.to_string());
    fs::set_permissions(&receipt, fs::Permissions::from_mode(0o600)).unwrap();
    fixture.write(
        WHEEL_ACCEPT_REL,
        json!({"images": [{"node":"main","tag":SOURCE,"id":"fixture-id"}]}).to_string(),
    );
    preparation(&run, &client, SOURCE).unwrap();
    assert!(preparation(&run, &client, "unrelated").is_err());
    report["gates"]["import_cuda"]["result"] = json!("FAIL");
    fixture.write("prep/wheelhouse-verify.json", report.to_string());
    assert!(preparation(&run, &client, SOURCE).is_err());
}

#[test]
fn run_floor_is_the_manifest_value_and_fails_closed_without_it() {
    let fixture = Fixture::new();
    assert!(manifest_floor_mib(&fixture.root).is_err(), "absent manifest must refuse");
    fixture.write(
        MANIFEST,
        "host_safety:\n  mem_floor_mib: __REQUIRED__\n  mem_floor_source: \"underivable(fixture)\"\n",
    );
    assert!(manifest_floor_mib(&fixture.root).is_err(), "__REQUIRED__ must refuse");
    fixture.write(
        MANIFEST,
        &format!("host_safety:\n  mem_floor_mib: {FLOOR}\n  mem_floor_source: \"fixture\"\n"),
    );
    assert_eq!(manifest_floor_mib(&fixture.root).unwrap(), FLOOR);
}
