//! P6.2: the server under load. Many scripted pilots on one server, over
//! QUIC on 127.0.0.1: each makes an account and a character and launches
//! from the one start base; then they fight in pairs, talk, use a trade
//! lane, dock and launch again, lose their connection without a goodbye and
//! come back, and leave and log in again.
//!
//! Without the environment below it is a short run with few pilots. A load
//! run sets:
//! - `OUTPOST_LOAD_PILOTS`, `OUTPOST_LOAD_SECONDS` (after the last pilot's
//!   launch), `OUTPOST_LOAD_SEED`;
//! - `OUTPOST_LOAD_DIR`: the folder of the output, which it keeps;
//! - `OUTPOST_SERVER_EXE`: the server to measure (a release build);
//! - `OUTPOST_LOAD_SPARE`: slots left free for real clients;
//! - `OUTPOST_LOAD_SLOW`: the bytes a second of the last pilots' lines, a
//!   list with commas; these pilots fly and talk.
//!
//! It prints the run's figures and writes them to `summary.txt`, among them
//! the times of two fixed pieces of work before and after, for comparing
//! machines, and of a small one once a second, which shows a minute in which
//! the machine itself was slow. It also writes `server.json` once the server runs (its
//! address, fingerprint and both process ids), the server's own `server_load.jsonl`
//! (`neuron_server::load`), `pilots.jsonl` (a line a second),
//! `cuts.jsonl` (the lines the driver cut, on the same clock) and
//! `server.log`. A file `stop` in the folder ends the run early.
//!
//! Runs before 2026-12-24 carry more load than their pilots should make:
//! a pilot whose thread came late told a wrong speed and sent up to six
//! times as many updates (`Way::go`). Compare their figures with later ones
//! only with that in mind.
//!
//! It fails when the server ends or logs an error, when one of its own
//! pilots loses the server without having asked for it or waits too long
//! for an answer, and when a save can't be read afterwards.
#![allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    reason = "a scripted flight"
)]

mod support;
#[path = "load/yardstick.rs"]
mod yardstick;

use std::fmt::Write as _;
use std::io::Write as _;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use game_sim::protocol::ToClient;
use game_sim::protocol::common::{CommonMessage, FireWeapon, GoTradeLane, StopTradeLane};
use game_sim::protocol::to_client::ServerMessage;
use game_sim::protocol::to_server::{EnterBase, LaunchComplete, MunCollision, RequestEvent};
use neuron_client::net::{ConnectConfig, QuicClient, SERVER_CONNECTION};
use neuron_core::id::create_id;
use neuron_core::net::pin::ServerTrust;
use neuron_core::net::transport::{DisconnectReason, Transport, TransportEvent};
use neuron_core::rng::CrtRand;
use support::{
    Pilot, Relay, START_BASE, STEP_WAIT, data_root, dock_point, fresh_dir, start_server, step,
    toml_string, update_ship,
};

/// A pilot's own pace.
const TICK: Duration = Duration::from_millis(50);
/// The speed of a ship on its circle.
const SPEED: f32 = 80.0;
/// The chat id of the players around.
const LOCAL: u32 = 0x0001_0002;

/// `DOCK_HOST_RESPONSE`: the ring is busy, or the way is free.
const DOCK_WAIT: u8 = 3;
const DOCK_PROCEED: u8 = 4;
/// How long a ship may wait for its turn at the ring.
const DOCK_TURN: Duration = Duration::from_secs(600);

/// The run's settings from the environment.
struct Settings {
    pilots: usize,
    seconds: u64,
    seed: u32,
    spare: usize,
    slow: Vec<u32>,
    folder: Option<PathBuf>,
}

impl Settings {
    fn read() -> Self {
        let number = |name: &str, default: u32| match std::env::var(name) {
            Ok(text) => text.parse().unwrap_or_else(|_| panic!("{name}: {text:?}")),
            Err(_) => default,
        };
        Self {
            pilots: number("OUTPOST_LOAD_PILOTS", 8) as usize,
            seconds: u64::from(number("OUTPOST_LOAD_SECONDS", 40)),
            seed: number("OUTPOST_LOAD_SEED", 1),
            spare: number("OUTPOST_LOAD_SPARE", 0) as usize,
            slow: std::env::var("OUTPOST_LOAD_SLOW").map_or(Vec::new(), |list| {
                let rate = |text: &str| text.parse().expect("OUTPOST_LOAD_SLOW");
                list.split(',').map(rate).collect()
            }),
            folder: std::env::var_os("OUTPOST_LOAD_DIR").map(PathBuf::from),
        }
    }
}

/// What a pilot does once it flies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    /// Fights the next pilot (or the one before), to the end and again.
    Fight,
    /// Flies and talks.
    Talk,
    /// Docks and launches again.
    Dock,
    /// Uses a trade lane.
    Lane,
    /// Loses its connection without a goodbye and comes back.
    Drop,
    /// Leaves and logs in again.
    Leave,
}

/// Of eight pilots four fight.
const PARTS: [Part; 8] = [
    Part::Fight,
    Part::Fight,
    Part::Dock,
    Part::Talk,
    Part::Lane,
    Part::Drop,
    Part::Fight,
    Part::Fight,
];

fn part_of(index: usize) -> Part {
    match PARTS[index % 8] {
        // Every other pilot that would lose its line leaves instead.
        Part::Drop if index % 16 >= 8 => Part::Leave,
        part => part,
    }
}

/// What the pilots did, for a line a second.
#[derive(Default)]
struct Tally {
    flying: AtomicU32,
    docked: AtomicU32,
    away: AtomicU32,
    failed: AtomicU32,
    updates: AtomicU64,
    shots: AtomicU64,
    lines: AtomicU64,
    kills: AtomicU32,
    docks: AtomicU32,
    lanes: AtomicU32,
    drops: AtomicU32,
    leaves: AtomicU32,
}

/// What all pilots share.
struct Shared {
    address: SocketAddr,
    fingerprint: String,
    seed: u32,
    start: Instant,
    stop: AtomicBool,
    /// One pilot at a time makes its account and launches, so that the
    /// ramp is the server's and not the runner's.
    gate: Mutex<()>,
    /// Each pilot's ship, 0 for none, and where it is.
    ships: Mutex<Vec<(u32, [f32; 3])>>,
    /// Where a ship docks at each ring, once one asked.
    doors: Mutex<Vec<(u32, [f32; 3])>>,
    root: PathBuf,
    tally: Tally,
    /// How long each launch took, from the request to the launch.
    launches: Mutex<Vec<f64>>,
    /// How long each dock waited for its turn.
    turns: Mutex<Vec<f64>>,
    /// The slow lines: the slot and the bytes a second.
    slow: Mutex<Vec<(u32, u32)>>,
    /// The lines cut without a goodbye: the slot and when.
    cuts: Mutex<Vec<(u32, f32)>>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Shared {
    fn time(&self) -> f32 {
        self.start.elapsed().as_secs_f32()
    }

    fn door(&self, ring: u32) -> [f32; 3] {
        let mut doors = lock(&self.doors);
        if let Some((_, at)) = doors.iter().find(|(r, _)| *r == ring) {
            return *at;
        }
        let at = dock_point(&self.root, b"he01", ring);
        doors.push((ring, at));
        at
    }
}

/// How a stretch of flight ended.
#[derive(Debug, PartialEq, Eq)]
enum End {
    Time,
    Stop,
    Destroyed,
}

/// One pilot of the run.
struct Flyer<'a> {
    shared: &'a Shared,
    index: usize,
    part: Part,
    rand: CrtRand,
    pilot: Pilot,
    line: Option<Relay>,
    /// Its circle's centre, and its way along it.
    centre: [f32; 3],
    way: Way,
    next_shot: f32,
    next_line: f32,
}

