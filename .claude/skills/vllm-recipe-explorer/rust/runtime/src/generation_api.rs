//! `recipe_generation_api`: the functions of `gen_recipe_set.py` and `feedback_log.py` as a JSON-lines service, wire-compatible
//! with `recipe_model_api`. `evaluate-jsonl` reads one request per line, `{id, operation: "module.function", args, kwargs,
//! context?}`, and writes exactly one record per request, in order: `{id, kind: "value", value, stdout, stderr, args_after,
//! kwargs_after}` or `{id, kind: "exception", type, message, ...}`. A tuple result is `{"__tuple__": [...]}`. `stdout` and
//! `stderr` are what the call wrote to those streams (the generator's warnings go to `stderr`); `args_after` and `kwargs_after`
//! are the supplied arguments after the call (no function here changes them).
//!
//! Requests are decoded with the object-preserving JSON decoder, so a literal `NaN` is the one object `json.loads` returns for it
//! (two `NaN` keys of one `dict(...)` are one key, as in Python). `result_format` is an optional member of the request itself
//! (outside `kwargs` and `context`, which carry the caller's data) and is supported by `feedback_log._normalize` only: with
//! `"dict-items"` a successful reply carries `result_format: "dict-items"` after `kind` and `value` as the dict's ordered array of
//! `[key descriptor, encoded value]` pairs, the descriptor being `{"kind": "str", "value": text}` for a string key and
//! `{"kind": "scalar", "repr": the Python key's repr}` for any other JSON scalar key (so `1`, `True`, `1.0`, `nan`, `None` keep their
//! type through the JSON object; the repr is data and is never parsed here). Without the member every reply has the shape above.
//!
//! The context is explicit per call and never global: `now_iso` (a text) is the clock the functions that read the time use
//! for that call (without it they read the process's local clock); `skill_root` (a text) is the skill root `append` takes its
//! default log path from when no path is given (without it, the root the running binary is deployed in, see
//! [`crate::anchor`]). Arguments are bound before any body runs, with CPython's order and messages.

use crate::anchor::process_skill_root;
use crate::api::{read_request, WireRequest};
use crate::error::{Error, ErrorKind};
use crate::feedback::{self, Clock, Estimate, ESTIMATED_FIELDS, NULLABLE_FIELDS};
use crate::operation_record::{bind, object, string, Members, ObjectFields};
use crate::pyexpr::Res;
use crate::recipe_set::{self, EnvSettings, Request};
use agent_runtime_support::json::call::{optional, required, Param, Signature};
use agent_runtime_support::json::wire::Record;
use agent_runtime_support::serde_json::Value;
use std::borrow::Cow;
use std::ops::Index;
use std::path::{Path, PathBuf};

/// What one call may know beyond its arguments: its clock, and the skill root for the default log path.
pub struct Context {
    pub clock: Clock,
    pub skill_root: PathBuf,
}

pub enum Output {
    Record(Record),
    Normalized(feedback::Normalized),
}

impl Output {
    fn wire(self) -> Record {
        match self {
            Self::Record(value) => value,
            Self::Normalized(value) => value.wire(),
        }
    }

    pub fn matches(&self, expected: &Record) -> bool {
        match self {
            Self::Record(value) => crate::observe::same_record(value, expected),
            Self::Normalized(value) => value.matches(expected),
        }
    }

    pub fn repr(&self) -> String {
        match self {
            Self::Record(value) => value.repr(),
            Self::Normalized(value) => value.repr(),
        }
    }
}

struct Bound<'a> {
    args: Vec<Cow<'a, Record>>,
    rest: Vec<(&'a str, &'a Record)>,
}

impl Index<usize> for Bound<'_> {
    type Output = Record;
    fn index(&self, index: usize) -> &Record {
        self.args[index].as_ref()
    }
}

