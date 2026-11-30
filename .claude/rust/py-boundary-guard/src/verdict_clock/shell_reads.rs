//! Shell calendar conditions, with the shell word and wrapper reader shared by the code-table guard.

use std::ops::Range;

use super::{
    date_literal, is_period_name, option_finding, policy_date_option, Bindings, DateFormat, Time,
    DATE_COMPARISON, DATE_SWITCH,
};

const COMMAND_KEYWORDS: [&str; 8] = ["then", "do", "else", "elif", "if", "while", "until", "!"];
const COMMAND_PREFIXES: [&str; 10] = [
    "exec", "env", "command", "builtin", "nice", "nohup", "sudo", "time", "timeout", "xargs",
];
const RELATIVE_DATE_WORDS: &[&str] = &[
    "ago",
    "now",
    "today",
    "tomorrow",
    "yesterday",
    "midnight",
    "noon",
    "tea",
    "this",
    "last",
    "next",
    "sec",
    "secs",
    "second",
    "seconds",
    "min",
    "mins",
    "minute",
    "minutes",
    "hour",
    "hours",
    "day",
    "days",
    "week",
    "weeks",
    "fortnight",
    "fortnights",
    "month",
    "months",
    "year",
    "years",
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
    "sunday",
];
const SHELLS: [&str; 7] = ["sh", "bash", "dash", "zsh", "ksh", "mksh", "ash"];
const SSH_OPTIONS_WITH_VALUE: &str = "BbcDEeFIiJLlmOoPpQRSWw";
/// Visit the arguments of real commands on a shell line, including recognized wrappers.
pub fn command_matches(line: &str, name: &str, arguments_match: &impl Fn(&str) -> bool) -> bool {
    if !line.contains(name) {
        return false;
    }
    let code = strip_trailing_comment(line);
    let substitutions = substitution_bodies(code);
    if substitutions
        .iter()
        .any(|body| command_matches(&code[body.clone()], name, arguments_match))
    {
        return true;
    }
    let code = blank(code, &substitutions);
    let wrapped = wrapped_commands(&code);
    if wrapped.iter().any(|cmd| {
        !is_quoted_at(&code, cmd.span.start) && command_matches(&cmd.text, name, arguments_match)
    }) {
        return true;
    }
    let matched = word_spans(&code, name).any(|(start, end)| {
        !is_quoted_at(&code, start)
            && positioned_command_start(&code, start).is_some()
            && arguments_match(&code[end..])
    });
    matched
}

fn continues_on_next_line(line: &str) -> bool {
    if line.trim_start().starts_with('#') || strip_trailing_comment(line).len() != line.len() {
        return false;
    }
    line.chars().rev().take_while(|c| *c == '\\').count() % 2 == 1
}

pub fn is_relative_to_now(value: &str) -> bool {
    let value = value.trim();
    if value.starts_with('@') {
        return false;
    }
    without_expansions(value)
        .to_ascii_lowercase()
        .split(|c: char| !(c.is_ascii_alphabetic() || c == '_'))
        .any(|word| RELATIVE_DATE_WORDS.contains(&word))
}

type Chars = [(usize, char)];

fn char_at(chars: &Chars, at: usize) -> Option<char> {
    chars.get(at).map(|(_, c)| *c)
}

fn single_quote_close(chars: &Chars, from: usize) -> Option<usize> {
    (from..chars.len()).find(|&at| chars[at].1 == '\'')
}

fn backtick_close(chars: &Chars, mut at: usize) -> Option<usize> {
    while at < chars.len() {
        match chars[at].1 {
            '\\' => at += 1,
            '`' => return Some(at),
            _ => {}
        }
        at += 1;
    }
    None
}

fn double_quote_close(chars: &Chars, mut at: usize) -> Option<usize> {
    while at < chars.len() {
        match chars[at].1 {
            '\\' => at += 1,
            '"' => return Some(at),
            '`' => at = backtick_close(chars, at + 1)?,
            '$' if char_at(chars, at + 1) == Some('(') => at = substitution_close(chars, at + 2)?,
            _ => {}
        }
        at += 1;
    }
    None
}

