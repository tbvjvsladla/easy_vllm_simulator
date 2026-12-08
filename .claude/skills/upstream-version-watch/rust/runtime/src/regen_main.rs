//! `main()` of `regen_requirements.py` (lines 149-184) and its `--self-test` branch (`self_test`, lines 109-146).
//!
//! ```text
//! regen_requirements.sh [-h] (--from-wheel-url URL | --from-source-tag TAG | --use-installed | --self-test) [--source-repo OWNER/NAME]
//!                         [--ceiling-ledger PATH] [--resolved PATH] [-o OUT]
//! ```
//!
//! The command line is parsed (the mode group is required and exclusive), `--self-test` runs and returns, else the ceiling ledger is loaded (fail
//! closed), the requirements are read per build track (wheel METADATA, the installed METADATA, or the tag's `requirements/cuda.txt` with its `-r`
//! includes for the source-build track), [`crate::ceiling_ledger::filter`] filters them and judges every ledger entry, and only then is `OUT` opened for writing
//! (created or truncated in place, symbolic links followed, the name taken as given, `-` being a file called `-`); the file is written whole BEFORE
//! anything is printed, so a failing print leaves the finished file behind. The report lines go to standard output through the shared console
//! (a closed standard output ends with status 120 at exit; a strict ASCII profile fails the first non-ASCII line with its `UnicodeEncodeError`).
//!
//! Exit status: 0; 2 (argparse); 1 (an exception nothing handles, as a traceback, or a fail-closed refusal: an unreadable ledger, an
//! unreadable upstream declaration, an upstream line for a ledger package whose specifier cannot be read). A situation outside the named scope of the shared pieces is
//! [`Stop::Refused`] (status 70): an unsupported scheme or proxy, a lone surrogate in the output text, an unmodelled `PYTHONPATH`.
//!
//! The self-test is the source's own checks run on the native pieces: its mocks of `importlib.metadata` and `urlretrieve` become inputs of the
//! shared helpers (`identity_of`, `wheel_metadata_via` with a file copy), so the temporary directories it creates really exist and are removed.

use recipe_runtime::error::ErrorKind;

use crate::fetch_https::FetchEnvironment;
use crate::host::Sink;
use crate::http_direct::{Dial, PyException};
use crate::installed_dist::InstalledProfile;
use crate::main_cmd::{argument_error, intern, split_usage};
use crate::py_errors::{builtin, os_error_with_filename};
use crate::regen_flow::{
    identity_of, read_installed_metadata, read_wheel_metadata_text, wheel_metadata_via, FlowError,
    Stage,
};
use crate::regen_traceback::{report, PrintSite, Scheme, Site};
use crate::ceiling_ledger::{filter, resolved_record, write_resolved, Filtered, Ledger, LEDGER_RELATIVE};
use crate::requirements_rules::Metadata;
use crate::runtime_patch::StdioProfile;
use crate::tempdir::{with_temporary_directory, Provenance, TempBase};
use crate::thrown::Done;
use crate::torch_main::Refusal;
use crate::wheel_main::ascii_encode_error;
use crate::zip_archive::write_stored_archive;
use recipe_runtime::cliparse::parse;
use recipe_runtime::cliparse::{format_usage, terminal_width, Kind, Opt, Outcome, Spec, Value};
use std::collections::BTreeMap;
use std::os::unix::ffi::OsStrExt;

pub const PROGRAM: &str = "regen_requirements.sh";
const INSTALLED_SOURCE: &str = "importlib.metadata.distribution('vllm').metadata (container)";
const SELF_TEST_PASS: &str = "[regen] self-test PASS: ceiling judgment (duplicate/withdrawn/applied/not_applicable), wheel/installed metadata, source includes, malformed identity";

/// Where the executable's temporary directory base comes from.
pub enum BaseChoice {
    /// `tempfile.gettempdir()` of this process (probed on first use, once).
    Process,
    /// A directory the caller fixed (the checks' owned one).
    Fixed(TempBase),
}

