//! Ordered JSON at the recipe operation and fixture boundaries.

use crate::model_files::wire_text;
use crate::pyexpr::{exception, Res};
use agent_runtime_support::text::Failure;
use agent_runtime_support::json::call::{Signature, Source};
use agent_runtime_support::json::wire::{self, Record, Text};
use agent_runtime_support::decimal::{float_from_int, int_from_float};
use agent_runtime_support::text::CodePointString as PyStr;
use agent_runtime_support::repr_text::exact::float_repr;
use num_bigint::BigInt;
use std::borrow::Cow;
use std::fmt::Write;

pub type Members = Vec<(Text<'static>, Record)>;

pub trait ObjectFields {
    fn field(&self, key: &str) -> Option<&Record>;
    fn set(&mut self, key: &str, value: Record);
}

impl ObjectFields for Members {
    fn field(&self, key: &str) -> Option<&Record> {
        self.iter()
            .find(|(name, _)| name.as_str() == Some(key))
            .map(|(_, value)| value)
    }

    fn set(&mut self, key: &str, value: Record) {
        crate::model_files::set_record_field(self, key, value);
    }
}

pub fn string(value: &str) -> Record {
    Record::String(value.to_owned().into())
}

pub fn text(value: &PyStr) -> Text<'static> {
    Text::from_code_points(value.code_points().to_vec())
}

pub(crate) fn code_text(value: &PyStr) -> Record {
    Record::String(text(value))
}

pub fn integer(value: impl ToString) -> Record {
    Record::Integer(value.to_string())
}

pub fn object<const N: usize>(fields: [(&str, Record); N]) -> Record {
    Record::Object(
        fields
            .into_iter()
            .map(|(key, value)| (key.to_owned().into(), value))
            .collect(),
    )
}

pub fn parse_str(input: &str) -> Result<Record, Failure> {
    let document = wire::from_str(input).map_err(crate::model_files::wire_failure)?;
    Ok(Record::decode(document.root()))
}

pub fn parse(input: &PyStr) -> Result<Record, Failure> {
    let bytes = input
        .to_surrogateescape_bytes()
        .map_err(|error| Failure::new("UnicodeEncodeError", &error.message()))?;
    let document = wire::from_stdin(&bytes).map_err(crate::model_files::wire_failure)?;
    Ok(Record::decode(document.root()))
}

pub fn truthy(value: &Record) -> bool {
    match value {
        Record::Null => false,
        Record::Bool(flag) => *flag,
        Record::Integer(digits) => digits != "0",
        Record::Float(number) => *number != 0.0,
        Record::String(text) => text.code_points().next().is_some(),
        Record::Array(items) => !items.is_empty(),
        Record::Object(fields) => !fields.is_empty(),
    }
}

/// Bind an already-decoded call without copying supplied arguments.
pub fn bind<'a>(
    signature: &Signature,
    args: &'a [Record],
    kwargs: &'a Members,
) -> Result<Vec<Cow<'a, Record>>, Failure> {
    let sources = signature
        .sources(args.len(), kwargs.iter().map(|(name, _)| name))
        .map_err(|error| {
            Failure::with_message("TypeError", PyStr::from_code_points(error.message_points()))
        })?;
    Ok(signature
        .params
        .iter()
        .zip(sources)
        .map(|(param, source)| match source {
            Source::Positional(index) => Cow::Borrowed(&args[index]),
            Source::Keyword(index) => Cow::Borrowed(&kwargs[index].1),
            Source::Default => Cow::Owned(Record::from(param.default.expect("bound default")())),
        })
        .collect())
}

#[derive(Clone, Copy)]
pub enum Layout {
    Compact,
    Tight,
    Pretty(usize),
}

