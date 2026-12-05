use recipe_runtime::anchor::process_skill_root;
use recipe_runtime::memory_cli::run_system_process;
use std::io::Write;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let skill_root = match process_skill_root() {
        Ok(root) => root,
        Err(failure) => {
            let _ = writeln!(
                std::io::stderr(),
                "preload_ram_gate: {}",
                failure.line().into_utf8().unwrap_or_default()
            );
            return ExitCode::from(1);
        }
    };
    let columns =
        recipe_runtime::cliparse::effective_columns(std::env::var("COLUMNS").ok().as_deref());
    let status = run_system_process(&skill_root, &args, Some(&columns));
    ExitCode::from(u8::try_from(status).unwrap_or(1))
}
