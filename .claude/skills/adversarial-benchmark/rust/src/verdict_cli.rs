//! Command line of `verdict_rule`.
//!
//! The legacy surface is the original argparse interface ([`crate::argv::VERDICT_RULE`]) with its exit codes
//! (`0` verdict printed, `2` input or usage error, `1` uncaught exception). Rust-only positional words, which the
//! original rejected, add:
//!
//! * `evaluate-jsonl` - the API as a differential-test transport. Each stdin line is `{id, operation, ...}` with
//!   `operation` one of `rubric_candidate {raw}`, `build_verdict {measured, roofline, opts}` or `validate_cli
//!   {arguments}` (the self-test facade `_st_opts`: it appends `spec_supported=false` and `e_search="no"` after the
//!   validator's options); each answer line is `{id, kind: "value", value}` or `{id, kind: "exception", type,
//!   message}`.
//! * `spec-row --index PATH --measured PATH --human-value TEXT --level-rel TEXT` - the `SPEC_ROW` computation of
//!   `judge_bench.sh` (declaration, `accept_len`, provenance and evidence, joined by Unit Separator).
//! * `authority-check --state PATH` - the `rubric_authority` check of `broad_search.sh` (the value must be one of the
//!   authorities; printed when it is, exit 2 with the original's message when it is not).
//! * `native-help`.

use crate::argv::{self, verdict_args as arg, Outcome, VERDICT_RULE};
use crate::campaign_record::{CampaignField as JsonField, CampaignRecord as JsonRecord};
use crate::cli::{on_large_stack, print_failed, raise, read_path, write_stderr, Streams};
use crate::repeat_api_cli::ascii_record;
use crate::report_support::ReportValue;
use crate::roofline::{
    json_field, json_record, AcceptanceLength, ACCEPT_LEN_ABSENT, ACCEPT_LEN_DECLARED,
    ACCEPT_LEN_DECLARED_ABSENT, ACCEPT_LEN_MEASURED,
};
use crate::terminal;
use crate::verdict::{
    compute_verdict, rubric_candidate, validate_cli_record, Authority, CliArguments, AUTHORITIES,
    SPEC_DECLARED,
};
use crate::verdict_selftest::run_self_test;
use crate::wire_text::{wire_text, WireText, WireTextExt as _};
use agent_runtime_support::decimal::NumberError;
use agent_runtime_support::json::wire::{self, Record};
use agent_runtime_support::serde_json::Value;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

const NATIVE_HELP: &str = "verdict_rule Rust-only commands (the legacy options are unchanged; see -h):\n  verdict_rule evaluate-jsonl      JSON lines on stdin: {id, operation, ...} (API differential transport)\n  verdict_rule spec-row --index PATH --measured PATH --human-value TEXT --level-rel TEXT\n                                   the SPEC_ROW of judge_bench.sh (Unit Separator joined fields)\n  verdict_rule authority-check --state PATH\n                                   the rubric_authority check of broad_search.sh\n  verdict_rule native-help         this text\n";

/// Runs the program and returns its exit status. `args` excludes the program name.
pub fn run(args: &[OsString], io: &mut Streams<'_>) -> i32 {
    let status = dispatch(args, io);
    io.finish(status)
}

fn dispatch(args: &[OsString], io: &mut Streams<'_>) -> i32 {
    let first = args.first().and_then(|arg| arg.to_str());
    match (first, args.len()) {
        (Some("evaluate-jsonl"), 1) => run_jsonl(io),
        (Some("spec-row"), _) => run_spec_row(&args[1..], io),
        (Some("authority-check"), _) => run_authority_check(&args[1..], io),
        (Some("native-help"), 1) => match io.print_lines(&wire_text(NATIVE_HELP)) {
            Ok(()) => 0,
            Err(failure) => print_failed(io, &failure, ""),
        },
        _ => run_legacy(args, io),
    }
}

fn load_error_text(error: &wire::Error) -> String {
    let text = error.to_string();
    text.strip_prefix("RecursionError: ")
        .unwrap_or(&text)
        .to_string()
}

/// `_load(path, label)`: open + `json.load`, every failure becomes the message printed with exit 2.
fn load(path: &Path) -> Result<JsonRecord, String> {
    let bytes = read_path(path)?;
    JsonRecord::parse_file(&bytes).map_err(|error| load_error_text(&error))
}

