//! Command line of `scan_node` (P3): `main()` of the original `scan_node.py` over the P1 business (`role_contract::scan_node*`) and
//! the P2 probes (`role_contract::scan_node_probe`), with the original's argparse interface ([`SCAN_NODE`]: usage, help and error text
//! byte-for-byte, the logical program name `scan_node.py`) and the original's order of effects: the argument parse, the
//! `--emit-manifest` interview gate, the interconnect scan, the local scan envelope, the node entries, the peer check, the
//! three-way assertion inputs, the egress axis, the gate, the sub-host homogeneity, the manifest emission, the JSON
//! envelope and the emission block.
//!
//! **Boundaries (visible, never retried in Python).**
//! * `--self-test` is the original's own regression harness (it needs the original source): it is refused here with status 3 and a
//!   named message; `scan_node.py` runs it through the exact original owner (route `CompatOriginalCli`).
//! * An uncaught Python exception ends with the traceback marker and the final `Class: message` line only (frames are not
//!   reproduced); a shape the port does not carry (`Failure::Unsupported`) ends with status 3 and its reason.
//!
//! **Effects.** The probes are real (`scan_node_host`); in this module the host-local facts (`platform.node()`,
//! `getpass.getuser()`, `os.getcwd()`, `os.path.isdir`) come from [`Local`], so an own check can hand in fixed values.

use crate::argv::{parse_with, ActionDef, Conversion, Kind, Outcome, Spec};
use crate::campaign_record::{CampaignField as ReportField, CampaignRecord as ScanReport};
use crate::cli::{on_large_stack, write_stderr, PrintFailure, Streams, TRACEBACK_HEADER};
use crate::scan_node_boundary::ScanClock;
use crate::scan_node_build_method::{self as method_cli, CAPABILITY_FLAG, METHOD_FLAG};
use crate::terminal;
use agent_runtime_support::decimal::BigInt;
use agent_runtime_support::json::wire::Text;
use agent_runtime_support::serde_json::Value;
use agent_runtime_support::yaml;
use role_contract::build_method::BuildMethod;
use role_contract::scan_node::{
    self as scan, Failure, GateReportValue, ObservedGate, Res, ScanTopology,
};
use role_contract::scan_node_files::{self as files, Files, ManifestReadError};
use role_contract::scan_node_manifest::{self as manifest, ManifestScan, ScannedNode};
use role_contract::scan_node_probe::{self as probe, Host};
use std::cell::RefCell;
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

/// Exit status of a boundary the port does not carry.
pub const EXIT_BOUNDARY: i32 = 3;

/// `scan_node.sh --narrow-env-mode` (plan_26112012 #2, the main side; a correction, run only at its approved step). It is decided
/// before the argparse interface (like `--p1-self-check`), so the original's usage and help stay as they were.
pub const NARROW_ENV_MODE_FLAG: &str = "--narrow-env-mode";
/// The lexical launcher path used to locate the workspace.
pub const OWNER_ENV: &str = "SCAN_NODE_OWNER_PATH";

/// Where the launcher sits under the workspace root that its owner path (`SCAN_NODE_OWNER_PATH`) names.
const OWNER_DIR_REL: &str = "skills/terraforming_node/scripts";
/// `--narrow-env-mode`: no workspace root follows from the owner path.
pub const EXIT_NO_WORKSPACE: i32 = 2;
/// `--narrow-env-mode`: the file was not corrected (`unknown`).
pub const EXIT_NOT_NARROWED: i32 = 4;

/// The main workspace root that the launcher's owner path (`<root>/skills/terraforming_node/scripts/scan_node.sh`) names;
/// `None` when the path is missing or does not sit in that directory (the working directory is never a fallback).
pub fn workspace_of_owner(owner: Option<&std::path::Path>) -> Option<std::path::PathBuf> {
    let dir = owner?.parent()?;
    let rel = std::path::Path::new(OWNER_DIR_REL);
    let mut root = dir;
    for _ in rel.components() {
        root = root.parent()?;
    }
    (root.join(rel) == dir).then(|| root.to_path_buf())
}

/// `scan_node.sh --narrow-env-mode`: narrows the main workspace's `envs/.env` to `mode & 0o600` through
/// `role_contract::env_file_mode` (the same correction as the sub's `check_sub_hint_equip --narrow-env-mode`) and answers the
/// one-line record `{path_rel, before, after, action, provenance}` (stdout) or the reason no workspace follows (stderr), with the exit
/// status: 0 narrowed/unchanged/absent, 4 unknown (not a regular file, lstat failed or the mode did not narrow: not corrected), 2 no
/// workspace root. The file path is never an argument and the content is never opened.
pub fn narrow_env_mode(owner: Option<&std::path::Path>) -> (Result<String, String>, i32) {
    use role_contract::env_file_mode::{narrow, narrowing_value, NarrowAction};
    let Some(root) = workspace_of_owner(owner) else {
        return (
            Err(format!(
                "[scan_node] FAIL: {NARROW_ENV_MODE_FLAG} 은 런처의 owner 경로(SCAN_NODE_OWNER_PATH = <워크스페이스>/{OWNER_DIR_REL}/scan_node.sh)에서 워크스페이스를 정한다 — 그 경로가 없거나 그 자리가 아니다"
            )),
            EXIT_NO_WORKSPACE,
        );
    };
    let narrowing = narrow(&root);
    let line = agent_runtime_support::json::python_default(&narrowing_value(&narrowing));
    let status = if narrowing.action == NarrowAction::Unknown {
        EXIT_NOT_NARROWED
    } else {
        0
    };
    (Ok(line), status)
}

pub mod args {
    pub const TOPOLOGY: usize = 1;
    pub const PEER_IP: usize = 2;
    pub const PEER_PORT: usize = 3;
    pub const PEER_SSH: usize = 4;
    pub const COMPOSE: usize = 5;
    pub const ENV_INTERCONNECT: usize = 6;
    pub const BANDWIDTH_GBPS: usize = 7;
    pub const PER_PORT_GBPS: usize = 8;
    pub const PER_PORT_FLOOR: usize = 9;
    pub const BW_FLOOR: usize = 10;
    pub const EMIT_MANIFEST: usize = 11;
    pub const MANIFEST: usize = 12;
    pub const CHECK_EGRESS: usize = 13;
    pub const SUB_WORK_DIR: usize = 14;
    pub const MODEL_SOURCE: usize = 15;
    pub const SELF_TEST: usize = 16;
    pub const BUILD_METHOD: usize = 17;
    pub const DOCKER_CAPABLE: usize = 18;
}

