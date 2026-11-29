//! The full-bench knob preset contract: a Rust port of
//! `.claude/skills/adversarial-benchmark/scripts/bench_preset.py`, the single owner of the preset schema, its
//! loader, the knob resolution order and the record block `bench_knobs`.
//!
//! Production presets use ordered native JSON from the YAML reader. The compatibility entry points also accept
//! [`PyValue`]s outside that domain. Both preserve the original equality, truthiness, membership and diagnostic
//! formatting rules, including the order in which validation can fail.
//!
//! * [`validate_preset`] returns the list of contract violations (empty = pass); [`load_bindings`], [`preset_path`],
//!   [`load_preset`] and [`serving_caps`] read files; [`resolve`] is the whole resolution.
//! * The repeat count is resolved by the repeat-axis library ([`crate::repeat_owner::resolve_repeats`]), whose
//!   campaign declaration is read through the campaign owner it is given; nothing here re-implements those rules.
//! * The original located itself by its file path (`SKILL_DIR`, `REPO_ROOT`). A native build has no such file: the
//!   skill directory and the repository root are parameters ([`SkillDir`], [`RepoRoot`]), taken by the programs from
//!   `BENCH_PRESET_SKILL_DIR` and `BENCH_PRESET_REPO_ROOT`, and an operation that needs one without it fails by name.

use crate::campaign_record::{CampaignField as JsonField, CampaignRecord as JsonRecord};
use crate::guidellm::Failure;
use crate::pyfs;
use crate::pyjson::{decode_file_text, loads_text_objects};
use crate::pyops::{compare, Compare};
use crate::pysort::{py_eq, same_or_eq, sorted_by_key};
use agent_runtime_support::text::{is_space_point as is_python_space, CodePointString as PyStr};
use crate::pyvalue::{DumpError, NonStringKey, Opaque, PyDict, PyValue, Typed};
use crate::repeat_axis::REPEAT_KIND_WARM;
use crate::repeat_owner::{
    read_budget_declaration, resolve_repeat_inputs, BudgetDeclaration, CampaignOwner, RepeatInputs,
    RepoRoot,
};
use crate::repeat_text::cat;
use crate::report_support::{json_text, JsonText};
use crate::FULL_REPEATS_MIN;
use agent_runtime_support::serde_json::{Map, Number, Value};
use agent_runtime_support::value_bridge::BridgeError;
use num_bigint::BigInt;
use num_traits::Zero;
use ring::digest::{Context, SHA256};
use std::borrow::Cow;
use std::collections::HashSet;
use std::io::Read;

// ── constants ───────────────────────────────────────────────────────────────────

pub const BINDINGS_REL: &str = "config/bench_bindings.yaml";
pub const FULL_BENCH: &str = "full-bench";
pub const DEFAULT_PRESET: &str = "default_preset";
pub const SCHEMA_VERSION: i64 = 1;
pub const GRADES: [&str; 3] = ["auto", "confirm", "escalate"];
pub const OWNERS: [&str; 2] = ["agent", "user"];
pub const CAP_LE_MAX_NUM_SEQS: &str = "le_max_num_seqs";
pub const CAP_INPUT_PLUS_OUTPUT: &str = "input_plus_output_le_max_model_len";
pub const CAP_NONE: &str = "none";
pub const HUMAN_PIN_REASON: &str = "human_pin";
pub const DEFAULT_REASON: &str = "preset_default";
/// The verdict point (concurrency 1); `sweep_bench` reuses it.
pub const VERDICT_LEVEL: i64 = 1;
/// Exception class of the original's `PresetError` (a `ValueError`).
pub const PRESET_ERROR: &str = "PresetError";
/// Exception class when an operation needs the skill directory and none is configured.
pub const CONFIGURATION_ERROR: &str = "BenchPresetConfigurationError";
pub const SKILL_DIR_ENV: &str = "BENCH_PRESET_SKILL_DIR";
pub const REPO_ROOT_ENV: &str = "BENCH_PRESET_REPO_ROOT";

pub const TOP_KEYS: [&str; 5] = ["schema_version", "bench", "tool", "reason_codes", "knobs"];
pub const KNOB_KEYS: [&str; 6] = [
    "owner",
    "kind",
    "default",
    "serving_cap",
    "options",
    "reasons",
];
pub const OPTION_KEYS: [&str; 2] = ["value", "grade"];
pub const DATASET_KNOBS: [&str; 9] = [
    "dataset_kind",
    "dataset_source",
    "dataset_id",
    "dataset_path",
    "dataset_revision",
    "source_sha256",
    "column_map",
    "preprocess_strategy",
    "seed",
];
pub const DATASET_SYNTHETIC: &str = "synthetic";
pub const DATASET_KINDS: [&str; 4] = [DATASET_SYNTHETIC, "parquet_file", "json_file", "csv_file"];
pub const DATASET_SOURCES: [&str; 3] = ["managed", "ephemeral", "custom"];
pub const PREPROCESS_STRATEGIES: [&str; 4] = ["concatenate", "ignore", "pad", "error"];
pub const COLUMN_MAP_KEYS: [&str; 1] = ["text_column"];
pub const KNOWN_TOOLS: [&str; 2] = ["vllm", "guidellm"];

/// The Python type of a knob's values (`typ` in the original's table).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ValueType {
    Int,
    Str,
    Dict,
}

impl ValueType {
    /// `typ.__name__`
    pub fn name(self) -> &'static str {
        match self {
            ValueType::Int => "int",
            ValueType::Str => "str",
            ValueType::Dict => "dict",
        }
    }

    /// `_typed(value, typ)`: an `int` excludes `bool`.
    pub fn accepts(self, value: &PyValue) -> bool {
        matches!(
            (self, value.peel()),
            (ValueType::Int, PyValue::Int(_))
                | (ValueType::Str, PyValue::Str(_))
                | (ValueType::Dict, PyValue::Dict(_))
        )
    }
}

/// One row of the closed knob table.
#[derive(Debug)]
pub struct KnobSpec {
    pub name: &'static str,
    pub kind: &'static str,
    pub value_type: ValueType,
    /// The serving-cap filters the knob allows.
    pub caps: &'static [&'static str],
    /// Whether the preset must declare no default (a missing value refuses the start).
    pub no_default: bool,
    /// The sweep flag of the knob; the dataset knobs have none and are set by `--pin`.
    pub flag: Option<&'static str>,
    /// The key of the knob in the printed `KEY<US>VALUE` lines.
    pub shell_key: Option<&'static str>,
}

const fn knob(
    name: &'static str,
    kind: &'static str,
    value_type: ValueType,
    caps: &'static [&'static str],
    no_default: bool,
    flag: Option<&'static str>,
    shell_key: Option<&'static str>,
) -> KnobSpec {
    KnobSpec {
        name,
        kind,
        value_type,
        caps,
        no_default,
        flag,
        shell_key,
    }
}

const CAPS_SEQS: &[&str] = &[CAP_LE_MAX_NUM_SEQS, CAP_NONE];
const CAPS_MODEL_LEN: &[&str] = &[CAP_INPUT_PLUS_OUTPUT, CAP_NONE];
const CAPS_NONE: &[&str] = &[CAP_NONE];

/// `KNOB_SPECS` of the original, in its order.
pub const KNOB_SPECS: [KnobSpec; 17] = [
    knob(
        "levels",
        "list",
        ValueType::Int,
        CAPS_SEQS,
        false,
        Some("--levels"),
        Some("LEVELS"),
    ),
    knob(
        "input_len",
        "scalar",
        ValueType::Int,
        CAPS_MODEL_LEN,
        false,
        Some("--input-len"),
        Some("ILEN"),
    ),
    knob(
        "output_len",
        "scalar",
        ValueType::Int,
        CAPS_NONE,
        false,
        Some("--output-len"),
        Some("OLEN"),
    ),
    knob(
        "num_prompts",
        "scalar",
        ValueType::Int,
        CAPS_NONE,
        false,
        Some("--num-prompts"),
        Some("NPROMPTS"),
    ),
    knob(
        "warmups",
        "scalar",
        ValueType::Int,
        CAPS_NONE,
        false,
        Some("--warmups"),
        Some("WARMUPS"),
    ),
    knob(
        "repeats",
        "scalar",
        ValueType::Int,
        CAPS_NONE,
        false,
        Some("--repeats"),
        Some("REPEATS"),
    ),
    knob(
        "backend",
        "scalar",
        ValueType::Str,
        CAPS_NONE,
        true,
        Some("--backend"),
        Some("BACKEND"),
    ),
    knob(
        "bench_budget_mib",
        "scalar",
        ValueType::Int,
        CAPS_NONE,
        true,
        Some("--bench-budget-mib"),
        Some("BENCH_BUDGET_MIB"),
    ),
    knob(
        "dataset_kind",
        "scalar",
        ValueType::Str,
        CAPS_NONE,
        false,
        None,
        None,
    ),
    knob(
        "dataset_source",
        "scalar",
        ValueType::Str,
        CAPS_NONE,
        false,
        None,
        None,
    ),
    knob(
        "dataset_id",
        "text",
        ValueType::Str,
        CAPS_NONE,
        false,
        None,
        None,
    ),
    knob(
        "dataset_path",
        "path",
        ValueType::Str,
        CAPS_NONE,
        false,
        None,
        None,
    ),
    knob(
        "dataset_revision",
        "hex40",
        ValueType::Str,
        CAPS_NONE,
        false,
        None,
        None,
    ),
    knob(
        "source_sha256",
        "hex64",
        ValueType::Str,
        CAPS_NONE,
        false,
        None,
        None,
    ),
    knob(
        "column_map",
        "map",
        ValueType::Dict,
        CAPS_NONE,
        false,
        None,
        None,
    ),
    knob(
        "preprocess_strategy",
        "scalar",
        ValueType::Str,
        CAPS_NONE,
        false,
        None,
        None,
    ),
    knob(
        "seed",
        "scalar",
        ValueType::Int,
        CAPS_NONE,
        false,
        None,
        None,
    ),
];

/// The spec of a knob name, as `KNOB_SPECS[name]`.
pub fn knob_spec(name: &str) -> Option<&'static KnobSpec> {
    KNOB_SPECS.iter().find(|spec| spec.name == name)
}

/// The sweep-flag text of a knob (`FLAG_OF[name]`): a flag, or `--pin <knob>` for the dataset knobs.
fn flag_of(name: &str) -> String {
    match knob_spec(name).and_then(|spec| spec.flag) {
        Some(flag) => flag.to_string(),
        None => format!("--pin {name}"),
    }
}

fn is_dataset_knob(name: &str) -> bool {
    DATASET_KNOBS.contains(&name)
}

// ── failures and Python helpers ─────────────────────────────────────────────────

/// `PresetError(message)`.
pub fn preset_error(message: PyStr) -> Failure {
    Failure::with_message(PRESET_ERROR, message)
}

fn type_error(message: &str) -> Failure {
    Failure::new("TypeError", message)
}

fn key_error(key: &str) -> Failure {
    Failure::with_message("KeyError", PyStr::new(&PyStr::new(key).repr()))
}

fn strs(names: &[&str]) -> PyValue {
    PyValue::List(names.iter().map(|name| PyValue::str(name)).collect())
}

/// `str(list_of_names)`.
fn names_repr(names: &[&str]) -> String {
    strs(names).repr()
}

fn is_str(value: &PyValue, text: &str) -> bool {
    matches!(value.peel(), PyValue::Str(own) if own.equals(text))
}

/// `map.get(key)` of a dict, `None` when absent.
fn field_of<'a, V: ValidationValue>(map: &'a V, key: &str) -> &'a V {
    map.field(key).unwrap_or_else(|| V::null_ref())
}

fn keys_exactly<V: ValidationValue>(map: &V, wanted: &[&str]) -> bool {
    map.object_len() == Some(wanted.len()) && wanted.iter().all(|name| map.field(name).is_some())
}

/// `value == number` for a small integer (`bool`, `int` and integral `float` compare equal to it).
fn is_small_int<V: ResolveValue>(value: &V, number: i64) -> bool {
    value.equal(&V::int(number))
}

fn text_contains<V: ResolveValue>(items: &[&str], value: &V) -> bool {
    items.iter().any(|item| value.is_text(item))
}

/// `value[key]`: a dict item, or the error Python raises.
fn item(value: &PyValue, key: &str) -> Result<PyValue, Failure> {
    match value.peel() {
        PyValue::Dict(map) => map.get(key).cloned().ok_or_else(|| key_error(key)),
        PyValue::List(_) | PyValue::Tuple(_) => Err(type_error(&format!(
            "{} indices must be integers or slices, not str",
            value.type_name()
        ))),
        PyValue::Str(_) => Err(type_error("string indices must be integers, not 'str'")),
        other => Err(type_error(&format!(
            "'{}' object is not subscriptable",
            other.type_name()
        ))),
    }
}

/// The keys of a dict as the values Python sees (a non-string key is rebuilt from the `repr` it was kept by).
fn dict_keys(map: &PyDict) -> Vec<PyValue> {
    map.keyed_entries()
        .map(|(other, key, _)| match other {
            Some(other) => rebuild_key(other),
            None => PyValue::Str(key.clone()),
        })
        .collect()
}

fn rebuild_key(key: &NonStringKey) -> PyValue {
    let repr = key.repr.as_str();
    match repr {
        "None" => PyValue::None,
        "True" => PyValue::Bool(true),
        "False" => PyValue::Bool(false),
        "inf" => PyValue::Float(f64::INFINITY),
        "-inf" => PyValue::Float(f64::NEG_INFINITY),
        "nan" => PyValue::Float(f64::NAN),
        other => {
            if let Some(number) = BigInt::parse_bytes(other.as_bytes(), 10) {
                PyValue::Int(number)
            } else if let Ok(number) = other.parse::<f64>() {
                PyValue::Float(number)
            } else {
                let type_name = if other.starts_with("datetime.datetime") {
                    "datetime.datetime"
                } else if other.starts_with("datetime.date") {
                    "datetime.date"
                } else {
                    "bytes"
                };
                PyValue::Opaque(Opaque {
                    type_name,
                    repr: other.to_string(),
                    truthy: true,
                    typed: Typed::Plain,
                    identity: None,
                })
            }
        }
    }
}

/// `key in dict`: a hash lookup, so a list or dict key is a `TypeError`.
fn dict_has_key(map: &PyDict, key: &PyValue) -> Result<bool, Failure> {
    check_hashable(key)?;
    Ok(dict_keys(map).iter().any(|own| same_or_eq(own, key)))
}

/// The names of the keys that are strings equal to one of `wanted`, and the other keys of the dict sorted as
/// `sorted(set(d) - set(wanted))` does (which can fail on keys that do not compare).
struct KeyContract {
    missing: Vec<&'static str>,
    extra: Vec<PyValue>,
}

