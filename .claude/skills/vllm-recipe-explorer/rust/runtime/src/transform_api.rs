//! `recipe_transform_api`: `rope_scaling_translate.translate` and `parse_vllm_log.parse_log` as a JSON-lines service, wire-compatible
//! with the other recipe services.
//!
//! * `constants`: the module constants of both owners, keyed by owner: `rope_scaling_translate` = `{ROPE_CONTAINERS,
//!   EXTENDABLE_ROPE_TYPES}`, `parse_vllm_log` = `{_NUM, _GIB}` (the two regex pieces; they are fixed and cannot be replaced).
//! * `evaluate-jsonl`: one request per line `{id, operation, args, kwargs, globals?}` with `operation` one of
//!   `rope_scaling_translate.translate` and `parse_vllm_log.parse_log`; one record per request: `{id, kind: "value", value, stdout,
//!   stderr, args_after, kwargs_after}` or `{id, kind: "exception", type, message, exception_chain, stdout, stderr, args_after,
//!   kwargs_after}`. `globals` is a member of its own (never a business keyword): for `translate` it replaces `ROPE_CONTAINERS` and/or
//!   `EXTENDABLE_ROPE_TYPES`; `parse_log` takes none. A request carries no other member. Neither function reads a file, the
//!   environment or the network, and neither writes: `stdout` and `stderr` of a record are empty.

use crate::escalation::Raised;
use crate::operation_record::{self, bind, object, response, string, Members};
use crate::rope_translate::{translate, Profile, MODULE as ROPE_MODULE};
use crate::vllm_log::{parse_log_record, GIB, MODULE as LOG_MODULE, NUM};
use agent_runtime_support::text::Failure;
use agent_runtime_support::json::call::{optional, required, Param, Signature};
use agent_runtime_support::json::wire::Record;
use agent_runtime_support::text::CodePointString as PyStr;
use agent_runtime_support::serde_json::Value as Json;

fn none() -> Json {
    Json::Null
}

const TRANSLATE_PARAMS: &[Param] = &[
    required("cfg"),
    required("target_len"),
    optional("factor", none),
];

const PARSE_PARAMS: &[Param] = &[required("text")];

/// The functions of the two owners.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Function {
    Translate,
    ParseLog,
}

/// The module constants of both owners, keyed by owner.
pub fn constants() -> Record {
    object([
        (ROPE_MODULE, Profile::canonical().to_value()),
        (LOG_MODULE, object([("_NUM", string(NUM)), ("_GIB", string(GIB))])),
    ])
}

/// Resolves `module.function` of the two owners.
pub fn resolve(operation: &str) -> Result<Function, Raised> {
    let (module, name) = operation.split_once('.').unwrap_or((operation, ""));
    let (function, expected) = match module {
        ROPE_MODULE => (Function::Translate, "translate"),
        LOG_MODULE => (Function::ParseLog, "parse_log"),
        _ => {
            return Err(Raised::plain(
                "ModuleNotFoundError",
                &format!("No module named '{module}'"),
            ))
        }
    };
    if name != expected {
        return Err(Raised::plain(
            "AttributeError",
            &format!("module '{module}' has no attribute '{name}'"),
        ));
    }
    Ok(function)
}

/// Binds a decoded request and runs the same operations used by the fixtures.
pub fn call(
    function: Function,
    profile: &Profile,
    args: &[Record],
    kwargs: &Members,
) -> Result<Members, Raised> {
    let (name, params) = match function {
        Function::Translate => ("translate", TRANSLATE_PARAMS),
        Function::ParseLog => ("parse_log", PARSE_PARAMS),
    };
    let signature = Signature { name, params, rest: false };
    let bound = bind(&signature, args, kwargs).map_err(Raised::from)?;
    match function {
        Function::Translate => translate(profile, &bound[0], &bound[1], &bound[2]),
        Function::ParseLog => parse_log_record(&bound[0]),
    }.map_err(Raised::from)
}

/// Answers one request line.
pub fn answer(line: &PyStr) -> Record {
    let request = match operation_record::request(line) {
        Ok(request) => request,
        Err(row) => return row,
    };
    let mut profile = Profile::canonical();
    if let Some(globals) = request.globals {
        let applied = if request.operation.split('.').next() == Some(LOG_MODULE) {
            Err("parse_vllm_log has no replaceable globals".into())
        } else {
            profile.replace_from(&globals)
        };
        if let Err(problem) = applied {
            return response(
                request.id,
                Err(Raised::plain("RequestError", &problem)),
                Vec::new(),
                Vec::new(),
            );
        }
    }
    let outcome = resolve(&request.operation)
        .and_then(|function| call(function, &profile, &request.args, &request.kwargs))
        .map(Record::Object);
    response(request.id, outcome, request.args, request.kwargs)
}

pub use crate::operation_record::render_line as render;

/// `evaluate-jsonl`: every non-blank line, in order.
pub fn evaluate_jsonl(input: &[u8]) -> Result<Vec<u8>, Failure> {
    operation_record::evaluate_jsonl(input, answer)
}
