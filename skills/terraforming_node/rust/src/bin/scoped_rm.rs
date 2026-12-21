//! `scoped_rm` executable (see `terraforming_runtime::scoped_rm`).
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    std::process::exit(terraforming_runtime::scoped_rm::main(&args));
}
