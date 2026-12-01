//! The interface's mesh loader over the engine on the original data
//! (`outdir/`): a preloaded mesh (`Win3DModelCachePreload`) is bound
//! again while the render side is borrowed, as a widget's draw binds it
//! inside the engine's interface pass (`HUD_ContactList`'s row icons).
//! Without the data the test prints a notice and returns.

use std::fs;
use std::path::{Path, PathBuf};

use neuron_client::engine::{Engine, EngineConfig};
use neuron_client::render::ff::device::RecordingBackend;
use neuron_client::window::DisplayMode;

fn outdir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../outdir")
}

/// A contact list icon (`HUD_ContactList`'s first).
const ICON: &[u8] = b"interface\\HUD\\HUD_contactship.3db";

#[test]
fn a_preloaded_mesh_binds_while_the_render_side_is_borrowed() {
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
    let mut loader = engine
        .ui_mut()
        .and_then(|ui| ui.mesh_loader.take())
        .expect("the interface's mesh loader");
    assert!(loader.preload(ICON, b""), "the icon's archetype is made");
    assert!(loader.preload(ICON, b""), "and found again");
    // The interface's draw holds the render side; the bind finds the
    // cached archetype and does not borrow it.
    let side = engine.render();
    let mesh = loader.load(ICON, b"");
    drop(side);
    assert!(mesh.is_some(), "the icon is bound");
}
