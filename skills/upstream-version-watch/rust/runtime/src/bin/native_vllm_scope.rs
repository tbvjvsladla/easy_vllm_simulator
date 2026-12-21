//! Foreground C1 owner for one prepared Native vLLM process tree.
//! The producer holds stdin as a lease, sends G after ARMED, and waits for CLEAN on teardown.
use std::env;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, AsRawFd};
use std::os::linux::net::SocketAddrExt;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{FileExt, FileTypeExt, MetadataExt, OpenOptionsExt};
use std::os::unix::net::{SocketAddr, UnixDatagram, UnixStream};
use std::path::{Component, Path, PathBuf};
use std::process::{self, Child, Command, ExitCode, Stdio};
use std::thread;
use std::time::Duration;
use upstream_runtime::native_multinode::{Clock, RealClock, WATCHDOG_INTERVAL_S};

#[path = "native_vllm_scope/admission.rs"]
mod admission;

const PROC: &str = "/proc";
const CGROUP: &str = "/sys/fs/cgroup";
const OOM_SCORE: &str = "800";
const START_SECS: u64 = 30;
const STOP_SECS: u64 = 5;
const WATCHDOG_SECS: u64 = 6;
const CHECK: Duration = Duration::from_millis(50);
const FRAME_MAX: usize = libc::PIPE_BUF;
const RELEASE: u8 = b'G';
/// `--host-floor-mib` is the node's manifest `host_safety.mem_floor_mib` (plan_26120817 D12): the caller reads it and passes it;
/// there is no default (an owned run also checks it against the run's manifest).
const USAGE: &str = "--ram-required-mib MIB --host-floor-mib MIB [--env NAME]... -- /absolute/venv/bin/vllm [args]";

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::other(message.into())
}

fn require(condition: bool, message: &str) -> io::Result<()> {
    if condition {
        Ok(())
    } else {
        Err(invalid(message))
    }
}

fn positive(value: &OsStr) -> io::Result<u64> {
    value
        .to_str()
        .and_then(|s| s.parse::<u64>().ok())
        .filter(|n| *n != 0)
        .ok_or_else(|| invalid("expected a positive integer"))
}

struct Request {
    ram_mib: u64,
    floor_mib: u64,
    frame: Vec<u8>,
    serving: Option<admission::Serving>,
}

impl Request {
    fn new(args: &[OsString]) -> io::Result<Self> {
        let (owned, args) = match args {
            [flag, repo, topology, campaign, cell, run, node, model, port, source, tail @ ..]
                if flag == "--owned" =>
            {
                (
                    Some(
                        [
                            repo, topology, campaign, cell, run, node, model, port, source,
                        ]
                        .map(Clone::clone),
                    ),
                    tail,
                )
            }
            _ => (None, args),
        };
        let [flag, ram, floor_flag, floor, tail @ ..] = args else {
            return Err(invalid(format!("usage: {USAGE}")));
        };
        require(flag == "--ram-required-mib", "expected --ram-required-mib")?;
        require(floor_flag == "--host-floor-mib", "expected --host-floor-mib (manifest host_safety.mem_floor_mib)")?;
        let ram_mib = positive(ram)?;
        let floor_mib = positive(floor)?;
        let mut frame = vec![0; 4];
        append(&mut frame, env::current_dir()?.as_os_str());
        let mut tail = tail;
        while let [flag, name, rest @ ..] = tail {
            if flag != "--env" {
                break;
            }
            let bytes = name.as_bytes();
            require(
                !bytes.is_empty()
                    && (bytes[0].is_ascii_alphabetic() || bytes[0] == b'_')
                    && bytes
                        .iter()
                        .all(|b| b.is_ascii_alphanumeric() || *b == b'_'),
                "invalid environment name",
            )?;
            let mut pair = name.clone();
            pair.push("=");
            pair.push(
                env::var_os(name)
                    .ok_or_else(|| invalid("requested environment variable is absent"))?,
            );
            append(&mut frame, &pair);
            tail = rest;
        }
        let [separator, program, argv @ ..] = tail else {
            return Err(invalid("expected -- and an absolute payload program"));
        };
        require(
            separator == "--" && Path::new(program).is_absolute(),
            "expected -- and an absolute payload program",
        )?;
        frame.push(0);
        for arg in std::iter::once(program).chain(argv) {
            append(&mut frame, arg);
        }
        require(
            frame.len() <= FRAME_MAX,
            "payload frame exceeds one atomic pipe write",
        )?;
        let length = (frame.len() - 4) as u32;
        frame[..4].copy_from_slice(&length.to_le_bytes());
        let serving = owned
            .as_ref()
            .map(|args| admission::Serving::parse(args, program))
            .transpose()?;
        if let Some(serving) = &serving {
            require(
                serving.floor_mib() == floor_mib,
                "--host-floor-mib differs from the run manifest host_safety.mem_floor_mib",
            )?;
        }
        Ok(Self {
            ram_mib,
            floor_mib,
            frame,
            serving,
        })
    }
}

