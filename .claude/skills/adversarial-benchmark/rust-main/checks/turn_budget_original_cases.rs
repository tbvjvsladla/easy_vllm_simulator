//! Native turn-budget CLI behavior with stream encoding and route observation.

#[path = "../../rust/checks/common.rs"]
mod common;

use agent_runtime_support::json::wire::Record;
use common::wire_string;
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};

const BIN: &str = env!("CARGO_BIN_EXE_turn_budget");
const OWNER_REL: &str = ".claude/skills/terraforming_node/scripts/turn_budget.py";
const SCHEMA_REL: &str = ".claude/schemas/agent-control-request.schema.json";
fn int_of(value: &Record) -> i64 {
    value.repr().parse().expect("observer process id")
}

/// Whether this sandbox lets a test open `/dev/full` for writing (the rows that need it are NOT_RUN where it does not: nothing is substituted).
fn dev_full_available() -> bool {
    fs::OpenOptions::new().write(true).open("/dev/full").is_ok()
}

/// `cwd`: the process working directory of the row when it is not the layout root (R49S38 reads a relative path from the fixtures root).
#[test]
fn a_run_without_its_owner_identity_fails_visibly_and_runs_nothing_else() {
    let output = Command::new(BIN)
        .env_clear()
        .arg("--caps")
        .output()
        .expect("spawn");
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
    assert!(String::from_utf8_lossy(&output.stderr).contains("TURN_BUDGET_OWNER_PATH"));
}

// ── contract fixes (R6 help codec, exit-120 codec name, R5 module facts, route events) ──────────────────────────────

fn run_cli(
    root: &Path,
    args: &[&str],
    env: &[(&str, &str)],
    observer: Option<&Path>,
    full: bool,
) -> std::process::Output {
    let mut command = Command::new(BIN);
    command
        .args(args)
        .env_clear()
        .current_dir(root)
        .env("LC_ALL", "C.UTF-8")
        .env("COLUMNS", "80")
        .env("TURN_BUDGET_OWNER_PATH", root.join(OWNER_REL))
        .stdin(Stdio::null())
        .stderr(Stdio::piped());
    for (key, value) in env {
        command.env(key, value);
    }
    if let Some(path) = observer {
        command.env("TURN_BUDGET_ROUTE_OBSERVER", path);
    }
    if full {
        command.stdout(Stdio::from(
            fs::OpenOptions::new()
                .write(true)
                .open("/dev/full")
                .expect("/dev/full"),
        ));
    } else {
        command.stdout(Stdio::piped());
    }
    command
        .spawn()
        .expect("spawn")
        .wait_with_output()
        .expect("wait")
}

#[test]
fn contract_fixes_codec_module_facts_and_route_events() {
    let base = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("turn-budget-contract-{}", std::process::id()));
    let root = base.join("repository");
    let schema = root.join(SCHEMA_REL);
    fs::create_dir_all(schema.parent().unwrap()).expect("schema directory");
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../schemas/agent-control-request.schema.json");
    fs::copy(source, schema).expect("canonical budget schema");
    // R6: the help text through a codec that cannot spell it is the owner's UnicodeEncodeError with the argparse frames
    let help = run_cli(
        &root,
        &["--help"],
        &[("PYTHONIOENCODING", "ascii")],
        None,
        false,
    );
    let err = String::from_utf8_lossy(&help.stderr).into_owned();
    assert_eq!(help.status.code(), Some(1), "{err}");
    assert!(help.stdout.is_empty());
    assert!(
        err.contains(
            "UnicodeEncodeError: 'ascii' codec can't encode character '\\ud134' in position "
        ),
        "{err}"
    );
    assert!(!err.contains("not reproduced"));
    // the exit-120 notice names the real codec (needs /dev/full: NOT_RUN where the sandbox denies it)
    if dev_full_available() {
        let full = run_cli(
            &root,
            &["--caps"],
            &[("PYTHONIOENCODING", "ascii")],
            None,
            true,
        );
        assert_eq!(full.status.code(), Some(120));
        assert!(String::from_utf8_lossy(&full.stderr).contains("encoding='ascii'"));
        let utf8 = run_cli(&root, &["--caps"], &[], None, true);
        assert!(String::from_utf8_lossy(&utf8.stderr).contains("encoding='utf-8'"));
    } else {
        eprintln!("NOT_RUN: the exit-120 notice needs /dev/full, which this sandbox denies");
    }
    // R5: the tripwire reads the module names the importer marshals; this program owns the list and the order
    let facts = run_cli(
        &root,
        &["--self-test"],
        &[("TURN_BUDGET_MODULE_NAMES", "REPO\nescalate\nGRADES")],
        None,
        false,
    );
    let first = String::from_utf8_lossy(&facts.stdout)
        .lines()
        .next()
        .unwrap_or("")
        .to_string();
    assert_eq!(
        first,
        "  [FAIL] 등급표·증액계수·정지한계가 되살아나지 않았다(발견 ['GRADES', 'escalate'])"
    );
    let plain = run_cli(&root, &["--self-test"], &[], None, false);
    assert!(String::from_utf8_lossy(&plain.stdout)
        .starts_with("  [PASS] 등급표·증액계수·정지한계가 되살아나지 않았다(발견 [])"));
    // route events: start before the business and end with the outcome, by the Rust process (its own pid and ppid)
    let observer = base.join("route.jsonl");
    let observed = run_cli(&root, &["--caps"], &[], Some(&observer), false);
    assert_eq!(observed.status.code(), Some(0));
    let lines: Vec<Record> = fs::read_to_string(&observer)
        .expect("observer file")
        .lines()
        .map(|line| common::wire_record(line))
        .collect();
    assert_eq!(lines.len(), 2);
    let (start, end) = (&lines[0], &lines[1]);
    assert_eq!(wire_string(start.get("event")), "start");
    assert_eq!(wire_string(start.get("route")), "NativeCurrentSource");
    assert_eq!(wire_string(start.get("shape")), "caps");
    assert_eq!(wire_string(end.get("event")), "end");
    assert_eq!(wire_string(end.get("outcome")), "exit:0");
    assert_eq!(
        int_of(start.get("pid").expect("pid")),
        int_of(end.get("pid").expect("pid"))
    );
    assert_eq!(
        int_of(start.get("ppid").expect("ppid")),
        i64::from(std::process::id())
    );
    assert_eq!(
        wire_string(start.get("owner_path")),
        root.join(OWNER_REL).to_str().expect("utf-8")
    );
    let _ = fs::remove_dir_all(base);
}
