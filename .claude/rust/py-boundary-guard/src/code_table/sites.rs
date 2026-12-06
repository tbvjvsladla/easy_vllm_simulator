//! One tracked source → its exit sites and its key-bound verdict/status values.
//!
//! Exit sites (the forms of `.claude/rules/codes.md` 「검사기가 잡는 꼴」):
//! - shell: `exit N` in command position outside quotes, comments and here-document bodies; `exit` with any other
//!   argument (`"$rc"`, `$?`, none) is dynamic;
//! - Rust (proc-macro2 tokens, so comments never count): `process::exit(N)`, `ExitCode::from(N)`,
//!   `ExitCode::SUCCESS`/`FAILURE` (0/1) and a `const`/`static` `EXIT_*` of an integer type set to an integer literal;
//!   `process::exit(…)`/`ExitCode::from(…)` with anything but one integer literal is dynamic;
//! - TypeScript: `process.exit(N)`, `process.exitCode = N`, `const EXIT_* = N`; any other argument is dynamic.
//!
//! Values: a key of `KEYS` bound to a string value on one line — `"key": "value"` (with the quotes escaped or not, so
//! JSON, `json!`, raw strings and here-documents count), `("key", "value")`/`("key", f("value"))` in Rust and
//! TypeScript, and `key: "value"` in TypeScript. A value holding `{`, `}`, `$`, `%` or `\` is a template, not a value.
//! Comment lines (`//`, `#`, `*` first) are skipped. Schema enums are read by `schema_enums` (serde_json).