fn append(frame: &mut Vec<u8>, value: &OsStr) {
    frame.extend_from_slice(value.as_bytes());
    frame.push(0);
}

fn payload(control: &mut impl Read) -> io::Result<Command> {
    let mut header = [0; 4];
    control.read_exact(&mut header)?;
    let length = u32::from_le_bytes(header) as usize;
    require(
        length > 0 && length <= FRAME_MAX - header.len(),
        "invalid payload frame size",
    )?;
    let mut frame = vec![0; length];
    control.read_exact(&mut frame)?;
    let frame = frame
        .strip_suffix(&[0])
        .ok_or_else(|| invalid("unterminated payload frame"))?;
    let mut fields = frame.split(|byte| *byte == 0);
    let cwd = Path::new(OsStr::from_bytes(
        fields
            .next()
            .ok_or_else(|| invalid("missing payload workdir"))?,
    ));
    require(cwd.is_absolute(), "payload workdir must be absolute")?;
    let mut vars = Vec::new();
    loop {
        let field = fields
            .next()
            .ok_or_else(|| invalid("missing environment terminator"))?;
        if field.is_empty() {
            break;
        }
        let split = field
            .iter()
            .position(|b| *b == b'=')
            .ok_or_else(|| invalid("invalid environment field"))?;
        vars.push((
            OsStr::from_bytes(&field[..split]),
            OsStr::from_bytes(&field[split + 1..]),
        ));
    }
    let program = OsStr::from_bytes(
        fields
            .next()
            .ok_or_else(|| invalid("missing payload program"))?,
    );
    require(Path::new(program).is_absolute(), "payload must be absolute")?;
    let mut command = Command::new(program);
    command
        .current_dir(cwd)
        .env_clear()
        .envs(vars)
        .args(fields.map(OsStr::from_bytes))
        .stdin(Stdio::null())
        .stdout(io::stderr())
        .stderr(Stdio::inherit());
    Ok(command)
}

struct Kernel<'a> {
    proc: &'a Path,
    cgroup: &'a Path,
}