fn substitution_close(chars: &Chars, mut at: usize) -> Option<usize> {
    let mut depth = 0usize;
    while at < chars.len() {
        match chars[at].1 {
            '\\' => at += 1,
            '\'' => at = single_quote_close(chars, at + 1)?,
            '"' => at = double_quote_close(chars, at + 1)?,
            '`' => at = backtick_close(chars, at + 1)?,
            '$' if char_at(chars, at + 1) == Some('(') => at = substitution_close(chars, at + 2)?,
            '(' => depth += 1,
            ')' if depth == 0 => return Some(at),
            ')' => depth -= 1,
            _ => {}
        }
        at += 1;
    }
    None
}

fn brace_close(chars: &Chars, mut at: usize) -> Option<usize> {
    let mut depth = 0usize;
    while at < chars.len() {
        match chars[at].1 {
            '{' => depth += 1,
            '}' if depth == 0 => return Some(at),
            '}' => depth -= 1,
            _ => {}
        }
        at += 1;
    }
    None
}

fn substitution_bodies(code: &str) -> Vec<Range<usize>> {
    let chars: Vec<(usize, char)> = code.char_indices().collect();
    let byte = |at: usize| chars.get(at).map_or(code.len(), |(offset, _)| *offset);
    let mut bodies = Vec::new();
    let mut double = false;
    let mut at = 0;
    while at < chars.len() {
        match chars[at].1 {
            '\\' => at += 1,
            '\'' if !double => at = single_quote_close(&chars, at + 1).unwrap_or(chars.len()),
            '"' => double = !double,
            '$' if char_at(&chars, at + 1) == Some('(') && char_at(&chars, at + 2) == Some('(') => {
                at += 2
            }
            '$' if char_at(&chars, at + 1) == Some('(') => {
                let close = substitution_close(&chars, at + 2).unwrap_or(chars.len());
                bodies.push(byte(at + 2)..byte(close));
                at = close;
            }
            '`' => {
                let close = backtick_close(&chars, at + 1).unwrap_or(chars.len());
                bodies.push(byte(at + 1)..byte(close));
                at = close;
            }
            _ => {}
        }
        at += 1;
    }
    bodies
}

fn without_expansions(value: &str) -> String {
    let chars: Vec<(usize, char)> = value.char_indices().collect();
    let mut out = String::new();
    let mut at = 0;
    while at < chars.len() {
        let c = chars[at].1;
        let next = char_at(&chars, at + 1);
        let resume = match (c, next) {
            ('$', Some('(')) => substitution_close(&chars, at + 2),
            ('$', Some('{')) => brace_close(&chars, at + 2),
            ('`', _) => backtick_close(&chars, at + 1),
            ('$', Some(n)) if is_name_char(n) => Some(
                (at + 1..chars.len())
                    .take_while(|&k| is_name_char(chars[k].1))
                    .last()
                    .unwrap_or(at + 1),
            ),
            ('$', Some(n)) if "@*#?$!-".contains(n) => Some(at + 1),
            _ => {
                out.push(c);
                at += 1;
                continue;
            }
        };
        out.push(' ');
        at = resume.map_or(chars.len(), |end| end + 1);
    }
    out
}

fn is_name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

fn after_last(text: &str, pred: impl Fn(char) -> bool) -> usize {
    text.char_indices()
        .rev()
        .find(|(_, c)| pred(*c))
        .map_or(0, |(at, c)| at + c.len_utf8())
}

fn word_spans<'a>(code: &'a str, word: &'a str) -> impl Iterator<Item = (usize, usize)> + 'a {
    code.match_indices(word).filter_map(move |(at, _)| {
        let before = code[..at].chars().next_back();
        let after = code[at + word.len()..].chars().next();
        let bounded =
            |c: Option<char>| c.is_none_or(|c| !(is_name_char(c) || c == '-' || c == '.'));
        (bounded(before) && bounded(after)).then_some((at, at + word.len()))
    })
}

fn is_assignment(word: &str) -> bool {
    match word.split_once('=') {
        Some((name, _)) => {
            !name.is_empty()
                && name.chars().all(is_name_char)
                && !name.starts_with(|c: char| c.is_ascii_digit())
        }
        None => false,
    }
}

fn is_duration(word: &str) -> bool {
    let number = word.strip_suffix(['s', 'm', 'h', 'd']).unwrap_or(word);
    !number.is_empty() && number.chars().all(|c| c.is_ascii_digit() || c == '.')
}