/// JSONL uses ASCII escapes, while CLI text can carry original code points.
pub fn render(value: &Record, ascii: bool, layout: Layout) -> Result<PyStr, Failure> {
    fn quote(out: &mut Vec<u32>, text: &Text<'_>, ascii: bool) {
        out.push(u32::from('"'));
        for point in text.code_points() {
            let escape = match point {
                0x22 => r#"\""#,
                0x5c => r"\\",
                0x08 => r"\b",
                0x0c => r"\f",
                0x0a => r"\n",
                0x0d => r"\r",
                0x09 => r"\t",
                _ if point < 0x20 || (ascii && point >= 0x7f) => {
                    let mut escape = String::new();
                    if point <= 0xffff {
                        write!(escape, "\\u{point:04x}").expect("writing a string");
                    } else {
                        let high = 0xd800 + ((point - 0x10000) >> 10);
                        let low = 0xdc00 + ((point - 0x10000) & 0x3ff);
                        write!(escape, "\\u{high:04x}\\u{low:04x}").expect("writing a string");
                    }
                    add(out, &escape);
                    continue;
                }
                _ => {
                    out.push(point);
                    continue;
                }
            };
            add(out, escape);
        }
        out.push(u32::from('"'));
    }

    fn add(out: &mut Vec<u32>, text: &str) {
        out.extend(text.chars().map(u32::from));
    }

    fn newline(out: &mut Vec<u32>, depth: usize, indent: usize) {
        out.push(u32::from('\n'));
        out.extend(std::iter::repeat_n(u32::from(' '), depth * indent));
    }

    fn sequence<T>(
        out: &mut Vec<u32>,
        items: &[T],
        delimiters: (&str, &str),
        depth: usize,
        layout: Layout,
        mut item: impl FnMut(&mut Vec<u32>, &T) -> Result<(), Failure>,
    ) -> Result<(), Failure> {
        if matches!(layout, Layout::Pretty(_)) && depth >= 995 {
            return Err(too_deep());
        }
        add(out, delimiters.0);
        for (index, value) in items.iter().enumerate() {
            if index > 0 {
                add(
                    out,
                    if matches!(layout, Layout::Compact) {
                        ", "
                    } else {
                        ","
                    },
                );
            }
            if let Layout::Pretty(width) = layout {
                newline(out, depth + 1, width);
            }
            item(out, value)?;
        }
        if let Layout::Pretty(width) = layout {
            if !items.is_empty() {
                newline(out, depth, width);
            }
        }
        add(out, delimiters.1);
        Ok(())
    }

    fn too_deep() -> Failure {
        Failure::new(
            "RecursionError",
            "RecursionError: maximum recursion depth exceeded",
        )
    }

    fn format(
        out: &mut Vec<u32>,
        value: &Record,
        ascii: bool,
        layout: Layout,
        depth: usize,
    ) -> Result<(), Failure> {
        match value {
            Record::Null => add(out, "null"),
            Record::Bool(flag) => add(out, if *flag { "true" } else { "false" }),
            Record::Integer(digits) => {
                let count = digits.trim_start_matches('-').len();
                if count > 4300 {
                    return Err(Failure::new(
                        "ValueError",
                        "ValueError: Exceeds the limit (4300 digits) for integer string conversion; use sys.set_int_max_str_digits() to increase the limit",
                    ));
                }
                add(out, if digits == "-0" { "0" } else { digits });
            }
            Record::Float(_) if matches!(layout, Layout::Pretty(_)) && depth >= 995 => {
                return Err(too_deep());
            }
            Record::Float(number) if number.is_nan() => add(out, "NaN"),
            Record::Float(number) if *number == f64::INFINITY => add(out, "Infinity"),
            Record::Float(number) if *number == f64::NEG_INFINITY => add(out, "-Infinity"),
            Record::Float(number) => add(out, &float_repr(*number)),
            Record::String(text) => quote(out, text, ascii),
            Record::Array(items) => {
                sequence(out, items, ("[", "]"), depth, layout, |out, item| {
                    format(out, item, ascii, layout, depth + 1)
                })?
            }
            Record::Object(fields) => sequence(
                out,
                fields,
                ("{", "}"),
                depth,
                layout,
                |out, (name, value)| {
                    quote(out, name, ascii);
                    add(
                        out,
                        if matches!(layout, Layout::Tight) {
                            ":"
                        } else {
                            ": "
                        },
                    );
                    format(out, value, ascii, layout, depth + 1)
                },
            )?,
        }
        Ok(())
    }

    let mut output = Vec::new();
    format(&mut output, value, ascii, layout, 0)?;
    Ok(PyStr::from_code_points(output))
}

