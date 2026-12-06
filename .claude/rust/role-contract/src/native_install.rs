//! Terraforming's node-local Native installation binding, shared by the Native owners.
use crate::identity::{self, Profile};
use agent_runtime_support::{json, serde_json::Value, yaml};
use std::env;
use std::fs::{self, Metadata};
use std::io::{self, Read};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path};

pub const INSTALL: &str = ".claude/runtime/native";
pub const VLLM_PREPARATION: &str = ".claude/runtime/native/vllm";
pub const ENTRY: &str = ".claude/runtime/native/native_runtime";
pub const DECLARATION: &str = ".claude/runtime/native/install.json";
pub const MANIFEST: &str = "output/single/manifest.yaml";

pub fn fail(message: impl Into<String>) -> io::Error {
    io::Error::other(message.into())
}

pub fn require(condition: bool, message: impl Into<String>) -> io::Result<()> {
    if condition {
        Ok(())
    } else {
        Err(fail(message))
    }
}

fn uid() -> u32 {
    extern "C" {
        fn geteuid() -> u32;
    }
    // SAFETY: geteuid takes no arguments and has no preconditions.
    unsafe { geteuid() }
}

pub fn clean_absolute(path: &Path) -> bool {
    path.is_absolute()
        && path
            .components()
            .all(|part| matches!(part, Component::RootDir | Component::Normal(_)))
        && path
            .components()
            .collect::<std::path::PathBuf>()
            .as_os_str()
            == path.as_os_str()
}

pub fn metadata(path: &Path) -> io::Result<Metadata> {
    fs::symlink_metadata(path).map_err(|error| fail(format!("{}: {error}", path.display())))
}

pub fn safe_mode(path: &Path, meta: &Metadata, owner_required: bool) -> io::Result<()> {
    require(
        (meta.uid() == uid() || (!owner_required && meta.uid() == 0)) && meta.mode() & 0o7022 == 0,
        format!("unsafe Native ownership or mode: {}", path.display()),
    )
}

pub fn directories(path: &Path, owner_root: Option<&Path>) -> io::Result<()> {
    require(
        clean_absolute(path),
        format!("expected canonical absolute path: {}", path.display()),
    )?;
    let ancestors: Vec<_> = path.ancestors().collect();
    for dir in ancestors.into_iter().rev() {
        let meta = metadata(dir)?;
        require(
            meta.is_dir(),
            format!("unsafe Native directory: {}", dir.display()),
        )?;
        safe_mode(
            dir,
            &meta,
            owner_root.is_some_and(|root| dir.starts_with(root)),
        )?;
    }
    Ok(())
}

fn regular(path: &Path, owner_root: Option<&Path>) -> io::Result<Metadata> {
    require(
        clean_absolute(path),
        format!("expected canonical absolute file: {}", path.display()),
    )?;
    directories(
        path.parent().ok_or_else(|| fail("missing parent"))?,
        owner_root,
    )?;
    let meta = metadata(path)?;
    safe_mode(
        path,
        &meta,
        owner_root.is_some_and(|root| path.starts_with(root)),
    )?;
    require(
        meta.is_file(),
        format!("expected a regular file: {}", path.display()),
    )?;
    Ok(meta)
}

pub fn file(path: &Path, owner_root: Option<&Path>) -> io::Result<Metadata> {
    let meta = regular(path, owner_root)?;
    require(
        meta.nlink() == 1,
        format!("unexpected hard link: {}", path.display()),
    )?;
    Ok(meta)
}

pub fn elf(path: &Path, owner_root: Option<&Path>) -> io::Result<()> {
    let meta = regular(path, owner_root)?;
    let mut magic = [0; 4];
    fs::File::open(path)?.read_exact(&mut magic)?;
    require(
        meta.mode() & 0o100 != 0 && magic == *b"\x7fELF",
        format!("expected an executable ELF: {}", path.display()),
    )
}

pub fn private_root(root: &Path) -> io::Result<()> {
    directories(root, Some(root))?;
    require(
        metadata(root)?.mode() & 0o777 == 0o700,
        "Native root must be mode 0700",
    )
}

pub fn read_record(path: &Path, root: &Path) -> io::Result<Value> {
    let meta = file(path, Some(root))?;
    require(
        meta.mode() & 0o777 == 0o600 && meta.len() <= 16384,
        format!("expected a private Native declaration: {}", path.display()),
    )?;
    json::from_str_unique(&fs::read_to_string(path)?).map_err(|error| fail(error.to_string()))
}

