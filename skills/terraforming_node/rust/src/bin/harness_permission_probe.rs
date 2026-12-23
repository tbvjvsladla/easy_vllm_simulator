//! The interactive installer is available only through this executable.
#[path = "harness_permission_probe/install.rs"]
mod install;

fn main() {
    let args = terraforming_runtime::argp::argv();
    let status = if args.first().is_some_and(|s| s == "--record-verified") {
        match terraforming_runtime::permission_measurement::record(&args[1..]) {
            Ok(path) => {
                println!("{path}");
                0
            }
            Err(e) => {
                eprintln!("permission measurement: {e}");
                1
            }
        }
    } else if args.first().is_some_and(|s| s == "--install-permissions") {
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