pub struct Request {
    pub id: Record,
    pub operation: String,
    pub args: Vec<Record>,
    pub kwargs: Members,
    pub globals: Option<Record>,
    pub extras: Members,
}


pub fn request(line: &PyStr) -> Result<Request, Record> {
    request_with(line, &["globals"])
}

pub(crate) fn request_with(line: &PyStr, extras: &[&str]) -> Result<Request, Record> {
    use crate::api::{read_request, request_bytes, WireRequest};
    let bytes = request_bytes(line).map_err(|message| request_error(Record::Null, &message))?;
    let document = read_request(&bytes).map_err(|message| request_error(Record::Null, &message))?;
    let request = WireRequest::parse(&document, Some(extras)).map_err(|(id, message)| {
        request_error(id.map_or(Record::Null, Record::decode), &message)
    })?;
    Ok(Request {
        id: Record::decode(request.id),
        operation: request.operation.to_owned(),
        args: request.args.iter().map(Record::decode).collect(),
        kwargs: request
            .kwargs
            .iter()
            .map(|(key, value)| (key.clone().into_owned(), Record::decode(value)))
            .collect(),
        globals: request.members.get("globals").map(Record::decode),
        extras: extras.iter().filter_map(|key| {
            request.members.get(key).map(|value| ((*key).to_owned().into(), Record::decode(value)))
        }).collect(),
    })
}

fn request_error(id: Record, message: &str) -> Record {
    reply(
        id,
        [
            ("kind", string("exception")),
            ("type", string("RequestError")),
            ("message", string(message)),
        ],
        Vec::new(),
        Vec::new(),
    )
}

