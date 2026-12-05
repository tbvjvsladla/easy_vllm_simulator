//! The three commands of `dataset_prep.py` (`prepare`, `slice`, `synthetic-sidecar`) on an argparse-like namespace of
//! dynamically typed values. Every statement of the original is kept in its order, because the order decides which
//! exception is raised, which files already changed and what was already printed.
use crate::error::ErrorKind;

use crate::campaign_record::{CampaignField as JsonField, CampaignRecord as JsonRecord};
use crate::dataset_prep::{
    child_path, column_mapper, count_equals, dataset_argument, die, dir_digest, ends_with_newline,
    load_spec, path_name, path_text, prepared_count, pretty_document, read_json,
    select_prepared_rows, text_lines, Console, RowSelection, PREP_META, PREP_NAME,
};
use crate::dataset_random::PythonRandom;
use crate::guidellm::Failure;
use crate::native_guidellm::Runner;
use crate::pyfs;
use crate::repeat_text::cat;
use crate::report_support::ReportValue;
use crate::wire_text::{os_text, wire_text, WireText, WireTextExt as _};
use agent_runtime_support::decimal::float_from_int;
use agent_runtime_support::json::wire::Record;
use num_bigint::BigInt;
use num_traits::{Signed, ToPrimitive, Zero};
use ring::digest::{digest, SHA256};
use std::ffi::OsString;
use std::os::unix::process::ExitStatusExt;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// The `argparse.Namespace` a command receives: attributes by name, each any JSON-like value.
pub struct Namespace<'a>(pub &'a Record);

impl<'a> Namespace<'a> {
    /// `a.<name>`.
    fn attr(&self, name: &str) -> Result<&'a Record, Failure> {
        self.0.get(name).ok_or_else(|| {
            Failure::builtin(
                ErrorKind::AttributeError,
                &format!("'Namespace' object has no attribute '{name}'"),
            )
        })
    }

    /// `int(a.<name>)`.
    fn int(&self, name: &str) -> Result<BigInt, Failure> {
        Ok(JsonField::Open(self.attr(name)?).coerce_integer()?)
    }

    /// `Path(a.<name>)` as text.
    fn path(&self, name: &str) -> Result<WireText, Failure> {
        path_text(JsonField::Open(self.attr(name)?))
    }
}

fn int_value(number: &BigInt) -> Record {
    Record::Integer(number.to_string())
}

/// `str.join` of the lines of a selection.
fn join_lines(lines: &[&WireText]) -> WireText {
    let mut text = WireText::default();
    for line in lines {
        text.push_text(line);
    }
    text
}

// ── synthetic-sidecar ───────────────────────────────────────────────────────────

/// `cmd_synthetic_sidecar(a)`: the provenance of a synthetic input (nothing was preprocessed).
pub fn cmd_synthetic_sidecar(
    a: &Namespace<'_>,
    _console: &mut dyn Console,
) -> Result<i32, Failure> {
    let mut side = JsonRecord::object();
    side.set("dataset_kind", "synthetic".into());
    side.set_record("input_len", JsonRecord::from_integer(a.int("input_len")?));
    side.set_record("output_len", JsonRecord::from_integer(a.int("output_len")?));
    side.set(
        "duplicate_sampling",
        agent_runtime_support::serde_json::Value::Null,
    );
    side.set(
        "provenance",
        "declared(GuideLLM synthetic_text · 원본 없음)".into(),
    );
    let sidecar = a.path("sidecar")?;
    let document = pretty_document(&side)?;
    pyfs::write_text(&sidecar, &document)?;
    Ok(0)
}

// ── slice ───────────────────────────────────────────────────────────────────────

fn fixed(text: &str) -> WireText {
    wire_text(text)
}

