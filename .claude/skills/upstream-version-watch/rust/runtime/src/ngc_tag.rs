//! The five functions of `resolve_ngc_tag.py` (`release_tuple`, `norm`, `is_tuple_prefix`, `inspect_env`, `gen_candidates`) as business functions
//! over typed Python values. Each returns the typed result of the call (the value and, when it IS an input object, that input's origin) or the
//! exception the original raises, with the constructor arguments and the attributes the saved originals record (`name`/`obj` of an
//! `AttributeError`).
//!
//! Semantics kept from the original, not substituted by `packaging`:
//!
//! * `release_tuple`: `re.match(r"^\s*v?(\d+(?:\.\d+)*)", str(v))` of a `str` pattern (Unicode `\s` and `\d`), each dot-separated segment through
//!   `int()` (any Unicode decimal digit, the 4300-digit limit) in order, so a limit `ValueError` of the first offending segment is raised.
//! * `norm`: the joined release (`str` of each integer), or the ORIGINAL object (same identity) when nothing parses.
//! * `is_tuple_prefix`: Python `==`, `len()` and slicing of whatever it is given (a `TypeError` for an unsized or unsliceable operand).
//! * `gen_candidates`: `start.split(".")` unpacked from a lazy generator of `int(x)` (conversion, not-enough/too-many unpack errors in the
//!   original's order), `range(months)` (only an integer or a `bool`), `{n:02d}` formatting of arbitrary-precision numbers.
//! * `inspect_env`: the exact `docker buildx imagetools inspect` command through the [`Docker`] boundary, both streams strictly decoded with
//!   universal newlines before the return code is read, every failure of the run caught as `None`, a JSON error caught as `None`, and everything
//!   after the JSON (`.get` on a non-dict, iteration of a non-iterable, `in` on a non-container) left uncaught.
//!
//! Limits named here (not Python's): the number of months a `range` may yield is capped at [`MONTHS_LIMIT`] (the original would run until memory
//! ends); suggestions Python may print under an `AttributeError` in a traceback are not reproduced.

use crate::WireText;
use agent_runtime_support::decimal::{int_from_points, NumberError};
use crate::tagged::{equal, same_or_equal};
use recipe_runtime::operation_record::truthy;
use crate::wire_text;

use crate::dto_decode::bind_required;
use crate::ngc_inspect::{decode_stream, Docker};
use crate::torch_pin::Returned;
use agent_runtime_support::json::call::{required, Param, Signature};
use agent_runtime_support::json::wire::{self, Record};
use agent_runtime_support::text::{is_decimal_point, is_space_point};
use crate::tagged::{ArgumentMap, Argument, SpecialKind};
use num_bigint::BigInt;
use num_traits::{Signed, ToPrimitive, Zero};

pub const MODULE: &str = "resolve_ngc_tag";
pub const IMAGE: &str = "nvcr.io/nvidia/pytorch";
/// Most months `gen_candidates` produces (a named limit of this port; Python has none).
pub const MONTHS_LIMIT: u64 = 20_000_000;
const DIGIT_LIMIT: usize = 4300;

/// The place in the original where an exception is raised (the traceback's innermost frames and the lines of the source).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Where {
    /// `release_tuple` line 30, inside `tuple(int(part) ...)`.
    ReleaseSegments,
    /// `gen_candidates` line 68: `start.split` raised.
    GenSplit,
    /// `gen_candidates` line 68: the unpack, with the generator's `int(x)` failing inside it.
    GenInt,
    /// `gen_candidates` line 68: the unpack found the wrong number of values.
    GenUnpack,
    /// `gen_candidates` line 70: `range(months)`.
    GenRange,
    /// `inspect_env` line 56: `img.get`.
    ImgGet,
    /// `inspect_env` line 57: `(cfg or {}).get`.
    CfgGet,
    /// `inspect_env` line 57: the `.get("Env", [])` of the config value.
    ConfigGet,
    /// `inspect_env` line 59: `for e in env`.
    EnvLoop,
    /// `inspect_env` line 60: `"=" in e`.
    EnvIn,
    /// `inspect_env` line 61: `e.split`.
    EnvSplit,
    /// `len(...)` or the slice of `is_tuple_prefix`, and the binding errors: no frame the command line can reach.
    Elsewhere,
}

