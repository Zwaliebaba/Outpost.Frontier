//! The HUD's contact list drawn through the engine's interface pass
//! (`Engine::frame`, `Win3DDrawAll` inside the render pass) on the
//! original data (`outdir/`): a row's draw binds its icon's mesh while the
//! engine holds its render side, which the icons' preload in `Create`
//! (`Win3DModelCachePreload`) makes a bind of a cached archetype. Without
//! the data the test prints a notice and returns.

use std::fs;
use std::path::{Path, PathBuf};

use game_app::hud::contact_list::rebuild::ContactEntry;
use game_app::hud::contact_list::{self, HudContactList, ICON_PATHS};
use neuron_client::engine::{Engine, EngineConfig, FrameInput};
use neuron_client::render::appearance::Camera;
use neuron_client::render::ff::device::RecordingBackend;
use neuron_client::ui::tree::{ACTIVE, Property, VISIBLE};
use neuron_client::window::DisplayMode;
use neuron_core::ini::IniReader;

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

#[test]
fn the_contact_lists_row_icons_bind_inside_the_engines_interface_pass() {
    let base = outdir();
    let (Ok(engine_ini), Ok(client_ini)) = (
        fs::read(base.join("NeuronComponents.ini")),
        fs::read(base.join("OutpostFrontier.ini")),
    ) else {
        println!("notice: outdir has no INI files: nothing to run");
        return;
    };
    let data = base.join("data");
    if !data.join("INTERFACE").is_dir() {
        println!("notice: outdir/data is missing: nothing to run");
        return;
    }
    let mode = DisplayMode {
        width: 1024,
        height: 768,
        fullscreen: false,
    };
    let mut config = EngineConfig::new(&data, mode);
    config.engine_ini = Some(engine_ini);
    config.client_ini = Some(client_ini);
    let mut engine: Engine<RecordingBackend> =
        Engine::new(config, RecordingBackend::default()).expect("the engine");
    let ui = engine.ui_mut().expect("the engine's interface");
    let item = contact_list::create(&mut IniReader::new(), ui).expect("HUD_ContactList");
    let window = item.window().expect("its window");
    // A waypoint row (kind 3, no object), shown and drawn this frame.
    {
        let list = ui.widget_mut::<HudContactList>(window).expect("the list");
        list.entries = vec![ContactEntry {
            kind: 3,
            ..ContactEntry::default()
        }];
        list.rebuilt = true;
        list.drawn = true;
    }
    ui.node_mut(window).expect("the window").flags |= ACTIVE | VISIBLE;
    // The engine's frame: the interface drawn inside the render pass.
    let _ = engine.frame(
        FrameInput {
            ui_updated: true,
            ..FrameInput::idle(1.0 / 30.0)
        },
        &mut Viewer,
    );
    let ui = engine.ui_mut().expect("the engine's interface");
    let icon = ui
        .find_by_name(b"ContactListIcon0")
        .expect("the first row's icon");
    let mut path = Vec::new();
    ui.property(icon, Property::GetMeshPath(&mut path, 0x100));
    let end = path.iter().position(|&b| b == 0).unwrap_or(path.len());
    assert_eq!(
        &path[..end],
        ICON_PATHS[3],
        "the row's icon was bound in the draw"
    );
}
