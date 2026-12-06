//! Single-node Native launcher and durable owner of the D30 stdin lease.
#[path = "native_single_serve/owner.rs"]
mod owner;
#[path = "native_single_serve/plan.rs"]
mod plan;

use agent_runtime_support::{json, serde_json::Value};
use role_contract::native_install;
use std::{
    env, fs,
    io::{self, BufRead, BufReader, ErrorKind, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    process::{Command, ExitCode, Output, Stdio},
    time::Duration,
};

const ROOT: &str = ".claude/runtime/native-serving/single";
const SCRIPTS: &str = ".claude/skills/upstream-version-watch/scripts";
const BIN: &str = ".claude/skills/upstream-version-watch/rust/runtime/target/release";
const TERRA: &str = ".claude/skills/terraforming_node/scripts";
const PATH: &str = "/usr/bin:/bin";

fn fail(text: impl Into<String>) -> io::Error {
    io::Error::other(text.into())
}

fn need(ok: bool, text: &str) -> io::Result<()> {
    if ok {
        Ok(())
    } else {
        Err(fail(text))
    }
}

fn slug(value: &str) -> bool {
    value.len() <= 64
        && value
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

fn run_id(value: &str) -> bool {
    value.strip_prefix("native-").is_some_and(|id| {
        id.len() == 36
            && id.bytes().enumerate().all(|(i, b)| {
                if [8, 13, 18, 23].contains(&i) {
                    b == b'-'
                } else {
                    b.is_ascii_hexdigit()
                }
            })
    })
}

fn new_id() -> io::Result<String> {
    let id = format!(
        "native-{}",
        fs::read_to_string("/proc/sys/kernel/random/uuid")?.trim()
    );
    need(run_id(&id), "kernel did not supply a valid run ID")?;
    Ok(id)
}

fn boot() -> io::Result<String> {
    Ok(fs::read_to_string("/proc/sys/kernel/random/boot_id")?
        .trim()
        .to_string())
}

fn recorded_utc(repo: &Path) -> io::Result<String> {
    let output = checked(
        "upstream blackbox record time",
        shell(&repo.join(SCRIPTS).join("single_serve_up.sh"))
            .arg("--native-recorded-utc")
            .output()?,
    )?;
    let timestamp = std::str::from_utf8(&output).map_err(io::Error::other)?;
    Ok(timestamp.trim_end().to_owned())
}

fn field<'a>(doc: &'a Value, key: &str) -> io::Result<&'a str> {
    doc[key]
        .as_str()
        .filter(|s| !s.is_empty() && !s.contains(['\t', '\r', '\n', '\0']))
        .ok_or_else(|| fail(format!("invalid or missing {key}")))
}

fn read_json(path: &Path) -> io::Result<Value> {
    parse_json(&fs::read(path)?)
}

fn parse_json(bytes: &[u8]) -> io::Result<Value> {
    json::from_str_unique(std::str::from_utf8(bytes).map_err(io::Error::other)?)
        .map_err(io::Error::other)
}

