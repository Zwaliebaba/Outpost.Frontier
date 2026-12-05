//! The client's explosions on the original data (`outdir/`, decision O15;
//! work package P5.6).
//!
//! - `a_fighter_explodes_and_finishes`: `explosion_cv_fighter` on a
//!   fighter starts its effect (delay 0) in the first update, draws its
//!   lifetime between 0 and 0.15, and once the lifetime runs out finishes
//!   the fighter with a shatter (`process = shatter`).
//! - `a_blast_pushes_the_players_ship_in_reach`: no shipped explosion has
//!   an impulse, so one is made: a blast of radius 100 and impulse 50000
//!   pushes the player's ship 50 m away, away from the blast, and leaves
//!   one 500 m away alone; the exploding ship itself is not pushed.
//!
//! Without the data each prints a notice.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use game_app::debris::DebrisCx;
use game_app::debris_arch::{DeathMethod, DebrisArchDb};
use game_app::effect_arch::EffectArchDb;
use game_app::effect_spawn::SpawnOptions;
use game_app::explosion::{ExplodeAction, ExplodeCx};
use game_app::objects::ClientObjects;
use game_app::space_effects::SpaceEffects;
use game_sim::data::archetype::misc::Explosion;
use game_sim::data::config::{DataConfig, GameData};
use game_sim::object::world::{Assets, ShipSpawn, WorldConfig};
use game_sim::object::{ObjHandle, World};
use neuron_core::id::create_id;
use neuron_core::math::{Matrix, Vector};
use neuron_core::rng::CrtRand;
use neuron_core::vfs::Host;

fn outdir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../outdir")
}

fn fixture() -> Option<(World, EffectArchDb, DebrisArchDb)> {
    let root = outdir();
    let config = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini")?;
    let data_root = Host::new(root.join("data"));
    let mut data = GameData::new();
    data.load(&data_root, &config, None);
    let db = EffectArchDb::from_config(&data_root, &config, &|_| true, &mut data.strings);
    let debris = DebrisArchDb::from_config(&data_root, &config);
    let config = WorldConfig {
        single_player: true,
        ..WorldConfig::default()
    };
    let mut world = World::new(Arc::new(data), config).with_assets(Assets::new(root.join("data")));
    world.load_system(create_id(b"he01"));
    Some((world, db, debris))
}

fn fighter(world: &mut World, at: Vector) -> ObjHandle {
    let spawn = ShipSpawn::new(
        create_id(b"he_fighter"),
        create_id(b"li_p_he_fighter_loadout01"),
        at,
        Matrix::IDENTITY,
    );
    world
        .spawn_ship(create_id(b"he01"), &spawn)
        .expect("a fighter")
}

#[test]
fn a_fighter_explodes_and_finishes() {
    let Some((mut world, db, debris_db)) = fixture() else {
        println!("notice: outdir/ has no data; nothing exploded");
        return;
    };
    let arch = world
        .data()
        .archetypes
        .explosions
        .get(&create_id(b"explosion_cv_fighter"))
        .cloned()
        .expect("explosion_cv_fighter");
    let ship = fighter(&mut world, Vector::new(15000.0, 3000.0, -25000.0));
    let mut objects = ClientObjects::default();
    let mut effects = SpaceEffects::default();
    let mut fx = game_app::fx_host::no_fx();
    let mut rng = CrtRand::default();
    let mut cx = ExplodeCx {
        world: &mut world,
        objects: &mut objects,
        effects: &mut effects,
        db: &db,
        fx: &mut fx,
        options: SpawnOptions {
            effects: true,
            particles: true,
        },
        player: None,
        rng: &mut rng,
        debris: Some(&debris_db),
    };
    let (mut action, flash, first) = ExplodeAction::create(
        &arch,
        ship,
        Vector::new(15000.0, 3000.0, -25000.0),
        &mut cx,
        false,
    );
    assert_eq!(flash, None, "no player ship");
    assert!(
        (0.0..=0.15).contains(&action.lifetime),
        "{}",
        action.lifetime
    );
    assert_eq!(
        cx.effects.particles.iter().count(),
        1,
        "the delay-0 effect started"
    );
    let mut last = first;
    let mut ticks = 0;
    while last.running {
        last = action.update(1.0 / 30.0, &mut cx, false);
        ticks += 1;
        assert!(ticks < 10, "the lifetime runs out");
    }
    assert!(last.finish_owner && last.shatter, "{last:?}");
    assert!(!last.innards_debris);
    // The shatter's pieces became debris in the world, flung apart.
    let debris = last.debris.clone();
    assert!(!debris.is_empty(), "the fighter broke into debris");
    for d in &debris {
        let o = cx.world.get(d.handle).expect("a piece in the world");
        assert_eq!(o.kind, game_sim::object::ObjectKind::Object);
        assert!(cx.objects.get(d.key).is_some(), "a client object");
        assert!(d.remaining >= 0.0);
    }
    // The impulses act in the next physics step.
    cx.world.step_physics(create_id(b"he01"), 1.0 / 30.0);
    assert!(
        debris
            .iter()
            .any(|d| cx.world.velocity(d.handle) != Vector::ZERO),
        "flung"
    );
    assert_eq!(
        cx.effects.particles.iter().count(),
        1,
        "no effect starts twice"
    );
    // A done owner stops it.
    assert_eq!(action.update(1.0, &mut cx, true), Default::default());
    // `debris_type`'s weight is read as an integer (`get_value_int`, as the
    // reference does), so "0.33" weighs 0 and every piece takes the default
    // record: vanishing, a countdown up to FLT_MAX, which the LOD pick
    // (slot 0x17c, not ported) cuts short once the piece is far.
    for mut d in debris {
        assert_eq!(d.death_method, DeathMethod::Vanishing);
        assert_eq!(d.lifetime_max, f32::MAX);
        assert!(!d.update(1.0 / 30.0, cx.world).finished, "still counting");
        d.lod_near = false;
        assert!(d.update(1.0 / 30.0, cx.world).finished, "far: it goes");
    }
    let _ = DebrisCx::<'_> {
        world: cx.world,
        objects: cx.objects,
        effects: cx.effects,
        db: cx.db,
        fx: cx.fx,
        options: cx.options,
        rng: cx.rng,
    };
}

