//! The second scan-node migration phase (P2) covers hardware probes, interconnect detection, and SSH/network collection.
//!
//! **Purity.** This crate neither runs a process nor opens a socket. Every outside effect the original had - `shutil.which`,
//! `subprocess.run`, `os.listdir`, `open()`, `socket.create_connection`, `socket.getaddrinfo`, `urllib` HEAD, `platform.machine()` and
//! the two `print(..., file=sys.stderr)` diagnostics - is one method of the [`Host`] trait, handed in by the caller: the real one is
//! `adversarial-benchmark/rust` `scan_node_host`, the checks of this file use a scripted one. All the *decisions* (which command
//! runs in which order, how its output is parsed, which text becomes which fact, how a failure is folded) are here and are the
//! original's.
//!
//! **Python behaviour reproduced.** Text is `str` (code points): `str.strip`/`split`/`splitlines` use the Unicode white space and
//! line-boundary sets, `\d`/`\s`/`\b` of the regexes are Unicode, `str.isdigit` of a non-decimal numeric character is reported as
//! an explicit unsupported shape (as in P1), the text of a subprocess is decoded as strict UTF-8 with universal newlines (a decoding
//! failure is the `UnicodeDecodeError` the original's `except Exception` folds), and the diagnostic of a failed SSH probe carries the
//! same `Class: message` text a Python exception would (`TimeoutExpired`, `FileNotFoundError`, ...).
//!
//! **Not modelled (explicit `unsupported`, never guessed).** An argument of a type the measured calls do not use (a non-`str`
//! command element, a non-integer port, ...); a host name with a NUL or a non-ASCII character (CPython hands the truncated or
//! IDNA-encoded name to the resolver: an unmeasured shape of that kind); the text encoding of a non-UTF-8 locale.

use crate::pyprofile::trim_space;
use crate::scan_node::{
    decimal_integer, digits_only, parse_gpu_memory, raise, unsupported, ExactInteger,
    GateReportValue, GpuMemory, Res,
};
use agent_runtime_support::decimal::{
    digit_value, is_decimal, parse_integer, BigInt, MAX_INT_DIGITS,
};
use agent_runtime_support::encoding::{decode_file_utf8, surrogateescaped};
use agent_runtime_support::json::wire::{Record, Text};
use agent_runtime_support::repr_text::exact::repr_code_points;
use agent_runtime_support::serde_json::{json, Value};
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

/// How one captured process ended (`subprocess.run(..., capture_output=True)`): the three outcomes the original distinguishes.
#[derive(Clone, Debug, PartialEq)]
pub enum Capture {
    /// The process ran and ended. `code` is Python's `returncode` (negative for a signal).
    Exited {
        code: i32,
        stdout: Vec<u8>,
        stderr: Vec<u8>,
    },
    /// `subprocess.TimeoutExpired`: the process was killed.
    TimedOut,
    /// An `OSError` of the spawn (`FileNotFoundError`, `PermissionError`, ...): its class name and `str()`.
    Failed { class: String, message: String },
}

/// The outside the scan reads. See the module documentation; a method has exactly the effect its Python counterpart had.
pub trait Host {
    /// `shutil.which(program) is not None`.
    fn which(&self, program: &[u8]) -> bool;
    /// `subprocess.run(argv, input=stdin, capture_output=True, timeout=timeout)` without the text decoding.
    fn capture(&self, argv: &[Vec<u8>], stdin: Option<&[u8]>, timeout: Option<f64>) -> Capture;
    /// `os.listdir(path)` (unsorted) or `None` for an `OSError`.
    fn list_dir(&self, path: &[u8]) -> Option<Vec<Vec<u8>>>;
    /// The bytes of a file or `None` for an `OSError`.
    fn read_file(&self, path: &[u8]) -> Option<Vec<u8>>;
    /// `socket.create_connection((host, port), timeout)` succeeded (every `OSError`, resolver failures included, is `false`).
    fn tcp_connect(&self, host: &str, port: u16, timeout: Option<f64>) -> bool;
    /// The addresses `socket.getaddrinfo(name, None)` lists, in order, as text (`None` for an `OSError`).
    fn resolve(&self, name: &str) -> Option<Vec<String>>;
    /// `urllib.request.urlopen(Request("https://<authority>", method="HEAD"), timeout)` answered with a 2xx after redirects.
    fn https_head_ok(&self, authority: &str, timeout: Option<f64>) -> bool;
    /// `platform.machine()`.
    fn machine(&self) -> String;
    /// `print(text, file=sys.stderr)`: the text without its newline.
    fn stderr_line(&self, text: &str);
    /// `PEER_SSH_LAST_ERROR[what] = cause`.
    fn peer_error(&self, what: &str, cause: &str);
}

// ── parsing decoded probe streams ──────────────────────────────────────────────

fn split_lines(text: &str) -> Vec<&str> {
    let mut lines = Vec::new();
    let mut start = 0;
    for (end, boundary) in text.match_indices([
        '\n', '\r', '\x0b', '\x0c', '\x1c', '\x1d', '\x1e', '\u{85}', '\u{2028}', '\u{2029}',
    ]) {
        if end < start {
            continue;
        }
        lines.push(&text[start..end]);
        start = end + boundary.len();
        if boundary == "\r" && text[start..].starts_with('\n') {
            start += 1;
        }
    }
    if start < text.len() {
        lines.push(&text[start..]);
    }
    lines
}

fn digits_prefix(text: &str) -> (&str, &str) {
    let end = text.find(|c| !is_decimal(c)).unwrap_or(text.len());
    text.split_at(end)
}

/// The first pair of decimal runs after a release label and whitespace.
fn release_groups(text: &str) -> Option<(&str, &str)> {
    for (at, word) in text.match_indices("release") {
        let after = &text[at + word.len()..];
        let numbers = after.trim_start_matches(trim_space);
        if numbers.len() == after.len() {
            continue;
        }
        let (major, tail) = digits_prefix(numbers);
        if let Some(tail) = tail.strip_prefix('.') {
            let (minor, _) = digits_prefix(tail);
            if !major.is_empty() && !minor.is_empty() {
                return Some((major, minor));
            }
        }
    }
    None
}

