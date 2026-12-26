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
//! - `a_refused_shot_is_heard_and_a_shot_at_a_hostile_calls_for_battle_music`.
//! - `a_disabled_launcher_sparks_until_it_works_again`.
//! - `the_players_dropper_*` (PT181).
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
use game_sim::object::{Command, ObjHandle, World};
use neuron_core::id::create_id;
use neuron_core::math::{Matrix, Vector};
use neuron_core::vfs::Host;

/// The player's connection.
const PLAYER: space_frame::LocalPlayer = space_frame::LocalPlayer {
    connection: 1,
    ship: 0,
    collisions_suppressed: false,
};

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

/// `CliShipFireWeapons` tells the server of the launchers that fired at the
/// target after its loop, so a dropper's own message (`FireBarrelAim`), sent
/// inside the loop, comes before it.
#[test]
fn a_dropper_tells_the_server_before_the_guns_fired_with_it() {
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
    let id_of = |world: &World, wanted: &dyn Fn(&EquipKind) -> bool| {
        let eq = world.get(ship).and_then(|o| o.equipped.as_deref());
        let mut all = eq.expect("its equipment").equipment.iter();
        all.find(|e| wanted(&e.kind)).expect("a launcher").id
    };
    let gun = id_of(&world, &|k| matches!(k, EquipKind::Gun(_)));
    let dropper = id_of(&world, &|k| matches!(k, EquipKind::CmDropper(_)));
    let mut objects = ClientObjects::default();
    objects.register(
        ClientObject {
            id: world.get(ship).expect("ship").simple.id,
            kind: ClientObjectKind::Ship,
            archetype: create_id(b"he_fighter"),
            handle: Some(ship),
            remote_physics: false,
        },
        &world,
    );
    // The launchers' refire clocks start at 0.
    let he01 = create_id(b"he01");
    for _ in 0..30 {
        let request = &mut Default::default();
        space_frame::simulate(&mut world, &objects, he01, PLAYER, 1.0 / 30.0, request);
    }
    let at = world.get(ship).expect("ship").engine.position;
    let mut cx = FireCx {
        world: &mut world,
        objects: &mut objects,
        effects: &mut SpaceEffects::default(),
        db: &db,
        cli: &cli,
        fx: &mut game_app::fx_host::no_fx(),
        options: SpawnOptions {
            effects: true,
            particles: true,
        },
        player: Some(ship),
        player_id: 1,
        first_person: false,
        single_player: true,
        player_state: None,
    };
    let aim = Vector::new(at.x, at.y, at.z - 1000.0);
    let messages = WeaponsFx::default().fire_weapons(&mut cx, ship, &[gun, dropper], Some(aim), 1);
    let told: Vec<_> = messages.iter().map(|m| m.hardpoints.clone()).collect();
    assert_eq!(told, [vec![dropper], vec![gun]]);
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
    let mut fx = game_app::fx_host::no_fx();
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
        space_frame::simulate(
            &mut world,
            &objects_now,
            he01,
            PLAYER,
            1.0 / 30.0,
            &mut Default::default(),
        );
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
            first_person: false,
            single_player: true,
            player_state: None,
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
    space_frame::simulate(
        &mut world,
        &objects,
        he01,
        PLAYER,
        dt,
        &mut Default::default(),
    );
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
    // PT47: a bullet a hit ends in the frame's collision pass
    // (`end_bullet`, the reference's `Slot1b0`) gives up its effects in
    // that frame's sweep, not when the world reaps it a frame later.
    let ended = weapons.bolts[0].handle;
    assert!(world.end_bullet(ended));
    let spent = weapons.sweep(
        &world,
        &mut objects,
        &mut effects,
        &db,
        &cli,
        options,
        &mut fx,
        dt,
    );
    assert!(
        weapons.bolts.iter().all(|b| b.handle != ended),
        "the ended bolt is swept at once"
    );
    // PT104: the world still has it, for the caller to let go.
    assert_eq!(spent, [ended]);
    assert_eq!(weapons.bolts.len(), 2);
    for _ in 0..60 {
        space_frame::simulate(
            &mut world,
            &objects,
            he01,
            PLAYER,
            dt,
            &mut Default::default(),
        );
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

    // PT126: a jump clears the old system's client objects while bolts fly
    // (`ClientObjDb_ClearExcept`). The next sweep ends them with their
    // effects; one kept until the world ends it would stop its effects on
    // an object the client no longer has, which ends the process (D1404).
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
        first_person: false,
        single_player: true,
        player_state: None,
    };
    let _ = weapons.fire_weapons(&mut cx, ship, &[], Some(aim), 1);
    let flying: Vec<_> = weapons.bolts.iter().map(|b| b.handle).collect();
    let beams: Vec<_> = weapons.bolts.iter().map(|b| b.beam.beam_alloc).collect();
    assert_eq!((flying.len(), beams.iter().flatten().count()), (3, 3));
    let (own, _) = objects.find(ship_id, 1).expect("the ship");
    objects.clear_except(&[own]);
    let spent = weapons.sweep(
        &world,
        &mut objects,
        &mut effects,
        &db,
        &cli,
        options,
        &mut fx,
        dt,
    );
    assert!(weapons.bolts.is_empty(), "the bolts go with their objects");
    assert_eq!(spent, flying, "the world's bullets are let go");
    // Stopped beams fade out where they were, on no instance.
    let free = |b| effects.beams.get(b).is_none_or(|b| b.base.instance == -1);
    assert!(beams.into_iter().flatten().all(free), "the beams let go");
}

