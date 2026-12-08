//! `audit_session_ssh` executable (see `terraforming_main::audit_ssh`).
fn main() {
    std::process::exit(terraforming_main::audit_ssh::main(
        &terraforming_main::argp::argv(),
    ));
}
