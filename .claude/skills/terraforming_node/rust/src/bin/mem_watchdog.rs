//! `mem_watchdog` — see `terraforming_runtime::hostsafety::mem_watchdog`.
fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    std::process::exit(terraforming_runtime::hostsafety::mem_watchdog::main_with(
        argv,
    ));
}
