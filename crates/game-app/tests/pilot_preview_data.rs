//! The new character's pilot on the creation page, on the original data
//! (`outdir/`, decision O15; P6.1, D1313): the page's window asks for the
//! first pilot's body, the client makes it with its scripts looping, the
//! window frames it between its corners on the screen and draws it once it
//! shows, and the body goes with the window.
//!
//! Without the data it prints a notice.

use std::fs;
use std::path::{Path, PathBuf};

use game_app::cameras::StillCamera;
use game_app::client::Interface;
use game_app::hud::comm::PortraitBodies;
use game_app::intro::char_create::{NewCharacter, enter_create_page, make_page};
use game_app::intro::pilot_preview::{NAME, PilotLook, UiWinDeform, serve};
use game_sim::data::config::{DataConfig, GameData};
use neuron_client::engine::{DeformableId, Engine, EngineConfig, FrameInput};
use neuron_client::render::ff::device::RecordingBackend;
use neuron_client::ui::services::UiServices;
use neuron_client::window::DisplayMode;
use neuron_core::vfs::Host;

fn outdir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../outdir")
}

struct DataFiles;

impl UiServices for DataFiles {
    fn data_file(&mut self, path: &[u8]) -> Option<Vec<u8>> {
        let path: Vec<u8> = path
            .iter()
            .map(|&b| if b == b'\\' { b'/' } else { b })
            .collect();
        let found = Host::new(outdir().join("data")).locate(&path).ok()??;
        fs::read(found.path).ok()
    }
}

struct Page {
    engine: Engine<RecordingBackend>,
    data: GameData,
    bodies: PortraitBodies,
    made: Option<DeformableId>,
}

impl Page {
    fn serve(&mut self, dt: f32) {
        let Page {
            engine,
            data,
            bodies,
            made,
        } = self;
        Interface::with_ui_sound_and_instances(engine, &mut |ui, _, instances| {
            serve(ui, instances.unwrap(), Some(data), bodies, made, dt);
        });
    }

    /// A frame; the draws whose viewport is `rect`.
    fn draws(&mut self, rect: [i32; 4]) -> usize {
        let before = self.engine.device().backend.draws.len();
        let mut camera = StillCamera::new((1024, 768));
        let report = self.engine.frame(FrameInput::idle(1.0 / 30.0), &mut camera);
        assert_eq!(report.deformables, 0, "not the scene's");
        let device = self.engine.device();
        let draws = device.backend.draws[before..].iter();
        let [left, top, ..] = rect.map(i32::cast_unsigned);
        draws
            .filter(|d| (d.viewport.x, d.viewport.y) == (left, top))
            .count()
    }
}

#[test]
fn the_first_pilot_stands_on_the_creation_page() {
    let base = outdir();
    let (Ok(engine_ini), Ok(client_ini)) = (
        fs::read(base.join("NeuronComponents.ini")),
        fs::read(base.join("OutpostFrontier.ini")),
    ) else {
        println!("notice: outdir has no INI files: nothing to run");
        return;
    };
    let config = DataConfig::read(&Host::new(base.clone()), b"OutpostFrontier.ini").unwrap();
    let mut data = GameData::new();
    data.load(&Host::new(base.join("data")), &config, None);
    let faction = data.new_char.factions.values().next().expect("a faction");
    let pilot = &data.new_char.pilots[faction.pilots.first().expect("a pilot")];
    let look = PilotLook {
        body: pilot.body.clone(),
        anims: pilot.body_anims.clone(),
    };
    assert!(!look.body.is_empty() && !look.anims.is_empty(), "{look:?}");

    let mode = DisplayMode {
        width: 1024,
        height: 768,
        fullscreen: false,
    };
    let mut config = EngineConfig::new(base.join("data"), mode);
    config.engine_ini = Some(engine_ini);
    config.client_ini = Some(client_ini);
    let engine: Engine<RecordingBackend> =
        Engine::new(config, RecordingBackend::default()).expect("the engine");
    let mut page = Page {
        engine,
        data,
        bodies: PortraitBodies::default(),
        made: None,
    };
    // No page: nothing.
    page.serve(0.1);
    assert_eq!(page.made, None);

    let ui = page.engine.ui_mut().expect("the UI manager");
    ui.services = Box::new(DataFiles);
    game_app::neuronet::register(&mut ui.factory);
    let id = make_page(ui);
    let pick = NewCharacter {
        look: Some(look.clone()),
        ..NewCharacter::default()
    };
    assert!(enter_create_page(ui, id, pick));
    page.serve(0.1);
    let body = page.made.expect("the body");
    let kept = page.bodies.bodies.iter().find(|b| b.body == body).unwrap();
    let looping = kept.anims.iter().flatten().count();
    assert_eq!(looping, look.anims.len().min(4), "its scripts loop");

    let ui = page.engine.ui_mut().unwrap();
    let window = ui.find_by_name(NAME).expect("BaseCostume");
    let costume = ui.widget::<UiWinDeform>(window).unwrap();
    assert_eq!(costume.body, Some(body));
    let camera = costume.camera().expect("placed");
    let rect = camera.viewport;
    assert!(rect[0] > 0 && rect[1] >= 0, "{rect:?}");
    assert!(rect[2] > rect[0] && rect[3] > rect[1], "{rect:?}");
    // The same scale as the page: the half angle is the viewport's share.
    let width = |v: [i32; 4]| f64::from(v[2] - v[0]);
    let share = width(rect) / width(ui.camera.viewport);
    let expected = f64::from(ui.camera.half_fov_x_deg) * share;
    assert!((f64::from(camera.half_fov_x_deg) - expected).abs() < 0.001);
    println!("{rect:?}, half angle {}", camera.half_fov_x_deg);

    // Hidden until the page has slid in; then drawn there.
    assert_eq!(page.draws(rect), 0);
    let mut drawn = 0;
    for _ in 0..60 {
        page.serve(1.0 / 30.0);
        drawn = page.draws(rect);
    }
    assert!(drawn > 0, "the body's parts");

    let ui = page.engine.ui_mut().unwrap();
    ui.delete_tree(id);
    page.serve(0.1);
    assert_eq!(page.made, None);
    assert!(page.bodies.bodies.is_empty());
    assert!(page.bodies.character_info.is_loaded(), "the scripts stay");
}
