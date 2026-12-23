//! The port-only tick profiler (decision O7): inclusive wall-clock times of
//! the client tick's sections, shown in an overlay
//! (`client_tick_profile.cpp`, `common_tick_profile.cpp`).
//!
//! The C++ compiles the profiler only with
//! `OUTPOST_FRONTIER_ENABLE_TICK_PROFILE`; otherwise every scope is empty.
//! Here the Cargo feature `tick-profile` plays that role: without it the
//! scopes and frames record nothing and enter no span. The accumulator
//! arithmetic ([`TickProfile::add_ticks`], [`TickProfile::finish`]) is
//! always available.
//!
//! The C++ keeps the profile in globals and hands Common's physics a
//! per-thread pointer. Here each thread has its own profile ([`frame`],
//! [`scope`], [`physics`] and the rest work on it), and the physics
//! sections count only while a client physics block is open on the thread
//! ([`physics_block`]), so a server's steps are never among them. With the
//! feature on, every section scope also enters a `tracing` span named
//! `tick` with the section's name.

use std::cell::Cell;

use crate::time::{Clock, InstantClock};

/// Whether the `tick-profile` feature is on.
pub const ENABLED: bool = cfg!(feature = "tick-profile");

/// The client sections (`EClientTickSection`). Children are part of their
/// parents' times.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ClientTickSection {
    /// The whole previous tick.
    Tick,
    /// The UI tick.
    Ui,
    /// The in-process server tick.
    Server,
    /// The game tick.
    Game,
    /// Object updates.
    Objects,
    /// Physics and hits.
    Physics,
    /// The physics step.
    PhysicsStep,
    /// The physics engine's simulate call.
    PhysicsSimulate,
    /// Its prepare stage.
    PhysicsPsiPrepare,
    /// Its simulation units.
    PhysicsSimUnits,
    /// Committing hulls.
    PhysicsCommitHulls,
    /// Contacts and events.
    PhysicsContacts,
    /// Syncing objects from the physics state.
    PhysicsSync,
    /// Moving beams.
    MoveBeams,
    /// Finding beam hits.
    BeamHits,
    /// Dispatching hits.
    HitDispatch,
    /// World and effects.
    WorldFx,
    /// Sound.
    Sound,
    /// Rendering.
    Render,
    /// Presenting the frame.
    Present,
}

impl ClientTickSection {
    /// Every section in the C++ order.
    pub const ALL: [Self; 20] = [
        Self::Tick,
        Self::Ui,
        Self::Server,
        Self::Game,
        Self::Objects,
        Self::Physics,
        Self::PhysicsStep,
        Self::PhysicsSimulate,
        Self::PhysicsPsiPrepare,
        Self::PhysicsSimUnits,
        Self::PhysicsCommitHulls,
        Self::PhysicsContacts,
        Self::PhysicsSync,
        Self::MoveBeams,
        Self::BeamHits,
        Self::HitDispatch,
        Self::WorldFx,
        Self::Sound,
        Self::Render,
        Self::Present,
    ];

    /// The number of sections.
    pub const COUNT: usize = Self::ALL.len();

    /// The index in [`Self::ALL`].
    #[must_use]
    pub fn index(self) -> usize {
        self as usize
    }

    /// The overlay label; the arrows show the nesting.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Tick => "Tick (prev):",
            Self::Ui => "->UI tick:",
            Self::Server => "->Server tick:",
            Self::Game => "->Game tick:",
            Self::Objects => "->->Objects:",
            Self::Physics => "->->Physics / hits:",
            Self::PhysicsStep => "->->->Physics step:",
            Self::PhysicsSimulate => "->->->->IVP simulate:",
            Self::PhysicsPsiPrepare => "->->->->->PSI prepare:",
            Self::PhysicsSimUnits => "->->->->->Sim units:",
            Self::PhysicsCommitHulls => "->->->->->Commit / hulls:",
            Self::PhysicsContacts => "->->->->->Contacts / events:",
            Self::PhysicsSync => "->->->->Sync objects:",
            Self::MoveBeams => "->->->Move beams:",
            Self::BeamHits => "->->->Find beam hits:",
            Self::HitDispatch => "->->->Dispatch hits:",
            Self::WorldFx => "->->World / FX:",
            Self::Sound => "->->Sound:",
            Self::Render => "->->Render:",
            Self::Present => "->->Present:",
        }
    }

    /// The span field value: the variant name.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Tick => "Tick",
            Self::Ui => "Ui",
            Self::Server => "Server",
            Self::Game => "Game",
            Self::Objects => "Objects",
            Self::Physics => "Physics",
            Self::PhysicsStep => "PhysicsStep",
            Self::PhysicsSimulate => "PhysicsSimulate",
            Self::PhysicsPsiPrepare => "PhysicsPsiPrepare",
            Self::PhysicsSimUnits => "PhysicsSimUnits",
            Self::PhysicsCommitHulls => "PhysicsCommitHulls",
            Self::PhysicsContacts => "PhysicsContacts",
            Self::PhysicsSync => "PhysicsSync",
            Self::MoveBeams => "MoveBeams",
            Self::BeamHits => "BeamHits",
            Self::HitDispatch => "HitDispatch",
            Self::WorldFx => "WorldFx",
            Self::Sound => "Sound",
            Self::Render => "Render",
            Self::Present => "Present",
        }
    }
}