const fn action(
    name: &'static str,
    kind: Kind,
    conversion: Conversion,
    choices: &'static [&'static str],
) -> ActionDef {
    ActionDef {
        name,
        kind,
        required: false,
        conversion,
        choices,
    }
}

/// The original `scan_node.py` parser (registration order of `main()`).
pub const SCAN_NODE: Spec = Spec::with_layouts(
    "scan_node.sh",
    &[
        action("-h/--help", Kind::Help, Conversion::Text, &[]),
        action(
            "--topology",
            Kind::Value,
            Conversion::Text,
            &["single", "multi", "auto"],
        ),
        action("--peer-ip", Kind::Value, Conversion::Text, &[]),
        action("--peer-port", Kind::Value, Conversion::Int, &[]),
        action("--peer-ssh", Kind::Value, Conversion::Text, &[]),
        action("--compose", Kind::Value, Conversion::Path, &[]),
        action("--env-interconnect", Kind::Value, Conversion::Path, &[]),
        action("--bandwidth-gbps", Kind::Value, Conversion::Float, &[]),
        action("--per-port-gbps", Kind::Value, Conversion::Float, &[]),
        action("--per-port-floor", Kind::Value, Conversion::Float, &[]),
        action("--bw-floor", Kind::Value, Conversion::Float, &[]),
        action("--emit-manifest", Kind::Flag, Conversion::Text, &[]),
        action("--manifest", Kind::Value, Conversion::Path, &[]),
        action("--check-egress", Kind::Flag, Conversion::Text, &[]),
        action("--sub-work-dir", Kind::Value, Conversion::Path, &[]),
        action(
            "--model-source",
            Kind::Value,
            Conversion::Text,
            &["managed", "ephemeral", "custom"],
        ),
        action("--self-test", Kind::Flag, Conversion::Text, &[]),
        action(METHOD_FLAG, Kind::Value, Conversion::Text, &[]),
        action(CAPABILITY_FLAG, Kind::Value, Conversion::Text, &[]),
    ],
    &[
        ("-h", 0),
        ("--help", 0),
        ("--topology", args::TOPOLOGY),
        ("--peer-ip", args::PEER_IP),
        ("--peer-port", args::PEER_PORT),
        ("--peer-ssh", args::PEER_SSH),
        ("--compose", args::COMPOSE),
        ("--env-interconnect", args::ENV_INTERCONNECT),
        ("--bandwidth-gbps", args::BANDWIDTH_GBPS),
        ("--per-port-gbps", args::PER_PORT_GBPS),
        ("--per-port-floor", args::PER_PORT_FLOOR),
        ("--bw-floor", args::BW_FLOOR),
        ("--emit-manifest", args::EMIT_MANIFEST),
        ("--manifest", args::MANIFEST),
        ("--check-egress", args::CHECK_EGRESS),
        ("--sub-work-dir", args::SUB_WORK_DIR),
        ("--model-source", args::MODEL_SOURCE),
        ("--self-test", args::SELF_TEST),
        (METHOD_FLAG, args::BUILD_METHOD),
        (CAPABILITY_FLAG, args::DOCKER_CAPABLE),
    ],
    crate::help_layouts_scan_node::LAYOUTS,
);

/// The facts of this machine and its file system that the original read with `platform`, `getpass`, `os`.
pub trait Local {
    /// `platform.node()` (`""` when unknown).
    fn node(&self) -> String;
    /// `getpass.getuser()`: an uncaught failure of the original, so a failure is a typed result (never `None`/JSON null).
    fn user(&self) -> Res<OsString>;
    /// `os.getcwd()`: raises `FileNotFoundError`/`PermissionError`/`OSError` in the original; a failure is a typed result.
    fn cwd(&self) -> Res<PathBuf>;
    fn is_dir(&self, path: &Path) -> bool;
    /// plan_26112012 #11: whether the main workspace's `envs/.env` gives `HF_TOKEN` a value (a bool only; the fixed path under the
    /// workspace the launcher's owner path names). `None` = no workspace root follows from the owner path.
    fn hf_token_present(&self) -> Option<bool>;
}

/// An OS failure as the exception class and `str()` text CPython gives it (`[Errno N] strerror`); frames/`args` tuple are not reproduced.
fn os_error(error: &std::io::Error) -> scan::Raised {
    let (class, text) = match error.raw_os_error() {
        Some(code) => {
            let full = error.to_string();
            let strerror = full
                .strip_suffix(&format!(" (os error {code})"))
                .unwrap_or(&full)
                .to_owned();
            let class = match code {
                2 => "FileNotFoundError",
                1 | 13 => "PermissionError",
                _ => "OSError",
            };
            (class, format!("[Errno {code}] {strerror}"))
        }
        None => ("OSError", error.to_string()),
    };
    scan::Raised::with_message(class, text.into())
}

/// `getpass.getuser()` over its inputs (the environment, the passwd text, the uid) so that every branch is testable without touching the
/// machine. The first non-empty of `LOGNAME`/`USER`/`LNAME`/`USERNAME` wins; then the original asks the passwd database through
/// `pwd.getpwuid` (NSS, which may know users /etc/passwd does not) and lets its `KeyError` escape. This port reads /etc/passwd only, so a
/// miss is an explicit unsupported boundary (a `KeyError` is never invented and the failure is never folded into a normal envelope).
pub fn user_from(
    env: impl Fn(&str) -> Option<std::ffi::OsString>,
    passwd: impl FnOnce() -> std::io::Result<String>,
    uid: u32,
) -> Res<OsString> {
    for name in ["LOGNAME", "USER", "LNAME", "USERNAME"] {
        if let Some(value) = env(name).filter(|value| !value.is_empty()) {
            return Ok(value);
        }
    }
    let table = passwd().map_err(|error| {
        scan::unsupported(&format!(
            "getpass.getuser(): none of LOGNAME/USER/LNAME/USERNAME is set and /etc/passwd cannot be read ({error}); the passwd database lookup of the original is not modelled"
        ))
    })?;
    table
        .lines()
        .find_map(|line| {
            let fields: Vec<&str> = line.split(':').collect();
            (fields.len() > 2 && fields[2].parse::<u32>().ok() == Some(uid))
                .then(|| OsString::from(fields[0]))
        })
        .ok_or_else(|| {
            scan::unsupported(&format!(
                "getpass.getuser(): none of LOGNAME/USER/LNAME/USERNAME is set and /etc/passwd has no entry for uid {uid}; the original asks the passwd database (NSS), which is not modelled here"
            ))
        })
}

