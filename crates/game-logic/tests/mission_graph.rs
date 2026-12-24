//! The story missions' trigger graphs: whether each of the fourteen
//! missions can reach its success at all, read off the parsed scripts of
//! `outdir/` without running them.
//!
//! A trigger is **possible** when
//!
//! - it can become active: it is `InitState = ACTIVE`, or a possible
//!   trigger names it in `Act_ActTrig` or `Act_Save` (the trigger a loaded
//!   save starts with), and
//! - its condition can come true after what the possible triggers do: the
//!   comm line is said by that speaker, a ship, solar or loot of the label
//!   is spawned, the watched trigger can have the state, the cut scene is
//!   added, the pop-up with that button is shown, the place exists.
//!
//! The sets only grow, so the walk ends at a fixpoint. It is generous where
//! a player is needed (who can fly anywhere, dock, shoot and wait), so an
//! impossible trigger is a certain finding and a possible one is not a
//! proof: `mission_play.rs` plays the missions.
//!
//! The names are compared as `Content.dll` compares them (the runtime's
//! notes in `content::mission::runtime`): ships without case, spawn
//! records, solars and loot with it.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use game_logic::content::mission::action::Action;
use game_logic::content::mission::condition::Condition;
use game_logic::content::mission::{self, CHAPTERS, MissionScript};
use game_logic::content::players::PlayerState;
use game_logic::selection;
use game_logic::server::{ControllerKind, CreateParams, Cx, Logic, RecordingSink};
use game_sim::data::DataSource;
use game_sim::data::config::{DataConfig, GameData};
use game_sim::object::World;
use game_sim::object::world::{Assets, WorldConfig};
use neuron_core::id::create_id;
use neuron_core::ini::IniReader;
use neuron_core::vfs::Host;
use neuron_server::controller::{self, ControllerId, Priority};

const PLAYER: u32 = 7;
const CONTROLLER_BASE: u32 = 0x00ff_0001;
const ID_MASK: u32 = 0x3fff_ffff;

fn outdir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../outdir")
}

fn started() -> Option<(World, Logic)> {
    let root = outdir();
    let data_dir = root.join("data");
    let config = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini")?;
    let mut data = GameData::new();
    data.load(&Host::new(&data_dir), &config, None);
    let mut world =
        World::new(Arc::new(data), WorldConfig::default()).with_assets(Assets::new(&data_dir));
    let mut logic = Logic::new(Box::new(RecordingSink::default()), 16, true);
    let mut cx = Cx {
        world: &mut world,
        logic: &mut logic,
    };
    for (name, priority) in [
        ("GameSupport", Priority::Highest),
        ("SpaceSupport", Priority::Normal),
        ("BaseSupport", Priority::Normal),
    ] {
        controller::create(
            &mut cx,
            b"Content.dll",
            name.as_bytes(),
            &CreateParams::None,
            priority,
        );
    }
    let text = Host::new(&data_dir)
        .read(b"initialworld.ini")
        .unwrap_or_default();
    let mut reader = IniReader::new();
    reader.open_memory(&text);
    selection::load_world_state(&mut cx, &mut reader);
    Some((world, logic))
}

fn kind(index: usize) -> ControllerKind {
    match index {
        0 => ControllerKind::Mission01a,
        1 => ControllerKind::Mission01b,
        n => ControllerKind::Mission(u8::try_from(n).expect("a chapter index")),
    }
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(neuron_core::hash::c_str(bytes)).into_owned()
}

fn lower(bytes: &[u8]) -> String {
    text(bytes).to_ascii_lowercase()
}

/// What the possible triggers have done so far.
#[derive(Default)]
struct Reached {
    /// Can become active.
    active: BTreeSet<u32>,
    /// Can fire.
    fired: BTreeSet<u32>,
    /// Ships by nickname (lower case) that can be in space, and the labels
    /// of all objects, with how many objects carry each at most once each.
    ships: BTreeSet<String>,
    objects: BTreeSet<String>,
    labels: BTreeMap<u32, BTreeSet<String>>,
    /// Comm lines by text id, with their speakers (lower case; empty for a
    /// voice without a ship).
    lines: BTreeMap<u32, BTreeSet<String>>,
    scenes: BTreeSet<String>,
    buttons: u32,
    encounters: BTreeSet<u32>,
    states: BTreeSet<i32>,
}

