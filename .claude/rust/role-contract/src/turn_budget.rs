//! `turn_budget.py` as a pure library: the budget **declaration validator** (it owns no value; the request schema owns the caps).
//!
//! The schema owns both caps, which this validator reads on each call. The declaration
//! checks the unit, timeout, turn count and source in that order. Callers render failures
//! from the constructor fields, context and source frames carried by Raised.
//!
//! **Frames.** [`Raised::frames`] lists the frames from the outermost frame this module knows (the `declare` or `schema_cap`
//! frame) down to the stdlib frame that raised; frames of the owner file carry an empty `file` and the caller fills in the owner
//! path (`__file__` of the process that is being stood for). Rows marked *observed* below were read from the saved original
//! raw (R49C07..C12, C15); the remaining stdlib lines (`json/__init__.py` 335, `json/decoder.py` 340 and 353) are the 3.12.3
//! source lines of the same functions and are *derived*, not observed (see `PORTING.md`).

use crate::pyprofile::{fs_decode, trim_space};
use crate::topology::{abspath, Frame};
use agent_runtime_support::decimal::BigInt;
use agent_runtime_support::encoding::decode_file_utf8;
use agent_runtime_support::json::wire::{self, Record, Text};
use agent_runtime_support::repr_text::exact::repr_code_points;
use std::io::Read;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

/// The segments `REQUEST_SCHEMA = os.path.join(REPO, ".claude", "schemas", "agent-control-request.schema.json")` joins.
pub const REQUEST_SCHEMA_SEGMENTS: [&str; 3] =
    [".claude", "schemas", "agent-control-request.schema.json"];
/// Directory levels between the owner file and `REPO` (`dirname`, then four `..`).
pub const REPO_LEVELS_ABOVE_OWNER: usize = 5;
/// `sys.get_int_max_str_digits()` default.
const MAX_INT_DIGITS: usize = 4300;
/// The text every refusal starts with.
pub const FAIL_PREFIX: &str = "[turn-budget] FAIL: ";
pub const UNITS: [&str; 2] = ["native_turns", "wall_time"];
pub const EXIT_SELF_TEST_FAILED: i32 = 1;
/// The names the self-test's tripwire looks for in the module namespace, in its order (the revived grade table and its
/// escalation vocabulary). This program owns the list, its order and the labels.
pub const REVIVABLE_NAMES: [&str; 7] = [
    "GRADES",
    "GRADE_ORDER",
    "MIN_TURNS",
    "ESCALATION_FACTOR", // antipattern-ok: G-A2-grade-table — the tripwire list itself (the vocabulary must be written for the check to exist)
    "MAX_ATTEMPTS_BEFORE_HITL", // antipattern-ok: G-A2-grade-table — same
    "budget",
    "escalate",
];
/// The public names of this program standing alone (it has no Python module namespace): the facts the tripwire reads when a
/// Python importer has not marshalled its own module's names.
pub const STANDALONE_GLOBALS: [&str; 7] = [
    "REPO",
    "REQUEST_SCHEMA",
    "schema_cap",
    "schema_max_turns",
    "declare",
    "_self_test",
    "main",
];

// ── the owner's own source lines that appear in a traceback ──────────────────────────────

fn owner(line: u32, function: &'static str, code: &'static str, expr: &'static str) -> Frame {
    Frame {
        file: Vec::new(),
        line,
        function,
        code,
        expr,
    }
}

fn stdlib(
    file: &str,
    line: u32,
    function: &'static str,
    code: &'static str,
    expr: &'static str,
) -> Frame {
    Frame {
        file: file.as_bytes().to_vec(),
        line,
        function,
        code,
        expr,
    }
}

const JSON_INIT: &str = "/usr/lib/python3.12/json/__init__.py";
const JSON_DECODER: &str = "/usr/lib/python3.12/json/decoder.py";

/// `schema_cap` line 39: `with open(path, encoding="utf-8") as f:` (observed).
fn frame_open() -> Frame {
    owner(
        39,
        "schema_cap",
        "with open(path, encoding=\"utf-8\") as f:",
        "open(path, encoding=\"utf-8\")",
    )
}

/// `schema_cap` line 40: `doc = json.load(f)` (observed).
fn frame_load() -> Frame {
    owner(40, "schema_cap", "doc = json.load(f)", "json.load(f)")
}

fn frame_doc_get() -> Frame {
    owner(
        41,
        "schema_cap",
        "node = (doc.get(\"properties\") or {}).get(field) or {}",
        "doc.get",
    )
}

fn frame_props_get() -> Frame {
    owner(
        41,
        "schema_cap",
        "node = (doc.get(\"properties\") or {}).get(field) or {}",
        "(doc.get(\"properties\") or {}).get",
    )
}

/// `schema_cap` line 42: `cap = node.get("maximum")` (observed).
fn frame_node_get() -> Frame {
    owner(42, "schema_cap", "cap = node.get(\"maximum\")", "node.get")
}

fn frames_json_load() -> Vec<Frame> {
    vec![
        frame_load(),
        stdlib(
            JSON_INIT,
            293,
            "load",
            "return loads(fp.read(),",
            "loads(fp.read(),",
        ),
    ]
}

/// What the stdlib frames below `json.load` are, by where the decoder raised.
enum JsonSite {
    Bom,
    ExpectingValue,
    ExtraData,
    Scanner,
}

