use sweep_stop::wire_text::{WireText, os_text};
use std::io::{stderr, stdin, stdout};
use std::os::unix::ffi::OsStrExt;
use std::process::ExitCode;
use sweep_stop::bench_preset_api_cli::run;
use sweep_stop::bench_preset_cli::Runtime;
use sweep_stop::cli::Streams;
use sweep_stop::stdout::StdoutProfile;

fn main() -> ExitCode {
    // Python decodes argv with `surrogateescape`; so do we, so odd bytes in arguments stay representable.
    let args: Vec<WireText> = std::env::args_os()
        .skip(1)
        .map(|arg| os_text(arg.as_bytes()))
        .collect();
    let runtime = Runtime::from_environment();
    let (mut input, mut output, mut errors) = (stdin().lock(), stdout().lock(), stderr().lock());
    let status = run(
        &args,
        &runtime,
        &mut Streams::new(
            &mut input,
            &mut output,
            &mut errors,
            StdoutProfile::of_process(),
        ),
    );
    ExitCode::from(u8::try_from(status).unwrap_or(1))
}
