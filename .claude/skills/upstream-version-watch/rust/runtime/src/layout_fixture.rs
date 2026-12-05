//! The controlled run of `check_spec_layout` for the checks: the same library, with the original collector's control record. Only with the `fixture`
//! feature; no production program has it.
//!
//! A case is `{id, owner: "check_spec_layout", kind, function, args_dto, kwargs_dto, argv?, files?, label?}`; `@CASE@` in any text of the DTOs or `argv`
//! becomes the case root. `files` describes what the CALLER prepared and is never read. The program reads real files under the root.

use crate::api::Capture;
use crate::cli::{exit_status, End};
use crate::dto::{encode_record, wire_tag};
use crate::dto_decode::{decode_args_record, decode_kwargs_record};
use crate::fixture::{argv_value, put_outcome, rebase, spec_error, Controlled};
use crate::host::YamlProfile;
use crate::layout_api::{call, resolve_operation, source_constants, Function, MODULE};
use crate::layout_cli::run;
use crate::layout_files::LayoutWorld;
use crate::layout_main::PROGRAM;
use crate::live::LiveConsole;
use crate::thrown::{Done, Thrown};
use agent_runtime_support::json::wire::Record;
use agent_runtime_support::json::wire::Text;
use recipe_runtime::error::Error as OperationError;
use recipe_runtime::operation_record::{integer, string};

use crate::tagged::{Argument, ArgumentMap};
use recipe_runtime::escalation::Raised;

pub const OWNER: &str = "check_spec_layout";

/// A case read from its JSON text.
pub struct Case {
    pub id: Record,
    function: Option<Text<'static>>,
    args: Record,
    kwargs: Record,
    argv: Vec<Record>,
    cli: bool,
}

impl Case {
    pub fn parse(bytes: &[u8]) -> Result<Case, OperationError> {
        let members @ Record::Object(_) = crate::protocol_record::read_line(bytes)
            .map_err(|error| spec_error(&format!("the spec is not JSON: {error}")))?
        else {
            return Err(spec_error("the spec is not an object"));
        };
        if !matches!(members.get("owner"), Some(Record::String(owner)) if owner.as_str() == Some(OWNER))
        {
            return Err(spec_error("the owner is check_spec_layout"));
        }
        let function = match members.get("function") {
            Some(Record::String(name)) => Some(name.clone()),
            _ => None,
        };
        let argv = match members.get("argv") {
            Some(Record::Array(items)) => items.clone(),
            Some(_) => return Err(spec_error("argv is an array")),
            None => vec![string(PROGRAM)],
        };
        Ok(Case {
            id: members.get("id").cloned().unwrap_or(Record::Null),
            function,
            args: members
                .get("args_dto")
                .cloned()
                .unwrap_or_else(|| wire_tag("list", Record::Array(Vec::new()))),
            kwargs: members
                .get("kwargs_dto")
                .cloned()
                .unwrap_or_else(|| wire_tag("dict", Record::Array(Vec::new()))),
            argv,
            cli: matches!(members.get("kind"), Some(Record::String(kind)) if kind.as_str() == Some("cli")),
        })
    }

    pub fn is_cli(&self) -> bool {
        self.cli
    }

    fn argv(&self, root: &Text<'static>) -> Result<Vec<std::ffi::OsString>, OperationError> {
        self.argv
            .iter()
            .map(|item| match rebase(item, root) {
                Record::String(text) => {
                    crate::gate_cli::record_arg(&text).map_err(|error| spec_error(&error))
                }
                _ => Err(spec_error("argv holds text only")),
            })
            .collect()
    }

    fn function(&self) -> Result<Function, Raised> {
        match self
            .function
            .as_ref()
            .and_then(|name| name.as_str().map(str::to_owned))
        {
            Some(name) => resolve_operation(&format!("{MODULE}.{name}")),
            None => Err(Raised::plain(
                "AttributeError",
                &format!(
                    "module '{MODULE}' has no attribute {}",
                    self.function
                        .as_ref()
                        .map_or_else(|| "None".to_string(), Text::repr)
                ),
            )),
        }
    }

    fn arguments(&self, root: &Text<'static>) -> Result<(Vec<Argument>, ArgumentMap), String> {
        Ok((
            decode_args_record(&rebase(&self.args, root))?,
            decode_kwargs_record(&rebase(&self.kwargs, root))?,
        ))
    }
}