impl KeyContract {
    fn of(map: &PyDict, wanted: &[&'static str]) -> Result<Self, Failure> {
        let keys = dict_keys(map);
        let mut extra: Vec<PyValue> = Vec::new();
        for key in &keys {
            let known = wanted.iter().any(|name| is_str(key, name));
            if !known {
                extra.push(key.clone());
            }
        }
        let mut missing: Vec<&'static str> = wanted
            .iter()
            .copied()
            .filter(|name| !keys.iter().any(|key| is_str(key, name)))
            .collect();
        missing.sort_unstable();
        let extra = if extra.is_empty() {
            extra
        } else {
            let sort_keys = extra.clone();
            sorted_by_key(extra, &sort_keys)?
        };
        Ok(KeyContract { missing, extra })
    }

    fn holds(&self) -> bool {
        self.missing.is_empty() && self.extra.is_empty()
    }

    fn missing_repr(&self) -> String {
        names_repr(&self.missing)
    }

    fn extra_repr(&self) -> String {
        PyValue::List(self.extra.clone()).repr()
    }
}

enum ValidationKey<'a> {
    Native(&'a str),
    Text(&'a PyStr),
    Other(&'a NonStringKey),
}

impl ValidationKey<'_> {
    fn equals(&self, expected: &str) -> bool {
        match self {
            Self::Native(name) => *name == expected,
            Self::Text(name) => name.equals(expected),
            Self::Other(_) => false,
        }
    }

    fn is_reason_code(&self) -> bool {
        match self {
            Self::Native(name) => is_reason_code(&PyStr::new(name)),
            Self::Text(name) => is_reason_code(name),
            Self::Other(_) => false,
        }
    }

    fn repr(&self) -> String {
        match self {
            Self::Native(name) => PyStr::new(name).repr(),
            Self::Text(name) => name.repr(),
            Self::Other(key) => key.repr.clone(),
        }
    }
}

/// The native YAML and JSON paths borrow their keys, members and lists.
/// The wire path also supplies the historical behavior for non-string keys.
trait ValidationValue: ResolveValue + 'static {
    fn null_ref() -> &'static Self;
    fn object_len(&self) -> Option<usize>;
    fn list_ref(&self) -> Option<&[Self]>;
    fn text_ref(&self) -> Option<Cow<'_, PyStr>>;
    fn keyed_fields(&self) -> impl Iterator<Item = (ValidationKey<'_>, &Self)>;
    fn key_contract(&self, wanted: &[&'static str]) -> Result<KeyContract, Failure>;
    fn contains_key(&self, key: &Self) -> Result<bool, Failure>;
    fn has_type(&self, expected: ValueType) -> bool;
}

impl ValidationValue for Value {
    fn null_ref() -> &'static Self {
        &Value::Null
    }

    fn object_len(&self) -> Option<usize> {
        self.as_object().map(Map::len)
    }

    fn list_ref(&self) -> Option<&[Self]> {
        self.as_array().map(Vec::as_slice)
    }

    fn text_ref(&self) -> Option<Cow<'_, PyStr>> {
        self.as_str().map(|text| Cow::Owned(PyStr::new(text)))
    }

    fn keyed_fields(&self) -> impl Iterator<Item = (ValidationKey<'_>, &Self)> {
        self.as_object()
            .into_iter()
            .flatten()
            .map(|(key, value)| (ValidationKey::Native(key), value))
    }

    fn key_contract(&self, wanted: &[&'static str]) -> Result<KeyContract, Failure> {
        let mut missing: Vec<_> = wanted
            .iter()
            .copied()
            .filter(|name| self.field(name).is_none())
            .collect();
        missing.sort_unstable();
        let mut extra: Vec<_> = self
            .as_object()
            .expect("checked object")
            .keys()
            .filter(|key| !wanted.contains(&key.as_str()))
            .collect();
        extra.sort_unstable();
        Ok(KeyContract {
            missing,
            extra: extra.into_iter().map(|key| PyValue::str(key)).collect(),
        })
    }

    fn contains_key(&self, key: &Self) -> Result<bool, Failure> {
        key.check_hashable()?;
        Ok(key.as_str().is_some_and(|name| self.field(name).is_some()))
    }

    fn has_type(&self, expected: ValueType) -> bool {
        self.type_name() == expected.name()
    }
}

impl ValidationValue for PyValue {
    fn null_ref() -> &'static Self {
        &PyValue::None
    }

    fn object_len(&self) -> Option<usize> {
        match self.peel() {
            Self::Dict(map) => Some(map.len()),
            _ => None,
        }
    }

    fn list_ref(&self) -> Option<&[Self]> {
        match self.peel() {
            Self::List(items) => Some(items),
            _ => None,
        }
    }

    fn text_ref(&self) -> Option<Cow<'_, PyStr>> {
        match self.peel() {
            Self::Str(text) => Some(Cow::Borrowed(text)),
            _ => None,
        }
    }

    fn keyed_fields(&self) -> impl Iterator<Item = (ValidationKey<'_>, &Self)> {
        match self.peel() {
            Self::Dict(map) => Some(map),
            _ => None,
        }
        .into_iter()
        .flat_map(PyDict::keyed_entries)
        .map(|(other, text, value)| {
            (
                other.map_or(ValidationKey::Text(text), ValidationKey::Other),
                value,
            )
        })
    }

    fn key_contract(&self, wanted: &[&'static str]) -> Result<KeyContract, Failure> {
        let Self::Dict(map) = self.peel() else {
            unreachable!("checked object");
        };
        KeyContract::of(map, wanted)
    }

    fn contains_key(&self, key: &Self) -> Result<bool, Failure> {
        let Self::Dict(map) = self.peel() else {
            // An invalid reason_codes object is replaced by an empty map.
            key.check_hashable()?;
            return Ok(false);
        };
        if let Self::Str(text) = key.peel() {
            return Ok(map
                .keyed_entries()
                .any(|(other, key, _)| other.is_none() && key == text));
        }
        dict_has_key(map, key)
    }

    fn has_type(&self, expected: ValueType) -> bool {
        expected.accepts(self)
    }
}

// ── hashing of dict keys ────────────────────────────────────────────────────────

/// A hashable value is any value Python can hash: a list, dict or set is not (`TypeError`), a tuple is when its
/// items are.
fn check_hashable(value: &PyValue) -> Result<(), Failure> {
    match value.peel() {
        PyValue::List(_) => Err(type_error("unhashable type: 'list'")),
        PyValue::Dict(_) => Err(type_error("unhashable type: 'dict'")),
        PyValue::Opaque(opaque) if opaque.type_name == "set" => {
            Err(type_error("unhashable type: 'set'"))
        }
        PyValue::Tuple(items) => items.iter().try_for_each(check_hashable),
        _ => Ok(()),
    }
}

/// An insertion-ordered dict keyed by hashable values: `grade_of` of the original. Keys compare as a Python dict
/// compares them (`==` for hashable values, so `1`, `1.0` and `True` are one key); the maps here hold a handful of
/// entries, so a lookup is a scan. Keys and grades are borrowed from the document being read where they can be.
struct GradeMap<'a, V: Clone = PyValue> {
    entries: Vec<(Cow<'a, V>, Cow<'a, V>)>,
}

impl<V: Clone> Default for GradeMap<'_, V> {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
        }
    }
}

impl<'a, V: ResolveValue> GradeMap<'a, V> {
    fn position(&self, key: &V) -> Result<Option<usize>, Failure> {
        key.check_hashable()?;
        Ok(self
            .entries
            .iter()
            .position(|(own, _)| own.same_or_equal(key)))
    }

    /// `key in grade_of`
    fn contains(&self, key: &V) -> Result<bool, Failure> {
        Ok(self.position(key)?.is_some())
    }

    /// `grade_of[key]`
    fn get(&self, key: &V) -> Result<Option<&V>, Failure> {
        Ok(self.position(key)?.map(|at| &*self.entries[at].1))
    }

    /// `grade_of[key] = grade`: an existing key keeps its place and its first spelling.
    fn set(&mut self, key: Cow<'a, V>, grade: Cow<'a, V>) -> Result<(), Failure> {
        match self.position(&key)? {
            Some(at) => self.entries[at].1 = grade,
            None => self.entries.push((key, grade)),
        }
        Ok(())
    }

    fn iter(&self) -> impl Iterator<Item = (&V, &V)> {
        self.entries.iter().map(|(key, grade)| (&**key, &**grade))
    }
}

// ── json.dumps(value, sort_keys=True) ───────────────────────────────────────────

fn dump_failure(error: DumpError) -> Failure {
    let text = error.to_string();
    let message = text
        .strip_prefix(&format!("{}: ", error.python_type()))
        .unwrap_or(&text)
        .to_string();
    Failure::new(error.python_type(), &message)
}

/// `json.dumps(value, sort_keys=True)`: default separators, ASCII output, the keys of every dict sorted (the C
/// encoder sorts a dict's items when it reaches it, so a sort that fails does so at that point of the walk).
pub fn dumps_sorted(value: &PyValue) -> Result<String, Failure> {
    let mut out = String::new();
    write_sorted(value, &mut out)?;
    Ok(out)
}

fn write_sorted(value: &PyValue, out: &mut String) -> Result<(), Failure> {
    match value.peel() {
        PyValue::List(items) | PyValue::Tuple(items) => {
            out.push('[');
            for (index, element) in items.iter().enumerate() {
                if index > 0 {
                    out.push_str(", ");
                }
                write_sorted(element, out)?;
            }
            out.push(']');
        }
        PyValue::Dict(map) => {
            let mut entries: Vec<(PyValue, &PyValue)> = map
                .keyed_entries()
                .map(|(other, key, value)| {
                    (
                        match other {
                            Some(other) => rebuild_key(other),
                            None => PyValue::Str(key.clone()),
                        },
                        value,
                    )
                })
                .collect();
            let keys: Vec<PyValue> = entries.iter().map(|(key, _)| key.clone()).collect();
            let order = sorted_by_key((0..entries.len()).collect(), &keys)?;
            let mut sorted: Vec<(PyValue, &PyValue)> = Vec::with_capacity(entries.len());
            for index in order {
                sorted.push(std::mem::replace(
                    &mut entries[index],
                    (PyValue::None, &PyValue::None),
                ));
            }
            out.push('{');
            for (index, (key, entry)) in sorted.iter().enumerate() {
                if index > 0 {
                    out.push_str(", ");
                }
                let spelled = match key {
                    PyValue::Str(_) => key.clone(),
                    PyValue::None => PyValue::str("null"),
                    PyValue::Bool(true) => PyValue::str("true"),
                    PyValue::Bool(false) => PyValue::str("false"),
                    PyValue::Int(number) => PyValue::str(&number.to_string()),
                    PyValue::Float(_) => PyValue::str(&key.dumps_ascii().map_err(dump_failure)?),
                    other => {
                        return Err(type_error(&format!(
                            "keys must be str, int, float, bool or None, not {}",
                            other.type_name().rsplit('.').next().unwrap_or("")
                        )))
                    }
                };
                out.push_str(&spelled.dumps_ascii().map_err(dump_failure)?);
                out.push_str(": ");
                write_sorted(entry, out)?;
            }
            out.push('}');
        }
        scalar => out.push_str(&scalar.dumps_ascii().map_err(dump_failure)?),
    }
    Ok(())
}

/// `_norm(v)` that keeps a value that needs no conversion where it is.
fn norm_cow<V: ResolveValue>(value: &V) -> Result<Cow<'_, V>, Failure> {
    if value.is_object() {
        Ok(Cow::Owned(value.normalized()?))
    } else {
        Ok(Cow::Borrowed(value))
    }
}

/// `_norm(v)` for callers outside this module.
pub fn norm_value(value: &PyValue) -> Result<PyValue, Failure> {
    norm(value)
}

/// `_norm(v)`: a dict is compared by its sorted-key JSON text (a dict is not hashable).
fn norm(value: &PyValue) -> Result<PyValue, Failure> {
    match value.peel() {
        PyValue::Dict(_) => Ok(PyValue::str(&dumps_sorted(value)?)),
        _ => Ok(value.clone()),
    }
}

// ── configured locations ────────────────────────────────────────────────────────

/// The skill directory (`SKILL_DIR`): where `config/` lives.
#[derive(Clone, Debug, Default)]
pub struct SkillDir(Location);

#[derive(Clone, Debug, Default)]
enum Location {
    #[default]
    Unset,
    Given(PyStr),
    Invalid(String),
}

impl SkillDir {
    pub fn given(path: PyStr) -> Self {
        SkillDir(Location::Given(path))
    }

    pub fn unset() -> Self {
        SkillDir(Location::Unset)
    }

    /// A directory as a caller's JSON value gives it: only a string is a path.
    pub fn from_value(value: &PyValue) -> Self {
        match value.peel() {
            PyValue::Str(path) => SkillDir::given(path.clone()),
            other => SkillDir(Location::Invalid(format!(
                "argument should be a str or an os.PathLike object where __fspath__ returns a str, not '{}'",
                other.type_name()
            ))),
        }
    }

    /// The directory named by [`SKILL_DIR_ENV`], canonicalised as the original's `Path(__file__).resolve()`.
    pub fn from_environment() -> Self {
        use std::os::unix::ffi::OsStrExt;
        match std::env::var_os(SKILL_DIR_ENV).filter(|value| !value.is_empty()) {
            Some(value) => {
                SkillDir::given(resolve_text(&PyStr::from_surrogateescape(value.as_bytes())))
            }
            None => SkillDir::unset(),
        }
    }

    pub fn get(&self) -> Result<&PyStr, Failure> {
        match &self.0 {
            Location::Given(path) => Ok(path),
            Location::Invalid(message) => Err(type_error(message)),
            Location::Unset => Err(Failure::new(
                CONFIGURATION_ERROR,
                &format!("the skill directory is not configured; set {SKILL_DIR_ENV} (the original derived it from its own file location)"),
            )),
        }
    }
}

/// The repository root of the preset programs: [`REPO_ROOT_ENV`], else the repeat axis's own variable (the same
/// repository), canonicalised as the original's `Path(__file__).resolve().parents[3]`.
pub fn repo_root_from_environment() -> RepoRoot {
    use std::os::unix::ffi::OsStrExt;
    match std::env::var_os(REPO_ROOT_ENV).filter(|value| !value.is_empty()) {
        Some(value) => {
            RepoRoot::given(resolve_text(&PyStr::from_surrogateescape(value.as_bytes())))
        }
        None => RepoRoot::from_environment(),
    }
}

/// `str(Path(text).resolve())` (non-strict: a path that does not exist is only normalised).
pub fn resolve_text(text: &PyStr) -> PyStr {
    use std::os::unix::ffi::OsStrExt;
    let absolute = if text.code_points().first() == Some(&u32::from('/')) {
        pyfs::normalize(text)
    } else {
        pyfs::join_text(&current_dir(), text)
    };
    let Ok(os) = pyfs::os_string(&absolute) else {
        return absolute;
    };
    match std::fs::canonicalize(&os) {
        Ok(real) => PyStr::from_surrogateescape(real.as_os_str().as_bytes()),
        Err(_) => absolute,
    }
}

/// `Path.cwd()`
fn current_dir() -> PyStr {
    use std::os::unix::ffi::OsStrExt;
    match std::env::current_dir() {
        Ok(path) => PyStr::from_surrogateescape(path.as_os_str().as_bytes()),
        Err(_) => PyStr::new("."),
    }
}

/// `Path(value)` for a caller's value: a string, normalised, or the `TypeError` of any other type.
fn path_of(value: &PyValue) -> Result<PyStr, Failure> {
    match value.peel() {
        PyValue::Str(text) => Ok(pyfs::normalize(text)),
        other => Err(type_error(&format!(
            "expected str, bytes or os.PathLike object, not {}",
            other.type_name()
        ))),
    }
}

// ── loading ─────────────────────────────────────────────────────────────────────

/// `_load_yaml(path)`: an unreadable file or a YAML error is a `PresetError`; a document that is not UTF-8 is not. The nesting
/// limit is the reader's own ([`agent_runtime_support::yaml::MAX_DEPTH`]).
fn load_yaml(path: &PyStr) -> Result<Value, Failure> {
    let os = pyfs::os_string(path).map_err(|failure| failure.into_failure())?;
    let bytes = match std::fs::read(std::path::Path::new(&os)) {
        Ok(bytes) => bytes,
        Err(error) => {
            return Err(preset_error(cat!(
                path,
                " 를 읽지 못했다: ",
                crate::cli::os_error_text(&error, path)
            )))
        }
    };
    let text = decode_file_text(&bytes).map_err(|error| {
        let text = error.to_string();
        Failure::new("UnicodeDecodeError", &text)
    })?;
    let text = text.to_utf8().ok_or_else(|| {
        Failure::new(
            "UnicodeDecodeError",
            "the preset is not text the YAML reader can take",
        )
    })?;
    match agent_runtime_support::yaml::from_str(&text) {
        Ok(document) => Ok(document),
        Err(error) => Err(preset_error(cat!(
            path,
            " 가 yaml 이 아니다: ",
            PyStr::new(&error.to_string())
        ))),
    }
}

/// `str.fullmatch(r"[a-z0-9][a-z0-9._-]*")`
fn is_folder_name(text: &PyStr) -> bool {
    let points = text.code_points();
    let lower_or_digit = |p: u32| {
        (u32::from('a')..=u32::from('z')).contains(&p)
            || (u32::from('0')..=u32::from('9')).contains(&p)
    };
    match points.split_first() {
        Some((&first, rest)) => {
            lower_or_digit(first)
                && rest.iter().all(|&p| {
                    lower_or_digit(p)
                        || p == u32::from('.')
                        || p == u32::from('_')
                        || p == u32::from('-')
                })
        }
        None => false,
    }
}

