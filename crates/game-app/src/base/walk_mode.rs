//! Walk mode's controller (`base_walk.cpp`, `FBaseWalkController`; decision
//! O7, work package P6.3): with the toggle on, the room's player character
//! leaves its idle script and walks by the keys, the room camera follows
//! behind it, and a held mouse button looks around while the interface
//! fades.
//!
//! The state ([`WalkMode`]) is shared by the four places the C++ calls it
//! from: the input router (the keys and the clicks), the engine's frame
//! (the mouse's read and the interface's opacity, [`WalkLook`]), the
//! scripts that take a character over ([`release_for_script`]) and the
//! base's tick, which owns the room and does the rest (the
//! `ClientLocationHost` part below).
//!
//! `ReleasePlayer` gives the character its place, its script and the camera
//! back. Outside the base's tick only its look's half can run; the rest
//! waits, [`WalkMode::release_due`], for the base's next step, which runs
//! it before anything of the room is read.

use std::cell::RefCell;
use std::rc::Rc;

use neuron_client::engine::{DeformableId, DeformablePlay, InterfaceLook};
use neuron_client::input::mouse::MouseRead;
use neuron_client::ui::tree::Ui;
use neuron_core::scene::InstanceId;

use super::body_calls::{BodyCalls, Slot};
use super::character_object::SharedCharacter;
use super::script_sequence::{SavedCamera, SequenceHost};
use super::walk::{InterfaceFade, LookMode, MouseLook, WalkPose};
use crate::hud_events::HudEvents;

/// `WM_KEYDOWN`, `WM_KEYUP` and `WM_SYSKEYUP`.
const WM_KEYDOWN: u32 = 0x100;
const WM_KEYUP: u32 = 0x101;
const WM_SYSKEYUP: u32 = 0x105;

/// `FBaseWalkController::bKeys`' keys: W, S, A, D and Shift.
const KEYS: [u32; 5] = [0x57, 0x53, 0x41, 0x44, 0x10];

/// The motion's place among the bodies' motions; no DEFORMABLE's serial
/// gets this far.
pub const WALK_MOTION: Slot = (u32::MAX, 0);

/// `SetMotion`'s animations with their rates: standing, walking, running.
const MOTIONS: [(&[u8], f32); 3] = [
    (b"Sc_MLBODY_STND_IDLE_000LV_xa_04", 1.0),
    (b"Sc_MLBODY_WLKG_000LV_XA_01", 1.525),
    (b"Sc_MLBODY_RNNG_CYCL_000LV_XD_00", 0.9556),
];

/// `AcquirePlayer`'s camera: its half field of view and near plane.
pub const WALK_HALF_FOV: f32 = 35.0;
pub const WALK_NEAR: f32 = 0.05;

/// The character that walks, with what it gets back.
#[derive(Clone, Debug, PartialEq)]
pub struct WalkPlayer {
    pub room: u32,
    pub character: SharedCharacter,
    /// The body when it was taken (`Deformable`).
    pub body: DeformableId,
    /// The body's root bone.
    pub root: InstanceId,
    /// `bOwnPlayer`: made for the walk, in a room without a player.
    pub own: bool,
    pub position: [f32; 3],
    pub orientation: [f32; 9],
    pub height: f32,
    pub camera: SavedCamera,
    /// `SavedScript`: its idle script.
    pub script: Option<Vec<u8>>,
    /// `bSavedNoUpdate`.
    pub no_update: bool,
    /// `MotionKind`: the motion playing, by [`MOTIONS`].
    pub motion: Option<usize>,
}

/// `FBaseWalkController`.
#[derive(Clone, Debug, PartialEq)]
pub struct WalkMode {
    /// The toggle.
    pub enabled: bool,
    looking: bool,
    consume_look_events: bool,
    /// After an interaction: no walk until the buttons are up again.
    pub waiting_for_release: bool,
    keys: [bool; 5],
    /// `CursorX`, `CursorY`: where the look began.
    cursor: (i32, i32),
    /// `SavedCursorFlag`.
    saved_cursor: bool,
    pub pose: WalkPose,
    mouse_look: MouseLook,
    fade: InterfaceFade,
    pub player: Option<WalkPlayer>,
    /// `ReleasePlayer(true)` waits for the base's next step.
    pub release_due: bool,
    /// `ClientInputIsActive` and the foreground window: the game has the
    /// keyboard.
    window_active: bool,
    /// `RoomAvailable` and `WorldAvailable` of the player's room, as the
    /// base's tick left them.
    pub room_open: bool,
}

