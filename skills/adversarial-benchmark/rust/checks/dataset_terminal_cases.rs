//! Standard output on a terminal: Python's `sys.stdout` is line-buffered there, so the banner `prepare` prints comes out
//! before anything the container command writes, while into a pipe the banner is block-buffered and comes out after
//! the child's output (checked in `dataset_cli_cases`). The terminal test owns its pseudoterminal for its whole run.

#[path = "common.rs"]
mod common;
#[path = "dataset_common.rs"]
mod dataset;

use agent_runtime_support::json::wire::Record;
use common::{drain, open_pty};
use dataset::*;
use std::process::{Command, Stdio};

#[test]
fn on_a_terminal_the_banner_precedes_the_child_output() {
    let recorded = list(read_json("cli_cases.json"));
    let process = list(read_json("process_cases.json"));
    let case = dict(&process[0]);
    assert_eq!(text(field(case, "id")), "process-stdout");
    let base = recorded
        .iter()
        .map(dict)
        .find(|candidate| text(field(candidate, "id")) == "066-prepare-fresh")
        .expect("fresh prepare");
    let scratch = Scratch::new("terminal");
    scratch.populate(field(base, "before"));
    std::fs::write(
        scratch.root.join(".fixture-bin/docker"),
        base64_decode(&text(field(case, "fixture_docker_base64"))),
    )
    .expect("fixture script");
    let Record::Array(argv) = field(case, "argv") else {
        panic!("argv is a list")
    };
    let pty = open_pty(24, 120);
    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut search = std::ffi::OsString::from(scratch.root.join(".fixture-bin"));
    search.push(":");
    search.push(path);
    let mut child = Command::new(env!("CARGO_BIN_EXE_dataset_prep"))
        .args(
            argv.iter()
                .map(|a| text(a).replace("@ROOT@", &scratch.text())),
        )
        .current_dir(&scratch.root)
        .env("PATH", search)
        .env("DATASET_FIXTURE_DOCKER_MODE", "success")
        .stdout(Stdio::from(pty.slave.try_clone().expect("slave")))
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn");
    drop(pty.slave);
    let status = child.wait().expect("wait");
    let screen = drain(pty.master).replace(&scratch.text(), "@ROOT@");
    assert_eq!(status.code(), Some(0));
    assert_eq!(
        screen,
        "[dataset_prep] 전처리(오프라인 · fixture-image · budget 512MiB) → @ROOT@/cache/prepared.jsonl\nfixture Docker stdout\n[dataset_prep] 전처리 완료 — 행 3 (input_len 정확 2)\n"
    );
}

#[test]
fn prepare_and_slice_normalize_the_current_directory_cache() {
    let scratch = Scratch::new("current-dir-cache");
    let root = &scratch.root;
    std::fs::create_dir(root.join("tok")).unwrap();
    std::fs::write(root.join("raw.jsonl"), "{\"text\":\"prompt\"}\n").unwrap();
    std::fs::write(
        root.join("spec.json"),
        r#"{"dataset_kind":"json_file","dataset_path":"raw.jsonl","source_sha256":"recorded-digest","column_map":{"text_column":"text"},"preprocess_strategy":"concatenate","seed":7}"#,
    )
    .unwrap();
    std::fs::write(
        root.join("prepared_meta.json"),
        r#"{"rows":1,"key":{"source_sha256":"recorded-digest","dataset_kind":"json_file","column_map":{"text_column":"text"},"preprocess_strategy":"concatenate","seed":7,"input_len":128,"output_len":64,"tokenizer_digest":"e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855","image":"fixture-image"}}"#,
    )
    .unwrap();
    let rows = "{\"prompt_tokens_count\":128,\"text\":\"prompt\"}\n";
    std::fs::write(root.join("prepared.jsonl"), rows).unwrap();

    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_dataset_prep"))
            .args(args)
            .current_dir(root)
            .output()
            .unwrap()
    };
    for cache in [".", "./", ""] {
        let output = run(&[
            "prepare",
            "--spec",
            "spec.json",
            "--tokstage",
            "tok",
            "--cache",
            cache,
            "--image",
            "fixture-image",
            "--budget-mib",
            "512",
            "--input-len",
            "128",
            "--output-len",
            "64",
        ]);
        assert!(output.status.success(), "{output:?}");
        assert_eq!(
            String::from_utf8(output.stdout).unwrap(),
            "[dataset_prep] 캐시 재사용 — prepared.jsonl\n"
        );
    }

    let slice = [
        "slice",
        "--spec",
        "spec.json",
        "--cache",
        ".",
        "--run-index",
        "0",
        "--count",
        "1",
        "--input-len",
        "128",
        "--output-len",
        "64",
        "--out",
        "rows.jsonl",
        "--sidecar",
        "sidecar.json",
        "--tokenizer-label",
        "test",
    ];
    let output = run(&slice);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        std::fs::read_to_string(root.join("rows.jsonl")).unwrap(),
        rows
    );

    std::fs::remove_file(root.join("prepared.jsonl")).unwrap();
    let output = run(&slice);
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8(output.stderr)
        .unwrap()
        .contains("'prepared.jsonl'"));
}
