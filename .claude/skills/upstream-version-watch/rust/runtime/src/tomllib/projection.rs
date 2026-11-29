//! The observation of one `tomllib.loads(text)` call: the typed value, or the exception with its cause chain, in the tag arrays the saved originals
//! use. Every integer is `["int_hex", signed lowercase hex]` (no digit limit applies to it), a float is `["float", repr, big-endian IEEE-754 hex]`
//! (the NaN sign and `-0.0` stay visible), and the three temporal kinds are distinct tags with the `isoformat()` text.

use super::failure::{LoadsFailure, Raised, UnsupportedDomain};
use super::parser::loads;
use super::value::{Table, TomlValue};
use agent_runtime_support::text::CodePointString as PyStr;
use agent_runtime_support::json::wire::{Record, Text};
use recipe_runtime::operation_record::string;
use agent_runtime_support::repr_text::exact::float_repr;
use num_bigint::Sign;

/// The scope string of every record of this component.
pub const SCOPE: &str = "tomllib-default-loads-cpython3123";

fn tag(name: &str, data: Record) -> Record {
    Record::Array(vec![string(name), data])
}

fn text_value(points: &[u32]) -> Record {
    tag(
        "str",
        Record::String(Text::from_code_points(points.to_vec())),
    )
}

/// `hex(value)`: `0x2a`, `-0x2a`, `0x0`.
fn signed_hex(number: &num_bigint::BigInt) -> String {
    let sign = if number.sign() == Sign::Minus {
        "-"
    } else {
        ""
    };
    format!("{sign}0x{}", number.magnitude().to_str_radix(16))
}

fn table_value(table: &Table) -> Record {
    let pairs = table
        .iter()
        .map(|(key, value)| Record::Array(vec![text_value(key), typed(value)]))
        .collect();
    tag("dict", Record::Array(pairs))
}

/// The typed observation of a parsed value.
pub fn typed(value: &TomlValue) -> Record {
    match value {
        TomlValue::Bool(flag) => tag("bool", Record::Bool(*flag)),
        TomlValue::Int(number) => tag("int_hex", string(&signed_hex(number))),
        TomlValue::Float(number) => Record::Array(vec![
            string("float"),
            string(&float_repr(*number)),
            string(&format!("{:016x}", number.to_bits())),
        ]),
        TomlValue::Str(points) => text_value(points),
        TomlValue::Date(date) => tag("date", string(&date.isoformat())),
        TomlValue::Time(time) => tag("time", string(&time.isoformat())),
        TomlValue::DateTime(moment) => tag("datetime", string(&moment.isoformat())),
        TomlValue::Array(items) => tag("list", Record::Array(items.iter().map(typed).collect())),
        TomlValue::Table(table) => table_value(table),
    }
}

/// `encode(exception.args)`: `["tuple", [["str", message]]]`.
fn args_value(raised: &Raised) -> Record {
    tag(
        "tuple",
        Record::Array(vec![tag("str", string(&raised.message))]),
    )
}

/// One row of `exception_chain`.
fn chain_row(raised: &Raised) -> Record {
    let mut row = Record::Object(Vec::new());
    row.set("type", string(raised.class.name()));
    row.set("module", string(raised.class.module()));
    row.set("message", string(&raised.message));
    row.set("suppress_context", Record::Bool(raised.suppress_context));
    row.set(
        "relation",
        if raised.cause.is_some() {
            string("cause")
        } else {
            Record::Null
        },
    );
    row.set("args", args_value(raised));
    row
}

/// The projection of a raised exception: `{kind: "exception", type, module, message, args, exception_chain}`.
fn exception_projection(raised: &Raised) -> Record {
    let mut chain = Vec::new();
    let mut current = Some(raised);
    while let Some(error) = current {
        chain.push(chain_row(error));
        current = error.cause.as_deref();
    }
    let mut projection = Record::Object(Vec::new());
    projection.set("kind", string("exception"));
    projection.set("type", string(raised.class.name()));
    projection.set("module", string(raised.class.module()));
    projection.set("message", string(&raised.message));
    projection.set("args", args_value(raised));
    projection.set("exception_chain", Record::Array(chain));
    projection
}

/// `tomllib.loads(source)` observed. `Err` is a domain this component does not model (a refusal, not a parser exception).
pub fn observe_loads(source: &PyStr) -> Result<Record, UnsupportedDomain> {
    observe_loads_points(source.code_points())
}

pub(crate) fn observe_loads_points(source: &[u32]) -> Result<Record, UnsupportedDomain> {
    match loads(source) {
        Ok(table) => {
            let mut projection = Record::Object(Vec::new());
            projection.set("kind", string("value"));
            projection.set("value", table_value(&table));
            Ok(projection)
        }
        Err(LoadsFailure::Raised(raised)) => Ok(exception_projection(&raised)),
        Err(LoadsFailure::Unsupported(domain)) => Err(domain),
    }
}
