//! The command line of `topology_parity.py` (`main`, its `argparse` parser, `--self-test`) over [`crate::topology`].
//!
//! The parser is a `clap` command (a main command with `--self-test` and the subcommand `evaluate`, whose options are `--repo`,
//! `--expect {single,multi}` and `--format {json,value}`): `--opt=value`, a refused option-like value, exit status 2 for a usage
//! error and 0 for `-h`. The help and error texts are clap's.
//!
//! stdout is encoded by the codec the locale names (UTF-8 or ASCII with strict errors, so a non-ASCII report under the
//! plain C locale is the original's `UnicodeEncodeError` crash); stderr always uses `backslashreplace`, as Python does.
//! A [`Crash`] prints as a Python traceback made of logical frames (source metadata, never a native stack).

use crate::pyprofile::{encode_stream, fs_decode, with_profile, Errors, TextProfile};
use crate::topology::{self, Crash, Detail, Frame, Where};
use crate::topology_doc::DESCRIPTION;
use agent_runtime_support::pystr::PyStr;
use agent_runtime_support::pyvalue::{PyDict, PyValue};

pub const EXIT_OK: i32 = 0;
pub const EXIT_USAGE: i32 = 2;
pub const EXIT_CONTRACT_VIOLATION: i32 = 5;
const PROG: &str = "topology_parity.sh";

/// What the process leaves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliOutput {
    pub status: i32,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

/// The process environment the original's output depends on.
#[derive(Debug, Clone)]
pub struct Environment {
    /// The Python text profile of the process environment (stdout/stderr codec, file-system and preferred encodings).
    pub profile: TextProfile,
    /// The logical path of the original owner script (shown in traceback frames; metadata, never read or run).
    pub source_owner: Vec<u8>,
    /// `TMPDIR` for the self-test's temporary directories (`/tmp` when unset).
    pub tmpdir: Option<Vec<u8>>,
}

// ── command line ────────────────────────────────────────────────────────────────

const MAIN_USAGE: &str = "usage: topology_parity.sh [-h] [--self-test] {evaluate} ...\n";

/// The command line: `--self-test`, or the subcommand `evaluate` with `--repo`, `--expect {single,multi}` and `--format {json,value}`
/// (`--opt value` and `--opt=value`, a value that looks like an option is refused, no abbreviations). A usage error is status 2.
fn command() -> clap::Command {
    use clap::builder::PossibleValuesParser;
    use clap::{Arg, ArgAction, Command};
    use std::ffi::OsString;
    Command::new(PROG)
        .about(DESCRIPTION)
        .disable_help_subcommand(true)
        .arg(
            Arg::new("self_test")
                .long("self-test")
                .action(ArgAction::SetTrue)
                .help("헤더 파서 자체검사"),
        )
        .subcommand(
            Command::new("evaluate")
                .about("4자일치 판정")
                .arg(
                    Arg::new("repo")
                        .long("repo")
                        .value_name("REPO")
                        .value_parser(clap::value_parser!(OsString)),
                )
                .arg(
                    Arg::new("expect")
                        .long("expect")
                        .value_parser(PossibleValuesParser::new(["single", "multi"]))
                        .help("호출부가 기대하는 토폴로지(어긋나면 FAIL)"),
                )
                .arg(
                    Arg::new("format")
                        .long("format")
                        .value_parser(PossibleValuesParser::new(["json", "value"])),
                ),
        )
}

enum Parsed {
    Help(String),
    Usage(String),
    Run {
        self_test: bool,
        command: Option<String>,
        repo: Vec<u8>,
        expect: Option<String>,
        value_format: bool,
    },
}

fn text(bytes: &[u8]) -> PyStr {
    fs_decode(bytes)
}

fn parse(args: &[Vec<u8>]) -> Parsed {
    use std::ffi::OsString;
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    let argv = std::iter::once(OsString::from(PROG))
        .chain(args.iter().map(|arg| OsString::from_vec(arg.clone())));
    let matches = match command().try_get_matches_from(argv) {
        Ok(matches) => matches,
        Err(error) => {
            let shown = error.render().to_string();
            return if error.use_stderr() {
                Parsed::Usage(shown)
            } else {
                Parsed::Help(shown)
            };
        }
    };
    let evaluate = matches.subcommand_matches("evaluate");
    Parsed::Run {
        self_test: matches.get_flag("self_test"),
        command: evaluate.map(|_| "evaluate".to_string()),
        repo: evaluate
            .and_then(|found| found.get_one::<OsString>("repo"))
            .map_or_else(|| b".".to_vec(), |repo| repo.as_bytes().to_vec()),
        expect: evaluate.and_then(|found| found.get_one::<String>("expect").cloned()),
        value_format: evaluate
            .and_then(|found| found.get_one::<String>("format"))
            .is_some_and(|format| format == "value"),
    }
}

