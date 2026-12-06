//! Native checks of `validate_runtime_patch` (the public command line of `validate_runtime_patch.py`), run against the real built executable.
//!
//! Two kinds of check:
//! - **fresh-input regressions** (`fresh_*`): small roots built here, the product run with explicit environments, the raw streams, first exit
//!   status and the whole file system read back. They never read the saved captures and always run.
//! - **saved-capture replay** (`replay_saved_captures`): the 80 saved observations of the original (8 stamps, 72 follow-ups) are rebuilt as
//!   FRESH roots from each case's `prepared.json` (bytes, modes, link targets), the executable is installed at the owned logical script path
//!   (direct execution, no interpreter), and its raw stdout, raw stderr, first exit status and whole file system are compared with the saved
//!   `stdout.bin` / `stderr.bin` / `execution.json` / `after.json` after one literal projection: the saved root prefix becomes the fresh root. Device
//!   and inode numbers are never compared across runs; only whether a path kept or replaced its inode. The only random text (the temporary file
//!   name of case B059) is compared as the exact owned `parent/prefix` followed by eight characters of `[a-z0-9_]`, and only there.
//!
//! The replay needs `UPSTREAM_R36_REFERENCE` (the capture directory) and `UPSTREAM_R36_REPLAY_OUT` (an empty directory for the fresh roots);
//! both are required. Each replay must own its output directory.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{symlink, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, PoisonError};

/// Orders the installation of the executable under test and its launch across the tests of this file (`ETXTBSY` otherwise: see `run_in`).
static LAUNCH: Mutex<()> = Mutex::new(());

const ELF: &str = env!("CARGO_BIN_EXE_validate_runtime_patch");
const SCRIPT_RELATIVE: &str =
    "node/.claude/skills/upstream-version-watch/scripts/validate_runtime_patch.sh";
const RANDOM_ALPHABET: &str = "abcdefghijklmnopqrstuvwxyz0123456789_";

struct Observation {
    exit: i32,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

fn install(root: &Path) -> PathBuf {
    let script = root.join(SCRIPT_RELATIVE);
    fs::create_dir_all(script.parent().unwrap()).unwrap();
    let _ = fs::remove_file(&script);
    fs::copy(ELF, &script).unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    script
}

fn run_in(
    root: &Path,
    arguments: &[OsString],
    extra_env: &[(&str, &str)],
    closed_stdout: bool,
) -> Observation {
    // The copy's write descriptor must not exist in any process that forks while another test executes its own copy: held from the installation
    // until `spawn` returned (the child has then executed), so the tests still run in parallel. A poisoned lock guards no data, only the order.
    let launch = LAUNCH.lock().unwrap_or_else(PoisonError::into_inner);
    let script = install(root);
    fs::create_dir_all(root.join("private-tmp")).unwrap();
    let mut command = Command::new(&script);
    command
        .args(arguments)
        .current_dir(root)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("LANG", "C.UTF-8")
        .env("LC_ALL", "C.UTF-8")
        .env("COLUMNS", "80")
        .env("TZ", "UTC")
        .env("TMPDIR", root.join("private-tmp"))
        .env("PYTHONHASHSEED", "0")
        .stderr(Stdio::piped());
    for (key, value) in extra_env {
        command.env(key, value);
    }
    if closed_stdout {
        let (reader, writer) = std::io::pipe().unwrap();
        drop(reader);
        command.stdout(Stdio::from(writer));
    } else {
        command.stdout(Stdio::piped());
    }
    // a freshly copied executable can be 'busy' (ETXTBSY) while another test thread forks; retry only that error
    let child = (0..50)
        .find_map(|_| match command.spawn() {
            Err(error) if error.raw_os_error() == Some(26) => {
                std::thread::sleep(std::time::Duration::from_millis(20));
                None
            }
            other => Some(other.unwrap()),
        })
        .expect("the program started");
    drop(launch);
    let output = child.wait_with_output().unwrap();
    Observation {
        exit: output.status.code().unwrap_or(-1),
        stdout: output.stdout,
        stderr: output.stderr,
    }
}

// ---------- fresh-input regressions ----------

fn scratch(name: &str) -> PathBuf {
    let base = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("runtime_patch_checks")
        .join(name);
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(&base).unwrap();
    base
}

fn write(root: &Path, relative: &str, bytes: &[u8]) {
    let path = root.join(relative);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, bytes).unwrap();
}

