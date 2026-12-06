//! The persisted lite verdict vocabulary used by the sweep and publishing gates.

#[path = "common.rs"]
mod common;

use common::wire_record;
use sweep_stop::lite_metrics::{read_lite_verdict, LiteVerdict};

#[test]
fn persisted_lite_verdicts_use_the_gate_status_vocabulary() {
    for (spelling, verdict, exit) in [
        ("PASS", LiteVerdict::Pass, 0),
        (
            "measurement_path_failed",
            LiteVerdict::MeasurementPathFailed,
            6,
        ),
        ("server_failed", LiteVerdict::ServerFailed, 7),
    ] {
        let record = wire_record(&format!(r#"{{"lite_verdict":"{spelling}"}}"#));
        let actual = read_lite_verdict(&record);
        assert_eq!(actual, Some(verdict));
        assert_eq!(actual.unwrap().exit_code(), exit);
    }
    for spelling in ["pass", "ok"] {
        let record = wire_record(&format!(r#"{{"lite_verdict":"{spelling}"}}"#));
        assert_eq!(read_lite_verdict(&record), None);
    }
    assert_eq!(read_lite_verdict(&wire_record("{}")), None);
}
