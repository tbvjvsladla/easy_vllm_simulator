use recipe_runtime::transform_cli::run_rope_process;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let columns =
        recipe_runtime::cliparse::effective_columns(std::env::var("COLUMNS").ok().as_deref());
    let status = run_rope_process(&args, Some(&columns));
    ExitCode::from(u8::try_from(status).unwrap_or(1))
}