fn is_command_position(left: &str) -> bool {
    if left.trim_end().ends_with(['{', '!']) {
        return true;
    }
    let segment = &left[after_last(left, |c| ";|&(`".contains(c))..];
    let mut words = segment.split_whitespace().peekable();
    while let Some(word) = words.next() {
        if is_assignment(word) || word == "{" || COMMAND_KEYWORDS.contains(&word) {
            continue;
        }
        if !COMMAND_PREFIXES.contains(&word) {
            return false;
        }
        if word == "command" {
            continue;
        }
        while words
            .next_if(|w| w.len() > 1 && w.starts_with('-'))
            .is_some()
        {}
        if word == "timeout" {
            words.next_if(|w| is_duration(w));
        }
    }
    true
}

fn positioned_command_start(code: &str, start: usize) -> Option<usize> {
    let command_start = after_last(&code[..start], |c| c != '/' && !is_name_char(c) && c != '.');
    let path = &code[command_start..start];
    let positioned =
        (path.is_empty() || path.starts_with('/')) && is_command_position(&code[..command_start]);
    positioned.then_some(command_start)
}

struct Word {
    start: usize,
    end: usize,
    value: String,
}

fn is_separator(c: char) -> bool {
    ";|&)<>\n(".contains(c)
}

fn words(code: &str, from: usize, stop_at_separator: bool) -> Vec<Word> {
    let chars: Vec<(usize, char)> = code[from..]
        .char_indices()
        .map(|(at, c)| (at + from, c))
        .collect();
    let end_of = |i: usize| chars.get(i).map_or(code.len(), |(at, _)| *at);
    let mut found = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i].1;
        if c.is_whitespace() && c != '\n' {
            i += 1;
            continue;
        }
        if is_separator(c) {
            if stop_at_separator {
                break;
            }
            i += 1;
            continue;
        }
        let start = chars[i].0;
        let mut value = String::new();
        while i < chars.len() {
            let c = chars[i].1;
            if (c.is_whitespace() || is_separator(c)) && !(c == '(' && value.ends_with('$')) {
                break;
            }
            i += 1;
            match c {
                '\'' => {
                    while i < chars.len() && chars[i].1 != '\'' {
                        value.push(chars[i].1);
                        i += 1;
                    }
                    i += 1;
                }
                '"' => {
                    while i < chars.len() && chars[i].1 != '"' {
                        let c = chars[i].1;
                        if c == '\\'
                            && chars
                                .get(i + 1)
                                .is_some_and(|(_, n)| "$`\"\\\n".contains(*n))
                        {
                            value.push(chars[i + 1].1);
                            i += 2;
                        } else {
                            value.push(c);
                            i += 1;
                        }
                    }
                    i += 1;
                }
                '`' => {
                    value.push('`');
                    while i < chars.len() && chars[i].1 != '`' {
                        value.push(chars[i].1);
                        i += 1;
                    }
                    if i < chars.len() {
                        value.push('`');
                    }
                    i += 1;
                }
                '\\' => {
                    if let Some((_, next)) = chars.get(i) {
                        value.push(*next);
                        i += 1;
                    }
                }
                '(' => {
                    value.push('(');
                    let mut depth = 1;
                    while i < chars.len() && depth > 0 {
                        let c = chars[i].1;
                        depth += match c {
                            '(' => 1,
                            ')' => -1,
                            _ => 0,
                        };
                        value.push(c);
                        i += 1;
                    }
                }
                _ => value.push(c),
            }
        }
        found.push(Word {
            start,
            end: end_of(i.min(chars.len())),
            value,
        });
    }
    found
}

struct WrappedCommand {
    span: Range<usize>,
    text: String,
}

fn wrapped_commands(code: &str) -> Vec<WrappedCommand> {
    let mut candidates: Vec<(usize, usize, &str)> = SHELLS
        .iter()
        .chain(["eval", "ssh"].iter())
        .flat_map(|name| word_spans(code, name).map(move |(start, end)| (start, end, *name)))
        .collect();
    candidates.sort();
    let mut bodies: Vec<WrappedCommand> = Vec::new();
    for (start, end, name) in candidates {
        if bodies.iter().any(|b| b.span.contains(&start))
            || positioned_command_start(code, start).is_none()
        {
            continue;
        }
        let after = words(code, end, true);
        let body = match name {
            "eval" => Some(&after[..]),
            "ssh" => ssh_command(&after),
            _ => shell_command_string(&after),
        };
        if let Some(body @ [first, ..]) = body {
            let body_end = body[body.len() - 1].end;
            let text = body
                .iter()
                .map(|w| w.value.as_str())
                .collect::<Vec<_>>()
                .join(" ");
            bodies.push(WrappedCommand {
                span: first.start..body_end,
                text,
            });
        }
    }
    bodies
}

