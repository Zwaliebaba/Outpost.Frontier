//! The 3D ship view (`ShipViewControl`, P6.8) on the original data in
//! `outdir/`: a ship archetype's mesh loaded with its companion's material
//! files (`LoadShip`), framed (`SetInstance`, the fixed distance 14), its
//! screen box from the Win3D camera (`Update`'s `ComputeScreenRect`), and
//! drawn through the engine's interface pass: the rig's three lights
//! linked, the depth cleared with `{0, 0, width - 1, height - 1}`, and the
//! instance's draws inside the box's viewport. Without the data the test
//! prints a notice and returns.

use std::fs;
use std::path::{Path, PathBuf};

use game_app::neuronet::ship_view::{self, ShipViewControl, ShipViewInit};
use game_app::ship_damage::ShipDamage;
use game_sim::data::config::{DataConfig, GameData};
use game_sim::protocol::records::CollisionGroup;
use neuron_client::engine::{Engine, EngineConfig, FrameInput};
use neuron_client::render::appearance::Camera;
use neuron_client::render::ff::device::{ClearFlags, RecordingBackend};
use neuron_client::ui::tree::{ACTIVE, VISIBLE};
use neuron_client::window::DisplayMode;
use neuron_core::scene::InstanceId;
use neuron_core::vfs::Host;

fn outdir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../outdir")
}

/// The camera the engine's frame draws its empty scene with.
struct Viewer;

impl Camera for Viewer {
    fn position(&mut self) -> [f32; 3] {
        [0.0; 3]
    }
    fn orientation(&mut self) -> [f32; 9] {
        [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]
    }
    fn viewport(&mut self) -> [i32; 4] {
        [0, 0, 1023, 767]
    }
    fn half_fov_x_deg(&mut self) -> f32 {
        35.0
    }
    fn fov_y_deg(&mut self) -> f32 {
        50.0
    }
    fn z_near(&mut self) -> f32 {
        1.0
    }
    fn z_far(&mut self) -> f32 {
        10_000.0
    }
    fn aspect(&mut self) -> f32 {
        4.0 / 3.0
    }
    fn x_scale_over_near(&mut self) -> f64 {
        1.0
    }
    fn y_scale_over_near(&mut self) -> f64 {
        1.0
    }
    fn project(&mut self, _: [f32; 3], _: &mut [f32; 3]) -> i32 {
        0
    }
    fn unproject(&mut self, _: &mut [f32; 3], _: f32, _: f32) {}
    fn classify_sphere(&mut self, _: [f32; 3], _: f32) -> i32 {
        4
    }
    fn view_transform(&mut self) -> [f32; 12] {
        [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0]
    }
}

/// The first ship archetype of the data whose mesh file exists, with its
/// mesh and companion material paths.
fn a_ship(data: &GameData) -> Option<(u32, Vec<u8>, Vec<Vec<u8>>)> {
    let root = outdir().join("data");
    data.archetypes.ships.iter().find_map(|(&id, ship)| {
        let mesh = data.strings.get(ship.eq_obj.root.da_archetype).to_vec();
        let path = String::from_utf8_lossy(&mesh).replace('\\', "/");
        Host::new(root.clone())
            .locate(path.as_bytes())
            .ok()
            .flatten()?;
        let materials = ship
            .eq_obj
            .root
            .material_paths
            .iter()
            .map(|&(p, _)| data.strings.get(p).to_vec())
            .collect();
        Some((id, mesh, materials))
    })
}

