//! The client's dynamic asteroids over the original data (`outdir/`; PT75):
//! `CliDynamicAsteroidUpdate` and `FCliDynamicAsteroidGameobj::Place`
//! (`cli_asteroid_dynamic.cpp`) with Pittsburgh's debris field's section
//! (`li01_pittsburgh_debris_field_001.ini`).
//!
//! - The first update fills every slot: a rock made per slot, then per slot
//!   two `rand()` for its point on the placement sphere about the point
//!   ahead of the camera and six for its velocity and spin: 8 draws a rock.
//! - A frame with every rock inside the recycle distance draws nothing; a
//!   rock on the sphere is in the fade band.
//! - A camera that moved off recycles every rock, the same objects placed
//!   again with 8 draws each.
//! - `DYN_ASTEROIDS` off releases every rock; so does a blocked spawn for a
//!   rock out of range.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use game_app::environment::asteroid_field::DynamicAsteroids;
use game_app::environment::dynamic_asteroids::{DynamicAsteroidManager, DynamicFrame, RockPose};
use game_sim::data::config::{DataConfig, GameData};
use game_sim::object::World;
use game_sim::object::world::{Assets, WorldConfig};
use neuron_core::id::create_id;
use neuron_core::math::Vector;
use neuron_core::rng::CrtRand;
use neuron_core::vfs::Host;

fn outdir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../outdir")
}

const LI01: &[u8] = b"he01";

/// Pittsburgh's debris field's `[DynamicAsteroids]`.
fn pittsburgh() -> DynamicAsteroids {
    DynamicAsteroids {
        asteroid: Some(b"dasteroid_debris_small1".to_vec()),
        count: 10,
        placement_radius: 150.0,
        placement_radius_inner: (150.0_f64 * 0.7) as f32,
        max_velocity: 10.0,
        max_angular_velocity: 3.0,
        ..DynamicAsteroids::default()
    }
}

fn frame(at: [f32; 3], in_lane: bool) -> DynamicFrame<'static> {
    DynamicFrame {
        camera_pos: at,
        camera_orientation: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
        player_in_lane: in_lane,
        system: create_id(LI01),
        exclusion: None,
        dt: 0.0,
    }
}

/// The `rand()` draws `f` makes.
fn draws(f: impl FnOnce()) -> usize {
    neuron_core::rng::log_draws(true);
    let _ = neuron_core::rng::take_draws();
    f();
    let n = neuron_core::rng::take_draws().len();
    neuron_core::rng::log_draws(false);
    n
}

#[test]
fn the_rocks_are_placed_and_recycled_from_the_shared_rand() {
    let root = outdir();
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; nothing was made");
        return;
    };
    let mut data = GameData::new();
    data.load(&Host::new(root.join("data")), &config, None);
    let wc = WorldConfig {
        single_player: true,
        ..WorldConfig::default()
    };
    let mut world = World::new(Arc::new(data), wc).with_assets(Assets::new(root.join("data")));
    let system = create_id(LI01);
    world.load_system(system);
    let universe = world.data().universe.clone();
    let mut m = DynamicAsteroidManager::new(pittsburgh(), 1.0, &world, &universe, system, 0);
    assert_eq!(m.archetype, Some(create_id(b"dasteroid_debris_small1")));
    assert_eq!(m.slot_count(), 10);
    m.zone = None;

    // The first update: ten rocks, eight draws each, each on the sphere
    // of radius 150 about the point 105 behind the camera's view axis.
    let seed = 0x1234;
    let mut rand = CrtRand::with_seed(seed);
    let mut expected = CrtRand::with_seed(seed);
    let n = draws(|| m.update(true, &frame([0.0, 0.0, 0.0], false), &mut world, &mut rand));
    assert_eq!(n, 80, "eight draws a rock");
    let slots = m.slots.clone().expect("the slots");
    assert_eq!(slots.len(), 10);
    let centre = Vector::new(0.0, 0.0, -105.0);
    let mut velocities = Vec::new();
    for rock in &slots {
        let rock = rock.expect("a rock per slot");
        assert!(rock.placed && rock.active);
        let unit = game_app::explosion::random_on_unit_sphere(&mut expected);
        let at = world
            .get(rock.handle)
            .expect("in the world")
            .engine
            .position;
        let want = Vector::new(
            (150.0 * f64::from(unit.x) + f64::from(centre.x)) as f32,
            (150.0 * f64::from(unit.y) + f64::from(centre.y)) as f32,
            (150.0 * f64::from(unit.z) + f64::from(centre.z)) as f32,
        );
        assert_eq!(at, want);
        // The velocity's three draws, each squared with its sign, times 10.
        let v: Vec<f32> = (0..3)
            .map(|_| {
                let u = (f64::from(expected.rand()) * f64::from(6.103_515_6e-5_f32) - 1.0) as f32;
                let sq = (f64::from(u) * f64::from(u)) as f32;
                let s = if u > 0.0 { sq } else { -sq };
                (f64::from(s) * 10.0) as f32
            })
            .collect();
        velocities.push((rock.handle, v));
        for _ in 0..3 {
            let _ = expected.rand();
        }
    }
    assert_eq!(
        rand.rand(),
        expected.rand(),
        "the same sequence after the fill"
    );

    // In range: no draw, and a rock on the sphere fades.
    let n = draws(|| m.update(true, &frame([0.0, 0.0, 0.0], false), &mut world, &mut rand));
    assert_eq!(n, 0);
    let alpha = m.slots.as_ref().unwrap()[0].unwrap().alpha;
    assert!(alpha > 0.0 && alpha < 1.0, "in the fade band: {alpha}");

    // The camera moved off: every rock recycled, the same objects. Each
    // comes with where it was, where its old effect stays (PT102).
    let handles: Vec<_> = slots.iter().map(|r| r.unwrap().handle).collect();
    let poses = |world: &World| -> Vec<RockPose> {
        handles.iter().map(|&h| RockPose::of(world, h)).collect()
    };
    let before = poses(&world);
    assert_eq!(
        before[0].frame.translation,
        world.get(handles[0]).unwrap().engine.position
    );
    let n = draws(|| {
        m.update(
            true,
            &frame([5000.0, 0.0, 0.0], false),
            &mut world,
            &mut rand,
        )
    });
    assert_eq!(n, 80);
    let again: Vec<_> = m
        .slots
        .as_ref()
        .unwrap()
        .iter()
        .map(|r| r.unwrap().handle)
        .collect();
    assert_eq!(again, handles);
    assert_eq!(m.placed, before);
    assert!(m.released.is_empty());
    let before = poses(&world);

    // Spawning blocked (a trade lane) with the rocks out of range: released.
    m.update(
        true,
        &frame([-5000.0, 0.0, 0.0], true),
        &mut world,
        &mut rand,
    );
    assert!(m.slots.as_ref().unwrap().iter().all(Option::is_none));
    assert_eq!(std::mem::take(&mut m.released), before);

    // Spawning again, then the option off: the slots are freed.
    m.update(true, &frame([0.0, 0.0, 0.0], false), &mut world, &mut rand);
    assert!(m.slots.as_ref().unwrap().iter().all(Option::is_some));

    // The `Asteroids` option applied at 0 (`CliAsteroidApplyDetail`): the
    // rocks leave the world and half as many slots wait, empty, for the
    // next update to fill them.
    let handles: Vec<_> = m
        .slots
        .iter()
        .flatten()
        .map(|r| r.unwrap().handle)
        .collect();
    let n = draws(|| m.apply_detail(0.0, Some(&mut world)));
    assert_eq!(n, 0);
    world.reap();
    assert!(handles.iter().all(|&h| world.get(h).is_none()), "released");
    assert_eq!(m.slots.as_deref(), Some(&[None; 5][..]));
    let n = draws(|| m.update(true, &frame([0.0, 0.0, 0.0], false), &mut world, &mut rand));
    assert_eq!(n, 40);

    m.update(false, &frame([0.0, 0.0, 0.0], false), &mut world, &mut rand);
    assert!(m.slots.is_none());
}

