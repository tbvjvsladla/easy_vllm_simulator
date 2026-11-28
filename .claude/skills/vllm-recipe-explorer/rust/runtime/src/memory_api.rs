//! `recipe_memory_api`: the five functions of `preload_ram_gate.py` as a JSON-lines service, wire-compatible with the other
//! recipe services. `constants` writes one flat object (`MIB`, `DROP_HELPER`); `evaluate-jsonl` reads one request per line,
//! `{id, operation: "preload_ram_gate.<function>", args, kwargs}`, and writes exactly one record per request, in order:
//! `{id, kind: "value", value, stdout, stderr, args_after, kwargs_after}` or `{id, kind: "exception", type, message, ...}`.
//!
//! `stdout` and `stderr` are what the function wrote (the gate's default log is standard error). The arguments are bound before
//! any body runs, with CPython's order and messages; a warnings list the caller passed is written to in place, so its
//! additions are in `args_after`/`kwargs_after` even when the call then failed.
//!
//! The service has no way to substitute the machine: a request carries no members beyond the four above, a JSON `log` is data
//! (never a callable), and the provider is the real [`System`](crate::memory_system::System). A request that names anything else is
//! answered by a `RequestError` record, never executed.

use crate::memory::{
    checkpoint_bytes_for, gate, gate_for_system, offloadable_bytes_for, try_drop_caches,
    DropSystem, GateArguments, Host, LogChoice, MeminfoSource, Provider, DEFAULT_FLOOR_MIB,
    DROP_HELPER, MIB,
};
use crate::memory_system::System;
use crate::model_api::encode;
use crate::pyexpr::Res;
use agent_runtime_support::text::Failure;
use crate::operation_record::{self, bind, integer, object, string, text, Members, ObjectFields};
use agent_runtime_support::json::call::{optional, required, Param, Signature};
use agent_runtime_support::json::wire::Record;
use agent_runtime_support::serde_json::Value;
use crate::api::{protocol_kwargs, protocol_value, read_request, request_bytes, WireRequest};
use agent_runtime_support::text::CodePointString as PyStr;
use agent_runtime_support::pyvalue::{PyDict, PyValue};
use num_bigint::BigInt;

/// The module `preload_ram_gate`.
pub const MODULE: &str = "preload_ram_gate";

/// The machine a call runs against, as the lowest-level functions see it, together with the gate's own sinks.
pub trait Environment: Host {
    fn meminfo(&mut self) -> &mut dyn MeminfoSource;
    fn drops(&mut self) -> &mut dyn DropSystem;
}

/// A real or controlled machine: the pieces [`Environment`] is made of.
pub trait Machine: Provider + MeminfoSource + DropSystem {}
impl<T: Provider + MeminfoSource + DropSystem> Machine for T {}

#[derive(Clone, Copy)]
enum Operation {
    MemAvailable,
    CheckpointBytes,
    OffloadableBytes,
    TryDrop,
    Gate,
}

/// A function of `preload_ram_gate`.
pub struct Function {
    pub name: &'static str,
    params: &'static [Param],
    operation: Operation,
}

fn none() -> Value { Value::Null }
fn one() -> Value { Value::from(1) }
fn default_floor() -> Value { Value::from(DEFAULT_FLOOR_MIB) }
fn truth() -> Value { Value::Bool(true) }
fn default_mechanism() -> Value { Value::from("ple_mmap") }

const GATE_LOG: usize = 4;

pub const FUNCTIONS: &[Function] = &[
    Function {
        name: "mem_available_mib",
        params: &[],
        operation: Operation::MemAvailable,
    },
    Function {
        name: "checkpoint_bytes_for",
        params: &[required("host_path"), optional("warnings", none)],
        operation: Operation::CheckpointBytes,
    },
    Function {
        name: "offloadable_bytes_for",
        params: &[
            required("host_path"),
            optional("mechanism", default_mechanism),
            optional("warnings", none),
        ],
        operation: Operation::OffloadableBytes,
    },
    Function {
        name: "try_drop_caches",
        params: &[],
        operation: Operation::TryDrop,
    },
    Function {
        name: "gate",
        params: &[
            required("checkpoint_bytes"),
            optional("tp", one),
            optional("floor_mib", default_floor),
            optional("auto_drop", truth),
            optional("log", none),
        ],
        operation: Operation::Gate,
    },
];

/// Resolves `preload_ram_gate.function`; the failure is the `AttributeError`/`ModuleNotFoundError` of the lookup.
pub fn resolve(operation: &str) -> Result<&'static Function, Failure> {
    let (module, name) = operation.split_once('.').unwrap_or((operation, ""));
    if module != MODULE {
        return Err(Failure::new(
            "ModuleNotFoundError",
            &format!("No module named '{module}'"),
        ));
    }
    FUNCTIONS
        .iter()
        .find(|function| function.name == name)
        .ok_or_else(|| {
            Failure::new(
                "AttributeError",
                &format!("module '{module}' has no attribute '{name}'"),
            )
        })
}

