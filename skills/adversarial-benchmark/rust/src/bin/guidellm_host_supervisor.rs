use agent_runtime_support::serde_json;
#[path = "guidellm_memory.rs"]
mod guidellm_memory;

use rustix::event::{poll, PollFd, PollFlags};
use rustix::time::{
    timerfd_create, timerfd_settime, Itimerspec, TimerfdClockId, TimerfdFlags, TimerfdTimerFlags,
    Timespec,
};
use std::env;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, AsRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::os::unix::net::UnixStream;
use std::os::unix::process::ExitStatusExt;
use std::path::{Component, Path, PathBuf};
use std::process::{Child, Command, ExitCode, ExitStatus, Stdio};
use std::sync::atomic::{AtomicI32, Ordering};

const USAGE: &str =
    "[--probe-resources | --observe-local-oom] --memory-mib NUM --network host|none [--timeout-s NUM] -- <absolute program> [args]";
const SCOPED_ENV: &[&str] = &[
    "PATH",
    "LANG",
    "TMPDIR",
    "XDG_CACHE_HOME",
    "HF_HOME",
    "HF_HUB_OFFLINE",
    "HF_DATASETS_OFFLINE",
    "TRANSFORMERS_OFFLINE",
    "PYTHONNOUSERSITE",
    "PYTHONDONTWRITEBYTECODE",
    "PYTHONSAFEPATH",
];
const SETUP_SECONDS: u64 = 30;
const STOP_SECONDS: u64 = 5;
const TEARDOWN_SECONDS: u64 = SETUP_SECONDS + STOP_SECONDS;
const CHECK_INTERVAL: Timespec = Timespec {
    tv_sec: 0,
    tv_nsec: 25_000_000,
};
const READY: u8 = 1;
const REPORT_BYTES: usize = 3 + 4 * size_of::<u64>();
const CGROUP_ROOT: &str = "/sys/fs/cgroup";
static SIGNAL: AtomicI32 = AtomicI32::new(0);

#[derive(Clone, Copy, PartialEq)]
enum Network {
    Host,
    None,
}

impl Network {
    fn parse(value: &OsStr) -> Option<Self> {
        match value.as_bytes() {
            b"host" => Some(Self::Host),
            b"none" => Some(Self::None),
            _ => None,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Host => "host",
            Self::None => "none",
        }
    }
}

struct Request<'a> {
    memory_bytes: u64,
    network: Network,
    timeout_s: Option<u64>,
    command: &'a [OsString],
    probe_resources: bool,
    observe_local_oom: bool,
}

fn positive(value: &OsStr) -> Option<u64> {
    let value = value.to_str()?;
    if !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    value.parse::<u64>().ok().filter(|number| *number > 0)
}

fn request(args: &[OsString]) -> Option<Request<'_>> {
    let probe_resources = args.first().is_some_and(|arg| arg == "--probe-resources");
    let observe_local_oom = args.first().is_some_and(|arg| arg == "--observe-local-oom");
    let args = if probe_resources || observe_local_oom {
        &args[1..]
    } else {
        args
    };
    let [memory_flag, memory, network_flag, network, remaining @ ..] = args else {
        return None;
    };
    if memory_flag != "--memory-mib" || network_flag != "--network" {
        return None;
    }
    let (timeout_s, command) = match remaining {
        [] if probe_resources => (None, remaining),
        [separator, command @ ..] if separator == "--" => (None, command),
        [flag, timeout, separator, command @ ..] if flag == "--timeout-s" && separator == "--" => {
            let seconds = positive(timeout)?;
            seconds.checked_mul(1_000_000)?;
            (Some(seconds), command)
        }
        _ => return None,
    };
    if !probe_resources {
        Path::new(command.first()?).is_absolute().then_some(())?;
    } else if !command.is_empty() {
        return None;
    }
    let network = Network::parse(network)?;
    if observe_local_oom && network != Network::Host {
        return None;
    }
    Some(Request {
        memory_bytes: positive(memory)?.checked_mul(1024 * 1024)?,
        network,
        timeout_s,
        command,
        probe_resources,
        observe_local_oom,
    })
}

