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

use crate::escalation::{Dependency, Loaded, Raised, CLASSIFIER_MODULE};
use crate::feedback::normpath;
use crate::model_dyn::json_int;
use crate::model_files::{
    is_file, join, load_failure, model_json_from_text, open_binary, os_failure, splitlines,
    ModelJson, ModelObject,
};
use agent_runtime_support::failure::Failure;
use agent_runtime_support::json::python_default;
use agent_runtime_support::pyjson::decode_file_text;
use agent_runtime_support::pystr::{is_python_space, PyStr};
use agent_runtime_support::pyvalue::{PyDict, PyValue};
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
pub fn asset_path(skill_root: &PyStr) -> PyStr {
    let relative = format!("../adversarial-benchmark/scripts/{ASSET_NAME}");
    normpath(&join(skill_root, &PyStr::new(&relative)))
}

/// The canonical classifier of a production run: the Rust classifier owner's launcher `classify_cell_api.sh`, the program every
/// call goes through (intentional change, plan_26111615: the original located the `.py` adapter beside it only to reach this
/// launcher, so a checkout without harness `.py` would have refused although its owner is present). Its absence or an unreadable
/// file is the same refusal the original gave for the adapter, naming this path.
pub fn owner_path(skill_root: &PyStr) -> PyStr {
    let relative = format!("../adversarial-benchmark/scripts/{LAUNCHER_NAME}");
    normpath(&join(skill_root, &PyStr::new(&relative)))
}

/// The launcher that belongs to an asset: its neighbour, with symbolic links resolved as `Path.resolve()` resolves them.
fn launcher_of(asset: &PyStr) -> PyStr {
    let bytes = asset.to_surrogateescape_bytes().unwrap_or_default();
    let path = std::path::Path::new(std::ffi::OsStr::from_bytes(&bytes));
    let resolved = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let neighbour = resolved.with_file_name(LAUNCHER_NAME);
    PyStr::from_surrogateescape(neighbour.as_os_str().as_bytes())
}

/// The outcome of one launcher run, as `subprocess.run(..., capture_output=True, text=True)` returns it.
struct Finished {
    code: i64,
    stdout: PyStr,
    stderr: PyStr,
}

