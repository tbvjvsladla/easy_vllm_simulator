use super::{
    call, capture, remote_reason, ssh_args, tail, Reply, Run, TempDir, RSYNC_MAX_BUFFER,
    SSH_FAILURE,
};
use crate::accessor::Ssh;
use crate::contract::{is_below, SCRATCH_PARTS};
use crate::shelf::{digest, payload_sha, Result, INTAKE_MANIFEST};
use crate::{json, parse_json, trim, Object};
use agent_runtime_support::serde_json::{json, Value};
use std::fs;
use std::io::Read;
use std::path::Path;

const DEFAULT_ROOTS: &[&str] = &["docs/plan", "docs/devlog", "docs/testlog", "docs/simlog"];
const RETRIES: usize = 3;

fn walk(root: &Path, rel: &str, suffixes: &[String], paths: &mut Vec<String>) -> Result<()> {
    let abs = root.join(rel);
    if !abs.exists() {
        return Ok(());
    }
    let mut files = fs::read_dir(&abs)
        .and_then(|files| files.collect::<std::io::Result<Vec<_>>>())
        .map_err(|e| crate::cli::file_error(e, &abs.to_string_lossy()))?;
    files.sort_by_key(|entry| entry.file_name());
    for entry in files {
        let name = entry.file_name();
        let child = format!("{rel}/{}", name.to_string_lossy());
        let kind = entry.file_type().map_err(|e| e.to_string())?;
        if kind.is_dir() {
            walk(root, &child, suffixes, paths)?;
        } else if kind.is_file()
            && Path::new(&name).extension().is_some_and(|ext| {
                suffixes.contains(&format!(".{}", ext.to_string_lossy().to_lowercase()))
            })
        {
            paths.push(child);
        }
    }
    Ok(())
}

fn deferred(stage: &str, status: u8, reply: &Reply) -> Value {
    json!({"ingest_status": "not-yet-ingested", "stage": stage, "status": status, "stderr": tail(&reply.stderr)})
}

fn rsync(
    ssh: &Ssh,
    cwd: &Path,
    paths: impl IntoIterator<Item = String>,
    destination: &str,
    stage: &str,
    run: &mut Run<'_>,
) -> Result<Option<Value>> {
    let mut shell = ssh_args(ssh);
    shell.pop();
    shell.insert(0, "ssh".into());
    let mut args = vec!["-a".into()];
    args.extend(paths);
    args.extend([
        "-e".into(),
        shell.join(" "),
        format!("{}@{}:{destination}", ssh.user, ssh.host),
    ]);
    let reply = run("rsync", &args, Some(cwd), RSYNC_MAX_BUFFER)
        .map_err(|e| format!("rsync 실행 실패: {e}"))?;
    match reply.status {
        Some(code @ (SSH_FAILURE | 12 | 10)) => Ok(Some(deferred(stage, code, &reply))),
        Some(0) => Ok(None),
        other => Err(format!(
            "rsync 반입 실패(exit {}): {}",
            other.map_or_else(|| "null".into(), |code| code.to_string()),
            trim(&reply.stderr)
        )),
    }
}

fn strings<'a>(
    contract: &'a Value,
    key: &str,
    default: Option<&[&'a str]>,
) -> Result<Vec<&'a str>> {
    let value = &contract[key];
    if value.is_null() {
        if let Some(default) = default {
            return Ok(default.to_vec());
        }
    }
    value
        .as_array()
        .and_then(|items| items.iter().map(Value::as_str).collect())
        .ok_or_else(|| format!("원격 계약 {key} 문자열 배열 필요"))
}

fn request_id() -> Result<String> {
    let mut bytes = [0u8; 16];
    fs::File::open("/dev/urandom")
        .and_then(|mut file| file.read_exact(&mut bytes))
        .map_err(|e| e.to_string())?;
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    Ok(bytes.into_iter().map(|b| format!("{b:02x}")).collect())
}

pub(crate) fn intake(ssh: &Ssh, root: &Path, extra: &[String], id: Option<&str>) -> Result<Value> {
    intake_with(ssh, root, extra, id, &mut capture)
}

