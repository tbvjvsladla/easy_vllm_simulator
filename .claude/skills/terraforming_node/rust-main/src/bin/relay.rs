//! `relay` executable (see `terraforming_main::relay`).
fn main() {
    std::process::exit(terraforming_main::relay::main(
        &terraforming_main::argp::argv(),
    ));
}