/// The real machine.
pub struct StdLocal;

impl Local for StdLocal {
    fn node(&self) -> String {
        rustix::system::uname()
            .nodename()
            .to_string_lossy()
            .into_owned()
    }

    fn user(&self) -> Res<OsString> {
        user_from(
            |name| std::env::var_os(name),
            || std::fs::read_to_string("/etc/passwd"),
            rustix::process::getuid().as_raw(),
        )
    }

    fn cwd(&self) -> Res<PathBuf> {
        std::env::current_dir().map_err(|error| Failure::Raised(os_error(&error)))
    }

    fn is_dir(&self, path: &Path) -> bool {
        path.is_dir()
    }

    // The production predicate checks this call as a single source expression.
    #[rustfmt::skip]
    fn hf_token_present(&self) -> Option<bool> {
        let owner = std::env::var_os(OWNER_ENV).map(std::path::PathBuf::from);
        workspace_of_owner(owner.as_deref()).map(|root| role_contract::env_secret::hf_token_present(&root))
    }
}

/// Everything the program reads from outside, injectable for an own check.
pub struct World<'a> {
    pub host: &'a (dyn Host + Sync),
    pub files: &'a (dyn Files + Sync),
    pub clock: &'a (dyn ScanClock + Sync),
    pub local: &'a (dyn Local + Sync),
}

#[derive(Default)]
struct ScanOutput {
    report: Option<Text<'static>>,
    manifest: Option<Result<Vec<u8>, agent_runtime_support::encoding::EncodeError>>,
    policy: String,
}

impl ScanOutput {
    fn push(&mut self, manifest: Text<'_>) {
        self.manifest = Some(manifest.to_os_bytes().map(std::borrow::Cow::into_owned));
    }

    fn write(&self, io: &mut Streams<'_>) -> Result<(), PrintFailure> {
        if let Some(report) = &self.report {
            io.write_json(report)?;
            io.write_plain("\n")?;
        }
        if let Some(manifest) = &self.manifest {
            io.write_plain("\n# ===== manifest 기입 블록 (검증 통과 — 사람 확인 후 manifest.yaml 반영) =====\n")?;
            io.write_encoded(
                manifest
                    .as_deref()
                    .map_err(|error| PrintFailure::Encode(*error))?,
            )
            .map_err(PrintFailure::Write)?;
            io.write_plain(&self.policy)?;
        }
        Ok(())
    }
}

/// The result of the heavy part: the text of the two streams and the status.
struct Finished {
    stdout: ScanOutput,
    stderr: String,
    exit_code: i32,
}

/// A `Host` seen through the program's own stderr: the diagnostic lines of the probes join the program's stderr text in order.
struct Tee<'a> {
    inner: &'a (dyn Host + Sync),
    stderr: &'a RefCell<String>,
}

impl Host for Tee<'_> {
    fn which(&self, program: &[u8]) -> bool {
        self.inner.which(program)
    }
    fn capture(
        &self,
        argv: &[Vec<u8>],
        stdin: Option<&[u8]>,
        timeout: Option<f64>,
    ) -> probe::Capture {
        self.inner.capture(argv, stdin, timeout)
    }
    fn list_dir(&self, path: &[u8]) -> Option<Vec<Vec<u8>>> {
        self.inner.list_dir(path)
    }
    fn read_file(&self, path: &[u8]) -> Option<Vec<u8>> {
        self.inner.read_file(path)
    }
    fn tcp_connect(&self, host: &str, port: u16, timeout: Option<f64>) -> bool {
        self.inner.tcp_connect(host, port, timeout)
    }
    fn resolve(&self, name: &str) -> Option<Vec<String>> {
        self.inner.resolve(name)
    }
    fn https_head_ok(&self, authority: &str, timeout: Option<f64>) -> bool {
        self.inner.https_head_ok(authority, timeout)
    }
    fn machine(&self) -> String {
        self.inner.machine()
    }
    fn stderr_line(&self, text: &str) {
        let mut sink = self.stderr.borrow_mut();
        sink.push_str(text);
        sink.push('\n');
    }
    fn peer_error(&self, _what: &str, _cause: &str) {}
}

fn report_text(value: &OsStr) -> ScanReport {
    ScanReport::literal(value.to_str().expect("validated text argument"))
}

fn report(entries: impl IntoIterator<Item = (&'static str, ScanReport)>) -> ScanReport {
    let mut out = ScanReport::object();
    for (key, value) in entries {
        out.set_record(key, value);
    }
    out
}

fn optional_text(value: Option<&OsStr>) -> ScanReport {
    value.map_or(ScanReport::NULL, report_text)
}

fn report_member<'a>(record: ReportField<'a>, key: &str) -> ReportField<'a> {
    record.get(key).unwrap_or(ReportField::NULL)
}

/// Read the branch and status as emitted by the scanner's gate report.
pub fn observed_gate_status(args: &ObservedGate<'_>) -> Res<(String, String, i64)> {
    let result = scan::evaluate_observed_gate_report::<ScanReport>(args)?;
    let field = |key| report_member(result.gate.value(), key).display();
    Ok((
        field("branch"),
        field("status"),
        i64::from(result.exit_code),
    ))
}

/// How the program ends on a `Failure`: the original's traceback ending, or the named boundary.
fn ends_with(failure: &Failure, stderr: &RefCell<String>) -> i32 {
    let mut sink = stderr.borrow_mut();
    match failure {
        Failure::Raised(raised) => {
            sink.push_str(TRACEBACK_HEADER);
            sink.push_str(raised.class);
            sink.push_str(": ");
            sink.push_str(&raised.message.to_string());
            sink.push('\n');
            1
        }
        Failure::Unsupported(reason) => {
            sink.push_str(&format!(
                "[scan_node] ERROR unsupported shape (not modelled in this phase): {reason}\n"
            ));
            EXIT_BOUNDARY
        }
    }
}

