//! One frame of the engine in the reference's order (work package P4.16).
//!
//! The reference's frame is `WinMain`'s loop (`UpdateClientTiming`,
//! `PumpMessages`, `TickClientFrame`) and the current client state's
//! update, which begins, draws and presents its own frame
//! (`client_frame_tick.cpp`, `gameflow.cpp`'s `UpdateGameflowBaseFrame`,
//! `space_state.cpp`'s update). [`Engine::frame`] runs the engine's part
//! of it:
//!
//! 1. Input: the mouse model's frame update over the platform and its
//!    queued events, then the caller's routed key and character messages,
//!    into the UI manager (`MouseDispatchEvents`, the Win3D input handler).
//!    The game routes its input during the message pump instead, as the
//!    reference's `PumpMessages` does (`game_app::input_router`), and
//!    gives the frame its mouse ([`Engine::frame_with_mouse`]), whose
//!    update runs in step 6.
//! 2. `Win3DUpdateAll`: the UI manager's update.
//! 3. The state's world tick: the scene scripts' timelines, the
//!    deformable models with something on their lists advanced as the
//!    game's character objects advance them (`MixerWalk` under the root
//!    bone, the tree updated and the bones' transforms handed over, the
//!    list swept; [`super::deform_anim`]), the particle
//!    effects' transforms and update (at most a tenth of a second, as
//!    `SpaceEffectsDrawFrame` clamps it; the mesh factory's new meshes
//!    are loaded and placed after it, D493), the client's sound tick
//!    (`TickClientSoundMixer` and the mixer's tick, unless the caller's
//!    state ran it, [`FrameInput::sounds_ticked`], with the reverb the
//!    scripts set; [`super::sound`]), then
//!    `TickMaterialAnimationPlayback` (the texture library's playbacks and
//!    the material animations).
//! 4. `BeginClientRenderFrame`: the dither and mip-filter states of
//!    `TryBeginFrame`.
//! 5. The clear (`ClearWin3DBuffers(0x4100)` after a black clear colour),
//!    the frame's camera (`Win3DApplyCamera`), then the scene: the backdrop and the star sphere through
//!    `FLAppearance`, the models' instance trees through the render manager
//!    (`RenderInstance`, each drawn model's batched faces flushed right
//!    after it, as `DrawSpaceObject` does for rank 3 and up), the deformable models (`IDeformable::Draw`), the
//!    particle effects between `BeginDraw` and `EndDraw` (the particle part
//!    of `SpaceEffectsDrawFrame`: `LESSEQUAL` and no dithering around it,
//!    the `BATCH_PARTICLES` option handed to `SetUseMaterialBatcher`; the
//!    child effects draw as their appearances' children and the mesh
//!    appearances' meshes through the render manager). A frame whose owner
//!    draws its scene's effects ([`Engine::frame_scene`], the space state)
//!    runs that owner's draw phase here instead ([`super::SceneEffects`]):
//!    every effect is then the owner's walk's, which steps and draws it in
//!    one pass as `SpaceEffectsDrawFrame` does, and step 3 leaves it alone.
//!    Last the full-screen picture a state asked for (`Image::Draw`, the
//!    intro menu's logo; [`super::screen_image`]).
//! 6. `ClearWin3DBuffers(0x100)`, `Win3DSetDepthFunc(4)`, `Win3DDrawAll`
//!    through the engine's draw host ([`super::ui_host::UiHost`]: the
//!    immediate-mode layer, the line batchers, the control meshes with
//!    their tints and window views, the button montage's icons, the
//!    rich-text tiles, the font atlas's overlay flush and the IME's overlay
//!    pass, with the engine's game options), the screen-quad lists the
//!    draw left, and last `MouseFrameUpdate`: the game's mouse read (with
//!    [`Engine::frame_with_mouse`]) and the software cursor drawn
//!    (`DrawCursor`).
//! 7. `EndClientRenderScene`: the batcher's `FlushAll(1)` and the render
//!    states the next frame starts from; then `PresentClientRenderFrame`.
//!
//! Stubbed, recorded in the P4.16 row of design/README.md: the sound
//! mixer's tick (its sources are the game's, P5.5), the local server's
//! tick and the state machine (P5.1, P5.3), the game's own scene order
//! (the space and room cameras' `DrawScene`, P5.4, P5.9, of which the
//! frame keeps the camera's application), the fade, and the frame clock
//! (the caller's `game_app::timing`).

use std::rc::Rc;

use neuron_core::diag::tick_profile::{self, ClientTickSection};

use crate::input::mouse::{MousePlatform, MouseRead, MouseTaker};
use crate::render::appearance::{AppearanceServices, Camera, MeshView};
use crate::render::ff::device::{Backend, ClearFlags};
use crate::render::mesh::manager::DRAW_PICK_SWITCH;
use crate::render::stack::{StackAppearance, draw_deformable_counted};
use crate::ui::message::Input;
use crate::ui::quad_batch::{FfQuadDevice, QuadBatcher, QuadDevice};
use crate::ui::tree::Ui;
use crate::ui::win3d_immediate::{FfPipeline, Win3dLayer, capability, rs};

use super::light::camera_rewrite;
use super::scene_fx::{SceneDraw, SceneEffects};
use super::ui_host::UiHost;
use super::{EffectServices, Engine, FxCall, FxOwner, RenderSide, apply_extents};

/// `D3DRS_DITHERENABLE`.
/// `D3DRS_AMBIENT`.
pub(super) const RS_AMBIENT: u32 = 0x8B;
/// `D3DRS_LIGHTING` and `D3DRS_CULLMODE`.
const RS_LIGHTING: u32 = 0x89;
const RS_CULLMODE: u32 = 0x16;
/// `D3DRS_SPECULARENABLE`.
const RS_SPECULARENABLE: u32 = 0x1D;
/// `D3DRS_ZENABLE`.
pub(super) const RS_ZENABLE: u32 = 7;
/// `D3DRS_FOGENABLE`.
const RS_FOGENABLE: u32 = 28;
/// `D3DRS_FOGCOLOR`, `FOGTABLEMODE`, `FOGSTART`, `FOGEND` and
/// `FOGVERTEXMODE`.
const RS_FOGCOLOR: u32 = 0x22;
const RS_FOGTABLEMODE: u32 = 0x23;
const RS_FOGSTART: u32 = 0x24;
const RS_FOGEND: u32 = 0x25;
const RS_FOGVERTEXMODE: u32 = 0x8C;
/// The packed white `AMBIENT`.
const AMBIENT_WHITE: u32 = 0xFFFF_FFFF;
/// `D3DCMP_LESS`.
const CMP_LESS: u32 = 2;
/// `D3DBLEND_SRCALPHA`, `D3DBLEND_INVSRCALPHA`.
const BLEND_SRC_ALPHA: u32 = 5;
const BLEND_INV_SRC_ALPHA: u32 = 6;
/// `D3DRS_ALPHAREF`.
const RS_ALPHAREF: u32 = 0x18;
/// `D3DRS_ZWRITEENABLE`.
pub(super) const RS_ZWRITEENABLE: u32 = 14;
const RS_DITHERENABLE: u32 = 26;
/// `D3DTSS_MIPFILTER`.
const TSS_MIPFILTER: u32 = 18;
/// The longest step the effects take (`SpaceEffectsDrawFrame`'s clamp).
const EFFECT_DT_MAX: f32 = 0.1;
/// `ClearWin3DBuffers(0x4100)`'s clear colour, opaque black.
const CLEAR_BLACK: u32 = 0xFF00_0000;

/// What the caller hands one frame.
pub struct FrameInput<'a> {
    /// The capped frame time (`GetClientFrameTimeCapped`).
    pub delta_seconds: f64,
    /// The frame's timestamp in milliseconds, for the mouse model.
    pub frame_ms: u32,
    /// The mouse device; `None` skips the mouse model's update.
    pub mouse: Option<&'a mut dyn MousePlatform>,
    /// The key and character messages the router gave the UI.
    pub ui_input: Vec<Input>,
    /// The caller ran `Win3DUpdateAll` this frame itself, at its place in
    /// the game's frame (`TickClientFrame`, before the local server and the
    /// state's update): step 2 is then skipped.
    pub ui_updated: bool,
    /// The caller's state ran the client's sound tick this frame itself
    /// ([`Engine::tick_client_sound_mixer`], `TickClientSoundMixer` at its
    /// place in the state's update): step 3 then moves the manager's clock
    /// and hands the reverb over without ticking the sounds again.
    pub sounds_ticked: bool,
    /// The caller's states tick the material and texture animations
    /// themselves ([`Engine::tick_material_animation_playback`],
    /// `TickMaterialAnimationPlayback` where the reference's states call
    /// it), so step 3 leaves them; otherwise (a caller without game
    /// states: the model viewer, the engine's tests) step 3 ticks them
    /// with the frame's time.
    pub materials_ticked_by_states: bool,
    /// The fade to draw over the interface (`DrawFade`), or none.
    pub fade: Option<FadeOverlay>,
    /// The space camera's clear (`GameCameraClear`), or none for the
    /// black clear.
    pub clear: Option<CameraClear>,
}

/// `GameCameraClear`'s inputs: the camera's clear colour (`+0xe9` to
/// `+0xeb`) and whether the letterbox shows (`IsLetterboxVisible`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CameraClear {
    pub colour: [u8; 3],
    pub letterbox: bool,
}

impl CameraClear {
    /// The colour bytes times the double 1/255, stored as floats, packed
    /// opaque as `Win3DSetPipelineClearColor` packs them.
    fn argb(colour: [u8; 3]) -> u32 {
        let [r, g, b] = colour.map(|c| (f64::from(c) * (1.0 / 255.0)) as f32);
        crate::ui::win3d_immediate::pack_color4f(r, g, b, 1.0)
    }
}

/// `DrawFade(camera)`'s inputs: the fade's colour and level
/// (`G_FadeColour`, `G_FadeLevel`) and the camera's viewport (left, top,
/// right, bottom), or `None` for the whole surface.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FadeOverlay {
    pub colour: [f32; 3],
    pub level: f32,
    pub rect: Option<[i32; 4]>,
}

/// `kFadeOpaqueThreshold`: at and above it the fade covers the screen.
const FADE_OPAQUE_THRESHOLD: f32 = 0.999;

/// `DrawFade`: nothing unless the level is above 0 (a NaN draws nothing);
/// the 2D projection and the whole surface's viewport; blending only
/// while the fade is see-through; no culling, depth test or depth write;
/// the colour with the level as alpha over the camera's rectangle (the
/// surface without one), each corner half a pixel outward, wound
/// clockwise from the top left; then the depth test back on and the depth
/// write restored. Culling and blending stay as the fade left them.
fn draw_fade<B: Backend>(
    layer: &mut Win3dLayer,
    pipe: &mut FfPipeline<'_, B>,
    surface: (u32, u32),
    fade: &FadeOverlay,
) {
    use crate::ui::immediate::{capability, primitive};
    // Only a level strictly above 0 draws: 0, a negative level and a NaN
    // do not.
    if fade.level.is_nan() || fade.level <= 0.0 {
        return;
    }
    layer.set_ortho_2d(pipe);
    layer.set_viewport(pipe, None);
    if fade.level < FADE_OPAQUE_THRESHOLD {
        layer.enable(pipe, capability::BLEND);
        layer.set_blend_func(pipe, 5, 6);
    } else {
        layer.disable(pipe, capability::BLEND);
    }
    layer.disable(pipe, capability::CULL_FACE);
    layer.disable(pipe, capability::DEPTH_TEST);
    layer.set_depth_write(pipe, 0);
    let [left, top, right, bottom] = fade.rect.unwrap_or([
        0,
        0,
        i32::try_from(surface.0).unwrap_or(i32::MAX),
        i32::try_from(surface.1).unwrap_or(i32::MAX),
    ]);
    #[allow(clippy::cast_precision_loss)]
    let (l, t, r, b) = (left as f32, top as f32, right as f32, bottom as f32);
    let [red, green, blue] = fade.colour;
    layer.color4f(red, green, blue, fade.level);
    layer.begin(primitive::QUADS);
    layer.vertex(l - 0.5, t - 0.5, 0.0);
    layer.vertex(r + 0.5, t - 0.5, 0.0);
    layer.vertex(r + 0.5, b + 0.5, 0.0);
    layer.vertex(l - 0.5, b + 0.5, 0.0);
    layer.end(pipe);
    layer.enable(pipe, capability::DEPTH_TEST);
    layer.set_depth_write(pipe, 1);
}

impl FrameInput<'_> {
    /// A frame of `delta_seconds` with no input.
    #[must_use]
    pub fn idle(delta_seconds: f64) -> FrameInput<'static> {
        FrameInput {
            delta_seconds,
            frame_ms: 0,
            mouse: None,
            ui_input: Vec::new(),
            ui_updated: false,
            sounds_ticked: false,
            materials_ticked_by_states: false,
            fade: None,
            clear: None,
        }
    }
}

/// The mouse a frame reads after the interface's draw and draws the
/// cursor at, as `Win3DDrawAll` ends with `MouseFrameUpdate`: the game's
/// mouse model on its window (`platform::window::Window` on Windows). The
/// events the update queues are the caller's to route before the next
/// frame (`MouseDispatchEvents` at the start of `PumpMessages`).
pub trait FrameMouse {
    /// `MouseFrameUpdate`'s reads at the frame's millisecond stamp; `take`
    /// may take the read's motion ([`InterfaceLook::mouse_frame`]).
    fn frame_update(&mut self, frame_ms: u32, take: MouseTaker<'_>);
    /// The software cursor in surface pixels.
    fn cursor(&self) -> (i32, i32);
}

/// A look around that a held mouse button gives the game (walk mode's,
/// `base_walk.cpp`), over the interface's pass of the frame and the
/// mouse's.
pub trait InterfaceLook {
    /// `FBaseWalkInterfaceDraw`: the opacity `Win3DDrawAll` draws the
    /// interface at, the cursor not included.
    fn opacity(&mut self, ui: &mut Ui) -> f32;
    /// `BaseWalkMouseFrame`: the look at the mouse's read; the cursor to
    /// put back when it took the motion.
    fn mouse_frame(&mut self, ui: &mut Ui, read: &MouseRead) -> Option<(i32, i32)>;
}

/// What one frame did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FrameReport {
    /// UI events handled (mouse and routed).
    pub ui_events: usize,
    /// Registry entries the UI update walked.
    pub ui_nodes: usize,
    /// Scene scripts ticked.
    pub scripts: usize,
    /// Effects updated and drawn.
    pub effects: usize,
    /// Engine-made effects a scene-effects frame left alone (none in the
    /// game: every space effect is the walk's).
    pub unowned_effects: usize,
    /// Model instance trees drawn (the backdrop and star sphere included).
    /// The scene owner's backdrop fans drawn ([`SceneEffects::backdrop_fans`]).
    pub backdrop_fans: usize,
    pub models: usize,
    /// Room objects drawn ([`Engine::set_room_scene`]).
    pub room_objects: usize,
    /// Room objects drawn as a star sphere or a backdrop (render mode 1 or 2).
    pub room_backdrops: usize,
    /// Room objects drawn with at least one light linked.
    pub room_lit_objects: usize,
    /// Room objects drawn with their blob shadow ([`RoomObjectDraw::shadow`]).
    pub room_shadows: usize,
    /// The room's characters' shadows drawn (`DrawFixedShadows`).
    pub room_character_shadows: usize,
    /// The room's flashlights whose flares were drawn.
    pub room_flares: usize,
    /// The room objects' own flashlights drawn in the translucent pass
    /// ([`RoomObjectDraw::flares`]).
    pub room_object_flares: usize,
    /// The room's characters ([`RoomScene::characters`]), drawn or not.
    pub room_characters: usize,
    /// The room's characters drawn with their own lighting
    /// (`RoomControlLightObject`).
    pub room_lit_characters: usize,
    /// Deformable models drawn.
    /// Room objects drawn with the room's glare light.
    pub room_glared_objects: usize,
    pub deformables: usize,
    /// Deformable models the camera's view holds (`DrawInstanceParts`'s
    /// level 3 or more).
    pub deformables_in_view: usize,
    /// Deformable models whose parts submitted triangles.
    pub deformables_visible: usize,
    /// The triangles the deformable models submitted.
    pub deformable_triangles: u64,
    /// Deformable models whose animation advanced.
    pub animations: usize,
    /// Sources in the client's playing list after the sound tick.
    pub sounds: usize,
    /// Screen-quad lists flushed after the interface's draw.
    pub quad_lists: usize,
    /// Draw packets of the interface pass (the controls, their meshes,
    /// the text and the cursor).
    pub ui_draws: usize,
    /// Control instances the interface submitted.
    pub ui_meshes: usize,
    /// Rich-text tiles the interface drew.
    pub ui_tiles: usize,
    /// Button montage icons the interface queued.
    pub ui_montage_icons: usize,
    /// Whether the software cursor was drawn.
    pub cursor: bool,
    /// Tiles of the full-screen picture drawn ([`Engine::draw_screen_image`]).
    pub screen_image_tiles: usize,
}