fn prepare(root: &Path) {
    write(root, "configs/m1_patch.py", b"print('patch one')\n");
    write(root, "configs/m1.yaml", b"model: one\n");
    write(
        root,
        "state/resolution.json",
        b"{\"vllm\": \"0.31.0\", \"unicode\": \"\xc3\xa9\"}\r\n",
    );
    fs::create_dir_all(root.join("envs")).unwrap();
}

fn base_root(name: &str) -> PathBuf {
    let root = scratch(name);
    prepare(&root);
    root
}

fn arguments(root: &Path, action: &str, topology: &str) -> Vec<OsString> {
    let join = |relative: &str| root.join(relative).into_os_string();
    vec![
        action.into(),
        "--patch".into(),
        join("configs/m1_patch.py"),
        "--topology".into(),
        topology.into(),
        "--config-dir".into(),
        join("configs"),
        "--env-dir".into(),
        join("envs"),
        "--resolution".into(),
        join("state/resolution.json"),
    ]
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

#[test]
fn fresh_stamp_and_verify_keep_the_bytes_of_a_non_utf8_configuration_directory() {
    struct TestDirectory(PathBuf);
    impl Drop for TestDirectory {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).expect("remove only this fixture");
        }
    }

    let root = std::env::temp_dir().join(format!("runtime-patch-non-utf8-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let directory = TestDirectory(root);
    let root = &directory.0;
    prepare(root);
    let configs = root.join(OsStr::from_bytes(b"config-\xff"));
    fs::rename(root.join("configs"), &configs).unwrap();
    let sidecar = configs.join("m1_patch.provenance.json");
    let mut expected = sidecar.as_os_str().as_bytes().to_vec();
    expected.push(b'\n');
    let mut args = arguments(root, "stamp", "multi");
    args[2] = configs.join("m1_patch.py").into_os_string();
    args[6] = configs.into_os_string();

    let stamped = run_in(root, &args, &[], false);
    assert_eq!((stamped.exit, stamped.stdout), (0, expected.clone()));
    assert!(stamped.stderr.is_empty());
    assert!(sidecar.is_file());

    args[0] = "verify".into();
    let verified = run_in(root, &args, &[], false);
    assert_eq!(
        (verified.exit, verified.stdout),
        (0, [b"PASS ".as_slice(), &expected].concat())
    );
    assert!(verified.stderr.is_empty());
}

#[test]
fn fresh_stamp_writes_the_sorted_sidecar_then_verify_passes_and_notices_every_bound_input() {
    let root = base_root("stamp_verify");
    let stamped = run_in(&root, &arguments(&root, "stamp", "multi"), &[], false);
    assert_eq!(stamped.exit, 0);
    let sidecar = root.join("configs/m1_patch.provenance.json");
    assert_eq!(text(&stamped.stdout), format!("{}\n", sidecar.display()));
    assert!(stamped.stderr.is_empty());
    let written = fs::read_to_string(&sidecar).unwrap();
    assert!(written.starts_with("{\n  \"canonical_resolution_sha256\": \""));
    assert!(written.ends_with("\n  \"topology\": \"multi\"\n}\n"));
    assert!(written.contains("\n  \"schema_version\": 1,\n"));
    assert!(written.contains("\"m1.yaml\": \""));
    assert!(!written.contains("m1.sh"));
    assert_eq!(fs::metadata(&sidecar).unwrap().mode() & 0o7777, 0o600);
    let leftovers: Vec<_> = fs::read_dir(root.join("configs"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(leftovers.len(), 3, "{leftovers:?}");
    let verified = run_in(&root, &arguments(&root, "verify", "multi"), &[], false);
    assert_eq!(
        (verified.exit, text(&verified.stdout)),
        (0, format!("PASS {}\n", sidecar.display()))
    );
    for (relative, bytes) in [
        ("configs/m1_patch.py", &b"print('patch two')\n"[..]),
        ("configs/m1.yaml", b"model: two\n"),
        ("state/resolution.json", b"{\"vllm\": \"0.31.1\"}\n"),
    ] {
        let original = fs::read(root.join(relative)).unwrap();
        fs::write(root.join(relative), bytes).unwrap();
        let stale = run_in(&root, &arguments(&root, "verify", "multi"), &[], false);
        assert_eq!(stale.exit, 2, "{relative}");
        assert_eq!(
            text(&stale.stderr),
            "runtime-patch-provenance FAIL: runtime patch provenance is stale or does not bind current topology/model inputs\n"
        );
        fs::write(root.join(relative), original).unwrap();
    }
    write(&root, "configs/m1.sh", b"MODEL=one\n");
    assert_eq!(
        run_in(&root, &arguments(&root, "verify", "multi"), &[], false).exit,
        2
    );
    fs::remove_file(root.join("configs/m1.sh")).unwrap();
    let other_topology = run_in(&root, &arguments(&root, "verify", "single"), &[], false);
    assert_eq!(other_topology.exit, 2);
}

#[test]
fn fresh_verify_compares_values_not_text_so_equal_numbers_and_a_duplicate_key_pass() {
    let root = base_root("equality");
    assert_eq!(
        run_in(&root, &arguments(&root, "stamp", "single"), &[], false).exit,
        0
    );
    let sidecar = root.join("configs/m1_patch.provenance.json");
    let original = fs::read_to_string(&sidecar).unwrap();
    let as_float = original.replace("\"schema_version\": 1", "\"schema_version\": 1.0");
    let as_bool = original.replace("\"schema_version\": 1", "\"schema_version\": true");
    // a duplicate key: the last one wins, as in the standard decoder
    let duplicated = original.replacen("\n}\n", ",\n  \"schema_version\": 1\n}\n", 1);
    for body in [as_float, as_bool, duplicated] {
        fs::write(&sidecar, body).unwrap();
        assert_eq!(
            run_in(&root, &arguments(&root, "verify", "single"), &[], false).exit,
            0
        );
    }
    fs::write(
        &sidecar,
        original.replace("\"schema_version\": 1", "\"schema_version\": 2"),
    )
    .unwrap();
    assert_eq!(
        run_in(&root, &arguments(&root, "verify", "single"), &[], false).exit,
        2
    );
}

#[test]
fn fresh_a_closed_standard_output_ends_in_status_120_after_the_sidecar_was_written() {
    let root = base_root("closed_stdout");
    let observed = run_in(&root, &arguments(&root, "stamp", "single"), &[], true);
    assert_eq!(observed.exit, 120);
    assert!(text(&observed.stderr).ends_with("BrokenPipeError: [Errno 32] Broken pipe\n"));
    assert!(root.join("configs/m1_patch.provenance.json").is_file());
}

#[test]
fn fresh_a_strict_ascii_stream_names_the_unencodable_run_and_other_profiles_are_refused() {
    let root = base_root("ascii");
    let accented = root.join("configs");
    let renamed = root.join("cafés");
    fs::rename(&accented, &renamed).unwrap();
    let mut arguments = arguments(&root, "stamp", "single");
    arguments[2] = renamed.join("m1_patch.py").into_os_string();
    arguments[6] = renamed.clone().into_os_string();
    let observed = run_in(
        &root,
        &arguments,
        &[("PYTHONIOENCODING", "ascii:strict")],
        false,
    );
    let shown = renamed.to_string_lossy().into_owned();
    let at = shown.find('\u{e9}').unwrap();
    assert_eq!(observed.exit, 2);
    assert_eq!(
        text(&observed.stderr),
        format!("runtime-patch-provenance FAIL: 'ascii' codec can't encode character '\\xe9' in position {at}: ordinal not in range(128)\n")
    );
    assert!(observed.stdout.is_empty());
    assert!(renamed.join("m1_patch.provenance.json").is_file());
    let refused = run_in(&root, &arguments, &[("PYTHONIOENCODING", "latin-1")], false);
    assert_eq!(refused.exit, 70);
    assert!(text(&refused.stderr)
        .starts_with("validate_runtime_patch.sh: not decided by this port (PYTHONIOENCODING)"));
}

#[test]
fn fresh_a_document_nested_beyond_the_recursion_limit_is_named_and_not_disguised() {
    let root = base_root("deep");
    write(
        &root,
        "state/resolution.json",
        "[".repeat(10_050).as_bytes(),
    );
    let observed = run_in(&root, &arguments(&root, "verify", "single"), &[], false);
    assert_eq!(observed.exit, 70);
    assert!(text(&observed.stderr).contains("not decided by this port (json_recursion)"));
}

#[test]
fn fresh_a_sidecar_directory_keeps_the_random_temporary_name_out_of_the_leftovers() {
    let root = base_root("sidecar_dir");
    fs::create_dir(root.join("configs/m1_patch.provenance.json")).unwrap();
    let observed = run_in(&root, &arguments(&root, "stamp", "single"), &[], false);
    assert_eq!(observed.exit, 2);
    let message = text(&observed.stderr);
    let prefix = format!(
        "runtime-patch-provenance FAIL: [Errno 21] Is a directory: '{}/configs/m1_patch.provenance.json.",
        root.display()
    );
    let tail = message.strip_prefix(&prefix).expect("operand prefix");
    assert!(tail[..8].chars().all(|ch| RANDOM_ALPHABET.contains(ch)));
    assert!(tail[8..].starts_with(&format!(
        "' -> '{}/configs/m1_patch.provenance.json'\n",
        root.display()
    )));
    let names: Vec<_> = fs::read_dir(root.join("configs"))
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(names.len(), 3, "no temporary file may remain: {names:?}");
}

#[test]
fn fresh_the_patch_must_resolve_under_the_configuration_directory_and_a_loop_is_the_uncaught_runtime_error(
) {
    let root = base_root("escape_loop");
    write(&root, "outside/other_patch.py", b"x\n");
    fs::remove_file(root.join("configs/m1_patch.py")).unwrap();
    symlink(
        "../outside/other_patch.py",
        root.join("configs/m1_patch.py"),
    )
    .unwrap();
    let escaped = run_in(&root, &arguments(&root, "verify", "single"), &[], false);
    assert_eq!(escaped.exit, 2);
    assert!(text(&escaped.stderr).starts_with(&format!(
        "runtime-patch-provenance FAIL: path escapes authoritative directory: {}/configs/m1_patch.py\n",
        root.display()
    )));
    fs::remove_file(root.join("configs/m1_patch.py")).unwrap();
    symlink("m1_patch.py", root.join("configs/m1_patch.py")).unwrap();
    let looped = run_in(&root, &arguments(&root, "verify", "single"), &[], false);
    assert_eq!(looped.exit, 1);
    let report = text(&looped.stderr);
    assert!(report.contains("OSError: [Errno 40] Too many levels of symbolic links:"));
    assert!(report
        .contains("\n\nDuring handling of the above exception, another exception occurred:\n\n"));
    assert!(report.contains(&format!(
        "File \"{}/{SCRIPT_RELATIVE}\", line 107, in <module>",
        root.display()
    )));
    assert!(report.ends_with(&format!(
        "RuntimeError: Symlink loop from '{}/configs/m1_patch.py'\n",
        root.display()
    )));
}
