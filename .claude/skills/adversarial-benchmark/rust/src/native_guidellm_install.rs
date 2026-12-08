use agent_runtime_support::{json, serde_json::Value};
use std::fs::{self, File, Metadata};
use std::io::{BufRead, BufReader, Read};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

const B_RELEASE: &str = ".claude/skills/adversarial-benchmark/rust/target/release";
const U_VERIFIER: &str =
    ".claude/skills/upstream-version-watch/rust/runtime/target/release/native_serve_admission";
const VENV: &str = ".claude/runtime/guidellm/venv";
/// The tracked identity of the Native GuideLLM distribution: its upstream origin and the supervisor implementation.
/// It names no version (D7 · plan_26120817): the version that runs is the one the managed venv's distribution
/// metadata reports (measured), and a requested version must equal it. The file is read at run time through the
/// installation's trusted-path check, not compiled in.
const IDENTITY: &str = ".claude/skills/adversarial-benchmark/native_guidellm_pin.json";

pub(crate) struct Installation {
    pub(crate) supervisor: PathBuf,
    pub(crate) client: PathBuf,
    /// `Version:` of the managed distribution metadata (measured).
    pub(crate) version: String,
    /// `origin` of the tracked identity, which the installer-recorded provenance matched.
    pub(crate) origin: String,
    /// `supervisor` of the tracked identity.
    pub(crate) supervisor_id: String,
}

struct Bootstrap {
    repo: PathBuf,
    uid: u32,
}

impl Bootstrap {
    fn current() -> Result<Self, String> {
        let executable = std::env::current_exe().map_err(|e| e.to_string())?;
        let name = executable
            .file_name()
            .and_then(|name| name.to_str())
            .filter(|name| matches!(*name, "bench_shell" | "dataset_prep"))
            .ok_or("Native benchmark requires the installed benchmark release executable")?;
        let release = executable
            .parent()
            .ok_or("invalid benchmark executable path")?;
        let repo = release
            .ancestors()
            .nth(Path::new(B_RELEASE).components().count())
            .filter(|repo| repo.is_absolute() && repo.join(B_RELEASE) == release)
            .ok_or("Native benchmark executable is outside the installed release layout")?;
        role_contract::native_install::require_owner(repo, &format!("{B_RELEASE}/{name}"))
            .map_err(|error| error.to_string())?;
        let owner = Self {
            repo: repo.to_owned(),
            uid: rustix::process::geteuid().as_raw(),
        };
        let expected = owner.elf(&owner.repo.join(B_RELEASE).join(name))?;
        let running = fs::metadata("/proc/self/exe").map_err(|e| e.to_string())?;
        if (running.dev(), running.ino()) != (expected.dev(), expected.ino()) {
            return Err(
                "running benchmark executable differs from the installed release product".into(),
            );
        }
        Ok(owner)
    }

    fn checked(&self, path: &Path, directory: bool) -> Result<Metadata, String> {
        let parent = path.parent().ok_or("installation path has no parent")?;
        role_contract::native_install::directories(parent, Some(&self.repo))
            .map_err(|error| error.to_string())?;
        let meta = fs::symlink_metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let uid = if path.starts_with(&self.repo) {
            self.uid
        } else {
            0
        };
        if (if directory {
            !meta.is_dir()
        } else {
            !meta.is_file()
        }) || meta.uid() != uid
            || meta.mode() & 0o7022 != 0
        {
            return Err(format!("untrusted installation path {}", path.display()));
        }
        Ok(meta)
    }

    fn elf(&self, path: &Path) -> Result<Metadata, String> {
        let meta = self.checked(path, false)?;
        let mut magic = [0; 4];
        File::open(path)
            .and_then(|mut file| file.read_exact(&mut magic))
            .map_err(|e| format!("{}: {e}", path.display()))?;
        if meta.mode() & 0o100 == 0 || magic != *b"\x7fELF" {
            return Err(format!(
                "expected an installed executable ELF at {}",
                path.display()
            ));
        }
        Ok(meta)
    }

    fn read(&self, path: &Path) -> Result<String, String> {
        self.checked(path, false)?;
        fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))
    }
}

