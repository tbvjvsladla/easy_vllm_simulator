//! Python's `==` and `<` on JSON values, and `sorted(..., key=...)` with the comparison schedule of CPython 3.12.3's
//! `list.sort` for every list length.
//!
//! The order of comparisons is observable: the first pair of incomparable keys decides which `TypeError` message is
//! raised, and keys that are not totally ordered (a NaN) decide where elements land. This module ports the
//! algorithm of `Objects/listobject.c` (v3.12.3, PSF License; see `notices/NOTICE.md`) - natural-run discovery
//! (`count_run`), `merge_compute_minrun`, `binarysort`, the powersort merge policy (`powerloop`, `found_new_run`,
//! `merge_force_collapse`), `merge_at`, `merge_lo`/`merge_hi` with `MIN_GALLOP` and the adaptive `min_gallop`, and
//! `gallop_left`/`gallop_right` - performing the same comparisons in the same order, so results and the first error
//! agree for any keys, ordered or not. Elements are permuted by index; the comparison always sees the keys.
//! The list-sort pre-check that selects specialised comparison functions (all-float, bounded-int, latin-1 string
//! keys) only changes how a comparison is computed, never its result or the order of comparisons.
//!
//! Not ported: the temporary-array growth policy (a `Vec` is used per merge) and reverse-sorting (not used here).

use crate::text::Failure;
use crate::sort_schedule::sort_with;
use crate::pynumber::PyException;
use crate::pyops::{compare, num_of, Compare};
use crate::pyvalue::{same_nan_object, PyValue};
use std::borrow::Borrow;

/// Python's container comparison and `in`: two values that are the same object are equal, whatever `==` says
/// (`[nan] == [nan]` when both hold one NaN object). The top-level `==` operator does not do this; `py_eq` does it
/// only for the items of containers.
pub fn same_or_eq(a: &PyValue, b: &PyValue) -> bool {
    same_nan_object(a, b) || py_eq(a, b)
}

/// Python `a == b` for JSON values (numbers compare by value across `bool`/`int`/`float`).
pub fn py_eq(a: &PyValue, b: &PyValue) -> bool {
    let (a, b) = (a.peel(), b.peel());
    if let (Some(x), Some(y)) = (num_of(a), num_of(b)) {
        // Both operands are numbers, so the comparisons cannot raise.
        let _ = (x, y);
        let not_less = compare(Compare::GreaterEqual, a, b).unwrap_or(false);
        let not_greater = compare(Compare::LessEqual, a, b).unwrap_or(false);
        return not_less && not_greater;
    }
    match (a, b) {
        (PyValue::None, PyValue::None) => true,
        (PyValue::Str(x), PyValue::Str(y)) => x == y,
        (PyValue::Bytes(x), PyValue::Bytes(y)) => x == y,
        (PyValue::List(x), PyValue::List(y)) | (PyValue::Tuple(x), PyValue::Tuple(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(p, q)| same_or_eq(p, q))
        }
        (PyValue::Dict(x), PyValue::Dict(y)) => {
            x.len() == y.len()
                && x.iter().all(|(key, value)| {
                    y.iter()
                        .find(|(other, _)| other == key)
                        .is_some_and(|(_, other)| same_or_eq(value, other))
                })
        }
        (PyValue::Opaque(x), PyValue::Opaque(y)) => x == y,
        _ => false,
    }
}

/// Python `a < b`: numbers, strings and sequences compare; other pairs raise `TypeError`.
pub fn py_lt(a: &PyValue, b: &PyValue) -> Result<bool, PyException> {
    let (a, b) = (a.peel(), b.peel());
    match (a, b) {
        (PyValue::List(x), PyValue::List(y)) | (PyValue::Tuple(x), PyValue::Tuple(y)) => {
            for (p, q) in x.iter().zip(y) {
                if !py_eq(p, q) {
                    return py_lt(p, q);
                }
            }
            Ok(x.len() < y.len())
        }
        (PyValue::Bytes(x), PyValue::Bytes(y)) => Ok(x < y),
        _ => compare(Compare::Less, a, b),
    }
}