impl Kernel<'_> {
    fn available_mib(&self, minimum: u64) -> io::Result<u64> {
        let text = fs::read_to_string(self.proc.join("meminfo"))?;
        let mut observations = text
            .lines()
            .filter_map(|line| line.strip_prefix("MemAvailable:"));
        let first = observations
            .next()
            .ok_or_else(|| invalid("missing MemAvailable"))?;
        let mut fields = first.split_whitespace();
        let kib = fields
            .next()
            .ok_or_else(|| invalid("missing MemAvailable value"))?
            .parse::<u64>()
            .map_err(|_| invalid("invalid MemAvailable value"))?;
        require(
            fields.next() == Some("kB") && fields.next().is_none() && observations.next().is_none(),
            "ambiguous MemAvailable observation",
        )?;
        let mib = kib / 1024;
        if mib < minimum {
            return Err(invalid(format!(
                "MemAvailable {mib} MiB below required {minimum} MiB"
            )));
        }
        Ok(mib)
    }

    fn member(&self, pid: u32, unit: &str) -> io::Result<(String, PathBuf)> {
        let proc = self.proc.join(pid.to_string());
        require(
            fs::read_to_string(proc.join("oom_score_adj"))?.trim() == OOM_SCORE,
            "effective oom_score_adj is not 800",
        )?;
        let group = fs::read_to_string(proc.join("cgroup"))?;
        let path = group
            .trim_end_matches('\n')
            .strip_prefix("0::/")
            .filter(|s| {
                !s.is_empty()
                    && !s.bytes().any(|b| b.is_ascii_whitespace())
                    && s.split('/').all(|s| !s.is_empty() && s != "." && s != "..")
            })
            .ok_or_else(|| invalid("ambiguous unified cgroup membership"))?;
        let relative = Path::new(path);
        require(
            relative.file_name() == Some(OsStr::new(unit))
                && relative
                    .components()
                    .all(|part| matches!(part, Component::Normal(_))),
            "process is outside its dedicated service cgroup",
        )?;
        let directory = self.cgroup.join(relative);
        require(
            fs::read_to_string(directory.join("cgroup.type"))?.trim() == "domain",
            "service cgroup is not a domain",
        )?;
        Ok((format!("/{path}"), directory))
    }

    fn arm(&self, pid: u32, unit: &str, ram_mib: u64, floor_mib: u64) -> io::Result<Armed> {
        let (group, directory) = self.member(pid, unit)?;
        let pids = fs::read_to_string(directory.join("cgroup.procs"))?;
        require(
            pids.trim() == pid.to_string(),
            "dedicated service cgroup has unexpected processes",
        )?;
        for entry in fs::read_dir(&directory)? {
            require(
                !entry?.file_type()?.is_dir(),
                "dedicated service cgroup has a subgroup",
            )?;
        }
        let events = File::open(directory.join("cgroup.events"))?;
        require(populated(&events)?, "service cgroup is not populated")?;
        let available_mib = self.available_mib(ram_mib.max(floor_mib))?;
        let metadata = events.metadata()?;
        Ok(Armed {
            pid,
            group,
            directory,
            events,
            device: metadata.dev(),
            inode: metadata.ino(),
            available_mib,
        })
    }
}

struct Armed {
    pid: u32,
    group: String,
    directory: PathBuf,
    events: File,
    device: u64,
    inode: u64,
    available_mib: u64,
}

fn populated(events: &File) -> io::Result<bool> {
    let mut buf = [0; 256];
    let size = events.read_at(&mut buf, 0)?;
    let text = std::str::from_utf8(&buf[..size]).map_err(|_| invalid("invalid cgroup.events"))?;
    let mut values = text
        .lines()
        .filter_map(|line| line.strip_prefix("populated "));
    match (values.next(), values.next()) {
        (Some("0"), None) => Ok(false),
        (Some("1"), None) => Ok(true),
        _ => Err(invalid("undecidable cgroup population")),
    }
}

impl Armed {
    fn empty(&self) -> io::Result<bool> {
        match populated(&self.events) {
            Ok(live) => Ok(!live),
            Err(error) if error.raw_os_error() == Some(libc::ENODEV) => {
                // Kernfs deactivates this open file on cgroup removal. A cgroup with live tasks cannot be removed.
                self.directory.try_exists().map(|exists| !exists)
            }
            Err(error) => Err(error),
        }
    }
}

struct Manager {
    pid: u32,
    runtime: PathBuf,
}

