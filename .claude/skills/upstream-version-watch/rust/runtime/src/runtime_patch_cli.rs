//! The command line `validate_runtime_patch.py` as a process: `main()` over `sys.argv`, the status the interpreter would end with and the report of an
//! exception nothing handles. Standard output is written live through CPython's finite checked buffering ([`LiveConsole`]); the exit flush of a
//! closed pipe is the interpreter's status 120.
//!
//! **Entry.** The executable may be copied to a path that ends in `validate_runtime_patch.py` and executed directly (no interpreter): `argv[0]` is
//! then the logical script path and the frames of an uncaught exception name it. Under any other file name the usage text and the frames use the
//! canonical name. A relative script path is made absolute against the working directory (the interpreter's `__file__` is absolute); symbolic
//! links are not resolved.

use crate::wire_text;

use crate::live::LiveConsole;
use crate::runtime_patch::{main, StdioProfile, Stop, World, PROGRAM};
use crate::torch_main::{Refusal, REFUSAL_STATUS};
use crate::WireText;
use std::os::unix::ffi::OsStrExt;

/// The file name the script's own frames show: the caller's `argv[0]` when it names the script, else the canonical logical name.
fn script_file(argv0: Option<&std::ffi::OsStr>) -> std::ffi::OsString {
    crate::gate_cli::script_path(argv0, PROGRAM, false)
}

/// The named report of an outcome this port does not decide.
pub fn refusal_report(refusal: &Refusal) -> WireText {
    wire_text(&format!(
        "{PROGRAM}: not decided by this port ({}): {}\n",
        refusal.boundary, refusal.detail
    ))
}

/// Runs the program over `argv` (the whole `sys.argv`) on `console` and ends the streams as the interpreter does.
pub fn run(
    console: &mut LiveConsole,
    argv: &[std::ffi::OsString],
    columns: Option<&str>,
    profile: StdioProfile,
) -> i32 {
    let mut world = World {
        host: console,
        argv,
        columns,
        profile,
    };
    let status = match main(&mut world) {
        Ok(()) => 0,
        Err(Stop::Exit(code)) => code,
        Err(Stop::Uncaught(report)) => {
            console.write_uncaught(&report);
            1
        }
        Err(Stop::Refused(refusal)) => {
            console.write_uncaught(&refusal_report(&refusal));
            REFUSAL_STATUS
        }
    };
    console.shutdown(status)
}

/// The stack the JSON reader recurses on (one level per nesting of the document; the common reader asks its callers for this size).
const READER_STACK_BYTES: usize = 256 * 1024 * 1024;

/// The program as a process, on a thread with the reader's stack. `script` is the caller's `argv[0]`; `args` are the arguments after it.
pub fn run_process(
    script: Option<&std::ffi::OsStr>,
    args: &[std::ffi::OsString],
    columns: Option<&str>,
) -> i32 {
    let (script, args, columns) = (
        script.map(std::ffi::OsStr::to_owned),
        args.to_vec(),
        columns.map(str::to_string),
    );
    let spawned = std::thread::Builder::new()
        .stack_size(READER_STACK_BYTES)
        .spawn(move || run_on_this_thread(script.as_deref(), &args, columns.as_deref()));
    let outcome = match spawned {
        Ok(handle) => handle.join().map_err(|_| "the run panicked".to_string()),
        Err(error) => Err(format!("no thread with the reader's stack: {error}")),
    };
    outcome.unwrap_or_else(|detail| {
        let mut console = LiveConsole::for_streams();
        console.write_uncaught(&refusal_report(&Refusal {
            boundary: "process_stack",
            detail,
        }));
        console.shutdown(REFUSAL_STATUS)
    })
}

fn run_on_this_thread(
    script: Option<&std::ffi::OsStr>,
    args: &[std::ffi::OsString],
    columns: Option<&str>,
) -> i32 {
    let mut console = LiveConsole::for_streams();
    let setting = std::env::var_os("PYTHONIOENCODING");
    let profile = match StdioProfile::from_setting(setting.as_deref().map(|value| value.as_bytes()))
    {
        Ok(profile) => profile,
        Err(refusal) => {
            console.write_uncaught(&refusal_report(&refusal));
            return console.shutdown(REFUSAL_STATUS);
        }
    };
    let mut argv = vec![script_file(script)];
    argv.extend(args.iter().cloned());
    run(&mut console, &argv, columns, profile)
}