/// The first dotted decimal after an inet label, followed by a prefix slash.
fn inet_address(text: &str) -> Option<&str> {
    'labels: for (at, word) in text.match_indices("inet") {
        if text[..at]
            .chars()
            .next_back()
            .is_some_and(|character| character == '_' || character.is_alphanumeric())
        {
            continue;
        }
        let after = &text[at + word.len()..];
        let address = after.trim_start_matches(trim_space);
        if address.len() == after.len() {
            continue;
        }
        let mut parts = address;
        for separator in ['.', '.', '.', '/'] {
            let (digits, tail) = digits_prefix(parts);
            let Some(tail) = tail.strip_prefix(separator).filter(|_| !digits.is_empty()) else {
                continue 'labels;
            };
            parts = tail;
        }
        return Some(&address[..address.len() - parts.len() - 1]);
    }
    None
}

fn is_ipv4_token(token: &str) -> bool {
    let mut parts = token.split('.');
    (0..4).all(|_| {
        parts.next().is_some_and(|part| {
            (1..=3).contains(&part.chars().count()) && part.chars().all(is_decimal)
        })
    }) && parts.next().is_none()
}

fn ipv4_key(address: &str) -> [u32; 4] {
    let mut key = [0u32; 4];
    for (slot, part) in key.iter_mut().zip(address.split('.')) {
        *slot = part.chars().fold(0u32, |acc, digit| {
            acc * 10 + u32::from(digit_value(digit).unwrap_or(0))
        });
    }
    key
}

// ── strings and arguments of the original, as the callers pass them ─────────────────────────

fn bytes_of(value: &Text<'_>) -> Res<Vec<u8>> {
    value
        .to_os_bytes()
        .map(std::borrow::Cow::into_owned)
        .map_err(|_| {
            unsupported(
                "an argument with a lone surrogate that os.fsencode would refuse is not modelled",
            )
        })
}

/// The text of a captured stream the way `text=True` returns it, or the `UnicodeDecodeError` text.
fn decode(bytes: &[u8]) -> Result<String, String> {
    decode_file_utf8(bytes)
        .map(std::borrow::Cow::into_owned)
        .map_err(|error| error.to_string())
}

// ── subprocess.run as the original uses it ─────────────────────────────────────────────────

/// A finished probe: `returncode`, `stdout`, `stderr` as text.
struct Ran {
    code: i32,
    stdout: String,
    stderr: String,
}

/// What `subprocess.run(argv, ..., timeout)` raised, as `(class, message)` for the diagnostic and for the folding `except`s.
struct RunFailure {
    class: String,
    message: String,
}

fn repr_command(argv: &[Vec<u8>]) -> String {
    let items: Vec<String> = argv
        .iter()
        .map(|arg| repr_code_points(surrogateescaped(arg), arg.len()))
        .collect();
    format!("[{}]", items.join(", "))
}

fn seconds_text(timeout: f64) -> String {
    if timeout.fract() == 0.0 && timeout.abs() < 1e15 {
        // an `int` timeout prints as an int; the original's literals are ints (`25`, `5 * 2 + 10`)
        format!("{}", timeout as i64)
    } else {
        format!("{timeout}")
    }
}

fn run_text(
    host: &dyn Host,
    argv: &[Vec<u8>],
    stdin: Option<&str>,
    timeout: Option<f64>,
) -> Result<Ran, RunFailure> {
    match host.capture(argv, stdin.map(str::as_bytes), timeout) {
        Capture::TimedOut => Err(RunFailure {
            class: "TimeoutExpired".into(),
            message: format!(
                "Command '{}' timed out after {} seconds",
                repr_command(argv),
                seconds_text(timeout.unwrap_or(0.0))
            ),
        }),
        Capture::Failed { class, message } => Err(RunFailure { class, message }),
        Capture::Exited {
            code,
            stdout,
            stderr,
        } => {
            let (out, err) = (decode(&stdout), decode(&stderr));
            match (out, err) {
                (Ok(stdout), Ok(stderr)) => Ok(Ran {
                    code,
                    stdout,
                    stderr,
                }),
                (Err(message), _) | (_, Err(message)) => Err(RunFailure {
                    class: "UnicodeDecodeError".into(),
                    message,
                }),
            }
        }
    }
}

/// `_run(cmd, timeout)` over already-typed arguments: stdout of a successful command, `""` for everything else.
fn run_quiet(host: &dyn Host, argv: &[&str], timeout: f64) -> String {
    let first = argv[0].as_bytes();
    if !host.which(first) {
        return String::new();
    }
    let vector: Vec<Vec<u8>> = argv.iter().map(|arg| arg.as_bytes().to_vec()).collect();
    quiet_stdout(host, &vector, Some(timeout))
}

fn quiet_stdout(host: &dyn Host, argv: &[Vec<u8>], timeout: Option<f64>) -> String {
    match run_text(host, argv, None, timeout) {
        Ok(ran) if ran.code == 0 => ran.stdout,
        _ => String::new(),
    }
}

/// A command supplied by the probe fixture. A single word uses its first
/// code point for lookup and is passed whole to the process.
pub enum ProbeCommand<'a> {
    List(&'a [Text<'static>]),
    Tuple(&'a [Text<'static>]),
    Word(&'a Text<'a>),
}

/// Look up the executable before encoding the rest of argv or starting the process.
pub fn run(host: &dyn Host, command: ProbeCommand<'_>, timeout: Option<f64>) -> Res<String> {
    let (lookup, argv) = match command {
        ProbeCommand::List(argv) | ProbeCommand::Tuple(argv) => {
            let first = argv.first().ok_or_else(|| {
                let kind = match command {
                    ProbeCommand::List(_) => "list",
                    ProbeCommand::Tuple(_) => "tuple",
                    ProbeCommand::Word(_) => unreachable!(),
                };
                raise("IndexError", &format!("{kind} index out of range"))
            })?;
            (bytes_of(first)?, argv)
        }
        ProbeCommand::Word(word) => {
            let first = word
                .code_points()
                .next()
                .ok_or_else(|| raise("IndexError", "string index out of range"))?;
            let lookup = bytes_of(&Text::from_code_points(vec![first]))?;
            (lookup, std::slice::from_ref(word))
        }
    };
    if !host.which(&lookup) {
        return Ok(String::new());
    }
    let argv: Vec<Vec<u8>> = argv.iter().map(bytes_of).collect::<Res<_>>()?;
    Ok(quiet_stdout(host, &argv, timeout))
}

