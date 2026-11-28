//! `functional_smoke.py`: the functional smoke of a served candidate, six public operations.
//!
//! * `_post_chat(base_url, payload, timeout=60.0)`: one `POST` of the JSON payload to `<base_url>/v1/chat/completions`; every outcome of the
//!   exchange is a value (a parsed JSON answer, or `{"_error": ...}`); only what happens while the request is being built escapes
//!   (`AttributeError`, `ValueError`).
//! * `_first_choice(resp)`, `_check_completion(choice)`, `_check_reasoning(choice)`, `_check_tool_call(choice)`: the checks, with Python's
//!   dynamic typing, truthiness and `.get` semantics (nothing is validated beyond what the original asks).
//! * `smoke(base_url, served_model_name, candidate, timeout=60.0, mock_responses=None)`: completion always, then reasoning if enabled, then
//!   tool call if enabled (each is made even when an earlier one failed). `mock_responses is None` means live HTTP; every other value,
//!   falsy ones included, is the mock path (`mock_responses.get(...)`), which a mock-pass must never be mistaken for a serving pass.
//!
//! The four module constants are values given to each call ([`Constants`]), never read from the environment. Observation: the HTTP
//! steps are told to an [`Observe`] (the checks' control record); production tells nothing.

use crate::escalation::Raised;
use crate::functional_http::{open, parse_url, OpenError};
use crate::model_dyn::{json_text, json_truthy};
use crate::model_files::{load_failure, model_json_from_text, ModelJson, ModelValue};
use agent_runtime_support::failure::Failure;
use agent_runtime_support::pycall::{optional, required, Param, Signature};
use agent_runtime_support::pydyn::as_get_target;
use agent_runtime_support::pyjson::{decode_utf8_strict, loads_text};
use agent_runtime_support::pystr::{is_python_space, PyStr};
use agent_runtime_support::pyvalue::{DumpError, PyDict, PyValue};
use agent_runtime_support::serde_json::{self, Value};

pub const MODULE: &str = "functional_smoke";

/// What the checks observe of the HTTP steps; production observes nothing.
pub trait Observe {
    fn enabled(&self) -> bool {
        false
    }
    fn record(&mut self, _name: &str, _fields: Vec<(&str, PyValue)>) {}
}

/// An observer that observes nothing.
pub struct Plain;

impl Observe for Plain {}

fn note(observer: &mut dyn Observe, name: &str, fields: Vec<(&str, PyValue)>) {
    if observer.enabled() {
        observer.record(name, fields);
    }
}

// ── the module constants ─────────────────────────────────────────────────────────────────────────

/// The four module constants of the original, replaceable as values for one call.
#[derive(Clone, Debug)]
pub struct Constants<V = PyValue> {
    pub completion_prompt: V,
    pub reasoning_prompt: V,
    pub tool_prompt: V,
    pub weather_tool: V,
}

impl Constants {
    pub fn canonical() -> Constants {
        Self::with_weather(loads_text(&PyStr::new(WEATHER_TOOL)).expect("a fixed JSON text"))
    }

    /// The constants as the module holds them, in the source's order.
    pub fn to_value(&self) -> PyValue {
        let mut all = PyDict::new();
        all.set("_COMPLETION_PROMPT", self.completion_prompt.clone());
        all.set("_REASONING_PROMPT", self.reasoning_prompt.clone());
        all.set("_TOOL_PROMPT", self.tool_prompt.clone());
        all.set("_WEATHER_TOOL", self.weather_tool.clone());
        PyValue::Dict(all)
    }

