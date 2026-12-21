//! The five functions of `check_spec_layout.py` as a JSON-lines service, wire-compatible with the resolver's service except that the arguments
//! arrive as typed DTOs (`ABI.md` of the R34 round).
//!
//! * `constants`: `{"check_spec_layout": {"DSPARK_ONLY_MARKERS": <DTO>, "PLAIN_MTP_COMPONENTS": <DTO>, "SPEC_KEY_RE": {"pattern", "flags"}}}`.
//! * `evaluate-jsonl`: one request per line `{id, operation, args_dto?, kwargs_dto?, globals?}` with `operation` `check_spec_layout.<function>`;
//!   one record per request, the resolver's (`id`, `kind`, `value` | exception members, `stdout`, `stderr`, `args_after`, `kwargs_after`).

use crate::protocol_record::read_line;
use crate::tagged::{Argument, ArgumentMap};
use recipe_runtime::operation_record::{integer, object, string};

use crate::api::{record, Capture};
use crate::dto::wire_tag;
use crate::dto_decode::decode_optional_record_call;
use crate::host::{Sink, YamlProfile};
use crate::layout_files::{load_index_keys, read_method_from_config, read_num_nextn, LayoutWorld};
use crate::layout_main::{analyze, main, PROGRAM};
use crate::layout_rules::{
    DSPARK_ONLY_MARKERS, PLAIN_MTP_COMPONENTS, SPEC_KEY_FLAGS, SPEC_KEY_PATTERN,
};
use crate::thrown::{from_failure, Done, Thrown};

use agent_runtime_support::json::call::{required, Param, Signature};
use agent_runtime_support::json::wire::Record;
use agent_runtime_support::repr_text::exact::repr_code_points;
use recipe_runtime::error::{Error as OperationError, ErrorKind};
use recipe_runtime::escalation::Raised;
use recipe_runtime::observe::same_record;

pub const MODULE: &str = "check_spec_layout";

const CONFIG_YAML: &[Param] = &[required("config_yaml")];
const MODEL_DIR: &[Param] = &[required("model_dir")];
const KEYS: &[Param] = &[required("keys")];
const NOTHING: &[Param] = &[];

/// The five functions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Function {
    ReadMethodFromConfig,
    LoadIndexKeys,
    Analyze,
    ReadNumNextn,
    Main,
}

impl Function {
    pub fn named(name: &str) -> Option<Function> {
        Some(match name {
            "read_method_from_config" => Function::ReadMethodFromConfig,
            "load_index_keys" => Function::LoadIndexKeys,
            "analyze" => Function::Analyze,
            "read_num_nextn" => Function::ReadNumNextn,
            "main" => Function::Main,
            _ => return None,
        })
    }

    fn signature(self) -> Signature {
        let (name, params) = match self {
            Function::ReadMethodFromConfig => ("read_method_from_config", CONFIG_YAML),
            Function::LoadIndexKeys => ("load_index_keys", MODEL_DIR),
            Function::Analyze => ("analyze", KEYS),
            Function::ReadNumNextn => ("read_num_nextn", MODEL_DIR),
            Function::Main => ("main", NOTHING),
        };
        Signature {
            name,
            params,
            rest: false,
        }
    }
}

fn tuple_of(names: &[&str]) -> Record {
    wire_tag(
        "tuple",
        Record::Array(
            names
                .iter()
                .map(|name| wire_tag("str", string(name)))
                .collect(),
        ),
    )
}

/// The three source constants as `constants` prints them (the two tuples as DTOs, the pattern as the original's collector records it).
pub fn source_constants() -> Result<Record, String> {
    Ok(object([
        ("DSPARK_ONLY_MARKERS", tuple_of(&DSPARK_ONLY_MARKERS)),
        ("PLAIN_MTP_COMPONENTS", tuple_of(&PLAIN_MTP_COMPONENTS)),
        (
            "SPEC_KEY_RE",
            object([
                ("pattern", string(SPEC_KEY_PATTERN)),
                ("flags", integer(SPEC_KEY_FLAGS)),
            ]),
        ),
    ]))
}