impl Default for WalkMode {
    fn default() -> Self {
        WalkMode {
            enabled: false,
            looking: false,
            consume_look_events: false,
            waiting_for_release: false,
            keys: [false; 5],
            cursor: (0, 0),
            saved_cursor: true,
            pose: WalkPose::default(),
            mouse_look: MouseLook::default(),
            fade: InterfaceFade::default(),
            player: None,
            release_due: false,
            window_active: true,
            room_open: false,
        }
    }
}

/// The controller as its callers share it.
pub type SharedWalk = Rc<RefCell<WalkMode>>;

impl WalkMode {
    /// A character walks (one that is to be let go does not).
    #[must_use]
    pub fn walking(&self) -> bool {
        self.player.is_some() && !self.release_due
    }

    /// `BaseWalkIsLooking`.
    #[must_use]
    pub fn looking(&self) -> bool {
        self.looking
    }

    /// `InputAvailable`: the game has the keyboard, no modal or focused
    /// window and no captured control, and the server's tick runs.
    fn input_available(&self, ui: &mut Ui, focus: bool) -> bool {
        self.window_active
            && ui.modal_capture_count == 0
            && !focus
            && !ui.any_captured()
            && !ui.services.skip_local_server_tick()
    }

    /// `BaseWalkShouldDrawInterface`'s part of the controller, for the
    /// windows ([`super::base_walk::draws_interface`]).
    fn publish(&self, ui: &mut Ui) {
        ui.look_shows_interface =
            self.looking && self.saved_cursor && self.fade.opacity() > 0.0 && self.room_open;
    }

    /// `ReleaseLook`. The look keeps the cursor where it began each frame,
    /// so only its drawing changes here.
    pub fn release_look(&mut self, ui: &mut Ui) {
        if let Some(drawn) = self.end_look() {
            ui.cursor_drawn = drawn;
        }
        self.publish(ui);
    }

    /// The look ended with the keys let go: the cursor's drawing to put
    /// back, if the player was looking.
    fn end_look(&mut self) -> Option<bool> {
        let was = std::mem::take(&mut self.looking);
        self.consume_look_events = false;
        self.fade.tick(0.0, false);
        self.keys = [false; 5];
        was.then_some(self.saved_cursor)
    }

    /// `BaseWalkTick`'s fade.
    pub fn tick_fade(&mut self, dt: f32, ui: &mut Ui) {
        self.fade.tick(dt, self.looking);
        self.publish(ui);
    }

    /// The base's tick is done: whether the player's room is still open to
    /// the walk.
    pub fn set_room_open(&mut self, open: bool, ui: &mut Ui) {
        self.room_open = open;
        self.publish(ui);
    }

    /// `BaseWalkFocusLost`, and the focus back.
    pub fn window_focus(&mut self, gained: bool, ui: &mut Ui) {
        self.window_active = gained;
        if !gained {
            self.release_look(ui);
        }
    }

    /// `ReleasePlayer(true)` from outside the base's tick: the look ends
    /// now, the rest runs in the base's next step.
    pub fn release(&mut self, ui: &mut Ui) {
        self.release_look(ui);
        self.release_due = self.player.is_some();
    }

    /// `BaseWalkBeforeInteraction`.
    pub fn before_interaction(&mut self, ui: &mut Ui) {
        if self.walking() {
            self.release(ui);
        }
        self.waiting_for_release = self.enabled;
    }

    /// `BaseWalkHandleKey`: true for a walk's key, which goes no further.
    /// A key's release is always seen.
    pub fn handle_key(&mut self, message: u32, key: u32, ui: &mut Ui, focus: bool) -> bool {
        if !self.enabled {
            return false;
        }
        let index = KEYS.iter().position(|&k| k == key);
        if (message == WM_KEYUP || message == WM_SYSKEYUP)
            && let Some(i) = index
        {
            self.keys[i] = false;
        }
        if !self.walking() || !self.input_available(ui, focus) {
            return false;
        }
        if message != WM_KEYDOWN && message != WM_KEYUP {
            return false;
        }
        let Some(i) = index else {
            return false;
        };
        self.keys[i] = message == WM_KEYDOWN;
        true
    }

