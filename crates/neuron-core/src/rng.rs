//! The C runtime's `rand` (work package P1.1, decision T11).
//!
//! The reference calls `srand` and `rand` from the C runtime, whose state is
//! per thread. Here the generator is a value its users own and pass on.
//! Generators that stand for one thread's state, as the single-player
//! client and its in-process server do, share it through a link
//! ([`CrtRand::share`], [`CrtRand::link`]).

use std::cell::RefCell;
use std::panic::Location;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

/// One draw the oracle's `rand.jsonl` lists: the frame the log was at,
/// the value, whether the generator shares a state, and the call site.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Draw {
    pub frame: u32,
    pub value: i32,
    pub linked: bool,
    pub at: &'static Location<'static>,
}

/// The thread's draw log: off (`None`) unless the oracle asks for it.
struct DrawLog {
    frame: u32,
    draws: Vec<Draw>,
}

thread_local! {
    static DRAW_LOG: RefCell<Option<DrawLog>> = const { RefCell::new(None) };
}

/// Starts (or stops, dropping what it held) this thread's draw log.
pub fn log_draws(on: bool) {
    DRAW_LOG.with(|l| {
        *l.borrow_mut() = on.then(|| DrawLog {
            frame: 0,
            draws: Vec::new(),
        });
    });
}

/// The frame the next draws are logged with.
pub fn set_draw_frame(frame: u32) {
    DRAW_LOG.with(|l| {
        if let Some(log) = l.borrow_mut().as_mut() {
            log.frame = frame;
        }
    });
}

/// The draws logged so far, taken; empty when the log is off.
#[must_use]
pub fn take_draws() -> Vec<Draw> {
    DRAW_LOG.with(|l| {
        l.borrow_mut()
            .as_mut()
            .map(|log| std::mem::take(&mut log.draws))
            .unwrap_or_default()
    })
}

/// The largest value [`CrtRand::rand`] returns (`RAND_MAX`).
pub const RAND_MAX: i32 = 0x7FFF;

/// A CRT state that several generators draw from (one thread's state).
#[derive(Clone, Debug)]
pub struct SharedCrtState(Arc<AtomicU32>);

impl Default for SharedCrtState {
    /// The state of a thread that never called `srand`.
    fn default() -> Self {
        Self(Arc::new(AtomicU32::new(1)))
    }
}

/// The C runtime's linear congruential generator: its own state, or a
/// state it shares with other generators once linked.
#[derive(Clone, Debug)]
pub struct CrtRand {
    state: u32,
    shared: Option<SharedCrtState>,
}

impl Default for CrtRand {
    /// The state of a thread that never called `srand`.
    fn default() -> Self {
        Self {
            state: 1,
            shared: None,
        }
    }
}

impl PartialEq for CrtRand {
    /// Two generators are equal when their states are.
    fn eq(&self, other: &Self) -> bool {
        self.current() == other.current()
    }
}

impl Eq for CrtRand {}

impl CrtRand {
    /// `srand(seed)` on a new generator.
    #[must_use]
    pub fn with_seed(seed: u32) -> Self {
        Self {
            state: seed,
            shared: None,
        }
    }

    /// The state now.
    fn current(&self) -> u32 {
        self.shared
            .as_ref()
            .map_or(self.state, |s| s.0.load(Ordering::Relaxed))
    }

    /// `srand(seed)`.
    pub fn seed(&mut self, seed: u32) {
        match &self.shared {
            Some(s) => s.0.store(seed, Ordering::Relaxed),
            None => self.state = seed,
        }
    }

    /// `rand()`: 0..=`RAND_MAX`. With the thread's draw log on, the draw is
    /// logged with its call site.
    #[track_caller]
    pub fn rand(&mut self) -> i32 {
        let step = |state: u32| state.wrapping_mul(214_013).wrapping_add(2_531_011);
        let state = match &self.shared {
            Some(s) => {
                let next = step(s.0.load(Ordering::Relaxed));
                s.0.store(next, Ordering::Relaxed);
                next
            }
            None => {
                self.state = step(self.state);
                self.state
            }
        };
        let value = i32::from(((state >> 16) & 0x7FFF) as u16);
        let at = Location::caller();
        let linked = self.shared.is_some();
        DRAW_LOG.with(|l| {
            if let Some(log) = l.borrow_mut().as_mut() {
                log.draws.push(Draw {
                    frame: log.frame,
                    value,
                    linked,
                    at,
                });
            }
        });
        value
    }

    /// The state this generator draws from, made shareable: a generator
    /// with its own state moves it into a new shared state.
    pub fn share(&mut self) -> SharedCrtState {
        if let Some(s) = &self.shared {
            return s.clone();
        }
        let s = SharedCrtState(Arc::new(AtomicU32::new(self.state)));
        self.shared = Some(s.clone());
        s
    }

    /// From now on, draws from `shared` (its own state is dropped).
    pub fn link(&mut self, shared: &SharedCrtState) {
        self.shared = Some(shared.clone());
    }

    /// Its own state becomes `shared`'s, from which it draws from now on:
    /// what a `srand` and the draws after it left in the thread's state.
    pub fn join(&mut self, shared: &SharedCrtState) {
        let state = self.current();
        shared.0.store(state, Ordering::Relaxed);
        self.link(shared);
    }

    /// Whether the generator draws from a shared state.
    #[must_use]
    pub fn is_linked(&self) -> bool {
        self.shared.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_sequence_matches_the_crt() {
        let mut rand = CrtRand::default();
        let first: Vec<i32> = (0..5).map(|_| rand.rand()).collect();
        assert_eq!(first, [41, 18467, 6334, 26500, 19169]);
    }

    #[test]
    fn linked_generators_draw_one_sequence() {
        let mut server = CrtRand::with_seed(0x4f52_4143);
        let mut expected = CrtRand::with_seed(0x4f52_4143);
        let _ = server.rand();
        let _ = expected.rand();
        let mut client = CrtRand::default();
        let shared = server.share();
        client.link(&shared);
        let drawn = [client.rand(), server.rand(), client.rand()];
        let want = [expected.rand(), expected.rand(), expected.rand()];
        assert_eq!(drawn, want);
        assert!(client.is_linked() && server.is_linked());
        assert_eq!(client, server);
    }

    #[test]
    fn a_joining_generator_gives_the_thread_its_state() {
        let thread = SharedCrtState::default();
        let mut client = CrtRand::with_seed(5);
        client.link(&thread);
        assert_eq!(client, CrtRand::default(), "a thread without a srand");
        let mut server = CrtRand::with_seed(7);
        let _ = server.rand();
        let mut expected = server.clone();
        server.join(&thread);
        let drawn = [client.rand(), server.rand()];
        assert_eq!(drawn, [expected.rand(), expected.rand()]);
    }

    #[test]
    fn the_draw_log_lists_each_draw_with_its_frame_and_site() {
        log_draws(true);
        set_draw_frame(7);
        let mut rand = CrtRand::default();
        let line = line!() + 1;
        let v = rand.rand();
        let draws = take_draws();
        log_draws(false);
        assert_eq!(draws.len(), 1);
        assert_eq!(
            (draws[0].frame, draws[0].value, draws[0].linked),
            (7, v, false)
        );
        assert_eq!(draws[0].at.line(), line);
        assert!(take_draws().is_empty(), "the log is off");
    }

    #[test]
    fn seeding_restarts_the_sequence() {
        let mut a = CrtRand::with_seed(7);
        let mut b = CrtRand::default();
        b.seed(7);
        assert_eq!(a.rand(), b.rand());
    }
}