    /// Replaces what the object names (only the four constants); anything else is the error text.
    pub fn replace_from(&mut self, given: &PyValue) -> Result<(), String> {
        let PyValue::Dict(members) = given else {
            return Err("globals must be an object".to_string());
        };
        for (name, value) in members.iter() {
            match name.to_utf8().as_deref() {
                Some("_COMPLETION_PROMPT") => self.completion_prompt = value.clone(),
                Some("_REASONING_PROMPT") => self.reasoning_prompt = value.clone(),
                Some("_TOOL_PROMPT") => self.tool_prompt = value.clone(),
                Some("_WEATHER_TOOL") => self.weather_tool = value.clone(),
                _ => return Err(format!("globals member {} is not usable", name.repr())),
            }
        }
        Ok(())
    }
}

const WEATHER_TOOL: &str = r#"{"type": "function", "function": {"name": "get_weather", "description": "Get the current weather for a given city.", "parameters": {"type": "object", "properties": {"city": {"type": "string", "description": "City name."}}, "required": ["city"]}}}"#;

impl Constants<Value> {
    pub fn native() -> Self {
        Self::with_weather(serde_json::from_str(WEATHER_TOOL).expect("a fixed JSON text"))
    }
}

impl<V> Constants<V> {
    fn with_weather(weather_tool: V) -> Self
    where
        V: SmokeValue,
    {
        Self {
            completion_prompt: V::text("Say hello in one short sentence."),
            reasoning_prompt: V::text(
                "What is 17 plus 26? Think step by step, then give the answer.",
            ),
            tool_prompt: V::text("What is the weather in Seoul right now? Use the available tool."),
            weather_tool,
        }
    }
}

// ── helpers ──────────────────────────────────────────────────────────────────────────────────────

fn failure(error: Failure) -> Raised {
    Raised::from(error)
}

fn dump_error(error: DumpError) -> Raised {
    let class = error.python_type();
    let shown = error.to_string();
    let message = shown
        .strip_prefix(&format!("{class}: "))
        .unwrap_or(&shown)
        .to_string();
    Raised::plain(class, &message)
}

