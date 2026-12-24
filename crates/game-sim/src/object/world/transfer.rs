//! Moving objects between systems and unloading a system (decision record
//! 0007, points 5 and 6).
//!
//! `GameObject::leave_system` (`Server/server_gameobject.cpp:459`) saves
//! the body's physics parameters (`PhySys::CreateParms`), turns the
//! object's controllers off, destroys its body (`unmake_physical`) and
//! disconnects it from its system's object database;
//! `GameObject::enter_system` (`:417`) rebuilds the body from the saved
//! parameters in the new system (`remake_physical`), turns the
//! controllers back on and connects the object to the new system (D680
//! for a player's ship in single player). Between the two the object is in transit: it is in
//! no system's lists, has no body and is found by id. The server's own
//! parts of the move (the observers, `notify_object_left`, the lookup
//! cache) belong to `game-logic`.
//!
//! `StarSystem::unload` (`Server/server_classes.cpp:11102`) deletes every
//! object of a system's lists, its asteroid fields and its physics world.

use neuron_core::math::{Matrix, Quaternion, Vector};
use neuron_core::physics::CreateParms;

use crate::equip::EquipKind;
use crate::object::{KindData, ObjHandle, ObjectKind};

use super::{ControllerRef, TickList, World};

/// The lists of the objects that are the client's in single player: it makes
/// the solars and the asteroid fields as it enters a system.
const CLIENT_LISTS: [TickList; 2] = [TickList::Solars, TickList::Asteroids];

impl World {
    /// `CObject::get_mass`: the body's mass, or the archetype's without a
    /// body (a solar always reads its archetype's).
    fn object_mass(&self, h: ObjHandle) -> f32 {
        let Some(obj) = self.objects.get(h) else {
            return 0.0;
        };
        let archetype_mass = obj.arch_mass;
        if obj.kind == ObjectKind::Solar {
            return archetype_mass;
        }
        match (obj.physical.body, self.physics.world(obj.physical.system)) {
            (Some(body), Some(world)) => world.mass(body).unwrap_or(archetype_mass),
            _ => archetype_mass,
        }
    }

    /// `disable_controllers`: `CEqObj`'s walk over every item (engines and
    /// thrusters unregister), then a ship's steering, nudge and strafe
    /// engines and the ship itself (`CShip::disable_controllers`).
    fn disable_controllers(&mut self, h: ObjHandle) {
        let items: Vec<_> = self
            .objects
            .get(h)
            .and_then(|o| o.equipped.as_deref())
            .map(|eq| {
                eq.equipment
                    .iter()
                    .filter(|e| matches!(e.kind, EquipKind::Engine(_) | EquipKind::Thruster(_)))
                    .map(|e| e.id)
                    .collect()
            })
            .unwrap_or_default();
        for id in items {
            self.unregister(h, ControllerRef::Equip(id));
            if let Some(e) = self
                .objects
                .get_mut(h)
                .and_then(|o| o.equipped.as_deref_mut())
                .and_then(|eq| eq.equipment.by_id_mut(id))
            {
                match &mut e.kind {
                    EquipKind::Engine(s) => s.controller_enabled = false,
                    EquipKind::Thruster(t) => t.controller_enabled = false,
                    _ => {}
                }
            }
        }
        let is_ship = self
            .objects
            .get(h)
            .is_some_and(|o| matches!(o.data, KindData::Ship(_)));
        if !is_ship {
            return;
        }
        for which in [
            ControllerRef::Steering,
            ControllerRef::Nudge,
            ControllerRef::Strafe,
            ControllerRef::Ship,
        ] {
            self.unregister(h, which);
        }
        if let Some(obj) = self.objects.get_mut(h)
            && let KindData::Ship(ship) = &mut obj.data
        {
            ship.flight.steering.controller_enabled = false;
            ship.flight.nudge.controller_enabled = false;
            ship.flight.strafe.controller_enabled = false;
        }
    }

