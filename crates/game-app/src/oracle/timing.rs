//! The frame's phase timer (port only, a measurement): with
//! `OUTPOST_ORACLE_TIMING` set, the client's loop marks where each frame's
//! time goes (the pacing sleep, the message pump, the client's tick, the
//! engine's draw and present) and prints the totals and means when it
//! ends. It writes no record and draws nothing from any `rand()`, so the
//! oracle's files are the same with it on or off.

use std::time::{Duration, Instant};

/// The variable that turns the timer on (any value but empty).
pub const VARIABLE: &str = "OUTPOST_ORACLE_TIMING";

/// The phases of a client frame, in loop order.
pub const PHASES: [&str; 4] = ["pace", "pump", "tick", "draw"];

/// Where a frame's time goes, phase by phase.
#[derive(Debug)]
pub struct PhaseTimer {
    totals: [Duration; PHASES.len()],
    longest: [Duration; PHASES.len()],
    frames: u64,
    since: Instant,
}

impl PhaseTimer {
    /// A timer starting now.
    #[must_use]
    pub fn new() -> Self {
        Self {
            totals: [Duration::ZERO; PHASES.len()],
            longest: [Duration::ZERO; PHASES.len()],
            frames: 0,
            since: Instant::now(),
        }
    }

    /// A timer when [`VARIABLE`] is set, else none.
    #[must_use]
    pub fn from_env() -> Option<Self> {
        std::env::var_os(VARIABLE)
            .filter(|v| !v.is_empty())
            .map(|_| Self::new())
    }

    /// The time since the last mark goes to `phase`
    /// (an index into [`PHASES`]); the first phase starts a frame.
    pub fn mark(&mut self, phase: usize) {
        let now = Instant::now();
        self.add(phase, now - self.since);
        self.since = now;
    }

    fn add(&mut self, phase: usize, spent: Duration) {
        if phase == 0 {
            self.frames += 1;
        }
        if let Some(total) = self.totals.get_mut(phase) {
            *total += spent;
            self.longest[phase] = self.longest[phase].max(spent);
        }
    }

    /// The summary lines: the frame count and the whole time, then per
    /// phase its total, its share, its mean and its longest frame.
    #[must_use]
    pub fn summary(&self) -> Vec<String> {
        let whole: Duration = self.totals.iter().sum();
        let ms = |d: Duration| d.as_secs_f64() * 1000.0;
        let frames = self.frames.max(1);
        #[allow(clippy::cast_precision_loss)]
        let per_frame = |d: Duration| ms(d) / frames as f64;
        let mut lines = vec![format!(
            "timing: {} frames, {:.1} s, {:.1} ms per frame",
            self.frames,
            whole.as_secs_f64(),
            per_frame(whole)
        )];
        for (i, name) in PHASES.iter().enumerate() {
            let share = if whole.is_zero() {
                0.0
            } else {
                self.totals[i].as_secs_f64() / whole.as_secs_f64() * 100.0
            };
            lines.push(format!(
                "timing: {name:<5} {:9.1} s {share:5.1}% {:8.2} ms/frame, longest {:.1} ms",
                self.totals[i].as_secs_f64(),
                per_frame(self.totals[i]),
                ms(self.longest[i])
            ));
        }
        lines
    }
}

impl Default for PhaseTimer {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_phases_add_up_and_the_first_counts_frames() {
        let mut t = PhaseTimer::new();
        for _ in 0..2 {
            t.add(0, Duration::from_millis(30));
            t.add(2, Duration::from_millis(10));
            t.add(3, Duration::from_millis(60));
        }
        t.add(9, Duration::from_millis(5));
        let lines = t.summary();
        assert_eq!(lines[0], "timing: 2 frames, 0.2 s, 100.0 ms per frame");
        assert!(lines[4].starts_with("timing: draw "), "{}", lines[4]);
        assert!(lines[4].contains(" 60.0%"), "{}", lines[4]);
        assert!(lines[4].contains("60.00 ms/frame"), "{}", lines[4]);
        assert!(lines[2].contains("  0.0%"), "{}", lines[2]);
    }
}
