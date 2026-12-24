//! The engine over the original data (`outdir/`, decision O15; work
//! package P4.16): built from the shipped `NeuronComponents.ini` and
//! `OutpostFrontier.ini` on the recording backend, it loads a ship through
//! the scene engine, a skinned character playing a body animation, an
//! engine effect and a scene script, and runs frames that draw them, the
//! interface and present.
//! Nothing is written or committed.

use std::fs;
use std::path::{Path, PathBuf};

use neuron_client::engine::{
    CameraClear, Engine, EngineConfig, FrameInput, FrameMouse, Phase, SceneHost, TEARDOWN_ORDER,
};
use neuron_client::render::appearance::Camera;
use neuron_client::render::deformable::AimDesc;
use neuron_client::render::ff::device::{ClearFlags, RecordingBackend};
use neuron_client::render::ff::screenshot::ScreenshotError;
use neuron_client::render::ff::state::PipelineProperty;
use neuron_client::render::particles::PoolKind;
use neuron_client::render::stack::StackEngine;
use neuron_client::text::font::fake::FakeBackend;
use neuron_client::text::rdl::{Justify, RdlNode};
use neuron_client::window::DisplayMode;
use neuron_core::image::format::PixelFormat;
use neuron_core::scene::InstanceId;

/// A camera 60 units behind the origin on +z, looking down -z.
struct Viewer;

impl Camera for Viewer {
    fn position(&mut self) -> [f32; 3] {
        [0.0, 0.0, 60.0]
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
        [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, -60.0]
    }
}

/// [`Viewer`] between a letterbox's bars of 107 rows on 1024 by 768 (the
/// opening's, `UpdateLetterbox`'s rectangle in inclusive edges).
struct Letterboxed;

impl Camera for Letterboxed {
    fn position(&mut self) -> [f32; 3] {
        Viewer.position()
    }
    fn orientation(&mut self) -> [f32; 9] {
        Viewer.orientation()
    }
    fn viewport(&mut self) -> [i32; 4] {
        [0, 107, 1023, 660]
    }
    fn half_fov_x_deg(&mut self) -> f32 {
        Viewer.half_fov_x_deg()
    }
    fn fov_y_deg(&mut self) -> f32 {
        Viewer.fov_y_deg()
    }
    fn z_near(&mut self) -> f32 {
        Viewer.z_near()
    }
    fn z_far(&mut self) -> f32 {
        Viewer.z_far()
    }
    fn aspect(&mut self) -> f32 {
        1024.0 / 554.0
    }
    fn x_scale_over_near(&mut self) -> f64 {
        Viewer.x_scale_over_near()
    }
    fn y_scale_over_near(&mut self) -> f64 {
        Viewer.y_scale_over_near()
    }
    fn project(&mut self, world: [f32; 3], out: &mut [f32; 3]) -> i32 {
        Viewer.project(world, out)
    }
    fn unproject(&mut self, out: &mut [f32; 3], x: f32, y: f32) {
        Viewer.unproject(out, x, y);
    }
    fn classify_sphere(&mut self, center: [f32; 3], radius: f32) -> i32 {
        Viewer.classify_sphere(center, radius)
    }
    fn view_transform(&mut self) -> [f32; 12] {
        Viewer.view_transform()
    }
}

/// The draw packets of one idle frame.
fn frame_packets(engine: &mut Engine<RecordingBackend>) -> usize {
    let before = engine.device().backend.draws.len();
    engine.frame(FrameInput::idle(1.0 / 30.0), &mut Viewer);
    engine.device().backend.draws.len() - before
}

/// A game mouse that records its frame updates.
#[derive(Default)]
struct GameMouse {
    updates: Vec<u32>,
    /// What the engine's look answered to a motion of 3, -2 with the left
    /// button down.
    taken: Option<(i32, i32)>,
}

impl FrameMouse for GameMouse {
    fn frame_update(&mut self, frame_ms: u32, take: neuron_client::input::mouse::MouseTaker<'_>) {
        self.updates.push(frame_ms);
        self.taken = take(&neuron_client::input::mouse::MouseRead {
            dx: 3,
            dy: -2,
            start: (512, 384),
            buttons: 1,
        });
    }
    fn cursor(&self) -> (i32, i32) {
        (512, 384)
    }
}

fn outdir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../outdir")
}

