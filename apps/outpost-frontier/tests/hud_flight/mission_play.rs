//! The story missions played from their start to their end in the whole
//! client, by a hand that does what a player does.
//!
//! The client is the real one (menu, load, rooms, talks, launches, lanes,
//! gates, landings) over the in-process server, frame by frame at a
//! thirtieth of a second, so every answer the mission gets (a line's end, a
//! scene's end, an offer's answer, a landing) comes from the client and in
//! its time. The hand reads the mission's active triggers and does the next
//! thing one of them waits for:
//!
//! - through the client: rooms, characters, offers and pop-ups by clicks,
//!   the launch by its tab, lanes, gates and landings by selecting the
//!   object and the dock maneuver;
//! - by force, each printed as `FORCE`: the way there (the player's ship and
//!   the friends round it are put near the place) and the fights (an enemy
//!   is destroyed by the player's ship). The player's ship cannot be shot
//!   down.
//!
//! Triggers that only lead to `FAIL` are left alone.
//!
//! A mission is over when its success is there and the story has gone on to
//! the next one. Then each save the server has written on the way is loaded
//! once, and has to come up in the mission it was written in.
//!
//! The tests are long, so they are run by hand, a mission or all of them:
//!
//! ```text
//! CARGO_PROFILE_TEST_OPT_LEVEL=2 CARGO_PROFILE_DEV_OPT_LEVEL=2 \
//!   cargo test -p outpost-frontier --test hud_flight mission_07_is -- --ignored --nocapture
//! ```
//!
//! For a look at one: `RT_FAST` leaves the loads of the saves out,
//! `RT_FRAMES=<n>` is the budget, `RT_TRACE` and `RT_COMMS` print more,
//! `RT_SAVES=<folder>` keeps the saves, `RT_LOAD=<save>` begins with one,
//! `RT_KILL=<frames>` is the time for an enemy, `RT_SKIP` cancels every scene
//! that lets itself be, and `RT_HASTE` is a player who listens to nobody: on
//! the way at once, deaf to the reminders. `NAG` and `STALE` lines are about
//! those (see `reminders`), `MINE` and `MINES` about who drops mines (PT332).

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

use game_logic::content::Instance;
use game_logic::content::mission::MissionScript;
use game_logic::content::mission::action::Action;
use game_logic::content::mission::condition::{Condition, MsnResponse};
use game_logic::content::mission::nags;
use game_logic::content::mission::runtime;
use game_logic::server::Cx;
use neuron_core::math::{Matrix, Vector};
use outpost_frontier::local_server::LocalSession;

use super::*;

/// The mission log's marker among the triggers tried.
const MARKER: u32 = 1;
/// A nag's place among them.
const NAG: u32 = 2;

const ID_MASK: u32 = 0x3fff_ffff;

/// A run that changes nothing for so long is stuck.
const STUCK_FRAMES: u32 = 9000;

pub(super) fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(neuron_core::hash::c_str(bytes)).into_owned()
}

/// What the client side of the hand is to do.
#[derive(Clone, Debug, PartialEq)]
enum Goal {
    /// Into the room of the base the player is at.
    Room(u32),
    /// Out of the base.
    Launch,
    /// Talk: the offer accepted (or not) when it is up, else the characters
    /// of the room clicked in turn.
    Talk { accept: bool },
    /// A pop-up's button.
    PopUp(u32),
    /// The dock maneuver at the object.
    Dock(u32),
    /// The formation maneuver with the ship.
    Join(u32),
    /// Free flight.
    Free,
    /// The guns at the object for a while.
    Shoot(u32),
    /// The tractor beam at the loot.
    Loot(u32),
}

/// A save the server wrote during the run, with the mission of the moment.
struct Save {
    frame: u32,
    name: String,
    bytes: Vec<u8>,
    mission: String,
    active: Vec<String>,
}

/// The hand, shared by the server's side ([`serve`], in the server's pump)
/// and the client's ([`Hand::client`], after the frame).
#[derive(Default)]
struct Hand {
    /// The last list of scenes written (`RT_COMMS`).
    scenes: String,
    frame: u32,
    /// The mission's name and its active triggers at the last look.
    mission: String,
    active: BTreeSet<u32>,
    /// When they last changed, and when the hand last did something.
    changed: u32,
    acted: u32,
    /// The last thing was a dock, which takes its time.
    docking: bool,
    /// The trigger it was for.
    doing: u32,
    /// The ring's trigger the player is before.
    through: Option<u32>,
    /// How often each trigger was tried.
    tries: BTreeMap<u32, u32>,
    goal: Option<Goal>,
    /// The room the client is in.
    room: u32,
    /// The client's script is busy until this frame.
    busy: u32,
    talked: u32,
    /// The run's name.
    name: &'static str,
    /// [`Play::listens`].
    listens: bool,
    /// [`Play::after`].
    after: &'static [(&'static str, &'static str)],
    /// The hand plays; else it only looks.
    plays: bool,
    /// The names of the triggers of the mission at the last look.
    nicknames: BTreeMap<u32, String>,
    succeeded: u32,
    failed: u32,
    saves: Vec<Save>,
    /// What is there when nothing has changed for long.
    stuck: Option<String>,
    /// Story's own state at the last look.
    story: String,
    /// The mission's own reason for a failure (its mad lib).
    fail: u32,
    /// The way the party is on.
    cruise: Option<Cruise>,
    /// A friend the way leads to, which stays where it is.
    stays: u32,
    /// The reminders nothing can switch off any more.
    stale: BTreeSet<u32>,
    /// The calls each reminder has left.
    spoken: BTreeMap<u32, i32>,
    /// The nags followed, and when.
    nags: BTreeMap<u32, u32>,
    /// When the player last had a line on the comm, or one to come.
    talked_at: u32,
    /// The system each nag was first seen in: one that outlives a jump
    /// means a place there.
    nag_homes: BTreeMap<u32, u32>,
    /// When an enemy was last destroyed.
    killed: u32,
    /// The mission's ships, and the player's, at the last look.
    ships: BTreeMap<u32, String>,
    own: Option<u32>,
    /// Each mine seen, with who dropped it, and how many each has.
    mines: BTreeSet<u32>,
    droppers: BTreeMap<String, u32>,
    /// The nags that count, by their failure's text, with what is left.
    warned: Vec<(u32, i32)>,
    /// The missions the story was in, with the frames they began at.
    missions: Vec<(u32, String)>,
}

thread_local! {
    static HAND: RefCell<Hand> = RefCell::default();
}

impl Hand {
    fn say(&mut self, line: impl AsRef<str>) {
        let line = format!("{:>6} {}", self.frame, line.as_ref());
        println!("{line}");
    }

    /// The active triggers' names.
    fn names(&self) -> Vec<String> {
        self.active
            .iter()
            .map(|id| self.nicknames.get(id).cloned().unwrap_or_default())
            .collect()
    }
}

/// The local server with the hand in its pump.
struct PlayedSession(LocalSession);

impl Session for PlayedSession {
    fn world(&mut self) -> &mut game_sim::object::World {
        self.0.world()
    }
    fn world_ref(&self) -> &game_sim::object::World {
        self.0.world_ref()
    }
    fn update(&mut self) {
        self.0.update();
        HAND.with_borrow_mut(|hand| serve(hand, &mut self.0.host().cx()));
    }
    fn elapse_time(&mut self, dt: f32) {
        self.0.elapse_time(dt);
    }
    fn single_player(&self) -> bool {
        self.0.single_player()
    }
    fn serve_world_requests(&mut self) {
        self.0.serve_world_requests();
    }
    fn set_single_precision(&mut self, single: bool) {
        self.0.set_single_precision(single);
    }
    fn start_mission_trace(&mut self) {
        self.0.start_mission_trace();
    }
    fn take_mission_trace(&mut self, frame: u32) -> Vec<String> {
        self.0.take_mission_trace(frame)
    }
}

/// Where a trigger leads.
struct Ways {
    /// Those that lead to a `SUCCEED`.
    succeed: BTreeSet<u32>,
    /// Those a `FAIL` follows from.
    fail: BTreeSet<u32>,
}

fn ways(s: &MissionScript) -> Ways {
    let state = |id: u32, wanted: i32| {
        s.triggers[&id]
            .actions
            .iter()
            .any(|a| matches!(a, Action::ChangeState(c) if c.state == wanted))
    };
    let back = |ends: Vec<u32>| {
        let mut steps: BTreeMap<u32, u32> = ends.iter().map(|&id| (id, 0)).collect();
        let mut next: VecDeque<u32> = ends.into();
        while let Some(to) = next.pop_front() {
            let step = steps[&to] + 1;
            for (&from, t) in &s.triggers {
                let leads = t
                    .actions
                    .iter()
                    .any(|a| matches!(a, Action::ActTrig(a) if a.target_trigger_id == to));
                if leads && !steps.contains_key(&from) {
                    steps.insert(from, step);
                    next.push_back(from);
                }
            }
        }
        steps
    };
    let ends = |wanted| {
        s.triggers
            .keys()
            .copied()
            .filter(move |&id| state(id, wanted))
    };
    let succeed = back(ends(1).collect());
    let fail = back(ends(0).collect())
        .into_keys()
        .filter(|id| !succeed.contains_key(id))
        .collect();
    Ways {
        succeed: succeed.into_keys().collect(),
        fail,
    }
}

pub(super) fn length(v: Vector) -> f32 {
    v.x.hypot(v.y).hypot(v.z)
}

pub(super) fn minus(a: Vector, b: Vector) -> Vector {
    Vector::new(a.x - b.x, a.y - b.y, a.z - b.z)
}

/// `at + dir * k`.
fn along(at: Vector, dir: Vector, k: f32) -> Vector {
    Vector::new(at.x + dir.x * k, at.y + dir.y * k, at.z + dir.z * k)
}

/// The orientation of a ship at `from` that looks at `to`.
fn looking(from: Vector, to: Vector) -> Matrix {
    let d = minus(from, to);
    let l = length(d);
    if l < 1.0 {
        return Matrix::IDENTITY;
    }
    let z = along(Vector::ZERO, d, 1.0 / l);
    let up = if z.y.abs() > 0.95 {
        Vector::new(1.0, 0.0, 0.0)
    } else {
        Vector::new(0.0, 1.0, 0.0)
    };
    let cross = |a: Vector, b: Vector| {
        Vector::new(
            a.y * b.z - a.z * b.y,
            a.z * b.x - a.x * b.z,
            a.x * b.y - a.y * b.x,
        )
    };
    let x = cross(up, z);
    let x = along(Vector::ZERO, x, 1.0 / length(x));
    let y = cross(z, x);
    let mut m = Matrix::IDENTITY;
    for (row, (a, b, c)) in [(x.x, y.x, z.x), (x.y, y.y, z.y), (x.z, y.z, z.z)]
        .into_iter()
        .enumerate()
    {
        m.m[row] = [a, b, c];
    }
    m
}