/// The physics sections (`EPhysicsTickSection`), summed over all sub-steps
/// of one client physics block.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PhysicsTickSection {
    /// The simulate call.
    Simulate,
    /// Its prepare stage.
    PsiPrepare,
    /// Its simulation units.
    SimUnits,
    /// Committing hulls.
    CommitHulls,
    /// Contacts and events.
    Contacts,
    /// Syncing objects.
    SyncObjects,
}

impl PhysicsTickSection {
    /// Every section in the C++ order.
    pub const ALL: [Self; 6] = [
        Self::Simulate,
        Self::PsiPrepare,
        Self::SimUnits,
        Self::CommitHulls,
        Self::Contacts,
        Self::SyncObjects,
    ];

    /// The number of sections.
    pub const COUNT: usize = Self::ALL.len();

    /// The client section this one is added to.
    #[must_use]
    pub const fn client_section(self) -> ClientTickSection {
        match self {
            Self::Simulate => ClientTickSection::PhysicsSimulate,
            Self::PsiPrepare => ClientTickSection::PhysicsPsiPrepare,
            Self::SimUnits => ClientTickSection::PhysicsSimUnits,
            Self::CommitHulls => ClientTickSection::PhysicsCommitHulls,
            Self::Contacts => ClientTickSection::PhysicsContacts,
            Self::SyncObjects => ClientTickSection::PhysicsSync,
        }
    }
}

fn read<C: Clock + ?Sized>(clock: &C) -> i64 {
    clock.counter().unwrap_or(0)
}

fn span(section: &'static str) -> Option<tracing::span::EnteredSpan> {
    ENABLED.then(|| tracing::trace_span!("tick", section).entered())
}

/// The client tick profile: section counts of the running frame and the
/// milliseconds of the last finished one.
#[derive(Debug)]
pub struct TickProfile<C: Clock> {
    clock: C,
    frequency: Cell<i64>,
    ticks: [Cell<i64>; ClientTickSection::COUNT],
    completed_ms: [Cell<f64>; ClientTickSection::COUNT],
    active: Cell<bool>,
    rendering: Cell<bool>,
    render_start: Cell<i64>,
    /// A client physics block is open.
    physics: Cell<bool>,
    /// The start of the last frame, and the milliseconds from the start of
    /// the one before it.
    last_start: Cell<Option<i64>>,
    interval_ms: Cell<f64>,
}

impl<C: Clock> TickProfile<C> {
    /// An idle profile reading `clock`.
    pub fn new(clock: C) -> Self {
        Self {
            clock,
            frequency: Cell::new(0),
            ticks: Default::default(),
            completed_ms: Default::default(),
            active: Cell::new(false),
            rendering: Cell::new(false),
            render_start: Cell::new(0),
            physics: Cell::new(false),
            last_start: Cell::new(None),
            interval_ms: Cell::new(0.0),
        }
    }

    /// The milliseconds from the start of the frame before the last one to
    /// the last one's: with what runs between the ticks (the message pump,
    /// the frame timer's wait). Zero for the first frame. Port only.
    pub fn interval_ms(&self) -> f64 {
        self.interval_ms.get()
    }

    /// Whether a frame is running.
    pub fn is_active(&self) -> bool {
        self.active.get()
    }

    /// Whether a frame has ever started: before it there is nothing to show.
    pub fn is_started(&self) -> bool {
        self.last_start.get().is_some()
    }

