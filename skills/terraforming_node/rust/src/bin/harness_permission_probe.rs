//! The interactive installer is available only through this executable.
#[path = "harness_permission_probe/install.rs"]
mod install;

fn main() {
    let args = terraforming_runtime::argp::argv();
    use terraforming_runtime::permission_measurement;
    let recorder = match args.first().map(String::as_str) {
        Some("--record-verified") => Some(permission_measurement::record as fn(&[String]) -> _),
        Some("--record-work") => Some(permission_measurement::record_work as fn(&[String]) -> _),
        _ => None,
    };
    let status = if let Some(record) = recorder {
        match record(&args[1..]) {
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
