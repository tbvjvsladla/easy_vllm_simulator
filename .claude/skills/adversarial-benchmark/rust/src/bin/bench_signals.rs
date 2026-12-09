//! `bench_signals` — command line of [`sweep_stop::bench_signals`] (launcher `scripts/bench_signals.sh`).
//!
//! ```text
//! bench_signals stall --input PATH|- [--best-out REL] [--campaign-cell CELL --source SRC --utc UTC [--model M]]
//!                                                         # judge JSON on stdout · exit 0 (read .verdict) · 1 checkpoint write failed · 2 input error
//! bench_signals server-death --raw PATH [--events-dir DIR]   # rewrites a server_failed raw in place · prints the verdict
//! bench_signals lite-aggregate --cell NAME --mode sequential|simultaneous --out PATH
//!               --member CONFIG=RAW_PATH[:EXIT] ...       # exit = aggregate lite exit (0 · 6 · 7 · 9)
//! ```
//! `server-death` reads every `*.jsonl` directly under `--events-dir`; a missing directory, or no `--events-dir`, is an
//! absent source (`server_death.cause = unresolved`). Its exit is the lite exit of the resulting verdict.
use std::io::Read;
use std::path::Path;
use std::process::ExitCode;
use sweep_stop::bench_signals::{aggregate_lite, apply_server_death, judge_stall, EventsFile, Member};
use agent_runtime_support::serde_json::{self, Value};

const USAGE: &str = "usage: bench_signals stall --input PATH|- [--best-out REL] [--campaign-cell CELL --source SRC --utc UTC [--model M]]\n       bench_signals server-death --raw PATH [--events-dir DIR]\n       bench_signals lite-aggregate --cell NAME --mode sequential|simultaneous --out PATH --member CONFIG=RAW[:EXIT] ...";

fn fail(message: &str) -> ExitCode {
    eprintln!("[bench_signals] {message}\n{USAGE}");
    ExitCode::from(2)
}

fn pairs(args: &[String]) -> Result<Vec<(&str, &str)>, String> {
    let mut out = Vec::new();
    let mut it = args.iter();
    while let Some(flag) = it.next() {
        if !flag.starts_with("--") {
            return Err(format!("알 수 없는 인자: {flag}"));
        }
        let value = it.next().ok_or_else(|| format!("{flag} 에 값이 필요하다"))?;
        out.push((flag.as_str(), value.as_str()));
    }
    Ok(out)
}

fn one<'a>(pairs: &[(&str, &'a str)], flag: &str) -> Result<Option<&'a str>, String> {
    let mut found = pairs.iter().filter(|(f, _)| *f == flag).map(|(_, v)| *v);
    let first = found.next();
    if found.next().is_some() {
        return Err(format!("{flag} 는 한 번만"));
    }
    Ok(first)
}

fn read_json(path: &str) -> Result<Value, String> {
    let text = if path == "-" {
        let mut s = String::new();
        std::io::stdin().read_to_string(&mut s).map_err(|e| format!("stdin: {e}"))?;
        s
    } else {
        std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?
    };
    serde_json::from_str(&text).map_err(|e| format!("{path} 는 JSON 이 아니다: {e}"))
}

fn write_json(path: &Path, value: &Value) -> Result<(), String> {
    let mut buffer = serde_json::to_string_pretty(value).map_err(|e| e.to_string())?.into_bytes();
    buffer.push(b'\n');
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, &buffer).map_err(|e| format!("{}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("{}: {e}", path.display()))
}

/// The process exit of a lite verdict: literal statuses (the code table reads them), cross-checked against
/// `LiteVerdict::exit_code` by the test below — the verdict owner stays the single authority. Unknown = 6.
fn exit_of(verdict: &str) -> ExitCode {
    match verdict {
        "PASS" => ExitCode::SUCCESS,
        "server_failed" => ExitCode::from(7),
        "thermal_kill" => ExitCode::from(9),
        _ => ExitCode::from(6),
    }
}

fn events_files(dir: &str) -> Option<Vec<EventsFile>> {
    let entries = std::fs::read_dir(dir).ok()?;
    let mut names: Vec<_> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.is_file() && p.extension().is_some_and(|x| x == "jsonl"))
        .collect();
    names.sort();
    let files: Vec<EventsFile> = names
        .into_iter()
        .filter_map(|p| {
            let bytes = std::fs::read(&p).ok()?;
            let text = String::from_utf8_lossy(&bytes);
            Some(EventsFile { path: p.to_string_lossy().into_owned(), lines: text.lines().map(str::to_string).collect() })
        })
        .collect();
    (!files.is_empty()).then_some(files)
}

