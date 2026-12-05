//! The two public functions of `classify_failure.py` as a JSON-lines service, schema `classify_failure-api/1`, implementing Root's immutable proposal
//! (`docs/ROOT_ABI_PROPOSAL.json`). `docs/ABI.md` states the contract as implemented.
//!
//! **Request** (one JSON object per line; all six members are required, any other member is refused): `schema`, `id` (a string), `operation`
//! (`classify_failure.load_patterns | classify_failure.matched_lines`), `args_dto` (list DTO), `kwargs_dto` (dict DTO), `globals`
//! (`{"PATTERNS_FILE": ["str", text]}`, echoed verbatim in `globals_after`; the service never reads it: `load_patterns` takes its path as an argument).
//! Arguments are bound as CPython binds them.
//!
//! **Record**: `schema`, `id`, `kind`, `phase`, `owner_call_attempted`, `stdout`, `stderr` (the business streams, always empty: neither function
//! prints), plus per `kind`: `value` (`args_after`, `kwargs_after`, `globals_after`, `value`, `input_ref`), `exception` (`args_after`, `kwargs_after`,
//! `globals_after`, `exception`: the typed graph of [`crate::wheel_api::exception_row`]), `out_of_scope` (`boundary`, `detail`, with the three `*_after`),
//! `transport_failure` (never produced here) and `request_error` (`message`).
//!
//! **`input_ref`** is `null` for a value that is a new object, or the path of the caller object the value *is* (`[{"kind":"args"},{"kind":"list_item","index":0}]`
//! or `[{"kind":"kwargs"},{"kind":"dict_value","index":N}]`), computed from the string operations of the source ([`crate::classify_source::Origin`]).
//! The shared empty-string and one-character-Latin-1 objects of the interpreter are NOT claimed as aliases of an equal argument: such a value is `null`.

use crate::classify_source::{
    load_patterns, matched_lines, Origin, PatternRecord, SourceFailure, DEFAULT_MAX_CHARS,
    DEFAULT_MAX_LINES,
};
use crate::dto::encode_record;
use crate::protocol_record::read_points;
use agent_runtime_support::json::wire::Record;
use agent_runtime_support::repr_text::exact::repr_code_points;
use recipe_runtime::operation_record::{integer, string};
use crate::dto_decode::{decode_args_record, decode_kwargs_record};
use crate::http_direct::PyException;
use crate::wheel_api::exception_row;
use agent_runtime_support::text::Failure;
use agent_runtime_support::json::call::{required, Param, Signature};
use agent_runtime_support::serde_json::Value;
use agent_runtime_support::text::CodePointString as PyStr;
use crate::tagged::{ArgumentMap, Argument};

pub const SCHEMA: &str = "classify_failure-api/1";
pub const MODULE: &str = "classify_failure";
const REQUEST_MEMBERS: [&str; 6] = [
    "schema",
    "id",
    "operation",
    "args_dto",
    "kwargs_dto",
    "globals",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    LoadPatterns,
    MatchedLines,
}

fn default_max_lines() -> Value {
    Value::from(DEFAULT_MAX_LINES)
}
fn default_max_chars() -> Value {
    Value::from(DEFAULT_MAX_CHARS)
}

impl Operation {
    fn named(name: &str) -> Option<Operation> {
        match name {
            "load_patterns" => Some(Operation::LoadPatterns),
            "matched_lines" => Some(Operation::MatchedLines),
            _ => None,
        }
    }

    fn signature(self) -> Signature {
        const LOAD: &[Param] = &[required("path")];
        const MATCHED: &[Param] = &[
            required("text"),
            required("pattern"),
            Param {
                name: "max_lines",
                default: Some(default_max_lines),
            },
            Param {
                name: "max_chars",
                default: Some(default_max_chars),
            },
        ];
        let (name, params) = match self {
            Operation::LoadPatterns => ("load_patterns", LOAD),
            Operation::MatchedLines => ("matched_lines", MATCHED),
        };
        Signature {
            name,
            params,
            rest: false,
        }
    }
}

