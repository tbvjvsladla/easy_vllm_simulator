//! `policy_publisher`: the Rust port of `.claude/policies/runtime/evidence_publisher.py` (plan_26072506 Phase 2
//! hybrid evidence publisher). The launcher `.claude/policies/runtime/evidence_publisher.sh` starts the
//! `evidence_publisher` binary as `evidence_publisher.py` (argv[0]), so the program locates its repository exactly as
//! `Path(__file__)` did. The completion gate and the naming shim are the `policy-gate` crate; the downgrade vocabulary
//! is the adversarial-benchmark classifier (through its native launcher); nothing of theirs is copied.

pub mod bench_section;
pub mod classify;
pub mod cli;
pub mod fsx;
pub mod gate;
pub mod json;
pub mod publisher;
pub mod selftest;

use publisher::{bare_error, emit, Ctx, Exit};

/// Library surface for the verifiers that used to import the publisher (`selftest_lite_report`):
/// `report_measurement_config(text)` -> (table | None, state), `_BENCH_SRC_NAME_RE[kind].match(name) is not None`,
/// and the `LITE_BENCH_MODE` contract constant.
pub use publisher::{
    bench_src_matches as bench_src_name_matches, measurement_config as report_measurement_config,
    LITE_BENCH_MODE,
};
use std::path::{Path, PathBuf};

/// This crate's launcher (plan_26120905 X1: declared where it is read; the sub render delivers it with the crate).
pub const EVIDENCE_PUBLISHER_LAUNCHER: policy_gate::inputs::RepoInput =
    policy_gate::inputs::RepoInput::runtime(".claude/policies/runtime/evidence_publisher.sh");
pub const SCRIPT_NAME: &str = EVIDENCE_PUBLISHER_LAUNCHER.file_name();

/// `Path(__file__).resolve()` of the original: argv[0] when the launcher named it, else derived from the binary location
/// (`<repo>/.claude/rust/policy-publisher/target/<profile>/evidence_publisher`).
pub fn context(argv0: &str) -> Ctx {
    let script = if argv0.ends_with(&format!("/{SCRIPT_NAME}")) && Path::new(argv0).is_absolute() {
        PathBuf::from(argv0)
    } else {
        let exe = std::env::current_exe().unwrap_or_default();
        let mut repo = exe.clone();
        for _ in 0..5 {
            repo.pop();
        }
        EVIDENCE_PUBLISHER_LAUNCHER.at(&repo)
    };
    let script = match std::fs::canonicalize(script.parent().unwrap_or(Path::new("/"))) {
        Ok(d) => d.join(SCRIPT_NAME),
        Err(_) => script,
    };
    let mut repo = script.clone();
    for _ in 0..4 {
        repo.pop();
    }
    Ctx { script, repo }
}

