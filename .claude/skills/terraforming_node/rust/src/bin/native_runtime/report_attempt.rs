use std::path::{Path, PathBuf};

pub const RELEASE: &str =
    ".claude/skills/terraforming_node/rust/target/release/native_runtime_report";
pub const BASE: &str = "output/single/benchlog/native_reports";
pub const RECEIPT: &str = "report_receipt.json";
pub const USAGE: &str = "usage: native_runtime_report CAMPAIGN CONFIG NATIVE_RUN full|lite ATTEMPT";

pub fn valid_id(value: &str) -> bool {
    value.len() <= 64
        && value
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
}

pub fn uuid(value: &str) -> bool {
    value.len() == 36
        && value.bytes().enumerate().all(|(index, byte)| {
            if [8, 13, 18, 23].contains(&index) {
                byte == b'-'
            } else {
                byte.is_ascii_hexdigit()
            }
        })
}

pub fn valid_run(value: &str) -> bool {
    value.strip_prefix("native-").is_some_and(uuid)
}

pub fn directory(campaign: &str, cell: &str, run: &str, attempt: &str) -> PathBuf {
    Path::new(BASE)
        .join(campaign)
        .join(cell)
        .join(run)
        .join(attempt)
}

pub fn completed(mode: &str, status: i32) -> bool {
    matches!((mode, status), ("full", 0) | ("lite", 0 | 6 | 7))
}
