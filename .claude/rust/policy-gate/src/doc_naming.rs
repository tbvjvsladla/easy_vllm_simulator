//! The naming SSOT shim (`doc_naming.sh`; implementation in neither place here). Prose names:
//! The native wiki-doc-naming owner via its JSON CLI. Bench names: the
//! adversarial-benchmark Rust owner through its `bench_reporting_api.sh evaluate-jsonl` transport. Owner absent =
//! fail loud; there is no local fallback implementation.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use agent_runtime_support::serde_json::{Map, Value};

use crate::pytext::{MapExt, ValueExt};

const PROSE_OWNER_REL: &str = ".claude/skills/wiki-desk/rust/target/release/wiki-doc-naming";

/// The Python exception a naming call raised.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NamingError {
    /// `NamingCollisionExhausted` (a `ValueError`).
    CollisionExhausted(String),
    /// `NamingSourceUnreadable` (a `ValueError`).
    SourceUnreadable(String),
    /// Any other `ValueError` reported by the prose owner.
    Value(String),
    /// Transport/owner failure (`RuntimeError` / `ImportError` / other class), class name + message.
    Other(String, String),
}

impl NamingError {
    pub fn class(&self) -> &str {
        match self {
            NamingError::CollisionExhausted(_) => "NamingCollisionExhausted",
            NamingError::SourceUnreadable(_) => "NamingSourceUnreadable",
            NamingError::Value(_) => "ValueError",
            NamingError::Other(c, _) => c,
        }
    }
    pub fn message(&self) -> &str {
        match self {
            NamingError::CollisionExhausted(m)
            | NamingError::SourceUnreadable(m)
            | NamingError::Value(m) => m,
            NamingError::Other(_, m) => m,
        }
    }
    /// `isinstance(e, ValueError)`.
    pub fn is_value_error(&self) -> bool {
        !matches!(self, NamingError::Other(_, _))
    }
}

impl std::fmt::Display for NamingError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message())
    }
}

/// The loaded shim (what importing `doc_naming` produced): owners located, patterns read.
#[derive(Clone)]
pub struct DocNaming {
    pub repo: PathBuf,
    prose_owner: PathBuf,
    pub bench_launcher: PathBuf,
    /// `DATED_DOC_TYPES`.
    pub dated_doc_types: Vec<String>,
    /// Python spellings of the owner patterns (`(?<x>` -> `(?P<x>`): topic, dated_doc, report.
    pub topic_pattern: String,
    pub dated_doc_pattern: String,
    pub report_pattern: String,
    /// `BENCH_KIND_DEFAULT_EXT`.
    pub bench_kind_default_ext: Value,
}

fn get<'a>(v: &'a Value, k: &str) -> Option<&'a Value> {
    match v {
        Value::Object(d) => d.get(k),
        _ => None,
    }
}

fn text(v: Option<&Value>) -> Option<String> {
    match v {
        Some(Value::String(s)) => Some(s.clone()),
        _ => None,
    }
}

