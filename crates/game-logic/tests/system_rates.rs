//! An occupied system runs the same whether other systems are occupied or
//! not: the server's frame (`IServerImpl::ElapseTime`) steps every system
//! that has a player once, and what it runs per frame, not per system,
//! runs once too. Each probe is one object, or one timer, of system A over
//! the original data (`outdir/`), whose course needs no `rand()`; the test
//! compares its value in every frame between a server where only A has a
//! player and one where other systems have players as well. PT255 was a
//! fault of this kind: with players in two systems the doors, bays and
//! turrets of the server moved twice as fast.
//!
//! The frame is 1/30 s. Frames below 0.0051 s share the physics clock of
//! all systems in the reference too (`G_PhySysSimAccumulator`), so they are
//! no test of this.
//!
//! Not here: what an AI decides and what the traffic is made of (both draw
//! `rand()`), the server's wall clock, story missions (single player), a
//! mission's own timers (its heartbeat is the controllers', which
//! SpacePop's stands for), and what no item of the data has: a repair
//! droid and guns that fire in bursts.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

use game_logic::api::space_obj::{self, ShipInfo};
use game_logic::content::players::{PlayerShip, PlayerState};
use game_logic::events::ControllerMessage;
use game_logic::server::{ClientSink, ControllerKind, CreateParams, Cx, Logic};
use game_logic::world::{self, Hooks};
use game_logic::{cargo, equip_fire, munitions, ship};
use game_sim::data::config::{DataConfig, GameData};
use game_sim::data::equip_desc::EquipDesc;
use game_sim::equip::{EquipKind, Fate, SUBOBJ_ID_ROOT, SubObjId, types};
use game_sim::object::damage::{CAUSE_GUN, DamageList};
use game_sim::object::world::{Assets, ProjectileSpawn, ShipSpawn, WorldConfig};
use game_sim::object::{KindData, ObjHandle, ObjectKind, World};
use game_sim::protocol::{CommonMessage, ToClient};
use neuron_core::id::create_id;
use neuron_core::ini::IniReader;
use neuron_core::math::{Matrix, Vector};
use neuron_core::vfs::Host;
use neuron_server::controller::{self, BusHost, Priority};

/// The object updates player 1 was sent.
#[derive(Clone, Default)]
struct Updates(Rc<Cell<u32>>);

impl ClientSink for Updates {
    fn send(&mut self, client: u32, message: ToClient) {
        if client == 1 && matches!(message, ToClient::Common(CommonMessage::UpdateObject(_))) {
            self.0.set(self.0.get() + 1);
        }
    }
}

/// The server's frame.
const DT: f32 = 1.0 / 30.0;
/// The probes start apart from anything of the system.
const BASE: Vector = Vector::new(15000.0, 3000.0, 0.0);
const CARGO_ID: SubObjId = 0x400;
/// The first word of the probe's timer.
const TIMER: u32 = 0x7e57;

fn outdir() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../outdir")
}

fn data() -> Option<Arc<GameData>> {
    let config = DataConfig::read(&Host::new(outdir()), b"OutpostFrontier.ini")?;
    let mut data = GameData::new();
    data.load(&Host::new(outdir().join("data")), &config, None);
    Some(Arc::new(data))
}

fn he01() -> u32 {
    create_id(b"he01")
}