/// Where a bound argument lives in the caller's call, for a body that writes to it.
enum Slot {
    Positional(usize),
    Keyword(usize),
    Absent,
}

pub(crate) type GateCall = fn(&mut dyn Host, &GateArguments<'_>) -> Res<Members>;

impl Function {
    /// Binds the arguments and runs the function against `env`. `log` is the gate's log when the caller knows better than the
    /// data (a callable the transport holds); it needs a `log` argument to be supplied, and only the gate has one.
    pub fn call(
        &self,
        args: &mut [Record],
        kwargs: &mut Members,
        env: &mut dyn Environment,
        log: Option<LogChoice>,
    ) -> Res<Record> {
        self.call_with(args, kwargs, env, log, gate)
    }

    pub(crate) fn call_with(
        &self,
        args: &mut [Record],
        kwargs: &mut Members,
        env: &mut dyn Environment,
        log: Option<LogChoice>,
        run_gate: GateCall,
    ) -> Res<Record> {
        let signature = Signature {
            name: self.name,
            params: self.params,
            rest: false,
        };
        let bound = bind(&signature, args, kwargs)?;
        let supplied = |slot| matches!(bound.get(slot), Some(std::borrow::Cow::Borrowed(_)));
        if log.is_some()
            && !(matches!(self.operation, Operation::Gate) && supplied(GATE_LOG))
        {
            return Err(Failure::new(
                "RequestError",
                "a log descriptor needs the gate's log argument to be supplied",
            ));
        }
        match self.operation {
            Operation::MemAvailable => crate::memory::mem_available_mib(env.meminfo()),
            Operation::TryDrop => Ok(Record::Bool(try_drop_caches(env.drops()))),
            Operation::Gate => {
                let choice = log.unwrap_or_else(|| LogChoice::of_data(&bound[GATE_LOG]));
                let row = run_gate(
                    env,
                    &GateArguments {
                        checkpoint_bytes: &bound[0],
                        tp: &bound[1],
                        floor_mib: &bound[2],
                        auto_drop: &bound[3],
                        log: choice,
                    },
                )?;
                Ok(Record::Object(row))
            }
            Operation::CheckpointBytes | Operation::OffloadableBytes => {
                let warnings_at = self.params.len() - 1;
                let slot = if args.len() > warnings_at {
                    Slot::Positional(warnings_at)
                } else if supplied(warnings_at) {
                    Slot::Keyword(kwargs.iter().position(|(name, _)| {
                        name.as_str() == Some(self.params[warnings_at].name)
                    }).expect("bound keyword"))
                } else {
                    Slot::Absent
                };
                let host_path = bound[0].as_ref();
                let mechanism =
                    matches!(self.operation, Operation::OffloadableBytes).then(|| bound[1].as_ref());
                let mut warnings = bound[warnings_at].as_ref().clone();
                let outcome = match mechanism {
                    None => checkpoint_bytes_for(host_path, Some(&mut warnings)),
                    Some(mechanism) => {
                        offloadable_bytes_for(host_path, mechanism, Some(&mut warnings))
                    }
                };
                match slot {
                    Slot::Positional(at) => args[at] = warnings,
                    Slot::Keyword(at) => kwargs[at].1 = warnings,
                    Slot::Absent => {}
                }
                outcome
            }
        }
    }
}

/// The module constants as one flat object.
pub fn constants() -> Record {
    object([("MIB", integer(MIB)), ("DROP_HELPER", string(DROP_HELPER))])
}

pub(crate) fn response(
    id: Record,
    outcome: Res<Record>,
    stderr: &PyStr,
    args: Vec<Record>,
    kwargs: Members,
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
            row.set("message", Record::String(text(&failure.message)));
        }
    }
    row.set("stdout", string(""));
    row.set("stderr", Record::String(text(stderr)));
    row.set("args_after", Record::Array(args));
    row.set("kwargs_after", Record::Object(kwargs));
    Record::Object(row)
}

/// The record of one request.
pub fn record(
    id: PyValue,
    outcome: Result<PyValue, Failure>,
    streams: (PyStr, PyStr),
    arguments_after: (PyValue, PyValue),
) -> PyValue {
    let mut row = PyDict::new();
    row.set("id", id);
    match outcome {
        Ok(value) => {
            row.set("kind", PyValue::str("value"));
            row.set("value", encode(&value));
        }
        Err(failure) => {
            row.set("kind", PyValue::str("exception"));
            row.set("type", PyValue::str(failure.class));
            row.set("message", PyValue::Str(failure.message));
        }
    }
    row.set("stdout", PyValue::Str(streams.0));
    row.set("stderr", PyValue::Str(streams.1));
    row.set("args_after", arguments_after.0);
    row.set("kwargs_after", arguments_after.1);
    PyValue::Dict(row)
}

fn request_record(id: PyValue, message: &str) -> PyValue {
    record(
        id,
        Err(Failure::new("RequestError", message)),
        (PyStr::default(), PyStr::default()),
        (PyValue::List(Vec::new()), PyValue::Dict(PyDict::new())),
    )
}

