//! The space camera's scene over the original data (`outdir/`, decision
//! O15; work package P5.4c).
//!
//! - `he01_draws_its_star_sphere_ships_and_solars`: the client's engine
//!   (over the recording backend) is handed Cinderwell's (`he01`) scene:
//!   the star sphere of its `[Background]` at the constructed quality 3
//!   (nebulae and complex stars), every solar of its system file and two
//!   ships, each as a model of its archetype's `DA_archetype` file. Every
//!   file loads, the ships are posed where the world has them, the sun
//!   (a large solar by its model's extent) is drawn from anywhere, and a
//!   frame through a space camera draws the two layers and every model the
//!   scene shows. Its `[LightSource]` lights load with their curves from
//!   `igraph.ini`, and the cruiser is lit by one.
//! - `every_database_of_the_characters_animations_shares_the_scripts`
//!   (P6.6): the bases' and the comm's, also of a second game.
//! - `the_pilots_are_drawn_before_their_ships` (PT147): the player's and
//!   another ship seen from the front.
//! - `the_cockpit_is_drawn_behind_what_follows_it` (D2046): the first
//!   person's cockpit mesh of the civilian ships.
//!
//! Without the data it prints a notice.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use game_app::objects::{ClientObject, ClientObjectKind, ClientObjects};
use game_app::scene_lights::LightingOptions;
use game_app::space_scene::{SceneFrame, SceneOptions, SpaceScene};
use game_app::star_system::{StarSystemFile, system_file_path};
use game_sim::data::config::{DataConfig, GameData};
use game_sim::object::world::{Assets, ShipSpawn, WorldConfig};
use game_sim::object::{ObjHandle, ObjectKind, World};
use neuron_client::engine::{Engine, EngineConfig, FrameInput};
use neuron_client::render::ff::device::RecordingBackend;
use neuron_client::ui::camera::Camera;
use neuron_client::ui::widescreen::Surface;
use neuron_client::window::DisplayMode;
use neuron_core::id::create_id;
use neuron_core::math::{Matrix, Vector};
use neuron_core::vfs::Host;

fn outdir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../outdir")
}

fn engine(root: &Path) -> Engine<RecordingBackend> {
    let mode = DisplayMode {
        width: 1024,
        height: 768,
        fullscreen: false,
    };
    let mut config = EngineConfig::new(root.join("data"), mode);
    config.engine_ini = std::fs::read(root.join("NeuronComponents.ini")).ok();
    config.client_ini = std::fs::read(root.join("OutpostFrontier.ini")).ok();
    config.audio_device = false;
    Engine::new(config, RecordingBackend::default()).expect("the engine")
}

fn ship(world: &mut World, arch: &[u8], loadout: &[u8], x: f32) -> ObjHandle {
    let spawn = ShipSpawn::new(
        create_id(arch),
        create_id(loadout),
        Vector::new(x, 0.0, 0.0),
        Matrix::IDENTITY,
    );
    world
        .spawn_ship(create_id(b"he01"), &spawn)
        .expect("the ship")
}

