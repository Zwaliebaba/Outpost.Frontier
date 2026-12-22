//! What the target panel reads of the player's ship's target
//! ([`super::target::TargetView`]), taken from the single-player world: its
//! caption's fields (`HudBuildObjectCaption`'s reads), the visit test, the
//! sub-target count (`RebuildSubTargets`), the rank and the scan range.

use std::collections::BTreeMap;

use game_sim::equip::{EquipKind, types};
use game_sim::object::{KindData, ObjHandle, World, class};

use neuron_core::math::{Transform, Vector, inverse_transform, transform_xform};
use neuron_core::scene::InstanceId;

use super::caption::{CaptionObject, CaptionSystem, VibeNames};
use super::target::TargetView;
use super::target::pick::{PartSphere, PickPart};
use super::target::view_camera::ViewGeometry;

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
    let info = object_info(world, Some(ship), target, system, names, visited)?;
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
    // `HudTarget::Update`'s clear: a ship cloaked to at least 1, else (no
    // object is watch-listed: the client keeps no watch list, D2003) one
    // more than 10 km from the player's ship. The caller keeps both for a
    // target among the client's ships only (`hud::update_flight`, PT78).
    #[allow(clippy::neg_cmp_op_on_partial_ord)]
    let cloaked = o.is(class::SHIP) && eq.is_some_and(|e| !(e.cloak_percent < 1.0));
    let far = {
        let d = |to: f32, from: f32| f64::from(to - from);
        let (dx, dy, dz) = (d(me.x, p.x), d(me.y, p.y), d(me.z, p.z));
        (dx * dx + dz * dz) + dy * dy > f64::from(FAR_TARGET_SQUARED)
    };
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
        cloaked,
        far,
        // The client's objects are the caller's (`hud::update_flight`).
        lost: false,
        geometry: view_geometry(world, ship, target, sub_target),
        info,
    })
}

/// What `NnHelp::ShowObjectInfo` reads of the object `h` (the player's
/// ship `ship`, in `system`): its visit flags (`HudObjectVisitFlags`), its
/// name, its attitude, its hull and shield, a ship's group and its
/// affiliation's infocard, a loot object's contents' infocard, a
/// `CEqObj`'s own infocard and docking base, a ship's pilot
/// (`GetShipPilotName`). The waypoint's line is the HUD's
/// ([`crate::hud::waypoint::entry`]). `None` when the world has no such
/// object.
pub fn object_info(
    world: &mut World,
    ship: Option<ObjHandle>,
    h: ObjHandle,
    system: u32,
    names: &mut SolarNames,
    visited: &BTreeMap<u32, u8>,
) -> Option<crate::neuronet::help::ObjectInfo> {
    use neuron_core::num::trunc_to_i32;
    let vibe = world.get(h)?.as_equipped().map(|e| e.vibe);
    let vibe_infocard = vibe.map_or(0, |v| world.vibes().0.infocard(v).1);
    let affiliation = vibe.map_or(0, |v| match world.vibes().0.affiliation(v, false) {
        (0, g) => g,
        _ => 0,
    });
    // `CShip::get_group_name`, as the target view reads it.
    let group = match world.get(h)?.as_ship().map(|s| s.group_name_id) {
        Some(0) => vibe.map_or(0, |v| match world.vibes().0.affiliation(v, false) {
            (0, g) => world.reputation().get_name(g),
            _ => 0,
        }),
        Some(id) => id,
        None => 0,
    };
    let pilot = vibe
        .filter(|_| world.get(h).is_some_and(|o| o.is(class::SHIP)))
        .and_then(|v| vibe_names(world, v))
        .map(|n| n.display_name);
    let attitude_class = super::contact_list::source::attitude_class(world, h, ship);
    let (ids_names, _) = names.of(world, system);
    let o = world.get(h)?;
    let type_bits = o.simple.type_bits;
    let id = o.simple.id;
    let visit = match &o.data {
        KindData::Solar(s) if o.is(class::SOLAR) => {
            visited.get(&id).copied().unwrap_or(0) | s.visit_value
        }
        _ => 1,
    };
    let ids_name = ids_name_of(world, o, ids_names);
    let percent = |cur: f32, max: f32| trunc_to_i32(f64::from(cur) / f64::from(max) * 100.0);
    let health = type_bits & 0x7f_0000 != 0;
    let hull = health.then(|| percent(o.simple.hit_pts, o.simple.max_hit_pts));
    let eq = o.as_equipped().filter(|_| o.is(class::EQ_OBJ));
    let shield = eq.filter(|_| health).and_then(|e| {
        let (max, cur) = super::shield::sample(id, e);
        (max > 0.0).then(|| percent(cur, max))
    });
    let group = if health && o.is(class::SHIP) {
        group
    } else {
        0
    };
    let affiliation_card = if group == 0 {
        0
    } else {
        world.reputation().get_info_card(affiliation)
    };
    let data = world.data();
    let loot_info = match &o.data {
        KindData::Loot(l) if o.is(class::LOOT) => {
            data.archetypes.equipment.get(&l.contents_arch).map(|c| {
                data.goods
                    .find_by_archetype(l.contents_arch)
                    .map_or(c.root.ids_info, |g| g.ids_info)
                    .cast_unsigned()
            })
        }
        _ => None,
    };
    Some(crate::neuronet::help::ObjectInfo {
        type_bits,
        visit,
        ids_name,
        pilot,
        attitude: (ship.is_some() && type_bits & 0x7f_0100 != 0).then_some(attitude_class),
        hull,
        shield,
        group,
        affiliation_card,
        waypoint: None,
        loot_info,
        vibe_infocard: if eq.is_some() { vibe_infocard } else { 0 },
        docking_base: eq.map_or(0, |e| e.docking_base),
    })
}

