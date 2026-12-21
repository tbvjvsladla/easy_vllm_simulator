//! `native_wheelhouse.py verify`: a clean venv, `pip install --no-index`, `pip check`, the installed-set comparison, `ldd` over the vLLM
//! extension modules and the torch/vllm import probe, as one JSON verdict. The commands it runs (`python3.12 -m venv`, the venv's own pip and
//! interpreter, `ldd`) are the thing under test; this program itself runs no Python of its own.

use crate::wheelhouse_build::{
    is_utc, load_accept_file, parse_accept_document, STAGED_CUDA_DIR, STAGED_CUDA_ENV, TOOL,
};
use crate::wheelhouse_source::canon;
use crate::wheelhouse_util::*;
use std::collections::BTreeSet;
use std::io::{Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const IMPORT_PROBE: &str = r#"
import json, sys
import torch, vllm
ok = bool(torch.cuda.is_available())
print(json.dumps({"torch": torch.__version__, "torch_cuda": torch.version.cuda, "vllm": getattr(vllm, "__version__", None),
                  "torch_file": torch.__file__, "vllm_file": vllm.__file__, "cuda_available": ok,
                  "device_count": torch.cuda.device_count() if ok else 0}))
sys.exit(0 if ok else 7)
"#;
const GATE_RESOLVER: &str = "resolver(pip install --no-index 리졸버 · pip check 0)";
const GATE_PARITY: &str = "image-parity(accept-file: --no-deps 정확 핀 · 설치 집합 == closure 핀 · pip check ⊆ image_inherent_conflicts)";
pub(super) const STAGE_MANIFEST_MAX: usize = 4 * 1024 * 1024;
const FIXED_PATH: &str = "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin";
const HOST_PATH: &str = "/usr/bin:/bin";
const HOST_PYTHON: &str = "/usr/bin/python3.12";
const HOST_LDD: &str = "/usr/bin/ldd";

type Env = Vec<(String, String)>;

fn set_env(e: &mut Env, k: &str, v: String) {
    match e.iter_mut().find(|(a, _)| a == k) {
        Some(slot) => slot.1 = v,
        None => e.push((k.to_string(), v)),
    }
}
fn env_get<'a>(e: &'a Env, k: &str) -> &'a str {
    e.iter().find(|(a, _)| a == k).map(|(_, v)| v.as_str()).unwrap_or("")
}

/// `_clean_env(extra)`.
fn clean_env(extra: &Env) -> Env {
    let mut keep: Env = Vec::new();
    for k in ["HOME", "USER", "LANG", "LC_ALL", "TERM"] {
        if let Ok(v) = std::env::var(k) {
            keep.push((k.to_string(), v));
        }
    }
    set_env(&mut keep, "PATH", FIXED_PATH.to_string());
    for (k, v) in [("PIP_NO_INDEX", "1"), ("PIP_CONFIG_FILE", "/dev/null"), ("PIP_DISABLE_PIP_VERSION_CHECK", "1"), ("PIP_NO_INPUT", "1"), ("PYTHONNOUSERSITE", "1")] {
        set_env(&mut keep, k, v.to_string());
    }
    for (k, v) in extra {
        set_env(&mut keep, k, v.clone());
    }
    keep
}

fn tail(s: &str, n: usize) -> String {
    let c: Vec<char> = s.chars().collect();
    if c.len() > n {
        c[c.len() - n..].iter().collect()
    } else {
        s.to_string()
    }
}

struct Out {
    rc: i64,
    stdout: String,
    stderr: String,
}