fn require(condition: bool, message: &'static str) -> io::Result<()> {
    if condition {
        Ok(())
    } else {
        Err(io::Error::other(message))
    }
}

fn prerequisites() -> io::Result<(PathBuf, i32, OsString)> {
    require(
        rustix::fs::statfs("/proc")?.f_type == rustix::fs::PROC_SUPER_MAGIC
            && rustix::fs::statfs(CGROUP_ROOT)?.f_type as u64 == libc::CGROUP2_SUPER_MAGIC as u64,
        "requires procfs and a unified cgroup-v2 mount",
    )?;
    let uid = rustix::process::geteuid().as_raw();
    require(uid != 0, "requires an unprivileged user manager")?;
    let runtime = PathBuf::from(format!("/run/user/{uid}"));
    let dir = fs::symlink_metadata(&runtime)?;
    require(
        dir.is_dir() && dir.uid() == uid && dir.mode() & 0o777 == 0o700,
        "requires an owned /run/user runtime directory with mode 0700",
    )?;
    let socket = runtime.join("systemd/private");
    let meta = fs::symlink_metadata(&socket)?;
    require(
        meta.file_type().is_socket() && meta.uid() == uid,
        "invalid user manager socket",
    )?;
    let peer = UnixStream::connect(socket)?;
    let mut credentials = libc::ucred {
        pid: 0,
        uid: 0,
        gid: 0,
    };
    let mut length = std::mem::size_of_val(&credentials) as libc::socklen_t;
    // SAFETY: SO_PEERCRED writes at most the supplied size into the ucred buffer.
    let result = unsafe {
        libc::getsockopt(
            peer.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&mut credentials as *mut libc::ucred).cast(),
            &mut length,
        )
    };
    if result != 0 {
        return Err(io::Error::last_os_error());
    }
    require(
        length as usize == std::mem::size_of_val(&credentials)
            && credentials.pid > 1
            && credentials.uid == uid,
        "user manager peer has unexpected credentials",
    )?;
    let net = fs::read_link("/proc/self/ns/net")?;
    require(
        fs::read_link(format!("/proc/{}/ns/net", credentials.pid))? == net,
        "caller and user manager occupy different network namespaces",
    )?;
    Ok((runtime, credentials.pid, net.into_os_string()))
}

fn verify_memory(root: &Path, membership: &str, unit: &OsStr, bytes: u64) -> io::Result<PathBuf> {
    let relative = membership
        .strip_suffix('\n')
        .unwrap_or(membership)
        .strip_prefix("0::/")
        .ok_or_else(|| io::Error::other("missing unified cgroup membership"))?;
    let relative = Path::new(relative);
    require(
        relative.file_name() == Some(unit)
            && relative
                .components()
                .all(|part| matches!(part, Component::Normal(_)))
            && !relative.as_os_str().as_bytes().contains(&b'\n'),
        "service is outside its dedicated cgroup",
    )?;
    let cgroup = root.join(relative);
    require(
        fs::read_to_string(cgroup.join("cgroup.type"))?.trim() == "domain"
            && positive(OsStr::new(
                fs::read_to_string(cgroup.join("memory.max"))?.trim(),
            )) == Some(bytes)
            && fs::read_to_string(cgroup.join("memory.swap.max"))?.trim() == "0",
        "service cgroup lacks the requested aggregate memory limit or zero swap",
    )?;
    Ok(cgroup)
}

fn verify_network(network: Network, host: &OsStr, child: &OsStr, devices: &str) -> io::Result<()> {
    if network == Network::Host {
        return require(
            child == host,
            "service is outside the caller's network namespace",
        );
    }
    require(
        child != host,
        "PrivateNetwork did not separate the service from the host",
    )?;
    let mut interfaces = devices.lines().skip(2);
    require(
        interfaces
            .next()
            .and_then(|line| line.split_once(':'))
            .map(|(name, _)| name.trim())
            == Some("lo")
            && interfaces.next().is_none(),
        "private network namespace must contain only the loopback interface",
    )
}

