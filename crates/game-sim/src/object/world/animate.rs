//! Bay doors, gates and docking points in the world: the playbacks
//! `PlayScript` binds at spawn (`CShip::init`'s `bay_door_anim`,
//! `CSolar::init`'s `open_anim`, `CEqObj::init_docking_points`' one per
//! docking sphere with an animation), `open_bay` and `close_bay`,
//! `CSolar::activate` for gates, `CEqObj::activate` for docking points,
//! the per-frame state updates (`update_docking_animations` at the end of
//! `CEqObj::update`), and the playback part of `AnimDB::Update`
//! (`Add(int)`, `MixerWalk`, `FilterObjects`). See [`crate::object::anim`]
//! for the state machines.
//!
//! # Docking points
//!
//! The docking points of a ship or solar are [`crate::object::Equipped`]'s
//! `docking_points`, in the archetype's `docking_sphere` order; a point's
//! index is the dock port the server and the AI name. The docking server
//! (P3.3) and the docking behaviours drive them through
//! [`World::activate_docking_point`] (`CEqObj::activate`): an active
//! point's animation opens from its start, an inactive one closes from its
//! end, each through `update_docking_animations` the next time the object
//! updates (a solar updates only near a player or while it is kept updated,
//! [`World::set_always_update`]: the server's `ListD4`, which a queued dock
//! request joins). Each start is a [`WorldEvent::DockAnim`]
//! (`notify(DockAnimEnded, flag)`); [`World::docking_activate_state`] is
//! `get_activate_state`.

use neuron_core::anim::AnimScript;
use neuron_core::vfs::{FsDesc, UtfFileSystem};

use crate::equip::types;
use crate::object::anim::{self, Playback};
use crate::object::{KindData, ObjHandle, ObjectKind};

use super::{DoorNotice, World, WorldEvent};

/// A playback registered with `AnimDB::Add(PlaybackId)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AnimKind {
    /// A ship's bay doors.
    Bay,
    /// A gate's animation.
    Gate,
    /// A docking point's animation, by the point's index.
    Dock(usize),
}

/// `CEqObj::activate`'s answer (`ObjActivateResult`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActivateResult {
    /// 0: no such docking point (or no equipped object).
    Failed,
    /// 1: the point's state changed.
    Changed,
    /// 2: it already was in that state.
    NoChange,
}

impl World {
    /// `GetNamedDuration`: the duration of the animation `name` of an
    /// archetype file, `None` when the file has no such animation
    /// (`PlayScript` returns -1).
    pub(crate) fn anim_duration(&self, path: &[u8], name: &[u8]) -> Option<f32> {
        let assets = self.assets.as_ref()?;
        if path.is_empty() || name.is_empty() {
            return None;
        }
        let mut fs = UtfFileSystem::open(
            &assets.host,
            &FsDesc::read(path).with_implementation(b"UTF"),
        )
        .ok()?;
        let script = AnimScript::open(&mut fs).ok().flatten()?;
        let entry = script.get(name)?;
        Some(entry.longest_channel().map_or(-1.0, |c| c.duration()))
    }

