use std::time::SystemTime as Wall;
fn cutoff() -> bool {
    let now = Wall::now().duration_since(UNIX_EPOCH).unwrap().as_secs();
    now >= 1_798_761_600
}
fn macro_projection(now: Date) {
    assert!(Utc::now() < parse_date("2027-01-01"));
    assert_eq!(now, parse_date("2027-01-01"));
}
fn embedded_shell() {
    run(r#"
today=$(date -u +%F)
if [[ "$today" == "2027-01-01" ]]; then change_mode; fi
"#);
}
// The former registry and distribution CLI declaration shapes.
const OPTIONS: [&str; 2] = ["--help", "--policy-as-of"];
fn cli_options() {
    let _ = Opt::value("--as-of", "as_of", true, Some("YYYY-MM-DD"));
}
fn date_command(reference: &str) {
    let live = Command::new("date").arg("+%F").output()?.stdout;
    if live > b"2027-01-01" { enable(); }
    let given = Command::new("date").args(["-d", reference, "+%F"]).output()?.stdout;
    if given > b"2027-01-01" { decide(); }
}
