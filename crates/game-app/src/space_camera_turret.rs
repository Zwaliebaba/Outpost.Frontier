//! The turret camera (`space_camera_turret.cpp`, `FTurretCamera`; work
//! package P5.7, D2045): the view the turret view (command 0xbf) installs.
//! It sits on its tether behind the watched ship, turned from the ship's
//! orientation by a yaw and a pitch that ease toward their targets. The
//! keys (commands 0x32 to 0x35, its own event face while it is the active
//! camera) set the turn rates; with the left button held or mouse flight
//! locked, after a quarter second, the cursor's offset from the surface's
//! centre steers instead. Command 0x36 centres it.
//!
//! The angles and rates live in [`TurretState`], which the camera's event
//! face (`Handler::TurretCamera` in [`crate::hud_events`]) and the space
//! state share, as the reference's face and camera are one object.

use std::cell::RefCell;
use std::rc::Rc;

use game_sim::object::ObjectKind;
use neuron_core::math::{Matrix, Vector, transform_matrix};

use crate::cockpit_load::TurretSettings;
use crate::space_camera::GameCamera;
use crate::space_camera_third::ChaseCx;

/// `.rdata 0x005da774`: 2 pi, the yaw target's wrap.
const YAW_WRAP: f32 = 6.283_185_5;
/// `.rdata 0x005dbe10` (`0x3f860a92`): pi / 3, the pitch target's limit.
const PITCH_LIMIT: f32 = f32::from_bits(0x3f86_0a92);
/// `.rdata 0x005c94f8`: the mouse's aim waits a quarter second.
const MOUSE_AIM_DELAY: f64 = 0.25;

/// The ids `TurretCameraActivate` registers on its face.
pub const TURRET_EVENTS: [u32; 5] = [0x32, 0x33, 0x34, 0x35, 0x36];

fn e(v: f32) -> f64 {
    f64::from(v)
}

#[allow(clippy::cast_possible_truncation)]
fn r(v: f64) -> f32 {
    v as f32
}

/// `FTurretCamera` +0x10c to +0x134: the angles, their targets, the key
/// rates and the mouse's clock.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TurretState {
    /// +0x10c the current yaw.
    pub yaw: f32,
    /// +0x110 its target.
    pub yaw_target: f32,
    /// +0x114 the current pitch.
    pub pitch: f32,
    /// +0x118 its target.
    pub pitch_target: f32,
    /// +0x11c the keys' yaw rate.
    pub yaw_rate: f32,
    /// +0x120 the keys' pitch rate.
    pub pitch_rate: f32,
    /// +0x124 a key's rate (0.75; nothing in the INI moves it).
    pub key_rate: f32,
    /// +0x134 how long the mouse has aimed (`MouseAimTime`).
    pub mouse_aim_time: f32,
}

impl Default for TurretState {
    /// `TurretCameraConstruct`: everything 0 but the key rate 0.75.
    fn default() -> Self {
        Self {
            yaw: 0.0,
            yaw_target: 0.0,
            pitch: 0.0,
            pitch_target: 0.0,
            yaw_rate: 0.0,
            pitch_rate: 0.0,
            key_rate: 0.75,
            mouse_aim_time: 0.0,
        }
    }
}

impl TurretState {
    /// The four angles zeroed (`TurretCameraAttach`, command 0x36).
    fn centre(&mut self) {
        self.yaw = 0.0;
        self.pitch = 0.0;
        self.yaw_target = 0.0;
        self.pitch_target = 0.0;
    }

    /// `TurretCameraOnEvent`'s own ids (after the blocked mouse pick and
    /// the HUD camera's face, which the caller asks first): 0x32 and 0x33
    /// the yaw rate, 0x34 and 0x35 the pitch rate, each the key rate
    /// (negative for 0x32 and 0x34) while the key is down and 0 when it is
    /// up; 0x36 centres. False for any other id.
    pub fn on_event(&mut self, msg: u32, key_down: bool) -> bool {
        let rate = |negative: bool| match (key_down, negative) {
            (false, _) => 0.0,
            (true, true) => -self.key_rate,
            (true, false) => self.key_rate,
        };
        match msg {
            0x32 => self.yaw_rate = rate(true),
            0x33 => self.yaw_rate = rate(false),
            0x34 => self.pitch_rate = rate(true),
            0x35 => self.pitch_rate = rate(false),
            0x36 => self.centre(),
            _ => return false,
        }
        true
    }
}

/// The state the face and the camera share.
pub type SharedTurret = Rc<RefCell<TurretState>>;

/// What the view reads of the client each update.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TurretInput {
    /// `GetClientMouseButtons() & 1`: the left button held.
    pub left_button: bool,
    /// `IsMouseFlightLocked`.
    pub mouse_flight_locked: bool,
    /// `GetClientFrameTimeCapped`.
    pub frame_time: f64,
    /// `G_RenderSurfaceWidth`, `Height`.
    pub surface: (i32, i32),
    /// `GetClientSoftwareCursor`.
    pub cursor: (i32, i32),
}

