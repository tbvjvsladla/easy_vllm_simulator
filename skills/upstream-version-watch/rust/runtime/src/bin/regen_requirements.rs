use std::process::ExitCode;
use upstream_runtime::regen_cli::run_process;

fn main() -> ExitCode {
    let columns =
        recipe_runtime::cliparse::effective_columns(std::env::var("COLUMNS").ok().as_deref());
    let status = run_process(std::env::args_os(), Some(&columns));
    ExitCode::from(u8::try_from(status).unwrap_or(1))
}
