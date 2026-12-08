use super::*;
use agent_runtime_support::{
    json,
    serde_json::{json, Value},
};
use std::os::unix::net::UnixListener;
use upstream_runtime::native_multinode::{up::SMOKE_PROMPT, WHEEL_ACCEPT_REL};

const RUNTIME: &str = ".claude/skills/upstream-version-watch/rust/runtime/target/release";
const RUN_DIR: &str = ".claude/runtime/native-serving/single";
const MANIFEST: &str = "output/single/manifest.yaml";
const SOCKET: &str = "admission.sock";
const MAX_REPORT: u64 = 16 * 1024;

fn safe_id(id: &str) -> bool {
    id.len() <= 64
        && id.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

fn text(arg: &OsStr) -> io::Result<&str> {
    arg.to_str()
        .filter(|s| !s.is_empty() && !s.contains(['\t', '\r', '\n', '\0']))
        .ok_or_else(|| invalid("invalid Native run input"))
}

struct Run {
    repo: PathBuf,
    campaign: String,
    cell: String,
    id: String,
    /// The node's manifest `host_safety.mem_floor_mib` (plan_26120817 D12: no hand copy, no default).
    floor_mib: u64,
}

/// The protected MemAvailable floor of this single-node checkout: manifest `host_safety.mem_floor_mib` (fail-closed).
fn manifest_floor_mib(repo: &Path) -> io::Result<u64> {
    let text = fs::read(repo.join(MANIFEST))?;
    let manifest = agent_runtime_support::yaml::from_slice(&text).map_err(io::Error::other)?;
    role_contract::host_safety_floor::read_mem_floor_mib(&manifest)
        .map(|(mib, _source)| mib)
        .map_err(invalid)
}

impl Run {
    fn parse(args: &[OsString]) -> io::Result<Self> {
        let [repo, topology, campaign, cell, id] = args else {
            return Err(invalid("expected REPO TOPOLOGY CAMPAIGN CELL RUN"));
        };
        let (campaign, cell, id) = (text(campaign)?, text(cell)?, text(id)?);
        require(
            topology == "single" && [campaign, cell, id].into_iter().all(safe_id),
            "Native admission needs a single-node run with valid campaign, cell and run IDs",
        )?;
        let repo = fs::canonicalize(repo)?;
        let floor_mib = manifest_floor_mib(&repo)?;
        let run = Self {
            repo,
            campaign: campaign.into(),
            cell: cell.into(),
            id: id.into(),
            floor_mib,
        };
        run.active_campaign()?;
        Ok(run)
    }

    fn active_campaign(&self) -> io::Result<()> {
        require(
            fs::read_to_string(self.repo.join("campaigns/ACTIVE"))?.trim() == self.campaign,
            "Native run is outside the active campaign",
        )
    }

    fn dir(&self) -> PathBuf {
        self.repo
            .join(RUN_DIR)
            .join(&self.campaign)
            .join(&self.cell)
            .join(&self.id)
    }

    fn socket_dir(&self) -> io::Result<File> {
        let dir = self.dir();
        require(
            fs::canonicalize(&dir)? == dir,
            "Native run directory contains a symlink",
        )?;
        let file = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_DIRECTORY)
            .open(dir)?;
        let meta = file.metadata()?;
        require(
            meta.uid() == uid() && meta.mode() & 0o777 == 0o700,
            "Native run directory is not private",
        )?;
        Ok(file)
    }
}

fn uid() -> u32 {
    // SAFETY: geteuid takes no arguments.
    unsafe { libc::geteuid() }
}

fn socket_path(dir: &File) -> PathBuf {
    // Use the pinned directory descriptor so the checkout path does not consume sun_path.
    PathBuf::from(format!("/proc/self/fd/{}/{SOCKET}", dir.as_raw_fd()))
}

fn path_identity(path: &Path) -> io::Result<(u64, u64)> {
    let stat = fs::metadata(path)?;
    Ok((stat.dev(), stat.ino()))
}