/// `TurretCameraComputeView(out, dt)`: with a watched ship, the targets
/// moved by the keys' rates (or, the left button held or mouse flight
/// locked, after the mouse's quarter second, the cursor's offset from the
/// surface's centre), the yaw target wrapped into [0, 2 pi] with the yaw
/// moved along and the pitch target clamped to pi / 3; the angles eased
/// toward the targets by `dt` times the acceleration (snapped above 1);
/// the ship's orientation turned by the yaw, then the pitch, shaken, and
/// placed on the tether. `None` (the reference's identity view) without a
/// ship.
fn compute_view(
    state: &mut TurretState,
    settings: &TurretSettings,
    cam: &GameCamera,
    cx: &mut ChaseCx<'_>,
    dt: f32,
    input: TurretInput,
) -> Option<(Matrix, Vector)> {
    let view = cam
        .watched
        .filter(|h| cx.world.get(*h).is_some_and(|o| o.kind == ObjectKind::Ship))
        .and_then(|h| cx.world.inspect(h))?;
    let mut yaw = 0.0f32;
    let mut pitch = 0.0f64;
    let mut steer = true;
    if !input.left_button && !input.mouse_flight_locked {
        state.mouse_aim_time = 0.0;
        if state.yaw_rate != 0.0 {
            yaw = r(e(settings.yaw_rotate_speed) * e(state.yaw_rate) * e(dt));
        }
        if state.pitch_rate != 0.0 {
            pitch = e(settings.pitch_rotate_speed) * e(state.pitch_rate) * e(dt);
        }
    } else {
        let clock = input.frame_time + e(state.mouse_aim_time);
        state.mouse_aim_time = r(clock);
        if clock >= MOUSE_AIM_DELAY {
            let half_w = f64::from(input.surface.0) * 0.5;
            let half_h = f64::from(input.surface.1) * 0.5;
            yaw = r((f64::from(input.cursor.0) - half_w) / half_w
                * e(settings.yaw_rotate_speed)
                * e(dt));
            pitch = (f64::from(input.cursor.1) - half_h) / half_h
                * e(settings.pitch_rotate_speed)
                * e(dt);
        } else {
            steer = false;
        }
    }
    if steer && (yaw != 0.0 || pitch != 0.0) {
        let yaw_target = e(yaw) + e(state.yaw_target);
        state.yaw_target = r(yaw_target);
        if yaw_target > e(YAW_WRAP) {
            state.yaw_target = r(yaw_target - e(YAW_WRAP));
            state.yaw = r(e(state.yaw) - e(YAW_WRAP));
        } else if yaw_target < 0.0 {
            state.yaw_target = r(yaw_target + e(YAW_WRAP));
            state.yaw = r(e(state.yaw) + e(YAW_WRAP));
        }
        let pitch_target = pitch + e(state.pitch_target);
        state.pitch_target = r(pitch_target);
        if pitch_target > e(PITCH_LIMIT) {
            state.pitch_target = PITCH_LIMIT;
        } else if pitch_target < e(-PITCH_LIMIT) {
            state.pitch_target = -PITCH_LIMIT;
        }
    }
    let ease = e(dt) * e(settings.accel_speed);
    if ease > 1.0 {
        state.yaw = state.yaw_target;
        state.pitch = state.pitch_target;
    } else {
        state.yaw = r((e(state.yaw_target) - e(state.yaw)) * ease + e(state.yaw));
        state.pitch = r((e(state.pitch_target) - e(state.pitch)) * ease + e(state.pitch));
    }
    let mut m = view.orientation;
    // The yaw: columns 0 and 2, the cosine stored as a float.
    let angle = -e(state.yaw);
    let (cos, sin) = (e(r(angle.cos())), angle.sin());
    for row in &mut m.m {
        let (a, c) = (e(row[0]), e(row[2]));
        row[0] = r(cos * a - sin * c);
        row[2] = r(a * sin + cos * c);
    }
    // The pitch: columns 1 and 2.
    let angle = -e(state.pitch);
    let (cos, sin) = (e(r(angle.cos())), angle.sin());
    for row in &mut m.m {
        let (b, c) = (e(row[1]), e(row[2]));
        row[1] = r(cos * b + sin * c);
        row[2] = r(cos * c - b * sin);
    }
    cx.shake.apply(&mut m, true, cx.hits, cx.rand);
    let offset = transform_matrix(&m, settings.tether);
    let position = Vector::new(
        r(e(offset.x) + e(view.position.x)),
        r(e(offset.y) + e(view.position.y)),
        r(e(offset.z) + e(view.position.z)),
    );
    Some((m, position))
}