    /// `BaseWalkConsumeMouseEvent`: true for an event of the look, which
    /// goes no further; a left press on a window other than walk mode's
    /// own panel lets the player go first. `left_press`: a left button
    /// down.
    pub fn consume_mouse_event(&mut self, left_press: bool, ui: &mut Ui) -> bool {
        if self.looking || self.consume_look_events {
            return true;
        }
        if self.enabled
            && left_press
            && let Some(hover) = ui.hover()
            && !ui
                .find_by_name(super::base_walk::NAME)
                .is_some_and(|panel| ui.is_descendant_of(hover, panel))
        {
            self.before_interaction(ui);
        }
        false
    }

    /// `BaseWalkMouseFrame` on the frame's read: the cursor to put back
    /// while the player looks around and in the frame the look ends.
    /// `target`: whether the cursor is on something to click, asked at a
    /// left press only; `release_hover`: `ReleaseHoveredHotspot`.
    pub fn mouse_frame(
        &mut self,
        ui: &mut Ui,
        focus: bool,
        read: &MouseRead,
        target: &mut dyn FnMut(&mut Ui) -> bool,
        release_hover: &mut dyn FnMut(),
    ) -> Option<(i32, i32)> {
        let was_looking = self.looking;
        let input = self.input_available(ui, focus);
        if self.waiting_for_release && read.buttons & 3 == 0 && input {
            self.waiting_for_release = false;
        }
        let available =
            self.walking() && input && self.room_open && (was_looking || ui.cursor_drawn);
        let pressed = !was_looking
            && available
            && read.buttons & 1 != 0
            && self.mouse_look.previous_buttons & 1 == 0;
        let on_target = pressed && target(ui);
        let mode = self.mouse_look.update(read.buttons, available, on_target);
        self.consume_look_events = was_looking || mode != LookMode::None;
        if mode != LookMode::None {
            if !self.looking {
                self.cursor = read.start;
                self.saved_cursor = ui.cursor_drawn;
                release_hover();
                self.looking = true;
            }
            // A look begins without a turn, from where the camera is.
            #[allow(clippy::cast_precision_loss)]
            let (dx, dy) = if was_looking {
                (read.dx as f32, read.dy as f32)
            } else {
                (0.0, 0.0)
            };
            self.pose.look(dx, dy, mode == LookMode::Steer);
            ui.cursor_drawn = false;
            self.publish(ui);
            return Some(self.cursor);
        }
        if was_looking {
            // The keys still held keep walking.
            ui.cursor_drawn = self.saved_cursor;
            self.looking = false;
            self.fade.tick(0.0, false);
            self.publish(ui);
            return Some(self.cursor);
        }
        None
    }

    /// `FBaseWalkInterfaceDraw`: the opacity the interface draws at. A
    /// modal can draw it while the base's tick is held, before the look is
    /// let go.
    pub fn opacity(&self, ui: &mut Ui, focus: bool) -> f32 {
        if self.looking
            && self.player.is_some()
            && self.room_open
            && self.input_available(ui, focus)
        {
            self.fade.opacity()
        } else {
            1.0
        }
    }

    /// The keys' directions, forward and to the right, and whether Shift
    /// runs.
    #[must_use]
    pub fn steps(&self) -> (f32, f32, bool) {
        let axis = |plus: bool, minus: bool| f32::from(i8::from(plus) - i8::from(minus));
        let [w, s, a, d, shift] = self.keys;
        (axis(w, s), axis(d, a), shift)
    }

    /// Whether the input is there for the tick (`InputAvailable`).
    pub fn tick_input(&mut self, ui: &mut Ui, focus: bool) {
        if !self.input_available(ui, focus) {
            self.release_look(ui);
        }
    }

    /// `BaseWalkLeaveBase`'s flags.
    pub fn leave(&mut self) {
        self.enabled = false;
        self.waiting_for_release = false;
        self.mouse_look = MouseLook::default();
        self.room_open = false;
    }
}

/// Walk mode in the engine's frame: the mouse's read and the interface's
/// opacity, over the events' controller and hotspots.
pub struct WalkLook(pub Rc<RefCell<HudEvents>>);

