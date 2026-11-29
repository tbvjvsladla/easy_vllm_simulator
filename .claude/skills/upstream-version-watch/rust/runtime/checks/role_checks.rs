//! Checks of the `node_role_contract` owner (R41): a representative subset of the saved original cases replayed through the real programs.
//!
//! * `selected_saved_cli_cases_through_the_normal_program`: each case's input files are copied from the saved case's `business/` (the fixture bytes the
//!   original read; its `node/` copy of the Python owner is NOT copied) into an owned scratch directory, the executable is copied to
//!   `business/node/.claude/skills/terraforming_node/scripts/node_role_contract.py` and run as the legacy script with the saved argv (paths rebased),
//!   environment and a null stdin; exit status and both raw streams are compared with the saved original (the saved business root is rebased).
//!
//! The saved reference is read through `R41_ROLE_REFERENCE`. No Python, original or network is used; production code holds no case id or saved value.

use upstream_runtime::tagged::read as loads;
use upstream_runtime::tagged::Argument;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn reference() -> PathBuf {
    PathBuf::from(
        std::env::var("R41_ROLE_REFERENCE")
            .expect("R41_ROLE_REFERENCE must name the saved capture directory"),
    )
}

fn load(path: &Path) -> Argument {
    loads(&std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display())))
        .expect("saved JSON")
}

fn member<'a>(value: &'a Argument, key: &str) -> Option<&'a Argument> {
    match value {
        Argument::Dict(members) => members.get(key),
        _ => None,
    }
}

fn text_of(value: &Argument) -> String {
    match value {
        Argument::Str(text) => text.to_utf8().expect("text"),
        other => panic!("a string was expected: {other:?}"),
    }
}

fn scratch(label: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "role-checks-{label}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&root).unwrap();
    root
}

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if from.ends_with("business") && entry.file_name() == "node" {
            continue; // the saved copy of the Python owner is not part of the input
        }
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), &target).unwrap();
            let mode = std::fs::metadata(entry.path()).unwrap().permissions();
            std::fs::set_permissions(&target, mode).unwrap();
        }
    }
}

fn saved_business(id: &str) -> String {
    let execution = load(&reference().join(id).join("execution.json"));
    text_of(member(&execution, "cwd").unwrap())
}

/// The owned business root of a case with the fixtures copied and the executable in place; returns (business, carrier).
fn build_business(root: &Path, id: &str, executable: &str) -> (PathBuf, PathBuf) {
    let business = root.join("business");
    copy_tree(&reference().join(id).join("business"), &business);
    let scripts = business.join("node/.claude/skills/terraforming_node/scripts");
    std::fs::create_dir_all(&scripts).unwrap();
    let carrier = scripts.join("node_role_contract.sh");
    std::fs::copy(executable, &carrier).unwrap();
    (business, carrier)
}

fn rebase(saved: &[u8], from: &str, to: &str) -> Vec<u8> {
    String::from_utf8_lossy(saved)
        .replace(from, to)
        .into_bytes()
}

#[test]
fn selected_saved_cli_cases_through_the_normal_program() {
    let subset = [
        "cli-001", "cli-002", "cli-003", "cli-004", "cli-005", "cli-006", "cli-007", "cli-008",
        "cli-010", "cli-011", "cli-012", "cli-014", "cli-015", "cli-017", "cli-018", "cli-019",
        "cli-020", "cli-021",
    ];
    for id in subset {
        let case_json = load(&reference().join(id).join("execution.json"));
        let root = scratch(id);
        let (business, carrier) =
            build_business(&root, id, env!("CARGO_BIN_EXE_node_role_contract"));
        let saved_root = saved_business(id);
        let mine = business.to_string_lossy().into_owned();
        let argv: Vec<String> = match member(&case_json, "argv") {
            Some(Argument::List(items)) => items[7..]
                .iter()
                .map(|a| text_of(a).replace(&saved_root, &mine))
                .collect(),
            other => panic!("{other:?}"),
        };
        let mut command = Command::new(&carrier);
        command.args(&argv).current_dir(&business).env_clear();
        if let Some(Argument::Dict(env)) = member(&case_json, "env") {
            for (k, v) in env.iter() {
                command.env(k.to_utf8().unwrap(), text_of(v));
            }
        }
        command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        // a freshly copied executable can be 'busy' while another test thread forks; the program itself is not started yet, so retry the spawn
        let output = (0..20)
            .find_map(|_| match command.output() {
                Err(error) if error.raw_os_error() == Some(26) => {
                    std::thread::sleep(std::time::Duration::from_millis(50));
                    None
                }
                other => Some(other.unwrap()),
            })
            .expect("the program started");
        let expected_out = rebase(
            &std::fs::read(reference().join(id).join("stdout.bin")).unwrap(),
            &saved_root,
            &mine,
        );
        let expected_err = rebase(
            &std::fs::read(reference().join(id).join("stderr.bin")).unwrap(),
            &saved_root,
            &mine,
        );
        let expected_code = match member(&case_json, "exit_code") {
            Some(Argument::Int(code)) => code.to_string().parse::<i32>().unwrap(),
            other => panic!("{other:?}"),
        };
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&expected_out),
            "{id} stdout"
        );
        assert_eq!(
            String::from_utf8_lossy(&output.stderr),
            String::from_utf8_lossy(&expected_err),
            "{id} stderr"
        );
        assert_eq!(output.status.code(), Some(expected_code), "{id} status");
        std::fs::remove_dir_all(root).unwrap();
    }
}