#[test]
#[allow(clippy::too_many_lines)]
fn the_engine_draws_frames_of_the_original_data() {
    let base = outdir();
    let (Ok(engine_ini), Ok(client_ini)) = (
        fs::read(base.join("NeuronComponents.ini")),
        fs::read(base.join("OutpostFrontier.ini")),
    ) else {
        println!("outdir has no INI files: nothing to run");
        return;
    };
    let data = base.join("data");
    if !data.join("SHIPS").is_dir() {
        println!("outdir/data is missing: nothing to run");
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
    config.font_backend = Some(Box::new(FakeBackend::default()));
    let mut engine: Engine<RecordingBackend> =
        Engine::new(config, RecordingBackend::default()).expect("the engine");
    let lifecycle = engine.lifecycle();

    // `PrintScreen` beside the interface (the oracle's dump): the name's
    // format checked first, then the scene, which a recording backend
    // cannot read.
    engine.with_ui_and_screenshot(|ui, shot| {
        assert!(ui.is_some(), "the interface beside the screenshot");
        assert_eq!(shot("shot_0001_menu-1.bmp"), Err(ScreenshotError::NoScene));
        assert_eq!(shot("shot_0001_menu-1"), Err(ScreenshotError::NoExtension));
    });

    // What construction loaded from the data.
    let fonts = engine.fonts().map_or(0, |f| f.fonts.len());
    let styles = engine.fonts().map_or(0, |f| f.styles.ids().count());
    assert!(fonts > 0, "fonts.ini gives fonts");
    assert!(styles > 0, "rich_fonts.ini gives styles");
    // PT151: a style of `rich_fonts.ini` is the file's, not the client's
    // compiled-in one of the same name: `STYLE_BUTTON` in font 6, and
    // `STYLE_TITLE` centred.
    let style = |id| {
        let fonts = engine.fonts().expect("the fonts");
        fonts.styles.get(id).nodes.clone()
    };
    let font = |nodes: &[RdlNode]| {
        let mut fonts = nodes.iter().filter_map(|n| match n {
            RdlNode::Attributes(a) => Some(a.attrs >> 3 & 0x1F),
            _ => None,
        });
        fonts.next()
    };
    let (button, title) = (style(0x828B), style(0x1DF5));
    assert_eq!((font(&button), font(&title)), (Some(6), Some(3)));
    assert!(title.contains(&RdlNode::Justify(Justify::Center)));
    assert!(
        engine.cursors().ready && engine.cursors().cursors.len() > 1,
        "mouse.ini's cursors"
    );
    assert!(
        engine.ui().is_some_and(|u| u.ui_shapes.arrow.is_some()),
        "UITextures.ini's slider shapes"
    );
    assert!(engine.appearance().is_some(), "FLAppearance initialised");
    let construction_notices = engine.notices.clone();

    // P4.11: with the game's mouse the frame reads it once, after the
    // interface's draw, and draws the cursor as an ordinary frame does.
    let plain = engine.frame(FrameInput::idle(1.0 / 30.0), &mut Viewer);
    let mut mouse = GameMouse::default();
    let mut input = FrameInput::idle(1.0 / 30.0);
    input.frame_ms = 77;
    let routed = engine.frame_with_mouse(input, &mut Viewer, &mut mouse);
    assert_eq!(mouse.updates, [77]);
    assert_eq!(routed.cursor, plain.cursor);
    assert_eq!(routed.ui_draws, plain.ui_draws);
    // No cursor is selected until a screen calls `MouseSetCursor("Arrow",
    // true)` (the intro state's init); the frame applies the Ui's request
    // and draws the arrow from then on.
    assert!(!routed.cursor, "no cursor drawn before one is selected");
    engine
        .ui_mut()
        .expect("the interface")
        .set_mouse_cursor(b"Arrow", true);
    let selected = engine.frame_with_mouse(FrameInput::idle(1.0 / 30.0), &mut Viewer, &mut mouse);
    assert!(engine.cursors().is_arrow(), "the arrow selected");
    assert!(selected.cursor, "the arrow drawn");
    // `DrawCursor` draws nothing while the cursor draw flag is down (a
    // script camera's switch, a cinematic), and again once it is up.
    engine.ui_mut().expect("the interface").cursor_drawn = false;
    let hidden = engine.frame_with_mouse(FrameInput::idle(1.0 / 30.0), &mut Viewer, &mut mouse);
    assert!(!hidden.cursor, "no cursor while the draw flag is down");
    engine.ui_mut().expect("the interface").cursor_drawn = true;
    let shown = engine.frame_with_mouse(FrameInput::idle(1.0 / 30.0), &mut Viewer, &mut mouse);
    assert!(shown.cursor, "the arrow again once the flag is up");
    // Nor while the interface option (6) or "DRAW MOUSE" (0xe) is off.
    for option in [
        neuron_client::engine::options::INTERFACE,
        neuron_client::engine::options::DRAW_MOUSE,
    ] {
        engine.options.set(option, 0);
        let off = engine.frame_with_mouse(FrameInput::idle(1.0 / 30.0), &mut Viewer, &mut mouse);
        assert!(!off.cursor, "no cursor while option {option:#x} is off");
        engine.options.set(option, 1);
    }
    let back = engine.frame_with_mouse(FrameInput::idle(1.0 / 30.0), &mut Viewer, &mut mouse);
    assert!(back.cursor, "the arrow again with both options on");
    assert!(engine.ui().is_some_and(|u| u.cursor_requests.is_empty()));

    // A ship through the scene engine (its materials and textures from
    // the class's library), a character, an engine effect, a scene script.
    let library = engine
        .load_archive(b"SHIPS\\CIVILIAN\\cv_ships.mat")
        .expect("the ship materials");
    assert!(library.materials.is_some());
    // PT256: loaded again, whatever the letters' case, it gives the groups
    // it has and makes none.
    let again = engine
        .load_archive(b"Ships\\Civilian\\CV_SHIPS.mat")
        .expect("the ship materials");
    assert_eq!(again, library);
    let ship = engine
        .create_model(b"SHIPS\\CIVILIAN\\CV_STARFLIER\\cv_starflier.cmp")
        .expect("the ship");
    let parts = engine
        .scene()
        .borrow()
        .instances()
        .filter(|(id, _)| {
            engine
                .scene()
                .borrow()
                .instance_root(Some(*id))
                .is_some_and(|r| Some(r) == engine.model_root(ship))
        })
        .count();
    assert!(parts > 1, "the compound's parts are instances");
    let ship_packets = frame_packets(&mut engine);
    // `DrawFade` after the interface: one quad over the whole surface,
    // nothing at a level of 0 (or NaN).
    let fade_packets = |engine: &mut Engine<RecordingBackend>, level: f32| {
        let before = engine.device().backend.draws.len();
        let mut input = FrameInput::idle(1.0 / 30.0);
        input.fade = Some(neuron_client::engine::FadeOverlay {
            colour: [0.0, 0.0, 0.0],
            level,
            rect: None,
        });
        engine.frame(input, &mut Viewer);
        let draws = &engine.device().backend.draws[before..];
        (draws.len(), draws.last().map(|d| d.viewport))
    };
    let (plain, _) = fade_packets(&mut engine, 0.0);
    let (nan, _) = fade_packets(&mut engine, f32::NAN);
    assert_eq!(nan, plain, "a NaN level draws nothing");
    let (faded, last) = fade_packets(&mut engine, 0.5);
    assert_eq!(faded, plain + 1, "the fade's one quad");
    let last = last.expect("a draw");
    assert_eq!(
        (last.x, last.y, last.width, last.height),
        (0, 0, 1024, 768),
        "over the whole surface"
    );
    // `GameCameraBeginFrame`'s `Win3DSetViewport(camera)`: under a
    // letterbox the scene draws between the bars, the interface over the
    // whole surface.
    let before = engine.device().backend.draws.len();
    engine.frame(FrameInput::idle(1.0 / 30.0), &mut Letterboxed);
    let rects: Vec<(u32, u32, u32, u32)> = engine.device().backend.draws[before..]
        .iter()
        .map(|d| {
            (
                d.viewport.x,
                d.viewport.y,
                d.viewport.width,
                d.viewport.height,
            )
        })
        .collect();
    let banded = rects.iter().filter(|r| **r == (0, 107, 1024, 554)).count();
    assert!(banded > 0, "the ship draws between the bars: {rects:?}");
    assert!(
        rects
            .iter()
            .all(|r| *r == (0, 107, 1024, 554) || *r == (0, 0, 1024, 768)),
        "only the band and the whole surface: {rects:?}"
    );
    let character = b"CHARACTERS\\BODIES\\br_bartender_body.dfm";
    let _ = engine.load_archive(character);
    let body = engine.create_deformable(character).expect("the character");
    engine.set_deformable_lod(body, 0.0, &[0]);
    let character_packets = frame_packets(&mut engine) - ship_packets;
    // A body animation through the animation system.
    let (animations, names) = engine
        .load_animations(b"CHARACTERS\\ANIMATIONS\\bodygenericmale.anm")
        .expect("the body animations");
    assert!(!names.is_empty());
    // The file opened again is the script it already is, not a second copy
    // (the bases and the comm each open the characters' files).
    assert_eq!(
        engine
            .load_animations(b"characters\\animations\\BodyGenericMale.anm")
            .expect("the same file"),
        (animations, names.clone())
    );
    let (hands, _) = engine
        .load_animations(b"CHARACTERS\\ANIMATIONS\\handmale.anm")
        .expect("another file");
    assert_ne!(hands, animations);
    let mut played = None;
    for name in &names {
        if let Ok(id) = engine.play_deformable_animation(body, animations, name, true) {
            let tracks = engine.animation().playback(id).map_or(0, |p| p.typed.len());
            if tracks > 0 {
                played = Some((name.clone(), tracks));
                break;
            }
        }
    }
    let (played, tracks) =
        played.expect("an animation of bodygenericmale.anm binds tracks on the body");
    assert_eq!(engine.animations_playing(), 1);
    assert!(engine.deformable_bounds(body).is_some_and(|(r, _)| r > 0.0));
    let _ = engine.load_archive(b"FX\\ENGINES\\gf_br_csv_engine01.ale");
    let _ = engine.load_archive(b"FX\\efx.txm");
    let names = engine
        .load_effects(b"FX\\ENGINES\\gf_br_csv_engine01.ale")
        .expect("the engine effect");
    let effect = engine
        .create_effect(names.first().expect("an effect"))
        .expect("the effect is made");
    let script = engine
        .load_scene_script(b"MISSIONS\\M03\\m03_survivor1.thn")
        .expect("the scene script");

    // The bones' poses before the frames.
    let poses = |engine: &mut Engine<RecordingBackend>| -> Vec<[f32; 12]> {
        let instance = engine.deformable_mut(body).expect("the body");
        instance
            .parts
            .iter()
            .filter_map(|p| p.lod.as_ref())
            .flat_map(|h| h.bones.iter().map(|b| b.local))
            .collect()
    };
    let before = poses(&mut engine);
    engine.listen_deformable(body);

    // Three frames.
    let mut reports = Vec::new();
    let mut packets = Vec::new();
    for _ in 0..3 {
        let before = engine.device().backend.draws.len();
        reports.push(engine.frame(FrameInput::idle(1.0 / 30.0), &mut Viewer));
        packets.push(engine.device().backend.draws.len() - before);
    }
    let after = poses(&mut engine);
    let moved = before.iter().zip(&after).filter(|(a, b)| a != b).count();
    assert!(
        moved > 0,
        "{} moves the bartender's bones",
        String::from_utf8_lossy(&played)
    );
    assert_eq!(
        engine.deformable_list_count(body),
        1,
        "the looping animation stays on the list"
    );
    let events = engine.take_deformable_events();
    let presents = engine.device().backend.presents;
    let clock = engine.scene_script_mut(script).map_or(0, |p| p.clock());
    println!(
        "{fonts} fonts, {styles} styles; {parts} ship instances; frames: {reports:?}; \
         draw packets: ship {ship_packets}, character {character_packets}, per frame of all \
         {packets:?}; scene clock {clock} ms; animation {} with {tracks} tracks, {moved} bone \
         poses moved, {} sink events; notices: {construction_notices:?}",
        String::from_utf8_lossy(&played),
        events.len()
    );
    // The eight frames of the mouse check (three of them the cursor's
    // options), the three of the fade and the six of the scene (one of
    // them letterboxed).
    assert_eq!(presents, 17);
    assert!(ship_packets > 0, "the ship draws");
    assert!(character_packets > 0, "the character draws");
    for report in &reports {
        assert_eq!(report.models, 1);
        assert_eq!(report.deformables, 1);
        assert_eq!(report.effects, 1);
        assert_eq!(report.scripts, 1);
        assert_eq!(
            report.animations,
            1,
            "{} advances",
            String::from_utf8_lossy(&played)
        );
    }
    assert!(
        packets
            .iter()
            .all(|&p| p >= ship_packets + character_packets),
        "every frame draws the ship and the character"
    );
    assert!(clock > 0, "the scene script's timeline advanced");
    assert!(
        !construction_notices
            .iter()
            .any(|n| n.contains("decision T22") || n.contains("not loaded")),
        "{construction_notices:?}"
    );

    assert!(engine.model_bounds(ship).is_some_and(|(r, _)| r > 0.0));
    // A room's object (`set_room_scene`) draws after the models through
    // the frame's camera, and an empty list draws none.
    let ship_root = engine.model_root(ship).expect("the ship's root");
    engine.set_room_scene(neuron_client::engine::RoomScene {
        objects: vec![neuron_client::engine::RoomObjectDraw {
            root: ship_root,
            layer: 0,
            order: 0,
            render: 0,
            fog: false,
            lighting: None,
            shadow: None,
            envmap: false,
            glare: None,
            flares: Vec::new(),
        }],
        fog: None,
        characters: None,
        flashlights: Vec::new(),
    });
    let room = engine.frame(FrameInput::idle(1.0 / 30.0), &mut Viewer);
    assert_eq!((room.models, room.room_objects), (1, 1));
    assert_eq!(room.room_shadows, 0, "no shadow asked");
    assert_eq!(room.room_glared_objects, 0, "no glare asked");
    let unshadowed = frame_packets(&mut engine);
    // With the room's glare the appearance holds the object's directional
    // light for its draw (`SetDirectionalLight`), off again after it.
    engine.set_room_scene(neuron_client::engine::RoomScene {
        objects: vec![neuron_client::engine::RoomObjectDraw {
            root: ship_root,
            layer: 0,
            order: 0,
            render: 0,
            fog: false,
            lighting: None,
            shadow: None,
            envmap: false,
            glare: Some(([0.0, -1.0, 0.0], [0.5, 0.5, 0.25])),
            flares: Vec::new(),
        }],
        fog: None,
        characters: None,
        flashlights: Vec::new(),
    });
    let room = engine.frame(FrameInput::idle(1.0 / 30.0), &mut Viewer);
    assert_eq!(room.room_glared_objects, 1);
    let light = engine.appearance().expect("the appearance").light();
    assert_eq!(
        (light.enabled, light.colour),
        (0, [0.5, 0.5, 0.25]),
        "the glare's light kept, turned off after the draw"
    );
    // With a shadow height the object casts its blob shadow first
    // (`RoomControlDrawShadow`'s fading draw), then draws.
    engine.set_room_scene(neuron_client::engine::RoomScene {
        objects: vec![neuron_client::engine::RoomObjectDraw {
            root: ship_root,
            layer: 0,
            order: 0,
            render: 0,
            fog: false,
            lighting: None,
            shadow: Some(1.5),
            envmap: false,
            glare: None,
            flares: Vec::new(),
        }],
        fog: None,
        characters: None,
        flashlights: Vec::new(),
    });
    let room = engine.frame(FrameInput::idle(1.0 / 30.0), &mut Viewer);
    assert_eq!(
        (room.models, room.room_objects, room.room_shadows),
        (1, 1, 1)
    );
    let shadowed = frame_packets(&mut engine);
    assert_eq!(
        shadowed,
        unshadowed + 1,
        "the shadow's quad is one more draw"
    );
    engine.set_room_scene(neuron_client::engine::RoomScene::default());
    let room = engine.frame(FrameInput::idle(1.0 / 30.0), &mut Viewer);
    assert_eq!(room.room_objects, 0);
    // The engine the atmosphere's `Field20` names answers
    // `GetInstanceExtent(root, 0)`: the sphere around the compound's parts,
    // as `model_bounds`, not the root part's own sphere (flag 1), which the
    // render manager asks for.
    let mut host = SceneHost::new(
        std::rc::Rc::downgrade(engine.scene()),
        std::rc::Rc::clone(engine.links()),
    );
    let root = engine.model_root(ship).expect("the ship's root").index() as usize;
    assert_eq!(
        host.instance_subtree_extent(root),
        engine.model_bounds(ship)
    );
    assert_ne!(
        host.instance_subtree_extent(root),
        host.instance_extent(root)
    );
    assert_eq!(
        host.instance_subtree_extent(1 << 30),
        Some((-1.0, [0.0; 3]))
    );

    // An aim of the bartender's head through its neck (`IDeformable::StartAim`): the frames'
    // walks tick its typed channels, whose owner solves on the scene engine; once stopped, the
    // sweep drops it and the animation plays on.
    let bones: Vec<i32> = engine
        .deformable_mut(body)
        .and_then(|i| {
            i.parts[0]
                .lod
                .as_ref()
                .map(|h| h.bones.iter().map(|b| b.instance).collect())
        })
        .unwrap_or_default();
    let (head, root) = {
        let scene = engine.scene().borrow();
        let id = |b: i32| u32::try_from(b).ok().map(InstanceId::from_index);
        let head = bones
            .iter()
            .copied()
            .find(|&b| {
                scene
                    .instance_name(id(b))
                    .0
                    .is_some_and(|n| n.eq_ignore_ascii_case(b"Body_Head"))
            })
            .expect("the bartender has a head bone");
        let neck = scene.instance_parent(id(head));
        let root = scene.instance_parent(neck).expect("the neck has a parent");
        (head, i32::try_from(root.index()).unwrap_or(-1))
    };
    let desc = AimDesc {
        root,
        end: head,
        flags: 0x21,
        target_pos: [0.0, 2.0, 1.0],
        target_orient: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
        damping: 0.1,
        locks: Vec::new(),
    };
    let aim = engine
        .start_deformable_aim(body, &desc, 0)
        .expect("the aim starts");
    assert_eq!(engine.deformable_list_count(body), 2);
    for _ in 0..2 {
        engine.frame(FrameInput::idle(1.0 / 30.0), &mut Viewer);
    }
    assert_eq!(engine.deformable_list_count(body), 2, "the aim holds");
    engine.stop_deformable_aim(body, aim);
    engine.frame(FrameInput::idle(1.0 / 30.0), &mut Viewer);
    assert_eq!(
        engine.deformable_list_count(body),
        1,
        "the stopped aim is swept"
    );
    // The same calls through the scene handle, as a scene script's objects
    // make them while the script runs: an aim holds its joints against a
    // second one until it stops, a part blocked by a motion likewise; a pose
    // write moves the root at once and the bones under it at the walk.
    let handle = engine.scene_handle();
    let bodies = handle.bodies().expect("the engine's body calls").clone();
    let head = u32::try_from(head).ok().map(InstanceId::from_index);
    let aim = bodies.start_aim(body, &desc, 0.0).expect("the aim starts");
    assert_eq!(
        bodies.start_aim(body, &desc, 0.0),
        None,
        "its joints are taken"
    );
    bodies.stop_aim(body, aim);
    bodies.block_part(head.expect("the head"), true);
    assert_eq!(
        bodies.start_aim(body, &desc, 0.0),
        None,
        "the head is locked"
    );
    bodies.block_part(head.expect("the head"), false);
    let aim = bodies.start_aim(body, &desc, 0.0).expect("free again");
    bodies.stop_aim(body, aim);
    let at = |i| {
        let p = handle.instance_position(i);
        [p.x, p.z]
    };
    let root = bodies.root(body);
    let (root_was, head_was) = (at(root), at(head));
    bodies.set_pose(
        body,
        Some(&[root_was[0] + 5.0, 0.0, root_was[1]]),
        None,
        None,
    );
    assert_eq!(at(root), [root_was[0] + 5.0, root_was[1]], "at once");
    assert_eq!(at(head), head_was, "not before the walk");
    bodies.walk(body, 0.0);
    let moved = at(head)[0] - head_was[0];
    assert!((moved - 5.0).abs() < 0.5, "the head follows: {moved}");
    engine.frame(FrameInput::idle(1.0 / 30.0), &mut Viewer);
    engine.destroy_effect(effect);
    engine.destroy_deformable(body);
    assert_eq!(engine.animations_playing(), 0);
    engine.destroy_model(ship);
    assert_eq!(
        engine.scene().borrow().instances().count(),
        0,
        "the scene engine has no instances left"
    );
    drop(engine);
    assert_eq!(lifecycle.stages(Phase::Teardown), TEARDOWN_ORDER.to_vec());
}

/// The interface's control meshes through the engine (P4.13): the
/// navigation bar of `INTERFACE\BASESIDE\navbar.ini` builds its twelve
/// `ButtonControl`s, whose meshes the engine's loader makes as scene
/// archetypes and instances (`ClientMeshLoadFromPath`; the seven buttons
/// that name `unknown.3db`, which the data lacks, have none); the pass
/// submits them through the render manager with the Win3D camera, and
/// deleting the bar destroys their instances.
#[test]
fn the_navigation_bar_draws_its_meshes_through_the_engine() {
    let data = outdir().join("data");
    let (Ok(engine_ini), Ok(client_ini), Ok(navbar)) = (
        fs::read(outdir().join("NeuronComponents.ini")),
        fs::read(outdir().join("OutpostFrontier.ini")),
        fs::read(data.join("INTERFACE/BASESIDE/navbar.ini")),
    ) else {
        println!("outdir/ has no data: nothing to draw");
        return;
    };
    let mode = DisplayMode {
        width: 1024,
        height: 768,
        fullscreen: false,
    };
    let mut config = EngineConfig::new(&data, mode);
    config.engine_ini = Some(engine_ini);
    config.client_ini = Some(client_ini);
    config.font_backend = Some(Box::new(FakeBackend::default()));
    let mut engine: Engine<RecordingBackend> =
        Engine::new(config, RecordingBackend::default()).expect("the engine");
    let ui = engine.ui_mut().expect("the UI manager");
    let bar = ui
        .create_by_class(
            Some(b"NavBar"),
            b"WinControl",
            None,
            &mut neuron_client::ui::tree::Payload::None,
        )
        .expect("the bar");
    let mut ini = neuron_core::ini::IniReader::new();
    assert!(ini.open_memory(&navbar));
    neuron_client::ui::control::load_ini(ui, bar, &mut ini);
    assert_eq!(ui.children(bar).len(), 12);
    // The bar placed one unit in front of the Win3D camera (`SetPosition`;
    // the base screen that places it is P5's): the buttons' meshes move to
    // their offsets from there.
    ui.set_position(bar, neuron_core::math::Vector::new(0.0, 0.0, -1.0));
    let made = engine.ui_meshes_made();
    assert_eq!(made, 5, "a mesh for each button whose file exists");
    let instances = engine.scene().borrow().instances().count();
    assert!(instances >= 5, "{instances} instances");
    let mut reports = Vec::new();
    let mut packets = Vec::new();
    for _ in 0..2 {
        let before = engine.device().backend.draws.len();
        reports.push(engine.frame(FrameInput::idle(1.0 / 30.0), &mut Viewer));
        packets.push(engine.device().backend.draws.len() - before);
    }
    let last = reports[1];
    println!(
        "navbar.ini: {made} meshes, {instances} instances; frames {reports:?}, packets {packets:?}"
    );
    assert!(last.ui_meshes >= 5, "every button's mesh is submitted");
    assert!(last.ui_draws > 0, "the meshes draw");
    let ui = engine.ui_mut().expect("the UI manager");
    ui.destroy(bar);
    ui.delete(bar);
    assert_eq!(
        engine.scene().borrow().instances().count(),
        0,
        "the buttons' instances go with them"
    );
}

/// The controls `Win3DDrawAll` draws for the engine (P4.13, seventh
/// increment): a button whose mesh names a tile of the button montage
/// draws the tile as an icon into the "buttons" list, which the pass
/// flushes; a button's body pass writes its tint into the holder's floats,
/// which its instances have as their user data; a static control that
/// renders to a window draws through a viewport of its own and puts the
/// Win3D camera's back; the game options gate the draws.
#[test]
#[allow(clippy::too_many_lines)]
fn the_interface_pass_draws_montage_icons_tints_and_windows() {
    let data = outdir().join("data");
    let (Ok(engine_ini), Ok(client_ini)) = (
        fs::read(outdir().join("NeuronComponents.ini")),
        fs::read(outdir().join("OutpostFrontier.ini")),
    ) else {
        println!("outdir/ has no data: nothing to draw");
        return;
    };
    let mode = DisplayMode {
        width: 1024,
        height: 768,
        fullscreen: false,
    };
    let mut config = EngineConfig::new(&data, mode);
    config.engine_ini = Some(engine_ini);
    config.client_ini = Some(client_ini);
    config.font_backend = Some(Box::new(FakeBackend::default()));
    let mut engine: Engine<RecordingBackend> =
        Engine::new(config, RecordingBackend::default()).expect("the engine");
    let ui = engine.ui_mut().expect("the UI manager");
    assert!(ui.montage.loaded, "the montage loads with the UI manager");
    assert_eq!(ui.montage.tiles.len(), 72, "the tiles of ButtonMontage.ini");
    let formation = ui
        .montage
        .find(b"INTERFACE\\HUD\\HUD_FORMATION.3DB")
        .expect("the formation icon");
    assert!(formation.shape.is_some(), "on the Montage32 shape");
    let page = b"[BaseFrame]\noffset = 0, 0, -1\nsubcontrol = Icon\nsubcontrol = Body\n\
subcontrol = Window\n\n\
[Icon]\nclass_name = ButtonControl\nmesh = interface\\HUD\\HUD_formation.3db\n\
offset = -0.2, 0, 0\nmouse_size = 0.02, 0.02, 0\n\n\
[Body]\nclass_name = ButtonControl\nmesh = interface\\baseside\\take_off.3db\n\
offset = 0.2, 0, 0\nmouse_size = 0.02, 0.02, 0\n\n\
[Window]\nclass_name = StaticControl\nmesh = interface\\baseside\\take_off.3db\n\
offset = 0, 0.1, 0\nmouse_size = 0.05, 0.05, 0.05\nrender_to_window = 1\n";
    let frame = ui
        .create_by_class(
            Some(b"Frame"),
            b"WinControl",
            None,
            &mut neuron_client::ui::tree::Payload::None,
        )
        .expect("the frame");
    let mut ini = neuron_core::ini::IniReader::new();
    assert!(ini.open_memory(page));
    neuron_client::ui::control::load_ini(ui, frame, &mut ini);
    assert_eq!(ui.children(frame).len(), 3);
    ui.set_position(frame, neuron_core::math::Vector::new(0.0, 0.0, -1.0));
    // `Create` loads the icon button's mesh too (only `Init` skips a tile
    // with a scale); the tile draws in its place.
    assert_eq!(engine.ui_meshes_made(), 3);
    let floats_before: Vec<[f32; 5]> = {
        let render = engine.render();
        let table = render.stack.user_floats.borrow();
        table.values().map(|f| f.get()).collect()
    };
    assert!(
        floats_before.len() >= 2 && floats_before.iter().all(|f| *f == [1.0; 5]),
        "every instance of the two trees reads its holder's floats, all 1 at first"
    );
    let mut reports = Vec::new();
    let mut packets = Vec::new();
    for _ in 0..2 {
        let before = engine.device().backend.draws.len();
        reports.push(engine.frame(FrameInput::idle(1.0 / 30.0), &mut Viewer));
        packets.push(engine.device().backend.draws[before..].to_vec());
    }
    let last = reports[1];
    println!("frames {reports:?}");
    assert_eq!(last.ui_montage_icons, 1, "the formation icon");
    let icon_draws = packets[1]
        .iter()
        .filter(|d| d.fvf.0 == 0x1C4 && d.textures[0].is_some() && d.vertex_count == 4)
        .count();
    assert!(icon_draws >= 1, "the buttons list goes out as screen quads");
    let window_draws = packets[1]
        .iter()
        .filter(|d| d.viewport.width < 1024 && d.viewport.width > 0)
        .count();
    assert!(window_draws > 0, "the static control draws into its window");
    assert!(
        packets[1]
            .last()
            .is_some_and(|d| d.viewport.width == 1024 && d.viewport.height == 768),
        "the Win3D camera's viewport is back"
    );
    let tinted: Vec<[f32; 5]> = {
        let render = engine.render();
        let table = render.stack.user_floats.borrow();
        table.values().map(|f| f.get()).collect()
    };
    // The body button's and the static control's trees are tinted (the idle
    // cyan); the icon button's mesh is never submitted and keeps its 1s.
    let written = tinted.iter().filter(|f| **f != [1.0; 5]).count();
    assert!(
        written >= 2 && written < tinted.len() && tinted.iter().all(|f| f[3] == 1.0),
        "the body passes wrote their tints: {tinted:?}"
    );
    // SHIP WIRES off: the tinted and outlined submits stop; LIKE_PETAL on:
    // the projection cache is off for the next frame.
    let meshes_with_wires = last.ui_meshes;
    engine
        .options
        .set(neuron_client::engine::options::SHIP_WIRES, 0);
    let report = engine.frame(FrameInput::idle(1.0 / 30.0), &mut Viewer);
    assert!(
        report.ui_meshes < meshes_with_wires,
        "{} < {meshes_with_wires}",
        report.ui_meshes
    );
    engine
        .options
        .set(neuron_client::engine::options::DRAW_SCROLL_BAR_CONTROLS, 0);
    engine.options.set(0x14, 0);
    let report = engine.frame(FrameInput::idle(1.0 / 30.0), &mut Viewer);
    assert_eq!(report.ui_montage_icons, 0, "no button controls drawn");
    let ui = engine.ui_mut().expect("the UI manager");
    ui.destroy(frame);
    ui.delete(frame);
    assert!(
        engine.render().stack.user_floats.borrow().is_empty(),
        "the holders' floats go with their instances"
    );
}

/// Models are named by their whole relative path (D481, closed): the
/// shipped interface has three different `front_button.cmp` files, and
/// each loads as an archetype of its own instead of the first one found.
#[test]
fn models_of_one_file_name_in_several_folders_stay_apart() {
    let data = outdir().join("data");
    let (Ok(engine_ini), Ok(client_ini)) = (
        fs::read(outdir().join("NeuronComponents.ini")),
        fs::read(outdir().join("OutpostFrontier.ini")),
    ) else {
        println!("outdir/ has no data: nothing to load");
        return;
    };
    let mode = DisplayMode {
        width: 1024,
        height: 768,
        fullscreen: false,
    };
    let mut config = EngineConfig::new(&data, mode);
    config.engine_ini = Some(engine_ini);
    config.client_ini = Some(client_ini);
    config.font_backend = Some(Box::new(FakeBackend::default()));
    let mut engine: Engine<RecordingBackend> =
        Engine::new(config, RecordingBackend::default()).expect("the engine");
    let paths: [&[u8]; 3] = [
        b"INTERFACE\\INTRO\\OBJECTS\\front_button.cmp",
        b"INTERFACE\\LOADSAVE\\front_button.cmp",
        b"INTERFACE\\NEURONET\\INVENTORY\\front_button.cmp",
    ];
    let mut archetypes = Vec::new();
    for path in paths {
        engine.create_model(path).expect("the model");
        let id = engine
            .scene()
            .borrow()
            .lookup_archetype(neuron_core::hash::name_crc32(path))
            .expect("an archetype under the whole path");
        archetypes.push(id);
    }
    assert_ne!(archetypes[0], archetypes[1]);
    assert_ne!(archetypes[0], archetypes[2]);
    assert_ne!(archetypes[1], archetypes[2]);
}

/// The material cache and the archetype calls of the client's model
/// loaders (`client_cliobj.cpp`, `MiscUtilLoadEngineInstance`): an entry
/// is counted per resolve and leaves the cache at its last release; an
/// archive with no library makes none; `Archetype::Load` names the
/// archetype by the archive's own path, which `FindArchetype` then finds.
#[test]
fn the_material_cache_counts_its_entries_and_archetypes_load_by_path() {
    let data = outdir().join("data");
    let (Ok(engine_ini), Ok(client_ini)) = (
        fs::read(outdir().join("NeuronComponents.ini")),
        fs::read(outdir().join("OutpostFrontier.ini")),
    ) else {
        println!("outdir/ has no data: nothing to load");
        return;
    };
    let mode = DisplayMode {
        width: 1024,
        height: 768,
        fullscreen: false,
    };
    let mut config = EngineConfig::new(&data, mode);
    config.engine_ini = Some(engine_ini);
    config.client_ini = Some(client_ini);
    config.font_backend = Some(Box::new(FakeBackend::default()));
    let mut engine: Engine<RecordingBackend> =
        Engine::new(config, RecordingBackend::default()).expect("the engine");
    let refs = |engine: &Engine<RecordingBackend>, e| engine.material_entry_refs(e);
    let path: &[u8] = b"bases\\generic\\mount_beige.3db";
    let first = engine
        .instances()
        .resolve_material_entry(path, true)
        .expect("the archive's libraries");
    let again = engine.instances().resolve_material_entry(path, true);
    assert_eq!(again, Some(first));
    assert_eq!(refs(&engine, first), Some(2));
    assert_eq!(engine.instances().release_material_entry(first), 1);
    assert_eq!(engine.instances().release_material_entry(first), 0);
    assert_eq!(refs(&engine, first), None, "out of the cache");
    assert_eq!(engine.instances().release_material_entry(first), -1);
    // A missing archive leaves an empty entry, which is returned.
    let missing = engine
        .instances()
        .resolve_material_entry(b"no\\such.3db", true);
    assert!(missing.is_some());

    assert_eq!(engine.instances().find_archetype(path), None);
    let mut fs = engine.instances().open_file(path).expect("the archive");
    let archetype = engine
        .instances()
        .load_archetype(&mut fs)
        .expect("an archetype");
    let instance = engine
        .instances()
        .create_instance(archetype)
        .expect("an instance");
    assert_eq!(engine.instances().find_archetype(path), Some(archetype));
    engine.instances().release_archetype(archetype);
    let script =
        neuron_client::engine::EngineInstances::<RecordingBackend>::open_anim_script(&mut fs);
    assert!(script.is_none(), "a mount has no animation");
    engine.instances().destroy_instance(instance);
    engine.instances().release_archetype(archetype);
    assert_eq!(
        engine.instances().find_archetype(path),
        None,
        "its last reference went"
    );
}

/// PT256: an archive's textures, materials and meshes outlive another
/// owner of the same names. [`Engine::load_archive`] reads a file once, so
/// nothing would load them again: the libraries count their owners, and the
/// material cache's entry over the same file, loaded after the archive or
/// before it, gives only its own counts back. Its material animations go
/// with the entry, by their names (`UnloadAnimationGroup`), and the
/// archive's next load has them again.
#[test]
fn an_archives_libraries_outlive_a_cache_entry_of_the_same_names() {
    /// The indexed textures (record, count, alive), the materials (count,
    /// material held), the meshes (name, count) and the animations.
    #[derive(Debug, PartialEq)]
    struct Held {
        textures: Vec<(u32, usize, i32, bool)>,
        materials: Vec<(u32, u32, bool)>,
        meshes: Vec<(Vec<u8>, i32)>,
        animations: usize,
    }
    fn held(engine: &Engine<RecordingBackend>) -> Held {
        let mut side = engine.render();
        let stack = &mut side.stack;
        let loader = stack.shading.textures.loader();
        let textures = loader
            .canonical()
            .map(|(crc, r)| (crc, r, loader.records[r].ref_count, loader.records[r].alive))
            .collect();
        let animations = stack
            .shading
            .animations
            .as_ref()
            .map_or(0, |a| a.map().len());
        let meshes = stack
            .registry
            .borrow()
            .meshes()
            .map(|m| (m.name.clone(), m.refs))
            .collect();
        let materials = stack
            .with_batcher(|b, _| {
                let library = b.library();
                library
                    .map()
                    .iter()
                    .map(|(&crc, e)| {
                        let held = e.material.is_some_and(|m| library.materials().contains(m));
                        (crc, e.refs, held)
                    })
                    .collect()
            })
            .expect("the batcher");
        Held {
            textures,
            materials,
            meshes,
            animations,
        }
    }
    /// An engine over the original data, if it is there.
    fn plain_engine() -> Option<Engine<RecordingBackend>> {
        let (Ok(engine_ini), Ok(client_ini)) = (
            fs::read(outdir().join("NeuronComponents.ini")),
            fs::read(outdir().join("OutpostFrontier.ini")),
        ) else {
            println!("outdir/ has no data: nothing to load");
            return None;
        };
        let mode = DisplayMode {
            width: 1024,
            height: 768,
            fullscreen: false,
        };
        let mut config = EngineConfig::new(outdir().join("data"), mode);
        config.engine_ini = Some(engine_ini);
        config.client_ini = Some(client_ini);
        config.font_backend = Some(Box::new(FakeBackend::default()));
        Some(Engine::new(config, RecordingBackend::default()).expect("the engine"))
    }
    let Some(mut engine) = plain_engine() else {
        return;
    };
    // A file with all four libraries.
    let path: &[u8] = b"BASES\\GENERIC\\ocean_grey_btm.3db";
    let empty = held(&engine);
    let load = engine.load_archive(path).expect("the ocean");
    assert!(load.textures.is_some() && load.materials.is_some() && load.animations);
    let alone = held(&engine);
    assert!(alone.textures.len() > empty.textures.len());
    assert!(alone.materials.len() > empty.materials.len());
    assert_eq!(alone.meshes.len(), empty.meshes.len() + load.meshes);
    assert!(alone.animations > empty.animations);

    // The cache's entry after the archive.
    let entry = engine
        .instances()
        .resolve_material_entry(path, true)
        .expect("the entry");
    let both = held(&engine);
    assert_ne!(both, alone, "the entry has counts of its own");
    assert_eq!(engine.instances().release_material_entry(entry), 0);
    let after = held(&engine);
    assert_eq!(after.animations, empty.animations, "gone by their names");
    assert_eq!(after.textures, alone.textures);
    assert_eq!(after.materials, alone.materials);
    assert_eq!(after.meshes, alone.meshes);
    for _ in 0..3 {
        assert_eq!(engine.load_archive(path).expect("the ocean"), load);
        assert_eq!(held(&engine), alone, "all of it is there, and no more");
    }

    // The entry before the archive.
    let Some(mut engine) = plain_engine() else {
        return;
    };
    let entry = engine
        .instances()
        .resolve_material_entry(path, true)
        .expect("the entry");
    engine.load_archive(path).expect("the ocean");
    assert_eq!(engine.instances().release_material_entry(entry), 0);
    engine.load_archive(path).expect("the ocean");
    assert_eq!(held(&engine), alone, "the second owner keeps them");
}

/// The particle effects' client wiring over the original data: the mesh
/// appearance of the trade lane tube (`gf_TLR_tube`) asks the engine's mesh
/// factory for `fx\misc\TLRtube.3db` (divergence D490), whose instances the
/// frame poses and draws through the render manager; the explosion's debris
/// (`Explode`) carry their child effects, drawn with the effect. Releasing
/// the effects destroys the meshes' instances.
#[test]
fn the_engine_draws_mesh_appearances_and_child_effects() {
    let base = outdir();
    let (Ok(engine_ini), Ok(client_ini)) = (
        fs::read(base.join("NeuronComponents.ini")),
        fs::read(base.join("OutpostFrontier.ini")),
    ) else {
        println!("outdir has no INI files: nothing to run");
        return;
    };
    let data = base.join("data");
    if !data.join("FX").is_dir() {
        println!("outdir/data is missing: nothing to run");
        return;
    }
    let mode = DisplayMode {
        width: 640,
        height: 480,
        fullscreen: false,
    };
    let mut config = EngineConfig::new(&data, mode);
    config.engine_ini = Some(engine_ini);
    config.client_ini = Some(client_ini);
    config.font_backend = Some(Box::new(FakeBackend::default()));
    let mut engine: Engine<RecordingBackend> =
        Engine::new(config, RecordingBackend::default()).expect("the engine");
    engine
        .load_effects(b"FX\\MISC\\gf_tlr_tube.ale")
        .expect("the tube's effects");
    engine
        .load_effects(b"FX\\MISC\\standardeffects.ale")
        .expect("the standard effects");
    let tube = engine.create_effect(b"gf_TLR_tube").expect("the tube");
    let mut peak = (0, 0);
    let mut packets = 0;
    for _ in 0..12 {
        packets += frame_packets(&mut engine);
        let (live, instanced) = engine.fx_mesh_count();
        peak = (peak.0.max(live), peak.1.max(instanced));
    }
    assert!(peak.1 > 0, "the tube's meshes have instances: {peak:?}");
    assert!(packets > 0, "the tube draws");
    let explode = engine.create_effect(b"Explode").expect("the explosion");
    for _ in 0..8 {
        frame_packets(&mut engine);
    }
    let fx = &engine.particles;
    let children = fx
        .pools
        .get(PoolKind::Particle)
        .used()
        .iter()
        .filter(|&&i| fx.pools.record(i).life.is_some())
        .count();
    assert!(children > 0, "the debris carry their child effects");
    engine.destroy_effect(explode);
    engine.destroy_effect(tube);
    assert_eq!(engine.fx_mesh_count(), (0, 0), "every mesh went back");
    assert_eq!(
        engine.scene().borrow().instances().count(),
        0,
        "the meshes' instances are destroyed"
    );
    println!(
        "the tube held up to {} meshes ({} with an instance) over 12 frames, {packets} draw \
         packets; the explosion's debris carried {children} child effects",
        peak.0, peak.1
    );
}

/// P4.10, the client wiring: the sound tables and voice profiles of
/// `OutpostFrontier.ini`'s `[Data]` load into the client's sounds; a
/// `[Sound]` and a voice line play through the client's playing list, the
/// frame's sound tick and the mixer, with the attenuation the tables give;
/// a one-shot is retired when it ends and its archetype goes with it; the
/// reverb of `[AudioProperties]` is the sound manager's preview.
#[test]
#[allow(clippy::too_many_lines)]
fn the_engine_plays_the_sound_tables_through_the_sound_tick() {
    use neuron_client::audio::client::source::ArchRef;
    let base = outdir();
    let (Ok(engine_ini), Ok(client_ini)) = (
        fs::read(base.join("NeuronComponents.ini")),
        fs::read(base.join("OutpostFrontier.ini")),
    ) else {
        println!("outdir has no INI files: nothing to run");
        return;
    };
    let data = base.join("data");
    if !data.join("AUDIO").is_dir() {
        println!("outdir/data is missing: nothing to run");
        return;
    }
    let mode = DisplayMode {
        width: 640,
        height: 480,
        fullscreen: false,
    };
    let mut config = EngineConfig::new(&data, mode);
    config.engine_ini = Some(engine_ini);
    config.client_ini = Some(client_ini);
    config.font_backend = Some(Box::new(FakeBackend::default()));
    let mut engine: Engine<RecordingBackend> =
        Engine::new(config, RecordingBackend::default()).expect("the engine");

    // StartupDevice: [AudioProperties] has no reverb keys, so the preview is
    // the defaults, clamped.
    let reverb = engine.reverb().preview;
    assert_eq!(
        (
            reverb.environment,
            reverb.volume,
            reverb.decay_time,
            reverb.damping
        ),
        (0, 0.0, 0.1, 1.0)
    );

    let tables = engine.load_sound_tables();
    let sound = engine.client_sound();
    assert_eq!(tables.sounds, sound.sounds.len());
    assert!(tables.sounds > 1500, "{tables:?}");
    assert!(tables.voices > 100, "{tables:?}");
    assert!(
        sound.voices.iter().filter(|p| p.utf_path.is_some()).count() > 100,
        "the profiles find their archives"
    );
    // SoundCFG.ini's [CFG].
    assert_eq!(sound.config.space_down_by, -9.0);
    assert_eq!(engine.mixer.listener.doppler_factor, 0.1);

    // A [Sound]: interface, attenuation -8; not `is_2d`, so its archetype
    // is a 3D buffer although it plays as a flat source.
    let click = engine.sound(b"hud_comm_window").expect("hud_comm_window");
    let ArchRef::Sound(id) = click.0 else {
        panic!("a [Sound]");
    };
    assert_eq!(
        engine.client_sound().sounds.get(id).unwrap().attenuation(),
        -8
    );
    assert!(engine.play_sound(click));
    let info = engine.sound_info(click).expect("its mixer archetype");
    assert_eq!(info.flags, 0x09, "a 3D buffer, mute beyond the maximum");
    assert!(info.duration_ms > 100, "{info:?}");
    engine.frame(FrameInput::idle(1.0 / 30.0), &mut Viewer);
    let instance = *engine
        .mixer
        .instances()
        .first()
        .expect("the sound has a voice");
    assert!(instance.started);
    assert_eq!(instance.volume, -800, "the table's attenuation");
    assert_eq!(engine.sounds_playing(), 1);

    // A voice line out of its profile's archive.
    let line = engine
        .voice_line(b"announcer", None)
        .expect("the announcer's first line");
    assert!(engine.play_sound(line));
    let voice = engine.sound_info(line).expect("its mixer archetype");
    assert_eq!(voice.flags, 0x11, "a voice line is 2D: pan control");
    engine.frame(FrameInput::idle(1.0 / 30.0), &mut Viewer);
    assert_eq!(engine.sounds_playing(), 2);
    assert_eq!(engine.mixer.instances().len(), 2);

    // Both end: retired, their voices and archetypes released.
    let longest = info.duration_ms.max(voice.duration_ms);
    let frames = longest / 33 + 4;
    for _ in 0..frames {
        engine.frame(FrameInput::idle(1.0 / 30.0), &mut Viewer);
    }
    assert_eq!(engine.sounds_playing(), 0);
    assert!(engine.mixer.instances().is_empty());
    assert!(engine.sound_info(click).is_none(), "the last use ended");
    assert_eq!(engine.client_sound().alive(), 0);
    println!(
        "{} [Sound] archetypes, {} voice profiles; hud_comm_window {} ms, the announcer's \
         first line {} ms",
        tables.sounds, tables.voices, info.duration_ms, voice.duration_ms
    );
}

/// PT58, decision O74: the player's voice profile `rellan_voice` finds its
/// archive (`AUDIO/rellan_voice.utf`, renamed from `trent_voice.utf`) and
/// every one of its lines is an entry of it under the renamed message's
/// hash: Mission 1's `DX_M01_0105_RELLAN` and `DX_M01_0110_RELLAN` play.
#[test]
fn the_players_voice_lines_play_from_their_archive() {
    let base = outdir();
    let (Ok(engine_ini), Ok(client_ini)) = (
        fs::read(base.join("NeuronComponents.ini")),
        fs::read(base.join("OutpostFrontier.ini")),
    ) else {
        println!("outdir has no INI files: nothing to run");
        return;
    };
    let data = base.join("data");
    if !data.join("AUDIO").is_dir() {
        println!("outdir/data is missing: nothing to run");
        return;
    }
    let mode = DisplayMode {
        width: 640,
        height: 480,
        fullscreen: false,
    };
    let mut config = EngineConfig::new(&data, mode);
    config.engine_ini = Some(engine_ini);
    config.client_ini = Some(client_ini);
    config.font_backend = Some(Box::new(FakeBackend::default()));
    let mut engine: Engine<RecordingBackend> =
        Engine::new(config, RecordingBackend::default()).expect("the engine");
    let _ = engine.load_sound_tables();

    let id = neuron_core::id::create_id(b"rellan_voice");
    assert_eq!(id, 0x8841_bc8f, "the voice the server sends for the player");
    let profile = engine
        .client_sound()
        .voices
        .get(id)
        .expect("the rellan_voice profile");
    assert_eq!(
        profile.utf_path.as_deref(),
        Some(&b"audio\\rellan_voice.utf"[..]),
        "the profile finds its archive"
    );
    let messages: Vec<u32> = profile.messages.keys().copied().collect();
    assert_eq!(messages.len(), 226);

    for name in [&b"DX_M01_0105_RELLAN"[..], b"DX_M01_0110_RELLAN"] {
        let line = engine
            .voice_line(b"rellan_voice", Some(name))
            .expect("a line of the profile");
        assert!(engine.play_sound(line), "{}", String::from_utf8_lossy(name));
        let info = engine.sound_info(line).expect("its mixer archetype");
        assert!(info.duration_ms > 500, "{info:?}");
    }
    let mut silent = Vec::new();
    for msg in messages {
        let line = engine
            .client_sound()
            .voice_line(id, msg)
            .map(neuron_client::engine::SoundId)
            .expect("a line of the profile");
        if !engine.play_sound(line) {
            silent.push(msg);
        }
    }
    assert!(silent.is_empty(), "lines with no entry: {silent:x?}");
}

/// PT58, decision O74: no `.ini` or `.thn` of the data names a voice line by
/// its spelling before the rebrand: each renamed `rellan_voice` message's
/// old name (`Rellan` read as `Trent`) is no whole token of any of them.
#[test]
fn no_data_names_the_players_old_voice_lines() {
    let data = outdir().join("data");
    let audio = data.join("AUDIO");
    if !audio.is_dir() {
        println!("outdir/data is missing: nothing to run");
        return;
    }
    let mut old = std::collections::HashSet::new();
    for entry in fs::read_dir(&audio).expect("AUDIO") {
        let path = entry.expect("an entry").path();
        let name = path
            .file_name()
            .unwrap()
            .to_string_lossy()
            .to_ascii_lowercase();
        if !(name.starts_with("voices_") && name.ends_with(".ini")) {
            continue;
        }
        let text = String::from_utf8_lossy(&fs::read(&path).expect("a voice file")).into_owned();
        for line in text.lines() {
            let line = line.split(';').next().unwrap_or_default().trim();
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let value = value.trim();
            let lower = value.to_ascii_lowercase();
            if key.trim().eq_ignore_ascii_case("msg")
                && let Some(at) = lower.find("rellan")
            {
                old.insert(format!("{}trent{}", &lower[..at], &lower[at + 6..]).into_bytes());
            }
        }
    }
    assert_eq!(old.len(), 226, "the renamed lines");
    let token = |b: u8| b.is_ascii_alphanumeric() || b == b'_' || b == b'$';
    let mut hits = Vec::new();
    let mut stack = vec![data];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(&dir).expect("a folder") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                stack.push(path);
                continue;
            }
            let ext = path
                .extension()
                .map(|e| e.to_string_lossy().to_ascii_lowercase());
            if !matches!(ext.as_deref(), Some("ini" | "thn")) {
                continue;
            }
            let bytes = fs::read(&path).expect("a file").to_ascii_lowercase();
            let mut from = 0;
            while let Some(at) = bytes[from..].windows(5).position(|w| w == b"trent") {
                let at = from + at;
                let mut start = at;
                while start > 0 && token(bytes[start - 1]) {
                    start -= 1;
                }
                let mut end = at + 5;
                while end < bytes.len() && token(bytes[end]) {
                    end += 1;
                }
                if old.contains(&bytes[start..end]) {
                    hits.push(format!(
                        "{}: {}",
                        path.display(),
                        String::from_utf8_lossy(&bytes[start..end])
                    ));
                }
                from = end;
            }
        }
    }
    assert!(hits.is_empty(), "{hits:#?}");
}

