use agent_runtime_support::serde_json::{self, Value};
use std::{
    fs,
    io::Write,
    path::PathBuf,
    process::{Command, Stdio},
};

struct Fixture(PathBuf);

impl Fixture {
    fn new(name: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("wiki-publication-{}-{name}", std::process::id()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn scanner_reports_terms_exemptions_and_skips_through_the_list_interface() {
    let fixture = Fixture::new("scan");
    fs::write(fixture.0.join("terms"), "# synthetic\nscan-fixture-token\n").unwrap();
    fs::write(
        fixture.0.join("doc"),
        "scan-fixture-token\r\nscan-fixture-token # pii-scan-fixture",
    )
    .unwrap();
    fs::write(fixture.0.join("binary"), [255]).unwrap();
    fs::File::create(fixture.0.join("large"))
        .unwrap()
        .set_len(4 * 1024 * 1024 + 1)
        .unwrap();
    let mut scanner = Command::new(env!("CARGO_BIN_EXE_scan-forbidden-strings"))
        .args(["--files-from", "-", "--terms-file=terms", "--json"])
        .current_dir(&fixture.0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    scanner
        .stdin
        .take()
        .unwrap()
        .write_all(b"terms\ndoc\nlarge\nbinary\nmissing\n")
        .unwrap();
    let result = scanner.wait_with_output().unwrap();
    assert_eq!(result.status.code(), Some(1));
    let report: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(report["scanned"], 1);
    assert_eq!(report["hits"][0]["what"], "term:scan-fixture-token");
    assert_eq!(report["exempted"][0]["line"], 2);
    assert_eq!(report["skippedLarge"][0], "large");
    assert!(report["unreadable"][0]
        .as_str()
        .unwrap()
        .starts_with("missing: ENOENT"));
}

#[test]
fn sanitation_orders_paths_by_code_point_and_reports_each_pattern_once_per_line() {
    let fixture = Fixture::new("sanitize");
    for name in [
        "Z.txt",
        "a.txt",
        "A.txt",
        "ä.txt",
        "_dir.txt",
        "\u{e000}.txt",
        "😀.txt",
    ] {
        fs::write(
            fixture.0.join(name),
            ["/home/", "fixture/", " x", "07 x", "07\n"].concat(),
        )
        .unwrap();
    }
    let output = Command::new(env!("CARGO_BIN_EXE_sanitize-check"))
        .arg(&fixture.0)
        .env("LC_ALL", "sv_SE.UTF-8")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stderr.is_empty());
    let stdout = String::from_utf8(output.stdout).unwrap();
    let hits: Vec<_> = stdout
        .lines()
        .filter_map(|line| line.strip_suffix(":1: home_path"))
        .collect();
    assert_eq!(
        hits,
        [
            "A.txt",
            "Z.txt",
            "_dir.txt",
            "a.txt",
            "ä.txt",
            "\u{e000}.txt",
            "😀.txt"
        ]
    );
    assert!(stdout.ends_with("SANITIZE FAIL (14 hits)\n"));
}

#[test]
fn manifest_detects_a_byte_change_without_rewriting_the_record() {
    let fixture = Fixture::new("manifest");
    let file = fixture.0.join("leaf");
    fs::write(&file, [0, 255]).unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_package-manifest"))
            .args(args)
            .arg(&fixture.0)
            .output()
            .unwrap()
    };
    assert_eq!(run(&[]).stdout, b"MANIFEST written (1 files)\n");
    let record = fixture.0.join("PACKAGE_MANIFEST.json");
    let before = fs::read(&record).unwrap();
    assert_eq!(run(&["--check"]).stdout, b"MANIFEST OK (1 files)\n");
    fs::write(&file, [0, 254]).unwrap();
    let result = run(&["--check"]);
    assert_eq!(result.status.code(), Some(1));
    assert_eq!(result.stdout, b"MANIFEST MISMATCH: leaf\n");
    assert!(result.stderr.is_empty());
    assert_eq!(fs::read(record).unwrap(), before);
}
