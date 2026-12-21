//! The two command lines (`parse_model_config.py`, `crosscheck_model_card.py`) as functions from arguments to status and
//! stream text. Program names in usage and help are the original `.py` names. An exception nothing handles ends the run with the
//! whole `Class: message` block of Python's report on standard error (the interpreter's frames are not reproduced), status 1.

use crate::cli::Run;
use crate::cliparse::{
    exit_with, parse as parse_arguments, terminal_width, Kind, Opt, Outcome, Positional, Spec,
    Value,
};
use crate::error::{Error, ErrorKind};
use crate::model_card::{
    self, with_commas, ExternalCheck, ExternalReport, Fetch, Origin, Verdict, HF_API_BASE,
};
use crate::model_config;
use crate::model_dyn::{is_value_error, Message};
use crate::model_selftest;
use crate::operation_record::{self, display, Layout, Members, ObjectFields};
use crate::pyexpr::Res;
use agent_runtime_support::json::wire::Record;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

fn dumps(value: &Record) -> Res<Vec<u8>> {
    operation_record::render_os(value, Layout::Pretty(2)).map_err(|error| {
        let message = error.message();
        let prefix = format!("{}: ", error.class());
        Error::new(
            error.kind(),
            message.strip_prefix(&prefix).unwrap_or(&message),
        )
    })
}

/// What the program printed and ended with, built the way `print` and `sys.stderr.write` produce it.
#[derive(Default)]
pub struct Streams {
    pub stdout: String,
    pub writes: Vec<Vec<u8>>,
    pub stderr: String,
}

impl Streams {
    /// `print(text)`: the text and then its newline, as two writes.
    pub fn print(&mut self, text: &str) {
        self.stdout.push_str(text);
        self.stdout.push('\n');
        self.writes.push(text.as_bytes().to_vec());
        self.writes.push(b"\n".to_vec());
    }

    pub(crate) fn print_bytes(&mut self, bytes: Vec<u8>) {
        self.stdout.push_str(&String::from_utf8_lossy(&bytes));
        self.stdout.push('\n');
        self.writes.push(bytes);
        self.writes.push(b"\n".to_vec());
    }

    pub(crate) fn print_path(&mut self, prefix: &str, path: &std::path::Path) {
        let mut line = prefix.as_bytes().to_vec();
        line.extend_from_slice(path.as_os_str().as_encoded_bytes());
        self.print_bytes(line);
    }

    /// `sys.stdout.write(text)`.
    pub fn write(&mut self, text: &str) {
        self.stdout.push_str(text);
        self.writes.push(text.as_bytes().to_vec());
    }

    /// `print(text, file=sys.stderr)`.
    pub fn eprint(&mut self, text: &str) {
        self.stderr.push_str(text);
        self.stderr.push('\n');
    }

    pub fn finish(self, status: i32) -> Run {
        Run {
            status,
            stdout: self.stdout,
            stderr: self.stderr,
            writes: self.writes,
        }
    }
}

/// The name Python prints for an exception class in a traceback.
fn qualified(error: &Error) -> &str {
    let kind = match error.kind() {
        kind @ ErrorKind::External(label) => ErrorKind::from_class(label).unwrap_or(kind),
        kind => kind,
    };
    match kind {
        ErrorKind::JsonDecode => "json.decoder.JSONDecodeError",
        ErrorKind::BinaryLayout => "struct.error",
        ErrorKind::InvalidUrl => "http.client.InvalidURL",
        ErrorKind::IncompleteRead => "http.client.IncompleteRead",
        _ => error.class(),
    }
}

/// The end of a run that raised an exception nothing handles: the complete final `Class: message` block of Python's report,
/// whatever the message holds (several lines included), qualified as the interpreter qualifies it. The interpreter's own
/// frames are not reproduced and no stand-in line is written for them; the rest of the report is the standard error as it is.
pub fn uncaught(mut streams: Streams, failure: &Error) -> Run {
    streams.stderr.push_str(qualified(failure));
    if !failure.message().is_empty() {
        streams.stderr.push_str(": ");
        streams.stderr.push_str(&failure.message());
    }
    streams.stderr.push('\n');
    streams.finish(1)
}

fn opt(
    flags: &'static [&'static str],
    dest: &'static str,
    kind: Kind,
    help: Option<&'static str>,
) -> Opt {
    Opt {
        flags,
        dest,
        kind,
        help,
        required: false,
        group: None,
    }
}