/// `EndSceneHalf`'s states through the immediate-mode layer: fog off,
/// depth write on, blending off, the depth test on, `LESSEQUAL`, back
/// faces culled.
pub(super) fn end_scene<B: Backend>(layer: &mut Win3dLayer, pipe: &mut FfPipeline<'_, B>) {
    layer.disable(pipe, capability::FOG);
    layer.set_depth_write(pipe, 1);
    layer.disable(pipe, capability::BLEND);
    layer.enable(pipe, capability::DEPTH_TEST);
    layer.set_depth_func(pipe, 4);
    layer.enable(pipe, capability::CULL_FACE);
}

/// `RoomBatcherEnd` with the room's sink (`FRoomBatcherSink`): every
/// bin flushed now, after the room's opaque pass, each record's object
/// lit as it was drawn (fog off, then `ApplyObjectLighting`'s fog
/// enable, lights and ambient for the tagged object); then the sink
/// off and the translucent bin out of the flush order.
/// An entry of the room pass's layer walk: a room object or a listed
/// character, by index.
#[derive(Clone, Copy, Debug)]
enum RoomEntry {
    Object(usize),
    Character(usize),
}

fn room_batcher_end<B: Backend + 'static>(
    lights: &mut super::lights::EngineLights,
    services: &mut StackAppearance<'_, B>,
    objects: &[super::RoomObjectDraw],
    characters: &[super::RoomCharacterDraw],
    view: neuron_core::math::Transform,
) {
    use crate::render::material::MaterialServices;
    use std::cell::RefCell;
    use std::rc::Rc;
    let tagged: Vec<(bool, Option<super::light::ModelLighting>)> = objects
        .iter()
        .map(|o| (o.fog, o.lighting.clone()))
        .chain(characters.iter().map(|c| (c.fog, c.lighting.clone())))
        .collect();
    let registry = Rc::new(RefCell::new(std::mem::take(lights)));
    let hook_registry = Rc::clone(&registry);
    let hook =
        move |stack: &mut crate::render::stack::RenderStack<B>, tag: usize, _context: usize| {
            MaterialServices::set_render_state(stack, RS_FOGENABLE, 0);
            let Some((fog, lighting)) = tag.checked_sub(1).and_then(|i| tagged.get(i)) else {
                return;
            };
            MaterialServices::set_render_state(stack, RS_FOGENABLE, u32::from(*fog));
            if let Some(lighting) = lighting {
                let mut registry = hook_registry.borrow_mut();
                let pipe = &mut stack.shading.device.lights;
                registry.clear_registered(pipe);
                for (key, data) in &lighting.lights {
                    pipe.set_light(*key, camera_rewrite(*data, &view));
                    registry.link(pipe, *key);
                }
                MaterialServices::set_render_state(stack, RS_AMBIENT, lighting.ambient);
                if lighting.unlit {
                    MaterialServices::set_render_state(stack, RS_LIGHTING, 0);
                }
            }
        };
    let _ = services
        .stack
        .with_batcher(|b, _| b.set_record_hook(Some(Box::new(hook))));
    services.stack.flush_all(1);
    let _ = services.stack.with_batcher(|b, _| {
        b.set_record_hook(None);
        b.set_bin_order(1, -1)
    });
    *lights = Rc::try_unwrap(registry)
        .map(RefCell::into_inner)
        .unwrap_or_default();
}

/// `RoomControlDraw`'s states through the immediate-mode layer: `LESS`,
/// the depth test, depth write, back faces culled, blending with
/// `SRCALPHA` / `INVSRCALPHA`; then, when `fog` is given, the room's fog
/// (`GfFogApply`: disabled for `None`, else enabled with its states).
fn room_pass_states<B: Backend>(
    layer: &mut Win3dLayer,
    pipe: &mut FfPipeline<'_, B>,
    fog: Option<Option<super::RoomFog>>,
) {
    layer.set_depth_func(pipe, CMP_LESS);
    layer.enable(pipe, capability::DEPTH_TEST);
    layer.set_depth_write(pipe, 1);
    layer.enable(pipe, capability::CULL_FACE);
    layer.enable(pipe, capability::BLEND);
    layer.set_blend_func(pipe, BLEND_SRC_ALPHA, BLEND_INV_SRC_ALPHA);
    match fog {
        None => {}
        Some(None) => layer.disable(pipe, capability::FOG),
        Some(Some(fog)) => {
            pipe.set_render_state(rs::FOGENABLE, 1);
            pipe.set_render_state(rs::FOGCOLOR, fog.color);
            pipe.set_render_state(rs::FOGSTART, fog.start.to_bits());
            pipe.set_render_state(rs::FOGEND, fog.end.to_bits());
            pipe.set_render_state(rs::FOGDENSITY, fog.density.to_bits());
            pipe.set_render_state(rs::FOGTABLEMODE, fog.table_mode);
            pipe.set_render_state(rs::FOGVERTEXMODE, fog.vertex_mode);
        }
    }
}