fn run_legacy(args: &[OsString], io: &mut Streams<'_>) -> i32 {
    let matches = match argv::parse_with(&VERDICT_RULE, args) {
        Outcome::Run(matches) => matches,
        Outcome::Help => {
            io.print_help(VERDICT_RULE.help(terminal::columns()));
            return 0;
        }
        Outcome::Error(message) => {
            let mut text = wire_text(&format!(
                "{}{}: error: ",
                VERDICT_RULE.usage(terminal::columns()),
                VERDICT_RULE.prog
            ));
            text.push_str(&message);
            text.push_str("\n");
            write_stderr(io, &text);
            return 2;
        }
    };
    if matches.flag(arg::SELF_TEST) {
        let report = run_self_test();
        if !report.stdout.is_empty() {
            if let Err(failure) = io.write_plain(&wire_text(&report.stdout)) {
                return print_failed(io, &failure, "");
            }
        }
        write_stderr(io, &wire_text(&report.stderr));
        return report.exit_code;
    }
    let measured_path = matches
        .path(arg::MEASURED)
        .filter(|path| !path.as_os_str().is_empty());
    let roofline_path = matches
        .path(arg::ROOFLINE)
        .filter(|path| !path.as_os_str().is_empty());
    let (Some(measured_path), Some(roofline_path)) = (measured_path, roofline_path) else {
        write_stderr(
            io,
            &wire_text("[verdict] ERROR --measured 와 --roofline 은 필수다(--self-test 제외)\n"),
        );
        return 2;
    };

    let text = |action: usize, default: &str| {
        Record::from_text(
            matches
                .value(action)
                .map(wire_text)
                .unwrap_or_else(|| wire_text(default)),
        )
    };
    let optional = |action: usize| matches.float(action).map_or(Record::Null, Record::Float);
    let arguments = CliArguments {
        authority: text(arg::AUTHORITY, "weak"),
        reference_tps: optional(arg::REFERENCE_TPS),
        target_tps: optional(arg::TARGET_TPS),
        tolerance: Record::Float(matches.float(arg::TOLERANCE).unwrap_or(0.15)),
        node_vram_gib: matches
            .value(arg::NODE_VRAM_GIB)
            .map_or(Record::Null, Record::string),
        balance_tol: Record::Float(matches.float(arg::BALANCE_TOL).unwrap_or(0.10)),
        spec_declared: text(arg::SPEC_DECLARED, "unknown"),
    };
    let (mut opts, errors) = match validate_cli_record(&arguments) {
        Ok(result) => result,
        Err(error) => return raise(io, "", &error),
    };
    if !errors.is_empty() {
        let mut text = WireText::default();
        for message in &errors {
            text.push_str("[verdict] ERROR ");
            text.push_str(message);
            text.push_str("\n");
        }
        write_stderr(io, &text);
        return 2;
    }
    opts.set(
        "spec_supported",
        Value::Bool(matches.flag(arg::SPEC_SUPPORTED)),
    );
    opts.set_record(
        "e_search",
        matches
            .value(arg::E_SEARCH)
            .map(str::to_owned)
            .map_or_else(|| JsonRecord::Native("no".into()), JsonRecord::from_text),
    );

    let (measured_path, roofline_path) = (measured_path.to_path_buf(), roofline_path.to_path_buf());
    let finished = on_large_stack(
        move || -> Result<Result<WireText, NumberError>, (&'static str, String)> {
            let measured = load(&measured_path).map_err(|message| ("measured", message))?;
            let roofline = load(&roofline_path).map_err(|message| ("roofline", message))?;
            Ok(
                compute_verdict(&measured, &roofline, &opts).and_then(|verdict| {
                    verdict.dumps_cli_pretty().map_err(|error| {
                        let text = crate::campaign_record::encode_error_text(error);
                        let (class, message) =
                            text.split_once(": ").unwrap_or(("ValueError", &text));
                        NumberError::new(
                            if class == "RecursionError" {
                                "RecursionError"
                            } else {
                                "ValueError"
                            },
                            message,
                        )
                    })
                }),
            )
        },
    );
    match finished {
        Err((label, message)) => {
            write_stderr(
                io,
                &wire_text(&format!("[verdict] ERROR {label}: {message}\n")),
            );
            2
        }
        Ok(Err(error)) => raise(io, "", &error),
        Ok(Ok(json)) => match io.print(&json) {
            Ok(()) => 0,
            Err(failure) => print_failed(io, &failure, ""),
        },
    }
}

