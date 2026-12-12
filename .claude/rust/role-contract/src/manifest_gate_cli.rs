//! The command line of `manifest_contract.py` (`--topology single|multi`, `--repo`, `--require-flag`, `--json`) as a function of its
//! arguments: the exact grammar, the flow of `main` (branch conflict, topology, manifest file, Flag gate, output) and the
//! text, status and traceback the owner's process shows for it. Writing the bytes (the stdout codec, the stderr codec, the
//! flush) is the caller's job; this module answers with text and a status.
//!
//! **Grammar.** [`parse_exact`] reads only the strict shapes the gate runs on: separate tokens, any order, each at most once,
//! `--topology` followed by `single` or `multi`, `--repo` followed by a value that does not start with `-` (an empty value is
//! accepted), plus the two switches. Everything else (`-h`, `--self-test`, abbreviations, `--opt=value`, duplicates, other
//! options, positionals, dash-leading values, a topology outside the two choices) is `None`: the public command line, with its
//! help and usage errors, is parsed by the caller (`adversarial-benchmark`'s `manifest_contract`), which hands the gate the
//! normalised request.
//!
//! **Flow** (owner lines 401-462): `repo = os.path.abspath(--repo)` (lexical); a conflict between an explicit topology and the
//! checkout branch's lane is exit 6; no topology is exit 2; a manifest path that is not a file is exit 3; a load failure of any
//! kind is `manifest 파싱 실패: <str(e)>` and exit 2; then the Flag gate; the result is printed as JSON (`ensure_ascii=False`,
//! `indent=2`) or as one line, and the status is the gate's exit code in both arms of the `--require-flag` conditional.
//!
//! One `git -C <repo> rev-parse --abbrev-ref HEAD` is run per invocation at most (the owner's `_git_branch`: no timeout, the
//! environment's `PATH`, stdout stripped, every failure `None`).

use crate::campaign::{join, os_error_message};
use crate::load::{load_yaml_at, LoadFailure};
use crate::manifest_gate::{
    branch_topology_conflict, evaluate_contract, manifest_or_empty, resolve_topology, BranchProbe,
    GateFailure, ManifestEvaluation, OwnerFrame, Raised, ReportField, EXIT_NO_MANIFEST,
    EXIT_TOPOLOGY_MISMATCH, EXIT_USAGE, REDIRECT_TEMPLATE,
};
use crate::pyprofile::{path_points, trim_space};
use crate::topology::{abspath, Frame};
use crate::topology_cli::push_frame;
use agent_runtime_support::json::wire::Text;
use agent_runtime_support::repr_text::exact::float_repr;
use agent_runtime_support::serde_json::Value;
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::process::{Command, Stdio};

// ── owner frames of `main` ───────────────────────────────────────────────────────────────

/// `sys.exit(main())` at the end of the owner.
pub const MODULE_EXIT: OwnerFrame = OwnerFrame {
    line: 462,
    function: "<module>",
    code: "sys.exit(main())",
    expr: "main()",
};
/// `main` reaching `evaluate_contract(man, topology)`.
pub const MAIN_EVALUATE: OwnerFrame = OwnerFrame {
    line: 444,
    function: "main",
    code: "res = evaluate_contract(man, topology)",
    expr: "evaluate_contract(man, topology)",
};
/// `main` reaching `os.path.abspath(args.repo)` (the first thing it does with the repository argument).
pub const MAIN_ABSPATH: OwnerFrame = OwnerFrame {
    line: 414,
    function: "main",
    code: "repo = os.path.abspath(args.repo)",
    expr: "os.path.abspath(args.repo)",
};
/// The `print(json.dumps(res, ...))` line when `json.dumps` raises (the marked part is the `json.dumps(...)` call).
pub const MAIN_DUMPS: OwnerFrame = OwnerFrame {
    line: 450,
    function: "main",
    code: "print(json.dumps(res, ensure_ascii=False, indent=2))",
    expr: "json.dumps(res, ensure_ascii=False, indent=2)",
};

/// The `print` statements of `main` that write to stdout. When the write fails the marked span is the whole first line, so
/// Python prints no carets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrintSite {
    Conflict,
    Missing,
    Json,
    Plain,
}

