//! The tick profile's log (port only, P6.5): in a build with the feature
//! `tick-profile`, one JSON line for every client frame with its sections'
//! times, for the owner's frame-time budget (P6.6). It is written to
//! [`FILE`] in the oracle run's directory, or without a run in the user's.
//! No comparison reads it, and nothing here draws from any `rand()`.
//!
//! A line holds, times in milliseconds:
//! - `frame`: the client frame's number, as the run's other files count;
//! - `state`: the client state after the frame by its number
//!   ([`EnvironmentKind`]: 0 space, 1 a base, 2 the menu, 3 the briefing;
//!   -1 none), in the first line and whenever it changed: the frame that
//!   entered it, with the entry's load;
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
//!
//! The line holds no other text. It is written after the frame's `Tick`
//! has ended, into a buffer that goes to the disk every 64 KB and at the
//! end; each start of the game begins the file anew.

use std::io::{self, Write};
use std::path::Path;

use neuron_core::diag::tick_profile::{self, ClientTickSection, TickProfile};
use neuron_core::time::Clock;

use super::json::OracleJson;
use crate::client_state::EnvironmentKind;

/// The log's file.
pub const FILE: &str = "tick_profile.jsonl";

/// What a line says of its frame beside the times.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Frame {
    /// The client frame's number.
    pub frame: u32,
    /// The client state after it.
    pub state: Option<EnvironmentKind>,
    /// The script's name for it.
    pub scene: Option<String>,
    /// The loading screen's frames presented in it.
    pub loading: u32,
    /// It was drawn and presented.
    pub drawn: bool,
}

/// The line of `profile`'s last finished frame, without its end; the state
/// when it is not `last`'s.
#[must_use]
pub fn line<C: Clock>(
    frame: &Frame,
    last: Option<Option<EnvironmentKind>>,
    profile: &TickProfile<C>,
) -> String {
    let mut j = OracleJson::new();
    j.uint("frame", frame.frame).str("rec", "tick-profile");
    if last != Some(frame.state) {
        j.int("state", frame.state.map_or(-1, |kind| kind as i32));
    }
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
pub struct TickLog {
    out: Box<dyn Write>,
    /// The state the last line left.
    state: Option<Option<EnvironmentKind>>,
}

impl std::fmt::Debug for TickLog {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TickLog").finish_non_exhaustive()
    }
}

impl TickLog {
    /// A log in `dir`; none, and no file, without the feature or when the
    /// file cannot be made.
    #[must_use]
    pub fn open(dir: &Path) -> Option<Self> {
        if !tick_profile::ENABLED {
            return None;
        }
        let file = std::fs::File::create(dir.join(FILE)).ok()?;
        Some(Self {
            out: Box::new(io::BufWriter::with_capacity(1 << 16, file)),
            state: None,
        })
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
        let last = self.state.replace(frame.state);
        writeln!(self.out, "{}", line(frame, last, profile))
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
            state: Some(EnvironmentKind::Space),
            drawn: true,
            ..Frame::default()
        };
        let text = line(&plain, Some(Some(EnvironmentKind::Space)), &profile);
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
            state: Some(EnvironmentKind::IntroFocus),
            scene: Some("entry \"a\"".into()),
            loading: 3,
            drawn: false,
        };
        assert!(line(&loading, Some(Some(EnvironmentKind::Space)), &profile).starts_with(
            r#"{"frame":8,"rec":"tick-profile","state":2,"scene":"entry \"a\"","loading":3,"drawn":false,"since":"#
        ));
    }

    /// The game's default build makes no file.
    #[test]
    fn a_log_and_its_file_are_made_only_with_the_feature() {
        let dir = std::env::temp_dir().join(format!("outpost-tick-log-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("the scratch directory");
        let log = TickLog::open(&dir);
        assert_eq!(log.is_some(), tick_profile::ENABLED);
        assert_eq!(dir.join(FILE).exists(), tick_profile::ENABLED);
        if let Some(mut log) = log {
            let profile = TickProfile::new(ManualClock::new(Some(1000)));
            let frame = |frame, state| Frame {
                frame,
                state: Some(state),
                ..Frame::default()
            };
            let (menu, space) = (EnvironmentKind::IntroFocus, EnvironmentKind::Space);
            for f in [frame(1, menu), frame(2, menu), frame(3, space)] {
                log.end_frame(&f, &profile).expect("the line");
            }
            drop(log);
            let text = std::fs::read_to_string(dir.join(FILE)).expect("the file");
            let states: Vec<bool> = text.lines().map(|l| l.contains("\"state\":")).collect();
            assert_eq!(states, [true, false, true], "the first and the change");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
