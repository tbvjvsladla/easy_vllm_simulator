//! `recipe_functional_fixture_api case --spec FILE --root CASE_ROOT --control FILE --base OWNED_BASE`: one `functional_smoke` operation over an
//! owned root and an owned peer, for the checks only (built with the `fixture` feature, never a production program). Writes the control
//! record (the HTTP trace, the module constants before and after, the streams, the arguments after) in the original collector's format,
//! without the Python import routing, to the new file `--control`.

use agent_runtime_support::json::wire::Text;
use recipe_runtime::functional_api::render;
use recipe_runtime::functional_fixture::{run_api_case, Case};
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::process::ExitCode;

fn fail(message: &str) -> ExitCode {
    let _ = writeln!(
        std::io::stderr(),
        "recipe_functional_fixture_api: {message}"
    );
    ExitCode::from(2)
}

fn option(arguments: &[std::ffi::OsString], name: &str) -> Option<std::ffi::OsString> {
    arguments
        .iter()
        .position(|argument| argument == name)
        .and_then(|at| arguments.get(at + 1).cloned())
}

fn main() -> ExitCode {
    let arguments: Vec<_> = std::env::args_os().skip(1).collect();
    let (Some(mode), Some(spec), Some(root), Some(control), Some(base)) = (
        arguments.first().cloned(),
        option(&arguments, "--spec"),
        option(&arguments, "--root"),
        option(&arguments, "--control"),
        option(&arguments, "--base"),
    ) else {
        return fail("usage: case --spec FILE --root CASE_ROOT --control FILE --base OWNED_BASE");
    };
    if mode != "case" {
        return fail("the mode is case");
    }
    let Ok(text) = std::fs::read(&spec) else {
        return fail("cannot read the spec");
    };
    let root = Text::from_os_bytes(root.as_bytes()).into_owned();
    let base = Text::from_os_bytes(base.as_bytes()).into_owned();
    let case = match Case::parse(&Text::from_os_bytes(&text).into_owned()) {
        Ok(case) => case,
        Err(failure) => return fail(&failure.line().into_utf8().unwrap_or_default()),
    };
    let record = run_api_case(&case, &root, &base);
    let written = render(&record)
        .map_err(|error| error.line().into_utf8().unwrap_or_default())
        .and_then(|text| {
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&control)
                .map_err(|error| error.to_string())?;
            writeln!(file, "{text}").map_err(|error| error.to_string())
        });
    match written {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => fail(&format!("cannot write the control record: {error}")),
    }
}