/// `stall` side effects, only when asked: `--best-out REL` writes the best-so-far JSON (repo-relative); with `--campaign-cell CELL
/// --source SRC --utc UTC [--model M]` a `bench_stall` verdict opens the cell's resumable checkpoint through the one writer
/// (`campaign_init --identity CELL --identity-op checkpoint --stop-reason bench_stall --best-so-far REL`).
fn stall_checkpoint(p: &[(&str, &str)], out: &Value) -> Result<ExitCode, String> {
    let best_out = one(p, "--best-out")?;
    let cell = one(p, "--campaign-cell")?;
    let known = ["--input", "--best-out", "--campaign-cell", "--source", "--utc", "--model"];
    if let Some((flag, _)) = p.iter().find(|(f, _)| !known.contains(f)) {
        return Err(format!("알 수 없는 인자: {flag}"));
    }
    let root = std::env::var_os("BENCH_SIGNALS_REPO_ROOT").map(std::path::PathBuf::from);
    if let Some(rel) = best_out {
        if Path::new(rel).is_absolute() || rel.split('/').any(|c| c == "..") {
            return Err(format!("--best-out {rel}: 저장소 상대 경로여야 한다(campaign_init 이 저장소 기준으로 읽는다)"));
        }
        let root = root.as_deref().ok_or("BENCH_SIGNALS_REPO_ROOT 없음(launcher scripts/bench_signals.sh 로 부른다)")?;
        let target = root.join(rel);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        write_json(&target, &out["best_so_far"])?;
    }
    let Some(cell) = cell else { return Ok(ExitCode::SUCCESS) };
    if out["verdict"] != "bench_stall" {
        return Ok(ExitCode::SUCCESS);
    }
    let source = one(p, "--source")?.ok_or("--campaign-cell 에는 --source(판정 입력의 출처)가 필요하다")?;
    let utc = one(p, "--utc")?.ok_or("--campaign-cell 에는 --utc(기록 시각)가 필요하다")?;
    let root = root.ok_or("BENCH_SIGNALS_REPO_ROOT 없음(launcher scripts/bench_signals.sh 로 부른다)")?;
    let writer = root.join(".claude/skills/terraforming_node/scripts/campaign_init.sh");
    let mut command = std::process::Command::new("bash");
    command.current_dir(&root).arg(&writer).args(["--identity", cell, "--identity-op", "checkpoint", "--stop-reason", "bench_stall", "--source", source, "--utc", utc]);
    if let Some(rel) = best_out {
        command.args(["--best-so-far", rel]);
    }
    if let Some(model) = one(p, "--model")? {
        command.args(["--model", model]);
    }
    let status = command.status().map_err(|e| format!("{}: {e}", writer.display()))?;
    if status.success() {
        Ok(ExitCode::SUCCESS)
    } else {
        eprintln!("[bench_signals] bench_stall 체크포인트 기록 실패(campaign_init rc {:?}) — 판정은 위 stdout 에 남았다", status.code());
        Ok(ExitCode::FAILURE)
    }
}

fn run(args: &[String]) -> Result<ExitCode, String> {
    let (command, rest) = args.split_first().ok_or("하위명령이 없다")?;
    let p = pairs(rest)?;
    match command.as_str() {
        "stall" => {
            let input = one(&p, "--input")?.ok_or("--input 이 필요하다")?;
            let out = judge_stall(&read_json(input)?)?;
            println!("{}", serde_json::to_string_pretty(&out).map_err(|e| e.to_string())?);
            stall_checkpoint(&p, &out)
        }
        "server-death" => {
            if let Some((flag, _)) = p.iter().find(|(f, _)| !["--raw", "--events-dir"].contains(f)) {
                return Err(format!("알 수 없는 인자: {flag}"));
            }
            let raw_path = one(&p, "--raw")?.ok_or("--raw 가 필요하다")?;
            let dir = one(&p, "--events-dir")?.unwrap_or("");
            let mut raw = read_json(raw_path)?;
            let events = if dir.is_empty() { None } else { events_files(dir) };
            let verdict = apply_server_death(&mut raw, events.as_deref(), dir);
            write_json(Path::new(raw_path), &raw)?;
            println!("{verdict}");
            Ok(exit_of(&verdict))
        }
        "lite-aggregate" => {
            let cell = one(&p, "--cell")?.ok_or("--cell 이 필요하다")?;
            let mode = one(&p, "--mode")?.ok_or("--mode 가 필요하다")?;
            let out = one(&p, "--out")?.ok_or("--out 이 필요하다")?;
            let mut members = Vec::new();
            for spec in p.iter().filter(|(f, _)| *f == "--member").map(|(_, v)| *v) {
                let (config, rest) = spec.split_once('=').ok_or_else(|| format!("--member {spec}: CONFIG=RAW[:EXIT]"))?;
                let (raw_path, exit) = match rest.rsplit_once(':') {
                    Some((path, code)) if !code.is_empty() && code.bytes().all(|b| b.is_ascii_digit()) => {
                        (path, code.parse::<i64>().map_err(|e| e.to_string())?)
                    }
                    _ => (rest, -1),
                };
                if config.is_empty() || raw_path.is_empty() {
                    return Err(format!("--member {spec}: CONFIG 와 RAW 가 비었다"));
                }
                let raw = read_json(raw_path).ok();
                members.push(Member { config: config.into(), raw_path: raw_path.into(), raw, exit });
            }
            let unknown: Vec<_> = p.iter().filter(|(f, _)| !["--cell", "--mode", "--out", "--member"].contains(f)).collect();
            if let Some((flag, _)) = unknown.first() {
                return Err(format!("알 수 없는 인자: {flag}"));
            }
            let (doc, _) = aggregate_lite(mode, cell, &members)?;
            write_json(Path::new(out), &doc)?;
            println!("{}", doc["lite_verdict"].as_str().unwrap_or(""));
            Ok(exit_of(doc["lite_verdict"].as_str().unwrap_or("")))
        }
        other => Err(format!("알 수 없는 하위명령: {other}")),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|a| a == "-h" || a == "--help") {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    match run(&args) {
        Ok(code) => code,
        Err(message) => fail(&message),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sweep_stop::bench_signals::AGGREGATE_PRIORITY;

    #[test]
    fn literal_exits_agree_with_the_verdict_owner() {
        for verdict in AGGREGATE_PRIORITY {
            let code = u8::try_from(verdict.exit_code()).expect("u8");
            let expected: ExitCode = code.into();
            assert_eq!(exit_of(verdict.label()), expected, "{}", verdict.label());
        }
        assert_eq!(exit_of("anything else"), ExitCode::from(6));
    }
}