#[test]
fn a_ship_is_framed_lit_and_drawn_in_its_screen_box() {
    let base = outdir();
    let (Ok(engine_ini), Ok(client_ini)) = (
        fs::read(base.join("NeuronComponents.ini")),
        fs::read(base.join("OutpostFrontier.ini")),
    ) else {
        println!("notice: outdir has no INI files: nothing to run");
        return;
    };
    let data_dir = base.join("data");
    if !data_dir.join("INTERFACE").is_dir() {
        println!("notice: outdir/data is missing: nothing to run");
        return;
    }
    let config =
        DataConfig::read(&Host::new(base.clone()), b"OutpostFrontier.ini").expect("the ini");
    let mut data = GameData::new();
    data.load(&Host::new(data_dir.clone()), &config, None);
    let (arch, mesh, materials) = a_ship(&data).expect("a ship with a mesh");

    let mode = DisplayMode {
        width: 1024,
        height: 768,
        fullscreen: false,
    };
    let mut config = EngineConfig::new(&data_dir, mode);
    config.engine_ini = Some(engine_ini);
    config.client_ini = Some(client_ini);
    let mut engine: Engine<RecordingBackend> =
        Engine::new(config, RecordingBackend::default()).expect("the engine");
    let ui = engine.ui_mut().expect("the engine's interface");
    game_app::neuronet::register(&mut ui.factory);
    let parent = ui.create_plain(None);
    let view = ship_view::create_ship_view_control(
        ui,
        parent,
        b"ShipView_Control",
        &ShipViewInit {
            offset: [0.0, 0.0, -1.0],
            view_size: [0.13, -0.147, 0.0],
            ..ShipViewInit::default()
        },
    )
    .expect("the view");
    for id in [parent, view] {
        ui.node_mut(id).expect("the node").flags |= ACTIVE | VISIBLE;
    }
    ui.with_widget(view, (), |w, ui| {
        let v = w
            .as_any_mut()
            .downcast_mut::<ShipViewControl>()
            .expect("the view");
        v.load_ship(ui, arch, &mesh, &materials, true, None);
    });
    {
        let v = ui.widget::<ShipViewControl>(view).expect("the view");
        assert!(v.ship.is_some(), "the mesh loaded");
        assert_eq!(v.distance, 14.0, "the fixed distance");
        let eye = v.eye.expect("the camera placed");
        assert!(eye.translation.x.is_finite() && eye.translation.z.is_finite());
    }
    ui.update_all(1.0 / 30.0);
    let rect = ui
        .widget::<ShipViewControl>(view)
        .expect("the view")
        .screen_rect;
    assert!(
        rect[0] > 0 && rect[1] > 0 && rect[2] > rect[0] && rect[3] > rect[1],
        "{rect:?}"
    );
    let before = engine.device().backend.draws.len();
    let clears = engine.device().backend.clears.len();
    let _ = engine.frame(
        FrameInput {
            ui_updated: true,
            ..FrameInput::idle(1.0 / 30.0)
        },
        &mut Viewer,
    );
    let device = engine.device();
    let depth = device.backend.clears[clears..]
        .iter()
        .find(|c| c.flags.0 == ClearFlags::DEPTH && c.rect.is_some())
        .expect("the view's depth clear");
    assert_eq!(
        depth.rect,
        Some([0, 0, rect[2] - rect[0] - 1, rect[3] - rect[1] - 1])
    );
    let in_box = device.backend.draws[before..]
        .iter()
        .filter(|d| {
            i64::from(d.viewport.x) == i64::from(rect[0])
                && i64::from(d.viewport.y) == i64::from(rect[1])
        })
        .count();
    assert!(in_box > 0, "the ship's draws in its box");
}