fn request_frame(command: &[OsString]) -> io::Result<Vec<u8>> {
    let mut frame = vec![0; 4];
    let workdir = env::current_dir()?;
    frame.extend_from_slice(workdir.as_os_str().as_bytes());
    frame.push(0);
    for key in SCOPED_ENV {
        if let Some(value) = env::var_os(key) {
            frame.extend_from_slice(key.as_bytes());
            frame.push(b'=');
            frame.extend_from_slice(value.as_bytes());
            frame.push(0);
        }
    }
    frame.push(0);
    for arg in command {
        frame.extend_from_slice(arg.as_bytes());
        frame.push(0);
    }
    let size = u32::try_from(frame.len() - 4).map_err(io::Error::other)?;
    frame[..4].copy_from_slice(&size.to_le_bytes());
    Ok(frame)
}

fn payload(frame: &[u8]) -> io::Result<Command> {
    let invalid = || io::Error::other("invalid private launch request");
    let mut fields = frame
        .strip_suffix(&[0])
        .ok_or_else(invalid)?
        .split(|byte| *byte == 0);
    let workdir = Path::new(OsStr::from_bytes(fields.next().ok_or_else(invalid)?));
    let mut scoped_env = Vec::new();
    for entry in fields.by_ref().take_while(|entry| !entry.is_empty()) {
        let separator = entry
            .iter()
            .position(|byte| *byte == b'=')
            .ok_or_else(invalid)?;
        let (key, value) = (&entry[..separator], &entry[separator + 1..]);
        require(
            SCOPED_ENV.iter().any(|allowed| allowed.as_bytes() == key),
            "invalid scoped setting",
        )?;
        scoped_env.push((OsStr::from_bytes(key), OsStr::from_bytes(value)));
    }
    let program = Path::new(OsStr::from_bytes(fields.next().ok_or_else(invalid)?));
    require(
        workdir.is_absolute() && program.is_absolute(),
        "launch paths must be absolute",
    )?;
    let mut command = Command::new(program);
    command
        .args(fields.map(OsStr::from_bytes))
        .current_dir(workdir)
        .env_clear()
        .envs(scoped_env)
        .stdin(Stdio::null());
    Ok(command)
}

fn exit_status(status: ExitStatus) -> u8 {
    status
        .code()
        .or_else(|| status.signal().map(|signal| 128 + signal))
        .and_then(|code| u8::try_from(code).ok())
        .unwrap_or(1)
}

#[derive(Debug, PartialEq, Eq)]
struct Outcome {
    code: u8,
    local_oom: Option<[u64; 4]>,
}

impl Outcome {
    fn write_result(&self, control: &mut impl Write) -> io::Result<()> {
        let mut report = [0; REPORT_BYTES - 1];
        report[0] = self.code;
        if let Some(counters) = self.local_oom {
            report[1] = 1;
            for (slot, value) in report[2..].as_chunks_mut::<8>().0.iter_mut().zip(counters) {
                *slot = value.to_le_bytes();
            }
        }
        control.write_all(&report)
    }

    fn from_report(report: &[u8; REPORT_BYTES], code: u8) -> io::Result<Self> {
        require(
            report[..2] == [READY, code],
            "user service result did not match the waiting manager",
        )?;
        let local_oom = match report[2] {
            0 if report[3..].iter().all(|byte| *byte == 0) => None,
            1 if code != 0 => {
                let mut counters = [0; 4];
                for (counter, bytes) in counters.iter_mut().zip(report[3..].as_chunks::<8>().0) {
                    *counter = u64::from_le_bytes(*bytes);
                }
                require(
                    counters[1] > counters[0] && counters[3] > counters[2],
                    "invalid local cgroup OOM counter delta",
                )?;
                Some(counters)
            }
            _ => return Err(io::Error::other("invalid user service outcome")),
        };
        Ok(Self { code, local_oom })
    }
}

enum Boundary {
    Probe(serde_json::Value),
    Run {
        observe_local_oom: bool,
        counters: Option<guidellm_memory::LocalOom>,
    },
}