fn run(argv: &[String], env: &Env, cwd: Option<&Path>, timeout: Option<Duration>) -> Result<Out, Err> {
    let mut cmd = Command::new(&argv[0]);
    cmd.args(&argv[1..]).env_clear().envs(env.iter().map(|(k, v)| (k, v))).stdin(Stdio::inherit()).stdout(Stdio::piped()).stderr(Stdio::piped());
    if let Some(c) = cwd {
        cmd.current_dir(c);
    }
    let mut child = cmd.spawn().map_err(|e| Err::Crash(format!("{}: {e}: {:?}", if e.kind() == std::io::ErrorKind::NotFound { "FileNotFoundError" } else { "OSError" }, argv[0])))?;
    let mut so = child.stdout.take().unwrap();
    let mut se = child.stderr.take().unwrap();
    let ho = std::thread::spawn(move || {
        let mut b = Vec::new();
        let _ = so.read_to_end(&mut b);
        b
    });
    let he = std::thread::spawn(move || {
        let mut b = Vec::new();
        let _ = se.read_to_end(&mut b);
        b
    });
    let start = Instant::now();
    let status = loop {
        match child.try_wait()? {
            Some(s) => break s,
            None => {
                if timeout.map_or(false, |t| start.elapsed() > t) {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(Err::Crash(format!("subprocess.TimeoutExpired: Command '{}' timed out after {} seconds", argv[0], timeout.unwrap().as_secs())));
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    };
    let rc = match status.code() {
        Some(c) => c as i64,
        None => -(status.signal().unwrap_or(0) as i64),
    };
    let stdout = String::from_utf8_lossy(&ho.join().unwrap_or_default()).into_owned();
    let stderr = String::from_utf8_lossy(&he.join().unwrap_or_default()).into_owned();
    Ok(Out { rc, stdout, stderr })
}

fn strv(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

fn set(o: &mut J, k: &str, v: J) {
    if let J::Obj(items) = o {
        match items.iter_mut().find(|(a, _)| a == k) {
            Some(slot) => slot.1 = v,
            None => items.push((k.to_string(), v)),
        }
    }
}
fn get_mut<'a>(o: &'a mut J, k: &str) -> &'a mut J {
    match o {
        J::Obj(items) => &mut items.iter_mut().find(|(a, _)| a == k).expect("key").1,
        _ => panic!("not an object"),
    }
}
fn result_of(g: &J, name: &str) -> Option<String> {
    g.get(name).and_then(|x| x.get("result")).and_then(|x| x.str()).map(String::from)
}
fn pass(b: bool) -> J {
    J::s(if b { "PASS" } else { "FAIL" })
}
fn jb(b: bool) -> J {
    J::Bool(b)
}
fn seconds(t: Instant) -> J {
    J::Float((t.elapsed().as_secs_f64() * 10.0).round() / 10.0)
}
fn py_list_repr(v: &[String]) -> String {
    format!("[{}]", v.iter().map(|s| format!("'{s}'")).collect::<Vec<_>>().join(", "))
}

fn pip_names(out: &str) -> Option<Vec<(String, String)>> {
    let doc = loads(if out.is_empty() { b"[]" } else { out.as_bytes() }).ok()?;
    Some(
        doc.arr()
            .iter()
            .map(|x| (x.get("name").and_then(|n| n.str()).unwrap_or("").to_string(), x.get("version").and_then(|n| n.str()).unwrap_or("").to_string()))
            .collect(),
    )
}

fn nonempty_dir(p: &Path) -> bool {
    std::fs::read_dir(p).map(|mut r| r.next().is_some()).unwrap_or(false)
}

fn rglob_so(dir: &Path, out: &mut Vec<String>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if e.file_name().to_string_lossy().ends_with(".so") {
            out.push(p.to_string_lossy().into_owned());
        }
        if e.file_type().map(|t| t.is_dir()).unwrap_or(false) {
            rglob_so(&p, out);
        }
    }
}

/// `du` as the original computes it: `st_blocks * 512` of every non-directory entry `os.walk` lists (symlinks to directories are not listed as files).
fn du(p: &Path) -> i64 {
    let mut tot = 0i64;
    let Ok(rd) = std::fs::read_dir(p) else { return 0 };
    for e in rd.flatten() {
        let path = e.path();
        let Ok(lm) = std::fs::symlink_metadata(&path) else { continue };
        if lm.file_type().is_symlink() {
            if std::fs::metadata(&path).map(|m| m.is_dir()).unwrap_or(false) {
                continue;
            }
            tot += lm.blocks() as i64 * 512;
        } else if lm.is_dir() {
            tot += du(&path);
        } else {
            tot += lm.blocks() as i64 * 512;
        }
    }
    tot
}

struct TmpDir(PathBuf);
impl TmpDir {
    fn new(base: &Path) -> Result<TmpDir, Err> {
        let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0);
        for i in 0..100u32 {
            let p = base.join(format!(
                "tmp{:08x}",
                seed.wrapping_add(i).wrapping_mul(2654435761) ^ std::process::id()
            ));
            if std::fs::create_dir(&p).is_ok() {
                return Ok(TmpDir(p));
            }
        }
        Err(Err::Crash("FileExistsError: No usable temporary directory name found".into()))
    }
}
impl Drop for TmpDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn key_error(k: &str) -> Err {
    Err::Crash(format!("KeyError: '{k}'"))
}

struct RuntimeCandidate {
    label: &'static str,
    with_compat: bool,
    ld_library_path: String,
    env: Env,
    ldd_ok: bool,
    ldd_files: usize,
    ldd_not_found: Vec<(String, Vec<String>)>,
    import_ok: bool,
    import_rc: i64,
    import_probe: Option<J>,
    imported_from_venv: bool,
    import_stderr_tail: String,
}

impl RuntimeCandidate {
    fn passed(&self) -> bool {
        self.ldd_ok && self.import_ok
    }

    fn env_record(&self) -> J {
        J::Obj(
            self.env
                .iter()
                .map(|(key, value)| (key.clone(), J::s(value)))
                .collect(),
        )
    }

    fn record(&self) -> J {
        obj(vec![
            ("label", J::s(self.label)),
            ("with_compat", jb(self.with_compat)),
            ("ld_library_path", J::s(&self.ld_library_path)),
            ("env", self.env_record()),
            (
                "ldd",
                obj(vec![
                    ("result", pass(self.ldd_ok)),
                    ("files", J::Int(self.ldd_files as i64)),
                    (
                        "not_found",
                        J::Obj(
                            self.ldd_not_found
                                .iter()
                                .map(|(file, libs)| (file.clone(), J::strs(libs)))
                                .collect(),
                        ),
                    ),
                ]),
            ),
            (
                "import_cuda",
                obj(vec![
                    ("result", pass(self.import_ok)),
                    ("rc", J::Int(self.import_rc)),
                    ("probe", self.import_probe.clone().unwrap_or(J::Null)),
                    ("imported_from_venv", jb(self.imported_from_venv)),
                    ("stderr_tail", J::s(&self.import_stderr_tail)),
                ]),
            ),
        ])
    }
}

pub struct UvVerify {
    pub executable: String,
    pub image_tag: String,
    pub node: String,
}

impl UvVerify {
    fn argv(executable: &str, subcommand: &[&str]) -> Vec<String> {
        let mut argv = strv(&[executable]);
        argv.extend(strv(subcommand));
        argv.extend(strv(&[
            "--offline",
            "--no-config",
            "--no-cache",
            "--no-python-downloads",
            "--no-index",
            "--link-mode",
            "copy",
        ]));
        argv
    }
}

