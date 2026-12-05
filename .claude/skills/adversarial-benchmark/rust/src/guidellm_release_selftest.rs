//! The original's `--self-test` (T1..T9): the tag reader, the image reference, a latest-release resolution through a
//! built-in stand-in for the network, a record merge on a scratch file, and the shape of the shipped pin record, each
//! printed as `  [PASS] name` or `  [FAIL] name detail`.
use crate::error::ErrorKind;

use crate::dataset_prep::Console;
use crate::guidellm::Failure;
use crate::guidellm_release::{
    default_record_path, fetch_latest, image_ref, is_os_error, is_value_error, load_record,
    merge_record, resolution, version_from_tag, ReleaseRequest, ReleaseTransport, REPO_DEFAULT,
};
use crate::pyfs;
use crate::repeat_api_cli::ascii_record;
use crate::report_support::ReportValue;
use crate::wire_text::{os_text, wire_text, WireText, WireTextExt as _};
use agent_runtime_support::json::wire::Record;
use std::io::{Cursor, Read};

fn object(entries: &[(&str, Record)]) -> Record {
    Record::object(entries.iter().cloned())
}

/// The stand-in for the opener of the original's T5: answers one fixed document.
struct FixedRelease(String);

impl ReleaseTransport for FixedRelease {
    fn open(&self, _request: &ReleaseRequest) -> Result<Box<dyn Read>, Failure> {
        Ok(Box::new(Cursor::new(self.0.clone().into_bytes())))
    }
}

struct Report<'a> {
    console: &'a mut dyn Console,
    failures: Vec<String>,
}

impl Report<'_> {
    /// `check(name, condition, detail="")`.
    fn check(&mut self, name: &str, condition: bool, detail: &str) -> Result<(), Failure> {
        if condition {
            self.console.print(&wire_text(&format!("  [PASS] {name}")))
        } else {
            self.failures.push(name.to_string());
            self.console
                .print(&wire_text(&format!("  [FAIL] {name} {detail}")))
        }
    }
}

/// A scratch folder under `$TMPDIR` (or `/tmp`), removed with everything in it when dropped
/// (`tempfile.TemporaryDirectory`).
struct ScratchFolder(std::path::PathBuf);

impl ScratchFolder {
    fn create() -> Result<ScratchFolder, Failure> {
        static COUNTER: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let base = std::env::temp_dir();
        loop {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |elapsed| elapsed.subsec_nanos());
            let serial = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let candidate = base.join(format!("tmp{:x}{:x}{serial:x}", std::process::id(), nanos));
            match std::fs::create_dir(&candidate) {
                Ok(()) => return Ok(ScratchFolder(candidate)),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => {
                    return Err(Failure::builtin(
                        crate::pyfs::os_error_kind(&error),
                        &error.to_string(),
                    ))
                }
            }
        }
    }

    fn file(&self, name: &str) -> WireText {
        os_text(std::os::unix::ffi::OsStrExt::as_bytes(
            self.0.join(name).as_os_str(),
        ))
    }
}

impl Drop for ScratchFolder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// T9: the shipped record has the shape the merge relies on. Exceptions the original catches (`OSError`, `ValueError`,
/// `KeyError`, `TypeError`) fail the check with their text; others end the self-test.
fn shipped_record_shape() -> Result<(bool, String), Failure> {
    let outcome = (|| -> Result<bool, Failure> {
        let record = load_record(&default_record_path())?;
        let tools = record.required("tools")?;
        let guidellm = tools.required("guidellm")?;
        let Some(Record::Object(versions)) = guidellm.checked_field("versions")? else {
            return Ok(false);
        };
        let default = guidellm.get_or_null("default_version")?;
        if matches!(default, Record::Array(_) | Record::Object(_)) {
            return Err(Failure::builtin(
                ErrorKind::TypeError,
                &format!("unhashable type: '{}'", default.type_name()),
            ));
        }
        Ok(default.text().is_some_and(|name| {
            versions
                .iter()
                .any(|(key, _)| key.code_points().eq(name.code_points()))
        }))
    })();
    match outcome {
        Ok(found) => Ok((found, String::new())),
        Err(failure)
            if is_os_error(&failure)
                || is_value_error(&failure)
                || matches!(
                    failure,
                    Failure::Builtin(ErrorKind::KeyError | ErrorKind::TypeError, _)
                ) =>
        {
            Ok((
                false,
                format!("({})", failure.message().to_utf8().unwrap_or_default()),
            ))
        }
        Err(failure) => Err(failure),
    }
}