/// PT130: a system left (`StarSysLeave`'s `CliAsteroidDestroyAll`) takes its
/// fields' small rocks out of the world and gives its fields' engine meshes
/// up to be destroyed; the new system's fields come without any.
#[test]
fn a_left_systems_rocks_and_meshes_go_with_it() {
    use game_app::environment::entry::EntryFields;
    use game_app::objects::ClientObjects;
    use neuron_client::engine::field_mesh::FieldMeshId;
    let root = outdir();
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; nothing was made");
        return;
    };
    let mut data = GameData::new();
    data.load(&Host::new(root.join("data")), &config, None);
    let wc = WorldConfig {
        single_player: true,
        ..WorldConfig::default()
    };
    let mut world = World::new(Arc::new(data), wc).with_assets(Assets::new(root.join("data")));
    let mut objects = ClientObjects::default();
    let mut fields = EntryFields::default();
    let mut enter = |world: &mut World, fields: &mut EntryFields, system: &[u8]| {
        game_app::star_system::enter_system(world, &mut objects, fields, create_id(system))
            .expect("the system's file")
    };
    enter(&mut world, &mut fields, LI01);

    // Every manager's rocks about the camera, and a mesh for each field and
    // manager, as the first drawn frame makes them.
    let mut rand = CrtRand::with_seed(1);
    let mut meshes = Vec::new();
    let mut rocks = Vec::new();
    let mut mesh = || {
        meshes.push(FieldMeshId(meshes.len()));
        Some(meshes.last().copied())
    };
    for field in &mut fields.fields {
        field.cube_mesh = mesh();
        for m in &mut field.dynamic {
            m.mesh = mesh();
            m.zone = None;
            m.update(true, &frame([0.0; 3], false), &mut world, &mut rand);
            rocks.extend(m.slots.iter().flatten().flatten().map(|r| r.handle));
        }
    }
    assert!(!rocks.is_empty() && meshes.len() > fields.fields.len());
    assert!(rocks.iter().all(|&h| world.get(h).is_some()));

    fields.release_rocks(&mut world);
    world.reap();
    assert!(
        rocks.iter().all(|&h| world.get(h).is_none()),
        "none is left"
    );
    let released: usize = fields
        .fields
        .iter()
        .flat_map(|f| &f.dynamic)
        .map(|m| m.released.len())
        .sum();
    assert_eq!(released, rocks.len(), "their effects' owners are told");

    // The server's unload in single player takes them first: none is left
    // to release, and none is noted at the origin.
    let m = fields
        .fields
        .iter_mut()
        .flat_map(|f| &mut f.dynamic)
        .next()
        .expect("a manager");
    m.released.clear();
    m.slots = None;
    m.update(true, &frame([0.0; 3], false), &mut world, &mut rand);
    assert!(m.slots.iter().flatten().any(Option::is_some));
    world.unload_system(create_id(LI01));
    m.release(&mut world);
    assert!(m.released.is_empty());
    assert!(fields.dropped_meshes.is_empty(), "still the fields'");
    enter(&mut world, &mut fields, b"he03");
    assert_eq!(fields.dropped_meshes, meshes);
    assert!(fields.fields.iter().all(|f| f.cube_mesh.is_none()));
}
