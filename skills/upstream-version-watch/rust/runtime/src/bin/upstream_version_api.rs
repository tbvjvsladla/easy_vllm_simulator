//! `upstream_version_api evaluate-jsonl [--input-fd FD]` (see `upstream_runtime::version_api`).

use std::process::ExitCode;

fn main() -> ExitCode {
    upstream_runtime::jsonl_program::run(
        "upstream_version_api",
        upstream_runtime::version_api::evaluate_jsonl,
    )
}