impl Manager {
    // The checked unprivileged manager pattern is shared with the D08 GuideLLM candidate.
    fn connect() -> io::Result<Self> {
        for (path, magic) in [
            (c"/proc", libc::PROC_SUPER_MAGIC),
            (c"/sys/fs/cgroup", libc::CGROUP2_SUPER_MAGIC),
        ] {
            // SAFETY: statfs initializes the output on success and each path is NUL-terminated.
            let mut fs = std::mem::MaybeUninit::<libc::statfs>::uninit();
            if unsafe { libc::statfs(path.as_ptr(), fs.as_mut_ptr()) } != 0 {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: statfs succeeded.
            require(
                unsafe { fs.assume_init() }.f_type as libc::c_long == magic as libc::c_long,
                "requires real procfs and a unified cgroup-v2 mount",
            )?;
        }
        // SAFETY: geteuid has no arguments or memory preconditions.
        let uid = unsafe { libc::geteuid() };
        require(uid != 0, "requires an unprivileged user manager")?;
        let runtime = PathBuf::from(format!("/run/user/{uid}"));
        let dir = fs::symlink_metadata(&runtime)?;
        require(
            dir.is_dir() && dir.uid() == uid && dir.mode() & 0o777 == 0o700,
            "invalid user runtime directory",
        )?;
        let socket = runtime.join("systemd/private");
        let meta = fs::symlink_metadata(&socket)?;
        require(
            meta.file_type().is_socket() && meta.uid() == uid,
            "invalid user manager socket",
        )?;
        let peer = UnixStream::connect(socket)?;
        let pid = peer_pid(&peer, uid)?;
        same_namespaces(pid)?;
        let manager_exe = fs::metadata(format!("/proc/{pid}/exe"))?;
        let verified = ["/usr/lib/systemd/systemd", "/lib/systemd/systemd"]
            .into_iter()
            .filter_map(|path| fs::metadata(path).ok())
            .any(|systemd| {
                systemd.is_file()
                    && systemd.uid() == 0
                    && systemd.mode() & 0o022 == 0
                    && (manager_exe.dev(), manager_exe.ino()) == (systemd.dev(), systemd.ino())
            });
        require(
            verified,
            "user manager peer is not the installed systemd executable",
        )?;
        Ok(Self { pid, runtime })
    }

    fn command(&self, executable: &Path) -> Command {
        let mut command = Command::new(executable);
        command
            .env_clear()
            .env("XDG_RUNTIME_DIR", &self.runtime)
            .env("LC_ALL", "C")
            .arg("--user");
        command
    }

    fn runner(
        &self,
        executable: &Path,
        helper: &Path,
        unit: &str,
        ram_mib: u64,
        floor_mib: u64,
    ) -> Command {
        let mut command = self.command(executable);
        command
            .args([
                "--wait",
                "--pipe",
                "--quiet",
                "--collect",
                "--no-ask-password",
                "--expand-environment=no",
                "--service-type=notify",
                "--property=ExitType=main",
                "--property=Restart=no",
                "--property=Delegate=no",
                "--property=KillMode=control-group",
                "--property=SendSIGKILL=yes",
                "--property=FinalKillSignal=SIGKILL",
                "--property=OOMPolicy=stop",
                "--property=NoNewPrivileges=yes",
                "--property=NotifyAccess=main",
                "--property=WatchdogSignal=SIGKILL",
            ])
            .arg(format!("--unit={unit}"))
            .arg(format!("--property=OOMScoreAdjust={OOM_SCORE}"))
            .arg(format!("--property=TimeoutStartSec={START_SECS}s"))
            .arg(format!("--property=TimeoutStopSec={STOP_SECS}s"))
            .arg(format!("--property=WatchdogSec={WATCHDOG_SECS}s"))
            .arg("--")
            .arg(helper)
            .arg("--guard")
            .arg(unit)
            .arg(self.pid.to_string())
            .arg(ram_mib.to_string())
            .arg(floor_mib.to_string());
        command
    }

    fn show(&self, executable: &Path, unit: &str) -> Command {
        let mut command = self.command(executable);
        command.args(["--no-pager", "show", "--property=ActiveState,MainPID,ControlGroup,KillMode,SendSIGKILL,FinalKillSignal,Delegate,WatchdogUSec,NotifyAccess,WatchdogSignal,OOMPolicy,ExitType,Restart,TimeoutStopUSec,NoNewPrivileges,Type,WatchdogTimestampMonotonic", "--", unit]);
        command
    }
}

fn peer_pid(peer: &UnixStream, uid: u32) -> io::Result<u32> {
    let mut credentials = std::mem::MaybeUninit::<libc::ucred>::uninit();
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: getsockopt receives a valid writable ucred buffer and its size.
    if unsafe {
        libc::getsockopt(
            peer.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            credentials.as_mut_ptr().cast(),
            &mut len,
        )
    } != 0
    {
        return Err(io::Error::last_os_error());
    }
    require(
        len as usize == std::mem::size_of::<libc::ucred>(),
        "invalid user manager credentials",
    )?;
    // SAFETY: getsockopt returned a full ucred.
    let credentials = unsafe { credentials.assume_init() };
    require(
        credentials.pid > 1 && credentials.uid == uid,
        "unexpected Unix peer identity",
    )?;
    Ok(credentials.pid as u32)
}

fn same_namespaces(peer: u32) -> io::Result<()> {
    for ns in ["pid", "cgroup", "net"] {
        require(
            fs::read_link(format!("/proc/{peer}/ns/{ns}"))?
                == fs::read_link(format!("/proc/self/ns/{ns}"))?,
            "user manager namespace differs from caller or guard",
        )?;
    }
    Ok(())
}

fn verify_unit(output: &str, scope: &Armed) -> io::Result<bool> {
    let field = |key| {
        let mut values = output
            .lines()
            .filter_map(|line| line.split_once('='))
            .filter_map(|(name, value)| (name == key).then_some(value));
        match (values.next(), values.next()) {
            (Some(value), None) => Ok(value),
            _ => Err(invalid(format!("cannot determine service property {key}"))),
        }
    };
    let watchdog = format!("{WATCHDOG_SECS}s");
    let stop = format!("{STOP_SECS}s");
    let pid = scope.pid.to_string();
    for (key, expected) in [
        ("MainPID", pid.as_str()),
        ("ControlGroup", scope.group.as_str()),
        ("KillMode", "control-group"),
        ("Delegate", "no"),
        ("SendSIGKILL", "yes"),
        ("WatchdogUSec", &watchdog),
        ("NotifyAccess", "main"),
        ("OOMPolicy", "stop"),
        ("ExitType", "main"),
        ("Type", "notify"),
        ("Restart", "no"),
        ("TimeoutStopUSec", &stop),
        ("NoNewPrivileges", "yes"),
    ] {
        if field(key)? != expected {
            return Err(invalid(format!(
                "unexpected effective service property {key}"
            )));
        }
    }
    for key in ["FinalKillSignal", "WatchdogSignal"] {
        require(
            matches!(field(key)?, "9" | "SIGKILL"),
            "service group kill signal is not SIGKILL",
        )?;
    }
    match field("ActiveState")? {
        "active" => Ok(true),
        "activating" => Ok(false),
        _ => Err(invalid("protected service did not become active")),
    }
}

fn input_ready(input: &impl AsFd, timeout: Duration) -> io::Result<bool> {
    let mut fd = libc::pollfd {
        fd: input.as_fd().as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: poll receives one initialized record that is writable through this call.
    let result = unsafe {
        libc::poll(
            &mut fd,
            1,
            timeout.as_millis().try_into().unwrap_or(i32::MAX),
        )
    };
    if result < 0 {
        let error = io::Error::last_os_error();
        if error.kind() == io::ErrorKind::Interrupted {
            return Ok(false);
        }
        return Err(error);
    }
    require(
        fd.revents & libc::POLLNVAL == 0,
        "invalid control descriptor",
    )?;
    Ok(result != 0)
}

#[derive(Clone, Copy)]
struct Deadline(f64);

impl Deadline {
    fn after(duration: Duration) -> Self {
        Self(RealClock.mono() + duration.as_secs_f64())
    }

    fn pending(self) -> bool {
        RealClock.mono() < self.0
    }
}

fn wait(child: &mut Child, deadline: Deadline) -> io::Result<std::process::ExitStatus> {
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }
        require(
            deadline.pending(),
            "owned process did not exit before its deadline",
        )?;
        thread::sleep(CHECK);
    }
}

