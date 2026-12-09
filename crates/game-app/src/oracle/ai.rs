//! The `ai` records (`OracleAi`, PT31): each ship's behaviour manager as a
//! frame begins, in `ai.jsonl`, for comparing which behaviour, directive and
//! thrusters the NPCs fly with ([`super::script::OracleScript::set_ai`]
//! writes them).

use game_sim::equip::types;
use game_sim::object::World;

use super::script::{AiKey, AiRow};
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
        });
    }
    rows
}