/// `kFarTargetSquared`: 10 km, squared.
const FAR_TARGET_SQUARED: f32 = 1.0e8;

/// What the target view's camera and its pick read of the object `target`
/// and the player's ship `ship` ([`ViewGeometry`]).
pub fn view_geometry(
    world: &mut World,
    ship: ObjHandle,
    target: ObjHandle,
    sub_target: u16,
) -> ViewGeometry {
    let ship_transform = world
        .get(ship)
        .filter(|o| o.is(class::SHIP))
        .map(|o| Transform::new(o.engine.orientation, o.engine.position));
    let Some(o) = world.get(target) else {
        return ViewGeometry::default();
    };
    let transform = Transform::new(o.engine.orientation, o.engine.position);
    let root = o.engine.instance;
    let bounds = root.map(|root| instance_bounds(world, target, root, &transform));
    let parts = pick_parts(world, target);
    let hardpoints = hardpoint_positions(world, root);
    let physical_radius = world.physical_radius_r(target).0;
    let sub_target_center = world.sub_obj_center_of_mass(target, sub_target);
    let (groups, equipment) = part_colours(world, target);
    ViewGeometry {
        transform,
        ship_transform,
        bounds,
        parts,
        physical_radius,
        hardpoints,
        sub_target_center,
        wires: None,
        groups,
        equipment,
    }
}

