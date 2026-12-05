//! Topology resolution for the benchmark callers: the library of `resolve_topology.py`.
//!
//! A benchmark script that is started without `--topology` asks this module which topology the checkout has. The
//! answer is never inferred here: the manifest is the authority of the topology facts, the branch only selects the
//! manifest channel, and the four-way parity predicate (the `role-contract` library, the Rust owner of
//! `topology_parity.py`) judges whether branch, declared header, manifest and campaign agree. This module reads the
//! manifests that exist, runs the predicate once and interprets its verdict; it reproduces none of the owner's rules and
//! has no silent default.
//!
//! **Which program runs the predicate.** Always the private native sibling `topology_parity` (the `role-contract`
//! library behind a normal helper binary, run as one child with the same 60 s limit, capture and kill as before). The
//! former explicit-interpreter route (a truthy `python` argument or `RESOLVE_TOPOLOGY_PYTHON`, which ran the Python
//! owner) and the source-version compatibility route (which ran a changed original program) are retired
//! (plan_26111615 pass 3): asking for an interpreter is a named configuration error, never a silent substitute, and the
//! presence of the `.py` file decides nothing. A missing helper is a named configuration error.
//!
//! The four functions of the original keep their names and meaning:
//!
//! | original | here |
//! |---|---|
//! | `_manifests(repo)` | [`manifests`] |
//! | `_manifest_topology_line(path)` | [`manifest_topology_line`] |
//! | `_run(argv, timeout=60)` | [`run`] |
//! | `resolve(repo, python=None)` | [`resolve`] |
//!
//! The owner's JSON verdict is read as an ordered record. The legacy API and its diagnostic projections
//! also accept extended wire values and report type failures at the original operation.
use crate::error::ErrorKind;

use crate::campaign_record::{record_int, record_points};
use crate::campaign_record::{CampaignField, CampaignRecord};
use crate::captured_process::{
    captured_text, run_captured_in_with_display, Captured, ChildSettings,
};
use crate::dataset_commands::exec_argument;
use crate::dataset_prep::{LineDecoder, TEXT_READ_CHUNK};
use crate::guidellm::Failure;
use crate::ospath;
use crate::repeat_text::cat;
use crate::wire_text::{os_text, wire_text, WireText, WireTextExt as _};
use agent_runtime_support::json::wire::{self, Record};
use agent_runtime_support::repr_text::exact::float_repr;
use num_traits::ToPrimitive;
use std::ffi::OsString;
use std::io::Read;
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;
use std::time::Duration;

/// Resolved.
pub const EXIT_OK: i32 = 0;
/// Command-line error.
pub const EXIT_USAGE: i32 = 2;
/// There is no manifest to judge (not terraformed).
pub const EXIT_UNTERRAFORMED: i32 = 3;
/// The contract is violated, ambiguous, or the judge is absent.
pub const EXIT_UNRESOLVED: i32 = 5;
/// The label the original prefixes every message with.
pub const TAG: &str = "[resolve_topology]";
/// The logical path of the parity owner, relative to the checkout (shown in messages; the file is not read or required).
pub const PARITY_REL: &str = ".claude/policies/runtime/topology_parity.py";
/// Environment variable that used to name the interpreter of the retired Python owner route: a non-empty value is a
/// named configuration error.
pub const PYTHON_ENV: &str = "RESOLVE_TOPOLOGY_PYTHON";
/// The interpreter text of the retired route (kept as a constant of the API surface).
pub const DEFAULT_PYTHON: &str = "python3";
/// The `timeout=60` default of `_run`, in seconds.
pub const RUN_TIMEOUT_SECONDS: u32 = 60;
/// How many trailing characters of the owner's error text a refusal quotes (`[-300:]`).
const QUOTED_TAIL: usize = 300;

// ── context ─────────────────────────────────────────────────────────────────────

/// What a resolution needs besides its arguments: the native helper that judges, and whether the caller's environment
/// asked for the retired interpreter route.
#[derive(Clone, Debug)]
pub struct ResolveContext {
    helper: Option<PathBuf>,
    /// The non-empty [`PYTHON_ENV`] value the context was built from (a configuration error at resolution time).
    retired_interpreter: Option<WireText>,
    /// The resolver's limit of the helper run, in milliseconds ([`RUN_TIMEOUT_SECONDS`]).
    outer_ms: u64,
}

