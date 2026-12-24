//! A room runtime's camera move (`room_control.cpp:850-1140`): the room
//! camera eased over two seconds onto one of the room's cameras
//! (`RoomControlTrackCamera`, `RoomControlUpdateCameraMove`), set on one at
//! once (`RoomControlSnapCamera`), stepped along the numbered
//! `Camera_Track_%d` cameras (`RoomControlTrackScriptCamera`) and finished
//! early by the skip (`FRoomRuntime::OnEvent(0xf)`, the skip latch with
//! `+0x1340`).
//!
//! The C++ also writes `G_bNnKeepPanelOpen`, which keeps the NeuroNet panel
//! open: set when a move starts, cleared when one ends, snaps, is skipped
//! or is cleared. The move keeps its last write ([`CameraMove::panel_hold`])
//! for the location host to hand to the panel.

use neuron_client::engine::camera::ViewCamera;
use neuron_core::math::{
    Matrix, Quaternion, matrix_to_quaternion, quat_slerp, quaternion_to_matrix,
};

use super::room_data::RoomCamera;

/// The C++ `float` pi the ease reads (`3.14159274101257324f`).
const PI_F32: f32 = std::f32::consts::PI;
/// `kCameraPosEps`, `kCameraFovEps`, `kCameraQuatEps`: doubles holding
/// these floats.
const POS_EPS: f32 = 1e-7;
const FOV_EPS: f32 = 1e-4;
const QUAT_EPS: f32 = 1e-5;

/// The callback a finished move calls (`+0x1398`, with `+0x139c` and
/// `+0x13a0`); also the one a script sequence keeps for its stop
/// (`FGfScriptSequence::Callback`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CameraDone {
    /// `NavBar::ScriptDone` on the bar.
    NavBarScriptDone,
    /// `OnBehaviorScriptStopped` (`gf_character_object.cpp`), the stop of
    /// a clicked character's behaviour script: `OpenRoleDealer` with the
    /// character's role, which `Load` fixed, so the role stands in for the
    /// character the reference keeps (`CallbackA`).
    CharacterBehaviorStopped { role: i32 },
    /// `FObjectShip::OnScriptStopped` after `PlayLaunchScript` (script
    /// state 1): `RequestGameflowMissionBriefing`.
    LaunchScriptStopped,
    /// `FObjectShip::OnScriptStopped` after `PlayLandingScript` (script
    /// state 2): the state back to 0, which only walk mode reads (not
    /// built, P6.3).
    LandingScriptStopped,
}

/// The move's state on the runtime (`+0x1338` to `+0x13a4`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CameraMove {
    /// `+0x1338`.
    pub moving: bool,
    /// `+0x133c`.
    pub duration: f32,
    /// `+0x1340`: the skip latch may end the move.
    pub skippable: bool,
    /// `FRoomRuntime::OnEvent(0xf)` took the event with this move running:
    /// the next update finishes it ([`CameraMove::skip`]) and calls its
    /// callback, which the reference calls inside the event.
    pub skip_asked: bool,
    /// `+0x1344`.
    pub elapsed: f32,
    pub from_quat: Quaternion,
    pub to_quat: Quaternion,
    pub from_pos: [f32; 3],
    pub to_pos: [f32; 3],
    pub from_half_fov_x: f32,
    pub to_half_fov_x: f32,
    pub from_z_near: f32,
    pub to_z_near: f32,
    /// `+0x1394`.
    pub from_z_far: f32,
    pub to_z_far: f32,
    /// `+0x1398` to `+0x13a0`.
    pub done: Option<CameraDone>,
    /// `+0x13a4`: the current `Camera_Track_%d`, 0 for none yet.
    pub track: i32,
    /// The move's last write of `G_bNnKeepPanelOpen` not yet handed to the
    /// NeuroNet panel ([`CameraMove::take_panel_hold`]).
    pub panel_hold: Option<bool>,
}

