//! `space_gate` executable (see `terraforming_runtime::space_gate`).
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    std::process::exit(terraforming_runtime::space_gate::main(&args));
}