pub(crate) fn admission_verifier(repo: &Path) -> Result<PathBuf, String> {
    let owner = Bootstrap::current()?;
    if repo != owner.repo || fs::canonicalize(repo).ok().as_deref() != Some(repo) {
        return Err("requested checkout differs from the installed benchmark checkout".into());
    }
    let verifier = owner.repo.join(U_VERIFIER);
    owner.elf(&verifier)?;
    Ok(verifier)
}

fn header<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    let mut matches = text
        .lines()
        .take_while(|line| !line.is_empty())
        .filter_map(|line| line.strip_prefix(key));
    let value = matches.next()?;
    matches.next().is_none().then_some(value)
}

fn verify_origin(text: &str, origin: &str, version: &str) -> Result<(), String> {
    let info: Value = json::from_str_unique(text).map_err(|e| e.to_string())?;
    let vcs = &info["vcs_info"];
    let source = info["url"]
        .as_str()
        .map(|url| url.strip_suffix(".git").unwrap_or(url));
    if source == Some(origin)
        && info.get("dir_info").is_none()
        && info.get("archive_info").is_none()
        && info.get("subdirectory").is_none()
        && vcs["vcs"] == "git"
        && vcs["requested_revision"] == format!("v{version}")
        && vcs["commit_id"].as_str().is_some_and(|commit| {
            commit.len() == 40 && commit.bytes().all(|byte| byte.is_ascii_hexdigit())
        })
    {
        return Ok(());
    }
    Err("installed GuideLLM has no installer-recorded Git provenance for the pinned release".into())
}

fn python_minor(name: &str) -> bool {
    name.strip_prefix("python3.")
        .is_some_and(|minor| !minor.is_empty() && minor.bytes().all(|byte| byte.is_ascii_digit()))
}

fn python_alias(name: &str) -> bool {
    matches!(name, "python" | "python3") || python_minor(name)
}

fn verify_venv(owner: &Bootstrap, venv: &Path, client: &Path) -> Result<(), String> {
    owner.checked(venv, true)?;
    let bin = venv.join("bin");
    owner.checked(&bin, true)?;
    let python = bin.join("python");
    let interpreter = fs::canonicalize(&python).map_err(|e| format!("managed venv Python: {e}"))?;
    if !(interpreter.starts_with(venv)
        || (interpreter.parent().is_some_and(|path| {
            path == Path::new("/usr/bin") || path == Path::new("/usr/local/bin")
        }) && interpreter
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(python_minor)))
    {
        return Err(
            "managed venv Python is outside the installed venv and system interpreter path".into(),
        );
    }
    owner.elf(&interpreter)?;
    let config = owner.read(&venv.join("pyvenv.cfg"))?;
    let mut settings = config.lines().filter_map(|line| {
        let (key, value) = line.split_once('=')?;
        (key.trim() == "include-system-site-packages").then_some(value.trim())
    });
    if settings.next() != Some("false") || settings.next().is_some() {
        return Err("managed venv requires an explicit isolated Python site configuration".into());
    }
    verify_venv_tree(owner, venv, venv, &interpreter)?;

    let meta = owner.checked(client, false)?;
    let mut shebang = Vec::new();
    BufReader::new(File::open(client).map_err(|e| e.to_string())?.take(4096))
        .read_until(b'\n', &mut shebang)
        .map_err(|e| e.to_string())?;
    let launcher = std::str::from_utf8(&shebang)
        .ok()
        .and_then(|line| line.strip_prefix("#!"))
        .and_then(|line| line.strip_suffix('\n'))
        .map(Path::new);
    if meta.mode() & 0o100 == 0
        || !launcher.is_some_and(|path| {
            path.parent() == Some(bin.as_path())
                && path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(python_alias)
                && fs::canonicalize(path).ok().as_ref() == Some(&interpreter)
        })
    {
        return Err("GuideLLM console executable must use the managed venv Python".into());
    }
    Ok(())
}

