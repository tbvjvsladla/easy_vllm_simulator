//! The JSON-lines program of the component (`ABI.md`): `upstream_toml_api evaluate-jsonl [--input-fd FD]`.
//!
//! One request per line, exactly three members: `{"id", "operation": "tomllib.loads.default", "input_dto": ["str", text]}`. The reference run is
//! `PYTHONHASHSEED=0`; the parser's result does not depend on the hash seed (tables keep insertion order), so a request carries no seed.
//! One record per request:
//!
//! * business: `{id, scope, projection, input_before, input_after, stdout, stderr}` with exactly these seven members; `projection` is
//!   `{"kind": "value", "value": <typed TOML value>}` or `{"kind": "exception", type, module, message, args, exception_chain}` (see
//!   [`super::projection`]), `input_before`/`input_after` the typed input around the call, `stdout`/`stderr` the text the call wrote (always empty);
//! * refusal: `{id, scope, refusal: {kind, detail}}` with no projection, for a request this component cannot answer. `kind` is `malformed_request`,
//!   `unsupported_operation`, `malformed_input_dto`, `non_text_input` or the name of an [`super::UnsupportedDomain`]. A refusal is never the business
//!   result of a parse.

use super::projection::{observe_loads_points, SCOPE};
use crate::dto::encode_record;
use agent_runtime_support::json::wire::Record;
use crate::dto_decode::decode_record;
use crate::parser_service::Request;
use agent_runtime_support::text::Failure;
use agent_runtime_support::text::CodePointString as PyStr;
use crate::tagged::Argument;

/// The one operation of this service.
pub const OPERATION: &str = "tomllib.loads.default";

/// Answers one request line.
pub fn answer(line: &PyStr) -> Record {
    let request = match Request::read(line, SCOPE, OPERATION, &[]) {
        Ok(request) => request,
        Err(refusal) => return refusal,
    };
    let Some(dto) = request.member("input_dto") else {
        return request.refuse("malformed_request", "the request has no input_dto");
    };
    let input = match decode_record(dto) {
        Ok(input) => input,
        Err(problem) => {
            return request.refuse("malformed_input_dto", &format!("input_dto: {problem}"))
        }
    };
    let Argument::Str(text) = input.peel() else {
        return request.refuse(
            "non_text_input",
            "input_dto must be [\"str\", text]: the parser consumes the text its fetch returns, so no other argument type is modelled",
        );
    };
    let Ok(input_before) = encode_record(&input) else {
        return request.refuse(
            "malformed_input_dto",
            "input_dto is outside the typed profile",
        );
    };
    let projection = match observe_loads_points(text.code_points()) {
        Ok(projection) => projection,
        Err(domain) => return request.refuse(domain.name(), domain.detail()),
    };
    let Ok(input_after) = encode_record(&input) else {
        return request.refuse(
            "malformed_input_dto",
            "input is outside the typed profile after the call",
        );
    };
    request.observed(projection, input_before, input_after, "")
}

/// `evaluate-jsonl`: every non-blank line of `input` answered in order, one JSON line each.
pub fn evaluate_jsonl(input: &[u8]) -> Result<Vec<u8>, Failure> {
    recipe_runtime::operation_record::evaluate_jsonl(input, answer)
}
