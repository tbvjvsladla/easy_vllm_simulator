//! Companion structural suite (exit 0 all pass / 1 any failure; see `unit.rs`). `-h` exits 0, any other argument exits 2.
use clap::Command;

fn main() {
    Command::new("companion_predicate")
        .about("Run the companion structural suite (exit 0 all pass / 1 any failure)")
        .get_matches();
    std::process::exit(policy_predicates::unit::run(
        policy_predicates::companion::cases(),
    ));
}
