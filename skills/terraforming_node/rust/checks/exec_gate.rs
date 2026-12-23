//! Shared by the contract checks that write a fake executable and start it in the same process.
//!
//! A child forked while another thread still holds the stub's write descriptor inherits that descriptor until it runs
//! `exec`, so the stub's own `exec` fails with `ETXTBSY` ("Text file busy"). Writing a stub and starting a process are
//! therefore mutually exclusive here: the write takes the gate exclusively, every start takes it shared and releases it
//! once `spawn` has returned (`spawn` returns after the child's `exec`, so no inherited descriptor is left).
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Child, Command, Output, Stdio};
use std::sync::RwLock;

static GATE: RwLock<()> = RwLock::new(());

/// Writes `body` to `path` (parents created) and marks it executable, with no process start in flight.
pub fn write_exec(path: &Path, body: &str) {
    let _exclusive = GATE.write().unwrap_or_else(|e| e.into_inner());
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, body).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// Starts `cmd`; the caller waits for the child outside the gate.
pub fn spawn(cmd: &mut Command) -> Child {
    let _shared = GATE.read().unwrap_or_else(|e| e.into_inner());
    cmd.spawn().unwrap()
}

/// `Command::output` with a gated start: stdin closed, stdout and stderr captured.
pub fn output(cmd: &mut Command) -> Output {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    spawn(cmd).wait_with_output().unwrap()
}
