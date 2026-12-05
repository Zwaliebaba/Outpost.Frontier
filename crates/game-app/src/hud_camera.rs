//! The HUD camera's command face and its per-frame input
//! (`space_camera_game.cpp`): `HudCameraActivate`'s accelerator group and
//! nine command registrations, `HudCameraDerivedDeactivate`'s removal,
//! `HudCameraOnEvent`, and `HudCameraUpdate`'s fire latch, fire step and
//! key steering.
//!
//! The cockpit, chase, turret and rear-view cameras are HUD cameras
//! ([`is_hud_camera`]). The event face keeps its state where the
//! command dispatcher reaches it ([`HudCameraEvents`], shared by the
//! client's [`crate::hud_events::HudEvents`] and the space state's
//! controller): the six steering halves, the fire latch and its change
//! flag, and the lock toggles the space state makes before its frame. The
//! steering's two function-local statics and the ramp
//! (`G_HudSteerRamp`) live there too, for the client's life, as the C++'s
//! statics do.
//!
//! The fire step ([`update_fire`]) gives every gun the aim point the
//! `Targetable_Objects` element left at its last render and says what to
//! fire; the space state fires it (`CliShipFireWeapons`) before the
//! steering ([`update_steering`]), as the update does.
//!
//! The update's head, the cursor and letterbox latch under control
//! exclusion 4 ([`cinematic_latch`]), is recorded by the space update and
//! applied by the client after it (D2019). The hazard warning
//! (`UpdateHudHazardWarning`, [`crate::hud::hazard`]) runs in the client
//! after the visit scan.

use std::cell::RefCell;
use std::rc::Rc;

use neuron_client::ui::services::HudRecord;
use neuron_client::ui::tree::Ui;
use neuron_core::math::Vector;

use crate::player_behavior::{FlightFrame, PlayerFlight, PlayerShip};
use crate::space_camera::SpaceCameraMode;

/// `HudCameraUpdate`'s head with a ship watched: under control exclusion 4
/// (cinematic) the software cursor is not drawn and the bars come in;
/// otherwise the cursor is drawn and the bars go out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CinematicLatch {
    /// `SetClientMouseCursorDrawFlag(0)` and, bars not showing,
    /// `SetLetterboxTarget(1, 3)`.
    Excluded,
    /// `SetClientMouseCursorDrawFlag(1)` and, bars showing,
    /// `SetLetterboxTarget(0, 3)`.
    Clear,
}

/// The letterbox's speed the latch sets (per second).
pub const LATCH_LETTERBOX_SPEED: f32 = 3.0;

/// `HudCameraUpdate`'s latch: none unless the camera watches a ship (class
/// mask 0x503); an excluded ship's latch is skipped while the local
/// server's tick is held (`IsClientServerTickPaused`).
#[must_use]
pub fn cinematic_latch(
    world: &game_sim::object::World,
    watched: Option<game_sim::object::ObjHandle>,
    server_paused: bool,
) -> Option<CinematicLatch> {
    let o = world.get(watched?)?;
    if !o.is(game_sim::object::class::SHIP) {
        return None;
    }
    let excluded = o
        .as_equipped()
        .is_some_and(|e| e.control_exclusion & 4 != 0);
    if excluded {
        (!server_paused).then_some(CinematicLatch::Excluded)
    } else {
        Some(CinematicLatch::Clear)
    }
}

/// The latch applied: the cursor's draw flag to set, and the letterbox's
/// new target when the bars must move.
#[must_use]
pub fn apply_latch(latch: CinematicLatch, letterbox_visible: bool) -> (bool, Option<f32>) {
    match latch {
        CinematicLatch::Excluded => (false, (!letterbox_visible).then_some(1.0)),
        CinematicLatch::Clear => (true, letterbox_visible.then_some(0.0)),
    }
}

/// One of the space update's cursor steps, as the client applies them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CursorStep {
    /// A camera switch's cursor change (`SwitchSpaceCameraMode`).
    Switch(crate::space_camera::CursorChange),
    /// `HudCameraUpdate`'s latch.
    Latch(CinematicLatch),
}

/// The camera switches' cursor changes and the latch, which came after the
/// first `at` of them, in the order the space update made them.
#[must_use]
pub fn cursor_steps(
    changes: &[crate::space_camera::CursorChange],
    latch: Option<(usize, CinematicLatch)>,
) -> Vec<CursorStep> {
    let mut steps: Vec<CursorStep> = changes.iter().copied().map(CursorStep::Switch).collect();
    if let Some((at, latch)) = latch {
        steps.insert(at.min(steps.len()), CursorStep::Latch(latch));
    }
    steps
}

/// The accelerator group the HUD camera registers (`IDR_COCKPIT`).
pub const COCKPIT_GROUP: &[u8] = b"IDR_COCKPIT";

