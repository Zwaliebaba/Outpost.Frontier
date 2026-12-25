//! The dedicated server's load record (port only, P6.2): opt-in, one JSON
//! line a second to a file of its own, for the load runs and their bounds
//! (Gate G6.3). It holds figures alone, no name and no address of a
//! player.
//!
//! A line covers the frames since the one before; times are in
//! milliseconds:
//! - `t`: seconds since the server ran;
//! - `frames`, and `late`: those whose work took longer than the frame
//!   period ([`crate::tick::FRAME_PERIOD`]);
//! - `mean`, `p99`, `worst`: the frames' work; `gap`: the longest time from
//!   one frame's start to the next's;
//! - `steps`, `steps_worst`: the physics steps run, and the most in one
//!   frame. The server skips none: a late frame is caught up with more
//!   steps in the next one;
//! - `clients`, and `held`: those whose link is so saturated that the
//!   observers send them no object updates;
//! - `queued`, `queued_worst`, `frames_worst`: the bytes the game sent and
//!   the network has not taken, of all clients and of the worst one, and
//!   the most frames one waits for;
//! - `waited`: the longest time, in seconds, that a queued frame has
//!   waited; `behind`: the clients one has waited for longer than a second,
//!   each as `[slot, queued bytes, seconds]`;
//! - `saturation`: the worst client's;
//! - `sent`: the bytes the network took;
//! - `ships`, `objects`: in the server's world;
//! - `players`: those with a character, and `vibes`: the vibe ids given out,
//!   one a player and the game's own. They are 4096, and one that is not
//!   given back is lost until the server ends (PT313);
//! - `kinds`: the messages sent to all clients by their header (the channel
//!   and the opcode in hex): how many, and their bytes before the
//!   compression.

use std::collections::BTreeMap;
use std::io::{self, Write};
use std::time::{Duration, Instant};

use crate::net::{LinkLoad, SentKind};
use crate::tick::FRAME_PERIOD;

/// The time a line covers.
pub const LINE_PERIOD: Duration = Duration::from_secs(1);

/// A client that a frame has waited for this long is listed.
const BEHIND: Duration = Duration::from_secs(1);

/// The server's world and links at the end of a line.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Now {
    /// The open connections' loads.
    pub links: Vec<LinkLoad>,
    /// The bytes the network took so far.
    pub sent: u64,
    /// The saturation at which the observers stop.
    pub ceiling: f64,
    /// The ships in the world.
    pub ships: usize,
    /// All its objects.
    pub objects: usize,
    /// The players with a character.
    pub players: usize,
    /// The vibe ids given out.
    pub vibes: u32,
    /// The messages sent since the line before, by their header.
    pub kinds: BTreeMap<u16, SentKind>,
}

/// The record; see the module's documentation.
pub struct LoadRecord {
    out: Box<dyn Write>,
    started: Instant,
    line: Instant,
    /// The frames' work in this line, in milliseconds.
    work: Vec<f64>,
    gap: f64,
    steps: u64,
    steps_worst: u64,
    /// The counts the last frame and the last line ended with.
    steps_seen: u64,
    sent_seen: u64,
}

impl std::fmt::Debug for LoadRecord {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LoadRecord")
            .field("frames", &self.work.len())
            .finish_non_exhaustive()
    }
}

impl LoadRecord {
    /// A record written to `out`, its time starting `now`.
    #[must_use]
    pub fn new(out: Box<dyn Write>, now: Instant) -> Self {
        Self {
            out,
            started: now,
            line: now,
            work: Vec::new(),
            gap: 0.0,
            steps: 0,
            steps_worst: 0,
            steps_seen: 0,
            sent_seen: 0,
        }
    }

    /// The end of a frame at `now`, which worked for `work` and started
    /// `gap` after the one before; `steps` is the world's count of physics
    /// steps. A full line asks `state` for the rest and is written.
    ///
    /// # Errors
    ///
    /// The line cannot be written.
    pub fn end_frame(
        &mut self,
        now: Instant,
        work: Duration,
        gap: Duration,
        steps: u64,
        state: impl FnOnce() -> Now,
    ) -> io::Result<()> {
        self.work.push(work.as_secs_f64() * 1000.0);
        self.gap = self.gap.max(gap.as_secs_f64() * 1000.0);
        let run = steps.saturating_sub(self.steps_seen);
        self.steps_seen = steps;
        self.steps += run;
        self.steps_worst = self.steps_worst.max(run);
        if now - self.line < LINE_PERIOD {
            return Ok(());
        }
        self.line = now;
        let text = self.text(now, &state());
        self.work.clear();
        (self.gap, self.steps, self.steps_worst) = (0.0, 0, 0);
        writeln!(self.out, "{text}")?;
        self.out.flush()
    }

