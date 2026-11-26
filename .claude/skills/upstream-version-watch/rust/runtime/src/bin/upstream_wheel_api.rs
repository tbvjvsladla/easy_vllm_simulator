//! `upstream_wheel_api evaluate-jsonl [--input-fd FD]`.

use std::process::ExitCode;
use upstream_runtime::{jsonl_program, wheel_api};

fn main() -> ExitCode {
    jsonl_program::run_with_stack("upstream_wheel_api", || {
        let columns =
            recipe_runtime::cliparse::effective_columns(std::env::var("COLUMNS").ok().as_deref());
        move |input: &[u8]| wheel_api::evaluate_jsonl(input, Some(&columns))
    })
}