/// `HudCameraActivate`'s event ids, in its registration order.
pub const COCKPIT_EVENTS: [u32; 9] = [0x5c, 0x2a, 0x2b, 0x2c, 0x2d, 0x2e, 0x2f, 0xc7, 0xc8];

/// The fire command (`KeyMapIsCommandHeld(0xc7)`).
pub const EVENT_FIRE: u32 = 0xc7;

/// `G_HudSteerRampRate`.
const STEER_RAMP_RATE: f32 = 2.0;

/// `G_HudShiftSteerExponent`.
const SHIFT_STEER_EXPONENT: f32 = 2.0;

/// `.rdata 0x005dc124`: the squared change that sends a new direction.
const SEND_THRESHOLD_SQ: f32 = 1.000_000_1e-6;

/// A camera mode whose class is a `FHudCamera` (its `Activate` is
/// `HudCameraActivate`, its `Deactivate` `HudCameraDerivedDeactivate`).
#[must_use]
pub fn is_hud_camera(mode: SpaceCameraMode) -> bool {
    matches!(
        mode,
        SpaceCameraMode::FirstPerson
            | SpaceCameraMode::ThirdPerson
            | SpaceCameraMode::Turret
            | SpaceCameraMode::Rearview
    )
}

/// The HUD camera's event state and its steering's statics.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct HudCameraEvents {
    /// `G_HudKeySteerPosX`, `NegX`, `PosY`, `NegY`, `PosZ`, `NegZ`.
    pub steer: [f32; 6],
    /// `G_bHudFireHeld`.
    pub fire_held: bool,
    /// `G_HudFireChanged`.
    pub fire_changed: bool,
    /// `ToggleMouseFlightLock` calls the events asked for, which the space
    /// state makes before its frame.
    pub lock_toggles: u32,
    /// `G_HudSteerRamp`.
    pub ramp: f32,
    /// `PrevSteer`: the steering vector before its clamp, last frame.
    pub prev_steer: Vector,
    /// `LastSent`: the last direction sent.
    pub last_sent: Vector,
    /// `G_HudTargetableObjects->GetAimPoint()`, as the client copies it
    /// after the HUD's render.
    pub aim_point: Vector,
    /// The `Win3DBroadcast(0x3006, 0, 0)` calls the fire step made, which
    /// the client sends to the interface after the space frame.
    pub fire_broadcasts: u32,
}

/// What the fire step fires (`CliShipFireWeapons`' hardpoint list).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum HudFire {
    /// Nothing.
    #[default]
    None,
    /// The first frame after the key changed: no list at all.
    NoList,
    /// The active guns whose munition has no seeker, in traversal order.
    Guns(Vec<game_sim::equip::SubObjId>),
}

/// The state as the dispatcher and the controller share it.
pub type SharedHudCamera = Rc<RefCell<HudCameraEvents>>;

/// `MouseIsArrowCursor`: the cursor in use is the one called "Arrow"
/// (case-insensitive), as the engine last applied the cursor requests.
fn mouse_is_arrow_cursor(ui: &Ui) -> bool {
    ui.current_cursor
        .as_deref()
        .is_some_and(|n| n.eq_ignore_ascii_case(b"Arrow"))
}

/// `HudCameraOnEvent(msg)`: nothing while the mouse pick is blocked. The
/// steering events set their half (+1 or -1 while the record says down,
/// else 0), 0xc7 latches the fire (unless the cursor is the arrow) and
/// marks the change, 0xc8 toggles the mouse flight's lock. Only 0x5c is
/// taken: it goes to the ship's equipment handler, which has no arm for it
/// (`CliShipHandleEquipUpdate`). Every other event is not taken.
pub fn on_event(ui: &mut Ui, cam: &mut HudCameraEvents, msg: u32, record: &HudRecord) -> bool {
    if crate::hud::contact_list::mouse_pick_blocked(ui) {
        return false;
    }
    let half = |sign: f32| if record.down { sign } else { 0.0 };
    match msg {
        0x5c => return true,
        0x2a => cam.steer[0] = half(1.0),
        0x2b => cam.steer[1] = half(-1.0),
        0x2c => cam.steer[2] = half(1.0),
        0x2d => cam.steer[3] = half(-1.0),
        0x2e => cam.steer[4] = half(1.0),
        0x2f => cam.steer[5] = half(-1.0),
        EVENT_FIRE => {
            if !mouse_is_arrow_cursor(ui) {
                cam.fire_held = record.down;
                cam.fire_changed = true;
            }
        }
        0xc8 => cam.lock_toggles += 1,
        _ => {}
    }
    false
}