/// Runs the program and returns its exit status. `args` excludes the program name.
pub fn run(arguments: &[OsString], io: &mut Streams<'_>, world: &World<'_>) -> i32 {
    if let Some((first, rest)) = arguments.split_first() {
        if first == method_cli::RESOLVE_FLAG {
            return method_cli::run_resolver(rest, io);
        }
    }
    if crate::scan_node_assemble::selects(arguments) {
        return crate::scan_node_assemble::run(arguments, io, world);
    }
    let matches = match parse_with(&SCAN_NODE, arguments) {
        Outcome::Run(matches) => matches,
        Outcome::Help => {
            io.print_help(SCAN_NODE.help(terminal::columns()));
            return io.finish(0);
        }
        Outcome::Error(message) => {
            let mut text = format!(
                "{}{}: error: ",
                SCAN_NODE.usage(terminal::columns()),
                SCAN_NODE.prog
            );
            text.push_str(&message);
            text.push('\n');
            write_stderr(io, &text);
            return io.finish(2);
        }
    };
    let (build_method, docker_capable) = match parse_install_method(&matches) {
        Ok(options) => options,
        Err(error) => {
            write_stderr(io, &format!("[scan_node] {error}\n"));
            return io.finish(role_contract::EXIT_USAGE);
        }
    };
    if matches.flag(args::SELF_TEST) {
        let clock = world.clock;
        let (text, status) = role_contract::scan_node_selftest::run(world.host, world.files, clock);
        if let Err(failure) = io.write_plain(&text) {
            return crate::cli::print_failed(io, &failure, "");
        }
        return io.finish(status);
    }
    let finished = {
        let host: &(dyn Host + Sync) = world.host;
        let parsed = Parsed::of(&matches, build_method, docker_capable);
        let (files, clock, local) = (world.files, world.clock, world.local);
        on_large_stack(move || process(parsed, host, files, clock, local))
    };
    // The original writes every diagnostic (stderr) while it works and only then, at the very end, its output (stdout); no stderr text follows the
    // first stdout write (checked on the original main). Here both are collected, so the order of the original is restored by writing the
    // stderr text FIRST: on a terminal, a merged pipe and a large output that overruns the stdout block buffer alike. A failing `print` then
    // ends the program after the diagnostics, exactly as the original's traceback follows them.
    write_stderr(io, &finished.stderr);
    if let Err(failure) = finished.stdout.write(io) {
        return crate::cli::print_failed(io, &failure, "");
    }
    io.finish(finished.exit_code)
}

fn parse_install_method(
    matches: &crate::argv::Matches,
) -> Result<(Option<BuildMethod>, Option<bool>), String> {
    let method = matches.value(args::BUILD_METHOD);
    let capable = matches.value(args::DOCKER_CAPABLE);
    if (method.is_some() || capable.is_some()) && !matches.flag(args::EMIT_MANIFEST) {
        return Err(format!(
            "{METHOD_FLAG} and {CAPABILITY_FLAG} require --emit-manifest"
        ));
    }
    let method = method
        .map(str::parse::<BuildMethod>)
        .transpose()
        .map_err(|error| error.to_string())?;
    let capable = capable
        .map(method_cli::parse_capability)
        .transpose()
        .map_err(|error| error.to_string())?;
    Ok((method, capable))
}

/// The parsed command line as plain values (the part of the argparse namespace the program reads).
struct Parsed {
    topology: ScanTopology,
    peer_ip: Option<String>,
    peer_port: BigInt,
    peer_ssh: Option<String>,
    compose: PathBuf,
    env_interconnect: Option<PathBuf>,
    bandwidth: Option<f64>,
    per_port_gbps: Option<f64>,
    per_port_floor: f64,
    bw_floor: f64,
    emit_manifest: bool,
    manifest: Option<PathBuf>,
    check_egress: bool,
    sub_work_dir: Option<PathBuf>,
    model_source: Option<String>,
    build_method: Option<BuildMethod>,
    docker_capable: Option<bool>,
}

impl Parsed {
    // Python truthiness: argparse hands the original the string "" for `--opt ""`, and the original tests `if args.opt:`. The raw value stays in the
    // field (it is echoed by the original where it echoes `args.peer_ip`); every decision site reads these views.
    fn peer_ip_set(&self) -> Option<&OsStr> {
        self.peer_ip
            .as_deref()
            .filter(|value| !value.is_empty())
            .map(OsStr::new)
    }
    fn peer_ssh_set(&self) -> Option<&OsStr> {
        self.peer_ssh
            .as_deref()
            .filter(|value| !value.is_empty())
            .map(OsStr::new)
    }
    fn sub_work_dir_set(&self) -> Option<&Path> {
        self.sub_work_dir
            .as_deref()
            .filter(|value| !value.as_os_str().is_empty())
    }

    fn of(
        matches: &crate::argv::Matches,
        build_method: Option<BuildMethod>,
        docker_capable: Option<bool>,
    ) -> Res<Parsed> {
        let text_arg = |id| matches.value(id).map(str::to_owned);
        let path_arg = |id| matches.path(id).map(Path::to_path_buf);
        Ok(Parsed {
            topology: matches
                .value(args::TOPOLOGY)
                .map_or(ScanTopology::Auto, |value| {
                    ScanTopology::parse(value).expect("validated topology choice")
                }),
            peer_ip: text_arg(args::PEER_IP),
            peer_port: matches
                .int(args::PEER_PORT)
                .cloned()
                .unwrap_or_else(|| 22.into()),
            peer_ssh: text_arg(args::PEER_SSH),
            compose: path_arg(args::COMPOSE)
                .unwrap_or_else(|| "output/multi/docker-compose.yaml".into()),
            env_interconnect: path_arg(args::ENV_INTERCONNECT),
            bandwidth: matches.float(args::BANDWIDTH_GBPS),
            per_port_gbps: matches.float(args::PER_PORT_GBPS),
            per_port_floor: matches.float(args::PER_PORT_FLOOR).unwrap_or(100.0),
            bw_floor: matches.float(args::BW_FLOOR).unwrap_or(180.0),
            emit_manifest: matches.flag(args::EMIT_MANIFEST),
            manifest: path_arg(args::MANIFEST),
            check_egress: matches.flag(args::CHECK_EGRESS),
            sub_work_dir: path_arg(args::SUB_WORK_DIR),
            model_source: matches.value(args::MODEL_SOURCE).map(str::to_owned),
            build_method,
            docker_capable,
        })
    }
}

