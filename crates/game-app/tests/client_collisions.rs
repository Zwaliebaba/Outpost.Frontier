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
//!
//! Without the data it prints a notice.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use game_app::hit_effects::MunitionHit;
use game_app::objects::ClientObjects;
use game_app::space_frame::{LocalPlayer, simulate};
use game_sim::data::config::{DataConfig, GameData};
use game_sim::object::world::{Assets, ProjectileSpawn, ShipSpawn, WorldConfig};
use game_sim::object::{KindData, ObjHandle, World};
use game_sim::protocol::{ClientMessage, ToServer};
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
    let root = outdir();
    let config = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini")?;
    let mut data = GameData::new();
    data.load(&Host::new(root.join("data")), &config, None);
    let wc = WorldConfig {
        single_player: true,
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
    let mut hits = game_app::space_frame::FrameHits::default();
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
            effects.target,
            effects.munition,
            effects.owner,
            effects.beam
        ),
        (target, munition, shooter_id, true)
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
    assert!(
        run(&mut world, system, 5).is_empty(),
        "a dead bullet reports nothing"
    );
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
    let mut hits = game_app::space_frame::FrameHits::default();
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
    use game_app::objects::{ClientObject, ClientObjectKind, ClientObjects};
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

/// A munition's hit on a field's rock, which has no client record (the
/// reference's `MedAsteroid` gameobjs are not ported, D1423): the hit
/// makes `FClientGameobj::Slot1a4`'s picks (the rock's surface record and
/// the munition's splash) and shows nothing.
#[test]
fn a_hit_on_a_fields_rock_makes_its_picks() {
    use game_app::cli_arch::CliArchDb;
    use game_app::effect_arch::EffectArchDb;
    use game_app::effect_spawn::SpawnOptions;
    use game_app::hit_effects::{HitCx, HitEffects};
    use game_app::space_effects::SpaceEffects;
    use game_sim::object::ObjectKind;
    let Some((mut world, _)) = world() else {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    };
    let root = outdir();
    let config = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini").expect("config");
    let source = Host::new(root.join("data"));
    let mut strings = world.data().strings.clone();
    let db = EffectArchDb::from_config(&source, &config, &|_| true, &mut strings);
    let cli = CliArchDb::from_config(&source, &config);
    // `ram_asteroid`'s start, in Keswick's ice field (ve03).
    let system = create_id(b"ve03");
    world.load_system(system);
    world.load_asteroid_fields(system);
    let pos = Vector::new(53637.0, 0.0, -25391.0);
    let _ = ship(&mut world, system, pos);
    world.step(system, 1.0 / 30.0);
    let rock = world
        .objects_in(system)
        .into_iter()
        .find(|&h| {
            world
                .get(h)
                .is_some_and(|o| o.kind == ObjectKind::Asteroid && !o.dead)
        })
        .expect("a rock of the field");
    let munition = create_id(b"veilborn_torpedo01_rtc_ammo");
    let splashes = cli
        .projectile(munition)
        .and_then(|c| c.hit_effects.clone())
        .unwrap_or_default();
    assert!(
        splashes.iter().any(|&id| db.find(id).is_some()),
        "the munition has a live splash"
    );
    let hit = MunitionHit {
        target: rock,
        target_sub: 1,
        munition,
        owner: 0,
        beam: false,
        point: pos,
        normal: Vector::new(0.0, 1.0, 0.0),
        velocity: Vector::new(0.0, 0.0, -600.0),
    };
    let objects = ClientObjects::default();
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
    };
    HitEffects::default().slot_1a4(&hit, &mut cx);
    assert_eq!(effects.live(), 0, "nothing shows");
    let first = neuron_core::rng::CrtRand::default().rand();
    assert_ne!(rng.rand(), first, "the splash pick drew");
}
