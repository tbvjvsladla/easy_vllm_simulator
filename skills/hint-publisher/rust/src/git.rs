//! Running git.

use std::path::Path;
use std::process::{Command, Output};

use crate::{fail, Result};

/// Name of the variable a token is taken from.
pub const TOKEN_KEY: &str = "GITHUB_TOKEN";
/// The file that may hold it, relative to the repository.
pub const TOKEN_ENV_FILE_REL: &str = "envs/.env";
const CHILD_TOKEN: &str = "HINT_PUSH_TOKEN";

/// One repository, with the credential git children need for https remotes.
#[derive(Clone)]
pub struct Git<'a> {
    pub dir: &'a Path,
    token: Option<String>,
}

impl<'a> Git<'a> {
    pub fn new(dir: &'a Path) -> Self {
        Self { dir, token: None }
    }

    /// Uses the token of `workspace` when `remote` is a GitHub https URL; no other host receives it.
    pub fn authenticated(dir: &'a Path, workspace: &Path, remote: &str) -> Self {
        let mut git = Self::new(dir);
        let url = git
            .try_out(&["remote", "get-url", "--push", remote])
            .unwrap_or_else(|| remote.to_owned());
        // GitHub over https: the scheme and the host name both have to match.
        let https = url
            .strip_prefix("https://")
            .is_some_and(|rest| rest.split('/').next() == Some("github.com"));
        if https {
            git.token = std::env::var(TOKEN_KEY)
                .ok()
                .filter(|t| !t.is_empty())
                .or_else(|| env_value(workspace, TOKEN_KEY));
        }
        git
    }

    fn command(&self, args: &[&str], envs: &[(&str, &str)]) -> Command {
        let mut command = Command::new("git");
        command
            .arg("-C")
            .arg(self.dir)
            .env("GIT_TERMINAL_PROMPT", "0");
        if let Some(token) = &self.token {
            let helper = format!(
                "credential.helper=!f() {{ test \"$1\" = get || exit 0; echo username=x-access-token; echo \"password=${CHILD_TOKEN}\"; }}; f"
            );
            command
                .args(["-c", "credential.helper=", "-c", &helper])
                .env(CHILD_TOKEN, token);
        }
        command.args(args).envs(envs.iter().copied());
        command
    }

    /// Runs git and returns its output whatever the exit code.
    ///
    /// # Errors
    /// When git cannot be started.
    pub fn run(&self, args: &[&str], envs: &[(&str, &str)]) -> Result<Output> {
        match self.command(args, envs).output() {
            Ok(output) => Ok(output),
            Err(e) => fail(format!("git을 실행하지 못했습니다: {e}")),
        }
    }

    /// Trimmed standard output of a command that must succeed.
    ///
    /// # Errors
    /// When git fails; the token is masked in the message.
    pub fn out_with(&self, args: &[&str], envs: &[(&str, &str)]) -> Result<String> {
        let output = self.run(args, envs)?;
        if output.status.success() {
            return Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned());
        }
        let mut stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        if let Some(token) = &self.token {
            stderr = stderr.replace(token.as_str(), "***");
        }
        fail(format!(
            "git {} 실패: {stderr}",
            args.first().unwrap_or(&"")
        ))
    }

    /// [`Git::out_with`] without extra variables.
    ///
    /// # Errors
    /// When git fails.
    pub fn out(&self, args: &[&str]) -> Result<String> {
        self.out_with(args, &[])
    }

    /// Output of a successful command, `None` otherwise.
    pub fn try_out(&self, args: &[&str]) -> Option<String> {
        self.out(args).ok()
    }

    /// Advertised `(object, ref)` pairs of a remote.
    ///
    /// # Errors
    /// When the remote cannot be queried or is not a remote argument.
    pub fn ls_remote(&self, remote: &str, pattern: &str) -> Result<Vec<(String, String)>> {
        if remote.is_empty() || remote.starts_with('-') {
            return fail(format!("원격 인자가 잘못되었습니다: {remote}"));
        }
        let listing = self.out(&["ls-remote", remote, pattern])?;
        Ok(listing
            .lines()
            .filter_map(|l| {
                l.split_once('\t')
                    .map(|(a, b)| (a.to_owned(), b.to_owned()))
            })
            .collect())
    }

    /// Writes the tree of a folder into this repository and returns its object name.
    ///
    /// # Errors
    /// When git fails.
    pub fn tree_of(&self, folder: &Path) -> Result<String> {
        let git_dir = self.out(&["rev-parse", "--absolute-git-dir"])?;
        let index = std::env::temp_dir().join(format!("hint-index-{}", std::process::id()));
        let index_text = index.to_string_lossy().into_owned();
        let work_tree = folder.to_string_lossy().into_owned();
        let envs = [
            ("GIT_INDEX_FILE", index_text.as_str()),
            ("GIT_DIR", git_dir.as_str()),
            ("GIT_WORK_TREE", work_tree.as_str()),
        ];
        let at_folder = Git {
            dir: folder,
            token: None,
        };
        let tree = at_folder
            .out_with(&["add", "-A", "-f", "."], &envs)
            .and_then(|_| at_folder.out_with(&["write-tree"], &envs));
        if index.exists() {
            std::fs::remove_file(&index)
                .map_err(|e| crate::Fail(format!("임시 index를 지우지 못했습니다: {e}")))?;
        }
        tree
    }
}

/// Every `KEY=VALUE` line of the workspace token file.
///
/// # Errors
/// When the file exists and cannot be read.
pub fn env_entries(workspace: &Path) -> Result<Vec<(String, String)>> {
    crate::read_env(&workspace.join(TOKEN_ENV_FILE_REL))
        .or_else(|e| fail(format!("{TOKEN_ENV_FILE_REL} 를 읽지 못했습니다: {e}")))
}

/// One non-empty variable of the token file. An unreadable file gives none here; the leak check blocks it.
pub fn env_value(workspace: &Path, key: &str) -> Option<String> {
    let entries = env_entries(workspace).ok()?;
    entries
        .into_iter()
        .find_map(|(k, v)| (k == key && !v.is_empty()).then_some(v))
}
