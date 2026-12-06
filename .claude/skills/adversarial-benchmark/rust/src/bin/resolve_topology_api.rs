use std::io::{stderr, stdin, stdout};
use std::process::ExitCode;
use sweep_stop::argv::text_cli_args;
use sweep_stop::cli::{on_large_stack, Streams};
use sweep_stop::resolve_topology_api::run;
use sweep_stop::stdout::StdoutProfile;

fn main() -> ExitCode {
    let args = match text_cli_args() {
        Ok(args) => args,
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::from(2);
        }
    };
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