fn request_error(id: Record, message: &str) -> Record {
    let mut row = Record::Object(Vec::new());
    row.set("schema", string(SCHEMA));
    row.set("id", id);
    row.set("kind", string("request_error"));
    row.set("phase", string("request"));
    row.set("owner_call_attempted", Record::Bool(false));
    row.set("stdout", string(""));
    row.set("stderr", string(""));
    row.set("message", string(message));
    row
}

struct Request {
    id: Record,
    operation: Operation,
    args: Vec<Argument>,
    kwargs: ArgumentMap,
    globals: Record,
}

fn valid_globals(globals: &Record) -> bool {
    let dict @ Record::Object(_) = globals else {
        return false;
    };
    if dict.members().len() != 1 {
        return false;
    }
    matches!(
        dict.get("PATTERNS_FILE"),
        Some(Record::Array(items))
            if items.len() == 2 && items[0] == string("str") && matches!(items[1], Record::String(_))
    )
}

fn parse_line(line: &PyStr) -> Result<Request, Record> {
    let parsed = read_points(line)
        .map_err(|error| request_error(Record::Null, &format!("not JSON: {error}")))?;
    let members @ Record::Object(_) = parsed else {
        return Err(request_error(Record::Null, "the request is not an object"));
    };
    let id = members.get("id").cloned().unwrap_or(Record::Null);
    if let Some((key, _)) = members
        .members()
        .iter()
        .find(|(key, _)| !REQUEST_MEMBERS.iter().any(|known| key.as_str() == Some(*known)))
    {
        return Err(request_error(
            id,
            &format!(
                "the request has a member this service does not take: {}",
                repr_code_points(key.code_points(), 0)
            ),
        ));
    }
    if !matches!(id, Record::String(_)) {
        return Err(request_error(Record::Null, "id must be a string"));
    }
    for member in REQUEST_MEMBERS {
        if members.get(member).is_none() {
            return Err(request_error(
                id,
                &format!("the request lacks the member '{member}'"),
            ));
        }
    }
    if members.get("schema") != Some(&string(SCHEMA)) {
        return Err(request_error(id, &format!("schema must be '{SCHEMA}'")));
    }
    let Some(Record::String(operation)) = members.get("operation") else {
        return Err(request_error(
            id,
            "operation must be a string 'module.function'",
        ));
    };
    let operation = operation.as_str().unwrap_or_default();
    let (module, name) = operation
        .split_once('.')
        .unwrap_or((operation, ""));
    let known = if module == MODULE {
        Operation::named(name)
    } else {
        None
    };
    let Some(operation) = known else {
        return Err(request_error(
            id,
            &format!("unknown operation {}", PyStr::new(operation).repr()),
        ));
    };
    let globals = members.get("globals").cloned().unwrap_or(Record::Null);
    if !valid_globals(&globals) {
        return Err(request_error(
            id,
            "globals must be {\"PATTERNS_FILE\": [\"str\", text]} and nothing else",
        ));
    }
    let args = decode_args_record(members.get("args_dto").unwrap_or(&Record::Null))
        .map_err(|problem| request_error(id.clone(), &format!("args_dto: {problem}")))?;
    let kwargs = decode_kwargs_record(members.get("kwargs_dto").unwrap_or(&Record::Null))
        .map_err(|problem| request_error(id.clone(), &format!("kwargs_dto: {problem}")))?;
    Ok(Request {
        id,
        operation,
        args,
        kwargs,
        globals,
    })
}

enum Ended {
    Value { value: Argument, input_ref: Record },
    Exception(Box<PyException>),
    OutOfScope { boundary: String, detail: String },
}

fn path_item(kind: &str, index: Option<usize>) -> Record {
    let mut item = Record::Object(Vec::new());
    item.set("kind", string(kind));
    if let Some(index) = index {
        item.set("index", integer(index));
    }
    item
}

