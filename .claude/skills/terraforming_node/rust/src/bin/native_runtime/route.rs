use super::*;
use std::{
    io::{Read, Write},
    os::unix::{fs::DirBuilderExt, process::ExitStatusExt},
};

fn shell(root: &Path, skill: &str, script: &str) -> Command {
    let mut cmd = command("/bin/bash");
    cmd.current_dir(root)
        .env("TMPDIR", root.join(INSTALL).join("tmp"))
        .arg(root.join(skill).join("scripts").join(script));
    cmd
}

fn id(value: &str) -> io::Result<()> {
    require_input(
        report_attempt::valid_id(value),
        "invalid Native cell, campaign, or run identifier",
    )
}

fn private_path(root: &Path, value: &str, parent: &str) -> io::Result<PathBuf> {
    let path = Path::new(value);
    let path = if path.is_absolute() {
        path.to_owned()
    } else {
        root.join(path)
    };
    let parent = root.join(parent);
    require_input(
        !path.starts_with(root.join("output/single/benchlog/native_resource")),
        "Native output paths cannot address HITL state",
    )?;
    require_input(
        clean_absolute(&path) && path.starts_with(&parent) && path != parent,
        format!("Native path must be a child of {}", parent.display()),
    )?;
    // The install entry checked the existing tree. A planned leaf may be absent.
    Ok(path)
}

fn bench_output(root: &Path, value: &str) -> io::Result<PathBuf> {
    let path = private_path(root, value, "output/single/benchlog")?;
    require_input(
        !path.starts_with(root.join(report_attempt::BASE)),
        "Native report output requires a fresh --report-attempt",
    )?;
    Ok(path)
}

pub(super) enum Dispatch {
    Exec(Command),
    ReportProducer {
        command: Command,
        directory: PathBuf,
        mode: String,
        cell: String,
    },
}

impl Dispatch {
    pub(super) fn run(self, root: &Path) -> io::Result<ExitCode> {
        let (mut command, directory, mode, cell) = match self {
            Self::Exec(mut command) => return Err(command.exec()),
            Self::ReportProducer {
                command,
                directory,
                mode,
                cell,
            } => (command, directory, mode, cell),
        };
        let output = root.join(&directory);
        let parent = output
            .parent()
            .ok_or_else(|| fail("missing report attempt parent"))?;
        let mut private = fs::DirBuilder::new();
        private.mode(0o700);
        let mut checked = root.to_owned();
        for component in parent
            .strip_prefix(root)
            .map_err(|err| fail(err.to_string()))?
            .components()
        {
            checked.push(component);
            match private.create(&checked) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                    let meta = metadata(&checked)?;
                    require(meta.is_dir(), "invalid Native report attempt ancestry")?;
                    safe_mode(&checked, &meta, true)?;
                }
                Err(error) => return Err(error),
            }
        }
        private.create(&output)?;
        let launcher_pid = std::process::id() as libc::pid_t;
        // SAFETY: the child hook uses only syscalls and raw OS errors before exec.
        unsafe {
            command.pre_exec(move || {
                // The reporting launcher waits to observe the exit. Its death must stop the producer.
                if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM, 0, 0, 0) != 0 {
                    return Err(io::Error::last_os_error());
                }
                if libc::getppid() != launcher_pid {
                    return Err(io::Error::from_raw_os_error(libc::ECHILD));
                }
                Ok(())
            });
        }
        let status = command.arg("--out-dir").arg(&output).status()?;
        if let Some(code) = status
            .code()
            .filter(|code| report_attempt::completed(&mode, *code))
        {
            directories(&output, Some(root))?;
            let mut evidence = agent_runtime_support::serde_json::Map::new();
            for &(prefix, limit) in report_attempt::evidence(&mode) {
                let path = report_attempt::evidence_path(&output, prefix, &cell);
                require(
                    file(&path, Some(root))?.len() <= limit,
                    "Native report evidence exceeds limit",
                )?;
                let mut bytes = Vec::new();
                fs::File::open(path)?
                    .take(limit + 1)
                    .read_to_end(&mut bytes)?;
                require(
                    bytes.len() as u64 <= limit,
                    "Native report evidence exceeds limit",
                )?;
                evidence.insert(prefix.into(), report_attempt::sha256(&bytes).into());
            }
            let receipt = agent_runtime_support::serde_json::json!({
                "attempt_path": directory, "mode": mode, "exit": code, "evidence_sha256": evidence,
            });
            let mut file = fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(output.join(report_attempt::RECEIPT))?;
            file.write_all(receipt.to_string().as_bytes())?;
            file.sync_all()?;
        }
        Ok(ExitCode::from(
            status
                .code()
                .unwrap_or_else(|| 128 + status.signal().unwrap_or(1)) as u8,
        ))
    }
}

