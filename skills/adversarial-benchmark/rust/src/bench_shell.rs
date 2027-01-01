//! `bench_shell`: the native replacement of the small Python programs the benchmark shell scripts started inline
//! (`python3 -c ...` and `python3 - <<'PY'`). The former Python programs are named, typed operations with the arguments,
//! environment variables and standard input their scripts provided.
//!
//! A ported operation reads what the original read, in the original's order, and its observable result is the original's:
//! the printed lines, the files it writes (including the part of a file an interrupted `json.dump` leaves), the exit
//! status and, for an exception nothing catches, `Class: message` after the traceback marker. Values keep Python's
//! truthiness, `str()` and `int()` rules through native records, so an odd document gives the answer Python gave.
//!
//! The operations that apply a rule another native owner already holds call that owner (the bench-mode record
//! reader, the events-scan summary, the lite-verdict reader, the GPU key, the dataset argument builders); no rule is
//! restated here.
use crate::error::ErrorKind;

mod broad;
mod document;
mod envelope;
mod native_attachment;
mod native_resource;
mod projection;
mod run_metrics;
mod selftest;
mod sweep_path;

use crate::assemble_sweep_meta::{current_utc_text, EnvSource, ProcessEnv};
use crate::cli::{write_stderr, Streams, TRACEBACK_HEADER};
use crate::guidellm::Failure;
use agent_runtime_support::json::wire::Text;
use agent_runtime_support::repr_text::exact::repr_str;
use role_contract::build_method::{read_installed, BuildMethod, Error};
use std::ffi::{OsStr, OsString};
use std::path::Path;

pub(crate) const PROGRAM: &str = "bench_shell";
const USAGE: &str = "usage: bench_shell OPERATION [ARGUMENT ...] | --self-test\n";

/// The named operations used by the benchmark shell scripts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    BroadInit,
    BroadCell,
    /// plan_26111708 B L12: the cell record of a standalone `sweep_bench.sh --campaign-cell` (same builder as `broad-cell`).
    CampaignCellRecord,
    ProvenanceStatus,
    MeasurementOk,
    BroadMeasurementOk,
    CellOutcome,
    EventReason,
    LiteRawStatus,
    VoidReasonSource,
    NodeId,
    EventsScanned,
    JudgeModelTp,
    JudgeLog,
    Verdict,
    Authority,
    JsonEscapeStdin,
    LiteVerdict,
    MaxLevel,
    MaxIndex,
    DatasetKind,
    ImageRef,
    ToolVersion,
    ToolSidecar,
    NativeToolVersion,
    NativeToolRun,
    NativeToolSidecar,
    WarmFraction,
    TokenizerRemoteModules,
    FloorMib,
    ColumnMapper,
    PrefixSnapshot,
    PrefixRecord,
    SweepPath,
    ExtractDataset,
    DryKnobs,
    PriorLevels,
    ReadLiteVerdict,
    BenchModeLog,
    DataArg,
    ResolveBuildMethod,
    NativeAttachment,
    NativeResourceCheck,
    NativeResourceReply,
    NativeResourceLite,
    NativeResourceLiteAdmission,
    NativeResourceSuccessor,
    NativeToolInstallation,
}