type Body = fn(&Bound<'_>, &Context, &mut String) -> Res<Output>;

pub struct Function {
    pub module: &'static str,
    pub name: &'static str,
    pub params: &'static [Param],
    pub rest: bool,
    body: Body,
}

fn none() -> Value {
    Value::Null
}
fn single() -> Value {
    Value::from("single")
}
fn false_() -> Value {
    Value::Bool(false)
}
fn true_() -> Value {
    Value::Bool(true)
}
fn port_default() -> Value {
    Value::from(8000)
}

fn point_text(value: String) -> Record {
    crate::operation_record::string(&value)
}

fn texts(items: Vec<String>) -> Record {
    Record::Array(items.into_iter().map(point_text).collect())
}

pub const FUNCTIONS: &[Function] = &[
    Function {
        module: "gen_recipe_set",
        name: "_is_native_or_none",
        params: &[required("quant")],
        rest: false,
        body: |c, _, _| {
            recipe_set::is_native_or_none(&c[0])
                .map(Record::Bool)
                .map(Output::Record)
        },
    },
    Function {
        module: "gen_recipe_set",
        name: "_build_vram_breakdown_block",
        params: &[required("breakdown")],
        rest: false,
        body: |c, _, _| {
            recipe_set::build_vram_breakdown_block(&c[0])
                .map(texts)
                .map(Output::Record)
        },
    },
    Function {
        module: "gen_recipe_set",
        name: "_build_yaml",
        params: &[
            required("parsed"),
            required("recipe"),
            required("served_model_name"),
            optional("port", port_default),
        ],
        rest: false,
        body: |c, _, _| {
            recipe_set::build_yaml(&c[0], &c[1], &c[3])
                .map(point_text)
                .map(Output::Record)
        },
    },
    Function {
        module: "gen_recipe_set",
        name: "recipe_from_candidate",
        params: &[required("candidate")],
        rest: true,
        body: |c, _, _| {
            recipe_set::recipe_from_candidate(&c[0], &c.rest)
                .map(Record::Object)
                .map(Output::Record)
        },
    },
    Function {
        module: "gen_recipe_set",
        name: "serve_env_pairs",
        params: &[required("value")],
        rest: false,
        body: |c, _, _| {
            recipe_set::serve_env_pairs(&c[0]).map(|pairs| {
                Output::Record(Record::Array(
                    pairs
                        .into_iter()
                        .map(|(name, value)| {
                            object([(
                                "__tuple__",
                                Record::Array(vec![point_text(name), point_text(value)]),
                            )])
                        })
                        .collect(),
                ))
            })
        },
    },
    Function {
        module: "gen_recipe_set",
        name: "assert_serve_knob_parity",
        params: &[
            required("run_trial_source"),
            optional("raise_on_gap", true_),
        ],
        rest: false,
        body: |c, _, _| {
            recipe_set::assert_serve_knob_parity(&c[0], &c[1])
                .map(texts)
                .map(Output::Record)
        },
    },
    Function {
        module: "gen_recipe_set",
        name: "_build_sh",
        params: &[
            required("name"),
            required("served_model_name"),
            optional("recipe", none),
        ],
        rest: false,
        body: |c, _, _| {
            recipe_set::build_sh(&c[0], &c[2])
                .map(point_text)
                .map(Output::Record)
        },
    },
    Function {
        module: "gen_recipe_set",
        name: "_build_env",
        params: &[
            required("name"),
            required("served_model_name"),
            required("port"),
            optional("image", none),
            optional("topology", single),
            optional("vllm_version", none),
            optional("build_dockerfile", none),
            // plan_26111708 B L10: the source track's version identity (after the original's parameters).
            optional("vllm_ref", none),
        ],
        rest: false,
        body: |c, _, stderr| {
            let settings = EnvSettings {
                name: &c[0],
                served_model_name: &c[1],
                port: &c[2],
                image: &c[3],
                topology: &c[4],
                vllm_version: &c[5],
                build_dockerfile: &c[6],
                vllm_ref: &c[7],
            };
            recipe_set::build_env(&settings, stderr)
                .map(point_text)
                .map(Output::Record)
        },
    },
    Function {
        module: "gen_recipe_set",
        name: "generate",
        params: &[
            required("parsed"),
            required("recipe"),
            required("name"),
            required("repo_root"),
            required("port"),
            required("served_model_name"),
            optional("force", false_),
            optional("topology", single),
            optional("vllm_version", none),
            optional("build_dockerfile", none),
            optional("image", none),
            // plan_26111708 B L10: the source track's version identity (after the original's parameters).
            optional("vllm_ref", none),
        ],
        rest: false,
        body: |c, _, stderr| {
            let request = Request {
                parsed: &c[0],
                recipe: &c[1],
                name: &c[2],
                repo_root: &c[3],
                port: &c[4],
                served_model_name: &c[5],
                force: &c[6],
                topology: &c[7],
                vllm_version: &c[8],
                build_dockerfile: &c[9],
                image: &c[10],
                vllm_ref: &c[11],
            };
            recipe_set::generate(&request, stderr)
                .map(|paths| {
                    Record::Array(
                        paths
                            .iter()
                            .map(|path| crate::operation_record::path_value(path))
                            .collect(),
                    )
                })
                .map(Output::Record)
        },
    },
    Function {
        module: "gen_recipe_set",
        name: "_load_json",
        params: &[required("path")],
        rest: false,
        body: |c, _, _| recipe_set::load_json(&c[0]).map(Output::Record),
    },
    Function {
        module: "feedback_log",
        name: "build_record",
        params: &[
            required("model_id"),
            required("quantization"),
            required("max_model_len"),
            required("gpu_memory_utilization"),
            required("vram_budget_gb"),
            required("estimated_vram_gb"),
            required("tensor_parallel_size"),
            required("safety_margin_threshold"),
            optional("selection_timestamp", none),
        ],
        rest: false,
        body: |c, context, _| {
            let estimate = Estimate {
                model_id: &c[0],
                quantization: &c[1],
                max_model_len: &c[2],
                gpu_memory_utilization: &c[3],
                vram_budget_gb: &c[4],
                estimated_vram_gb: &c[5],
                tensor_parallel_size: &c[6],
                safety_margin_threshold: &c[7],
                selection_timestamp: &c[8],
            };
            Ok(Output::Record(Record::Object(feedback::build_record(
                &estimate,
                &context.clock,
            ))))
        },
    },
    Function {
        module: "feedback_log",
        name: "_normalize",
        params: &[required("record")],
        rest: false,
        body: |c, context, _| feedback::normalize(&c[0], &context.clock).map(Output::Normalized),
    },
    Function {
        module: "feedback_log",
        name: "append",
        params: &[required("record"), optional("path", none)],
        rest: false,
        body: |c, context, _| {
            // The default path is the module's `DEFAULT_LOG_PATH`: it applies only when no path was given at all.
            let default = crate::operation_record::path_value(&crate::model_files::join(
                &context.skill_root,
                String::from("feedback/recipe_feedback.jsonl"),
            ));
            let path = if matches!(c.args[1], Cow::Borrowed(_)) {
                &c[1]
            } else {
                &default
            };
            feedback::append(&c[0], path, &context.clock).map(Output::Record)
        },
    },
];

/// The modules this package provides.
pub const MODULES: [&str; 2] = ["gen_recipe_set", "feedback_log"];

/// Resolves `module.function`; the failure is the `AttributeError`/`ModuleNotFoundError` of the lookup.
pub fn resolve(operation: &str) -> Result<&'static Function, Error> {
    let (module, name) = operation.split_once('.').unwrap_or((operation, ""));
    if !MODULES.contains(&module) {
        return Err(Error::new(
            ErrorKind::ModuleNotFound,
            format!("No module named '{module}'"),
        ));
    }
    FUNCTIONS
        .iter()
        .find(|function| function.module == module && function.name == name)
        .ok_or_else(|| {
            Error::new(
                ErrorKind::Attribute,
                format!("module '{module}' has no attribute '{name}'"),
            )
        })
}