fn shell_command_string(after: &[Word]) -> Option<&[Word]> {
    let mut has_command_string = false;
    let mut at = 0;
    while let Some(word) = after.get(at) {
        let option = word.value.as_str();
        if !(option.starts_with('-') || option.starts_with('+')) || option == "--" || option == "-"
        {
            break;
        }
        has_command_string |=
            option.starts_with('-') && !option.starts_with("--") && option.contains('c');
        at += if option == "-o" || option == "+o" {
            2
        } else {
            1
        };
    }
    let at = at + usize::from(after.get(at).is_some_and(|w| w.value == "--"));
    has_command_string.then(|| after.get(at..at + 1)).flatten()
}

fn ssh_command(after: &[Word]) -> Option<&[Word]> {
    let mut at = 0;
    while let Some(word) = after.get(at) {
        let Some(cluster) = word.value.strip_prefix('-') else {
            break;
        };
        at += 1;
        if cluster == "-" {
            break;
        }
        for (k, flag) in cluster.char_indices() {
            if SSH_OPTIONS_WITH_VALUE.contains(flag) {
                at += usize::from(k + flag.len_utf8() == cluster.len());
                break;
            }
        }
    }
    let command = after.get(at + 1..)?;
    (!command.is_empty()).then_some(command)
}

fn blank(code: &str, spans: &[Range<usize>]) -> String {
    code.char_indices()
        .map(|(at, c)| {
            if spans.iter().any(|span| span.contains(&at)) {
                " ".repeat(c.len_utf8())
            } else {
                c.to_string()
            }
        })
        .collect()
}

fn argument_text(rest: &str) -> (&str, &str) {
    let chars: Vec<(usize, char)> = rest.char_indices().collect();
    let (mut single, mut double) = (false, false);
    let mut at = 0;
    while at < chars.len() {
        match chars[at].1 {
            '\'' if !double => single = !single,
            '"' if !single => double = !double,
            '$' if !single && char_at(&chars, at + 1) == Some('(') => {
                at = substitution_close(&chars, at + 2).unwrap_or(chars.len());
            }
            '`' if !single && !double => at = backtick_close(&chars, at + 1).unwrap_or(chars.len()),
            ')' | '`' | ';' | '|' | '&' | '<' | '>' if !single && !double => {
                let offset = chars[at].0;
                return (&rest[..offset], &rest[offset..]);
            }
            _ => {}
        }
        at += 1;
    }
    (rest, "")
}

enum DateInput {
    Clock,
    File,
    Given(String),
}

fn date_input(words: &[&str]) -> DateInput {
    let value_after = |at: usize| words.get(at + 1).copied().unwrap_or("").to_string();
    for (at, word) in words.iter().enumerate() {
        if let Some(long) = word.strip_prefix("--") {
            let (name, attached) = long
                .split_once('=')
                .map_or((long, None), |(n, v)| (n, Some(v)));
            match name {
                "date" => {
                    return DateInput::Given(
                        attached.map_or_else(|| value_after(at), str::to_string),
                    )
                }
                "file" | "reference" => return DateInput::File,
                _ => continue,
            }
        }
        let Some(cluster) = word.strip_prefix('-') else {
            continue;
        };
        for (k, flag) in cluster.char_indices() {
            match flag {
                'd' => {
                    let attached = &cluster[k + 1..];
                    return DateInput::Given(if attached.is_empty() {
                        value_after(at)
                    } else {
                        attached.to_string()
                    });
                }
                'f' | 'r' => return DateInput::File,
                c if c.is_ascii_alphabetic() && c != 'I' => continue,
                _ => break,
            }
        }
    }
    DateInput::Clock
}

