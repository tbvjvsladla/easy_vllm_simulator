//! Command line: no arguments = run every clause predicate and print the JSON verdict (exit 0 PASS / 1 FAIL).
//! `--clause ID` (repeatable, also `--clause=ID`) runs only those clauses; `--list` prints the port status of every
//! clause (JSON lines) and exits 0. `-h` prints the usage and exits 0; an unknown argument or a `--clause` without a
//! value exits 2.
use clap::{Arg, ArgAction, Command};

fn main() {
    let matches = Command::new("claim_predicates")
        .about(
            "Run the registry clause predicates and print the JSON verdict (exit 0 PASS / 1 FAIL)",
        )
        .arg(
            Arg::new("clause")
                .long("clause")
                .value_name("ID")
                .action(ArgAction::Append)
                .help("Run only this clause (repeatable)"),
        )
        .arg(
            Arg::new("list")
                .long("list")
                .action(ArgAction::SetTrue)
                .help("Print the port status of every clause (JSON lines) and exit 0"),
        )
        .get_matches();
    if matches.get_flag("list") {
        println!("{}", policy_predicates::claims::list());
        return;
    }
    let only: Vec<String> = matches
        .get_many::<String>("clause")
        .map(|v| v.cloned().collect())
        .unwrap_or_default();
    let (payload, code) = policy_predicates::claims::run_all(&only);
    println!("{payload}");
    std::process::exit(code);
}
