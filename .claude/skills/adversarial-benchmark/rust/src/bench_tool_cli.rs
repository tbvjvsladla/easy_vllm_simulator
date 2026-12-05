//! Command line of `resolve_bench_tool`: the original's argparse interface (`--tool`, `--tool-version`, `--pin`,
//! `--platform`, `--json`, `--self-test`) with byte-for-byte usage, help and error text (logical program name
//! `resolve_bench_tool.py`). The Rust-only surface is the separate `resolve_bench_tool_api`.
//!
//! Exit status: 0 resolved (the image is on this node), 2 argument or pin-record error, 3 image absent (never
//! pulled). A digest the record does not know is a provenance note on standard error, never a refusal. Standard
//! output is the interpreter's (block-buffered into a pipe); an uncaught exception ends with a traceback marker and
//! `Class: message` on standard error and status 1.

use crate::argv::{self, bench_tool_args as arg, Outcome, BENCH_TOOL};
use crate::bench_tool_pin::{
    default_pin_path, is_pin_error, load_installed_pin, resolve_installed_pin, DEFAULT_TOOL,
    DIGEST_SOURCE, RC_ABSENT, RC_ARGS,
};
use crate::bench_tool_selftest::self_test;
use crate::campaign_record::CampaignRecord;
use crate::cli::{write_stderr, Streams, TRACEBACK_HEADER};
use crate::dataset_prep::Console;
use crate::dataset_prep_cli::StreamsConsole;
use crate::error::ErrorKind;
use crate::guidellm::Failure;
use crate::repeat_text::cat;
use crate::terminal;
use crate::wire_text::{wire_text, WireText};
use std::ffi::OsString;

/// Runs the program and returns its exit status. `args` excludes the program name.
pub fn run(args: &[OsString], io: &mut Streams<'_>) -> i32 {
    let mut console = StreamsConsole { io };
    let status = match main_with(args, &mut console) {
        Ok(status) => status,
        Err(Failure::Exit(status)) => status & 0xff,
        Err(Failure::ExitReason(_)) => 1,
        Err(failure) => {
            let mut text = TRACEBACK_HEADER.to_owned();
            text.push_str(&traceback_line(&failure).to_string());
            text.push_str("\n");
            write_stderr(console.io, &text);
            1
        }
    };
    io.finish(status)
}

/// `Class: message` as the interpreter prints the last traceback line (library classes carry their module).
fn traceback_line(failure: &Failure) -> WireText {
    let class = match failure {
        Failure::Builtin(ErrorKind::JsonDecodeError, _) => "json.decoder.JSONDecodeError",
        Failure::Builtin(ErrorKind::TimeoutExpired, _) => "subprocess.TimeoutExpired",
        _ => failure.class(),
    };
    let mut text = wire_text(class);
    if !failure.message().is_empty() {
        text.push_str(": ");
        text.push_text(&crate::wire_text::wire_text(&failure.message()));
    }
    text
}

/// `main(argv)`: the exit status, or the exception that ends the program (`SystemExit` included).
pub fn main_with(args: &[OsString], console: &mut dyn Console) -> Result<i32, Failure> {
    let matches = match argv::parse_with(&BENCH_TOOL, args) {
        Outcome::Run(matches) => matches,
        Outcome::Help => {
            console.help(BENCH_TOOL.help(terminal::columns()));
            return Err(Failure::Exit(0));
        }
        Outcome::Error(message) => {
            let mut text = wire_text(BENCH_TOOL.usage(terminal::columns()));
            text.push_str(BENCH_TOOL.prog);
            text.push_str(": error: ");
            text.push_str(&message);
            text.push_str("\n");
            console.error(&text);
            return Err(Failure::Exit(2));
        }
    };
    if matches.flag(arg::SELF_TEST) {
        return self_test(console);
    }
    let tool = wire_text(matches.value(arg::TOOL).unwrap_or(DEFAULT_TOOL));
    let version = matches.value(arg::TOOL_VERSION).map(wire_text);
    let pin = matches
        .path(arg::PIN)
        .map(crate::wire_text::path_text)
        .unwrap_or_else(default_pin_path);

    let pin = match load_installed_pin(&pin, &tool, version.as_ref()) {
        Ok(pin) => pin,
        Err(failure) if is_pin_error(&failure) => {
            let mut text = wire_text("[resolve_bench_tool] ERROR ");
            text.push_text(&crate::wire_text::wire_text(&failure.message()));
            text.push_str("\n");
            console.error(&text);
            return Ok(RC_ARGS);
        }
        Err(failure) => return Err(failure),
    };
    let classification = resolve_installed_pin(&pin)?;
    let observed = classification.observed_digest.as_ref();
    let recorded = pin.index_digest.as_ref();
    if matches.flag(arg::JSON) {
        let mut result = CampaignRecord::object();
        let text = |value: Option<&WireText>| {
            value
                .cloned()
                .map_or(CampaignRecord::NULL, CampaignRecord::from_text)
        };
        result.set_record("tool", text(Some(&tool)));
        result.set_record("version", CampaignRecord::from_text(pin.version));
        result.set_record("version_source", pin.version_source);
        result.set_record("image_ref", text(Some(&pin.image_ref)));
        result.set_record("recorded_digest", text(recorded));
        result.set_record("observed_digest", text(observed));
        result.set("digest_source", DIGEST_SOURCE.into());
        result.set("matches_record", classification.matches_record.into());
        result.set_record(
            "platform_note",
            matches
                .value(arg::PLATFORM)
                .map_or(CampaignRecord::NULL, |value| {
                    CampaignRecord::from_text(value.to_owned())
                }),
        );
        result.set("status", classification.resolution.status().into());
        let document = crate::json_stream::render_indented(&result.into_open(), 2)?;
        console.print(&document)?;
    }

    let code = classification.resolution.code();
    if code == RC_ABSENT {
        let message = cat!(
                "[resolve_bench_tool] ABSENT ",
                &pin.image_ref,
                " 가 이 노드에 없다. 자동 pull 하지 않는다(airgap-safe 불변식). 사전 스테이징:\n  docker pull ",
                &pin.image_ref,
                "\n",
            );
        console.error(&message);
    } else if classification.matches_record == Some(false) {
        let none = wire_text("None");
        let message = cat!(
                "[resolve_bench_tool] NOTE ",
                &pin.image_ref,
                " 의 로컬 digest(",
                observed.unwrap_or(&none),
                ")가 기록(",
                recorded.unwrap_or(&none),
                // plan_26111708 B L8: the remedy names the live `resolve_guidellm.sh` launcher (resolve_guidellm.py is retired).
                ")과 다르다. 막지 않는다 — 실제로 돈 digest 를 결과·리포트에 적는다(측정 provenance). 기록을 갱신하려면 resolve_guidellm.sh --record 를 쓴다.\n",
            );
        console.error(&message);
    }
    Ok(code)
}
