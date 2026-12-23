//! TypeScript calendar comparisons, switch arms and option definitions. The lexer skips
//! comments and regex bodies and follows expressions inside template literals.

use super::{
    date_literal, is_period_name, option_finding, policy_date_option, Bindings, DateFormat,
    Finding, Time, DATE_COMPARISON, DATE_SWITCH,
};

const OPERATORS_BEFORE_AN_OPERAND: &str = "(,=:[!&|?{};~+-*%";
const KEYWORDS_BEFORE_AN_OPERAND: [&str; 3] = ["return", "typeof", "case"];

fn is_ident_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '$'
}

enum Mode {
    Code {
        open_braces_in_template: Option<usize>,
    },
    Quoted(char, usize),
    Template,
    BlockComment,
}

impl Mode {
    fn name(&self) -> &'static str {
        match self {
            Mode::Code { .. } => "`${…}` of a template literal",
            Mode::Quoted(..) => "string literal",
            Mode::Template => "template literal",
            Mode::BlockComment => "block comment",
        }
    }
}

enum Before {
    LineStart,
    Operator { char: char, after_equals: bool },
    Word(String),
    Operand,
}

impl Before {
    fn expects_an_operand(&self) -> bool {
        match self {
            Before::LineStart => true,
            Before::Operator {
                char: '>',
                after_equals,
            } => *after_equals,
            Before::Operator { char, .. } => OPERATORS_BEFORE_AN_OPERAND.contains(*char),
            Before::Word(word) => KEYWORDS_BEFORE_AN_OPERAND.contains(&word.as_str()),
            Before::Operand => false,
        }
    }

    fn then(self, c: char, previous: Option<char>) -> Before {
        match self {
            Before::Word(mut word) if is_ident_char(c) && previous.is_some_and(is_ident_char) => {
                word.push(c);
                Before::Word(word)
            }
            _ if is_ident_char(c) => Before::Word(c.to_string()),
            _ => Before::Operator {
                char: c,
                after_equals: previous == Some('='),
            },
        }
    }
}

fn regex_literal_end(chars: &[char], slash: usize) -> Option<usize> {
    let mut at = slash + 1;
    let mut in_class = false;
    while let Some(&c) = chars.get(at) {
        match c {
            '\n' => return None,
            '\\' => at += 1,
            '[' => in_class = true,
            ']' => in_class = false,
            '/' if !in_class => {
                at += 1;
                while chars.get(at).is_some_and(|c| c.is_ascii_alphabetic()) {
                    at += 1;
                }
                return Some(at);
            }
            _ => {}
        }
        at += 1;
    }
    None
}

fn code_only_lines(source: &str) -> Result<Vec<String>, String> {
    let chars: Vec<char> = source.chars().collect();
    let mut lines = vec![String::new()];
    let mut modes = vec![(
        Mode::Code {
            open_braces_in_template: None,
        },
        1,
    )];
    let mut before = Before::LineStart;
    let mut previous: Option<char> = None;
    let mut at = 0;
    while at < chars.len() {
        let c = chars[at];
        let next = chars.get(at + 1).copied();
        at += 1;
        if c == '\n' {
            lines.push(String::new());
            if matches!(modes.last(), Some((Mode::Quoted(..), _))) {
                modes.pop();
            }
            if matches!(modes.last(), Some((Mode::Code { .. }, _))) {
                before = Before::LineStart;
            }
            previous = None;
            continue;
        }
        let line = lines.len();
        let code = lines.last_mut().expect("one line at least");
        let (mode, _) = modes.last_mut().expect("the code mode at the bottom");
        match mode {
            Mode::BlockComment => {
                if c == '*' && next == Some('/') {
                    at += 1;
                    modes.pop();
                }
            }
            Mode::Quoted(q, start) => {
                if c == '\\' {
                    at += usize::from(next.is_some_and(|n| n != '\n'));
                } else if c == *q {
                    let text: String = chars[*start..at - 1].iter().collect();
                    if date_literal(&text) || policy_date_option(&text) {
                        code.push_str(&text);
                    }
                    code.push(c);
                    modes.pop();
                    before = Before::Operand;
                }
            }
            Mode::Template => match c {
                '\\' => at += usize::from(next.is_some_and(|n| n != '\n')),
                '`' => {
                    code.push(' ');
                    modes.pop();
                    before = Before::Operand;
                }
                '$' if next == Some('{') => {
                    at += 1;
                    code.push(' ');
                    modes.push((
                        Mode::Code {
                            open_braces_in_template: Some(0),
                        },
                        line,
                    ));
                    before = Before::Operator {
                        char: '{',
                        after_equals: false,
                    };
                }
                _ => {}
            },
            Mode::Code {
                open_braces_in_template,
            } => match c {
                '/' if next == Some('/') => {
                    while chars.get(at).is_some_and(|n| *n != '\n') {
                        at += 1;
                    }
                }
                '/' if next == Some('*') => {
                    at += 1;
                    modes.push((Mode::BlockComment, line));
                }
                '/' if before.expects_an_operand()
                    && regex_literal_end(&chars, at - 1).is_some() =>
                {
                    at = regex_literal_end(&chars, at - 1).expect("checked");
                    code.push(' ');
                    before = Before::Operand;
                }
                '\'' | '"' => {
                    code.push(c);
                    modes.push((Mode::Quoted(c, at), line));
                }
                '`' => {
                    code.push(' ');
                    modes.push((Mode::Template, line));
                }
                '}' if *open_braces_in_template == Some(0) => {
                    code.push(' ');
                    modes.pop();
                }
                _ => {
                    match (c, open_braces_in_template.as_mut()) {
                        ('{', Some(depth)) => *depth += 1,
                        ('}', Some(depth)) => *depth -= 1,
                        _ => {}
                    }
                    code.push(c);
                    if !c.is_whitespace() {
                        before =
                            std::mem::replace(&mut before, Before::LineStart).then(c, previous);
                    }
                    previous = Some(c);
                    continue;
                }
            },
        }
        previous = None;
    }
    match &modes[..] {
        [(
            Mode::Code {
                open_braces_in_template: None,
            },
            _,
        )] => Ok(lines),
        [.., (mode, line)] => Err(format!(
            "line {line}: a {} is not closed at the end of the file",
            mode.name()
        )),
        [] => unreachable!("the code mode at the bottom is never popped"),
    }
}