fn frames_json(site: JsonSite) -> Vec<Frame> {
    let mut frames = frames_json_load();
    if let JsonSite::Bom = site {
        frames.push(stdlib(
            JSON_INIT,
            335,
            "loads",
            "raise JSONDecodeError(\"Unexpected UTF-8 BOM (decode using utf-8-sig)\",",
            "",
        ));
        return frames;
    }
    frames.push(stdlib(
        JSON_INIT,
        346,
        "loads",
        "return _default_decoder.decode(s)",
        "_default_decoder.decode(s)",
    ));
    if let JsonSite::ExtraData = site {
        frames.push(stdlib(
            JSON_DECODER,
            340,
            "decode",
            "raise JSONDecodeError(\"Extra data\", s, end)",
            "",
        ));
        return frames;
    }
    frames.push(stdlib(
        JSON_DECODER,
        337,
        "decode",
        "obj, end = self.raw_decode(s, idx=_w(s, 0).end())",
        "self.raw_decode(s, idx=_w(s, 0).end())",
    ));
    frames.push(match site {
        JsonSite::ExpectingValue => stdlib(
            JSON_DECODER,
            355,
            "raw_decode",
            "raise JSONDecodeError(\"Expecting value\", s, err.value) from None",
            "",
        ),
        _ => stdlib(
            JSON_DECODER,
            353,
            "raw_decode",
            "obj, end = self.scan_once(s, idx)",
            "self.scan_once(s, idx)",
        ),
    });
    frames
}

// ── what a caller sees ───────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RaisedKind {
    Exit(i32),
    Attribute,
    JsonDecode,
    Recursion,
    StopIteration,
    UnicodeDecode,
    Value,
    PermissionDenied,
    NotFound,
    NotADirectory,
    IsADirectory,
    Io,
}

impl RaisedKind {
    fn class(self) -> &'static str {
        match self {
            Self::Exit(_) => "SystemExit",
            Self::Attribute => "AttributeError",
            Self::JsonDecode => "JSONDecodeError",
            Self::Recursion => "RecursionError",
            Self::StopIteration => "StopIteration",
            Self::UnicodeDecode => "UnicodeDecodeError",
            Self::Value => "ValueError",
            Self::PermissionDenied => "PermissionError",
            Self::NotFound => "FileNotFoundError",
            Self::NotADirectory => "NotADirectoryError",
            Self::IsADirectory => "IsADirectoryError",
            Self::Io => "OSError",
        }
    }
}

/// An exception of the original: how to build the Python object, and what a traceback shows of it.
#[derive(Clone, Debug, PartialEq)]
pub struct Raised {
    kind: RaisedKind,
    /// The builtin (or `JSONDecodeError`) class name.
    pub class: &'static str,
    /// Positional constructor arguments that build the exact object (`FileNotFoundError(2, strerror, filename)`).
    pub ctor: Vec<ExceptionArgument>,
    /// Keyword constructor arguments (`AttributeError(message, name=..., obj=...)`).
    pub ctor_kwargs: Box<Vec<(&'static str, Record)>>,
    /// `str(exception)` (a `SystemExit`'s message is the text the interpreter prints).
    pub message: Text<'static>,
    /// The exception whose handler raised this one, and whether `raise ... from None` hid it.
    pub context: Option<Box<Raised>>,
    pub suppress_context: bool,
    /// Frames from the outermost known one to the raising one (owner frames have an empty `file`).
    pub frames: Vec<Frame>,
}

/// A constructor argument in a saved exception.
#[derive(Clone, Debug, PartialEq)]
pub enum ExceptionArgument {
    Json(Record),
    Bytes(Vec<u8>),
}

fn integer_arg(value: impl ToString) -> ExceptionArgument {
    ExceptionArgument::Json(record_integer(value))
}

fn string(value: &str) -> Record {
    Record::String(value.to_owned().into())
}

impl Raised {
    fn new(kind: RaisedKind, message: &str, frames: Vec<Frame>) -> Raised {
        Self::with_text(kind, Text::from(message), frames)
    }

    fn with_text(kind: RaisedKind, message: Text<'_>, frames: Vec<Frame>) -> Raised {
        Raised {
            kind,
            class: kind.class(),
            ctor: vec![ExceptionArgument::Json(Record::String(
                message.clone().into_owned(),
            ))],
            ctor_kwargs: Box::default(),
            message: message.into_owned(),
            context: None,
            suppress_context: false,
            frames,
        }
    }

    pub fn message_text(&self) -> String {
        self.message
            .code_points()
            .map(|point| char::from_u32(point).unwrap_or('\u{fffd}'))
            .collect()
    }

    pub fn is_system_exit(&self) -> bool {
        matches!(self.kind, RaisedKind::Exit(_))
    }

    pub fn kind(&self) -> RaisedKind {
        self.kind
    }

