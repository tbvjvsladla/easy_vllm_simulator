use agent_runtime_support::{
    json::from_slice_unique,
    serde_json::{self, json, Value},
};
use role_contract::native_install::{self, DECLARATION};
use std::collections::BTreeSet;
use std::fs::{self, Metadata, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Component, Path, PathBuf};
use std::process::ExitCode;

#[path = "native_runtime/report_attempt.rs"]
mod report_attempt;
use report_attempt::{uuid, valid_id, valid_run, RECORD_LIMIT};

const SERVING: &str = ".claude/runtime/native-serving/single";
const PIN: &str = ".claude/skills/adversarial-benchmark/native_guidellm_pin.json";

type Result<T> = std::result::Result<T, ReportError>;

#[derive(Debug)]
enum ReportError {
    Usage(&'static str),
    Failure(&'static str),
}

impl std::fmt::Display for ReportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Usage(message) | Self::Failure(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for ReportError {}

impl From<&'static str> for ReportError {
    fn from(message: &'static str) -> Self {
        Self::Failure(message)
    }
}

impl ReportError {
    fn exit_code(&self) -> ExitCode {
        match self {
            Self::Usage(_) => ExitCode::from(2),
            Self::Failure(_) => ExitCode::FAILURE,
        }
    }
}

fn require(condition: bool, error: &'static str) -> Result<()> {
    condition.then_some(()).ok_or(ReportError::Failure(error))
}

fn text<'a>(record: &'a Value, key: &'static str) -> Result<&'a str> {
    record[key]
        .as_str()
        .filter(|value| !value.is_empty())
        .ok_or(ReportError::Failure(key))
}

fn protected_dir(path: &Path) -> Result<Metadata> {
    let meta =
        fs::symlink_metadata(path).map_err(|_| "protected evidence directory is unavailable")?;
    require(
        meta.is_dir(),
        "protected evidence directory has the wrong type",
    )?;
    native_install::safe_mode(path, &meta, true).map_err(|_| "unsafe evidence directory")?;
    Ok(meta)
}

struct Runtime<'a> {
    root: &'a Path,
}

struct Snapshot {
    path: PathBuf,
    original: Vec<u8>,
    record: Value,
}

impl Runtime<'_> {
    fn directory(&self, relative: &Path) -> Result<Metadata> {
        let mut path = self.root.to_owned();
        let mut meta = protected_dir(&path)?;
        for part in relative.components() {
            let Component::Normal(name) = part else {
                return Err("evidence directory must be root-relative".into());
            };
            path.push(name);
            meta = protected_dir(&path)?;
        }
        Ok(meta)
    }

    fn open(&self, relative: &Path) -> Result<fs::File> {
        let parent = relative.parent().ok_or("evidence must be root-relative")?;
        let name = relative.file_name().ok_or("invalid evidence file name")?;
        self.directory(parent)?;
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(self.root.join(parent).join(name))
            .map_err(|_| "protected evidence file is unavailable")?;
        let meta = file
            .metadata()
            .map_err(|_| "cannot inspect protected evidence file")?;
        require(
            meta.is_file() && meta.nlink() == 1,
            "invalid protected evidence file",
        )?;
        native_install::safe_mode(relative, &meta, true).map_err(|_| "unsafe evidence file")?;
        Ok(file)
    }

    fn bytes(&self, relative: &Path, limit: u64) -> Result<Vec<u8>> {
        let mut bytes = Vec::new();
        self.open(relative)?
            .take(limit + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| "cannot read protected evidence file")?;
        require(
            bytes.len() as u64 <= limit,
            "protected evidence file exceeds the export limit",
        )?;
        Ok(bytes)
    }

    fn record(&self, path: impl AsRef<Path>, limit: u64) -> Result<Snapshot> {
        let path = path.as_ref();
        let original = self.bytes(path, limit)?;
        let record =
            from_slice_unique(&original).map_err(|_| "invalid or ambiguous evidence JSON")?;
        Ok(Snapshot {
            path: path.to_owned(),
            original,
            record,
        })
    }

    fn unchanged(&self, snapshot: &Snapshot) -> Result<()> {
        let mut file = self.open(&snapshot.path)?;
        let mut buffer = [0; 8192];
        for chunk in snapshot.original.chunks(buffer.len()) {
            file.read_exact(&mut buffer[..chunk.len()])
                .map_err(|_| "protected evidence changed during export")?;
            require(
                buffer[..chunk.len()] == *chunk,
                "protected evidence changed during export",
            )?;
        }
        require(
            file.read(&mut buffer[..1]).ok() == Some(0),
            "protected evidence changed during export",
        )
    }

