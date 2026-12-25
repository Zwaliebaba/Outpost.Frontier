//! The single-player client's deaths over the original data (`outdir/`,
//! decision O15; work package P5.6): `SendServerDestroyObject`'s type 1
//! death of a freeport 7 dome ([`game_app::destruction`]).
//!
//! - `a_destroyed_dome_shatters_into_debris`: a dome the server destroyed
//!   and held for the client (decision O64), placed beside its base as
//!   `m01a.ini` places them, dies: its `explosion_space_dome_dmg` starts at
//!   once, shatters it within its half second into its four parts as
//!   debris (each a world object with a sphere body and a client record),
//!   and the dome leaves the client's records and the world's hold. The
//!   pieces fly from the dome. A piece's sphere collides (a sphere has
//!   no part filter): one hits the base's sub-object 6 and reports it, as
//!   the C++ run (bp1) has the base take it two frames after the death.
//!   First a second dome's type 0 death makes it vanish: no explosion, no
//!   draw, out of the records and the hold.
//!
//! - `the_players_guns_still_turn_in_the_frame_of_the_servers_destroy`:
//!   PT307.
//!
//! Without the data it prints a notice.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use game_app::destruction::{Death, Destruction, DestructionCx};
use game_app::effect_arch::EffectArchDb;
use game_app::effect_spawn::SpawnOptions;
use game_app::objects::{ClientObject, ClientObjectKind, ClientObjects};
use game_app::space_effects::SpaceEffects;
use game_app::space_frame::{LocalPlayer, simulate};
use game_sim::data::config::{DataConfig, GameData};
use game_sim::object::world::{Assets, SolarSpawn, WorldConfig};
use game_sim::object::{ObjHandle, World};
use game_sim::protocol::{ClientMessage, ToServer};
use neuron_core::id::create_id;
use neuron_core::math::{Matrix, Vector};
use neuron_core::rng::CrtRand;
use neuron_core::vfs::Host;

/// The player's connection; no test here has a ship of the player's.
const PLAYER: LocalPlayer = LocalPlayer {
    connection: 1,
    ship: 0,
    collisions_suppressed: false,
};

fn outdir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../outdir")
}

#[test]
fn a_destroyed_dome_shatters_into_debris() {
    let root = outdir();
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    };
    let source = Host::new(root.join("data"));
    let mut data = GameData::new();
    data.load(&source, &config, None);
    let mut strings = data.strings.clone();
    let effects_db = EffectArchDb::from_config(&source, &config, &|_| true, &mut strings);
    let debris_db = game_app::debris_arch::DebrisArchDb::from_config(&source, &config);
    let wc = WorldConfig {
        single_player: true,
        server_physics: false,
        client_hand_over: true,
        ..WorldConfig::default()
    };
    let mut world = World::new(Arc::new(data), wc).with_assets(Assets::new(root.join("data")));
    let system = create_id(b"fp7");
    world.load_system(system);

    // As `m01a.ini` places them: the base and its first dome, 518 m away
    // and turned to face it.
    let solar = |world: &mut World, nickname: &[u8], arch: &[u8], at: Vector, orientation| {
        let spawn = SolarSpawn {
            archetype: create_id(arch),
            nickname: create_id(nickname),
            position: at,
            orientation,
            destructible: true,
            ..SolarSpawn::default()
        };
        world.spawn_solar(system, &spawn).expect("the solar")
    };
    let base = solar(
        &mut world,
        b"fp7base",
        b"freeport7",
        Vector::ZERO,
        Matrix::IDENTITY,
    );
    let dome = solar(
        &mut world,
        b"freeport7_space_dome1",
        b"freeport7_space_dome",
        Vector::new(518.0, 0.0, 0.0),
        // `orientation = 0, 0, 1, 0`: half a turn about y.
        Matrix {
            m: [[-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, -1.0]],
        },
    );
    let base_id = world.get(base).expect("base").simple.id;
    let dome_id = world.get(dome).expect("dome").simple.id;

    // The server's destruction, held for the client (O64).
    world.hold_for_client(dome);
    world.destroy(dome, 0);
    world.reap();
    let held = world.held_handle(dome_id).expect("the dome is held");

    let mut objects = ClientObjects::default();
    let key = objects.register(
        ClientObject {
            id: dome_id,
            kind: ClientObjectKind::Solar,
            archetype: create_id(b"freeport7_space_dome"),
            handle: Some(held),
            remote_physics: false,
        },
        &world,
    );
    let mut effects = SpaceEffects::default();
    let mut fx = game_app::fx_host::no_fx();
    let mut rng = CrtRand::default();
    let mut destruction = Destruction {
        debris_db: Some(std::rc::Rc::new(debris_db)),
        ..Destruction::default()
    };
    macro_rules! cx {
        () => {
            DestructionCx {
                world: &mut world,
                objects: &mut objects,
                effects: &mut effects,
                db: &effects_db,
                fx: &mut fx,
                options: SpawnOptions {
                    effects: true,
                    particles: true,
                },
                player: None,
                rng: &mut rng,
            }
        };
    }
    // A type 0 death (`Slot15c(true)`): the second dome vanishes, without
    // an explosion or a draw.
    let other = solar(
        &mut world,
        b"freeport7_space_dome2",
        b"freeport7_space_dome",
        Vector::new(-518.0, 0.0, 0.0),
        Matrix::IDENTITY,
    );
    let other_id = world.get(other).expect("dome 2").simple.id;
    world.hold_for_client(other);
    world.destroy(other, 0);
    world.reap();
    let other_held = world.held_handle(other_id).expect("dome 2 is held");
    let other_key = objects.register(
        ClientObject {
            id: other_id,
            kind: ClientObjectKind::Solar,
            archetype: create_id(b"freeport7_space_dome"),
            handle: Some(other_held),
            remote_physics: false,
        },
        &world,
    );
    let rng_before = rng.clone();
    destruction.die(
        Death {
            id: other_id,
            destroy_type: 0,
            key: other_key,
            handle: other_held,
        },
        &mut cx!(),
    );
    assert!(destruction.explosions.is_empty(), "type 0 explodes nothing");
    assert!(
        world.get(other_held).is_some(),
        "type 0 keeps the held dome for the frame"
    );
    assert!(
        objects.find(other_id, 0).is_some() && objects.is_done(other_key),
        "and its record for the draw"
    );
    destruction.reap(&mut cx!());
    assert!(world.held_handle(other_id).is_none() && world.get(other_held).is_none());
    assert!(objects.find(other_id, 0).is_none());
    assert_eq!(rng, rng_before, "type 0 draws nothing");

    destruction.die(
        Death {
            id: dome_id,
            destroy_type: 1,
            key,
            handle: held,
        },
        &mut cx!(),
    );
    assert_eq!(destruction.explosions.len(), 1, "the dome's explosion");

    let mut most_debris = 0;
    let mut reports = Vec::new();
    for _ in 0..30 * 6 {
        reports.extend(simulate(
            &mut world,
            &objects,
            system,
            PLAYER,
            1.0 / 30.0,
            &mut Default::default(),
        ));
        destruction.update(1.0 / 30.0, &mut cx!());
        destruction.reap(&mut cx!());
        world.reap();
        most_debris = most_debris.max(destruction.debris.len());
    }
    assert!(most_debris > 0, "the shatter made debris");
    assert!(
        objects.get(key).is_none(),
        "the dome left the client's records"
    );
    assert_eq!(world.held_handle(dome_id), None, "and the world's hold");
    let debris_reports: Vec<_> = reports
        .iter()
        .filter_map(|m| match m {
            ToServer::Client(ClientMessage::ObjCollision(c))
                if c.object_id == 0 || c.target_object_id == 0 =>
            {
                Some(c)
            }
            _ => None,
        })
        .collect();
    // A piece reports its own collision (`Slot1ac`): itself as the target
    // (no id) and the base as the other object; the base's side reports
    // nothing, as its other has no id.
    let on_base: Vec<_> = debris_reports
        .iter()
        .filter(|c| c.object_id == base_id && c.target_object_id == 0)
        .collect();
    println!(
        "{most_debris} pieces at most; {} reports, {} of debris, {} on the base: {on_base:?}",
        reports.len(),
        debris_reports.len(),
        on_base.len()
    );
    assert_eq!(most_debris, 4, "the dome's four parts");
    // As in bp1 (frame 1454), a piece hits the base's sub-object 6.
    assert!(
        on_base.iter().any(|c| c.sub_obj_id == 6),
        "a piece hits the base: {debris_reports:?}"
    );
}