fn reap_owned(child: &mut Child) -> io::Result<()> {
    if child.try_wait()?.is_none() {
        child.kill()?;
        wait(child, Deadline::after(Duration::from_secs(1)))?;
    }
    Ok(())
}

fn line_before(input: &mut (impl Read + AsFd), deadline: Deadline) -> io::Result<String> {
    let mut line = Vec::new();
    while deadline.pending() && line.len() < 128 {
        if input_ready(input, CHECK)? {
            let mut byte = [0];
            input.read_exact(&mut byte)?;
            if byte[0] == b'\n' {
                return String::from_utf8(line).map_err(|_| invalid("invalid guard protocol"));
            }
            line.push(byte[0]);
        }
    }
    Err(invalid("missing bounded guard response"))
}

fn manager_output(mut show: Command, deadline: Deadline) -> io::Result<String> {
    let mut child = show.stdout(Stdio::piped()).spawn()?;
    let result = wait(&mut child, deadline);
    if result.is_err() {
        reap_owned(&mut child)?;
    }
    require(result?.success(), "manager could not identify the service")?;
    let mut output = String::new();
    child
        .stdout
        .take()
        .ok_or_else(|| invalid("missing manager response"))?
        .read_to_string(&mut output)?;
    Ok(output)
}

fn manager_ready(show: impl Fn() -> Command, scope: &Armed, deadline: Deadline) -> io::Result<()> {
    loop {
        if verify_unit(&manager_output(show(), deadline)?, scope)? {
            return Ok(());
        }
        require(
            deadline.pending(),
            "guard service was never watchdog-active",
        )?;
        thread::sleep(CHECK);
    }
}