impl Default for CameraMove {
    fn default() -> Self {
        let identity = Quaternion::new(1.0, 0.0, 0.0, 0.0);
        Self {
            moving: false,
            duration: 0.0,
            skippable: false,
            skip_asked: false,
            elapsed: 0.0,
            from_quat: identity,
            to_quat: identity,
            from_pos: [0.0; 3],
            to_pos: [0.0; 3],
            from_half_fov_x: 0.0,
            to_half_fov_x: 0.0,
            from_z_near: 0.0,
            to_z_near: 0.0,
            from_z_far: 0.0,
            to_z_far: 0.0,
            done: None,
            track: 0,
            panel_hold: None,
        }
    }
}

/// A row-major 3x3 as the math engine's matrix.
fn matrix(orient: &[f32; 9]) -> Matrix {
    Matrix {
        m: [
            [orient[0], orient[1], orient[2]],
            [orient[3], orient[4], orient[5]],
            [orient[6], orient[7], orient[8]],
        ],
    }
}

/// `FindRoomDataCamera`: the room's camera named `name` (`stricmp`).
#[must_use]
pub fn find_camera<'a>(cameras: &'a [RoomCamera], name: &[u8]) -> Option<&'a RoomCamera> {
    cameras.iter().find(|c| {
        c.name
            .as_deref()
            .is_some_and(|n| n.eq_ignore_ascii_case(name))
    })
}

/// `|a - b| < eps` in doubles; a NaN fails.
fn near(a: f32, b: f32, eps: f32) -> bool {
    (f64::from(a) - f64::from(b)).abs() < f64::from(eps)
}

/// `(to - from) * t + from`, rounded once.
fn lerp(from: f32, to: f32, t: f32) -> f32 {
    ((f64::from(to) - f64::from(from)) * f64::from(t) + f64::from(from)) as f32
}

/// `ApplyRoomCameraFrame`: the frame, then the half fov, near and far.
fn apply_frame(
    camera: &mut ViewCamera,
    orient: &Matrix,
    pos: [f32; 3],
    fov: f32,
    near: f32,
    far: f32,
) {
    let mut transform = [0.0; 12];
    for (row, r) in orient.m.iter().enumerate() {
        transform[row * 3..row * 3 + 3].copy_from_slice(r);
    }
    transform[9..].copy_from_slice(&pos);
    camera.set_transform(&transform);
    camera.set_half_fov_x(fov);
    camera.set_z_near(near);
    camera.set_z_far(far);
}

impl CameraMove {
    /// `SetCameraMoveEnds`: the destination from the room's camera, the
    /// start from the runtime's; returns the start's far plane.
    fn set_ends(&mut self, camera: &ViewCamera, info: &RoomCamera) -> f32 {
        self.to_quat = matrix_to_quaternion(&matrix(&info.frame.orient));
        self.to_pos = info.frame.pos;
        self.to_half_fov_x = info.fov;
        self.to_z_near = info.near;
        self.to_z_far = info.far;
        self.from_quat = matrix_to_quaternion(&matrix(&camera.orientation));
        self.from_pos = camera.position;
        self.from_half_fov_x = camera.half_fov_x_deg;
        self.from_z_near = camera.z_near;
        camera.z_far
    }

    /// The destination installed (the move's end, the snap, the skip).
    fn install_destination(&self, camera: &mut ViewCamera) {
        let orient = quaternion_to_matrix(&self.to_quat);
        apply_frame(
            camera,
            &orient,
            self.to_pos,
            self.to_half_fov_x,
            self.to_z_near,
            self.to_z_far,
        );
    }

    /// `RoomControlClearField1338`.
    pub fn stop(&mut self) {
        self.moving = false;
        self.panel_hold = Some(false);
    }

    /// The move's last `G_bNnKeepPanelOpen` write since the last take.
    pub fn take_panel_hold(&mut self) -> Option<bool> {
        self.panel_hold.take()
    }

