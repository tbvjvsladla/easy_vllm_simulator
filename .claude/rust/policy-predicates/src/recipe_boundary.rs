//! Adapt the recipe runtime’s existing callback and CLI types at the crate boundary.

use crate::support::{repo_root, Fail, R};
use agent_runtime_support::decimal::BigInt;
use agent_runtime_support::json::wire::Record;
use agent_runtime_support::serde_json::Value;
use agent_runtime_support::text::{CodePointString, Failure};
use recipe_runtime::cleanup_docker::{self as cd, CleanupConsole, Done, Thrown, World};
use recipe_runtime::escalation::Raised;
use recipe_runtime::memory::{
    self as mem, DropSystem, HelperRequest, HelperRun, Host, LogChoice, Provider,
};
use recipe_runtime::memory_cli::{self, CliHost};
use recipe_runtime::model_cli::Streams;
use recipe_runtime::operation_record::Members;
use recipe_runtime::pyexpr::Res;
use recipe_runtime::transform_cli::Console;
use std::path::Path;

fn recipe_failure(f: Failure) -> Fail {
    Fail::new(f.class, f.message.to_utf8().unwrap_or_default())
}

fn thrown(t: &Thrown) -> Fail {
    Fail::new(
        "OwnerException",
        format!(
            "{}: {}",
            t.raised.class,
            t.raised.message.to_utf8().unwrap_or_default()
        ),
    )
}

fn legacy_text(s: &str) -> CodePointString {
    CodePointString::new(s)
}

fn utf8_or_empty(v: &CodePointString) -> String {
    v.to_utf8().unwrap_or_default()
}

fn legacy_repo_root() -> CodePointString {
    CodePointString::new(&repo_root().to_string_lossy())
}

// the pre-load RAM gate host

/// `os.path.exists(DROP_HELPER)` for a (possibly redirected) helper path; the run is never reached for a missing one.
struct HelperAt(String);

impl DropSystem for HelperAt {
    fn helper_exists(&mut self) -> bool {
        Path::new(&self.0).exists()
    }
    fn run_helper(&mut self, _request: &HelperRequest) -> HelperRun {
        HelperRun::Failed
    }
}

/// The gate's machine with `mem_available_mib` replaced (the original's `lambda: N`), the drop helper redirected, and
/// every write captured.
pub(crate) struct GateHost {
    mem: Option<i64>,
    helper: String,
    pub(crate) stderr: String,
    stdout: String,
}

impl GateHost {
    pub(crate) fn new(mem: Option<i64>, helper: &str) -> Self {
        GateHost {
            mem,
            helper: helper.to_string(),
            stderr: String::new(),
            stdout: String::new(),
        }
    }
}

impl Provider for GateHost {
    fn mem_available_mib(&mut self) -> Res<agent_runtime_support::json::wire::Record> {
        match self.mem {
            Some(m) => Ok(recipe_runtime::operation_record::integer(m)),
            // the unpatched original: the real /proc/meminfo
            None => mem::mem_available_mib(&mut recipe_runtime::memory_system::FileMeminfo::new(
                CodePointString::new(mem::MEMINFO_PATH),
            )),
        }
    }
    fn try_drop_caches(&mut self) -> Res<bool> {
        Ok(mem::try_drop_caches(&mut HelperAt(self.helper.clone())))
    }
}

impl Host for GateHost {
    fn write_stderr(&mut self, text: &CodePointString) -> Res<()> {
        self.stderr.push_str(&utf8_or_empty(text));
        Ok(())
    }
    fn call_log(&mut self, _message: &CodePointString) -> Res<()> {
        Err(Failure::new("RuntimeError", "no callable log"))
    }
}

impl CliHost for GateHost {
    fn write_stdout(&mut self, text: &CodePointString) {
        self.stdout.push_str(&utf8_or_empty(text));
    }
    fn parser_error(&mut self, usage: &CodePointString, message: &CodePointString) {
        self.stderr.push_str(&utf8_or_empty(usage));
        self.stderr.push_str(&utf8_or_empty(message));
    }
    fn parser_help(&mut self, help: &CodePointString) {
        self.stdout.push_str(&utf8_or_empty(help));
    }
}

// cleanup_docker

/// The cleanup's console: every write captured, parser sinks captured, no stdin.
#[derive(Default)]
struct Capture {
    out: String,
    err: String,
}