/// One exception: class, `str`, constructor arguments, attributes (`name`, `obj` of an `AttributeError`) and where it came from.
#[derive(Clone, Debug)]
pub struct Row {
    pub class: &'static str,
    pub module: &'static str,
    pub message: WireText,
    pub args: Vec<Argument>,
    pub attributes: Vec<(&'static str, Argument)>,
    pub at: Where,
}

/// What a call can end with besides a value.
#[derive(Clone, Debug)]
pub enum Raised {
    /// The exception Python raises.
    Exception(Box<Row>),
    /// A request outside a named limit of this port.
    Limit(String),
}

impl Raised {
    pub fn builtin(class: &'static str, message: &str, at: Where) -> Raised {
        let message = wire_text(message);
        Raised::Exception(Box::new(Row {
            class,
            module: "builtins",
            args: vec![Argument::Str(message.clone())],
            message,
            attributes: Vec::new(),
            at,
        }))
    }

    fn missing_attribute(object: &Argument, name: &'static str, at: Where) -> Raised {
        let mut error = Raised::builtin(
            "AttributeError",
            &format!("'{}' object has no attribute '{name}'", object.type_name()),
            at,
        );
        if let Raised::Exception(row) = &mut error {
            row.attributes = vec![("name", Argument::str(name)), ("obj", object.clone())];
        }
        error
    }