    /// `RoomControlTrackCamera`: a two-second move onto the room's camera
    /// `name`, `done` called at its end. False while a move runs, for no
    /// such camera, and when the camera already stands on it.
    pub fn track(
        &mut self,
        camera: &ViewCamera,
        cameras: &[RoomCamera],
        name: &[u8],
        done: Option<CameraDone>,
    ) -> bool {
        if self.moving {
            return false;
        }
        let Some(info) = find_camera(cameras, name) else {
            return false;
        };
        self.moving = true;
        self.panel_hold = Some(true);
        self.elapsed = 0.0;
        self.duration = 2.0;
        let from_far = self.set_ends(camera, info);
        self.from_z_far = from_far;
        self.done = done;
        if near(self.to_pos[0], self.from_pos[0], POS_EPS)
            && near(self.to_pos[1], self.from_pos[1], POS_EPS)
            && near(self.to_pos[2], self.from_pos[2], POS_EPS)
            && near(self.to_half_fov_x, self.from_half_fov_x, FOV_EPS)
            && near(self.to_z_near, self.from_z_near, POS_EPS)
            && near(self.to_z_far, from_far, POS_EPS)
            && near(self.from_quat.x, self.to_quat.x, QUAT_EPS)
            && near(self.from_quat.y, self.to_quat.y, QUAT_EPS)
            && near(self.from_quat.z, self.to_quat.z, QUAT_EPS)
            && near(self.from_quat.w, self.to_quat.w, QUAT_EPS)
        {
            self.moving = false;
            self.panel_hold = Some(false);
        }
        self.moving
    }

    /// `IsRoomCameraAt`: the room's camera `name` exists and the runtime's
    /// camera stands on it, by the move's tolerances.
    #[must_use]
    pub fn is_at(camera: &ViewCamera, cameras: &[RoomCamera], name: &[u8]) -> bool {
        let Some(info) = find_camera(cameras, name) else {
            return false;
        };
        let to = matrix_to_quaternion(&matrix(&info.frame.orient));
        let from = matrix_to_quaternion(&matrix(&camera.orientation));
        near(info.frame.pos[0], camera.position[0], POS_EPS)
            && near(info.frame.pos[1], camera.position[1], POS_EPS)
            && near(info.frame.pos[2], camera.position[2], POS_EPS)
            && near(info.fov, camera.half_fov_x_deg, FOV_EPS)
            && near(info.near, camera.z_near, POS_EPS)
            && near(info.far, camera.z_far, POS_EPS)
            && near(to.w, from.w, QUAT_EPS)
            && near(to.x, from.x, QUAT_EPS)
            && near(to.y, from.y, QUAT_EPS)
            && near(to.z, from.z, QUAT_EPS)
    }

    /// `RoomControlSnapCamera`: any move stopped, the camera set on the
    /// room's camera `name` at once; false for no such camera.
    pub fn snap(&mut self, camera: &mut ViewCamera, cameras: &[RoomCamera], name: &[u8]) -> bool {
        self.moving = false;
        self.panel_hold = Some(false);
        let Some(info) = find_camera(cameras, name) else {
            return false;
        };
        self.from_z_far = self.set_ends(camera, info);
        self.install_destination(camera);
        true
    }