// ── evaluate-jsonl ──────────────────────────────────────────────────────────────

fn exception_record(id: Record, error: &NumberError) -> Record {
    let mut map = Record::Object(Vec::new());
    map.set("id", id);
    map.set("kind", Record::string("exception"));
    map.set("type", Record::string(error.class));
    map.set("message", Record::string(&error.message));
    map
}

fn value_record(id: Record, value: Record) -> Record {
    let mut map = Record::Object(Vec::new());
    map.set("id", id);
    map.set("kind", Record::string("value"));
    map.set("value", value);
    map
}

/// The facade of the self-test helper `_st_opts` over an arguments object.
fn validate_facade(arguments: &Record) -> Result<Record, NumberError> {
    let Record::Object(given) = arguments else {
        return Err(NumberError::new(
            "AttributeError",
            format!("'{}' object has no attribute 'pop'", arguments.type_name()),
        ));
    };
    let mut cli = CliArguments::default();
    let mut spec_supported = Record::Bool(false);
    let mut e_search = Record::string("no");
    for (key, value) in given.iter() {
        match key.as_str() {
            Some("spec_supported") => spec_supported = value.clone(),
            Some("e_search") => e_search = value.clone(),
            Some("authority") => cli.authority = value.clone(),
            Some("reference_tps") => cli.reference_tps = value.clone(),
            Some("target_tps") => cli.target_tps = value.clone(),
            Some("tolerance") => cli.tolerance = value.clone(),
            Some("node_vram_gib") => cli.node_vram_gib = value.clone(),
            Some("balance_tol") => cli.balance_tol = value.clone(),
            Some("spec_declared") => cli.spec_declared = value.clone(),
            _ => {
                return Err(NumberError::new(
                    "TypeError",
                    format!(
                        "_validate_cli() got an unexpected keyword argument {}",
                        agent_runtime_support::repr_text::exact::repr_code_points(
                            key.code_points(),
                            0
                        )
                    ),
                ))
            }
        }
    }
    let (mut opts, errors) = validate_cli_record(&cli)?;
    opts.set_record("spec_supported", JsonRecord::Open(spec_supported));
    opts.set_record("e_search", JsonRecord::Open(e_search));
    Ok(Record::Array(vec![
        opts.into_open(),
        Record::Array(
            errors
                .into_iter()
                .map(|text| Record::String(text.into()))
                .collect(),
        ),
    ]))
}

fn evaluate_row(row: crate::campaign_record::CampaignField<'_>) -> Record {
    use crate::campaign_record::CampaignField;
    let id = row
        .get("id")
        .map_or(Record::Null, |id| id.to_record().into_open());
    let require = |key| -> Result<CampaignField<'_>, NumberError> {
        if !row.is_object() {
            return Err(NumberError::new(
                "TypeError",
                "operation row is not an object",
            ));
        }
        row.get(key)
            .ok_or_else(|| NumberError::new("KeyError", wire_text(key).repr()))
    };
    let outcome = (|| -> Result<Record, NumberError> {
        let operation = require("operation")?;
        match operation.display_text().as_str() {
            "rubric_candidate" => {
                Ok(rubric_candidate(&require("raw")?.to_record().into_open())?.to_value())
            }
            "build_verdict" => compute_verdict(
                &require("measured")?.to_record(),
                &require("roofline")?.to_record(),
                &require("opts")?.to_record(),
            )
            .map(JsonRecord::into_open),
            "validate_cli" => validate_facade(&require("arguments")?.to_record().into_open()),
            _ => Err(NumberError::new(
                "ValueError",
                format!("unknown operation {}", operation.repr()),
            )),
        }
    })();
    match outcome {
        Ok(value) => value_record(id, value),
        Err(error) => exception_record(id, &error),
    }
}