/// File name of the private native helper that runs the parity predicate.
pub const HELPER_NAME: &str = "topology_parity";
/// Environment variable naming the helper program explicitly (a launcher or check names the installed binary; a missing
/// or non-file value is the same configuration error as a missing installed helper, never a fallback).
pub const HELPER_ENV: &str = "RESOLVE_TOPOLOGY_PARITY_BIN";

impl ResolveContext {
    /// The native default: the sibling `topology_parity` helper (or [`HELPER_ENV`]) judges.
    pub fn native() -> Self {
        ResolveContext {
            helper: std::env::var_os(HELPER_ENV)
                .filter(|value| !value.is_empty())
                .map(PathBuf::from),
            retired_interpreter: None,
            outer_ms: u64::from(RUN_TIMEOUT_SECONDS) * 1000,
        }
    }

    /// [`ResolveContext::native`], remembering a non-empty [`PYTHON_ENV`] so that the resolution names it as the
    /// configuration error it is (the route it asked for is retired).
    pub fn from_environment() -> Self {
        let mut context = ResolveContext::native();
        context.retired_interpreter = std::env::var_os(PYTHON_ENV)
            .filter(|value| !value.is_empty())
            .map(|value| os_text(OsStrExt::as_bytes(value.as_os_str())));
        context
    }

    /// CHECK-ONLY seam: a short resolver limit in milliseconds, so a composed test does not wait 60 s. Production never
    /// calls this.
    pub fn with_limits_for_check(mut self, outer_ms: u64) -> Self {
        self.outer_ms = outer_ms;
        self
    }

    /// CHECK-ONLY seam: the native helper program at `path` (a test binary is not next to the helper).
    pub fn with_native_helper(mut self, path: PathBuf) -> Self {
        self.helper = Some(path);
        self
    }

    /// Always true: the native helper is the only judge.
    pub fn is_native(&self) -> bool {
        true
    }

    fn helper_path(&self) -> Option<PathBuf> {
        self.helper
            .clone()
            .or_else(installed_helper)
            .filter(|path| path.is_file())
    }
}

/// The configuration error of a request for the retired Python owner route.
fn retired_route(named: &WireText) -> Failure {
    Failure::ResolveTopologyConfiguration(format!(
            "the Python owner route is retired (plan_26111615): the parity predicate is the native helper `{HELPER_NAME}`; an interpreter ({}) is not used - unset {PYTHON_ENV} / pass no `python`",
            named.repr()
        ))
}

/// The helper next to the running program (`.../target/<profile>/topology_parity`; a test or bench binary under `deps/`
/// finds it one level up). No other place is searched.
fn installed_helper() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    let near = dir.join(HELPER_NAME);
    if near.is_file() {
        return Some(near);
    }
    if dir.file_name().is_some_and(|name| name == "deps") {
        return Some(dir.parent()?.join(HELPER_NAME));
    }
    Some(near)
}

// ── _manifests ──────────────────────────────────────────────────────────────────

/// The `manifest.yaml` files one level below `<repo>/output/`, sorted by path: each non-hidden entry of `output` that holds a regular
/// file `manifest.yaml`.
pub fn manifests_of(repo: &WireText) -> Vec<WireText> {
    let output = ospath::join_all(repo, &["output"]);
    let mut found: Vec<WireText> = ospath::entries_ending_with(&output, "")
        .into_iter()
        .map(|topology| ospath::join_all(&topology, &["manifest.yaml"]))
        .filter(ospath::isfile)
        .collect();
    found.sort_by(|a, b| a.code_points().cmp(b.code_points()));
    found
}

/// `_manifests(repo)` for a caller-supplied value: only a string is a path (`os.fspath`).
pub fn manifests(repo: &Record) -> Result<Vec<WireText>, Failure> {
    Ok(manifests_of(&ospath::fspath_field(CampaignField::Open(
        repo,
    ))?))
}

// ── _manifest_topology_line ─────────────────────────────────────────────────────