impl Console for Capture {
    fn print_stderr(&mut self, text: &CodePointString) -> Res<()> {
        self.err.push_str(&utf8_or_empty(text));
        Ok(())
    }
    fn write_stdout(&mut self, text: &CodePointString) {
        self.out.push_str(&utf8_or_empty(text));
    }
    fn parser_error(&mut self, usage: &CodePointString, message: &CodePointString) {
        self.err.push_str(&utf8_or_empty(usage));
        self.err.push_str(&utf8_or_empty(message));
    }
    fn parser_help(&mut self, help: &CodePointString) {
        self.out.push_str(&utf8_or_empty(help));
    }
    fn write_uncaught(&mut self, text: &CodePointString) {
        self.err.push_str(&utf8_or_empty(text));
    }
    fn read_stdin(&mut self) -> Result<CodePointString, Raised> {
        Ok(CodePointString::default())
    }
}

impl CleanupConsole for Capture {
    fn out(&mut self, text: &CodePointString) -> Done<()> {
        self.out.push_str(&utf8_or_empty(text));
        Ok(())
    }
    fn err(&mut self, text: &CodePointString) -> Done<()> {
        self.err.push_str(&utf8_or_empty(text));
        Ok(())
    }
}

pub(crate) fn budget(
    gpu_model: &str,
    target_gmu: f64,
    per_card: Option<f64>,
) -> R<(f64, f64, String)> {
    let mut streams = Streams::default();
    let per = per_card.map_or(Value::Null, Value::from);
    recipe_runtime::recipe_cmd::resolve_target_gpu_budget(
        &mut streams,
        &Value::from(gpu_model),
        &Value::from(target_gmu),
        &per,
        &legacy_repo_root(),
    )
    .map_err(|d| {
        Fail::new(
            "SystemExit",
            format!("{}: {}", d.code, utf8_or_empty(&d.text)),
        )
    })
}

impl GateHost {
    pub(crate) fn measure(
        &mut self,
        checkpoint_bytes: Option<i64>,
        tp: i64,
        floor_mib: i64,
        try_drop: bool,
    ) -> R<mem::GateReport<Option<BigInt>>> {
        mem::gate_integers(
            self,
            checkpoint_bytes.map(BigInt::from).as_ref(),
            tp.into(),
            floor_mib.into(),
            try_drop,
            &LogChoice::Default,
        )
        .map_err(recipe_failure)
    }

    pub(crate) fn run_cli(&mut self, skill_root: &Path, argv: &[&str]) -> R<i32> {
        let args: Vec<_> = argv.iter().map(|arg| legacy_text(arg)).collect();
        memory_cli::execute(
            self,
            &legacy_text(&skill_root.to_string_lossy()),
            &args,
            Some("80"),
        )
        .map_err(recipe_failure)
    }
}

pub(crate) fn drop_caches_available(path: &str) -> bool {
    mem::try_drop_caches(&mut HelperAt(path.to_owned()))
}

pub(crate) fn preserves_image(repo: &Path, image: &str) -> R<bool> {
    let mut console = Capture::default();
    cd::preserve_set(
        &mut World {
            console: &mut console,
            tracing: false,
        },
        &legacy_text(&repo.to_string_lossy()),
        true,
    )
    .map(|images| images.contains(&legacy_text(image)))
    .map_err(|error| thrown(&error))
}

pub(crate) fn cleanup_report(repo: &Path) -> R<String> {
    let mut console = Capture::default();
    cd::main(
        &mut World {
            console: &mut console,
            tracing: false,
        },
        Ok(&legacy_text(&repo.to_string_lossy())),
        &[legacy_text("cleanup_docker.sh")],
        true,
        Some("80"),
    )
    .map_err(|error| thrown(&error))?;
    Ok(console.out)
}

pub(crate) fn config_precision(config: &Value) -> R<String> {
    recipe_runtime::model_card::config_precision_value(config)
        .map(|value| utf8_or_empty(&value))
        .map_err(recipe_failure)
}

pub(crate) fn external_vram(repo: &Record, fetch: impl Fn(&Record) -> Record) -> R<Members> {
    recipe_runtime::model_card::crosscheck_external_vram(
        &Record::Null,
        repo,
        &Record::Float(0.05),
        &|request| Ok(fetch(request)),
    )
    .map_err(recipe_failure)
}

pub(crate) fn build_yaml(value: &Value) -> R<String> {
    recipe_runtime::recipe_set::build_yaml_value("/app/models/org/model", "org/model", value, 8000)
        .map(|value| utf8_or_empty(&value))
        .map_err(recipe_failure)
}

pub(crate) fn lookup_gpu_spec(model: &str) -> (Option<f64>, Option<bool>) {
    recipe_runtime::recipe_cmd::lookup_gpu_spec(model, &legacy_repo_root())
}

pub(crate) fn recipe_status(skill_root: &Path, argv: &[String]) -> i32 {
    let args: Vec<_> = argv.iter().map(|arg| legacy_text(arg)).collect();
    recipe_runtime::recipe_cmd::recipe_main(
        &args,
        None,
        &legacy_text(&skill_root.to_string_lossy()),
    )
    .status
}
