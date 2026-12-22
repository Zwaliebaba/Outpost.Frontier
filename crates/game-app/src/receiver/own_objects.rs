//! The multiplayer client's own objects (`client_iclient_space.cpp`,
//! `MultiplayerCreateSolar` and `MultiplayerCreateShip`): in single player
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
use game_sim::object::ObjHandle;
use game_sim::object::World;
use game_sim::object::world::{ShipSpawn, SolarSpawn};
use game_sim::protocol::expand_orientation;
use game_sim::protocol::fmtstr::FmtStr;
use game_sim::protocol::records::{CreateEquip, CreateHardpoint, CreateObject};
use game_sim::protocol::to_client::{CreateShip, CreateSolar};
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
    world.spawn_solar(system, &spawn).ok()
}