    /// The counts of `section` in the running frame.
    pub fn ticks(&self, section: ClientTickSection) -> i64 {
        self.ticks[section.index()].get()
    }

    /// The milliseconds of `section` in the last finished frame.
    pub fn completed_ms(&self, section: ClientTickSection) -> f64 {
        self.completed_ms[section.index()].get()
    }

    /// Adds `ticks` counts to `section`.
    pub fn add_ticks(&self, section: ClientTickSection, ticks: i64) {
        let cell = &self.ticks[section.index()];
        cell.set(cell.get().wrapping_add(ticks));
    }

    /// Starts a frame: the counts are cleared, the frequency is read once.
    /// The frame ends when the guard drops. A frame inside a frame records
    /// nothing of its own (`FClientTickProfileFrame`).
    pub fn frame(&self) -> TickFrame<'_, C> {
        let owns = ENABLED && !self.active.get();
        let mut start = 0;
        if owns {
            self.begin();
            start = read(&self.clock);
            let interval = self
                .last_start
                .replace(Some(start))
                .map_or(0, |last| start.wrapping_sub(last));
            self.interval_ms.set(self.milliseconds(interval));
        }
        TickFrame {
            profile: self,
            start,
            owns,
        }
    }

    fn begin(&self) {
        if self.frequency.get() == 0 {
            self.frequency.set(self.clock.frequency().unwrap_or(0));
        }
        for cell in &self.ticks {
            cell.set(0);
        }
        self.rendering.set(false);
        self.active.set(true);
    }

    /// Ends a frame whose whole duration was `tick_counts`: the counts
    /// become milliseconds, `counts * 1000 / frequency`.
    pub fn finish(&self, tick_counts: i64) {
        self.ticks[ClientTickSection::Tick.index()].set(tick_counts);
        self.active.set(false);
        self.rendering.set(false);
        for (ticks, ms) in self.ticks.iter().zip(&self.completed_ms) {
            ms.set(self.milliseconds(ticks.get()));
        }
    }

    fn milliseconds(&self, ticks: i64) -> f64 {
        ticks as f64 * 1000.0 / self.frequency.get() as f64
    }

    /// Sets the frequency the milliseconds are computed with, as the first
    /// frame does from the clock.
    pub fn set_frequency(&self, frequency: i64) {
        self.frequency.set(frequency);
    }

    /// Times `section` until the guard drops or is stopped
    /// (`FClientTickScope`); records only inside a frame.
    pub fn scope(&self, section: ClientTickSection) -> TickScope<'_, C> {
        let running = self.active.get();
        let start = if running { read(&self.clock) } else { 0 };
        TickScope {
            profile: self,
            section,
            start,
            running,
            _span: if running { span(section.name()) } else { None },
        }
    }

    /// `BeginClientProfileRender`.
    pub fn begin_render(&self) {
        if self.active.get() && !self.rendering.get() {
            self.render_start.set(read(&self.clock));
            self.rendering.set(true);
        }
    }

    /// `EndClientProfileRender`.
    pub fn end_render(&self) {
        if self.rendering.get() {
            let elapsed = read(&self.clock).wrapping_sub(self.render_start.get());
            self.add_ticks(ClientTickSection::Render, elapsed);
            self.rendering.set(false);
        }
    }

    /// Opens the client physics block (`FClientPhysicsProfileScope`): until
    /// the guard drops, [`TickProfile::physics`] counts.
    pub fn physics_block(&self) -> PhysicsBlock<'_, C> {
        PhysicsBlock {
            profile: self,
            previous: self.physics.replace(self.active.get()),
        }
    }

    /// Times a physics section (`FPhysicsTickScope`), summed over all
    /// sub-steps; nothing outside a client physics block.
    pub fn physics(&self, section: PhysicsTickSection) -> Option<TickScope<'_, C>> {
        self.physics
            .get()
            .then(|| self.scope(section.client_section()))
    }
}

/// A running frame; see [`TickProfile::frame`].
#[derive(Debug)]
pub struct TickFrame<'a, C: Clock> {
    profile: &'a TickProfile<C>,
    start: i64,
    owns: bool,
}

impl<C: Clock> Drop for TickFrame<'_, C> {
    fn drop(&mut self) {
        if self.owns {
            let elapsed = read(&self.profile.clock).wrapping_sub(self.start);
            self.profile.finish(elapsed);
        }
    }
}