    /// Frames of a caller that sit above this exception's own frames.
    pub fn under(mut self, caller: Vec<Frame>) -> Raised {
        let mut frames = caller;
        frames.extend(self.frames);
        self.frames = frames;
        self
    }
}

/// How a call ended without a result.
#[derive(Clone, Debug, PartialEq)]
pub enum Failure {
    /// The original raises this.
    Raised(Box<Raised>),
}

impl From<Raised> for Failure {
    fn from(raised: Raised) -> Failure {
        Failure::Raised(Box::new(raised))
    }
}

fn exit(message: String, frames: Vec<Frame>) -> Raised {
    Raised::with_text(RaisedKind::Exit(1), Text::from(message), frames)
}

fn fail_text(body: &str) -> String {
    format!("{FAIL_PREFIX}{body}")
}

// ── paths ──────────────────────────────────────────────────────────────

/// `REPO = os.path.abspath(os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", "..", ".."))`: lexical, no
/// symbolic link is resolved.
pub fn repo_of(owner_file: &[u8]) -> Vec<u8> {
    let mut path = owner_file.to_vec();
    for _ in 0..REPO_LEVELS_ABOVE_OWNER {
        path.extend_from_slice(b"/..");
    }
    abspath(&path)
}

/// `REQUEST_SCHEMA = os.path.join(REPO, ".claude", "schemas", ...)`.
pub fn request_schema_of(repo: &[u8]) -> Vec<u8> {
    let mut path = repo.to_vec();
    for segment in REQUEST_SCHEMA_SEGMENTS {
        if path.last() != Some(&b'/') {
            path.push(b'/');
        }
        path.extend_from_slice(segment.as_bytes());
    }
    path
}

/// `os.path.relpath(REQUEST_SCHEMA, REPO)`, which the `--caps` source line prints.
pub fn request_schema_relative() -> String {
    REQUEST_SCHEMA_SEGMENTS.join("/")
}

fn os_kind(errno: i32) -> RaisedKind {
    match errno {
        1 | 13 => RaisedKind::PermissionDenied,
        2 => RaisedKind::NotFound,
        20 => RaisedKind::NotADirectory,
        21 => RaisedKind::IsADirectory,
        _ => RaisedKind::Io,
    }
}

fn os_raised(error: &std::io::Error, filename: Option<&Path>, frames: Vec<Frame>) -> Raised {
    let errno = error.raw_os_error().unwrap_or(0);
    let shown = error.to_string();
    let strerror = shown
        .split(" (os error")
        .next()
        .unwrap_or(&shown)
        .to_string();
    let mut message = format!("[Errno {errno}] {strerror}");
    let mut ctor = vec![
        integer_arg(errno),
        ExceptionArgument::Json(string(&strerror)),
    ];
    if let Some(path) = filename {
        let name = fs_decode(path.as_os_str().as_bytes());
        message.push_str(": ");
        message.push_str(&repr_code_points(name.code_points(), 0));
        ctor.push(ExceptionArgument::Json(Record::String(name)));
    }
    let kind = os_kind(errno);
    Raised {
        kind,
        class: kind.class(),
        ctor,
        ctor_kwargs: Box::default(),
        message: Text::from(message),
        context: None,
        suppress_context: false,
        frames,
    }
}

fn check_path_nul(path: &Path) -> Result<(), Failure> {
    if path.as_os_str().as_bytes().contains(&0) {
        return Err(
            Raised::new(RaisedKind::Value, "embedded null byte", vec![frame_open()]).into(),
        );
    }
    Ok(())
}

/// `open(path, encoding="utf-8")` then `json.load`: the decoded document.
fn load_document(path: &Path) -> Result<String, Failure> {
    check_path_nul(path)?;
    let mut file = std::fs::File::open(path)
        .map_err(|error| os_raised(&error, Some(path), vec![frame_open()]))?;
    let mut bytes = Vec::new();
    if let Err(error) = file.read_to_end(&mut bytes) {
        // `open` of a directory fails in `open` itself with the file name; any other read failure has none.
        let named = if error.raw_os_error() == Some(21) {
            Some(path)
        } else {
            None
        };
        let frames = if named.is_some() {
            vec![frame_open()]
        } else {
            frames_json_load()
        };
        return Err(os_raised(&error, named, frames).into());
    }
    decode_file_utf8(&bytes)
        .map(|text| text.into_owned())
        .map_err(|error| {
            let mut frames = frames_json_load();
            frames.push(stdlib("<frozen codecs>", 322, "decode", "", ""));
            let mut raised = Raised::new(RaisedKind::UnicodeDecode, &error.to_string(), frames);
            raised.ctor = vec![
                ExceptionArgument::Json(string("utf-8")),
                ExceptionArgument::Bytes(bytes.to_vec()),
                integer_arg(error.range.start),
                integer_arg(error.range.end),
                ExceptionArgument::Json(string(&error.reason.to_string())),
            ];
            raised.into()
        })
}

/// The exception `json.loads` raises for a document the reader refused (`doc` is the text it read).
fn json_raised(error: &wire::Error, doc: &str) -> Raised {
    match error {
        wire::Error::Syntax {
            message,
            line,
            column,
            position,
            ..
        } => {
            let shown = format!("{message}: line {line} column {column} (char {position})");
            let site = if message.starts_with("Unexpected UTF-8 BOM") {
                JsonSite::Bom
            } else if *message == "Expecting value" {
                JsonSite::ExpectingValue
            } else if *message == "Extra data" {
                JsonSite::ExtraData
            } else {
                JsonSite::Scanner
            };
            let hides_stop = matches!(site, JsonSite::ExpectingValue);
            let mut raised = Raised::new(RaisedKind::JsonDecode, &shown, frames_json(site));
            raised.ctor = vec![
                ExceptionArgument::Json(string(message)),
                ExceptionArgument::Json(string(doc)),
                integer_arg(*position),
            ];
            if hides_stop {
                let mut stop =
                    Raised::new(RaisedKind::StopIteration, &position.to_string(), vec![]);
                stop.ctor = vec![integer_arg(*position)];
                raised.context = Some(Box::new(stop));
                raised.suppress_context = true;
            }
            raised
        }
        wire::Error::IntegerTooLong { .. } => Raised::new(
            RaisedKind::Value,
            &error.to_string(),
            frames_json(JsonSite::Scanner),
        ),
        wire::Error::TooDeep { .. } => {
            let shown = error.to_string();
            let body = shown.strip_prefix("RecursionError: ").unwrap_or(&shown);
            Raised::new(RaisedKind::Recursion, body, frames_json(JsonSite::Scanner))
        }
        wire::Error::DuplicateKey(_) | wire::Error::Encoding(_) => {
            unreachable!("the schema is decoded UTF-8 and duplicate keys are accepted")
        }
    }
}

// ── Python object helpers ────────────────────────────────────────────────────────

fn attribute_error(owner_value: Record, frame: Frame) -> Raised {
    let message = format!(
        "'{}' object has no attribute 'get'",
        owner_value.type_name()
    );
    let mut raised = Raised::new(RaisedKind::Attribute, &message, vec![frame]);
    raised.ctor_kwargs = Box::new(vec![("name", string("get")), ("obj", owner_value)]);
    raised
}

fn schema_fields<'a>(value: wire::Value<'a>, frame: Frame) -> Result<wire::Fields<'a>, Failure> {
    value
        .as_object()
        .ok_or_else(|| attribute_error(Record::decode(value), frame).into())
}

