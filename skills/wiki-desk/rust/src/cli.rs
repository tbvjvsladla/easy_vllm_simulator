//! Arguments, library selection and output for the wiki-desk executable.
use crate::markdown::Markdown;
use crate::shelf::{
    check_id, check_owner, initialize, LockMode, ReconcileOptions, Request, Result, Shelf,
    MAIN_OWNER,
};
use crate::{json, parse_json, render_json, trim};
use agent_runtime_support::serde_json::{self, json, Value};
use fancy_regex::Regex;
use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;

const USAGE: &str = "명령: init --contract <파일> [--apply] | sync [--apply] [--as <main|node_id|all>] [--request-id ID --payload-sha SHA]
      [--accept-removed P]... [--relocate OLD=NEW]... | query --terms <질의>... [--limit N] | read <경로:시작-끝> | tree <경로>
      | check | status | contract | remove [--apply]
공통: --root <프로젝트 루트>(생략 시 현재 디렉터리) · --local(접근자 무시 — 게이트웨이 전용)";

#[derive(Debug)]
pub struct CliError {
    message: String,
    kind: &'static str,
}

impl From<String> for CliError {
    fn from(message: String) -> Self {
        Self {
            message,
            kind: "Error",
        }
    }
}

impl std::fmt::Display for CliError {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(out, "{}: {}", self.kind, self.message)
    }
}

impl CliError {
    fn option(message: String, known: bool) -> Self {
        let kind = if known {
            "TypeError [ERR_PARSE_ARGS_INVALID_OPTION_VALUE]"
        } else {
            "TypeError [ERR_PARSE_ARGS_UNKNOWN_OPTION]"
        };
        Self { message, kind }
    }
}

#[derive(Default)]
struct Args<'a> {
    positionals: Vec<&'a str>,
    values: HashMap<&'a str, Vec<&'a str>>,
    apply: bool,
    local: bool,
}

impl<'a> Args<'a> {
    fn parse(argv: &'a [String]) -> std::result::Result<Self, CliError> {
        let mut parsed = Self::default();
        let mut args = argv.iter().map(String::as_str);
        while let Some(arg) = args.next() {
            if arg == "--" {
                parsed.positionals.extend(args);
                break;
            }
            if arg == "-" || !arg.starts_with('-') {
                parsed.positionals.push(arg);
                continue;
            }
            let (name, inline) = match arg.split_once('=') {
                Some((key, value)) if arg.starts_with("--") && key.len() > 2 => (key, Some(value)),
                _ => (arg, None),
            };
            match name {
                "--apply" | "--local" => {
                    if inline.is_some() {
                        return Err(CliError::option(
                            format!("Option '{name}' does not take an argument"),
                            true,
                        ));
                    }
                    parsed.apply |= name == "--apply";
                    parsed.local |= name == "--local";
                }
                "--root" | "--contract" | "--terms" | "--limit" | "--accept-removed"
                | "--relocate" | "--as" | "--request-id" | "--payload-sha" => {
                    let value = match inline.or_else(|| args.next()) {
                        None => {
                            return Err(CliError::option(
                                format!("Option '{name} <value>' argument missing"),
                                true,
                            ))
                        }
                        Some(value)
                            if inline.is_none() && value != "-" && value.starts_with('-') =>
                        {
                            return Err(CliError::option(format!(
                                "Option '{name}' argument is ambiguous.\nDid you forget to specify the option argument for '{name}'?\nTo specify an option argument starting with a dash use '{name}=-XYZ'."
                            ), true));
                        }
                        Some(value) => value,
                    };
                    parsed.values.entry(name).or_default().push(value);
                }
                _ => {
                    let short;
                    let name = if arg.starts_with("--") {
                        name
                    } else {
                        short = format!("-{}", arg[1..].chars().next().unwrap());
                        &short
                    };
                    return Err(CliError::option(format!(
                        "Unknown option '{name}'. To specify a positional argument starting with a '-', place it at the end of the command after '--', as in '-- \"{name}\""
                    ), false));
                }
            }
        }
        Ok(parsed)
    }

    fn all(&self, key: &str) -> &[&'a str] {
        self.values.get(key).map_or(&[], Vec::as_slice)
    }

    fn last(&self, key: &str) -> Option<&'a str> {
        self.all(key).last().copied()
    }

    fn limit(&self) -> Result<Option<usize>> {
        self.last("--limit")
            .map(|raw| {
                let number = number(raw);
                if number > 0.0 && number.fract() == 0.0 {
                    Ok(number as usize)
                } else {
                    Err(format!("--limit는 양의 정수: {raw}"))
                }
            })
            .transpose()
    }
}

