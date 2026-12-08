use super::*;
use agent_runtime_support::serde_json::json;
use plan::Input;
use std::{
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
        unix::fs::DirBuilderExt,
    },
    process::{Child, ChildStdin, ChildStdout},
    thread,
};
use upstream_runtime::native_multinode::{STOP_WAIT_S, WATCHDOG_INTERVAL_S};

const POLL: Duration = Duration::from_millis(250);
const STOP_REQUEST: &str = "stop-request";
const STOP_RESULT: &str = "teardown-result";
const WAIT: Duration = Duration::from_secs(STOP_WAIT_S);

// These timers enforce relative process deadlines. Their expiry has no calendar date.
struct Deadline(OwnedFd);

impl Deadline {
    fn after(duration: Duration) -> io::Result<Self> {
        // SAFETY: timerfd_create takes only the clock identifier and descriptor flags.
        let fd = unsafe { libc::timerfd_create(libc::CLOCK_MONOTONIC, libc::TFD_CLOEXEC) };
        if fd == -1 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: the kernel returned a new descriptor and ownership is transferred here.
        let timer = Self(unsafe { OwnedFd::from_raw_fd(fd) });
        timer.reset(duration)?;
        Ok(timer)
    }

    fn reset(&self, duration: Duration) -> io::Result<()> {
        need(!duration.is_zero(), "Native deadline must be positive")?;
        let value = libc::itimerspec {
            it_interval: libc::timespec {
                tv_sec: 0,
                tv_nsec: 0,
            },
            it_value: libc::timespec {
                tv_sec: duration.as_secs().try_into().map_err(io::Error::other)?,
                tv_nsec: duration.subsec_nanos().into(),
            },
        };
        // SAFETY: value is valid for the duration of the call. No old value is requested.
        if unsafe { libc::timerfd_settime(self.0.as_raw_fd(), 0, &value, std::ptr::null_mut()) }
            == -1
        {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    fn remaining(&self) -> io::Result<Duration> {
        let mut value = std::mem::MaybeUninit::<libc::itimerspec>::uninit();
        // SAFETY: value has writable storage for the kernel's timer state.
        if unsafe { libc::timerfd_gettime(self.0.as_raw_fd(), value.as_mut_ptr()) } == -1 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: timerfd_gettime initialized value and returned a normalized duration.
        let remaining = unsafe { value.assume_init() }.it_value;
        Ok(Duration::new(
            remaining.tv_sec as u64,
            remaining.tv_nsec as u32,
        ))
    }

    fn expired(&self) -> io::Result<bool> {
        Ok(self.remaining()?.is_zero())
    }
}

#[cfg(test)]
mod deadline_tests {
    use super::*;

    #[test]
    fn relative_deadline_expires_and_can_be_rearmed_for_renewal() {
        let deadline = Deadline::after(Duration::from_millis(1)).unwrap();
        assert!(readable(deadline.0.as_raw_fd(), WAIT).unwrap());
        assert!(deadline.expired().unwrap());
        assert!(deadline.reset(Duration::ZERO).is_err());

        deadline.reset(WAIT).unwrap();
        let remaining = deadline.remaining().unwrap();
        assert!(!remaining.is_zero() && remaining <= WAIT);
        assert!(!readable(deadline.0.as_raw_fd(), Duration::ZERO).unwrap());
    }
}

fn private_dir(path: &Path, recursive: bool) -> io::Result<fs::File> {
    fs::DirBuilder::new()
        .recursive(recursive)
        .mode(0o700)
        .create(path)
        .or_else(|e| {
            if recursive && e.kind() == ErrorKind::AlreadyExists {
                Ok(())
            } else {
                Err(e)
            }
        })?;
    open_private_dir(path)
}

fn open_private_dir(path: &Path) -> io::Result<fs::File> {
    need(
        fs::canonicalize(path)? == path,
        "Native state directory contains a symlink",
    )?;
    let file = fs::File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_DIRECTORY)
        .open(path)?;
    let meta = file.metadata()?;
    need(
        meta.uid() == uid() && meta.mode() & 0o777 == 0o700,
        "Native state directory must be private and owned",
    )?;
    Ok(file)
}

fn start_tick(pid: u64) -> io::Result<String> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat"))?;
    let (_, fields) = stat
        .rsplit_once(')')
        .ok_or_else(|| fail("invalid keeper stat"))?;
    fields
        .split_whitespace()
        .nth(19)
        .filter(|tick| tick.bytes().all(|b| b.is_ascii_digit()))
        .map(str::to_string)
        .ok_or_else(|| fail("missing keeper start tick"))
}

