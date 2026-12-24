//! The space script camera (`space_camera_script.cpp`, `FScriptCamera`;
//! work package P5.4): the camera a mission's `Act_CallSceneScript` hands
//! to the client (`SendServerRequestSpaceScript`, `SetupSpaceScriptCamera`).
//! A scene script (`.thn`) drives it. Its MONITOR entity (type 4) writes
//! the camera's transform (the camera sink), and the entity with a
//! `main_object` property reads the watched object's pose in the starting
//! frame (the object sink). The script's transform is composed onto the
//! starting one each frame. The camera reports itself finished when the
//! script has played.
//!
//! What the camera does to the rest of the client goes out through
//! [`ScriptEffects`]: the letterbox target (`SetLetterboxTarget(1 or 0,
//! 3)`) and the cinematic view (`NotifyCinematicView`, the player ship's
//! invincibility request to the server).

use std::cell::RefCell;
use std::rc::Rc;

use game_sim::data::{DataSource, Reports};
use game_sim::object::{ObjHandle, World};
use neuron_client::scene_script::ScriptModule;
use neuron_client::scene_script::playback::controls::{EntityControls, interface};
use neuron_core::math::{Matrix, Transform, Vector, inverse_transform, mul_matrix, mul_transform};

use crate::base::script_sequence::SceneProgram;
use crate::space_camera::GameCamera;

/// `kScriptCameraNameMax`: a longer name is cut to this many bytes.
pub const NAME_MAX: usize = 0x103;

/// The entity type the camera sink binds (`kScriptEntityTypeCamera`, the
/// scripts' MONITOR).
pub const CAMERA_ENTITY: i32 = 4;

/// The user property of the entity the object sink binds.
pub const MAIN_OBJECT: &[u8] = b"main_object";

/// `kScriptStateFinished`.
pub const STATE_FINISHED: i32 = 4;

/// `kLetterboxSpeed`.
pub const LETTERBOX_SPEED: f32 = 3.0;

/// The source the load warning names.
pub const SOURCE: &str = "Client\\space\\ScriptCamera.cpp";

/// What a script request carries (`SetupSpaceScriptCamera`'s arguments).
#[derive(Clone, Debug, PartialEq)]
pub struct ScriptRequest {
    /// The object the script places itself around.
    pub object: Option<ObjHandle>,
    /// The script's data-relative path.
    pub name: Vec<u8>,
    /// The starting transform (orientation words, then position); `None`
    /// keeps the camera's.
    pub transform: Option<[f32; 12]>,
}

/// A request the receiver queues for the in-flight controller, taken in
/// order: a script camera's setup (`SetupSpaceScriptCamera`, slot 62), a
/// camera mode by name (`RequestSpaceCameraMode`, slot 89's `"player"`) or
/// the docking camera at a frame (`SetDockingCameraTransform`, the
/// player's launch from a dock).
#[derive(Clone, Debug, PartialEq)]
pub enum SpaceCameraRequest {
    /// `SetupSpaceScriptCamera(object, transform, name)`.
    Script(ScriptRequest),
    /// `RequestSpaceCameraMode(name)`: `SwitchSpaceCameraMode(name, null)`
    /// once the controller exists.
    Mode(&'static [u8]),
    /// `SetDockingCameraTransform(csys)`: the docking camera's frame
    /// (position, orientation) and its view-dirty byte, written whether or
    /// not the controller exists; then, once it does,
    /// `SwitchSpaceCameraMode("docking", null)`.
    Docking(neuron_core::math::Vector, neuron_core::math::Matrix),
    /// `SetStaticCameraTransform(csys)`: the same for the static camera and
    /// `"static"` (a mission's `Act_StaticCam`). Its cancel key
    /// (`space_camera_static.cpp:60`) is not here: both missions that use it
    /// start a scene in the same trigger.
    Static(neuron_core::math::Vector, neuron_core::math::Matrix),
}

/// What activating or deactivating the camera asks of the client, in
/// order.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ScriptEffect {
    /// `SetLetterboxTarget(target, speed)`.
    Letterbox { target: f32, speed: f32 },
    /// `NotifyCinematicView(active)`.
    Cinematic(bool),
    /// `FadeOut()` (the docking camera's,
    /// [`crate::space_camera_docking`]).
    FadeOut,
    /// The docking approach's `if (!IsLetterboxVisible())
    /// { SetLetterboxTarget(1.0f, 3.0f); SetClientMouseCursorDrawFlag(0); }`
    /// (`space_state.cpp:186-193`).
    DockingBars,
}

/// The effects queued for the client.
pub type ScriptEffects = Vec<ScriptEffect>;

/// The two sinks' fields (`FScriptCamTransform` and
/// `FScriptCamObjectTransform`), shared with the controls the script
/// holds.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Sinks {
    /// The camera sink's position and orientation, which the script writes.
    camera_position: [f32; 3],
    camera_orientation: [f32; 9],
    /// The object sink's first frame: the starting transform, copied in at
    /// activation.
    frame_a: Transform,
    /// The object sink's cached pose of the watched object.
    object_position: Vector,
    object_orientation: Matrix,
}