/// The lock toggles the events asked for, made on the controller's flight
/// state; the UI sound slot to play for each.
pub fn take_lock_toggles(cam: &mut HudCameraEvents, flight: &mut PlayerFlight) -> Vec<u32> {
    let n = std::mem::take(&mut cam.lock_toggles);
    (0..n).map(|_| flight.toggle_lock()).collect()
}

/// What `HudCameraUpdate`'s input part reads besides the flight frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HudCameraInput {
    /// `KeyMapIsCommandHeld(0xc7)`.
    pub fire_command_held: bool,
    /// `GetKeyState(VK_SHIFT)`'s high bit.
    pub shift: bool,
    /// `G_bNnScreenUp`.
    pub nn_screen_up: bool,
}

/// `f32` of an `f64` (a store to a `float`, T11).
#[allow(clippy::cast_possible_truncation)]
fn r(v: f64) -> f32 {
    v as f32
}

/// `HudCameraUpdate`'s fire latch and key steering ([`update_fire`], whose
/// fire is dropped, then [`update_steering`]).
pub fn update(
    cam: &mut HudCameraEvents,
    ship: &mut PlayerShip<'_>,
    frame: &FlightFrame,
    input: HudCameraInput,
    dt: f32,
) {
    let _ = update_fire(cam, ship, input);
    update_steering(cam, ship, frame, input, dt);
}

/// `HudCameraUpdate`'s fire latch and fire step: the latch drops when the
/// fire command is no longer held, the ship is excluded from control 4 or
/// a NeuroNet window is up; every gun of the ship (a ship-class object)
/// gets the aim point (`SetTargetPoint`). With the latch up, the broadcast
/// 0x3006 is counted and the fire is the first frame's no-list fire after
/// a change (the change flag dropped), else the active guns whose munition
/// has no seeker (none when the list is empty or there is no ship).
pub fn update_fire(
    cam: &mut HudCameraEvents,
    ship: &mut PlayerShip<'_>,
    input: HudCameraInput,
) -> HudFire {
    let h = ship.ship.filter(|&h| {
        ship.world
            .get(h)
            .is_some_and(|o| o.is(game_sim::object::class::SHIP))
    });
    let excluded = h
        .and_then(|h| ship.world.get(h))
        .and_then(|o| o.as_equipped())
        .is_some_and(|e| e.control_exclusion & 4 != 0);
    if cam.fire_held && (!input.fire_command_held || excluded || input.nn_screen_up) {
        cam.fire_held = false;
    }
    let guns: Vec<(game_sim::equip::SubObjId, bool)> = h
        .and_then(|h| ship.world.get(h))
        .and_then(|o| o.equipped.as_deref())
        .map(|eq| {
            eq.equipment
                .traverse(game_sim::equip::types::GUN, false)
                .into_iter()
                .filter_map(|slot| eq.equipment.get(slot))
                .filter_map(|equip| {
                    let game_sim::equip::EquipKind::Gun(g) = &equip.kind else {
                        return None;
                    };
                    let unguided = g.launcher.projectile.is_none_or(|p| p.seeker == 0);
                    Some((equip.id, unguided && equip.active))
                })
                .collect()
        })
        .unwrap_or_default();
    if let Some(h) = h {
        for &(id, _) in &guns {
            ship.world.gun_set_target_point(h, id, cam.aim_point);
        }
    }
    if !cam.fire_held {
        return HudFire::None;
    }
    cam.fire_broadcasts += 1;
    if cam.fire_changed {
        cam.fire_changed = false;
        return HudFire::NoList;
    }
    let ids: Vec<_> = guns.iter().filter(|g| g.1).map(|g| g.0).collect();
    if h.is_none() || ids.is_empty() {
        HudFire::None
    } else {
        HudFire::Guns(ids)
    }
}

