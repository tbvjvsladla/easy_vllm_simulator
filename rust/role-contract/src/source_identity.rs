//! Route native topology calls and reject explicitly requested legacy sources.

use std::os::unix::ffi::OsStrExt;
use std::path::Path;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Route {
    NativeCurrentSource,
    LegacySourceVariant { reason: String },
    Unmet { reason: String },
}

pub fn route(owner: Option<&[u8]>, root: Option<&[u8]>) -> Route {
    if let Some(owner) = owner {
        let path = Path::new(std::ffi::OsStr::from_bytes(owner));
        return match std::fs::metadata(path) {
            Ok(metadata) if metadata.is_file() => Route::LegacySourceVariant {
                reason: "topology_parity.py is retired".into(),
            },
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                Route::LegacySourceVariant {
                    reason: format!("the owner program cannot be inspected ({error})"),
                }
            }
            _ => Route::Unmet {
                reason: "the owner program named by the run does not exist".into(),
            },
        };
    }
    if let Some(root) = root {
        match campaign_launcher(root) {
            Ok(_) => {}
            Err(reason) => return Route::LegacySourceVariant { reason },
        }
    }
    Route::NativeCurrentSource
}

/// Return the native campaign owner if present. A checkout with only a retired owner cannot
/// be evaluated, while a checkout without a campaign owner may use the absent campaign leg.
pub(crate) fn campaign_launcher(root: &[u8]) -> Result<Option<Vec<u8>>, String> {
    let launcher = crate::campaign::join(root, crate::campaign::LAUNCHER_REL.as_bytes());
    if owner_exists(&launcher)? {
        return Ok(Some(launcher));
    }
    let legacy = crate::campaign::join(root, crate::campaign::MODULE_REL.as_bytes());
    if owner_exists(&legacy)? {
        return Err("campaign_init.py is retired; campaign_init.sh is required".into());
    }
    Ok(None)
}

fn owner_exists(path: &[u8]) -> Result<bool, String> {
    let path = Path::new(std::ffi::OsStr::from_bytes(path));
    match std::fs::metadata(path) {
        Ok(metadata) => Ok(metadata.is_file()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(format!("cannot inspect {} ({error})", path.display())),
    }
}