/// The launchers that fire together play one fire sound per one-shot
/// sound (`PlayFireSound`): a voice placed at their barrels' average,
/// attenuated by the archetype's attenuation times the extra shots, and
/// started; a second volley rewinds the voice that still plays.
#[test]
fn the_launchers_that_fire_together_share_a_fire_sound() {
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
    // Each launcher's one-shot sound, from its munition's companion.
    let launchers: Vec<(u16, u32)> = world
        .get(ship)
        .and_then(|o| o.equipped.as_deref())
        .map(|eq| {
            eq.equipment
                .iter()
                .filter_map(|e| match &e.kind {
                    EquipKind::Gun(g) => g.launcher.projectile.map(|p| (e.id, p.nickname)),
                    _ => None,
                })
                .map(|(id, munition)| {
                    let sound = cli.projectile(munition).map_or(0, |c| c.one_shot_sound);
                    (id, sound)
                })
                .collect()
        })
        .unwrap_or_default();
    let sounds: std::collections::BTreeSet<u32> = launchers
        .iter()
        .map(|&(_, s)| s)
        .filter(|&s| s != 0)
        .collect();
    assert!(
        !sounds.is_empty(),
        "the guns name one-shot sounds: {launchers:?}"
    );
    let mut fx = game_app::fx_host::Hosts {
        particles: neuron_client::render::effects::host::NoParticles,
        sounds: game_app::fx_host::RecordingSounds {
            known: sounds.iter().copied().collect(),
            attenuation: sounds.iter().map(|&s| (s, 3)).collect(),
            ..Default::default()
        },
    };
    let mut effects = SpaceEffects {
        beam_texture: Some(0),
        ..SpaceEffects::default()
    };
    let options = SpawnOptions {
        effects: true,
        particles: true,
    };
    let objects_now = objects.clone();
    for _ in 0..30 {
        space_frame::simulate(
            &mut world,
            &objects_now,
            he01,
            PLAYER,
            1.0 / 30.0,
            &mut Default::default(),
        );
    }
    let mut weapons = WeaponsFx::default();
    type Fx = game_app::fx_host::Hosts<
        neuron_client::render::effects::host::NoParticles,
        game_app::fx_host::RecordingSounds,
    >;
    let mut volley = |world: &mut World, weapons: &mut WeaponsFx, fx: &mut Fx| {
        let at = world.get(ship).expect("ship").engine.position;
        let aim = Vector::new(at.x, at.y, at.z - 1000.0);
        let mut cx = FireCx {
            world,
            objects: &mut objects,
            effects: &mut effects,
            db: &db,
            cli: &cli,
            fx,
            options,
            player: Some(ship),
            player_id: 1,
            first_person: false,
            single_player: true,
            player_state: None,
        };
        weapons.fire_weapons(&mut cx, ship, &[], Some(aim), 1)
    };
    let messages = volley(&mut world, &mut weapons, &mut fx);
    let fired = messages.first().map_or(0, |m| m.hardpoints.len());
    assert!(fired >= 3, "{messages:?}");
    let calls = fx.sounds.calls.clone();
    let mut played = 0;
    for &sound in &sounds {
        // The barrels of the guns that fired with this sound.
        let shots: i32 = launchers
            .iter()
            .filter(|&&(id, s)| s == sound && messages[0].hardpoints.contains(&id))
            .map(|&(id, _)| {
                i32::try_from(
                    world
                        .launcher_projectiles_per_fire(ship, id)
                        .expect("a launcher"),
                )
                .expect("few")
            })
            .sum();
        if shots == 0 {
            continue;
        }
        played += 1;
        let start = calls
            .iter()
            .position(|c| c.starts_with("start ") && c.contains(&format!("{sound:#x}")))
            .unwrap_or_else(|| panic!("the sound {sound:#x} starts: {calls:?}"));
        let voice = calls[start].split(' ').nth(1).expect("the voice");
        let expected = format!("attenuation {voice} {}", -(3 * (shots - 1)));
        assert!(calls.contains(&expected), "{expected} in {calls:?}");
        assert_eq!(
            calls
                .iter()
                .filter(|c| c.starts_with(&format!("world {voice} ")))
                .count(),
            1,
            "one position for the voice: {calls:?}"
        );
    }
    let voices = calls.iter().filter(|c| c.starts_with("start ")).count();
    assert!(played > 0);
    assert_eq!(voices, played, "one voice per sound that fired: {calls:?}");

    // The refire clocks run out; the voices still play and are rewound.
    for _ in 0..30 {
        space_frame::simulate(
            &mut world,
            &objects_now,
            he01,
            PLAYER,
            1.0 / 30.0,
            &mut Default::default(),
        );
    }
    fx.sounds.calls.clear();
    let again = volley(&mut world, &mut weapons, &mut fx);
    assert!(!again.is_empty(), "a second volley");
    let calls = &fx.sounds.calls;
    assert!(
        calls.iter().any(|c| c.starts_with("rewind ")),
        "a playing voice is rewound: {calls:?}"
    );
    assert!(!calls.iter().any(|c| c.starts_with("start ")), "{calls:?}");
}