    /// `enable_controllers`: an active engine and every thruster register
    /// (`CEEngine::EnableController` tests `IsActive`), in equipment order,
    /// then a ship's steering, nudge and strafe engines and the ship.
    fn enable_controllers(&mut self, h: ObjHandle) {
        let items: Vec<_> = self
            .objects
            .get(h)
            .and_then(|o| o.equipped.as_deref())
            .map(|eq| {
                eq.equipment
                    .iter()
                    .filter(|e| match e.kind {
                        EquipKind::Engine(_) => e.is_active(),
                        EquipKind::Thruster(_) => true,
                        _ => false,
                    })
                    .map(|e| e.id)
                    .collect()
            })
            .unwrap_or_default();
        for id in items {
            self.register_equip_controller(h, id);
            if let Some(e) = self
                .objects
                .get_mut(h)
                .and_then(|o| o.equipped.as_deref_mut())
                .and_then(|eq| eq.equipment.by_id_mut(id))
            {
                match &mut e.kind {
                    EquipKind::Engine(s) => s.controller_enabled = true,
                    EquipKind::Thruster(t) => t.controller_enabled = true,
                    _ => {}
                }
            }
        }
        let is_ship = self
            .objects
            .get(h)
            .is_some_and(|o| matches!(o.data, KindData::Ship(_)));
        if !is_ship {
            return;
        }
        for which in [
            ControllerRef::Steering,
            ControllerRef::Nudge,
            ControllerRef::Strafe,
            ControllerRef::Ship,
        ] {
            self.register_controller(h, which);
        }
        if let Some(obj) = self.objects.get_mut(h)
            && let KindData::Ship(ship) = &mut obj.data
        {
            ship.flight.steering.controller_enabled = true;
            ship.flight.nudge.controller_enabled = true;
            ship.flight.strafe.controller_enabled = true;
        }
    }

    /// `GameObject::leave_system` with `OutParms`: the body's parameters
    /// (mass, inertia, collision state, damping, collision group), the
    /// controllers off, the body destroyed (`unmake_physical`), and the
    /// object out of its system's lists. The object keeps the parameters
    /// ([`World::transit_parms`]) and its id; it is in transit until
    /// [`World::enter_system`]. Returns the parameters, or `None` for an
    /// unknown object or one already in transit.
    pub fn leave_system(&mut self, h: ObjHandle) -> Option<CreateParms> {
        let obj = self.objects.get(h)?;
        if obj.transit.is_some() {
            return None;
        }
        let system = obj.physical.system;
        let body = obj.physical.body;
        let mass = self.object_mass(h);
        let world = self.physics.world(system);
        let (inertia, enable, damping, name) = match (body, world) {
            (Some(b), Some(w)) => (
                w.moment_of_inertia(b).unwrap_or(Vector::ZERO),
                w.collision_state(b),
                w.damping(b).unwrap_or((0.0, Vector::ZERO)),
                w.collision_group(b),
            ),
            // `PhySys::GetCollisionState`, `GetDamping` and
            // `GetCollisionGroup` of an object with no body read zeros
            // and an empty name.
            _ => (Vector::ZERO, false, (0.0, Vector::ZERO), Vec::new()),
        };
        let parms = CreateParms {
            mass,
            linear_damping: damping.0,
            angular_damping: damping.1,
            name,
            enable_collisions: enable,
            inertia: Some(inertia),
        };
        // `unmake_physical`: the controllers, then the body and the bodies
        // of the parts below it that are objects of their own. Deleting the
        // core detaches the controllers still on it: a jump-in's and a
        // launch's and a trade lane's
        // (`PhySys::Controller::core_is_going_to_be_deleted_event`).
        self.disable_controllers(h);
        self.unregister(h, ControllerRef::JumpIn);
        self.unregister(h, ControllerRef::Launch);
        self.unregister(h, ControllerRef::Lane);
        self.unregister(h, ControllerRef::JumpOut);
        self.unregister(h, ControllerRef::Land);
        if let Some(obj) = self.objects.get_mut(h) {
            let body = obj.physical.body.take();
            let free: Vec<_> = obj.physical.free_parts.drain(..).map(|p| p.body).collect();
            obj.transit = Some(parms.clone());
            if let Some(world) = self.physics.world_mut(system) {
                if let Some(body) = body {
                    world.destroy_body(body);
                }
                for part in free {
                    world.destroy_body(part);
                }
            }
        }
        if let Some(sys) = self.systems.get_mut(&system) {
            for list in sys.lists.values_mut() {
                list.retain(|x| *x != h);
            }
        }
        self.always_update.retain(|x| *x != h);
        // `CEqObj::disconnect(OwnerSystem)`: the manager hears that there is
        // no system, and the first scanner's list goes.
        self.connect_behavior_manager(h, 0);
        self.scanner_clear_cache(h);
        if let Some(obj) = self.objects.get_mut(h) {
            obj.physical.system = 0;
            if obj.simple.system == Some(system) {
                obj.simple.system = None;
            }
        }
        Some(parms)
    }

    /// The parameters an object in transit keeps; `None` when it is in a
    /// system.
    #[must_use]
    pub fn transit_parms(&self, h: ObjHandle) -> Option<&CreateParms> {
        self.objects.get(h).and_then(|o| o.transit.as_ref())
    }

    /// Whether an object is in transit (in no system, with no body).
    #[must_use]
    pub fn in_transit(&self, h: ObjHandle) -> bool {
        self.transit_parms(h).is_some()
    }

