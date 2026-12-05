//! The classifier dependency of the escalation owner: the canonical classifier asset reached the way the original's
//! `_load_classifier()` reaches it, from Rust, with no Python.
//!
//! The production programs locate the Rust classifier owner's launcher `classify_cell_api.sh` two skills over and refuse when it is
//! not a readable file (no `.py` is required — [`owner_path`]). The reference fixture keeps the original's layout
//! ([`Bridge::original_layout`]): the original finds `classify_cell_native.py` there, refuses (`SystemExit`) when it is
//! not a file, and imports it; importing runs the module's last statement, one call of its launcher `classify_cell_api.sh constants`
//! (the existing Rust classifier owner), whose JSON becomes the module's globals (`KILL_EVENT_KINDS` among them). This bridge locates
//! the same asset from the installed layout, checks it is a file and readable at the same point, and makes the same launcher call.
//! `_utc` and `kill_events_in_window` are the module's two thin wrappers of one launcher call each (`evaluate-jsonl`); they are
//! reproduced as such. The classifier owner stays the existing one: no vocabulary, time or kill algorithm is here, and the asset's
//! Python is never run (only the fixed, approved launcher protocol is). The launcher's own environment choices
//! (`CLASSIFY_CELL_API_BIN` and the others) are inherited from the process, as they are in the original.

use agent_runtime_support::json::wire::Text;
use crate::escalation::{Dependency, Loaded, Raised, CLASSIFIER_MODULE};
use crate::feedback::normpath;
use crate::model_dyn::json_int;
use crate::model_files::{
    is_file, join, model_json_from_text, open_binary, os_failure, splitlines,
    ModelJson, ModelObject,
};
use agent_runtime_support::json::python_default;
use crate::model_files::decode_file_text;
use agent_runtime_support::text::{is_space_point as is_python_space};
use agent_runtime_support::json::wire::Record;
use crate::operation_record::{self, integer, string, Members, ObjectFields};
use crate::operation_record::text;
use agent_runtime_support::serde_json::json;
use num_bigint::BigInt;
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::process::{Command, Stdio};

const ASSET_NAME: &str = "classify_cell_native.py";
const LAUNCHER_NAME: &str = "classify_cell_api.sh";
/// The request id the original's transport uses, and the encoding it demands back.
const REQUEST_ID: &str = "python-consumer";
const ENCODING: &str = "json-values-v1";

/// Exception classes a classifier record may name besides `ClassifyError` (the builtin ones the original's `_raise` can build).
const BUILTIN_ERRORS: [&str; 22] = [
    "Exception",
    "ArithmeticError",
    "AssertionError",
    "AttributeError",
    "ImportError",
    "IndexError",
    "KeyError",
    "LookupError",
    "NotImplementedError",
    "OSError",
    "FileNotFoundError",
    "PermissionError",
    "IsADirectoryError",
    "NotADirectoryError",
    "OverflowError",
    "RecursionError",
    "RuntimeError",
    "SystemExit",
    "TypeError",
    "UnicodeDecodeError",
    "ValueError",
    "ZeroDivisionError",
];

