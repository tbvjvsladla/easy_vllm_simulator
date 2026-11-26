//! `regen_build_patches_src.py` — every subcommand of the original plus the four that replace the inline Python of `sync_to_sub.sh`.
//!
//! `verify` checks a `build_patches_src` payload against `PROVENANCE.json` (the files-map kind: per-file sha256, missing / mismatch / extra;
//! the `script-modules` kind: the exact authored inventory). `bundle` writes the deterministic `tar.gz` of a verified payload and prints its
//! sha256. `unbundle`, `derive` and `snapshot-resolutions` live in `regen_derive`; `modules-kind`, `modules-files`, `snapshot-modules` and
//! `snapshot-post` (new — the former heredoc Python of `sync_to_sub.sh`) live in `regen_sync`.
//!
//! The bundle is deterministic by construction (sorted members, mtime 0, uid/gid 0, two normalised modes, gzip mtime 0). It is not byte-identical
//! to the original's (another DEFLATE encoder); the caller only needs the same payload to give the same bytes, and the receiving side unpacks and
//! re-verifies against `PROVENANCE.json`.

use crate::shell_json::{Field, ShellJson};
use agent_runtime_support::pyjson::LoadError;
use agent_runtime_support::pyvalue::PyValue;
use agent_runtime_support::serde_json::Value;
use ring::digest::{digest, SHA256};
use std::collections::BTreeSet;
use std::io::Write;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

pub(crate) const TAG: &str = "[regen-src]";

pub(crate) struct Fail(pub(crate) String);

pub(crate) fn log(msg: &str) {
    println!("{TAG} {msg}");
}

