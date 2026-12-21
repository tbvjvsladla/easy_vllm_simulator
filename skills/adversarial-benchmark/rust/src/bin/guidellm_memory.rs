use agent_runtime_support::serde_json::{json, Value};
use std::fs::File;
use std::io::{Read, Seek};
use std::{fs, io, path::Path};

pub(super) struct LocalOom {
    file: File,
    before: OomCounters,
}

impl LocalOom {
    pub(super) fn arm(group: &Path) -> io::Result<Self> {
        let file = File::open(group.join("memory.events.local"))?;
        if rustix::fs::fstatfs(&file)?.f_type as u64 != libc::CGROUP2_SUPER_MAGIC as u64 {
            return Err(io::Error::other(
                "local memory counters are outside cgroup v2",
            ));
        }
        Self::baseline(file)
    }

    fn baseline(mut file: File) -> io::Result<Self> {
        let before = Self::counters(&mut file)?;
        Ok(Self { file, before })
    }

    #[cfg(test)]
    pub(super) fn fixture(file: File) -> io::Result<Self> {
        Self::baseline(file)
    }

    fn counters(file: &mut File) -> io::Result<OomCounters> {
        file.rewind()?;
        let mut text = String::new();
        file.take(4096).read_to_string(&mut text)?;
        OomCounters::parse(&text)
    }

    pub(super) fn after_failure(mut self) -> Option<[u64; 4]> {
        self.before.exhaustion(Self::counters(&mut self.file).ok()?)
    }
}

#[derive(Clone, Copy)]
struct OomCounters {
    oom: u64,
    kill: u64,
}

impl OomCounters {
    fn parse(text: &str) -> io::Result<Self> {
        let read = |name| {
            let mut values = text.lines().filter_map(|line| {
                let (key, value) = line.split_once(' ')?;
                (key == name).then_some(value)
            });
            match (values.next(), values.next()) {
                (Some(value), None) => parse_counter(value),
                _ => Err(io::Error::other(
                    "local cgroup OOM counter is absent or ambiguous",
                )),
            }
        };
        Ok(Self {
            oom: read("oom")?,
            kill: read("oom_kill")?,
        })
    }

    fn exhaustion(self, after: Self) -> Option<[u64; 4]> {
        (after.oom > self.oom && after.kill > self.kill)
            .then_some([self.oom, after.oom, self.kill, after.kill])
    }
}

pub(super) fn observe(cgroup: &Path, memory_mount: &Path, budget_bytes: u64) -> io::Result<Value> {
    let available = mem_available(&fs::read_to_string("/proc/meminfo")?)?;
    let mut limiting = None;
    // The newly created tool cgroup has its own declared hard cap. Its parents
    // can impose a tighter limit shared with already-running processes.
    for ancestor in cgroup.ancestors().skip(1) {
        let scope = ancestor
            .strip_prefix(memory_mount)
            .map_err(io::Error::other)?;
        let max = read_ancestor_limit(ancestor, scope.as_os_str().is_empty())?;
        if let Some(max) = max {
            let current = read_counter(ancestor.join("memory.current"))?;
            let remaining = max.saturating_sub(current);
            if limiting
                .as_ref()
                .is_none_or(|(least, _)| remaining < *least)
            {
                limiting = Some((
                    remaining,
                    json!({
                        "scope": format!("/{}", scope.display()),
                        "memory_max_bytes": max, "memory_current_bytes": current,
                    }),
                ));
            }
        }
        if ancestor == memory_mount {
            break;
        }
    }
    Ok(json!({
        "source": "guidellm_host_supervisor/linux-cgroup-v2",
        "host_mem_available_bytes": available,
        "ancestor_memory": limiting.map(|(_, row)| row),
        "memory_max_bytes": budget_bytes,
        "memory_swap_max_bytes": 0,
    }))
}

fn parse_counter(value: &str) -> io::Result<u64> {
    value.parse::<u64>().map_err(io::Error::other)
}

fn read_counter(path: impl AsRef<Path>) -> io::Result<u64> {
    parse_counter(fs::read_to_string(path)?.trim())
}

fn read_ancestor_limit(path: &Path, at_mount_root: bool) -> io::Result<Option<u64>> {
    match fs::read_to_string(path.join("memory.max")) {
        Ok(value) if value.trim() == "max" => Ok(None),
        Ok(value) => parse_counter(value.trim()).map(Some),
        Err(e) if at_mount_root && e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn mem_available(meminfo: &str) -> io::Result<u64> {
    let mut values = meminfo
        .lines()
        .filter_map(|line| line.strip_prefix("MemAvailable:"));
    if let Some(value) = values.next() {
        let fields: Vec<_> = value.split_whitespace().collect();
        if let [amount, "kB"] = fields.as_slice() {
            if values.next().is_none() {
                return parse_counter(amount)?
                    .checked_mul(1024)
                    .ok_or_else(|| io::Error::other("MemAvailable overflows bytes"));
            }
        }
    }
    Err(io::Error::other(
        "Linux MemAvailable is absent or ambiguous",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linux_available_requires_an_explicit_unambiguous_kernel_counter() {
        assert_eq!(
            mem_available("MemFree: 10 kB\nMemAvailable: 13 kB\n").unwrap(),
            13 * 1024
        );
        for invalid in [
            "MemFree: 10 kB",
            "MemAvailable: 10 MB",
            "MemAvailable: 1 kB\nMemAvailable: 2 kB",
        ] {
            assert!(mem_available(invalid).is_err());
        }
    }

    #[test]
    fn local_exhaustion_needs_both_counters_to_advance() {
        let before = OomCounters::parse("oom_kill 7\nmax 10\noom 9\n").unwrap();
        let after = OomCounters::parse("oom 10\noom_kill 8\noom_group_kill 0\n").unwrap();
        assert_eq!(before.exhaustion(after), Some([9, 10, 7, 8]));
        for sample in [
            "oom 9\noom_kill 8\n",
            "oom 10\noom_kill 7\n",
            "oom 3\noom_kill 2\n",
        ] {
            assert_eq!(before.exhaustion(OomCounters::parse(sample).unwrap()), None);
        }
        for sample in [
            "oom 10\n",
            "oom 10\noom_kill 8\noom 11\n",
            "oom bogus\noom_kill 8\n",
        ] {
            assert!(OomCounters::parse(sample).is_err());
        }
    }
}
