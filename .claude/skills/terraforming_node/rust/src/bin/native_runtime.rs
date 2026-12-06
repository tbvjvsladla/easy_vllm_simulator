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
    io::{self, Read, Write},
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
            require(
                meta.is_file() && meta.nlink() == 1,
                "unsafe Native library alias target",
            )?;
            let mut magic = [0; 4];
            fs::File::open(&target)?.read_exact(&mut magic)?;
            require(
                magic == *b"\x7fELF",
                "Native library alias target is not ELF",
            )?;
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

#[derive(Debug)]
enum RuntimeError {
    Usage(io::Error),
    Failure(io::Error),
}

impl std::fmt::Display for RuntimeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Usage(error) | Self::Failure(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for RuntimeError {}

impl From<io::Error> for RuntimeError {
    fn from(error: io::Error) -> Self {
        if error.kind() == io::ErrorKind::InvalidInput {
            Self::Usage(error)
        } else {
            Self::Failure(error)
        }
    }
}

impl RuntimeError {
    fn exit_code(&self) -> ExitCode {
        match self {
            Self::Usage(_) => ExitCode::from(2),
            Self::Failure(_) => ExitCode::FAILURE,
        }
    }
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.into())
}

fn require_input(condition: bool, message: impl Into<String>) -> io::Result<()> {
    if condition {
        Ok(())
    } else {
        Err(invalid(message))
    }
}

fn absolute_entry() -> io::Result<PathBuf> {
    let path = env::args_os()
        .next()
        .map(PathBuf::from)
        .ok_or_else(|| fail("missing argv[0]"))?;
    require_input(
        clean_absolute(&path) && env::current_exe()?.as_os_str() == path.as_os_str(),
        "invoke the exact absolute Native executable path",
    )?;
    elf(&path, None)?;
    Ok(path)
}

fn run() -> Result<ExitCode, RuntimeError> {
    let args: Vec<_> = env::args_os()
        .skip(1)
        .map(|arg| {
            arg.into_string()
                .map_err(|_| invalid("Native arguments must be UTF-8"))
        })
        .collect::<io::Result<_>>()?;
    if matches!(args.as_slice(), [help] if help == "--help") {
        io::stdout()
            .lock()
            .write_all(include_bytes!("native_runtime/usage.txt"))?;
        return Ok(ExitCode::SUCCESS);
    }
    validate_action(&args)?;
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
            .map_err(RuntimeError::from)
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
            .map_err(RuntimeError::from)
        }
        [action, root] if action == "seal" => {
            provision::seal(Path::new(root))?;
            Ok(ExitCode::SUCCESS)
        }
        _ => {
            let root = path
                .ancestors()
                .nth(Path::new(ENTRY).components().count())
                .filter(|root| root.join(ENTRY) == path)
                .ok_or_else(|| invalid("use the owner-installed absolute Native entrypoint"))?;
            let record = native_install::load_declaration(root)?;
            if record["topology"] == "multi" {
                return Ok(multi::dispatch(root, &record, &args)?);
            }
            native_install::validate_single(root, &record)?;
            verify_tree(root, false)?;
            source(root, text(&record, "revision")?, BRANCH)?;
            match args.as_slice() {
                [action] if action == "check" => Ok(ExitCode::SUCCESS),
                [action] if action == "describe" => {
                    writeln!(io::stdout().lock(), "{record}")?;
                    Ok(ExitCode::SUCCESS)
                }
                _ => Ok(route::dispatch(root, &record, &args)?.run(root)?),
            }
        }
    }
}

fn validate_action(args: &[String]) -> io::Result<()> {
    match args {
        [action, ..] if action == "provision-source" => require_input(
            matches!(args, [_, _, _, _, _, _] | [_, _, _, _, _, _, _])
                && args.get(6).is_none_or(|topology| topology == "multi"),
            "invalid Native provisioning arguments",
        ),
        [action, ..] if matches!(action.as_str(), "check" | "describe") => require_input(
            args.len() == 1,
            "unexpected Native check or describe argument",
        ),
        [action, ..] if action == "seal" => {
            require_input(args.len() == 2, "Native seal needs one root argument")
        }
        [action, ..]
            if matches!(
                action.as_str(),
                "up" | "down"
                    | "prepare-vllm"
                    | "multi-readiness"
                    | "report"
                    | "full"
                    | "sweep"
                    | "lite"
                    | "broad"
                    | "reply"
                    | "retain-lite"
                    | "successor"
            ) =>
        {
            Ok(())
        }
        _ => Err(invalid("invalid Native action; see --help")),
    }
}

fn main() -> ExitCode {
    // SAFETY: the single-threaded launcher sets the per-process mask before spawning anything.
    unsafe { libc::umask(0o077) };
    match run() {
        Ok(status) => status,
        Err(error) => {
            eprintln!("[native-runtime] {error}");
            error.exit_code()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{symlink, PermissionsExt};

    #[test]
    fn native_runtime_keeps_usage_and_integrity_failures_distinct() {
        for args in [vec![], vec!["seal".into()], vec!["unknown".into()]] {
            assert_eq!(
                RuntimeError::from(validate_action(&args).unwrap_err()).exit_code(),
                ExitCode::from(2)
            );
        }
        for error in [
            fail("unsafe source"),
            fail("stage alias escapes"),
            io::Error::from(io::ErrorKind::NotFound),
        ] {
            assert_eq!(RuntimeError::from(error).exit_code(), ExitCode::FAILURE);
        }
    }

    #[test]
    fn single_seal_tree_accepts_owned_soname_and_cuda_aliases() {
        let root = env::temp_dir().join(format!("single-stage-{}", std::process::id()));
        provision::private_dir(&root).unwrap();
        let stage = root.join(STAGE).join("runtime-lib");
        let lib = stage.join("lib");
        let cuda = stage.join("cuda/targets/aarch64-linux/lib");
        for leaf in [&lib, &cuda] {
            fs::create_dir_all(leaf).unwrap();
            for dir in leaf.ancestors().take_while(|dir| dir.starts_with(&root)) {
                fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).unwrap();
            }
        }
        provision::write_new(&lib.join("libtorch.so.2"), 0o600, b"\x7fELF").unwrap();
        provision::write_new(&cuda.join("libcudart.so.12"), 0o600, b"\x7fELF").unwrap();
        symlink("libtorch.so.2", lib.join("libtorch.so")).unwrap();
        symlink("targets/aarch64-linux/lib", stage.join("cuda/lib64")).unwrap();
        symlink("libcudart.so.12", cuda.join("libcudart.so")).unwrap();
        let accepted = check_tree(&root, &root.join(".claude/runtime"), false);
        symlink("../cuda/lib64/libcudart.so", lib.join("escape.so")).unwrap();
        let escaped = check_tree(&root, &root.join(".claude/runtime"), false);
        fs::remove_dir_all(&root).unwrap();
        accepted.unwrap();
        assert!(escaped
            .unwrap_err()
            .to_string()
            .contains("escapes its stage base"));
    }
}
