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
use game_sim::data::config::{DataConfig, GameData};
use neuron_client::engine::{Engine, EngineConfig, FrameInput};
use neuron_client::render::appearance::Camera;
use neuron_client::render::ff::device::{ClearFlags, RecordingBackend};
use neuron_client::ui::tree::{ACTIVE, VISIBLE};
use neuron_client::window::DisplayMode;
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
        v.load_ship(ui, arch, &mesh, &materials, true);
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
