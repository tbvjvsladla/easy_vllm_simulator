//! `recipe_functional_api`: the six `functional_smoke` operations as a JSON-lines service, wire-compatible with the other recipe services.
//!
//! * `constants`: the four module constants, keyed by owner.
//! * `evaluate-jsonl`: one request per line `{id, operation, args, kwargs, globals?}` with `operation` one of
//!   `functional_smoke.{_post_chat, _first_choice, _check_completion, _check_reasoning, _check_tool_call, smoke}`; one record per request:
//!   `{id, kind: "value", value, stdout, stderr, args_after, kwargs_after}` or `{id, kind: "exception", type, message, exception_chain,
//!   stdout, stderr, args_after, kwargs_after}`. `globals` is a member of its own (never a business keyword): its members may only be the
//!   four module constants (any JSON value replaces one for the call). The HTTP exchange of `_post_chat`/`smoke` is real.

use crate::escalation::Raised;
use crate::functional_smoke::{call, Constants, Function, Observe, Plain, MODULE};
use crate::operation_record::{self, object, response};
use agent_runtime_support::text::Failure;
use agent_runtime_support::text::CodePointString as PyStr;
use agent_runtime_support::json::wire::Record;

/// The module constants, keyed by owner.
pub fn constants() -> Record {
    object([(MODULE, Constants::canonical().to_value())])
}

/// Resolves `functional_smoke.function`.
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

/// Answers one request line (the HTTP it asks for is made).
pub fn answer(line: &PyStr, observer: &mut dyn Observe) -> Record {
    let request = match operation_record::request(line) {
        Ok(request) => request,
        Err(row) => return row,
    };
    let mut constants = Constants::canonical();
    if let Some(globals) = request.globals {
        if let Err(problem) = constants.replace_from(&globals) {
            return response(
                request.id,
                Err(Raised::plain("RequestError", &problem)),
                Vec::new(),
                Vec::new(),
            );
        }
    }
    let outcome = resolve(&request.operation).and_then(|function| {
        call(function, observer, &constants, &request.args, &request.kwargs)
    });
    response(request.id, outcome, request.args, request.kwargs)
}

pub use crate::operation_record::render_line as render;

/// `evaluate-jsonl`: every non-blank line, in order.
pub fn evaluate_jsonl(input: &[u8]) -> Result<Vec<u8>, Failure> {
    operation_record::evaluate_jsonl(input, |line| answer(line, &mut Plain))
}