impl DocNaming {
    /// Load the shim for repository `repo` (the import-time work of the Python module).
    pub fn load(repo: &Path) -> Result<DocNaming, NamingError> {
        let bench_launcher = std::env::var_os("BENCH_REPORTING_API_LAUNCHER")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                repo.join(".claude/skills/adversarial-benchmark/scripts/bench_reporting_api.sh")
            });
        if !bench_launcher.is_file() {
            return Err(NamingError::Other(
                "ImportError".into(),
                format!(
                    "doc_naming: bench naming SSOT missing at {} -- this shim re-exports it and must not substitute its own copy (plan_26090410 P0.5b)",
                    bench_launcher.display()
                ),
            ));
        }
        let mut me = DocNaming {
            repo: repo.to_path_buf(),
            prose_owner: repo.join(PROSE_OWNER_REL),
            bench_launcher,
            dated_doc_types: vec![],
            topic_pattern: String::new(),
            dated_doc_pattern: String::new(),
            report_pattern: String::new(),
            bench_kind_default_ext: Value::Null,
        };
        let constants = me.bench_run("constants", None)?;
        let constants = agent_runtime_support::serde_json::from_str::<Value>(&constants)
            .map_err(|e| NamingError::Other("JSONDecodeError".into(), e.to_string()))?;
        if !matches!(constants, Value::Object(_)) {
            return Err(NamingError::Other(
                "RuntimeError".into(),
                "reporting native constants are not an object".into(),
            ));
        }
        me.bench_kind_default_ext = get(&constants, "BENCH_KIND_DEFAULT_EXT")
            .cloned()
            .unwrap_or(Value::Null);
        if !me.prose_owner.is_file() {
            return Err(NamingError::Other(
                "ImportError".into(),
                format!(
                    "doc_naming: prose naming SSOT missing at {}",
                    me.prose_owner.display()
                ),
            ));
        }
        let p = me.prose_run(&["--patterns".to_string()])?;
        let py = |k: &str| text(get(&p, k)).map(|s| s.replace("(?<", "(?P<"));
        me.topic_pattern =
            py("topic").ok_or_else(|| NamingError::Other("KeyError".into(), "'topic'".into()))?;
        me.dated_doc_pattern = py("dated_doc")
            .ok_or_else(|| NamingError::Other("KeyError".into(), "'dated_doc'".into()))?;
        me.report_pattern =
            py("report").ok_or_else(|| NamingError::Other("KeyError".into(), "'report'".into()))?;
        me.dated_doc_types = match get(&p, "dated_doc_types") {
            Some(Value::Array(items)) => items.iter().filter_map(|x| text(Some(x))).collect(),
            _ => {
                return Err(NamingError::Other(
                    "KeyError".into(),
                    "'dated_doc_types'".into(),
                ))
            }
        };
        Ok(me)
    }

    fn prose_run(&self, args: &[String]) -> Result<Value, NamingError> {
        let out = Command::new(&self.prose_owner)
            .args(args)
            .stdin(Stdio::null())
            .output()
            .map_err(|e| NamingError::Other("OSError".into(), e.to_string()))?;
        let code = out.status.code().unwrap_or(-1);
        let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
        if !(code == 0 || code == 3) || crate::pytext::strip(&stdout).is_empty() {
            let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
            return Err(NamingError::Other(
                "RuntimeError".into(),
                format!(
                    "wiki-doc-naming failed (exit {code}): {}",
                    crate::pytext::strip(&stderr)
                ),
            ));
        }
        agent_runtime_support::serde_json::from_str::<Value>(&stdout)
            .map_err(|e| NamingError::Other("JSONDecodeError".into(), e.to_string()))
    }

    fn prose_call(&self, function: &str, args: Vec<Value>) -> Result<Value, NamingError> {
        let payload = agent_runtime_support::json::python_default(&Value::Array(args));
        let out = self.prose_run(&[function.to_string(), payload])?;
        if matches!(get(&out, "ok"), Some(v) if v.is_truthy()) {
            return Ok(get(&out, "value").cloned().unwrap_or(Value::Null));
        }
        let message = get(&out, "message")
            .map(crate::pytext::display)
            .unwrap_or_else(|| "None".into());
        if text(get(&out, "error")).as_deref() == Some("NamingCollisionExhausted") {
            return Err(NamingError::CollisionExhausted(message));
        }
        Err(NamingError::Value(message))
    }

    fn bench_run(&self, command: &str, payload: Option<&str>) -> Result<String, NamingError> {
        let mut child = Command::new("bash")
            .arg(&self.bench_launcher)
            .arg(command)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| NamingError::Other("OSError".into(), e.to_string()))?;
        {
            use std::io::Write;
            let mut stdin = child.stdin.take().unwrap();
            if let Some(p) = payload {
                let _ = stdin.write_all(p.as_bytes());
            }
        }
        let out = child
            .wait_with_output()
            .map_err(|e| NamingError::Other("OSError".into(), e.to_string()))?;
        let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
        if !out.status.success() || !stderr.is_empty() {
            return Err(NamingError::Other(
                "RuntimeError".into(),
                format!(
                    "reporting native transport failed ({}): {}",
                    out.status.code().unwrap_or(-1),
                    crate::pytext::strip(&stderr)
                ),
            ));
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }

    /// One `doc_naming.<function>` row of the bench owner (`reporting_native._call`). Stderr the owner reports is
    /// returned alongside the value (the Python bridge wrote it to `sys.stderr`).
    pub fn bench_call(
        &self,
        function: &str,
        arguments: Map<String, Value>,
    ) -> Result<(Value, String), NamingError> {
        let mut row = Map::new();
        row.set("id", Value::String("call".to_string()));
        row.set("operation", Value::String(format!("doc_naming.{function}")));
        row.set("arguments", Value::Object(arguments));
        let line = agent_runtime_support::json::python_default(&Value::Object(row));
        let out = self.bench_run("evaluate-jsonl", Some(&(line + "\n")))?;
        let records: Vec<&str> = out
            .lines()
            .filter(|l| !crate::pytext::strip(l).is_empty())
            .collect();
        if records.len() != 1 {
            return Err(NamingError::Other(
                "RuntimeError".into(),
                format!(
                    "reporting native transport returned {} rows, expected one",
                    records.len()
                ),
            ));
        }
        let rec = agent_runtime_support::serde_json::from_str::<Value>(records[0])
            .map_err(|e| NamingError::Other("JSONDecodeError".into(), e.to_string()))?;
        let kind = text(get(&rec, "kind"));
        if text(get(&rec, "id")).as_deref() != Some("call")
            || !matches!(kind.as_deref(), Some("value") | Some("exception"))
        {
            return Err(NamingError::Other(
                "RuntimeError".into(),
                "reporting native transport returned the wrong row".into(),
            ));
        }
        let stderr = text(get(&rec, "stderr")).unwrap_or_default();
        if kind.as_deref() == Some("exception") {
            let name = text(get(&rec, "type")).unwrap_or_default();
            let message = text(get(&rec, "message")).unwrap_or_default();
            return Err(match name.as_str() {
                "NamingCollisionExhausted" => NamingError::CollisionExhausted(message),
                "NamingSourceUnreadable" => NamingError::SourceUnreadable(message),
                "ValueError" => NamingError::Value(message),
                _ => NamingError::Other(name, message),
            });
        }
        let value = get(&rec, "value").cloned().ok_or_else(|| {
            NamingError::Other(
                "RuntimeError".into(),
                "reporting native transport returned no value".into(),
            )
        })?;
        Ok((value, stderr))
    }

    // prose naming (TS owner)

    pub fn validate_topic(&self, topic: &str) -> Result<(), NamingError> {
        self.prose_call("validate_topic", vec![s(topic)])
            .map(|_| ())
    }

    pub fn is_dated_doc_basename(
        &self,
        doc_type: &str,
        basename: &str,
    ) -> Result<bool, NamingError> {
        self.prose_call("is_dated_doc_basename", vec![s(doc_type), s(basename)])
            .map(|v| v.is_truthy())
    }

    /// `dated_doc_basename(doc_type, generated_utc, topic, existing_basenames, ext)`.
    pub fn dated_doc_basename(
        &self,
        doc_type: &str,
        generated_utc: &Value,
        topic: &str,
        existing: &[String],
        ext: &str,
    ) -> Result<String, NamingError> {
        let mut ex = existing.to_vec();
        ex.sort();
        let v = self.prose_call(
            "dated_doc_basename",
            vec![
                s(doc_type),
                generated_utc.clone(),
                s(topic),
                Value::Array(ex.iter().map(|x| s(x)).collect()),
                s(ext),
            ],
        )?;
        Ok(crate::pytext::display(&v))
    }

    pub fn simlog_dirname(
        &self,
        generated_utc: &Value,
        topic: &str,
        existing: &[String],
    ) -> Result<String, NamingError> {
        let mut ex = existing.to_vec();
        ex.sort();
        let v = self.prose_call(
            "simlog_dirname",
            vec![
                generated_utc.clone(),
                s(topic),
                Value::Array(ex.iter().map(|x| s(x)).collect()),
            ],
        )?;
        Ok(crate::pytext::display(&v))
    }

    pub fn report_basename(&self, name: &str, ext: &str) -> Result<String, NamingError> {
        let v = self.prose_call("report_basename", vec![s(name), s(ext)])?;
        Ok(crate::pytext::display(&v))
    }

    // bench naming (Rust owner, re-exported)

    /// `kst_tokens(generated_utc)` -> (YYMMDDHH, MM, SS).
    pub fn kst_tokens(
        &self,
        generated_utc: &Value,
    ) -> Result<(String, String, String), NamingError> {
        let mut a = Map::new();
        a.set("generated_utc", generated_utc.clone());
        let (v, _err) = self.bench_call("kst_tokens", a)?;
        match v {
            Value::Array(items) if items.len() == 3 => {
                let t: Vec<String> = items.iter().map(crate::pytext::display).collect();
                Ok((t[0].clone(), t[1].clone(), t[2].clone()))
            }
            _ => Err(NamingError::Other(
                "ValueError".into(),
                "kst_tokens returned a non-triple".into(),
            )),
        }
    }

    pub fn gpu_key(&self, gpu_model: &Value) -> Result<String, NamingError> {
        let mut a = Map::new();
        a.set("gpu_model", gpu_model.clone());
        self.bench_call("gpu_key", a)
            .map(|(v, _)| crate::pytext::display(&v))
    }

    pub fn measurement_ts(&self, text: &Value) -> Result<Value, NamingError> {
        let mut a = Map::new();
        a.set("text", text.clone());
        self.bench_call("measurement_ts", a).map(|(v, _)| v)
    }

    pub fn scan_bench_dir(
        &self,
        out_dir: &str,
        kind: Option<&str>,
    ) -> Result<(Value, String), NamingError> {
        let mut a = Map::new();
        a.set("out_dir", s(out_dir));
        if let Some(k) = kind {
            a.set("kind", s(k));
        }
        self.bench_call("scan_bench_dir", a)
    }

    /// `bench_filename(kind, meta, generated_utc, existing=?, ext=?)`.
    pub fn bench_filename(
        &self,
        kind: &str,
        meta: &Value,
        generated_utc: &Value,
        existing: Option<&Value>,
        ext: Option<&str>,
    ) -> Result<(Value, String), NamingError> {
        let mut a = Map::new();
        a.set("kind", s(kind));
        a.set("meta", meta.clone());
        a.set("generated_utc", generated_utc.clone());
        if let Some(e) = existing {
            a.set("existing", e.clone());
        }
        if let Some(x) = ext {
            a.set("ext", s(x));
        }
        self.bench_call("bench_filename", a)
    }
}

