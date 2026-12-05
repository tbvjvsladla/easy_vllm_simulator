//! The owners `classify_cell` asks instead of deciding: where the installed `adversarial-benchmark/scripts` tree is
//! (the original found it from `__file__`), the node-identity resolver `node_identity.sh`, and the multi-node
//! participation contract `node_role_contract.py`.
//!
//! **No rule of either owner is copied here.** [`Owners::resolve_self_node`] asks the native resolver of the
//! `role-contract` library (`role_contract::identity`) through the private helper program `node_identity_resolve`
//! (one child process, so the original's 60 s deadline, kill and reap stay real) and reports its failure text exactly as
//! the original reported `node_identity.sh --resolve --repo REPO`'s. No Bash, Python, grep or sed runs. The participation contract is
//! the single native definition of the policy, the `role-contract` library (see [`crate::role_bridge`]): the owner
//! FILE is only looked up (`isfile`), never read or executed, and [`Owners::open_role_contract`] returns a
//! [`NativeRole`] whose `load_yaml` and `evaluate_manifest` are that library's. The documents stay in the library's
//! native values. The classifier reads them lazily through [`Descriptor`]s - a scalar comes across as a typed value, a
//! list/tuple/dict as a handle into the shared document with its type and length - and asks only for what the original's
//! code touches (`doc.get("nodes")`, each node's `role`, `result["violations"]`, each violation's `code`). So
//! the YAML reader's diagnostics apply even if the classifier reads only a few fields.
//!
//! A check can install a stand-in role source ([`Owners::with_role_source`]), a stand-in resolver command
//! ([`Owners::with_stand_in_resolver_for_checks`]) or a helper path ([`Owners::with_identity_helper`]); production code
//! never does.
use crate::error::ErrorKind;

use crate::captured_process::command_repr;
use crate::cli::os_path_error;
use crate::guidellm::Failure;
use crate::ospath::native as ospath;
use crate::typed_wire::Argument;
use agent_runtime_support::encoding::decode_file_utf8;
use std::ffi::OsString;
use std::io::Read;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub use crate::role_bridge::{NativeRole, Node, RoleFailure, RoleSource};

/// Environment variable naming the installed `adversarial-benchmark/scripts` directory (the original's
/// `os.path.dirname(os.path.abspath(__file__))`). A launcher sets it to its own directory.
pub const SCRIPTS_DIR_ENV: &str = "CLASSIFY_CELL_SCRIPTS_DIR";
/// Environment variable naming the repository root; the scripts directory is derived from it when the explicit one is
/// not given (`<root>/.claude/skills/adversarial-benchmark/scripts`).
pub const SOURCE_ROOT_ENV: &str = "EASY_VLLM_SOURCE_ROOT";
/// The `subprocess.run(..., timeout=60)` of the original's resolver call.
pub const RESOLVER_TIMEOUT_SECONDS: u64 = 60;

const SCRIPTS_REL: [&str; 3] = [".claude/skills/adversarial-benchmark", "scripts", ""];

/// Where the owners are looked up. Cheap to build; nothing is read until an operation needs an owner.
#[derive(Clone, Debug)]
pub struct Owners {
    scripts_dir: Option<PathBuf>,
    timeout_seconds: u64,
    role_source: Option<Arc<dyn RoleSource>>,
    resolver: ResolverRun,
}

/// How the resolver is run. Production is always [`ResolverRun::Helper`]; the other two are check-only seams.
#[derive(Clone, Debug)]
enum ResolverRun {
    /// The private native helper next to this program, or at an explicit path (checks).
    Helper(Option<PathBuf>),
    /// CHECK-ONLY: run the owner path itself as `bash OWNER --resolve --repo REPO`, so a check can model any resolver
    /// behavior (exit codes, stderr lines, slowness) with a throwaway script. Never silently chosen.
    StandIn,
}

impl Owners {
    /// An explicit configuration (checks build several).
    pub fn new(scripts_dir: Option<PathBuf>) -> Self {
        Owners {
            scripts_dir,
            timeout_seconds: RESOLVER_TIMEOUT_SECONDS,
            role_source: None,
            resolver: ResolverRun::Helper(None),
        }
    }

    /// The configuration of this process: [`SCRIPTS_DIR_ENV`] (else the installed layout around the executable, else
    /// [`SOURCE_ROOT_ENV`]).
    pub fn from_environment() -> Self {
        let path = |name: &str| -> Option<PathBuf> {
            std::env::var_os(name)
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
        };
        let scripts_dir = path(SCRIPTS_DIR_ENV)
            .or_else(installed_scripts_dir)
            .or_else(|| {
                path(SOURCE_ROOT_ENV)
                    .map(|root| ospath::join_all(&root, &[SCRIPTS_REL[0], SCRIPTS_REL[1]]))
            });
        Owners::new(scripts_dir)
    }

