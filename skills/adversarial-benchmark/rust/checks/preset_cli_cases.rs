//! The 45 invocations of the ORIGINAL `bench_preset.py` in standard temporary repositories: whole before/after file
//! trees (kind and bytes, the scratch literal normalised to `@ROOT@` after decoding), exit status and stdout exact,
//! stderr exact except that an uncaught Python exception is compared in the text before `Traceback` and in its final
//! `Class: message` line. The original code that sits in the before-tree is data, never executed.

#[path = "preset_common.rs"]
mod preset_common;

use preset_common::*;
use std::collections::BTreeMap;

const CLI: &str = env!("CARGO_BIN_EXE_bench_preset");
const TRACEBACK: &str = "Traceback (most recent call last):\n";

fn last_line(text: &str) -> String {
    text.lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("")
        .to_string()
}

#[test]
fn validate_preserves_the_bytes_of_a_non_utf8_preset_path() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let repo = real_repo();
    let root = scratch("native-preset-path");
    let preset = root.join(OsStr::from_bytes(b"preset-\xff.yaml"));
    std::fs::copy(
        repo.join(SKILL_REL)
            .join("config/guide-llm/default_preset.yaml"),
        &preset,
    )
    .expect("copy the installed preset");
    let mut cmd = command(CLI, &repo);
    cmd.args(["validate", "--preset"]).arg(&preset);
    let out = run(cmd, b"");
    std::fs::remove_dir_all(root).expect("remove scratch");

    assert!(out.status.success(), "{:?}", out.stderr);
    let mut expected = "[bench_preset] OK — ".as_bytes().to_vec();
    expected.extend_from_slice(preset.as_os_str().as_bytes());
    expected.push(b'\n');
    assert_eq!(out.stdout, expected);
}

#[test]
fn frozen_45_original_invocations_match_exit_streams_and_trees() {
    real_repo();
    let pack = load_json(&data_path("cli_cases.json"));
    let base = field(&pack, "base");
    let mut failures = Vec::new();
    let cases = items(field(&pack, "cases"));
    assert_eq!(cases.len(), 45);
    for case in cases {
        let id = text(field(case, "id"));
        let root = scratch(&id);
        stage(&root, base);
        stage(&root, field(case, "before_delta"));
        let before = snapshot(&root, true);
        let mut expected: BTreeMap<String, Record> = BTreeMap::new();
        for source in [base, field(case, "before_delta")] {
            if let Record::Object(map) = source {
                for (rel, entry) in map.iter() {
                    expected.insert(rel.as_str().unwrap().to_owned(), entry.clone());
                }
            }
        }
        let expected_before = expected.clone();
        if let Record::Object(after) = field(case, "after_delta") {
            for (rel, entry) in after.iter() {
                if matches!(entry, Record::Null) {
                    expected.remove(&rel.as_str().unwrap().to_owned());
                } else {
                    expected.insert(rel.as_str().unwrap().to_owned(), entry.clone());
                }
            }
        }
        assert_eq!(
            before,
            expected_tree(&expected_before),
            "the packed before-tree rebuilds the original's"
        );
        let argv: Vec<String> = items(field(case, "argv"))
            .iter()
            .map(|a| text(a).replace("@ROOT@", &root.to_string_lossy()))
            .collect();
        let mut cmd = command(CLI, &root);
        cmd.current_dir(&root).args(&argv);
        let out = run(cmd, b"");
        let norm = |bytes: &[u8]| {
            String::from_utf8_lossy(&replace_bytes(
                bytes,
                root.to_string_lossy().as_bytes(),
                b"@ROOT@",
            ))
            .to_string()
        };
        let (stdout, stderr) = (norm(&out.stdout), norm(&out.stderr));
        let want_err = text(field(case, "stderr"));
        let stderr_ok = stderr == want_err
            || (matches!(field(case, "exit_code"), Record::Integer(n) if n == "1")
                && want_err.contains(TRACEBACK)
                && stderr.contains(TRACEBACK)
                && stderr.split(TRACEBACK).next() == want_err.split(TRACEBACK).next()
                && last_line(&stderr) == last_line(&want_err));
        let code_ok = matches!(field(case, "exit_code"), Record::Integer(code) if code.parse::<i32>().ok() == out.status.code());
        let tree_ok = snapshot(&root, true) == expected_tree(&expected);
        if !(code_ok && stdout == text(field(case, "stdout")) && stderr_ok && tree_ok) {
            failures.push(id);
        }
        let _ = std::fs::remove_dir_all(&root);
    }
    assert!(failures.is_empty(), "differ: {failures:?}");
}