fn s(t: &str) -> Value {
    Value::String(t.to_string())
}

fn opt_utc(t: Option<&str>) -> Value {
    t.map(s).unwrap_or(Value::Null)
}

/// `_self_test()`; Err = the AssertionError / exception text.
pub fn self_test(dn: &DocNaming) -> Result<(), String> {
    let req = |c: bool, m: &str| {
        if c {
            Ok(())
        } else {
            Err(format!("AssertionError: {m}"))
        }
    };
    let e = |x: NamingError| format!("{}: {}", x.class(), x.message());
    for utc in [
        Some("2026-07-24T16:22:29Z"),
        Some("2026-07-15T21:21:33Z"),
        Some("2026-12-31T15:00:00Z"),
        Some("2026-02-29T00:00:00Z"),
        None,
        Some("garbage"),
    ] {
        let v = opt_utc(utc);
        let prose = dn.prose_call("kst_tokens", vec![v.clone()]).map_err(e)?;
        let prose: Vec<String> = match prose {
            Value::Array(items) => items.iter().map(crate::pytext::display).collect(),
            _ => vec![],
        };
        let b = dn.kst_tokens(&v).map_err(e)?;
        req(
            prose == vec![b.0, b.1, b.2],
            &format!(
                "KST 교차검증 불일치: {}",
                utc.map(crate::pytext::repr)
                    .unwrap_or_else(|| "None".into())
            ),
        )?;
    }
    req(
        dn.dated_doc_basename(
            "plan",
            &s("2026-07-25T06:58:00Z"),
            "하네스_루프_구조개선",
            &[],
            "md",
        )
        .map_err(e)?
            == "plan_26072515_하네스_루프_구조개선.md",
        "plan",
    )?;
    req(
        dn.dated_doc_basename(
            "testlog",
            &s("2026-07-25T06:58:29Z"),
            "구조개선",
            &["testlog_26072515_구조개선.md".into()],
            "md",
        )
        .map_err(e)?
            == "testlog_26072515_58_29_구조개선.md",
        "collision",
    )?;
    match dn.dated_doc_basename(
        "testlog",
        &s("2026-07-25T06:58:29Z"),
        "구조개선",
        &[
            "testlog_26072515_구조개선.md".into(),
            "testlog_26072515_58_29_구조개선.md".into(),
        ],
        "md",
    ) {
        Err(NamingError::CollisionExhausted(_)) => {}
        Err(x) => return Err(e(x)),
        Ok(_) => return Err("AssertionError: expected NamingCollisionExhausted".into()),
    }
    req(
        dn.dated_doc_pattern.contains("(?P<hour>") && dn.dated_doc_pattern.contains("(?P<topic>"),
        "lineage 가 읽는 그룹 이름",
    )?;
    req(
        dn.is_dated_doc_basename("testlog", "testlog_26072515_58_29_구조개선.md")
            .map_err(e)?
            && !dn
                .is_dated_doc_basename("plan", "testlog_26072515_구조개선.md")
                .map_err(e)?,
        "is_dated",
    )?;
    req(
        dn.simlog_dirname(&s("2026-06-21T12:21:00Z"), "vLLM0.22.1_KV클램프_시뮬", &[])
            .map_err(e)?
            == "26062121_vLLM0.22.1_KV클램프_시뮬",
        "simlog",
    )?;
    req(
        dn.report_basename("perf_26082421_qwen3.8-27b_레시피별_성능", "html")
            .map_err(e)?
            == "perf_26082421_qwen3.8-27b_레시피별_성능.html",
        "report",
    )?;
    match dn.report_basename("rtxpro6000-benchmark-explorer", "html") {
        Err(x) if x.is_value_error() => {}
        Err(x) => return Err(e(x)),
        Ok(_) => return Err("AssertionError: expected ValueError".into()),
    }
    // re-export, not copy: this module has no bench naming implementation of its own (every bench call above went
    // through the owner's transport).
    Ok(())
}

