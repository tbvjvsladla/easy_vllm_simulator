//! Public `campaign_init` command line (launcher: terraforming_node/scripts/campaign_init.sh): every shape is answered by this
//! process (`sweep_stop::campaign_main`); none starts a Python interpreter.
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    ExitCode::from(u8::try_from(sweep_stop::campaign_main::main(&args)).unwrap_or(1))
}
