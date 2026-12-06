//! `blackbox_watchdog` — see `terraforming_runtime::hostsafety::watchdog_cli`.
fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    std::process::exit(terraforming_runtime::hostsafety::watchdog_cli::main_with(
        argv,
    ));
}