/// A camera 6000 units out on +z, looking down -z, that sees the planet.
struct Far;

impl Camera for Far {
    fn position(&mut self) -> [f32; 3] {
        [0.0, 0.0, 6000.0]
    }
    fn orientation(&mut self) -> [f32; 9] {
        [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]
    }
    fn viewport(&mut self) -> [i32; 4] {
        [0, 0, 639, 479]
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
        20_000.0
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
        [
            1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, -6000.0,
        ]
    }
}

/// The draws of one frame, each as its pipeline key and textures.
fn frame_draws(engine: &mut Engine<RecordingBackend>) -> Vec<String> {
    let before = engine.device().backend.draws.len();
    engine.frame(FrameInput::idle(1.0 / 30.0), &mut Viewer);
    engine.device().backend.draws[before..]
        .iter()
        .map(|d| format!("{:?} {:?}", d.key, d.textures))
        .collect()
}

/// An engine over `outdir/` with the Starflier loaded with its companion's
/// materials (`cv_ships.mat` and `fx\envmapbasic.mat`); `None` without
/// the data.
fn envmap_engine() -> Option<(Engine<RecordingBackend>, neuron_client::engine::ModelId)> {
    let base = outdir();
    let engine_ini = fs::read(base.join("NeuronComponents.ini")).ok()?;
    let client_ini = fs::read(base.join("OutpostFrontier.ini")).ok()?;
    let data = base.join("data");
    if !data.join("SHIPS").is_dir() {
        return None;
    }
    let mode = DisplayMode {
        width: 640,
        height: 480,
        fullscreen: false,
    };
    let mut config = EngineConfig::new(&data, mode);
    config.engine_ini = Some(engine_ini);
    config.client_ini = Some(client_ini);
    config.font_backend = Some(Box::new(FakeBackend::default()));
    let mut engine: Engine<RecordingBackend> =
        Engine::new(config, RecordingBackend::default()).expect("the engine");
    let ship = engine
        .create_model_with_materials(
            b"SHIPS\\CIVILIAN\\CV_STARFLIER\\cv_starflier.cmp",
            &[
                b"SHIPS\\CIVILIAN\\cv_ships.mat".to_vec(),
                b"fx\\envmapbasic.mat".to_vec(),
            ],
        )
        .expect("the ship");
    Some((engine, ship))
}

