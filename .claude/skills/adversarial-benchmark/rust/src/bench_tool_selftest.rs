//! The original's `--self-test` (P1..P9): the classification rules on a fixed record, the refusal of malformed pin
//! records (written to a scratch file and read back) and the shipped pin file, each printed as `  [PASS] name` or
//! `  [FAIL] name detail`.

use crate::bench_tool_pin::{
    classify, default_pin_path, is_pin_error, load_pin, Classification, DEFAULT_TOOL, RC_ABSENT,
    RC_OK,
};
use crate::campaign_record::{record_path, record_text};
use crate::dataset_prep::Console;
use crate::guidellm::Failure;
use crate::pyfs;
use agent_runtime_support::json::wire::Record;
use std::path::PathBuf;

fn text(value: &str) -> Record {
    record_text(value)
}

fn object(entries: &[(&str, Record)]) -> Record {
    let mut map = Record::Object(Vec::new());
    for (key, value) in entries {
        map.set(key, value.clone());
    }
    map
}

fn digests(items: &[&str]) -> Record {
    Record::Array(items.iter().map(|item| text(item)).collect())
}

fn is_digest(classification: &Classification, expected: &str) -> bool {
    classification.observed_digest.as_deref() == Some(expected)
}

struct Report<'a> {
    console: &'a mut dyn Console,
    failures: Vec<String>,
}

impl Report<'_> {
    /// `check(name, condition, detail="")`.
    fn check(&mut self, name: &str, condition: bool, detail: &str) -> Result<(), Failure> {
        if condition {
            self.console.print(&format!("  [PASS] {name}"))
        } else {
            self.failures.push(name.to_string());
            self.console.print(&format!("  [FAIL] {name} {detail}"))
        }
    }
}

fn classified(entry: &Record, observed: &Record) -> Result<Classification, Failure> {
    classify(entry, observed)
}

/// The scratch file of the P7 checks: `$TMPDIR` (or `/tmp`) and `_pin_selftest.json`.
fn scratch_pin_path() -> PathBuf {
    PathBuf::from(std::env::var_os("TMPDIR").unwrap_or_else(|| "/tmp".into()))
        .join("_pin_selftest.json")
}

