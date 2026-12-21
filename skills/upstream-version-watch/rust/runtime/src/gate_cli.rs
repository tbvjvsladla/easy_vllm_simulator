//! The argument handling the three serve-gate programs (`budget_preflight`, `check_smoke_model`, `slave_forward`) share: the argparse model of the
//! recipe package (usage, help, error text and exit status 2 as argparse writes them) and the plain output of a command line that is a thin
//! wrapper over a pure computation.

use agent_runtime_support::json::wire::Text;
use num_traits::ToPrimitive;
use recipe_runtime::cliparse::{self, Outcome, Spec, Value};
use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::io::Write;
use std::os::unix::ffi::{OsStrExt, OsStringExt};

pub type Values = BTreeMap<&'static str, Value>;

/// The program name followed by the operating-system arguments.
#[derive(Clone, Copy)]
pub struct Argv<'a>(pub &'a [OsString]);

impl<'a> Argv<'a> {
    pub(crate) fn program_name(self) -> Option<String> {
        self.program_path().map(program_name)
    }

    pub(crate) fn program_path(self) -> Option<&'a OsStr> {
        self.0.first().map(OsString::as_os_str)
    }

    pub(crate) fn parse(self, spec: &Spec, columns: Option<&str>) -> Outcome {
        cliparse::parse(spec, self.0.get(1..).unwrap_or_default(), columns)
    }

    pub(crate) fn parse_excluding(
        self,
        spec: &Spec,
        columns: Option<&str>,
        ignored: &[&str],
    ) -> Outcome {
        let remaining: Vec<_> = self
            .0
            .get(1..)
            .unwrap_or_default()
            .iter()
            .filter(|arg| !arg.to_str().is_some_and(|text| ignored.contains(&text)))
            .cloned()
            .collect();
        cliparse::parse(spec, &remaining, columns)
    }
}

pub(crate) fn record_arg(text: &Text<'_>) -> Result<OsString, String> {
    text.to_os_bytes()
        .map(|bytes| OsString::from_vec(bytes.into_owned()))
        .map_err(|error| error.to_string())
}

/// The caller's program name and arguments as delivered by the operating system.
pub fn process_args() -> (Option<OsString>, Vec<OsString>) {
    let mut all = std::env::args_os();
    let script = all.next();
    (script, all.collect())
}

pub fn columns() -> String {
    recipe_runtime::cliparse::effective_columns(std::env::var("COLUMNS").ok().as_deref())
}

pub(crate) fn compact_help(help: &str) -> String {
    help.replacen("\n\n\n\n", "\n\n", 1)
}

pub(crate) fn program_name(path: &OsStr) -> String {
    let name = path
        .as_bytes()
        .rsplit(|byte| *byte == b'/')
        .next()
        .unwrap_or_default();
    String::from_utf8_lossy(name).into_owned()
}

/// The logical shell entry path printed in process diagnostics.
pub(crate) fn script_path(
    argv0: Option<&OsStr>,
    program: &str,
    qualify_bare_name: bool,
) -> OsString {
    let Some(path) = argv0.filter(|path| program_name(path) == program) else {
        return OsString::from(program);
    };
    let bytes = path.as_bytes();
    if bytes.first() != Some(&b'/') && (qualify_bare_name || bytes.contains(&b'/')) {
        if let Ok(cwd) = std::env::current_dir() {
            let mut absolute = cwd.into_os_string();
            absolute.push("/");
            absolute.push(path);
            return absolute;
        }
    }
    path.to_owned()
}

pub fn write_out(text: &str) {
    let mut out = std::io::stdout().lock();
    let _ = out.write_all(text.as_bytes());
    let _ = out.flush();
}

pub fn write_err(text: &str) {
    let mut err = std::io::stderr().lock();
    let _ = err.write_all(text.as_bytes());
    let _ = err.flush();
}

/// `ap.parse_args()`: the values, or the status argparse ends with after writing its help or its error.
pub fn parse_args(spec: &Spec, args: &[OsString]) -> Result<Values, i32> {
    let columns = columns();
    finish_parse(cliparse::parse(spec, args, Some(&columns)))
}

