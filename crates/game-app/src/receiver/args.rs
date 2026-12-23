//! The IClient log's argument recorders for the slots the receiver handles
//! (`oracle_iclient_args.cpp`): each writes what the C++ proxy writes for
//! the argument the slot receives, rebuilt from the message that carried it.
//!
//! A plain struct goes as the hex of its `sizeof` bytes (`ORACLE_HEX_ARG`),
//! so its recorder lays the fields out as the C++ struct does
//! (`rpc_iclient_args.h`, `common_server_types.h`); bytes the sender never
//! sets are written as zeros where rpclocal zeroes them.

use game_sim::protocol::common::{
    ActivateCruise, ActivateEquip, ActivateThrusters, FireWeapon, GoTradeLane, JettisonCargo,
    SetTarget, TractorObjects,
};
use game_sim::protocol::records::{DamageList, EquipRecord};
use game_sim::protocol::to_client::{
    ActivateObject, BurnFuse, CharSelectVerified, CreateCounter, CreateGuided, CreateMine,
    DestroyObject, ExplodeAsteroidMine, ItemTractored, Launch, RequestSpaceScript, SetCamera,
    SetMissionObjectives, SetReputation, SystemSwitchIn, SystemSwitchOut, UseItem,
};

use crate::oracle::json::OracleJson;

/// `kRequestSpaceScriptNameSize`: the name field of
/// `FServerRequestSpaceScriptInfo`.
pub const SPACE_SCRIPT_NAME_SIZE: usize = 0x104;

/// `FServerCharSelectVerifiedInfo` (0x10 bytes): the vibe, the unused dword
/// (zero from rpclocal's receiver) and the server time.
#[must_use]
pub fn char_select_verified(info: &CharSelectVerified) -> Vec<u8> {
    let mut out = Vec::with_capacity(0x10);
    out.extend_from_slice(&info.rep_instance.to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&info.time.to_le_bytes());
    out
}

/// `FServerLaunchInfo` (0x28 bytes): the ship, the launch object, the
/// launch point, the orientation `w, x, y, z` and the position.
#[must_use]
pub fn launch(info: &Launch) -> Vec<u8> {
    let mut out = Vec::with_capacity(0x28);
    for word in [info.field_00, info.field_04, info.field_08] {
        out.extend_from_slice(&word.to_le_bytes());
    }
    for value in info.orientation.iter().chain(&info.position) {
        out.extend_from_slice(&value.to_le_bytes());
    }
    out
}

/// `XActivateEquip` (8 bytes): the object, the equipment id, the active
/// byte and one byte of padding, which rpclocal's receiver zeroes.
#[must_use]
pub fn activate_equip(info: &ActivateEquip) -> Vec<u8> {
    let mut out = Vec::with_capacity(8);
    out.extend_from_slice(&info.object_id.to_le_bytes());
    out.extend_from_slice(&info.equip_id.to_le_bytes());
    out.push(info.active);
    out.push(0);
    out
}

/// `XSetTarget` (0x10 bytes): the object, its sub-object and a padding
/// word, the target and its sub-object and a padding word; rpclocal's
/// receiver zeroes both paddings.
#[must_use]
pub fn set_target(info: &SetTarget) -> Vec<u8> {
    let mut out = Vec::with_capacity(0x10);
    out.extend_from_slice(&info.object_id.to_le_bytes());
    out.extend_from_slice(&info.sub_obj_id.to_le_bytes());
    out.extend_from_slice(&[0; 2]);
    out.extend_from_slice(&info.target_id.to_le_bytes());
    out.extend_from_slice(&info.target_sub_obj_id.to_le_bytes());
    out.extend_from_slice(&[0; 2]);
    out
}

/// `XJettisonCargo` (0xc bytes): the ship, the item and two bytes of
/// padding, the count.
pub fn jettison_cargo(info: &JettisonCargo) -> Vec<u8> {
    let mut out = Vec::with_capacity(0xc);
    out.extend_from_slice(&info.object_id.to_le_bytes());
    out.extend_from_slice(&info.item_id.to_le_bytes());
    out.extend_from_slice(&[0; 2]);
    out.extend_from_slice(&info.count.to_le_bytes());
    out
}

