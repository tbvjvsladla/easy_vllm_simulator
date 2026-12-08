//! `preload_ram_gate.py`: the deterministic available-RAM gate that runs before a checkpoint is loaded.
//!
//! The gate refuses a load when `ceil(checkpoint_bytes / tp / MiB) + floor_mib` exceeds `MemAvailable`, after one
//! cache-dropping attempt through the installed sudoers helper. This module is the language-level core: the five public
//! functions of the original (`mem_available_mib`, `checkpoint_bytes_for`, `offloadable_bytes_for`, `try_drop_caches`,
//! `gate`) over Python-typed values, with every operating-system effect behind a trait:
//!
//! * [`MeminfoSource`] opens the text `mem_available_mib` reads (`/proc/meminfo` in production);
//! * [`DropSystem`] answers `os.path.exists(DROP_HELPER)` and runs the helper command;
//! * [`Provider`] is what `gate` calls: the available memory and one cache drop;
//! * [`Host`] adds the two sinks the gate writes to: standard error (the default log) and the caller's own log callable.
//!
//! The checkpoint and offload sizes are the model owner's (`model_config`), called here as the original calls
//! `parse_model_config`; nothing of that logic is copied. Values are never validated ahead of the point where the original
//! first uses them, so a malformed argument fails at the same step, after the same effects, with the same exception.

use crate::error::{Error, ErrorKind};
use crate::model_config;
use crate::model_dyn::{int_floor_div, Warnings};
use crate::model_files::os_failure;
use crate::operation_record::{
    compare_integer, display, int_of, integer, truthy, Members, ObjectFields,
};
use crate::pyexpr::{int_div_power_of_two, Res};
use crate::rank_recipes::percent_d;
use agent_runtime_support::json::wire::Record;
use num_bigint::BigInt;
use num_traits::One;
use std::cmp::Ordering;
use std::io::Read;

/// One mebibyte.
pub const MIB: u32 = 1024 * 1024;
/// The sudoers helper that drops the page cache.
pub const DROP_HELPER: &str = "/usr/local/sbin/vllm-drop-caches";
/// The file `mem_available_mib` reads.
pub const MEMINFO_PATH: &str = "/proc/meminfo";
/// The refusal of a gate that would judge a load without a floor. The floor is the node manifest's
/// `host_safety.mem_floor_mib` (the memory-watchdog threshold); the gate has no default of its own (plan_26120817 D12).
pub const FLOOR_UNSET: &str = "floor_mib 미지정 — 노드 manifest host_safety.mem_floor_mib(메모리 워치독 임계)를 넘겨라(기본값 없음 · plan_26120817 D12)";
/// How long the helper may run before it is killed.
pub const HELPER_TIMEOUT_SECONDS: u64 = 30;
/// What the default log writes before each message.
const LOG_PREFIX: &str = "[preload-gate] ";
/// The raw read size of Python's text layer; a decoding error names its position inside the chunk that held it.
const CHUNK_BYTES: usize = 8192;

// ── the operating-system seams ───────────────────────────────────────────────────────────────────

/// Where the memory figures are read from: `open(path, encoding="ascii")`, positioned at the start of the file.
pub trait MeminfoSource {
    fn open(&mut self) -> Res<Box<dyn Read>>;
}

/// The command `try_drop_caches` runs: `subprocess.run(argv, stdout=DEVNULL, stderr=DEVNULL, timeout=...)`. Standard
/// output and standard error are always the null device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HelperRequest {
    pub argv: [&'static str; 3],
    pub timeout_seconds: u64,
}

/// The request `try_drop_caches` makes: `sudo -n <helper>` with a thirty-second limit.
pub const DROP_REQUEST: HelperRequest = HelperRequest {
    argv: ["sudo", "-n", DROP_HELPER],
    timeout_seconds: HELPER_TIMEOUT_SECONDS,
};

/// How a helper run ended: with an exit status (a negative one is a signal), or with any exception of the original's
/// `except Exception` (not found, not permitted, timed out, any other `OSError`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HelperRun {
    Exited(i64),
    Failed,
}