/// `cmd_slice(a)`: this run's rows from the prepared dataset, and the sidecar that records them.
pub fn cmd_slice(a: &Namespace<'_>, console: &mut dyn Console) -> Result<i32, Failure> {
    let spec = load_spec(JsonField::Open(a.attr("spec")?), console)?;
    let cache = a.path("cache")?;
    let meta = read_json(&child_path(&cache, &fixed(PREP_META)))?;
    // Only the target length's rows are used, and that length is the distribution's mode: a tokenizer that counts a
    // special token makes the strategy's rows one longer than requested.
    let prepared = text_lines(&child_path(&cache, &fixed(PREP_NAME)))?;
    let mut counts = Vec::new();
    let mut lines = Vec::new();
    for mut line in prepared.lines {
        if line.is_blank() {
            continue;
        }
        let count = prepared_count(&line)?;
        if !ends_with_newline(&line) {
            line.push_str("\n");
        }
        counts.push(count);
        lines.push(line);
    }
    if let Some(failure) = prepared.failure {
        return Err(failure);
    }
    let selected = select_prepared_rows(counts.iter(), &int_value(&a.int("input_len")?))?;
    let (count, run_index) = (a.int("count")?, a.int("run_index")?);
    if !count.is_positive() || run_index.is_negative() {
        return Err(die(
            console,
            2,
            &fixed("--count 는 양수 · --run-index 는 0 이상이다"),
        ));
    }
    if selected.indices.is_empty() {
        let message = cat!(
            "input_len=",
            a.attr("input_len")?.display(),
            " 목표 길이 행이 없다"
        );
        return Err(die(console, 3, &message));
    }
    let pool_len = selected.indices.len();
    let available = BigInt::from(pool_len);
    let start = &run_index * &count;
    // The sweep offset: a salt (the sweep's start time) moves the first row, so re-measuring a configuration does not
    // hit the prefix cache with the same prompts. The same salt gives the same rows; runs of one sweep still do not
    // overlap. No salt means offset 0.
    let salt = a.attr("sweep_salt")?;
    let base = if salt.is_truthy() {
        let Some(text) = salt.as_text() else {
            return Err(Failure::builtin(
                ErrorKind::AttributeError,
                &format!("'{}' object has no attribute 'encode'", salt.type_name()),
            ));
        };
        let encoded =
            pyfs::strict_utf8(&crate::wire_text::wire_text(&text)).map_err(|failure| {
                Failure::builtin(ErrorKind::UnicodeEncodeError, &failure.to_string())
            })?;
        let hash = digest(&SHA256, &encoded);
        let first: [u8; 8] = hash.as_ref()[..8]
            .try_into()
            .expect("a digest has 32 bytes");
        BigInt::from(u64::from_be_bytes(first)) % &available
    } else {
        BigInt::zero()
    };
    let (chosen, duplicate, how): (Vec<&WireText>, bool, WireText) = if &start + &count <= available
    {
        let rows_used = count.to_usize().expect("a count within the pool fits");
        let first = (&base + &start)
            .to_usize()
            .expect("an offset within the pool fits");
        let chosen = (0..rows_used)
            .map(|offset| &lines[selected.indices[(first + offset) % pool_len]])
            .collect();
        let last = &start + &count - 1;
        let how = if base.is_zero() {
            wire_text(&format!(
                "contiguous(rows {start}..{last} · 다른 런과 겹치지 않음)"
            ))
        } else {
            cat!(
                format!(
                    "contiguous(offset {base} + rows {start}..{last} mod {available} · 스윕 salt "
                ),
                salt.display(),
                " · 다른 런과 겹치지 않음)",
            )
        };
        (chosen, false, how)
    } else {
        let seed = spec.value().required("seed")?.display_text();
        let label = cat!(seed, format!(":{run_index}"));
        let mut generator = PythonRandom::from_text(&label).map_err(|failure| {
            Failure::builtin(ErrorKind::UnicodeEncodeError, &failure.to_string())
        })?;
        let rows_used = count
            .to_usize()
            .ok_or_else(|| Failure::builtin(ErrorKind::MemoryError, ""))?;
        let pool_len = u64::try_from(pool_len).expect("a pool length fits 64 bits");
        let mut chosen: Vec<&WireText> = Vec::with_capacity(rows_used.min(1 << 20));
        for _ in 0..rows_used {
            let at = usize::try_from(generator.randbelow(pool_len)).expect("an index fits");
            chosen.push(&lines[selected.indices[at]]);
        }
        let needed = &start + &count;
        let how = cat!(
            "random_with_replacement(seed=",
            seed,
            format!(":{run_index} · 행 {available} < 필요 {needed})"),
        );
        (chosen, true, how)
    };
    let run = SliceRun {
        spec: spec.value(),
        meta: meta.value(),
        selected: &selected,
        run_index: &run_index,
        count: &count,
        base: &base,
    };
    finish_slice(a, console, &run, &chosen, duplicate, how)
}

