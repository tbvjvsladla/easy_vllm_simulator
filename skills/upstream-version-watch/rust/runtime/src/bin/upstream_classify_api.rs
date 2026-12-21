//! `upstream_classify_api evaluate-jsonl [--input-fd FD]` (see `upstream_runtime::classify_api`): the same channel rules as `upstream_version_api`.

use std::process::ExitCode;
use upstream_runtime::{classify_api, jsonl_program};

fn main() -> ExitCode {
    jsonl_program::run_with_stack("upstream_classify_api", || classify_api::evaluate_jsonl)
}
