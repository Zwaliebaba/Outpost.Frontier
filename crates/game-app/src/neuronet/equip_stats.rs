//! `BuildDealerEquipmentStatText` (`dealer_equip_stats.cpp`): the stat
//! lines of an equipment archetype's info card — the class and level of a
//! special hardpoint, and the figures of shield generators, thrusters,
//! guns, mine and countermeasure droppers, repair kits, shield batteries,
//! munitions, mines and countermeasures.
//!
//! The lines are made from the game data where the client has it
//! ([`equip_stats`]) and written into a display list by the window
//! ([`append`]), which has the text catalogs: a line is its label (when
//! labels are asked for) and its value (when values are asked for, else a
//! line break), appended as markup or else as plain text.

use game_sim::data::archetype::equipment::{Equipment, EquipmentKind};
use game_sim::data::config::GameData;
use neuron_client::text::rdl::{RenderDisplayList, append_text_maybe_markup};
use neuron_core::catalog::TextCatalogs;
use neuron_core::msvcrt::format_f;
use neuron_core::num::trunc_to_i32;

use super::market::EMPTY_GUN_HP_TYPES;

/// `kThrusterSpeedBias` and `kThrusterSpeedScale` (1/600).
const THRUSTER_SPEED_BIAS: f32 = 48000.0;
const THRUSTER_SPEED_SCALE: f32 = 0.001_666_666_7;

/// The most lines one archetype has (a gun's class and six figures).
pub const MAX_LINES: usize = 8;

/// A line's value as the reference prints it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum StatValue {
    /// `%d\n`.
    Int(i32),
    /// `%d`, the unit text `ids`, `\n`.
    IntUnit(i32, u32),
    /// `%0.2f\n`.
    Float2(f32),
    /// `%d%%\n`.
    Percent(i32),
}

/// One stat line: its label's text id and its value.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StatLine {
    pub label: u32,
    pub value: StatValue,
}

/// What `BuildDealerEquipmentStatText` writes for an archetype.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum EquipStats {
    /// No equipment archetype: nothing.
    #[default]
    None,
    /// A class without a table: one line break.
    Plain,
    /// One of the ten classes with a table (the info card's two columns),
    /// its lines in order.
    Table {
        lines: [Option<StatLine>; MAX_LINES],
    },
}

impl EquipStats {
    /// One of the classes the info card shows in two columns
    /// (`ShowInfoCard`'s switch over the class type).
    #[must_use]
    pub fn has_table(&self) -> bool {
        matches!(self, EquipStats::Table { .. })
    }

    /// The table's lines, in order (none for the other kinds).
    pub fn lines(&self) -> impl Iterator<Item = &StatLine> {
        let lines: &[Option<StatLine>] = match self {
            EquipStats::Table { lines } => lines,
            _ => &[],
        };
        lines.iter().flatten()
    }
}

/// The lines as the builder emits them.
#[derive(Default)]
struct Lines {
    lines: [Option<StatLine>; MAX_LINES],
    len: usize,
}

impl Lines {
    fn push(&mut self, label: u32, value: StatValue) {
        if let Some(slot) = self.lines.get_mut(self.len) {
            *slot = Some(StatLine { label, value });
            self.len += 1;
        }
    }

    /// `EmitIntStat`: the value truncated (`_ftol`).
    fn int(&mut self, label: u32, value: f32) {
        self.push(label, StatValue::Int(trunc_to_i32(f64::from(value))));
    }

    /// `EmitIntStatWithUnit`.
    fn int_unit(&mut self, label: u32, value: f32, unit: u32) {
        self.push(
            label,
            StatValue::IntUnit(trunc_to_i32(f64::from(value)), unit),
        );
    }

    /// `EmitClassAndLevel`: inside one of the five special bands, the
    /// band's class label and the level in it (1..10); nothing outside.
    fn class_and_level(&mut self, hp: u32) {
        let Some((label, start)) = special_band(hp) else {
            return;
        };
        self.push(label, StatValue::Int((hp - start + 1).cast_signed()));
    }
}

