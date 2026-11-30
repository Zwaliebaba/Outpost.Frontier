//! The player's weapon groups (`FWeaponGroups`, `G_WeaponGroups` of
//! `hud_weapon_groups.cpp`): numbered groups of launcher hardpoint names,
//! stored from the ship's active launchers, activated by toggling every
//! launcher whose membership differs, and kept on the server as text
//! (`wg = <id>, <hardpoint>` lines, `IServer::SetWeaponGroup`).
//!
//! The launcher toggle is the ship's command 0x19 with sub-command 2
//! (`SpaceSendCommand`, `EquippedObjHandleEquipMsg`), which
//! [`toggle_launcher`] applies in single player's shared world as
//! `CliShipActivateEquip` does, with the packet the client sends.

use game_sim::equip::types;
use game_sim::object::{Command, ObjHandle, World};
use game_sim::protocol::common::{ActivateEquip, SetTarget};

/// The launchers a group holds (mask 0xe0).
const LAUNCHERS: u32 = types::MINE_DROPPER | types::CM_DROPPER | types::GUN;

/// One group (`FWeaponGroup`): its id and hardpoint names.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WeaponGroup {
    pub id: i32,
    pub hardpoints: Vec<Vec<u8>>,
}

/// `FWeaponGroups`: the groups in list order and the current group.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WeaponGroups {
    pub groups: Vec<WeaponGroup>,
    pub current: i32,
}

/// What a change asks the client to send the server, in order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WeaponGroupPackets {
    /// `IServer::SetWeaponGroup`'s text, when the groups were sent.
    pub text: Option<Vec<u8>>,
    /// `FLPACKET_COMMON_ACTIVATEEQUIP`s of the toggles.
    pub activate: Vec<ActivateEquip>,
    /// `FLPACKET_COMMON_SETTARGET`s of the guns aimed after a toggle.
    pub targets: Vec<SetTarget>,
}

/// The launchers of the ship (an equipped object, class 0x103) with their
/// hardpoint names (`GetParentHPName`), ids and active flags, in the
/// manager's order.
fn launchers(world: &World, ship: ObjHandle) -> Option<Vec<(Vec<u8>, u16, bool)>> {
    let eq = world.get(ship)?.as_equipped()?;
    Some(
        eq.equipment
            .traverse(LAUNCHERS, false)
            .into_iter()
            .filter_map(|s| eq.equipment.get(s))
            .map(|e| {
                let hp = e
                    .mount
                    .as_ref()
                    .map(|m| m.hardpoint.clone())
                    .unwrap_or_default();
                (hp, e.id, e.is_active())
            })
            .collect(),
    )
}

impl WeaponGroups {
    /// `FindGroupIndex`.
    fn index(&self, id: i32) -> Option<usize> {
        self.groups.iter().position(|g| g.id == id)
    }

    /// `StoreActive`: the group (appended when missing) holds the ship's
    /// active launchers' hardpoints; the groups are sent.
    pub fn store_active(&mut self, world: &World, ship: Option<ObjHandle>, id: i32) -> Vec<u8> {
        let at = match self.index(id) {
            Some(at) => {
                self.groups[at].hardpoints.clear();
                at
            }
            None => {
                self.groups.push(WeaponGroup {
                    id,
                    hardpoints: Vec::new(),
                });
                self.groups.len() - 1
            }
        };
        if let Some(list) = ship.and_then(|s| launchers(world, s)) {
            self.groups[at]
                .hardpoints
                .extend(list.into_iter().filter(|l| l.2).map(|l| l.0));
        }
        self.text()
    }

    /// `GetGroupEquipIds`: the ids of the ship's launchers whose hardpoint
    /// the group names (case-insensitively), at most `max`.
    #[must_use]
    pub fn group_equip_ids(
        &self,
        world: &World,
        ship: Option<ObjHandle>,
        id: i32,
        max: usize,
    ) -> Vec<u16> {
        let Some(at) = self.index(id) else {
            return Vec::new();
        };
        let names = &self.groups[at].hardpoints;
        let mut out = Vec::new();
        for (hp, equip, _) in ship.and_then(|s| launchers(world, s)).unwrap_or_default() {
            // A name that does not match with the output full moves on.
            for name in names {
                if name.eq_ignore_ascii_case(&hp) {
                    out.push(equip);
                    break;
                }
                if out.len() >= max {
                    break;
                }
            }
        }
        out
    }