const OPERATIONS: &[(&str, Operation)] = &[
    ("broad-init", Operation::BroadInit),
    ("broad-cell", Operation::BroadCell),
    ("campaign-cell-record", Operation::CampaignCellRecord),
    ("provenance-status", Operation::ProvenanceStatus),
    ("measurement-ok", Operation::MeasurementOk),
    ("broad-measurement-ok", Operation::BroadMeasurementOk),
    ("cell-outcome", Operation::CellOutcome),
    ("event-reason", Operation::EventReason),
    ("lite-raw-status", Operation::LiteRawStatus),
    ("void-reason-source", Operation::VoidReasonSource),
    ("node-id", Operation::NodeId),
    ("events-scanned", Operation::EventsScanned),
    ("judge-model-tp", Operation::JudgeModelTp),
    ("judge-log", Operation::JudgeLog),
    ("verdict", Operation::Verdict),
    ("authority", Operation::Authority),
    ("json-escape-stdin", Operation::JsonEscapeStdin),
    ("lite-verdict", Operation::LiteVerdict),
    ("max-level", Operation::MaxLevel),
    ("max-index", Operation::MaxIndex),
    ("dataset-kind", Operation::DatasetKind),
    ("image-ref", Operation::ImageRef),
    ("tool-version", Operation::ToolVersion),
    ("tool-sidecar", Operation::ToolSidecar),
    ("native-tool-version", Operation::NativeToolVersion),
    ("native-tool-run", Operation::NativeToolRun),
    ("native-tool-sidecar", Operation::NativeToolSidecar),
    ("warm-fraction", Operation::WarmFraction),
    ("tokenizer-remote-modules", Operation::TokenizerRemoteModules),
    ("floor-mib", Operation::FloorMib),
    ("column-mapper", Operation::ColumnMapper),
    ("prefix-snapshot", Operation::PrefixSnapshot),
    ("prefix-record", Operation::PrefixRecord),
    ("sweep-path", Operation::SweepPath),
    ("extract-dataset", Operation::ExtractDataset),
    ("dry-knobs", Operation::DryKnobs),
    ("prior-levels", Operation::PriorLevels),
    ("read-lite-verdict", Operation::ReadLiteVerdict),
    ("bench-mode-log", Operation::BenchModeLog),
    ("data-arg", Operation::DataArg),
    ("resolve-build-method", Operation::ResolveBuildMethod),
    ("native-attachment", Operation::NativeAttachment),
    ("native-resource-check", Operation::NativeResourceCheck),
    ("native-resource-reply", Operation::NativeResourceReply),
    ("native-resource-lite", Operation::NativeResourceLite),
    (
        "native-resource-lite-admit",
        Operation::NativeResourceLiteAdmission,
    ),
    (
        "native-resource-successor",
        Operation::NativeResourceSuccessor,
    ),
    (
        "native-tool-installation",
        Operation::NativeToolInstallation,
    ),
];

/// The names of every operation, in the order the program documents them.
pub fn operation_names() -> impl Iterator<Item = &'static str> {
    OPERATIONS.iter().map(|&(name, _)| name)
}

impl Operation {
    pub fn named(name: &str) -> Option<Operation> {
        OPERATIONS
            .iter()
            .find(|(own, _)| name == *own)
            .map(|&(_, operation)| operation)
    }

    pub fn name(self) -> &'static str {
        OPERATIONS
            .iter()
            .find(|&&(_, own)| own == self)
            .map(|&(name, _)| name)
            .expect("every operation is listed")
    }

    /// Which positional arguments are paths or opaque arguments forwarded to the native runner.
    fn os_argument(self, index: usize) -> bool {
        match self {
            Self::SweepPath => matches!(index, 0 | 2),
            Self::NativeToolInstallation | Self::ExtractDataset => matches!(index, 0 | 1),
            Self::NativeResourceCheck => matches!(index, 0 | 7 | 8),
            Self::NativeResourceLite => matches!(index, 0 | 6),
            Self::NativeToolRun => index == 0 || index >= 8,
            Self::DataArg => index == 1,
            Self::BroadInit
            | Self::BroadCell
            | Self::CampaignCellRecord
            | Self::MeasurementOk
            | Self::BroadMeasurementOk
            | Self::CellOutcome
            | Self::NodeId
            | Self::JudgeModelTp
            | Self::JudgeLog
            | Self::Verdict
            | Self::Authority
            | Self::LiteVerdict
            | Self::DatasetKind
            | Self::NativeToolSidecar
            | Self::ColumnMapper
            | Self::PrefixRecord
            | Self::DryKnobs
            | Self::PriorLevels
            | Self::ReadLiteVerdict
            | Self::TokenizerRemoteModules
            | Self::ResolveBuildMethod
            | Self::NativeAttachment
            | Self::NativeResourceReply
            | Self::NativeResourceLiteAdmission
            | Self::NativeResourceSuccessor => index == 0,
            _ => false,
        }
    }

    /// Whether the original read standard input.
    fn reads_stdin(self) -> bool {
        matches!(
            self,
            Operation::ProvenanceStatus
                | Operation::EventReason
                | Operation::LiteRawStatus
                | Operation::VoidReasonSource
                | Operation::EventsScanned
                | Operation::JsonEscapeStdin
                | Operation::ImageRef
                | Operation::ToolVersion
                | Operation::ToolSidecar
                | Operation::FloorMib
                | Operation::PrefixSnapshot
                | Operation::BenchModeLog
        )
    }
}

