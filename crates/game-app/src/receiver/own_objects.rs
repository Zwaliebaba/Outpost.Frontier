//! The multiplayer client's own objects (`client_iclient_space.cpp`,
//! `MultiplayerCreateSolar`, `MultiplayerCreateShip` and the multiplayer
//! arms of the containers' and munitions' creates): in single player
//! the client finds the server's object in the world they share; on a
//! remote server it makes one of its own from the create packet, in its
//! world.
//!
//! The packet's expansions are the decoder's (`RpcServerCreateObjectDecode`,
//! `RpcServerCreateObjectRead`); the vibe it brings is stored first
//! (`RemoteServer`'s receive cases 0x04 and 0x42).

use game_sim::data::costume::Costume;
use game_sim::data::equip_desc::EquipDesc;
use game_sim::equip::SubObjId;
use game_sim::object::world::{LootSpawn, ProjectileSpawn, ShipSpawn, SolarSpawn};
use game_sim::object::{ObjHandle, ObjectKind, World};
use game_sim::protocol::expand_orientation;
use game_sim::protocol::fmtstr::FmtStr;
use game_sim::protocol::records::{CreateEquip, CreateHardpoint, CreateObject, EquipRecord};
use game_sim::protocol::to_client::{
    CreateCounter, CreateGuided, CreateMine, CreateShip, CreateSolar, LootRecord, ObjectCargoUpdate,
};
use neuron_core::math::{Matrix, Quaternion, Vector, quaternion_to_matrix};
use neuron_core::net::wire::quantise::{expand_fraction, expand_hull, expand_unit};

/// The orientation bytes as a matrix (`QuaternionToMatrix`).
fn orientation(bytes: [u8; 4]) -> Matrix {
    let [w, x, y, z] = expand_orientation(bytes);
    quaternion_to_matrix(&Quaternion { w, x, y, z })
}

/// The packet's equipment (`BuildCreateEquipment` over the read records);
/// a record without a hardpoint is internal.
fn equipment(world: &mut World, records: &[CreateEquip]) -> Vec<EquipDesc> {
    records
        .iter()
        .map(|r| {
            let mut item = EquipDesc::new(world.strings());
            item.arch_id = world.data().archetypes.small_to_large(r.archetype);
            item.count = r.count;
            item.id = r.id;
            item.equipped = u8::from(r.equipped);
            item.health = r.health.map_or(1.0, expand_fraction);
            let name = match &r.hardpoint {
                CreateHardpoint::None => None,
                CreateHardpoint::Code(code) => {
                    CreateHardpoint::code_name(*code).map(|n| n.as_bytes().to_vec())
                }
                CreateHardpoint::Text(text) => {
                    let end = text.iter().position(|&b| b == 0).unwrap_or(text.len());
                    Some(text[..end].to_vec())
                }
            };
            if let Some(name) = name {
                item.hardpoint = world.strings_mut().alloc(&name, false);
            }
            item
        })
        .collect()
}

/// `EquipDesc`s of the records of a cargo list (`EquipDescVector`).
pub(crate) fn descriptions(world: &mut World, records: &[EquipRecord]) -> Vec<EquipDesc> {
    records
        .iter()
        .map(|r| {
            let mut item = EquipDesc::new(world.strings());
            item.arch_id = r.arch_id;
            item.count = r.count;
            item.id = r.id;
            item.equipped = r.equipped;
            item.health = r.health;
            item.mission = super::player_equipment::is_mission(r);
            let end = r.hardpoint.iter().position(|&b| b == 0);
            let name = &r.hardpoint[..end.unwrap_or(r.hardpoint.len())];
            if !name.is_empty() {
                item.hardpoint = world.strings_mut().alloc(name, false);
            }
            item
        })
        .collect()
}

/// The one item of a cargo update, in the bay.
pub(super) fn cargo_item(world: &World, m: &ObjectCargoUpdate) -> EquipDesc {
    let mut item = EquipDesc::new(world.strings());
    item.arch_id = m.arch_id;
    item.count = i32::from(m.count);
    item.id = m.equip_id;
    item.equipped = 0;
    item.health = m.status;
    item.mission = m.mission != 0;
    item
}

/// The packet's costume; the hands never travel.
fn costume(object: &CreateObject) -> Costume {
    Costume {
        part_ids: [object.costume.head, object.costume.body, 0, 0],
        accessory_ids: object.costume.accessories.clone(),
    }
}

/// The packet's collision groups.
fn collision_groups(object: &CreateObject) -> Vec<(SubObjId, f32)> {
    let groups = object.collision_groups.iter();
    groups
        .map(|g| (SubObjId::from(g.id), expand_fraction(g.health)))
        .collect()
}

/// The hit points of the hull byte, as the create parameters take them.
#[allow(clippy::cast_precision_loss)]
fn hit_pts(world: &World, object: &CreateObject, archetype: u32) -> f32 {
    expand_hull(object.hull, world.data().archetypes.max_hit_pts(archetype)) as f32
}

