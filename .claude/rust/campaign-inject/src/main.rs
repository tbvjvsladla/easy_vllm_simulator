//! `campaign_inject` — dev-only (plan_26120919 §5 live (b)/(c)). Not a launcher target; run it from the crate's target dir.

use campaign_inject::{copy_trial_line, harness_deficit, lite_server_failed, provenance_sidecar, replay_line, stale_report};
use std::path::Path;
use std::process::ExitCode;

const USAGE: &str = "usage: campaign_inject replay-line --ledger L --index N --utc U
       campaign_inject stale-report --identity-ledger L --task-digest D --out FILE --utc U
       campaign_inject harness-deficit --identity-ledger L --cell C --source S --utc U
       campaign_inject lite-server-failed --raw LITE_RAW --out FILE --utc U
       campaign_inject copy-trial-line --from TRIAL_LEDGER --index N --to CELL_TRIAL_LEDGER [--run-id R] --utc U
Every line written carries provenance=injected (dev-only; no operational path calls this).";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let get = |flag: &str| args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1)).cloned();
    let need = |flag: &str| get(flag).ok_or(format!("{flag} 가 필요하다"));
    let result = match args.first().map(String::as_str) {
        Some("-h") | Some("--help") => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Some("replay-line") => (|| {
            let index = need("--index")?.parse::<usize>().map_err(|e| e.to_string())?;
            replay_line(Path::new(&need("--ledger")?), index, &need("--utc")?)
        })(),
        Some("stale-report") => (|| {
            let ledger = need("--identity-ledger")?;
            let report = stale_report(Path::new(&ledger), &need("--task-digest")?)?;
            let out = need("--out")?;
            let text = agent_runtime_support::serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?;
            std::fs::write(&out, text + "\n").map_err(|e| e.to_string())?;
            let side = provenance_sidecar(Path::new(&ledger), &need("--utc")?);
            std::fs::write(format!("{out}.provenance.json"), side.to_string() + "\n").map_err(|e| e.to_string())?;
            Ok(report)
        })(),
        Some("harness-deficit") => (|| {
            harness_deficit(
                Path::new(&need("--identity-ledger")?),
                &need("--cell")?,
                &need("--source")?,
                &need("--utc")?,
            )
        })(),
        Some("copy-trial-line") => (|| {
            let index = need("--index")?.parse::<usize>().map_err(|e| e.to_string())?;
            copy_trial_line(
                Path::new(&need("--from")?),
                index,
                Path::new(&need("--to")?),
                get("--run-id").as_deref(),
                &need("--utc")?,
            )
        })(),
        Some("lite-server-failed") => (|| {
            let v = lite_server_failed(Path::new(&need("--raw")?), &need("--utc")?)?;
            let out = need("--out")?;
            let text = agent_runtime_support::serde_json::to_string_pretty(&v).map_err(|e| e.to_string())?;
            std::fs::write(&out, text + "\n").map_err(|e| e.to_string())?;
            Ok(v)
        })(),
        _ => Err(USAGE.to_string()),
    };
    match result {
        Ok(v) => {
            println!("{v}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("[campaign_inject] {e}");
            ExitCode::from(2)
        }
    }
}