/// How an operation ended before its last line: `SystemExit(status)` or an exception nothing catches.
#[derive(Debug)]
pub(crate) enum Stop {
    Exit(i32),
    Raise(Failure),
}

impl From<Failure> for Stop {
    fn from(failure: Failure) -> Self {
        Stop::Raise(failure)
    }
}

pub(crate) type Done = Result<(), Stop>;

/// Output from a shell operation. Filesystem lines keep native path bytes, and serialized
/// open JSON retains the encoding rules of its stream.
enum Line {
    Text(String),
    Json(Text<'static>),
    Filesystem(Vec<u8>),
}

#[derive(Default)]
pub struct Console {
    lines: Vec<Line>,
    errors: String,
}

impl Console {
    pub(crate) fn print(&mut self, text: impl Into<String>) {
        self.lines.push(Line::Text(text.into()));
    }

    pub(crate) fn print_json(&mut self, text: Text<'static>) {
        self.lines.push(Line::Json(text));
    }

    pub(crate) fn print_json_with_prefix(&mut self, prefix: String, document: &Text<'_>) {
        let mut line = Text::from(prefix);
        line.push_text(document);
        self.print_json(line);
    }

    pub(crate) fn print_path(&mut self, prefix: &str, path: &Path, suffix: &str) {
        let mut bytes = prefix.as_bytes().to_vec();
        bytes.extend_from_slice(path.as_os_str().as_encoded_bytes());
        bytes.extend_from_slice(suffix.as_bytes());
        self.lines.push(Line::Filesystem(bytes));
    }

    pub(crate) fn print_paths(&mut self, paths: impl IntoIterator<Item = std::path::PathBuf>) {
        let mut bytes = Vec::new();
        for (index, path) in paths.into_iter().enumerate() {
            if index != 0 {
                bytes.push(b'\n');
            }
            bytes.extend_from_slice(path.as_os_str().as_encoded_bytes());
        }
        self.lines.push(Line::Filesystem(bytes));
    }

    pub(crate) fn warn(&mut self, text: &str) {
        self.errors.push_str(text);
    }
}

/// The operation's native arguments, environment, raw standard input and clock.
pub struct Context<'a> {
    pub args: &'a [OsString],
    pub env: &'a dyn EnvSource,
    pub stdin: Vec<u8>,
    pub clock: &'a dyn Fn() -> String,
}

pub(crate) fn argument_text(value: &OsStr) -> Result<&str, &'static str> {
    value.to_str().ok_or("text argument is not valid UTF-8")
}

impl Context<'_> {
    fn os_argument(&self, position: usize) -> Result<&OsStr, Failure> {
        self.args
            .get(position)
            .map(OsString::as_os_str)
            .ok_or_else(|| Failure::builtin(ErrorKind::IndexError, "list index out of range"))
    }

    pub(crate) fn argument(&self, position: usize) -> Result<&str, Failure> {
        argument_text(self.os_argument(position)?)
            .map_err(|message| Failure::builtin(ErrorKind::UnicodeError, message))
    }

    pub(crate) fn path(&self, position: usize) -> Result<&Path, Failure> {
        self.os_argument(position).map(Path::new)
    }

    fn required_os(&self, name: &str) -> Result<OsString, Failure> {
        self.env
            .get(name)
            .ok_or_else(|| Failure::Builtin(ErrorKind::KeyError, repr_str(name)))
    }

    pub(crate) fn required(&self, name: &str) -> Result<String, Failure> {
        env_text(name, self.required_os(name)?)
    }

    pub(crate) fn required_path(&self, name: &str) -> Result<std::path::PathBuf, Failure> {
        self.required_os(name).map(Into::into)
    }

    pub(crate) fn variable(&self, name: &str) -> Result<Option<String>, Failure> {
        self.env
            .get(name)
            .map(|value| env_text(name, value))
            .transpose()
    }

    pub(crate) fn non_empty(&self, name: &str) -> Result<Option<String>, Failure> {
        Ok(self.variable(name)?.filter(|value| !value.is_empty()))
    }
}