/// What a run is on.
pub struct RegenWorld<'a> {
    pub host: &'a mut dyn Sink,
    pub argv: &'a [std::ffi::OsString],
    pub columns: Option<&'a str>,
    pub profile: StdioProfile,
    pub environment: &'a FetchEnvironment,
    pub dialer: &'a dyn Dial,
    pub pythonpath: Option<std::ffi::OsString>,
    pub base: BaseChoice,
    /// The product's own declaration of the temp directories and metadata reads of this run.
    pub provenance: Provenance,
    resolved_base: Option<TempBase>,
}

impl<'a> RegenWorld<'a> {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        host: &'a mut dyn Sink,
        argv: &'a [std::ffi::OsString],
        columns: Option<&'a str>,
        profile: StdioProfile,
        environment: &'a FetchEnvironment,
        dialer: &'a dyn Dial,
        pythonpath: Option<std::ffi::OsString>,
        base: BaseChoice,
    ) -> RegenWorld<'a> {
        RegenWorld {
            host,
            argv,
            columns,
            profile,
            environment,
            dialer,
            pythonpath,
            base,
            provenance: Provenance::default(),
            resolved_base: None,
        }
    }

    fn temp_base(&mut self) -> Result<TempBase, Box<PyException>> {
        if self.resolved_base.is_none() {
            self.resolved_base = Some(match &self.base {
                BaseChoice::Process => TempBase::of_process()?,
                BaseChoice::Fixed(base) => base.clone(),
            });
        }
        Ok(self.resolved_base.clone().expect("resolved above"))
    }
}

/// How `main` stopped before returning.
pub enum Stop {
    Exit(i32),
    /// An exception nothing handles and the site its traceback starts from.
    Raised {
        error: Box<PyException>,
        site: Site,
    },
    /// A report already in its final text (a failed `print`, a failed write of argparse's output).
    Rendered(String),
    Refused(Refusal),
}

impl Stop {
    pub fn report(&self, script: &str) -> Option<String> {
        match self {
            Stop::Raised { error, site } => Some(report(error, site, script)),
            Stop::Rendered(text) => Some(text.clone()),
            Stop::Exit(_) | Stop::Refused(_) => None,
        }
    }
}

type Flow<T> = Result<T, Stop>;

/// An exception of the temporary-directory handling: no source frame belongs to it, so it prints its block alone.
impl From<Box<PyException>> for Stop {
    fn from(error: Box<PyException>) -> Stop {
        Stop::Raised {
            error,
            site: Site::Wheel {
                stage: Stage::Other,
                scheme: Scheme::Other,
            },
        }
    }
}

fn refusal(boundary: &'static str, detail: impl Into<String>) -> Stop {
    Stop::Refused(Refusal {
        boundary,
        detail: detail.into(),
    })
}

pub fn spec(prog: &str) -> Spec {
    let option = |flags: &'static [&'static str], dest, kind, help, group| Opt {
        flags,
        dest,
        kind,
        help,
        required: false,
        group,
    };
    Spec {
        prog: intern(prog),
        description: "",
        options: vec![
            option(&["-h", "--help"], "help", Kind::Help, None, None),
            option(
                &["--from-wheel-url"],
                "from_wheel_url",
                Kind::Utf8,
                Some("wheel URL (호스트, 빌드 전 1차 생성)"),
                Some(0),
            ),
            option(
                &["--from-source-tag"],
                "from_source_tag",
                Kind::Utf8,
                Some("source-build 트랙: 태그의 requirements/cuda.txt(-r 포함) 기준 (예 v0.34.0)"),
                Some(0),
            ),
            option(
                &["--use-installed"],
                "use_installed",
                Kind::Flag,
                Some("컨테이너 내부 정합 재생성"),
                Some(0),
            ),
            option(
                &["--self-test"],
                "self_test",
                Kind::Flag,
                Some("오프라인 회귀 검사"),
                Some(0),
            ),
            option(
                &["--source-repo"],
                "source_repo",
                Kind::Utf8,
                Some("--from-source-tag 의 저장소 OWNER/NAME (기본 vllm-project/vllm)"),
                None,
            ),
            option(
                &["--ceiling-ledger"],
                "ceiling_ledger",
                Kind::Text,
                Some("천장 원장 (기본: 실행 파일 위 저장소의 .claude/policies/requirements_ceiling_ledger.json)"),
                None,
            ),
            option(
                &["--resolved"],
                "resolved",
                Kind::Text,
                Some("천장 판정·출처를 이 resolved.json 의 requirements 에 병합"),
                None,
            ),
            option(&["-o", "--out"], "out", Kind::Text, None, None),
        ],
        group_required: true,
        positional: None,
    }
}