fn is_quoted_at(code: &str, at: usize) -> bool {
    let (mut single, mut double, mut escaped) = (false, false, false);
    for c in code[..at].chars() {
        if std::mem::take(&mut escaped) {
            continue;
        }
        match c {
            '\\' if !single => escaped = true,
            '\'' if !double => single = !single,
            '"' if !single => double = !double,
            _ => {}
        }
    }
    single || double
}

fn strip_trailing_comment(line: &str) -> &str {
    let (mut single, mut double, mut after_space, mut escaped) = (false, false, true, false);
    for (at, c) in line.char_indices() {
        if escaped {
            escaped = false;
            after_space = false;
            continue;
        }
        match c {
            '\\' if !single => escaped = true,
            '\'' if !double => single = !single,
            '"' if !single => double = !double,
            '#' if !single && !double && after_space => return &line[..at],
            _ => {}
        }
        after_space = c.is_whitespace();
    }
    line
}

fn clock_value(code: &str, bindings: &Bindings) -> Time {
    let code = code.trim();
    let unquoted = code
        .strip_prefix('"')
        .and_then(|body| body.strip_suffix('"'))
        .unwrap_or(code);
    let code = unquoted
        .strip_prefix("$((")
        .and_then(|body| body.strip_suffix("))"))
        .unwrap_or(code);
    let substitutions = substitution_bodies(code);
    let masked = blank(code, &substitutions);
    if let Some(at) = masked.find(" - ") {
        let left = clock_value(&code[..at], bindings);
        let right = clock_value(&code[at + 3..], bindings);
        let value = left.merge(right);
        return if left.calendar && right.calendar {
            value.elapsed()
        } else {
            value
        };
    }
    let mut value = Time::default();
    for body in substitutions {
        let command = code[body].trim();
        let returned = bindings.get(command).copied().unwrap_or_default();
        value = value.merge(date_command(command, bindings)).merge(returned);
    }
    for word in masked.split(|c: char| !is_name_char(c)) {
        value = value.merge(bindings.get(word).copied().unwrap_or_default());
        value.calendar |= matches!(word, "EPOCHSECONDS" | "EPOCHREALTIME");
        value.period |= is_period_name(word);
        value.elapsed |= word == "SECONDS";
    }
    if value.elapsed {
        return value.elapsed();
    }
    value.with_date_literal(masked.trim().trim_matches(['"', '\'']))
}

fn date_command(code: &str, bindings: &Bindings) -> Time {
    for (start, end) in word_spans(code, "date") {
        if is_quoted_at(code, start) || positioned_command_start(code, start).is_none() {
            continue;
        }
        let (arguments, _) = argument_text(&code[end..]);
        let fields = words(arguments, 0, true);
        let args = fields
            .iter()
            .map(|word| word.value.as_str())
            .collect::<Vec<_>>();
        return date_value(&args, bindings);
    }
    if command_matches(code, "printf", &|args| {
        let fields = words(args, 0, true);
        fields
            .first()
            .is_some_and(|format| format.value.contains("%(") && format.value.contains(")T"))
            && fields.get(1).is_none_or(|field| field.value == "-1")
    }) {
        return Time {
            calendar: true,
            ..Time::default()
        };
    }
    Time::default()
}

pub(super) fn date_argv(argv: &[Option<String>], bindings: &Bindings) -> Time {
    let fields = argv
        .iter()
        .map(|arg| arg.as_deref().unwrap_or("$given_time"))
        .collect::<Vec<_>>();
    date_value(&fields, bindings)
}

fn date_value(argv: &[&str], bindings: &Bindings) -> Time {
    let format = argv.iter().find_map(|word| match *word {
        "+%Y" => Some(DateFormat::Year),
        "+%Y%m" | "+%Y-%m" => Some(DateFormat::YearMonth),
        _ => None,
    });
    let mut value = match date_input(argv) {
        DateInput::Clock => Time {
            calendar: true,
            ..Time::default()
        },
        DateInput::File => Time::default(),
        DateInput::Given(text) => {
            let mut value = clock_value(&text, bindings);
            let given = text.trim_start();
            value.fixed |= given.get(..10).is_some_and(date_literal);
            let relative = is_relative_to_now(given);
            value.calendar |=
                given.is_empty() || relative && !given.starts_with(['$', '@', '`']) && !value.fixed;
            value.period |= relative
                && given.split_whitespace().any(|word| {
                    matches!(
                        word.trim_end_matches('s'),
                        "day" | "week" | "month" | "year"
                    )
                });
            value
        }
    };
    value.format = format;
    value
}

