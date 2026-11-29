//! Native lowercase against what CPython 3.12.3 (Unicode 15.0.0) answered for `str.lower()`: every scalar (as one
//! digest of all 1,112,064 answers) and 600 strings built to stress the Final_Sigma context (cased and case-ignorable
//! neighbours, the one-to-many U+0130, scalars Unicode 15 does not know but newer Unicode does). The data was produced
//! once by the interpreter itself, not by this crate, so it is an oracle and not an echo of the table.

#[path = "common.rs"]
mod common;

use agent_runtime_support::json::wire::Record;
use agent_runtime_support::text::lowercase;
use common::{data_path, wire_file, wire_text};
use ring::digest::{Context, SHA256};
fn oracle() -> Record {
    wire_file(&data_path("lowercase/oracle.json"))
}

#[test]
fn every_scalar_lowers_as_cpython_3_12_3_does() {
    let mut context = Context::new(&SHA256);
    for point in 0..0x11_0000_u32 {
        let Some(scalar) = char::from_u32(point) else {
            continue;
        };
        context.update(lowercase(&scalar.to_string()).as_bytes());
        context.update(&[0]);
    }
    let hex: String = context
        .finish()
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    assert_eq!(hex, wire_text(oracle().get("scalars_sha256")));
}

#[test]
fn the_final_sigma_and_new_scalar_contexts_lower_as_cpython_does() {
    let document = oracle();
    let rows = document.get("contexts").and_then(Record::items).expect("contexts");
    assert_eq!(rows.len(), 600);
    let mut final_forms = 0;
    for row in rows {
        let pair = row.items().expect("row");
        let (given, want) = (wire_text(pair.first()), wire_text(pair.get(1)));
        assert_eq!(lowercase(given), want, "{given:?}");
        final_forms += usize::from(want.contains('\u{3c2}'));
    }
    assert!(
        final_forms > 20,
        "the strings reach the final form often enough to mean something: {final_forms}"
    );
}

#[test]
fn rusts_own_lower_case_is_not_cpythons_for_a_scalar_unicode_15_does_not_know() {
    // the reason the helper exists: Rust's newer Unicode maps U+1C89, CPython 3.12.3 leaves it
    assert_ne!("\u{1c89}".to_lowercase(), "\u{1c89}");
    assert_eq!(lowercase("\u{1c89}"), "\u{1c89}");
}