pub fn installed_role(root: &Path) -> io::Result<(&'static str, String)> {
    let manifest = root.join(MANIFEST);
    file(&manifest, Some(root))?;
    let manifest =
        yaml::from_str(&fs::read_to_string(manifest)?).map_err(|error| fail(error.to_string()))?;
    require(
        manifest["topology"] == "single",
        "Native requires the installed Single manifest",
    )?;
    let role = match manifest.get("self_role") {
        None => "main",
        Some(role) if role == "main" => "main",
        Some(role) if role == "sub" => "sub",
        _ => return Err(fail("invalid installed Single role")),
    };
    let issuer = &manifest["terraforming"]["issued_by"];
    require(
        issuer == role || (role == "main" && issuer.is_null()),
        "installed Flag issuer disagrees with the Native node role",
    )?;
    let resolution = identity::resolve(root.as_os_str().as_bytes(), Profile::C);
    require(
        resolution.status == 0,
        "cannot resolve the installed local Native node",
    )?;
    let node = String::from_utf8(resolution.stdout).map_err(|error| fail(error.to_string()))?;
    let node = node.trim();
    require(
        node == role,
        "installed local node disagrees with the Native node role",
    )?;
    Ok((role, node.into()))
}

pub fn revision(value: &str) -> bool {
    value.len() == 40
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

pub fn text<'a>(doc: &'a Value, key: &str) -> io::Result<&'a str> {
    doc[key]
        .as_str()
        .ok_or_else(|| fail(format!("missing Native installation field: {key}")))
}

pub fn workspace(root: &Path, shared: &Path) -> io::Result<()> {
    require(
        clean_absolute(shared) && !root.starts_with(shared) && !shared.starts_with(root),
        "shared workspace and private Native root must be distinct canonical absolute paths",
    )
}

pub fn load_declaration(root: &Path) -> io::Result<Value> {
    private_root(root)?;
    elf(&root.join(ENTRY), Some(root))?;
    read_record(&root.join(DECLARATION), root)
}

pub fn load(root: &Path) -> io::Result<Value> {
    let declaration = load_declaration(root)?;
    validate_single(root, &declaration)?;
    Ok(declaration)
}

pub fn validate_single(root: &Path, declaration: &Value) -> io::Result<()> {
    let (role, node) = installed_role(root)?;
    let declared_root = Path::new(text(declaration, "root")?);
    workspace(root, Path::new(text(declaration, "workspace")?))?;
    require(
        declaration["schema_version"] == 1
            && declaration["topology"] == "single"
            && declared_root.as_os_str() == root.as_os_str()
            && declaration["role"] == role
            && declaration["node"] == node
            && revision(text(declaration, "revision")?),
        "foreign or invalid Native install declaration",
    )?;
    Ok(())
}

/// Reject a relocated or linked owner binary and a repository argument outside its installation.
pub fn require_owner(root: &Path, relative_executable: &str) -> io::Result<()> {
    load(root)?;
    let expected = root.join(relative_executable);
    elf(&expected, Some(root))?;
    require(
        env::current_exe()?.as_os_str() == expected.as_os_str(),
        "Native owner executable does not belong to the declared installation",
    )
}

/// Resolve the private Multi installation from the effective local login, independent of request data.
pub fn multi_owner() -> io::Result<(String, std::path::PathBuf)> {
    let account = fs::read_to_string("/etc/passwd")?;
    let user_id = uid();
    let mut owners = account.lines().filter_map(|line| {
        let mut fields = line.split(':');
        let name = fields.next()?;
        let id = fields.nth(1)?.parse::<u32>().ok()?;
        let home = Path::new(fields.nth(2)?);
        (id == user_id).then_some((name, home))
    });
    let (name, home) = owners
        .next()
        .ok_or_else(|| fail("missing local Native owner account"))?;
    require(
        owners.next().is_none()
            && !name.is_empty()
            && clean_absolute(home)
            && home.parent().is_some(),
        "invalid or ambiguous local Native owner account",
    )?;
    Ok((
        name.to_owned(),
        home.join(".local/share/easy-vllm/native-multi"),
    ))
}