/// The parsed command line.
struct Arguments {
    mode: Mode,
    out: std::path::PathBuf,
    source_repo: Option<String>,
    ceiling_ledger: Option<std::path::PathBuf>,
    resolved: Option<std::path::PathBuf>,
}

enum Mode {
    Wheel(String),
    Source(String),
    Installed,
    SelfTest,
}

fn arguments_of(values: &BTreeMap<&'static str, Value>) -> Arguments {
    let text = |dest| crate::gate_cli::text(values, dest);
    let mode = if values.contains_key("self_test") {
        Mode::SelfTest
    } else if values.contains_key("use_installed") {
        Mode::Installed
    } else if let Some(tag) = text("from_source_tag") {
        Mode::Source(tag)
    } else {
        Mode::Wheel(text("from_wheel_url").expect("the mode group is required"))
    };
    Arguments {
        mode,
        out: crate::gate_cli::path(values, "out").unwrap_or_else(|| "requirements.txt".into()),
        source_repo: text("source_repo"),
        ceiling_ledger: crate::gate_cli::path(values, "ceiling_ledger"),
        resolved: crate::gate_cli::path(values, "resolved"),
    }
}

fn parse_arguments(world: &mut RegenWorld<'_>) -> Flow<Arguments> {
    let program = world.argv.first().map_or_else(
        || PROGRAM.to_string(),
        |path| crate::gate_cli::program_name(path),
    );
    let spec = spec(&program);
    let usage = format_usage(&spec, terminal_width(world.columns)).to_owned();
    let (status, stdout, stderr, head, rest) = match parse(&spec, &world.argv[1..], world.columns) {
        Outcome::Values(values) => return Ok(arguments_of(&values)),
        Outcome::Exit {
            status,
            stdout,
            stderr,
        } => {
            let stdout = crate::gate_cli::compact_help(&stdout);
            let stderr = stderr.to_string();
            let (head, rest) = split_usage(&usage, &stderr);
            (status, stdout, stderr, head, rest)
        }
    };
    let mut message = None;
    if !stdout.is_empty() {
        world.host.parser_help(&stdout);
    }
    if !stderr.is_empty() || !rest.is_empty() {
        world.host.parser_error(&head, &rest);
        message = Some(rest);
    }
    if let Some(mut failure) = world.host.take_parser_failure() {
        if failure.raised.cause.is_none() {
            if let Some(context) = message.as_deref().and_then(argument_error) {
                failure.raised.cause = Some(Box::new(context));
                failure.raised.via_context = true;
            }
        }
        return Err(Stop::Rendered(failure.raised.report().to_string()));
    }
    Err(Stop::Exit(status))
}

/// The path the traceback frames name for the script: `argv[0]` when it ends in the script's name (made absolute against the working directory
/// when it is relative and has a directory part), else the canonical name.
pub(crate) fn script_file(argv0: Option<&std::ffi::OsStr>) -> std::ffi::OsString {
    crate::gate_cli::script_path(argv0, PROGRAM, false)
}

fn scheme_of(url: &str) -> Scheme {
    let text = url.to_ascii_lowercase();
    match text.split_once(':').map(|(scheme, _)| scheme) {
        Some("http") => Scheme::Http,
        Some("https") => Scheme::Https,
        Some("file") => Scheme::File,
        _ => Scheme::Other,
    }
}