pub(super) fn intake_with(
    ssh: &Ssh,
    root: &Path,
    extra: &[String],
    id: Option<&str>,
    run: &mut Run<'_>,
) -> Result<Value> {
    let reply = call(ssh, &["contract".into()], run)?;
    match reply.ssh_status() {
        SSH_FAILURE => return Ok(deferred("contract", SSH_FAILURE, &reply)),
        0 => {}
        code => {
            return Err(format!(
                "원격 계약 조회 실패(exit {code}): {}",
                remote_reason(&reply.stderr)
            ))
        }
    }
    let contract = parse_json(&reply.stdout)?;
    let roots: Vec<_> = strings(&contract, "node_intake_roots", Some(DEFAULT_ROOTS))?
        .into_iter()
        .filter(|dir| root.join(dir).exists())
        .collect();
    let suffixes: Vec<_> = strings(&contract, "source_suffixes", None)?
        .into_iter()
        .map(str::to_lowercase)
        .collect();
    let skip = strings(&contract, "node_intake_excluded", Some(&[]))?;
    let mut files = Vec::new();
    for dir in &roots {
        walk(root, dir, &suffixes, &mut files)?;
    }
    files.retain(|rel| {
        !skip.iter().any(|p| is_below(rel, p))
            && !rel.rsplit_once('/').is_some_and(|(dirs, _)| {
                dirs.split('/').any(|dir| {
                    SCRATCH_PARTS
                        .iter()
                        .any(|part| dir.eq_ignore_ascii_case(part))
                })
            })
    });
    let entries = files
        .iter()
        .map(|path| {
            let abs = root.join(path);
            let bytes =
                fs::read(&abs).map_err(|e| crate::cli::file_error(e, &abs.to_string_lossy()))?;
            Ok((path.clone(), digest(&bytes)))
        })
        .collect::<Result<Vec<_>>>()?;
    let sha = payload_sha(entries.clone());
    if !roots.is_empty() {
        let mut args = vec!["--relative".into(), "--prune-empty-dirs".into()];
        args.extend(skip.iter().map(|p| format!("--exclude=/{p}")));
        args.extend(SCRATCH_PARTS.iter().map(|p| format!("--exclude={p}/")));
        args.push("--include=*/".into());
        args.extend(suffixes.iter().flat_map(|s| {
            [
                format!("--include=*{s}"),
                format!("--include=*{}", s.to_uppercase()),
            ]
        }));
        args.push("--exclude=*".into());
        args.extend(roots.into_iter().map(str::to_owned));
        if let Some(deferred) = rsync(ssh, root, args, ".", "rsync", run)? {
            return Ok(deferred);
        }
    }
    {
        let tmp = TempDir::intake().map_err(|e| e.to_string())?;
        let manifest = tmp.0.join(INTAKE_MANIFEST);
        fs::write(
            &manifest,
            format!("{}\n", json(&json!({"entries": entries}))),
        )
        .map_err(|e| crate::cli::file_error(e, &manifest.to_string_lossy()))?;
        if let Some(deferred) = rsync(
            ssh,
            &tmp.0,
            [INTAKE_MANIFEST.into()],
            INTAKE_MANIFEST,
            "rsync-manifest",
            run,
        )? {
            return Ok(deferred);
        }
    }
    let id = id.map_or_else(request_id, |id| Ok(id.to_owned()))?;
    let mut argv = vec![
        "sync".into(),
        "--apply".into(),
        "--request-id".into(),
        id.clone(),
        "--payload-sha".into(),
        sha.clone(),
    ];
    argv.extend_from_slice(extra);
    for attempt in 1..=RETRIES {
        let reply = call(ssh, &argv, run)?;
        match reply.ssh_status() {
            SSH_FAILURE if attempt == RETRIES => return Ok(deferred("sync", SSH_FAILURE, &reply)),
            SSH_FAILURE => {}
            0 => {
                let mut report = spread(parse_json(&reply.stdout)?);
                report.insert("ingest_status".into(), "ingested".into());
                report.insert("request_id".into(), id.into());
                report.insert("payload_sha256".into(), sha.into());
                report.insert("files".into(), files.len().into());
                return Ok(report.into());
            }
            code => {
                return Err(format!(
                    "원격 sync 실패(exit {code}): {}",
                    remote_reason(&reply.stderr)
                ))
            }
        }
    }
    unreachable!("request has at least one attempt")
}

fn spread(value: Value) -> Object {
    match value {
        Value::Object(object) => object,
        Value::Array(items) => items
            .into_iter()
            .enumerate()
            .map(|(i, v)| (i.to_string(), v))
            .collect(),
        Value::String(text) => text
            .chars()
            .enumerate()
            .map(|(i, c)| (i.to_string(), c.to_string().into()))
            .collect(),
        _ => Object::new(),
    }
}