pub(crate) fn fail<T>(msg: impl Into<String>) -> Result<T, Fail> {
    Err(Fail(msg.into()))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub(crate) fn sha256_bytes(data: &[u8]) -> String {
    hex(digest(&SHA256, data).as_ref())
}

pub(crate) struct Opts {
    pub(crate) root: String,
    pub(crate) provenance: Option<String>,
    pub(crate) files_root: Option<String>,
    pub(crate) quiet: bool,
    pub(crate) out: Option<String>,
    pub(crate) repo: Option<String>,
    pub(crate) bundle: Option<String>,
    pub(crate) expect_sha256: Option<String>,
    pub(crate) work: Option<String>,
    pub(crate) keep: bool,
    pub(crate) manifest: Option<String>,
    pub(crate) canonical: Option<String>,
    pub(crate) snapshot: Option<String>,
    pub(crate) topology: Option<String>,
    pub(crate) kind: Option<String>,
}

fn usage_error(msg: &str) -> i32 {
    eprintln!("usage: regen_build_patches_src.sh [-h] [--repo REPO] {{verify,bundle,unbundle,derive,snapshot-resolutions,modules-kind,modules-files,snapshot-modules,snapshot-post}} ...");
    eprintln!("regen_build_patches_src.sh: error: {msg}");
    2
}

pub(crate) fn provenance_text(field: Field<'_>) -> String {
    match field {
        Field::Historical(value) => value.display_text().to_utf8().unwrap_or_default(),
        Field::Native(_) => field.display(),
    }
}

pub(crate) enum PayloadKind<'a> {
    FilesMap,
    ScriptModules,
    Unknown(Field<'a>),
}

pub(crate) fn module_entries(man: Field<'_>) -> Option<Field<'_>> {
    man.get("source_payload")?.get("modules_sha256")
}

pub(crate) fn payload_kind(man: Field<'_>) -> PayloadKind<'_> {
    match man
        .get("source_payload")
        .and_then(|payload| payload.get("kind"))
    {
        None => PayloadKind::FilesMap,
        Some(kind) if kind.is_null() => PayloadKind::FilesMap,
        Some(kind) => match kind.string().as_deref() {
            Some("files-map") => PayloadKind::FilesMap,
            Some("script-modules") => PayloadKind::ScriptModules,
            _ => PayloadKind::Unknown(kind),
        },
    }
}

enum Payload {
    FilesMap(Vec<(String, String)>),
    ScriptModules(Vec<(String, String)>),
}

pub(crate) struct Provenance {
    value: ShellJson,
    payload: Payload,
}

impl Provenance {
    pub(crate) fn record(&self) -> Field<'_> {
        self.value.root()
    }

    pub(crate) fn files(&self) -> Option<&[(String, String)]> {
        match &self.payload {
            Payload::FilesMap(files) => Some(files),
            Payload::ScriptModules(_) => None,
        }
    }
}

pub(crate) fn parse_provenance(bytes: &[u8], path: &str) -> Result<ShellJson, Fail> {
    ShellJson::file(bytes).map_err(|error| match error {
        LoadError::Encoding(_) => Fail(format!("{path}: {error:?}")),
        _ => Fail(format!("{path}: {error}")),
    })
}

pub(crate) fn load_provenance(
    root: &str,
    override_path: &Option<String>,
) -> Result<(Provenance, String), Fail> {
    let path = override_path.clone().unwrap_or_else(|| format!("{root}/PROVENANCE.json"));
    if !Path::new(&path).is_file() {
        return fail(format!("PROVENANCE.json 부재: {path} — 이식 변종이 아니면 이 도구를 부르지 않는다"));
    }
    let bytes = std::fs::read(&path).map_err(|e| Fail(format!("{path}: {e}")))?;
    let value = parse_provenance(&bytes, &path)?;
    let man = value.root();
    let Some(source) = man.member("source") else {
        return fail("PROVENANCE.json must be a JSON object");
    };
    let payload = match payload_kind(man) {
        PayloadKind::ScriptModules => {
            if source.is_none() || man.get("files").is_some() {
                return fail("script-modules requires source and forbids a files-map (including empty files)");
            }
            Payload::ScriptModules(script_module_inventory(man)?)
        }
        PayloadKind::FilesMap => Payload::FilesMap(files_map(man, &path)?),
        PayloadKind::Unknown(kind) => {
            let repr = match kind {
                Field::Native(value) => PyValue::from(value).repr(),
                Field::Historical(value) => value.repr(),
            };
            return fail(format!("unknown source_payload.kind: {repr}"));
        }
    };
    Ok((Provenance { value, payload }, path))
}

fn files_map(man: Field<'_>, path: &str) -> Result<Vec<(String, String)>, Fail> {
    for key in ["source", "files"] {
        if man.get(key).is_none() {
            return fail(format!("PROVENANCE.json 스키마 위반: '{key}' 부재 ({path})"));
        }
    }
    let files = man.get("files");
    let nfiles = files.and_then(Field::object_len).unwrap_or_default();
    let declared = man.get("counts").and_then(|counts| counts.get("files"));
    if let Some(declared) = declared.filter(|field| !field.is_null() && !field.equals_count(nfiles))
    {
        return fail(format!(
            "PROVENANCE.json 자기모순: counts.files={} 인데 files 항목은 {nfiles}개",
            provenance_text(declared)
        ));
    }
    let mut files: Vec<_> = files
        .and_then(Field::object)
        .into_iter()
        .flatten()
        .map(|(path, checksum)| {
            (
                path.into_owned(),
                checksum.string().unwrap_or_default().into_owned(),
            )
        })
        .collect();
    files.sort();
    Ok(files)
}

fn is_sh_module(name: &str) -> bool {
    let b = name.as_bytes();
    b.len() > 6
        && b[0].is_ascii_digit()
        && b[1].is_ascii_digit()
        && b[2] == b'-'
        && name.ends_with(".sh")
        && name[3..name.len() - 3].chars().all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c))
}

fn is_helper(name: &str) -> bool {
    let Some(stem) = name.strip_suffix(".py") else { return false };
    let mut chars = stem.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_alphabetic() || c == '_') && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