impl<B: Backend + 'static> Engine<B> {
    /// `TickMaterialAnimationPlayback(dt)` (`client_frame_tick.cpp:297`):
    /// the texture library's playback (`TickAllPlayback(0, dt)`), then
    /// every material animation instance (`TickAnimationInstances(-1,
    /// dt)`). The game's states call it where the reference's do (the
    /// menu's, the space and the base frames); the frame then leaves them
    /// ([`FrameInput::materials_ticked_by_states`]).
    pub fn tick_material_animation_playback(&mut self, dt: f32) {
        let mut side = self.render.borrow_mut();
        let shading = &mut side.stack.shading;
        shading.textures.tick_all(0, dt);
        if let Some(animations) = shading.animations.as_mut() {
            animations.tick_instances(-1, dt);
        }
    }

    /// One frame: the input, the UI update, the world tick, the scene,
    /// the UI draw and the present, in the reference's order (see the
    /// module documentation). `camera` is the scene's camera. The engine's
    /// own mouse model is updated first when `input.mouse` gives it a
    /// device, and the cursor is drawn at it.
    pub fn frame(&mut self, input: FrameInput<'_>, camera: &mut dyn Camera) -> FrameReport {
        self.run_frame(input, camera, None, None)
    }

    /// [`Engine::frame`] with the game's mouse: after the interface's draw
    /// the mouse's frame update runs, once the cursors are loaded, and the
    /// cursor is drawn at its software cursor (`Win3DDrawAll` ending with
    /// `MouseFrameUpdate`). The caller routes the input before the frame
    /// (`ui_input` and `input.mouse` are then normally empty).
    pub fn frame_with_mouse(
        &mut self,
        input: FrameInput<'_>,
        camera: &mut dyn Camera,
        mouse: &mut dyn FrameMouse,
    ) -> FrameReport {
        self.run_frame(input, camera, Some(mouse), None)
    }

    /// [`Engine::frame`] or [`Engine::frame_with_mouse`] for a frame whose
    /// owner draws its scene's effects: `scene`'s draw phase runs in step 5
    /// after the deformables, in place of the engine's own effects (the
    /// space state's `SpaceEffectsDrawFrame`). Every live effect is then
    /// the scene's; `None` is the plain frame.
    pub fn frame_scene<S: SceneEffects<B>>(
        &mut self,
        input: FrameInput<'_>,
        camera: &mut dyn Camera,
        mouse: Option<&mut dyn FrameMouse>,
        scene: Option<&mut S>,
    ) -> FrameReport {
        let scene = scene.map(|s| s as &mut dyn SceneEffects<B>);
        self.run_frame(input, camera, mouse, scene)
    }

    #[allow(clippy::too_many_lines)]
    fn run_frame(
        &mut self,
        input: FrameInput<'_>,
        camera: &mut dyn Camera,
        frame_mouse: Option<&mut dyn FrameMouse>,
        mut scene: Option<&mut dyn SceneEffects<B>>,
    ) -> FrameReport {
        let mut report = FrameReport::default();
        // Whether the room pass ran (`RoomControlDraw`), which the effect
        // pass follows.
        let room_drawn: bool;
        self.frame_index += 1;
        let frame_index = self.frame_index;
        let frame_ms = input.frame_ms;
        let input_fade = input.fade;
        let dt = input.delta_seconds;
        #[allow(clippy::cast_possible_truncation)]
        let dt_f32 = dt as f32;

        // 1. Input.
        let mut events = Vec::new();
        if let (Some(platform), Some(mouse)) = (input.mouse, self.mouse.as_mut())
            && self.cursors.ready
        {
            mouse.frame_update(platform, input.frame_ms);
            let (x, y, _) = mouse.cursor();
            let wheel = mouse.wheel();
            events.extend(
                mouse
                    .drain_events()
                    .into_iter()
                    .filter_map(|e| Input::from_mouse_event(e, (x, y), wheel)),
            );
        }
        events.extend(input.ui_input);
        if let Some(ui) = self.ui.as_mut() {
            for event in events {
                ui.handle(event);
                report.ui_events += 1;
            }
            // 2. Win3DUpdateAll, unless the caller's frame ran it.
            if !input.ui_updated {
                ui.update_all(dt);
            }
            report.ui_nodes = ui.update_node_count;
        }
        // The IME's messages its context handed since the last frame (the
        // window procedure's `ImeUi_ProcessMessage`).
        if let Some(ime) = self.ime.as_ref() {
            ime.pump();
        }
        self.apply_ime_texts();

        // 3. The world tick.
        let world_fx = tick_profile::scope(ClientTickSection::WorldFx);
        let step = (dt * 1000.0).round() as i32;
        for player in self.scripts.iter_mut().flatten() {
            player.tick(step);
            report.scripts += 1;
        }
        report.animations = self.advance_deformables(dt_f32);
        {
            // SpaceEffectsDrawFrame's ClampedDt: at most a tenth of a second.
            let effect_dt = if dt_f32 > EFFECT_DT_MAX {
                EFFECT_DT_MAX
            } else {
                dt_f32
            };
            let mut side = self.render.borrow_mut();
            let mut services = EffectServices {
                stack: &mut side.stack,
                manager: None,
                scene: &self.scene,
                data: self.data.as_ref(),
                meshes: Some(&mut self.fx_meshes),
            };
            // The space effects' own walk steps theirs.
            for live in self.effects.iter_mut().flatten() {
                if live.owner != FxOwner::Engine || scene.is_some() {
                    continue;
                }
                let doubled = live.mark(frame_index, FxCall::Compose)
                    | live.mark(frame_index, FxCall::Update);
                self.fx_double_calls += usize::from(doubled);
                live.effect.compose(&mut self.particles, &mut services);
                live.effect
                    .update(&mut self.particles, effect_dt, &mut services);
            }
        }
        self.settle_fx_meshes();
        world_fx.stop();
        // The client's sound tick (`TickClientSoundMixer`, which the game
        // states run in their update; a state that ran it says so) and the
        // reverb the scripts set.
        self.tick_sounds(dt, !input.sounds_ticked);
        report.sounds = self.sounds_playing();
        if !input.materials_ticked_by_states {
            self.tick_material_animation_playback(dt_f32);
        }
        let mut side = self.render.borrow_mut();

        // 4. BeginClientRenderFrame: TryBeginFrame's two states.
        tick_profile::begin_render();
        let device = &mut side.stack.shading.device;
        // Dithering is on only for a 16-bit back buffer; the back buffer is
        // always 32-bit here (D455).
        let _ = device.state.set_render_state_raw(RS_DITHERENABLE, 0);
        let _ = device.state.set_stage_state_raw(0, TSS_MIPFILTER, 1);

        // 5. The clear and the scene.
        // `GameCameraClear`: the camera's colour, or with the letterbox
        // showing and a colour that is not black, the whole surface black
        // first and the colour into the camera's viewport after.
        let clear = input.clear;
        let colour = clear.map_or([0; 3], |c| c.colour);
        let bars = clear.is_some_and(|c| c.letterbox) && colour != [0; 3];
        device.state.set_pipeline(
            crate::render::ff::state::PipelineProperty::ClearColor,
            if bars || clear.is_none() {
                CLEAR_BLACK
            } else {
                CameraClear::argb(colour)
            },
        );
        device.clear(ClearFlags::TARGET | ClearFlags::DEPTH, None);
        {
            let shading = &mut side.stack.shading;
            let mut pipe = FfPipeline {
                device: &mut shading.device,
                handles: &shading.handles,
            };
            // `GameCameraBeginFrame`'s `Win3DSetViewport(camera)`: the
            // scene draws in the camera's rectangle (between the letterbox's
            // bars), after the whole surface's clear.
            let viewport = camera.viewport();
            self.win3d.set_viewport(&mut pipe, Some(viewport));
            if bars {
                pipe.device.state.set_pipeline(
                    crate::render::ff::state::PipelineProperty::ClearColor,
                    CameraClear::argb(colour),
                );
                pipe.device.clear(ClearFlags::TARGET, None);
            }
            apply_camera(&mut self.win3d, &mut pipe, camera);
        }
        {
            let RenderSide { stack, manager } = &mut *side;
            let mut services = StackAppearance { stack, manager };
            let slots = self
                .backdrop
                .map(|m| (m, false))
                .into_iter()
                .chain(self.starspheres.iter().map(|&m| (m, true)));
            for (slot, starsphere) in slots {
                let Some(root) = self.model_root(slot) else {
                    continue;
                };
                let instance = root.index() as usize;
                if let Some(appearance) = self.appearance.as_mut() {
                    if starsphere {
                        appearance.draw_starsphere(&mut services, camera, instance);
                    } else {
                        appearance.draw_backdrop(&mut services, camera, instance);
                    }
                    report.models += 1;
                }
            }
            // The owner's backdrop fans (the suns' billboards).
            if let Some(scene) = scene.as_deref_mut() {
                let fans = scene.backdrop_fans(camera);
                if !fans.is_empty() {
                    let shading = &mut services.stack.shading;
                    let mut pipe = FfPipeline {
                        device: &mut shading.device,
                        handles: &shading.handles,
                    };
                    draw_backdrop_fans(&mut self.win3d, &mut pipe, camera, &fans);
                    report.backdrop_fans += fans.len();
                }
            }
            // `DrawScene`'s drain: the models in their buckets with the
            // owner's fans queued among them, each bucket sorted far to near
            // by its keys, the owner's field stages between them
            // ([`drain_order`]). Bucket 2 draws without depth through the
            // far plane its pass names, the others with depth. Models
            // without a pass are drawn in model order through the frame's
            // camera as it is.
            let drain = match scene.as_deref_mut() {
                Some(scene) => scene.scene_drain(camera),
                None => super::SceneDrain::default(),
            };
            let mut buckets: Vec<(super::ModelPass, f32, DrainEntry<'_>)> = Vec::new();
            let mut plain = Vec::new();
            // The owner's fans are queued before the objects.
            for q in &drain.queued {
                buckets.push((q.pass, q.key, DrainEntry::Fans(&q.runs)));
            }
            #[cfg(feature = "volumetric-nebula")]
            for (key, draw) in &drain.volumes {
                buckets.push((super::ModelPass::Far, *key, DrainEntry::Volume(draw)));
            }
            for q in &drain.panels {
                buckets.push((q.pass, q.key, DrainEntry::Panels(&q.strip)));
            }
            for (index, model) in self.models.iter().enumerate() {
                let Some(model) = model else { continue };
                let id = super::ModelId(index);
                if model.hidden || self.backdrop == Some(id) || self.starspheres.contains(&id) {
                    continue;
                }
                match model.pass {
                    Some((pass, key)) => buckets.push((pass, key, DrainEntry::Model(index))),
                    None => plain.push(DrainEntry::Model(index)),
                }
            }
            buckets.sort_by(|a, b| b.1.total_cmp(&a.1));
            let planes = self.scene_planes;
            // The lights go to the device in the camera's view
            // (`SoftCameraRewriteLight`, the view-space lights).
            let view = neuron_core::math::Transform::from_words(camera.view_transform());
            // The fog is off when the frame's scene starts (the last
            // frame's effects and interface leave it so); the first queued
            // fans may draw before any object sets it.
            if !drain.queued.is_empty() || !drain.panels.is_empty() || drain.shell.is_some() {
                services.set_render_state(RS_FOGENABLE, 0);
            }
            for &stage in drain_order(drain.in_field) {
                let (list, plane, depth): (Vec<DrainEntry<'_>>, _, _) = match stage {
                    DrainStage::Bucket(pass) => {
                        let far = pass == super::ModelPass::Far;
                        (
                            buckets
                                .iter()
                                .filter(|(p, ..)| *p == pass)
                                .map(|&(_, _, entry)| entry)
                                .collect(),
                            planes.map(|p| if far { p.far_pass } else { p.near_pass }),
                            !far,
                        )
                    }
                    DrainStage::Plain => (std::mem::take(&mut plain), None, true),
                    DrainStage::Shell | DrainStage::Bolts => {
                        let run = if stage == DrainStage::Shell {
                            &drain.shell
                        } else {
                            &drain.bolts
                        };
                        if let Some(run) = run {
                            let shading = &mut services.stack.shading;
                            let mut pipe = FfPipeline {
                                device: &mut shading.device,
                                handles: &shading.handles,
                            };
                            draw_fan_run(&mut self.win3d, &mut pipe, camera, run);
                            report.backdrop_fans += run.fans.len();
                        }
                        continue;
                    }
                    DrainStage::Overlay => {
                        let shading = &mut services.stack.shading;
                        let mut pipe = FfPipeline {
                            device: &mut shading.device,
                            handles: &shading.handles,
                        };
                        if let Some(color) = drain.overlay {
                            draw_fog_overlay(&mut self.win3d, &mut pipe, camera, color);
                        }
                        if !drain.stars.is_empty() {
                            draw_backdrop_fans(&mut self.win3d, &mut pipe, camera, &drain.stars);
                            report.backdrop_fans += drain.stars.len();
                        }
                        continue;
                    }
                    DrainStage::Exclusion => {
                        let Some(root) = drain.exclusion.and_then(|m| self.model_root(m)) else {
                            continue;
                        };
                        let mut clipped = ClippedCamera {
                            inner: &mut *camera,
                            near: None,
                            far: planes.map(|p| p.near_pass),
                        };
                        {
                            let shading = &mut services.stack.shading;
                            let mut pipe = FfPipeline {
                                device: &mut shading.device,
                                handles: &shading.handles,
                            };
                            apply_camera(&mut self.win3d, &mut pipe, &mut clipped);
                            self.lights.clear_registered(&mut pipe.device.lights);
                        }
                        draw_exclusion_shell(
                            &mut self.win3d,
                            &mut services,
                            &mut clipped,
                            root.index() as usize,
                        );
                        report.models += 1;
                        continue;
                    }
                    DrainStage::Dust => {
                        if !drain.dust.is_empty() {
                            let shading = &mut services.stack.shading;
                            let mut pipe = FfPipeline {
                                device: &mut shading.device,
                                handles: &shading.handles,
                            };
                            let mut clipped = ClippedCamera {
                                inner: &mut *camera,
                                near: None,
                                far: planes.map(|p| p.near_pass),
                            };
                            apply_camera(&mut self.win3d, &mut pipe, &mut clipped);
                            draw_puffs(&mut self.win3d, &mut pipe, &drain.dust);
                            report.backdrop_fans += drain.dust.len();
                        }
                        continue;
                    }
                    DrainStage::Fields => {
                        // Through the pass's far plane (`G_DrawCtxZFar`), as the
                        // models they are tested against.
                        if let Some(p) = planes {
                            let shading = &mut services.stack.shading;
                            let mut pipe = FfPipeline {
                                device: &mut shading.device,
                                handles: &shading.handles,
                            };
                            let mut clipped = ClippedCamera {
                                inner: &mut *camera,
                                near: None,
                                far: Some(p.near_pass),
                            };
                            apply_camera(&mut self.win3d, &mut pipe, &mut clipped);
                        }
                        // The owner's asteroid fields (`CliAsteroidTickFields`):
                        // each one's billboards, then its cubes, then its
                        // dynamic asteroids.
                        let fields = scene
                            .as_deref_mut()
                            .map(|scene| scene.asteroid_fields(camera))
                            .unwrap_or_default();
                        let view = camera.view_transform();
                        for field in &fields {
                            if !field.billboards.is_empty() {
                                let shading = &mut services.stack.shading;
                                let mut pipe = FfPipeline {
                                    device: &mut shading.device,
                                    handles: &shading.handles,
                                };
                                set_table_fog(field.fog, &mut |state, value| {
                                    pipe.set_render_state(state, value);
                                });
                                draw_field_billboards(
                                    &mut self.win3d,
                                    &mut pipe,
                                    &field.billboards,
                                );
                                report.backdrop_fans += field.billboards.len();
                            }
                            for cubes in &field.meshes {
                                let Some(mesh) =
                                    self.field_meshes.get(cubes.mesh.0).and_then(Option::as_ref)
                                else {
                                    continue;
                                };
                                report.models += draw_field_cubes(
                                    services.stack,
                                    &mut self.lights,
                                    mesh,
                                    cubes,
                                    &view,
                                );
                            }
                        }
                        continue;
                    }
                };
                if list.is_empty() {
                    continue;
                }
                let mut clipped = ClippedCamera {
                    inner: &mut *camera,
                    near: None,
                    far: plane,
                };
                if plane.is_some() {
                    let shading = &mut services.stack.shading;
                    let mut pipe = FfPipeline {
                        device: &mut shading.device,
                        handles: &shading.handles,
                    };
                    apply_camera(&mut self.win3d, &mut pipe, &mut clipped);
                }
                services.set_render_state(RS_ZENABLE, u32::from(depth));
                services.set_render_state(RS_ZWRITEENABLE, u32::from(depth));
                for entry in list {
                    let index = match entry {
                        DrainEntry::Model(index) => index,
                        DrainEntry::Fans(runs) => {
                            let shading = &mut services.stack.shading;
                            let mut pipe = FfPipeline {
                                device: &mut shading.device,
                                handles: &shading.handles,
                            };
                            for run in runs {
                                draw_fan_run(&mut self.win3d, &mut pipe, &mut clipped, run);
                                report.backdrop_fans += run.fans.len();
                            }
                            // `DrainBucket` sets the depth states before
                            // each node.
                            services.set_render_state(RS_ZENABLE, u32::from(depth));
                            services.set_render_state(RS_ZWRITEENABLE, u32::from(depth));
                            continue;
                        }
                        #[cfg(feature = "volumetric-nebula")]
                        DrainEntry::Volume(draw) => {
                            services.stack.flush_all(1);
                            let device = &mut services.stack.shading.device;
                            if !self.volume.draw(device, &mut clipped, draw, true)
                                && let Some(scene) = scene.as_deref_mut()
                            {
                                scene.volumes_refused();
                            }
                            continue;
                        }
                        DrainEntry::Panels(strip) => {
                            draw_panel_strip(&mut self.win3d, &mut services, &mut clipped, strip);
                            report.backdrop_fans += 1;
                            continue;
                        }
                    };
                    let Some(model) = self.models[index].as_ref() else {
                        continue;
                    };
                    if let Some(lighting) = &model.lighting {
                        apply_model_lighting(&mut self.lights, services.stack, lighting, &view);
                    }
                    // `DrawSpaceObject` (`space_scene_obj_draw.cpp`): the
                    // render manager's rank 3 and up flushes the batcher, so
                    // an object's translucent faces draw right after it,
                    // under its lights and the pass's depth states.
                    let request = crate::render::mesh::manager::DrawRequest {
                        flags: model.draw_flags,
                        matrix: None,
                        extra: model.extra,
                    };
                    let root = model.root.index() as usize;
                    match model.lod_bind {
                        Some(super::LodBind::Root(level)) => {
                            services
                                .manager
                                .bind_instance_lods(services.stack, root, level, false);
                        }
                        Some(super::LodBind::Child(level)) => {
                            services
                                .manager
                                .bind_instance_lods(services.stack, root, level, true);
                        }
                        None => {}
                    }
                    let rank = services.manager.render_instance(
                        &mut *services.stack,
                        &mut MeshView(&mut clipped),
                        model.root.index() as usize,
                        1.0,
                        &request,
                    );
                    if rank >= 3 {
                        services.stack.flush_all(1);
                    }
                    report.models += 1;
                }
            }
            // The owner's field fans (the nebula's cloud puffs), after the
            // models and tested against their depth.
            if let Some(scene) = scene.as_deref_mut() {
                let (fans, fog) = scene.field_fans(camera);
                if !fans.is_empty() {
                    let shading = &mut services.stack.shading;
                    let mut pipe = FfPipeline {
                        device: &mut shading.device,
                        handles: &shading.handles,
                    };
                    let mut clipped = ClippedCamera {
                        inner: &mut *camera,
                        near: None,
                        far: planes.map(|p| p.near_pass),
                    };
                    apply_camera(&mut self.win3d, &mut pipe, &mut clipped);
                    draw_field_fans(&mut self.win3d, &mut pipe, &fans, fog);
                    report.backdrop_fans += fans.len();
                }
            }
            // The volumetric nebulae over the opaque scene, before the
            // effects (`NebulaVolume::Draw`).
            #[cfg(feature = "volumetric-nebula")]
            if let Some(scene) = scene.as_deref_mut() {
                let mut clipped = ClippedCamera {
                    inner: &mut *camera,
                    near: None,
                    far: planes.map(|p| p.near_pass),
                };
                for draw in &scene.volumes(&mut clipped) {
                    services.stack.flush_all(1);
                    let device = &mut services.stack.shading.device;
                    if !self.volume.draw(device, &mut clipped, draw, false) {
                        scene.volumes_refused();
                        break;
                    }
                }
            }
            if planes.is_some() {
                let shading = &mut services.stack.shading;
                let mut pipe = FfPipeline {
                    device: &mut shading.device,
                    handles: &shading.handles,
                };
                apply_camera(&mut self.win3d, &mut pipe, camera);
            }
            // The room's objects (`RoomControlDraw`'s opaque pass), through
            // the frame's camera: its viewport and transforms, the pass's states (`LESS`, depth test and
            // write, back faces culled, `SRCALPHA` / `INVSRCALPHA` blending)
            // and the room's fog (`GfFogApply`); each object by signed layer
            // (the list's order within a layer) with its fog enable and its
            // lights as the near pass sets a model's; then the states again,
            // a white ambient (`GfSetSceneAmbient(1, 1, 1)`) and no lights.
            let room_scene = std::mem::take(&mut *self.room_scene.borrow_mut());
            // The room's characters (`FCharacterObject::DrawOpaque`): each
            // listed body's levels set with the frame's time before the
            // pass draws it.
            let characters: &[super::RoomCharacterDraw] =
                room_scene.characters.as_deref().unwrap_or(&[]);
            {
                let mut deformables = self.deformables.borrow_mut();
                let rate = self.deform.rate;
                for c in characters {
                    if let (Some(lods), Some(Some(instance))) =
                        (c.lods, deformables.get_mut(c.body.index()))
                    {
                        instance.set_lod(dt_f32, &lods, rate);
                    }
                }
            }
            room_drawn = !room_scene.objects.is_empty()
                || !room_scene.flashlights.is_empty()
                || !characters.is_empty();
            if room_drawn {
                {
                    let shading = &mut services.stack.shading;
                    let mut pipe = FfPipeline {
                        device: &mut shading.device,
                        handles: &shading.handles,
                    };
                    // `Win3DSetViewport(Runtime->Camera)` and
                    // `Win3DApplyCamera`: the room camera's viewport, which
                    // the letterbox narrows between its bars.
                    let viewport = camera.viewport();
                    self.win3d.set_viewport(&mut pipe, Some(viewport));
                    apply_camera(&mut self.win3d, &mut pipe, camera);
                    room_pass_states(&mut self.win3d, &mut pipe, Some(room_scene.fog));
                }
                let view = neuron_core::math::Transform::from_words(camera.view_transform());
                let objects = &room_scene.objects;
                // `RoomControlDraw`'s layer walk over `G_RoomObjects`: the
                // props and ships and the characters drawn this frame (in
                // view, and not an interface control's), by signed layer,
                // then by their place in the list.
                let mut walk: Vec<(i8, u64, RoomEntry)> = objects
                    .iter()
                    .enumerate()
                    .map(|(i, o)| (o.layer, o.order, RoomEntry::Object(i)))
                    .chain(
                        characters
                            .iter()
                            .enumerate()
                            .filter(|(_, c)| {
                                c.lods.is_some()
                                    && !self
                                        .deform_host
                                        .borrow()
                                        .ui_bodies
                                        .contains(&c.body.index())
                            })
                            .map(|(j, c)| (c.layer, c.order, RoomEntry::Character(j))),
                    )
                    .collect();
                walk.sort_by_key(|&(layer, order, _)| (layer, order));
                // `RoomBatcherBegin`: the translucent bin in the flush
                // order; each object's queued records tagged with it (a
                // character's after the objects').
                let _ = services.stack.with_batcher(|b, _| b.set_bin_order(1, 1));
                for &(_, _, entry) in &walk {
                    let tag = match entry {
                        RoomEntry::Object(i) => i + 1,
                        RoomEntry::Character(j) => objects.len() + j + 1,
                    };
                    let _ = services.stack.with_batcher(|b, _| {
                        b.set_record_tag(tag);
                        b.set_record_tag_context(1)
                    });
                    let i = match entry {
                        RoomEntry::Object(i) => i,
                        RoomEntry::Character(j) => {
                            // The fixed shadow (`RoomControlDrawShadow`),
                            // `RoomControlLightObject`, then the body's
                            // `Draw`.
                            let c = &characters[j];
                            if let (Some((root, height)), Some(appearance)) =
                                (c.shadow, self.appearance.as_mut())
                            {
                                let shadow = crate::render::appearance::shadow::ShadowInstance {
                                    instance: root.index() as usize,
                                    radius: height,
                                };
                                appearance.draw_fixed_shadows(&mut services, camera, &[shadow]);
                                report.room_character_shadows += 1;
                            }
                            if let Some(lighting) = &c.lighting {
                                services.set_render_state(RS_FOGENABLE, u32::from(c.fog));
                                let pipe = &mut services.stack.shading.device.lights;
                                self.lights.clear_registered(pipe);
                                for (key, data) in &lighting.lights {
                                    pipe.set_light(*key, camera_rewrite(*data, &view));
                                    self.lights.link(pipe, *key);
                                }
                                services.set_render_state(RS_AMBIENT, lighting.ambient);
                                if lighting.unlit {
                                    services.set_render_state(RS_LIGHTING, 0);
                                }
                                report.room_lit_characters += 1;
                            }
                            let mut deformables = self.deformables.borrow_mut();
                            if let Some(Some(instance)) = deformables.get_mut(c.body.index()) {
                                let (rank, triangles) = draw_deformable_counted(
                                    instance,
                                    &mut self.deform,
                                    &mut MeshView(&mut *camera),
                                    0,
                                    0,
                                    services.stack,
                                    Some(&mut *services.manager),
                                    None,
                                    &mut *self.deform_host.borrow_mut(),
                                );
                                report.deformables += 1;
                                if rank >= 3 {
                                    report.deformables_in_view += 1;
                                }
                                if triangles > 0 {
                                    report.deformables_visible += 1;
                                    report.deformable_triangles += u64::from(triangles);
                                }
                            }
                            continue;
                        }
                    };
                    let object = &objects[i];
                    // `FObjectShip::DrawOpaque` and
                    // `FDealerShipObject::DrawOpaque`: the shadow first
                    // (`RoomControlDrawShadow`'s fading draw), then the
                    // object.
                    if let (Some(height), Some(appearance)) =
                        (object.shadow, self.appearance.as_mut())
                    {
                        let shadow = crate::render::appearance::shadow::ShadowInstance {
                            instance: object.root.index() as usize,
                            radius: height,
                        };
                        appearance.draw_fading_shadows(&mut services, camera, &[shadow]);
                        report.room_shadows += 1;
                    }
                    services.set_render_state(RS_FOGENABLE, u32::from(object.fog));
                    if let Some(lighting) = &object.lighting {
                        let pipe = &mut services.stack.shading.device.lights;
                        self.lights.clear_registered(pipe);
                        for (key, data) in &lighting.lights {
                            pipe.set_light(*key, camera_rewrite(*data, &view));
                            self.lights.link(pipe, *key);
                        }
                        services.set_render_state(RS_AMBIENT, lighting.ambient);
                        if lighting.unlit {
                            services.set_render_state(RS_LIGHTING, 0);
                        }
                        if !lighting.lights.is_empty() {
                            report.room_lit_objects += 1;
                        }
                    }
                    // `RoomControlDrawObject`'s glare: the appearance's
                    // directional light for this object, or off.
                    if let Some(appearance) = self.appearance.as_mut() {
                        match object.glare {
                            Some((direction, colour)) => {
                                appearance.set_directional_light(direction, colour);
                                report.room_glared_objects += 1;
                            }
                            None => {
                                appearance.set_directional_light_enabled(0);
                            }
                        }
                    }
                    // `RoomControlDrawObject`'s render mode: the instance,
                    // a star sphere or a backdrop; any other is reported
                    // and not drawn.
                    let instance = object.root.index() as usize;
                    match object.render {
                        0 => {
                            let envmap = if object.envmap {
                                self.appearance
                                    .as_ref()
                                    .and_then(|a| a.override_material(4).ok())
                            } else {
                                None
                            };
                            if envmap.is_some() {
                                services.stack.shading.values.set(
                                    object.root.index().cast_signed(),
                                    crate::render::material::surface::InstanceValue::Name(
                                        b"envmapbasic".to_vec(),
                                    ),
                                );
                            }
                            services.render_instance(
                                &mut *camera,
                                instance,
                                1.0,
                                DRAW_PICK_SWITCH,
                                envmap,
                            );
                        }
                        1 | 2 => {
                            report.room_backdrops += 1;
                            if let Some(appearance) = self.appearance.as_mut() {
                                if object.render == 1 {
                                    appearance.draw_starsphere(&mut services, camera, instance);
                                } else {
                                    appearance.draw_backdrop(&mut services, camera, instance);
                                }
                            }
                        }
                        mode => neuron_core::diag::dump(
                            neuron_core::diag::DumpFlags::WARNING,
                            &format!(
                                "RoomControl.cpp(1745) : *** WARNING: Invalid render type {mode}\n"
                            ),
                        ),
                    }
                    // The directional light off again after the draw.
                    if let Some(appearance) = self.appearance.as_mut() {
                        appearance.set_directional_light_enabled(0);
                    }
                    report.room_objects += 1;
                }
                let _ = services.stack.with_batcher(|b, _| {
                    b.set_record_tag(0);
                    b.set_record_tag_context(0)
                });
                room_batcher_end(&mut self.lights, &mut services, objects, characters, view);
                {
                    let shading = &mut services.stack.shading;
                    // The "shine" and "bulb" records' frame 0, 0 for a
                    // record not loaded.
                    let (shine, bulb) = self.flashlight_textures;
                    let handle = |record: Option<u32>| {
                        record.map_or(0, |r| {
                            shading.textures.texture_frame(Some(r as usize), 0).1.handle
                        })
                    };
                    let handles = (handle(shine), handle(bulb));
                    // The translucent pass, layer by layer: each object's
                    // flashlights (`FFlashLightSet::Draw`).
                    for &(_, _, entry) in &walk {
                        let RoomEntry::Object(i) = entry else {
                            continue;
                        };
                        let flares = &objects[i].flares;
                        if flares.is_empty() {
                            continue;
                        }
                        let mut pipe = FfPipeline {
                            device: &mut shading.device,
                            handles: &shading.handles,
                        };
                        super::room_flares::draw_flashlight_flares(
                            &mut self.win3d,
                            &mut pipe,
                            camera,
                            flares,
                            handles,
                        );
                        report.room_object_flares += flares.len();
                    }
                    // `DrawFlashlightFlares(Runtime->Flashlights, ...)`.
                    if !room_scene.flashlights.is_empty() {
                        let mut pipe = FfPipeline {
                            device: &mut shading.device,
                            handles: &shading.handles,
                        };
                        super::room_flares::draw_flashlight_flares(
                            &mut self.win3d,
                            &mut pipe,
                            camera,
                            &room_scene.flashlights,
                            handles,
                        );
                        report.room_flares += room_scene.flashlights.len();
                    }
                    let mut pipe = FfPipeline {
                        device: &mut shading.device,
                        handles: &shading.handles,
                    };
                    room_pass_states(&mut self.win3d, &mut pipe, None);
                }
                services.set_render_state(RS_AMBIENT, AMBIENT_WHITE);
                self.lights
                    .clear_registered(&mut services.stack.shading.device.lights);
            }
            // The scene stays for the next frames until it is replaced.
            *self.room_scene.borrow_mut() = room_scene;
        }
        // The deformable pass: without a room every body is drawn as it is;
        // a room's listed characters are drawn by its pass above, and any
        // other body is not.
        let listed = self.room_scene.borrow().characters.as_ref().map(Vec::len);
        if let Some(count) = listed {
            report.room_characters = count;
        }
        let mut deformables = self.deformables.borrow_mut();
        for (index, slot) in deformables.iter_mut().enumerate() {
            let Some(instance) = slot.as_mut() else {
                continue;
            };
            // A body an interface control draws is left to it.
            if listed.is_some() || self.deform_host.borrow().ui_bodies.contains(&index) {
                continue;
            }
            let RenderSide { stack, manager } = &mut *side;
            let (rank, triangles) = draw_deformable_counted(
                instance,
                &mut self.deform,
                &mut MeshView(camera),
                0,
                0,
                stack,
                Some(manager),
                None,
                &mut *self.deform_host.borrow_mut(),
            );
            report.deformables += 1;
            if rank >= 3 {
                report.deformables_in_view += 1;
            }
            if triangles > 0 {
                report.deformables_visible += 1;
                report.deformable_triangles += u64::from(triangles);
            }
        }
        drop(deformables);
        drop(side);
        // The engine's own effects, then the room's (`RoomControlDraw`'s
        // effects pass, in the order `set_room_effects` gave). In a frame whose owner draws its scene's
        // effects (the space state) every effect is the walk's, as every
        // space effect goes through `SpaceEffectsDrawFrame`'s buckets: one
        // the engine made is counted in the report and neither stepped nor
        // drawn (no game code makes one).
        let engine_owned = self
            .effects
            .iter()
            .flatten()
            .filter(|live| matches!(live.owner, FxOwner::Engine | FxOwner::Script))
            .count();
        let script_owned = self
            .effects
            .iter()
            .flatten()
            .filter(|live| live.owner == FxOwner::Script)
            .count();
        if scene.is_some() {
            report.unowned_effects = engine_owned;
        } else if (engine_owned > script_owned || !self.room_effects.is_empty())
            // After the room pass, `RoomControlDraw`'s effects pass keeps
            // the `ZFUNC` the room left; otherwise `SpaceEffectsDrawFrame`'s
            // `LESSEQUAL`.
            && let Some(saved) = self.particle_pass_begin((!room_drawn).then_some(4))
        {
            let mut side = self.render.borrow_mut();
            let RenderSide { stack, manager } = &mut *side;
            let mut services = EffectServices {
                stack,
                manager: Some(manager),
                scene: &self.scene,
                data: self.data.as_ref(),
                meshes: Some(&mut self.fx_meshes),
            };
            for live in self.effects.iter_mut().flatten() {
                if live.owner != FxOwner::Engine {
                    continue;
                }
                self.fx_double_calls += usize::from(live.mark(frame_index, FxCall::Draw));
                live.effect.draw(&mut self.particles, camera, &mut services);
                report.effects += 1;
            }
            // `FLightsCameraParticles::Draw`: no draw without bounds
            // (`Slot15`) or with them outside the view
            // (`MiscUtilSphereInView`).
            for id in &self.room_effects {
                let Some(live) = self.effects.get_mut(id.0).and_then(Option::as_mut) else {
                    continue;
                };
                let mut sphere = [0.0; 4];
                if !live.effect.bounds(&self.particles, &mut sphere) {
                    continue;
                }
                let centre = crate::render::deformable::math::transform_xform12(
                    &camera.view_transform(),
                    &[sphere[0], sphere[1], sphere[2]],
                );
                if camera.classify_sphere(centre, sphere[3]) < 3 {
                    continue;
                }
                self.fx_double_calls += usize::from(live.mark(frame_index, FxCall::Draw));
                live.effect.draw(&mut self.particles, camera, &mut services);
                report.effects += 1;
            }
            drop(side);
            self.particle_pass_end(camera, saved, true);
        }
        // The frame owner's scene effects (`SpaceEffectsDrawFrame`), back
        // to the near pass's far plane (`CameraSetNearFar` before it, and
        // in the jump tunnel): their depths are tested against its models'.
        if let Some(scene) = scene {
            let planes = self.scene_planes;
            let mut clipped = ClippedCamera {
                inner: &mut *camera,
                near: None,
                far: planes.map(|p| p.near_pass),
            };
            if planes.is_some() {
                self.apply_scene_camera(&mut clipped);
            }
            let mut draw = SceneDraw {
                engine: self,
                camera: &mut clipped,
                dt: dt_f32,
                drawn: 0,
            };
            scene.draw_phase(&mut draw);
            report.effects += draw.drawn;
            if planes.is_some() {
                self.apply_scene_camera(camera);
            }
        }
        let render = Rc::clone(&self.render);
        // The meshes dropped inside the last frame's interface draw.
        super::instances::release_retired(&self.material_cache);
        // The models that draw asked for.
        if let Some(loader) = self.ui.as_mut().and_then(|ui| ui.mesh_loader.as_mut()) {
            loader.load_late();
        }
        let mut side = render.borrow_mut();
        // The full-screen picture a state asked for (`Image::Draw`: the
        // intro menu's logo after `DrawClientLocation`).
        report.screen_image_tiles = self.screen_image_pass(&mut side);

        // 6. The interface over the scene.
        self.elapsed += dt;
        let ui_draws_before = side.stack.shading.device.draw_count;
        {
            let shading = &mut side.stack.shading;
            // `ClearWin3DBuffers` puts the whole depth range back before
            // it clears (the cockpit pass leaves `[0, 0.75]`).
            shading.device.set_depth_range(0.0, 1.0);
            shading.device.clear(ClearFlags::DEPTH, None);
            let mut pipe = FfPipeline {
                device: &mut shading.device,
                handles: &shading.handles,
            };
            self.win3d.set_depth_func(&mut pipe, 4);
        }
        let opacity = match (self.look.as_mut(), self.ui.as_mut()) {
            (Some(look), Some(ui)) => look.opacity(ui),
            _ => 1.0,
        };
        self.win3d.opacity = opacity;
        self.batchers.opacity = opacity;
        self.quads.opacity = opacity;
        if let (Some(ui), Some(data)) = (self.ui.as_mut(), self.data.as_ref()) {
            let RenderSide { stack, manager } = &mut *side;
            let camera = ui.camera;
            let mut deform_host = self.deform_host.borrow_mut();
            let mut host = UiHost::new(
                stack,
                manager,
                data,
                self.appearance.as_ref(),
                &mut self.win3d,
                &mut self.batchers,
                &mut self.quads,
                &camera,
                super::ui_host::UiPassState {
                    options: &self.options,
                    lights: &mut self.lights,
                    deform: Some(super::ui_host::UiDeform {
                        deformables: &self.deformables,
                        module: &mut self.deform,
                        host: &mut deform_host,
                    }),
                },
            );
            ui.draw_all(&mut host);
            // ImeFocusDrawPass, the last pass of Win3DDrawAll.
            if let Some(ime) = self.ime.as_ref() {
                let (w, h) = self.mode.back_buffer();
                let surface = (
                    i32::try_from(w).unwrap_or(i32::MAX),
                    i32::try_from(h).unwrap_or(i32::MAX),
                );
                host.ime_pass(ime, ui.fonts.as_mut(), surface);
            }
            report.ui_meshes = host.meshes;
            report.ui_tiles = host.tile_draws;
            report.ui_montage_icons = host.montage_icons;
        }
        report.quad_lists = flush_quads(&mut self.quads, &mut side.stack.shading);
        self.win3d.opacity = 1.0;
        self.batchers.opacity = 1.0;
        self.quads.opacity = 1.0;
        super::apply_cursor_requests(self.ui.as_mut(), &mut self.cursors);
        // MouseFrameUpdate: nothing at all until the cursors are loaded.
        let position = match frame_mouse {
            Some(mouse) => self.cursors.ready.then(|| {
                let (look, ui) = (&mut self.look, &mut self.ui);
                mouse.frame_update(frame_ms, &mut |read| {
                    let (look, ui) = (look.as_mut()?, ui.as_mut()?);
                    look.mouse_frame(ui, read)
                });
                mouse.cursor()
            }),
            None => self.mouse.as_ref().map(|m| {
                let (x, y, _) = m.cursor();
                (x, y)
            }),
        };
        let drawn = draw_cursor(
            &mut self.cursors,
            position,
            self.ui.as_ref(),
            self.data.as_ref(),
            &self.options,
            self.elapsed,
            &mut side.stack,
        );
        report.cursor = drawn.is_ok();
        if crate::input::mouse::trace_enabled() {
            trace_cursor_draw(self.frames, &self.cursors, position, &drawn);
        }
        // `DrawFade` after `Win3DDrawAll` (the cursor included).
        if let Some(fade) = input_fade.as_ref() {
            let shading = &mut side.stack.shading;
            let mut pipe = FfPipeline {
                device: &mut shading.device,
                handles: &shading.handles,
            };
            draw_fade(&mut self.win3d, &mut pipe, self.mode.back_buffer(), fade);
        }
        let shading = &mut side.stack.shading;
        report.ui_draws = usize::try_from(shading.device.draw_count - ui_draws_before).unwrap_or(0);

        // 7. EndClientRenderScene and PresentClientRenderFrame.
        side.stack.flush_all(1);
        let mut ui = self.ui.take();
        self.draw_tick_profile(&mut side, ui.as_mut());
        self.ui = ui;
        {
            let shading = &mut side.stack.shading;
            let mut pipe = FfPipeline {
                device: &mut shading.device,
                handles: &shading.handles,
            };
            end_scene(&mut self.win3d, &mut pipe);
        }
        tick_profile::end_render();
        let present = tick_profile::scope(ClientTickSection::Present);
        side.stack.shading.device.present();
        // `Win3DOnPresentFrame`: the cache follows the `LIKE_PETAL` option.
        self.win3d
            .on_present_frame(self.options.get(super::options::LIKE_PETAL));
        present.stop();
        drop(side);
        apply_extents(&self.scene, &self.links);
        self.frames += 1;
        report
    }
}