fn process(
    args: Res<Parsed>,
    host: &(dyn Host + Sync),
    files: &(dyn Files + Sync),
    clock: &(dyn ScanClock + Sync),
    local: &(dyn Local + Sync),
) -> Finished {
    let stderr = RefCell::new(String::new());
    let tee = Tee {
        inner: host,
        stderr: &stderr,
    };
    let mut stdout = ScanOutput::default();
    let code =
        match args.and_then(|a| scan_flow(&a, &tee, files, clock, local, &stderr, &mut stdout)) {
            Ok(code) => code,
            Err(failure) => ends_with(&failure, &stderr),
        };
    Finished {
        stdout,
        stderr: stderr.into_inner(),
        exit_code: code,
    }
}

fn say(stderr: &RefCell<String>, line: &str) {
    stderr.borrow_mut().push_str(line);
}

/// Only a supervised single-node sub may use the short branch name for a local scan.
/// Multi workers do not assemble this manifest. Emission remains a main operation.
fn installed_sub_path(root: &Path, emit: bool, explicit: Option<&Path>) -> Option<PathBuf> {
    if emit || explicit.is_some() || !root.is_absolute() {
        return None;
    }
    Some(role_contract::manifest_path_for(root, "single"))
}

fn confirmed_single_sub(
    root: &Path,
    emit: bool,
    explicit: Option<&Path>,
    files: &dyn Files,
) -> bool {
    let Some(installed) = installed_sub_path(root, emit, explicit) else {
        return false;
    };
    if installed.canonicalize().as_ref().ok() != Some(&installed) || !installed.is_file() {
        return false;
    }
    files
        .read(installed.as_os_str().as_bytes())
        .is_ok_and(|bytes| yaml::from_slice(&bytes).is_ok_and(|doc| single_sub_ready(root, &doc)))
}

fn single_sub_ready(root: &Path, doc: &Value) -> bool {
    let Some(nodes) = doc["nodes"].as_array() else {
        return false;
    };
    let mut subs = nodes.iter().filter(|node| node["role"] == "sub");
    let Some(sub) = subs.next() else {
        return false;
    };
    doc["self_role"] == "sub"
        && doc["terraforming"]["confirmed_at"]
            .as_str()
            .is_some_and(|at| !at.trim().is_empty())
        && subs.next().is_none()
        && nodes.iter().filter(|node| node["role"] == "main").count() == 1
        && sub["sub_mode"] == role_contract::sub_mode_by_topology("single")
        && sub["work_dir"]
            .as_str()
            .is_some_and(|dir| Path::new(dir) == root)
        && role_contract::manifest_gate::evaluate_manifest_value(doc, &Value::from("single"))
            .is_ok_and(|evaluation| evaluation.flag())
}