// ── encodings ───────────────────────────────────────────────────────────────────

/// `print(text)` to stdout: the profile's codec and error handler; an unencodable character is the original's crash.
fn encode_stdout(out: &PyStr, profile: &TextProfile) -> Result<Vec<u8>, Crash> {
    encode_stream(out, profile.stdout, profile.stdout_errors).map_err(|failure| {
        Crash::new(
            "UnicodeEncodeError",
            &PyStr::new(&failure.message),
            Where::Print,
        )
        .with_detail(Detail::Encode {
            encoding: failure.encoding,
            object: out.clone(),
            start: failure.start,
            end: failure.end,
            reason: failure.reason.clone(),
        })
    })
}

/// stderr: the stdout encoding with `backslashreplace` (never fails).
fn encode_stderr(out: &PyStr, profile: &TextProfile) -> Vec<u8> {
    encode_stream(out, profile.stdout, Errors::BackslashReplace).unwrap_or_default()
}

// ── traceback ───────────────────────────────────────────────────────────────────

/// One traceback frame as Python 3.12 prints it: the `File` line, the stripped source line and, when the marked expression is
/// only part of that line, the caret line. (Exposed unchanged for other Python-compatible command lines.)
pub fn push_frame(out: &mut PyStr, frame: &Frame) {
    out.push_py(&PyStr::new("  File \""));
    out.push_py(&text(&frame.file));
    out.push_py(&PyStr::new(&format!(
        "\", line {}, in {}\n",
        frame.line, frame.function
    )));
    if frame.code.is_empty() {
        return;
    }
    out.push_py(&PyStr::new(&format!("    {}\n", frame.code)));
    if frame.expr.is_empty() || frame.expr == frame.code {
        return;
    }
    if let Some(at) = frame.code.find(frame.expr) {
        let start = frame.code[..at].chars().count();
        let width = frame.expr.chars().count();
        out.push_py(&PyStr::new(&format!(
            "    {}{}\n",
            " ".repeat(start),
            "^".repeat(width)
        )));
    }
}

/// The traceback text of a crash: logical frames, then `Class: message`.
pub fn format_traceback(crash: &Crash, env: &Environment) -> PyStr {
    let mut out = PyStr::new("Traceback (most recent call last):\n");
    let owner = |line, function, code, expr| Frame {
        file: env.source_owner.clone(),
        line,
        function,
        code,
        expr,
    };
    let module = owner(397, "<module>", "sys.exit(main())", "main()");
    let main_run = owner(
        384,
        "main",
        "res = evaluate(args.repo, expect=args.expect)",
        "evaluate(args.repo, expect=args.expect)",
    );
    let mut frames: Vec<Frame> = Vec::new();
    match &crash.site {
        Where::Opaque => {
            out.push_py(&PyStr::new(
                "  (native: Python stack frames are not reproduced)\n",
            ));
        }
        Where::Print => frames.extend([
            module,
            owner(
                392,
                "main",
                "print(json.dumps(res, ensure_ascii=False, indent=2, sort_keys=True))",
                "print(json.dumps(res, ensure_ascii=False, indent=2, sort_keys=True))",
            ),
        ]),
        Where::Evaluate { line, code, expr } => {
            frames.extend([module, main_run, owner(*line, "evaluate", code, expr)])
        }
        Where::GitStderr {
            call_line,
            call_code,
            call_expr,
        } => {
            frames.extend([
                module,
                main_run,
                owner(*call_line, "evaluate", call_code, call_expr),
            ]);
            frames.push(owner(
                87,
                "_git",
                "proc = subprocess.run([\"git\", \"-C\", str(repo), *args],",
                "subprocess.run([\"git\", \"-C\", str(repo), *args],",
            ));
            frames.extend(topology::subprocess_frames());
        }
        Where::Campaign {
            module: module_file,
            frames: below,
        } => {
            if below.is_empty() {
                out.push_py(&PyStr::new(
                    "  (native: Python stack frames are not reproduced)\n",
                ));
            } else {
                frames.extend([
                    module,
                    main_run,
                    owner(
                        262,
                        "evaluate",
                        "camp_id = mod.active_campaign_id(str(root))",
                        "mod.active_campaign_id(str(root))",
                    ),
                ]);
                frames.push(Frame {
                    file: module_file.clone(),
                    line: 113,
                    function: "active_campaign_id",
                    code: "name = pointer.read_text(encoding=\"utf-8\").strip()",
                    expr: "pointer.read_text(encoding=\"utf-8\")",
                });
                frames.extend(below.iter().cloned());
            }
        }
    }
    for frame in &frames {
        push_frame(&mut out, frame);
    }
    out.push_py(&PyStr::new(&format!("{}: ", crash.class)));
    out.push_py(&crash.message);
    out.push_str("\n");
    out
}