/// The value of a line that starts with `topology:`: what follows the first colon up to the first `#`, stripped of
/// white space and then of quote characters; `None` when nothing is left.
fn topology_value(line: &WireText) -> Option<WireText> {
    let colon = line
        .code_points()
        .collect::<Vec<_>>()
        .iter()
        .position(|&point| point == u32::from(':'))?;
    let rest = line.code_points().skip(colon + 1).collect::<Vec<_>>();
    let end = rest
        .iter()
        .position(|&point| point == u32::from('#'))
        .unwrap_or(rest.len());
    let stripped = WireText::from_code_points(rest[..end].to_vec()).strip();
    let is_quote = |point: &u32| *point == u32::from('\'') || *point == u32::from('"');
    let points = stripped.code_points().collect::<Vec<_>>();
    let from = points.iter().position(|point| !is_quote(point));
    let value = match from {
        None => Vec::new(),
        Some(from) => {
            let to = points
                .iter()
                .rposition(|point| !is_quote(point))
                .expect("one is not a quote")
                + 1;
            points[from..to].to_vec()
        }
    };
    (!value.is_empty()).then(|| WireText::from_code_points(value))
}

fn starts_with_topology_key(line: &WireText) -> bool {
    let key: Vec<u32> = "topology:".chars().map(u32::from).collect();
    line.code_points().collect::<Vec<_>>().starts_with(&key)
}

/// The first `topology:` line of the file, read the way `for line in open(path, encoding="utf-8")` reads it: one raw
/// read of up to 8 KiB at a time, decoded incrementally with universal newlines, stopping at the first match. A bad
/// byte fails the read that holds it, so a first match in an earlier read is returned before the bad byte is seen,
/// while a bad byte in the same read as the match is an error. Any `OSError` (missing file, a directory, no
/// permission, a failing read) means no value.
fn first_topology_line(path: &WireText) -> Result<Option<WireText>, Failure> {
    let os_path = crate::pyfs::os_string(path).map_err(crate::pyfs::FsFailure::into_failure)?;
    let Ok(mut file) = std::fs::File::open(&os_path) else {
        return Ok(None);
    };
    let mut decoder = LineDecoder::default();
    let mut block = vec![0_u8; TEXT_READ_CHUNK];
    loop {
        let count = match file.read(&mut block) {
            Ok(count) => count,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return Ok(None),
        };
        let at_end = count == 0;
        if at_end {
            decoder.finish()?;
        } else {
            decoder.feed(&block[..count])?;
        }
        // `for line in handle` discards a line once it is examined: only the lines this read completed are held, so
        // memory follows the read block and the unfinished line, never the lines already passed.
        for line in std::mem::take(&mut decoder.lines) {
            if starts_with_topology_key(&line) {
                return Ok(topology_value(&line));
            }
        }
        if at_end {
            return Ok(None);
        }
    }
}

/// `_manifest_topology_line(path)` for a caller-supplied value. A string is a path; an integer would be a file
/// descriptor to `open()` and is outside what this port models; any other type is the `TypeError` of `open()`.
pub fn manifest_topology_line(path: &Record) -> Result<Option<WireText>, Failure> {
    manifest_topology_field(CampaignField::Open(path))
}

pub(crate) fn manifest_topology_field(
    path: CampaignField<'_>,
) -> Result<Option<WireText>, Failure> {
    match path.type_name() {
        "int" | "bool" => Err(Failure::builtin(
            ErrorKind::UnsupportedInput,
            "an integer is a file descriptor to open(); only a path string is modelled",
        )),
        _ => first_topology_line(&ospath::fspath_field(path)?),
    }
}

// ── _run ────────────────────────────────────────────────────────────────────────

/// `(returncode, stdout, stderr)` of `_run`: the code is `None` when the process did not run to completion.
#[derive(Clone, Debug)]
pub struct RunOutput {
    pub code: Option<i64>,
    pub stdout: WireText,
    pub stderr: WireText,
}

impl RunOutput {
    /// The tuple as a JSON-like array.
    pub fn to_value(&self) -> Record {
        Record::Array(vec![
            self.code.map_or(Record::Null, record_int),
            record_points(self.stdout.clone()),
            record_points(self.stderr.clone()),
        ])
    }

    fn not_run(reason: WireText) -> RunOutput {
        RunOutput {
            code: None,
            stdout: WireText::default(),
            stderr: reason,
        }
    }
}

/// A positive duration with the text `str(timeout)` gives for it.
#[derive(Clone, Debug)]
pub struct RunLimit {
    span: Duration,
    text: String,
}

impl RunLimit {
    pub fn seconds(count: u32) -> RunLimit {
        RunLimit {
            span: Duration::from_secs(u64::from(count)),
            text: count.to_string(),
        }
    }

