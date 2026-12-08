//! The play-test trace (`OUTPOST_MISSION_TRACE`): one spew-log line per
//! step of a story mission's chain, for a run on the owner's machine that
//! stops where the port's headless runs do not. The server writes the
//! mission triggers' activations, fires and actions, the comms it sends and
//! the `CommComplete`s it receives; the client writes the comms it
//! dispatches and drops, each line's start, finish and retry, the
//! `CommComplete`s it sends, each window's request to pause or resume the
//! local server's tick with the tick's state after it, and the frames the
//! local server's tick is skipped (no mission timer steps then). Off unless the variable is set to anything
//! but 0; the reference has no such trace.

use std::sync::OnceLock;

use super::{DumpFlags, dump};

/// The trace is on: `OUTPOST_MISSION_TRACE` set to anything but 0, read
/// once.
#[must_use]
pub fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        std::env::var("OUTPOST_MISSION_TRACE").is_ok_and(|v| !v.is_empty() && v != "0")
    })
}

/// One line of the trace, when it is on: `text()` with the trace's prefix,
/// as a notice of the spew log and on the standard error (which a
/// console run's redirect and the headless probes show).
pub fn line(text: impl FnOnce() -> String) {
    if on() {
        let text = format!("mission trace: {}", text());
        eprintln!("{text}");
        dump(DumpFlags::NOTICE, &text);
    }
}
