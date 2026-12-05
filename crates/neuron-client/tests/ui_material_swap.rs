//! The interface's material swap over the engine on the original data
//! (`outdir/`): the vendors' video screen (`MV_videoscreen.3db`) loads
//! its material library as a group (`MiscUtilLoadMaterialLibrary`), its
//! material `MV_vidmaterial` has a string `Dt_name`, and a texture of the
//! mission vendor's library (`MissionVendor.txm`) is loaded and set in
//! its place, then the original put back (`FSwappedMaterial`). Without
//! the data the test prints a notice and returns.

use std::fs;
use std::path::{Path, PathBuf};

use neuron_client::engine::{Engine, EngineConfig};
use neuron_client::render::ff::device::RecordingBackend;
use neuron_client::ui::control::DtName;
use neuron_client::window::DisplayMode;

fn outdir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../outdir")
}

const SCREEN: &[u8] = b"Interface\\NeuroNet\\MissionVendor\\MV_videoscreen.3db";
const TEXTURES: &[u8] = b"Interface\\NeuroNet\\MissionVendor\\MissionVendor.txm";
const MATERIAL: &[u8] = b"MV_vidmaterial";

#[test]
fn the_video_screens_texture_is_swapped_and_put_back() {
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
    let loader = engine
        .ui_mut()
        .and_then(|ui| ui.mesh_loader.as_deref_mut())
        .expect("the interface's mesh loader");

    assert_eq!(
        loader.material_texture_name(MATERIAL),
        None,
        "not loaded yet"
    );
    let group = loader.load_material_group(SCREEN);
    assert!(group > 0, "the screen's group, {group}");
    let Some(DtName::Text(Some(original))) = loader.material_texture_name(MATERIAL) else {
        panic!("MV_vidmaterial has a string Dt_name");
    };
    // The prefix is compared without case.
    assert!(loader.material_texture_name(b"mv_VIDmat").is_some());

    let record = loader.load_swap_texture(b"MIS_assassinate", TEXTURES);
    assert!(record.is_some(), "the offer's texture is in the library");
    assert_eq!(
        loader.set_material_texture_name(MATERIAL, Some(b"MIS_assassinate")),
        Some(true)
    );
    assert_eq!(
        loader.material_texture_name(MATERIAL),
        Some(DtName::Text(Some(b"MIS_assassinate".to_vec())))
    );
    assert_eq!(
        loader.set_material_texture_name(MATERIAL, Some(&original)),
        Some(true)
    );
    assert_eq!(
        loader.material_texture_name(MATERIAL),
        Some(DtName::Text(Some(original)))
    );
    loader.release_texture_record(record.unwrap());
    assert_eq!(
        loader.set_material_texture_name(b"NoSuchMaterial", None),
        None
    );
    loader.delete_material_group(group);
}
