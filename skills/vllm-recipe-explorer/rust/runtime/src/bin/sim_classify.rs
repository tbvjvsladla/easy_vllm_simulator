use recipe_runtime::classifier_cli::sim_classify_main;
use recipe_runtime::cli::emit;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let columns =
        recipe_runtime::cliparse::effective_columns(std::env::var("COLUMNS").ok().as_deref());
    let status = emit(&sim_classify_main(&args, Some(&columns)));
    ExitCode::from(u8::try_from(status).unwrap_or(1))
}
