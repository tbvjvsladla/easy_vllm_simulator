use agent_runtime_support::{json, serde_json::Value};
use rustix::process::{kill_process, set_dumpable_behavior, DumpableBehavior, Pid, Signal};
use std::io::{self, Read};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crate::guidellm::Failure;

fn configuration_error(message: &str) -> Failure {
    Failure::new("NativeGuideLlmError", message)
}

pub(crate) fn executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;

    path.is_absolute()
        && path
            .symlink_metadata()
            .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
}

static CANCELLED: AtomicBool = AtomicBool::new(false);

extern "C" fn cancel(_signal: i32) {
    CANCELLED.store(true, Ordering::Relaxed);
}

fn install_cancel_handlers() -> io::Result<()> {
    for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP, libc::SIGQUIT] {
        // SAFETY: The handler has the signal ABI and only writes a lock-free atomic.
        if unsafe { libc::signal(signal, cancel as *const () as libc::sighandler_t) }
            == libc::SIG_ERR
        {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

fn measurement_outcome(
    status: ExitStatus,
    bytes: &[u8],
    budget_mib: u64,
) -> Result<Option<Value>, String> {
    if status.success() && bytes.is_empty() {
        return Ok(None);
    }
    let ordinary = || format!("native GuideLLM measurement failed ({status})");
    let code = status
        .code()
        .filter(|code| *code > 0)
        .ok_or_else(ordinary)?;
    let outcome: Value = json::from_str_unique(std::str::from_utf8(bytes).map_err(|_| ordinary())?)
        .map_err(|_| ordinary())?;
    let unit = outcome["unit"]
        .as_str()
        .and_then(|unit| unit.strip_prefix("evs_guidellm_"))
        .and_then(|unit| unit.strip_suffix(".service"));
    let advanced = |before: &str, after: &str| {
        outcome[before]
            .as_u64()
            .zip(outcome[after].as_u64())
            .is_some_and(|(before, after)| after > before)
    };
    if outcome["source"] != "guidellm_host_supervisor/cgroup-v2-memory.events.local"
        || !unit.is_some_and(|id| id.len() == 32 && id.bytes().all(|byte| byte.is_ascii_hexdigit()))
        || outcome["payload_exit_status"] != code
        || outcome["memory_max_bytes"].as_u64() != budget_mib.checked_mul(1024 * 1024)
        || outcome["memory_swap_max_bytes"].as_u64() != Some(0)
        || !advanced("oom_before", "oom_after")
        || !advanced("oom_kill_before", "oom_kill_after")
    {
        return Err(ordinary());
    }
    Ok(Some(outcome))
}

pub(crate) struct Runner {
    supervisor: PathBuf,
    client: PathBuf,
    work_dir: PathBuf,
    budget_mib: u64,
    version: String,
}

impl Runner {
    pub(crate) fn from_env() -> Result<Self, Failure> {
        let required = |name| {
            std::env::var_os(name)
                .filter(|value| !value.is_empty())
                .ok_or_else(|| {
                    configuration_error(&format!("required benchmark input {name} is missing"))
                })
        };
        let supervisor = PathBuf::from(required("NATIVE_GUIDELLM_RUNNER")?);
        let client = PathBuf::from(required("NATIVE_GUIDELLM_CLIENT")?);
        let work_dir = PathBuf::from(required("NATIVE_GUIDELLM_WORK_DIR")?);
        let budget_mib = required("NATIVE_GUIDELLM_BUDGET_MIB")?
            .to_str()
            .and_then(|value| value.parse::<u64>().ok())
            .filter(|value| *value > 0)
            .ok_or_else(|| configuration_error("invalid native GuideLLM memory budget"))?;
        let installation = crate::native_guidellm_install::installed(&client, &supervisor, "")
            .map_err(|error| configuration_error(&error))?;
        if !work_dir.is_absolute()
            || std::fs::canonicalize(&work_dir).ok().as_ref() != Some(&work_dir)
            || !work_dir.symlink_metadata().is_ok_and(|meta| {
                meta.is_dir()
                    && meta.uid() == rustix::process::geteuid().as_raw()
                    && meta.mode() & 0o777 == 0o700
            })
        {
            return Err(configuration_error(
                "Native GuideLLM requires a private owned workspace",
            ));
        }
        Ok(Self {
            supervisor: installation.supervisor,
            client: installation.client,
            work_dir,
            budget_mib,
            version: installation.version,
        })
    }

    pub(crate) fn client(&self) -> &Path {
        &self.client
    }

    pub(crate) fn work_dir(&self) -> &Path {
        &self.work_dir
    }

    pub(crate) fn version(&self) -> &str {
        &self.version
    }

    pub(crate) fn budget_mib(&self) -> u64 {
        self.budget_mib
    }

    pub(crate) fn supervisor(&self) -> &Path {
        &self.supervisor
    }

    // The provisioned supervisor enforces the aggregate memory cap, zero swap, network mode,
    // timeout and teardown of its own process tree. Both phases go through it.
    pub(crate) fn command(&self, network: &str, timeout: Option<&str>, program: &Path) -> Command {
        self.supervised(false, network, timeout, program)
    }

    fn supervised(
        &self,
        observe_local_oom: bool,
        network: &str,
        timeout: Option<&str>,
        program: &Path,
    ) -> Command {
        let mut command = Command::new(&self.supervisor);
        if observe_local_oom {
            command.arg("--observe-local-oom");
        }
        command.args([
            "--memory-mib",
            &self.budget_mib.to_string(),
            "--network",
            network,
        ]);
        if let Some(seconds) = timeout {
            command.args(["--timeout-s", seconds]);
        }
        command
            .arg("--")
            .arg(program)
            .current_dir(&self.work_dir)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("LANG", "C.UTF-8")
            .env("TMPDIR", &self.work_dir)
            .env("XDG_CACHE_HOME", self.work_dir.join(".cache"))
            .env("HF_HOME", self.work_dir.join(".cache/huggingface"))
            .env("HF_HUB_OFFLINE", "1")
            .env("HF_DATASETS_OFFLINE", "1")
            .env("TRANSFORMERS_OFFLINE", "1")
            .env("PYTHONNOUSERSITE", "1")
            .env("PYTHONDONTWRITEBYTECODE", "1")
            .env("PYTHONSAFEPATH", "1")
            .stdin(Stdio::null());
        command
    }

    pub(crate) fn measure(&self, args: &[std::ffi::OsString]) -> Result<Option<Value>, String> {
        self.measure_command(
            self.supervised(true, "host", None, self.client())
                .args(args),
        )
    }

    fn measure_command(&self, command: &mut Command) -> Result<Option<Value>, String> {
        let mut run = || -> io::Result<(ExitStatus, Vec<u8>)> {
            install_cancel_handlers()?;
            set_dumpable_behavior(DumpableBehavior::NotDumpable)?;
            if CANCELLED.load(Ordering::Relaxed) {
                return Err(io::Error::new(
                    io::ErrorKind::Interrupted,
                    "measurement cancelled",
                ));
            }
            let mut supervisor = command.stdout(Stdio::piped()).spawn()?;
            let mut signalled = false;
            let status = loop {
                if let Some(status) = supervisor.try_wait()? {
                    break status;
                }
                if CANCELLED.load(Ordering::Relaxed) && !signalled {
                    // The direct child remains unreaped here, so its PID still belongs to this launch.
                    match kill_process(Pid::from_child(&supervisor), Signal::TERM) {
                        Ok(()) | Err(rustix::io::Errno::SRCH) => (),
                        Err(error) => return Err(error.into()),
                    }
                    signalled = true;
                }
                std::thread::sleep(Duration::from_millis(25));
            };
            let mut report = Vec::new();
            supervisor
                .stdout
                .take()
                .expect("piped supervisor outcome")
                .take(4097)
                .read_to_end(&mut report)?;
            if CANCELLED.load(Ordering::Relaxed) || report.len() > 4096 {
                return Err(io::Error::other(
                    "measurement outcome was cancelled or invalid",
                ));
            }
            Ok((status, report))
        };
        let (status, report) =
            run().map_err(|e| format!("cannot confirm the Native GuideLLM measurement: {e}"))?;
        measurement_outcome(status, &report, self.budget_mib)
    }

    pub(crate) fn installed_version(&self) -> Result<String, Failure> {
        let bin = self
            .client
            .parent()
            .expect("absolute executable path has a parent");
        let python = bin.join("python");
        // Venvs may symlink Python to the base interpreter. Probe the local distribution and
        // require its installation record to own the exact console script we will execute.
        let output = self
            .command("none", Some("30"), &python)
            .args([
                "-I",
                "-B",
                "-c",
                r#"
from importlib.metadata import distribution
from pathlib import Path
import sys

client = Path(sys.argv[1])
prefix = Path(sys.prefix).resolve()
dist = distribution("guidellm")
if (sys.prefix == sys.base_prefix or client.parent.resolve() != prefix / "bin"
    or not Path(dist.locate_file("")).resolve().is_relative_to(prefix)
    or not any(entry.group == "console_scripts" and entry.name == client.name
               for entry in dist.entry_points)
    or not any(Path(dist.locate_file(path)).resolve() == client.resolve()
               for path in (dist.files or ()))):
    sys.exit("GuideLLM executable is unowned by the selected venv distribution")
print(dist.version)
"#,
            ])
            .arg(&self.client)
            .stderr(Stdio::inherit())
            .output()
            .map_err(|error| {
                configuration_error(&format!("cannot probe GuideLLM venv: {error}"))
            })?;
        if !output.status.success() {
            return Err(configuration_error(&format!(
                "GuideLLM venv version probe failed ({})",
                output.status
            )));
        }
        String::from_utf8(output.stdout)
            .map(|text| text.trim_end().to_owned())
            .map_err(|error| {
                configuration_error(&format!("invalid GuideLLM version output: {error}"))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::process::ExitStatusExt;

    #[test]
    fn ordinary_and_malformed_outcomes_cannot_claim_local_cgroup_exhaustion() {
        let failed = ExitStatus::from_raw(8 << 8);
        let mut proof = agent_runtime_support::serde_json::json!({
            "source": "guidellm_host_supervisor/cgroup-v2-memory.events.local",
            "unit": format!("evs_guidellm_{}.service", "a".repeat(32)),
            "memory_max_bytes": 256 * 1024 * 1024,
            "memory_swap_max_bytes": 0,
            "payload_exit_status": 8,
            "oom_before": 0, "oom_after": 1, "oom_kill_before": 0, "oom_kill_after": 1,
        });
        assert!(measurement_outcome(failed, b"", 256).is_err());
        assert!(measurement_outcome(failed, b"out of memory", 256).is_err());
        assert!(
            measurement_outcome(failed, proof.to_string().as_bytes(), 256)
                .unwrap()
                .is_some()
        );
        assert!(measurement_outcome(failed, proof.to_string().as_bytes(), 257).is_err());
        assert!(
            measurement_outcome(ExitStatus::from_raw(0), proof.to_string().as_bytes(), 256)
                .is_err()
        );
        proof["oom_after"] = agent_runtime_support::serde_json::json!(0);
        assert!(measurement_outcome(failed, proof.to_string().as_bytes(), 256).is_err());
    }

    #[test]
    fn only_the_owned_supervisor_output_pipe_passes_a_resource_outcome() {
        let runner = Runner {
            supervisor: PathBuf::new(),
            client: PathBuf::new(),
            work_dir: std::env::temp_dir(),
            budget_mib: 256,
            version: "fixture".into(),
        };
        let report = agent_runtime_support::serde_json::json!({
            "source": "guidellm_host_supervisor/cgroup-v2-memory.events.local",
            "unit": format!("evs_guidellm_{}.service", "a".repeat(32)),
            "memory_max_bytes": 256 * 1024 * 1024,
            "memory_swap_max_bytes": 0,
            "payload_exit_status": 8,
            "oom_before": 0, "oom_after": 1, "oom_kill_before": 0, "oom_kill_after": 1,
        })
        .to_string();
        let run = |script: &str| {
            runner.measure_command(Command::new("/bin/sh").env_clear().args([
                "-c",
                script,
                "fixture-supervisor",
                &report,
            ]))
        };
        assert!(run("printf '%s' \"$1\" >&2; exit 8").is_err());
        assert!(run("printf '%s' \"$1\"; exit 8").unwrap().is_some());
        assert_eq!(run("exit 0"), Ok(None));
    }
}
