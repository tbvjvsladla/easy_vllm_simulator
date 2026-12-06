//! `bb_capture_proven <capture_verified.json>` — the carried-forward `capture_proven` of the proof-of-capture gate, now
//! computed by `bb_host verify` itself (`hostsafety::verify::carried_proof`). This executable prints the same line
//! (`json.dumps(p, ensure_ascii=False)` or `null`) for the contract checks that pin that reading; any read or parse failure
//! prints `null`. Exit 0 always on a readable argument list.
use std::io::Write;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() != 1 {
        eprintln!("usage: bb_capture_proven <capture_verified.json>");
        std::process::exit(2);
    }
    let line =
        terraforming_runtime::hostsafety::verify::carried_proof(std::path::Path::new(&args[0]));
    let mut o = std::io::stdout();
    let _ = writeln!(o, "{line}");
}