/// `str.fullmatch(r"[A-Za-z0-9][A-Za-z0-9._-]*")`
fn is_preset_name(text: &PyStr) -> bool {
    let points = text.code_points();
    let alnum = |p: u32| {
        (u32::from('a')..=u32::from('z')).contains(&p)
            || (u32::from('A')..=u32::from('Z')).contains(&p)
            || (u32::from('0')..=u32::from('9')).contains(&p)
    };
    match points.split_first() {
        Some((&first, rest)) => {
            alnum(first)
                && rest.iter().all(|&p| {
                    alnum(p) || p == u32::from('.') || p == u32::from('_') || p == u32::from('-')
                })
        }
        None => false,
    }
}

/// `load_bindings(skill_dir)`: the bindings document, when it is exactly `{full-bench: <existing tool folder>}`.
pub fn load_bindings(skill_dir: &SkillDir) -> Result<PyValue, Failure> {
    load_native_bindings(skill_dir).map(PyValue::from)
}

fn load_native_bindings(skill_dir: &SkillDir) -> Result<Value, Failure> {
    let skill = pyfs::normalize(skill_dir.get()?);
    let path = pyfs::join_text(&skill, &PyStr::new(BINDINGS_REL));
    let document = load_yaml(&path)?;
    if !keys_exactly(&document, &[FULL_BENCH]) {
        let shown = match document.as_object() {
            Some(map) => {
                let mut keys = map.keys().collect::<Vec<_>>();
                keys.sort_unstable();
                PyValue::List(keys.into_iter().map(|key| PyValue::str(key)).collect()).repr()
            }
            None => document.repr(),
        };
        return Err(preset_error(cat!(
            BINDINGS_REL,
            " 는 정확히 키 '",
            FULL_BENCH,
            "' 하나여야 한다(지금: ",
            shown,
            ")"
        )));
    }
    let folder = document.field(FULL_BENCH).expect("validated binding key");
    let Some(folder_name) = folder.text_ref().filter(|name| is_folder_name(name)) else {
        return Err(preset_error(cat!(
            BINDINGS_REL,
            " 의 ",
            FULL_BENCH,
            " 값은 도구 폴더 이름이어야 한다: ",
            folder.repr()
        )));
    };
    let tool_dir = pyfs::join_text(&pyfs::join(&skill, "config"), &folder_name);
    if !pyfs::is_dir(&tool_dir)? {
        return Err(preset_error(cat!(
            BINDINGS_REL,
            " 가 가리키는 도구 폴더 config/",
            folder_name.as_ref(),
            "/ 가 없다"
        )));
    }
    Ok(document)
}

/// `Path.suffix` of a normalised path text.
fn suffix_of(path: &PyStr) -> PyStr {
    let points = path.code_points();
    let name_start = points
        .iter()
        .rposition(|&p| p == u32::from('/'))
        .map_or(0, |at| at + 1);
    let name = &points[name_start..];
    match name.iter().rposition(|&p| p == u32::from('.')) {
        Some(at) if at > 0 && at < name.len() - 1 => PyStr::from_code_points(name[at..].to_vec()),
        _ => PyStr::default(),
    }
}

/// The names `Path.glob("*.yaml")` yields in a folder, as stems (an unreadable folder yields none).
fn yaml_stems(folder: &PyStr) -> Vec<PyStr> {
    let Ok(names) = pyfs::list_dir(folder) else {
        return Vec::new();
    };
    names
        .into_iter()
        .filter(|name| {
            let points = name.code_points();
            let tail: Vec<u32> = ".yaml".chars().map(u32::from).collect();
            points.ends_with(&tail)
        })
        .map(|name| {
            let suffix = suffix_of(&name);
            let points = name.code_points();
            PyStr::from_code_points(points[..points.len() - suffix.len()].to_vec())
        })
        .collect()
}

/// `preset_path(name, skill_dir, bindings)`: a preset by name (under the bound tool folder) or by path. No name is
/// the default preset. `bindings` falsy means they are loaded here.
pub fn preset_path(
    name: &PyValue,
    skill_dir: &SkillDir,
    bindings: &PyValue,
) -> Result<PyStr, Failure> {
    if !bindings.is_truthy() {
        return native_preset_path(name, skill_dir, &load_native_bindings(skill_dir)?);
    }
    let skill = pyfs::normalize(skill_dir.get()?);
    let bound = item(bindings, FULL_BENCH)?;
    let PyValue::Str(bound_name) = bound.peel() else {
        return Err(type_error(&format!(
            "unsupported operand type(s) for /: 'PosixPath' and '{}'",
            bound.type_name()
        )));
    };
    preset_path_in_folder(name, &skill, bound_name)
}

fn native_preset_path(
    name: &PyValue,
    skill_dir: &SkillDir,
    bindings: &Value,
) -> Result<PyStr, Failure> {
    let skill = pyfs::normalize(skill_dir.get()?);
    let folder = bindings[FULL_BENCH]
        .as_str()
        .expect("validated binding folder");
    preset_path_in_folder(name, &skill, &PyStr::new(folder))
}

fn preset_path_in_folder(
    name: &PyValue,
    skill: &PyStr,
    bound_name: &PyStr,
) -> Result<PyStr, Failure> {
    let folder = pyfs::join_text(&pyfs::join(skill, "config"), bound_name);
    let default = PyValue::str(DEFAULT_PRESET);
    let name = if name.is_truthy() { name } else { &default };
    let candidate = path_of(name)?;
    let shown = name.display_text();
    let has_slash = shown.code_points().contains(&u32::from('/'));
    let suffix = suffix_of(&candidate);
    if has_slash || suffix.equals(".yaml") || suffix.equals(".yml") {
        let absolute = if candidate.code_points().first() == Some(&u32::from('/')) {
            candidate
        } else {
            pyfs::join_text(&current_dir(), &candidate)
        };
        if !pyfs::is_file(&absolute)? {
            return Err(preset_error(cat!(
                "프리셋 파일이 없다: ",
                name.display_text()
            )));
        }
        return Ok(resolve_text(&absolute));
    }
    if !is_preset_name(&shown) {
        return Err(preset_error(cat!(
            "프리셋 이름은 [A-Za-z0-9._-] 만 쓴다: ",
            name.repr()
        )));
    }
    let file = pyfs::join_text(&folder, &cat!(&shown, ".yaml"));
    if !pyfs::is_file(&file)? {
        let mut stems = yaml_stems(&folder);
        let keys: Vec<PyValue> = stems
            .iter()
            .map(|stem| PyValue::Str(stem.clone()))
            .collect();
        stems = sorted_by_key(stems, &keys)?;
        let available = PyValue::List(stems.into_iter().map(PyValue::Str).collect());
        return Err(preset_error(cat!(
            "프리셋 '",
            shown,
            "' 이 config/",
            bound_name,
            "/ 에 없다(있는 것: ",
            available.repr(),
            ")"
        )));
    }
    Ok(file)
}

/// What [`load_preset`] returns: the path read, the validated document and the bindings.
pub struct LoadedPreset<V = PyValue> {
    pub path: PyStr,
    pub document: V,
    pub bindings: V,
}

/// `load_preset(name, skill_dir)`
pub fn load_preset(name: &PyValue, skill_dir: &SkillDir) -> Result<LoadedPreset, Failure> {
    let loaded = load_native_preset(name, skill_dir)?;
    Ok(LoadedPreset {
        path: loaded.path,
        document: loaded.document.into(),
        bindings: loaded.bindings.into(),
    })
}

pub(crate) fn load_native_preset(
    name: &PyValue,
    skill_dir: &SkillDir,
) -> Result<LoadedPreset<Value>, Failure> {
    let bindings = load_native_bindings(skill_dir)?;
    let path = native_preset_path(name, skill_dir, &bindings)?;
    let document = load_yaml(&path)?;
    let problems = validate_document(&document)?;
    if !problems.is_empty() {
        let mut joined = PyStr::default();
        for (index, problem) in problems.iter().enumerate() {
            if index > 0 {
                joined.push_str("\n  - ");
            }
            joined.push_py(problem);
        }
        return Err(preset_error(cat!(
            "프리셋 ",
            path,
            " 계약 위반 ",
            problems.len().to_string(),
            "건:\n  - ",
            joined
        )));
    }
    Ok(LoadedPreset {
        path,
        document,
        bindings,
    })
}

// ── dataset knobs ───────────────────────────────────────────────────────────────

fn is_hex(text: &PyStr, length: usize) -> bool {
    let points = text.code_points();
    points.len() == length
        && points.iter().all(|&p| {
            (u32::from('0')..=u32::from('9')).contains(&p)
                || (u32::from('a')..=u32::from('f')).contains(&p)
        })
}

fn is_column_name(text: &PyStr) -> bool {
    let points = text.code_points();
    !points.is_empty()
        && points.iter().all(|&p| {
            (u32::from('a')..=u32::from('z')).contains(&p)
                || (u32::from('A')..=u32::from('Z')).contains(&p)
                || (u32::from('0')..=u32::from('9')).contains(&p)
                || p == u32::from('_')
                || p == u32::from('.')
                || p == u32::from('-')
        })
}

/// `_dataset_shape_problem(name, value)`: the form of one dataset knob value (existence is checked at measurement).
/// `None` = fine.
pub fn dataset_shape_problem(name: &str, value: &PyValue) -> Result<Option<PyStr>, Failure> {
    match Value::try_from(value) {
        Ok(native) => dataset_shape(name, &native),
        Err(_) => dataset_shape(name, value),
    }
}

fn dataset_shape<V: ValidationValue>(name: &str, value: &V) -> Result<Option<PyStr>, Failure> {
    if value.is_null() {
        return Ok(None);
    }
    let kind = knob_spec(name).ok_or_else(|| key_error(name))?.kind;
    let outside =
        |allowed: &[&str]| Some(cat!(value.repr(), " 는 ", names_repr(allowed), " 밖이다"));
    if name == "dataset_kind" && !text_contains(&DATASET_KINDS, value) {
        return Ok(outside(&DATASET_KINDS));
    }
    if name == "dataset_source" && !text_contains(&DATASET_SOURCES, value) {
        return Ok(outside(&DATASET_SOURCES));
    }
    if name == "preprocess_strategy" && !text_contains(&PREPROCESS_STRATEGIES, value) {
        return Ok(outside(&PREPROCESS_STRATEGIES));
    }
    let text = value.text_ref();
    let text = text.as_deref();
    if kind == "path" {
        let ok = text.is_some_and(|text| {
            text.code_points().first() == Some(&u32::from('/'))
                && !text
                    .code_points()
                    .split(|&p| p == u32::from('/'))
                    .any(|part| part == [u32::from('.'), u32::from('.')])
        });
        if !ok {
            return Ok(Some(cat!(value.repr(), " 는 '..' 없는 절대경로여야 한다")));
        }
    }
    if kind == "hex40" && !text.is_some_and(|text| is_hex(text, 40)) {
        return Ok(Some(cat!(
            value.repr(),
            " 는 40자 소문자 hex(HF 커밋 SHA)여야 한다"
        )));
    }
    if kind == "hex64" && !text.is_some_and(|text| is_hex(text, 64)) {
        return Ok(Some(cat!(
            value.repr(),
            " 는 64자 소문자 hex(sha256)여야 한다"
        )));
    }
    if kind == "text"
        && !text
            .is_some_and(|text| !text.is_blank() && !text.code_points().contains(&u32::from('\n')))
    {
        return Ok(Some(cat!(
            value.repr(),
            " 는 비어 있지 않은 한 줄 문자열이어야 한다"
        )));
    }
    if kind == "map" {
        if !value.is_object() {
            return Ok(Some(map_shape(value)));
        }
        if !keys_exactly(value, &COLUMN_MAP_KEYS) && !value.key_contract(&COLUMN_MAP_KEYS)?.holds()
        {
            return Ok(Some(map_shape(value)));
        }
        let names_ok = value
            .keyed_fields()
            .all(|(_, entry)| entry.text_ref().as_deref().is_some_and(is_column_name));
        if !names_ok {
            return Ok(Some(cat!(
                value.repr(),
                " 의 열 이름은 [A-Za-z0-9_.-] 문자열이다"
            )));
        }
    }
    Ok(None)
}

fn map_shape(value: &impl ResolveValue) -> PyStr {
    cat!(
        value.repr(),
        " 는 정확히 키 ",
        names_repr(&COLUMN_MAP_KEYS),
        " 를 가진 객체여야 한다"
    )
}

/// `dataset_cross_problems(values)`: `synthetic` means every other dataset knob is null, anything else means none
/// is. `values` is read with `.get`, so a knob that is absent counts as null.
pub fn dataset_cross_problems(values: &PyValue) -> Result<Vec<PyStr>, Failure> {
    if !values.is_object() {
        return Err(no_method(values, "get"));
    }
    Ok(match Value::try_from(values) {
        Ok(native) => cross_problems(&|name| field_of(&native, name)),
        Err(_) => cross_problems(&|name| field_of(values, name)),
    })
}

/// The cross rule over a reader of the dataset knob values.
fn cross_problems<'a, V: ResolveValue + 'a>(get: &dyn Fn(&str) -> &'a V) -> Vec<PyStr> {
    let kind = get("dataset_kind");
    let rest = &DATASET_KNOBS[1..];
    if kind.is_text(DATASET_SYNTHETIC) {
        let bad: Vec<&str> = rest
            .iter()
            .copied()
            .filter(|name| !get(name).is_null())
            .collect();
        return if bad.is_empty() {
            Vec::new()
        } else {
            vec![cat!(
                "dataset_kind=synthetic 인데 ",
                names_repr(&bad),
                " 가 null 이 아니다 — 합성 입력에는 출처 값이 없다"
            )]
        };
    }
    let missing: Vec<&str> = rest
        .iter()
        .copied()
        .filter(|name| get(name).is_null())
        .collect();
    if missing.is_empty() {
        Vec::new()
    } else {
        vec![cat!(
            "dataset_kind=",
            kind.repr(),
            " 인데 ",
            names_repr(&missing),
            " 가 비었다 — 실제 데이터셋은 출처 전부를 선언한다"
        )]
    }
}

/// `check_dataset_runtime(values)`: at measurement time, the source exists, is readable and has the declared
/// sha256. The record it returns is attached to the provenance fields.
///
/// The file is read in 1 MiB pieces and hashed as it is read; nothing is remembered between calls.
pub fn check_dataset_runtime(values: &PyValue) -> Result<PyValue, Failure> {
    let record = match Value::try_from(values) {
        Ok(native) => dataset_runtime(&native).map(PyValue::from),
        Err(_) => dataset_runtime(values),
    };
    record.map_err(ResolveError::into_failure)
}

