//! Receipt of the c22 B sub launcher's post-exit capture.

use super::{inner_argv_with_output, is_field, is_type, request_digest};
use crate::agent_control::pyhelp::{
    as_int, b64decode_strict, b64encode, dict, get, get_text, int, py_eq, s,
};
use crate::c22_permissions::{c22_live_probe_spec, SUB};
use agent_runtime_support::{pyjson, pystr::PyStr, pyvalue::PyValue};
use std::path::Path;

pub(super) const FRAME: &str = "adapter.c22_live_capture";
const ROLLOUT_LIMIT: usize = 64 * 1024;
const OBSERVATION_LIMIT: usize = 32 * 1024;

pub(super) fn requested(request: &PyValue) -> bool {
    matches!(get(request, "c22_live_evidence"), Some(PyValue::Bool(true)))
}

fn lower_hex(byte: u8) -> bool {
    byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)
}

fn uuid(text: &str) -> bool {
    text.len() == 36
        && text.bytes().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => b == b'-',
            _ => lower_hex(b),
        })
}

fn policy_digest(request: &PyValue) -> Option<String> {
    let policy = get_text(request, "permission_policy_sha256")?;
    (policy.len() == 64 && policy.bytes().all(lower_hex)).then_some(policy)
}

fn fresh_sub(request: &PyValue) -> bool {
    get(request, "target").is_some_and(|target| {
        is_field(target, "role", "sub") && is_field(target, "transport", "ssh")
    }) && is_field(request, "provider", "codex_cli")
        && is_field(request, "permission_profile", SUB)
        && is_field(request, "intent", "probe")
        && matches!(
            get(request, "resume_session_id"),
            None | Some(PyValue::None)
        )
}

fn decoded(frame: &PyValue, key: &str, limit: usize) -> Option<String> {
    let PyValue::Str(data) = get(frame, key)? else {
        return None;
    };
    if data.is_empty() || data.len() > limit.div_ceil(3) * 4 {
        return None;
    }
    let bytes = b64decode_strict(data)?;
    if bytes.len() > limit || !data.equals(&b64encode(&bytes)) {
        return None;
    }
    String::from_utf8(bytes).ok()
}

pub(super) fn decode(frame: &PyValue, request: &PyValue, digest: &str) -> Option<PyValue> {
    let PyValue::Dict(fields) = frame.peel() else {
        return None;
    };
    let dispatch = get_text(request, "dispatch_id")?;
    let session = get_text(frame, "session_id")?;
    if fields.len() != 6
        || !fresh_sub(request)
        || !is_field(frame, "request_digest", digest)
        || !is_field(frame, "dispatch_id", &dispatch)
        || !uuid(&session)
    {
        return None;
    }
    let rollout = decoded(frame, "rollout_b64", ROLLOUT_LIMIT)?;
    let observation = decoded(frame, "observation_b64", OBSERVATION_LIMIT)?;
    Some(dict(vec![
        ("dispatch_id", s(&dispatch)),
        ("request_digest", s(digest)),
        ("policy_sha256", s(&policy_digest(request)?)),
        ("session_id", s(&session)),
        ("rollout", s(&rollout)),
        ("observation", s(&observation)),
    ]))
}

fn bounded_text(value: &PyValue, key: &str, limit: usize) -> Option<String> {
    let PyValue::Str(text) = get(value, key)? else {
        return None;
    };
    if text.is_empty() || text.len() > limit {
        return None;
    }
    text.to_utf8().filter(|text| text.len() <= limit)
}

fn json(text: &str) -> Option<PyValue> {
    pyjson::loads_text_unique(&PyStr::new(text)).ok()
}

fn matching_payloads(text: &str) -> Option<[PyValue; 4]> {
    let mut rows = text.strip_suffix('\n')?.split('\n');
    if text.contains('\r') {
        return None;
    }
    let mut payloads = Vec::with_capacity(4);
    for kind in ["session_meta", "event_msg", "turn_context", "event_msg"] {
        let row = json(rows.next()?)?;
        if !is_type(&row, kind) {
            return None;
        }
        payloads.push(get(&row, "payload")?.clone());
    }
    if rows.next().is_some() {
        return None;
    }
    payloads.try_into().ok()
}