/// `FClientEquippedObj::Slot1b0` before the explosion: a fighter the server
/// destroyed and held for the client dies (type 1): each
/// connected attached item other than a shield comes off as debris of its
/// own archetype's model (`CAttachedEquip::Disconnect` with the separated
/// fate, `notify(5)`), with no separation explosion while the owner is
/// being destroyed, and then the fighter's explosion shatters it. The
/// pieces fly off. (The world's part: `game-sim`'s `world_data`.)
#[test]
fn a_destroyed_fighter_throws_off_its_equipment() {
    use game_sim::equip::types;
    use game_sim::object::ObjectKind;
    use game_sim::object::world::ShipSpawn;

    let root = outdir();
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    };
    let source = Host::new(root.join("data"));
    let mut data = GameData::new();
    data.load(&source, &config, None);
    let mut strings = data.strings.clone();
    let effects_db = EffectArchDb::from_config(&source, &config, &|_| true, &mut strings);
    let debris_db = game_app::debris_arch::DebrisArchDb::from_config(&source, &config);
    let wc = WorldConfig {
        single_player: true,
        server_physics: false,
        client_hand_over: true,
        ..WorldConfig::default()
    };
    let mut world = World::new(Arc::new(data), wc).with_assets(Assets::new(root.join("data")));
    let system = create_id(b"fp7");
    world.load_system(system);
    let spawn = ShipSpawn::new(
        create_id(b"he_fighter"),
        create_id(b"li_p_he_fighter_loadout01"),
        Vector::new(3000.0, 0.0, 3000.0),
        Matrix::IDENTITY,
    );
    let ship = world.spawn_ship(system, &spawn).expect("he_fighter spawns");
    let id = world.get(ship).expect("the fighter").simple.id;
    // The items that will come off: attached, connected, not a shield.
    let separable: Vec<u32> = world
        .get(ship)
        .and_then(|o| o.equipped.as_deref())
        .map(|eq| {
            eq.equipment
                .iter()
                .filter(|e| {
                    e.type_bits != types::SHIELD
                        && e.mount.as_ref().is_some_and(|m| m.connected)
                        && e.attached
                            .as_ref()
                            .and_then(|a| a.attachment)
                            .is_some_and(|a| a.root_instance().is_some())
                })
                .map(|e| e.arch_id)
                .collect()
        })
        .unwrap_or_default();
    assert!(!separable.is_empty(), "the fighter has attached equipment");

    world.hold_for_client(ship);
    world.destroy(ship, 0);
    world.reap();
    let held = world.held_handle(id).expect("the fighter is held");
    let mut objects = ClientObjects::default();
    let key = objects.register(
        ClientObject {
            id,
            kind: ClientObjectKind::Ship,
            archetype: create_id(b"he_fighter"),
            handle: Some(held),
            remote_physics: false,
        },
        &world,
    );
    let mut effects = SpaceEffects::default();
    let mut fx = game_app::fx_host::no_fx();
    let mut rng = CrtRand::default();
    let mut destruction = Destruction {
        debris_db: Some(std::rc::Rc::new(debris_db)),
        ..Destruction::default()
    };
    macro_rules! cx {
        () => {
            DestructionCx {
                world: &mut world,
                objects: &mut objects,
                effects: &mut effects,
                db: &effects_db,
                fx: &mut fx,
                options: SpawnOptions {
                    effects: true,
                    particles: true,
                },
                player: None,
                rng: &mut rng,
            }
        };
    }
    destruction.die(
        Death {
            id,
            destroy_type: 1,
            key,
            handle: held,
        },
        &mut cx!(),
    );

    let pieces: Vec<_> = destruction
        .debris
        .iter()
        .filter_map(|d| world.get(d.handle).map(|p| (d.handle, p.kind, p.archetype)))
        .filter(|(_, kind, _)| *kind == ObjectKind::EquipmentObject)
        .collect();
    let mut archs: Vec<u32> = pieces.iter().map(|p| p.2).collect();
    let mut expected = separable.clone();
    archs.sort_unstable();
    expected.sort_unstable();
    assert_eq!(archs, expected, "each attached item came off");
    assert!(
        pieces.iter().all(|p| world.body(p.0).is_some()),
        "each piece has a body"
    );
    // Its explosion (lifetime 0) shattered it at once.
    assert!(objects.is_done(key), "then the fighter's explosion");
    let left = world.velocity(held);
    let _ = game_app::space_frame::update_all(&mut world, &objects, 1, 1.0 / 30.0);
    assert_eq!(world.velocity(held), left, "no update after the shatter");

    let start: Vec<Vector> = pieces
        .iter()
        .map(|p| world.get(p.0).expect("a piece").engine.position)
        .collect();
    for _ in 0..15 {
        let _ = simulate(
            &mut world,
            &objects,
            system,
            PLAYER,
            1.0 / 30.0,
            &mut Default::default(),
        );
        destruction.update(1.0 / 30.0, &mut cx!());
        destruction.reap(&mut cx!());
        world.reap();
    }
    let moved = pieces
        .iter()
        .zip(&start)
        .filter(|(p, at)| {
            world.get(p.0).is_some_and(|o| {
                let p = o.engine.position;
                (p.x - at.x).abs() + (p.y - at.y).abs() + (p.z - at.z).abs() > 0.5
            })
        })
        .count();
    println!(
        "{} items off: {:?}; {moved} moved in half a second",
        pieces.len(),
        pieces.iter().map(|p| p.2).collect::<Vec<_>>()
    );
    assert!(moved > 0, "the pieces fly off");
}