use proc_macro2::{Delimiter, TokenStream, TokenTree};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Surface {
    Rust,
    Shell,
    TypeScript,
    Json,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExitValue {
    Literal(i64),
    Dynamic,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExitSite {
    pub line: usize,
    pub form: &'static str,
    pub value: ExitValue,
    /// The constant's name for an `EXIT_*` site.
    pub name: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValueSite {
    pub line: usize,
    pub key: String,
    pub value: String,
}

pub fn surface_by_name(path: &str) -> Option<Surface> {
    let name = path.rsplit('/').next().unwrap_or(path);
    if name.ends_with(".rs") {
        Some(Surface::Rust)
    } else if name.ends_with(".ts") {
        Some(Surface::TypeScript)
    } else if name.ends_with(".sh") || name.ends_with(".bash") {
        Some(Surface::Shell)
    } else if name.ends_with(".json") {
        Some(Surface::Json)
    } else {
        None
    }
}

pub fn exits(surface: Surface, source: &str) -> Result<Vec<ExitSite>, String> {
    match surface {
        Surface::Rust => rust_exits(source),
        Surface::Shell => Ok(shell_exits(source)),
        Surface::TypeScript => Ok(ts_exits(source)),
        Surface::Json => Ok(Vec::new()),
    }
}

// ── shell ────────────────────────────────────────────────────────────────────────────────────

/// The source with quoted text, comments and here-document bodies blanked (newlines kept), so a word found in it is
/// code. Quote characters stay, so `exit "$rc"` keeps a non-digit argument.
fn shell_code(source: &str) -> String {
    let chars: Vec<char> = source.chars().collect();
    let mut out = String::with_capacity(source.len());
    let mut i = 0;
    let mut heredocs: Vec<(String, bool)> = Vec::new();
    let mut at_line_start = true;
    while i < chars.len() {
        let c = chars[i];
        if c == '\n' {
            out.push('\n');
            i += 1;
            if !heredocs.is_empty() {
                i = skip_heredoc_bodies(&chars, i, &mut heredocs, &mut out);
            }
            at_line_start = true;
            continue;
        }
        let word_start = at_line_start
            || i == 0
            || chars[i - 1].is_whitespace()
            || ";&|(".contains(chars[i - 1]);
        at_line_start = false;
        match c {
            '#' if word_start => {
                while i < chars.len() && chars[i] != '\n' {
                    out.push(' ');
                    i += 1;
                }
            }
            '\\' => {
                out.push(' ');
                if i + 1 < chars.len() && chars[i + 1] != '\n' {
                    out.push(' ');
                    i += 1;
                }
                i += 1;
            }
            '\'' => {
                out.push('\'');
                i += 1;
                while i < chars.len() && chars[i] != '\'' {
                    out.push(if chars[i] == '\n' { '\n' } else { ' ' });
                    i += 1;
                }
                if i < chars.len() {
                    out.push('\'');
                    i += 1;
                }
            }
            '"' => {
                out.push('"');
                i += 1;
                while i < chars.len() && chars[i] != '"' {
                    if chars[i] == '\\' && i + 1 < chars.len() {
                        out.push(' ');
                        i += 1;
                    }
                    out.push(if chars[i] == '\n' { '\n' } else { ' ' });
                    i += 1;
                }
                if i < chars.len() {
                    out.push('"');
                    i += 1;
                }
            }
            '<' if chars.get(i + 1) == Some(&'<') && chars.get(i + 2) != Some(&'<') => {
                let mut j = i + 2;
                let strip = chars.get(j) == Some(&'-');
                if strip {
                    j += 1;
                }
                while chars.get(j).is_some_and(|c| *c == ' ' || *c == '\t') {
                    j += 1;
                }
                let quoted = matches!(chars.get(j), Some('\'') | Some('"'));
                if quoted {
                    j += 1;
                }
                let start = j;
                while chars
                    .get(j)
                    .is_some_and(|c| c.is_alphanumeric() || *c == '_')
                {
                    j += 1;
                }
                if j > start {
                    heredocs.push((chars[start..j].iter().collect(), strip));
                    if quoted && matches!(chars.get(j), Some('\'') | Some('"')) {
                        j += 1;
                    }
                }
                for _ in i..j {
                    out.push(' ');
                }
                i = j;
            }
            _ => {
                out.push(c);
                i += 1;
            }
        }
    }
    out
}

fn skip_heredoc_bodies(
    chars: &[char],
    mut i: usize,
    heredocs: &mut Vec<(String, bool)>,
    out: &mut String,
) -> usize {
    for (delimiter, strip) in std::mem::take(heredocs) {
        loop {
            if i >= chars.len() {
                return i;
            }
            let end = chars[i..]
                .iter()
                .position(|c| *c == '\n')
                .map_or(chars.len(), |p| i + p);
            let line: String = chars[i..end].iter().collect();
            let body = if strip {
                line.trim_start_matches('\t')
            } else {
                line.as_str()
            };
            let done = body.trim_end_matches('\r') == delimiter;
            for _ in i..end {
                out.push(' ');
            }
            if end < chars.len() {
                out.push('\n');
            }
            i = end + 1;
            if done {
                break;
            }
        }
    }
    i
}

const SHELL_COMMAND_WORDS: [&str; 7] = ["then", "else", "do", "elif", "if", "while", "until"];

fn shell_exits(source: &str) -> Vec<ExitSite> {
    let code = shell_code(source);
    let original: Vec<char> = source.chars().collect();
    let chars: Vec<char> = code.chars().collect();
    let mut sites = Vec::new();
    let mut line = 1;
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '\n' {
            line += 1;
            i += 1;
            continue;
        }
        let is_word = chars[i..].starts_with(&['e', 'x', 'i', 't'])
            && (i == 0 || !is_shell_name_char(chars[i - 1]))
            && chars
                .get(i + 4)
                .is_none_or(|c| c.is_whitespace() || ";)}&|".contains(*c));
        if !is_word || !shell_command_position(&chars, i) {
            i += 1;
            continue;
        }
        let mut j = i + 4;
        while chars.get(j).is_some_and(|c| *c == ' ' || *c == '\t') {
            j += 1;
        }
        let start = j;
        while chars
            .get(j)
            .is_some_and(|c| !c.is_whitespace() && !";)}&|".contains(*c))
        {
            j += 1;
        }
        let argument: String = original[start..j].iter().collect();
        let value = match argument.parse::<i64>() {
            Ok(n) if argument.bytes().all(|b| b.is_ascii_digit()) => ExitValue::Literal(n),
            _ => ExitValue::Dynamic,
        };
        sites.push(ExitSite {
            line,
            form: "exit",
            value,
            name: None,
        });
        i = j.max(i + 4);
    }
    sites
}

fn is_shell_name_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '-' || c == '.' || c == '/' || c == '$' || c == '{'
}

fn shell_command_position(chars: &[char], at: usize) -> bool {
    let mut k = at;
    while k > 0 && (chars[k - 1] == ' ' || chars[k - 1] == '\t') {
        k -= 1;
    }
    if k == 0 || chars[k - 1] == '\n' {
        return true;
    }
    let before = chars[k - 1];
    if ";&|({!".contains(before) {
        return true;
    }
    let end = k;
    while k > 0 && chars[k - 1].is_alphabetic() {
        k -= 1;
    }
    let word: String = chars[k..end].iter().collect();
    let bounded = k == 0 || !is_shell_name_char(chars[k - 1]);
    bounded && SHELL_COMMAND_WORDS.contains(&word.as_str())
}

// ── Rust ─────────────────────────────────────────────────────────────────────────────────────

const INTEGER_TYPES: [&str; 10] = [
    "u8", "u16", "u32", "u64", "usize", "i8", "i16", "i32", "i64", "isize",
];

fn rust_exits(source: &str) -> Result<Vec<ExitSite>, String> {
    let tokens: TokenStream = source
        .parse()
        .map_err(|e: proc_macro2::LexError| format!("line {}: {e}", e.span().start().line))?;
    let tokens: Vec<TokenTree> = tokens.into_iter().collect();
    let mut sites = Vec::new();
    walk_rust(&tokens, &mut sites);
    sites.sort_by_key(|s| s.line);
    Ok(sites)
}

fn ident_is(token: Option<&TokenTree>, name: &str) -> bool {
    matches!(token, Some(TokenTree::Ident(i)) if i == name)
}

fn punct_is(token: Option<&TokenTree>, c: char) -> bool {
    matches!(token, Some(TokenTree::Punct(p)) if p.as_char() == c)
}

/// `tokens[at]` is preceded by `<name> ::`.
fn after_path(tokens: &[TokenTree], at: usize, name: &str) -> bool {
    at >= 3
        && punct_is(tokens.get(at - 1), ':')
        && punct_is(tokens.get(at - 2), ':')
        && ident_is(tokens.get(at - 3), name)
}

fn token_line(token: &TokenTree) -> usize {
    token.span().start().line
}

/// One integer literal, optionally negative and suffixed (`3`, `-1`, `2u8`).
fn integer_literal(tokens: &[TokenTree]) -> Option<i64> {
    let (negative, rest) = match tokens {
        [TokenTree::Punct(p), rest @ ..] if p.as_char() == '-' => (true, rest),
        rest => (false, rest),
    };
    let [TokenTree::Literal(literal)] = rest else {
        return None;
    };
    let text = literal.to_string();
    let digits: String = text.chars().take_while(|c| c.is_ascii_digit()).collect();
    let suffix = &text[digits.len()..];
    if digits.is_empty() || !(suffix.is_empty() || INTEGER_TYPES.contains(&suffix)) {
        return None;
    }
    let n: i64 = digits.parse().ok()?;
    Some(if negative { -n } else { n })
}

fn call_value(group: Option<&TokenTree>) -> Option<ExitValue> {
    let Some(TokenTree::Group(g)) = group else {
        return None;
    };
    if g.delimiter() != Delimiter::Parenthesis {
        return None;
    }
    let inner: Vec<TokenTree> = g.stream().into_iter().collect();
    Some(integer_literal(&inner).map_or(ExitValue::Dynamic, ExitValue::Literal))
}

fn walk_rust(tokens: &[TokenTree], sites: &mut Vec<ExitSite>) {
    for (at, token) in tokens.iter().enumerate() {
        match token {
            TokenTree::Group(g) => {
                let inner: Vec<TokenTree> = g.stream().into_iter().collect();
                walk_rust(&inner, sites);
            }
            TokenTree::Ident(i) => {
                let name = i.to_string();
                let line = token_line(token);
                if name == "exit" && after_path(tokens, at, "process") {
                    if let Some(value) = call_value(tokens.get(at + 1)) {
                        sites.push(ExitSite {
                            line,
                            form: "process::exit",
                            value,
                            name: None,
                        });
                    }
                } else if name == "from" && after_path(tokens, at, "ExitCode") {
                    if let Some(value) = call_value(tokens.get(at + 1)) {
                        sites.push(ExitSite {
                            line,
                            form: "ExitCode::from",
                            value,
                            name: None,
                        });
                    }
                } else if (name == "SUCCESS" || name == "FAILURE")
                    && after_path(tokens, at, "ExitCode")
                {
                    let value = ExitValue::Literal(i64::from(name == "FAILURE"));
                    sites.push(ExitSite {
                        line,
                        form: "ExitCode::SUCCESS/FAILURE",
                        value,
                        name: None,
                    });
                } else if (name == "const" || name == "static") && exit_const(tokens, at).is_some()
                {
                    let (constant, value) = exit_const(tokens, at).unwrap_or_default();
                    sites.push(ExitSite {
                        line,
                        form: "EXIT_*",
                        value: ExitValue::Literal(value),
                        name: Some(constant),
                    });
                }
            }
            _ => {}
        }
    }
}

/// `const EXIT_X: <integer type> = <integer literal>;` starting at `tokens[at]`.
fn exit_const(tokens: &[TokenTree], at: usize) -> Option<(String, i64)> {
    let mut k = at + 1;
    if ident_is(tokens.get(k), "mut") {
        k += 1;
    }
    let Some(TokenTree::Ident(name)) = tokens.get(k) else {
        return None;
    };
    let name = name.to_string();
    if !name.starts_with("EXIT_") || !punct_is(tokens.get(k + 1), ':') {
        return None;
    }
    let Some(TokenTree::Ident(ty)) = tokens.get(k + 2) else {
        return None;
    };
    if !INTEGER_TYPES.contains(&ty.to_string().as_str()) || !punct_is(tokens.get(k + 3), '=') {
        return None;
    }
    let end = tokens[k + 4..]
        .iter()
        .position(|t| punct_is(Some(t), ';'))?
        + k
        + 4;
    integer_literal(&tokens[k + 4..end]).map(|value| (name, value))
}

// ── TypeScript ───────────────────────────────────────────────────────────────────────────────

fn ts_exits(source: &str) -> Vec<ExitSite> {
    let mut sites = Vec::new();
    for (index, raw) in source.lines().enumerate() {
        let line = raw.trim_start();
        if is_comment_line(line, Surface::TypeScript) {
            continue;
        }
        let code = line.split("//").next().unwrap_or(line);
        for (needle, form) in [
            ("process.exit(", "process.exit"),
            ("process.exitCode =", "process.exitCode"),
        ] {
            let mut rest = code;
            while let Some(p) = rest.find(needle) {
                let after = &rest[p + needle.len()..];
                let arg: String = after
                    .trim_start()
                    .chars()
                    .take_while(|c| !")};,".contains(*c))
                    .collect();
                let arg = arg.trim();
                let value = match arg.parse::<i64>() {
                    Ok(n) if !arg.is_empty() && arg.bytes().all(|b| b.is_ascii_digit()) => {
                        ExitValue::Literal(n)
                    }
                    _ => ExitValue::Dynamic,
                };
                sites.push(ExitSite {
                    line: index + 1,
                    form,
                    value,
                    name: None,
                });
                rest = after;
            }
        }
        if let Some(rest) = code
            .strip_prefix("export ")
            .unwrap_or(code)
            .strip_prefix("const EXIT_")
        {
            let name: String = rest
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect();
            let after = rest[name.len()..].trim_start();
            let after = after.strip_prefix(':').map_or(after, |t| {
                t.trim_start().trim_start_matches("number").trim_start()
            });
            if let Some(value) = after.strip_prefix('=') {
                let digits = value.trim().trim_end_matches(';').trim();
                if let Ok(n) = digits.parse::<i64>() {
                    sites.push(ExitSite {
                        line: index + 1,
                        form: "EXIT_*",
                        value: ExitValue::Literal(n),
                        name: Some(format!("EXIT_{name}")),
                    });
                }
            }
        }
    }
    sites
}

// ── values ───────────────────────────────────────────────────────────────────────────────────

fn is_comment_line(trimmed: &str, surface: Surface) -> bool {
    match surface {
        Surface::Shell => trimmed.starts_with('#'),
        Surface::Rust | Surface::TypeScript => {
            trimmed.starts_with("//") || trimmed.starts_with("/*") || trimmed.starts_with("* ")
        }
        Surface::Json => false,
    }
}

/// A value is one token: no whitespace (prose is not a value), no template or escape characters.
fn is_value_char(c: char) -> bool {
    !c.is_whitespace() && !matches!(c, '"' | '\'' | '\\' | '{' | '}' | '$' | '%' | '<' | '>')
}

/// A CLI flag or a path in a value position is not a verdict/status value.
fn is_value(text: &str) -> bool {
    !text.is_empty() && !text.starts_with('-') && !text.starts_with('/')
}

/// The value right after `rest` opens with an (optionally escaped) quote, and the text after its closing quote.
fn quoted_value(rest: &str) -> Option<(String, &str)> {
    let rest = rest.strip_prefix('\\').unwrap_or(rest);
    let rest = rest.strip_prefix('"')?;
    let end = rest.find(|c: char| !is_value_char(c))?;
    let close = &rest[end..];
    let after = close
        .strip_prefix('"')
        .or_else(|| close.strip_prefix("\\\""))?;
    is_value(&rest[..end]).then(|| (rest[..end].to_string(), after))
}

/// `("key", "value")` / `("key", f("value"))`: the pair closes right after the value.
fn pair_value(rest: &str) -> Option<String> {
    let inner = skip_call_head(rest);
    let called = inner.len() != rest.len();
    let (value, mut after) = quoted_value(inner)?;
    for conversion in [".into()", ".to_string()", ".to_owned()"] {
        after = after.strip_prefix(conversion).unwrap_or(after);
    }
    let mut after = after.trim_start();
    if called {
        after = after.strip_prefix(')')?.trim_start();
    }
    after.starts_with(')').then_some(value)
}

fn single_or_double_quoted(rest: &str) -> Option<String> {
    let quote = rest.chars().next().filter(|c| *c == '\'' || *c == '"')?;
    let body = &rest[1..];
    let end = body.find(|c: char| !is_value_char(c))?;
    (body[end..].starts_with(quote) && is_value(&body[..end])).then(|| body[..end].to_string())
}

fn skip_call_head(rest: &str) -> &str {
    let head: usize = rest
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == ':' || c == '!'))
        .unwrap_or(0);
    if head > 0 && rest[head..].starts_with('(') {
        rest[head + 1..].trim_start()
    } else {
        rest
    }
}

