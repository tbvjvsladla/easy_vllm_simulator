//! The two JSON writers `multinode_serve_smoke.sh` ran as inline `python3 - <<PY` (plan_26111615 pass 3): the node parity
//! attestation v2 (`_attest_write`) and the serve proof. Same files (`json.dump(doc, ensure_ascii=False, indent=2,
//! sort_keys=True)` + `\n`), the same stdout line and exit 0 on success; where the original raised (an undecodable file, a
//! ledger field of the wrong type, incomparable patch tuples, a lone surrogate) the status is 1 with one stderr line, and the
//! shell prints its "기록 실패" notice exactly as before. Reached through `inline_json.sh attestation-write|serve-proof`.

mod captured_json;

use crate::shell_json::{same_native, Field, ShellJson};
use crate::wheelhouse_util::sha256_hex;
use agent_runtime_support::json;
use agent_runtime_support::pyjson;
use agent_runtime_support::pysort::{py_eq, sorted_by_key};
use agent_runtime_support::pyvalue::{PyDict, PyValue};
use agent_runtime_support::serde_json::{json, Value};
use captured_json::{array, copy, object, sorted_preimage, sorted_pretty, type_name};
use std::path::{Component, Path, PathBuf};

type R<T> = Result<T, String>;

fn write_json_file(out: &str, text: String) -> R<()> {
    std::fs::write(out, text + "\n").map_err(|e| format!("{out}: {e}"))
}

/// Python `str.isspace` for one code point (`str.strip()`/`str.split()` separators).
fn py_space(c: char) -> bool {
    c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c)
}

/// `read(p)`: `open(p, encoding="utf-8").read().strip() or None`; OSError → None, a decode error is raised.
fn read(p: &str) -> R<Option<String>> {
    let Ok(bytes) = std::fs::read(p) else {
        return Ok(None);
    };
    let text = std::str::from_utf8(&bytes).map_err(|error| {
        let error = pyjson::LoadError::Encoding(pyjson::utf8_error_text(&bytes, &error));
        format!("UnicodeDecodeError: {p}: {error:?}")
    })?;
    let text = text.trim_matches(py_space);
    Ok(if text.is_empty() {
        None
    } else if text.contains('\r') {
        Some(text.replace("\r\n", "\n").replace('\r', "\n"))
    } else {
        Some(text.to_owned())
    })
}

/// `str.splitlines()` (no keepends).
fn splitlines(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '\r' => {
                if it.peek() == Some(&'\n') {
                    it.next();
                }
                out.push(std::mem::take(&mut cur));
            }
            '\n' | '\u{b}' | '\u{c}' | '\u{1c}' | '\u{1d}' | '\u{1e}' | '\u{85}' | '\u{2028}'
            | '\u{2029}' => out.push(std::mem::take(&mut cur)),
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// `os.path.relpath(path)` against the process working directory (lexical, like `posixpath`).
fn relpath(path: &str) -> String {
    fn norm(p: &Path) -> Vec<String> {
        let mut v: Vec<String> = Vec::new();
        for c in p.components() {
            match c {
                Component::Normal(x) => v.push(x.to_string_lossy().into_owned()),
                Component::ParentDir => {
                    v.pop();
                }
                _ => {}
            }
        }
        v
    }
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
    let p = Path::new(path);
    let abs = if p.is_absolute() {
        p.to_path_buf()
    } else {
        cwd.join(p)
    };
    let (a, b) = (norm(&cwd), norm(&abs));
    let common = a.iter().zip(b.iter()).take_while(|(x, y)| x == y).count();
    let mut parts: Vec<String> = vec!["..".to_string(); a.len() - common];
    parts.extend(b[common..].iter().cloned());
    if parts.is_empty() {
        ".".into()
    } else {
        parts.join("/")
    }
}

fn member<'a>(record: Field<'a>, key: &str) -> Option<Field<'a>> {
    record.member(key).flatten()
}

