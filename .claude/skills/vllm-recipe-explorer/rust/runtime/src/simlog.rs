//! `simlog_writer.py`: the simulation-log writer of the recipe explorer, five functions over the user's own paths.
//!
//! * `new_run_dir(repo_root, run_id)`: `os.path.join(repo_root, "docs", "simlog", run_id)`, `os.makedirs(path, exist_ok=True)`, the path.
//! * `_trial_prefix(trial_number)`: `"trial%02d" % int(trial_number)`.
//! * `write_trial(run_dir, trial_number, vllm_log_text, profile_dict, candidate_dict, smoke_dict)`: `makedirs(run_dir)` first, then the
//!   prefix, then four files in order: the log, the profile JSON, the candidate (YAML when the module's `_yaml` is set, else JSON) and the
//!   smoke JSON; each is opened (and so created or truncated) before its content is prepared, written, closed; the prefix.
//! * `append_correction(run_dir, record_dict)`: `makedirs`, the line `json.dumps(record, ensure_ascii=False)` built before the open,
//!   `"a"`, one write of `line + "\n"`, the path.
//! * `write_summary(run_dir, summary_dict)`: `makedirs`, open `"w"`, `json.dump(..., ensure_ascii=False, indent=2)`, the path.
//!
//! The behaviour is the original's, including what it does not do: no atomic write, no rollback, no lock, no bounds on the trial
//! number; an earlier file or the beginning of a failed one stays. `json.dump` writes the chunks of the pure-Python encoder one by one
//! (see `operation_record::write_json_chunks`), so what a file holds when a chunk cannot be encoded as UTF-8 (a lone surrogate) is every chunk
//! before it; a text file's `write` encodes its chunk first, so the failing chunk is not written and the bytes of the earlier ones are
//! flushed when the file is closed. The candidate YAML is rendered whole by `yaml::to_block_text` before any write, and the text it
//! writes never needs the encoding to fail (every character it cannot write is escaped), so it is written as one piece.
//!
//! Observation: every file-system step is the real one; a [`Host`] may be told about them (the checks' control record), and production
//! passes one that is not interested. Nothing here selects a provider or looks anything up.

use crate::error::{Error, ErrorKind};
use crate::escalation::Raised;
use crate::model_files::{exists, is_dir, join, os_failure, ModelValue};
use crate::operation_record::{self, bind, int_of, string, text, Layout, Members, ObjectFields};
use crate::recipe_set::split_path;
use agent_runtime_support::encoding::EncodeError;
use agent_runtime_support::json::call::{required, Param, Signature};
use agent_runtime_support::json::wire::Record;
use agent_runtime_support::json::wire::Text;
use agent_runtime_support::serde_json::Value;
use agent_runtime_support::yaml;
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::PathBuf;

pub const MODULE: &str = "simlog_writer";

/// The default of the module global `_yaml`: PyYAML 6.0.3 imported (`true`), or the original's `_yaml = None` fallback (`false`).
pub const YAML_VERSION: &str = "6.0.3";

/// What the checks observe of one call; production observes nothing.
pub trait Host {
    /// Whether [`Host::record`] wants its events (the event is not built otherwise).
    fn enabled(&self) -> bool {
        false
    }
    /// One file-system step, in order: `makedirs`, `makedirs_error`, `file_open`, `file_open_error`, `file_write_error`,
    /// `file_close_error`, `file_close`.
    fn record(&mut self, _name: &str, _fields: Vec<(&str, Record)>) {}
    /// The raw end of a file just opened. A production host keeps the real file; the checks' host may wrap it in a controlled one.
    fn raw_file(&mut self, _path: &Text<'static>, file: std::fs::File) -> Box<dyn Raw> {
        Box::new(FsRaw::new(file))
    }
}

/// A host that observes nothing.
pub struct Plain;

impl Host for Plain {}

/// The five arguments of a `UnicodeEncodeError` (`encoding` is always `utf-8`, the reason `surrogates not allowed`).
#[derive(Clone, Debug)]
pub struct EncodeArgs {
    pub object: Text<'static>,
    pub start: usize,
    pub end: usize,
}

/// An exception of a call, with the constructor arguments the builtin `UnicodeEncodeError` needs for each row of its chain (the row of
/// `raised` first, then its context, ...; `None` for a row of another class).
#[derive(Clone, Debug)]
pub struct Thrown {
    pub raised: Raised,
    pub row_args: Vec<Option<EncodeArgs>>,
}

impl Thrown {
    /// An exception whose chain has no `UnicodeEncodeError` row.
    pub fn plain(raised: Raised) -> Box<Thrown> {
        Box::new(Thrown {
            raised,
            row_args: Vec::new(),
        })
    }

