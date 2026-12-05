//! The eleven functions as a JSON-lines service, wire-compatible with the other owners' services (`ABI.md` of the R33 round).
//!
//! * `constants`: `{"resolve_build_track": {"SOURCE_BUILD_MIN": <DTO>, "_MANIFEST_SM_KEYS": <DTO>}}`.
//! * `evaluate-jsonl`: one request per line `{id, operation, args, kwargs, globals?}` with `operation` `resolve_build_track.<function>`; one record
//!   per request: `{id, kind: "value", value, stdout, stderr, args_after, kwargs_after}` or `{id, kind: "exception", type, message,
//!   exception_chain, stdout, stderr, args_after, kwargs_after}`. The value is a typed DTO. `globals` is a member of its own: `argv`, and the
//!   two source constants only when they equal the source's.

use agent_runtime_support::json::call::{required, Param, Signature};
use agent_runtime_support::json::wire::Record;
use agent_runtime_support::repr_text::exact::repr_code_points;
use recipe_runtime::error::{Error as OperationError, ErrorKind};
use recipe_runtime::operation_record::{object, string};

use crate::business::{
    manifest_sm_keys, map_torch_cuda_arch, norm_release, propose_track, require, resolve,
    sm_from_manifest, source_build_min, strip_inline_comment,
};
use crate::dto::encode_record;
use crate::dto_decode::bind_required;
use crate::host::{Host, Sink, YamlProfile};
use crate::main_cmd::{main, self_test, PROGRAM};
use crate::manifest::{load_manifest, load_yaml_flat, World};
use crate::tagged::{Argument, ArgumentMap};
use crate::thrown::{from_failure, Done, Thrown};

use recipe_runtime::escalation::Raised;
use recipe_runtime::observe::same_record;

pub const MODULE: &str = "resolve_build_track";

const V: &[Param] = &[required("v")];
const TORCH_PIN: &[Param] = &[required("torch_pin")];
const SM: &[Param] = &[required("sm")];
const PATH: &[Param] = &[required("path")];
const VAL: &[Param] = &[required("val")];
const MANIFEST: &[Param] = &[required("manifest")];
const RESOLVE: &[Param] = &[required("torch_pin"), required("sm_arch")];
const REQUIRE: &[Param] = &[required("condition"), required("message")];
const NOTHING: &[Param] = &[];

/// The eleven functions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Function {
    NormRelease,
    ProposeTrack,
    MapTorchCudaArch,
    LoadManifest,
    LoadYamlFlat,
    StripInlineComment,
    SmFromManifest,
    Resolve,
    Require,
    SelfTest,
    Main,
}

impl Function {
    pub fn named(name: &str) -> Option<Function> {
        Some(match name {
            "norm_release" => Function::NormRelease,
            "propose_track" => Function::ProposeTrack,
            "map_torch_cuda_arch" => Function::MapTorchCudaArch,
            "load_manifest" => Function::LoadManifest,
            "_load_yaml_flat" => Function::LoadYamlFlat,
            "_strip_inline_comment" => Function::StripInlineComment,
            "sm_from_manifest" => Function::SmFromManifest,
            "resolve" => Function::Resolve,
            "_require" => Function::Require,
            "_self_test" => Function::SelfTest,
            "main" => Function::Main,
            _ => return None,
        })
    }

    fn signature(self) -> Signature {
        let (name, params) = match self {
            Function::NormRelease => ("norm_release", V),
            Function::ProposeTrack => ("propose_track", TORCH_PIN),
            Function::MapTorchCudaArch => ("map_torch_cuda_arch", SM),
            Function::LoadManifest => ("load_manifest", PATH),
            Function::LoadYamlFlat => ("_load_yaml_flat", PATH),
            Function::StripInlineComment => ("_strip_inline_comment", VAL),
            Function::SmFromManifest => ("sm_from_manifest", MANIFEST),
            Function::Resolve => ("resolve", RESOLVE),
            Function::Require => ("_require", REQUIRE),
            Function::SelfTest => ("_self_test", NOTHING),
            Function::Main => ("main", NOTHING),
        };
        Signature {
            name,
            params,
            rest: false,
        }
    }
}

/// The constants, keyed by owner.
pub fn constants() -> Result<Record, String> {
    Ok(object([(
        MODULE,
        object([
            ("SOURCE_BUILD_MIN", encode_record(&source_build_min())?),
            ("_MANIFEST_SM_KEYS", encode_record(&manifest_sm_keys())?),
        ]),
    )]))
}

/// The module values a call can read: `sys.argv`.
#[derive(Clone)]
pub struct Globals {
    pub argv: Vec<std::ffi::OsString>,
}