fn dict_of(pairs: Vec<(&str, PyValue)>) -> PyValue {
    let mut map = PyDict::new();
    for (key, value) in pairs {
        map.set(key, value);
    }
    PyValue::Dict(map)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// `f"{type(e).__name__}: {e}"` of an exception.
fn shown(raised: &Raised) -> String {
    format!(
        "{}: {}",
        raised.class,
        raised.message.to_utf8().unwrap_or_default()
    )
}

fn read_events(observer: &mut dyn Observe, label: &str, outcome: &Result<Vec<u8>, Raised>) {
    if !observer.enabled() {
        return;
    }
    observer.record(
        &format!("{label}_read"),
        vec![
            ("args", PyValue::List(Vec::new())),
            ("kwargs", PyValue::Dict(PyDict::new())),
        ],
    );
    match outcome {
        Ok(bytes) => observer.record(
            &format!("{label}_read_return"),
            vec![("bytes_hex", PyValue::str(&hex(bytes)))],
        ),
        Err(raised) => observer.record(
            &format!("{label}_read_error"),
            vec![
                ("type", PyValue::str(&raised.class)),
                ("message", PyValue::Str(raised.message.clone())),
            ],
        ),
    }
}

// ── _post_chat ───────────────────────────────────────────────────────────────────────────────────

/// `_post_chat(base_url, payload, timeout)`: the value of the exchange, or the exception of building the request.
pub fn post_chat(
    observer: &mut dyn Observe,
    base_url: &PyValue,
    payload: &PyValue,
    timeout: &PyValue,
) -> Result<PyValue, Raised> {
    let PyValue::Str(base) = base_url.peel() else {
        return Err(Raised::plain(
            "AttributeError",
            &format!(
                "'{}' object has no attribute 'rstrip'",
                base_url.type_name()
            ),
        ));
    };
    exchange(observer, base, payload, timeout)
}

fn exchange<V: SmokeValue, R: SmokeValue>(
    observer: &mut dyn Observe,
    base: &PyStr,
    payload: &V,
    timeout: &PyValue,
) -> Result<R, Raised> {
    let mut points = base.code_points().to_vec();
    while points.last() == Some(&u32::from('/')) {
        points.pop();
    }
    let mut url = PyStr::from_code_points(points);
    url.push_str("/v1/chat/completions");
    let data = payload
        .wire_payload()
        .dumps_ascii()
        .map_err(dump_error)?
        .into_bytes();
    note(
        observer,
        "request_new",
        vec![
            ("url", PyValue::Str(url.clone())),
            ("data_hex", PyValue::str(&hex(&data))),
            (
                "headers",
                dict_of(vec![("Content-Type", PyValue::str("application/json"))]),
            ),
            ("method", PyValue::str("POST")),
        ],
    );
    let request = match parse_url(&url) {
        Ok(request) => request,
        Err(raised) => {
            note(
                observer,
                "request_new_error",
                vec![
                    ("type", PyValue::str(&raised.class)),
                    ("message", PyValue::Str(raised.message.clone())),
                ],
            );
            return Err(raised);
        }
    };
    note(
        observer,
        "urlopen",
        vec![
            ("url", PyValue::Str(request.full_url.clone())),
            ("timeout", timeout.clone()),
        ],
    );
    match open(&request, &data, timeout) {
        Ok(mut reply) => {
            note(
                observer,
                "http_open",
                vec![("status", PyValue::int(reply.status))],
            );
            let read = reply.read_all();
            read_events(observer, "http", &read);
            let decoded = read.and_then(|bytes| {
                decode_utf8_strict(&bytes)
                    .map_err(|error| failure(crate::model_files::load_failure(error)))
            });
            note(observer, "http_close", Vec::new());
            match decoded.and_then(|text| R::decode_reply(&text)) {
                Ok(value) => Ok(value),
                Err(raised) => {
                    error_value::<R>(PyStr::new(&format!("exception: {}", shown(&raised))))
                }
            }
        }
        Err(OpenError::Url { reason }) => {
            let mut message = PyStr::new("<urlopen error ");
            message.push_py(&reason);
            message.push_str(">");
            note(
                observer,
                "urlopen_error",
                vec![
                    ("type", PyValue::str("URLError")),
                    ("module", PyValue::str("urllib.error")),
                    ("message", PyValue::Str(message)),
                ],
            );
            let mut text = PyStr::new("urlerror: ");
            text.push_py(&reason);
            error_value::<R>(text)
        }
        Err(OpenError::Status(mut reply)) => {
            let code = reply.status;
            let mut message = PyStr::new(&format!("HTTP Error {code}: "));
            message.push_py(&reply.reason);
            note(
                observer,
                "urlopen_error",
                vec![
                    ("type", PyValue::str("HTTPError")),
                    ("module", PyValue::str("urllib.error")),
                    ("message", PyValue::Str(message)),
                    ("code", PyValue::int(code)),
                    ("reason", PyValue::Str(reply.reason.clone())),
                ],
            );
            let read = reply.read_all();
            read_events(observer, "http_error", &read);
            let detail = read
                .ok()
                .and_then(|bytes| decode_utf8_strict(&bytes).ok())
                .unwrap_or_default();
            let mut text = PyStr::new(&format!("http_{code}: "));
            text.push_py(&PyStr::from_code_points(
                detail.code_points().iter().copied().take(300).collect(),
            ));
            error_value::<R>(text)
        }
        Err(OpenError::Other(raised)) => {
            note(
                observer,
                "urlopen_error",
                vec![
                    ("type", PyValue::str(&raised.class)),
                    ("module", PyValue::str(&raised.module)),
                    ("message", PyValue::Str(raised.message.clone())),
                ],
            );
            error_value::<R>(PyStr::new(&format!("exception: {}", shown(&raised))))
        }
    }
}

// ── the checks ───────────────────────────────────────────────────────────────────────────────────

// The JSONL v1 oracle can override prompts and use values outside JSON's
// native range. Both paths share the order of requests and the verdict rules.
trait SmokeValue: Clone {
    fn object(pairs: Vec<(&str, Self)>) -> Self;
    fn array(items: Vec<Self>) -> Self;
    fn null() -> Self;
    fn boolean(flag: bool) -> Self;
    fn integer(n: i64) -> Self;
    fn zero_float() -> Self;
    fn text(text: &str) -> Self;
    fn report_text(text: PyStr) -> Result<Self, Raised>;
    fn is_null(&self) -> bool;
    fn truthy(&self) -> bool;
    fn is_object(&self) -> bool;
    fn items(&self) -> Option<&[Self]>;
    fn lookup(&self, key: &str) -> Option<&Self>;
    fn member(&self, key: &str) -> Result<Option<&Self>, Raised>;
    fn non_blank(&self) -> bool;
    fn is_text(&self, literal: &str) -> bool;
    fn wire_payload(&self) -> PyValue;
    fn decode_reply(text: &PyStr) -> Result<Self, Raised>;
}

impl SmokeValue for PyValue {
    fn object(pairs: Vec<(&str, Self)>) -> Self {
        dict_of(pairs)
    }
    fn array(items: Vec<Self>) -> Self {
        Self::List(items)
    }
    fn null() -> Self {
        Self::None
    }
    fn boolean(flag: bool) -> Self {
        Self::Bool(flag)
    }
    fn integer(n: i64) -> Self {
        Self::int(n)
    }
    fn zero_float() -> Self {
        Self::Float(0.0)
    }
    fn text(text: &str) -> Self {
        Self::str(text)
    }
    fn report_text(text: PyStr) -> Result<Self, Raised> {
        Ok(Self::Str(text))
    }
    fn is_null(&self) -> bool {
        matches!(self.peel(), Self::None)
    }
    fn truthy(&self) -> bool {
        self.is_truthy()
    }
    fn is_object(&self) -> bool {
        matches!(self.peel(), Self::Dict(_))
    }
    fn items(&self) -> Option<&[Self]> {
        match self.peel() {
            Self::List(items) => Some(items),
            _ => None,
        }
    }
    fn lookup(&self, key: &str) -> Option<&Self> {
        match self.peel() {
            Self::Dict(map) => map.get(key),
            _ => None,
        }
    }
    fn member(&self, key: &str) -> Result<Option<&Self>, Raised> {
        Ok(as_get_target(self).map_err(failure)?.get(key))
    }
    fn non_blank(&self) -> bool {
        matches!(self.peel(), Self::Str(text) if !text.strip().is_empty())
    }
    fn is_text(&self, literal: &str) -> bool {
        matches!(self.peel(), Self::Str(text) if text.equals(literal))
    }
    fn wire_payload(&self) -> PyValue {
        self.clone()
    }
    fn decode_reply(text: &PyStr) -> Result<Self, Raised> {
        loads_text(text).map_err(|error| failure(load_failure(error)))
    }
}

impl SmokeValue for Value {
    fn object(pairs: Vec<(&str, Self)>) -> Self {
        Self::Object(
            pairs
                .into_iter()
                .map(|(key, value)| (key.into(), value))
                .collect(),
        )
    }
    fn array(items: Vec<Self>) -> Self {
        Self::Array(items)
    }
    fn null() -> Self {
        Self::Null
    }
    fn boolean(flag: bool) -> Self {
        Self::Bool(flag)
    }
    fn integer(n: i64) -> Self {
        Self::from(n)
    }
    fn zero_float() -> Self {
        Self::from(0.0)
    }
    fn text(text: &str) -> Self {
        Self::from(text)
    }
    fn report_text(text: PyStr) -> Result<Self, Raised> {
        json_text(&text).map(Self::String).map_err(failure)
    }
    fn is_null(&self) -> bool {
        self.is_null()
    }
    fn truthy(&self) -> bool {
        json_truthy(self)
    }
    fn is_object(&self) -> bool {
        self.is_object()
    }
    fn items(&self) -> Option<&[Self]> {
        self.as_array().map(Vec::as_slice)
    }
    fn lookup(&self, key: &str) -> Option<&Self> {
        self.get(key)
    }
    fn member(&self, key: &str) -> Result<Option<&Self>, Raised> {
        Ok(crate::model_dyn::json_mapping(self)
            .map_err(failure)?
            .get(key))
    }
    fn non_blank(&self) -> bool {
        self.as_str()
            .is_some_and(|text| text.chars().any(|c| !is_python_space(u32::from(c))))
    }
    fn is_text(&self, literal: &str) -> bool {
        self.as_str() == Some(literal)
    }
    fn wire_payload(&self) -> PyValue {
        PyValue::from(self)
    }
    fn decode_reply(text: &PyStr) -> Result<Self, Raised> {
        match model_json_from_text(text).map_err(failure)? {
            ModelJson::Native(value) => Ok(value),
            ModelJson::Wire(value) => Value::try_from(&crate::model_files::record_to_value(&value))
                .map_err(|error| failure(Failure::new("ValueError", &error.to_string()))),
        }
    }
}

fn error_value<V: SmokeValue>(text: PyStr) -> Result<V, Raised> {
    Ok(V::object(vec![("_error", V::report_text(text)?)]))
}

fn first_choice_of<V: SmokeValue>(response: &V) -> Option<&V> {
    response
        .lookup("choices")?
        .items()?
        .first()
        .filter(|choice| choice.is_object())
}

/// `_first_choice(resp)`.
pub fn first_choice(resp: &PyValue) -> PyValue {
    first_choice_of(resp)
        .cloned()
        .unwrap_or_else(|| PyValue::object(Vec::new()))
}

/// `_check_completion(choice)`.
pub fn check_completion(choice: &PyValue) -> bool {
    Check::Completion.passes(Some(choice))
}

/// `_check_reasoning(choice)`.
pub fn check_reasoning(choice: &PyValue) -> bool {
    Check::Reasoning.passes(Some(choice))
}

/// `_check_tool_call(choice)`.
pub fn check_tool_call(choice: &PyValue) -> bool {
    Check::ToolCall.passes(Some(choice))
}

#[derive(Clone, Copy)]
enum Check {
    Completion,
    Reasoning,
    ToolCall,
}

impl Check {
    fn key(self) -> &'static str {
        match self {
            Self::Completion => "completion",
            Self::Reasoning => "reasoning",
            Self::ToolCall => "tool_call",
        }
    }

    fn passes<V: SmokeValue>(self, choice: Option<&V>) -> bool {
        let Some(choice) = choice else {
            return false;
        };
        let message = |key| {
            choice
                .lookup("message")
                .and_then(|message| message.lookup(key))
        };
        match self {
            Self::Completion => message("content").is_some_and(V::non_blank),
            Self::Reasoning => message("reasoning_content")
                .filter(|value| value.truthy())
                .or_else(|| message("reasoning"))
                .is_some_and(V::non_blank),
            Self::ToolCall => {
                choice
                    .lookup("finish_reason")
                    .is_some_and(|reason| reason.is_text("tool_calls"))
                    || message("tool_calls")
                        .and_then(V::items)
                        .is_some_and(|items| !items.is_empty())
            }
        }
    }

    fn payload<V: SmokeValue>(
        self,
        constants: &Constants<V>,
        model: &V,
        want_reasoning: bool,
    ) -> V {
        let (prompt, max_tokens) = match self {
            Self::Completion => (
                &constants.completion_prompt,
                if want_reasoning { 4096 } else { 256 },
            ),
            Self::Reasoning => (&constants.reasoning_prompt, 1024),
            Self::ToolCall => (&constants.tool_prompt, 256),
        };
        let messages = V::array(vec![V::object(vec![
            ("role", V::text("user")),
            ("content", prompt.clone()),
        ])]);
        let mut fields = vec![("model", model.clone()), ("messages", messages)];
        if let Self::ToolCall = self {
            fields.push(("tools", V::array(vec![constants.weather_tool.clone()])));
            fields.push(("tool_choice", V::text("auto")));
        }
        fields.push(("max_tokens", V::integer(max_tokens)));
        fields.push(("temperature", V::zero_float()));
        if let Self::Reasoning = self {
            fields.push((
                "chat_template_kwargs",
                V::object(vec![("enable_thinking", V::boolean(true))]),
            ));
        }
        V::object(fields)
    }
}