// ── JSON ────────────────────────────────────────────────────────────────────────

/// `sort_keys=True`: dict keys in code-point order, recursively. A dict whose keys are not all strings has no JSON key order
/// here (the original's `TypeError` for mixed keys): a named boundary.
fn sort_keys(value: &PyValue) -> Result<PyValue, String> {
    Ok(match value.peel() {
        PyValue::Dict(dict) => {
            if dict
                .keyed_entries()
                .any(|(non_string, _, _)| non_string.is_some())
            {
                return Err("a dict with non-string keys in the report is outside the modelled JSON key order".to_string());
            }
            let mut entries: Vec<&(PyStr, PyValue)> = dict.iter().collect();
            entries.sort_by(|a, b| a.0.code_points().cmp(b.0.code_points()));
            let mut sorted = PyDict::new();
            for (key, inner) in entries {
                sorted.insert(key.clone(), sort_keys(inner)?);
            }
            PyValue::Dict(sorted)
        }
        PyValue::List(items) => {
            PyValue::List(items.iter().map(sort_keys).collect::<Result<_, _>>()?)
        }
        PyValue::Tuple(items) => {
            PyValue::Tuple(items.iter().map(sort_keys).collect::<Result<_, _>>()?)
        }
        other => other.clone(),
    })
}

fn report_text(report: &PyValue) -> Result<PyStr, Crash> {
    let sorted = sort_keys(report)
        .map_err(|why| Crash::new("TypeError", &PyStr::new(&why), Where::Opaque))?;
    sorted.dumps_pretty().map_err(|error| {
        Crash::new(
            "TypeError",
            &PyStr::new(&format!("{error:?}")),
            Where::Opaque,
        )
    })
}

// ── self test ───────────────────────────────────────────────────────────────────

fn temp_directory(env: &Environment, tag: u32) -> Vec<u8> {
    let base = env
        .tmpdir
        .clone()
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| b"/tmp".to_vec());
    let seed = std::process::id() as u64
        ^ (std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0)
            << 3)
        ^ (tag as u64);
    let alphabet = b"abcdefghijklmnopqrstuvwxyz0123456789_";
    let mut state = seed | 1;
    let mut name = b"tmp".to_vec();
    for _ in 0..8 {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        name.push(alphabet[(state % alphabet.len() as u64) as usize]);
    }
    crate::campaign::join(&base, &name)
}

