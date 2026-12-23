//! CLI failure, authority, and self-test contracts for roofline and verdict_rule.

#[path = "common.rs"]
mod common;

use common::{command, roofline_inputs};
use std::process::Stdio;

#[test]
fn a_malformed_manifest_ends_with_a_parser_error_and_never_hangs() {
    let dir = roofline_inputs();
    let manifest = dir.join("extra2/hang.yaml");
    assert_eq!(
        std::fs::read(&manifest).unwrap(),
        b"gpu_model: [}\n",
        "the 14-byte manifest of the independent report"
    );
    let mut child = command(
        env!("CARGO_BIN_EXE_roofline"),
        None,
        &[
            "--model-path".to_string(),
            dir.join("extra2/dense").to_str().unwrap().into(),
            "--manifest".into(),
            manifest.to_str().unwrap().into(),
            "--bandwidth-gbps".into(),
            "273".into(),
        ],
    )
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .spawn()
    .expect("spawn");
    let started = std::time::Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().expect("wait") {
            break status;
        }
        assert!(
            started.elapsed() < std::time::Duration::from_secs(10),
            "the process did not end"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    assert_eq!(status.code(), Some(2));
    let mut stderr = String::new();
    std::io::Read::read_to_string(&mut child.stderr.take().unwrap(), &mut stderr).unwrap();
    assert!(stderr.contains("manifest 파싱 실패("), "{stderr}");
    assert!(stderr.contains("YAMLError:"), "{stderr}");
    assert!(stderr.contains("at line 1 column 13"), "{stderr}");
}

#[test]
fn self_test_passes_and_prints_its_transcript_line() {
    let output = command(
        env!("CARGO_BIN_EXE_verdict_rule"),
        None,
        &["--self-test".to_string()],
    )
    .stdin(Stdio::null())
    .output()
    .expect("run");
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "[verdict --self-test] OK — T1~T23 전부 통과(공허 PASS 경로 부재 + explore 밸런스=서술 + spec 축 SPEC_ACCEPT_LEN_MISSING 단언 포함)\n"
    );
}

#[test]
fn authority_check_replaces_the_broad_search_snippet() {
    let dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("authority_{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("scratch");
    let run = |name: &str, text: &str| {
        let path = dir.join(name);
        std::fs::write(&path, text).expect("state file");
        let output = command(
            env!("CARGO_BIN_EXE_verdict_rule"),
            None,
            &[
                "authority-check".to_string(),
                "--state".to_string(),
                path.to_str().unwrap().to_string(),
            ],
        )
        .stdin(Stdio::null())
        .output()
        .expect("run");
        (
            output.status.code(),
            String::from_utf8_lossy(&output.stdout).into_owned(),
            String::from_utf8_lossy(&output.stderr).into_owned(),
        )
    };
    assert_eq!(
        run("ok.json", r#"{"rubric_authority": "explore"}"#),
        (Some(0), "explore\n".into(), String::new())
    );
    let (code, out, err) = run("bad.json", r#"{"rubric_authority": "bad"}"#);
    assert_eq!((code, out.as_str()), (Some(2), ""));
    assert_eq!(err, "[broad_search] ERROR 상태 파일의 rubric_authority='bad' 가 없거나 값역 weak|explicit|explore 밖이다 — 권한 없이 판정하지 않는다(기본값을 넣지 않는다)\n");
    assert_eq!(run("empty.json", "{}").0, Some(2));
    assert_eq!(
        run("null.json", "null").0,
        Some(2),
        "a falsy document is read as {{}}"
    );
    assert_eq!(
        run("list.json", "[1]").0,
        Some(1),
        "a list has no get: uncaught exception"
    );
    assert_eq!(run("broken.json", "{bad").0, Some(1));
}