/// The existence test and the run of the cache-dropping helper.
pub trait DropSystem {
    /// `os.path.exists(DROP_HELPER)`.
    fn helper_exists(&mut self) -> bool;
    fn run_helper(&mut self, request: &HelperRequest) -> HelperRun;
}

/// What `gate` asks of the machine, at the level the original's own callers replace it: the available memory in MiB (an
/// integer, or `None` when the file has no such line) and one attempt to drop the caches.
pub trait Provider {
    fn mem_available_mib(&mut self) -> Res<Record>;
    fn try_drop_caches(&mut self) -> Res<bool>;

    /// The machine's integer reading. Existing providers can use their legacy observation.
    fn available_mib(&mut self) -> Res<Option<BigInt>> {
        match self.mem_available_mib()? {
            Record::Null => Ok(None),
            Record::Integer(number) => Ok(Some(number.parse().expect("validated integer"))),
            other => Err(Error::new(
                ErrorKind::Type,
                format!("expected integer MemAvailable, got '{}'", other.type_name()),
            )),
        }
    }
}

/// A [`Provider`] and the places `gate` writes to.
pub trait Host: Provider {
    /// `sys.stderr.write(text)`: the complete text, newline included.
    fn write_stderr(&mut self, text: &str) -> Res<()>;
    /// The caller's own `log(message)` callable. Only reached when the caller supplied a real callable.
    fn call_log(&mut self, message: &str) -> Res<()>;
}

// ── mem_available_mib ────────────────────────────────────────────────────────────────────────────

/// The lines of an ASCII text file read the way Python's text layer reads one: raw chunks decoded as they arrive (a byte
/// above 127 is a `UnicodeDecodeError` naming its position in its chunk, and nothing of that chunk is used), `\r\n` and `\r`
/// read as `\n`, and a line handed over as soon as its end has arrived.
struct AsciiLines {
    reader: Box<dyn Read>,
    buffer: Vec<u8>,
    scanned: usize,
    carriage_held: bool,
    finished: bool,
}

impl AsciiLines {
    fn new(reader: Box<dyn Read>) -> Self {
        AsciiLines {
            reader,
            buffer: Vec::new(),
            scanned: 0,
            carriage_held: false,
            finished: false,
        }
    }

    fn next_line(&mut self) -> Res<Option<Vec<u8>>> {
        loop {
            let end = self.buffer[self.scanned..]
                .iter()
                .position(|&byte| byte == b'\n');
            if let Some(offset) = end {
                let rest = self.buffer.split_off(self.scanned + offset + 1);
                self.scanned = 0;
                return Ok(Some(std::mem::replace(&mut self.buffer, rest)));
            }
            self.scanned = self.buffer.len();
            if self.finished {
                self.scanned = 0;
                return Ok(if self.buffer.is_empty() {
                    None
                } else {
                    Some(std::mem::take(&mut self.buffer))
                });
            }
            self.read_chunk()?;
        }
    }

    fn read_chunk(&mut self) -> Res<()> {
        let mut chunk = [0u8; CHUNK_BYTES];
        let count = loop {
            match self.reader.read(&mut chunk) {
                Ok(count) => break count,
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(os_failure(&error, None)),
            }
        };
        if count == 0 {
            self.finished = true;
            if self.carriage_held {
                self.carriage_held = false;
                self.buffer.push(b'\n');
            }
            return Ok(());
        }
        let chunk = &chunk[..count];
        if let Some(position) = chunk.iter().position(|&byte| byte >= 0x80) {
            return Err(Error::new(
                ErrorKind::TextDecode,
                format!(
                    "'ascii' codec can't decode byte 0x{:02x} in position {position}: ordinal not in range(128)",
                    chunk[position]
                ),
            ));
        }
        for &byte in chunk {
            if self.carriage_held {
                self.carriage_held = false;
                self.buffer.push(b'\n');
                if byte == b'\n' {
                    continue;
                }
            }
            if byte == b'\r' {
                self.carriage_held = true;
            } else {
                self.buffer.push(byte);
            }
        }
        Ok(())
    }
}

/// Whether Python's `str.split()` treats an ASCII byte as a separator.
fn is_ascii_separator(byte: u8) -> bool {
    matches!(byte, 0x09..=0x0d | 0x1c..=0x20)
}