/// The story mission's controller.
fn story_mission(cx: &Cx<'_>) -> Option<neuron_server::controller::ControllerId> {
    cx.logic
        .content
        .instances
        .iter()
        .find_map(|(&id, i)| matches!(i, Instance::Mission(s) if s.story.0 != 0).then_some(id))
}

/// The player's ship: its id, system and place.
pub(super) fn own_ship(cx: &Cx<'_>) -> Option<(u32, u32, Vector)> {
    let id = cx.logic.players.get(1)?.ship_object_id;
    let h = (id != 0).then(|| cx.world.find(id)).flatten()?;
    let o = cx.world.get(h)?;
    (!o.dead).then(|| (id, o.simple.system.unwrap_or(0), o.engine.position))
}

pub(super) fn place(cx: &Cx<'_>, id: u32) -> Option<(u32, Vector)> {
    let o = cx.world.get(cx.world.find(id)?)?;
    (!o.dead).then(|| (o.simple.system.unwrap_or(0), o.engine.position))
}

/// The object's hull.
fn hull(cx: &Cx<'_>, id: u32) -> f32 {
    cx.world
        .find(id)
        .and_then(|h| cx.world.inspect(h))
        .map_or(0.0, |i| i.hit_pts)
}

/// The object's attitude towards the player, 0 without one.
fn feeling(cx: &mut Cx<'_>, id: u32) -> f32 {
    let vibe =
        |cx: &Cx<'_>, id: u32| Some(cx.world.get(cx.world.find(id)?)?.equipped.as_deref()?.vibe);
    let own = own_ship(cx).map_or(0, |o| o.0);
    let (Some(mine), Some(theirs)) = (vibe(cx, own), vibe(cx, id)) else {
        return 0.0;
    };
    game_logic::api::reputation::attitude(cx, theirs, mine).unwrap_or(0.0)
}

/// Whether the object likes the player well.
fn friendly(cx: &mut Cx<'_>, id: u32) -> bool {
    feeling(cx, id) > 0.3
}

/// The player's friends of the mission within 8 km.
fn friends(cx: &mut Cx<'_>, s: &MissionScript) -> Vec<u32> {
    let Some((own, system, at)) = own_ship(cx) else {
        return Vec::new();
    };
    let vibe = |cx: &Cx<'_>, id: u32| {
        let o = cx.world.get(cx.world.find(id)?)?;
        Some(o.equipped.as_deref()?.vibe)
    };
    let mine = vibe(cx, own).unwrap_or(0);
    let mut out = Vec::new();
    for &id in s.object.npc_objects.keys() {
        let near =
            place(cx, id).is_some_and(|(sys, p)| sys == system && length(minus(p, at)) < 8000.0);
        if near
            && let Some(theirs) = vibe(cx, id)
            && game_logic::api::reputation::attitude(cx, theirs, mine).is_ok_and(|a| a > 0.3)
        {
            out.push(id);
        }
    }
    out
}

/// The player and the friends round it put `range` before `to`, on the side
/// they come from (or on `from`'s).
fn go(
    hand: &mut Hand,
    cx: &mut Cx<'_>,
    s: &MissionScript,
    to: Vector,
    range: f32,
    from: Option<Vector>,
) {
    let Some((own, system, at)) = own_ship(cx) else {
        return;
    };
    // Held by the mission in a formation or on a way of its own.
    let held = cx
        .world
        .find(own)
        .and_then(|h| cx.world.behavior_manager(h))
        .is_some_and(|m| m.state.lock);
    if held && haste() {
        return;
    }
    let d = minus(from.unwrap_or(at), to);
    let l = length(d);
    let dir = if l < 1.0 {
        Vector::new(0.0, 0.0, 1.0)
    } else {
        along(Vector::ZERO, d, 1.0 / l)
    };
    let new = along(to, dir, range);
    let shift = minus(new, at);
    let far = length(shift);
    if far < 100.0 {
        return;
    }
    hand.say(format!(
        "FORCE {far:.0} m to ({:.0}, {:.0}, {:.0})",
        new.x, new.y, new.z
    ));
    hand.cruise = Some(Cruise {
        place: new,
        facing: to,
        system,
        next: hand.frame,
    });
    // A friend the player flies to waits there.
    hand.stays = friends(cx, s)
        .into_iter()
        .find(|&id| place(cx, id).is_some_and(|p| p.0 == system && length(minus(p.1, to)) < 1.0))
        .unwrap_or(0);
}

/// A long way in legs of 3 km, as fast as a ship cruises (300 m/s; twice
/// that far from the place), so that what lies on the way comes one after
/// the other and the talks have their time.
#[derive(Clone, Copy, Debug)]
struct Cruise {
    place: Vector,
    facing: Vector,
    system: u32,
    /// The next leg's frame.
    next: u32,
}

const LEG: f32 = 3000.0;

/// The frames from one enemy to the next.
fn pace() -> u32 {
    let set = std::env::var("RT_KILL").ok().and_then(|v| v.parse().ok());
    set.unwrap_or(200)
}

/// `RT_HASTE`.
fn haste() -> bool {
    std::env::var_os("RT_HASTE").is_some()
}

/// The cruise's next leg when its time has come: the player and the friends
/// round it are put further on their way.
fn cruise(hand: &mut Hand, cx: &mut Cx<'_>, s: &MissionScript) {
    let Some(way) = hand.cruise else { return };
    let Some((own, _, at)) = own_ship(cx).filter(|o| o.1 == way.system) else {
        hand.cruise = None;
        return;
    };
    hand.changed = hand.changed.max(hand.frame.saturating_sub(60));
    hand.acted = hand.frame;
    if hand.frame < way.next {
        return;
    }
    let left = minus(way.place, at);
    let far = length(left);
    let last = far <= LEG * 1.2;
    let shift = if last {
        left
    } else {
        along(Vector::ZERO, left, LEG / far)
    };
    let pause = if far > 20_000.0 { 90 } else { 300 };
    hand.cruise = (!last).then_some(Cruise {
        next: hand.frame + pause,
        ..way
    });
    let new = along(at, shift, 1.0);
    let facing = looking(new, way.facing);
    for id in friends(cx, s) {
        if id != hand.stays
            && let Some(h) = cx.world.find(id)
            && let Some(p) = cx.world.get(h).map(|o| o.engine.position)
        {
            cx.world.beam_object(h, along(p, shift, 1.0), facing);
        }
    }
    if let Some(h) = cx.world.find(own) {
        cx.world.beam_object(h, new, facing);
    }
}

/// `Act_PlayerCanDock`'s answer for an object.
fn may_dock(cx: &Cx<'_>, object: u32) -> bool {
    let players = &cx.logic.content.state.players;
    players.get(&1).is_none_or(|p| p.can_dock_at(object))
}

/// The object of `system` the player docks with for `base`.
fn station(cx: &Cx<'_>, system: u32, base: u32) -> Option<u32> {
    let mut found = None;
    for h in cx.world.objects_in(system) {
        let Some(o) = cx.world.get(h) else { continue };
        if may_dock(cx, o.simple.id)
            && o.as_equipped()
                .is_some_and(|e| e.docking_point_base == base)
        {
            // A ring before its planet.
            let ring = o.simple.type_bits & 0x20 != 0;
            if found.is_none() || ring {
                found = Some(o.simple.id);
            }
        }
    }
    found
}

/// The first gate, hole or station on the way from `system` to where
/// `there` answers an object to dock with (or `true` for the system).
fn way(cx: &mut Cx<'_>, system: u32, there: &dyn Fn(&Cx<'_>, u32) -> Option<u32>) -> Option<u32> {
    // Of two doors to one system, the one the marker is at.
    let near = story_mission(cx)
        .and_then(|id| runtime::script(cx, id))
        .and_then(|s| marked(s).filter(|m| m.0 == system).map(|m| m.1))
        .or_else(|| own_ship(cx).map(|o| o.2));
    let mut seen = BTreeSet::from([system]);
    let mut next = VecDeque::from([(system, 0)]);
    while let Some((at, first)) = next.pop_front() {
        if let Some(object) = there(cx, at) {
            return Some(if first == 0 { object } else { first });
        }
        let mut links =
            game_logic::api::system::enumerate_connections(cx, at, 0).unwrap_or_default();
        if first == 0
            && let Some(near) = near
        {
            links.sort_by(|a, b| length(minus(a.pos, near)).total_cmp(&length(minus(b.pos, near))));
        }
        for c in links {
            // The doors the mission leaves open here.
            if first == 0 && !may_dock(cx, c.object_id) {
                continue;
            }
            if seen.insert(c.goto_system) {
                next.push_back((c.goto_system, if first == 0 { c.object_id } else { first }));
            }
        }
    }
    None
}

/// Whether the object is an airlock (`AIRLOCK_GATE`).
fn airlock(cx: &Cx<'_>, object: u32) -> bool {
    let o = cx.world.find(object).and_then(|h| cx.world.get(h));
    o.is_some_and(|o| o.simple.type_bits & 0x400 != 0)
}

/// To the front of an object to dock with.
/// A lane's ring from the side that leads to its neighbour `to`; without
/// one, a ring inside a lane from the side the player is on.
fn before(hand: &mut Hand, cx: &mut Cx<'_>, s: &MissionScript, object: u32, to: u32) {
    let Some(h) = cx.world.find(object) else {
        hand.say(format!("no object {object:#x} here"));
        return;
    };
    if let Some((prev, next)) = rings(cx, object).filter(|(a, b)| (a | b) & ID_MASK != 0) {
        let to_given = to & ID_MASK;
        let to = [to, next, prev]
            .into_iter()
            .find(|id| id & ID_MASK != 0)
            .unwrap_or(0);
        if let (Some((_, at)), Some((_, on)), Some((.., me))) =
            (place(cx, object), place(cx, to), own_ship(cx))
        {
            let away = minus(at, on);
            let inside = prev & ID_MASK != 0 && next & ID_MASK != 0;
            let from_me = minus(me, at);
            let side = away.x * from_me.x + away.y * from_me.y + away.z * from_me.z;
            let k = if inside && to_given == 0 && side < 0.0 {
                -1.0
            } else {
                1.0
            };
            go(hand, cx, s, at, 900.0, Some(along(at, away, k)));
            return;
        }
    }
    let (_, port, facing) = cx.world.launch_pos(h, 0);
    let m = facing.m;
    let out = Vector::new(-m[0][2], -m[1][2], -m[2][2]);
    let range = if airlock(cx, object) { 20.0 } else { 900.0 };
    go(hand, cx, s, port, range, Some(along(port, out, 1000.0)));
}

