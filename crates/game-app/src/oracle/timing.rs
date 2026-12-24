//! The frame's phase timer (port only, a measurement): with
//! `OUTPOST_ORACLE_TIMING` set, the client's loop marks where each frame's
//! time goes (the pacing sleep, the message pump, the client's tick, the
//! engine's draw and present) and prints the totals and means when it
//! ends. A frame whose pump, tick and draw take over [`SLOW_FRAME_MS`]
//! gets a `slow-frame` line (its phases, whether it was rasterized, and
//! the pipeline states and textures the renderer made in it), printed
//! when it happens, the slowest again at the end, and in an oracle run
//! written to the port-only `frames.jsonl`. It draws nothing from any
//! `rand()`, so the oracle's compared files are the same with it on or off.

use std::time::{Duration, Instant};

use neuron_client::render::ff::device::BackendCounters;

/// The variable that turns the timer on (any value but empty).
pub const VARIABLE: &str = "OUTPOST_ORACLE_TIMING";

/// The phases of a client frame, in loop order.
pub const PHASES: [&str; 4] = ["pace", "pump", "tick", "draw"];

/// A frame busier than this (pump, tick and draw; the pacing sleep left
/// out) gets a `slow-frame` line.
pub const SLOW_FRAME_MS: f64 = 50.0;

/// The slowest frames the summary repeats.
const SUMMARY_SLOWEST: usize = 10;

/// The port-only file of an oracle run the slow frames are written to.
pub const FILE: &str = "frames.jsonl";

/// Where a frame's time goes, phase by phase.
#[derive(Debug)]
pub struct PhaseTimer {
    totals: [Duration; PHASES.len()],
    longest: [Duration; PHASES.len()],
    frames: u64,
    since: Instant,
    /// The open frame's time per phase.
    current: [Duration; PHASES.len()],
    /// The totals, the longest and the frames before the open frame.
    before: ([Duration; PHASES.len()], [Duration; PHASES.len()], u64),
    /// The renderer's counters at the end of the last frame.
    counted: BackendCounters,
    /// The slow frames' lines with their busy time, in frame order.
    slow: Vec<(Duration, String)>,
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
            current: [Duration::ZERO; PHASES.len()],
            before: Default::default(),
            counted: BackendCounters::default(),
            slow: Vec::new(),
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

    /// The turn just marked ran no frame (single player behind another
    /// window): it and its time are not counted.
    pub fn drop_turn(&mut self) {
        (self.totals, self.longest, self.frames) = self.before;
        self.current = [Duration::ZERO; PHASES.len()];
        self.since = Instant::now();
    }

    fn add(&mut self, phase: usize, spent: Duration) {
        if phase == 0 {
            self.before = (self.totals, self.longest, self.frames);
            self.frames += 1;
            self.current = [Duration::ZERO; PHASES.len()];
        }
        if let Some(total) = self.totals.get_mut(phase) {
            *total += spent;
            self.longest[phase] = self.longest[phase].max(spent);
            self.current[phase] += spent;
        }
    }

