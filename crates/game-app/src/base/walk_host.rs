//! Walk mode in the base's tick (`base_walk.cpp`; work package P6.3): the
//! half of the controller that owns the room, over the location's host.
//! [`super::walk_mode`] has the state and the calls made elsewhere.

use std::cell::RefCell;
use std::rc::Rc;

use super::room_data::Frame;
use game_sim::protocol::base_props::CharacterProperties;

use super::character_object::{
    CharacterCx, CharacterDesc, CharacterLod, CharacterObject, SharedCharacter, set_own_script,
    start_own_script,
};
use super::location_host::ClientLocationHost;
use super::room_runtime::CharacterFind;
use super::script_sequence::{RoomSource, SavedCamera};
use super::walk::WalkPose;
use super::walk_mode::{
    SharedWalk, WALK_HALF_FOV, WALK_NEAR, WalkPlayer, apply_pose, restore_player, set_motion,
};

/// The costume of a player made for the walk.
const WALK_COSTUME: &[u8] = b"rellan";

/// What a release gives back (`ReleasePlayer(bRestore, bResumeOwnScript)`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Release {
    /// The place, the camera and the idle script.
    Restore,
    /// The idle script alone.
    Resume,
    /// Nothing: the room goes.
    Drop,
}

impl ClientLocationHost<'_> {
    fn walk(&self) -> Option<SharedWalk> {
        self.events.map(|e| Rc::clone(&e.borrow().walk))
    }

    /// `HudGetInputFocus() != nullptr`.
    fn input_focused(&self) -> bool {
        self.events
            .is_some_and(|e| e.borrow().input_focus().is_some())
    }

    /// The player made for the walk, which no slot of its room holds.
    pub(super) fn walk_avatar(&self) -> Option<(u32, SharedCharacter)> {
        let walk = self.walk()?;
        let walk = walk.borrow();
        let player = walk.player.as_ref().filter(|p| p.own)?;
        Some((player.room, Rc::clone(&player.character)))
    }

    /// `RoomAvailable`: the room is made, its camera does not move, and
    /// neither the letterbox nor the fade is there or on its way.
    fn walk_room_available(&self, room: u32) -> bool {
        self.runtimes
            .get(&room)
            .is_some_and(|r| !r.camera_move.moving)
            && self.cinema.as_deref().is_none_or(|c| {
                c.letterbox.target == 0.0
                    && c.letterbox.amount == 0.0
                    && c.fade.target == 0.0
                    && c.fade.level == 0.0
            })
    }

    /// `WorldAvailable`: the room, and a character with its body that no
    /// script has.
    fn walk_world_available(&self, room: u32, character: Option<&SharedCharacter>) -> bool {
        self.walk_room_available(room)
            && character.is_some_and(|c| {
                let c = c.borrow();
                c.lod.body.is_some() && c.script_state == 0
            })
    }

    /// `ReleasePlayer`.
    fn walk_release(&mut self, walk: &SharedWalk, how: Release, rooms: Option<&dyn RoomSource>) {
        if let Some(ui) = self.ui.as_deref_mut() {
            walk.borrow_mut().release_look(ui);
        }
        let player = {
            let mut w = walk.borrow_mut();
            w.release_due = false;
            w.player.take()
        };
        let Some(player) = player else {
            return;
        };
        self.begin_body_calls();
        if how == Release::Restore {
            restore_player(&self.sequences.bodies, &player);
            if let Some(runtime) = self.runtimes.get_mut(&player.room) {
                let camera = &mut runtime.camera;
                camera.set_transform(&player.camera.transform);
                camera.set_half_fov_x(player.camera.half_fov_x);
                camera.set_z_near(player.camera.z_near);
            }
        } else {
            self.sequences
                .bodies
                .stop_motion(super::walk_mode::WALK_MOTION);
        }
        let character = &player.character;
        let idle = {
            let c = character.borrow();
            c.lod.body == Some(player.body) && c.script_state == 0 && c.own_script.is_none()
        };
        if how != Release::Drop
            && !player.own
            && idle
            && let Some(rooms) = rooms
        {
            self.with_script_cx(rooms, |sequences, cx| {
                set_own_script(character, player.script.as_deref(), false, sequences, cx);
            });
            character.borrow_mut().no_update = player.no_update;
        }
        if player.own
            && let Some(engine) = self.engine.as_deref_mut()
        {
            character.borrow_mut().destroy(engine);
        }
    }

    /// The release a click or the toggle asked for since the base's last
    /// step.
    pub(super) fn walk_settle(&mut self, rooms: &dyn RoomSource) {
        if let Some(walk) = self.walk()
            && walk.borrow().release_due
        {
            self.walk_release(&walk, Release::Restore, Some(rooms));
        }
    }

    /// `BaseWalkBeforeInteraction` in the base's own step
    /// (`FCharacterObject::Slot12`).
    pub(super) fn walk_interaction(&mut self, rooms: &dyn RoomSource) {
        let Some(walk) = self.walk() else {
            return;
        };
        if let Some(ui) = self.ui.as_deref_mut() {
            walk.borrow_mut().before_interaction(ui);
        }
        self.walk_settle(rooms);
    }

    /// `SuspendPlayer(bSameRoom)`: a fade in the same room keeps the
    /// classic view for later; a script or a moving camera has its own.
    fn walk_suspend(&mut self, walk: &SharedWalk, same_room: bool, rooms: &dyn RoomSource) {
        let camera_taken = {
            let w = walk.borrow();
            let Some(player) = w.player.as_ref() else {
                return;
            };
            self.runtimes
                .get(&player.room)
                .is_some_and(|r| r.camera_move.moving)
                || self
                    .cinema
                    .as_deref()
                    .is_some_and(|c| c.letterbox.target != 0.0 || c.letterbox.amount != 0.0)
                || player.character.borrow().script_state != 0
        };
        let how = if same_room && !camera_taken {
            Release::Restore
        } else {
            Release::Resume
        };
        self.walk_release(walk, how, Some(rooms));
    }

    /// `RoomControlPlayerCharacter(room)`.
    fn walk_room_player(&mut self, room: u32) -> Option<SharedCharacter> {
        self.runtimes
            .get(&room)?
            .find_character(CharacterFind::Player, self.reports)
    }

    /// `CreateWalkPlayer`: a character of its own body on the room's first
    /// standing player placement, else its first player placement.
    fn walk_create(&mut self, room: u32, rooms: &dyn RoomSource) -> Option<SharedCharacter> {
        let game = self.game?;
        let placement = {
            let placements = &self.runtimes.get(&room)?.placements;
            let of_player = || placements.iter().filter(|p| p.char_type == 1);
            of_player()
                .find(|p| p.posture == 0)
                .or_else(|| of_player().next())?
                .clone()
        };
        let costume = game.costumes.get_costume(
            game_sim::data::costume::nickname_id(WALK_COSTUME),
            self.reports,
        );
        let props = CharacterProperties {
            costume: game_sim::protocol::costume::Costume {
                parts: costume.part_ids,
                accessories: costume.accessory_ids,
            },
            ..CharacterProperties::default()
        };
        let mut no_shared = CharacterLod::default();
        let frame: Frame = placement.frame;
        let mut object = CharacterObject::load(
            room,
            &CharacterDesc {
                props: &props,
                placement: Some((usize::MAX, &placement)),
                script_spatial: false,
                frame,
            },
            &mut CharacterCx {
                game,
                engine: self
                    .engine
                    .as_deref_mut()
                    .map(|e| -> &mut dyn crate::engine_instance::InstanceEngine { e }),
                reports: self.reports,
                shared: &mut no_shared,
            },
        );
        // `PlacementIndex` -1: it stands on none of the room's.
        object.placement = None;
        let made = Rc::new(RefCell::new(object));
        self.with_script_cx(rooms, |sequences, cx| {
            start_own_script(&made, false, sequences, cx);
        });
        Some(made)
    }

    /// `AcquirePlayer`: what the character gets back is kept, its idle
    /// script ends, and the camera takes the walk's lens.
    fn walk_acquire(
        &mut self,
        walk: &SharedWalk,
        room: u32,
        character: &SharedCharacter,
        own: bool,
        rooms: &dyn RoomSource,
    ) -> bool {
        let Some(scene) = self.engine.as_deref().and_then(|e| e.scene_handle()) else {
            return false;
        };
        let (Some(body), Some(root)) = ({
            let c = character.borrow();
            (c.lod.body, c.root(self.engine.as_deref()))
        }) else {
            return false;
        };
        let Some(camera) = self.runtimes.get(&room).map(|r| {
            let c = &r.camera;
            let mut transform = [0.0; 12];
            transform[..9].copy_from_slice(&c.orientation);
            transform[9..].copy_from_slice(&c.position);
            SavedCamera {
                transform,
                half_fov_x: c.half_fov_x_deg,
                z_near: c.z_near,
                z_far: c.z_far,
            }
        }) else {
            return false;
        };
        let position = scene.instance_position(Some(root)).to_words();
        let orientation = super::scene_components::words(&scene.instance_orientation(Some(root)));
        let mut player = {
            let c = character.borrow();
            WalkPlayer {
                room,
                character: Rc::clone(character),
                body,
                root,
                own,
                position,
                orientation,
                height: c.height,
                camera,
                script: c.own_script_name.clone(),
                no_update: c.no_update,
                motion: None,
            }
        };
        let pose = WalkPose::standing(position, &orientation);
        self.with_script_cx(rooms, |sequences, cx| {
            set_own_script(character, None, false, sequences, cx);
        });
        character.borrow_mut().no_update = false;
        if let Some(runtime) = self.runtimes.get_mut(&room) {
            runtime.camera.set_half_fov_x(WALK_HALF_FOV);
            runtime.camera.set_z_near(WALK_NEAR);
        }
        self.begin_body_calls();
        set_motion(&self.sequences.bodies, &mut player, pose.yaw, 0);
        let mut w = walk.borrow_mut();
        w.pose = pose;
        w.player = Some(player);
        true
    }

    /// `BaseWalkTick(dt)` in the room `room`: the toggle's panel, then with
    /// walk mode on the player taken, let go or walked by the keys.
    pub(super) fn walk_tick(&mut self, dt: f32, room: u32, rooms: &dyn RoomSource) {
        if !super::walk_mode::ENABLED {
            return;
        }
        let Some(walk) = self.walk() else {
            return;
        };
        self.walk_settle(rooms);
        let letterbox = self.cinema.as_deref().map_or(0.0, |c| c.letterbox.amount);
        if let Some(ui) = self.ui.as_deref_mut() {
            walk.borrow_mut().tick_fade(dt, ui);
            super::base_walk::tick(ui, &walk, letterbox);
        }
        if !walk.borrow().enabled {
            return;
        }
        let mut character = self.walk_room_player(room);
        if character.is_none() {
            character = walk
                .borrow()
                .player
                .as_ref()
                .filter(|p| p.own && p.room == room)
                .map(|p| Rc::clone(&p.character));
        }
        let mut available = self.walk_world_available(room, character.as_ref());
        let held = walk.borrow().player.as_ref().map(|p| {
            let same = character.as_ref().is_some_and(|c| {
                Rc::ptr_eq(c, &p.character) && c.borrow().lod.body == Some(p.body)
            });
            (p.room == room, same)
        });
        if let Some((same_room, same)) = held
            && !(same_room && same && available)
        {
            self.walk_suspend(&walk, same_room, rooms);
            character = self.walk_room_player(room);
            available = self.walk_world_available(room, character.as_ref());
        }
        if walk.borrow().waiting_for_release || !self.walk_room_available(room) {
            return;
        }
        let mut made = false;
        if character.is_none() {
            character = self.walk_create(room, rooms);
            made = character.is_some();
            available = self.walk_world_available(room, character.as_ref());
        }
        let Some(character) = character else {
            return;
        };
        if !available
            || (walk.borrow().player.is_none()
                && !self.walk_acquire(&walk, room, &character, made, rooms))
        {
            if made && let Some(engine) = self.engine.as_deref_mut() {
                character.borrow_mut().destroy(engine);
            }
            return;
        }
        let focus = self.input_focused();
        let mut w = walk.borrow_mut();
        if let Some(ui) = self.ui.as_deref_mut() {
            w.tick_input(ui, focus);
        }
        let (forward, strafe, running) = w.steps();
        let moving = w.pose.step(forward, strafe, running, dt);
        let kind = match (moving, running) {
            (false, _) => 0,
            (true, false) => 1,
            (true, true) => 2,
        };
        drop(w);
        self.begin_body_calls();
        let mut w = walk.borrow_mut();
        let pose = w.pose;
        if let Some(player) = w.player.as_mut() {
            set_motion(&self.sequences.bodies, player, pose.yaw, kind);
            apply_pose(&self.sequences.bodies, player, &pose, false);
        }
    }

    /// `BaseWalkAfterWorldUpdate`: the animated root back at the
    /// controller's place, and the camera behind it.
    pub(super) fn walk_after_world(&mut self, rooms: &dyn RoomSource) {
        let Some(walk) = self.walk() else {
            return;
        };
        let Some((room, character)) = walk
            .borrow()
            .player
            .as_ref()
            .map(|p| (p.room, Rc::clone(&p.character)))
        else {
            return;
        };
        if !self.walk_world_available(room, Some(&character)) {
            self.walk_suspend(&walk, true, rooms);
            return;
        }
        self.begin_body_calls();
        let w = walk.borrow();
        if let Some(player) = w.player.as_ref() {
            apply_pose(&self.sequences.bodies, player, &w.pose, true);
        }
        if let Some(runtime) = self.runtimes.get_mut(&room) {
            runtime.camera.set_transform(&w.pose.camera_transform());
        }
    }

    /// The tick's letterbox and fade are done: whether the mouse and the
    /// interface's draw still find the player's room open.
    pub(super) fn walk_room_checked(&mut self) {
        let Some(walk) = self.walk() else {
            return;
        };
        let player = walk
            .borrow()
            .player
            .as_ref()
            .map(|p| (p.room, Rc::clone(&p.character)));
        let open = player.is_some_and(|(room, c)| self.walk_world_available(room, Some(&c)));
        if let Some(ui) = self.ui.as_deref_mut() {
            walk.borrow_mut().set_room_open(open, ui);
        }
    }

    /// `BaseWalkIsLooking`.
    pub(super) fn walk_looking(&self) -> bool {
        self.walk().is_some_and(|w| w.borrow().looking())
    }

    /// `BaseWalkRoomDestroyed(room)`.
    pub(super) fn walk_room_destroyed(&mut self, room: u32) {
        if let Some(walk) = self.walk()
            && walk
                .borrow()
                .player
                .as_ref()
                .is_some_and(|p| p.room == room)
        {
            self.walk_release(&walk, Release::Drop, None);
        }
    }

    /// `BaseWalkLeaveBase`: the player let go as it is, walk mode off and
    /// its panel deleted.
    pub(super) fn walk_leave(&mut self) {
        if let Some(walk) = self.walk() {
            self.walk_release(&walk, Release::Drop, None);
            walk.borrow_mut().leave();
        }
        if let Some(ui) = self.ui.as_deref_mut() {
            super::base_walk::leave(ui);
        }
    }
}