fn schema_object<'a>(
    value: Option<wire::Value<'a>>,
    frame: Frame,
) -> Result<wire::Fields<'a>, Failure> {
    match value {
        Some(value) if crate::topology::wire_truthy(value) => schema_fields(value, frame),
        _ => Ok(wire::Fields::default()),
    }
}

// ── schema_cap ─────────────────────────────────────────────────────────────

pub fn schema_cap_at(field: &str, path: &Path) -> Result<SchemaCap, Failure> {
    read_schema_cap(field, path)
}

pub enum SchemaCap {
    True,
    Integer(BigInt),
}

fn record_integer(value: impl ToString) -> Record {
    Record::Integer(value.to_string())
}

impl SchemaCap {
    fn to_record(&self) -> Record {
        match self {
            Self::True => Record::Bool(true),
            Self::Integer(number) => record_integer(number),
        }
    }

    fn exceeded_by(&self, requested: &BigInt) -> bool {
        match self {
            Self::True => *requested > BigInt::from(1u8),
            Self::Integer(value) => requested > value,
        }
    }

    fn display(&self) -> String {
        match self {
            Self::True => "True".to_owned(),
            Self::Integer(value) => value.to_string(),
        }
    }
}

fn read_schema_cap(field: &str, path: &Path) -> Result<SchemaCap, Failure> {
    let source = load_document(path)?;
    let document = wire::from_str(&source).map_err(|error| json_raised(&error, &source))?;
    let fields = schema_fields(document.root(), frame_doc_get())?;
    let properties = schema_object(fields.get("properties"), frame_props_get())?;
    let node = schema_object(properties.get(field), frame_node_get())?;
    if let Some(cap) = node.get("maximum") {
        match cap.kind() {
            wire::Kind::Bool(true) => return Ok(SchemaCap::True),
            wire::Kind::Number(wire::Number::Integer(value)) => {
                let value: BigInt = value.parse().expect("a validated JSON integer");
                if value > BigInt::ZERO {
                    return Ok(SchemaCap::Integer(value));
                }
            }
            _ => {}
        }
    }
    let mut message = Text::from(format!(
        "{FAIL_PREFIX}요청 스키마에서 {field} 상한을 읽지 못했다 — "
    ));
    message.extend_code_points(fs_decode(path.as_os_str().as_bytes()).code_points());
    let frame = owner(
        44,
        "schema_cap",
        "raise SystemExit(f\"[turn-budget] FAIL: 요청 스키마에서 {field} 상한을 읽지 못했다 — {path}\")",
        "",
    );
    Err(Raised::with_text(RaisedKind::Exit(1), message, vec![frame]).into())
}

// ── declare ───────────────────────────────────────────────────────────

fn declare_frame(line: u32, code: &'static str, expr: &'static str) -> Frame {
    owner(line, "declare", code, expr)
}

#[derive(Clone, Copy)]
enum Amount<'a> {
    Missing,
    Integer(&'a BigInt),
    RecordOther(&'a Record),
}

impl<'a> From<Option<&'a BigInt>> for Amount<'a> {
    fn from(value: Option<&'a BigInt>) -> Self {
        value.map_or(Self::Missing, Self::Integer)
    }
}

struct Inputs<'a> {
    max_turns: Amount<'a>,
    timeout_seconds: Amount<'a>,
    source: &'a Text<'a>,
    unit: &'a str,
}

pub struct DeclaredBudget {
    pub max_turns: Option<BigInt>,
    pub timeout_seconds: BigInt,
    pub source: Text<'static>,
    pub wall_time: bool,
}

impl DeclaredBudget {
    fn to_record(&self) -> Record {
        let mut record = Record::Object(vec![
            (
                "max_turns".to_owned().into(),
                self.max_turns.as_ref().map_or(Record::Null, record_integer),
            ),
            (
                "timeout_seconds".to_owned().into(),
                record_integer(&self.timeout_seconds),
            ),
            (
                "source".to_owned().into(),
                Record::String(self.source.clone()),
            ),
        ]);
        if self.wall_time {
            record.set("budget_unit", Record::String("wall_time".to_owned().into()));
        }
        record
    }
}

