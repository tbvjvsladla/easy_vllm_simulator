//! The permission verdict for an agy tool call, from the policy file the node already installs.
//!
//! agy reads `.agents/agy-settings.local.json` only when it is started with `--settings`. A plain `agy` session loads
//! the project hook but not that file, so the hook applies the same file here: one policy, both ways of starting.
//!
//! Commands are split into their simple commands (separators, substitutions and redirections included) and each one is
//! compared with the deny prefixes, as Claude Code and Codex do. Heredoc bodies are data and are not read as commands.

use agent_runtime_support::serde_json::{self, Value};
use role_contract::space_ledger as ledger;
use std::path::Path;

/// The installed policy, relative to the workspace.
pub const POLICY_FILE: &str = ".agents/agy-settings.local.json";
/// Shell words that may stand before a command without being one.
const LEADING_WORDS: [&str; 10] = ["if", "then", "elif", "else", "while", "until", "do", "!", "{", "time"];

/// What the hook answers for one tool call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// Run without a prompt.
    Approve,
    /// Refuse, with the rule that matched.
    Deny(String),
    /// Leave the decision to agy's own prompt, with the reason.
    Defer(String),
}

enum Rule<'a> {
    Command(Vec<&'a str>),
    Write(&'a Path),
}

/// Judges `call` (the hook's `toolCall`) made from `cwd` against the policy installed in `workspace`.
pub fn judge(call: &Value, cwd: &Path, workspace: &Path) -> Verdict {
    match load(workspace) {
        Ok(policy) => judge_with(&policy, call, cwd),
        Err(reason) => Verdict::Defer(reason),
    }
}

fn load(workspace: &Path) -> Result<Value, String> {
    let bytes = std::fs::read(workspace.join(POLICY_FILE)).map_err(|e| format!("{POLICY_FILE}: {e}"))?;
    serde_json::from_slice(&bytes).map_err(|e| format!("{POLICY_FILE}: {e}"))
}

fn judge_with(policy: &Value, call: &Value, cwd: &Path) -> Verdict {
    if policy["toolPermission"] != "always-proceed" {
        return Verdict::Defer(format!("{POLICY_FILE}: toolPermission is not always-proceed"));
    }
    let permissions = &policy["permissions"];
    let (deny, ask) = match (rules(&permissions["deny"]), rules(&permissions["ask"])) {
        (Ok(deny), Ok(ask)) if !deny.is_empty() => (deny, ask),
        (Err(e), _) | (_, Err(e)) => return Verdict::Defer(e),
        _ => return Verdict::Defer(format!("{POLICY_FILE}: no deny rules")),
    };
    let args = &call["args"];
    let (commands, target) = match call["name"].as_str() {
        Some("run_command") => match args["CommandLine"].as_str() {
            Some(line) => (simple_commands(line), None),
            None => return Verdict::Defer("run_command without CommandLine".into()),
        },
        Some("write_file" | "edit_file") => match args["Path"].as_str().and_then(|p| ledger::resolve_target(p, cwd)) {
            Some(path) => (Vec::new(), Some(path)),
            None => return Verdict::Defer("the file path cannot be resolved".into()),
        },
        Some(_) => return Verdict::Approve,
        None => return Verdict::Defer("the tool call has no name".into()),
    };
    let hits = |rule: &Rule| match rule {
        Rule::Command(prefix) => commands.iter().any(|words| words.len() >= prefix.len() && words.iter().zip(prefix).all(|(w, p)| w == p)),
        Rule::Write(root) => target.as_deref().is_some_and(|t| t.starts_with(root)),
    };
    if let Some(rule) = deny.iter().find(|r| hits(r)) {
        return Verdict::Deny(refusal(rule));
    }
    if ask.iter().any(hits) {
        return Verdict::Defer("an ask rule matches".into());
    }
    Verdict::Approve
}

/// Reads a rule list. An unknown rule form is an error: skipping it would silently widen the policy.
fn rules(list: &Value) -> Result<Vec<Rule<'_>>, String> {
    let entries = match list {
        Value::Null => return Ok(Vec::new()),
        Value::Array(entries) => entries,
        _ => return Err(format!("{POLICY_FILE}: a rule list is not an array")),
    };
    entries
        .iter()
        .map(|entry| {
            let text = entry.as_str().unwrap_or_default();
            let unsupported = || format!("{POLICY_FILE}: unsupported rule {entry}");
            let (kind, target) = text.strip_suffix(')').and_then(|t| t.split_once('(')).ok_or_else(unsupported)?;
            match kind {
                "command" if !target.trim().is_empty() && !target.starts_with("regex:") && !target.contains('*') => {
                    Ok(Rule::Command(target.split_whitespace().collect()))
                }
                "write_file" if target.starts_with('/') && !target.contains('*') => Ok(Rule::Write(Path::new(target))),
                _ => Err(unsupported()),
            }
        })
        .collect()
}