/// A dying ship keeps its speed until its explosion shatters it (o1 f12461
/// and f12462, ships 28, 31 and 32): `SendServerDestroyObject` makes it the
/// player's, so `FClientShipGameobj::update` runs `CShip::update` on it,
/// and with its engine destroyed only the ship's own drag is left. Before,
/// the port kept the engine's drag: the ship lost a fifth of its speed each
/// frame, and its pieces with it. The updates end with the explosion's
/// lifetime, in the frame it shatters; an explosion without a lifetime
/// shatters in the death itself and gives the ship none
/// (`a_destroyed_fighter_throws_off_its_equipment`).
#[test]
fn a_dying_ship_keeps_its_speed_until_it_shatters() {
    use game_sim::object::world::ShipSpawn;

    let root = outdir();
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    };
    let source = Host::new(root.join("data"));
    let mut data = GameData::new();
    data.load(&source, &config, None);
    let mut strings = data.strings.clone();
    let effects_db = EffectArchDb::from_config(&source, &config, &|_| true, &mut strings);
    let debris_db = game_app::debris_arch::DebrisArchDb::from_config(&source, &config);
    let wc = WorldConfig {
        single_player: true,
        server_physics: false,
        client_hand_over: true,
        ..WorldConfig::default()
    };
    let mut world = World::new(Arc::new(data), wc).with_assets(Assets::new(root.join("data")));
    let system = create_id(b"fp7");
    world.load_system(system);
    let spawn = ShipSpawn::new(
        create_id(b"or_elite_msn01"),
        create_id(b"MSN01a_Order_Heavy_Fighter"),
        Vector::new(3000.0, 0.0, 3000.0),
        Matrix::IDENTITY,
    );
    let ship = world.spawn_ship(system, &spawn).expect("the ship spawns");
    let id = world.get(ship).expect("the ship").simple.id;
    let mut objects = ClientObjects::default();
    let key = objects.register(
        ClientObject {
            id,
            kind: ClientObjectKind::Ship,
            archetype: create_id(b"or_elite_msn01"),
            handle: Some(ship),
            remote_physics: false,
        },
        &world,
    );
    let speed = |world: &World, h: ObjHandle| {
        let v = world.velocity(h);
        (v.x * v.x + v.y * v.y + v.z * v.z).sqrt()
    };
    let dt = 1.0 / 30.0;
    // Under half throttle to its steady speed.
    world
        .get_mut(ship)
        .and_then(|o| o.as_ship_mut())
        .expect("a ship")
        .flight
        .throttle = 0.5;
    for _ in 0..240 {
        world.step(system, dt);
        let _ = simulate(
            &mut world,
            &objects,
            system,
            PLAYER,
            dt,
            &mut Default::default(),
        );
    }
    let steady = speed(&world, ship);
    assert!(steady > 20.0, "it flies: {steady}");

    world.hold_for_client(ship);
    world.destroy(ship, 0);
    world.reap();
    let held = world.held_handle(id).expect("the ship is held");
    objects.get_mut(key).expect("its record").handle = Some(held);
    assert!(
        !world.client_took(held),
        "not the client's before the death"
    );

    // The client's death: `explosion_he_elite` lives 0 to 0.15 s, here the
    // longest.
    let mut effects = SpaceEffects::default();
    let mut fx = game_app::fx_host::no_fx();
    let mut rng = CrtRand::default();
    let mut destruction = Destruction {
        debris_db: Some(std::rc::Rc::new(debris_db)),
        ..Destruction::default()
    };
    macro_rules! cx {
        () => {
            DestructionCx {
                world: &mut world,
                objects: &mut objects,
                effects: &mut effects,
                db: &effects_db,
                fx: &mut fx,
                options: SpawnOptions {
                    effects: true,
                    particles: true,
                },
                player: None,
                rng: &mut rng,
            }
        };
    }
    destruction.die(
        Death {
            id,
            destroy_type: 1,
            key,
            handle: held,
        },
        &mut cx!(),
    );
    destruction.explosions[0].action.lifetime = 0.15;
    let mut speeds = Vec::new();
    while objects.is_live(key) {
        let _ = simulate(
            &mut world,
            &objects,
            system,
            PLAYER,
            dt,
            &mut Default::default(),
        );
        speeds.push(speed(&world, held));
        assert!(speeds.len() < 10, "it shatters");
        destruction.update(dt, &mut cx!());
        world.reap();
    }
    println!("steady {steady}, dying {speeds:?}");
    destruction.reap(&mut cx!());
    assert!(
        world.get(held).is_none() && !world.client_took(held),
        "gone"
    );
    assert!(speeds.len() >= 4, "{speeds:?}");
    // The first step holds the pushes of the equipment that came off; the
    // others only the ship's own drag (4.5 over a mass of 100).
    for pair in speeds.windows(2) {
        let kept = pair[1] / pair[0];
        assert!((0.997..1.0).contains(&kept), "{speeds:?}");
    }
}

/// PT307: the frame between the server's destroy of the player's ship and
/// the client's word of it (`SendServerDestroyObject`, delivered with the
/// next frame). `FClientShipGameobj::update` goes on updating a ship the
/// local player owns, so its guns turn once more before the death breaks
/// them off; a ship of the server's stays as it is until its death.
#[test]
fn the_players_guns_still_turn_in_the_frame_of_the_servers_destroy() {
    use game_sim::equip::{EquipKind, SubObjId};
    use game_sim::object::world::ShipSpawn;

    let root = outdir();
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    };
    let source = Host::new(root.join("data"));
    let mut data = GameData::new();
    data.load(&source, &config, None);
    let data = Arc::new(data);
    let joints = |world: &World, h: ObjHandle| -> Vec<(SubObjId, f32, f32)> {
        world
            .get(h)
            .and_then(|o| o.as_equipped())
            .expect("its equipment")
            .equipment
            .iter()
            .filter_map(|e| match &e.kind {
                EquipKind::Gun(g) if g.yaw.is_bound() => {
                    Some((e.id, g.yaw.current, g.pitch.current))
                }
                _ => None,
            })
            .collect()
    };
    let dt = 1.0 / 30.0;
    for owner in [PLAYER.connection, 0] {
        let wc = WorldConfig {
            single_player: true,
            server_physics: false,
            client_hand_over: true,
            ..WorldConfig::default()
        };
        let mut world = World::new(data.clone(), wc).with_assets(Assets::new(root.join("data")));
        let system = create_id(b"fp7");
        world.load_system(system);
        let at = Vector::new(3000.0, 0.0, 3000.0);
        let spawn = ShipSpawn::new(
            create_id(b"or_elite_msn01"),
            create_id(b"MSN01a_Order_Heavy_Fighter"),
            at,
            Matrix::IDENTITY,
        );
        let ship = world.spawn_ship(system, &spawn).expect("the ship spawns");
        world.get_mut(ship).expect("the ship").simple.owner_player = owner;
        let id = world.get(ship).expect("the ship").simple.id;
        let mut objects = ClientObjects::default();
        let key = objects.register(
            ClientObject {
                id,
                kind: ClientObjectKind::Ship,
                archetype: create_id(b"or_elite_msn01"),
                handle: Some(ship),
                remote_physics: false,
            },
            &world,
        );
        // The HUD camera's aim (`CEGun::SetTargetPoint`), ahead and up.
        let guns = joints(&world, ship);
        assert!(!guns.is_empty(), "the ship's guns turn on joints");
        for &(gun, _, _) in &guns {
            let aim = Vector::new(at.x + 60.0, at.y + 80.0, at.z - 400.0);
            world.gun_set_target_point(ship, gun, aim);
        }

        world.hold_for_client(ship);
        world.destroy(ship, 0);
        world.reap();
        let held = world.held_handle(id).expect("the ship is held");
        objects.get_mut(key).expect("its record").handle = Some(held);
        assert!(!world.client_took(held), "its death is not told yet");
        let _ = simulate(
            &mut world,
            &objects,
            system,
            PLAYER,
            dt,
            &mut Default::default(),
        );
        let after = joints(&world, held);
        println!("owner {owner}: {guns:?} -> {after:?}");
        assert_eq!(after != guns, owner == PLAYER.connection);
    }
}