fn state_path(repo: &Path) -> PathBuf {
    repo.join(ROOT).join("active.json")
}

fn state(repo: &Path, cell: &str, id: &str, node: &str) -> io::Result<(Value, PathBuf)> {
    need(
        slug(cell) && run_id(id),
        "Native down requires the exact READY --session-id",
    )?;
    let active = state_path(repo);
    if !present(&active)? {
        return Err(fail("no recorded Native serving owner"));
    }
    owned_file(&active)?;
    let record = read_json(&active)?;
    need(
        record["kind"] == "native_single_owner"
            && record["schema_version"] == 1
            && record["boot_id"] == boot()?
            && record["cell"] == cell
            && record["run_id"] == id
            && (node.is_empty() || record["node"] == node),
        "Native run, config, node or boot does not match the active owner",
    )?;
    let campaign = field(&record, "campaign_id")?;
    need(slug(campaign), "invalid stored Native campaign ID")?;
    let dir = repo.join(ROOT).join(campaign).join(cell).join(id);
    Ok((record, dir))
}

pub(super) fn stop(repo: &Path, cell: &str, id: &str, node: &str, dry: bool) -> io::Result<()> {
    let (active, run) = state(repo, cell, id, node)?;
    open_private_dir(&run)?;
    let pid = active["keeper_pid"]
        .as_u64()
        .filter(|pid| *pid > 1)
        .ok_or_else(|| fail("invalid recorded keeper identity"))?;
    let exe = fs::metadata(format!("/proc/{pid}/exe"))
        .map_err(|e| fail(format!("recorded Native owner is unavailable: {e}")))?;
    need(
        active["keeper_device"].as_u64() == Some(exe.dev())
            && active["keeper_inode"].as_u64() == Some(exe.ino())
            && active["keeper_starttime"] == start_tick(pid)?,
        "recorded Native keeper changed",
    )?;
    if dry {
        return Ok(());
    }
    let request = run.join(STOP_REQUEST);
    if !present(&request)? {
        match publish(&request, id.as_bytes()) {
            Err(e) if e.kind() == ErrorKind::AlreadyExists => (),
            result => result?,
        }
    }
    need(
        stop_requested(&run, id)?,
        "could not deliver exact Native stop request",
    )?;
    let result = run.join(STOP_RESULT);
    let deadline = Deadline::after(WAIT + WAIT)?;
    loop {
        if present(&result)? {
            owned_file(&result)?;
            let response = fs::read_to_string(&result)?;
            need(
                response.trim() == format!("CLEAN {id}"),
                &format!(
                    "Native teardown could not prove cleanup; recovery preserved at {} ({})",
                    run.display(),
                    response.trim()
                ),
            )?;
            return Ok(());
        }
        need(
            !deadline.expired()?,
            "Native keeper did not confirm teardown; recovery preserved",
        )?;
        thread::sleep(POLL);
    }
}

fn stop_requested(run: &Path, id: &str) -> io::Result<bool> {
    let path = run.join(STOP_REQUEST);
    if !present(&path)? {
        return Ok(false);
    }
    owned_file(&path)?;
    need(
        fs::read_to_string(&path)? == id,
        "Native stop request does not match the current run",
    )?;
    Ok(true)
}

fn readable(fd: RawFd, timeout: Duration) -> io::Result<bool> {
    let mut entry = libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: entry is a valid writable single pollfd, and the duration is clamped to c_int.
    let result = unsafe {
        libc::poll(
            &mut entry,
            1,
            timeout.as_millis().min(i32::MAX as u128) as i32,
        )
    };
    if result == -1 {
        let error = io::Error::last_os_error();
        if error.kind() == ErrorKind::Interrupted {
            return Ok(false);
        }
        return Err(error);
    }
    Ok(result != 0)
}

struct Scope {
    child: Child,
    lease: Option<ChildStdin>,
    replies: BufReader<ChildStdout>,
    armed: Option<String>,
}