/// What one probe reads after each frame.
type Read = Box<dyn Fn(&mut Cx<'_>) -> f64>;
/// What one probe does before a frame.
type Act = Box<dyn FnMut(&mut Cx<'_>, u32)>;

#[derive(Default)]
struct Probes {
    reads: Vec<(&'static str, Read)>,
    acts: Vec<Act>,
}

impl Probes {
    fn read(&mut self, name: &'static str, read: impl Fn(&mut Cx<'_>) -> f64 + 'static) {
        self.reads.push((name, Box::new(read)));
    }

    fn act(&mut self, act: impl FnMut(&mut Cx<'_>, u32) + 'static) {
        self.acts.push(Box::new(act));
    }
}

fn beside(x: f32, z: f32) -> Vector {
    Vector::new(BASE.x + x, BASE.y, BASE.z + z)
}

fn ship(cx: &mut Cx<'_>, arch: &[u8], loadout: &[u8], at: Vector) -> ObjHandle {
    let mut spawn = ShipSpawn::new(create_id(arch), create_id(loadout), at, Matrix::IDENTITY);
    let mut desc = EquipDesc::new(cx.world.strings());
    desc.id = CARGO_ID;
    desc.arch_id = create_id(b"commodity_luxury_food");
    desc.count = 3;
    spawn.equipment.push(desc);
    let h = cx.world.spawn_ship(he01(), &spawn).expect("the ship");
    ship::rebuild_server_equip(cx, h);
    h
}

/// A bounty hunter's light fighter: a missile launcher, a mine dropper, a
/// counter-measure dropper, guns, a thruster and three units of food.
fn fighter(cx: &mut Cx<'_>, at: Vector) -> ObjHandle {
    let loadout = b"MSN04_Bounty_Hunter_Helion_Light_Fighter";
    ship(cx, b"he_fighter", loadout, at)
}

fn item(cx: &Cx<'_>, h: ObjHandle, mask: u32, seeking: Option<bool>) -> SubObjId {
    let eq = cx.world.get(h).and_then(|o| o.equipped.as_deref()).unwrap();
    eq.equipment
        .traverse(mask, false)
        .into_iter()
        .filter_map(|s| eq.equipment.get(s))
        .map(|e| e.id)
        .find(|&e| {
            seeking.is_none_or(|want| {
                let ammo = cx.world.launcher_projectile(h, e);
                ammo.is_some_and(|p| (p.seeker != 0) == want)
            })
        })
        .expect("the item")
}

fn hit(cx: &mut Cx<'_>, h: ObjHandle, sub: SubObjId, left: f32) {
    let mut list = DamageList::new(CAUSE_GUN, 0, 0);
    list.add_damage_entry(sub, left, Fate::None);
    let mut hooks = Hooks {
        logic: &mut *cx.logic,
    };
    cx.world.apply_damage_list_hooked(h, &list, &mut hooks);
}

fn shield(cx: &Cx<'_>, h: ObjHandle) -> f64 {
    let eq = cx.world.get(h).and_then(|o| o.equipped.as_deref());
    let item = eq.and_then(|eq| eq.equipment.first(types::SHIELD));
    match item.map(|e| &e.kind) {
        Some(EquipKind::Shield(s)) => f64::from(s.hit_pts) + if s.online { 0.0 } else { 0.5 },
        _ => -1.0,
    }
}

/// How many objects of `kind` the system has.
fn count(cx: &Cx<'_>, kind: ObjectKind) -> f64 {
    let of = |h: &ObjHandle| cx.world.get(*h).is_some_and(|o| o.kind == kind && !o.dead);
    cx.world.objects_in(he01()).iter().filter(|h| of(h)).count() as f64
}

/// 1 while the object lives.
fn lives(cx: &Cx<'_>, h: ObjHandle) -> f64 {
    f64::from(u8::from(cx.world.get(h).is_some_and(|o| !o.dead)))
}

/// `session` enters `system` with a ship at `at`.
fn enter(cx: &mut Cx<'_>, session: u32, system: u32, at: Vector) {
    let slot = cx.logic.players.get_mut(session).unwrap();
    slot.client_id = session;
    slot.system_id = system;
    world::add_player(cx, system, session);
    let loadout = create_id(b"li_p_he_fighter_loadout01");
    let mut spawn = ShipSpawn::new(create_id(b"he_fighter"), loadout, at, Matrix::IDENTITY);
    spawn.owner_player = session;
    let h = cx.world.spawn_ship(system, &spawn).expect("the ship");
    let id = cx.world.get(h).unwrap().simple.id;
    cx.logic.players.get_mut(session).unwrap().ship_object_id = id;
    let _ = cx.logic.objects.entry(cx.world, h);
}

/// `session` leaves he01, its ship with it.
fn leave(cx: &mut Cx<'_>, session: u32) {
    world::player_switched_out(cx, he01(), session, 0);
    let slot = cx.logic.players.get_mut(session).unwrap();
    slot.system_id = 0;
    slot.ship_object_id = 0;
}

/// The players of he01, one at each thing that is only updated near a
/// player.
const STATION: u32 = 1;
const GATE: u32 = 5;
/// A player whose ship Content knows, in no session.
const DOCKING: u32 = 6;

/// The first jump gate of he01.
fn gate(cx: &Cx<'_>) -> ObjHandle {
    let opens = |h: &ObjHandle| match &cx.world.get(*h).unwrap().data {
        KindData::Solar(s) => s.gate_anim.is_some(),
        _ => false,
    };
    let mut all = cx.world.objects_in(he01()).into_iter();
    all.find(opens).expect("a jump gate")
}

fn station(cx: &Cx<'_>) -> ObjHandle {
    cx.world.find(create_id(b"he01_11")).expect("he01_11")
}

/// The players of he01 come, beside the station and the gate.
fn arrive(cx: &mut Cx<'_>) {
    for (session, h) in [(STATION, station(cx)), (GATE, gate(cx))] {
        let at = cx.world.get(h).unwrap().engine.position;
        enter(cx, session, he01(), Vector::new(at.x + 2000.0, at.y, at.z));
    }
}

/// The doors, which `AnimDB::Update` moves: a station's berth and a jump
/// gate, both opened and closed again, a ship's bay, a turret's joint.
fn doors(cx: &mut Cx<'_>, p: &mut Probes) {
    let station = station(cx);
    let points = &cx
        .world
        .get(station)
        .unwrap()
        .as_equipped()
        .unwrap()
        .docking_points;
    let berth = points
        .iter()
        .position(|d| d.playback.is_some())
        .expect("a berth with a door");
    p.act(move |cx, frame| {
        if frame == 10 || frame == 600 {
            cx.world.activate_docking_point(station, frame == 10, berth);
        }
    });
    p.read("berth door", move |cx| {
        let points = &cx
            .world
            .get(station)
            .unwrap()
            .as_equipped()
            .unwrap()
            .docking_points;
        f64::from(points[berth].playback.unwrap().time)
    });
    let gate = gate(cx);
    p.act(move |cx, frame| {
        if frame == 10 || frame == 600 {
            cx.world.activate_gate(gate, frame == 10);
        }
    });
    p.read("gate door", move |cx| {
        match &cx.world.get(gate).unwrap().data {
            KindData::Solar(s) => f64::from(s.gate_anim.map_or(-1.0, |a| a.time)),
            _ => -1.0,
        }
    });
    let trader = fighter(cx, beside(0.0, 0.0));
    p.act(move |cx, frame| {
        if frame == 10 {
            cx.world.open_bay(trader);
        } else if frame == 600 {
            cx.world.close_bay(trader);
        }
    });
    p.read("bay door", move |cx| {
        let s = cx.world.get(trader).unwrap().as_ship().unwrap();
        f64::from(s.bay_anim.map_or(-1.0, |a| a.time))
    });
}

/// A ship's own quantities.
fn ships(cx: &mut Cx<'_>, p: &mut Probes) {
    // The shield down to a third, and one shot off.
    for (name, share, x) in [("shield", 0.6, 300.0), ("shield rebuilt", 0.0, 600.0)] {
        let h = fighter(cx, beside(x, 0.0));
        let id = item(cx, h, types::SHIELD, None);
        let full = shield(cx, h);
        hit(cx, h, id, (full * share) as f32);
        p.read(name, move |cx| shield(cx, h));
    }
    let h = fighter(cx, beside(900.0, 0.0));
    cx.world
        .get_mut(h)
        .unwrap()
        .as_equipped_mut()
        .unwrap()
        .power = 0.0;
    p.read("energy", move |cx| {
        f64::from(cx.world.get(h).unwrap().as_equipped().unwrap().power)
    });
    // The thrusters' energy coming back, and the way flown with them.
    let h = fighter(cx, beside(1100.0, 0.0));
    let flight = &mut cx.world.get_mut(h).unwrap().as_ship_mut().unwrap().flight;
    flight.thrust_power = 0.0;
    p.read("thruster energy", move |cx| {
        f64::from(
            cx.world
                .get(h)
                .unwrap()
                .as_ship()
                .unwrap()
                .flight
                .thrust_power,
        )
    });
    let h = fighter(cx, beside(1200.0, 0.0));
    equip_fire::set_thrusters_active(cx, h, true, 0);
    p.read("way flown", move |cx| {
        let z = cx.world.get(h).unwrap().engine.position.z;
        f64::from(BASE.z) - f64::from(z)
    });
    // A gun held down.
    let h = fighter(cx, beside(1500.0, 0.0));
    let gun = item(cx, h, types::GUN, Some(false));
    p.act(move |cx, frame| {
        if frame < 900 {
            let aim = Vector::new(BASE.x + 1500.0, BASE.y, BASE.z - 1000.0);
            equip_fire::fire_weapons(cx, h, &[gun], Some(aim), 0);
        }
    });
    p.read("shots", move |cx| {
        let of = cx.logic.objects.get(h);
        let gun = of.and_then(|o| o.server_equip.iter().find(|s| s.equip == gun));
        f64::from(gun.and_then(|s| s.launcher()).map_or(0, |l| l.fire_count))
    });
    p.read("bullets", |cx| count(cx, ObjectKind::Beam));
    // A gun on a joint, turning to a point beside the bow and back.
    let h = fighter(cx, beside(1800.0, 0.0));
    let guns = cx.world.unguided_guns(h);
    let joint = move |cx: &Cx<'_>, gun: SubObjId| {
        let eq = cx.world.get(h).unwrap().as_equipped().unwrap();
        match eq.equipment.by_id(gun).map(|e| &e.kind) {
            Some(EquipKind::Gun(g)) => (g.yaw, g.pitch),
            _ => panic!("not a gun"),
        }
    };
    let gun = guns.into_iter().find(|&g| joint(cx, g).0.is_bound());
    let gun = gun.expect("a gun on a joint");
    p.act(move |cx, frame| {
        let side = if frame / 300 % 2 == 0 { 60.0 } else { -60.0 };
        let point = Vector::new(BASE.x + 1800.0 + side, BASE.y + 40.0, BASE.z - 400.0);
        cx.world.gun_set_target_point(h, gun, point);
    });
    p.read("turret", move |cx| {
        let (yaw, pitch) = joint(cx, gun);
        f64::from(yaw.current) * 1000.0 + f64::from(pitch.current)
    });
}

/// A ship thrown into he01's lane at ring 16, on to its end: the way it has
/// made and the lane's own clock.
fn lane(cx: &mut Cx<'_>, p: &mut Probes) {
    let ring = |cx: &Cx<'_>, n: u32| {
        let name = format!("he01_Trade_Lane_Ring_{n}");
        cx.world.find(create_id(name.as_bytes())).expect("the ring")
    };
    let (from, to) = (ring(cx, 16), ring(cx, 17));
    let (at, _) = cx.world.hardpoint_world(from, b"HpRightLane").unwrap();
    let h = fighter(cx, at);
    p.act(move |cx, frame| {
        if frame == 5 {
            let go = game_logic::tradelane::go_tradelane(cx, h, Some(from), Some(to), false, 0.0);
            assert_eq!(go, 0);
        }
    });
    p.read("lane", move |cx| {
        let at = cx.world.get(h).unwrap().engine.position;
        f64::from(at.x) + f64::from(at.z)
    });
    p.read("lane's clock", move |cx| {
        cx.world
            .lane_state(h)
            .map_or(-1.0, |l| f64::from(l.elapsed) + f64::from(l.ramp))
    });
}

/// he01's mine field around a ship, which leaves it after two seconds: the
/// mines in the world.
fn mines(cx: &mut Cx<'_>, p: &mut Probes) {
    let inside = Vector::new(81640.0, 0.0, -5950.0);
    let h = fighter(cx, inside);
    p.act(move |cx, frame| {
        if frame == 60 {
            let away = Vector::new(inside.x, inside.y + 30000.0, inside.z);
            cx.world.beam_object(h, away, Matrix::IDENTITY);
        }
    });
    p.read("mine field", |cx| count(cx, ObjectKind::Asteroid));
    let h = fighter(cx, Vector::new(inside.x, inside.y, inside.z - 3000.0));
    p.read("mines' recharge", move |cx| {
        let of = |h: ObjHandle| match &cx.world.get(h)?.data {
            KindData::Asteroid(a) => a.armed.as_ref().map(|m| f64::from(m.recharge_timer)),
            _ => None,
        };
        let sum: f64 = cx.world.objects_in(he01()).into_iter().filter_map(of).sum();
        sum + f64::from(cx.world.get(h).map_or(0.0, |o| o.simple.hit_pts))
    });
}

/// What lives for a time.
fn lifetimes(cx: &mut Cx<'_>, p: &mut Probes) {
    let launch = |arch: &[u8], x: f32| ProjectileSpawn {
        archetype: create_id(arch),
        owner: 0,
        position: beside(x, 0.0),
        orientation: Matrix::IDENTITY,
        velocity: Vector::ZERO,
        target: None,
        angular_velocity: Vector::ZERO,
    };
    let mine = munitions::create_mine(cx, he01(), &launch(b"mine01_mark01_ammo", 3000.0));
    let mine = mine.expect("the mine");
    p.read("mine", move |cx| lives(cx, mine));
    let cm = launch(b"ge_s_cm_01_ammo", 3300.0);
    let cm = munitions::create_counter_measure(cx, he01(), &cm).expect("the counter-measure");
    p.read("counter-measure", move |cx| lives(cx, cm));
    // A missile fired at nothing.
    let h = fighter(cx, beside(3600.0, 0.0));
    let launcher = item(cx, h, types::GUN, Some(true));
    p.act(move |cx, frame| {
        if frame == 200 {
            let aim = Vector::new(BASE.x + 3600.0, BASE.y, BASE.z - 1000.0);
            equip_fire::fire_weapons(cx, h, &[launcher], Some(aim), 0);
        }
    });
    p.read("missiles", |cx| count(cx, ObjectKind::Guided));
    // A unit of food thrown out through the bay, and what is left in the
    // hold.
    let h = fighter(cx, beside(3900.0, 0.0));
    p.act(move |cx, frame| {
        if frame == 20 {
            assert_eq!(cargo::jettison(cx, h, CARGO_ID, 1, 0), 0);
        }
    });
    p.read("loot", |cx| count(cx, ObjectKind::Loot));
    p.read("food's state", move |cx| {
        let eq = cx.world.get(h).unwrap().as_equipped().unwrap();
        match eq.equipment.by_id(CARGO_ID).map(|e| &e.kind) {
            Some(EquipKind::Cargo(c)) => f64::from(c.count) * 1000.0 + f64::from(c.hit_pts),
            _ => -1.0,
        }
    });
    // A transport shot dead, which its fuse takes a time to break up.
    let h = ship(cx, b"ge_transport", b"ge_transport", beside(4500.0, 0.0));
    p.act(move |cx, frame| {
        if frame == 30 {
            hit(cx, h, SUBOBJ_ID_ROOT, 0.0);
        }
    });
    p.read("transport", move |cx| lives(cx, h));
}

/// A zone that hurts, and the timers of Content and the observers.
fn timers(cx: &mut Cx<'_>, p: &mut Probes) {
    let zone = cx
        .world
        .data()
        .universe
        .system_zones(he01())
        .filter(|z| z.damage > 0.0)
        .min_by(|a, b| a.radius().total_cmp(&b.radius()))
        .map(|z| z.pos)
        .expect("a zone that hurts");
    let h = ship(cx, b"he_fighter", b"li_p_he_fighter_loadout01", zone);
    p.read("zone damage", move |cx| {
        let of = cx.logic.objects.get(h).and_then(|o| o.ship.as_ref());
        of.map_or(-1.0, |s| {
            f64::from(s.accumulated_damage) + f64::from(s.accumulated_damage_time)
        })
    });
    p.read("game time", |cx| cx.logic.content.state.game_time);
    // The end of a line a player hears, which the comm system sends itself.
    let line = game_logic::content::gcs::DelayedMessage {
        system: he01(),
        speaker: 0,
        listener: 0,
        text: 0,
        elapsed: 0.0,
        delay: 25.0,
    };
    cx.logic.content.state.gcs.delayed.push(line);
    p.read("comm line", |cx| {
        let line = cx.logic.content.state.gcs.delayed.first();
        line.map_or(-1.0, |l| f64::from(l.elapsed))
    });
    // A timer of the controllers (`pub::SetTimer`).
    let to = cx.logic.content.state.space_support;
    let set = cx.bus().set_timer(to, TIMER, 0, 25.0);
    assert!(set.is_ok());
    p.read("controller's timer", |cx| {
        let timer = cx.bus().timers().iter().find(|t| t.param1 == TIMER);
        timer.map_or(-1.0, |t| f64::from(t.remaining))
    });
    // A ship in its death sequence.
    let at = beside(5000.0, 0.0);
    let h = ship(cx, b"he_fighter", b"li_p_he_fighter_loadout01", at);
    p.act(move |cx, frame| {
        let entry = cx.logic.objects.entry_mut(h).and_then(|o| o.ship.as_mut());
        if let Some(s) = entry
            && frame == 5
        {
            s.death_sequence_obj_id = 0xabc;
            s.death_sequence_timer = 12.0;
        }
    });
    p.read("death sequence", move |cx| {
        let of = cx.logic.objects.get(h).and_then(|o| o.ship.as_ref());
        of.map_or(-1.0, |s| f64::from(s.death_sequence_timer))
    });
    p.read("time played", |cx| {
        f64::from(cx.logic.content.state.players[&1].stats.total_time_played)
    });
    p.read("observer's clock", |cx| {
        let systems = &cx.logic.server_world.systems;
        let of = systems[&he01()].observers.iter().find(|o| o.player == 1);
        of.map_or(-1.0, |o| o.elapsed_time)
    });
}

/// A ship cleared to dock that is gone without a word: Content's queue
/// drops it after 90 s of its game time. Another flies past the station's
/// player, who is told where it is.
fn dock_queue(cx: &mut Cx<'_>, p: &mut Probes) {
    let station = station(cx);
    let at = cx.world.get(station).unwrap().engine.position;
    let make = |cx: &mut Cx<'_>, x: f32, y: f32, z: f32| {
        let info = ShipInfo::new(
            cx.logic.content.state.space_support.0,
            he01(),
            create_id(b"he_fighter"),
            create_id(b"MSN04_Bounty_Hunter_Helion_Light_Fighter"),
            Vector::new(at.x + x, at.y + y, at.z + z),
            Matrix::IDENTITY,
        );
        space_obj::create(cx, &info).expect("the ship is made")
    };
    let ship = make(cx, 600.0, 1500.0, 0.0);
    let target = cx.world.get(station).unwrap().simple.id;
    known(cx, DOCKING, ship);
    p.act(move |cx, frame| {
        if frame == 40 {
            assert_eq!(space_obj::dock_request(cx, ship, target), 0);
        } else if frame == 60 {
            // An NPC's entry times out, a player's does not.
            let queues = &mut cx.logic.content.state.dock_queues;
            queues.docking.entries[0].no_timeout = false;
            cx.logic.content.state.players.remove(&DOCKING);
            let h = cx.world.find(ship).expect("the ship");
            cx.world.destroy(h, 0);
        }
    });
    p.read("dock queue", |cx| {
        let entries = &cx.logic.content.state.dock_queues.docking.entries;
        entries.iter().map(|e| 1.0 + e.time).sum()
    });
    let past = make(cx, 2000.0, 500.0, 3000.0);
    let past = cx.world.find(past).expect("the ship");
    equip_fire::set_thrusters_active(cx, past, true, 0);
}