/// Shots at a ship in the frame its explosion shatters it (o1d f3102,
/// pirate 17): `Slot15c(true)` turns the ship's collisions off as it marks
/// it, so in that frame's physics a shot passes what is left of the hull
/// and strikes a piece, whose hit (`Slot1a4`, a missile's too) shows the
/// surface effect and the munition's splash with their draws from the
/// shared `rand`. While the hull still collided there (#901 to #975), it
/// took the shot, and was gone before the hit's effects were made.
#[test]
fn a_shot_in_the_frame_a_ship_shatters_strikes_its_pieces() {
    use game_app::cli_arch::CliArchDb;
    use game_app::hit_effects::{HitCx, HitEffects, MunitionHit, surface_records};
    use game_sim::object::world::{ProjectileSpawn, ShipSpawn};

    let root = outdir();
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    };
    let source = Host::new(root.join("data"));
    let mut data = GameData::new();
    data.load(&source, &config, None);
    let mut strings = data.strings.clone();
    let effects_db = EffectArchDb::from_config(&source, &config, &|_| true, &mut strings);
    let cli = CliArchDb::from_config(&source, &config);
    let debris_db = game_app::debris_arch::DebrisArchDb::from_config(&source, &config);
    let wc = WorldConfig {
        single_player: true,
        server_physics: false,
        client_hand_over: true,
        ..WorldConfig::default()
    };
    let mut world = World::new(Arc::new(data), wc).with_assets(Assets::new(root.join("data")));
    let system = create_id(b"fp7");
    world.load_system(system);
    let at = Vector::new(3000.0, 0.0, 3000.0);
    let spawn = ShipSpawn::new(
        create_id(b"or_elite_msn01"),
        create_id(b"MSN01a_Order_Heavy_Fighter"),
        at,
        Matrix::IDENTITY,
    );
    let ship = world.spawn_ship(system, &spawn).expect("the ship spawns");
    let id = world.get(ship).expect("the ship").simple.id;
    let mut objects = ClientObjects::default();
    let key = objects.register(
        ClientObject {
            id,
            kind: ClientObjectKind::Ship,
            archetype: create_id(b"or_elite_msn01"),
            handle: Some(ship),
            remote_physics: false,
        },
        &world,
    );
    world.hold_for_client(ship);
    world.destroy(ship, 0);
    world.reap();
    let held = world.held_handle(id).expect("the ship is held");
    objects.get_mut(key).expect("its record").handle = Some(held);

    let mut effects = SpaceEffects::default();
    let mut fx = game_app::fx_host::no_fx();
    let mut rng = CrtRand::default();
    let mut destruction = Destruction {
        debris_db: Some(std::rc::Rc::new(debris_db)),
        ..Destruction::default()
    };
    macro_rules! cx {
        () => {
            DestructionCx {
                world: &mut world,
                objects: &mut objects,
                effects: &mut effects,
                db: &effects_db,
                fx: &mut fx,
                options: SpawnOptions {
                    effects: true,
                    particles: true,
                },
                player: None,
                rng: &mut rng,
            }
        };
    }
    destruction.die(
        Death {
            id,
            destroy_type: 1,
            key,
            handle: held,
        },
        &mut cx!(),
    );
    // The frame it shatters in: the explosion's update ends it, then the
    // frame's physics runs with the shot on its way to the hull.
    let dt = 1.0 / 30.0;
    for _ in 0..60 {
        if !objects.is_live(key) {
            break;
        }
        destruction.update(dt, &mut cx!());
    }
    assert!(!objects.is_live(key), "it shattered");
    let munition = create_id(b"veilborn_torpedo01_rtc_ammo");
    // A grid of shots along the ship.
    for (x, y) in (-8i8..=8).flat_map(|x| (-8i8..=8).map(move |y| (x, y))) {
        world
            .create_bullet(
                system,
                &ProjectileSpawn {
                    archetype: munition,
                    owner: 0,
                    position: Vector::new(at.x + f32::from(x), at.y + f32::from(y), at.z + 15.0),
                    orientation: Matrix::IDENTITY,
                    velocity: Vector::new(0.0, 0.0, -600.0),
                    target: None,
                    angular_velocity: Vector::ZERO,
                },
            )
            .expect("the bullet");
    }
    let mut hits = game_app::space_frame::FrameHits::default();
    let _ = simulate(&mut world, &objects, system, PLAYER, dt, &mut hits);
    assert!(hits.munitions.len() > 20, "{}", hits.munitions.len());
    assert!(
        hits.munitions.iter().all(|h| h.target != held),
        "none strikes the hull"
    );

    let shown = |world: &World, objects: &ClientObjects, hit: &MunitionHit| {
        let mut effects = SpaceEffects::default();
        let mut fx = game_app::fx_host::no_fx();
        let mut rng = CrtRand::default();
        let mut cx = HitCx {
            world,
            objects,
            effects: &mut effects,
            db: &effects_db,
            cli: &cli,
            fx: &mut fx,
            options: SpawnOptions {
                effects: true,
                particles: true,
            },
            rng: &mut rng,
            player: None,
            surface_hits: true,
            splash_hits: true,
            rock_effects: &mut std::collections::BTreeMap::new(),
        };
        HitEffects::default().slot_1a4(hit, &mut cx);
        (effects.live(), rng != CrtRand::default())
    };
    // A piece whose archetype has surface records shows its surface effect
    // and the splash, any other the splash.
    let mut parts = 0;
    for hit in &hits.munitions {
        let part = !surface_records(&world, hit.target).is_empty();
        parts += usize::from(part);
        let missile = MunitionHit {
            beam: false,
            ..*hit
        };
        for h in [hit, &missile] {
            let (live, drew) = shown(&world, &objects, h);
            assert!(drew, "{h:?}");
            assert_eq!(live, 1 + usize::from(part), "{h:?}");
        }
    }
    assert!(parts > 0, "some strike a piece with surface records");
}

