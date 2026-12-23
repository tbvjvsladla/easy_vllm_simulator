//! `render_bench_section`: bench_report reader and renderer, launched by `scripts/render_bench_section.sh`.
fn main() -> std::process::ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = sweep_stop::render_bench_section::main(&args);
    std::process::ExitCode::from(u8::try_from(code).unwrap_or(1))
}
