//! `space_ledger` executable (see `terraforming_main::space_ledger_cli`).
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    std::process::exit(terraforming_main::space_ledger_cli::main(&args));
}
