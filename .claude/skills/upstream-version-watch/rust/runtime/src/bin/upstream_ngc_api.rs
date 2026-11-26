//! `upstream_ngc_api evaluate-jsonl [--input-fd FD]` (see `upstream_runtime::ngc_api`): the same channel rules as `upstream_version_api`.

use std::process::ExitCode;
use upstream_runtime::{jsonl_program, ngc_api};

fn main() -> ExitCode {
    jsonl_program::run_with_stack("upstream_ngc_api", || ngc_api::evaluate_jsonl)
}