fn run_jsonl(io: &mut Streams<'_>) -> i32 {
    let mut bytes = Vec::new();
    if let Err(error) = io.stdin.read_to_end(&mut bytes) {
        write_stderr(io, &wire_text(&format!("[verdict] ERROR stdin: {error}\n")));
        return 2;
    }
    let text = match agent_runtime_support::encoding::decode_file_utf8(&bytes) {
        Ok(text) => text,
        Err(error) => {
            write_stderr(io, &wire_text(&format!("[verdict] ERROR stdin: {error}\n")));
            return 2;
        }
    };
    let output = on_large_stack(|| {
        let mut out = String::new();
        for line in text.lines().filter(|line| !line.trim().is_empty()) {
            let record = match JsonRecord::parse(line) {
                Ok(row) => evaluate_row(row.value()),
                Err(error) => exception_record(
                    Record::Null,
                    &NumberError::new("JSONDecodeError", error.to_string()),
                ),
            };
            match ascii_record(&record) {
                Ok(json) => out.push_str(&json),
                Err(error) => out.push_str(
                    &ascii_record(&exception_record(
                        Record::Null,
                        &NumberError::new("ValueError", error.line()),
                    ))
                    .unwrap_or_default(),
                ),
            }
            out.push('\n');
        }
        out
    });
    match io.print_lines(&wire_text(&output)) {
        Ok(()) => 0,
        Err(failure) => print_failed(io, &failure, ""),
    }
}

// ── spec-row ────────────────────────────────────────────────────────────────────

const SPEC_ROW_USAGE: &str = "usage: verdict_rule spec-row --index PATH --measured PATH --human-value TEXT --level-rel TEXT\n";

fn run_spec_row(args: &[OsString], io: &mut Streams<'_>) -> i32 {
    let mut values: [Option<&OsString>; 4] = [None, None, None, None];
    let names = ["--index", "--measured", "--human-value", "--level-rel"];
    let mut at = 0;
    while at < args.len() {
        let slot = args[at]
            .to_str()
            .and_then(|name| names.iter().position(|n| *n == name));
        match (slot, args.get(at + 1)) {
            (Some(slot), Some(value)) if values[slot].is_none() => {
                values[slot] = Some(value);
                at += 2;
            }
            _ => {
                write_stderr(io, &wire_text(SPEC_ROW_USAGE));
                return 2;
            }
        }
    }
    let [Some(index), Some(measured), Some(human), Some(level_rel)] = values else {
        write_stderr(io, &wire_text(SPEC_ROW_USAGE));
        return 2;
    };
    let (Some(human), Some(level_rel)) = (human.to_str(), level_rel.to_str()) else {
        write_stderr(
            io,
            &wire_text("human-value and level-rel must be valid UTF-8\n"),
        );
        return 2;
    };
    match on_large_stack(move || {
        spec_row(
            &crate::wire_text::path_text(Path::new(index)),
            &crate::wire_text::path_text(Path::new(measured)),
            &wire_text(human),
            &wire_text(level_rel),
        )
    }) {
        Ok(line) => match io.print(&line) {
            Ok(()) => 0,
            Err(failure) => print_failed(io, &failure, ""),
        },
        Err(error) => raise(io, "", &error),
    }
}

