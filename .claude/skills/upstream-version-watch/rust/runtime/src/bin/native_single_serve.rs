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
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use upstream_runtime::native_multinode::utc;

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

fn now() -> io::Result<String> {
    Ok(utc(SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(io::Error::other)?
        .as_secs_f64()))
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
        print!("READY {ready}");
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

fn run() -> io::Result<()> {
    let args: Vec<_> = env::args().skip(1).collect();
    match args.as_slice() {
        [verb, repo, ..] if verb == "up" => {
            require_install(repo)?;
            launch(&args[1..])
        }
        [verb, repo, ..] if verb == "keep" => {
            require_install(repo)?;
            // SAFETY: setsid creates a session for this process and takes no arguments.
            let result = if unsafe { libc::setsid() } == -1 {
                Err(io::Error::last_os_error())
            } else {
                plan::prepare(&args[1..]).and_then(owner::keep)
            };
            if let Err(error) = result {
                let message = error.to_string().replace(['\r', '\n'], " ");
                writeln!(io::stdout().lock(), "FAIL {message}")?;
            }
            Ok(())
        }
        [verb, repo, cell, id, node, dry] if verb == "down" => {
            require_install(repo)?;
            owner::stop(&fs::canonicalize(repo)?, cell, id, node, dry == "1")?;
            let result = if dry == "1" {
                "DRY-RUN Native target"
            } else {
                "CLEAN"
            };
            println!("{result} config={cell} session={id}");
            Ok(())
        }
        _ => Err(fail(
            "use the normal single_serve_up.sh or single_serve_down.sh entrypoint",
        )),
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("[native-single] {error}");
            ExitCode::from(2)
        }
    }
}
