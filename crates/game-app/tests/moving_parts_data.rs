//! The moving parts of ships and stations as the space scene draws them,
//! over the original data (`outdir/`, decision O15; PT150). The reference
//! draws the world's own instances; the client draws a model beside them,
//! whose parts have to stand where the world's animations moved them.
//!
//! - `doors_gates_and_turning_parts_are_drawn_where_the_world_has_them`: a
//!   docking ring's doors, a jump gate's leaves, a fighter's cargo doors, a
//!   small station's turning section and the lifeboat's pod, in every frame
//!   of their movement.
//! - `every_moving_part_is_drawn_in_its_place`: each ship and solar whose
//!   docking points, bay or gate animate a part, with all of them opened.
//! - `an_open_cargo_bay_moves_its_doors_alone`: no hull, no launch point and no
//!   mounted item of a ship moves with them.
//!
//! Without the data they print a notice.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use game_app::objects::{ClientObject, ClientObjectKind, ClientObjects, GameobjKey, ObjectView};
use game_app::scene_lights::LightingOptions;
use game_app::space_scene::{SceneFrame, SceneOptions, SpaceScene};
use game_sim::data::config::{DataConfig, GameData};
use game_sim::object::world::{Assets, ShipSpawn, SolarSpawn, WorldConfig};
use game_sim::object::{ObjHandle, World};
use neuron_client::engine::{Engine, EngineConfig, ModelId};
use neuron_client::render::ff::device::RecordingBackend;
use neuron_client::text::font::fake::FakeBackend;
use neuron_client::window::DisplayMode;
use neuron_core::id::create_id;
use neuron_core::math::{Matrix, Transform, Vector};
use neuron_core::vfs::Host;

const DT: f32 = 1.0 / 30.0;

fn outdir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../outdir")
}

/// The game data and an engine without a device over it.
fn load() -> Option<(Arc<GameData>, Engine<RecordingBackend>)> {
    let root = outdir();
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; nothing was run");
        return None;
    };
    let mut data = GameData::new();
    data.load(&Host::new(root.join("data")), &config, None);
    let mode = DisplayMode {
        width: 1024,
        height: 768,
        fullscreen: false,
    };
    let mut config = EngineConfig::new(root.join("data"), mode);
    config.engine_ini = fs::read(root.join("NeuronComponents.ini")).ok();
    config.client_ini = fs::read(root.join("OutpostFrontier.ini")).ok();
    config.font_backend = Some(Box::new(FakeBackend::default()));
    let engine = Engine::new(config, RecordingBackend::default()).expect("the engine");
    Some((Arc::new(data), engine))
}

/// A world with one object that is always updated, its client record and its
/// scene.
struct Shown {
    world: World,
    system: u32,
    handle: ObjHandle,
    objects: ClientObjects,
    key: GameobjKey,
    scene: SpaceScene,
}

impl Shown {
    fn new(
        data: &Arc<GameData>,
        kind: ClientObjectKind,
        archetype: u32,
        loadout: u32,
        dest_system: u32,
    ) -> Option<Self> {
        let config = WorldConfig {
            single_player: true,
            ..WorldConfig::default()
        };
        let mut world =
            World::new(Arc::clone(data), config).with_assets(Assets::new(outdir().join("data")));
        let system = create_id(b"fp7");
        world.load_system(system);
        let at = Vector::new(0.0, 6000.0, -2000.0);
        let handle = if kind == ClientObjectKind::Ship {
            let spawn = ShipSpawn::new(archetype, loadout, at, Matrix::IDENTITY);
            world.spawn_ship(system, &spawn).ok()?
        } else {
            let spawn = SolarSpawn {
                archetype,
                loadout,
                nickname: 77,
                position: at,
                dest_system,
                ..SolarSpawn::default()
            };
            world.spawn_solar(system, &spawn).ok()?
        };
        world.set_always_update(handle, true);
        let object = ClientObject {
            id: world.get(handle)?.simple.id,
            kind,
            archetype,
            handle: Some(handle),
            remote_physics: false,
        };
        let mut objects = ClientObjects::default();
        let key = objects.register(object, &world);
        Some(Self {
            world,
            system,
            handle,
            objects,
            key,
            scene: SpaceScene::default(),
        })
    }

    /// Every docking point, the bay and the gate told to open.
    fn open(&mut self) {
        let points = self.world.docking_activate_state(self.handle).0.len();
        for point in 0..points {
            let _ = self.world.activate_docking_point(self.handle, true, point);
        }
        let _ = self.world.activate_gate(self.handle, true);
        let _ = self.world.open_bay(self.handle);
    }