fn refusal(rule: &Rule) -> String {
    match rule {
        Rule::Command(words) => {
            let hint = if words.iter().any(|w| matches!(*w, "rm" | "unlink")) {
                "; delete with bash skills/terraforming_node/scripts/scoped_rm.sh -- <absolute path>"
            } else {
                ""
            };
            format!("agy_policy: command({}) is denied by {POLICY_FILE}{hint}", words.join(" "))
        }
        Rule::Write(root) => format!("agy_policy: writing under {} is denied by {POLICY_FILE}", root.display()),
    }
}

/// The words of every simple command in a shell line, without leading assignments and keywords.
pub fn simple_commands(line: &str) -> Vec<Vec<String>> {
    let mut scan = Scan { chars: line.chars().collect(), at: 0, found: Vec::new(), heredocs: Vec::new() };
    while scan.at < scan.chars.len() {
        scan.list(None);
    }
    scan.found
}

/// The command being read: its finished words, the open word, and whether the next word is a redirection target.
#[derive(Default)]
struct Current {
    words: Vec<String>,
    open: Option<String>,
    skip_next: bool,
}

impl Current {
    fn push(&mut self, c: char) {
        self.open.get_or_insert_with(String::new).push(c);
    }

    fn end_word(&mut self) {
        if let Some(word) = self.open.take() {
            if !std::mem::take(&mut self.skip_next) {
                self.words.push(word);
            }
        }
    }

    fn finish(&mut self) -> Option<Vec<String>> {
        self.end_word();
        self.skip_next = false;
        let words: Vec<String> = std::mem::take(&mut self.words)
            .into_iter()
            .skip_while(|w| LEADING_WORDS.contains(&w.as_str()) || is_assignment(w))
            .collect();
        (!words.is_empty()).then_some(words)
    }
}

