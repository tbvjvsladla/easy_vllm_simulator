//! Native wire binding controls using the CPython 3.12.3 expectations in the original cases.

use agent_runtime_support::json::call::{
    optional, required, Argument, ErrorKind, Param, Signature,
};
use agent_runtime_support::json::wire::{self, Array, Document, Fields};
use agent_runtime_support::serde_json::{json, Value};

fn none() -> Value {
    Value::Null
}

fn single() -> Value {
    json!("single")
}

fn flag() -> Value {
    json!(false)
}

fn two_default() -> Value {
    json!(2)
}

static ONE: Signature = Signature {
    name: "one",
    params: &[required("a")],
    rest: false,
};

static TWO: Signature = Signature {
    name: "two",
    params: &[
        required("a"),
        optional("b", two_default),
        optional("c", none),
    ],
    rest: false,
};

static GENERATE: Signature = Signature {
    name: "generate",
    params: &[
        required("parsed"),
        required("recipe"),
        required("name"),
        required("repo_root"),
        required("port"),
        required("served_model_name"),
        optional("force", flag),
        optional("topology", single),
        optional("vllm_version", none),
        optional("build_dockerfile", none),
        optional("image", none),
    ],
    rest: false,
};

static EXTRA: Signature = Signature {
    name: "recipe_from_candidate",
    params: &[required("candidate")],
    rest: true,
};

fn array<'a>(doc: &'a Document<'a>) -> Array<'a> {
    doc.root().as_array().unwrap()
}

fn fields<'a>(doc: &'a Document<'a>) -> Fields<'a> {
    doc.root().as_object().unwrap()
}

fn error_of(signature: &Signature, args: &str, kwargs: &str) -> String {
    let args = wire::from_str(args).unwrap();
    let kwargs = wire::from_str(kwargs).unwrap();
    signature
        .bind(array(&args), fields(&kwargs))
        .unwrap_err()
        .to_string()
}

fn supplied(arg: Option<Argument<'_>>) -> &[u8] {
    let Some(Argument::Supplied(value)) = arg else {
        panic!("expected a supplied argument");
    };
    value.raw()
}

fn default(arg: Option<Argument<'_>>) -> &Value {
    let Some(Argument::Default(value)) = arg else {
        panic!("expected an argument default");
    };
    value
}