/// `Win3DApplyCamera`: the perspective from the camera's vertical angle,
/// aspect and planes (read far, near, aspect, field of view) through the
/// layer's projection cache, then its view transform as the modelview;
/// with the pipeline's view-space lights off, an identity view and the
/// camera's view as the world.
/// The frame's camera with another far plane (`CameraSetNearFar`).
pub(super) struct ClippedCamera<'c> {
    pub(super) inner: &'c mut dyn Camera,
    /// The near plane instead of the camera's (`CameraSetNearFar`).
    pub(super) near: Option<f32>,
    /// The far plane instead of the camera's.
    pub(super) far: Option<f32>,
}

impl ClippedCamera<'_> {
    /// The scale over the near plane, for this camera's near plane.
    fn over_near(&mut self, inner: f64) -> f64 {
        match self.near {
            Some(near) => inner * f64::from(self.inner.z_near()) / f64::from(near),
            None => inner,
        }
    }
}

impl Camera for ClippedCamera<'_> {
    fn position(&mut self) -> [f32; 3] {
        self.inner.position()
    }
    fn orientation(&mut self) -> [f32; 9] {
        self.inner.orientation()
    }
    fn viewport(&mut self) -> [i32; 4] {
        self.inner.viewport()
    }
    fn half_fov_x_deg(&mut self) -> f32 {
        self.inner.half_fov_x_deg()
    }
    fn fov_y_deg(&mut self) -> f32 {
        self.inner.fov_y_deg()
    }
    fn z_near(&mut self) -> f32 {
        self.near.unwrap_or_else(|| self.inner.z_near())
    }
    fn z_far(&mut self) -> f32 {
        self.far.unwrap_or_else(|| self.inner.z_far())
    }
    fn aspect(&mut self) -> f32 {
        self.inner.aspect()
    }
    fn x_scale_over_near(&mut self) -> f64 {
        let inner = self.inner.x_scale_over_near();
        self.over_near(inner)
    }
    fn y_scale_over_near(&mut self) -> f64 {
        let inner = self.inner.y_scale_over_near();
        self.over_near(inner)
    }
    fn project(&mut self, world: [f32; 3], out: &mut [f32; 3]) -> i32 {
        self.inner.project(world, out)
    }
    fn unproject(&mut self, out: &mut [f32; 3], x: f32, y: f32) {
        self.inner.unproject(out, x, y);
    }
    fn classify_sphere(&mut self, centre: [f32; 3], radius: f32) -> i32 {
        self.inner.classify_sphere(centre, radius)
    }
    fn view_transform(&mut self) -> [f32; 12] {
        self.inner.view_transform()
    }
}