    /// `top.__context__ = context`: the implicit chain, the context replacing whatever context `top` had (as the interpreter's own
    /// `_PyErr_ChainExceptions` does when a close error is chained onto the error that came before it).
    fn with_context(mut self: Box<Thrown>, context: &Thrown) -> Box<Thrown> {
        let top = self.row_args.first().cloned().flatten();
        self.raised.cause = Some(Box::new(context.raised.clone()));
        self.raised.via_context = true;
        self.raised.suppress_context = false;
        self.row_args = std::iter::once(top)
            .chain(context.row_args.iter().cloned())
            .collect();
        if self.row_args.iter().all(Option::is_none) {
            self.row_args.clear();
        }
        self
    }
}

pub type Done<T> = Result<T, Box<Thrown>>;

fn thrown(raised: Raised) -> Box<Thrown> {
    Thrown::plain(raised)
}

fn from_failure(failure: Error) -> Box<Thrown> {
    thrown(Raised::from(failure))
}

fn encode_error(object: &Text<'_>, failure: EncodeError) -> Box<Thrown> {
    Box::new(Thrown {
        raised: Raised::plain("UnicodeEncodeError", &failure.to_string()),
        row_args: vec![Some(EncodeArgs {
            object: object.clone().into_owned(),
            start: failure.start,
            end: failure.end,
        })],
    })
}

/// What `json` raised, as the message Python prints (without the class name the display adds).
fn dump_error(error: Error) -> Box<Thrown> {
    let class = error.class();
    let shown = error
        .wire_message()
        .into_utf8()
        .expect("JSON encoder diagnostics are UTF-8");
    let message = shown
        .strip_prefix(&format!("{class}: "))
        .unwrap_or(&shown)
        .to_string();
    thrown(Raised::plain(class, &message))
}

fn type_error(message: String) -> Box<Thrown> {
    thrown(Raised::plain("TypeError", &message))
}

// ── paths ────────────────────────────────────────────────────────────────────────────────────────

/// The path as the operating system sees it: `os.fsencode` (a lone surrogate that is not an escaped byte is the
/// `UnicodeEncodeError` for the whole path text), an embedded NUL is the `ValueError` of the system call.
fn fs_path(path: &Text<'static>) -> Done<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    let bytes = path
        .to_os_bytes()
        .map(std::borrow::Cow::into_owned)
        .map_err(|failure| encode_error(path, failure))?;
    if bytes.contains(&0) {
        return Err(from_failure(Error::new(
            ErrorKind::Value,
            "embedded null byte",
        )));
    }
    Ok(PathBuf::from(std::ffi::OsStr::from_bytes(&bytes)))
}

/// `os.mkdir(name, 0o777)` as `os.makedirs(..., exist_ok=True)` treats it: an existing directory is fine, any other `OSError` is raised.
fn mkdir(name: &Text<'static>) -> Done<()> {
    let native = fs_path(name)?;
    match std::fs::DirBuilder::new().mode(0o777).create(&native) {
        Ok(()) => Ok(()),
        Err(error) => {
            if is_dir(name) {
                Ok(())
            } else {
                Err(from_failure(os_failure(&error, Some(name))))
            }
        }
    }
}

/// `os.makedirs(name, exist_ok=True)` (default mode, the process umask): the missing parents first, as the original does.
fn makedirs_text(name: &Text<'static>) -> Done<()> {
    let (mut head, mut tail) = split_path(name);
    if tail.is_empty() {
        (head, tail) = split_path(&head);
    }
    if !head.is_empty() && !tail.is_empty() && !exists(&head) {
        match makedirs_text(&head) {
            Ok(()) => {}
            Err(failure) if failure.raised.kind() == Some(ErrorKind::FileExists) => {}
            Err(failure) => return Err(failure),
        }
        if tail.as_str().eq(&Some(".")) {
            return Ok(());
        }
    }
    mkdir(name)
}

/// `os.makedirs(path, exist_ok=True)` of the module's own `os` (the call the checks observe at the top level only).
fn makedirs(host: &mut dyn Host, path: &Record) -> Done<()> {
    if host.enabled() {
        let mut keywords = Members::new();
        keywords.set("exist_ok", Record::Bool(true));
        host.record(
            "makedirs",
            vec![
                ("path", path.clone()),
                ("args", Record::Array(Vec::new())),
                ("kwargs", Record::Object(keywords)),
            ],
        );
    }
    let outcome = match path {
        Record::String(path) => makedirs_text(&(path).clone().into_owned()),
        other => Err(type_error(format!(
            "expected str, bytes or os.PathLike object, not {}",
            other.type_name()
        ))),
    };
    if let Err(failure) = &outcome {
        if host.enabled() {
            host.record(
                "makedirs_error",
                vec![
                    ("type", string(failure.raised.class())),
                    ("message", Record::String(text(&failure.raised.message))),
                ],
            );
        }
    }
    outcome
}

