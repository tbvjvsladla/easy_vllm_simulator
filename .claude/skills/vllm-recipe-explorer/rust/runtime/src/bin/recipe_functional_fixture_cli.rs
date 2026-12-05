//! `recipe_functional_fixture_cli --spec FILE --root CASE_ROOT --control FILE --base OWNED_BASE`: the `functional_smoke` command line over an
//! owned root and an owned peer, for the checks only (built with the `fixture` feature, never a production program). The arguments are the
//! spec's `args` (`@CASE@`/`@BASE@` rebased); standard output, standard error and the exit status are the program's own; the control
//! record goes to the new file `--control`.

use agent_runtime_support::json::wire::Text;
use recipe_runtime::functional_api::render;
use recipe_runtime::functional_fixture::{run_cli_case, Case};
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::process::ExitCode;

fn fail(message: &str) -> ExitCode {
    let _ = writeln!(
        std::io::stderr(),
        "recipe_functional_fixture_cli: {message}"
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
    let (Some(spec), Some(root), Some(control), Some(base)) = (
        option(&arguments, "--spec"),
        option(&arguments, "--root"),
        option(&arguments, "--control"),
        option(&arguments, "--base"),
    ) else {
        return fail("usage: --spec FILE --root CASE_ROOT --control FILE --base OWNED_BASE");
    };
    let Ok(text) = std::fs::read(&spec) else {
        return fail("cannot read the spec");
    };
    let root = Text::from_os_bytes(root.as_bytes()).into_owned();
    let base = Text::from_os_bytes(base.as_bytes()).into_owned();
    let case = match Case::parse(&Text::from_os_bytes(&text).into_owned()) {
        Ok(case) => case,
        Err(failure) => return fail(&failure.line().into_utf8().unwrap_or_default()),
    };
    let args = match case.cli_arguments(&root, &base) {
        Ok(args) => args,
        Err(failure) => return fail(&failure.line().into_utf8().unwrap_or_default()),
    };
    let columns =
        recipe_runtime::cliparse::effective_columns(std::env::var("COLUMNS").ok().as_deref());
    let (status, record) = run_cli_case(&case, &args, Some(&columns));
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
        Ok(()) => ExitCode::from(u8::try_from(status).unwrap_or(1)),
        Err(error) => fail(&format!("cannot write the control record: {error}")),
    }
}