fn run_smoke<V: SmokeValue, R: SmokeValue>(
    constants: &Constants<V>,
    model: &V,
    candidate: &V,
    mocks: &R,
    mut post: impl FnMut(&V) -> Result<R, Raised>,
) -> Result<R, Raised> {
    let caps = candidate
        .member("model_capabilities")?
        .filter(|value| value.truthy());
    let wants = |key| -> Result<bool, Raised> {
        match caps {
            Some(caps) => Ok(caps.member(key)?.is_some_and(V::truthy)),
            None => Ok(false),
        }
    };
    let want_tool = wants("tool_call")?;
    let want_reasoning = wants("reasoning")?;
    let mut evidence = Vec::new();
    let mut check = |kind: Check| {
        let response = if mocks.is_null() {
            post(&kind.payload(constants, model, want_reasoning))?
        } else {
            mocks
                .member(kind.key())?
                .cloned()
                .unwrap_or_else(|| R::object(Vec::new()))
        };
        let passed = kind.passes(first_choice_of(&response));
        evidence.push((kind.key(), response));
        Ok::<_, Raised>(passed)
    };

    let completion_ok = check(Check::Completion)?;
    let reasoning_ok = want_reasoning
        .then(|| check(Check::Reasoning))
        .transpose()?;
    let tool_call_ok = want_tool.then(|| check(Check::ToolCall)).transpose()?;
    let passed = completion_ok && tool_call_ok != Some(false) && reasoning_ok != Some(false);
    let flag = |value: Option<bool>| value.map_or_else(R::null, R::boolean);
    Ok(R::object(vec![
        ("completion_ok", R::boolean(completion_ok)),
        ("tool_call_ok", flag(tool_call_ok)),
        ("reasoning_ok", flag(reasoning_ok)),
        ("passed", R::boolean(passed)),
        ("evidence", R::object(evidence)),
    ]))
}

