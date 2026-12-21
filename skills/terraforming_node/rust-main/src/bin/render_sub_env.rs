//! `render_sub_env` executable (see `terraforming_main::render_sub_env`).
fn main() {
    std::process::exit(terraforming_main::render_sub_env::main(
        &terraforming_main::argp::argv(),
    ));
}
