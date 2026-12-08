use std::io::{stderr, stdin, stdout};
use std::process::ExitCode;
use sweep_stop::cli::{on_large_stack, Streams};
use sweep_stop::stdout::StdoutProfile;
use adversarial_main::turn_budget_cli::{run, Environment};

/// Load-time constructor: records which standard descriptors the CALLER left closed, before Rust's start-up re-opens them as `/dev/null`
/// (`sys.stdout` is `None` in a Python started with descriptor 1 closed, a real stream with `/dev/null`: the difference is observable).
#[used]
#[cfg_attr(target_os = "linux", link_section = ".init_array")]
static RECORD_STANDARD_DESCRIPTORS: extern "C" fn() = record_at_load;

extern "C" fn record_at_load() {
    sweep_stop::startup_descriptors::record_standard_descriptors();
}

fn main() -> ExitCode {
    let environment = Environment::from_process();
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let status = on_large_stack(move || {
        let (mut input, mut output, mut errors) =
            (stdin().lock(), stdout().lock(), stderr().lock());
        run(
            &args,
            &environment,
            &mut Streams::new(&mut input, &mut output, &mut errors, process_profile()),
        )
    });
    ExitCode::from(u8::try_from(status).unwrap_or(1))
}

/// The stdout profile of this process: descriptor 1 as the program sees it now, and `absent` when the caller started it with descriptor 1 closed.
fn process_profile() -> StdoutProfile {
    let mut profile = StdoutProfile::of_process();
    if sweep_stop::startup_descriptors::closed_at_start(1) == Some(true) {
        profile.absent = true;
    }
    profile
}
