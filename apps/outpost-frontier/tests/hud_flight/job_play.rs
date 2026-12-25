//! The jobs of the bars' boards played to their end in single player's whole
//! client, by a hand that does what a player does.
//!
//! Each test docks a new pilot at a base, late enough in the story for the
//! job it wants, and has the server offer jobs until one of that kind is on
//! the board. The job is taken in the board's window, flown and ended; then
//! the player lands, takes another and is on the way again. The hand works
//! by force where a player would fly and shoot (as `mission_play` does):
//! the ship is put near the place its objective names, and what the job
//! counts as an enemy is destroyed by the player's ship.
//!
//! What is asserted: the objective has a text and a place; the money and the
//! faction's thanks come once; the job, its ships and what it reserved are
//! gone afterwards; and the next job can be taken.
//!
//! They are long, so they are run by hand:
//!
//! ```text
//! CARGO_PROFILE_TEST_OPT_LEVEL=2 CARGO_PROFILE_DEV_OPT_LEVEL=2 \
//!   cargo test -p outpost-frontier --test hud_flight job_play -- --ignored --nocapture
//! ```

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

use game_app::client_state::EnvironmentKind;
use game_app::neuronet::mad_lib::format_fmt_str_mad_lib;
use game_app::neuronet::mission_vendor::{self, MissionVendorInput, NnMissionVendor};
use game_logic::api::reputation;
use game_logic::content::random_mission::runtime::MachineKind;
use game_logic::content::{Instance, base_support};
use game_logic::server::Cx;
use neuron_core::math::{Matrix, Vector};
use outpost_frontier::local_server::LocalSession;

use super::mission_play::{Client, States, drive, length, minus, own_ship, place};
use super::*;

const PLAYER: u32 = 1;

/// `Offer::kind`: what the board calls the job.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// Ships to destroy.
    Ships = 0,
    /// An installation or its weapon platforms.
    Installation = 1,
    /// One pilot.
    Target = 2,
    /// One pilot, and what is in their hold.
    DestroyLoot = 3,
    /// One pilot, whose cargo or capsule goes to the base.
    BringLoot = 4,
    /// One pilot, whose cargo is taken in.
    TakeLoot = 5,
}

/// How the job is to go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Way {
    /// To its success.
    Done,
    /// Given up in space, one enemy down.
    Left,
    /// The player's ship is destroyed there, one enemy down, and the
    /// autosave loaded from the log's window.
    Dead,
    /// Saved in the base with the job taken, loaded, and to its success.
    SavedInBase,
    /// Saved on the way to the place, loaded, and to its success.
    SavedInTransit,
    /// Saved there, one enemy down, loaded, and to its success.
    SavedInTheFight,
    /// Saved with the target's cargo in the hold, loaded, and to its success.
    SavedLoaded,
    /// The cargo to take is destroyed: the job fails.
    LootLost,
}

const SAVE_NAME: &[u8] = b"JobSave";

/// One job's play.
#[derive(Clone, Debug)]
struct Job {
    name: String,
    kind: Kind,
    base: String,
    /// The faction that offers it; 0 for any.
    group: u32,
    /// It is to be done in another system than the base's.
    elsewhere: bool,
    /// The story's stage, which the job's difficulty goes by.
    stage: u32,
    /// Friends come to help.
    friends: bool,
    way: Way,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Phase {
    /// Into the base, until the board has the job.
    #[default]
    Ask,
    /// The board has it: the window.
    Take,
    /// It is taken: to space.
    Launch,
    Fly,
    /// The job is over: what is left of it.
    After,
    /// To the base again.
    Land,
    /// The player's ship is destroyed: the log's window.
    Dead,
    /// A save is loading.
    Load,
    /// Another job, and out.
    Again,
    Over,
}

/// The hand, shared by the server's side and the client's.
#[derive(Default)]
struct Flyer {
    job: Option<Job>,
    frame: u32,
    phase: Phase,
    since: u32,
    base: u32,
    offer: u32,
    reward: i32,
    group: u32,
    enemy: u32,
    /// The money and the two factions' feelings before the job.
    before: (i32, f32, f32),
    after: (i32, f32, f32),
    /// Each object of the job: ship, solar or loot, its state and attitude.
    all: BTreeMap<u32, (&'static str, i32)>,
    kills: u32,
    zone: u32,
    texts: BTreeSet<String>,
    /// The save is written: the run ends, and the next loads it.
    saved: bool,
    /// The way's one turn (a save, a death) has been.
    turned: bool,
    lines: Option<String>,
    busy: u32,
    acted: u32,
    left: Vec<String>,
    seen: String,
    ended: bool,
}

thread_local! {
    static FLYER: RefCell<Flyer> = RefCell::default();
}

impl Flyer {
    fn say(&self, line: impl AsRef<str>) {
        println!("{:>6} {}", self.frame, line.as_ref());
    }