pub(crate) fn parse_args_with_text_positional(
    spec: &Spec,
    args: &[OsString],
) -> Result<Values, i32> {
    let columns = columns();
    let outcome = cliparse::parse(spec, args, Some(&columns));
    finish_parse(validate_text_positional(outcome, spec, Some(&columns)))
}

fn finish_parse(outcome: Outcome) -> Result<Values, i32> {
    match outcome {
        Outcome::Values(values) => Ok(values),
        Outcome::Exit {
            status,
            stdout,
            stderr,
        } => {
            write_out(&stdout);
            write_err(&stderr.to_string());
            Err(status)
        }
    }
}

pub fn flag(values: &Values, key: &str) -> bool {
    matches!(values.get(key), Some(Value::Flag))
}

pub fn int(values: &Values, key: &str) -> Option<i64> {
    match values.get(key) {
        Some(Value::Int(number)) => number.to_i64(),
        _ => None,
    }
}

pub fn float(values: &Values, key: &str) -> Option<f64> {
    match values.get(key) {
        Some(Value::Float(number)) => Some(*number),
        _ => None,
    }
}

pub fn text(values: &Values, key: &str) -> Option<String> {
    match values.get(key) {
        Some(Value::Utf8(text)) => Some(text.clone()),
        Some(Value::Text(text)) => text.to_str().map(str::to_owned),
        _ => None,
    }
}

pub(crate) fn path(values: &Values, key: &str) -> Option<std::path::PathBuf> {
    match values.get(key) {
        Some(Value::Text(path)) => Some(std::path::PathBuf::from(path)),
        _ => None,
    }
}

/// `repr(float)` for the values these programs print (an ordinary finite number).
pub fn float_repr(number: f64) -> String {
    format!("{number:?}")
}

/// The directory of the skill's `scripts/` that this program stands in for: from the caller's `argv[0]` when a launcher executed it as
/// `<scripts>/<name>.sh` (its own launcher path), otherwise from the executable's own place (`<skill>/rust/runtime/target/release/<bin>`).
pub fn scripts_dir(script: Option<&OsStr>, name: &str) -> std::path::PathBuf {
    use std::path::PathBuf;
    if let Some(path) = script {
        let candidate = PathBuf::from(path);
        if candidate
            .file_name()
            .is_some_and(|file| file == OsStr::new(&format!("{name}.sh")))
        {
            if let Some(parent) = candidate.parent() {
                let parent = if parent.as_os_str().is_empty() {
                    PathBuf::from(".")
                } else {
                    parent.to_path_buf()
                };
                return std::fs::canonicalize(&parent)
                    .map(|p| std::path::absolute(&p).unwrap_or(p))
                    .unwrap_or(parent);
            }
        }
    }
    let exe = std::env::current_exe().unwrap_or_default();
    let mut dir = exe;
    for _ in 0..5 {
        dir.pop();
    }
    dir.join("scripts")
}

pub(crate) fn display_path(path: &std::path::Path) -> String {
    use std::fmt::Write;
    let bytes = path.as_os_str().as_bytes();
    if let Ok(text) = std::str::from_utf8(bytes) {
        return text.to_owned();
    }
    let mut shown = String::new();
    for chunk in bytes.utf8_chunks() {
        shown.push_str(chunk.valid());
        for byte in chunk.invalid() {
            write!(shown, "\\udc{byte:02x}").expect("writing to a String");
        }
    }
    shown
}

pub(crate) fn path_record(path: &std::path::Path) -> agent_runtime_support::json::wire::Record {
    use agent_runtime_support::json::wire::{Record, Text};
    Record::String(Text::from_os_bytes(path.as_os_str().as_bytes()).into_owned())
}

pub(crate) fn validate_text_positional(
    outcome: Outcome,
    spec: &Spec,
    columns: Option<&str>,
) -> Outcome {
    if let (Outcome::Values(values), Some(positional)) = (&outcome, &spec.positional) {
        if matches!(values.get(positional.dest), Some(Value::Text(text)) if text.to_str().is_none())
        {
            return cliparse::exit_with(
                spec,
                cliparse::terminal_width(columns),
                &format!("argument {}: expected UTF-8 text", positional.dest),
            );
        }
    }
    outcome
}