fn service(
    mut control: impl Read + Write + AsFd,
    verify: impl FnOnce() -> io::Result<Boundary>,
) -> io::Result<u8> {
    let mut size = [0; 4];
    control.read_exact(&mut size)?;
    let size = u32::from_le_bytes(size) as u64;
    let mut frame = Vec::new();
    (&mut control).take(size).read_to_end(&mut frame)?;
    require(frame.len() as u64 == size, "launch request was cancelled")?;
    let (observe_local_oom, counters) = match verify()? {
        Boundary::Probe(observation) => {
            println!("{observation}");
            control.write_all(&[READY])?;
            Outcome {
                code: 0,
                local_oom: None,
            }
            .write_result(&mut control)?;
            return Ok(0);
        }
        Boundary::Run {
            observe_local_oom,
            counters,
        } => (observe_local_oom, counters),
    };
    let mut command = payload(&frame)?;
    if observe_local_oom {
        use rustix::process::{set_dumpable_behavior, DumpableBehavior};
        set_dumpable_behavior(DumpableBehavior::NotDumpable)?;
        command.stdout(rustix::io::fcntl_dupfd_cloexec(io::stderr(), 3)?);
    }
    control.write_all(&[READY])?;
    let mut child = command.spawn()?;
    loop {
        if let Some(status) = child.try_wait()? {
            let code = exit_status(status);
            let local_oom = if code == 0 {
                None
            } else {
                counters.and_then(guidellm_memory::LocalOom::after_failure)
            };
            Outcome { code, local_oom }.write_result(&mut control)?;
            return Ok(code);
        }
        let mut descriptor = [PollFd::new(&control, PollFlags::IN)];
        if poll(&mut descriptor, Some(&CHECK_INTERVAL))? != 0 {
            // The caller has closed the control socket. Exiting also triggers systemd's cgroup teardown.
            child.kill()?;
            child.wait()?;
            return Err(io::Error::other("launch request was cancelled"));
        }
    }
}

fn service_entry(args: &[OsString]) -> io::Result<u8> {
    let [unit, memory, network, host_net, manager_pid, mode] = args else {
        return Err(io::Error::other("invalid service entry"));
    };
    let input = rustix::io::fcntl_dupfd_cloexec(io::stdin(), 3)?;
    service(File::from(input), || {
        let parent = rustix::process::getppid().map(|pid| pid.as_raw_pid());
        require(
            parent.is_some() && parent == manager_pid.to_str().and_then(|pid| pid.parse().ok()),
            "service did not start under the verified user manager",
        )?;
        require(
            rustix::fs::statfs("/proc")?.f_type == rustix::fs::PROC_SUPER_MAGIC
                && rustix::fs::statfs(CGROUP_ROOT)?.f_type as u64
                    == libc::CGROUP2_SUPER_MAGIC as u64,
            "service requires procfs and a unified cgroup-v2 mount",
        )?;
        let bytes =
            positive(memory).ok_or_else(|| io::Error::other("invalid service memory limit"))?;
        let mount = Path::new(CGROUP_ROOT);
        let group = verify_memory(
            mount,
            &fs::read_to_string("/proc/self/cgroup")?,
            unit,
            bytes,
        )?;
        verify_network(
            Network::parse(network)
                .ok_or_else(|| io::Error::other("invalid service network mode"))?,
            host_net,
            fs::read_link("/proc/self/ns/net")?.as_os_str(),
            &fs::read_to_string("/proc/self/net/dev")?,
        )?;
        if mode == "probe" {
            guidellm_memory::observe(&group, mount, bytes).map(Boundary::Probe)
        } else if mode == "measure" {
            Ok(Boundary::Run {
                observe_local_oom: true,
                counters: guidellm_memory::LocalOom::arm(&group).ok(),
            })
        } else if mode == "run" {
            Ok(Boundary::Run {
                observe_local_oom: false,
                counters: None,
            })
        } else {
            Err(io::Error::other("invalid service mode"))
        }
    })
}

