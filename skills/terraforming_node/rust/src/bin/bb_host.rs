//! `bb_host` — see `terraforming_runtime::hostsafety`.
fn main() -> std::process::ExitCode {
    let code = terraforming_runtime::hostsafety::main_with(std::env::args_os().skip(1));
    std::process::ExitCode::from(u8::try_from(code).unwrap_or(1))
}
