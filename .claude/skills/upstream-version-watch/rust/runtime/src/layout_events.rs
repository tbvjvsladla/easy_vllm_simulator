//! `upstream_layout_api evaluate-events`: one call whose console is the CALLER's, written synchronously (the R33 write/acknowledgement contract of
//! [`crate::events`], without an import event: this owner imports nothing).

use crate::events::EventHost;
use crate::layout_api::{answer_on, Defaults};
use agent_runtime_support::text::CodePointString as PyStr;
use std::io::{BufRead, Write};

pub use crate::events::read_request;

/// One event run: the request, the call with its synchronous writes, the result event. `Err` is a transport failure (no result was sent).
pub fn run_events(
    request: &PyStr,
    defaults: &Defaults,
    events: &mut dyn Write,
    acks: &mut dyn BufRead,
) -> Result<(), String> {
    let mut host = EventHost::new(&mut *events, &mut *acks);
    let record = answer_on(request, defaults, &mut host);
    host.finish(record)
}
