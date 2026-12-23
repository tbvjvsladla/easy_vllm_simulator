//! Private native helper of the topology resolution (see `sweep_stop::topology_parity_run` for the interface).

use std::io::{stderr, stdin, stdout};
use std::process::ExitCode;
use sweep_stop::cli::Streams;
use sweep_stop::stdout::StdoutProfile;
use sweep_stop::topology_parity_run::run;

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let env = |name: &str| std::env::var_os(name);
    let (mut input, mut output, mut errors) = (stdin().lock(), stdout().lock(), stderr().lock());
    let status = run(
        args,
        &mut Streams::new(
            &mut input,
            &mut output,
            &mut errors,
            StdoutProfile::of_process(),
        ),
        &env,
    );
    ExitCode::from(u8::try_from(status).unwrap_or(1))
}