pub(crate) fn script_module_inventory(man: Field<'_>) -> Result<Vec<(String, String)>, Fail> {
    let Some(modules) = module_entries(man)
        .filter(|field| field.object_len().unwrap_or_default() != 0)
        .and_then(Field::object)
    else {
        return fail("script-modules needs a nonempty modules_sha256 inventory");
    };
    let mut helpers: Vec<String> = Vec::new();
    let helper_error =
        || Fail("script-modules helpers must be explicit top-level Python basenames".to_string());
    if let Some(field) = man.get("source_payload").and_then(|p| p.get("helpers")) {
        for item in field.array().ok_or_else(helper_error)? {
            let name = item
                .string()
                .filter(|name| is_helper(name))
                .ok_or_else(helper_error)?;
            helpers.push(name.into_owned());
        }
    }
    if helpers.iter().collect::<BTreeSet<_>>().len() != helpers.len() {
        return Err(helper_error());
    }
    let mut out = Vec::new();
    for (name, digest) in modules {
        let name = name.into_owned();
        let digest = digest.string().filter(|text| {
            text.len() == 64 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        });
        let Some(digest) = digest.filter(|_| is_sh_module(&name) || helpers.contains(&name)) else {
            return fail(format!("invalid script module inventory item: '{name}'"));
        };
        out.push((name, digest.into_owned()));
    }
    let names: BTreeSet<&String> = out.iter().map(|(n, _)| n).collect();
    if helpers.iter().any(|h| !names.contains(h)) || !out.iter().any(|(n, _)| n.ends_with(".sh")) {
        return fail("script-modules must contain scripts and every explicit helper");
    }
    out.sort();
    Ok(out)
}

// The original authority comparison observes object member order and JSON value types.
fn same_ordered_json(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len()
                && a.iter()
                    .zip(b)
                    .all(|((ak, av), (bk, bv))| ak == bk && same_ordered_json(av, bv))
        }
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(av, bv)| same_ordered_json(av, bv))
        }
        _ => a == b,
    }
}

fn same_provenance(a: Field<'_>, b: Field<'_>) -> bool {
    match (a, b) {
        (Field::Native(a), Field::Native(b)) => same_ordered_json(a, b),
        (Field::Historical(a), Field::Historical(b)) => a == b,
        (Field::Historical(a), Field::Native(b)) | (Field::Native(b), Field::Historical(a)) => {
            a == &PyValue::from(b)
        }
    }
}

pub(crate) fn verify_script_modules(
    root: &str,
    authority: Field<'_>,
    modules: &[(String, String)],
    quiet: bool,
) -> Result<(), Fail> {
    let mut actual: BTreeSet<String> = BTreeSet::new();
    let rd = std::fs::read_dir(root).map_err(|e| Fail(format!("{root}: {e}")))?;
    for entry in rd {
        let entry = entry.map_err(|e| Fail(e.to_string()))?;
        actual.insert(entry.file_name().to_string_lossy().into_owned());
    }
    let names: BTreeSet<String> = modules.iter().map(|(n, _)| n.clone()).collect();
    let mut allowed = names.clone();
    allowed.extend(["PROVENANCE.json".to_string(), ".gitkeep".to_string()]);
    let mut required = names.clone();
    required.insert("PROVENANCE.json".to_string());
    let missing: Vec<&String> = required.difference(&actual).collect();
    let extra: Vec<&String> = actual.difference(&allowed).collect();
    if !missing.is_empty() || !extra.is_empty() {
        let fmt = |v: &[&String]| format!("[{}]", v.iter().map(|s| format!("'{s}'")).collect::<Vec<_>>().join(", "));
        return fail(format!("script-modules exact inventory mismatch: missing={} extra={}", fmt(&missing), fmt(&extra)));
    }
    for name in &actual {
        let path = Path::new(root).join(name);
        let meta = std::fs::symlink_metadata(&path).map_err(|e| Fail(format!("{name}: {e}")))?;
        if !meta.file_type().is_file() || meta.nlink() != 1 {
            return fail(format!("script-modules refuses nonregular/symlink/hardlink: {name}"));
        }
        let data = std::fs::read(&path).map_err(|e| Fail(format!("{name}: {e}")))?;
        if let Some((_, want)) = modules.iter().find(|(n, _)| n == name) {
            if &sha256_bytes(&data) != want {
                return fail(format!("script-modules sha256 mismatch: {name}"));
            }
        }
        if name == "PROVENANCE.json" {
            let same =
                ShellJson::file(&data).is_ok_and(|value| same_provenance(value.root(), authority));
            if !same {
                return fail("script-modules provenance differs from selected authority");
            }
        }
        if name == ".gitkeep" && !data.is_empty() {
            return fail("tracked .gitkeep scaffold must be empty, not payload");
        }
    }
    if !quiet {
        log(&format!("script-modules verified: {} authored modules; files-map derive/bundle not applicable", modules.len()));
    }
    Ok(())
}