fn options(
    args: &[String],
    values: &[&str],
    switches: &[&str],
    mut value: impl FnMut(&str, &str) -> io::Result<PathBuf>,
    cmd: &mut Command,
) -> io::Result<()> {
    let mut args = args.iter();
    while let Some(flag) = args.next() {
        if switches.contains(&flag.as_str()) {
            cmd.arg(flag);
            continue;
        }
        require_input(
            values.contains(&flag.as_str()),
            format!("unexpected Native option: {flag}"),
        )?;
        let input = args
            .next()
            .filter(|s| !s.is_empty() && !s.starts_with("--"))
            .ok_or_else(|| invalid(format!("{flag} requires a value")))?;
        cmd.arg(flag).arg(value(flag, input)?);
    }
    Ok(())
}

const BENCH_VALUES: &[&str] = &[
    "--native-run-id",
    "--native-campaign-id",
    "--native-process-id",
    "--campaign-id",
    "--campaign-cell",
    "--tool",
    "--tool-version",
    "--bench-budget-mib",
    "--concurrency",
    "--input-len",
    "--output-len",
    "--num-prompts",
    "--warmups",
    "--backend",
    "--burst-n",
    "--out-dir",
    "--sweep-dir",
    "--dataset-spec",
    "--dataset-cache",
    "--dataset-run-index",
    "--dataset-sweep-salt",
    "--repeats",
    "--repeats-source",
    "--preset",
    "--pin",
    "--pinned-by",
    "--knob-reason",
    "--approved-by",
    "--max-error-rate",
    "--levels",
    "--vllm-version",
];

const BROAD_VALUES: &[&str] = &[
    "--state",
    "--out-md",
    "--out-json",
    "--now-utc",
    "--sweep-id",
    "--cells",
    "--control-variable",
    "--authority",
    "--max-cells",
    "--wall-clock-budget-s",
    "--consecutive-failure-limit",
    "--declared-by",
    "--basis",
    "--cell-key",
    "--config",
    "--axis-citation",
    "--next-intent",
    "--reference-tps",
    "--e-search",
    "--target-tps",
    "--serve-failed",
    "--serve-started-utc",
    "--refute-cause",
];

fn benchmark_options(
    root: &Path,
    campaign: &str,
    action: &str,
    args: &[String],
    cmd: &mut Command,
) -> io::Result<()> {
    let mut values = BENCH_VALUES.to_vec();
    let mut switches = vec!["--check-sweep-dir"];
    if action != "sweep" {
        switches.extend(["--dry-run", "--reassemble-only"]);
    }
    if action == "broad" {
        values.extend(BROAD_VALUES);
        switches.extend(["--confirm-risk", "--ack-uncalibrated-thermal"]);
    }
    options(
        args,
        &values,
        &switches,
        |flag, val| match flag {
            "--out-dir" | "--sweep-dir" | "--dataset-cache" | "--out-md" | "--out-json" => {
                bench_output(root, val)
            }
            "--state" => private_path(root, val, &format!("campaigns/{campaign}/sweeps")),
            "--dataset-spec" => {
                let path = private_path(root, val, "output/single")?;
                file(&path, Some(root))?;
                Ok(path)
            }
            "--preset" if val.contains('/') => {
                let path = private_path(root, val, B)?;
                file(&path, Some(root))?;
                Ok(path)
            }
            "--native-campaign-id" | "--campaign-id" => {
                require_input(
                    val == campaign,
                    "Native request is outside the active campaign",
                )?;
                Ok(val.into())
            }
            "--config" | "--campaign-cell" | "--native-run-id" | "--preset" => {
                id(val)?;
                Ok(val.into())
            }
            _ => Ok(val.into()),
        },
        cmd,
    )
}