fn owned_regular(path: &Path, executable: bool) -> io::Result<()> {
    let meta = fs::symlink_metadata(path)?;
    require(
        fs::canonicalize(path)? == path
            && meta.is_file()
            && meta.uid() == uid()
            && meta.mode() & 0o022 == 0
            && (!executable || meta.mode() & 0o100 != 0),
        "Native attachment path is not an owned regular file",
    )
}

pub(super) struct Serving {
    run: Run,
    node: String,
    model: String,
    port: u16,
    client: PathBuf,
    source: String,
    client_identity: (u64, u64),
}

impl Serving {
    pub(super) fn parse(args: &[OsString], program: &OsStr) -> io::Result<Self> {
        let [run @ .., node, model, port, source] = args else {
            return Err(invalid(
                "expected Native run identity, node, model, port and source image",
            ));
        };
        let run = Run::parse(run)?;
        let node = text(node)?;
        require(safe_id(node), "invalid budget node identity")?;
        let port = text(port)?.parse::<u16>().map_err(io::Error::other)?;
        require(port != 0, "invalid Native serving port")?;
        let client = PathBuf::from(text(program)?);
        owned_regular(&client, true)?;
        require(
            client.ends_with("venv/bin/vllm"),
            "Native payload must be the prepared venv/bin/vllm",
        )?;
        require(
            path_identity(&run.repo.join(RUNTIME).join("native_vllm_scope"))?
                == path_identity(Path::new("/proc/self/exe"))?,
            "Native scope owner must run from the node-local upstream runtime",
        )?;
        let client_identity = path_identity(&client)?;
        Ok(Self {
            run,
            node: node.into(),
            model: text(model)?.into(),
            port,
            client,
            source: text(source)?.into(),
            client_identity,
        })
    }

    pub(super) fn floor_mib(&self) -> u64 {
        self.run.floor_mib
    }

    fn log(&self) -> PathBuf {
        self.run.dir().join("engine.log")
    }

    pub(super) fn preflight(&self) -> io::Result<()> {
        self.run.active_campaign()?;
        self.run.socket_dir()?;
        require(
            path_identity(&self.client)? == self.client_identity,
            "prepared client changed before release",
        )?;
        preparation(&self.run, &self.client, &self.source)?;
        budget_and_session(
            &self.run,
            &self.node,
            &self.model,
            &self.source,
            epoch_now()?,
        )?;
        let log = self.log();
        owned_regular(&log, false)?;
        require(
            path_identity(&log)? == path_identity(Path::new("/proc/self/fd/2"))?,
            "scope stderr must own this run's engine log",
        )?;
        Ok(())
    }

    pub(super) fn bind(&self) -> io::Result<Publisher> {
        let dir = self.run.socket_dir()?;
        let path = socket_path(&dir);
        let listener = UnixListener::bind(&path)?;
        let mut publisher = Publisher {
            dir,
            listener,
            identity: None,
        };
        publisher.identity = Some(path_identity(&path)?);
        publisher.listener.set_nonblocking(true)?;
        Ok(publisher)
    }

    pub(super) fn snapshot(
        &self,
        scope: &Armed,
        payload: &Value,
        kernel: &Kernel<'_>,
    ) -> io::Result<Value> {
        let (_, _, guard_starttime) = proc_stat(kernel.proc, scope.pid)?;
        Ok(json!({
            "schema_version": 1, "topology": "single", "campaign_id": self.run.campaign,
            "cell": self.run.cell, "run_id": self.run.id, "node": self.node,
            "model": self.model, "port": self.port, "client_vllm": self.client,
            "engine_log": self.log(), "source_image": self.source,
            "process": payload, "guard_pid": scope.pid, "group": scope.group,
            "client_device": self.client_identity.0, "client_inode": self.client_identity.1,
            "events_device": scope.device, "events_inode": scope.inode, "guard_starttime": guard_starttime,
        }))
    }
}

