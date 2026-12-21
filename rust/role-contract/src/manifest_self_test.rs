//! `manifest_contract --self-test`: the original's `_self_test()` (27 cases: the Flag gate, per-node `model_source`, the preloaded
//! asset path predicate and the TP derivation) translated over the native gate of this library. Each line is the original's
//! `PASS|FAIL <name> — <reason>`; the reasons are the native gate's own output, never a recorded answer.

use crate::manifest_gate::{
    evaluate_contract, manifest_tp_value, ManifestEvaluation, ManifestKey, EXIT_MISSING_FIELD,
    EXIT_NO_FLAG, EXIT_OK,
};
use agent_runtime_support::serde_json::{Map, Value};

fn d(pairs: Vec<(&str, Value)>) -> Value {
    Value::Object(
        pairs
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value))
            .collect(),
    )
}

fn s(text: &str) -> Value {
    Value::from(text)
}

fn i(number: i64) -> Value {
    Value::from(number)
}

fn with(base: &Value, pairs: Vec<(&str, Value)>) -> Value {
    let mut dict = base.as_object().cloned().unwrap_or_default();
    dict.extend(
        pairs
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value)),
    );
    Value::Object(dict)
}

fn without(base: &Value, drop: &str) -> Value {
    let mut dict = base.as_object().cloned().unwrap_or_else(Map::new);
    dict.shift_remove(drop);
    Value::Object(dict)
}

fn terra(pairs: Vec<(&str, Value)>) -> Value {
    d(pairs)
}

fn node(role: &str) -> Value {
    d(vec![("role", s(role))])
}

struct Cases {
    rows: Vec<(String, bool, String)>,
}

impl Cases {
    fn push(&mut self, name: &str, ok: bool, reason: String) {
        self.rows.push((name.to_string(), ok, reason));
    }

    fn chk(&mut self, name: &str, man: &Value, topology: &str, flag: bool, exit: i32) {
        match evaluate_contract(man, &Value::from(topology)) {
            Ok(r) => self.push(
                name,
                r.flag() == flag && r.exit_code() == exit,
                r.reason_text().to_owned(),
            ),
            Err(failure) => self.push(name, false, format!("{failure:?}")),
        }
    }

