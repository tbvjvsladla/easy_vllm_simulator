//! The common request and response envelope of the requirement and TOML parser services.

use agent_runtime_support::pyjson::loads_text_objects;
use agent_runtime_support::text::CodePointString as PyStr;
use agent_runtime_support::pyvalue::{PyDict, PyValue};

pub(crate) struct Request {
    id: PyValue,
    scope: &'static str,
    fields: PyDict,
}

fn refusal(id: PyValue, scope: &str, kind: &str, detail: &str) -> PyValue {
    let mut why = PyDict::new();
    why.set("kind", PyValue::str(kind));
    why.set("detail", PyValue::str(detail));
    let mut row = PyDict::new();
    row.set("id", id);
    row.set("scope", PyValue::str(scope));
    row.set("refusal", PyValue::Dict(why));
    PyValue::Dict(row)
}

impl Request {
    pub(crate) fn read(
        line: &PyStr,
        scope: &'static str,
        operation: &str,
        extra_members: &[&str],
    ) -> Result<Self, PyValue> {
        let malformed = |detail: &str| refusal(PyValue::None, scope, "malformed_request", detail);
        let value =
            loads_text_objects(line).map_err(|error| malformed(&format!("not JSON: {error}")))?;
        let PyValue::Dict(fields) = value else {
            return Err(malformed("the request is not an object"));
        };
        let Some(id) = fields.get("id").cloned() else {
            return Err(malformed("the request has no id"));
        };
        let request = Self { id, scope, fields };
        let unknown = request
            .fields
            .iter()
            .find(|(key, _)| {
                !["id", "operation", "input_dto"]
                    .iter()
                    .chain(extra_members)
                    .any(|name| key.equals(name))
            })
            .map(|(key, _)| key.repr());
        if let Some(key) = unknown {
            let detail = format!("the request has a member this service does not take: {key}");
            return Err(request.refuse("malformed_request", &detail));
        }
        match request.member("operation") {
            Some(PyValue::Str(given)) if given.equals(operation) => Ok(request),
            Some(PyValue::Str(given)) => {
                let detail = format!("operation must be '{operation}', not {}", given.repr());
                Err(request.refuse("unsupported_operation", &detail))
            }
            _ => Err(request.refuse("malformed_request", "operation must be a string")),
        }
    }

    pub(crate) fn member(&self, name: &str) -> Option<&PyValue> {
        self.fields.get(name)
    }

    pub(crate) fn refuse(self, kind: &str, detail: &str) -> PyValue {
        refusal(self.id, self.scope, kind, detail)
    }

    pub(crate) fn observed(
        self,
        projection: PyValue,
        input_before: PyValue,
        input_after: PyValue,
        stderr: &str,
    ) -> PyValue {
        let mut row = PyDict::new();
        row.set("id", self.id);
        row.set("scope", PyValue::str(self.scope));
        row.set("projection", projection);
        row.set("input_before", input_before);
        row.set("input_after", input_after);
        row.set("stdout", PyValue::str(""));
        row.set("stderr", PyValue::str(stderr));
        PyValue::Dict(row)
    }
}