    fn to(&mut self, phase: Phase) {
        self.say(format!("PHASE {phase:?}"));
        self.phase = phase;
        self.since = self.frame;
        self.busy = 0;
    }
}

struct JobSession(LocalSession);

impl Session for JobSession {
    fn world(&mut self) -> &mut game_sim::object::World {
        self.0.world()
    }
    fn world_ref(&self) -> &game_sim::object::World {
        self.0.world_ref()
    }
    fn update(&mut self) {
        self.0.update();
        FLYER.with_borrow_mut(|f| serve(f, &mut self.0.host().cx()));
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

/// The player's money, and what the job's two factions think of them.
fn standing(cx: &mut Cx<'_>, f: &Flyer) -> (i32, f32, f32) {
    let (cash, vibe) = cx
        .logic
        .players
        .get(PLAYER)
        .map_or((0, -1), |p| (p.cash, p.rep_vibe));
    let mut feeling = |group| reputation::reputation(cx, vibe, group).unwrap_or(f32::NAN);
    (cash, feeling(f.group), feeling(f.enemy))
}

/// Asks for offers until one is the job's kind; its id.
fn ask(f: &mut Flyer, cx: &mut Cx<'_>, job: Option<&Job>) -> Option<u32> {
    let here = game_logic::api::misc::base_system(cx, f.base).ok();
    for seed in 1..=600u32 {
        cx.world.rng().seed(seed * 7919);
        base_support::refresh_mission_vendor_offers(cx, PLAYER);
        let offers = cx
            .logic
            .content
            .state
            .base_visits
            .get(&PLAYER)?
            .vendor_offers
            .clone();
        for o in offers.iter().take(3) {
            let Some(m) = o
                .data
                .mission
                .and_then(|k| cx.logic.content.state.rm.missions.get(k))
            else {
                continue;
            };
            let Some(offer) = m.offers.first() else {
                continue;
            };
            let friends = offer.ships.groups.iter().any(|g| g.field_0x40 > 0.0);
            if job.is_some_and(|j| {
                u32::from(offer.kind) != j.kind as u32
                    || friends != j.friends
                    || j.group != 0 && m.offer_group.cast_unsigned() != j.group
                    || (Some(m.dest_sys) != here) != j.elsewhere
            }) {
                continue;
            }
            if job.is_some() {
                f.reward = m.reward;
                f.group = m.offer_group.cast_unsigned();
                f.enemy = m.enemy_group;
            }
            f.say(format!(
                "OFFER seed {seed}: kind {} for {:#x} against {:#x}, {} credits, difficulty {}, zone {:#x}",
                offer.kind, m.offer_group, m.enemy_group, m.reward, m.difficulty, m.objective_zone
            ));
            f.zone = m.objective_zone;
            return Some(o.offer_id);
        }
    }
    None
}

/// The server's side: once a frame, after the client's messages.
fn serve(f: &mut Flyer, cx: &mut Cx<'_>) {
    let Some(job) = f.job.clone() else {
        return;
    };
    if f.phase != Phase::Dead
        && let Some((own, ..)) = own_ship(cx)
    {
        let _ = game_logic::api::space_obj::set_invincible(cx, own, true, false, 0.0);
    }
    match f.phase {
        Phase::Ask | Phase::Again => {
            let Some(base) = cx
                .logic
                .content
                .state
                .players
                .get(&PLAYER)
                .and_then(|p| p.base)
            else {
                return;
            };
            if f.offer != 0 || f.frame < f.since + 200 {
                return;
            }
            if f.phase == Phase::Again {
                left_over(f, cx);
            }
            f.base = base;
            let first = f.phase == Phase::Ask;
            // A pilot the faction likes and no other hates: a faction offers
            // nothing to its enemies, and its bases do not let them dock.
            if first && job.group != 0 {
                let vibe = cx.logic.players.get(PLAYER).map_or(-1, |p| p.rep_vibe);
                let mut groups = Vec::new();
                let _ = reputation::enumerate_groups(cx, |g| {
                    groups.push(g);
                    true
                });
                for group in groups {
                    let now = reputation::reputation(cx, vibe, group).unwrap_or(0.0);
                    let new = if group == job.group {
                        0.5
                    } else {
                        now.max(0.0)
                    };
                    let _ = reputation::set_reputation(cx, vibe, group, new);
                }
            }
            if let Some(id) = ask(f, cx, first.then_some(&job)) {
                f.offer = id;
                if first {
                    f.before = standing(cx, f);
                    f.to(Phase::Take);
                }
            } else {
                f.left.push("no such job on the board".into());
                f.to(Phase::Over);
            }
        }
        Phase::Launch if job.way == Way::SavedInBase && !f.turned && f.frame == f.since + 30 => {
            save(f, cx);
        }
        // The job of the save has to be there again.
        Phase::Load if running(cx).is_some() && f.frame > f.since + 250 => {
            let docked = cx
                .logic
                .content
                .state
                .players
                .get(&PLAYER)
                .is_some_and(|p| p.base.is_some());
            f.all.clear();
            f.to(if docked { Phase::Launch } else { Phase::Fly });
        }
        Phase::Load if f.frame > f.since + 1500 => {
            f.left.push("the save has no job".into());
            f.to(Phase::Over);
        }
        Phase::Fly => fly(f, cx, &job),
        Phase::After => after(f, cx),
        Phase::Land if f.frame.is_multiple_of(60) && f.frame > f.busy.max(f.since) => {
            f.busy = f.frame + 3000;
            bring_to_dock(f, cx);
        }
        _ => {}
    }
}

/// The running job: its players' objectives and its objects' records.
struct Running {
    system: u32,
    objectives: Vec<(i32, u32, Vector, String)>,
    ships: Vec<(u32, i32, f32, u32)>,
    solars: Vec<(u32, i32, f32, u32)>,
    loot: Vec<(u32, i32, i32, i32, u32)>,
}

fn running(cx: &Cx<'_>) -> Option<Running> {
    let mission = cx.logic.content.instances.values().find_map(|i| match i {
        Instance::RandomMission(r) => Some(r),
        _ => None,
    })?;
    let mut out = Running {
        system: mission.dest_system,
        objectives: Vec::new(),
        ships: Vec::new(),
        solars: Vec::new(),
        loot: Vec::new(),
    };
    for o in mission
        .records
        .get(&PLAYER)
        .map_or(&[][..], |r| &r.objectives[..])
    {
        let [system, _, x, y, z] = o.marker;
        let at = Vector::new(f32::from_bits(x), f32::from_bits(y), f32::from_bits(z));
        out.objectives.push((
            o.ids,
            system,
            at,
            format!("{:#x} {:?}", o.text.mad_lib_id, o.description.mad_lib_id),
        ));
    }
    for machine in mission.machines.values() {
        match &machine.kind {
            MachineKind::Ships(s) => out.ships.extend(
                s.records
                    .iter()
                    .filter(|r| r.object != 0)
                    .map(|r| (r.object, r.state, r.attitude, r.flags)),
            ),
            MachineKind::Solars(s) => out.solars.extend(
                s.records
                    .iter()
                    .filter(|r| r.object != 0)
                    .map(|r| (r.object, r.state, r.attitude, r.flags)),
            ),
            MachineKind::Loot(s) => out.loot.extend(
                s.records
                    .iter()
                    .filter(|r| r.object != 0)
                    .map(|r| (r.object, r.state, r.loot_kind, r.mode, r.holder)),
            ),
            _ => {}
        }
    }
    Some(out)
}

/// The player's ship put `range` before `to`, above it, looking there.
fn put(f: &mut Flyer, cx: &mut Cx<'_>, to: Vector, range: f32) {
    let Some((own, _, at)) = own_ship(cx) else {
        return;
    };
    let d = minus(at, to);
    let l = length(d);
    let k = if l < 1.0 { 0.0 } else { range / l };
    let new = Vector::new(to.x + d.x * k, to.y + d.y * k, to.z + d.z * k);
    if length(minus(new, at)) < 100.0 {
        return;
    }
    f.say(format!(
        "FORCE {l:.0} m to {:.0} {:.0} {:.0}",
        to.x, to.y, to.z
    ));
    if let Some(h) = cx.world.find(own) {
        cx.world.beam_object(h, new, Matrix::IDENTITY);
    }
}

fn fly(f: &mut Flyer, cx: &mut Cx<'_>, job: &Job) {
    let Some(now) = running(cx) else {
        f.say("END of the job");
        f.to(Phase::After);
        return;
    };
    for &(id, state, ..) in &now.ships {
        f.all.insert(id, ("ship", state));
    }
    for &(id, state, ..) in &now.solars {
        f.all.insert(id, ("solar", state));
    }
    for &(id, state, ..) in &now.loot {
        f.all.insert(id, ("loot", state));
    }
    let seen = format!("{:?}", now.objectives);
    if seen != f.seen {
        f.say(format!("OBJECTIVES {seen}"));
        f.seen = seen;
    }
    if !f.frame.is_multiple_of(60) || f.frame < f.busy {
        return;
    }
    let Some((own, system, at)) = own_ship(cx) else {
        return;
    };
    // In the fight: one enemy down, or the only one still there.
    let foes = now
        .solars
        .iter()
        .chain(&now.ships)
        .filter(|&&(id, state, attitude, _)| {
            state == 2 && attitude < 0.0 && place(cx, id).is_some_and(|p| p.0 == system)
        })
        .count();
    // Any kill may end a job that is about one pilot or installation.
    let fight = f.kills == 1 || foes > 0 && (foes == 1 || job.kind != Kind::Ships);
    if job.way == Way::SavedInTransit && !f.turned
        || job.way == Way::SavedInTheFight && !f.turned && fight
    {
        save(f, cx);
        return;
    }
    if job.way == Way::Dead && !f.turned && fight {
        f.say("FORCE the player's ship destroyed");
        f.turned = true;
        f.to(Phase::Dead);
        if let Some(h) = cx.world.find(own) {
            game_logic::world::destroy_object(cx, h, 1, own);
        }
        return;
    }
    if job.way == Way::Left && fight {
        f.lines = Some(
            "command USER_NAV_MAP\nwait 90\nclickat NavMapAbortMissionButton\nwait 5\n\
             clickat NavMapAbortYesButton\nwait 120\ncommand USER_CANCEL\n"
                .into(),
        );
        f.busy = f.frame + 600;
        return;
    }
    // The enemies there, one a second or two.
    let foe = now
        .solars
        .iter()
        .chain(&now.ships)
        .find(|&&(id, state, attitude, _)| {
            state == 2 && attitude < 0.0 && place(cx, id).is_some_and(|p| p.0 == system)
        });
    if let Some(&(foe, ..)) = foe {
        if let Some((_, to)) = place(cx, foe)
            && length(minus(to, at)) > 3000.0
        {
            put(f, cx, to, 1500.0);
            return;
        }
        f.say(format!("FORCE {foe:#x} destroyed"));
        if let Some(h) = cx.world.find(foe) {
            game_logic::world::destroy_object(cx, h, 1, own);
        }
        f.kills += 1;
        f.acted = f.frame;
        return;
    }
    // What the target left behind.
    if let Some(&(loot, _, _, mode, _)) = now.loot.iter().find(|l| l.1 == 2 && l.2 == 2 && l.4 == 0)
        && let Some((_, to)) = place(cx, loot)
    {
        if length(minus(to, at)) > 500.0 {
            put(f, cx, to, 300.0);
            return;
        }
        if mode == 1 || job.way == Way::LootLost {
            f.say(format!("FORCE loot {loot:#x} destroyed"));
            if let Some(h) = cx.world.find(loot) {
                game_logic::world::destroy_object(cx, h, 1, own);
            }
        } else {
            f.lines = Some(format!(
                "select #{loot}\nwait 5\ncommand USER_TRACTOR_BEAM\n"
            ));
            f.busy = f.frame + 300;
        }
        f.acted = f.frame;
        return;
    }
    if now.loot.iter().any(|l| l.4 != 0) {
        if job.way == Way::SavedLoaded && !f.turned {
            save(f, cx);
            return;
        }
        // In the hold: to the base.
        bring_to_dock(f, cx);
        f.busy = f.frame + 3000;
        f.acted = f.frame;
        return;
    }
    // What kind of place it is: 1 open space, 2 a field, 4 an exclusion zone.
    if now.system == system && f.zone != 0 {
        let systems = &cx.logic.content.state.systems;
        let place = systems
            .get(&system)
            .and_then(|s| s.find_zone(f.zone).map(|i| s.zones[i].vignette_type));
        f.say(format!("PLACE {place:?}"));
        f.zone = 0;
    }
    // Through the gates to the job's system.
    if now.system != 0 && now.system != system {
        if f.frame > f.acted + 150 {
            through_a_gate(f, cx, system, now.system);
        }
        return;
    }
    // On to the last place the route names here (lanes left out).
    let to = now
        .objectives
        .iter()
        .rev()
        .find(|o| o.1 == system && length(o.2) > 1.0)
        .map(|o| o.2);
    if let Some(to) = to
        && length(minus(to, at)) > 1500.0
        && f.frame > f.acted + 150
    {
        put(f, cx, to, 500.0);
        f.acted = f.frame;
    }
    if f.frame > f.acted.max(f.since) + 7200 {
        f.left.push(format!("nothing goes on: {}", f.seen));
        f.to(Phase::Over);
    }
}

/// The game saved, as the player's window has the server do it.
fn save(f: &mut Flyer, cx: &mut Cx<'_>) {
    f.turned = true;
    f.saved = game_logic::saves::save_game(cx, PLAYER, SAVE_NAME, None, 0);
    f.say(format!("SAVE {}", f.saved));
}

/// The ship before the first gate or hole on the way from `system` to `to`,
/// told to fly through it.
fn through_a_gate(f: &mut Flyer, cx: &mut Cx<'_>, system: u32, to: u32) {
    let mut seen = BTreeSet::from([system]);
    let mut next = VecDeque::from([(system, 0)]);
    let mut gate = 0;
    while let Some((at, first)) = next.pop_front() {
        if at == to {
            gate = first;
            break;
        }
        for c in game_logic::api::system::enumerate_connections(cx, at, 0).unwrap_or_default() {
            if seen.insert(c.goto_system) {
                next.push_back((c.goto_system, if first == 0 { c.object_id } else { first }));
            }
        }
    }
    let Some((_, at)) = place(cx, gate) else {
        f.say(format!("no way from {system:#x} to {to:#x}"));
        return;
    };
    put(f, cx, at, 1200.0);
    f.lines = Some(format!(
        "wait 20\nselect #{gate}\nwait 5\ncommand USER_MANEUVER_DOCK\n"
    ));
    f.busy = f.frame + 900;
}

/// The ship before the base's dock, on its open side, told to dock with it.
fn bring_to_dock(f: &mut Flyer, cx: &mut Cx<'_>) {
    if let (Some((_, system, _)), Ok(home)) =
        (own_ship(cx), game_logic::api::misc::base_system(cx, f.base))
        && system != home
    {
        through_a_gate(f, cx, system, home);
        return;
    }
    let dock = game_logic::content::random_mission::mission::find_dock_object_id(cx, f.base);
    let (Some((own, ..)), Some(h)) = (own_ship(cx), cx.world.find(dock)) else {
        f.say(format!("no dock {dock:#x} of {:#x} here", f.base));
        return;
    };
    let (_, port, facing) = cx.world.launch_pos(h, 0);
    let m = facing.m;
    let out = |k: f32| {
        Vector::new(
            port.x - m[0][2] * k,
            port.y - m[1][2] * k,
            port.z - m[2][2] * k,
        )
    };
    // A dock that hates the pilot (-0.6 and less) refuses them.
    let vibe = cx.logic.players.get(PLAYER).map_or(-1, |p| p.rep_vibe);
    let feeling = reputation::solar_reputation(cx, dock)
        .and_then(|solar| reputation::attitude(cx, solar, vibe))
        .unwrap_or(f32::NAN);
    f.say(format!(
        "FORCE before the dock {dock:#x}, which feels {feeling}"
    ));
    if let Some(ship) = cx.world.find(own) {
        cx.world.beam_object(ship, out(900.0), Matrix::IDENTITY);
    }
    f.lines = Some(format!(
        "wait 20\nselect #{dock}\nwait 5\ncommand USER_MANEUVER_DOCK\n"
    ));
}

/// Once the job is over for a while: what came of it, and what is left.
fn after(f: &mut Flyer, cx: &mut Cx<'_>) {
    if f.frame < f.since + 600 {
        return;
    }
    f.after = standing(cx, f);
    f.say(format!(
        "STANDING {:?} -> {:?}, reward {}",
        f.before, f.after, f.reward
    ));
    let state = &cx.logic.content.state;
    let docked = state.players.get(&PLAYER).is_some_and(|p| p.base.is_some());
    f.offer = 0;
    f.to(if docked { Phase::Again } else { Phase::Land });
}

/// In the base again: what the job has left, but for the board's own offers.
fn left_over(f: &mut Flyer, cx: &Cx<'_>) {
    for (&id, &(what, state)) in &f.all {
        if cx.world.find(id).is_some() {
            f.left.push(format!("{what} {id:#x}, state {state}"));
        }
    }
    let state = &cx.logic.content.state;
    let offers = state
        .base_visits
        .get(&PLAYER)
        .map_or(0, |v| v.vendor_offers.len());
    let rm = &state.rm;
    for (what, n) in [
        (
            "objective zones",
            rm.objective_zones.len().saturating_sub(offers),
        ),
        ("missions", rm.missions.entries.len().saturating_sub(offers)),
        ("mission objects", rm.runtime.mission_objects as usize),
        (
            "live mission",
            state.players.get(&PLAYER).map_or(0, |p| p.live_mission) as usize,
        ),
    ] {
        f.say(format!("LEFT {what}: {n}"));
        if n != 0 {
            f.left.push(format!("{n} {what}"));
        }
    }
}

/// The mission log's lines and the objective's as the player reads them,
/// each once.
fn read_texts(f: &mut Flyer, cx: &mut Client<'_>) {
    let star = &cx.core.story_star;
    let texts: Vec<_> = star
        .history
        .iter()
        .chain(&star.pending)
        .chain(star.has_last_objective.then_some(&star.last_objective))
        .cloned()
        .collect();
    let Some(ui) = cx.interface.ui_mut() else {
        return;
    };
    for text in texts {
        let line = format_fmt_str_mad_lib(ui.catalogs.as_deref(), &text, 0x1000, true);
        let line = String::from_utf16_lossy(&line);
        if f.texts.insert(line.clone()) {
            f.say(format!("TEXT {line:?}"));
        }
    }
}

/// The client's side, after a frame.
fn client(f: &mut Flyer, cx: &mut Client<'_>, states: &mut States<'_>) {
    read_texts(f, cx);
    if let Some(mut lines) = f.lines.take() {
        f.say(format!("CLIENT {}", lines.trim().replace('\n', "; ")));
        lines.push_str("wait 900000\n");
        if let Some(oracle) = cx.core.oracle.as_mut() {
            oracle.script = OracleScript::start(&lines, "job.txt", "out");
        }
        return;
    }
    let state = states.current();
    match f.phase {
        Phase::Take => {
            if take(f, cx) {
                f.offer = 0;
                f.to(Phase::Launch);
            }
        }
        Phase::Again if f.offer != 0 => {
            if take(f, cx) {
                f.say("ANOTHER job taken");
                f.ended = true;
                f.to(Phase::Over);
            }
        }
        Phase::Launch if f.frame == f.since + 60 => {
            states.set_pending(ClientStateId::Space.raw());
        }
        Phase::Launch if state == Some(EnvironmentKind::Space) && f.frame > f.since + 200 => {
            f.to(Phase::Fly);
        }
        Phase::Dead if f.frame == f.since + 240 => {
            f.lines = Some("clickat LoadAutosaveButton\n".into());
            f.to(Phase::Load);
        }
        Phase::Land if state == Some(EnvironmentKind::Gameflow) => f.to(Phase::Again),
        _ => {}
    }
}

/// The job on the board, taken in its window; whether the server said yes.
fn take(f: &mut Flyer, cx: &mut Client<'_>) -> bool {
    let base = cx.core.location.current_base;
    let Some(link) = cx.core.link.as_ref() else {
        return false;
    };
    let given = !link.receiver.player.best_paths.paths.is_empty();
    let location = &link.receiver.location;
    let input = location.base(base).and_then(|b| {
        b.mission_offers.complete.then(|| MissionVendorInput {
            offers: b.mission_offers.values().cloned().collect(),
            ship_arch_id: 1,
            no_missions_reason: location.vendor_why_empty,
        })
    });
    let Some(ui) = cx.interface.ui_mut() else {
        return false;
    };
    if let Some(board) = ui.find_by_class_name(mission_vendor::CLASS) {
        let window = ui.widget::<NnMissionVendor>(board).unwrap();
        if f.frame == f.busy
            && let Some(accept) = window.accept_button
        {
            let click = neuron_client::ui::tree::Property::FromChild {
                msg: 0x26,
                from: accept,
                value: 0,
            };
            ui.property(board, click);
        }
        return false;
    }
    if f.busy != 0 && f.frame > f.busy + 5 {
        let done = given;
        if done {
            f.busy = 0;
        }
        return done;
    }
    let Some(input) = input else {
        return false;
    };
    if f.busy != 0 || !input.offers.iter().any(|o| o.target_id == f.offer) {
        return false;
    }
    let Some(board) = mission_vendor::open(ui, input) else {
        return false;
    };
    let window = ui.widget::<NnMissionVendor>(board).unwrap();
    let row = window
        .offers
        .iter()
        .position(|o| o.target_id == f.offer)
        .expect("the job on the board");
    let Some(summary) = window.summary_boxes.get(row).copied().flatten() else {
        f.left.push(format!("row {row} is not on the first page"));
        f.to(Phase::Over);
        return false;
    };
    let click = neuron_client::ui::tree::Property::FromChild {
        msg: 0x26,
        from: summary,
        value: 0,
    };
    ui.property(board, click);
    f.busy = f.frame + 30;
    false
}

/// A new pilot docked at the job's base, at its stage of the story.
fn pilot(dir: &Path, job: &Job) -> PathBuf {
    let made = launch_user(dir);
    let save = made.join("Accts").join("SinglePlayer").join("Launch.fl");
    let text = String::from_utf8_lossy(&fs::read(&save).expect("the launch save")).into_owned();
    let mut out = String::new();
    for line in text.lines() {
        match line.split('=').next().unwrap_or_default().trim() {
            // A base's name begins with its system's.
            "system" => out += &format!("system = {}\n", &job.base[..4]),
            "base" => out += &format!("base = {}\n", job.base),
            "locked_gate" => {}
            _ => {
                out += line;
                out.push('\n');
            }
        }
    }
    out += &format!(
        "\n[StoryInfo]\nship_bought = false\nMission = No_Mission\nMissionNum = {}\n\
         delta_worth = 100000000.000000\ndebug = 0\n",
        job.stage
    );
    fs::write(&save, out).expect("the pilot's save");
    made
}

/// The client over `user`, until the job is over or `stop` says so.
fn fly_until(user: &Path, stop: &dyn Fn(&Flyer) -> bool) {
    let mut state = None;
    drive(user, &|s| Box::new(JobSession(s)), &mut |cx, states| {
        FLYER.with_borrow_mut(|f| {
            f.frame = cx.core.frame;
            if states.current() != state {
                state = states.current();
                f.say(format!("STATE {state:?}"));
            }
            client(f, cx, states);
            stop(f) || f.phase == Phase::Over && f.frame > f.since + 60 || f.frame > 25_000
        })
    });
}

fn play(job: Job) {
    if !outdir().join("data").is_dir() {
        println!("notice: outdir/ has no data; nothing was played");
        return;
    }
    let dir = std::env::temp_dir().join(format!("outpost-job-{}-{}", job.name, std::process::id()));
    let user = pilot(&dir, &job);
    FLYER.set(Flyer {
        job: Some(job.clone()),
        ..Flyer::default()
    });
    fly_until(&user, &|f| f.saved);
    if FLYER.with_borrow(|f| f.saved) {
        // The save and nothing else, loaded by a new client.
        let accounts = user.join("Accts").join("SinglePlayer");
        let name = String::from_utf8_lossy(SAVE_NAME);
        let bytes = fs::read(accounts.join(format!("{name}.fl"))).expect("the save");
        assert!(
            bytes
                .windows(15)
                .any(|w| w.eq_ignore_ascii_case(b"[RandomMission]")),
            "the save has the job"
        );
        let again = dir.join("again");
        fs::create_dir_all(&again).expect("a user folder");
        let user = pilot(&again, &job);
        fs::write(
            user.join("Accts").join("SinglePlayer").join("Launch.fl"),
            bytes,
        )
        .expect("the save");
        FLYER.with_borrow_mut(|f| {
            f.saved = false;
            f.frame = 0;
            f.acted = 0;
            f.seen.clear();
            f.to(Phase::Load);
        });
        fly_until(&user, &|_| false);
    }
    let _ = fs::remove_dir_all(&dir);
    let f = FLYER.take();
    println!(
        "{}: {} frames, {:?}, left {:?}",
        job.name, f.frame, f.phase, f.left
    );
    assert!(f.ended, "it came to {:?}: {:?}", f.phase, f.left);
    assert!(f.left.is_empty(), "left: {:?}", f.left);
    // What to do, and what came of it, as the player reads them.
    assert!(f.texts.len() > 3, "{:?}", f.texts);
    for text in &f.texts {
        assert!(!text.trim().is_empty() && !text.contains('%'), "{text:?}");
    }
    let (cash, thanks, hate) = f.before;
    if !matches!(job.way, Way::Left | Way::LootLost) {
        assert_eq!(f.after.0, cash + f.reward, "the pay");
        // 0.9 is the most a job gives.
        let most = (thanks + 0.01).min(0.899);
        assert!(f.after.1 >= most, "the faction's thanks: {:?}", f.after);
        assert!(f.after.2 <= hate, "the enemy's feelings: {:?}", f.after);
    } else {
        assert_eq!(f.after.0, cash, "no pay");
        assert!(f.after.1 <= thanks, "no thanks: {:?}", f.after);
    }
}

/// A job in a line: `<kind 0-5>,<base>,<stage>,<faction in hex, 0 for
/// any>,<friends 0/1>,<in another system 0/1>[,<way>]`.
fn job(line: &str) -> Job {
    let words: Vec<&str> = line.split(',').collect();
    let kind = [
        Kind::Ships,
        Kind::Installation,
        Kind::Target,
        Kind::DestroyLoot,
        Kind::BringLoot,
        Kind::TakeLoot,
    ][words[0].parse::<usize>().expect("a kind")];
    Job {
        name: line.replace(',', "-"),
        kind,
        base: words[1].into(),
        stage: words[2].parse().expect("a stage"),
        group: u32::from_str_radix(words[3].trim_start_matches("0x"), 16).expect("a faction"),
        friends: words[4] == "1",
        elsewhere: words[5] == "1",
        way: match words.get(6).copied() {
            None => Way::Done,
            Some("left") => Way::Left,
            Some("dead") => Way::Dead,
            Some("base") => Way::SavedInBase,
            Some("way") => Way::SavedInTransit,
            Some("fight") => Way::SavedInTheFight,
            Some("loot") => Way::SavedLoaded,
            Some("lost") => Way::LootLost,
            Some(other) => panic!("no way {other}"),
        },
    }
}

/// Every kind in open space, in a field and in an exclusion zone (as far as
/// the story's stage has the kind), each for another faction; then with
/// friends and in another system.
#[test]
#[ignore = "plays job after job, minutes long; run by hand"]
fn a_job_of_every_kind_in_every_kind_of_place() {
    for line in [
        "0,he01_01_Base,2,0,0,0",
        "0,ve01_08_Base,28,0xa73a,0,0",
        "0,or02_04_Base,14,0x1859,0,0",
        "0,he01_14_Base,14,0x7e62,0,0",
        "1,fr08_02_Base,28,0x8576,0,0",
        "1,dm01_03_Base,28,0x46fe,0,0",
        "2,ve05_04_Base,42,0x327f,0,0",
        "2,fr02_02_Base,42,0xe137,0,0",
        "2,fc01_01_Base,42,0xb99c,0,0",
        "3,ve06_03_Base,14,0xd7b3,0,0",
        "3,or03_05_Base,42,0x7220,0,0",
        "3,fc05_01_Base,42,0xa42,0,0",
        "4,or01_02_Base,42,0x4a65,0,0",
        "4,dm02_04_Base,42,0x913f,0,0",
        "4,or06_01_Base,28,0xa978,0,0",
        "5,fr07_02_Base,28,0xe331,0,0",
        "5,he02_04_Base,42,0xf3d7,0,0",
        "5,dm04_05_Base,42,0xad22,0,0",
        "0,he01_01_Base,2,0,1,0",
        "0,ve04_04_Base,14,0x66e6,0,1",
    ] {
        play(job(line));
    }
}

/// Given up on the map, the player killed and the autosave loaded, and
/// saved and loaded at each of its stages.
#[test]
#[ignore = "plays job after job, minutes long; run by hand"]
fn jobs_given_up_lost_and_saved() {
    for line in [
        "0,he01_01_Base,2,0,0,0,left",
        "1,dm01_03_Base,28,0x46fe,0,0,left",
        "2,or01_07_Base,42,0x32f6,0,0,left",
        "0,he01_01_Base,2,0,0,0,dead",
        "4,or01_02_Base,42,0x4a65,0,0,dead",
        "0,ve04_04_Base,14,0x66e6,0,1,dead",
        "0,he01_01_Base,2,0,0,0,base",
        "1,fr08_02_Base,28,0x8576,0,0,base",
        "2,he01_01_Base,2,0,0,0,way",
        "0,he01_01_Base,2,0,0,0,fight",
        "1,dm01_03_Base,28,0x46fe,0,0,fight",
        "2,ve05_01_Base,28,0xc99e,0,0,fight",
        "4,or01_02_Base,42,0x4a65,0,0,loot",
        "4,dm02_04_Base,42,0x913f,0,0,loot",
        "4,or01_02_Base,42,0x4a65,0,0,lost",
        "5,fr07_02_Base,28,0xe331,0,0,lost",
    ] {
        play(job(line));
    }
}

/// `JP_JOB=<line>`, as [`job`] reads it.
#[test]
#[ignore = "played by hand"]
fn the_job_of_the_environment() {
    let Ok(line) = std::env::var("JP_JOB") else {
        println!("notice: JP_JOB is not set; nothing was played");
        return;
    };
    play(job(&line));
}
