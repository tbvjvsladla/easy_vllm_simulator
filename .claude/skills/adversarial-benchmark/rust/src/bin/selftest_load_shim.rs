use std::process::ExitCode;
use sweep_stop::argv::text_cli_args;

fn main() -> ExitCode {
    let args = match text_cli_args() {
        Ok(args) => args,
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::from(2);
        }
    };
    let status = sweep_stop::sweep_repeats_load_shim::main(&args);
    ExitCode::from(u8::try_from(status).unwrap_or(2))
}