    fn eval_with(
        &mut self,
        name: &str,
        man: &Value,
        topology: &str,
        ok: impl Fn(&ManifestEvaluation<'_>) -> bool,
    ) {
        match evaluate_contract(man, &Value::from(topology)) {
            Ok(r) => {
                let reason = r.reason_text().to_owned();
                self.push(name, ok(&r), reason)
            }
            Err(failure) => self.push(name, false, format!("{failure:?}")),
        }
    }
}

fn warnings_mention(res: &ManifestEvaluation<'_>, needle: &str) -> bool {
    res.warnings()
        .is_some_and(|warnings| warnings.iter().any(|warning| warning.contains(needle)))
}

fn warning_count(res: &ManifestEvaluation<'_>) -> usize {
    res.warnings().map_or(0, <[String]>::len)
}

fn source_of<'a>(res: &'a ManifestEvaluation<'_>, role: &str) -> Option<&'a str> {
    res.sources()?.iter().find_map(|(key, mode)| {
        matches!(key, ManifestKey::Text(text) if text == role).then_some(mode.as_str())
    })
}

fn tp_text(value: Option<&agent_runtime_support::decimal::BigInt>) -> String {
    value.map_or_else(|| "None".to_owned(), ToString::to_string)
}

/// Runs the self-test: the printed text (each case line, a blank line, the count line) and the exit status.
pub fn run() -> (String, i32) {
    let mut c = Cases { rows: Vec::new() };
    let base_ok = d(vec![
        ("topology", s("single")),
        ("gpus_per_node", i(1)),
        ("model_source", s("managed")),
        ("nas_model_path", s("/mnt/models")),
        ("nodes", Value::Array(vec![])),
        (
            "terraforming",
            terra(vec![
                ("complete", Value::Bool(true)),
                ("branch_verified", Value::Bool(true)),
            ]),
        ),
    ]);
    c.chk("valid-single", &base_ok, "single", true, EXIT_OK);
    let sub_ok = with(
        &base_ok,
        vec![
            ("self_role", s("sub")),
            (
                "terraforming",
                terra(vec![
                    ("complete", Value::Bool(true)),
                    ("branch_verified", Value::Bool(true)),
                    ("issued_by", s("sub")),
                    ("confirmed_by", s("main")),
                    ("confirmed_at", s("2026-11-22T13:40:00Z")),
                ]),
            ),
        ],
    );
    c.chk(
        "valid-sub-issued-by-sub-confirmed-by-main",
        &sub_ok,
        "single",
        true,
        EXIT_OK,
    );
    for (label, issued, confirmed, at) in [
        ("missing", None, Some("main"), true),
        ("main", Some("main"), Some("main"), true),
        ("unknown", Some("unknown"), Some("main"), true),
        ("sub-unconfirmed", Some("sub"), None, true),
        ("sub-confirmed-by-sub", Some("sub"), Some("sub"), true),
        (
            "sub-confirmed-without-time",
            Some("sub"),
            Some("main"),
            false,
        ),
    ] {
        let mut t = vec![
            ("complete", Value::Bool(true)),
            ("branch_verified", Value::Bool(true)),
        ];
        if let Some(by) = issued {
            t.push(("issued_by", s(by)));
        }
        if let Some(by) = confirmed {
            t.push(("confirmed_by", s(by)));
        }
        if at {
            t.push(("confirmed_at", s("2026-11-22T13:40:00Z")));
        }
        let man = with(
            &base_ok,
            vec![("self_role", s("sub")), ("terraforming", terra(t))],
        );
        c.chk(
            &format!("sub-issuance-{label}-rejected"),
            &man,
            "single",
            false,
            EXIT_NO_FLAG,
        );
    }
    let multi_ok = d(vec![
        ("topology", s("multi")),
        ("gpus_per_node", i(1)),
        ("model_source", s("ephemeral")),
        ("nodes", Value::Array(vec![node("main"), node("sub")])),
        (
            "terraforming",
            terra(vec![
                ("complete", Value::Bool(true)),
                ("branch_verified", Value::Bool(true)),
            ]),
        ),
    ]);
    c.chk("valid-multi", &multi_ok, "multi", true, EXIT_OK);
    c.chk(
        "no-flag-complete-false",
        &with(
            &base_ok,
            vec![(
                "terraforming",
                terra(vec![
                    ("complete", Value::Bool(false)),
                    ("branch_verified", Value::Bool(true)),
                ]),
            )],
        ),
        "single",
        false,
        EXIT_NO_FLAG,
    );
    c.chk(
        "no-flag-missing-block",
        &without(&base_ok, "terraforming"),
        "single",
        false,
        EXIT_NO_FLAG,
    );
    c.chk(
        "no-flag-branch-unverified",
        &with(
            &base_ok,
            vec![(
                "terraforming",
                terra(vec![
                    ("complete", Value::Bool(true)),
                    ("branch_verified", Value::Bool(false)),
                ]),
            )],
        ),
        "single",
        false,
        EXIT_NO_FLAG,
    );
    c.chk(
        "flag-but-missing-gpus",
        &with(&base_ok, vec![("gpus_per_node", Value::Null)]),
        "single",
        false,
        EXIT_MISSING_FIELD,
    );
    c.chk(
        "flag-but-bad-model-source",
        &with(&base_ok, vec![("model_source", s("nas"))]),
        "single",
        false,
        EXIT_MISSING_FIELD,
    );
    c.chk(
        "flag-but-gpus-not-int(B4)",
        &with(&base_ok, vec![("gpus_per_node", s("abc"))]),
        "single",
        false,
        EXIT_MISSING_FIELD,
    );
    c.chk(
        "flag-but-gpus-zero(B4)",
        &with(&base_ok, vec![("gpus_per_node", i(0))]),
        "single",
        false,
        EXIT_MISSING_FIELD,
    );

    let flag_terra = || {
        terra(vec![
            ("complete", Value::Bool(true)),
            ("branch_verified", Value::Bool(true)),
        ])
    };
    let single_sub_control = d(vec![
        ("topology", s("single")),
        ("gpus_per_node", i(1)),
        ("model_source", s("managed")),
        ("nas_model_path", s("/mnt/models")),
        (
            "nodes",
            Value::Array(vec![
                node("main"),
                d(vec![("role", s("sub")), ("model_source", s("ephemeral"))]),
            ]),
        ),
        ("terraforming", flag_terra()),
    ]);
    c.eval_with(
        "valid-override(single sub-control)",
        &single_sub_control,
        "single",
        |r| {
            r.flag()
                && source_of(r, "sub") == Some("ephemeral")
                && source_of(r, "main") == Some("managed")
        },
    );
    let bad_override = d(vec![
        ("topology", s("single")),
        ("gpus_per_node", i(1)),
        ("model_source", s("managed")),
        ("nas_model_path", s("/mnt/models")),
        (
            "nodes",
            Value::Array(vec![
                node("main"),
                d(vec![("role", s("sub")), ("model_source", s("nas-bogus"))]),
            ]),
        ),
        ("terraforming", flag_terra()),
    ]);
    match evaluate_contract(&bad_override, &Value::from("single")) {
        Ok(r) => {
            let ok = !r.flag() && r.exit_code() == EXIT_MISSING_FIELD;
            c.push(
                "bad-override(invalid per-node model_source)",
                ok,
                r.reason_text().to_owned(),
            )
        }
        Err(f) => c.push(
            "bad-override(invalid per-node model_source)",
            false,
            format!("{f:?}"),
        ),
    }

    let work = |role: &str| d(vec![("role", s(role)), ("work_dir", s("/home/u/proj"))]);
    let tik_local = d(vec![
        ("topology", s("single")),
        ("model_source", s("managed")),
        ("nas_model_path", s("/mnt/models")),
        ("gpus_per_node", i(1)),
        ("tiktoken_host_path", s("/home/u/proj/tiktoken_cache")),
        ("nodes", Value::Array(vec![work("main"), work("sub")])),
        ("terraforming", flag_terra()),
    ]);
    c.eval_with(
        "사전적재 자산 노드-로컬 → WARN",
        &tik_local,
        "single",
        |r| warnings_mention(r, "tiktoken_host_path"),
    );
    let tik_shared = with(
        &tik_local,
        vec![(
            "tiktoken_host_path",
            s("/mnt/models/OpenAI/harmony_tokenizer"),
        )],
    );
    c.eval_with(
        "공유 스토리지 → 무경고(대조군)",
        &tik_shared,
        "single",
        |r| !warnings_mention(r, "tiktoken_host_path"),
    );
    let tik_solo = with(
        &tik_local,
        vec![("nodes", Value::Array(vec![work("main")]))],
    );
    c.eval_with(
        "서브 없는 단일노드 → 무경고(로컬이 정상)",
        &tik_solo,
        "single",
        |r| !warnings_mention(r, "tiktoken_host_path"),
    );
    let multi_override_warn = d(vec![
        ("topology", s("multi")),
        ("gpus_per_node", i(1)),
        ("model_source", s("ephemeral")),
        (
            "nodes",
            Value::Array(vec![
                node("main"),
                d(vec![("role", s("sub")), ("model_source", s("managed"))]),
            ]),
        ),
        ("terraforming", flag_terra()),
    ]);
    c.eval_with(
        "multi-override(WARN, 무시 대상)",
        &multi_override_warn,
        "multi",
        |r| r.flag() && warning_count(r) >= 1,
    );

    let tp_cases: Vec<(&str, Value, &str, Value)> = vec![
        (
            "tp-single-empty",
            d(vec![
                ("gpus_per_node", i(4)),
                ("nodes", Value::Array(vec![])),
            ]),
            "single",
            i(4),
        ),
        (
            "tp-single-with-sub(δ1-1)",
            d(vec![
                ("gpus_per_node", i(1)),
                ("nodes", Value::Array(vec![node("main"), node("sub")])),
            ]),
            "single",
            i(1),
        ),
        (
            "tp-single-with-sub-4gpu",
            d(vec![
                ("gpus_per_node", i(4)),
                ("nodes", Value::Array(vec![node("main"), node("sub")])),
            ]),
            "single",
            i(4),
        ),
        (
            "tp-multi-2x1",
            d(vec![
                ("gpus_per_node", i(1)),
                ("nodes", Value::Array(vec![i(1), i(2)])),
            ]),
            "multi",
            i(2),
        ),
        (
            "tp-multi-2x2",
            d(vec![
                ("gpus_per_node", i(2)),
                ("nodes", Value::Array(vec![i(1), i(2)])),
            ]),
            "multi",
            i(4),
        ),
        (
            "tp-empty-multi-none",
            d(vec![
                ("gpus_per_node", i(1)),
                ("nodes", Value::Array(vec![])),
            ]),
            "multi",
            Value::Null,
        ),
    ];
    for (name, man, topology, expect) in tp_cases {
        match manifest_tp_value(&man, topology) {
            Ok(Ok(got)) => c.push(
                name,
                got == expect.as_u64().map(Into::into),
                format!(
                    "tp={} (기대 {})",
                    tp_text(got.as_ref()),
                    crate::repr(&expect)
                ),
            ),
            Ok(Err(why)) => c.push(name, false, format!("ValueError: {why}")),
            Err(f) => c.push(name, false, format!("{f:?}")),
        }
    }
    for (name, man) in [
        (
            "tp-missing-gpus-raises(B4)",
            d(vec![("nodes", Value::Array(vec![]))]),
        ),
        (
            "tp-str-gpus-raises(B4)",
            d(vec![
                ("gpus_per_node", s("two")),
                ("nodes", Value::Array(vec![])),
            ]),
        ),
    ] {
        match manifest_tp_value(&man, "single") {
            Ok(Ok(got)) => c.push(
                name,
                false,
                format!(
                    "예외 없이 tp={} 반환(침묵 폴백 생존)",
                    tp_text(got.as_ref())
                ),
            ),
            Ok(Err(why)) => c.push(name, true, format!("ValueError: {why}")),
            Err(f) => c.push(name, false, format!("{f:?}")),
        }
    }

    let passed = c.rows.iter().filter(|r| r.1).count();
    let mut out = String::new();
    for (name, ok, reason) in &c.rows {
        out.push_str(&format!(
            "{} {} — {}\n",
            if *ok { "PASS" } else { "FAIL" },
            name,
            reason
        ));
    }
    out.push_str(&format!("\n{}/{} self-test 통과\n", passed, c.rows.len()));
    (out, if passed == c.rows.len() { 0 } else { 1 })
}
