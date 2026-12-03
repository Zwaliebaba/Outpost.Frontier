//! The HUD's fire commands (`HUD_Status::OnEvent`'s fire cases with
//! `FireSeekerGuns` and `FireWeaponGroup`, `HudTarget::OnEvent`'s
//! `USER_FIRE_FORWARD`): which launchers of the player's ship fire and at
//! what point. Each becomes a [`FireRequest`], the arguments of the
//! ship's `IObjAffect` slot 13 (`CliShipFireWeapons`), which the client
//! fires through the space state's weapons (`WeaponsFx::fire_weapons`, the
//! client's launchers, bolts and sounds) as the panel's handler returns,
//! inside the dispatch (`ClientRequest::HudPanelCommands`, decision O70);
//! a fire left by a panel's update goes through the space state's
//! `after_interface`, before the local server's tick.

use game_sim::equip::{EquipKind, types};
use game_sim::object::{ObjHandle, World, class};
use neuron_core::math::Vector;

use super::status::ShipCommand;
use super::weapon_groups::WeaponGroups;

/// `CliShipFireWeapons(ids, target, connection)` of the player's ship: the
/// launchers (every active launcher when empty) and the target point
/// (none: along the barrels).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FireRequest {
    pub ids: Vec<u16>,
    pub target: Option<Vector>,
}

/// `FireSeekerGuns`' kinds: missiles (neither of the others), torpedoes
/// (on a hardpoint of type 0x0a, 0x23 or 0x24), cruise disruptors.
pub const SEEKER_MISSILES: i32 = 0;
pub const SEEKER_TORPEDOES: i32 = 1;
pub const SEEKER_CRUISE_DISRUPTORS: i32 = 2;

/// The hp types that make a seeker gun a torpedo.
const TORPEDO_HP_TYPES: [u32; 3] = [0x0a, 0x24, 0x23];

/// `FireSeekerGuns(mode)`'s list: the ship's guns (traverser 0x80) whose
/// munition seeks, a cruise disruptor's being one, any other's a torpedo
/// when its hardpoint is named by one of the ship archetype's torpedo hp
/// types (case-insensitively), and the kind `mode` taken. Empty without a
/// ship.
#[must_use]
pub fn seeker_ids(world: &World, ship: ObjHandle, mode: i32) -> Vec<u16> {
    let Some(o) = world.get(ship).filter(|o| o.is(class::SHIP)) else {
        return Vec::new();
    };
    let Some(eq) = o.as_equipped() else {
        return Vec::new();
    };
    let data = world.data();
    let legal = data
        .archetypes
        .ships
        .get(&o.archetype)
        .map(|s| &s.legal_hps);
    let mut out = Vec::new();
    for slot in eq.equipment.traverse(types::GUN, false) {
        let Some(gun) = eq.equipment.get(slot) else {
            continue;
        };
        let EquipKind::Gun(g) = &gun.kind else {
            // `CEGun::cast` refuses it: the walk stops.
            break;
        };
        let Some(munition) = g.launcher.projectile.filter(|p| p.seeker != 0) else {
            continue;
        };
        let disruptor = munition.cruise_disruptor;
        let mut torpedo = false;
        if !disruptor {
            let hp = gun
                .mount
                .as_ref()
                .map(|m| m.hardpoint.as_slice())
                .unwrap_or_default();
            for l in legal.into_iter().flatten() {
                for &name in &l.hardpoints {
                    if data.strings.get(name).eq_ignore_ascii_case(hp)
                        && TORPEDO_HP_TYPES.contains(&l.hp_type)
                    {
                        torpedo = true;
                    }
                }
            }
        }
        let take = match mode {
            SEEKER_MISSILES => !torpedo && !disruptor,
            SEEKER_TORPEDOES => torpedo,
            SEEKER_CRUISE_DISRUPTORS => disruptor,
            _ => false,
        };
        if take {
            out.push(gun.id);
        }
    }
    out
}

/// `OnEvent` 0xbd and 0xbe's list: every mine dropper (`mines`) or
/// counter-measure dropper of the equipped object, in the traverser's
/// order.
#[must_use]
pub fn dropper_ids(world: &World, ship: ObjHandle, mines: bool) -> Vec<u16> {
    let Some(eq) = world
        .get(ship)
        .filter(|o| o.is(class::EQ_OBJ))
        .and_then(|o| o.as_equipped())
    else {
        return Vec::new();
    };
    let mask = if mines {
        types::MINE_DROPPER
    } else {
        types::CM_DROPPER
    };
    eq.equipment
        .traverse(mask, false)
        .into_iter()
        .filter_map(|s| eq.equipment.get(s))
        .map(|e| e.id)
        .collect()
}

/// The fire a status panel command asks for, `None` for any other command
/// or when nothing fires: a launcher alone at the aim point; a weapon
/// group at it (every active launcher for the panel's active group, else
/// the group's launchers, at most 0x10, none firing nothing); the seeker
/// guns of a kind at it; the droppers along their barrels. `aim` is the
/// targetable objects' aim point (`GetAimPoint`); without it nothing that
/// aims fires.
#[must_use]
pub fn status_fire(
    command: ShipCommand,
    world: &World,
    ship: ObjHandle,
    groups: &WeaponGroups,
    aim: Option<Vector>,
) -> Option<FireRequest> {
    let ids = match command {
        ShipCommand::FireLauncher(id) => vec![id],
        ShipCommand::FireGroup { all: true, .. } => Vec::new(),
        ShipCommand::FireGroup { group, all: false } => {
            let ids = groups.group_equip_ids(world, Some(ship), group, 0x10);
            if ids.is_empty() {
                return None;
            }
            ids
        }
        ShipCommand::FireSeekers(mode) => {
            let ids = seeker_ids(world, ship, mode);
            if ids.is_empty() {
                return None;
            }
            ids
        }
        ShipCommand::FireDroppers(mines) => {
            let ids = dropper_ids(world, ship, mines);
            if ids.is_empty() {
                return None;
            }
            return Some(FireRequest { ids, target: None });
        }
        _ => return None,
    };
    Some(FireRequest {
        ids,
        target: Some(aim?),
    })
}