    /// `StarSystem::find_object`: the object with the id in the lists of
    /// `system`, which an object in transit has left.
    #[must_use]
    pub fn find_in_system(&self, system: u32, id: u32) -> Option<ObjHandle> {
        let h = self.find(id)?;
        let there = self.get(h)?.physical.system == system;
        (there && !self.in_transit(h)).then_some(h)
    }

    /// `Server_DestroyInTransit`'s `delete`: an object in transit leaves
    /// the arena and the id map at once (it is in no system's lists and
    /// has no body). False, with nothing changed, for an object that is
    /// not in transit.
    pub fn delete_in_transit(&mut self, h: ObjHandle) -> bool {
        if !self.in_transit(h) {
            return false;
        }
        self.remove_object(h);
        true
    }

    /// `StarSystem::add_ship`'s object part and `GameObject::enter_system`
    /// with the saved parameters: the object at `position` and
    /// `orientation` in `system` (which must be loaded), its instance tree
    /// updated, its body rebuilt from the parameters in that system's
    /// physics world (`remake_physical`, collisions on when they were on),
    /// the controllers on, and the object appended to its list. Returns
    /// false for an unknown object, one not in transit, or a system with
    /// no physics world; nothing changes then.
    pub fn enter_system(
        &mut self,
        h: ObjHandle,
        system: u32,
        position: Vector,
        orientation: Matrix,
    ) -> bool {
        if self.physics.world(system).is_none() {
            return false;
        }
        let Some(obj) = self.objects.get_mut(h) else {
            return false;
        };
        let Some(parms) = obj.transit.take() else {
            return false;
        };
        obj.engine.position = position;
        obj.engine.orientation = orientation;
        obj.physical.system = system;
        // `CEqObj::connect(Sys)`; the manager below.
        obj.simple.system = Some(system);
        let kind = obj.kind;
        self.sync_instance(h);
        let enable = parms.enable_collisions;
        // `ReMakePhysicalR`: the template from the parameters, then
        // `enable_collisions_r` when they had collisions on.
        let parms = CreateParms {
            enable_collisions: false,
            ..parms
        };
        self.rebuild_body(h, parms);
        if enable {
            self.set_collisions(h, true);
        }
        self.enable_controllers(h);
        self.systems
            .entry(system)
            .or_default()
            .lists
            .entry(TickList::of(kind))
            .or_default()
            .push(h);
        self.connect_behavior_manager(h, system);
        true
    }

    /// `ConnectBehaviorManagerObjectDb` as far as the port has it
    /// (`SetPathfindObjectDb`): the obstacle probe asks the physics of
    /// `system`, 0 for none. The other parts of the manager ask the world
    /// for the ship's system.
    fn connect_behavior_manager(&mut self, h: ObjHandle, system: u32) {
        if let Some(m) = self.behavior_managers.get_mut(&h) {
            m.state.pathfind.avoidance.phys_system_id = system;
        }
    }

    /// `StarSystem::unload`'s world part: every object in the system's
    /// lists removed at once (`StarSystem_DeleteBlock` for each list), the
    /// asteroid fields dropped (`SrvAsteroid_UnloadSystem`,
    /// `CmnAsteroid::Unload`), and the physics world shut down
    /// (`PhySys::Shutdown`). Objects in transit are not in the lists and
    /// stay. Returns the number of objects removed.
    ///
    /// In single player an object the server marked for the client
    /// ([`World::hold_for_client`], O64) is handed over instead, as the
    /// reference's unload deletes only the server's wrapper and the
    /// client's `CObject` stays (the player's landing ship and its dock,
    /// D2043): the system's physics world then stays with it until the
    /// client lets go of the last ([`World::release_held`]).
    pub fn unload_system(&mut self, system: u32) -> usize {
        let Some(sys) = self.systems.get(&system) else {
            return 0;
        };
        let handles: Vec<ObjHandle> = sys.lists.values().flatten().copied().collect();
        let mut count = handles.len();
        let mut handed = false;
        for h in handles {
            if self.hand_over.remove(&h) {
                self.hand_over_now(h);
                handed = true;
            } else {
                self.remove_object(h);
            }
        }
        // The rocks the server took off its list (a far cube's, a repeated
        // rock id's) go with their cubes.
        for field in self.asteroid_fields.remove(&system).unwrap_or_default() {
            for h in field.cubes.into_values().flat_map(|c| c.objects) {
                if self.objects.get(h).is_some() {
                    self.remove_object(h);
                    count += 1;
                }
            }
        }
        self.systems.remove(&system);
        if handed {
            self.held_physics.insert(system);
        } else {
            self.physics.shutdown(system);
        }
        count
    }

