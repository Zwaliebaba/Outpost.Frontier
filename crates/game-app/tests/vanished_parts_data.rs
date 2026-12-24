//! The parts of a ship or station that vanish at once as it breaks up, over
//! the original data (`outdir/`, decision O15; PT149): `fate = disappear`
//! in a fuse's `[destroy_group]`, for which the C++ destroys the group's
//! instance (`DetachInstanceInPlace`). The client draws a model of its own
//! beside the shared world's, so the part has to leave it as well.
//!
//! - `a_part_that_disappears_leaves_the_drawn_model`: each group a fuse of
//!   the shipped files lets disappear, on every ship and solar that has it:
//!   destroyed as the fuse does, its part and all that hangs on it are out
//!   of the drawn model in the same update, and nothing else is.
//! - `what_hangs_on_a_vanished_part_goes_along`: the lights and mounted
//!   items of a wing that goes in place are gone with it.
//! - `a_ship_made_without_a_part_is_drawn_without_it`: a ship made with a
//!   lost wing, as a save or a remote server describes it, and the same
//!   ship made whole after a repair.
//!
//! Without the data they print a notice.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use game_app::objects::{ClientObject, ClientObjectKind, ClientObjects, GameobjKey, ObjectView};
use game_app::scene_lights::LightingOptions;
use game_app::space_scene::{SceneFrame, SceneOptions, SpaceScene};
use game_sim::data::config::{DataConfig, GameData};
use game_sim::equip::Fate;
use game_sim::object::damage::{DamageList, destroy_group};
use game_sim::object::world::{Assets, ShipSpawn, SolarSpawn, WorldConfig};
use game_sim::object::{ObjHandle, World};
use neuron_client::engine::{Engine, EngineConfig, ModelId};
use neuron_client::render::ff::device::RecordingBackend;
use neuron_client::text::font::fake::FakeBackend;
use neuron_client::window::DisplayMode;
use neuron_core::hash::name_crc32;
use neuron_core::id::create_id;
use neuron_core::math::{Matrix, Vector};
use neuron_core::scene::InstanceId;
use neuron_core::vfs::Host;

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

/// The groups the fuse files let disappear: each file's, with the number of
/// `[destroy_group]` sections that name one.
fn vanishing_groups() -> (BTreeMap<String, BTreeSet<String>>, usize) {
    let mut files = BTreeMap::new();
    let mut sections = 0;
    for entry in fs::read_dir(outdir().join("data/FX")).expect("data/FX") {
        let path = entry.expect("an entry").path();
        let name = path.file_name().unwrap().to_string_lossy().to_lowercase();
        if !name.starts_with("fuse") {
            continue;
        }
        let text = String::from_utf8_lossy(&fs::read(&path).expect("the file")).to_lowercase();
        let mut groups = BTreeSet::new();
        for section in text.split("\n[").filter(|s| s.contains("destroy_group]")) {
            let value = |key: &str| {
                section
                    .lines()
                    .filter_map(|l| l.split_once('='))
                    .find(|(k, _)| k.trim() == key)
                    .map(|(_, v)| v.trim().to_owned())
            };
            if value("fate").as_deref() == Some("disappear") {
                sections += 1;
                groups.insert(value("group_name").expect("a group"));
            }
        }
        if !groups.is_empty() {
            files.insert(name, groups);
        }
    }
    (files, sections)
}

/// A world with one object, its client record and its scene.
struct Shown {
    world: World,
    handle: ObjHandle,
    objects: ClientObjects,
    key: GameobjKey,
    scene: SpaceScene,
}