impl PrintSite {
    pub fn frame(self) -> OwnerFrame {
        let (line, code) = match self {
            PrintSite::Conflict => (418, "print(json.dumps({\"flag\": False, \"reason\": conflict, \"topology\": args.topology,"),
            PrintSite::Missing => (432, "print(json.dumps({\"flag\": False, \"reason\": msg, \"topology\": topology,"),
            PrintSite::Json => (450, "print(json.dumps(res, ensure_ascii=False, indent=2))"),
            PrintSite::Plain => (453, "print(\"Flag valid · topology=%s · gpus_per_node=%s · manifest_tp=%s · model_source=%s\""),
        };
        OwnerFrame {
            line,
            function: "main",
            code,
            expr: code,
        }
    }
}

/// Every row above, for the source-binding check.
pub const MAIN_FRAMES: [&OwnerFrame; 4] =
    [&MODULE_EXIT, &MAIN_EVALUATE, &MAIN_DUMPS, &MAIN_ABSPATH];

// ── std-lib frames (CPython 3.12.3 at /usr/lib/python3.12) ──────────────────────────────

struct Std {
    file: &'static str,
    line: u32,
    function: &'static str,
    code: &'static str,
    expr: &'static str,
}

const JSON_DUMPS: Std = Std {
    file: "/usr/lib/python3.12/json/__init__.py",
    line: 238,
    function: "dumps",
    code: "**kw).encode(obj)",
    expr: "encode(obj)",
};
const ENCODER_ENCODE: Std = Std {
    file: "/usr/lib/python3.12/json/encoder.py",
    line: 202,
    function: "encode",
    code: "chunks = list(chunks)",
    expr: "list(chunks)",
};
const ENCODER_TOP: Std = Std {
    file: "/usr/lib/python3.12/json/encoder.py",
    line: 432,
    function: "_iterencode",
    code: "yield from _iterencode_dict(o, _current_indent_level)",
    expr: "",
};
const YIELD_DICT: Std = Std {
    file: "/usr/lib/python3.12/json/encoder.py",
    line: 406,
    function: "_iterencode_dict",
    code: "yield from chunks",
    expr: "",
};
const YIELD_LIST: Std = Std {
    file: "/usr/lib/python3.12/json/encoder.py",
    line: 326,
    function: "_iterencode_list",
    code: "yield from chunks",
    expr: "",
};
const YIELD_INT_DICT: Std = Std {
    file: "/usr/lib/python3.12/json/encoder.py",
    line: 395,
    function: "_iterencode_dict",
    code: "yield _intstr(value)",
    expr: "_intstr(value)",
};
const YIELD_INT_LIST: Std = Std {
    file: "/usr/lib/python3.12/json/encoder.py",
    line: 314,
    function: "_iterencode_list",
    code: "yield buf + _intstr(value)",
    expr: "_intstr(value)",
};
const CALL_LIST_IN_DICT: Std = Std {
    file: "/usr/lib/python3.12/json/encoder.py",
    line: 401,
    function: "_iterencode_dict",
    code: "chunks = _iterencode_list(value, _current_indent_level)",
    expr: "_iterencode_list(value, _current_indent_level)",
};
const CALL_DICT_IN_DICT: Std = Std {
    file: "/usr/lib/python3.12/json/encoder.py",
    line: 403,
    function: "_iterencode_dict",
    code: "chunks = _iterencode_dict(value, _current_indent_level)",
    expr: "_iterencode_dict(value, _current_indent_level)",
};
const CALL_LIST_IN_LIST: Std = Std {
    file: "/usr/lib/python3.12/json/encoder.py",
    line: 321,
    function: "_iterencode_list",
    code: "chunks = _iterencode_list(value, _current_indent_level)",
    expr: "_iterencode_list(value, _current_indent_level)",
};
const CALL_DICT_IN_LIST: Std = Std {
    file: "/usr/lib/python3.12/json/encoder.py",
    line: 323,
    function: "_iterencode_list",
    code: "chunks = _iterencode_dict(value, _current_indent_level)",
    expr: "_iterencode_dict(value, _current_indent_level)",
};
/// `yield _floatstr(value)` of a dict value (captured raw R48K06) and `yield buf + _floatstr(value)` of a list item (derived from the same
/// encoder source, no raw).
const FLOAT_IN_DICT: Std = Std {
    file: "/usr/lib/python3.12/json/encoder.py",
    line: 398,
    function: "_iterencode_dict",
    code: "yield _floatstr(value)",
    expr: "_floatstr(value)",
};
/// `key = _floatstr(key)` of a dict KEY that is a float (captured raw R48K08, one case at 995 containers).
const FLOAT_IN_LIST: Std = Std {
    file: "/usr/lib/python3.12/json/encoder.py",
    line: 317,
    function: "_iterencode_list",
    code: "yield buf + _floatstr(value)",
    expr: "_floatstr(value)",
};