#[allow(clippy::too_many_lines)]
fn scan_flow(
    a: &Parsed,
    host: &Tee<'_>,
    files: &dyn Files,
    clock: &dyn ScanClock,
    local: &dyn Local,
    stderr: &RefCell<String>,
    stdout: &mut ScanOutput,
) -> Res<i32> {
    // fail-closed interview gate before any probe
    let gate_code = scan::emit_gate(a.emit_manifest, Some(a.topology.as_str()));
    if gate_code != 0 {
        say(stderr, "[scan] FAIL: --emit-manifest 에는 --topology single|multi 명시 필요 — 토폴로지는 terraforming_node 진입의 인터뷰로 선언한다(브랜치/스캔 추론으로 manifest 기입 금지).\n");
        return Ok(i32::try_from(gate_code).unwrap_or(1));
    }

    let install_policy = if a.emit_manifest {
        let topology = a.topology.as_str();
        // --manifest can supply scan input. Installation still targets the topology's manifest.
        let installed = role_contract::manifest_path_for(Path::new("."), topology);
        match method_cli::initialize_at(
            files,
            &installed,
            topology,
            a.build_method,
            a.docker_capable,
            &|| probe::scan_docker_reachable(host),
        ) {
            Ok(policy) => Some(policy),
            Err(error) => {
                say(stderr, &format!("[scan_node] {error}\n"));
                return Ok(role_contract::EXIT_USAGE);
            }
        }
    } else {
        None
    };

    let ic = probe::detect_interconnect(host)?;
    let socket_iface = ic.socket_iface().map(str::to_owned);
    let interconnect_present = ic.present();
    let env_path = a
        .env_interconnect
        .as_ref()
        .filter(|path| !path.as_os_str().is_empty())
        .cloned()
        .unwrap_or_else(|| default_env_path(&a.compose));
    let (hardware, memory) = probe::collect_scan_hardware(host)?;
    let mut result = build_local_scan_result(&ic, a, &env_path, &hardware, &memory, files)?;

    let node = local.node();
    let main_node_host = if node.is_empty() { "localhost" } else { &node };
    let mut main_node =
        report([
            ("role", ScanReport::Native("main".into())),
            ("node_id", ScanReport::Native("main".into())),
            ("host", ScanReport::literal(main_node_host)),
            (
                "hostname",
                (!node.is_empty())
                    .then_some(node.as_str())
                    .map_or(ScanReport::NULL, ScanReport::literal),
            ),
            (
                "ssh_user",
                ScanReport::literal(local.user()?.to_str().ok_or_else(|| {
                    scan::raise("UnicodeError", "local username is not valid UTF-8")
                })?),
            ),
            ("work_dir", ScanReport::from_path(&local.cwd()?)),
        ]);
    let is_multi = a.topology.equals("multi");
    if is_multi {
        let main_ip = match &socket_iface {
            Some(iface) => probe::read_iface_ipv4(host, iface.as_bytes().to_vec())?,
            None => None,
        };
        if let Some(address) = main_ip {
            main_node.set("host", address.into());
            main_node.set(
                "host_source",
                format!(
                    "interconnect-iface:{}",
                    socket_iface.as_deref().unwrap_or_default()
                )
                .into(),
            );
        } else {
            if let Some(resolved) = probe::scan_loopback_address(host, main_node_host)? {
                let mut message = String::from("[scan] FAIL: multi 인데 main.host=");
                message.push_str(&agent_runtime_support::repr_text::exact::repr_str(
                    main_node_host,
                ));
                message.push_str(" 가 루프백(");
                message.push_str(&resolved);
                message.push_str(")으로 해소되고 인터커넥트 iface(");
                message.push_str(socket_iface.as_deref().unwrap_or("None"));
                message.push_str(") IPv4 도 얻지 못했다 — 이 값이 Ray head 주소가 되면 서브가 붙을 수 없다(분산 서빙 구조적 불가). manifest.nodes[main].host 에 서브가 도달 가능한 IP 를 직접 지정하라.\n");
                stderr.borrow_mut().push_str(&message);
                return Ok(2);
            }
            main_node.set(
                "host_source",
                "hostname(루프백 아님 — iface IP 미해소)".into(),
            );
        }
    }
    if let Some(peer_ip) = a.peer_ip_set().filter(|_| is_multi) {
        let mut sub = report([
            ("role", ScanReport::Native("sub".into())),
            ("node_id", ScanReport::Native("sub".into())),
            ("host", report_text(peer_ip)),
        ]);
        if let Some(ssh) = a.peer_ssh_set() {
            let (user, host_part) = split_once_at(ssh);
            match host_part {
                Some(rest) => {
                    sub.set_record("ssh_user", report_text(user));
                    sub.set_record("hostname", report_text(rest));
                }
                None => sub.set_record("hostname", report_text(ssh)),
            }
        }
        if let Some(work_dir) = a.sub_work_dir_set() {
            sub.set_record("work_dir", ScanReport::from_path(work_dir));
        }
        result.set_record("nodes", ScanReport::array(vec![main_node, sub]));
    } else if a.topology.equals("single") {
        let mut nodes = vec![main_node];
        if let Some(ssh) = a.peer_ssh_set() {
            let (user, host_part) = split_once_at(ssh);
            let hostname = host_part.filter(|name| !name.is_empty());
            let sub_host = a.peer_ip_set().or(hostname).unwrap_or(ssh);
            let mut sub = report([
                ("role", ScanReport::Native("sub".into())),
                ("node_id", ScanReport::Native("sub".into())),
                ("host", report_text(sub_host)),
                ("hostname", optional_text(hostname)),
                (
                    "ssh_user",
                    optional_text((!user.is_empty()).then_some(user)),
                ),
            ]);
            if let Some(work_dir) = a.sub_work_dir_set() {
                sub.set_record("work_dir", ScanReport::from_path(work_dir));
            }
            nodes.push(sub);
        }
        result.set_record("nodes", ScanReport::array(nodes));
    }
    let mut peer_reachable = false;
    if let Some(peer_ip) = a.peer_ip_set() {
        peer_reachable = probe::scan_peer_reachable(host, peer_ip, &a.peer_port)?;
        result.set_record(
            "peer_check",
            report([
                ("ip", report_text(peer_ip)),
                ("port", ScanReport::integer(a.peer_port.clone())),
                ("reachable", ScanReport::Native(peer_reachable.into())),
            ]),
        );
    }

    // ── three-way assertion + alpha/gamma gate inputs ──
    let branch = probe::git_branch(host);
    let branch_topo = match branch.as_deref() {
        Some("single-node") => Some("single"),
        Some("multi-node") => Some("multi"),
        Some("single")
            if confirmed_single_sub(
                &local.cwd()?,
                a.emit_manifest,
                a.manifest.as_deref(),
                files,
            ) =>
        {
            Some("single")
        }
        _ => None,
    };
    let mani_path = match a
        .manifest
        .as_ref()
        .filter(|path| !path.as_os_str().is_empty())
    {
        Some(path) => path.clone(),
        None => branch_topo.map_or_else(
            || PathBuf::from("manifest.yaml"),
            |topology| PathBuf::from(format!("output/{topology}/manifest.yaml")),
        ),
    };
    let mut manifest_read_error = None;
    let mani_topo = match files::read_manifest_topology(files, &mani_path) {
        Ok(found) => found,
        Err(ManifestReadError::Unreadable { path, fault }) => {
            manifest_read_error = Some(ManifestReadError::unreadable_message(&path, &fault));
            None
        }
        Err(other) => return Err(other.into_failure()),
    };

    let (mut egress_self, mut egress_peer, mut model_env_reason) = (None, None, None);
    if let Some(source) = &a.model_source {
        result.set("model_source", source.as_str().into());
    }
    let nas = match files::read_manifest_field(files, &mani_path, "nas_model_path") {
        Ok(found) => found,
        Err(ManifestReadError::Unreadable { path, fault }) => {
            manifest_read_error = Some(ManifestReadError::unreadable_message(&path, &fault));
            None
        }
        Err(other) => return Err(other.into_failure()),
    };
    let nas = nas.filter(|path| !path.is_empty());
    if let Some(path) = &nas {
        result.set("nas_model_path", path.as_str().into());
    }
    let peer_ssh_given = a.peer_ssh_set().is_some() && a.topology.equals("single")
        || a.peer_ssh_set().is_some() && a.topology.equals("multi");
    let peer_target = a.peer_ssh_set().filter(|_| peer_ssh_given);
    if a.check_egress {
        let egress = probe::scan_local_egress(host);
        egress_self = Some(egress.status());
        let mut block = ScanReport::object();
        block.set("self", egress.report());
        if let Some(target) = peer_target {
            let peer = probe::scan_peer_egress(host, target)?;
            egress_peer = Some(peer.status());
            block.set("peer", peer.report());
        }
        result.set_record("egress", block);
        let model_source = match &a.model_source {
            Some(source) if !source.is_empty() => Some(source.clone()),
            _ => match files::read_manifest_field(files, &mani_path, "model_source") {
                Ok(found) => found,
                Err(ManifestReadError::Unreadable { path, fault }) => {
                    manifest_read_error =
                        Some(ManifestReadError::unreadable_message(&path, &fault));
                    a.model_source.clone()
                }
                Err(other) => return Err(other.into_failure()),
            },
        };
        if let Some(model_source) = model_source.filter(|source| !source.is_empty()) {
            let source = model_source.as_str();
            result.set("model_source", source.into());
            let nas_path = nas.as_deref().map(Path::new);
            let managed = source == "managed";
            let free_form = matches!(source, "ephemeral" | "custom");
            let mut nas_reachable = nas_path.filter(|_| managed).map(|path| local.is_dir(path));
            let mut nas_source = "measured:main-fs";
            // plan_26112012 #11 (h57 · h58 D3 (가-1)): HF_TOKEN is the key of the workspace file envs/.env at a fixed path; the
            // manifest carries no pointer. A pointer field left in an earlier manifest is never read for the verdict: one warning.
            let retired_pointer = match files::read_manifest_field(
                files,
                &mani_path,
                role_contract::env_secret::RETIRED_TOKEN_POINTER_FIELD,
            ) {
                Ok(found) => found.is_some(),
                Err(ManifestReadError::Unreadable { .. }) => false,
                Err(other) => return Err(other.into_failure()),
            };
            if retired_pointer {
                say(stderr, "[scan] WARN: manifest 의 hf_token_env_file 은 폐기된 필드다 — 판정에 쓰지 않고 무시한다(HF_TOKEN 거처 = 워크스페이스 envs/.env 의 HF_TOKEN 키 · plan_26112012 #11).\n");
            }
            let mut token_present = if free_form {
                match local.hf_token_present() {
                    Some(present) => Some(present),
                    None => {
                        say(stderr, "[scan] WARN: 워크스페이스 루트를 정할 수 없다(SCAN_NODE_OWNER_PATH) — 메인 HF_TOKEN 을 판정하지 않는다.\n");
                        None
                    }
                }
            } else {
                None
            };
            let mut token_source = "measured:main-fs";
            let egress_for_model = if let Some(target) = peer_target {
                let peer_env =
                    probe::scan_peer_model_env(host, target, nas_path, a.sub_work_dir_set())?;
                if let Some(reachable) = peer_env.nas_reachable.filter(|_| managed) {
                    nas_reachable = Some(reachable);
                    nas_source = "measured:peer-ssh";
                }
                if let Some(present) = peer_env.hf_token_present.filter(|_| free_form) {
                    token_present = Some(present);
                    token_source = "measured:peer-ssh";
                }
                result.set("model_env_peer", peer_env.report());
                egress_peer.or(egress_self).unwrap_or_default()
            } else {
                egress_self.unwrap_or_default()
            };
            let reason =
                scan::model_env_blocker(source, egress_for_model, nas_reachable, token_present);
            let mut env_result = ScanReport::object();
            env_result.set("ok", reason.is_none().into());
            env_result.set("reason", reason.as_deref().map_or(Value::Null, Value::from));
            env_result.set("nas_source", nas_source.into());
            env_result.set("hf_token_source", token_source.into());
            env_result.set(
                "egress_source",
                (if peer_ssh_given && egress_peer.is_some() {
                    "peer"
                } else {
                    "self"
                })
                .into(),
            );
            result.set_record("model_env", env_result);
            model_env_reason = reason;
        }
    }

    if let Some(error) = manifest_read_error
        .as_ref()
        .filter(|message| !message.is_empty())
    {
        stderr
            .borrow_mut()
            .push_str("[scan] FAIL(F10): manifest 가 존재하나 판독 불가 — ");
        stderr.borrow_mut().push_str(&error.to_string());
        say(stderr, "\n");
        say(stderr, "[scan]        판독 불가를 '부재' 로 접으면 3자일치 게이트가 통째로 skip 된다(무증거 통과).\n");
    }
    let gate_args = ObservedGate {
        declared: a.topology,
        ic_present: interconnect_present,
        peer_given: a.peer_ip_set().is_some(),
        peer_reachable,
        bandwidth: a.bandwidth,
        bw_floor: a.bw_floor,
        per_port_gbps: a.per_port_gbps,
        per_port_floor: Some(a.per_port_floor),
        branch: branch.as_deref(),
        branch_topo,
        mani_topo: mani_topo.as_deref(),
        mani_path: &mani_path,
        peer_ip: a.peer_ip.as_deref().map(OsStr::new),
        egress_self,
        egress_peer,
        model_env_blocker: model_env_reason.as_deref(),
        manifest_read_error: manifest_read_error.as_ref(),
    };
    let scan::GateEvaluation {
        assertion,
        mut gate,
        mut exit_code,
    } = scan::evaluate_observed_gate_report::<ScanReport>(&gate_args)?;
    result.set_record("consistency_assertion", assertion);

    // ── sub-host homogeneity ──
    let mut verified_peer = None;
    let mut homogeneity = None;
    if let Some(target) = peer_target {
        let local_hw = probe::collect_local_hw(host);
        let peer_hw = probe::scan_peer_hardware(host, target)?;
        let verdict = scan::compare_hardware(
            &local_hw,
            peer_hw.as_ref().map(|(facts, _)| facts),
            a.topology.equals("single"),
        )?;
        let verified = verdict.blocks.is_empty();
        let mut envelope = report([
            ("local", report(local_hw.report_fields())),
            (
                "peer",
                probe::peer_hardware_report::<ScanReport>(peer_hw.as_ref()),
            ),
        ]);
        for (key, value) in verdict.into_report_fields() {
            envelope.set_record(key, value);
        }
        if verified {
            verified_peer = peer_hw.map(|(facts, _)| facts);
        } else {
            let blocks = report_member(envelope.value(), "blocks");
            let reasons = report_member(gate.value(), "reasons")
                .items()
                .chain(blocks.items())
                .map(ReportField::to_record)
                .collect();
            gate.set("status", "blocked".into());
            gate.set_record("reasons", ScanReport::array(reasons));
            let mut note = String::from("서브 HW 동질성 미충족(fail-closed) — 표기 드리프트(동일 GPU 다른 문자열) 등 오탐 판단 시 HITL 우회 = manifest nodes[sub].hw_verified 수동 기입이 권위(plan_26063021_14_37 D3) — ");
            let previous = report_member(gate.value(), "note");
            if !previous.is_null() {
                note.push_str(&previous.display_text());
            }
            gate.set_record("note", ScanReport::from_text(note));
            exit_code = 2;
        }
        homogeneity = Some(envelope);
    }

    let nodes = manifest_nodes(result.value());
    let model_source = report_member(result.value(), "model_source").text_points();
    let nas_model_path = report_member(result.value(), "nas_model_path").text_points();
    let manifest_scan = ManifestScan {
        topology: a.topology,
        hardware: &hardware,
        memory: &memory,
        interconnect: &ic,
        bandwidth: a.bandwidth,
        nodes: &nodes,
        model_source: model_source.as_ref(),
        nas_model_path: nas_model_path.as_ref(),
        egress: egress_self,
        verified_peer: verified_peer.as_ref(),
        host_ram_mib: if a.emit_manifest {
            probe::scan_host_ram_mib(host)
        } else {
            None
        },
        host_cpu_count: if a.emit_manifest {
            probe::scan_host_cpu_count(host)
        } else {
            None
        },
    };
    let mut gate_ok = report_member(gate.value(), "status").text_is("ok");
    if a.emit_manifest && gate_ok {
        let missing = scan::observed_emission_blockers(&manifest_scan);
        if !missing.is_empty() {
            let mut reasons: Vec<_> = report_member(gate.value(), "reasons")
                .items()
                .map(ReportField::to_record)
                .collect();
            reasons.push(ScanReport::Native(
                format!(
                    "완수 manifest 발행 금지: scan facts 불완전({})",
                    missing.join(",")
                )
                .into(),
            ));
            gate.set("status", "blocked".into());
            gate.set_record("reasons", ScanReport::array(reasons));
            gate_ok = false;
            exit_code = 2;
        }
    }

    result.set_record("gate", gate);
    if let Some(homogeneity) = homogeneity {
        result.set_record("homogeneity", homogeneity);
    }
    let rendered = result.dumps_cli_pretty().map_err(|error| {
        scan::raise(
            "ValueError",
            &crate::campaign_record::encode_error_text(error),
        )
    })?;
    stdout.report = Some(rendered);
    if a.emit_manifest && gate_ok && (a.topology.equals("single") || a.topology.equals("multi")) {
        // The production predicate binds this call to the gate above.
        #[rustfmt::skip]
        stdout.push(manifest::emit_observed_manifest_text(&manifest_scan, &clock.local_hour()));
        if let Some((policy, source)) = install_policy {
            let mut fields = policy.fields();
            fields.insert(method_cli::CAPABILITY_SOURCE_KEY.into(), source.into());
            stdout.policy = yaml::to_block_text(&Value::Object(fields));
        }
    }
    Ok(exit_code)
}