/// `EnsureExists`, `SetName`, `SetAffiliation(.., false)` and
/// `SetAttitudeTowardsPlayer` of the object's vibe.
fn store_vibe(
    world: &mut World,
    vibe: u32,
    names: &(Vec<u8>, Vec<u8>),
    display_name: Option<&[u16]>,
    (affiliation, attitude): (u32, u8),
) {
    let name = |bytes: &[u8]| FmtStr::unflatten(bytes).map(|(f, _)| f).unwrap_or_default();
    let (name1, name2) = (name(&names.0), name(&names.1));
    let key = vibe.cast_signed();
    let (vibes, rep) = world.vibes();
    vibes.ensure_exists(key);
    vibes.set_name(key, &name1, &name2, display_name);
    vibes.set_affiliation(key, affiliation, false, rep);
    vibes.set_attitude_towards_player(key, expand_unit(attitude));
}

/// `MultiplayerCreateShip`: the ship of the packet made in `system`.
pub(super) fn create_ship(world: &mut World, system: u32, m: &CreateShip) -> Option<ObjHandle> {
    let object = &m.object;
    let display = m.owner.as_ref().map(|o| o.display_name.as_slice());
    let relation = (m.affiliation, m.attitude);
    store_vibe(world, object.vibe_group_id, &m.names, display, relation);
    let archetype = world.data().archetypes.small_to_large(object.archetype);
    let mut spawn = ShipSpawn::new(
        archetype,
        0,
        Vector::from_words(object.position),
        orientation(object.orientation),
    );
    spawn.velocity = Vector::from_words(m.velocity);
    spawn.owner_player = m.owner.as_ref().map_or(0, |o| u32::from(o.player));
    spawn.hit_pts = hit_pts(world, object, archetype);
    spawn.id = Some(object.obj_id);
    spawn.equipment = equipment(world, &object.equipment);
    spawn.vibe = object.vibe_group_id.cast_signed();
    spawn.costume = costume(object);
    spawn.voice = object.voice_id;
    spawn.docking_base = object.docking_base_id;
    spawn.group_name_id = u32::from(m.field_c0);
    spawn.using_tradelane = m.using_tradelane;
    spawn.rank = u32::from(m.reputation_rank);
    spawn.collision_groups = Some(collision_groups(object));
    let h = world.spawn_ship(system, &spawn).ok()?;
    // The player group the ship belongs to (`CShip::GroupId`).
    if let Some(ship) = world.get_mut(h).and_then(|o| o.as_ship_mut()) {
        ship.group_id = m.owner.as_ref().map_or(0, |o| u32::from(o.field_c4));
    }
    // `PhySys::RCBegin`: the ship follows the server's samples.
    let [w, x, y, z] = expand_orientation(object.orientation);
    let start = Quaternion { w, x, y, z };
    world.rc_begin(h, spawn.position, spawn.velocity, start, Vector::ZERO);
    Some(h)
}

/// `MultiplayerCreateSolar`: the solar of the packet made in `system`.
pub(super) fn create_solar(world: &mut World, system: u32, m: &CreateSolar) -> Option<ObjHandle> {
    let object = &m.object;
    let relation = (m.affiliation, m.attitude);
    store_vibe(world, object.vibe_group_id, &m.names, None, relation);
    let archetype = world.data().archetypes.small_to_large(object.archetype);
    let items = equipment(world, &object.equipment);
    let spawn = SolarSpawn {
        archetype,
        nickname: object.obj_id,
        position: Vector::from_words(object.position),
        orientation: orientation(object.orientation),
        destructible: m.field_9c != 0,
        base: object.docking_base_id,
        dock_with: object.docking_base_id,
        voice: object.voice_id,
        costume: costume(object),
        vibe: object.vibe_group_id.cast_signed(),
        hit_pts: hit_pts(world, object, archetype),
        dynamic: true,
        equipment: items,
        collision_groups: Some(collision_groups(object)),
        ..SolarSpawn::default()
    };
    let h = world.spawn_solar(system, &spawn).ok()?;
    // `ClientObjDb_RegisterGameobj` adds it to the solars' set.
    if world
        .get(h)
        .is_some_and(|o| o.simple.type_bits & 0xfdff != 0)
    {
        world.add_to_solar_partition(system, h);
    }
    Some(h)
}

/// A packet's orientation floats (`w`, `x`, `y`, `z`).
fn quaternion([w, x, y, z]: [f32; 4]) -> Quaternion {
    Quaternion { w, x, y, z }
}