fn flow_failure(error: FlowError, site: impl Fn(Stage) -> Site) -> Stop {
    match error {
        FlowError::Raised { error, stage } => Stop::Raised {
            error,
            site: site(stage),
        },
        FlowError::OutOfScope { boundary, detail } => Stop::Refused(Refusal {
            boundary: Box::leak(boundary.into_boxed_str()),
            detail,
        }),
        FlowError::Transport(transport) => refusal(
            "fetch_transport",
            format!(
                "{} failed: {} (its Python spelling was not captured)",
                transport.phase, transport.detail
            ),
        ),
    }
}

/// `print(text)` for one report line of the run.
fn print_line(world: &mut RegenWorld<'_>, text: &str, site: PrintSite, script: &str) -> Flow<()> {
    print_line_bytes(world, text.as_bytes(), site, script)
}

fn print_line_bytes(
    world: &mut RegenWorld<'_>,
    text: &[u8],
    site: PrintSite,
    script: &str,
) -> Flow<()> {
    use crate::regen_traceback::print_report;
    if world.profile == StdioProfile::AsciiStrict {
        if let Some(block) =
            ascii_encode_error(agent_runtime_support::encoding::surrogateescaped(text))
        {
            return Err(Stop::Rendered(print_report(site, &block, script)));
        }
    }
    let written: Done<()> = world
        .host
        .out_bytes(text)
        .and_then(|()| world.host.out("\n"));
    written.map_err(|failure| {
        Stop::Rendered(print_report(
            site,
            &failure.raised.report().to_string(),
            script,
        ))
    })
}

/// What a run read: its source text, the build track the source stands for, the target version and the declared lines.
struct Declaration {
    source: String,
    track: &'static str,
    version: String,
    requirements: Vec<String>,
}

fn build_header(declaration: &Declaration, filtered: &Filtered) -> String {
    let authority = match declaration.track {
        "source-build" => "태그의 requirements/cuda.txt(-r 포함) 기준(source-build 트랙 권위 소스)",
        _ => "wheel 의 Requires-Dist(METADATA) 기준(wheel 트랙 권위 소스)",
    };
    let mut header = format!("# vLLM 런타임 의존성 — {authority}.\n# source: ");
    header.push_str(&declaration.source);
    header.push_str("\n# target vLLM version: ");
    header.push_str(&declaration.version);
    header.push_str(
        "\n# base 제공분(torch/torchvision/torchaudio/setuptools)은 제외(--no-deps 보호).\n# extra(fastapi[standard] 등)는 그대로 — pip 가 빌드 시 transitive(uvicorn→uvloop) 해소.\n",
    );
    header.push_str(&format!(
        "# requirement ceilings ({LEDGER_RELATIVE}) — 상류 선언 대비 판정(applied 만 아래 줄에 반영):\n"
    ));
    if filtered.judgments.is_empty() {
        header.push_str("#   (원장에 활성 항목 없음)\n");
    }
    for judgment in &filtered.judgments {
        header.push_str("#   ");
        header.push_str(&judgment.line());
        header.push('\n');
    }
    header
}

/// `open(a.out, "w", encoding="utf-8")` and the one write of `text`: the file is created or truncated in place (links followed).
fn write_output(out: &std::path::Path, text: &str) -> Flow<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let site = Site::OpenOutput;
    if out.as_os_str().as_bytes().contains(&0) {
        return Err(Stop::Raised {
            error: Box::new(builtin(ErrorKind::Value, "embedded null byte")),
            site,
        });
    }
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o666)
        .open(out)
        .map_err(|error| match os_error_with_filename(&error, out) {
            Some(raised) => Stop::Raised {
                error: Box::new(raised),
                site,
            },
            None => refusal("output_open", error.to_string()),
        })?;
    file.write_all(text.as_bytes())
        .map_err(|error| refusal("output_write", error.to_string()))
}

