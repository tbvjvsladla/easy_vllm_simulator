use agent_runtime_support::text::CodePointString as PyStr;
use recipe_runtime::transform_cli::run_rope_process;
use std::os::unix::ffi::OsStrExt;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<PyStr> = std::env::args_os()
        .skip(1)
        .map(|arg| PyStr::from_surrogateescape(arg.as_bytes()))
        .collect();
    let columns =
        recipe_runtime::cliparse::effective_columns(std::env::var("COLUMNS").ok().as_deref());
    let status = run_rope_process(&args, Some(&columns));
    ExitCode::from(u8::try_from(status).unwrap_or(1))
}
