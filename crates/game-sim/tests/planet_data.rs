//! The planets on the original data (`outdir/`, decision O15): the sphere
//! their atmosphere gives them (PT136) and their turning (`spin` of a system
//! file's `[Object]`, `CSolar::init_physics`).
//!
//! Without the data it prints a notice.

use std::path::Path;
use std::sync::Arc;

use game_sim::data::config::{DataConfig, GameData};
use game_sim::object::world::{Assets, WorldConfig};
use game_sim::object::{KindData, ObjHandle, World};
use neuron_core::id::create_id;
use neuron_core::math::Vector;
use neuron_core::physics::StepMode;
use neuron_core::vfs::Host;

const SINGLE_PLAYER: WorldConfig = WorldConfig {
    single_player: true,
    step_mode: StepMode::SinglePlayer,
    server_physics: false,
    seed: 1,
    client_hand_over: false,
};

/// A system's world with its solars alone, as a flight without traffic
/// starts, of the kind `config`.
fn world_of(system: &[u8], config: WorldConfig) -> Option<(World, u32)> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../outdir");
    let source = Host::new(root.join("data"));
    let files = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini")?;
    let mut data = GameData::new();
    data.load(&source, &files, None);
    let mut world = World::new(Arc::new(data), config).with_assets(Assets::new(root.join("data")));
    let system = create_id(system);
    world.load_system(system);
    world.load_system_solars(system);
    Some((world, system))
}

fn solar(world: &World, system: u32, nickname: &[u8]) -> ObjHandle {
    let nickname = create_id(nickname);
    world
        .objects_in(system)
        .into_iter()
        .find(
            |&h| matches!(world.get(h).map(|o| &o.data), Some(KindData::Solar(s)) if s.nickname == nickname),
        )
        .expect("the solar")
}

/// The yaw in degrees.
fn yaw(world: &World, h: ObjHandle) -> f64 {
    let m = world.get(h).expect("the solar").engine.orientation.m;
    f64::from(m[0][2]).atan2(f64::from(m[0][0])).to_degrees()
}

/// PT136: a planet's sphere is its mesh's radius times the scale of its
/// atmosphere's material (`FSphereHandle::Load`), which the client loads
/// before the mesh. California Minor's is 1.025. By that the C++ client's
/// run sp3 (recording 51298688093) finds the planet from the fifth of six
/// places its spawn search draws, and not from the sixth. A dedicated
/// server has no materials; a multiplayer client's own world has the
/// client's.
#[test]
fn an_atmosphere_widens_its_planets_sphere() {
    let Some((mut world, system)) = world_of(b"he02", SINGLE_PLAYER) else {
        println!("notice: outdir/ has no data; nothing was measured");
        return;
    };
    let california = solar(&world, system, b"he02_02");
    assert_eq!(world.centered_radius(california).map(|r| r.0), Some(2562.5));
    world.build_solar_partition(system);
    // `FindSphereSpawnPoint`: the player's place and a random point of a
    // cylinder of 2000, the draws those of the C++ run.
    let near = |draws: [u16; 2]| {
        let [distance, turn] = draws.map(|d| f64::from(d) / 32768.0);
        let distance = distance.sqrt() * 2000.0;
        let turn = turn * std::f64::consts::TAU;
        let at = Vector::new(
            (3575.0 + turn.sin() * distance) as f32,
            0.0,
            (37265.0 + turn.cos() * distance) as f32,
        );
        world
            .solars_in_sphere(system, at, 200.0)
            .expect("the partition")
            .contains(&california)
    };
    assert!(near([24821, 29830]), "the fifth place");
    assert!(!near([6772, 30430]), "the sixth place");

    let client = WorldConfig {
        server_physics: false,
        ..WorldConfig::default()
    };
    for (config, radius) in [(WorldConfig::default(), 2500.0), (client, 2562.5)] {
        let (world, system) = world_of(b"he02", config).expect("the data");
        let california = solar(&world, system, b"he02_02");
        assert_eq!(world.centered_radius(california).map(|r| r.0), Some(radius));
    }
}

/// he01's ice moon turns with 0.02 rad/s. The yaws are the C++ client's in
/// its run dr1 (recording 51298688093), whose first step is frame 192's.
#[test]
fn a_moon_turns_as_in_the_cpp_client() {
    let Some((mut world, system)) = world_of(b"he01", SINGLE_PLAYER) else {
        println!("notice: outdir/ has no data; nothing turned");
        return;
    };
    let moon = solar(&world, system, b"he01_planet_icemoon_800_1");
    let mut frame = 191;
    for (at, cpp) in [
        (220, 1.1077),
        (221, 1.1459),
        (310, 4.5455),
        (318, 4.8510),
        (330, 5.3094),
        (364, 6.6081),
    ] {
        while frame < at {
            world.step_physics(system, 1.0 / 30.0);
            frame += 1;
        }
        let port = yaw(&world, moon);
        assert!((port - cpp).abs() < 6e-5, "f{at}: {port} for {cpp}");
    }
}

/// PT136: IVP's idle check (`classify_motion_state`) compares rotations in
/// 32 bits, whose rounding can hide a slow planet's turning; the planet is
/// then damped or put to sleep. When the check comes to it goes by all the
/// bodies awake in the system, so he02's slow planets stop at a moment that
/// chance picks (in the C++ client too), and its fast one never does.
#[test]
fn slow_planets_fall_asleep_and_fast_ones_turn_on() {
    let Some((mut world, system)) = world_of(b"he02", SINGLE_PLAYER) else {
        println!("notice: outdir/ has no data; nothing turned");
        return;
    };
    let [california, los_angeles, mojave] =
        [&b"he02_02"[..], &b"he02_01"[..], &b"he02_planet_Mojave"[..]]
            .map(|n| solar(&world, system, n));
    for _ in 0..10 {
        world.step_physics(system, 1.0 / 30.0);
    }
    for (planet, spin) in [(california, 0.005), (los_angeles, 0.006), (mojave, 0.02)] {
        let full = f64::to_degrees(spin * 10.0 / 30.0);
        let turned = yaw(&world, planet);
        assert!((turned - full).abs() < 1e-4, "{turned} for {full}");
    }
    for _ in 0..1790 {
        world.step_physics(system, 1.0 / 30.0);
    }
    let stopped = [california, los_angeles].map(|p| yaw(&world, p));
    let turned = yaw(&world, mojave);
    world.step_physics(system, 1.0 / 30.0);
    assert_eq!([california, los_angeles].map(|p| yaw(&world, p)), stopped);
    assert!(yaw(&world, mojave) > turned, "Mojave turns on");
}
