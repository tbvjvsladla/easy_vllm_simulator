//! `upstream_api constants | evaluate-jsonl [--input-fd FD] | evaluate-events --input-fd FD` (see `upstream_runtime::api` and
//! `upstream_runtime::events`). `--input-fd FD` only chooses the channel the requests are read from: a readable descriptor the caller passed to
//! this process, above 2; standard input is then left alone. Nothing else selects a file, a program or a provider.

use std::process::ExitCode;
use upstream_runtime::api::{constants, evaluate_jsonl, Defaults};
use upstream_runtime::events::run_events;
use upstream_runtime::host::YamlProfile;
use upstream_runtime::jsonl_program;

/// The terminal width and the YAML installation of the process (read once): `UPSTREAM_RUNTIME_YAML_PROFILE=flat` is an installation without
/// PyYAML, anything else the bundled PyYAML 6.0.3.
fn defaults() -> Defaults {
    Defaults {
        columns: Some(recipe_runtime::cliparse::effective_columns(
            std::env::var("COLUMNS").ok().as_deref(),
        )),
        profile: YamlProfile::from_setting(
            std::env::var("UPSTREAM_RUNTIME_YAML_PROFILE")
                .ok()
                .as_deref(),
        ),
    }
}

fn main() -> ExitCode {
    jsonl_program::run_with_events(
        "upstream_api",
        constants,
        |bytes| evaluate_jsonl(bytes, &defaults()),
        |request, events, acks| run_events(request, &defaults(), events, acks),
    )
}