/// Where the original's asset is, from the root of the skill this program belongs to (`<skills>/adversarial-benchmark/scripts/...`):
/// `classify_cell_native.py`, the file the saved reference cases vary (absent, a directory, unreadable). Only the reference fixture
/// ([`Bridge::original_layout`]) reads it; the production programs locate the Rust owner's launcher instead ([`owner_path`]).
pub fn asset_path(skill_root: &Text<'static>) -> Text<'static> {
    let relative = format!("../adversarial-benchmark/scripts/{ASSET_NAME}");
    normpath(&join(skill_root, &Text::from(relative.to_string())))
}

/// The canonical classifier of a production run: the Rust classifier owner's launcher `classify_cell_api.sh`, the program every
/// call goes through (intentional change, plan_26111615: the original located the `.py` adapter beside it only to reach this
/// launcher, so a checkout without harness `.py` would have refused although its owner is present). Its absence or an unreadable
/// file is the same refusal the original gave for the adapter, naming this path.
pub fn owner_path(skill_root: &Text<'static>) -> Text<'static> {
    let relative = format!("../adversarial-benchmark/scripts/{LAUNCHER_NAME}");
    normpath(&join(skill_root, &Text::from(relative.to_string())))
}

/// The launcher that belongs to an asset: its neighbour, with symbolic links resolved as `Path.resolve()` resolves them.
fn launcher_of(asset: &Text<'static>) -> Text<'static> {
    let bytes = asset
        .to_os_bytes()
        .map(std::borrow::Cow::into_owned)
        .unwrap_or_default();
    let path = std::path::Path::new(std::ffi::OsStr::from_bytes(&bytes));
    let resolved = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let neighbour = resolved.with_file_name(LAUNCHER_NAME);
    Text::from_os_bytes(neighbour.as_os_str().as_bytes()).into_owned()
}

/// The outcome of one launcher run, as `subprocess.run(..., capture_output=True, text=True)` returns it.
struct Finished {
    code: i64,
    stdout: Text<'static>,
    stderr: Text<'static>,
}

enum Evaluation<'a> {
    Utc {
        value: &'a Text<'static>,
        field: &'a str,
    },
    KillWindow {
        lines: &'a [Text<'static>],
        started: &'a Record,
        ended: &'a Record,
        tolerance_s: &'a BigInt,
    },
}

impl Evaluation<'_> {
    fn operation(&self) -> &'static str {
        match self {
            Self::Utc { .. } => "_utc",
            Self::KillWindow { .. } => "kill_events_in_window",
        }
    }

    fn payload(&self) -> Result<String, Raised> {
        let arguments = match self {
            Self::Utc { value, field } => json!({
                "value": ascii_string(value),
                "field": ascii_string(&Text::from(field.to_string())),
            }),
            Self::KillWindow {
                lines,
                started,
                ended,
                tolerance_s,
            } => {
                // The UTC calls supply these values. An external launcher may
                // return arbitrary JSON here, including Python-only values.
                let started = encode_argument(started)?;
                let ended = encode_argument(ended)?;
                let tolerance = match json_int(tolerance_s) {
                    Ok(number) => number.to_string(),
                    Err(_) => encode_argument(&integer(tolerance_s))?,
                };
                json!({
                    "event_lines": ascii_strings(lines),
                    "started": started,
                    "ended": ended,
                    "tolerance_s": tolerance,
                })
            }
        };
        // The argument documents are already ASCII, so the outer record only
        // needs the original separators and normal JSON string escaping.
        let request = json!({
            "id": REQUEST_ID,
            "operation": self.operation(),
            "arguments_json": arguments,
            "result_json": true,
        });
        Ok(python_default(&request) + "\n")
    }
}

fn ascii_string(text: &Text<'static>) -> String {
    let mut encoded = Text::default();
    encoded.push_json_string(text, true);
    encoded
        .as_str()
        .map(str::to_owned)
        .expect("ensure_ascii output is ASCII")
}

fn ascii_strings(lines: &[Text<'static>]) -> String {
    let mut encoded = Text::from("[");
    for (index, line) in lines.iter().enumerate() {
        if index != 0 {
            encoded.push_str(", ");
        }
        encoded.push_json_string(line, true);
    }
    encoded.push_str("]");
    encoded
        .as_str()
        .map(str::to_owned)
        .expect("ensure_ascii output is ASCII")
}

fn encode_argument(value: &Record) -> Result<String, Raised> {
    operation_record::render_line(value).map_err(Raised::from)
}

enum ClassifierRequest<'a> {
    Constants,
    Evaluate { operation: &'a str, line: &'a str },
}

impl ClassifierRequest<'_> {
    fn command(&self) -> &'static str {
        match self {
            Self::Constants => "constants",
            Self::Evaluate { .. } => "evaluate-jsonl",
        }
    }

    fn operation(&self) -> &str {
        match self {
            Self::Constants => self.command(),
            Self::Evaluate { operation, .. } => operation,
        }
    }

    fn input(&self) -> Option<&str> {
        match self {
            Self::Constants => None,
            Self::Evaluate { line, .. } => Some(line),
        }
    }
}

