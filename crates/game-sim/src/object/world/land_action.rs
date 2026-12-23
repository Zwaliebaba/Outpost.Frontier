//! The client's landing action, `Action_Land`
//! (`Client/client_land_action.cpp`), which `FClientShipGameobj::
//! RequestLand` gives a ship landing at a dock. Like `Action_JumpOut` it
//! lives on the world's ship (decision O64's shared world): a physics
//! controller moves the ship, and the client's update runs its clock and
//! acts at its end.
//!
//! - **Made** ([`World::land`]): the controller on the ship, its
//!   collisions off, the control exclusion 7, the dock's base and its
//!   launch point 0's orientation turned to face into the dock, the ship's
//!   speed, whether the dock's archetype has a docking camera, and the
//!   throttle 0.
//! - **The run** (the controller): with a docking camera and while the
//!   clock is below 3 s, each step moves the ship along the facing's
//!   negated third column at `elapsed * 50 + speed` (at most 100) m/s.
//! - **The update** ([`World::land_update`]): the clock runs by the
//!   client's step; the landing is due once it reaches 3 s, or at once
//!   without a docking camera.

use neuron_core::math::{Matrix, Vector};
use neuron_core::physics::ControllerContext;

use crate::ai::fp::{e, r};
use crate::object::ship::Land;
use crate::object::{Command, KindData, ObjHandle, Object};

use super::{ControllerRef, World};

/// `kLandSeconds`: the run's length.
pub const LAND_SECONDS: f32 = 3.0;

/// `kLandAcceleration`: the speed gained per second of the run.
const LAND_ACCELERATION: f32 = 50.0;

/// `kLandMaxSpeed`: the run's speed cap.
const LAND_MAX_SPEED: f32 = 100.0;

impl World {
    /// `Action_Land(ship, dock)`: on a ship with an equipped dock, the
    /// controller registered, the collisions off, the control exclusion 7
    /// (cleared first when it already is 7, which leaves it 7), the dock's
    /// `docking_point_base`, its launch point 0's orientation with columns
    /// 0 and 2 negated, the ship's speed, the dock archetype's
    /// `docking_camera` and the throttle 0. Nothing for an object that is
    /// not a ship or a dock without equipment (the C++ reads both without a
    /// test).
    pub fn land(&mut self, h: ObjHandle, dock: ObjHandle) {
        if self.ship_data(h).is_none() {
            return;
        }
        let Some(base_id) = self
            .get(dock)
            .and_then(|o| o.as_equipped())
            .map(|e| e.docking_point_base)
        else {
            return;
        };
        self.register_controller(h, ControllerRef::Land);
        self.set_collisions(h, false);
        self.set_control_exclusion(h, 7);
        let (_, _, mut orientation) = self.launch_pos(dock, 0);
        for row in &mut orientation.m {
            row[0] = -row[0];
            row[2] = -row[2];
        }
        let v = self.velocity(h);
        let speed = r((e(v.x) * e(v.x) + e(v.y) * e(v.y) + e(v.z) * e(v.z)).sqrt());
        let no_docking_camera = !self.dock_docking_camera(dock);
        let _ = self.command(h, Command::SetThrottle(0.0));
        // The client's landing of a ship the server destroyed already
        // (PT127) refuses commands; the reference's `CShip` takes both.
        if self.get(h).is_some_and(|o| o.dead)
            && let Some(ship) = self.ship_data_mut(h)
        {
            ship.flight.throttle = 0.0;
            ship.flight.steering.set_axis_throttle(Vector::ZERO);
        }
        if let Some(ship) = self.ship_data_mut(h) {
            ship.land = Some(Land {
                elapsed: 0.0,
                speed,
                orientation,
                base_id,
                no_docking_camera,
            });
        }
    }

    /// The dock's archetype's `docking_camera`, true for one the data does
    /// not have.
    fn dock_docking_camera(&self, dock: ObjHandle) -> bool {
        let Some(o) = self.get(dock) else {
            return true;
        };
        let a = &self.data.archetypes;
        a.solars
            .get(&o.archetype)
            .map(|s| s.eq_obj.docking_camera)
            .or_else(|| a.ships.get(&o.archetype).map(|s| s.eq_obj.docking_camera))
            .unwrap_or(true)
    }

    /// The ship's landing action, while it has one.
    #[must_use]
    pub fn land_state(&self, h: ObjHandle) -> Option<&Land> {
        self.ship_data(h).and_then(|s| s.land.as_ref())
    }

    /// `Action_Land::update(dt)`: the clock runs by `dt`; the landing's base
    /// once it is due (at once without a docking camera, else from 3 s on),
    /// `None` before, or without the action.
    pub fn land_update(&mut self, h: ObjHandle, dt: f32) -> Option<u32> {
        let land = self.ship_data_mut(h)?.land.as_mut()?;
        land.elapsed = r(e(land.elapsed) + e(dt));
        (land.no_docking_camera || land.elapsed >= LAND_SECONDS).then_some(land.base_id)
    }

    /// The action off the ship (its controller unregistered).
    pub fn end_land(&mut self, h: ObjHandle) {
        if self.ship_data_mut(h).and_then(|s| s.land.take()).is_some() {
            self.unregister(h, ControllerRef::Land);
        }
    }
}

/// `Action_Land::do_simulation_controller`: with a docking camera and the
/// clock below 3 s, the run speed `elapsed * 50 + speed` (at most 100), and
/// the ship beamed by the facing's negated third column times the speed
/// and the step, keeping its orientation.
pub(crate) fn land_controller(obj: &mut Object, dt: f32, context: &mut ControllerContext<'_>) {
    let Object { data, engine, .. } = obj;
    let KindData::Ship(ship) = data else {
        return;
    };
    let Some(l) = ship.land.as_ref() else {
        return;
    };
    if l.no_docking_camera || !(l.elapsed < LAND_SECONDS) {
        return;
    }
    let mut run = r(e(l.elapsed) * e(LAND_ACCELERATION) + e(l.speed));
    if run > LAND_MAX_SPEED {
        run = LAND_MAX_SPEED;
    }
    let m = &l.orientation.m;
    let step_x = r(e(r(-e(m[0][2]) * e(run))) * e(dt));
    let step_y = r(e(r(-e(m[1][2]) * e(run))) * e(dt));
    let step_z = r(e(r(e(run) * -e(m[2][2]))) * e(dt));
    let p = engine.position;
    let at = Vector::new(
        r(e(step_x) + e(p.x)),
        r(e(step_y) + e(p.y)),
        r(e(step_z) + e(p.z)),
    );
    let orientation: Matrix = engine.orientation;
    super::jump::beam(context, engine, at, orientation);
}
