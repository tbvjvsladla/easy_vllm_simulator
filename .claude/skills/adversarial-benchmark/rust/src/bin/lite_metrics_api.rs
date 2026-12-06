use std::io::{stderr, stdin, stdout};
use std::process::ExitCode;
use sweep_stop::argv::text_cli_args;
use sweep_stop::cli::Streams;
use sweep_stop::lite_metrics_api_cli::run;
use sweep_stop::stdout::StdoutProfile;

fn main() -> ExitCode {
    let args = match text_cli_args() {
        Ok(args) => args,
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::from(2);
        }
    };
    let (mut input, mut output, mut errors) = (stdin().lock(), stdout().lock(), stderr().lock());
    let status = run(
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