/// `_self_test()`: the header parser against throwaway files in a private temporary directory (and the git enumeration of a
/// non-git directory), then the PASS line on stderr. Nothing of the checkout is read.
fn self_test(env: &Environment) -> Result<(), String> {
    use std::os::unix::ffi::OsStrExt;
    let path = |b: &[u8]| std::path::PathBuf::from(std::ffi::OsStr::from_bytes(b));
    let cleanup = |dir: &[u8]| {
        let _ = std::fs::remove_dir_all(path(dir));
    };
    let dir = temp_directory(env, 1);
    std::fs::create_dir(path(&dir)).map_err(|e| e.to_string())?;
    let outcome = (|| -> Result<(), String> {
        let file = |name: &str, body: &str| -> Result<Vec<u8>, String> {
            let p = crate::campaign::join(&dir, name.as_bytes());
            std::fs::write(path(&p), body).map_err(|e| e.to_string())?;
            Ok(p)
        };
        let check = |name: &str, ok: bool| {
            if ok {
                Ok(())
            } else {
                Err(format!("[topology_parity] self-test FAIL: {name}"))
            }
        };
        let good = file(
            "good.topology.md",
            "# t\n\n**topology: multi** · layer: topology\n\n> 본문\n",
        )?;
        check(
            "양성: 선언을 읽는다",
            topology::read_layer_header(&good).0 == Some("multi"),
        )?;
        let bad = file("bad.topology.md", "# t\n\n선언이 없다\n")?;
        check(
            "음성: 선언 부재",
            topology::read_layer_header(&bad).0.is_none(),
        )?;
        let dup = file(
            "dup.topology.md",
            "**topology: multi**\n**topology: single**\n",
        )?;
        let dup_res = topology::read_layer_header(&dup);
        check(
            "음성: 선언 2개는 모호하므로 거부",
            dup_res.0.is_none() && dup_res.1.to_utf8().unwrap_or_default().contains("2개"),
        )?;
        let late = file(
            "late.topology.md",
            &format!(
                "{}**topology: single**\n",
                "\n".repeat(topology::HEADER_WINDOW)
            ),
        )?;
        check(
            "음성: 창 밖 선언은 읽지 않는다",
            topology::read_layer_header(&late).0.is_none(),
        )?;
        let loose = file("loose.topology.md", "topology: multi\n")?;
        check(
            "음성: 닫힌 형식만 받는다",
            topology::read_layer_header(&loose).0.is_none(),
        )?;
        let empty = file("empty.topology.md", "")?;
        check(
            "음성: 빈 파일",
            topology::read_layer_header(&empty).0.is_none(),
        )?;
        Ok(())
    })();
    cleanup(&dir);
    outcome?;
    let plain = temp_directory(env, 2);
    std::fs::create_dir(path(&plain)).map_err(|e| e.to_string())?;
    let listed = topology::layer_files(&plain);
    cleanup(&plain);
    match listed {
        Ok(files) if files.is_empty() => Ok(()),
        _ => Err("[topology_parity] self-test FAIL: 비-git 트리에서 열거는 빈 목록".to_string()),
    }
}

// ── main ────────────────────────────────────────────────────────────────────────

/// `main(argv)`: exactly the owner CLI's streams and status for `args` (the arguments after the program name).
pub fn run(args: &[Vec<u8>], env: &Environment) -> CliOutput {
    with_profile(&env.profile, || run_in_profile(args, env))
}

fn run_in_profile(args: &[Vec<u8>], env: &Environment) -> CliOutput {
    let crash_output = |crash: Crash| {
        if matches!(*crash.detail, Detail::SourceUnmatched) {
            // not an exception of the original: the helper's own unmet condition (the callers route before this is reached)
            return CliOutput {
                status: 2,
                stdout: Vec::new(),
                stderr: encode_stderr(
                    &PyStr::new(&format!(
                        "topology_parity: source version compatibility is required ({})\n",
                        crash.message.to_utf8().unwrap_or_default()
                    )),
                    &env.profile,
                ),
            };
        }
        CliOutput {
            status: 1,
            stdout: Vec::new(),
            stderr: encode_stderr(&format_traceback(&crash, env), &env.profile),
        }
    };
    let (self_test_flag, command, repo, expect, value_format) = match parse(args) {
        Parsed::Help(text) => {
            return CliOutput {
                status: EXIT_OK,
                stdout: text.into_bytes(),
                stderr: Vec::new(),
            }
        }
        Parsed::Usage(text) => {
            return CliOutput {
                status: EXIT_USAGE,
                stdout: Vec::new(),
                stderr: text.into_bytes(),
            }
        }
        Parsed::Run {
            self_test,
            command,
            repo,
            expect,
            value_format,
        } => (self_test, command, repo, expect, value_format),
    };
    if self_test_flag {
        return match self_test(env) {
            Ok(()) => CliOutput {
                status: EXIT_OK,
                stdout: Vec::new(),
                stderr: encode_stderr(
                    &PyStr::new("[topology_parity] self-test PASS (6 헤더 케이스 + 열거 1)\n"),
                    &env.profile,
                ),
            },
            Err(message) => CliOutput {
                status: 1,
                stdout: Vec::new(),
                stderr: encode_stderr(&PyStr::new(&format!("{message}\n")), &env.profile),
            },
        };
    }
    if command.as_deref() != Some("evaluate") {
        return CliOutput {
            status: EXIT_USAGE,
            stdout: Vec::new(),
            stderr: MAIN_USAGE.as_bytes().to_vec(),
        };
    }
    let report = match topology::evaluate(&repo, expect.as_deref()) {
        Ok(report) => report,
        Err(crash) => return crash_output(crash),
    };
    let field = |name: &str| match report.peel() {
        PyValue::Dict(d) => d.get(name).cloned().unwrap_or(PyValue::None),
        _ => PyValue::None,
    };
    let passed = matches!(field("verdict").peel(), PyValue::Str(t) if t.equals("PASS"));
    if value_format {
        let topology_value = field("topology");
        if !passed || !topology_value.is_truthy() {
            let mut err = PyStr::default();
            if let PyValue::List(reasons) = field("reasons").peel() {
                for reason in reasons {
                    err.push_str("[topology_parity] ");
                    err.push_py(&reason.display_text());
                    err.push_str("\n");
                }
            }
            return CliOutput {
                status: EXIT_CONTRACT_VIOLATION,
                stdout: Vec::new(),
                stderr: encode_stderr(&err, &env.profile),
            };
        }
        let mut line = topology_value.display_text();
        line.push_str("\n");
        return match encode_stdout(&line, &env.profile) {
            Ok(stdout) => CliOutput {
                status: EXIT_OK,
                stdout,
                stderr: Vec::new(),
            },
            Err(crash) => crash_output(crash),
        };
    }
    let mut body = match report_text(&report) {
        Ok(body) => body,
        Err(crash) => return crash_output(crash),
    };
    body.push_str("\n");
    match encode_stdout(&body, &env.profile) {
        Ok(stdout) => CliOutput {
            status: if passed {
                EXIT_OK
            } else {
                EXIT_CONTRACT_VIOLATION
            },
            stdout,
            stderr: Vec::new(),
        },
        Err(crash) => crash_output(crash),
    }
}

