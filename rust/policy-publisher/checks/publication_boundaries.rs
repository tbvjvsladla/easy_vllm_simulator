//! Native publication filesystem contracts.

use super::{envelope, publication_root, publish, write};

#[test]
fn simlog_copies_are_append_only() {
    let scratch = publication_root("simlog");
    let root = &scratch.0;
    let repo = root.to_str().unwrap();
    let out = publish(
        root,
        &[
            "init",
            "--repo-root",
            repo,
            "--topic",
            "simlog",
            "--task-class",
            "full_benchmark",
            "--generated-utc",
            "2026-01-01T00:00:00Z",
            "--identity-json",
            "identity.json",
            "--benchmark-mode",
            "full",
            "--benchmark-verdict",
            "REFUTE",
        ],
    );
    assert_eq!(out.status.code(), Some(0), "{:?}", envelope(&out));
    write(&root.join("measurement.json"), "{\"samples\": 1}\n");
    let append = |extra: &[&str]| {
        let mut args = vec![
            "append-raw",
            "--repo-root",
            repo,
            "--topic",
            "simlog",
            "--kind",
            "simlog",
            "--src",
            "measurement.json",
            "--recorded-utc",
            "2026-01-01T00:01:00Z",
        ];
        args.extend_from_slice(extra);
        publish(root, &args)
    };
    let out = append(&["--dest-name", "sample.json"]);
    assert_eq!(out.status.code(), Some(0));
    let result = envelope(&out);
    let copied = root.join(result.at("recorded_path").str().unwrap());
    assert_eq!(copied.file_name().unwrap(), "sample.json");
    write(&root.join("measurement.json"), "{\"samples\": 2}\n");
    for (name, reason) in [
        ("sample.json", "RAW_EVIDENCE_DEST_COLLISION"),
        ("..", "RAW_EVIDENCE_DEST_NAME_INVALID"),
    ] {
        let out = append(&["--dest-name", name]);
        assert_eq!(out.status.code(), Some(2));
        assert_eq!(envelope(&out).at("reason_codes").strs(), [reason]);
    }
    assert_eq!(
        std::fs::read_to_string(copied).unwrap(),
        "{\"samples\": 1}\n"
    );
    let out = append(&[]);
    assert_eq!(out.status.code(), Some(0));
    let result = envelope(&out);
    let copied = root.join(result.at("recorded_path").str().unwrap());
    assert_eq!(copied.file_name().unwrap(), "measurement.json");
    assert_eq!(
        std::fs::read_to_string(copied).unwrap(),
        "{\"samples\": 2}\n"
    );
}

#[test]
fn finalize_refuses_a_symlinked_evidence_directory() {
    let scratch = publication_root("symlink");
    let root = &scratch.0;
    let repo = root.to_str().unwrap();
    let outside = root.join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::create_dir_all(root.join("docs")).unwrap();
    std::os::unix::fs::symlink(&outside, root.join("docs/_evidence")).unwrap();
    let out = publish(root, &["finalize", "--repo-root", repo, "--topic", "t1"]);
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(
        envelope(&out).at("reason_codes").strs(),
        ["PUBLICATION_RECORD_DIR_OPEN_FAILED"]
    );
    assert_eq!(std::fs::read_dir(outside).unwrap().count(), 0);
}

#[test]
fn init_refuses_a_symlinked_plan_directory() {
    let scratch = publication_root("symlinked-plan");
    let root = &scratch.0;
    let outside = root.join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::create_dir_all(root.join("docs")).unwrap();
    std::os::unix::fs::symlink(&outside, root.join("docs/plan")).unwrap();
    let out = publish(
        root,
        &[
            "init",
            "--repo-root",
            root.to_str().unwrap(),
            "--topic",
            "t1",
            "--task-class",
            "harness_change",
            "--generated-utc",
            "2026-01-01T00:00:00Z",
            "--identity-json",
            "identity.json",
        ],
    );
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(
        envelope(&out).at("reason_codes").strs(),
        ["SCAFFOLD_PLAN_DIR_OPEN_FAILED"]
    );
    assert_eq!(std::fs::read_dir(outside).unwrap().count(), 0);
    assert!(!root.join("docs/_evidence/t1.json").exists());
}