/// The observation-graph path of the object bound to the first parameter (`text`).
fn text_path(request: &Request) -> Record {
    if !request.args.is_empty() {
        return Record::Array(vec![
            path_item("args", None),
            path_item("list_item", Some(0)),
        ]);
    }
    let index = request
        .kwargs
        .iter()
        .position(|(key, _)| key.equals("text"))
        .unwrap_or(0);
    Record::Array(vec![
        path_item("kwargs", None),
        path_item("dict_value", Some(index)),
    ])
}

fn pattern_value(pattern: &PatternRecord) -> Argument {
    let mut record = ArgumentMap::new();
    record.set("signature", Argument::Str(pattern.signature.clone()));
    for (key, value) in pattern.optional_fields() {
        record.set(key, Argument::str(value));
    }
    Argument::Dict(record)
}

fn run(request: &Request, bound: &[Argument]) -> Ended {
    match request.operation {
        Operation::LoadPatterns => match load_patterns(&bound[0]) {
            Ok(loaded) => Ended::Value {
                value: Argument::List(loaded.patterns.iter().map(pattern_value).collect()),
                input_ref: Record::Null,
            },
            Err(failure) => failed(failure),
        },
        Operation::MatchedLines => {
            match matched_lines(&bound[0], &bound[1], &bound[2], &bound[3]) {
                Ok(result) => Ended::Value {
                    value: Argument::str(&result.text),
                    input_ref: if result.origin == Origin::Text {
                        text_path(request)
                    } else {
                        Record::Null
                    },
                },
                Err(failure) => failed(failure),
            }
        }
    }
}

fn failed(failure: SourceFailure) -> Ended {
    match failure {
        SourceFailure::Raised(error) => Ended::Exception(error),
        SourceFailure::OutOfScope { boundary, detail } => Ended::OutOfScope {
            boundary: boundary.to_string(),
            detail,
        },
    }
}

fn record(request: &Request, ended: Ended) -> Record {
    let dto = |value: &Argument| encode_record(value).unwrap_or(Record::Null);
    let mut row = Record::Object(Vec::new());
    row.set("schema", string(SCHEMA));
    row.set("id", request.id.clone());
    let kind = match &ended {
        Ended::Value { .. } => "value",
        Ended::Exception(_) => "exception",
        Ended::OutOfScope { .. } => "out_of_scope",
    };
    row.set("kind", string(kind));
    row.set("phase", string("direct_call_attempt"));
    row.set("owner_call_attempted", Record::Bool(true));
    row.set("stdout", string(""));
    row.set("stderr", string(""));
    row.set("args_after", dto(&Argument::List(request.args.clone())));
    row.set("kwargs_after", dto(&Argument::Dict(request.kwargs.clone())));
    row.set("globals_after", request.globals.clone());
    match ended {
        Ended::Value { value, input_ref } => {
            row.set("value", dto(&value));
            row.set("input_ref", input_ref);
        }
        Ended::Exception(error) => {
            row.set("exception", exception_row(&error, false))
        }
        Ended::OutOfScope { boundary, detail } => {
            row.set("boundary", string(&boundary));
            row.set("detail", string(&detail));
        }
    }
    row
}

/// Answers one request line.
pub fn answer(line: &PyStr) -> Record {
    let request = match parse_line(line) {
        Ok(request) => request,
        Err(row) => return row,
    };
    let signature = request.operation.signature();
    let ended = match signature.bind_values(
        &request.args,
        request.kwargs.iter().map(|(key, value)| (key, value)),
    ) {
        Err(failure) => Ended::Exception(Box::new(crate::py_errors::utf8_binding_error(failure))),
        Ok(bound) => {
            let values: Vec<Argument> = (0..signature.params.len())
                .map(|i| bound[i].as_ref().clone())
                .collect();
            run(&request, &values)
        }
    };
    record(&request, ended)
}