/// PT300: `cv_glass` is in the civil and in the utility ships' library,
/// with other colours. The library loaded first gives it to both, for as
/// long as any of the two is loaded; a model gives its files back when it
/// goes.
#[test]
fn the_first_library_gives_a_material_two_have() {
    let Some((mut engine, ship)) = envmap_engine() else {
        println!("outdir is missing: nothing to run");
        return;
    };
    // The colour the utility library gives the glass; the civil one's.
    let (utility, civil) = ([0.329, 0.467, 0.533], [0.6549, 0.5294, 0.3176]);
    let glass = |engine: &mut Engine<RecordingBackend>| {
        let before = engine.device().backend.draws.len();
        engine.frame(FrameInput::idle(1.0 / 30.0), &mut Viewer);
        let draws = &engine.device().backend.draws[before..];
        let has = |colour: [f32; 3]| {
            draws.iter().any(|d| {
                let lit = d.constants.lighting.as_ref();
                lit.is_some_and(|l| {
                    let c = l.material.diffuse();
                    (0..3).all(|i| (c[i] - colour[i]).abs() < 0.001)
                })
            })
        };
        (has(utility), has(civil))
    };
    let civil_ship = |engine: &mut Engine<RecordingBackend>| {
        let made = engine.create_model_with_materials(
            b"SHIPS\\CIVILIAN\\CV_STARFLIER\\cv_starflier.cmp",
            &[b"SHIPS\\CIVILIAN\\cv_ships.mat".to_vec()],
        );
        made.expect("the ship")
    };
    assert_eq!(glass(&mut engine), (false, true), "alone");
    engine.destroy_model(ship);
    let miner = engine
        .create_model_with_materials(
            b"SHIPS\\UTILITY\\MINING\\mining.cmp",
            &[b"SHIPS\\UTILITY\\utility_ships.mat".to_vec()],
        )
        .expect("the miner");
    engine.set_model_visible(miner, false);
    let ship = civil_ship(&mut engine);
    assert_eq!(glass(&mut engine), (true, false), "after the miner");
    engine.destroy_model(miner);
    assert_eq!(glass(&mut engine), (true, false), "the ship keeps it");
    engine.destroy_model(ship);
    civil_ship(&mut engine);
    assert_eq!(glass(&mut engine), (false, true), "loaded anew");
}

/// The draws of a frame that put a texture on the second stage.
fn second_stage_draws(draws: &[String]) -> usize {
    draws.iter().filter(|d| !d.ends_with(", None]")).count()
}

/// A hull's environment map (`GameobjSubmitDraw` and
/// `RoomControlDrawObject`): with its companion's `fx\envmapbasic.mat`
/// loaded, the name `envmapbasic` as the model's instance value and the
/// appearance's `EnvMapMaterial` over its draw put the reflection texture
/// on the second stage of the hull's draws; without them no draw has one.
#[test]
fn an_envmapped_hull_draws_its_reflection() {
    let Some((mut engine, ship)) = envmap_engine() else {
        println!("outdir is missing: nothing to run");
        return;
    };
    let plain = frame_draws(&mut engine);
    assert!(!plain.is_empty());
    assert_eq!(second_stage_draws(&plain), 0, "{plain:?}");
    engine.set_model_envmap(ship, Some(b"envmapbasic"));
    let mapped = frame_draws(&mut engine);
    println!(
        "cv_starflier: {} draws, {} with the reflection",
        mapped.len(),
        second_stage_draws(&mapped)
    );
    assert_eq!(mapped.len(), plain.len());
    assert!(second_stage_draws(&mapped) > plain.len() / 2);

    // The room's object draw (the model hidden, drawn as the room's).
    let Some((mut engine, ship)) = envmap_engine() else {
        return;
    };
    let root = engine.model_root(ship).expect("the root");
    engine.set_model_visible(ship, false);
    let room = |envmap| neuron_client::engine::RoomScene {
        objects: vec![neuron_client::engine::RoomObjectDraw {
            root,
            layer: 0,
            order: 0,
            render: 0,
            fog: false,
            lighting: None,
            shadow: None,
            envmap,
            glare: None,
            flares: Vec::new(),
        }],
        fog: None,
        characters: None,
        flashlights: Vec::new(),
    };
    engine.set_room_scene(room(false));
    let plain = frame_draws(&mut engine);
    assert!(!plain.is_empty());
    assert_eq!(second_stage_draws(&plain), 0, "{plain:?}");
    engine.set_room_scene(room(true));
    let mapped = frame_draws(&mut engine);
    assert!(
        second_stage_draws(&mapped) > plain.len() / 2,
        "the room's reflection"
    );
}

/// PT120: the player's gun at the low detail setting
/// (`BindRendererLods(ship, 1)`): each of its parts at the second level, a
/// part of one level not drawn. The binding holds for its own draw, though
/// another gun of the same archetype, whose parts share the levels, is
/// drawn before it at the first level.
#[test]
fn a_mounted_gun_is_drawn_at_the_level_its_ship_is_bound_to() {
    use neuron_client::engine::LodBind;
    use neuron_client::render::mesh::manager::DRAW_KEEP_CURRENT;
    let Some((mut engine, ship)) = envmap_engine() else {
        println!("outdir is missing: nothing to run");
        return;
    };
    engine.destroy_model(ship);
    let gun = |engine: &mut Engine<RecordingBackend>| {
        engine
            .create_model_with_materials(
                b"equipment\\models\\weapons\\li_heavy_ion_blaster.cmp",
                &[b"equipment\\models\\li_equip.mat".to_vec()],
            )
            .expect("the gun")
    };
    let first = gun(&mut engine);
    let second = gun(&mut engine);
    for (part, _, levels) in engine.model_lod_parts(first) {
        println!("{}: {levels} levels", String::from_utf8_lossy(&part));
    }
    let triangles = |engine: &mut Engine<RecordingBackend>| -> (usize, u32) {
        let before = engine.device().backend.draws.len();
        engine.frame(FrameInput::idle(1.0 / 30.0), &mut Viewer);
        let draws = &engine.device().backend.draws[before..];
        (draws.len(), draws.iter().map(|d| d.primitive_count).sum())
    };
    engine.set_model_visible(second, false);
    let fine = triangles(&mut engine);
    engine.set_model_visible(second, true);
    engine.set_model_visible(first, false);
    engine.set_model_draw(second, DRAW_KEEP_CURRENT, Some(LodBind::Child(1)));
    let coarse = triangles(&mut engine);
    println!("the first level {fine:?}, the second {coarse:?}");
    assert!(coarse.1 > 0 && coarse.1 < fine.1);
    engine.set_model_visible(first, true);
    let both = triangles(&mut engine);
    assert_eq!(both, (fine.0 + coarse.0, fine.1 + coarse.1));
}

/// A planet through the engine (the render residuals): the `SphereMesh`
/// archetype draws its faces and, with an `AtmosphereMaterial` in its
/// seventh slot, the atmosphere shell, whose material asks the engine its
/// `Field20` names for the instance's extent (`GetInstanceExtent(.., 0)`,
/// the scene engine's subtree sphere).
#[test]
fn the_engine_draws_a_planet_and_its_atmosphere() {
    let base = outdir();
    let (Ok(engine_ini), Ok(client_ini)) = (
        fs::read(base.join("NeuronComponents.ini")),
        fs::read(base.join("OutpostFrontier.ini")),
    ) else {
        println!("outdir has no INI files: nothing to run");
        return;
    };
    let data = base.join("data");
    if !data.join("SOLAR").is_dir() {
        println!("outdir/data is missing: nothing to run");
        return;
    }
    let mode = DisplayMode {
        width: 640,
        height: 480,
        fullscreen: false,
    };
    let mut config = EngineConfig::new(&data, mode);
    config.engine_ini = Some(engine_ini);
    config.client_ini = Some(client_ini);
    config.font_backend = Some(Box::new(FakeBackend::default()));
    let mut engine: Engine<RecordingBackend> =
        Engine::new(config, RecordingBackend::default()).expect("the engine");
    let library = engine
        .load_archive(b"SOLAR\\PLANETS\\PLANET_ICEMOON\\planet_icemoon.mat")
        .expect("the planet's materials");
    assert!(library.materials.is_some());
    let planet = engine
        .create_model(b"SOLAR\\PLANETS\\PLANET_ICEMOON\\planet_icemoon_1500.sph")
        .expect("the planet");
    let root = engine.model_root(planet).expect("its root").index() as usize;
    let mut host = SceneHost::new(
        std::rc::Rc::downgrade(engine.scene()),
        std::rc::Rc::clone(engine.links()),
    );
    let (radius, _) = host.instance_subtree_extent(root).expect("an extent");
    assert!(radius > 0.0, "the planet's sphere: {radius}");

    let before = engine.device().backend.draws.len();
    engine.frame(FrameInput::idle(1.0 / 30.0), &mut Far);
    let packets = engine.device().backend.draws.len() - before;
    println!("planet_icemoon_1500: radius {radius}, {packets} draw packets");
    assert_eq!(packets, 10, "the planet's faces and its atmosphere shell");
    // `AtmosphereMaterialConfig` at 0 (every detail option at 0): the
    // material library's record 1 off, so the atmosphere is not ready and
    // its shell draws nothing (`SubmitAtmosphereLock`'s early success).
    engine.apply_material_record_option(1, 0.0);
    let before = engine.device().backend.draws.len();
    engine.frame(FrameInput::idle(1.0 / 30.0), &mut Far);
    let without = engine.device().backend.draws.len() - before;
    assert!(
        without > 0 && without < packets,
        "the faces without the shell: {without} of {packets}"
    );
    // At 1 the shell is back.
    engine.apply_material_record_option(1, 1.0);
    let before = engine.device().backend.draws.len();
    engine.frame(FrameInput::idle(1.0 / 30.0), &mut Far);
    assert_eq!(engine.device().backend.draws.len() - before, packets);
    engine.destroy_model(planet);
}

