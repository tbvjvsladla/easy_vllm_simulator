//! `publish_install_request` executable (see `terraforming_main::publish_install_request`).
fn main() {
    std::process::exit(terraforming_main::publish_install_request::main(
        &terraforming_main::argp::argv(),
    ));
}
