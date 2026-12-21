//! `upstream_requirements_api evaluate-jsonl [--input-fd FD]`.

use std::process::ExitCode;
use upstream_runtime::{jsonl_program, regen_api};

fn main() -> ExitCode {
    jsonl_program::run_with_stack("upstream_requirements_api", || regen_api::evaluate_jsonl)
}