fn directory_text(run_dir: &Record) -> Text<'static> {
    match run_dir {
        Record::String(dir) => (dir).clone().into_owned(),
        _ => unreachable!("a run directory that is not text failed in makedirs"),
    }
}

// ── text files ───────────────────────────────────────────────────────────────────────────────────

/// The operating-system end of a file: what `io.FileIO` is under a text file. The real one is [`FsRaw`]; the checks may put a
/// controlled one in its place through [`Host::raw_file`] (a production host never does).
pub trait Raw {
    /// `FileIO.write`: the number of bytes the system accepted (possibly fewer than given).
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize>;
    /// `FileIO.close`.
    fn close(&mut self) -> std::io::Result<()>;
    /// The buffer size `open()` gives the buffered writer: the file's `st_blksize` when it is above 1, else 8 KiB.
    fn buffer_size(&self) -> usize {
        8192
    }
}

/// A real file.
pub struct FsRaw {
    file: Option<std::fs::File>,
    buffer_size: usize,
    /// The checks' stand-in for the system `close` call (the one seam, absent from a production build).
    #[cfg(feature = "fixture")]
    closer: Option<Box<dyn FnOnce(std::os::fd::RawFd) -> i32>>,
}

extern "C" {
    fn close(descriptor: i32) -> i32;
}

/// The system `close(2)` of a descriptor the caller owns.
fn system_close(descriptor: std::os::fd::RawFd) -> i32 {
    // SAFETY: the descriptor was just taken out of an owned `File` by `close_owned` (`into_raw_fd`), so nothing else holds or will close
    // it, and this is the only call that closes it; `close` takes no pointer.
    unsafe { close(descriptor) }
}

/// `FileIO.close`: the file is consumed exactly once and its descriptor is released by the one `call` (never by a `Drop`, so it is not
/// closed twice); a negative result is the operating system's own error, read from `errno` right away, and is not retried (after
/// `EINTR` the descriptor may already be released, and another thread may have been given its number).
fn close_owned(
    file: std::fs::File,
    call: impl FnOnce(std::os::fd::RawFd) -> i32,
) -> std::io::Result<()> {
    use std::os::fd::IntoRawFd;
    let descriptor = file.into_raw_fd();
    if call(descriptor) < 0 {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(())
    }
}

impl FsRaw {
    pub fn new(file: std::fs::File) -> FsRaw {
        use std::os::unix::fs::MetadataExt;
        let buffer_size = match file.metadata().map(|metadata| metadata.blksize()) {
            Ok(size) if size > 1 => usize::try_from(size).unwrap_or(8192),
            _ => 8192,
        };
        FsRaw {
            file: Some(file),
            buffer_size,
            #[cfg(feature = "fixture")]
            closer: None,
        }
    }

    /// A real file whose close is made by `call` (it must release the descriptor and may return a negative result with `errno` set):
    /// for the checks only (`--features fixture`).
    #[cfg(feature = "fixture")]
    pub fn with_close_call(
        file: std::fs::File,
        call: Box<dyn FnOnce(std::os::fd::RawFd) -> i32>,
    ) -> FsRaw {
        let mut raw = FsRaw::new(file);
        raw.closer = Some(call);
        raw
    }
}

impl Raw for FsRaw {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        let file = self
            .file
            .as_mut()
            .ok_or_else(|| std::io::Error::other("write to a closed file"))?;
        loop {
            match file.write(data) {
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                other => return other,
            }
        }
    }

    /// Closing the closed is nothing; otherwise the descriptor is released whatever came before, and the system's error is returned.
    fn close(&mut self) -> std::io::Result<()> {
        let Some(file) = self.file.take() else {
            return Ok(());
        };
        #[cfg(feature = "fixture")]
        if let Some(call) = self.closer.take() {
            return close_owned(file, call);
        }
        close_owned(file, system_close)
    }

    fn buffer_size(&self) -> usize {
        self.buffer_size
    }
}

/// `TextIOWrapper._CHUNK_SIZE`.
const TEXT_CHUNK: usize = 8192;

/// `open(path, mode, encoding="utf-8")` as CPython builds it: a `TextIOWrapper` (pending bytes up to its chunk size) over a
/// `BufferedWriter` (its own buffer of `buffer_size` bytes) over the raw file. Writes follow the C implementation's thresholds
/// (observed with a controlled `io.TextIOWrapper` over `io.BufferedWriter` over a recording raw object, retained in the checks'
/// data): a text write is encoded first; a chunk of 8192 bytes or more flushes what was pending before it is added; the pending bytes
/// are handed to the buffered writer when they reach 8192; the buffered writer copies what fits, otherwise flushes its buffer and
/// writes directly whatever is larger than its buffer. Nothing is flushed by `Drop`: a file the caller does not close keeps its bytes.
pub struct TextFile {
    path: Text<'static>,
    raw: Box<dyn Raw>,
    buffer_size: usize,
    buffer: Vec<u8>,
    flushed: usize,
    pending: Vec<u8>,
}

