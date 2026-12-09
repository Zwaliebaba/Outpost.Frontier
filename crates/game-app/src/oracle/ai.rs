//! The `ai` records (`OracleAi`, PT31): each ship's behaviour manager as a
//! frame begins, in `ai.jsonl`, for comparing which behaviour, directive and
//! thrusters the NPCs fly with ([`super::script::OracleScript::set_ai`]
//! writes them).

use game_sim::equip::types;
use game_sim::object::World;

use game_sim::ai::behavior::ids;
use game_sim::ai::dock::DockBehavior;
use game_sim::ai::follower::{FollowBehavior, FollowerBase, FormationBehavior};
use game_sim::ai::manager::BehaviorManager;
use game_sim::object::ObjHandle;

use super::script::{AiFollower, AiKey, AiRow};
use crate::objects::{ClientObjectKind, ClientObjects};

/// The client's ships (`ClientObjDb`'s ship bucket, 1) that have a
/// behaviour manager, as `OracleAi` reads them: `OracleAiReadManager`'s
/// behaviour, state graph, directive, in-sights target, thrust manager's
/// flags and three behaviour timers, whether any thruster is active, and
/// the ship's throttle (`CShip` +0x29c), and its position, `get_velocity`
/// and target's id (0 for none), for finding where NPC paths drift (PT31),
/// and its `get_mass` and linear damping (`PhySys::GetDamping`), for the
/// flight's acceleration, and the pushes its core took in the last physics
/// step (`OnCorePush`'s sums).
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
        let sums = world.push_sums(h).unwrap_or_default();
        let motion = world.motion_state(h).unwrap_or_default();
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
            mass: world.mass(h),
            damping: world.damping(h).map_or(0.0, |(linear, _)| linear),
            dt: world.last_physics_dt(),
            pushes: sums.count,
            push_linear: sums.linear.map(|v| v as f32),
            push_angular_ws: sums.angular_ws.map(|v| v as f32),
            push_angular_cs: sums.angular_cs.map(|v| v as f32),
            psi: world.psi_time(h).unwrap_or_default(),
            motion_state: motion.0,
            motion: motion.1,
            pathfind: [m.pathfind.field_214, m.pathfind.field_240],
            pf_goal: [
                m.pathfind.field_22c.x,
                m.pathfind.field_22c.y,
                m.pathfind.field_22c.z,
            ],
            steering: [
                i32::from(ship.flight.steering.controller_enabled),
                i32::from(ship.flight.steering.active),
            ],
            steer_axis: [
                ship.flight.steering.axis_throttle.x,
                ship.flight.steering.axis_throttle.y,
                ship.flight.steering.axis_throttle.z,
            ],
            follower: follower(world, h, manager),
        });
    }
    rows
}

/// `OracleAiReadFollower` (PT53): the formation block's order, the
/// current follower behaviour's lane flags (`Flag280`..`Flag284`), the dock
/// behaviour's mode, and the distance from the own ship's physical centre
/// to the order object's with that object's physical radius
/// (`get_physical_radius` on both, the distance as `Slot7` sums it).
fn follower(world: &World, h: ObjHandle, manager: &BehaviorManager<World>) -> AiFollower {
    let order = manager.state.sys.formation.order;
    let mut out = AiFollower {
        order: [
            order.object,
            order.second_object,
            u32::from(order.pending),
            u32::from(order.commit_directly),
            order.lane_param,
        ],
        dock_mode: -1,
        over: [
            i32::from(manager.state.flags_1c8),
            manager.state.sys.targeting.attack_state,
            i32::from(manager.state.sys.targeting.committed),
            i32::from(manager.state.sys.formation.leader_idle_formation),
        ],
        ..AiFollower::default()
    };
    let current = manager.state.behavior;
    let base: Option<&FollowerBase> = if current == ids::FORMATION || current == ids::FOLLOW {
        manager
            .behavior(current)
            .and_then(|b| b.as_any())
            .and_then(|a| {
                a.downcast_ref::<FormationBehavior>()
                    .map(|b| &b.f)
                    .or_else(|| a.downcast_ref::<FollowBehavior>().map(|b| &b.f))
            })
    } else {
        None
    };
    out.lane_event_time = manager.state.oracle_lane_event_time;
    let calls = manager.state.oracle_dirty_calls;
    for (slot, count) in out.dirty.iter_mut().zip(calls) {
        *slot = i32::try_from(count).unwrap_or(i32::MAX);
    }
    out.dirty[8] = i32::from(manager.state.dirty);
    out.notify = [manager.state.oracle_notify.0, manager.state.oracle_notify.1];
    out.lane_src = i32::from(manager.state.oracle_lane_source);
    if let Some(f) = base {
        out.follower_result = f.base.result;
        out.flags = [
            f.left_lane,
            f.lane_order,
            f.dock_running,
            f.player,
            f.goto_running,
        ]
        .map(i32::from);
    }
    if let Some(dock) = manager
        .behavior(ids::DOCK)
        .and_then(|b| b.as_any())
        .and_then(|a| a.downcast_ref::<DockBehavior>())
    {
        out.dock_mode = dock.mode;
    }
    if let Some(candidate) = world.find(order.object).filter(|_| order.object != 0) {
        let (radius, center) = world.physical_radius_r(candidate);
        let (_, own) = world.physical_radius_r(h);
        let dx = f64::from(own.x) - f64::from(center.x);
        let dy = f64::from(own.y) - f64::from(center.y);
        let dz = f64::from(own.z) - f64::from(center.z);
        out.order_distance = ((dz * dz + dx * dx) + dy * dy).sqrt() as f32;
        out.order_radius = radius;
    }
    out
}