fn present(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

fn uid() -> u32 {
    // SAFETY: geteuid has no arguments.
    unsafe { libc::geteuid() }
}

fn private_file(path: &Path, mode: u32) -> io::Result<fs::File> {
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(path)
}

fn owned_file(path: &Path) -> io::Result<fs::Metadata> {
    let meta = fs::symlink_metadata(path)?;
    need(
        meta.is_file()
            && meta.uid() == uid()
            && meta.mode() & 0o022 == 0
            && fs::canonicalize(path)? == path,
        "path must be an owned regular file",
    )?;
    Ok(meta)
}

fn publish(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let temp = path.with_file_name(new_id()?);
    let mut file = private_file(&temp, 0o600)?;
    let result = (|| {
        file.write_all(bytes)?;
        file.sync_all()?;
        fs::hard_link(&temp, path)?;
        fs::File::open(
            path.parent()
                .ok_or_else(|| fail("missing record directory"))?,
        )?
        .sync_all()
    })();
    let removed = fs::remove_file(&temp);
    result.and(removed)
}

fn command(program: impl AsRef<Path>) -> Command {
    let mut command = Command::new(program.as_ref());
    command
        .env_clear()
        .env("PATH", PATH)
        .env("LANG", "C.UTF-8")
        .stdin(Stdio::null());
    command
}

fn shell(path: &Path) -> Command {
    let mut command = command("/bin/bash");
    command.arg(path);
    command
}

fn checked(label: &str, output: Output) -> io::Result<Vec<u8>> {
    if output.status.success() {
        return Ok(output.stdout);
    }
    Err(fail(format!(
        "{label} failed ({}): {}{}",
        output.status,
        String::from_utf8_lossy(&output.stderr),
        String::from_utf8_lossy(&output.stdout)
    )))
}

fn launch(args: &[String]) -> io::Result<()> {
    let mut child = command(env::current_exe()?)
        .arg("keep")
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut reply = String::new();
    let output = child
        .stdout
        .take()
        .ok_or_else(|| fail("missing startup pipe"))?;
    BufReader::new(output).read_line(&mut reply)?;
    if let Some(ready) = reply.strip_prefix("READY ") {
        write!(io::stdout().lock(), "READY {ready}")?;
        return Ok(());
    }
    drop(child.stdin.take());
    child.wait()?;
    Err(fail(
        reply
            .trim()
            .strip_prefix("FAIL ")
            .unwrap_or("Native owner did not report startup"),
    ))
}

fn require_install(repo: &str) -> io::Result<()> {
    native_install::require_owner(Path::new(repo), &format!("{BIN}/native_single_serve"))
}

#[derive(Debug)]
enum ServeError {
    Usage(&'static str),
    Run(io::Error),
}

impl std::fmt::Display for ServeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Usage(message) => f.write_str(message),
            Self::Run(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for ServeError {}

impl From<io::Error> for ServeError {
    fn from(error: io::Error) -> Self {
        Self::Run(error)
    }
}

impl ServeError {
    fn exit_code(&self) -> ExitCode {
        match self {
            Self::Usage(_) => ExitCode::from(2),
            Self::Run(_) => ExitCode::FAILURE,
        }
    }
}

fn validate_up(args: &[String]) -> Result<(), ServeError> {
    let [_, cell, _, node, ttl, overhead, ready, load, old, decision] = args else {
        return Err(ServeError::Usage("invalid single Native launcher options"));
    };
    let number = |value: &str, min: u64, max: u64| {
        value.parse::<u64>().is_ok_and(|n| (min..=max).contains(&n))
    };
    if !slug(cell)
        || (!node.is_empty() && !slug(node))
        || (!ttl.is_empty() && !number(ttl, 2, i64::MAX as u64))
        || !number(overhead, 0, i64::MAX as u64)
        || !number(ready, 1, 86400)
        || (!load.is_empty() && !number(load, 1, 86400))
        || !((old.is_empty() && decision.is_empty()) || (run_id(old) && slug(decision)))
    {
        return Err(ServeError::Usage(
            "invalid Native cell, node, budget, timeout or resize options",
        ));
    }
    Ok(())
}

fn run(args: &[String]) -> Result<(), ServeError> {
    match args {
        [verb, repo, ..] if verb == "up" || verb == "keep" => {
            validate_up(&args[1..])?;
            require_install(repo)?;
            if verb == "up" {
                return Ok(launch(&args[1..])?);
            }
            // SAFETY: setsid creates a session for this process and takes no arguments.
            let result = if unsafe { libc::setsid() } == -1 {
                Err(io::Error::last_os_error())
            } else {
                plan::prepare(&args[1..]).and_then(owner::keep)
            };
            if let Err(error) = result {
                let message = error.to_string().replace(['\r', '\n'], " ");
                // The startup reader may already have received READY and closed its pipe.
                let _ = writeln!(io::stdout().lock(), "FAIL {message}");
                return Err(error.into());
            }
            Ok(())
        }
        [verb, repo, cell, id, node, dry] if verb == "down" => {
            if !slug(cell)
                || !run_id(id)
                || (!node.is_empty() && !slug(node))
                || !matches!(dry.as_str(), "0" | "1")
            {
                return Err(ServeError::Usage("invalid Native teardown options"));
            }
            require_install(repo)?;
            owner::stop(&fs::canonicalize(repo)?, cell, id, node, dry == "1")?;
            let result = if dry == "1" {
                "DRY-RUN Native target"
            } else {
                "CLEAN"
            };
            writeln!(io::stdout().lock(), "{result} config={cell} session={id}")?;
            Ok(())
        }
        _ => Err(ServeError::Usage(
            "use the normal single_serve_up.sh or single_serve_down.sh entrypoint",
        )),
    }
}

fn main() -> ExitCode {
    let result = env::args_os()
        .skip(1)
        .map(|arg| {
            arg.into_string()
                .map_err(|_| ServeError::Usage("Native arguments must be UTF-8"))
        })
        .collect::<Result<Vec<_>, _>>()
        .and_then(|args| run(&args));
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("[native-single] {error}");
            error.exit_code()
        }
    }
}

#[cfg(test)]
mod exit_tests {
    use super::*;

    #[test]
    fn single_serve_keeps_usage_and_run_failures_distinct() {
        assert_eq!(run(&[]).unwrap_err().exit_code(), ExitCode::from(2));
        let args = ["down", "/missing", "cell", "wrong-id", "", "0"].map(String::from);
        assert_eq!(run(&args).unwrap_err().exit_code(), ExitCode::from(2));
        let args = [
            "down",
            "/missing",
            "cell",
            "native-01234567-89ab-cdef-0123-456789abcdef",
            "",
            "0",
        ]
        .map(String::from);
        assert_eq!(run(&args).unwrap_err().exit_code(), ExitCode::FAILURE);
        assert_eq!(
            ServeError::from(fail("unconfirmed teardown")).exit_code(),
            ExitCode::FAILURE
        );
    }
}
