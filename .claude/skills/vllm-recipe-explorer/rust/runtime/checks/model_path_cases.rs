//! File listing, temporary directories and the argument parser of the model scripts' file handling: what their callers rely on,
//! observed on directories made for each check.

use recipe_runtime::model_files::{entries_ending_with, PrivateDirectory};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

/// The weight files a model directory holds are found by their name tail; a hidden name, another tail and a missing directory
/// give none.
#[test]
fn the_weight_files_of_a_directory_are_found_by_their_name_tail() {
    let directory = PrivateDirectory::create("model-listing-").expect("a private directory");
    for name in [
        "a.safetensors",
        "b.safetensors",
        ".hidden.safetensors",
        "c.bin",
        "d.safetensors.index.json",
        "e.safetensors.tmp",
        "weights[1].safetensors",
    ] {
        std::fs::write(directory.path().join(name), b"x").expect("a file");
    }
    let root = directory.path();
    let names = |suffix: &str| {
        let mut found: Vec<String> = entries_ending_with(root, suffix)
            .iter()
            .map(|path| path.file_name().unwrap().to_str().unwrap().to_owned())
            .collect();
        found.sort();
        found
    };
    assert_eq!(
        names(".safetensors"),
        ["a.safetensors", "b.safetensors", "weights[1].safetensors"]
    );
    assert_eq!(names(".bin"), ["c.bin"]);
    assert!(names(".gguf").is_empty());
    let missing = directory.path().join("absent");
    assert!(entries_ending_with(&missing, ".safetensors").is_empty());
}

#[test]
fn a_private_directory_never_reuses_or_removes_one_that_already_exists() {
    let outer = PrivateDirectory::create("model-collision-").expect("a private directory");
    let parent = outer.path().to_path_buf();
    // A directory, a file and a link already hold the first three names; each keeps its content.
    let taken_directory = parent.join("p-one");
    std::fs::create_dir(&taken_directory).expect("a directory");
    std::fs::write(taken_directory.join("sentinel"), "keep").expect("a sentinel");
    let taken_file = parent.join("p-two");
    std::fs::write(&taken_file, "keep").expect("a file");
    let taken_link = parent.join("p-three");
    std::os::unix::fs::symlink(&taken_directory, &taken_link).expect("a link");
    let own: PathBuf = {
        let directory = PrivateDirectory::create_with(
            &parent,
            "p-",
            ["one", "two", "three", "four"].map(String::from),
        )
        .expect("the first free name is used");
        let path = directory.path().to_path_buf();
        assert_eq!(path, parent.join("p-four"));
        assert_eq!(
            std::fs::metadata(&path)
                .expect("exists")
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
        std::fs::write(path.join("inner"), "x").expect("write inside");
        path
    };
    // Dropping removed the one it made, with its content, and only that.
    assert!(!own.exists());
    assert_eq!(
        std::fs::read_to_string(taken_directory.join("sentinel")).expect("kept"),
        "keep"
    );
    assert_eq!(std::fs::read_to_string(&taken_file).expect("kept"), "keep");
    assert!(std::fs::symlink_metadata(&taken_link)
        .expect("kept")
        .file_type()
        .is_symlink());
    // Every name taken: an error, nothing touched.
    let error =
        PrivateDirectory::create_with(&parent, "p-", ["one", "two", "three"].map(String::from))
            .err()
            .expect("no free name");
    assert_eq!(error.kind(), std::io::ErrorKind::AlreadyExists);
    assert_eq!(
        std::fs::read_to_string(taken_directory.join("sentinel")).expect("kept"),
        "keep"
    );
    assert!(taken_file.exists());
}

/// What the shell callers of the model scripts rely on: `--option=value` is read, a value that looks like an option is refused
/// with status 2, and `--` makes the rest positional.
#[test]
fn the_argument_parser_reads_equals_values_refuses_option_like_values_and_ends_with_status_2() {
    use recipe_runtime::cliparse::{parse, Kind, Opt, Outcome, Positional, Spec, Value};
    let opt = |flags: &'static [&'static str], dest: &'static str, kind: Kind| Opt {
        flags,
        dest,
        kind,
        help: Some("x"),
        required: false,
        group: None,
    };
    let spec = Spec {
        prog: "parse_model_config",
        description: "d",
        options: vec![
            opt(&["-h", "--help"], "help", Kind::Help),
            opt(&["--nas-root"], "nas_root", Kind::Text),
            opt(&["--json"], "json", Kind::Flag),
        ],
        group_required: false,
        positional: Some(Positional {
            dest: "path",
            help: Some("p"),
        }),
    };
    let run = |line: &[&str]| {
        let arguments: Vec<_> = line.iter().copied().map(std::ffi::OsString::from).collect();
        parse(&spec, &arguments, Some("80"))
    };
    let text_of = |values: &std::collections::BTreeMap<&'static str, Value>, key: &str| match values
        .get(key)
    {
        Some(Value::Text(own)) => Some(own.to_str().map(str::to_owned).expect("text")),
        _ => None,
    };
    match run(&["--nas-root=/data", "--json", "model"]) {
        Outcome::Values(values) => {
            assert_eq!(text_of(&values, "nas_root").as_deref(), Some("/data"));
            assert!(matches!(values.get("json"), Some(Value::Flag)));
            assert_eq!(text_of(&values, "path").as_deref(), Some("model"));
        }
        Outcome::Exit { status, .. } => panic!("refused with {status}"),
    }
    match run(&["--", "--json"]) {
        Outcome::Values(values) => {
            assert_eq!(text_of(&values, "path").as_deref(), Some("--json"));
            assert!(values.get("json").is_none());
        }
        Outcome::Exit { status, .. } => panic!("refused with {status}"),
    }
    for refused in [
        vec!["--nas-root", "--json"],
        vec!["--nas-root"],
        vec!["--unknown", "a"],
        vec!["a", "b"],
    ] {
        match run(&refused) {
            Outcome::Exit { status, .. } => assert_eq!(status, 2, "{refused:?}"),
            Outcome::Values(_) => panic!("{refused:?} was accepted"),
        }
    }
    match run(&["-h"]) {
        Outcome::Exit { status, .. } => assert_eq!(status, 0),
        Outcome::Values(_) => panic!("-h was accepted as values"),
    }
}

