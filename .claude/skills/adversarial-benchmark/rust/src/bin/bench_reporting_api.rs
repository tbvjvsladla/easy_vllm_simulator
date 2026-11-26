use std::io::{stderr, stdin, stdout};
use std::process::ExitCode;
use sweep_stop::bench_reporting_api::run_os;
use sweep_stop::cli::Streams;
use sweep_stop::stdout::StdoutProfile;

fn main() -> ExitCode {
    let args = std::env::args_os().skip(1).collect::<Vec<_>>();
    let (mut input, mut output, mut errors) = (stdin().lock(), stdout().lock(), stderr().lock());
    let status = run_os(
        &args,
        &mut Streams::new(
            &mut input,
            &mut output,
            &mut errors,
            StdoutProfile::of_process(),
        ),
    );
    ExitCode::from(u8::try_from(status).unwrap_or(1))
}
