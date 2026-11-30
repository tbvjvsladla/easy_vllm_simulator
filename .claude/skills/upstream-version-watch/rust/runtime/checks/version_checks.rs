//! Checks of the ported `resolve_torch_pin.norm_prefix` / `pick_bound` (R35 stage A): every one of the 220 saved original results (typed value, origin of an
//! original-input return, exception chain with constructor arguments, arguments after the call, streams) through the public service, the
//! source-derived behaviours the corpus does not name, and the normal program.
//!
//! The saved controls are read through the environment variable `R35_REFERENCE` (the directory that holds `api-001` ... `api-220`); the production
//! code contains no path, label or expected value. These checks start no benchmark and no Python.

use upstream_runtime::tagged::read as loads;
use agent_runtime_support::text::CodePointString as PyStr;
use upstream_runtime::tagged::{ArgumentMap, Argument};
use upstream_runtime::tagged::same_argument;
use std::path::PathBuf;
use upstream_runtime::torch_pin::{norm_prefix, pick_bound};
use upstream_runtime::version_api::answer;

fn reference() -> PathBuf {
    PathBuf::from(
        std::env::var("R35_REFERENCE")
            .expect("R35_REFERENCE must name the saved reference directory (api-001 ... api-220)"),
    )
}

fn read(path: PathBuf) -> Argument {
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    loads(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn dict(value: &Argument) -> &ArgumentMap {
    match value {
        Argument::Dict(map) => map,
        other => panic!("not an object: {}", other.repr()),
    }
}

fn text_of(value: &Argument) -> String {
    match value {
        Argument::Str(text) => text.to_utf8().expect("text"),
        other => panic!("not text: {}", other.repr()),
    }
}

fn list(value: &Argument) -> &[Argument] {
    match value {
        Argument::List(items) => items,
        other => panic!("not an array: {}", other.repr()),
    }
}

fn index_of(value: &Argument) -> usize {
    match value {
        Argument::Int(number) => usize::try_from(number.clone()).expect("index"),
        other => panic!("not an index: {}", other.repr()),
    }
}

/// The node of a DTO (`["list"|"tuple", [..]]`, `["dict", [[k, v], ..]]`) one step of a saved path leads to.
fn step_into<'a>(node: &'a mut Argument, kind: &str, at: usize) -> &'a mut Argument {
    let Argument::List(parts) = node else {
        panic!("a DTO is an array")
    };
    let Argument::List(members) = &mut parts[1] else {
        panic!("a DTO holds an array")
    };
    match kind {
        "item" => &mut members[at],
        "key" | "value" => {
            let Argument::List(pair) = &mut members[at] else {
                panic!("a dict entry is a pair")
            };
            &mut pair[usize::from(kind == "value")]
        }
        other => panic!("unknown step {other}"),
    }
}

type Path = Vec<(String, Option<usize>)>;

fn steps_of(path: &Argument) -> Path {
    list(path)
        .iter()
        .map(|step| {
            let step = list(step);
            (text_of(&step[0]), step.get(1).map(index_of))
        })
        .collect()
}