/// `_self_test()`: the exit status, 0 when every check passed.
pub fn self_test(console: &mut dyn Console) -> Result<i32, Failure> {
    let mut report = Report {
        console,
        failures: Vec::new(),
    };
    let default_repo = Record::string(REPO_DEFAULT);

    report.check(
        "T1 태그 v0.7.3 → 0.7.3",
        version_from_tag(&Record::string("v0.7.3")).is_ok_and(|v| v.matches_text("0.7.3")),
        "",
    )?;
    report.check(
        "T2 v 없는 태그도 읽는다",
        version_from_tag(&Record::string("0.8.0")).is_ok_and(|v| v.matches_text("0.8.0")),
        "",
    )?;
    for bad in [
        Record::string(""),
        Record::Null,
        Record::string("release-candidate"),
        Record::string("v"),
        Record::string("latest"),
    ] {
        let name = format!("T3 형태가 아니면 거부({})", bad.repr());
        match version_from_tag(&bad) {
            Ok(_) => report.check(&name, false, "(예외가 나지 않았다)")?,
            Err(failure)
                if is_value_error(&failure)
                    || matches!(failure, Failure::Builtin(ErrorKind::TypeError, _)) =>
            {
                report.check(&name, true, "")?;
            }
            Err(failure) => return Err(failure),
        }
    }
    report.check(
        "T4 이미지 참조 조립",
        image_ref(&Record::string("0.7.3"), &default_repo)
            .matches_text("ghcr.io/vllm-project/guidellm:v0.7.3"),
        "",
    )?;

    // The latest release is read from the answer only (never guessed); the network is replaced by a fixed answer.
    let release = fetch_latest(
        &default_repo,
        &FixedRelease(
            "{\"tag_name\": \"v0.9.1\", \"published_at\": \"2026-08-30T12:00:00Z\"}".to_string(),
        ),
    )?;
    let tag = release.required("tag_name")?;
    let published = release.get_or_null("published_at")?;
    let res = resolution(
        &Record::from_text(version_from_tag(tag)?),
        &Record::string("measured(GitHub Releases latest)"),
        &default_repo,
        published,
    );
    let field = |record: &Record, key: &str| record.get(key).cloned().unwrap_or(Record::Null);
    report.check(
        "T5 최신 릴리즈 해소 → 버전·이미지·출처",
        field(&res, "version").text_is("0.9.1")
            && field(&res, "image_ref")
                .text()
                .and_then(|text| text.as_str())
                .is_some_and(|text| text.ends_with(":v0.9.1"))
            && field(&res, "published_utc").text_is("2026-08-30T12:00:00Z")
            && field(&res, "version_source")
                .text()
                .and_then(|text| text.as_str())
                .is_some_and(|text| text.starts_with("measured(")),
        "",
    )?;
    let declared = resolution(
        &Record::string("0.7.3"),
        &Record::string("declared(--version)"),
        &default_repo,
        &Record::Null,
    );
    report.check(
        "T6 선언 override 는 출처가 declared 다",
        field(&declared, "version_source").text_is("declared(--version)")
            && matches!(field(&declared, "published_utc"), Record::Null),
        "",
    )?;

    // The merge keeps what the record already holds.
    {
        let folder = ScratchFolder::create()?;
        let path = folder.file("rec.json");
        let start = object(&[
            ("schema_version", Record::int(1)),
            (
                "tools",
                object(&[(
                    "guidellm",
                    object(&[(
                        "versions",
                        object(&[(
                            "0.7.3",
                            object(&[
                                ("image_ref", Record::string("ghcr.io/x:v0.7.3")),
                                ("index_digest", Record::string("sha256:old")),
                            ]),
                        )]),
                    )]),
                )]),
            ),
        ]);
        let initial = ascii_record(&start)?;
        pyfs::write_bytes(&path, initial.as_bytes())?;
        merge_record(
            &Record::from_text(path.clone()),
            &res,
            &Record::string("sha256:new"),
        )?;
        let document = load_record(&path)?;
        let guidellm = document.required("tools")?.required("guidellm")?;
        let versions = guidellm.required("versions")?;
        report.check(
            "T7 기록 병합이 옛 버전을 지우지 않는다",
            versions.checked_field("0.7.3")?.is_some()
                && versions.checked_field("0.9.1")?.is_some(),
            "",
        )?;
        let default_version = guidellm.required("default_version")?;
        let digest = versions.required("0.9.1")?.required("index_digest")?;
        report.check(
            "T8 새 기본 버전과 digest 가 기록된다",
            default_version.text_is("0.9.1") && digest.text_is("sha256:new"),
            "",
        )?;
    }

    let (shaped, detail) = shipped_record_shape()?;
    report.check(
        "T9 배포 기록이 versions/default_version 형태다",
        shaped,
        &detail,
    )?;

    if report.failures.is_empty() {
        report.console.print(&wire_text(
            "[resolve_guidellm --self-test] OK — T1~T9 전부 통과",
        ))?;
        Ok(0)
    } else {
        let listed = Record::Array(
            report
                .failures
                .iter()
                .map(|name| Record::string(name))
                .collect(),
        );
        let message = format!(
            "[resolve_guidellm --self-test] FAIL {} 건: {}\n",
            report.failures.len(),
            listed.repr()
        );
        report.console.error(&wire_text(&message));
        Ok(1)
    }
}
