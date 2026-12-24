//! The HUD's contact list drawn through the engine's interface pass
//! (`Engine::frame`, `Win3DDrawAll` inside the render pass) on the
//! original data (`outdir/`): a row's draw binds its icon's mesh while the
//! engine holds its render side, which the icons' preload in `Create`
//! (`Win3DModelCachePreload`) makes a bind of a cached archetype. The
//! inventory's hold bar is drawn the same way, and what the recorded draws
//! leave of it on the screen is read off them. Without the data the tests
//! print a notice and return.

use std::fs;
use std::path::{Path, PathBuf};

use game_app::hud::contact_list::rebuild::ContactEntry;
use game_app::hud::contact_list::{self, HudContactList, ICON_PATHS};
use neuron_client::engine::{Engine, EngineConfig, FrameInput};
use neuron_client::render::appearance::Camera;
use neuron_client::render::ff::device::{DrawPacket, RecordingBackend, VertexData};
use neuron_client::render::ff::state::Compare;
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

/// The hold's bar cells as a frame leaves them on the screen, from the left:
/// the bar's draws (its meshes of ten cells and its masks) taken from the
/// recorded packets at the place `at`, each cell's centre run through the
/// depth test the packets carry; the colour of the last mesh that drew it.
fn bar_cells(draws: &[DrawPacket], at: [f32; 2]) -> Vec<[u8; 3]> {
    // The clip depth of a point of the packet's own space.
    let depth = |d: &DrawPacket, p: [f32; 3]| {
        let mut v = [p[0], p[1], p[2], 1.0];
        for m in [
            &d.constants.world,
            &d.constants.view,
            &d.constants.projection,
        ] {
            v = [0, 1, 2, 3].map(|c| (0..4).map(|r| v[r] * m[r * 4 + c]).sum());
        }
        v[2] / v[3]
    };
    let near = |a: f32, b: f32| (a - b).abs() < 1.0e-4;
    // `cargofull.3db`'s bounds: ten cells side by side, at z -0.00005.
    let (left, right, cell_z) = (-0.060_166_f32, 0.060_394_f32, -0.000_05_f32);
    let width = (right - left) / 10.0;
    let mut cells = vec![([0u8; 3], 1.0f32); 10];
    for d in draws {
        let w = &d.constants.world;
        // A text's quad is in the screen's space; its matrix is a leftover.
        if d.constants.pretransformed || !near(w[12], at[0]) || !near(w[13], at[1]) {
            continue;
        }
        for (i, (colour, z_buffer)) in (0u8..).zip(cells.iter_mut()) {
            let x = left + width * (f32::from(i) + 0.5);
            let (z, paint) = match &d.vertices {
                VertexData::Bytes(bytes) => {
                    let stride = usize::try_from(d.stride).unwrap();
                    let word =
                        |v: &[u8], at: usize| f32::from_le_bytes(v[at..at + 4].try_into().unwrap());
                    let xs = || bytes.chunks_exact(stride).map(|v| word(v, 0));
                    let (lo, hi) = (xs().fold(f32::MAX, f32::min), xs().fold(f32::MIN, f32::max));
                    if x < lo || x > hi {
                        continue;
                    }
                    (word(bytes, 8), None)
                }
                VertexData::Buffer { .. } => {
                    let material = d.constants.lighting.as_ref().map(|l| l.material.0);
                    let [r, g, b, ..] = material.expect("a lit mesh");
                    let byte = |w: u32| (f32::from_bits(w) * 255.0).round() as u8;
                    (cell_z, Some([byte(r), byte(g), byte(b)]))
                }
            };
            let z = depth(d, [x, 0.0, z]);
            let writes = match d.key.depth {
                None => false,
                Some((Compare::Always, writes)) => writes,
                Some((Compare::LessEqual, _)) if z > *z_buffer => continue,
                Some((Compare::LessEqual, writes)) => writes,
                other => panic!("the bar's depth state {other:?}"),
            };
            if writes {
                *z_buffer = z;
            }
            if let Some(paint) = paint {
                *colour = paint;
            }
        }
    }
    cells.into_iter().map(|(colour, _)| colour).collect()
}