#[test]
fn a_blast_pushes_the_players_ship_in_reach() {
    let Some((mut world, db, _)) = fixture() else {
        println!("notice: outdir/ has no data; nothing exploded");
        return;
    };
    let blast = Vector::new(0.0, 0.0, 0.0);
    let exploding = fighter(&mut world, blast);
    let near = fighter(&mut world, Vector::new(50.0, 0.0, 0.0));
    let far = fighter(&mut world, Vector::new(500.0, 0.0, 0.0));
    let mut arch = Explosion::new(create_id(b"test_blast"));
    arch.radius = 100.0;
    arch.impulse = 50000.0;
    let mut objects = ClientObjects::default();
    let mut effects = SpaceEffects::default();
    let mut fx = game_app::fx_host::no_fx();
    let mut rng = CrtRand::default();
    for (player, pushed) in [(near, true), (far, false), (exploding, false)] {
        let before = world.velocity(player);
        let mut cx = ExplodeCx {
            world: &mut world,
            objects: &mut objects,
            effects: &mut effects,
            db: &db,
            fx: &mut fx,
            options: SpawnOptions {
                effects: true,
                particles: true,
            },
            player: Some(player),
            rng: &mut rng,
            debris: None,
        };
        let _ = ExplodeAction::create(&arch, exploding, blast, &mut cx, false);
        world.step_physics(create_id(b"he01"), 1.0 / 30.0);
        let after = world.velocity(player);
        if pushed {
            assert!(
                after.x > before.x + 1.0,
                "pushed away: {before:?} to {after:?}"
            );
        } else {
            assert!(
                (after.x - before.x).abs() < 1e-3,
                "not pushed: {before:?} to {after:?}"
            );
        }
    }
}

#[test]
fn a_debris_piece_with_a_record_explodes_at_its_end() {
    let Some((mut world, db, debris_db)) = fixture() else {
        println!("notice: outdir/ has no data; nothing exploded");
        return;
    };
    let arch = *debris_db
        .find(create_id(b"debris_small_ship"))
        .expect("debris_small_ship");
    let mut objects = ClientObjects::default();
    let mut effects = SpaceEffects::default();
    let mut fx = game_app::fx_host::no_fx();
    let mut rng = CrtRand::default();
    let mut cx = DebrisCx {
        world: &mut world,
        objects: &mut objects,
        effects: &mut effects,
        db: &db,
        fx: &mut fx,
        options: SpawnOptions {
            effects: true,
            particles: true,
        },
        rng: &mut rng,
    };
    let at = Vector::new(15000.0, 3000.0, -25000.0);
    let mut d = game_app::debris::DebrisObject::from_simple(
        create_id(b"he01"),
        create_id(b"simple_depot_debris04"),
        &arch,
        at,
        &mut cx,
    )
    .expect("a piece");
    assert_eq!(d.death_method, DeathMethod::Exploding);
    assert!((0.1..=5.0).contains(&d.remaining), "{}", d.remaining);
    assert!(cx.world.body(d.handle).is_some());
    assert_eq!(cx.effects.particles.iter().count(), 1, "its trail");
    let mut outcome = None;
    for _ in 0..200 {
        let o = d.update(1.0 / 30.0, cx.world);
        if o.explode.is_some() || o.finished {
            outcome = Some(o);
            break;
        }
    }
    let o = outcome.expect("it ends within its lifetime");
    if d.explosion != 0 {
        assert_eq!(o.explode.map(|(a, _)| a), Some(d.explosion));
    } else {
        assert!(o.finished, "no explosion loaded: the default death");
    }
}

/// D1412/D1438: a default-record piece (vanishing, a countdown up to
/// `FLT_MAX`) lives on while its LOD pick keeps the +0xbc flag, and ends
/// at its next update once the pick cleared it (minimum lifetime 0).
#[test]
fn a_vanishing_piece_ends_once_its_lod_pick_clears_the_flag() {
    let Some((mut world, db, _)) = fixture() else {
        println!("notice: outdir/ has no data; no debris");
        return;
    };
    let arch = game_app::debris_arch::DebrisArch::default();
    let mut objects = ClientObjects::default();
    let mut effects = SpaceEffects::default();
    let mut fx = game_app::fx_host::no_fx();
    let mut rng = CrtRand::default();
    let mut cx = DebrisCx {
        world: &mut world,
        objects: &mut objects,
        effects: &mut effects,
        db: &db,
        fx: &mut fx,
        options: SpawnOptions {
            effects: true,
            particles: true,
        },
        rng: &mut rng,
    };
    let at = Vector::new(15000.0, 3000.0, -25000.0);
    let mut d = game_app::debris::DebrisObject::from_simple(
        create_id(b"he01"),
        create_id(b"simple_depot_debris04"),
        &arch,
        at,
        &mut cx,
    )
    .expect("a piece");
    assert_eq!(d.death_method, DeathMethod::Vanishing);
    assert!(d.lod_near);
    for _ in 0..90 {
        assert!(!d.update(1.0 / 30.0, cx.world).finished, "kept while near");
    }
    d.lod_near = false;
    assert!(d.update(1.0 / 30.0, cx.world).finished, "ends once far");
}
