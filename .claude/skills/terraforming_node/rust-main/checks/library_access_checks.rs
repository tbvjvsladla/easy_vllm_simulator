use std::process::{Command, Stdio};

#[test]
fn a_manifest_that_does_not_parse_ends_library_access_with_a_yaml_error() {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!("tf-library-badyaml-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("output/multi")).unwrap();
    std::fs::write(root.join("output/multi/manifest.yaml"), "a: [1,\n").unwrap();
    let root = root.canonicalize().unwrap();
    let o = Command::new(env!("CARGO_BIN_EXE_library_access"))
        .args(["--topology", "multi", "--plan"])
        .current_dir(&root)
        .env(
            "TERRAFORMING_OWNER_PATH",
            root.join(".claude/skills/terraforming_node/scripts/library_access.sh"),
        )
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!(o.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&o.stderr);
    assert!(stderr.contains("YAMLError: "), "{stderr}");
}