struct Mission<'a> {
    name: &'a str,
    s: &'a MissionScript,
    dialogs: &'a BTreeMap<u32, mission::dialog::MissionDialog>,
    /// Every object of the systems' files.
    solars: &'a BTreeSet<u32>,
}

impl Mission<'_> {
    fn trigger(&self, id: u32) -> String {
        self.s
            .triggers
            .get(&id)
            .map_or_else(|| format!("{id:#x}"), |t| text(&t.nickname))
    }

    /// A ship slot comes into space under `nickname`.
    fn ship(r: &mut Reached, group: &[u8], slot: usize, nickname: &[u8], labels: &[u32]) {
        let name = lower(nickname);
        r.ships.insert(name.clone());
        // `FindFormationNpc`: a record's name stands for its leader.
        r.ships.insert(lower(group));
        for &label in labels {
            // By slot: long nicknames are cut to the same text.
            r.labels
                .entry(label)
                .or_default()
                .insert(format!("{} slot {slot}", lower(group)));
        }
    }

    fn act(&self, r: &mut Reached, action: &Action) {
        let o = &self.s.object;
        let same = |a: &[u8], b: &[u8]| neuron_core::hash::c_str(a) == neuron_core::hash::c_str(b);
        match action {
            Action::ActTrig(a) => {
                r.active.insert(a.target_trigger_id);
            }
            Action::Save(a) => {
                r.active.insert(a.save_trigger_id);
            }
            Action::ChangeState(a) => {
                r.states.insert(a.state);
            }
            Action::SpawnShip(a) => {
                if let Some(g) = o.ships.iter().find(|g| same(&g.nickname, &a.name)) {
                    for (n, slot) in g.ships.iter().enumerate() {
                        let renamed = n == 0 && a.rename && a.obj_list != 0;
                        let nickname = if renamed {
                            &a.new_nickname
                        } else {
                            &slot.nickname
                        };
                        Self::ship(r, &g.nickname, n, nickname, &slot.label_ids);
                    }
                }
            }
            Action::SpawnShipRel(a) => {
                for g in &o.ships {
                    if let Some((n, slot)) = g.ships.iter().enumerate().find(|(_, slot)| {
                        same(&slot.nickname, &a.name) || same(&g.nickname, &a.name)
                    }) {
                        let renamed = a.rename && a.obj_list != 0;
                        let nickname = if renamed {
                            &a.new_nickname
                        } else {
                            &slot.nickname
                        };
                        Self::ship(r, &g.nickname, n, nickname, &slot.label_ids);
                    }
                }
            }
            Action::SpawnFormation(a) => {
                if let Some(g) = o.ships.iter().find(|g| same(&g.nickname, &a.name)) {
                    for (n, slot) in g.ships.iter().enumerate() {
                        Self::ship(r, &g.nickname, n, &slot.nickname, &slot.label_ids);
                    }
                }
            }
            Action::SpawnSolar(a) => {
                if let Some(x) = o.solars.iter().find(|x| same(&x.nickname, &a.name)) {
                    r.objects.insert(text(&x.nickname));
                    for &label in &x.label_ids {
                        r.labels.entry(label).or_default().insert(text(&x.nickname));
                    }
                }
            }
            Action::SpawnLoot(a) => {
                if let Some(x) = o.loot.iter().find(|x| same(&x.nickname, &a.name)) {
                    r.objects.insert(text(&x.nickname));
                    for &label in &x.label_ids {
                        r.labels.entry(label).or_default().insert(text(&x.nickname));
                    }
                }
            }
            Action::EnableEnc(a) => self.encounter(r, &a.encounter),
            Action::SendComm(a) => {
                r.lines
                    .entry(a.text_id)
                    .or_default()
                    .insert(lower(&a.sender));
            }
            Action::EtherComm(a) => {
                r.lines.entry(a.text_id).or_default().insert(String::new());
            }
            Action::StartDialog(a) => {
                if let Some(d) = self.dialogs.get(&a.dialog_id) {
                    for line in d.speakers.values().flatten() {
                        r.lines
                            .entry(line.text_id)
                            .or_default()
                            .insert(lower(&line.speaker));
                    }
                }
            }
            Action::AddRtc(a) => {
                r.scenes.insert(lower(&a.path));
            }
            Action::PopUpDialog(a) => r.buttons |= a.buttons,
            _ => {}
        }
    }

    fn encounter(&self, r: &mut Reached, name: &[u8]) {
        for e in &self.s.object.rand_encs {
            if neuron_core::hash::c_str(&e.nickname) != neuron_core::hash::c_str(name) {
                continue;
            }
            r.encounters.insert(create_id(&e.nickname));
            if let Some(p) = &e.params {
                for &label in &p.labels {
                    r.labels
                        .entry(label)
                        .or_default()
                        .insert(format!("encounter {}", text(&e.nickname)));
                }
            }
        }
    }

    /// `GetLabelShipId`.
    fn is_ship(r: &Reached, label: &[u8]) -> bool {
        let label = lower(label);
        label == "player" || r.ships.contains(&label)
    }

    /// `GetLabelObjectId`.
    fn is_object(&self, r: &Reached, label: &[u8]) -> bool {
        Self::is_ship(r, label)
            || r.objects.contains(&text(label))
            || self.solars.contains(&create_id(label))
    }

    /// Why the condition cannot come true, or `None` when it can.
    #[allow(clippy::too_many_lines)]
    fn blocked(&self, r: &Reached, c: &Condition) -> Option<String> {
        let ship =
            |label: &[u8]| (!Self::is_ship(r, label)).then(|| format!("no ship `{}`", text(label)));
        let object = |label: &[u8]| {
            (!self.is_object(r, label)).then(|| format!("no object `{}`", text(label)))
        };
        let unless_empty = |label: &[u8], why: Option<String>| {
            if text(label).is_empty() { None } else { why }
        };
        let place = |id: u32, what: &str| (id & ID_MASK == 0).then(|| format!("no {what}"));
        let labelled = |label: u32| {
            (!r.labels.contains_key(&label)).then(|| format!("nothing with label {label:#x}"))
        };
        match c {
            Condition::CommComplete(c) => {
                let Some(speakers) = r.lines.get(&c.comm_id) else {
                    return Some(format!("line {:#x} is never said", c.comm_id));
                };
                let source = lower(&c.source_label);
                if source.is_empty() {
                    return None;
                }
                if !speakers.contains(&source) {
                    return Some(format!(
                        "line {:#x} is said by {speakers:?}, not by `{source}`",
                        c.comm_id
                    ));
                }
                ship(&c.source_label)
            }
            Condition::Destroyed(c) => {
                if let Some(why) = labelled(c.label) {
                    return Some(why);
                }
                // More kills than objects that ever carry the label. An
                // encounter makes as many as it likes.
                let carriers = &r.labels[&c.label];
                if usize::try_from(c.needed).is_ok_and(|n| n > carriers.len())
                    && !carriers.iter().any(|n| n.starts_with("encounter "))
                {
                    return Some(format!("needs {} of {carriers:?}", c.needed));
                }
                unless_empty(&c.killer_label, ship(&c.killer_label))
            }
            Condition::DistCircle(c) => ship(&c.object_label),
            Condition::DistShip(c) => object(&c.object_a).or_else(|| object(&c.object_b)),
            Condition::DistVec(c) => object(&c.object_label),
            Condition::DistVecLbl(c) => labelled(c.label),
            Condition::EncLaunched(c) => (!r.encounters.contains(&c.encounter_id))
                .then(|| format!("encounter {:#x} is never on", c.encounter_id)),
            Condition::HealthDec(c) => object(&c.object_label)
                .or_else(|| unless_empty(&c.attacker_label, object(&c.attacker_label))),
            Condition::InTradelane(c) => ship(&c.object_label),
            Condition::InZone(c) => ship(&c.object_label),
            Condition::LaunchComplete(c) => ship(&c.ship_label),
            Condition::LocEnter(c) => {
                place(c.location_id, "room").or_else(|| place(c.base_id, "base"))
            }
            Condition::LocExit(c) => {
                place(c.location_id, "room").or_else(|| place(c.base_id, "base"))
            }
            Condition::CharSelect(c) => {
                place(c.location_id, "room").or_else(|| place(c.base_id, "base"))
            }
            Condition::LootAcquired(c) => labelled(c.loot_label).or_else(|| ship(&c.ship_label)),
            Condition::NpcSystemEnter(c) => c.ships.iter().find_map(|e| ship(&e.label)),
            Condition::NpcSystemExit(c) => c.ships.iter().find_map(|e| ship(&e.label)),
            // `inverse` is the condition's keyword, read into the label too
            // (`MissionCnd.cpp`, `CndPlayerManeuver`'s constructor).
            Condition::PlayerManeuver(c) => {
                if c.inverse {
                    None
                } else {
                    unless_empty(&c.target_label, object(&c.target_label))
                }
            }
            Condition::PopUpDialog(c) => (r.buttons & c.button_mask == 0)
                .then(|| format!("no pop-up with button {:#x}", c.button_mask)),
            Condition::ProjHit(c) => object(&c.target_label)
                .or_else(|| unless_empty(&c.shooter_label, object(&c.shooter_label))),
            Condition::ProjHitShipToLbl(c) => labelled(c.target_label)
                .or_else(|| unless_empty(&c.shooter_label, object(&c.shooter_label))),
            Condition::RtcDone(c) => (!r.scenes.contains(&lower(&c.rtc_file)))
                .then(|| format!("scene `{}` is never added", text(&c.rtc_file))),
            Condition::TetherBroke(c) => object(&c.ship_a).or_else(|| object(&c.ship_b)),
            Condition::TlEntered(c) => ship(&c.ship_label)
                .or_else(|| {
                    (!self.solars.contains(&c.ring_a_id))
                        .then(|| format!("no ring `{}`", text(&c.ring_a)))
                })
                .or_else(|| {
                    (!self.solars.contains(&c.ring_b_id))
                        .then(|| format!("no ring `{}`", text(&c.ring_b)))
                }),
            Condition::TlExited(c) => ship(&c.ship_label).or_else(|| {
                [(c.ring_a_id, &c.ring_a), (c.ring_b_id, &c.ring_b)]
                    .into_iter()
                    .find(|(id, _)| id & ID_MASK != 0 && !self.solars.contains(id))
                    .map(|(_, name)| format!("no ring `{}`", text(name)))
            }),
            Condition::WatchTrigger(c) => {
                if !self.s.triggers.contains_key(&c.watched_trigger_id) {
                    return Some(format!("no trigger {:#x} to watch", c.watched_trigger_id));
                }
                let watched = c.watched_trigger_id;
                let on = [create_id(b"ACTIVE"), create_id(b"ON")].contains(&c.wanted_state);
                if on && !r.active.contains(&watched) {
                    return Some(format!("`{}` never becomes active", self.trigger(watched)));
                }
                if c.wanted_state == create_id(b"COMPLETE") && !r.fired.contains(&watched) {
                    return Some(format!("`{}` never fires", self.trigger(watched)));
                }
                None
            }
            Condition::WatchVibe(c) => object(&c.object_a).or_else(|| object(&c.object_b)),
            // The player's part, or always true.
            _ => None,
        }
    }

    fn walk(&self) -> Reached {
        let mut r = Reached::default();
        r.active.extend(self.s.initially_active.keys().copied());
        for e in &self.s.object.rand_encs {
            if e.enabled {
                let name = e.nickname.clone();
                self.encounter(&mut r, &name);
            }
        }
        loop {
            let before = r.fired.len();
            for id in r.active.clone() {
                if r.fired.contains(&id) {
                    continue;
                }
                let Some(t) = self.s.triggers.get(&id) else {
                    continue;
                };
                let Some(c) = &t.condition else { continue };
                if self.blocked(&r, c).is_none() {
                    r.fired.insert(id);
                    for action in &t.actions {
                        self.act(&mut r, action);
                    }
                }
            }
            if r.fired.len() == before {
                return r;
            }
        }
    }
}