fn io_error(error: &std::io::Error, handled: Option<&Thrown>) -> Box<Thrown> {
    let failure = thrown(Raised::from(os_failure(error, None)));
    match handled {
        Some(handled) => failure.with_context(handled),
        None => failure,
    }
}

impl TextFile {
    pub fn new(path: Text<'static>, raw: Box<dyn Raw>) -> TextFile {
        let buffer_size = raw.buffer_size();
        TextFile {
            path,
            raw,
            buffer_size,
            buffer: Vec::new(),
            flushed: 0,
            pending: Vec::new(),
        }
    }

    /// `raw.write(data)` once; a count of zero would loop for ever in CPython and is an error here.
    fn raw_write(&mut self, data: &[u8], handled: Option<&Thrown>) -> Done<usize> {
        match self.raw.write(data) {
            Ok(0) if !data.is_empty() => Err(io_error(
                &std::io::Error::from(std::io::ErrorKind::WriteZero),
                handled,
            )),
            Ok(count) => Ok(count.min(data.len())),
            Err(error) => Err(io_error(&error, handled)),
        }
    }

    /// `BufferedWriter.flush`: the buffered bytes reach the raw file; a failure keeps what was not written.
    fn buffered_flush(&mut self, handled: Option<&Thrown>) -> Done<()> {
        while self.flushed < self.buffer.len() {
            let data = self.buffer[self.flushed..].to_vec();
            let written = self.raw_write(&data, handled)?;
            self.flushed += written;
        }
        self.buffer.clear();
        self.flushed = 0;
        Ok(())
    }

    /// `BufferedWriter.write`.
    fn buffered_write(&mut self, data: &[u8], handled: Option<&Thrown>) -> Done<()> {
        let available = self
            .buffer_size
            .saturating_sub(self.buffer.len() - self.flushed);
        if data.len() <= available {
            self.buffer.extend_from_slice(data);
            return Ok(());
        }
        self.buffered_flush(handled)?;
        let mut written = 0;
        while data.len() - written > self.buffer_size {
            written += self.raw_write(&data[written..], handled)?;
        }
        if written < data.len() {
            self.buffer.extend_from_slice(&data[written..]);
        }
        Ok(())
    }

    /// `TextIOWrapper._textiowrapper_writeflush`: the pending bytes go to the buffered writer; they are gone even if that fails.
    fn write_flush(&mut self, handled: Option<&Thrown>) -> Done<()> {
        if self.pending.is_empty() {
            return Ok(());
        }
        let data = std::mem::take(&mut self.pending);
        self.buffered_write(&data, handled)
    }

    /// `fh.write(chunk)` for already encoded bytes: the text wrapper's thresholds.
    fn write_bytes(&mut self, bytes: &[u8]) -> Done<()> {
        if bytes.len() >= TEXT_CHUNK && !self.pending.is_empty() {
            self.write_flush(None)?;
        }
        self.pending.extend_from_slice(bytes);
        if self.pending.len() >= TEXT_CHUNK {
            self.write_flush(None)?;
        }
        Ok(())
    }

    fn record_failed_write(&self, host: &mut dyn Host, failure: &Thrown) {
        if host.enabled() {
            host.record(
                "file_write_error",
                vec![
                    ("path", Record::String(text(&self.path))),
                    ("type", string(failure.raised.class())),
                    ("message", Record::String(text(&failure.raised.message))),
                ],
            );
        }
    }

    /// `fh.write(chunk)` for text: the chunk is encoded first (a lone surrogate fails the whole chunk), then it is written through the
    /// buffers; any failure is a `file_write_error` of the observed file.
    pub fn write_text(&mut self, host: &mut dyn Host, chunk: &Text<'_>) -> Done<()> {
        let outcome = encode_chunk(chunk).and_then(|bytes| self.write_bytes(&bytes));
        if let Err(failure) = &outcome {
            self.record_failed_write(host, failure);
        }
        outcome
    }

    /// `fh.write(value)` for a value of any type: only text is accepted.
    pub fn write_value(&mut self, host: &mut dyn Host, value: &Record) -> Done<()> {
        match value {
            Record::String(value) => self.write_text(host, &(value).clone().into_owned()),
            other => {
                let failure = type_error(format!(
                    "write() argument must be str, not {}",
                    other.type_name()
                ));
                self.record_failed_write(host, &failure);
                Err(failure)
            }
        }
    }

