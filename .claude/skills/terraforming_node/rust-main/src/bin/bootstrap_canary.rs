//! `bootstrap_canary` executable (see `terraforming_main::bootstrap_canary`).
fn main() {
    std::process::exit(terraforming_main::bootstrap_canary::main(
        &terraforming_main::argp::argv(),
    ));
}
