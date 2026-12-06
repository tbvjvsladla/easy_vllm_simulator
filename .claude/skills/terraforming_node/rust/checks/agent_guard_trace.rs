//! The agent guard's run loop driven with the synthetic scenarios the ORIGINAL `agent_guard._main` was traced with
//! (`checks/data/selftest/agent_guard.trace.json`: MemAvailable sequence, a monotonic clock that only `sleep` advances, a
//! fixed wall clock, a fake `subprocess.run` that records argv). Every level transition, debounce, action, event record,
//! stop-file, recorded `sudo`/`docker` argv (with timeout) and exit code must be the same. No process is ever started
//! and nothing is killed; each scenario runs in its own temporary directory. No Python is executed here.

use agent_runtime_support::serde_json::Value;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use terraforming_runtime::agent_control::pyhelp::{get_text, load_wire, str_of};
use terraforming_runtime::agent_guard::{self, Hooks};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../..")
        .canonicalize()
        .unwrap()
}

#[derive(Clone)]
struct Buf(Rc<RefCell<Vec<u8>>>);
impl std::io::Write for Buf {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.0.borrow_mut().extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn reduce(s: &str) -> String {
    if !s.contains("Traceback (most recent call last):") {
        return s.to_string();
    }
    format!(
        "{}\n",
        s.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("")
    )
}

fn walk(dir: &Path, base: &Path, out: &mut BTreeMap<String, String>) {
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            walk(&p, base, out);
        } else {
            out.insert(
                p.strip_prefix(base).unwrap().display().to_string(),
                std::fs::read_to_string(&p).unwrap(),
            );
        }
    }
}

#[test]
fn agent_guard_trace_matches_the_original() {
    let golden = repo()
        .join(".claude/skills/terraforming_node/rust/checks/data/selftest/agent_guard.trace.json");
    let Value::Array(cases) = load_wire(&std::fs::read_to_string(golden).unwrap()).unwrap() else {
        panic!("trace golden")
    };
    let scratch = std::env::temp_dir().join(format!("tf-agent-guard-trace-{}", std::process::id()));
    let mut bad = vec![];
    for c in &cases {
        let name = get_text(c, "name").unwrap();
        let dir = scratch.join(&name);
        std::fs::create_dir_all(&dir).unwrap();
        let mut setup = vec![];
        if let Some(Value::Object(d)) = c.get("setup") {
            for (k, v) in d.iter() {
                let rel = k.clone();
                let p = dir.join(&rel);
                std::fs::create_dir_all(p.parent().unwrap()).unwrap();
                std::fs::write(&p, str_of(v)).unwrap();
                setup.push(rel);
            }
        }
        std::env::set_current_dir(&dir).unwrap();
        let argv: Vec<String> = match c.get("argv") {
            Some(Value::Array(l)) => l.iter().map(str_of).collect(),
            _ => vec![],
        };
        let mems: Vec<Option<i64>> = match c.get("mem") {
            Some(Value::Array(l)) => l
                .iter()
                .map(|v| {
                    if v.is_i64() || v.is_u64() {
                        Some(v.as_i64().unwrap())
                    } else {
                        None
                    }
                })
                .collect(),
            _ => vec![],
        };
        let wall = match c.get("wall") {
            Some(n) if n.is_i64() || n.is_u64() => n.as_i64().unwrap(),
            _ => 1000,
        };
        let runs = c.get("runs").cloned().unwrap_or(Value::Null);
        let clock = Rc::new(Cell::new(1000.0f64));
        let calls: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(vec![]));
        let (out, err) = (
            Buf(Rc::new(RefCell::new(vec![]))),
            Buf(Rc::new(RefCell::new(vec![]))),
        );
        let rc = {
            let mut it = mems.into_iter();
            let (c1, c2) = (clock.clone(), clock.clone());
            let calls2 = calls.clone();
            let mut h = Hooks {
                mem: Box::new(move || it.next()),
                monotonic: Box::new(move || c1.get()),
                sleep: Box::new(move |s| c2.set(c2.get() + s)),
                wall: Box::new(move || wall),
                run: Box::new(move |argv: &[String], t: u64| {
                    calls2.borrow_mut().push(format!("{argv:?} {t}"));
                    match runs.get(&argv[0]) {
                        Some(Value::String(s)) if s == "oserror" => Err(format!(
                            "[Errno 2] No such file or directory: '{}'",
                            argv[0]
                        )),
                        Some(Value::String(s)) if s == "timeout" => {
                            Err(agent_guard::timeout_text(argv, t))
                        }
                        Some(Value::Array(l)) => Ok((
                            i32::try_from(match &l[0] {
                                n if n.is_i64() || n.is_u64() => n.as_i64().unwrap(),
                                _ => 0,
                            })
                            .unwrap(),
                            str_of(&l[1]),
                            str_of(&l[2]),
                        )),
                        _ => panic!("unexpected run {argv:?}"),
                    }
                }),
                out: Box::new(out.clone()),
                err: Box::new(err.clone()),
            };
            agent_guard::main_with(&argv, &mut h)
        };
        std::env::set_current_dir(&scratch).unwrap();
        let want_rc = match c.get("rc") {
            Some(n) if n.is_i64() || n.is_u64() => {
                Some(i32::try_from(n.as_i64().unwrap()).unwrap())
            }
            _ => None,
        };
        if rc != want_rc {
            bad.push(format!("{name}: rc golden={want_rc:?} actual={rc:?}"));
        }
        let so = String::from_utf8_lossy(&out.0.borrow()).into_owned();
        let se = String::from_utf8_lossy(&err.0.borrow()).into_owned();
        if get_text(c, "stdout").unwrap_or_default() != so {
            bad.push(format!(
                "{name}: stdout\n--- golden\n{}--- actual\n{so}",
                get_text(c, "stdout").unwrap_or_default()
            ));
        }
        if reduce(&get_text(c, "stderr").unwrap_or_default()) != reduce(&se) {
            bad.push(format!(
                "{name}: stderr\n--- golden\n{}--- actual\n{se}",
                get_text(c, "stderr").unwrap_or_default()
            ));
        }
        let mut files = BTreeMap::new();
        walk(&dir, &dir, &mut files);
        for s in &setup {
            files.remove(s);
        }
        let want: BTreeMap<String, String> = match c.get("files") {
            Some(Value::Object(d)) => d.iter().map(|(k, v)| (k.clone(), str_of(v))).collect(),
            _ => BTreeMap::new(),
        };
        if want != files {
            bad.push(format!(
                "{name}: files\n--- golden\n{want:?}\n--- actual\n{files:?}"
            ));
        }
        let want_calls: Vec<String> = match c.get("calls") {
            Some(Value::Array(l)) => l
                .iter()
                .map(|x| match x {
                    Value::Array(v) => {
                        let (a, t) = v.split_at(v.len() - 1);
                        format!(
                            "{:?} {}",
                            a.iter().map(str_of).collect::<Vec<_>>(),
                            str_of(&t[0])
                        )
                    }
                    _ => String::new(),
                })
                .collect(),
            _ => vec![],
        };
        if want_calls != *calls.borrow() {
            bad.push(format!(
                "{name}: calls golden={want_calls:?} actual={:?}",
                calls.borrow()
            ));
        }
    }
    let _ = std::fs::remove_dir_all(&scratch);
    assert!(bad.is_empty(), "trace mismatches:\n{}", bad.join("\n"));
}