    fn from_failure(failure: recipe_runtime::error::Error) -> Raised {
        let message = failure.wire_message();
        Raised::Exception(Box::new(Row {
            class: failure.class(),
            module: "builtins",
            args: vec![Argument::Str(message.clone())],
            message,
            attributes: Vec::new(),
            at: Where::Elsewhere,
        }))
    }
}

pub type Call<T> = Result<T, Raised>;

/// `str(exception)` of the integer conversion, as a row of the given place.
fn conversion_error(error: NumberError, at: Where) -> Raised {
    let class = if error.class == "ValueError" {
        "ValueError"
    } else {
        "TypeError"
    };
    let mut raised = Raised::builtin(class, &error.message, at);
    if let Raised::Exception(row) = &mut raised {
        row.class = if error.class == "OverflowError" {
            "OverflowError"
        } else {
            class
        };
    }
    raised
}

// ---------------------------------------------------------------------------------------------------------------------------------------------
// release_tuple / norm
// ---------------------------------------------------------------------------------------------------------------------------------------------

/// The integers of the leading release of `text` (`None`: the pattern does not match).
pub fn release_of_text(text: &WireText) -> Call<Option<Vec<BigInt>>> {
    let points = text.code_points().collect::<Vec<_>>();
    let mut at = 0;
    while at < points.len() && is_space_point(points[at]) {
        at += 1;
    }
    if at < points.len() && points[at] == u32::from('v') {
        at += 1;
    }
    let digits_end = |from: usize| {
        let mut end = from;
        while end < points.len() && is_decimal_point(points[end]) {
            end += 1;
        }
        end
    };
    let first_end = digits_end(at);
    if first_end == at {
        return Ok(None);
    }
    let mut segments = vec![&points[at..first_end]];
    let mut end = first_end;
    while end + 1 < points.len()
        && points[end] == u32::from('.')
        && is_decimal_point(points[end + 1])
    {
        let next = digits_end(end + 1);
        segments.push(&points[end + 1..next]);
        end = next;
    }
    let mut release = Vec::with_capacity(segments.len());
    for segment in segments {
        let number = int_from_points(segment)
            .map_err(|error| conversion_error(error, Where::ReleaseSegments))?;
        release.push(number);
    }
    Ok(Some(release))
}

/// `release_tuple(v)` for any value: `str(v)` first.
pub fn release_of(value: &Argument) -> Call<Option<Vec<BigInt>>> {
    release_of_text(&value.display_text())
}

/// `".".join(map(str, release))`.
pub fn release_text(release: &[BigInt]) -> String {
    release
        .iter()
        .map(BigInt::to_string)
        .collect::<Vec<_>>()
        .join(".")
}

/// `norm(v)` of a text the caller holds (`v` is a `str` here).
pub fn norm_text(text: &WireText) -> Call<WireText> {
    Ok(match release_of_text(text)? {
        Some(release) => wire_text(&release_text(&release)),
        None => text.clone(),
    })
}

const V: &[Param] = &[required("v")];
const A_B: &[Param] = &[required("a"), required("b")];
const TAG_ARCH: &[Param] = &[required("tag"), required("arch")];
const START_MONTHS: &[Param] = &[required("start"), required("months")];
static RELEASE_TUPLE: Signature = Signature {
    name: "release_tuple",
    params: V,
    rest: false,
};
static NORM: Signature = Signature {
    name: "norm",
    params: V,
    rest: false,
};
static IS_TUPLE_PREFIX: Signature = Signature {
    name: "is_tuple_prefix",
    params: A_B,
    rest: false,
};
static INSPECT_ENV: Signature = Signature {
    name: "inspect_env",
    params: TAG_ARCH,
    rest: false,
};
static GEN_CANDIDATES: Signature = Signature {
    name: "gen_candidates",
    params: START_MONTHS,
    rest: false,
};

fn plain(value: Argument) -> Returned {
    Returned {
        value,
        origin: None,
    }
}

/// `release_tuple(v)`.
pub fn release_tuple(args: &[Argument], kwargs: &ArgumentMap) -> Call<Returned> {
    let [(value, _)] =
        bind_required(&RELEASE_TUPLE, args, kwargs).map_err(Raised::from_failure)?;
    Ok(plain(match release_of(value)? {
        Some(release) => Argument::Tuple(release.into_iter().map(Argument::Int).collect()),
        None => Argument::None,
    }))
}

/// `norm(v)`: the joined release, or the very argument.
pub fn norm(args: &[Argument], kwargs: &ArgumentMap) -> Call<Returned> {
    let [(v, source)] = bind_required(&NORM, args, kwargs).map_err(Raised::from_failure)?;
    Ok(match release_of(v)? {
        Some(release) => plain(Argument::str(&release_text(&release))),
        None => Returned {
            value: v.clone(),
            origin: Some(source.into()),
        },
    })
}

// ---------------------------------------------------------------------------------------------------------------------------------------------
// is_tuple_prefix
// ---------------------------------------------------------------------------------------------------------------------------------------------

fn length_of(value: &Argument) -> Call<usize> {
    match value.peel() {
        Argument::Str(text) => Ok(text.code_points().count()),
        Argument::Bytes(bytes) => Ok(bytes.len()),
        Argument::List(items) | Argument::Tuple(items) => Ok(items.len()),
        Argument::Dict(map) => Ok(map.len()),
        Argument::Special(opaque) => match &opaque.typed {
            SpecialKind::Set(items) => Ok(items.len()),
            _ => Err(no_len(value)),
        },
        other => Err(no_len(other)),
    }
}

fn no_len(value: &Argument) -> Raised {
    Raised::builtin(
        "TypeError",
        &format!("object of type '{}' has no len()", value.type_name()),
        Where::Elsewhere,
    )
}

/// `value[:count]`.
fn leading(value: &Argument, count: usize) -> Call<Argument> {
    Ok(match value.peel() {
        Argument::Str(text) => Argument::Str(WireText::from_code_points(
            text.code_points().collect::<Vec<_>>()[..count].to_vec(),
        )),
        Argument::Bytes(bytes) => Argument::Bytes(bytes[..count].to_vec()),
        Argument::List(items) => Argument::List(items[..count].to_vec()),
        Argument::Tuple(items) => Argument::Tuple(items[..count].to_vec()),
        Argument::Dict(_) => {
            return Err(Raised::builtin(
                "TypeError",
                "unhashable type: 'slice'",
                Where::Elsewhere,
            ))
        }
        other => {
            return Err(Raised::builtin(
                "TypeError",
                &format!("'{}' object is not subscriptable", other.type_name()),
                Where::Elsewhere,
            ))
        }
    })
}

/// `is_tuple_prefix(a, b)`.
pub fn is_tuple_prefix(args: &[Argument], kwargs: &ArgumentMap) -> Call<Returned> {
    let [(a, _), (b, _)] =
        bind_required(&IS_TUPLE_PREFIX, args, kwargs).map_err(Raised::from_failure)?;
    let (a, b) = (a.peel(), b.peel());
    if matches!(a, Argument::None) || matches!(b, Argument::None) || equal(a, b) {
        return Ok(plain(Argument::Bool(false)));
    }
    let (length_a, length_b) = (length_of(a)?, length_of(b)?);
    let (short, long, short_length, long_length) = if length_a <= length_b {
        (a, b, length_a, length_b)
    } else {
        (b, a, length_b, length_a)
    };
    if short_length >= long_length {
        return Ok(plain(Argument::Bool(false)));
    }
    let head = leading(long, short_length)?;
    Ok(plain(Argument::Bool(same_or_equal(&head, short))))
}

// ---------------------------------------------------------------------------------------------------------------------------------------------
// gen_candidates
// ---------------------------------------------------------------------------------------------------------------------------------------------

/// `format(number, "02d")`.
fn two_digits(number: &BigInt) -> Call<String> {
    let digits = number.abs().to_string();
    if digits.len() > DIGIT_LIMIT {
        return Err(Raised::builtin(
            "ValueError",
            "Exceeds the limit (4300 digits) for integer string conversion; use sys.set_int_max_str_digits() to increase the limit",
            Where::Elsewhere,
        ));
    }
    let sign = if number.is_negative() { "-" } else { "" };
    let width = digits.len() + sign.len();
    Ok(format!(
        "{sign}{}{digits}",
        "0".repeat(2usize.saturating_sub(width))
    ))
}

fn start_text(start: &Argument) -> Call<&WireText> {
    match start.peel() {
        Argument::Str(text) => Ok(text),
        Argument::Bytes(_) => Err(Raised::builtin(
            "TypeError",
            "a bytes-like object is required, not 'str'",
            Where::GenSplit,
        )),
        other => Err(Raised::missing_attribute(other, "split", Where::GenSplit)),
    }
}

/// `yy, mm = (int(x) for x in start.split("."))`.
fn year_and_month(start: &WireText) -> Call<(BigInt, BigInt)> {
    let points: Vec<_> = start.code_points().collect();
    let parts = points.split(|&point| point == u32::from('.'));
    let mut numbers = Vec::with_capacity(2);
    for (at, part) in parts.enumerate() {
        let part = WireText::from_code_points(part.to_vec());
        let number = int_from_points(&part.code_points().collect::<Vec<_>>())
            .map_err(|error| conversion_error(error, Where::GenInt))?;
        if at == 2 {
            return Err(Raised::builtin(
                "ValueError",
                "too many values to unpack (expected 2)",
                Where::GenUnpack,
            ));
        }
        numbers.push(number);
    }
    match <[BigInt; 2]>::try_from(numbers) {
        Ok([year, month]) => Ok((year, month)),
        Err(few) => Err(Raised::builtin(
            "ValueError",
            &format!(
                "not enough values to unpack (expected 2, got {})",
                few.len()
            ),
            Where::GenUnpack,
        )),
    }
}

/// `range(months)` for the count (only an `int` or `bool` is an index).
fn range_length(months: &Argument) -> Call<u64> {
    match months.peel() {
        Argument::Int(number) => bounded_months(number),
        Argument::Bool(flag) => Ok(u64::from(*flag)),
        other => Err(Raised::builtin(
            "TypeError",
            &format!(
                "'{}' object cannot be interpreted as an integer",
                other.type_name()
            ),
            Where::GenRange,
        )),
    }
}

fn bounded_months(count: &BigInt) -> Call<u64> {
    if !count.is_positive() {
        return Ok(0);
    }
    match count.to_u64() {
        Some(length) if length <= MONTHS_LIMIT => Ok(length),
        _ => Err(Raised::Limit(format!(
            "gen_candidates would build more than {MONTHS_LIMIT} months; Python would run until memory ends, this port refuses"
        ))),
    }
}

/// `gen_candidates(start, months)` over a text start (the command line's case) or any value (the API's).
fn candidates_of(start: &Argument, months: &Argument) -> Call<Vec<String>> {
    let (year, month) = year_and_month(start_text(start)?)?;
    month_tags(year, month, range_length(months)?)
}

pub struct CandidateRequest<'a> {
    pub start: &'a WireText,
    pub months: &'a BigInt,
}

