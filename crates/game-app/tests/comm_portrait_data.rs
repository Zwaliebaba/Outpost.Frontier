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
//! - `a_costume_s_neuralnet_hangs_on_the_portrait_s_head`: a body made
//!   for a talking head (`FindOrCreate`) with a costume's accessory: the
//!   neuralnet's mesh joined to the head's `hp_eyewear` in the root bone's
//!   tree; an accessory id no description has gets an empty holder.
//!
//! Without the data it prints a notice.

use std::fs;
use std::path::{Path, PathBuf};

use game_app::engine_instance::InstanceEngine;
use game_app::hud::comm::{
    CommCostume, PortraitAccessory, PortraitBodies, PortraitBody, advance_portrait_body,
    animate_portrait_body, make_portrait_body,
};
use game_sim::data::config::{DataConfig, GameData};
use game_sim::data::costume::nickname_id;
use neuron_client::engine::{Engine, EngineConfig};
use neuron_client::render::ff::device::RecordingBackend;
use neuron_client::window::DisplayMode;
use neuron_core::vfs::Host;

fn outdir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../outdir")
}

fn setup() -> Option<(GameData, Engine<RecordingBackend>)> {
    let base = outdir();
    let (Ok(engine_ini), Ok(client_ini)) = (
        fs::read(base.join("NeuronComponents.ini")),
        fs::read(base.join("OutpostFrontier.ini")),
    ) else {
        println!("notice: outdir has no INI files: nothing to run");
        return None;
    };
    let data_dir = base.join("data");
    let Some(config) = DataConfig::read(&Host::new(base.clone()), b"OutpostFrontier.ini") else {
        println!("notice: outdir has no client INI: nothing to run");
        return None;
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
    let engine: Engine<RecordingBackend> =
        Engine::new(config, RecordingBackend::default()).expect("the engine");
    Some((data, engine))
}

#[test]
fn a_voice_s_idle_script_loops_on_the_body() {
    let Some((data, mut engine)) = setup() else {
        return;
    };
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
        accessories: Vec::new(),
    });
    portraits
        .character_info
        .load(&data.costumes.animation_names, &mut |file| {
            engine.load_animations(file).ok()
        });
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

#[test]
fn a_costume_s_neuralnet_hangs_on_the_portrait_s_head() {
    let Some((data, mut engine)) = setup() else {
        return;
    };
    // `mbases.ini`'s he0102_bounty_001_f: head, body, hands and
    // prop_neuralnet_B on `hp_eyewear`, plus an id no description has.
    let id = nickname_id;
    let costume = CommCostume {
        parts: [
            id(b"sh_female2_head_gen"),
            id(b"pl_female2_journeyman_body"),
            id(b"benchmark_female_hand_left"),
            id(b"benchmark_female_hand_right"),
        ],
        accessories: vec![id(b"prop_neuralnet_B"), 0x1234_5678],
    };
    let made = make_portrait_body(&mut engine, &data, &costume).expect("the body");
    assert_eq!(made.accessories.len(), 2, "one holder per accessory");
    let neuralnet = &made.accessories[0];
    assert!(
        neuralnet.instance.is_some(),
        "the neuralnet's mesh is loaded"
    );
    assert!(neuralnet.connected, "joined to the head's hp_eyewear");
    assert_eq!(made.accessories[1], PortraitAccessory::default());
    // Joined, it is in the root bone's tree, which the body's draw hands
    // to the render manager: the tree's hardpoints gain the neuralnet's,
    // and it sits on the head's hardpoint.
    let root = InstanceEngine::character_root(&engine, made.body);
    let alone = {
        let bare = CommCostume {
            accessories: Vec::new(),
            ..costume.clone()
        };
        let other = make_portrait_body(&mut engine, &data, &bare).expect("the bare body");
        let root = InstanceEngine::character_root(&engine, other.body);
        InstanceEngine::hardpoints(&mut engine, root).entries.len()
    };
    let summary = InstanceEngine::hardpoints(&mut engine, root);
    assert!(
        summary.entries.len() > alone,
        "the neuralnet's hardpoints join the body's tree: {} against {alone}",
        summary.entries.len()
    );
    let eyewear = summary
        .entries
        .iter()
        .find(|e| e.name.eq_ignore_ascii_case(b"hp_eyewear"))
        .and_then(|e| e.instance);
    let on = InstanceEngine::instance_transform(&mut engine, eyewear).translation;
    let at = InstanceEngine::instance_transform(&mut engine, neuralnet.instance).translation;
    let gap = ((at.x - on.x).powi(2) + (at.y - on.y).powi(2) + (at.z - on.z).powi(2)).sqrt();
    assert!(gap < 1.0, "the neuralnet near the head's hardpoint: {gap}");
}