/// Each probe's value after each frame.
type Course = BTreeMap<&'static str, Vec<f64>>;

/// The frames of a run.
const FRAMES: u32 = 3000;
/// The frames he01 is empty in, in a run where its players leave.
const EMPTY: std::ops::Range<u32> = 605..1000;

/// The server's start: Content's controllers (and `extra`), the initial
/// world and he01.
fn start(cx: &mut Cx<'_>, extra: &[&str]) {
    let mut names = vec![
        ("GameSupport", Priority::Highest),
        ("SpaceSupport", Priority::Normal),
        ("BaseSupport", Priority::Normal),
    ];
    names.extend(extra.iter().map(|n| (*n, Priority::Normal)));
    for (name, priority) in names {
        let params = CreateParams::None;
        controller::create(cx, b"Content.dll", name.as_bytes(), &params, priority);
    }
    let text = std::fs::read(outdir().join("data/initialworld.ini")).unwrap_or_default();
    let mut reader = IniReader::new();
    reader.open_memory(&text);
    game_logic::selection::load_world_state(cx, &mut reader);
    world::load(cx, he01());
}

/// Content knows `player` and its ship in he01 (`FContentPlayerShip`).
fn known(cx: &mut Cx<'_>, player: u32, ship: u32) {
    let mut state = PlayerState::new(cx, player);
    let berths = vec![create_id(b"can_use_berths")];
    let arch = create_id(b"he_fighter");
    state.ship = Some(PlayerShip::new(ship, arch, berths, Some(he01())));
    state.system = Some(he01());
    let content = &mut cx.logic.content.state;
    content.players.insert(player, state);
    let record = content.systems.get_mut(&he01()).expect("he01's record");
    record.add_player(player);
}