    /// `RoomControlUpdateCameraMove`: the move advanced by `dt`; its end
    /// (past the duration, or at once by the skip latch when skippable)
    /// installs the destination and returns the callback to call.
    pub fn update(
        &mut self,
        camera: &mut ViewCamera,
        dt: f32,
        skip_latch: bool,
    ) -> Option<CameraDone> {
        if std::mem::take(&mut self.skip_asked) {
            return self.skip(camera).flatten();
        }
        if !self.moving {
            return None;
        }
        let elapsed = f64::from(dt) + f64::from(self.elapsed);
        self.elapsed = elapsed as f32;
        let done = elapsed > f64::from(self.duration);
        if (skip_latch && self.skippable) || done {
            self.moving = false;
            self.panel_hold = Some(false);
            self.install_destination(camera);
            return self.done;
        }
        let phase = f64::from(self.elapsed) / f64::from(self.duration) * f64::from(PI_F32);
        let t = (1.0 - (phase.cos() + 1.0) * 0.5) as f32;
        let t64 = f64::from(t);
        let dx = f64::from(self.to_pos[0]) - f64::from(self.from_pos[0]);
        let dy = f64::from(self.to_pos[1]) - f64::from(self.from_pos[1]);
        let dz = (f64::from(self.to_pos[2]) - f64::from(self.from_pos[2])) as f32;
        let scaled_x = (dx * t64) as f32;
        let pos = [
            (f64::from(scaled_x) + f64::from(self.from_pos[0])) as f32,
            (dy * t64 + f64::from(self.from_pos[1])) as f32,
            (f64::from(dz) * t64 + f64::from(self.from_pos[2])) as f32,
        ];
        let quat = quat_slerp(&self.from_quat, &self.to_quat, t);
        let orient = quaternion_to_matrix(&quat);
        let mut transform = [0.0; 12];
        for (row, r) in orient.m.iter().enumerate() {
            transform[row * 3..row * 3 + 3].copy_from_slice(r);
        }
        transform[9..].copy_from_slice(&pos);
        camera.set_transform(&transform);
        camera.set_half_fov_x(lerp(self.from_half_fov_x, self.to_half_fov_x, t));
        camera.set_z_near(lerp(self.from_z_near, self.to_z_near, t));
        camera.set_z_far(lerp(self.from_z_far, self.to_z_far, t));
        None
    }

    /// `FRoomRuntime::OnEvent(0xf)` with a move running: finished at once.
    /// `Some(callback)` when it took the event.
    pub fn skip(&mut self, camera: &mut ViewCamera) -> Option<Option<CameraDone>> {
        if !self.moving {
            return None;
        }
        self.moving = false;
        self.panel_hold = Some(false);
        self.install_destination(camera);
        Some(self.done)
    }