/// Run the selected smoke checks in completion, reasoning and tool-call order.
/// A null mock response selects HTTP, while an object supplies local responses.
pub fn smoke(
    observer: &mut dyn Observe,
    base_url: &PyStr,
    served_model_name: &Value,
    candidate: &Value,
    timeout: f64,
    mock_responses: &Value,
) -> Result<Value, Raised> {
    run_smoke(
        &Constants::native(),
        served_model_name,
        candidate,
        mock_responses,
        |payload| exchange(observer, base_url, payload, &PyValue::Float(timeout)),
    )
}

pub(crate) struct SmokeInputs<'a> {
    pub base_url: &'a PyStr,
    pub model: ModelValue<'a>,
    pub candidate: ModelValue<'a>,
    pub mocks: ModelValue<'a>,
    pub timeout: f64,
}

pub(crate) fn smoke_model(
    observer: &mut dyn Observe,
    inputs: SmokeInputs<'_>,
) -> Result<ModelJson, Raised> {
    let SmokeInputs { base_url: base, model, candidate, mocks, timeout } = inputs;
    let timeout = PyValue::Float(timeout);
    match (model, candidate, mocks) {
        (ModelValue::Native(model), ModelValue::Native(candidate), ModelValue::Native(mocks)) => {
            if mocks.is_null() {
                // HTTP evidence can contain values outside native JSON, even with native inputs.
                run_smoke(
                    &Constants::native(),
                    model,
                    candidate,
                    &PyValue::None,
                    |payload| exchange(observer, base, payload, &timeout),
                )
                .map(ModelJson::from_exact)
            } else {
                run_smoke(&Constants::native(), model, candidate, mocks, |payload| {
                    exchange(observer, base, payload, &timeout)
                })
                .map(ModelJson::Native)
            }
        }
        _ => run_smoke(
            &Constants::canonical(),
            &model.to_legacy(),
            &candidate.to_legacy(),
            &mocks.to_legacy(),
            |payload| exchange(observer, base, payload, &timeout),
        )
        .map(ModelJson::from_exact),
    }
}