fn lt_failure(error: PyException) -> Failure {
    Failure::from(error)
}

/// `sorted(items, key=...)` given the key of each item: the items in sorted order, or the first `TypeError`.
pub fn sorted_by_key<T>(items: Vec<T>, keys: &[PyValue]) -> Result<Vec<T>, Failure> {
    sort_keyed_items(items, keys)
}

/// Sorts items with borrowed keys using the same comparison order and errors as [`sorted_by_key`].
///
/// # Panics
///
/// Panics unless there is one key per item.
pub fn sorted_by_borrowed_key<T>(items: Vec<T>, keys: &[&PyValue]) -> Result<Vec<T>, Failure> {
    sort_keyed_items(items, keys)
}

fn sort_keyed_items<T>(items: Vec<T>, keys: &[impl Borrow<PyValue>]) -> Result<Vec<T>, Failure> {
    assert_eq!(items.len(), keys.len(), "one key per item");
    let order = sort_with(keys.len(), &|left, right| {
        py_lt(keys[left].borrow(), keys[right].borrow()).map_err(lt_failure)
    })?;
    let mut slots: Vec<Option<T>> = items.into_iter().map(Some).collect();
    Ok(order
        .into_iter()
        .map(|index| slots[index].take().expect("each index appears once"))
        .collect())
}

/// What [`comparison_schedule`] reports: the comparisons made and how the sort ended.
pub type ScheduleTrace = (Vec<(usize, usize)>, Result<Vec<usize>, Failure>);