fn std_frame(row: &Std) -> Frame {
    Frame {
        file: row.file.as_bytes().to_vec(),
        line: row.line,
        function: row.function,
        code: row.code,
        expr: row.expr,
    }
}

fn owner_frame(file: &[u8], row: &OwnerFrame) -> Frame {
    Frame {
        file: file.to_vec(),
        line: row.line,
        function: row.function,
        code: row.code,
        expr: row.expr,
    }
}

/// `Traceback (most recent call last):`, the frames (outermost first) and `Class: message`.
fn traceback_text(frames: &[Frame], class: &str, message: &Text<'_>) -> Text<'static> {
    let mut out = Text::from("Traceback (most recent call last):\n");
    let mut run = 0usize;
    let mut previous: Option<&Frame> = None;
    for frame in frames {
        // `traceback.StackSummary.format`: the same file, line and function again and again print three times, then one
        // `[Previous line repeated N more time(s)]` line before the next different frame (or the exception line)
        let same = previous.is_some_and(|p| {
            p.file == frame.file && p.line == frame.line && p.function == frame.function
        });
        if same {
            run += 1;
        } else {
            push_repeats(&mut out, run);
            run = 1;
        }
        if run <= REPEAT_CUTOFF {
            push_frame(&mut out, frame);
        }
        previous = Some(frame);
    }
    push_repeats(&mut out, run);
    out.push_str(class);
    if message.code_points().next().is_some() {
        out.push_str(": ");
        out.push_text(message);
    }
    out.push_str("\n");
    out
}

/// `traceback._RECURSIVE_CUTOFF`.
const REPEAT_CUTOFF: usize = 3;

fn push_repeats(out: &mut Text<'_>, run: usize) {
    if run > REPEAT_CUTOFF {
        let more = run - REPEAT_CUTOFF;
        out.push_str(&format!(
            "  [Previous line repeated {more} more time{}]\n",
            if more > 1 { "s" } else { "" }
        ));
    }
}

// ── the exact grammar ───────────────────────────────────────────────────────────────────

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    /// `--topology`, `None` when absent.
    pub topology: Option<&'static str>,
    /// `--repo` (default `.`), as the raw argument bytes.
    pub repo: Vec<u8>,
    pub require_flag: bool,
    pub json: bool,
}

/// The shapes native code answers; `None` for anything the owner's `argparse` must judge.
pub fn parse_exact(args: &[Vec<u8>]) -> Option<Request> {
    let mut request = Request {
        topology: None,
        repo: b".".to_vec(),
        require_flag: false,
        json: false,
    };
    let (mut repo_seen, mut index) = (false, 0);
    while index < args.len() {
        match args[index].as_slice() {
            b"--topology" => {
                if request.topology.is_some() {
                    return None;
                }
                request.topology = Some(match args.get(index + 1)?.as_slice() {
                    b"single" => "single",
                    b"multi" => "multi",
                    _ => return None,
                });
                index += 2;
            }
            b"--repo" => {
                let value = args.get(index + 1)?;
                if repo_seen || value.first() == Some(&b'-') {
                    return None;
                }
                repo_seen = true;
                request.repo = value.clone();
                index += 2;
            }
            b"--require-flag" => {
                if request.require_flag {
                    return None;
                }
                request.require_flag = true;
                index += 1;
            }
            b"--json" => {
                if request.json {
                    return None;
                }
                request.json = true;
                index += 1;
            }
            _ => return None,
        }
    }
    Some(request)
}

// ── answers ─────────────────────────────────────────────────────────────────────────────

