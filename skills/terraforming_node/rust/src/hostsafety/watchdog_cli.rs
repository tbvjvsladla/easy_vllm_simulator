//! The command line of `blackbox_watchdog`: `mem` (the ETA watchdog), `thermal` (the thermal/power watchdog) and `vram`
//! (the discrete-only VRAM watchdog, installed as `easy-vllm-vramwatch`). The
//! arguments after the sub-command are the ones of the daemon itself and pass through unread.
use super::{eta_watchdog, thermal_watchdog, vram_watchdog};
use clap::{Arg, ArgAction, Command};

fn sub(name: &'static str, about: &'static str) -> Command {
    Command::new(name).about(about).disable_help_flag(true).arg(
        Arg::new("args")
            .num_args(0..)
            .trailing_var_arg(true)
            .allow_hyphen_values(true)
            .action(ArgAction::Append)
            .value_name("[--dry-run] [name_filter|@vllm] [interval_sec] | --self-test"),
    )
}

fn cli() -> Command {
    Command::new("blackbox_watchdog")
        .about("노드 블랙박스 반사 방어 데몬 — 상주 유닛이 설치본 easy-vllm-bb-watchdog(mem)·easy-vllm-bb-tp-watchdog(thermal)로 실행한다")
        .disable_version_flag(true)
        .subcommand_required(true)
        .subcommand(sub("mem", "ETA 기반 메모리 반사 방어(하강 속도로 0 까지 남은 시간을 외삽해 서빙 컨테이너를 죽인다)"))
        .subcommand(sub("thermal", "열·전력 봉투 워치독(GPU 전력·SoC 온도의 지속 시간이 임계를 넘으면 서빙 컨테이너를 죽인다)"))
        .subcommand(sub("vram", "discrete 전용 VRAM 워치독(서빙 프로세스의 GPU 메모리가 엔진 로그의 적용 예산 + manifest host_safety.vram_margin_mib 를 넘으면 서빙을 죽인다 · 라이브 미검증)"))
}

/// Parses `argv` (without the program name) and runs the daemon; the return value is the exit code.
pub fn main_with(argv: Vec<String>) -> i32 {
    let m = match cli()
        .try_get_matches_from(std::iter::once("blackbox_watchdog".to_string()).chain(argv))
    {
        Ok(m) => m,
        Err(e) => {
            let code = if e.use_stderr() { 2 } else { 0 };
            let _ = e.print();
            return code;
        }
    };
    let (name, sm) = m.subcommand().expect("subcommand is required");
    let rest: Vec<String> = sm
        .get_many::<String>("args")
        .map(|v| v.cloned().collect())
        .unwrap_or_default();
    match name {
        "mem" => eta_watchdog::main_with(rest),
        "vram" => vram_watchdog::main_with(rest),
        _ => thermal_watchdog::main_with(rest),
    }
}