/// A ship marked done in the frame in which the server unloads its system
/// goes once: the unload leaves the held ship to the client, the frame's
/// reap frees it, and a second reap finds nothing. A ship the unload itself
/// hands over is freed under its new handle, and the system's physics with
/// it.
#[test]
fn a_done_ship_whose_system_goes_is_let_go_once() {
    use game_sim::object::world::ShipSpawn;

    let root = outdir();
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    };
    let source = Host::new(root.join("data"));
    let mut data = GameData::new();
    data.load(&source, &config, None);
    let mut strings = data.strings.clone();
    let effects_db = EffectArchDb::from_config(&source, &config, &|_| true, &mut strings);
    let wc = WorldConfig {
        single_player: true,
        server_physics: false,
        client_hand_over: true,
        ..WorldConfig::default()
    };
    let mut world = World::new(Arc::new(data), wc).with_assets(Assets::new(root.join("data")));
    let system = create_id(b"fp7");
    // The death reaches the client after the server's reap, or before it.
    for reaped in [true, false] {
        world.load_system(system);
        let spawn = ShipSpawn::new(
            create_id(b"or_elite_msn01"),
            create_id(b"MSN01a_Order_Heavy_Fighter"),
            Vector::new(3000.0, 0.0, 3000.0),
            Matrix::IDENTITY,
        );
        let ship = world.spawn_ship(system, &spawn).expect("the ship spawns");
        let id = world.get(ship).expect("the ship").simple.id;
        let mut objects = ClientObjects::default();
        let key = objects.register(
            ClientObject {
                id,
                kind: ClientObjectKind::Ship,
                archetype: create_id(b"or_elite_msn01"),
                handle: Some(ship),
                remote_physics: false,
            },
            &world,
        );
        world.hold_for_client(ship);
        world.destroy(ship, 0);
        let mut handle = ship;
        if reaped {
            world.reap();
            handle = world.held_handle(id).expect("the ship is held");
            let _ = world.take_handed_over();
        }
        let mut effects = SpaceEffects::default();
        let mut fx = game_app::fx_host::no_fx();
        let mut rng = CrtRand::default();
        let mut destruction = Destruction::default();
        macro_rules! cx {
            () => {
                DestructionCx {
                    world: &mut world,
                    objects: &mut objects,
                    effects: &mut effects,
                    db: &effects_db,
                    fx: &mut fx,
                    options: SpawnOptions {
                        effects: true,
                        particles: true,
                    },
                    player: None,
                    rng: &mut rng,
                }
            };
        }
        destruction.die(
            Death {
                id,
                destroy_type: 0,
                key,
                handle,
            },
            &mut cx!(),
        );
        assert!(objects.is_done(key) && destruction.reap_pending());

        world.unload_system(system);
        for (old, new) in world.take_handed_over() {
            destruction.follow_hand_over(old, new);
            handle = new;
        }
        assert_eq!(world.held_handle(id), Some(handle), "the client's still");
        // What the unload hands over keeps the system's physics.
        assert_eq!(world.physics(system).is_some(), !reaped);

        destruction.reap(&mut cx!());
        assert!(world.get(handle).is_none() && world.held_handle(id).is_none());
        assert!(world.physics(system).is_none(), "the physics goes with it");
        assert!(objects.find(id, 1).is_none(), "and the record");
        assert!(!destruction.reap_pending());
        let left = world.objects_in(system).len();
        destruction.reap(&mut cx!());
        assert_eq!(world.objects_in(system).len(), left, "nothing more goes");
    }
}

/// `FClientEquippedObj`'s damage slot on a live fighter in single player
/// (`destroy_sub_objs(Damage, true)`, D1429): the server writes a gun's
/// zero-hit-point entry with the separated fate (and marks the gun
/// destroyed), then the client's pass disconnects it: the gun comes off as
/// debris of its own model (`notify(5)`), the fighter stays in the
/// records, and nothing else comes off.
#[test]
fn a_gun_shot_off_a_live_fighter_flies_off() {
    use game_sim::equip::{Fate, types};
    use game_sim::object::ObjectKind;
    use game_sim::object::world::ShipSpawn;
    use game_sim::protocol::records;

    let root = outdir();
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    };
    let source = Host::new(root.join("data"));
    let mut data = GameData::new();
    data.load(&source, &config, None);
    let mut strings = data.strings.clone();
    let effects_db = EffectArchDb::from_config(&source, &config, &|_| true, &mut strings);
    let debris_db = game_app::debris_arch::DebrisArchDb::from_config(&source, &config);
    let wc = WorldConfig {
        single_player: true,
        server_physics: false,
        client_hand_over: true,
        ..WorldConfig::default()
    };
    let mut world = World::new(Arc::new(data), wc).with_assets(Assets::new(root.join("data")));
    let system = create_id(b"fp7");
    world.load_system(system);
    let spawn = ShipSpawn::new(
        create_id(b"he_fighter"),
        create_id(b"li_p_he_fighter_loadout01"),
        Vector::new(3000.0, 0.0, 3000.0),
        Matrix::IDENTITY,
    );
    let ship = world.spawn_ship(system, &spawn).expect("he_fighter spawns");
    let id = world.get(ship).expect("the fighter").simple.id;
    let (gun, gun_arch) = world
        .get(ship)
        .and_then(|o| o.equipped.as_deref())
        .and_then(|eq| {
            eq.equipment
                .iter()
                .find(|e| e.type_bits == types::GUN && e.attached.is_some())
                .map(|e| (e.id, e.arch_id))
        })
        .expect("a gun");

    // The server's part (single player): the entry is written and the gun
    // marked destroyed.
    let mut list = game_sim::object::damage::DamageList::default();
    list.add_damage_entry(gun, 0.0, Fate::Separated);
    world.apply_damage_list(ship, &list);
    assert!(
        world
            .get(ship)
            .and_then(|o| o.equipped.as_deref())
            .and_then(|eq| eq.equipment.by_id(gun))
            .is_some_and(|e| e.is_destroyed())
    );

    let mut objects = ClientObjects::default();
    let key = objects.register(
        ClientObject {
            id,
            kind: ClientObjectKind::Ship,
            archetype: create_id(b"he_fighter"),
            handle: Some(ship),
            remote_physics: false,
        },
        &world,
    );
    let mut effects = SpaceEffects::default();
    let mut fx = game_app::fx_host::no_fx();
    let mut rng = CrtRand::default();
    let mut destruction = Destruction {
        debris_db: Some(std::rc::Rc::new(debris_db)),
        ..Destruction::default()
    };
    let wire = records::DamageList {
        destroyed: 0,
        cause: 0,
        inflictor_id: 0,
        inflictor_owner: 0,
        entries: vec![records::DamageEntry {
            sub_obj_id: gun,
            fate: 2,
            hit_points: 0.0,
        }],
    };
    destruction.receive_damage(
        key,
        &wire,
        &mut DestructionCx {
            world: &mut world,
            objects: &mut objects,
            effects: &mut effects,
            db: &effects_db,
            fx: &mut fx,
            options: SpawnOptions {
                effects: true,
                particles: true,
            },
            player: None,
            rng: &mut rng,
        },
        &mut |_, _| {},
    );
    let pieces: Vec<_> = destruction
        .debris
        .iter()
        .filter_map(|d| world.get(d.handle).map(|p| (d.handle, p.kind, p.archetype)))
        .collect();
    assert_eq!(pieces.len(), 1, "the gun alone: {pieces:?}");
    assert_eq!(pieces[0].1, ObjectKind::EquipmentObject);
    assert_eq!(pieces[0].2, gun_arch, "of the gun's archetype");
    assert!(world.body(pieces[0].0).is_some(), "with a body");
    assert!(objects.get(key).is_some(), "the fighter lives on");
    let attached = world
        .get(ship)
        .and_then(|o| o.equipped.as_deref())
        .and_then(|eq| eq.equipment.by_id(gun))
        .and_then(|e| e.attached.as_ref())
        .and_then(|a| a.attachment);
    assert!(attached.is_none(), "the gun left its hardpoint");
}

