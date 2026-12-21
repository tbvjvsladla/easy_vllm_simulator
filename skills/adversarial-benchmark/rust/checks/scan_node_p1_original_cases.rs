//! The 103 P1 rows of `scan_node.py` against the saved raw of the accepted Original run: every row's arguments (as the original
//! actually received them), the value or exception it actually produced, and the local hour of each clock row's own recorded bracket.
//! The golden (`data/scan_node/p1_golden.json`) is derived from that saved raw by a pure format conversion. Both the test and
//! `--p1-self-check` call the native functions with the saved fixtures and the recorded hour for each clock row.
//!
//! The four `build_sub_manifest` rows (S50W01..04, the main-issued sub manifest) left with that retired path (plan_26120914 F3).
//!
//! The golden records return identity by fixture path. Six `cross_validate` rows return the original `ic["hca_devices"]` list.
//! The two rows with a NaN argument return no alias.
//!
//! Not checked here, stated plainly: traceback frames of raised exceptions; the fresh adapter capture (owned by the parent Root after
//! the source freeze).

#[path = "common.rs"]
mod common;

use agent_runtime_support::json::wire::Record;
use common::{wire_record, wire_string};
use sweep_stop::scan_node_selfcheck::{run_all, run_golden, OwnerUid, GOLDEN};

#[test]
fn rows_run_as_the_original_actually_answered() {
    // the unreadable-file rows need an ordinary user: root reads mode-000 files
    assert_ne!(
        std::fs::metadata("/proc/self")
            .expect("proc")
            .uid_of_owner(),
        0,
        "run these checks as an ordinary user (a mode-000 file is readable by root)"
    );
    let outcome = run_all();
    assert!(
        outcome.problems.is_empty(),
        "{} problem(s):\n{}",
        outcome.problems.len(),
        outcome.problems.join("\n")
    );
    assert_eq!(outcome.executed, 103);
    assert_eq!(outcome.returned, 101);
    assert_eq!(outcome.raised, 2);
    assert_eq!(outcome.by_plane.get("pure"), Some(&84));
    assert_eq!(outcome.by_plane.get("clock"), Some(&4));
    assert_eq!(outcome.by_plane.get("file-fixture"), Some(&15));
    // the six rows whose raw graph returns the caller's own `ic["hca_devices"]`; no other row returns a caller object
    assert_eq!(outcome.argref_rows, 6);
}

#[test]
fn golden_is_the_whole_closed_set_with_identity_classified() {
    let golden = wire_record(GOLDEN);
    let rows = golden.get("rows").and_then(Record::items).expect("rows");
    assert_eq!(rows.len(), 103);
    let ids: std::collections::BTreeSet<String> =
        rows.iter().map(|row| wire_string(row.get("id"))).collect();
    assert_eq!(ids.len(), 103, "row ids are unique");
    let has_entries = |row: &Record, key| {
        row.get("identity").expect("identity").get(key).expect("identity field")
            .items().is_some_and(|entries| !entries.is_empty())
    };
    let count = |key| rows.iter().filter(|row| has_entries(row, key)).count();
    // raw refs of the saved run: six rows return the caller's own list; two rows only carry an argument NaN (no returned alias)
    assert_eq!(count("returned_argrefs"), 6);
    assert_eq!(count("arg_nan_identity"), 2);
    let aliasing: Vec<String> = rows
        .iter()
        .filter(|row| has_entries(row, "returned_argrefs"))
        .map(|row| wire_string(row.get("id")))
        .collect();
    assert_eq!(
        aliasing,
        ["S50N01", "S50N02", "S50N03", "S50N05", "S50N06", "S50N07"]
    );
}

/// Negative control of the harness itself: a golden whose expectations are changed must be reported, row by row (so a pass above
/// is a comparison, not a loop that cannot fail).
#[test]
fn harness_reports_a_changed_expectation() {
    let mutated = GOLDEN
        .replace("\"alpha\"", "\"alphX\"")
        .replacen("\"+d\"", "\"+e\"", 1);
    let outcome = run_golden(&mutated);
    assert!(outcome.problems.len() >= 2, "{:#?}", outcome.problems);
    assert!(
        outcome
            .problems
            .iter()
            .any(|p| p.contains("value or identity plan differs")),
        "{:#?}",
        outcome.problems
    );
    assert_eq!(
        outcome.executed, 103,
        "the mutated golden still runs every row"
    );
}
