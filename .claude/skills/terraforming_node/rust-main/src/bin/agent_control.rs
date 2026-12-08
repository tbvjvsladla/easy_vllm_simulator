//! `agent_control` executable (see `terraforming_main::agent_control`).
fn main() {
    std::process::exit(terraforming_main::agent_control::main(
        &terraforming_main::argp::argv(),
    ));
}
