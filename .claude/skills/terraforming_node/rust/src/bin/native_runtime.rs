#[path = "native_runtime/multi.rs"]
mod multi;
#[path = "native_runtime/provision.rs"]
mod provision;
#[path = "native_runtime/report_attempt.rs"]
mod report_attempt;
#[path = "native_runtime/route.rs"]
mod route;

use agent_runtime_support::serde_json::Value;
use role_contract::native_install::{
    self, clean_absolute, directories, elf, fail, file, metadata, require, safe_mode, text, ENTRY,
    INSTALL, VLLM_PREPARATION as VLLM,
};
use std::{
    env, fs,
    io::{self, Read},
    os::unix::{
        fs::{FileTypeExt, MetadataExt},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Command, ExitCode, Stdio},
};

const B: &str = ".claude/skills/adversarial-benchmark";
const U: &str = ".claude/skills/upstream-version-watch";
const T: &str = ".claude/skills/terraforming_node";
const BRANCH: &str = "refs/heads/single-node";
const STAGE: &str = ".claude/runtime/native/wheelhouse";
const GUIDELLM: &str = ".claude/runtime/guidellm/venv";

fn command(program: impl AsRef<Path>) -> Command {
    let mut cmd = Command::new(program.as_ref());
    cmd.env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("LC_ALL", "C.UTF-8")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .env("GIT_OPTIONAL_LOCKS", "0");
    cmd
}

fn git(root: &Path) -> Command {
    let mut cmd = command("/usr/bin/git");
    cmd.current_dir(root);
    cmd
}

fn capture(cmd: &mut Command) -> io::Result<String> {
    let result = cmd.stdin(Stdio::null()).output()?;
    require(
        result.status.success(),
        format!(
            "{cmd:?}: {}",
            String::from_utf8_lossy(&result.stderr).trim()
        ),
    )?;
    String::from_utf8(result.stdout).map_err(|error| fail(error.to_string()))
}

fn source(root: &Path, revision: &str, branch: &str) -> io::Result<()> {
    directories(&root.join(".git"), Some(root))?;
    file(&root.join(".git/HEAD"), Some(root))?;
    require(
        root.join(".git/objects/info/alternates")
            .symlink_metadata()
            .is_err_and(|error| error.kind() == io::ErrorKind::NotFound),
        "Native source repository must own its Git objects",
    )?;
    require(
        capture(git(root).args(["symbolic-ref", "HEAD"]))?.trim() == branch
            && capture(git(root).args(["rev-parse", "--verify", "HEAD^{commit}"]))?.trim()
                == revision,
        "Native source branch or revision differs from the install declaration",
    )?;
    capture(git(root).args([
        "diff",
        "--no-ext-diff",
        "--no-textconv",
        "--quiet",
        "HEAD",
        "--",
    ]))?;
    Ok(())
}

fn venv_alias(root: &Path, path: &Path, venv: &Path) -> io::Result<()> {
    let target = fs::canonicalize(path)?;
    if path == venv.join("lib64") && target == venv.join("lib") {
        return directories(&target, Some(root));
    }
    let python = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("");
    require(
        path.parent() == Some(venv.join("bin").as_path())
            && (python == "python"
                || python == "python3"
                || python.strip_prefix("python3.").is_some_and(|minor| {
                    !minor.is_empty() && minor.bytes().all(|byte| byte.is_ascii_digit())
                }))
            && (target.starts_with(venv) || !target.starts_with(root)),
        format!("unsafe Native package alias: {}", path.display()),
    )?;
    elf(&target, Some(root))
}