/// `evaluate-jsonl`: every non-blank line answered in order, one JSON line each.
pub fn evaluate_jsonl(input: &[u8]) -> Result<Vec<u8>, Failure> {
    crate::protocol_record::evaluate_jsonl(input, answer)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(args: &str, kwargs: &str, operation: &str) -> Record {
        let line = format!(
            r#"{{"schema":"{SCHEMA}","id":"t","operation":"classify_failure.{operation}","args_dto":{args},"kwargs_dto":{kwargs},"globals":{{"PATTERNS_FILE":["str","/x/scripts/../failure_patterns.yaml"]}}}}"#
        );
        match answer(&PyStr::new(&line)) {
            row @ Record::Object(_) => row,
            other => panic!("{other:?}"),
        }
    }

    fn member<'a>(row: &'a Record, key: &str) -> &'a Record {
        row.get(key).unwrap_or_else(|| panic!("no member {key}"))
    }

    #[test]
    fn a_value_that_is_the_caller_text_names_its_argument_path_and_a_new_string_is_null() {
        let row = ask(
            r#"["list",[["str","ababa"],["str","(?=aba)"]]]"#,
            r#"["dict",[]]"#,
            "matched_lines",
        );
        assert_eq!(member(&row, "kind"), &string("value"));
        let expected = Record::Array(vec![
            path_item("args", None),
            path_item("list_item", Some(0)),
        ]);
        assert_eq!(member(&row, "input_ref"), &expected);
        let row = ask(
            r#"["list",[["str","  a FAIL  "],["str","FAIL"]]]"#,
            r#"["dict",[]]"#,
            "matched_lines",
        );
        assert_eq!(member(&row, "input_ref"), &Record::Null);
        let row = ask(
            r#"["list",[["str","a\nb"],["str","a.b"]]]"#,
            r#"["dict",[]]"#,
            "matched_lines",
        );
        assert_eq!(member(&row, "value"), &crate::dto::wire_tag("str", string("")));
        assert_eq!(member(&row, "input_ref"), &Record::Null);
        assert_eq!(member(&row, "globals_after"), &decode_args_globals());
    }

    fn decode_args_globals() -> Record {
        let mut globals = Record::Object(Vec::new());
        globals.set(
            "PATTERNS_FILE",
            Record::Array(vec![
                string("str"),
                string("/x/scripts/../failure_patterns.yaml"),
            ]),
        );
        globals
    }

    #[test]
    fn keyword_text_is_named_by_its_position_among_the_keywords_and_exceptions_are_graphs() {
        let row = ask(
            r#"["list",[]]"#,
            r#"["dict",[[["str","pattern"],["str","(?=a)"]],[["str","text"],["str","a"]]]]"#,
            "matched_lines",
        );
        let expected = Record::Array(vec![
            path_item("kwargs", None),
            path_item("dict_value", Some(1)),
        ]);
        assert_eq!(member(&row, "input_ref"), &expected);
        let row = ask(
            r#"["list",[["str","text"],["str","["]]]"#,
            r#"["dict",[]]"#,
            "matched_lines",
        );
        assert_eq!(member(&row, "kind"), &string("out_of_scope"));
        assert_eq!(member(&row, "boundary"), &string("pattern_compile"));
        let row = ask(r#"["list",[]]"#, r#"["dict",[]]"#, "matched_lines");
        assert_eq!(member(&row, "kind"), &string("exception"));
    }

    #[test]
    fn the_request_shape_is_strict() {
        let row = match answer(&PyStr::new(
            r#"{"schema":"classify_failure-api/1","id":"t","operation":"classify_failure.load_patterns"}"#,
        )) {
            row @ Record::Object(_) => row,
            other => panic!("{other:?}"),
        };
        assert_eq!(member(&row, "kind"), &string("request_error"));
        let row = ask(
            r#"["list",[["str","/definitely/not/here"]]]"#,
            r#"["dict",[]]"#,
            "load_patterns",
        );
        assert_eq!(member(&row, "kind"), &string("exception"));
    }
}