/// What `cmd_slice` knows when it starts writing.
struct SliceRun<'a> {
    spec: JsonField<'a>,
    meta: JsonField<'a>,
    selected: &'a RowSelection<Record>,
    run_index: &'a BigInt,
    count: &'a BigInt,
    base: &'a BigInt,
}

/// The tail of `cmd_slice`: write the rows, then the sidecar, then report.
fn finish_slice(
    a: &Namespace<'_>,
    console: &mut dyn Console,
    run: &SliceRun<'_>,
    chosen: &[&WireText],
    duplicate: bool,
    how: WireText,
) -> Result<i32, Failure> {
    let SliceRun {
        spec,
        meta,
        selected,
        run_index,
        count,
        base,
    } = *run;
    let out = a.path("out")?;
    pyfs::write_text(&out, &join_lines(chosen))?;
    let mut side = JsonRecord::object();
    for key in crate::bench_preset::DATASET_KNOBS {
        side.set_record(key, spec.get_or_null(key)?.to_record());
    }
    // The dictionary display of the original, evaluated in its order (a failure leaves `side` unused, as there).
    side.set_record("input_len", JsonRecord::from_integer(a.int("input_len")?));
    side.set_record("output_len", JsonRecord::from_integer(a.int("output_len")?));
    side.set_record("run_index", JsonRecord::from_integer(run_index.clone()));
    side.set_record("rows_used", JsonRecord::from_integer(count.clone()));
    side.set("rows_available", selected.indices.len().into());
    side.set_record("rows_prepared", meta.get_or_null("rows")?.to_record());
    side.set_record("selection", JsonRecord::from_text(how.clone()));
    side.set_record(
        "prompt_tokens_count_target",
        JsonField::Open(&selected.target).to_record(),
    );
    let salt = a.attr("sweep_salt")?;
    let salt = if salt.is_truthy() {
        salt
    } else {
        &Record::Null
    };
    side.set_record("sweep_salt", JsonField::Open(salt).to_record());
    side.set_record("sweep_offset", JsonRecord::from_integer(base.clone()));
    side.set("duplicate_sampling", duplicate.into());
    side.set_record(
        "tokenizer",
        JsonField::Open(a.attr("tokenizer_label")?).to_record(),
    );
    side.set_record(
        "tokenizer_digest",
        meta.required("key")?
            .required("tokenizer_digest")?
            .to_record(),
    );
    side.set(
        "provenance",
        "measured(run_bench 가 이 런에 넘긴 행 · dataset_prep slice)".into(),
    );
    let sidecar = a.path("sidecar")?;
    let document = pretty_document(&side)?;
    pyfs::write_text(&sidecar, &document)?;
    let line = cat!(format!("[dataset_prep] 런 {run_index}: {count} 행 · "), how);
    console.print(&line)?;
    Ok(0)
}

// ── prepare ─────────────────────────────────────────────────────────────────────

/// How the preprocessing container ended.
enum Finished {
    Exit(i64),
    TimedOut,
}

/// `os.fsencode(argument)` for one element of a command line.
pub(crate) fn exec_argument(value: JsonField<'_>) -> Result<OsString, Failure> {
    let text = value.text_points().ok_or_else(|| {
        Failure::builtin(
            ErrorKind::TypeError,
            &format!(
                "expected str, bytes or os.PathLike object, not {}",
                value.type_name()
            ),
        )
    })?;
    pyfs::os_string(&text).map_err(pyfs::FsFailure::into_failure)
}

