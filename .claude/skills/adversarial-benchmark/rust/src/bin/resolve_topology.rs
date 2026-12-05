use agent_runtime_support::json::wire::Text;
use std::io::{stderr, stdin, stdout};
use std::os::unix::ffi::OsStrExt;
use std::process::ExitCode;
use sweep_stop::cli::{on_large_stack, Streams};
use sweep_stop::resolve_topology_cli::run;
use sweep_stop::stdout::StdoutProfile;

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let args: Vec<_> = args
        .iter()
        .map(|arg| Text::from_os_bytes(arg.as_bytes()))
        .collect();
    // Deeply nested JSON documents recurse far; the whole run is on a large stack so output order stays that of one thread.
    let status = on_large_stack(move || {
        let (mut input, mut output, mut errors) =
            (stdin().lock(), stdout().lock(), stderr().lock());
        run(
            &args,
            &mut Streams::new(
                &mut input,
                &mut output,
                &mut errors,
                StdoutProfile::of_process(),
            ),
        )
    });
    ExitCode::from(u8::try_from(status).unwrap_or(1))
}