#[test]
fn he01_draws_its_star_sphere_ships_and_solars() {
    let root = outdir();
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; nothing was drawn");
        return;
    };
    let data_root = Host::new(root.join("data"));
    let mut data = GameData::new();
    data.load(&data_root, &config, None);
    let wc = WorldConfig {
        single_player: true,
        ..WorldConfig::default()
    };
    let mut world = World::new(Arc::new(data), wc).with_assets(Assets::new(root.join("data")));
    let system = create_id(b"he01");
    world.load_system(system);
    let solars = world.load_system_solars(system);
    assert!(!solars.is_empty(), "he01 has solars");
    let fighter = ship(&mut world, b"ge_fighter", b"msn_playerloadout", 0.0);
    let cruiser = ship(&mut world, b"li_cruiser", b"li_n_li_cruiser", 2000.0);

    let mut objects = ClientObjects::default();
    let mut keys = Vec::new();
    for &h in solars.iter().chain([fighter, cruiser].iter()) {
        let o = world.get(h).expect("object");
        let kind = if o.kind == ObjectKind::Ship {
            ClientObjectKind::Ship
        } else {
            ClientObjectKind::Solar
        };
        let object = ClientObject {
            id: o.simple.id,
            kind,
            archetype: o.archetype,
            handle: Some(h),
            remote_physics: false,
        };
        keys.push((h, objects.register(object, &world)));
    }

    let mut scene = SpaceScene::default();
    let igraph = std::fs::read(root.join("data/igraph.ini")).expect("igraph.ini");
    assert!(scene.graphs.load(b"igraph.ini", igraph) > 0);
    let path = system_file_path(&world, system).expect("he01's path");
    let file = StarSystemFile::load(world.data_source().expect("data"), &path)
        .expect("he01's system file");
    assert!(file.background.is_some(), "he01 has a [Background]");
    scene.set_system(Some(&file), &path);
    let star_arch = world
        .data_source()
        .and_then(|d| d.read(game_app::star_sphere::STAR_ARCH));
    scene.set_stars(Some(&file), &path, star_arch.as_deref());
    assert!(!scene.stars.is_empty(), "he01 names its sun's star");
    assert!(
        scene.graphs.reports.is_empty(),
        "every light's curve is known: {:?}",
        scene.graphs.reports
    );
    assert_eq!(scene.lights.lights.len(), file.light_sources.len());
    assert!(scene.lights.lights.iter().all(|l| l.enabled()));

    scene.lods = game_app::arch_lod::ArchLodDb::from_config(
        world.data_source().expect("data"),
        &DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini").expect("config"),
    );
    let cruiser_lod = scene
        .lods
        .archetypes
        .get(&create_id(b"li_cruiser"))
        .expect("the cruiser's LOD companion");
    assert!(!cruiser_lod.nodes.is_empty(), "the cruiser has LODranges");
    let mut engine = engine(&root);
    let cli = game_app::cli_arch::CliArchDb::from_config(
        world.data_source().expect("data"),
        &DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini").expect("config"),
    );
    let options = SceneOptions {
        background: true,
        stars: true,
        objects: true,
        ships: true,
        projectiles: true,
        debris: true,
        solar: true,
        planets: true,
        sun: true,
    };
    let frame = SceneFrame {
        options,
        objects: &objects,
        view: &world,
        player: None,
        first_person: false,
        camera: Some(Vector::new(0.0, 0.0, -500.0)),
        lighting: LightingOptions {
            lighting: true,
            ambient: 0,
            effects: false,
        },
        now: 0.0,
        draw_range: 20_000.0,
        fields: None,
        pieces: &[],
        pilots: Some(&cli),
        jump_tunnel: false,
        tunnel_lighting: Default::default(),
        frustum: None,
    };
    scene.update(&mut engine, &frame);
    // The fighter's companion names `generic_pilot`: its model is made at
    // the fighter's `HpPilot` and has the `HpConnect` the frame reads
    // (PT42's open item).
    let fighter_key = keys[keys.len() - 2].1;
    let pilot = scene.pilot_model(fighter_key).expect("the fighter's pilot");
    assert!(
        engine
            .model_hardpoint_ps(
                neuron_client::engine::ModelId::from_index(pilot),
                b"HpConnect"
            )
            .is_some(),
        "the pilot mesh has its HpConnect"
    );
    assert!(
        scene.missing.is_empty(),
        "every model loads: {:?}",
        scene
            .missing
            .iter()
            .map(|m| String::from_utf8_lossy(m).into_owned())
            .collect::<Vec<_>>()
    );

    // The ships stand where the world has them.
    for (h, key) in [&keys[keys.len() - 2], &keys[keys.len() - 1]] {
        let model = scene.object_model(*key).expect("a ship's model");
        let root_instance = engine
            .model_root(neuron_client::engine::ModelId::from_index(model))
            .expect("the model's root");
        let at = engine
            .scene()
            .borrow_mut()
            .instance_transform(Some(root_instance))
            .translation;
        let want = world.get(*h).expect("ship").engine.position;
        assert!((at.x - want.x).abs() < 1e-3 && (at.z - want.z).abs() < 1e-3);
    }
    assert!(
        keys.iter().all(|(_, k)| scene.object_model(*k).is_some()),
        "every ship and solar has its model"
    );
    let drawn = keys.iter().filter(|(_, k)| scene.object_drawn(*k)).count();
    println!("{drawn} of {} objects drawn", keys.len());
    // Their mounted items are drawn with them (D1418, PT14).
    let items: usize = keys.iter().map(|(_, k)| scene.equipment_drawn(*k)).sum();
    println!("{items} mounted items drawn");
    // The sun at the origin is a large solar, drawn from anywhere.
    let sun = keys
        .iter()
        .find(|(h, _)| {
            world
                .get(*h)
                .is_some_and(|o| o.engine.position == Vector::ZERO)
        })
        .map(|(_, k)| *k)
        .expect("he01's sun");
    // The sun draws its star (`DrawSimple`), not its model: the glow's
    // shape found in the star sphere's shapes.
    assert!(!scene.object_drawn(sun), "the sun's model is not drawn");
    let sun_pos = world
        .get(keys.iter().find(|(_, k)| *k == sun).expect("sun").0)
        .expect("sun")
        .engine
        .position
        .to_words();
    let billboard = scene
        .star_billboards
        .iter()
        .find(|b| b.position == sun_pos)
        .expect("the sun's billboard");
    assert!(billboard.glow_shape.is_some(), "the glow's shape is known");
    let mut effects = game_app::space_effects::SpaceEffects::default();
    effects.star_billboards.clone_from(&scene.star_billboards);
    assert!(
        scene.object_drawn(keys[keys.len() - 1].1),
        "the cruiser is drawn"
    );

    // The cruiser is lit by the system's light (its sun's directional
    // light reaches everywhere in he01) over the system's ambient.
    let at = world.get(cruiser).expect("cruiser").engine.position;
    let lit = scene.lights.object_lighting(
        at.to_words(),
        50.0,
        false,
        file.ambient.unwrap_or([0; 3]),
        LightingOptions {
            lighting: true,
            ambient: 0,
            effects: false,
        },
        0.0,
    );
    assert!(!lit.lights.is_empty(), "the cruiser has a light");

    // A frame through a space camera draws the two layers and the models.
    let mut camera = Camera::new(Surface::default());
    camera.world_pos = Vector::new(0.0, 0.0, -500.0);
    let before = engine.device().backend.draws.len();
    let report = engine.frame_scene(
        FrameInput::idle(0.016),
        &mut camera,
        None,
        Some(&mut effects),
    );
    let pilots = keys.iter().filter(|(_, k)| scene.pilot_drawn(*k)).count();
    assert_eq!(
        report.models,
        2 + drawn + items + pilots,
        "two star sphere layers, the drawn models, their mounted items and pilots"
    );
    // The sun's node draws its glow (and centre) fans, blended,
    // without a depth test.
    assert!(report.backdrop_fans >= 1, "the sun's glow is drawn");
    let glow = |draws: &[neuron_client::render::ff::device::DrawPacket]| {
        draws.iter().position(|d| {
            d.key.blend.is_some()
                && d.key.depth.is_none()
                && d.textures[0].is_some()
                && d.primitive_count == 8
        })
    };
    let at = glow(&engine.device().backend.draws[before..]);
    assert!(at.is_some(), "a fan of eight triangles");

    // PT239: the sun draws at its solar's node, over what stands farther
    // away. Without the star sphere the first draws are the far solars'.
    let bare = SceneFrame {
        options: SceneOptions {
            stars: false,
            ..options
        },
        ..frame
    };
    scene.update(&mut engine, &bare);
    effects.star_billboards.clone_from(&scene.star_billboards);
    let before = engine.device().backend.draws.len();
    engine.frame_scene(
        FrameInput::idle(0.016),
        &mut camera,
        None,
        Some(&mut effects),
    );
    let at = glow(&engine.device().backend.draws[before..]).expect("the sun's glow");
    assert!(at > 0, "the far solars are drawn before the sun's glow");

    scene.release(&mut engine);
    let report = engine.frame(FrameInput::idle(0.016), &mut camera);
    assert_eq!(report.models, 0, "everything released");
}