impl Scope {
    fn start(input: &Input, id: &str, dir: &Path) -> io::Result<Self> {
        let log = private_file(&dir.join("engine.log"), 0o600)?;
        let config_path = dir.join("serving.yaml");
        private_file(&config_path, 0o600)?
            .write_all(agent_runtime_support::yaml::to_block_text(&input.config).as_bytes())?;
        fs::create_dir(dir.join("tmp"))?;
        fs::create_dir(dir.join("home"))?;
        let payload_env = input.scoped_env(dir);
        let mut scope = command(input.repo.join(BIN).join("native_vllm_scope"));
        scope
            .current_dir(dir)
            .envs(&payload_env)
            .args(["--owned"])
            .arg(&input.repo)
            .args([
                "single",
                &input.campaign,
                &input.cell,
                id,
                &input.node,
                &input.model,
                &input.port.to_string(),
                &input.image,
                "--ram-required-mib",
                &input.required.to_string(),
                "--host-floor-mib",
                &input.host_floor.to_string(),
            ]);
        for var in payload_env.keys() {
            scope.args(["--env", var]);
        }
        let mut child = scope
            .arg("--")
            .arg(&input.client)
            .args(["serve", "--config"])
            .arg(&config_path)
            .args(["--served-model-name", &input.model])
            .args(&input.argv)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(log)
            .spawn()?;
        let lease = child.stdin.take();
        let replies = BufReader::new(
            child
                .stdout
                .take()
                .ok_or_else(|| fail("missing scope reply pipe"))?,
        );
        Ok(Self {
            child,
            lease,
            replies,
            armed: None,
        })
    }

    fn release(&mut self, input: &Input) -> io::Result<()> {
        need(
            readable(self.replies.get_ref().as_raw_fd(), WAIT)?,
            "D30 arming timed out",
        )?;
        let mut frame = String::new();
        self.replies.read_line(&mut frame)?;
        let parts: Vec<_> = frame.split_whitespace().collect();
        let ["ARMED", pid, group, dev, ino, "800", available] = parts.as_slice() else {
            return Err(fail(
                "D30 did not attest a protected scope; inspect engine.log",
            ));
        };
        need(
            pid.parse::<u32>().is_ok_and(|n| n > 1)
                && group.starts_with('/')
                && !group.contains("..")
                && dev.parse::<u64>().is_ok_and(|n| n > 0)
                && ino.parse::<u64>().is_ok_and(|n| n > 0)
                && available.parse::<u64>().is_ok_and(|n| n >= input.required),
            "invalid D30 arming observation",
        )?;
        self.armed = Some(format!("{group} {dev} {ino}"));
        input.unchanged()?;
        need(
            !readable(libc::STDIN_FILENO, Duration::ZERO)?,
            "startup caller departed before release",
        )?;
        self.lease
            .as_mut()
            .ok_or_else(|| fail("missing scope lease"))?
            .write_all(b"G")
    }

    fn close(mut self, dir: &Path) -> io::Result<()> {
        drop(self.lease.take());
        let end = Deadline::after(WAIT)?;
        while self.child.try_wait()?.is_none() {
            need(
                !end.expired()?,
                "D30 owner has not been reaped after lease close",
            )?;
            thread::sleep(POLL);
        }
        let mut frame = String::new();
        self.replies.read_line(&mut frame)?;
        let clean = self
            .armed
            .as_ref()
            .ok_or_else(|| fail("D30 has no matching ARMED identity"))?;
        need(
            frame == format!("CLEAN {clean}\n"),
            "D30 could not confirm cleanup of the original scope",
        )?;
        publish(&dir.join("scope-clean"), frame.as_bytes())
    }
}

fn budget_command(input: &Input, verb: &str) -> Command {
    let mut invocation = shell(&input.session);
    invocation.arg("--node-dir").arg(input.node_dir()).arg(verb);
    invocation
}