fn vllm_git_sha(ledger: Field<'_>) -> R<Option<Field<'_>>> {
    let Some(vllm) = member(ledger, "vllm").filter(|value| value.truthy()) else {
        return Ok(None);
    };
    vllm.member("git_sha").ok_or_else(|| {
        format!(
            "AttributeError: '{}' object has no attribute 'get'",
            type_name(vllm)
        )
    })
}

fn identity_build_args(build_args: Option<Field<'_>>, exempt: &[String]) -> R<ShellJson> {
    match build_args.filter(|value| value.truthy()) {
        None => Ok(ShellJson::Native(json!({}))),
        Some(Field::Native(Value::Object(fields))) => {
            let args = fields
                .iter()
                .filter(|(key, _)| !exempt.contains(key))
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect();
            Ok(ShellJson::Native(Value::Object(args)))
        }
        Some(Field::Historical(PyValue::Dict(fields))) => {
            let mut args = PyDict::new();
            for (key, value) in fields.iter() {
                if !exempt.iter().any(|name| key.equals(name)) {
                    args.insert(key.clone(), value.clone());
                }
            }
            Ok(ShellJson::Historical(PyValue::Dict(args)))
        }
        Some(other) => Err(format!(
            "AttributeError: '{}' object has no attribute 'items'",
            type_name(other)
        )),
    }
}

const PATCH_IDENTITY_FIELDS: [&str; 4] = ["phase", "file", "script_sha256", "result"];

fn identity_patches(patches: Option<Field<'_>>) -> R<ShellJson> {
    let empty = || ShellJson::Native(json!([]));
    let Some(patches) = patches.filter(|value| value.truthy()) else {
        return Ok(empty());
    };
    let Some(rows) = patches.array() else {
        // A legacy mapping or string iterated keys or characters, so it had no patch rows.
        if patches.member("phase").is_some() || patches.is_string() {
            return Ok(empty());
        }
        return Err(format!(
            "TypeError: '{}' object is not iterable",
            type_name(patches)
        ));
    };
    let keys: Vec<_> = rows
        .filter(|row| row.member("phase").is_some())
        .map(|row| PATCH_IDENTITY_FIELDS.map(|key| member(row, key)))
        .collect();
    let native_keys: Option<Vec<[&str; 4]>> = keys
        .iter()
        .map(|key| {
            let [phase, file, digest, result] = key.map(|value| match value {
                Some(Field::Native(Value::String(text))) => Some(text.as_str()),
                _ => None,
            });
            Some([phase?, file?, digest?, result?])
        })
        .collect();
    if let Some(mut native_keys) = native_keys {
        native_keys.sort();
        return Ok(ShellJson::Native(json!(native_keys)));
    }
    // Missing and mixed-type columns can be incomparable. Keep the first error
    // from the original comparison schedule, including the type names it reports.
    let comparison_keys: Vec<_> = keys
        .iter()
        .map(|key| {
            PyValue::Tuple(
                key.iter()
                    .map(|value| copy(*value).into_historical())
                    .collect(),
            )
        })
        .collect();
    let rows = sorted_by_key(keys, &comparison_keys).map_err(|error| {
        format!(
            "{}: {}",
            error.class,
            error.message.to_utf8().unwrap_or_default()
        )
    })?;
    Ok(array(
        rows.into_iter()
            .map(|row| array(row.into_iter().map(copy).collect()))
            .collect(),
    ))
}

fn identity_preimage(ledger: Field<'_>, exempt: &[String]) -> R<Option<String>> {
    if ledger.member("dockerfile").is_none() {
        return Ok(None);
    }
    let build_args = identity_build_args(member(ledger, "build_args"), exempt)?;
    let patches = identity_patches(member(ledger, "patches"))?;
    let body = object(
        json!({}),
        [
            ("dockerfile", copy(member(ledger, "dockerfile"))),
            ("build_args", build_args),
            ("patches", patches),
            ("vllm_git_sha", copy(vllm_git_sha(ledger)?)),
        ],
    );
    sorted_preimage(body).map(Some)
}

fn identity(ledger: Field<'_>, exempt: &[String]) -> R<Option<String>> {
    Ok(identity_preimage(ledger, exempt)?.map(|text| sha256_hex(text.as_bytes())))
}

#[derive(Clone, Copy)]
enum Verdict {
    Unobservable,
    Equal,
    Differ,
}

impl Verdict {
    fn text(self) -> &'static str {
        match self {
            Self::Unobservable => "unobservable",
            Self::Equal => "equal",
            Self::Differ => "differ",
        }
    }
}