enum Evaluation<'a> {
    Utc {
        value: &'a PyStr,
        field: &'a str,
    },
    KillWindow {
        lines: &'a [PyStr],
        started: &'a PyValue,
        ended: &'a PyValue,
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
                "field": ascii_string(&PyStr::new(field)),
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
                    Err(_) => encode_argument(&PyValue::Int((*tolerance_s).clone()))?,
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

fn ascii_string(text: &PyStr) -> String {
    let mut encoded = PyStr::default();
    text.write_json(&mut encoded, true);
    encoded.to_utf8().expect("ensure_ascii output is ASCII")
}

fn ascii_strings(lines: &[PyStr]) -> String {
    let mut encoded = PyStr::new("[");
    for (index, line) in lines.iter().enumerate() {
        if index != 0 {
            encoded.push_str(", ");
        }
        line.write_json(&mut encoded, true);
    }
    encoded.push_str("]");
    encoded.to_utf8().expect("ensure_ascii output is ASCII")
}

fn encode_argument(value: &PyValue) -> Result<String, Raised> {
    value
        .dumps_ascii()
        .map_err(|error| Raised::from(Failure::new(error.python_type(), &error.to_string())))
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
    asset: PyStr,
    recording: bool,
    trace: Vec<PyValue>,
    rpc: Vec<PyValue>,
    runs: u64,
    succeeded: u64,
    stderr: Vec<PyStr>,
}

fn event(name: &str, fields: Vec<(&str, PyValue)>) -> PyValue {
    let mut row = PyDict::new();
    row.set("event", PyValue::str(name));
    for (key, value) in fields {
        row.set(key, value);
    }
    PyValue::Dict(row)
}

impl Bridge {
    /// The bridge of the installed layout of the program whose skill root is `skill_root`: the Rust owner's launcher
    /// ([`owner_path`]); no `.py` is required.
    pub fn installed(skill_root: &PyStr) -> Bridge {
        Bridge::for_asset(owner_path(skill_root))
    }

    /// The bridge of the original's layout (`classify_cell_native.py` beside the launcher, [`asset_path`]): only the reference
    /// fixture uses it, over trees built from the committed reference bundle, so the saved cases that vary that file keep
    /// their meaning. Production programs use [`Bridge::installed`].
    pub fn original_layout(skill_root: &PyStr) -> Bridge {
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
    pub fn for_asset(asset: PyStr) -> Bridge {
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

    pub fn asset(&self) -> &PyStr {
        &self.asset
    }

    pub fn trace(&self) -> &[PyValue] {
        &self.trace
    }

    pub fn rpc(&self) -> &[PyValue] {
        &self.rpc
    }

    /// How many launcher runs were attempted and how many of them succeeded (exit 0, nothing on standard error): counters only,
    /// kept in every run and never growing a trace.
    pub fn counters(&self) -> (u64, u64) {
        (self.runs, self.succeeded)
    }

    /// Records a trace event of the caller (an event file open, ...), when recording.
    pub fn note(&mut self, name: &str, fields: Vec<(&str, PyValue)>) {
        if self.recording {
            self.trace.push(event(name, fields));
        }
    }

    /// `bash <launcher> <command>`, with a request line on stdin for evaluate-jsonl.
    fn run(
        &mut self,
        launcher: &PyStr,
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
                ("index", PyValue::int(index)),
                ("operation", PyValue::str(operation)),
            ],
        );
        let launcher_bytes = launcher.to_surrogateescape_bytes().unwrap_or_default();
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
            .map_err(|error| Raised::from(os_failure(&error, Some(&PyStr::new("bash")))))?;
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
            decode_file_text(bytes).map_err(|error| Raised::from(load_failure(error)))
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
                PyValue::str("bash"),
                PyValue::Str(launcher.clone()),
                PyValue::str(subcommand),
            ];
            let mut row = PyDict::new();
            row.set("index", PyValue::int(index));
            row.set("argv", PyValue::List(argv_row));
            row.set("operation", PyValue::str(operation));
            row.set("input", payload.map_or(PyValue::None, PyValue::str));
            row.set("exit_code", PyValue::int(code));
            row.set("stdout", PyValue::Str(stdout.clone()));
            row.set("stderr", PyValue::Str(stderr.clone()));
            self.rpc.push(PyValue::Dict(row));
            self.trace.push(event(
                "rpc_return",
                vec![
                    ("index", PyValue::int(index)),
                    ("exit_code", PyValue::int(code)),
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
        launcher: &PyStr,
        request: ClassifierRequest<'_>,
    ) -> Result<PyStr, Raised> {
        let finished = self.run(launcher, request)?;
        if finished.code != 0 || !finished.stderr.is_empty() {
            let mut message = PyStr::new(&format!(
                "classifier native transport failed ({}): ",
                finished.code
            ));
            let shown = finished.stderr.code_points();
            let end = shown
                .iter()
                .rposition(|&point| !is_python_space(point))
                .map_or(0, |at| at + 1);
            message.push_py(&PyStr::from_code_points(shown[..end].to_vec()));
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
                .is_some_and(|text| text.equals(want))
        };
        if !is_text("id", REQUEST_ID) || !is_text("encoding", ENCODING) {
            return Err(Raised::plain(
                "RuntimeError",
                "classifier native binary lacks the required JSON transport; rebuild it",
            ));
        }
        if let Some(text) = record.field("stderr").text() {
            let text = text.to_pystr();
            if !text.is_empty() {
                self.stderr.push(text);
            }
        }
        if is_text("kind", "value") {
            let text = record
                .field("value_json")
                .text()
                .ok_or_else(|| Raised::plain("KeyError", "'value_json'"))?;
            return model_json_from_text(&text.to_pystr()).map_err(Raised::from);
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
    fn with_message(mut self, message: PyStr) -> Raised {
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
            .map(|text| text.to_pystr())
            .unwrap_or_default()
    };
    let (name, message) = (text("type").to_utf8().unwrap_or_default(), text("message"));
    if name == "ClassifyError" {
        return Raised::new("ClassifyError", CLASSIFIER_MODULE, message);
    }
    match BUILTIN_ERRORS.iter().find(|known| **known == name) {
        Some(known) => {
            let mut raised = Raised::new(known, "builtins", message.clone());
            if *known == "SystemExit" {
                raised.code = Some(Box::new(PyValue::Str(message)));
            }
            raised
        }
        None => {
            let mut line = PyStr::new(&format!("classifier native owner reported {name}: "));
            line.push_py(&message);
            Raised::new("RuntimeError", "builtins", line)
        }
    }
}

impl Dependency for Bridge {
    fn load(&mut self) -> Result<Loaded, Raised> {
        self.note(
            "classifier_load",
            vec![("path", PyValue::Str(self.asset.clone()))],
        );
        let outcome = self.load_inner();
        match &outcome {
            Ok(_) => self.note(
                "classifier_loaded",
                vec![
                    ("name", PyValue::str(CLASSIFIER_MODULE)),
                    ("file", PyValue::Str(self.asset.clone())),
                ],
            ),
            Err(raised) => self.note(
                "classifier_load_error",
                vec![
                    ("type", PyValue::str(&raised.class)),
                    ("message", PyValue::Str(raised.message.clone())),
                ],
            ),
        }
        outcome
    }

    fn utc(&mut self, value: &PyStr, field: &str) -> Result<PyValue, Raised> {
        self.evaluate(Evaluation::Utc { value, field })
            .map(ModelJson::into_legacy)
    }

    fn kill_events(
        &mut self,
        lines: &[PyStr],
        started: &PyValue,
        ended: &PyValue,
        tolerance_s: &BigInt,
    ) -> Result<PyValue, Raised> {
        self.evaluate(Evaluation::KillWindow {
            lines,
            started,
            ended,
            tolerance_s,
        })
        .map(ModelJson::into_legacy)
    }

    fn take_stderr(&mut self) -> Vec<PyStr> {
        std::mem::take(&mut self.stderr)
    }

    fn record_event(&mut self, name: &str, fields: Vec<(&str, PyValue)>) {
        self.note(name, fields);
    }
}

impl Bridge {
    /// `_load_classifier()` without the trace.
    fn load_inner(&mut self) -> Result<Loaded, Raised> {
        if !is_file(&self.asset) {
            let mut message = PyStr::new("[escalation] FAIL: 사살 어휘의 정본을 찾지 못했다 — ");
            message.push_py(&self.asset);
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
            .map(|items| items.map(|item| item.to_legacy()).collect());
        Ok(Loaded {
            kill_event_kinds: kinds,
        })
    }
}