/// The self-test: the ceiling judgment on a fixture ledger, the source-track include walk on fixture files, and the metadata readers over a real
/// temporary directory. The first failing check is its `AssertionError`.
fn self_test(world: &mut RegenWorld<'_>) -> Flow<()> {
    use agent_runtime_support::serde_json::json;
    fn check(condition: bool, label: &str) -> Result<(), Stop> {
        if condition {
            Ok(())
        } else {
            Err(Stop::Raised {
                error: Box::new(builtin(ErrorKind::Assertion, label)),
                site: Site::OpenOutput,
            })
        }
    }
    let ledger = Ledger::from_value(
        std::path::Path::new("self-test"),
        &json!({"schema_version": 1, "ceilings": [
            {"package": "fastapi", "ceiling": "<0.137.0", "applies_vllm": ">=0", "evidence": "self-test", "status": "active"},
            {"package": "transformers", "ceiling": "<5.15.0", "applies_vllm": ">=0.27.0", "evidence": "self-test", "status": "active"}
        ]}),
    )
    .map_err(Stop::Rendered)?;
    let verdicts = |lines: &[&str], version: &str| -> Result<(Vec<String>, Vec<String>), Stop> {
        let owned: Vec<String> = lines.iter().map(|l| (*l).to_owned()).collect();
        let filtered = filter(&owned, version, &ledger).map_err(Stop::Rendered)?;
        let words = filtered
            .judgments
            .iter()
            .map(|j| format!("{}={}", j.package, j.verdict.word()))
            .collect();
        Ok((filtered.lines, words))
    };
    let (lines, words) = verdicts(
        &["transformers >= 5.16.1, < 5.23.0", "fastapi[standard] >= 0.133.0, < 0.137.0"],
        "0.34.0",
    )?;
    check(
        words == ["fastapi=duplicate", "transformers=withdrawn"]
            && !lines.iter().any(|line| line.contains("<5.15.0")),
        "0.34.0: fastapi duplicate, transformers withdrawn",
    )?;
    let (lines, words) = verdicts(&["transformers>=5.10.4", "fastapi>=0.133.0"], "0.27.0")?;
    check(
        words == ["fastapi=applied", "transformers=applied"]
            && lines.join("|") == "fastapi>=0.133.0,<0.137.0|transformers>=5.10.4,<5.15.0",
        "applied ceilings",
    )?;
    let (_, words) = verdicts(&["transformers==5.16.1"], "0.32.0")?;
    check(
        words == ["fastapi=not_applicable", "transformers=withdrawn"],
        "== pin conflict withdrawn",
    )?;
    check(
        filter(&["transformers===5".to_owned()], "0.34.0", &ledger).is_err(),
        "unreadable upstream fails closed",
    )?;
    let files = [
        ("requirements/cuda.txt", "-r common.txt\ntorch==2.14.0\n"),
        ("requirements/common.txt", "fastapi>=0.1 # c\n"),
    ];
    let fetch = |url: &str, _: &[(&str, &str)]| -> Result<Vec<u8>, String> {
        files
            .iter()
            .find(|(path, _)| url.ends_with(path))
            .map(|(_, body)| body.as_bytes().to_vec())
            .ok_or_else(|| format!("{url}: 404"))
    };
    let walked = crate::source_requirements::read("vllm-project/vllm", "v0.34.0", &fetch);
    check(
        matches!(&walked, Ok(lines) if lines.join("|") == "fastapi>=0.1|torch==2.14.0"),
        "source includes",
    )?;
    let requirements = ["transformers>=5.16.1,<5.20.0", "fastapi>=0.133.0"].map(str::to_owned);
    let metadata = "Metadata-Version: 2.3\nName: vllm\nVersion: 0.32.0\nRequires-Dist: transformers>=5.16.1,<5.20.0\nRequires-Dist: fastapi>=0.133.0\n\n";
    let installed_ok = matches!(identity_of(metadata), Ok((requires, version)) if requires == requirements && version == "0.32.0")
        && matches!(identity_of(metadata), Ok((requires, _)) if requires == requirements);
    check(installed_ok, "installed metadata")?;
    let base = world.temp_base()?;
    let archive = write_stored_archive(&[("vllm-0.32.0.dist-info/METADATA", metadata.as_bytes())]);
    let mut provenance = std::mem::take(&mut world.provenance);
    let outcome = with_temporary_directory(
        &base,
        &mut provenance,
        |directory, provenance| -> Result<(), Stop> {
            let source = directory.join("source.whl");
            std::fs::write(&source, &archive)
                .map_err(|error| refusal("self_test_write", error.to_string()))?;
            let copy = |destination: &std::path::Path| {
                std::fs::copy(&source, destination)
                    .map(|_| ())
                    .map_err(|error| {
                        os_error_with_filename(&error, destination)
                            .map(PyException::into)
                            .unwrap_or(FlowError::OutOfScope {
                                boundary: "self_test_copy".to_string(),
                                detail: error.to_string(),
                            })
                    })
            };
            let first = wheel_metadata_via(&base, provenance, copy);
            let wheel_ok = matches!(&first, Ok((requires, version)) if *requires == requirements && version == "0.32.0")
                && matches!(wheel_metadata_via(&base, provenance, copy), Ok((requires, _)) if requires == requirements);
            check(wheel_ok, "wheel metadata")
        },
    );
    world.provenance = provenance;
    outcome?;
    for bad in [
        "Name: vllm\n\n",
        "Name: vllm\nVersion: 0.32.0\nVersion: 0.31.0\n\n",
        "Name: other\nVersion: 0.32.0\n\n",
        "Name: vllm\nVersion: bad version\n\n",
    ] {
        check(identity_of(bad).is_err(), "invalid metadata accepted")?;
    }
    let script = crate::gate_cli::display_path(std::path::Path::new(&script_file(
        world.argv.first().map(|arg| arg.as_os_str()),
    )));
    print_line(world, SELF_TEST_PASS, PrintSite::Written, &script)
}