fn verdict(main: Option<Field<'_>>, sub: Option<Field<'_>>) -> Verdict {
    let (Some(main), Some(sub)) = (main.filter(|v| !v.is_null()), sub.filter(|v| !v.is_null()))
    else {
        return Verdict::Unobservable;
    };
    let equal = match (main, sub) {
        (Field::Native(main), Field::Native(sub)) => same_native(main, sub),
        (Field::Historical(main), Field::Historical(sub)) => py_eq(main, sub),
        (Field::Native(native), Field::Historical(historical))
        | (Field::Historical(historical), Field::Native(native)) => {
            py_eq(&PyValue::from(native), historical)
        }
    };
    if equal {
        Verdict::Equal
    } else {
        Verdict::Differ
    }
}

fn is_sha40(s: &str) -> bool {
    s.len() == 40
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn read_ledger(path: &str) -> R<(ShellJson, &'static str)> {
    let missing = || ShellJson::Native(Value::Null);
    let Some(text) = read(path)? else {
        return Ok((
            missing(),
            "unobservable(capture failed or legacy image without /opt/easy-vllm/build_ledger.json)",
        ));
    };
    Ok(match ShellJson::text(&text) {
        Ok(ledger) if ledger.root().member("vllm").is_some() => (ledger, "observed"),
        Ok(_) => (missing(), "unobservable(ledger is not a JSON object)"),
        Err(_) => (missing(), "unobservable(ledger unparsable)"),
    })
}

fn capture_node(cap: &str, role: &str, node_id: &str) -> R<ShellJson> {
    let capture_file = |suffix: &str| Path::new(cap).join(format!("{role}.{suffix}"));
    let read_capture = |suffix: &str| read(&capture_file(suffix).to_string_lossy());
    let (ledger, status) = read_ledger(&capture_file("ledger.json").to_string_lossy())?;
    let sha = vllm_git_sha(ledger.root())?;
    let (sha, sha_source) = if sha.is_some_and(Field::truthy) {
        (copy(sha), Some("build_ledger.vllm.git_sha"))
    } else if let Some(sha) = read_capture("vllm_sha")?.filter(|sha| is_sha40(sha)) {
        (
            ShellJson::Native(json!(sha)),
            Some("docker exec git -C /workspace/vllm-src rev-parse HEAD"),
        )
    } else {
        (copy(sha), None)
    };
    Ok(object(
        json!({
            "node_id": node_id,
            "container": read_capture("container")?,
            "image_id": read_capture("image_id")?,
            "build_ledger_status": status,
            "vllm_sha_source": sha_source,
            "vllm_dist_version": read_capture("vllm_dist")?,
            "torch": read_capture("torch")?,
            "driver": read_capture("driver")?,
        }),
        [("build_ledger", ledger), ("vllm_sha", sha)],
    ))
}

fn add_serve_checks(
    checks: &mut Vec<ShellJson>,
    axis: &str,
    main: Option<Field<'_>>,
    sub: Option<Field<'_>>,
    result: Verdict,
) {
    if matches!(result, Verdict::Unobservable) {
        return;
    }
    for (role, observed, other, expected) in
        [("main", main, "sub", sub), ("sub", sub, "main", main)]
    {
        checks.push(object(
            json!({
                "axis": axis,
                "node": role,
                "expected_source": format!("parity:{other}"),
                "phase": "serve",
                "verdict": result.text(),
            }),
            [("observed", copy(observed)), ("expected", copy(expected))],
        ));
    }
}

fn attestation(args: &[String]) -> R<String> {
    let [out, config, image, phase, cap, rows_path, _, main_id, sub_id, ..] = args else {
        return Err("ValueError: not enough values to unpack (expected 9)".into());
    };
    let mut checks: Vec<_> = splitlines(&read(rows_path)?.unwrap_or_default())
        .iter()
        .map(|line| {
            let mut fields = line.split('\t').chain(std::iter::repeat(""));
            ShellJson::Native(json!({
                "axis": fields.next(),
                "node": fields.next(),
                "observed": fields.next(),
                "expected": fields.next(),
                "phase": "build",
            }))
        })
        .collect();
    let mut doc = json!({
        "schema_version": 2,
        "kind": "multinode_node_parity_attestation",
        "config": config,
        "topology": "multi",
        "image_tag": image,
        "phase": phase,
        "parity_blocking": false,
        "parity_note": "기록 전용 — differ 를 차단할지는 사람 결정(D-5). image digest 는 판정 축이 아니다(동일 ABI ≠ 동일 이미지).",
    });
    let mut summary = Vec::new();
    let doc = if phase == "build" {
        doc["provenance"] =
            json!("measured(docker run in each node image · 이번 실행 --build 대조)");
        object(doc, [("checks", array(checks))])
    } else {
        doc["provenance"] =
            json!("measured(docker exec in each running container · host nvidia-smi)");
        let env = std::env::var("SF_NON_IDENTITY").unwrap_or_default();
        let mut exempt: Vec<_> = env
            .split(py_space)
            .filter(|item| !item.is_empty())
            .map(String::from)
            .collect();
        exempt.sort();
        let main = capture_node(cap, "main", main_id)?;
        let sub = capture_node(cap, "sub", sub_id)?;

        let mut parity = ShellJson::Native(json!({}));
        for axis in ["vllm_sha", "torch", "driver"] {
            let (left, right) = (member(main.root(), axis), member(sub.root(), axis));
            let result = verdict(left, right);
            let row = object(
                json!({"verdict": result.text()}),
                [("main", copy(left)), ("sub", copy(right))],
            );
            captured_json::insert(&mut parity, axis, row);
            add_serve_checks(&mut checks, axis, left, right, result);
            summary.push((axis, result.text()));
        }

        let left = identity(
            member(main.root(), "build_ledger").expect("captured ledger"),
            &exempt,
        )?;
        let right = identity(
            member(sub.root(), "build_ledger").expect("captured ledger"),
            &exempt,
        )?;
        let (left, right) = (json!(left), json!(right));
        let (left_id, right_id) = (Some(Field::Native(&left)), Some(Field::Native(&right)));
        let result = verdict(left_id, right_id);
        add_serve_checks(
            &mut checks,
            "build_ledger_identity",
            left_id,
            right_id,
            result,
        );
        captured_json::insert(
            &mut parity,
            "build_ledger",
            ShellJson::Native(json!({
                "verdict": result.text(),
                "main_identity_sha256": left,
                "sub_identity_sha256": right,
                "identity_exempt_build_args": exempt,
                "compared": "dockerfile · build_args(− exempt) · patches(phase,file,script_sha256,result) · vllm git sha",
            })),
        );
        summary.push(("build_ledger", result.text()));
        object(
            doc,
            [
                ("checks", array(checks)),
                ("nodes", object(json!({}), [("main", main), ("sub", sub)])),
                ("parity", parity),
            ],
        )
    };
    write_json_file(out, sorted_pretty(doc)?)?;
    summary.sort_unstable();
    let summary = summary
        .iter()
        .map(|(axis, result)| format!("{axis}={result}"))
        .collect::<Vec<_>>()
        .join(" ");
    let line = format!(
        "[mn] 노드 정합 attestation v2({phase}) → {} {summary}",
        relpath(out)
    );
    Ok(line.trim_end_matches(py_space).to_owned())
}

/// `inline_json attestation-write <out> <config> <image> <phase> <cap> <rows> <sf> <main_id> <sub_id>` (env `SF_NON_IDENTITY`).
pub fn attestation_write(args: &[String]) -> i32 {
    match attestation(args) {
        Ok(line) => {
            println!("{line}");
            0
        }
        Err(e) => {
            eprintln!("[attestation-write] {e}");
            1
        }
    }
}

fn decimal_digits(text: &str) -> Option<&str> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let digits = text.trim_start_matches('0');
    Some(if digits.is_empty() { "0" } else { digits })
}