pub fn gen_candidates(request: CandidateRequest<'_>) -> Call<Vec<String>> {
    let (year, month) = year_and_month(request.start)?;
    month_tags(year, month, bounded_months(request.months)?)
}

fn month_tags(mut year: BigInt, mut month: BigInt, length: u64) -> Call<Vec<String>> {
    let mut tags = Vec::new();
    for _ in 0..length {
        tags.push(format!(
            "{}.{}-py3",
            two_digits(&year)?,
            two_digits(&month)?
        ));
        month -= 1;
        if month.is_zero() {
            month = BigInt::from(12);
            year -= 1;
        }
    }
    Ok(tags)
}

/// `gen_candidates(start, months)`.
pub(crate) fn gen_candidates_dto(args: &[Argument], kwargs: &ArgumentMap) -> Call<Returned> {
    let [(start, _), (months, _)] =
        bind_required(&GEN_CANDIDATES, args, kwargs).map_err(Raised::from_failure)?;
    Ok(plain(Argument::List(
        candidates_of(start, months)?
            .into_iter()
            .map(|tag| Argument::str(&tag))
            .collect(),
    )))
}

// ---------------------------------------------------------------------------------------------------------------------------------------------
// inspect_env
// ---------------------------------------------------------------------------------------------------------------------------------------------