pub fn reply(
    id: Record,
    outcome: impl IntoIterator<Item = (&'static str, Record)>,
    args: Vec<Record>,
    kwargs: Members,
) -> Record {
    let mut row = vec![("id".to_owned().into(), id)];
    row.extend(
        outcome
            .into_iter()
            .map(|(key, value)| (key.to_owned().into(), value)),
    );
    row.extend([
        ("stdout".to_owned().into(), string("")),
        ("stderr".to_owned().into(), string("")),
        ("args_after".to_owned().into(), Record::Array(args)),
        ("kwargs_after".to_owned().into(), Record::Object(kwargs)),
    ]);
    Record::Object(row)
}

pub fn exception_fields(raised: &crate::escalation::Raised) -> [(&'static str, Record); 4] {
    [
        ("kind", string("exception")),
        ("type", string(&raised.class)),
        ("message", Record::String(text(&raised.message))),
        (
            "exception_chain",
            raised.chain_record(),
        ),
    ]
}

pub fn response(
    id: Record,
    outcome: Result<Record, crate::escalation::Raised>,
    args: Vec<Record>,
    kwargs: Members,
) -> Record {
    match outcome {
        Ok(value) => reply(
            id,
            [("kind", string("value")), ("value", value)],
            args,
            kwargs,
        ),
        Err(raised) => reply(id, exception_fields(&raised), args, kwargs),
    }
}

pub fn render_line(row: &Record) -> Result<String, Failure> {
    render(row, true, Layout::Compact).map(|text| text.to_utf8().expect("ASCII JSON"))
}

pub fn evaluate_jsonl(
    input: &[u8],
    mut respond: impl FnMut(&PyStr) -> Record,
) -> Result<Vec<u8>, Failure> {
    let mut out = Vec::new();
    for piece in input.split(|&byte| byte == b'\n') {
        let line = PyStr::from_surrogateescape(piece);
        if line.strip().is_empty() {
            continue;
        }
        out.extend_from_slice(render_line(&respond(&line))?.as_bytes());
        out.push(b'\n');
    }
    Ok(out)
}

/// The order and boundaries of the original indented JSON writes matter
/// when a text chunk cannot be encoded or a buffered file write fails.
pub fn write_json_chunks<E>(
    value: &Record,
    indent: usize,
    mut sink: impl FnMut(&PyStr) -> Result<(), E>,
    dump_error: impl Fn(Failure) -> E,
) -> Result<(), E> {
    fn walk<E>(
        value: &Record,
        level: usize,
        indent: usize,
        sink: &mut impl FnMut(&PyStr) -> Result<(), E>,
        dump_error: &impl Fn(Failure) -> E,
    ) -> Result<(), E> {
        let too_deep = || {
            dump_error(Failure::new(
                "RecursionError",
                "RecursionError: maximum recursion depth exceeded",
            ))
        };
        if matches!(
            value,
            Record::Array(_) | Record::Object(_) | Record::Float(_)
        ) && level >= 995
        {
            return Err(too_deep());
        }
        let newline = |depth| format!("\n{}", " ".repeat(indent * depth));
        let scalar = |value: &Record| render(value, false, Layout::Compact).map_err(dump_error);
        match value {
            Record::Array(items) if !items.is_empty() => {
                let padding = newline(level + 1);
                for (index, item) in items.iter().enumerate() {
                    let mut prefix = PyStr::new(if index == 0 { "[" } else { "," });
                    prefix.push_str(&padding);
                    if matches!(item, Record::Float(_)) && level + 1 >= 995 {
                        return Err(too_deep());
                    }
                    if matches!(item, Record::Array(_) | Record::Object(_)) {
                        sink(&prefix)?;
                        walk(item, level + 1, indent, sink, dump_error)?;
                    } else {
                        prefix.push_py(&scalar(item)?);
                        sink(&prefix)?;
                    }
                }
                sink(&PyStr::new(&newline(level)))?;
                sink(&PyStr::new("]"))
            }
            Record::Object(fields) if !fields.is_empty() => {
                let padding = newline(level + 1);
                sink(&PyStr::new("{"))?;
                sink(&PyStr::new(&padding))?;
                for (index, (key, item)) in fields.iter().enumerate() {
                    if index != 0 {
                        sink(&PyStr::new(&format!(",{padding}")))?;
                    }
                    sink(&scalar(&Record::String(key.clone()))?)?;
                    sink(&PyStr::new(": "))?;
                    walk(item, level + 1, indent, sink, dump_error)?;
                }
                sink(&PyStr::new(&newline(level)))?;
                sink(&PyStr::new("}"))
            }
            _ => sink(&scalar(value)?),
        }
    }
    walk(value, 0, indent, &mut sink, &dump_error)
}

pub(crate) fn project(value: &Record) -> Result<agent_runtime_support::serde_json::Value, String> {
    use agent_runtime_support::serde_json::{Map, Value};
    fn visit(value: &Record, path: &mut String) -> Result<Value, String> {
        let keep = path.len();
        let surrogate = |path: &str| format!("{path}: a string with a lone surrogate is not UTF-8");
        match value {
            Record::Array(items) => {
                let mut output = Vec::with_capacity(items.len());
                for (index, item) in items.iter().enumerate() {
                    write!(path, "[{index}]").expect("writing a string");
                    output.push(visit(item, path)?);
                    path.truncate(keep);
                }
                Ok(Value::Array(output))
            }
            Record::Object(fields) => {
                let mut output = Map::new();
                for (key, item) in fields {
                    let key = key.as_str().ok_or_else(|| surrogate(path))?;
                    path.push('.');
                    path.push_str(key);
                    output.insert(key.to_owned(), visit(item, path)?);
                    path.truncate(keep);
                }
                Ok(Value::Object(output))
            }
            scalar => scalar.project().ok_or_else(|| match scalar {
                Record::Integer(digits) => format!(
                    "{path}: an integer of {} digits does not fit i64 or u64",
                    digits.trim_start_matches('-').len()
                ),
                Record::Float(_) => format!("{path}: a NaN or infinite float is not JSON"),
                Record::String(_) => surrogate(path),
                _ => unreachable!("all other scalars fit JSON"),
            }),
        }
    }
    visit(value, &mut "$".to_owned())
}

pub(crate) fn int_of(value: &Record) -> Res<BigInt> {
    use agent_runtime_support::decimal::int_from_points;
    match value {
        Record::Bool(flag) => Ok(BigInt::from(*flag)),
        Record::Integer(digits) => Ok(digits.parse().expect("validated integer")),
        Record::Float(number) => int_from_float(*number).map_err(exception),
        Record::String(text) => int_from_points(&text.code_points().collect::<Vec<_>>()).map_err(exception),
        other => Err(Failure::new(
            "TypeError",
            &format!(
                "int() argument must be a string, a bytes-like object or a real number, not '{}'",
                other.type_name()
            ),
        )),
    }
}

pub(crate) fn float_of(value: &Record) -> Res<f64> {
    use agent_runtime_support::decimal::float_from_points;
    match value {
        Record::Bool(flag) => Ok(f64::from(*flag)),
        Record::Integer(digits) => {
            float_from_int(&digits.parse().expect("validated integer")).map_err(exception)
        }
        Record::Float(number) => Ok(*number),
        Record::String(text) => float_from_points(&text.code_points().collect::<Vec<_>>()).map_err(exception),
        other => Err(Failure::new(
            "TypeError",
            &format!(
                "float() argument must be a string or a real number, not '{}'",
                other.type_name()
            ),
        )),
    }
}

pub(crate) fn mapping(value: &Record) -> Res<&Members> {
    match value {
        Record::Object(fields) => Ok(fields),
        other => Err(Failure::new(
            "AttributeError",
            &format!("'{}' object has no attribute 'get'", other.type_name()),
        )),
    }
}

pub(crate) fn get<'a>(value: &'a Record, key: &str) -> Res<&'a Record> {
    Ok(mapping(value)?.field(key).unwrap_or(&Record::Null))
}