/// A run of the server whose players are in he01, all the time or but for
/// [`EMPTY`], and in `others`.
fn run(data: &Arc<GameData>, others: &[&[u8]], leaves: bool) -> Course {
    let assets = Assets::new(outdir().join("data"));
    let mut world = World::new(Arc::clone(data), WorldConfig::default()).with_assets(assets);
    let updates = Updates::default();
    let mut logic = Logic::new(Box::new(updates.clone()), 8, true);
    let mut cx = Cx {
        world: &mut world,
        logic: &mut logic,
    };
    start(&mut cx, &[]);
    arrive(&mut cx);
    let state = PlayerState::new(&cx, STATION);
    cx.logic.content.state.players.insert(STATION, state);
    let mut probes = Probes::default();
    for set_up in [doors, ships, lane, lifetimes, mines, timers, dock_queue] {
        set_up(&mut cx, &mut probes);
    }
    let sent = updates.0;
    probes.read("object updates", move |_| f64::from(sent.get()));
    for (session, name) in (2..).zip(others) {
        enter(&mut cx, session, create_id(name), BASE);
    }
    let mut course = Course::new();
    for frame in 0..FRAMES {
        if leaves && frame == EMPTY.start {
            leave(&mut cx, STATION);
            leave(&mut cx, GATE);
        } else if leaves && frame == EMPTY.end {
            arrive(&mut cx);
        }
        for act in &mut probes.acts {
            act(&mut cx, frame);
        }
        cx.world.update_global_time(f64::from(DT));
        neuron_server::tick::elapse_time(&mut cx, DT, f64::from(DT));
        for (name, read) in &probes.reads {
            course.entry(name).or_default().push(read(&mut cx));
        }
    }
    course
}