/// `FClientLootGameobj::Slot19c`: a container the server destroyed and
/// held for the client. Shot (type 1), its crate's `explosion_arch`
/// (`lootcrate_drab`'s `debris_normal`, `FClientGameobj::Slot170`) starts
/// at once; tractored in (type 2), a crate without a `tractored_explosion`
/// (none in the original data has one) is done at once: out of the
/// client's records and the world's hold, with nothing drawn.
#[test]
fn a_shot_container_explodes_and_a_tractored_one_is_taken_in() {
    let root = outdir();
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    };
    let source = Host::new(root.join("data"));
    let mut data = GameData::new();
    data.load(&source, &config, None);
    let mut strings = data.strings.clone();
    let effects_db = EffectArchDb::from_config(&source, &config, &|_| true, &mut strings);
    let wc = WorldConfig {
        single_player: true,
        server_physics: false,
        client_hand_over: true,
        ..WorldConfig::default()
    };
    let mut world = World::new(Arc::new(data), wc).with_assets(Assets::new(root.join("data")));
    let system = create_id(b"li01");
    world.load_system(system);
    let crate_arch = create_id(b"lootcrate_drab");

    let mut objects = ClientObjects::default();
    let mut effects = SpaceEffects::default();
    let mut fx = game_app::fx_host::no_fx();
    let mut rng = CrtRand::default();
    let mut destruction = Destruction::default();
    let held_container = |world: &mut World, objects: &mut ClientObjects, at: Vector| {
        let h = spawn_container(world, system, crate_arch, at);
        let id = world.get(h).expect("the container").simple.id;
        world.hold_for_client(h);
        world.destroy(h, 0);
        world.reap();
        let held = world.held_handle(id).expect("the container is held");
        let key = objects.register(
            ClientObject {
                id,
                kind: ClientObjectKind::Loot,
                archetype: crate_arch,
                handle: Some(held),
                remote_physics: false,
            },
            &*world,
        );
        (id, key, held)
    };
    let shot = held_container(&mut world, &mut objects, Vector::new(100.0, 0.0, 0.0));
    let taken = held_container(&mut world, &mut objects, Vector::new(-100.0, 0.0, 0.0));
    assert_eq!(
        game_app::destruction::explosion_arch(&world, shot.2),
        create_id(b"debris_normal")
    );
    assert_eq!(
        game_app::destruction::tractored_explosion_arch(&world, taken.2),
        0
    );
    macro_rules! cx {
        () => {
            DestructionCx {
                world: &mut world,
                objects: &mut objects,
                effects: &mut effects,
                db: &effects_db,
                fx: &mut fx,
                options: SpawnOptions {
                    effects: true,
                    particles: true,
                },
                player: None,
                rng: &mut rng,
            }
        };
    }
    destruction.die(
        Death {
            id: taken.0,
            destroy_type: 2,
            key: taken.1,
            handle: taken.2,
        },
        &mut cx!(),
    );
    assert!(destruction.explosions.is_empty(), "no tractored explosion");
    assert!(objects.is_done(taken.1), "marked, but drawn once more");
    assert!(
        world.held_handle(taken.0).is_some(),
        "the world's hold stays for the frame"
    );
    destruction.reap(&mut cx!());
    assert!(
        objects.find(taken.0, 0).is_none(),
        "taken out of the records"
    );
    assert!(world.held_handle(taken.0).is_none(), "and goes after it");

    destruction.die(
        Death {
            id: shot.0,
            destroy_type: 1,
            key: shot.1,
            handle: shot.2,
        },
        &mut cx!(),
    );
    assert_eq!(destruction.explosions.len(), 1, "the crate's explosion");
    for _ in 0..30 * 6 {
        destruction.update(1.0 / 30.0, &mut cx!());
        destruction.reap(&mut cx!());
        world.reap();
    }
    assert!(objects.find(shot.0, 0).is_none(), "the shot crate is done");
    assert!(world.held_handle(shot.0).is_none(), "and its object freed");
}

/// A container of `crate_arch` (boron) at `at`.
fn spawn_container(world: &mut World, system: u32, crate_arch: u32, at: Vector) -> ObjHandle {
    let spawn = game_sim::object::world::LootSpawn {
        archetype: crate_arch,
        contents: create_id(b"commodity_boron"),
        units: 1,
        contents_hit_pts: 10.0,
        position: at,
        ..game_sim::object::world::LootSpawn::default()
    };
    world.spawn_loot(system, &spawn).expect("the container")
}

