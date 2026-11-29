use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// An explicit override, or the fixture located relative to the package being tested.
pub fn required_path(
    name: &str,
    override_path: Option<OsString>,
    cargo_path: impl AsRef<Path>,
    valid: fn(&Path) -> bool,
) -> PathBuf {
    let path = override_path.map_or_else(
        || Path::new(env!("CARGO_MANIFEST_DIR")).join(cargo_path),
        PathBuf::from,
    );
    assert!(!path.as_os_str().is_empty(), "NOT_RUN: {name} is empty");
    let path = path
        .canonicalize()
        .unwrap_or_else(|error| panic!("NOT_RUN: {name} ({}): {error}", path.display()));
    assert!(valid(&path), "NOT_RUN: invalid {name} fixture: {}", path.display());
    path
}