    /// `RoomControlTrackScriptCamera`: a step along the room's numbered
    /// `Camera_Track_%d` cameras, forward or back; with `repeat`, a step
    /// that lands where the camera already stands is taken again from
    /// there.
    pub fn track_script(
        &mut self,
        camera: &ViewCamera,
        cameras: &[RoomCamera],
        forward: bool,
        done: Option<CameraDone>,
        repeat: bool,
    ) -> bool {
        let name = |n: i32| format!("Camera_Track_{n}").into_bytes();
        let first = name(1);
        if self.track == 0 {
            self.track = 1;
            if repeat && Self::is_at(camera, cameras, &first) {
                return self.track_script(camera, cameras, forward, done, false);
            }
            return self.track(camera, cameras, &first, done);
        }
        if forward {
            self.track = self.track.wrapping_add(1);
            let next = name(self.track);
            if repeat && Self::is_at(camera, cameras, &next) {
                return self.track_script(camera, cameras, forward, done, false);
            }
            if self.track(camera, cameras, &next, done) {
                return true;
            }
            self.track = 1;
            if repeat && Self::is_at(camera, cameras, &first) {
                return self.track_script(camera, cameras, forward, done, false);
            }
            return self.track(camera, cameras, &first, done);
        }
        self.track = self.track.wrapping_sub(1);
        if self.track == 0 {
            loop {
                self.track = self.track.wrapping_add(1);
                if find_camera(cameras, &name(self.track)).is_none() {
                    break;
                }
            }
            self.track = self.track.wrapping_sub(1);
        }
        let chosen = name(self.track);
        if repeat && Self::is_at(camera, cameras, &chosen) {
            return self.track_script(camera, cameras, false, done, false);
        }
        self.track(camera, cameras, &chosen, done)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::room_data::Frame;

    fn camera() -> ViewCamera {
        ViewCamera::new((1024, 768), 30.0, 1.0, 1000.0)
    }

    /// A room camera at `x` with the test camera's lens.
    fn room_camera(name: &[u8], x: f32) -> RoomCamera {
        let c = camera();
        RoomCamera {
            name: Some(name.to_vec()),
            frame: Frame {
                pos: [x, 0.0, 0.0],
                orient: c.orientation,
            },
            fov: c.half_fov_x_deg,
            near: c.z_near,
            far: c.z_far,
        }
    }

    #[test]
    fn a_move_eases_onto_the_camera_in_two_seconds() {
        let cameras = [room_camera(b"Camera_Wide", 10.0)];
        let mut c = camera();
        let mut m = CameraMove::default();
        assert!(!m.track(&c, &cameras, b"missing", None));
        assert!(m.track(
            &c,
            &cameras,
            b"camera_wide",
            Some(CameraDone::NavBarScriptDone)
        ));
        assert!(
            !m.track(&c, &cameras, b"Camera_Wide", None),
            "one move at a time"
        );
        assert_eq!(m.update(&mut c, 1.0, false), None);
        // Half way through the ease, half way there.
        assert_eq!(c.position[0], 5.0);
        assert_eq!(
            m.update(&mut c, 1.5, false),
            Some(CameraDone::NavBarScriptDone)
        );
        assert_eq!(c.position[0], 10.0);
        assert!(!m.moving);
        // Already there: no move.
        assert!(!m.track(&c, &cameras, b"Camera_Wide", None));
    }

    #[test]
    fn a_move_holds_the_neuronet_panel_open_while_it_runs() {
        let cameras = [room_camera(b"Camera_Wide", 10.0)];
        let mut c = camera();
        let mut m = CameraMove::default();
        assert_eq!(m.take_panel_hold(), None, "no write yet");
        assert!(!m.track(&c, &cameras, b"missing", None));
        assert_eq!(m.take_panel_hold(), None, "no camera, no write");
        assert!(m.track(&c, &cameras, b"Camera_Wide", None));
        assert_eq!(m.take_panel_hold(), Some(true));
        assert_eq!(m.update(&mut c, 1.0, false), None);
        assert_eq!(m.take_panel_hold(), None, "a running move writes nothing");
        assert!(m.update(&mut c, 1.5, false).is_none());
        assert_eq!(m.take_panel_hold(), Some(false), "the end clears it");
        // Already there: the start and the arrival, the last write kept.
        assert!(!m.track(&c, &cameras, b"Camera_Wide", None));
        assert_eq!(m.take_panel_hold(), Some(false));
        // The clear, the snap (before its lookup) and the skip clear it.
        m.stop();
        assert_eq!(m.take_panel_hold(), Some(false));
        assert!(!m.snap(&mut c, &cameras, b"missing"));
        assert_eq!(m.take_panel_hold(), Some(false));
        let mut back = CameraMove::default();
        let cameras = [room_camera(b"Camera_Home", 0.0)];
        assert!(back.track(&c, &cameras, b"Camera_Home", None));
        let _ = back.take_panel_hold();
        assert!(back.skip(&mut c).is_some());
        assert_eq!(back.take_panel_hold(), Some(false));
    }

    #[test]
    fn the_skip_latch_ends_a_skippable_move() {
        let cameras = [room_camera(b"Camera_Wide", 10.0)];
        let mut c = camera();
        let mut m = CameraMove::default();
        assert!(m.track(&c, &cameras, b"Camera_Wide", None));
        assert_eq!(m.update(&mut c, 0.1, true), None, "not skippable");
        assert!(m.moving);
        m.skippable = true;
        assert_eq!(m.update(&mut c, 0.1, true), None);
        assert!(!m.moving);
        assert_eq!(c.position[0], 10.0);
    }

    #[test]
    fn the_track_steps_wrap_around_the_numbered_cameras() {
        let cameras = [
            room_camera(b"Camera_Track_1", 1.0),
            room_camera(b"Camera_Track_2", 2.0),
        ];
        let mut c = camera();
        let mut m = CameraMove::default();
        assert!(m.track_script(&c, &cameras, true, None, false));
        assert_eq!(m.track, 1);
        assert!(m.skip(&mut c).is_some());
        assert!(m.track_script(&c, &cameras, true, None, false));
        assert_eq!(m.track, 2);
        m.skip(&mut c);
        // Past the last, back to the first.
        assert!(m.track_script(&c, &cameras, true, None, false));
        assert_eq!(m.track, 1);
        m.skip(&mut c);
        // Below the first, the highest.
        assert!(m.track_script(&c, &cameras, false, None, false));
        assert_eq!(m.track, 2);
    }
}