    fn text(&mut self, now: Instant, state: &Now) -> String {
        self.work.sort_by(f64::total_cmp);
        let frames = self.work.len();
        let period = f64::from(FRAME_PERIOD) * 1000.0;
        let late = self.work.iter().filter(|&&ms| ms > period).count();
        #[allow(clippy::cast_precision_loss)]
        let mean = self.work.iter().sum::<f64>() / frames.max(1) as f64;
        let worst = self.work.last().copied().unwrap_or(0.0);
        // The smallest time that 99 % of the frames do not pass.
        let p99 = self.work.get((frames * 99).div_ceil(100).saturating_sub(1));
        let links = &state.links;
        let held = links.iter().filter(|l| l.saturation >= state.ceiling);
        let queued: u64 = links.iter().map(|l| l.queued_bytes).sum();
        let queued_worst = links.iter().map(|l| l.queued_bytes).max().unwrap_or(0);
        let frames_worst = links.iter().map(|l| l.queued_frames).max().unwrap_or(0);
        let waited = links.iter().map(|l| l.waited).max().unwrap_or_default();
        let behind: Vec<String> = links
            .iter()
            .filter(|l| l.waited > BEHIND)
            .map(|l| {
                let seconds = l.waited.as_secs_f64();
                format!("[{},{},{seconds:.1}]", l.slot, l.queued_bytes)
            })
            .collect();
        let saturation = links.iter().map(|l| l.saturation).fold(0.0, f64::max);
        let seen = std::mem::replace(&mut self.sent_seen, state.sent);
        let sent = state.sent.saturating_sub(seen);
        let kinds: Vec<String> = state
            .kinds
            .iter()
            .map(|(id, k)| format!("\"{id:04x}\":[{},{}]", k.messages, k.bytes))
            .collect();
        format!(
            "{{\"rec\":\"load\",\"t\":{:.1},\"frames\":{frames},\"late\":{late},\"mean\":{mean:.3},\"p99\":{:.3},\"worst\":{worst:.3},\"gap\":{:.3},\"steps\":{},\"steps_worst\":{},\"clients\":{},\"held\":{},\"queued\":{queued},\"queued_worst\":{queued_worst},\"frames_worst\":{frames_worst},\"waited\":{:.3},\"behind\":[{}],\"saturation\":{saturation:.3},\"sent\":{sent},\"ships\":{},\"objects\":{},\"players\":{},\"vibes\":{},\"kinds\":{{{}}}}}",
            (now - self.started).as_secs_f64(),
            p99.copied().unwrap_or(0.0),
            self.gap,
            self.steps,
            self.steps_worst,
            links.len(),
            held.count(),
            waited.as_secs_f64(),
            behind.join(","),
            state.ships,
            state.objects,
            state.players,
            state.vibes,
            kinds.join(","),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    #[derive(Clone, Default)]
    struct Shared(Rc<RefCell<Vec<u8>>>);

    impl Write for Shared {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0.borrow_mut().write(bytes)
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_line_a_second_sums_the_frames_and_the_links() {
        let out = Shared::default();
        let start = Instant::now();
        let mut record = LoadRecord::new(Box::new(out.clone()), start);
        let ms = Duration::from_millis;
        let link = |slot, queued_bytes, queued_frames, waited, saturation| LinkLoad {
            slot,
            waited: ms(waited),
            queued_bytes,
            queued_frames,
            saturation,
        };
        let kind = |messages, bytes| SentKind { messages, bytes };
        let state = |sent| Now {
            links: vec![link(1, 10, 1, 40, 0.1), link(2, 4000, 5, 2300, 0.95)],
            sent,
            ceiling: 0.9,
            ships: 3,
            objects: 40,
            players: 2,
            vibes: 9,
            kinds: BTreeMap::from([(0x0105, kind(3, 108)), (0x0212, kind(1, 20))]),
        };
        // Ten frames in a second, one late and caught up with three steps.
        for frame in 1..=10_u64 {
            let late = frame == 4;
            let steps = if frame < 5 { frame } else { frame + 2 };
            record
                .end_frame(
                    start + ms(frame * 100),
                    ms(if late { 120 } else { 10 }),
                    ms(if late { 130 } else { 33 }),
                    steps,
                    || state(1000),
                )
                .expect("written");
        }
        let text = String::from_utf8(out.0.borrow().clone()).expect("text");
        assert_eq!(
            text,
            "{\"rec\":\"load\",\"t\":1.0,\"frames\":10,\"late\":1,\"mean\":21.000,\"p99\":120.000,\"worst\":120.000,\"gap\":130.000,\"steps\":12,\"steps_worst\":3,\"clients\":2,\"held\":1,\"queued\":4010,\"queued_worst\":4000,\"frames_worst\":5,\"waited\":2.300,\"behind\":[[2,4000,2.3]],\"saturation\":0.950,\"sent\":1000,\"ships\":3,\"objects\":40,\"players\":2,\"vibes\":9,\"kinds\":{\"0105\":[3,108],\"0212\":[1,20]}}\n"
        );
        // The next line starts from nothing; the bytes sent are its own.
        record
            .end_frame(start + ms(2000), ms(5), ms(33), 13, || state(1700))
            .expect("written");
        let text = String::from_utf8(out.0.borrow().clone()).expect("text");
        let second = text.lines().nth(1).expect("a second line");
        assert!(
            second.contains("\"frames\":1,\"late\":0,\"mean\":5.000"),
            "{second}"
        );
        assert!(second.contains("\"steps\":1,"), "{second}");
        assert!(second.contains("\"sent\":700,"), "{second}");
    }
}
