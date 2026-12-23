//! The five commands: make, check, push, catalog derive, match.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Arg, ArgAction, ArgMatches, Command};

use crate::check::{self, Draft, Site};
use crate::scrub::files_below;
use crate::tag::{self, Approval};
use crate::{catalog, env_file, fail, payload, Result, Value};

fn command() -> Command {
    let value = |name: &'static str, value_name: &'static str, help: &'static str| {
        Arg::new(name).long(name).value_name(value_name).help(help)
    };
    let flag = |name: &'static str, help: &'static str| {
        Arg::new(name)
            .long(name)
            .action(ArgAction::SetTrue)
            .help(help)
    };
    let draft = || Arg::new("draft").required(true).value_name("초안 폴더");
    let remote = || value("remote", "원격", "git 원격").default_value("origin");
    let clone = || value("hint-clone", "폴더", "태그를 만들고 올릴 별도 클론");
    Command::new("hint")
        .about("서빙 기록을 hint 태그로 만들고 올린다")
        .subcommand_required(true)
        .arg(value("repo", "저장소", "작업 저장소").global(true))
        .subcommand(
            Command::new("make")
                .about("서빙 기록으로 초안을 만든다")
                .arg(value("config", "이름", "서빙 설정 이름").required(true))
                .arg(
                    value("topology", "single|multi", "output 폴더")
                        .value_parser(["single", "multi"]),
                )
                .arg(value("plane", "docker|venv", "실행 방식").value_parser(["docker", "venv"]))
                .arg(flag("failed", "서빙 실패 기록으로 만든다"))
                .arg(value("out", "폴더", "초안을 둘 폴더"))
                .arg(remote())
                .arg(clone()),
        )
        .subcommand(
            Command::new("check")
                .about("초안을 점검한다")
                .arg(draft())
                .arg(flag("json", "JSON 출력"))
                .arg(clone()),
        )
        .subcommand(
            Command::new("push")
                .about("승인받은 초안을 태그로 올린다")
                .arg(draft())
                .arg(
                    value("approved", "사용자 말", "사용자가 승인한 말").conflicts_with("campaign"),
                )
                .arg(value("campaign", "id", "사전 승인한 캠페인").requires("cell"))
                .arg(value("cell", "셀", "캠페인의 셀"))
                .arg(value("remote", "원격", "git 원격"))
                .arg(clone()),
        )
        .subcommand(
            Command::new("catalog")
                .about("태그 목록")
                .subcommand_required(true)
                .subcommand(
                    Command::new("derive")
                        .about("원격 태그에서 hints/index.json 과 HINTS.md 를 만든다")
                        .arg(remote())
                        .arg(value("generated-kst", "시각", "YYYY-MM-DDTHH:MM:SS")),
                ),
        )
        .subcommand(
            Command::new("match")
                .about("비슷한 태그를 찾는다")
                .arg(value("vllm", "V", "vLLM 버전").required(true))
                .arg(value("model", "M", "모델 이름").required(true))
                .arg(value("arch", "A", "장비 형상"))
                .arg(flag("include-other", "다른 모델도 보인다"))
                .arg(flag("json", "JSON 출력")),
        )
}

fn text<'a>(args: &'a ArgMatches, name: &str) -> Option<&'a str> {
    args.try_get_one::<String>(name)
        .ok()
        .flatten()
        .map(String::as_str)
}

/// The repository this skill is installed in: `<repo>/skills/hint-publisher/rust/target/<profile>/hint`.
fn own_repo() -> Result<PathBuf> {
    let binary = std::env::current_exe()
        .or_else(|e| fail(format!("실행 파일 위치를 읽지 못했습니다: {e}")))?;
    match binary.ancestors().nth(6) {
        Some(repo) => Ok(repo.to_owned()),
        None => fail("--repo 를 주세요."),
    }
}

/// The workspace, and the hint clone when one is configured.
fn site(workspace: &Path, args: &ArgMatches, remote: &str) -> Result<(Site, bool)> {
    let configured = text(args, "hint-clone")
        .map(str::to_owned)
        .or_else(|| std::env::var("HINT_CLONE_DIR").ok())
        .or_else(|| {
            env_file(&workspace.join(crate::git::TOKEN_ENV_FILE_REL))
                .into_iter()
                .find_map(|(k, v)| (k == "HINT_CLONE_DIR").then_some(v))
        })
        .filter(|v| !v.is_empty());
    let git_dir = match &configured {
        Some(clone) => {
            let clone = Path::new(clone);
            let real = |p: &Path| {
                p.canonicalize()
                    .or_else(|e| fail(format!("{}: {e}", p.display())))
            };
            let found = crate::git::Git::new(clone).out(&["rev-parse", "--absolute-git-dir"])?;
            let own = crate::git::Git::new(workspace).out(&["rev-parse", "--absolute-git-dir"]);
            if real(clone)? == real(workspace)? || own.is_ok_and(|own| own == found) {
                return fail("hint 클론은 작업 저장소와 다른 저장소여야 합니다.");
            }
            clone.to_owned()
        }
        None => workspace.to_owned(),
    };
    let site = Site {
        workspace: workspace.to_owned(),
        git_dir,
        remote: remote.to_owned(),
    };
    Ok((site, configured.is_some()))
}