/// `mem_available_mib()`: the `MemAvailable` figure in MiB (`kB // 1024`, rounded down), `None` when no line starts with
/// `MemAvailable:`. A file that cannot be opened or decoded, or a line without a usable integer, is the exception Python raises;
/// reading stops at the first matching line.
pub fn mem_available_mib(source: &mut dyn MeminfoSource) -> Res<Record> {
    read_available_mib(source).map(optional_integer)
}

pub(crate) fn read_available_mib(source: &mut dyn MeminfoSource) -> Res<Option<BigInt>> {
    let mut lines = AsciiLines::new(source.open()?);
    while let Some(line) = lines.next_line()? {
        if !line.starts_with(b"MemAvailable:") {
            continue;
        }
        let token = line
            .split(|&byte| is_ascii_separator(byte))
            .filter(|piece| !piece.is_empty())
            .nth(1)
            .ok_or_else(|| Error::new(ErrorKind::Index, "list index out of range"))?;
        let text = String::from_utf8_lossy(token);
        let kilobytes = agent_runtime_support::decimal::int_from_points(
            &text.chars().map(u32::from).collect::<Vec<_>>(),
        )?;
        return int_floor_div(&kilobytes, &BigInt::from(1024)).map(Some);
    }
    Ok(None)
}

/// `open(path, "rb")` of a text file: a directory is the `IsADirectoryError` Python's `open` raises (the open itself succeeds;
/// the file object's own check of the descriptor refuses it).
pub fn open_text_file(path: &std::path::Path) -> Res<std::fs::File> {
    if path.as_os_str().as_encoded_bytes().contains(&0) {
        return Err(Error::new(ErrorKind::Value, "embedded null byte"));
    }
    let file = std::fs::File::open(path).map_err(|error| os_failure(&error, Some(path)))?;
    match file.metadata() {
        Ok(metadata) if metadata.is_dir() => Err(os_failure(
            &std::io::Error::from_raw_os_error(21),
            Some(path),
        )),
        _ => Ok(file),
    }
}

// ── try_drop_caches ──────────────────────────────────────────────────────────────────────────────

/// `try_drop_caches()`: `True` only when the helper exists and its run exits with status 0. A missing helper, a non-zero
/// status and every exception of the run are `False`; nothing is logged here.
pub fn try_drop_caches(system: &mut dyn DropSystem) -> bool {
    if !system.helper_exists() {
        return false;
    }
    system.run_helper(&DROP_REQUEST) == HelperRun::Exited(0)
}

// ── the sizes the model owner derives ────────────────────────────────────────────────────────────

fn optional_integer(value: Option<BigInt>) -> Record {
    value.map_or(Record::Null, integer)
}

/// `warnings if warnings is not None else []`: the caller's object, or a list nobody sees.
fn with_warnings<T>(
    warnings: Option<&mut Record>,
    body: impl FnOnce(&mut Warnings<'_>) -> Res<T>,
) -> Res<T> {
    let mut private = Record::Array(Vec::new());
    let target = match warnings {
        Some(given) if !matches!(given, Record::Null) => given,
        _ => &mut private,
    };
    body(&mut Warnings::from_record(target))
}

/// `checkpoint_bytes_for(host_path, warnings=None)`: the total bytes of the checkpoint files, the model owner's
/// `_native_weight_bytes`; `warnings` is the caller's list (written to in place) or `None`.
pub fn checkpoint_bytes_for(host_path: &Record, warnings: Option<&mut Record>) -> Res<Record> {
    with_warnings(warnings, |sink| {
        model_config::native_weight_bytes(host_path, sink).map(optional_integer)
    })
}

pub(crate) fn checkpoint_at(
    host_path: &std::path::Path,
    warnings: &mut Vec<String>,
) -> Res<Option<BigInt>> {
    model_config::native_weight_bytes_at(host_path, |warning| {
        warnings.push(warning);
        Ok(())
    })
}

/// `offloadable_bytes_for(host_path, mechanism, warnings=None)`: the bytes an NVMe mmap keeps out of residency, the model
/// owner's `offloadable_weight_bytes` (`None` = not derivable, `0` = no such tensor).
pub fn offloadable_bytes_for(
    host_path: &Record,
    mechanism: &Record,
    warnings: Option<&mut Record>,
) -> Res<Record> {
    with_warnings(warnings, |sink| {
        model_config::offloadable_weight_bytes(host_path, mechanism, sink).map(optional_integer)
    })
}

// ── gate ─────────────────────────────────────────────────────────────────────────────────────────

/// What `log or (lambda m: print(...))` came to for the caller's `log`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LogChoice {
    /// A falsy `log`: the default, one line on standard error.
    Default,
    /// A callable the caller holds: each message is handed to it.
    Callback,
    /// A truthy object that is not callable: calling it is the `TypeError` naming its type.
    NotCallable(String),
}