/// Validate the staged inputs before installation and return the required payload paths.
fn staged_payload(
    closure: &J,
    requirements: &str,
    approval: &J,
    image_tag: &str,
    node: &str,
) -> Result<(Vec<String>, String), Err> {
    let image = closure.get("image").ok_or_else(|| key_error("image"))?;
    let id = image.get("id").and_then(J::str).filter(|id| !id.is_empty());
    if id.is_none()
        || image.get("tag").and_then(J::str) != Some(image_tag)
        || !approval.get("images").is_some_and(|images| {
            images.arr().iter().any(|entry| {
                entry.get("node").and_then(J::str) == Some(node)
                    && entry.get("tag").and_then(J::str) == Some(image_tag)
                    && entry.get("id").and_then(J::str) == id
            })
        })
    {
        return wh(format!(
            "staged wheelhouse does not match the approved {node} image {image_tag}"
        ));
    }
    if closure.get("status").and_then(J::str) != Some("PASS") {
        return wh("staged wheelhouse closure status is not PASS");
    }
    let file_name = |name: &str| {
        matches!(
            Path::new(name).components().next(),
            Some(std::path::Component::Normal(_))
        ) && Path::new(name).file_name().and_then(|file| file.to_str()) == Some(name)
            && !name.chars().any(char::is_control)
    };
    let mut paths = Vec::new();
    let mut pip_pin = None;
    let mut pins = BTreeSet::new();
    let mut names = BTreeSet::new();
    let mut wheels = BTreeSet::new();
    for dist in closure.get("distributions").map(J::arr).unwrap_or(&[]) {
        if let Some(wheel) = dist.get("wheel").and_then(J::str) {
            if !wheel.ends_with(".whl")
                || !wheel
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_.+-".contains(&b))
            {
                return wh("invalid staged wheel filename");
            }
            let name = dist
                .get("name")
                .and_then(J::str)
                .ok_or_else(|| key_error("name"))?;
            let version = dist
                .get("version")
                .and_then(J::str)
                .ok_or_else(|| key_error("version"))?;
            if !names.insert(canon(name)) || !wheels.insert(wheel) {
                return wh("duplicate package or wheel in staged closure");
            }
            if canon(name) == "pip" {
                if version.is_empty()
                    || !wheel.starts_with(&format!("pip-{}-", version.replace('-', "_")))
                {
                    return wh("staged pip wheel filename does not match its declared version");
                }
                pip_pin = Some(version.to_string());
            }
            pins.insert(format!("{name}=={version}"));
            paths.push(format!("wheelhouse/{wheel}"));
        }
    }
    let declared: BTreeSet<&str> = requirements
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .collect();
    if pins.is_empty() || !pins.iter().map(String::as_str).eq(declared) {
        return wh("staged requirements do not match the approved wheelhouse closure pins");
    }
    let Some(pip_pin) = pip_pin else {
        return wh("staged closure must declare one pip wheel");
    };
    let runtime = closure
        .get("runtime_lib")
        .ok_or_else(|| key_error("runtime_lib"))?;
    for lib in runtime.get("bundled").map(J::arr).unwrap_or(&[]) {
        for name in lib.get("sonames").map(J::arr).unwrap_or(&[]) {
            let name = name
                .str()
                .filter(|name| file_name(name))
                .ok_or_else(|| key_error("soname"))?;
            paths.push(format!("runtime-lib/lib/{name}"));
        }
    }
    Ok((paths, pip_pin))
}

fn loader_path(path: &Path) -> Result<String, Err> {
    match path.to_str() {
        Some(text) if !text.chars().any(|c| c.is_control() || ":;$".contains(c)) => {
            Ok(text.to_string())
        }
        _ => wh(format!("invalid runtime path: {}", path.display())),
    }
}

fn relative_dir(path: &str) -> bool {
    !path.is_empty()
        && path.split('/').all(|part| {
            !matches!(part, "" | "." | "..")
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_.+-".contains(&b))
        })
}

fn contained_path(root: &Path, path: &Path) -> Result<PathBuf, Err> {
    let canonical = path.canonicalize()?;
    if !canonical.starts_with(root) {
        return wh(format!(
            "path resolves outside its provisioned root: {}",
            path.display()
        ));
    }
    Ok(canonical)
}

fn staged_library_dir(root: &Path, path: &Path) -> Result<Option<String>, Err> {
    match path.metadata() {
        Ok(meta) if meta.is_dir() => Ok(Some(loader_path(&contained_path(root, path)?)?)),
        Ok(_) => wh(format!(
            "runtime library path is not a directory: {}",
            path.display()
        )),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err.into()),
    }
}

struct StagedRuntime {
    libraries: Vec<(String, bool)>,
    cuda_env: Env,
}

fn staged_runtime(closure: &J, stage: &Path, site: Option<&Path>) -> Result<StagedRuntime, Err> {
    let runtime = closure
        .get("runtime_lib")
        .ok_or_else(|| key_error("runtime_lib"))?;
    let Some(J::Arr(template)) = runtime.get("ld_library_path_template") else {
        return wh("staged runtime requires a library path template");
    };
    let cuda = stage.join(STAGED_CUDA_DIR);
    let cuda_compat = cuda.join("compat");
    let mut libraries = Vec::new();
    for entry in template {
        let path = match entry.get("path") {
            Some(J::Null) => continue,
            Some(J::Str(path)) => path.as_str(),
            _ => return wh("invalid staged runtime library template entry"),
        };
        let compat = match entry.get("compat") {
            Some(J::Bool(value)) => *value,
            None => false,
            _ => return wh("invalid staged runtime library compatibility flag"),
        };
        let resolved = match path {
            "{OUT}/runtime-lib/lib" if !compat => {
                let dir = stage.join("runtime-lib/lib");
                let resolved = staged_library_dir(stage, &dir)?;
                if resolved
                    .as_deref()
                    .is_some_and(|path| Path::new(path) != dir)
                {
                    return wh(
                        "bundled runtime library directory must retain its provisioned location",
                    );
                }
                resolved
            }
            path if path.starts_with("{VENV_SITE}/") && !compat => {
                let rel = &path["{VENV_SITE}/".len()..];
                if !relative_dir(rel) {
                    return wh("invalid venv-relative runtime library path");
                }
                match site {
                    Some(site) => staged_library_dir(site, &site.join(rel))?,
                    None => None,
                }
            }
            "{OUT}/runtime-lib/cuda" | "{OUT}/runtime-lib/cuda/." if !compat => {
                staged_library_dir(&cuda, &cuda)?
            }
            path if path.starts_with("{OUT}/runtime-lib/cuda/") => {
                let rel = &path["{OUT}/runtime-lib/cuda/".len()..];
                let in_compat = rel == "compat" || rel.starts_with("compat/");
                if !relative_dir(rel)
                    || in_compat != compat
                    || (compat && !matches!(rel, "compat/lib.real" | "compat/lib.real-nvgpu"))
                {
                    return wh("invalid CUDA-relative runtime library path");
                }
                let candidate = cuda.join(rel);
                if let Some(dir) = staged_library_dir(stage, &candidate)? {
                    if !Path::new(&dir).starts_with(&cuda)
                        || Path::new(&dir).starts_with(&cuda_compat) != compat
                    {
                        return wh(
                            "runtime library path resolves outside its CUDA directory class",
                        );
                    }
                    Some(dir)
                } else {
                    None
                }
            }
            _ => return wh("unrecognized staged runtime library path"),
        };
        if let Some(dir) = resolved {
            let library = (dir, compat);
            if !libraries.contains(&library) {
                libraries.push(library);
            }
        }
    }
    // Only the two project-defined CUDA bindings are interpreted. Image env and PATH
    // templates remain informational in the staged route.
    let mut cuda_env = Vec::new();
    for (key, expected, relative) in STAGED_CUDA_ENV {
        if let Some(value) = runtime.get("env_template").and_then(|env| env.get(key)) {
            if value.str() != Some(expected) {
                return wh(format!("invalid staged runtime binding for {key}"));
            }
            let path = contained_path(stage, &stage.join(relative))?;
            let valid = if key == "CUDA_HOME" {
                path == cuda && path.is_dir()
            } else {
                path.starts_with(cuda.join("bin"))
                    && path
                        .metadata()
                        .is_ok_and(|m| m.is_file() && m.mode() & 0o111 != 0)
            };
            if !valid {
                return wh(format!("staged runtime binding is unavailable: {key}"));
            }
            cuda_env.push((key.to_string(), loader_path(&path)?));
        }
    }
    Ok(StagedRuntime {
        libraries,
        cuda_env,
    })
}