/// PT148: the hold's bar of a character loaded in a base, ten units of
/// water in a hold of 25, drawn by the engine: four of the ten cells blue,
/// the rest grey, and with the mouse on the water the four yellow. The
/// character's record names the cargo bay (`BAY`), which the equipment
/// messages leave out: taken for a mount, the water filled no hold.
#[test]
fn a_loaded_characters_hold_shows_on_its_bar() {
    use game_app::neuronet::inventory::{self, NnInventory};
    use game_app::neuronet::panel_sources::{PanelFrame, PanelSources};
    use game_app::receiver::PlayerState;
    use game_sim::data::config::{DataConfig, GameData};
    use game_sim::protocol::records::EquipRecord;
    use neuron_core::id::create_id;
    use neuron_core::math::Vector;
    use neuron_core::vfs::Host;

    const USED: [u8; 3] = [127, 189, 210];
    const FREE: [u8; 3] = [139, 140, 144];
    const SELECTED: [u8; 3] = [240, 226, 84];

    let base = outdir();
    let Some(config) = DataConfig::read(&Host::new(&base), b"OutpostFrontier.ini") else {
        println!("notice: outdir has no INI files: nothing to run");
        return;
    };
    let source = Host::new(base.join("data"));
    let mut data = GameData::new();
    data.load(&source, &config, None);

    // The player as the character's record leaves it (`select_character`).
    let ship = create_id(b"he_fighter");
    let hold = data.archetypes.ships[&ship].hold_size;
    assert_eq!(hold, 25.0, "the ship's hold");
    let mut player = PlayerState {
        ship_arch: ship,
        ..PlayerState::default()
    };
    player.sync_equipment(vec![EquipRecord {
        count: 10,
        health: 1.0,
        arch_id: create_id(b"commodity_water"),
        id: 1,
        hardpoint: b"BAY\0".to_vec(),
        ..EquipRecord::default()
    }]);
    let mut inputs = game_app::neuronet::PanelInputs::default();
    PanelSources::default().fill(
        &PanelFrame {
            data: Some(&data),
            source: Some(&source),
            cli: None,
            server: 1,
            player: Some(&player),
            story_star: None,
            base_id: create_id(b"he01_01_Base"),
            base_loads: 1,
            market: None,
            space_system: 0,
            player_position: None,
            ship_model: None,
            single_player: true,
            vibes: None,
            player_vibe: -1,
            player_base: 0,
            player_pose: None,
            route_positions: &[],
        },
        &mut inputs,
    );
    // The commodity filter, whose first row is the water.
    inputs.inventory.last_mode = 4;

    let mode = DisplayMode {
        width: 1024,
        height: 768,
        fullscreen: false,
    };
    let mut config = EngineConfig::new(base.join("data"), mode);
    config.engine_ini = Some(fs::read(base.join("NeuronComponents.ini")).expect("the engine's"));
    config.client_ini = Some(fs::read(base.join("OutpostFrontier.ini")).expect("the client's"));
    let mut engine: Engine<RecordingBackend> =
        Engine::new(config, RecordingBackend::default()).expect("the engine");
    let ui = engine.ui_mut().expect("the engine's interface");
    game_app::neuronet::register(&mut ui.factory);
    let mut bar = None;
    game_app::neuronet::main_button::system_init(ui, &mut bar, true, true);
    let id = inventory::open_own(ui, bar.expect("the bar"), &inputs.inventory).expect("the window");
    inventory::open_window(ui, id);
    // The window by itself, a unit in front of the interface's camera.
    ui.reparent(id, None);
    ui.set_position(id, Vector::new(0.0, 0.0, -1.0));
    let frame = |engine: &mut Engine<RecordingBackend>, hover: i32| {
        let ui = engine.ui_mut().expect("the engine's interface");
        ui.with_widget(id, (), |w, ui| w.update(ui, id));
        let window = ui.widget_mut::<NnInventory>(id).expect("the window");
        window.hover_index = hover;
        ui.with_widget(id, (), |w, ui| w.update(ui, id));
        let window = ui.widget::<NnInventory>(id).expect("the window");
        let full = window.cargo_bars[1].expect("the full bar");
        let at = ui.win_control(full).expect("the full bar").offset;
        let before = engine.device().backend.draws.len();
        let _ = engine.frame(
            FrameInput {
                ui_updated: true,
                ..FrameInput::idle(1.0 / 30.0)
            },
            &mut Viewer,
        );
        bar_cells(&engine.device().backend.draws[before..], [at.x, at.y])
    };
    let cells = frame(&mut engine, -1);
    assert_eq!(cells[..4], [USED; 4], "{cells:?}");
    assert_eq!(cells[4..], [FREE; 6], "{cells:?}");
    let cells = frame(&mut engine, 0);
    assert_eq!(cells[..4], [SELECTED; 4], "{cells:?}");
    assert_eq!(cells[4..], [FREE; 6], "{cells:?}");
}
