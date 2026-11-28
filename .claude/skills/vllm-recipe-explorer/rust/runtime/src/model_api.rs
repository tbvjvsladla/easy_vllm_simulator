//! `recipe_model_api`: the functions of `parse_model_config.py` and `crosscheck_model_card.py` as a JSON-lines service.
//!
//! `evaluate-jsonl` reads one request per line, `{id, operation: "module.function", args, kwargs, context?}`, and writes
//! exactly one record per request, in order: `{id, kind: "value", value, stdout, stderr, args_after, kwargs_after}` or
//! `{id, kind: "exception", type, message, stdout, stderr, args_after, kwargs_after}`. A tuple result is `{"__tuple__": [...]}`.
//! `args_after`/`kwargs_after` are the supplied arguments after the call: a warnings list a function wrote to is written to in
//! place, so its additions are there even when the call then failed. `context.hf_api_base` points that one call's HTTP lookups at
//! another base (never a global setting). Arguments are bound before any body runs, with CPython's order and messages.

use crate::model_card::{self, Origin, HF_API_BASE};
use crate::model_config::{self, DEFAULT_NAS_HOST_ROOT};
use crate::model_dyn::Warnings;
use crate::pyexpr::Res;
use agent_runtime_support::text::Failure;
use crate::api::{bind_failure, read_request, request_bytes, WireRequest};
use crate::operation_record::{integer, object, string, text, Members, ObjectFields};
use agent_runtime_support::json::call::{optional, required, Param, Signature, Source};
use agent_runtime_support::json::wire::{Kind, Record};
use agent_runtime_support::serde_json::Value;
use agent_runtime_support::text::CodePointString as PyStr;
use agent_runtime_support::pyvalue::{DictKey, PyDict, PyValue};
use num_bigint::BigInt;
use std::ops::Index;

fn none() -> Value {
    Value::Null
}

fn nas_host_root() -> Value {
    Value::from(DEFAULT_NAS_HOST_ROOT)
}

fn container_root() -> Value {
    Value::from("/app/models")
}

fn timeout() -> Value {
    Value::from(8.0)
}

fn tolerance() -> Value {
    Value::from(0.05)
}

const MAX_PARAMS: usize = 4;
const MAX_DEFAULTS: usize = 3;

/// The arguments of one call as the body sees them. Supplied arguments stay where the caller put them (so a body can write to
/// a list it was given); defaults are made for the call and owned here.
pub struct Call<'a> {
    args: &'a mut [Record],
    kwargs: &'a mut Members,
    sources: [Source; MAX_PARAMS],
    first_default: usize,
    defaults: [Option<Record>; MAX_DEFAULTS],
    /// The Hugging Face API base this call's lookups use.
    pub api_base: &'a str,
}

impl Index<usize> for Call<'_> {
    type Output = Record;

    fn index(&self, index: usize) -> &Record {
        match self.sources[index] {
            Source::Positional(at) => &self.args[at],
            Source::Keyword(at) => &self.kwargs[at].1,
            Source::Default => self.defaults[index - self.first_default]
                .as_ref()
                .expect("binding made every default"),
        }
    }
}

impl Call<'_> {
    /// Parameter `index` for change in place (a warnings list).
    fn slot_mut(&mut self, index: usize) -> &mut Record {
        match self.sources[index] {
            Source::Positional(at) => &mut self.args[at],
            Source::Keyword(at) => &mut self.kwargs[at].1,
            Source::Default => self.defaults[index - self.first_default]
                .as_mut()
                .expect("binding made every default"),
        }
    }

    fn origin(&self) -> Origin<'_> {
        Origin {
            api_base: self.api_base,
        }
    }
}

