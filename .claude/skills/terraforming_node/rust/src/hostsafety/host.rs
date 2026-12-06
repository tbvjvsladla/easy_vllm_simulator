//! The host a `bb_host` command reads and writes.
//!
//! * File system root: `/` (the live host) or a staging directory given with `--root DIR` (a chroot or an image being
//!   prepared). Every absolute path the commands touch (`/etc`, `/usr/local/sbin`, `/proc`, `/sys`, `/boot`, `/run`,
//!   `/var`, `/dev`) is read and written under that root.
//! * Privilege: on the live host `--apply` needs euid 0. On a staging root it needs the root directory to be writable
//!   by the caller instead (nothing outside it is written by this program).
//! * External programs (`systemctl`, `visudo`, `apt-get`, `sysctl`, `docker`, …) are looked up on `PATH` and run as
//!   found, with standard input closed. On a staging root the caller decides what is on `PATH`.
//! * Waits (`sleep` of the original scripts while a unit starts) happen on the live host only.
use std::ffi::CString;
use std::fs::{File, Metadata, Permissions};
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[path = "dirfd.rs"]
pub(super) mod dirfd;

/// What an external program returned. `code` is -1 when it could not be started or was ended by a signal.
pub struct Out {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

impl Out {
    pub fn ok(&self) -> bool {
        self.code == 0
    }
}

pub struct Host {
    pub root: PathBuf,
    pub staged: bool,
}

impl Host {
    pub fn new(root: &Path) -> Host {
        let staged = root != Path::new("/");
        Host {
            root: root.to_path_buf(),
            staged,
        }
    }

    /// The place of an absolute host path under the root.
    pub fn p(&self, abs: &str) -> PathBuf {
        if self.staged {
            self.root.join(abs.trim_start_matches('/'))
        } else {
            PathBuf::from(abs)
        }
    }

    /// `--apply` may write: euid 0 on the live host, a writable root directory when staged.
    pub fn privileged(&self) -> bool {
        if self.staged {
            let Ok(c) = CString::new(self.root.as_os_str().as_bytes()) else {
                return false;
            };
            // SAFETY: `c` is a valid NUL-terminated path for the duration of the call.
            unsafe { libc::access(c.as_ptr(), libc::W_OK) == 0 }
        } else {
            // SAFETY: geteuid has no preconditions.
            unsafe { libc::geteuid() == 0 }
        }
    }

    /// The live-host waits of the original scripts; none on a staging root.
    pub fn pause(&self, secs: u64) {
        if !self.staged {
            std::thread::sleep(std::time::Duration::from_secs(secs));
        }
    }

    /// Runs `argv` (program looked up on `PATH`), stdin closed, output captured.
    pub fn run(&self, argv: &[&str]) -> Out {
        match Command::new(argv[0])
            .args(&argv[1..])
            .stdin(Stdio::null())
            .output()
        {
            Ok(o) => Out {
                code: o.status.code().unwrap_or(-1),
                stdout: String::from_utf8_lossy(&o.stdout).into_owned(),
                stderr: String::from_utf8_lossy(&o.stderr).into_owned(),
            },
            Err(e) => Out {
                code: -1,
                stdout: String::new(),
                stderr: format!("{}: {e}", argv[0]),
            },
        }
    }

    /// `command -v NAME`: the first executable `NAME` on `PATH`.
    pub fn which(&self, name: &str) -> Option<PathBuf> {
        let path = std::env::var_os("PATH")?;
        std::env::split_paths(&path)
            .map(|d| d.join(name))
            .find(|f| {
                std::fs::metadata(f)
                    .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
                    .unwrap_or(false)
            })
    }

    /// `$(cat FILE 2>/dev/null)`: the content without trailing newlines, `None` when unreadable.
    pub fn read_trim(&self, abs: &str) -> Option<String> {
        std::fs::read(self.p(abs)).ok().map(|b| {
            String::from_utf8_lossy(&b)
                .trim_end_matches('\n')
                .to_string()
        })
    }

    pub fn read(&self, abs: &str) -> Option<String> {
        std::fs::read(self.p(abs))
            .ok()
            .map(|b| String::from_utf8_lossy(&b).into_owned())
    }

    pub fn exists(&self, abs: &str) -> bool {
        std::fs::symlink_metadata(self.p(abs)).is_ok()
    }

    pub fn is_file(&self, abs: &str) -> bool {
        self.p(abs).is_file()
    }

