//! What the target panel reads of the player's ship's target
//! ([`super::target::TargetView`]), taken from the single-player world: its
//! caption's fields (`HudBuildObjectCaption`'s reads), the visit test, the
//! sub-target count (`RebuildSubTargets`), the rank and the scan range.

use std::collections::BTreeMap;

use game_sim::equip::{EquipKind, types};
use game_sim::object::{KindData, ObjHandle, World, class};

use neuron_core::math::Vector;

use super::caption::{CaptionObject, CaptionSystem, VibeNames};
use super::target::TargetView;

/// The solars' `ids_name` of a system (`CSimple::get_name`, read from the
/// system file's `[Object]`s), by object id.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SolarNames {
    system: Option<u32>,
    names: BTreeMap<u32, u32>,
    bases: BTreeMap<u32, u32>,
}

impl SolarNames {
    /// The names of `system`, read once.
    fn of(&mut self, world: &World, system: u32) -> (&BTreeMap<u32, u32>, &BTreeMap<u32, u32>) {
        if self.system != Some(system) {
            self.system = Some(system);
            self.names.clear();
            self.bases.clear();
            let data = world.data();
            if let (Some(source), Some(sys)) =
                (world.data_source(), data.universe.systems.get(&system))
            {
                let mut reports = game_sim::data::Reports(Vec::new());
                for o in data
                    .universe
                    .system_objects(source, sys, world.strings(), &mut reports)
                {
                    let id = neuron_core::id::create_id(&o.nickname);
                    self.names.insert(id, o.ids_name.cast_unsigned());
                    if o.base != 0 {
                        self.bases
                            .entry(o.base)
                            .or_insert(o.ids_name.cast_unsigned());
                    }
                }
            }
        }
        (&self.names, &self.bases)
    }
}

/// What `HudBuildObjectCaption` reads of the object `h` (the player at
/// `me`, in `system`): its type bits and name (a ship's archetype's, a
/// solar's from the system file), its faction and short name, its vibe's
/// names and owner, its docking bases, a ring's lane names and its
/// position. `None` when the world has no such object.
pub fn caption_object(
    world: &mut World,
    h: ObjHandle,
    me: Vector,
    system: u32,
    names: &mut SolarNames,
) -> Option<CaptionObject> {
    let vibe = world.get(h)?.as_equipped().map(|e| e.vibe);
    let affiliation = vibe.and_then(|v| match world.vibes().0.affiliation(v, false) {
        (0, g) if g != 0xffff_ffff => Some(g),
        _ => None,
    });
    let short_name = affiliation.map_or(0, |g| world.reputation().get_short_name(g));
    let pilot_names = vibe.and_then(|v| vibe_names(world, v));
    let tradelane = tradelane_names(world, h, me);
    let (names, bases) = names.of(world, system);
    let o = world.get(h)?;
    let eq = o.as_equipped();
    let ids_name = ids_name_of(world, o, names);
    // The owner of a type 0x20 object's docking point: the solar whose base
    // is it.
    let owner_ids_name = (o.simple.type_bits & 0x20 != 0)
        .then(|| eq.map_or(0, |e| e.docking_point_base))
        .filter(|&b| b != 0)
        .and_then(|base| bases.get(&base).copied());
    Some(CaptionObject {
        type_bits: o.simple.type_bits,
        ids_name,
        watched: false,
        eq_obj: o.is(class::EQ_OBJ),
        affiliation,
        short_name,
        docking_base: eq.map_or(0, |e| e.docking_base),
        owner_ids_name,
        tradelane,
        loot_units: None,
        position: o.engine.position,
        names: if o.is(class::EQ_OBJ) {
            pilot_names
        } else {
            None
        },
        owner_player: o.simple.owner_player,
    })
}

/// `GetObjectIdsName`: a ship's archetype's `ids_name`, any other
/// object's own (a solar's from its system file, `names`).
fn ids_name_of(world: &World, o: &game_sim::object::Object, names: &BTreeMap<u32, u32>) -> u32 {
    if o.is(class::SHIP) {
        world
            .data()
            .archetypes
            .ships
            .get(&o.archetype)
            .map_or(0, |a| a.eq_obj.root.ids_name.cast_unsigned())
    } else {
        names.get(&o.simple.id).copied().unwrap_or(0)
    }
}

/// `GetObjectIdsName` of the object `h` in `system`.
pub fn object_ids_name(
    world: &World,
    h: ObjHandle,
    system: u32,
    names: &mut SolarNames,
) -> Option<u32> {
    let (names, _) = names.of(world, system);
    let o = world.get(h)?;
    Some(ids_name_of(world, o, names))
}