fn dataset_runtime<V: ResolveValue>(values: &V) -> Result<V, ResolveError> {
    let get = |name| {
        if values.is_object() {
            Ok(values.field(name))
        } else {
            Err(no_method(values, "get"))
        }
    };
    let record = |text: PyStr| -> Result<V, ResolveError> {
        let mut map = V::object();
        map.set("checked", V::from_text(text)?);
        Ok(map)
    };
    if get("dataset_kind")?.is_some_and(|value| value.is_text(DATASET_SYNTHETIC)) {
        return record(PyStr::new("not_applicable(synthetic)"));
    }
    if get("dataset_source")?.is_some_and(|value| value.is_text("ephemeral")) {
        return Err(preset_error(PyStr::new(
            "dataset_source=ephemeral 은 이번 개정에서 경로가 없다 — 벤치 컨테이너는 HF_HUB_OFFLINE=1 이고 임시 다운로드 경로를 아직 만들지 않았다(managed|custom 으로 원본을 두고 다시)",
        )).into());
    }
    let path = get("dataset_path")?
        .ok_or_else(|| key_error("dataset_path"))?
        .path()?;
    if !pyfs::is_file(&path)? {
        return Err(preset_error(cat!("dataset_path 가 없다(또는 파일이 아니다): ", path)).into());
    }
    let os = pyfs::os_string(&path).map_err(|failure| failure.into_failure())?;
    if rustix::fs::access(os.as_os_str(), rustix::fs::Access::READ_OK).is_err() {
        return Err(preset_error(cat!("dataset_path 를 읽을 수 없다: ", path)).into());
    }
    let mut file = std::fs::File::open(&os).map_err(|error| {
        Failure::new(
            crate::pyfs::os_error_class(&error),
            &crate::cli::os_error_text(&error, &path),
        )
    })?;
    let mut digest = Context::new(&SHA256);
    let mut chunk = vec![0u8; 1 << 20];
    loop {
        let filled = read_piece(&mut file, &mut chunk)?;
        if filled == 0 {
            break;
        }
        digest.update(&chunk[..filled]);
    }
    let measured = hex_lower(digest.finish().as_ref());
    let declared = get("source_sha256")?.ok_or_else(|| key_error("source_sha256"))?;
    if !declared.is_text(&measured) {
        return Err(preset_error(cat!(
            "dataset_path 의 sha256 이 프리셋 선언과 다르다(선언 ",
            declared.display_text(),
            " · 실측 ",
            measured,
            ") — 다른 바이트로 재지 않는다"
        ))
        .into());
    }
    let size = std::fs::metadata(&os)
        .map_err(|error| {
            Failure::new(
                crate::pyfs::os_error_class(&error),
                &crate::cli::os_error_text(&error, &path),
            )
        })?
        .len();
    record(cat!("measured(sha256 일치 · ", size.to_string(), " bytes)"))
}

/// `f.read(1 << 20)`: a full piece unless the file ends.
fn read_piece(file: &mut std::fs::File, buffer: &mut [u8]) -> Result<usize, Failure> {
    let mut filled = 0;
    while filled < buffer.len() {
        match file.read(&mut buffer[filled..]) {
            Ok(0) => break,
            Ok(count) => filled += count,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => {
                let detail = error.to_string();
                let message = detail.split(" (os error").next().unwrap_or(&detail);
                let text = match error.raw_os_error() {
                    Some(errno) => format!("[Errno {errno}] {message}"),
                    None => message.to_string(),
                };
                return Err(Failure::new(crate::pyfs::os_error_class(&error), &text));
            }
        }
    }
    Ok(filled)
}

fn hex_lower(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        text.push(char::from(DIGITS[usize::from(byte >> 4)]));
        text.push(char::from(DIGITS[usize::from(byte & 0x0F)]));
    }
    text
}

// ── validation ──────────────────────────────────────────────────────────────────

/// `validate_preset(doc, bindings)`: the violations of the closed schema (empty = pass). `bindings` is not read.
///
/// The document is only read: a value is looked at where it lies, and a message is built only for a violation.
pub fn validate_preset(doc: &PyValue, _bindings: &PyValue) -> Result<Vec<PyStr>, Failure> {
    match Value::try_from(doc) {
        Ok(native) => validate_document(&native),
        Err(_) => validate_document(doc),
    }
}

fn validate_document<V: ValidationValue>(top: &V) -> Result<Vec<PyStr>, Failure> {
    let mut problems: Vec<PyStr> = Vec::new();
    if !top.is_object() {
        return Ok(vec![PyStr::new("프리셋 최상위가 객체가 아니다")]);
    }
    if !keys_exactly(top, &TOP_KEYS) {
        let top_contract = top.key_contract(&TOP_KEYS)?;
        problems.push(cat!(
            "최상위 키 계약 위반(누락 ",
            top_contract.missing_repr(),
            " · 미지 ",
            top_contract.extra_repr(),
            ") — 값만 조정한다. 꺼 둔 블록·다른 도구 블록을 실제 키로 남기지 않는다"
        ));
    }
    let version = field_of(top, "schema_version");
    if !is_small_int(version, SCHEMA_VERSION) {
        problems.push(cat!(
            "schema_version 은 ",
            SCHEMA_VERSION.to_string(),
            " 이어야 한다(지금 ",
            version.repr(),
            ")"
        ));
    }
    let bench = field_of(top, "bench");
    if !bench.is_text(FULL_BENCH) {
        problems.push(cat!(
            "bench 는 바인딩 키 '",
            FULL_BENCH,
            "' 이어야 한다(지금 ",
            bench.repr(),
            ")"
        ));
    }
    let tool = field_of(top, "tool");
    if !text_contains(&KNOWN_TOOLS, tool) {
        problems.push(cat!(
            "tool 은 ",
            names_repr(&KNOWN_TOOLS),
            " 중 하나다(지금 ",
            tool.repr(),
            ")"
        ));
    }
    let reasons_map = field_of(top, "reason_codes");
    let reasons_map = if reasons_map.object_len().is_some_and(|len| len != 0) {
        reasons_map
    } else {
        problems.push(PyStr::new("reason_codes 는 비어 있지 않은 객체여야 한다"));
        V::null_ref()
    };
    for (code, description) in reasons_map.keyed_fields() {
        if !code.is_reason_code() {
            problems.push(cat!(
                "근거 코드 이름 ",
                code.repr(),
                " 는 [a-z][a-z0-9_]* 여야 한다"
            ));
        }
        let description_ok = description.text_ref().is_some_and(|text| !text.is_blank());
        if !description_ok {
            problems.push(cat!("근거 코드 ", code.repr(), " 의 설명이 비었다"));
        }
    }
    for need in [HUMAN_PIN_REASON, DEFAULT_REASON] {
        if reasons_map.field(need).is_none() {
            problems.push(cat!(
                "reason_codes 에 필수 코드 '",
                need,
                "' 가 없다(해소기가 사람 핀·기본값에 붙인다)"
            ));
        }
    }
    let knobs = field_of(top, "knobs");
    if !knobs.is_object() {
        problems.push(PyStr::new("knobs 는 객체여야 한다"));
        return Ok(problems);
    }
    let spec_names: Vec<&'static str> = KNOB_SPECS.iter().map(|spec| spec.name).collect();
    if !keys_exactly(knobs, &spec_names) {
        let knob_contract = knobs.key_contract(&spec_names)?;
        problems.push(cat!(
            "knobs 키 계약 위반(누락 ",
            knob_contract.missing_repr(),
            " · 미지 ",
            knob_contract.extra_repr(),
            ")"
        ));
    }
    for (position, (name_text, knob_value)) in knobs.keyed_fields().enumerate() {
        // the table is usually in the document's order: try the spec at the same position first
        let spec = KNOB_SPECS
            .get(position)
            .filter(|spec| name_text.equals(spec.name))
            .or_else(|| KNOB_SPECS.iter().find(|spec| name_text.equals(spec.name)));
        let Some(spec) = spec else {
            continue;
        };
        validate_knob(spec, knob_value, reasons_map, &mut problems)?;
    }
    let all_datasets = DATASET_KNOBS
        .iter()
        .all(|name| knobs.field(name).is_some_and(ResolveValue::is_object));
    if all_datasets {
        let default_of = |name: &str| field_of(field_of(knobs, name), "default");
        for problem in cross_problems(&default_of) {
            problems.push(cat!("knobs 기본값 ", problem));
        }
    }
    Ok(problems)
}

/// `re.fullmatch(r"[a-z][a-z0-9_]*", code)`
fn is_reason_code(code: &PyStr) -> bool {
    let points = code.code_points();
    match points.split_first() {
        Some((&first, rest)) => {
            (u32::from('a')..=u32::from('z')).contains(&first)
                && rest.iter().all(|&p| {
                    (u32::from('a')..=u32::from('z')).contains(&p)
                        || (u32::from('0')..=u32::from('9')).contains(&p)
                        || p == u32::from('_')
                })
        }
        None => false,
    }
}

fn validate_knob<V: ValidationValue>(
    spec: &KnobSpec,
    knob_map: &V,
    reason_codes: &V,
    problems: &mut Vec<PyStr>,
) -> Result<(), Failure> {
    let name = spec.name;
    let where_ = || format!("knobs.{name}");
    if !knob_map.is_object() {
        problems.push(cat!(where_(), " 는 객체여야 한다"));
        return Ok(());
    }
    if !keys_exactly(knob_map, &KNOB_KEYS) {
        let contract = knob_map.key_contract(&KNOB_KEYS)?;
        problems.push(cat!(
            where_(),
            " 키 계약 위반(누락 ",
            contract.missing_repr(),
            " · 미지 ",
            contract.extra_repr(),
            ")"
        ));
        return Ok(());
    }
    let owner = field_of(knob_map, "owner");
    if !text_contains(&OWNERS, owner) {
        problems.push(cat!(
            where_(),
            ".owner 는 ",
            names_repr(&OWNERS),
            " 중 하나다"
        ));
    }
    let kind = field_of(knob_map, "kind");
    if !kind.is_text(spec.kind) {
        problems.push(cat!(
            where_(),
            ".kind 는 ",
            spec.kind,
            " 여야 한다(지금 ",
            kind.repr(),
            ")"
        ));
    }
    let serving_cap = field_of(knob_map, "serving_cap");
    if !text_contains(spec.caps, serving_cap) {
        problems.push(cat!(
            where_(),
            ".serving_cap 은 ",
            names_repr(spec.caps),
            " 중 하나다(지금 ",
            serving_cap.repr(),
            ")"
        ));
    }
    let mut grade_of: GradeMap<'_, V> = GradeMap::default();
    let option_list = match field_of(knob_map, "options").list_ref() {
        Some(list) if !list.is_empty() => list,
        _ => {
            problems.push(cat!(where_(), ".options 는 비어 있지 않은 목록이어야 한다"));
            &[]
        }
    };
    for (index, option) in option_list.iter().enumerate() {
        if !keys_exactly(option, &OPTION_KEYS) {
            if option.is_object() {
                // A malformed wire object can fail while sorting its extra keys.
                option.key_contract(&OPTION_KEYS)?;
            }
            problems.push(cat!(
                where_(),
                ".options[",
                index.to_string(),
                "] 는 정확히 {value, grade} 여야 한다"
            ));
            continue;
        }
        let value = field_of(option, "value");
        let grade = field_of(option, "grade");
        let nullable = is_dataset_knob(name) && value.is_null();
        if !nullable && !value.has_type(spec.value_type) {
            problems.push(cat!(
                where_(),
                ".options[",
                index.to_string(),
                "].value=",
                value.repr(),
                " 의 타입이 ",
                spec.value_type.name(),
                " 가 아니다"
            ));
            continue;
        }
        if is_dataset_knob(name) {
            if let Some(bad) = dataset_shape(name, value)? {
                problems.push(cat!(
                    where_(),
                    ".options[",
                    index.to_string(),
                    "].value ",
                    bad
                ));
                continue;
            }
        }
        let value = norm_cow(value)?;
        if grade_of.contains(&value)? {
            problems.push(cat!(
                where_(),
                ".options 에 값 ",
                value.repr(),
                " 가 중복된다"
            ));
        }
        if !text_contains(&GRADES, grade) {
            problems.push(cat!(
                where_(),
                ".options[",
                index.to_string(),
                "].grade 는 ",
                names_repr(&GRADES),
                " 중 하나다"
            ));
        }
        grade_of.set(value, Cow::Borrowed(grade))?;
    }
    let reasons = match field_of(knob_map, "reasons").list_ref() {
        Some(list) if !list.is_empty() => list,
        _ => {
            problems.push(cat!(where_(), ".reasons 는 비어 있지 않은 목록이어야 한다"));
            &[]
        }
    };
    for reason in reasons {
        if !reason_codes.contains_key(reason)? {
            problems.push(cat!(
                where_(),
                ".reasons 의 ",
                reason.repr(),
                " 가 reason_codes 에 정의돼 있지 않다(정의 자리는 하나)"
            ));
        }
    }
    let has_reason = |wanted: &str| reasons.iter().any(|reason| reason.is_text(wanted));
    if !has_reason(HUMAN_PIN_REASON) {
        problems.push(cat!(
            where_(),
            ".reasons 에 '",
            HUMAN_PIN_REASON,
            "' 가 없다 — 사람 핀은 어느 knob 에나 열려 있다"
        ));
    }
    let default = field_of(knob_map, "default");
    if spec.no_default {
        if !default.is_null() {
            problems.push(cat!(
                where_(),
                ".default 는 null 이어야 한다(기본값 없음 결정 유지 — 값이 없으면 기동 거부)"
            ));
        }
    } else {
        let is_list_kind = spec.kind == "list";
        let raw_defaults = if is_list_kind {
            match default.list_ref() {
                Some(list) if !list.is_empty() => list,
                _ => {
                    problems.push(cat!(where_(), ".default 는 비어 있지 않은 목록이어야 한다"));
                    &[]
                }
            }
        } else {
            std::slice::from_ref(default)
        };
        if !has_reason(DEFAULT_REASON) {
            problems.push(cat!(
                where_(),
                ".reasons 에 '",
                DEFAULT_REASON,
                "' 가 없다(기본값이 있는 knob)"
            ));
        }
        let default_values: Vec<Cow<'_, V>> = raw_defaults
            .iter()
            .map(norm_cow)
            .collect::<Result<_, Failure>>()?;
        for value in &default_values {
            match grade_of.get(value)? {
                None => problems.push(cat!(
                    where_(),
                    ".default 의 ",
                    value.repr(),
                    " 가 options 밖이다"
                )),
                Some(grade) if !grade.is_text("auto") => problems.push(cat!(
                    where_(),
                    ".default 의 ",
                    value.repr(),
                    " 는 auto 여야 한다(기본값은 누구나 열 수 있어야 한다)"
                )),
                Some(_) => {}
            }
        }
        if name == "levels"
            && !default_values
                .iter()
                .any(|value| is_small_int(value.as_ref(), VERDICT_LEVEL))
        {
            problems.push(cat!(
                where_(),
                ".default 는 판정점 ",
                VERDICT_LEVEL.to_string(),
                " 을 포함해야 한다"
            ));
        }
        if owner.is_text("user") {
            for (value, grade) in grade_of.iter() {
                let is_default = default_values.iter().any(|own| own.same_or_equal(value));
                if !is_default && !grade.is_text("escalate") {
                    problems.push(cat!(
                        where_(),
                        " 는 owner: user 인데 비기본 값 ",
                        value.repr(),
                        " 가 ",
                        grade.display_text(),
                        " 다 — 사용자 knob 의 비기본 값은 escalate(사람 핀으로만)여야 한다"
                    ));
                }
            }
        }
    }
    if name == "levels"
        && !grade_of
            .iter()
            .any(|(value, _)| is_small_int(value, VERDICT_LEVEL))
    {
        problems.push(cat!(
            where_(),
            ".options 에 판정점 ",
            VERDICT_LEVEL.to_string(),
            " 이 없다"
        ));
    }
    if name == "repeats" {
        for (value, _) in grade_of.iter() {
            if value.has_type(ValueType::Int)
                && value.compare(Compare::Less, &V::int(i64::from(FULL_REPEATS_MIN)))?
            {
                problems.push(cat!(
                    where_(),
                    ".options 의 ",
                    value.repr(),
                    " 는 full 정의 하한 ",
                    FULL_REPEATS_MIN.to_string(),
                    " 미만이다(repeat_axis.FULL_REPEATS_MIN 교차검증)"
                ));
            }
        }
    }
    if name == "backend" && !owner.is_text("agent") {
        problems.push(cat!(where_(), ".owner 는 agent 다(모델 계열에서 파생)"));
    }
    if is_dataset_knob(name) && !owner.is_text("user") {
        problems.push(cat!(
            where_(),
            ".owner 는 user 다(데이터셋은 측정 축 — 프리셋 작성자가 정한다)"
        ));
    }
    Ok(())
}

// ── serving caps ────────────────────────────────────────────────────────────────

/// `_grep_yaml_int(text, key)`: the value of a `key: value` line (a `# comment` cut off, quotes stripped), an
/// integer when it is all digits, else the text; `None` when no such line. The dash spelling of the key is tried
/// first, then the underscore one.
pub fn grep_yaml_int(text: &PyStr, key: &str) -> Result<PyValue, Failure> {
    Ok(match yaml_integer(text, key)? {
        YamlInteger::Absent => PyValue::None,
        YamlInteger::Integer(number) => PyValue::Int(number),
        YamlInteger::Text(text) => PyValue::Str(text),
    })
}