    /// The bay, gate and docking-point playbacks of a new object.
    pub(crate) fn init_animations(&mut self, h: ObjHandle) {
        let Some(o) = self.objects.get(h) else {
            return;
        };
        let (kind, archetype) = (o.kind, o.archetype);
        let gate = matches!(&o.data, KindData::Solar(sd) if sd.dest_system != 0);
        let path = self.archetype_path(kind, archetype);
        // `init_docking_points`: one playback per docking sphere with an
        // animation the archetype's script has (`PlayScript`; -1 is
        // reported in the reference and leaves the point without one).
        let names: Vec<Vec<u8>> = o
            .equipped
            .as_deref()
            .map(|eq| eq.docking_points.iter().map(|p| p.anim.clone()).collect())
            .unwrap_or_default();
        let playbacks: Vec<Option<Playback>> = names
            .iter()
            .map(|n| self.anim_duration(&path, n).map(Playback::new))
            .collect();
        // The same scripts in the animation mixer, on the object's
        // instance, so that their channels move the parts (D182).
        let root = self.objects.get(h).and_then(|o| o.engine.instance);
        let script = if names.iter().any(|n| !n.is_empty()) && root.is_some() {
            self.anim_script(&path)
        } else {
            None
        };
        let mixers: Vec<Option<u32>> = names
            .iter()
            .map(|n| {
                let script = script.as_ref().filter(|_| !n.is_empty())?;
                self.animation
                    .play_script(&self.scene, script, root, n, 0, 0)
            })
            .collect();
        if let Some(eq) = self
            .objects
            .get_mut(h)
            .and_then(|o| o.equipped.as_deref_mut())
        {
            for ((point, playback), mixer) in
                eq.docking_points.iter_mut().zip(playbacks).zip(mixers)
            {
                point.playback = playback;
                point.mixer = mixer;
            }
        }
        let name = match kind {
            ObjectKind::Ship => self
                .data
                .archetypes
                .ships
                .get(&archetype)
                .map(|s| self.strings.get(s.bay_door_anim).to_vec()),
            // `CSolar::init` plays the open animation of a gate only (a
            // destination system).
            ObjectKind::Solar if gate => self
                .data
                .archetypes
                .solars
                .get(&archetype)
                .map(|s| self.strings.get(s.open_anim).to_vec()),
            _ => None,
        }
        .unwrap_or_default();
        if name.is_empty() {
            return;
        }
        let playback = self.anim_duration(&path, &name).map(Playback::new);
        // The script in the mixer as well, as the docking points': an
        // airlock's leaves are in the ship's way until it moves them, and
        // a ship's bay doors open.
        let mixer = if playback.is_some() && root.is_some() {
            self.anim_script(&path).and_then(|script| {
                self.animation
                    .play_script(&self.scene, &script, root, &name, 0, 0)
            })
        } else {
            None
        };
        if let Some(o) = self.objects.get_mut(h) {
            match &mut o.data {
                KindData::Ship(s) => {
                    s.bay_anim = playback;
                    s.bay_mixer = mixer;
                }
                KindData::Solar(s) => {
                    s.gate_anim = playback;
                    s.gate_mixer = mixer;
                }
                _ => {}
            }
        }
    }

    /// `CShip::flush_animations`: the bay doors' animation is gone for
    /// good, the doors stay where they are, and the bay opens and closes at
    /// once from now on. `CEqObj::flush_animations` drops the docking points
    /// too, whose next use then reads past an empty vector; here they stay
    /// (D996).
    pub(crate) fn flush_bay_animation(&mut self, h: ObjHandle) {
        let Some(KindData::Ship(s)) = self.objects.get_mut(h).map(|o| &mut o.data) else {
            return;
        };
        s.bay_anim = None;
        let mixer = s.bay_mixer.take();
        self.anim_playbacks.retain(|p| *p != (h, AnimKind::Bay));
        if let Some(id) = mixer {
            self.animation.destroy_script(&self.scene, id);
        }
    }

    fn register_playback(&mut self, h: ObjHandle, kind: AnimKind) {
        if !self.anim_playbacks.contains(&(h, kind)) {
            self.anim_playbacks.push((h, kind));
        }
    }

    fn playback_mut(&mut self, h: ObjHandle, kind: AnimKind) -> Option<&mut Playback> {
        let o = self.objects.get_mut(h)?;
        match (&mut o.data, kind) {
            (KindData::Ship(s), AnimKind::Bay) => s.bay_anim.as_mut(),
            (KindData::Solar(s), AnimKind::Gate) => s.gate_anim.as_mut(),
            (_, AnimKind::Dock(i)) => o
                .equipped
                .as_deref_mut()?
                .docking_points
                .get_mut(i)?
                .playback
                .as_mut(),
            _ => None,
        }
    }

    /// `CEqObj::activate(on, index)`: sets docking point `index` active or
    /// not; its animation follows at the object's next update.
    pub fn activate_docking_point(
        &mut self,
        h: ObjHandle,
        on: bool,
        index: usize,
    ) -> ActivateResult {
        let Some(point) = self
            .objects
            .get_mut(h)
            .and_then(|o| o.equipped.as_deref_mut())
            .and_then(|eq| eq.docking_points.get_mut(index))
        else {
            return ActivateResult::Failed;
        };
        let was = point.active;
        point.active = on;
        if was == on {
            ActivateResult::NoChange
        } else {
            ActivateResult::Changed
        }
    }

    /// `CEqObj::get_activate_state`: each docking point's active flag, and
    /// whether any is active.
    #[must_use]
    pub fn docking_activate_state(&self, h: ObjHandle) -> (Vec<bool>, bool) {
        let states: Vec<bool> = self
            .objects
            .get(h)
            .and_then(|o| o.equipped.as_deref())
            .map(|eq| eq.docking_points.iter().map(|p| p.active).collect())
            .unwrap_or_default();
        let any = states.iter().any(|&a| a);
        (states, any)
    }