    /// `StarSysLeave` in single player before a jump to another place of the
    /// same system (`StarSysEnter` follows): the system's solars and its
    /// rocks, which are the client's objects, go, and the entry makes them
    /// anew. The server's ships and loot stay until its own unload
    /// ([`World::unload_system_entered_anew`]).
    pub fn leave_to_enter_anew(&mut self, system: u32) {
        let Some(sys) = self.systems.get(&system) else {
            return;
        };
        let mut handles: Vec<ObjHandle> = CLIENT_LISTS
            .iter()
            .filter_map(|list| sys.lists.get(list))
            .flatten()
            .copied()
            .collect();
        // The rocks the server took off its list, too.
        let fields = self.asteroid_fields.remove(&system).unwrap_or_default();
        let cubes = fields.into_iter().flat_map(|f| f.cubes.into_values());
        handles.extend(cubes.flat_map(|c| c.objects));
        for h in handles {
            self.hand_over.remove(&h);
            if self.objects.get(h).is_some() {
                self.remove_object(h);
            }
        }
    }

    /// [`World::unload_system`] in single player for a system the client has
    /// entered anew by then ([`World::leave_to_enter_anew`], PT293): the
    /// reference's server deletes its wrappers, and the solars, the rocks
    /// and the physics world the client has just made stay for the
    /// server's load, which follows. Returns the number of objects removed.
    pub fn unload_system_entered_anew(&mut self, system: u32) -> usize {
        let Some(sys) = self.systems.get(&system) else {
            return 0;
        };
        let handles: Vec<ObjHandle> = sys
            .lists
            .iter()
            .filter(|(list, _)| !CLIENT_LISTS.contains(list))
            .flat_map(|(_, handles)| handles.iter().copied())
            .collect();
        for &h in &handles {
            if self.hand_over.remove(&h) {
                self.hand_over_now(h);
            } else {
                self.remove_object(h);
            }
        }
        handles.len()
    }

    /// Whether a system is loaded ([`World::load_system`]).
    #[must_use]
    pub fn system_loaded(&self, system: u32) -> bool {
        self.systems.contains_key(&system)
    }

    /// `PhySys::AnyActive`: whether any system's physics is started. In
    /// single player the client and the server share these systems, so the
    /// server's launch starts them before the client enters space.
    #[must_use]
    pub fn physics_any_active(&self) -> bool {
        self.physics.any_active()
    }

    /// `PhySys::RCBegin` on an object's body: the body follows a client's
    /// samples from now on (remote correction), starting from `position`,
    /// `orientation` and `velocity`; the angular velocity is not used, as
    /// in the reference. Nothing for an object without a body. The server
    /// calls it for a player's object entering a system on a multiplayer
    /// server (`GameObject::enter_system`).
    pub fn rc_begin(
        &mut self,
        h: ObjHandle,
        position: Vector,
        velocity: Vector,
        orientation: Quaternion,
        angular_velocity: Vector,
    ) {
        let Some((system, Some(body))) = self
            .objects
            .get(h)
            .map(|o| (o.physical.system, o.physical.body))
        else {
            return;
        };
        let constants = self.physics.constants().clone();
        if let Some(world) = self.physics.world_mut(system) {
            world.rc_begin(
                body,
                &constants,
                position,
                velocity,
                orientation,
                angular_velocity,
            );
        }
    }

    /// `PhySys::RCSet`: a client's further sample of an object under
    /// remote correction; nothing without [`World::rc_begin`].
    pub fn rc_set(&mut self, h: ObjHandle, position: Vector, orientation: Quaternion, time: f64) {
        let Some((system, Some(body))) = self
            .objects
            .get(h)
            .map(|o| (o.physical.system, o.physical.body))
        else {
            return;
        };
        if let Some(world) = self.physics.world_mut(system) {
            world.rc_set(body, position, orientation, time);
        }
    }

    /// `PhySys::RCEnd`: the remote correction of an object's body ends.
    pub fn rc_end(&mut self, h: ObjHandle) {
        let Some((system, Some(body))) = self
            .objects
            .get(h)
            .map(|o| (o.physical.system, o.physical.body))
        else {
            return;
        };
        if let Some(world) = self.physics.world_mut(system) {
            world.rc_end(body);
        }
    }

    /// Whether an object's body is under remote correction
    /// ([`World::rc_begin`]).
    #[must_use]
    pub fn rc_active(&self, h: ObjHandle) -> bool {
        self.rc_simulation(h).is_some()
    }

    /// The dead reckoning of an object's remote correction (the
    /// `CRemotePhysicsController`'s simulation at +0xd0: its sample count
    /// at +0x388, its latest sample at +0xe0), `None` when the body is not
    /// under remote correction (the C++'s failed `dynamic_cast`).
    #[must_use]
    pub fn rc_simulation(
        &self,
        h: ObjHandle,
    ) -> Option<&neuron_core::physics::RemotePhysicsSimulation> {
        let o = self.objects.get(h)?;
        let world = self.physics.world(o.physical.system)?;
        world.remote_simulation(o.physical.body?)
    }
}