/// `FStarSphere::DrawBillboard`'s pass around each fan: no culling, no
/// depth test and no depth writes, the camera's far plane at
/// [`super::BACKDROP_FAR`]; each fan with blending on, its blend factors
/// and texture; then the camera back and the three states on again.
fn draw_backdrop_fans<B: Backend>(
    layer: &mut Win3dLayer,
    pipe: &mut FfPipeline<'_, B>,
    camera: &mut dyn Camera,
    fans: &[super::SceneFan],
) {
    use crate::ui::immediate::{capability, primitive};
    layer.disable(pipe, capability::CULL_FACE);
    layer.disable(pipe, capability::DEPTH_TEST);
    layer.set_depth_write(pipe, 0);
    let mut far = ClippedCamera {
        inner: &mut *camera,
        near: None,
        far: Some(super::BACKDROP_FAR),
    };
    apply_camera(layer, pipe, &mut far);
    for fan in fans {
        layer.enable(pipe, capability::BLEND);
        layer.set_blend_func(pipe, fan.blend.0, fan.blend.1);
        layer.bind_texture(fan.texture);
        layer.begin(primitive::TRIANGLE_FAN);
        for v in &fan.vertices {
            layer.color4f(v.color[0], v.color[1], v.color[2], v.color[3]);
            layer.tex_coord(v.uv[0], v.uv[1]);
            layer.vertex(v.position[0], v.position[1], v.position[2]);
        }
        layer.end(pipe);
    }
    apply_camera(layer, pipe, camera);
    layer.set_depth_write(pipe, 1);
    layer.enable(pipe, capability::DEPTH_TEST);
    layer.enable(pipe, capability::CULL_FACE);
}

/// What a bucket draws.
#[derive(Clone, Copy)]
enum DrainEntry<'d> {
    /// The model at this index.
    Model(usize),
    /// The owner's queued fans.
    Fans(&'d [super::FanRun]),
    /// A volumetric nebula beyond the opaque scene.
    #[cfg(feature = "volumetric-nebula")]
    Volume(&'d crate::render::volume::VolumeDraw),
    /// A planet ring's piece.
    Panels(&'d super::PanelStrip),
}

/// One stage of `DrawScene`'s drain.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DrainStage {
    /// A bucket (`DrainBucket`).
    Bucket(super::ModelPass),
    /// The models without a pass (the port's own).
    Plain,
    /// The field controller's `DrawFogShell`.
    Shell,
    /// Its `DrawFogOverlay`, then the suns' billboards.
    Overlay,
    /// Its `DrawBoltsPass`.
    Bolts,
    /// Its `DrawExclusionShell`.
    Exclusion,
    /// `TexturePanelsDrawAll`.
    Dust,
    /// `CliAsteroidTickFields`.
    Fields,
}

/// The stages in order (`DrainBucket2Special`, `DrainMeshAndAsteroids`),
/// outside every field or in one. Outside, the reference drains no bucket
/// 4: a Veilborn object partly in the controller's nebula is not seen.
fn drain_order(in_field: bool) -> &'static [DrainStage] {
    use super::ModelPass::{Far, Inside, InsideVeilborn, Near, NearVeilborn};
    use DrainStage::{Bolts, Bucket, Dust, Exclusion, Fields, Overlay, Plain, Shell};
    if in_field {
        &[
            Bucket(Far),
            Bucket(Near),
            Bucket(NearVeilborn),
            Shell,
            Overlay,
            Bolts,
            Bucket(Inside),
            Exclusion,
            Plain,
            Fields,
            Bucket(InsideVeilborn),
        ]
    } else {
        &[
            Bucket(Far),
            Shell,
            Bucket(Inside),
            Bolts,
            Bucket(Near),
            Dust,
            Plain,
            Fields,
            Bucket(NearVeilborn),
        ]
    }
}

/// A run of the owner's fans (`DrawFogShell`, `DrawBoltsPass`,
/// `CliAsteroidDrawFarPiece`): its fog and alpha reference set, its fans
/// drawn as [`draw_backdrop_fans`] draws them, then the alpha reference
/// back, blending off and, after a fog of its own, the fog off.
fn draw_fan_run<B: Backend>(
    layer: &mut Win3dLayer,
    pipe: &mut FfPipeline<'_, B>,
    camera: &mut dyn Camera,
    run: &super::FanRun,
) {
    if let super::FanFog::Linear(fog) = run.fog {
        pipe.set_render_state(RS_FOGTABLEMODE, 0);
        pipe.set_render_state(RS_FOGVERTEXMODE, 3);
        pipe.set_render_state(RS_FOGCOLOR, fog.color);
        pipe.set_render_state(RS_FOGSTART, fog.start.to_bits());
        pipe.set_render_state(RS_FOGEND, fog.end.to_bits());
        pipe.set_render_state(RS_FOGENABLE, 1);
    }
    if !run.fans.is_empty() {
        let saved_ref = pipe.render_state(RS_ALPHAREF);
        if let Some(reference) = run.alpha_ref {
            pipe.set_render_state(RS_ALPHAREF, reference);
        }
        draw_backdrop_fans(layer, pipe, camera, &run.fans);
        pipe.set_render_state(RS_ALPHAREF, saved_ref);
        layer.disable(pipe, capability::BLEND);
    }
    if matches!(run.fog, super::FanFog::Linear(_)) {
        layer.disable(pipe, capability::FOG);
    }
}

/// The stage states of a planet ring's texture (`COLOROP` to `ALPHAARG2`):
/// the texture times the diffuse colour and alpha.
const PANEL_STAGE: [u32; 6] = [4, 2, 0, 4, 2, 0];
/// Its detail texture's: times the first stage, the colour doubled.
const PANEL_DETAIL_STAGE: [u32; 6] = [5, 2, 1, 4, 2, 1];
/// The stage after the last.
const PANEL_STAGE_OFF: [u32; 6] = [1, 2, 1, 1, 2, 1];
/// `D3DTSS_TEXCOORDINDEX`.
const TSS_TEXCOORDINDEX: u32 = 0xB;

/// `FTexturePanels::DrawPiece`: a planet ring's piece as a triangle strip
/// in the world, its two textures in two stages, blended by its alpha,
/// unlit, without culling or depth writes. The fog, the alpha test, the
/// depth test and the far plane stay as the pass has them.
fn draw_panel_strip<B: Backend + 'static>(
    layer: &mut Win3dLayer,
    services: &mut StackAppearance<'_, B>,
    camera: &mut dyn Camera,
    strip: &super::PanelStrip,
) {
    use crate::render::ff::fvf::Fvf;
    use crate::render::material::MaterialServices;
    /// `D3DPT_TRIANGLESTRIP`.
    const TRIANGLE_STRIP: u32 = 5;
    let Ok(count) = u32::try_from(strip.vertices.len()) else {
        return;
    };
    let saved = [(RS_CULLMODE, 1), (RS_ZWRITEENABLE, 0), (rs::ZFUNC, 4)].map(|(state, value)| {
        let old = AppearanceServices::render_state(services, state);
        AppearanceServices::set_render_state(services, state, value);
        (state, old)
    });
    {
        let shading = &mut services.stack.shading;
        let mut pipe = FfPipeline {
            device: &mut shading.device,
            handles: &shading.handles,
        };
        layer.set_texture_filter_linear(&mut pipe);
        layer.set_texture_filter_point(&mut pipe);
        let identity = neuron_core::math::Transform::IDENTITY.to_words();
        let view = neuron_core::math::Transform::from_words(camera.view_transform());
        layer.bind_modelview(&mut pipe, Some(&view), &identity, &identity);
    }
    let stack = &mut *services.stack;
    let stage = |stack: &mut _, stage: u32, table: &[u32; 6]| {
        for (state, &value) in (1u32..).zip(table) {
            MaterialServices::set_stage_state(stack, stage, state, value);
        }
    };
    stack.set_stage_texture(0, strip.texture);
    MaterialServices::set_stage_state(stack, 0, TSS_TEXCOORDINDEX, 0);
    if let Some(detail) = strip.detail {
        stack.set_stage_texture(1, detail);
        MaterialServices::set_stage_state(stack, 1, TSS_TEXCOORDINDEX, 1);
        stage(stack, 0, &PANEL_STAGE);
        stage(stack, 1, &PANEL_DETAIL_STAGE);
        stage(stack, 2, &PANEL_STAGE_OFF);
    } else {
        stage(stack, 0, &PANEL_STAGE);
        stage(stack, 1, &PANEL_STAGE_OFF);
    }
    for (state, value) in [
        (RS_LIGHTING, 0),
        (RS_SPECULARENABLE, 0),
        (rs::ALPHABLENDENABLE, 1),
        (rs::SRCBLEND, BLEND_SRC_ALPHA),
        (rs::DESTBLEND, BLEND_INV_SRC_ALPHA),
    ] {
        MaterialServices::set_render_state(stack, state, value);
    }
    if count != 0 {
        let _ = stack.shading.device.draw_up(
            TRIANGLE_STRIP,
            Fvf(super::PanelStrip::FVF),
            &strip.bytes(),
            count,
        );
    }
    if strip.detail.is_some() {
        stage(stack, 1, &PANEL_STAGE_OFF);
    }
    MaterialServices::set_render_state(stack, rs::ALPHABLENDENABLE, 0);
    for (state, old) in saved.into_iter().rev() {
        MaterialServices::set_render_state(stack, state, old);
    }
}