/// `XGoTradelane` (0x10 bytes): the ship, the two rings, the byte
/// (`Field_0x0c`, made a bool) and three bytes of padding, which rpclocal's
/// receiver zeroes (`DeliverGoTradelane`).
#[must_use]
pub fn go_trade_lane(info: &GoTradeLane) -> Vec<u8> {
    let mut out = Vec::with_capacity(0x10);
    for word in [info.object_id, info.tradelane_ring1, info.tradelane_ring2] {
        out.extend_from_slice(&word.to_le_bytes());
    }
    out.push(u8::from(info.field_0c != 0));
    out.extend_from_slice(&[0; 3]);
    out
}

/// `FPayloadServerActivateObject` (0x0c bytes): the object, the activate
/// byte and three bytes of padding (zeroed by `DeliverActivateObject`),
/// the state index.
#[must_use]
pub fn activate_object(info: &ActivateObject) -> Vec<u8> {
    let mut out = Vec::with_capacity(0x0c);
    out.extend_from_slice(&info.object_id.to_le_bytes());
    out.push(info.activate);
    out.extend_from_slice(&[0; 3]);
    out.extend_from_slice(&info.field_08.to_le_bytes());
    out
}

/// `FPayloadServerItemTractored` (0x0c bytes): the loot, the tractoring
/// ship, the tractor's equipment id and the units taken.
#[must_use]
pub fn item_tractored(info: &ItemTractored) -> Vec<u8> {
    let mut out = Vec::with_capacity(0x0c);
    out.extend_from_slice(&info.loot_id.to_le_bytes());
    out.extend_from_slice(&info.ship_id.to_le_bytes());
    out.extend_from_slice(&info.tractor_id.to_le_bytes());
    out.extend_from_slice(&info.units.to_le_bytes());
    out
}

/// `FPayloadServerUseItem` (8 bytes): the object, the equipment id and the
/// count.
#[must_use]
pub fn use_item(info: &UseItem) -> Vec<u8> {
    let mut out = Vec::with_capacity(8);
    out.extend_from_slice(&info.object_id.to_le_bytes());
    out.extend_from_slice(&info.equip_id.to_le_bytes());
    out.extend_from_slice(&info.count.to_le_bytes());
    out
}

/// `OracleArg(XTractorObjects)`: the ship, the tractor's equipment id and
/// the target ids.
pub fn tractor_objects(j: &mut OracleJson, name: &str, info: &TractorObjects) {
    j.begin_object(name)
        .uint("ObjectId", info.object_id)
        .uint("TractorEquipId", u32::from(info.tractor_equip_id))
        .begin_array("TargetIds");
    for &id in &info.target_ids {
        j.item_uint(id);
    }
    j.end_array().end_object();
}

/// `FServerRequestSpaceScriptInfo` (0x118 bytes): the object, the name in
/// its 0x104 bytes (zeroed past the terminator, as rpclocal's receiver
/// leaves them), the position and the mode (`Field_0x114`).
#[must_use]
pub fn request_space_script(info: &RequestSpaceScript) -> Vec<u8> {
    let mut out = Vec::with_capacity(0x118);
    out.extend_from_slice(&info.field_00.to_le_bytes());
    let mut name = [0u8; SPACE_SCRIPT_NAME_SIZE];
    for (out, &byte) in name
        .iter_mut()
        .zip(info.name.iter().take_while(|&&b| b != 0))
    {
        *out = byte;
    }
    out.extend_from_slice(&name);
    for word in info.position {
        out.extend_from_slice(&word.to_le_bytes());
    }
    out.extend_from_slice(&info.priority().to_le_bytes());
    out
}

/// `FPayloadServerSetCamera`'s 0x24 bytes: the position, the orientation
/// (`W`, `X`, `Y`, `Z`), the field of view and the aspect.
pub fn set_camera(info: &SetCamera) -> Vec<u8> {
    info.position
        .iter()
        .chain(&info.orientation)
        .chain([&info.fov, &info.aspect])
        .flat_map(|v| v.to_le_bytes())
        .collect()
}

/// `OracleArg(FServerSetReputationInfo)`: the vibe, the attitude (single
/// player sends none; the multiplayer form's), the affiliation as
/// `Field_0x08`, `Field_0x0c` (no sender sets it), the relations (null when
/// there are none), the two names as present and the display name.
pub fn set_reputation(j: &mut OracleJson, name: &str, info: &SetReputation) {
    j.begin_object(name)
        .int("VibeHandle", i32::from_ne_bytes(info.target.to_ne_bytes()))
        .float("Attitude", info.attitude)
        .uint("Field_0x08", info.affiliation)
        .uint("Field_0x0c", 0)
        .uint(
            "RelationCount",
            u32::try_from(info.relations.len()).unwrap_or(u32::MAX),
        );
    if info.relations.is_empty() {
        j.null("Relations");
    } else {
        j.begin_array("Relations");
        for relation in &info.relations {
            j.begin_array_item()
                .item_uint(relation.group_id)
                .item_float(relation.feeling)
                .end_array();
        }
        j.end_array();
    }
    j.str("NameA", "present")
        .str("NameB", "present")
        .wstr("DisplayName", &info.display_name)
        .end_object();
}