pub fn values(surface: Surface, source: &str, keys: &[&str]) -> Vec<ValueSite> {
    let mut found = Vec::new();
    for (index, raw) in source.lines().enumerate() {
        let trimmed = raw.trim_start();
        if is_comment_line(trimmed, surface) {
            continue;
        }
        for (p, _) in raw.match_indices('"') {
            let open_escaped = p > 0 && raw.as_bytes()[p - 1] == b'\\';
            let body = &raw[p + 1..];
            let Some(key) = keys.iter().find(|k| {
                body.strip_prefix(**k).is_some_and(|after| {
                    if open_escaped {
                        after.starts_with("\\\"")
                    } else {
                        after.starts_with('"')
                    }
                })
            }) else {
                continue;
            };
            let after = &body[key.len() + if open_escaped { 2 } else { 1 }..];
            let after = after.trim_start();
            let opens_pair = raw[..p - usize::from(open_escaped)]
                .trim_end()
                .ends_with('(');
            let value = if let Some(rest) = after.strip_prefix(':') {
                quoted_value(rest.trim_start()).map(|(value, _)| value)
            } else if let Some(rest) = after
                .strip_prefix(',')
                .filter(|_| opens_pair && matches!(surface, Surface::Rust | Surface::TypeScript))
            {
                pair_value(rest.trim_start())
            } else {
                None
            };
            if let Some(value) = value {
                found.push(ValueSite {
                    line: index + 1,
                    key: key.to_string(),
                    value,
                });
            }
        }
        if surface == Surface::TypeScript {
            for key in keys {
                for (p, _) in raw.match_indices(key) {
                    let bounded = !raw[..p].ends_with(|c: char| {
                        c.is_ascii_alphanumeric() || c == '_' || c == '"' || c == '.'
                    }) && !raw[p + key.len()..]
                        .starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_');
                    let Some(rest) = raw[p + key.len()..]
                        .trim_start()
                        .strip_prefix(':')
                        .filter(|_| bounded)
                    else {
                        continue;
                    };
                    if let Some(value) = single_or_double_quoted(rest.trim_start()) {
                        found.push(ValueSite {
                            line: index + 1,
                            key: key.to_string(),
                            value,
                        });
                    }
                }
            }
        }
    }
    found
}

