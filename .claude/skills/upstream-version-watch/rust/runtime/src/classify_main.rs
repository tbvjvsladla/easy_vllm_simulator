//! `main()` of `classify_failure.py` over `sys.argv`, `sys.stdin` and the real files: the argument parser, the log read (`--log` file with
//! `errors="replace"`, or standard input), the registry read, the first-match search over the registry in order and the JSON report
//! (`ensure_ascii=False`, `indent=2`), ending in the status the source gives (0 for `requirements-fixable`, 1 for any other matched class, 2 for no
//! match).
//!
//! Outcomes this port does not decide are returned as a named [`Refusal`] (status 70, a report on standard error) rather than approximated: a lone
//! surrogate in the text, an invalid-escape `DeprecationWarning` of a signature (visible for the script run as `__main__`), a signature that does
//! not compile, a `\N{name}` escape, and any non-decoded `PYTHONIOENCODING`. The signatures are `fancy_regex` patterns.
//!
//! The default registry path is the source's `os.path.join(os.path.dirname(__file__), "..", "failure_patterns.yaml")` computed from this process's
//! `argv[0]` (the script path the legacy entry hands over), so the `scripts/..` segment stays literal.

use recipe_runtime::error::ErrorKind;

use crate::classify_source::{evidence_lines, load_registry, SourceFailure};
use crate::classify_traceback::{block_report, report, Site};
use crate::host::Sink;
use crate::http_direct::ErrorValue;
use crate::main_cmd::{argument_error, intern, split_usage};
use crate::py_errors::{builtin, os_error_with_filename};
use crate::runtime_patch::StdioProfile;
use crate::shell_json::strip;
use crate::thrown::Done;
use crate::torch_main::Refusal;
use crate::wheel_main::ascii_encode_error;
use agent_runtime_support::json;
use agent_runtime_support::serde_json::{Map, Value as JsonValue};
use fancy_regex::Regex;
use recipe_runtime::cliparse::parse;
use recipe_runtime::cliparse::{format_usage, terminal_width, Kind, Opt, Outcome, Spec, Value};
use std::collections::BTreeMap;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

pub const PROGRAM: &str = "classify_failure.sh";
const UNKNOWN_NOTE: &str =
    "알려진 패턴 미매칭 → Model-C: LLM 이 {proposed_class, evidence} 제시 후 사람 승인.";

/// What a run is on.
pub struct ClassifyWorld<'a> {
    pub host: &'a mut dyn Sink,
    pub argv: &'a [std::ffi::OsString],
    pub columns: Option<&'a str>,
    pub profile: StdioProfile,
    /// All bytes of standard input (read only when `--log` is absent or empty).
    pub read_stdin: &'a dyn Fn() -> std::io::Result<Vec<u8>>,
}

pub enum Stop {
    Exit(i32),
    /// A report already in its final text (an uncaught exception's traceback, a failed argparse write).
    Rendered(String),
    Refused(Refusal),
}

type Flow<T> = Result<T, Stop>;

fn refusal(boundary: &'static str, detail: impl Into<String>) -> Stop {
    Stop::Refused(Refusal {
        boundary,
        detail: detail.into(),
    })
}

/// The path the traceback frames name for the script: `argv[0]` when it ends in the script's name (made absolute against the working directory when
/// relative, without normalising), else the canonical name.
pub(crate) fn script_file(argv0: Option<&std::ffi::OsStr>) -> std::ffi::OsString {
    crate::gate_cli::script_path(argv0, PROGRAM, true)
}

/// `os.path.join(os.path.dirname(script), "..", "failure_patterns.yaml")`.
pub fn default_patterns_path(script: &Path) -> PathBuf {
    let bytes = script.as_os_str().as_bytes();
    let head = match bytes.iter().rposition(|&byte| byte == b'/') {
        Some(at) => &bytes[..=at],
        None => &[],
    };
    Path::new(std::ffi::OsStr::from_bytes(head)).join("../failure_patterns.yaml")
}

fn spec(prog: &str) -> Spec {
    let option = |flags: &'static [&'static str], dest, kind, help| Opt {
        flags,
        dest,
        kind,
        help,
        required: false,
        group: None,
    };
    Spec {
        prog: intern(prog),
        description: "",
        options: vec![
            option(&["-h", "--help"], "help", Kind::Help, None),
            option(
                &["--log"],
                "log",
                Kind::Text,
                Some("로그 파일(미지정 시 stdin)"),
            ),
            option(&["--patterns"], "patterns", Kind::Text, None),
        ],
        group_required: false,
        positional: None,
    }
}