    pub fn is_dir(&self, abs: &str) -> bool {
        self.p(abs).is_dir()
    }

    /// Writes `body` to `abs` (parents created) with `mode`; the file is replaced, not truncated in place.
    pub fn write(&self, abs: &str, body: &str, mode: u32) -> std::io::Result<()> {
        self.place(&self.p(abs), body.as_bytes(), mode)
    }

    /// `install -m MODE SRC DST`: a byte copy of `src` placed at `abs` (a new inode, so a running executable at the
    /// destination is not written into).
    pub fn install_file(&self, src: &Path, abs: &str, mode: u32) -> std::io::Result<()> {
        let bytes = std::fs::read(src)?;
        self.place(&self.p(abs), &bytes, mode)
    }

    /// Retains the source mode, refuses a destination symlink and returns the bytes for backup verification.
    pub(super) fn backup_file(&self, src: &str, dst: &str) -> std::io::Result<Vec<u8>> {
        let mut source = std::fs::File::open(self.p(src))?;
        let permissions = source.metadata()?.permissions();
        let mut bytes = Vec::new();
        source.read_to_end(&mut bytes)?;

        // Tighten an existing backup's permissions before writing any source bytes.
        let mut backup = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .mode(permissions.mode())
            .custom_flags(libc::O_NOFOLLOW)
            .open(self.p(dst))?;
        backup.set_permissions(permissions)?;
        backup.write_all(&bytes)?;
        backup.set_len(bytes.len() as u64)?;
        Ok(bytes)
    }

    fn place(&self, dst: &Path, bytes: &[u8], mode: u32) -> std::io::Result<()> {
        if let Some(parent) = dst.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let name = dst
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let tmp = dst.with_file_name(format!(".{name}.bb-host-{}", std::process::id()));
        let result = (|| {
            let mut f = std::fs::File::create(&tmp)?;
            f.write_all(bytes)?;
            f.sync_all()?;
            std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(mode))?;
            std::fs::rename(&tmp, dst)
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        result
    }

    /// `install -d -m MODE [-o USER -g USER] DIR`.
    pub fn mkdir(&self, abs: &str, mode: u32, owner: Option<&str>) -> std::io::Result<()> {
        let d = self.p(abs);
        if let Some(user) = owner {
            let dir = dirfd::readable_dir(&dirfd::open_dir(&d, true)?)?;
            dir.set_permissions(Permissions::from_mode(mode))?;
            let (uid, gid) = ownership_ids(user)?;
            return std::os::unix::fs::fchown(&dir, Some(uid), Some(gid));
        }
        std::fs::create_dir_all(&d)?;
        std::fs::set_permissions(&d, Permissions::from_mode(mode))
    }

    pub fn remove(&self, abs: &str) -> std::io::Result<()> {
        match std::fs::remove_file(self.p(abs)) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            other => other,
        }
    }

    /// The octal mode of `abs` as `stat -c %a` prints it.
    pub fn mode(&self, abs: &str) -> Option<String> {
        std::fs::metadata(self.p(abs))
            .ok()
            .map(|m| format!("{:o}", m.permissions().mode() & 0o7777))
    }
}

/// The uid and gid of a user name.
pub fn user_ids(user: &str) -> Option<(u32, u32)> {
    let c = CString::new(user).ok()?;
    // SAFETY: getpwnam reads a static entry; the fields are copied out before any other passwd call.
    unsafe {
        let pw = libc::getpwnam(c.as_ptr());
        if pw.is_null() {
            None
        } else {
            Some(((*pw).pw_uid, (*pw).pw_gid))
        }
    }
}

/// The user name owning the entry itself (`stat -c %U`).
pub fn owner_name(path: &Path) -> Option<String> {
    let uid = dirfd::open_entry(path).ok()?.metadata().ok()?.uid();
    // SAFETY: getpwuid reads a static entry; the name is copied out at once.
    unsafe {
        let pw = libc::getpwuid(uid);
        if pw.is_null() {
            Some(uid.to_string())
        } else {
            Some(
                std::ffi::CStr::from_ptr((*pw).pw_name)
                    .to_string_lossy()
                    .into_owned(),
            )
        }
    }
}

fn ownership_ids(user: &str) -> io::Result<(u32, u32)> {
    user_ids(user)
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, format!("unknown user {user}")))
}