fn verify_venv_tree(
    owner: &Bootstrap,
    venv: &Path,
    dir: &Path,
    interpreter: &Path,
) -> Result<(), String> {
    for entry in fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))? {
        let entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path();
        let meta = fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
        if meta.is_symlink() {
            let resolved = fs::canonicalize(&path).map_err(|e| e.to_string())?;
            let python_link = path.parent() == Some(venv.join("bin").as_path())
                && entry.file_name().to_str().is_some_and(python_alias)
                && resolved == interpreter;
            let lib_alias = path == venv.join("lib64") && resolved == venv.join("lib");
            if meta.uid() != owner.uid || !(python_link || lib_alias) {
                return Err(format!("untrusted venv symlink {}", path.display()));
            }
        } else if meta.uid() != owner.uid || meta.mode() & 0o7022 != 0 {
            return Err(format!("untrusted venv path {}", path.display()));
        } else if meta.is_dir() {
            verify_venv_tree(owner, venv, &path, interpreter)?;
        } else if !meta.is_file() {
            return Err(format!("invalid venv file {}", path.display()));
        }
    }
    Ok(())
}

fn owns_console(entry_points: &str, record: &str, site: &Path, client: &Path) -> bool {
    let mut group = "";
    let entry = entry_points.lines().map(str::trim).any(|line| {
        if let Some(section) = line
            .strip_prefix('[')
            .and_then(|line| line.strip_suffix(']'))
        {
            group = section;
            return false;
        }
        group == "console_scripts"
            && line.split_once('=').is_some_and(|(name, _)| {
                client.file_name().is_some_and(|entry| entry == name.trim())
            })
    });
    entry
        && record.lines().any(|row| {
            // uv writes this relative console path from site-packages.
            row.starts_with("../../../bin/guidellm,")
                && site
                    .join("../../../bin/guidellm")
                    .canonicalize()
                    .is_ok_and(|path| path == client)
        })
}

fn verify_distribution(
    owner: &Bootstrap,
    venv: &Path,
    client: &Path,
    origin: &str,
) -> Result<String, String> {
    let lib = venv.join("lib");
    owner.checked(&lib, true)?;
    let mut site = None;
    for library in fs::read_dir(lib).map_err(|e| e.to_string())? {
        let library = library.map_err(|e| e.to_string())?;
        if !library.file_name().to_str().is_some_and(python_minor) {
            continue;
        }
        if site.replace(library.path().join("site-packages")).is_some() {
            return Err("managed venv contains multiple Python library versions".into());
        }
    }
    let site = site.ok_or("managed venv site-packages is unavailable")?;
    owner.checked(&site, true)?;
    let mut distribution = None;
    for entry in fs::read_dir(&site).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        if !entry.file_name().to_str().is_some_and(|name| {
            name.to_ascii_lowercase().starts_with("guidellm-") && name.ends_with(".dist-info")
        }) {
            continue;
        }
        if distribution.replace(entry.path()).is_some() {
            return Err("managed venv contains multiple GuideLLM distributions".into());
        }
    }
    let dist = distribution.ok_or("managed GuideLLM distribution metadata is unavailable")?;
    let meta = owner.read(&dist.join("METADATA"))?;
    if header(&meta, "Name: ").is_none_or(|name| !name.eq_ignore_ascii_case("guidellm")) {
        return Err("managed venv distribution is not GuideLLM".into());
    }
    // The version that runs is measured here, from the distribution metadata; no tracked file names it.
    let version = header(&meta, "Version: ")
        .filter(|version| !version.trim().is_empty())
        .ok_or("managed GuideLLM distribution metadata has no single Version header")?;
    verify_origin(&owner.read(&dist.join("direct_url.json"))?, origin, version)?;
    let entry_points = owner.read(&dist.join("entry_points.txt"))?;
    let record = owner.read(&dist.join("RECORD"))?;
    if !owns_console(&entry_points, &record, &site, client) {
        return Err(
            "installed distribution does not own the managed GuideLLM console script".into(),
        );
    }
    Ok(version.to_owned())
}