/// The comparisons `list.sort` makes for the keys, as `(left, right)` key indices in call order (`left < right?`),
/// and the outcome. A failing comparison is the last pair. For tests that prove the schedule against CPython.
#[doc(hidden)]
pub fn comparison_schedule(keys: &[PyValue]) -> ScheduleTrace {
    let trace = std::cell::RefCell::new(Vec::new());
    let outcome = sort_with(keys.len(), &|left, right| {
        trace.borrow_mut().push((left, right));
        py_lt(&keys[left], &keys[right]).map_err(lt_failure)
    });
    (trace.into_inner(), outcome)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pynumber::int_from_str;
    use crate::text::CodePointString as PyStr;

    fn ints(values: &[i64]) -> Vec<PyValue> {
        values.iter().map(|&v| PyValue::int(v)).collect()
    }

    #[test]
    fn sorting_is_stable_and_matches_python_for_small_lists() {
        let keys = ints(&[3, 1, 2, 1, 3, 0]);
        let sorted = sorted_by_key(vec!['a', 'b', 'c', 'd', 'e', 'f'], &keys).unwrap();
        assert_eq!(sorted, vec!['f', 'b', 'd', 'c', 'a', 'e']);
    }

    #[test]
    fn mixed_keys_report_the_first_failing_comparison() {
        let keys = vec![PyValue::int(1), PyValue::str("a")];
        let error = sorted_by_key(vec![0, 1], &keys).unwrap_err();
        assert_eq!(error.class, "TypeError");
        assert_eq!(
            error.message.to_utf8().unwrap(),
            "'<' not supported between instances of 'str' and 'int'"
        );
    }

    #[test]
    fn lists_compare_lexicographically_and_equal_across_numeric_types() {
        let a = PyValue::List(ints(&[1, 2]));
        let b = PyValue::List(vec![PyValue::Float(1.0), PyValue::int(3)]);
        assert!(py_lt(&a, &b).unwrap());
        assert!(py_eq(&PyValue::Bool(true), &PyValue::Float(1.0)));
        assert!(!py_eq(&PyValue::Float(f64::NAN), &PyValue::Float(f64::NAN)));
    }

    fn big(digits: &str) -> PyValue {
        PyValue::int(int_from_str(&PyStr::new(digits)).expect("decimal digits"))
    }

    #[test]
    fn numeric_equality_is_exact_for_large_integers_and_integer_float_pairs() {
        // 2**53 = 9007199254740992: the first integer a double cannot tell from its successor. Expectations are the mathematical integers.
        let (a, b) = (
            PyValue::int(9_007_199_254_740_992i64),
            PyValue::int(9_007_199_254_740_993i64),
        );
        assert!(py_eq(&a, &a.clone()));
        assert!(
            !py_eq(&a, &b),
            "adjacent integers above 2**53 are different numbers"
        );
        assert!(
            py_eq(&a, &PyValue::Float(9_007_199_254_740_992.0)),
            "2**53 is exactly a double"
        );
        assert!(
            !py_eq(&b, &PyValue::Float(9_007_199_254_740_992.0)),
            "2**53 + 1 is not that double"
        );
        assert!(
            !py_eq(&b, &PyValue::Float(9_007_199_254_740_994.0)),
            "nor the next double"
        );
        // far beyond i64: 2**100 is exactly a double, 2**100 + 1 is not equal to it; two distinct 400-digit integers differ
        let two_100 = PyValue::int(1u128 << 100);
        assert!(py_eq(&two_100, &PyValue::Float(2f64.powi(100))));
        assert!(!py_eq(
            &PyValue::int((1u128 << 100) + 1),
            &PyValue::Float(2f64.powi(100))
        ));
        assert!(!py_eq(
            &big(&format!("1{}", "0".repeat(400))),
            &big(&format!("1{}1", "0".repeat(399)))
        ));
        assert!(py_eq(
            &big(&format!("1{}", "0".repeat(400))),
            &big(&format!("1{}", "0".repeat(400)))
        ));
        // 10**30 is not the double 1e30 (which is 1000000000000000019884624838656)
        assert!(!py_eq(
            &big(&format!("1{}", "0".repeat(30))),
            &PyValue::Float(1e30)
        ));
        // an integer too large for any double equals neither a finite double nor infinity
        let huge = big(&format!("1{}", "0".repeat(400)));
        assert!(!py_eq(&huge, &PyValue::Float(f64::MAX)));
        assert!(!py_eq(&huge, &PyValue::Float(f64::INFINITY)));
    }

    #[test]
    fn bool_zero_one_nan_and_infinity_follow_the_python_numbers() {
        assert!(py_eq(&PyValue::Bool(false), &PyValue::int(0)));
        assert!(py_eq(&PyValue::Bool(true), &PyValue::int(1)));
        assert!(py_eq(&PyValue::Bool(false), &PyValue::Float(-0.0)));
        assert!(!py_eq(&PyValue::Bool(true), &PyValue::int(2)));
        assert!(!py_eq(&PyValue::Bool(false), &PyValue::Float(f64::NAN)));
        // a NaN is equal to nothing, itself included
        assert!(!py_eq(&PyValue::Float(f64::NAN), &PyValue::int(0)));
        assert!(py_eq(
            &PyValue::Float(f64::INFINITY),
            &PyValue::Float(f64::INFINITY)
        ));
        assert!(!py_eq(
            &PyValue::Float(f64::INFINITY),
            &PyValue::Float(f64::NEG_INFINITY)
        ));
        assert!(!py_eq(
            &PyValue::Float(f64::INFINITY),
            &PyValue::int(i64::MAX)
        ));
        // containers keep the same exact rule inside, and a number never equals text
        assert!(!py_eq(
            &PyValue::List(vec![PyValue::int(9_007_199_254_740_992i64)]),
            &PyValue::List(vec![PyValue::int(9_007_199_254_740_993i64)])
        ));
        assert!(py_eq(
            &PyValue::List(vec![PyValue::Bool(true)]),
            &PyValue::List(vec![PyValue::Float(1.0)])
        ));
        assert!(!py_eq(&PyValue::int(1), &PyValue::str("1")));
    }

    #[test]
    fn long_lists_sort_stably() {
        let values: Vec<i64> = (0..200).map(|i| (i * 37) % 11).collect();
        let keys = ints(&values);
        let sorted = sorted_by_key((0..200).collect::<Vec<usize>>(), &keys).unwrap();
        for pair in sorted.windows(2) {
            let (a, b) = (values[pair[0]], values[pair[1]]);
            assert!(a < b || (a == b && pair[0] < pair[1]));
        }
    }
}