pub(crate) fn item<'a>(value: &'a Record, key: &str) -> Res<&'a Record> {
    let message = match value {
        Record::Object(fields) => {
            return fields.field(key).ok_or_else(|| crate::pyexpr::missing_key(key))
        }
        Record::Array(_) => "list indices must be integers or slices, not str".to_owned(),
        Record::String(_) => "string indices must be integers, not 'str'".to_owned(),
        other => format!("'{}' object is not subscriptable", other.type_name()),
    };
    Err(Failure::new("TypeError", &message))
}

pub(crate) fn items(value: &Record) -> Res<Cow<'_, [Record]>> {
    match value {
        Record::Array(items) => Ok(Cow::Borrowed(items)),
        Record::Object(fields) => Ok(Cow::Owned(
            fields.iter().map(|(key, _)| Record::String(key.clone())).collect(),
        )),
        Record::String(text) => Ok(Cow::Owned(
            text.code_points()
                .map(|point| Record::String(Text::from_code_points(vec![point])))
                .collect(),
        )),
        other => Err(Failure::new(
            "TypeError",
            &format!("'{}' object is not iterable", other.type_name()),
        )),
    }
}

pub(crate) fn display(value: &Record) -> PyStr {
    match value {
        Record::String(text) => wire_text(text),
        other => PyStr::new(&other.repr()),
    }
}

pub(crate) fn stripped_lower(value: &Record) -> Res<PyStr> {
    match value {
        Record::String(text) => Ok(crate::pyexpr::lower(&wire_text(text).strip())),
        other => Err(Failure::new(
            "AttributeError",
            &format!("'{}' object has no attribute 'strip'", other.type_name()),
        )),
    }
}

pub(crate) fn optional_field<'a>(
    value: &'a Record,
    key: &str,
    default: Record,
) -> Res<Cow<'a, Record>> {
    Ok(mapping(value)?.field(key).map_or(Cow::Owned(default), Cow::Borrowed))
}

pub(crate) fn is_null(value: &Record) -> bool {
    matches!(value, Record::Null)
}

/// Python distinguishes an integer product from a floating product.
enum Scalar {
    Integer(BigInt),
    Float(f64),
}

impl Scalar {
    fn of(value: &Record) -> Option<Self> {
        Some(match value {
            Record::Bool(flag) => Self::Integer(BigInt::from(*flag)),
            Record::Integer(digits) => Self::Integer(digits.parse().expect("validated integer")),
            Record::Float(number) => Self::Float(*number),
            _ => return None,
        })
    }