impl Globals {
    pub fn defaults() -> Globals {
        Globals {
            argv: vec![PROGRAM.into()],
        }
    }

    /// Takes the members a request's `globals` names; anything else is refused with the reason. The two source constants are accepted
    /// only when they are the source's own (any other value would need the dynamic semantics of arbitrary Python objects).
    pub fn replace_from(&mut self, given: &Record) -> Result<(), String> {
        let Record::Object(members) = given else {
            return Err("globals must be an object".to_string());
        };
        for (key, _) in members.iter() {
            if key.as_str() != Some("argv")
                && key.as_str() != Some("SOURCE_BUILD_MIN")
                && key.as_str() != Some("_MANIFEST_SM_KEYS")
            {
                return Err(format!(
                    "globals holds argv and the two source constants only: {}",
                    repr_code_points(key.code_points(), 0)
                ));
            }
        }
        for (name, canonical) in [
            ("SOURCE_BUILD_MIN", source_build_min()),
            ("_MANIFEST_SM_KEYS", manifest_sm_keys()),
        ] {
            if let Some(value) = given.get(name) {
                let want = encode_record(&canonical)?;
                if !same_record(&want, value) {
                    return Err(format!(
                        "{name} is the source's constant (a DTO): no other value is modelled"
                    ));
                }
            }
        }
        if let Some(argv) = given.get("argv") {
            let Record::Array(items) = argv else {
                return Err("argv must be an array of strings".to_string());
            };
            let mut strings = Vec::new();
            for item in items {
                let Record::String(text) = item else {
                    return Err("argv must be an array of strings".to_string());
                };
                strings.push(crate::gate_cli::record_arg(text)?);
            }
            self.argv = strings;
        }
        Ok(())
    }
}

/// Resolves `resolve_build_track.function`.
pub fn resolve_operation(operation: &str) -> Result<Function, Raised> {
    let (module, name) = operation.split_once('.').unwrap_or((operation, ""));
    if module != MODULE {
        return Err(Raised::plain(
            "ModuleNotFoundError",
            &format!("No module named '{module}'"),
        ));
    }
    Function::named(name).ok_or_else(|| {
        Raised::plain(
            "AttributeError",
            &format!("module '{module}' has no attribute '{name}'"),
        )
    })
}

/// What an API call printed (and, in a check, the ordered record of its file steps).
pub struct Capture {
    pub stdout: Vec<u8>,
    pub stderr: String,
    pub tracing: bool,
    pub trace: Vec<Record>,
    profile: YamlProfile,
}

impl Capture {
    pub fn new(profile: YamlProfile, tracing: bool) -> Capture {
        Capture {
            stdout: Vec::new(),
            stderr: String::new(),
            tracing,
            trace: Vec::new(),
            profile,
        }
    }
}

pub(crate) fn event(name: &str, fields: Vec<(&str, Record)>) -> Record {
    let mut row = Record::Object(Vec::new());
    row.set("event", string(name));
    for (key, value) in fields {
        row.set(key, value);
    }
    row
}

impl Sink for Capture {
    fn out_bytes(&mut self, bytes: &[u8]) -> Done<()> {
        self.stdout.extend_from_slice(bytes);
        Ok(())
    }

    fn err(&mut self, text: &str) -> Done<()> {
        self.stderr.push_str(text);
        Ok(())
    }

    fn parser_help(&mut self, help: &str) {
        self.stdout.extend_from_slice(help.as_bytes());
    }

    fn parser_error(&mut self, usage: &str, message: &str) {
        self.stderr.push_str(usage);
        self.stderr.push_str(message);
    }

    fn tracing(&self) -> bool {
        self.tracing
    }

    fn trace(&mut self, name: &str, fields: Vec<(&str, Record)>) {
        self.trace.push(event(name, fields));
    }
}

impl Host for Capture {
    fn import_yaml(&mut self) -> Done<()> {
        self.profile.import_yaml()
    }
}

/// Binds the arguments as Python does and runs the function; the value is the Python value (the DTO is made by the caller).
pub fn call(
    function: Function,
    world: &mut World<'_>,
    args: &[Argument],
    kwargs: &ArgumentMap,
) -> Done<Argument> {
    let signature = function.signature();
    let one = || {
        bind_required(&signature, args, kwargs)
            .map(|[(value, _)]| value)
            .map_err(from_failure)
    };
    let two = || {
        bind_required(&signature, args, kwargs)
            .map(|[(left, _), (right, _)]| (left, right))
            .map_err(from_failure)
    };
    let unit = || {
        bind_required(&signature, args, kwargs)
            .map(|[]| ())
            .map_err(from_failure)
    };
    match function {
        Function::NormRelease => norm_release(one()?),
        Function::ProposeTrack => propose_track(one()?),
        Function::MapTorchCudaArch => map_torch_cuda_arch(one()?),
        Function::LoadManifest => load_manifest(world, one()?),
        Function::LoadYamlFlat => load_yaml_flat(world, one()?),
        Function::StripInlineComment => strip_inline_comment(one()?),
        Function::SmFromManifest => sm_from_manifest(one()?),
        Function::Resolve => {
            let (pin, arch) = two()?;
            resolve(pin, arch)
        }
        Function::Require => {
            let (condition, message) = two()?;
            require(condition, message)
        }
        Function::SelfTest => {
            unit()?;
            self_test(world)
        }
        Function::Main => {
            unit()?;
            main(world)
        }
    }
}