fn test_body<'a>(tail: &'a str, close: &str) -> &'a str {
    let chars: Vec<_> = tail.char_indices().collect();
    let mut depth = 0usize;
    let mut at = 0;
    while let Some(&(byte, c)) = chars.get(at) {
        let rest = &tail[byte..];
        let closes = match close {
            ";" => is_separator(c),
            "]" | "]]" => {
                rest.starts_with(close)
                    && tail[..byte].ends_with(char::is_whitespace)
                    && rest[close.len()..]
                        .chars()
                        .next()
                        .is_none_or(|next| next.is_whitespace() || is_separator(next))
            }
            _ => rest.starts_with(close),
        };
        if depth == 0 && closes {
            return &tail[..byte];
        }
        let end = match c {
            '\\' => Some(at + 1),
            '\'' => single_quote_close(&chars, at + 1),
            '"' => double_quote_close(&chars, at + 1),
            '`' => backtick_close(&chars, at + 1),
            '$' if char_at(&chars, at + 1) == Some('(') => substitution_close(&chars, at + 2),
            '$' if char_at(&chars, at + 1) == Some('{') => brace_close(&chars, at + 2),
            '(' => {
                depth += 1;
                Some(at)
            }
            ')' => {
                depth = depth.saturating_sub(1);
                Some(at)
            }
            _ => Some(at),
        };
        at = end.map_or(chars.len(), |end| end + 1);
    }
    tail
}

fn comparison(expression: &str, bindings: &Bindings) -> bool {
    let masked = blank(expression, &substitution_bodies(expression));
    let chars: Vec<_> = masked.char_indices().collect();
    let mut depth = 0usize;
    let mut at = 0;
    let mut operands = Vec::new();
    let mut start = 0;
    let mut compare = None;
    while at < chars.len() {
        let (byte, c) = chars[at];
        let rest = &masked[byte..];
        let operator = if depth == 0 {
            [
                "&&", "||", " -a ", " -o ", " -eq ", " -ne ", " -lt ", " -le ", " -gt ", " -ge ",
                "==", "!=", "<=", ">=", "\\<", "\\>", "<", ">", " = ",
            ]
            .into_iter()
            .find(|op| rest.starts_with(op))
        } else {
            None
        };
        if let Some(op) = operator {
            if matches!(op, "&&" | "||" | " -a " | " -o ") {
                operands.push((start, compare.take(), byte));
                start = byte + op.len();
            } else {
                compare = Some((byte, byte + op.len()));
            }
            while chars.get(at).is_some_and(|(i, _)| *i < byte + op.len()) {
                at += 1;
            }
            continue;
        }
        match c {
            '\\' => at += 1,
            '\'' => at = single_quote_close(&chars, at + 1).unwrap_or(chars.len()),
            '"' => at = double_quote_close(&chars, at + 1).unwrap_or(chars.len()),
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            _ => {}
        }
        at += 1;
    }
    operands.push((start, compare, expression.len()));
    operands.into_iter().any(|(start, compare, end)| {
        let Some((left_end, right_start)) = compare else {
            return false;
        };
        let left = clock_value(&expression[start..left_end], bindings);
        let right = clock_value(&expression[right_start..end], bindings);
        left.crosses(right) || right.crosses(left)
    })
}

#[derive(Default)]
struct Scanner {
    bindings: Bindings,
    cases: Vec<Time>,
}

