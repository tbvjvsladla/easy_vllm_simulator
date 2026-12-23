//! What other binaries of this repository read from the recipe-runtime executables (evs-rust-261122 c3, decision h13; the command
//! line test is h11): exit codes and the JSON keys on stdout. Each test names its callers. The executables run for real in scratch
//! directories, with no network, GPU or sudo; each test finishes well inside 30 seconds. Message texts are not part of the contract.

use agent_runtime_support::json::wire::Record;
use recipe_runtime::operation_record::parse_str as loads;
use recipe_runtime::operation_record::ObjectFields;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};



struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        if let Err(e) = std::fs::remove_dir_all(&self.0) {
            if e.kind() != std::io::ErrorKind::NotFound && !std::thread::panicking() {
                panic!("cleanup of {}: {e}", self.0.display());
            }
        }
    }
}

fn scratch(tag: &str) -> Scratch {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let p = loop {
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!("recipe-caller-{tag}-{}-{n}", std::process::id()));
        match std::fs::create_dir(&p) {
            Ok(()) => break p,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => panic!("cannot create {}: {e}", p.display()),
        }
    };
    Scratch(std::fs::canonicalize(&p).unwrap())
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

fn write(path: &Path, body: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, body).unwrap();
}

fn parse(out: &Output) -> Record {
    let t = text(&out.stdout);
    loads(&t).unwrap_or_else(|e| panic!("{e:?}: {t}{}", text(&out.stderr))).clone()
}

fn at<'a>(v: &'a Record, key: &str) -> &'a Record {
    match v {
        Record::Object(m) => m.field(key).unwrap_or_else(|| panic!("key {key} missing in {}", v.repr())),
        other => panic!("not an object ({other:?}) while reading {key}"),
    }
}

fn kind(v: &Record) -> &'static str {
    match v {
        Record::Null => "null",
        Record::Bool(_) => "bool",
        Record::Integer(_) | Record::Float(_) => "number",
        Record::String(_) => "string",
        Record::Array(_) => "array",
        Record::Object(_) => "object",
    }
}

fn string(v: &Record) -> Option<String> {
    match v {
        Record::String(s) => s.as_str().map(str::to_owned),
        _ => None,
    }
}

fn strs(v: &Record) -> Vec<String> {
    match v {
        Record::Array(items) => items.iter().map(|i| string(i).unwrap_or_else(|| panic!("{i:?}"))).collect(),
        other => panic!("not an array: {other:?}"),
    }
}

fn escalation(args: &[&str], cwd: Option<&Path>) -> Output {
    let mut c = Command::new(env!("CARGO_BIN_EXE_escalation_predicate"));
    c.args(args).stdin(Stdio::null());
    if let Some(dir) = cwd {
        c.current_dir(dir);
    }
    c.output().unwrap()
}

/// `escalation_predicate --symptom KIND… --json` (adversarial-benchmark `campaign_write.rs:4848-4885,4918` runs the executable directly;
/// `VR/SKILL.md:89`): exit 0 (predicate ① holds) or 1 (it does not), both verdicts, and stdout one JSON object with `predicate_1` (bool),
/// `model_plane_standing`·`model_plane_refuted`·`host_plane_ignored`·`unknown_symptoms`·`reasons` (string lists) and `evidence_source`
/// (string). With `--events F --started-utc T0 --ended-utc T1` an executed kill (`watchdog_kill_ack`) inside the window refutes
/// `serve_init_immediate_death` (exit 1, the symptom in `model_plane_refuted`, the event in `kill_events_executed`) while a window without
/// one leaves it standing (exit 0); `--events` without the window is exit 2 with nothing on stdout.
#[test]
fn escalation_predicate_verdict_json_and_events_window() {
    let run = |symptoms: &[&str]| {
        let mut args: Vec<&str> = Vec::new();
        for s in symptoms {
            args.extend(["--symptom", s]);
        }
        args.push("--json");
        let out = escalation(&args, None);
        let doc = parse(&out);
        for key in ["model_plane_standing", "model_plane_refuted", "host_plane_ignored", "unknown_symptoms", "reasons"] {
            strs(at(&doc, key));
        }
        assert_eq!(kind(at(&doc, "predicate_1")), "bool", "{symptoms:?}");
        assert_eq!(kind(at(&doc, "evidence_source")), "string", "{symptoms:?}");
        (out.status.code(), doc)
    };
    let (code, doc) = run(&["config_arch_unsupported"]);
    assert_eq!((code, at(&doc, "predicate_1").repr()), (Some(0), "True".to_string()));
    assert_eq!(strs(at(&doc, "model_plane_standing")), ["config_arch_unsupported"]);
    let (code, doc) = run(&["watchdog_trip"]);
    assert_eq!((code, at(&doc, "predicate_1").repr()), (Some(1), "False".to_string()));
    assert_eq!(strs(at(&doc, "host_plane_ignored")), ["watchdog_trip"]);
    let (code, doc) = run(&["config_arch_unsupported", "not_a_symptom"]);
    assert_eq!((code, at(&doc, "predicate_1").repr()), (Some(1), "False".to_string()));
    assert_eq!(strs(at(&doc, "unknown_symptoms")), ["not_a_symptom"]);

    let s = scratch("events");
    let events = s.0.join("events.jsonl");
    write(
        &events,
        "{\"ts\": \"2026-09-10T05:20:55Z\", \"kind\": \"watchdog_kill_ack\", \"source\": \"mem_watchdog\"}\n{\"ts\": \"2026-09-10T06:00:00Z\", \"kind\": \"earlyoom_kill\", \"source\": \"earlyoom\"}\n",
    );
    let ev = events.to_str().unwrap();
    let windowed = |window: &[&str]| {
        let mut args = vec!["--symptom", "serve_init_immediate_death", "--events", ev];
        args.extend_from_slice(window);
        args.push("--json");
        escalation(&args, Some(&s.0))
    };
    let out = windowed(&["--started-utc", "2026-09-10T05:20:50Z", "--ended-utc", "2026-09-10T05:21:00Z"]);
    let doc = parse(&out);
    assert_eq!(out.status.code(), Some(1), "{}", doc.repr());
    assert_eq!(at(&doc, "predicate_1").repr(), "False");
    assert_eq!(strs(at(&doc, "model_plane_refuted")), ["serve_init_immediate_death"]);
    assert!(strs(at(&doc, "model_plane_standing")).is_empty());
    let kills = match at(&doc, "kill_events_executed") {
        Record::Array(items) => items.clone(),
        other => panic!("{other:?}"),
    };
    assert_eq!(kills.len(), 1, "{}", doc.repr());
    assert_eq!(string(at(&kills[0], "kind")).as_deref(), Some("watchdog_kill_ack"));
    assert_eq!(string(at(&kills[0], "ts")).as_deref(), Some("2026-09-10T05:20:55Z"));
    assert_eq!(string(at(&doc, "evidence_source")).as_deref(), Some(ev));
    let out = windowed(&["--started-utc", "2026-09-10T07:00:00Z", "--ended-utc", "2026-09-10T07:01:00Z"]);
    let doc = parse(&out);
    assert_eq!(out.status.code(), Some(0), "{}", doc.repr());
    assert_eq!(at(&doc, "predicate_1").repr(), "True");
    assert_eq!(strs(at(&doc, "model_plane_standing")), ["serve_init_immediate_death"]);
    assert!(strs(at(&doc, "model_plane_refuted")).is_empty());
    assert!(matches!(at(&doc, "kill_events_executed"), Record::Array(items) if items.is_empty()), "{}", doc.repr());
    assert_eq!(string(at(&doc, "evidence_source")).as_deref(), Some(ev));
    let out = windowed(&[]);
    assert_eq!((out.status.code(), text(&out.stdout)), (Some(2), String::new()));
}