/// `ClassIdsForHpType` and `TechLevelForHpType`'s band: the class label
/// and the band's first hardpoint type.
fn special_band(hp: u32) -> Option<(u32, u32)> {
    match hp {
        0x0f..=0x18 => Some((0x395, 0x0f)),
        0x19..=0x22 => Some((0x396, 0x19)),
        0x25..=0x2e => Some((0x397, 0x25)),
        0x2f..=0x38 => Some((0x398, 0x2f)),
        0x39..=0x42 => Some((0x399, 0x39)),
        _ => None,
    }
}

/// `f32(a + b)`.
fn add(a: f32, b: f32) -> f32 {
    #[allow(clippy::cast_possible_truncation)]
    let sum = (f64::from(a) + f64::from(b)) as f32;
    sum
}

/// `EnergyFromHullAndEnergy`: `hull * HULL_DAMAGE_FACTOR + energy`, as a
/// float.
fn energy(factor: f32, hull: f32, energy: f32) -> f32 {
    #[allow(clippy::cast_possible_truncation)]
    let e = (f64::from(hull) * f64::from(factor) + f64::from(energy)) as f32;
    e
}

/// `LoadExplosionDamage`: the explosion's hull and energy damage, 0 for
/// none.
fn explosion_damage(data: &GameData, explosion: u32) -> (f32, f32) {
    if explosion == 0 {
        return (0.0, 0.0);
    }
    data.archetypes
        .explosions
        .get(&explosion)
        .map_or((0.0, 0.0), |e| (e.hull_damage, e.energy_damage))
}

/// `MaxGunHpType`: the highest of the gun's hardpoint types (its
/// `hp_gun_type` list, or the 23 of the built-in table without one),
/// compared signed from 0.
fn max_gun_hp_type(types: &[u32]) -> u32 {
    let list: &[u32] = if types.is_empty() {
        &EMPTY_GUN_HP_TYPES[..0x17]
    } else {
        types
    };
    list.iter().fold(0u32, |best, &hp| {
        if best.cast_signed() < hp.cast_signed() {
            hp
        } else {
            best
        }
    })
}

/// `BuildDealerEquipmentStatText(arch)`'s lines over the game data:
/// [`EquipStats::None`] without an equipment archetype.
#[must_use]
pub fn equip_stats(data: &GameData, arch: u32) -> EquipStats {
    let Some(equipment) = data.archetypes.equipment.get(&arch) else {
        return EquipStats::None;
    };
    let factor = data.constants.shield.hull_damage_factor;
    let mut out = Lines::default();
    match &equipment.kind {
        EquipmentKind::ShieldGenerator(g) => {
            out.class_and_level(g.hp_type);
            out.int(0x6d8, g.max_capacity);
            out.int(0x6d9, g.regeneration_rate);
            out.int(0x6da, g.rebuild_power_draw);
        }
        EquipmentKind::Thruster {
            power_usage,
            max_force,
            ..
        } => {
            out.int(0x3c6, *power_usage);
            #[allow(clippy::cast_possible_truncation)]
            let speed = ((f64::from(*max_force) + f64::from(THRUSTER_SPEED_BIAS))
                * f64::from(THRUSTER_SPEED_SCALE)) as f32;
            out.push(0x6dc, StatValue::Float2(speed));
        }
        EquipmentKind::Gun(gun) => gun_lines(data, &mut out, gun, factor),
        EquipmentKind::MineDropper(launcher) => {
            if let Some(Equipment {
                root,
                kind: EquipmentKind::Mine { top_speed, .. },
                ..
            }) = projectile(data, launcher.projectile_archetype)
            {
                let (hull, energy_damage) = explosion_damage(data, root.explosion_arch);
                out.int(0x6cf, hull);
                out.int(0x6d0, energy(factor, hull, energy_damage));
                out.int_unit(0x3b1, *top_speed, 0x6e0);
            }
        }
        EquipmentKind::CounterMeasureDropper { launcher, .. } => {
            if let Some(Equipment {
                kind:
                    EquipmentKind::CounterMeasure {
                        range,
                        diversion_pctg,
                        ..
                    },
                ..
            }) = data
                .archetypes
                .equipment
                .get(&launcher.projectile_archetype)
            {
                counter_measure_lines(&mut out, *range, *diversion_pctg);
            }
        }
        EquipmentKind::RepairKit { .. } => out.int(0x6dd, equipment.root.hit_pts),
        EquipmentKind::ShieldBattery { .. } => out.int(0x6de, equipment.root.hit_pts),
        EquipmentKind::Munition(_) | EquipmentKind::Mine { .. } => {
            let explosion = equipment.root.explosion_arch;
            if explosion != 0
                && let Some(e) = data.archetypes.explosions.get(&explosion)
            {
                out.int(0x6cf, e.hull_damage);
                out.int(0x6d0, energy(factor, e.hull_damage, e.energy_damage));
                out.int_unit(0x6d5, e.radius, 0x6df);
            }
        }
        EquipmentKind::CounterMeasure {
            range,
            diversion_pctg,
            ..
        } => counter_measure_lines(&mut out, *range, *diversion_pctg),
        _ => return EquipStats::Plain,
    }
    EquipStats::Table { lines: out.lines }
}

