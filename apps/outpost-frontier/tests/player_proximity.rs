//! The proximity events of a single-player flight, end to end on the
//! original data (`outdir/`, decision O15). The physics of the shared world
//! is stepped by the client's frame (`game_app::space_frame::simulate`), so
//! what enters and leaves the phantoms is found there: a missile's fuse
//! (`Guided::added`), a field mine (`MedMine::added`, `deleted`), a dropped
//! mine (`Mine::added`) and the server's own phantoms, whose events the
//! server's next tick gives to the controllers (`Server_PumpPhantomEvents`).

#[path = "support/flight.rs"]
mod flight;

use std::cell::RefCell;

use flight::{AT, Flight};
use game_app::objects::ClientObjectKind;
use game_app::session::Session;
use game_logic::api::phantom;
use game_logic::equip_fire::{GuidedLaunch, create_guided};
use game_logic::events::{ControllerMessage, PhantomKey};
use game_logic::munitions;
use game_sim::equip::{EquipKind, SUBOBJ_ID_NONE};
use game_sim::object::world::{ProjectileSpawn, ShipSpawn};
use game_sim::object::{KindData, ObjHandle, World};
use neuron_core::id::create_id;
use neuron_core::math::{Matrix, Vector};

thread_local! {
    /// `PhantomEnter` (true) and `PhantomExit` as the bus delivers them:
    /// the object and the phantom.
    static PHANTOMS: RefCell<Vec<(bool, u32, u32)>> = const { RefCell::new(Vec::new()) };
}

fn id(world: &World, h: ObjHandle) -> u32 {
    world.get(h).unwrap().simple.id
}

/// The ship's hull and shield points.
fn points(world: &World, ship: ObjHandle) -> f32 {
    let o = world.get(ship).expect("the ship");
    let shields = o.equipped.as_deref().unwrap().equipment.iter();
    let shields = shields.map(|e| match &e.kind {
        EquipKind::Shield(s) => s.hit_pts,
        _ => 0.0,
    });
    o.simple.hit_pts + shields.sum::<f32>()
}

/// An NPC's fighter at `at`; its id.
fn npc(f: &mut Flight, at: Vector) -> (ObjHandle, u32) {
    let spawn = ShipSpawn::new(
        create_id(b"he_fighter"),
        create_id(b"li_p_he_fighter_loadout01"),
        at,
        Matrix::IDENTITY,
    );
    let he01 = f.he01;
    let h = f.session.host().world.spawn_ship(he01, &spawn);
    let h = h.expect("the NPC's ship");
    f.register(h, ClientObjectKind::Ship);
    let id = id(&f.session.host().world, h);
    (h, id)
}

/// A missile of `owner`, 80 m behind `at` and flying through it along -z
/// at `speed`.
fn missile(f: &mut Flight, owner: u32, at: Vector, speed: f32) -> ObjHandle {
    let launch = GuidedLaunch {
        spawn: ProjectileSpawn {
            archetype: create_id(b"missile01_mark01_ammo"),
            owner,
            position: Vector::new(at.x, at.y, at.z + 80.0),
            orientation: Matrix::IDENTITY,
            velocity: Vector::new(0.0, 0.0, -speed),
            target: None,
            angular_velocity: Vector::ZERO,
        },
        equip: SUBOBJ_ID_NONE,
        target_id: 0,
        target_sub: 0,
    };
    let he01 = f.he01;
    let h = create_guided(&mut f.session.host().cx(), he01, &launch).expect("the missile");
    f.register(h, ClientObjectKind::Guided);
    h
}

/// What a munition near the player's ship came to.
#[derive(Debug)]
struct Pass {
    /// The frame it ended in and how far it then was from the ship.
    ended: Option<(u32, f32)>,
    /// The hits on anything (`Slot1a4`).
    hits: usize,
    /// The points the ship lost, one entry for each frame that took some.
    losses: Vec<f32>,
}

/// `frames` frames with `munition` in flight.
fn fly(f: &mut Flight, munition: ObjHandle, frames: u32) -> Pass {
    f.hits = Default::default();
    let mut pass = Pass {
        ended: None,
        hits: 0,
        losses: Vec::new(),
    };
    let ship = f.ship;
    let mut last = points(f.session.world_ref(), ship);
    let mut distance = 0.0;
    for frame in 0..frames {
        f.frame();
        let world = f.session.world_ref();
        let at = world.get(ship).unwrap().engine.position;
        match world.get(munition).filter(|o| !o.dead) {
            Some(o) => {
                let p = o.engine.position;
                let d = [p.x - at.x, p.y - at.y, p.z - at.z];
                distance = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
            }
            None => pass.ended = pass.ended.or(Some((frame, distance))),
        }
        let now = points(world, ship);
        if now < last {
            pass.losses.push(last - now);
        }
        last = now;
    }
    pass.hits = f.hits.munitions.len();
    pass
}