fn fail_closed(message: String) -> Stop {
    Stop::Rendered(format!("[regen] FAIL (fail-closed): {message}\n"))
}

pub fn main(world: &mut RegenWorld<'_>) -> Flow<()> {
    let script = crate::gate_cli::display_path(std::path::Path::new(&script_file(
        world.argv.first().map(|arg| arg.as_os_str()),
    )));
    let arguments = parse_arguments(world)?;
    if matches!(arguments.mode, Mode::SelfTest) {
        return self_test(world);
    }
    let ledger_path = Ledger::resolve_path(arguments.ceiling_ledger.as_deref()).map_err(fail_closed)?;
    let ledger = Ledger::load(&ledger_path).map_err(fail_closed)?;
    let declaration = match arguments.mode {
        Mode::SelfTest => unreachable!("handled above"),
        Mode::Installed => {
            let profile = InstalledProfile::from_pythonpath(world.pythonpath.as_deref())
                .map_err(|failure| refusal("installed_profile", format!("{failure:?}")))?;
            let Metadata {
                requirements,
                version,
            } = read_installed_metadata(&profile, &mut world.provenance)
                .map_err(|error| flow_failure(error, |stage| Site::Installed { stage }))?;
            Declaration {
                source: INSTALLED_SOURCE.to_owned(),
                track: "wheel",
                version,
                requirements,
            }
        }
        Mode::Wheel(url) => {
            let scheme = scheme_of(&url);
            let base = world.temp_base()?;
            let Metadata {
                requirements,
                version,
            } = read_wheel_metadata_text(
                &url,
                world.environment,
                world.dialer,
                &base,
                &mut world.provenance,
            )
            .map_err(|error| flow_failure(error, |stage| Site::Wheel { stage, scheme }))?;
            Declaration {
                source: url,
                track: "wheel",
                version,
                requirements,
            }
        }
        Mode::Source(tag) => {
            let repo = arguments
                .source_repo
                .clone()
                .unwrap_or_else(|| crate::target_version::UPSTREAM_REPO.to_owned());
            let version = tag.strip_prefix('v').unwrap_or(&tag).to_owned();
            let requirements = crate::source_requirements::read(&repo, &tag, &crate::upstream_http::get)
                .map_err(|error| fail_closed(format!("{error} — HITL")))?;
            Declaration {
                source: crate::source_requirements::raw_url(&repo, &tag, crate::source_requirements::ENTRY),
                track: "source-build",
                version,
                requirements,
            }
        }
    };
    let filtered = filter(&declaration.requirements, &declaration.version, &ledger).map_err(fail_closed)?;
    let mut body = build_header(&declaration, &filtered);
    body.push_str(&filtered.lines.join("\n"));
    body.push('\n');
    write_output(&arguments.out, &body)?;
    if let Some(resolved) = &arguments.resolved {
        let record = resolved_record(
            &declaration.source,
            declaration.track,
            &declaration.version,
            &filtered,
            &declaration.requirements,
        );
        write_resolved(resolved, record).map_err(fail_closed)?;
    }
    let suffix = format!(" : {} packages (source: {})", filtered.lines.len(), declaration.source);
    let written = [
        b"[regen] ".as_slice(),
        arguments.out.as_os_str().as_bytes(),
        suffix.as_bytes(),
    ]
    .concat();
    print_line_bytes(world, &written, PrintSite::Written, &script)?;
    let shown_version = format!("[regen] target vLLM version: {}", declaration.version);
    print_line(world, &shown_version, PrintSite::Version, &script)?;
    for judgment in &filtered.judgments {
        let text = format!("[regen] ceiling {}", judgment.line());
        print_line(world, &text, PrintSite::Ceilings, &script)?;
    }
    Ok(())
}