/// A timed section; see [`TickProfile::scope`].
#[derive(Debug)]
pub struct TickScope<'a, C: Clock> {
    profile: &'a TickProfile<C>,
    section: ClientTickSection,
    start: i64,
    running: bool,
    _span: Option<tracing::span::EnteredSpan>,
}

impl<C: Clock> TickScope<'_, C> {
    /// Ends the section early; dropping the guard then does nothing.
    pub fn stop(&mut self) {
        if !self.running {
            return;
        }
        let elapsed = read(&self.profile.clock).wrapping_sub(self.start);
        self.profile.add_ticks(self.section, elapsed);
        self.running = false;
        self._span = None;
    }
}

impl<C: Clock> Drop for TickScope<'_, C> {
    fn drop(&mut self) {
        self.stop();
    }
}

/// An open client physics block; see [`TickProfile::physics_block`].
#[derive(Debug)]
pub struct PhysicsBlock<'a, C: Clock> {
    profile: &'a TickProfile<C>,
    previous: bool,
}

impl<C: Clock> Drop for PhysicsBlock<'_, C> {
    fn drop(&mut self) {
        self.profile.physics.set(self.previous);
    }
}

thread_local! {
    /// The thread's profile. It lives as long as the process: the scopes
    /// borrow it for as long as they like, and a thread that never times
    /// anything never makes one.
    static CURRENT: &'static TickProfile<InstantClock> =
        Box::leak(Box::new(TickProfile::new(InstantClock::new())));
}

/// The thread's profile, `None` without the feature.
#[must_use]
pub fn current() -> Option<&'static TickProfile<InstantClock>> {
    ENABLED.then(|| CURRENT.with(|profile| *profile))
}

/// A guard of the thread's profile: a frame, a section or the physics
/// block, which ends when it drops. Without the feature it holds nothing
/// and has nothing to drop, as the C++'s scopes are empty classes then.
#[must_use = "it ends when it drops"]
#[derive(Debug)]
pub struct Guard<T> {
    #[cfg(feature = "tick-profile")]
    _held: Option<T>,
    #[cfg(not(feature = "tick-profile"))]
    _held: std::marker::PhantomData<fn() -> T>,
}

impl<T> Guard<T> {
    #[cfg(feature = "tick-profile")]
    fn new(make: impl FnOnce(&'static TickProfile<InstantClock>) -> Option<T>) -> Self {
        Self {
            _held: current().and_then(make),
        }
    }

    #[cfg(not(feature = "tick-profile"))]
    fn new(_: impl FnOnce(&'static TickProfile<InstantClock>) -> Option<T>) -> Self {
        Self {
            _held: std::marker::PhantomData,
        }
    }

    /// Ends it before the end of its block.
    pub fn stop(self) {}
}

/// A frame of the thread's profile (`FClientTickProfileFrame`).
pub fn frame() -> Guard<TickFrame<'static, InstantClock>> {
    Guard::new(|profile| Some(profile.frame()))
}

/// Times `section` in the thread's frame until the guard drops
/// (`FClientTickScope`).
pub fn scope(section: ClientTickSection) -> Guard<TickScope<'static, InstantClock>> {
    Guard::new(|profile| Some(profile.scope(section)))
}

/// The client physics block of the thread's frame
/// (`FClientPhysicsProfileScope`).
pub fn physics_block() -> Guard<PhysicsBlock<'static, InstantClock>> {
    Guard::new(|profile| Some(profile.physics_block()))
}

/// Times a physics section in the thread's client physics block
/// (`FPhysicsTickScope`).
pub fn physics(section: PhysicsTickSection) -> Guard<TickScope<'static, InstantClock>> {
    Guard::new(|profile| profile.physics(section))
}

/// `BeginClientProfileRender`.
pub fn begin_render() {
    if let Some(profile) = current() {
        profile.begin_render();
    }
}

