//! File and YAML diagnostics for the native role CLI.

use crate::py_errors::strerror;
use agent_runtime_support::encoding::surrogateescaped;
use agent_runtime_support::repr_text::exact::repr_code_points;
use role_contract::load::LoadFailure;
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;

pub(crate) fn load_message(
    failure: LoadFailure<PathBuf>,
) -> Result<String, (&'static str, String)> {
    match failure {
        LoadFailure::EmbeddedNull => Ok("embedded null byte".to_owned()),
        LoadFailure::Os { error, filename } => {
            let name = repr_code_points(surrogateescaped(filename.as_os_str().as_bytes()), 0);
            let errno = error
                .raw_os_error()
                .ok_or_else(|| ("open_failure", error.to_string()))?;
            Ok(format!("[Errno {errno}] {}: {name}", strerror(errno)))
        }
        LoadFailure::Yaml(error) => Ok(error.to_string()),
    }
}