/// P5.6: a space particle effect of the effect set driven through the
/// engine's particle system (`Engine::effects_host`). Started and walked,
/// it makes `gf_TLR_tube` on its first visible tick, which then lives in
/// the engine, and it steps it each frame. Killed, it winds down with its
/// run time pinned to a second. When its last reference goes, the
/// destructor cleans the effect up and releases its meshes.
#[test]
fn the_space_effects_drive_an_engine_effect() {
    use neuron_client::engine::light::ModelFog;
    use neuron_client::engine::{SceneDraw, SceneEffects};
    use neuron_client::render::effects::batch::EffectVertexBatch;
    use neuron_client::render::effects::host::ParticleVis;
    use neuron_client::render::effects::particle::{ParticleArch, ParticleEffect, start_particle};
    use neuron_client::render::effects::set::{
        EFFECT_TYPE_BUCKETS, EffectCamera, EffectHost, EffectSet, EffectTypeParams, WalkFrame,
    };
    use neuron_client::render::ff::state::FogMode;
    use neuron_core::math::{Transform, Vector};

    /// The space state's draw phase in miniature: `walks` walks of the
    /// bucket inside the particle pass.
    struct Space<'a> {
        set: &'a mut EffectSet<ParticleEffect>,
        frame: &'a WalkFrame<'a>,
        cam: &'a EffectCamera,
        batch: &'a mut EffectVertexBatch,
        walks: usize,
        reports: usize,
        fog: Option<ModelFog>,
    }
    impl SceneEffects<RecordingBackend> for Space<'_> {
        fn draw_phase(&mut self, scene: &mut SceneDraw<'_, RecordingBackend>) {
            let dt = scene.dt;
            scene.set_fog(self.fog);
            assert!(scene.particle_pass(|fx| {
                for _ in 0..self.walks {
                    self.set
                        .walk(TYPE, dt, self.cam, self.frame, self.batch, fx);
                }
                self.reports += fx.take_reports().len();
            }));
            scene.set_fog(None);
        }
    }

    struct Free;
    impl EffectHost for Free {
        fn instance_transform(&self, _instance: i32) -> Transform {
            Transform::IDENTITY
        }
        fn instance_velocity(&self, _instance: i32) -> Option<Vector> {
            None
        }
        fn watched(&self, _watch: u32) -> bool {
            false
        }
    }

    let base = outdir();
    let (Ok(engine_ini), Ok(client_ini)) = (
        fs::read(base.join("NeuronComponents.ini")),
        fs::read(base.join("OutpostFrontier.ini")),
    ) else {
        println!("outdir has no INI files: nothing to run");
        return;
    };
    let data = base.join("data");
    if !data.join("FX").is_dir() {
        println!("outdir/data is missing: nothing to run");
        return;
    }
    let mode = DisplayMode {
        width: 640,
        height: 480,
        fullscreen: false,
    };
    let mut config = EngineConfig::new(&data, mode);
    config.engine_ini = Some(engine_ini);
    config.client_ini = Some(client_ini);
    config.font_backend = Some(Box::new(FakeBackend::default()));
    let mut engine: Engine<RecordingBackend> =
        Engine::new(config, RecordingBackend::default()).expect("the engine");
    engine
        .load_effects(b"FX\\MISC\\gf_tlr_tube.ale")
        .expect("the tube's effects");
    engine
        .load_effects(b"FX\\MISC\\standardeffects.ale")
        .expect("the standard effects");

    const TYPE: usize = 5;
    let mut types = [EffectTypeParams {
        priority: 1.0,
        generic_priority: 0.0,
        radius: 40.0,
        visibility_offscreen: false,
        update_offscreen: false,
        run_time: -1.0,
        pbubble_near: 1000.0,
        pbubble_far: 2000.0,
    }; EFFECT_TYPE_BUCKETS];
    types[TYPE].run_time = -1.0;
    let frame = WalkFrame {
        host: &Free,
        types: &types,
        generic_effect_perf: 1.0,
        particles: true,
        first_person: false,
        server_paused: false,
        beam_texture: true,
        particle_lod: false,
    };
    let cam = EffectCamera {
        view: Transform::IDENTITY,
        z_near: 1.0,
        plane_x: [0.70710677, 0.0, 0.70710677],
        plane_y: [0.0, 0.8, 0.6],
        position: neuron_core::math::Vector::ZERO,
        flight_view: true,
    };
    let arch = ParticleArch {
        effect_type: TYPE,
        vis_effect: Some(ParticleVis {
            nickname: b"gf_TLR_tube".to_vec(),
            effect_crc: neuron_core::fx_data::name_hash(b"gf_TLR_tube"),
            particlefx: b"fx\\misc\\gf_tlr_tube.ale".to_vec(),
            textures: Vec::new(),
        }),
        vis_generic: None,
    };

    let mut set: EffectSet<ParticleEffect> = EffectSet::default();
    let mut effect = ParticleEffect::new(0);
    effect.base.local.translation = Vector::new(0.0, 0.0, -100.0);
    let id = set.insert(effect);
    let mut batch = EffectVertexBatch::default();
    {
        let mut fx = engine.effects_host();
        assert!(start_particle(
            &mut set,
            id,
            Some(&arch),
            &frame,
            &mut fx,
            |p| p
        ));
    }
    // One walk a frame, in the frame's draw phase: the engine leaves the
    // space-owned effect to the walk, so nothing is composed, updated or
    // drawn twice, and the walk draws it.
    let mut drawn = 0;
    let mut space = Space {
        set: &mut set,
        frame: &frame,
        cam: &cam,
        batch: &mut batch,
        walks: 1,
        reports: 0,
        fog: None,
    };
    for _ in 0..5 {
        let report = engine.frame_scene(
            FrameInput::idle(1.0 / 30.0),
            &mut Viewer,
            None,
            Some(&mut space),
        );
        drawn += report.effects;
        assert_eq!(report.unowned_effects, 0);
    }
    assert_eq!(space.reports, 0);
    assert_eq!(drawn, 5, "the walk drew the tube each frame");
    assert_eq!(engine.fx_double_calls(), 0, "one owner per effect");
    // Under the black fog of a nebula every draw of the effect takes it,
    // by each pixel's depth; none keeps it after.
    let mut fogs = |space: &mut Space<'_>| -> Vec<_> {
        let before = engine.device().backend.draws.len();
        engine.frame_scene(FrameInput::idle(1.0 / 30.0), &mut Viewer, None, Some(space));
        let draws = &engine.device().backend.draws[before..];
        draws.iter().map(|d| d.constants.fog).collect()
    };
    let clear = fogs(&mut space);
    assert!(!clear.is_empty() && clear.iter().all(Option::is_none));
    space.fog = Some(ModelFog {
        color: 0xff00_0000,
        start: 50.0,
        end: 2000.0,
    });
    let fogged = fogs(&mut space);
    assert_eq!(fogged.len(), clear.len());
    for fog in &fogged {
        let fog = fog.expect("the effect is fogged");
        assert_eq!((fog.start, fog.end), (50.0, 2000.0));
        assert_eq!(fog.table, FogMode::Linear);
        assert_eq!(fog.vertex, FogMode::None);
    }
    space.fog = None;
    assert!(fogs(&mut space).iter().all(Option::is_none));
    // Two walks in one frame compose, update and draw it a second time,
    // and the count says so.
    space.walks = 2;
    engine.frame_scene(
        FrameInput::idle(1.0 / 30.0),
        &mut Viewer,
        None,
        Some(&mut space),
    );
    space.walks = 1;
    assert_eq!(
        engine.fx_double_calls(),
        3,
        "the second compose, update and draw"
    );
    let doubled = engine.fx_double_calls();
    // An effect the engine made, in a frame whose effects are the scene's:
    // counted, neither stepped nor drawn.
    let stray = engine.create_effect(b"gf_TLR_tube").expect("the tube");
    let report = engine.frame_scene(
        FrameInput::idle(1.0 / 30.0),
        &mut Viewer,
        None,
        Some(&mut space),
    );
    assert_eq!(report.unowned_effects, 1);
    assert_eq!(report.effects, 1, "only the walk's effect is drawn");
    engine.destroy_effect(stray);
    assert!(
        set.get(id).and_then(|p| p.fx).is_some(),
        "the tube was made"
    );
    assert!(
        engine.fx_mesh_count().0 > 0,
        "the tube's mesh appearances asked for meshes"
    );
    {
        let mut fx = engine.effects_host();
        set.kill(id, &frame, &mut fx);
        assert_eq!(set.get(id).map(|p| p.run_time), Some(1.0));
        // The caller lets go; the bucket's reference keeps it until the
        // walk drops it, at the end of its second.
        set.release(id, &mut fx);
    }
    let mut space = Space {
        set: &mut set,
        frame: &frame,
        cam: &cam,
        batch: &mut batch,
        walks: 1,
        reports: 0,
        fog: None,
    };
    for _ in 0..40 {
        engine.frame_scene(
            FrameInput::idle(1.0 / 30.0),
            &mut Viewer,
            None,
            Some(&mut space),
        );
    }
    assert!(set.get(id).is_none(), "the effect ended after its second");
    assert_eq!(engine.fx_double_calls(), doubled, "one owner per effect");
    assert_eq!(engine.fx_mesh_count(), (0, 0), "its meshes were released");
}

/// `WarmUpEffectShapes` over the shipped `[Data] effect_shapes` file:
/// the beams' `code_beam` shape is found with a texture handle, a name the
/// file does not hold is not, and a file that does not open is named.
#[test]
fn the_effect_shapes_give_the_beam_texture() {
    let base = outdir();
    let (Ok(engine_ini), Ok(client_ini)) = (
        fs::read(base.join("NeuronComponents.ini")),
        fs::read(base.join("OutpostFrontier.ini")),
    ) else {
        println!("outdir has no INI files: nothing to run");
        return;
    };
    let data = base.join("data");
    let mode = DisplayMode {
        width: 640,
        height: 480,
        fullscreen: false,
    };
    let mut config = EngineConfig::new(&data, mode);
    config.engine_ini = Some(engine_ini);
    config.client_ini = Some(client_ini);
    config.font_backend = Some(Box::new(FakeBackend::default()));
    let mut engine: Engine<RecordingBackend> =
        Engine::new(config, RecordingBackend::default()).expect("the engine");
    assert_eq!(
        engine.effect_shape_handle(b"code_beam", 0),
        None,
        "not warmed up"
    );
    let notices = engine.warm_up_effect_shapes(&[
        b"fx\\effect_shapes.ini".to_vec(),
        b"fx\\no_such_shapes.ini".to_vec(),
    ]);
    assert_eq!(notices, ["fx\\no_such_shapes.ini: not loaded"]);
    let handle = engine.effect_shape_handle(b"code_beam", 0);
    assert!(handle.is_some_and(|h| h != 0), "{handle:?}");
    assert_eq!(engine.effect_shape_handle(b"no_such_shape", 0), None);
}

#[test]
fn a_scene_owner_draws_immediate_strips() {
    use neuron_client::engine::{SceneDraw, SceneEffects};
    use neuron_client::render::ff::geometry::Primitive;
    use neuron_client::ui::immediate::{capability, primitive};

    let base = outdir();
    let (Ok(engine_ini), Ok(client_ini)) = (
        fs::read(base.join("NeuronComponents.ini")),
        fs::read(base.join("OutpostFrontier.ini")),
    ) else {
        println!("outdir has no INI files: nothing to run");
        return;
    };
    let mode = DisplayMode {
        width: 640,
        height: 480,
        fullscreen: false,
    };
    let mut config = EngineConfig::new(base.join("data"), mode);
    config.engine_ini = Some(engine_ini);
    config.client_ini = Some(client_ini);
    config.font_backend = Some(Box::new(FakeBackend::default()));
    let mut engine: Engine<RecordingBackend> =
        Engine::new(config, RecordingBackend::default()).expect("the engine");

    /// One four-vertex strip in the scene, as the gate tunnel's draw makes
    /// them, when `on`.
    struct Strip {
        on: bool,
    }
    impl SceneEffects<RecordingBackend> for Strip {
        fn draw_phase(&mut self, scene: &mut SceneDraw<'_, RecordingBackend>) {
            if !self.on {
                return;
            }
            scene.immediate(|im| {
                im.disable(capability::CULL_FACE);
                im.set_depth_write(false);
                im.enable(capability::BLEND);
                im.set_blend_func(5, 6);
                im.bind_texture(0);
                im.begin(primitive::TRIANGLE_STRIP);
                for (x, y) in [(0.0, 0.0), (0.0, 1.0), (1.0, 0.0), (1.0, 1.0)] {
                    im.tex_coord(x, y);
                    im.color4f(1.0, 0.5, 0.25, 0.5);
                    im.vertex(x, y, -10.0);
                }
                im.end();
                im.enable(capability::CULL_FACE);
                im.set_depth_write(true);
                im.disable(capability::BLEND);
            });
        }
    }
    let draws = |on: bool, engine: &mut Engine<RecordingBackend>| {
        let before = engine.device().backend.draws.len();
        engine.frame_scene(
            FrameInput::idle(1.0 / 30.0),
            &mut Viewer,
            None,
            Some(&mut Strip { on }),
        );
        engine.device().backend.draws[before..].to_vec()
    };
    let _ = draws(false, &mut engine);
    let without = draws(false, &mut engine);
    let with = draws(true, &mut engine);
    assert_eq!(with.len(), without.len() + 1, "one more draw");
    assert!(
        with.iter()
            .any(|d| d.vertex_count == 4 && d.primitive == Primitive::TriangleStrip),
        "the strip's four vertices"
    );
}

/// The suns' shapes keep their 32-bit textures at the lowest texture
/// detail (`LoadSolarStarArchIni` turns pipeline state 4 on around the
/// load): `sunglow` is A8R8G8B8, as the C++ client's `texformat` record has
/// it on CI's options, and the state is restored after.
#[test]
fn the_star_shapes_load_with_32_bit_textures() {
    let base = outdir();
    let (Ok(engine_ini), Ok(client_ini)) = (
        fs::read(base.join("NeuronComponents.ini")),
        fs::read(base.join("OutpostFrontier.ini")),
    ) else {
        println!("outdir has no INI files: nothing to run");
        return;
    };
    let mode = DisplayMode {
        width: 640,
        height: 480,
        fullscreen: false,
    };
    let mut config = EngineConfig::new(base.join("data"), mode);
    config.engine_ini = Some(engine_ini);
    config.client_ini = Some(client_ini);
    config.font_backend = Some(Box::new(FakeBackend::default()));
    let mut engine: Engine<RecordingBackend> =
        Engine::new(config, RecordingBackend::default()).expect("the engine");
    engine.apply_high_detail_textures(0.0);
    let allow = |e: &Engine<RecordingBackend>| {
        e.device()
            .state
            .pipeline(PipelineProperty::TextureAllow32Bit)
    };
    assert_eq!(allow(&engine), 0);
    assert!(engine.load_star_shapes(b"solar\\stararch.ini"));
    assert_eq!(allow(&engine), 0, "restored");
    assert_eq!(
        engine.star_shape_format(b"sunglow"),
        Some(PixelFormat::A8R8G8B8)
    );
}