pub(crate) fn smoke_legacy(
    observer: &mut dyn Observe,
    constants: &Constants,
    base_url: &PyValue,
    served_model_name: &PyValue,
    candidate: &PyValue,
    timeout: &PyValue,
    mock_responses: &PyValue,
) -> Result<PyValue, Raised> {
    run_smoke(
        constants,
        served_model_name,
        candidate,
        mock_responses,
        |payload| post_chat(observer, base_url, payload, timeout),
    )
}

// ── binding ──────────────────────────────────────────────────────────────────────────────────────

/// The six operations.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Function {
    PostChat,
    FirstChoice,
    CheckCompletion,
    CheckReasoning,
    CheckToolCall,
    Smoke,
}

fn sixty() -> PyValue {
    PyValue::Float(60.0)
}

fn none_value() -> PyValue {
    PyValue::None
}

const POST_CHAT: &[Param] = &[
    required("base_url"),
    required("payload"),
    optional("timeout", sixty),
];
const FIRST_CHOICE: &[Param] = &[required("resp")];
const CHOICE: &[Param] = &[required("choice")];
const SMOKE: &[Param] = &[
    required("base_url"),
    required("served_model_name"),
    required("candidate"),
    optional("timeout", sixty),
    optional("mock_responses", none_value),
];