pub struct CapsReport {
    pub max_turns: SchemaCap,
    pub timeout_seconds: SchemaCap,
    pub source: String,
}

pub fn declare_native(
    max_turns: Option<&BigInt>,
    timeout_seconds: Option<&BigInt>,
    source: &Text<'_>,
    default_schema: &Path,
) -> Result<DeclaredBudget, Failure> {
    declare_budget(
        Inputs {
            max_turns: max_turns.into(),
            timeout_seconds: timeout_seconds.into(),
            source,
            unit: "native_turns",
        },
        default_schema,
    )
}

/// Validate a request's declared budget using the same cap and error order as the CLI.
pub fn declare_request(
    max_turns: &agent_runtime_support::serde_json::Value,
    timeout_seconds: &agent_runtime_support::serde_json::Value,
    source: &str,
    unit: &str,
    path: &Path,
) -> Result<DeclaredBudget, Failure> {
    declare_values(
        &Record::from(max_turns.clone()),
        &Record::from(timeout_seconds.clone()),
        &Text::from(source),
        unit,
        path,
    )
}

fn declare_values(
    max_turns: &Record,
    timeout_seconds: &Record,
    source: &Text<'_>,
    unit: &str,
    schema: &Path,
) -> Result<DeclaredBudget, Failure> {
    fn integer(value: &Record) -> Option<BigInt> {
        match value {
            Record::Integer(number) => Some(number.parse().expect("canonical integer")),
            _ => None,
        }
    }

    fn amount<'a>(value: &'a Record, integer: Option<&'a BigInt>) -> Amount<'a> {
        if matches!(value, Record::Null) {
            Amount::Missing
        } else {
            integer.map_or(Amount::RecordOther(value), Amount::Integer)
        }
    }

    declare_budget(
        Inputs {
            max_turns: amount(max_turns, integer(max_turns).as_ref()),
            timeout_seconds: amount(timeout_seconds, integer(timeout_seconds).as_ref()),
            source,
            unit,
        },
        schema,
    )
}

fn declare_budget(inputs: Inputs<'_>, default_schema: &Path) -> Result<DeclaredBudget, Failure> {
    // Read both schema fields in the original order before checking the unit or values.
    let max_turns = read_schema_cap("max_turns", default_schema).map_err(|failure| {
        under_failure(
            failure,
            declare_frame(
                60,
                "caps = caps or {\"max_turns\": schema_cap(\"max_turns\"),",
                "schema_cap(\"max_turns\")",
            ),
        )
    })?;
    let timeout = read_schema_cap("timeout_seconds", default_schema).map_err(|failure| {
        under_failure(
            failure,
            declare_frame(
                61,
                "\"timeout_seconds\": schema_cap(\"timeout_seconds\")}",
                "schema_cap(\"timeout_seconds\")",
            ),
        )
    })?;
    let wall_time = match inputs.unit {
        "native_turns" => false,
        "wall_time" => true,
        _ => {
            let frames = vec![declare_frame(
                63,
                "raise SystemExit(f\"[turn-budget] FAIL: unsupported budget unit {unit!r}\")",
                "",
            )];
            let shown = agent_runtime_support::repr_text::exact::repr_str(inputs.unit);
            return Err(exit(
                fail_text(&format!("unsupported budget unit {shown}")),
                frames,
            )
            .into());
        }
    };
    if wall_time && !matches!(inputs.max_turns, Amount::Missing) {
        return Err(exit(
            fail_text("wall_time provider cannot enforce native max_turns"),
            vec![declare_frame(
                66,
                "raise SystemExit(\"[turn-budget] FAIL: wall_time provider cannot enforce native max_turns\")",
                "",
            )],
        ).into());
    }

    let timeout_seconds = validate_amount(inputs.timeout_seconds, "timeout_seconds", &timeout)?;
    let max_turns = if wall_time {
        None
    } else {
        Some(validate_amount(inputs.max_turns, "max_turns", &max_turns)?)
    };
    let source = trimmed_source(inputs.source);
    if source.code_points().next().is_none() {
        return Err(exit(
            fail_text("예산 출처(source)가 비어 있다 — 값 옆에 출처를 적는다."),
            vec![declare_frame(
                84,
                "raise SystemExit(\"[turn-budget] FAIL: 예산 출처(source)가 비어 있다 — 값 옆에 출처를 적는다.\")",
                "",
            )],
        ).into());
    }
    Ok(DeclaredBudget {
        max_turns: max_turns.cloned(),
        timeout_seconds: timeout_seconds.clone(),
        source: source.into_owned(),
        wall_time,
    })
}

fn trimmed_source<'a>(text: &'a Text<'_>) -> Text<'a> {
    if let Some(text) = text.as_str() {
        return Text::from(text.trim_matches(trim_space));
    }
    let points: Vec<_> = text.code_points().collect();
    let nonspace = |point: &u32| !char::from_u32(*point).is_some_and(trim_space);
    let start = points.iter().position(nonspace).unwrap_or(points.len());
    let end = points
        .iter()
        .rposition(nonspace)
        .map_or(start, |last| last + 1);
    Text::from_code_points(points[start..end].to_vec())
}