/// `GameCameraClear` (D2037): the space camera clears with its colour,
/// black without one; behind the letterbox a colour that is not black
/// goes into the camera's viewport after a black clear of the surface.
#[test]
fn the_space_camera_clears_with_its_colour() {
    let base = outdir();
    let (Ok(engine_ini), Ok(client_ini)) = (
        fs::read(base.join("NeuronComponents.ini")),
        fs::read(base.join("OutpostFrontier.ini")),
    ) else {
        println!("outdir has no INI files: nothing to run");
        return;
    };
    let mode = DisplayMode {
        width: 640,
        height: 480,
        fullscreen: false,
    };
    let mut config = EngineConfig::new(base.join("data"), mode);
    config.engine_ini = Some(engine_ini);
    config.client_ini = Some(client_ini);
    config.font_backend = Some(Box::new(FakeBackend::default()));
    let mut engine: Engine<RecordingBackend> =
        Engine::new(config, RecordingBackend::default()).expect("the engine");
    let clears = |engine: &mut Engine<RecordingBackend>, clear: Option<CameraClear>| {
        let before = engine.device().backend.clears.len();
        let input = FrameInput {
            clear,
            ..FrameInput::idle(1.0 / 30.0)
        };
        engine.frame(input, &mut Viewer);
        engine.device().backend.clears[before..]
            .iter()
            .map(|c| (c.flags.0, c.color))
            .collect::<Vec<_>>()
    };
    let target_depth = ClearFlags::TARGET | ClearFlags::DEPTH;
    let first = |v: &[(u32, u32)]| v.first().copied();
    assert_eq!(
        first(&clears(&mut engine, None)),
        Some((target_depth, 0xFF00_0000))
    );
    // 10, 40, 80: a system's `space_color`.
    let colour = [10, 40, 80];
    let packed = 0xFF0A_2850;
    let open = clears(
        &mut engine,
        Some(CameraClear {
            colour,
            letterbox: false,
        }),
    );
    assert_eq!(first(&open), Some((target_depth, packed)));
    assert!(!open.contains(&(ClearFlags::TARGET, packed)), "{open:x?}");
    let barred = clears(
        &mut engine,
        Some(CameraClear {
            colour,
            letterbox: true,
        }),
    );
    assert_eq!(
        barred[..2],
        [(target_depth, 0xFF00_0000), (ClearFlags::TARGET, packed)]
    );
    // A black colour clears once, behind the bars too.
    let black = clears(
        &mut engine,
        Some(CameraClear {
            colour: [0; 3],
            letterbox: true,
        }),
    );
    assert_eq!(first(&black), Some((target_depth, 0xFF00_0000)));
    assert!(!black.contains(&(ClearFlags::TARGET, 0xFF00_0000)));
}

/// The owner's glass domes (2026-12-01): `freeport7_space_dome`'s glass
/// (`space_girder01_op`, `DcDtOcOtTwo`, a batched material) draws right
/// after its model, as `DrawSpaceObject` flushes the batcher when the
/// render manager drew the object: through the model pass's depth test
/// and under its lights. The frame's last flush, after the interface with
/// depth off, drew it before, over everything and unlit.
#[test]
fn a_models_batched_glass_draws_with_the_model() {
    let base = outdir();
    let (Ok(engine_ini), Ok(client_ini)) = (
        fs::read(base.join("NeuronComponents.ini")),
        fs::read(base.join("OutpostFrontier.ini")),
    ) else {
        println!("outdir has no INI files: nothing to run");
        return;
    };
    let data = base.join("data");
    if !data.join("SOLAR").is_dir() {
        println!("outdir/data is missing: nothing to run");
        return;
    }
    let mode = DisplayMode {
        width: 640,
        height: 480,
        fullscreen: false,
    };
    let mut config = EngineConfig::new(&data, mode);
    config.engine_ini = Some(engine_ini);
    config.client_ini = Some(client_ini);
    config.font_backend = Some(Box::new(FakeBackend::default()));
    let mut engine: Engine<RecordingBackend> =
        Engine::new(config, RecordingBackend::default()).expect("the engine");
    engine
        .load_archive(b"SOLAR\\freeport7.mat")
        .expect("the dome's materials");
    let dome = engine
        .create_model(b"SOLAR\\MISC\\space_dome_dmg.cmp")
        .expect("the dome");

    let before = engine.device().backend.draws.len();
    engine.frame(FrameInput::idle(1.0 / 30.0), &mut Far);
    let (count, glass): (usize, Vec<_>) = {
        let device = engine.device();
        let draws = &device.backend.draws[before..];
        let glass = draws
            .iter()
            .filter(|d| d.key.blend.is_some() && !d.constants.pretransformed)
            .map(|d| d.key)
            .collect();
        (draws.len(), glass)
    };
    println!("{count} draws, {} blended", glass.len());
    assert!(!glass.is_empty(), "the dome's glass and trees blend");
    for key in &glass {
        assert!(
            key.depth.is_some(),
            "a blended face of the dome is depth tested: {key:?}"
        );
    }
    engine.destroy_model(dome);
}

/// The owner's bar glass and hangar panels (2026-12-02): a room object's
/// batched faces (the dome's glass, `DcDtOcOtTwo`) draw when the room's
/// opaque pass ends (`RoomBatcherEnd`'s `FlushAll`), through the room
/// camera's depth test. The frame's last flush, after the interface with
/// depth off, drew them before, over everything.
#[test]
fn a_room_objects_batched_glass_draws_in_the_room_pass() {
    let base = outdir();
    let (Ok(engine_ini), Ok(client_ini)) = (
        fs::read(base.join("NeuronComponents.ini")),
        fs::read(base.join("OutpostFrontier.ini")),
    ) else {
        println!("outdir has no INI files: nothing to run");
        return;
    };
    let data = base.join("data");
    if !data.join("SOLAR").is_dir() {
        println!("outdir/data is missing: nothing to run");
        return;
    }
    let mode = DisplayMode {
        width: 640,
        height: 480,
        fullscreen: false,
    };
    let mut config = EngineConfig::new(&data, mode);
    config.engine_ini = Some(engine_ini);
    config.client_ini = Some(client_ini);
    config.font_backend = Some(Box::new(FakeBackend::default()));
    let mut engine: Engine<RecordingBackend> =
        Engine::new(config, RecordingBackend::default()).expect("the engine");
    engine
        .load_archive(b"SOLAR\\freeport7.mat")
        .expect("the dome's materials");
    let dome = engine
        .create_model(b"SOLAR\\MISC\\space_dome_dmg.cmp")
        .expect("the dome");
    // Drawn only as a room object.
    engine.set_model_visible(dome, false);
    let root = engine.model_root(dome).expect("the dome's root");
    engine.set_room_scene(neuron_client::engine::RoomScene {
        objects: vec![neuron_client::engine::RoomObjectDraw {
            root,
            layer: 0,
            order: 0,
            render: 0,
            fog: false,
            lighting: None,
            shadow: None,
            envmap: false,
            glare: None,
            flares: Vec::new(),
        }],
        fog: None,
        characters: None,
        flashlights: Vec::new(),
    });
    let before = engine.device().backend.draws.len();
    let report = engine.frame(FrameInput::idle(1.0 / 30.0), &mut Viewer);
    assert_eq!(report.room_objects, 1);
    let glass: Vec<_> = {
        let device = engine.device();
        device.backend.draws[before..]
            .iter()
            .filter(|d| d.key.blend.is_some() && !d.constants.pretransformed)
            .map(|d| d.key)
            .collect()
    };
    println!("{} blended", glass.len());
    assert!(!glass.is_empty(), "the dome's glass blends");
    for key in &glass {
        assert!(
            key.depth.is_some(),
            "a blended face of the room object is depth tested: {key:?}"
        );
    }
    engine.set_room_scene(neuron_client::engine::RoomScene::default());
    engine.destroy_model(dome);
}

/// The owner's missing hits and explosions (2026-12-02): a visual effect's
/// first reference (`VisEffectArchAddRef`, as `ParticleEffect::start_effect`
/// makes it before `CreateEffect`) loads its `.ale` and its texture
/// libraries, so the effect library knows the effect; nothing else loads
/// them. A hull hit's vis (`gf_br_hull_impact01`, two `.txm`) is unknown
/// before and created after; the last release keeps the library.
#[test]
fn a_visual_effects_first_reference_loads_its_ale_and_textures() {
    use neuron_client::render::effects::host::ParticleVis;
    let base = outdir();
    let (Ok(engine_ini), Ok(client_ini)) = (
        fs::read(base.join("NeuronComponents.ini")),
        fs::read(base.join("OutpostFrontier.ini")),
    ) else {
        println!("outdir has no INI files: nothing to run");
        return;
    };
    let data = base.join("data");
    if !data.join("FX").is_dir() {
        println!("outdir/data is missing: nothing to run");
        return;
    }
    let mode = DisplayMode {
        width: 640,
        height: 480,
        fullscreen: false,
    };
    let mut config = EngineConfig::new(&data, mode);
    config.engine_ini = Some(engine_ini);
    config.client_ini = Some(client_ini);
    config.font_backend = Some(Box::new(FakeBackend::default()));
    let mut engine: Engine<RecordingBackend> =
        Engine::new(config, RecordingBackend::default()).expect("the engine");
    let vis = ParticleVis {
        nickname: b"gf_br_hull_impact01".to_vec(),
        effect_crc: (-189_004_341_i32).cast_unsigned(),
        particlefx: b"fx\\hull_hits\\gf_br_hull_impact01.ale".to_vec(),
        textures: vec![b"fx\\kioncannon.txm".to_vec(), b"fx\\sarma.txm".to_vec()],
    };
    assert!(
        engine.create_effect(b"gf_br_hull_impact01").is_err(),
        "no .ale is loaded before a reference"
    );
    assert_eq!(engine.vis_add_ref(&vis), Vec::<String>::new());
    let effect = engine
        .create_effect(b"gf_br_hull_impact01")
        .expect("the hit, from its .ale");
    engine.destroy_effect(effect);
    // A second reference loads nothing again; the last release keeps the
    // effect library (`AleLibRelease` unloads nothing).
    assert_eq!(engine.vis_add_ref(&vis), Vec::<String>::new());
    engine.vis_release(&vis);
    engine.vis_release(&vis);
    let again = engine
        .create_effect(b"gf_br_hull_impact01")
        .expect("still known");
    engine.destroy_effect(again);
    // An `.ale` that does not load is reported (a texture library that
    // does not open is an empty cache entry, as the reference's cache
    // keeps it).
    let missing = ParticleVis {
        nickname: b"no_such_vis".to_vec(),
        effect_crc: 1,
        particlefx: b"fx\\no_such.ale".to_vec(),
        textures: vec![b"fx\\no_such.txm".to_vec()],
    };
    let reports = engine.vis_add_ref(&missing);
    assert_eq!(reports.len(), 1, "{reports:?}");
    assert!(reports[0].contains("Failed to load fx\\no_such.ale"));
}

/// A character's body is its owner's to walk (`FCharacterObject::Update`,
/// D1712): the engine's frames leave a playing character body as it is,
/// and `walk_character` walks it by the time it is given.
#[test]
fn the_frame_leaves_a_character_body_to_its_owner() {
    let data = outdir().join("data");
    let (Ok(engine_ini), Ok(client_ini)) = (
        fs::read(outdir().join("NeuronComponents.ini")),
        fs::read(outdir().join("OutpostFrontier.ini")),
    ) else {
        println!("outdir/ has no data: nothing to load");
        return;
    };
    let mode = DisplayMode {
        width: 1024,
        height: 768,
        fullscreen: false,
    };
    let mut config = EngineConfig::new(&data, mode);
    config.engine_ini = Some(engine_ini);
    config.client_ini = Some(client_ini);
    config.font_backend = Some(Box::new(FakeBackend::default()));
    let mut engine: Engine<RecordingBackend> =
        Engine::new(config, RecordingBackend::default()).expect("the engine");
    let meshes = [
        Some(b"CHARACTERS\\BODIES\\br_bartender_body.dfm".to_vec()),
        None,
        None,
        None,
    ];
    let body = engine
        .create_character_deformable(&meshes, false)
        .expect("the character body")
        .id;
    let (animations, names) = engine
        .load_animations(b"CHARACTERS\\ANIMATIONS\\bodygenericmale.anm")
        .expect("the body animations");
    let played = names.iter().any(|name| {
        engine
            .play_deformable_animation(body, animations, name, true)
            .is_ok_and(|id| {
                engine
                    .animation()
                    .playback(id)
                    .is_some_and(|p| !p.typed.is_empty())
            })
    });
    assert!(played, "an animation binds tracks on the body");
    let poses = |engine: &mut Engine<RecordingBackend>| -> Vec<[f32; 12]> {
        let instance = engine.deformable_mut(body).expect("the body");
        instance
            .parts
            .iter()
            .filter_map(|p| p.lod.as_ref())
            .flat_map(|h| h.bones.iter().map(|b| b.local))
            .collect()
    };
    let before = poses(&mut engine);
    for _ in 0..3 {
        engine.frame(FrameInput::idle(1.0 / 30.0), &mut Viewer);
    }
    assert_eq!(
        poses(&mut engine),
        before,
        "the frames walk no character body"
    );
    assert!(engine.walk_character(body, 0.25), "the playing body walks");
    let after = poses(&mut engine);
    assert!(
        before.iter().zip(&after).any(|(a, b)| a != b),
        "its owner's walk moves its bones"
    );
}

/// PT43: `high_detail_textures` at 0 (the client-oracle job's
/// `PerfOptions.ini`, every option applied at 0) caps the textures an
/// archive loads at 128 x 128 (`ApplyHighDetailTextures`: texture slot 4 =
/// 0x80, `SelectTextureMipLevels` at the load); at 1 they load whole. The
/// docking ring's `solar_mat_ring.mat` holds five DDS textures (`MIPS`):
/// three 128 x 128 with 6 levels and two 256 x 256 with 7, each chain
/// ending at 4 x 4. The DDS path (`TextureLibrary.cpp:1208`) creates
/// `MipLevels - skip` levels from the first one that fits: at 0 every
/// texture is 128 x 128 with 6 levels (128 to 4), at 1 the 256 ones keep
/// their 7 (256 to 4).
#[test]
fn high_detail_textures_caps_the_loaded_textures_at_128() {
    let base = outdir();
    let (Ok(engine_ini), Ok(client_ini)) = (
        fs::read(base.join("NeuronComponents.ini")),
        fs::read(base.join("OutpostFrontier.ini")),
    ) else {
        println!("outdir has no INI files: nothing to run");
        return;
    };
    let data = base.join("data");
    if !data.join("SOLAR").join("solar_mat_ring.mat").is_file() {
        println!("outdir/data has no SOLAR/solar_mat_ring.mat: nothing to run");
        return;
    }
    let sizes = |value: f32| {
        let mode = DisplayMode {
            width: 640,
            height: 480,
            fullscreen: false,
        };
        let mut config = EngineConfig::new(&data, mode);
        config.engine_ini = Some(engine_ini.clone());
        config.client_ini = Some(client_ini.clone());
        config.font_backend = Some(Box::new(FakeBackend::default()));
        let mut engine: Engine<RecordingBackend> =
            Engine::new(config, RecordingBackend::default()).expect("the engine");
        engine.apply_high_detail_textures(value);
        let before: Vec<_> = engine.device().textures.iter().map(|(h, _)| h).collect();
        engine
            .load_archive(b"SOLAR\\solar_mat_ring.mat")
            .expect("the ring's materials");
        // Each new texture's levels, largest first, and its format.
        let mut textures: Vec<(Vec<(u32, u32)>, PixelFormat)> = engine
            .device()
            .textures
            .iter()
            .filter(|(h, _)| !before.contains(h))
            .map(|(_, t)| {
                let levels = (0..t.level_count())
                    .filter_map(|l| t.layout(l).map(|l| (l.width, l.height)))
                    .collect();
                (levels, t.format)
            })
            .collect();
        textures.sort_unstable_by_key(|(levels, _)| levels.clone());
        textures
    };
    let chain = |from: u32| -> Vec<(u32, u32)> {
        std::iter::successors(Some(from), |&s| (s > 4).then_some(s / 2))
            .map(|s| (s, s))
            .collect()
    };
    let low = sizes(0.0);
    let high = sizes(1.0);
    for (label, textures) in [("0", &low), ("1", &high)] {
        for (levels, format) in textures {
            println!(
                "solar_mat_ring.mat at {label}: {} levels {levels:?} {format:?}",
                levels.len()
            );
        }
    }
    let low_levels: Vec<_> = low.iter().map(|(l, _)| l.clone()).collect();
    let high_levels: Vec<_> = high.iter().map(|(l, _)| l.clone()).collect();
    assert_eq!(low_levels, vec![chain(128); 5], "capped at 128, 6 levels");
    assert_eq!(
        high_levels,
        [chain(128), chain(128), chain(128), chain(256), chain(256)],
        "whole at 1: 6 and 7 levels"
    );
}