// ── the probes ──────────────────────────────────────────────────────────────────────────

pub fn scan_cpu_arch(host: &dyn Host) -> String {
    host.machine()
}

pub fn scan_cuda_version(host: &dyn Host) -> Option<String> {
    let output = run_quiet(host, &["nvcc", "--version"], 10.0);
    let (major, minor) = release_groups(&output)?;
    Some(format!("{major}{minor}"))
}

pub fn scan_gpus_per_node(host: &dyn Host) -> Option<usize> {
    let output = run_quiet(host, &["nvidia-smi", "-L"], 10.0);
    if output.is_empty() {
        return None;
    }
    let count = split_lines(&output)
        .iter()
        .filter(|line| line.trim_matches(trim_space).starts_with("GPU "))
        .count();
    Some(count)
}

fn first_query_line(host: &dyn Host, query: &str) -> Option<String> {
    let output = run_quiet(host, &["nvidia-smi", query, "--format=csv,noheader"], 10.0);
    split_lines(output.trim_matches(trim_space))
        .first()
        .map(|line| line.trim_matches(trim_space).to_owned())
}

pub fn scan_gpu_model(host: &dyn Host) -> Option<String> {
    first_query_line(host, "--query-gpu=name")
}

pub fn scan_driver_version(host: &dyn Host) -> Option<String> {
    first_query_line(host, "--query-gpu=driver_version")
}

/// The docker daemon probe of the terraforming emission: `docker info --format {{.ServerVersion}}` exits 0 with a
/// server version. A missing `docker` binary, an unreachable daemon or an empty answer is `false` (a measured fact,
/// recorded with [`DOCKER_PROBE_SOURCE`]; it is not a default).
pub fn scan_docker_reachable(host: &dyn Host) -> bool {
    !run_quiet(
        host,
        &["docker", "info", "--format", "{{.ServerVersion}}"],
        10.0,
    )
    .trim_matches(trim_space)
    .is_empty()
}

/// The provenance the emission records next to a probed `docker_capable`.
pub const DOCKER_PROBE_SOURCE: &str = "probe:docker-info";

/// `MemTotal` of `/proc/meminfo` in MiB (kB / 1024, rounded down), `None` when the file or the row cannot be read.
pub fn scan_host_ram_mib(host: &dyn Host) -> Option<u64> {
    let bytes = host.read_file(b"/proc/meminfo")?;
    parse_mem_total_mib(std::str::from_utf8(&bytes).ok()?)
}

/// A probed online CPU count with the probe that produced it (`host_safety.host_cpu_count` + `_source`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CpuCount {
    pub count: u64,
    pub source: &'static str,
}

/// Provenance of a count read from `nproc`.
pub const CPU_COUNT_NPROC_SOURCE: &str = "probe:nproc";
/// Provenance of a count read from the `processor` rows of `/proc/cpuinfo` (when `nproc` gave no number).
pub const CPU_COUNT_CPUINFO_SOURCE: &str = "probe:/proc/cpuinfo";

/// The online CPU count: `nproc`, else the `processor` rows of `/proc/cpuinfo`; `None` when neither gives a positive
/// number (the render that needs it then fails closed — no default count).
pub fn scan_host_cpu_count(host: &dyn Host) -> Option<CpuCount> {
    let nproc = run_quiet(host, &["nproc"], 5.0);
    if let Some(count) = nproc
        .trim_matches(trim_space)
        .parse::<u64>()
        .ok()
        .filter(|count| *count > 0)
    {
        return Some(CpuCount {
            count,
            source: CPU_COUNT_NPROC_SOURCE,
        });
    }
    let bytes = host.read_file(b"/proc/cpuinfo")?;
    parse_cpuinfo_processors(std::str::from_utf8(&bytes).ok()?).map(|count| CpuCount {
        count,
        source: CPU_COUNT_CPUINFO_SOURCE,
    })
}

/// The number of `processor : <n>` rows of a cpuinfo text; `None` when there is none.
pub fn parse_cpuinfo_processors(cpuinfo: &str) -> Option<u64> {
    let count = cpuinfo
        .lines()
        .filter(|line| {
            line.split_once(':')
                .is_some_and(|(key, _)| key.trim() == "processor")
        })
        .count() as u64;
    (count > 0).then_some(count)
}

/// The `MemTotal:  <n> kB` row of a meminfo text, in MiB.
pub fn parse_mem_total_mib(meminfo: &str) -> Option<u64> {
    meminfo.lines().find_map(|line| {
        let rest = line.strip_prefix("MemTotal:")?.trim();
        let kib: u64 = rest.strip_suffix("kB")?.trim().parse().ok()?;
        Some(kib / 1024)
    })
}

pub fn scan_gpu_memory(host: &dyn Host) -> Res<GpuMemory> {
    let output = run_quiet(
        host,
        &[
            "nvidia-smi",
            "--query-gpu=memory.total,compute_cap",
            "--format=csv,noheader,nounits",
        ],
        10.0,
    );
    let lines = split_lines(output.trim_matches(trim_space));
    parse_gpu_memory(lines.first().copied().unwrap_or_default())
}

/// One `show_gids` row of a RoCE v2 routable GID (`{hca, port, gid_index, ipv4, iface}`).
struct GidRow {
    hca: String,
    port: String,
    gid_index: GidIndex,
    ipv4: String,
    iface: String,
}

enum GidIndex {
    Number(String),
    Text(String),
}

