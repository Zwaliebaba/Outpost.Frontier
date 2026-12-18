//! The comm's talking head on the original data (`outdir/`, decision O15;
//! P6.8, D1115): `Appearance`'s animations of a voice profile's scripts on
//! a body (`FCharacterInfoDb::AcquireScriptByName`, the two `Play` passes
//! with the warm-up between them).
//!
//! - `a_voice_s_idle_script_loops_on_the_body`: the mission voices' body
//!   idle (`SC_MLBODY_CHRB_IDLE_SMALL_000LV_XA_07`) plays from the costumes'
//!   animation files with the head motion
//!   (`SC_MLHEAD_MOTION_WALLA_CASL_000LV_XA_%`, a name the files have as
//!   written), both looping in the body's first two slots after the
//!   warm-up's stop; a name the database does not have is not played; the
//!   frame's advance walks them.
//!
//! Without the data it prints a notice.

use std::fs;
use std::path::{Path, PathBuf};

use game_app::engine_instance::InstanceEngine;
use game_app::hud::comm::{
    CommCostume, PortraitBodies, PortraitBody, advance_portrait_body, animate_portrait_body,
};
use game_sim::data::config::{DataConfig, GameData};
use neuron_client::engine::{Engine, EngineConfig};
use neuron_client::render::ff::device::RecordingBackend;
use neuron_client::window::DisplayMode;
use neuron_core::vfs::Host;

fn outdir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../outdir")
}

#[test]
fn a_voice_s_idle_script_loops_on_the_body() {
    let base = outdir();
    let (Ok(engine_ini), Ok(client_ini)) = (
        fs::read(base.join("NeuronComponents.ini")),
        fs::read(base.join("OutpostFrontier.ini")),
    ) else {
        println!("notice: outdir has no INI files: nothing to run");
        return;
    };
    let data_dir = base.join("data");
    let Some(config) = DataConfig::read(&Host::new(base.clone()), b"OutpostFrontier.ini") else {
        println!("notice: outdir has no client INI: nothing to run");
        return;
    };
    let mut data = GameData::new();
    data.load(&Host::new(data_dir.clone()), &config, None);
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
    let meshes = [
        Some(b"CHARACTERS\\BODIES\\br_bartender_body.dfm".to_vec()),
        None,
        None,
        None,
    ];
    let body = InstanceEngine::create_character(&mut engine, &meshes, false)
        .expect("the body")
        .id;
    let mut portraits = PortraitBodies::default();
    portraits.bodies.push(PortraitBody {
        costume: CommCostume::default(),
        body,
        anims: [None; 4],
    });
    portraits
        .character_info
        .load(&data.costumes.animation_names, &mut engine);
    let scripts = [
        b"SC_MLBODY_CHRB_IDLE_SMALL_000LV_XA_07".to_vec(),
        b"SC_MLHEAD_MOTION_WALLA_CASL_000LV_XA_%".to_vec(),
    ];
    animate_portrait_body(&mut engine, &mut portraits, body, &scripts);
    let anims = portraits.bodies[0].anims;
    assert!(
        anims[0].is_some() && anims[1].is_some(),
        "the body idle and the head motion loop in the first two slots: {anims:?}"
    );
    assert_eq!(anims[2], None);
    // The first pass's were stopped; one of the second pass's is on the
    // body's list.
    assert_eq!(
        InstanceEngine::character_list_count(&mut engine, body),
        Some(1),
        "the looping body idle on the list"
    );
    // A name the database does not have is not played.
    let mut other = portraits.clone();
    other.bodies[0].anims = [None; 4];
    animate_portrait_body(&mut engine, &mut other, body, &[b"NO_SUCH_SCRIPT".to_vec()]);
    assert_eq!(other.bodies[0].anims, [None; 4]);
    // The window's tick walks it; the looping idle stays.
    advance_portrait_body(&mut engine, &mut portraits, body, 0.2);
    assert!(portraits.bodies[0].anims[0].is_some());
}