/// `rope_scaling_translate --model-dir D --target-len N --json` (upstream-version-watch `smoke_model.rs:531-560` runs the executable and
/// reads the object): `needed` (bool), `hf_overrides` (an object when needed), `native_max_position_embeddings` (the config's value),
/// `native_source`, `unknowns` and `reasons`. A config without a rope dictionary still answers, with no override.
#[test]
fn rope_scaling_translate_json_keys() {
    let s = scratch("rope");
    let config = s.0.join("model/config.json");
    write(
        &config,
        r#"{"architectures": ["LlamaForCausalLM"], "model_type": "llama", "max_position_embeddings": 4096, "rope_theta": 10000.0, "rope_scaling": {"rope_type": "default"}, "hidden_size": 4096, "num_attention_heads": 32}"#,
    );
    let model = s.0.join("model");
    let run = |target: &str| {
        let out = Command::new(env!("CARGO_BIN_EXE_rope_scaling_translate"))
            .args(["--model-dir", model.to_str().unwrap(), "--target-len", target, "--json"])
            .stdin(Stdio::null())
            .output()
            .unwrap();
        let doc = parse(&out);
        for key in ["hf_overrides", "native_source", "unknowns", "reasons"] {
            at(&doc, key);
        }
        assert_eq!(kind(at(&doc, "needed")), "bool");
        assert_eq!(at(&doc, "native_max_position_embeddings").repr(), "4096");
        doc
    };
    let doc = run("16384");
    assert_eq!(at(&doc, "needed").repr(), "True", "{}", doc.repr());
    assert_eq!(kind(at(&doc, "hf_overrides")), "object", "{}", doc.repr());
    let doc = run("2048");
    assert_eq!(at(&doc, "needed").repr(), "False", "{}", doc.repr());
    write(&config, r#"{"architectures": ["LlamaForCausalLM"], "model_type": "llama", "max_position_embeddings": 4096}"#);
    let doc = run("16384");
    assert_eq!(at(&doc, "needed").repr(), "True", "{}", doc.repr());
    assert_eq!(kind(at(&doc, "hf_overrides")), "null", "{}", doc.repr());
}

/// h11 (evs-rust-261122): the command line of the entry point adversarial-benchmark `campaign_write.rs` runs. `-h` is exit 0 with the
/// usage on stdout, an unknown option is a usage error (exit 2, nothing on stdout), and `--opt=value` is read like `--opt value`.
#[test]
fn escalation_predicate_command_line_h11() {
    let help = escalation(&["-h"], None);
    assert_eq!(help.status.code(), Some(0), "{}", text(&help.stderr));
    assert!(!help.stdout.is_empty(), "the help is on stdout");
    let bad = escalation(&["--no-such-option", "x"], None);
    assert_eq!((bad.status.code(), text(&bad.stdout)), (Some(2), String::new()), "{}", text(&bad.stderr));
    let spaced = escalation(&["--symptom", "config_arch_unsupported", "--json"], None);
    let joined = escalation(&["--symptom=config_arch_unsupported", "--json"], None);
    assert_eq!(spaced.status.code(), Some(0), "{}", text(&spaced.stderr));
    assert_eq!((joined.status.code(), text(&joined.stdout)), (Some(0), text(&spaced.stdout)), "{}", text(&joined.stderr));
}
