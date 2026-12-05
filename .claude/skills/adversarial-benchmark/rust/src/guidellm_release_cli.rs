//! Command line of `resolve_guidellm`: the original's argparse interface (`--version`, `--repo`, `--record`,
//! `--record-path`, `--json`, `--self-test`, abbreviations included) with byte-for-byte usage, help and error text
//! (logical program name `resolve_guidellm.py`). The Rust-only surface is the separate `resolve_guidellm_api`.
//!
//! Exit status: 0 resolved, 2 argument or response error, 3 the latest release could not be reached (declare the
//! version instead; there is no fallback to a remembered version). A declared `--version` is not validated and needs no
//! network; an empty one means "none declared". Any other exception ends the program with a traceback marker and
//! `Class: message` on standard error and status 1.

use crate::argv::{self, resolve_guidellm_args as arg, Outcome, RESOLVE_GUIDELLM};
use crate::cli::{write_stderr, Streams, TRACEBACK_HEADER};
use crate::dataset_prep::Console;
use crate::dataset_prep_cli::StreamsConsole;
use crate::error::ErrorKind;
use crate::guidellm::Failure;
use crate::guidellm_release::{
    default_record_path, fetch_latest, is_os_error, is_value_error, merge_record, resolution,
    version_from_tag, ReleaseTransport, RC_ARGS, RC_OK, RC_UNRESOLVED, REPO_DEFAULT,
};
use crate::guidellm_release_http::HttpsTransport;
use crate::guidellm_release_selftest::self_test;
use crate::json_stream::render_indented;
use crate::report_support::ReportValue;
use crate::terminal;
use crate::wire_text::{wire_text, WireText};
use agent_runtime_support::json::wire::Record;
use std::ffi::OsString;

/// Runs the program with the production HTTPS transport and returns its exit status. `args` excludes the program name.
pub fn run(args: &[OsString], io: &mut Streams<'_>) -> i32 {
    let mut console = StreamsConsole { io };
    let status = match main_with(args, &mut console, &HttpsTransport::from_process()) {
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
        Failure::Builtin(ErrorKind::InvalidUrl, _) => "http.client.InvalidURL",
        Failure::Builtin(ErrorKind::IncompleteRead, _) => "http.client.IncompleteRead",
        Failure::Builtin(ErrorKind::UrlError, _) => "urllib.error.URLError",
        Failure::Builtin(ErrorKind::HttpError, _) => "urllib.error.HTTPError",
        _ => failure.class(),
    };
    let mut text = wire_text(class);
    if !failure.message().is_empty() {
        text.push_str(": ");
        text.push_text(&crate::wire_text::wire_text(&failure.message()));
    }
    text
}

/// `main(argv)` with the given transport for the release lookup: the exit status, or the exception that ends the
/// program (`SystemExit` included).
pub fn main_with(
    args: &[OsString],
    console: &mut dyn Console,
    transport: &dyn ReleaseTransport,
) -> Result<i32, Failure> {
    let matches = match argv::parse_with(&RESOLVE_GUIDELLM, args) {
        Outcome::Run(matches) => matches,
        Outcome::Help => {
            console.help(RESOLVE_GUIDELLM.help(terminal::columns()));
            return Err(Failure::Exit(0));
        }
        Outcome::Error(message) => {
            let mut text = wire_text(RESOLVE_GUIDELLM.usage(terminal::columns()));
            text.push_str(RESOLVE_GUIDELLM.prog);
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
    let repo = matches
        .value(arg::REPO)
        .map_or_else(|| Record::string(REPO_DEFAULT), Record::string);

    let declared = matches
        .value(arg::VERSION)
        .filter(|version| !version.is_empty());
    let mut res = match declared {
        Some(version) => resolution(
            &Record::string(version),
            &Record::string("declared(--version)"),
            &repo,
            &Record::Null,
        ),
        None => match latest_resolution(&repo, transport) {
            Ok(res) => res,
            Err(failure) if is_os_error(&failure) => {
                let mut message = wire_text(&format!(
                    "[resolve_guidellm] UNRESOLVED 최신 릴리즈를 조회하지 못했다({}: ",
                    failure.class(),
                ));
                message.push_text(&crate::wire_text::wire_text(&failure.message()));
                message.push_str(").\n  → 조용히 옛 버전으로 떨어지지 않는다. 쓸 버전을 선언하라: --version <x.y.z>\n");
                console.error(&message);
                return Ok(RC_UNRESOLVED);
            }
            Err(failure) if is_value_error(&failure) => {
                let mut message = wire_text("[resolve_guidellm] ERROR ");
                message.push_text(&crate::wire_text::wire_text(&failure.message()));
                message.push_str("\n");
                console.error(&message);
                return Ok(RC_ARGS);
            }
            Err(failure) => return Err(failure),
        },
    };

    if matches.flag(arg::RECORD) {
        let record_path = matches
            .path(arg::RECORD_PATH)
            .map(crate::wire_text::path_text)
            .unwrap_or_else(default_record_path);
        let recorded = merge_record(&Record::from_text(record_path), &res, &Record::Null)?;
        res.set("record_path", recorded);
    }
    if matches.flag(arg::JSON) {
        let document = render_indented(&res, 2)?;
        console.print(&document)?;
    } else {
        let mut summary = WireText::default();
        for (prefix, field) in [
            ("guidellm ", "version"),
            (" (", "version_source"),
            (")\n  image: ", "image_ref"),
            ("\n  ", "pull_command"),
        ] {
            summary.push_str(prefix);
            summary.push_text(&crate::wire_text::wire_text(
                &res.get_or_null(field)?.display(),
            ));
        }
        console.print(&summary)?;
    }
    Ok(RC_OK)
}

/// The resolution of the latest release: what the upstream says is the latest tag, its publication time as the upstream
/// gave it, and where that was read. Whatever goes wrong is reported, never replaced by a remembered version.
pub fn latest_resolution(
    repo: &Record,
    transport: &dyn ReleaseTransport,
) -> Result<Record, Failure> {
    let release = fetch_latest(repo, transport)?;
    let tag = release.get_or_null("tag_name")?;
    let version = version_from_tag(tag)?;
    let mut source = wire_text("measured(GitHub Releases latest · ");
    source.push_text(&crate::wire_text::wire_text(&repo.display()));
    source.push_str(")");
    let published = release.get_or_null("published_at")?;
    Ok(resolution(
        &Record::from_text(version),
        &Record::from_text(source),
        repo,
        published,
    ))
}
