//! The single-player client's collision pass over the original data
//! (`outdir/`, decision O15; work package P5.6, D1423):
//! `ClientObjDb_ProcessCollisions` and the sides' `Slot194`
//! ([`game_app::space_frame::process_collisions`], run by
//! [`game_app::space_frame::simulate`]).
//!
//! - `a_bullet_reports_its_hit_and_ends`: a bullet fired at a ship of
//!   Cinderwell (`he01`) hits it within a few frames; the hit goes to the
//!   local server as `SPMunitionCollision` (the munition, its owner, the
//!   ship's id, the sub-object hit and the point), the hull's side reports
//!   nothing (a bullet has no id), and the bullet is dead and stopped, so
//!   it reports once.
//! - `two_ships_report_each_other`: two ships that close on each other
//!   each report the other (`SPObjCollision`: the reporter as the source,
//!   the other as the target, the collision damage of their relative
//!   speed).
//! - `a_fields_rock_shows_what_hits_it_once_its_cube_is_told` and
//!   `a_fields_mine_goes_off_and_stays`: the asteroid fields' rocks
//!   ([`game_app::environment::field_rocks`], PT97).
//!
//! Without the data it prints a notice.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use game_app::hit_effects::MunitionHit;
use game_app::objects::{ClientObject, ClientObjectKind, ClientObjects};
use game_app::space_frame::{FrameHits, LocalPlayer, simulate};
use game_sim::data::config::{DataConfig, GameData};
use game_sim::equip::{Equip, EquipKind, Fate};
use game_sim::object::damage::DamageEntry;
use game_sim::object::world::{Assets, ProjectileSpawn, ShipSpawn, WorldConfig};
use game_sim::object::{KindData, ObjHandle, World};
use game_sim::protocol::{ClientMessage, ToServer};
use neuron_client::render::effects::host::{FxCreateError, FxHandle, ParticleHost, ParticleVis};
use neuron_core::id::create_id;
use neuron_core::math::{Matrix, Vector};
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

/// A single-player world on the data with Cinderwell loaded, as the client
/// steps it (no server physics); `None` without the data.
fn world() -> Option<(World, u32)> {
    world_of(true)
}

/// [`world`], or that of a remote server's client.
fn world_of(single_player: bool) -> Option<(World, u32)> {
    let root = outdir();
    let config = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini")?;
    let mut data = GameData::new();
    data.load(&Host::new(root.join("data")), &config, None);
    let wc = WorldConfig {
        single_player,
        server_physics: false,
        ..WorldConfig::default()
    };
    let mut world = World::new(Arc::new(data), wc).with_assets(Assets::new(root.join("data")));
    let system = create_id(b"he01");
    world.load_system(system);
    Some((world, system))
}

fn ship(world: &mut World, system: u32, at: Vector) -> ObjHandle {
    let spawn = ShipSpawn::new(
        create_id(b"ge_fighter"),
        create_id(b"msn_playerloadout"),
        at,
        Matrix::IDENTITY,
    );
    world.spawn_ship(system, &spawn).expect("the ship")
}

/// The client's frames until a report comes back, at most `frames`.
fn run(world: &mut World, system: u32, frames: u32) -> Vec<ClientMessage> {
    run_hits(world, system, frames).0
}

/// [`run`] with the munitions' hits of the collision pass.
fn run_hits(world: &mut World, system: u32, frames: u32) -> (Vec<ClientMessage>, Vec<MunitionHit>) {
    let objects = ClientObjects::default();
    let mut all = Vec::new();
    let mut hits = FrameHits::default();
    for _ in 0..frames {
        all.extend(
            simulate(world, &objects, system, PLAYER, 1.0 / 30.0, &mut hits)
                .into_iter()
                .filter_map(|m| match m {
                    ToServer::Client(m) => Some(m),
                    _ => None,
                }),
        );
        if !all.is_empty() {
            break;
        }
    }
    (all, hits.munitions)
}

#[test]
fn a_bullet_reports_its_hit_and_ends() {
    let Some((mut world, system)) = world() else {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    };
    let shooter = ship(&mut world, system, Vector::new(0.0, 0.0, 0.0));
    let target = ship(&mut world, system, Vector::new(0.0, 0.0, -200.0));
    let shooter_id = world.get(shooter).expect("shooter").simple.id;
    let target_id = world.get(target).expect("target").simple.id;
    let munition = create_id(b"veilborn_torpedo01_rtc_ammo");
    let bullet = world
        .create_bullet(
            system,
            &ProjectileSpawn {
                archetype: munition,
                owner: shooter_id,
                position: Vector::new(0.0, 0.0, -30.0),
                orientation: Matrix::IDENTITY,
                velocity: Vector::new(0.0, 0.0, -600.0),
                target: None,
                angular_velocity: Vector::ZERO,
            },
        )
        .expect("the bullet");

    let (reports, hits) = run_hits(&mut world, system, 30);
    let [ClientMessage::MunCollision(hit)] = reports.as_slice() else {
        panic!("one munition report: {reports:?}");
    };
    // The target's `Slot1a4`: the bullet's record, its velocity before the
    // hit stops it, the normal facing the bullet (+Z, back toward it).
    let [effects] = hits.as_slice() else {
        panic!("one munition hit: {hits:?}");
    };
    assert_eq!(
        (
            effects.shot,
            effects.target,
            effects.munition,
            effects.owner,
            effects.beam
        ),
        (bullet, target, munition, shooter_id, true)
    );
    assert_eq!(effects.target_sub, hit.field_0c);
    assert_eq!(effects.velocity, Vector::new(0.0, 0.0, -600.0));
    assert!(
        effects.normal.z > 0.0,
        "facing the bullet: {:?}",
        effects.normal
    );
    assert_eq!(
        (hit.field_00, hit.field_04, hit.object_id),
        (munition, shooter_id, target_id)
    );
    println!("hit sub-object {} at {:?}", hit.field_0c, hit.hit_position);
    assert!(
        (hit.hit_position[2] + 200.0).abs() < 50.0,
        "on the target's hull: {:?}",
        hit.hit_position
    );
    let Some(KindData::Beam(b)) = world.get(bullet).map(|o| &o.data) else {
        panic!("the bullet stays until the beam list lets it go");
    };
    assert!(!b.projectile.is_alive());
    assert_eq!(b.velocity, Vector::ZERO);
    // It ends where it struck (`PhysicalSystem::GenerateCollisions` writes
    // the hit point into its `WorldPosition`), and so does its instance,
    // where its trail stays: not where its last move had put it.
    let engine = &world.get(bullet).expect("the bullet").engine;
    assert_eq!(engine.position.to_words(), hit.hit_position);
    let at = world.scene().instance_transform(engine.instance);
    assert_eq!(at.translation, engine.position);
    assert!(
        run(&mut world, system, 5).is_empty(),
        "a dead bullet reports nothing"
    );
}