impl Default for Sinks {
    fn default() -> Self {
        Sinks {
            camera_position: [0.0; 3],
            camera_orientation: [0.0; 9],
            frame_a: Transform::IDENTITY,
            object_position: Vector::ZERO,
            object_orientation: Matrix::IDENTITY,
        }
    }
}

/// The camera sink: the script's writes, read back after each tick.
struct CameraSink(Rc<RefCell<Sinks>>);

impl EntityControls for CameraSink {
    fn interfaces(&self) -> u32 {
        interface::GEO
    }
    fn set_position(&mut self, position: [f32; 3]) {
        self.0.borrow_mut().camera_position = position;
    }
    fn set_orientation(&mut self, orientation: [f32; 9]) {
        self.0.borrow_mut().camera_orientation = orientation;
    }
    fn get_position(&mut self, out: &mut [f32; 3]) {
        *out = self.0.borrow().camera_position;
    }
    fn get_orientation(&mut self, out: &mut [f32; 9]) {
        *out = self.0.borrow().camera_orientation;
    }
}

/// The object sink: writes are dropped; reads give the watched object's
/// pose (its last one when it is gone) in the starting frame.
struct ObjectSink(Rc<RefCell<Sinks>>);

impl EntityControls for ObjectSink {
    fn interfaces(&self) -> u32 {
        interface::GEO
    }
    fn get_position(&mut self, out: &mut [f32; 3]) {
        let s = self.0.borrow();
        *out = inverse_transform(&s.frame_a, s.object_position).to_words();
    }
    fn get_orientation(&mut self, out: &mut [f32; 9]) {
        let s = self.0.borrow();
        let transposed = s.frame_a.rotation.transpose();
        *out = mul_matrix(&transposed, &s.object_orientation).to_words();
    }
}

/// `FScriptCamera`'s own fields.
pub struct ScriptCamera {
    /// +0x104 the script's path, up to [`NAME_MAX`] bytes.
    pub name: Vec<u8>,
    /// +0x214 the starting transform.
    pub start: Transform,
    /// The object sink's watched object.
    pub watched: Option<ObjHandle>,
    /// +0xf8 the loaded script.
    program: Option<SceneProgram>,
    sinks: Rc<RefCell<Sinks>>,
    /// The entity bound to the camera sink, -1 for none.
    pub camera_entity: i32,
    /// The entity bound to the object sink, -1 for none.
    pub object_entity: i32,
    /// The scene-script module the camera loads its scripts with.
    module: ScriptModule,
}

impl Default for ScriptCamera {
    fn default() -> Self {
        ScriptCamera::new()
    }
}

impl std::fmt::Debug for ScriptCamera {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ScriptCamera")
            .field("name", &String::from_utf8_lossy(&self.name))
            .field("loaded", &self.program.is_some())
            .field("camera_entity", &self.camera_entity)
            .field("object_entity", &self.object_entity)
            .finish_non_exhaustive()
    }
}

impl ScriptCamera {
    /// `ScriptCameraConstruct`: no name, the identity start, no script,
    /// both entities unbound.
    #[must_use]
    pub fn new() -> ScriptCamera {
        ScriptCamera {
            name: Vec::new(),
            start: Transform::IDENTITY,
            watched: None,
            program: None,
            sinks: Rc::new(RefCell::new(Sinks::default())),
            camera_entity: -1,
            object_entity: -1,
            module: ScriptModule::new(),
        }
    }

    /// Whether a script is loaded.
    #[must_use]
    pub fn loaded(&self) -> bool {
        self.program.is_some()
    }

    /// `TearDownScript`: nothing without a script; otherwise the entities
    /// detached, the script released, the name cleared and the object let
    /// go.
    fn tear_down(&mut self) {
        let Some(mut program) = self.program.take() else {
            return;
        };
        let player = program.player_mut();
        if self.camera_entity != -1 {
            let _ = player.detach(self.camera_entity);
            self.camera_entity = -1;
        }
        if self.object_entity != -1 {
            let _ = player.detach(self.object_entity);
            self.object_entity = -1;
        }
        self.name.clear();
        self.watched = None;
    }

    /// `ScriptCameraSetup(name, object, transform)`: any script torn down,
    /// the object watched, the name kept (cut to [`NAME_MAX`]), and the
    /// starting transform set when one is given.
    pub fn setup(&mut self, request: &ScriptRequest) {
        self.tear_down();
        self.watched = request.object;
        let name = neuron_core::hash::c_str(&request.name);
        self.name = name[..name.len().min(NAME_MAX)].to_vec();
        if let Some(t) = request.transform {
            self.start = Transform::from_words(t);
        }
    }