fn env_text(name: &str, value: OsString) -> Result<String, Failure> {
    value.into_string().map_err(|_| {
        Failure::Builtin(
            ErrorKind::UnicodeError,
            format!("environment variable {name} is not valid UTF-8"),
        )
    })
}

/// How a whole operation ended.
#[derive(Debug, PartialEq)]
pub enum Ending {
    /// The last line was reached: status 0.
    Finished,
    /// `sys.exit(status)` or `raise SystemExit(status)`: the status, nothing more to say.
    Exit(i32),
    /// An exception nothing catches: the traceback marker and `Class: message`, status 1.
    Raised(Failure),
}

/// Runs one operation to its end; the console holds what was printed whether or not it finished.
pub fn execute(operation: Operation, context: &Context<'_>, console: &mut Console) -> Ending {
    match perform(operation, context, console) {
        Ok(()) | Err(Stop::Exit(0)) => Ending::Finished,
        Err(Stop::Exit(status)) => Ending::Exit(status),
        Err(Stop::Raise(failure)) => Ending::Raised(failure),
    }
}

fn perform(operation: Operation, context: &Context<'_>, console: &mut Console) -> Done {
    match operation {
        Operation::BroadInit => broad::init(context, console),
        Operation::BroadCell => broad::cell(context, console),
        Operation::CampaignCellRecord => broad::campaign_cell(context, console),
        Operation::ProvenanceStatus => projection::provenance_status(context, console),
        Operation::MeasurementOk => projection::measurement_ok(context),
        Operation::BroadMeasurementOk => projection::broad_measurement_ok(context),
        Operation::CellOutcome => projection::cell_outcome(context, console),
        Operation::EventReason => projection::event_reason(context, console),
        Operation::LiteRawStatus => projection::stdin_member(context, console, "lite_raw_status"),
        Operation::VoidReasonSource => {
            projection::stdin_member(context, console, "void_reason_source")
        }
        Operation::NodeId => projection::file_member(context, console, "node_id"),
        Operation::EventsScanned => projection::events_scanned(context, console),
        Operation::JudgeModelTp => projection::judge_model_tp(context, console),
        Operation::JudgeLog => projection::judge_log(context, console),
        Operation::Verdict => projection::file_member(context, console, "verdict"),
        Operation::Authority => projection::authority(context, console),
        Operation::JsonEscapeStdin => projection::json_escape_stdin(context, console),
        Operation::LiteVerdict => projection::lite_verdict(context, console),
        Operation::MaxLevel => envelope::max_level(context, console),
        Operation::MaxIndex => envelope::max_index(context, console),
        Operation::DatasetKind => projection::dataset_kind(context, console),
        Operation::ImageRef => projection::stdin_required(context, console, "image_ref"),
        // The `version` of a resolve_guidellm resolution: the GuideLLM release the bench runs (D7).
        Operation::ToolVersion => projection::stdin_required(context, console, "version"),
        Operation::ToolSidecar => projection::tool_sidecar(context),
        Operation::NativeToolVersion => projection::native_tool_version(context, console),
        Operation::NativeToolRun => native_resource::measure(context, console),
        Operation::NativeToolSidecar => projection::native_tool_sidecar(context),
        Operation::WarmFraction => run_metrics::warm_fraction(context, console),
        Operation::TokenizerRemoteModules => projection::tokenizer_remote_modules(context, console),
        Operation::FloorMib => projection::stdin_required(context, console, "floor_mib"),
        Operation::ColumnMapper => projection::column_mapper(context, console),
        Operation::PrefixSnapshot => run_metrics::prefix_snapshot(context, console),
        Operation::PrefixRecord => run_metrics::prefix_record(context, console),
        Operation::SweepPath => sweep_path::sweep_path(context, console),
        Operation::ExtractDataset => projection::extract_dataset(context),
        Operation::DryKnobs => projection::dry_knobs(context, console),
        Operation::PriorLevels => projection::prior_levels(context, console),
        Operation::ReadLiteVerdict => projection::read_lite_verdict(context, console),
        Operation::BenchModeLog => projection::bench_mode_log(context, console),
        Operation::DataArg => projection::data_arg(context, console),
        Operation::NativeAttachment => native_attachment::read(context, console),
        Operation::NativeResourceCheck => native_resource::check(context, console),
        Operation::NativeResourceReply => native_resource::reply(context, console),
        Operation::NativeResourceLite => native_resource::lite(context, console),
        Operation::NativeResourceLiteAdmission => native_resource::lite_admit(context, console),
        Operation::NativeResourceSuccessor => native_resource::successor(context, console),
        Operation::NativeToolInstallation => projection::native_tool_installation(context, console),
        Operation::ResolveBuildMethod => resolve_build_method(context.args, console),
    }
}