    fn completed_evidence(&self, snapshot: &Snapshot, digest: &Value) -> Result<()> {
        require(
            digest.as_str() == Some(report_attempt::sha256(&snapshot.original).as_str()),
            "protected evidence changed after the producer completed",
        )?;
        self.unchanged(snapshot)
    }
}

struct Scope<'a> {
    campaign: &'a str,
    cell: &'a str,
    run: &'a str,
    mode: &'a str,
    attempt: &'a str,
}

impl<'a> Scope<'a> {
    fn parse(args: &'a [String]) -> Result<Self> {
        let [campaign, cell, run, mode, attempt] = args else {
            return Err(ReportError::Usage(report_attempt::USAGE));
        };
        if !(valid_id(campaign)
            && valid_id(cell)
            && valid_id(attempt)
            && valid_run(run)
            && matches!(mode.as_str(), "full" | "lite"))
        {
            return Err(ReportError::Usage("unsupported Native report scope"));
        }
        Ok(Self {
            campaign,
            cell,
            run,
            mode,
            attempt,
        })
    }

    fn matches(&self, record: &Value, campaign_key: &str, run_key: &str) -> bool {
        record[campaign_key] == self.campaign && record[run_key] == self.run
    }

    fn scoped_dir(&self, base: &str) -> PathBuf {
        Path::new(base)
            .join(self.campaign)
            .join(self.cell)
            .join(self.run)
    }
}

fn current_run(
    scope: &Scope<'_>,
    owner: &Value,
    proof: &Value,
    node: &Value,
    boot: &str,
) -> Result<(String, String)> {
    // These records identify the producer of completed evidence. C1 admission stays with the bench owner.
    require(
        uuid(boot)
            && owner["boot_id"] == boot
            && owner["schema_version"] == 1
            && owner["kind"] == "native_single_owner"
            && owner["node"] == *node
            && owner["cell"] == scope.cell
            && scope.matches(owner, "campaign_id", "run_id")
            && proof["kind"] == "native_serve_admission"
            && proof["schema_version"] == 1
            && proof["node"] == *node
            && proof["topology"] == "single"
            && proof["cell"] == scope.cell
            && scope.matches(proof, "campaign_id", "run_id")
            && proof["protection"]["c1_active"] == true
            && proof["health"]["http_status"] == 200
            && proof["inference"]["ok"] == true,
        "Native evidence is stale or belongs to a different serving run",
    )?;
    let pid = proof["process"]["pid"]
        .as_u64()
        .filter(|n| *n > 1)
        .ok_or("invalid report process identity")?;
    let pgid = proof["process"]["pgid"]
        .as_u64()
        .filter(|n| *n > 1)
        .ok_or("invalid report process group")?;
    let start = text(&proof["process"], "starttime")?;
    require(
        start.parse::<u64>().is_ok_and(|n| n > 0),
        "invalid report process start",
    )?;
    let port = proof["port"]
        .as_u64()
        .and_then(|port| u16::try_from(port).ok())
        .filter(|port| *port > 0)
        .ok_or("invalid recorded report endpoint")?;
    Ok((
        format!("{pid}:{pgid}:{start}"),
        format!("http://127.0.0.1:{port}"),
    ))
}