/// The player's system as the location line names it.
#[must_use]
pub fn caption_system(world: &World, system: u32) -> Option<CaptionSystem> {
    world
        .data()
        .universe
        .systems
        .get(&system)
        .map(|s| CaptionSystem {
            strid_name: s.strid_name.cast_unsigned(),
            nav_map_scale: s.nav_map_scale,
        })
}

/// The view of the ship `ship`'s target, `None` without a target.
pub fn read(
    world: &mut World,
    ship: ObjHandle,
    system: u32,
    names: &mut SolarNames,
    visited: &BTreeMap<u32, u8>,
) -> Option<TargetView> {
    let inspect = world.inspect(ship)?.ship?;
    let target = inspect.target?;
    let sub_target = inspect.sub_target;
    let me = world.get(ship)?.engine.position;
    let cargo_scan_range = world
        .get(ship)
        .and_then(|o| o.as_equipped())
        .and_then(|e| e.equipment.first(types::SCANNER))
        .and_then(|s| match &s.kind {
            EquipKind::Scanner(sc) => Some(sc.cargo_scan_range),
            _ => None,
        });
    let toughness = world.toughness(target);
    let caption = caption_object(world, target, me, system, names)?;
    let vibe = world.get(target)?.as_equipped().map(|e| e.vibe);
    // `CShip::get_group_name`: the group name, else the faction's name
    // when `GetAffiliation` answers (an unknown group's is 0).
    let group_name = match world.get(target)?.as_ship().map(|s| s.group_name_id) {
        Some(0) => vibe.map_or(0, |v| match world.vibes().0.affiliation(v, false) {
            (0, g) => world.reputation().get_name(g),
            _ => 0,
        }),
        Some(id) => id,
        None => 0,
    };
    let reputation = super::reputation::hud_reputation_colour(world, Some(ship), Some(target));
    let o = world.get(target)?;
    let id = o.simple.id;
    let ship_view = o.is(class::SHIP);
    let eq = o.as_equipped();
    let solar = match &o.data {
        KindData::Solar(s) => Some(s),
        _ => None,
    };
    let p = o.engine.position;
    let distance = {
        let dx = f64::from(p.x) - f64::from(me.x);
        let dy = f64::from(p.y) - f64::from(me.y);
        let dz = f64::from(p.z) - f64::from(me.z);
        #[allow(clippy::cast_possible_truncation)]
        let d = (dx * dx + dy * dy + dz * dz).sqrt() as f32;
        d
    };
    // `RebuildSubTargets`: the collision groups and the connected attached
    // equipment with a name (mask 0x1ee0), keyed by their ids in a map.
    let named_part = |q: &&game_sim::equip::Equip| {
        q.mount.as_ref().is_some_and(|m| m.connected) && q.arch.ids_name != 0
    };
    let sub_targets: Vec<u16> = eq.map_or_else(Vec::new, |e| {
        let mut keys: std::collections::BTreeSet<u16> =
            e.arch_groups.iter().map(|g| g.id).collect();
        keys.extend(
            e.equipment
                .traverse(0x1ee0, false)
                .into_iter()
                .filter_map(|s| e.equipment.get(s))
                .filter(named_part)
                .map(|q| q.id),
        );
        keys.into_iter().collect()
    });
    let sub_target_name = eq.map_or(0, |e| sub_target_ids(e, sub_target));
    let unvisited = o.is(class::SOLAR)
        && solar.is_some_and(|s| (visited.get(&id).copied().unwrap_or(0) | s.visit_value) & 1 == 0);
    Some(TargetView {
        id,
        caption,
        system: caption_system(world, system),
        unvisited,
        ship: ship_view,
        player_ship: o.as_ship().is_some_and(|s| s.is_player),
        loot: o.is(class::LOOT),
        sub_target,
        sub_targets,
        sub_target_name,
        reputation,
        group_name,
        #[allow(clippy::cast_precision_loss)]
        toughness: toughness as f32,
        distance,
        cargo_scan_range,
    })
}

/// `Reputation::Vibe::GetName(vibe)`: `None` when the vibe has no record.
pub fn vibe_names(world: &mut World, vibe: i32) -> Option<VibeNames> {
    world
        .vibes()
        .0
        .name(vibe)
        .map(|(name1, name2, display_name)| VibeNames {
            name1,
            name2,
            display_name,
        })
}