/// `DrawFogOverlay`'s quad: the fog's colour blended by its alpha over the
/// camera's viewport, without a texture, culling, depth test or depth
/// writes; then the states and the camera back.
fn draw_fog_overlay<B: Backend>(
    layer: &mut Win3dLayer,
    pipe: &mut FfPipeline<'_, B>,
    camera: &mut dyn Camera,
    color: [f32; 4],
) {
    use crate::ui::immediate::primitive;
    #[allow(clippy::cast_precision_loss)]
    let [l, t, r, b] = camera.viewport().map(|v| v as f32);
    // `Win3DSetOrtho2DForCamera`: the viewport's size plus one.
    layer.set_projection(pipe, [0.0, r - l + 1.0, b - t + 1.0, 0.0, -1.0, 1.0]);
    layer.set_depth_write(pipe, 0);
    layer.disable(pipe, capability::DEPTH_TEST);
    layer.disable(pipe, capability::TEXTURE_2D);
    layer.enable(pipe, capability::BLEND);
    layer.disable(pipe, capability::CULL_FACE);
    layer.set_blend_func(pipe, BLEND_SRC_ALPHA, BLEND_INV_SRC_ALPHA);
    layer.begin(primitive::QUADS);
    layer.color4f(color[0], color[1], color[2], color[3]);
    for [x, y] in [[0.0, 0.0], [r - l, 0.0], [r - l, b - t], [0.0, b - t]] {
        layer.vertex(x, y, 0.0);
    }
    layer.end(pipe);
    layer.set_depth_write(pipe, 1);
    layer.enable(pipe, capability::DEPTH_TEST);
    layer.disable(pipe, capability::BLEND);
    layer.enable(pipe, capability::CULL_FACE);
    apply_camera(layer, pipe, camera);
}

/// `DrawExclusionShell`'s draw of the shell's instance: the batcher's
/// translucent bin put out of order, so its faces draw at once; unlit under
/// a white ambient, without depth writes or fog, the depth test and culling
/// left as they are; then the states back.
fn draw_exclusion_shell<B: Backend + 'static>(
    layer: &mut Win3dLayer,
    services: &mut StackAppearance<'_, B>,
    camera: &mut dyn Camera,
    instance: usize,
) {
    let _ = services.stack.with_batcher(|b, _| b.set_bin_order(1, -1));
    services.set_render_state(RS_LIGHTING, 0);
    let saved = services.render_state(RS_AMBIENT);
    services.set_render_state(RS_AMBIENT, 0xffff_ffff);
    let depth_write = |layer: &mut Win3dLayer, services: &mut StackAppearance<'_, B>, on| {
        let shading = &mut services.stack.shading;
        let mut pipe = FfPipeline {
            device: &mut shading.device,
            handles: &shading.handles,
        };
        layer.set_depth_write(&mut pipe, on);
        if on == 0 {
            layer.disable(&mut pipe, capability::FOG);
        }
    };
    depth_write(layer, services, 0);
    let request = crate::render::mesh::manager::DrawRequest {
        flags: 0x108,
        matrix: None,
        extra: None,
    };
    services.manager.render_instance(
        &mut *services.stack,
        &mut MeshView(camera),
        instance,
        1.0,
        &request,
    );
    let _ = services.stack.with_batcher(|b, _| b.set_bin_order(1, 1));
    services.set_render_state(RS_CULLMODE, 2);
    services.set_render_state(RS_LIGHTING, 1);
    services.set_render_state(RS_AMBIENT, saved);
    depth_write(layer, services, 1);
}

/// `NebulaDrawCloudsPanels`' draw of the field fans: the fog given
/// (`FogApplyColorAndRange`: linear vertex fog of its colour and range) or
/// none around [`draw_puffs`], then the fog off (`Win3DDisable(0xb60)`).
fn draw_field_fans<B: Backend>(
    layer: &mut Win3dLayer,
    pipe: &mut FfPipeline<'_, B>,
    fans: &[super::SceneFan],
    fog: Option<super::light::ModelFog>,
) {
    match fog {
        Some(fog) => {
            pipe.set_render_state(RS_FOGTABLEMODE, 0);
            pipe.set_render_state(RS_FOGVERTEXMODE, 3);
            pipe.set_render_state(RS_FOGCOLOR, fog.color);
            pipe.set_render_state(RS_FOGSTART, fog.start.to_bits());
            pipe.set_render_state(RS_FOGEND, fog.end.to_bits());
            pipe.set_render_state(RS_FOGENABLE, 1);
        }
        None => layer.disable(pipe, capability::FOG),
    }
    draw_puffs(layer, pipe, fans);
    layer.disable(pipe, capability::FOG);
}

/// `TexturePanelDrawClouds`' states around the puffs: no depth writes, no
/// culling, the depth test on (`ZENABLE` 1), the alpha reference 5 and
/// blending; each fan with its blend factors and texture, through the
/// camera applied; then the alpha reference, culling and depth writes back
/// and blending off. The fog stays as it is.
fn draw_puffs<B: Backend>(
    layer: &mut Win3dLayer,
    pipe: &mut FfPipeline<'_, B>,
    fans: &[super::SceneFan],
) {
    use crate::ui::immediate::primitive;
    layer.set_depth_write(pipe, 0);
    layer.disable(pipe, capability::CULL_FACE);
    layer.enable(pipe, capability::DEPTH_TEST);
    let saved_ref = pipe.render_state(RS_ALPHAREF);
    pipe.set_render_state(RS_ALPHAREF, 5);
    layer.enable(pipe, capability::BLEND);
    for fan in fans {
        layer.set_blend_func(pipe, fan.blend.0, fan.blend.1);
        layer.bind_texture(fan.texture);
        layer.begin(primitive::TRIANGLE_FAN);
        for v in &fan.vertices {
            layer.color4f(v.color[0], v.color[1], v.color[2], v.color[3]);
            layer.tex_coord(v.uv[0], v.uv[1]);
            layer.vertex(v.position[0], v.position[1], v.position[2]);
        }
        layer.end(pipe);
    }
    layer.disable(pipe, capability::BLEND);
    pipe.set_render_state(RS_ALPHAREF, saved_ref);
    layer.enable(pipe, capability::CULL_FACE);
    layer.set_depth_write(pipe, 1);
}

/// A field's fog as its ambient pass leaves it (`StarSysApplyObjectLighting`):
/// linear table fog (`FOGTABLEMODE` 3, `FOGVERTEXMODE` 0, as the
/// reference's trace has it on a device with W-fog), or none.
pub(super) fn set_table_fog(fog: Option<super::light::ModelFog>, set: &mut dyn FnMut(u32, u32)) {
    let Some(fog) = fog else {
        set(RS_FOGENABLE, 0);
        return;
    };
    set(RS_FOGTABLEMODE, 3);
    set(RS_FOGVERTEXMODE, 0);
    set(RS_FOGCOLOR, fog.color);
    set(RS_FOGSTART, fog.start.to_bits());
    set(RS_FOGEND, fog.end.to_bits());
    set(RS_FOGENABLE, 1);
}

/// `CliAsteroidDrawNearField`'s draw of one field's cubes: the ALPHAREF
/// and depth-write states saved; a fading field draws without depth
/// writes, lights and with a white ambient, any other with its ambient
/// pass's lights; the mesh uploaded once, the material bound
/// (`Bind(nullptr)`), the cull table and the opaque or blend table; then
/// each cube under the view times its frame with its material block,
/// switching tables by its alpha; then the two states back. The cubes
/// drawn.
fn draw_field_cubes<B: Backend + 'static>(
    stack: &mut crate::render::stack::RenderStack<B>,
    lights: &mut super::lights::EngineLights,
    mesh: &super::field_mesh::FieldMesh,
    field: &super::field_mesh::FieldCubes,
    view: &[f32; 12],
) -> usize {
    use super::field_mesh::{
        DYNAMIC_STATES, FIELD_FVF, RS_CULL, cube_states, material_block, upload_states,
    };
    use crate::render::material::MaterialServices;
    if field.cubes.is_empty() || mesh.vertex_count == 0 {
        return 0;
    }
    let saved_ref = MaterialServices::render_state(stack, RS_ALPHAREF);
    let saved_write = MaterialServices::render_state(stack, RS_ZWRITEENABLE);
    let view_t = neuron_core::math::Transform::from_words(*view);
    {
        let pipe = &mut stack.shading.device.lights;
        lights.clear_registered(pipe);
    }
    if field.fading {
        MaterialServices::set_render_state(stack, RS_ZWRITEENABLE, 0);
        MaterialServices::set_render_state(stack, RS_AMBIENT, 0xffff_ffff);
    } else if let Some(lighting) = &field.lighting {
        {
            let pipe = &mut stack.shading.device.lights;
            for (key, data) in &lighting.lights {
                pipe.set_light(*key, super::light::camera_rewrite(*data, &view_t));
                lights.link(pipe, *key);
            }
        }
        MaterialServices::set_render_state(stack, RS_AMBIENT, lighting.ambient);
    }
    // The ambient pass's fog, which the draw keeps.
    set_table_fog(field.lighting.as_ref().and_then(|l| l.fog), &mut |s, v| {
        MaterialServices::set_render_state(stack, s, v);
    });
    // `AsteroidUploadMesh`.
    let Ok(mut lock) = MaterialServices::lock_vertex_memory(stack, FIELD_FVF, mesh.vertex_count)
    else {
        MaterialServices::set_render_state(stack, RS_ALPHAREF, saved_ref);
        MaterialServices::set_render_state(stack, RS_ZWRITEENABLE, saved_write);
        return 0;
    };
    let source = mesh.source();
    let fvf = lock.listing.fvf;
    MaterialServices::copy_vertex_data(stack, &mut lock.bytes, fvf, &source, 0, mesh.vertex_count);
    let (buffer, base) = (lock.listing.vertex_buffer, lock.listing.base_vertex);
    MaterialServices::unlock_vertex_memory(stack, lock);
    if let Some(material) = mesh.material {
        stack.bind_material(material);
    }
    let (table, alpha_ref) = if field.dynamic {
        DYNAMIC_STATES
    } else {
        upload_states(field.fading)
    };
    let cull: &[(u32, u32)] = if field.dynamic { &[] } else { RS_CULL };
    for &(state, value) in cull.iter().chain(table) {
        MaterialServices::set_render_state(stack, state, value);
    }
    MaterialServices::set_render_state(stack, RS_ALPHAREF, alpha_ref);
    let mut blending = field.fading && !field.dynamic;
    let mut drawn = 0;
    for (world, alpha) in &field.cubes {
        let world_t = neuron_core::math::Transform::from_words(*world);
        let modelview = neuron_core::math::mul_transform(&view_t, &world_t).to_words();
        crate::render::material::batcher::BatchDevice::set_modelview(stack, &modelview);
        if let Some((table, alpha_ref)) = cube_states(*alpha, &mut blending) {
            for &(state, value) in table {
                MaterialServices::set_render_state(stack, state, value);
            }
            MaterialServices::set_render_state(stack, RS_ALPHAREF, alpha_ref);
        }
        MaterialServices::set_material(
            stack,
            &material_block(field.diffuse, field.ambient, *alpha),
        );
        MaterialServices::draw_indexed_vb(
            stack,
            mesh.primitive,
            buffer,
            base,
            mesh.vertex_count,
            &mesh.indices,
        );
        drawn += 1;
    }
    MaterialServices::set_render_state(stack, RS_ALPHAREF, saved_ref);
    MaterialServices::set_render_state(stack, RS_ZWRITEENABLE, saved_write);
    drawn
}

/// `BillboardDraw`'s states around the asteroid billboards: no culling,
/// the alpha reference saved and set to `0x80`, depth tested; the opaque
/// rocks without blending and writing depth; then, when there are any, the
/// blended rocks without depth writes at alpha reference 5 with their
/// blend factors; then depth writes, culling and the alpha reference back
/// and blending off.
fn draw_field_billboards<B: Backend>(
    layer: &mut Win3dLayer,
    pipe: &mut FfPipeline<'_, B>,
    billboards: &super::BillboardFans,
) {
    use crate::ui::immediate::capability;
    layer.disable(pipe, capability::CULL_FACE);
    let saved_ref = pipe.render_state(RS_ALPHAREF);
    pipe.set_render_state(RS_ALPHAREF, 0x80);
    layer.enable(pipe, capability::DEPTH_TEST);
    layer.set_depth_write(pipe, 1);
    layer.disable(pipe, capability::BLEND);
    for fan in &billboards.opaque {
        draw_fan(layer, pipe, fan);
    }
    if !billboards.blended.is_empty() {
        layer.set_depth_write(pipe, 0);
        pipe.set_render_state(RS_ALPHAREF, 5);
        layer.enable(pipe, capability::BLEND);
        for fan in &billboards.blended {
            layer.set_blend_func(pipe, fan.blend.0, fan.blend.1);
            draw_fan(layer, pipe, fan);
        }
    }
    layer.set_depth_write(pipe, 1);
    layer.enable(pipe, capability::CULL_FACE);
    pipe.set_render_state(RS_ALPHAREF, saved_ref);
    layer.disable(pipe, capability::BLEND);
}

/// One fan with its texture, vertex colours and coordinates, under the
/// states set.
fn draw_fan<B: Backend>(
    layer: &mut Win3dLayer,
    pipe: &mut FfPipeline<'_, B>,
    fan: &super::SceneFan,
) {
    use crate::ui::immediate::primitive;
    layer.bind_texture(fan.texture);
    layer.begin(primitive::TRIANGLE_FAN);
    for v in &fan.vertices {
        layer.color4f(v.color[0], v.color[1], v.color[2], v.color[3]);
        layer.tex_coord(v.uv[0], v.uv[1]);
        layer.vertex(v.position[0], v.position[1], v.position[2]);
    }
    layer.end(pipe);
}

/// `StarSysApplyObjectLighting`'s result on the pipeline: the registered
/// list cleared, the lights set in the camera's `view` and linked, the
/// `AMBIENT` state, then fog off or the object's nebula's
/// (`FogApplyColorAndRange`).
pub(super) fn apply_model_lighting<B: Backend + 'static>(
    lights: &mut super::lights::EngineLights,
    stack: &mut crate::render::stack::RenderStack<B>,
    lighting: &super::light::ModelLighting,
    view: &neuron_core::math::Transform,
) {
    use crate::render::material::MaterialServices;
    let pipe = &mut stack.shading.device.lights;
    lights.clear_registered(pipe);
    for (key, data) in &lighting.lights {
        pipe.set_light(*key, camera_rewrite(*data, view));
        lights.link(pipe, *key);
    }
    let mut set = |state, value| MaterialServices::set_render_state(stack, state, value);
    set(RS_AMBIENT, lighting.ambient);
    match lighting.fog {
        Some(fog) => {
            set(RS_FOGTABLEMODE, 0);
            set(RS_FOGVERTEXMODE, 3);
            set(RS_FOGCOLOR, fog.color);
            set(RS_FOGSTART, fog.start.to_bits());
            set(RS_FOGEND, fog.end.to_bits());
            set(RS_FOGENABLE, 1);
        }
        None => set(RS_FOGENABLE, 0),
    }
}

pub(super) fn apply_camera<B: Backend>(
    layer: &mut Win3dLayer,
    pipe: &mut FfPipeline<'_, B>,
    camera: &mut dyn Camera,
) {
    let far = camera.z_far();
    let near = camera.z_near();
    let aspect = camera.aspect();
    let fov = camera.fov_y_deg();
    let view = camera.view_transform();
    layer.apply_camera(pipe, fov, aspect, near, far, &view);
}

/// How many frames the trace describes the cursor draw of, one line each;
/// after them only the changes of the outcome are printed.
const TRACE_DRAW_FRAMES: u64 = 120;