/// The `clap` command: `--self-test` alone (`-h` = help on stdout, exit 0; a usage error = clap's message on stderr,
/// exit 2).
fn command() -> clap::Command {
    clap::Command::new("doc_naming.sh")
        .about("Rust launcher that reads the naming SSOTs (wiki-desk doc_naming.ts, bench_reporting_api.sh)")
        .arg(
            clap::Arg::new("self_test")
                .long("self-test")
                .action(clap::ArgAction::SetTrue)
                .help("check both naming owners and exit"),
        )
}

/// The whole `doc_naming.sh` command line: (stdout, stderr, exit code). No argument prints the help on stderr (exit 2).
pub fn main_cli(argv: &[String]) -> (String, String, i32) {
    let argv0 = argv.first().cloned().unwrap_or_default();
    let script = crate::cli::script_path(&argv0, "doc_naming.sh");
    let mut repo = script.clone();
    for _ in 0..4 {
        repo.pop();
    }
    let dn = match DocNaming::load(&repo) {
        Ok(d) => d,
        Err(x) => {
            return (
                String::new(),
                format!(
                    "doc_naming: cannot load the naming sources: {}: {}\n",
                    x.class(),
                    x.message()
                ),
                1,
            )
        }
    };
    let mut cmd = command();
    let args = argv.iter().skip(1).map(String::as_str);
    let matches = match cmd.try_get_matches_from_mut(std::iter::once("doc_naming.sh").chain(args)) {
        Ok(m) => m,
        Err(e) if !e.use_stderr() => return (e.render().to_string(), String::new(), 0),
        Err(e) => return (String::new(), e.render().to_string(), 2),
    };
    if matches.get_flag("self_test") {
        return match self_test(&dn) {
            Ok(()) => (
                "[doc_naming shim] self-test PASS\n".into(),
                String::new(),
                0,
            ),
            Err(t) => (
                String::new(),
                format!("doc_naming: self-test failed: {t}\n"),
                1,
            ),
        };
    }
    (String::new(), cmd.render_help().to_string(), 2)
}