fn exited(outcome: Outcome) -> Result<BTreeMap<&'static str, Value>, Run> {
    match outcome {
        Outcome::Values(values) => Ok(values),
        Outcome::Exit {
            status,
            stdout,
            stderr,
        } => {
            let writes = if stdout.is_empty() {
                Vec::new()
            } else {
                vec![stdout.as_bytes().to_vec()]
            };
            Err(Run {
                status,
                stdout,
                stderr,
                writes,
            })
        }
    }
}

fn text_value(values: &BTreeMap<&'static str, Value>, dest: &str) -> Option<String> {
    match values.get(dest) {
        Some(Value::Utf8(text)) => Some(text.clone()),
        _ => None,
    }
}

fn path_value(values: &BTreeMap<&'static str, Value>, dest: &str) -> Option<PathBuf> {
    match values.get(dest) {
        Some(Value::Text(path)) => Some(PathBuf::from(path)),
        _ => None,
    }
}

fn flag(values: &BTreeMap<&'static str, Value>, dest: &str) -> bool {
    matches!(values.get(dest), Some(Value::Flag))
}

// ── parse_model_config ──────────────────────────────────────────────────────────────────────────

fn parse_spec() -> Spec {
    Spec {
        prog: "parse_model_config.sh",
        description: "config.json 결정론 파서 (vllm-recipe-explorer)",
        options: vec![
            opt(&["-h", "--help"], "help", Kind::Help, None),
            opt(
                &["--self-test"],
                "self_test",
                Kind::Flag,
                Some("하이브리드 KV·MXFP4 헤더/교차검증 회귀(모델/하드웨어/네트워크 불요)"),
            ),
            opt(
                &["--nas-root"],
                "nas_root",
                Kind::Text,
                Some("/app/models 매핑 호스트 NAS 루트 = 노드 manifest nas_model_path (기본값 없음 · 컨테이너 경로면 필수)"),
            ),
            opt(&["--json"], "json", Kind::Flag, Some("JSON 으로 출력")),
        ],
        group_required: false,
        positional: Some(Positional {
            dest: "path",
            help: Some("모델 경로 (/app/models/<Org>/<Name> 또는 호스트 경로)"),
        }),
    }
}

/// `parse_model_config.py ...`: `_main(argv)`.
pub fn parse_main(args: &[std::ffi::OsString], columns: Option<&str>) -> Run {
    let spec = parse_spec();
    let values = match exited(parse_arguments(&spec, args, columns)) {
        Ok(values) => values,
        Err(run) => return run,
    };
    if flag(&values, "self_test") {
        return model_selftest::parse_self_test();
    }
    let path = path_value(&values, "path").filter(|path| !path.as_os_str().is_empty());
    let Some(path) = path else {
        let outcome = exit_with(
            &spec,
            terminal_width(columns),
            "path 는 필수다(--self-test 는 예외)",
        );
        return exited(outcome).expect_err("an error exit");
    };
    let mut streams = Streams::default();
    // No default root (plan_26120817 D12): a container path needs --nas-root (the node manifest's nas_model_path).
    let nas_root = path_value(&values, "nas_root");
    let result = model_config::parse_at(&path, nas_root.as_deref(), Path::new("/app/models"));
    let result = match result {
        Ok(result) => result,
        Err(failure) if failure.kind() == ErrorKind::FileNotFound => {
            streams.eprint(
                &Message::new()
                    .lit("[parse_model_config] 중단: ")
                    .text(&failure.message())
                    .done(),
            );
            return streams.finish(2);
        }
        Err(failure) if is_value_error(failure.kind()) => {
            streams.eprint(
                &Message::new()
                    .lit("[parse_model_config] 중단(해소 실패): ")
                    .text(&failure.message())
                    .done(),
            );
            return streams.finish(2);
        }
        Err(failure) => return uncaught(streams, &failure),
    };
    let report = Record::Object(result.into_record(crate::operation_record::path_value(&path)));
    if flag(&values, "json") {
        match dumps(&report) {
            Ok(bytes) => streams.print_bytes(bytes),
            Err(failure) => return uncaught(streams, &failure),
        }
    } else if let Record::Object(result) = &report {
        for (key, value) in result.iter() {
            if key.as_str() == Some("warnings") {
                continue;
            }
            let key = key.as_str().expect("model report field names are UTF-8");
            if matches!(key, "model_path_container" | "model_path_host" | "model_id") {
                let path = match crate::operation_record::os_operand(value) {
                    Ok(Some(path)) => path,
                    Err(failure) => return uncaught(streams, &failure),
                    Ok(None) => unreachable!("model report path fields are strings"),
                };
                let mut line = format!("{key:<28} ").into_bytes();
                line.extend_from_slice(path.as_encoded_bytes());
                streams.print_bytes(line);
            } else {
                streams.print(&format!("{key:<28} {}", display(value)));
            }
        }
        if let Some(Record::Array(warnings)) = result.field("warnings") {
            if !warnings.is_empty() {
                streams.print(&String::from("--- warnings ---"));
                for warning in warnings {
                    streams.print(&Message::new().lit("  ! ").record(warning).done());
                }
            }
        }
    }
    streams.finish(0)
}