/// A death the server announces after its step's reap (a mission's
/// `Act_Destroy`, M01A's four at f11391, or the oracle's `destroy` outside
/// the tick): the object is only marked for the hand-over (O64) when the
/// client's pump handles the destroy, so its death begins at once on the
/// server's handle, as the reference's `connect(GetClientObjDb())` takes it
/// at the packet's receipt, and follows the held handle once the reap has
/// handed it over (D2040).
#[test]
fn a_destroy_before_the_hand_over_is_handed_over_at_its_receipt() {
    use game_app::receiver::ClientReceiver;
    use game_sim::protocol::ToClient;
    use game_sim::protocol::to_client::DestroyObject;
    let root = outdir();
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    };
    let source = Host::new(root.join("data"));
    let mut data = GameData::new();
    data.load(&source, &config, None);
    let wc = WorldConfig {
        single_player: true,
        server_physics: false,
        client_hand_over: true,
        ..WorldConfig::default()
    };
    let mut world = World::new(Arc::new(data), wc).with_assets(Assets::new(root.join("data")));
    let system = create_id(b"fp7");
    world.load_system(system);
    let dome = world
        .spawn_solar(
            system,
            &SolarSpawn {
                archetype: create_id(b"freeport7_space_dome"),
                nickname: create_id(b"freeport7_space_dome1"),
                position: Vector::new(518.0, 0.0, 0.0),
                destructible: true,
                ..SolarSpawn::default()
            },
        )
        .expect("the dome");
    let id = world.get(dome).unwrap().simple.id;
    let mut r = ClientReceiver::new(false);
    r.objects.physics_active = true;
    r.objects.register(
        ClientObject {
            id,
            kind: ClientObjectKind::Solar,
            archetype: create_id(b"freeport7_space_dome"),
            handle: Some(dome),
            remote_physics: false,
        },
        &world,
    );
    // The server's destroy after its reap: announced and marked, not
    // handed over yet.
    world.hold_for_client(dome);
    world.destroy(dome, 0);
    assert!(world.handing_over(id) && world.held_handle(id).is_none());
    let m = DestroyObject {
        object_id: id,
        field_04: 1,
    };
    r.deliver(Some(&mut world), 1, ToClient::Server(m.into()));
    assert!(r.deaths.is_empty(), "nothing held yet");
    assert_eq!(r.pending_deaths.len(), 1);
    // The client's pump takes it at the packet's receipt, as the
    // reference's `connect(GetClientObjDb())` does, on the server's handle:
    // the server's own object runs to the end of its tick.
    r.resolve_pending_deaths(&world);
    assert!(world.handing_over(id));
    assert_eq!(r.deaths.len(), 1);
    assert_eq!(r.deaths[0].handle, dome);
    assert!(r.pending_deaths.is_empty());
    // The tick's reap hands it over; the client follows the new handle.
    world.reap();
    let held = world.held_handle(id).expect("held");
    assert_eq!(world.take_handed_over(), [(dome, held)]);
    r.deaths[0].handle = held;
    assert_eq!(r.deaths.len(), 1);
    assert_eq!((r.deaths[0].id, r.deaths[0].destroy_type), (id, 1));
    assert_eq!(r.deaths[0].handle, held);
    assert!(r.pending_deaths.is_empty());
}

/// Mission 1's escorts, two dm_elites destroyed by the server and handed
/// to the client (port-la1's panic, #684). The first's explosion shatters
/// it with its three damage caps (`CArchGroup::AttachDamageObjs`). The
/// second, struck by a piece (`Slot1a0`'s surface hit, in its three hit
/// slots), then vanishes at once: `~FClientGameobj` stops its hit. Every
/// piece then runs to its end, far from the camera after ten seconds. No
/// effect is ever left on an instance whose watched object is gone, where
/// the reference's `EffectFreezeToWorld` would recurse (D1404).
#[test]
fn an_exploded_elites_pieces_leave_no_effect_on_a_gone_object() {
    use game_sim::object::world::ShipSpawn;

    let root = outdir();
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    };
    let source = Host::new(root.join("data"));
    let mut data = GameData::new();
    data.load(&source, &config, None);
    let mut strings = data.strings.clone();
    let effects_db = EffectArchDb::from_config(&source, &config, &|_| true, &mut strings);
    let debris_db = game_app::debris_arch::DebrisArchDb::from_config(&source, &config);
    let cli = game_app::cli_arch::CliArchDb::from_config(&source, &config);
    let wc = WorldConfig {
        single_player: true,
        server_physics: false,
        client_hand_over: true,
        ..WorldConfig::default()
    };
    let mut world = World::new(Arc::new(data), wc).with_assets(Assets::new(root.join("data")));
    let system = create_id(b"fp7");
    world.load_system(system);
    let spawn = ShipSpawn::new(
        create_id(b"dm_elite"),
        create_id(b"MSN01a_Donau_Escort"),
        Vector::new(3000.0, 0.0, 3000.0),
        Matrix::IDENTITY,
    );
    let ship = world.spawn_ship(system, &spawn).expect("dm_elite spawns");
    let id = world.get(ship).expect("the ship").simple.id;
    world.hold_for_client(ship);
    world.destroy(ship, 0);
    world.reap();
    let held = world.held_handle(id).expect("the ship is held");
    let mut objects = ClientObjects::default();
    let key = objects.register(
        ClientObject {
            id,
            kind: ClientObjectKind::Ship,
            archetype: create_id(b"dm_elite"),
            handle: Some(held),
            remote_physics: false,
        },
        &world,
    );
    let mut effects = SpaceEffects::default();
    let mut fx = game_app::fx_host::no_fx();
    let mut rng = CrtRand::default();
    let mut destruction = Destruction {
        debris_db: Some(std::rc::Rc::new(debris_db)),
        ..Destruction::default()
    };
    macro_rules! cx {
        () => {
            DestructionCx {
                world: &mut world,
                objects: &mut objects,
                effects: &mut effects,
                db: &effects_db,
                fx: &mut fx,
                options: SpawnOptions {
                    effects: true,
                    particles: true,
                },
                player: None,
                rng: &mut rng,
            }
        };
    }
    destruction.die(
        Death {
            id,
            destroy_type: 1,
            key,
            handle: held,
        },
        &mut cx!(),
    );
    assert!(
        destruction.debris.len() >= 11,
        "the hull's parts and the caps: {}",
        destruction.debris.len()
    );
    // A second elite struck by the first (`Slot1a0`'s surface hit, kept in
    // its slots), then gone at once (a type 0 death): its hit is stopped
    // with it (`~FClientGameobj`).
    let spawn = ShipSpawn::new(
        create_id(b"dm_elite"),
        create_id(b"MSN01a_Donau_Escort"),
        Vector::new(3200.0, 0.0, 3000.0),
        Matrix::IDENTITY,
    );
    let second = world.spawn_ship(system, &spawn).expect("dm_elite spawns");
    let second_id = world.get(second).expect("the ship").simple.id;
    world.hold_for_client(second);
    world.destroy(second, 0);
    world.reap();
    let second = world.held_handle(second_id).expect("the second is held");
    let second_key = objects.register(
        ClientObject {
            id: second_id,
            kind: ClientObjectKind::Ship,
            archetype: create_id(b"dm_elite"),
            handle: Some(second),
            remote_physics: false,
        },
        &world,
    );
    let mut hits = game_app::hit_effects::HitEffects::default();
    {
        let mut cx = game_app::hit_effects::HitCx {
            world: &world,
            objects: &objects,
            effects: &mut effects,
            db: &effects_db,
            cli: &cli,
            fx: &mut fx,
            options: SpawnOptions {
                effects: true,
                particles: true,
            },
            rng: &mut rng,
            player: None,
            surface_hits: true,
            splash_hits: false,
            rock_effects: &mut std::collections::BTreeMap::new(),
        };
        hits.slot_1a0(
            &game_app::hit_effects::CollisionHit {
                target: second,
                target_sub: 1,
                other: destruction.debris[0].handle,
                point: Vector::new(3190.0, 0.0, 3000.0),
                normal: Vector::new(-1.0, 0.0, 0.0),
            },
            &mut cx,
        );
    }
    assert!(
        effects
            .particles
            .iter()
            .any(|(_, p)| p.base.watch == Some(second_key.watch())),
        "the second elite shows its hit"
    );
    destruction.die(
        Death {
            id: second_id,
            destroy_type: 0,
            key: second_key,
            handle: second,
        },
        &mut cx!(),
    );
    assert!(objects.is_done(second_key), "the second is done");
    destruction.reap(&mut cx!());
    assert!(objects.get(second_key).is_none(), "the second vanished");
    // The space state's teardown (`~FClientDebrisGameobj` for every live
    // piece): one `free` note per piece, after its make, and no debris.
    {
        let mut torn = destruction.clone();
        let before = torn.life_notes.len();
        let live = torn.debris.len();
        assert!(live > 0, "pieces are live");
        torn.free_all(&world);
        assert!(torn.debris.is_empty());
        let freed: Vec<_> = torn.life_notes[before..].iter().collect();
        assert_eq!(freed.len(), live);
        for note in freed {
            assert_eq!(note.event, "free");
            assert!(note.sphere.is_none());
            assert!(
                torn.life_notes[..before]
                    .iter()
                    .any(|n| n.event == "make" && n.serial == note.serial),
                "piece {} was made",
                note.serial
            );
        }
    }
    for frame in 0..3000 {
        if frame > 300 {
            for d in &mut destruction.debris {
                d.lod_near = false;
            }
        }
        let _ = simulate(
            &mut world,
            &objects,
            system,
            PLAYER,
            1.0 / 30.0,
            &mut Default::default(),
        );
        destruction.update(1.0 / 30.0, &mut cx!());
        destruction.reap(&mut cx!());
        world.reap();
        let host = game_app::space_effects::ObjectEffects {
            objects: &objects,
            view: &world,
            lod: None,
            fields: None,
        };
        let live: Vec<u32> = objects.iter().map(|(k, _)| k.watch()).collect();
        effects.prune_object_lists(&|w| live.contains(&w), &host, &mut fx);
        hits.prune_surface(&objects, &world, &mut effects, &mut fx);
        for (_, p) in effects.particles.iter() {
            assert!(
                p.base.instance == -1 || p.base.watching(&host),
                "frame {frame}: an effect on instance {} watches {:?}, which is gone",
                p.base.instance,
                p.base.watch
            );
        }
    }
    assert!(destruction.debris.is_empty(), "every piece ended");
    // The `debrislife` notes (PT48): each piece is made, ends and is freed
    // once, in that order, under one make order.
    let notes = &destruction.life_notes;
    let made: Vec<u32> = notes
        .iter()
        .filter(|n| n.event == "make")
        .map(|n| n.serial)
        .collect();
    assert!(!made.is_empty(), "the deaths made debris");
    assert_eq!(
        made,
        (0..u32::try_from(made.len()).unwrap()).collect::<Vec<_>>()
    );
    for serial in made {
        let events: Vec<&str> = notes
            .iter()
            .filter(|n| n.serial == serial)
            .map(|n| n.event)
            .collect();
        assert_eq!(events.first(), Some(&"make"), "piece {serial}");
        assert_eq!(events.last(), Some(&"free"), "piece {serial}: {events:?}");
        assert_eq!(events.iter().filter(|&&e| e == "free").count(), 1);
    }
}