/// 5 m above `AT`: the missile clears the fighter's hull there, and its
/// 4 m fuse does not.
const PAST: Vector = Vector::new(AT.x, AT.y + 5.0, AT.z);

#[test]
fn an_npcs_missile_explodes_as_it_passes_the_player() {
    let Some(mut f) = Flight::start("proximity-missile", AT) else {
        return;
    };
    let (_, owner) = npc(&mut f, Vector::new(AT.x, AT.y + 500.0, AT.z + 2000.0));
    let missile = missile(&mut f, owner, PAST, 60.0);
    let pass = fly(&mut f, missile, 90);
    println!("{pass:?}");
    let (_, distance) = pass.ended.expect("the fuse set the missile off");
    assert!(distance < 20.0, "beside the ship: {distance} m");
    assert_eq!(pass.hits, 0, "it touched nothing");
    assert_eq!(pass.losses.len(), 1, "one explosion: {:?}", pass.losses);
}

#[test]
fn a_missile_spares_its_owner_while_the_owner_is_safe() {
    let Some(mut f) = Flight::start("proximity-owner", AT) else {
        return;
    };
    let owner = f.link.receiver.player.character_id;
    let safe = |f: &mut Flight, m: ObjHandle, seconds: f32| {
        let Some(KindData::Guided(g)) = f.session.world().get_mut(m).map(|o| &mut o.data) else {
            panic!("a missile");
        };
        g.projectile.owner_safe_time = seconds;
    };
    let first = missile(&mut f, owner, PAST, 60.0);
    safe(&mut f, first, 10.0);
    let pass = fly(&mut f, first, 90);
    println!("safe: {pass:?}");
    assert!(pass.ended.is_none() && pass.losses.is_empty());
    // Once the time runs out the missile touches him (`CGuided::
    // expire_safe_time` empties the body's collision group; the fuse keeps
    // the owner's, so it never sees him, as in the C++).
    let second = missile(&mut f, owner, AT, 60.0);
    safe(&mut f, second, 0.1);
    let pass = fly(&mut f, second, 90);
    println!("not safe: {pass:?}");
    assert!(pass.ended.is_some_and(|(_, d)| d < 20.0));
    assert_eq!((pass.hits, pass.losses.len()), (1, 1));
}

#[test]
fn a_missile_that_hits_the_player_explodes_once() {
    let Some(mut f) = Flight::start("proximity-hit", AT) else {
        return;
    };
    let (_, owner) = npc(&mut f, Vector::new(AT.x, AT.y + 500.0, AT.z + 2000.0));
    // Fast enough to touch the ship in the step its fuse reaches it.
    let missile = missile(&mut f, owner, AT, 500.0);
    let pass = fly(&mut f, missile, 90);
    println!("{pass:?}");
    assert!(pass.ended.is_some());
    assert_eq!(pass.hits, 1, "one hit");
    assert_eq!(pass.losses.len(), 1, "one explosion: {:?}", pass.losses);
}

#[test]
fn an_npcs_dropped_mine_finds_the_player() {
    let Some(mut f) = Flight::start("proximity-mine", AT) else {
        return;
    };
    let (_, owner) = npc(&mut f, Vector::new(AT.x, AT.y + 500.0, AT.z + 2000.0));
    let spawn = ProjectileSpawn {
        archetype: create_id(b"mine01_mark01_ammo"),
        owner,
        position: Vector::new(AT.x, AT.y, AT.z + 60.0),
        orientation: Matrix::IDENTITY,
        velocity: Vector::ZERO,
        target: None,
        angular_velocity: Vector::ZERO,
    };
    let he01 = f.he01;
    let mine = munitions::create_mine(&mut f.session.host().cx(), he01, &spawn);
    let mine = mine.expect("the mine");
    f.register(mine, ClientObjectKind::Mine);
    // Its lifetime is 10 s.
    let pass = fly(&mut f, mine, 240);
    println!("{pass:?}");
    let (_, distance) = pass.ended.expect("the mine went off");
    assert!(distance < 20.0, "it sought the ship: {distance} m");
    assert_eq!(pass.losses.len(), 1, "one explosion: {:?}", pass.losses);
}

/// The armed field mines: each one's handle, the ships it counts and its
/// distance from the player's ship.
fn field_mines(f: &Flight) -> Vec<(ObjHandle, i32, f32)> {
    let world = f.session.world_ref();
    let at = world.get(f.ship).unwrap().engine.position;
    let rocks = world.objects_in(f.he01).into_iter();
    rocks
        .filter_map(|h| {
            let o = world.get(h)?;
            let KindData::Asteroid(a) = &o.data else {
                return None;
            };
            let p = o.engine.position;
            let d = [p.x - at.x, p.y - at.y, p.z - at.z];
            let distance = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
            Some((h, a.armed.as_ref()?.intruders, distance))
        })
        .collect()
}