/// The launcher's projectile archetype (`GetEquipmentByName`), none
/// without one.
fn projectile(data: &GameData, id: u32) -> Option<&Equipment> {
    if id == 0 {
        return None;
    }
    data.archetypes.equipment.get(&id)
}

/// `BuildCounterMeasureStats`.
fn counter_measure_lines(out: &mut Lines, range: f32, diversion_pctg: i32) {
    out.int_unit(0x6d6, range, 0x6df);
    out.push(0x6d7, StatValue::Percent(diversion_pctg));
}

/// `BuildGun`: the class and level of its highest hardpoint type, then,
/// with a munition for its projectile, the damage, the ranges, the refire
/// rate and the power use (unguided) or the turn rate (guided).
fn gun_lines(
    data: &GameData,
    out: &mut Lines,
    gun: &game_sim::data::archetype::equipment::Gun,
    factor: f32,
) {
    out.class_and_level(max_gun_hp_type(&gun.hp_gun_types));
    let launcher = &gun.launcher;
    let Some(Equipment {
        root,
        kind: EquipmentKind::Munition(munition),
        ..
    }) = projectile(data, launcher.projectile_archetype)
    else {
        return;
    };
    let (explosion_hull, explosion_energy) = explosion_damage(data, root.explosion_arch);
    let hull = add(explosion_hull, munition.hull_damage);
    let energy_total = energy(factor, hull, add(explosion_energy, munition.energy_damage));
    out.int(0x6cf, hull);
    out.int(0x6d0, energy_total);

    let muzzle = launcher.muzzle_velocity;
    #[allow(clippy::cast_possible_truncation)]
    let simple_range = (f64::from(munition.projectile.lifetime) * f64::from(muzzle)) as f32;
    let mut first = simple_range;
    let mut second = muzzle;
    if munition.motor != 0
        && let Some(motor) = data.archetypes.motors.get(&munition.motor)
        && motor.lifetime > 0.0
    {
        #[allow(clippy::cast_possible_truncation)]
        let guided = (f64::from(munition.seeker_range)
            + (f64::from(motor.lifetime) - f64::from(motor.delay)) * f64::from(motor.accel)
            + f64::from(muzzle)) as f32;
        first = munition.seeker_range;
        second = guided;
    }
    out.int_unit(0x6d1, first, 0x6df);
    out.int_unit(0x6d2, second, 0x6e0);

    let refire = if launcher.refire_delay > 0.0 {
        #[allow(clippy::cast_possible_truncation)]
        let r = (1.0 / f64::from(launcher.refire_delay)) as f32;
        r
    } else {
        0.0
    };
    out.push(0x6d3, StatValue::Float2(refire));
    if munition.seeker == 0 {
        out.int(0x6d4, launcher.power_usage);
    } else {
        out.push(0x3d1, StatValue::Float2(munition.max_angular_velocity));
    }
}

/// `GetIdsStringWWithRawFallback(ids, buffer, 0xff)`.
fn ids_text(catalogs: &TextCatalogs, ids: u32) -> Vec<u16> {
    let mut buf = [0u16; 0xff];
    let n = catalogs.string_with_card_fallback_into(ids, &mut buf);
    buf[..n].to_vec()
}

