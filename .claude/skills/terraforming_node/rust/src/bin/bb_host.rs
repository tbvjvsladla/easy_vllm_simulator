//! `bb_host` — see `terraforming_runtime::hostsafety`.
fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    std::process::exit(terraforming_runtime::hostsafety::main_with(argv));
}