pub(crate) fn walk(base: &Path, dir: &Path, out: &mut Vec<String>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for entry in rd.flatten() {
        let path = entry.path();
        if std::fs::metadata(&path).map(|m| m.is_dir()).unwrap_or(false) {
            walk(base, &path, out);
        } else if let Ok(rel) = path.strip_prefix(base) {
            out.push(rel.to_string_lossy().into_owned());
        }
    }
}

pub(crate) fn verify(files_root: &str, files: &[(String, String)], quiet: bool) -> i32 {
    if !Path::new(files_root).is_dir() {
        eprintln!("{TAG} FAIL: payload 디렉터리 부재: {files_root}");
        return 1;
    }
    let (mut missing, mut mismatch, mut extra) = (Vec::new(), Vec::new(), Vec::new());
    for (rel, want) in files {
        let path = Path::new(files_root).join(rel);
        let is_link = std::fs::symlink_metadata(&path).map(|m| m.file_type().is_symlink()).unwrap_or(false);
        if !path.is_file() || is_link {
            missing.push(rel.clone());
            continue;
        }
        let got = std::fs::read(&path).ok().map(|d| sha256_bytes(&d));
        if got.as_deref() != Some(want.as_str()) {
            mismatch.push(rel.clone());
        }
    }
    let declared: BTreeSet<&String> = files.iter().map(|(r, _)| r).collect();
    let mut found = Vec::new();
    walk(Path::new(files_root), Path::new(files_root), &mut found);
    for rel in found {
        if !declared.contains(&rel) {
            extra.push(rel);
        }
    }
    let ok = missing.is_empty() && mismatch.is_empty() && extra.is_empty();
    let line = format!(
        "무결성 {} — declared={} missing={} mismatch={} extra={}",
        if ok { "OK" } else { "FAIL" },
        files.len(),
        missing.len(),
        mismatch.len(),
        extra.len()
    );
    if ok {
        if !quiet {
            log(&line);
        }
        return 0;
    }
    eprintln!("{TAG} {line}");
    for (label, items) in [("MISSING", &missing), ("MISMATCH", &mismatch), ("EXTRA", &extra)] {
        for rel in items.iter().take(40) {
            eprintln!("{TAG}   {label} {rel}");
        }
        if items.len() > 40 {
            eprintln!("{TAG}   {label} … 외 {}건", items.len() - 40);
        }
    }
    1
}

// ── bundle: ustar (+ PAX `path` record for long names) inside a gzip member with mtime 0 ──

fn octal(field: &mut [u8], value: u64) {
    let text = format!("{:0width$o}\0", value, width = field.len() - 1);
    field.copy_from_slice(text.as_bytes());
}