pub(super) struct Publisher {
    dir: File,
    listener: UnixListener,
    identity: Option<(u64, u64)>,
}

impl Publisher {
    pub(super) fn publish(&self, snapshot: &[u8]) -> io::Result<()> {
        let mut peer = match self.listener.accept() {
            Ok((peer, _)) => peer,
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => return Ok(()),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => return Ok(()),
            Err(error) => return Err(error),
        };
        peer.set_nonblocking(true)?;
        // A disconnected or slow reader must leave the serving lease intact.
        match peer.write_all(snapshot) {
            Ok(()) => Ok(()),
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock
                        | io::ErrorKind::BrokenPipe
                        | io::ErrorKind::ConnectionReset
                ) =>
            {
                Ok(())
            }
            Err(error) => Err(error),
        }
    }
}

impl Drop for Publisher {
    fn drop(&mut self) {
        let path = socket_path(&self.dir);
        if self.identity.is_some() && path_identity(&path).ok() == self.identity {
            if let Err(error) = fs::remove_file(&path) {
                eprintln!("native_vllm_scope: cannot retire admission socket: {error}");
            }
        }
    }
}

fn preparation(run: &Run, client: &Path, source: &str) -> io::Result<()> {
    let venv = client
        .parent()
        .and_then(Path::parent)
        .ok_or_else(|| missing("prepared venv"))?;
    for path in client
        .parent()
        .into_iter()
        .chain(venv.parent())
        .chain(Some(venv))
    {
        let directory = fs::symlink_metadata(path)?;
        require(
            directory.is_dir() && directory.uid() == uid() && directory.mode() & 0o022 == 0,
            "prepared venv directory is not controlled by this owner",
        )?;
    }
    let receipt = venv.with_file_name("wheelhouse-verify.json");
    owned_regular(&receipt, false)?;
    require(
        fs::metadata(&receipt)?.mode() & 0o077 == 0,
        "preparation report must be private",
    )?;
    let report: Value =
        json::from_str_unique(&fs::read_to_string(receipt)?).map_err(io::Error::other)?;
    require(
        report["schema_version"] == 1
            && report["kind"] == "native_wheelhouse_verify"
            && report["venv"]
                .as_str()
                .is_some_and(|path| Path::new(path) == venv)
            && report["verdict"] == "PASS"
            && report["diagnostic_only"] == false
            && report["gates"]["installed_set"]["result"] == "PASS"
            && report["gates"]["import_cuda"]["result"] == "PASS"
            && report["gates"]["ldd"]["result"] == "PASS"
            && report["accept"]["image_tag"] == source,
        "Native preparation does not attest the selected venv, ABI and source",
    )?;
    let accepted: Value =
        json::from_str_unique(&fs::read_to_string(run.repo.join(WHEEL_ACCEPT_REL))?)
            .map_err(io::Error::other)?;
    let origin = &report["accept"];
    let id = field(origin, "image_id")?;
    let node = field(origin, "image_node")?;
    require(
        matches!(node, "main" | "sub")
            && accepted["images"].as_array().is_some_and(|images| {
                images
                    .iter()
                    .filter(|img| img["node"] == node && img["tag"] == source && img["id"] == id)
                    .count()
                    == 1
            }),
        "prepared venv source is outside current upstream approval",
    )
}

fn missing(field: &str) -> io::Error {
    invalid(format!("missing or invalid Native observation: {field}"))
}

fn field<'a>(value: &'a Value, key: &str) -> io::Result<&'a str> {
    text(OsStr::new(value[key].as_str().ok_or_else(|| missing(key))?))
}

fn number(value: &Value, key: &str) -> io::Result<u64> {
    value[key]
        .as_u64()
        .filter(|n| *n != 0)
        .ok_or_else(|| missing(key))
}