/// `FClientGuidedGameobj`'s type 1 death (la1, f3732 on in the C++): the
/// missile's munition's `explosion_arch` (`FClientGameobj::Slot170`, any
/// archetype's) starts, whose `li_missile02_impact` stands in the world
/// (instance -1, `Action_Explode`'s world one-shot). Before, the port read
/// no `explosion_arch` for a missile and its death made nothing.
#[test]
fn a_destroyed_missile_shows_its_impact() {
    use game_sim::object::world::ProjectileSpawn;

    let root = outdir();
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    };
    let source = Host::new(root.join("data"));
    let mut data = GameData::new();
    data.load(&source, &config, None);
    let mut strings = data.strings.clone();
    let effects_db = EffectArchDb::from_config(&source, &config, &|_| true, &mut strings);
    let wc = WorldConfig {
        single_player: true,
        server_physics: false,
        client_hand_over: true,
        ..WorldConfig::default()
    };
    let mut world = World::new(Arc::new(data), wc).with_assets(Assets::new(root.join("data")));
    let system = create_id(b"fp7");
    world.load_system(system);
    let munition = create_id(b"missile01_mark01_rtc_ammo");
    let missile = world
        .create_guided(
            system,
            &ProjectileSpawn {
                archetype: munition,
                owner: 0,
                position: Vector::new(3000.0, 0.0, 3000.0),
                orientation: Matrix::IDENTITY,
                velocity: Vector::new(0.0, 0.0, -100.0),
                target: None,
                angular_velocity: Vector::ZERO,
            },
        )
        .expect("the missile");
    let id = world.get(missile).expect("the missile").simple.id;
    world.hold_for_client(missile);
    world.destroy(missile, 0);
    world.reap();
    let held = world.held_handle(id).expect("the missile is held");
    let mut objects = ClientObjects::default();
    let key = objects.register(
        ClientObject {
            id,
            kind: ClientObjectKind::Guided,
            archetype: munition,
            handle: Some(held),
            remote_physics: false,
        },
        &world,
    );
    let mut effects = SpaceEffects::default();
    let mut fx = game_app::fx_host::no_fx();
    let mut rng = CrtRand::default();
    let mut destruction = Destruction::default();
    destruction.die(
        Death {
            id,
            destroy_type: 1,
            key,
            handle: held,
        },
        &mut DestructionCx {
            world: &mut world,
            objects: &mut objects,
            effects: &mut effects,
            db: &effects_db,
            fx: &mut fx,
            options: SpawnOptions {
                effects: true,
                particles: true,
            },
            player: None,
            rng: &mut rng,
        },
    );
    let impact = effects_db
        .find(create_id(b"li_missile02_impact"))
        .expect("the impact's archetype");
    let world_effects: Vec<_> = effects
        .particles
        .iter()
        .filter(|(_, p)| p.base.instance == -1 && p.base.watch.is_none())
        .collect();
    assert!(
        !world_effects.is_empty(),
        "the impact ({:?}) stands in the world",
        impact.nickname_id
    );
    // Its explosion (lifetime 0, `process = disappear`) finished the
    // missile at once.
    assert!(objects.is_done(key), "the missile is done");
}