    /// A frame of the world, then the scene's update.
    fn frame(&mut self, engine: &mut Engine<RecordingBackend>) {
        self.world.step(self.system, DT);
        self.world.update_anim(DT);
        let options = SceneOptions {
            background: false,
            stars: false,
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
            objects: &self.objects,
            view: &self.world,
            player: None,
            first_person: false,
            camera: Some(Vector::new(0.0, 6000.0, 0.0)),
            lighting: LightingOptions {
                lighting: false,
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
        self.scene.update(engine, &frame);
    }

    /// The parts with joints: their name CRCs and world transforms, and the
    /// joints' values.
    fn parts(&self) -> Vec<(u32, Transform, Vec<f32>)> {
        let object = self.objects.get(self.key).expect("its record");
        let root = self.world.get(self.handle).and_then(|o| o.engine.instance);
        let scene = self.world.scene();
        self.world
            .moving_parts(object)
            .into_iter()
            .map(|(part, params)| {
                let mut cursor = scene.related_instance(root, 0, None);
                while scene.instance_name(cursor).1 != part {
                    cursor = scene.related_instance(root, 0, cursor);
                }
                (part, scene.instance_transform(cursor), params)
            })
            .collect()
    }

    /// The furthest any of the parts is drawn from its place in the world:
    /// of its origin and of points 10 away on its axes.
    fn apart(&self, engine: &Engine<RecordingBackend>) -> f32 {
        let model = self.scene.object_model(self.key).expect("its model");
        let model = ModelId::from_index(model);
        let mut most = 0.0_f32;
        for (part, world, _) in self.parts() {
            let drawn = engine.model_part_transform(model, part).expect("the part");
            for k in 0..3 {
                let place = |t: &Transform| {
                    let m = &t.rotation.m;
                    let o = t.translation.to_words();
                    [0, 1, 2].map(|r| {
                        let along = 10.0 * m[r][k];
                        o[r] + along
                    })
                };
                let (a, b) = (place(&world), place(&drawn));
                for r in 0..3 {
                    most = most.max((a[r] - b[r]).abs());
                }
            }
        }
        most
    }
}

#[test]
fn doors_gates_and_turning_parts_are_drawn_where_the_world_has_them() {
    let Some((data, mut engine)) = load() else {
        return;
    };
    let ship = ClientObjectKind::Ship;
    let solar = ClientObjectKind::Solar;
    for (kind, archetype, loadout, to) in [
        (solar, "dock_ring", "", ""),
        (solar, "jumpgate", "", "he02"),
        (solar, "smallstation1", "smallstation", ""),
        (ship, "ge_fighter", "msn_playerloadout", ""),
        (ship, "RTC_Lifeboat", "RTC_Lifeboat", ""),
    ] {
        let id = |name: &str| {
            if name.is_empty() {
                0
            } else {
                create_id(name.as_bytes())
            }
        };
        let mut shown = Shown::new(&data, kind, id(archetype), id(loadout), id(to))
            .unwrap_or_else(|| panic!("{archetype} is not made"));
        shown.frame(&mut engine);
        let rest = shown.parts();
        assert!(!rest.is_empty(), "{archetype} has no moving part");
        shown.open();
        let mut turned = 0.0_f32;
        let mut most = 0.0_f32;
        for _ in 0..240 {
            shown.frame(&mut engine);
            most = most.max(shown.apart(&engine));
            for ((_, _, now), (_, _, was)) in shown.parts().iter().zip(&rest) {
                for (a, b) in now.iter().zip(was) {
                    turned = turned.max((a - b).abs());
                }
            }
        }
        println!(
            "{archetype}: {} parts, joints moved by up to {turned}, drawn {most} apart",
            rest.len()
        );
        assert!(turned > 0.1, "{archetype} moves");
        assert!(
            most < 0.01,
            "{archetype}: a part is drawn {most} from its place"
        );
        shown.scene.release(&mut engine);
    }
}

#[test]
fn every_moving_part_is_drawn_in_its_place() {
    let Some((data, mut engine)) = load() else {
        return;
    };
    let ships = data.archetypes.ships.keys();
    let solars = data.archetypes.solars.keys();
    let all = ships
        .map(|&id| (ClientObjectKind::Ship, id))
        .chain(solars.map(|&id| (ClientObjectKind::Solar, id)));
    let (mut objects, mut parts, mut moved) = (0, 0, 0);
    for (kind, id) in all {
        let Some(mut shown) = Shown::new(&data, kind, id, 0, create_id(b"he02")) else {
            continue;
        };
        let rest = shown.parts();
        if rest.is_empty() {
            continue;
        }
        shown.open();
        for _ in 0..20 {
            shown.world.step(shown.system, DT);
            shown.world.update_anim(DT);
        }
        shown.frame(&mut engine);
        if shown.scene.object_model(shown.key).is_none() {
            continue;
        }
        let apart = shown.apart(&engine);
        assert!(
            apart < 0.01,
            "{kind:?} {id}: a part is drawn {apart} from its place"
        );
        objects += 1;
        parts += rest.len();
        moved += shown
            .parts()
            .iter()
            .zip(&rest)
            .filter(|(a, b)| a.2 != b.2)
            .count();
        shown.scene.release(&mut engine);
    }
    println!("{objects} ships and solars with {parts} moving parts, {moved} of them moved");
    assert!(moved > 100, "{moved}");
}

/// The first loadout of each ship in the ships' loadout files, by the ids of
/// the two names.
fn ship_loadouts() -> BTreeMap<u32, u32> {
    let mut out = BTreeMap::new();
    for file in [
        "loadouts.ini",
        "loadouts_special.ini",
        "loadouts_utility.ini",
    ] {
        let bytes = fs::read(outdir().join("data/SHIPS").join(file)).unwrap_or_default();
        let (mut ship, mut loadout) = (None, None);
        for line in String::from_utf8_lossy(&bytes).lines() {
            if line.starts_with('[') {
                (ship, loadout) = (None, None);
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let id = Some(create_id(value.trim().as_bytes()));
            match key.trim().to_ascii_lowercase().as_str() {
                "nickname" => loadout = id,
                "archetype" => ship = id,
                _ => continue,
            }
            if let (Some(ship), Some(loadout)) = (ship, loadout) {
                out.entry(ship).or_insert(loadout);
            }
        }
    }
    out
}

/// What an open cargo bay moves in the world besides its doors: no hull (a
/// ship is one body, only a solar's free parts have their own,
/// `CSolar::init_physics`), neither the points its cargo leaves by
/// (`compute_jettison_launch`) nor a mounted item.
#[test]
fn an_open_cargo_bay_moves_its_doors_alone() {
    let Some((data, _)) = load() else {
        return;
    };
    let (mut ships, mut points, mut items) = (0, 0, 0);
    let loadouts = ship_loadouts();
    for (&id, arch) in &data.archetypes.ships {
        let loadout = loadouts.get(&id).copied().unwrap_or(0);
        let Some(mut shown) = Shown::new(&data, ClientObjectKind::Ship, id, loadout, 0) else {
            continue;
        };
        let object = shown.world.get(shown.handle).expect("the ship");
        if object.as_ship().is_none_or(|s| s.bay_mixer.is_none()) {
            continue;
        }
        ships += 1;
        assert!(object.physical.free_parts.is_empty(), "{id} is one body");
        let names = [arch.hp_bay_surface, arch.hp_bay_external]
            .map(|n| shown.world.strings().get(n).to_vec());
        let places = |s: &Shown| {
            let bay: Vec<Vector> = names
                .iter()
                .filter_map(|n| Some(s.world.hardpoint_world(s.handle, n)?.0))
                .collect();
            let ship = s.world.get(s.handle).and_then(|o| o.equipped.as_deref());
            let mounted: Vec<Vector> = ship
                .into_iter()
                .flat_map(|eq| eq.equipment.iter())
                .filter_map(|e| e.attached.as_ref()?.attachment.as_ref()?.root_instance())
                .map(|i| s.world.scene().instance_transform(Some(i)).translation)
                .collect();
            (bay, mounted)
        };
        let shut = places(&shown);
        let doors = shown.parts();
        let _ = shown.world.open_bay(shown.handle);
        for _ in 0..600 {
            shown.world.update_anim(DT);
        }
        let open = shown.parts();
        assert!(open.iter().zip(&doors).any(|(a, b)| a.2 != b.2), "{id}");
        assert_eq!(places(&shown), shut, "{id}");
        points += shut.0.len();
        items += shut.1.len();
    }
    println!("{ships} ships with {points} bay points and {items} mounted items");
    assert!(ships > 30 && points > 60 && items > 300, "the ships' items");
}