/// `GetSubTargetName`'s text id: the sub-target's collision group's type
/// name, else its connected part's name; 0 for none.
fn sub_target_ids(e: &game_sim::object::Equipped, sub_target: u16) -> u32 {
    if sub_target == crate::player_target::SUBOBJ_ID_NONE {
        return 0;
    }
    match e.arch_groups.iter().find(|g| g.id == sub_target) {
        Some(g) => collision_group_type_ids(g.group_type),
        None => e
            .equipment
            .traverse(u32::MAX, true)
            .into_iter()
            .filter_map(|s| e.equipment.get(s))
            .find(|q| q.id == sub_target)
            .filter(|q| q.mount.as_ref().is_some_and(|m| m.connected))
            .map_or(0, |q| q.arch.ids_name.cast_unsigned()),
    }
}

/// The view's sub-target brought up to the ship's (`get_sub_target`) after
/// a command changed it: the reference's `HudTarget::Update` reads the
/// player's ship live, and `SpaceSendCommand` sets the sub-target before
/// the frame's interface update. Nothing when the view is of another
/// object than the ship's target.
pub fn refresh_sub_target(world: &mut World, ship: ObjHandle, view: &mut TargetView) {
    let Some(inspect) = world.inspect(ship).and_then(|i| i.ship) else {
        return;
    };
    let Some(target) = inspect.target else {
        return;
    };
    let Some(o) = world.get(target) else {
        return;
    };
    if o.simple.id != view.id {
        return;
    }
    view.sub_target = inspect.sub_target;
    view.sub_target_name = o
        .as_equipped()
        .map_or(0, |e| sub_target_ids(e, inspect.sub_target));
}

/// `HudTradelaneCaption`'s space names: the first and last rings of the
/// lane the ring `ring` is on (following `PrevRing` and `NextRing`), swapped
/// when the player is on the side of the ring's plane its -z axis points to.
fn tradelane_names(
    world: &World,
    ring: ObjHandle,
    player: neuron_core::math::Vector,
) -> Option<(u32, u32)> {
    let o = world.get(ring)?;
    if !o.is(class::SOLAR) {
        return None;
    }
    let m = o.engine.orientation;
    // The ring's -z axis (its orientation times (0, 0, -1)), normalised.
    let axis = neuron_core::math::Vector::new(-m.m[0][2], -m.m[1][2], -m.m[2][2]);
    let inverse = 1.0
        / (f64::from(axis.x) * f64::from(axis.x)
            + f64::from(axis.y) * f64::from(axis.y)
            + f64::from(axis.z) * f64::from(axis.z))
        .sqrt();
    #[allow(clippy::cast_possible_truncation)]
    let (nx, ny) = (
        (f64::from(axis.x) * inverse) as f32,
        (f64::from(axis.y) * inverse) as f32,
    );
    let nz_exact = inverse * f64::from(axis.z);
    #[allow(clippy::cast_possible_truncation)]
    let nz = nz_exact as f32;
    let pos = o.engine.position;
    #[allow(clippy::cast_possible_truncation)]
    let offset = (-(nz_exact * f64::from(pos.z)
        + f64::from(ny) * f64::from(pos.y)
        + f64::from(nx) * f64::from(pos.x))) as f32;
    let side = player.z * nz + player.y * ny + player.x * nx + offset;
    let swap = side > 0.0;
    let solar = |h: ObjHandle| match &world.get(h)?.data {
        KindData::Solar(s) => Some(s.as_ref().clone()),
        _ => None,
    };
    let mut head = solar(ring)?;
    while head.prev_ring != 0 {
        head = solar(world.find(head.prev_ring)?)?;
    }
    let mut tail = solar(ring)?;
    while tail.next_ring != 0 {
        tail = solar(world.find(tail.next_ring)?)?;
    }
    let (first, second) = (head.tradelane_space_name, tail.tradelane_space_name);
    if first == 0 || second == 0 {
        return None;
    }
    Some(if swap {
        (second, first)
    } else {
        (first, second)
    })
}

/// `HudCollisionGroupTypeIds`: the name of a collision group type, 0 for
/// a type the table does not hold.
#[must_use]
pub fn collision_group_type_ids(group_type: u32) -> u32 {
    if group_type == 0 {
        return 0x708;
    }
    if !group_type.is_power_of_two() || group_type > 0x8_0000 {
        return 0;
    }
    0x708 + group_type.trailing_zeros()
}

#[cfg(test)]
mod tests {
    use super::collision_group_type_ids;

    #[test]
    fn the_collision_group_types_name_one_bit_each() {
        assert_eq!(collision_group_type_ids(0), 0x708);
        assert_eq!(collision_group_type_ids(1), 0x708);
        assert_eq!(collision_group_type_ids(2), 0x709);
        assert_eq!(collision_group_type_ids(0x80), 0x70f);
        assert_eq!(collision_group_type_ids(0x8_0000), 0x71b);
        assert_eq!(collision_group_type_ids(3), 0);
        assert_eq!(collision_group_type_ids(0x10_0000), 0);
    }
}