/// A request that passed the shape checks: the function it names is looked up when it is answered.
pub struct Request {
    pub id: PyValue,
    operation: PyStr,
    pub args: Vec<PyValue>,
    pub kwargs: PyDict,
    pub members: PyDict,
}

/// Reads one request line. The members allowed besides `id`, `operation`, `args` and `kwargs` are named by the caller (the
/// session service allows one more); any other member is refused. `Err` is the finished record to answer with.
pub fn parse_request(line: &PyStr, extra_members: &[&str]) -> Result<Request, PyValue> {
    let bytes = request_bytes(line).map_err(|error| request_record(PyValue::None, &error))?;
    let document = read_request(&bytes).map_err(|error| request_record(PyValue::None, &error))?;
    let request = WireRequest::parse(&document, Some(extra_members))
        .map_err(|(id, error)| request_record(id.map_or(PyValue::None, crate::api::wire_value), &error))?;
    let members = protocol_kwargs(request.members, true);
    // Preserve extended text on the original member even when operation lookup cannot use it.
    let operation = match members.get("operation") {
        Some(PyValue::Str(text)) => text.clone(),
        _ => unreachable!("operation shape was validated"),
    };
    Ok(Request {
        id: protocol_value(request.members.get("id").expect("validated id"), true),
        operation,
        args: request.args.iter().map(|value| protocol_value(value, true)).collect(),
        kwargs: protocol_kwargs(request.kwargs, true),
        members,
    })
}

impl Request {
    /// The function the request names.
    pub fn function(&self) -> Result<&'static Function, Failure> {
        resolve(&self.operation.to_utf8().unwrap_or_default())
    }
}

/// The standard error of one request: what the gate's default log wrote, kept for the record.
struct Captured<'a, M: Machine> {
    machine: &'a mut M,
    stderr: PyStr,
}

impl<M: Machine> Provider for Captured<'_, M> {
    fn mem_available_mib(&mut self) -> Res<Record> {
        self.machine.mem_available_mib()
    }

    fn try_drop_caches(&mut self) -> Res<bool> {
        self.machine.try_drop_caches()
    }

    fn available_mib(&mut self) -> Res<Option<BigInt>> {
        self.machine.available_mib()
    }
}

impl<M: Machine> Host for Captured<'_, M> {
    fn write_stderr(&mut self, text: &PyStr) -> Res<()> {
        self.stderr.push_py(text);
        Ok(())
    }

    fn call_log(&mut self, _message: &PyStr) -> Res<()> {
        Err(Failure::new(
            "RuntimeError",
            "a data request holds no callable log",
        ))
    }
}

impl<M: Machine> Environment for Captured<'_, M> {
    fn meminfo(&mut self) -> &mut dyn MeminfoSource {
        self.machine
    }

    fn drops(&mut self) -> &mut dyn DropSystem {
        self.machine
    }
}

/// Answers one request line against `machine`.
pub fn answer<M: Machine>(line: &PyStr, machine: &mut M) -> Record {
    answer_with(line, machine, gate)
}

fn answer_with<M: Machine>(line: &PyStr, machine: &mut M, run_gate: GateCall) -> Record {
    let mut request = match operation_record::request_with(line, &[]) {
        Ok(request) => request,
        Err(row) => return row,
    };
    let mut env = Captured {
        machine,
        stderr: PyStr::default(),
    };
    let outcome = resolve(&request.operation).and_then(|function| {
        function.call_with(
            &mut request.args,
            &mut request.kwargs,
            &mut env,
            None,
            run_gate,
        )
    });
    response(request.id, outcome, &env.stderr, request.args, request.kwargs)
}

pub use crate::operation_record::render_line as render;

/// `evaluate-jsonl`: every non-blank line of `input` answered in order, one JSON line each. `Err` is a record that could not be
/// written as JSON (nothing is returned in that case).
pub fn evaluate_jsonl<M: Machine>(input: &[u8], machine: &mut M) -> Result<Vec<u8>, Failure> {
    evaluate_with(input, machine, gate)
}

/// Answers the installed service's requests using the system memory provider.
pub fn evaluate_system_jsonl(input: &[u8]) -> Result<Vec<u8>, Failure> {
    evaluate_with(input, &mut System::new(), gate_for_system)
}

fn evaluate_with<M: Machine>(
    input: &[u8],
    machine: &mut M,
    run_gate: GateCall,
) -> Result<Vec<u8>, Failure> {
    let text = PyStr::from_surrogateescape(input);
    let newline = u32::from('\n');
    let mut out = Vec::new();
    for piece in text.code_points().split(|&point| point == newline) {
        let line = PyStr::from_code_points(piece.to_vec());
        if line.strip().is_empty() {
            continue;
        }
        out.extend_from_slice(render(&answer_with(&line, machine, run_gate))?.as_bytes());
        out.push(b'\n');
    }
    Ok(out)
}