#[derive(Debug)]
struct Token {
    text: String,
    line: usize,
    children: Vec<Token>,
}

fn tokens(lines: &[String]) -> Vec<Token> {
    let mut stack = vec![(String::new(), 0, Vec::new())];
    for (index, line) in lines.iter().enumerate() {
        let line_number = index + 1;
        let mut rest = line.as_str();
        while let Some(c) = rest.chars().next() {
            if c.is_whitespace() {
                rest = &rest[c.len_utf8()..];
                continue;
            }
            if "([{".contains(c) {
                stack.push((c.to_string(), line_number, Vec::new()));
                rest = &rest[1..];
                continue;
            }
            if stack.len() > 1 && ")]}".contains(c) {
                let (text, line, children) = stack.pop().expect("open group");
                stack.last_mut().expect("parent group").2.push(Token {
                    text,
                    line,
                    children,
                });
                rest = &rest[1..];
                continue;
            }
            let length = if matches!(c, '"' | '\'') {
                rest[1..].find(c).map_or(1, |end| end + 2)
            } else if is_ident_char(c) {
                rest.find(|c| !is_ident_char(c)).unwrap_or(rest.len())
            } else {
                ["===", "!==", "=>", "==", "!=", "<=", ">=", "&&", "||", "?."]
                    .into_iter()
                    .find(|op| rest.starts_with(op))
                    .map_or(c.len_utf8(), str::len)
            };
            let text = rest[..length].to_string();
            stack.last_mut().expect("root group").2.push(Token {
                text,
                line: line_number,
                children: Vec::new(),
            });
            rest = &rest[length..];
        }
    }
    stack
        .into_iter()
        .flat_map(|(_, _, children)| children)
        .collect()
}

fn starts_with_year(tokens: &[Token]) -> bool {
    tokens
        .first()
        .is_some_and(|t| t.text.len() == 4 && t.text.bytes().all(|b| b.is_ascii_digit()))
}

fn time(tokens: &[Token], bindings: &Bindings) -> Time {
    if let Some(at) = tokens
        .iter()
        .rposition(|token| matches!(token.text.as_str(), "+" | "-"))
    {
        let (left, right) = (
            time(&tokens[..at], bindings),
            time(&tokens[at + 1..], bindings),
        );
        return match tokens[at].text.as_str() {
            "+" => left.add_offset(right),
            _ if left.calendar && right.calendar => left.elapsed(),
            _ => left.merge(right),
        };
    }
    if let Some(at) = tokens
        .iter()
        .rposition(|token| matches!(token.text.as_str(), "*" | "/" | "%"))
    {
        return time(&tokens[..at], bindings).scaled(time(&tokens[at + 1..], bindings));
    }
    let mut value = Time::default();
    for (at, token) in tokens.iter().enumerate() {
        let text = &token.text;
        let next = tokens.get(at + 1);
        value = value.merge(time(&token.children, bindings));
        let property = matches!(
            tokens.get(at.wrapping_sub(1)).map(|t| t.text.as_str()),
            Some("." | "?.")
        );
        if !property {
            value = value.merge(bindings.get(text).copied().unwrap_or_default());
        }
        if property
            && matches!(text.as_str(), "getFullYear" | "getUTCFullYear")
            && next.is_some_and(|t| t.text == "(")
        {
            value.format = Some(DateFormat::Year);
        }
        value.period |= is_period_name(text);
        value = value.with_date_literal(text.trim_matches(['"', '\'']));
        if text == "Date" {
            let is_new = tokens
                .get(at.wrapping_sub(1))
                .is_some_and(|t| t.text == "new")
                || at >= 3 && tokens[at - 3].text == "new" && tokens[at - 1].text == ".";
            if is_new {
                value.calendar |= next.is_none_or(|t| t.text != "(" || t.children.is_empty());
                value.fixed |= next.is_some_and(|t| {
                    t.text == "("
                        && t.children.get(1).is_some_and(|second| second.text == ",")
                        && t.children.len() >= 3
                        && starts_with_year(&t.children)
                });
            } else if next.is_some_and(|t| t.text == "(")
                || next.is_some_and(|t| t.text == ".")
                    && tokens.get(at + 2).is_some_and(|t| t.text == "now")
            {
                value.calendar = true;
            } else if next.is_some_and(|t| t.text == ".")
                && tokens.get(at + 2).is_some_and(|t| t.text == "UTC")
            {
                value.fixed |= tokens
                    .get(at + 3)
                    .is_some_and(|t| starts_with_year(&t.children));
            }
        }
    }
    value
}

