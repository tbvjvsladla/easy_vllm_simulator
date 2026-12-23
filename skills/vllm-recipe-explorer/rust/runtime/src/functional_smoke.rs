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

use crate::error::{Error, ErrorKind};
use crate::escalation::Raised;
use crate::functional_http::{open, parse_url, OpenError};
use crate::model_dyn::{json_text, json_truthy};
use crate::model_files::decode_utf8;
use crate::model_files::{ModelJson, ModelValue};
use crate::operation_record::ObjectFields;
use crate::operation_record::{
    self, bind, integer, object, string, text as record_text, truthy, Layout, Members,
};
use agent_runtime_support::json::call::{optional, required, Param, Signature};
use agent_runtime_support::json::wire::Record;
use agent_runtime_support::serde_json::{self, Value};

pub const MODULE: &str = "functional_smoke";

/// What the checks observe of the HTTP steps; production observes nothing.
pub trait Observe {
    fn enabled(&self) -> bool {
        false
    }
    fn record_wire(&mut self, _name: &str, _fields: Vec<(&str, Record)>) {}
}

/// An observer that observes nothing.
pub struct Plain;

impl Observe for Plain {}

fn note(observer: &mut dyn Observe, name: &str, fields: Vec<(&str, Record)>) {
    if observer.enabled() {
        observer.record_wire(name, fields);
    }
}

// ── the module constants ─────────────────────────────────────────────────────────────────────────

/// The four module constants of the original, replaceable as values for one call.
#[derive(Clone, Debug)]
pub struct Constants<V = Record> {
    pub completion_prompt: V,
    pub reasoning_prompt: V,
    pub tool_prompt: V,
    pub weather_tool: V,
}

impl Constants {
    pub fn canonical() -> Constants {
        Self::with_weather(
            operation_record::parse_str(&String::from(WEATHER_TOOL)).expect("a fixed JSON text"),
        )
    }

    /// The constants as the module holds them, in the source's order.
    pub fn to_value(&self) -> Record {
        object([
            ("_COMPLETION_PROMPT", self.completion_prompt.clone()),
            ("_REASONING_PROMPT", self.reasoning_prompt.clone()),
            ("_TOOL_PROMPT", self.tool_prompt.clone()),
            ("_WEATHER_TOOL", self.weather_tool.clone()),
        ])
    }