impl Function {
    /// Binds and runs; the arguments are left as the body left them (no body changes them). What the call wrote to standard
    /// error is appended to `stderr`, also when the call then fails.
    pub fn call(
        &self,
        args: &[Record],
        kwargs: &Members,
        context: &Context,
        stderr: &mut String,
    ) -> Res<Output> {
        let signature = Signature {
            name: self.name,
            params: self.params,
            rest: self.rest,
        };
        let args = bind(&signature, args, kwargs)?;
        let rest = if self.rest {
            kwargs
                .iter()
                .filter(|(key, _)| {
                    !self
                        .params
                        .iter()
                        .any(|param| key.as_str() == Some(param.name))
                })
                .map(|(key, value)| crate::model_dyn::json_text_ref(key).map(|key| (key, value)))
                .collect::<Res<_>>()?
        } else {
            Vec::new()
        };
        (self.body)(&Bound { args, rest }, context, stderr)
    }
}

/// The module constants of both scripts as one flat object (tuples and sets as arrays, in declaration order).
pub fn constants(skill_root: &Path) -> Record {
    let names = |items: &[&str]| Record::Array(items.iter().map(|item| string(item)).collect());
    let mut all = Members::new();
    all.set("SERVE_KNOB_KEYS", names(&recipe_set::SERVE_KNOB_KEYS));
    let mut native = vec![Record::Null];
    native.extend(
        recipe_set::NATIVE_QUANT_TEXTS
            .iter()
            .map(|item| string(item)),
    );
    all.set("_NATIVE_QUANT_VALUES", Record::Array(native));
    all.set("_PARITY_EXEMPT", names(&recipe_set::PARITY_EXEMPT));
    let mut probe = Members::new();
    for name in recipe_set::PROBE_NAMES {
        probe.set(name, recipe_set::probe_value(name));
    }
    all.set("_PROBE", Record::Object(probe));
    all.set("ESTIMATED_FIELDS", names(&ESTIMATED_FIELDS));
    all.set("NULLABLE_FIELDS", names(&NULLABLE_FIELDS));
    all.set(
        "DEFAULT_LOG_PATH",
        crate::operation_record::path_value(&crate::model_files::join(
            skill_root,
            String::from("feedback/recipe_feedback.jsonl"),
        )),
    );
    Record::Object(all)
}