/// Gives every saved set argument its 3-tag input form: the order the original observed (its `set_item i` input nodes) as a permutation of the
/// sorted members. Nothing is re-sorted: the order comes from the saved input graph.
fn with_observed_set_order(args: &mut Argument, kwargs: &mut Argument, nodes: &[Argument]) {
    let sets: Vec<Path> = nodes
        .iter()
        .filter_map(|node| {
            let node = dict(node);
            let Argument::List(value) = node.get("value").expect("value") else {
                return None;
            };
            (text_of(&value[0]) == "set" && value.len() == 2)
                .then(|| steps_of(node.get("path").expect("path")))
        })
        .collect();
    for path in sets {
        let members: Vec<String> = {
            let node = nodes
                .iter()
                .find(|node| steps_of(dict(node).get("path").unwrap()) == path)
                .unwrap();
            let Argument::List(parts) = dict(node).get("value").unwrap() else {
                unreachable!()
            };
            list(&parts[1])
                .iter()
                .map(|m| m.dumps_ascii_tight().expect("JSON"))
                .collect()
        };
        let mut observed: Vec<(usize, usize)> = Vec::new();
        for node in nodes {
            let steps = steps_of(dict(node).get("path").unwrap());
            if steps.len() == path.len() + 1
                && steps[..path.len()] == path[..]
                && steps[path.len()].0 == "set_item"
            {
                let at = steps[path.len()].1.unwrap();
                let shown = dict(node)
                    .get("value")
                    .unwrap()
                    .dumps_ascii_tight()
                    .unwrap();
                let member = members.iter().position(|m| *m == shown).expect("a member");
                observed.push((at, member));
            }
        }
        observed.sort();
        let order = Argument::List(observed.iter().map(|&(_, m)| Argument::int(m)).collect());
        let root = if path[0].0 == "args" {
            &mut *args
        } else {
            &mut *kwargs
        };
        let mut node = root;
        for (kind, at) in &path[1..] {
            node = step_into(node, kind, at.unwrap());
        }
        let Argument::List(parts) = node else {
            unreachable!()
        };
        parts.push(order);
    }
}

struct Saved {
    id: String,
    function: String,
    args: Argument,
    kwargs: Argument,
    original: Argument,
}

fn saved(number: usize) -> Saved {
    let dir = reference().join(format!("api-{number:03}"));
    let request = read(dir.join("request.json"));
    let original = read(dir.join("original.json"));
    let request = dict(&request);
    let mut args = request.get("args_dto").expect("args").clone();
    let mut kwargs = request.get("kwargs_dto").expect("kwargs").clone();
    with_observed_set_order(
        &mut args,
        &mut kwargs,
        list(dict(&original).get("input_nodes").expect("nodes")),
    );
    Saved {
        id: text_of(request.get("id").unwrap()),
        function: text_of(request.get("function").unwrap()),
        args,
        kwargs,
        original,
    }
}

fn request_line(case: &Saved) -> PyStr {
    let mut row = ArgumentMap::new();
    row.set("id", Argument::str(&case.id));
    row.set(
        "operation",
        Argument::str(&format!("resolve_torch_pin.{}", case.function)),
    );
    row.set("args_dto", case.args.clone());
    row.set("kwargs_dto", case.kwargs.clone());
    Argument::Dict(row).dumps_unicode().expect("a request line")
}

fn differences(case: &Saved, got: &Argument) -> Vec<String> {
    let original = dict(&case.original);
    let got = dict(got);
    let mut problems = Vec::new();
    let mut check = |what: &str, want: &Argument, have: Option<&Argument>| match have {
        Some(have) if same_argument(want, have) => {}
        Some(have) => problems.push(format!(
            "{}: {what}: want {} got {}",
            case.id,
            want.repr().chars().take(200).collect::<String>(),
            have.repr().chars().take(200).collect::<String>()
        )),
        None => problems.push(format!("{}: {what}: missing", case.id)),
    };
    check("id", &Argument::str(&case.id), got.get("id"));
    check("kind", original.get("kind").unwrap(), got.get("kind"));
    if text_of(original.get("kind").unwrap()) == "value" {
        check("value", original.get("value").unwrap(), got.get("value"));
        let aliases = list(original.get("return_aliases").unwrap());
        assert!(
            aliases.len() <= 1,
            "{}: more than one alias is not modelled",
            case.id
        );
        let want = aliases.first().cloned().unwrap_or(Argument::None);
        check("input_ref", &want, got.get("input_ref"));
    } else {
        for key in ["type", "module", "message", "exception_chain"] {
            check(key, original.get(key).unwrap(), got.get(key));
        }
    }
    check("stdout", original.get("stdout").unwrap(), got.get("stdout"));
    check("stderr", original.get("stderr").unwrap(), got.get("stderr"));
    let after = dict(original.get("after").unwrap());
    check(
        "args_after",
        after.get("args").unwrap(),
        got.get("args_after"),
    );
    check(
        "kwargs_after",
        after.get("kwargs").unwrap(),
        got.get("kwargs_after"),
    );
    problems
}