    /// CHECK-ONLY seam: answers `load_yaml` / `evaluate_manifest` from `source` instead of the `role-contract`
    /// library, so a check can hand the classifier the crafted typed values the original's stand-in owners returned
    /// or the exceptions they raised. Production code (`from_environment`) never calls it.
    pub fn with_role_source(mut self, source: Arc<dyn RoleSource>) -> Self {
        self.role_source = Some(source);
        self
    }

    /// CHECK-ONLY seam: runs the owner path as a Bash stand-in (`bash OWNER --resolve --repo REPO`) instead of the native
    /// helper. The stand-in's text is whatever the check wrote; the native resolver is covered by its own checks.
    pub fn with_stand_in_resolver_for_checks(mut self) -> Self {
        self.resolver = ResolverRun::StandIn;
        self
    }

    /// CHECK-ONLY seam: the native helper program at `path` (a test binary is not next to the helper).
    pub fn with_identity_helper(mut self, path: PathBuf) -> Self {
        self.resolver = ResolverRun::Helper(Some(path));
        self
    }

    /// The same configuration with a different resolver timeout (checks only; the message still names the value).
    pub fn with_timeout_seconds(mut self, seconds: u64) -> Self {
        self.timeout_seconds = seconds;
        self
    }

    /// `os.path.dirname(os.path.abspath(__file__))` of the original.
    pub fn scripts_dir(&self) -> Result<PathBuf, Failure> {
        let Some(directory) = &self.scripts_dir else {
            return Err(Failure::ClassifyCellConfiguration(format!(
                    "the scripts directory the owners are looked up from is not configured; set {SCRIPTS_DIR_ENV} (the original derived it from its own file location)"
                )));
        };
        ospath::abspath(directory)
    }

    /// `_node_identity_resolver()`: the first existing of the owner copy and the delivered runtime copy.
    pub fn node_identity_resolver(&self) -> Result<Option<PathBuf>, Failure> {
        let here = self.scripts_dir()?;
        let candidates = [
            ospath::join_all(
                &here,
                &[
                    "..",
                    "..",
                    "terraforming_node",
                    "scripts",
                    "node_blackbox",
                    "node_identity.sh",
                ],
            ),
            ospath::join_all(
                &here,
                &[
                    "..",
                    "..",
                    "..",
                    "runtime",
                    "node_blackbox",
                    "node_identity.sh",
                ],
            ),
        ];
        Ok(candidates
            .into_iter()
            .find(|path| ospath::isfile(path))
            .map(|found| ospath::normpath(&found)))
    }

    /// The contract program of the original's `_node_role_contract()` (not yet checked for existence): its launcher
    /// `node_role_contract.sh` (the retired `node_role_contract.py` beside it may be absent; the role is native either way).
    pub fn role_contract_path(&self) -> Result<PathBuf, Failure> {
        let here = self.scripts_dir()?;
        Ok(ospath::join_all(
            &here,
            &[
                "..",
                "..",
                "terraforming_node",
                "scripts",
                "node_role_contract.sh",
            ],
        ))
    }