/// A value's text (`EmitIntNewline` and its kin).
fn value_text(catalogs: &TextCatalogs, value: StatValue) -> Vec<u16> {
    let ascii = |s: String| -> Vec<u16> { s.encode_utf16().collect() };
    match value {
        StatValue::Int(v) => ascii(format!("{v}\n")),
        StatValue::IntUnit(v, unit) => {
            let mut text = ascii(v.to_string());
            text.extend(ids_text(catalogs, unit));
            text.push(u16::from(b'\n'));
            text
        }
        StatValue::Float2(v) => ascii(format!("{}\n", format_f(f64::from(v), 2))),
        StatValue::Percent(v) => ascii(format!("{v}%\n")),
    }
}

/// `BuildDealerEquipmentStatText(list, arch, labels, values)`: each line
/// (its label when `labels`, then its value when `values`, else a line
/// break) appended to `list` (`AppendTextMaybeXmlRdl`); a class without a
/// table appends one line break, no archetype nothing.
pub fn append(
    list: &mut RenderDisplayList,
    catalogs: &TextCatalogs,
    stats: &EquipStats,
    labels: bool,
    values: bool,
) {
    match stats {
        EquipStats::None => {}
        EquipStats::Plain => append_text_maybe_markup(list, &[u16::from(b'\n')], false),
        EquipStats::Table { .. } => {
            for line in stats.lines() {
                let mut text = if labels {
                    ids_text(catalogs, line.label)
                } else {
                    Vec::new()
                };
                if values {
                    text.extend(value_text(catalogs, line.value));
                } else {
                    text.push(u16::from(b'\n'));
                }
                append_text_maybe_markup(list, &text, false);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_special_bands_give_the_class_and_level() {
        assert_eq!(special_band(0x0f), Some((0x395, 0x0f)));
        assert_eq!(special_band(0x18), Some((0x395, 0x0f)));
        assert_eq!(special_band(0x23), None);
        assert_eq!(special_band(0x24), None);
        assert_eq!(special_band(0x42), Some((0x399, 0x39)));
        assert_eq!(special_band(0x43), None);
        let mut l = Lines::default();
        l.class_and_level(0x2a);
        assert_eq!(
            l.lines[0],
            Some(StatLine {
                label: 0x397,
                value: StatValue::Int(6)
            })
        );
        l.class_and_level(4);
        assert_eq!(l.len, 1, "a plain gun hardpoint has no class line");
    }

    #[test]
    fn a_gun_without_types_takes_the_tables_highest() {
        assert_eq!(max_gun_hp_type(&[]), 0x24);
        assert_eq!(max_gun_hp_type(&[0x10, 0x0f]), 0x10);
    }

    use game_sim::data::archetype::misc::{Explosion, Motor};

    fn data_with_gun(motor: bool) -> GameData {
        let mut data = GameData::default();
        data.constants.shield.hull_damage_factor = 0.5;
        let mut explosion = Explosion::new(0x900);
        explosion.hull_damage = 10.0;
        explosion.energy_damage = 4.0;
        data.archetypes.explosions.insert(0x900, explosion);
        let mut munition = Equipment::new(0x1F);
        munition.root.explosion_arch = 0x900;
        if let EquipmentKind::Munition(m) = &mut munition.kind {
            m.hull_damage = 90.5;
            m.energy_damage = 1.0;
            m.projectile.lifetime = 1.5;
            if motor {
                m.motor = 0x800;
                m.seeker = 1;
                m.seeker_range = 1000.0;
                m.max_angular_velocity = 2.25;
            }
        }
        data.archetypes.equipment.insert(0x200, munition);
        data.archetypes.motors.insert(
            0x800,
            Motor {
                nickname: 0x800,
                delay: 0.5,
                accel: 100.0,
                lifetime: 2.5,
            },
        );
        let mut gun = Equipment::new(0x11);
        if let EquipmentKind::Gun(g) = &mut gun.kind {
            g.launcher.projectile_archetype = 0x200;
            g.launcher.muzzle_velocity = 600.0;
            g.launcher.refire_delay = 0.25;
            g.launcher.power_usage = 12.9;
            g.hp_gun_types = vec![0x04, 0x11];
        }
        data.archetypes.equipment.insert(0x100, gun);
        data
    }

    fn table(stats: &EquipStats) -> Vec<(u32, StatValue)> {
        stats.lines().map(|l| (l.label, l.value)).collect()
    }

    /// `BuildGun`: the class of its highest hardpoint type, the damage
    /// with the explosion's, the range and speed, the refire rate and the
    /// power use.
    #[test]
    fn an_unguided_guns_lines() {
        let stats = equip_stats(&data_with_gun(false), 0x100);
        assert!(stats.has_table());
        assert_eq!(
            table(&stats),
            [
                (0x395, StatValue::Int(3)),
                (0x6cf, StatValue::Int(100)),
                // (10 + 90.5) * 0.5 + (4 + 1)
                (0x6d0, StatValue::Int(55)),
                (0x6d1, StatValue::IntUnit(900, 0x6df)),
                (0x6d2, StatValue::IntUnit(600, 0x6e0)),
                (0x6d3, StatValue::Float2(4.0)),
                (0x6d4, StatValue::Int(12)),
            ]
        );
    }

    /// A guided munition's first range is its seeker's and its second the
    /// motor's reach; the last line is the turn rate.
    #[test]
    fn a_guided_guns_ranges_and_turn_rate() {
        let stats = equip_stats(&data_with_gun(true), 0x100);
        let lines = table(&stats);
        assert_eq!(lines[3], (0x6d1, StatValue::IntUnit(1000, 0x6df)));
        // 1000 + (2.5 - 0.5) * 100 + 600
        assert_eq!(lines[4], (0x6d2, StatValue::IntUnit(1800, 0x6e0)));
        assert_eq!(lines[6], (0x3d1, StatValue::Float2(2.25)));
    }

    /// A class without a table is one line break; no archetype nothing.
    #[test]
    fn other_classes_and_unknown_archetypes() {
        let mut data = GameData::default();
        data.archetypes.equipment.insert(1, Equipment::new(0xB));
        assert_eq!(equip_stats(&data, 1), EquipStats::Plain);
        assert_eq!(equip_stats(&data, 2), EquipStats::None);
        let c = TextCatalogs::default();
        let mut list = RenderDisplayList::new();
        append(&mut list, &c, &EquipStats::None, true, true);
        assert_eq!(list, RenderDisplayList::new());
    }

    /// A countermeasure dropper shows its countermeasure's range and
    /// diversion.
    #[test]
    fn a_countermeasure_droppers_lines() {
        let mut data = GameData::default();
        let mut cm = Equipment::new(0x21);
        if let EquipmentKind::CounterMeasure {
            range,
            diversion_pctg,
            ..
        } = &mut cm.kind
        {
            *range = 750.9;
            *diversion_pctg = 30;
        }
        data.archetypes.equipment.insert(0x30, cm);
        let mut dropper = Equipment::new(0x13);
        if let EquipmentKind::CounterMeasureDropper { launcher, .. } = &mut dropper.kind {
            launcher.projectile_archetype = 0x30;
        }
        data.archetypes.equipment.insert(0x31, dropper);
        assert_eq!(
            table(&equip_stats(&data, 0x31)),
            [
                (0x6d6, StatValue::IntUnit(750, 0x6df)),
                (0x6d7, StatValue::Percent(30)),
            ]
        );
    }

    #[test]
    fn the_values_print_as_the_reference_formats_them() {
        let c = TextCatalogs::default();
        let text = |v| String::from_utf16(&value_text(&c, v)).unwrap();
        assert_eq!(text(StatValue::Int(-3)), "-3\n");
        assert_eq!(text(StatValue::Percent(40)), "40%\n");
        assert_eq!(text(StatValue::Float2(0.125)), "0.12\n");
        assert_eq!(text(StatValue::Float2(81.666_67)), "81.67\n");
        assert_eq!(text(StatValue::IntUnit(600, 0x6df)), "600\n");
    }
}