/// `HudCameraUpdate`'s key steering: the steering vector (each axis's two
/// halves summed) drops the ramp when it moved by more than 0.5 since the
/// last frame, is clamped to [-1, 1], ramps up over half a second (or,
/// with Shift and a target, is scaled by how far the nose is off the
/// target, `1.5 * (1 - dot^2)` in [0.1, 1]), and when it changed since the
/// last one sent goes to the behaviour manager as `(-y, -x, -z)`
/// (`SetPlayerBehaviorDirectionGated`).
pub fn update_steering(
    cam: &mut HudCameraEvents,
    ship: &mut PlayerShip<'_>,
    frame: &FlightFrame,
    input: HudCameraInput,
    dt: f32,
) {
    let s = cam.steer;
    let sum = |neg: f32, pos: f32| r(f64::from(neg) + f64::from(pos));
    let mut steer = Vector::new(sum(s[1], s[0]), sum(s[3], s[2]), sum(s[5], s[4]));
    // The change's length through the reciprocal square root estimate.
    {
        let d = |a: f32, b: f32| r(f64::from(a) - f64::from(b));
        let (dx, dy, dz) = (
            d(steer.x, cam.prev_steer.x),
            d(steer.y, cam.prev_steer.y),
            d(steer.z, cam.prev_steer.z),
        );
        let len_sq = f64::from(dz) * f64::from(dz)
            + f64::from(dy) * f64::from(dy)
            + f64::from(dx) * f64::from(dx);
        let bits = 0x5f37_59df_i32 - (r(len_sq).to_bits().cast_signed() >> 1);
        let seed = f64::from(f32::from_bits(bits.cast_unsigned()));
        let length = ((1.5 - seed * seed * len_sq * 0.5) * seed) * len_sq;
        if length > 0.5 {
            cam.ramp = 0.0;
        }
    }
    cam.prev_steer = steer;
    let clamp = |v: &mut f32| {
        if f64::from(*v) < -1.0 {
            *v = -1.0;
        } else if f64::from(*v) > 1.0 {
            *v = 1.0;
        }
    };
    clamp(&mut steer.x);
    clamp(&mut steer.y);
    clamp(&mut steer.z);
    let len_sq = f64::from(steer.y) * f64::from(steer.y)
        + f64::from(steer.x) * f64::from(steer.x)
        + f64::from(steer.z) * f64::from(steer.z);
    if len_sq < 0.01 {
        cam.ramp = 0.0;
    } else {
        let ramp = f64::from(STEER_RAMP_RATE) * f64::from(dt) + f64::from(cam.ramp);
        cam.ramp = r(ramp);
        if ramp > 1.0 {
            cam.ramp = 1.0;
        }
    }
    if input.shift {
        if let Some(scale) = shift_scale(ship) {
            steer.x = r(f64::from(steer.x) * scale);
            steer.y = r(f64::from(steer.y) * scale);
            steer.z = r(f64::from(steer.z) * scale);
        }
    } else {
        let ramp = f64::from(cam.ramp);
        steer.x = r(f64::from(steer.x) * ramp);
        steer.y = r(f64::from(steer.y) * ramp);
        steer.z = r(ramp * f64::from(steer.z));
    }
    let threshold = f64::from(SEND_THRESHOLD_SQ);
    let moved = |a: f32, b: f32| {
        let diff = f64::from(a) - f64::from(b);
        // Not "at most": a NaN counts as moved.
        (diff * diff).partial_cmp(&threshold) != Some(std::cmp::Ordering::Less)
            && (diff * diff).partial_cmp(&threshold) != Some(std::cmp::Ordering::Equal)
    };
    if moved(steer.x, cam.last_sent.x)
        || moved(steer.y, cam.last_sent.y)
        || moved(steer.z, cam.last_sent.z)
    {
        PlayerFlight::direction_gated(ship, frame, Vector::new(-steer.y, -steer.x, -steer.z));
        cam.last_sent = steer;
    }
}

/// The Shift path's scale: `None` without a target; else the target's
/// direction against the nose (minus the orientation's third column),
/// `(1 - dot^2) * 1.5` clamped to [0.1, 1].
fn shift_scale(ship: &mut PlayerShip<'_>) -> Option<f64> {
    let world = &*ship.world;
    let h = ship.ship?;
    let own = world.get(h)?;
    let target = world
        .inspect(h)
        .and_then(|i| i.ship)
        .and_then(|s| s.target)
        .and_then(|t| world.get(t))?;
    let (tp, op) = (target.engine.position, own.engine.position);
    let dx = f64::from(tp.x) - f64::from(op.x);
    let dy = f64::from(tp.y) - f64::from(op.y);
    let dz = f64::from(tp.z) - f64::from(op.z);
    let dz_f = r(dz);
    let len_sq = dz * f64::from(dz_f) + dy * dy + dx * dx;
    let inv = r(1.0 / len_sq.sqrt());
    let dir = (
        r(dx * f64::from(inv)),
        r(dy * f64::from(inv)),
        r(f64::from(dz_f) * f64::from(inv)),
    );
    let m = own.engine.orientation.m;
    let nose = (-m[0][2], -m[1][2], -m[2][2]);
    let dot = f64::from(nose.2) * f64::from(dir.2)
        + f64::from(nose.1) * f64::from(dir.1)
        + f64::from(nose.0) * f64::from(dir.0);
    let mut scale = (1.0 - dot.powf(f64::from(SHIFT_STEER_EXPONENT))) * 1.5;
    if scale < 0.1 {
        scale = f64::from(0.1_f32);
    }
    if scale > 1.0 {
        scale = 1.0;
    }
    Some(scale)
}

#[cfg(test)]
mod tests;