impl Shown {
    fn new(
        data: &Arc<GameData>,
        kind: ClientObjectKind,
        (archetype, loadout): (u32, u32),
        lost: Option<Vec<(u16, f32)>>,
    ) -> Option<Self> {
        let config = WorldConfig {
            single_player: true,
            server_physics: false,
            ..WorldConfig::default()
        };
        let mut world =
            World::new(Arc::clone(data), config).with_assets(Assets::new(outdir().join("data")));
        let system = create_id(b"fp7");
        world.load_system(system);
        let at = Vector::new(0.0, 0.0, -2000.0);
        let handle = if kind == ClientObjectKind::Ship {
            let mut spawn = ShipSpawn::new(archetype, loadout, at, Matrix::IDENTITY);
            spawn.collision_groups = lost;
            world
                .spawn_ship(system, &spawn)
                .map_err(|e| println!("{e:?}"))
                .ok()?
        } else {
            let spawn = SolarSpawn {
                archetype,
                nickname: 77,
                position: at,
                ..SolarSpawn::default()
            };
            world
                .spawn_solar(system, &spawn)
                .map_err(|e| println!("{e:?}"))
                .ok()?
        };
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
            handle,
            objects,
            key,
            scene: SpaceScene::default(),
        })
    }

    fn update(&mut self, engine: &mut Engine<RecordingBackend>) {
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
            camera: Some(Vector::ZERO),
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

    /// An update of the scene, then the drawn model's parts: each one's
    /// name CRC and its parent's place.
    fn parts(&mut self, engine: &mut Engine<RecordingBackend>) -> Vec<(u32, Option<usize>)> {
        self.update(engine);
        let model = self.scene.object_model(self.key).expect("its model");
        engine
            .model_wire_parts(ModelId::from_index(model))
            .iter()
            .map(|p| (p.name_crc, p.parent))
            .collect()
    }

    /// `DestroyGroup` as a fuse makes it for `group` with `fate` (what is
    /// on the group goes with it), by the client's steps (`Destruction`).
    fn destroy(&mut self, group: u16, fate: Fate) {
        let mut list = DamageList::default();
        self.world
            .with_damage_target(self.handle, |target, in_group, mount_of| {
                destroy_group(target, group, fate, &mut list, true, in_group, mount_of);
            });
        let _ = self.world.client_destroy_equipment(self.handle, &list);
        self.objects.sweep_lights(&self.world, self.key);
        let _ = self.world.client_destroy_groups(self.handle, &list);
    }

    fn groups(&self) -> Vec<(u16, String, bool)> {
        let object = self.world.get(self.handle).expect("the object");
        let eq = object.equipped.as_deref().expect("its groups");
        eq.arch_groups
            .iter()
            .map(|g| {
                let name = String::from_utf8_lossy(&g.name).to_lowercase();
                (g.id, name, g.separable)
            })
            .collect()
    }
}

/// `parts` without the one of `crc` and all below it, as name CRCs.
fn without(parts: &[(u32, Option<usize>)], crc: u32) -> Vec<u32> {
    let mut gone = vec![false; parts.len()];
    for (i, &(name, parent)) in parts.iter().enumerate() {
        gone[i] = name == crc || parent.is_some_and(|p| gone[p]);
    }
    parts
        .iter()
        .zip(gone)
        .filter(|&(_, gone)| !gone)
        .map(|(p, _)| p.0)
        .collect()
}

fn names(parts: &[(u32, Option<usize>)]) -> Vec<u32> {
    parts.iter().map(|p| p.0).collect()
}

#[test]
fn a_part_that_disappears_leaves_the_drawn_model() {
    let Some((data, mut engine)) = load() else {
        return;
    };
    let (files, sections) = vanishing_groups();
    assert_eq!((files.len(), sections), (16, 188), "{:?}", files.keys());
    let wanted: BTreeSet<&String> = files.values().flatten().collect();
    let archetypes = &data.archetypes;
    let owners = archetypes
        .ships
        .iter()
        .map(|(&id, a)| (ClientObjectKind::Ship, id, &a.eq_obj))
        .chain(
            archetypes
                .solars
                .iter()
                .map(|(&id, a)| (ClientObjectKind::Solar, id, &a.eq_obj)),
        );
    let mut met = BTreeSet::new();
    let mut taken = 0;
    for (kind, id, eq) in owners {
        let has = |g: &game_sim::data::archetype::eq_obj::CollisionGroup| {
            wanted.contains(&data.strings.lossy(g.obj).to_lowercase())
        };
        if !eq.collision_groups.iter().any(has) {
            continue;
        }
        let Some(mut shown) = Shown::new(&data, kind, (id, 0), None) else {
            panic!("{kind:?} {id} is not made");
        };
        let mut parts = shown.parts(&mut engine);
        for (group, name, separable) in shown.groups() {
            if !wanted.contains(&name) || !separable {
                continue;
            }
            let crc = name_crc32(name.as_bytes());
            let there = parts.iter().any(|p| p.0 == crc);
            let left = without(&parts, crc);
            shown.destroy(group, Fate::HealthProxy);
            parts = shown.parts(&mut engine);
            assert_eq!(names(&parts), left, "{kind:?} {id}: {name}");
            assert!(shown.scene.object_drawn(shown.key), "{name}'s owner stays");
            taken += usize::from(there);
            met.insert(name);
        }
        shown.scene.release(&mut engine);
    }
    let unmet: Vec<String> = files
        .iter()
        .flat_map(|(file, groups)| groups.iter().map(move |g| (file, g)))
        .filter(|(_, g)| !met.contains(*g))
        .map(|(file, g)| format!("{file}: {g}"))
        .collect();
    println!("{taken} parts taken out of the drawn models");
    assert!(taken > 300, "{taken}");
    // Names no shipped ship or solar has a group of.
    let dead = [
        "li_front_lod1",
        "li_interior_lod1",
        "li_shield_generator_lod1",
    ];
    assert_eq!(unmet, dead.map(|g| format!("fuse_li_battleship.ini: {g}")));
}