/// Where two runs differ: each probe's first frame.
fn differences(one: &Course, other: &Course) -> Vec<String> {
    let first = |(name, course): (&&str, &Vec<f64>)| {
        let with = &other[*name];
        let at = (0..course.len()).find(|&i| course[i] != with[i])?;
        Some(format!(
            "{name} from frame {at}: {} and {}",
            course[at], with[at]
        ))
    };
    one.iter().filter_map(first).collect()
}

#[test]
fn a_system_runs_the_same_with_players_in_others() {
    let Some(data) = data() else {
        println!("outdir/ is missing: no systems to run");
        return;
    };
    let start = std::time::Instant::now();
    let others: [&[u8]; 2] = [b"he02", b"ve04"];
    let alone = run(&data, &[], false);
    for (name, course) in &alone {
        let changes = course.windows(2).filter(|w| w[0] != w[1]).count();
        let end = course.last().unwrap();
        let last = course.windows(2).rposition(|w| w[0] != w[1]);
        println!(
            "{name}: {} -> {end}, {changes} changes, the last in frame {}",
            course[0],
            last.map_or(0, |at| at + 1)
        );
        assert!(changes > 0, "{name} shows nothing");
    }
    let wrong = differences(&alone, &run(&data, &others, false));
    println!("two runs: {:?}", start.elapsed());
    assert!(wrong.is_empty(), "alone and with others: {wrong:#?}");
}