#[test]
fn model_config_reads_a_real_non_utf8_path() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    use std::process::Command;

    let directory = PrivateDirectory::create("model-os-path-").expect("a private directory");
    let model = directory.path().join(OsStr::from_bytes(b"model-\xff"));
    std::fs::create_dir(&model).unwrap();
    std::fs::write(model.join("config.json"), r#"{"model_type":"llama"}"#).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_parse_model_config"))
        .arg(&model)
        .arg("--json")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let mut path_field = b"\"model_path_host\": \"".to_vec();
    path_field.extend_from_slice(model.as_os_str().as_bytes());
    path_field.push(b'"');
    assert!(output
        .stdout
        .windows(path_field.len())
        .any(|window| window == path_field));
    let record = recipe_runtime::operation_record::parse_bytes(&output.stdout).unwrap();
    assert_eq!(
        record.get("model_path_host"),
        Some(&recipe_runtime::operation_record::os_value(&model))
    );
    assert_eq!(
        record.get("model_type"),
        Some(&recipe_runtime::operation_record::string("llama"))
    );
    let crosscheck = Command::new(env!("CARGO_BIN_EXE_crosscheck_model_card"))
        .arg(&model)
        .arg("--json")
        .output()
        .unwrap();
    assert!(
        matches!(crosscheck.status.code(), Some(0 | 2)),
        "{crosscheck:?}"
    );
    let report = recipe_runtime::operation_record::parse_bytes(&crosscheck.stdout).unwrap();
    assert_eq!(
        report.get("model"),
        Some(&recipe_runtime::operation_record::os_value(
            model.file_name().unwrap()
        ))
    );
    assert!(crosscheck
        .stdout
        .windows(7)
        .any(|bytes| bytes == b"model-\xff"));

    std::fs::remove_file(model.join("config.json")).unwrap();
    let missing = Command::new(env!("CARGO_BIN_EXE_parse_model_config"))
        .arg(&model)
        .arg("--json")
        .output()
        .unwrap();
    assert_eq!(missing.status.code(), Some(2), "{missing:?}");
    assert!(String::from_utf8(missing.stderr)
        .unwrap()
        .contains(r"model-\udcff/config.json"));
}

#[test]
fn non_utf8_text_option_is_a_usage_error() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    use std::process::Command;

    let output = Command::new(env!("CARGO_BIN_EXE_quant_table"))
        .arg(OsStr::from_bytes(b"--dtype=\xff"))
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    assert!(output.stdout.is_empty());
    assert!(String::from_utf8(output.stderr)
        .unwrap()
        .contains("argument --dtype: expected UTF-8 text"));
}

#[test]
fn usage_errors_escape_non_utf8_argument_bytes() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    use std::process::Command;

    for (argument, diagnostic) in [
        (b"/m/\xff".as_slice(), r"unrecognized arguments: /m/\udcff"),
        (
            b"--mo=\xff".as_slice(),
            r"ambiguous option: --mo=\udcff could match --mock-profile, --model-host-path",
        ),
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_run_trial"))
            .arg(OsStr::from_bytes(argument))
            .output()
            .expect("run the parser");
        assert_eq!(output.status.code(), Some(2));
        assert!(output.stdout.is_empty());
        let stderr = String::from_utf8(output.stderr).expect("UTF-8 diagnostic");
        assert!(stderr.contains(diagnostic), "{stderr}");
    }
}