pub fn verify(whdir: &Path, venv: &Path, generated_utc: &str, diagnostic: bool, accept_path: Option<&Path>) -> Result<J, Err> {
    verify_install(whdir, venv, generated_utc, diagnostic, accept_path, None)
}

fn verify_install(whdir: &Path, venv: &Path, generated_utc: &str, diagnostic: bool, accept_path: Option<&Path>, uv: Option<&UvVerify>) -> Result<J, Err> {
    let closure = loads(&std::fs::read(whdir.join("closure.json"))?).map_err(|_| Err::Crash("json.decoder.JSONDecodeError: closure.json".into()))?;
    let requirements = whdir.join("requirements-closure.txt");
    let mut staged_files = Vec::new();
    let mut staged_pip = None;
    let mut declared = Vec::new();
    let mut accept_j = J::Null;
    if let Some(ap) = accept_path {
        let doc = if let Some(uv) = uv {
            let (doc, _) = parse_accept_document(&std::fs::read(ap)?, ap)?;
            let (files, pip_version) = staged_payload(
                &closure,
                &std::fs::read_to_string(&requirements)?,
                &doc,
                &uv.image_tag,
                &uv.node,
            )?;
            for path in &files {
                let expected_dir = whdir.join(Path::new(path).parent().unwrap());
                let file = whdir.join(path);
                if !file
                    .canonicalize()
                    .is_ok_and(|p| p.starts_with(&expected_dir))
                {
                    return wh(format!(
                        "staged payload is missing or outside its declared directory: {path}"
                    ));
                }
                let metadata = if path.starts_with("wheelhouse/") {
                    file.symlink_metadata()
                } else {
                    file.metadata() // The producer uses in-bundle symlinks for SONAME aliases.
                };
                if !metadata.is_ok_and(|m| m.is_file() && m.len() > 0) {
                    return wh(format!(
                        "staged payload must be a nonempty regular file: {path}"
                    ));
                }
            }
            staged_files = files;
            staged_pip = Some(pip_version);
            staged_runtime(&closure, whdir, None)?;
            accept_j = obj(vec![
                (
                    "approved_by",
                    doc.get("approved_by").cloned().unwrap_or(J::Null),
                ),
                (
                    "approved_utc",
                    doc.get("approved_utc").cloned().unwrap_or(J::Null),
                ),
                (
                    "image_id",
                    closure
                        .get("image")
                        .and_then(|i| i.get("id"))
                        .cloned()
                        .unwrap_or(J::Null),
                ),
                ("image_tag", J::s(&uv.image_tag)),
                ("image_node", J::s(&uv.node)),
            ]);
            doc
        } else {
            let (_, meta) = load_accept_file(ap)?;
            let doc =
                loads(&std::fs::read(ap)?).map_err(|_| Err::Crash("JSONDecodeError".into()))?;
            let cid = closure
                .get("image")
                .filter(|x| x.truthy())
                .and_then(|i| i.get("id"))
                .and_then(|x| x.str())
                .map(String::from);
            let ids = meta.approved_image_ids();
            if !cid.as_ref().map_or(false, |c| ids.contains(c)) {
                return wh(format!(
                    "승인 파일 이미지 {} ∌ closure 이미지 {}",
                    py_list_repr(ids),
                    cid.unwrap_or_else(|| "None".into())
                ));
            }
            accept_j = obj(vec![
                ("sha256", J::s(&meta.sha256)),
                ("approved_by", J::s(&meta.approved_by)),
                ("approved_utc", J::s(&meta.approved_utc)),
                ("image_id", J::s(&meta.image_id)),
            ]);
            doc
        };
        declared = doc.get("image_inherent_conflicts").map(|a| a.arr()).unwrap_or(&[]).iter().map(|e| e.get("pip_check_line").and_then(|x| x.str()).unwrap_or("").trim().to_string()).collect();
    }
    let parity = accept_path.is_some();
    let closure_status = closure.get("status").cloned().unwrap_or(J::Null);
    let status_pass = closure_status.str() == Some("PASS");
    let mut res = obj(vec![
        ("schema_version", J::Int(1)),
        ("kind", J::s("native_wheelhouse_verify")),
        ("tool", J::s(TOOL)),
        ("generated_utc", J::s(generated_utc)),
        ("wheelhouse_dir", J::s(&whdir.to_string_lossy())),
        ("venv", J::s(&venv.to_string_lossy())),
        ("closure_status", closure_status),
        ("gate_definition", J::s(if parity { GATE_PARITY } else { GATE_RESOLVER })),
        ("accept", accept_j),
        ("diagnostic_only", jb(diagnostic)),
        ("gates", obj(vec![])),
        ("verdict", J::s("FAIL")),
    ]);
    macro_rules! gate {
        ($k:expr, $v:expr) => {
            set(get_mut(&mut res, "gates"), $k, $v)
        };
    }
    if !status_pass && !diagnostic {
        gate!("closure", obj(vec![("result", J::s("FAIL")), ("detail", J::s("closure.json status≠PASS — --diagnostic 없이는 설치하지 않는다"))]));
        return Ok(res);
    }
    gate!("closure", obj(vec![("result", J::s(if status_pass { "PASS" } else { "FAIL(diagnostic 진행)" }))]));
    if venv.exists() && nonempty_dir(venv) {
        return wh(format!("venv 경로가 비어 있지 않다(덮어쓰지 않는다): {}", venv.display()));
    }
    let staged_uv = if let Some(uv) = uv {
        let uv_path = Path::new(&uv.executable);
        let parent = uv_path.parent().ok_or_else(|| key_error("uv parent"))?;
        let provider_dir = parent.canonicalize()?;
        let executable = uv_path.canonicalize()?;
        let scratch = venv
            .parent()
            .ok_or_else(|| key_error("scratch parent"))?
            .canonicalize()?;
        if parent != provider_dir
            || [&provider_dir, &executable]
                .into_iter()
                .any(|path| path.starts_with(whdir) || path.starts_with(&scratch))
            || !executable
                .metadata()
                .is_ok_and(|m| m.is_file() && m.mode() & 0o111 != 0)
        {
            return wh("staged verification requires provisioner uv outside the stage and preparation directory");
        }
        if !std::fs::metadata(HOST_PYTHON).is_ok_and(|m| m.is_file() && m.mode() & 0o111 != 0) {
            return wh("staged verification requires provisioned /usr/bin/python3.12");
        }
        Some(loader_path(&executable)?)
    } else {
        None
    };
    let mut env = clean_env(&vec![]);
    if let Some(parent) = venv.parent().filter(|_| uv.is_some()) {
        set_env(&mut env, "PATH", HOST_PATH.into());
        set_env(&mut env, "TMPDIR", parent.to_string_lossy().into_owned());
        for (name, rel) in crate::native_multinode::CACHE_DIRS
            .into_iter()
            .filter(|(name, _)| *name != "HOME")
        {
            set_env(
                &mut env,
                name,
                parent.join(rel).to_string_lossy().into_owned(),
            );
        }
        for name in [
            "HF_HUB_OFFLINE",
            "TRANSFORMERS_OFFLINE",
            "VLLM_NO_USAGE_STATS",
            "DO_NOT_TRACK",
        ] {
            set_env(&mut env, name, "1".into());
        }
    }
    let venv_s = venv.to_string_lossy().into_owned();
    let wh_s = whdir.to_string_lossy().into_owned();
    let wheel_dir = format!("{wh_s}/wheelhouse");
    let venv_cmd = match staged_uv.as_deref() {
        Some(executable) => {
            set(&mut res, "installer", J::s("uv"));
            set(&mut res, "pip_pin", J::opt(&staged_pip));
            set(&mut res, "uv_executable", J::s(executable));
            set(&mut res, "system_python", J::s(HOST_PYTHON));
            let mut cmd = UvVerify::argv(executable, &["venv"]);
            cmd.extend(strv(&[
                "--no-project",
                "--no-managed-python",
                "--python",
                HOST_PYTHON,
                &venv_s,
            ]));
            cmd
        }
        None => strv(&["python3.12", "-m", "venv", &venv_s]),
    };
    let r = run(&venv_cmd, &env, None, None)?;
    gate!("venv_create", obj(vec![("result", pass(r.rc == 0)), ("rc", J::Int(r.rc)), ("stderr", J::s(&tail(&r.stderr, 3000)))]));
    if r.rc != 0 {
        return Ok(res);
    }
    let py = format!("{venv_s}/bin/python");
    let py_args = |args: &[&str]| {
        let mut argv = strv(&[&py]);
        if uv.is_some() {
            argv.push("-I".into());
        }
        argv.extend(strv(args));
        argv
    };
    let baseline: Vec<String> = if uv.is_none() {
        let rb = run(
            &py_args(&["-m", "pip", "list", "--format", "json"]),
            &env,
            None,
            None,
        )?;
        let mut packages: Vec<String> = pip_names(&rb.stdout)
            .unwrap_or_default()
            .iter()
            .map(|(name, _)| canon(name))
            .collect();
        packages.sort();
        packages
    } else {
        Vec::new()
    };
    let t = Instant::now();
    let mut cmd = match staged_uv.as_deref() {
        Some(executable) => {
            let mut cmd = UvVerify::argv(executable, &["pip", "install"]);
            cmd.extend(strv(&["--python", &py, "--no-build"]));
            cmd
        }
        None => strv(&[&py, "-m", "pip", "install", "--no-index"]),
    };
    if parity {
        cmd.push("--no-deps".into());
    }
    if uv.is_some() {
        cmd.push("--".into());
        cmd.extend(
            staged_files
                .iter()
                .filter(|path| path.starts_with("wheelhouse/"))
                .map(|path| whdir.join(path).to_string_lossy().into_owned()),
        );
    } else {
        cmd.extend(strv(&[
            "--find-links",
            &wheel_dir,
            "-r",
            &requirements.to_string_lossy(),
        ]));
    }
    let r = run(&cmd, &env, None, None)?;
    gate!(
        "pip_install",
        obj(vec![
            ("result", pass(r.rc == 0)),
            ("rc", J::Int(r.rc)),
            ("argv", J::strs(&cmd[1..])),
            ("seconds_monotonic", seconds(t)),
            ("stdout_tail", J::s(&tail(&r.stdout, 1500))),
            ("stderr_tail", J::s(&tail(&r.stderr, 3000)))
        ])
    );
    if r.rc != 0 && diagnostic && !parity {
        let t = Instant::now();
        let mut cmd2: Vec<String> = cmd[..4].to_vec();
        cmd2.push("--no-deps".into());
        cmd2.extend_from_slice(&cmd[4..]);
        let r2 = run(&cmd2, &env, None, None)?;
        gate!(
            "pip_install_no_deps_diagnostic",
            obj(vec![
                ("result", pass(r2.rc == 0)),
                ("rc", J::Int(r2.rc)),
                ("argv", J::strs(&cmd2[1..])),
                ("seconds_monotonic", seconds(t)),
                ("stderr_tail", J::s(&tail(&r2.stderr, 3000))),
                ("note", J::s("진단 전용 — 판정에 산입하지 않는다"))
            ])
        );
    }
    if uv.is_some() && r.rc != 0 {
        return Ok(res);
    }
    let r = run(&py_args(&["-m", "pip", "check"]), &env, None, None)?;
    gate!("pip_check", obj(vec![("result", pass(r.rc == 0)), ("rc", J::Int(r.rc)), ("output", J::s(&tail(&format!("{}{}", r.stdout, r.stderr), 6000)))]));
    let r = run(&py_args(&["-m", "pip", "list", "--format", "json"]), &env, None, None)?;
    let inventory_ok = r.rc == 0;
    let inst: Vec<(String, String)> = pip_names(&r.stdout).map(|v| v.into_iter().map(|(n, ver)| (canon(&n), ver)).collect()).unwrap_or_default();
    let inst_get = |k: &str| inst.iter().rev().find(|(n, _)| n == k).map(|(_, v)| v.clone());
    let mut pins: Vec<(String, String)> = Vec::new();
    let req_text = String::from_utf8_lossy(&std::fs::read(whdir.join("requirements-closure.txt"))?).into_owned();
    for ln in splitlines(&req_text) {
        if !ln.is_empty() && !ln.starts_with('#') {
            if let Some((n, v)) = ln.split_once("==") {
                let k = canon(n);
                match pins.iter_mut().find(|(a, _)| *a == k) {
                    Some(slot) => slot.1 = v.to_string(),
                    None => pins.push((k, v.to_string())),
                }
            }
        }
    }
    let mut inst_keys: Vec<String> = Vec::new();
    for (n, _) in &inst {
        if !inst_keys.contains(n) {
            inst_keys.push(n.clone());
        }
    }
    let mut diff_missing: Vec<String> = pins.iter().filter(|(k, v)| inst_get(k).as_deref() != Some(v.as_str())).map(|(k, _)| k.clone()).collect();
    diff_missing.sort();
    let mut diff_extra: Vec<String> = inst_keys.iter().filter(|k| !pins.iter().any(|(p, _)| p == *k)).cloned().collect();
    diff_extra.sort();
    gate!(
        "installed_set",
        obj(vec![
            ("result", pass(diff_missing.is_empty())),
            ("pins", J::Int(pins.len() as i64)),
            ("installed", J::Int(inst_keys.len() as i64)),
            ("missing_or_other_version", J::strs(diff_missing.iter().take(50))),
            ("extra_in_venv", J::strs(&diff_extra)),
            ("note", J::s("extra = venv 부트스트랩(pip 등)"))
        ])
    );
    set(get_mut(get_mut(&mut res, "gates"), "pip_check"), "inherited_from_image", jb(!pins.is_empty() && diff_missing.is_empty()));
    if parity {
        let boot: BTreeSet<String> = baseline.iter().cloned().collect();
        let bad_extra: Vec<String> = diff_extra.iter().filter(|k| !boot.contains(*k)).cloned().collect();
        {
            let ig = get_mut(get_mut(&mut res, "gates"), "installed_set");
            let exact_inventory = uv.is_none() || (inventory_ok && inst.len() == pins.len());
            set(
                ig,
                "result",
                pass(
                    exact_inventory
                        && !pins.is_empty()
                        && diff_missing.is_empty()
                        && bad_extra.is_empty(),
                ),
            );
            set(ig, "unexpected_extra", J::strs(&bad_extra));
            set(ig, "allowed_bootstrap_extra", J::strs(&boot));
        }
        let out_text = get_mut(get_mut(&mut res, "gates"), "pip_check").get("output").and_then(|x| x.str()).unwrap_or("").to_string();
        let lines: Vec<String> = splitlines(&out_text).iter().map(|l| l.trim().to_string()).filter(|l| !l.is_empty() && l != "No broken requirements found.").collect();
        let new: Vec<String> = lines.iter().filter(|l| !declared.contains(l)).cloned().collect();
        let dno: Vec<String> = declared.iter().filter(|d| !lines.contains(d)).cloned().collect();
        let pc = get_mut(get_mut(&mut res, "gates"), "pip_check");
        let check_rc = pc
            .get("rc")
            .and_then(|v| if let J::Int(rc) = v { Some(*rc) } else { None });
        let check_completed =
            uv.is_none() || check_rc == Some(0) || (check_rc == Some(1) && !lines.is_empty());
        set(pc, "result", pass(check_completed && new.is_empty()));
        set(pc, "observed_conflicts", J::strs(&lines));
        set(pc, "new_conflicts", J::strs(&new));
        set(pc, "declared_not_observed", J::strs(&dno));
        set(pc, "rule", J::s("관측 충돌 ⊆ image_inherent_conflicts(선언 밖 충돌 = FAIL)"));
    }
    if uv.is_some()
        && ["installed_set", "pip_check"]
            .iter()
            .any(|gate| result_of(res.get("gates").unwrap(), gate).as_deref() != Some("PASS"))
    {
        return Ok(res);
    }
    let r = run(
        &py_args(&[
            "-c",
            "import sysconfig;print(sysconfig.get_paths()['purelib'])",
        ]),
        &env,
        None,
        None,
    )?;
    let mut vsite = r.stdout.trim().to_string();
    let staged_runtime = if uv.is_some() {
        let canonical_venv = venv.canonicalize()?;
        let site_path = Path::new(&vsite);
        if r.rc != 0 || !site_path.is_absolute() {
            return wh("staged Python did not report an absolute site-packages directory");
        }
        let site = contained_path(&canonical_venv, site_path)?;
        if site == canonical_venv || !site.is_dir() {
            return wh("staged Python site-packages is unavailable inside the venv");
        }
        vsite = loader_path(&site)?;
        Some(staged_runtime(&closure, whdir, Some(&site))?)
    } else {
        None
    };
    let rt = closure.get("runtime_lib").ok_or_else(|| key_error("runtime_lib"))?;
    let template = rt.get("ld_library_path_template").ok_or_else(|| key_error("ld_library_path_template"))?;
    let render = |with_compat: bool| -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for ent in template.arr() {
            let Some(p) = ent.get("path").filter(|x| x.truthy()).and_then(|x| x.str()) else { continue };
            if ent.get("compat").map_or(false, |c| c.truthy()) && !with_compat {
                continue;
            }
            let p = p.replace("{VENV_SITE}", &vsite).replace("{OUT}", &wh_s);
            if !out.contains(&p) {
                out.push(p);
            }
        }
        out
    };
    let mut sofiles: Vec<String> = Vec::new();
    if !vsite.is_empty() {
        rglob_so(&Path::new(&vsite).join("vllm"), &mut sofiles);
        sofiles.sort();
    }
    let cuda_tree = rt.get("cuda_tree").ok_or_else(|| key_error("cuda_tree"))?;
    let has_compat = match &staged_runtime {
        Some(runtime) => runtime.libraries.iter().any(|(_, compat)| *compat),
        None => cuda_tree.get("compat_dir").is_some_and(J::truthy),
    };
    let mut candidates = Vec::new();
    for (label, wc) in [("compat-first(이미지 env 순서)", true), ("host-driver(compat 제외)", false)] {
        if wc && !has_compat {
            continue;
        }
        let (ld, extra) = if let Some(runtime) = &staged_runtime {
            let ld = runtime
                .libraries
                .iter()
                .filter(|(_, compat)| wc || !compat)
                .map(|(path, _)| path.as_str())
                .collect::<Vec<_>>()
                .join(":");
            let mut extra = runtime.cuda_env.clone();
            if !ld.is_empty() {
                set_env(&mut extra, "LD_LIBRARY_PATH", ld.clone());
            }
            (ld, extra)
        } else {
            // The legacy image verifier still emits its existing serving recipe.
            let ld = render(wc).join(":");
            let mut extra: Env = vec![("LD_LIBRARY_PATH".to_string(), ld.clone())];
            if let Some(J::Obj(items)) = rt.get("env_template") {
                for (key, value) in items {
                    set_env(
                        &mut extra,
                        key,
                        value.str().unwrap_or("").replace("{OUT}", &wh_s),
                    );
                }
            }
            let mut pp: Vec<String> = rt
                .get("path_prepend_template")
                .map(|a| {
                    a.arr()
                        .iter()
                        .filter_map(|x| x.str())
                        .map(|p| p.replace("{OUT}", &wh_s))
                        .collect()
                })
                .unwrap_or_default();
            pp.push(format!("{venv_s}/bin"));
            pp.push(env_get(&env, "PATH").to_string());
            set_env(&mut extra, "PATH", pp.join(":"));
            (ld, extra)
        };
        let mut e2 = env.clone();
        for (key, value) in &extra {
            set_env(&mut e2, key, value.clone());
        }
        let mut ldd: Vec<(String, i64, Vec<String>)> = Vec::new();
        for so in &sofiles {
            let lr = if uv.is_some() {
                let extension = contained_path(Path::new(&vsite), Path::new(so))?;
                let mut inspect_env = env.clone();
                if !ld.is_empty() {
                    set_env(&mut inspect_env, "LD_LIBRARY_PATH", ld.clone());
                }
                run(
                    &strv(&[HOST_LDD, &loader_path(&extension)?]),
                    &inspect_env,
                    None,
                    None,
                )?
            } else {
                run(&strv(&["ldd", so]), &e2, None, None)?
            };
            let nf: BTreeSet<String> = splitlines(&lr.stdout).iter().filter(|l| l.contains("not found")).map(|l| l.split("=>").next().unwrap_or("").trim().to_string()).collect();
            ldd.push((relpath(so, &vsite), lr.rc, nf.into_iter().collect()));
        }
        let ldd_ok = !sofiles.is_empty() && ldd.iter().all(|(_, rc, nf)| *rc == 0 && nf.is_empty());
        let tmpdir = env
            .iter()
            .find(|(k, _)| k == "TMPDIR")
            .map(|(_, v)| PathBuf::from(v))
            .or_else(|| {
                std::env::var_os("TMPDIR")
                    .filter(|s| !s.is_empty())
                    .map(PathBuf::from)
            });
        let scratch = venv
            .parent()
            .filter(|_| uv.is_some())
            .or(tmpdir.as_deref())
            .unwrap_or(Path::new("/tmp"));
        let cwd = TmpDir::new(scratch)?;
        let ir = run(
            &py_args(&["-c", IMPORT_PROBE]),
            &e2,
            Some(&cwd.0),
            Some(Duration::from_secs(900)),
        )?;
        drop(cwd);
        let probe: Option<J> = {
            let s = ir.stdout.trim();
            if s.is_empty() {
                None
            } else {
                splitlines(s).last().and_then(|l| loads(l.as_bytes()).ok())
            }
        };
        let probe = probe.filter(|p| matches!(p, J::Obj(_)));
        let in_venv = probe.as_ref().map_or(false, |p| {
            let starts = |k: &str| match p.get(k) {
                None => venv_s.is_empty(),
                Some(J::Str(s)) if uv.is_some() => {
                    Path::new(s).is_absolute()
                        && contained_path(Path::new(&vsite), Path::new(s))
                            .is_ok_and(|p| p.is_file())
                }
                Some(J::Str(s)) => s.starts_with(&venv_s),
                Some(J::Null) => "None".starts_with(&venv_s),
                Some(_) => false,
            };
            probe_truthy(p) && starts("vllm_file") && starts("torch_file")
        });
        let cuda_av = probe.as_ref().and_then(|p| p.get("cuda_available")).map_or(false, |x| x.truthy());
        let imp_ok = ir.rc == 0 && probe.as_ref().map_or(false, |p| probe_truthy(p)) && cuda_av && in_venv;
        let ldd_files = ldd.len();
        let not_found = ldd.into_iter()
            .filter(|(_, rc, missing)| !missing.is_empty() || *rc != 0)
            .map(|(file, _, missing)| (file, missing))
            .collect();
        candidates.push(RuntimeCandidate {
            label,
            with_compat: wc,
            ld_library_path: ld,
            env: extra,
            ldd_ok,
            ldd_files,
            ldd_not_found: not_found,
            import_ok: imp_ok,
            import_rc: ir.rc,
            import_probe: probe,
            imported_from_venv: in_venv,
            import_stderr_tail: tail(&ir.stderr, 2500),
        });
    }
    let selected = candidates.iter().find(|candidate| candidate.passed());
    let observed = selected.or_else(|| candidates.first());
    let label = |candidate: Option<&RuntimeCandidate>| candidate.map_or(J::Null, |c| J::s(c.label));
    gate!("runtime_candidates", J::Arr(candidates.iter().map(RuntimeCandidate::record).collect()));
    gate!("ldd", obj(vec![("result", pass(observed.is_some_and(|c| c.ldd_ok))), ("for", label(observed))]));
    gate!("import_cuda", obj(vec![("result", pass(selected.is_some())), ("for", label(selected))]));
    set(&mut res, "selected", label(selected));
    set(&mut res, "ld_library_path", selected.map_or(J::Null, |c| J::s(&c.ld_library_path)));
    set(&mut res, "env", selected.map_or(J::Null, RuntimeCandidate::env_record));
    let base_gates: Vec<&str> = if parity { vec!["venv_create", "pip_install", "installed_set", "pip_check"] } else { vec!["venv_create", "pip_install", "pip_check"] };
    let base_ok = base_gates.iter().all(|g| result_of(res.get("gates").unwrap(), g).as_deref() == Some("PASS"));
    let mut vg: Vec<&str> = base_gates.clone();
    vg.extend(["ldd", "import_cuda"]);
    if uv.is_some() {
        let probe = selected.and_then(|c| c.import_probe.as_ref());
        let ray = inst_get("ray");
        let mut abi = vec![("ray", ray.as_deref())];
        abi.extend(
            ["torch", "torch_cuda", "vllm"]
                .map(|key| (key, probe.and_then(|p| p.get(key)).and_then(J::str))),
        );
        let abi_ok = abi
            .iter()
            .all(|(_, version)| version.is_some_and(|v| !v.is_empty()));
        gate!(
            "installed_abi",
            obj(vec![
                ("result", pass(abi_ok)),
                (
                    "versions",
                    obj(abi
                        .into_iter()
                        .map(|(name, version)| (name, version.map_or(J::Null, J::s)))
                        .collect())
                ),
            ])
        );
        vg.push("installed_abi");
    }
    set(&mut res, "verdict_gates", J::strs(&vg));
    let abi_ok = uv.is_none() || result_of(res.get("gates").unwrap(), "installed_abi").as_deref() == Some("PASS");
    set(&mut res, "verdict", pass(base_ok && abi_ok && selected.is_some() && status_pass));
    set(&mut res, "sizes", obj(vec![("venv_bytes", J::Int(du(venv))), ("wheelhouse_dir_bytes_total", J::Int(du(whdir)))]));
    Ok(res)
}