impl LogChoice {
    /// The choice for a `log` that is plain data (no data is ever callable): falsy gives the default.
    pub fn of_data(value: &Record) -> LogChoice {
        if truthy(value) {
            LogChoice::NotCallable(value.type_name().to_string())
        } else {
            LogChoice::Default
        }
    }
}

/// The arguments of `gate`, as the caller gave them (nothing is converted before the gate itself converts it).
pub struct GateArguments<'a> {
    pub checkpoint_bytes: &'a Record,
    pub tp: &'a Record,
    /// `None` = the caller supplied no floor (there is no default · plan_26120817 D12); an explicit null is `Some(Null)`.
    pub floor_mib: Option<&'a Record>,
    pub auto_drop: &'a Record,
    pub log: LogChoice,
}

fn log(host: &mut dyn Host, choice: &LogChoice, message: &str) -> Res<()> {
    match choice {
        LogChoice::Default => host.write_stderr(&format!("{LOG_PREFIX}{message}\n")),
        LogChoice::Callback => host.call_log(message),
        LogChoice::NotCallable(type_name) => Err(Error::new(
            ErrorKind::Type,
            format!("'{type_name}' object is not callable"),
        )),
    }
}

fn gibibytes(checkpoint: &Record) -> Res<f64> {
    match checkpoint {
        Record::Float(bytes) => Ok(bytes / 1_073_741_824.0),
        Record::Bool(flag) => int_div_power_of_two(&BigInt::from(u8::from(*flag)), 30),
        Record::Integer(bytes) => {
            int_div_power_of_two(&bytes.parse().expect("validated integer"), 30)
        }
        other => Err(Error::new(
            ErrorKind::Type,
            format!(
                "unsupported operand type(s) for /: '{}' and 'int'",
                other.type_name()
            ),
        )),
    }
}

pub struct GateReport<Reading> {
    pub ok: bool,
    pub skipped: bool,
    pub required_mib: Option<BigInt>,
    avail_before_mib: Reading,
    pub avail_after_mib: Reading,
    pub dropped: bool,
}

impl<Reading> GateReport<Reading> {
    fn into_wire(self, available: impl Fn(Reading) -> Record) -> Members {
        let mut row = Members::new();
        row.set("ok", Record::Bool(self.ok));
        row.set("skipped", Record::Bool(self.skipped));
        row.set("required_mib", optional_integer(self.required_mib));
        row.set("avail_before_mib", available(self.avail_before_mib));
        row.set("avail_after_mib", available(self.avail_after_mib));
        row.set("dropped", Record::Bool(self.dropped));
        row
    }
}

impl GateReport<Option<BigInt>> {
    pub(crate) fn into_wire_integers(self) -> Members {
        self.into_wire(optional_integer)
    }
}

pub(crate) fn show_mib(mib: &Option<BigInt>) -> String {
    mib.as_ref()
        .map_or_else(|| "None".into(), BigInt::to_string)
}

pub(crate) trait MemoryReading: Clone {
    fn unknown() -> Self;
    fn read(host: &mut dyn Host) -> Res<Self>;
    fn compare_required(&self, below: bool, required: &BigInt) -> Res<bool>;
    fn display(&self) -> String;
    fn percent_decimal(&self) -> Res<String>;
}

impl MemoryReading for Option<BigInt> {
    fn unknown() -> Self {
        None
    }