/// The record of one request; `items` asks for the `dict-items` form of a successful dict result.
fn record(
    id: Record,
    outcome: Result<Output, Error>,
    stderr: String,
    args_after: Record,
    kwargs_after: Record,
    items: bool,
) -> Record {
    let mut row = Members::new();
    row.set("id", id);
    match outcome {
        Ok(value) => {
            row.set("kind", string("value"));
            match value {
                Output::Normalized(value) if items => {
                    row.set("result_format", string("dict-items"));
                    row.set("value", value.items());
                }
                value => row.set("value", value.wire()),
            }
        }
        Err(failure) => {
            row.set("kind", string("exception"));
            row.set("type", string(failure.class()));
            row.set("message", Record::String(failure.wire_message()));
        }
    }
    row.set("stdout", string(""));
    row.set("stderr", point_text(stderr));
    row.set("args_after", args_after);
    row.set("kwargs_after", kwargs_after);
    Record::Object(row)
}

fn request_record(id: Record, message: &str) -> Record {
    record(
        id,
        Err(Error::new(ErrorKind::Request, message)),
        String::new(),
        Record::Array(Vec::new()),
        Record::Object(Members::new()),
        false,
    )
}

/// The skill root a request without `context.skill_root` uses: the running binary's own deployment root.
pub fn deployed_root() -> PathBuf {
    process_skill_root().unwrap_or_default()
}

/// Answers one request line; `default_root` is the root a request without its own `context.skill_root` gets.
pub fn answer(line: &[u8], default_root: &Path) -> Record {
    let document = match read_request(line) {
        Ok(document) => document,
        Err(error) => return request_record(Record::Null, &error),
    };
    let request = match WireRequest::parse(&document, None) {
        Ok(request) => request,
        Err((id, message)) => {
            return request_record(id.map_or(Record::Null, Record::decode), &message)
        }
    };
    let id = Record::decode(request.id);
    let args = request.args.iter().map(Record::decode).collect::<Vec<_>>();
    let kwargs = request
        .kwargs
        .iter()
        .map(|(key, value)| (key.clone().into_owned(), Record::decode(value)))
        .collect();
    let members = request.members;
    use agent_runtime_support::json::wire::Kind;
    let mut context = Context {
        clock: Clock::Local,
        skill_root: default_root.to_owned(),
    };
    match members.get("context").map(|value| value.kind()) {
        None | Some(Kind::Null) => {}
        Some(Kind::Object(given)) => {
            match given.get("now_iso").map(|value| value.kind()) {
                None | Some(Kind::Null) => {}
                Some(Kind::String(text)) => {
                    context.clock = Clock::Fixed(((text).clone().into_owned()).to_string())
                }
                Some(_) => return request_record(id, "context.now_iso must be a string"),
            }
            match given.get("skill_root").map(|value| value.kind()) {
                None | Some(Kind::Null) => {}
                Some(Kind::String(text)) => {
                    match crate::operation_record::os_operand(&Record::String(
                        text.clone().into_owned(),
                    )) {
                        Ok(Some(path)) => context.skill_root = PathBuf::from(path),
                        Err(error) => return request_record(id, &error.message()),
                        Ok(None) => unreachable!("a string operand"),
                    }
                }
                Some(_) => return request_record(id, "context.skill_root must be a string"),
            }
        }
        Some(_) => return request_record(id, "context must be an object"),
    }
    // `result_format` is a member of the request itself (never of `kwargs` or `context`, which carry the caller's data).
    let items = match members.get("result_format").map(|value| value.kind()) {
        None => false,
        Some(Kind::String(format)) if format.as_str() == Some("dict-items") => {
            if request.operation != "feedback_log._normalize" {
                return request_record(
                    id,
                    "result_format \"dict-items\" is supported only by feedback_log._normalize",
                );
            }
            true
        }
        Some(_) => return request_record(id, "result_format must be the string \"dict-items\""),
    };
    let mut stderr = String::new();
    let outcome = resolve(request.operation)
        .and_then(|function| function.call(&args, &kwargs, &context, &mut stderr));
    record(
        id,
        outcome,
        stderr,
        Record::Array(args),
        Record::Object(kwargs),
        items,
    )
}