fn pid(value: &Value, key: &str) -> io::Result<u32> {
    u32::try_from(number(value, key)?)
        .ok()
        .filter(|n| *n > 1)
        .ok_or_else(|| missing(key))
}

fn proc_stat(proc: &Path, pid: u32) -> io::Result<(u32, u32, String)> {
    let stat = fs::read_to_string(proc.join(pid.to_string()).join("stat"))?;
    let fields: Vec<_> = stat
        .rsplit_once(')')
        .ok_or_else(|| missing("proc stat"))?
        .1
        .split_whitespace()
        .collect();
    require(
        fields.len() >= 20 && !matches!(fields[0], "Z" | "X" | "x"),
        "Native process is no longer live",
    )?;
    let ppid = fields[1].parse().map_err(io::Error::other)?;
    let pgid = fields[2].parse().map_err(io::Error::other)?;
    let start = fields[19].parse::<u64>().map_err(io::Error::other)?;
    Ok((ppid, pgid, start.to_string()))
}

pub(super) fn observed_payload(proc: &Path, pid: u32, guard: u32) -> io::Result<Value> {
    let (parent, pgid, starttime) = proc_stat(proc, pid)?;
    require(parent == guard, "payload process is not the guard's child")?;
    Ok(json!({"pid": pid, "pgid": pgid, "starttime": starttime}))
}

fn peer_snapshot(run: &Run) -> io::Result<(u32, Value)> {
    let dir = run.socket_dir()?;
    let path = socket_path(&dir);
    let socket = fs::symlink_metadata(&path)?;
    require(
        socket.file_type().is_socket() && socket.uid() == uid(),
        "admission socket is not owned",
    )?;
    let peer = UnixStream::connect(path)?;
    peer.set_read_timeout(Some(Duration::from_secs(2)))?;
    let owner = peer_pid(&peer, uid())?;
    let owner_proc = PathBuf::from(format!("/proc/{owner}"));
    let owner_exe = run.repo.join(RUNTIME).join("native_vllm_scope");
    owned_regular(&owner_exe, true)?;
    require(
        path_identity(&owner_proc.join("exe"))? == path_identity(&owner_exe)?,
        "admission peer is not the installed upstream owner",
    )?;
    same_namespaces(owner)?;
    let mut answer = String::new();
    peer.take(MAX_REPORT + 1).read_to_string(&mut answer)?;
    require(
        answer.len() as u64 <= MAX_REPORT,
        "oversized Native owner observation",
    )?;
    let value: Value = json::from_str_unique(&answer).map_err(io::Error::other)?;
    require(
        value["schema_version"] == 1
            && value["topology"] == "single"
            && value["campaign_id"] == run.campaign
            && value["cell"] == run.cell
            && value["run_id"] == run.id,
        "Native owner does not match the requested run",
    )?;
    Ok((owner, value))
}

fn property<'a>(output: &'a str, key: &str) -> io::Result<&'a str> {
    let mut values = output
        .lines()
        .filter_map(|line| line.split_once('='))
        .filter_map(|(name, value)| (name == key).then_some(value));
    match (values.next(), values.next()) {
        (Some(value), None) => Ok(value),
        _ => Err(missing(key)),
    }
}

fn watchdog_ping(output: &str) -> io::Result<u64> {
    let timestamp = property(output, "WatchdogTimestampMonotonic")?
        .parse::<u64>()
        .map_err(io::Error::other)?;
    require(timestamp != 0, "systemd watchdog heartbeat is missing")?;
    Ok(timestamp)
}

fn epoch_now() -> io::Result<u64> {
    let now = RealClock.now();
    require(
        now.is_finite() && now > 0.0,
        "cannot observe blackbox budget expiry",
    )?;
    Ok(now as u64)
}

