//! The common request and response envelope of the requirement and TOML parser services.

use crate::protocol_record::read_points;
use agent_runtime_support::json::wire::Record;
use agent_runtime_support::repr_text::exact::repr_code_points;
use recipe_runtime::operation_record::{object, string};
use agent_runtime_support::text::CodePointString as PyStr;

pub(crate) struct Request {
    id: Record,
    scope: &'static str,
    fields: Record,
}

fn refusal(id: Record, scope: &str, kind: &str, detail: &str) -> Record {
    object([
        ("id", id),
        ("scope", string(scope)),
        ("refusal", object([("kind", string(kind)), ("detail", string(detail))])),
    ])
}

impl Request {
    pub(crate) fn read(
        line: &PyStr,
        scope: &'static str,
        operation: &str,
        extra_members: &[&str],
    ) -> Result<Self, Record> {
        let malformed = |detail: &str| refusal(Record::Null, scope, "malformed_request", detail);
        let value =
            read_points(line).map_err(|error| malformed(&format!("not JSON: {error}")))?;
        let fields @ Record::Object(_) = value else {
            return Err(malformed("the request is not an object"));
        };
        let Some(id) = fields.get("id").cloned() else {
            return Err(malformed("the request has no id"));
        };
        let request = Self { id, scope, fields };
        let unknown = request
            .fields
            .members()
            .iter()
            .find(|(key, _)| {
                !["id", "operation", "input_dto"]
                    .iter()
                    .chain(extra_members)
                    .any(|name| key.as_str() == Some(*name))
            })
            .map(|(key, _)| repr_code_points(key.code_points(), 0));
        if let Some(key) = unknown {
            let detail = format!("the request has a member this service does not take: {key}");
            return Err(request.refuse("malformed_request", &detail));
        }
        match request.member("operation") {
            Some(Record::String(given)) if given.as_str() == Some(operation) => Ok(request),
            Some(Record::String(given)) => {
                let detail = format!("operation must be '{operation}', not {}", repr_code_points(given.code_points(), 0));
                Err(request.refuse("unsupported_operation", &detail))
            }
            _ => Err(request.refuse("malformed_request", "operation must be a string")),
        }
    }

    pub(crate) fn member(&self, name: &str) -> Option<&Record> {
        self.fields.get(name)
    }

    pub(crate) fn refuse(self, kind: &str, detail: &str) -> Record {
        refusal(self.id, self.scope, kind, detail)
    }

    pub(crate) fn observed(
        self,
        projection: Record,
        input_before: Record,
        input_after: Record,
        stderr: &str,
    ) -> Record {
        object([
            ("id", self.id),
            ("scope", string(self.scope)),
            ("projection", projection),
            ("input_before", input_before),
            ("input_after", input_after),
            ("stdout", string("")),
            ("stderr", string(stderr)),
        ])
    }
}