fn resolve_build_method(args: &[OsString], console: &mut Console) -> Done {
    fn resolve(args: &[OsString]) -> Result<BuildMethod, String> {
        let (repo, topology, requested) = match args {
            [repo, topology] => (repo, topology, None),
            [repo, topology, requested] => (repo, topology, Some(requested)),
            _ => {
                return Err(
                    "usage: bench_shell resolve-build-method REPO single|multi [docker|native]"
                        .into(),
                );
            }
        };
        if repo.is_empty() {
            return Err("repository path must be nonempty".into());
        }
        let topology = topology
            .to_str()
            .ok_or("topology must be single or multi")?;
        let requested = requested
            .map(|value| {
                value
                    .to_str()
                    .ok_or(Error::InvalidMethod)?
                    .parse::<BuildMethod>()
            })
            .transpose()
            .map_err(|error| error.to_string())?;
        let policy =
            read_installed(Path::new(repo), topology).map_err(|error| error.to_string())?;
        policy
            .resolve(requested, None)
            .map_err(|error| error.to_string())
    }

    match resolve(args) {
        Ok(method) => {
            console.print(method.as_str());
            Ok(())
        }
        Err(error) => {
            console.warn(&format!("[{PROGRAM}] resolve-build-method: {error}\n"));
            Err(Stop::Exit(role_contract::EXIT_USAGE))
        }
    }
}

/// The name a traceback prints for the class of a failure.
fn traceback_class(class: &str) -> String {
    match class {
        "JSONDecodeError" => "json.decoder.JSONDecodeError".to_string(),
        other => other.to_string(),
    }
}

/// Runs the program and returns its exit status. `args` excludes the program name.
pub fn run(args: &[OsString], io: &mut Streams<'_>) -> i32 {
    let status = dispatch(args, io);
    io.finish(status)
}

fn dispatch(args: &[OsString], io: &mut Streams<'_>) -> i32 {
    let Some(first) = args.first() else {
        write_stderr(io, USAGE);
        return 2;
    };
    let Ok(first) = argument_text(first) else {
        write_stderr(
            io,
            &format!("{USAGE}[{PROGRAM}] ERROR operation name is not valid UTF-8\n"),
        );
        return 2;
    };
    if first == "--self-test" && args.len() == 1 {
        return selftest::run(io);
    }
    let Some(operation) = Operation::named(first) else {
        write_stderr(
            io,
            &format!("{USAGE}[{PROGRAM}] ERROR 알 수 없는 연산: {first}\n"),
        );
        return 2;
    };
    if let Some((index, _)) = args[1..]
        .iter()
        .enumerate()
        .find(|(index, value)| !operation.os_argument(*index) && value.to_str().is_none())
    {
        write_stderr(
            io,
            &format!(
                "{USAGE}[{PROGRAM}] ERROR argument {} is not valid UTF-8\n",
                index + 1
            ),
        );
        return 2;
    }
    let stdin = if operation.reads_stdin() {
        match read_stdin(&mut *io.stdin) {
            Ok(text) => text,
            // Every operation that reads standard input does so before anything else it prints or writes, so a failed
            // read ends the run with nothing done, as the interpreter's `sys.stdin.read()` did.
            Err(failure) => return emit(io, &Console::default(), Ending::Raised(failure)),
        }
    } else {
        Vec::new()
    };
    let context = Context {
        args: &args[1..],
        env: &ProcessEnv,
        stdin,
        clock: &current_utc_text,
    };
    let mut console = Console::default();
    let ended = execute(operation, &context, &mut console);
    emit(io, &console, ended)
}