type Body = fn(&mut Call<'_>) -> Res<Record>;

/// A function of one of the two modules.
pub struct ModelFunction {
    pub module: &'static str,
    pub name: &'static str,
    pub params: &'static [Param],
    pub body: Body,
}

fn dict(value: Res<Members>) -> Res<Record> {
    value.map(Record::Object)
}

fn point_text(value: PyStr) -> Record {
    Record::String(text(&value))
}

fn texts(items: Vec<agent_runtime_support::text::CodePointString>) -> Record {
    Record::Array(items.into_iter().map(point_text).collect())
}

fn optional_big(value: Option<BigInt>) -> Record {
    value.map_or(Record::Null, integer)
}

/// `fetch_hf_safetensors_total` as a closure over this call's origin and the default timeout.
fn lookup(base: &str) -> impl Fn(&Record) -> Res<Record> + '_ {
    move |repo_id| {
        model_card::fetch_hf_safetensors_total(
            repo_id,
            &Record::Float(8.0),
            &Origin { api_base: base },
        )
    }
}

pub const FUNCTIONS: &[ModelFunction] = &[
    ModelFunction {
        module: "parse_model_config",
        name: "resolve_kv_layers",
        params: &[
            required("layer_types"),
            required("num_hidden_layers"),
            optional("full_attention_interval", none),
        ],
        body: |c| {
            model_config::resolve_kv_layers(&c[0], &c[1], &c[2])
                .map(model_config::KvLayers::into_record)
        },
    },
    ModelFunction {
        module: "parse_model_config",
        name: "_resolve_host_path",
        params: &[
            required("model_path"),
            required("nas_host_root"),
            optional("nas_container_root", container_root),
        ],
        body: |c| model_config::resolve_host_path(&c[0], &c[1], &c[2]).map(point_text),
    },
    ModelFunction {
        module: "parse_model_config",
        name: "_model_id_from_path",
        params: &[required("model_path")],
        body: |c| model_config::model_id_from_path(&c[0]).map(point_text),
    },
    ModelFunction {
        module: "parse_model_config",
        name: "_read_safetensors_header",
        params: &[required("st_path")],
        body: |c| {
            model_config::read_safetensors_header(&c[0])
                .map(|header| header.unwrap_or(Record::Null))
        },
    },
    ModelFunction {
        module: "parse_model_config",
        name: "_measure_disk_dtype",
        params: &[required("st_path")],
        body: |c| {
            model_config::measure_disk_dtype(&c[0]).map(|(dtype, bpw)| {
                object([("__tuple__", Record::Array(vec![
                    dtype.unwrap_or(Record::Null),
                    bpw.map_or(Record::Null, Record::Float),
                ]))])
            })
        },
    },
    ModelFunction {
        module: "parse_model_config",
        name: "_native_weight_bytes",
        params: &[required("host_path"), required("warnings")],
        body: |c| {
            let host = c[0].clone();
            let mut sink = Warnings::from_record(c.slot_mut(1));
            model_config::native_weight_bytes(&host, &mut sink).map(optional_big)
        },
    },
    ModelFunction {
        module: "parse_model_config",
        name: "offloadable_weight_bytes",
        params: &[
            required("host_path"),
            required("mechanism"),
            required("warnings"),
        ],
        body: |c| {
            let (host, mechanism) = (c[0].clone(), c[1].clone());
            let mut sink = Warnings::from_record(c.slot_mut(2));
            model_config::offloadable_weight_bytes(&host, &mechanism, &mut sink).map(optional_big)
        },
    },
    ModelFunction {
        module: "parse_model_config",
        name: "_largest_safetensors",
        params: &[required("host_path")],
        body: |c| {
            model_config::largest_safetensors(&c[0])
                .map(|path| path.map_or(Record::Null, point_text))
        },
    },
    ModelFunction {
        module: "parse_model_config",
        name: "_count_params_from_headers",
        params: &[required("host_path")],
        body: |c| model_config::count_params_from_headers(&c[0]).map(optional_big),
    },
    ModelFunction {
        module: "parse_model_config",
        name: "count_mxfp4_params",
        params: &[required("host_path")],
        body: |c| dict(model_config::count_mxfp4_params(&c[0])),
    },
    ModelFunction {
        module: "parse_model_config",
        name: "parse",
        params: &[
            required("model_path"),
            optional("nas_host_root", nas_host_root),
            optional("nas_container_root", container_root),
        ],
        body: |c| dict(model_config::parse(&c[0], &c[1], &c[2])),
    },
    ModelFunction {
        module: "crosscheck_model_card",
        name: "_read_st_header",
        params: &[required("path")],
        body: |c| model_card::read_st_header(&c[0]),
    },
    ModelFunction {
        module: "crosscheck_model_card",
        name: "_canonical_shards",
        params: &[required("model_dir")],
        body: |c| model_card::canonical_shards(&c[0]).map(texts),
    },
    ModelFunction {
        module: "crosscheck_model_card",
        name: "scan_dtypes",
        params: &[required("model_dir"), optional("mxfp4", none)],
        body: |c| dict(model_card::scan_dtypes(&c[0], &c[1])),
    },
    ModelFunction {
        module: "crosscheck_model_card",
        name: "config_precision",
        params: &[required("cfg")],
        body: |c| model_card::config_precision(&c[0]).map(point_text),
    },
    ModelFunction {
        module: "crosscheck_model_card",
        name: "card_precision",
        params: &[required("card"), required("model_name")],
        body: |c| dict(model_card::card_precision(&c[0], &c[1])),
    },
    ModelFunction {
        module: "crosscheck_model_card",
        name: "read_inference_deps",
        params: &[required("model_dir")],
        body: |c| model_card::read_inference_deps(&c[0]).map(Record::Array),
    },
    ModelFunction {
        module: "crosscheck_model_card",
        name: "fetch_hf_safetensors_total",
        params: &[required("repo_id"), optional("timeout", timeout)],
        body: |c| {
            let origin = c.origin();
            model_card::fetch_hf_safetensors_total(&c[0], &c[1], &origin)
        },
    },
    ModelFunction {
        module: "crosscheck_model_card",
        name: "crosscheck_external_vram",
        params: &[
            required("local_num_params"),
            required("local_native_weight_bytes"),
            required("repo_id"),
            optional("tolerance", tolerance),
        ],
        body: |c| {
            let fetch = lookup(c.api_base);
            dict(model_card::crosscheck_external_vram(
                &c[0], &c[2], &c[3], &fetch,
            ))
        },
    },
    ModelFunction {
        module: "crosscheck_model_card",
        name: "crosscheck",
        params: &[
            required("model_dir"),
            optional("hf_repo_id", none),
            optional("local_num_params", none),
            optional("local_parse_error", none),
        ],
        body: |c| {
            let fetch = lookup(c.api_base);
            dict(model_card::crosscheck(&c[0], &c[1], &c[2], &c[3], &fetch))
        },
    },
    ModelFunction {
        module: "crosscheck_model_card",
        name: "_human",
        params: &[required("r")],
        body: |c| model_card::human(&c[0]).map(point_text),
    },
];