    fn read(host: &mut dyn Host) -> Res<Self> {
        host.available_mib()
    }

    fn compare_required(&self, below: bool, required: &BigInt) -> Res<bool> {
        Ok(self
            .as_ref()
            .is_some_and(|available| (available < required) == below))
    }

    fn display(&self) -> String {
        show_mib(self)
    }

    fn percent_decimal(&self) -> Res<String> {
        self.as_ref().map(BigInt::to_string).ok_or_else(|| {
            Error::new(
                ErrorKind::Type,
                "%d format: a real number is required, not NoneType",
            )
        })
    }
}

impl MemoryReading for Record {
    fn unknown() -> Self {
        Record::Null
    }

    fn read(host: &mut dyn Host) -> Res<Self> {
        host.mem_available_mib()
    }

    fn compare_required(&self, below: bool, required: &BigInt) -> Res<bool> {
        if matches!(self, Record::Null) {
            return Ok(false);
        }
        let ordering = compare_integer(self, required, if below { "<" } else { ">=" })?;
        Ok(ordering.is_some_and(|order| (order == Ordering::Less) == below))
    }

    fn display(&self) -> String {
        display(self).to_string()
    }

    fn percent_decimal(&self) -> Res<String> {
        percent_d(self)
    }
}

impl<Reading> GateReport<Reading> {
    pub(crate) fn cli_line(&self) -> String
    where
        Reading: MemoryReading,
    {
        let mut line = String::from(if self.ok {
            "[preload-gate] PASS required="
        } else {
            "[preload-gate] REFUSE required="
        });
        line.push_str(&show_mib(&self.required_mib));
        line.push_str("MiB avail=");
        line.push_str(&self.avail_before_mib.display());
        line.push('→');
        line.push_str(&self.avail_after_mib.display());
        line.push_str(if self.dropped {
            "MiB dropped=True\n"
        } else {
            "MiB dropped=False\n"
        });
        line
    }
}

fn required_mib(checkpoint_bytes: BigInt, tp: &BigInt, floor_mib: BigInt) -> Res<BigInt> {
    let per_node = int_floor_div(&-checkpoint_bytes, tp)?;
    Ok(floor_mib - int_floor_div(&per_node, &BigInt::from(MIB))?)
}

fn skipped_gate<Reading: MemoryReading>(
    host: &mut dyn Host,
    choice: &LogChoice,
) -> Res<GateReport<Reading>> {
    log(
        host,
        choice,
        "⚠ 체크포인트 크기 미상(index total_size 부재) — 게이트 생략(음성정직·false-block 금지)",
    )?;
    Ok(GateReport {
        ok: true,
        skipped: true,
        required_mib: None,
        avail_before_mib: Reading::read(host)?,
        avail_after_mib: Reading::unknown(),
        dropped: false,
    })
}

fn enforce_gate<Reading: MemoryReading>(
    host: &mut dyn Host,
    choice: &LogChoice,
    required: BigInt,
    auto_drop: bool,
    refusal: impl FnOnce(&Reading, &BigInt) -> Res<String>,
) -> Res<GateReport<Reading>> {
    let before = Reading::read(host)?;
    let mut available = before.clone();
    let mut dropped = false;
    if available.compare_required(true, &required)? && auto_drop {
        log(
            host,
            choice,
            &format!(
                "부족(MemAvailable={}MiB < required={required}MiB) → drop-caches 시도",
                available.percent_decimal()?,
            ),
        )?;
        dropped = host.try_drop_caches()?;
        if dropped {
            available = Reading::read(host)?;
            log(
                host,
                choice,
                &format!(
                    "drop-caches 후 MemAvailable={}MiB",
                    available.percent_decimal()?,
                ),
            )?;
        } else {
            log(
                host,
                choice,
                "drop-caches 헬퍼 미가용(미설치/무권한) — install_host_safety.sh 참조",
            )?;
        }
    }
    let ok = available.compare_required(false, &required)?;
    if !ok {
        log(host, choice, &refusal(&available, &required)?)?;
    }
    Ok(GateReport {
        ok,
        skipped: false,
        required_mib: Some(required),
        avail_before_mib: before,
        avail_after_mib: available,
        dropped,
    })
}

