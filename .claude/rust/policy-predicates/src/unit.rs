//! Runner for the two companion suites.
//!
//! Exit code: 0 when every case passes, 1 otherwise (what harness_verify reads). Output (stderr): one line per failed
//! case, `<module>.<class>.<name>: <kind>: <message>` (`panic` for a case that panicked); nothing for passing cases.
use crate::support::{Fail, R};

pub struct Case {
    pub module: &'static str,
    pub class: &'static str,
    pub name: &'static str,
    pub f: fn() -> R,
}

/// Run the cases in alphabetical order of (module, class, name).
pub fn run(mut cases: Vec<Case>) -> i32 {
    cases.sort_by(|a, b| (a.module, a.class, a.name).cmp(&(b.module, b.class, b.name)));
    let mut failed = 0;
    for c in &cases {
        let detail = match std::panic::catch_unwind(c.f) {
            Ok(Ok(())) => continue,
            Ok(Err(Fail { kind, message })) => format!("{kind}: {message}"),
            Err(_) => "panic".to_string(),
        };
        failed += 1;
        eprintln!("{}.{}.{}: {detail}", c.module, c.class, c.name);
    }
    if failed == 0 {
        0
    } else {
        1
    }
}