fn header(name: &str, size: u64, mode: u32, typeflag: u8) -> [u8; 512] {
    let mut h = [0u8; 512];
    let nb = name.as_bytes();
    let n = nb.len().min(100);
    h[..n].copy_from_slice(&nb[..n]);
    octal(&mut h[100..108], mode as u64);
    octal(&mut h[108..116], 0);
    octal(&mut h[116..124], 0);
    octal(&mut h[124..136], size);
    octal(&mut h[136..148], 0);
    h[148..156].copy_from_slice(b"        ");
    h[156] = typeflag;
    h[257..263].copy_from_slice(b"ustar\0");
    h[263..265].copy_from_slice(b"00");
    let sum: u32 = h.iter().map(|b| *b as u32).sum();
    h[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
    h
}

fn pax_record(key: &str, value: &str) -> Vec<u8> {
    let body_len = key.len() + value.len() + 3; // ' ' '=' '\n'
    let mut total = body_len + body_len.to_string().len();
    if total.to_string().len() != body_len.to_string().len() {
        total = body_len + total.to_string().len();
    }
    format!("{total} {key}={value}\n").into_bytes()
}

fn pad(out: &mut Vec<u8>) {
    while out.len() % 512 != 0 {
        out.push(0);
    }
}

fn build_tar(files_root: &str, files: &[(String, String)]) -> Result<Vec<u8>, Fail> {
    let mut out = Vec::new();
    for (rel, _) in files {
        let path = Path::new(files_root).join(rel);
        let data = std::fs::read(&path).map_err(|e| Fail(format!("{}: {e}", path.display())))?;
        let mode = std::fs::metadata(&path).map_err(|e| Fail(e.to_string()))?.permissions().mode();
        let mode = if mode & 0o100 != 0 { 0o755 } else { 0o644 };
        let name = format!("files/{rel}");
        if name.len() > 100 || !name.is_ascii() {
            let rec = pax_record("path", &name);
            out.extend_from_slice(&header("PaxHeader", rec.len() as u64, 0o644, b'x'));
            out.extend_from_slice(&rec);
            pad(&mut out);
        }
        out.extend_from_slice(&header(&name, data.len() as u64, mode, b'0'));
        out.extend_from_slice(&data);
        pad(&mut out);
    }
    out.extend_from_slice(&[0u8; 1024]);
    Ok(out)
}

fn gzip(data: &[u8]) -> Vec<u8> {
    let mut out = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 2, 255];
    out.extend_from_slice(&miniz_oxide::deflate::compress_to_vec(data, 9));
    out.extend_from_slice(&crc32fast::hash(data).to_le_bytes());
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out
}

const SUBCOMMANDS: [&str; 9] =
    ["verify", "bundle", "unbundle", "derive", "snapshot-resolutions", "modules-kind", "modules-files", "snapshot-modules", "snapshot-post"];

fn parse(args: &[String]) -> Result<(String, Opts), i32> {
    let mut it = args.iter();
    let mut cmd: Option<String> = None;
    let mut o = Opts {
        root: String::new(),
        provenance: None,
        files_root: None,
        quiet: false,
        out: None,
        repo: None,
        bundle: None,
        expect_sha256: None,
        work: None,
        keep: false,
        manifest: None,
        canonical: None,
        snapshot: None,
        topology: None,
        kind: None,
    };
    let mut have_root = false;
    while let Some(arg) = it.next() {
        let (key, inline) = match arg.split_once('=') {
            Some((k, v)) if k.starts_with("--") => (k.to_string(), Some(v.to_string())),
            _ => (arg.clone(), None),
        };
        let mut value = || -> Result<String, i32> {
            inline.clone().or_else(|| it.next().cloned()).ok_or_else(|| usage_error(&format!("argument {key}: expected one argument")))
        };
        match key.as_str() {
            "--repo" => o.repo = Some(value()?),
            "--root" => {
                o.root = value()?;
                have_root = true;
            }
            "--provenance" => o.provenance = Some(value()?),
            "--files-root" => o.files_root = Some(value()?),
            "--out" => o.out = Some(value()?),
            "--bundle" => o.bundle = Some(value()?),
            "--expect-sha256" => o.expect_sha256 = Some(value()?),
            "--work" => o.work = Some(value()?),
            "--manifest" => o.manifest = Some(value()?),
            "--canonical" => o.canonical = Some(value()?),
            "--snapshot" => o.snapshot = Some(value()?),
            "--topology" => o.topology = Some(value()?),
            "--kind" => o.kind = Some(value()?),
            "--quiet" => o.quiet = true,
            "--keep" => o.keep = true,
            k if cmd.is_none() && SUBCOMMANDS.contains(&k) => cmd = Some(k.to_string()),
            other => return Err(usage_error(&format!("unrecognized arguments: {other}"))),
        }
    }
    let Some(cmd) = cmd else { return Err(usage_error("the following arguments are required: cmd")) };
    let required: &[(&str, bool)] = match cmd.as_str() {
        "verify" => &[("--root", have_root)],
        "bundle" => &[("--root", have_root), ("--out", o.out.is_some())],
        "unbundle" => &[("--root", have_root), ("--bundle", o.bundle.is_some())],
        "derive" | "snapshot-resolutions" => &[("--root", have_root), ("--work", o.work.is_some())],
        "modules-kind" | "modules-files" => &[("--manifest", o.manifest.is_some())],
        _ => &[("--canonical", o.canonical.is_some()), ("--snapshot", o.snapshot.is_some()), ("--topology", o.topology.is_some())],
    };
    for (name, present) in required {
        if !present {
            return Err(usage_error(&format!("the following arguments are required: {name}")));
        }
    }
    Ok((cmd, o))
}

