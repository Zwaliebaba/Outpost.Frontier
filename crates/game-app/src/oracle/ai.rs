//! The `ai` records (`OracleAi`, PT31): each ship's behaviour manager as a
//! frame begins, in `ai.jsonl`, for comparing which behaviour, directive and
//! thrusters the NPCs fly with ([`super::script::OracleScript::set_ai`]
//! writes them).

use game_sim::equip::types;
use game_sim::object::World;

use super::script::{
    AiKey, AiRow, BodyObject, BodyRow, BodyRowKind, DebrisView, PlayerShipView, PlayersView,
    ShipView,
};
use crate::objects::{ClientObjectKind, ClientObjects};

/// The client's ships (`ClientObjDb`'s ship bucket, 1) that have a
/// behaviour manager, as `OracleAi` reads them: `OracleAiReadManager`'s
/// behaviour, state graph, directive, in-sights target, thrust manager's
/// flags and three behaviour timers, whether any thruster is active, and
/// the ship's throttle (`CShip` +0x29c), and its position, `get_velocity`
/// and target's id (0 for none), for finding where NPC paths drift (PT31).
#[must_use]
pub fn ai_rows(world: &World, objects: &ClientObjects) -> Vec<AiRow> {
    let mut rows = Vec::new();
    for (_, o) in objects.iter() {
        if o.kind != ClientObjectKind::Ship {
            continue;
        }
        let Some(h) = o.handle else {
            continue;
        };
        let (Some(object), Some(manager)) = (world.get(h), world.behavior_manager(h)) else {
            continue;
        };
        let Some(ship) = object.as_ship() else {
            continue;
        };
        let m = &manager.state;
        let thrusters = object.equipped.as_deref().is_some_and(|eq| {
            eq.equipment
                .traverse(types::THRUSTER, false)
                .into_iter()
                .filter_map(|slot| eq.equipment.get(slot))
                .any(|t| t.is_active())
        });
        let word = |v: i32| v.cast_unsigned();
        let th = &m.thrust;
        let thrust = u32::from(th.cruise_engaged)
            | u32::from(th.cruise_unobstructed) << 1
            | u32::from(th.engine_active) << 2
            | u32::from(th.auto_level) << 3
            | u32::from(th.auto_avoidance) << 4;
        rows.push(AiRow {
            id: object.simple.id,
            key: AiKey {
                behavior: m.behavior,
                state_graph: m.state_graph_id(),
                directive: m.directive.map(word),
                in_sights: m.in_sights,
                thrust,
                thrusters,
            },
            timers: [m.timer_a, m.timer_b, m.timer_c],
            throttle: ship.flight.throttle,
            position: object.engine.position,
            velocity: world.velocity(h),
            target: ship
                .target
                .and_then(|t| world.get(t))
                .map_or(0, |t| t.simple.id),
        });
    }
    rows
}

/// The watched ships of the client's ship bucket (1), as `OracleShipViews`
/// reads them (PT10): position, orientation, velocity, the body's
/// object-space angular velocity, and the last throttle, steering, nudge,
/// strafe and thrust power the ship was given.
#[must_use]
pub fn ship_views(world: &World, objects: &ClientObjects, ids: &[u32]) -> Vec<ShipView> {
    let mut views = Vec::new();
    if ids.is_empty() {
        return views;
    }
    for (_, o) in objects.bucket(ClientObjectKind::Ship) {
        if !ids.contains(&o.id) {
            continue;
        }
        let Some(h) = o.handle else {
            continue;
        };
        let Some(object) = world.get(h) else {
            continue;
        };
        let Some(ship) = object.as_ship() else {
            continue;
        };
        let v = |v: neuron_core::math::Vector| [v.x, v.y, v.z];
        let core = world.body(h).and_then(|(system, body)| {
            let physics = world.physics(system)?;
            let movement = physics.movement_byte(body)?;
            Some((
                i32::from(movement),
                i32::from(physics.movement_check()),
                world.ivp_seed(),
            ))
        });
        let m = &object.engine.orientation.m;
        let flight = &ship.flight;
        views.push(ShipView {
            id: o.id,
            pos: v(object.engine.position),
            orient: [
                m[0][0], m[0][1], m[0][2], m[1][0], m[1][1], m[1][2], m[2][0], m[2][1], m[2][2],
            ],
            vel: v(world.velocity(h)),
            angvel_os: v(world.angular_velocity_os(h)),
            throttle: flight.throttle,
            axis_throttle: v(flight.steering.axis_throttle),
            nudge: v(flight.nudge.current),
            strafe: flight.strafe.current.value(),
            thrust_power: flight.thrust_power,
            movement: core.map_or(-1, |(m, _, _)| m),
            movement_check: core.map_or(-1, |(_, c, _)| c),
            ivp_seed: core.map_or(0, |(_, _, s)| s),
        });
    }
    views
}