fn systemd_command(
    request: &Request<'_>,
    unit: &str,
    helper: &Path,
    runtime: &Path,
    manager_pid: i32,
    host_net: &OsStr,
) -> Command {
    let mut command = Command::new("/usr/bin/systemd-run");
    command
        .env_clear()
        .env("XDG_RUNTIME_DIR", runtime)
        .env("LANG", "C")
        .args([
            "--user",
            "--wait",
            "--pipe",
            "--quiet",
            "--collect",
            "--no-ask-password",
            "--expand-environment=no",
            "--service-type=exec",
            "--property=ExitType=main",
            "--property=Restart=no",
            "--property=Delegate=no",
            "--property=KillMode=control-group",
            "--property=SendSIGKILL=yes",
            "--property=FinalKillSignal=SIGKILL",
            "--property=MemoryAccounting=yes",
            "--property=MemorySwapMax=0",
            "--property=UnsetEnvironment=LD_AUDIT LD_LIBRARY_PATH LD_PRELOAD LD_PROFILE GCONV_PATH GLIBC_TUNABLES",
        ])
        .arg(format!("--unit={unit}"))
        .arg(format!("--property=TimeoutStartSec={SETUP_SECONDS}s"))
        .arg(format!("--property=TimeoutStopSec={STOP_SECONDS}s"))
        .arg(format!("--property=MemoryMax={}", request.memory_bytes))
        .arg(if request.network == Network::None {
            "--property=PrivateNetwork=yes"
        } else {
            "--property=PrivateNetwork=no"
        });
    if let Some(seconds) = request.timeout_s {
        command.arg(format!("--property=RuntimeMaxSec={seconds}s"));
    }
    command
        .arg("--")
        .arg(helper)
        .arg("--service")
        .arg(unit)
        .arg(request.memory_bytes.to_string())
        .arg(request.network.name())
        .arg(host_net)
        .arg(manager_pid.to_string())
        .arg(if request.probe_resources {
            "probe"
        } else if request.observe_local_oom {
            "measure"
        } else {
            "run"
        });
    command
}

extern "C" fn record_signal(signal: i32) {
    SIGNAL.store(signal, Ordering::Relaxed);
}