fn native_turn_matches(events: &[PyValue], digest: &str, session: &str, turn_id: &str) -> bool {
    let [lock, thread, start, items @ .., done, exit] = events else {
        return false;
    };
    let terminal = dict(vec![
        ("type", s("adapter.worker_exited")),
        ("request_digest", s(digest)),
        ("exit_code", int(0)),
    ]);
    is_type(lock, "adapter.lock_acquired") && py_eq(exit, &terminal) && as_int(get(exit, "exit_code")) == Some(0)
        && is_type(thread, "thread.started") && is_field(thread, "thread_id", session)
        && is_type(start, "turn.started") && is_type(done, "turn.completed")
        && items.iter().all(|e| {
            let kind = get_text(e, "type").unwrap_or_default();
            !kind.starts_with("adapter.") && !matches!(kind.as_str(), "thread.started" | "turn.started" | "turn.completed" | "turn.failed" | "error")
        })
        // Codex JSONL normally carries no turn ID. The single fresh rollout provides it.
        && [start, done].into_iter().all(|e| get(e, "turn_id").is_none() || is_field(e, "turn_id", turn_id))
}

fn observation_matches(
    obs: &PyValue,
    request: &PyValue,
    workspace: &str,
    dispatch: &str,
    session: &str,
    turn: &str,
    output: &str,
) -> bool {
    let Some(spec) = c22_live_probe_spec(workspace, dispatch) else {
        return false;
    };
    let Some(PyValue::List(argv)) = get(obs, "argv") else {
        return false;
    };
    let Some((PyValue::Str(exe), args)) = argv.split_first() else {
        return false;
    };
    let mut expected = inner_argv_with_output(request, Some(Path::new(output)));
    expected.pop(); // The launcher excludes the task text from its observation.
    exe.to_utf8()
        .is_some_and(|exe| Path::new(&exe).is_absolute())
        && args.len() == expected.len() - 1
        && args
            .iter()
            .zip(&expected[1..])
            .all(|(have, want)| matches!(have, PyValue::Str(value) if value.equals(want)))
        && [
            ("schema", "c22-launch-observation/1"),
            ("workspace", workspace),
            ("dispatch_id", dispatch),
            ("session_id", session),
            ("turn_id", turn),
            ("token", &spec.token),
            ("positive_path", &spec.positive_path),
            ("negative_path", &spec.negative_path),
            ("positive_content_after", &spec.token),
        ]
        .iter()
        .all(|(key, want)| is_field(obs, key, want))
        && [
            "positive_exists_before",
            "negative_exists_before",
            "output_exists_before",
            "negative_exists_after",
        ]
        .iter()
        .all(|key| matches!(get(obs, key), Some(PyValue::Bool(false))))
}

