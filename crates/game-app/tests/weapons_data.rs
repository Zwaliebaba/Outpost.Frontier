//! The client's weapons on a ship of the original data (`outdir/`, decision
//! O15; work package P5.6).
//!
//! - `the_client_companions_read`: the equipment files' client keys
//!   (`[Data] equipment`): the starting gun's flash and its bolt's
//!   `const_effect`.
//! - `a_shot_makes_bolts_that_fly_and_end`: the player's he_fighter fires
//!   every active launcher at a point ahead (`CliShipFireWeapons` without a
//!   list). Each of its three guns makes a bolt in the world, registered as
//!   a client object, with its beam started along its barrel and its
//!   `const_effect`. The server hears of every launcher that fired, and
//!   the guns' muzzle flashes start. The space frame flies the bolts; once
//!   their lifetime ends the world drops them and the sweep lets go of
//!   their client objects and effects.
//!
//! Without the data each prints a notice.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use game_app::cli_arch::CliArchDb;
use game_app::effect_arch::EffectArchDb;
use game_app::effect_spawn::SpawnOptions;
use game_app::objects::{ClientObject, ClientObjectKind, ClientObjects};
use game_app::space_effects::SpaceEffects;
use game_app::space_frame;
use game_app::weapons_fx::{FireCx, WeaponsFx};
use game_sim::data::config::{DataConfig, GameData};
use game_sim::equip::EquipKind;
use game_sim::object::world::{Assets, ShipSpawn, WorldConfig};
use game_sim::object::{ObjHandle, World};
use neuron_client::render::effects::host::NoParticles;
use neuron_core::id::create_id;
use neuron_core::math::{Matrix, Vector};
use neuron_core::vfs::Host;

fn outdir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../outdir")
}

struct Fixture {
    world: World,
    ship: ObjHandle,
    db: EffectArchDb,
    cli: CliArchDb,
}

fn fixture() -> Option<Fixture> {
    let root = outdir();
    let config = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini")?;
    let data_root = Host::new(root.join("data"));
    let mut data = GameData::new();
    data.load(&data_root, &config, None);
    let db = EffectArchDb::from_config(&data_root, &config, &|_| true, &mut data.strings);
    let cli = CliArchDb::from_config(&data_root, &config);
    let config = WorldConfig {
        single_player: true,
        ..WorldConfig::default()
    };
    let mut world = World::new(Arc::new(data), config).with_assets(Assets::new(root.join("data")));
    let he01 = create_id(b"he01");
    world.load_system(he01);
    let mut spawn = ShipSpawn::new(
        create_id(b"he_fighter"),
        create_id(b"li_p_he_fighter_loadout01"),
        Vector::new(15000.0, 3000.0, -25000.0),
        Matrix::IDENTITY,
    );
    spawn.owner_player = 1;
    let ship = world.spawn_ship(he01, &spawn).ok()?;
    Some(Fixture {
        world,
        ship,
        db,
        cli,
    })
}

#[test]
fn the_client_companions_read() {
    let Some(f) = fixture() else {
        println!("notice: outdir/ has no data; nothing was read");
        return;
    };
    let gun = f.cli.launcher(create_id(b"li_gun01_mark01")).expect("gun");
    assert_eq!(gun.flash_particle, create_id(b"li_laser_01_flash"));
    assert_eq!(gun.flash_radius, 15.0);
    assert_eq!(gun.light_anim, b"l_gun01_flash");
    let ammo = f
        .cli
        .projectile(create_id(b"li_gun01_mark01_ammo"))
        .expect("munition");
    assert_eq!(ammo.const_effect, create_id(b"li_laser_01_proj"));
    assert_eq!(ammo.const_effect_delay, 0.0);
    assert!(f.db.find(ammo.const_effect).is_some(), "the effect exists");
}