/// What `ColourViewParts` reads of a `CEqObj`: each collision group with a
/// root instance (its root's part name CRC and relative health) and each
/// mounted item of mask 0x1fe0 with a root instance (its relative health,
/// and for a gun without `auto_turret` whether it is active).
fn part_colours(
    world: &World,
    target: ObjHandle,
) -> (
    Vec<super::target::part_cache::GroupColour>,
    Vec<super::target::part_cache::EquipColour>,
) {
    use super::target::part_cache::{EquipColour, GroupColour};
    let Some(e) = world
        .get(target)
        .filter(|o| o.is(class::EQ_OBJ))
        .and_then(|o| o.as_equipped())
    else {
        return (Vec::new(), Vec::new());
    };
    #[allow(clippy::cast_possible_truncation)]
    let groups = e
        .arch_groups
        .iter()
        .filter_map(|g| {
            let root = g.root_instance?;
            Some(GroupColour {
                sub_id: g.id,
                part_crc: world.scene().instance_name(Some(root)).1,
                health: g.relative_health() as f32,
            })
        })
        .collect();
    let mut equipment = Vec::new();
    for slot in e.equipment.traverse(0x1fe0, false) {
        let Some(q) = e.equipment.get(slot) else {
            continue;
        };
        let root = q
            .attached
            .as_ref()
            .and_then(|a| a.attachment.as_ref())
            .and_then(game_sim::equip::Attachment::root_instance);
        if root.is_none() {
            continue;
        }
        let gun_active = match &q.kind {
            EquipKind::Gun(g) if !g.auto_turret => Some(q.is_active()),
            _ => None,
        };
        #[allow(clippy::cast_possible_truncation)]
        equipment.push(EquipColour {
            sub_id: q.id,
            health: q.relative_health() as f32,
            gun_active,
        });
    }
    (groups, equipment)
}

/// The scan sweep's hardpoints (`HudTarget::Slot16`'s `HardpointNames`,
/// placed by `NextHardpointScreenPos`): the names of the root instance's
/// archetype, then of every instance of its subtree (depth first), each
/// found from the root (`FindHardpoint_OS`) and its position put through
/// its instance's transform; `None` for a name that is not found.
fn hardpoint_positions(world: &World, root: Option<InstanceId>) -> Vec<Option<Vector>> {
    let Some(root) = root else {
        return Vec::new();
    };
    let scene = world.scene();
    let Some(hardpoints) = scene.component::<neuron_core::scene::Hardpoints>() else {
        return Vec::new();
    };
    let mut instances = vec![root];
    let mut cursor = None;
    while let Some(i) = scene.related_instance(Some(root), 0, cursor) {
        instances.push(i);
        cursor = Some(i);
    }
    let mut names: Vec<Vec<u8>> = Vec::new();
    for i in instances {
        if let Some(arch) = scene.instance_archetype(i) {
            names.extend(hardpoints.names(arch).map(<[u8]>::to_vec));
        }
    }
    names
        .iter()
        .map(|name| {
            let (at, data) = world.find_hardpoint(Some(root), name)?;
            Some(transform_xform(
                &scene.instance_transform(Some(at)),
                data.position(),
            ))
        })
        .collect()
}

