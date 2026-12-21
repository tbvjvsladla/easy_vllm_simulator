use std::process::ExitCode;
use upstream_runtime::runtime_patch_cli::run_process;

fn main() -> ExitCode {
    let mut arguments = std::env::args_os();
    // `argv[0]` is the caller's fact: the script's path when the legacy entry executes this program in its place
    let script = arguments.next();
    let args: Vec<_> = arguments.collect();
    let columns =
        recipe_runtime::cliparse::effective_columns(std::env::var("COLUMNS").ok().as_deref());
    let status = run_process(script.as_deref(), &args, Some(&columns));
    ExitCode::from(u8::try_from(status).unwrap_or(1))
}