fn number(raw: &str) -> f64 {
    let text = trim(raw);
    let prefix = text.as_bytes().get(..2);
    let radix = match prefix {
        Some(b"0x" | b"0X") => 16,
        Some(b"0o" | b"0O") => 8,
        Some(b"0b" | b"0B") => 2,
        _ => return text.parse().unwrap_or(f64::NAN),
    };
    text[2..]
        .chars()
        .try_fold(0.0, |n, c| {
            Some(n * f64::from(radix) + f64::from(c.to_digit(radix)?))
        })
        .unwrap_or(f64::NAN)
}

fn need<'a>(value: Option<&'a str>, name: &str) -> Result<&'a str> {
    value
        .filter(|v| !v.is_empty())
        .ok_or_else(|| format!("{name} 필요\n{USAGE}"))
}

fn root(cwd: &Path, path: Option<&str>) -> PathBuf {
    let mut root = PathBuf::new();
    for component in cwd.join(path.unwrap_or("")).components() {
        match component {
            Component::ParentDir => {
                root.pop();
            }
            _ => root.push(component),
        }
    }
    root
}

pub(crate) fn file_error(error: std::io::Error, path: &str) -> String {
    let code = match error.raw_os_error() {
        Some(libc::ENOENT) => "ENOENT: no such file or directory",
        Some(libc::EACCES) => "EACCES: permission denied",
        Some(libc::EISDIR) => return "EISDIR: illegal operation on a directory, read".into(),
        Some(libc::ENOTDIR) => "ENOTDIR: not a directory",
        Some(libc::ELOOP) => "ELOOP: too many symbolic links encountered",
        _ => return format!("{path}: {error}"),
    };
    format!("{code}, open '{path}'")
}

fn init(root: &Path, args: &Args<'_>, now: &str) -> Result<Value> {
    let path = need(args.last("--contract"), "--contract")?;
    let bytes = std::fs::read(path).map_err(|e| file_error(e, path))?;
    if let Err(error) = parse_json(&String::from_utf8_lossy(&bytes)) {
        return Err(format!("JSON 형식 오류({path}): {error}"));
    }
    serde_json::to_value(initialize(root, &bytes, args.apply, now)?).map_err(|e| e.to_string())
}

fn sync(shelf: &Shelf, args: &Args<'_>, now: &str) -> Result<Value> {
    let owner = match args.last("--as").unwrap_or(MAIN_OWNER) {
        "all" => None,
        owner => {
            check_owner(owner)?;
            Some(owner)
        }
    };
    let id = args.last("--request-id");
    if let Some(id) = id {
        check_id(id)?;
    }
    let accepted = args
        .all("--accept-removed")
        .iter()
        .map(|path| (*path).to_owned())
        .collect::<Vec<_>>();
    let relocations = args
        .all("--relocate")
        .iter()
        .map(|pair| {
            let (old, new) = pair
                .split_once('=')
                .filter(|(old, new)| !old.is_empty() && !new.is_empty())
                .ok_or_else(|| format!("--relocate 형식은 OLD=NEW: {pair}"))?;
            Ok((old.to_owned(), new.to_owned()))
        })
        .collect::<Result<Vec<_>>>()?;
    let request = id
        .map(|id| {
            owner.ok_or("멱등 요청(--request-id)은 소유자(--as)와 함께만 쓴다")?;
            let payload_sha256 = args
                .last("--payload-sha")
                .ok_or("멱등 요청은 payload 해시(--payload-sha)가 필요하다")?;
            Ok::<_, String>(Request { id, payload_sha256 })
        })
        .transpose()?;
    shelf.reconcile_sources(ReconcileOptions {
        apply: args.apply,
        now,
        owner,
        accept_removed: &accepted,
        relocate: &relocations,
        request,
    })
}

fn read(shelf: &Shelf, reference: &str) -> Result<Value> {
    static REFERENCE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\A([^\r\n\u{2028}\u{2029}]+):([0-9]+)-([0-9]+)\z").unwrap());
    let captures = REFERENCE
        .captures(reference)
        .unwrap()
        .ok_or_else(|| format!("ref 형식 오류(경로:시작-끝): {reference}"))?;
    let start: f64 = captures[2].parse().unwrap();
    let end: f64 = captures[3].parse().unwrap();
    if start < 1.0 || end < start {
        return Err(format!("ref 범위 오류: {reference}"));
    }
    let source = shelf.read_source(&captures[1])?;
    let markdown = Markdown::new(&source.text);
    if end > markdown.lines.len() as f64 {
        let spelling = |n: f64| {
            if n.is_infinite() {
                "Infinity".into()
            } else {
                json(&Value::from(n))
            }
        };
        return Err(format!(
            "span 범위 오류: {}-{} (줄 수 {})",
            spelling(start),
            spelling(end),
            markdown.lines.len()
        ));
    }
    Ok(
        json!({"ref": reference, "text": markdown.lines[start as usize - 1..end as usize].join("\n")}),
    )
}

