//! `runtime_selftest.sh`: `--tripwires-only` (pre-commit) and the full regression suite.
use crate::tripwires;
use clap::{Arg, ArgAction, Command};
use std::path::Path;

fn command() -> Command {
    Command::new("runtime_selftest.sh").about(include_str!("runtime_selftest_help.txt").trim_end()).args_override_self(true).arg(
        Arg::new("tripwires_only").long("tripwires-only").action(ArgAction::SetTrue).help(
            "run only the pre-commit tripwires (backup artifacts / tracked digest rewrite / retired-mechanism prose / \
             duplicate certificates / deployed-artifact PII / revived antipatterns / root-surface registry / \
             branch-constitution layering / base-to-skill edge closed list); 1s budget, diagnostics on stderr",
        ),
    )
}

pub fn main(argv: &[String], repo: &Path) -> i32 {
    let a = match crate::parse(command(), argv) {
        Ok(a) => a,
        Err(code) => return code,
    };
    if a.get_flag("tripwires_only") {
        return tripwires::run_tripwires(repo, repo);
    }
    crate::suite::run(repo)
}