// ── crosscheck_model_card ───────────────────────────────────────────────────────────────────────

fn crosscheck_spec() -> Spec {
    Spec {
        prog: "crosscheck_model_card.sh",
        description: "HF 원본 모델카드(번들 README) 교차검증 — config 단독파싱 함정 차단(결정론).",
        options: vec![
            opt(&["-h", "--help"], "help", Kind::Help, None),
            opt(
                &["--hf-repo-id"],
                "hf_repo_id",
                Kind::Utf8,
                Some("HF repo id(예 google/gemma-3-1b-it) — managed: 로컬 실측 이중검증. --ephemeral-estimate 와 함께 쓰면 그게 곧 repo_id."),
            ),
            opt(
                &["--ephemeral-estimate"],
                "ephemeral_estimate",
                Kind::Flag,
                Some("로컬 디렉토리 없이(다운로드 전) --hf-repo-id 만으로 외부 파라미터 총계 사전추정."),
            ),
            opt(&["--json"], "json", Kind::Flag, Some("JSON 출력")),
        ],
        group_required: false,
        positional: Some(Positional {
            dest: "path",
            help: Some("모델 디렉토리(호스트 경로 또는 /app/models/<Org>/<Name>) — managed 모드."),
        }),
    }
}

/// What the cross-check command line depends on: how `parse_model_config.parse(path)` is run and how the external total
/// is fetched. The real program uses the real ones; a self-test supplies stand-ins.
pub struct Dependencies<'a> {
    pub parse: &'a dyn Fn(&Record) -> Res<Members>,
    pub fetch: Fetch<'a>,
}

/// `crosscheck_model_card.py ...`: `main()`.
pub fn crosscheck_main(
    args: &[std::ffi::OsString],
    columns: Option<&str>,
    dependencies: &Dependencies<'_>,
) -> Run {
    let local_count = |path: &Path| {
        (dependencies.parse)(&crate::operation_record::path_value(path))
            .map(|report| report.field("num_params").cloned().unwrap_or(Record::Null))
    };
    let compare = |repo: &str, local: Option<&Record>| {
        model_card::external_report(
            local.unwrap_or(&Record::Null),
            &crate::operation_record::string(repo),
            &Record::Float(0.05),
            dependencies.fetch,
        )
    };
    crosscheck_with_count(args, columns, local_count, compare)
}

fn crosscheck_with_count<C>(
    args: &[std::ffi::OsString],
    columns: Option<&str>,
    local_count: impl FnOnce(&Path) -> Res<C>,
    compare: impl FnOnce(&str, Option<&C>) -> Res<ExternalReport>,
) -> Run {
    let spec = crosscheck_spec();
    let values = match exited(parse_arguments(&spec, args, columns)) {
        Ok(values) => values,
        Err(run) => return run,
    };
    let mut streams = Streams::default();
    let as_json = flag(&values, "json");
    let repo = text_value(&values, "hf_repo_id").filter(|repo| !repo.is_empty());
    if flag(&values, "ephemeral_estimate") {
        let Some(repo) = repo else {
            streams.eprint(&String::from(
                "[crosscheck] STOP: --ephemeral-estimate 는 --hf-repo-id 필수",
            ));
            return streams.finish(3);
        };
        let report = match compare(&repo, None) {
            Ok(report) => report,
            Err(failure) => return uncaught(streams, &failure),
        };
        return print_ephemeral(streams, repo, &report, as_json);
    }

    let Some(path) = path_value(&values, "path").filter(|path| !path.as_os_str().is_empty()) else {
        streams.eprint(&String::from(
            "[crosscheck] STOP: managed 모드는 모델 디렉토리 경로 필수(또는 --ephemeral-estimate)",
        ));
        return streams.finish(3);
    };
    let count = repo.as_ref().map(|_| local_count(&path)).transpose();
    if let Err(failure) = &count {
        streams.eprint(
            &Message::new()
                .lit("[crosscheck] STOP: num_params 재측정 실패(")
                .text(&failure.message())
                .lit(") — managed 대조 불성립")
                .done(),
        );
    }
    let report = match model_card::crosscheck_at(&path, || {
        let Some(repo) = repo else {
            return Ok(ExternalCheck::Skipped);
        };
        match count {
            Err(failure) => Ok(ExternalCheck::LocalParseFailed {
                repo: crate::operation_record::string(&repo),
                note: Record::String(failure.wire_message()),
            }),
            Ok(count) => Ok(ExternalCheck::Compared {
                report: compare(&repo, count.as_ref())?,
                repo: crate::operation_record::string(&repo),
            }),
        }
    }) {
        Ok(report) => report,
        Err(failure) if failure.kind() == ErrorKind::FileNotFound => {
            streams.eprint(
                &Message::new()
                    .lit("[crosscheck] STOP: ")
                    .text(&failure.message())
                    .done(),
            );
            return streams.finish(3);
        }
        Err(failure) => return uncaught(streams, &failure),
    };
    let mismatch = report.verdict() == Verdict::Mismatch;
    if as_json {
        match dumps(&Record::Object(
            report.wire(crate::operation_record::path_value(&path)),
        )) {
            Ok(bytes) => streams.print_bytes(bytes),
            Err(failure) => return uncaught(streams, &failure),
        }
    } else {
        streams.print_bytes(report.human_bytes());
    }
    streams.finish(if mismatch { 2 } else { 0 })
}

