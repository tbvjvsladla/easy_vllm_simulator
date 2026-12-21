use std::process::ExitCode;

fn main() -> ExitCode {
    let (script, args) = upstream_runtime_main::gate_cli::process_args();
    let status = upstream_runtime_main::native_multinode::run(script.as_deref(), &args);
    ExitCode::from(u8::try_from(status).unwrap_or(1))
}