#[test]
fn a_shot_makes_bolts_that_fly_and_end() {
    let Some(Fixture {
        mut world,
        ship,
        db,
        cli,
    }) = fixture()
    else {
        println!("notice: outdir/ has no data; nothing was fired");
        return;
    };
    let he01 = create_id(b"he01");
    let mut objects = ClientObjects::default();
    let ship_id = world.get(ship).expect("ship").simple.id;
    objects.register(
        ClientObject {
            id: ship_id,
            kind: ClientObjectKind::Ship,
            archetype: create_id(b"he_fighter"),
            handle: Some(ship),
            remote_physics: false,
        },
        &world,
    );
    let mut effects = SpaceEffects {
        beam_texture: Some(0),
        ..SpaceEffects::default()
    };
    let mut fx = NoParticles;
    let options = SpawnOptions {
        effects: true,
        particles: true,
    };
    let guns: Vec<_> = world
        .get(ship)
        .and_then(|o| o.equipped.as_deref())
        .map(|eq| {
            eq.equipment
                .iter()
                .filter(|e| matches!(e.kind, EquipKind::Gun(_)))
                .map(|e| (e.id, e.active))
                .collect()
        })
        .unwrap_or_default();
    assert_eq!(guns.len(), 4, "three guns and a missile launcher");

    let mut weapons = WeaponsFx {
        records: Some(Vec::new()),
        ..WeaponsFx::default()
    };
    // A second of flight first: the launchers' refire clocks start at 0.
    let objects_now = objects.clone();
    for _ in 0..30 {
        space_frame::simulate(&mut world, &objects_now, he01, 1, 1.0 / 30.0);
    }
    let at = world.get(ship).expect("ship").engine.position;
    let aim = Vector::new(at.x, at.y, at.z - 1000.0);
    let messages = {
        let mut cx = FireCx {
            world: &mut world,
            objects: &mut objects,
            effects: &mut effects,
            db: &db,
            cli: &cli,
            fx: &mut fx,
            options,
            player: Some(ship),
            player_id: 1,
            single_player: true,
        };
        weapons.fire_weapons(&mut cx, ship, &[], Some(aim), 1)
    };
    let records = weapons.records.clone().expect("kept");
    assert_eq!(records.len(), 3, "a bolt per unguided gun: {records:?}");
    assert_eq!(weapons.bolts.len(), 3);
    for rec in &records {
        assert_eq!(rec.owner, ship_id);
        assert!(rec.look, "the player's own launcher looks along its barrel");
        assert!(rec.velocity.z < -700.0, "toward the aim: {rec:?}");
        assert!(rec.denom > 0.0, "the beam started: {rec:?}");
    }
    assert_eq!(objects.bucket(ClientObjectKind::Beam).count(), 3);
    for bolt in &weapons.bolts {
        let bullet = world.get(bolt.handle).expect("the world has the bullet");
        let instance = bullet.engine.instance.expect("its BEAM_ARCH instance");
        let beam = bolt
            .beam
            .beam_alloc
            .and_then(|b| effects.beams.get(b))
            .expect("its beam");
        assert_eq!(
            beam.base.instance,
            i32::try_from(instance.index()).expect("index"),
            "the beam is attached to the bolt's instance"
        );
        assert!(bolt.beam.companion.beam.is_some());
    }
    assert_eq!(messages.len(), 1, "one request: {messages:?}");
    assert_eq!(messages[0].object_id, ship_id);
    assert!(messages[0].hardpoints.len() >= 3);
    let flashes = weapons
        .launchers
        .values()
        .filter(|l| l.muzzle.is_some())
        .count();
    assert!(flashes >= 3, "the guns' muzzle flashes: {flashes}");

    // The space frame flies them; li_gun01_mark02_ammo lives 0.8 s or so.
    let start: Vec<Vector> = weapons
        .bolts
        .iter()
        .map(|b| world.get(b.handle).expect("bullet").engine.position)
        .collect();
    let dt = 1.0 / 30.0;
    space_frame::simulate(&mut world, &objects, he01, 1, dt);
    weapons.sweep(
        &world,
        &mut objects,
        &mut effects,
        &db,
        &cli,
        options,
        &mut fx,
        dt,
    );
    for (bolt, from) in weapons.bolts.iter().zip(&start) {
        let at = world.get(bolt.handle).expect("bullet").engine.position;
        assert!(at.z < from.z - 20.0, "the bolt flew: {from:?} to {at:?}");
    }
    for _ in 0..60 {
        space_frame::simulate(&mut world, &objects, he01, 1, dt);
        weapons.sweep(
            &world,
            &mut objects,
            &mut effects,
            &db,
            &cli,
            options,
            &mut fx,
            dt,
        );
    }
    assert!(weapons.bolts.is_empty(), "the bolts ended");
    assert_eq!(objects.bucket(ClientObjectKind::Beam).count(), 0);
}
