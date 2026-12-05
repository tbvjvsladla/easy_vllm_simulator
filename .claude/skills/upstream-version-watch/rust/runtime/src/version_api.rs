//! The two functions of `resolve_torch_pin.py` that stage A ports (`norm_prefix`, `pick_bound`) as a JSON-lines service (`ABI.md` of the R35 round):
//! one request per line `{id, operation, args_dto?, kwargs_dto?}` with `operation` `resolve_torch_pin.<function>`; one record per request, with the
//! typed value (or the exception with its whole chain and constructor arguments), `input_ref` (the origin of an original-input return), the two
//! streams (always empty: the functions print nothing) and the arguments after the call (never modified).

use crate::dto::encode_record;
use crate::dto_decode::decode_optional_record_call;
use crate::torch_pin::{norm_prefix, pick_bound, Raised, Returned, MODULE};
use agent_runtime_support::text::Failure;
use crate::protocol_record::read_points;
use agent_runtime_support::json::wire::Record;
use agent_runtime_support::repr_text::exact::repr_code_points;
use recipe_runtime::operation_record::{string};
use crate::protocol_record::text;
use agent_runtime_support::text::CodePointString as PyStr;
use crate::tagged::{ArgumentMap, Argument};

/// The two functions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Function {
    NormPrefix,
    PickBound,
}

impl Function {
    pub fn named(name: &str) -> Option<Function> {
        Some(match name {
            "norm_prefix" => Function::NormPrefix,
            "pick_bound" => Function::PickBound,
            _ => return None,
        })
    }

    /// Runs the function: the typed result of the call.
    pub fn call(self, args: &[Argument], kwargs: &ArgumentMap) -> Result<Returned, Raised> {
        match self {
            Function::NormPrefix => norm_prefix(args, kwargs),
            Function::PickBound => pick_bound(args, kwargs),
        }
    }
}

/// Resolves `resolve_torch_pin.function` (`Err` is the exception the failed lookup raises).
pub fn resolve_operation(operation: &str) -> Result<Function, Raised> {
    let (module, name) = operation.split_once('.').unwrap_or((operation, ""));
    if module != MODULE {
        return Err(Raised::builtin(
            "ModuleNotFoundError",
            &format!("No module named '{module}'"),
        ));
    }
    Function::named(name).ok_or_else(|| {
        Raised::builtin(
            "AttributeError",
            &format!("module '{module}' has no attribute '{name}'"),
        )
    })
}

/// A request that passed the shape checks.
pub struct Request {
    pub id: Record,
    pub operation: String,
    pub args: Vec<Argument>,
    pub kwargs: ArgumentMap,
}

fn refused(id: Record, message: &str) -> Record {
    record(
        id,
        Err(Raised::builtin("RequestError", message)),
        &[],
        &ArgumentMap::new(),
    )
}

/// Reads one request line. `Err` is the finished record to answer with.
pub fn parse_request(line: &PyStr) -> Result<Request, Record> {
    let request = match read_points(line) {
        Ok(request) => request,
        Err(error) => return Err(refused(Record::Null, &format!("not JSON: {error}"))),
    };
    let members @ Record::Object(_) = request else {
        return Err(refused(Record::Null, "the request is not an object"));
    };
    let Some(id) = members.get("id").cloned() else {
        return Err(refused(Record::Null, "the request has no id"));
    };
    for (key, _) in members.members() {
        let known = ["id", "operation", "args_dto", "kwargs_dto"]
            .iter()
            .any(|name| key.as_str() == Some(*name));
        if !known {
            return Err(refused(
                id,
                &format!(
                    "the request has a member this service does not take: {}",
                    repr_code_points(key.code_points(), 0)
                ),
            ));
        }
    }
    let Some(Record::String(operation)) = members.get("operation") else {
        return Err(refused(id, "operation must be a string 'module.function'"));
    };
    let (args, kwargs) =
        decode_optional_record_call(&members).map_err(|problem| refused(id.clone(), &problem))?;
    Ok(Request {
        id,
        operation: operation.as_str().unwrap_or_default().to_owned(),
        args,
        kwargs,
    })
}

/// The typed record of a returned value: `{value, input_ref}` members as the service writes them (also the benchmark's per-call result).
pub fn typed_result(returned: &Returned) -> Result<(Record, Record), String> {
    let value = encode_record(&returned.value)?;
    let origin = match &returned.origin {
        Some(origin) => origin.to_record(),
        None => Record::Null,
    };
    Ok((value, origin))
}

/// `exception_chain`: one row per exception, the saved originals' shape.
fn chain_value(error: &Raised) -> Record {
    let last = error.rows.len() - 1;
    Record::Array(
        error
            .rows
            .iter()
            .enumerate()
            .map(|(at, row)| {
                let mut out = Record::Object(Vec::new());
                out.set("type", string(&row.class));
                out.set("module", string(&row.module));
                out.set("message", Record::String(text(&row.message)));
                out.set("suppress_context", Record::Bool(false));
                out.set(
                    "relation",
                    if at == last {
                        Record::Null
                    } else {
                        string("context")
                    },
                );
                out.set(
                    "args",
                    encode_record(&Argument::Tuple(row.args.clone())).unwrap_or(Record::Null),
                );
                out
            })
            .collect(),
    )
}

/// The answer of a call.
pub fn record(
    id: Record,
    outcome: Result<Returned, Raised>,
    args: &[Argument],
    kwargs: &ArgumentMap,
) -> Record {
    let mut row = Record::Object(Vec::new());
    row.set("id", id);
    let shown = outcome.and_then(|returned| {
        typed_result(&returned).map_err(|refusal| Raised::builtin("TypeError", &refusal))
    });
    match shown {
        Ok((value, origin)) => {
            row.set("kind", string("value"));
            row.set("value", value);
            row.set("input_ref", origin);
        }
        Err(error) => {
            row.set("kind", string("exception"));
            row.set("type", string(&error.rows[0].class));
            row.set("module", string(&error.rows[0].module));
            row.set("message", Record::String(text(&error.rows[0].message)));
            row.set("exception_chain", chain_value(&error));
        }
    }
    row.set("stdout", string(""));
    row.set("stderr", string(""));
    row.set(
        "args_after",
        encode_record(&Argument::List(args.to_vec())).unwrap_or(Record::Null),
    );
    row.set(
        "kwargs_after",
        encode_record(&Argument::Dict(kwargs.clone())).unwrap_or(Record::Null),
    );
    row
}

/// Answers one request line.
pub fn answer(line: &PyStr) -> Record {
    let request = match parse_request(line) {
        Ok(request) => request,
        Err(row) => return row,
    };
    let outcome = match resolve_operation(&request.operation) {
        Err(error) => Err(error),
        Ok(function) => function.call(&request.args, &request.kwargs),
    };
    record(request.id, outcome, &request.args, &request.kwargs)
}

/// `evaluate-jsonl`: every non-blank line of `input` answered in order, one JSON line each.
pub fn evaluate_jsonl(input: &[u8]) -> Result<Vec<u8>, Failure> {
    crate::protocol_record::evaluate_jsonl(input, answer)
}