/// The trace's line on a frame's cursor: the cursor in use, its shape, the
/// position and whether it was drawn or why not.
fn trace_cursor_draw(
    frame: u64,
    cursors: &crate::ui::cursor::Cursors,
    position: Option<(i32, i32)>,
    drawn: &Result<String, String>,
) {
    use std::sync::Mutex;
    static LAST: Mutex<Option<bool>> = Mutex::new(None);
    let Ok(mut last) = LAST.lock() else {
        return;
    };
    if frame >= TRACE_DRAW_FRAMES && *last == Some(drawn.is_ok()) {
        return;
    }
    *last = Some(drawn.is_ok());
    let current = cursors.current();
    println!(
        "mouse-trace: frame {frame} cursor ready={} current={:?} shape={:?} position={position:?} {}",
        cursors.ready,
        current.map(|c| String::from_utf8_lossy(&c.name).into_owned()),
        current.map(|c| String::from_utf8_lossy(&c.shape_name).into_owned()),
        match drawn {
            Ok(how) => format!("drawn: {how}"),
            Err(why) => format!("not drawn: {why}"),
        }
    );
}

/// `DrawCursor` at the end of `MouseFrameUpdate`: the cursor in use
/// animated on the client clock and drawn at the software cursor as one
/// pre-transformed quad (divergence D346). Drawn, or why not (for the
/// mouse trace).
fn draw_cursor<B: Backend + 'static>(
    cursors: &mut crate::ui::cursor::Cursors,
    position: Option<(i32, i32)>,
    ui: Option<&crate::ui::tree::Ui>,
    data: Option<&neuron_core::vfs::Host>,
    options: &super::options::GameOptions,
    elapsed: f64,
    stack: &mut crate::render::stack::RenderStack<B>,
) -> Result<String, String> {
    let Some((x, y)) = position else {
        return Err("no position (cursors not ready or no mouse)".into());
    };
    let (Some(ui), Some(data)) = (ui, data) else {
        return Err("no interface or no data".into());
    };
    if !cursors.ready {
        return Err("cursors not ready".into());
    }
    // `DrawCursor`: nothing, not even the animation, while the client's
    // cursor draw flag is down (`G_MouseCursorDrawFlag`, which a script
    // camera's switch and the cinematics lower).
    if !ui.cursor_drawn {
        return Err("the cursor draw flag is down".into());
    }
    if cursors.current().is_none() {
        return Err("no cursor selected".into());
    }
    #[allow(clippy::cast_possible_truncation)]
    let Some(shape) = cursors.animate(elapsed as f32) else {
        return Err("the cursor's shape was not found".into());
    };
    // Then nothing unless the interface option (6) and "DRAW MOUSE"
    // (0xe) are on; the animation above has run either way.
    if options.get(super::options::INTERFACE) == 0 || options.get(super::options::DRAW_MOUSE) == 0 {
        return Err("the interface or DRAW MOUSE option is off".into());
    }
    let Some(cursor) = cursors.current() else {
        return Err("no cursor selected".into());
    };
    let handle = {
        let mut lib = super::StackShapes::new(stack, data);
        shape.gpu_handle(&mut lib, 0)
    };

    let surface = ui.camera.surface;
    let shading = &mut stack.shading;
    let mut device = FfQuadDevice {
        device: &mut shading.device,
        handles: &shading.handles,
    };
    crate::ui::cursor::draw(&mut device, cursor, &shape, handle, (x, y), &surface);
    Ok(format!(
        "texture handle {handle}, surface {}x{}, uv ({}, {})-({}, {}), color {:?}, blend {}",
        surface.width,
        surface.height,
        shape.u0,
        shape.v0,
        shape.u1,
        shape.v1,
        cursor.color,
        cursor.blend
    ))
}

/// Every screen-quad list the UI draw filled, flushed to the device in
/// key order, standing for the renderables' `ScreenQuadFlush` of their
/// own lists (D452).
pub(super) fn flush_quads<B: Backend>(
    quads: &mut QuadBatcher,
    shading: &mut crate::render::material::Shading<B>,
) -> usize {
    let keys: Vec<u32> = quads
        .keys()
        .filter(|&k| quads.list(k).is_some_and(|l| !l.live.is_empty()))
        .collect();
    let mut device = FfQuadDevice {
        device: &mut shading.device,
        handles: &shading.handles,
    };
    for &key in &keys {
        quads.flush(&mut device, key);
    }
    keys.len()
}

#[cfg(test)]
mod field_fan_tests {
    use super::*;
    use crate::render::ff::defaults::Defaults;
    use crate::render::ff::device::{Device, RecordingBackend};
    use crate::render::ff::state::Cull;
    use crate::render::texture::device::HandleTable;

    /// `NebulaDrawCloudsPanels`' states: the puffs are depth-tested against
    /// the models without depth writes, unculled, blended and fogged with
    /// the nebula's fog; culling, depth writes and the fog come back after.
    #[test]
    fn the_field_fans_are_depth_tested_fogged_and_unculled() {
        let mut device = Device::new(Defaults::builtin(), 64, 64, RecordingBackend::default());
        let handles = HandleTable::new();
        let mut layer = Win3dLayer::new(64, 64);
        let fan = super::super::SceneFan {
            texture: 0,
            blend: (5, 6),
            vertices: [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]
                .map(|[x, y]| super::super::FanVertex {
                    position: [x, y, -5.0],
                    color: [1.0; 4],
                    uv: [x, y],
                })
                .to_vec(),
        };
        let fog = super::super::light::ModelFog {
            color: 0xff20_4060,
            start: 10.0,
            end: 200.0,
        };
        {
            let mut pipe = FfPipeline {
                device: &mut device,
                handles: &handles,
            };
            draw_field_fans(&mut layer, &mut pipe, std::slice::from_ref(&fan), Some(fog));
        }
        let draw = device.backend.draws.last().expect("the fan is drawn");
        assert!(
            draw.key.depth.is_some_and(|(_, write)| !write),
            "depth-tested without writes: {:?}",
            draw.key.depth
        );
        assert_eq!(draw.key.cull, Cull::None);
        assert!(draw.key.blend.is_some(), "blended");
        assert!(draw.constants.fog.is_some(), "fogged");
        // After the pass: the fog off and depth writes back on.
        let mut pipe = FfPipeline {
            device: &mut device,
            handles: &handles,
        };
        layer.begin(crate::ui::immediate::primitive::TRIANGLE_FAN);
        for v in &fan.vertices {
            layer.vertex(v.position[0], v.position[1], v.position[2]);
        }
        layer.end(&mut pipe);
        let after = device.backend.draws.last().expect("drawn");
        assert!(after.constants.fog.is_none(), "the fog is off again");
        assert!(
            after.key.depth.is_some_and(|(_, write)| write),
            "depth writes back on"
        );
        assert_ne!(after.key.cull, Cull::None, "culling back on");
    }