fn install_handlers() -> io::Result<()> {
    for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP, libc::SIGQUIT] {
        // SAFETY: The handler has the signal ABI and only updates a lock-free atomic.
        if unsafe { libc::signal(signal, record_signal as *const () as libc::sighandler_t) }
            == libc::SIG_ERR
        {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

fn arm_deadline(timer: &OwnedFd, seconds: u64) -> io::Result<()> {
    timerfd_settime(
        timer,
        TimerfdTimerFlags::empty(),
        &Itimerspec {
            it_interval: Timespec::default(),
            it_value: Timespec {
                tv_sec: seconds.try_into().map_err(io::Error::other)?,
                tv_nsec: 0,
            },
        },
    )?;
    Ok(())
}

fn wait_for_expiry(timer: &OwnedFd) -> io::Result<bool> {
    let mut descriptor = [PollFd::new(timer, PollFlags::IN)];
    match poll(&mut descriptor, Some(&CHECK_INTERVAL)) {
        Ok(count) => Ok(count != 0),
        Err(rustix::io::Errno::INTR) => Ok(false),
        Err(error) => Err(error.into()),
    }
}

fn monitor(
    child: &mut Child,
    mut control: &File,
    mut frame: &[u8],
    timeout_s: Option<u64>,
    deadline: &OwnedFd,
) -> io::Result<Outcome> {
    let mut reports = [0; REPORT_BYTES];
    let mut received = 0;
    loop {
        let signal = SIGNAL.load(Ordering::Relaxed);
        if signal != 0 {
            return Ok(Outcome {
                code: (128 + signal) as u8,
                local_oom: None,
            });
        }
        if !frame.is_empty() {
            match control.write(frame) {
                Ok(size) => frame = &frame[size..],
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => (),
                Err(error) => return Err(error),
            }
        }
        let status = child.try_wait()?;
        let previous = received;
        if received < reports.len() {
            match control.read(&mut reports[received..]) {
                Ok(0) => {
                    return Err(io::Error::other(
                        "user service closed without confirming the payload result",
                    ))
                }
                Ok(size) => received += size,
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => (),
                Err(error) => return Err(error),
            }
        }
        if let Some(status) = status {
            let code = exit_status(status);
            require(
                received == reports.len(),
                "user service exited without confirming the payload result",
            )?;
            return Outcome::from_report(&reports, code);
        }
        if received != previous {
            require(reports[0] == READY, "invalid service readiness response")?;
            let seconds = if received == reports.len() {
                TEARDOWN_SECONDS
            } else {
                timeout_s.unwrap_or(0)
            };
            arm_deadline(deadline, seconds)?;
        }
        if wait_for_expiry(deadline)? {
            return match received {
                0 => Err(io::Error::other("user service did not verify its execution boundary before the startup deadline")),
                1 => Err(io::Error::new(io::ErrorKind::TimedOut, "payload exceeded the requested timeout")),
                _ => Err(io::Error::other("user service teardown could not be confirmed")),
            };
        }
    }
}

fn wait_for_runner(child: &mut Child, deadline: &OwnedFd) -> io::Result<()> {
    arm_deadline(deadline, TEARDOWN_SECONDS)?;
    while child.try_wait()?.is_none() {
        require(
            !wait_for_expiry(deadline)?,
            "user service teardown could not be confirmed",
        )?;
    }
    Ok(())
}

fn supervise(mut command: Command, frame: &[u8], timeout_s: Option<u64>) -> io::Result<Outcome> {
    let (control, service) = UnixStream::pair()?;
    control.set_nonblocking(true)?;
    let control = File::from(OwnedFd::from(control));
    let deadline = timerfd_create(TimerfdClockId::Monotonic, TimerfdFlags::CLOEXEC)?;
    arm_deadline(&deadline, SETUP_SECONDS)?;
    let mut child = command.stdin(OwnedFd::from(service)).spawn()?;
    // Command retains its copy of the service descriptor after spawn.
    drop(command);
    let result = monitor(&mut child, &control, frame, timeout_s, &deadline);
    drop(control);
    if let Err(error) = wait_for_runner(&mut child, &deadline) {
        child.kill()?;
        child.wait()?;
        return Err(error);
    }
    result
}

fn run(request: Request<'_>) -> io::Result<u8> {
    install_handlers()?;
    if request.observe_local_oom {
        use rustix::process::{set_dumpable_behavior, DumpableBehavior};
        set_dumpable_behavior(DumpableBehavior::NotDumpable)?;
    }
    let (runtime, manager_pid, host_net) = prerequisites()
        .map_err(|error| io::Error::other(format!("user manager prerequisites failed: {error}")))?;
    let helper = env::current_exe()?;
    require(
        helper.to_str().is_some(),
        "supervisor executable path must be UTF-8 for systemd",
    )?;
    let uuid = fs::read_to_string("/proc/sys/kernel/random/uuid")?
        .trim()
        .replace('-', "");
    require(
        uuid.len() == 32 && uuid.bytes().all(|byte| byte.is_ascii_hexdigit()),
        "invalid kernel-generated unit identifier",
    )?;
    let unit = format!("evs_guidellm_{uuid}.service");
    let command = systemd_command(&request, &unit, &helper, &runtime, manager_pid, &host_net);
    let outcome = supervise(command, &request_frame(request.command)?, request.timeout_s)?;
    if request.observe_local_oom {
        if let Some([oom_before, oom_after, oom_kill_before, oom_kill_after]) = outcome.local_oom {
            println!(
                "{}",
                serde_json::json!({
                    "source": "guidellm_host_supervisor/cgroup-v2-memory.events.local",
                    "unit": unit, "payload_exit_status": outcome.code,
                    "memory_max_bytes": request.memory_bytes, "memory_swap_max_bytes": 0,
                    "oom_before": oom_before, "oom_after": oom_after,
                    "oom_kill_before": oom_kill_before, "oom_kill_after": oom_kill_after,
                })
            );
        }
    }
    Ok(outcome.code)
}

fn main() -> ExitCode {
    let args: Vec<OsString> = env::args_os().skip(1).collect();
    let result = match args.split_first() {
        Some((option, args)) if option == "--service" => service_entry(args),
        _ => match request(&args) {
            Some(request) => run(request),
            None => {
                eprintln!("usage: guidellm_host_supervisor {USAGE}");
                return ExitCode::from(2);
            }
        },
    };
    match result {
        Ok(code) => ExitCode::from(code),
        Err(error) => {
            eprintln!("guidellm_host_supervisor: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    use std::os::fd::BorrowedFd;

    struct LocalControl {
        input: Cursor<Vec<u8>>,
        output: Vec<u8>,
        ready_fd: io::PipeReader,
        _open_pipe: io::PipeWriter,
    }

    impl LocalControl {
        fn new() -> Self {
            Self::with_command(&[])
        }

        fn with_command(command: &[OsString]) -> Self {
            let (ready_fd, open_pipe) = io::pipe().unwrap();
            Self {
                input: Cursor::new(request_frame(command).unwrap()),
                output: Vec::new(),
                ready_fd,
                _open_pipe: open_pipe,
            }
        }
    }

    impl Read for LocalControl {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            self.input.read(buffer)
        }
    }

    impl Write for LocalControl {
        fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
            self.output.write(buffer)
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl AsFd for LocalControl {
        fn as_fd(&self) -> BorrowedFd<'_> {
            self.ready_fd.as_fd()
        }
    }

    #[test]
    fn no_payload_probe_attests_controls_without_a_launch_command() {
        let arguments = [
            "--probe-resources",
            "--memory-mib",
            "256",
            "--network",
            "none",
        ]
        .map(OsString::from);
        let request = request(&arguments).unwrap();
        assert!(request.probe_resources && request.command.is_empty());
        assert_eq!(request.memory_bytes, 256 * 1024 * 1024);
        let mut control = LocalControl::new();
        let result = service(&mut control, || {
            Ok(Boundary::Probe(serde_json::json!({"fixture": true})))
        });
        assert_eq!(result.unwrap(), 0);
        let report = control.output.try_into().unwrap();
        assert_eq!(
            Outcome::from_report(&report, 0).unwrap(),
            Outcome {
                code: 0,
                local_oom: None
            }
        );
    }

    #[test]
    fn unverified_boundary_cannot_reach_payload_launch() {
        let mut control = LocalControl::new();
        let result = service(&mut control, || {
            Err(io::Error::other("fixture denied cgroup"))
        });
        assert_eq!(result.unwrap_err().to_string(), "fixture denied cgroup");
        assert!(control.output.is_empty());
    }

    #[test]
    fn a_failed_owned_child_needs_local_counter_deltas_even_if_it_prints_a_claim() {
        let dir = env::temp_dir().join(format!("guidellm-guard-fixture-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let counters = dir.join("memory.events.local");
        for (sample, status, expected) in [
            ("oom 4\noom_kill 3\n", 8, None),
            ("oom 4\noom_kill 4\n", 8, None),
            ("oom 5\noom_kill 4\n", 8, Some([4, 5, 3, 4])),
            ("oom 5\noom_kill 4\n", 0, None),
        ] {
            fs::write(&counters, "oom 4\noom_kill 3\n").unwrap();
            let arguments = [
                "/bin/sh".into(), "-c".into(),
                "printf 'claimed oom on payload stdout\\n'; printf '%s' \"$2\" > \"$1\"; exit \"$3\"".into(),
                "bounded-fixture".into(), counters.clone().into_os_string(),
                sample.into(), status.to_string().into(),
            ];
            let mut control = LocalControl::with_command(&arguments);
            let result = service(&mut control, || {
                Ok(Boundary::Run {
                    observe_local_oom: true,
                    counters: Some(guidellm_memory::LocalOom::fixture(File::open(&counters)?)?),
                })
            });
            assert_eq!(result.unwrap(), status);
            let report = control.output.try_into().unwrap();
            assert_eq!(
                Outcome::from_report(&report, status).unwrap().local_oom,
                expected
            );
            assert!(Outcome::from_report(&report, status ^ 1).is_err());
        }
        fs::remove_dir_all(dir).unwrap();
    }
}
