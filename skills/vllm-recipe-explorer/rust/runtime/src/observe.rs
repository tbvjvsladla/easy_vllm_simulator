//! Whole-value comparison as the frozen observers make it: exact types (`bool` is not `int`, `1` is not `1.0`), object key
//! order, list order, and NaN equal to NaN. Used to check a result against a saved original result without any
//! normalisation.


/// field order and distinguish integers, booleans, and floating point.
pub fn same_record(
    left: &agent_runtime_support::json::wire::Record,
    right: &agent_runtime_support::json::wire::Record,
) -> bool {
    use agent_runtime_support::json::wire::Record;
    match (left, right) {
        (Record::Float(a), Record::Float(b)) => a == b || (a.is_nan() && b.is_nan()),
        (Record::Array(a), Record::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same_record(a, b))
        }
        (Record::Object(a), Record::Object(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|((ka, a), (kb, b))| ka == kb && same_record(a, b))
        }
        (Record::Integer(a), Record::Integer(b)) => {
            a == b || matches!((a.as_str(), b.as_str()), ("-0", "0") | ("0", "-0"))
        }
        _ => left == right,
    }
}