#[cfg(test)]
mod header_tests {
    use super::*;
    use agent_runtime_support::serde_json::json;

    fn ledger() -> Ledger {
        Ledger::from_value(
            std::path::Path::new("fixture"),
            &json!({"schema_version": 1, "ceilings": [
                {"package": "fastapi", "ceiling": "<0.137.0", "applies_vllm": ">=0", "evidence": "e", "status": "active"},
                {"package": "transformers", "ceiling": "<5.15.0", "applies_vllm": ">=0.27.0", "evidence": "e", "status": "active"}
            ]}),
        )
        .unwrap()
    }

    fn render(track: &'static str, version: &str, requirements: &[&str]) -> String {
        let declaration = Declaration {
            source: "fixture".to_owned(),
            track,
            version: version.to_owned(),
            requirements: requirements.iter().map(|r| (*r).to_owned()).collect(),
        };
        let filtered = filter(&declaration.requirements, version, &ledger()).unwrap();
        build_header(&declaration, &filtered)
    }

    #[test]
    fn the_header_records_every_verdict_with_its_reason() {
        let header = render(
            "wheel",
            "0.34.0",
            &["transformers >= 5.16.1, < 5.23.0", "fastapi[standard] >= 0.133.0, < 0.137.0"],
        );
        assert!(header.contains("# target vLLM version: 0.34.0\n"));
        assert!(header.contains("#   fastapi<0.137.0: duplicate — "));
        assert!(header.contains("#   transformers<5.15.0: withdrawn — upstream >= 5.16.1, < 5.23.0 ∩ <5.15.0 = ∅"));
        assert!(header.contains("Requires-Dist(METADATA)"));
    }

    #[test]
    fn the_source_track_header_names_its_authority_and_an_empty_ledger_says_so() {
        let header = render("source-build", "0.34.0", &["fastapi"]);
        assert!(header.contains("requirements/cuda.txt(-r 포함)"));
        let declaration = Declaration {
            source: "fixture".to_owned(),
            track: "wheel",
            version: "0.34.0".to_owned(),
            requirements: Vec::new(),
        };
        let empty = Ledger::from_value(std::path::Path::new("e"), &json!({"schema_version": 1, "ceilings": []})).unwrap();
        let filtered = filter(&[], "0.34.0", &empty).unwrap();
        assert!(build_header(&declaration, &filtered).contains("(원장에 활성 항목 없음)"));
    }
}