fn is_boundary(t: &Token) -> bool {
    // These tokens end the immediate operands of a comparison at the current grouping level.
    matches!(
        t.text.as_str(),
        ";" | "," | "{" | "&&" | "||" | "?" | ":" | "=" | "=>" | "return" | "case"
    )
}

fn definition_end(tokens: &[Token], start: usize) -> usize {
    let line = tokens[start].line;
    tokens
        .iter()
        .enumerate()
        .skip(start + 1)
        .find(|(_, t)| {
            matches!(t.text.as_str(), ";" | ",")
                || t.line > line
                    && matches!(
                        t.text.as_str(),
                        "const" | "let" | "var" | "if" | "return" | "switch"
                    )
        })
        .map_or(tokens.len(), |(i, _)| i)
}

fn scan(tokens: &[Token], bindings: &mut Bindings, found: &mut Vec<Finding>) {
    for (at, token) in tokens.iter().enumerate() {
        let line = token.line;
        let tail = &tokens[at + 1..];
        let next = tail.first();
        let text = token.text.as_str();
        if matches!(text, "const" | "let" | "var") {
            let end = definition_end(tokens, at);
            let definition = &tokens[at + 1..end];
            if let Some((eq, _)) = definition.iter().enumerate().find(|(_, t)| t.text == "=") {
                let value = time(&definition[eq + 1..], bindings);
                if let Some(name) = definition.first() {
                    if name.text == "{"
                        && definition[eq + 1..]
                            .last()
                            .is_some_and(|t| t.text == "Date")
                    {
                        for names in name.children.split(|t| t.text == ",") {
                            if names.first().is_some_and(|t| t.text == "now") {
                                let binding = match names {
                                    [_, colon, alias, ..] if colon.text == ":" => &alias.text,
                                    [name, ..] => &name.text,
                                    [] => continue,
                                };
                                bindings.insert(
                                    binding.clone(),
                                    Time {
                                        calendar: true,
                                        ..Time::default()
                                    },
                                );
                            }
                        }
                    } else {
                        bindings.insert(name.text.clone(), value);
                    }
                }
            }
        }
        if matches!(text, "===" | "!==" | "==" | "!=" | "<" | ">" | "<=" | ">=") {
            let start = tokens[..at]
                .iter()
                .rposition(is_boundary)
                .map_or(0, |i| i + 1);
            let end = tail.iter().position(is_boundary).unwrap_or(tail.len());
            let left = time(&tokens[start..at], bindings);
            let right = time(&tail[..end], bindings);
            if left.crosses(right) || right.crosses(left) {
                found.push(Finding {
                    line,
                    text: DATE_COMPARISON.into(),
                });
            }
        }
        if text == "switch" {
            if let [subject, body, ..] = tail {
                if subject.text == "(" && body.text == "{" {
                    let value = time(&subject.children, bindings);
                    for pair in body.children.windows(2) {
                        let label = pair[1].text.trim_matches(['"', '\'']);
                        if pair[0].text == "case" && value.matches_date(label) {
                            found.push(Finding {
                                line: pair[1].line,
                                text: DATE_SWITCH.into(),
                            });
                        }
                    }
                }
            }
        }
        let option = text.trim_matches(['"', '\'']);
        if option != text && policy_date_option(option) && next.is_some_and(|t| t.text == ":") {
            found.push(option_finding(line, option));
        }
        if !token.children.is_empty() {
            if token.text == "{" {
                scan(&token.children, &mut bindings.clone(), found);
            } else {
                scan(&token.children, bindings, found);
            }
        }
    }
}

pub fn find(source: &str) -> Result<Vec<Finding>, String> {
    let tokens = tokens(&code_only_lines(source)?);
    let mut found = Vec::new();
    scan(&tokens, &mut Bindings::new(), &mut found);
    Ok(found)
}