fn refusal_message(
    available: &str,
    required: &BigInt,
    gibibytes: &str,
    tp: &BigInt,
    floor: &str,
) -> String {
    format!("거부: MemAvailable={available}MiB < required={required}MiB (ckpt={gibibytes}GiB ÷ tp={tp} + floor={floor}MiB) — 잔존 컨테이너/페이지캐시 정리 후 재시도 (헌법 호스트 안전체계 따름정리)")
}

/// Runs the gate for a checkpoint size derived from the model or parsed as an integer.
pub fn gate_integers(
    host: &mut dyn Host,
    checkpoint_bytes: Option<&BigInt>,
    tp: BigInt,
    floor_mib: Option<BigInt>,
    auto_drop: bool,
    choice: &LogChoice,
) -> Res<GateReport<Option<BigInt>>> {
    let Some(checkpoint) = checkpoint_bytes.filter(|bytes| **bytes > BigInt::ZERO) else {
        return skipped_gate(host, choice);
    };
    let floor_mib = floor_mib.ok_or_else(|| Error::new(ErrorKind::Value, FLOOR_UNSET))?;
    let tp = tp.max(BigInt::one());
    let required = required_mib(checkpoint.clone(), &tp, floor_mib.clone())?;
    enforce_gate::<Option<BigInt>>(host, choice, required, auto_drop, |available, required| {
        let size = int_div_power_of_two(checkpoint, 30)?;
        let gibibytes = agent_runtime_support::repr_text::format_fixed_decimal(size, 2);
        Ok(refusal_message(
            &available.display(),
            required,
            &gibibytes,
            &tp,
            &floor_mib.to_string(),
        ))
    })
}

/// The real system reports integer MiB. Calls with Python coercions keep the
/// legacy binding and failure order at the service boundary.
pub(crate) fn gate_for_system(host: &mut dyn Host, args: &GateArguments<'_>) -> Res<Members> {
    let checkpoint = match args.checkpoint_bytes {
        Record::Integer(bytes) => Some(bytes.parse().expect("validated integer")),
        Record::Null => None,
        _ => return gate(host, args),
    };
    let (Record::Integer(tp), Some(Record::Integer(floor_mib))) = (args.tp, args.floor_mib) else {
        return gate(host, args);
    };
    let report = gate_integers(
        host,
        checkpoint.as_ref(),
        tp.parse().expect("validated integer"),
        Some(floor_mib.parse().expect("validated integer")),
        truthy(args.auto_drop),
        &args.log,
    )?;
    Ok(report.into_wire_integers())
}

pub(crate) fn gate_with_reading(
    host: &mut dyn Host,
    arguments: &GateArguments<'_>,
) -> Res<GateReport<Record>> {
    let choice = &arguments.log;
    let checkpoint = arguments.checkpoint_bytes;
    if !truthy(checkpoint)
        || compare_integer(checkpoint, &BigInt::ZERO, "<=")?
            .is_some_and(|order| order != Ordering::Greater)
    {
        return skipped_gate(host, choice);
    }
    let tp = int_of(arguments.tp)?.max(BigInt::one());
    let checkpoint_bytes = int_of(checkpoint)?;
    let Some(floor) = arguments.floor_mib else {
        return Err(Error::new(ErrorKind::Value, FLOOR_UNSET));
    };
    let required = required_mib(checkpoint_bytes, &tp, int_of(floor)?)?;
    enforce_gate::<Record>(
        host,
        choice,
        required,
        truthy(arguments.auto_drop),
        |available, required| {
            let size = gibibytes(checkpoint)?;
            let gibibytes = agent_runtime_support::repr_text::format_fixed_decimal(size, 2);
            Ok(refusal_message(
                &available.display(),
                required,
                &gibibytes,
                &tp,
                &percent_d(floor)?,
            ))
        },
    )
}

/// Runs the gate with the legacy caller's integer coercions, log object and observations.
pub fn gate(host: &mut dyn Host, arguments: &GateArguments<'_>) -> Res<Members> {
    Ok(gate_with_reading(host, arguments)?.into_wire(|value| value))
}