impl Function {
    pub fn named(name: &str) -> Option<Function> {
        Some(match name {
            "_post_chat" => Function::PostChat,
            "_first_choice" => Function::FirstChoice,
            "_check_completion" => Function::CheckCompletion,
            "_check_reasoning" => Function::CheckReasoning,
            "_check_tool_call" => Function::CheckToolCall,
            "smoke" => Function::Smoke,
            _ => return None,
        })
    }

    fn signature(self) -> Signature {
        let (name, params) = match self {
            Function::PostChat => ("_post_chat", POST_CHAT),
            Function::FirstChoice => ("_first_choice", FIRST_CHOICE),
            Function::CheckCompletion => ("_check_completion", CHOICE),
            Function::CheckReasoning => ("_check_reasoning", CHOICE),
            Function::CheckToolCall => ("_check_tool_call", CHOICE),
            Function::Smoke => ("smoke", SMOKE),
        };
        Signature {
            name,
            params,
            rest: false,
        }
    }
}

/// Binds the arguments as Python does and runs the function; the exception is kept whole (class, module, message).
pub fn call(
    function: Function,
    observer: &mut dyn Observe,
    constants: &Constants,
    args: &[PyValue],
    kwargs: &PyDict,
) -> Result<PyValue, Raised> {
    let signature = function.signature();
    let bound = signature.bind(args, kwargs).map_err(failure)?;
    match function {
        Function::PostChat => post_chat(observer, &bound[0], &bound[1], &bound[2]),
        Function::FirstChoice => Ok(first_choice(&bound[0])),
        Function::CheckCompletion => Ok(PyValue::Bool(check_completion(&bound[0]))),
        Function::CheckReasoning => Ok(PyValue::Bool(check_reasoning(&bound[0]))),
        Function::CheckToolCall => Ok(PyValue::Bool(check_tool_call(&bound[0]))),
        Function::Smoke => smoke_legacy(
            observer, constants, &bound[0], &bound[1], &bound[2], &bound[3], &bound[4],
        ),
    }
}
