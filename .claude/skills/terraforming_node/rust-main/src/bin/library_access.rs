//! `library_access` executable (see `terraforming_main::library_access`).
fn main() {
    std::process::exit(terraforming_main::library_access::main(
        &terraforming_main::argp::argv(),
    ));
}