/// `LoadEquipment`'s models (D1143): Mission 1's ship (`ge_fighter`) with
/// its loadout (`msn_playerloadout`). Each external item on a hardpoint the
/// ship's summary has and whose good has an attachment gets its model,
/// joined into the ship's instance tree (`ConnectHardpoints` on its
/// `HP_child`, or a fixed joint), so the view's draw renders it with the
/// hull: more of the view's draws than the bare hull's. A second
/// `LoadEquipment` replaces the models; the ship's reset drops them.
#[test]
fn the_ship_views_items_hang_on_the_ships_hardpoints() {
    let base = outdir();
    let (Ok(engine_ini), Ok(client_ini)) = (
        fs::read(base.join("NeuronComponents.ini")),
        fs::read(base.join("OutpostFrontier.ini")),
    ) else {
        println!("notice: outdir has no INI files: nothing to run");
        return;
    };
    let data_dir = base.join("data");
    if !data_dir.join("INTERFACE").is_dir() {
        println!("notice: outdir/data is missing: nothing to run");
        return;
    }
    let config =
        DataConfig::read(&Host::new(base.clone()), b"OutpostFrontier.ini").expect("the ini");
    let mut data = GameData::new();
    data.load(&Host::new(data_dir.clone()), &config, None);
    let arch = neuron_core::id::create_id(b"ge_fighter");
    let ship = data.archetypes.ships.get(&arch).expect("Mission 1's ship");
    let mesh = data.strings.get(ship.eq_obj.root.da_archetype).to_vec();
    let materials: Vec<Vec<u8>> = ship
        .eq_obj
        .root
        .material_paths
        .iter()
        .map(|&(p, _)| data.strings.get(p).to_vec())
        .collect();
    let items: Vec<(u32, Option<Vec<u8>>)> = data
        .loadouts
        .get(neuron_core::id::create_id(b"msn_playerloadout"))
        .expect("Mission 1's loadout")
        .items
        .iter()
        .map(|d| {
            let item = game_app::base::equip_visuals::LoadoutItem::from_desc(d, &data);
            (item.arch_id, item.hardpoint)
        })
        .collect();
    let attachments = game_app::neuronet::ship_hardpoints::ship_attachments(&data);

    let mode = DisplayMode {
        width: 1024,
        height: 768,
        fullscreen: false,
    };
    let mut config = EngineConfig::new(&data_dir, mode);
    config.engine_ini = Some(engine_ini);
    config.client_ini = Some(client_ini);
    let mut engine: Engine<RecordingBackend> =
        Engine::new(config, RecordingBackend::default()).expect("the engine");
    let ui = engine.ui_mut().expect("the engine's interface");
    game_app::neuronet::register(&mut ui.factory);
    let parent = ui.create_plain(None);
    let view = ship_view::create_ship_view_control(
        ui,
        parent,
        b"ShipView_Control",
        &ShipViewInit {
            offset: [0.0, 0.0, -1.0],
            view_size: [0.13, -0.147, 0.0],
            ..ShipViewInit::default()
        },
    )
    .expect("the view");
    for id in [parent, view] {
        ui.node_mut(id).expect("the node").flags |= ACTIVE | VISIBLE;
    }
    ui.with_widget(view, (), |w, ui| {
        let v = w
            .as_any_mut()
            .downcast_mut::<ShipViewControl>()
            .expect("the view");
        v.load_ship(ui, arch, &mesh, &materials, true, None);
    });
    // The view's draws in a frame.
    let draws = |engine: &mut Engine<RecordingBackend>| {
        engine
            .ui_mut()
            .expect("the engine's interface")
            .update_all(1.0 / 30.0);
        let before = engine.device().backend.draws.len();
        let _ = engine.frame(
            FrameInput {
                ui_updated: true,
                ..FrameInput::idle(1.0 / 30.0)
            },
            &mut Viewer,
        );
        engine.device().backend.draws.len() - before
    };
    let bare = draws(&mut engine);
    let ui = engine.ui_mut().expect("the engine's interface");
    ui.with_widget(view, (), |w, ui| {
        let v = w
            .as_any_mut()
            .downcast_mut::<ShipViewControl>()
            .expect("the view");
        v.load_equipment_models(ui, &items, &attachments);
    });
    let scene = ui
        .mesh_loader
        .as_ref()
        .and_then(|l| l.scene_handle())
        .expect("the engine's scene");
    let (attached, expected, joined) = {
        let v = ui.widget::<ShipViewControl>(view).expect("the view");
        let visuals = v.visuals.as_ref().expect("the visuals");
        let root = v
            .ship
            .as_ref()
            .and_then(|s| s.engine_instance())
            .map(neuron_core::scene::InstanceId::from_index);
        let expected = items
            .iter()
            .filter(|(arch, hp)| {
                hp.as_deref()
                    .is_some_and(|h| visuals.summary.find_name(h).is_some())
                    && attachments.contains_key(arch)
            })
            .map(|(_, hp)| visuals.summary.find_name(hp.as_deref().unwrap_or_default()))
            .collect::<std::collections::BTreeSet<_>>()
            .len();
        let joined = visuals
            .models
            .iter()
            .flatten()
            .filter(|m| {
                let child = m
                    .engine_instance()
                    .map(neuron_core::scene::InstanceId::from_index);
                scene.with_scene(|s| s.instance_root(child)) == root
            })
            .count();
        (visuals.attached(), expected, joined)
    };
    println!(
        "{attached} of {} items attached, {joined} joined",
        items.len()
    );
    // The rest are not the port's misses: `AttachAll` passes over the
    // internal items (6: the cargo bay and the internal equipment), and
    // `Attach` over the hardpoint items without a good (8: the lights and
    // contrails, which `find_by_archetype` does not find).
    let internal = items.iter().filter(|(_, hp)| hp.is_none()).count();
    let no_good = items
        .iter()
        .filter(|(arch, hp)| hp.is_some() && data.goods.find_by_archetype(*arch).is_none())
        .count();
    assert_eq!(
        (internal, no_good, attached),
        (6, 8, 4),
        "internal, without a good, attached"
    );
    assert!(expected > 0, "the loadout has items the ship shows");
    assert_eq!(attached, expected, "one model per shown hardpoint");
    assert_eq!(joined, attached, "each model in the ship's tree");
    let equipped = draws(&mut engine);
    assert!(
        equipped > bare,
        "the items draw with the hull: {equipped} draws against {bare}"
    );
    let ui = engine.ui_mut().expect("the engine's interface");
    ui.with_widget(view, (), |w, _| {
        let v = w
            .as_any_mut()
            .downcast_mut::<ShipViewControl>()
            .expect("the view");
        v.reset_instance();
        assert!(v.visuals.is_none(), "the reset drops the models");
    });
}