/// `OracleArg(FServerSetMissionObjectivesInfo)`: the mission, the count,
/// the objectives' states (null for none), the two texts as present and
/// the state as `Field_0x3c`.
pub fn set_mission_objectives(j: &mut OracleJson, name: &str, info: &SetMissionObjectives) {
    j.begin_object(name).uint("Field_0x00", info.field_00).uint(
        "Count",
        u32::try_from(info.objectives.len()).unwrap_or(u32::MAX),
    );
    if info.objectives.is_empty() {
        j.null("States");
    } else {
        j.begin_array("States");
        for objective in &info.objectives {
            j.item_uint(u32::from(objective.state));
        }
        j.end_array();
    }
    j.str("TextA", "present")
        .str("TextB", "present")
        .uint("Field_0x3c", info.state)
        .end_object();
}

/// `OracleArg(EquipDescVector)` for a list rpclocal's receiver rebuilt
/// (`RpcEquipVectorFromHandle`): each record onto a default `EquipDesc`
/// (`Cached` 0, `bMission` false, `Owner` 0), its hardpoint `BAY` when the
/// record has none (`make_internal`).
pub fn equip_desc_vector(j: &mut OracleJson, name: &str, records: &[EquipRecord]) {
    j.begin_array(name);
    for r in records {
        j.begin_object_item();
        equip_desc_fields(j, r, false);
    }
    j.end_array();
}

/// `OracleArg(EquipDesc)`: one record as the named object, with its
/// mission flag.
pub fn equip_desc(j: &mut OracleJson, name: &str, r: &EquipRecord, mission: bool) {
    j.begin_object(name);
    equip_desc_fields(j, r, mission);
}

/// An `EquipDesc`'s fields and the object's end; the cargo bay for an
/// empty hardpoint.
fn equip_desc_fields(j: &mut OracleJson, r: &EquipRecord, mission: bool) {
    let hardpoint: &[u8] = if r.hardpoint.is_empty() {
        b"BAY"
    } else {
        &r.hardpoint
    };
    j.uint("Cached", 0)
        .uint("Id", u32::from(r.id))
        .uint("ArchId", r.arch_id)
        .str_bytes("Hardpoint", hardpoint)
        .uint("bEquipped", u32::from(r.equipped))
        .float("Health", r.health)
        .int("Count", r.count)
        .bool("bMission", mission)
        .uint("Owner", 0)
        .end_object();
}

/// `XActivateCruise` (8 bytes): the object, the active byte, the second
/// byte (`Field_0x05`) and two zero padding bytes.
#[must_use]
pub fn activate_cruise(info: &ActivateCruise) -> Vec<u8> {
    let mut out = Vec::with_capacity(8);
    out.extend_from_slice(&info.object_id.to_le_bytes());
    out.push(info.active);
    out.push(info.field_05);
    out.extend_from_slice(&[0; 2]);
    out
}

/// `XActivateThrusters` (8 bytes): the object, the active byte and three
/// bytes of padding, which the oracle zeroes (`Pad_0x05`).
#[must_use]
pub fn activate_thrusters(info: &ActivateThrusters) -> Vec<u8> {
    let mut out = Vec::with_capacity(8);
    out.extend_from_slice(&info.object_id.to_le_bytes());
    out.push(info.active);
    out.extend_from_slice(&[0; 3]);
    out
}

/// `FServerDestroyObjectInfo` (8 bytes): the object, the destroy type's
/// byte and three zero padding bytes.
#[must_use]
pub fn destroy_object(info: &DestroyObject) -> Vec<u8> {
    let mut out = Vec::with_capacity(8);
    out.extend_from_slice(&info.object_id.to_le_bytes());
    out.push(info.field_04);
    out.extend_from_slice(&[0; 3]);
    out
}