fn gid_rows(host: &dyn Host) -> Res<Vec<GidRow>> {
    let output = run_quiet(host, &["show_gids"], 10.0);
    let mut rows = Vec::new();
    for line in split_lines(&output) {
        let tokens: Vec<_> = line
            .split(trim_space)
            .filter(|token| !token.is_empty())
            .collect();
        if tokens.len() < 5 || matches!(tokens[0], "DEV" | "---") {
            continue;
        }
        if !tokens.contains(&"v2") {
            continue;
        }
        let Some(ipv4) = tokens.iter().find(|token| is_ipv4_token(token)) else {
            continue;
        };
        let index_text = tokens[2];
        let gid_index = if digits_only(index_text)? {
            GidIndex::Number(decimal_integer(index_text)?.to_string())
        } else {
            GidIndex::Text(index_text.to_owned())
        };
        rows.push(GidRow {
            hca: tokens[0].to_owned(),
            port: tokens[1].to_owned(),
            gid_index,
            ipv4: (*ipv4).to_owned(),
            iface: tokens[tokens.len() - 1].to_owned(),
        });
    }
    Ok(rows)
}

fn decimal_report<R: GateReportValue>(decimal: &str) -> R {
    R::integer(decimal.parse().expect("canonical decimal integer"))
}

fn gid_row_value<R: GateReportValue>(row: &GidRow) -> R {
    let index = match &row.gid_index {
        GidIndex::Number(number) => decimal_report(number),
        GidIndex::Text(word) => R::literal(word),
    };
    R::record(vec![
        ("hca", R::literal(&row.hca)),
        ("port", R::literal(&row.port)),
        ("gid_index", index),
        ("ipv4", R::literal(&row.ipv4)),
        ("iface", R::literal(&row.iface)),
    ])
}

/// `sorted(os.listdir("/sys/class/infiniband"))` (code point order of the names), `[]` for an `OSError`.
fn infiniband_names(host: &dyn Host) -> Vec<Vec<u8>> {
    let mut names = host.list_dir(b"/sys/class/infiniband").unwrap_or_default();
    names.sort_by(|a, b| surrogateescaped(a).cmp(surrogateescaped(b)));
    names
}

/// `_read_iface_mtu(iface)`: the measured `mtu` of the interface, `None` when it cannot be read or parsed.
fn read_iface_mtu(host: &dyn Host, iface: &str) -> Option<String> {
    if iface.is_empty() {
        return None;
    }
    let path = format!("/sys/class/net/{iface}/mtu");
    let content = host.read_file(path.as_bytes())?;
    let decoded = decode_file_utf8(&content).ok()?;
    parse_integer(decoded.trim_matches(trim_space), MAX_INT_DIGITS).map(|number| number.to_string())
}

#[derive(Default)]
enum InterconnectGid {
    #[default]
    Absent,
    Single(String),
    Multiple(Vec<String>),
    Invalid,
}

impl InterconnectGid {
    fn report_value<R: GateReportValue>(&self) -> R {
        match self {
            Self::Absent => R::NULL,
            Self::Single(number) => decimal_report(number),
            Self::Multiple(numbers) => R::list(
                numbers
                    .iter()
                    .map(|number| decimal_report(number))
                    .collect(),
            ),
            Self::Invalid => R::literal("invalid"),
        }
    }
}

/// Observed NCCL and interface facts. Decimal GID and MTU measurements retain their full range.
#[derive(Default)]
pub struct Interconnect {
    pub(crate) hcas: Vec<String>,
    gid: InterconnectGid,
    pub(crate) socket_iface: Option<String>,
    mtu: Option<String>,
    sysfs_hcas: Vec<Vec<u8>>,
    rows: Vec<GidRow>,
}

impl Interconnect {
    pub(crate) fn from_scan_fields(
        hcas: Vec<String>,
        gid: Option<&str>,
        socket_iface: Option<String>,
        mtu: Option<String>,
    ) -> Self {
        Self {
            hcas,
            gid: gid.map_or(InterconnectGid::Absent, |index| {
                InterconnectGid::Single(index.into())
            }),
            socket_iface,
            mtu,
            ..Self::default()
        }
    }

    pub fn present(&self) -> bool {
        self.socket_iface.is_some()
    }

    pub(crate) fn gid_is_valid(&self) -> bool {
        matches!(
            self.gid,
            InterconnectGid::Single(_) | InterconnectGid::Multiple(_)
        )
    }

    pub(crate) fn mtu_decimal(&self) -> Option<&str> {
        self.mtu.as_deref()
    }

    pub fn socket_iface(&self) -> Option<&str> {
        self.socket_iface.as_deref()
    }

    pub(crate) fn deployed_gid_text(&self) -> String {
        match &self.gid {
            InterconnectGid::Absent => "None".into(),
            InterconnectGid::Single(number) => number.clone(),
            InterconnectGid::Multiple(numbers) => format!("[{}]", numbers.join(", ")),
            InterconnectGid::Invalid => "invalid".into(),
        }
    }

    /// The public report keeps field order, exact integers and surrogate-escaped sysfs names.
    pub fn report<R: GateReportValue>(
        &self,
        bandwidth_gbps: Option<f64>,
    ) -> (R::Object, R::Object) {
        let public = R::object(vec![
            (
                "type",
                R::literal(if self.present() {
                    "RoCE v2"
                } else {
                    "generic-ethernet"
                }),
            ),
            (
                "hca_devices",
                R::list(self.hcas.iter().map(|hca| R::literal(hca)).collect()),
            ),
            ("gid_index", self.gid.report_value()),
            (
                "socket_iface",
                self.socket_iface.as_deref().map_or(R::NULL, R::literal),
            ),
            ("mtu", self.mtu.as_deref().map_or(R::NULL, decimal_report)),
            ("bandwidth_gbps", bandwidth_gbps.map_or(R::NULL, R::number)),
            ("platform_preset", R::NULL),
        ]);
        let detail = R::object(vec![
            (
                "_sysfs_hcas",
                R::list(
                    self.sysfs_hcas
                        .iter()
                        .map(|name| R::wire_text(Text::from_os_bytes(name)))
                        .collect(),
                ),
            ),
            (
                "_roce_v2_gids",
                R::list(self.rows.iter().map(gid_row_value).collect()),
            ),
        ]);
        (public, detail)
    }
}