/// PT61: a character's parts are found by name from its root bone
/// (`FCharacterObject::FindPart`, `CompoundInstanceFindFirstName`), as
/// the scene scripts' `GetHardpointXform` type 2 asks for them: the
/// body's bones and the head's.
#[test]
fn a_character_bodys_parts_are_found_by_name() {
    let data = outdir().join("data");
    let (Ok(engine_ini), Ok(client_ini)) = (
        fs::read(outdir().join("NeuronComponents.ini")),
        fs::read(outdir().join("OutpostFrontier.ini")),
    ) else {
        println!("outdir/ has no data: nothing to load");
        return;
    };
    let mode = DisplayMode {
        width: 1024,
        height: 768,
        fullscreen: false,
    };
    let mut config = EngineConfig::new(&data, mode);
    config.engine_ini = Some(engine_ini);
    config.client_ini = Some(client_ini);
    config.font_backend = Some(Box::new(FakeBackend::default()));
    let mut engine: Engine<RecordingBackend> =
        Engine::new(config, RecordingBackend::default()).expect("the engine");
    let meshes = [
        Some(b"CHARACTERS\\BODIES\\br_bartender_body.dfm".to_vec()),
        Some(b"CHARACTERS\\HEADS\\br_bartender_head.dfm".to_vec()),
        Some(b"CHARACTERS\\HANDS\\benchmarkmalehandleft.dfm".to_vec()),
        Some(b"CHARACTERS\\HANDS\\benchmarkmalehandright.dfm".to_vec()),
    ];
    let body = engine
        .create_character_deformable(&meshes, false)
        .expect("the character body")
        .id;
    let root = engine.deformable_root(body);
    assert!(root.is_some(), "the body has a root bone");
    let scene = engine.scene().borrow();
    for name in [
        &b"Body_Head"[..],
        b"Root",
        b"LowerTorso",
        b"body_neck",
        b"Eye IK Left",
        b"Spine3",
    ] {
        let part = scene.find_first_name(root, name);
        assert!(part.is_some(), "{} found", String::from_utf8_lossy(name));
        assert!(
            scene
                .instance_name(part)
                .0
                .is_some_and(|n| n.eq_ignore_ascii_case(name))
        );
    }
}

/// P6.8 (D1115): a body an interface control draws (the comm's talking
/// head) is left out of the frame's deformable pass and drawn by the
/// control through [`DrawHost::draw_deformable`] in the interface pass, its
/// camera the control's.
#[test]
fn an_interface_body_draws_in_the_interface_pass() {
    use neuron_client::engine::DeformableId;
    use neuron_client::ui::tree::{ACTIVE, DrawHost, NodeId, Ui, VISIBLE, Widget};
    let data = outdir().join("data");
    let (Ok(engine_ini), Ok(client_ini)) = (
        fs::read(outdir().join("NeuronComponents.ini")),
        fs::read(outdir().join("OutpostFrontier.ini")),
    ) else {
        println!("outdir/ has no data: nothing to load");
        return;
    };
    let mode = DisplayMode {
        width: 1024,
        height: 768,
        fullscreen: false,
    };
    let mut config = EngineConfig::new(&data, mode);
    config.engine_ini = Some(engine_ini);
    config.client_ini = Some(client_ini);
    config.font_backend = Some(Box::new(FakeBackend::default()));
    let mut engine: Engine<RecordingBackend> =
        Engine::new(config, RecordingBackend::default()).expect("the engine");
    let meshes = [
        Some(b"CHARACTERS\\BODIES\\br_bartender_body.dfm".to_vec()),
        None,
        None,
        None,
    ];
    let _ = engine.load_archive(b"CHARACTERS\\BODIES\\br_bartender_body.dfm");
    let body = engine
        .create_character_deformable(&meshes, false)
        .expect("the character body")
        .id;
    let report = engine.frame(FrameInput::idle(1.0 / 30.0), &mut Viewer);
    assert_eq!(report.deformables, 1, "the frame draws an owner's body");

    /// Draws its body through its own camera, looking at it from 3 away.
    struct Portrait {
        body: DeformableId,
        drawn: bool,
    }
    impl Widget for Portrait {
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
        fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
            self
        }
        fn draw(&mut self, ui: &mut Ui, _id: NodeId, host: &mut dyn DrawHost) {
            let mut camera = neuron_client::ui::camera::Camera::new(ui.camera.surface);
            camera.set_viewport([100, 100, 399, 399]);
            camera.set_near_far(0.5, 50.0);
            camera.set_half_fov_x(35.0);
            camera.set_world(
                neuron_core::math::Matrix::IDENTITY,
                neuron_core::math::Vector::new(0.0, 1.0, 3.0),
            );
            host.draw_deformable(self.body, &camera);
            self.drawn = true;
        }
    }
    engine.instances().set_deformable_ui(body, true);
    let ui = engine.ui_mut().expect("the UI manager");
    let node = ui.alloc(Some(Box::new(Portrait { body, drawn: false })));
    ui.base_create(node, None);
    ui.register(node);
    ui.node_mut(node).expect("the node").flags |= ACTIVE | VISIBLE;
    let before = engine.device().backend.draws.len();
    let report = engine.frame(FrameInput::idle(1.0 / 30.0), &mut Viewer);
    let draws = engine.device().backend.draws.len() - before;
    assert_eq!(
        report.deformables, 0,
        "the frame leaves the interface's body"
    );
    let ui = engine.ui_mut().expect("the UI manager");
    assert!(
        ui.widget::<Portrait>(node).is_some_and(|p| p.drawn),
        "the control drew"
    );
    assert!(draws > 0, "the body's parts draw in the interface pass");
    // Unmarked, the frame draws it again.
    engine.instances().set_deformable_ui(body, false);
    let report = engine.frame(FrameInput::idle(1.0 / 30.0), &mut Viewer);
    assert_eq!(report.deformables, 1);
}

/// `LoadFlashlightTextures` at the gameflow base's entry and
/// `DrawFlashlightFlares` after the room's translucent pass: `fx\efx.txm`'s
/// "shine" and "bulb" records are held, and a room flashlight with a glow
/// draws two additive quads (its shine, then its bulb) over them, without
/// depth writes; releasing them drops both records.
#[test]
fn a_room_flashlight_draws_its_shine_and_bulb() {
    let base = outdir();
    let (Ok(engine_ini), Ok(client_ini)) = (
        fs::read(base.join("NeuronComponents.ini")),
        fs::read(base.join("OutpostFrontier.ini")),
    ) else {
        println!("outdir has no INI files: nothing to run");
        return;
    };
    let data = base.join("data");
    if !data.join("FX").is_dir() {
        println!("outdir/data is missing: nothing to run");
        return;
    }
    let mode = DisplayMode {
        width: 640,
        height: 480,
        fullscreen: false,
    };
    let mut config = EngineConfig::new(&data, mode);
    config.engine_ini = Some(engine_ini);
    config.client_ini = Some(client_ini);
    config.font_backend = Some(Box::new(FakeBackend::default()));
    let mut engine: Engine<RecordingBackend> =
        Engine::new(config, RecordingBackend::default()).expect("the engine");
    engine.load_flashlight_textures();
    assert_eq!(
        engine.instances().flashlight_textures_loaded(),
        (true, true)
    );
    engine.set_room_scene(neuron_client::engine::RoomScene {
        flashlights: vec![neuron_client::engine::RoomFlare {
            pos: [0.0, 0.0, -10.0],
            axis: [0.0, 0.0, 1.0],
            glow: [1.0, 0.5, 0.25],
            blend: [1.0, 1.0, 1.0],
            glow_size: 2.0,
            bulb_size: 0.5,
            cone_outer: 0.0,
            cone_inner: 0.0,
        }],
        ..Default::default()
    });
    let before = engine.device().backend.draws.len();
    let report = engine.frame(FrameInput::idle(1.0 / 30.0), &mut Viewer);
    assert_eq!(report.room_flares, 1);
    let flares: Vec<_> = {
        let device = engine.device();
        device.backend.draws[before..]
            .iter()
            .filter(|d| format!("{:?}", d.key.blend).starts_with("Some((One, One"))
            .map(|d| (d.key, d.textures))
            .collect()
    };
    println!("{flares:?}");
    assert_eq!(flares.len(), 2, "the shine and the bulb");
    for (key, textures) in &flares {
        assert!(
            matches!(key.depth, Some((_, false))),
            "a flare writes no depth: {key:?}"
        );
        assert!(textures[0].is_some(), "a flare is textured: {textures:?}");
    }
    assert_ne!(
        flares[0].1[0], flares[1].1[0],
        "the shine and bulb textures differ"
    );
    // An object's own flashlights (`DrawTranslucent`) draw in the
    // translucent pass, before the room's.
    engine
        .load_archive(b"SOLAR\\freeport7.mat")
        .expect("the dome's materials");
    let dome = engine
        .create_model(b"SOLAR\\MISC\\space_dome_dmg.cmp")
        .expect("the dome");
    engine.set_model_visible(dome, false);
    let root = engine.model_root(dome).expect("the dome's root");
    let flare = neuron_client::engine::RoomFlare {
        pos: [0.0, 0.0, -10.0],
        axis: [0.0, 0.0, 1.0],
        glow: [1.0, 0.5, 0.25],
        blend: [1.0, 1.0, 1.0],
        glow_size: 2.0,
        bulb_size: 0.5,
        cone_outer: 0.0,
        cone_inner: 0.0,
    };
    engine.set_room_scene(neuron_client::engine::RoomScene {
        objects: vec![neuron_client::engine::RoomObjectDraw {
            root,
            layer: 0,
            order: 0,
            render: 0,
            fog: false,
            lighting: None,
            shadow: None,
            envmap: false,
            glare: None,
            flares: vec![flare; 2],
        }],
        ..Default::default()
    });
    let before = engine.device().backend.draws.len();
    let report = engine.frame(FrameInput::idle(1.0 / 30.0), &mut Viewer);
    assert_eq!((report.room_object_flares, report.room_flares), (2, 0));
    let additive = engine.device().backend.draws[before..]
        .iter()
        .filter(|d| {
            format!("{:?}", d.key.blend).starts_with("Some((One, One")
                && matches!(d.key.depth, Some((_, false)))
                && d.textures[0].is_some()
        })
        .count();
    assert!(additive >= 2, "the object's shines and bulbs: {additive}");
    engine.destroy_model(dome);
    engine.release_flashlight_textures();
    assert_eq!(
        engine.instances().flashlight_textures_loaded(),
        (false, false)
    );
    engine.set_room_scene(neuron_client::engine::RoomScene::default());
}

/// The effect pass's depth test: after the room pass (`RoomControlDraw`'s
/// effects pass) the particles keep the room's `LESS`; in a frame without
/// a room the pass sets `SpaceEffectsDrawFrame`'s `LESSEQUAL`. Both write
/// no depth.
#[test]
fn the_effect_pass_keeps_the_rooms_depth_test() {
    let base = outdir();
    let (Ok(engine_ini), Ok(client_ini)) = (
        fs::read(base.join("NeuronComponents.ini")),
        fs::read(base.join("OutpostFrontier.ini")),
    ) else {
        println!("outdir has no INI files: nothing to run");
        return;
    };
    let data = base.join("data");
    if !data.join("FX").is_dir() {
        println!("outdir/data is missing: nothing to run");
        return;
    }
    let mode = DisplayMode {
        width: 640,
        height: 480,
        fullscreen: false,
    };
    let mut config = EngineConfig::new(&data, mode);
    config.engine_ini = Some(engine_ini);
    config.client_ini = Some(client_ini);
    config.font_backend = Some(Box::new(FakeBackend::default()));
    let mut engine: Engine<RecordingBackend> =
        Engine::new(config, RecordingBackend::default()).expect("the engine");
    let _ = engine.load_archive(b"FX\\ENGINES\\gf_br_csv_engine01.ale");
    let _ = engine.load_archive(b"FX\\efx.txm");
    let names = engine
        .load_effects(b"FX\\ENGINES\\gf_br_csv_engine01.ale")
        .expect("the engine effect");
    let effect = engine
        .create_effect(names.first().expect("an effect"))
        .expect("the effect is made");
    let mut at = [0.0f32; 12];
    at[0] = 1.0;
    at[4] = 1.0;
    at[8] = 1.0;
    at[11] = -20.0;
    engine.set_effect_transform(effect, &at);
    // The particles' draws: blended, without depth writes.
    let compares = |engine: &mut Engine<RecordingBackend>| {
        let mut seen = std::collections::BTreeSet::new();
        for _ in 0..10 {
            let before = engine.device().backend.draws.len();
            engine.frame(FrameInput::idle(1.0 / 30.0), &mut Viewer);
            for d in &engine.device().backend.draws[before..] {
                if d.key.blend.is_some()
                    && let Some((compare, false)) = d.key.depth
                {
                    seen.insert(format!("{compare:?}"));
                }
            }
        }
        seen.into_iter().collect::<Vec<_>>()
    };
    let without = compares(&mut engine);
    engine
        .load_archive(b"SOLAR\\freeport7.mat")
        .expect("the dome's materials");
    let dome = engine
        .create_model(b"SOLAR\\MISC\\space_dome_dmg.cmp")
        .expect("the dome");
    engine.set_model_visible(dome, false);
    let root = engine.model_root(dome).expect("the dome's root");
    // Any room object makes the room pass run.
    engine.set_room_scene(neuron_client::engine::RoomScene {
        objects: vec![neuron_client::engine::RoomObjectDraw {
            root,
            layer: 0,
            order: 0,
            render: 0,
            fog: false,
            lighting: None,
            shadow: None,
            envmap: false,
            glare: None,
            flares: Vec::new(),
        }],
        ..Default::default()
    });
    let with = compares(&mut engine);
    println!("without a room {without:?}, with one {with:?}");
    assert_eq!(
        without,
        ["LessEqual"],
        "no room: SpaceEffectsDrawFrame's LESSEQUAL"
    );
    assert_eq!(
        with,
        ["Less"],
        "after the room pass the particles keep LESS"
    );
    engine.set_room_scene(neuron_client::engine::RoomScene::default());
    engine.destroy_model(dome);
}

/// A [`Viewer`] whose view holds only what lies left of its axis.
struct LeftOnly;

impl Camera for LeftOnly {
    fn position(&mut self) -> [f32; 3] {
        Viewer.position()
    }
    fn orientation(&mut self) -> [f32; 9] {
        Viewer.orientation()
    }
    fn viewport(&mut self) -> [i32; 4] {
        Viewer.viewport()
    }
    fn half_fov_x_deg(&mut self) -> f32 {
        Viewer.half_fov_x_deg()
    }
    fn fov_y_deg(&mut self) -> f32 {
        Viewer.fov_y_deg()
    }
    fn z_near(&mut self) -> f32 {
        Viewer.z_near()
    }
    fn z_far(&mut self) -> f32 {
        Viewer.z_far()
    }
    fn aspect(&mut self) -> f32 {
        Viewer.aspect()
    }
    fn x_scale_over_near(&mut self) -> f64 {
        Viewer.x_scale_over_near()
    }
    fn y_scale_over_near(&mut self) -> f64 {
        Viewer.y_scale_over_near()
    }
    fn project(&mut self, world: [f32; 3], out: &mut [f32; 3]) -> i32 {
        Viewer.project(world, out)
    }
    fn unproject(&mut self, out: &mut [f32; 3], x: f32, y: f32) {
        Viewer.unproject(out, x, y);
    }
    fn classify_sphere(&mut self, center: [f32; 3], radius: f32) -> i32 {
        if center[0] - radius < 0.0 { 4 } else { 2 }
    }
    fn view_transform(&mut self) -> [f32; 12] {
        Viewer.view_transform()
    }
}