/// PT335: a small rock shot between two hits on a ship knows that one
/// report went before it, so its crate is asked for after the first hit's
/// report and before the second's, as the reference's calls run.
#[test]
fn a_shot_rock_keeps_its_place_among_the_reports() {
    let Some((mut world, system)) = world() else {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    };
    let shooter = ship(&mut world, system, Vector::ZERO);
    let target = ship(&mut world, system, Vector::new(0.0, 0.0, -200.0));
    let shooter = world.get(shooter).expect("shooter").simple.id;
    let target = world.get(target).expect("target").simple.id;
    let rock = world
        .spawn_dynamic_asteroid(system, create_id(b"DAsteroid_badlands_small1"))
        .expect("the rock");
    world.beam_object(rock, Vector::new(500.0, 0.0, -200.0), Matrix::IDENTITY);
    world.set_collisions(rock, true);
    // Two on the ship and, made between them, one on the rock.
    for x in [0.0, 500.0, 0.0] {
        world
            .create_bullet(
                system,
                &ProjectileSpawn {
                    archetype: create_id(b"veilborn_torpedo01_rtc_ammo"),
                    owner: shooter,
                    position: Vector::new(x, 0.0, -170.0),
                    orientation: Matrix::IDENTITY,
                    velocity: Vector::new(0.0, 0.0, -1800.0),
                    target: None,
                    angular_velocity: Vector::ZERO,
                },
            )
            .expect("the bullet");
    }
    let objects = ClientObjects::default();
    let mut hits = FrameHits::default();
    let reports = simulate(&mut world, &objects, system, PLAYER, 1.0 / 30.0, &mut hits);
    let hit_ids: Vec<u32> = reports
        .iter()
        .map(|m| match m {
            ToServer::Client(ClientMessage::MunCollision(c)) => c.object_id,
            other => panic!("only munition reports: {other:?}"),
        })
        .collect();
    // The bullet's own report of the rock follows the rock's request.
    assert_eq!(hit_ids, [target, 0, target]);
    let [shot] = hits.rocks.as_slice() else {
        panic!("one rock shot: {hits:?}");
    };
    assert_eq!((shot.rock, shot.shooter, shot.reported), (rock, shooter, 1));
}

#[test]
fn two_ships_report_each_other() {
    let Some((mut world, system)) = world() else {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    };
    let a = ship(&mut world, system, Vector::new(0.0, 0.0, 0.0));
    let b = ship(&mut world, system, Vector::new(0.0, 0.0, -40.0));
    // Closing at 100 m/s.
    world.add_to_velocity(a, Vector::new(0.0, 0.0, -50.0));
    world.add_to_velocity(b, Vector::new(0.0, 0.0, 50.0));
    let a_id = world.get(a).expect("a").simple.id;
    let b_id = world.get(b).expect("b").simple.id;
    let reports = run(&mut world, system, 30);
    let pairs: Vec<(u32, u32)> = reports
        .iter()
        .map(|m| match m {
            ClientMessage::ObjCollision(c) => {
                assert!(c.field_10.is_finite());
                (c.target_object_id, c.object_id)
            }
            other => panic!("only collision reports: {other:?}"),
        })
        .collect();
    assert!(
        pairs.contains(&(a_id, b_id)) && pairs.contains(&(b_id, a_id)),
        "{pairs:?}"
    );
}