/// The canonical classifier, reached through its launcher.
pub struct Bridge {
    asset: Text<'static>,
    recording: bool,
    trace: Vec<Record>,
    rpc: Vec<Record>,
    runs: u64,
    succeeded: u64,
    stderr: Vec<Text<'static>>,
}

fn event(name: &str, fields: Vec<(&str, Record)>) -> Record {
    let mut row = Members::new();
    row.set("event", string(name));
    for (key, value) in fields {
        row.set(key, value);
    }
    Record::Object(row)
}

impl Bridge {
    /// The bridge of the installed layout of the program whose skill root is `skill_root`: the Rust owner's launcher
    /// ([`owner_path`]); no `.py` is required.
    pub fn installed(skill_root: &std::path::Path) -> Bridge {
        Bridge::for_asset(owner_path(&crate::model_files::path_text(skill_root)))
    }

    /// The bridge of the original's layout (`classify_cell_native.py` beside the launcher, [`asset_path`]): only the reference
    /// fixture uses it, over trees built from the committed reference bundle, so the saved cases that vary that file keep
    /// their meaning. Production programs use [`Bridge::installed`].
    pub fn original_layout(skill_root: &Text<'static>) -> Bridge {
        Bridge {
            asset: asset_path(skill_root),
            recording: false,
            trace: Vec::new(),
            rpc: Vec::new(),
            runs: 0,
            succeeded: 0,
            stderr: Vec::new(),
        }
    }

    /// The bridge of an explicitly named asset (a validation input of a check or a benchmark row; the programs use [`Bridge::installed`]).
    pub fn for_asset(asset: Text<'static>) -> Bridge {
        Bridge {
            asset,
            recording: false,
            trace: Vec::new(),
            rpc: Vec::new(),
            runs: 0,
            succeeded: 0,
            stderr: Vec::new(),
        }
    }

    /// Keep the ordered trace and every launcher run (the control record of a check; a production run records nothing).
    pub fn recording(mut self) -> Bridge {
        self.recording = true;
        self
    }