/// A lane ring's neighbours, 0 for none.
fn rings(cx: &Cx<'_>, ring: u32) -> Option<(u32, u32)> {
    match &cx.world.get(cx.world.find(ring)?)?.data {
        game_sim::object::KindData::Solar(s) => Some((s.prev_ring, s.next_ring)),
        _ => None,
    }
}

/// The ring at the lane's end that a ship enters to come to `ring`: the end
/// nearer to the player that is not the ring itself.
fn lane_end(cx: &Cx<'_>, ring: u32) -> Option<u32> {
    let (_, system, me) = own_ship(cx)?;
    let mut ends = Vec::new();
    for forward in [true, false] {
        let mut at = ring;
        for _ in 0..200 {
            let (prev, next) = rings(cx, at)?;
            let next = if forward { next } else { prev };
            if next & ID_MASK == 0 {
                break;
            }
            at = next;
        }
        if at != ring
            && let Some((sys, p)) = place(cx, at)
            && sys == system
        {
            ends.push((length(minus(p, me)), at));
        }
    }
    ends.into_iter()
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|e| e.1)
}

/// Whether the ship flies with the player (or is the player's).
fn along_with(cx: &Cx<'_>, ship: u32) -> bool {
    let Some((own, system, me)) = own_ship(cx) else {
        return false;
    };
    ship == own
        || place(cx, ship).is_some_and(|(sys, p)| sys == system && length(minus(p, me)) < 4000.0)
}

/// The mission log's marker: its system and place.
fn marked(s: &MissionScript) -> Option<(u32, Vector)> {
    let player = s.object.players.values().next()?;
    let o = player
        .objectives
        .iter()
        .find(|o| !o.hidden && o.index == 0)?;
    matches!(o.kind, 2 | 4).then(|| {
        let at = Vector::new(
            f32::from_bits(o.marker[2]),
            f32::from_bits(o.marker[3]),
            f32::from_bits(o.marker[4]),
        );
        (o.marker[0], at)
    })
}

/// Prints each call a reminder uses up (`NAG`; the fourth fails the
/// mission), and each reminder that stays on though all that switches it off
/// has run (`STALE`).
fn reminders(hand: &mut Hand, cx: &Cx<'_>, s: &MissionScript) {
    for (id, nag) in &s.nags {
        let nags::NagKind::Dist(d) = &nag.kind else {
            continue;
        };
        // What switches it off has all run already.
        let mut ends = s.triggers.values().filter(|t| {
            t.actions
                .iter()
                .any(|a| matches!(a, Action::NagOff(a) if a.nag_id == *id))
        });
        let none = ends.clone().next().is_none();
        if !none && ends.all(|t| t.state == 2) && hand.stale.insert(*id) {
            hand.say(format!("STALE {} {:#x}", d.fail_mad_lib, d.target));
        }
        let left = hand.spoken.insert(d.fail_mad_lib, d.nags_left);
        if left.is_some_and(|l| l > d.nags_left) {
            hand.say(format!(
                "NAG {} left {} of {:#x} at {:?} within {:.0}, player {:x?}",
                d.fail_mad_lib,
                d.nags_left,
                d.target,
                d.position,
                d.distance,
                own_ship(cx)
            ));
        }
    }
}

/// The place a nag is about, in the player's system: none once its object is
/// gone, when the nag is silent and its own position the origin.
fn nagged(cx: &Cx<'_>, d: &nags::NagDist) -> Option<Vector> {
    if d.target & ID_MASK == 0 {
        return Some(d.position);
    }
    let (_, here, _) = own_ship(cx)?;
    place(cx, d.target).filter(|p| p.0 == here).map(|p| p.1)
}

/// The mission's nags: where a friend tells the player to go, soon if it
/// does so in a fight too, and the places the player must not leave.
struct Nagged {
    /// The ships a trigger wants the player to stay near, with its range.
    tied: Vec<(Vector, f32)>,
    /// The gate or hole the player must not turn away from.
    into: Option<u32>,
    go: Option<(u32, Vector, f32, bool)>,
    stay: Vec<(Vector, f32)>,
}

fn nags_of(homes: &mut BTreeMap<u32, u32>, cx: &Cx<'_>, s: &MissionScript) -> Nagged {
    let mut out = Nagged {
        go: None,
        stay: Vec::new(),
        tied: Vec::new(),
        into: None,
    };
    let Some((_, here, me)) = own_ship(cx).filter(|_| !haste()) else {
        return out;
    };
    homes.retain(|id, _| s.nags.contains_key(id));
    for (&id, nag) in s.nags.iter().filter(|(_, n)| !n.done && n.system == here) {
        if *homes.entry(id).or_insert(here) != here {
            continue;
        }
        // `RT_DEAF=<text id>`: a player who does not mind that one.
        if let nags::NagKind::Dist(d) = &nag.kind
            && std::env::var("RT_DEAF").is_ok_and(|t| t == d.fail_mad_lib.to_string())
        {
            continue;
        }
        let nags::NagKind::Dist(d) = &nag.kind else {
            continue;
        };
        let Some(at) = nagged(cx, d) else { continue };
        // `Act_NagDistLeaving` of an object and hardly a distance: into it.
        if !d.leaving_area && !d.position_mode && d.distance <= 300.0 {
            out.into = Some(d.target);
        } else if d.leaving_area {
            let friend = s.object.npc_objects.contains_key(&d.target) && !d.position_mode;
            if !friend {
                out.stay.push((at, d.distance));
            }
        } else if length(minus(at, me)) > d.distance.max(1500.0) {
            out.go = Some((id, at, d.distance, d.nag_in_combat));
        }
    }
    // The same by triggers: the player too far from a ship.
    let own = own_ship(cx).map_or(0, |o| o.0);
    for id in &s.active_triggers {
        let Some(Condition::DistShip(c)) = s.triggers.get(id).and_then(|t| t.condition.as_ref())
        else {
            continue;
        };
        let [a, b] = [&c.object_a, &c.object_b].map(|l| runtime::label_object_id(cx, s, l));
        if c.inside || !s.object.npc_objects.contains_key(&b) || a != own {
            continue;
        }
        if let Some((_, at)) = place(cx, b).filter(|p| p.0 == here) {
            out.tied.push((at, c.distance_sq.sqrt()));
        }
    }
    out
}

/// Where the mission log's marker is: the object, or the place.
fn marker(cx: &mut Cx<'_>, s: &MissionScript) -> Option<Step> {
    let (_, here, me) = own_ship(cx)?;
    let player = s.object.players.values().next()?;
    let o = player
        .objectives
        .iter()
        .find(|o| !o.hidden && o.index == 0)?;
    let (system, mut at) = marked(s)?;
    if system != here {
        let door = way(cx, here, &|_, at| (at == system).then_some(0))?;
        return Some(Step::Dock(door));
    }
    if o.kind == 4 {
        let object = neuron_core::id::create_id(neuron_core::hash::c_str(&o.label));
        let base = cx
            .world
            .find(object)
            .and_then(|h| Some(cx.world.get(h)?.as_equipped()?.docking_point_base));
        let hole = game_logic::api::system::enumerate_connections(cx, here, 0)
            .is_ok_and(|links| links.iter().any(|c| c.object_id == object));
        let docks = base.is_some_and(|b| b & ID_MASK != 0)
            || rings(cx, object).is_some_and(|(a, b)| (a | b) & ID_MASK != 0);
        if hole || docks {
            return Some(Step::Dock(object));
        }
        // The object itself: some of the data's places are other ones.
        at = place(cx, object).map_or(at, |p| p.1);
    }
    (length(minus(at, me)) > 700.0).then_some(Step::Near(at, 400.0))
}

/// What to do for one condition: its class (the lower first), or nothing.
enum Step {
    /// Through the middle of a ring, along its normal.
    Through(Vector, Vector),
    /// The player within the range of the place.
    Near(Vector, f32),
    /// The party so that the friend now at the second place is within the
    /// range of the first.
    /// The object of the last number stays where it is.
    Bring(Vector, f32, Vector, u32),
    /// The player out of it.
    Away(Vector, f32),
    Kill(u32),
    /// Near an enemy, before the kill.
    Fight(u32, Box<Step>),
    Hurt(u32, f32),
    /// Into a lane at the ring, away from its neighbour (0 for none).
    Lane(u32, u32),
    Client(Goal),
    /// The object to dock with on the way to a system or base.
    Dock(u32),
}

/// A step's rank among the others, the lowest first: its class, how often
/// it was tried, how far it is, and its trigger's place in the list.
type Rank = (u32, u32, u32, usize);

/// The class of a step: what is done here first, then a launch, then a way
/// out of the system.
fn class(step: &Step, here: bool, far: u32, first: bool) -> u32 {
    match step {
        Step::Client(Goal::Join(_)) => 0,
        Step::Fight(..) if here && far > 100 => 4,
        Step::Kill(_) | Step::Fight(..) if here => 2,
        Step::Kill(_) | Step::Fight(..) => 5,
        // What the mission doesn't go on by can wait.
        Step::Near(..) if !first => 3,
        Step::Dock(_) | Step::Bring(..) if !first => 5,
        // A long way is no step on the way.
        Step::Near(..) | Step::Bring(..) if far > 100 => 3,
        Step::Client(Goal::Launch) => 3,
        Step::Dock(_) if !here => 4,
        Step::Dock(_) => 3,
        Step::Client(Goal::Shoot(_)) | Step::Hurt(..) | Step::Away(..) => 5,
        _ => 1,
    }
}