#[test]
fn what_hangs_on_a_vanished_part_goes_along() {
    let Some((data, mut engine)) = load() else {
        return;
    };
    let ship = (
        create_id(b"bh_elite"),
        create_id(b"gd_bh_bh_elite_loadout01"),
    );
    let mut shown = Shown::new(&data, ClientObjectKind::Ship, ship, None).expect("the ship");
    shown
        .objects
        .activate_lights(&mut shown.world, shown.handle, shown.key);
    let _ = shown.parts(&mut engine);
    let lights = |s: &Shown| s.objects.light_seeds[&s.key].clone();
    let items = |s: &Shown| {
        let object = s.objects.get(s.key).expect("its record");
        s.world.equipment_models(object)
    };
    let before = (lights(&shown).len(), items(&shown).len());
    for (group, name, separable) in shown.groups() {
        if separable {
            shown.destroy(group, Fate::HealthProxy);
            for light in lights(&shown) {
                let instance = light.instance.map(InstanceId::from_index);
                let there = instance.and_then(|i| shown.world.instance_transform(i));
                assert!(there.is_some(), "a light is left on {name}");
            }
            for item in items(&shown) {
                let there = shown.world.instance_transform(item.instance);
                assert!(there.is_some(), "an item is left on {name}");
            }
        }
    }
    let after = (lights(&shown).len(), items(&shown).len());
    assert!(after.0 < before.0, "lights {before:?}, {after:?}");
    assert!(after.1 < before.1, "items {before:?}, {after:?}");
}

#[test]
fn a_ship_made_without_a_part_is_drawn_without_it() {
    let Some((data, mut engine)) = load() else {
        return;
    };
    let id = create_id(b"bh_elite");
    let mut whole = Shown::new(&data, ClientObjectKind::Ship, (id, 0), None).expect("the ship");
    let parts = whole.parts(&mut engine);
    let groups = whole.groups();
    let (lost, name, _) = groups.iter().find(|g| g.2).expect("a part that comes off");
    let crc = name_crc32(name.as_bytes());
    assert!(parts.iter().any(|p| p.0 == crc), "{name} is drawn");

    let health = |g: &(u16, String, bool)| (g.0, if g.0 == *lost { 0.0 } else { 1.0 });
    let descs = groups.iter().map(health).collect();
    let mut hurt =
        Shown::new(&data, ClientObjectKind::Ship, (id, 0), Some(descs)).expect("the ship");
    assert_eq!(
        names(&hurt.parts(&mut engine)),
        without(&parts, crc),
        "{name}"
    );

    // Repaired: its groups whole again. The next update drops the model, the
    // one after makes it anew.
    let repaired = whole.world.get(whole.handle).unwrap().equipped.clone();
    hurt.world.get_mut(hurt.handle).unwrap().equipped = repaired;
    hurt.update(&mut engine);
    assert_eq!(names(&hurt.parts(&mut engine)), names(&parts));
}
