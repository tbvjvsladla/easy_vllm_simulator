//! The generator behind the random-replacement selection: draws of CPython's own `random.Random(str).randrange(n)`
//! for seeds of every shape (non-ASCII, a leading NUL, very long, the `seed:index` form `slice` uses) and bounds from
//! 1 to 2**64 - 1 (one-word, word-boundary and two-word draws, small bounds that reject most candidates).

#[path = "dataset_common.rs"]
mod common;

use agent_runtime_support::json::wire::Record;
use common::*;
use sweep_stop::dataset_random::PythonRandom;

#[test]
fn seeded_draws_equal_the_standard_library() {
    let vectors = list(read_json("prng_vectors.json"));
    assert_eq!(vectors.len(), 285);
    let mut failures = Vec::new();
    for vector in &vectors {
        let vector = dict(vector);
        let seed = text(field(vector, "seed"));
        let Record::Integer(bound) = field(vector, "bound") else {
            panic!("bound is an integer")
        };
        let bound = bound.parse::<u64>().expect("bound fits 64 bits");
        let mut generator = PythonRandom::from_text(&seed);
        let drawn: Vec<String> = (0..40)
            .map(|_| generator.randbelow(bound).to_string())
            .collect();
        let wanted: Vec<String> = list(field(vector, "draws").clone())
            .iter()
            .map(|draw| match draw {
                Record::Integer(number) => number.to_string(),
                other => panic!("draw {}", other.repr()),
            })
            .collect();
        if drawn != wanted {
            failures.push(format!("{seed:?} bound {bound}"));
        }
    }
    assert!(failures.is_empty(), "differing sequences {failures:?}");
}