/// `FServerBurnFuseInfo` (0x1c bytes): the source, the object, the fuse,
/// the sub-object and a zero padding word, the start time, the lifetime,
/// the lit byte and three zero padding bytes.
#[must_use]
pub fn burn_fuse(info: &BurnFuse) -> Vec<u8> {
    let mut out = Vec::with_capacity(0x1c);
    out.extend_from_slice(&info.source_id.to_le_bytes());
    out.extend_from_slice(&info.object_id.to_le_bytes());
    out.extend_from_slice(&info.fuse_id.to_le_bytes());
    out.extend_from_slice(&info.sub_obj_id.to_le_bytes());
    out.extend_from_slice(&[0; 2]);
    out.extend_from_slice(&info.at_t.to_le_bytes());
    out.extend_from_slice(&info.lifetime.to_le_bytes());
    out.push(info.lit);
    out.extend_from_slice(&[0; 3]);
    out
}

/// `XFireWeaponInfo`: the object, the target position and the hardpoints.
pub fn fire_weapon(j: &mut OracleJson, name: &str, info: &FireWeapon) {
    j.begin_object(name).uint("ObjectId", info.object_id);
    j.float_array("TargetPos", &info.target.map(|c| c.value()));
    j.begin_array("Hardpoints");
    for &h in &info.hardpoints {
        j.item_uint(u32::from(h));
    }
    j.end_array().end_object();
}

/// `DamageList` as rpclocal's receiver rebuilds it: the entries' count,
/// the destroyed flag, the cause, the inflictor, the inflictor's owner (its
/// player in single player; not on the wire, so 0 from a remote server) and
/// the entries (sub-object, hit points, fate).
pub fn damage_list(j: &mut OracleJson, name: &str, damage: &DamageList) {
    let count = i32::try_from(damage.entries.len()).unwrap_or(i32::MAX);
    j.begin_object(name)
        .int("Count", count)
        .bool("bDestroyed", damage.destroyed != 0)
        .int("Cause", i32::from_ne_bytes(damage.cause.to_ne_bytes()))
        .uint("InflictorId", damage.inflictor_id)
        .uint("InflictorOwner", damage.inflictor_owner);
    j.begin_array("Entries");
    for e in &damage.entries {
        j.begin_array_item()
            .item_uint(u32::from(e.sub_obj_id))
            .item_float(e.hit_points)
            .item_int(i32::from(e.fate))
            .end_array();
    }
    j.end_array().end_object();
}

/// `FServerCreateProjectileInfo` (0x48 bytes) as rpclocal's receivers
/// rebuild it: the object, the archetype, the owner, the sub-object and a
/// zero pad word, the position, the orientation (`w`, `x`, `y`, `z`), the
/// velocity, the third vector and `Field_0x44`.
#[allow(clippy::too_many_arguments)]
fn projectile_info(
    obj_id: u32,
    archetype: u32,
    owner_id: u32,
    sub_obj_id: u16,
    position: [f32; 3],
    orientation: [f32; 4],
    velocity: [f32; 3],
    field_38: [f32; 3],
    field_44: u32,
) -> Vec<u8> {
    let mut out = Vec::with_capacity(0x48);
    out.extend_from_slice(&obj_id.to_le_bytes());
    out.extend_from_slice(&archetype.to_le_bytes());
    out.extend_from_slice(&owner_id.to_le_bytes());
    out.extend_from_slice(&sub_obj_id.to_le_bytes());
    out.extend_from_slice(&[0; 2]);
    for v in position
        .iter()
        .chain(&orientation)
        .chain(&velocity)
        .chain(&field_38)
    {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&field_44.to_le_bytes());
    out
}

/// `CREATEMINE`'s `FServerCreateProjectileInfo` (`DeliverCreateMine`):
/// `archetype` is the large id. The builder leaves `Field_0x44` 0, which
/// the packet does not carry.
#[must_use]
pub fn create_mine(info: &CreateMine, archetype: u32) -> Vec<u8> {
    projectile_info(
        info.obj_id,
        archetype,
        info.owner_id,
        info.sub_obj_id,
        info.position,
        info.orientation,
        info.velocity,
        info.field_38,
        0,
    )
}

/// `CREATECOUNTER`'s `FServerCreateProjectileInfo`
/// (`DeliverCreateCounter`: `Field_0x44` from the packet's `Field_0x08`).
#[must_use]
pub fn create_counter(info: &CreateCounter) -> Vec<u8> {
    projectile_info(
        info.obj_id,
        info.archetype,
        info.owner_id,
        info.sub_obj_id,
        info.position,
        info.orientation,
        info.velocity,
        info.field_3c,
        info.field_08,
    )
}