fn benchmark(
    root: &Path,
    campaign: &str,
    action: &str,
    operand: &str,
    args: &[String],
) -> io::Result<Dispatch> {
    let script = match action {
        "full" => "run_bench.sh",
        "sweep" => "sweep_bench.sh",
        "lite" => "lite_bench.sh",
        _ => "broad_search.sh",
    };
    if action == "broad" {
        require_input(
            matches!(operand, "init" | "status" | "map" | "cell"),
            "invalid Native broad command",
        )?;
    } else {
        id(operand)?;
    }
    let mut cmd = shell(root, B, script);
    cmd.args([operand, "--topology", "single", "--serve-plane", "native"]);
    if action == "lite" {
        cmd.arg("--no-sub-probe");
    }
    let forwarded;
    let (attempt, rest) = if let Some(index) = args.iter().position(|arg| arg == "--report-attempt")
    {
        require_input(
            matches!(action, "full" | "lite"),
            "invalid direct Native report attempt",
        )?;
        let attempt = args
            .get(index + 1)
            .filter(|attempt| report_attempt::valid_id(attempt))
            .ok_or_else(|| invalid("invalid Native report attempt identifier"))?;
        forwarded = [&args[..index], &args[index + 2..]].concat();
        (Some(attempt), forwarded.as_slice())
    } else {
        (None, args)
    };
    benchmark_options(root, campaign, action, rest, &mut cmd)?;
    let values = |flag| {
        rest.windows(2)
            .filter(move |args| args[0] == flag)
            .map(|args| args[1].as_str())
    };
    if action == "full" {
        let mut tools = values("--tool");
        if let Some(tool) = tools.next() {
            require_input(
                tool == "guidellm" && tools.next().is_none(),
                "protected Native full requires GuideLLM and accepts at most one --tool",
            )?;
        } else {
            cmd.args(["--tool", "guidellm"]);
        }
    }
    let Some(attempt) = attempt else {
        return Ok(Dispatch::Exec(cmd));
    };
    require_input(
        !rest.iter().any(|arg| {
            matches!(
                arg.as_str(),
                "--out-dir"
                    | "--sweep-dir"
                    | "--reassemble-only"
                    | "--dry-run"
                    | "--check-sweep-dir"
            )
        }),
        "a Native report attempt requires a direct measurement and owns its output directory",
    )?;
    let mut runs = values("--native-run-id");
    let run = runs
        .next()
        .filter(|run| report_attempt::valid_run(run) && runs.next().is_none())
        .ok_or_else(|| invalid("a Native report attempt requires one valid --native-run-id"))?;
    if !rest.iter().any(|arg| arg == "--native-campaign-id") {
        cmd.arg("--native-campaign-id").arg(campaign);
    }
    Ok(Dispatch::ReportProducer {
        command: cmd,
        directory: report_attempt::directory(campaign, operand, run, attempt),
        mode: action.to_owned(),
        cell: operand.to_owned(),
    })
}