    /// The limit a caller's `timeout` value means. An `int` or a finite `float`; zero and negative values are an
    /// already expired deadline (the child starts, is killed and `TimeoutExpired` follows, as in the original).
    pub fn from_value(timeout: &Record) -> Result<RunLimit, Failure> {
        let unsupported = |message: &str| Failure::builtin(ErrorKind::UnsupportedInput, message);
        let (seconds, text) = match timeout {
            Record::Integer(number) => (
                number
                    .parse::<num_bigint::BigInt>()
                    .expect("validated integer")
                    .to_f64()
                    .unwrap_or(f64::INFINITY),
                number.clone(),
            ),
            Record::Float(number) => (*number, float_repr(*number)),
            _ => return Err(unsupported(
                "timeout must be an int or a float (no deadline and other types are not modelled)",
            )),
        };
        if !seconds.is_finite() {
            return Err(unsupported("timeout must be a finite number"));
        }
        let span = if seconds <= 0.0 {
            Duration::ZERO
        } else {
            Duration::try_from_secs_f64(seconds)
                .ok()
                .filter(|span| std::time::Instant::now().checked_add(*span).is_some())
                .ok_or_else(|| unsupported("timeout is beyond the representable clock range"))?
        };
        Ok(RunLimit { span, text })
    }

    /// A limit of whole milliseconds (the text is `str(float)` of the seconds, as the original shows a float timeout).
    pub fn millis(count: u64) -> RunLimit {
        RunLimit {
            span: Duration::from_millis(count),
            text: float_repr(count as f64 / 1000.0),
        }
    }

    pub fn span(&self) -> Duration {
        self.span
    }

    pub fn text(&self) -> &str {
        &self.text
    }
}

/// The words of a command line: each as the operating system gets it, and as `repr` shows it.
struct CommandLine {
    words: Vec<OsString>,
    shown: Vec<Record>,
}

fn command_line(argv: &Record) -> Result<CommandLine, Failure> {
    let Record::Array(items) = argv else {
        return Err(Failure::builtin(
            ErrorKind::UnsupportedInput,
            "argv must be a list (a string command line and other types are not modelled)",
        ));
    };
    let words = items
        .iter()
        .map(|argument| exec_argument(crate::campaign_record::CampaignField::Open(argument)))
        .collect::<Result<Vec<_>, _>>()?;
    if words.is_empty() {
        return Err(Failure::builtin(
            ErrorKind::IndexError,
            "list index out of range",
        ));
    }
    Ok(CommandLine {
        words,
        shown: items.clone(),
    })
}

/// `subprocess.run(argv, capture_output=True, text=True, timeout=...)` with every failure raised: the output is
/// decoded as strict UTF-8 with universal newlines, stdout first.
pub fn capture_text(
    argv: &Record,
    limit: &RunLimit,
    settings: &ChildSettings,
) -> Result<RunOutput, Failure> {
    let line = command_line(argv)?;
    let captured = run_captured_in_with_display(
        &line.words,
        || Record::Array(line.shown).repr(),
        limit.span(),
        limit.text(),
        settings,
    )?;
    decode(captured)
}

fn decode(captured: Captured) -> Result<RunOutput, Failure> {
    let stdout = captured_text(&captured.stdout)?;
    let stderr = captured_text(&captured.stderr)?;
    Ok(RunOutput {
        code: Some(captured.status),
        stdout,
        stderr,
    })
}

/// `except (OSError, subprocess.SubprocessError)`: the failures `_run` turns into a value.
fn is_caught_by_run(failure: &Failure) -> bool {
    matches!(
        failure.kind(),
        Some(
            ErrorKind::TimeoutExpired
                | ErrorKind::OsError
                | ErrorKind::PermissionError
                | ErrorKind::FileNotFoundError
                | ErrorKind::ProcessLookupError
                | ErrorKind::InterruptedError
                | ErrorKind::ChildProcessError
                | ErrorKind::BlockingIOError
                | ErrorKind::FileExistsError
                | ErrorKind::NotADirectoryError
                | ErrorKind::IsADirectoryError
                | ErrorKind::BrokenPipeError
                | ErrorKind::ConnectionAbortedError
                | ErrorKind::ConnectionResetError
                | ErrorKind::TimeoutError
                | ErrorKind::ConnectionRefusedError
        )
    )
}