/// `["docker", "buildx", "imagetools", "inspect", ref, "--format", "{{json .Image}}"]` as the bytes the child receives (`None`: the argument
/// cannot be encoded or holds a NUL, which `subprocess` refuses before it starts anything).
fn docker_argv(tag: &WireText) -> Option<Vec<Vec<u8>>> {
    let mut reference = wire_text(&format!("{IMAGE}:"));
    reference.push_text(tag);
    let mut argv = Vec::new();
    for word in [
        wire_text("docker"),
        wire_text("buildx"),
        wire_text("imagetools"),
        wire_text("inspect"),
        reference,
        wire_text("--format"),
        wire_text("{{json .Image}}"),
    ] {
        let bytes = word.to_os_bytes().ok()?;
        if bytes.contains(&0) {
            return None;
        }
        argv.push(bytes.into_owned());
    }
    Some(argv)
}

/// The environment variables of the image: everything after the successful JSON parse (unprotected in the original).
#[derive(Default)]
pub struct ImageEnvironment(Vec<(WireText, WireText)>);

impl ImageEnvironment {
    fn insert(&mut self, key: WireText, value: WireText) {
        match self.0.iter_mut().find(|(existing, _)| *existing == key) {
            Some((_, existing)) => *existing = value,
            None => self.0.push((key, value)),
        }
    }

    pub fn get(&self, key: &str) -> Option<&WireText> {
        self.0
            .iter()
            .find(|(name, _)| name.as_str() == Some(key))
            .map(|(_, value)| value)
    }

    fn into_dict(self) -> ArgumentMap {
        let mut dict = ArgumentMap::with_capacity(self.0.len());
        for (key, value) in self.0 {
            dict.insert(key, Argument::Str(value));
        }
        dict
    }
}

fn record_attribute_error(object: &Record, name: &'static str, at: Where) -> Raised {
    Raised::missing_attribute(&crate::dto::json_value(object), name, at)
}