/// One `print(text)` to stdout; `text` is without the newline `print` adds.
#[derive(Clone, Debug, PartialEq)]
pub struct Printed {
    pub text: Text<'static>,
    pub site: PrintSite,
}

/// What the owner's process shows: at most one stdout print, at most one stderr text (a message or a traceback) and the status.
#[derive(Clone, Debug, PartialEq)]
pub struct Answer {
    pub stdout: Option<Printed>,
    pub stderr: Option<Text<'static>>,
    pub status: i32,
    /// An exception the owner does not handle ended the process (the stderr text is its traceback).
    pub crashed: bool,
    /// Class and message of that exception, when modelled (the in-process caller gets the exception, not the traceback text).
    pub exception: Option<(String, Text<'static>)>,
}

/// A shape this port does not answer (no captured original): visible to the caller, never answered by guessing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unsupported {
    pub boundary: &'static str,
    pub detail: String,
}

impl Answer {
    fn message(text: Text<'_>, status: i32) -> Answer {
        let mut line = text;
        line.push_str("\n");
        Answer {
            stdout: None,
            stderr: Some(line.into_owned()),
            status,
            crashed: false,
            exception: None,
        }
    }
    fn printed(text: Text<'_>, site: PrintSite, status: i32) -> Answer {
        Answer {
            stdout: Some(Printed {
                text: text.into_owned(),
                site,
            }),
            stderr: None,
            status,
            crashed: false,
            exception: None,
        }
    }
    fn crash(frames: &[Frame], class: &str, message: Text<'_>) -> Answer {
        Answer {
            stdout: None,
            stderr: Some(traceback_text(frames, class, &message)),
            status: 1,
            crashed: true,
            exception: Some((class.to_string(), message.into_owned())),
        }
    }
}

/// The traceback text and status of a stdout `print` that failed to encode: the caller found a `UnicodeEncodeError` message
/// for the text it tried to write.
pub fn print_failure(owner: &[u8], site: PrintSite, message: &str) -> Answer {
    Answer::crash(
        &[
            owner_frame(owner, &MODULE_EXIT),
            owner_frame(owner, &site.frame()),
        ],
        "UnicodeEncodeError",
        Text::from(message),
    )
}

/// The traceback of a stdout `print` whose write failed at once (for example `BrokenPipeError: [Errno 32] Broken pipe`): the
/// owner dies at that `print` with the already formed last line.
pub fn print_write_failure(owner: &[u8], site: PrintSite, last_line: &str) -> Text<'static> {
    let frames = [
        owner_frame(owner, &MODULE_EXIT),
        owner_frame(owner, &site.frame()),
    ];
    let mut out = Text::from("Traceback (most recent call last):\n");
    for frame in &frames {
        push_frame(&mut out, frame);
    }
    out.push_str(last_line);
    out.push_str("\n");
    out
}

fn refusal_json(reason: &Text<'_>, topology: Option<&str>) -> Text<'static> {
    let mut out = Text::from("{\"flag\": false, \"reason\": ");
    out.push_json_string(reason, false);
    out.push_str(", \"topology\": ");
    if let Some(topology) = topology {
        out.push_json_string(&Text::from(topology), false);
    } else {
        out.push_str("null");
    }
    out.push_str(", \"redirect\": ");
    out.push_json_string(&Text::from(REDIRECT_TEMPLATE), false);
    out.push_str("}");
    out
}

// ── the real branch probe ───────────────────────────────────────────────────────────────

/// The launcher's marker: present exactly when the launcher (or the in-process adapter) recorded the CALLER's value of every plumbing
/// variable below before it changed any of them.
pub const CALLER_ENV_MARKER: &str = "MANIFEST_CONTRACT_CALLER_ENV";
/// The plumbing variables the launcher / adapter add, rewrite or drop around this program. `MANIFEST_CONTRACT_CALLER_<suffix>` carries the
/// caller's value of `MANIFEST_CONTRACT_<suffix>`; a missing carrier means the caller had the variable unset. Nothing else is recorded:
/// no other variable of the caller (credentials included) is read, copied or serialised.
pub const PLUMBING_SUFFIXES: [&str; 4] =
    ["COMPAT_OWNER", "PUBLIC_ARGV0", "PYTHON", "VALIDATE_ONLY"];

/// How a child of this program (the `git` probe, the legacy interpreter) gets back the caller's own values of the plumbing variables.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChildEnv {
    remove: Vec<OsString>,
    set: Vec<(OsString, OsString)>,
}