    /// `fh.flush()`: the pending bytes, then the buffer, reach the raw file. The collector's file wrapper forwards `flush` untouched, so a
    /// failure here is not a `file_write_error` event.
    pub fn flush(&mut self) -> Done<()> {
        self.write_flush(None)?;
        self.buffered_flush(None)
    }

    /// `TextIOWrapper.close`: flush; then the buffered writer's close (a second flush, then the raw close); a failure of the first
    /// is the context of a failure of the second (the later error keeps no older context), and `handled` (the exception of the
    /// `with` body) is the context of every error raised while closing, the chained ones replacing it as the interpreter does.
    fn close_chain(&mut self, handled: Option<&Thrown>) -> Done<()> {
        let first = match self.write_flush(handled) {
            Ok(()) => self.buffered_flush(handled).err(),
            Err(failure) => Some(failure),
        };
        let second_flush = self.buffered_flush(handled).err();
        let raw_close = self
            .raw
            .close()
            .map_err(|error| io_error(&error, handled))
            .err();
        let buffered = match (second_flush, raw_close) {
            (None, None) => None,
            (Some(flush), None) => Some(flush),
            (None, Some(close)) => Some(close),
            (Some(flush), Some(close)) => Some(close.with_context(&flush)),
        };
        match (first, buffered) {
            (None, None) => Ok(()),
            (Some(first), None) => Err(first),
            (None, Some(buffered)) => Err(buffered),
            (Some(first), Some(buffered)) => Err(buffered.with_context(&first)),
        }
    }

    /// The end of the `with` block: closes the file and reports it as the observed `file_close` / `file_close_error`.
    fn close(mut self, host: &mut dyn Host, handled: Option<&Thrown>) -> Done<()> {
        let outcome = self.close_chain(handled);
        if host.enabled() {
            match &outcome {
                Ok(()) => host.record(
                    "file_close",
                    vec![("path", Record::String(text(&self.path)))],
                ),
                Err(failure) => host.record(
                    "file_close_error",
                    vec![
                        ("path", Record::String(text(&self.path))),
                        ("type", string(failure.raised.class())),
                        ("message", Record::String(text(&failure.raised.message))),
                    ],
                ),
            }
        }
        outcome
    }
}

fn open_text(host: &mut dyn Host, path: &Text<'static>, append: bool) -> Done<TextFile> {
    if host.enabled() {
        let mut keywords = Members::new();
        keywords.set("encoding", string("utf-8"));
        host.record(
            "file_open",
            vec![
                ("path", Record::String(text(path))),
                (
                    "args",
                    Record::Array(vec![string(if append { "a" } else { "w" })]),
                ),
                ("kwargs", Record::Object(keywords)),
            ],
        );
    }
    let opened = fs_path(path).and_then(|native| {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).mode(0o666);
        if append {
            options.append(true);
        } else {
            options.truncate(true);
        }
        options
            .open(&native)
            .map_err(|error| from_failure(os_failure(&error, Some(path))))
    });
    match opened {
        Ok(file) => {
            let raw = host.raw_file(path, file);
            Ok(TextFile::new(path.clone(), raw))
        }
        Err(failure) => {
            if host.enabled() {
                host.record(
                    "file_open_error",
                    vec![
                        ("path", Record::String(text(path))),
                        ("type", string(failure.raised.class())),
                        ("message", Record::String(text(&failure.raised.message))),
                    ],
                );
            }
            Err(failure)
        }
    }
}

/// `text.encode("utf-8")` as `TextIOWrapper.write` does it: a lone surrogate is a `UnicodeEncodeError` (the whole chunk is the object,
/// the first run of surrogates the positions), and nothing of the chunk is accepted.
fn encode_chunk(chunk: &Text<'_>) -> Done<Vec<u8>> {
    let points = chunk.code_points().collect::<Vec<_>>();
    let surrogate = |point: u32| (0xD800..=0xDFFF).contains(&point);
    if let Some(start) = points.iter().position(|&point| surrogate(point)) {
        let end = start
            + points[start..]
                .iter()
                .take_while(|&&point| surrogate(point))
                .count();
        return Err(encode_error(
            chunk,
            EncodeError {
                start,
                end,
                first: points[start],
            },
        ));
    }
    Ok(chunk
        .as_str()
        .map(str::to_owned)
        .expect("no surrogate")
        .into_bytes())
}

/// `with open(path, mode, encoding="utf-8") as fh: body(fh)`: the file is closed whether or not the body raised. A body that raised and
/// a close that fails both end the block with the close failure, the body's exception as its context (as `__exit__` raising inside the
/// handler does); a close failure alone has no context; the body's exception alone is the body's.
fn with_text<T>(
    host: &mut dyn Host,
    path: &Text<'static>,
    append: bool,
    body: impl FnOnce(&mut dyn Host, &mut TextFile) -> Done<T>,
) -> Done<T> {
    let file = open_text(host, path, append)?;
    run_in_block(host, file, body)
}