fn stage_alias(root: &Path, link: &Path) -> io::Result<bool> {
    let libraries = root.join(STAGE).join("runtime-lib");
    for base in [libraries.join("lib"), libraries.join("cuda")] {
        if !link.starts_with(&base) {
            continue;
        }
        require(
            metadata(link)?.uid() == metadata(root)?.uid(),
            "foreign Native stage alias",
        )?;
        let target = fs::canonicalize(link)?;
        require(
            target.starts_with(&base),
            "Native library alias escapes its stage base",
        )?;
        let meta = metadata(&target)?;
        safe_mode(&target, &meta, true)?;
        if !meta.is_dir() {
            require(meta.is_file() && meta.nlink() == 1, "unsafe Native library alias target")?;
            let mut magic = [0; 4];
            fs::File::open(&target)?.read_exact(&mut magic)?;
            require(magic == *b"\x7fELF", "Native library alias target is not ELF")?;
        }
        return Ok(true);
    }
    Ok(false)
}

fn check_tree(root: &Path, path: &Path, multi: bool) -> io::Result<()> {
    let meta = metadata(path)?;
    safe_mode(path, &meta, true)?;
    let relative = path
        .strip_prefix(root)
        .map_err(|error| fail(error.to_string()))?;
    if meta.is_symlink() {
        // Symlink permission bits are not meaningful. The owner and the target are checked separately.
        return Err(fail(format!(
            "unexpected Native symlink: {}",
            path.display()
        )));
    }
    if meta.is_dir() {
        for entry in fs::read_dir(path)? {
            let entry = entry?;
            let child = entry.path();
            if relative.starts_with(".claude/skills") || relative.starts_with(".claude/rust") {
                if path.file_name().is_some_and(|name| name == "target")
                    && entry.file_name() != "release"
                {
                    continue;
                }
                if path.ends_with("target/release") && entry.file_type()?.is_dir() {
                    continue;
                }
            }
            if entry.file_type()?.is_symlink() {
                if stage_alias(root, &child)? || (multi && multi::package_alias(root, &child)?) {
                    continue;
                }
                if let Some(venv) = [root.join(VLLM).join("venv"), root.join(GUIDELLM)]
                    .into_iter()
                    .find(|venv| child.starts_with(venv))
                {
                    // Compare ownership against the known owner directory without trusting link mode.
                    require(
                        metadata(&child)?.uid() == metadata(root)?.uid(),
                        format!("foreign Native package alias: {}", child.display()),
                    )?;
                    venv_alias(root, &child, &venv)?;
                    continue;
                }
            }
            check_tree(root, &child, multi)?;
        }
        return Ok(());
    }
    let cargo_product = path
        .parent()
        .is_some_and(|parent| parent.ends_with("target/release"));
    require(
        (meta.is_file() && (cargo_product || meta.nlink() == 1))
            || (meta.file_type().is_socket()
                && relative.starts_with(".claude/runtime/native-serving/single")
                && path
                    .file_name()
                    .is_some_and(|name| name == "admission.sock")),
        format!("unsafe Native file type or hard link: {}", path.display()),
    )
}

fn verify_tree(root: &Path, multi: bool) -> io::Result<()> {
    for directory in [
        ".git",
        ".claude/skills",
        ".claude/rust",
        ".claude/policies",
        ".claude/runtime",
        "campaigns",
        "output",
        "docs",
    ] {
        let path = root.join(directory);
        directories(&path, Some(root))?;
        check_tree(root, &path, multi)?;
    }
    require(
        !root
            .join(if multi {
                native_install::MANIFEST
            } else {
                multi::MANIFEST
            })
            .exists(),
        if multi {
            "a Multi Native installation cannot contain a Single manifest"
        } else {
            "a Single Native installation cannot contain a Multi manifest"
        },
    )?;
    file(&root.join("campaigns/ACTIVE"), Some(root))?;
    Ok(())
}

fn absolute_entry() -> io::Result<PathBuf> {
    let path = env::args_os()
        .next()
        .map(PathBuf::from)
        .ok_or_else(|| fail("missing argv[0]"))?;
    require(
        clean_absolute(&path) && env::current_exe()?.as_os_str() == path.as_os_str(),
        "invoke the exact absolute Native executable path",
    )?;
    elf(&path, None)?;
    Ok(path)
}