impl ChildEnv {
    /// From a variable lookup (`None` = unset). Without the marker the process environment IS the caller's: nothing is changed.
    pub fn from_lookup(lookup: &dyn Fn(&str) -> Option<OsString>) -> Self {
        if lookup(CALLER_ENV_MARKER).is_none() {
            return ChildEnv::default();
        }
        let mut plan = ChildEnv {
            remove: vec![OsString::from(CALLER_ENV_MARKER)],
            set: Vec::new(),
        };
        for suffix in PLUMBING_SUFFIXES {
            let name = format!("MANIFEST_CONTRACT_{suffix}");
            let carrier = format!("MANIFEST_CONTRACT_CALLER_{suffix}");
            plan.remove.push(OsString::from(&name));
            plan.remove.push(OsString::from(&carrier));
            if let Some(value) = lookup(&carrier) {
                plan.set.push((OsString::from(name), value));
            }
        }
        plan
    }

    pub fn from_process() -> Self {
        Self::from_lookup(&|name| std::env::var_os(name))
    }

    /// Applies the plan on top of the inherited environment (removals first, then the caller's values).
    pub fn apply(&self, command: &mut Command) {
        for name in &self.remove {
            command.env_remove(name);
        }
        for (name, value) in &self.set {
            command.env(name, value);
        }
    }

    pub fn is_empty(&self) -> bool {
        self.remove.is_empty() && self.set.is_empty()
    }
}

/// `git -C <repo> rev-parse --abbrev-ref HEAD` as the owner runs it: the child gets the caller's environment (the plumbing variables are
/// restored from the recorded caller facts) and the caller's standard descriptors.
#[derive(Clone, Debug, Default)]
pub struct GitBranch {
    pub env: ChildEnv,
}

impl GitBranch {
    pub fn from_process() -> Self {
        GitBranch {
            env: ChildEnv::from_process(),
        }
    }
}

impl BranchProbe for GitBranch {
    fn branch(&mut self, repo: &[u8]) -> Option<String> {
        let mut command = Command::new("git");
        command
            .arg("-C")
            .arg(OsStr::from_bytes(repo))
            .args(["rev-parse", "--abbrev-ref", "HEAD"])
            .stdin(Stdio::inherit())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        self.env.apply(&mut command);
        let output = command.output().ok()?;
        if !output.status.success() {
            return None;
        }
        let text = String::from_utf8(output.stdout).ok()?;
        Some(text.trim_matches(trim_space).to_owned())
    }
}

// ── JSON failures ───────────────────────────────────────────────────────────────────────

#[derive(Clone, Copy)]
enum Container {
    Dict,
    List,
}

/// What a container is about to create a generator for when the recursion limit stops it.
#[derive(Clone, Copy)]
enum Child {
    Dict,
    List,
}

enum Found {
    HugeInt,
    TooDeep(Child),
    FloatTooDeep,
}

/// The encoder can hold one generator frame per enclosing container.
const MAX_JSON_CONTAINERS: usize = 1000 - 5;

struct ReportWriter {
    output: Text<'static>,
    path: Vec<Container>,
}

impl ReportWriter {
    fn begin(&mut self, container: Container) -> Result<(), Found> {
        let (child, open) = match container {
            Container::Dict => (Child::Dict, "{"),
            Container::List => (Child::List, "["),
        };
        if self.path.len() >= MAX_JSON_CONTAINERS {
            return Err(Found::TooDeep(child));
        }
        self.output.push_str(open);
        self.path.push(container);
        Ok(())
    }

    fn entry(&mut self, index: usize) {
        self.output.push_str(if index == 0 { "\n" } else { ",\n" });
        self.output.push_str(&"  ".repeat(self.path.len()));
    }

    fn key(&mut self, index: usize, key: &str) {
        self.entry(index);
        self.string(key);
        self.output.push_str(": ");
    }

