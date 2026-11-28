//! Which Python object a NaN is. CPython's `in`, dict lookup and container equality ask "same object?" before `==`,
//! so a NaN two places share is found again although `nan != nan`. The observations below were made on the original
//! interpreter (3.12.3) and frozen: `json.loads('[NaN,NaN]')` holds one object, shared with every other JSON load; the
//! numeric `==` of two NaNs stays false. The YAML reader (`agent_runtime_support::yaml`) refuses `.nan`, so a YAML
//! document never brings a NaN object: that refusal is the contract checked last.
//!
//! The identity is the object itself (an `Arc` carried as `PyValue::Shared`), not a number inside the float, so these
//! checks need no count of loads or nodes: separate objects are separate allocations whatever their number.

use agent_runtime_support::pyjson::{loads, loads_objects};
use agent_runtime_support::pysort::{py_eq, same_or_eq};
use agent_runtime_support::pyvalue::{nan_object, same_nan_object, PyValue};
use agent_runtime_support::yaml;

fn items(value: &PyValue) -> Vec<PyValue> {
    match value.peel() {
        PyValue::List(items) => items.clone(),
        other => panic!("not a list: {}", other.type_name()),
    }
}

#[test]
fn tagged_arguments_keep_identity_and_ordered_key_replacement() {
    use agent_runtime_support::json::wire;
    use std::sync::Arc;
    use sweep_stop::typed_wire::{Argument, Decoder};

    let input = r#"[
        {"t":"list","id":1,"v":[{"t":"ref","id":1},{"t":"float","repr":"nan","nan_id":7}]},
        {"t":"ref","id":1},
        {"t":"float","repr":"nan","nan_id":7},
        {"t":"dict","id":2,"pairs":[
            [{"t":"int","sign":"+","hex":"1"},{"t":"none"}],
            [{"t":"str","utf8_surrogatepass_hex":"31"},{"t":"bytes","hex":"ff"}],
            [{"t":"bool","v":true},{"t":"bool","v":false}]
        ]}
    ]"#;
    let doc = wire::from_str(input).unwrap();
    let array = doc.root().as_array().unwrap();
    let mut decoder = Decoder::new(array);
    let args = array
        .iter()
        .map(|item| decoder.decode(item).unwrap())
        .collect::<Vec<_>>();
    let [Argument::Ref(first), Argument::Ref(shared), Argument::Ref(nan), Argument::Dict(entries)] =
        args.as_slice()
    else {
        panic!("unexpected decoded argument kinds");
    };
    assert!(Arc::ptr_eq(first, shared));
    let Argument::List(items) = first.as_ref() else {
        panic!("reference did not retain the list");
    };
    assert!(matches!(items[0], Argument::Cycle { up: 1, .. }));
    assert!(matches!(&items[1], Argument::Ref(inner) if Arc::ptr_eq(inner, nan)));
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].0.repr(), "1");
    assert!(matches!(entries[0].1, Argument::Bool(false)));
    assert_eq!(entries[1].0.text(), Some(&[u32::from('1')][..]));
    assert!(matches!(&entries[1].1, Argument::Bytes(bytes) if bytes == &[0xff]));
}

#[test]
fn json_nan_is_one_object_for_the_process() {
    let pair = items(&loads_objects("[NaN,NaN]").unwrap());
    let other = items(&loads_objects("[NaN]").unwrap());
    assert!(same_nan_object(&pair[0], &pair[1]) && same_nan_object(&pair[0], &other[0]));
    assert!(!py_eq(&pair[0], &pair[1]), "numeric == of NaN stays false");
    assert!(
        same_or_eq(&pair[0], &pair[1]),
        "`in` and container equality find the same object"
    );
    assert!(
        py_eq(
            &PyValue::List(vec![pair[0].clone()]),
            &PyValue::List(vec![pair[1].clone()])
        ),
        "[nan] == [nan] holds one object"
    );
    assert!(
        matches!(pair[0].peel(), PyValue::Float(number) if number.is_nan()),
        "it is a NaN to every reader"
    );
}

#[test]
fn the_plain_decoder_keeps_plain_floats_for_its_readers() {
    let plain = items(&loads("[NaN,NaN]").unwrap());
    assert!(
        matches!(plain[0], PyValue::Float(number) if number.is_nan()),
        "readers that match on Float see Float"
    );
    assert!(!same_nan_object(&plain[0], &plain[1]) && !same_or_eq(&plain[0], &plain[1]));
}

#[test]
fn the_yaml_reader_refuses_nan_and_infinity() {
    for text in [
        "[.nan]",
        "[.NaN]",
        "[.inf]",
        "[-.inf]",
        "[!!float nan]",
        "a: .nan\n",
    ] {
        assert!(yaml::from_str(text).is_err(), "{text:?} must be refused");
    }
}

#[test]
fn identity_is_the_object_not_a_number_so_it_cannot_collide() {
    // two objects stay two objects however many exist; a reference-copy of one stays that one
    let first = nan_object();
    let second = nan_object();
    assert!(same_nan_object(&first, &first.clone()) && same_or_eq(&first, &first.clone()));
    assert!(!same_nan_object(&first, &second) && !same_or_eq(&first, &second));
    let many: Vec<PyValue> = (0..2000).map(|_| nan_object()).collect();
    for (index, value) in many.iter().enumerate() {
        assert!(same_nan_object(value, &value.clone()));
        assert!(!same_nan_object(value, &many[(index + 1) % many.len()]));
    }
    // numeric equality is a separate question and stays false for every pair, including an object with itself
    assert!(!py_eq(&first, &first.clone()) && !py_eq(&first, &second));
}

#[test]
fn a_bare_float_nan_is_an_object_nobody_shares() {
    let bare = PyValue::Float(f64::NAN);
    assert!(!same_nan_object(&bare, &bare.clone()) && !same_or_eq(&bare, &bare.clone()));
    assert!(!py_eq(&PyValue::Float(f64::NAN), &PyValue::Float(f64::NAN)));
}