/// Every function fits the inline storage, and its defaulted parameters are the last ones.
const _: () = {
    let mut index = 0;
    while index < FUNCTIONS.len() {
        let params = FUNCTIONS[index].params;
        assert!(params.len() <= MAX_PARAMS);
        let mut position = 0;
        let mut defaulted = 0;
        while position < params.len() {
            if params[position].default.is_some() {
                defaulted += 1;
            } else {
                assert!(defaulted == 0);
            }
            position += 1;
        }
        assert!(defaulted <= MAX_DEFAULTS);
        index += 1;
    }
};

/// The modules this package provides.
pub const MODULES: [&str; 2] = ["parse_model_config", "crosscheck_model_card"];

/// Resolves `module.function`; the failure is the `AttributeError`/`ModuleNotFoundError` of the lookup.
pub fn resolve(operation: &str) -> Result<&'static ModelFunction, Failure> {
    let (module, name) = operation.split_once('.').unwrap_or((operation, ""));
    if !MODULES.contains(&module) {
        return Err(Failure::new(
            "ModuleNotFoundError",
            &format!("No module named '{module}'"),
        ));
    }
    FUNCTIONS
        .iter()
        .find(|function| function.module == module && function.name == name)
        .ok_or_else(|| {
            Failure::new(
                "AttributeError",
                &format!("module '{module}' has no attribute '{name}'"),
            )
        })
}