/// The constants, keyed by owner.
pub fn constants() -> Result<Record, String> {
    Ok(object([(MODULE, source_constants()?)]))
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

    /// Takes the members a request's `globals` names; anything else is refused with the reason. The three source constants are accepted only
    /// when they are the source's own.
    pub fn replace_from(&mut self, given: &Record) -> Result<(), String> {
        let Record::Object(members) = given else {
            return Err("globals must be an object".to_string());
        };
        let canonical = source_constants()?;
        for (key, value) in members.iter() {
            if key.as_str() == Some("argv") {
                continue;
            }
            match canonical.members().iter().find(|(name, _)| name == key) {
                Some((_, want)) if same_record(want, value) => {}
                Some(_) => {
                    return Err(format!(
                        "{} is the source's constant: no other value is modelled",
                        repr_code_points(key.code_points(), 0)
                    ))
                }
                None => {
                    return Err(format!(
                        "globals holds argv and the three source constants only: {}",
                        repr_code_points(key.code_points(), 0)
                    ))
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

/// Resolves `check_spec_layout.function`.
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

/// Binds the arguments as Python does and runs the function; the value is the Python value (the DTO is made by the caller).
pub fn call(
    function: Function,
    world: &mut LayoutWorld<'_>,
    args: &[Argument],
    kwargs: &ArgumentMap,
) -> Done<Argument> {
    let signature = function.signature();
    let bound = crate::dto_decode::bind_values(&signature, args, kwargs).map_err(from_failure)?;
    match function {
        Function::ReadMethodFromConfig => read_method_from_config(world, &bound[0]),
        Function::LoadIndexKeys => load_index_keys(world, &bound[0]),
        Function::Analyze => analyze(&bound[0]),
        Function::ReadNumNextn => read_num_nextn(world, &bound[0]),
        Function::Main => main(world),
    }
}

/// A request that passed the shape checks.
pub struct Request {
    pub id: Record,
    pub operation: String,
    pub args: Vec<Argument>,
    pub kwargs: ArgumentMap,
    pub globals: Option<Record>,
}

fn invalid(id: Record, message: &str) -> Record {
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

/// Reads one request line. `Err` is the finished record to answer with.
pub fn parse_request(line: &[u8]) -> Result<Request, Record> {
    let request = match read_line(line) {
        Ok(request) => request,
        Err(error) => return Err(invalid(Record::Null, &format!("not JSON: {error}"))),
    };
    let members @ Record::Object(_) = request else {
        return Err(invalid(Record::Null, "the request is not an object"));
    };
    let Some(id) = members.get("id").cloned() else {
        return Err(invalid(Record::Null, "the request has no id"));
    };
    for (key, _) in members.members() {
        let known = ["id", "operation", "args_dto", "kwargs_dto", "globals"]
            .iter()
            .any(|name| key.as_str() == Some(*name));
        if !known {
            return Err(invalid(
                id,
                &format!(
                    "the request has a member this service does not take: {}",
                    repr_code_points(key.code_points(), 0)
                ),
            ));
        }
    }
    let Some(Record::String(operation)) = members.get("operation") else {
        return Err(invalid(id, "operation must be a string 'module.function'"));
    };
    let (args, kwargs) =
        decode_optional_record_call(&members).map_err(|problem| invalid(id.clone(), &problem))?;
    Ok(Request {
        id,
        operation: operation.as_str().unwrap_or_default().to_owned(),
        args,
        kwargs,
        globals: members.get("globals").cloned(),
    })
}

/// What a service run is configured with: the terminal width.
pub struct Defaults {
    pub columns: Option<String>,
}

/// Answers one request line on `host` (the files are read and every real write goes through `host`). The streams of the record are empty:
/// what the call wrote is whatever `host` did with it.
pub fn answer_on(line: &[u8], defaults: &Defaults, host: &mut dyn Sink) -> Record {
    let request = match parse_request(line) {
        Ok(request) => request,
        Err(row) => return row,
    };
    let mut globals = Globals::defaults();
    if let Some(given) = &request.globals {
        if let Err(problem) = globals.replace_from(given) {
            return invalid(request.id.clone(), &problem);
        }
    }
    let outcome = match resolve_operation(&request.operation) {
        Err(raised) => Err(Thrown::plain(raised)),
        Ok(function) => call(
            function,
            &mut LayoutWorld::new(
                host,
                crate::gate_cli::Argv(&globals.argv),
                defaults.columns.as_deref(),
            ),
            &request.args,
            &request.kwargs,
        ),
    };
    record(request.id, outcome, &[], "", request.args, request.kwargs)
}

/// Answers one request line; what the call printed is in the record.
pub fn answer(line: &[u8], defaults: &Defaults) -> Record {
    // the resolver's capture serves here: it only collects the two streams and never asks the (absent) import
    let mut capture = Capture::new(YamlProfile::Available, false);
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

/// `evaluate-jsonl`: every non-blank line of `input` answered in order, one JSON line each.
pub fn evaluate_jsonl(input: &[u8], defaults: &Defaults) -> Result<Vec<u8>, OperationError> {
    recipe_runtime::operation_record::evaluate_jsonl(input, |line| answer(line, defaults))
}