fn environment_of(image: &Record, arch: &WireText) -> Call<ImageEnvironment> {
    let Record::Object(root) = image else {
        return Err(record_attribute_error(image, "get", Where::ImgGet));
    };
    let selector = "linux/".chars().map(u32::from).chain(arch.code_points());
    let holder = root.iter()
        .find(|(key, _)| key.code_points().eq(selector.clone()))
        .map(|(_, value)| value)
        .filter(|value| truthy(value))
        .unwrap_or(image);
    if !matches!(holder, Record::Object(_)) {
        return Err(record_attribute_error(holder, "get", Where::CfgGet));
    }
    let Some(config) = holder.get("config").filter(|value| truthy(value)) else {
        return Ok(ImageEnvironment::default());
    };
    if !matches!(config, Record::Object(_)) {
        return Err(record_attribute_error(config, "get", Where::ConfigGet));
    }
    let Some(env) = config.get("Env").filter(|value| truthy(value)) else {
        return Ok(ImageEnvironment::default());
    };
    let mut variables = ImageEnvironment::default();
    match env {
        Record::Array(members) => {
            for member in members {
                match member {
                    Record::String(text) => insert_environment(&mut variables, text.code_points()),
                    Record::Array(items) if items.iter().any(equals_sign) => {
                        return Err(record_attribute_error(member, "split", Where::EnvSplit));
                    }
                    Record::Object(_) if member.get("=").is_some() => {
                        return Err(record_attribute_error(member, "split", Where::EnvSplit));
                    }
                    Record::Array(_) | Record::Object(_) => {}
                    other => {
                        return Err(Raised::builtin(
                            "TypeError",
                            &format!("argument of type '{}' is not iterable", other.type_name()),
                            Where::EnvIn,
                        ));
                    }
                }
            }
        }
        Record::String(text) => {
            if text.code_points().any(|point| point == u32::from('=')) {
                insert_environment(&mut variables, std::iter::once(u32::from('=')));
            }
        }
        Record::Object(fields) => {
            for (key, _) in fields {
                insert_environment(&mut variables, key.code_points());
            }
        }
        other => {
            return Err(Raised::builtin(
                "TypeError",
                &format!("'{}' object is not iterable", other.type_name()),
                Where::EnvLoop,
            ));
        }
    }
    Ok(variables)
}

fn equals_sign(value: &Record) -> bool {
    value.text().is_some_and(|text| text.as_str() == Some("="))
}

fn insert_environment(variables: &mut ImageEnvironment, mut points: impl Iterator<Item = u32> + Clone) {
    if let Some(split) = points.clone().position(|point| point == u32::from('=')) {
        let key = WireText::from_code_points(points.by_ref().take(split).collect());
        variables.insert(key, WireText::from_code_points(points.skip(1).collect()));
    }
}

/// `inspect_env(tag, arch)`: `Ok(None)` is the original's `None` (the run or the JSON failed inside its `try`).
fn inspect_dto(docker: &dyn Docker, tag: &Argument, arch: &Argument) -> Call<Option<ArgumentMap>> {
    inspect_env(docker, InspectRequest { tag: &tag.display_text(), arch: &arch.display_text() })
    .map(|environment| environment.map(ImageEnvironment::into_dict))
}

pub struct InspectRequest<'a> {
    pub tag: &'a WireText,
    pub arch: &'a WireText,
}

pub fn inspect_env(docker: &dyn Docker, request: InspectRequest<'_>) -> Call<Option<ImageEnvironment>> {
    let Some(argv) = docker_argv(request.tag) else {
        return Ok(None);
    };
    let Some(finished) = docker.run(&argv) else {
        return Ok(None);
    };
    let Some(out) = decode_stream(&finished.stdout) else {
        return Ok(None);
    };
    if decode_stream(&finished.stderr).is_none() || finished.status != 0 {
        return Ok(None);
    }
    let Ok(image) = wire::from_str(&out) else {
        return Ok(None);
    };
    environment_of(&Record::decode(image.root()), request.arch).map(Some)
}