/// `_run(argv, timeout)`: a process that cannot start or runs past the limit is `(None, "", str(exception))`; a
/// decoding failure of its output and a malformed command line are not caught.
pub fn run(argv: &Record, timeout: &Record) -> Result<RunOutput, Failure> {
    let limit = RunLimit::from_value(timeout)?;
    let line = command_line(argv)?;
    run_limited(
        &line.words,
        || Record::Array(line.shown).repr(),
        &limit,
        false,
    )
}

/// Runs a child with the resolver's error mapping and optional group cleanup at the deadline.
fn run_limited(
    command: &[OsString],
    display_command: impl FnOnce() -> String,
    limit: &RunLimit,
    own_process_group: bool,
) -> Result<RunOutput, Failure> {
    let settings = ChildSettings {
        own_process_group,
        ..ChildSettings::default()
    };
    match run_captured_in_with_display(
        command,
        display_command,
        limit.span(),
        limit.text(),
        &settings,
    )
    .map(decode)
    {
        Ok(decoded) => decoded,
        Err(failure) if is_caught_by_run(&failure) => {
            Ok(RunOutput::not_run(failure.message().into()))
        }
        Err(failure) => Err(failure),
    }
}

// ── resolve ─────────────────────────────────────────────────────────────────────

/// `(rc, topology | None, source or reason)`.
#[derive(Clone, Debug)]
pub struct Resolution {
    pub code: i32,
    pub topology: Record,
    pub why: WireText,
}

impl Resolution {
    /// The tuple as a JSON-like array.
    pub fn to_value(&self) -> Record {
        Record::Array(vec![
            record_int(self.code),
            self.topology.clone(),
            record_points(self.why.clone()),
        ])
    }
}

pub(crate) struct TopologyResolution {
    pub(crate) code: i32,
    pub(crate) topology: CampaignRecord,
    pub(crate) why: WireText,
}

impl TopologyResolution {
    fn without_topology(code: i32, why: WireText) -> Self {
        Self {
            code,
            topology: CampaignRecord::NULL,
            why,
        }
    }
}

/// The last `QUOTED_TAIL` characters of the stripped text (`text.strip()[-300:]`).
fn quoted_tail(text: &WireText) -> WireText {
    let points = text.strip();
    let points = points.code_points().collect::<Vec<_>>();
    let from = points.len().saturating_sub(QUOTED_TAIL);
    WireText::from_code_points(points[from..].to_vec())
}

/// `json.loads(out) if out.strip() else None`, where a text that is not JSON is `None` and a document nested beyond
/// the interpreter's recursion limit is the `RecursionError` it raises.
fn owner_verdict(out: &WireText) -> Result<Option<CampaignRecord>, Failure> {
    if out.strip().is_empty() {
        return Ok(None);
    }
    match CampaignRecord::parse_text(out) {
        Ok(value) => Ok(Some(value)),
        Err(error @ wire::Error::TooDeep { .. }) => {
            Err(crate::repeat_api_cli::wire_load_failure(&error))
        }
        Err(_) => Ok(None),
    }
}

fn unterraformed(why: WireText) -> TopologyResolution {
    TopologyResolution::without_topology(EXIT_UNTERRAFORMED, why)
}

fn unresolved(why: WireText) -> TopologyResolution {
    TopologyResolution::without_topology(EXIT_UNRESOLVED, why)
}
/// `resolve(repo, python=None)`: the topology of the checkout `repo`, from the parity predicate's verdict.
///
/// No manifest at all is "not terraformed" (3); a predicate that cannot judge, a RED verdict or one without a topology
/// is "unresolved" (5); a verdict whose manifest leg is not `ok` is "not terraformed" (3). Reads only. The predicate is
/// the native helper whether or not the checkout holds `topology_parity.py`. A truthy `python` (or a context built from
/// a non-empty [`PYTHON_ENV`]) asks for the retired interpreter route and is a [`Failure::ResolveTopologyConfiguration`].
pub fn resolve(
    repo: &Record,
    python: &Record,
    context: &ResolveContext,
) -> Result<Resolution, Failure> {
    let outcome = resolve_fields(
        CampaignField::Open(repo),
        CampaignField::Open(python),
        context,
    )?;
    Ok(Resolution {
        code: outcome.code,
        topology: outcome.topology.into_open(),
        why: outcome.why,
    })
}

pub(crate) fn resolve_fields(
    repo: CampaignField<'_>,
    python: CampaignField<'_>,
    context: &ResolveContext,
) -> Result<TopologyResolution, Failure> {
    if python.truthy() {
        return Err(retired_route(&crate::wire_text::wire_text(
            &python.display_text(),
        )));
    }
    resolve_repository(context, || ospath::fspath_field(repo))
}

