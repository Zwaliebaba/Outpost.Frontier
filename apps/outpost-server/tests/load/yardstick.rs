//! Fixed work timed before the pilots start, to know how fast the machine
//! is. The runners differ by two thirds and more, so the frame's
//! milliseconds of two runs say little; as a multiple of this work they say
//! more. Two pieces, until the runs show which one follows the server's
//! frame from machine to machine:
//!
//! - [`flight_ms`], the game's own step. It is the work the server does, but
//!   it hides a change of that step: one that is slower makes both slower.
//! - [`plain_ms`], look-ups and sums that use none of the game's code.
//!
//! Do not change either: the multiples before and after would not compare.
//!
//! [`Beat`] is a small part of the second piece, timed once a second while
//! the pilots fly. A shared machine can be slow for a minute; then the beat
//! is slow with the server's frames, and otherwise the server alone.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use game_sim::data::config::{DataConfig, GameData};
use game_sim::object::world::{Assets, NoServerHooks, ServerHooks};
use game_sim::object::{ObjHandle, World};
use game_sim::scenario::{self, AiInputs, ScenarioServer};
use neuron_core::vfs::Host;

/// The formations of three ships, and the ticks they fly.
const FORMATIONS: usize = 12;
const TICKS: u32 = 300;
/// The times a piece is done; the middle one counts.
const TIMES: usize = 5;

/// Formations that fly off side by side, each ship with a pilot, in one
/// system.
fn flight() -> String {
    let mut text = format!("system he01\nticks {TICKS}\nstepping mp\n");
    for i in 0..FORMATIONS {
        let x = 15000 + 300 * i;
        for (name, dx, dz, wing) in [
            ("lead", 0, 0, ""),
            ("left", -45, 14, " escort"),
            ("right", 45, 14, " escort"),
        ] {
            let _ = writeln!(
                text,
                "ship {name}{i} he_fighter li_p_he_fighter_loadout01 {} 3000 {} ai FIGHTER{wing}",
                x as i64 + dx,
                -25000 + dz
            );
        }
        let _ = write!(
            text,
            "at 1 lead{i} formation leader\nat 1 left{i} formation lead{i} -45 0 14\n\
             at 1 right{i} formation lead{i} 45 0 14\nat 1 lead{i} goto {x} 3000 -29000 range 100\n"
        );
    }
    text
}

/// Notes when the first tick starts and the last one ends.
#[derive(Default)]
struct Timed {
    hooks: NoServerHooks,
    start: Option<Instant>,
    time: Duration,
}

impl ScenarioServer for Timed {
    fn hooks(&mut self) -> &mut dyn ServerHooks {
        &mut self.hooks
    }

    fn spawned(&mut self, _: &mut World, _: u32, _: &BTreeMap<String, Option<ObjHandle>>) {
        self.start = Some(Instant::now());
    }

    fn after_step(&mut self, _: &mut World, _: u32, _: u32, _: f32) {
        self.time = self.start.map_or(Duration::ZERO, |s| s.elapsed());
    }
}

/// One tick of the flight in milliseconds, over the data of `root`; the
/// flight's file goes into `dir`.
pub fn flight_ms(root: &Path, dir: &Path) -> f64 {
    let file = dir.join("yardstick.txt");
    std::fs::write(&file, flight()).expect("yardstick.txt");
    let flight = scenario::parse(&file).expect("the flight");
    let config = DataConfig::read(&Host::new(root), b"OutpostFrontier.ini").expect("the data");
    let mut data = GameData::new();
    data.load(&Host::new(root.join("data")), &config, None);
    let data = Arc::new(data);
    let fly = || {
        let world = World::new(Arc::clone(&data), scenario::world_config(&flight))
            .with_assets(Assets::new(root.join("data")));
        let mut timed = Timed::default();
        let run = scenario::run_with(world, &flight, &AiInputs::default(), &mut timed);
        assert_eq!(run.states.len(), 3 * FORMATIONS, "the ships of the flight");
        for (name, states) in &run.states {
            let (first, last) = (&states[0], &states[states.len() - 1]);
            assert!(last.alive, "{name}");
            assert!(scenario::dist(first.pos, last.pos) > 100.0, "{name} flew");
        }
        timed.time
    };
    middle_ms(fly) / f64::from(TICKS)
}

/// The middle time of a piece in milliseconds.
fn middle_ms(mut piece: impl FnMut() -> Duration) -> f64 {
    let mut times: Vec<Duration> = (0..TIMES).map(|_| piece()).collect();
    times.sort();
    times[TIMES / 2].as_secs_f64() * 1000.0
}

/// A hundred thousand look-ups in a map of ten thousand positions, in no
/// order, each with a distance, in milliseconds. The map is small enough for
/// a core's own cache: with one of 6 MB the time doubled now and then on the
/// same machine, as its cache is shared with others.
pub fn plain_ms() -> f64 {
    /// The rounds of one timing.
    const ROUNDS: u32 = 400;
    let map = positions();
    let look_up = || look_up(&map, COUNT * ROUNDS);
    middle_ms(look_up) * 100_000.0 / f64::from(COUNT * ROUNDS)
}

/// The positions in the map.
const COUNT: u32 = 10_000;

type Positions = BTreeMap<u32, [[f64; 3]; 2]>;

fn next(n: u32) -> u32 {
    n.wrapping_mul(1_664_525).wrapping_add(1_013_904_223)
}

fn positions() -> Positions {
    let mut n = 1;
    let mut map = BTreeMap::new();
    while map.len() < COUNT as usize {
        n = next(n);
        let at = [f64::from(n >> 16), f64::from(n & 0xffff), f64::from(n >> 8)];
        map.insert(n >> 4, [at, at]);
    }
    map
}

fn look_up(map: &Positions, times: u32) -> Duration {
    let start = Instant::now();
    let mut sum = 0.0;
    let mut n = 1;
    for i in 0..times {
        // The keys in the order they were made, again and again.
        n = if i % COUNT == 0 { next(1) } else { next(n) };
        if let Some([a, _]) = map.get(&(n >> 4)) {
            sum += (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt();
        }
    }
    assert!(std::hint::black_box(sum) > 0.0);
    start.elapsed()
}

/// One and a half milliseconds or so of [`plain_ms`]'s work.
pub struct Beat(Positions);

impl Beat {
    pub fn new() -> Self {
        Self(positions())
    }

    /// A hundred thousand look-ups in milliseconds, from a fifth of them.
    pub fn ms(&self) -> f64 {
        look_up(&self.0, 2 * COUNT).as_secs_f64() * 1000.0 * 5.0
    }
}