enum YamlInteger {
    Absent,
    Integer(BigInt),
    Text(PyStr),
}

fn yaml_integer(text: &PyStr, key: &str) -> Result<YamlInteger, Failure> {
    let underscored = key.replace('-', "_");
    for spelled in [key, underscored.as_str()] {
        if let Some(raw) = find_key_value(text.code_points(), spelled) {
            let stripped = PyStr::from_code_points(raw).strip();
            let trimmed = strip_char(&strip_char(&stripped, u32::from('"')), u32::from('\''));
            let digits = !trimmed.is_empty()
                && trimmed
                    .code_points()
                    .iter()
                    .all(|&p| (u32::from('0')..=u32::from('9')).contains(&p));
            return Ok(if digits {
                YamlInteger::Integer(
                    crate::pynumber::int_from_str(&trimmed).map_err(Failure::from)?,
                )
            } else {
                YamlInteger::Text(trimmed)
            });
        }
    }
    Ok(YamlInteger::Absent)
}

fn strip_char(text: &PyStr, wanted: u32) -> PyStr {
    let points = text.code_points();
    let start = points
        .iter()
        .position(|&p| p != wanted)
        .unwrap_or(points.len());
    let end = points
        .iter()
        .rposition(|&p| p != wanted)
        .map_or(start, |last| last + 1);
    PyStr::from_code_points(points[start..end].to_vec())
}

/// `re.search(r"(?m)^\s*KEY\s*:\s*([^\n#]+)", text)` group 1 with the regex engine's backtracking: the first line
/// start (the text start, or after a `\n`) where the pattern matches, `\s*` taking whitespace greedily and giving it
/// back one character at a time when the value group cannot start.
fn find_key_value(text: &[u32], key: &str) -> Option<Vec<u32>> {
    let literal: Vec<u32> = key.chars().map(u32::from).collect();
    let newline = u32::from('\n');
    let hash = u32::from('#');
    let mut starts = vec![0usize];
    starts.extend(
        text.iter()
            .enumerate()
            .filter(|(_, &p)| p == newline)
            .map(|(at, _)| at + 1),
    );
    let skip_space = |from: usize| {
        let mut at = from;
        while at < text.len() && is_python_space(text[at]) {
            at += 1;
        }
        at
    };
    for start in starts {
        let key_at = skip_space(start);
        if !text[key_at..].starts_with(&literal) {
            continue;
        }
        let after_key = key_at + literal.len();
        let colon_at = skip_space(after_key);
        if text.get(colon_at) != Some(&u32::from(':')) {
            continue;
        }
        let first = colon_at + 1;
        let widest = skip_space(first);
        let mut begin = widest;
        loop {
            if let Some(&p) = text.get(begin) {
                if p != newline && p != hash {
                    let end = text[begin..]
                        .iter()
                        .position(|&q| q == newline || q == hash)
                        .map_or(text.len(), |offset| begin + offset);
                    return Some(text[begin..end].to_vec());
                }
            }
            if begin == first {
                break;
            }
            begin -= 1;
        }
    }
    None
}

/// `serving_caps(serving_yaml, dry_run)`: the limits the serving yaml declares (`max-num-seqs`, `max-model-len`).
/// No file is an error, except in a dry run, which records the absence.
pub fn serving_caps(serving_yaml: &PyValue, dry_run: &PyValue) -> Result<PyValue, Failure> {
    Ok(read_serving_caps(serving_yaml, dry_run.is_truthy())?
        .into_record()
        .into_wire())
}

pub(crate) enum ServingCaps {
    Unavailable {
        source: PyStr,
    },
    Declared {
        source: PyStr,
        max_num_seqs: Option<BigInt>,
        max_model_len: Option<BigInt>,
    },
}

impl ServingCaps {
    pub(crate) fn into_record(self) -> JsonRecord {
        let mut record = JsonRecord::object();
        let cap = |number: Option<BigInt>| {
            number.map_or(JsonRecord::Native(Value::Null), JsonRecord::from_integer)
        };
        match self {
            Self::Unavailable { source } => {
                record.set("max_num_seqs", Value::Null);
                record.set("max_model_len", Value::Null);
                record.set_record("source", JsonRecord::from_text(source));
            }
            Self::Declared {
                source,
                max_num_seqs,
                max_model_len,
            } => {
                record.set_record("source", JsonRecord::from_text(source));
                record.set_record("max_num_seqs", cap(max_num_seqs));
                record.set_record("max_model_len", cap(max_model_len));
            }
        }
        record
    }
}

pub(crate) fn read_serving_caps(
    serving_yaml: &PyValue,
    dry_run: bool,
) -> Result<ServingCaps, Failure> {
    let missing = !serving_yaml.is_truthy() || !pyfs::is_file(&path_of(serving_yaml)?)?;
    if missing {
        if dry_run {
            return Ok(ServingCaps::Unavailable {
                source: cat!(
                    "unavailable(dry-run · 서빙 yaml 부재: ",
                    serving_yaml.display_text(),
                    ")"
                ),
            });
        }
        return Err(preset_error(cat!(
            "서빙 yaml 이 없다(",
            serving_yaml.display_text(),
            ") — 상한 필터 없이 측정하지 않는다(explorer 산출 configs/<config>.yaml)"
        )));
    }
    let path = path_of(serving_yaml)?;
    let bytes = pyfs::read_bytes(&path)?;
    let text = decode_replace(&bytes);
    let source = cat!("declared(", serving_yaml.display_text(), ")");
    let read_limit = |key| match yaml_integer(&text, key)? {
        YamlInteger::Absent => Ok(None),
        YamlInteger::Integer(number) => Ok(Some(number)),
        YamlInteger::Text(value) => Err(preset_error(cat!(
            "서빙 yaml ",
            serving_yaml.display_text(),
            " 의 ",
            key,
            "=",
            value.repr(),
            " 를 정수로 읽지 못했다"
        ))),
    };
    Ok(ServingCaps::Declared {
        source,
        max_num_seqs: read_limit("max-num-seqs")?,
        max_model_len: read_limit("max-model-len")?,
    })
}

/// `bytes.decode("utf-8", errors="replace")` with universal newlines, as `Path.read_text` reads it.
fn decode_replace(bytes: &[u8]) -> PyStr {
    let decoded = String::from_utf8_lossy(bytes);
    let mut points: Vec<u32> = Vec::with_capacity(decoded.len());
    let mut chars = decoded.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            points.push(u32::from('\n'));
        } else {
            points.push(u32::from(c));
        }
    }
    PyStr::from_code_points(points)
}

// ── CLI value parsing ───────────────────────────────────────────────────────────

fn all_digits(text: &PyStr) -> bool {
    !text.is_empty()
        && text
            .code_points()
            .iter()
            .all(|&p| (u32::from('0')..=u32::from('9')).contains(&p))
}

/// `_parse_cli_value(name, raw)`: the text of a command-line value as the knob's type. Nothing (or only blanks) is
/// `None`.
pub fn parse_cli_value(name: &PyValue, raw: &PyValue) -> Result<PyValue, Failure> {
    parse_knob(name, raw).map_err(ResolveError::into_failure)
}

fn parse_knob<V: ResolveValue>(name: &V, raw: &V) -> Result<V, ResolveError> {
    let spec = KNOB_SPECS.iter().find(|spec| name.is_text(spec.name));
    let Some(spec) = spec else {
        name.check_hashable()?;
        return Err(Failure::with_message("KeyError", PyStr::new(&name.repr())).into());
    };
    let text = raw.display_text();
    if raw.is_null() || raw.type_name() == "str" && text.is_blank() {
        return Ok(V::null());
    }
    let flag = || flag_of(spec.name);
    if spec.kind == "list" {
        let mut values = Vec::new();
        for token in split_on(&text, u32::from(',')) {
            let token = token.strip();
            if token.is_empty() {
                continue;
            }
            if !all_digits(&token) {
                return Err(preset_error(cat!(flag(), " 원소는 정수만: ", token.repr())).into());
            }
            let number = crate::pynumber::int_from_str(&token).map_err(Failure::from)?;
            values.push(V::from_integer(number)?);
        }
        return Ok(V::list(values));
    }
    if spec.value_type == ValueType::Int {
        let stripped = text.strip();
        if !all_digits(&stripped) {
            return Err(preset_error(cat!(flag(), " 는 정수다: ", raw.repr())).into());
        }
        let number = crate::pynumber::int_from_str(&stripped).map_err(Failure::from)?;
        return Ok(V::from_legacy(PyValue::Int(number))?);
    }
    if spec.value_type == ValueType::Dict {
        let refused = || preset_error(cat!(flag(), " 는 JSON 객체다: ", raw.repr()));
        return match loads_text_objects(&text) {
            Ok(value @ PyValue::Dict(_)) => Ok(V::from_legacy(value)?),
            Ok(_) => Err(refused().into()),
            Err(error) if error.is_value_error() => Err(refused().into()),
            Err(error) => {
                let text = error.to_string();
                Err(Failure::new(
                    "RecursionError",
                    text.strip_prefix("RecursionError: ").unwrap_or(&text),
                )
                .into())
            }
        };
    }
    Ok(V::from_text(text.strip())?)
}

/// `left + right` for the numbers a resolution adds (`bool` counts as 0 or 1); other types are the `TypeError`.
fn add_numbers(left: &PyValue, right: &PyValue) -> Result<PyValue, Failure> {
    let integer = |value: &PyValue| match value.peel() {
        PyValue::Int(number) => Some(number.clone()),
        PyValue::Bool(flag) => Some(BigInt::from(u8::from(*flag))),
        _ => None,
    };
    if let (Some(a), Some(b)) = (integer(left), integer(right)) {
        return Ok(PyValue::Int(a + b));
    }
    let real = |value: &PyValue| match value.peel() {
        PyValue::Float(number) => Some(*number),
        other => integer(other).and_then(|number| crate::pynumber::float_from_int(&number).ok()),
    };
    match (real(left), real(right)) {
        (Some(a), Some(b)) => Ok(PyValue::Float(a + b)),
        _ => Err(type_error(&format!(
            "unsupported operand type(s) for +: '{}' and '{}'",
            left.type_name(),
            right.type_name()
        ))),
    }
}

/// `text.split(separator)` for one code point.
fn split_on(text: &PyStr, separator: u32) -> Vec<PyStr> {
    text.code_points()
        .split(|&p| p == separator)
        .map(|part| PyStr::from_code_points(part.to_vec()))
        .collect()
}

/// `str.split(sep, 1)`: the text before and after the first separator.
fn split_once(text: &PyStr, separator: u32) -> Option<(PyStr, PyStr)> {
    let points = text.code_points();
    let at = points.iter().position(|&p| p == separator)?;
    Some((
        PyStr::from_code_points(points[..at].to_vec()),
        PyStr::from_code_points(points[at + 1..].to_vec()),
    ))
}

/// The items of a repeated option as texts: `it in items or []`.
fn item_texts<'a>(items: &'a PyValue, option: &str) -> Result<Vec<&'a PyStr>, Failure> {
    let _ = option;
    match items.peel() {
        PyValue::None => Ok(Vec::new()),
        PyValue::List(list) | PyValue::Tuple(list) => list
            .iter()
            .map(|entry| match entry.peel() {
                PyValue::Str(text) => Ok(text),
                other => Err(type_error(&format!(
                    "argument of type '{}' is not iterable",
                    other.type_name()
                ))),
            })
            .collect(),
        other if !other.is_truthy() => Ok(Vec::new()),
        other => Err(type_error(&format!(
            "'{}' object is not iterable",
            other.type_name()
        ))),
    }
}

/// `_parse_knob_reasons(items)`: `KNOB=CODE` texts as a dict (the same knob twice must agree).
pub fn parse_knob_reasons(items: &PyValue) -> Result<PyDict, Failure> {
    let mut out = PyDict::new();
    for text in item_texts(items, "--knob-reason")? {
        let Some((knob, code)) = split_once(text, u32::from('=')) else {
            return Err(preset_error(cat!(
                "--knob-reason 은 KNOB=CODE 모양이다: ",
                text.repr()
            )));
        };
        let (knob, code) = (knob.strip(), code.strip());
        let known = knob
            .to_utf8()
            .as_deref()
            .is_some_and(|name| knob_spec(name).is_some());
        if !known {
            let names: Vec<&str> = sorted_knob_names();
            return Err(preset_error(cat!(
                "--knob-reason 의 knob ",
                knob.repr(),
                " 를 모른다(",
                names_repr(&names),
                ")"
            )));
        }
        let key = knob.to_utf8().unwrap_or_default();
        if let Some(existing) = out.get(&key) {
            if !py_eq(existing, &PyValue::Str(code.clone())) {
                return Err(preset_error(cat!(
                    "--knob-reason ",
                    knob,
                    " 가 두 번 다른 값으로 왔다"
                )));
            }
        }
        out.insert(knob, PyValue::Str(code));
    }
    Ok(out)
}

/// `sorted(KNOB_SPECS)`
fn sorted_knob_names() -> Vec<&'static str> {
    let mut names: Vec<&'static str> = KNOB_SPECS.iter().map(|spec| spec.name).collect();
    names.sort_unstable();
    names
}

/// `_parse_pins(items)`: `KNOB=VALUE` texts as a dict (each knob once); the values stay raw text.
pub fn parse_pins(items: &PyValue) -> Result<PyDict, Failure> {
    let mut out = PyDict::new();
    for text in item_texts(items, "--pin")? {
        let Some((knob, raw)) = split_once(text, u32::from('=')) else {
            return Err(preset_error(cat!(
                "--pin 은 KNOB=VALUE 모양이다: ",
                text.repr()
            )));
        };
        let (knob, raw) = (knob.strip(), raw.strip());
        let known = knob
            .to_utf8()
            .as_deref()
            .is_some_and(|name| knob_spec(name).is_some());
        if !known {
            return Err(preset_error(cat!(
                "--pin 의 knob ",
                knob.repr(),
                " 를 모른다(",
                names_repr(&sorted_knob_names()),
                ")"
            )));
        }
        let key = knob.to_utf8().unwrap_or_default();
        if out.get(&key).is_some() {
            return Err(preset_error(cat!("--pin ", knob, " 가 두 번 왔다")));
        }
        out.insert(knob, PyValue::Str(raw));
    }
    Ok(out)
}

// ── resolve ─────────────────────────────────────────────────────────────────────

/// What `_campaign_pins` found: the campaign (if one was read), its `bench_pins` and why there are none.
#[derive(Clone)]
pub struct CampaignPins {
    pub campaign: Option<PyValue>,
    pub pins: PyDict,
    pub note: PyStr,
}

/// `_campaign_pins(campaign_id, repo_root)`: the knob pins of the campaign declaration. A declaration that exists
/// and is damaged is the repeat axis's own refusal (`RepeatAxisError`, not a `PresetError`).
pub fn campaign_pins(
    campaign_id: &PyValue,
    repo_root: &RepoRoot,
    owner: &dyn CampaignOwner,
) -> Result<CampaignPins, Failure> {
    let (campaign, budgets) =
        match read_budget_declaration(JsonField::Wire(campaign_id), repo_root, owner)? {
            BudgetDeclaration::Absent(note) => {
                return Ok(CampaignPins {
                    campaign: None,
                    pins: PyDict::new(),
                    note,
                })
            }
            BudgetDeclaration::Read { campaign, budgets } => (campaign, budgets),
        };
    let pins = match budgets.value().get("bench_pins") {
        None => PyDict::new(),
        Some(value) => match value.to_record().into_wire_object() {
            Some(map) => map,
            None => {
                return Err(preset_error(cat!(
                    "campaigns/",
                    campaign.display_text(),
                    "/campaign.yaml budgets.bench_pins 가 객체가 아니다"
                )))
            }
        },
    };
    for (other, key, value) in pins.keyed_entries() {
        let key_value = match other {
            Some(other) => rebuild_key(other),
            None => PyValue::Str(key.clone()),
        };
        if is_str(&key_value, "repeats") {
            return Err(preset_error(PyStr::new(
                "budgets.bench_pins.repeats 는 두 번째 자리다 — 반복 수 핀은 budgets.repeats 하나다",
            )));
        }
        let spec = match &key_value {
            PyValue::Str(text) => text.to_utf8().as_deref().and_then(knob_spec),
            _ => None,
        };
        let Some(spec) = spec else {
            return Err(preset_error(cat!(
                "budgets.bench_pins 의 ",
                key_value.repr(),
                " 를 모른다(",
                names_repr(&sorted_knob_names()),
                ")"
            )));
        };
        let well_formed = if spec.kind == "list" {
            matches!(value.peel(), PyValue::List(items)
                if !items.is_empty() && items.iter().all(|entry| ValueType::Int.accepts(entry)))
        } else {
            spec.value_type.accepts(value)
        };
        if !well_formed {
            return Err(preset_error(cat!(
                "budgets.bench_pins.",
                key_value.display_text(),
                "=",
                value.repr(),
                " 의 모양이 knob 과 다르다"
            )));
        }
    }
    Ok(CampaignPins {
        campaign: Some(campaign),
        pins,
        note: PyStr::default(),
    })
}