/// `FEngineCharacterCache::DeleteAll`, which `~HUD_Receiver` calls each time
/// the HUD goes: the body with its bones, its accessory's instance and its
/// playbacks are gone from the engine, and nothing is left to pile up when
/// the next flight makes the same body again.
#[test]
fn the_talking_heads_leave_nothing_behind_when_the_hud_goes() {
    let Some((mut data, mut engine)) = setup() else {
        return;
    };
    let id = nickname_id;
    // No accessory of the game's data names a material library; this one
    // does, for the holder's second half.
    data.costumes
        .accessories
        .get_mut(&id(b"prop_neuralnet_B"))
        .expect("the neuralnet")
        .materials = vec![b"fx\\envmapbasic.mat".to_vec()];
    let costume = CommCostume {
        parts: [
            id(b"sh_female2_head_gen"),
            id(b"pl_female2_journeyman_body"),
            id(b"benchmark_female_hand_left"),
            id(b"benchmark_female_hand_right"),
        ],
        accessories: vec![id(b"prop_neuralnet_B")],
    };
    let instances = |engine: &Engine<RecordingBackend>| engine.scene().borrow().instances().count();
    let mut portraits = PortraitBodies::default();
    portraits
        .character_info
        .load(&data.costumes.animation_names, &mut |file| {
            engine.load_animations(file).ok()
        });
    let before = instances(&engine);
    for flight in 1..=3 {
        let made = make_portrait_body(&mut engine, &data, &costume).expect("the body");
        let body = made.body;
        assert!(made.accessories[0].instance.is_some());
        let material = made.accessories[0].material.expect("its material");
        portraits.bodies.push(made);
        animate_portrait_body(
            &mut engine,
            &mut portraits,
            body,
            &[b"SC_FMBODY_CHRB_IDLE_SMALL_000LV_XA_05".to_vec()],
        );
        assert!(portraits.bodies[0].anims[0].is_some(), "the idle loops");
        assert!(instances(&engine) > before);
        portraits.delete_all(&mut engine);
        assert!(portraits.bodies.is_empty());
        assert!(portraits.character_info.is_loaded(), "the animations stay");
        assert_eq!(InstanceEngine::character_root(&engine, body), None);
        assert_eq!(instances(&engine), before, "flight {flight}");
        assert_eq!(
            engine.instances().release_material_entry(material),
            -1,
            "the accessory's material is given back"
        );
    }
}

/// PT287: a portrait's parts keep their finest level at the lowest
/// `rtc_performance` too (`FEngineCharacterBodyDesc::SetPart`), where a
/// room's character starts at the second (`low_character_lod`).
#[test]
fn a_portrait_has_its_finest_level_at_every_setting() {
    use game_app::base::character_object::CharacterLod;
    let Some((data, mut engine)) = setup() else {
        return;
    };
    let id = nickname_id;
    let costume = CommCostume {
        parts: [
            id(b"sh_female2_head_gen"),
            id(b"pl_female2_journeyman_body"),
            id(b"benchmark_female_hand_left"),
            id(b"benchmark_female_hand_right"),
        ],
        accessories: Vec::new(),
    };
    let ids = costume.parts;
    let mut levels = |slider: f32| {
        data.rtc_slider.slider.set(slider);
        let portrait = make_portrait_body(&mut engine, &data, &costume).expect("the portrait");
        let parts = [
            data.costumes.find_bodypart(0, ids[1]),
            data.costumes.find_bodypart(1, ids[0]),
            data.costumes.find_bodypart(2, ids[2]),
            data.costumes.find_bodypart(3, ids[3]),
        ];
        let mut reports = game_sim::data::Reports(Vec::new());
        let room = CharacterLod::build(&parts, &data, Some(&mut engine), &mut reports)
            .body
            .expect("the room's body");
        [portrait.body, room].map(|body| {
            let instance = engine.deformable_mut(body).expect("the body");
            instance
                .parts
                .iter()
                .map(|p| p.meshes.len())
                .collect::<Vec<_>>()
        })
    };
    let [portrait, room] = levels(1.0);
    println!("the levels at the full setting: {portrait:?}");
    assert_eq!(portrait, room);
    let [low, low_room] = levels(0.0);
    assert_eq!(low, portrait);
    assert!(low_room.iter().zip(&room).all(|(low, full)| low < full));
}
