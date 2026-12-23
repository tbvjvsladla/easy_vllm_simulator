use std::io::{stderr, stdin, stdout};
use std::process::ExitCode;
use sweep_stop::bench_verifier_cli::run_sweep_repeats;
use sweep_stop::cli::{on_large_stack, Streams};
use sweep_stop::stdout::StdoutProfile;

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    // Deeply nested JSON documents recurse far; the whole run is on a large stack so output order stays that of one thread.
    let status = on_large_stack(move || {
        let (mut input, mut output, mut errors) =
            (stdin().lock(), stdout().lock(), stderr().lock());
        run_sweep_repeats(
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
