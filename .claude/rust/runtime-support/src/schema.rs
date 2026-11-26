//! The Draft-07 subset schema validator of `completion_gate.validate_against_schema`, as data in and violations out.
//!
//! Implements exactly: local `$ref`, `type` (union, bool-vs-int/number), `required`, `properties`, `additionalProperties`
//! (`false` and schema forms), `enum`, `const`, `minimum`, `minLength`, `minItems`, `items`, `allOf`, `if/then/else`.
//! Violations are `(reason_code, message)` pairs in the order the owner produces them. A schema the owner cannot read
//! (an unsupported `type`, a non-local `$ref`, a dangling `$ref` path) is the exception it raises: [`SchemaError`].

mod legacy;

use crate::pyvalue::PyValue;

/// An exception the owner raises on a schema it cannot read: Python class name and text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SchemaError {
    pub class: &'static str,
    pub message: String,
}

pub type Violation = (String, String);
type Out = Result<Vec<Violation>, SchemaError>;

/// `validate_against_schema(instance, schema)`.
pub fn validate_against_schema(instance: &PyValue, schema: &PyValue) -> Out {
    legacy::validate(instance, schema, schema, "")
}

/// `validate_against_schema(instance, schema, root_schema, path)`: a sub-schema checked against its document's root
/// (for local `$ref`), with violations labelled from `path` (the owner's four-argument form).
pub fn validate_against_schema_at(
    instance: &PyValue,
    schema: &PyValue,
    root: &PyValue,
    path: &str,
) -> Out {
    legacy::validate(instance, schema, root, path)
}