/// The block of a `with` over an open file: `body`, then the close, with the exceptions combined as described at [`with_text`].
pub fn run_in_block<T>(
    host: &mut dyn Host,
    mut file: TextFile,
    body: impl FnOnce(&mut dyn Host, &mut TextFile) -> Done<T>,
) -> Done<T> {
    let outcome = body(host, &mut file);
    let handled = outcome.as_ref().err().map(|failure| &**failure);
    let closed = file.close(host, handled);
    match (outcome, closed) {
        (Ok(value), Ok(())) => Ok(value),
        (Ok(_), Err(failure)) | (Err(_), Err(failure)) => Err(failure),
        (Err(failure), Ok(())) => Err(failure),
    }
}

/// `json.dump(value, fh, ensure_ascii=False, indent=2)`: the encoder's chunks go to the file one by one.
fn dump_json(host: &mut dyn Host, file: &mut TextFile, value: &Record) -> Done<()> {
    operation_record::write_json_chunks(value, 2, |chunk| file.write_text(host, chunk), dump_error)
}

// ── the five functions ───────────────────────────────────────────────────────────────────────────

/// `os.path.join(repo_root, "docs", "simlog", run_id)`: a `repo_root` that is not a path fails first (`os.fspath`), then the first
/// component that is not (`join() argument must be ...`, raised `from None`).
fn join_run(repo_root: &Record, run_id: &Record) -> Done<Text<'static>> {
    let Record::String(root) = repo_root else {
        return Err(type_error(format!(
            "expected str, bytes or os.PathLike object, not {}",
            repo_root.type_name()
        )));
    };
    let id = match run_id {
        Record::String(text) => text,
        other => {
            let mut failure = Raised::plain(
                "TypeError",
                &format!(
                    "join() argument must be str, bytes, or os.PathLike object, not '{}'",
                    other.type_name()
                ),
            );
            failure.suppress_context = true;
            return Err(thrown(failure));
        }
    };
    Ok(run_path(
        &(root).clone().into_owned(),
        &(id).clone().into_owned(),
    ))
}

fn run_path(root: &Text<'static>, id: &Text<'static>) -> Text<'static> {
    let docs = join(root, &Text::from("docs"));
    let simlog = join(&docs, &Text::from("simlog"));
    join(&simlog, id)
}

pub fn new_run_dir(host: &mut dyn Host, repo_root: &Record, run_id: &Record) -> Done<Record> {
    let run_dir = Record::String(text(&join_run(repo_root, run_id)?));
    makedirs(host, &run_dir)?;
    Ok(run_dir)
}

/// `"trial%02d" % int(trial_number)`.
pub fn trial_prefix(trial_number: &Record) -> Done<Text<'static>> {
    let number = int_of(trial_number).map_err(from_failure)?;
    let digits = number.to_string();
    let magnitude = digits.trim_start_matches('-');
    if magnitude.len() > 4300 {
        return Err(thrown(Raised::plain(
            "ValueError",
            "Exceeds the limit (4300 digits) for integer string conversion; use sys.set_int_max_str_digits() to increase the limit",
        )));
    }
    let shown = if digits.starts_with('-') || magnitude.len() >= 2 {
        digits
    } else {
        format!("0{magnitude}")
    };
    Ok(Text::from(format!("trial{shown}")))
}

/// Request fields retained until each trial file is opened and written.
pub struct TrialArguments<'a> {
    pub run_dir: &'a Record,
    pub trial_number: &'a Record,
    pub log_text: &'a Record,
    pub profile: &'a Record,
    pub candidate: &'a Record,
    pub smoke: &'a Record,
}

/// Writes the candidate as YAML when enabled, and JSON otherwise.
pub fn write_trial(
    host: &mut dyn Host,
    yaml_enabled: bool,
    arguments: TrialArguments<'_>,
) -> Done<Record> {
    let TrialArguments {
        run_dir,
        trial_number,
        log_text,
        profile,
        candidate,
        smoke,
    } = arguments;
    makedirs(host, run_dir)?;
    let prefix = trial_prefix(trial_number)?;
    write_trial_files(
        host,
        &directory_text(run_dir),
        &prefix,
        |host, file| {
            if matches!(log_text, Record::Null) {
                file.write_text(host, &Text::default())
            } else {
                file.write_value(host, log_text)
            }
        },
        |host, file| dump_json(host, file, profile),
        |host, file| {
            if yaml_enabled {
                dump_candidate_yaml(host, file, ModelValue::Wire(candidate))
            } else {
                dump_json(host, file, candidate)
            }
        },
        |host, file| dump_json(host, file, smoke),
    )
    .map(|()| Record::String(text(&prefix)))
}