/// `LoadShip` with the player's ship's damage
/// (`GfShipApplyCollisionDamage`): ge_fighter with its port wing's group
/// destroyed loses the `port_wing_lod1` part and gets
/// `cv_dmg_port_wing01_cap`, joined to the ship's tree at `DpPort_Wing`;
/// undamaged, the wing stays and no cap is made.
#[test]
fn a_destroyed_group_s_part_gives_way_to_its_damage_mesh() {
    let base = outdir();
    let (Ok(engine_ini), Ok(client_ini)) = (
        fs::read(base.join("NeuronComponents.ini")),
        fs::read(base.join("OutpostFrontier.ini")),
    ) else {
        println!("notice: outdir has no INI files: nothing to run");
        return;
    };
    let data_dir = base.join("data");
    if !data_dir.join("INTERFACE").is_dir() {
        println!("notice: outdir/data is missing: nothing to run");
        return;
    }
    let config =
        DataConfig::read(&Host::new(base.clone()), b"OutpostFrontier.ini").expect("the ini");
    let mut data = GameData::new();
    data.load(&Host::new(data_dir.clone()), &config, None);
    let arch = neuron_core::id::create_id(b"ge_fighter");
    let ship = data.archetypes.ships.get(&arch).expect("Mission 1's ship");
    let mesh = data.strings.get(ship.eq_obj.root.da_archetype).to_vec();
    let materials: Vec<Vec<u8>> = ship
        .eq_obj
        .root
        .material_paths
        .iter()
        .map(|&(p, _)| data.strings.get(p).to_vec())
        .collect();
    let groups: Vec<CollisionGroup> = ship
        .eq_obj
        .collision_groups
        .iter()
        .map(|g| CollisionGroup {
            id: g.id,
            health: if data.strings.get(g.obj) == b"port_wing_lod1" {
                0.0
            } else {
                0.5
            },
        })
        .collect();
    let damage = ShipDamage::of(&data, arch, &groups);
    assert_eq!(damage.groups.len(), 1, "{damage:#?}");
    assert_eq!(damage.groups[0].obj, b"port_wing_lod1");
    assert_eq!(damage.groups[0].parts.len(), 1);
    assert_eq!(damage.groups[0].parts[0].hardpoint, b"DpPort_Wing");

    let mode = DisplayMode {
        width: 1024,
        height: 768,
        fullscreen: false,
    };
    let mut config = EngineConfig::new(&data_dir, mode);
    config.engine_ini = Some(engine_ini);
    config.client_ini = Some(client_ini);
    let mut engine: Engine<RecordingBackend> =
        Engine::new(config, RecordingBackend::default()).expect("the engine");
    let ui = engine.ui_mut().expect("the engine's interface");
    game_app::neuronet::register(&mut ui.factory);
    let parent = ui.create_plain(None);
    let view = ship_view::create_ship_view_control(
        ui,
        parent,
        b"ShipView_Control",
        &ShipViewInit {
            offset: [0.0, 0.0, -1.0],
            view_size: [0.13, -0.147, 0.0],
            ..ShipViewInit::default()
        },
    )
    .expect("the view");
    // The part names of the ship's tree, and the damage mesh's distance
    // from the hardpoint it hangs on.
    let look = |ui: &mut neuron_client::ui::tree::Ui, damaged: bool| {
        ui.with_widget(view, (false, usize::MAX, None::<bool>), |w, ui| {
            let v = w
                .as_any_mut()
                .downcast_mut::<ShipViewControl>()
                .expect("the view");
            v.load_ship(
                ui,
                arch,
                &mesh,
                &materials,
                true,
                damaged.then_some(&damage),
            );
            let root = v
                .ship
                .as_ref()
                .and_then(|s| s.engine_instance())
                .map(InstanceId::from_index);
            let child = v
                .damage_parts
                .first()
                .and_then(|m| m.engine_instance())
                .map(InstanceId::from_index);
            let scene = ui
                .mesh_loader
                .as_ref()
                .and_then(|l| l.scene_handle())
                .expect("the scene");
            let has_wing = scene
                .with_scene(|e| e.find_first_name(root, b"port_wing_lod1"))
                .is_some();
            let joined = child.map(|c| scene.with_scene(|e| e.instance_root(Some(c))) == root);
            (has_wing, v.damage_parts.len(), joined)
        })
    };
    let (wing, parts, _) = look(ui, false);
    assert!(wing && parts == 0, "undamaged: the wing and no damage mesh");
    let (wing, parts, joined) = look(ui, true);
    assert!(!wing, "the destroyed group's part is gone");
    assert_eq!(parts, 1, "the damage mesh is kept");
    assert_eq!(joined, Some(true), "the cap joined the ship's tree");
}