fn cleanup(
    input: &Input,
    run: &Path,
    id: &str,
    scope: Option<Scope>,
    budget_attempted: bool,
    session_attempted: bool,
) -> io::Result<()> {
    if let Some(scope) = scope {
        scope.close(run)?;
    }
    if budget_attempted {
        let output = budget_command(input, "clear-budget")
            .args(["--now", &recorded_utc(&input.repo)?, "--expect-label", id])
            .output()?;
        if output.status.code() != Some(3) {
            checked("exact Native budget cleanup", output)?;
        }
    }
    if session_attempted {
        let path = input.node_dir().join("sessions").join(format!("{id}.json"));
        if present(&path)? {
            owned_file(&path)?;
            let record = read_json(&path)?;
            need(
                record["session_id"] == id
                    && record["topology"] == "single"
                    && record["config_file"] == input.cell
                    && record["model"] == input.model
                    && record["image"] == input.image,
                "could not establish the exact blackbox session owner",
            )?;
            if record["stopped_utc"].is_null() {
                checked(
                    "exact Native blackbox stop",
                    budget_command(input, "stop")
                        .args(["--session-id", id, "--now", &recorded_utc(&input.repo)?])
                        .output()?,
                )?;
            }
        }
    }
    let active = state_path(&input.repo);
    need(
        read_json(&active)?["run_id"] == id,
        "Native recovery state changed",
    )?;
    fs::remove_file(active)?;
    fs::File::open(input.repo.join(ROOT))?.sync_all()
}

fn proof(input: &Input, id: &str, timeout: Duration) -> io::Result<Vec<u8>> {
    let timeout = format!("{}.{:09}s", timeout.as_secs(), timeout.subsec_nanos());
    let output = command("/usr/bin/timeout")
        .args(["--foreground", &timeout])
        .arg(input.repo.join(BIN).join("native_serve_admission"))
        .current_dir(&input.repo)
        .arg("--verify-live")
        .arg(&input.repo)
        .args(["single", &input.campaign, &input.cell, id])
        .output()?;
    checked("D30 live Native admission", output)
}

fn validate_proof(input: &Input, dir: &Path, id: &str, bytes: &[u8]) -> io::Result<Value> {
    let proof = parse_json(bytes)?;
    need(
        proof["schema_version"] == 1
            && proof["kind"] == "native_serve_admission"
            && proof["run_id"] == id
            && proof["cell"] == input.cell
            && proof["topology"] == "single"
            && proof["campaign_id"] == input.campaign
            && proof["node"] == input.node
            && proof["model"] == input.model
            && proof["source_image"] == input.image
            && proof["port"].as_u64() == Some(input.port.into())
            && Path::new(field(&proof, "client_vllm")?) == input.client
            && Path::new(field(&proof, "engine_log")?) == dir.join("engine.log")
            && proof["protection"]["c1_active"] == true
            && proof["health"]["http_status"] == 200
            && proof["inference"]["ok"] == true,
        "D30 output does not match the live protected run",
    )?;
    Ok(proof)
}

fn renew(input: &Input, id: &str) -> io::Result<()> {
    checked(
        "exact Native budget renewal",
        budget_command(input, "renew-budget")
            .args([
                "--now",
                &recorded_utc(&input.repo)?,
                "--ttl-s",
                &input.ttl.to_string(),
                "--expect-label",
                id,
            ])
            .output()?,
    )?;
    Ok(())
}

// The keeper serializes renewal with release and cleanup. It has no second renewer to reap.
fn renewal_interval(ttl: u64) -> Duration {
    Duration::from_secs((ttl / 4).max(60).min(ttl / 2))
}