struct Arguments {
    log: Option<PathBuf>,
    patterns: PathBuf,
}

fn parse_arguments(world: &mut ClassifyWorld<'_>, default_patterns: &Path) -> Flow<Arguments> {
    let program = world.argv.first().map_or_else(
        || PROGRAM.to_string(),
        |path| crate::gate_cli::program_name(path),
    );
    let spec = spec(&program);
    let usage = (&format_usage(&spec, terminal_width(world.columns))).to_owned();
    let values: BTreeMap<&'static str, Value>;
    let (status, stdout, stderr, head, rest) = match parse(&spec, &world.argv[1..], world.columns) {
        Outcome::Values(found) => {
            values = found;
            let path = |dest| crate::gate_cli::path(&values, dest);
            return Ok(Arguments {
                log: path("log"),
                patterns: path("patterns").unwrap_or_else(|| default_patterns.to_path_buf()),
            });
        }
        Outcome::Exit {
            status,
            stdout,
            stderr,
        } => {
            let stdout = String::from(crate::gate_cli::compact_help(&stdout));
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

/// Universal newlines: `\r\n` and `\r` become `\n`.
fn universal_newlines(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

/// `open(a.log, encoding="utf-8", errors="replace").read()`.
fn read_log(path: &Path, script_path: &str) -> Flow<String> {
    let failed = |error: &std::io::Error| match os_error_with_filename(error, path) {
        Some(exception) => Stop::Rendered(report(&exception, Site::OpenLog, script_path)),
        None => refusal("open_failure", error.to_string()),
    };
    let metadata = std::fs::metadata(&path);
    let bytes = match std::fs::File::open(&path) {
        Err(error) => return Err(failed(&error)),
        Ok(file) => {
            if metadata.map(|m| m.is_dir()).unwrap_or(false) {
                return Err(failed(&std::io::Error::from_raw_os_error(21)));
            }
            use std::io::Read;
            let mut bytes = Vec::new();
            let mut file = file;
            file.read_to_end(&mut bytes)
                .map_err(|error| refusal("read_failure", error.to_string()))?;
            bytes
        }
    };
    let text = String::from_utf8_lossy(&bytes);
    Ok(universal_newlines(&text))
}

/// `sys.stdin.read()`.
fn read_stdin(world: &ClassifyWorld<'_>) -> Flow<String> {
    let bytes = (world.read_stdin)().map_err(|error| refusal("stdin_read", error.to_string()))?;
    if world.profile == StdioProfile::AsciiStrict && bytes.iter().any(|&b| b > 127) {
        return Err(refusal(
            "ascii_stdin_decode",
            "a non-ASCII byte on standard input under PYTHONIOENCODING=ascii:strict raises a UnicodeDecodeError whose traceback was not captured",
        ));
    }
    let text = std::str::from_utf8(&bytes).map_err(|_| {
        refusal(
            "surrogate_text",
            "a lone surrogate in the text cannot be searched",
        )
    })?;
    Ok(universal_newlines(text))
}

fn refused_by_source(failure: SourceFailure, site: Site, script_path: &str) -> Stop {
    match failure {
        SourceFailure::Raised(error) => {
            // only OSError sites of the registry open and the escape decode have captured or derived frames
            let known = matches!(error.kind, ErrorKind::FileNotFound | ErrorKind::IsDirectory | ErrorKind::PermissionDenied | ErrorKind::NotDirectory | ErrorKind::Io)
                && site == Site::OpenPatterns
                || error.kind == ErrorKind::TextDecode && site == Site::EscapeDecode && error.attributes.iter().any(|(n, v)| {
                    *n == "encoding" && matches!(v, crate::http_direct::ErrorValue::Scalar(crate::http_direct::failure::ErrorScalar::Text(s)) if s.as_str() == Some("unicodeescape"))
                });
            if known {
                Stop::Rendered(report(&error, site, script_path))
            } else {
                refusal(
                    "registry_error_traceback_site",
                    format!(
                        "{}: {} raised while reading the registry; its traceback site was not captured",
                        error.class(),
                        error.message
                    ),
                )
            }
        }
        SourceFailure::OutOfScope { boundary, detail } => refusal(boundary, detail),
    }
}

fn is_line_break(ch: char) -> bool {
    matches!(
        u32::from(ch),
        0x0A | 0x0B | 0x0C | 0x0D | 0x1C | 0x1D | 0x1E | 0x85 | 0x2028 | 0x2029
    )
}

/// `print(text)` of the report, with the text layer's encoding profile.
fn print_report(
    world: &mut ClassifyWorld<'_>,
    text: &str,
    site: Site,
    script_path: &str,
) -> Flow<()> {
    if world.profile == StdioProfile::AsciiStrict {
        if let Some(block) = ascii_encode_error(text.chars().map(u32::from)) {
            return Err(Stop::Rendered(block_report(&block, site, script_path)));
        }
    }
    let written: Done<()> = world
        .host
        .out(text)
        .and_then(|()| world.host.out(&("\n").to_owned()));
    written.map_err(|failure| {
        Stop::Rendered(block_report(
            &failure.raised.report().to_string(),
            site,
            script_path,
        ))
    })
}

fn object_text<const N: usize>(fields: [(&str, &str); N]) -> String {
    let fields: Map<_, _> = fields
        .into_iter()
        .map(|(key, value)| (key.to_owned(), JsonValue::String(value.to_owned())))
        .collect();
    (&json::pretty(&JsonValue::Object(fields))).to_owned()
}

pub fn main(world: &mut ClassifyWorld<'_>) -> Flow<()> {
    let script = PathBuf::from(script_file(world.argv.first().map(|arg| arg.as_os_str())));
    let default_patterns = default_patterns_path(&script);
    let script_path = crate::gate_cli::display_path(&script);
    let arguments = parse_arguments(world, &default_patterns)?;
    let text = match arguments
        .log
        .as_ref()
        .filter(|log| !log.as_os_str().is_empty())
    {
        Some(log) => read_log(log, &script_path)?,
        None => read_stdin(world)?,
    };
    let loaded = load_registry(&arguments.patterns).map_err(|failure| {
        let site = match &failure {
            SourceFailure::Raised(error) if error.kind == ErrorKind::TextDecode => {
                Site::EscapeDecode
            }
            _ => Site::OpenPatterns,
        };
        refused_by_source(failure, site, &script_path)
    })?;
    if let Some(escape) = &loaded.first_invalid_escape {
        return Err(refusal(
            "invalid_escape_warning",
            format!(
                "a signature holds an invalid escape ({escape:?}); the DeprecationWarning of the script run as __main__ is not reproduced"
            ),
        ));
    }
    let subject = text;
    for record in &loaded.patterns {
        let pattern = &record.signature;
        let compiled = Regex::new(&pattern)
            .map_err(|error| refusal("signature_compile", format!("{pattern:?}: {error}")))?;
        let first = compiled
            .find(&subject)
            .map_err(|error| refusal("search_failure", format!("{pattern:?}: {error}")))?;
        let Some(found) = first else { continue };
        let Some(class) = record.class.as_deref() else {
            let mut error = builtin(ErrorKind::MissingKey, "'class'");
            error.args = vec![ErrorValue::text("class")];
            return Err(Stop::Rendered(report(&error, Site::ClassKey, &script_path)));
        };
        let note = record.note.as_deref().unwrap_or_default();
        let evidence = evidence_lines(&compiled, &subject).map_err(|failure| match failure {
            SourceFailure::OutOfScope { boundary, detail } => refusal(boundary, detail),
            SourceFailure::Raised(error) => refusal(
                "matched_lines_failure",
                format!("{}: {}", error.class(), error.message),
            ),
        })?;
        let evidence = if evidence.is_empty() {
            found.as_str().chars().take(200).collect()
        } else {
            evidence
        };
        let out = object_text([
            ("class", class),
            ("matched_signature", &pattern),
            ("note", note),
            ("evidence", &evidence),
        ]);
        print_report(world, &out, Site::PrintMatched, &script_path)?;
        return Err(Stop::Exit(if matches!(class, "requirements-fixable") {
            0
        } else {
            1
        }));
    }
    let evidence: String = strip(&subject)
        .rsplit(is_line_break)
        .next()
        .unwrap_or_default()
        .chars()
        .take(200)
        .collect();
    let out = object_text([
        ("class", "unknown"),
        ("note", UNKNOWN_NOTE),
        ("evidence", &evidence),
    ]);
    print_report(world, &out, Site::PrintUnknown, &script_path)?;
    Err(Stop::Exit(2))
}