#[test]
fn a_field_mine_wakes_on_the_player_and_lets_go() {
    // he01's Zone_he01_zone21 is filled with mine_spike1 mines; 8 km south
    // of its centre the cubes fill (game-sim's `world_data`).
    let at = Vector::new(81640.0, 0.0, -5950.0);
    let Some(mut f) = Flight::start("proximity-field", at) else {
        return;
    };
    // `detect_radius` 150 m; the ship's own radius is 7.6 m.
    let check = |f: &Flight| {
        let mines = field_mines(f);
        for &(_, count, distance) in &mines {
            if distance < 145.0 {
                assert_eq!(count, 1, "a mine {distance} m away counts the ship once");
            } else if distance > 160.0 {
                assert_eq!(count, 0, "a mine {distance} m away does not");
            }
        }
        mines
    };
    // The mines' explosions leave the ship alive.
    let ship = f.ship;
    f.session.world().get_mut(ship).unwrap().simple.hit_pts = 1.0e6;
    for _ in 0..20 {
        f.frame();
    }
    let mines = check(&f);
    let near: Vec<ObjHandle> = mines.iter().filter(|m| m.1 > 0).map(|m| m.0).collect();
    println!("{} mines, {} on the ship", mines.len(), near.len());
    assert!(!near.is_empty(), "a mine woke");
    let away = Vector::new(at.x, at.y + 400.0, at.z);
    let world = f.session.world();
    world.beam_object(ship, away, Matrix::IDENTITY);
    for _ in 0..4 {
        f.frame();
    }
    let mines = check(&f);
    let let_go = mines.iter().filter(|m| near.contains(&m.0) && m.1 == 0);
    assert!(let_go.count() > 0, "a mine let go of the ship");
}

/// The bus's phantom events since the last call.
fn heard() -> Vec<(bool, u32, u32)> {
    let mut seen = PHANTOMS.with(|p| std::mem::take(&mut *p.borrow_mut()));
    // The hook runs once for each controller.
    seen.dedup();
    seen
}

fn listen(f: &mut Flight) {
    f.session.host().logic.deliver_hook = Some(|_, _, _, message| match message {
        ControllerMessage::PhantomEnter {
            object, phantom, ..
        } => PHANTOMS.with(|p| p.borrow_mut().push((true, *object, phantom.0))),
        ControllerMessage::PhantomExit {
            object, phantom, ..
        } => PHANTOMS.with(|p| p.borrow_mut().push((false, *object, phantom.0))),
        _ => {}
    });
}

#[test]
fn the_servers_phantoms_tell_the_controllers_who_passes() {
    let Some(mut f) = Flight::start("proximity-phantom", AT) else {
        return;
    };
    listen(&mut f);
    let he01 = f.he01;
    let mut cx = f.session.host().cx();
    let centre = Vector::new(AT.x, AT.y, AT.z + 200.0);
    let sphere = phantom::create_sphere(&mut cx, he01, 100.0, centre, 0x7f_0000).unwrap();
    phantom::set_active(&mut cx, sphere, true).unwrap();
    for _ in 0..5 {
        f.frame();
    }
    assert_eq!(heard(), [], "nobody is inside");
    let (ship, player) = (f.ship, f.link.receiver.player.character_id);
    f.session
        .world()
        .beam_object(ship, centre, Matrix::IDENTITY);
    for _ in 0..5 {
        f.frame();
    }
    assert_eq!(heard(), [(true, player, sphere.0)]);
    f.session.world().beam_object(ship, AT, Matrix::IDENTITY);
    for _ in 0..5 {
        f.frame();
    }
    assert_eq!(heard(), [(false, player, sphere.0)]);
    for _ in 0..5 {
        f.frame();
    }
    assert_eq!(heard(), [], "each once");
}

#[test]
fn a_station_hears_of_the_ship_that_comes_near() {
    let Some(mut f) = Flight::start("proximity-hail", AT) else {
        return;
    };
    listen(&mut f);
    let station = create_id(b"he01_11");
    let hails = |f: &mut Flight| f.session.host().logic.content.state.gcs.dock_hail.clone();
    let phantom = hails(&mut f).phantoms[&f.he01]
        .iter()
        .find(|&(_, &o)| o == station)
        .map(|(&p, _)| p)
        .expect("he01_11's phantom");
    let h = f.session.host().world.find(station).expect("he01_11");
    let at = f.session.host().world.get(h).unwrap().engine.position;
    let (_, ship) = npc(&mut f, Vector::new(at.x, at.y + 1500.0, at.z));
    for _ in 0..5 {
        f.frame();
    }
    // he01_14 is 1.9 km further, so its phantom may hold the ship as well.
    let entered = heard();
    let here = entered.iter().filter(|&&e| e == (true, ship, phantom));
    assert_eq!(here.count(), 1, "{entered:?}");
    let hail = (Some(PhantomKey(phantom)), ship);
    let recent = hails(&mut f).recent_hails;
    assert_eq!(recent.iter().filter(|&&h| h == hail).count(), 1);
}