fn dump_candidate_yaml(
    host: &mut dyn Host,
    file: &mut TextFile,
    candidate: ModelValue<'_>,
) -> Done<()> {
    let native;
    let value = match candidate {
        ModelValue::Native(value) => value,
        other => {
            native = operation_record::project(&other.to_record()).map_err(|error| {
                thrown(Raised::new(
                    "RepresenterError",
                    "yaml.representer",
                    Text::from(error.to_string()),
                ))
            })?;
            &native
        }
    };
    file.write_text(host, &Text::from(yaml::to_block_text(value).to_string()))
}

fn write_trial_files(
    host: &mut dyn Host,
    run_dir: &Text<'static>,
    prefix: &Text<'static>,
    write_log: impl FnOnce(&mut dyn Host, &mut TextFile) -> Done<()>,
    write_profile: impl FnOnce(&mut dyn Host, &mut TextFile) -> Done<()>,
    write_candidate: impl FnOnce(&mut dyn Host, &mut TextFile) -> Done<()>,
    write_smoke: impl FnOnce(&mut dyn Host, &mut TextFile) -> Done<()>,
) -> Done<()> {
    let named = |suffix: &str| {
        let mut name = prefix.clone();
        name.push_str(suffix);
        join(run_dir, &name)
    };

    let log_path = named("_vllm.log");
    with_text(host, &log_path, false, write_log)?;

    let profile_path = named("_profile.json");
    with_text(host, &profile_path, false, write_profile)?;

    let candidate_path = named("_candidate.yaml");
    with_text(host, &candidate_path, false, write_candidate)?;

    let smoke_path = named("_smoke.json");
    with_text(host, &smoke_path, false, write_smoke)
}

pub fn append_correction(host: &mut dyn Host, run_dir: &Record, record: &Record) -> Done<Record> {
    makedirs(host, run_dir)?;
    append_correction_at(host, &directory_text(run_dir), record)
        .map(|value| Record::String(text(&value)))
}

fn append_correction_at(
    host: &mut dyn Host,
    run_dir: &Text<'static>,
    record: &Record,
) -> Done<Text<'static>> {
    let path = join(run_dir, &Text::from("correction_history.jsonl"));
    let mut line = operation_record::render(record, false, Layout::Compact).map_err(dump_error)?;
    with_text(host, &path, true, |host, file| {
        line.push_str("\n");
        file.write_text(host, &line)
    })?;
    Ok(path)
}

pub fn write_summary(host: &mut dyn Host, run_dir: &Record, summary: &Record) -> Done<Record> {
    makedirs(host, run_dir)?;
    write_summary_at(host, &directory_text(run_dir), summary)
        .map(|value| Record::String(text(&value)))
}

fn write_summary_at(
    host: &mut dyn Host,
    run_dir: &Text<'static>,
    summary: &Record,
) -> Done<Text<'static>> {
    let path = join(run_dir, &Text::from("run_summary.json"));
    with_text(host, &path, false, |host, file| {
        dump_json(host, file, summary)
    })?;
    Ok(path)
}

pub(crate) struct TrialLog<'a> {
    pub number: i64,
    pub engine_log: &'a str,
    pub profile: ModelValue<'a>,
    pub candidate: ModelValue<'a>,
    pub smoke: ModelValue<'a>,
}

pub(crate) struct RunLog {
    directory: Text<'static>,
}

impl RunLog {
    pub(crate) fn create(root: &Text<'static>, run_id: &Text<'static>) -> Done<Self> {
        let directory = run_path(root, run_id);
        makedirs_text(&directory)?;
        Ok(Self { directory })
    }

    pub(crate) fn path(&self) -> &Text<'static> {
        &self.directory
    }

    pub(crate) fn write_trial(&self, trial: TrialLog<'_>) -> Done<()> {
        let TrialLog {
            number: trial_number,
            engine_log: log_text,
            profile,
            candidate,
            smoke,
        } = trial;
        makedirs_text(&self.directory)?;
        let prefix = Text::from(format!("trial{trial_number:02}"));
        write_trial_files(
            &mut Plain,
            &self.directory,
            &prefix,
            |host, file| file.write_text(host, &Text::from(log_text.to_string())),
            |host, file| dump_json(host, file, &profile.to_record()),
            |host, file| dump_candidate_yaml(host, file, candidate),
            |host, file| dump_json(host, file, &smoke.to_record()),
        )
    }

    pub(crate) fn append_correction(&self, record: &Value) -> Done<()> {
        makedirs_text(&self.directory)?;
        append_correction_at(&mut Plain, &self.directory, &Record::from(record.clone())).map(|_| ())
    }

    pub(crate) fn write_summary(&self, summary: &Record) -> Done<()> {
        makedirs_text(&self.directory)?;
        // Keep the Python float spelling and the existing streamed write boundaries.
        write_summary_at(&mut Plain, &self.directory, summary).map(|_| ())
    }

    /// Writes the refusal report with the gate's exact integer measurements.
    pub(crate) fn write_ram_gate_summary(
        &self,
        fields: impl IntoIterator<Item = (&'static str, Record)>,
        gate: crate::memory::GateReport<Option<num_bigint::BigInt>>,
        history: &[Value],
    ) -> Done<()> {
        let mut summary = Members::new();
        for (name, value) in fields {
            summary.set(name, value);
        }
        summary.set("ram_gate", Record::Object(gate.into_wire_integers()));
        summary.set(
            "correction_history",
            Record::Array(history.iter().cloned().map(Record::from).collect()),
        );
        makedirs_text(&self.directory)?;
        write_summary_at(&mut Plain, &self.directory, &Record::Object(summary)).map(|_| ())
    }
}