/// The repository an invocation would evaluate: `Some(repo)` when `args` parse to a plain `evaluate` run (not help, not a usage
/// error, not `--self-test`), `None` otherwise. Used to decide the source-version route before anything runs.
pub fn evaluate_target(args: &[Vec<u8>]) -> Option<Vec<u8>> {
    match parse(args) {
        Parsed::Run {
            self_test: false,
            command: Some(_),
            repo,
            ..
        } => Some(repo),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<Vec<u8>> {
        list.iter().map(|a| a.as_bytes().to_vec()).collect()
    }

    /// What the shell callers of `topology_parity.sh evaluate` rely on: `--opt value` and `--opt=value`, a refused option-like
    /// value, exit status 2 for a usage error, a help text for `-h`.
    #[test]
    fn the_evaluate_command_line_reads_both_value_forms_and_refuses_the_rest_with_status_2() {
        assert_eq!(
            evaluate_target(&args(&["evaluate", "--repo", "/r", "--expect", "single"])),
            Some(b"/r".to_vec())
        );
        assert_eq!(
            evaluate_target(&args(&["evaluate", "--repo=/r", "--expect=multi", "--format=value"])),
            Some(b"/r".to_vec())
        );
        assert_eq!(evaluate_target(&args(&["evaluate"])), Some(b".".to_vec()));
        for refused in [
            vec!["evaluate", "--expect", "other"],
            vec!["evaluate", "--format", "xml"],
            vec!["evaluate", "--repo"],
            vec!["evaluate", "--repo", "--expect", "single"],
            vec!["evaluate", "--bogus"],
            vec!["evaluate", "extra"],
            vec!["other"],
        ] {
            assert!(
                matches!(parse(&args(&refused)), Parsed::Usage(_)),
                "{refused:?}"
            );
        }
        assert!(matches!(parse(&args(&["-h"])), Parsed::Help(_)));
        assert!(matches!(parse(&args(&["evaluate", "-h"])), Parsed::Help(_)));
        assert!(matches!(
            parse(&args(&["--self-test"])),
            Parsed::Run { self_test: true, .. }
        ));
    }

    /// `--self-test` is a top-level option: it is read before the subcommand, and after `evaluate` it is a usage error (status 2).
    #[test]
    fn the_self_test_option_is_read_before_the_subcommand_and_refused_after_it() {
        match parse(&args(&["--self-test", "evaluate"])) {
            Parsed::Run {
                self_test, command, ..
            } => {
                assert!(self_test);
                assert_eq!(command.as_deref(), Some("evaluate"));
            }
            _ => panic!("--self-test before evaluate must run"),
        }
        assert!(matches!(
            parse(&args(&["evaluate", "--self-test"])),
            Parsed::Usage(_)
        ));
    }
}