    /// `resolve_self_node(repo)`: the node id of the node this repository sits on and where that answer came from, or
    /// `None` and the reason. The resolver is run for real; its failure text is carried, not swallowed.
    pub fn resolve_self_node(
        &self,
        repo: &agent_runtime_support::json::wire::Record,
    ) -> Result<(Option<String>, String), Failure> {
        if !repo.is_truthy() {
            return Ok((None, String::from("repo 미지정")));
        }
        let Some(resolver) = self.node_identity_resolver()? else {
            return Ok((
                None,
                String::from(
                    "node_identity.sh 부재(terraforming_node/scripts/node_blackbox · .claude/runtime/node_blackbox)",
                ),
            ));
        };
        let repo = crate::campaign_record::CampaignField::Open(repo)
            .path()?
            .into_os_string();
        // The logical command of the original: the text of a timeout names it.
        let command = [
            OsString::from("bash"),
            resolver.clone().into_os_string(),
            OsString::from("--resolve"),
            OsString::from("--repo"),
            repo.clone(),
        ];
        let actual: Vec<OsString> = match &self.resolver {
            ResolverRun::StandIn => command.to_vec(),
            ResolverRun::Helper(explicit) => {
                let helper = explicit
                    .clone()
                    .or_else(installed_helper)
                    .filter(|path| path.is_file());
                let Some(helper) = helper else {
                    return Err(Failure::ClassifyCellConfiguration(format!(
                            "the native node-identity helper `{HELPER_NAME}` is not installed next to this program; build the package's normal binaries (it stands in for the original's `node_identity.sh --resolve`, nothing else is tried)"
                        )));
                };
                vec![
                    helper.into_os_string(),
                    OsString::from("--repo"),
                    repo.clone(),
                    OsString::from("--source-owner"),
                    resolver.clone().into_os_string(),
                ]
            }
        };
        let ran = match run_captured(&actual, Duration::from_secs(self.timeout_seconds))? {
            Ran::Finished(ran) => ran,
            Ran::SpawnFailed(error) if matches!(self.resolver, ResolverRun::Helper(_)) => {
                let mut why = format!(
                    "the native node-identity helper `{HELPER_NAME}` could not be started: "
                );
                why.push_str(&error);
                return Err(Failure::ClassifyCellConfiguration(why));
            }
            Ran::SpawnFailed(error) => {
                let mut why = String::from("node_identity.sh 실행 실패: ");
                why.push_str(&error);
                return Ok((None, why));
            }
            Ran::TimedOut => {
                let mut why = String::from("node_identity.sh 실행 실패: Command '");
                why.push_str(&command_repr(&command));
                why.push_str(&format!(
                    "' timed out after {} seconds",
                    self.timeout_seconds
                ));
                return Ok((None, why));
            }
        };
        let node = ran.stdout.trim();
        let acceptable = ran.code == 0 && crate::classify_cell::segment_text(node);
        if !acceptable {
            // `" / ".join(line.strip() for line in stderr.splitlines()[:2] if line.strip())`
            let why: Vec<&str> = splitlines(&ran.stderr)
                .into_iter()
                .take(2)
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .collect();
            let mut text = format!("node_identity.sh --resolve rc={}", ran.code);
            if !why.is_empty() {
                text.push_str(" — ");
                for (index, line) in why.iter().enumerate() {
                    if index > 0 {
                        text.push_str(" / ");
                    }
                    text.push_str(line);
                }
            }
            return Ok((None, text));
        }
        Ok((
            Some(node.to_owned()),
            String::from("node_identity.sh --resolve(self_role → 유일한 role: main)"),
        ))
    }

    /// `_node_role_contract()`: `None` when the owner file is absent (the original also read an owner whose top level
    /// raised as `None`; the file is not executed here, so that one case is a named limit, see `PORTING.md` D1), else the
    /// native role. A configuration failure is an error, never `None`.
    pub fn open_role_contract(&self) -> Result<Option<NativeRole>, Failure> {
        let path = self.role_contract_path()?;
        if !ospath::isfile(&path) {
            return Ok(None);
        }
        let role = match &self.role_source {
            Some(source) => NativeRole::new(source.clone()),
            None => NativeRole::fixed(),
        };
        Ok(Some(role))
    }
}

/// File name of the private helper program that answers the node-identity lookup.
pub const HELPER_NAME: &str = "node_identity_resolve";

/// The helper next to the running program (`.../target/<profile>/node_identity_resolve`; a test or bench binary under
/// `deps/` finds it one level up).
fn installed_helper() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    let near = dir.join(HELPER_NAME);
    if near.is_file() {
        return Some(near);
    }
    if dir.file_name().is_some_and(|name| name == "deps") {
        return Some(dir.parent()?.join(HELPER_NAME));
    }
    Some(near)
}

/// The installed layout of a native build: `.../adversarial-benchmark/rust/target/<profile>/<program>` finds
/// `.../adversarial-benchmark/scripts`.
fn installed_scripts_dir() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    for ancestor in exe.ancestors() {
        if ancestor.file_name().is_some_and(|name| name == "rust") {
            let scripts = ancestor.parent()?.join("scripts");
            if scripts.is_dir() {
                return Some(scripts);
            }
        }
    }
    None
}

// ── running the resolver ────────────────────────────────────────────────────────

struct Captured {
    code: i64,
    stdout: String,
    stderr: String,
}

enum Ran {
    Finished(Captured),
    /// `OSError` from starting the program; carries `str(exception)`.
    SpawnFailed(String),
    TimedOut,
}