#[allow(clippy::too_many_lines)]
fn step_for(
    cx: &mut Cx<'_>,
    hand_room: u32,
    s: &MissionScript,
    c: &Condition,
) -> Option<(Step, bool)> {
    let own = own_ship(cx);
    let base = cx.logic.players.get(1).map_or(0, |p| p.current_base);
    let object = |cx: &Cx<'_>, label: &[u8]| {
        let id = runtime::label_object_id(cx, s, label);
        place(cx, id).map(|(system, at)| (id, system, at))
    };
    let launch = Some((Step::Client(Goal::Launch), true));
    let to_system = |cx: &mut Cx<'_>, system: u32| {
        let (_, here, _) = own?;
        if system & ID_MASK == 0 || system == here {
            return None;
        }
        let door = way(cx, here, &|_, at| (at == system).then_some(0))?;
        Some((Step::Dock(door), false))
    };
    let to_base = |cx: &mut Cx<'_>, wanted: u32, room: u32| {
        if base == wanted {
            return (room & ID_MASK != 0).then_some((Step::Client(Goal::Room(room)), true));
        }
        if base != 0 {
            // A scene that plays by itself here takes the player along; it
            // counts as finished once it has begun.
            let scene = s.rtc_scripts.iter().any(|r| {
                r.script.as_ref().is_some_and(|e| {
                    let along = e.relocate_location;
                    let goes = along & ID_MASK != 0 && along != hand_room;
                    e.autoplay && e.base_id == base && (!r.finished || goes)
                })
            });
            return if scene { None } else { launch_step() };
        }
        let (_, here, _) = own?;
        if let Some(door) = station(cx, here, wanted) {
            return Some((Step::Dock(door), true));
        }
        let system = cx.world.data().universe.bases.get(&wanted)?.system;
        if system == here {
            return None;
        }
        let door = way(cx, here, &|_, at| (at == system).then_some(0))?;
        Some((Step::Dock(door), false))
    };
    fn launch_step() -> Option<(Step, bool)> {
        Some((Step::Client(Goal::Launch), true))
    }
    let near = |at: Vector, range: f32, inside: bool| {
        let (_, _, me) = own?;
        let far = length(minus(me, at));
        if inside && far > range * 0.7 {
            Some((Step::Near(at, range * 0.5), true))
        } else if !inside && far < range * 1.1 {
            Some((Step::Away(at, range * 1.3), true))
        } else {
            None
        }
    };
    match c {
        Condition::BaseEnter(c) => to_base(cx, c.base_id, 0),
        Condition::LocEnter(c) => to_base(cx, c.base_id, c.location_id),
        Condition::LocExit(c) => {
            if base != c.base_id {
                return None;
            }
            // Any other room will do.
            Some((Step::Client(Goal::Room(!c.location_id)), true))
        }
        // The hand says yes; what waits for a no waits on. Both where the
        // mission's scene is.
        Condition::MsnResponse(MsnResponse { response: 0 }) | Condition::RtcDone(_) => {
            let file = match c {
                Condition::RtcDone(c) => Some(text(&c.rtc_file).to_ascii_lowercase()),
                _ => None,
            };
            let scene = s.rtc_scripts.iter().rev().find(|r| {
                !r.finished
                    && file
                        .as_ref()
                        .is_none_or(|f| text(&r.path).to_ascii_lowercase() == *f)
            });
            let at = scene
                .and_then(|r| r.script.as_ref())
                .map(|e| (e.base_id, e.location));
            match at {
                Some((b, room)) if b != base || room != hand_room => to_base(cx, b, room),
                _ if base != 0 => Some((Step::Client(Goal::Talk { accept: true }), true)),
                _ => None,
            }
        }
        Condition::PopUpDialog(c) => Some((Step::Client(Goal::PopUp(c.button_mask)), true)),
        Condition::CharSelect(c) if base == c.base_id && hand_room == c.location_id => {
            Some((Step::Client(Goal::Talk { accept: true }), true))
        }
        Condition::CharSelect(c) => to_base(cx, c.base_id, c.location_id),
        Condition::BaseExit(_)
        | Condition::PlayerLaunch(_)
        | Condition::LaunchComplete(_)
        | Condition::InSpace(_)
            if base != 0 =>
        {
            launch
        }
        Condition::SpaceEnter(c) if base == 0 => to_system(cx, c.system_id),
        Condition::SystemEnter(c) if base == 0 => to_system(cx, c.system_id),
        Condition::NpcSystemEnter(c) if base == 0 => {
            let system = c.ships.first().map_or(c.system_id, |e| e.system_id);
            to_system(cx, if system == 0 { c.system_id } else { system })
        }
        Condition::SpaceEnter(_) | Condition::SystemEnter(_) | Condition::NpcSystemEnter(_) => {
            launch
        }
        Condition::DistVec(c) => {
            let (id, system, at) = object(cx, &c.object_label)?;
            let (own, here, _) = own?;
            (system == here).then_some(())?;
            let range = c.distance_sq.sqrt();
            // A friend that has to get there.
            if id != own {
                if !c.inside || length(minus(at, c.position)) < range {
                    return None;
                }
                return friends(cx, s)
                    .contains(&id)
                    .then_some((Step::Bring(c.position, range * 0.5, at, 0), true));
            }
            near(c.position, range, c.inside)
        }
        Condition::DistShip(c) => {
            let (a, sys_a, at_a) = object(cx, &c.object_a)?;
            let (b, sys_b, at_b) = object(cx, &c.object_b)?;
            let (own, here, _) = own?;
            if sys_a != here || sys_b != here {
                return None;
            }
            let range = c.distance_sq.sqrt();
            if c.inside == (length(minus(at_a, at_b)) < range) {
                return None;
            }
            let (to, friend) = if a == own || b == own {
                (if a == own { at_b } else { at_a }, None)
            } else {
                // A friend that has to get there; two friends, or two
                // strangers, come together by themselves.
                let party = friends(cx, s);
                match (party.contains(&a), party.contains(&b)) {
                    (true, false) => (at_b, Some((at_a, b))),
                    (false, true) => (at_a, Some((at_b, a))),
                    // Two friends: the one beside the player to the other.
                    (true, true) => {
                        let me = own_ship(cx)?.2;
                        let (da, db) = (length(minus(at_a, me)), length(minus(at_b, me)));
                        if da.min(db) > 2000.0 || da.max(db) < 3000.0 {
                            return None;
                        }
                        if da < db {
                            (at_b, Some((at_a, b)))
                        } else {
                            (at_a, Some((at_b, a)))
                        }
                    }
                    _ => return None,
                }
            };
            if let Some((friend, stays)) = friend.filter(|_| c.inside) {
                return Some((Step::Bring(to, range * 0.5, friend, stays), true));
            }
            near(to, range, c.inside).or(Some((Step::Near(to, range * 0.3), true)))
        }
        Condition::DistVecLbl(c) => near(c.position, c.distance_sq.sqrt(), c.inside),
        Condition::DistCircle(c) => {
            let id = runtime::label_object_id(cx, s, &c.circle_obj);
            let at = place(cx, id).map_or(c.circle_center, |p| p.1);
            let ship = runtime::label_ship_id(cx, s, &c.object_label);
            (ship == own?.0).then_some((Step::Through(at, c.normal), true))
        }
        Condition::Destroyed(c) => {
            let ids = s.object.formation_members.get(&c.label)?.clone();
            let me = own.map(|o| o.1)?;
            // The weakest first: a battleship takes its time.
            // A neutral one only when nothing else is left.
            let mut foes = Vec::new();
            for id in ids {
                if place(cx, id).is_some_and(|p| p.0 == me) && !friendly(cx, id) {
                    foes.push((hull(cx, id), id));
                }
            }
            let (_, id) = foes.into_iter().min_by(|a, b| a.0.total_cmp(&b.0))?;
            let foe = feeling(cx, id) < -0.5;
            let (_, at) = place(cx, id)?;
            // To it, then the fight.
            Some((
                near(at, 1500.0, true)
                    .filter(|_| length(minus(at, own.map_or(at, |o| o.2))) > 3000.0)
                    .map_or(Step::Kill(id), |n| Step::Fight(id, Box::new(n.0))),
                foe,
            ))
        }
        Condition::TlEntered(c) => {
            let ship = runtime::label_ship_id(cx, s, &c.ship_label);
            let (_, here, _) = own?;
            (along_with(cx, ship) && place(cx, c.ring_a_id)?.0 == here)
                .then_some((Step::Lane(c.ring_a_id, c.ring_b_id), true))
        }
        Condition::TlExited(c) => {
            let ship = runtime::label_ship_id(cx, s, &c.ship_label);
            along_with(cx, ship).then_some(())?;
            Some((Step::Lane(lane_end(cx, c.ring_a_id)?, 0), true))
        }
        Condition::JumpInComplete(c) if base == 0 => to_system(cx, c.system_id),
        Condition::PlayerManeuver(c) => {
            let (own, here, _) = own?;
            if c.inverse {
                return Some((Step::Client(Goal::Free), true));
            }
            let (target, system, at) = object(cx, &c.target_label)?;
            if system != here || target == own {
                return None;
            }
            match c.behavior_id {
                7 => Some((Step::Lane(target, 0), true)),
                10 if near(at, 8000.0, true).is_some() => near(at, 1600.0, true),
                10 => Some((Step::Client(Goal::Join(target)), true)),
                _ => None,
            }
        }
        Condition::LootAcquired(c) => {
            let id = *s.object.formation_members.get(&c.loot_label)?.first()?;
            let (system, at) = place(cx, id)?;
            (system == own?.1).then_some(())?;
            near(at, 700.0, true).or(Some((Step::Client(Goal::Loot(id)), true)))
        }
        Condition::HealthDec(c) => {
            let (id, system, _) = object(cx, &c.object_label)?;
            (system == own?.1 && id != own?.0 && !friendly(cx, id)).then_some(())?;
            Some((Step::Hurt(id, c.health * 0.9), true))
        }
        Condition::ProjHit(c) => {
            let shooter = text(&c.shooter_label).to_ascii_lowercase();
            (shooter.is_empty() || shooter == "player").then_some(())?;
            let (id, system, at) = object(cx, &c.target_label)?;
            (system == own?.1 && id != own?.0 && !friendly(cx, id)).then_some(())?;
            near(at, 700.0, true).or(Some((Step::Client(Goal::Shoot(id)), true)))
        }
        Condition::WatchVibe(c) => {
            let (id, system, at) = object(cx, &c.object_a)?;
            (c.value < 0.0 && system == own?.1 && id != own?.0).then_some(())?;
            near(at, 700.0, true).or(Some((Step::Client(Goal::Shoot(id)), true)))
        }
        _ => None,
    }
}

/// Between two missions the story waits for the player's worth: the player
/// gets the money.
fn story_next(hand: &mut Hand, cx: &mut Cx<'_>) {
    let story = cx.logic.content.instances.values().find_map(|i| match i {
        Instance::Story(s) => Some((
            s.player,
            s.mission_num,
            s.delta_worth,
            text(&s.mission_name),
        )),
        _ => None,
    });
    let Some((player, slot, wanted, name)) = story else {
        return;
    };
    let now = format!("slot {slot} `{name}` worth {wanted}");
    if now != hand.story {
        hand.say(format!("STORY {now}"));
        hand.story = now;
    }
    if hand.plays && hand.mission.is_empty() && wanted > 0.0 && hand.frame.is_multiple_of(300) {
        let cash = game_logic::api::player::inspect_cash(cx, player).unwrap_or(0);
        let asset = game_logic::api::player::asset_value(cx, player).unwrap_or(0.0);
        #[allow(clippy::cast_possible_truncation)]
        let short = (f64::from(wanted) - f64::from(cash) - f64::from(asset)) as i32 + 1;
        if short > 0 {
            hand.say(format!("FORCE {short} credits for the next mission"));
            let _ = game_logic::api::player::adjust_cash(cx, player, short);
        }
    }
}