/// The triggers that become active and can never fire, in the reference
/// either:
///
/// - Mission 6: two switches other triggers watch. They wait for a player's
///   death by the label `Player`, which no object carries, and are meant to
///   be only on or off.
/// - Mission 8 and 13: slips of the data (`gangster` where the ships have
///   `gangsters`, `GamaWing_1` where none is). Each would say one line.
const NEVER: [(&str, &[&str]); 3] = [
    ("Mission_06", &["bool_cheating", "bool_2ndrace"]),
    (
        "Mission_08",
        &["gangster1", "gangster2", "gangster3", "gangster4"],
    ),
    ("Mission_13", &["gama1_down", "gama2_down"]),
];

/// How many triggers of each mission nothing activates.
const IDLE: [usize; 14] = [36, 18, 16, 14, 45, 19, 17, 12, 10, 7, 104, 17, 61, 26];

/// `SUCCEED` (`mission_state_from_name`).
fn succeed() -> i32 {
    mission::action::mission_state_from_name(b"SUCCEED")
}

#[test]
fn every_mission_can_reach_its_success() {
    let Some((mut world, mut logic)) = started() else {
        println!("outdir/ is missing: no missions");
        return;
    };
    let mut solars = BTreeSet::new();
    for system in world
        .data()
        .universe
        .systems
        .keys()
        .copied()
        .collect::<Vec<_>>()
    {
        for spawn in world.system_solar_spawns(system) {
            solars.insert(spawn.nickname);
        }
    }
    let mut cx = Cx {
        world: &mut world,
        logic: &mut logic,
    };
    let mut state = PlayerState::new(&cx, PLAYER);
    state.system = Some(create_id(b"he01"));
    cx.logic.content.state.players.insert(PLAYER, state);
    let mut report = String::new();
    let mut stuck = Vec::new();
    for (index, (name, _)) in CHAPTERS.iter().enumerate() {
        cx.logic.content.state.mission_dialogs.clear();
        let id = ControllerId(CONTROLLER_BASE + u32::try_from(index).unwrap());
        let script = mission::construct_script(
            &mut cx,
            id,
            kind(index),
            &CreateParams::StoryMission {
                player: PLAYER,
                story: ControllerId::BROADCAST,
            },
        );
        let m = Mission {
            name,
            s: &script,
            dialogs: &cx.logic.content.state.mission_dialogs,
            solars: &solars,
        };
        let r = m.walk();
        let mut never = BTreeSet::new();
        let _ = writeln!(
            report,
            "{}: {} triggers, {} can become active, {} can fire; states {:?}",
            m.name,
            script.triggers.len(),
            r.active.len(),
            r.fired.len(),
            r.states
        );
        for id in r.active.difference(&r.fired) {
            let why = match script.triggers.get(id) {
                None => "is not in the file".to_owned(),
                Some(t) => t.condition.as_ref().map_or_else(
                    || "has no condition".to_owned(),
                    |c| m.blocked(&r, c).unwrap_or_default(),
                ),
            };
            let _ = writeln!(report, "    {}: {why}", m.trigger(*id));
            never.insert(m.trigger(*id).to_ascii_lowercase());
        }
        let idle = script.triggers.keys().filter(|t| !r.active.contains(t));
        let idle: Vec<_> = idle.map(|t| m.trigger(*t)).collect();
        let _ = writeln!(report, "    nothing activates {}: {idle:?}", idle.len());
        let expected: BTreeSet<_> = NEVER
            .iter()
            .filter(|(mission, _)| mission == name)
            .flat_map(|(_, triggers)| triggers.iter().map(|t| (*t).to_owned()))
            .collect();
        assert_eq!(never, expected, "{report}");
        // What nothing activates never runs, in `Content.dll` either:
        // leftovers of the missions' making. A change of the number is a
        // change of the data or of the parsers.
        assert_eq!(idle.len(), IDLE[index], "{name}: {idle:?}");
        if !r.states.contains(&succeed()) {
            stuck.push(m.name.to_owned());
        }
    }
    println!("{report}");
    assert!(stuck.is_empty(), "no success in {stuck:?}\n{report}");
}