/// D1117: the collision pass tells each side of a ship-to-ship collision
/// (`Slot1a0`) with the contact point, which the player's ship's damage
/// arrows read (`FlashFromPosition`).
#[test]
fn a_collision_tells_both_ships_where_it_struck() {
    let Some((mut world, system)) = world() else {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    };
    let a = ship(&mut world, system, Vector::new(0.0, 0.0, 0.0));
    let b = ship(&mut world, system, Vector::new(0.0, 0.0, -40.0));
    world.add_to_velocity(a, Vector::new(0.0, 0.0, -50.0));
    world.add_to_velocity(b, Vector::new(0.0, 0.0, 50.0));
    let objects = ClientObjects::default();
    let mut hits = FrameHits::default();
    for _ in 0..30 {
        let reports = simulate(&mut world, &objects, system, PLAYER, 1.0 / 30.0, &mut hits);
        if !reports.is_empty() {
            break;
        }
    }
    let told: Vec<ObjHandle> = hits.collisions.iter().map(|c| c.target).collect();
    assert!(told.contains(&a) && told.contains(&b), "{told:?}");
    // The contact lies between the two ships, and each side was struck by
    // the other.
    for c in &hits.collisions {
        assert!(c.point.z < 0.0 && c.point.z > -40.0, "{:?}", c.point);
        assert_eq!(c.other, if c.target == a { b } else { a });
    }
    assert!(hits.munitions.is_empty());
    assert_eq!(
        hits.order,
        (0..hits.collisions.len())
            .map(game_app::space_frame::FrameHit::Collision)
            .collect::<Vec<_>>()
    );
    // D1423: each side's `Slot1a0` shows its surface effect for the
    // collision (the hull's record, or its shield's), each drawing from
    // the client's `rand`.
    use game_app::cli_arch::CliArchDb;
    use game_app::effect_arch::EffectArchDb;
    use game_app::effect_spawn::SpawnOptions;
    use game_app::hit_effects::{HitCx, HitEffects};
    use game_app::objects::{ClientObject, ClientObjectKind};
    use game_app::space_effects::SpaceEffects;
    let root = outdir();
    let config = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini").expect("config");
    let source = Host::new(root.join("data"));
    let mut strings = world.data().strings.clone();
    let db = EffectArchDb::from_config(&source, &config, &|_| true, &mut strings);
    let cli = CliArchDb::from_config(&source, &config);
    let mut objects = ClientObjects::default();
    for h in [a, b] {
        let id = world.get(h).expect("the ship").simple.id;
        objects.register(
            ClientObject {
                id,
                kind: ClientObjectKind::Ship,
                archetype: 0,
                handle: Some(h),
                remote_physics: false,
            },
            &world,
        );
    }
    let mut effects = SpaceEffects::default();
    let mut fx = game_app::fx_host::no_fx();
    let mut rng = neuron_core::rng::CrtRand::default();
    let mut cx = HitCx {
        world: &world,
        objects: &objects,
        effects: &mut effects,
        db: &db,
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
    let mut slots = HitEffects::default();
    for c in &hits.collisions {
        slots.slot_1a0(c, &mut cx);
    }
    let subs: Vec<u16> = hits.collisions.iter().map(|c| c.target_sub).collect();
    println!(
        "collision effects: {} live, subs {subs:x?}, next rand {}",
        effects.live(),
        rng.rand()
    );
    assert_eq!(effects.live(), hits.collisions.len(), "one effect per side");
    // The same contacts on the hulls: the hull's `surface_hit_effects`
    // record for `CalcCollisionDamage(|point|, own mass, other's mass)`.
    let mut effects = SpaceEffects::default();
    let mut rng = neuron_core::rng::CrtRand::default();
    let mut cx = HitCx {
        world: &world,
        objects: &objects,
        effects: &mut effects,
        db: &db,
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
    for c in &hits.collisions {
        let hull = game_app::hit_effects::CollisionHit {
            target_sub: 1,
            ..*c
        };
        slots.slot_1a0(&hull, &mut cx);
    }
    assert_eq!(
        effects.live(),
        hits.collisions.len(),
        "one hull effect per side"
    );
}

/// PT131: which part of a ship a shot strikes hangs on its shield, as the
/// shooter's client has it, and that is what the server books
/// (`SPMunitionCollision`). A shield that went down lets the shots through
/// to the hull until its rebuild time is over, which is counted on the
/// world's clock: with a clock that stands still the hull would take them
/// for good.
#[test]
fn a_shield_that_is_back_takes_the_shots_again() {
    let Some((mut world, system)) = world_of(false) else {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    };
    let shooter = ship(&mut world, system, Vector::new(0.0, 0.0, 0.0));
    let target = ship(&mut world, system, Vector::new(0.0, 0.0, -200.0));
    let shooter = world.get(shooter).expect("shooter").simple.id;
    let shield = {
        let equipped = world.get(target).unwrap().equipped.as_deref().unwrap();
        let is_shield = |e: &&Equip| matches!(e.kind, EquipKind::Shield(_));
        let found = equipped.equipment.iter().find(is_shield);
        found.expect("the target's shield").id
    };
    let mut objects = ClientObjects::default();
    let ship = ClientObject {
        id: world.get(target).unwrap().simple.id,
        kind: ClientObjectKind::Ship,
        archetype: world.get(target).unwrap().archetype,
        handle: Some(target),
        remote_physics: false,
    };
    objects.register(ship, &world);
    let player = LocalPlayer {
        ship: shooter,
        ..PLAYER
    };
    let frame = |world: &mut World| {
        let mut hits = FrameHits::default();
        let sent = simulate(world, &objects, system, player, 1.0 / 30.0, &mut hits);
        sent.into_iter().find_map(|m| match m {
            ToServer::Client(ClientMessage::MunCollision(hit)) => Some(hit.field_0c),
            _ => None,
        })
    };
    // What the shooter's client tells the server its shot struck.
    let struck = |world: &mut World| {
        let bullet = ProjectileSpawn {
            archetype: create_id(b"li_gun01_mark01_ammo"),
            owner: shooter,
            position: Vector::new(0.0, 0.0, -30.0),
            orientation: Matrix::IDENTITY,
            velocity: Vector::new(0.0, 0.0, -600.0),
            target: None,
            angular_velocity: Vector::ZERO,
        };
        world.create_bullet(system, &bullet).expect("the bullet");
        let mut frames = 0..30;
        frames.find_map(|_| frame(world)).expect("the shot strikes")
    };
    // 15 s of frames; the ship's shield takes 12 s.
    let wait = |world: &mut World, clock: bool| {
        for _ in 0..450 {
            if clock {
                world.update_global_time(1.0 / 30.0);
            }
            assert_eq!(frame(world), None);
        }
    };
    assert_eq!(struck(&mut world), shield);
    let down = DamageEntry {
        sub_obj_id: shield,
        hit_pts: 0.0,
        fate: Fate::None,
    };
    world.client_apply_damage_entries(target, &[down], false);
    assert_ne!(struck(&mut world), shield, "the shield is down");
    wait(&mut world, false);
    assert_ne!(struck(&mut world), shield, "no time has passed");
    wait(&mut world, true);
    assert_eq!(struck(&mut world), shield, "the shield is back");
}

/// PT296, PT297: a ray meets a ship's shield and then its hull, a hit each
/// (`FindRayCollisions` takes one per ledge). The rays to the sun and the
/// aim of the guns both pass over the shield's, so a shielded ship hides
/// the sun behind it and is what the crosshair is on.
#[test]
fn a_ray_meets_a_ship_in_its_shield() {
    use game_app::hud::targetable_objects::aim::camera_ray_pick_to;
    use game_app::objects::ObjectView;
    let Some((mut world, system)) = world_of(false) else {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    };
    let target = ship(&mut world, system, Vector::new(0.0, 0.0, -200.0));
    let id = world.get(target).expect("the ship").simple.id;
    let (from, to) = (Vector::ZERO, Vector::new(0.0, 0.0, -1000.0));
    let hits = world.sun_ray_hits(system, from, to);
    assert!(hits.iter().all(|h| h.object == id));
    assert!(hits[0].shield, "the shield first");
    assert!(hits.iter().any(|h| !h.shield), "then the hull");

    let mut camera = neuron_client::ui::camera::Camera::default();
    camera.world_pos = from;
    let aim = camera_ray_pick_to(&world, &camera, system, to, None, false);
    assert_eq!(aim.object, Some(target), "the crosshair is on the ship");
    assert!(aim.distance < 200.0, "on its hull: {}", aim.distance);
}

/// D1423: the player's ship shows its own surface hit only with
/// `SURFACE_HIT_EFFECTS` on and its splash only with `SPLASH_HIT_EFFECTS`
/// on (off by default); another ship shows both, and the picks draw the
/// same either way.
#[test]
fn the_players_own_hits_follow_the_hit_effect_options() {
    use game_app::cli_arch::CliArchDb;
    use game_app::effect_arch::EffectArchDb;
    use game_app::effect_spawn::SpawnOptions;
    use game_app::hit_effects::{HitCx, HitEffects};
    use game_app::space_effects::SpaceEffects;
    let Some((mut world, system)) = world() else {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    };
    let root = outdir();
    let config = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini").expect("config");
    let source = Host::new(root.join("data"));
    let mut strings = world.data().strings.clone();
    let db = EffectArchDb::from_config(&source, &config, &|_| true, &mut strings);
    let cli = CliArchDb::from_config(&source, &config);
    let shooter = ship(&mut world, system, Vector::new(0.0, 0.0, 0.0));
    let target = ship(&mut world, system, Vector::new(0.0, 0.0, -200.0));
    let shooter_id = world.get(shooter).expect("shooter").simple.id;
    let target_id = world.get(target).expect("target").simple.id;
    let munition = create_id(b"veilborn_torpedo01_rtc_ammo");
    world
        .create_bullet(
            system,
            &ProjectileSpawn {
                archetype: munition,
                owner: shooter_id,
                position: Vector::new(0.0, 0.0, -30.0),
                orientation: Matrix::IDENTITY,
                velocity: Vector::new(0.0, 0.0, -600.0),
                target: None,
                angular_velocity: Vector::ZERO,
            },
        )
        .expect("the bullet");
    let (_, hits) = run_hits(&mut world, system, 30);
    let [hit] = hits.as_slice() else {
        panic!("one munition hit: {hits:?}");
    };
    assert!(
        (0xfff0..0xffff).contains(&hit.target_sub),
        "the target's shield takes the hit"
    );
    let shield_hit = *hit;
    // The options' cases on the hull's path: the hit moved to the hull.
    let hit = &MunitionHit {
        target_sub: 1,
        ..*hit
    };
    let mut objects = ClientObjects::default();
    objects.register(
        ClientObject {
            id: target_id,
            kind: ClientObjectKind::Ship,
            archetype: 0,
            handle: Some(target),
            remote_physics: false,
        },
        &world,
    );
    // The effects one hit makes, and the draws it takes, with the target
    // the player's ship or not and the two options.
    let effects_of_hit = |hit: &MunitionHit, player: bool, surface: bool, splash: bool| {
        let mut effects = SpaceEffects::default();
        let mut fx = game_app::fx_host::no_fx();
        let mut rng = neuron_core::rng::CrtRand::default();
        let mut cx = HitCx {
            world: &world,
            objects: &objects,
            effects: &mut effects,
            db: &db,
            cli: &cli,
            fx: &mut fx,
            options: SpawnOptions {
                effects: true,
                particles: true,
            },
            rng: &mut rng,
            player: player.then_some(target),
            surface_hits: surface,
            splash_hits: splash,
            rock_effects: &mut std::collections::BTreeMap::new(),
        };
        HitEffects::default().slot_1a4(hit, &mut cx);
        let visuals: Vec<Vec<u8>> = effects
            .particles
            .iter()
            .filter_map(|(_, p)| p.vis.as_ref().map(|v| v.nickname.clone()))
            .collect();
        let listed: usize = effects.object_lists.values().map(|l| l.nodes.len()).sum();
        (effects.live(), rng.rand(), visuals, listed)
    };
    let effects_of = |player: bool, surface: bool, splash: bool| {
        let (live, next, _, _) = effects_of_hit(hit, player, surface, splash);
        (live, next)
    };
    // Another ship's hit: the surface effect and the splash, whatever
    // the options.
    let (all, next) = effects_of(false, false, false);
    assert_eq!(all, 2, "another ship shows its hit");
    // The splash goes into the struck ship's effect list
    // (`CliCreateEffectOneShot(arch, this, ...)`), which its draw sweeps;
    // the surface effect is kept in the ship's hit slots alone.
    assert_eq!(effects_of_hit(hit, false, false, false).3, 1);
    // The player's own hit: the defaults (surface on, splash off) show
    // the surface effect only; both off nothing; both on everything.
    let (defaults, next_defaults) = effects_of(true, true, false);
    let (none, next_none) = effects_of(true, false, false);
    let (splash, _) = effects_of(true, false, true);
    let (both, _) = effects_of(true, true, true);
    assert_eq!((defaults, none, splash, both), (1, 0, 1, 2));
    // The picks draw the same whatever is shown.
    assert_eq!((next, next_defaults), (next_none, next_none));

    // `FClientShipGameobj::Slot1a4`'s hit bits, which the HUD camera's
    // shake takes (`HudCameraUpdateShake`): bit 0 for the hull, bit 1 for
    // the shield, cleared once taken.
    let mut voices = HitEffects::default();
    for (h, hull, shield) in [(hit, true, false), (&shield_hit, false, true)] {
        let mut effects = SpaceEffects::default();
        let mut fx = game_app::fx_host::no_fx();
        let mut rng = neuron_core::rng::CrtRand::default();
        let mut cx = HitCx {
            world: &world,
            objects: &objects,
            effects: &mut effects,
            db: &db,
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
        voices.slot_1a4(h, &mut cx);
        let taken = voices.take_ship_hits(target);
        assert_eq!((taken.hull, taken.shield), (hull, shield));
        let again = voices.take_ship_hits(target);
        assert!(!again.hull && !again.shield, "cleared once taken");
    }

    // The hit on the shield (`CliShieldEquipFxMunitionHit`): the dominant
    // generator's `shield_hit_effects` pick as the surface effect, then
    // the munition's splash, with the same draws as the hull's path.
    let generator = world
        .get(target)
        .and_then(|o| o.equipped.as_deref())
        .and_then(|eq| eq.equipment.by_id(shield_hit.target_sub))
        .and_then(|e| match &e.kind {
            game_sim::equip::EquipKind::Shield(s) => s.dominant.map(|(id, _)| id),
            _ => None,
        })
        .expect("the shield's dominant generator");
    let Some(game_app::cli_arch::EqCompanion::ShieldGenerator { hit_effects, .. }) =
        cli.equipment(generator)
    else {
        panic!("the generator's companion");
    };
    let shield_visuals: Vec<Vec<u8>> = hit_effects
        .iter()
        .flat_map(|(_, ids)| ids.iter())
        .filter_map(|&id| db.find(id).and_then(|a| a.vis_effect.clone()))
        .map(|v| v.to_ascii_lowercase())
        .collect();
    assert!(!shield_visuals.is_empty(), "the generator has hit effects");
    let (live, shield_next, visuals, _) = effects_of_hit(&shield_hit, false, true, false);
    assert_eq!(live, 2, "the shield's hit effect and the splash");
    assert!(
        visuals
            .iter()
            .any(|v| shield_visuals.contains(&v.to_ascii_lowercase())),
        "the shield's own hit effect shows: {visuals:?}"
    );
    assert_eq!(shield_next, next, "the same two draws as the hull's path");

    // Once the target explodes (`FClientEquippedObj::Slot1b0`), its shield
    // item is destroyed and its wrapper holds no equipment, so a hit on
    // the shield takes the hull's path.
    world.client_explode_equipped(target);
    let mut effects = SpaceEffects::default();
    let mut fx = game_app::fx_host::no_fx();
    let mut rng = neuron_core::rng::CrtRand::default();
    let mut cx = HitCx {
        world: &world,
        objects: &objects,
        effects: &mut effects,
        db: &db,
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
    HitEffects::default().slot_1a4(&shield_hit, &mut cx);
    let visuals: Vec<Vec<u8>> = effects
        .particles
        .iter()
        .filter_map(|(_, p)| p.vis.as_ref().map(|v| v.nickname.to_ascii_lowercase()))
        .collect();
    assert!(!visuals.is_empty(), "the hull's hit effect shows");
    assert!(
        !visuals.iter().any(|v| shield_visuals.contains(v)),
        "no shield hit effect after the explosion: {visuals:?}"
    );

    // A part the shatter cuts off is a plain object opened on the ship's
    // archetype, and a hit on it picks from that archetype's surface
    // records, as `CompanionOfObjectArchetype` reads them.
    let ship_records = game_app::hit_effects::surface_records(&world, target);
    assert!(!ship_records.is_empty(), "the ship has surface records");
    let pieces = world.collect_shatter_pieces(target, 8);
    let piece = *pieces.first().expect("a part comes off");
    let o = world.get(piece).expect("the part");
    assert_eq!(o.kind, game_sim::object::ObjectKind::Object);
    assert_eq!(
        game_app::hit_effects::surface_records(&world, piece),
        ship_records,
        "the part's records are its ship's"
    );
}

/// PT137: where a wing came off, a cap covers the ship
/// (`AttachDamageObjs`), a model with a body of its own. What hits the cap
/// hits the ship (`ResolveCollisionSide`: `GetRoot` of the part first): the
/// report for the server names the ship and its hull, and the ship shows
/// the hit. So the crosshair over the cap is on the ship.
#[test]
fn a_shot_at_a_lost_wings_cap_hits_the_ship() {
    let Some((mut world, system)) = world() else {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    };
    let shooter = ship(&mut world, system, Vector::new(0.0, 0.0, 5000.0));
    let shooter = world.get(shooter).expect("the shooter").simple.id;
    let spawn = ShipSpawn::new(
        create_id(b"dm_elite"),
        create_id(b"MSN01a_Donau_Escort"),
        Vector::ZERO,
        Matrix::IDENTITY,
    );
    let target = world.spawn_ship(system, &spawn).expect("the target");
    let target_id = world.get(target).expect("the target").simple.id;
    // Its shield goes down and its parts come off.
    let eq = world.get(target).unwrap().equipped.as_deref().unwrap();
    let mut entries: Vec<DamageEntry> = eq
        .equipment
        .iter()
        .filter(|e| matches!(e.kind, EquipKind::Shield(_)))
        .map(|e| (e.id, Fate::None))
        .chain(
            eq.arch_groups
                .iter()
                .filter(|g| g.separable)
                .map(|g| (g.id, Fate::Separated)),
        )
        .map(|(sub_obj_id, fate)| DamageEntry {
            sub_obj_id,
            hit_pts: 0.0,
            fate,
        })
        .collect();
    world.client_apply_damage_entries(target, &entries, false);
    entries.retain(|e| e.fate != Fate::None);
    let list = game_sim::object::damage::DamageList {
        entries,
        ..Default::default()
    };
    let before = world.objects_in(system);
    let (pieces, _) = world.client_destroy_groups(target, &list);
    assert!(!pieces.is_empty(), "parts come off");
    let made = |h: &ObjHandle| !before.contains(h) && !pieces.iter().any(|p| p.piece == *h);
    let caps: Vec<ObjHandle> = world.objects_in(system).into_iter().filter(made).collect();
    let on_ship = |world: &World, h: ObjHandle| world.root_object(h) == target;
    assert!(caps.iter().any(|&h| on_ship(&world, h)), "caps on the ship");
    // The pieces out of the way.
    for p in &pieces {
        world.set_collisions(p.piece, false);
    }

    // A line that meets a cap before anything else.
    let line = caps
        .iter()
        .filter(|&&h| on_ship(&world, h))
        .find_map(|&cap| {
            let at = world.get(cap)?.engine.position;
            let steps = [-1.0_f32, 0.0, 1.0];
            let ways = steps
                .iter()
                .flat_map(|&x| steps.iter().map(move |&y| (x, y)))
                .flat_map(|(x, y)| steps.iter().map(move |&z| Vector::new(x, y, z)));
            ways.filter(|w| (w.x, w.y, w.z) != (0.0, 0.0, 0.0))
                .find_map(|w| {
                    let k = 60.0 / (w.x * w.x + w.y * w.y + w.z * w.z).sqrt();
                    let from = Vector::new(at.x + w.x * k, at.y + w.y * k, at.z + w.z * k);
                    let hits = world.physics(system)?.find_ray_collisions(from, at, 1);
                    let first = hits.first()?;
                    (first.user_key == cap.to_key()).then_some((from, at))
                })
        });
    let (from, at) = line.expect("a cap in the open");

    let mut camera = neuron_client::ui::camera::Camera::default();
    camera.world_pos = from;
    let aimed_at = |ignore| {
        use game_app::hud::targetable_objects::aim::camera_ray_pick_to;
        camera_ray_pick_to(&world, &camera, system, at, ignore, false).object
    };
    assert_eq!(aimed_at(None), Some(target), "the crosshair is on the ship");
    assert_ne!(
        aimed_at(Some(target)),
        Some(target),
        "unless it is one's own"
    );

    let speed = 10.0;
    world
        .create_bullet(
            system,
            &ProjectileSpawn {
                archetype: create_id(b"li_gun01_mark01_ammo"),
                owner: shooter,
                position: from,
                orientation: Matrix::IDENTITY,
                velocity: Vector::new(
                    (at.x - from.x) * speed,
                    (at.y - from.y) * speed,
                    (at.z - from.z) * speed,
                ),
                target: None,
                angular_velocity: Vector::ZERO,
            },
        )
        .expect("the bullet");
    let (reports, hits) = run_hits(&mut world, system, 30);
    let [ClientMessage::MunCollision(report)] = reports.as_slice() else {
        panic!("one report: {reports:?}");
    };
    assert_eq!(report.object_id, target_id, "the ship is reported");
    assert_eq!(report.field_0c, 1, "its hull");
    let shown: Vec<_> = hits.iter().map(|h| (h.target, h.target_sub)).collect();
    assert_eq!(shown, [(target, 1)], "the ship shows it");
}

/// The particle systems shown: each made and not yet cleaned up.
#[derive(Default)]
struct Shown(std::collections::BTreeSet<usize>);

impl ParticleHost for Shown {
    fn create(&mut self, _: &ParticleVis) -> Result<FxHandle, FxCreateError> {
        Err(FxCreateError::NoNode)
    }
    fn cleanup(&mut self, fx: FxHandle) {
        self.0.remove(&fx.0);
    }
    fn release_vis(&mut self, _: &ParticleVis) {}
    fn dispatch(&mut self, _: FxHandle, _: u32) {}
    fn finished(&mut self, _: FxHandle, _: u32) -> bool {
        false
    }
    fn set_intensity(&mut self, _: FxHandle, _: f32) {}
    fn set_lod(&mut self, _: FxHandle, _: f32) {}
    fn place(&mut self, _: FxHandle, _: &[f32; 12]) {}
    fn compose(&mut self, _: FxHandle) {}
    fn update(&mut self, _: FxHandle, _: f32) {}
    fn draw(&mut self, _: FxHandle) {}
    fn report(&mut self, _: String) {}
}

/// PT134: an object keeps three surface hits. The fourth takes the place
/// of the oldest, whose particle system is gone in the same call
/// (`ParticleEffectCleanupParticleFx` before `ParticleEffectArmDeath`)
/// and does not run out where it was. The hull's hits and the shield's
/// share the three; another object has its own.
#[test]
fn an_object_never_shows_more_than_three_surface_hits() {
    use game_app::hit_effects::{HitCx, HitEffects};
    let Some((mut world, system)) = world() else {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    };
    let (db, cli) = effect_data(&world);
    let mut objects = ClientObjects::default();
    let [struck, other] = [0.0, 200.0].map(|x| {
        let h = ship(&mut world, system, Vector::new(x, 0.0, 0.0));
        let id = world.get(h).expect("the ship").simple.id;
        objects.register(
            ClientObject {
                id,
                kind: ClientObjectKind::Ship,
                archetype: 0,
                handle: Some(h),
                remote_physics: false,
            },
            &world,
        );
        h
    });
    let hit = |target: ObjHandle, target_sub: u16| MunitionHit {
        shot: target,
        target,
        target_sub,
        munition: create_id(b"veilborn_torpedo01_rtc_ammo"),
        owner: 0,
        beam: true,
        point: Vector::new(if target == struck { 0.0 } else { 200.0 }, 0.0, 5.0),
        normal: Vector::new(0.0, 0.0, 1.0),
        velocity: Vector::new(0.0, 0.0, -600.0),
    };
    let mut effects = game_app::space_effects::SpaceEffects::default();
    let mut fx = game_app::fx_host::Hosts {
        particles: Shown::default(),
        sounds: game_app::audio::Silent::default(),
    };
    let mut rng = neuron_core::rng::CrtRand::default();
    let mut voices = HitEffects::default();
    let mut seen = Vec::new();
    let mut shown = Vec::new();
    let shield = 0xfff0;
    for (target, sub) in [
        (struck, 1),
        (struck, 1),
        (struck, shield),
        (struck, 1),
        (struck, shield),
        (struck, 1),
        (other, 1),
    ] {
        voices.slot_1a4(
            &hit(target, sub),
            &mut HitCx {
                world: &world,
                objects: &objects,
                effects: &mut effects,
                db: &db,
                cli: &cli,
                fx: &mut fx,
                options: game_app::effect_spawn::SpawnOptions {
                    effects: true,
                    particles: true,
                },
                rng: &mut rng,
                // The player's own ship shows its hits without the splash.
                player: Some(target),
                surface_hits: true,
                splash_hits: false,
                rock_effects: &mut std::collections::BTreeMap::new(),
            },
        );
        // The step after the hit: the new effect gets its particle system,
        // and each has less run time left.
        let ids: Vec<_> = effects.particles.iter().map(|(id, _)| id).collect();
        for id in ids {
            let p = effects.particles.get_mut(id).expect("listed");
            p.run_time -= 0.01;
            if !seen.contains(&id) {
                seen.push(id);
                p.fx = Some(FxHandle(seen.len()));
                fx.particles.0.insert(seen.len());
            }
        }
        shown.push(fx.particles.0.iter().copied().collect::<Vec<_>>());
    }
    assert_eq!(seen.len(), 7, "each hit makes one effect");
    assert_eq!(
        shown,
        [
            vec![1],
            vec![1, 2],
            vec![1, 2, 3],
            vec![2, 3, 4],
            vec![3, 4, 5],
            vec![4, 5, 6],
            vec![4, 5, 6, 7],
        ],
        "the oldest goes when the fourth comes"
    );
}

/// What a field's rocks need of the data beside the world: the effect
/// archetypes and the client's companions.
fn effect_data(
    world: &World,
) -> (
    game_app::effect_arch::EffectArchDb,
    game_app::cli_arch::CliArchDb,
) {
    let root = outdir();
    let config = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini").expect("config");
    let source = Host::new(root.join("data"));
    let mut strings = world.data().strings.clone();
    (
        game_app::effect_arch::EffectArchDb::from_config(&source, &config, &|_| true, &mut strings),
        game_app::cli_arch::CliArchDb::from_config(&source, &config),
    )
}

/// The zones of the system's fields that have cube events.
fn changed_zones(world: &World, system: u32) -> Vec<u32> {
    world
        .asteroid_fields(system)
        .iter()
        .filter_map(|f| f.field.zone)
        .filter(|&z| !world.asteroid_field_changes(system, z).is_empty())
        .collect()
}

/// PT97: a field's rock is a client object from its cube's event on
/// (`FCliAsteroidCube::ApplyEvent`). Before it the collision pass drops
/// the rock's contacts (`ResolveCollisionSide`): a bullet flies on and
/// reports nothing. With it a bullet ends on the rock and reports it, the
/// rock shows the munition's splash. A cube that went far ends its records.
#[test]
fn a_fields_rock_shows_what_hits_it_once_its_cube_is_told() {
    use game_app::effect_spawn::SpawnOptions;
    use game_app::environment::field_rocks::FieldRocks;
    use game_app::hit_effects::{HitCx, HitEffects};
    use game_app::space_effects::SpaceEffects;
    use game_app::space_frame::FrameHits;
    use game_sim::object::ObjectKind;
    let Some((mut world, _)) = world() else {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    };
    let (db, cli) = effect_data(&world);
    // `ram_asteroid`'s start, in Keswick's ice field (ve03).
    let system = create_id(b"ve03");
    world.load_system(system);
    world.load_asteroid_fields(system);
    let pos = Vector::new(53637.0, 0.0, -25391.0);
    let observer = ship(&mut world, system, pos);
    world.step(system, 1.0 / 30.0);
    let zones = changed_zones(&world, system);
    let [zone] = zones.as_slice() else {
        panic!("one field about the ship: {zones:?}");
    };
    let events = world.asteroid_field_changes(system, *zone);
    let rock = world
        .find_field_rock(events[0].object_id)
        .expect("a rock of the field");
    let (at, radius) = {
        let o = world.get(rock).expect("the rock");
        (o.engine.position, world.physical_radius_r(rock).0)
    };

    // A bullet into the rock, once before its record and once after.
    let munition = create_id(b"veilborn_torpedo01_rtc_ammo");
    let shoot = |world: &mut World, objects: &ClientObjects| {
        let bullet = world
            .create_bullet(
                system,
                &ProjectileSpawn {
                    archetype: munition,
                    owner: 77,
                    position: Vector::new(at.x, at.y, at.z + radius + 30.0),
                    orientation: Matrix::IDENTITY,
                    velocity: Vector::new(0.0, 0.0, -600.0),
                    target: None,
                    angular_velocity: Vector::ZERO,
                },
            )
            .expect("the bullet");
        let mut hits = FrameHits::default();
        let mut reports = Vec::new();
        for _ in 0..12 {
            reports.extend(simulate(
                world,
                objects,
                system,
                PLAYER,
                1.0 / 30.0,
                &mut hits,
            ));
            if !reports.is_empty() {
                break;
            }
        }
        let alive = matches!(
            world.get(bullet).map(|o| &o.data),
            Some(KindData::Beam(b)) if b.projectile.is_alive()
        );
        world.destroy(bullet, 0);
        (reports, hits, alive)
    };
    let mut objects = ClientObjects::default();
    let (reports, hits, alive) = shoot(&mut world, &objects);
    assert!(reports.is_empty() && hits.order.is_empty(), "{reports:?}");
    assert!(alive, "the bullet flies on");

    let mut rocks = FieldRocks::default();
    let mut gone = Vec::new();
    rocks.apply(&events, &world, &mut objects, &mut gone);
    let count = rocks.keys().count();
    assert!(gone.is_empty() && count > 0);
    assert_eq!(
        objects
            .bucket(game_app::objects::ClientObjectKind::Asteroid)
            .count(),
        count
    );
    let (_, record) = objects
        .find_by_handle(ObjectKind::Asteroid, rock)
        .expect("the rock's record");
    assert_eq!(record.id, events[0].object_id);
    assert!(
        objects.find(record.id, 0).is_none() && objects.find(record.id, 8).is_some(),
        "bucket 8 only"
    );
    // The same events again (a frame without a server's step) add none.
    rocks.apply(&events, &world, &mut objects, &mut gone);
    assert_eq!((rocks.keys().count(), objects.len()), (count, count));

    let (reports, hits, alive) = shoot(&mut world, &objects);
    let [ToServer::Client(ClientMessage::MunCollision(report))] = reports.as_slice() else {
        panic!("one munition report: {reports:?}");
    };
    assert_eq!(report.object_id, events[0].object_id);
    assert!(!alive, "the bullet ends on it");
    let [hit] = hits.munitions.as_slice() else {
        panic!("one munition hit: {hits:?}");
    };
    assert_eq!(hit.target, rock);

    let mut effects = SpaceEffects::default();
    let mut fx = game_app::fx_host::no_fx();
    let mut rng = neuron_core::rng::CrtRand::default();
    let mut shown = HitEffects::default();
    let mut cx = HitCx {
        world: &world,
        objects: &objects,
        effects: &mut effects,
        db: &db,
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
    shown.slot_1a4(hit, &mut cx);
    assert!(cx.effects.live() > 0, "the splash shows");
    // The ship's collision: the rock's own surface record, which no shipped
    // asteroid has, so nothing shows and nothing is drawn; and no explosion
    // (the shipped fields' rocks do not kill on contact).
    let live = cx.effects.live();
    assert!(
        world
            .data()
            .archetypes
            .asteroids
            .values()
            .all(|a| a.root.surface_hit_effects.is_empty())
    );
    let mut before = cx.rng.clone();
    shown.slot_1a0(
        &game_app::hit_effects::CollisionHit {
            target: rock,
            target_sub: 1,
            other: observer,
            point: hit.point,
            normal: hit.normal,
        },
        &mut cx,
    );
    assert_eq!(cx.effects.live(), live);
    assert_eq!(cx.rng.rand(), before.rand());
    assert!(shown.rock_bursts.is_empty());

    // The ship leaves the field: the cubes go far, their records end.
    if let Some(o) = world.get_mut(observer) {
        o.engine.position = Vector::new(-50_000.0, 40_000.0, 50_000.0);
    }
    for _ in 0..600 {
        world.step(system, 1.0 / 30.0);
        let events = world.asteroid_field_changes(system, *zone);
        rocks.apply(&events, &world, &mut objects, &mut gone);
        if gone.len() == count {
            break;
        }
    }
    assert_eq!(gone.len(), count, "every rock's record ends");
    assert_eq!(rocks.keys().count(), 0);
}

/// PT97: a shot at a dynamic asteroid shows the munition's splash where it
/// hit, in the rock's own effect list, and draws `rand()` once for its
/// pick (`FClientGameobj::Slot1a4`; no shipped one has surface effects).
#[test]
fn a_shot_dynamic_rock_takes_the_splash() {
    use game_app::effect_spawn::SpawnOptions;
    use game_app::hit_effects::{HitCx, HitEffects, MunitionHit};
    use game_app::space_effects::SpaceEffects;
    let Some((mut world, system)) = world() else {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    };
    let (db, cli) = effect_data(&world);
    let archetypes = &world.data().archetypes;
    assert!(
        archetypes
            .dynamic_asteroids
            .values()
            .all(|a| a.surface_hit_effects.is_empty())
    );
    let rock = world
        .spawn_dynamic_asteroid(system, create_id(b"DAsteroid_badlands_small1"))
        .expect("the rock");
    let at = Vector::new(1000.0, 200.0, -3000.0);
    world.beam_object(rock, at, neuron_core::math::Matrix::IDENTITY);
    let point = Vector::new(1002.0, 200.0, -3000.0);
    let hit = MunitionHit {
        shot: rock,
        target: rock,
        target_sub: 1,
        munition: create_id(b"veilborn_torpedo01_rtc_ammo"),
        owner: 1,
        beam: true,
        point,
        normal: Vector::new(1.0, 0.0, 0.0),
        velocity: Vector::new(-600.0, 0.0, 0.0),
    };
    let mut effects = SpaceEffects::default();
    let mut fx = game_app::fx_host::no_fx();
    let mut rng = neuron_core::rng::CrtRand::default();
    let mut expected = rng.clone();
    let mut lists = std::collections::BTreeMap::new();
    HitEffects::default().slot_1a4(
        &hit,
        &mut HitCx {
            world: &world,
            objects: &ClientObjects::default(),
            effects: &mut effects,
            db: &db,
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
            rock_effects: &mut lists,
        },
    );
    let (list, _) = lists.get(&rock).expect("the rock's list");
    let [node] = list.nodes.as_slice() else {
        panic!("one splash: {list:?}");
    };
    let splash = node
        .particle
        .and_then(|id| effects.particles.get(id))
        .expect("its particle");
    // On the rock, which it follows (PT102).
    let objects = ClientObjects::default();
    let at_now = |world: &World| {
        let host = game_app::space_effects::ObjectEffects {
            objects: &objects,
            view: world,
            lod: None,
            fields: None,
        };
        splash.base.world_transform(&host).translation
    };
    assert_ne!(splash.base.instance, -1);
    assert_eq!(at_now(&world), point);
    let moved = Vector::new(1010.0, 200.0, -3000.0);
    world.beam_object(rock, moved, neuron_core::math::Matrix::IDENTITY);
    assert_eq!(at_now(&world), Vector::new(1012.0, 200.0, -3000.0));
    let _ = expected.rand();
    assert_eq!(rng.rand(), expected.rand(), "one draw");
}

/// PT97: a mine of a field that goes off (`SendServerExplodeAsteroidMine`)
/// explodes on the client at its place plus the offset, once while its
/// explosion runs, and stays.
#[test]
fn a_fields_mine_goes_off_and_stays() {
    use game_app::destruction::{Destruction, DestructionCx};
    use game_app::effect_spawn::SpawnOptions;
    use game_app::environment::field_rocks::FieldRocks;
    use game_app::space_effects::SpaceEffects;
    let Some((mut world, _)) = world() else {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    };
    let (db, _) = effect_data(&world);
    // The Newgate minefield.
    let system = create_id(b"ve02");
    world.load_system(system);
    world.load_asteroid_fields(system);
    let mines =
        |f: &game_sim::object::field::FieldRuntime| f.field.arch_list.iter().any(|a| a.mine);
    let zone = world
        .asteroid_fields(system)
        .iter()
        .find(|f| mines(f))
        .and_then(|f| f.field.zone)
        .expect("a field with mines");
    let (centre, size) = {
        let z = &world.data().universe.zones[&zone];
        (z.pos, z.size.x)
    };
    // A ship along the field's x axis until a cube of mines fills by it.
    let observer = ship(&mut world, system, centre);
    let mut events = Vec::new();
    for i in 0..20u8 {
        if let Some(o) = world.get_mut(observer) {
            let x = f64::from(centre.x) + f64::from(size) * f64::from(i) / 20.0;
            o.engine.position = Vector::new(x as f32, centre.y, centre.z);
        }
        world.step(system, 1.0 / 30.0);
        events = world.asteroid_field_changes(system, zone);
        events.retain(|e| e.cube_active);
        if events.iter().any(|e| e.mine) {
            break;
        }
    }
    let mut objects = ClientObjects::default();
    let mut rocks = FieldRocks::default();
    let mut gone = Vec::new();
    rocks.apply(&events, &world, &mut objects, &mut gone);
    let mine = events
        .iter()
        .find(|e| e.mine)
        .expect("a mine about the ship");
    let (key, _) = objects.find(mine.object_id, 8).expect("the mine's record");
    let at = objects
        .get(key)
        .and_then(|o| world.get(o.handle?))
        .expect("the mine")
        .engine
        .position;

    let mut effects = SpaceEffects::default();
    let mut fx = game_app::fx_host::no_fx();
    let mut rng = neuron_core::rng::CrtRand::default();
    let mut destruction = Destruction::default();
    macro_rules! cx {
        () => {
            DestructionCx {
                world: &mut world,
                objects: &mut objects,
                effects: &mut effects,
                db: &db,
                fx: &mut fx,
                options: SpawnOptions {
                    effects: true,
                    particles: true,
                },
                player: Some(observer),
                rng: &mut rng,
            }
        };
    }
    let offset = Vector::new(0.0, 5.0, 0.0);
    destruction.explode_mine(key, offset, &mut cx!());
    let [running] = destruction.explosions.as_slice() else {
        panic!("one explosion: {:?}", destruction.explosions);
    };
    assert_eq!(running.action.position, Vector::new(at.x, at.y + 5.0, at.z));
    assert!(effects.live() > 0, "it shows");
    // While it runs a second one is dropped.
    destruction.explode_mine(key, offset, &mut cx!());
    assert_eq!(destruction.explosions.len(), 1);
    destruction.update(1.0 / 30.0, &mut cx!());
    assert!(destruction.explosions.is_empty(), "a lifetime of 0");
    assert!(objects.get(key).is_some(), "the mine stays");
    // Its record's end drops a running one.
    destruction.explode_mine(key, offset, &mut cx!());
    assert_eq!(destruction.explosions.len(), 1);
    destruction.vanish(key, &mut objects);
    assert!(objects.is_done(key), "marked, and there until the reap");
    destruction.reap(&mut cx!());
    assert!(destruction.explosions.is_empty() && objects.get(key).is_none());
}