fn all_or_fail(problems: Vec<String>) {
    assert!(
        problems.is_empty(),
        "{} differences, first ones:\n{}",
        problems.len(),
        problems
            .iter()
            .take(12)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
}

mod saved_cases {
    use super::*;

    #[test]
    fn the_220_saved_original_results_agree_through_the_public_service() {
        let mut problems = Vec::new();
        for number in 1..=220 {
            let case = saved(number);
            let got = Argument::from(answer(&request_line(&case)));
            problems.extend(differences(&case, &got));
        }
        all_or_fail(problems);
    }

    #[test]
    fn the_saved_corpus_has_the_scope_that_was_frozen() {
        let (mut norm, mut pick) = (0, 0);
        for number in 1..=220 {
            match saved(number).function.as_str() {
                "norm_prefix" => norm += 1,
                "pick_bound" => pick += 1,
                other => panic!("{other}"),
            }
        }
        assert_eq!((norm, pick), (102, 118));
    }
}

mod source_contract {
    use super::*;

    fn text(value: &str) -> Argument {
        Argument::str(value)
    }

    fn norm(value: Argument) -> Result<Argument, String> {
        norm_prefix(&[value], &ArgumentMap::new())
            .map(|returned| returned.value)
            .map_err(|raised| raised.rows[0].message.to_utf8().unwrap_or_default())
    }

    fn bound(items: &[&str], newest: bool) -> String {
        let versions = Argument::List(items.iter().map(|item| text(item)).collect());
        match pick_bound(&[versions, Argument::Bool(newest)], &ArgumentMap::new()) {
            Ok(returned) => match returned.value {
                Argument::Str(shown) => shown.to_utf8().unwrap_or_default(),
                other => other.repr(),
            },
            Err(raised) => format!(
                "raised {}",
                raised.rows[0].message.to_utf8().unwrap_or_default()
            ),
        }
    }

    #[test]
    fn the_whole_release_is_kept_without_padding_truncation_or_leading_zeros() {
        for (given, want) in [
            ("1", "1"),
            ("1.0", "1.0"),
            ("1.0.0.0", "1.0.0.0"),
            ("007.010.0", "7.10.0"),
            ("2.11.0a0+a6c236b", "2.11.0"),
            ("v1!2.3.4.5.6.7.8.9", "2.3.4.5.6.7.8.9"),
        ] {
            assert!(
                same_argument(&norm(text(given)).unwrap().clone(), &text(want)),
                "{given}"
            );
        }
    }

    #[test]
    fn only_invalid_version_gives_the_original_back_and_everything_else_propagates() {
        assert!(same_argument(
            &norm(text("not a version")).unwrap(),
            &text("not a version")
        ));
        // ASCII digits only: an Arabic-Indic digit is not a digit of the pattern
        assert!(same_argument(
            &norm(text("\u{663}.1")).unwrap(),
            &text("\u{663}.1")
        ));
        // a non-text is the TypeError of the pattern's `search`
        assert_eq!(
            norm(Argument::int(3)).unwrap_err(),
            "expected string or bytes-like object, got 'int'"
        );
        assert_eq!(
            norm(Argument::Bytes(b"1.0".to_vec())).unwrap_err(),
            "cannot use a string pattern on a bytes-like object"
        );
    }

    #[test]
    fn re_ignorecase_letters_and_unicode_space_are_the_patterns_not_ascii_lowercase() {
        // `ſ` matches the `s` of `post` and `İ` the `i` of `preview`; neither is rewritten to the ordinary label
        assert!(same_argument(
            &norm(text("1.2.po\u{17f}t3")).unwrap(),
            &text("1.2")
        ));
        assert!(same_argument(
            &norm(text("1.2prev\u{130}ew4")).unwrap(),
            &text("1.2")
        ));
        assert!(same_argument(
            &norm(text("1.2+k\u{212a}\u{131}")).unwrap(),
            &text("1.2")
        ));
        // an unusual pre label is compared as text: `previ\u{307}ew` < `rc`, so this is below 1.0rc1 and above 1.0a1
        assert_eq!(
            bound(&["1.0rc1", "1.0prev\u{130}ew1", "1.0a1"], false),
            "1.0a1"
        );
        assert_eq!(
            bound(&["1.0rc1", "1.0prev\u{130}ew1", "1.0a1"], true),
            "1.0rc1"
        );
        assert_eq!(
            bound(&["1.0rc1", "1.0prev\u{130}ew1"], false),
            "1.0prev\u{130}ew1"
        );
        // a line feed is whitespace and anchors; NUL and a lone surrogate do not match
        assert!(same_argument(
            &norm(text(" \u{85}1.5\n")).unwrap(),
            &text("1.5")
        ));
        assert!(same_argument(
            &norm(text("1.5\u{0}")).unwrap(),
            &text("1.5\u{0}")
        ));
    }

    #[test]
    fn the_sort_is_the_stable_pep_440_order_and_the_raw_element_is_returned() {
        let ascending = [
            "1.0.dev1",
            "1.0a1",
            "1.0a2.dev1",
            "1.0a2",
            "1.0b1",
            "1.0rc1",
            "1.0",
            "1.0+abc",
            "1.0+abc.5",
            "1.0+5",
            "1.0.post1.dev1",
            "1.0.post1",
            "1!0.1",
        ];
        let mut shuffled = ascending.to_vec();
        shuffled.reverse();
        assert_eq!(bound(&shuffled, true), "1!0.1");
        assert_eq!(bound(&shuffled, false), "1.0.dev1");
        // equal versions keep the input order: the oldest is the first, the newest the LAST of the equal ones, and the raw spelling comes back
        assert_eq!(bound(&["1.0", "1.0.0", "01.00"], false), "1.0");
        assert_eq!(bound(&["1.0", "1.0.0", "01.00"], true), "01.00");
        // the first element that is not a version ends the sort and `versions[0]` comes back, whatever the others are
        assert_eq!(bound(&["2.0", "bad", "1.0"], true), "2.0");
        // a failing integer conversion is not InvalidVersion: no fallback
        let long = "9".repeat(4301);
        assert_eq!(bound(&["bad", &format!("1.{long}")], true), "bad");
        assert!(bound(&[&format!("1.{long}"), "bad"], true)
            .starts_with("raised Exceeds the limit (4300 digits)"));
    }
}

mod fixture_and_program {
    use super::*;
    use std::io::Write;

    #[test]
    fn the_normal_program_answers_jsonl_on_standard_input() {
        let case = saved(45);
        let mut line = request_line(&case).to_utf8().unwrap();
        line.push('\n');
        let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_upstream_version_api"))
            .arg("evaluate-jsonl")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .expect("the program starts");
        child
            .stdin
            .take()
            .unwrap()
            .write_all(line.as_bytes())
            .unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success());
        let record = loads(&String::from_utf8(output.stdout).unwrap()).unwrap();
        assert!(differences(&case, &record).is_empty());
        assert!(output.stderr.is_empty());
    }

    #[test]
    fn unknown_members_operations_and_modules_are_refused_with_request_errors() {
        let refused = |line: &str| {
            let row = Argument::from(answer(&PyStr::new(line)));
            let row = dict(&row);
            (
                text_of(row.get("kind").unwrap()),
                row.get("type").map(text_of),
            )
        };
        assert_eq!(
            refused(
                "{\"id\": 1, \"operation\": \"resolve_torch_pin.norm_prefix\", \"globals\": {}}"
            ),
            ("exception".to_string(), Some("RequestError".to_string()))
        );
        assert_eq!(
            refused("{\"id\": 1, \"operation\": \"resolve_torch_pin.main\"}"),
            ("exception".to_string(), Some("AttributeError".to_string()))
        );
        assert_eq!(
            refused("{\"id\": 1, \"operation\": \"other.norm_prefix\"}"),
            (
                "exception".to_string(),
                Some("ModuleNotFoundError".to_string())
            )
        );
    }
}
