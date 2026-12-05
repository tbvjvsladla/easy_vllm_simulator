//! `recipe_simlog_api`: the five `simlog_writer` functions as a JSON-lines service, wire-compatible with the other recipe services.
//!
//! * `constants`: the module's profile and the formats it writes (`W/ABI.md`).
//! * `evaluate-jsonl`: one request per line `{id, operation, args, kwargs, globals?}` with `operation` one of
//!   `simlog_writer.{new_run_dir, _trial_prefix, write_trial, append_correction, write_summary}`; one record per request:
//!   `{id, kind: "value", value, stdout, stderr, args_after, kwargs_after}` or `{id, kind: "exception", type, message, exception_chain,
//!   stdout, stderr, args_after, kwargs_after}`. `globals` is a member of its own (never a business keyword): its only member is
//!   `yaml_enabled`, a bool (absent = `true`, the module's default PyYAML; `false` = the original's `_yaml = None`). A row of the
//!   chain whose type is `UnicodeEncodeError` also carries `constructor_args`, the five arguments of the builtin class.
//!
//! The paths of a request are used as given, with the process's own working directory and umask; the writes are the real ones.

use crate::error::Error;
use crate::escalation::Raised;
use crate::operation_record::{self, integer, reply, string, text, Members, ObjectFields};
use crate::simlog::{call, Done, Function, Host, Plain, Thrown, MODULE, YAML_VERSION};
use agent_runtime_support::json::wire::Record;

/// The module's profile and formats.
pub fn constants() -> Record {
    let mut globals = Members::new();
    globals.set("yaml_enabled", Record::Bool(true));
    globals.set("yaml_version", string(YAML_VERSION));
    let mut yaml = Members::new();
    yaml.set("emitter", string("PyYAML 6.0.3 SafeDumper"));
    yaml.set("allow_unicode", Record::Bool(true));
    yaml.set("sort_keys", Record::Bool(false));
    yaml.set("default_flow_style", Record::Bool(false));
    yaml.set("indent", integer(2));
    yaml.set("width", integer(80));
    yaml.set("line_break", string("\n"));
    let mut json = Members::new();
    json.set("ensure_ascii", Record::Bool(false));
    json.set("indent", integer(2));
    let mut line = Members::new();
    line.set("ensure_ascii", Record::Bool(false));
    line.set(
        "separators",
        Record::Array(vec![string(", "), string(": ")]),
    );
    let mut formats = Members::new();
    formats.set("candidate_yaml", Record::Object(yaml));
    formats.set("json", Record::Object(json));
    formats.set("append_line", Record::Object(line));
    let mut module = Members::new();
    module.set("globals", Record::Object(globals));
    module.set("formats", Record::Object(formats));
    let mut all = Members::new();
    all.set(MODULE, Record::Object(module));
    Record::Object(all)
}

/// Resolves `simlog_writer.function`.
pub fn resolve(operation: &str) -> Result<Function, Raised> {
    let (module, name) = operation.split_once('.').unwrap_or((operation, ""));
    if module != MODULE {
        return Err(Raised::plain(
            "ModuleNotFoundError",
            &format!("No module named '{module}'"),
        ));
    }
    Function::named(name).ok_or_else(|| {
        Raised::plain(
            "AttributeError",
            &format!("module '{module}' has no attribute '{name}'"),
        )
    })
}

/// The `exception_chain` of a thrown exception: the chain rows, each `UnicodeEncodeError` row with its constructor arguments.
pub fn chain_of(thrown: &Thrown) -> Record {
    let mut chain = thrown.raised.chain_record();
    if let Record::Array(rows) = &mut chain {
        for (index, row) in rows.iter_mut().enumerate() {
            let Some(Some(args)) = thrown.row_args.get(index) else {
                continue;
            };
            let Record::Object(row) = row else { continue };
            if matches!(row.field("type"), Some(Record::String(name)) if name.as_str() == Some("UnicodeEncodeError"))
            {
                row.set(
                    "constructor_args",
                    Record::Array(vec![
                        string("utf-8"),
                        Record::String(text(&args.object)),
                        integer(args.start),
                        integer(args.end),
                        string("surrogates not allowed"),
                    ]),
                );
            }
        }
    }
    chain
}

pub(crate) fn exception_fields(thrown: &Thrown) -> [(&'static str, Record); 4] {
    [
        ("kind", string("exception")),
        ("type", string(thrown.raised.class())),
        ("message", Record::String(text(&thrown.raised.message))),
        ("exception_chain", chain_of(thrown)),
    ]
}

fn record(id: Record, outcome: Done<Record>, args: Vec<Record>, kwargs: Members) -> Record {
    match outcome {
        Ok(value) => reply(
            id,
            [("kind", string("value")), ("value", value)],
            args,
            kwargs,
        ),
        Err(thrown) => reply(id, exception_fields(&thrown), args, kwargs),
    }
}

fn yaml_of(globals: Option<Record>) -> Result<bool, String> {
    let Some(given) = globals else {
        return Ok(true);
    };
    let Record::Object(members) = given else {
        return Err("globals must be an object".into());
    };
    let mut enabled = true;
    for (name, value) in members {
        match (name.as_str(), value) {
            (Some("yaml_enabled"), Record::Bool(flag)) => enabled = flag,
            (Some("yaml_enabled"), _) => return Err("yaml_enabled must be a bool".into()),
            _ => {
                return Err(format!(
                    "globals member {} is not usable",
                    agent_runtime_support::repr_text::exact::repr_code_points(
                        name.code_points(),
                        0
                    )
                ))
            }
        }
    }
    Ok(enabled)
}

/// Answers one request line and performs the requested writes.
pub fn answer(line: &[u8], host: &mut dyn Host) -> Record {
    let request = match operation_record::request(line) {
        Ok(request) => request,
        Err(row) => return row,
    };
    let yaml_enabled = match yaml_of(request.globals) {
        Ok(flag) => flag,
        Err(message) => {
            return record(
                request.id,
                Err(Thrown::plain(Raised::plain("RequestError", &message))),
                Vec::new(),
                Vec::new(),
            )
        }
    };
    let outcome = resolve(&request.operation)
        .map_err(Thrown::plain)
        .and_then(|function| call(function, host, yaml_enabled, &request.args, &request.kwargs));
    record(request.id, outcome, request.args, request.kwargs)
}

pub use crate::operation_record::render_line as render;

/// `evaluate-jsonl`: every non-blank line, in order.
pub fn evaluate_jsonl(input: &[u8]) -> Result<Vec<u8>, Error> {
    operation_record::evaluate_jsonl(input, |line| answer(line, &mut Plain))
}