fn run() -> io::Result<ExitCode> {
    let args: Vec<_> = env::args_os()
        .skip(1)
        .map(|arg| {
            arg.into_string()
                .map_err(|_| fail("Native arguments must be UTF-8"))
        })
        .collect::<io::Result<_>>()?;
    if matches!(args.as_slice(), [help] if help == "--help") {
        print!("{}", include_str!("native_runtime/usage.txt"));
        return Ok(ExitCode::SUCCESS);
    }
    let path = absolute_entry()?;
    match args.as_slice() {
        [action, root, bundle, revision, workspace, role] if action == "provision-source" => {
            provision::prepare(
                Path::new(root),
                Path::new(bundle),
                revision,
                Path::new(workspace),
                role,
                false,
            )
            .map(|()| ExitCode::SUCCESS)
        }
        [action, root, bundle, revision, workspace, role, topology]
            if action == "provision-source" && topology == "multi" =>
        {
            provision::prepare(
                Path::new(root),
                Path::new(bundle),
                revision,
                Path::new(workspace),
                role,
                true,
            )
            .map(|()| ExitCode::SUCCESS)
        }
        [action, root] if action == "seal" => {
            provision::seal(Path::new(root)).map(|()| ExitCode::SUCCESS)
        }
        _ => {
            let root = path
                .ancestors()
                .nth(Path::new(ENTRY).components().count())
                .filter(|root| root.join(ENTRY) == path)
                .ok_or_else(|| fail("use the owner-installed absolute Native entrypoint"))?;
            let record = native_install::load_declaration(root)?;
            if record["topology"] == "multi" {
                return multi::dispatch(root, &record, &args);
            }
            native_install::validate_single(root, &record)?;
            verify_tree(root, false)?;
            source(root, text(&record, "revision")?, BRANCH)?;
            match args.as_slice() {
                [action] if action == "check" => Ok(ExitCode::SUCCESS),
                [action] if action == "describe" => {
                    println!("{record}");
                    Ok(ExitCode::SUCCESS)
                }
                _ => route::dispatch(root, &record, &args)?.run(root),
            }
        }
    }
}

fn main() -> ExitCode {
    // SAFETY: the single-threaded launcher sets the per-process mask before spawning anything.
    unsafe { libc::umask(0o077) };
    match run() {
        Ok(status) => status,
        Err(error) => {
            eprintln!("[native-runtime] {error}");
            ExitCode::from(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn single_seal_tree_accepts_owned_soname_and_cuda_aliases() {
        let root = env::temp_dir().join(format!("single-stage-{}", std::process::id()));
        provision::private_dir(&root).unwrap();
        let stage = root.join(STAGE).join("runtime-lib");
        let lib = stage.join("lib");
        let cuda = stage.join("cuda/targets/aarch64-linux/lib");
        fs::create_dir_all(&lib).unwrap();
        fs::create_dir_all(&cuda).unwrap();
        fs::write(lib.join("libtorch.so.2"), b"\x7fELF").unwrap();
        fs::write(cuda.join("libcudart.so.12"), b"\x7fELF").unwrap();
        symlink("libtorch.so.2", lib.join("libtorch.so")).unwrap();
        symlink("targets/aarch64-linux/lib", stage.join("cuda/lib64")).unwrap();
        symlink("libcudart.so.12", cuda.join("libcudart.so")).unwrap();
        let accepted = check_tree(&root, &root.join(".claude/runtime"), false);
        symlink("../cuda/lib64/libcudart.so", lib.join("escape.so")).unwrap();
        let escaped = check_tree(&root, &root.join(".claude/runtime"), false);
        fs::remove_dir_all(&root).unwrap();
        accepted.unwrap();
        assert!(escaped.unwrap_err().to_string().contains("escapes its stage base"));
    }
}