/// The string enums of a JSON Schema whose property name is one of `keys`: (property, value) in document order.
pub fn schema_enums(source: &str, keys: &[&str]) -> Result<Vec<(String, String)>, String> {
    let doc: serde_json::Value =
        serde_json::from_str(source).map_err(|e| format!("not JSON: {e}"))?;
    let mut found = Vec::new();
    walk_schema(&doc, None, keys, &mut found);
    Ok(found)
}

fn walk_schema(
    node: &serde_json::Value,
    property: Option<&str>,
    keys: &[&str],
    found: &mut Vec<(String, String)>,
) {
    match node {
        serde_json::Value::Object(map) => {
            if let (Some(property), Some(serde_json::Value::Array(values))) =
                (property, map.get("enum"))
            {
                if keys.contains(&property) {
                    for value in values.iter().filter_map(serde_json::Value::as_str) {
                        found.push((property.to_string(), value.to_string()));
                    }
                }
            }
            if let (Some(property), Some(serde_json::Value::String(value))) =
                (property, map.get("const"))
            {
                if keys.contains(&property) {
                    found.push((property.to_string(), value.clone()));
                }
            }
            for (key, child) in map {
                if key == "properties" {
                    if let serde_json::Value::Object(props) = child {
                        for (name, schema) in props {
                            walk_schema(schema, Some(name), keys, found);
                        }
                    }
                } else if key != "enum" && key != "const" {
                    let carried =
                        if matches!(key.as_str(), "allOf" | "anyOf" | "oneOf" | "not" | "items") {
                            property
                        } else {
                            None
                        };
                    walk_schema(child, carried, keys, found);
                }
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                walk_schema(item, property, keys, found);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn literal(source: &str) -> Vec<(usize, i64)> {
        shell_exits(source)
            .into_iter()
            .filter_map(|s| match s.value {
                ExitValue::Literal(n) => Some((s.line, n)),
                ExitValue::Dynamic => None,
            })
            .collect()
    }

    #[test]
    fn shell_exit_in_command_position_only() {
        let source = "exit 3\nfoo || exit 4\n# exit 9\necho 'exit 8'\nif x; then exit 5; fi\ncat <<EOF\nexit 7\nEOF\nexit \"$rc\"\n";
        assert_eq!(literal(source), vec![(1, 3), (2, 4), (5, 5)]);
        assert_eq!(shell_exits(source).len(), 4);
    }
}
