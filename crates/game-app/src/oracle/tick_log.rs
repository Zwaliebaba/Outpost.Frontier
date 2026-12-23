//! The tick profile's log (port only, P6.5): in a build with the feature
//! `tick-profile`, one JSON line for every client frame with its sections'
//! times, for the owner's frame-time budget (P6.6). It is written to
//! [`FILE`] in the oracle run's directory, or without a run in the user's.
//! No comparison reads it, and nothing here draws from any `rand()`.
//!
//! A line holds, times in milliseconds:
//! - `frame`: the client frame's number, as the run's other files count;
//! - `scene`: the name of the script's dump, shot or `log` line that ran in
//!   the frame, if one did (a dump's own work is then in `Tick`, outside
//!   `Ui`, `Server` and `Game`);
//! - `loading`: the loading screen's frames presented inside the frame, if
//!   any;
//! - `drawn`: false for a frame without a draw;
//! - `since`: from the start of the frame before to this one's, with the
//!   message pump and the frame timer's wait between the two;
//! - every section by its name, `Tick` (the whole frame) first. They nest
//!   as [`ClientTickSection`] says; one the frame never entered is 0.

use std::io::{self, Write};

use neuron_core::diag::tick_profile::{ClientTickSection, TickProfile};
use neuron_core::time::Clock;

use super::json::OracleJson;

/// The log's file.
pub const FILE: &str = "tick_profile.jsonl";

/// What a line says of its frame beside the times.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Frame {
    /// The client frame's number.
    pub frame: u32,
    /// The script's name for it.
    pub scene: Option<String>,
    /// The loading screen's frames presented in it.
    pub loading: u32,
    /// It was drawn and presented.
    pub drawn: bool,
}

/// The line of `profile`'s last finished frame, without its end.
#[must_use]
pub fn line<C: Clock>(frame: &Frame, profile: &TickProfile<C>) -> String {
    let mut j = OracleJson::new();
    j.uint("frame", frame.frame).str("rec", "tick-profile");
    if let Some(scene) = &frame.scene {
        j.str("scene", scene);
    }
    if frame.loading > 0 {
        j.uint("loading", frame.loading);
    }
    if !frame.drawn {
        j.bool("drawn", false);
    }
    j.millis("since", profile.interval_ms());
    for section in ClientTickSection::ALL {
        j.millis(section.name(), profile.completed_ms(section));
    }
    j.finish()
}

/// Writes the lines, buffered; what is left goes out at the end.
pub struct TickLog(Box<dyn Write>);

impl std::fmt::Debug for TickLog {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TickLog").finish_non_exhaustive()
    }
}

impl TickLog {
    /// A log in `dir`.
    ///
    /// # Errors
    ///
    /// The file cannot be made.
    pub fn create(dir: &std::path::Path) -> io::Result<Self> {
        let file = std::fs::File::create(dir.join(FILE))?;
        Ok(Self(Box::new(io::BufWriter::with_capacity(1 << 16, file))))
    }

    /// The line of `profile`'s last finished frame.
    ///
    /// # Errors
    ///
    /// The file cannot be written.
    pub fn end_frame<C: Clock>(
        &mut self,
        frame: &Frame,
        profile: &TickProfile<C>,
    ) -> io::Result<()> {
        writeln!(self.0, "{}", line(frame, profile))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use neuron_core::time::ManualClock;

    #[test]
    fn a_line_names_its_scene_and_every_section() {
        let profile = TickProfile::new(ManualClock::new(Some(1000)));
        profile.set_frequency(10_000);
        profile.add_ticks(ClientTickSection::Ui, 25);
        profile.finish(170);
        let plain = Frame {
            frame: 7,
            drawn: true,
            ..Frame::default()
        };
        let text = line(&plain, &profile);
        assert!(
            text.starts_with(
                r#"{"frame":7,"rec":"tick-profile","since":0.000,"Tick":17.000,"Ui":2.500,"Server":0.000,"#
            ),
            "{text}"
        );
        assert!(text.ends_with(r#""Present":0.000}"#), "{text}");
        for section in ClientTickSection::ALL {
            assert!(text.contains(&format!("\"{}\":", section.name())));
        }
        let loading = Frame {
            frame: 8,
            scene: Some("entry \"a\"".into()),
            loading: 3,
            drawn: false,
        };
        assert!(line(&loading, &profile).starts_with(
            r#"{"frame":8,"rec":"tick-profile","scene":"entry \"a\"","loading":3,"drawn":false,"since":"#
        ));
    }
}