    /// `Activate`: without the group every active launcher is toggled
    /// off; otherwise each launcher whose membership differs from its
    /// state is toggled, and a gun active after it is aimed at the ship's
    /// target and sub-target.
    pub fn activate(
        &self,
        world: &mut World,
        ship: Option<ObjHandle>,
        id: i32,
    ) -> WeaponGroupPackets {
        let mut out = WeaponGroupPackets::default();
        let Some(ship) = ship else {
            return out;
        };
        let Some(list) = launchers(world, ship) else {
            return out;
        };
        let names = self.index(id).map(|at| self.groups[at].hardpoints.clone());
        for (hp, equip, active) in list {
            let toggle = match &names {
                None => active,
                Some(names) => active != names.iter().any(|n| n.eq_ignore_ascii_case(&hp)),
            };
            if !toggle {
                continue;
            }
            out.activate.extend(toggle_launcher(world, ship, equip));
            if names.is_some() {
                out.targets.extend(aim_gun(world, ship, equip));
            }
        }
        out
    }

    /// `SendToServer`'s text: a `wg = <id>, <hardpoint>` line per
    /// hardpoint, groups in list order, then a newline.
    #[must_use]
    pub fn text(&self) -> Vec<u8> {
        let mut text = Vec::new();
        for g in &self.groups {
            for hp in &g.hardpoints {
                text.extend_from_slice(format!("wg = {}, ", g.id).as_bytes());
                text.extend_from_slice(hp);
                text.push(b'\n');
            }
        }
        text.push(b'\n');
        text
    }

    /// `ReadFromServer`: the groups from the server's text, lines of
    /// `<digits> , <name>`; a control character where a digit or a comma
    /// is expected ends the parse, and spaces in a name are dropped.
    pub fn read_from_server(&mut self, data: &[u8]) {
        self.groups.clear();
        let mut at = 0;
        let left = |at: usize| at < data.len();
        while left(at) {
            while left(at) && !data[at].is_ascii_digit() {
                if data[at] < 0x20 {
                    return;
                }
                at += 1;
            }
            let mut id: i32 = 0;
            let mut digit_end = false;
            while left(at) {
                let c = data[at];
                if !c.is_ascii_digit() {
                    digit_end = true;
                    break;
                }
                id = id.wrapping_mul(10).wrapping_add(i32::from(c - b'0'));
                at += 1;
            }
            if digit_end {
                let mut comma = false;
                while left(at) {
                    let c = data[at];
                    if c == b',' {
                        comma = true;
                        break;
                    }
                    if c < 0x20 {
                        return;
                    }
                    at += 1;
                }
                if comma {
                    while left(at) && (data[at] == b',' || data[at] == b' ') {
                        at += 1;
                    }
                }
            }
            let mut name = Vec::new();
            while left(at) {
                let c = data[at];
                if c < 0x20 {
                    while left(at) && data[at] < 0x20 {
                        at += 1;
                    }
                    break;
                }
                if c != b' ' {
                    name.push(c);
                }
                at += 1;
            }
            let g = match self.index(id) {
                Some(g) => g,
                None => {
                    self.groups.push(WeaponGroup {
                        id,
                        hardpoints: Vec::new(),
                    });
                    self.groups.len() - 1
                }
            };
            // The name is copied through `c_str()`: up to its first NUL.
            let end = name.iter().position(|&c| c == 0).unwrap_or(name.len());
            name.truncate(end);
            self.groups[g].hardpoints.push(name);
        }
    }

    /// `Clear`: no groups, sent.
    pub fn clear(&mut self) -> Vec<u8> {
        self.groups.clear();
        self.text()
    }

    /// `AddHardpoint`: a name the existing group lacks is appended and the
    /// groups sent.
    pub fn add_hardpoint(&mut self, id: i32, hardpoint: &[u8]) -> Option<Vec<u8>> {
        let at = self.index(id)?;
        let g = &mut self.groups[at];
        if g.hardpoints
            .iter()
            .any(|n| n.eq_ignore_ascii_case(hardpoint))
        {
            return None;
        }
        g.hardpoints.push(hardpoint.to_vec());
        Some(self.text())
    }

    /// `RemoveHardpoint`: the name dropped from the groups with ids 0 to
    /// the group count less one; sent.
    pub fn remove_hardpoint(&mut self, hardpoint: &[u8]) -> Vec<u8> {
        let count = i32::try_from(self.groups.len()).unwrap_or(i32::MAX);
        for id in 0..count {
            if let Some(at) = self.index(id) {
                self.groups[at]
                    .hardpoints
                    .retain(|n| !n.eq_ignore_ascii_case(hardpoint));
            }
        }
        self.text()
    }
}

