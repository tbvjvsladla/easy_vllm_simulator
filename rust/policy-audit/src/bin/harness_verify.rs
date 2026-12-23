use std::process::ExitCode;

fn main() -> ExitCode {
    let argv: Vec<String> = std::env::args().collect();
    let argv0 = argv.first().cloned().unwrap_or_default();
    let repo = policy_audit::harness::repo_from(&argv0);
    let code = policy_audit::harness::main_with(&argv[argv.len().min(1)..], &repo);
    ExitCode::from((code & 0xff) as u8)
}