    /// `IObjRW`'s `activate(on, index)` as the object's class answers it:
    /// `CSolar::activate` for a solar, else [`Self::activate_docking_point`]
    /// (`CEqObj::activate`). A system gate sets its `GateAnimDirection`
    /// whatever the index (the reference only logs an index other than 0)
    /// and answers whether the direction changed; a lane ring answers
    /// [`ActivateResult::Changed`] and keeps nothing, so every activation
    /// of a ring (a lane granted or released for a ship, the ship's id as
    /// the index) is told to the players; any other solar is an equipped
    /// object's.
    pub fn activate_object(&mut self, h: ObjHandle, on: bool, index: u32) -> ActivateResult {
        if let Some(o) = self.objects.get(h)
            && let KindData::Solar(_) = &o.data
        {
            let type_bits = o.simple.type_bits;
            if crate::object::solar::is_system_gate(type_bits) {
                return match self.activate_gate(h, on) {
                    Some(true) => ActivateResult::Changed,
                    Some(false) => ActivateResult::NoChange,
                    None => ActivateResult::Failed,
                };
            }
            if crate::object::solar::is_lane_ring(type_bits) {
                return ActivateResult::Changed;
            }
        }
        match usize::try_from(index) {
            Ok(at) => self.activate_docking_point(h, on, at),
            Err(_) => ActivateResult::Failed,
        }
    }

    /// `get_activate_state` as the object's class answers it:
    /// `CSolar::get_activate_state` for a solar (a system gate: its
    /// `GateAnimDirection` alone; a lane ring: nothing, and false), else
    /// [`Self::docking_activate_state`] (`CEqObj::get_activate_state`).
    #[must_use]
    pub fn activate_state(&self, h: ObjHandle) -> (Vec<bool>, bool) {
        if let Some(o) = self.objects.get(h)
            && let KindData::Solar(solar) = &o.data
        {
            let type_bits = o.simple.type_bits;
            if crate::object::solar::is_system_gate(type_bits) {
                let open = solar.gate_anim_direction;
                return (vec![open], open);
            }
            if crate::object::solar::is_lane_ring(type_bits) {
                return (Vec::new(), false);
            }
        }
        self.docking_activate_state(h)
    }

    /// `CEqObj::update_docking_animations`: every docking point with a
    /// playback opens or closes as it is active or not
    /// ([`anim::update_dock_point`]); each start notifies `DockAnimEnded`
    /// and registers the playback with `AnimDB`.
    pub(crate) fn update_docking_animations(&mut self, h: ObjHandle) {
        let Some(o) = self.objects.get_mut(h) else {
            return;
        };
        let id = o.simple.id;
        let Some(eq) = o.equipped.as_deref_mut() else {
            return;
        };
        let mut added = Vec::new();
        let mut mixed = Vec::new();
        for (index, point) in eq.docking_points.iter_mut().enumerate() {
            let Some(playback) = point.playback.as_mut() else {
                continue;
            };
            let step = anim::update_dock_point(point.active, playback, &mut point.last_duration);
            if let Some(open) = step.notify {
                self.events.push(WorldEvent::DockAnim {
                    obj: id,
                    index,
                    open,
                });
                self.door_notices.push((h, DoorNotice::Dock { open }));
            }
            if let Some((reverse, start, add)) = step.play {
                playback.eval(reverse, start);
                if add {
                    added.push(index);
                }
                if let Some(id) = point.mixer {
                    mixed.push((id, reverse, start, add));
                }
            }
        }
        for index in added {
            self.register_playback(h, AnimKind::Dock(index));
        }
        // `EvalPlayback(channel, reverse, start, 1, 0, 1, 1, 0)` and
        // `AnimDB::Add` on the mixer's playback: its channels move the
        // parts, and Phases D and E the free parts' golems (D182).
        for (id, reverse, start, add) in mixed {
            self.eval_and_add(h, id, reverse, start, add);
        }
    }

    /// `EvalPlayback(id, reverse, start, 1, 0, 1, 1, 0)` on the mixer's
    /// playback `id` of `h` and, with `add`, `AnimDB::Add`.
    fn eval_and_add(&mut self, h: ObjHandle, id: u32, reverse: bool, start: f32, add: bool) {
        self.animation.eval_playback(
            &self.scene,
            id,
            u32::from(reverse),
            start,
            1.0,
            0.0,
            1.0,
            1.0,
            None,
        );
        if add {
            self.ambient_add(h, id);
        }
    }

    /// `AnimDB::Update`'s playback part: every registered playback runs
    /// for `dt` (`MixerWalk`).
    pub(crate) fn advance_playbacks(&mut self, dt: f32) {
        for (h, kind) in self.anim_playbacks.clone() {
            if let Some(p) = self.playback_mut(h, kind) {
                p.advance(dt);
            }
        }
    }