/// `str.splitlines()`: lines end at `\n`, `\r`, `\r\n`, `\v`, `\f`, `\x1c`-`\x1e`, `\x85`, `\u2028` and `\u2029`.
fn splitlines(text: &str) -> Vec<&str> {
    let mut lines = Vec::new();
    let mut chars = text.char_indices().peekable();
    let mut start = 0;
    while let Some((at, ch)) = chars.next() {
        if matches!(
            ch,
            '\n' | '\r' | '\x0b' | '\x0c' | '\x1c'..='\x1e' | '\u{85}' | '\u{2028}' | '\u{2029}'
        ) {
            lines.push(&text[start..at]);
            start = at + ch.len_utf8();
            if ch == '\r' && chars.peek().is_some_and(|(_, next)| *next == '\n') {
                chars.next();
                start += 1;
            }
        }
    }
    if start < text.len() {
        lines.push(&text[start..]);
    }
    lines
}

/// `subprocess.run(command, capture_output=True, text=True, timeout=..., check=False)`.
fn run_captured(command: &[OsString], timeout: Duration) -> Result<Ran, Failure> {
    if command
        .iter()
        .any(|argument| argument.as_encoded_bytes().contains(&0))
    {
        return Err(Failure::builtin(
            ErrorKind::ValueError,
            "embedded null byte",
        ));
    }
    let (program, rest) = command.split_first().expect("a command has a program");
    let mut child = match Command::new(program)
        .args(rest)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(child) => child,
        Err(error) => {
            return Ok(Ran::SpawnFailed(os_path_error(&error, Path::new(program))));
        }
    };
    let drain = |mut pipe: Box<dyn Read + Send>| {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = pipe.read_to_end(&mut bytes);
            bytes
        })
    };
    let out_reader = drain(Box::new(child.stdout.take().expect("piped")));
    let err_reader = drain(Box::new(child.stderr.take().expect("piped")));
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if Instant::now() >= deadline => break None,
            Ok(None) => std::thread::sleep(Duration::from_millis(5)),
            Err(_) => break None,
        }
    };
    let Some(status) = status else {
        // As `subprocess.run`: kill, reap, raise. The pipes are not drained again (a grandchild that still holds them
        // must not hold this program up); the reader threads end on their own when the pipes close.
        let _ = child.kill();
        let _ = child.wait();
        drop((out_reader, err_reader));
        return Ok(Ran::TimedOut);
    };
    let out_bytes = out_reader.join().unwrap_or_default();
    let err_bytes = err_reader.join().unwrap_or_default();
    let decode = |bytes: &[u8]| -> Result<String, Failure> {
        decode_file_utf8(bytes)
            .map(std::borrow::Cow::into_owned)
            .map_err(|error| Failure::builtin(ErrorKind::UnicodeDecodeError, &error.to_string()))
    };
    let code = status
        .code()
        .map(i64::from)
        .or_else(|| status.signal().map(|signal| -i64::from(signal)))
        .unwrap_or(-1);
    Ok(Ran::Finished(Captured {
        code,
        stdout: decode(&out_bytes)?,
        stderr: decode(&err_bytes)?,
    }))
}

// ── the role-contract owner ─────────────────────────────────────────────────────

/// What an owner call returned, or the exception it raised.
pub type Raised<T> = Result<T, Failure>;

/// A value the role library holds, as far as the classifier has looked at it: a scalar is its value; a container is a
/// handle into the shared document with its type and length (so `isinstance`, truthiness and `len` need no content).
#[derive(Clone, Debug)]
pub enum Descriptor {
    Value(Argument),
    Container {
        node: Node,
        kind: &'static str,
        len: usize,
    },
}

impl Descriptor {
    /// `type(value).__name__`.
    pub fn type_name(&self) -> &'static str {
        match self {
            Descriptor::Value(value) => value.type_name(),
            Descriptor::Container { kind, .. } => kind,
        }
    }

    /// `isinstance(value, dict)`.
    pub fn is_dict(&self) -> bool {
        matches!(self, Descriptor::Container { kind: "dict", .. })
    }

    /// `bool(value)`.
    pub fn is_truthy(&self) -> bool {
        match self {
            Descriptor::Value(value) => value.is_truthy(),
            Descriptor::Container { len, .. } => *len > 0,
        }
    }

    /// A value of the same type with no content: for the places where Python only looks at the type (an error message,
    /// an unhashability check) and the content is never read.
    pub fn type_only(&self) -> Argument {
        match self {
            Descriptor::Value(value) => value.clone(),
            Descriptor::Container { kind: "list", .. } => Argument::List(Vec::new()),
            Descriptor::Container { kind: "tuple", .. } => Argument::Tuple(Vec::new()),
            Descriptor::Container { .. } => Argument::Dict(Vec::new()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn captured_text_has_universal_newlines() {
        let text = decode_file_utf8(b"a\r\nb\rc\n").unwrap();
        assert_eq!(text, "a\nb\nc\n");
    }
}