    /// Replaces the constants named by this call.
    pub fn replace_from(&mut self, given: &Record) -> Result<(), String> {
        let Record::Object(members) = given else {
            return Err("globals must be an object".to_string());
        };
        for (name, value) in members {
            match name.as_str() {
                Some("_COMPLETION_PROMPT") => self.completion_prompt = value.clone(),
                Some("_REASONING_PROMPT") => self.reasoning_prompt = value.clone(),
                Some("_TOOL_PROMPT") => self.tool_prompt = value.clone(),
                Some("_WEATHER_TOOL") => self.weather_tool = value.clone(),
                _ => {
                    return Err(format!(
                        "globals member {} is not usable",
                        agent_runtime_support::repr_text::exact::repr_code_points(
                            name.code_points(),
                            0
                        )
                    ))
                }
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

fn failure(error: Error) -> Raised {
    Raised::from(error)
}

fn dump_error(error: Error) -> Raised {
    let message = error.message();
    let prefix = format!("{}: ", error.class());
    Raised::plain(
        error.class(),
        message.strip_prefix(&prefix).unwrap_or(&message),
    )
}

fn dict_of(pairs: Vec<(&str, Record)>) -> Record {
    let mut map = Members::new();
    for (key, value) in pairs {
        map.set(key, value);
    }
    Record::Object(map)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// `f"{type(e).__name__}: {e}"` of an exception.
fn shown(raised: &Raised) -> String {
    format!("{}: {}", raised.class(), raised.message)
}

fn read_events(observer: &mut dyn Observe, label: &str, outcome: &Result<Vec<u8>, Raised>) {
    if !observer.enabled() {
        return;
    }
    observer.record_wire(
        &format!("{label}_read"),
        vec![
            ("args", Record::Array(Vec::new())),
            ("kwargs", Record::Object(Members::new())),
        ],
    );
    match outcome {
        Ok(bytes) => observer.record_wire(
            &format!("{label}_read_return"),
            vec![("bytes_hex", string(&hex(bytes)))],
        ),
        Err(raised) => observer.record_wire(
            &format!("{label}_read_error"),
            vec![
                ("type", string(raised.class())),
                ("message", crate::operation_record::string(&raised.message)),
            ],
        ),
    }
}

// ── _post_chat ───────────────────────────────────────────────────────────────────────────────────

/// `_post_chat(base_url, payload, timeout)`: the value of the exchange, or the exception of building the request.
pub fn post_chat(
    observer: &mut dyn Observe,
    base_url: &Record,
    payload: &Record,
    timeout: &Record,
) -> Result<Record, Raised> {
    let Record::String(base) = base_url else {
        return Err(Raised::plain(
            "AttributeError",
            &format!(
                "'{}' object has no attribute 'rstrip'",
                base_url.type_name()
            ),
        ));
    };
    exchange(
        observer,
        &json_text(base).map_err(Raised::from)?,
        payload,
        timeout,
    )
}

fn exchange<V: SmokeValue, R: SmokeValue>(
    observer: &mut dyn Observe,
    base: &str,
    payload: &V,
    timeout: &Record,
) -> Result<R, Raised> {
    let url = format!("{}/v1/chat/completions", base.trim_end_matches('/'));
    let data = operation_record::render(&payload.wire_payload(), true, Layout::Compact)
        .map_err(dump_error)?
        .into_bytes();
    note(
        observer,
        "request_new",
        vec![
            ("url", crate::operation_record::string(&url)),
            ("data_hex", string(&hex(&data))),
            (
                "headers",
                dict_of(vec![("Content-Type", string("application/json"))]),
            ),
            ("method", string("POST")),
        ],
    );
    let request = match parse_url(&url) {
        Ok(request) => request,
        Err(raised) => {
            note(
                observer,
                "request_new_error",
                vec![
                    ("type", string(raised.class())),
                    ("message", crate::operation_record::string(&raised.message)),
                ],
            );
            return Err(raised);
        }
    };
    note(
        observer,
        "urlopen",
        vec![
            ("url", crate::operation_record::string(&request.full_url)),
            ("timeout", timeout.clone()),
        ],
    );
    match open(&request, &data, timeout) {
        Ok(mut reply) => {
            note(
                observer,
                "http_open",
                vec![("status", integer(reply.status))],
            );
            let read = reply.read_all();
            read_events(observer, "http", &read);
            let decoded =
                read.and_then(|bytes| decode_utf8(&bytes).map(str::to_owned).map_err(failure));
            note(observer, "http_close", Vec::new());
            match decoded.and_then(|text| R::decode_reply(&text)) {
                Ok(value) => Ok(value),
                Err(raised) => error_value::<R>(format!("exception: {}", shown(&raised))),
            }
        }
        Err(OpenError::Url { reason }) => {
            let mut message = String::from("<urlopen error ");
            message.push_str(&reason);
            message.push('>');
            note(
                observer,
                "urlopen_error",
                vec![
                    ("type", string("URLError")),
                    ("module", string("urllib.error")),
                    ("message", crate::operation_record::string(&message)),
                ],
            );
            let mut text = String::from("urlerror: ");
            text.push_str(&reason);
            error_value::<R>(text)
        }
        Err(OpenError::Status(mut reply)) => {
            let code = reply.status;
            let mut message = format!("HTTP Error {code}: ");
            message.push_str(&reply.reason);
            note(
                observer,
                "urlopen_error",
                vec![
                    ("type", string("HTTPError")),
                    ("module", string("urllib.error")),
                    ("message", crate::operation_record::string(&message)),
                    ("code", integer(code)),
                    ("reason", crate::operation_record::string(&reply.reason)),
                ],
            );
            let read = reply.read_all();
            read_events(observer, "http_error", &read);
            let detail = read
                .ok()
                .and_then(|bytes| decode_utf8(&bytes).ok().map(str::to_owned))
                .unwrap_or_default();
            let mut text = format!("http_{code}: ");
            text.push_str(&detail.chars().take(300).collect::<String>());
            error_value::<R>(text)
        }
        Err(OpenError::Other(raised)) => {
            note(
                observer,
                "urlopen_error",
                vec![
                    ("type", string(raised.class())),
                    ("module", string(&raised.module)),
                    ("message", crate::operation_record::string(&raised.message)),
                ],
            );
            error_value::<R>(format!("exception: {}", shown(&raised)))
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
    fn report_text(text: String) -> Result<Self, Raised>;
    fn is_null(&self) -> bool;
    fn truthy(&self) -> bool;
    fn is_object(&self) -> bool;
    fn items(&self) -> Option<&[Self]>;
    fn lookup(&self, key: &str) -> Option<&Self>;
    fn member(&self, key: &str) -> Result<Option<&Self>, Raised>;
    fn non_blank(&self) -> bool;
    fn is_text(&self, literal: &str) -> bool;
    fn wire_payload(&self) -> Record;
    /// The value as an `i64` when it is an integer.
    fn as_i64(&self) -> Option<i64>;
    fn decode_reply(text: &str) -> Result<Self, Raised>;
}

impl SmokeValue for Record {
    fn as_i64(&self) -> Option<i64> {
        match self {
            Record::Integer(digits) => digits.parse().ok(),
            _ => None,
        }
    }
    fn object(pairs: Vec<(&str, Self)>) -> Self {
        Self::Object(
            pairs
                .into_iter()
                .map(|(key, value)| (key.to_owned().into(), value))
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
        integer(n)
    }
    fn zero_float() -> Self {
        Self::Float(0.0)
    }
    fn text(value: &str) -> Self {
        string(value)
    }
    fn report_text(value: String) -> Result<Self, Raised> {
        Ok(Self::String(record_text(&value.to_owned().into())))
    }
    fn is_null(&self) -> bool {
        matches!(self, Self::Null)
    }
    fn truthy(&self) -> bool {
        truthy(self)
    }
    fn is_object(&self) -> bool {
        matches!(self, Self::Object(_))
    }
    fn items(&self) -> Option<&[Self]> {
        Record::items(self)
    }
    fn lookup(&self, key: &str) -> Option<&Self> {
        self.get(key)
    }
    fn member(&self, key: &str) -> Result<Option<&Self>, Raised> {
        if self.is_object() {
            Ok(self.get(key))
        } else {
            Err(Raised::plain(
                "AttributeError",
                &format!("'{}' object has no attribute 'get'", self.type_name()),
            ))
        }
    }
    fn non_blank(&self) -> bool {
        matches!(self, Self::String(value) if value.code_points().any(|point| !char::from_u32(point).is_some_and(char::is_whitespace)))
    }
    fn is_text(&self, literal: &str) -> bool {
        matches!(self, Self::String(value) if value.as_str() == Some(literal))
    }
    fn wire_payload(&self) -> Record {
        self.clone()
    }
    fn decode_reply(value: &str) -> Result<Self, Raised> {
        operation_record::parse_str(value).map_err(failure)
    }
}

impl SmokeValue for Value {
    fn as_i64(&self) -> Option<i64> {
        Value::as_i64(self)
    }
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
    fn report_text(text: String) -> Result<Self, Raised> {
        Ok(Self::String(text))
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
            .is_some_and(|text| text.chars().any(|c| !c.is_whitespace()))
    }
    fn is_text(&self, literal: &str) -> bool {
        self.as_str() == Some(literal)
    }
    fn wire_payload(&self) -> Record {
        Record::from(self.clone())
    }
    fn decode_reply(text: &str) -> Result<Self, Raised> {
        match crate::model_files::model_json_from_utf8(text.as_bytes()).map_err(failure)? {
            ModelJson::Native(value) => Ok(value),
            ModelJson::Wire(value) => operation_record::project(&value)
                .map_err(|error| failure(Error::new(ErrorKind::Value, error.to_string()))),
        }
    }
}

fn error_value<V: SmokeValue>(text: String) -> Result<V, Raised> {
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
pub fn first_choice(resp: &Record) -> Record {
    first_choice_of(resp)
        .cloned()
        .unwrap_or_else(|| Record::object(Vec::new()))
}

/// `_check_completion(choice)`.
pub fn check_completion(choice: &Record) -> bool {
    Check::Completion.passes(Some(choice))
}

/// `_check_reasoning(choice)`.
pub fn check_reasoning(choice: &Record) -> bool {
    Check::Reasoning.passes(Some(choice))
}

/// `_check_tool_call(choice)`.
pub fn check_tool_call(choice: &Record) -> bool {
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
        max_model_len: Option<i64>,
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
        // The request must fit the served context: cap at max_model_len minus the request text (its JSON bytes bound the prompt
        // tokens from above · plan_26120817 stage 2), never below one token.
        let max_tokens = match max_model_len {
            Some(limit) => {
                let request_bytes = operation_record::render_line(&V::object(fields.clone()).wire_payload())
                    .map_or(0, |text| text.len());
                let room = limit.saturating_sub(i64::try_from(request_bytes).unwrap_or(i64::MAX));
                max_tokens.min(room).max(1)
            }
            None => max_tokens,
        };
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
    let max_model_len = candidate
        .member("max_model_len")?
        .and_then(V::as_i64)
        .filter(|limit| *limit > 0);
    let want_tool = wants("tool_call")?;
    let want_reasoning = wants("reasoning")?;
    let mut evidence = Vec::new();
    let mut check = |kind: Check| {
        let response = if mocks.is_null() {
            post(&kind.payload(constants, model, want_reasoning, max_model_len))?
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
    base_url: &str,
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
        |payload| exchange(observer, base_url, payload, &Record::Float(timeout)),
    )
}

pub(crate) struct SmokeInputs<'a> {
    pub base_url: &'a str,
    pub model: ModelValue<'a>,
    pub candidate: ModelValue<'a>,
    pub mocks: ModelValue<'a>,
    pub timeout: f64,
}

pub(crate) fn smoke_model(
    observer: &mut dyn Observe,
    inputs: SmokeInputs<'_>,
) -> Result<ModelJson, Raised> {
    let SmokeInputs {
        base_url: base,
        model,
        candidate,
        mocks,
        timeout,
    } = inputs;
    let timeout = Record::Float(timeout);
    match (model, candidate, mocks) {
        (ModelValue::Native(model), ModelValue::Native(candidate), ModelValue::Native(mocks)) => {
            if mocks.is_null() {
                run_smoke(
                    &Constants::native(),
                    model,
                    candidate,
                    &Record::Null,
                    |payload| exchange(observer, base, payload, &timeout),
                )
                .map(ModelJson::Wire)
            } else {
                run_smoke(&Constants::native(), model, candidate, mocks, |payload| {
                    exchange(observer, base, payload, &timeout)
                })
                .map(ModelJson::Native)
            }
        }
        _ => run_smoke(
            &Constants::canonical(),
            &model.to_record(),
            &candidate.to_record(),
            &mocks.to_record(),
            |payload| exchange(observer, base, payload, &timeout),
        )
        .map(ModelJson::Wire),
    }
}

fn smoke_record(
    observer: &mut dyn Observe,
    constants: &Constants,
    base_url: &Record,
    served_model_name: &Record,
    candidate: &Record,
    timeout: &Record,
    mock_responses: &Record,
) -> Result<Record, Raised> {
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

fn sixty() -> Value {
    Value::from(60.0)
}

fn none_value() -> Value {
    Value::Null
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
    args: &[Record],
    kwargs: &Members,
) -> Result<Record, Raised> {
    let signature = function.signature();
    let bound = bind(&signature, args, kwargs).map_err(failure)?;
    match function {
        Function::PostChat => post_chat(observer, &bound[0], &bound[1], &bound[2]),
        Function::FirstChoice => Ok(first_choice(&bound[0])),
        Function::CheckCompletion => Ok(Record::Bool(check_completion(&bound[0]))),
        Function::CheckReasoning => Ok(Record::Bool(check_reasoning(&bound[0]))),
        Function::CheckToolCall => Ok(Record::Bool(check_tool_call(&bound[0]))),
        Function::Smoke => smoke_record(
            observer, constants, &bound[0], &bound[1], &bound[2], &bound[3], &bound[4],
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whitespace_only_completion_and_reasoning_are_blank() {
        let whitespace = " \u{a0}\u{3000} ";
        let choice = serde_json::json!({
            "message": {
                "content": whitespace,
                "reasoning_content": whitespace,
                "reasoning": "fallback text",
            }
        });

        assert!(!Check::Completion.passes(Some(&choice)));
        assert!(!Check::Reasoning.passes(Some(&choice)));

        let record = Record::from(choice);
        assert!(!check_completion(&record));
        assert!(!check_reasoning(&record));
    }

    #[test]
    fn the_smoke_request_fits_the_served_context() {
        let constants = Constants::canonical();
        let model = Record::from(serde_json::json!("m"));
        let tokens = |payload: Record| match payload {
            Record::Object(fields) => match fields.field("max_tokens") {
                Some(Record::Integer(n)) => n.parse::<i64>().unwrap(),
                other => panic!("{other:?}"),
            },
            other => panic!("{}", other.repr()),
        };
        // No served context known: the fixed budgets.
        assert_eq!(tokens(Check::Completion.payload(&constants, &model, true, None)), 4096);
        // A short context caps the reasoning completion below the context minus the request text, never below one token.
        let capped = tokens(Check::Completion.payload(&constants, &model, true, Some(1024)));
        assert!(capped < 1024 && capped >= 1, "{capped}");
        assert_eq!(tokens(Check::ToolCall.payload(&constants, &model, false, Some(8))), 1);
        assert_eq!(tokens(Check::ToolCall.payload(&constants, &model, false, Some(1_000_000))), 256);
    }
}