    /// `AnimDB::Update`'s last phase: the finished playbacks leave the
    /// list (`FilterObjects`).
    pub(crate) fn filter_playbacks(&mut self) {
        let list = std::mem::take(&mut self.anim_playbacks);
        self.anim_playbacks = list
            .into_iter()
            .filter(|&(h, kind)| self.playback_mut(h, kind).is_some_and(|p| !p.finished()))
            .collect();
    }

    fn bay_request(&mut self, h: ObjHandle, open: bool) -> f64 {
        let Some(o) = self.objects.get_mut(h) else {
            return 0.0;
        };
        let id = o.simple.id;
        let KindData::Ship(s) = &mut o.data else {
            return 0.0;
        };
        let s = s.as_mut();
        let req = if open {
            anim::open_bay(
                &mut s.bay_door_counter,
                &mut s.bay_state,
                s.bay_anim.as_mut(),
            )
        } else {
            anim::close_bay(
                &mut s.bay_door_counter,
                &mut s.bay_state,
                s.bay_anim.as_mut(),
            )
        };
        let mixer = s.bay_mixer;
        if req.play {
            self.register_playback(h, AnimKind::Bay);
            // `EvalPlayback(BayAnim, !open, -2, 1, 0, 1, 1, 0)` and
            // `AnimDB::Add`.
            if let Some(id) = mixer {
                self.eval_and_add(h, id, !open, -2.0, true);
            }
        }
        if let Some(opened) = req.changed {
            self.events.push(WorldEvent::BayDoor {
                ship: id,
                open: opened,
            });
            self.door_notices
                .push((h, DoorNotice::Bay { open: opened }));
            if let Some(eq) = self
                .objects
                .get_mut(h)
                .and_then(|o| o.equipped.as_deref_mut())
            {
                for slot in eq.equipment.traverse(types::SHIELD, false) {
                    if let Some(e) = eq.equipment.get_mut(slot) {
                        e.activate_base(!opened);
                    }
                }
            }
        }
        req.time
    }

    /// `CShip::open_bay`: the doors open on the first request; the time
    /// they need.
    pub fn open_bay(&mut self, h: ObjHandle) -> f64 {
        self.bay_request(h, true)
    }

    /// `CShip::close_bay`: the doors close on the last request.
    pub fn close_bay(&mut self, h: ObjHandle) -> f64 {
        self.bay_request(h, false)
    }

    /// `CShip::update`'s bay part.
    pub(crate) fn update_bay(&mut self, h: ObjHandle) {
        if let Some(KindData::Ship(s)) = self.objects.get_mut(h).map(|o| &mut o.data) {
            let s = s.as_mut();
            anim::update_bay(&mut s.bay_state, s.bay_anim.as_ref());
        }
    }

    /// `CSolar::activate` of a system gate: opens or closes it; whether
    /// the direction changed. `None` for any other object.
    pub fn activate_gate(&mut self, h: ObjHandle, on: bool) -> Option<bool> {
        let o = self.objects.get_mut(h)?;
        if !crate::object::solar::is_system_gate(o.simple.type_bits) {
            return None;
        }
        let KindData::Solar(s) = &mut o.data else {
            return None;
        };
        let old = s.gate_anim_direction;
        s.gate_anim_direction = on;
        Some(old != on)
    }

    /// `CSolar::update_system_gate`.
    pub(crate) fn update_solar_gate(&mut self, h: ObjHandle, dt: f32) {
        let Some(o) = self.objects.get_mut(h) else {
            return;
        };
        let (id, type_bits) = (o.simple.id, o.simple.type_bits);
        let KindData::Solar(s) = &mut o.data else {
            return;
        };
        if !crate::object::solar::is_system_gate(type_bits) {
            return;
        }
        let finished = s.gate_anim.is_none_or(|p| p.finished());
        let step = anim::update_system_gate(
            &mut s.gate_anim_state,
            &mut s.gate_anim_timer,
            s.gate_anim_direction,
            s.gate_anim.is_some(),
            finished,
            dt,
        );
        if let (Some(reverse), Some(p)) = (step.play, s.gate_anim.as_mut()) {
            p.eval(reverse, -2.0);
        }
        let mixer = s.gate_mixer;
        if let Some(reverse) = step.play {
            self.register_playback(h, AnimKind::Gate);
            // `EvalPlayback(GateAnim, reverse, -2, 1, 0, 1, 1, 0)` and
            // `AnimDB::Add`.
            if let Some(id) = mixer {
                self.eval_and_add(h, id, reverse, -2.0, true);
            }
        }
        if let Some(code) = step.notify {
            self.events.push(WorldEvent::Gate { solar: id, code });
            self.door_notices.push((h, DoorNotice::Gate { code }));
        }
    }
}