/// `FHudInstanceBounds(root, xform, false)` with `GetCenter` and
/// `SetViewObject`'s radius: the box in the object's space (`xform`) round
/// the root instance's subtree sphere and, recursively, every child's that
/// is not a shield part (a shield part's children are left out with it);
/// answers the box's centre and half its wider span of x and z.
fn instance_bounds(
    world: &mut World,
    object: ObjHandle,
    root: InstanceId,
    xform: &Transform,
) -> (Vector, f32) {
    fn e(v: f32) -> f64 {
        f64::from(v)
    }
    #[allow(clippy::cast_possible_truncation)]
    fn r(v: f64) -> f32 {
        v as f32
    }
    // `GetPartSphere`: the subtree sphere's centre through the instance's
    // transform.
    fn part_sphere(world: &mut World, instance: InstanceId) -> (f32, Vector) {
        let (radius, center) = world.instance_extent(Some(instance), 0);
        let t = world.scene().instance_transform(Some(instance));
        (radius, transform_xform(&t, center))
    }
    fn expand(
        world: &mut World,
        object: ObjHandle,
        instance: InstanceId,
        xform: &Transform,
        min: &mut [f32; 3],
        max: &mut [f32; 3],
    ) {
        let mut child = world.scene().related_instance(Some(instance), 1, None);
        while let Some(at) = child {
            let shield = world
                .get(object)
                .is_some_and(|o| o.is_shield_part(o.inst_to_part(Some(at))));
            if !shield {
                let (radius, center) = part_sphere(world, at);
                let local = inverse_transform(xform, center).to_words();
                for a in 0..3 {
                    let low = r(e(local[a]) - e(radius));
                    if low < min[a] {
                        min[a] = low;
                    }
                    let high = r(e(local[a]) + e(radius));
                    if high > max[a] {
                        max[a] = high;
                    }
                }
                expand(world, object, at, xform, min, max);
            }
            child = world.scene().related_instance(Some(instance), 1, Some(at));
        }
    }
    let (radius, center) = part_sphere(world, root);
    let local = inverse_transform(xform, center).to_words();
    let mut min: [f32; 3] = core::array::from_fn(|a| r(e(local[a]) - e(radius)));
    let mut max: [f32; 3] = core::array::from_fn(|a| r(e(local[a]) + e(radius)));
    expand(world, object, root, xform, &mut min, &mut max);
    let centre = Vector::new(
        r((e(min[0]) + e(max[0])) * 0.5),
        r((e(min[1]) + e(max[1])) * 0.5),
        r((e(min[2]) + e(max[2])) * 0.5),
    );
    let span_x = r(e(max[0]) - e(min[0]));
    let span_z = r(e(max[2]) - e(min[2]));
    let span = if span_x > span_z { span_x } else { span_z };
    (centre, r(e(span) * 0.5))
}

/// The spheres of the subtree at `instance` in `FHudSpherePick::Test`'s
/// order: each child's subtree first, then the instance's own sphere
/// (`GetInstanceExtent(instance, 1)`) with its transform.
fn subtree_spheres(world: &World, instance: Option<InstanceId>, out: &mut Vec<PartSphere>) {
    let scene = world.scene();
    let mut child = scene.related_instance(instance, 1, None);
    while let Some(at) = child {
        subtree_spheres(world, Some(at), out);
        child = scene.related_instance(instance, 1, Some(at));
    }
    let (radius, center) = scene
        .instance_own_extent(instance)
        .unwrap_or((-1.0, Vector::ZERO));
    out.push(PartSphere {
        radius,
        center,
        transform: scene.instance_transform(instance),
    });
}

/// `PickSubTarget`'s parts of a `CEqObj`: the connected attached equipment
/// (mask 0x1ee0, in the traversal's order) with its `ids_name` and count
/// (a launcher's ammunition, else 1), then the collision groups with a
/// root instance and their type's name.
fn pick_parts(world: &World, target: ObjHandle) -> Vec<PickPart> {
    let Some(o) = world.get(target).filter(|o| o.is(class::EQ_OBJ)) else {
        return Vec::new();
    };
    let Some(e) = o.as_equipped() else {
        return Vec::new();
    };
    let mut parts = Vec::new();
    for slot in e.equipment.traverse(0x1ee0, false) {
        let Some(q) = e.equipment.get(slot) else {
            continue;
        };
        if !q.is_connected() {
            continue;
        }
        let root = q
            .attached
            .as_ref()
            .and_then(|a| a.attachment.as_ref())
            .and_then(game_sim::equip::Attachment::root_instance);
        let mut spheres = Vec::new();
        subtree_spheres(world, root, &mut spheres);
        parts.push(PickPart {
            sub_id: q.id,
            ids: q.arch.ids_name.cast_unsigned(),
            count: world.launcher_ammo_count(target, q.id).unwrap_or(1),
            spheres,
        });
    }
    for g in &e.arch_groups {
        let Some(root) = g.root_instance else {
            continue;
        };
        let mut spheres = Vec::new();
        subtree_spheres(world, Some(root), &mut spheres);
        parts.push(PickPart {
            sub_id: g.id,
            ids: collision_group_type_ids(g.group_type),
            count: 1,
            spheres,
        });
    }
    parts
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
