//! The JSON-lines program of the component (`ABI.md`): `upstream_requirement_api evaluate-jsonl [--input-fd FD]`.
//!
//! One request per line: `{"id", "operation": "packaging24.requirement_main_projection", "input_dto": <typed DTO>, "hash_seed": 0 | 17}`, no other member.
//! One record per request:
//!
//! * business: `{id, scope, projection, input_before, input_after, stdout, stderr}`; `projection` is the typed dict of the captured originals,
//!   `input_before`/`input_after` the typed input around the call, `stdout`/`stderr` the text the construction wrote to those streams;
//! * refusal: `{id, scope, refusal: {kind, detail}}`, for a request this component cannot answer. `kind` is `malformed_request`,
//!   `unsupported_operation`, `unsupported_hash_seed`, `malformed_input_dto` or the name of an [`super::UnsupportedDomain`]. A refusal is never
//!   the business result `accepted: false` and no hash profile is substituted for an unsupported seed.
//!
//! The typed input DTO is the shared one (`crate::dto_decode`), with one widening: the captured two-part set form `["set", members]` (members strictly
//! ascending by compact ASCII JSON, no stated iteration order; membership is all this component observes) is read as `["set", members, "sorted"]`.

use super::projection::{project_input, secret_for_seed, SCOPE};
use crate::dto::encode_record;
use crate::dto_decode::decode_record;
use crate::parser_service::Request;
use agent_runtime_support::text::Failure;
use agent_runtime_support::text::CodePointString as PyStr;
use crate::tagged::Argument;
use agent_runtime_support::json::wire::Record;
use recipe_runtime::operation_record::string;

/// The one operation of this service.
pub const OPERATION: &str = "packaging24.requirement_main_projection";

/// `dto` with every two-part set (`["set", members]`) widened to the three-part form the shared decoder reads, through lists, tuples, sets and dicts.
fn with_two_part_sets_widened(dto: &Record) -> Record {
    let Record::Array(parts) = dto else {
        return dto.clone();
    };
    let tag = match parts.first() {
        Some(Record::String(tag)) => tag.as_str().unwrap_or_default(),
        _ => return dto.clone(),
    };
    let rewrite_all = |data: &Record| match data {
        Record::Array(items) => {
            Record::Array(items.iter().map(with_two_part_sets_widened).collect())
        }
        other => other.clone(),
    };
    match (tag, parts.as_slice()) {
        ("set", [tag, members]) => Record::Array(vec![
            tag.clone(),
            rewrite_all(members),
            string("sorted"),
        ]),
        ("list" | "tuple" | "set", [tag, members, rest @ ..]) => {
            let mut widened = vec![tag.clone(), rewrite_all(members)];
            widened.extend_from_slice(rest);
            Record::Array(widened)
        }
        ("dict", [tag, Record::Array(entries)]) => Record::Array(vec![
            tag.clone(),
            Record::Array(entries.iter().map(rewrite_all).collect()),
        ]),
        _ => dto.clone(),
    }
}

/// The hash seed of a request: a JSON integer.
fn seed_of(value: &Record) -> Option<u32> {
    match value {
        Record::Integer(number) => number.parse().ok(),
        _ => None,
    }
}

/// Answers one request line.
pub fn answer(line: &PyStr) -> Record {
    let request = match Request::read(line, SCOPE, OPERATION, &["hash_seed"]) {
        Ok(request) => request,
        Err(refusal) => return refusal,
    };
    let Some(seed_value) = request.member("hash_seed") else {
        return request.refuse("malformed_request", "the request has no hash_seed");
    };
    let Some(secret) = seed_of(seed_value).and_then(secret_for_seed) else {
        return request.refuse(
            "unsupported_hash_seed",
            "hash_seed must be the integer 0 or 17: the only two explicit hash profiles this component supports",
        );
    };
    let Some(dto) = request.member("input_dto") else {
        return request.refuse("malformed_request", "the request has no input_dto");
    };
    let input = match decode_record(&with_two_part_sets_widened(dto)) {
        Ok(input) => input,
        Err(problem) => {
            return request.refuse("malformed_input_dto", &format!("input_dto: {problem}"))
        }
    };
    let Ok(input_before) = encode_record(&input) else {
        return request.refuse(
            "malformed_input_dto",
            "input_dto is outside the typed profile",
        );
    };
    let source = match input.peel() {
        Argument::Str(source) => Some(source.code_points()),
        _ => None,
    };
    let observation = match project_input(source, &secret) {
        Ok(observation) => observation,
        Err(domain) => return request.refuse(domain.name(), domain.detail()),
    };
    let Ok(input_after) = encode_record(&input) else {
        return request.refuse(
            "malformed_input_dto",
            "input is outside the typed profile after the call",
        );
    };
    let Ok(projection) = encode_record(&observation.projection.to_value()) else {
        return request.refuse(
            "malformed_request",
            "the projection is outside the typed profile",
        );
    };
    request.observed(projection, input_before, input_after, &observation.stderr)
}

/// `evaluate-jsonl`: every non-blank line of `input` answered in order, one JSON line each.
pub fn evaluate_jsonl(input: &[u8]) -> Result<Vec<u8>, Failure> {
    recipe_runtime::operation_record::evaluate_jsonl(input, answer)
}