/// The `SPEC_ROW` of `judge_bench.sh`: `(declared, accept_len value, source, evidence)` joined by `\x1f`.
fn spec_row(
    index: &WireText,
    measured: &WireText,
    human: &WireText,
    level_rel: &WireText,
) -> Result<WireText, NumberError> {
    let document = json_record(index)?;
    let meta = json_field(document.value(), "meta")?;
    let empty = JsonRecord::object();
    let meta = if meta.truthy() { meta } else { empty.value() };
    let declared_raw = json_field(meta, "spec_declared")?;
    let declared = SPEC_DECLARED
        .into_iter()
        .find(|name| declared_raw.text_is(name))
        .unwrap_or("unknown");
    let md = json_record(measured)?;
    let md = md.value();
    let raw = if md.is_object() {
        json_field(md, "accept_len")?
    } else {
        JsonField::Native(&Value::Null)
    };
    let state = AcceptanceLength::read(raw)?;
    let axis_source = if md.is_object() {
        json_field(md, "spec_axis_source")?
    } else {
        JsonField::Native(&Value::Null)
    };
    let join = |parts: &[&WireText]| {
        let mut out = WireText::default();
        for part in parts {
            out.push_text(part);
        }
        out
    };
    let t = wire_text;
    let axis_note = if axis_source.truthy() {
        join(&[
            &t(" · measured.spec_axis_source="),
            &crate::wire_text::wire_text(&axis_source.display_text()),
        ])
    } else {
        WireText::default()
    };
    let float_text = |value| t(&agent_runtime_support::repr_text::exact::float_repr(value));
    let (value_text, source, evidence): (WireText, &str, WireText) = if !human.is_empty() {
        let mut evidence = t("argv(--accept-len)");
        if let AcceptanceLength::Valid(valid) = state {
            evidence = join(&[
                &evidence,
                &t(" · shadowed measured="),
                &float_text(valid),
                &t("("),
                level_rel,
                &t(")"),
            ]);
        }
        (human.clone(), ACCEPT_LEN_DECLARED, evidence)
    } else if let AcceptanceLength::Valid(valid) = state {
        (
            float_text(valid),
            ACCEPT_LEN_MEASURED,
            join(&[level_rel, &axis_note]),
        )
    } else if declared == "off" {
        let evidence = join(&[
            &t("sweep_index.meta.spec_declared=off("),
            &crate::wire_text::wire_text(&json_field(meta, "spec_declared_source")?.display_text()),
            &t(") · "),
            level_rel,
            &t(" accept_len="),
            &t(&raw.repr()),
        ]);
        (t("-"), ACCEPT_LEN_DECLARED_ABSENT, evidence)
    } else {
        let state_name = match state {
            AcceptanceLength::Unset => "unset",
            _ => "invalid",
        };
        let evidence = join(&[
            level_rel,
            &t(" accept_len="),
            &t(&raw.repr()),
            &t("("),
            &t(state_name),
            &t(")"),
            &axis_note,
        ]);
        (t("-"), ACCEPT_LEN_ABSENT, evidence)
    };
    let unit_separator = u32::from('\u{1f}');
    let mut out = WireText::default();
    for (position, field) in [t(declared), value_text, t(source), evidence]
        .iter()
        .enumerate()
    {
        if position > 0 {
            out.push_wire_point(unit_separator);
        }
        for point in field.code_points() {
            out.push_wire_point(if point == unit_separator {
                u32::from(' ')
            } else {
                point
            });
        }
    }
    Ok(out)
}

// ── authority-check ─────────────────────────────────────────────────────────────

/// The snippet of `broad_search.sh`: `(json.load(state) or {}).get("rubric_authority")` must be an authority.
fn run_authority_check(args: &[OsString], io: &mut Streams<'_>) -> i32 {
    let [flag, path] = args else {
        write_stderr(
            io,
            &wire_text("usage: verdict_rule authority-check --state PATH\n"),
        );
        return 2;
    };
    if flag != "--state" {
        write_stderr(
            io,
            &wire_text("usage: verdict_rule authority-check --state PATH\n"),
        );
        return 2;
    }
    let path = PathBuf::from(path);
    let checked = on_large_stack(
        move || -> Result<Result<Authority, WireText>, NumberError> {
            let document = json_record(&crate::wire_text::path_text(&path))?;
            let empty = JsonRecord::object();
            let document = if document.value().truthy() {
                document.value()
            } else {
                empty.value()
            };
            let authority = json_field(document, "rubric_authority")?;
            if let Some(selected) = Authority::read(|name| authority.text_is(name)) {
                return Ok(Ok(selected));
            }
            let mut message = wire_text("[broad_search] ERROR 상태 파일의 rubric_authority=");
            message.push_str(&authority.repr());
            message.push_str(" 가 없거나 값역 ");
            message.push_str(&AUTHORITIES.join("|"));
            message.push_str(" 밖이다 — 권한 없이 판정하지 않는다(기본값을 넣지 않는다)\n");
            Ok(Err(message))
        },
    );
    match checked {
        Err(error) => raise(io, "", &error),
        Ok(Err(message)) => {
            write_stderr(io, &message);
            2
        }
        Ok(Ok(authority)) => match io.print(&wire_text(authority.as_str())) {
            Ok(()) => 0,
            Err(failure) => print_failed(io, &failure, ""),
        },
    }
}