fn execute(cmd: &str, o: &Opts) -> Result<i32, Fail> {
    match cmd {
        "modules-kind" | "modules-files" | "snapshot-modules" | "snapshot-post" => return crate::regen_sync::run(cmd, o),
        _ => {}
    }
    let (prov, path) = load_provenance(&o.root, &o.provenance)?;
    if matches!(cmd, "unbundle" | "derive" | "snapshot-resolutions") {
        return crate::regen_derive::run_cmd(cmd, o, &prov, &path);
    }
    if let Payload::ScriptModules(modules) = &prov.payload {
        if cmd == "bundle" {
            return fail("bundle is not applicable to script-modules: authored modules are verified and delivered directly; no files/ derivation or bundle");
        }
        if o.files_root.is_some() {
            return fail("script-modules verify does not accept --files-root");
        }
        log(&format!("authority={path}"));
        return verify_script_modules(&o.root, prov.record(), modules, o.quiet).map(|()| 0);
    }
    let files_root = o.files_root.clone().unwrap_or_else(|| format!("{}/files", o.root));
    let files = prov.files().expect("files-map payload");
    if cmd == "verify" {
        log(&format!("authority={path}"));
        return Ok(verify(&files_root, files, o.quiet));
    }
    if verify(&files_root, files, true) != 0 {
        return fail("payload 무결성 실패 — 번들을 만들지 않는다(검증되지 않은 바이트는 배달하지 않는다)");
    }
    let out = o.out.clone().expect("checked");
    let out_abs = std::path::absolute(&out).map_err(|e| Fail(e.to_string()))?;
    if let Some(dir) = out_abs.parent() {
        std::fs::create_dir_all(dir).map_err(|e| Fail(format!("{}: {e}", dir.display())))?;
    }
    let bytes = gzip(&build_tar(&files_root, files)?);
    let tmp = PathBuf::from(format!("{out}.partial"));
    std::fs::File::create(&tmp).and_then(|mut f| f.write_all(&bytes)).map_err(|e| Fail(format!("{}: {e}", tmp.display())))?;
    std::fs::rename(&tmp, &out).map_err(|e| Fail(format!("{out}: {e}")))?;
    let sha = sha256_bytes(&bytes);
    log(&format!("번들 발행 {out} files={} bytes={} sha256={sha}", files.len(), bytes.len()));
    log(&format!("authority={path}"));
    println!("{sha}");
    Ok(0)
}

pub fn run(args: &[String]) -> i32 {
    if args.first().is_some_and(|a| a == "-h" || a == "--help") {
        // the original's top-level argparse page, captured from it (golden text)
        print!("{}", include_str!("help/regen_build_patches_src.txt"));
        let _ = std::io::stdout().flush();
        return 0;
    }
    let (cmd, opts) = match parse(args) {
        Ok(parsed) => parsed,
        Err(status) => return status,
    };
    let status = match execute(&cmd, &opts) {
        Ok(status) => status,
        Err(Fail(msg)) => {
            eprintln!("{TAG} FAIL: {msg}");
            1
        }
    };
    let _ = std::io::stdout().flush();
    status
}