    fn end(&mut self, empty: bool) {
        let container = self.path.pop().expect("an open JSON container");
        if !empty {
            self.output.push_str("\n");
            self.output.push_str(&"  ".repeat(self.path.len()));
        }
        self.output.push_str(match container {
            Container::Dict => "}",
            Container::List => "]",
        });
    }

    fn string(&mut self, text: &str) {
        self.output.push_json_string(&Text::from(text), false);
    }

    fn value(&mut self, value: &Value) -> Result<(), Found> {
        match value {
            Value::Null => self.output.push_str("null"),
            Value::Bool(value) => self.output.push_str(if *value { "true" } else { "false" }),
            Value::Number(number) => {
                if number.is_f64() {
                    if self.path.len() >= MAX_JSON_CONTAINERS {
                        return Err(Found::FloatTooDeep);
                    }
                    self.output
                        .push_str(&float_repr(number.as_f64().expect("a JSON float")));
                } else {
                    self.output.push_str(&number.to_string());
                }
            }
            Value::String(value) => self.string(value),
            Value::Array(items) => {
                self.begin(Container::List)?;
                for (index, item) in items.iter().enumerate() {
                    self.entry(index);
                    self.value(item)?;
                }
                self.end(items.is_empty());
            }
            Value::Object(fields) => {
                self.begin(Container::Dict)?;
                for (index, (key, value)) in fields.iter().enumerate() {
                    self.key(index, key);
                    self.value(value)?;
                }
                self.end(fields.is_empty());
            }
        }
        Ok(())
    }

    fn report(&mut self, evaluation: &ManifestEvaluation<'_>, path: &[u8]) -> Result<(), Found> {
        self.begin(Container::Dict)?;
        for (index, (key, field)) in evaluation.fields().enumerate() {
            self.key(index, key);
            match field {
                ReportField::Json(value) => self.value(&value)?,
                ReportField::Tp(value) => {
                    let decimal = value.to_string();
                    if too_many_digits(&decimal) {
                        return Err(Found::HugeInt);
                    }
                    self.output.push_str(&decimal);
                }
                ReportField::Warnings(warnings) => {
                    self.begin(Container::List)?;
                    for (index, warning) in warnings.iter().enumerate() {
                        self.entry(index);
                        self.string(warning);
                    }
                    self.end(warnings.is_empty());
                }
                ReportField::Sources(sources) => {
                    self.begin(Container::Dict)?;
                    for (index, (role, mode)) in sources.iter().enumerate() {
                        self.key(index, &role.json_name());
                        self.string(mode);
                    }
                    self.end(sources.is_empty());
                }
            }
        }
        let next = evaluation.keys().count();
        self.key(next, "manifest_path");
        let mut path_text = Text::from(String::new());
        path_text.extend_code_points(path_points(path));
        self.output.push_json_string(&path_text, false);
        if !evaluation.flag() {
            self.key(next + 1, "redirect");
            self.string(REDIRECT_TEMPLATE);
        }
        self.end(false);
        Ok(())
    }
}

fn call_row(parent: Container, child: Child) -> &'static Std {
    match (parent, child) {
        (Container::Dict, Child::List) => &CALL_LIST_IN_DICT,
        (Container::Dict, Child::Dict) => &CALL_DICT_IN_DICT,
        (Container::List, Child::List) => &CALL_LIST_IN_LIST,
        (Container::List, Child::Dict) => &CALL_DICT_IN_LIST,
    }
}

/// Build the traceback from the writer's path at the first failure.
fn dumps_failure(owner: &[u8], path: &[Container], found: Found) -> Answer {
    let parent = path.last().copied().unwrap_or(Container::Dict);
    let (terminal, class, message) = match found {
        Found::HugeInt => (
            match parent {
                Container::List => &YIELD_INT_LIST,
                Container::Dict => &YIELD_INT_DICT,
            },
            "ValueError",
            INT_STR_LIMIT_MESSAGE,
        ),
        Found::TooDeep(child) => (
            call_row(parent, child),
            "RecursionError",
            "maximum recursion depth exceeded",
        ),
        Found::FloatTooDeep => (
            match parent {
                Container::List => &FLOAT_IN_LIST,
                Container::Dict => &FLOAT_IN_DICT,
            },
            "RecursionError",
            "maximum recursion depth exceeded",
        ),
    };
    let mut frames = vec![
        owner_frame(owner, &MODULE_EXIT),
        owner_frame(owner, &MAIN_DUMPS),
        std_frame(&JSON_DUMPS),
        std_frame(&ENCODER_ENCODE),
        std_frame(&ENCODER_TOP),
    ];
    for container in path.iter().take(path.len().saturating_sub(1)) {
        frames.push(std_frame(match container {
            Container::Dict => &YIELD_DICT,
            Container::List => &YIELD_LIST,
        }));
    }
    frames.push(std_frame(terminal));
    Answer::crash(&frames, class, Text::from(message))
}