fn budget_and_session(
    run: &Run,
    node: &str,
    model: &str,
    source: &str,
    now: u64,
) -> io::Result<()> {
    require(safe_id(node), "invalid blackbox node name")?;
    let dir = run.repo.join("docs/logs").join(node);
    let budget = fs::read_to_string(dir.join("serve_budget.env"))?;
    let floor = property(&budget, "floor_mib")?
        .parse::<u64>()
        .map_err(io::Error::other)?;
    let expiry = property(&budget, "expires_epoch")?
        .parse::<u64>()
        .map_err(io::Error::other)?;
    require(
        property(&budget, "label")? == run.id && floor > run.floor_mib && expiry > now,
        "this run does not own a live blackbox budget above the Native floor",
    )?;
    let session: Value = json::from_str_unique(&fs::read_to_string(
        dir.join("sessions").join(format!("{}.json", run.id)),
    )?)
    .map_err(io::Error::other)?;
    require(
        session["session_id"] == run.id
            && session["topology"] == "single"
            && session["config_file"] == run.cell
            && session["model"] == model
            && session["image"] == source
            && session.get("stopped_epoch").is_some_and(Value::is_null)
            && session.get("stopped_utc").is_some_and(Value::is_null)
            && session["started_epoch"]
                .as_u64()
                .is_some_and(|started| started != 0 && started <= now),
        "open blackbox session does not match this Native run",
    )
}

fn verify_membership(
    kernel: &Kernel<'_>,
    manager_pid: u32,
    record: &Value,
    floor_mib: u64,
    manager_show: impl FnOnce(&str) -> io::Result<String>,
) -> io::Result<(u32, u64)> {
    let group = field(record, "group")?;
    let unit = group
        .rsplit('/')
        .next()
        .filter(|unit| unit.starts_with("evs-native-") && unit.ends_with(".service"))
        .ok_or_else(|| missing("transient service name"))?;
    let guard = pid(record, "guard_pid")?;
    let leader = pid(&record["process"], "pid")?;
    let (guard_parent, _, guard_starttime) = proc_stat(kernel.proc, guard)?;
    require(
        guard_parent == manager_pid && guard_starttime == field(record, "guard_starttime")?,
        "scope guard identity changed or its parent differs from the checked user manager",
    )?;
    require(
        observed_payload(kernel.proc, leader, guard)? == record["process"],
        "Native payload identity changed",
    )?;
    let (guard_group, directory) = kernel.member(guard, unit)?;
    require(
        guard_group == group && kernel.member(leader, unit)?.0 == group,
        "Native cgroup membership changed",
    )?;
    let events = File::open(directory.join("cgroup.events"))?;
    let meta = events.metadata()?;
    require(
        meta.dev() == number(record, "events_device")?
            && meta.ino() == number(record, "events_inode")?
            && populated(&events)?,
        "Native cgroup identity changed or became empty",
    )?;
    let scope = Armed {
        pid: guard,
        group: group.into(),
        directory,
        events,
        device: meta.dev(),
        inode: meta.ino(),
        available_mib: kernel.available_mib(floor_mib)?,
    };
    let output = manager_show(unit)?;
    require(
        verify_unit(&output, &scope)?,
        "Native transient service is not active",
    )?;
    Ok((leader, watchdog_ping(&output)?))
}

fn tcp_listener(v4: &str, v6: &str, port: u16) -> io::Result<u64> {
    let mut inode = None;
    for (table, ipv4) in [(v4, true), (v6, false)] {
        for line in table.lines().skip(1) {
            let fields: Vec<_> = line.split_whitespace().collect();
            require(fields.len() >= 10, "invalid kernel TCP observation")?;
            let (addr, local_port) = fields[1]
                .split_once(':')
                .ok_or_else(|| missing("TCP endpoint"))?;
            let local_port = u16::from_str_radix(local_port, 16).map_err(io::Error::other)?;
            if local_port != port || fields[3] != "0A" {
                continue;
            }
            require(
                ipv4 && u32::from_str_radix(addr, 16) == Ok(u32::from_ne_bytes([127, 0, 0, 1]))
                    && inode.is_none(),
                "Native port has another listener or does not bind only IPv4 loopback",
            )?;
            inode = Some(fields[9].parse::<u64>().map_err(io::Error::other)?);
        }
    }
    inode
        .filter(|n| *n != 0)
        .ok_or_else(|| missing("Native listener inode"))
}

