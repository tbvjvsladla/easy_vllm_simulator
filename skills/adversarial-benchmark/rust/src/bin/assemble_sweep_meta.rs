use std::io::{stderr, stdin, stdout};
use std::process::ExitCode;
use sweep_stop::argv::text_cli_args;
use sweep_stop::assemble_sweep_meta_cli::run;
use sweep_stop::cli::{on_large_stack, Streams};
use sweep_stop::stdout::StdoutProfile;

fn main() -> ExitCode {
    let args = match text_cli_args() {
        Ok(args) => args,
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::from(2);
        }
    };
    // The sidecars are JSON documents of any nesting; the whole run is on a large stack, as for the other programs.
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
