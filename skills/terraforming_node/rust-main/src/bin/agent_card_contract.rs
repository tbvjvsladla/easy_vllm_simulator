//! `agent_card_contract` executable (see `terraforming_main::agent_card`).
fn main() {
    std::process::exit(terraforming_main::agent_card::main(
        &terraforming_runtime::argp::argv(),
    ));
}