impl ModelFunction {
    /// Binds positional and keyword arguments as a Python call does; the failures are CPython 3.12's `TypeError`s.
    fn bind<'a>(
        &'static self,
        args: &'a mut [Record],
        kwargs: &'a mut Members,
        api_base: &'a str,
    ) -> Result<Call<'a>, Failure> {
        let signature = Signature { name: self.name, params: self.params, rest: false };
        let sources = signature.sources(args.len(), kwargs.iter().map(|(key, _)| key)).map_err(bind_failure)?;
        let first_default = self.params.partition_point(|p| p.default.is_none());
        let mut defaults: [Option<Record>; MAX_DEFAULTS] = [const { None }; MAX_DEFAULTS];
        let mut bound = [Source::Default; MAX_PARAMS];
        for (index, source) in sources.into_iter().enumerate() {
            bound[index] = source;
            if source == Source::Default {
                defaults[index - first_default] = self.params[index].default.map(|make| Record::from(make()));
            }
        }
        Ok(Call {
            args,
            kwargs,
            sources: bound,
            first_default,
            defaults,
            api_base,
        })
    }

    /// Binds and runs; the arguments are left as the body left them.
    pub fn call(
        &'static self,
        args: &mut [Record],
        kwargs: &mut Members,
        api_base: &str,
    ) -> Result<Record, Failure> {
        let mut call = self.bind(args, kwargs, api_base)?;
        (self.body)(&mut call)
    }
}

/// The module constants of both scripts as one object.
pub fn constants() -> Record {
    let mut all = Members::new();
    all.set("DEFAULT_NAS_HOST_ROOT", string(DEFAULT_NAS_HOST_ROOT));
    all.set(
        "_SAFETENSORS_MAX_HEADER",
        integer(BigInt::from(model_config::SAFETENSORS_MAX_HEADER)),
    );
    let table = |rows: &[(&str, f64)]| {
        let mut dict = Members::new();
        for (name, value) in rows {
            dict.set(name, Record::Float(*value));
        }
        Record::Object(dict)
    };
    all.set(
        "_SAFETENSORS_DTYPE_BPW",
        table(&model_config::SAFETENSORS_DTYPE_BPW),
    );
    let mut elem = Members::new();
    for (name, bytes) in model_config::SAFETENSORS_DTYPE_ELEM_BYTES {
        elem.set(name, integer(BigInt::from(bytes)));
    }
    all.set("_SAFETENSORS_DTYPE_ELEM_BYTES", Record::Object(elem));
    all.set(
        "_KV_FREE_LAYER_TYPES",
        Record::Array(
            model_config::KV_FREE_LAYER_TYPES
                .iter()
                .map(|name| string(name))
                .collect(),
        ),
    );
    all.set(
        "_KV_FULL_LAYER_TYPE",
        string(model_config::KV_FULL_LAYER_TYPE),
    );
    let mut patterns = Members::new();
    for (name, pattern) in model_config::MMAP_OFFLOADABLE_PATTERNS {
        patterns.set(name, string(pattern));
    }
    all.set("MMAP_OFFLOADABLE_PATTERNS", Record::Object(patterns));
    all.set("HF_API_BASE", string(HF_API_BASE));
    let mut deps = Members::new();
    for (name, why) in model_card::KNOWN_SPECIAL_DEPS {
        deps.set(name, string(why));
    }
    all.set("KNOWN_SPECIAL_DEPS", Record::Object(deps));
    let set_of =
        |names: &[&str]| Record::Array(names.iter().map(|name| string(name)).collect());
    all.set("_FP8", set_of(&model_card::FP8_DTYPES));
    all.set("_SCALE", set_of(&model_card::SCALE_DTYPES));
    all.set("_HIGH", set_of(&model_card::HIGH_DTYPES));
    all.set("_INTPACK", set_of(&model_card::INTPACK_DTYPES));
    Record::Object(all)
}