fn supervise(
    mut runner: Command,
    show: impl Fn() -> Command,
    kernel: &Kernel<'_>,
    unit: &str,
    request: &Request,
    lease: &mut (impl Read + AsFd),
    report: &mut impl Write,
) -> io::Result<()> {
    kernel.available_mib(request.ram_mib.max(request.floor_mib))?;
    let deadline = Deadline::after(Duration::from_secs(START_SECS));
    let mut client = runner
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let mut commands = client
        .stdin
        .take()
        .ok_or_else(|| invalid("missing guard control pipe"))?;
    let mut replies = client
        .stdout
        .take()
        .ok_or_else(|| invalid("missing guard report pipe"))?;
    let mut armed = None;
    let result = (|| {
        let pid = line_before(&mut replies, deadline)?
            .strip_prefix("GUARD ")
            .and_then(|s| s.parse::<u32>().ok())
            .filter(|n| *n > 1)
            .ok_or_else(|| invalid("invalid guard PID"))?;
        armed = Some(kernel.arm(pid, unit, request.ram_mib, request.floor_mib)?);
        let scope = armed.as_ref().ok_or_else(|| invalid("scope unavailable"))?;
        manager_ready(&show, scope, deadline)?;
        let publisher = request
            .serving
            .as_ref()
            .map(admission::Serving::bind)
            .transpose()?;
        writeln!(
            report,
            "ARMED {} {} {} {} {} {}",
            scope.pid, scope.group, scope.device, scope.inode, OOM_SCORE, scope.available_mib
        )?;
        report.flush()?;
        while deadline.pending() {
            require(client.try_wait()?.is_none(), "guard exited before release")?;
            if input_ready(lease, CHECK)? {
                let mut byte = [0];
                lease.read_exact(&mut byte)?;
                require(byte == [RELEASE], "invalid producer release")?;
                let current = kernel.arm(pid, unit, request.ram_mib, request.floor_mib)?;
                require(
                    (scope.device, scope.inode) == (current.device, current.inode),
                    "service cgroup was replaced before release",
                )?;
                if let Some(serving) = &request.serving {
                    serving.preflight()?;
                    manager_ready(&show, scope, deadline)?;
                }
                commands.write_all(&request.frame)?;
                let publication = request
                    .serving
                    .as_ref()
                    .map(|serving| {
                        let leader = line_before(&mut replies, deadline)?
                            .strip_prefix("PAYLOAD ")
                            .and_then(|value| value.parse::<u32>().ok())
                            .filter(|n| *n > 1)
                            .ok_or_else(|| invalid("missing managed payload identity"))?;
                        let payload = admission::observed_payload(kernel.proc, leader, scope.pid)?;
                        require(
                            kernel.member(leader, unit)?.0 == scope.group,
                            "payload left its prepared cgroup",
                        )?;
                        serving
                            .snapshot(scope, &payload, kernel)
                            .map(|snapshot| snapshot.to_string())
                    })
                    .transpose()?;
                loop {
                    if let Some(status) = client.try_wait()? {
                        require(status.success(), "managed payload failed")?;
                        require(
                            line_before(&mut replies, Deadline::after(CHECK))? == "EXIT OK",
                            "missing normal payload exit observation",
                        )?;
                        return Ok(());
                    }
                    if input_ready(lease, CHECK)? {
                        let mut unexpected = [0];
                        let eof = lease.read(&mut unexpected)? == 0;
                        if request.serving.is_some() && eof {
                            return Ok(());
                        }
                        return Err(invalid("producer lease ended"));
                    }
                    if let (Some(publisher), Some(snapshot)) = (&publisher, &publication) {
                        publisher.publish(snapshot.as_bytes())?;
                    }
                }
            }
        }
        Err(invalid("producer did not release the scope"))
    })();
    // Closing the private pipe lets the guard exit. The manager owns the cgroup even if its main process exits first.
    drop(commands);
    let deadline = Deadline::after(Duration::from_secs(WATCHDOG_SECS + STOP_SECS + 2));
    let manager_done = wait(&mut client, deadline);
    if manager_done.is_err() {
        reap_owned(&mut client)?;
    }
    manager_done?;
    if let Some(scope) = armed {
        while !scope.empty()? {
            require(
                deadline.pending(),
                "owned cgroup remains populated after cleanup deadline",
            )?;
            thread::sleep(CHECK);
        }
        writeln!(
            report,
            "CLEAN {} {} {}",
            scope.group, scope.device, scope.inode
        )?;
        report.flush()?;
    }
    result
}