fn globals_of() -> Record {
    source_constants().unwrap_or(Record::Null)
}

/// Runs one API case: the control record in the original collector's format.
pub fn run_api_case(case: &Case, root: &std::path::Path, columns: Option<&str>) -> Record {
    use std::os::unix::ffi::OsStrExt;
    let root_text = Text::from_os_bytes(root.as_os_str().as_bytes()).into_owned();
    let root = &root_text;
    let mut row = Record::Object(Vec::new());
    row.set("id", case.id.clone());
    row.set("owner", string(OWNER));
    let prepared = case
        .argv(root)
        .map_err(|failure| failure.line().into_utf8().unwrap_or_default())
        .and_then(|argv| {
            case.arguments(root)
                .map(|(args, kwargs)| (argv, args, kwargs))
        });
    let (argv, args, kwargs) = match prepared {
        Ok(prepared) => prepared,
        Err(problem) => {
            put_outcome(
                &mut row,
                false,
                &Err(Thrown::builtin("SpecError", &problem)),
            );
            return row;
        }
    };
    let mut capture = Capture::new(YamlProfile::Available, true);
    let outcome: Done<Argument> = match case.function() {
        Err(raised) => Err(Thrown::plain(raised)),
        Ok(function) => call(
            function,
            &mut LayoutWorld::new(&mut capture, crate::gate_cli::Argv(&argv), columns),
            &args,
            &kwargs,
        ),
    };
    put_outcome(&mut row, false, &outcome);
    row.set("trace", Record::Array(std::mem::take(&mut capture.trace)));
    row.set("globals_before", globals_of());
    row.set("globals_after", globals_of());
    row.set(
        "args_after",
        encode_record(&Argument::List(args)).unwrap_or(Record::Null),
    );
    row.set(
        "kwargs_after",
        encode_record(&Argument::Dict(kwargs)).unwrap_or(Record::Null),
    );
    row.set("argv_after", argv_value(&argv));
    row.set(
        "stdout",
        Record::String(
            agent_runtime_support::json::wire::Text::from_os_bytes(&capture.stdout).into_owned(),
        ),
    );
    row.set("stderr", string(&capture.stderr));
    row
}

/// Runs one command-line case (the standard streams are the real ones): the exit status and the control record.
pub fn run_cli_case(case: &Case, root: &std::path::Path, columns: Option<&str>) -> (i32, Record) {
    use std::os::unix::ffi::OsStrExt;
    let root_text = Text::from_os_bytes(root.as_os_str().as_bytes()).into_owned();
    let root = &root_text;
    let mut row = Record::Object(Vec::new());
    row.set("id", case.id.clone());
    row.set("owner", string(OWNER));
    let argv = match case.argv(root) {
        Ok(argv) => argv,
        Err(failure) => {
            put_outcome(&mut row, true, &Err(Thrown::plain(Raised::from(failure))));
            row.set("status", integer(1));
            return (1, row);
        }
    };
    let mut console = Controlled {
        live: LiveConsole::for_streams(),
        trace: Vec::new(),
    };
    let ran = run(&mut console, crate::gate_cli::Argv(&argv), columns);
    let status = match &ran.end {
        End::Returned => {
            put_outcome(&mut row, true, &Ok(Argument::None));
            0
        }
        End::Exited(thrown) => {
            put_outcome(&mut row, true, &Err(thrown.clone()));
            exit_status(thrown)
        }
        End::Raised(thrown) => {
            put_outcome(&mut row, true, &Err(thrown.clone()));
            1
        }
    };
    row.set("trace", Record::Array(std::mem::take(&mut console.trace)));
    row.set("globals_before", globals_of());
    row.set("globals_after", globals_of());
    row.set(
        "args_after",
        encode_record(&Argument::List(Vec::new())).unwrap_or(Record::Null),
    );
    row.set(
        "kwargs_after",
        encode_record(&Argument::Dict(ArgumentMap::new())).unwrap_or(Record::Null),
    );
    row.set("argv_after", argv_value(&argv));
    row.set("status", integer(status));
    // The process ends as the interpreter ends it: an uncaught exception is reported, the streams are closed (the flush of standard output
    // can still fail: status 120 while the record above says what `main` itself did).
    let status = ran.conclude(&mut console.live);
    (status, row)
}