pub(super) fn keep(input: Input) -> io::Result<()> {
    let root = input.repo.join(ROOT);
    let lifecycle = private_dir(&root, true)?;
    lifecycle
        .try_lock()
        .map_err(|e| fail(format!("another Native lifecycle owns this node: {e}")))?;
    let active = state_path(&input.repo);
    need(
        !present(&active)?,
        "a Native run or unresolved cleanup already owns this node",
    )?;
    need(
        !present(&input.node_dir().join("serve_budget.env"))?,
        "a serving budget already owns this node",
    )?;
    input.unchanged()?;
    need(
        !readable(libc::STDIN_FILENO, Duration::ZERO)?,
        "startup caller departed",
    )?;
    let id = new_id()?;
    let run_root = root.join(&input.campaign).join(&input.cell);
    private_dir(&run_root, true)?;
    let dir = run_root.join(&id);
    private_dir(&dir, false)?;
    let mut log = private_file(&dir.join("keeper.log"), 0o600)?;
    let exe = fs::metadata("/proc/self/exe")?;
    let record = json!({
        "kind": "native_single_owner", "schema_version": 1, "boot_id": boot()?,
        "keeper_pid": std::process::id(), "keeper_device": exe.dev(), "keeper_inode": exe.ino(),
        "keeper_starttime": start_tick(std::process::id().into())?,
        "campaign_id": input.campaign, "cell": input.cell, "run_id": id, "node": input.node,
    });
    publish(&active, record.to_string().as_bytes())?;
    let mut scope = None;
    let mut budget_attempted = false;
    let mut session_attempted = false;
    let mut ready = false;
    let work = (|| -> io::Result<()> {
        budget_attempted = true;
        checked(
            "exclusive Native budget declaration",
            budget_command(&input, "declare-budget")
                .args(&input.declare)
                .args([
                    "--exclusive",
                    "--label",
                    &id,
                    "--now",
                    &recorded_utc(&input.repo)?,
                ])
                .output()?,
        )?;
        session_attempted = true;
        checked(
            "Native blackbox start",
            budget_command(&input, "start")
                .args([
                    "--session-id",
                    &id,
                    "--topology",
                    "single",
                    "--tp",
                    &input.tp.to_string(),
                    "--config-file",
                    &input.cell,
                    "--model",
                    &input.model,
                    "--model-path",
                    &input.model_path,
                    "--image",
                    &input.image,
                    "--now",
                    &recorded_utc(&input.repo)?,
                ])
                .output()?,
        )?;
        let interval = renewal_interval(input.ttl);
        let renewal = Deadline::after(interval)?;
        scope = Some(Scope::start(&input, &id, &dir)?);
        let scope = scope.as_mut().unwrap();
        scope.release(&input)?;
        let readiness = Deadline::after(Duration::from_secs(input.ready))?;
        loop {
            if stop_requested(&dir, &id)? {
                return Ok(());
            }
            need(
                scope.child.try_wait()?.is_none(),
                "protected vLLM scope exited; inspect engine.log",
            )?;
            if renewal.expired()? {
                renew(&input, &id)?;
                renewal.reset(interval)?;
            }
            if !ready {
                need(
                    !readable(libc::STDIN_FILENO, Duration::ZERO)?,
                    "startup caller departed",
                )?;
                let remaining = readiness.remaining()?;
                need(
                    !remaining.is_zero(),
                    "D30 readiness deadline expired; inspect keeper.log",
                )?;
                let until_renew = renewal.remaining()?;
                if until_renew.is_zero() {
                    continue;
                }
                match proof(&input, &id, remaining.min(until_renew).min(WAIT)) {
                    Ok(bytes) => {
                        let live = validate_proof(&input, &dir, &id, &bytes)?;
                        let scope_id = format!(
                            "{} {} {}",
                            field(&live, "group")?,
                            live["events_device"],
                            live["events_inode"]
                        );
                        need(
                            scope.armed.as_deref() == Some(&scope_id),
                            "D30 proof refers to a different armed scope",
                        )?;
                        input.unchanged()?;
                        if stop_requested(&dir, &id)? {
                            return Ok(());
                        }
                        need(
                            !readiness.expired()?,
                            "D30 readiness deadline expired; inspect keeper.log",
                        )?;
                        publish(&dir.join("serve-proof.json"), &bytes)?;
                        writeln!(
                            io::stdout().lock(),
                            "READY native config={} port={} node_id={} session={} proof={}",
                            input.cell,
                            input.port,
                            input.node,
                            id,
                            dir.join("serve-proof.json").display()
                        )?;
                        ready = true;
                    }
                    Err(error) => writeln!(log, "{error}")?,
                }
            }
            thread::sleep(if ready {
                POLL
            } else {
                Duration::from_secs(WATCHDOG_INTERVAL_S)
            });
        }
    })();
    let cleaned = cleanup(
        &input,
        &dir,
        &id,
        scope,
        budget_attempted,
        session_attempted,
    );
    let answer = match &cleaned {
        Ok(()) => format!("CLEAN {id}\n"),
        Err(error) => format!("FAIL {error}\n"),
    };
    let result_record = publish(&dir.join(STOP_RESULT), answer.as_bytes());
    if let Err(error) = &work {
        let _ = writeln!(log, "{error}");
    }
    if let Err(error) = &cleaned {
        let _ = writeln!(log, "cleanup preserved: {error}");
    }
    let result = cleaned
        .map_err(|e| {
            fail(format!(
                "Native cleanup unconfirmed at {}: {e}",
                dir.display()
            ))
        })
        .and(result_record)
        .and(work);
    if ready {
        result
    } else {
        result.and_then(|()| {
            Err(fail(format!(
                "Native startup cancelled; state at {}",
                dir.display()
            )))
        })
    }
}

