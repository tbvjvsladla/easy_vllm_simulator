use sweep_stop::wire_text::{WireText, os_text};
use std::os::unix::ffi::OsStrExt;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<WireText> = std::env::args_os()
        .skip(1)
        .map(|arg| os_text(arg.as_bytes()))
        .collect();
    let status = sweep_stop::sweep_repeats_load_shim::main(&args);
    ExitCode::from(u8::try_from(status).unwrap_or(2))
}