/// he01 empties for a while. Nothing steps an empty system
/// (`Server_StepSystems` walks the players), so its objects stand still
/// until a player comes back; what the server runs once a frame, whoever
/// is where, goes on: `AnimDB::Update` ends the doors' movement (the
/// gate's waits, since the gate itself counts the time before it closes),
/// the controllers and their timers run. Both hold whether the server is
/// empty or others stay on it.
#[test]
fn an_empty_system_stands_still_whoever_is_elsewhere() {
    let Some(data) = data() else {
        println!("outdir/ is missing: no systems to run");
        return;
    };
    let nobody = run(&data, &[], true);
    let elsewhere = run(&data, &[b"he02"], true);
    let gap = EMPTY.start as usize + 1..EMPTY.end as usize;
    let moving: Vec<&str> = nobody
        .iter()
        .filter(|(_, c)| c[gap.clone()].windows(2).any(|w| w[0] != w[1]))
        .map(|(name, _)| *name)
        .collect();
    assert_eq!(
        moving,
        [
            "bay door",
            "berth door",
            "comm line",
            "controller's timer",
            "game time",
            "time played",
        ]
    );
    let wrong = differences(&nobody, &elsewhere);
    assert!(wrong.is_empty(), "nobody and others: {wrong:#?}");
}