/// Probe the interconnect in original effect order. The first IPv4 by numeric sort is the bootstrap interface.
pub fn detect_interconnect(host: &dyn Host) -> Res<Interconnect> {
    let sysfs_hcas = infiniband_names(host);
    let rows = gid_rows(host)?;
    if rows.is_empty() {
        return Ok(Interconnect {
            hcas: Vec::new(),
            gid: InterconnectGid::Absent,
            socket_iface: None,
            mtu: None,
            sysfs_hcas,
            rows,
        });
    }
    let mut order: Vec<usize> = (0..rows.len()).collect();
    order.sort_by_key(|&at| ipv4_key(&rows[at].ipv4));
    let mut hcas = Vec::new();
    for &at in &order {
        let hca = &rows[at].hca;
        if !hcas.contains(hca) {
            hcas.push(hca.clone());
        }
    }
    let numbers: Option<Vec<&String>> = rows
        .iter()
        .map(|row| match &row.gid_index {
            GidIndex::Number(number) => Some(number),
            GidIndex::Text(_) => None,
        })
        .collect();
    let gid = match numbers {
        Some(mut numbers) => {
            // A GID parsed from decimal digits is canonical and nonnegative.
            numbers.sort_unstable_by(|a, b| a.len().cmp(&b.len()).then_with(|| a.cmp(b)));
            numbers.dedup();
            match numbers.as_slice() {
                [number] => InterconnectGid::Single((*number).clone()),
                _ => InterconnectGid::Multiple(numbers.into_iter().cloned().collect()),
            }
        }
        None => InterconnectGid::Invalid,
    };
    let bootstrap = &rows[order[0]];
    Ok(Interconnect {
        hcas,
        gid,
        socket_iface: Some(bootstrap.iface.clone()),
        mtu: read_iface_mtu(host, &bootstrap.iface),
        sysfs_hcas,
        rows,
    })
}

/// Local and remote hardware share the same exact integer and version fields.
pub struct Hardware {
    pub cpu_arch: Option<String>,
    pub gpu_model: Option<String>,
    pub gpus_per_node: Option<ExactInteger>,
    pub cuda: Option<String>,
    pub driver: Option<String>,
}

