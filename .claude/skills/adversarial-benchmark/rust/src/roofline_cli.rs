//! Command line of `roofline` (the original argparse interface, [`crate::argv::ROOFLINE`]).
//!
//! Exit codes follow the original: `0` result printed, `2` a `_die` (bad input or contradiction), `1` an uncaught
//! exception. The metadata-mismatch warning is written to stderr as the computation reaches it. Rust-only word:
//! `native-help`.

use crate::argv::{self, roofline_args as arg, Outcome, ROOFLINE};
use crate::campaign_record::CampaignRecord as JsonRecord;
use crate::cli::{on_large_stack, print_failed, raise, write_stderr, Streams};
use crate::roofline::{measure_moe_bytes, run_record, RooflineOptions, Stop};
use crate::terminal;
use crate::wire_text::wire_text;
use num_bigint::BigInt;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

const NATIVE_HELP: &str = "roofline Rust-only commands (the legacy options are unchanged; see -h):\n  roofline self-test               native checks on synthetic header-only fixtures (not a measurement)\n  roofline aggregate-moe --model-dir D --num-experts N --experts-per-token K\n                                   _active_bytes_moe as JSON {result: [active, dense, routed, k, n, lookup], kinds: {...}}\n  roofline yaml-load PATH          the manifest reader as a transport: repr of yaml.safe_load(open(PATH)) or Class: message\n  roofline yaml-depth PATH         the same read without the recursion limit: JSON {max, calls: [[depth, function], ...], result}\n  roofline native-help             this text\n";

/// Runs the program and returns its exit status. `args` excludes the program name.
pub fn run(args: &[OsString], io: &mut Streams<'_>) -> i32 {
    let status = dispatch(args, io);
    io.finish(status)
}

fn dispatch(args: &[OsString], io: &mut Streams<'_>) -> i32 {
    if args.len() == 1 && args[0] == "self-test" {
        let report = crate::roofline_selftest::run_self_test();
        if let Err(failure) = io.print_lines(&wire_text(&report.stdout)) {
            return print_failed(io, &failure, "");
        }
        write_stderr(io, &wire_text(&report.stderr));
        return report.exit_code;
    }
    if args.len() == 2 && args[0] == "yaml-load" {
        return run_yaml_load(Path::new(&args[1]), io);
    }
    if args.len() == 2 && args[0] == "yaml-depth" {
        return run_yaml_depth(Path::new(&args[1]), io);
    }
    if args.first().is_some_and(|word| word == "aggregate-moe") {
        return run_aggregate(&args[1..], io);
    }
    if args.len() == 1 && args[0] == "native-help" {
        return match io.print_lines(&wire_text(NATIVE_HELP)) {
            Ok(()) => 0,
            Err(failure) => print_failed(io, &failure, ""),
        };
    }
    let matches = match argv::parse_with(&ROOFLINE, args) {
        Outcome::Run(matches) => matches,
        Outcome::Help => {
            io.print_help(ROOFLINE.help(terminal::columns()));
            return 0;
        }
        Outcome::Error(message) => {
            let mut text = wire_text(&format!(
                "{}{}: error: ",
                ROOFLINE.usage(terminal::columns()),
                ROOFLINE.prog
            ));
            text.push_str(&message);
            text.push_str("\n");
            write_stderr(io, &text);
            return 2;
        }
    };
    let mut options = RooflineOptions::new(
        matches
            .path(arg::MODEL_PATH)
            .map(crate::wire_text::path_text)
            .expect("required"),
    );
    if let Some(root) = matches.path(arg::NAS_ROOT) {
        options.nas_root = crate::wire_text::path_text(root);
    }
    options.quant_root = matches
        .path(arg::QUANT_ROOT)
        .map(crate::wire_text::path_text);
    options.manifest = matches.path(arg::MANIFEST).map(crate::wire_text::path_text);
    options.tp = matches.int(arg::TP).cloned();
    options.accept_len = matches.float(arg::ACCEPT_LEN);
    options.accept_len_source = matches.value(arg::ACCEPT_LEN_SOURCE).map(str::to_owned);
    options.accept_len_evidence = matches.value(arg::ACCEPT_LEN_EVIDENCE).map(wire_text);
    options.bandwidth_gbps = matches.float(arg::BANDWIDTH_GBPS);
    options.interconnect_gbps = matches.float(arg::INTERCONNECT_GBPS);
    options.act_dtype_bytes = matches
        .int(arg::ACT_DTYPE_BYTES)
        .cloned()
        .unwrap_or_else(|| BigInt::from(2));
    options.comm_latency_us_per_layer =
        matches.float(arg::COMM_LATENCY_US_PER_LAYER).unwrap_or(0.0);
    options.realistic_fraction = matches.float(arg::REALISTIC_FRACTION).unwrap_or(0.35);

    let finished = on_large_stack(move || {
        let (stderr, result) = run_record(&options);
        (stderr, result.map(|result| result.dumps_cli_pretty()))
    });
    let (stderr, rendered) = finished;
    write_stderr(io, &wire_text(&stderr));
    match rendered {
        Err(Stop::Die(message)) => {
            let mut text = wire_text("[roofline] ERROR: ");
            text.push_text(&message);
            text.push_str("\n");
            write_stderr(io, &text);
            2
        }
        Err(Stop::Raise(error)) => raise(io, "", &error),
        Ok(Err(error)) => {
            let text = crate::campaign_record::encode_error_text(error);
            let (class, message) = text.split_once(": ").unwrap_or(("ValueError", &text));
            raise(
                io,
                "",
                &agent_runtime_support::decimal::NumberError::new(
                    if class == "RecursionError" {
                        "RecursionError"
                    } else {
                        "ValueError"
                    },
                    message,
                ),
            )
        }
        Ok(Ok(json)) => match io.print(&json) {
            Ok(()) => 0,
            Err(failure) => print_failed(io, &failure, ""),
        },
    }
}