fn subs() -> Vec<cli::Sub> {
    use cli::{Opt, Sub};
    let o = |flag: &'static str, required: bool| Opt {
        flag,
        required,
        choices: None,
        help: None,
    };
    let h = |flag: &'static str, required: bool, help: &'static str| Opt {
        flag,
        required,
        choices: None,
        help: Some(help),
    };
    let c = |flag: &'static str, required: bool, choices: Vec<String>| Opt {
        flag,
        required,
        choices: Some(choices),
        help: None,
    };
    let task_classes = gate::schema_enum(&["properties", "task_class", "enum"], false);
    let modes = gate::schema_enum(
        &["properties", "benchmark", "properties", "mode", "enum"],
        true,
    );
    let verdicts = gate::schema_enum(
        &["properties", "benchmark", "properties", "verdict", "enum"],
        true,
    );
    let strs = |x: &[&str]| x.iter().map(|y| y.to_string()).collect::<Vec<_>>();
    vec![
        Sub {
            name: "init",
            about: "scaffold required evidence + publication record for a topic",
            opts: vec![
                o("--repo-root", false),
                o("--topic", true),
                c("--task-class", true, task_classes),
                o("--generated-utc", true),
                o("--identity-json", true),
                o("--conditions-json", false),
                c("--benchmark-mode", false, modes),
                c("--benchmark-verdict", false, verdicts.clone()),
                o("--report-slug", false),
                Opt {
                    help: Some(
                        "정식 재분류: 반복 불성립으로 강등된 셀의 full_benchmark 토픽을 hint_map_only 로 다시 init 한다\
                         (--task-class hint_map_only · --downgrade-reason 필수 · 되돌림 ✗ · plan_26091407 §4.5)",
                    ),
                    ..c("--downgrade-from", false, strs(&publisher::DOWNGRADE_FROM_CLASSES))
                },
                h("--downgrade-reason", false, "강등 사유 — adversarial-benchmark classify_cell 의 DOWNGRADE_REASONS 어휘(run_failed|blackbox_kill)"),
            ],
        },
        Sub {
            name: "append-raw",
            about: "accumulate one raw-evidence source (append-only, atomic)",
            opts: vec![
                o("--repo-root", false),
                o("--topic", true),
                c("--kind", true, gate::evidence_kinds()),
                o("--src", true),
                o("--recorded-utc", true),
                o("--dest-name", false),
            ],
        },
        Sub {
            name: "set-narrative",
            about: "inject agent-authored narrative (explicit external input only)",
            opts: vec![
                o("--repo-root", false),
                o("--topic", true),
                c("--kind", true, strs(&publisher::NARRATIVE_KINDS)),
                o("--narrative-file", true),
                o("--author", true),
                o("--generated-utc", true),
            ],
        },
        Sub {
            name: "record-capacity-rejection",
            about: "record the raw gate_evidence pointer for a capacity_rejection topic",
            opts: vec![o("--repo-root", false), o("--topic", true), o("--gate-evidence-src", true), o("--reason", true), o("--recorded-utc", true)],
        },
        Sub {
            name: "publish-benchmark",
            about: "publish bench_report (always) and certificate (PASS-only, from a supplied artifact)",
            opts: vec![
                o("--repo-root", false),
                o("--topic", true),
                c("--verdict", true, verdicts),
                o("--generated-utc", true),
                o("--bench-report-src", true),
                o("--certificate-src", false),
                h(
                    "--verdict-json-src",
                    false,
                    "verdict_rule.sh 산출물(JSON, repo-relative). rubric authority/floor/ratio/primary_source 를 record.benchmark 로 \
                     옮겨 REFUTE 런에서도 승격 판정기가 루브릭 권한을 읽게 한다(인증서는 PASS 전용이라 REFUTE 의 carrier 가 못 된다 — \
                     plan_26082405).",
                ),
            ],
        },
        Sub {
            name: "publish-lite-report",
            about: "hint_map_only 토픽에 경량(lite) bench_report 를 바인딩한다(복사 ✗ · 측정 구성 표 bench_mode=lite 필수)",
            opts: vec![
                o("--repo-root", false),
                o("--topic", true),
                o("--generated-utc", true),
                o("--bench-report-src", true),
                h(
                    "--certificate-src",
                    false,
                    "같은 측정의 lite 등급 인증서(benchmark_mode: lite · verdict: not_applicable · lite_verdict: PASS) — hint 발행 \
                     자격의 근거(2026-09-29 plan_26092923)",
                ),
            ],
        },
        Sub {
            name: "set-promotion-target",
            about: "record the ONE hint tag this publication's promotion authorization binds to (emitted into the \
                    work-manifest by the next `finalize` · X6 · plan_26092119)",
            opts: vec![
                o("--repo-root", false),
                o("--topic", true),
                h("--tag", true, "정확한 태그 이름 1개(hint/…)"),
                h("--topology", true, "파생 라벨(예: 'multi TP=2(Ray)') — hint 발행기가 파생한다"),
                h("--anchor", true, "hint 페이로드 커밋 40자 SHA"),
                o("--generated-utc", true),
            ],
        },
        Sub {
            name: "finalize",
            about: "build a work-manifest from the publication record and delegate to completion_gate.sh verify",
            opts: vec![
                o("--repo-root", false),
                o("--topic", true),
                o("--pii-scan-json", false),
                o("--runtime-json", false),
                o("--capacity-rejection-json", false),
            ],
        },
    ]
}

/// `main(argv)`: one invocation, its stdout text and exit code (stderr is written as the original wrote it).
pub fn run(ctx: &Ctx, argv: &[String]) -> Exit {
    let parsed = match cli::parse(argv, &subs()) {
        Ok(p) => p,
        Err(m) => {
            return emit(
                &bare_error(
                    "CLI_USAGE_ERROR",
                    &format!("invalid command-line invocation: {m}"),
                ),
                2,
            )
        }
    };
    let (self_test, cmd, values) = match parsed {
        cli::Parsed::Help(text) => {
            return Exit {
                code: 0,
                stdout: text,
            }
        }
        cli::Parsed::Ok {
            self_test,
            cmd,
            values,
        } => (self_test, cmd, values),
    };
    if self_test {
        return selftest::self_test(ctx);
    }
    let cmd = match cmd {
        Some(c) => c,
        None => {
            return emit(
                &bare_error(
                    "CLI_USAGE_ERROR",
                    "no subcommand given (init|append-raw|set-narrative|publish-benchmark|publish-lite-report|set-promotion-target|finalize)",
                ),
                2,
            )
        }
    };
    let r = match cmd {
        "init" => publisher::cmd_init(ctx, &values),
        "append-raw" => publisher::cmd_append_raw(ctx, &values),
        "set-narrative" => publisher::cmd_set_narrative(ctx, &values),
        "record-capacity-rejection" => publisher::cmd_record_capacity_rejection(ctx, &values),
        "publish-benchmark" => publisher::cmd_publish_benchmark(ctx, &values),
        "publish-lite-report" => publisher::cmd_publish_lite_report(ctx, &values),
        "set-promotion-target" => publisher::cmd_set_promotion_target(ctx, &values),
        _ => publisher::cmd_finalize(ctx, &values),
    };
    match r {
        Ok(e) | Err(e) => e,
    }
}

/// The process entry: load the owners the original imported, run, print, return the exit code.
pub fn main_entry() -> i32 {
    let args: Vec<String> = std::env::args().collect();
    let argv0 = args.first().cloned().unwrap_or_default();
    let ctx = context(&argv0);
    if let Err(e) = gate::load(&ctx.repo) {
        eprintln!("{e}");
        return 1;
    }
    let out = run(&ctx, &args[1..]);
    use std::io::Write;
    let mut so = std::io::stdout();
    let _ = so.write_all(out.stdout.as_bytes());
    let _ = so.flush();
    out.code
}