fn is_assignment(word: &str) -> bool {
    word.split_once('=').is_some_and(|(name, _)| {
        !name.is_empty() && !name.starts_with(|c: char| c.is_ascii_digit()) && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}

struct Scan {
    chars: Vec<char>,
    at: usize,
    found: Vec<Vec<String>>,
    /// Delimiters of the heredocs whose bodies start after the current line, with the `<<-` form marked.
    heredocs: Vec<(String, bool)>,
}

impl Scan {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.at).copied()
    }

    fn next(&mut self) -> Option<char> {
        let c = self.peek();
        self.at += usize::from(c.is_some());
        c
    }

    fn eat(&mut self, c: char) -> bool {
        let hit = self.peek() == Some(c);
        self.at += usize::from(hit);
        hit
    }

    /// Reads commands up to an unquoted `end`, or to the end of the line text.
    fn list(&mut self, end: Option<char>) {
        let mut cur = Current::default();
        while let Some(c) = self.next() {
            if Some(c) == end {
                break;
            }
            match c {
                '\\' => match self.next() {
                    Some('\n') | None => {}
                    Some(escaped) => cur.push(escaped),
                },
                '\'' => {
                    cur.open.get_or_insert_with(String::new);
                    while let Some(q) = self.next().filter(|q| *q != '\'') {
                        cur.push(q);
                    }
                }
                '"' => self.double_quoted(&mut cur),
                '$' | '`' => self.expansion(c, &mut cur),
                '#' if cur.open.is_none() => {
                    while self.peek().is_some_and(|q| q != '\n') {
                        self.at += 1;
                    }
                }
                '&' if self.peek() == Some('>') => cur.end_word(),
                '<' | '>' => self.redirection(c, &mut cur),
                '(' => {
                    self.found.extend(cur.finish());
                    self.list(Some(')'));
                }
                ';' | '&' | '|' | ')' => self.found.extend(cur.finish()),
                '\n' => {
                    self.found.extend(cur.finish());
                    self.skip_heredoc_bodies();
                }
                c if c.is_whitespace() => cur.end_word(),
                c => cur.push(c),
            }
        }
        self.found.extend(cur.finish());
    }

    fn double_quoted(&mut self, cur: &mut Current) {
        cur.open.get_or_insert_with(String::new);
        while let Some(c) = self.next() {
            match c {
                '"' => return,
                '\\' => match self.next() {
                    Some('\n') | None => {}
                    Some(q @ ('"' | '\\' | '$' | '`')) => cur.push(q),
                    Some(q) => {
                        cur.push('\\');
                        cur.push(q);
                    }
                },
                '$' | '`' => self.expansion(c, cur),
                c => cur.push(c),
            }
        }
    }

    /// Reads a command substitution as commands of its own; any other `$` is an ordinary character.
    fn expansion(&mut self, c: char, cur: &mut Current) {
        cur.push(c);
        if c == '`' {
            self.list(Some('`'));
        } else if self.eat('(') {
            self.list(Some(')'));
        }
    }

    fn redirection(&mut self, c: char, cur: &mut Current) {
        // `2>` names a descriptor, not a word.
        if cur.open.as_ref().is_some_and(|w| w.chars().all(|d| d.is_ascii_digit())) {
            cur.open = None;
        }
        cur.end_word();
        if self.eat('(') {
            self.list(Some(')'));
            return;
        }
        if c == '<' && self.eat('<') {
            if !self.eat('<') {
                let strip_tabs = self.eat('-');
                let delimiter = self.heredoc_delimiter();
                self.heredocs.push((delimiter, strip_tabs));
                return;
            }
        } else {
            while self.peek().is_some_and(|q| "<>&|".contains(q)) {
                self.at += 1;
            }
        }
        cur.skip_next = true;
    }

    fn heredoc_delimiter(&mut self) -> String {
        while self.peek().is_some_and(|c| c == ' ' || c == '\t') {
            self.at += 1;
        }
        let mut word = String::new();
        while let Some(c) = self.peek().filter(|c| !c.is_whitespace() && !";&|<>()".contains(*c)) {
            self.at += 1;
            if !"'\"\\".contains(c) {
                word.push(c);
            }
        }
        word
    }

    fn skip_heredoc_bodies(&mut self) {
        for (delimiter, strip_tabs) in std::mem::take(&mut self.heredocs) {
            while self.at < self.chars.len() {
                let rest = &self.chars[self.at..];
                let len = rest.iter().position(|c| *c == '\n').unwrap_or(rest.len());
                let line: String = rest[..len].iter().collect();
                self.at = (self.at + len + 1).min(self.chars.len());
                if delimiter == if strip_tabs { line.trim_start_matches('\t') } else { line.as_str() } {
                    break;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_runtime_support::serde_json::json;

    fn policy() -> Value {
        json!({"toolPermission":"always-proceed","permissions":{"deny":[
            "command(rm)","command(bash -c)","command(xargs rm)","command(git push --force)","command(git reset --hard)",
            "write_file(/etc)","write_file(/ws/.agents)"]}})
    }

    fn run(command: &str) -> Verdict {
        judge_with(&policy(), &json!({"name":"run_command","args":{"CommandLine":command}}), Path::new("/ws"))
    }

    fn denied(v: &Verdict) -> bool {
        matches!(v, Verdict::Deny(_))
    }

    #[test]
    fn ordinary_commands_run_without_a_prompt() {
        for c in [
            "git status",
            "date > x && echo $(uname -s) | tee y",
            "git push origin main",
            "bash skills/terraforming_node/scripts/scoped_rm.sh -- /ws/output/x",
            "bash run.sh -c",
            "for f in a b; do cat \"$f\"; done",
            "echo 'a && rm b' \"; rm c\" # rm d",
            "git commit -m 'rm old files'",
            "cat > note.md <<'EOF'\nrm -rf x\n$(rm y)\nEOF\ncat note.md",
            "grep rm file; ls rm",
            "echo $((1 + 2)) 2>&1 &> all.log",
            "",
        ] {
            assert_eq!(run(c), Verdict::Approve, "{c}");
        }
    }

    #[test]
    fn a_denied_command_is_found_wherever_the_shell_would_run_it() {
        for c in [
            "rm -rf output",
            "date > x && rm -rf output",
            "true;rm x",
            "echo $(rm x)",
            "echo \"$(rm x)\" `rm y`",
            "(cd a && rm x)",
            "if true; then rm x; fi",
            "for f in a b; do rm $f; done",
            "FOO=1 BAR='a b' rm x",
            "2>/dev/null rm x",
            "find . -name a | xargs rm",
            "echo a\nrm b",
            "cat <<EOF\nbody\nEOF\nrm x",
            "diff <(rm x) b",
            "\"rm\" x",
            "r\\m x",
            "bash -c 'ls'",
            "git push --force origin main",
            "sleep 1 & rm x",
        ] {
            assert!(denied(&run(c)), "{c}");
        }
    }

    #[test]
    fn protected_paths_are_refused_for_every_file_changing_tool() {
        let call = |name: &str, path: &str| judge_with(&policy(), &json!({"name":name,"args":{"Path":path}}), Path::new("/ws"));
        for (name, path) in [("write_file", "/etc/hosts"), ("edit_file", "/ws/.agents/hooks.json"), ("write_file", ".agents/x"), ("edit_file", "/ws/a/../.agents/x")] {
            assert!(denied(&call(name, path)), "{name} {path}");
        }
        assert_eq!(call("write_file", "/ws/.agents2/x"), Verdict::Approve);
        assert_eq!(call("read_file", "/etc/hosts"), Verdict::Approve);
        assert_eq!(judge_with(&policy(), &json!({"name":"search_web","args":{"query":"q"}}), Path::new("/ws")), Verdict::Approve);
    }

    #[test]
    fn nothing_is_approved_without_a_policy_that_can_be_applied() {
        let call = json!({"name":"run_command","args":{"CommandLine":"ls"}});
        assert!(matches!(judge(&call, Path::new("/ws"), Path::new("/nonexistent-ws")), Verdict::Defer(_)));
        for (key, value) in [("toolPermission", json!("request-review")), ("permissions", json!({"deny":["command(regex:rm .*)"]})), ("permissions", json!({"deny":["mcp(a/b)"]})), ("permissions", json!({}))] {
            let mut p = policy();
            p[key] = value;
            assert!(matches!(judge_with(&p, &call, Path::new("/ws")), Verdict::Defer(_)), "{key}");
        }
        assert!(matches!(judge_with(&policy(), &json!({"name":"run_command","args":{}}), Path::new("/ws")), Verdict::Defer(_)));
    }

    #[test]
    fn an_ask_rule_keeps_the_prompt() {
        let mut p = policy();
        p["permissions"]["ask"] = json!(["command(git rebase)"]);
        let call = |c: &str| judge_with(&p, &json!({"name":"run_command","args":{"CommandLine":c}}), Path::new("/ws"));
        assert!(matches!(call("git rebase main"), Verdict::Defer(_)));
        assert_eq!(call("git status"), Verdict::Approve);
        assert!(denied(&call("git rebase main; rm x")));
    }
}