const AGGREGATE_USAGE: &str =
    "usage: roofline aggregate-moe --model-dir DIR --num-experts N --experts-per-token K\n";

/// `_active_bytes_moe(dir, n, k, kinds)` as a command: the traffic accounting a Python test can call without Python.
fn run_aggregate(args: &[OsString], io: &mut Streams<'_>) -> i32 {
    let mut values: [Option<&OsString>; 3] = [None, None, None];
    let names = ["--model-dir", "--num-experts", "--experts-per-token"];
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
                write_stderr(io, &wire_text(AGGREGATE_USAGE));
                return 2;
            }
        }
    }
    let [Some(dir), Some(experts), Some(per_token)] = values else {
        write_stderr(io, &wire_text(AGGREGATE_USAGE));
        return 2;
    };
    let dir = PathBuf::from(dir);
    let (Some(experts), Some(per_token)) = (experts.to_str(), per_token.to_str()) else {
        write_stderr(io, &wire_text("expert counts must be valid UTF-8\n"));
        return 2;
    };
    let (Ok(experts), Ok(per_token)) = (
        agent_runtime_support::decimal::int_from_code_points(experts.chars().map(u32::from)),
        agent_runtime_support::decimal::int_from_code_points(per_token.chars().map(u32::from)),
    ) else {
        write_stderr(io, &wire_text(AGGREGATE_USAGE));
        return 2;
    };
    let computed = on_large_stack(move || {
        let experts = JsonRecord::from_integer(experts);
        let per_token = JsonRecord::from_integer(per_token);
        measure_moe_bytes(
            &crate::wire_text::path_text(&dir),
            experts.value(),
            per_token.value(),
        )
        .map(|moe| {
            let mut kinds = JsonRecord::object();
            for (kind, bytes) in moe.lookup_by_kind {
                kinds.set_record(kind, JsonRecord::from_integer(bytes));
            }
            let mut out = JsonRecord::object();
            out.set_record(
                "result",
                JsonRecord::array(
                    [
                        moe.active,
                        moe.dense,
                        moe.routed,
                        moe.experts_per_token,
                        moe.experts,
                        moe.lookup,
                    ]
                    .into_iter()
                    .map(JsonRecord::from_integer)
                    .collect(),
                ),
            );
            out.set_record("kinds", kinds);
            out.dumps_cli_pretty()
        })
    });
    match computed {
        Err(Stop::Die(message)) => {
            let mut text = wire_text("[roofline] ERROR: ");
            text.push_text(&message);
            text.push_str("\n");
            write_stderr(io, &text);
            2
        }
        Err(Stop::Raise(error)) => raise(io, "", &error),
        Ok(Err(error)) => raise(
            io,
            "",
            &agent_runtime_support::decimal::NumberError::new(
                "ValueError",
                crate::campaign_record::encode_error_text(error),
            ),
        ),
        Ok(Ok(json)) => match io.print(&json) {
            Ok(()) => 0,
            Err(failure) => print_failed(io, &failure, ""),
        },
    }
}

/// `yaml-load PATH`: what the common YAML reader (`agent_runtime_support::yaml`) returns for the file, as compact JSON, or the
/// failure as `YAMLError: message` (exit 1). A transport for contract tests of the reader; not used by the programs.
fn run_yaml_load(path: &Path, io: &mut Streams<'_>) -> i32 {
    let path = path.to_path_buf();
    let outcome = on_large_stack(move || -> Result<String, String> {
        let bytes = crate::cli::read_path(&path)?;
        match agent_runtime_support::yaml::from_slice(&bytes) {
            Ok(value) => Ok(value.to_string()),
            Err(error) => Err(format!("YAMLError: {error}")),
        }
    });
    match outcome {
        Ok(text) => match io.print(&wire_text(&text)) {
            Ok(()) => 0,
            Err(failure) => print_failed(io, &failure, ""),
        },
        Err(text) => {
            let _ = io.print(&wire_text(&text));
            1
        }
    }
}

/// `yaml-depth PATH`: whether the common YAML reader takes the document within its nesting limit
/// ([`agent_runtime_support::yaml::MAX_DEPTH`]), as one JSON object `{"limit": n, "within_limit": bool, "message": text}`
/// (`message` is empty when the document reads). A transport for contract tests of the limit; not used by the programs.
fn run_yaml_depth(path: &Path, io: &mut Streams<'_>) -> i32 {
    let path = path.to_path_buf();
    let outcome = on_large_stack(move || -> Result<String, String> {
        let bytes = crate::cli::read_path(&path)?;
        let (within_limit, message) = match agent_runtime_support::yaml::from_slice(&bytes) {
            Ok(_) => (true, String::new()),
            Err(error) => (false, error.to_string()),
        };
        Ok(agent_runtime_support::serde_json::json!({
            "limit": agent_runtime_support::yaml::MAX_DEPTH,
            "within_limit": within_limit,
            "message": message,
        })
        .to_string())
    });
    match outcome {
        Ok(text) | Err(text) => match io.print(&wire_text(&text)) {
            Ok(()) => 0,
            Err(failure) => print_failed(io, &failure, ""),
        },
    }
}