/// The mines in the player's system, each counted once for the ship that
/// dropped it: a ship of the mission by its name, the others together.
fn mines(hand: &mut Hand, cx: &Cx<'_>) {
    let Some((own, system, at)) = own_ship(cx) else {
        return;
    };
    for h in cx.world.objects_in(system) {
        let Some(o) = cx.world.get(h) else {
            continue;
        };
        if o.kind != game_sim::object::ObjectKind::Mine || !hand.mines.insert(o.simple.id) {
            continue;
        }
        let owner = o.as_projectile().map_or(0, |p| p.owner_id);
        let who = if owner == own {
            "the player".to_owned()
        } else {
            hand.ships
                .get(&owner)
                .cloned()
                .unwrap_or_else(|| "another ship".to_owned())
        };
        let far = length(minus(o.engine.position, at));
        if !hand.droppers.contains_key(&who) {
            hand.say(format!(
                "MINE the first of {who}, {far:.0} m from the player"
            ));
        }
        *hand.droppers.entry(who).or_default() += 1;
    }
}

/// The server's side: once a frame, after the client's messages.
fn serve(hand: &mut Hand, cx: &mut Cx<'_>) {
    if let Some((own, ..)) = own_ship(cx) {
        let _ = game_logic::api::space_obj::set_invincible(cx, own, true, false, 0.0);
    }
    let found = story_mission(cx);
    let name = found
        .and_then(|id| runtime::script(cx, id))
        .map_or_else(String::new, |s| {
            format!("{:?} slot {}", s.kind, s.campaign_slot_current)
        });
    if name != hand.mission {
        if !hand.mission.is_empty() {
            hand.say(format!("LEFT {:?}", hand.names()));
        }
        hand.say(format!("MISSION `{}` -> `{name}`", hand.mission));
        hand.missions.push((hand.frame, name.clone()));
        hand.mission = name;
        hand.active.clear();
        hand.tries.clear();
        hand.goal = None;
        hand.changed = hand.frame;
    }
    story_next(hand, cx);
    let Some(s) = found.and_then(|id| runtime::script(cx, id)).cloned() else {
        return;
    };
    if hand.nicknames.len() != s.triggers.len() {
        hand.nicknames = s
            .triggers
            .iter()
            .map(|(&id, t)| (id, text(&t.nickname)))
            .collect();
    }
    hand.fail = s.field_0x2e8;
    reminders(hand, cx, &s);
    mines(hand, cx);
    hand.warned = s
        .nags
        .values()
        .filter_map(|n| match &n.kind {
            nags::NagKind::Dist(d) if d.armed => Some((d.fail_mad_lib, d.nags_left)),
            _ => None,
        })
        .collect();
    let ships: BTreeMap<u32, String> = s
        .object
        .npc_objects
        .iter()
        .filter(|&(&id, _)| place(cx, id).is_some())
        .map(|(&id, key)| {
            let npc = cx.logic.content.state.npc_ships.get(key);
            (id, npc.map_or_else(String::new, |n| text(&n.nickname)))
        })
        .collect();
    let gone: Vec<String> = hand
        .ships
        .iter()
        .filter(|(id, _)| !ships.contains_key(id))
        .map(|(id, name)| format!("{name} {id:#x}"))
        .collect();
    if !gone.is_empty() {
        hand.say(format!("GONE {gone:?}"));
    }
    if std::env::var_os("RT_COMMS").is_some() {
        let base = cx.logic.players.get(1).map_or(0, |p| p.current_base);
        let scenes: Vec<String> = s
            .rtc_scripts
            .iter()
            .map(|r| {
                let at = r
                    .script
                    .as_ref()
                    .map(|e| (e.autoplay, e.base_id, e.location));
                format!("{} finished {} {at:?}", text(&r.path), r.finished)
            })
            .collect();
        let scenes = format!("base {base:#x} room {:#x} {scenes:?}", hand.room);
        let nags: Vec<String> = s
            .nags
            .values()
            .filter_map(|n| match &n.kind {
                nags::NagKind::Dist(d) => Some(format!(
                    "{} {:#x} at {:.0} {} leaving {} done {} system {:#x}",
                    d.fail_mad_lib,
                    d.target,
                    d.distance,
                    d.position_mode,
                    d.leaving_area,
                    n.done,
                    n.system
                )),
                _ => None,
            })
            .collect();
        let scenes = format!("{scenes} {nags:?}");
        if scenes != hand.scenes {
            hand.say(format!("SCENES {scenes}"));
            hand.scenes = scenes;
        }
    }
    let own = own_ship(cx).map(|o| o.0);
    if own != hand.own {
        hand.say(format!("SHIP {own:x?}"));
        hand.own = own;
    }
    hand.ships = ships;
    let active: BTreeSet<u32> = s.active_triggers.iter().copied().collect();
    if active != hand.active {
        let names = |ids: Vec<&u32>| -> Vec<String> {
            ids.into_iter()
                .map(|id| {
                    s.triggers
                        .get(id)
                        .map_or_else(String::new, |t| text(&t.nickname))
                })
                .collect()
        };
        let gone = names(hand.active.difference(&active).collect());
        let new = names(active.difference(&hand.active).collect());
        hand.say(format!("- {gone:?} + {new:?}"));
        hand.active = active;
        hand.changed = hand.frame;
        hand.docking &= hand.active.contains(&hand.doing);
        if !hand.active.contains(&hand.doing) {
            hand.goal = None;
        }
    }
    if hand.frame - hand.changed == STUCK_FRAMES - 10 {
        let mut out = String::new();
        for id in &s.active_triggers {
            if let Some(t) = s.triggers.get(id) {
                out += &format!("  waits `{}`: {:?}\n", text(&t.nickname), t.condition);
            }
        }
        out += &format!("  player {:x?}\n", own_ship(cx));
        for (&ship, &key) in &s.object.npc_objects {
            let name = cx
                .logic
                .content
                .state
                .npc_ships
                .get(&key)
                .map(|n| text(&n.nickname));
            out += &format!("  ship {ship:#x} {name:?} {:x?}\n", place(cx, ship));
        }
        for o in s
            .object
            .players
            .values()
            .flat_map(|p| &p.objectives)
            .filter(|o| !o.hidden)
        {
            out += &format!("  marker {o:?}\n");
        }
        hand.stuck = Some(out);
    }
    if std::env::var_os("RT_TRACE").is_some()
        && hand.frame.is_multiple_of(60)
        && let Some((own, system, at)) = own_ship(cx)
    {
        let h = cx.world.find(own).expect("the ship");
        let m = cx
            .world
            .behavior_manager(h)
            .map(|m| (m.state.behavior, m.state.directive));
        let v = length(cx.world.velocity(h));
        println!(
            "{:>6} . {system:#x} ({:.0}, {:.0}, {:.0}) {v:.0} m/s {m:?}",
            hand.frame, at.x, at.y, at.z
        );
    }
    if !hand.plays || !hand.frame.is_multiple_of(15) || hand.frame < hand.busy {
        return;
    }
    if hand.cruise.is_some() {
        cruise(hand, cx, &s);
        return;
    }
    // A lane brings the player to its end.
    let lane = runtime::player_state(cx, &s)
        .and_then(|p| p.ship.as_ref())
        .is_some_and(|ship| ship.lane_entry & ID_MASK != 0);
    if lane {
        hand.changed = hand.frame;
        hand.docking = false;
        return;
    }
    let quiet = hand.frame - hand.changed;
    let ways = ways(&s);
    // The next thing: by class, then the least tried, then the nearest.
    let mut best: Option<(Rank, u32, Step)> = None;
    let mut waits = false;
    let nagged = nags_of(&mut hand.nag_homes, cx, &s);
    let mut going = None;
    let begun = |name: &str| {
        s.triggers
            .values()
            .any(|t| text(&t.nickname) == name && t.state != 2)
    };
    for (n, &id) in s.active_triggers.iter().enumerate() {
        let name = s
            .triggers
            .get(&id)
            .map_or_else(String::new, |t| text(&t.nickname));
        let later = hand
            .after
            .iter()
            .any(|(t, until)| *t == name && begun(until));
        if ways.fail.contains(&id) || later {
            continue;
        }
        let Some(c) = s.triggers.get(&id).and_then(|t| t.condition.clone()) else {
            continue;
        };
        // A clock that only warns or fails is none to wait for.
        waits |= matches!(c, Condition::RtcDone(_))
            || matches!(c, Condition::CommComplete(_)) && hand.frame - hand.talked_at < 120
            || matches!(c, Condition::Timer(_)) && ways.succeed.contains(&id);
        let Some((step, here)) = step_for(cx, hand.room, &s, &c) else {
            continue;
        };
        let tries = hand.tries.get(&id).copied().unwrap_or(0);
        // The nearest first: a player does what is at hand.
        let me = own_ship(cx).map_or(Vector::ZERO, |o| o.2);
        let to = match &step {
            Step::Near(at, _) | Step::Away(at, _) | Step::Through(at, _) | Step::Bring(at, ..) => {
                Some(*at)
            }
            Step::Kill(id)
            | Step::Fight(id, _)
            | Step::Hurt(id, _)
            | Step::Lane(id, _)
            | Step::Dock(id) => place(cx, *id).map(|p| p.1),
            Step::Client(_) => None,
        };
        // From where it is, when the fight has gone too far from a friend.
        let away = |at: Vector| {
            let (ships, places) = (nagged.tied.iter(), nagged.stay.iter());
            let mut near = ships.chain(places.filter(|(_, r)| *r > 100.0));
            near.any(|(f, r)| length(minus(at, *f)) > r * 0.8)
        };
        let step = match step {
            Step::Fight(id, _) if to.is_some_and(away) => Step::Kill(id),
            step => step,
        };
        // Not out of the place a friend holds the player in.
        let flies = !matches!(step, Step::Dock(_) | Step::Kill(_));
        if flies
            && to.is_some_and(|to| {
                nagged
                    .stay
                    .iter()
                    .any(|(at, r)| *r > 100.0 && length(minus(to, *at)) > *r)
            })
        {
            continue;
        }
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let far = to.map_or(0, |at| length(minus(at, me)) as u32 / 100);
        let far = if hand.through == Some(id) { 0 } else { far + 1 };
        // A ring in its order, a fight to its end.
        let tries = match step {
            Step::Through(..) => 0,
            Step::Kill(_) | Step::Fight(..) => tries / 8,
            _ => tries,
        };
        let again = s.triggers[&id].repeatable && tries > 0;
        // What the mission goes on by comes first.
        let first = ways.succeed.contains(&id) || hand.after.iter().any(|(_, t)| *t == name);
        let order = if first {
            far
        } else {
            far.saturating_add(100_000)
        };
        let rank = (
            class(&step, here, far, first).max(if again { 4 } else { 0 }),
            tries,
            order,
            n,
        );
        if best.as_ref().is_none_or(|(r, ..)| rank < *r) {
            best = Some((rank, id, step));
        }
    }
    if std::env::var_os("RT_TRACE").is_some() && hand.frame.is_multiple_of(300) {
        println!(
            "{:>6} ? quiet {quiet} acted {} docking {} waits {waits} best {:?}",
            hand.frame,
            hand.acted,
            hand.docking,
            best.as_ref()
                .map(|b| (b.0, text(&s.triggers[&b.1].nickname)))
        );
    }
    // Drifted off a place to stay at: back.
    let off = own_ship(cx).and_then(|(.., me)| {
        let far =
            |k: f32| move |(at, r): &&(Vector, f32)| *r > 1000.0 && length(minus(me, *at)) > r * k;
        let stay = nagged.stay.iter().find(far(0.6));
        stay.or_else(|| nagged.tied.iter().find(far(0.8))).copied()
    });
    let held = hand
        .after
        .iter()
        .any(|(t, until)| *t == "a nag" && begun(until));
    if let Some((nag, at, range, soon)) = nagged.go.filter(|_| !held)
        && hand.nags.get(&nag).is_none_or(|at| hand.frame - at > 1500)
        && best
            .as_ref()
            .is_none_or(|b| b.0.0 >= if soon { 2 } else { 3 })
    {
        // Once: it is the way there that counts.
        going = Some(nag);
        best = Some(((2, 0, 0, 0), NAG, Step::Near(at, range * 0.5)));
    }
    if let Some((at, r)) = off {
        best = Some(((0, 0, 0, 0), NAG, Step::Near(at, r * 0.2)));
    }
    if let Some(door) = nagged.into {
        best = Some(((1, 0, 0, 0), MARKER, Step::Dock(door)));
    }
    // Nothing to do for a trigger: the marker, as a player follows it.
    let far_off = best.as_ref().is_none_or(|b| b.0.0 >= 4);
    if far_off && let Some(step) = marker(cx, &s) {
        let tries = hand.tries.get(&MARKER).copied().unwrap_or(0);
        if tries < 3 || best.is_none() {
            best = Some(((3, tries, 0, 0), MARKER, step));
        }
    }
    let Some(((class, tries, ..), id, step)) = best else {
        return;
    };
    // A player listens, and does not leave in the middle of a talk.
    let ring = matches!(step, Step::Through(..));
    let patience = match (class, waits) {
        _ if ring || off.is_some() || haste() => 0,
        (5, _) => 1800,
        (_, true) => 900,
        (_, false) => 90,
    };
    let last = match step {
        _ if hand.docking => 1800,
        Step::Through(..) => 1,
        Step::Kill(_) if hand.frame - hand.killed < pace() => return,
        Step::Kill(_) | Step::Fight(..) => 60,
        _ => 60 + tries.min(5) * 120,
    };
    if quiet < patience || hand.frame - hand.acted < last {
        return;
    }
    // In a fight the way to the next enemy is part of it.
    let step = match step {
        Step::Fight(_, way) => *way,
        step => step,
    };
    let trigger = s.triggers.get(&id).map_or_else(
        || if id == NAG { "a nag" } else { "the marker" }.into(),
        |t| text(&t.nickname),
    );
    let frame = hand.frame;
    hand.nags
        .extend(going.filter(|_| id == NAG).map(|nag| (nag, frame)));
    *hand.tries.entry(id).or_default() += 1;
    hand.acted = hand.frame;
    hand.doing = id;
    hand.docking = matches!(step, Step::Lane(..) | Step::Dock(_));
    match step {
        Step::Near(at, range) => {
            hand.say(format!("for `{trigger}`:"));
            go(hand, cx, &s, at, range, None);
        }
        Step::Bring(at, range, friend, stays) => {
            let Some((.., me)) = own_ship(cx) else { return };
            hand.say(format!("for `{trigger}`, a friend:"));
            // To the friend first.
            if length(minus(friend, me)) > 2500.0 {
                go(hand, cx, &s, friend, 500.0, None);
                return;
            }
            // The friend goes there; the player keeps its place beside it.
            let d = minus(friend, at);
            let l = length(d).max(1.0);
            let shift = minus(along(at, d, range / l), friend);
            go(hand, cx, &s, along(me, shift, 1.0), 0.0, None);
            hand.stays = stays;
        }
        Step::Away(at, range) => {
            hand.say(format!("for `{trigger}`, away:"));
            go(hand, cx, &s, at, range, None);
        }
        // Before the ring, then behind it, with the ship's place looked at in
        // between: a flight through its middle.
        Step::Through(at, n) => {
            let l = length(n).max(1e-6);
            let side = |k: f32| along(at, n, k / l);
            let Some((own, _, me)) = own_ship(cx) else {
                return;
            };
            let ahead = length(minus(me, side(-40.0))) < 30.0;
            hand.through = (!ahead).then_some(id);
            hand.say(format!(
                "FORCE for `{trigger}`: {} the ring",
                if ahead { "through" } else { "before" }
            ));
            if let Some(h) = cx.world.find(own) {
                let to = side(if ahead { 40.0 } else { -40.0 });
                cx.world.beam_object(h, to, looking(to, side(1000.0)));
            }
        }
        Step::Kill(foe) => {
            let own = own_ship(cx).map_or(0, |o| o.0);
            hand.say(format!("FORCE for `{trigger}`: {foe:#x} destroyed"));
            hand.killed = hand.frame;
            if let Some(h) = cx.world.find(foe) {
                game_logic::world::destroy_object(cx, h, 1, own);
            }
            // One more wave of a repeated one can wait.
            if !s.triggers.get(&id).is_some_and(|t| t.repeatable) {
                hand.tries.clear();
            }
        }
        Step::Fight(..) => {}
        Step::Hurt(id, ratio) => {
            hand.say(format!("FORCE for `{trigger}`: {id:#x} at {ratio}"));
            let _ = game_logic::api::space_obj::set_relative_health(cx, id, ratio);
        }
        Step::Lane(ring, _) | Step::Dock(ring) => {
            hand.say(format!("for `{trigger}`: dock with {ring:#x}"));
            let to = match step {
                Step::Lane(_, to) => to,
                _ => 0,
            };
            before(hand, cx, &s, ring, to);
            // An airlock takes the ship that flies into it once its request
            // was granted, which the mission makes itself.
            hand.goal = (!airlock(cx, ring)).then_some(Goal::Dock(ring));
        }
        Step::Client(goal) => {
            hand.say(format!("for `{trigger}`: {goal:x?}"));
            hand.goal = Some(goal);
        }
    }
}