fn split_once_at(target: &OsStr) -> (&OsStr, Option<&OsStr>) {
    let bytes = target.as_bytes();
    match bytes.iter().position(|&byte| byte == b'@') {
        Some(at) => (
            OsStr::from_bytes(&bytes[..at]),
            Some(OsStr::from_bytes(&bytes[at + 1..])),
        ),
        None => (target, None),
    }
}

/// Keep the POSIX dirname spelling for runs of slashes at the root.
fn default_env_path(compose: &Path) -> PathBuf {
    let bytes = compose.as_os_str().as_bytes();
    let end = bytes
        .iter()
        .rposition(|&byte| byte == b'/')
        .map_or(0, |at| at + 1);
    let head = &bytes[..end];
    let end = head
        .iter()
        .rposition(|&byte| byte != b'/')
        .map_or(end, |at| at + 1);
    Path::new(OsStr::from_bytes(&head[..end])).join("envs/.env.interconnect")
}

fn manifest_nodes(report: ReportField<'_>) -> Vec<ScannedNode> {
    report_member(report, "nodes")
        .items()
        .filter_map(|node| {
            let role = match node.get("role")?.text()?.as_ref() {
                "main" => "main",
                "sub" => "sub",
                _ => return None,
            };
            Some(ScannedNode {
                role,
                host: node.get("host")?.text_points()?,
                node_id: node.get("node_id").and_then(ReportField::text_points),
                hostname: node.get("hostname").and_then(ReportField::text_points),
                ssh_user: node.get("ssh_user").and_then(ReportField::text_points),
                work_dir: node.get("work_dir").and_then(ReportField::text_points),
            })
        })
        .collect()
}