/// `FServerCreateGuidedInfo` (0x38 bytes, `DeliverCreateGuided`): the
/// object, the position, the orientation (`w`, `x`, `y`, `z`, the single
/// player floats), the target and its sub-object and a zero pad word, the
/// archetype (`archetype`, the large id), `Field_0x2c` (0 from the
/// builder), the owner and the sub-object and a zero pad word.
#[must_use]
pub fn create_guided(info: &CreateGuided, archetype: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity(0x38);
    out.extend_from_slice(&info.obj_id.to_le_bytes());
    for v in info.position.iter().chain(&info.orientation_sp) {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&info.target_id.to_le_bytes());
    out.extend_from_slice(&info.target_sub_obj_id.to_le_bytes());
    out.extend_from_slice(&[0; 2]);
    out.extend_from_slice(&archetype.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&info.owner_id.to_le_bytes());
    out.extend_from_slice(&info.sub_obj_id.to_le_bytes());
    out.extend_from_slice(&[0; 2]);
    out
}

/// `FMineExplosion` (0x10 bytes): the mine and the offset.
#[must_use]
pub fn explode_asteroid_mine(info: &ExplodeAsteroidMine) -> Vec<u8> {
    let mut out = Vec::with_capacity(0x10);
    out.extend_from_slice(&info.field_00.to_le_bytes());
    for v in info.position {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

/// `FServerSystemSwitchOutInfo` (8 bytes): the ship and the gate.
#[must_use]
pub fn system_switch_out(info: &SystemSwitchOut) -> Vec<u8> {
    let mut out = Vec::with_capacity(8);
    out.extend_from_slice(&info.field_00.to_le_bytes());
    out.extend_from_slice(&info.field_04.to_le_bytes());
    out
}

/// `FPayloadServerSystemSwitchIn` (0x24 bytes): the object, the jump type
/// bits, the position and the orientation (`w`, `x`, `y`, `z`).
#[must_use]
pub fn system_switch_in(info: &SystemSwitchIn) -> Vec<u8> {
    let mut out = Vec::with_capacity(0x24);
    out.extend_from_slice(&info.field_00.to_le_bytes());
    out.extend_from_slice(&info.field_04.to_le_bytes());
    for v in info.position.iter().chain(&info.orientation) {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

/// `FServerLootDesc` (0x48 bytes) as the C++ server fills it and the
/// client takes it by address in single player: the loot, the contents'
/// and the container's archetypes (`contents`, `container`: the large
/// ids), the hit points, the units, the name, the position, the
/// orientation (`w`, `x`, `y`, `z`: the packet's `x` and `y` swapped back,
/// as rpclocal's marshaller swapped them), the velocity, then `Field_0x44`
/// (1), `bTemporary`, `bMarkedBy` and a zero pad byte.
#[must_use]
pub fn loot_desc(
    r: &game_sim::protocol::to_client::LootRecord,
    contents: u32,
    container: u32,
) -> Vec<u8> {
    let mut out = Vec::with_capacity(0x48);
    out.extend_from_slice(&r.loot_id.to_le_bytes());
    out.extend_from_slice(&contents.to_le_bytes());
    out.extend_from_slice(&r.contents_hit_points.to_le_bytes());
    out.extend_from_slice(&u32::from(r.units).to_le_bytes());
    out.extend_from_slice(&container.to_le_bytes());
    out.extend_from_slice(&r.hit_points.to_le_bytes());
    out.extend_from_slice(&r.name_override.to_le_bytes());
    let [w, y, x, z] = r.orientation;
    for v in r.position.iter().chain(&[w, x, y, z]).chain(&r.velocity) {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&[1, r.temporary, r.marked_by, 0]);
    out
}

/// `FServerCreateLootRequest` as the oracle writes it: the owner, the
/// kind, the request's `bMarkedBy` (the last item's, as
/// `SystemPlayerView_CreateLootForPlayer` leaves it) and `bTemporary` (0),
/// the count and each item's `FServerLootDesc` bytes (`items`).
pub fn create_loot_request(
    j: &mut OracleJson,
    name: &str,
    info: &game_sim::protocol::to_client::CreateLoot,
    items: &[Vec<u8>],
) {
    let marked = info.loot.last().map_or(0, |r| r.marked_by);
    j.begin_object(name)
        .uint("OwnerId", info.owner_id)
        .uint("Kind", u32::from(info.kind))
        .uint("bMarkedBy", u32::from(marked))
        .uint("bTemporary", 0)
        .uint("Count", u32::try_from(items.len()).unwrap_or(u32::MAX));
    j.begin_array("Items");
    for item in items {
        j.item_bytes(item);
    }
    j.end_array();
    j.end_object();
}

/// `FPayloadServerSetDirective` (0x94 bytes) as the record carries it: the
/// padding after `+0x08` and after the tail zero (D100).
#[must_use]
pub fn set_directive(d: &game_sim::protocol::to_client::Directive) -> Vec<u8> {
    let mut out = Vec::with_capacity(0x94);
    out.extend_from_slice(&d.field_00.to_le_bytes());
    out.extend_from_slice(&d.field_04.to_le_bytes());
    out.push(d.field_08);
    out.extend_from_slice(&[0; 3]);
    out.extend_from_slice(&d.field_0c.to_le_bytes());
    out.extend_from_slice(&d.field_10.to_le_bytes());
    out.extend_from_slice(&d.field_14.to_le_bytes());
    out.extend_from_slice(&d.field_18.to_le_bytes());
    out.extend_from_slice(&d.field_1c.to_le_bytes());
    out.extend_from_slice(&d.field_20.to_le_bytes());
    out.extend_from_slice(&d.field_24.to_le_bytes());
    out.extend_from_slice(&d.field_28.to_le_bytes());
    out.extend_from_slice(&d.field_2c.to_le_bytes());
    for v in d.field_30 {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&d.field_3c.to_le_bytes());
    out.extend_from_slice(&d.field_40.to_le_bytes());
    for v in d.field_44 {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&d.field_50.to_le_bytes());
    for word in d.blocks.iter().flatten() {
        out.extend_from_slice(&word.to_le_bytes());
    }
    out.extend_from_slice(&d.field_84.to_le_bytes());
    out.extend_from_slice(&d.field_88.to_le_bytes());
    out.extend_from_slice(&d.tail);
    out.extend_from_slice(&[0; 3]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `FServerLootDesc`: 0x48 bytes, the large ids, the orientation's
    /// `x` and `y` back in their places, `Field_0x44` 1, then
    /// `bTemporary`, `bMarkedBy` and a zero pad.
    #[test]
    fn a_loot_desc_is_0x48_bytes_with_the_orientation_unswapped() {
        use game_sim::protocol::to_client::LootRecord;
        let r = LootRecord {
            loot_id: 7,
            contents: 3,
            contents_hit_points: 1.5,
            units: 2,
            container: 4,
            hit_points: 10.0,
            name_override: 9,
            position: [1.0, 2.0, 3.0],
            velocity: [4.0, 5.0, 6.0],
            // `w`, then the packet's swapped `y` and `x`, then `z`.
            orientation: [0.5, 0.25, 0.125, 0.75],
            marked_by: 1,
            temporary: 1,
        };
        let b = loot_desc(&r, 0x1111, 0x2222);
        assert_eq!(b.len(), 0x48);
        let word = |at: usize| u32::from_le_bytes(b[at..at + 4].try_into().unwrap());
        let float = |at: usize| f32::from_bits(word(at));
        assert_eq!(
            (word(0), word(4), word(0xc), word(0x10), word(0x18)),
            (7, 0x1111, 2, 0x2222, 9)
        );
        assert_eq!((float(8), float(0x14)), (1.5, 10.0));
        assert_eq!(
            [float(0x28), float(0x2c), float(0x30), float(0x34)],
            [0.5, 0.125, 0.25, 0.75],
            "w, x, y, z"
        );
        assert_eq!(float(0x38), 4.0);
        assert_eq!(&b[0x44..], &[1, 1, 1, 0]);
    }

    #[test]
    fn hex_structs_have_the_cpp_sizes_and_layouts() {
        let verified = char_select_verified(&CharSelectVerified {
            rep_instance: 1,
            time: f64::from_bits(0x400f_7777_77ee_eee6),
        });
        assert_eq!(hex(&verified), "0100000000000000e6eeee7777770f40");
        let launched = launch(&Launch {
            field_00: 11,
            field_04: 0,
            field_08: u32::MAX,
            position: [1.0, 2.0, 3.0],
            orientation: [4.0, 5.0, 6.0, 7.0],
        });
        assert_eq!(launched.len(), 0x28);
        assert_eq!(&launched[12..16], 4.0f32.to_le_bytes());
        assert_eq!(&launched[28..32], 1.0f32.to_le_bytes());
        let equip = activate_equip(&ActivateEquip {
            object_id: 12,
            equip_id: 42,
            active: 1,
        });
        assert_eq!(hex(&equip), "0c0000002a000100");
        let script = request_space_script(&RequestSpaceScript {
            field_00: 7,
            name: b"ab\0".to_vec(),
            ..RequestSpaceScript::default()
        });
        assert_eq!(script.len(), 0x118);
        assert_eq!(&script[4..7], b"ab\0");
        assert_eq!(&script[0x114..], 1u32.to_le_bytes());
        let lane = go_trade_lane(&GoTradeLane {
            object_id: 11,
            tradelane_ring1: 2,
            tradelane_ring2: 3,
            field_0c: 7,
        });
        assert_eq!(hex(&lane), "0b000000020000000300000001000000");
        let activated = activate_object(&ActivateObject {
            object_id: 5,
            activate: 1,
            field_08: 2,
        });
        assert_eq!(hex(&activated), "050000000100000002000000");
        let tractored = item_tractored(&ItemTractored {
            loot_id: 0x4c,
            ship_id: 0xb,
            tractor_id: 0x22,
            units: 3,
        });
        assert_eq!(hex(&tractored), "4c0000000b00000022000300");
        let used = use_item(&UseItem {
            object_id: 0xb,
            equip_id: 0x13,
            count: 1,
        });
        assert_eq!(hex(&used), "0b00000013000100");
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    #[test]
    fn the_fight_slots_lay_out_as_bp1_records_them() {
        use game_sim::protocol::common::{ActivateCruise, FireComponent, FireWeapon};
        use game_sim::protocol::records::{DamageEntry, DamageList};
        use game_sim::protocol::to_client::{BurnFuse, DestroyObject};
        let hex = |b: &[u8]| b.iter().map(|x| format!("{x:02x}")).collect::<String>();
        let cruise = ActivateCruise {
            object_id: 0xc,
            active: 1,
            field_05: 0,
        };
        assert_eq!(hex(&activate_cruise(&cruise)), "0c00000001000000");
        // o1's first, as the C++ client logs it (run 48101244188, f12811).
        let thrusters = game_sim::protocol::common::ActivateThrusters {
            object_id: 0x1b,
            active: 1,
        };
        assert_eq!(hex(&activate_thrusters(&thrusters)), "1b00000001000000");
        let destroy = DestroyObject {
            object_id: 0xd,
            field_04: 0,
        };
        assert_eq!(hex(&destroy_object(&destroy)), "0d00000000000000");
        let fuse = BurnFuse {
            source_id: 0,
            object_id: 0xb7dd_4e8c,
            fuse_id: 0xa57f_ad4c,
            sub_obj_id: 0,
            at_t: 1.0,
            lifetime: -1.0,
            lit: 1,
        };
        assert_eq!(
            hex(&burn_fuse(&fuse)),
            "000000008c4eddb74cad7fa5000000000000803f000080bf01000000"
        );
        let fire = FireWeapon {
            object_id: 18,
            target: [
                FireComponent::Full(f32::from_bits(0x4560_7c73)),
                FireComponent::Full(f32::from_bits(0x4478_f1d9)),
                FireComponent::Full(f32::from_bits(0xc6a4_19fa)),
            ],
            hardpoints: vec![37],
        };
        let mut j = OracleJson::new();
        fire_weapon(&mut j, "Info", &fire);
        assert_eq!(
            j.finish(),
            r#"{"Info":{"ObjectId":18,"TargetPos":["45607c73","4478f1d9","c6a419fa"],"Hardpoints":[37]}}"#
        );
        let damage = DamageList {
            destroyed: 0,
            cause: 2,
            inflictor_id: 18,
            inflictor_owner: 1,
            entries: vec![DamageEntry {
                sub_obj_id: 1,
                fate: 0,
                hit_points: f32::from_bits(0x456f_d000),
            }],
        };
        let mut j = OracleJson::new();
        damage_list(&mut j, "Damage", &damage);
        assert_eq!(
            j.finish(),
            r#"{"Damage":{"Count":1,"bDestroyed":false,"Cause":2,"InflictorId":18,"InflictorOwner":1,"Entries":[[1,"456fd000",0]]}}"#
        );
    }

    #[test]
    fn the_munition_records_lay_out_as_rpclocal_rebuilds_them() {
        use game_sim::protocol::to_client::{CreateCounter, CreateGuided, ExplodeAsteroidMine};
        let counter = CreateCounter {
            archetype: 0xaabb_ccdd,
            obj_id: 0x11,
            field_08: 5,
            owner_id: 0x22,
            sub_obj_id: 0x33,
            orientation: [1.0, 0.0, 0.0, 0.0],
            position: [2.0, 3.0, 4.0],
            velocity: [5.0, 6.0, 7.0],
            field_3c: [0.0; 3],
        };
        let b = create_counter(&counter);
        assert_eq!(b.len(), 0x48);
        assert_eq!(&b[..4], &0x11u32.to_le_bytes());
        assert_eq!(&b[4..8], &0xaabb_ccddu32.to_le_bytes());
        assert_eq!(&b[0x0c..0x10], &[0x33, 0, 0, 0]);
        assert_eq!(
            &b[0x10..0x14],
            &2.0f32.to_le_bytes(),
            "the position at +0x10"
        );
        assert_eq!(&b[0x1c..0x20], &1.0f32.to_le_bytes(), "w first at +0x1c");
        assert_eq!(
            &b[0x2c..0x30],
            &5.0f32.to_le_bytes(),
            "the velocity at +0x2c"
        );
        assert_eq!(
            &b[0x44..],
            &5u32.to_le_bytes(),
            "Field_0x44 from Field_0x08"
        );

        let guided = CreateGuided {
            archetype: 1,
            owner_id: 0x22,
            sub_obj_id: 0x33,
            target_id: 0x44,
            target_sub_obj_id: 0x55,
            obj_id: 0x11,
            position: [2.0, 3.0, 4.0],
            orientation: [0; 4],
            orientation_sp: [0.5, -0.5, 0.25, 0.75],
        };
        let b = create_guided(&guided, 0xdead_beef);
        assert_eq!(b.len(), 0x38);
        assert_eq!(
            &b[0x04..0x08],
            &2.0f32.to_le_bytes(),
            "the position at +0x04"
        );
        assert_eq!(&b[0x10..0x14], &0.5f32.to_le_bytes(), "w first at +0x10");
        assert_eq!(&b[0x1c..0x20], &0.75f32.to_le_bytes());
        assert_eq!(&b[0x20..0x28], &[0x44, 0, 0, 0, 0x55, 0, 0, 0]);
        assert_eq!(&b[0x28..0x2c], &0xdead_beefu32.to_le_bytes());
        assert_eq!(&b[0x2c..0x30], &[0; 4]);
        assert_eq!(&b[0x30..], &[0x22, 0, 0, 0, 0x33, 0, 0, 0]);

        let mine = ExplodeAsteroidMine {
            field_00: 9,
            position: [1.0, 0.0, -1.0],
        };
        let b = explode_asteroid_mine(&mine);
        assert_eq!(b.len(), 0x10);
        assert_eq!(&b[0x0c..], &(-1.0f32).to_le_bytes());
    }

    /// The proxy's `Info` is the record's 0x94 bytes as the wire carries
    /// them (`FLPACKET_SERVER_SETDIRECTIVE`'s body).
    #[test]
    fn the_directive_record_is_the_payload() {
        use game_sim::protocol::to_client::Directive;
        let d = Directive {
            field_00: 4,
            field_0c: 2.5,
            field_18: 3,
            field_44: [1.0, -2.0, 3.0],
            blocks: [[1, 2, 3], [4, 5, 6], [7, 8, 9], [10, 11, 12]],
            field_84: 500.0,
            tail: [1, 2, 3, 4, 5],
            ..Directive::default()
        };
        let bytes = set_directive(&d);
        assert_eq!(bytes.len(), 0x94);
        assert_eq!(bytes[0..4], 4u32.to_le_bytes());
        assert_eq!(bytes[0x0c..0x10], 2.5f32.to_le_bytes());
        assert_eq!(bytes[0x18..0x1c], 3i32.to_le_bytes());
        assert_eq!(
            bytes[0x40..0x44],
            3i32.to_le_bytes(),
            "the goto kind default"
        );
        assert_eq!(bytes[0x48..0x4c], (-2.0f32).to_le_bytes());
        assert_eq!(bytes[0x54..0x58], 1u32.to_le_bytes());
        assert_eq!(bytes[0x80..0x84], 12u32.to_le_bytes());
        assert_eq!(bytes[0x84..0x88], 500.0f32.to_le_bytes());
        assert_eq!(bytes[0x8c..0x91], [1, 2, 3, 4, 5]);
        assert_eq!(bytes[0x91..], [0, 0, 0]);
    }
}