/// PT147: `FClientShipGameobj::Slot188` draws a ship's pilot and then the
/// ship, so its cockpit's glass, which writes depth, is blended over them.
/// The player's ship and another near the camera, seen from the front: the
/// frame draws each pilot's faces just before the first of its ship's, and
/// the ship has blended faces that write depth.
#[test]
fn the_pilots_are_drawn_before_their_ships() {
    let root = outdir();
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; nothing was drawn");
        return;
    };
    let mut data = GameData::new();
    data.load(&Host::new(root.join("data")), &config, None);
    let wc = WorldConfig {
        single_player: true,
        ..WorldConfig::default()
    };
    let mut world = World::new(Arc::new(data), wc).with_assets(Assets::new(root.join("data")));
    world.load_system(create_id(b"he01"));
    let mut objects = ClientObjects::default();
    let ships = [(&b"he_fighter"[..], 0.0), (b"he_elite", 25.0)].map(|(arch, x)| {
        let h = ship(&mut world, arch, b"li_p_he_fighter_loadout01", x);
        let o = world.get(h).expect("the ship");
        let object = ClientObject {
            id: o.simple.id,
            kind: ClientObjectKind::Ship,
            archetype: o.archetype,
            handle: Some(h),
            remote_physics: false,
        };
        objects.register(object, &world)
    });
    let source = world.data_source().expect("data");
    let cli = game_app::cli_arch::CliArchDb::from_config(source, &config);
    let mut scene = SpaceScene::default();
    scene.lods = game_app::arch_lod::ArchLodDb::from_config(source, &config);
    let eye = Vector::new(12.0, 6.0, -30.0);
    let mut engine = engine(&root);
    let frame = SceneFrame {
        options: SceneOptions {
            background: true,
            stars: true,
            objects: true,
            ships: true,
            projectiles: true,
            debris: true,
            solar: true,
            planets: true,
            sun: true,
        },
        objects: &objects,
        view: &world,
        player: Some(ships[0]),
        first_person: false,
        camera: Some(eye),
        lighting: LightingOptions {
            lighting: true,
            ambient: 0,
            effects: false,
        },
        now: 0.0,
        draw_range: 20_000.0,
        fields: None,
        pieces: &[],
        pilots: Some(&cli),
        jump_tunnel: false,
        tunnel_lighting: Default::default(),
        frustum: None,
    };
    scene.update(&mut engine, &frame);

    // Looking along +z, the ships' noses towards the camera.
    let mut camera = Camera::new(Surface::default());
    camera.world_pos = eye;
    camera.world = Matrix {
        m: [[-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, -1.0]],
    };
    // A frame's draws, without the model `hidden`.
    let mut draws = |hidden: Option<usize>| {
        let id = hidden.map(neuron_client::engine::ModelId::from_index);
        if let Some(id) = id {
            engine.set_model_visible(id, false);
        }
        let before = engine.device().backend.draws.len();
        engine.frame(FrameInput::idle(0.0), &mut camera);
        if let Some(id) = id {
            engine.set_model_visible(id, true);
        }
        engine.device().backend.draws[before..]
            .iter()
            // Its triangles and texture, and whether it is blended and writes
            // depth. (Its cull mode can be a state an earlier draw left.)
            .map(|d| {
                let writes = d.key.depth.is_some_and(|(_, write)| write);
                let glass = d.key.blend.is_some() && writes;
                (d.primitive_count, d.textures[0], glass)
            })
            .collect::<Vec<_>>()
    };
    let all = draws(None);
    // Where the model's draws lie in the frame.
    let mut place = |model: usize| {
        let without = draws(Some(model));
        let start = all
            .iter()
            .zip(&without)
            .position(|(a, b)| a != b)
            .unwrap_or(without.len());
        let end = start + all.len() - without.len();
        assert_eq!(all[end..], without[start..], "one run of draws");
        start..end
    };
    for (key, name) in ships.iter().zip(["the player's ship", "the other ship"]) {
        assert!(scene.pilot_drawn(*key), "{name}");
        let pilot = place(scene.pilot_model(*key).expect("the pilot"));
        let hull = place(scene.object_model(*key).expect("the hull"));
        assert!(!pilot.is_empty() && !hull.is_empty(), "{name}");
        assert_eq!(pilot.end, hull.start, "{name}: {pilot:?}, {hull:?}");
        assert!(all[hull].iter().any(|d| d.2), "{name}'s glass");
        assert!(!all[pilot].iter().any(|d| d.2), "{name}'s pilot");
    }
}