fn print_ephemeral(
    mut streams: Streams,
    repo: String,
    report: &ExternalReport,
    as_json: bool,
) -> Run {
    let verdict = report.verdict();
    if as_json {
        match dumps(&Record::Object(
            report.wire(crate::operation_record::string(&repo)),
        )) {
            Ok(bytes) => streams.print_bytes(bytes),
            Err(failure) => return uncaught(streams, &failure),
        }
    } else {
        streams.print(
            &Message::new()
                .lit("# ephemeral 사전추정: ")
                .text(&repo)
                .lit(" → ")
                .lit(verdict.text())
                .done(),
        );
        match report {
            ExternalReport::Ephemeral {
                total,
                estimated_gib,
                ..
            } => {
                let total = match with_commas(total) {
                    Ok(total) => total,
                    Err(failure) => return uncaught(streams, &failure),
                };
                streams.print(
                    &Message::new()
                        .lit("  파라미터 총계: ")
                        .text(&total)
                        .lit(" · 예상 가중치: ")
                        .record(&estimated_gib.map_or(Record::Null, Record::Float))
                        .lit(" GiB(dtype 혼합 시 근사)")
                        .done(),
                );
            }
            ExternalReport::Unavailable { reason, .. } => {
                streams.print(&Message::new().lit("  조회 실패: ").record(reason).done())
            }
            ExternalReport::Managed { .. } => {
                unreachable!("ephemeral requests have no local count")
            }
        }
    }
    streams.finish(if verdict == Verdict::Unavailable {
        4
    } else {
        0
    })
}

/// The real dependencies: the parsed model's exact count and the HF lookup at the default base.
pub fn crosscheck_main_real(args: &[std::ffi::OsString], columns: Option<&str>) -> Run {
    crosscheck_with_hf(args, columns, |repo| {
        model_card::fetch_hf_total(
            repo,
            &Record::Float(8.0),
            &Origin {
                api_base: HF_API_BASE,
            },
        )
    })
}