/// `SendServerCreateLoot`'s multiplayer arm for one record: the container
/// made, following the server's samples. The packet's velocity and
/// orientation travel in single player only, so it starts at rest.
pub(super) fn create_loot(
    world: &mut World,
    system: u32,
    owner: u32,
    r: &LootRecord,
) -> Option<ObjHandle> {
    let archetypes = &world.data().archetypes;
    let start = quaternion(r.orientation);
    let spawn = LootSpawn {
        archetype: archetypes.small_to_large(r.container),
        contents: archetypes.small_to_large(r.contents),
        units: u32::from(r.units),
        contents_hit_pts: r.contents_hit_points,
        owner,
        position: Vector::from_words(r.position),
        velocity: Vector::from_words(r.velocity),
        id: Some(r.loot_id),
        hit_pts: r.hit_points,
        orientation: quaternion_to_matrix(&start),
        name_id: r.name_override.cast_signed(),
        temporary: r.temporary != 0,
        can_ai_tractor: true,
        ..LootSpawn::default()
    };
    let h = world.spawn_loot(system, &spawn).ok()?;
    world.rc_begin(h, spawn.position, spawn.velocity, start, Vector::ZERO);
    Some(h)
}

/// A dropped munition (`CreateDroppedProjectile`'s multiplayer arm):
/// `make` makes it, and it follows the server's samples.
fn create_dropped(
    world: &mut World,
    spawn: &ProjectileSpawn,
    start: [f32; 4],
    make: impl FnOnce(&mut World, &ProjectileSpawn) -> Option<ObjHandle>,
) -> Option<ObjHandle> {
    let h = make(world, spawn)?;
    world.rc_begin(
        h,
        spawn.position,
        spawn.velocity,
        quaternion(start),
        spawn.angular_velocity,
    );
    Some(h)
}

/// `SendServerCreateMine`'s multiplayer arm.
pub(super) fn create_mine(world: &mut World, system: u32, m: &CreateMine) -> Option<ObjHandle> {
    let spawn = ProjectileSpawn {
        archetype: world.data().archetypes.small_to_large(m.archetype),
        owner: m.owner_id,
        position: Vector::from_words(m.position),
        orientation: quaternion_to_matrix(&quaternion(m.orientation)),
        velocity: Vector::from_words(m.velocity),
        target: None,
        angular_velocity: Vector::from_words(m.field_38),
    };
    create_dropped(world, &spawn, m.orientation, |w, s| {
        w.client_mine(system, s, m.obj_id).ok()
    })
}

/// `SendServerCreateCounter`'s multiplayer arm.
pub(super) fn create_counter(
    world: &mut World,
    system: u32,
    m: &CreateCounter,
) -> Option<ObjHandle> {
    let spawn = ProjectileSpawn {
        archetype: m.archetype,
        owner: m.owner_id,
        position: Vector::from_words(m.position),
        orientation: quaternion_to_matrix(&quaternion(m.orientation)),
        velocity: Vector::from_words(m.velocity),
        target: None,
        angular_velocity: Vector::from_words(m.field_3c),
    };
    create_dropped(world, &spawn, m.orientation, |w, s| {
        w.client_counter_measure(system, s, m.obj_id).ok()
    })
}

/// `SendServerCreateGuided`'s multiplayer arm: the missile at rest, its
/// target the client's own object `target`.
pub(super) fn create_guided(
    world: &mut World,
    system: u32,
    m: &CreateGuided,
    target: Option<ObjHandle>,
) -> Option<ObjHandle> {
    let start = expand_orientation(m.orientation);
    let spawn = ProjectileSpawn {
        archetype: world.data().archetypes.small_to_large(m.archetype),
        owner: m.owner_id,
        position: Vector::from_words(m.position),
        orientation: orientation(m.orientation),
        velocity: Vector::ZERO,
        target: target.map(|h| (h, m.target_sub_obj_id)),
        angular_velocity: Vector::ZERO,
    };
    create_dropped(world, &spawn, start, |w, s| {
        w.client_guided(system, s, m.obj_id).ok()
    })
}

/// `SendServerCreateSolar`'s end outside single player: a solar whose
/// sphere reaches the player's puts the player's ship clear of it, above or
/// below its centre, keeping the ship's orientation.
pub(super) fn lift_player_clear(world: &mut World, solar: ObjHandle, player: ObjHandle) {
    let (solar_radius, centre) = world.physical_radius_r(solar);
    let (player_radius, at) = world.physical_radius_r(player);
    let wide = f64::from;
    let dx = wide(centre.x) - wide(at.x);
    let dy = wide(centre.y) - wide(at.y);
    let dz = wide(centre.z) - wide(at.z);
    let reach = wide(player_radius) + wide(solar_radius);
    let overlap = reach * reach > dz * dz + dy * dy + dx * dx;
    if !overlap {
        return;
    }
    #[allow(clippy::cast_possible_truncation)]
    let y = if centre.y < at.y {
        (wide(centre.y) + wide(player_radius) + wide(solar_radius)) as f32
    } else {
        (wide(centre.y) - wide(reach as f32)) as f32
    };
    let Some(o) = world.get(player) else {
        return;
    };
    if o.kind != ObjectKind::Ship {
        return;
    }
    let orientation = o.engine.orientation;
    world.beam_object(player, Vector::new(centre.x, y, centre.z), orientation);
}