/// Inputs to one preset resolution. Null denotes an omitted optional value.
pub struct ResolveArguments<'a, V = Value, P = V, S = V> {
    pub preset_doc: &'a P,
    pub preset_name: &'a V,
    pub tool: &'a V,
    /// Sweep-flag values chosen by the agent.
    pub cli: &'a V,
    /// Human pins from `--pin KNOB=VALUE`.
    pub cli_pins: &'a V,
    pub pinned_by: &'a V,
    pub knob_reasons: &'a V,
    pub approved_by: &'a V,
    pub campaign_id: &'a V,
    pub serving: &'a S,
    pub repo_root: &'a RepoRoot,
    pub repeats_source: &'a V,
    pub dry_run: &'a V,
}

/// Resolved values and the ordered metadata block.
pub struct Resolution<V = Value> {
    pub values: V,
    pub block: V,
}

pub(crate) enum ResolveError {
    Failure(Failure),
    OutsideJson(BridgeError),
}

impl ResolveError {
    fn into_failure(self) -> Failure {
        match self {
            Self::Failure(error) => error,
            Self::OutsideJson(error) => type_error(&error.to_string()),
        }
    }
}

impl From<Failure> for ResolveError {
    fn from(error: Failure) -> Self {
        Self::Failure(error)
    }
}

impl From<BridgeError> for ResolveError {
    fn from(error: BridgeError) -> Self {
        Self::OutsideJson(error)
    }
}

/// Resolves S1 JSON values in the production path.
pub fn resolve(
    arguments: &ResolveArguments<'_>,
    owner: &dyn CampaignOwner,
) -> Result<Resolution, Failure> {
    resolve_with(arguments, &mut ResolutionReads::new(owner)).map_err(ResolveError::into_failure)
}

pub(crate) trait ResolveInput {
    fn as_json_field(&self) -> JsonField<'_>;
}

impl ResolveInput for Value {
    fn as_json_field(&self) -> JsonField<'_> {
        JsonField::Native(self)
    }
}

impl ResolveInput for PyValue {
    fn as_json_field(&self) -> JsonField<'_> {
        JsonField::Wire(self)
    }
}

impl ResolveInput for JsonRecord {
    fn as_json_field(&self) -> JsonField<'_> {
        self.value()
    }
}

fn native_input(input: &impl ResolveInput) -> Result<Cow<'_, Value>, BridgeError> {
    match input.as_json_field() {
        JsonField::Native(value) => Ok(Cow::Borrowed(value)),
        JsonField::Open(_) => Value::try_from(&input.as_json_field().to_wire()).map(Cow::Owned),
        JsonField::Wire(value) => Value::try_from(value).map(Cow::Owned),
    }
}

fn wire_input(input: &impl ResolveInput) -> Cow<'_, PyValue> {
    match input.as_json_field() {
        field @ (JsonField::Native(_) | JsonField::Open(_)) => Cow::Owned(field.to_wire()),
        JsonField::Wire(value) => Cow::Borrowed(value),
    }
}

/// The JSONL transport and OS text can carry values outside S1 JSON. Both
/// representations use the same resolution and ordering rules.
pub(crate) fn resolve_transport<T>(
    arguments: &ResolveArguments<'_, PyValue, impl ResolveInput, impl ResolveInput>,
    owner: &dyn CampaignOwner,
    native: impl FnOnce(Resolution) -> Result<T, Failure>,
    historical: impl FnOnce(Resolution<PyValue>) -> Result<T, Failure>,
) -> Result<T, Failure> {
    let mut reads = ResolutionReads::new(owner);
    let mut attempt = || -> Result<Resolution, ResolveError> {
        let preset_doc = native_input(arguments.preset_doc)?;
        let preset_name = Value::try_from(arguments.preset_name)?;
        let tool = Value::try_from(arguments.tool)?;
        let cli = Value::try_from(arguments.cli)?;
        let cli_pins = Value::try_from(arguments.cli_pins)?;
        let pinned_by = Value::try_from(arguments.pinned_by)?;
        let knob_reasons = Value::try_from(arguments.knob_reasons)?;
        let approved_by = Value::try_from(arguments.approved_by)?;
        let campaign_id = Value::try_from(arguments.campaign_id)?;
        let serving = native_input(arguments.serving)?;
        let repeats_source = Value::try_from(arguments.repeats_source)?;
        let dry_run = Value::try_from(arguments.dry_run)?;
        resolve_with(
            &ResolveArguments {
                preset_doc: &preset_doc,
                preset_name: &preset_name,
                tool: &tool,
                cli: &cli,
                cli_pins: &cli_pins,
                pinned_by: &pinned_by,
                knob_reasons: &knob_reasons,
                approved_by: &approved_by,
                campaign_id: &campaign_id,
                serving: &serving,
                repeats_source: &repeats_source,
                dry_run: &dry_run,
                repo_root: arguments.repo_root,
            },
            &mut reads,
        )
    };
    match attempt() {
        Ok(resolution) => native(resolution),
        Err(ResolveError::Failure(error)) => Err(error),
        Err(ResolveError::OutsideJson(_)) => {
            let preset_doc = wire_input(arguments.preset_doc);
            let serving = wire_input(arguments.serving);
            historical(
                resolve_with(
                    &ResolveArguments {
                        preset_doc: preset_doc.as_ref(),
                        preset_name: arguments.preset_name,
                        tool: arguments.tool,
                        cli: arguments.cli,
                        cli_pins: arguments.cli_pins,
                        pinned_by: arguments.pinned_by,
                        knob_reasons: arguments.knob_reasons,
                        approved_by: arguments.approved_by,
                        campaign_id: arguments.campaign_id,
                        serving: serving.as_ref(),
                        repo_root: arguments.repo_root,
                        repeats_source: arguments.repeats_source,
                        dry_run: arguments.dry_run,
                    },
                    &mut reads,
                )
                .map_err(ResolveError::into_failure)?,
            )
        }
    }
}

// The campaign owner can record a route observation on open. A value outside
// S1 JSON must not issue the same query a second time.
struct ResolutionReads<'a> {
    owner: &'a dyn CampaignOwner,
    pins: Option<CampaignPins>,
    repeats: Option<crate::repeat_owner::ResolvedRepeats>,
}

impl<'a> ResolutionReads<'a> {
    fn new(owner: &'a dyn CampaignOwner) -> Self {
        Self {
            owner,
            pins: None,
            repeats: None,
        }
    }

    fn pins(&mut self, campaign_id: &PyValue, root: &RepoRoot) -> Result<CampaignPins, Failure> {
        if let Some(found) = &self.pins {
            return Ok(found.clone());
        }
        let found = campaign_pins(campaign_id, root, self.owner)?;
        self.pins = Some(found.clone());
        Ok(found)
    }

    fn repeats(
        &mut self,
        request: RepeatInputs<'_>,
        root: &RepoRoot,
    ) -> Result<crate::repeat_owner::ResolvedRepeats, Failure> {
        if let Some(found) = &self.repeats {
            return Ok(found.clone());
        }
        let found = resolve_repeat_inputs(request, root, self.owner)?;
        self.repeats = Some(found.clone());
        Ok(found)
    }
}

struct KnobRecord<V> {
    name: PyStr,
    entries: V,
}

fn is_text<V: ResolveValue>(value: &V, text: &str) -> bool {
    value.is_text(text)
}

fn resolve_eq<V: ResolveValue>(left: &V, right: &V) -> bool {
    left.equal(right)
}

fn resolve_contains<V: ResolveValue>(items: &[V], needle: &V) -> bool {
    items.iter().any(|item| item.same_or_equal(needle))
}

fn required<V: ResolveValue>(value: &V, key: &str) -> Result<V, Failure> {
    value.required(key)
}

fn lookup<V: ResolveValue>(value: &V, key: &str) -> Result<V, Failure> {
    if value.is_object() {
        return Ok(value.field(key).cloned().unwrap_or_else(V::null));
    }
    Err(no_method(value, "get"))
}

fn no_method<V: ResolveValue>(value: &V, attribute: &str) -> Failure {
    Failure::new(
        "AttributeError",
        &format!(
            "'{}' object has no attribute '{attribute}'",
            value.type_name()
        ),
    )
}

fn resolve_object_or_empty<V: ResolveValue>(value: &V) -> Result<V, Failure> {
    if value.is_object() {
        Ok(value.clone())
    } else if !value.is_truthy() {
        Ok(V::object())
    } else {
        Err(type_error(&format!(
            "'{}' object is not iterable",
            value.type_name()
        )))
    }
}

pub(crate) trait ResolveValue: Clone + ResolveInput {
    fn null() -> Self;
    fn boolean(value: bool) -> Self;
    fn int(value: i64) -> Self;
    fn string(value: &str) -> Self;
    fn list(items: Vec<Self>) -> Self;
    fn object() -> Self;
    fn from_legacy(value: PyValue) -> Result<Self, BridgeError>;
    fn from_integer(number: BigInt) -> Result<Self, BridgeError> {
        Self::from_legacy(PyValue::Int(number))
    }
    fn to_legacy(&self) -> PyValue;
    fn into_record(self) -> JsonRecord;
    fn path(&self) -> Result<PyStr, Failure>;
    fn from_text(text: PyStr) -> Result<Self, BridgeError> {
        Self::from_legacy(PyValue::Str(text))
    }
    fn set(&mut self, key: &str, value: Self);
    fn insert(&mut self, key: PyStr, value: Self) -> Result<(), BridgeError>;
    fn field(&self, key: &str) -> Option<&Self>;
    fn entries(&self, attribute: &str) -> Result<Vec<(PyStr, Self)>, Failure>;
    fn items(&self) -> Result<Vec<Self>, Failure>;
    fn required(&self, key: &str) -> Result<Self, Failure>;
    fn is_object(&self) -> bool;
    fn is_empty(&self) -> bool;
    fn is_null(&self) -> bool;
    fn is_text(&self, value: &str) -> bool;
    fn is_truthy(&self) -> bool;
    fn type_name(&self) -> &'static str;
    fn display_text(&self) -> PyStr;
    fn repr(&self) -> String;
    fn equal(&self, other: &Self) -> bool;
    fn same_or_equal(&self, other: &Self) -> bool;
    fn check_hashable(&self) -> Result<(), Failure>;
    fn normalized(&self) -> Result<Self, Failure>;
    fn compare(&self, op: Compare, other: &Self) -> Result<bool, Failure>;
    fn decimal_text(&self) -> Result<PyStr, Failure>;
    fn sort(values: &mut Vec<Self>) -> Result<(), Failure>;
    fn sorted_unique(values: Vec<Self>) -> Result<Vec<Self>, Failure>;
    fn shell_text(&self) -> PyStr;
    fn add(left: &Self, right: &Self) -> Result<Self, ResolveError> {
        Ok(Self::from_legacy(add_numbers(
            &left.to_legacy(),
            &right.to_legacy(),
        )?)?)
    }
}

impl ResolveValue for Value {
    fn null() -> Self {
        Self::Null
    }
    fn boolean(value: bool) -> Self {
        Self::Bool(value)
    }
    fn int(value: i64) -> Self {
        Self::from(value)
    }
    fn string(value: &str) -> Self {
        Self::String(value.to_owned())
    }
    fn list(items: Vec<Self>) -> Self {
        Self::Array(items)
    }
    fn object() -> Self {
        Self::Object(Map::new())
    }
    fn from_legacy(value: PyValue) -> Result<Self, BridgeError> {
        Self::try_from(&value)
    }
    fn to_legacy(&self) -> PyValue {
        PyValue::from(self)
    }
    fn into_record(self) -> JsonRecord {
        JsonRecord::Native(self)
    }
    fn path(&self) -> Result<PyStr, Failure> {
        self.as_str()
            .map(|text| pyfs::normalize(&PyStr::new(text)))
            .ok_or_else(|| {
                type_error(&format!(
                    "expected str, bytes or os.PathLike object, not {}",
                    self.type_name()
                ))
            })
    }
    fn from_integer(number: BigInt) -> Result<Self, BridgeError> {
        use num_traits::ToPrimitive;
        if let Some(number) = number.to_i64() {
            return Ok(Self::from(number));
        }
        if let Some(number) = number.to_u64() {
            return Ok(Self::from(number));
        }
        Self::from_legacy(PyValue::Int(number))
    }
    fn from_text(text: PyStr) -> Result<Self, BridgeError> {
        match text.to_utf8() {
            Some(text) => Ok(Self::String(text)),
            None => Self::from_legacy(PyValue::Str(text)),
        }
    }
    fn add(left: &Self, right: &Self) -> Result<Self, ResolveError> {
        if let (Some(left), Some(right)) = (preset_integer(left), preset_integer(right)) {
            let total = left + right;
            if let Some(number) = Number::from_i128(total) {
                return Ok(Self::Number(number));
            }
            return Ok(Self::from_integer(total.into())?);
        }
        let numeric = |value: &Self| {
            preset_integer(value)
                .map(|integer| integer as f64)
                .or_else(|| value.as_f64())
        };
        if let (Some(left), Some(right)) = (numeric(left), numeric(right)) {
            let total = left + right;
            if let Some(number) = Number::from_f64(total) {
                return Ok(Self::Number(number));
            }
            return Ok(Self::from_legacy(PyValue::Float(total))?);
        }
        Err(type_error(&format!(
            "unsupported operand type(s) for +: '{}' and '{}'",
            left.type_name(),
            right.type_name(),
        ))
        .into())
    }
    fn shell_text(&self) -> PyStr {
        match self {
            Self::Array(items) => {
                let mut text = PyStr::default();
                for (index, item) in items.iter().enumerate() {
                    if index > 0 {
                        text.push_str(",");
                    }
                    text.push_py(&item.display_text());
                }
                text
            }
            Self::Null => PyStr::default(),
            other => other.display_text(),
        }
    }
    fn set(&mut self, key: &str, value: Self) {
        self.as_object_mut()
            .expect("preset record")
            .insert(key.to_owned(), value);
    }
    fn insert(&mut self, key: PyStr, value: Self) -> Result<(), BridgeError> {
        let key = match Self::from_text(key)? {
            Self::String(key) => key,
            _ => unreachable!("converted a string"),
        };
        self.as_object_mut()
            .expect("preset record")
            .insert(key, value);
        Ok(())
    }
    fn field(&self, key: &str) -> Option<&Self> {
        self.get(key)
    }
    fn entries(&self, attribute: &str) -> Result<Vec<(PyStr, Self)>, Failure> {
        let map = self.as_object().ok_or_else(|| no_method(self, attribute))?;
        Ok(map
            .iter()
            .map(|(key, value)| (PyStr::new(key), value.clone()))
            .collect())
    }
    fn items(&self) -> Result<Vec<Self>, Failure> {
        match self {
            Self::Array(items) => Ok(items.clone()),
            Self::String(text) => Ok(text
                .chars()
                .map(|ch| Self::String(ch.to_string()))
                .collect()),
            Self::Object(map) => Ok(map.keys().cloned().map(Self::String).collect()),
            _ => Err(type_error(&format!(
                "'{}' object is not iterable",
                self.type_name()
            ))),
        }
    }
    fn required(&self, key: &str) -> Result<Self, Failure> {
        match self {
            Self::Object(map) => map.get(key).cloned().ok_or_else(|| key_error(key)),
            Self::Array(_) => Err(type_error(
                "list indices must be integers or slices, not str",
            )),
            Self::String(_) => Err(type_error("string indices must be integers, not 'str'")),
            _ => Err(type_error(&format!(
                "'{}' object is not subscriptable",
                self.type_name()
            ))),
        }
    }
    fn is_object(&self) -> bool {
        self.is_object()
    }
    fn is_empty(&self) -> bool {
        self.as_object().is_some_and(Map::is_empty)
    }
    fn is_null(&self) -> bool {
        self.is_null()
    }
    fn is_text(&self, value: &str) -> bool {
        self.as_str() == Some(value)
    }
    fn is_truthy(&self) -> bool {
        policy_gate::completion_gate::truthy(Some(self))
    }
    fn type_name(&self) -> &'static str {
        policy_publisher::json::type_name(self)
    }
    fn display_text(&self) -> PyStr {
        crate::report_support::display_json(self)
    }
    fn repr(&self) -> String {
        self.to_legacy().repr()
    }
    fn equal(&self, other: &Self) -> bool {
        preset_json_eq(self, other)
    }
    fn same_or_equal(&self, other: &Self) -> bool {
        self.equal(other)
    }
    fn check_hashable(&self) -> Result<(), Failure> {
        match self {
            Self::Array(_) => Err(type_error("unhashable type: 'list'")),
            Self::Object(_) => Err(type_error("unhashable type: 'dict'")),
            _ => Ok(()),
        }
    }
    fn normalized(&self) -> Result<Self, Failure> {
        if self.is_object() {
            // Option objects compare by the historical sorted JSON text.
            let text = json_text(self, JsonText::AsciiSorted);
            return Ok(Self::String(text.to_utf8().expect("ASCII JSON")));
        }
        Ok(self.clone())
    }
    fn compare(&self, op: Compare, other: &Self) -> Result<bool, Failure> {
        let ordering =
            preset_number_order(self, other).or_else(|| Some(self.as_str()?.cmp(other.as_str()?)));
        if let Some(ordering) = ordering {
            return Ok(match op {
                Compare::Less => ordering.is_lt(),
                Compare::LessEqual => ordering.is_le(),
                Compare::Greater => ordering.is_gt(),
                Compare::GreaterEqual => ordering.is_ge(),
            });
        }
        compare(op, &self.to_legacy(), &other.to_legacy()).map_err(Failure::from)
    }
    fn decimal_text(&self) -> Result<PyStr, Failure> {
        if let Some(integer) = preset_integer(self) {
            return Ok(PyStr::new(&integer.to_string()));
        }
        percent_d(&self.to_legacy())
    }
    fn sort(values: &mut Vec<Self>) -> Result<(), Failure> {
        // Preset lists are integers and stray reason keys are strings.
        // Malformed oracle values still use the original comparison sequence.
        if values
            .iter()
            .all(|value| value.is_number() || value.is_boolean())
        {
            values.sort_by(|left, right| preset_number_order(left, right).expect("numbers"));
        } else if values.iter().all(Value::is_string) {
            values.sort_by(|left, right| left.as_str().cmp(&right.as_str()));
        } else {
            use num_traits::ToPrimitive;
            let keys = values
                .iter()
                .map(ResolveValue::to_legacy)
                .collect::<Vec<_>>();
            let positions = (0..values.len()).map(PyValue::int).collect();
            let order = sorted_by_key(positions, &keys)?;
            let mut original = std::mem::take(values);
            for position in order {
                let index = position
                    .as_plain_int()
                    .and_then(|value| value.to_usize())
                    .expect("sort position");
                values.push(std::mem::take(&mut original[index]));
            }
        }
        Ok(())
    }
    fn sorted_unique(values: Vec<Self>) -> Result<Vec<Self>, Failure> {
        let mut distinct = Vec::new();
        for value in values {
            value.check_hashable()?;
            if !resolve_contains(&distinct, &value) {
                distinct.push(value);
            }
        }
        Self::sort(&mut distinct)?;
        Ok(distinct)
    }
}