fn validate_amount<'a>(
    value: Amount<'a>,
    key: &str,
    cap: &SchemaCap,
) -> Result<&'a BigInt, Failure> {
    let value = match value {
        Amount::Missing => {
            return Err(exit(
                fail_text(&format!(
                    "{key} 가 선언되지 않았다 — 기본값을 만들지 않는다(등급표 폐기).\n  → 예산은 과업의 크기를 아는 쪽이 정한다. `--max-turns`/`--timeout-seconds` 로 선언하라.\n  → 규율: scope ⊥ budget(매달림은 timeout 이 잡는다) · checkpoint부터 재개."
                )),
                vec![declare_frame(72, "raise SystemExit(", "")],
            ).into());
        }
        Amount::Integer(value) if *value > BigInt::ZERO => value,
        other => {
            let frames = vec![declare_frame(
                77,
                "raise SystemExit(f\"[turn-budget] FAIL: {k}={v!r} 은 1 이상의 정수가 아니다.\")",
                "",
            )];
            let shown = match other {
                Amount::Integer(value) => checked_integer_text(value, &frames)?,
                Amount::RecordOther(value) => value.repr(),
                Amount::Missing => unreachable!("missing amount handled above"),
            };
            return Err(exit(
                fail_text(&format!("{key}={shown} 은 1 이상의 정수가 아니다.")),
                frames,
            )
            .into());
        }
    };

    let frames = [declare_frame(79, "raise SystemExit(", "")];
    if !cap.exceeded_by(value) {
        return Ok(value);
    }
    let shown = checked_integer_text(value, &frames)?;
    let message = fail_text(&format!(
        "{key}={shown} 가 전송 상한 {} 을 넘는다(요청 스키마).\n  → 상한에서 모자란다면 예산 문제가 아니라 **과업을 더 작게 쪼개라는 신호**다(scope ⊥ budget).",
        cap.display()
    ));
    Err(exit(message, frames.to_vec()).into())
}

fn checked_integer_text(value: &BigInt, frames: &[Frame]) -> Result<String, Failure> {
    let decimal = value.to_string();
    if decimal.trim_start_matches('-').len() > MAX_INT_DIGITS {
        return Err(Raised::new(
            RaisedKind::Value,
            "Exceeds the limit (4300 digits) for integer string conversion; use sys.set_int_max_str_digits() to increase the limit",
            frames.to_vec(),
        ).into());
    }
    Ok(decimal)
}

fn under_failure(failure: Failure, caller: Frame) -> Failure {
    match failure {
        Failure::Raised(raised) => Failure::Raised(Box::new(raised.under(vec![caller]))),
    }
}

// ── --caps ───────────────────────────────────────────────────────────

/// The document `--caps` dumps: both caps read from the schema now and the source line naming the schema.
pub fn caps_document(default_schema: &Path) -> Result<CapsReport, Failure> {
    let call = |line: u32, code: &'static str, field: &'static str, expr: &'static str| {
        read_schema_cap(field, default_schema)
            .map_err(|failure| under_failure(failure, owner(line, "main", code, expr)))
    };
    let max_turns = call(
        166,
        "json.dump({\"max_turns\": schema_cap(\"max_turns\"),",
        "max_turns",
        "schema_cap(\"max_turns\")",
    )?;
    let timeout = call(
        167,
        "\"timeout_seconds\": schema_cap(\"timeout_seconds\"),",
        "timeout_seconds",
        "schema_cap(\"timeout_seconds\")",
    )?;
    Ok(CapsReport {
        max_turns,
        timeout_seconds: timeout,
        source: format!("request-schema:{}", request_schema_relative()),
    })
}

// ── the self-test ──────────────────────────────────────────────────────────

/// Where a `print` of the self-test is in the owner (for the traceback of a print that fails).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PrintSite {
    pub line: u32,
    pub code: &'static str,
}

/// Why the self-test stopped before its summary line.
pub enum SelfTestStop<E> {
    /// An exception of the owner that no `except SystemExit` caught (the failing frame below `_self_test` included).
    Raised(Box<Raised>),
    /// The sink (a `print`) failed, at this site.
    Print(E, PrintSite),
}

const fn site(line: u32, code: &'static str) -> PrintSite {
    PrintSite { line, code }
}