fn full_sample(sample: &Value, endpoint: &str, route: &Value, model: &str) -> Result<Value> {
    let config = &sample["config"];
    let backend = &config["backend"];
    require(
        sample["type_"] == "generative_benchmark"
            && backend["kind"] == "openai_http"
            && backend["target"] == endpoint
            && backend["request_format"] == *route
            && backend["model"] == model,
        "GuideLLM measurement does not match the recorded Native benchmark",
    )?;
    let start = sample["start_time"]
        .as_f64()
        .ok_or("missing GuideLLM measurement start")?;
    let end = sample["end_time"]
        .as_f64()
        .ok_or("missing GuideLLM measurement end")?;
    require(
        start.is_finite() && end.is_finite() && end >= start,
        "invalid GuideLLM measurement interval",
    )?;
    let id = text(config, "id_")?;
    let run = text(config, "run_id")?;
    require(
        uuid(id) && uuid(run),
        "invalid GuideLLM measurement identity",
    )?;
    let metrics = &sample["metrics"];
    let count = |key| {
        metrics["request_totals"][key]
            .as_u64()
            .ok_or("invalid GuideLLM request count")
    };
    let measurement = |value: &Value| {
        if value.is_null() {
            return Ok(None);
        }
        value
            .as_f64()
            .filter(|value| value.is_finite() && *value >= 0.0)
            .map(Some)
            .ok_or("invalid GuideLLM measurement value")
    };
    Ok(json!({
        "benchmark_id": id, "tool_run_id": run,
        "successful_requests": count("successful")?, "errored_requests": count("errored")?,
        "incomplete_requests": count("incomplete")?,
        "mean_output_tokens_per_second": measurement(&metrics["output_tokens_per_second"]["successful"]["mean"])?,
        "median_time_to_first_token_ms": measurement(&metrics["time_to_first_token_ms"]["successful"]["median"])?,
    }))
}

