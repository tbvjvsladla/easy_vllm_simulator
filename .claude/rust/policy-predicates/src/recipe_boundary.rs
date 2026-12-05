//! In-process hosts for the RAM gate and cleanup predicates.

use crate::support::{repo_root, Fail, R};
use agent_runtime_support::decimal::BigInt;
use agent_runtime_support::json::wire::Text;
use recipe_runtime::cleanup_docker::{self as cd, CleanupConsole, Done, Thrown, World};
use recipe_runtime::error::{Error, ErrorKind};
use recipe_runtime::escalation::Raised;
use recipe_runtime::memory::{
    self as mem, DropSystem, HelperRequest, HelperRun, Host, LogChoice, Provider,
};
use recipe_runtime::memory_cli::{self, CliHost};
use recipe_runtime::model_cli::Streams;
use recipe_runtime::pyexpr::Res;
use recipe_runtime::transform_cli::Console;
use std::path::Path;

impl From<Error> for Fail {
    fn from(error: Error) -> Self {
        Fail::new(error.class(), error.message().into_owned())
    }
}

fn thrown(t: &Thrown) -> Fail {
    Fail::new(
        "OwnerException",
        format!("{}: {}", t.raised.class(), t.raised.message),
    )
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
                mem::MEMINFO_PATH,
            )),
        }
    }
    fn try_drop_caches(&mut self) -> Res<bool> {
        Ok(mem::try_drop_caches(&mut HelperAt(self.helper.clone())))
    }
}

impl Host for GateHost {
    fn write_stderr(&mut self, text: &str) -> Res<()> {
        self.stderr.push_str(text);
        Ok(())
    }
    fn call_log(&mut self, _message: &str) -> Res<()> {
        Err(Error::new(ErrorKind::Runtime, "no callable log"))
    }
}

impl CliHost for GateHost {
    fn write_stdout(&mut self, text: &str) {
        self.stdout.push_str(text);
    }
    fn parser_error(&mut self, usage: &Text<'static>, message: &Text<'static>) {
        self.stderr.push_str(usage.as_str().unwrap_or_default());
        self.stderr.push_str(message.as_str().unwrap_or_default());
    }
    fn parser_help(&mut self, help: &str) {
        self.stdout.push_str(help);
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
    fn print_stderr(&mut self, text: &Text<'static>) -> Res<()> {
        self.err.push_str(text.as_str().unwrap_or_default());
        Ok(())
    }
    fn write_stdout(&mut self, text: &Text<'static>) {
        self.out.push_str(text.as_str().unwrap_or_default());
    }
    fn parser_error(&mut self, usage: &Text<'static>, message: &Text<'static>) {
        self.err.push_str(usage.as_str().unwrap_or_default());
        self.err.push_str(message.as_str().unwrap_or_default());
    }
    fn parser_help(&mut self, help: &Text<'static>) {
        self.out.push_str(help.as_str().unwrap_or_default());
    }
    fn write_uncaught(&mut self, text: &Text<'static>) {
        self.err.push_str(text.as_str().unwrap_or_default());
    }
    fn read_stdin(&mut self) -> Result<Text<'static>, Raised> {
        Ok(Text::default())
    }
}

impl CleanupConsole for Capture {
    fn out(&mut self, text: &Text<'static>) -> Done<()> {
        self.out.push_str(text.as_str().unwrap_or_default());
        Ok(())
    }
    fn err(&mut self, text: &Text<'static>) -> Done<()> {
        self.err.push_str(text.as_str().unwrap_or_default());
        Ok(())
    }
}

pub(crate) fn budget(
    gpu_model: &str,
    target_gmu: f64,
    per_card: Option<f64>,
) -> R<(f64, f64, String)> {
    let mut streams = Streams::default();
    recipe_runtime::recipe_cmd::resolve_target_gpu_budget(
        &mut streams,
        gpu_model,
        target_gmu,
        per_card,
        &repo_root(),
    )
    .map_err(|d| Fail::new("SystemExit", format!("{}: {}", d.code, d.text)))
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
        .map_err(Fail::from)
    }

    pub(crate) fn run_cli(&mut self, skill_root: &Path, argv: &[&str]) -> R<i32> {
        let args: Vec<_> = argv.iter().copied().map(std::ffi::OsString::from).collect();
        memory_cli::execute(self, skill_root, &args, Some("80")).map_err(Fail::from)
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
        repo,
        true,
    )
    .map(|images| images.contains(image))
    .map_err(|error| thrown(&error))
}

pub(crate) fn cleanup_report(repo: &Path) -> R<String> {
    let mut console = Capture::default();
    cd::main(
        &mut World {
            console: &mut console,
            tracing: false,
        },
        Ok(repo),
        &["cleanup_docker.sh".into()],
        true,
        Some("80"),
    )
    .map_err(|error| thrown(&error))?;
    Ok(console.out)
}