/// The ships of players the client has, its own among them, and how many
/// objects of each bucket (the port's `players` record, Gate G6.2).
#[must_use]
pub fn players_view(
    world: &World,
    objects: &ClientObjects,
    wall_ms: f64,
    name: impl Fn(u32) -> Option<String>,
) -> PlayersView {
    let mut counts = Vec::new();
    for kind in ClientObjectKind::ALL {
        let mut ids: Vec<u32> = objects.bucket(kind).map(|(_, o)| o.id).collect();
        let count = ids.len();
        ids.sort_unstable();
        ids.dedup();
        if count > 0 {
            let n = |v: usize| u32::try_from(v).unwrap_or(u32::MAX);
            counts.push([kind.bucket(), n(count), n(ids.len())]);
        }
    }
    let mut ships = Vec::new();
    for (_, o) in objects.bucket(ClientObjectKind::Ship) {
        let Some((h, object)) = o.handle.and_then(|h| Some((h, world.get(h)?))) else {
            continue;
        };
        if object.simple.owner_player == 0 {
            continue;
        }
        let gauges = crate::hud::core::read_input(world, h).unwrap_or_default();
        let v = |v: neuron_core::math::Vector| [v.x, v.y, v.z];
        let m = &object.engine.orientation.m;
        ships.push(PlayerShipView {
            id: o.id,
            player: object.simple.owner_player,
            name: name(o.id),
            arch: o.archetype,
            pos: v(object.engine.position),
            orient: [
                m[0][0], m[0][1], m[0][2], m[1][0], m[1][1], m[1][2], m[2][0], m[2][1], m[2][2],
            ],
            vel: v(world.velocity(h)),
            hull: gauges.hull,
            shield: gauges.shield,
            launching: world.is_launching(h),
            sample: world.rc_simulation(h).map(|sim| {
                let time = sim.position_drv.timestamps[0];
                let since = sim.simulation_time();
                (sim.sample_count(), v(sim.latest_update()), time, since)
            }),
        });
    }
    PlayersView {
        wall_ms,
        counts,
        ships,
    }
}

/// A note of the bodies' collision states and contacts as a `solid` or
/// `contact` record reads it (D87): the objects as the frame left them.
#[must_use]
pub fn body_row(world: &World, system: u32, note: &neuron_core::physics::BodyNote) -> BodyRow {
    use neuron_core::physics::BodyNote;
    let object = |key| {
        world.noted_object(key).map_or(
            BodyObject {
                class: -1,
                id: 0,
                arch: 0,
            },
            |(class, id, arch)| BodyObject {
                class: class.cast_signed(),
                id,
                arch,
            },
        )
    };
    let kind = match *note {
        BodyNote::Collisions { key, what, pos } => BodyRowKind::Solid {
            object: object(key),
            what,
            pos: pos.to_words(),
        },
        BodyNote::Contact(c) => BodyRowKind::Contact {
            a: object(c.object_a),
            a_part: c.part_id_a,
            b: object(c.object_b),
            b_part: c.part_id_b,
            point: c.point.to_words(),
            normal: c.surface_normal.to_words(),
            vel: c.relative_velocity.to_words(),
        },
    };
    BodyRow { system, kind }
}

/// The client's kind-10 objects (debris, the plain objects) in link order,
/// as `OracleDebrisViews` reads them (PT48): the engine instance and its
/// world position, the object's position, orientation and velocity, and
/// the body's damping.
#[must_use]
pub fn debris_views(world: &World, objects: &ClientObjects) -> Vec<DebrisView> {
    let mut views = Vec::new();
    for (_, o) in objects.bucket(ClientObjectKind::Object) {
        let Some(h) = o.handle else {
            continue;
        };
        let Some(object) = world.get(h) else {
            continue;
        };
        let instance = object.engine.instance;
        let v = |v: neuron_core::math::Vector| [v.x, v.y, v.z];
        let m = &object.engine.orientation.m;
        let damp = world
            .body(h)
            .and_then(|(system, body)| world.physics(system)?.damping(body))
            .map_or([-1.0; 4], |(linear, angular)| {
                [linear, angular.x, angular.y, angular.z]
            });
        views.push(DebrisView {
            inst: instance.map_or(-1, |i| i32::try_from(i.index()).unwrap_or(-1)),
            ipos: instance.map(|i| v(world.scene().instance_position(Some(i)))),
            pos: v(object.engine.position),
            orient: [
                m[0][0], m[0][1], m[0][2], m[1][0], m[1][1], m[1][2], m[2][0], m[2][1], m[2][2],
            ],
            vel: v(world.velocity(h)),
            damp,
        });
    }
    views
}
