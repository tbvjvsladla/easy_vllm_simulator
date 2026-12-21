//! The interactive installer is available only through this executable.
#[path = "harness_permission_probe/install.rs"]
mod install;

fn main() {
    let args = terraforming_runtime::argp::argv();
    let status = if args.first().is_some_and(|s| s == "--install-permissions") {
        match install::run(&args[1..]) {
            Ok(()) => 0,
            Err(error) => {
                eprintln!("permission install: {error}. Resolve the cause, then preview again.");
                1
            }
        }
    } else {
        terraforming_runtime::harness_permission_probe::main(&args)
    };
    std::process::exit(status);
}
