//! `upstream_layout_api constants | evaluate-jsonl [--input-fd FD] | evaluate-events --input-fd FD` (see `upstream_runtime::layout_api` and
//! `upstream_runtime::layout_events`). `--input-fd FD` only chooses the channel the requests are read from: a readable descriptor the caller passed to
//! this process, above 2; standard input is then left alone. Nothing else selects a file, a program or a provider.

use std::process::ExitCode;
use upstream_runtime::jsonl_program;
use upstream_runtime::layout_api::{constants, evaluate_jsonl, Defaults};
use upstream_runtime::layout_events::run_events;

/// The terminal width of the process (read once).
fn defaults() -> Defaults {
    Defaults {
        columns: Some(recipe_runtime::cliparse::effective_columns(
            std::env::var("COLUMNS").ok().as_deref(),
        )),
    }
}

fn main() -> ExitCode {
    jsonl_program::run_with_events(
        "upstream_layout_api",
        constants,
        |bytes| evaluate_jsonl(bytes, &defaults()),
        |request, events, acks| run_events(request, &defaults(), events, acks),
    )
}
