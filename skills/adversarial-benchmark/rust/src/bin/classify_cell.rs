use std::io::{stderr, stdin, stdout};
use std::process::ExitCode;
use sweep_stop::classify_cell_cli::run;
use sweep_stop::classify_cell_owner::Owners;
use sweep_stop::cli::Streams;
use sweep_stop::stdout::StdoutProfile;

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let (mut input, mut output, mut errors) = (stdin().lock(), stdout().lock(), stderr().lock());
    let status = run(
        &args,
        &Owners::from_environment(),
        &mut Streams::new(
            &mut input,
            &mut output,
            &mut errors,
            StdoutProfile::of_process(),
        ),
    );
    ExitCode::from(u8::try_from(status).unwrap_or(1))
}