fn notify_socket() -> io::Result<UnixDatagram> {
    let value = env::var_os("NOTIFY_SOCKET")
        .ok_or_else(|| invalid("manager did not supply NOTIFY_SOCKET"))?;
    let address = if let Some(name) = value.as_bytes().strip_prefix(b"@") {
        SocketAddr::from_abstract_name(name)?
    } else {
        let path = Path::new(&value);
        require(path.is_absolute(), "invalid manager notification path")?;
        SocketAddr::from_pathname(path)?
    };
    let socket = UnixDatagram::unbound()?;
    socket.set_nonblocking(true)?;
    socket.connect_addr(&address)?;
    Ok(socket)
}

struct Guard<'a> {
    unit: &'a str,
    pid: u32,
    ram_mib: u64,
    floor_mib: u64,
    report_payload: bool,
}

fn guard_loop(
    kernel: &Kernel<'_>,
    guard: Guard<'_>,
    control: &mut (impl Read + AsFd),
    report: &mut impl Write,
    mut notify: impl FnMut(&[u8]) -> io::Result<()>,
) -> io::Result<()> {
    let Guard {
        unit,
        pid,
        ram_mib,
        floor_mib,
        report_payload,
    } = guard;
    let initial = kernel.arm(pid, unit, ram_mib, floor_mib)?;
    notify(b"READY=1\nWATCHDOG=1")?;
    writeln!(report, "GUARD {pid}")?;
    report.flush()?;
    let interval = Duration::from_secs(WATCHDOG_INTERVAL_S);
    let deadline = Deadline::after(Duration::from_secs(START_SECS));
    while !input_ready(control, interval)? {
        require(deadline.pending(), "guard release timed out")?;
        kernel.arm(pid, unit, ram_mib, floor_mib)?;
        notify(b"WATCHDOG=1")?;
    }
    let mut command = payload(control)?;
    kernel.arm(pid, unit, ram_mib, floor_mib)?;
    notify(b"WATCHDOG=1")?;
    let mut child = command.spawn()?;
    let result = (|| {
        if report_payload {
            writeln!(report, "PAYLOAD {}", child.id())?;
            report.flush()?;
        }
        loop {
            if let Some(status) = child.try_wait()? {
                if !status.success() {
                    return Err(invalid(format!("payload exited with {status}")));
                }
                writeln!(report, "EXIT OK")?;
                return report.flush();
            }
            if input_ready(control, interval)? {
                return Err(invalid("scope owner closed the control pipe"));
            }
            require(
                kernel.member(pid, unit)?.0 == initial.group,
                "guard left its cgroup",
            )?;
            match kernel.member(child.id(), unit) {
                Ok((group, _)) => require(group == initial.group, "payload left its cgroup")?,
                Err(error) => {
                    if child.try_wait()?.is_none() {
                        return Err(error);
                    }
                    continue;
                }
            }
            kernel.available_mib(floor_mib)?;
            notify(b"WATCHDOG=1")?;
        }
    })();
    if let Err(error) = result {
        if let Err(cleanup) = reap_owned(&mut child) {
            return Err(invalid(format!(
                "{error}. Payload leader cleanup failed: {cleanup}"
            )));
        }
        return Err(error);
    }
    Ok(())
}