pub(super) fn dispatch(root: &Path, record: &Value, args: &[String]) -> io::Result<Dispatch> {
    let campaign = fs::read_to_string(root.join("campaigns/ACTIVE"))?;
    let campaign = campaign.trim();
    require(
        report_attempt::valid_id(campaign),
        "invalid active Native campaign",
    )?;
    let node = text(record, "node")?;
    let command: io::Result<Command> = match args {
        [action, expected_campaign, cell, run, mode, attempt] if action == "report" => {
            require_input(
                expected_campaign == campaign,
                "Native report is outside the active campaign",
            )?;
            let exporter = root.join(report_attempt::RELEASE);
            elf(&exporter, Some(root))?;
            let mut cmd = command(exporter);
            cmd.current_dir(root).stdin(Stdio::null()).args([
                expected_campaign,
                cell,
                run,
                mode,
                attempt,
            ]);
            Ok(cmd)
        }
        [action, cell, uv] if action == "prepare-vllm" => {
            require(
                root.join(".claude/runtime/native-serving/single/active.json")
                    .symlink_metadata()
                    .is_err_and(|error| error.kind() == io::ErrorKind::NotFound),
                "retire the active Native run before preparing vLLM",
            )?;
            id(cell)?;
            elf(Path::new(uv), Some(root))?;
            let mut cmd = shell(root, U, "single_serve_up.sh");
            cmd.args([cell, "--build-method", "native", "--prepare-venv"])
                .arg(root.join(VLLM))
                .arg("--staged-wheelhouse")
                .arg(root.join(INSTALL).join("wheelhouse"))
                .args(["--uv", uv, "--expected-image-node", text(record, "role")?]);
            Ok(cmd)
        }
        [action, cell, rest @ ..] if action == "up" => {
            id(cell)?;
            let (mut ttl, mut overhead, mut ready, mut load) = ("", "", "600", "");
            let (mut old, mut decision) = ("", "");
            for pair in rest.chunks(2) {
                let flag = &pair[0];
                let value = pair
                    .get(1)
                    .filter(|value| !value.is_empty() && !value.starts_with("--"))
                    .ok_or_else(|| invalid(format!("{flag} requires a value")))?;
                match flag.as_str() {
                    "--ttl-s" => ttl = value,
                    "--overhead-mib" => overhead = value,
                    "--ready-max" => ready = value,
                    "--expected-load-s" => load = value,
                    "--replace-native-run" if old.is_empty() => old = value,
                    "--resource-request-id" if decision.is_empty() => decision = value,
                    _ => {
                        return Err(invalid(format!(
                            "unexpected or repeated Native up option: {flag}"
                        )))
                    }
                }
            }
            let mut resolver = shell(root, T, "scan_node.sh");
            resolver
                .args(["--resolve-build-method", "--repo"])
                .arg(root)
                .args(["--topology", "single", "--build-method", "native"]);
            require(
                capture(&mut resolver)?.trim_end_matches('\n') == "native",
                "Terraforming resolver did not return native",
            )?;
            require_input(
                !overhead.is_empty(),
                "Native serving requires --overhead-mib",
            )?;

            // The installed entry already performed the full check required by single_serve_up.sh.
            let mut cmd = shell(root, U, "native_single_serve.sh");
            cmd.arg("up")
                .arg(root)
                .arg(cell)
                .arg(root.join(VLLM).join("venv"))
                .args([node, ttl, overhead, ready, load, old, decision]);
            Ok(cmd)
        }
        [action, cell, run, rest @ ..] if action == "down" => {
            id(cell)?;
            id(run)?;
            require_input(
                rest.is_empty() || rest == ["--dry-run"],
                "unexpected Native down option",
            )?;
            let mut cmd = shell(root, U, "single_serve_down.sh");
            cmd.args([
                cell,
                "--build-method",
                "native",
                "--node-id",
                node,
                "--session-id",
                run,
            ])
            .args(rest);
            Ok(cmd)
        }
        [action, operand, rest @ ..]
            if matches!(action.as_str(), "full" | "sweep" | "lite" | "broad") =>
        {
            return benchmark(root, campaign, action, operand, rest);
        }
        [action, cell, run, expected_campaign, first, second]
            if matches!(action.as_str(), "reply" | "retain-lite" | "successor") =>
        {
            id(cell)?;
            id(run)?;
            id(first)?;
            require(
                expected_campaign == campaign,
                "Native reply is outside the active campaign",
            )?;
            let (verb, second) = match action.as_str() {
                "reply" => ("native-resource-reply", PathBuf::from(second)),
                "retain-lite" => {
                    let raw = private_path(root, second, "output/single/benchlog")?;
                    file(&raw, Some(root))?;
                    ("native-resource-lite", raw)
                }
                _ => ("native-resource-successor", PathBuf::from(second)),
            };
            let mut cmd = shell(root, B, "bench_shell.sh");
            cmd.arg(verb)
                .arg(root)
                .args(["single", cell, run, expected_campaign, first])
                .arg(second);
            Ok(cmd)
        }
        _ => Err(invalid("invalid Native action; see --help")),
    };
    command.map(Dispatch::Exec)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protected_sweep_refuses_unsupported_switches() {
        for flag in ["--dry-run", "--reassemble-only"] {
            let args = [flag.to_owned()];
            let result = benchmark(Path::new("/unused"), "campaign", "sweep", "cell", &args);
            assert_eq!(
                result.err().unwrap().to_string(),
                format!("unexpected Native option: {flag}")
            );
        }
        let args = ["--check-sweep-dir".to_owned()];
        assert!(benchmark(Path::new("/unused"), "campaign", "sweep", "cell", &args).is_ok());
    }

    #[test]
    fn protected_full_uses_guidellm_with_or_without_report_attempt() {
        for report_attempt in [false, true] {
            for (options, allowed) in [
                (&[][..], true),
                (&["--tool", "guidellm"], true),
                (&["--tool", "vllm"], false),
                (&["--tool", "guidellm", "--tool", "guidellm"], false),
                (&["--tool", "guidellm", "--tool", "vllm"], false),
            ] {
                let mut args = vec![
                    "--native-run-id",
                    "native-a142494a-0589-47d6-9dd3-7fef0600d408",
                    "--backend",
                    "openai",
                ];
                if report_attempt {
                    args.extend(["--report-attempt", "attempt-1"]);
                }
                args.extend(options);
                let args = args.into_iter().map(String::from).collect::<Vec<_>>();
                let result = benchmark(Path::new("/unused"), "campaign", "full", "cell", &args);
                if !allowed {
                    let error = result
                        .err()
                        .expect("invalid full tool must refuse dispatch");
                    assert!(error.to_string().contains("GuideLLM"));
                    continue;
                }
                let command = match result.unwrap() {
                    Dispatch::Exec(command) if !report_attempt => command,
                    Dispatch::ReportProducer { command, .. } if report_attempt => command,
                    _ => panic!("wrong full dispatch for report attempt {report_attempt}"),
                };
                let args = command
                    .get_args()
                    .map(|arg| arg.to_str().unwrap())
                    .collect::<Vec<_>>();
                for (flag, expected) in [("--tool", "guidellm"), ("--backend", "openai")] {
                    let values = args
                        .windows(2)
                        .filter(|pair| pair[0] == flag)
                        .map(|pair| pair[1])
                        .collect::<Vec<_>>();
                    assert_eq!(values, [expected]);
                }
            }
        }
    }
}