pub(super) type Client<'a> = ClientContext<'a, Engine<RecordingBackend>, ManualClock>;
pub(super) type States<'a> = game_app::client_state::ClientStates<Client<'a>>;

/// The client's side, after a frame: the goal done by script lines.
fn client(hand: &mut Hand, cx: &mut Client<'_>) {
    if hand.frame < hand.busy || !hand.frame.is_multiple_of(15) {
        return;
    }
    let room = cx.core.location.current_room;
    let Some(ui) = cx.interface.ui_mut() else {
        return;
    };
    let shown = |ui: &Ui, name: &str| game_app::oracle::tree::shown(ui, name);
    // What waits for the player's click: the briefing's map, a pop-up.
    if let Some(name) = ["NavMapContinueButton", "MMOkButton"]
        .into_iter()
        .find(|n| shown(ui, n))
    {
        hand.busy = hand.frame + 60;
        run_lines(hand, cx, format!("clickat {name}\n"));
        return;
    }
    // On the way to a place nothing else is done.
    if hand.cruise.is_some() {
        return;
    }
    // `RT_SKIP`: a player who has no patience with scenes.
    if std::env::var_os("RT_SKIP").is_some()
        && hand.frame.is_multiple_of(60)
        && cx.core.events.borrow().gf_script.letterboxed
    {
        run_lines(hand, cx, "command USER_CANCEL\n".into());
        return;
    }
    // Out of the base, what was to do in it is done.
    if cx.core.location.current_base & ID_MASK == 0
        && matches!(
            hand.goal,
            Some(Goal::Launch | Goal::Room(_) | Goal::Talk { .. })
        )
    {
        hand.goal = None;
    }
    let Some(goal) = hand.goal.clone() else {
        return;
    };
    // The bar's buttons: control name, room or tab, location, its text.
    let buttons: Vec<(String, bool, u32, String)> = ui
        .find_by_name(game_app::base::nav_bar::NAME)
        .and_then(|n| ui.widget::<game_app::base::nav_bar::NavBar>(n))
        .map(|bar| bar.buttons.clone())
        .unwrap_or_default()
        .iter()
        .map(|b| {
            let control = ui
                .node(b.control)
                .map_or_else(String::new, |n| text(n.name()));
            (control, b.room_switch, b.kind, text(&b.name))
        })
        // A player clicks what is there to see: a scene hides the bar.
        .filter(|b| shown(ui, &b.0))
        .collect();
    let mut lines = String::new();
    let mut busy = 60;
    match &goal {
        Goal::Join(ship) => {
            lines = format!("select #{ship}\nwait 5\ncommand USER_MANEUVER_FORMATION\n");
            hand.goal = None;
        }
        Goal::Free => {
            lines = "command USER_MANEUVER_FREE_FLIGHT\n".into();
            hand.goal = None;
        }
        Goal::Shoot(object) => {
            lines = format!("select #{object}\nwait 5\nfire target 90\n");
            busy = 120;
            hand.goal = None;
        }
        Goal::Loot(object) => {
            lines = format!("select #{object}\nwait 5\ncommand USER_TRACTOR_BEAM\n");
            busy = 120;
            hand.goal = None;
        }
        Goal::Dock(object) => {
            lines = format!("wait 20\nselect #{object}\nwait 5\ncommand USER_MANEUVER_DOCK\n");
            hand.goal = None;
        }
        Goal::Room(wanted) => {
            // `!room`: out of that room.
            let button = buttons.iter().find(|(_, switch, kind, _)| {
                *switch && (kind == wanted || (!wanted == room && *kind != room))
            });
            if room == *wanted {
                hand.goal = None;
            } else if let Some((name, ..)) = button {
                lines = format!("clickat {name}\n");
                busy = 240;
            } else {
                hand.say(format!(
                    "no button to {wanted:#x} in {room:#x}: {buttons:x?}"
                ));
                busy = 300;
            }
        }
        Goal::Launch => {
            let launch = buttons
                .iter()
                .find(|b| b.3.to_ascii_uppercase().contains("LAUNCH"));
            let square = buttons.iter().find(|b| {
                let name = b.3.to_ascii_lowercase();
                b.1 && ["cityscape", "deck", "scape"]
                    .iter()
                    .any(|n| name.contains(n))
            });
            // Else room after room.
            let rooms: Vec<_> = buttons.iter().filter(|b| b.1).collect();
            let any = (!rooms.is_empty()).then(|| {
                hand.talked += 1;
                rooms[hand.talked as usize % rooms.len()]
            });
            if let Some((name, ..)) = launch.or(square).or(any) {
                lines = format!("clickat {name}\n");
                busy = 300;
            } else {
                hand.say(format!("no way to launch in {room:#x}: {buttons:x?}"));
                busy = 300;
            }
        }
        Goal::Talk { accept } => {
            if shown(ui, "OfferDialogAcceptButton") {
                let name = if *accept {
                    "OfferDialogAcceptButton"
                } else {
                    "OfferDialogDeclineButton"
                };
                lines = format!("clickat {name}\n");
                hand.goal = None;
            } else {
                let tracker = cx.core.events.borrow();
                let hotspots = tracker.hotspots.borrow();
                let all: Vec<(u32, String)> = hotspots
                    .hotspots
                    .iter()
                    .filter(|h| h.room == room && h.enabled)
                    .map(|h| (h.character_key, text(&h.script)))
                    .collect();
                // The story's characters first.
                let mut order: Vec<&(u32, String)> = all
                    .iter()
                    .filter(|c| c.1.to_ascii_lowercase().contains("story"))
                    .collect();
                if order.is_empty() {
                    order = all.iter().collect();
                }
                if order.is_empty() {
                    busy = 90;
                } else {
                    let (key, script) = order[hand.talked as usize % order.len()];
                    hand.talked += 1;
                    lines = format!("clickchar {key}\n");
                    let line = format!("talk to {key} ({script}) of {}", all.len());
                    hand.say(line);
                    busy = 300;
                }
            }
        }
        Goal::PopUp(buttons) => {
            hand.say(format!("a pop-up's button {buttons:#x}"));
            busy = 300;
        }
    }
    hand.busy = hand.frame + busy;
    if !lines.is_empty() {
        run_lines(hand, cx, lines);
    }
}