#[test]
fn wire_borrowed_values_and_defaults() {
    let args = wire::from_str("[10]").unwrap();
    let kwargs = wire::from_str(r#"{"c":30}"#).unwrap();
    let bound = TWO.bind(array(&args), fields(&kwargs)).unwrap();
    let first = supplied(bound.get(0));
    assert_eq!(first, b"10");
    assert_eq!(default(bound.get(1)), &json!(2));
    assert_eq!(supplied(bound.get(2)), b"30");
    assert!(bound.is_supplied(0) && !bound.is_supplied(1) && bound.is_supplied(2));
    assert!(std::ptr::eq(first, array(&args).get(0).unwrap().raw()));

    let args = wire::from_str("[1,2,null]").unwrap();
    let bound = TWO.bind(array(&args), Fields::default()).unwrap();
    assert!(bound.is_supplied(2));
    assert_eq!(supplied(bound.get(0)), b"1");
    assert_eq!(supplied(bound.get(1)), b"2");
    assert_eq!(supplied(bound.get(2)), b"null");
}

#[test]
fn wire_eleven_parameters_with_five_trailing_defaults() {
    let args = wire::from_str(r#"["p","r","n","root",8080,"s"]"#).unwrap();
    let kwargs = wire::from_str(r#"{"image":"img","force":1}"#).unwrap();
    let bound = GENERATE.bind(array(&args), fields(&kwargs)).unwrap();
    assert_eq!(supplied(bound.get(6)), b"1");
    assert_eq!(default(bound.get(7)), &json!("single"));
    assert_eq!(default(bound.get(8)), &Value::Null);
    assert_eq!(default(bound.get(9)), &Value::Null);
    assert_eq!(supplied(bound.get(10)), br#""img""#);
    assert_eq!(supplied(bound.get(4)), b"8080");
    let bound = GENERATE.bind(array(&args), Fields::default()).unwrap();
    assert_eq!(default(bound.get(6)), &Value::Bool(false));
    assert_eq!(default(bound.get(10)), &Value::Null);
}

#[test]
fn wire_bind_failure_precedence() {
    for (signature, args, kwargs, expected) in [
        (&ONE, "[]", "{}", "one() missing 1 required positional argument: 'a'"),
        (&GENERATE, "[]", "{}", "generate() missing 6 required positional arguments: 'parsed', 'recipe', 'name', 'repo_root', 'port', and 'served_model_name'"),
        (&GENERATE, "[1,2]", "{}", "generate() missing 4 required positional arguments: 'name', 'repo_root', 'port', and 'served_model_name'"),
        (&GENERATE, "[1,2,3,4]", "{}", "generate() missing 2 required positional arguments: 'port' and 'served_model_name'"),
        (&TWO, "[]", "{}", "two() missing 1 required positional argument: 'a'"),
        (&ONE, "[1,2]", "{}", "one() takes 1 positional argument but 2 were given"),
        (&TWO, "[1,2,3,4]", "{}", "two() takes from 1 to 3 positional arguments but 4 were given"),
        (&GENERATE, "[0,0,0,0,0,0,0,0,0,0,0,0]", "{}", "generate() takes from 6 to 11 positional arguments but 12 were given"),
        (&ONE, "[1]", r#"{"a":2}"#, "one() got multiple values for argument 'a'"),
        (&ONE, "[1]", r#"{"z":2}"#, "one() got an unexpected keyword argument 'z'"),
        (&ONE, "[1,2]", r#"{"z":2}"#, "one() got an unexpected keyword argument 'z'"),
        (&TWO, "[]", r#"{"z":2}"#, "two() got an unexpected keyword argument 'z'"),
        (&TWO, "[1]", r#"{"z":1,"a":2}"#, "two() got an unexpected keyword argument 'z'"),
        (&TWO, "[1]", r#"{"a":1,"z":2}"#, "two() got multiple values for argument 'a'"),
        (&ONE, "[]", r#"{"a b":null}"#, "one() got an unexpected keyword argument 'a b'"),
    ] {
        assert_eq!(error_of(signature, args, kwargs), expected);
    }
    let args = wire::from_str("[1,2]").unwrap();
    assert!(matches!(
        ONE.bind(array(&args), Fields::default()).unwrap_err().kind,
        ErrorKind::TooManyPositionals {
            required: 1,
            total: 1,
            given: 2
        }
    ));
}

#[test]
fn wire_rest_keeps_keyword_order() {
    let args = wire::from_str(r#"["candidate"]"#).unwrap();
    let kwargs = wire::from_str(r#"{"zeta":1,"alpha":2}"#).unwrap();
    let bound = EXTRA.bind(array(&args), fields(&kwargs)).unwrap();
    let rest: Vec<_> = bound
        .rest()
        .iter()
        .map(|(k, v)| (k.as_str().unwrap(), v.raw()))
        .collect();
    assert_eq!(
        rest,
        [("zeta", b"1".as_slice()), ("alpha", b"2".as_slice())]
    );

    let named = wire::from_str(r#"{"candidate":9,"other":1}"#).unwrap();
    let bound = EXTRA.bind(Array::default(), fields(&named)).unwrap();
    assert_eq!(supplied(bound.get(0)), b"9");
    assert_eq!(bound.rest().len(), 1);
    assert_eq!(
        error_of(&EXTRA, r#"["candidate"]"#, r#"{"candidate":1}"#),
        "recipe_from_candidate() got multiple values for argument 'candidate'"
    );
    assert_eq!(
        error_of(&EXTRA, "[]", "{}"),
        "recipe_from_candidate() missing 1 required positional argument: 'candidate'"
    );
    assert_eq!(
        error_of(&EXTRA, "[1,2]", "{}"),
        "recipe_from_candidate() takes 1 positional argument but 2 were given"
    );
}

#[test]
fn wire_static_parameter_table() {
    const TABLE: [Param; 2] = [required("x"), optional("y", none)];
    assert_eq!(TABLE[0].name, "x");
    assert!(TABLE[1].default.is_some());
}

#[test]
fn wire_unexpected_keyword_raw_text() {
    for (key, expected) in [
        (r#""q'uote""#, "q'uote"),
        (r#""a\nb""#, "a\nb"),
        (r#""한글""#, "한글"),
        (r#""back\\slash""#, "back\\slash"),
        (r#""dq\"x""#, "dq\"x"),
        (r#""tab\there""#, "tab\there"),
        (r#""'""#, "'"),
        (r#""""#, ""),
    ] {
        let kwargs = format!("{{{key}:1}}");
        assert_eq!(
            error_of(&ONE, "[]", &kwargs),
            format!("one() got an unexpected keyword argument '{expected}'")
        );
    }

    let kwargs = wire::from_str(r#"{"\udcff":1}"#).unwrap();
    let failure = ONE.bind(Array::default(), fields(&kwargs)).unwrap_err();
    assert!(matches!(failure.kind, ErrorKind::UnexpectedKeyword(_)));
    let mut expected: Vec<_> = "one() got an unexpected keyword argument '"
        .chars()
        .map(u32::from)
        .collect();
    expected.extend([0xDCFF, u32::from('\'')]);
    assert_eq!(failure.message_points(), expected);
}