// ── the run ─────────────────────────────────────────────────────────────────────────────

const INT_STR_DIGIT_LIMIT: usize = 4300;
const INT_STR_LIMIT_MESSAGE: &str = "Exceeds the limit (4300 digits) for integer string conversion; use sys.set_int_max_str_digits() to increase the limit";

/// Whether CPython 3.12 refuses to spell an integer written with these decimal digits (sign excluded).
fn too_many_digits(decimal: &str) -> bool {
    decimal.trim_start_matches('-').len() > INT_STR_DIGIT_LIMIT
}

fn crash_of_gate(owner: &[u8], raised: &Raised) -> Answer {
    let mut frames = vec![
        owner_frame(owner, &MODULE_EXIT),
        owner_frame(owner, &MAIN_EVALUATE),
    ];
    frames.extend(raised.frames.iter().map(|row| owner_frame(owner, row)));
    Answer::crash(&frames, raised.class, Text::from(raised.message.as_str()))
}

/// `os.path.abspath(path)`: an absolute path never asks for the working directory; a relative one does, and CPython's `posixpath`
/// (a frozen module, no source line) raises the `OSError` of `os.getcwd()` when the directory was deleted. The traceback and
/// status are the owner's: nothing is substituted for the missing directory.
fn python_abspath(path: &[u8]) -> std::io::Result<Vec<u8>> {
    if path.first() != Some(&b'/') {
        std::env::current_dir()?;
    }
    Ok(abspath(path))
}

fn getcwd_failure(owner: &[u8], error: &std::io::Error) -> Answer {
    let number = error.raw_os_error().unwrap_or(0);
    // the subclass CPython picks for the errno
    let class = match number {
        2 => "FileNotFoundError",
        1 | 13 => "PermissionError",
        _ => "OSError",
    };
    let full = error.to_string();
    let text = full
        .strip_suffix(&format!(" (os error {number})"))
        .unwrap_or(&full);
    let frames = [
        owner_frame(owner, &MODULE_EXIT),
        owner_frame(owner, &MAIN_ABSPATH),
        Frame {
            file: b"<frozen posixpath>".to_vec(),
            line: 420,
            function: "abspath",
            code: "",
            expr: "",
        },
    ];
    Answer::crash(
        &frames,
        class,
        Text::from(format!("[Errno {number}] {text}")),
    )
}