pub(crate) fn spawn_failure(error: &std::io::Error, program: &OsString) -> Failure {
    let name = os_text(std::os::unix::ffi::OsStrExt::as_bytes(program.as_os_str()));
    Failure::builtin(
        pyfs::os_error_kind(error),
        &crate::cli::os_error_text(error, &name),
    )
}

/// `subprocess.run(command, timeout=int(a.timeout_s)).returncode`: the child shares this process's input and
/// output; after the timeout it is killed and reaped. The wait polls the way `Popen._wait` does.
fn run_command(command: &[Record], a: &Namespace<'_>) -> Result<Finished, Failure> {
    let timeout = a.int("timeout_s")?;
    let arguments: Vec<OsString> = command
        .iter()
        .map(|argument| exec_argument(JsonField::Open(argument)))
        .collect::<Result<_, _>>()?;
    let seconds = float_from_int(&timeout)?;
    let mut child = Command::new(&arguments[0])
        .args(&arguments[1..])
        .spawn()
        .map_err(|error| spawn_failure(&error, &arguments[0]))?;
    let deadline = if seconds <= 0.0 {
        Some(Instant::now())
    } else {
        Duration::try_from_secs_f64(seconds)
            .ok()
            .and_then(|span| Instant::now().checked_add(span))
    };
    let mut delay = 0.0005_f64;
    loop {
        if let Ok(Some(status)) = child.try_wait() {
            let code = status
                .code()
                .map(i64::from)
                .or_else(|| status.signal().map(|signal| -i64::from(signal)))
                .unwrap_or(-1);
            return Ok(Finished::Exit(code));
        }
        let remaining =
            deadline.map(|end| end.saturating_duration_since(Instant::now()).as_secs_f64());
        if remaining.is_some_and(|left| left <= 0.0) {
            let _ = child.kill();
            let _ = child.wait();
            return Ok(Finished::TimedOut);
        }
        delay = (delay * 2.0).min(0.05);
        if let Some(left) = remaining {
            delay = delay.min(left);
        }
        std::thread::sleep(Duration::from_secs_f64(delay));
    }
}

/// `subprocess.run(["docker", "rm", "-f", name], capture_output=True)`: the container is removed whatever happened;
/// the return code is not looked at.
fn remove_container(name: &str) -> Result<(), Failure> {
    let program = OsString::from("docker");
    Command::new(&program)
        .args(["rm", "-f", name])
        .stdin(Stdio::inherit())
        .output()
        .map(|_| ())
        .map_err(|error| spawn_failure(&error, &program))
}

fn preprocess_command() -> [Record; 2] {
    ["preprocess", "dataset"].map(Record::string)
}

fn docker_prepare_command(
    name: &str,
    budget: &Record,
    raw: &WireText,
    tok: &WireText,
    cache: &WireText,
    tool: &Record,
) -> Vec<Record> {
    let (uid, gid) = (
        rustix::process::getuid().as_raw(),
        rustix::process::getgid().as_raw(),
    );
    let memory = || Record::from_text(cat!(budget.display(), "m"));
    let mut command: Vec<Record> = Vec::new();
    for item in ["docker", "run", "--rm", "--name"] {
        command.push(Record::string(item));
    }
    command.push(Record::string(name));
    for item in ["--network", "none", "--user"] {
        command.push(Record::string(item));
    }
    command.push(Record::string(&format!("{uid}:{gid}")));
    command.push(Record::string("--memory"));
    command.push(memory());
    command.push(Record::string("--memory-swap"));
    command.push(memory());
    for item in [
        "-e",
        "HOME=/tmp",
        "-e",
        "XDG_CACHE_HOME=/tmp/.cache",
        "-e",
        "HF_HUB_OFFLINE=1",
        "-e",
        "TRANSFORMERS_OFFLINE=1",
        "-v",
    ] {
        command.push(Record::string(item));
    }
    command.push(Record::from_text(cat!(pyfs::parent(raw), ":/data:ro")));
    command.push(Record::string("-v"));
    command.push(Record::from_text(cat!(tok, ":/tok:ro")));
    command.push(Record::string("-v"));
    command.push(Record::from_text(cat!(cache, ":/out")));
    command.push(Record::string("--entrypoint"));
    command.push(Record::string("guidellm"));
    command.push(tool.clone());
    command.extend(preprocess_command());
    command
}