/// `RoomControlDraw`'s effects pass: of the scripts' effects the frame draws
/// those `set_room_effects` lists, in its order whatever order they were
/// made in, and leaves out one whose bounds lie outside the camera's view
/// (`FLightsCameraParticles::Draw`); an unlisted one is not drawn.
#[test]
fn a_rooms_effects_draw_in_the_rooms_order() {
    let base = outdir();
    let (Ok(engine_ini), Ok(client_ini)) = (
        fs::read(base.join("NeuronComponents.ini")),
        fs::read(base.join("OutpostFrontier.ini")),
    ) else {
        println!("outdir has no INI files: nothing to run");
        return;
    };
    let data = base.join("data");
    if !data.join("FX").is_dir() {
        println!("outdir/data is missing: nothing to run");
        return;
    }
    let mode = DisplayMode {
        width: 640,
        height: 480,
        fullscreen: false,
    };
    let mut config = EngineConfig::new(&data, mode);
    config.engine_ini = Some(engine_ini);
    config.client_ini = Some(client_ini);
    config.font_backend = Some(Box::new(FakeBackend::default()));
    let mut engine: Engine<RecordingBackend> =
        Engine::new(config, RecordingBackend::default()).expect("the engine");
    let _ = engine.load_archive(b"FX\\efx.txm");
    let names = engine
        .load_effects(b"FX\\ENGINES\\gf_br_csv_engine01.ale")
        .expect("the engine effect");
    let crc = neuron_core::fx_data::name_hash(names.first().expect("an effect"));
    // One effect left of the camera's axis and one right of it, told apart
    // by their draws' vertices: the right one has run for less time and
    // has fewer particles.
    let mut made = |x: f32, ticks: usize| {
        let effect = engine.create_effect_crc(crc).expect("the effect is made");
        let mut at = [0.0f32; 12];
        at[0] = 1.0;
        at[4] = 1.0;
        at[8] = 1.0;
        at[9] = x;
        at[11] = -20.0;
        engine.set_effect_transform_slot(effect, 1, &at);
        for _ in 0..ticks {
            engine.tick_effect(effect, 1.0 / 30.0);
        }
        effect
    };
    let left = made(-40.0, 10);
    let right = made(40.0, 2);
    // The particles' draws: blended, without depth writes.
    let mut draws = |list: &[neuron_client::engine::EffectId], camera: &mut dyn Camera| {
        engine.set_room_effects(list.to_vec());
        let before = engine.device().backend.draws.len();
        let report = engine.frame(FrameInput::idle(0.0), camera);
        let vertices: Vec<u32> = engine.device().backend.draws[before..]
            .iter()
            .filter(|d| d.key.blend.is_some() && matches!(d.key.depth, Some((_, false))))
            .map(|d| d.vertex_count)
            .collect();
        (report.effects, vertices)
    };
    assert_eq!(draws(&[], &mut Viewer), (0, Vec::new()), "none listed");
    let (_, l) = draws(&[left], &mut Viewer);
    let (_, r) = draws(&[right], &mut Viewer);
    assert!(!l.is_empty() && !r.is_empty() && l != r, "{l:?} {r:?}");
    assert_eq!(
        draws(&[left, right], &mut Viewer),
        (2, [l.clone(), r.clone()].concat())
    );
    assert_eq!(
        draws(&[right, left], &mut Viewer),
        (2, [r, l.clone()].concat())
    );
    assert_eq!(
        draws(&[right, left], &mut LeftOnly),
        (1, l),
        "the right one is out of view"
    );
}

/// `RoomControlDraw`'s layer walk holds the characters (`FCharacterObject`
/// is a room object): a listed character's body draws inside the room pass
/// among the room's objects, by signed layer and then its place in
/// `G_RoomObjects`, and the deformable pass leaves it alone. With the body
/// placed after the dome in the list its first draw comes after the dome's
/// first; placed before, before it; on a layer below, before it too.
#[test]
fn a_rooms_character_draws_in_the_layer_walk() {
    let data = outdir().join("data");
    let (Ok(engine_ini), Ok(client_ini)) = (
        fs::read(outdir().join("NeuronComponents.ini")),
        fs::read(outdir().join("OutpostFrontier.ini")),
    ) else {
        println!("outdir/ has no data: nothing to load");
        return;
    };
    let mode = DisplayMode {
        width: 1024,
        height: 768,
        fullscreen: false,
    };
    let mut config = EngineConfig::new(&data, mode);
    config.engine_ini = Some(engine_ini);
    config.client_ini = Some(client_ini);
    config.font_backend = Some(Box::new(FakeBackend::default()));
    let mut engine: Engine<RecordingBackend> =
        Engine::new(config, RecordingBackend::default()).expect("the engine");
    // The body's own materials (its `.dfm`'s library).
    let _ = engine.load_archive(b"CHARACTERS\\BODIES\\br_bartender_body.dfm");
    let meshes = [
        Some(b"CHARACTERS\\BODIES\\br_bartender_body.dfm".to_vec()),
        None,
        None,
        None,
    ];
    let body = engine
        .create_character_deformable(&meshes, false)
        .expect("the character body")
        .id;
    // In front of the frame's camera.
    engine.set_deformable_transform(
        body,
        &neuron_core::math::Transform::new(
            neuron_core::math::Matrix::IDENTITY,
            neuron_core::math::Vector::new(0.0, -1.0, -5.0),
        ),
    );
    engine
        .load_archive(b"SOLAR\\freeport7.mat")
        .expect("the dome's materials");
    let dome = engine
        .create_model(b"SOLAR\\MISC\\space_dome_dmg.cmp")
        .expect("the dome");
    engine.set_model_visible(dome, false);
    let root = engine.model_root(dome).expect("the dome's root");
    let dome_draw = |order| neuron_client::engine::RoomObjectDraw {
        root,
        layer: 0,
        order,
        render: 0,
        fog: false,
        lighting: None,
        shadow: None,
        envmap: false,
        glare: None,
        flares: Vec::new(),
    };
    let character = |layer, order| neuron_client::engine::RoomCharacterDraw {
        body,
        lods: Some([0, 0, 0, 0]),
        layer,
        order,
        shadow: None,
        fog: false,
        lighting: None,
    };
    // A frame's draws, each with its first texture, after a few frames
    // that settle the body's levels.
    let frame = |engine: &mut Engine<RecordingBackend>, scene: neuron_client::engine::RoomScene| {
        engine.set_room_scene(scene);
        for _ in 0..5 {
            engine.frame(FrameInput::idle(1.0 / 30.0), &mut Viewer);
        }
        let before = engine.device().backend.draws.len();
        let report = engine.frame(FrameInput::idle(1.0 / 30.0), &mut Viewer);
        let textures: Vec<_> = engine.device().backend.draws[before..]
            .iter()
            .map(|d| format!("{:?}", d.textures[0]))
            .collect();
        (report, textures)
    };
    let only_body = frame(
        &mut engine,
        neuron_client::engine::RoomScene {
            characters: Some(vec![character(0, 0)]),
            ..Default::default()
        },
    );
    assert_eq!(
        (only_body.0.room_characters, only_body.0.deformables),
        (1, 1),
        "the room pass draws the listed body once"
    );
    let body_textures: std::collections::BTreeSet<_> = only_body
        .1
        .iter()
        .filter(|t| t.as_str() != "None")
        .cloned()
        .collect();
    assert!(!body_textures.is_empty(), "the body draws textured");
    // With a shadow height the body's fixed blob shadow draws first
    // (`RoomControlDrawShadow` with the flag), once its texture is loaded:
    // one blended quad on the plane 0.05 above the height.
    engine
        .load_archive(b"FX\\efx.txm")
        .expect("the shadow's texture");
    let bone = engine.deformable_root(body).expect("the first bone");
    let shaded = frame(
        &mut engine,
        neuron_client::engine::RoomScene {
            characters: Some(vec![neuron_client::engine::RoomCharacterDraw {
                shadow: Some((bone, -2.0)),
                ..character(0, 0)
            }]),
            ..Default::default()
        },
    );
    assert_eq!(shaded.0.room_character_shadows, 1);
    assert_eq!(shaded.1.len(), only_body.1.len() + 1, "one more draw");
    assert_eq!(shaded.1[1..], only_body.1[..], "before the body's");
    let only_dome = frame(
        &mut engine,
        neuron_client::engine::RoomScene {
            objects: vec![dome_draw(0)],
            characters: Some(Vec::new()),
            ..Default::default()
        },
    );
    let dome_textures: std::collections::BTreeSet<_> = only_dome
        .1
        .iter()
        .filter(|t| t.as_str() != "None" && !body_textures.contains(*t))
        .cloned()
        .collect();
    assert!(!dome_textures.is_empty(), "the dome draws its own textures");
    // The first draw of each in a frame of both.
    let firsts = |engine: &mut Engine<RecordingBackend>, dome_order, layer, body_order| {
        let (_, draws) = frame(
            engine,
            neuron_client::engine::RoomScene {
                objects: vec![dome_draw(dome_order)],
                characters: Some(vec![character(layer, body_order)]),
                ..Default::default()
            },
        );
        let first = |set: &std::collections::BTreeSet<String>| {
            draws.iter().position(|t| set.contains(t)).expect("drawn")
        };
        (first(&dome_textures), first(&body_textures))
    };
    let (dome_first, body_first) = firsts(&mut engine, 0, 0, 1);
    assert!(
        dome_first < body_first,
        "after the dome in the list: drawn after it"
    );
    let (dome_first, body_first) = firsts(&mut engine, 1, 0, 0);
    assert!(
        body_first < dome_first,
        "before the dome in the list: drawn before it"
    );
    let (dome_first, body_first) = firsts(&mut engine, 0, -1, 5);
    assert!(body_first < dome_first, "on a lower layer: drawn before it");
    engine.set_room_scene(neuron_client::engine::RoomScene::default());
    engine.destroy_model(dome);
}

/// The waypoint's marker (`FClientSolarGameobj::Slot188`, PT277): the
/// shipped nav point drawn over the scene's depth, once filled in the
/// marker's colour and once as the outline, and as itself again without it.
#[test]
fn a_waypoint_marker_draws_filled_then_outlined_over_the_depth() {
    use neuron_client::engine::ModelMarker;
    use neuron_client::render::ff::device::DrawPacket;
    use neuron_client::render::ff::draw::TopologyType;
    use neuron_client::render::ff::state::Compare;
    let Some((mut engine, ship)) = envmap_engine() else {
        println!("outdir is missing: nothing to run");
        return;
    };
    engine.set_model_visible(ship, false);
    let point = engine
        .create_model(b"interface\\hud\\3dnavpoint.3db")
        .expect("the nav point");
    let draws = |engine: &mut Engine<RecordingBackend>| {
        let before = engine.device().backend.draws.len();
        engine.frame(FrameInput::idle(1.0 / 30.0), &mut Viewer);
        engine.device().backend.draws[before..].to_vec()
    };
    let own = draws(&mut engine);
    let marker = ModelMarker {
        color: [0xce, 0x5a, 0xff, 0xff],
        outline: Some([0xff, 0x80, 0xff, 0xff]),
        size: 4.0,
    };
    engine.set_model_marker(point, Some(marker));
    // The triangles or lines, the depth state and the size of each draw.
    let shape = |d: &DrawPacket| {
        let lines = matches!(d.key.topology, TopologyType::Line);
        (lines, d.key.depth, d.constants.world[0])
    };
    let over = Some((Compare::Always, true));
    let both = draws(&mut engine);
    assert_eq!(
        both.iter().map(shape).collect::<Vec<_>>(),
        [(false, over, 4.0), (true, over, 4.0)],
        "the fill, then the outline"
    );
    assert_eq!(both[0].primitive_count, own[0].primitive_count);
    // The outline off; a faded marker is blended.
    engine.set_model_marker(
        point,
        Some(ModelMarker {
            color: [0xce, 0x5a, 0xff, 0x40],
            outline: None,
            size: 1.0,
        }),
    );
    let faded = draws(&mut engine);
    assert_eq!(faded.len(), 1);
    assert_eq!(faded[0].constants.world[0], 1.0);
    assert!(faded[0].key.blend.is_some());
    engine.set_model_marker(point, None);
    let again = draws(&mut engine);
    assert_eq!(
        again.iter().map(shape).collect::<Vec<_>>(),
        own.iter().map(shape).collect::<Vec<_>>()
    );
    assert_eq!(again[0].key.depth, Some((Compare::LessEqual, true)));
}

/// PT295: the waypoint's marker has no lights of its own, so the ambient
/// light the draw before it left colours it. A nebula's shell and clouds,
/// drawn before the near objects, leave it white, and the marker shows its
/// full colour whatever the planets before them were lit by.
#[test]
fn a_marker_after_a_nebula_shows_its_full_colour() {
    use neuron_client::engine::{
        FanFog, FanRun, ModelMarker, ModelPass, SceneDrain, SceneDraw, SceneEffects,
    };
    /// `D3DRS_AMBIENT`.
    const AMBIENT: u32 = 0x8B;
    /// A nebula out of view: neither sheets nor clouds.
    struct Nebula(bool);
    impl SceneEffects<RecordingBackend> for Nebula {
        fn draw_phase(&mut self, _: &mut SceneDraw<'_, RecordingBackend>) {}
        fn scene_drain(&mut self, _: &mut dyn Camera) -> SceneDrain {
            SceneDrain {
                bolts: self.0.then_some(FanRun {
                    fans: Vec::new(),
                    fog: FanFog::Keep,
                    alpha_ref: None,
                    leaves_white: true,
                }),
                ..SceneDrain::default()
            }
        }
    }
    let Some((mut engine, ship)) = envmap_engine() else {
        println!("outdir is missing: nothing to run");
        return;
    };
    engine.set_model_visible(ship, false);
    let point = engine
        .create_model(b"interface\\hud\\3dnavpoint.3db")
        .expect("the nav point");
    engine.set_model_pass(point, Some((ModelPass::Near, 1.0)));
    let marker = ModelMarker {
        color: [0xce, 0x5a, 0xff, 0xff],
        outline: None,
        size: 1.0,
    };
    engine.set_model_marker(point, Some(marker));
    let mut ambient = |nebula: bool| {
        {
            let mut side = engine.render();
            neuron_client::render::material::MaterialServices::set_render_state(
                &mut side.stack,
                AMBIENT,
                0xff33_3333,
            );
        }
        let before = engine.device().backend.draws.len();
        engine.frame_scene(
            FrameInput::idle(1.0 / 30.0),
            &mut Viewer,
            None,
            Some(&mut Nebula(nebula)),
        );
        let draws = &engine.device().backend.draws[before..];
        assert_eq!(draws.len(), 1, "the marker");
        let lighting = draws[0].constants.lighting.as_ref().expect("lit");
        lighting.ambient
    };
    let (dim, full) = (ambient(false), ambient(true));
    assert_ne!(dim, full);
    assert_eq!(full.0, 0xffff_ffff);
}

/// [`Far`] with so narrow a view that the planet fills it: the sphere's
/// finest level.
struct Close;

impl Camera for Close {
    fn position(&mut self) -> [f32; 3] {
        Far.position()
    }
    fn orientation(&mut self) -> [f32; 9] {
        Far.orientation()
    }
    fn viewport(&mut self) -> [i32; 4] {
        Far.viewport()
    }
    fn half_fov_x_deg(&mut self) -> f32 {
        Far.half_fov_x_deg()
    }
    fn fov_y_deg(&mut self) -> f32 {
        Far.fov_y_deg()
    }
    fn z_near(&mut self) -> f32 {
        Far.z_near()
    }
    fn z_far(&mut self) -> f32 {
        Far.z_far()
    }
    fn aspect(&mut self) -> f32 {
        Far.aspect()
    }
    fn x_scale_over_near(&mut self) -> f64 {
        10_000.0
    }
    fn y_scale_over_near(&mut self) -> f64 {
        10_000.0
    }
    fn project(&mut self, _: [f32; 3], _: &mut [f32; 3]) -> i32 {
        0
    }
    fn unproject(&mut self, _: &mut [f32; 3], _: f32, _: f32) {}
    fn classify_sphere(&mut self, centre: [f32; 3], radius: f32) -> i32 {
        Far.classify_sphere(centre, radius)
    }
    fn view_transform(&mut self) -> [f32; 12] {
        Far.view_transform()
    }
}

/// `SolarSpheresApplyDetail` (PT276): a planet's sphere takes the detail
/// slider's tessellation level and distance scale; a hull has no sphere.
#[test]
fn a_planets_sphere_takes_the_detail_slider() {
    let Some((mut engine, ship)) = envmap_engine() else {
        println!("outdir is missing: nothing to run");
        return;
    };
    let planet = engine
        .create_model_with_materials(
            b"solar\\planets\\planet_crater\\planet_crater_800.sph",
            &[b"solar\\planets\\planet_crater\\planet_crater.mat".to_vec()],
        )
        .expect("the planet");
    engine.set_model_visible(ship, false);
    let triangles = |engine: &mut Engine<RecordingBackend>| {
        let before = engine.device().backend.draws.len();
        engine.frame(FrameInput::idle(1.0 / 30.0), &mut Close);
        engine.device().backend.draws[before..]
            .iter()
            .map(|d| d.primitive_count)
            .sum::<u32>()
    };
    let new = triangles(&mut engine);
    engine.set_model_sphere_detail(ship, 7, 3.0);
    assert_eq!(triangles(&mut engine), new);
    engine.set_model_sphere_detail(planet, 7, 3.0);
    let coarse = triangles(&mut engine);
    engine.set_model_sphere_detail(planet, 10, 1.0);
    let fine = triangles(&mut engine);
    println!("the planet: {new} triangles, {coarse} coarse, {fine} fine");
    assert!(coarse < new && new < fine, "{coarse} {new} {fine}");
}