/// `main()` of the owner for an exact request. `owner` is the owner program's path (the `__file__` of its frames).
pub fn execute(
    request: &Request,
    owner: &[u8],
    probe: &mut dyn BranchProbe,
) -> Result<Answer, Unsupported> {
    let repo = match python_abspath(&request.repo) {
        Ok(repo) => repo,
        Err(error) => return Ok(getcwd_failure(owner, &error)),
    };
    let explicit = request.topology;
    if let Some(conflict) = branch_topology_conflict(probe, &repo, explicit) {
        let conflict = Text::from(conflict);
        return Ok(if request.json {
            Answer::printed(
                refusal_json(&conflict, explicit),
                PrintSite::Conflict,
                EXIT_TOPOLOGY_MISMATCH,
            )
        } else {
            Answer::message(conflict, EXIT_TOPOLOGY_MISMATCH)
        });
    }
    let Some(topology) = resolve_topology(probe, &repo, explicit) else {
        return Ok(Answer::message(
            Text::from(
                "topology 불명 — --topology 명시 필요(git 브랜치가 single-node/multi-node 아님)",
            ),
            EXIT_USAGE,
        ));
    };

    let manifest = join(
        &join(&join(&repo, b"output"), topology.as_bytes()),
        b"manifest.yaml",
    );
    let is_file = std::fs::metadata(OsStr::from_bytes(&manifest))
        .map(|meta| meta.is_file())
        .unwrap_or(false);
    if !is_file {
        let mut message = Text::from("manifest 부재: ");
        message.extend_code_points(path_points(&manifest));
        message.push_str(" (테라포밍 미완 — info-only)");
        return Ok(if request.json {
            Answer::printed(
                refusal_json(&message, Some(&topology)),
                PrintSite::Missing,
                EXIT_NO_MANIFEST,
            )
        } else {
            Answer::message(message, EXIT_NO_MANIFEST)
        });
    }

    let mut loaded = match load_yaml_at(Path::new(OsStr::from_bytes(&manifest))) {
        Ok(value) => manifest_or_empty(value),
        Err(failure) => return parse_failure(failure),
    };
    // plan_26121214: the external spaces ledger is common-layer, not part of the topology's manifest. The gate checks it
    // (CUSTOM model root) from its one home; a manifest outside `W/output/<t>/` is checked without one.
    if let Some(ws) = crate::space_ledger::workspace_of(Path::new(OsStr::from_bytes(&manifest))) {
        if let Err(problem) = crate::space_ledger::overlay_common(&mut loaded, &ws) {
            return Ok(Answer::message(
                Text::from(format!("registered_external_spaces 공통층 원장 판독 불가: {problem}")),
                crate::manifest_gate::EXIT_MISSING_FIELD,
            ));
        }
    }

    let evaluation = match evaluate_contract(&loaded, &Value::String(topology)) {
        Ok(evaluation) => evaluation,
        Err(GateFailure::Raised(raised)) => return Ok(crash_of_gate(owner, &raised)),
        Err(GateFailure::Unsupported { boundary, detail }) => {
            return Err(Unsupported { boundary, detail })
        }
    };
    let (flag, code) = (evaluation.flag(), evaluation.exit_code);
    // `return res["exit_code"] if args.require_flag else (EXIT_OK if res["flag"] else res["exit_code"])`
    let status = if request.require_flag {
        code
    } else if flag {
        0
    } else {
        code
    };
    if request.json {
        let mut writer = ReportWriter {
            output: Text::from(String::new()),
            path: Vec::new(),
        };
        return Ok(match writer.report(&evaluation, &manifest) {
            Ok(()) => Answer::printed(writer.output, PrintSite::Json, status),
            Err(found) => dumps_failure(owner, &writer.path, found),
        });
    }
    if flag {
        let show = |key| {
            let value = evaluation.manifest_field(key);
            value
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| crate::repr(value))
        };
        let tp = evaluation
            .tp()
            .map_or_else(|| "None".to_owned(), ToString::to_string);
        if too_many_digits(&tp) {
            return Err(Unsupported {
                boundary: "int_str_digit_limit",
                detail: "'manifest_tp' is an integer beyond the 4300-digit limit; only the gpus_per_node position of the plain line was captured".to_string(),
            });
        }
        let line = format!(
            "Flag valid · topology={} · gpus_per_node={} · manifest_tp={tp} · model_source={}",
            show("topology"),
            show("gpus_per_node"),
            show("model_source")
        );
        Ok(Answer::printed(Text::from(line), PrintSite::Plain, status))
    } else {
        let message = format!("Flag 미발급: {}", evaluation.reason_text());
        Ok(Answer::message(Text::from(message), status))
    }
}

/// `print("manifest 파싱 실패: %s" % e, file=sys.stderr)` for the exception `yaml.safe_load(open(...))` raised.
fn parse_failure(failure: LoadFailure) -> Result<Answer, Unsupported> {
    let text = match failure {
        LoadFailure::Os { error, filename } => {
            os_error_message(&error, filename.as_os_str().as_bytes())
        }
        LoadFailure::Yaml(error) => error.to_string(),
        LoadFailure::EmbeddedNull => {
            return Err(Unsupported {
                boundary: "manifest_path_not_openable_text",
                detail: "an argument-derived path cannot be a non-path or contain a NUL"
                    .to_string(),
            })
        }
    };
    Ok(Answer::message(
        Text::from(format!("manifest 파싱 실패: {text}")),
        EXIT_USAGE,
    ))
}
