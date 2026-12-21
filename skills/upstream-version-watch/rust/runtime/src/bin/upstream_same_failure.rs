//! `upstream_same_failure.sh --classify REPORT --log LOG --ledger LEDGER --approval ID --utc UTC [--record]`.
//!
//! Prints the comparator judgement as one JSON object. `--record` appends the observed failure to the approval's ledger
//! (append-only; nothing existing is rewritten). Exit 0 = judged (read `loop_decision`), 2 = usage or input error.

use std::io::Write;
use std::process::ExitCode;
use upstream_runtime::same_failure::{
    failure_fingerprint, judge, ledger_line, read_classified, read_ledger,
};

const USAGE: &str = "usage: upstream_same_failure.sh --classify REPORT.json --log LOG --ledger LEDGER.jsonl --approval ID --utc UTC [--record]";

fn input_error(text: &str) -> ExitCode {
    eprintln!("[upstream_same_failure] {text}");
    ExitCode::from(2)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let get = |flag: &str| -> Option<String> {
        args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1)).cloned()
    };
    if args.iter().any(|a| a == "-h" || a == "--help") {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    let (Some(classify), Some(log), Some(ledger), Some(approval), Some(utc)) = (
        get("--classify"),
        get("--log"),
        get("--ledger"),
        get("--approval"),
        get("--utc"),
    ) else {
        return input_error(USAGE);
    };
    let record = args.iter().any(|a| a == "--record");
    let classified = match std::fs::read_to_string(&classify)
        .map_err(|e| format!("--classify {classify}: {e}"))
        .and_then(|t| read_classified(&t))
    {
        Ok(c) => c,
        Err(e) => return input_error(&e),
    };
    let log_text = match std::fs::read(&log) {
        Ok(b) => String::from_utf8_lossy(&b).into_owned(),
        Err(e) => return input_error(&format!("--log {log}: {e}")),
    };
    let lines = match std::fs::read_to_string(&ledger) {
        Ok(t) => match read_ledger(&t) {
            Ok(v) => v,
            Err(e) => return input_error(&format!("--ledger {ledger}: {e} (append-only 원장을 고쳐 쓰지 않는다)")),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return input_error(&format!("--ledger {ledger}: {e}")),
    };
    let (digest, signature) = match failure_fingerprint(&classified, &log_text) {
        Ok(x) => x,
        Err(e) => return input_error(&e),
    };
    let judgement = judge(&lines, &approval, &digest, &classified.class);
    let line = ledger_line(&approval, &classified, &digest, &signature, &log, &judgement, &utc);
    if record {
        let mut file = match std::fs::OpenOptions::new().create(true).append(true).open(&ledger) {
            Ok(f) => f,
            Err(e) => return input_error(&format!("--ledger {ledger}: {e}")),
        };
        let mut text = agent_runtime_support::serde_json::to_string(&line).unwrap_or_default();
        text.push('\n');
        if let Err(e) = file.write_all(text.as_bytes()).and_then(|()| file.sync_all()) {
            return input_error(&format!("--ledger {ledger}: {e}"));
        }
    }
    println!("{}", agent_runtime_support::serde_json::to_string_pretty(&line).unwrap_or_default());
    ExitCode::SUCCESS
}
