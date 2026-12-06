//! Directory-relative lookups for host-safety mutations. Each path component is opened without following links.
use std::ffi::{CStr, CString, OsStr, OsString};
use std::fs::File;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, IntoRawFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path};

const DIRECTORY: libc::c_int = libc::O_PATH | libc::O_DIRECTORY;

fn c_name(name: &OsStr) -> io::Result<CString> {
    CString::new(name.as_bytes()).map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))
}

fn open(dir: RawFd, name: &CStr, flags: libc::c_int, mode: libc::mode_t) -> io::Result<File> {
    // SAFETY: name is NUL-terminated; openat returns a new descriptor on success.
    let fd = unsafe {
        libc::openat(
            dir,
            name.as_ptr(),
            flags | libc::O_CLOEXEC | libc::O_NOFOLLOW,
            mode,
        )
    };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: fd is newly opened and owned by the caller.
    Ok(unsafe { File::from_raw_fd(fd) })
}

pub(in crate::hostsafety) fn open_at(
    dir: &File,
    name: &OsStr,
    flags: libc::c_int,
    mode: libc::mode_t,
) -> io::Result<File> {
    open(dir.as_raw_fd(), &c_name(name)?, flags, mode)
}

pub(in crate::hostsafety) fn open_dir(path: &Path, create: bool) -> io::Result<File> {
    let base = if path.is_absolute() { c"/" } else { c"." };
    let mut dir = open(libc::AT_FDCWD, base, DIRECTORY, 0)?;
    for component in path.components() {
        if matches!(component, Component::RootDir | Component::CurDir) {
            continue;
        }
        let name = c_name(component.as_os_str())?;
        let fd = dir.as_raw_fd();
        let next = open(fd, &name, DIRECTORY, 0);
        dir = match next {
            Err(e) if create && e.kind() == io::ErrorKind::NotFound => {
                // SAFETY: fd is a live directory descriptor and name is a single NUL-terminated component.
                if unsafe { libc::mkdirat(fd, name.as_ptr(), 0o777) } != 0 {
                    let e = io::Error::last_os_error();
                    if e.kind() != io::ErrorKind::AlreadyExists {
                        return Err(e);
                    }
                }
                open(fd, &name, DIRECTORY, 0)?
            }
            other => other?,
        };
    }
    Ok(dir)
}

pub(super) fn open_entry(path: &Path) -> io::Result<File> {
    match (path.parent(), path.file_name()) {
        (Some(parent), Some(name)) => open_at(&open_dir(parent, false)?, name, libc::O_PATH, 0),
        _ if !path.as_os_str().is_empty() => open_dir(path, false),
        _ => Err(io::Error::from(io::ErrorKind::NotFound)),
    }
}

pub(super) fn readable_dir(dir: &File) -> io::Result<File> {
    open_at(dir, OsStr::new("."), libc::O_RDONLY | libc::O_DIRECTORY, 0)
}

pub(super) struct DirEntries(*mut libc::DIR);

impl DirEntries {
    pub(super) fn open(dir: &File) -> io::Result<Self> {
        let dir = readable_dir(dir)?;
        // SAFETY: fdopendir takes ownership of the open directory descriptor only on success.
        let stream = unsafe { libc::fdopendir(dir.as_raw_fd()) };
        if stream.is_null() {
            return Err(io::Error::last_os_error());
        }
        let _ = dir.into_raw_fd();
        Ok(Self(stream))
    }

    pub(super) fn next(&mut self) -> io::Result<Option<OsString>> {
        loop {
            // SAFETY: the stream is live and exclusively borrowed. readdir's name is valid until the next call.
            unsafe {
                let errno = libc::__errno_location();
                *errno = 0;
                let entry = libc::readdir(self.0);
                if entry.is_null() {
                    return if *errno == 0 {
                        Ok(None)
                    } else {
                        Err(io::Error::from_raw_os_error(*errno))
                    };
                }
                let name = CStr::from_ptr((*entry).d_name.as_ptr());
                if !matches!(name.to_bytes(), b"." | b"..") {
                    return Ok(Some(OsStr::from_bytes(name.to_bytes()).to_owned()));
                }
            }
        }
    }
}

impl Drop for DirEntries {
    fn drop(&mut self) {
        // SAFETY: the stream is owned by self and closed once, together with its descriptor.
        unsafe { libc::closedir(self.0) };
    }
}
