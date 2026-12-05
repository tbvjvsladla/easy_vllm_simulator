//! Version normalization, ordering and the process JSONL entry point.


use upstream_runtime::tagged::read as loads;
use upstream_runtime::tagged::{Argument, ArgumentMap};
use upstream_runtime::tagged::same_argument;
use upstream_runtime::torch_pin::{norm_prefix, pick_bound};
use upstream_runtime::version_api::answer;

fn dict(value: &Argument) -> &ArgumentMap {
    match value {
        Argument::Dict(map) => map,
        other => panic!("not an object: {}", other.repr()),
    }
}

fn text_of(value: &Argument) -> String {
    match value {
        Argument::Str(text) => text.as_str().map(str::to_owned).expect("text"),
        other => panic!("not text: {}", other.repr()),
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
            .map_err(|raised| {
                raised.rows[0]
                    .message
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_default()
            })
    }

    fn bound(items: &[&str], newest: bool) -> String {
        let versions = Argument::List(items.iter().map(|item| text(item)).collect());
        match pick_bound(&[versions, Argument::Bool(newest)], &ArgumentMap::new()) {
            Ok(returned) => match returned.value {
                Argument::Str(shown) => shown.as_str().map(str::to_owned).unwrap_or_default(),
                other => other.repr(),
            },
            Err(raised) => format!(
                "raised {}",
                raised.rows[0]
                    .message
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_default()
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
        let line = concat!(
            r#"{"id":"prefix","operation":"resolve_torch_pin.norm_prefix","args_dto":["list",[["str","v2.11.4"]]]}"#,
            "\n",
        );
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
        let record = dict(&record);
        assert_eq!(text_of(record.get("kind").unwrap()), "value");
        assert_eq!(text_of(record.get("id").unwrap()), "prefix");
        assert_eq!(
            record.get("value"),
            Some(&Argument::List(vec![
                Argument::str("str"),
                Argument::str("2.11.4"),
            ]))
        );
        assert!(output.stderr.is_empty());
    }

    #[test]
    fn unknown_members_operations_and_modules_are_refused_with_request_errors() {
        let refused = |line: &str| {
            let row = Argument::from(answer(line.as_bytes()));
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