impl Scanner {
    fn line(&mut self, line: &str) -> Vec<String> {
        let code = strip_trailing_comment(line);
        let mut found = Vec::new();
        if let Some((name, body)) = code.split_once("()") {
            let name = name.trim();
            if !name.is_empty() && name.chars().all(is_name_char) {
                let body = body.trim().trim_start_matches('{').trim();
                let value = date_command(body, &self.bindings);
                // Arithmetic and assignments inside single-line bodies still get checked below.
                if value.is_calendar() {
                    self.bindings.insert(name.to_string(), value);
                }
            }
        }

        for wrapped in wrapped_commands(code) {
            if !is_quoted_at(code, wrapped.span.start.saturating_sub(1)) {
                found.extend(self.line(&wrapped.text));
            }
        }

        for field in words(code, 0, false) {
            if !is_quoted_at(code, field.start)
                && is_assignment(&field.value)
                && is_command_position(
                    &code[..field.start].trim_end_matches(|c: char| c.is_whitespace()),
                )
            {
                let (name, _) = field.value.split_once('=').expect("assignment checked");
                let raw = &code[field.start + name.len() + 1..field.end];
                let value = clock_value(raw, &self.bindings);
                self.bindings.insert(name.to_string(), value);
            }
        }
        // Shell declarations use the same assignment syntax as a standalone binding.
        for declaration in ["local", "export", "readonly", "declare", "typeset"] {
            for (start, end) in word_spans(code, declaration) {
                if !is_quoted_at(code, start) && positioned_command_start(code, start).is_some() {
                    for field in words(code, end, true) {
                        if let Some((name, _)) = field
                            .value
                            .split_once('=')
                            .filter(|_| is_assignment(&field.value))
                        {
                            let value = clock_value(
                                &code[field.start + name.len() + 1..field.end],
                                &self.bindings,
                            );
                            self.bindings.insert(name.to_string(), value);
                        }
                    }
                }
            }
        }

        for (open, close) in [("[[", "]]"), ("[", "]"), ("((", "))"), ("test", ";")] {
            for (at, _) in code.match_indices(open) {
                if is_quoted_at(code, at) || !is_command_position(&code[..at]) {
                    continue;
                }
                let tail = &code[at + open.len()..];
                if open == "test" && !tail.starts_with(char::is_whitespace) {
                    continue;
                }
                if comparison(test_body(tail, close), &self.bindings) {
                    found.push(DATE_COMPARISON.into());
                    break;
                }
            }
        }

        let trimmed = code.trim_start();
        if let Some(tail) = trimmed.strip_prefix("case ") {
            if let Some((subject, rest)) = tail.split_once(" in") {
                self.cases.push(clock_value(subject, &self.bindings));
                found.extend(self.case_pattern(rest.trim_start()));
            }
        } else if trimmed.starts_with("esac") {
            self.cases.pop();
        } else if !self.cases.is_empty() {
            found.extend(self.case_pattern(trimmed));
        }
        found.dedup();
        found
    }

    fn case_pattern(&self, code: &str) -> Vec<String> {
        let Some((pattern, _)) = code.split_once(')') else {
            return Vec::new();
        };
        pattern
            .trim_start_matches('(')
            .split('|')
            .filter_map(|pattern| {
                let word = pattern.trim().trim_matches(['"', '\'']);
                let option = word.split('=').next().unwrap_or(word);
                if option.starts_with("--") && policy_date_option(option) {
                    Some(option_finding(0, option).text)
                } else if self.cases.last().is_some_and(|subject| {
                    subject.matches_date(word) || subject.is_calendar() && year_glob(word)
                }) {
                    Some(DATE_SWITCH.to_string())
                } else {
                    None
                }
            })
            .collect()
    }
}

fn year_glob(pattern: &str) -> bool {
    let Some(mut rest) = pattern
        .strip_prefix("19")
        .or_else(|| pattern.strip_prefix("20"))
    else {
        return false;
    };
    for _ in 0..2 {
        if rest.starts_with(|c: char| c.is_ascii_digit()) {
            rest = &rest[1..];
        } else if let Some((digits, tail)) = rest.strip_prefix('[').and_then(|s| s.split_once(']'))
        {
            if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit() || b == b'-') {
                return false;
            }
            rest = tail;
        } else {
            return false;
        }
    }
    rest.is_empty() && pattern.contains('[')
        || rest.starts_with(['-', '*', '?', '[']) && pattern.contains(['*', '?', '['])
}

pub fn source_reads(source: &str) -> Vec<(usize, String)> {
    let mut scanner = Scanner::default();
    let mut findings = Vec::new();
    let mut lines = source.lines().enumerate();
    while let Some((first, line)) = lines.next() {
        let mut command = line.to_string();
        while continues_on_next_line(&command) {
            command.pop();
            let Some((_, next)) = lines.next() else { break };
            command.push_str(next);
        }
        findings.extend(
            scanner
                .line(&command)
                .into_iter()
                .map(|finding| (first, finding)),
        );
    }
    findings
}
