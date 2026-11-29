//! Which Python object a NaN is. CPython's `in`, dict lookup and container equality ask "same object?" before `==`,
//! so a NaN two places share is found again although `nan != nan`. The observations below were made on the original
//! interpreter (3.12.3) and frozen: `json.loads('[NaN,NaN]')` holds one object, shared with every other JSON load; the
//! numeric `==` of two NaNs stays false. The YAML reader (`agent_runtime_support::yaml`) refuses `.nan`, so a YAML
//! document never brings a NaN object: that refusal is the contract checked last.
//!
//! Tagged arguments retain explicit object references. Ordinary JSON readers keep an IEEE float, while preset
//! membership and container equality apply the shared JSON literal rule.

use agent_runtime_support::json::wire::{self, Record};
use agent_runtime_support::yaml;
use std::sync::Arc;
use sweep_stop::bench_preset::{equal_records, same_literal};
use sweep_stop::typed_wire::Argument;

fn items(text: &str) -> Vec<Record> {
    let document = wire::from_str(text).unwrap();
    let Record::Array(items) = Record::decode(document.root()) else {
        panic!("expected array")
    };
    items
}

fn same_nan_object(left: &Argument, right: &Argument) -> bool {
    matches!((left, right), (Argument::Ref(a), Argument::Ref(b))
        if Arc::ptr_eq(a, b) && matches!(a.as_ref(), Argument::Float(n) if n.is_nan()))
}

fn nan_object() -> Argument {
    Argument::Ref(Arc::new(Argument::Float(f64::NAN)))
}

#[test]
fn tagged_arguments_keep_identity_and_ordered_key_replacement() {
    use sweep_stop::typed_wire::Decoder;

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
    let pair = items("[NaN,NaN]");
    let other = items("[NaN]");
    assert!(same_literal(&pair[0], &pair[1]) && same_literal(&pair[0], &other[0]));
    assert!(
        !equal_records(&pair[0], &pair[1]),
        "numeric == of NaN stays false"
    );
    assert!(
        equal_records(
            &Record::Array(vec![pair[0].clone()]),
            &Record::Array(vec![pair[1].clone()])
        ),
        "[nan] == [nan] holds one object"
    );
    assert!(matches!(pair[0], Record::Float(number) if number.is_nan()));
}

#[test]
fn the_plain_decoder_keeps_plain_floats_for_its_readers() {
    let plain = items("[NaN,NaN]");
    assert!(matches!(plain[0], Record::Float(number) if number.is_nan()));
    assert!(matches!(plain[1], Record::Float(number) if number.is_nan()));
    assert!(!equal_records(&plain[0], &plain[1]));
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
    assert!(same_nan_object(&first, &first.clone()));
    assert!(!same_nan_object(&first, &second));
    let many: Vec<Argument> = (0..2000).map(|_| nan_object()).collect();
    for (index, value) in many.iter().enumerate() {
        assert!(same_nan_object(value, &value.clone()));
        assert!(!same_nan_object(value, &many[(index + 1) % many.len()]));
    }
    // numeric equality is a separate question and stays false for every pair, including an object with itself
    assert!(
        matches!((first.deref(), second.deref()), (Argument::Float(a), Argument::Float(b)) if *a != *a && a != b)
    );
}

#[test]
fn a_bare_float_nan_is_an_object_nobody_shares() {
    let bare = Argument::Float(f64::NAN);
    assert!(!same_nan_object(&bare, &bare.clone()));
    assert!(matches!(bare, Argument::Float(value) if value != value));
}