fn chown_entry(entry: &File, metadata: &Metadata, (uid, gid): (u32, u32)) -> io::Result<()> {
    if !metadata.is_dir() && metadata.nlink() > 1 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "refusing ownership change on a multiply linked entry",
        ));
    }
    // SAFETY: AT_EMPTY_PATH operates on the live descriptor. O_PATH and O_NOFOLLOW pin a symlink itself.
    let rc = unsafe {
        libc::fchownat(
            entry.as_raw_fd(),
            c"".as_ptr(),
            uid,
            gid,
            libc::AT_EMPTY_PATH | libc::AT_SYMLINK_NOFOLLOW,
        )
    };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// `chown -h USER:USER PATH` (the user's own group).
pub fn chown(path: &Path, user: &str) -> io::Result<()> {
    let ids = ownership_ids(user)?;
    let entry = dirfd::open_entry(path)?;
    chown_entry(&entry, &entry.metadata()?, ids)
}

/// `chown -R -P USER:USER DIR`. Each lookup, ownership change and descent uses pinned descriptors.
pub fn chown_tree(path: &Path, user: &str) -> io::Result<()> {
    let ids = ownership_ids(user)?;
    let mut errors = Vec::new();
    chown_subtree(dirfd::open_entry(path), path, ids, &mut errors);
    if let Some((_, first)) = errors.first() {
        let details = errors
            .iter()
            .map(|(path, e)| format!("{}: {e}", path.display()))
            .collect::<Vec<_>>();
        return Err(io::Error::new(first.kind(), details.join("; ")));
    }
    Ok(())
}

fn chown_subtree(
    entry: io::Result<File>,
    path: &Path,
    ids: (u32, u32),
    errors: &mut Vec<(PathBuf, io::Error)>,
) {
    let result = (|| {
        let entry = entry?;
        let metadata = entry.metadata()?;
        if let Err(e) = chown_entry(&entry, &metadata, ids) {
            errors.push((path.to_path_buf(), e));
        }
        if metadata.is_dir() {
            let mut children = dirfd::DirEntries::open(&entry)?;
            while let Some(name) = children.next()? {
                let child = dirfd::open_at(&entry, &name, libc::O_PATH, 0);
                chown_subtree(child, &path.join(name), ids, errors);
            }
        }
        Ok(())
    })();
    if let Err(e) = result {
        errors.push((path.to_path_buf(), e));
    }
}

/// `${SUDO_USER:-$(id -un)}`.
pub fn invoking_user() -> String {
    if let Some(u) = std::env::var("SUDO_USER").ok().filter(|u| !u.is_empty()) {
        return u;
    }
    // SAFETY: getpwuid reads a static entry; the name is copied out at once.
    unsafe {
        let pw = libc::getpwuid(libc::getuid());
        if pw.is_null() {
            libc::getuid().to_string()
        } else {
            std::ffi::CStr::from_ptr((*pw).pw_name)
                .to_string_lossy()
                .into_owned()
        }
    }
}

/// The repository root above `start`: the first ancestor holding both `.claude/` and `docs/` (the delivery depth of a
/// Sub differs from the main checkout, so no fixed relative depth is used).
pub fn find_repo(start: &Path) -> Option<PathBuf> {
    let mut d = start.to_path_buf();
    loop {
        if d.join(".claude").is_dir() && d.join("docs").is_dir() {
            return Some(d);
        }
        if !d.pop() || d.as_os_str().is_empty() || d == Path::new("/") {
            return None;
        }
    }
}

/// `grep -qi microsoft /proc/sys/kernel/osrelease`: a WSL kernel.
pub fn is_wsl(host: &Host) -> bool {
    host.read("/proc/sys/kernel/osrelease")
        .is_some_and(|s| s.to_lowercase().contains("microsoft"))
}

/// The platform precondition both installers share: PID 1 must be systemd (`/run/systemd/system`, sd_booted(3)).
/// Returns the refusal hint when it is not.
pub fn systemd_hint(host: &Host) -> Option<&'static str> {
    if host.is_dir("/run/systemd/system") {
        return None;
    }
    Some(if is_wsl(host) {
        "WSL2: /etc/wsl.conf 에 [boot] systemd=true 를 넣고 Windows 에서 'wsl --shutdown' 뒤 다시 연다"
    } else {
        "systemd 로 부팅된 호스트에서 실행한다(컨테이너 안 실행 ✗)"
    })
}