/// D1438: a piece split off an object draws the part it took from the
/// owner's model (`DetachInstance`). The cruiser's model gives up a part:
/// the part leaves its parent's joint and becomes a model of its own, the
/// owner's tree no longer holds it, and the piece outlives the owner's
/// model (its own archetype and material references). A name the model
/// lacks detaches nothing.
#[test]
fn a_models_part_detaches_as_a_model_of_its_own() {
    let root = outdir();
    if !root.join("data/SHIPS").exists() {
        println!("notice: outdir/ has no data; nothing was detached");
        return;
    }
    let mut engine = engine(&root);
    let model = engine
        .create_model(br"ships\liberty\li_cruiser\li_cruiser.cmp")
        .expect("the cruiser's model");
    let owner_root = engine.model_root(model).expect("its root");
    let tree = |engine: &mut Engine<RecordingBackend>, root| {
        engine.instances().with_scene(|scene| {
            let mut out = Vec::new();
            let mut stack = vec![root];
            while let Some(i) = stack.pop() {
                out.push((i, scene.instance_name(Some(i)).1));
                let mut cursor = None;
                while let Some(c) = scene.related_instance(Some(i), 1, cursor) {
                    stack.push(c);
                    cursor = Some(c);
                }
            }
            out
        })
    };
    let parts = tree(&mut engine, owner_root);
    let &(part, crc) = parts
        .iter()
        .find(|&&(i, crc)| i != owner_root && crc != 0)
        .expect("the cruiser has named parts");
    assert_eq!(
        engine.detach_model_part(model, 0x1234_5678),
        None,
        "no such part"
    );
    let piece = engine.detach_model_part(model, crc).expect("the part");
    assert_eq!(engine.model_root(piece), Some(part));
    assert!(
        engine
            .instances()
            .with_scene(|s| s.instance_parent(Some(part)))
            .is_none(),
        "the part left its joint"
    );
    let left = tree(&mut engine, owner_root);
    assert!(
        left.iter().all(|&(i, _)| i != part),
        "the owner lost the part"
    );
    assert_eq!(left.len() + tree(&mut engine, part).len(), parts.len());
    engine.destroy_model(model);
    let (radius, _) = engine.model_extent(piece);
    assert!(radius > 0.0, "the piece outlives the owner's model");
    engine.destroy_model(piece);
}