fn full_report(
    scope: &Scope<'_>,
    report: &Value,
    tool: &Value,
    health: &Value,
    pin: &Value,
    binding: &ReportBinding<'_>,
) -> Result<Value> {
    // The tracked identity names no version (D7 · plan_26120817): the run's own sidecar records the measured
    // installed version, and the report must carry the same one.
    let version = text(tool, "version")?;
    let backend = &report["config"]["spec"]["backend"];
    let route = &tool["endpoint"];
    let model = text(backend, "model")?;
    require(
        pin["distribution"] == "guidellm"
            && pin.get("version").is_none()
            && tool["tool"] == "guidellm"
            && tool["execution_plane"] == "native"
            && scope.matches(tool, "native_campaign_id", "native_run_id")
            && tool["native_process_id"] == binding.process
            && tool["tool_origin"] == text(pin, "origin")?
            && tool["native_supervisor"] == text(pin, "supervisor")?
            && report["metadata"]["version"] == 2
            && report["metadata"]["guidellm_version"] == version
            && backend["kind"] == "openai_http"
            && backend["target"] == binding.endpoint
            && backend["request_format"] == *route
            && route.as_str().is_some_and(|s| s.starts_with("/v1/"))
            && health["schema_version"] == 1
            && health["provenance"] == "measured"
            && health["checked_after"] == "bench"
            && health["serve_plane"] == "native"
            && health["config"] == scope.cell
            && scope.matches(health, "native_campaign_id", "native_run_id")
            && health["host_endpoint"] == binding.endpoint,
        "Native full report and its D34 companions do not agree",
    )?;
    let alive = health["server_alive_at_bench_end"]
        .as_bool()
        .ok_or("full post-health verdict is missing")?;
    let samples = report["benchmarks"]
        .as_array()
        .filter(|samples| !samples.is_empty())
        .ok_or("GuideLLM report has no measurements")?;
    let mut ids = BTreeSet::new();
    let measurements = samples
        .iter()
        .map(|sample| {
            require(
                ids.insert(text(&sample["config"], "id_")?),
                "duplicate GuideLLM measurement identity",
            )?;
            full_sample(sample, binding.endpoint, route, model)
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(
        json!({"tool": "guidellm", "tool_version": version, "server_alive_at_bench_end": alive, "measurements": measurements}),
    )
}

struct ReportBinding<'a> {
    process: &'a str,
    endpoint: &'a str,
}

fn lite_report(
    scope: &Scope<'_>,
    raw: &Value,
    binding: &ReportBinding<'_>,
    boot: &str,
) -> Result<Value> {
    let measured = text(raw, "measured_utc")?;
    measured
        .is_ascii()
        .then(|| terraforming_runtime::relay::core::parse_utc(measured))
        .flatten()
        .ok_or("invalid lite measurement time")?;
    let verdict = text(raw, "lite_verdict")?;
    let expected = match verdict {
        "PASS" => 0,
        "measurement_path_failed" => 6,
        "server_failed" => 7,
        _ => return Err("unsupported lite verdict".into()),
    };
    require(
        raw["serve_plane"] == "native"
            && raw["topology"] == "single"
            && raw["config_name"] == scope.cell
            && scope.matches(raw, "native_campaign_id", "native_run_id")
            && raw["native_process_id"] == binding.process
            && raw["native_boot_id"] == boot
            && raw["host_endpoint"] == binding.endpoint
            && raw["lite_exit"] == expected,
        "Native lite report is stale, foreign or inconsistent",
    )?;
    let burst = raw["burst_n"]
        .as_u64()
        .filter(|burst| *burst > 0)
        .ok_or("invalid lite burst size")?;
    Ok(
        json!({"lite_verdict": verdict, "lite_exit": expected, "burst_n": burst, "measured_utc": measured}),
    )
}

fn export(
    runtime: &Runtime<'_>,
    declaration: &Value,
    scope: &Scope<'_>,
    boot: &str,
) -> Result<Value> {
    let declared = runtime.record(DECLARATION, RECORD_LIMIT)?;
    require(
        declared.record == *declaration,
        "installed declaration changed during export",
    )?;
    let active_path = Path::new("campaigns/ACTIVE");
    let active = runtime.bytes(active_path, RECORD_LIMIT)?;
    require(
        std::str::from_utf8(&active).is_ok_and(|id| id.trim() == scope.campaign),
        "Native report campaign is inactive",
    )?;

    let owner = runtime.record(Path::new(SERVING).join("active.json"), RECORD_LIMIT)?;
    let proof = runtime.record(
        scope.scoped_dir(SERVING).join("serve-proof.json"),
        RECORD_LIMIT,
    )?;
    let (process, endpoint) = current_run(
        scope,
        &owner.record,
        &proof.record,
        &declaration["node"],
        boot,
    )?;

    let dir = report_attempt::directory(scope.campaign, scope.cell, scope.run, scope.attempt);
    let meta = runtime.directory(&dir)?;
    require(
        meta.mode() & 0o077 == 0,
        "report attempt directory must be owner-only",
    )?;
    let binding = ReportBinding {
        process: &process,
        endpoint: &endpoint,
    };
    let receipt = runtime.record(dir.join(report_attempt::RECEIPT), RECORD_LIMIT)?;
    let receipt_exit = receipt.record["exit"]
        .as_i64()
        .and_then(|code| i32::try_from(code).ok())
        .filter(|code| report_attempt::completed(scope.mode, *code))
        .ok_or("Native benchmark attempt did not complete")?;
    require(
        Path::new(text(&receipt.record, "attempt_path")?) == dir
            && receipt.record["mode"] == scope.mode,
        "Native benchmark completion belongs to a different attempt",
    )?;
    let digests = &receipt.record["evidence_sha256"];
    let file = |prefix| report_attempt::evidence_path(&dir, prefix, scope.cell);
    let record_evidence = |prefix| {
        let (_, limit) = report_attempt::evidence(scope.mode)
            .iter()
            .find(|(name, _)| *name == prefix)
            .ok_or("invalid native benchmark evidence kind")?;
        runtime.record(file(prefix), *limit)
    };
    let other = if scope.mode == "full" {
        "lite_raw"
    } else {
        "guidellm"
    };
    require(
        fs::symlink_metadata(runtime.root.join(file(other)))
            .is_err_and(|error| error.kind() == io::ErrorKind::NotFound),
        "report attempt contains conflicting benchmark grades",
    )?;
    let (source, report) = if scope.mode == "full" {
        let source = record_evidence("guidellm")?;
        let tool = record_evidence("bench_tool")?;
        let health = record_evidence("post_health")?;
        let pin = runtime.record(PIN, RECORD_LIMIT)?;
        let report = full_report(
            scope,
            &source.record,
            &tool.record,
            &health.record,
            &pin.record,
            &binding,
        )?;
        runtime.completed_evidence(&tool, &digests["bench_tool"])?;
        runtime.completed_evidence(&health, &digests["post_health"])?;
        runtime.unchanged(&pin)?;
        (source, report)
    } else {
        let source = record_evidence("lite_raw")?;
        let report = lite_report(scope, &source.record, &binding, boot)?;
        require(
            report["lite_exit"] == receipt_exit,
            "Native lite verdict disagrees with producer exit status",
        )?;
        (source, report)
    };
    let source_prefix = if scope.mode == "full" {
        "guidellm"
    } else {
        "lite_raw"
    };
    runtime.completed_evidence(&source, &digests[source_prefix])?;
    runtime.unchanged(&receipt)?;
    runtime.unchanged(&proof)?;
    runtime.unchanged(&declared)?;
    runtime.unchanged(&owner)?;
    require(
        runtime.bytes(active_path, RECORD_LIMIT)? == active,
        "active campaign changed during export",
    )?;
    Ok(json!({
        "schema_version": 1, "kind": "native_runtime_report",
        "shared_workspace": declaration["workspace"], "topology": "single",
        "node_id": declaration["node"], "role": declaration["role"],
        "source_revision": declaration["revision"],
        "campaign_id": scope.campaign, "cell": scope.cell, "run_id": scope.run,
        "benchmark_mode": scope.mode, "attempt": scope.attempt, "source_report": source.path,
        "report": report,
    }))
}

fn run() -> Result<()> {
    let mut argv = std::env::args_os();
    let invoked = PathBuf::from(
        argv.next()
            .ok_or(ReportError::Usage("missing executable path"))?,
    );
    let args = argv
        .map(|arg| {
            arg.into_string()
                .map_err(|_| ReportError::Usage("invalid UTF-8 arguments"))
        })
        .collect::<Result<Vec<_>>>()?;
    if matches!(args.as_slice(), [help] if help == "--help") {
        writeln!(io::stdout().lock(), "{}", report_attempt::USAGE)
            .map_err(|_| "cannot write report usage to stdout")?;
        return Ok(());
    }
    let scope = Scope::parse(&args)?;
    let exe =
        std::env::current_exe().map_err(|_| "cannot identify the running export executable")?;
    if invoked != exe || !native_install::clean_absolute(&invoked) {
        return Err(ReportError::Usage(
            "invoke the exact absolute protected export executable",
        ));
    }
    let root = exe
        .ancestors()
        .nth(Path::new(report_attempt::RELEASE).components().count())
        .filter(|root| root.join(report_attempt::RELEASE) == exe)
        .ok_or("export executable is outside the installed layout")?;
    let declaration =
        native_install::load(root).map_err(|_| "invalid or unprotected Native installation")?;
    native_install::elf(&exe, Some(root)).map_err(|_| "invalid protected export executable")?;
    let installed =
        fs::symlink_metadata(&exe).map_err(|_| "installed export executable is unavailable")?;
    let running =
        fs::metadata("/proc/self/exe").map_err(|_| "running export identity is unavailable")?;
    require(
        (installed.dev(), installed.ino()) == (running.dev(), running.ino()),
        "installed export executable does not match the running executable",
    )?;
    let boot = fs::read_to_string("/proc/sys/kernel/random/boot_id")
        .map_err(|_| "kernel boot identity is unavailable")?;
    let report = export(&Runtime { root }, &declaration, &scope, boot.trim())?;
    let mut output = serde_json::to_vec(&report).map_err(|_| "cannot serialize report")?;
    output.push(b'\n');
    io::stdout()
        .lock()
        .write_all(&output)
        .map_err(|_| "cannot write report to stdout")?;
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("native_runtime_report: {error}");
            error.exit_code()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn report_keeps_usage_and_evidence_failures_distinct() {
        assert_eq!(
            Scope::parse(&[]).err().unwrap().exit_code(),
            ExitCode::from(2)
        );
        let args = ["camp", "cell", "not-a-run", "full", "attempt"].map(String::from);
        assert_eq!(
            Scope::parse(&args).err().unwrap().exit_code(),
            ExitCode::from(2)
        );
        let check = require(false, "Native benchmark attempt did not complete");
        assert_eq!(check.unwrap_err().exit_code(), ExitCode::FAILURE);
    }

    #[test]
    fn completed_report_evidence_requires_the_producers_original_bytes() {
        let root = std::env::temp_dir().join(format!("native-report-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
        let runtime = Runtime { root: &root };
        let relative = Path::new("evidence.json");
        fs::write(root.join(relative), br#"{"count":1}"#).unwrap();
        fs::set_permissions(root.join(relative), fs::Permissions::from_mode(0o600)).unwrap();
        let original = runtime.record(relative, RECORD_LIMIT).unwrap();
        let digest = json!(report_attempt::sha256(&original.original));
        assert!(runtime.completed_evidence(&original, &digest).is_ok());
        assert!(runtime.completed_evidence(&original, &Value::Null).is_err());

        fs::write(root.join(relative), br#"{"count":2}"#).unwrap();
        let edited = runtime.record(relative, RECORD_LIMIT).unwrap();
        assert!(runtime.completed_evidence(&edited, &digest).is_err());
        assert!(runtime.completed_evidence(&original, &digest).is_err());
        fs::remove_dir_all(root).unwrap();
    }
}