/// `_self_test()`: `emit(text, site)` is one `print`; the return value is the exit status (0 or 1).
pub fn self_test<E>(
    default_schema: &Path,
    module_names: Option<&[&str]>,
    emit: &mut dyn FnMut(&str, PrintSite) -> Result<(), E>,
) -> Result<i32, SelfTestStop<E>> {
    let mut ok = true;
    let mut chk = |cond: bool, label: &str, at: PrintSite| -> Result<(), SelfTestStop<E>> {
        let prefix = if cond { "  [PASS] " } else { "  [FAIL] " };
        emit(&format!("{prefix}{label}"), at).map_err(|error| SelfTestStop::Print(error, at))?;
        ok = ok && cond;
        Ok(())
    };
    let wrap = |failure: Failure, line: u32, code: &'static str, expr: &'static str| match failure {
        Failure::Raised(raised) => SelfTestStop::Raised(Box::new(raised.under(vec![owner(
            line,
            "_self_test",
            code,
            expr,
        )]))),
    };

    // tripwire: the module namespace never holds the revived grade-table names (the importer's own names when it marshals them)
    let revived = Record::Array(
        REVIVABLE_NAMES
            .iter()
            .filter(|name| match module_names {
                Some(names) => names.contains(name),
                None => STANDALONE_GLOBALS.contains(name),
            })
            .map(|name| string(name))
            .collect(),
    );
    chk(
        !revived.is_truthy(),
        &format!(
            "등급표·증액계수·정지한계가 되살아나지 않았다(발견 {})",
            revived.repr()
        ),
        site(
            105,
            "chk(revived == [], f\"등급표·증액계수·정지한계가 되살아나지 않았다(발견 {revived})\")",
        ),
    )?;

    const CAPS_LINE: &str = "caps = {\"max_turns\": schema_cap(\"max_turns\"), \"timeout_seconds\": schema_cap(\"timeout_seconds\")}";
    let schema = default_schema;
    let max_turns_cap = read_schema_cap("max_turns", schema)
        .map_err(|f| wrap(f, 107, CAPS_LINE, "schema_cap(\"max_turns\")"))?;
    let timeout_cap = read_schema_cap("timeout_seconds", schema)
        .map_err(|f| wrap(f, 107, CAPS_LINE, "schema_cap(\"timeout_seconds\")"))?;
    let caps_record = |turns, timeout| {
        Record::Object(vec![
            ("max_turns".to_owned().into(), turns),
            ("timeout_seconds".to_owned().into(), timeout),
        ])
    };
    let caps = caps_record(max_turns_cap.to_record(), timeout_cap.to_record());
    chk(
        caps == caps_record(record_integer(100), record_integer(3600)),
        &format!(
            "상한을 요청 스키마에서 읽는다(상수 복제 ✗) → {}",
            caps.repr()
        ),
        site(
            108,
            "chk(caps == {\"max_turns\": 100, \"timeout_seconds\": 3600},",
        ),
    )?;

    let call = |max_turns: Record, timeout: Record, source: &str, unit: &str| {
        declare_values(&max_turns, &timeout, &Text::from(source), unit, schema)
            .map(|budget| budget.to_record())
    };
    let native = "native_turns";

    let declared = call(
        record_integer(24),
        record_integer(1800),
        "선언: 빌드 1회 + 스모크 — 원장 attempt 3 의 실측 turns=19",
        native,
    )
    .map_err(|f| {
        wrap(
            f,
            111,
            "d = declare(24, 1800, source=\"선언: 빌드 1회 + 스모크 — 원장 attempt 3 의 실측 turns=19\")",
            "declare(24, 1800, source=\"선언: 빌드 1회 + 스모크 — 원장 attempt 3 의 실측 turns=19\")",
        )
    })?;
    chk(
        declared.get("max_turns") == Some(&record_integer(24))
            && declared.get("timeout_seconds") == Some(&record_integer(1800)),
        "선언한 값이 그대로 나온다(재계산·보정 ✗)",
        site(
            112,
            "chk(d[\"max_turns\"] == 24 and d[\"timeout_seconds\"] == 1800,",
        ),
    )?;
    let has_origin = declared
        .get("source")
        .and_then(Record::text)
        .and_then(Text::as_str)
        .is_some_and(|source| source.contains("원장"));
    chk(
        has_origin,
        "값 옆에 출처가 남는다",
        site(
            114,
            "chk(\"원장\" in d[\"source\"], \"값 옆에 출처가 남는다\")",
        ),
    )?;

    let bad_values: [(Record, &str); 5] = [
        (Record::Null, "미선언"),
        (record_integer(0), "0"),
        (record_integer(-1), "음수"),
        (Record::Bool(true), "bool"),
        (Record::String("10".to_owned().into()), "문자열"),
    ];
    for (bad, label) in bad_values {
        let label_pass = format!("{label} max_turns → fail-loud");
        match call(bad, record_integer(600), "s", native) {
            Ok(_) => chk(
                false,
                &label_pass,
                site(119, "chk(False, f\"{label} max_turns → fail-loud\")"),
            )?,
            Err(Failure::Raised(raised)) if raised.is_system_exit() => chk(
                true,
                &label_pass,
                site(121, "chk(True, f\"{label} max_turns → fail-loud\")"),
            )?,
            Err(failure) => {
                return Err(wrap(
                    failure,
                    118,
                    "declare(bad, 600, source=\"s\")",
                    "declare(bad, 600, source=\"s\")",
                ))
            }
        }
    }

    match call(record_integer(10), Record::Null, "s", native) {
        Ok(_) => chk(false, "timeout 미선언 → fail-loud", site(124, "chk(False, \"timeout 미선언 → fail-loud\")"))?,
        Err(Failure::Raised(raised)) if raised.is_system_exit() => chk(
            raised.message.as_str().is_some_and(|m| m.contains("scope ⊥ budget")),
            "timeout 미선언 → fail-loud(두 규율을 함께 말한다)",
            site(126, "chk(\"scope ⊥ budget\" in str(e), \"timeout 미선언 → fail-loud(두 규율을 함께 말한다)\")"),
        )?,
        Err(failure) => {
            return Err(wrap(failure, 123, "declare(10, None, source=\"s\")", "declare(10, None, source=\"s\")"))
        }
    }

    let over = record_integer(match max_turns_cap {
        SchemaCap::True => BigInt::from(2),
        SchemaCap::Integer(number) => number + 1u32,
    });
    match call(over, record_integer(600), "s", native) {
        Ok(_) => chk(
            false,
            "상한 초과 → fail-loud",
            site(129, "chk(False, \"상한 초과 → fail-loud\")"),
        )?,
        Err(Failure::Raised(raised)) if raised.is_system_exit() => chk(
            raised
                .message
                .as_str()
                .is_some_and(|m| m.contains("쪼개라")),
            "상한 초과는 증액이 아니라 **과업 분할**을 지시한다",
            site(
                131,
                "chk(\"쪼개라\" in str(e), \"상한 초과는 증액이 아니라 **과업 분할**을 지시한다\")",
            ),
        )?,
        Err(failure) => {
            return Err(wrap(
                failure,
                128,
                "declare(caps[\"max_turns\"] + 1, 600, source=\"s\")",
                "declare(caps[\"max_turns\"] + 1, 600, source=\"s\")",
            ))
        }
    }

    match call(record_integer(10), record_integer(600), "   ", native) {
        Ok(_) => chk(
            false,
            "출처 없는 선언 → fail-loud",
            site(134, "chk(False, \"출처 없는 선언 → fail-loud\")"),
        )?,
        Err(Failure::Raised(raised)) if raised.is_system_exit() => chk(
            true,
            "출처 없는 선언 → fail-loud(출처 표시 규율)",
            site(
                136,
                "chk(True, \"출처 없는 선언 → fail-loud(출처 표시 규율)\")",
            ),
        )?,
        Err(failure) => {
            return Err(wrap(
                failure,
                133,
                "declare(10, 600, source=\"   \")",
                "declare(10, 600, source=\"   \")",
            ))
        }
    }

    let wall = call(
        Record::Null,
        record_integer(90),
        "per-invocation",
        "wall_time",
    )
    .map_err(|f| {
        wrap(
            f,
            138,
            "wall = declare(None, 90, source=\"per-invocation\", unit=\"wall_time\")",
            "declare(None, 90, source=\"per-invocation\", unit=\"wall_time\")",
        )
    })?;
    let wall_ok = wall
        .get("budget_unit")
        .and_then(Record::text)
        .and_then(Text::as_str)
        == Some("wall_time")
        && wall.get("max_dispatches").is_none();
    chk(
        wall_ok,
        "Codex wall-time declaration requires no cumulative dispatch count",
        site(
            139,
            "chk(wall[\"budget_unit\"] == \"wall_time\" and \"max_dispatches\" not in wall,",
        ),
    )?;
    // `max_dispatches=3` is accepted and ignored by the original
    let legacy = call(Record::Null, record_integer(90), "historical caller", "wall_time").map_err(|f| {
        wrap(
            f,
            141,
            "legacy = declare(None, 90, source=\"historical caller\", unit=\"wall_time\", max_dispatches=3)",
            "declare(None, 90, source=\"historical caller\", unit=\"wall_time\", max_dispatches=3)",
        )
    })?;
    chk(
        legacy.get("max_dispatches").is_none(),
        "new budgets do not emit a legacy dispatch count",
        site(142, "chk(\"max_dispatches\" not in legacy, \"new budgets do not emit a legacy dispatch count\")"),
    )?;
    for (max_turns, timeout) in [
        (Record::Null, Record::Null),
        (record_integer(2), record_integer(90)),
    ] {
        match call(max_turns, timeout, "negative", "wall_time") {
            Ok(_) => chk(
                false,
                "Codex missing timeout or native turn cap rejected",
                site(
                    147,
                    "chk(False, \"Codex missing timeout or native turn cap rejected\")",
                ),
            )?,
            Err(Failure::Raised(raised)) if raised.is_system_exit() => chk(
                true,
                "Codex missing timeout or native turn cap rejected",
                site(
                    149,
                    "chk(True, \"Codex missing timeout or native turn cap rejected\")",
                ),
            )?,
            Err(failure) => {
                return Err(wrap(
                    failure,
                    146,
                    "declare(source=\"negative\", unit=\"wall_time\", **kwargs)",
                    "declare(source=\"negative\", unit=\"wall_time\", **kwargs)",
                ))
            }
        }
    }

    let summary = if ok {
        "self-test: PASS"
    } else {
        "self-test: FAIL"
    };
    let at = site(
        151,
        "print(\"self-test: %s\" % (\"PASS\" if ok else \"FAIL\"))",
    );
    emit(summary, at).map_err(|error| SelfTestStop::Print(error, at))?;
    Ok(if ok { 0 } else { EXIT_SELF_TEST_FAILED })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schema_cap_distinguishes_budget_refusal_from_read_failure() {
        let schema = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../.claude/schemas/agent-control-request.schema.json");
        let Err(Failure::Raised(refused)) = schema_cap_at("missing_cap", &schema) else {
            panic!("an absent schema cap must be refused");
        };
        assert_eq!(refused.kind(), RaisedKind::Exit(1));
        assert!(refused.is_system_exit());
        assert_eq!(refused.class, "SystemExit");
        assert_eq!(
            refused.message_text(),
            format!(
                "[turn-budget] FAIL: 요청 스키마에서 missing_cap 상한을 읽지 못했다 — {}",
                schema.display()
            )
        );

        let Err(Failure::Raised(unreadable)) = schema_cap_at("max_turns", Path::new("\0")) else {
            panic!("a path with a NUL byte must be rejected");
        };
        assert_eq!(unreadable.kind(), RaisedKind::Value);
        assert!(!unreadable.is_system_exit());
        assert_eq!(unreadable.class, "ValueError");
        assert_eq!(unreadable.message_text(), "embedded null byte");
    }
}