/// `inspect_env(tag, arch)` as a called function.
pub(crate) fn inspect_env_dto(docker: &dyn Docker, args: &[Argument], kwargs: &ArgumentMap) -> Call<Returned> {
    let [(tag, _), (arch, _)] =
        bind_required(&INSPECT_ENV, args, kwargs).map_err(Raised::from_failure)?;
    Ok(plain(match inspect_dto(docker, tag, arch)? {
        Some(variables) => Argument::Dict(variables),
        None => Argument::None,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(value: &str) -> Argument {
        Argument::str(value)
    }

    fn release(value: &Argument) -> Option<Vec<String>> {
        release_of(value)
            .expect("no exception")
            .map(|numbers| numbers.iter().map(BigInt::to_string).collect())
    }

    #[test]
    fn the_release_follows_the_str_pattern() {
        assert_eq!(
            release(&text(" \t\nv2.11")),
            Some(vec!["2".into(), "11".into()])
        );
        assert_eq!(
            release(&text("\u{1c}2.11")),
            Some(vec!["2".into(), "11".into()])
        );
        assert_eq!(
            release(&text("\u{662}.\u{661}\u{661}")),
            Some(vec!["2".into(), "11".into()])
        );
        assert_eq!(release(&text("2..11")), Some(vec!["2".into()]));
        assert_eq!(release(&text("2.11.")), Some(vec!["2".into(), "11".into()]));
        assert_eq!(release(&text("V2.11")), None);
        assert_eq!(release(&text("\u{b2}.11")), None);
        assert_eq!(release(&Argument::int(211)), Some(vec!["211".into()]));
        assert_eq!(release(&Argument::Bytes(b"2.11".to_vec())), None);
    }

    #[test]
    fn the_digit_limit_is_raised_by_the_first_long_segment() {
        let long = "7".repeat(4301);
        let Err(Raised::Exception(row)) = release_of(&text(&format!("1.{long}.{long}"))) else {
            panic!("limit")
        };
        assert_eq!(row.class, "ValueError");
        assert!(row
            .message
            .as_str()
            .map(str::to_owned)
            .unwrap()
            .starts_with("Exceeds the limit (4300 digits)"));
    }

    #[test]
    fn months_count_down_with_a_year_rollover_and_unvalidated_months() {
        let list = |start: &str, count: i64| {
            gen_candidates(CandidateRequest {
                start: &wire_text(start),
                months: &BigInt::from(count),
            })
        };
        assert_eq!(
            list("26.01", 3).unwrap(),
            ["26.01-py3", "25.12-py3", "25.11-py3"]
        );
        assert_eq!(list("00.01", 2).unwrap(), ["00.01-py3", "-1.12-py3"]);
        assert_eq!(list("26.00", 2).unwrap(), ["26.00-py3", "26.-1-py3"]);
        assert!(list("bad", 0).is_err());
        assert!(list("26.05", -1).unwrap().is_empty());
    }

    #[test]
    fn unpack_errors_follow_the_generator_order() {
        let message = |start: &str| match candidates_of(&text(start), &Argument::int(0)) {
            Err(Raised::Exception(row)) => row.message.as_str().map(str::to_owned).unwrap(),
            other => panic!("{other:?}"),
        };
        assert_eq!(
            message("26"),
            "not enough values to unpack (expected 2, got 1)"
        );
        assert_eq!(message("1.2.3"), "too many values to unpack (expected 2)");
        assert_eq!(
            message("1.2.x"),
            "invalid literal for int() with base 10: 'x'"
        );
    }

    #[test]
    fn prefix_uses_python_equality_len_and_slicing() {
        let call = |a: Argument, b: Argument| is_tuple_prefix(&[a, b], &ArgumentMap::new());
        let tuple =
            |items: &[i64]| Argument::Tuple(items.iter().map(|&n| Argument::int(n)).collect());
        let verdict = |result: Call<Returned>| matches!(result.unwrap().value, Argument::Bool(true));
        assert!(verdict(call(tuple(&[2, 11]), tuple(&[2, 11, 0]))));
        assert!(verdict(call(tuple(&[2, 11, 0]), tuple(&[2, 11]))));
        assert!(!verdict(call(tuple(&[2, 11]), tuple(&[2, 11]))));
        assert!(!verdict(call(Argument::None, tuple(&[2]))));
        assert!(verdict(call(
            Argument::Tuple(vec![Argument::Bool(true)]),
            tuple(&[1, 0])
        )));
        assert!(!verdict(call(
            Argument::List(vec![Argument::int(2)]),
            tuple(&[2, 0])
        )));
        let Err(Raised::Exception(row)) = call(Argument::int(1), tuple(&[1])) else {
            panic!("len")
        };
        assert_eq!(
            row.message.as_str().map(str::to_owned).unwrap(),
            "object of type 'int' has no len()"
        );
    }
}
