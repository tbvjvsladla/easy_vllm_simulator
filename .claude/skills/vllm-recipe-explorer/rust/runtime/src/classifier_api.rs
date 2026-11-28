//! `recipe_classifier_api`: the three functions of `sim_classify.py` as a JSON-lines service, wire-compatible with the other
//! recipe services. `constants` writes one flat object (`GIB`, `OOM_SIGNATURES`); `evaluate-jsonl` reads one request per line,
//! `{id, operation: "sim_classify.<function>", args, kwargs}`, and writes exactly one record per request, in order:
//! `{id, kind: "value", value, stdout, stderr, args_after, kwargs_after}` or `{id, kind: "exception", type, message, ...}`.
//! Requests are decoded with the object-preserving JSON decoder (a literal `NaN` is the one object `json.loads` returns). The
//! functions are pure: `stdout` and `stderr` are empty, and the arguments are left as they were supplied. Arguments are bound
//! before any body runs, with CPython's order and messages.

use crate::classifier::{self, GIB, OOM_SIGNATURES};
use crate::operation_record::{bind, integer, reply, string, text, Members, ObjectFields};
use std::borrow::Cow;
use crate::pyexpr::Res;
use agent_runtime_support::text::Failure;
use agent_runtime_support::json::call::{optional, required, Param, Signature};
use crate::api::{read_request, request_bytes, WireRequest};
use agent_runtime_support::text::CodePointString as PyStr;
use agent_runtime_support::json::wire::Record;
use agent_runtime_support::serde_json::Value;

type Body = fn(&[Cow<'_, Record>]) -> Res<Record>;

/// A function of `sim_classify`.
pub struct Function {
    pub name: &'static str,
    pub params: &'static [Param],
    pub body: Body,
}

fn none() -> Value {
    Value::Null
}

pub const FUNCTIONS: &[Function] = &[
    Function {
        name: "_profile_gib",
        params: &[required("profile"), required("key")],
        body: |c| {
            classifier::profile_gib(&c[0], &c[1])
                .map(|found| found.map_or(Record::Null, Record::Float))
        },
    },
    Function {
        name: "kv_fit_check",
        params: &[required("trial_result"), required("typical_request_tokens")],
        body: |c| classifier::kv_fit_check(&c[0], &c[1]).map(Record::Object),
    },
    Function {
        name: "classify",
        params: &[
            required("trial_result"),
            required("budget_gib"),
            required("safety_margin"),
            optional("typical_request_tokens", none),
        ],
        body: |c| classifier::classify_request(&c[0], &c[1], &c[2], &c[3]).map(Record::Object),
    },
];

/// The module `sim_classify`.
pub const MODULE: &str = "sim_classify";

/// Resolves `sim_classify.function`; the failure is the `AttributeError`/`ModuleNotFoundError` of the lookup.
pub fn resolve(operation: &str) -> Result<&'static Function, Failure> {
    let (module, name) = operation.split_once('.').unwrap_or((operation, ""));
    if module != MODULE {
        return Err(Failure::new(
            "ModuleNotFoundError",
            &format!("No module named '{module}'"),
        ));
    }
    FUNCTIONS
        .iter()
        .find(|function| function.name == name)
        .ok_or_else(|| {
            Failure::new(
                "AttributeError",
                &format!("module '{module}' has no attribute '{name}'"),
            )
        })
}

impl Function {
    /// Binds and runs.
    pub fn call(&self, args: &[Record], kwargs: &Members) -> Res<Record> {
        let signature = Signature {
            name: self.name,
            params: self.params,
            rest: false,
        };
        let bound = bind(&signature, args, kwargs)?;
        (self.body)(&bound)
    }
}

/// The module constants as one flat object.
pub fn constants() -> Record {
    let mut all = Members::new();
    all.set("GIB", integer(GIB));
    all.set(
        "OOM_SIGNATURES",
        Record::Array(
            OOM_SIGNATURES
                .iter()
                .map(|text| string(text))
                .collect(),
        ),
    );
    Record::Object(all)
}

fn record(id: Record, outcome: Res<Record>, args: Vec<Record>, kwargs: Members) -> Record {
    match outcome {
        Ok(value) => reply(id, [("kind", string("value")), ("value", value)], args, kwargs),
        Err(error) => reply(id, [
            ("kind", string("exception")),
            ("type", string(error.class)),
            ("message", Record::String(text(&error.message))),
        ], args, kwargs),
    }
}

fn request_record(id: Record, message: &str) -> Record {
    record(id, Err(Failure::new("RequestError", message)), Vec::new(), Vec::new())
}

/// Answers one request line.
pub fn answer(line: &PyStr) -> Record {
    let bytes = match request_bytes(line) {
        Ok(bytes) => bytes,
        Err(error) => return request_record(Record::Null, &error),
    };
    let document = match read_request(&bytes) {
        Ok(document) => document,
        Err(error) => return request_record(Record::Null, &error),
    };
    let request = match WireRequest::parse(&document, None) {
        Ok(request) => request,
        Err((id, message)) => return request_record(id.map_or(Record::Null, Record::decode), &message),
    };
    let args: Vec<_> = request.args.iter().map(Record::decode).collect();
    let kwargs = request.kwargs.iter().map(|(key, value)| {
        (key.clone().into_owned(), Record::decode(value))
    }).collect();
    let outcome = resolve(request.operation).and_then(|function| function.call(&args, &kwargs));
    record(Record::decode(request.id), outcome, args, kwargs)
}
