//! The scan-node command line through the native executable, over the frozen P3 rows and fake commands.

use agent_runtime_support::pyjson::loads_text;
use agent_runtime_support::text::CodePointString as PyStr;
use agent_runtime_support::pyvalue::PyValue;
use role_contract::scan_node::Res;
use role_contract::scan_node_files::{FileFault, Files};
use role_contract::scan_node_probe::{Capture, Host};
use std::ffi::OsString;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use sweep_stop::cli::Streams;
use sweep_stop::scan_node_boundary::FixedClock;
use sweep_stop::scan_node_cli::{self, Local, World};
use sweep_stop::stdout::StdoutProfile;

const SCENARIOS: &str = include_str!("data/scan_node/p23_scenarios.json");
const CLI_GOLDEN: &str = include_str!("data/scan_node/p23_cli_golden.json");

fn parse(text: &str) -> PyValue {
    loads_text(&PyStr::new(text)).expect("json")
}

fn member<'a>(value: &'a PyValue, key: &str) -> &'a PyValue {
    match value.peel() {
        PyValue::Dict(map) => map.get(key).unwrap_or_else(|| panic!("no key {key}")),
        other => panic!("not an object: {}", other.repr()),
    }
}

fn text_of(value: &PyValue) -> String {
    match value.peel() {
        PyValue::Str(text) => text.to_utf8().expect("utf-8"),
        other => panic!("not a string: {}", other.repr()),
    }
}

fn items(value: &PyValue) -> Vec<PyValue> {
    match value.peel() {
        PyValue::List(items) | PyValue::Tuple(items) => items.clone(),
        other => panic!("not a list: {}", other.repr()),
    }
}

fn shell_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

/// One fake command (a `/bin/sh` script) of the declared scenario entries: first entry whose `match` equals the arguments; every
/// invocation logs its argv and standard input under `log`.
fn fake_script(entries: &[PyValue], log: &Path) -> String {
    let mut body = String::from("#!/bin/sh\n");
    body += &format!(
        "LOG={}\nSTAMP=$(/bin/date +%s%N)\n",
        shell_quote(&log.to_string_lossy())
    );
    body += "{ printf '%s' \"${0##*/}\"; for a in \"$@\"; do printf '\\0%s' \"$a\"; done; } > \"$LOG/$STAMP.$$.argv\"\n/bin/cat > \"$LOG/$STAMP.$$.stdin\"\n";
    for entry in entries {
        let matcher = items(member(entry, "match"));
        let condition = if matcher.len() == 1 && text_of(&matcher[0]) == "*" {
            "true".to_string()
        } else {
            let mut parts = vec![format!("[ \"$#\" -eq {} ]", matcher.len())];
            for (at, word) in matcher.iter().enumerate() {
                let word = text_of(word);
                if word != "*" {
                    parts.push(format!("[ \"${}\" = {} ]", at + 1, shell_quote(&word)));
                }
            }
            parts.join(" && ")
        };
        body += &format!("if {condition}; then\n");
        if let Some(PyValue::Int(seconds)) = member_opt(entry, "sleep_s") {
            body += &format!("  /bin/sleep {seconds}\n");
        }
        if let Some(PyValue::Str(stdout)) = member_opt(entry, "stdout") {
            body += &format!(
                "  printf '%s' {}\n",
                shell_quote(&stdout.to_utf8().expect("utf-8"))
            );
        }
        if let Some(PyValue::Str(hex)) = member_opt(entry, "stdout_hex") {
            let octal: String = hex
                .to_utf8()
                .expect("utf-8")
                .split_whitespace()
                .map(|byte| format!("\\{:03o}", u8::from_str_radix(byte, 16).expect("hex")))
                .collect();
            body += &format!("  printf '{octal}'\n");
        }
        if let Some(PyValue::Str(stderr)) = member_opt(entry, "stderr") {
            body += &format!(
                "  printf '%s' {} >&2\n",
                shell_quote(&stderr.to_utf8().expect("utf-8"))
            );
        }
        let rc = match member_opt(entry, "rc") {
            Some(PyValue::Int(number)) => number.to_string(),
            _ => "0".into(),
        };
        body += &format!("  exit {rc}\nfi\n");
    }
    body += "printf 'FAKE: no scenario entry' >&2\nexit 97\n";
    body
}

fn member_opt(value: &PyValue, key: &str) -> Option<PyValue> {
    match value.peel() {
        PyValue::Dict(map) => map.get(key).map(|found| found.peel().clone()),
        _ => None,
    }
}

