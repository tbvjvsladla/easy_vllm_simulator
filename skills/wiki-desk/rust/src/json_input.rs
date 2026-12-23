use agent_runtime_support::serde_json::{self, Value};

pub(crate) fn parse_json(text: &str) -> Result<Value, String> {
    serde_json::from_str(text).map_err(|error| syntax_error(text, &error))
}

fn syntax_error(text: &str, error: &serde_json::Error) -> String {
    let description = error.to_string();
    let code = description.split(" at line ").next().unwrap();
    let last_line: usize = text
        .split_inclusive('\n')
        .take(error.line().saturating_sub(1))
        .map(str::len)
        .sum();
    let mut at = last_line + error.column().saturating_sub(1);
    if error.is_eof() {
        at = text.len();
    }
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    let prior = text[..at].trim_end_matches([' ', '\t', '\r', '\n']);
    let location = |detail: &str, at: usize| {
        let prefix = &text[..at];
        let mut line = 1;
        let mut column = 1;
        let mut cr = false;
        for ch in prefix.chars() {
            match ch {
                '\r' => {
                    line += 1;
                    column = 1;
                }
                '\n' => {
                    line += usize::from(!cr);
                    column = 1;
                }
                _ => column += ch.len_utf16(),
            }
            cr = ch == '\r';
        }
        format!(
            "{detail} in JSON at position {} (line {line} column {column})",
            prefix.encode_utf16().count()
        )
    };
    let detail = match code {
        "key must be a string" | "EOF while parsing an object" if prior.ends_with('{') => {
            "Expected property name or '}'"
        }
        "key must be a string" | "trailing comma"
            if prior.ends_with(',')
                && (code != "trailing comma" || text[at..].starts_with('}')) =>
        {
            "Expected double-quoted property name"
        }
        "expected `:`" => "Expected ':' after property name",
        "expected `,` or `}`" => "Expected ',' or '}' after property value",
        "expected `,` or `]`" => "Expected ',' or ']' after array element",
        "trailing characters" => {
            return location("Unexpected non-whitespace character after JSON", at)
                .replace("after JSON in JSON", "after JSON")
        }
        "control character (\\u0000-\\u001F) found while parsing a string" => {
            "Bad control character in string literal"
        }
        "invalid escape" => "Bad escaped character",
        "invalid unicode code point" => "Bad Unicode escape",
        "EOF while parsing a string" if !prior.ends_with('\\') => "Unterminated string",
        "invalid number" if prior.ends_with('.') => "Unterminated fractional number",
        "invalid number" if prior.ends_with(['e', 'E', '+']) => "Exponent part is missing a number",
        "invalid number" if prior.ends_with('0') => "Unexpected number",
        _ => return unexpected(text, at, error.is_eof()),
    };
    location(detail, at)
}

fn unexpected(text: &str, at: usize, eof: bool) -> String {
    if eof || at == text.len() {
        return "Unexpected end of JSON input".into();
    }
    if matches!(text, "undefined" | "NaN" | "Infinity" | "[object Object]") {
        return format!("\"{text}\" is not valid JSON");
    }
    let char_at = text[at..].chars().next().unwrap();
    let units: Vec<_> = text.encode_utf16().collect();
    let at = text[..at].encode_utf16().count();
    let snippet = if units.len() < 21 {
        format!("\"{text}\"")
    } else {
        let start = at.saturating_sub(10);
        let end = units.len().min(at + 10);
        let left = if start == 0 { "" } else { "..." };
        let right = if end == units.len() { "" } else { "..." };
        format!(
            "{left}\"{}\"{right}",
            String::from_utf16_lossy(&units[start..end])
        )
    };
    format!("Unexpected token '{char_at}', {snippet} is not valid JSON")
}
