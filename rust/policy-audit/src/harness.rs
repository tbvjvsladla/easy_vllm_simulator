//! `harness_verify.sh`: run (1) the policy registry audit, (2) the runtime
//! regression probe, (3) the production predicate suite, stopping at the first failure. Each stage is the Rust launcher
//! of its owner: `policies/runtime/policy_registry.sh verify`, `policies/runtime/runtime_selftest.sh`,
//! `policies/predicates/claim_predicates.sh`, then the companion launchers `policies/predicates/*_predicate.sh`.
//! A launcher that does not exist fails its stage closed.
//!
//! The command line is a `clap` command with the four passthrough options of stage 1 (`--opt value` and `--opt=value`,
//! the last of a repeated option wins, no abbreviations). `-h`/`--help` print clap's help on stdout (exit 0); a usage
//! error is clap's message on stderr with exit 2 and no stage run.
//!
//! stdout keeps the original's buffering: on a terminal every line is written at once; otherwise (a pipe or file, where
//! CPython block-buffers `print`) the harness lines are written when the process ends, after the children's output.

use clap::{Arg, Command as Cli};
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

pub const DOC: &str = include_str!("harness_verify_doc.txt");

/// The program name clap shows; the repository is found from argv[0] ([`repo_from`]), never from this.
const PROG: &str = "harness_verify.sh";

pub const PREDICATE_LAUNCHERS: &[&str] = &["companion_predicate.sh", "runtime_patch_predicate.sh"];

/// The stage-1 passthrough options (argument id, long name), in the order stage 1 receives them.
const PASSTHROUGH: [(&str, &str); 4] = [
    ("registry", "registry"),
    ("schema", "schema"),
    ("claim_bindings", "claim-bindings"),
    ("repo_root", "repo-root"),
];

pub fn command() -> Cli {
    let cmd = Cli::new(PROG)
        .about("three-stage completion gate: policy audit, runtime regression probe, production predicates")
        .long_about(DOC)
        .args_override_self(true);
    PASSTHROUGH.into_iter().fold(cmd, |cmd, (id, long)| {
        cmd.arg(
            Arg::new(id)
                .long(long)
                .value_name("PATH")
                .help(format!("passthrough to policy_registry.sh verify --{long}")),
        )
    })
}

/// CPython's `sys.stdout` for `print`: line-buffered on a terminal, otherwise flushed at exit (or past 8 KiB).
struct Out {
    tty: bool,
    pending: Vec<u8>,
}

impl Out {
    fn new() -> Self {
        Out {
            tty: std::io::stdout().is_terminal(),
            pending: Vec::new(),
        }
    }
    fn line(&mut self, text: &str) {
        self.pending.extend_from_slice(text.as_bytes());
        self.pending.push(b'\n');
        if self.tty || self.pending.len() > 8192 {
            self.flush();
        }
    }
    fn flush(&mut self) {
        let mut o = std::io::stdout().lock();
        let _ = o.write_all(&self.pending);
        let _ = o.flush();
        self.pending.clear();
    }
}

fn err_line(text: &str) {
    let mut e = std::io::stderr().lock();
    let _ = writeln!(e, "{text}");
    let _ = e.flush();
}

/// Run a launcher with bash in `repo` (stdio inherited); the returncode as Python reports it (negative = signal).
/// Pending harness lines stay buffered while the child runs, as in CPython.
fn run_stage(repo: &Path, launcher: &Path, args: &[String]) -> i32 {
    if !launcher.is_file() {
        err_line(&format!(
            "[harness_verify] ERROR stage launcher is missing (no Python fallback): {}",
            launcher.display()
        ));
        return 2;
    }
    match Command::new("bash")
        .arg(launcher)
        .args(args)
        .current_dir(repo)
        .status()
    {
        Ok(st) => {
            use std::os::unix::process::ExitStatusExt;
            match st.code() {
                Some(c) => c,
                None => -(st.signal().unwrap_or(1)),
            }
        }
        Err(e) => {
            err_line(&format!(
                "[harness_verify] ERROR cannot start bash for {}: {e}",
                launcher.display()
            ));
            2
        }
    }
}

pub fn main_with(args: &[String], repo: &Path) -> i32 {
    let parsed = match command()
        .try_get_matches_from(std::iter::once(PROG).chain(args.iter().map(String::as_str)))
    {
        Ok(m) => m,
        Err(e) if !e.use_stderr() => {
            let mut o = std::io::stdout().lock();
            let _ = write!(o, "{}", e.render());
            let _ = o.flush();
            return 0;
        }
        Err(e) => {
            let mut o = std::io::stderr().lock();
            let _ = write!(o, "{}", e.render());
            let _ = o.flush();
            return 2;
        }
    };
    if let Err(reason) = crate::adapters::verify(repo) {
        err_line(&format!("[harness_verify] {reason}"));
        return 1;
    }
    let mut out = Out::new();
    out.line("[harness_verify] stage 1/3: policy_registry.sh verify");
    let mut audit_args: Vec<String> = vec!["verify".into()];
    for (id, long) in PASSTHROUGH {
        if let Some(v) = parsed.get_one::<String>(id).filter(|v| !v.is_empty()) {
            audit_args.push(format!("--{long}"));
            audit_args.push(v.to_string());
        }
    }
    let runtime = repo.join("policies/runtime");
    let predicates = repo.join("policies/predicates");
    let finish = |out: &mut Out, code: i32| -> i32 {
        out.flush();
        code
    };
    let audit = run_stage(repo, &runtime.join("policy_registry.sh"), &audit_args);
    if audit != 0 {
        err_line(&format!("[harness_verify] BLOCKED: policy audit exited {audit} -- correction-cycle completion refused before runtime/predicate probes run."));
        return finish(&mut out, audit);
    }
    out.line("[harness_verify] stage 2/3: constitution-owned runtime regression probe");
    let rt = run_stage(repo, &runtime.join("runtime_selftest.sh"), &[]);
    if rt != 0 {
        err_line(&format!(
            "[harness_verify] BLOCKED: runtime regression probe exited {rt}."
        ));
        return finish(&mut out, 4);
    }
    out.line("[harness_verify] stage 3/3: constitution-owned production predicates");
    let mut pred = run_stage(repo, &predicates.join("claim_predicates.sh"), &[]);
    if pred == 0 {
        for name in PREDICATE_LAUNCHERS {
            let rc = run_stage(repo, &predicates.join(name), &[]);
            if rc != 0 && pred == 0 {
                pred = rc;
            }
        }
    }
    if pred != 0 {
        err_line(&format!(
            "[harness_verify] BLOCKED: production predicate suite exited {pred}."
        ));
        return finish(&mut out, 3);
    }
    out.line(
        "[harness_verify] PASS: policy audit, runtime regression, and production predicates green.",
    );
    finish(&mut out, 0)
}

pub fn repo_from(argv0: &str) -> PathBuf {
    crate::cli::repo_root_from(argv0, "harness_verify.sh")
}