    /// The end of client frame `frame` (drawn and presented, or not drawn:
    /// `rasterized` false), with the renderer's counters now: the frame's
    /// `slow-frame` line when its pump, tick and draw took over
    /// [`SLOW_FRAME_MS`], kept for the summary and [`Self::slow_lines`].
    /// `loading_frames` is the loading screen's frames presented inside it
    /// (`LoadingScreen::Update`'s, during a load).
    pub fn end_frame(
        &mut self,
        frame: u32,
        counters: BackendCounters,
        rasterized: bool,
        loading_frames: u32,
    ) -> Option<String> {
        let made = BackendCounters {
            pipelines: counters.pipelines.saturating_sub(self.counted.pipelines),
            textures: counters.textures.saturating_sub(self.counted.textures),
            texture_bytes: counters
                .texture_bytes
                .saturating_sub(self.counted.texture_bytes),
            gpu_waits: counters.gpu_waits.saturating_sub(self.counted.gpu_waits),
            ..BackendCounters::default()
        };
        self.counted = counters;
        let busy: Duration = self.current[1..].iter().sum();
        let ms = |d: Duration| d.as_secs_f64() * 1000.0;
        if ms(busy) <= SLOW_FRAME_MS {
            return None;
        }
        let line = format!(
            "{{\"frame\":{frame},\"rec\":\"slow-frame\",\"ms\":{:.1},\"pump\":{:.1},\"tick\":{:.1},\"draw\":{:.1},\"rasterized\":{rasterized},\"pipelines\":{},\"textures\":{},\"texture_kb\":{},\"gpu_waits\":{},\"loading_frames\":{loading_frames}}}",
            ms(busy),
            ms(self.current[1]),
            ms(self.current[2]),
            ms(self.current[3]),
            made.pipelines,
            made.textures,
            made.texture_bytes / 1024,
            made.gpu_waits,
        );
        self.slow.push((busy, line.clone()));
        Some(line)
    }

    /// The slow frames' lines, in frame order (`frames.jsonl`).
    #[must_use]
    pub fn slow_lines(&self) -> Vec<String> {
        self.slow.iter().map(|(_, line)| line.clone()).collect()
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
        let mut slowest: Vec<&(Duration, String)> = self.slow.iter().collect();
        slowest.sort_by_key(|s| std::cmp::Reverse(s.0));
        lines.push(format!(
            "timing: {} frames over {SLOW_FRAME_MS} ms; the slowest:",
            self.slow.len()
        ));
        for (_, line) in slowest.into_iter().take(SUMMARY_SLOWEST) {
            lines.push(format!("timing: {line}"));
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
        assert_eq!(lines[5], "timing: 0 frames over 50 ms; the slowest:");
    }

    /// PT233: a turn without a frame leaves the sums as they were.
    #[test]
    fn a_turn_without_a_frame_is_not_counted() {
        let mut t = PhaseTimer::new();
        t.add(0, Duration::from_millis(30));
        t.add(2, Duration::from_millis(70));
        let before = t.summary();
        for _ in 0..3 {
            t.add(0, Duration::from_millis(20));
            t.add(1, Duration::from_millis(1));
            t.drop_turn();
        }
        assert_eq!(t.summary(), before);
        t.add(0, Duration::from_millis(100));
        assert!(t.summary()[0].starts_with("timing: 2 frames, 0.2 s"));
    }

    #[test]
    fn a_busy_frame_gets_a_line_with_what_the_renderer_made() {
        let mut t = PhaseTimer::new();
        let counters = |pipelines, textures| BackendCounters {
            pipelines,
            textures,
            texture_bytes: textures * 4096,
            gpu_waits: 1,
            ..BackendCounters::default()
        };
        // A quick frame: no line, the counters taken.
        t.add(0, Duration::from_millis(500));
        t.add(2, Duration::from_millis(10));
        assert_eq!(t.end_frame(1, counters(3, 2), true, 0), None);
        // The pacing sleep does not count; the rest does.
        t.add(0, Duration::from_millis(30));
        t.add(1, Duration::from_millis(1));
        t.add(2, Duration::from_millis(20));
        t.add(3, Duration::from_millis(40));
        let line = t
            .end_frame(2, counters(10, 5), true, 4)
            .expect("a slow frame");
        assert_eq!(
            line,
            "{\"frame\":2,\"rec\":\"slow-frame\",\"ms\":61.0,\"pump\":1.0,\"tick\":20.0,\"draw\":40.0,\"rasterized\":true,\"pipelines\":7,\"textures\":3,\"texture_kb\":12,\"gpu_waits\":0,\"loading_frames\":4}"
        );
        assert_eq!(t.slow_lines(), std::slice::from_ref(&line));
        let lines = t.summary();
        assert_eq!(lines[5], "timing: 1 frames over 50 ms; the slowest:");
        assert_eq!(lines[6], format!("timing: {line}"));
    }
}
