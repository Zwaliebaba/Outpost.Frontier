//! The C runtime's `rand` (work package P1.1, decision T11).
//!
//! The reference calls `srand` and `rand` from the C runtime, whose state is
//! per thread. Here the generator is a value its users own and pass on.
//! Generators that stand for one thread's state, as the single-player
//! client and its in-process server do, share it through a link
//! ([`CrtRand::share`], [`CrtRand::link`]).

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

/// The largest value [`CrtRand::rand`] returns (`RAND_MAX`).
pub const RAND_MAX: i32 = 0x7FFF;

/// A CRT state that several generators draw from (one thread's state).
#[derive(Clone, Debug, Default)]
pub struct SharedCrtState(Arc<AtomicU32>);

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

    /// `rand()`: 0..=`RAND_MAX`.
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
        i32::from(((state >> 16) & 0x7FFF) as u16)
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
    fn seeding_restarts_the_sequence() {
        let mut a = CrtRand::with_seed(7);
        let mut b = CrtRand::default();
        b.seed(7);
        assert_eq!(a.rand(), b.rand());
    }
}
