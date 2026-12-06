use recipe_runtime::cli::emit;
use recipe_runtime::run_trial_cli::run_trial_main;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let columns = recipe_runtime::cliparse::effective_columns(std::env::var("COLUMNS").ok().as_deref());
    let status = emit(&run_trial_main(&args, Some(&columns)));
    ExitCode::from(u8::try_from(status).unwrap_or(1))
}