/// Tuples become `{"__tuple__": [...]}`, recursively.
pub fn encode(value: &PyValue) -> PyValue {
    match value {
        PyValue::Tuple(items) => {
            let mut tagged = PyDict::new();
            tagged.set(
                "__tuple__",
                PyValue::List(items.iter().map(encode).collect()),
            );
            PyValue::Dict(tagged)
        }
        PyValue::List(items) => PyValue::List(items.iter().map(encode).collect()),
        PyValue::Dict(map) => {
            let mut copy = PyDict::new();
            for (other, key, item) in map.keyed_entries() {
                match other {
                    Some(other) => copy.insert_key(DictKey::Other(other.clone()), encode(item)),
                    None => copy.insert(key.clone(), encode(item)),
                }
            }
            PyValue::Dict(copy)
        }
        other => other.clone(),
    }
}

/// The record of one request.
fn record(
    id: Record,
    outcome: Result<Record, Failure>,
    args_after: Record,
    kwargs_after: Record,
) -> Record {
    let mut row = Members::new();
    row.set("id", id);
    match outcome {
        Ok(value) => {
            row.set("kind", string("value"));
            row.set("value", value);
        }
        Err(failure) => {
            row.set("kind", string("exception"));
            row.set("type", string(failure.class));
            row.set("message", point_text(failure.message));
        }
    }
    row.set("stdout", string(""));
    row.set("stderr", string(""));
    row.set("args_after", args_after);
    row.set("kwargs_after", kwargs_after);
    Record::Object(row)
}

fn request_error(message: &str) -> Failure {
    Failure::new("RequestError", message)
}

fn request_record(id: Record, message: &str) -> Record {
    record(
        id,
        Err(request_error(message)),
        Record::Array(Vec::new()),
        Record::Object(Members::new()),
    )
}

/// Answers one request line.
pub fn answer(line: &PyStr) -> Record {
    let bytes = match request_bytes(line) {
        Ok(bytes) => bytes,
        Err(error) => return request_record(Record::Null, &error),
    };
    let document = match read_request(&bytes) {
        Ok(document) => document,
        Err(error) => return request_record(Record::Null, &error),
    };
    let request = match WireRequest::parse(&document, None) {
        Ok(request) => request,
        Err((id, message)) => return request_record(id.map_or(Record::Null, Record::decode), &message),
    };
    let api_base = match request.members.get("context").map(|value| value.kind()) {
        None | Some(Kind::Null) => HF_API_BASE,
        Some(Kind::Object(context)) => match context.get("hf_api_base").map(|value| value.kind()) {
            Some(Kind::String(base)) => base.as_str().unwrap_or_default(),
            None => HF_API_BASE,
            Some(_) => return request_record(Record::decode(request.id), "context.hf_api_base must be a string"),
        },
        Some(_) => return request_record(Record::decode(request.id), "context must be an object"),
    };
    let mut args: Vec<_> = request.args.iter().map(Record::decode).collect();
    let mut kwargs = request.kwargs.iter()
        .map(|(key, value)| (key.clone().into_owned(), Record::decode(value)))
        .collect();
    let outcome = resolve(request.operation).and_then(|function| {
        function.call(&mut args, &mut kwargs, api_base)
    });
    record(Record::decode(request.id), outcome, Record::Array(args), Record::Object(kwargs))
}