/// `build_local_scan_result(ic, compose, topology, env_interconnect)`: the local scan envelope, calling the probes in the original's order.
fn build_local_scan_result(
    ic: &probe::Interconnect,
    args: &Parsed,
    env_interconnect: &Path,
    hardware: &probe::Hardware,
    memory: &scan::GpuMemory,
    files: &dyn Files,
) -> Res<ScanReport> {
    let mut out = report(
        hardware
            .scan_report_fields()
            .into_iter()
            .chain(memory.report_fields()),
    );
    if let Some(profile) = memory.host_profile() {
        out.set_record("host_env_profile", ScanReport::literal(profile));
        out.set_record(
            "host_env_profile_source",
            ScanReport::literal(role_contract::host_safety_floor::PROFILE_SOURCE),
        );
    }
    let validation = files::validate_nccl(ic, &args.compose, Some(env_interconnect), files)?;
    let interconnect_present = ic.present();
    let (public, detail) = ic.report::<ScanReport>(args.bandwidth);
    out.set_record("interconnect", public);
    out.set_record("scan_detail", detail);
    let cross_validation = match validation {
        files::NcclValidation::Compared(compared) => ScanReport::Native(compared),
        files::NcclValidation::Missing(reason) => report([
            ("checked", ScanReport::flag(false)),
            ("reason", ScanReport::from_open_text(reason)),
        ]),
    };
    out.set_record("cross_validation", cross_validation);
    out.set_record(
        "topology_declared",
        ScanReport::literal(args.topology.as_str()),
    );
    out.set("interconnect_present", interconnect_present.into());
    Ok(out)
}

#[cfg(test)]
mod sub_branch_tests {
    use super::*;
    use agent_runtime_support::serde_json::json;

    #[test]
    fn only_the_installed_sub_manifest_can_authorize_a_read_only_scan() {
        let root = Path::new("/sub");
        assert_eq!(
            installed_sub_path(root, false, None),
            Some(root.join("output/single/manifest.yaml"))
        );
        assert!(installed_sub_path(root, true, None).is_none());
        assert!(installed_sub_path(root, false, Some(Path::new("/other/manifest.yaml"))).is_none());
        assert!(installed_sub_path(Path::new("."), false, None).is_none());
    }

    #[test]
    fn single_requires_a_confirmed_local_sub() {
        let root = Path::new("/sub");
        let doc = json!({
            "topology": "single", "self_role": "sub", "gpus_per_node": 1,
            "model_source": "managed",
            "nodes": [{"role":"main"}, {"role":"sub", "work_dir":"/sub", "sub_mode":"a2a-agent"}],
            "terraforming": {"complete": true, "branch_verified": true, "issued_by":"sub",
                             "confirmed_by":"main", "confirmed_at":"2026-01-01T00:00:00Z"}
        });
        assert!(single_sub_ready(root, &doc));
        assert!(!single_sub_ready(Path::new("/other"), &doc));
        for (path, invalid) in [
            ("/self_role", json!("main")),
            ("/topology", json!("multi")),
            ("/nodes/0/role", json!("sub")),
            ("/nodes/1/sub_mode", json!("ray-worker")),
            ("/terraforming/issued_by", json!("main")),
            ("/terraforming/confirmed_by", Value::Null),
            ("/terraforming/confirmed_at", json!(" ")),
            ("/terraforming/complete", json!(false)),
            ("/terraforming/branch_verified", json!(false)),
        ] {
            let mut bad = doc.clone();
            *bad.pointer_mut(path).unwrap() = invalid;
            assert!(!single_sub_ready(root, &bad), "{path}");
        }
    }
}