/// A gun with a `turret_sound` (none ships one, so the fighter's first
/// gun's archetype gets a made-up one) has a turret voice once the launchers follow the
/// equipment: a looping source on the gun's root. Each frame it starts
/// while `IsJointInMotion` answers true and is stopped otherwise, and it
/// ends with the ship.
#[test]
fn a_gun_with_a_turret_sound_has_a_turret_voice() {
    let Some(Fixture {
        mut world,
        ship,
        db: _,
        mut cli,
    }) = fixture()
    else {
        println!("notice: outdir/ has no data; nothing was made");
        return;
    };
    let turret = create_id(b"made_up_turret_snd");
    // The fighter's first gun's archetype.
    let gun_arch = world
        .get(ship)
        .and_then(|o| o.equipped.as_deref())
        .and_then(|eq| {
            eq.equipment
                .iter()
                .find(|e| matches!(e.kind, EquipKind::Gun(_)))
                .map(|e| e.arch_id)
        })
        .expect("a gun");
    cli.launchers
        .get_mut(&gun_arch)
        .expect("the gun's companion")
        .turret_sound = Some(turret);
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
    let guns: Vec<(u16, bool)> = world
        .get(ship)
        .and_then(|o| o.equipped.as_deref())
        .map(|eq| {
            eq.equipment
                .iter()
                .filter_map(|e| match &e.kind {
                    EquipKind::Gun(g) if e.arch_id == gun_arch => {
                        Some((e.id, g.is_joint_in_motion()))
                    }
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default();
    assert!(!guns.is_empty(), "the fighter carries the gun");
    let mut fx = game_app::fx_host::Hosts {
        particles: neuron_client::render::effects::host::NoParticles,
        sounds: game_app::fx_host::RecordingSounds {
            known: vec![turret],
            ..Default::default()
        },
    };
    let mut effects = SpaceEffects::default();
    let mut weapons = WeaponsFx::default();
    weapons.sync_launchers(&world, &objects, &mut effects, &cli, &mut fx);
    let voices: Vec<_> = guns
        .iter()
        .map(|&(id, _)| {
            let state = weapons.launchers.get(&(ship, id)).expect("the gun's state");
            assert_eq!(state.turret_sound, Some(turret));
            state.turret_voice.expect("a turret voice")
        })
        .collect();
    for v in &voices {
        let (refs, attach, _, looping) = fx.sounds.sources[v.0 as usize];
        assert_eq!(refs, 1);
        assert!(looping, "the voice loops");
        assert_ne!(attach, -1, "posed on the gun's root");
    }
    fx.sounds.calls.clear();
    weapons.update_launchers(&world, &mut fx);
    for (&(_, moving), v) in guns.iter().zip(&voices) {
        let started = fx
            .sounds
            .calls
            .contains(&format!("start {} {turret:#x} 0", v.0));
        let stopped = fx.sounds.calls.contains(&format!("stop {}", v.0));
        assert_eq!(
            (started, stopped),
            (moving, !moving),
            "{:?}",
            fx.sounds.calls
        );
    }

    // The ship goes: its launchers' states end, the voices with them.
    world.destroy(ship, 0);
    world.reap();
    fx.sounds.calls.clear();
    weapons.sync_launchers(&world, &objects, &mut effects, &cli, &mut fx);
    assert!(weapons.launchers.is_empty());
    for v in &voices {
        assert_eq!(fx.sounds.sources[v.0 as usize].0, 0, "released");
        assert!(fx.sounds.calls.contains(&format!("stop {}", v.0)));
    }
}

/// D1409: `TryFire` on the player's ship, for a munition that requires
/// ammo, takes the per-fire rounds out of the player's list
/// (`FindPlayerNonMissionEquipbaseline`, `RemovePlayerEquipbaseline`): the
/// he_fighter's missile launcher spends one of its 20 missiles. Another
/// ship's shot leaves the list alone.
#[test]
fn the_players_missile_spends_a_round_of_its_list() {
    use game_app::receiver::PlayerState;
    use game_sim::protocol::records::EquipRecord;
    let Some(mut f) = fixture() else {
        println!("outdir/ has no data; nothing was fired");
        return;
    };
    let ammo = create_id(b"missile01_mark02_ammo");
    let launcher = f
        .world
        .get(f.ship)
        .and_then(|o| o.equipped.as_deref())
        .and_then(|eq| {
            eq.equipment
                .iter()
                .find(|e| e.arch_id == create_id(b"missile01_mark02"))
                .map(|e| e.id)
        })
        .expect("the missile launcher");
    let mut player = PlayerState {
        equipment: vec![EquipRecord {
            count: 20,
            health: 1.0,
            arch_id: ammo,
            id: 77,
            ..EquipRecord::default()
        }],
        ..PlayerState::default()
    };
    let mut objects = ClientObjects::default();
    objects.register(
        ClientObject {
            id: f.world.get(f.ship).expect("ship").simple.id,
            kind: ClientObjectKind::Ship,
            archetype: create_id(b"he_fighter"),
            handle: Some(f.ship),
            remote_physics: false,
        },
        &f.world,
    );
    let mut effects = SpaceEffects::default();
    let mut fx = game_app::fx_host::no_fx();
    let mut weapons = WeaponsFx::default();
    let he01 = create_id(b"he01");
    let pass = |world: &mut World, objects: &ClientObjects, frames: usize| {
        for _ in 0..frames {
            space_frame::simulate(
                world,
                objects,
                he01,
                PLAYER,
                1.0 / 30.0,
                &mut Default::default(),
            );
        }
    };
    // The launchers' refire clocks start at 0; the missile's delay is long.
    pass(&mut f.world, &objects.clone(), 150);
    let at = f.world.get(f.ship).expect("ship").engine.position;
    let aim = Vector::new(at.x, at.y, at.z - 1000.0);
    for (player_ship, expected) in [(None, 20), (Some(f.ship), 19)] {
        let mut cx = FireCx {
            world: &mut f.world,
            objects: &mut objects,
            effects: &mut effects,
            db: &f.db,
            cli: &f.cli,
            fx: &mut fx,
            options: SpawnOptions {
                effects: true,
                particles: true,
            },
            player: player_ship,
            player_id: 1,
            first_person: false,
            single_player: true,
            player_state: Some(&mut player),
        };
        assert!(weapons.try_fire(&mut cx, f.ship, launcher, aim), "it fires");
        assert_eq!(player.equipment[0].count, expected, "{player_ship:?}");
        // The refire delay passes before the next shot.
        pass(&mut f.world, &objects.clone(), 150);
    }
}

/// `FClientGuidedGameobj::Slot1c0`: a guided munition's `const_effect` sits
/// on its `HP_trail_parent` hardpoint, not at the munition's origin. Every
/// munition of the data with a motor names a hardpoint its mesh has, so the
/// C++'s other way (the renderer's centroid and bounds) is never taken; the
/// missile's position is the one the C++'s o1 run recorded for a missile's
/// drive effect.
#[test]
fn a_missiles_trail_sits_on_its_exhaust() {
    use game_app::space_state::const_effect_frame;
    use game_sim::data::archetype::equipment::EquipmentKind;
    use game_sim::object::world::ProjectileSpawn;
    let Some(mut f) = fixture() else {
        println!("notice: outdir/ has no data; nothing was launched");
        return;
    };
    let guided: Vec<u32> = f
        .world
        .data()
        .archetypes
        .equipment
        .iter()
        .filter(|(_, e)| matches!(&e.kind, EquipmentKind::Munition(m) if m.motor != 0))
        .map(|(&id, _)| id)
        .collect();
    assert!(guided.len() > 50, "{} guided munitions", guided.len());
    let mut missile = None;
    for id in guided {
        let companion = f.cli.projectile(id).expect("a companion");
        assert!(!companion.trail_parent.is_empty(), "{id} names a hardpoint");
        let h = f
            .world
            .create_guided(
                create_id(b"he01"),
                &ProjectileSpawn {
                    archetype: id,
                    owner: 0,
                    position: Vector::new(3000.0, 0.0, 3000.0),
                    orientation: Matrix::IDENTITY,
                    velocity: Vector::ZERO,
                    target: None,
                    angular_velocity: Vector::ZERO,
                },
            )
            .expect("it is made");
        let instance = f.world.get(h).expect("it lives").engine.instance;
        let (_, hardpoint) = f
            .world
            .find_hardpoint_ps(instance, &companion.trail_parent)
            .expect("its mesh has the hardpoint");
        assert_eq!(
            const_effect_frame(&f.world, h, &companion.trail_parent),
            hardpoint
        );
        assert_eq!(
            const_effect_frame(&f.world, h, b""),
            neuron_core::math::Transform::IDENTITY,
            "none named"
        );
        if id == create_id(b"missile01_mark01_ammo") {
            missile = Some(hardpoint.translation);
        }
        f.world.destroy(h, 0);
        f.world.reap();
    }
    let at = missile.expect("missile01_mark01_ammo");
    println!("the missile's exhaust: {at:?}");
    assert!(at.x.abs() < 1e-6, "{at:?}");
    assert!((at.y + 0.0062).abs() < 1e-4, "{at:?}");
    assert!((at.z - 0.504).abs() < 1e-3, "{at:?}");
}

/// Makes `from` feel `value` about `to` (`Vibe::AdjustAttitude`); a ship
/// without a vibe gets one first.
fn set_attitude(world: &mut World, from: ObjHandle, to: ObjHandle, value: f32) {
    let mut vibe_of = |h: ObjHandle| {
        let o = world.get(h).expect("the ship");
        let (id, vibe) = (o.simple.id.cast_signed(), o.as_equipped().unwrap().vibe);
        if vibe != -1 {
            return vibe;
        }
        assert_eq!(world.vibes().0.alloc(id), 0);
        world
            .get_mut(h)
            .and_then(|o| o.equipped.as_deref_mut())
            .unwrap()
            .vibe = id;
        id
    };
    let (a, b) = (vibe_of(from), vibe_of(to));
    let (vibes, reputation) = world.vibes();
    assert_eq!(vibes.adjust_attitude(a, b, value, reputation), 0);
}

/// PT118, on the player's ship. In cruise its guns refuse to fire
/// (`FireCruise`): the ship answers with `FIRE_FAILED_SOUND`, once for all
/// of them and not again within `FIRE_FAILED_DELAY` (slot 0x1d0); then the
/// sound that still plays starts over, one that ended starts again. A shot
/// that goes calls for the battle music when the ship's target is hostile
/// to it (`StarSysNoteTargetChange`), and only then.
#[test]
fn a_refused_shot_is_heard_and_a_shot_at_a_hostile_calls_for_battle_music() {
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
    let spawn = ShipSpawn::new(
        create_id(b"he_fighter"),
        create_id(b"li_p_he_fighter_loadout01"),
        Vector::new(15000.0, 3000.0, -26000.0),
        Matrix::IDENTITY,
    );
    let other = world.spawn_ship(he01, &spawn).expect("the other ship");
    let general = &world.data().constants.general;
    let (sound, delay) = (general.fire_failed_sound.0, general.fire_failed_delay);
    let mut fx = game_app::fx_host::Hosts {
        particles: neuron_client::render::effects::host::NoParticles,
        sounds: game_app::fx_host::RecordingSounds {
            known: vec![sound],
            ..Default::default()
        },
    };
    type Fx = game_app::fx_host::Hosts<
        neuron_client::render::effects::host::NoParticles,
        game_app::fx_host::RecordingSounds,
    >;
    let mut objects = ClientObjects::default();
    for h in [ship, other] {
        objects.register(
            ClientObject {
                id: world.get(h).expect("ship").simple.id,
                kind: ClientObjectKind::Ship,
                archetype: create_id(b"he_fighter"),
                handle: Some(h),
                remote_physics: false,
            },
            &world,
        );
    }
    let registered = objects.clone();
    let mut effects = SpaceEffects {
        beam_texture: Some(0),
        ..SpaceEffects::default()
    };
    let options = SpawnOptions {
        effects: true,
        particles: true,
    };
    let simulate = |world: &mut World, frames: u32| {
        for _ in 0..frames {
            space_frame::simulate(
                world,
                &registered,
                he01,
                PLAYER,
                1.0 / 30.0,
                &mut Default::default(),
            );
        }
    };
    let mut state = game_app::receiver::PlayerState::default();
    let mut weapons = WeaponsFx::default();
    let mut shoot = |world: &mut World,
                     weapons: &mut WeaponsFx,
                     state: &mut game_app::receiver::PlayerState,
                     fx: &mut Fx| {
        let at = world.get(ship).expect("ship").engine.position;
        let aim = Vector::new(at.x, at.y, at.z - 1000.0);
        let mut cx = FireCx {
            world,
            objects: &mut objects,
            effects: &mut effects,
            db: &db,
            cli: &cli,
            fx,
            options,
            player: Some(ship),
            player_id: 1,
            first_person: false,
            single_player: true,
            player_state: Some(state),
        };
        let fired = weapons.fire_weapons(&mut cx, ship, &[], Some(aim), 1);
        fired.first().map_or(0, |m| m.hardpoints.len())
    };
    // What the failed sound's source was told.
    let heard = |fx: &mut Fx| -> Vec<String> {
        std::mem::take(&mut fx.sounds.calls)
            .into_iter()
            .filter(|c| c.starts_with("rewind") || c.contains(&format!("{sound:#x}")))
            .collect()
    };
    let cruise = |world: &mut World, engage: bool| {
        let instant = true;
        let _ = world.command(ship, Command::EngageCruise { engage, instant });
    };
    simulate(&mut world, 30);
    cruise(&mut world, true);
    assert_eq!(shoot(&mut world, &mut weapons, &mut state, &mut fx), 0);
    let calls = heard(&mut fx);
    let starts = calls.iter().filter(|c| c.starts_with("start ")).count();
    assert_eq!(starts, 1, "once for every gun: {calls:?}");
    assert!(!state.battle_noted);
    // A refusal starts the guns' refire clocks too, so they reload first.
    let wait = |weapons: &mut WeaponsFx, fx: &mut Fx, world: &World, dt: f32| {
        weapons.sweep(
            world,
            &mut ClientObjects::default(),
            &mut SpaceEffects::default(),
            &db,
            &cli,
            options,
            fx,
            dt,
        );
    };
    wait(&mut weapons, &mut fx, &world, delay * 0.5);
    let _ = heard(&mut fx);
    simulate(&mut world, 30);
    shoot(&mut world, &mut weapons, &mut state, &mut fx);
    assert!(heard(&mut fx).is_empty(), "within the delay");
    wait(&mut weapons, &mut fx, &world, delay * 0.5);
    let _ = heard(&mut fx);
    simulate(&mut world, 30);
    shoot(&mut world, &mut weapons, &mut state, &mut fx);
    let calls = heard(&mut fx);
    assert!(
        calls.len() == 1 && calls[0].starts_with("rewind "),
        "{calls:?}"
    );
    wait(&mut weapons, &mut fx, &world, delay);
    for source in &mut fx.sounds.sources {
        source.2 = false;
    }
    let _ = heard(&mut fx);
    simulate(&mut world, 30);
    shoot(&mut world, &mut weapons, &mut state, &mut fx);
    let calls = heard(&mut fx);
    assert!(
        calls.len() == 1 && calls[0].starts_with("start "),
        "{calls:?}"
    );

    // Out of cruise the guns fire.
    cruise(&mut world, false);
    simulate(&mut world, 300);
    let _ = heard(&mut fx);
    set_attitude(&mut world, other, ship, 0.0);
    assert!(shoot(&mut world, &mut weapons, &mut state, &mut fx) > 0);
    assert!(!state.battle_noted, "without a target");
    let _ = world.command(ship, Command::SetTarget(Some(other), 0));
    simulate(&mut world, 30);
    assert!(shoot(&mut world, &mut weapons, &mut state, &mut fx) > 0);
    assert!(!state.battle_noted, "at a neutral ship");
    set_attitude(&mut world, other, ship, -1.0);
    simulate(&mut world, 30);
    assert!(shoot(&mut world, &mut weapons, &mut state, &mut fx) > 0);
    assert!(state.battle_noted, "at a hostile ship");
    assert!(heard(&mut fx).is_empty(), "nothing was refused");
}

/// `FCliLauncherFx::Update` outside single player: a launcher of a ship
/// whose weapons are offline, with no health left, sparks on its root; the
/// sparks stay one, and go once it works again.
#[test]
fn a_disabled_launcher_sparks_until_it_works_again() {
    let Some(Fixture {
        mut world,
        ship,
        db,
        cli,
    }) = fixture()
    else {
        println!("notice: outdir/ has no data; nothing sparked");
        return;
    };
    let mut objects = ClientObjects::default();
    let id = world.get(ship).expect("ship").simple.id;
    objects.register(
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
    let mut weapons = WeaponsFx::default();
    weapons.sync_launchers(&world, &objects, &mut effects, &cli, &mut fx);
    assert!(weapons.launchers.len() >= 4);
    let (_, gun) = *weapons.launchers.keys().next().expect("a launcher");
    let mut update = |world: &World, weapons: &mut WeaponsFx, effects: &mut SpaceEffects| {
        weapons.update_sparks(&mut game_app::equip_fx::EquipFxCx {
            world,
            objects: &objects,
            effects,
            db: &db,
            cli: &cli,
            options: SpawnOptions {
                effects: true,
                particles: true,
            },
            fx: &mut fx,
            dt: 1.0 / 30.0,
            player_id: 1,
            voices: &mut Vec::new(),
            audio: 1,
        });
    };
    update(&world, &mut weapons, &mut effects);
    assert!(weapons.sparks.is_empty(), "they all work");
    let set = |world: &mut World, offline: bool| {
        let eq = world.get_mut(ship).unwrap().as_equipped_mut().unwrap();
        eq.weapons_offline = offline;
        eq.equipment.by_id_mut(gun).unwrap().set_hit_points(0.0);
    };
    set(&mut world, true);
    update(&world, &mut weapons, &mut effects);
    let made = weapons.sparks.clone();
    assert_eq!(made.keys().copied().collect::<Vec<_>>(), [(ship, gun)]);
    let particle = made[&(ship, gun)].particle.expect("the sparks");
    assert!(effects.particles.get(particle).is_some());
    update(&world, &mut weapons, &mut effects);
    assert_eq!(weapons.sparks, made, "still running: not started again");
    set(&mut world, false);
    update(&world, &mut weapons, &mut effects);
    assert!(weapons.sparks.is_empty());
}

/// Whom the missile of [`dropper_run`] comes for, and from whom it is.
#[derive(Clone, Copy, Debug)]
enum Missile {
    AtThePlayer,
    AtAnother,
    ThePlayersOwn,
}

/// What the player's counter-measure dropper did on its own.
struct DropperRun {
    /// The messages for the server and the frames they came in.
    sent: Vec<(u32, game_sim::protocol::common::FireWeapon)>,
    /// The rounds it used up, of 20.
    used: i32,
    ship: u32,
    dropper: u16,
}

/// The player's ship, a missile 300 m from it and `frames` thirtieths of a
/// second: the client's updates of the player's objects, with what the
/// dropper's own shots leave to the client.
fn dropper_run(on: bool, missile: Missile, frames: u32) -> Option<DropperRun> {
    use game_sim::object::world::ProjectileSpawn;

    let Fixture {
        mut world,
        ship,
        db,
        cli,
    } = fixture()?;
    let he01 = create_id(b"he01");
    let at = world.get(ship).expect("ship").engine.position;
    let other = ShipSpawn::new(
        create_id(b"he_fighter"),
        create_id(b"li_p_he_fighter_loadout01"),
        Vector::new(at.x + 300.0, at.y, at.z),
        Matrix::IDENTITY,
    );
    let other = world.spawn_ship(he01, &other).expect("the other ship");
    let id = |world: &World, h: ObjHandle| world.get(h).expect("a ship").simple.id;
    let ship_id = id(&world, ship);
    let mut objects = ClientObjects::default();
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
    let dropper = world
        .get(ship)
        .and_then(|o| o.equipped.as_deref())
        .and_then(|eq| {
            let mut all = eq.equipment.iter();
            all.find(|e| matches!(e.kind, EquipKind::CmDropper(_)))
        })
        .map(|e| e.id)
        .expect("a dropper");
    let _ = world.command(ship, Command::ActivateEquip(dropper, on));
    let mut effects = SpaceEffects::default();
    let mut fx = game_app::fx_host::no_fx();
    let mut weapons = WeaponsFx::default();
    let mut run = |world: &mut World, count: u32| {
        let mut sent = Vec::new();
        for frame in 0..count {
            let now = objects.clone();
            let requests = space_frame::update_objects(world, &now, PLAYER, 1.0 / 30.0);
            let mut cx = FireCx {
                world: &mut *world,
                objects: &mut objects,
                effects: &mut effects,
                db: &db,
                cli: &cli,
                fx: &mut fx,
                options: SpawnOptions {
                    effects: true,
                    particles: true,
                },
                player: Some(ship),
                player_id: 1,
                first_person: false,
                single_player: true,
                player_state: None,
            };
            // As the space state fires them.
            for (host, id) in requests.droppers {
                let messages = weapons.fire_weapons(&mut cx, host, &[id], None, 1);
                sent.extend(messages.into_iter().map(|m| (frame, m)));
            }
            space_frame::begin_step(world, he01, PLAYER, 1.0 / 30.0);
        }
        sent
    };
    // The launchers' refire clocks start at 0.
    assert!(run(&mut world, 30).is_empty(), "no missile, no drop");
    let held = world
        .launcher_ammo_count(ship, dropper)
        .expect("its rounds");
    assert_eq!(held, 20);
    let (owner, target) = match missile {
        Missile::AtThePlayer => (other, ship),
        Missile::AtAnother => (other, other),
        Missile::ThePlayersOwn => (ship, other),
    };
    let spawn = ProjectileSpawn {
        archetype: create_id(b"missile01_mark02_ammo"),
        owner: id(&world, owner),
        position: Vector::new(at.x, at.y + 300.0, at.z),
        orientation: Matrix::IDENTITY,
        velocity: Vector::ZERO,
        target: Some((target, 1)),
        angular_velocity: Vector::ZERO,
    };
    let _ = world.create_guided(he01, &spawn).expect("the missile");
    let sent = run(&mut world, frames);
    let left = world
        .launcher_ammo_count(ship, dropper)
        .expect("its rounds");
    Some(DropperRun {
        sent,
        used: held - left,
        ship: ship_id,
        dropper,
    })
}

/// PT181: the player's counter-measure dropper as it is at a start, switched
/// off, lets a missile come (`CEquip::IsFunctioning`; the C++ client's run
/// sn1 of trial 51460082243: 87 frames with missiles at 300 m, no
/// counter-measure).
#[test]
fn the_players_dropper_switched_off_lets_a_missile_come() {
    let Some(run) = dropper_run(false, Missile::AtThePlayer, 87) else {
        println!("notice: outdir/ has no data; nothing was dropped");
        return;
    };
    assert!(run.sent.is_empty(), "{:?}", run.sent);
    assert_eq!(run.used, 0);
}

/// PT181 (`FCliCmDropperFx::notify`, event 0x19): switched on, it answers a
/// missile that comes for the player's ship by itself, in the ship's update:
/// one round and one message for the server each refire delay.
#[test]
fn the_players_dropper_switched_on_answers_a_missile_by_itself() {
    let Some(run) = dropper_run(true, Missile::AtThePlayer, 24) else {
        println!("notice: outdir/ has no data; nothing was dropped");
        return;
    };
    assert_eq!(run.sent.len(), 3, "{:?}", run.sent);
    assert_eq!(run.used, 3);
    for (_, message) in &run.sent {
        assert_eq!(message.object_id, run.ship);
        assert_eq!(message.hardpoints, [run.dropper]);
    }
    for pair in run.sent.windows(2) {
        // 0.25 seconds.
        assert_eq!(pair[1].0 - pair[0].0, 8, "{:?}", run.sent);
    }
}

/// PT181: a missile for another ship, or the player's own, is no affair of
/// the dropper.
#[test]
fn the_players_dropper_minds_missiles_at_its_ship_only() {
    for missile in [Missile::AtAnother, Missile::ThePlayersOwn] {
        let Some(run) = dropper_run(true, missile, 24) else {
            println!("notice: outdir/ has no data; nothing was dropped");
            return;
        };
        assert!(run.sent.is_empty(), "{missile:?}: {:?}", run.sent);
        assert_eq!(run.used, 0, "{missile:?}");
    }
}