pub struct Output {
    pub stdout: String,
    pub stderr: String,
    pub code: u8,
}

/// Run the argv contract. The executable supplies the operation's UTC timestamp.
pub fn run(argv: &[String], cwd: &Path, now: &str) -> std::result::Result<Output, CliError> {
    let args = Args::parse(argv)?;
    let limit = args.limit()?;
    let command = need(args.positionals.first().copied(), "<명령>")?;
    let arg = args.positionals.get(1).copied();
    let root = root(cwd, args.last("--root"));
    if !args.local {
        if let crate::accessor::Accessor::Ssh(ssh) = crate::accessor::resolve(&root)? {
            return run_remote(&ssh, &root, command, arg, &args).map_err(Into::into);
        }
    }
    let mut stderr = String::new();
    let result = if command == "init" {
        init(&root, &args, now)?
    } else {
        let mode = if args.apply && matches!(command, "sync" | "remove") {
            LockMode::Exclusive
        } else {
            LockMode::Shared
        };
        let shelf = Shelf::open(root, mode)?;
        let mut result = match command {
            "sync" => sync(&shelf, &args, now)?,
            "query" => {
                let terms = args
                    .all("--terms")
                    .iter()
                    .map(|term| (*term).to_owned())
                    .collect::<Vec<_>>();
                shelf.query(&terms, limit)?
            }
            "read" => read(&shelf, need(arg, "<경로:시작-끝>")?)?,
            "tree" => {
                let source = shelf.read_source(need(arg, "<경로>")?)?;
                serde_json::to_value(Markdown::new(&source.text).tree())
                    .map_err(|e| e.to_string())?
            }
            "contract" => shelf.contract().clone(),
            "check" => shelf.check()?,
            "status" => shelf.status()?,
            "remove" => {
                serde_json::to_value(shelf.remove_owned(args.apply)?).map_err(|e| e.to_string())?
            }
            _ => return Err(format!("알 수 없는 명령: {command}\n{USAGE}").into()),
        };
        if let Some(recovery) = shelf.recovery() {
            let recovery = serde_json::to_value(recovery).map_err(|e| e.to_string())?;
            if let Some(object) = result.as_object_mut() {
                object.insert("journal_recovered".into(), recovery);
            } else {
                stderr = format!("wiki-desk: 저널 복구 {}\n", json(&recovery));
            }
        }
        result
    };
    let code = u8::from(command == "check" && result["ok"] != true);
    let stdout = format!("{}\n", render_json(&result, Some(0)));
    Ok(Output {
        stdout,
        stderr,
        code,
    })
}

fn run_remote(
    ssh: &crate::accessor::Ssh,
    root: &Path,
    command: &str,
    operand: Option<&str>,
    args: &Args<'_>,
) -> Result<Output> {
    use crate::remote::{forward, intake, EXIT_NOT_INGESTED};
    match command {
        "sync" => {
            if !args.apply {
                return Err("서브 체크아웃의 sync 는 입고(--apply)만 한다 — 계획은 메인에서 본다".into());
            }
            let id = args.last("--request-id");
            if let Some(id) = id {
                check_id(id)?;
            }
            let extra = args.all("--accept-removed").iter()
                .flat_map(|path| ["--accept-removed".into(), (*path).into()]).collect::<Vec<_>>();
            let result = intake(ssh, root, &extra, id)?;
            let code = if result["ingest_status"] == "not-yet-ingested" { EXIT_NOT_INGESTED } else { 0 };
            Ok(Output { stdout: format!("{}\n", render_json(&result, Some(0))), stderr: String::new(), code })
        }
        "query" | "read" | "tree" | "check" | "status" | "contract" => {
            let mut argv = vec![command.into()];
            argv.extend(operand.map(str::to_owned));
            argv.extend(args.all("--terms").iter().flat_map(|term| ["--terms".into(), (*term).into()]));
            if let Some(limit) = args.last("--limit") {
                argv.extend(["--limit".into(), limit.into()]);
            }
            forward(ssh, &argv)
        }
        _ => Err(format!("서고가 원격(ssh)인 체크아웃에서는 {command} 을 실행하지 않는다 — 서고 관리는 메인에서 한다")),
    }
}