// Bind the repository argument after the retired route check, including for wire callers.
pub(crate) fn resolve_repository(
    context: &ResolveContext,
    repo: impl FnOnce() -> Result<WireText, Failure>,
) -> Result<TopologyResolution, Failure> {
    if let Some(named) = &context.retired_interpreter {
        return Err(retired_route(named));
    }
    let repo = ospath::abspath(&repo()?)?;
    if manifests_of(&repo).is_empty() {
        return Ok(unterraformed(wire_text(
            "output/*/manifest.yaml 이 한 장도 없다(토폴로지 사실 부재 · 존재는 policy:TERRAFORM_FLAG_GATE 의 몫). \
             terraforming_node 로 manifest 를 채우거나 --topology 를 명시하라",
        )));
    }
    let Some(helper) = context.helper_path() else {
        return Err(Failure::ResolveTopologyConfiguration(format!(
                "the native topology helper `{HELPER_NAME}` is not installed next to this program; build the package's normal binaries (it is the Rust owner of `topology_parity.sh`; nothing else is tried)"
            )));
    };
    let argv = [
        os_text(helper.as_os_str().as_bytes()),
        wire_text("evaluate"),
        wire_text("--repo"),
        repo,
        wire_text("--format"),
        wire_text("json"),
    ];
    let command = argv
        .iter()
        .map(|word| crate::pyfs::os_string(word).map_err(crate::pyfs::FsFailure::into_failure))
        .collect::<Result<Vec<_>, _>>()?;
    let owner = run_limited(
        &command,
        || {
            format!(
                "[{}]",
                argv.iter()
                    .map(WireText::repr)
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        },
        &if context.outer_ms == u64::from(RUN_TIMEOUT_SECONDS) * 1000 {
            RunLimit::seconds(RUN_TIMEOUT_SECONDS)
        } else {
            RunLimit::millis(context.outer_ms)
        },
        true,
    )?;
    let verdict = owner_verdict(&owner.stdout)?;
    let code = owner.code;
    let usable = matches!(code, Some(0 | 5));
    let Some(verdict) = verdict
        .as_ref()
        .map(CampaignRecord::value)
        .filter(|v| usable && v.is_object())
    else {
        let evidence = if owner.stderr.is_empty() {
            &owner.stdout
        } else {
            &owner.stderr
        };
        let shown_code = code.map_or(wire_text("None"), |code| wire_text(&code.to_string()));
        return Ok(unresolved(cat!(
            "4자일치 판정자가 판정하지 못했다(rc=",
            &shown_code,
            "): ",
            &quoted_tail(evidence),
        )));
    };
    let passed = verdict.get_or_null("verdict")?.text_is("PASS");
    let topology = verdict.get_or_null("topology")?;
    if !passed || !topology.truthy() {
        let reasons = match verdict.get("reasons") {
            Some(reasons) if reasons.truthy() => reasons.join_text(" / ")?,
            _ => wire_text("사유 없음"),
        };
        return Ok(unresolved(
            cat!(
                "4자일치 RED — ",
                &reasons,
                " (자동 교정하지 않는다 · 체크아웃 전환인지 선언 수정인지는 사람이 정한다 · 급하면 --topology 명시)",
            ),
        ));
    }
    let legs = verdict.get_or_null("legs")?;
    let leg = legs.optional_member("manifest")?;
    let status = leg.optional_member("status")?;
    if !status.text_is("ok") {
        return Ok(unterraformed(
            cat!(
                "체크아웃 통로 output/",
                &topology.display_text(),
                " 의 manifest 다리가 ",
                &wire_text(&status.repr()),
                " 다 — 브랜치 필터만으로는 토폴로지를 고르지 않는다(사실 권위 부재). terraforming_node 로 채우거나 --topology 를 명시하라",
            ),
        ));
    }
    let judged = verdict.get_or_null("legs_judged")?;
    let judged = if judged.truthy() {
        judged.join_text(",")?
    } else {
        WireText::default()
    };
    Ok(TopologyResolution {
        code: EXIT_OK,
        topology: topology.to_record(),
        why: cat!(
            "topology_parity(4자일치 PASS · 판정 다리 ",
            &judged,
            " · manifest=",
            &leg.get_or_null("path")?.display_text(),
            ")",
        ),
    })
}