/// `EndClientProfileRender`.
pub fn end_render() {
    if let Some(profile) = current() {
        profile.end_render();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::time::ManualClock;

    #[test]
    fn finish_converts_counts_to_milliseconds() {
        let profile = TickProfile::new(ManualClock::new(Some(10_000_000)));
        profile.set_frequency(10_000_000);
        profile.add_ticks(ClientTickSection::Ui, 12_345);
        profile.add_ticks(ClientTickSection::Ui, 5);
        profile.finish(160_000);
        assert_eq!(
            profile.completed_ms(ClientTickSection::Tick),
            160_000.0 * 1000.0 / 10_000_000.0
        );
        assert_eq!(
            profile.completed_ms(ClientTickSection::Ui),
            12_350.0 * 1000.0 / 10_000_000.0
        );
        assert_eq!(profile.completed_ms(ClientTickSection::Present), 0.0);
        assert!(!profile.is_active());
    }

    #[test]
    fn physics_sections_map_to_client_sections() {
        assert_eq!(PhysicsTickSection::COUNT, 6);
        assert_eq!(ClientTickSection::COUNT, 20);
        for (index, section) in ClientTickSection::ALL.iter().enumerate() {
            assert_eq!(section.index(), index);
        }
        assert_eq!(
            PhysicsTickSection::SyncObjects.client_section(),
            ClientTickSection::PhysicsSync
        );
    }

    #[test]
    fn a_profile_is_started_by_its_first_frame() {
        let clock = ManualClock::new(Some(1000));
        let profile = TickProfile::new(&clock);
        assert!(!profile.is_started());
        let frame = profile.frame();
        assert_eq!(profile.is_started(), ENABLED);
        drop(frame);
        assert_eq!(profile.is_started(), ENABLED);
    }

    #[test]
    fn scopes_record_only_with_the_feature() {
        let clock = ManualClock::new(Some(1000));
        let profile = TickProfile::new(&clock);
        {
            let _frame = profile.frame();
            {
                let _ui = profile.scope(ClientTickSection::Ui);
                clock.advance(7, 0);
            }
            // A physics section counts in the client's block only.
            for block in [true, false] {
                let _block = block.then(|| profile.physics_block());
                let _step = profile.physics(PhysicsTickSection::Contacts);
                clock.advance(3, 0);
            }
            profile.begin_render();
            clock.advance(2, 0);
            profile.end_render();
        }
        let expect = |ms: f64| if ENABLED { ms } else { 0.0 };
        assert_eq!(profile.completed_ms(ClientTickSection::Tick), expect(15.0));
        assert_eq!(profile.completed_ms(ClientTickSection::Ui), expect(7.0));
        assert_eq!(
            profile.completed_ms(ClientTickSection::PhysicsContacts),
            expect(3.0)
        );
        assert_eq!(profile.completed_ms(ClientTickSection::Render), expect(2.0));
    }

    #[test]
    fn the_interval_is_from_start_to_start() {
        let clock = ManualClock::new(Some(1000));
        let profile = TickProfile::new(&clock);
        drop(profile.frame());
        clock.advance(33, 0);
        drop(profile.frame());
        assert_eq!(profile.interval_ms(), if ENABLED { 33.0 } else { 0.0 });
    }

    /// The game's default build has no profile, so no clock to read, and
    /// its guards are nothing.
    #[test]
    fn the_threads_profile_is_there_only_with_the_feature() {
        assert_eq!(current().is_some(), ENABLED);
        assert_eq!(size_of_val(&frame()) > 0, ENABLED);
        assert_eq!(size_of_val(&physics_block()) > 0, ENABLED);
        assert_eq!(size_of_val(&scope(ClientTickSection::Ui)) > 0, ENABLED);
        assert_eq!(
            std::mem::needs_drop::<Guard<TickFrame<'static, InstantClock>>>(),
            ENABLED
        );
    }

    #[test]
    fn the_threads_guards_time_its_frame() {
        let ticks = |section| current().map(|profile| profile.ticks(section));
        let whole = frame();
        assert_eq!(current().is_some_and(TickProfile::is_active), ENABLED);
        let spend = || std::thread::sleep(std::time::Duration::from_millis(1));
        let outside = physics(PhysicsTickSection::Simulate);
        spend();
        outside.stop();
        assert_eq!(
            ticks(ClientTickSection::PhysicsSimulate),
            ENABLED.then_some(0),
            "no block"
        );
        let block = physics_block();
        let inside = physics(PhysicsTickSection::Simulate);
        spend();
        inside.stop();
        block.stop();
        let simulate = ticks(ClientTickSection::PhysicsSimulate);
        assert_eq!(simulate.is_some_and(|t| t > 0), ENABLED);
        whole.stop();
        assert!(!current().is_some_and(TickProfile::is_active));
    }
}