/// The answer of a call: the outcome with the streams and the arguments after it.
pub fn record(
    id: Record,
    outcome: Done<Argument>,
    stdout: &[u8],
    stderr: &str,
    args: Vec<Argument>,
    kwargs: ArgumentMap,
) -> Record {
    let mut row = Record::Object(Vec::new());
    row.set("id", id);
    let shown = outcome.and_then(|value| {
        encode_record(&value).map_err(|refusal| Thrown::builtin("TypeError", &refusal))
    });
    match shown {
        Ok(value) => {
            row.set("kind", string("value"));
            row.set("value", value);
        }
        Err(thrown) => {
            row.set("kind", string("exception"));
            row.set("type", string(thrown.raised.class()));
            row.set("message", Record::String(thrown.raised.message.clone()));
            row.set("exception_chain", thrown.chain_record());
        }
    }
    row.set(
        "stdout",
        Record::String(agent_runtime_support::json::wire::Text::from_os_bytes(stdout).into_owned()),
    );
    row.set("stderr", string(stderr));
    row.set(
        "args_after",
        encode_record(&Argument::List(args)).unwrap_or(Record::Null),
    );
    row.set(
        "kwargs_after",
        encode_record(&Argument::Dict(kwargs)).unwrap_or(Record::Null),
    );
    row
}

fn request_record(id: Record, message: &str) -> Record {
    record(
        id,
        Err(Thrown::plain(Raised::from(OperationError::new(
            ErrorKind::Request,
            message,
        )))),
        &[],
        "",
        Vec::new(),
        ArgumentMap::new(),
    )
}

/// What a service run is configured with: the terminal width and the YAML installation.
pub struct Defaults {
    pub columns: Option<String>,
    pub profile: YamlProfile,
}

/// Answers one request line on `host` (the files are read and every real write goes through `host`). The streams of the record are empty:
/// what the call wrote is whatever `host` did with it.
pub fn answer_on(line: &[u8], defaults: &Defaults, host: &mut dyn Host) -> Record {
    let request = match recipe_runtime::operation_record::request(line) {
        Ok(request) => request,
        Err(row) => return row,
    };
    let mut globals = Globals::defaults();
    if let Some(given) = request.globals {
        if let Err(problem) = globals.replace_from(&given) {
            return request_record(request.id, &problem);
        }
    }
    let args: Vec<_> = request
        .args
        .into_iter()
        .map(crate::tagged::from_json_argument)
        .collect();
    let kwargs = crate::tagged::json_keywords(request.kwargs);
    let outcome = match resolve_operation(&request.operation) {
        Err(raised) => Err(Thrown::plain(raised)),
        Ok(function) => call(
            function,
            &mut World {
                host,
                argv: crate::gate_cli::Argv(&globals.argv),
                columns: defaults.columns.as_deref(),
            },
            &args,
            &kwargs,
        ),
    };
    record(request.id, outcome, &[], "", args, kwargs)
}

/// Answers one request line; what the call printed is in the record.
pub fn answer(line: &[u8], defaults: &Defaults) -> Record {
    let mut capture = Capture::new(defaults.profile, false);
    let mut row = answer_on(line, defaults, &mut capture);
    if row.get("stdout").is_some() {
        row.set(
            "stdout",
            Record::String(
                agent_runtime_support::json::wire::Text::from_os_bytes(&capture.stdout)
                    .into_owned(),
            ),
        );
        row.set("stderr", string(&capture.stderr));
    }
    row
}

/// One output line of a record.
pub fn render(row: &Argument) -> Result<String, OperationError> {
    row.dumps_ascii()
}

/// `evaluate-jsonl`: every non-blank line of `input` answered in order, one JSON line each.
pub fn evaluate_jsonl(input: &[u8], defaults: &Defaults) -> Result<Vec<u8>, OperationError> {
    recipe_runtime::operation_record::evaluate_jsonl(input, |line| answer(line, defaults))
}