fn print_findings(report: &check::Report) {
    if report.blocked.is_empty() {
        println!("점검: 통과");
    } else {
        println!("점검: 막힘 {}건", report.blocked.len());
    }
    for (label, rows) in [
        ("막힘", &report.blocked),
        ("적어 둠", &report.noted),
        ("확인 못 함", &report.unknown),
    ] {
        for row in rows {
            let part = |k: &str| row[k].as_str().unwrap_or("");
            println!(
                "  [{label}] {} {}: {}",
                part("kind"),
                part("where"),
                part("message")
            );
        }
    }
}

fn status(report: &check::Report) -> ExitCode {
    ExitCode::from(u8::from(!report.blocked.is_empty()))
}

fn make(repo: &Path, args: &ArgMatches) -> Result<ExitCode> {
    let remote = text(args, "remote").unwrap_or("origin");
    let (site, _) = site(repo, args, remote)?;
    let request = payload::Request {
        repo,
        config: text(args, "config").unwrap_or_default(),
        topology: text(args, "topology"),
        plane: text(args, "plane"),
        failed: args.get_flag("failed"),
        out: text(args, "out").map(Path::new),
        remote,
    };
    let made = payload::make(&request, &site.git_dir)?;
    let report = check::run(&Draft::open(&made.dir)?, &site)?;
    println!(
        "이름: {}\n결과: {}\n원격: {remote}\n파일:",
        made.tag, made.result
    );
    let payload = made.dir.join("payload");
    for file in files_below(&payload) {
        println!(
            "  {}",
            file.strip_prefix(&payload).unwrap_or(&file).display()
        );
    }
    print_findings(&report);
    let list = |words: &[String]| {
        if words.is_empty() {
            "없음".to_owned()
        } else {
            words.join(", ")
        }
    };
    println!(
        "새 이름 단어: {}\n\"없음\"으로 적은 것: {}",
        list(&made.new_words),
        list(&made.missing)
    );
    println!("DRAFT {}", made.dir.display());
    Ok(status(&report))
}

fn check_command(repo: &Path, args: &ArgMatches) -> Result<ExitCode> {
    let draft = Draft::open(Path::new(text(args, "draft").unwrap_or_default()))?;
    let (site, _) = site(repo, args, draft.doc["remote"].as_str().unwrap_or("origin"))?;
    let report = check::run(&draft, &site)?;
    if args.get_flag("json") {
        print!("{}", crate::json_text(&report.to_json()));
    } else {
        print_findings(&report);
    }
    Ok(status(&report))
}

fn push(repo: &Path, args: &ArgMatches) -> Result<ExitCode> {
    let approval = match (text(args, "approved"), text(args, "campaign"), text(args, "cell")) {
        (Some(words), None, _) => Approval::Said(words),
        (None, Some(id), Some(cell)) => Approval::Campaign { id, cell },
        _ => return fail("승인이 없습니다. --approved \"<사용자 말>\" 또는 --campaign <id> --cell <셀> 을 주세요."),
    };
    let mut draft = Draft::open(Path::new(text(args, "draft").unwrap_or_default()))?;
    let recorded = draft.doc["remote"].as_str().unwrap_or("origin").to_owned();
    let remote = text(args, "remote").unwrap_or(&recorded);
    let (site, cloned) = site(repo, args, remote)?;
    tag::push(&mut draft, &site, &approval)?;
    if cloned {
        println!("별도 클론에서 올렸습니다. 목록 갱신(catalog derive)은 메인에서 합니다.");
    } else if repo.join("hints/.central_authority").is_file() {
        catalog::derive(repo, remote, None)?;
    } else {
        println!("목록 갱신은 메인에서 합니다.");
    }
    Ok(ExitCode::SUCCESS)
}

fn find(repo: &Path, args: &ArgMatches) -> Result<ExitCode> {
    let query = catalog::Query {
        vllm: text(args, "vllm").unwrap_or_default(),
        model: text(args, "model").unwrap_or_default(),
        arch: text(args, "arch"),
        include_other: args.get_flag("include-other"),
    };
    let (rows, total) = catalog::find(repo, &query)?;
    if args.get_flag("json") {
        print!("{}", crate::json_text(&Value::Array(rows)));
    } else {
        println!("{}", catalog::format_match(&rows, total, &query));
    }
    Ok(ExitCode::SUCCESS)
}

fn dispatch(matches: &ArgMatches) -> Result<ExitCode> {
    let Some((name, args)) = matches.subcommand() else {
        return fail("명령을 주세요.");
    };
    let repo = match text(args, "repo").or_else(|| text(matches, "repo")) {
        Some(repo) => PathBuf::from(repo),
        None => own_repo()?,
    };
    let repo = repo
        .canonicalize()
        .or_else(|e| fail(format!("저장소를 열 수 없습니다: {} ({e})", repo.display())))?;
    match name {
        "make" => make(&repo, args),
        "check" => check_command(&repo, args),
        "push" => push(&repo, args),
        "match" => find(&repo, args),
        "catalog" => {
            let Some((_, derive)) = args.subcommand() else {
                return fail("catalog derive 를 쓰세요.");
            };
            let repo = text(derive, "repo").map_or(repo, PathBuf::from);
            catalog::derive(
                &repo,
                text(derive, "remote").unwrap_or("origin"),
                text(derive, "generated-kst"),
            )?;
            Ok(ExitCode::SUCCESS)
        }
        other => fail(format!("모르는 명령: {other}")),
    }
}

/// Parses the arguments and runs one command. Exit code 2 means unusable input or a failed command.
pub fn run() -> ExitCode {
    let matches = command().get_matches();
    dispatch(&matches).unwrap_or_else(|e| {
        eprintln!("[hint] {e}");
        ExitCode::from(2)
    })
}