pub(super) fn retire_for_resize(
    repo: &Path,
    campaign: &str,
    cell: &str,
    node: &str,
    old: &str,
    request_id: &str,
    new_config: &Value,
) -> io::Result<()> {
    let (active, dir) = state(repo, cell, old, node)?;
    need(
        active["campaign_id"] == campaign,
        "resize scope is outside the active campaign",
    )?;
    let resource = repo
        .join("output/single/benchlog/native_resource")
        .join(campaign)
        .join(cell)
        .join(old);
    let read = |name| {
        let path = resource.join(name);
        owned_file(&path)?;
        read_json(&path)
    };
    let request = read("request.json")?;
    let reply = read("reply.json")?;
    let scope = &request["scope"];
    need(
        request["schema_version"] == 1
            && request["kind"] == "native_guidellm_resource_request"
            && scope["campaign_id"] == campaign
            && scope["topology"] == "single"
            && scope["cell"] == cell
            && scope["run_id"] == old
            && scope["boot_id"] == boot()?
            && request["hitl"]["request_id"] == request_id
            && request["hitl"]["needed"] == true
            && request["hitl"]["blocking"] == true
            && request["bench_budget_mib"]
                .as_u64()
                .is_some_and(|mib| mib > 0),
        "resize must match the measured shortage request for this owned run",
    )?;
    need(
        reply
            == json!({
                "schema_version": 1, "kind": "native_guidellm_resource_reply", "request_id": request_id,
                "scope": scope, "choice": "reduce-vllm", "owner": "upstream-version-watch",
                "bench_budget_mib": request["bench_budget_mib"], "requires_new_serve_run": true,
                "full_allowed_on_this_run": false,
            }),
        "resize requires the exact recorded upstream reduce-vllm approval",
    )?;
    let original = read_json(&dir.join("serve-proof.json"))?;
    let live = parse_json(&checked(
        "old D30 live Native admission",
        command(repo.join(BIN).join("native_serve_admission"))
            .current_dir(repo)
            .arg("--verify-live")
            .arg(repo)
            .args(["single", campaign, cell, old])
            .output()?,
    )?)?;
    let attachment = format!(
        "http://127.0.0.1:{}\t{}\t{}\t{campaign}\t{}:{}:{}\t{}",
        live["port"]
            .as_u64()
            .ok_or_else(|| fail("missing old port"))?,
        field(&live, "client_vllm")?,
        field(&live, "engine_log")?,
        live["process"]["pid"]
            .as_u64()
            .ok_or_else(|| fail("missing old payload PID"))?,
        live["process"]["pgid"]
            .as_u64()
            .ok_or_else(|| fail("missing old payload PGID"))?,
        field(&live["process"], "starttime")?,
        field(&live, "source_image")?
    );
    need(
        original == live && scope["attachment"] == attachment && live["run_id"] == old,
        "approved resize refers to a different serving instance",
    )?;
    let old_config = agent_runtime_support::yaml::from_slice(&fs::read(dir.join("serving.yaml"))?)
        .map_err(io::Error::other)?;
    need(
        reduced(&old_config, new_config),
        "materialize the approved smaller KV budget or GPU utilization for the same config",
    )?;
    stop(repo, cell, old, node, false)?;
    need(
        present(&dir.join("scope-clean"))?,
        "old protected scope cleanup receipt is missing",
    )
}

fn reduced(old: &Value, new: &Value) -> bool {
    const KNOBS: [&str; 2] = ["kv-cache-memory-bytes", "gpu-memory-utilization"];
    let (Some(old), Some(new)) = (old.as_object(), new.as_object()) else {
        return false;
    };
    if old.len() != new.len()
        || old
            .iter()
            .any(|(key, value)| !KNOBS.contains(&key.as_str()) && new.get(key) != Some(value))
    {
        return false;
    }
    let mut smaller = false;
    for key in KNOBS {
        if old.get(key) == new.get(key) {
            continue;
        }
        let (Some(before), Some(after)) = (
            old.get(key).and_then(Value::as_f64),
            new.get(key).and_then(Value::as_f64),
        ) else {
            return false;
        };
        if after <= 0.0 || after > before {
            return false;
        }
        smaller |= after < before;
    }
    smaller
}
