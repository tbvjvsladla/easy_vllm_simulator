//! One bounded HTTP(S) GET for the upstream readers (GitHub releases, a tag's requirement files, the NGC registry tag list): the shared transport
//! with its 20-second socket timeout, the caller's headers, the body as bytes. Every failure becomes one line of text; the callers fail closed on it.
//! The body is data: callers parse it as JSON or requirement lines and never act on its text otherwise.

use crate::fetch_https::FetchEnvironment;
use crate::http_direct::request::RequestHeaders;
use crate::http_direct::UreqDialer;
use crate::wheel_fetch::{open_url_text, FetchError};
use agent_runtime_support::json::wire::Text;

/// The `User-Agent` of every upstream read.
pub const USER_AGENT: (&str, &str) = ("User-Agent", "upstream-version-watch");

/// A fetcher: URL and extra headers to the body, or the failure text.
pub type Fetch<'a> = &'a dyn Fn(&str, &[(&str, &str)]) -> Result<Vec<u8>, String>;

/// GET `url` over this process's environment (proxies, trust store) with the bounded dialer.
pub fn get(url: &str, headers: &[(&str, &str)]) -> Result<Vec<u8>, String> {
    let mut all: Vec<(&str, &str)> = vec![USER_AGENT];
    all.extend_from_slice(headers);
    let headers =
        RequestHeaders::new(&all).map_err(|error| format!("{url}: request headers: {error}"))?;
    let text: Text<'static> = url.to_owned().into();
    open_url_text(
        &text,
        &headers,
        &FetchEnvironment::from_process(),
        &UreqDialer::new(),
    )
    .map_err(|error| match error {
        FetchError::Raised { error, .. } => format!("{url}: {}: {}", error.class(), error.message),
        FetchError::OutOfScope(refusal) => {
            format!(
                "{url}: outside the transport's scope ({}): {}",
                refusal.boundary, refusal.detail
            )
        }
        FetchError::Transport(failure) => {
            format!("{url}: {} failed: {}", failure.phase, failure.detail)
        }
    })
}