/// Where a pilot's ship is, and what the others know of it.
struct Way {
    at: [f32; 3],
    /// When it was moved there.
    time: f32,
    /// What the others reckon with: the last update's place, speed and time.
    told: ([f32; 3], [f32; 3], f32),
}

impl Way {
    /// A ship at `at`, of which nobody has been told yet.
    fn new(at: [f32; 3], time: f32) -> Self {
        Self {
            at,
            time,
            told: (at, [0.0; 3], -100.0),
        }
    }

    /// Moves towards `goal` until `time`; true when the others' reckoning is
    /// 2 m off or 5 s old, as a client tells its server.
    ///
    /// The speed is the way over the time that passed, however late the
    /// pilot's thread came to run. Over the pace it should keep, the speed
    /// was too high whenever the machine was busy, and every wrong speed
    /// called for the next update: with steps of 75 ms for 50 a pilot sent
    /// five times as many, which kept the machine busy.
    fn go(&mut self, goal: [f32; 3], time: f32) -> bool {
        let dt = (time - self.time).max(0.001);
        let left = far(self.at, goal);
        // Cruise while it is far away.
        let reach = if left > 300.0 { 300.0 } else { 2.0 * SPEED } * dt;
        let part = if left > reach { reach / left } else { 1.0 };
        let before = self.at;
        self.at = std::array::from_fn(|i| before[i] + (goal[i] - before[i]) * part);
        self.time = time;
        let (place, told, since) = self.told;
        let reckoned = std::array::from_fn(|i| place[i] + told[i] * (time - since));
        let tell = far(reckoned, self.at) > 2.0 || time - since > 5.0;
        if tell {
            let speed = std::array::from_fn(|i| (self.at[i] - before[i]) / dt);
            self.told = (self.at, speed, time);
        }
        tell
    }
}

fn account(index: usize) -> String {
    format!("{index:08x}-4b5a6978-8796a5b4-c3d2e1f0")
}

fn pilot_name(index: usize) -> String {
    format!("Load{index:03}")
}

fn far(a: [f32; 3], b: [f32; 3]) -> f32 {
    let [x, y, z] = std::array::from_fn(|i| a[i] - b[i]);
    (x * x + y * y + z * z).sqrt()
}

impl<'a> Flyer<'a> {
    /// A new account's pilot, launched.
    fn join(shared: &'a Shared, index: usize, slow: u32) -> Self {
        let part = if slow > 0 { Part::Talk } else { part_of(index) };
        // A line of its own for a pilot that loses it or has a slow one.
        let line = (part == Part::Drop || slow > 0).then(|| Relay::to(shared.address));
        if let Some(line) = line.as_ref().filter(|_| slow > 0) {
            line.narrow(slow);
        }
        let mut pilot = log_in(shared, index, line.as_ref());
        assert!(pilot.characters().is_empty(), "a new account");
        pilot.create_character();
        let record = pilot.character.clone().expect("the new character");
        pilot.select(record);
        pilot.send(EnterBase {
            value: create_id(START_BASE),
        });
        let seed = shared.seed.wrapping_mul(1000).wrapping_add(index as u32);
        let mut flyer = Self {
            shared,
            index,
            part,
            rand: CrtRand::with_seed(seed),
            pilot,
            line,
            centre: [0.0; 3],
            way: Way::new([0.0; 3], 0.0),
            next_shot: 0.0,
            next_line: 0.0,
        };
        flyer.launch(true);
        if slow > 0 {
            lock(&shared.slow).push((flyer.pilot.id, slow));
        }
        flyer
    }

    fn random(&mut self, low: f32, high: f32) -> f32 {
        low + (high - low) * self.rand.rand() as f32 / 32767.0
    }

    /// Into space, from the base when it is in one, and away from the ring.
    fn launch(&mut self, from_base: bool) {
        let asked = Instant::now();
        if from_base {
            self.pilot.launch(create_id(START_BASE));
        } else {
            self.pilot.enter_space();
        }
        lock(&self.shared.launches).push(asked.elapsed().as_secs_f64());
        let ship = self.pilot.ship;
        if from_base {
            // The end of the launch, which ends the ship's protection.
            self.pilot.send(LaunchComplete {
                field_00: create_id(START_BASE),
                field_04: ship,
            });
        }
        self.way = Way::new(self.pilot.position, self.shared.time());
        // Pairs share a circle; eight pilots are within sight of each
        // other, the eights stand 2.5 km apart in rows of four, away from
        // the planet below the ring, whose death zone begins 200 m off.
        let (eight, pair) = (self.index / 8, (self.index % 8) / 2);
        self.centre = [
            -37000.0 + 2500.0 * (eight % 4) as f32 + 700.0 * (pair % 2) as f32,
            1500.0 + 300.0 * (pair / 2) as f32,
            -27000.0 + 2500.0 * (eight / 4) as f32,
        ];
        self.shared.tally.flying.fetch_add(1, Ordering::Relaxed);
        self.show(ship);
    }

    fn show(&self, ship: u32) {
        lock(&self.shared.ships)[self.index] = (ship, self.way.at);
    }

    /// No longer in space.
    fn gone(&self) {
        self.show(0);
        self.shared.tally.flying.fetch_sub(1, Ordering::Relaxed);
    }

    /// Takes in what arrived; true when its own ship was destroyed.
    fn listen(&mut self) -> bool {
        self.pilot.take_in();
        let ship = self.pilot.ship;
        let (mut updates, mut destroyed) = (0, false);
        for m in self.pilot.seen.drain(..) {
            match m {
                ToClient::Common(CommonMessage::UpdateObject(_)) => updates += 1,
                ToClient::Server(ServerMessage::DamageObject(d)) => {
                    destroyed |= d.object_id == ship && d.damage.destroyed != 0;
                }
                _ => {}
            }
        }
        let tally = &self.shared.tally;
        tally.updates.fetch_add(updates, Ordering::Relaxed);
        destroyed
    }

    /// Moves on and tells the server when the others are to know.
    fn fly(&mut self, to: Option<[f32; 3]>) {
        let time = self.shared.time();
        let goal = to.unwrap_or_else(|| {
            // The two of a pair are opposite each other on the circle.
            let radius = if self.part == Part::Fight {
                200.0
            } else {
                400.0
            };
            let turn = time * SPEED / radius + (self.index % 2) as f32 * std::f32::consts::PI;
            let [x, y, z] = self.centre;
            [x + radius * turn.cos(), y, z + radius * turn.sin()]
        });
        if self.way.go(goal, time) {
            update_ship(&mut self.pilot, self.way.at, time);
            self.show(self.pilot.ship);
        }
    }

