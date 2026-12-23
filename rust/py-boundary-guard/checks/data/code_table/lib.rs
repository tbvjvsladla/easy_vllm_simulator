// Planted library (fx/src/lib.rs, mapped to fx_bin): the Rust exit forms and the pair value form.
use std::process::ExitCode;

pub const EXIT_FOUR: i32 = 4;
// process::exit(99) in a comment is not an exit site.

pub fn six() -> ExitCode {
    ExitCode::from(6)
}

pub fn seven() {
    std::process::exit(7);
}

pub fn ok_pair() -> (&'static str, String) {
    ("status", s("ok"))
}

pub fn negative_input() -> (&'static str, &'static str) {
    ("status", "nope")
}

fn s(v: &str) -> String {
    v.to_string()
}

pub fn run() -> i32 {
    EXIT_FOUR
}