pub(crate) fn installed(
    client: &Path,
    supervisor: &Path,
    requested: &str,
) -> Result<Installation, String> {
    let owner = Bootstrap::current()?;
    let venv = owner.repo.join(VENV);
    let (selected_client, selected_supervisor) = (
        venv.join("bin/guidellm"),
        owner.repo.join(B_RELEASE).join("guidellm_host_supervisor"),
    );
    if (!client.as_os_str().is_empty() && client != selected_client)
        || (!supervisor.as_os_str().is_empty() && supervisor != selected_supervisor)
    {
        return Err("Native GuideLLM paths must match the installed checkout layout".into());
    }
    if [&selected_client, &selected_supervisor].iter().any(|path| {
        path.to_str()
            .is_none_or(|text| text.contains(['\t', '\n', '\r', '\0']))
    }) {
        return Err("Native GuideLLM installation paths must be single-line UTF-8".into());
    }
    let identity: Value = json::from_str_unique(&owner.read(&owner.repo.join(IDENTITY))?)
        .map_err(|e| e.to_string())?;
    let (Some(origin), Some(supervisor_id)) = (
        identity["origin"].as_str().filter(|text| !text.is_empty()),
        identity["supervisor"].as_str().filter(|text| !text.is_empty()),
    ) else {
        return Err("missing tracked Native GuideLLM identity (origin and supervisor)".into());
    };
    if identity.get("version").is_some() {
        return Err("the tracked Native GuideLLM identity names a version; the version that runs is measured from the managed distribution, not pinned".into());
    }
    owner.elf(&selected_supervisor)?;
    verify_venv(&owner, &venv, &selected_client)?;
    let version = verify_distribution(&owner, &venv, &selected_client, origin)?;
    if !requested.is_empty() && requested != version {
        return Err(format!(
            "requested Native GuideLLM version {requested} differs from the installed distribution {version} — stage the requested release into the managed venv first"
        ));
    }
    Ok(Installation {
        supervisor: selected_supervisor,
        client: selected_client,
        version,
        origin: origin.to_owned(),
        supervisor_id: supervisor_id.to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metadata_requires_single_header_before_body() {
        assert_eq!(
            header("Name: guidellm\nVersion: 0.7.3\n\nBody", "Version: "),
            Some("0.7.3")
        );
        assert_eq!(
            header("Version: 0.7.3\nVersion: 0.7.4\n", "Version: "),
            None
        );
        assert_eq!(
            header("Name: guidellm\n\nVersion: 0.7.3\n", "Version: "),
            None
        );
    }

    #[test]
    fn distribution_must_declare_and_record_the_managed_console() {
        let venv = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("guidellm-console-{}", std::process::id()));
        let site = venv.join("lib/python3.12/site-packages");
        let client = venv.join("bin/guidellm");
        fs::create_dir_all(&site).unwrap();
        fs::create_dir_all(client.parent().unwrap()).unwrap();
        fs::write(&client, b"fixture").unwrap();
        let entry = "[console_scripts]\nguidellm = guidellm.__main__:main\n";
        let record = "../../../bin/guidellm,sha256=fixture,7\n";
        assert!(owns_console(entry, record, &site, &client));
        assert!(!owns_console(
            "[gui_scripts]\nguidellm = module:main",
            record,
            &site,
            &client
        ));
        assert!(!owns_console(entry, "../../../bin/other,,", &site, &client));
        assert!(!owns_console(entry, record, &site, &venv.join("bin/other")));
        fs::remove_dir_all(venv).unwrap();
    }

    #[test]
    fn origin_checks_actual_installer_fields() {
        let url = "https://github.com/vllm-project/guidellm";
        let installed = agent_runtime_support::serde_json::json!({
            "url": url,
            "vcs_info": {"vcs":"git", "requested_revision":"v0.7.3", "commit_id":"0".repeat(40)}
        });
        assert!(verify_origin(&installed.to_string(), url, "0.7.3").is_ok());
        assert!(verify_origin(&installed.to_string(), url, "0.7.4").is_err());
        assert!(verify_origin(&installed.to_string(), "file:///fixture/guide", "0.7.3").is_err());
        assert!(verify_origin(r#"{"distribution": "guidellm", "origin": "https://github.com/vllm-project/guidellm"}"#, url, "0.7.3").is_err());
    }
}