    fn float(&self) -> Res<f64> {
        match self {
            Self::Integer(number) => float_from_int(number).map_err(exception),
            Self::Float(number) => Ok(*number),
        }
    }
}

fn unsupported(operator: &str, left_type: &str, right_type: &str) -> Failure {
    Failure::new("TypeError", &format!(
        "unsupported operand type(s) for {operator}: '{left_type}' and '{right_type}'"
    ))
}

fn repeat_sequence(value: &Record, count: &BigInt) -> Option<Res<Record>> {
    let length = match value {
        Record::Array(values) => values.len(),
        Record::String(value) => value.code_points().count(),
        _ => return None,
    };
    Some((|| {
        let count = i64::try_from(count).map_err(|_| {
            Failure::new("OverflowError", "cannot fit 'int' into an index-sized integer")
        })?;
        let count = usize::try_from(count.max(0)).expect("nonnegative index");
        let total = length.checked_mul(count).filter(|&n| i64::try_from(n).is_ok());
        let memory_error = |_| Failure::new("MemoryError", "");
        match value {
            Record::Array(values) => {
                let mut repeated = Vec::new();
                repeated.try_reserve_exact(total.ok_or_else(|| Failure::new("MemoryError", ""))?)
                    .map_err(memory_error)?;
                if length != 0 {
                    for _ in 0..count {
                        repeated.extend(values.iter().cloned());
                    }
                }
                Ok(Record::Array(repeated))
            }
            Record::String(value) => {
                let total = total.ok_or_else(|| Failure::new("OverflowError", "repeated string is too long"))?;
                let mut repeated = Vec::new();
                repeated.try_reserve_exact(total).map_err(memory_error)?;
                if length != 0 {
                    let points = value.code_points();
                    for _ in 0..count {
                        repeated.extend(points.clone());
                    }
                }
                Ok(Record::String(Text::from_code_points(repeated)))
            }
            _ => unreachable!("the value was checked as a sequence"),
        }
    })())
}

pub(crate) fn multiply(left: &Record, right: &Record) -> Res<Record> {
    let a = Scalar::of(left);
    let b = Scalar::of(right);
    match (a, b) {
        (Some(Scalar::Integer(a)), Some(Scalar::Integer(b))) => Ok(integer(a * b)),
        (Some(a), Some(b)) => Ok(Record::Float(a.float()? * b.float()?)),
        (Some(Scalar::Integer(count)), None) => repeat_sequence(right, &count)
            .unwrap_or_else(|| Err(unsupported("*", left.type_name(), right.type_name()))),
        (None, Some(Scalar::Integer(count))) => repeat_sequence(left, &count)
            .unwrap_or_else(|| Err(unsupported("*", left.type_name(), right.type_name()))),
        (None, Some(Scalar::Float(_))) | (Some(Scalar::Float(_)), None)
            if matches!(left, Record::Array(_) | Record::String(_))
                || matches!(right, Record::Array(_) | Record::String(_)) =>
        {
            Err(Failure::new("TypeError", "can't multiply sequence by non-int of type 'float'"))
        }
        _ => Err(unsupported("*", left.type_name(), right.type_name())),
    }
}

pub(crate) fn subtract_float(left: &Record, right: f64) -> Res<f64> {
    let left = Scalar::of(left).ok_or_else(|| unsupported("-", left.type_name(), "float"))?;
    Ok(left.float()? - right)
}

pub(crate) fn float_div(left: f64, right: &Record) -> Res<f64> {
    let divisor = Scalar::of(right).ok_or_else(|| unsupported("/", "float", right.type_name()))?;
    let divisor = divisor.float()?;
    if divisor == 0.0 {
        Err(Failure::new("ZeroDivisionError", "float division by zero"))
    } else {
        Ok(left / divisor)
    }
}

pub(crate) fn div_by_4096(value: &Record) -> Res<f64> {
    match Scalar::of(value) {
        Some(Scalar::Integer(number)) => crate::pyexpr::int_div_power_of_two(&number, 12),
        Some(Scalar::Float(number)) => Ok(number / 4096.0),
        None => Err(unsupported("/", value.type_name(), "int")),
    }
}