fn listener(proc: &Path, pid: u32, port: u16) -> io::Result<u64> {
    let leader = proc.join(pid.to_string());
    let inode = tcp_listener(
        &fs::read_to_string(leader.join("net/tcp"))?,
        &fs::read_to_string(leader.join("net/tcp6"))?,
        port,
    )?;
    let wanted = PathBuf::from(format!("socket:[{inode}]"));
    for fd in fs::read_dir(leader.join("fd"))? {
        match fs::read_link(fd?.path()) {
            Ok(target) if target == wanted => return Ok(inode),
            Ok(_) => (),
            Err(error) if error.kind() == io::ErrorKind::NotFound => (),
            Err(error) => return Err(error),
        }
    }
    Err(invalid(
        "observed listener is outside the exact Native payload process",
    ))
}

#[derive(Debug)]
struct Endpoint {
    port: u16,
    inode: u64,
    watchdog_ping: u64,
}

fn inspect_live(run: &Run, owner: u32, record: &Value) -> io::Result<Endpoint> {
    run.active_campaign()?;
    let source = field(record, "source_image")?;
    budget_and_session(
        run,
        field(record, "node")?,
        field(record, "model")?,
        source,
        epoch_now()?,
    )?;
    let client = Path::new(field(record, "client_vllm")?);
    let log = Path::new(field(record, "engine_log")?);
    owned_regular(client, true)?;
    owned_regular(log, false)?;
    require(
        path_identity(client)?
            == (
                number(record, "client_device")?,
                number(record, "client_inode")?,
            ),
        "prepared Native client was replaced",
    )?;
    preparation(run, client, source)?;
    let kernel = Kernel {
        proc: Path::new(PROC),
        cgroup: Path::new(CGROUP),
    };
    let manager = Manager::connect()?;
    let (leader, watchdog_ping) = verify_membership(&kernel, manager.pid, record, run.floor_mib, |unit| {
        let show = manager.show(Path::new("/usr/bin/systemctl"), unit);
        manager_output(show, Deadline::after(Duration::from_secs(WATCHDOG_SECS)))
    })?;
    let leader_proc = kernel.proc.join(leader.to_string());
    let argv = fs::read(leader_proc.join("cmdline"))?;
    let client_arg = argv
        .split(|byte| *byte == 0)
        .take(2)
        .any(|arg| arg == client.as_os_str().as_bytes());
    require(
        client_arg
            && log == run.dir().join("engine.log")
            && path_identity(log)?
                == path_identity(&kernel.proc.join(owner.to_string()).join("fd/2"))?
            && path_identity(log)? == path_identity(&leader_proc.join("fd/2"))?,
        "current Native payload does not own the prepared client or engine log",
    )?;
    same_namespaces(leader)?;
    let guard = pid(record, "guard_pid")?;
    let owner_exe = run.repo.join(RUNTIME).join("native_vllm_scope");
    require(
        path_identity(&kernel.proc.join(guard.to_string()).join("exe"))?
            == path_identity(&owner_exe)?,
        "current guard is not the installed upstream scope executable",
    )?;
    let port = u16::try_from(number(record, "port")?).map_err(io::Error::other)?;
    Ok(Endpoint {
        port,
        inode: listener(kernel.proc, leader, port)?,
        watchdog_ping,
    })
}