/// Runs script lines from the next frame on, in place of those before.
fn run_lines(hand: &mut Hand, cx: &mut Client<'_>, mut lines: String) {
    hand.say(format!("CLIENT {}", lines.trim().replace('\n', "; ")));
    if let Some(oracle) = cx.core.oracle.as_mut() {
        // A script that ends ends the run.
        lines.push_str("wait 900000\n");
        oracle.script = OracleScript::start(&lines, "hand.txt", "out");
    }
}

/// One mission's run.
struct Play {
    name: &'static str,
    /// The story's mission as a save has it, and its slot.
    mission: (&'static str, u32),
    start: MissionStart,
    /// How many missions, one after the other.
    count: u32,
    /// The hand hears each talk out before it goes on.
    listens: bool,
    /// What a player sees and the hand does not: the first trigger is not
    /// for now while the second one is active or has not been.
    after: &'static [(&'static str, &'static str)],
}

/// The client over the user folder `user`: its newest save loaded, then
/// frame by frame until `each`, called after every frame, says it is done.
/// `wrap` makes the session of the local server, to look into it.
pub(super) fn drive(
    user: &Path,
    wrap: &dyn Fn(LocalSession) -> Box<dyn Session>,
    each: &mut dyn FnMut(&mut Client<'_>, &mut States<'_>) -> bool,
) {
    let mut start = |request: &LocalServerRequest| -> Option<(Box<dyn Session>, LocalClientEnd)> {
        let info = LocalStartupInfo {
            install_dir: request.install_dir.clone(),
            user_data: request.user_data.clone(),
            seed: request.seed,
        };
        let (session, client) =
            start_local_server(&info, RealClock::Fixed).expect("the server starts on outdir");
        Some((wrap(session), client))
    };
    let script = "waitscreen menu 1 900\nwait 90\nclick text:LOAD GAME\nwaitscreen menu 18 300\n\
                  wait 60\nrow CharSelDesc 0\nclick LoadCharacter\nwait 900000\n";
    let mut t = 0.0;
    let mut oracle = OracleRun {
        script: OracleScript::start(script, "hand.txt", "out"),
        out: "out".into(),
        keymap: Vec::new(),
        layout: Vec::new(),
        audio: game_app::oracle::audio::AudioLog::new(),
        sources: Vec::new(),
        effects: Vec::new(),
        rand: Vec::new(),
        mission: Vec::new(),
        spill: None,
    };
    oracle.script.note_seed(RAND_SEED, 1000.0);
    // The lines take their length from the sound tables.
    let mut played = engine();
    let _ = played.load_sound_tables();
    let mut cx = ClientContext::new(
        played,
        ClientTiming::new(ManualClock::new(Some(1000))),
        Some(oracle),
        &mut start,
        LocalServerRequest {
            install_dir: outdir(),
            user_data: user.to_path_buf(),
            seed: RAND_SEED,
            oracle: true,
        },
        Box::new(move || {
            t += 0.001;
            t
        }),
    );
    let ini = fs::read(outdir().join("OutpostFrontier.ini")).ok();
    let config = game_app::startup_config::StartupConfig::load(ini.clone(), &[]);
    cx.core.hud_ini = ini
        .as_deref()
        .and_then(|ini| game_app::hud::hud_ini(ini, &config.data_path));
    cx.core.gate_tunnels.path.clone_from(&config.gate_tunnels);
    cx.core
        .gate_tunnels
        .jump_effect_path
        .clone_from(&config.jump_effect);
    let mut states = client_states();
    states.enter(&mut cx, ClientStateId::Intro.raw());
    let mut frame = FrameState::default();
    while !cx.core.quit_posted {
        update_client_frame(&mut frame, &mut states, &mut cx, FRAME_SECONDS);
        let sounds_ticked = std::mem::take(&mut cx.core.sounds_ticked);
        let input = FrameInput {
            ui_updated: true,
            sounds_ticked,
            materials_ticked_by_states: true,
            ..FrameInput::idle(FRAME_SECONDS)
        };
        let _ = cx.interface.frame(input, &mut Viewer);
        states.after_draw_current(&mut cx);
        enter_next_state(&mut frame, &mut states, &mut cx);
        drop_recorded_draws(&cx.interface);
        if each(&mut cx, &mut states) {
            break;
        }
    }
}

/// [`drive`] with a hand until `stop` says so. The hand it had is the answer.
#[allow(clippy::too_many_lines)]
fn run(user: &Path, hand: Hand, stop: &dyn Fn(&Hand) -> bool) -> Hand {
    HAND.set(hand);
    let mut state = None;
    let mut heard = 0;
    let mut recorded = 0;
    let mut last_comm = String::new();
    let accounts = user.join("Accts").join("SinglePlayer");
    let mut known: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut each = |cx: &mut Client<'_>, states: &mut States<'_>| {
        HAND.with_borrow_mut(|hand| {
            hand.frame = cx.core.frame;
            hand.room = cx.core.location.current_room;
            if states.current() != state {
                state = states.current();
                hand.say(format!("STATE {state:?}"));
                hand.changed = hand.frame;
                hand.docking = false;
            }
            // The script's lines as the session log answered them, and the
            // mission's own ends.
            if let Some(oracle) = cx.core.oracle.as_ref() {
                let lines = oracle.script.session();
                if lines.len() < heard {
                    heard = 0;
                }
                for l in lines[heard..].iter().filter(|l| l.contains("\"ok\":false")) {
                    hand.say(format!("REFUSED {l}"));
                }
                heard = lines.len();
                for l in &oracle.mission[recorded..] {
                    if l.contains("\"rec\":\"state\"") {
                        hand.say(format!("END {l}"));
                        let last: Vec<&str> = oracle
                            .mission
                            .iter()
                            .rev()
                            .filter(|l| l.contains("\"rec\":\"fire\""))
                            .filter_map(|l| {
                                let id = l.split("\"trigger\":").nth(1)?;
                                let id: u32 = id.split([',', '}']).next()?.parse().ok()?;
                                hand.nicknames.get(&id).map(String::as_str)
                            })
                            .take(6)
                            .collect();
                        let line = format!(
                            "fired last {last:?}, text {}, nags {:?}",
                            hand.fail, hand.warned
                        );
                        hand.say(line);
                        hand.succeeded += u32::from(l.contains("\"to\":1"));
                        hand.failed += u32::from(l.contains("\"to\":0"));
                    }
                }
                recorded = oracle.mission.len();
            }
            let speaks = hand.listens
                && cx.interface.ui_mut().is_some_and(|ui| {
                    game_app::hud::receiver::find(ui)
                        .and_then(|n| ui.widget::<game_app::hud::receiver::HudReceiver>(n))
                        .is_some_and(|r| r.slots.a.active || r.slots.b.active)
                });
            let link = cx.core.link.as_ref();
            if speaks || link.is_some_and(|l| !l.receiver.player.comm.player.records.is_empty()) {
                hand.talked_at = hand.frame;
            }
            if std::env::var_os("RT_COMMS").is_some() {
                let comm = comm_summary(cx);
                let comm = comm.split("; other").next().unwrap_or_default().to_owned();
                if comm != last_comm {
                    println!("{:>6} C {comm}", hand.frame);
                    last_comm = comm;
                }
            }
            if hand.frame.is_multiple_of(30) {
                for entry in fs::read_dir(&accounts).expect("the saves").flatten() {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    let bytes = fs::read(entry.path()).unwrap_or_default();
                    if known.get(&name) != Some(&bytes) {
                        // The first look finds what the run began with.
                        if hand.frame > 30 && name != "Restart.fl" {
                            hand.say(format!("SAVE {name}, {} bytes", bytes.len()));
                            // `RT_SAVES=<folder>`: a copy of each save.
                            if let Ok(to) = std::env::var("RT_SAVES") {
                                let to =
                                    Path::new(&to).join(format!("{}-{}.fl", hand.name, hand.frame));
                                fs::write(to, &bytes).expect("the copy");
                            }
                            hand.saves.push(Save {
                                frame: hand.frame,
                                name: name.clone(),
                                bytes: bytes.clone(),
                                mission: hand.mission.clone(),
                                active: hand.names(),
                            });
                        }
                        known.insert(name, bytes);
                    }
                }
            }
            if hand.plays {
                client(hand, cx);
            }
            let stuck = !hand.mission.is_empty() && hand.frame - hand.changed > STUCK_FRAMES;
            if stuck {
                hand.say("STUCK");
                if let Some(oracle) = &hand.stuck {
                    println!("{oracle}");
                }
            }
            stuck || stop(hand)
        })
    };
    drive(user, &|s| Box::new(PlayedSession(s)), &mut each);
    HAND.take()
}

/// Plays a mission from its start, as Story starts it, to the next
/// mission's.
fn play(p: &Play) -> Option<Hand> {
    if !outdir().join("data").is_dir() {
        println!("notice: outdir/ has no data; nothing was played");
        return None;
    }
    let dir = std::env::temp_dir().join(format!("outpost-play-{}-{}", p.name, std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("a user folder");
    let made = mission_user(&dir.join("from"), (p.mission.1, 99), &p.start, &[]);
    let user = dir.join("user");
    fs::create_dir_all(&user).expect("a user folder");
    copy_dir(&made, &user);
    // The mission as Story starts it, not one of its own saves.
    let accounts = Path::new("Accts").join("SinglePlayer");
    let save = user.join(&accounts).join("Launch.fl");
    let written = String::from_utf8_lossy(&fs::read(&save).expect("the save"))
        .replace(
            "Mission = Mission_99",
            &format!("Mission = {}", p.mission.0),
        )
        .replace("\n[MissionState]\nmission_accepted = true\n", "\n");
    fs::write(&save, written).expect("the save");
    // `RT_LOAD=<file>`: from that save instead (one of `RT_SAVES`).
    if let Ok(from) = std::env::var("RT_LOAD") {
        fs::copy(from, &save).expect("the save to begin with");
    }

    let began = std::time::Instant::now();
    let budget: u32 = std::env::var("RT_FRAMES")
        .ok()
        .and_then(|f| f.parse().ok())
        .unwrap_or(130_000);
    // Until the mission after it has been there for a while, or, after the
    // last one, nothing has.
    let hand = run(
        &user,
        Hand {
            name: p.name,
            after: p.after,
            listens: p.listens,
            plays: true,
            ..Hand::default()
        },
        &|hand| {
            hand.frame > budget
                || hand.failed > 0
                || hand.succeeded >= p.count
                    && hand.frame - hand.missions.last().map_or(0, |m| m.0) > 1200
        },
    );
    println!(
        "{}: {} frames in {:.1} s",
        p.name,
        hand.frame,
        began.elapsed().as_secs_f64()
    );
    println!("MINES {}: {:?}", hand.mines.len(), hand.droppers);
    // Each save of the run, loaded once (`RT_FAST` leaves it out).
    let fast = std::env::var_os("RT_FAST").is_some();
    let mut wrong = Vec::new();
    for save in hand.saves.iter().filter(|_| !fast) {
        let user = dir.join("again");
        let _ = fs::remove_dir_all(&user);
        fs::create_dir_all(&user).expect("a user folder");
        copy_dir(&made, &user);
        fs::write(user.join(&accounts).join("Launch.fl"), &save.bytes).expect("the save");
        println!(
            "--- {} of frame {}, in `{}`",
            save.name, save.frame, save.mission
        );
        let again = run(&user, Hand::default(), &|hand| hand.frame > 700);
        let mission = again
            .missions
            .first()
            .map(|m| m.1.clone())
            .unwrap_or_default();
        println!(
            "LOADED {} {}: `{mission}` {:?}",
            save.name,
            if mission == save.mission {
                "same"
            } else {
                "OTHER"
            },
            again.names()
        );
        println!("   saved with {:?}", save.active);
        // The original's data leaves one that cannot be played on as a scene
        // takes the player from here to the next mission's base (PT320).
        let known = String::from_utf8_lossy(&save.bytes)
            .lines()
            .any(|l| l.trim_end() == "base = dm02_07_Base");
        // The same mission, and it waits for something.
        if known {
            continue;
        }
        if mission != save.mission || !mission.is_empty() && again.active.is_empty() {
            wrong.push(format!("{} of frame {}", save.name, save.frame));
        }
    }
    assert!(wrong.is_empty(), "loaded otherwise than saved: {wrong:?}");
    let _ = fs::remove_dir_all(&dir);
    Some(hand)
}

fn ends_well(mission: &'static str, slot: u32, count: u32, start: MissionStart) {
    ends_well_after(mission, slot, count, start, &[]);
}

fn ends_well_after(
    mission: &'static str,
    slot: u32,
    count: u32,
    start: MissionStart,
    after: &'static [(&'static str, &'static str)],
) {
    let play_of = Play {
        name: mission,
        mission: (mission, slot),
        start,
        count,
        // Mission 5's reminders come in their order only for one who does.
        listens: mission == "Mission_05",
        after,
    };
    if let Some(hand) = play(&play_of) {
        assert_eq!((hand.succeeded, hand.failed), (count, 0));
    }
}

#[test]
#[ignore = "plays a whole mission of the story, minutes long; run by hand"]
fn mission_01a_is_played_to_its_end() {
    ends_well(
        "Mission_01a",
        1,
        1,
        MissionStart::Base {
            system: "he01",
            base: "he01_01_Base",
        },
    );
}

#[test]
#[ignore = "plays a whole mission of the story, minutes long; run by hand"]
fn mission_01b_is_played_to_its_end() {
    ends_well(
        "Mission_01b",
        4,
        1,
        MissionStart::Base {
            system: "he01",
            base: "he01_02_Base",
        },
    );
}

#[test]
#[ignore = "plays a whole mission of the story, minutes long; run by hand"]
fn mission_02_is_played_to_its_end() {
    ends_well(
        "Mission_02",
        7,
        1,
        MissionStart::Base {
            system: "he01",
            base: "he01_01_Base",
        },
    );
}

#[test]
#[ignore = "plays a whole mission of the story, minutes long; run by hand"]
fn mission_03_is_played_to_its_end() {
    ends_well_after(
        "Mission_03",
        10,
        1,
        MissionStart::Base {
            system: "he01",
            base: "he01_01_Base",
        },
        // The patrol's scene to its end: the patrol jumps out (PT257).
        &[
            // Walker first, as the mission's reminder says.
            ("dst_player_at_battle", "dst_pl_meet_walker"),
            // Not won just before the bombers are called: the two talks have
            // the same speakers, and the first would never end (PT321).
            ("d_gunboats3", "bombers_arrive"),
            ("bse_ca_offer", "patrol_gone"),
            ("give_obj_to_dock_on_ca_minor", "patrol_gone"),
            ("dialog_at_ca_minor", "patrol_gone"),
            ("dialog_toward_ca_minor", "patrol_gone"),
        ],
    );
}

#[test]
#[ignore = "plays a whole mission of the story, minutes long; run by hand"]
fn mission_04_is_played_to_its_end() {
    ends_well(
        "Mission_04",
        13,
        1,
        MissionStart::Base {
            system: "he01",
            base: "he01_01_Base",
        },
    );
}

#[test]
#[ignore = "plays a whole mission of the story, minutes long; run by hand"]
fn mission_05_is_played_to_its_end() {
    ends_well(
        "Mission_05",
        16,
        1,
        MissionStart::Base {
            system: "ve04",
            base: "ve04_01_Base",
        },
    );
}

#[test]
#[ignore = "plays a whole mission of the story, minutes long; run by hand"]
fn mission_06_is_played_to_its_end() {
    ends_well(
        "Mission_06",
        19,
        1,
        MissionStart::Base {
            system: "ve04",
            base: "ve04_01_Base",
        },
    );
}

#[test]
#[ignore = "plays a whole mission of the story, minutes long; run by hand"]
fn mission_07_is_played_to_its_end() {
    ends_well(
        "Mission_07",
        22,
        1,
        MissionStart::Base {
            system: "ve04",
            base: "ve04_01_Base",
        },
    );
}

#[test]
#[ignore = "plays a whole mission of the story, minutes long; run by hand"]
fn mission_08_is_played_to_its_end() {
    ends_well(
        "Mission_08",
        25,
        1,
        MissionStart::Space {
            system: "or01",
            pos: [40000, 0, 20000],
            rotate: [0, 0, 0],
        },
    );
}

#[test]
#[ignore = "plays a whole mission of the story, minutes long; run by hand"]
fn mission_09_is_played_to_its_end() {
    ends_well_after(
        "Mission_09",
        28,
        1,
        MissionStart::Base {
            system: "or06",
            base: "or06_01_Base",
        },
        // Ozu fights in the nebula first, and leads from there.
        &[
            ("first_generator_dies", "nebula_wing_dies"),
            // The base first; the patrols go when the player is there.
            ("patrol1_detects_player", "at_blood_dragon_base"),
            ("patrol1_near_player", "at_blood_dragon_base"),
            ("patrol2_detects_player", "at_blood_dragon_base"),
            ("patrol2_near_player", "at_blood_dragon_base"),
            ("patrol3_detects_player", "at_blood_dragon_base"),
            ("patrol3_near_player", "at_blood_dragon_base"),
            ("patrol4_detects_player", "at_blood_dragon_base"),
            ("patrol4_near_player", "at_blood_dragon_base"),
            ("last_generator_dies", "nebula_wing_dies"),
            ("ozu_sees_arch", "nebula_wing_dies"),
            ("a nag", "nebula_wing_dies"),
        ],
    );
}

/// Missions 10 and 11: the second starts in the room that the first one's
/// last scene brings the player to.
#[test]
#[ignore = "plays a whole mission of the story, minutes long; run by hand"]
fn mission_11_is_played_to_its_end() {
    ends_well(
        "Mission_10",
        31,
        2,
        MissionStart::Base {
            system: "or06",
            base: "or06_01_Base",
        },
    );
}

#[test]
#[ignore = "plays a whole mission of the story, minutes long; run by hand"]
fn mission_12_is_played_to_its_end() {
    ends_well_after(
        "Mission_12",
        37,
        1,
        MissionStart::Base {
            system: "he01",
            base: "he01_15_Base",
        },
        // The lair's gate is behind the shields the three generators hold.
        &[
            ("initiate_airlock_sequence", "bring_shield_2_down"),
            ("initiate_airlock_sequence", "dead_gen_3"),
            // Ten minutes for the lair: no time for one more wave.
            ("spawn_reserve_wing_S_1", "jumped_to_core"),
            ("spawn_reserve_wing_S_2", "jumped_to_core"),
            ("spawn_reserve_wing_S_3", "jumped_to_core"),
            ("spawn_reserve_wing_S_4", "jumped_to_core"),
            ("spawn_reserve_wing_D_1", "jumped_to_core"),
            ("spawn_reserve_wing_D_2", "jumped_to_core"),
            ("spawn_reserve_wing_D_3", "jumped_to_core"),
            ("spawn_reserve_wing_U_1", "jumped_to_core"),
            ("spawn_reserve_wing_U_2", "jumped_to_core"),
            ("spawn_reserve_wing_U_3", "jumped_to_core"),
        ],
    );
}

#[test]
#[ignore = "plays a whole mission of the story, minutes long; run by hand"]
fn mission_13_is_played_to_its_end() {
    ends_well(
        "Mission_13",
        40,
        1,
        MissionStart::Base {
            system: "ep01",
            base: "ep01_01_Base",
        },
    );
}