struct Scratch {
    root: PathBuf,
}

impl Scratch {
    fn new(name: &str) -> Scratch {
        let root = std::env::temp_dir().join(format!("scan-node-p2-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("scratch");
        Scratch { root }
    }

    /// The PATH directory of a scenario: its fake commands written as own scripts.
    fn scenario(&self, name: &str, log: &Path) -> PathBuf {
        let scenarios = parse(SCENARIOS);
        let dir = self.root.join("bin").join(name);
        std::fs::create_dir_all(&dir).expect("bin dir");
        let entry = member(member(&scenarios, "dirs"), name);
        if let PyValue::Dict(commands) = member(entry, "commands").peel() {
            for (command, entries) in commands.iter() {
                let path = dir.join(command.to_utf8().expect("name"));
                std::fs::write(&path, fake_script(&items(entries), log)).expect("script");
                std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
                    .expect("chmod");
            }
        }
        dir
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn machine() -> String {
    let output = Command::new("uname").arg("-m").output().expect("uname");
    String::from_utf8(output.stdout)
        .expect("utf-8")
        .trim()
        .to_string()
}

fn sysfs_hcas() -> PyValue {
    let mut names: Vec<String> = std::fs::read_dir("/sys/class/infiniband")
        .map(|dir| {
            dir.filter_map(Result::ok)
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    PyValue::List(names.iter().map(|name| PyValue::str(name)).collect())
}

fn host_mtu(iface: &str) -> PyValue {
    std::fs::read_to_string(format!("/sys/class/net/{iface}/mtu"))
        .ok()
        .and_then(|text| text.trim().parse::<i64>().ok())
        .map_or(PyValue::None, PyValue::int)
}

fn render(value: &PyValue) -> String {
    value
        .dumps_unicode()
        .expect("dump")
        .to_utf8()
        .expect("utf-8")
}

#[test]
fn run_starts_a_listed_command_kills_a_slow_one_and_folds_bad_output() {
    use role_contract::scan_node_probe;
    use sweep_stop::scan_node_host::StdHost;

    let scratch = Scratch::new("run");
    let dir = own_commands(
        &scratch,
        &[
            ("slow", "exec /bin/sleep 5\n"),
            ("slowgroup", "/bin/sleep 5\nprintf late\n"),
            ("fail", "printf x\nexit 1\n"),
            ("garbage", "printf '\\377\\376'\n"),
            ("crlf", "printf 'a\\r\\nb\\rc\\n'\n"),
            ("ok", "printf 'out:%s' \"$*\"\n"),
        ],
    );
    let host = StdHost::direct();
    let run = |name: &str, args: &[&str], timeout| {
        let mut argv = vec![PyValue::str(&format!("{dir}/{name}"))];
        argv.extend(args.iter().map(|word| PyValue::str(word)));
        let value = scan_node_probe::run(&host, &PyValue::List(argv), &timeout)
            .expect("run probe result");
        text_of(&value)
    };
    let started = std::time::Instant::now();
    assert_eq!(run("slow", &[], PyValue::int(1)), "");
    assert!(started.elapsed().as_secs_f64() < 4.5, "command timeout");
    let started = std::time::Instant::now();
    assert_eq!(run("slowgroup", &[], PyValue::int(1)), "");
    assert!(started.elapsed().as_secs_f64() < 4.5, "bounded pipe drain");
    for name in ["fail", "garbage", "nonexistent-command"] {
        assert_eq!(run(name, &[], PyValue::int(10)), "", "{name}");
    }
    assert_eq!(run("crlf", &[], PyValue::int(10)), "a\nb\nc\n");
    assert_eq!(run("ok", &["a b", ""], PyValue::None), "out:a b ");
}

// ───────────────────────────── P3: the command line, row by row ─────────────────────────────

fn put(value: &mut PyValue, path: &[&str], new: PyValue) {
    if let PyValue::Dict(map) = value {
        if path.len() == 1 {
            if map.contains_key(path[0]) {
                map.set(path[0], new);
            }
        } else if let Some(inner) = map.get_mut(path[0]) {
            put(inner, &path[1..], new);
        }
    }
}

/// The fields of a scan envelope that read THIS machine (HOST_OBSERVED): replaced by what the machine reports, on both sides.
fn host_fields(envelope: &mut PyValue) {
    let socket_iface =
        match member_opt(envelope, "interconnect").and_then(|ic| member_opt(&ic, "socket_iface")) {
            Some(PyValue::Str(iface)) => Some(iface.to_utf8().expect("name")),
            _ => None,
        };
    if let Some(iface) = socket_iface {
        put(envelope, &["interconnect", "mtu"], host_mtu(&iface));
    }
    put(envelope, &["scan_detail", "_sysfs_hcas"], sysfs_hcas());
    put(envelope, &["cpu_arch"], PyValue::str(&machine()));
    put(
        envelope,
        &["homogeneity", "local", "cpu_arch"],
        PyValue::str(&machine()),
    );
}

fn node_name() -> String {
    let output = Command::new("uname").arg("-n").output().expect("uname");
    String::from_utf8(output.stdout)
        .expect("utf-8")
        .trim()
        .to_string()
}

/// The saved reachable-peer row needs a successful TCP result. Replay its declared commands
/// and peer reachability through the scanner's existing effect boundaries.
struct ReachablePeer {
    commands: PyValue,
    case: PathBuf,
}

impl Host for ReachablePeer {
    fn which(&self, program: &[u8]) -> bool {
        let name = std::str::from_utf8(program).expect("fixture command name");
        member_opt(&self.commands, name).is_some()
    }

    fn capture(&self, argv: &[Vec<u8>], stdin: Option<&[u8]>, _timeout: Option<f64>) -> Capture {
        let name = std::str::from_utf8(&argv[0]).expect("fixture command name");
        if name == "ssh" {
            assert_eq!(
                stdin,
                Some(role_contract::scan_node_probe::PEER_HW_PROBE.as_bytes())
            );
        } else {
            assert_eq!(stdin, None);
        }
        let entries = items(member(&self.commands, name));
        let entry = entries
            .iter()
            .find(|entry| {
                let words: Vec<_> = items(member(entry, "match")).iter().map(text_of).collect();
                words == ["*"]
                    || (words.len() == argv.len() - 1
                        && words
                            .iter()
                            .zip(&argv[1..])
                            .all(|(word, arg)| word == "*" || word.as_bytes() == arg))
            })
            .expect("a declared command matches");
        let bytes = |field| {
            member_opt(entry, field).map_or_else(Vec::new, |value| text_of(&value).into_bytes())
        };
        let code = match member_opt(entry, "rc") {
            Some(PyValue::Int(code)) => i32::try_from(code).expect("fixture exit code"),
            None => 0,
            _ => panic!("non-integer fixture exit code"),
        };
        Capture::Exited {
            code,
            stdout: bytes("stdout"),
            stderr: bytes("stderr"),
        }
    }

    fn list_dir(&self, path: &[u8]) -> Option<Vec<Vec<u8>>> {
        assert_eq!(path, b"/sys/class/infiniband");
        Some(Vec::new())
    }

    fn read_file(&self, path: &[u8]) -> Option<Vec<u8>> {
        assert_eq!(path, b"/sys/class/net/enp1s0f1np1/mtu");
        None
    }

    fn tcp_connect(&self, host: &str, port: u16, timeout: Option<f64>) -> bool {
        assert_eq!((host, port, timeout), ("127.0.0.1", 52082, Some(5.0)));
        true
    }

    fn resolve(&self, _name: &str) -> Option<Vec<String>> {
        panic!("the fixture provides an interface address")
    }

    fn https_head_ok(&self, _authority: &str, _timeout: Option<f64>) -> bool {
        panic!("the fixture requests no egress check")
    }

    fn machine(&self) -> String {
        "aarch64".into()
    }

    fn stderr_line(&self, _text: &PyStr) {}
    fn peer_error(&self, _what: &str, _cause: &PyStr) {}
}

impl Local for ReachablePeer {
    fn node(&self) -> String {
        "<NODE>".into()
    }
    fn user(&self) -> Res<OsString> {
        Ok("<USER>".into())
    }
    fn cwd(&self) -> Res<PathBuf> {
        Ok(self.case.clone())
    }
    fn is_dir(&self, _path: &Path) -> bool {
        panic!("the fixture requests no model probe")
    }
    fn hf_token_present(&self) -> Option<bool> {
        panic!("the fixture requests no model probe")
    }
}

impl Files for ReachablePeer {
    fn exists(&self, _path: &[u8]) -> bool {
        false
    }
    fn read(&self, _path: &[u8]) -> Result<Vec<u8>, FileFault> {
        Err(FileFault {
            errno: 2,
            strerror: "No such file or directory".into(),
        })
    }
}

fn reachable_peer_row(case: &Path, args: &[String], row: &PyValue) -> (i32, Vec<u8>, Vec<u8>) {
    let mut dirs = items(member(row, "path_dirs")).into_iter();
    let name = text_of(&dirs.next().expect("fixture scenario"));
    assert!(dirs.next().is_none(), "one combined scenario");
    let scenarios = parse(SCENARIOS);
    let commands = member(member(member(&scenarios, "dirs"), &name), "commands").clone();
    let fixture = ReachablePeer {
        commands,
        case: case.into(),
    };
    let clock = FixedClock {
        hour: "2026112900".into(),
        provenance: "unused by the blocked row",
    };
    let world = World {
        host: &fixture,
        files: &fixture,
        clock: &clock,
        local: &fixture,
    };
    let (mut input, mut stdout, mut stderr) = (std::io::empty(), Vec::new(), Vec::new());
    let args: Vec<_> = args.iter().map(|arg| PyStr::new(arg)).collect();
    let mut io = Streams::new(
        &mut input,
        &mut stdout,
        &mut stderr,
        StdoutProfile::of_process(),
    );
    let code = scan_node_cli::run(&args, &mut io, &world);
    (code, stdout, stderr)
}

#[test]
fn every_saved_p3_command_line_row_is_reproduced_by_the_native_scanner() {
    let golden = parse(CLI_GOLDEN);
    let is_root = Command::new("id")
        .arg("-u")
        .output()
        .map(|out| String::from_utf8_lossy(&out.stdout).trim() == "0")
        .unwrap_or(false);
    let aarch64 = machine() == "aarch64";
    let node = node_name();
    let mut covered = Vec::new();
    for row in items(member(&golden, "rows")) {
        let id = text_of(member(&row, "id"));
        let host_row = member_opt(&row, "stdout_tokenized").is_some();
        if host_row && !aarch64 {
            eprintln!("{id}: host-observed row skipped on a {} machine (the saved row was measured on aarch64)", machine());
            continue;
        }
        if id == "S50C12" && is_root {
            eprintln!("{id}: skipped as root (a mode-000 file stays readable)");
            continue;
        }
        let scratch = Scratch::new(&format!("cli-{id}"));
        let case = scratch.root.join("case");
        std::fs::create_dir_all(&case).expect("case dir");
        let case_text = case.to_string_lossy().into_owned();
        if id == "S50C12" {
            let file = case.join("manifest-mode000.yaml");
            std::fs::write(&file, "topology: single\n").expect("write");
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o000)).expect("chmod");
        }
        let log = scratch.root.join("log");
        std::fs::create_dir_all(&log).expect("log");
        let path = items(member(&row, "path_dirs"))
            .iter()
            .map(|dir| {
                scratch
                    .scenario(&text_of(dir), &log)
                    .to_string_lossy()
                    .into_owned()
            })
            .collect::<Vec<_>>()
            .join(":");
        let args: Vec<String> = items(member(&row, "args"))
            .iter()
            .map(|arg| text_of(arg).replace("<CASE>", &case_text))
            .collect();
        let mut command = Command::new(env!("CARGO_BIN_EXE_scan_node"));
        command
            .env_clear()
            .env("PATH", path)
            .env("LOGNAME", "tester")
            .current_dir(&case)
            .args(&args)
            .stdin(Stdio::null());
        if let PyValue::Dict(env) = member(&row, "env").peel() {
            for (key, value) in env.iter() {
                command.env(key.to_utf8().expect("key"), text_of(value));
            }
        }
        let (code, stdout, stderr) = if id == "S50C13" {
            reachable_peer_row(&case, &args, &row)
        } else {
            let output = command.output().expect("run scan_node");
            (
                output.status.code().expect("exit code"),
                output.stdout,
                output.stderr,
            )
        };
        let first_exit = match member(&row, "first_exit").peel() {
            PyValue::Int(code) => code.to_string(),
            other => panic!("exit {}", other.repr()),
        };
        assert_eq!(code.to_string(), first_exit, "{id}: first exit");
        let stdout = String::from_utf8(stdout).expect("utf-8 stdout");
        let stderr = String::from_utf8(stderr).expect("utf-8 stderr");
        if !host_row {
            let want_out = text_of(member(&row, "stdout")).replace("<CASE>", &case_text);
            let want_err = text_of(member(&row, "stderr")).replace("<CASE>", &case_text);
            assert_eq!(
                stdout, want_out,
                "{id}: stdout is the saved original's bytes"
            );
            assert_eq!(
                stderr, want_err,
                "{id}: stderr is the saved original's bytes"
            );
        } else {
            let tokenize = |text: &str| {
                text.replace(&case_text, "<CASE>")
                    .replace(&format!("\"{node}\""), "\"<NODE>\"")
                    .replace("\"ssh_user\": \"tester\"", "\"ssh_user\": \"<USER>\"")
            };
            let mut mine = parse(&tokenize(&stdout));
            let mut saved = parse(&text_of(member(&row, "stdout_tokenized")));
            host_fields(&mut mine);
            host_fields(&mut saved);
            let (mine_text, saved_text) = (render(&mine), render(&saved));
            if mine_text != saved_text {
                let at = mine_text
                    .chars()
                    .zip(saved_text.chars())
                    .position(|(a, b)| a != b)
                    .unwrap_or(0);
                let window = |text: &str| {
                    text.chars()
                        .skip(at.saturating_sub(120))
                        .take(300)
                        .collect::<String>()
                };
                panic!(
                    "{id}: the scan envelope differs at {at}:\n mine : {}\n saved: {}",
                    window(&mine_text),
                    window(&saved_text)
                );
            }
            assert_eq!(
                tokenize(&stderr),
                text_of(member(&row, "stderr_tokenized")),
                "{id}: stderr"
            );
        }
        covered.push(id);
    }
    if aarch64 {
        assert_eq!(
            covered.len(),
            if is_root { 12 } else { 13 },
            "covered rows: {covered:?}"
        );
    }
}

// ───────── own CLI branches the closed rows do not measure (SOURCE_DERIVED expectations, own fakes, no network) ─────────

fn own_commands(scratch: &Scratch, files: &[(&str, &str)]) -> String {
    let dir = scratch.root.join("own-bin");
    std::fs::create_dir_all(&dir).expect("dir");
    for (name, body) in files {
        let path = dir.join(name);
        std::fs::write(&path, format!("#!/bin/sh\n{body}")).expect("write");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    }
    dir.to_string_lossy().into_owned()
}

fn scanner(scratch: &Scratch, path: &str, args: &[&str]) -> (i32, String, String) {
    let case = scratch.root.join("case");
    std::fs::create_dir_all(case.join("output/single")).expect("case");
    std::fs::write(
        case.join("output/single/manifest.yaml"),
        "topology: single\nmodel_source: managed\nnas_model_path: /nonexistent\n",
    )
    .expect("manifest");
    let output = Command::new(env!("CARGO_BIN_EXE_scan_node"))
        .env_clear()
        .env("PATH", format!("{path}:/usr/bin:/bin"))
        .env("LOGNAME", "tester")
        .env("TZ", "UTC")
        .env("LC_ALL", "C.UTF-8")
        .current_dir(&case)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .expect("run");
    (
        output.status.code().unwrap_or(-1),
        String::from_utf8(output.stdout).expect("utf-8"),
        String::from_utf8(output.stderr).expect("utf-8"),
    )
}

const OWN_GPU: [(&str, &str); 4] = [
    ("git", "printf 'single-node\\n'\n"),
    ("nvcc", "printf 'Cuda compilation tools, release 13.2, V\\n'\n"),
    ("nvidia-smi", "case \"$1\" in -L) printf 'GPU 0: x\\n';; *name*) printf 'NVIDIA GB10\\n';; *driver*) printf '580.95.05\\n';; *) printf '[N/A], 12.1\\n';; esac\n"),
    ("ssh", "/bin/cat >/dev/null\nprintf 'ARCH=aarch64\\nGPUS=1\\nMODEL=NVIDIA GB10\\nDRIVER=580.95.05\\nCUDA=13.2\\nGPUMEM=[N/A], 12.1\\n'\n"),
];

#[test]
fn single_with_a_peer_ssh_registers_the_sub_and_judges_it_by_observation_not_homogeneity() {
    let scratch = Scratch::new("cli-single-peer");
    let path = own_commands(&scratch, &OWN_GPU);
    let (code, stdout, _) = scanner(
        &scratch,
        &path,
        &["--topology", "single", "--peer-ssh", "user@203.0.113.11"],
    );
    assert_eq!(code, 0, "gate ok, sub observed");
    let envelope = parse(&stdout);
    assert_eq!(text_of(member(member(&envelope, "gate"), "status")), "ok");
    let nodes = items(member(&envelope, "nodes"));
    assert_eq!(nodes.len(), 2);
    let sub = &nodes[1];
    assert_eq!(
        render(sub),
        r#"{"role": "sub", "node_id": "sub", "host": "203.0.113.11", "hostname": "203.0.113.11", "ssh_user": "user"}"#
    );
    let homogeneity = member(&envelope, "homogeneity");
    assert_eq!(
        text_of(member(homogeneity, "verified_rule")),
        "single:peer-observed(gpus>=1)"
    );
    assert!(matches!(
        member(homogeneity, "verified").peel(),
        PyValue::Bool(true)
    ));
    // the key order of the envelope: gate was assigned before homogeneity in the original
    let keys: Vec<String> = match envelope.peel() {
        PyValue::Dict(map) => map
            .iter()
            .map(|(key, _)| key.to_utf8().expect("key"))
            .collect(),
        _ => unreachable!(),
    };
    let at = |name: &str| {
        keys.iter()
            .position(|key| key == name)
            .unwrap_or_else(|| panic!("{name} in {keys:?}"))
    };
    assert!(
        at("nodes") < at("consistency_assertion")
            && at("consistency_assertion") < at("gate")
            && at("gate") < at("homogeneity")
    );
}

#[test]
fn an_unobserved_sub_blocks_the_gate_with_the_originals_text_and_the_probes_diagnostic_goes_to_stderr(
) {
    let scratch = Scratch::new("cli-single-peer-down");
    let mut files = OWN_GPU.to_vec();
    files[3] = (
        "ssh",
        "printf 'Host key verification failed.\\n' >&2\nexit 255\n",
    );
    let path = own_commands(&scratch, &files);
    let (code, stdout, stderr) = scanner(
        &scratch,
        &path,
        &["--topology", "single", "--peer-ssh", "user@203.0.113.11"],
    );
    assert_eq!(code, 2);
    let envelope = parse(&stdout);
    let gate = member(&envelope, "gate");
    assert_eq!(text_of(member(gate, "status")), "blocked");
    assert!(text_of(member(gate, "note")).starts_with("서브 HW 동질성 미충족(fail-closed)"));
    let blocks = items(member(member(&envelope, "homogeneity"), "blocks"));
    assert_eq!(
        text_of(&blocks[0]),
        "서브 HW 수집 실패 또는 GPU 0 — 관측되지 않은 노드에 위임하지 않는다(fail-closed)"
    );
    assert!(
        stderr.contains("[scan] 서브 HW 프로브 실패: host-key 미등록/불일치")
            && stderr.contains("[scan]   ssh stderr: Host key verification failed."),
        "{stderr}"
    );
}

#[test]
fn the_sub_manifest_guards_run_in_the_originals_order_and_its_yaml_tail_is_a_named_boundary() {
    let scratch = Scratch::new("cli-sub-manifest");
    let path = own_commands(&scratch, &OWN_GPU);
    let out = scratch.root.join("out/sub.yaml");
    let out_text = out.to_string_lossy().into_owned();
    // without --peer-ssh: the first guard
    let (code, stdout, stderr) = scanner(
        &scratch,
        &path,
        &["--topology", "single", "--emit-sub-manifest", &out_text],
    );
    assert_eq!((code, stdout.as_str()), (2, ""));
    assert_eq!(stderr, "[scan] FAIL: --emit-sub-manifest 는 명시 topology와 --peer-ssh가 함께 있어야 한다(서브 실측이 전제).\n");
    // observed sub but no model source: the model_source guard
    let (code, _, stderr) = scanner(
        &scratch,
        &path,
        &[
            "--topology",
            "single",
            "--peer-ssh",
            "user@203.0.113.11",
            "--emit-sub-manifest",
            &out_text,
        ],
    );
    assert_eq!(code, 2);
    assert!(
        stderr.starts_with("[scan] FAIL: 서브 manifest 에 model_source 가 필요하다"),
        "{stderr}"
    );
    // all guards passed: the PyYAML/contract tail is not modelled - named, status 3, nothing written
    let (code, stdout, stderr) = scanner(
        &scratch,
        &path,
        &[
            "--topology",
            "single",
            "--peer-ssh",
            "user@203.0.113.11",
            "--model-source",
            "managed",
            "--emit-sub-manifest",
            &out_text,
        ],
    );
    assert_eq!((code, stdout.as_str()), (3, ""));
    assert!(
        stderr.contains("--emit-sub-manifest writes the sub manifest with PyYAML")
            && stderr.contains("nothing was written"),
        "{stderr}"
    );
    assert!(!out.exists(), "the boundary writes nothing");
}
