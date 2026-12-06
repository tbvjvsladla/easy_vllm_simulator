//! The five functions of `resolve_ngc_tag.py` as a JSON-lines service (the ABI of `version_api`, one request per line
//! `{id, operation, args_dto?, kwargs_dto?}` with `operation` `resolve_ngc_tag.<function>`): one record per request with the typed value (or the
//! exception with its constructor arguments, its attributes such as `name`/`obj` of an `AttributeError`, and `input_ref`, the origin of an
//! original-input return), the two streams (always empty: the functions print nothing) and the arguments after the call (never modified).
//! `inspect_env` runs the real `docker` found on this process's `PATH`; the timeout is the original's 90 seconds.

use agent_runtime_support::json::wire::Record;
use recipe_runtime::operation_record::string;

use crate::dto::encode_record;
use crate::ngc_inspect::{Docker, ProcessDocker};
use crate::ngc_tag::{
    gen_candidates_dto, inspect_env_dto, is_tuple_prefix, norm, release_tuple, Call, Raised, Where,
    MODULE,
};
use crate::tagged::{Argument, ArgumentMap};
use crate::torch_pin::Returned;
use crate::version_api::{parse_request, typed_result};
use recipe_runtime::error::{Error as OperationError, ErrorKind};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Function {
    ReleaseTuple,
    Norm,
    IsTuplePrefix,
    InspectEnv,
    GenCandidates,
}

impl Function {
    pub fn named(name: &str) -> Option<Function> {
        Some(match name {
            "release_tuple" => Function::ReleaseTuple,
            "norm" => Function::Norm,
            "is_tuple_prefix" => Function::IsTuplePrefix,
            "inspect_env" => Function::InspectEnv,
            "gen_candidates" => Function::GenCandidates,
            _ => return None,
        })
    }

    pub fn call(
        self,
        docker: &dyn Docker,
        args: &[Argument],
        kwargs: &ArgumentMap,
    ) -> Call<Returned> {
        match self {
            Function::ReleaseTuple => release_tuple(args, kwargs),
            Function::Norm => norm(args, kwargs),
            Function::IsTuplePrefix => is_tuple_prefix(args, kwargs),
            Function::InspectEnv => inspect_env_dto(docker, args, kwargs),
            Function::GenCandidates => gen_candidates_dto(args, kwargs),
        }
    }
}

/// Resolves `resolve_ngc_tag.function`.
pub fn resolve_operation(operation: &str) -> Call<Function> {
    let (module, name) = operation.split_once('.').unwrap_or((operation, ""));
    if module != MODULE {
        return Err(Raised::builtin(
            ErrorKind::ModuleNotFound,
            &format!("No module named '{module}'"),
            Where::Elsewhere,
        ));
    }
    Function::named(name).ok_or_else(|| {
        Raised::builtin(
            ErrorKind::Attribute,
            &format!("module '{module}' has no attribute '{name}'"),
            Where::Elsewhere,
        )
    })
}

fn chain_row(error: &Raised) -> Record {
    let mut out = Record::Object(Vec::new());
    let (class, module, message, args, attributes) = match error {
        Raised::Exception(row) => (
            row.kind.class().to_string(),
            row.module.to_string(),
            row.message.clone(),
            Argument::Tuple(row.args.clone()),
            row.attributes.clone(),
        ),
        Raised::Limit(detail) => (
            "ResourceLimit".to_string(),
            "resolve_ngc_tag_port".to_string(),
            detail.clone(),
            Argument::Tuple(vec![Argument::str(detail)]),
            Vec::new(),
        ),
    };
    let mut shown = Record::Object(Vec::new());
    for (name, value) in attributes {
        shown.set(name, encode_record(&value).unwrap_or(Record::Null));
    }
    out.set("type", string(&class));
    out.set("module", string(&module));
    out.set("message", string(&message));
    out.set("suppress_context", Record::Bool(false));
    out.set("relation", Record::Null);
    out.set("args", encode_record(&args).unwrap_or(Record::Null));
    out.set("attributes", shown);
    out.set("dict", Record::Object(Vec::new()));
    out
}

/// The answer of a call.
pub fn record(
    id: Record,
    outcome: Call<Returned>,
    args: &[Argument],
    kwargs: &ArgumentMap,
) -> Record {
    let mut row = Record::Object(Vec::new());
    row.set("id", id);
    let shown = outcome.and_then(|returned| {
        typed_result(&returned)
            .map_err(|refusal| Raised::builtin(ErrorKind::Type, &refusal, Where::Elsewhere))
    });
    match shown {
        Ok((value, origin)) => {
            row.set("kind", string("value"));
            row.set("value", value);
            row.set("input_ref", origin);
        }
        Err(error) => {
            let top = chain_row(&error);
            row.set("kind", string("exception"));
            for key in ["type", "module", "message"] {
                row.set(key, top.get(key).cloned().unwrap_or(Record::Null));
            }
            row.set("exception_chain", Record::Array(vec![top]));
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

/// Answers one request line on `docker`.
pub fn answer_with(line: &[u8], docker: &dyn Docker) -> Record {
    let request = match parse_request(line) {
        Ok(request) => request,
        Err(row) => return row,
    };
    let outcome = resolve_operation(&request.operation)
        .and_then(|function| function.call(docker, &request.args, &request.kwargs));
    record(request.id, outcome, &request.args, &request.kwargs)
}

/// `evaluate-jsonl`: every non-blank line of `input` answered in order, one JSON line each, with the real Docker boundary.
pub fn evaluate_jsonl(input: &[u8]) -> Result<Vec<u8>, OperationError> {
    evaluate_with(input, &ProcessDocker::default())
}

/// [`evaluate_jsonl`] on any Docker boundary (the checks' stand-in).
pub fn evaluate_with(input: &[u8], docker: &dyn Docker) -> Result<Vec<u8>, OperationError> {
    recipe_runtime::operation_record::evaluate_jsonl(input, |line| answer_with(line, docker))
}
