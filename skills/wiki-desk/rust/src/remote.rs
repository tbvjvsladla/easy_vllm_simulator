//! wiki-desk-v1 client wire and additive remote intake.
use crate::accessor::Ssh;
use crate::cli::Output;
use crate::shelf::Result;
use crate::{json, parse_json, trim};
use agent_runtime_support::serde_json::{self, json};
use base64::alphabet::URL_SAFE;
use base64::engine::{
    general_purpose::URL_SAFE_NO_PAD, DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig,
};
use base64::Engine;
use std::fs;
use std::io::{self, Read};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

mod intake;
pub(crate) use intake::intake;

pub const PROTOCOL_TOKEN: &str = "wiki-desk-v1";
pub const EXIT_NOT_INGESTED: u8 = 4;
const SSH_FAILURE: u8 = 255;
const CONNECT_TIMEOUT_SECONDS: u8 = 10;
const SSH_MAX_BUFFER: usize = 64 * 1024 * 1024;
const RSYNC_MAX_BUFFER: usize = 1024 * 1024;

pub fn encode_argv(argv: &[String]) -> String {
    URL_SAFE_NO_PAD.encode(serde_json::to_vec(argv).expect("string vector is serializable"))
}

pub(crate) fn decode_argv(token: &str) -> Result<Vec<String>> {
    // Buffer's base64url reader accepts both alphabets, skips invalid bytes,
    // stops at the first pad and discards a final incomplete sextet.
    const DECODER: GeneralPurpose = GeneralPurpose::new(
        &URL_SAFE,
        GeneralPurposeConfig::new()
            .with_decode_padding_mode(DecodePaddingMode::RequireNone)
            .with_decode_allow_trailing_bits(true),
    );
    let mut alphabet: Vec<u8> = token
        .bytes()
        .take_while(|&b| b != b'=')
        .filter_map(|b| match b {
            b'+' => Some(b'-'),
            b'/' => Some(b'_'),
            b'-' | b'_' => Some(b),
            b if b.is_ascii_alphanumeric() => Some(b),
            _ => None,
        })
        .collect();
    if alphabet.len() % 4 == 1 {
        alphabet.pop();
    }
    let decode_error = || "argv 해독 실패".to_owned();
    let bytes = DECODER.decode(alphabet).map_err(|_| decode_error())?;
    let value = parse_json(&String::from_utf8_lossy(&bytes)).map_err(|_| decode_error())?;
    let argv: Vec<String> = serde_json::from_value(value)
        .ok()
        .filter(|argv: &Vec<String>| !argv.is_empty())
        .ok_or("argv 는 비어 있지 않은 문자열 배열")?;
    Ok(argv)
}

pub fn ssh_args(ssh: &Ssh) -> Vec<String> {
    [
        "-F".into(),
        "/dev/null".into(),
        "-o".into(),
        "BatchMode=yes".into(),
        "-o".into(),
        "StrictHostKeyChecking=yes".into(),
        "-o".into(),
        format!("UserKnownHostsFile={}", ssh.known_hosts),
        "-o".into(),
        "IdentitiesOnly=yes".into(),
        "-o".into(),
        format!("ConnectTimeout={CONNECT_TIMEOUT_SECONDS}"),
        "-i".into(),
        ssh.identity_file.clone(),
        format!("{}@{}", ssh.user, ssh.host),
    ]
    .into()
}

#[derive(Debug)]
struct Reply {
    status: Option<u8>,
    stdout: String,
    stderr: String,
}

impl Reply {
    fn ssh_status(&self) -> u8 {
        self.status.unwrap_or(SSH_FAILURE)
    }
}

type Run<'a> = dyn FnMut(&str, &[String], Option<&Path>, usize) -> Result<Reply> + 'a;

pub(crate) fn spawn_error(program: &str, error: &io::Error) -> String {
    let name = match error.raw_os_error() {
        Some(libc::ENOENT) => "ENOENT",
        Some(libc::EACCES) => "EACCES",
        Some(libc::EPERM) => "EPERM",
        Some(libc::E2BIG) => "E2BIG",
        Some(libc::ENOEXEC) => "ENOEXEC",
        Some(libc::ENOTDIR) => "ENOTDIR",
        Some(libc::ENOBUFS) => "ENOBUFS",
        _ => return format!("spawnSync {program}: {error}"),
    };
    format!("spawnSync {program} {name}")
}