    /// `BillboardDraw`'s two passes: the opaque rocks depth-tested and
    /// writing depth, unblended, alpha-tested at `0x80`; the blended ones
    /// without depth writes, blended, alpha-tested at 5; both unculled.
    /// The alpha reference, depth writes and culling come back after.
    #[test]
    fn the_billboards_draw_opaque_then_blended() {
        let mut device = Device::new(Defaults::builtin(), 64, 64, RecordingBackend::default());
        let handles = HandleTable::new();
        let mut layer = Win3dLayer::new(64, 64);
        let fan = super::super::SceneFan {
            texture: 0,
            blend: (5, 6),
            vertices: [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0]]
                .map(|[x, y]| super::super::FanVertex {
                    position: [x, y, -5.0],
                    color: [1.0; 4],
                    uv: [x, y],
                })
                .to_vec(),
        };
        let billboards = super::super::BillboardFans {
            opaque: vec![fan.clone()],
            blended: vec![fan.clone()],
        };
        {
            let mut pipe = FfPipeline {
                device: &mut device,
                handles: &handles,
            };
            // `NeuronComponents.ini`'s `[RenderPipeline]`: the alpha test
            // on, `GREATER`, as the game's pipeline starts.
            pipe.set_render_state(0x0F, 1);
            pipe.set_render_state(0x19, 5);
            let saved = pipe.render_state(RS_ALPHAREF);
            draw_field_billboards(&mut layer, &mut pipe, &billboards);
            assert_eq!(pipe.render_state(RS_ALPHAREF), saved, "the reference back");
        }
        let draws = &device.backend.draws;
        assert_eq!(draws.len(), 2, "one draw per pass");
        let (opaque, blended) = (&draws[0], &draws[1]);
        assert!(
            opaque.key.depth.is_some_and(|(_, write)| write),
            "opaque: depth-tested and written: {:?}",
            opaque.key.depth
        );
        assert!(opaque.key.blend.is_none(), "opaque: unblended");
        assert_eq!(opaque.key.cull, Cull::None);
        assert_eq!(opaque.constants.alpha_test.map(|(_, r)| r), Some(0x80));
        assert!(
            blended.key.depth.is_some_and(|(_, write)| !write),
            "blended: depth-tested without writes: {:?}",
            blended.key.depth
        );
        assert!(blended.key.blend.is_some(), "blended");
        assert_eq!(blended.key.cull, Cull::None);
        assert_eq!(blended.constants.alpha_test.map(|(_, r)| r), Some(5));
        let mut pipe = FfPipeline {
            device: &mut device,
            handles: &handles,
        };
        layer.begin(crate::ui::immediate::primitive::TRIANGLE_FAN);
        for v in &fan.vertices {
            layer.vertex(v.position[0], v.position[1], v.position[2]);
        }
        layer.end(&mut pipe);
        let after = device.backend.draws.last().expect("drawn");
        assert!(after.key.depth.is_some_and(|(_, write)| write));
        assert_ne!(after.key.cull, Cull::None, "culling back on");
        assert!(after.key.blend.is_none(), "blending off");
    }

    /// `DrawScene`'s drain: fans queued in every pass and the field
    /// controller's stages come out in the reference's order outside a field
    /// and in one, each pass far to near; the exterior's billboards alone
    /// under their fog, and the state they saved back after them.
    #[test]
    fn the_drain_draws_its_stages_in_the_references_order() {
        use super::super::{
            FanFog, FanRun, FanVertex, ModelPass, QueuedFans, SceneDraw, SceneEffects, SceneFan,
        };
        use crate::render::material::MaterialServices;

        struct Drain(super::super::SceneDrain);
        impl SceneEffects<RecordingBackend> for Drain {
            fn draw_phase(&mut self, _: &mut SceneDraw<'_, RecordingBackend>) {}
            fn scene_drain(&mut self, _: &mut dyn Camera) -> super::super::SceneDrain {
                self.0.clone()
            }
        }
        let fan = |blend| SceneFan {
            texture: 0,
            blend,
            vertices: [[0.0f32, 0.0, -5.0], [1.0, 0.0, -5.0], [0.0, 1.0, -5.0]]
                .map(|position| FanVertex {
                    position,
                    color: [1.0; 4],
                    uv: [0.0; 2],
                })
                .to_vec(),
        };
        let run = |mark: u32, fog| FanRun {
            fans: vec![fan((5, 6))],
            fog,
            alpha_ref: Some(mark),
        };
        let queued = |pass, key, mark| QueuedFans {
            pass,
            key,
            runs: vec![run(mark, FanFog::Keep)],
        };
        // A planet ring's piece, at the pass's alpha reference.
        let panel = super::super::QueuedPanels {
            pass: ModelPass::Near,
            key: 70.0,
            strip: super::super::PanelStrip {
                texture: 0,
                detail: None,
                color: [255, 0, 0, 128],
                vertices: [[0.0f32, 0.0, -5.0], [1.0, 0.0, -5.0], [0.0, 1.0, -5.0]]
                    .map(|position| super::super::PanelVertex {
                        position,
                        uv: [0.0; 2],
                        detail_uv: [0.0; 2],
                    })
                    .to_vec(),
            },
        };
        let fog = super::super::light::ModelFog {
            color: 0xff10_2030,
            start: 100.0,
            end: 900.0,
        };

        let dir = std::env::temp_dir().join(format!("outpost-drain-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a scratch folder");
        let mode = crate::window::DisplayMode {
            width: 64,
            height: 64,
            fullscreen: false,
        };
        let mut config = super::super::EngineConfig::new(&dir, mode);
        config.font_backend = Some(Box::new(crate::text::font::fake::FakeBackend::default()));
        config.audio_device = false;
        let mut engine: super::super::Engine<RecordingBackend> =
            super::super::Engine::new(config, RecordingBackend::default()).expect("the engine");

        for (in_field, want) in [
            (false, vec![22, 21, 60, 10, 70, 2, 0x33, 1, 5, 30]),
            (
                true,
                vec![22, 21, 2, 0x33, 1, 30, 60, 0x33, 0x33, 70, 10, 40],
            ),
        ] {
            let mut scene = Drain(super::super::SceneDrain {
                in_field,
                queued: vec![
                    queued(ModelPass::Near, 50.0, 1),
                    queued(ModelPass::Near, 90.0, 2),
                    queued(ModelPass::Inside, 10.0, 10),
                    queued(ModelPass::Far, 1e8, 21),
                    queued(ModelPass::Far, 2e8, 22),
                    queued(ModelPass::NearVeilborn, 5.0, 30),
                    queued(ModelPass::InsideVeilborn, 5.0, 40),
                ],
                shell: Some(run(60, FanFog::Keep)),
                overlay: in_field.then_some([0.1, 0.2, 0.3, 0.5]),
                stars: if in_field {
                    vec![fan((2, 2))]
                } else {
                    Vec::new()
                },
                bolts: Some(run(70, FanFog::Linear(fog))),
                exclusion: None,
                #[cfg(feature = "volumetric-nebula")]
                volumes: Vec::new(),
                panels: vec![panel.clone()],
                dust: vec![fan((5, 6))],
            });
            let before = {
                let mut side = engine.render();
                let stack = &mut side.stack;
                MaterialServices::set_render_state(stack, 0x0F, 1);
                MaterialServices::set_render_state(stack, 0x19, 5);
                MaterialServices::set_render_state(stack, RS_ALPHAREF, 0x33);
                stack.shading.device.backend.draws.len()
            };
            let mut camera = super::super::ViewCamera::new((64, 64), 35.0, 1.0, 1000.0);
            engine.frame_scene(FrameInput::idle(0.0), &mut camera, None, Some(&mut scene));
            let mut side = engine.render();
            let stack = &mut side.stack;
            assert_eq!(
                MaterialServices::render_state(stack, RS_ALPHAREF),
                0x33,
                "put back"
            );
            let draws = &stack.shading.device.backend.draws[before..];
            let marks: Vec<_> = draws
                .iter()
                .filter_map(|d| d.constants.alpha_test.map(|(_, r)| r))
                .collect();
            assert_eq!(marks, want, "in a field: {in_field}");
            for d in draws {
                let bolts = d.constants.alpha_test.is_some_and(|(_, r)| r == 70);
                assert_eq!(d.constants.fog.is_some(), bolts, "the fog");
            }
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    /// The volumetric nebulae: one beyond the scene at its node of the far
    /// pass without the depth, the others over the opaque scene; when they
    /// cannot be drawn the owner is told.
    #[cfg(feature = "volumetric-nebula")]
    #[test]
    fn the_volumes_draw_at_their_node_and_over_the_scene() {
        use super::super::{SceneDraw, SceneEffects};
        use crate::render::pass::ExFormat;
        use crate::render::volume::{VolumeDraw, register, tests::fog};

        #[derive(Default)]
        struct Volumes(bool);
        impl SceneEffects<RecordingBackend> for Volumes {
            fn draw_phase(&mut self, _: &mut SceneDraw<'_, RecordingBackend>) {}
            fn scene_drain(&mut self, _: &mut dyn Camera) -> super::super::SceneDrain {
                super::super::SceneDrain {
                    volumes: vec![(1.0e8, fog([1.0, 0.0, 0.0], 0.1))],
                    ..Default::default()
                }
            }
            fn volumes(&mut self, _: &mut dyn Camera) -> Vec<VolumeDraw> {
                vec![fog([0.0, 1.0, 0.0], 0.1), fog([0.0, 0.0, 1.0], 0.1)]
            }
            fn volumes_refused(&mut self) {
                self.0 = true;
            }
        }
        for refuse in [false, true] {
            let name = format!("outpost-volumes-{}-{refuse}", std::process::id());
            let dir = std::env::temp_dir().join(name);
            std::fs::create_dir_all(&dir).expect("a scratch folder");
            let mode = crate::window::DisplayMode {
                width: 64,
                height: 64,
                fullscreen: false,
            };
            let mut config = super::super::EngineConfig::new(&dir, mode);
            config.font_backend = Some(Box::new(crate::text::font::fake::FakeBackend::default()));
            config.audio_device = false;
            let mut backend = RecordingBackend::default();
            if refuse {
                backend.ex.refuse_targets = vec![ExFormat::Rgba16Float, ExFormat::Bgra8];
            }
            let mut engine = super::super::Engine::new(config, backend).expect("the engine");
            let mut camera = super::super::ViewCamera::new((64, 64), 35.0, 1.0, 1000.0);
            let mut scene = Volumes::default();
            engine.frame_scene(FrameInput::idle(0.0), &mut camera, None, Some(&mut scene));
            assert_eq!(scene.0, refuse);
            let side = engine.render();
            let draws = &side.stack.shading.device.backend.ex.draws;
            let marches: Vec<_> = draws
                .iter()
                .step_by(2)
                .map(|d| {
                    let r = &d.pixel_constants;
                    let [red, green, blue, _] = r[register::HAZE_GLOW];
                    ([red, green, blue], r[register::EXTERIOR][3])
                })
                .collect();
            let want = [
                ([1.0, 0.0, 0.0], 1.0),
                ([0.0, 1.0, 0.0], 0.0),
                ([0.0, 0.0, 1.0], 0.0),
            ];
            assert_eq!(marches, if refuse { &[][..] } else { &want });
            drop(side);
            std::fs::remove_dir_all(&dir).ok();
        }
    }

    /// The asteroid billboards, the cloud puffs and the owner's effects
    /// draw through the near pass's far plane (`G_DrawCtxZFar`), as the
    /// models in it, so their depths compare; a puff's alpha is tested at
    /// 5. The effects phase starts with that camera applied, and what
    /// follows it has the frame's own again.
    #[test]
    fn the_field_stages_draw_through_the_near_passs_planes() {
        use super::super::{
            BillboardFans, FanVertex, SceneDraw, SceneEffects, SceneFan, ScenePlanes,
        };
        use crate::render::material::MaterialServices;

        const CORNERS: [[f32; 3]; 3] = [[0.0, 0.0, -5.0], [1.0, 0.0, -5.0], [0.0, 1.0, -5.0]];
        fn fan() -> SceneFan {
            SceneFan {
                texture: 0,
                blend: (5, 6),
                vertices: CORNERS
                    .map(|position| FanVertex {
                        position,
                        color: [1.0; 4],
                        uv: [0.0; 2],
                    })
                    .to_vec(),
            }
        }
        /// A triangle through the camera the layer has.
        fn triangle(engine: &mut super::super::Engine<RecordingBackend>) {
            use crate::ui::immediate::primitive;
            let mut side = engine.render.borrow_mut();
            let shading = &mut side.stack.shading;
            let mut pipe = FfPipeline {
                device: &mut shading.device,
                handles: &shading.handles,
            };
            engine.win3d.begin(primitive::TRIANGLES);
            for [x, y, z] in CORNERS {
                engine.win3d.vertex(x, y, z);
            }
            engine.win3d.end(&mut pipe);
        }
        struct Fields;
        impl SceneEffects<RecordingBackend> for Fields {
            fn draw_phase(&mut self, scene: &mut SceneDraw<'_, RecordingBackend>) {
                triangle(scene.engine);
            }
            fn asteroid_fields(
                &mut self,
                _: &mut dyn Camera,
            ) -> Vec<super::super::field_mesh::AsteroidFieldDraw> {
                vec![super::super::field_mesh::AsteroidFieldDraw {
                    billboards: BillboardFans {
                        opaque: vec![fan()],
                        blended: Vec::new(),
                    },
                    ..Default::default()
                }]
            }
            fn field_fans(
                &mut self,
                _: &mut dyn Camera,
            ) -> (Vec<SceneFan>, Option<super::super::light::ModelFog>) {
                (vec![fan()], None)
            }
        }

        let dir = std::env::temp_dir().join(format!("outpost-planes-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a scratch folder");
        let mode = crate::window::DisplayMode {
            width: 64,
            height: 64,
            fullscreen: false,
        };
        let mut config = super::super::EngineConfig::new(&dir, mode);
        config.font_backend = Some(Box::new(crate::text::font::fake::FakeBackend::default()));
        config.audio_device = false;
        let mut engine: super::super::Engine<RecordingBackend> =
            super::super::Engine::new(config, RecordingBackend::default()).expect("the engine");
        {
            let mut side = engine.render();
            MaterialServices::set_render_state(&mut side.stack, 0x0F, 1);
            MaterialServices::set_render_state(&mut side.stack, 0x19, 5);
        }
        // The billboard's and the puff's draws through a camera with the
        // far plane `z_far`, under the scene's planes.
        let mut frame = |z_far, planes| {
            engine.set_scene_planes(planes);
            let before = engine.render().stack.shading.device.backend.draws.len();
            let mut camera = super::super::ViewCamera::new((64, 64), 35.0, 2.0, z_far);
            engine.frame_scene(FrameInput::idle(0.0), &mut camera, None, Some(&mut Fields));
            triangle(&mut engine);
            engine.render().stack.shading.device.backend.draws[before..].to_vec()
        };
        let near = frame(21_000.0, None);
        let scene = frame(
            250_000.0,
            Some(ScenePlanes {
                far_pass: 250_000.0,
                near_pass: 21_000.0,
            }),
        );
        let whole = frame(250_000.0, None);
        assert_eq!((near.len(), scene.len(), whole.len()), (4, 4, 4));
        for ((near, scene), whole) in near.iter().zip(&scene).zip(&whole).take(3) {
            assert_eq!(scene.constants.projection, near.constants.projection);
            assert_ne!(scene.constants.projection, whole.constants.projection);
        }
        assert_eq!(
            scene[3].constants.projection, whole[3].constants.projection,
            "after the effects, the frame's own camera"
        );
        assert!(scene[1].constants.alpha_test.is_some_and(|(_, r)| r == 5));
        std::fs::remove_dir_all(&dir).ok();
    }

    /// `CliAsteroidTickFields` draws each field whole before the next: the
    /// first field's billboard, its cube, the second's billboard, its cube,
    /// each under its own field's fog.
    #[test]
    fn the_fields_are_drawn_one_after_the_other() {
        use super::super::field_mesh::{
            AsteroidFieldDraw, FIELD_STRIDE, FieldCubes, FieldMesh, FieldMeshId,
        };
        use super::super::light::{ModelFog, ModelLighting};
        use super::super::{BillboardFans, FanVertex, SceneDraw, SceneEffects, SceneFan};
        struct Fields;
        impl SceneEffects<RecordingBackend> for Fields {
            fn draw_phase(&mut self, _: &mut SceneDraw<'_, RecordingBackend>) {}
            fn asteroid_fields(&mut self, _: &mut dyn Camera) -> Vec<AsteroidFieldDraw> {
                [None, Some(700.0)]
                    .map(|end| {
                        let fog = end.map(|end| ModelFog {
                            color: 0xff10_2030,
                            start: 0.0,
                            end,
                        });
                        let fan = SceneFan {
                            texture: 0,
                            blend: (5, 6),
                            vertices: [[0.0, 0.0, -5.0], [1.0, 0.0, -5.0], [0.0, 1.0, -5.0]]
                                .map(|position| FanVertex {
                                    position,
                                    color: [1.0; 4],
                                    uv: [0.0; 2],
                                })
                                .to_vec(),
                        };
                        AsteroidFieldDraw {
                            billboards: BillboardFans {
                                opaque: vec![fan],
                                blended: Vec::new(),
                            },
                            fog,
                            meshes: vec![FieldCubes {
                                mesh: FieldMeshId(0),
                                diffuse: [1.0; 3],
                                ambient: [1.0; 3],
                                fading: false,
                                cubes: vec![(
                                    neuron_core::math::Transform::IDENTITY.to_words(),
                                    1.0,
                                )],
                                lighting: Some(ModelLighting {
                                    fog,
                                    ..ModelLighting::default()
                                }),
                                dynamic: false,
                            }],
                        }
                    })
                    .to_vec()
            }
        }
        let dir = std::env::temp_dir().join(format!("outpost-field-order-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a scratch folder");
        let mode = crate::window::DisplayMode {
            width: 64,
            height: 64,
            fullscreen: false,
        };
        let mut config = super::super::EngineConfig::new(&dir, mode);
        config.font_backend = Some(Box::new(crate::text::font::fake::FakeBackend::default()));
        config.audio_device = false;
        let mut engine: super::super::Engine<RecordingBackend> =
            super::super::Engine::new(config, RecordingBackend::default()).expect("the engine");
        engine.field_meshes.push(Some(FieldMesh {
            vertices: vec![0u8; FIELD_STRIDE * 3],
            vertex_count: 3,
            indices: vec![0, 1, 2],
            material: None,
            primitive: 4,
            models: Vec::new(),
        }));
        let before = engine.render().stack.shading.device.backend.draws.len();
        let mut camera = super::super::ViewCamera::new((64, 64), 35.0, 2.0, 1000.0);
        engine.frame_scene(FrameInput::idle(0.0), &mut camera, None, Some(&mut Fields));
        let draws = engine.render().stack.shading.device.backend.draws[before..].to_vec();
        // A cube is lit, a billboard is not (`LIGHTING` 0).
        let order: Vec<_> = draws
            .iter()
            .map(|d| (d.key.cull == Cull::None, d.constants.fog.is_some()))
            .collect();
        assert_eq!(
            order,
            [(true, false), (false, false), (true, true), (false, true)]
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    /// `CliAsteroidDrawNearField`'s cube draws: one indexed draw per cube;
    /// an opaque cube without blending at alpha reference 0x7f, a cube
    /// below alpha 1 with the blend table at 5 (set once until an opaque
    /// cube), and the two saved states back after the field.
    #[test]
    fn the_field_cubes_switch_tables_by_alpha() {
        use super::super::field_mesh::{FIELD_STRIDE, FieldCubes, FieldMesh, FieldMeshId};
        use crate::render::material::MaterialServices;
        let dir = std::env::temp_dir().join(format!("outpost-field-cubes-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a scratch folder");
        let mode = crate::window::DisplayMode {
            width: 64,
            height: 64,
            fullscreen: false,
        };
        let mut config = super::super::EngineConfig::new(&dir, mode);
        config.font_backend = Some(Box::new(crate::text::font::fake::FakeBackend::default()));
        config.audio_device = false;
        let engine: super::super::Engine<RecordingBackend> =
            super::super::Engine::new(config, RecordingBackend::default()).expect("the engine");
        let mut vertices = vec![0u8; FIELD_STRIDE * 3];
        for (i, p) in [[0.0f32, 0.0, -5.0], [1.0, 0.0, -5.0], [0.0, 1.0, -5.0]]
            .iter()
            .enumerate()
        {
            for (k, w) in p.iter().enumerate() {
                let at = i * FIELD_STRIDE + k * 4;
                vertices[at..at + 4].copy_from_slice(&w.to_le_bytes());
            }
        }
        let mesh = FieldMesh {
            vertices,
            vertex_count: 3,
            indices: vec![0, 1, 2],
            material: None,
            primitive: 4,
            models: Vec::new(),
        };
        let identity = neuron_core::math::Transform::IDENTITY.to_words();
        let field = FieldCubes {
            mesh: FieldMeshId(0),
            diffuse: [15.0 / 255.0; 3],
            ambient: [15.0 / 255.0; 3],
            fading: false,
            cubes: vec![
                (identity, 1.0),
                (identity, 0.5),
                (identity, 0.25),
                (identity, 1.0),
            ],
            lighting: None,
            dynamic: false,
        };
        let mut side = engine.render();
        let stack = &mut side.stack;
        MaterialServices::set_render_state(stack, 0x0F, 1);
        MaterialServices::set_render_state(stack, 0x19, 5);
        MaterialServices::set_render_state(stack, RS_ALPHAREF, 0x33);
        let before = stack.shading.device.backend.draws.len();
        let mut lights = super::super::lights::EngineLights::default();
        let drawn = draw_field_cubes(stack, &mut lights, &mesh, &field, &identity);
        assert_eq!(drawn, 4);
        let draws = &stack.shading.device.backend.draws[before..];
        assert_eq!(draws.len(), 4, "one draw per cube");
        let refs: Vec<_> = draws
            .iter()
            .map(|d| d.constants.alpha_test.map(|(_, r)| r))
            .collect();
        assert_eq!(refs, [Some(0x7f), Some(5), Some(5), Some(0x7f)]);
        let blended: Vec<bool> = draws.iter().map(|d| d.key.blend.is_some()).collect();
        assert_eq!(blended, [false, true, true, false]);
        assert_eq!(
            MaterialServices::render_state(stack, RS_ALPHAREF),
            0x33,
            "put back"
        );
        // The scene's fog, when the field carries it.
        let fogged = FieldCubes {
            cubes: vec![(identity, 1.0)],
            lighting: Some(super::super::light::ModelLighting {
                ambient: 0xff0f_0a2d,
                lights: Vec::new(),
                fog: Some(super::super::light::ModelFog {
                    color: 0xff0a_071e,
                    start: 0.0,
                    end: 1000.0,
                }),
                unlit: false,
            }),
            ..field.clone()
        };
        let before = stack.shading.device.backend.draws.len();
        assert_eq!(
            draw_field_cubes(stack, &mut lights, &mesh, &fogged, &identity),
            1
        );
        let draw = &stack.shading.device.backend.draws[before];
        assert!(draw.constants.fog.is_some(), "fogged");
        // `CliDynamicAsteroidDraw`: the same switch by each rock's alpha.
        let rocks = FieldCubes {
            cubes: vec![(identity, 0.5), (identity, 1.0)],
            dynamic: true,
            ..field
        };
        let before = stack.shading.device.backend.draws.len();
        assert_eq!(
            draw_field_cubes(stack, &mut lights, &mesh, &rocks, &identity),
            2
        );
        let draws = &stack.shading.device.backend.draws[before..];
        let refs: Vec<_> = draws
            .iter()
            .map(|d| d.constants.alpha_test.map(|(_, r)| r))
            .collect();
        assert_eq!(refs, [Some(5), Some(0x7f)]);
        let blended: Vec<bool> = draws.iter().map(|d| d.key.blend.is_some()).collect();
        assert_eq!(blended, [true, false]);
    }
}