/// The ship's command 0x19 with sub-command 2 (`EquippedObjHandleEquipMsg`
/// case 2, `CliShipActivateEquip`) for a launcher: a live item of the ship
/// switched to the other state in the shared world, and the packet for
/// the server. (`CliShipActivateEquip`'s refusal to switch an engine off
/// while the ship strafes is not reached by launchers.)
pub fn toggle_launcher(world: &mut World, ship: ObjHandle, equip: u16) -> Option<ActivateEquip> {
    let object_id = world.get(ship)?.simple.id;
    let e = world.get(ship)?.as_equipped()?.equipment.by_id(equip)?;
    if e.destroyed {
        return None;
    }
    let on = !e.is_active();
    let _ = world.command(ship, Command::ActivateEquip(equip, on));
    Some(ActivateEquip {
        object_id,
        equip_id: equip,
        active: u8::from(on),
    })
}

/// `ToggleLauncher`'s aim: a gun active after its toggle takes the ship's
/// target (when it is a simple object) and sub-target, locally
/// (`CEGun::SetTarget`, no packet).
pub fn aim_toggled_gun(world: &mut World, ship: ObjHandle, equip: u16) {
    let active_gun = world
        .get(ship)
        .and_then(|o| o.as_equipped())
        .and_then(|eq| eq.equipment.by_id(equip))
        .is_some_and(|e| e.is_active() && matches!(e.kind, game_sim::equip::EquipKind::Gun(_)));
    if !active_gun {
        return;
    }
    let Some(inspect) = world.inspect(ship).and_then(|i| i.ship) else {
        return;
    };
    let _ = world.gun_set_target(ship, equip, inspect.target, inspect.sub_target);
}

/// A gun active after its toggle aimed at the ship's target and
/// sub-target (`IObjAffect` slot 17, `CliEquippedObjSetGunTarget`).
fn aim_gun(world: &mut World, ship: ObjHandle, equip: u16) -> Option<SetTarget> {
    let gun = world
        .get(ship)?
        .as_equipped()?
        .equipment
        .by_id(equip)
        .filter(|e| e.is_active() && matches!(e.kind, game_sim::equip::EquipKind::Gun(_)))?
        .id;
    let inspect = world.inspect(ship)?.ship?;
    let (target, sub) = (inspect.target, inspect.sub_target);
    if !world.gun_set_target(ship, gun, target, sub) {
        return None;
    }
    let id_of = |h: Option<ObjHandle>| h.and_then(|h| world.get(h)).map_or(0, |o| o.simple.id);
    Some(SetTarget {
        object_id: id_of(Some(ship)),
        target_id: id_of(target),
        sub_obj_id: gun,
        target_sub_obj_id: sub,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_text_and_its_reading_agree() {
        let g = WeaponGroups {
            groups: vec![
                WeaponGroup {
                    id: 0,
                    hardpoints: vec![b"HpWeapon01".to_vec(), b"HpWeapon02".to_vec()],
                },
                WeaponGroup {
                    id: 3,
                    hardpoints: vec![b"HpTorpedo01".to_vec()],
                },
            ],
            current: 0,
        };
        let text = g.text();
        assert_eq!(
            text,
            b"wg = 0, HpWeapon01\nwg = 0, HpWeapon02\nwg = 3, HpTorpedo01\n\n"
        );
        let mut read = WeaponGroups::default();
        read.read_from_server(&text);
        assert_eq!(read.groups, g.groups);
        // The reader skips to each line's digits and drops a name's spaces.
        read.read_from_server(b"0, HpWeapon01\n0 , Hp Weapon02\n3,HpTorpedo01\n");
        assert_eq!(read.groups, g.groups);
        // A control character where a digit is expected ends the parse (the
        // control run right after a name is skipped).
        read.read_from_server(b"1, HpA\n \x01 2, HpB");
        assert_eq!(read.groups.len(), 1);
    }

    #[test]
    fn hardpoints_are_added_once_and_removed_by_group_id() {
        let mut g = WeaponGroups::default();
        assert_eq!(g.add_hardpoint(0, b"HpA"), None);
        g.groups.push(WeaponGroup {
            id: 0,
            hardpoints: Vec::new(),
        });
        assert!(g.add_hardpoint(0, b"HpA").is_some());
        assert_eq!(g.add_hardpoint(0, b"hpa"), None);
        g.groups.push(WeaponGroup {
            id: 5,
            hardpoints: vec![b"HPA".to_vec()],
        });
        // Only ids below the group count (2) are looked at.
        let _ = g.remove_hardpoint(b"hpa");
        assert!(g.groups[0].hardpoints.is_empty());
        assert_eq!(g.groups[1].hardpoints, [b"HPA".to_vec()]);
        assert_eq!(g.clear(), b"\n");
    }
}
