//! Equality for legacy terraforming callers that still hold Python-compatible values.

use agent_runtime_support::pyvalue::PyValue;

/// Python `a == b` for the value kinds a manifest and a caller can hold. Two numbers (`bool`, `int`, `float`) are compared EXACTLY by the common
/// package's comparison (`pydyn::equals`, an exact big-integer/float ordering: adjacent integers above 2**53 are different, an integer equals a
/// float only when they are the same mathematical number, a NaN equals nothing); containers compare element by element with this same rule;
/// everything else by the common equality.
pub fn py_eq(left: &PyValue, right: &PyValue) -> bool {
    let (left, right) = (left.peel(), right.peel());
    let numeric = |value: &PyValue| {
        matches!(
            value,
            PyValue::Bool(_) | PyValue::Int(_) | PyValue::Float(_)
        )
    };
    if numeric(left) && numeric(right) {
        return agent_runtime_support::pydyn::equals(left, right);
    }
    match (left, right) {
        (PyValue::List(a), PyValue::List(b)) | (PyValue::Tuple(a), PyValue::Tuple(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(x, y)| py_eq(x, y))
        }
        _ => left == right,
    }
}