fn preset_integer(value: &Value) -> Option<i128> {
    match value {
        Value::Bool(flag) => Some(i128::from(*flag)),
        Value::Number(number) => number
            .as_i64()
            .map(i128::from)
            .or_else(|| number.as_u64().map(i128::from)),
        _ => None,
    }
}

fn preset_number_order(left: &Value, right: &Value) -> Option<std::cmp::Ordering> {
    fn compare_float(integer: i128, float: f64) -> std::cmp::Ordering {
        integer.cmp(&(float as i128)).then_with(|| {
            0.0_f64
                .partial_cmp(&float.fract())
                .expect("finite JSON float")
        })
    }
    match (preset_integer(left), preset_integer(right)) {
        (Some(a), Some(b)) => Some(a.cmp(&b)),
        (Some(a), None) => Some(compare_float(a, right.as_f64()?)),
        (None, Some(b)) => Some(compare_float(b, left.as_f64()?).reverse()),
        (None, None) => left.as_f64()?.partial_cmp(&right.as_f64()?),
    }
}

fn preset_json_eq(left: &Value, right: &Value) -> bool {
    if let Some(ordering) = preset_number_order(left, right) {
        return ordering.is_eq();
    }
    match (left, right) {
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| preset_json_eq(a, b))
        }
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len()
                && a.iter()
                    .all(|(key, a)| b.get(key).is_some_and(|b| preset_json_eq(a, b)))
        }
        _ => left == right,
    }
}

impl ResolveValue for PyValue {
    fn null() -> Self {
        Self::None
    }
    fn boolean(value: bool) -> Self {
        Self::Bool(value)
    }
    fn int(value: i64) -> Self {
        PyValue::int(value)
    }
    fn string(value: &str) -> Self {
        Self::str(value)
    }
    fn list(items: Vec<Self>) -> Self {
        Self::List(items)
    }
    fn object() -> Self {
        Self::Dict(PyDict::new())
    }
    fn from_legacy(value: PyValue) -> Result<Self, BridgeError> {
        Ok(value)
    }
    fn to_legacy(&self) -> PyValue {
        self.clone()
    }
    fn into_record(self) -> JsonRecord {
        JsonRecord::Wire(self)
    }
    fn path(&self) -> Result<PyStr, Failure> {
        path_of(self)
    }
    fn shell_text(&self) -> PyStr {
        shell_text(self)
    }
    fn set(&mut self, key: &str, value: Self) {
        let Self::Dict(map) = self else {
            unreachable!("preset record")
        };
        map.set(key, value);
    }
    fn insert(&mut self, key: PyStr, value: Self) -> Result<(), BridgeError> {
        let Self::Dict(map) = self else {
            unreachable!("preset record")
        };
        map.insert(key, value);
        Ok(())
    }
    fn field(&self, key: &str) -> Option<&Self> {
        match self.peel() {
            Self::Dict(map) => map.get(key),
            _ => None,
        }
    }
    fn entries(&self, attribute: &str) -> Result<Vec<(PyStr, Self)>, Failure> {
        match self.peel() {
            Self::Dict(map) => Ok(map.iter().cloned().collect()),
            _ => Err(no_method(self, attribute)),
        }
    }
    fn items(&self) -> Result<Vec<Self>, Failure> {
        list_items(self)
    }
    fn required(&self, key: &str) -> Result<Self, Failure> {
        item(self, key)
    }
    fn is_object(&self) -> bool {
        matches!(self.peel(), Self::Dict(_))
    }
    fn is_empty(&self) -> bool {
        matches!(self.peel(), Self::Dict(map) if map.is_empty())
    }
    fn is_null(&self) -> bool {
        matches!(self.peel(), Self::None)
    }
    fn is_text(&self, value: &str) -> bool {
        is_str(self, value)
    }
    fn is_truthy(&self) -> bool {
        PyValue::is_truthy(self)
    }
    fn type_name(&self) -> &'static str {
        PyValue::type_name(self)
    }
    fn display_text(&self) -> PyStr {
        PyValue::display_text(self)
    }
    fn repr(&self) -> String {
        PyValue::repr(self)
    }
    fn equal(&self, other: &Self) -> bool {
        py_eq(self, other)
    }
    fn same_or_equal(&self, other: &Self) -> bool {
        same_or_eq(self, other)
    }
    fn check_hashable(&self) -> Result<(), Failure> {
        check_hashable(self)
    }
    fn normalized(&self) -> Result<Self, Failure> {
        norm(self)
    }
    fn compare(&self, op: Compare, other: &Self) -> Result<bool, Failure> {
        compare(op, self.peel(), other.peel()).map_err(Failure::from)
    }
    fn decimal_text(&self) -> Result<PyStr, Failure> {
        percent_d(self)
    }
    fn sort(values: &mut Vec<Self>) -> Result<(), Failure> {
        let keys = values.clone();
        *values = sorted_by_key(std::mem::take(values), &keys)?;
        Ok(())
    }
    fn sorted_unique(values: Vec<Self>) -> Result<Vec<Self>, Failure> {
        sorted_unique(values)
    }
}