pub(crate) fn float_le(left: f64, right: &Record) -> Res<bool> {
    let operand = Scalar::of(right).ok_or_else(|| Failure::new(
        "TypeError",
        &format!("'<=' not supported between instances of 'float' and '{}'", right.type_name()),
    ))?;
    Ok(match operand {
        Scalar::Float(right) => left <= right,
        Scalar::Integer(_) if left == f64::NEG_INFINITY => true,
        Scalar::Integer(_) if !left.is_finite() => false,
        Scalar::Integer(right) => {
            let integral = int_from_float(left).expect("finite float");
            integral < right || (integral == right && left.fract() <= 0.0)
        }
    })
}

pub(crate) fn subtract(left: &Record, right: &Record) -> Res<Record> {
    match (Scalar::of(left), Scalar::of(right)) {
        (Some(Scalar::Integer(a)), Some(Scalar::Integer(b))) => Ok(integer(a - b)),
        (Some(a), Some(b)) => Ok(Record::Float(a.float()? - b.float()?)),
        _ => Err(unsupported("-", left.type_name(), right.type_name())),
    }
}

pub(crate) fn float_gt(left: f64, right: &Record) -> Res<bool> {
    match Scalar::of(right) {
        Some(Scalar::Float(right)) => Ok(left > right),
        Some(Scalar::Integer(_)) if left.is_nan() => Ok(false),
        Some(Scalar::Integer(_)) => float_le(left, right).map(|le| !le),
        None => Err(Failure::new(
            "TypeError",
            &format!("'>' not supported between instances of 'float' and '{}'", right.type_name()),
        )),
    }
}

pub(crate) fn ensure_hashable(value: &Record) -> Res<()> {
    if matches!(value, Record::Array(_) | Record::Object(_)) {
        Err(Failure::new("TypeError", &format!("unhashable type: '{}'", value.type_name())))
    } else {
        Ok(())
    }
}

pub(crate) fn equal(left: &Record, right: &Record) -> bool {
    match (Scalar::of(left), Scalar::of(right)) {
        (Some(Scalar::Integer(a)), Some(Scalar::Integer(b))) => return a == b,
        (Some(Scalar::Float(a)), Some(Scalar::Float(b))) => return a == b,
        (Some(Scalar::Integer(a)), Some(Scalar::Float(b)))
        | (Some(Scalar::Float(b)), Some(Scalar::Integer(a))) => {
            return b.is_finite() && b.fract() == 0.0 && int_from_float(b).is_ok_and(|b| a == b);
        }
        _ => {}
    }
    match (left, right) {
        (Record::Array(a), Record::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| equal(a, b))
        }
        (Record::Object(a), Record::Object(b)) => {
            a.len() == b.len() && a.iter().all(|(name, left)| {
                b.iter().find(|(key, _)| key == name).is_some_and(|(_, right)| equal(left, right))
            })
        }
        _ => left == right,
    }
}

pub(crate) fn compare_integer(
    value: &Record,
    right: &BigInt,
    operator: &str,
) -> Res<Option<std::cmp::Ordering>> {
    use std::cmp::Ordering;
    let Some(left) = Scalar::of(value) else {
        return Err(Failure::new("TypeError", &format!(
            "'{operator}' not supported between instances of '{}' and 'int'",
            value.type_name()
        )));
    };
    Ok(match left {
        Scalar::Integer(left) => Some(left.cmp(right)),
        Scalar::Float(left) if left.is_nan() => None,
        Scalar::Float(left) if left == f64::NEG_INFINITY => Some(Ordering::Less),
        Scalar::Float(left) if left == f64::INFINITY => Some(Ordering::Greater),
        Scalar::Float(left) => {
            let whole = int_from_float(left).expect("finite float");
            Some(whole.cmp(right).then_with(|| {
                if left.fract() < 0.0 {
                    Ordering::Less
                } else if left.fract() > 0.0 {
                    Ordering::Greater
                } else {
                    Ordering::Equal
                }
            }))
        }
    })
}