#[cfg(test)]
mod prepare_tests {
    use super::*;

    #[test]
    fn docker_prepare_argv_starts_with_container_and_guidellm_entrypoint() {
        let command = docker_prepare_command(
            "guidellm-preprocess-test",
            &Record::Integer("256".into()),
            &wire_text("/fixture/raw.jsonl"),
            &wire_text("/fixture/tokenizer"),
            &wire_text("/fixture/cache"),
            &Record::string("guidellm:fixture"),
        );
        let argv: Vec<_> = command
            .iter()
            .map(|item| exec_argument(JsonField::Open(item)).unwrap())
            .collect();
        assert_eq!(
            &argv[..5],
            [
                "docker",
                "run",
                "--rm",
                "--name",
                "guidellm-preprocess-test"
            ]
        );
        assert_eq!(
            &argv[argv.len() - 5..],
            [
                "--entrypoint",
                "guidellm",
                "guidellm:fixture",
                "preprocess",
                "dataset"
            ]
        );
    }
}

/// `cmd_prepare(a)`: runs `guidellm preprocess dataset` in an offline container unless the cache already holds the
/// result for exactly this source, tokenizer, lengths, strategy, seed, columns and image.
pub fn cmd_prepare(a: &Namespace<'_>, console: &mut dyn Console) -> Result<i32, Failure> {
    prepare(a, console, None)
}

pub(crate) fn cmd_prepare_native(
    a: &Namespace<'_>,
    console: &mut dyn Console,
) -> Result<i32, Failure> {
    let runner = Runner::from_env()?;
    prepare(a, console, Some(&runner))
}

