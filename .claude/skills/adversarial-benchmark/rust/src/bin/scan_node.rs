use std::io::{stderr, stdin, stdout, Write};
use std::os::unix::ffi::OsStrExt;
use std::process::ExitCode;
use sweep_stop::cli::Streams;
use agent_runtime_support::text::CodePointString as PyStr;
use sweep_stop::scan_node_boundary::{LocalClock, StdFiles};
use sweep_stop::scan_node_cli::{
    narrow_env_mode, run as run_cli, StdLocal, World, NARROW_ENV_MODE_FLAG, OWNER_ENV,
};
use sweep_stop::scan_node_host::StdHost;
use sweep_stop::scan_node_selfcheck::report;
use sweep_stop::stdout::StdoutProfile;

/// The scanner command line, including the native P1 self-check and the workspace env-mode command.
fn main() -> ExitCode {
    // `--p1-self-check`: the native P1 rows against the embedded saved raw (the program's own check; no bridge, no Python)
    let only: Vec<std::ffi::OsString> = std::env::args_os().skip(1).take(2).collect();
    if only.len() == 1 && only[0] == "--p1-self-check" {
        let (lines, ok) = report();
        for line in lines {
            let _ = writeln!(stdout(), "[scan_node] {line}");
        }
        return if ok {
            ExitCode::SUCCESS
        } else {
            ExitCode::from(1)
        };
    }
    // `--narrow-env-mode` (plan_26112012 #2): the main workspace's `envs/.env` narrowed to mode & 0o600, the workspace taken from
    // the launcher's owner path; decided before the argparse interface, like `--p1-self-check`.
    if only.len() == 1 && only[0] == NARROW_ENV_MODE_FLAG {
        let owner = std::env::var_os(OWNER_ENV).map(std::path::PathBuf::from);
        let (answer, status) = narrow_env_mode(owner.as_deref());
        let _ = match answer {
            Ok(line) => writeln!(stdout(), "{line}"),
            Err(reason) => writeln!(stderr(), "{reason}"),
        };
        return ExitCode::from(u8::try_from(status).unwrap_or(1));
    }
    let arguments: Vec<PyStr> = std::env::args_os()
        .skip(1)
        .map(|arg| PyStr::from_surrogateescape(arg.as_bytes()))
        .collect();
    let (mut input, mut output, mut errors) = (stdin().lock(), stdout().lock(), stderr().lock());
    let (host, files, clock, local) = (StdHost::direct(), StdFiles, LocalClock, StdLocal);
    let world = World {
        host: &host,
        files: &files,
        clock: &clock,
        local: &local,
    };
    let status = run_cli(
        &arguments,
        &mut Streams::new(
            &mut input,
            &mut output,
            &mut errors,
            StdoutProfile::of_process(),
        ),
        &world,
    );
    ExitCode::from(u8::try_from(status).unwrap_or(1))
}
