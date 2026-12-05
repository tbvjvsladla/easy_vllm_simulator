//! The argument handling the three serve-gate programs (`budget_preflight`, `check_smoke_model`, `slave_forward`) share: the argparse model of the
//! recipe package (usage, help, error text and exit status 2 as argparse writes them) and the plain output of a command line that is a thin
//! wrapper over a pure computation.

use crate::os_text;

use crate::WireText;
use num_traits::ToPrimitive;
use recipe_runtime::cliparse::{self, Outcome, Spec, Value};
use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::io::Write;
use std::os::unix::ffi::{OsStrExt, OsStringExt};

pub type Values = BTreeMap<&'static str, Value>;

/// Arguments from a real process or a call record that can contain escaped surrogates.
#[derive(Clone, Copy)]
pub enum Argv<'a> {
    Process(&'a [OsString]),
    Record(&'a [WireText]),
}

impl Argv<'_> {
    pub(crate) fn program_name(self) -> Option<String> {
        match self {
            Self::Process(args) => args.first().map(|path| program_name(path)),
            Self::Record(args) => args.first().map(crate::main_cmd::basename),
        }
    }

    pub(crate) fn program_text(self) -> Option<WireText> {
        match self {
            Self::Process(args) => args.first().map(|path| option_text(path)),
            Self::Record(args) => args.first().cloned(),
        }
    }

    pub(crate) fn parse(self, spec: &Spec, columns: Option<&str>) -> Outcome {
        match self {
            Self::Process(args) => cliparse::parse(spec, &args[1..], columns),
            Self::Record(args) => parse_wire(spec, &args[1..], columns),
        }
    }

    pub(crate) fn parse_excluding(
        self,
        spec: &Spec,
        columns: Option<&str>,
        ignored: &[&str],
    ) -> Outcome {
        match self {
            Self::Process(args) => {
                let remaining: Vec<_> = args[1..]
                    .iter()
                    .filter(|arg| !arg.to_str().is_some_and(|text| ignored.contains(&text)))
                    .cloned()
                    .collect();
                cliparse::parse(spec, &remaining, columns)
            }
            Self::Record(args) => {
                let remaining: Vec<_> = args[1..]
                    .iter()
                    .filter(|arg| !arg.as_str().is_some_and(|text| ignored.contains(&text)))
                    .cloned()
                    .collect();
                parse_wire(spec, &remaining, columns)
            }
        }
    }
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

fn emit(text: &WireText, stderr: bool) {
    let bytes = text
        .to_os_bytes()
        .unwrap_or_else(|_| text.to_string().into_bytes().into());
    if stderr {
        let _ = std::io::stderr().lock().write_all(&bytes);
    } else {
        let _ = std::io::stdout().lock().write_all(&bytes);
    }
}

/// `ap.parse_args()`: the values, or the status argparse ends with after writing its help or its error.
pub fn parse_args(spec: &Spec, args: &[OsString]) -> Result<Values, i32> {
    let columns = columns();
    match cliparse::parse(spec, args, Some(&columns)) {
        Outcome::Values(values) => Ok(values),
        Outcome::Exit {
            status,
            stdout,
            stderr,
        } => {
            write_out(&stdout);
            emit(&stderr, true);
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

fn parse_wire(spec: &Spec, arguments: &[WireText], columns: Option<&str>) -> Outcome {
    let argv = arguments
        .iter()
        .map(|argument| {
            argument
                .to_os_bytes()
                .map(|bytes| OsString::from_vec(bytes.into_owned()))
        })
        .collect::<Result<Vec<_>, _>>();
    match argv {
        Ok(argv) => cliparse::parse(spec, &argv, columns),
        Err(error) => {
            cliparse::exit_with(spec, cliparse::terminal_width(columns), &error.to_string())
        }
    }
}

pub(crate) fn option_text(text: &OsStr) -> WireText {
    os_text(text.as_bytes())
}