    /// The other one of the pair, when it is in space and near.
    fn rival(&self) -> Option<(u32, [f32; 3])> {
        let (ship, at) = *lock(&self.shared.ships).get(self.index ^ 1)?;
        (ship != 0 && far(at, self.way.at) < 800.0).then_some((ship, at))
    }

    /// Two shots a second, and a hit reported for one in six: a ship lasts
    /// about a minute.
    fn shoot(&mut self) {
        let time = self.shared.time();
        if self.part != Part::Fight || time < self.next_shot {
            return;
        }
        let Some((rival, at)) = self.rival() else {
            return;
        };
        self.next_shot = time + 0.5;
        let ship = self.pilot.ship;
        let hardpoints = self.pilot.equipped.clone();
        self.pilot.send_common(FireWeapon {
            object_id: ship,
            target: FireWeapon::target_from(at),
            hardpoints,
        });
        self.shared.tally.shots.fetch_add(1, Ordering::Relaxed);
        if self.rand.rand() % 6 == 0 {
            self.pilot.send(MunCollision {
                field_00: create_id(b"li_gun01_mark01_ammo"),
                field_04: ship,
                object_id: rival,
                field_0c: 1,
                hit_position: at,
            });
        }
    }

    fn talk(&mut self) {
        let time = self.shared.time();
        if time < self.next_line {
            return;
        }
        if self.next_line > 0.0 {
            let text = format!("{} at {time:.0}", self.pilot.name);
            self.pilot.say(LOCAL, &text);
            self.shared.tally.lines.fetch_add(1, Ordering::Relaxed);
        }
        let often = if self.part == Part::Talk { 5.0 } else { 40.0 };
        self.next_line = time + self.random(often, 2.0 * often);
    }

    /// Flies its part's circle for `seconds`.
    fn stay(&mut self, seconds: f32) -> End {
        let until = self.shared.time() + seconds;
        loop {
            if self.shared.stop.load(Ordering::Relaxed) {
                return End::Stop;
            }
            if self.shared.time() >= until {
                return End::Time;
            }
            if self.listen() {
                return End::Destroyed;
            }
            self.fly(None);
            self.shoot();
            self.talk();
            std::thread::sleep(TICK);
        }
    }

    /// Its ship is gone: the character again, and out of the start base.
    fn revive(&mut self) {
        self.shared.tally.kills.fetch_add(1, Ordering::Relaxed);
        self.gone();
        let record = self.pilot.character.clone().expect("a character");
        self.pilot.select(record);
        self.pilot.send(EnterBase {
            value: create_id(START_BASE),
        });
        self.launch(true);
    }

    /// Docks at the ring it came from, stays a while and launches again. The
    /// ring takes one ship at a time: a ship it can't take yet waits outside
    /// for its turn.
    fn dock(&mut self) {
        let (ship, ring) = (self.pilot.ship, self.pilot.ring);
        let door = self.shared.door(ring);
        let outside = [door[0], door[1] + 1000.0, door[2] + 1000.0];
        while far(self.way.at, outside) > 500.0 {
            if self.listen() {
                return self.revive();
            }
            self.fly(Some(outside));
            std::thread::sleep(TICK);
        }
        self.pilot.send(RequestEvent {
            event_type: 0,
            arg1: ship,
            arg2: ring,
            arg3: 0,
            field_10: 1,
        });
        let asked = Instant::now();
        let mut granted = None;
        loop {
            self.pilot.take_in();
            let (mut landed, mut destroyed) = (false, false);
            for m in self.pilot.seen.drain(..) {
                match m {
                    ToClient::Server(ServerMessage::Land(l)) => landed |= l.field_00 == ship,
                    ToClient::Server(ServerMessage::RequestReturned(r))
                        if r.object_id == ship && r.request_type == 0 =>
                    {
                        match r.response {
                            DOCK_WAIT => {}
                            DOCK_PROCEED => granted = Some(Instant::now()),
                            no => panic!("the ring's answer to a dock: {no}"),
                        }
                    }
                    ToClient::Server(ServerMessage::DamageObject(d)) => {
                        destroyed |= d.object_id == ship && d.damage.destroyed != 0;
                    }
                    _ => {}
                }
            }
            if landed {
                break;
            }
            if destroyed {
                return self.revive();
            }
            match granted {
                Some(at) => assert!(at.elapsed() < STEP_WAIT, "no landing at an open door"),
                None if self.shared.stop.load(Ordering::Relaxed) => return,
                None => assert!(asked.elapsed() < DOCK_TURN, "no turn at the ring"),
            }
            let to = if granted.is_some() { door } else { outside };
            self.fly(Some(to));
            std::thread::sleep(TICK);
        }
        let waited = granted.map_or(0.0, |at| (at - asked).as_secs_f64());
        lock(&self.shared.turns).push(waited);
        self.gone();
        self.shared.tally.docks.fetch_add(1, Ordering::Relaxed);
        self.shared.tally.docked.fetch_add(1, Ordering::Relaxed);
        self.pilot.send(EnterBase {
            value: create_id(START_BASE),
        });
        self.wait(5.0);
        self.shared.tally.docked.fetch_sub(1, Ordering::Relaxed);
        self.launch(true);
    }

    /// Connected, but not in space.
    fn wait(&mut self, seconds: f32) {
        let until = self.shared.time() + seconds;
        while self.shared.time() < until {
            self.listen();
            std::thread::sleep(TICK);
        }
    }

    /// Into a lane and out of it again.
    fn lane(&mut self) {
        let ship = self.pilot.ship;
        let ring = |n: u32| create_id(format!("he01_Trade_Lane_Ring_{n}").as_bytes());
        self.pilot.send_common(GoTradeLane {
            object_id: ship,
            tradelane_ring1: ring(147),
            tradelane_ring2: ring(148),
            field_0c: 0,
        });
        let _ = self.stay(3.0);
        self.pilot.send_common(StopTradeLane {
            ship_id: ship,
            tradelane_ring1: ring(147),
            tradelane_ring2: ring(148),
        });
        self.shared.tally.lanes.fetch_add(1, Ordering::Relaxed);
    }

    /// Off the server, by a lost line or a goodbye, and back after a while
    /// where it was.
    fn away(&mut self) {
        let tally = &self.shared.tally;
        let slot = self.pilot.id;
        self.gone();
        tally.away.fetch_add(1, Ordering::Relaxed);
        let line = if self.part == Part::Drop {
            tally.drops.fetch_add(1, Ordering::Relaxed);
            lock(&self.shared.cuts).push((slot, self.shared.time()));
            self.line.take().expect("its own line").cut();
            // The server notices after 15 s without an answer.
            std::thread::sleep(Duration::from_secs(20));
            Some(Relay::to(self.shared.address))
        } else {
            tally.leaves.fetch_add(1, Ordering::Relaxed);
            leave(&mut self.pilot);
            std::thread::sleep(Duration::from_secs(3));
            None
        };
        let mut pilot = log_in(self.shared, self.index, line.as_ref());
        let characters = pilot.characters();
        assert_eq!(characters.len(), 1, "its character");
        pilot.select(characters[0].clone());
        let ring = self.pilot.ring;
        (self.pilot, self.line) = (pilot, line);
        tally.away.fetch_sub(1, Ordering::Relaxed);
        self.launch(false);
        self.pilot.ring = ring;
    }