fn check_capability(
    kernel: &Kernel<'_>,
    ram_mib: u64,
    floor_mib: u64,
    connect: impl FnOnce() -> io::Result<Manager>,
) -> io::Result<Manager> {
    kernel.available_mib(ram_mib.max(floor_mib))?;
    connect()
}

fn run(args: &[OsString]) -> io::Result<()> {
    let kernel = Kernel {
        proc: Path::new(PROC),
        cgroup: Path::new(CGROUP),
    };
    let mut lease = io::stdin().lock();
    let mut report = io::stdout().lock();
    if let [flag, scope @ ..] = args {
        if flag == "--verify-live" {
            let witness = admission::verify(scope)?;
            writeln!(report, "{witness}")?;
            return Ok(());
        }
        if flag == "--check-capability" {
            let [mib, floor] = scope else {
                return Err(invalid(
                    "expected --check-capability RAM_REQUIRED_MIB HOST_FLOOR_MIB (manifest host_safety.mem_floor_mib)",
                ));
            };
            check_capability(&kernel, positive(mib)?, positive(floor)?, Manager::connect)?;
            return Ok(());
        }
    }
    if let [flag, unit, manager, ram, floor, mode @ ..] = args {
        if flag == "--guard" {
            require(
                mode.is_empty() || mode == ["--owned"],
                "invalid scope guard mode",
            )?;
            let unit = unit
                .to_str()
                .filter(|s| s.starts_with("evs-native-") && s.ends_with(".service"))
                .ok_or_else(|| invalid("invalid transient unit name"))?;
            let manager =
                u32::try_from(positive(manager)?).map_err(|_| invalid("invalid manager PID"))?;
            // SAFETY: getppid has no arguments or memory preconditions.
            require(
                unsafe { libc::getppid() } as u32 == manager && manager > 1,
                "guard parent is not the checked manager",
            )?;
            same_namespaces(manager)?;
            require(
                env::var("WATCHDOG_USEC").ok().as_deref()
                    == Some(&format!("{}", WATCHDOG_SECS * 1_000_000)),
                "manager watchdog interval is unavailable",
            )?;
            let socket = notify_socket()?;
            return guard_loop(
                &kernel,
                Guard {
                    unit,
                    pid: process::id(),
                    ram_mib: positive(ram)?,
                    floor_mib: positive(floor)?,
                    report_payload: !mode.is_empty(),
                },
                &mut lease,
                &mut report,
                |message| {
                    require(
                        socket.send(message)? == message.len(),
                        "short manager notification",
                    )
                },
            );
        }
    }
    let request = Request::new(args)?;
    let manager = check_capability(&kernel, request.ram_mib, request.floor_mib, Manager::connect)?;
    if let Some(serving) = &request.serving {
        serving.preflight()?;
    }
    let name = fs::read_to_string("/proc/sys/kernel/random/uuid")?;
    let name = name.trim();
    require(
        name.len() == 36 && name.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-'),
        "invalid random unit identity",
    )?;
    let unit = format!("evs-native-{name}.service");
    let helper = env::current_exe()?;
    let mut runner = manager.runner(
        Path::new("/usr/bin/systemd-run"),
        &helper,
        &unit,
        request.ram_mib,
        request.floor_mib,
    );
    if request.serving.is_some() {
        runner.arg("--owned");
    }
    let show = || manager.show(Path::new("/usr/bin/systemctl"), &unit);
    supervise(
        runner,
        show,
        &kernel,
        &unit,
        &request,
        &mut lease,
        &mut report,
    )
}

fn main() -> ExitCode {
    let args: Vec<_> = env::args_os().skip(1).collect();
    if args == ["--help"] {
        println!("native_vllm_scope {USAGE}");
        return ExitCode::SUCCESS;
    }
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("native_vllm_scope: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
#[path = "native_vllm_scope_checks.rs"]
mod checks;