fn prepare(
    a: &Namespace<'_>,
    console: &mut dyn Console,
    runner: Option<&Runner>,
) -> Result<i32, Failure> {
    let spec = load_spec(JsonField::Open(a.attr("spec")?), console)?;
    let spec = spec.value();
    let kind = spec.required("dataset_kind")?;
    if kind.text_is("synthetic") {
        return Err(die(
            console,
            2,
            &fixed("synthetic 은 전처리가 없다(호출부 결함)"),
        ));
    }
    let raw = path_text(spec.required("dataset_path")?)?;
    let tok = a.path("tokstage")?;
    let cache = a.path("cache")?;
    if !pyfs::is_file(&raw)? {
        return Err(die(console, 2, &cat!("원본이 없다: ", raw)));
    }
    if !pyfs::is_dir(&tok)? {
        let message = cat!("토크나이저 스테이징 폴더가 없다: ", tok);
        return Err(die(console, 2, &message));
    }
    // The key holds every input of the result. The tokenizer folder is hashed file by file in full each time.
    let mut key = JsonRecord::object();
    key.set_record("source_sha256", spec.required("source_sha256")?.to_record());
    key.set_record("dataset_kind", kind.to_record());
    for field in ["column_map", "preprocess_strategy", "seed"] {
        key.set_record(field, spec.required(field)?.to_record());
    }
    key.set_record("input_len", JsonRecord::from_integer(a.int("input_len")?));
    key.set_record("output_len", JsonRecord::from_integer(a.int("output_len")?));
    key.set(
        "tokenizer_digest",
        dir_digest(JsonField::Open(&Record::from_text(tok.clone())))?.into(),
    );
    let (tool_key, tool_field) = if runner.is_some() {
        ("guidellm_version", "version")
    } else {
        ("image", "image")
    };
    let tool = a.attr(tool_field)?;
    key.set_record(tool_key, JsonField::Open(tool).to_record());
    if let Some(runner) = runner {
        use std::os::unix::ffi::OsStrExt;

        let client = os_text(runner.client().as_os_str().as_bytes());
        key.set_record("guidellm_executable", JsonRecord::from_text(client));
    }
    let meta_path = child_path(&cache, &fixed(PREP_META));
    let out_path = child_path(&cache, &fixed(PREP_NAME));
    if pyfs::is_file(&meta_path)? && pyfs::is_file(&out_path)? {
        match read_json(&meta_path) {
            Ok(meta) => {
                if meta
                    .value()
                    .get_or_null("key")?
                    .same_decoded_json(key.value())
                {
                    let line = cat!("[dataset_prep] 캐시 재사용 — ", out_path);
                    console.print(&line)?;
                    return Ok(0);
                }
            }
            // `except ValueError: pass` - an unreadable file is an `OSError` and is not caught.
            Err(Failure::Builtin(
                ErrorKind::ValueError
                | ErrorKind::UnicodeDecodeError
                | ErrorKind::UnicodeEncodeError
                | ErrorKind::JsonDecodeError,
                _,
            )) => {}
            Err(failure) => return Err(failure),
        }
    }
    pyfs::mkdir_parents_exist_ok(&cache)?;
    for path in [&meta_path, &out_path]
        .into_iter()
        .filter(|_| runner.is_none())
    {
        // `unlink(missing_ok=True)`
        if let Err(failure) = pyfs::unlink(path) {
            if !matches!(failure, Failure::Builtin(ErrorKind::FileNotFoundError, _)) {
                return Err(failure);
            }
        }
    }
    let name = format!("guidellm-preprocess-{}", std::process::id());
    let budget = a.attr("budget_mib")?;
    let mut command;
    let (data_path, prepared_path, prepared_file, tokenizer) = if let Some(runner) = runner {
        use std::os::unix::ffi::OsStrExt;

        let absolute = |path: &WireText| -> Result<WireText, Failure> {
            let path = pyfs::os_string(path).map_err(pyfs::FsFailure::into_failure)?;
            let path = std::path::absolute(&path).map_err(|error| spawn_failure(&error, &path))?;
            Ok(os_text(path.as_os_str().as_bytes()))
        };
        command = preprocess_command().to_vec();
        let staged = runner.work_dir().join(PREP_NAME);
        let staged = os_text(staged.as_os_str().as_bytes());
        let mut tokenizer = JsonRecord::object();
        tokenizer.set("kind", "huggingface_auto".into());
        tokenizer.set_record("model", JsonRecord::from_text(absolute(&tok)?));
        (
            absolute(&raw)?,
            staged.clone(),
            staged,
            crate::dataset_prep::tight_dumps(tokenizer)?,
        )
    } else {
        command = docker_prepare_command(&name, budget, &raw, &tok, &cache, tool);
        (
            cat!("/data/", path_name(&raw)),
            wire_text(&format!("/out/{PREP_NAME}")),
            out_path.clone(),
            wire_text("kind=huggingface_auto,model=/tok"),
        )
    };
    let data_path = JsonRecord::from_text(data_path);
    command.push(Record::from_text(dataset_argument(
        kind,
        data_path.value(),
    )?));
    command.push(Record::from_text(prepared_path));
    command.push(Record::string("--tokenizer"));
    command.push(Record::from_text(tokenizer));
    command.push(Record::string("--strategy"));
    let strategy = spec.required("preprocess_strategy")?.display_text();
    let (input_len, output_len) = (a.int("input_len")?, a.int("output_len")?);
    command.push(Record::from_text(cat!(
        "kind=",
        strategy,
        format!(",prompt_tokens={input_len},output_tokens={output_len}"),
    )));
    command.push(Record::string("--data-column-mapper"));
    command.push(Record::from_text(column_mapper(spec, false)?));
    command.push(Record::string("--seed"));
    let seed = spec.required("seed")?.coerce_integer()?;
    command.push(Record::string(&format!("kind=static,value={seed}")));
    let banner = cat!(
        "[dataset_prep] 전처리(오프라인 · ",
        tool.display(),
        " · budget ",
        budget.display(),
        "MiB) → ",
        out_path,
    );
    console.print(&banner)?;
    // try / except TimeoutExpired / finally, in the original's order: the container is removed after a timeout and
    // again in the `finally`, and a failure of the last removal replaces whatever was pending.
    let code = if let Some(runner) = runner {
        let timeout = a.int("timeout_s")?.to_string();
        let args: Vec<OsString> = command
            .iter()
            .map(|argument| exec_argument(JsonField::Open(argument)))
            .collect::<Result<_, _>>()?;
        let status = runner
            .command("none", Some(&timeout), runner.client())
            .args(args)
            .status()
            .map_err(|error| spawn_failure(&error, &runner.client().as_os_str().to_owned()))?;
        status.code().map(i64::from).unwrap_or(-1)
    } else {
        let mut pending: Result<i64, Failure> = match run_command(&command, a) {
            Ok(Finished::Exit(code)) => Ok(code),
            Ok(Finished::TimedOut) => match remove_container(&name) {
                Ok(()) => {
                    let message = cat!(
                        "전처리가 ",
                        a.attr("timeout_s")?.display(),
                        "s 안에 끝나지 않았다 — 측정을 시작하지 않는다",
                    );
                    Err(die(console, 3, &message))
                }
                Err(failure) => Err(failure),
            },
            Err(failure) => Err(failure),
        };
        if let Err(failure) = remove_container(&name) {
            pending = Err(failure);
        }
        pending?
    };
    if code != 0 || !pyfs::is_file(&prepared_file)? {
        let message = wire_text(&format!(
            "guidellm preprocess 실패(rc={code}) — 합성 입력으로 대체하지 않는다",
        ));
        return Err(die(console, 3, &message));
    }
    let produced = text_lines(&prepared_file)?;
    let (mut rows, mut exact) = (0_u64, 0_u64);
    for line in &produced.lines {
        if line.is_blank() {
            continue;
        }
        rows += 1;
        let count = prepared_count(line)?;
        if count_equals(&count, &a.int("input_len")?) {
            exact += 1;
        }
    }
    if let Some(failure) = produced.failure {
        return Err(failure);
    }
    if rows == 0 {
        return Err(die(
            console,
            3,
            &cat!("전처리 결과가 비었다: ", prepared_file),
        ));
    }
    let mut meta = JsonRecord::object();
    meta.set_record("key", key);
    meta.set("rows", rows.into());
    meta.set("rows_exact_input_len", exact.into());
    meta.set(
        "provenance",
        if runner.is_some() {
            "measured(guidellm preprocess dataset · isolated native venv)"
        } else {
            "measured(guidellm preprocess dataset · 오프라인 컨테이너)"
        }
        .into(),
    );
    let document = pretty_document(&meta)?;
    if runner.is_some() {
        // Publish the validated prepared file before its cache key. The launcher holds the cache lock
        // through slice selection, so another run cannot replace either file during that handoff.
        let to_os = |path| pyfs::os_string(path).map_err(pyfs::FsFailure::into_failure);
        let out = to_os(&out_path)?;
        // Invalidate the old key before replacing the rows, even if the copy is interrupted.
        for path in [&meta_path, &out_path] {
            if let Err(error) = pyfs::unlink(path) {
                if !matches!(error, Failure::Builtin(ErrorKind::FileNotFoundError, _)) {
                    return Err(error);
                }
            }
        }
        let input = to_os(&prepared_file)?;
        let mut source =
            std::fs::File::open(&input).map_err(|error| spawn_failure(&error, &input))?;
        let mut destination =
            std::fs::File::create_new(&out).map_err(|error| spawn_failure(&error, &out))?;
        std::io::copy(&mut source, &mut destination)
            .map_err(|error| spawn_failure(&error, &out))?;
    }
    pyfs::write_text(&meta_path, &document)?;
    console.print(&wire_text(&format!(
        "[dataset_prep] 전처리 완료 — 행 {rows} (input_len 정확 {exact})"
    )))?;
    Ok(0)
}