    fn run(&mut self) {
        loop {
            let seconds = self.random(10.0, 30.0);
            match self.stay(seconds) {
                End::Stop => return,
                End::Destroyed => self.revive(),
                End::Time => match self.part {
                    Part::Fight | Part::Talk => {}
                    Part::Dock => self.dock(),
                    Part::Lane => self.lane(),
                    Part::Drop | Part::Leave => self.away(),
                },
            }
        }
    }
}

fn log_in(shared: &Shared, index: usize, line: Option<&Relay>) -> Pilot {
    let to = line.map_or(shared.address, |l| l.address);
    Pilot::log_in(
        to,
        &shared.fingerprint,
        &account(index),
        &pilot_name(index),
        0,
    )
}

/// A goodbye.
fn leave(pilot: &mut Pilot) {
    let _ = pilot
        .client
        .disconnect(SERVER_CONNECTION, DisconnectReason::Closed);
}

/// A client more than the server takes is refused, and told so.
fn one_too_many(shared: &Shared) {
    let mut client: support::Client = QuicClient::connect(ConnectConfig::new(
        vec![shared.address],
        game_sim::protocol::GAME_BUILD,
        account(9999).as_str(),
        "",
        ServerTrust::FirstUse,
    ))
    .expect("the client starts");
    let deadline = Instant::now() + STEP_WAIT;
    loop {
        match client.poll() {
            Some(TransportEvent::Disconnected { reason, .. }) => {
                assert!(
                    matches!(reason, DisconnectReason::Rejected(_)),
                    "refused for {reason:?}"
                );
                return;
            }
            Some(TransportEvent::Connected(_)) => panic!("a client more than the slots"),
            _ => {}
        }
        assert!(Instant::now() < deadline, "no answer to one too many");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// The pilots' line of one second.
fn pilots_line(shared: &Shared, joined: usize, updates: u64, seen: &mut u64) -> String {
    let t = &shared.tally;
    let n = |c: &AtomicU32| c.load(Ordering::Relaxed);
    let new = updates - std::mem::replace(seen, updates);
    let mut line = format!(
        "{{\"rec\":\"pilots\",\"t\":{:.1},\"joined\":{joined},\"flying\":{},\"docked\":{},\"away\":{},\"failed\":{}",
        shared.time(),
        n(&t.flying),
        n(&t.docked),
        n(&t.away),
        n(&t.failed)
    );
    let _ = write!(
        line,
        ",\"updates\":{new},\"shots\":{},\"lines\":{},\"kills\":{},\"docks\":{},\"lanes\":{},\"drops\":{},\"leaves\":{}}}",
        t.shots.load(Ordering::Relaxed),
        t.lines.load(Ordering::Relaxed),
        n(&t.kills),
        n(&t.docks),
        n(&t.lanes),
        n(&t.drops),
        n(&t.leaves)
    );
    line
}

/// The lines of the server's error log.
fn errors_in(dir: &Path) -> Vec<String> {
    let text = std::fs::read_to_string(dir.join("server_errors.log")).unwrap_or_default();
    let lines = text.lines().filter(|l| !l.trim().is_empty());
    lines.map(str::to_owned).collect()
}

/// Every pilot's save is there and holds its name and its money.
fn saves_can_be_read(user: &Path, pilots: usize) {
    let mut names = Vec::new();
    for account in std::fs::read_dir(user.join("Accts/MultiPlayer")).expect("the accounts") {
        let account = account.expect("an account").path();
        if !account.is_dir() {
            continue;
        }
        for file in std::fs::read_dir(&account).expect("an account") {
            let file = file.expect("a file").path();
            if file.extension().is_none_or(|e| e != "fl") {
                continue;
            }
            let text = std::fs::read_to_string(&file).expect("the save");
            let value = |key: &str| {
                let lines = text.lines().filter_map(|l| l.split_once(" = "));
                lines
                    .clone()
                    .find(|(k, _)| *k == key)
                    .map(|(_, v)| v.to_owned())
            };
            assert!(value("money").is_some(), "{}: no money", file.display());
            assert!(
                value("pos").is_some() || value("base").is_some(),
                "{}: no place",
                file.display()
            );
            names.extend(value("name"));
        }
    }
    for index in 0..pilots {
        let hex: String = pilot_name(index)
            .encode_utf16()
            .map(|c| format!("{c:04x}"))
            .collect();
        assert!(names.contains(&hex), "no save of {}", pilot_name(index));
    }
}

/// The number `key` of a line of the server's load record.
fn figure(line: &str, key: &str) -> f64 {
    let rest = line.split_once(&format!("\"{key}\":"));
    let rest = rest.unwrap_or_else(|| panic!("{key} in {line}")).1;
    let end = rest.find([',', '}', ']']).unwrap_or(rest.len());
    rest[..end].parse().expect("a number")
}

/// The clients a line of the record lists as behind: slot, queued bytes and
/// seconds.
fn behind(line: &str) -> Vec<(u32, f64, f64)> {
    let list = line.split_once("\"behind\":[").expect("behind").1;
    let list = list.split_once("],\"").expect("its end").0;
    list.split("],[")
        .filter(|entry| !entry.is_empty())
        .map(|entry| {
            let entry = entry.trim_matches(['[', ']']);
            let mut parts = entry
                .split(',')
                .map(|n| n.parse::<f64>().expect("a number"));
            let mut next = || parts.next().expect("three numbers");
            (next() as u32, next(), next())
        })
        .collect()
}

/// The mean work of the lines' frames, in milliseconds.
fn mean_work(lines: &[&str]) -> f64 {
    let work = |l: &&str| figure(l, "mean") * figure(l, "frames");
    let frames: f64 = lines.iter().map(|l| figure(l, "frames")).sum();
    lines.iter().map(work).sum::<f64>() / frames.max(1.0)
}

/// A long run in parts of ten minutes, from the last pilot's launch on: the
/// record's `lines`, the machine's beats of the same time and the memory at
/// each part's end, so that a run that gets slower or bigger shows. Nothing
/// for a run of less than two parts; a rest shorter than half a part joins
/// none.
fn parts(lines: &[&str], beats: &[(f32, f64)], memory: &[(f32, u64)]) -> String {
    const PART: usize = 600;
    let mut out = String::new();
    if lines.len() < 2 * PART {
        return out;
    }
    let mean = |of: &[(f32, f64)]| of.iter().map(|b| b.1).sum::<f64>() / of.len().max(1) as f64;
    let part_of = |n: usize, len: usize| (n * PART).min(len)..((n + 1) * PART).min(len);
    let wanted = lines.chunks(PART).take_while(|part| part.len() >= PART / 2);
    for (n, part) in wanted.enumerate() {
        let sum = |key: &str| part.iter().map(|l| figure(l, key)).sum::<f64>();
        let end = memory.get(part_of(n, memory.len())).and_then(<[_]>::last);
        let _ = writeln!(
            out,
            "minutes {} to {}: {:.1} ms in the mean, {:.1} % late, {:.0} KB/s, {:.0} ships; the \
             fixed look-ups {:.2} ms; {:.0} MiB, {:.0} vibe ids and {:.0} players at the end",
            n * 10,
            n * 10 + part.len().div_ceil(60),
            mean_work(part),
            100.0 * sum("late") / sum("frames").max(1.0),
            sum("sent") / part.len() as f64 / 1000.0,
            sum("ships") / part.len() as f64,
            mean(&beats[part_of(n, beats.len())]),
            end.map_or(0.0, |m| m.1 as f64 / (1024.0 * 1024.0)),
            part.last().map_or(0.0, |l| figure(l, "vibes")),
            part.last().map_or(0.0, |l| figure(l, "players")),
        );
    }
    out
}

/// The machine's [`yardstick`] at one end of the run, its two pieces in
/// milliseconds, and the run's mean as a multiple of each.
fn machine(when: &str, [flight, plain]: [f64; 2], mean: f64) -> String {
    format!(
        "the machine {when}: a tick of the fixed flight {flight:.2} ms, the fixed look-ups \
         {plain:.2} ms; the mean is {:.2} and {:.2} times that\n",
        mean / flight,
        mean / plain
    )
}

/// The working set and the private bytes of the server's process.
#[cfg(windows)]
fn memory_of(process: u32) -> Option<(u64, u64)> {
    neuron_client::platform::process::memory_counters_of(process)
}

/// The resident pages and the data's, of 4 KiB each.
#[cfg(not(windows))]
fn memory_of(process: u32) -> Option<(u64, u64)> {
    let pages = std::fs::read_to_string(format!("/proc/{process}/statm")).ok()?;
    let mut pages = pages.split_whitespace().skip(1);
    let mut next = |skip| pages.nth(skip)?.parse::<u64>().ok().map(|n| n * 4096);
    Some((next(0)?, next(3)?))
}

/// The server's private memory over a run, in MiB.
struct Memory {
    most: f64,
    /// The rise a minute, and the minutes it is taken from.
    rise: f64,
    minutes: f64,
}

impl std::fmt::Display for Memory {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        writeln!(
            f,
            "the server's private memory: {:.0} MiB at most, {:+.2} MiB a minute over the last \
             {:.0} minutes",
            self.most, self.rise, self.minutes
        )
    }
}

/// From the server's private bytes, one figure a second from the last
/// pilot's launch on: the most, and the slope of the line that fits best.
/// The first ten minutes, in which every system and model comes in, don't
/// count for the slope when there are twice as many.
fn memory(seconds: &[(f32, u64)]) -> Option<Memory> {
    const MIB: f64 = 1024.0 * 1024.0;
    let most = seconds.iter().map(|m| m.1).max()?;
    let start = seconds[0].0;
    let warm: Vec<(f64, f64)> = seconds
        .iter()
        .filter(|m| seconds.len() < 1200 || m.0 - start >= 600.0)
        .map(|m| (f64::from(m.0) / 60.0, m.1 as f64 / MIB))
        .collect();
    let n = warm.len() as f64;
    let (x, y) = (
        warm.iter().map(|m| m.0).sum::<f64>() / n,
        warm.iter().map(|m| m.1).sum::<f64>() / n,
    );
    let across: f64 = warm.iter().map(|m| (m.0 - x) * (m.1 - y)).sum();
    let along: f64 = warm.iter().map(|m| (m.0 - x) * (m.0 - x)).sum();
    Some(Memory {
        most: most as f64 / MIB,
        rise: if along > 0.0 { across / along } else { 0.0 },
        minutes: n / 60.0,
    })
}

/// The last ten minutes' mean work as a multiple of that of minutes 10 to
/// 20, and the same of the machine's beats; for a run of 30 minutes and more.
fn late_part(lines: &[&str], beats: &[(f32, f64)]) -> Option<[f64; 2]> {
    const PART: usize = 600;
    if lines.len() < 3 * PART || beats.len() < 3 * PART {
        return None;
    }
    let mean = |of: &[(f32, f64)]| of.iter().map(|b| b.1).sum::<f64>() / of.len() as f64;
    let (last, last_beat) = (lines.len() - PART, beats.len() - PART);
    Some([
        mean_work(&lines[last..]) / mean_work(&lines[PART..2 * PART]),
        mean(&beats[last_beat..]) / mean(&beats[PART..2 * PART]),
    ])
}

/// The proposed bounds of Gate G6.3, each with its figure. They are only
/// told: nothing fails by them before the owner has agreed to them.
fn bounds(work: f64, late: Option<[f64; 2]>, memory: Option<&Memory>, behind: f64) -> String {
    let mut out = String::from("the proposed bounds, told and not judged:\n");
    let mut row = |what: &str, figure: f64, unit: &str, bound: f64| {
        let would = if figure <= bound { "pass" } else { "fail" };
        let _ = writeln!(
            out,
            "{what}: {figure:.2}{unit}, at most {bound}{unit}: would {would}"
        );
    };
    row("the mean work in ticks of the fixed flight", work, "", 5.5);
    if let Some([work, beat]) = late {
        // A machine that got slower itself is no fault of the server.
        let what = format!(
            "the last ten minutes' work against minutes 10 to 20 ({work:.2} times, the machine's \
             own {beat:.2} times)"
        );
        row(&what, work / beat.max(1.0), "", 1.25);
    }
    if let Some(memory) = memory {
        row("the most memory", memory.most, " MiB", 192.0);
        if late.is_some() {
            let what = "the memory's rise after the first ten minutes";
            row(what, memory.rise, " MiB a minute", 0.25);
        }
    }
    row("the longest a living line was behind", behind, " s", 5.0);
    out
}

/// The machine while the pilots flew: the seconds' [`yardstick::Beat`]s, the
/// one in the middle and the slowest minute's mean, with its start.
fn beats(seconds: &[(f32, f64)]) -> String {
    let mean = |part: &[(f32, f64)]| part.iter().map(|b| b.1).sum::<f64>() / part.len() as f64;
    let mut sorted: Vec<f64> = seconds.iter().map(|b| b.1).collect();
    sorted.sort_by(f64::total_cmp);
    let slowest = seconds
        .chunks(60)
        .map(|minute| (minute[0].0, mean(minute)))
        .max_by(|a, b| a.1.total_cmp(&b.1));
    let (Some(middle), Some((at, slowest))) = (sorted.get(sorted.len() / 2), slowest) else {
        return String::new();
    };
    format!(
        "the machine meanwhile, once a second: the fixed look-ups {middle:.2} ms in the middle, \
         {slowest:.2} ms in the mean of the slowest minute, from {at:.0} s on\n"
    )
}

/// Whether the wait of `seconds` that the record tells of `slot` at `time` is
/// of a line the driver cut: it began after the cut, and the server has not
/// yet given the line up, which it does after 15 s without an answer. The
/// record's clock starts at most a second before the driver's.
fn of_a_cut(cuts: &[(u32, f32)], slot: u32, time: f64, seconds: f64) -> bool {
    cuts.iter().any(|&(cut, at)| {
        let at = f64::from(at);
        cut == slot && time - seconds > at - 1.0 && time < at + 17.0
    })
}

/// How long after each cut the record still tells of a wait of that line, in
/// seconds and sorted: about when the server gave it up. A line on which
/// nothing waited for a second is left out.
fn kept(cuts: &[(u32, f32)], lines: &[&str]) -> Vec<f64> {
    let waits = |l: &&str| (figure(l, "t"), behind(l));
    let waits: Vec<_> = lines.iter().map(waits).collect();
    let mut kept: Vec<f64> = cuts
        .iter()
        .filter_map(|cut| {
            let last = waits.iter().rev().find(|(time, rows)| {
                let mut rows = rows.iter();
                rows.any(|r| of_a_cut(std::slice::from_ref(cut), r.0, *time, r.2))
            });
            last.map(|(time, _)| time - f64::from(cut.1))
        })
        .collect();
    kept.sort_by(f64::total_cmp);
    kept
}

/// The run in a few lines: the frames from `from`, the record's first line
/// with all pilots in space, to `to`, and the queues of the whole run. With
/// it the most seconds a living line without a limit of its own was behind.
fn summary(
    record: &str,
    from: usize,
    to: usize,
    slow: &[(u32, u32)],
    cuts: &[(u32, f32)],
) -> (String, f64) {
    let lines: Vec<&str> = record.lines().take(to).collect();
    let steady = lines.get(from..).unwrap_or_default();
    let sum = |key: &str| steady.iter().map(|l| figure(l, key)).sum::<f64>();
    let most = |lines: &[&str], key: &str| {
        let figures = lines.iter().map(|l| figure(l, key));
        figures.fold(0.0, f64::max)
    };
    let frames = sum("frames").max(1.0);
    let mut p99: Vec<f64> = steady.iter().map(|l| figure(l, "p99")).collect();
    p99.sort_by(f64::total_cmp);
    let clients = most(&lines, "clients");
    let sent = sum("sent") / (steady.len().max(1) as f64) / 1000.0;
    let mut out = format!(
        "{clients} clients, {} s: a frame's work {:.1} ms in the mean, {:.1} ms for 99 % of a \
         second's (median), {:.0} ms at worst; {:.1} % late (over 33 ms); at worst {:.0} ms while \
         they joined; {sent:.0} KB/s sent, {:.1} a client\n",
        steady.len(),
        mean_work(steady),
        p99.get(p99.len() / 2).copied().unwrap_or(0.0),
        most(steady, "worst"),
        100.0 * sum("late") / frames,
        most(&lines[..from.min(lines.len())], "worst"),
        sent / clients.max(1.0),
    );
    // Who has waited: the slow lines each, then the lines cut without a
    // goodbye until the server gives them up, then the worst of the others.
    // Only those are players who are behind.
    let rows = lines.iter().flat_map(|l| {
        let time = figure(l, "t");
        behind(l).into_iter().map(move |row| {
            let cut = of_a_cut(cuts, row.0, time, row.2);
            (row, cut)
        })
    });
    let rows: Vec<((u32, f64, f64), bool)> = rows.collect();
    let worst = |of: &dyn Fn(u32, bool) -> bool| {
        let rows = rows.iter().filter(|((slot, ..), cut)| of(*slot, *cut));
        rows.fold((0, 0.0_f64, 0.0_f64), |(n, bytes, time), (row, _)| {
            (n + 1, bytes.max(row.1), time.max(row.2))
        })
    };
    for &(slot, rate) in slow {
        let (seconds, bytes, time) = worst(&|s, _| s == slot);
        let _ = writeln!(
            out,
            "a line of {rate} bytes a second: behind by more than 1 s in {seconds} of {} s, at \
             worst {time:.1} s and {:.0} KB",
            lines.len(),
            bytes / 1000.0
        );
    }
    let slowed = |s: u32| slow.iter().any(|(slot, _)| *slot == s);
    let (_, bytes, _) = worst(&|s, cut| cut && !slowed(s));
    let kept = kept(cuts, &lines);
    let _ = writeln!(
        out,
        "{} lines cut without a goodbye, no players any more: the server kept them for {:.1} s in \
         the middle, {:.1} s at worst, with {:.0} KB waiting at worst",
        cuts.len(),
        kept.get(kept.len() / 2).copied().unwrap_or(0.0),
        kept.last().copied().unwrap_or(0.0),
        bytes / 1000.0
    );
    let (seconds, bytes, time) = worst(&|s, cut| !cut && !slowed(s));
    let _ = writeln!(
        out,
        "the other lines, all of them alive: {seconds} client seconds behind by more than 1 s, at \
         worst {time:.1} s and {:.0} KB",
        bytes / 1000.0
    );
    // An id a player's leaving does not give back is lost (PT313): then more
    // are in use with every login, with as many players as before.
    let ids = |line: Option<&&str>| {
        line.map_or((0.0, 0.0), |l| (figure(l, "vibes"), figure(l, "players")))
    };
    let (first, last) = (ids(steady.first()), ids(steady.last()));
    let _ = writeln!(
        out,
        "the vibe ids, of 4096: {} in use with {} players once all had launched, {} with {} \
         players at the end, {} at most",
        first.0,
        first.1,
        last.0,
        last.1,
        most(&lines, "vibes")
    );
    (out, time)
}

#[test]
fn the_summary_reads_the_record() {
    let line = |t: f64, mean: f64, behind: &str| {
        let vibes = 2.0 * t - 30.0;
        format!(
            "{{\"rec\":\"load\",\"t\":{t:.1},\"frames\":10,\"late\":1,\"mean\":{mean},\"p99\":40.0,\
             \"worst\":50.0,\"clients\":4,\"waited\":2.0,\"behind\":[{behind}],\
             \"saturation\":0.0,\"sent\":8000,\"players\":4,\"vibes\":{vibes}}}\n"
        )
    };
    let record = [
        line(20.0, 99.0, ""),
        line(21.0, 10.0, "[2,4000,2.3],[5,7000,9.0]"),
        line(
            22.0,
            20.0,
            "[2,9000,3.5],[4,500,1.2],[5,8000,10.0],[6,100,4.0]",
        ),
    ];
    let (text, living) = summary(
        &record.concat(),
        1,
        3,
        &[(2, 1500)],
        // Slot 4's line was cut long ago and is another player's now, and
        // slot 6 was behind before its line was cut.
        &[(4, 2.0), (5, 8.0), (6, 20.0)],
    );
    assert_eq!(
        text,
        "4 clients, 2 s: a frame's work 15.0 ms in the mean, 40.0 ms for 99 % of a second's \
         (median), 50 ms at worst; 10.0 % late (over 33 ms); at worst 50 ms while they joined; 8 \
         KB/s sent, 2.0 a client\na line of 1500 bytes a second: behind by more than 1 s in 2 of \
         3 s, at worst 3.5 s and 9 KB\n3 lines cut without a goodbye, no players any more: the \
         server kept them for 14.0 s in the middle, 14.0 s at worst, with 8 KB waiting at worst\nthe other lines, all of \
         them alive: 2 client seconds behind by more than 1 s, at worst 4.0 s and 0 KB\nthe vibe \
         ids, of 4096: 12 in use with 4 players once all had launched, 14 with 4 players at the \
         end, 14 at most\n"
    );
    assert!((living - 4.0).abs() < 1e-9);
    let text = record.concat();
    let mean = mean_work(&text.lines().skip(1).collect::<Vec<_>>());
    assert_eq!(
        machine("before", [6.0, 10.0], mean),
        "the machine before: a tick of the fixed flight 6.00 ms, the fixed look-ups 10.00 ms; the \
         mean is 2.50 and 1.50 times that\n"
    );
}

/// A pilot whose thread comes late tells the server no more often: a busy
/// machine must not make its own load.
#[test]
fn a_late_pilot_sends_no_more_updates() {
    let updates = |tick: f32| {
        let at = |time: f32| {
            let turn = time * SPEED / 200.0;
            [200.0 * turn.cos(), 0.0, 200.0 * turn.sin()]
        };
        let mut way = Way::new(at(0.0), 0.0);
        let steps = (100.0 / tick) as u32;
        let told = (1..=steps).filter(|&i| {
            let time = i as f32 * tick;
            way.go(at(time), time)
        });
        told.count()
    };
    let calm = updates(0.05);
    assert!((200..350).contains(&calm), "{calm} in 100 s");
    for tick in [0.055, 0.0625, 0.075, 0.1, 0.15, 0.25] {
        let late = updates(tick);
        println!("steps of {tick} s: {late} updates, {calm} on time");
        assert!(late < calm * 5 / 4, "{late} with steps of {tick} s");
    }
}

#[test]
fn the_memory_line_tells_the_rise() {
    const MIB: u64 = 1024 * 1024;
    // An hour: 100 MiB in the first ten minutes, then 0.5 MiB a minute.
    let grown = |t: u64| 100 * MIB * t.min(600) / 600 + MIB * t.saturating_sub(600) / 120;
    let seconds: Vec<(f32, u64)> = (0..3600)
        .map(|t| (50.0 + t as f32, 300 * MIB + grown(t)))
        .collect();
    assert_eq!(
        memory(&seconds).expect("figures").to_string(),
        "the server's private memory: 425 MiB at most, +0.50 MiB a minute over the last 50 \
         minutes\n"
    );
    assert!(memory(&[]).is_none());
    let (set, private) = memory_of(std::process::id()).expect("its own memory");
    assert!(set > MIB && private > MIB);
}

#[test]
fn a_long_run_is_told_in_parts() {
    // 25 minutes, the server slower and bigger from the tenth on.
    let slow = |t: usize| if t < 600 { 1.0 } else { 2.0 };
    let record: Vec<String> = (0..1500)
        .map(|t| {
            format!(
                "{{\"frames\":10,\"late\":{},\"mean\":{},\"sent\":8000,\"ships\":40,\"players\":8,\"vibes\":20}}",
                slow(t) - 1.0,
                10.0 * slow(t)
            )
        })
        .collect();
    let lines: Vec<&str> = record.iter().map(String::as_str).collect();
    let beats: Vec<(f32, f64)> = (0..1500).map(|t| (t as f32, 6.0 * slow(t))).collect();
    let memory: Vec<(f32, u64)> = (0..1500)
        .map(|t| (t as f32, (100 << 20) * slow(t) as u64))
        .collect();
    assert_eq!(
        parts(&lines, &beats, &memory),
        "minutes 0 to 10: 10.0 ms in the mean, 0.0 % late, 8 KB/s, 40 ships; the fixed look-ups \
         6.00 ms; 100 MiB, 20 vibe ids and 8 players at the end\nminutes 10 to 20: 20.0 ms in the mean, 10.0 % late, 8 KB/s, \
         40 ships; the fixed look-ups 12.00 ms; 200 MiB, 20 vibe ids and 8 players at the end\nminutes 20 to 25: 20.0 ms in \
         the mean, 10.0 % late, 8 KB/s, 40 ships; the fixed look-ups 12.00 ms; 200 MiB, 20 vibe \
         ids and 8 players at the end\n"
    );
    assert_eq!(parts(&lines[..1199], &beats, &memory), "");
    assert_eq!(late_part(&lines, &beats), None);
}

#[test]
fn the_bounds_are_told_with_their_figures() {
    // Half an hour: the last ten minutes 1.5 times as dear on a machine that
    // got 1.25 times as slow, the first ten the dearest.
    let of = |t: usize, figures: [f64; 3]| figures[t / 600];
    let record: Vec<String> = (0..1800)
        .map(|t| format!("{{\"frames\":10,\"mean\":{}}}", of(t, [30.0, 10.0, 15.0])))
        .collect();
    let lines: Vec<&str> = record.iter().map(String::as_str).collect();
    let beats: Vec<(f32, f64)> = (0..1800)
        .map(|t| (t as f32, of(t, [4.0, 4.0, 5.0])))
        .collect();
    let late = late_part(&lines, &beats);
    assert_eq!(late, Some([1.5, 1.25]));
    let memory = Memory {
        most: 200.0,
        rise: 0.1,
        minutes: 20.0,
    };
    assert_eq!(
        bounds(4.0, late, Some(&memory), 6.0),
        "the proposed bounds, told and not judged:\nthe mean work in ticks of the fixed flight: \
         4.00, at most 5.5: would pass\nthe last ten minutes' work against minutes 10 to 20 (1.50 \
         times, the machine's own 1.25 times): 1.20, at most 1.25: would pass\nthe most memory: \
         200.00 MiB, at most 192 MiB: would fail\nthe memory's rise after the first ten minutes: \
         0.10 MiB a minute, at most 0.25 MiB a minute: would pass\nthe longest a living line was \
         behind: 6.00 s, at most 5 s: would fail\n"
    );
    let short = bounds(4.0, None, Some(&memory), 0.0);
    assert!(!short.contains("ten minutes"), "{short}");
}

#[test]
fn the_beats_show_the_slow_minute() {
    let seconds: Vec<(f32, f64)> = (0..300)
        .map(|t| (t as f32, if (120..180).contains(&t) { 9.0 } else { 6.0 }))
        .collect();
    assert_eq!(
        beats(&seconds),
        "the machine meanwhile, once a second: the fixed look-ups 6.00 ms in the middle, 9.00 ms \
         in the mean of the slowest minute, from 120 s on\n"
    );
    assert_eq!(beats(&[]), "");
    assert!(yardstick::Beat::new().ms() > 0.0);
}

#[test]
fn the_server_carries_its_pilots() {
    let Some(root) = data_root("the load run") else {
        return;
    };
    let settings = Settings::read();
    let slots = settings.pilots + settings.spare;
    assert!((1..=128).contains(&slots), "{slots} slots");
    let folder = settings.folder.clone();
    let dir = folder.unwrap_or_else(|| fresh_dir("load"));
    std::fs::create_dir_all(&dir).expect("the output's folder");
    let user = dir.join("user");
    let _ = std::fs::remove_dir_all(&user);

    // Before the server runs, on a machine at rest.
    let measure = || {
        step("the machine's yardstick");
        [yardstick::flight_ms(&root, &dir), yardstick::plain_ms()]
    };
    let before = settings.folder.is_some().then(measure);

    step("the server starts");
    let options = format!(
        "max_players = {slots}\nallow_pvp = true\n[log]\nload = {}\nerror_log = {}\n",
        toml_string(&dir.join("server_load.jsonl")),
        toml_string(&dir.join("server_errors.log")),
    );
    let mut server = start_server(&dir, &options);
    let (address, fingerprint) = server.ready();
    // The data's own errors, which every start reports.
    let known = errors_in(&dir).len();
    let ready = format!(
        "{{\"address\":\"{address}\",\"fingerprint\":\"{fingerprint}\",\"server\":{},\"driver\":{}}}\n",
        server.child.id(),
        std::process::id()
    );
    // Under another name first: a reader never sees half of it.
    std::fs::write(dir.join("server.json.new"), ready).expect("server.json");
    std::fs::rename(dir.join("server.json.new"), dir.join("server.json")).expect("server.json");

    let shared = Arc::new(Shared {
        address,
        fingerprint,
        seed: settings.seed,
        start: Instant::now(),
        stop: AtomicBool::new(false),
        gate: Mutex::new(()),
        ships: Mutex::new(vec![(0, [0.0; 3]); settings.pilots]),
        doors: Mutex::new(Vec::new()),
        root: root.clone(),
        tally: Tally::default(),
        launches: Mutex::new(Vec::new()),
        turns: Mutex::new(Vec::new()),
        slow: Mutex::new(Vec::new()),
        cuts: Mutex::new(Vec::new()),
    });
    step("the pilots join and fly");
    let joined = Arc::new(AtomicU32::new(0));
    let threads: Vec<_> = (0..settings.pilots)
        .map(|index| {
            let (shared, joined) = (Arc::clone(&shared), Arc::clone(&joined));
            let last = settings.pilots - 1 - index;
            let slow = settings.slow.get(last).copied().unwrap_or(0);
            std::thread::spawn(move || {
                let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let mut flyer = {
                        let _turn = lock(&shared.gate);
                        if shared.stop.load(Ordering::Relaxed) {
                            return;
                        }
                        Flyer::join(&shared, index, slow)
                    };
                    joined.fetch_add(1, Ordering::Relaxed);
                    flyer.run();
                    leave(&mut flyer.pilot);
                }));
                if done.is_err() {
                    shared.tally.failed.fetch_add(1, Ordering::Relaxed);
                }
                done.is_ok()
            })
        })
        .collect();

    let mut record = std::fs::File::create(dir.join("pilots.jsonl")).expect("pilots.jsonl");
    let (mut full, mut seen, mut ended) = (None, 0, None);
    let recorded = || std::fs::read_to_string(dir.join("server_load.jsonl")).expect("the record");
    let (mut steady, mut ramp) = (0, 0.0);
    let (beat, mut machine_beats) = (yardstick::Beat::new(), Vec::new());
    let mut server_memory = Vec::new();
    loop {
        std::thread::sleep(Duration::from_secs(1));
        let there = joined.load(Ordering::Relaxed) as usize;
        let updates = shared.tally.updates.load(Ordering::Relaxed);
        let mut line = pilots_line(&shared, there, updates, &mut seen);
        let ms = beat.ms();
        line.pop();
        let _ = write!(line, ",\"beat\":{ms:.2}}}");
        machine_beats.push((shared.time(), ms));
        if let Some((set, private)) = memory_of(server.child.id()) {
            line.pop();
            let _ = write!(
                line,
                ",\"server_working_set\":{set},\"server_private\":{private}}}"
            );
            if full.is_some() {
                server_memory.push((shared.time(), private));
            }
        }
        writeln!(record, "{line}").expect("pilots.jsonl");
        let failed = shared.tally.failed.load(Ordering::Relaxed);
        if there + failed as usize >= settings.pilots && full.is_none() {
            println!("the last pilot launched after {:.1} s", shared.time());
            full = Some(Instant::now());
            // The second in progress still holds the last pilot's launch.
            steady = recorded().lines().count() + 1;
            ramp = shared.time();
            if settings.spare == 0 && failed == 0 && shared.tally.away.load(Ordering::Relaxed) == 0
            {
                one_too_many(&shared);
            }
        }
        if let Some(status) = server.child.try_wait().expect("the server's state") {
            ended = Some(status);
            break;
        }
        let long = full.is_some_and(|f| f.elapsed() >= Duration::from_secs(settings.seconds));
        if long || dir.join("stop").exists() {
            break;
        }
    }
    println!("{}", pilots_line(&shared, 0, 0, &mut 0));
    let record = recorded();
    let cores = std::thread::available_parallelism().map_or(0, usize::from);
    let cuts = lock(&shared.cuts).clone();
    let (run, living) = summary(
        &record,
        steady,
        record.lines().count(),
        &lock(&shared.slow),
        &cuts,
    );
    let mut text = format!(
        "{cores} cores, shared by the server and the pilots; the last pilot launched after \
         {ramp:.0} s\n{run}"
    );
    let memory = memory(&server_memory);
    text += &memory.as_ref().map(Memory::to_string).unwrap_or_default();
    text += &beats(&machine_beats);
    let steady_beats = machine_beats.partition_point(|b| b.0 < ramp);
    let flown: Vec<&str> = record.lines().skip(steady).collect();
    text += &parts(&flown, &machine_beats[steady_beats..], &server_memory);
    let late = late_part(&flown, &machine_beats[steady_beats..]);
    print!("{text}");
    std::fs::write(dir.join("summary.txt"), &text).expect("summary.txt");
    // Which waits of the record are of lines the driver cut.
    let cut_rows: String = cuts
        .iter()
        .map(|(slot, at)| format!("{{\"rec\":\"cut\",\"t\":{at:.1},\"slot\":{slot}}}\n"))
        .collect();
    std::fs::write(dir.join("cuts.jsonl"), cut_rows).expect("cuts.jsonl");

    step("the pilots leave and the server stops");
    shared.stop.store(true, Ordering::Relaxed);
    let good = threads
        .into_iter()
        .map(|t| t.join().unwrap_or(false))
        .filter(|&good| good)
        .count();
    if ended.is_none() {
        server.quit();
    }
    if let Some(before) = before {
        // Once more at rest: a shared machine can change its speed in an
        // hour.
        let after = measure();
        let mean = mean_work(&flown);
        let lines = machine("before", before, mean)
            + &machine("after", after, mean)
            + &bounds(mean / before[0], late, memory.as_ref(), living);
        print!("{lines}");
        text += &lines;
        std::fs::write(dir.join("summary.txt"), text).expect("summary.txt");
    }
    std::fs::write(dir.join("server.log"), server.log.join("\n")).expect("server.log");
    for (what, times) in [
        ("launches, from the request", &shared.launches),
        ("docks, waiting for their turn", &shared.turns),
    ] {
        let mut times = lock(times).clone();
        times.sort_by(f64::total_cmp);
        if let (Some(worst), Some(middle)) = (times.last(), times.get(times.len() / 2)) {
            let n = times.len();
            println!("{n} {what}: {middle:.2} s in the middle, {worst:.2} s at worst");
        }
    }
    assert!(ended.is_none(), "the server ended: {ended:?}");
    assert_eq!(good, settings.pilots, "pilots that ended well");
    let errors = errors_in(&dir).split_off(known);
    assert!(errors.is_empty(), "the server's errors: {errors:#?}");
    saves_can_be_read(&user, settings.pilots);
    if settings.folder.is_none() {
        let _ = std::fs::remove_dir_all(&dir);
    }
}