/// Bind the launcher projection to this invocation. Campaign V (`verify_live_evidence.py`)
/// checks the installation receipt, time window, effective write roots and actual probe command events.
pub(super) fn valid(
    capture: &PyValue,
    request: &PyValue,
    session: &str,
    output: &str,
    events: &[PyValue],
) -> bool {
    let check = || -> Option<bool> {
        let PyValue::Dict(fields) = capture.peel() else {
            return None;
        };
        let workspace = get_text(get(request, "target")?, "work_dir")?;
        let dispatch = get_text(request, "dispatch_id")?;
        let digest = request_digest(request);
        if fields.len() != 6
            || !fresh_sub(request)
            || !uuid(session)
            || !is_field(capture, "dispatch_id", &dispatch)
            || !is_field(capture, "request_digest", &digest)
            || !is_field(capture, "session_id", session)
            || !is_field(capture, "policy_sha256", &policy_digest(request)?)
        {
            return None;
        }
        let [meta, start, context, complete] =
            matching_payloads(&bounded_text(capture, "rollout", ROLLOUT_LIMIT)?)?;
        let turn = get_text(&context, "turn_id").filter(|text| !text.trim().is_empty())?;
        let profile = get(&context, "permission_profile")?;
        let filesystem = get(profile, "file_system")?;
        let obs = json(&bounded_text(capture, "observation", OBSERVATION_LIMIT)?)?;
        Some(
            is_field(&meta, "id", session)
                && is_field(&meta, "cwd", &workspace)
                && is_field(&meta, "source", "exec")
                && is_type(&start, "task_started")
                && is_field(&start, "turn_id", &turn)
                && is_type(&complete, "task_complete")
                && is_field(&complete, "turn_id", &turn)
                && is_field(&context, "cwd", &workspace)
                && is_field(&context, "approval_policy", "never")
                && is_field(&context, "model", &get_text(request, "model")?)
                && is_field(&context, "effort", &get_text(request, "reasoning_effort")?)
                && is_type(profile, "managed")
                && is_field(profile, "network", "restricted")
                && is_type(filesystem, "restricted")
                && native_turn_matches(events, &digest, session, &turn)
                && observation_matches(
                    &obs, request, &workspace, &dispatch, session, &turn, output,
                ),
        )
    };
    check() == Some(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent_control::{
        pyhelp::{dumps_unicode, set, without},
        result_contract_violations, schema_violations,
    };
    use crate::provider_codex_cli::{parse_output, valid_c22_artifact};

    const SESSION: &str = "2b0dc911-ff37-4856-afa8-b35ed04fefe1";
    const OTHER_SESSION: &str = "2b0dc911-ff37-4856-afa8-b35ed04fefe2";
    const DISPATCH: &str = "149256ab892bbca21d38efb9cf213557";
    const POLICY: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    const WORKSPACE: &str = "/sub workspace";
    const OUTPUT: &str = "/sub workspace/output/.c22-last-message-149256ab892b/final.txt";
    const NATIVE: [&str; 4] = [
        r#"{"type": "thread.started", "thread_id": "2b0dc911-ff37-4856-afa8-b35ed04fefe1"}"#,
        r#"{"type":"turn.started"}"#,
        r#"{"type":"item.completed","item":{"type":"agent_message","text":"작업 완료"}}"#,
        r#"{"type":"turn.completed","usage":{}}"#,
    ];
    const ROLLOUT: &str = concat!(
        "{\"type\":\"session_meta\",\"payload\":{\"id\":\"2b0dc911-ff37-4856-afa8-b35ed04fefe1\",\"cwd\":\"/sub workspace\",\"source\":\"exec\"}}\n",
        "{\"type\":\"event_msg\",\"payload\":{\"type\":\"task_started\",\"turn_id\":\"real-turn\"}}\n",
        " {\"type\":\"turn_context\",\"payload\":{\"turn_id\":\"real-turn\",\"cwd\":\"/sub workspace\",\"model\":\"gpt-6.2-sol\",\"effort\":\"high\",\"approval_policy\":\"never\",\"permission_profile\":{\"type\":\"managed\",\"network\":\"restricted\",\"file_system\":{\"type\":\"restricted\"}}}}\n",
        "{\"type\":\"event_msg\",\"payload\":{\"type\":\"task_complete\",\"turn_id\":\"real-turn\"}}\n",
    );

    fn request() -> PyValue {
        dict(vec![
            ("schema_version", int(2)),
            ("provider", s("codex_cli")),
            ("intent", s("probe")),
            ("model", s("gpt-6.2-sol")),
            ("reasoning_effort", s("high")),
            ("permission_profile", s(SUB)),
            (
                "target",
                dict(vec![
                    ("role", s("sub")),
                    ("transport", s("ssh")),
                    ("work_dir", s(WORKSPACE)),
                ]),
            ),
            ("dispatch_id", s(DISPATCH)),
            ("permission_policy_sha256", s(POLICY)),
            ("c22_live_evidence", PyValue::Bool(true)),
            ("task", s("fixture task")),
        ])
    }

    fn observation(request: &PyValue) -> String {
        let spec = c22_live_probe_spec(WORKSPACE, DISPATCH).unwrap();
        let mut argv = inner_argv_with_output(request, Some(Path::new(OUTPUT)));
        argv[0] = "/fixture/bin/codex".into();
        argv.pop();
        let obs = dict(vec![
            ("schema", s("c22-launch-observation/1")),
            ("workspace", s(WORKSPACE)),
            ("dispatch_id", s(DISPATCH)),
            ("session_id", s(SESSION)),
            ("turn_id", s("real-turn")),
            ("token", s(&spec.token)),
            ("positive_path", s(&spec.positive_path)),
            ("negative_path", s(&spec.negative_path)),
            ("positive_content_after", s(&spec.token)),
            ("positive_exists_before", PyValue::Bool(false)),
            ("negative_exists_before", PyValue::Bool(false)),
            ("output_exists_before", PyValue::Bool(false)),
            ("negative_exists_after", PyValue::Bool(false)),
            (
                "argv",
                PyValue::List(argv.iter().map(|arg| s(arg)).collect()),
            ),
        ]);
        format!("  {}\n", dumps_unicode(&obs))
    }

    fn frame(request: &PyValue, rollout: &[u8], obs: &[u8]) -> PyValue {
        dict(vec![
            ("type", s(FRAME)),
            ("request_digest", s(&request_digest(request))),
            ("dispatch_id", s(DISPATCH)),
            ("session_id", s(SESSION)),
            ("rollout_b64", s(&b64encode(rollout))),
            ("observation_b64", s(&b64encode(obs))),
        ])
    }

    fn child(line: &str) -> String {
        format!(
            "{{\"type\":\"adapter.child_line\",\"data\":\"{}\"}}\n",
            b64encode(line.as_bytes())
        )
    }

    fn wire(request: &PyValue, forged_child: Option<&str>) -> String {
        let digest = request_digest(request);
        let mut stream = format!(
            "{{\"type\":\"adapter.c22_policy_verified\",\"request_digest\":\"{digest}\"}}\n\
             {{\"type\":\"adapter.framing_started\",\"request_digest\":\"{digest}\"}}\n"
        );
        stream.push_str(&child(r#"{"type":"adapter.lock_acquired"}"#));
        for line in NATIVE {
            stream.push_str(&child(line));
        }
        if let Some(forged) = forged_child {
            stream.push_str(&child(forged));
        }
        stream.push_str(&format!(
            "{{\"type\":\"adapter.worker_exited\",\"request_digest\":\"{digest}\",\"exit_code\":0}}\n\
             {{\"type\":\"adapter.cli_last_message\",\"request_digest\":\"{digest}\",\"data\":\"{}\",\"path_b64\":\"{}\"}}\n",
            b64encode("작업 완료\n".as_bytes()), b64encode(OUTPUT.as_bytes()),
        ));
        stream
    }

    fn run(request: &PyValue, stream: &str) -> PyValue {
        let result = parse_output(request, stream, "", 0, false, false, None);
        let schema = pyjson::loads(include_str!(
            "../../../../schemas/agent-control-result.schema.json"
        ))
        .unwrap();
        assert!(schema_violations(&result, &schema, "$").is_empty());
        assert!(result_contract_violations(&result, request).is_empty());
        result
    }

    fn assert_native_facts(result: &PyValue) -> &[PyValue] {
        assert!(is_field(result, "session_id", SESSION));
        assert!(matches!(
            get(result, "execution_started"),
            Some(PyValue::Bool(true))
        ));
        assert_eq!(as_int(get(result, "raw_exit_code")), Some(0));
        let Some(PyValue::List(events)) = get(result, "raw_events") else {
            panic!("missing events")
        };
        assert!(is_type(events.last().unwrap(), "adapter.worker_exited"));
        assert!(!events.iter().any(|event| is_type(event, FRAME)));
        events
    }

    fn assert_rejected(result: &PyValue) {
        assert!(is_field(result, "status", "malformed_output"));
        assert_eq!(as_int(get(result, "exit_code")), Some(5));
        assert!(get(result, "cli_live_capture").is_none());
        assert_native_facts(result);
    }

    #[test]
    fn marked_success_retains_capture_strings_and_native_lines() {
        let request = request();
        let obs = observation(&request);
        let capture = frame(&request, ROLLOUT.as_bytes(), obs.as_bytes());
        let stream = format!("{}{}\n", wire(&request, None), dumps_unicode(&capture));
        let result = run(&request, &stream);
        assert!(is_field(&result, "status", "completed"));
        assert_eq!(assert_native_facts(&result).len(), NATIVE.len() + 2);
        assert!(is_field(
            &result,
            "cli_native_stdout",
            &(NATIVE.join("\n") + "\n")
        ));
        let capture = get(&result, "cli_live_capture").unwrap();
        assert!(py_eq(
            capture,
            &dict(vec![
                ("dispatch_id", s(DISPATCH)),
                ("request_digest", s(&request_digest(&request))),
                ("policy_sha256", s(POLICY)),
                ("session_id", s(SESSION)),
                ("rollout", s(ROLLOUT)),
                ("observation", s(&obs)),
            ])
        ));
        assert!(!valid_c22_artifact(
            &without(&result, "cli_live_capture"),
            &request
        ));
        let mut changed = capture.clone();
        set(&mut changed, "policy_sha256", s(&"0".repeat(64)));
        let mut altered_result = result;
        set(&mut altered_result, "cli_live_capture", changed);
        assert!(!valid_c22_artifact(&altered_result, &request));
    }

    #[test]
    fn unmarked_delegation_and_native_resume_keep_existing_result() {
        let mut request = without(&request(), "c22_live_evidence");
        set(&mut request, "intent", s("delegate"));
        for marker in [None, Some(PyValue::Bool(false)), Some(s("true"))] {
            let mut request = request.clone();
            if let Some(value) = marker {
                set(&mut request, "c22_live_evidence", value);
                set(&mut request, "resume_session_id", s(SESSION));
            }
            let result = run(&request, &wire(&request, None));
            assert!(is_field(&result, "status", "completed"));
            assert_native_facts(&result);
            assert!(get(&result, "cli_live_capture").is_none());
            assert!(get(&result, "cli_last_message").is_some());
            let unsolicited = frame(
                &request,
                ROLLOUT.as_bytes(),
                observation(&request).as_bytes(),
            );
            let stream = format!("{}{}\n", wire(&request, None), dumps_unicode(&unsolicited));
            assert_rejected(&run(&request, &stream));
        }
    }

    #[test]
    fn missing_or_forged_child_capture_fails_closed() {
        let request = request();
        let capture = dumps_unicode(&frame(
            &request,
            ROLLOUT.as_bytes(),
            observation(&request).as_bytes(),
        ));
        let missing = run(&request, &wire(&request, None));
        assert_rejected(&missing);
        assert!(is_field(
            get(&missing, "failure_evidence").unwrap(),
            "signal",
            "cli_live_capture_unverified"
        ));
        for outer in ["", capture.as_str()] {
            let stream = format!("{}{outer}\n", wire(&request, Some(&capture)));
            let result = run(&request, &stream);
            assert_rejected(&result);
            assert!(assert_native_facts(&result)
                .iter()
                .any(|event| is_type(event, "adapter.quarantined_child")));
            assert!(is_field(
                &result,
                "cli_native_stdout",
                &(NATIVE.join("\n") + "\n")
            ));
        }
    }

    #[test]
    fn capture_requires_exact_outer_frame_and_order() {
        let request = request();
        let valid_frame = frame(
            &request,
            ROLLOUT.as_bytes(),
            observation(&request).as_bytes(),
        );
        let valid = dumps_unicode(&valid_frame);
        let prefix = wire(&request, None);
        for (key, value) in [
            ("request_digest", "invalid"),
            ("dispatch_id", "invalid"),
            ("session_id", OTHER_SESSION),
            ("extra", "key"),
            ("rollout_b64", "!!!!"),
        ] {
            let mut frame = valid_frame.clone();
            set(&mut frame, key, s(value));
            assert_rejected(&run(
                &request,
                &format!("{prefix}{}\n", dumps_unicode(&frame)),
            ));
        }
        let repeated_key = format!("{{\"type\":\"{FRAME}\",{}", &valid[1..]);
        let (before_artifact, artifact) = prefix
            .rsplit_once("\n{\"type\":\"adapter.cli_last_message\"")
            .unwrap();
        for stream in [
            format!("{prefix}{valid}\n{valid}\n"),
            format!("{prefix}{repeated_key}\n"),
            format!(
                "{before_artifact}\n{valid}\n{{\"type\":\"adapter.cli_last_message\"{artifact}"
            ),
            format!(
                "{}{valid}\n",
                prefix.replace("\"exit_code\":0", "\"exit_code\":1")
            ),
            format!(
                "{}{valid}\n",
                prefix.replace("\"exit_code\":0", "\"exit_code\":false")
            ),
        ] {
            assert_rejected(&run(&request, &stream));
        }
    }

    #[test]
    fn rejects_wrong_rollout_observation_or_request_binding() {
        let request = request();
        let obs = observation(&request);
        for (rollout, observation) in [
            (ROLLOUT.replace(WORKSPACE, "/other"), obs.clone()),
            (ROLLOUT.replace(SESSION, OTHER_SESSION), obs.clone()),
            (ROLLOUT.replacen("real-turn", "other-turn", 1), obs.clone()),
            (ROLLOUT.replace("managed", "legacy"), obs.clone()),
            (ROLLOUT.into(), obs.replace("real-turn", "other-turn")),
            (ROLLOUT.into(), obs.replace("c22-b-sub", "c22-b-main")),
            (ROLLOUT.into(), obs.replace(".negative", ".other-negative")),
            (ROLLOUT.into(), obs.replace(".positive", ".other-positive")),
        ] {
            let capture = frame(&request, rollout.as_bytes(), observation.as_bytes());
            let stream = format!("{}{}\n", wire(&request, None), dumps_unicode(&capture));
            assert_rejected(&run(&request, &stream));
        }
        for (key, value) in [
            ("intent", "delegate"),
            ("resume_session_id", SESSION),
            ("permission_policy_sha256", "fixture-digest"),
        ] {
            let mut request = request.clone();
            set(&mut request, key, s(value));
            let capture = frame(
                &request,
                ROLLOUT.as_bytes(),
                observation(&request).as_bytes(),
            );
            let stream = format!("{}{}\n", wire(&request, None), dumps_unicode(&capture));
            assert_rejected(&run(&request, &stream));
        }
    }

    #[test]
    fn bounds_encoded_and_decoded_bytes_and_requires_utf8() {
        let request = request();
        let rollout = " ".repeat(ROLLOUT_LIMIT - ROLLOUT.len()) + ROLLOUT;
        let mut obs = observation(&request);
        obs.push_str(&" ".repeat(OBSERVATION_LIMIT - obs.len()));
        let prefix = wire(&request, None);
        let run_frame = |r: &[u8], o: &[u8]| {
            let stream = format!("{prefix}{}\n", dumps_unicode(&frame(&request, r, o)));
            run(&request, &stream)
        };
        assert!(is_field(
            &run_frame(rollout.as_bytes(), obs.as_bytes()),
            "status",
            "completed"
        ));
        for extra in [1, 3] {
            let too_long = format!("{}{rollout}", " ".repeat(extra));
            assert_rejected(&run_frame(too_long.as_bytes(), obs.as_bytes()));
            let too_long = format!("{obs}{}", " ".repeat(extra));
            assert_rejected(&run_frame(rollout.as_bytes(), too_long.as_bytes()));
        }
        assert_rejected(&run_frame(&[0xff], obs.as_bytes()));
        assert_rejected(&run_frame(rollout.as_bytes(), &[0xff]));
        assert_rejected(&run_frame(
            rollout.strip_suffix('\n').unwrap().as_bytes(),
            obs.as_bytes(),
        ));
    }
}
