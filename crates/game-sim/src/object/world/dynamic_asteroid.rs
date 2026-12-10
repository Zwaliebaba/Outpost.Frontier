//! The client's dynamic asteroids in the world (`CliDynamicAsteroidSpawn`,
//! `CDynamicAsteroid::init_physics`, `common_casteroidobj.cpp`): small free
//! rocks the client places about the camera. In single player the C++
//! client and server share one `PhySys`, so the rocks are bodies of the
//! shared world as the C++'s are; no list ticks them (`TickList::Other`)
//! and they carry no object id.

use neuron_core::math::Vector;

use super::{ObjHandle, World};
use crate::object::ObjectKind;

impl World {
    /// A dynamic asteroid released (`Slot15c(true)`): out of the collision
    /// checks at once and removed at the reap, with no destruction event.
    pub fn release_dynamic_asteroid(&mut self, h: ObjHandle) {
        if self
            .objects
            .get(h)
            .is_some_and(|o| o.kind == ObjectKind::DynamicAsteroid)
        {
            self.retire(h);
        }
    }

    /// `PhySys::GetAngularVelocityOS`; zero without a body.
    #[must_use]
    pub fn angular_velocity_os(&self, h: ObjHandle) -> Vector {
        match self.body(h) {
            Some((s, b)) => self
                .physics
                .world(s)
                .map_or(Vector::ZERO, |w| w.angular_velocity_os(b)),
            None => Vector::ZERO,
        }
    }
}