fn local_http(url: &str, body: Option<&Value>, timeout: u64) -> io::Result<(u16, String)> {
    let agent = ureq::Agent::config_builder()
        .proxy(None)
        .max_redirects(0)
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(timeout)))
        .build()
        .new_agent();
    let response = match body {
        Some(body) => agent
            .post(url)
            .header("Content-Type", "application/json")
            .send(body.to_string()),
        None => agent.get(url).call(),
    }
    .map_err(io::Error::other)?;
    let code = response.status().as_u16();
    let text = if body.is_some() {
        response
            .into_body()
            .with_config()
            .limit(64 * 1024)
            .read_to_string()
            .map_err(io::Error::other)?
    } else {
        String::new()
    };
    Ok((code, text))
}

type Http = fn(&str, Option<&Value>, u64) -> io::Result<(u16, String)>;

fn readiness(port: u16, model: &str, http: Http) -> io::Result<()> {
    let base = format!("http://127.0.0.1:{port}");
    require(
        http(&format!("{base}/health"), None, 5)?.0 == 200,
        "Native listener health is not 200",
    )?;
    let body = json!({"model": model, "messages": [{"role": "user", "content": SMOKE_PROMPT}], "max_tokens": 256});
    let (code, body) = http(&format!("{base}/v1/chat/completions"), Some(&body), 30)?;
    require(code == 200, "Native chat inference HTTP status is not 200")?;
    let answer: Value = json::from_str_unique(&body).map_err(io::Error::other)?;
    let message = &answer["choices"][0]["message"];
    let nonempty = |value: &Value| value.as_str().is_some_and(|s| !s.trim().is_empty());
    if nonempty(&message["content"]) {
        return Ok(());
    }
    require(
        nonempty(&message["reasoning"]) || nonempty(&message["reasoning_content"]),
        "Native chat inference returned no content",
    )?;
    let body = json!({"model": model, "prompt": "2+2=", "max_tokens": 32});
    let (code, body) = http(&format!("{base}/v1/completions"), Some(&body), 30)?;
    let answer: Value = json::from_str_unique(&body).map_err(io::Error::other)?;
    require(
        code == 200 && nonempty(&answer["choices"][0]["text"]),
        "Native completion inference failed",
    )
}

fn verify_with(
    floor_mib: u64,
    mut observe: impl FnMut() -> io::Result<(u32, Value)>,
    inspect: impl Fn(u32, &Value) -> io::Result<Endpoint>,
    http: Http,
) -> io::Result<Value> {
    let (owner, record) = observe()?;
    let endpoint = inspect(owner, &record)?;
    readiness(endpoint.port, field(&record, "model")?, http)?;
    let heartbeat_deadline = Deadline::after(Duration::from_secs(WATCHDOG_SECS));
    loop {
        let (owner_after, after) = observe()?;
        require(
            owner == owner_after && record == after,
            "Native owner changed during readiness",
        )?;
        let current = inspect(owner_after, &after)?;
        require(
            current.port == endpoint.port && current.inode == endpoint.inode,
            "Native listener changed during readiness",
        )?;
        if current.watchdog_ping > endpoint.watchdog_ping {
            break;
        }
        require(
            current.watchdog_ping == endpoint.watchdog_ping && heartbeat_deadline.pending(),
            "Native watchdog did not report a fresh heartbeat",
        )?;
        thread::sleep(Duration::from_millis(250));
    }
    let mut result = record;
    result["kind"] = json!("native_serve_admission");
    result["provenance"] = json!("live_owner_kernel_manager_and_inference");
    result["protection"] = json!({
        "c1_active": true, "oom_score_adj": 800, "host_mem_available_floor_mib": floor_mib,
    });
    result["health"] = json!({"http_status": 200});
    result["inference"] = json!({"ok": true});
    Ok(result)
}

pub(super) fn verify(args: &[OsString]) -> io::Result<Value> {
    let run = Run::parse(args)?;
    verify_with(
        run.floor_mib,
        || peer_snapshot(&run),
        |owner, record| inspect_live(&run, owner, record),
        local_http,
    )
}

#[cfg(test)]
#[path = "admission_checks.rs"]
mod checks;