fn capture(program: &str, args: &[String], cwd: Option<&Path>, max: usize) -> Result<Reply> {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(cwd) = cwd {
        cmd.current_dir(cwd);
    }
    let mut child = cmd.spawn().map_err(|e| spawn_error(program, &e))?;
    let stdout = child.stdout.take().expect("piped stdout");
    let stderr = child.stderr.take().expect("piped stderr");
    let (send, receive) = std::sync::mpsc::channel();
    let streams = std::thread::scope(|scope| {
        let out = send.clone();
        scope.spawn(move || {
            let _ = out.send((0, read_stream(stdout, max)));
        });
        scope.spawn(move || {
            let _ = send.send((1, read_stream(stderr, max)));
        });
        let mut streams = [String::new(), String::new()];
        for (index, result) in receive {
            match result {
                Ok(text) => streams[index] = text,
                Err(error) => {
                    let _ = child.kill();
                    return Err(error);
                }
            }
        }
        Ok(streams)
    });
    let status = child.wait();
    let [stdout, stderr] = streams.map_err(|e| spawn_error(program, &e))?;
    Ok(Reply {
        status: status
            .map_err(|e| spawn_error(program, &e))?
            .code()
            .map(|code| code as u8),
        stdout,
        stderr,
    })
}

fn read_stream(stream: impl Read, max: usize) -> io::Result<String> {
    let mut bytes = Vec::new();
    stream.take(max as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > max {
        return Err(io::Error::from_raw_os_error(libc::ENOBUFS));
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

fn call(ssh: &Ssh, argv: &[String], run: &mut Run<'_>) -> Result<Reply> {
    let mut args = ssh_args(ssh);
    args.push(format!("{PROTOCOL_TOKEN} {}", encode_argv(argv)));
    run("ssh", &args, None, SSH_MAX_BUFFER).map_err(|e| format!("ssh 실행 실패: {e}"))
}

pub fn remote_reason(stderr: &str) -> &str {
    let mut lines = trim(stderr).split('\n').map(trim);
    lines
        .clone()
        .find(|line| {
            line.split_once("Error: ").is_some_and(|(prefix, _)| {
                prefix
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_')
            })
        })
        .or_else(|| lines.next_back())
        .unwrap_or_default()
}

fn tail(stderr: &str) -> String {
    let text: Vec<u16> = trim(stderr).encode_utf16().collect();
    String::from_utf16_lossy(&text[text.len().saturating_sub(2000)..])
}

pub(crate) fn forward(ssh: &Ssh, argv: &[String]) -> Result<Output> {
    forward_with(ssh, argv, &mut capture)
}

fn forward_with(ssh: &Ssh, argv: &[String], run: &mut Run<'_>) -> Result<Output> {
    let reply = call(ssh, argv, run)?;
    let code = reply.ssh_status();
    if code == SSH_FAILURE {
        let body = json!({
            "ok": false, "error": "library-unreachable", "command": argv[0], "stage": "ssh",
            "status": code, "stderr": tail(&reply.stderr)
        });
        return Ok(Output {
            stdout: format!("{}\n", json(&body)),
            stderr: String::new(),
            code: EXIT_NOT_INGESTED,
        });
    }
    Ok(Output {
        stdout: reply.stdout,
        stderr: reply.stderr,
        code,
    })
}

struct TempDir(PathBuf);

impl TempDir {
    fn intake() -> io::Result<Self> {
        let template = std::env::temp_dir().join("wiki-desk-intake-XXXXXX");
        let mut bytes =
            std::ffi::CString::new(template.as_os_str().as_bytes())?.into_bytes_with_nul();
        // mkdtemp replaces the six Xs, creates the private directory and leaves
        // the trailing NUL in this owned buffer.
        if unsafe { libc::mkdtemp(bytes.as_mut_ptr().cast()) }.is_null() {
            return Err(io::Error::last_os_error());
        }
        bytes.pop();
        Ok(Self(std::ffi::OsString::from_vec(bytes).into()))
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod checks;