    /// `ScriptCameraActivate(rect)`: the script loaded from the data
    /// (`GetFullFilename`), the start copied into the object sink, the
    /// MONITOR entity bound to the camera sink and the `main_object`
    /// entity to the object sink (the last of each wins), the script
    /// started; then the base activation, the letterbox target 1 and the
    /// cinematic view. A script that does not load leaves the camera
    /// without one and answers false, before any effect.
    pub fn activate(
        &mut self,
        camera: &mut GameCamera,
        rect: [i32; 4],
        source: Option<&dyn DataSource>,
        reports: &mut Reports,
        effects: &mut ScriptEffects,
    ) -> bool {
        self.sinks.borrow_mut().frame_a = self.start;
        let program =
            source.and_then(|s| SceneProgram::load(s, &self.name, &mut self.module, reports));
        let Some(mut program) = program else {
            reports.push(
                SOURCE,
                0x6a,
                format!(
                    "*** WARNING: ScriptCamera load failed: {}",
                    String::from_utf8_lossy(&self.name)
                ),
            );
            return false;
        };
        let player = program.player_mut();
        let count = i32::try_from(player.live_entity_count()).unwrap_or(i32::MAX);
        let handles: Vec<i32> = player.entity_handles().collect();
        for index in 0..count {
            let kind = usize::try_from(index)
                .ok()
                .and_then(|i| handles.get(i))
                .and_then(|&h| player.entity_snap(h))
                .map(|e| e.kind);
            if kind == Some(CAMERA_ENTITY) {
                let _ = player.attach(index, Box::new(CameraSink(Rc::clone(&self.sinks))));
                self.camera_entity = index;
            }
            if player.user_prop(index, MAIN_OBJECT).is_some() {
                let _ = player.attach(index, Box::new(ObjectSink(Rc::clone(&self.sinks))));
                self.object_entity = index;
            }
        }
        let _ = player.start(0);
        self.program = Some(program);
        let base = camera.activate(rect);
        effects.push(ScriptEffect::Letterbox {
            target: 1.0,
            speed: LETTERBOX_SPEED,
        });
        effects.push(ScriptEffect::Cinematic(true));
        base
    }

    /// `ScriptCameraDeactivate`: the script torn down, the cinematic view
    /// ended and the letterbox target 0, with or without a script.
    pub fn deactivate(&mut self, effects: &mut ScriptEffects) {
        self.tear_down();
        effects.push(ScriptEffect::Cinematic(false));
        effects.push(ScriptEffect::Letterbox {
            target: 0.0,
            speed: LETTERBOX_SPEED,
        });
    }

    /// The watched object's pose cached for the object sink, as
    /// `FScriptCamObjectTransform::GetPosition` and `GetOrientation` read it
    /// live at each call (`space_camera_script.cpp:285-335`); without an
    /// object the last pose stays, as the C++ sink keeps the last place it
    /// saw. Taken before the script starts ([`Self::activate`]'s caller)
    /// and before each tick, so a script that places its camera from its
    /// object at the start reads its own object, not the previous
    /// script's (PT34: `m01a_rev2_04.thn` on object 28 placed from
    /// `_03`'s object 25).
    pub fn refresh_object(&mut self, world: &World) {
        if let Some(o) = self.watched.and_then(|h| world.get(h)) {
            let mut s = self.sinks.borrow_mut();
            s.object_position = o.engine.position;
            s.object_orientation = o.engine.orientation;
        }
    }

    /// The object sink's cached position (tests).
    #[cfg(test)]
    #[must_use]
    pub fn object_position(&self) -> neuron_core::math::Vector {
        self.sinks.borrow().object_position
    }

    /// `ScriptCameraUpdate(dt)`: nothing without a script; otherwise the
    /// watched object's pose cached for the object sink, the script ticked
    /// by `dt` in whole milliseconds, and the camera sink's transform
    /// composed onto the start into the camera's frame.
    pub fn update(&mut self, camera: &mut GameCamera, world: &World, dt: f32) {
        if self.program.is_none() {
            return;
        }
        self.refresh_object(world);
        let Some(program) = self.program.as_mut() else {
            return;
        };
        let ms = neuron_core::num::trunc_to_i32(f64::from(dt) * 1000.0);
        let _ = program.player_mut().tick(ms);
        let s = *self.sinks.borrow();
        let local = Transform::new(
            Matrix::from_words(s.camera_orientation),
            Vector::from_words(s.camera_position),
        );
        let world_t = mul_transform(&self.start, &local);
        // `SetWorld`: the pose and the view marked stale, so the frame's
        // view follows the script.
        camera
            .camera
            .set_world(world_t.rotation, world_t.translation);
    }

    /// `ScriptCameraIsFinished`: no script, or the script's state is
    /// finished.
    #[must_use]
    pub fn is_finished(&self) -> bool {
        self.program
            .as_ref()
            .is_none_or(|p| p.player().state() == STATE_FINISHED)
    }
}
