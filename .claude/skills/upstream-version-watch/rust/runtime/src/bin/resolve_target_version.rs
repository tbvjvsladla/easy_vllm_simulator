use std::process::ExitCode;
use upstream_runtime::target_version::{finish, run};
use upstream_runtime::upstream_http::get;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // the three outcomes of `target_version::Outcome::status` (0 resolved or help · 2 usage · 3 unresolved, fail-closed)
    match finish(&run(&args, &get)) {
        0 => ExitCode::SUCCESS,
        2 => ExitCode::from(2),
        _ => ExitCode::from(3),
    }
}