/// `resolve(preset_doc, preset_name, ...)`: the resolution order is CLI pin > campaign pin > Agent choice > preset
/// default. Returns the values and the record block; a violation is a `PresetError` (the start is refused).
fn resolve_with<V: ResolveValue>(
    arguments: &ResolveArguments<'_, V>,
    reads: &mut ResolutionReads<'_>,
) -> Result<Resolution<V>, ResolveError> {
    let &ResolveArguments {
        preset_doc,
        preset_name,
        tool,
        cli,
        cli_pins,
        pinned_by,
        knob_reasons,
        approved_by,
        campaign_id,
        serving,
        repo_root,
        repeats_source,
        dry_run,
    } = arguments;
    if !KNOWN_TOOLS.iter().any(|name| tool.is_text(name)) {
        return Err(preset_error(cat!(
            "--tool 은 ",
            names_repr(&KNOWN_TOOLS),
            " 중 하나다: ",
            tool.repr()
        ))
        .into());
    }
    let knob_reasons = resolve_object_or_empty(knob_reasons)?;
    let cli_pins = resolve_object_or_empty(cli_pins)?;
    let pinned_text_present = pinned_by.is_truthy() && !pinned_by.display_text().strip().is_empty();
    if !cli_pins.is_empty() && !pinned_text_present {
        return Err(preset_error(PyStr::new(
            "--pin 은 --pinned-by <사람 발화 전사> 와 함께만 쓴다(귀속 없는 핀은 Agent 선택이다)",
        ))
        .into());
    }
    if pinned_by.is_truthy() && cli_pins.is_empty() {
        return Err(preset_error(PyStr::new(
            "--pinned-by 는 --pin KNOB=VALUE 와 함께 쓴다(무엇을 핀했는지 없다)",
        ))
        .into());
    }
    let knobs_value = required(preset_doc, "knobs")?;
    let campaign = reads.pins(&campaign_id.to_legacy(), repo_root)?;
    let campaign_id_output = V::from_legacy(campaign.campaign.unwrap_or(PyValue::None))?;
    let campaign_pins = V::from_legacy(PyValue::Dict(campaign.pins))?;
    let preset_label = preset_name.display_text();
    let mut values = V::object();
    let mut records: Vec<KnobRecord<V>> = Vec::new();
    let knob_entries = knobs_value.entries("items")?;
    for (name_text, spec) in &knob_entries {
        let name_value = V::from_text(name_text.clone())?;
        let name_utf8 = name_text.to_utf8().unwrap_or_default();
        let kind = required(spec, "kind")?;
        let is_list = is_text(&kind, "list");
        let mut grade_of: GradeMap<'_, V> = GradeMap::default();
        for option in ResolveValue::items(&required(spec, "options")?)? {
            grade_of.set(
                Cow::Owned(ResolveValue::normalized(&required(&option, "value")?)?),
                Cow::Owned(required(&option, "grade")?),
            )?;
        }
        let cli_raw = lookup(cli, &name_utf8)?;
        let cli_value = parse_knob(&name_value, &cli_raw)?;
        let pin_value = match cli_pins.field(&name_utf8) {
            Some(raw) => parse_knob(&name_value, raw)?,
            None => V::null(),
        };
        let pin_present = !pin_value.is_null();
        let cli_present = !cli_value.is_null();
        if pin_present && cli_present && !resolve_eq(&cli_value, &pin_value) {
            return Err(preset_error(cat!(
                flag_of(&name_utf8),
                "=",
                cli_value.repr(),
                "(Agent) 와 --pin ",
                name_utf8.as_str(),
                "=",
                pin_value.repr(),
                "(사람)가 다르다 — 사람 핀을 조용히 덮지 않는다"
            ))
            .into());
        }
        let mut rec = V::object();
        rec.set("owner", required(spec, "owner")?);
        let campaign_pin = campaign_pins.field(&name_utf8);
        let campaign_pin_listed = campaign_pin.is_some();
        if name_utf8 == "bench_budget_mib"
            && !is_text(tool, "guidellm")
            && !cli_present
            && !pin_present
            && !campaign_pin_listed
        {
            rec.set("value", V::null());
            rec.set("source", V::string("not_applicable"));
            rec.set("grade", V::null());
            rec.set("reason", V::null());
            rec.set(
                "note",
                V::from_text(cat!(
                    "--tool ",
                    tool.display_text(),
                    " 는 벤치 컨테이너를 띄우지 않는다(예산은 guidellm 전용)"
                ))?,
            );
            records.push(KnobRecord {
                name: name_text.clone(),
                entries: rec,
            });
            values.insert(name_text.clone(), V::null())?;
            continue;
        }
        let source: &str;
        let value: V;
        if name_utf8 == "repeats" {
            let attributed = repeats_source.is_truthy() || pin_present;
            let repeats_value = if pin_present {
                pin_value.clone()
            } else {
                cli_value.clone()
            };
            let source_text = if repeats_source.is_truthy() {
                repeats_source.clone()
            } else if pin_present {
                V::from_text(cat!("pinned-by: ", pinned_by.display_text()))?
            } else {
                V::null()
            };
            let preset_default = required(spec, "default")?;
            let request = RepeatInputs {
                argv_value: repeats_value.as_json_field(),
                argv_source: source_text.as_json_field(),
                campaign_id: campaign_id.as_json_field(),
                preset_default: preset_default.as_json_field(),
                preset_source: preset_name.as_json_field(),
            };
            let resolved = match reads.repeats(request, repo_root) {
                Ok(resolved) => resolved,
                Err(failure) if failure.class == "RepeatAxisError" => {
                    return Err(preset_error(cat!("반복 수: ", failure.message)).into());
                }
                Err(failure) => return Err(failure.into()),
            };
            let text = resolved.source.to_utf8().unwrap_or_default();
            source = if text.starts_with("declared(argv") {
                if attributed {
                    "cli_pin"
                } else {
                    "agent"
                }
            } else if text.starts_with("declared(campaigns") {
                "campaign"
            } else {
                "preset"
            };
            value = V::from_integer(resolved.count)?;
            rec.set("repeats_source", V::from_text(resolved.source)?);
        } else if pin_present {
            source = "cli_pin";
            value = pin_value.clone();
            if let Some(listed) = campaign_pin {
                if !listed.is_null() && !resolve_eq(listed, &pin_value) {
                    rec.set("overrode_campaign_pin", listed.clone());
                }
            }
        } else if let Some(listed) = campaign_pin.filter(|v| !v.is_null()) {
            if cli_present && !resolve_eq(&cli_value, listed) {
                return Err(preset_error(cat!(
                    flag_of(&name_utf8),
                    ": Agent 선택 ",
                    cli_value.repr(),
                    " 가 사람 핀(campaigns/",
                    campaign_id_output.display_text(),
                    " budgets.bench_pins.",
                    name_utf8.as_str(),
                    "=",
                    listed.repr(),
                    ")과 다르다 — 조용히 덮어쓰지 않는다(사람 핀이면 --pinned-by 로 귀속을 밝혀라)"
                ))
                .into());
            }
            source = "campaign";
            value = listed.clone();
        } else if cli_present {
            source = "agent";
            value = cli_value.clone();
        } else if !required(spec, "default")?.is_null() || is_dataset_knob(&name_utf8) {
            source = "preset";
            value = required(spec, "default")?;
        } else {
            let choices: Vec<V> = ResolveValue::items(&required(spec, "options")?)?
                .iter()
                .map(|option| required(option, "value"))
                .collect::<Result<_, _>>()?;
            return Err(preset_error(cat!(
                flag_of(&name_utf8),
                " 는 필수다 — 프리셋 ",
                preset_label,
                " 에 기본값이 없다(기본값 없음 결정). 선택지: ",
                V::list(choices).repr()
            ))
            .into());
        }
        let mut vals: Vec<V> = if is_list {
            ResolveValue::items(&value)?
        } else {
            vec![value]
        };
        if name_utf8 == "levels" && !resolve_contains(&vals, &V::int(VERDICT_LEVEL)) {
            vals.insert(0, V::int(VERDICT_LEVEL));
            rec.set("verdict_point_added", V::boolean(true));
        }
        if is_list {
            vals = V::sorted_unique(vals)?;
        }
        let option_values = |spec: &V| -> Result<V, Failure> {
            let mut list = Vec::new();
            for option in ResolveValue::items(&required(spec, "options")?)? {
                list.push(required(&option, "value")?);
            }
            Ok(V::list(list))
        };
        let mut outside = Vec::new();
        for entry in &vals {
            if !grade_of.contains(&ResolveValue::normalized(entry)?)? {
                outside.push(entry.clone());
            }
        }
        if !outside.is_empty() {
            return Err(preset_error(cat!(
                flag_of(&name_utf8),
                "=",
                V::list(outside).repr(),
                " 가 프리셋 ",
                preset_label,
                " 의 선택지 밖이다(선택지 ",
                option_values(spec)?.repr(),
                ") — 선택지를 늘리려면 프리셋을 고친다(리뷰 대상)"
            ))
            .into());
        }
        let mut grades: GradeMap<'_, V> = GradeMap::default();
        for entry in &vals {
            let normed = ResolveValue::normalized(entry)?;
            let grade = grade_of.get(&normed)?.cloned().unwrap_or(V::null());
            grades.set(Cow::Owned(normed), Cow::Owned(grade))?;
        }
        let reason: V;
        if source == "cli_pin" || source == "campaign" {
            reason = V::string(HUMAN_PIN_REASON);
        } else if source == "preset" {
            reason = V::string(DEFAULT_REASON);
        } else {
            let reasons_allowed = ResolveValue::items(&required(spec, "reasons")?)?;
            let agent_reasons: Vec<V> = reasons_allowed
                .iter()
                .filter(|code| !code.is_text(HUMAN_PIN_REASON))
                .cloned()
                .collect();
            let mut given = knob_reasons.field(&name_utf8).cloned().unwrap_or(V::null());
            let default = required(spec, "default")?;
            let is_default = if default.is_null() {
                false
            } else if is_list {
                let mut expected = vec![V::int(VERDICT_LEVEL)];
                expected.extend(ResolveValue::items(&default)?);
                let expected = V::sorted_unique(expected)?;
                resolve_eq(&V::list(vals.clone()), &V::list(expected))
            } else {
                resolve_eq(
                    &ResolveValue::normalized(&vals[0])?,
                    &ResolveValue::normalized(&default)?,
                )
            };
            if given.is_null() {
                if !is_default {
                    let joined: Vec<PyStr> = agent_reasons
                        .iter()
                        .map(ResolveValue::display_text)
                        .collect();
                    let mut text = PyStr::default();
                    for (index, code) in joined.iter().enumerate() {
                        if index > 0 {
                            text.push_str("|");
                        }
                        text.push_py(code);
                    }
                    let shown = if is_list {
                        V::list(vals.clone()).display_text()
                    } else {
                        vals[0].display_text()
                    };
                    return Err(preset_error(cat!(
                        flag_of(&name_utf8),
                        "=",
                        shown,
                        " 는 Agent 선택인데 근거 코드가 없다 — --knob-reason ",
                        name_utf8.as_str(),
                        "=<",
                        text,
                        ">"
                    ))
                    .into());
                }
                given = V::string(DEFAULT_REASON);
            }
            if !resolve_contains(&reasons_allowed, &given) || is_text(&given, HUMAN_PIN_REASON) {
                return Err(preset_error(cat!(
                    "--knob-reason ",
                    name_utf8.as_str(),
                    "=",
                    given.display_text(),
                    " 는 이 knob 의 Agent 근거 코드가 아니다(허용 ",
                    V::list(agent_reasons).repr(),
                    ")"
                ))
                .into());
            }
            reason = given;
            let escalated: Vec<V> = grades
                .iter()
                .filter(|(_, grade)| grade.is_text("escalate"))
                .map(|(key, _)| key.clone())
                .collect();
            if !escalated.is_empty() {
                let owner_note = if is_text(&required(spec, "owner")?, "user") {
                    " (owner: user knob)"
                } else {
                    ""
                };
                return Err(preset_error(cat!(
                    flag_of(&name_utf8),
                    "=",
                    V::list(escalated).display_text(),
                    " 는 escalate 등급이다 — 사람 핀(--pinned-by · campaign.yaml budgets.bench_pins)으로만 열린다",
                    owner_note
                )).into());
            }
            let confirm: Vec<V> = grades
                .iter()
                .filter(|(_, grade)| grade.is_text("confirm"))
                .map(|(key, _)| key.clone())
                .collect();
            if !confirm.is_empty() && !approved_by.is_truthy() {
                return Err(preset_error(cat!(
                    flag_of(&name_utf8),
                    "=",
                    V::list(confirm).display_text(),
                    " 는 confirm 등급이다 — 셀별 사전 승인(사람 발화 전사 --approved-by)이 있을 때만 Agent 가 고른다"
                )).into());
            }
            if !confirm.is_empty() {
                rec.set("approved_by", approved_by.clone());
            }
        }
        // the serving cap filter
        let mut filtered: Vec<V> = Vec::new();
        let cap = required(spec, "serving_cap")?;
        if is_text(&cap, CAP_LE_MAX_NUM_SEQS) {
            let limit = lookup(serving, "max_num_seqs")?;
            let source_text = lookup(serving, "source")?;
            if limit.is_null() {
                rec.set(
                    "serving_cap_applied",
                    V::from_text(cat!(
                        "not_applied(서빙 yaml 에 max-num-seqs 선언 없음 · ",
                        source_text.display_text(),
                        ")"
                    ))?,
                );
            } else {
                let mut keep = Vec::new();
                for entry in &vals {
                    if entry.compare(Compare::LessEqual, &limit)?
                        || resolve_eq(entry, &V::int(VERDICT_LEVEL))
                    {
                        keep.push(entry.clone());
                    }
                }
                for entry in &vals {
                    if !resolve_contains(&keep, entry) {
                        let mut dropped = V::object();
                        dropped.set("value", entry.clone());
                        dropped.set(
                            "reason",
                            V::from_text(cat!(
                                "> max-num-seqs ",
                                ResolveValue::decimal_text(&limit)?,
                                " (",
                                source_text.display_text(),
                                ")"
                            ))?,
                        );
                        filtered.push(dropped);
                    }
                }
                vals = keep;
                rec.set(
                    "serving_cap_applied",
                    V::from_text(cat!(
                        "le_max_num_seqs(",
                        ResolveValue::decimal_text(&limit)?,
                        ")"
                    ))?,
                );
                if vals.is_empty() {
                    return Err(preset_error(cat!(
                        flag_of(&name_utf8),
                        ": 상한 필터 뒤 남은 레벨이 없다"
                    ))
                    .into());
                }
            }
        }
        rec.set(
            "value",
            if is_list {
                V::list(vals.clone())
            } else {
                vals[0].clone()
            },
        );
        rec.set("source", V::string(source));
        let grade_value = if is_list {
            let mut map = V::object();
            for entry in &vals {
                let key = entry.display_text();
                let grade = grades
                    .get(&ResolveValue::normalized(entry)?)?
                    .cloned()
                    .unwrap_or(V::null());
                map.insert(key, grade)?;
            }
            map
        } else {
            grades
                .get(&ResolveValue::normalized(&vals[0])?)?
                .cloned()
                .unwrap_or(V::null())
        };
        rec.set("grade", grade_value);
        rec.set("reason", reason);
        if !filtered.is_empty() {
            rec.set("filtered_out", V::list(filtered));
        }
        values.insert(
            name_text.clone(),
            if is_list {
                V::list(vals)
            } else {
                vals.remove(0)
            },
        )?;
        records.push(KnobRecord {
            name: name_text.clone(),
            entries: rec,
        });
    }
    // input_len cap, once both lengths are known
    let input_len_spec = required(&knobs_value, "input_len")?;
    if is_text(
        &required(&input_len_spec, "serving_cap")?,
        CAP_INPUT_PLUS_OUTPUT,
    ) {
        let model_len = lookup(serving, "max_model_len")?;
        let source_text = lookup(serving, "source")?;
        let record = records
            .iter_mut()
            .find(|record| record.name.equals("input_len"))
            .ok_or_else(|| key_error("input_len"))?;
        if model_len.is_null() {
            record.entries.set(
                "serving_cap_applied",
                V::from_text(cat!(
                    "not_applied(서빙 yaml 에 max-model-len 선언 없음 · ",
                    source_text.display_text(),
                    ")"
                ))?,
            );
        } else {
            let input_len = values.field("input_len").cloned().unwrap_or(V::null());
            let output_len = values
                .field("output_len")
                .cloned()
                .ok_or_else(|| key_error("output_len"))?;
            let need = V::add(&input_len, &output_len)?;
            if need.compare(Compare::Greater, &model_len)? {
                return Err(preset_error(cat!(
                    "--input-len ",
                    ResolveValue::decimal_text(&input_len)?,
                    " + --output-len ",
                    ResolveValue::decimal_text(&output_len)?,
                    " = ",
                    ResolveValue::decimal_text(&need)?,
                    " > max-model-len ",
                    ResolveValue::decimal_text(&model_len)?,
                    " (",
                    source_text.display_text(),
                    ") — 서빙 context window 밖은 측정하지 않는다"
                ))
                .into());
            }
            record.entries.set(
                "serving_cap_applied",
                V::from_text(cat!(
                    "input_plus_output_le_max_model_len(",
                    ResolveValue::decimal_text(&model_len)?,
                    ")"
                ))?,
            );
        }
    }
    // the dataset axis: the cross rule, the tool pairing and the measurement-time check of the source
    let mut dataset = V::object();
    for name in DATASET_KNOBS {
        let found = values.field(name).cloned().ok_or_else(|| key_error(name))?;
        dataset.set(name, found);
    }
    let cross = cross_problems(&|name| dataset.field(name).expect("collected dataset knob"));
    if !cross.is_empty() {
        let mut joined = PyStr::default();
        for (index, problem) in cross.iter().enumerate() {
            if index > 0 {
                joined.push_str("; ");
            }
            joined.push_py(problem);
        }
        return Err(preset_error(cat!("데이터셋 knob 해소값 ", joined)).into());
    }
    let dataset_kind = dataset.field("dataset_kind").cloned().unwrap_or(V::null());
    if !is_text(tool, "guidellm") && !is_text(&dataset_kind, DATASET_SYNTHETIC) {
        return Err(preset_error(cat!(
            "--tool ",
            tool.display_text(),
            " 는 데이터셋 knob 을 받지 않는다(dataset_kind=",
            dataset_kind.repr(),
            ") — 실제 데이터셋 입력은 full-bench (--tool guidellm) 전용이다. 조용히 synthetic 으로 재지 않는다"
        )).into());
    }
    let runtime_check = if dry_run.is_truthy() {
        let mut map = V::object();
        map.set(
            "checked",
            V::string("skipped(dry-run · 측정 시점에 원본 실재·sha256 을 본다)"),
        );
        map
    } else {
        dataset_runtime(&dataset)?
    };
    let agent_chosen: HashSet<Vec<u32>> = records
        .iter()
        .filter(|record| matches!(record.entries.field("source"), Some(source) if is_text(source, "agent")))
        .map(|record| record.name.code_points().to_vec())
        .collect();
    let mut stray: Vec<V> = knob_reasons
        .entries("items")?
        .into_iter()
        .filter(|(name, _)| !agent_chosen.contains(name.code_points()))
        .map(|(name, _)| V::from_text(name))
        .collect::<Result<_, _>>()?;
    if !stray.is_empty() {
        V::sort(&mut stray)?;
        return Err(preset_error(cat!(
            "--knob-reason ",
            V::list(stray).repr(),
            " 의 knob 은 Agent 선택이 아니다(사람 핀·기본값 · 근거 코드가 붙지 않는다)"
        ))
        .into());
    }
    let mut record_map = V::object();
    for record in records {
        record_map.insert(record.name, record.entries)?;
    }
    let mut dataset_record = dataset;
    dataset_record.set("runtime_check", runtime_check);
    let mut block = V::object();
    block.set("bench", V::string(FULL_BENCH));
    block.set("measured_tool", tool.clone());
    block.set("preset_tool", required(preset_doc, "tool")?);
    block.set("preset", preset_name.clone());
    block.set("campaign", campaign_id_output);
    block.set(
        "campaign_pins_note",
        if campaign.note.is_empty() {
            V::null()
        } else {
            V::from_text(campaign.note)?
        },
    );
    block.set("pinned_by", pinned_by.clone());
    block.set("approved_by", approved_by.clone());
    block.set("serving_cap", serving.clone());
    block.set("knobs", record_map);
    block.set("dataset", dataset_record);
    block.set(
        "resolution_order",
        V::string("cli_pin > campaign > agent > preset"),
    );
    Ok(Resolution { values, block })
}

/// `list(value)` for the sequences a document holds; any other type is not iterable.
fn list_items(value: &PyValue) -> Result<Vec<PyValue>, Failure> {
    match value.peel() {
        PyValue::List(items) | PyValue::Tuple(items) => Ok(items.clone()),
        PyValue::Str(text) => Ok(text
            .code_points()
            .iter()
            .map(|&point| PyValue::Str(PyStr::from_code_points(vec![point])))
            .collect()),
        PyValue::Dict(map) => Ok(dict_keys(map)),
        other => Err(type_error(&format!(
            "'{}' object is not iterable",
            other.type_name()
        ))),
    }
}

/// `sorted(dict.fromkeys(values))`: the distinct values (as a dict sees them), in order.
fn sorted_unique(values: Vec<PyValue>) -> Result<Vec<PyValue>, Failure> {
    let mut unique: Vec<PyValue> = Vec::new();
    for entry in values {
        check_hashable(&entry)?;
        if !unique.iter().any(|kept| same_or_eq(kept, &entry)) {
            unique.push(entry);
        }
    }
    let keys = unique.clone();
    sorted_by_key(unique, &keys)
}

/// `"%d" % value`: the integer text of a number (a `float` truncates, a `bool` is 0 or 1); anything else is the
/// `TypeError` Python raises.
fn percent_d(value: &PyValue) -> Result<PyStr, Failure> {
    match value.peel() {
        PyValue::Int(number) => Ok(PyStr::new(&number.to_string())),
        PyValue::Bool(flag) => Ok(PyStr::new(if *flag { "1" } else { "0" })),
        PyValue::Float(number) => {
            let integer = crate::pynumber::int_from_float(*number).map_err(Failure::from)?;
            Ok(PyStr::new(&integer.to_string()))
        }
        other => Err(type_error(&format!(
            "%d format: a real number is required, not {}",
            other.type_name()
        ))),
    }
}

/// The `KEY<US>VALUE` text of a resolved value for the shell lines (`,`-joined list, empty for `None`).
pub fn shell_text(value: &PyValue) -> PyStr {
    match value.peel() {
        PyValue::List(items) => {
            let mut text = PyStr::default();
            for (index, entry) in items.iter().enumerate() {
                if index > 0 {
                    text.push_str(",");
                }
                text.push_py(&entry.display_text());
            }
            text
        }
        PyValue::None => PyStr::default(),
        other => other.display_text(),
    }
}

/// The repeat kind the programs print (the warm re-run is the only implemented kind).
pub const REPEAT_KIND: &str = REPEAT_KIND_WARM;

/// Whether the integer text is zero (used by the self-test fixtures).
pub fn is_zero(number: &BigInt) -> bool {
    number.is_zero()
}
