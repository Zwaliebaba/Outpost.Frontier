//! A panic in the logs. The port has no crash handler
//! (`OutpostServer/CrashReport.cpp`, D910); without this the reason of a
//! crash goes to the standard error output only, which is lost with the
//! window, and which a window program does not have.

use super::{DumpFlags, dump};

/// From now on a panic's place, its message and the backtrace are reported
/// as error lines through [`dump`], before the hook that was there runs.
/// Each is a line of its own, as the logs cut a line after 1 KB. Call it
/// once, when the log is installed.
pub fn log_panics() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let payload = info.payload();
        let message = payload
            .downcast_ref::<&str>()
            .copied()
            .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
            .unwrap_or("(no message)");
        let place = info
            .location()
            .map_or_else(String::new, |l| format!("{}({}) : ", l.file(), l.line()));
        let trace = std::backtrace::Backtrace::force_capture();
        for line in format!("{place}*** PANIC: {message}\n{trace}").lines() {
            dump(DumpFlags::ERROR, &format!("{line}\n"));
        }
        previous(info);
    }));
}
