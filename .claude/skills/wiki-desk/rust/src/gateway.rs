//! The main-node forced command. Remote arguments never select the shelf or actor.
use crate::remote::{decode_argv, PROTOCOL_TOKEN};
use crate::shelf::{check_owner, gateway_contract, gateway_mirror, LOCK_WAIT_SECONDS, MAIN_OWNER};
use std::path::{Path, PathBuf};
use std::process::Command;

const REFUSED: u8 = 126;

#[derive(Debug)]
pub struct Failure {
    pub code: u8,
    pub message: String,
}

impl From<String> for Failure {
    fn from(message: String) -> Self {
        Self {
            code: 1,
            message: format!("Error: {message}"),
        }
    }
}

fn refuse(why: impl std::fmt::Display) -> Failure {
    Failure {
        code: REFUSED,
        message: format!("wiki-desk gateway: 거부 — {why}"),
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Route {
    Wiki(Vec<String>),
    Receive,
}

pub fn vet(original: &str, node: &str, mirror_root: &str, root: &Path) -> Result<Route, Failure> {
    if let Some(token) = original.strip_prefix(&format!("{PROTOCOL_TOKEN} ")) {
        if token.contains(' ') {
            return Err(refuse("프로토콜 토큰 뒤에는 인코딩된 argv 하나만 온다"));
        }
        let argv = decode_argv(token).map_err(refuse)?;
        return wiki_args(argv, node, mirror_root, root).map(Route::Wiki);
    }
    if original == "rsync --server" || original.starts_with("rsync --server ") {
        if original.split(' ').any(|arg| arg == "--sender") {
            return Err(refuse(
                "반출용 rsync(--sender)는 열지 않는다 — 반출은 질의 결과뿐이다",
            ));
        }
        return Ok(Route::Receive);
    }
    Err(refuse("허용 목록 밖 명령"))
}

fn wiki_args(
    argv: Vec<String>,
    node: &str,
    mirror_root: &str,
    root: &Path,
) -> Result<Vec<String>, Failure> {
    let cmd = &argv[0];
    let (valued, boolean, max_positionals): (&[&str], &[&str], _) = match cmd.as_str() {
        "query" => (&["--terms", "--limit"], &[], 0),
        "read" | "tree" => (&[], &[], 1),
        "check" | "status" | "contract" => (&[], &[], 0),
        "sync" => (
            &["--request-id", "--payload-sha", "--accept-removed"],
            &["--apply"],
            0,
        ),
        _ => {
            return Err(refuse(format!(
                "허용되지 않은 명령: {}",
                crate::json(&cmd.as_str().into())
            )))
        }
    };
    let mut rest = argv[1..].iter();
    let mut positionals = 0;
    while let Some(arg) = rest.next() {
        if valued.contains(&arg.as_str()) {
            let value = rest
                .next()
                .ok_or_else(|| refuse(format!("{arg} 값 누락")))?;
            if arg == "--accept-removed"
                && !(crate::shelf::safe_relative(value).is_ok()
                    && value.starts_with(&format!("{mirror_root}/{node}/")))
            {
                return Err(refuse(format!("자기 미러 밖 경로 수용 지정: {value}")));
            }
        } else if arg.starts_with("--") {
            if !boolean.contains(&arg.as_str()) {
                return Err(refuse(format!("{cmd} 에 허용되지 않은 플래그: {arg}")));
            }
        } else {
            positionals += 1;
            if positionals > max_positionals {
                return Err(refuse(format!("{cmd} 위치 인자 초과")));
            }
        }
    }
    let mut out = argv;
    if out[0] == "sync" {
        if !out.iter().any(|arg| arg == "--apply") {
            return Err(refuse("게이트웨이 sync 는 입고(--apply)만 받는다"));
        }
        if !out.iter().any(|arg| arg == "--request-id") {
            return Err(refuse("게이트웨이 입고는 멱등 키(--request-id)가 필요하다"));
        }
        out.extend(["--as".into(), node.into()]);
    }
    out.extend([
        "--root".into(),
        root.to_string_lossy().into_owned(),
        "--local".into(),
    ]);
    Ok(out)
}

/// The launcher and direct binary share the delivered target layout. Resolve it
/// from the executable even when the forced command starts in the login home.
pub fn delivered_root(executable: &Path) -> Result<&Path, String> {
    let dir = executable.parent().unwrap_or(executable);
    let Some(target) = dir.parent() else {
        return Err("wiki-desk gateway: 실행파일 배치 경로 오류".into());
    };
    target
        .ancestors()
        .nth(4)
        .and_then(|claude| claude.parent().map(|repo| (claude, repo)))
        .filter(|(_, repo)| target == repo.join(".claude/skills/wiki-desk/rust/target"))
        .map(|(_, repo)| repo)
        .ok_or_else(|| "wiki-desk gateway: 실행파일 배치 경로 오류".into())
}

pub fn run(
    root: &Path,
    cli: PathBuf,
    argv: &[String],
    original: Option<&str>,
) -> Result<u8, Failure> {
    // Match the original's process argv lookup, including the first argument
    // when --node is absent.
    let node = match argv.iter().position(|arg| arg == "--node") {
        Some(index) => argv.get(index + 1),
        None => argv.first(),
    }
    .ok_or_else(|| refuse("--node 누락(authorized_keys 설정 오류)"))?;
    check_owner(node)?;
    if node == MAIN_OWNER {
        return Err(format!("node_id 형식 오류(또는 예약어 main): \"{MAIN_OWNER}\"").into());
    }
    let original =
        original.ok_or_else(|| refuse("SSH_ORIGINAL_COMMAND 없음 — 대화형 셸은 열지 않는다"))?;
    let (wiki, mirror_root) = gateway_contract(root)?;
    match vet(original, node, &mirror_root, root)? {
        Route::Wiki(args) => {
            if let Some((index, arg)) = args.iter().enumerate().find(|(_, arg)| arg.contains('\0'))
            {
                return Err(Failure {
                    code: 1,
                    message: format!("TypeError [ERR_INVALID_ARG_VALUE]: The argument 'args[{}]' must be a string without null bytes. Received {}", index + 1, crate::json(&arg.as_str().into())),
                });
            }
            Ok(Command::new(cli)
                .args(args)
                .status()
                .ok()
                .and_then(|s| s.code())
                .unwrap_or(1) as u8)
        }
        Route::Receive => {
            let mirror = gateway_mirror(root, &mirror_root, node)?;
            std::fs::create_dir_all(&mirror)
                .map_err(|e| crate::cli::file_error(e, &mirror.to_string_lossy()))?;
            let status = Command::new("flock")
                .args(["-x", "-w", &LOCK_WAIT_SECONDS.to_string()])
                .arg(wiki)
                .args(["rrsync", "-wo"])
                .arg(mirror)
                .env("SSH_ORIGINAL_COMMAND", original)
                .status()
                .map_err(|e| {
                    refuse(format!(
                        "rrsync/flock 실행 실패: {}",
                        crate::remote::spawn_error("flock", &e)
                    ))
                })?;
            Ok(status.code().unwrap_or(1) as u8)
        }
    }
}