impl InterfaceLook for WalkLook {
    fn opacity(&mut self, ui: &mut Ui) -> f32 {
        let events = self.0.borrow();
        let walk = Rc::clone(&events.walk);
        let focus = events.input_focus().is_some();
        drop(events);
        let walk = walk.borrow();
        walk.opacity(ui, focus)
    }

    fn mouse_frame(&mut self, ui: &mut Ui, read: &MouseRead) -> Option<(i32, i32)> {
        let events = self.0.borrow();
        let (walk, hotspots) = (Rc::clone(&events.walk), Rc::clone(&events.hotspots));
        let focus = events.input_focus().is_some();
        drop(events);
        let mut target = |ui: &mut Ui| {
            let (x, y) = read.start;
            #[allow(clippy::cast_precision_loss)]
            let ray = ui.camera.unproject(x as f32, y as f32);
            ui.pick(ray).is_some() || hotspots.borrow().find_at((x, y)).is_some()
        };
        walk.borrow_mut()
            .mouse_frame(ui, focus, read, &mut target, &mut || {
                hotspots.borrow_mut().release_hover();
            })
    }
}

/// The player's motion of `kind` ([`MOTIONS`]) on its body in place of the
/// one playing (`SetMotion`), heading where the character faces.
pub fn set_motion(bodies: &BodyCalls, player: &mut WalkPlayer, yaw: f32, kind: usize) {
    if player.motion == Some(kind) {
        return;
    }
    bodies.stop_motion(WALK_MOTION);
    let (name, speed) = MOTIONS[kind];
    #[allow(clippy::cast_possible_truncation)]
    let twist = (f64::from(yaw) + f64::from(std::f32::consts::PI)) as f32;
    // Flag 2 loops; no root motion adds up over the loops.
    let play = DeformablePlay {
        time: 0.0,
        blend: 0.15,
        speed,
        scale: 1.0,
        flags: 2,
        twist,
    };
    bodies.start_motion(WALK_MOTION, player.body, name, &play, None, None);
    player.motion = Some(kind);
}

/// The player's body back where it stood (`ReleasePlayer`'s pose half):
/// the pose with its height, then the exact root, which the pose's floor
/// offsets move.
fn restore_pose(bodies: &BodyCalls, player: &WalkPlayer) {
    bodies.stop_motion(WALK_MOTION);
    if player.character.borrow().lod.body != Some(player.body) {
        return;
    }
    bodies.set_pose(
        player.body,
        Some(player.position),
        Some(player.orientation),
        None,
        None,
    );
    player.character.borrow_mut().height = player.height;
    bodies.place_root(player.root, player.position, true);
}

/// `BaseWalkCharacterScriptStarting`: a script takes `character` over. A
/// walking player of the room goes back to its place first, with the
/// camera (queued before the script's own writes) and the cursor; its idle
/// script stays away, as the take-over ends it anyway.
pub fn release_for_script(
    bodies: &BodyCalls,
    character: &SharedCharacter,
    host: &mut dyn SequenceHost,
) {
    let Some(walk) = bodies.walk() else {
        return;
    };
    let mut walk = walk.borrow_mut();
    if !walk
        .player
        .as_ref()
        .is_some_and(|p| !p.own && Rc::ptr_eq(&p.character, character))
    {
        return;
    }
    if let Some(drawn) = walk.end_look() {
        host.cursor_draw(drawn);
    }
    if let Some(player) = walk.player.take() {
        restore_pose(bodies, &player);
        host.restore_room_camera(player.room, &player.camera);
    }
    walk.release_due = false;
    walk.waiting_for_release = walk.enabled;
}

/// What [`super::location_host::ClientLocationHost`] needs to give a
/// player back in its own time: the pose is restored here, the camera and
/// the script by the host.
pub(super) fn restore_player(bodies: &BodyCalls, player: &WalkPlayer) {
    restore_pose(bodies, player);
}

/// A pose of the controller written to the player's body (`ApplyPose`):
/// the clips' own root motion does not count.
pub(super) fn apply_pose(bodies: &BodyCalls, player: &WalkPlayer, pose: &WalkPose, update: bool) {
    bodies.set_pose(
        player.body,
        Some(pose.position),
        Some(pose.character_orientation()),
        None,
        None,
    );
    bodies.place_root(player.root, pose.position, update);
}