/// D1438: the explosion's innards debris (`CreateDebrisGameobjFromArch`) is
/// a plain object of a `[Simple]` archetype, such as `simple_depot_debris04`.
/// Its model is the simple's `DA_archetype`, which the client's engine
/// loads, and a station's split piece (an object of its solar's archetype)
/// still finds no file of its own (its part is detached from the owner's
/// model instead).
#[test]
fn innards_debris_takes_its_simples_model() {
    use game_app::objects::ObjectView;
    let root = outdir();
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; nothing was drawn");
        return;
    };
    let data_root = Host::new(root.join("data"));
    let mut data = GameData::new();
    data.load(&data_root, &config, None);
    let wc = WorldConfig {
        single_player: true,
        ..WorldConfig::default()
    };
    let mut world = World::new(Arc::new(data), wc).with_assets(Assets::new(root.join("data")));
    let system = create_id(b"he01");
    world.load_system(system);
    let simple = create_id(b"simple_depot_debris04");
    let h = world
        .create_simple_object(system, simple, Vector::new(0.0, 0.0, 0.0))
        .expect("the debris object");
    let object = ClientObject {
        id: 0,
        kind: ClientObjectKind::Object,
        archetype: simple,
        handle: Some(h),
        remote_physics: false,
    };
    let file = world.model_file(&object).expect("the simple's model file");
    assert!(!file.is_empty());
    let mut engine = engine(&root);
    assert!(
        engine.create_model(&file).is_ok(),
        "{} loads",
        String::from_utf8_lossy(&file)
    );
}

