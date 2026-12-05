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
use crate::model_config::{self, DEFAULT_NAS_HOST_ROOT};
use crate::model_dyn::{is_value_error, Message};
use crate::model_selftest;
use crate::operation_record::{self, display, text, Layout, Members, ObjectFields};
use crate::pyexpr::Res;
use agent_runtime_support::json::wire::Record;
use agent_runtime_support::json::wire::Text;
use std::collections::BTreeMap;

fn dumps(value: &Record) -> Res<Text<'static>> {
    operation_record::render(value, false, Layout::Pretty(2)).map_err(|error| {
        let message = error
            .wire_message()
            .into_utf8()
            .expect("JSON encoder diagnostics are UTF-8");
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
    pub stdout: Text<'static>,
    pub writes: Vec<Text<'static>>,
    pub stderr: Text<'static>,
}

impl Streams {
    /// `print(text)`: the text and then its newline, as two writes.
    pub fn print(&mut self, text: &Text<'static>) {
        self.stdout.push_text(text);
        self.stdout.push_str("\n");
        self.writes.push(text.clone());
        self.writes.push(Text::from("\n"));
    }

    /// `sys.stdout.write(text)`.
    pub fn write(&mut self, text: &Text<'static>) {
        self.stdout.push_text(text);
        self.writes.push(text.clone());
    }

    /// `print(text, file=sys.stderr)`.
    pub fn eprint(&mut self, text: &Text<'static>) {
        self.stderr.push_text(text);
        self.stderr.push_str("\n");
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
        streams.stderr.push_text(&failure.wire_message());
    }
    streams.stderr.push_str("\n");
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
                vec![Text::from(stdout.clone())]
            };
            Err(Run {
                status,
                stdout: stdout.into(),
                stderr,
                writes,
            })
        }
    }
}

fn text_value(values: &BTreeMap<&'static str, Value>, dest: &str) -> Option<Text<'static>> {
    match values.get(dest) {
        Some(Value::Text(text)) => Some(crate::cliparse::argument_text(text)),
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
                Some("/app/models 매핑 호스트 NAS 루트 (기본 /mnt/models)"),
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
    let path = text_value(&values, "path").filter(|path| !path.is_empty());
    let Some(path) = path else {
        let outcome = exit_with(
            &spec,
            terminal_width(columns),
            "path 는 필수다(--self-test 는 예외)",
        );
        return exited(outcome).expect_err("an error exit");
    };
    let mut streams = Streams::default();
    let nas_root =
        text_value(&values, "nas_root").unwrap_or_else(|| Text::from(DEFAULT_NAS_HOST_ROOT));
    let result = model_config::parse_at(&path, &nas_root, &Text::from("/app/models"));
    let result = match result {
        Ok(result) => result,
        Err(failure) if failure.kind() == ErrorKind::FileNotFound => {
            streams.eprint(
                &Message::new()
                    .lit("[parse_model_config] 중단: ")
                    .text(&failure.wire_message())
                    .done(),
            );
            return streams.finish(2);
        }
        Err(failure) if is_value_error(failure.kind()) => {
            streams.eprint(
                &Message::new()
                    .lit("[parse_model_config] 중단(해소 실패): ")
                    .text(&failure.wire_message())
                    .done(),
            );
            return streams.finish(2);
        }
        Err(failure) => return uncaught(streams, &failure),
    };
    let report = Record::Object(result.into_record(Record::String(text(&path))));
    if flag(&values, "json") {
        match dumps(&report) {
            Ok(text) => streams.print(&text),
            Err(failure) => return uncaught(streams, &failure),
        }
    } else if let Record::Object(result) = &report {
        for (key, value) in result.iter() {
            if key.as_str() == Some("warnings") {
                continue;
            }
            let mut line = (key).clone().into_owned();
            while line.code_points().count() < 28 {
                line.push_str(" ");
            }
            line.push_str(" ");
            line.push_text(&display(value));
            streams.print(&line);
        }
        if let Some(Record::Array(warnings)) = result.field("warnings") {
            if !warnings.is_empty() {
                streams.print(&Text::from("--- warnings ---"));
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
                Kind::Text,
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
    let local_count = |path: &Text<'static>| {
        (dependencies.parse)(&Record::String(text(path)))
            .map(|report| report.field("num_params").cloned().unwrap_or(Record::Null))
    };
    let compare = |repo: &Text<'static>, local: Option<&Record>| {
        model_card::external_report(
            local.unwrap_or(&Record::Null),
            &Record::String(text(repo)),
            &Record::Float(0.05),
            dependencies.fetch,
        )
    };
    crosscheck_with_count(args, columns, local_count, compare)
}

fn crosscheck_with_count<C>(
    args: &[std::ffi::OsString],
    columns: Option<&str>,
    local_count: impl FnOnce(&Text<'static>) -> Res<C>,
    compare: impl FnOnce(&Text<'static>, Option<&C>) -> Res<ExternalReport>,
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
            streams.eprint(&Text::from(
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

    let Some(path) = text_value(&values, "path").filter(|path| !path.is_empty()) else {
        streams.eprint(&Text::from(
            "[crosscheck] STOP: managed 모드는 모델 디렉토리 경로 필수(또는 --ephemeral-estimate)",
        ));
        return streams.finish(3);
    };
    let count = repo.as_ref().map(|_| local_count(&path)).transpose();
    if let Err(failure) = &count {
        streams.eprint(
            &Message::new()
                .lit("[crosscheck] STOP: num_params 재측정 실패(")
                .text(&failure.wire_message())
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
                repo: Record::String(text(&repo)),
                note: Record::String(failure.wire_message()),
            }),
            Ok(count) => Ok(ExternalCheck::Compared {
                report: compare(&repo, count.as_ref())?,
                repo: Record::String(text(&repo)),
            }),
        }
    }) {
        Ok(report) => report,
        Err(failure) if failure.kind() == ErrorKind::FileNotFound => {
            streams.eprint(
                &Message::new()
                    .lit("[crosscheck] STOP: ")
                    .text(&failure.wire_message())
                    .done(),
            );
            return streams.finish(3);
        }
        Err(failure) => return uncaught(streams, &failure),
    };
    let mismatch = report.verdict() == Verdict::Mismatch;
    let rendered = if as_json {
        dumps(&Record::Object(report.wire(Record::String(text(&path)))))
    } else {
        Ok(report.human())
    };
    match rendered {
        Ok(text) => streams.print(&text),
        Err(failure) => return uncaught(streams, &failure),
    }
    streams.finish(if mismatch { 2 } else { 0 })
}

fn print_ephemeral(
    mut streams: Streams,
    repo: Text<'static>,
    report: &ExternalReport,
    as_json: bool,
) -> Run {
    let verdict = report.verdict();
    if as_json {
        match dumps(&Record::Object(report.wire(Record::String(text(&repo))))) {
            Ok(text) => streams.print(&text),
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
    fetch: impl FnOnce(&Text<'static>) -> Res<model_card::HfLookup>,
) -> Run {
    let local_count = |path: &Text<'static>| {
        model_config::parse_at(
            path,
            &Text::from(DEFAULT_NAS_HOST_ROOT),
            &Text::from("/app/models"),
        )
        .map(|report| report.num_params)
    };
    let compare = |repo: &Text<'static>, local: Option<&Option<_>>| {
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
        (
            run.status,
            run.stdout.as_str().map(str::to_owned).expect("text"),
            run.stderr.as_str().map(str::to_owned).expect("text"),
        )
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