    pub fn asset(&self) -> &Text<'static> {
        &self.asset
    }

    pub fn trace(&self) -> &[Record] {
        &self.trace
    }

    pub fn rpc(&self) -> &[Record] {
        &self.rpc
    }

    /// How many launcher runs were attempted and how many of them succeeded (exit 0, nothing on standard error): counters only,
    /// kept in every run and never growing a trace.
    pub fn counters(&self) -> (u64, u64) {
        (self.runs, self.succeeded)
    }

    /// Records a trace event of the caller (an event file open, ...), when recording.
    pub fn note(&mut self, name: &str, fields: Vec<(&str, Record)>) {
        if self.recording {
            self.trace.push(event(name, fields));
        }
    }

    /// `bash <launcher> <command>`, with a request line on stdin for evaluate-jsonl.
    fn run(
        &mut self,
        launcher: &Text<'static>,
        request: ClassifierRequest<'_>,
    ) -> Result<Finished, Raised> {
        let operation = request.operation();
        let subcommand = request.command();
        let payload = request.input();
        let index = usize::try_from(self.runs).unwrap_or(usize::MAX);
        self.runs += 1;
        self.note(
            "rpc",
            vec![
                ("index", integer(index)),
                ("operation", string(operation)),
            ],
        );
        let launcher_bytes = launcher
            .to_os_bytes()
            .map(std::borrow::Cow::into_owned)
            .unwrap_or_default();
        let mut command = Command::new("bash");
        command
            .arg(std::ffi::OsStr::from_bytes(&launcher_bytes))
            .arg(subcommand)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command.stdin(if payload.is_some() {
            Stdio::piped()
        } else {
            Stdio::inherit()
        });
        let mut child = command
            .spawn()
            .map_err(|error| Raised::from(os_failure(&error, Some(&Text::from("bash")))))?;
        let feeder = payload.map(|text| {
            let mut input = child.stdin.take().expect("a piped standard input");
            let bytes = text.as_bytes().to_vec();
            std::thread::spawn(move || {
                let _ = input.write_all(&bytes);
            })
        });
        let output = child
            .wait_with_output()
            .map_err(|error| Raised::from(os_failure(&error, None)))?;
        if let Some(thread) = feeder {
            let _ = thread.join();
        }
        let decode = |bytes: &[u8]| {
            decode_file_text(bytes)
                .map(Into::into)
                .map_err(Raised::from)
        };
        let code = {
            use std::os::unix::process::ExitStatusExt;
            match (output.status.code(), output.status.signal()) {
                (Some(code), _) => i64::from(code),
                (None, Some(signal)) => -i64::from(signal),
                (None, None) => -1,
            }
        };
        let (stdout, stderr) = (decode(&output.stdout)?, decode(&output.stderr)?);
        if self.recording {
            let argv_row = vec![
                string("bash"),
                Record::String(text(launcher)),
                string(subcommand),
            ];
            let mut row = Members::new();
            row.set("index", integer(index));
            row.set("argv", Record::Array(argv_row));
            row.set("operation", string(operation));
            row.set("input", payload.map_or(Record::Null, string));
            row.set("exit_code", integer(code));
            row.set("stdout", Record::String(text(&stdout)));
            row.set("stderr", Record::String(text(&stderr)));
            self.rpc.push(Record::Object(row));
            self.trace.push(event(
                "rpc_return",
                vec![
                    ("index", integer(index)),
                    ("exit_code", integer(code)),
                ],
            ));
        }
        if code == 0 && stderr.is_empty() {
            self.succeeded += 1;
        }
        Ok(Finished {
            code,
            stdout,
            stderr,
        })
    }

    /// `_run(argv, payload)` of the module: a failed or noisy run is `RuntimeError`.
    fn transport(
        &mut self,
        launcher: &Text<'static>,
        request: ClassifierRequest<'_>,
    ) -> Result<Text<'static>, Raised> {
        let finished = self.run(launcher, request)?;
        if finished.code != 0 || !finished.stderr.is_empty() {
            let mut message = Text::from(format!(
                "classifier native transport failed ({}): ",
                finished.code
            ));
            let shown = finished.stderr.code_points().collect::<Vec<_>>();
            let end = shown
                .iter()
                .rposition(|&point| !is_python_space(point))
                .map_or(0, |at| at + 1);
            message.push_text(&Text::from_code_points(shown[..end].to_vec()));
            return Err(Raised::plain("RuntimeError", "").with_message(message));
        }
        Ok(finished.stdout)
    }

    fn evaluate(&mut self, evaluation: Evaluation<'_>) -> Result<ModelJson, Raised> {
        let payload = evaluation.payload()?;
        let launcher = launcher_of(&self.asset);
        let stdout = self.transport(
            &launcher,
            ClassifierRequest::Evaluate {
                operation: evaluation.operation(),
                line: &payload,
            },
        )?;
        let lines = splitlines(&stdout);
        if lines.len() != 1 {
            return Err(Raised::plain(
                "RuntimeError",
                "classifier native transport did not return one record",
            ));
        }
        let record = model_json_from_text(&lines[0]).map_err(Raised::from)?;
        let record = record.value().mapping("get").map_err(Raised::from)?;
        let is_text = |key, want| {
            record
                .field(key)
                .text()
                .is_some_and(|text| text.as_str().eq(&Some(want)))
        };
        if !is_text("id", REQUEST_ID) || !is_text("encoding", ENCODING) {
            return Err(Raised::plain(
                "RuntimeError",
                "classifier native binary lacks the required JSON transport; rebuild it",
            ));
        }
        if let Some(text) = record.field("stderr").text() {
            let text = text.to_wire_text();
            if !text.is_empty() {
                self.stderr.push(text);
            }
        }
        if is_text("kind", "value") {
            let text = record
                .field("value_json")
                .text()
                .ok_or_else(|| Raised::plain("KeyError", "'value_json'"))?;
            return model_json_from_text(&text.to_wire_text()).map_err(Raised::from);
        }
        if is_text("kind", "exception") {
            return Err(reported(record));
        }
        Err(Raised::plain(
            "RuntimeError",
            "classifier native transport returned an unknown record kind",
        ))
    }
}

impl Raised {
    fn with_message(mut self, message: Text<'static>) -> Raised {
        self.message = message;
        self
    }
}