// ── binding ──────────────────────────────────────────────────────────────────────────────────────

/// The functions of the module the service and the checks reach.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Function {
    NewRunDir,
    TrialPrefix,
    WriteTrial,
    AppendCorrection,
    WriteSummary,
}

const NEW_RUN_DIR: &[Param] = &[required("repo_root"), required("run_id")];
const TRIAL_PREFIX: &[Param] = &[required("trial_number")];
const WRITE_TRIAL: &[Param] = &[
    required("run_dir"),
    required("trial_number"),
    required("vllm_log_text"),
    required("profile_dict"),
    required("candidate_dict"),
    required("smoke_dict"),
];
const APPEND_CORRECTION: &[Param] = &[required("run_dir"), required("record_dict")];
const WRITE_SUMMARY: &[Param] = &[required("run_dir"), required("summary_dict")];

impl Function {
    /// Resolves the name of a function of the module (`new_run_dir`, `_trial_prefix`, ...).
    pub fn named(name: &str) -> Option<Function> {
        Some(match name {
            "new_run_dir" => Function::NewRunDir,
            "_trial_prefix" => Function::TrialPrefix,
            "write_trial" => Function::WriteTrial,
            "append_correction" => Function::AppendCorrection,
            "write_summary" => Function::WriteSummary,
            _ => return None,
        })
    }

    fn signature(self) -> Signature {
        match self {
            Function::NewRunDir => Signature {
                name: "new_run_dir",
                params: NEW_RUN_DIR,
                rest: false,
            },
            Function::TrialPrefix => Signature {
                name: "_trial_prefix",
                params: TRIAL_PREFIX,
                rest: false,
            },
            Function::WriteTrial => Signature {
                name: "write_trial",
                params: WRITE_TRIAL,
                rest: false,
            },
            Function::AppendCorrection => Signature {
                name: "append_correction",
                params: APPEND_CORRECTION,
                rest: false,
            },
            Function::WriteSummary => Signature {
                name: "write_summary",
                params: WRITE_SUMMARY,
                rest: false,
            },
        }
    }
}

/// Binds the arguments as Python does and runs the function; `yaml_enabled` is the module's `_yaml` (only `write_trial` reads it).
pub fn call(
    function: Function,
    host: &mut dyn Host,
    yaml_enabled: bool,
    args: &[Record],
    kwargs: &Members,
) -> Done<Record> {
    let signature = function.signature();
    let bound = bind(&signature, args, kwargs).map_err(from_failure)?;
    match function {
        Function::NewRunDir => new_run_dir(host, &bound[0], &bound[1]),
        Function::TrialPrefix => {
            trial_prefix(&bound[0]).map(|prefix| Record::String(text(&prefix)))
        }
        Function::WriteTrial => write_trial(
            host,
            yaml_enabled,
            TrialArguments {
                run_dir: &bound[0],
                trial_number: &bound[1],
                log_text: &bound[2],
                profile: &bound[3],
                candidate: &bound[4],
                smoke: &bound[5],
            },
        ),
        Function::AppendCorrection => append_correction(host, &bound[0], &bound[1]),
        Function::WriteSummary => write_summary(host, &bound[0], &bound[1]),
    }
}

/// `yaml_version` of the profile: the module's `_yaml.__version__`, or `None` for `_yaml = None`.
pub fn yaml_version(yaml_enabled: bool) -> Record {
    if yaml_enabled {
        string(YAML_VERSION)
    } else {
        Record::Null
    }
}

/// The module global as a value: `{"yaml_enabled", "yaml_version"}`.
pub fn profile_value(yaml_enabled: bool) -> Record {
    let mut profile = Members::new();
    profile.set("yaml_enabled", Record::Bool(yaml_enabled));
    profile.set("yaml_version", yaml_version(yaml_enabled));
    Record::Object(profile)
}