/// `_self_test()`: the exit status, 0 when every check passed.
pub fn self_test(console: &mut dyn Console) -> Result<i32, Failure> {
    let mut report = Report {
        console,
        failures: Vec::new(),
    };
    let entry = object(&[
        ("version", text("0.7.3")),
        ("image_ref", text("example/tool:v1")),
        ("digest_source", text("measured(x)")),
        ("index_digest", text("sha256:aaa")),
        (
            "platform_digests",
            object(&[
                ("linux/arm64", text("sha256:bbb")),
                ("linux/amd64", text("sha256:ccc")),
            ]),
        ),
    ]);

    let result = classified(&entry, &Record::Null)?;
    report.check(
        "P1 이미지 부재 → RC_ABSENT(자동 pull ✗)",
        result.resolution.code() == RC_ABSENT && result.observed_digest.is_none(),
        "",
    )?;

    let result = classified(&entry, &digests(&["example/tool@sha256:aaa"]))?;
    report.check(
        "P2 인덱스 digest 일치 → OK·기록일치",
        result.resolution.code() == RC_OK
            && is_digest(&result, "sha256:aaa")
            && result.matches_record == Some(true),
        "",
    )?;

    let result = classified(&entry, &digests(&["example/tool@sha256:bbb"]))?;
    report.check(
        "P3 플랫폼(arm64) digest 일치 → OK",
        result.resolution.code() == RC_OK && is_digest(&result, "sha256:bbb"),
        "",
    )?;

    let result = classified(&entry, &digests(&["example/tool@sha256:ccc"]))?;
    report.check(
        "P4 다른 플랫폼(amd64) digest 도 기록 안이면 일치(아키텍처는 docker 가 강제한다)",
        result.resolution.code() == RC_OK && result.matches_record == Some(true),
        "",
    )?;

    let result = classified(&entry, &digests(&["example/tool@sha256:dead"]))?;
    report.check(
        "P5 ★기록 밖 digest 도 **막지 않는다** — 관측을 그대로 싣고 불일치를 표시한다(버전 갱신이 하네스 수정을 부르지 않는다)",
        result.resolution.code() == RC_OK
            && is_digest(&result, "sha256:dead")
            && result.matches_record == Some(false),
        "",
    )?;

    let result = classified(&entry, &digests(&[]))?;
    report.check(
        "P6 RepoDigests 가 비면 관측 digest 는 없음(로컬 빌드 등) — 그 사실만 남는다",
        result.resolution.code() == RC_OK
            && result.observed_digest.is_none()
            && result.matches_record == Some(false),
        "",
    )?;

    let bare = object(&[("image_ref", text("x")), ("version", text("9"))]);
    let result = classified(&bare, &digests(&["x@sha256:zzz"]))?;
    report.check(
        "P6b 기록에 digest 가 아예 없으면 대조 자체가 성립하지 않는다(None)",
        result.matches_record.is_none(),
        "",
    )?;

    let broken_records: [(Record, &str); 3] = [
        (object(&[("tools", object(&[]))]), "도구"),
        (
            object(&[(
                "tools",
                object(&[("t", object(&[("versions", object(&[]))]))]),
            )]),
            "비었다",
        ),
        (
            object(&[(
                "tools",
                object(&[(
                    "t",
                    object(&[(
                        "versions",
                        object(&[(
                            "1",
                            object(&[("image_ref", text("a")), ("index_digest", text("x"))]),
                        )]),
                    )]),
                )]),
            )]),
            "sha256:",
        ),
    ];
    for (broken, fragment) in &broken_records {
        let path = scratch_pin_path();
        let name = format!("P7 불량 핀 거부({fragment})");
        let document = crate::repeat_api_cli::ascii_record(broken)?;
        pyfs::write_text(&path, &document)?;
        match load_pin(&record_path(&path), &text("t"), &text("1")) {
            Err(failure) if is_pin_error(&failure) => {
                let shown = failure.message();
                report.check(
                    &name,
                    failure.message().contains(fragment),
                    &format!(
                        "(실제 {})",
                        agent_runtime_support::repr_text::exact::repr_str(&shown)
                    ),
                )?;
            }
            Err(failure) => return Err(failure),
            Ok(_) => report.check(&name, false, "(예외가 나지 않았다)")?,
        }
        pyfs::unlink(&path)?;
    }

    let shipped = record_path(&default_pin_path());
    // P8 (rebaselined 2026-12-08 · plan_26120817 D7): the shipped record has no default version. An undeclared
    // version is refused, and a recorded row satisfies the schema when it is named.
    match load_pin(&shipped, &text(DEFAULT_TOOL), &Record::Null) {
        Ok(_) => report.check(
            "P8 버전 미선언은 기본값 없이 fail-closed",
            false,
            "(예외가 나지 않았다)",
        )?,
        Err(failure) if is_pin_error(&failure) => report.check(
            "P8 버전 미선언은 기본값 없이 fail-closed",
            failure.message().contains("기본 버전은 없다"),
            &format!("({})", failure.message()),
        )?,
        Err(failure) => return Err(failure),
    }
    use crate::report_support::ReportValue;
    let recorded = crate::guidellm_release::load_record(&default_pin_path())?;
    let first = match recorded
        .required("tools")?
        .required(DEFAULT_TOOL)?
        .required("versions")?
    {
        Record::Object(rows) => rows.first().map(|(key, _)| Record::String(key.clone())),
        _ => None,
    }
    .unwrap_or(Record::Null);
    match load_pin(&shipped, &text(DEFAULT_TOOL), &first) {
        Ok(real) => {
            let image_is_ghcr = matches!(
                real.get("image_ref"),
                Some(Record::String(image)) if image.code_points().take(8).eq("ghcr.io/".chars().map(u32::from))
            );
            let versioned = real.get("version").is_some_and(Record::is_truthy);
            report.check(
                "P8b 배포 기록의 버전 행이 스키마를 만족한다",
                image_is_ghcr && versioned,
                "",
            )?;
        }
        Err(failure) if is_pin_error(&failure) => report.check(
            "P8b 배포 기록의 버전 행이 스키마를 만족한다",
            false,
            &format!("({})", failure.message()),
        )?,
        Err(failure) => return Err(failure),
    }
    match load_pin(&shipped, &text(DEFAULT_TOOL), &text("99.99.99")) {
        Ok(_) => report.check(
            "P9 스테이징하지 않은 버전 요청은 fail-loud",
            false,
            "(예외가 나지 않았다)",
        )?,
        Err(failure) if is_pin_error(&failure) => report.check(
            "P9 스테이징하지 않은 버전 요청은 fail-loud",
            failure.message().contains("스테이징하라"),
            "",
        )?,
        Err(failure) => return Err(failure),
    }

    if !report.failures.is_empty() {
        let names: Vec<Record> = report.failures.iter().map(|name| text(name)).collect();
        let mut line = format!("[resolve_bench_tool --self-test] FAIL {} 건: ", names.len());
        line.push_str(&Record::Array(names).repr());
        line.push('\n');
        report.console.error(&line);
        return Ok(1);
    }
    report
        .console
        .print("[resolve_bench_tool --self-test] OK — P1~P9 전부 통과")?;
    Ok(0)
}