/// `_raise(record)`: the exception the classifier owner reported, as the module raises it.
fn reported(record: ModelObject<'_>) -> Raised {
    let text = |key| {
        record
            .field(key)
            .text()
            .map(|text| text.to_wire_text())
            .unwrap_or_default()
    };
    let (name, message) = (
        text("type").as_str().map(str::to_owned).unwrap_or_default(),
        text("message"),
    );
    if name == "ClassifyError" {
        return Raised::new("ClassifyError", CLASSIFIER_MODULE, message);
    }
    match BUILTIN_ERRORS.iter().find(|known| **known == name) {
        Some(known) => {
            if *known == "SystemExit" {
                Raised::system_exit(message)
            } else {
                Raised::new(known, "builtins", message)
            }
        }
        None => {
            let mut line = Text::from(format!("classifier native owner reported {name}: "));
            line.push_text(&message);
            Raised::new("RuntimeError", "builtins", line)
        }
    }
}

impl Dependency for Bridge {
    fn load(&mut self) -> Result<Loaded, Raised> {
        self.note(
            "classifier_load",
            vec![("path", Record::String(text(&self.asset)))],
        );
        let outcome = self.load_inner();
        match &outcome {
            Ok(_) => self.note(
                "classifier_loaded",
                vec![
                    ("name", string(CLASSIFIER_MODULE)),
                    ("file", Record::String(text(&self.asset))),
                ],
            ),
            Err(raised) => self.note(
                "classifier_load_error",
                vec![
                    ("type", string(&raised.class)),
                    ("message", Record::String(text(&raised.message))),
                ],
            ),
        }
        outcome
    }

    fn utc(&mut self, value: &Text<'static>, field: &str) -> Result<Record, Raised> {
        self.evaluate(Evaluation::Utc { value, field })
            .map(ModelJson::into_record)
    }

    fn kill_events(
        &mut self,
        lines: &[Text<'static>],
        started: &Record,
        ended: &Record,
        tolerance_s: &BigInt,
    ) -> Result<Record, Raised> {
        self.evaluate(Evaluation::KillWindow {
            lines,
            started,
            ended,
            tolerance_s,
        })
        .map(ModelJson::into_record)
    }

    fn take_stderr(&mut self) -> Vec<Text<'static>> {
        std::mem::take(&mut self.stderr)
    }

    fn record_event(&mut self, name: &str, fields: Vec<(&str, Record)>) {
        self.note(name, fields);
    }
}

impl Bridge {
    /// `_load_classifier()` without the trace.
    fn load_inner(&mut self) -> Result<Loaded, Raised> {
        if !is_file(&self.asset) {
            let mut message = Text::from("[escalation] FAIL: 사살 어휘의 정본을 찾지 못했다 — ");
            message.push_text(&self.asset);
            message.push_str(
                "\n  여기에 사본을 두지 않는다(거울 금지). adversarial-benchmark 배달을 확인하라.",
            );
            return Err(Raised::system_exit(message));
        }
        // Importing opens the source for reading: a file nobody may read is the `OSError` of that open.
        drop(open_binary(&self.asset).map_err(Raised::from)?);
        let launcher = launcher_of(&self.asset);
        let wrapped = |cause: Raised| {
            Raised::new("ImportError", "builtins", cause.message.clone()).from_cause(cause)
        };
        let stdout = match self.transport(&launcher, ClassifierRequest::Constants) {
            Ok(stdout) => stdout,
            // `except (RuntimeError, ValueError, KeyError, TypeError)`: the import fails with the cause kept.
            Err(raised)
                if matches!(raised.class.as_str(), "RuntimeError" | "UnicodeDecodeError") =>
            {
                return Err(wrapped(raised))
            }
            Err(raised) => return Err(raised),
        };
        let bindings = model_json_from_text(&stdout).map_err(|failure| wrapped(failure.into()))?;
        let bindings = bindings.value().mapping("items").map_err(Raised::from)?;
        let kinds = bindings
            .field("KILL_EVENT_KINDS")
            .array()
            .map(|items| items.map(|item| item.to_record()).collect());
        Ok(Loaded {
            kill_event_kinds: kinds,
        })
    }
}
