//! `staleness_gate` executable (see `terraforming_main::staleness_gate`).
fn main() {
    std::process::exit(terraforming_main::staleness_gate::main(
        &terraforming_main::argp::argv(),
    ));
}
