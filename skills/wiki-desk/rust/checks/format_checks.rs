use agent_runtime_support::{
    serde_json::{self, json, Value},
    yaml,
};
use std::{fs::File, io::Write};
use wiki_desk::{contract, doc_naming as names, frontmatter as fm, okf, Object};

const VALID: &str = include_str!("../../checks/fixtures/contract/valid.json");
const EXAMPLE: &str = include_str!("../../assets/project-contract.example.json");
const PROJECT: &str = include_str!("../../assets/project-contract.json");

fn string(value: &Value) -> &str {
    value.as_str().expect("fixture string")
}

fn result<T: serde::Serialize>(value: Result<T, String>) -> Value {
    match value {
        Ok(value) => json!({"value": value}),
        Err(error) => json!({"error": error}),
    }
}

fn naming<T: serde::Serialize>(value: Result<T, names::NamingError>) -> Value {
    match value {
        Ok(value) => json!({"value": value}),
        Err(error) if error.name() == "Error" => json!({"error": error.to_string()}),
        Err(error) => json!({"error": error.to_string(), "name": error.name()}),
    }
}

fn location(text: &str) -> Value {
    match fm::locate(text) {
        fm::Located::None => json!({"kind": "none", "bodyStartLine": 1}),
        fm::Located::Unclosed => json!({"kind": "unclosed", "bodyStartLine": 1}),
        fm::Located::Found {
            raw,
            body_start_line,
        } => {
            json!({"kind": "found", "raw": raw, "bodyStartLine": body_start_line})
        }
    }
}

fn frontmatter(text: &str) -> Value {
    match fm::split_frontmatter(text) {
        fm::Frontmatter::None => json!({"kind": "none", "bodyStartLine": 1}),
        fm::Frontmatter::Error {
            raw,
            error,
            body_start_line,
        } => {
            json!({"kind": "error", "raw": raw, "error": error, "bodyStartLine": body_start_line})
        }
        fm::Frontmatter::Ok {
            raw,
            data,
            body_start_line,
        } => {
            json!({"kind": "ok", "raw": raw, "data": data, "bodyStartLine": body_start_line})
        }
    }
}

fn contract_fixture(args: &Value) -> Result<Value, String> {
    let source = match string(&args[0]) {
        "checks/fixtures/contract/valid.json" => VALID,
        "assets/project-contract.example.json" => EXAMPLE,
        "assets/project-contract.json" => PROJECT,
        file => panic!("unexpected contract fixture {file}"),
    };
    let Some(change) = args[1].as_array() else {
        return contract::parse_contract(source.as_bytes());
    };
    let mut value: Value = serde_json::from_str(source).unwrap();
    let mut keys: Vec<_> = string(&change[0]).split('.').collect();
    let field = keys.pop().unwrap();
    let mut target = &mut value;
    for key in keys {
        target = if let Ok(index) = key.parse::<usize>() {
            &mut target[index]
        } else {
            &mut target[key]
        };
    }
    if let Some(replacement) = change.get(1) {
        target[field] = replacement.clone();
    } else {
        target.as_object_mut().unwrap().shift_remove(field);
    }
    contract::validate_contract(value)
}

fn eval(op: &str, args: &Value) -> Value {
    let text = || string(&args[0]);
    let ext = |at: usize, default| args[at].as_str().unwrap_or(default);
    let occupied = |at: usize| {
        args[at]
            .as_array()
            .into_iter()
            .flatten()
            .map(string)
            .collect::<Vec<_>>()
    };
    let error_or_data = |raw: &str| match fm::try_parse_yaml(raw) {
        Ok(data) => json!({"data": data}),
        Err(error) => json!({"error": error}),
    };
    match op {
        "locate" => result(Ok(location(text()))),
        "splitFrontmatter" => result(Ok(frontmatter(text()))),
        "bodyText" => result(Ok(fm::body_text(text(), &fm::split_frontmatter(text())))),
        "parseYaml" => result(fm::parse_yaml(text())),
        "tryParseYaml" => result(Ok(error_or_data(text()))),
        "resolvePlain" => result(Ok(fm::resolve_plain(text()))),
        "emitYaml" => result(Ok(fm::emit_yaml(args[0].as_object().unwrap()))),
        "validateTopic" => naming(names::validate_topic(&args[0]).map(|_| ())),
        "isDatedDocBasename" => result(Ok(names::is_dated_doc_basename(text(), string(&args[1])))),
        "kstTokens" => result(Ok(names::kst_tokens(&args[0]))),
        "datedDocBasename" => naming(names::dated_doc_basename(
            text(),
            &args[1],
            &args[2],
            &occupied(3),
            ext(4, "md"),
        )),
        "simlogDirname" => naming(names::simlog_dirname(&args[0], &args[1], &occupied(2))),
        "reportBasename" => naming(names::report_basename(&args[0], ext(1, "html"))),
        "patterns" => result(Ok(names::patterns())),
        "contract" => result(contract_fixture(args)),
        "checkConcept" => result(Ok(okf::check_concept(text(), string(&args[1])))),
        "roundTrip" => result(okf::round_trip(text())),
        "trust" => result(fm::parse_yaml(text()).map(|data| okf::trust_tier(&data))),
        "parsedCard" => result(okf::parse_card(text(), string(&args[1]))),
        "rerender" => result(
            okf::parse_card(text(), string(&args[1])).and_then(|card| okf::render_card(&card)),
        ),
        "card" => {
            let contract = contract::parse_contract(VALID.as_bytes()).unwrap();
            let authority = serde_json::from_value(contract["authority_rules"][0].clone()).unwrap();
            result(
                okf::build_card(
                    string(&args[1]),
                    "fixture-source-marker",
                    &fm::split_frontmatter(text()),
                    &contract,
                    authority,
                    "2026-10-14T00:00:00Z",
                    args[2].as_str(),
                )
                .and_then(|card| okf::render_card(&card)),
            )
        }
        _ => panic!("unexpected fixture operation {op}"),
    }
}

fn equivalent(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(a), Value::Number(b)) => a.as_f64() == b.as_f64(),
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| equivalent(a, b))
        }
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len()
                && a.iter()
                    .all(|(key, a)| b.get(key).is_some_and(|b| equivalent(a, b)))
        }
        _ => a == b,
    }
}

#[test]
fn shared_formats_and_names() {
    let mut export = std::env::var_os("WIKI_PARITY_OUTPUT").map(|path| File::create(path).unwrap());
    let mut cases = 0;
    for line in include_str!("../../checks/fixtures/formats.jsonl").lines() {
        let fixture: Value = serde_json::from_str(line).unwrap();
        let actual = eval(string(&fixture["op"]), &fixture["args"]);
        assert!(
            equivalent(&actual, &fixture["want"]),
            "case {} {} / {}\nactual {actual}\nexpected {}",
            cases + 1,
            fixture["case"],
            fixture["op"],
            fixture["want"]
        );
        if let Some(file) = &mut export {
            writeln!(file, "{actual}").unwrap();
        }
        cases += 1;
    }
    assert!(cases >= 150);
}

#[test]
fn emitted_yaml_keeps_ambiguous_scalars_as_strings_in_the_shared_yaml_reader() {
    let data = json!({"1e3": "null", "yes": "On", "<<": "=", "time": "2026-10-14T00:00:00Z", "note": "p\u{85}q\u{2028}r\u{2029}s"});
    let bytes = fm::emit_yaml(data.as_object().unwrap());
    assert_eq!(yaml::from_str(&bytes).unwrap(), data);
    assert_eq!(fm::emit_yaml(&Object::new()), "");
}