/// P6.6: the characters' animations are held once however many databases
/// load them: the bases' and the comm's, whose database is new with every
/// connection, so a second game loaded in one run adds no copy either.
#[test]
fn every_database_of_the_characters_animations_shares_the_scripts() {
    use game_app::base::character_info::CharacterInfoDb;
    let root = outdir();
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; no animation was loaded");
        return;
    };
    let mut data = GameData::new();
    data.load(&Host::new(root.join("data")), &config, None);
    let files = &data.costumes.animation_names;
    assert!(!files.is_empty(), "bodyparts.ini names the animation files");
    let mut engine = engine(&root);
    let mut bases = CharacterInfoDb::default();
    bases.load(files, &mut |file| engine.load_animations(file).ok());
    assert_ne!(bases, CharacterInfoDb::default());
    // The first connection's comm, then the second's.
    for game in 1..=2 {
        let mut comm = CharacterInfoDb::default();
        comm.load(files, &mut |file| engine.load_animations(file).ok());
        assert!(comm.is_loaded());
        // Every animation by name, in the script the bases' database has.
        assert!(comm == bases, "game {game} loaded scripts of its own");
    }
}

/// `FirstPersonCameraSceneDraw` (D2046): with the `cockpit` option on, the
/// civilian ships' cockpit is drawn after the scene, over a cleared depth
/// buffer, in the depth range 0.75 to 1; the interface then has the whole
/// range back. The scene's own passes leave the mesh, and with the option
/// off, or from another camera, nothing of it is drawn.
#[test]
fn the_cockpit_is_drawn_behind_what_follows_it() {
    use game_app::cockpit_pass::{CockpitInputs, FirstPersonDraw};
    use game_app::space_effects::{Frame, SpaceEffects, SpaceScene as Effects};
    use game_sim::data::DataSource;
    use neuron_client::render::ff::device::ClearFlags;
    use neuron_core::math::Transform;
    let root = outdir();
    let ini = Host::new(root.join("data"));
    let Some(contents) = ini.read(br"cockpits\civilian\civilian.ini") else {
        println!("notice: outdir/ has no data; nothing was drawn");
        return;
    };
    let fov = game_app::cockpit_load::Fov {
        half_x_deg: 35.0,
        y_deg: 27.7,
    };
    let cockpit =
        game_app::cockpit_load::load(b"civilian.ini", Some(&contents), fov, fov, &mut |_| {});
    let mesh = cockpit.mesh.as_deref().expect("the cockpit's mesh");
    let mut engine = engine(&root);
    let mut scene = SpaceScene::default();
    scene
        .cockpit
        .load(&mut engine, Some(mesh), &cockpit.material_library);
    let model = scene.cockpit.model().expect("the mesh loads");

    let world = World::new(Arc::new(GameData::new()), WorldConfig::default());
    let objects = ClientObjects::default();
    let frame = SceneFrame {
        options: SceneOptions {
            background: false,
            stars: false,
            objects: false,
            ships: false,
            projectiles: false,
            debris: false,
            solar: false,
            planets: false,
            sun: false,
        },
        objects: &objects,
        view: &world,
        player: None,
        first_person: true,
        camera: Some(Vector::ZERO),
        lighting: LightingOptions {
            lighting: true,
            ambient: 0,
            effects: false,
        },
        now: 0.0,
        draw_range: 20_000.0,
        fields: None,
        pieces: &[],
        pilots: None,
        jump_tunnel: false,
        tunnel_lighting: Default::default(),
        frustum: None,
    };
    let mut camera = Camera::new(Surface::default());
    camera.world_pos = Vector::ZERO;
    let mut run = |engine: &mut Engine<RecordingBackend>, first: Option<FirstPersonDraw>| {
        let mut effects = SpaceEffects {
            first_person: first,
            ..SpaceEffects::default()
        };
        let mut space = Frame::Objects(Effects {
            effects: &mut effects,
            objects: &objects,
            view: &world,
            tunnel: None,
            in_tunnel: false,
        });
        let draws = engine.device().backend.draws.len();
        let clears = engine.device().backend.clears.len();
        let report =
            engine.frame_scene(FrameInput::idle(0.016), &mut camera, None, Some(&mut space));
        assert_eq!(report.models, 0, "the scene's passes leave the mesh");
        let device = engine.device();
        let left = device.viewport();
        assert_eq!((left.min_z, left.max_z), (0.0, 1.0), "the range put back");
        let backend = &device.backend;
        let ranges: Vec<_> = backend.draws[draws..]
            .iter()
            .map(|d| (d.viewport.min_z, d.viewport.max_z))
            .collect();
        let depth = backend.clears[clears..]
            .iter()
            .filter(|c| c.flags.0 & ClearFlags::DEPTH != 0)
            .count();
        (ranges, depth)
    };
    let mut inputs = CockpitInputs {
        pose: Transform::IDENTITY,
        option: 1.0,
        effect_perf_one_minus: 0.0,
        tunnel: None,
        base_ambient: [40; 3],
    };
    let draw = scene
        .cockpit
        .draw(&mut engine, &mut scene.lights, &frame, &inputs);
    let (ranges, depth) = run(&mut engine, Some(draw));
    let cockpit = ranges.iter().filter(|r| **r == (0.75, 1.0)).count();
    println!("{cockpit} cockpit draws of {} in the frame", ranges.len());
    assert!(cockpit > 0, "the cockpit is drawn: {ranges:?}");
    assert!(
        ranges.iter().all(|r| *r == (0.75, 1.0) || *r == (0.0, 1.0)),
        "the rest has the whole range: {ranges:?}"
    );
    assert_eq!(
        depth, 3,
        "the frame's clear, the cockpit's, the interface's"
    );

    // The option off: the HUD option's clear only.
    inputs.option = 0.0;
    let draw = scene
        .cockpit
        .draw(&mut engine, &mut scene.lights, &frame, &inputs);
    let (ranges, depth) = run(&mut engine, Some(draw));
    assert!(ranges.iter().all(|r| *r == (0.0, 1.0)), "{ranges:?}");
    assert_eq!(depth, 3);
    // Another camera: no clear of its own.
    let (ranges, depth) = run(&mut engine, None);
    assert!(ranges.iter().all(|r| *r == (0.0, 1.0)), "{ranges:?}");
    assert_eq!(depth, 2);

    scene.release(&mut engine);
    assert!(
        engine
            .model_root(neuron_client::engine::ModelId::from_index(model))
            .is_none(),
        "the mesh goes with the space state"
    );
}