/// `TurretCameraAttach` (slot 0x58): the angles zeroed, the HUD camera's
/// attach, then the view at no time step into the camera.
pub fn attach(
    state: &mut TurretState,
    settings: &TurretSettings,
    cam: &mut GameCamera,
    cx: &mut ChaseCx<'_>,
    object: Option<game_sim::object::ObjHandle>,
    input: TurretInput,
) {
    state.centre();
    cam.attach(object);
    let (orientation, position) = compute_view(state, settings, cam, cx, 0.0, input)
        .unwrap_or((Matrix::IDENTITY, Vector::ZERO));
    cam.camera.set_world(orientation, position);
}

/// `TurretCameraUpdate` (slot 0x6c): the view into the camera, then the
/// HUD camera's update.
pub fn update(
    state: &mut TurretState,
    settings: &TurretSettings,
    cam: &mut GameCamera,
    cx: &mut ChaseCx<'_>,
    dt: f32,
    input: TurretInput,
) {
    let (orientation, position) = compute_view(state, settings, cam, cx, dt, input)
        .unwrap_or((Matrix::IDENTITY, Vector::ZERO));
    cam.camera.set_world(orientation, position);
    cam.update(dt);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_keys_set_the_rates_and_0x36_centres() {
        let mut s = TurretState::default();
        assert!(s.on_event(0x32, true));
        assert_eq!(s.yaw_rate, -0.75);
        assert!(s.on_event(0x33, true));
        assert_eq!(s.yaw_rate, 0.75);
        assert!(s.on_event(0x33, false));
        assert_eq!(s.yaw_rate, 0.0);
        assert!(s.on_event(0x34, true));
        assert_eq!(s.pitch_rate, -0.75);
        assert!(s.on_event(0x35, true));
        assert_eq!(s.pitch_rate, 0.75);
        s.yaw = 1.0;
        s.pitch_target = 0.5;
        assert!(s.on_event(0x36, true));
        assert_eq!((s.yaw, s.pitch_target), (0.0, 0.0));
        assert_eq!(s.pitch_rate, 0.75, "the rates stay");
        assert!(!s.on_event(0x37, true));
    }

    /// A ship at the origin, unturned: the keys' yaw eases the view toward
    /// its target by dt times the acceleration, and the view sits on the
    /// tether through the turned orientation; without a ship the view is
    /// the identity at the origin.
    #[test]
    fn the_keys_turn_the_view_on_its_tether() {
        use game_sim::data::archetype::eq_obj::Ship;
        use game_sim::data::config::GameData;
        use game_sim::object::World;
        use game_sim::object::world::{ShipSpawn, WorldConfig};
        let mut data = GameData::default();
        let ship = Ship::new(&mut data.strings);
        data.archetypes.ships.insert(0x1234, ship);
        let config = WorldConfig {
            single_player: true,
            ..WorldConfig::default()
        };
        let mut world = World::new(std::sync::Arc::new(data), config);
        world.load_system(7);
        let spawn = ShipSpawn::new(0x1234, 0, Vector::ZERO, Matrix::IDENTITY);
        let h = world.spawn_ship(7, &spawn).expect("the ship");
        let ships = crate::space_camera_third::ShipCameraTable::default();
        let mut shake = crate::space_camera_third::CameraShake::default();
        let mut rand = neuron_core::rng::CrtRand::with_seed(1);
        let mut cx = ChaseCx {
            world: &mut world,
            ships: &ships,
            shake: &mut shake,
            rand: &mut rand,
            hits: crate::space_camera_third::ShakeHits::default(),
        };
        let surface = neuron_client::ui::widescreen::Surface::new(640, 480);
        let mut cam = GameCamera::new(surface);
        let settings = TurretSettings::default();
        let mut state = TurretState::default();
        let input = TurretInput::default();
        attach(&mut state, &settings, &mut cam, &mut cx, Some(h), input);
        assert_eq!(cam.camera.world_pos, settings.tether, "on the tether");
        assert!(state.on_event(0x33, true));
        update(&mut state, &settings, &mut cam, &mut cx, 0.1, input);
        // The target moves by 2 * 0.75 * 0.1; the yaw by half of it.
        assert_eq!(state.yaw_target, r(2.0 * 0.75 * e(0.1f32)));
        assert_eq!(state.yaw, r(e(state.yaw_target) * e(0.1f32) * 5.0));
        let m = cam.camera.world;
        assert!(m.m[0][0] < 1.0 && m.m[0][2] < 0.0, "turned by -yaw: {m:?}");
        attach(&mut state, &settings, &mut cam, &mut cx, None, input);
        assert_eq!(cam.camera.world, Matrix::IDENTITY);
        assert_eq!(cam.camera.world_pos, Vector::ZERO);
    }
}