fn write_serve_proof(out: &str, mut proof: Value, counts: [(&str, Option<&str>); 5]) -> R<()> {
    let mut oversized = Vec::new();
    for (field, digits) in counts {
        if let Some(digits) = digits {
            match digits.parse::<u64>() {
                Ok(number) => proof[field] = json!(number),
                Err(_) => oversized.push((field, digits)),
            }
        }
    }
    if oversized.is_empty() {
        proof.sort_all_objects();
        return write_json_file(out, json::pretty(&proof));
    }
    // The smoke shell normally passes character counts. Keep the original proof
    // writer's exact integer bytes and digit-limit behavior for direct callers.
    let PyValue::Dict(mut fields) = PyValue::from(proof) else {
        unreachable!("serve proof is an object")
    };
    for (field, digits) in oversized {
        fields.set(field, pyjson::loads(digits).unwrap_or(PyValue::None));
    }
    write_json_file(
        out,
        sorted_pretty(ShellJson::Historical(PyValue::Dict(fields)))?,
    )
}

/// `inline_json serve-proof <out> <config> <ready> <http> <verdict> <evidence> <clen> <colen> <rlen> <fr> <image> <mc> <att>`.
pub fn serve_proof(a: &[String]) -> i32 {
    if a.len() < 13 {
        eprintln!("[serve-proof] ValueError: not enough values to unpack (expected 13)");
        return 1;
    }
    let (out, config, ready, http, verdict, evidence, clen, colen, rlen, fr, image, mc, att) = (
        &a[0], &a[1], &a[2], &a[3], &a[4], &a[5], &a[6], &a[7], &a[8], &a[9], &a[10], &a[11],
        &a[12],
    );
    let content_len = if verdict == "not_attempted" {
        None
    } else if verdict == "PASS" && evidence == "chat.content" {
        decimal_digits(clen)
    } else if verdict == "PASS" && evidence == "v1.completions" {
        decimal_digits(colen)
    } else {
        Some("0")
    };
    fn optional(text: &str) -> Option<&str> {
        (!text.is_empty()).then_some(text)
    }
    let proof = json!({
        "schema_version": 1,
        "kind": "multinode_serve_proof",
        "config": config,
        "topology": "multi",
        "ready": ready == "1",
        "health_http": null,
        "inference_verdict": verdict,
        "evidence": optional(evidence),
        "content_len": null,
        "chat_content_len": null,
        "completion_text_len": null,
        "reasoning_len": null,
        "finish_reason": optional(fr),
        "image_tag": optional(image),
        "master_container": optional(mc),
        "attestation_ref": optional(att),
        "provenance": "measured(multinode_serve_smoke)",
    });
    let counts = [
        ("health_http", decimal_digits(http)),
        ("content_len", content_len),
        ("chat_content_len", decimal_digits(clen)),
        ("completion_text_len", decimal_digits(colen)),
        ("reasoning_len", decimal_digits(rlen)),
    ];
    match write_serve_proof(out, proof, counts) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("[serve-proof] {e}");
            1
        }
    }
}