impl Hardware {
    pub fn report_fields<R: GateReportValue>(&self) -> [(&'static str, R); 5] {
        [
            (
                "cpu_arch",
                self.cpu_arch.as_deref().map_or(R::NULL, R::literal),
            ),
            (
                "gpu_model",
                self.gpu_model.as_deref().map_or(R::NULL, R::literal),
            ),
            (
                "gpus_per_node",
                self.gpus_per_node
                    .as_ref()
                    .map_or(R::NULL, ExactInteger::report_value),
            ),
            ("cuda", self.cuda.as_deref().map_or(R::NULL, R::literal)),
            ("driver", self.driver.as_deref().map_or(R::NULL, R::literal)),
        ]
    }

    /// The local scan uses different field names and ordering than the peer report.
    pub fn scan_report_fields<R: GateReportValue>(&self) -> [(&'static str, R); 5] {
        let [cpu, model, count, cuda, driver] = self.report_fields();
        [
            cpu,
            ("cuda_version", cuda.1),
            count,
            model,
            ("driver_version", driver.1),
        ]
    }

    /// Project the ordered facts needed by the native sub-manifest assembly.
    pub fn assembly_report(&self, memory: &GpuMemory) -> Result<Value, String> {
        fn integer(key: &str, value: Option<&ExactInteger>) -> Result<Value, String> {
            let Some(value) = value else {
                return Ok(Value::Null);
            };
            let decimal = value.as_decimal();
            if let Ok(number) = decimal.parse::<i64>() {
                Ok(number.into())
            } else if let Ok(number) = decimal.parse::<u64>() {
                Ok(number.into())
            } else {
                let digits = decimal.trim_start_matches('-').len();
                Err(format!(
                    "$.{key}: an integer of {digits} digits does not fit i64 or u64"
                ))
            }
        }
        Ok(json!({
            "cpu_arch": self.cpu_arch,
            "gpu_model": self.gpu_model,
            "gpus_per_node": integer("gpus_per_node", self.gpus_per_node.as_ref())?,
            "cuda": self.cuda,
            "driver": self.driver,
            "gpu_memory_model": memory.model,
            "gpu_vram_mib": integer("gpu_vram_mib", memory.vram_mib.as_ref())?,
            "compute_capability": memory.compute_capability,
        }))
    }
}

/// Local report queries keep their own probe order and compact CUDA version spelling.
pub fn collect_scan_hardware(host: &dyn Host) -> Res<(Hardware, GpuMemory)> {
    let cpu_arch = scan_cpu_arch(host);
    let cuda = scan_cuda_version(host);
    let gpus_per_node = scan_gpus_per_node(host).map(ExactInteger::from_count);
    let gpu_model = scan_gpu_model(host);
    let driver = scan_driver_version(host);
    let memory = scan_gpu_memory(host)?;
    Ok((
        Hardware {
            cpu_arch: Some(cpu_arch),
            gpu_model,
            gpus_per_node,
            cuda,
            driver,
        },
        memory,
    ))
}

pub fn collect_local_hw(host: &dyn Host) -> Hardware {
    // The nvcc probe precedes the rest of the hardware queries.
    let output = run_quiet(host, &["nvcc", "--version"], 10.0);
    let cuda = release_groups(&output).map(|(major, minor)| format!("{major}.{minor}"));
    Hardware {
        cpu_arch: Some(scan_cpu_arch(host)),
        gpu_model: scan_gpu_model(host),
        gpus_per_node: scan_gpus_per_node(host).map(ExactInteger::from_count),
        cuda,
        driver: scan_driver_version(host),
    }
}

pub fn git_branch(host: &dyn Host) -> Option<String> {
    let output = run_quiet(host, &["git", "rev-parse", "--abbrev-ref", "HEAD"], 10.0);
    let line = output.trim_matches(trim_space);
    (!line.is_empty()).then(|| line.to_owned())
}

/// `_iface_ipv4(iface)`: the first IPv4 of an interface from `ip -o -4 addr show`, `None` for any failure the original folds.
pub fn iface_ipv4(host: &dyn Host, iface: Option<&Text<'_>>) -> Res<Option<String>> {
    let name = iface
        .filter(|name| !name.is_empty())
        .map(bytes_of)
        .transpose()?;
    scan_iface_ipv4(host, name)
}

pub(crate) fn scan_iface_ipv4(host: &dyn Host, name: Option<Vec<u8>>) -> Res<Option<String>> {
    match name {
        Some(name) => read_iface_ipv4(host, name),
        None => Ok(None),
    }
}

/// Read the first IPv4 for the measured interface.
pub fn read_iface_ipv4(host: &dyn Host, iface: Vec<u8>) -> Res<Option<String>> {
    let mut argv: Vec<Vec<u8>> = ["ip", "-o", "-4", "addr", "show"]
        .iter()
        .map(|part| part.as_bytes().to_vec())
        .collect();
    argv.push(iface);
    match host.capture(&argv, None, Some(5.0)) {
        Capture::TimedOut | Capture::Failed { .. } => Ok(None),
        Capture::Exited {
            code,
            stdout,
            stderr,
        } => {
            // `subprocess.run(text=True)` decodes both streams before the return code is looked at: an undecodable stream raises
            // `UnicodeDecodeError` whatever the code was, so it is never folded into `None`.
            let (Ok(out), Ok(_)) = (decode(&stdout), decode(&stderr)) else {
                return Err(unsupported("an undecodable `ip` output (a UnicodeDecodeError the original does not fold) is not modelled"));
            };
            if code != 0 {
                return Ok(None);
            }
            Ok(inet_address(&out).map(str::to_owned))
        }
    }
}

// ── SSH collection ──────────────────────────────────────────────────────────────────────

pub const PEER_HW_PROBE: &str = "printf 'ARCH=%s\\n' \"$(uname -m)\"; printf 'GPUS=%s\\n' \"$(nvidia-smi -L 2>/dev/null | grep -c '^GPU ')\"; printf 'MODEL=%s\\n' \"$(nvidia-smi --query-gpu=name --format=csv,noheader 2>/dev/null | head -1)\"; printf 'DRIVER=%s\\n' \"$(nvidia-smi --query-gpu=driver_version --format=csv,noheader 2>/dev/null | head -1)\"; printf 'CUDA=%s\\n' \"$(nvcc --version 2>/dev/null | grep -oE 'release [0-9]+\\.[0-9]+' | grep -oE '[0-9]+\\.[0-9]+')\"; printf 'GPUMEM=%s\\n' \"$(nvidia-smi --query-gpu=memory.total,compute_cap --format=csv,noheader,nounits 2>/dev/null | head -1)\"";

const EGRESS_PEER_PROBE: [&str; 5] = [
    "(curl -sS -o /dev/null -w '%{http_code}' --max-time ",
    " https://",
    " 2>/dev/null || echo 000); echo; (timeout ",
    " bash -c '</dev/tcp/",
    "' 2>/dev/null && echo OK || echo FAIL)",
];

/// `_peer_ssh_diag(what, target, rc, stderr)`: the folded cause, kept in `PEER_SSH_LAST_ERROR` and printed with the stderr tail.
fn peer_ssh_diag(host: &dyn Host, what: &str, rc: Option<i32>, stderr: &str) {
    let detail = stderr.trim_matches(trim_space);
    let cause = if detail.contains("Host key verification failed")
        || detail.contains("REMOTE HOST IDENTIFICATION")
    {
        "host-key 미등록/불일치 — 메인 known_hosts 에 서브 키를 등록하라(ssh-keyscan)".to_string()
    } else if detail.contains("Permission denied") {
        "키 인증 거부 — 서브 authorized_keys 에 메인 공개키를 넣어라".to_string()
    } else if detail.contains("Could not resolve hostname")
        || detail.contains("Name or service not known")
    {
        "이름 해소 실패 — 주소/DNS 확인".to_string()
    } else if detail.contains("Connection timed out")
        || detail.contains("No route to host")
        || rc.is_none()
    {
        "네트워크 미도달/타임아웃".to_string()
    } else if rc == Some(127) || detail.contains("command not found") {
        "원격 도구 부재(nvidia-smi/uname 등) — PATH 또는 미설치".to_string()
    } else {
        format!(
            "미분류(rc={})",
            rc.map_or("None".to_string(), |code| code.to_string())
        )
    };
    host.peer_error(what, &cause);
    host.stderr_line(&format!("[scan] 서브 {what} 프로브 실패: {cause}"));
    if !detail.is_empty() {
        let start = detail.char_indices().rev().nth(499).map_or(0, |(at, _)| at);
        host.stderr_line(&format!("[scan]   ssh stderr: {}", &detail[start..]));
    }
}

fn failure_text(failure: &RunFailure) -> String {
    format!("{}: {}", failure.class, failure.message)
}

fn default_options() -> Vec<Vec<u8>> {
    ["-o", "BatchMode=yes", "-o", "ConnectTimeout=8"]
        .iter()
        .map(|part| part.as_bytes().to_vec())
        .collect()
}

fn ssh_options(options: &[Text<'static>]) -> Res<Vec<Vec<u8>>> {
    if options.is_empty() {
        Ok(default_options())
    } else {
        options.iter().map(bytes_of).collect()
    }
}

fn ssh_argv(options: &[Vec<u8>], target: Vec<u8>) -> Vec<Vec<u8>> {
    let mut argv = vec![b"ssh".to_vec()];
    argv.extend(options.iter().cloned());
    argv.push(target);
    argv.push(b"bash".to_vec());
    argv.push(b"-ls".to_vec());
    argv
}

/// One ssh round: stdout text of a successful run, `""` with the diagnostic for every failure (what the original does thrice).
fn ssh_round(host: &dyn Host, what: &str, argv: &[Vec<u8>], input: &str, timeout: f64) -> String {
    match run_text(host, argv, Some(input), Some(timeout)) {
        Ok(ran) if ran.code == 0 => ran.stdout,
        Ok(ran) => {
            peer_ssh_diag(host, what, Some(ran.code), &ran.stderr);
            String::new()
        }
        Err(failure) => {
            peer_ssh_diag(host, what, None, &failure_text(&failure));
            String::new()
        }
    }
}

/// Collect the peer's report using the supplied SSH options or the scanner defaults.
pub fn collect_peer_hw(
    host: &dyn Host,
    ssh_target: &Text<'_>,
    ssh_opts: &[Text<'static>],
) -> Res<Record> {
    let options = ssh_options(ssh_opts)?;
    let observed = peer_hardware(host, bytes_of(ssh_target)?, &options)?;
    Ok(peer_hardware_report::<Record>(observed.as_ref()))
}

/// Collect hardware through the resolved SSH target and the scanner defaults.
pub fn scan_peer_hardware(host: &dyn Host, target: &OsStr) -> Res<Option<(Hardware, GpuMemory)>> {
    peer_hardware(host, target.as_bytes().to_vec(), &default_options())
}

pub fn peer_hardware_report<R: GateReportValue>(
    observed: Option<&(Hardware, GpuMemory)>,
) -> R::Object {
    R::object(observed.map_or_else(Vec::new, |(facts, memory)| {
        facts
            .report_fields()
            .into_iter()
            .chain(memory.report_fields())
            .collect()
    }))
}

fn peer_hardware(
    host: &dyn Host,
    target: Vec<u8>,
    options: &[Vec<u8>],
) -> Res<Option<(Hardware, GpuMemory)>> {
    let argv = ssh_argv(options, target);
    let output = ssh_round(host, "HW", &argv, PEER_HW_PROBE, 25.0);
    if output.trim_matches(trim_space).is_empty() {
        return Ok(None);
    }
    let mut fields = std::collections::HashMap::new();
    for line in split_lines(&output) {
        if let Some((key, value)) = line.split_once('=') {
            fields.insert(key.trim_matches(trim_space), value.trim_matches(trim_space));
        }
    }
    let get = |name: &str| fields.get(name).copied().unwrap_or_default();
    let decoded = |name| {
        let value = get(name);
        (!value.is_empty()).then(|| value.to_owned())
    };
    let gpus_text = get("GPUS");
    let gpus_per_node = if digits_only(gpus_text)? {
        Some(ExactInteger::parse(gpus_text)?)
    } else {
        None
    };
    let facts = Hardware {
        cpu_arch: decoded("ARCH"),
        gpu_model: decoded("MODEL"),
        gpus_per_node,
        cuda: decoded("CUDA"),
        driver: decoded("DRIVER"),
    };
    let memory = parse_gpu_memory(get("GPUMEM"))?;
    Ok(Some((facts, memory)))
}

/// `shlex.quote(text)`.
fn shell_quote(word: &str) -> String {
    if word.is_empty() {
        return "''".to_owned();
    }
    if word
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "_@%+=:,./-".contains(c))
    {
        return word.to_owned();
    }
    format!("'{}'", word.replace('\'', "'\"'\"'"))
}

#[derive(Default)]
pub struct PeerModelEnv {
    pub nas_reachable: Option<bool>,
    pub hf_token_present: Option<bool>,
    pub probed: bool,
}

impl PeerModelEnv {
    pub fn report(&self) -> Value {
        let mut report = json!({
            "nas_reachable": self.nas_reachable,
            "hf_token_present": self.hf_token_present,
            "probed": self.probed,
        });
        if self.probed {
            report["source"] = "measured:peer-ssh".into();
        }
        report
    }
}

fn utf8_quoted_path(path: Option<&Path>, what: &str) -> Res<Option<String>> {
    path.filter(|path| !path.as_os_str().is_empty())
        .map(|path| {
            path.to_str()
                .map(shell_quote)
                .ok_or_else(|| unsupported(&format!("{what} with a lone surrogate")))
        })
        .transpose()
}

pub fn scan_peer_model_env(
    host: &dyn Host,
    target: &OsStr,
    nas: Option<&Path>,
    work_dir: Option<&Path>,
) -> Res<PeerModelEnv> {
    collect_peer_model_env(
        host,
        || Ok(target.as_bytes().to_vec()),
        || utf8_quoted_path(nas, "a NAS path"),
        || utf8_quoted_path(work_dir, "a sub work directory"),
        &default_options(),
    )
}

pub fn collect_peer_model_env_with_options(
    host: &dyn Host,
    ssh_target: &Text<'_>,
    nas_path: Option<&Text<'_>>,
    sub_work_dir: Option<&Text<'_>>,
    ssh_opts: &[Text<'static>],
) -> Res<PeerModelEnv> {
    let options = ssh_options(ssh_opts)?;
    let quote_path = |path: Option<&Text<'_>>, what: &str| {
        path.filter(|word| !word.is_empty())
            .map(|word| {
                word.as_str()
                    .map(shell_quote)
                    .ok_or_else(|| unsupported(&format!("{what} with a lone surrogate")))
            })
            .transpose()
    };
    collect_peer_model_env(
        host,
        || bytes_of(ssh_target),
        || quote_path(nas_path, "a NAS path"),
        || quote_path(sub_work_dir, "a sub work directory"),
        &options,
    )
}

/// The remote NAS and workspace tests return presence flags without returning any file contents.
fn collect_peer_model_env(
    host: &dyn Host,
    target: impl FnOnce() -> Res<Vec<u8>>,
    nas: impl FnOnce() -> Res<Option<String>>,
    work_dir: impl FnOnce() -> Res<Option<String>>,
    options: &[Vec<u8>],
) -> Res<PeerModelEnv> {
    let mut checks = Vec::new();
    if let Some(quoted) = nas()? {
        checks.push(format!("[ -d {quoted} ] && echo NAS=1 || echo NAS=0"));
    }
    if let Some(quoted) = work_dir()? {
        checks.push(crate::env_secret::remote_presence_test(&quoted));
    }
    if checks.is_empty() {
        return Ok(PeerModelEnv::default());
    }
    let argv = ssh_argv(options, target()?);
    let input = format!("{}\n", checks.join("\n"));
    let output = match run_text(host, &argv, Some(&input), Some(25.0)) {
        Ok(ran) if ran.code == 0 => ran.stdout,
        Ok(ran) => {
            peer_ssh_diag(host, "model-env", Some(ran.code), &ran.stderr);
            return Ok(PeerModelEnv::default());
        }
        Err(failure) => {
            peer_ssh_diag(host, "model-env", None, &failure_text(&failure));
            return Ok(PeerModelEnv::default());
        }
    };
    let mut observed = PeerModelEnv {
        probed: true,
        ..PeerModelEnv::default()
    };
    for (key, value) in output
        .split(trim_space)
        .filter_map(|word| word.split_once('='))
    {
        match key {
            "NAS" => observed.nas_reachable = Some(value == "1"),
            "TOK" => observed.hf_token_present = Some(value == "1"),
            _ => {}
        }
    }
    Ok(observed)
}

pub fn collect_peer_egress(
    host: &dyn Host,
    ssh_target: &Text<'_>,
    hf_host: &str,
    gw_host: &str,
    gw_port: &BigInt,
    timeout_seconds: &BigInt,
    ssh_opts: &[Text<'static>],
) -> Res<Egress> {
    let options = ssh_options(ssh_opts)?;
    let port = gw_port.to_string();
    let seconds = timeout_seconds.to_string();
    let limit = seconds.parse::<f64>().expect("decimal timeout") * 2.0 + 10.0;
    peer_egress(
        host,
        || bytes_of(ssh_target),
        &options,
        [hf_host, gw_host, &port, &seconds],
        limit,
    )
}

pub fn scan_peer_egress(host: &dyn Host, target: &OsStr) -> Res<Egress> {
    peer_egress(
        host,
        || Ok(target.as_bytes().to_vec()),
        &default_options(),
        ["huggingface.co", "8.8.8.8", "443", "5"],
        20.0,
    )
}

fn peer_egress(
    host: &dyn Host,
    target: impl FnOnce() -> Res<Vec<u8>>,
    options: &[Vec<u8>],
    [hf, gw, port, seconds]: [&str; 4],
    limit: f64,
) -> Res<Egress> {
    let probe = format!(
        "{}{seconds}{}{hf}{}{seconds}{}{gw}/{port}{}",
        EGRESS_PEER_PROBE[0],
        EGRESS_PEER_PROBE[1],
        EGRESS_PEER_PROBE[2],
        EGRESS_PEER_PROBE[3],
        EGRESS_PEER_PROBE[4]
    );
    let argv = ssh_argv(options, target()?);
    let output = ssh_round(host, "egress", &argv, &probe, limit);
    let lines: Vec<&str> = split_lines(&output)
        .into_iter()
        .map(|line| line.trim_matches(trim_space))
        .filter(|line| !line.is_empty())
        .collect();
    let code = lines.first().copied().unwrap_or("000");
    let hf_ok = if digits_only(code)? {
        let value = decimal_integer(code)?;
        value >= BigInt::from(200) && value < BigInt::from(500)
    } else {
        false
    };
    let gw_ok = lines.get(1) == Some(&"OK");
    Ok(Egress { hf_ok, gw_ok })
}

pub struct Egress {
    hf_ok: bool,
    gw_ok: bool,
}

impl Egress {
    pub fn status(&self) -> &'static str {
        if self.hf_ok && self.gw_ok {
            "online"
        } else {
            "restricted"
        }
    }

    pub fn report(&self) -> Value {
        json!({
            "egress": self.status(),
            "hf_reachable": self.hf_ok,
            "gateway_reachable": self.gw_ok,
        })
    }
}

// ── network ────────────────────────────────────────────────────────────────────────────

fn resolver_nul(what: &str) -> crate::scan_node::Failure {
    unsupported(&format!("{what} with a NUL: CPython hands the truncated name to the C resolver (an unmeasured shape), not modelled"))
}

fn resolver_non_ascii(what: &str) -> crate::scan_node::Failure {
    unsupported(&format!(
        "{what} with a non-ASCII character: CPython IDNA-encodes it for the resolver, not modelled"
    ))
}

fn resolver_bytes<'a>(word: &'a [u8], what: &str) -> Res<&'a str> {
    if word.contains(&0) {
        return Err(resolver_nul(what));
    }
    if !word.is_ascii() {
        return Err(resolver_non_ascii(what));
    }
    Ok(std::str::from_utf8(word).expect("ASCII is UTF-8"))
}

pub fn scan_local_egress(host: &dyn Host) -> Egress {
    let hf_ok = host.https_head_ok("huggingface.co", Some(5.0));
    let gw_ok = host.tcp_connect("8.8.8.8", 443, Some(5.0));
    Egress { hf_ok, gw_ok }
}

pub fn scan_peer_reachable(host: &dyn Host, name: &OsStr, port: &BigInt) -> Res<bool> {
    let name = resolver_bytes(name.as_bytes(), "a peer host")?;
    let port = u16::try_from(port).map_err(|_| {
        unsupported("a port outside 0-65535 (OverflowError in CPython) is not modelled")
    })?;
    Ok(host.tcp_connect(name, port, Some(5.0)))
}

pub fn scan_loopback_address(host: &dyn Host, name: &str) -> Res<Option<String>> {
    if name.is_empty() {
        return Ok(None);
    }
    let name = resolver_bytes(name.as_bytes(), "a host name")?;
    Ok(loopback_address(host, name))
}

fn loopback_address(host: &dyn Host, name: &str) -> Option<String> {
    host.resolve(name)?
        .into_iter()
        .find(|address| address.starts_with("127.") || address == "::1")
}