fn probe_truthy(p: &J) -> bool {
    p.truthy()
}

pub struct VerifyArgs {
    pub wheelhouse_dir: Option<String>,
    pub venv: Option<String>,
    pub generated_utc: Option<String>,
    pub accept_file: Option<String>,
    pub diagnostic: bool,
    pub out_json: Option<String>,
    pub uv: Option<UvVerify>,
}

pub fn run_verify(a: &VerifyArgs) -> Result<i32, Err> {
    let mut wd = PathBuf::from(a.wheelhouse_dir.as_ref().unwrap());
    let ve = PathBuf::from(a.venv.as_ref().unwrap());
    let utc = a.generated_utc.as_ref().unwrap();
    if !wd.is_absolute() || !ve.is_absolute() || !is_utc(utc) {
        eprintln!("경로는 절대경로, --generated-utc 는 YYYY-MM-DDTHH:MM:SSZ");
        return Ok(2);
    }
    let accept_path = a.accept_file.as_ref().map(Path::new);
    let target = a.out_json.as_ref().map(PathBuf::from).unwrap_or_else(|| wd.join("verify.json"));
    if a.uv.is_some() {
        wd = wd.canonicalize()?;
        loader_path(&ve)?;
        let staged = &wd;
        loader_path(staged)?;
        for name in ["closure.json", "requirements-closure.txt"] {
            if !wd
                .join(name)
                .symlink_metadata()
                .is_ok_and(|m| m.is_file() && m.len() <= STAGE_MANIFEST_MAX as u64)
            {
                return wh(format!(
                    "staged {name} must be a bounded, readable regular file"
                ));
            }
        }
        for output in [&ve, &target] {
            let parent = output.parent().ok_or_else(|| key_error("scratch parent"))?;
            if output.file_name().is_none()
                || parent.canonicalize()?.starts_with(staged)
                || !std::fs::symlink_metadata(output)
                    .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
            {
                return wh("staged verification requires fresh output paths outside the stage");
            }
        }
        if ve == target {
            return wh("venv and verification report must have distinct paths");
        }
    }
    let res = match &a.uv {
        Some(uv) => verify_install(&wd, &ve, utc, false, accept_path, Some(uv))?,
        None => verify(&wd, &ve, utc, a.diagnostic, accept_path)?,
    };
    let txt = dumps(&res);
    if a.uv.is_some() {
        let mut report = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(target)?;
        writeln!(report, "{txt}")?;
    } else {
        std::fs::write(target, format!("{txt}\n"))?;
    }
    println!("{txt}");
    Ok(if res.get("verdict").and_then(|v| v.str()) == Some("PASS") { 0 } else { 1 })
}