/// Read standard input once and preserve its bytes until the operation decodes it.
fn read_stdin(reader: &mut dyn std::io::Read) -> Result<Vec<u8>, Failure> {
    let mut bytes = Vec::new();
    match reader.read_to_end(&mut bytes) {
        Ok(_) => Ok(bytes),
        Err(error) => Err(crate::json_stream::stream_failure(&error)),
    }
}

/// Writes what the operation printed and turns its ending into the exit status, as the interpreter would.
pub(crate) fn emit(io: &mut Streams<'_>, console: &Console, ended: Ending) -> i32 {
    let mut stderr_so_far = console.errors.clone();
    for line in &console.lines {
        let printed = match line {
            Line::Text(text) => io.print(text),
            Line::Json(document) => io.print_wire(document),
            Line::Filesystem(bytes) => io.print_encoded(bytes),
        };
        if let Err(failure) = printed {
            stderr_so_far.push_str(TRACEBACK_HEADER);
            stderr_so_far.push_str(&format!("{}\n", failure.line()));
            write_stderr(io, &stderr_so_far);
            return 1;
        }
    }
    let status = match ended {
        Ending::Finished => 0,
        Ending::Exit(status) => status,
        Ending::Raised(failure) => {
            stderr_so_far.push_str(TRACEBACK_HEADER);
            stderr_so_far.push_str(&traceback_class(failure.class()));
            if !failure.message().is_empty() {
                stderr_so_far.push_str(": ");
                stderr_so_far.push_str(&failure.message());
            }
            stderr_so_far.push('\n');
            1
        }
    };
    write_stderr(io, &stderr_so_far);
    status
}

#[cfg(test)]
mod tests {
    use super::read_stdin;
    use std::io::{Error, Read};

    /// Gives its bytes, then fails.
    struct FailsAfter<'a>(&'a [u8]);

    impl Read for FailsAfter<'_> {
        fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
            if self.0.is_empty() {
                return Err(Error::from_raw_os_error(21));
            }
            let count = self.0.len().min(buffer.len());
            buffer[..count].copy_from_slice(&self.0[..count]);
            self.0 = &self.0[count..];
            Ok(count)
        }
    }

    #[test]
    fn a_read_error_after_some_bytes_is_the_python_error_and_the_bytes_are_dropped() {
        let failure = read_stdin(&mut FailsAfter(b"partial\n")).expect_err("the read fails");
        assert_eq!(failure.class(), "IsADirectoryError");
        assert_eq!(failure.message(), "[Errno 21] Is a directory");
    }

    #[test]
    fn a_complete_read_keeps_carriage_returns_and_undecodable_bytes() {
        let text = read_stdin(&mut &b"a\r\n\xff"[..]).expect("reads");
        assert_eq!(text, b"a\r\n\xff");
    }

    #[test]
    fn other_error_numbers_use_their_python_classes() {
        struct Fails(i32);
        impl Read for Fails {
            fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
                Err(Error::from_raw_os_error(self.0))
            }
        }
        let failure = read_stdin(&mut Fails(5)).expect_err("EIO");
        assert_eq!(
            (failure.class(), failure.message()),
            ("OSError", "[Errno 5] Input/output error".to_string())
        );
    }
}