fn crosscheck_with_hf(
    args: &[std::ffi::OsString],
    columns: Option<&str>,
    fetch: impl FnOnce(&str) -> Res<model_card::HfLookup>,
) -> Run {
    let local_count = |path: &Path| {
        model_config::parse_at(
            path,
            None,
            Path::new("/app/models"),
        )
        .map(|report| report.num_params)
    };
    let compare = |repo: &str, local: Option<&Option<_>>| {
        model_card::compare_hf_total(fetch(repo)?, local.and_then(Option::as_ref))
    };
    crosscheck_with_count(args, columns, local_count, compare)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_hf_reports_match_the_fixture_wire_and_keep_the_local_count_authority() {
        use crate::model_card::hf_lookup_from_bytes;
        use crate::model_files::PrivateDirectory;

        let fixture = PrivateDirectory::create("card-report-").unwrap();
        let path = fixture.path();
        std::fs::write(
            path.join("config.json"),
            br#"{"torch_dtype":"bfloat16","architectures":["Example"],"max_position_embeddings":1000000}"#,
        )
        .unwrap();
        let header =
            br#"{"weight":{"dtype":"BF16","shape":[18446744073709551617],"data_offsets":[0,4]}}"#;
        let mut shard = (header.len() as u64).to_le_bytes().to_vec();
        shard.extend(header);
        std::fs::write(path.join("weights.safetensors"), shard).unwrap();

        let expected_count = Record::Integer("18446744073709551617".to_owned());
        let parse = |_: &Record| {
            let mut report = Members::new();
            report.set("num_params", expected_count.clone());
            Ok(report)
        };
        let model = path.to_str().unwrap();
        for body in [
            br#"{"safetensors":{"total":"18446744073709551617","parameters":{"BF16":"10","U8":2,"F32":0}}}"#.as_slice(),
            br#"{"safetensors":{"total":0,"parameters":{}}}"#,
            br#"{"safetensors":{"total":2,"parameters":{"BF16":0}}}"#,
            br#"{"safetensors":{"total":100,"parameters":"not a mapping"}}"#,
            br#"{"safetensors":{"total":100,"parameters":{"BF16":"bad count"}}}"#,
            br#"{"safetensors":{}}"#,
            br#"{"safetensors":{"total":[]}}"#,
            br#"{"safetensors":{"total":1e400}}"#,
            br#"[1]"#,
            b"\xff",
        ] {
            let fetch = |_: &Record| hf_lookup_from_bytes(body).map(model_card::HfLookup::wire);
            let dependencies = Dependencies { parse: &parse, fetch: &fetch };
            for (mode, format) in [
                (model, "--json"),
                (model, ""),
                ("--ephemeral-estimate", "--json"),
                ("--ephemeral-estimate", ""),
            ] {
                let args = [mode, "--hf-repo-id", "fixture/model", format]
                    .into_iter()
                    .filter(|arg| !arg.is_empty())
                    .map(std::ffi::OsString::from)
                    .collect::<Vec<_>>();
                let expected = crosscheck_main(&args, Some("80"), &dependencies);
                let actual = crosscheck_with_hf(&args, Some("80"), |_| hf_lookup_from_bytes(body));
                assert_eq!(actual.status, expected.status, "{mode} {format} {body:?}");
                assert_eq!(actual.stdout, expected.stdout, "{mode} {format} {body:?}");
                assert_eq!(actual.stderr, expected.stderr, "{mode} {format} {body:?}");
                assert_eq!(actual.writes, expected.writes, "{mode} {format} {body:?}");
            }
        }
    }

    #[test]
    fn hf_response_preserves_wide_parameter_counts() {
        use crate::model_card::hf_lookup_from_bytes;

        let lookup = hf_lookup_from_bytes(
            br#"{"safetensors":{"total":184467440737095516170,
                 "parameters":{"BF16":184467440737095516169,"U8":1}}}"#,
        )
        .unwrap();
        assert_eq!(
            crate::operation_record::render_line(&lookup.wire()).unwrap(),
            r#"{"ok": true, "total": 184467440737095516170, "parameters": {"BF16": 184467440737095516169, "U8": 1}}"#,
        );
    }

    fn report(class: &'static str, message: &str) -> (i32, String, String) {
        let run = uncaught(
            Streams::default(),
            &Error::new(crate::error::ErrorKind::External(class), message),
        );
        (run.status, run.stdout, run.stderr)
    }

    #[test]
    fn the_report_of_an_unhandled_exception_is_only_its_final_qualified_block() {
        // The message is kept whole, several lines included, and nothing but the block is written.
        assert_eq!(
            report("ValueError", "first line\n  second line\nthird"),
            (
                1,
                String::new(),
                "ValueError: first line\n  second line\nthird\n".to_string()
            )
        );
        // An empty message prints the class alone, as the interpreter does.
        assert_eq!(
            report("KeyboardInterrupt", ""),
            (1, String::new(), "KeyboardInterrupt\n".to_string())
        );
        // Classes the interpreter qualifies by module.
        assert_eq!(
            report(
                "JSONDecodeError",
                "Expecting value: line 1 column 1 (char 0)"
            )
            .2,
            "json.decoder.JSONDecodeError: Expecting value: line 1 column 1 (char 0)\n"
        );
        assert_eq!(
            report("error", "unpack requires a buffer of 8 bytes").2,
            "struct.error: unpack requires a buffer of 8 bytes\n"
        );
        assert_eq!(report("InvalidURL", "x").2, "http.client.InvalidURL: x\n");
        assert_eq!(
            report("IncompleteRead", "IncompleteRead(1 bytes read)").2,
            "http.client.IncompleteRead: IncompleteRead(1 bytes read)\n"
        );
        // Builtin classes keep their bare names.
        assert_eq!(
            report("AttributeError", "'list' object has no attribute 'get'").2,
            "AttributeError: 'list' object has no attribute 'get'\n"
        );
        // No header and no stand-in line for the frames.
        assert!(!report("OverflowError", "x").2.contains("Traceback"));
    }
}