thread_local! {
    static BEATS: Cell<u32> = const { Cell::new(0) };
}

/// The frames SpacePop's heartbeats come in, which bring he01's traffic,
/// and whether they brought any.
fn traffic(data: &Arc<GameData>, others: &[&[u8]]) -> (Vec<u32>, bool) {
    BEATS.set(0);
    let assets = Assets::new(outdir().join("data"));
    let mut world = World::new(Arc::clone(data), WorldConfig::default()).with_assets(assets);
    let mut logic = Logic::new(Box::new(Updates::default()), 8, true);
    logic.deliver_hook = Some(|_, _, kind, message| {
        let beat = matches!(message, ControllerMessage::Heartbeat { .. });
        if beat && kind == ControllerKind::SpacePop {
            BEATS.set(BEATS.get() + 1);
        }
    });
    let mut cx = Cx {
        world: &mut world,
        logic: &mut logic,
    };
    start(&mut cx, &["SpacePop"]);
    let at = Vector::new(5541.0, 0.0, -49500.0);
    enter(&mut cx, STATION, he01(), at);
    let ship = cx.logic.players.get(STATION).unwrap().ship_object_id;
    known(&mut cx, STATION, ship);
    for (session, name) in (2..).zip(others) {
        enter(&mut cx, session, create_id(name), BASE);
    }
    let mut frames = Vec::new();
    for frame in 0..1000 {
        let before = BEATS.get();
        cx.world.update_global_time(f64::from(DT));
        neuron_server::tick::elapse_time(&mut cx, DT, f64::from(DT));
        if BEATS.get() != before {
            frames.push(frame);
        }
    }
    let pop = cx.logic.content.state.space_pop;
    let mut ships = cx.logic.content.state.npc_ships.values();
    (frames, ships.any(|s| s.is_space_pop_ship(pop)))
}

#[test]
fn the_traffic_comes_as_often_with_players_in_others() {
    let Some(data) = data() else {
        println!("outdir/ is missing: no traffic");
        return;
    };
    let alone = traffic(&data, &[]);
    println!("SpacePop's heartbeats in frames {:?}", alone.0);
    assert!(alone.0.len() > 5 && alone.1, "{alone:?}");
    assert_eq!(alone, traffic(&data, &[b"he02", b"ve04"]));
}
