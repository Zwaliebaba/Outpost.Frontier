//! `HudBuildObjectCaption` (`hud_target.cpp:997-1243`) with its helpers
//! (`HudObjectKindIds`, `HudCaptionPlain`, `HudCaptionLocationTail`,
//! `HudCaptionAppendLocation`, `HudCaptionAppendLootCount`,
//! `NavMapSectorName`): an object's caption, its name line (mode 0), its
//! location line (mode 1) or both (mode 2), over a [`CaptionObject`] the
//! caller reads from the client's objects and the world, with the text
//! lookups of a [`CaptionText`].

use game_sim::protocol::fmtstr::FmtStr;
use neuron_client::ui::tree::Ui;
use neuron_core::math::Vector;

/// `G_NnTextScratchCapacity`: the caption's scratch lines, in characters.
pub const SCRATCH_CAPACITY: usize = 0x1000;

/// The text lookups the caption makes.
pub trait CaptionText {
    /// `GetIdsStringWWithRawFallback(ids)`.
    fn ids(&mut self, ids: u32) -> Vec<u16>;
    /// `FmtStrSprintf(fmt, buffer, chars)`.
    fn fmt(&mut self, fmt: &FmtStr, chars: usize) -> Vec<u16>;
}

/// [`CaptionText`] over the interface's string table.
pub struct UiText<'a>(pub &'a Ui);

impl CaptionText for UiText<'_> {
    fn ids(&mut self, ids: u32) -> Vec<u16> {
        self.0.ids_string(ids)
    }
    fn fmt(&mut self, fmt: &FmtStr, chars: usize) -> Vec<u16> {
        crate::neuronet::news::fmt_sprintf(self.0, fmt, chars)
    }
}

/// `Reputation::Vibe::GetName` of an object's vibe: the two names and the
/// display name (an NPC's is empty until `SendServerSetReputation` writes the
/// printed second name, as `Vibe::Set` does in single player).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct VibeNames {
    pub name1: FmtStr,
    pub name2: FmtStr,
    pub display_name: Vec<u16>,
}

/// `GetIdsStringWWithRawFallback` into a buffer of `chars` characters:
/// the text cut one short of it.
pub fn ids_into(text: &mut dyn CaptionText, ids: u32, chars: usize) -> Vec<u16> {
    let mut out = text.ids(ids);
    out.truncate(chars.saturating_sub(1));
    out
}

/// What the caption reads of an object.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CaptionObject {
    /// `CSimple::TypeBits`.
    pub type_bits: u32,
    /// `GetObjectIdsName`: a ship's archetype's `ids_name`, any other
    /// object's own (`CSimple::get_name`).
    pub ids_name: u32,
    /// The client object is watch-listed (+0xa8); none is yet (D2003).
    pub watched: bool,
    /// A `CEqObj` (class 0x103).
    pub eq_obj: bool,
    /// `Vibe::GetAffiliation` of its vibe, `None` when it fails or gives
    /// no group.
    pub affiliation: Option<u32>,
    /// `Reputation::get_short_name` of the affiliation.
    pub short_name: u32,
    /// `DockingBaseId` (+0x160).
    pub docking_base: u32,
    /// The `ids_name` of the solar whose base is the object's docking
    /// point's (+0x164), for a type 0x20 object; `None` without one.
    pub owner_ids_name: Option<u32>,
    /// `HudTradelaneCaption`'s two space names in the caption's order (the
    /// lane's first and last rings', swapped on the far side), for a ring.
    pub tradelane: Option<(u32, u32)>,
    /// A loot object's unit count (`CLoot::Units`).
    pub loot_units: Option<u32>,
    /// The object's position (`WorldPosition`), for the sector.
    pub position: Vector,
    /// `Vibe::GetName` of a `CEqObj`'s vibe (`VibeId`, +0x104), `None`
    /// when it fails.
    pub names: Option<VibeNames>,
    /// `CEqObj::OwnerPlayer`: the player who flies it, 0 for an NPC.
    pub owner_player: u32,
}

/// The system the location names: its `strid_name` and nav map scale
/// (`Universe::get_system(GetPlayerStarSystemIdbaseline())`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CaptionSystem {
    pub strid_name: u32,
    pub nav_map_scale: f32,
}

/// `HudObjectKindIds`.
#[must_use]
pub fn object_kind_ids(type_bits: u32) -> u32 {
    const TABLE: [(u32, u32); 13] = [
        (0x1, 0x563),
        (0x2, 0x44b),
        (0x4, 0x564),
        (0x8, 0x565),
        (0x8010, 0x566),
        (0x20, 0x567),
        (0x40, 0x568),
        (0x80, 0x4fa),
        (0x100, 0x44c),
        (0x200, 0x442),
        (0x400, 0x56a),
        (0x800, 0x56b),
        (0x1000, 0x56c),
    ];
    for (bit, ids) in TABLE {
        if type_bits & bit != 0 {
            return ids;
        }
    }
    if type_bits & 0x2000 != 0 { 0x56d } else { 0 }
}

/// `HudObjectTypeIds`: an unvisited solar's type caption.
#[must_use]
pub fn object_type_ids(type_bits: u32) -> u32 {
    if type_bits & 0x1 != 0 {
        0x4a0
    } else if type_bits & 0x2 != 0 {
        0x4a1
    } else if type_bits & 0x4 != 0 {
        0x4a2
    } else if type_bits & 0x8010 != 0 {
        0x4a3
    } else if type_bits & 0x40 != 0 {
        0x4a4
    } else if type_bits & 0x80 != 0 {
        0x4a5
    } else if type_bits & 0x100 != 0 {
        0x4a6
    } else {
        0x4a7
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

/// The builder's two scratch lines and the string table.
struct Builder<'a> {
    line: Vec<u16>,
    text: &'a mut dyn CaptionText,
    system: Option<CaptionSystem>,
}

impl Builder<'_> {
    /// `GetIdsStringWWithRawFallback` appended.
    fn push_ids(&mut self, ids: u32) {
        let text = self.text.ids(ids);
        self.line.extend(text);
    }

    /// `HudCaptionAppendLocation`: the system's name and ids 0x561, then
    /// the nav map sector.
    fn push_location(&mut self, o: &CaptionObject) {
        let scale = match self.system {
            Some(s) => {
                self.push_ids(s.strid_name);
                self.push_ids(0x561);
                s.nav_map_scale
            }
            None => 1.0,
        };
        let sector = sector_name(o.position, scale, self.text);
        self.line.extend(sector);
    }

    /// `HudCaptionLocationTail`.
    fn location_tail(&mut self, o: &CaptionObject, mode: i32) -> Option<Vec<u16>> {
        if mode == 2 {
            self.line.extend(wide("\n"));
            self.push_location(o);
        } else if mode == 1 {
            self.push_location(o);
        }
        Some(std::mem::take(&mut self.line))
    }

    /// `HudCaptionAppendLootCount`.
    fn push_loot_count(&mut self, o: &CaptionObject) {
        if let Some(units) = o.loot_units
            && units > 1
        {
            self.line.extend(wide(&format!(" ({units})")));
        }
    }

    /// `HudCaptionPlain`.
    fn plain(&mut self, o: &CaptionObject, mode: i32) -> Option<Vec<u16>> {
        if mode == 0 || mode == 2 {
            self.line.clear();
            self.push_ids(o.ids_name);
        }
        if o.type_bits != 0x1000_0000 {
            return self.location_tail(o, mode);
        }
        if mode != 0 && mode != 2 {
            return None;
        }
        self.push_loot_count(o);
        Some(std::mem::take(&mut self.line))
    }
}

/// The band [`sector_name`] gives a coordinate: the first of eight bounds
/// from -99999 in steps of 33333 that the coordinate is below, 8 past them.
pub(crate) fn sector_band(coord: f32) -> u32 {
    let mut bound = -99_999.0_f32;
    for band in 0..8 {
        if coord < bound {
            return band;
        }
        bound += 33_333.0;
    }
    8
}

/// `NavMapSectorName(pos, out)` (`hud_target.cpp:811-859`): ids 0x54d's
/// format ("Sector %s%s") with the caption of the row band of
/// `z * scale + 2700` (ids 0x515 + band) and of the column band of
/// `x * scale` (ids 0x506 + band), in buffers of 0x40 and 0x10 characters.
fn sector_name(pos: Vector, scale: f32, text: &mut dyn CaptionText) -> Vec<u16> {
    let row_coord = (f64::from(scale) * f64::from(pos.z) + 2700.0) as f32;
    let column_coord = (f64::from(scale) * f64::from(pos.x)) as f32;
    let mut format = text.ids(0x54d);
    format.truncate(0x3f);
    let mut row = text.ids(0x515 + sector_band(row_coord));
    let mut column = text.ids(0x506 + sector_band(column_coord));
    row.truncate(0x0f);
    column.truncate(0x0f);
    crate::neuronet::arrival_text::format_strings(&format, &[&row, &column])
}

/// `HudBuildObjectCaption(object, out, mode, faction_short_name)`: `None`
/// where the reference answers false. A `CEqObj` with ship type bits
/// (0x7f0000) is named by its reputation instance's names
/// (`Vibe::GetName`): the first name as the name line, the second (after
/// the faction's short name when there is no first name) or the player's
/// display name as the location line.
pub fn build(
    o: &CaptionObject,
    mode: i32,
    faction_short_name: bool,
    system: Option<CaptionSystem>,
    text: &mut dyn CaptionText,
) -> Option<Vec<u16>> {
    let mut b = Builder {
        line: Vec::new(),
        text,
        system,
    };
    let bits = o.type_bits;
    let name = o.ids_name;
    let watched = o.watched && bits & 0xfdff != 0;
    if (bits & 0x8000 != 0 || watched) && name != 0 {
        if mode == 0 || mode == 2 {
            b.push_ids(name);
        }
        return b.location_tail(o, mode);
    }
    if !o.eq_obj {
        if name == 0 {
            return None;
        }
        return b.plain(o, mode);
    }
    let Some(_affiliation) = o.affiliation else {
        if name == 0 {
            return None;
        }
        if bits & 0x7f_0000 == 0 {
            return b.plain(o, mode);
        }
        if mode != 1 && mode != 2 {
            return None;
        }
        // A player's display name, when the instance has one, is the whole
        // caption (`GetName`'s display name is never null on success).
        return match &o.names {
            Some(names) if o.owner_player != 0 => Some(names.display_name.clone()),
            _ => None,
        };
    };
    let short = o.short_name;
    if bits & 0x7f_0000 != 0
        && let Some(names) = &o.names
    {
        let no_name1 = names.name1.mad_lib_id == 0;
        if mode == 0 || mode == 2 {
            if !no_name1 {
                b.line = b.text.fmt(&names.name1, SCRATCH_CAPACITY);
            }
            if mode == 2 && !no_name1 {
                b.line.extend(wide("\n"));
            }
        }
        if mode == 1 || mode == 2 {
            if o.owner_player != 0 {
                b.line.extend_from_slice(&names.display_name);
            } else {
                if no_name1 && short != 0 && short != u32::MAX && faction_short_name {
                    let short_text = ids_into(b.text, short, 0x80);
                    // JA on length > 1, else a first character other than
                    // ' ' (an empty text is appended too).
                    if short_text.len() > 1 || short_text.first() != Some(&u16::from(b' ')) {
                        b.line.extend(short_text);
                        b.line.extend(wide(" - "));
                    }
                }
                let second = b.text.fmt(&names.name2, SCRATCH_CAPACITY);
                b.line.extend(second);
            }
        }
        return Some(b.line);
    }
    // Without the instance's names the base captions follow.
    if o.docking_base != 0 && short != 0 {
        if mode == 0 || mode == 2 {
            b.push_ids(short);
            b.push_ids(0x562);
            if mode == 2 {
                b.line.extend(wide("\n"));
            }
        }
        if mode == 1 || mode == 2 {
            b.push_ids(name);
        }
        return Some(b.line);
    }
    let kind = object_kind_ids(bits);
    let second = if kind != 0 { kind } else { name };
    if mode == 0 || mode == 2 {
        let first = if bits & 0x20 != 0 {
            o.owner_ids_name.unwrap_or(short)
        } else {
            short
        };
        b.line.clear();
        b.push_ids(first);
        b.line.push(u16::from(b' '));
        b.push_ids(second);
    }
    if bits == 0x1000_0000 {
        if mode != 0 && mode != 2 {
            return None;
        }
        b.push_loot_count(o);
        return Some(b.line);
    }
    if mode == 2 {
        b.line.extend(wide("\n"));
    } else if mode != 1 {
        return Some(b.line);
    }
    if bits & 0x80 != 0
        && let Some((first, second)) = o.tradelane
        && let Some(caption) = tradelane_caption(first, second, b.text)
    {
        b.line.extend(caption);
        return Some(b.line);
    }
    if bits & 0x8c0 != 0 {
        b.push_ids(name);
        return Some(b.line);
    }
    b.push_location(o);
    Some(b.line)
}

/// `HudTradelaneCaption`'s text: the first space name, "->", the second,
/// each read through 0xff characters; `None` when either is 0 or the
/// text would reach the scratch's capacity.
fn tradelane_caption(first: u32, second: u32, text: &mut dyn CaptionText) -> Option<Vec<u16>> {
    if first == 0 || second == 0 {
        return None;
    }
    let mut a = text.ids(first);
    a.truncate(0xfe);
    let mut out = a;
    out.extend(wide("->"));
    let mut c = text.ids(second);
    c.truncate(0xfe);
    out.extend(c);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    use game_sim::protocol::fmtstr::FmtValue;

    /// A string table, with `FmtStrSprintf`'s `%s<n>` escapes.
    pub(crate) struct Table;

    impl CaptionText for Table {
        fn ids(&mut self, ids: u32) -> Vec<u16> {
            let text = match ids {
                0x4fa => "Trade Lane Ring",
                0x562 => " Base",
                0x3f23 => "%s0 %s1",
                0x3f24 => "%s0 %s1-%d0",
                10 => "Police",
                11 => "Interspace",
                12 => " ",
                20 => "Planet Whiteharbor",
                21 => "West Point",
                30 => "Newark Station",
                40 => "Juni",
                41 => "Hatcher",
                42 => "Alpha",
                50 => "Defender",
                0x54d => "Sector %s%s",
                0x506..=0x50e => {
                    return wide(
                        &char::from(b'A' + u8::try_from(ids - 0x506).unwrap()).to_string(),
                    );
                }
                0x515..=0x51d => return wide(&(ids - 0x515 + 1).to_string()),
                _ => "",
            };
            wide(text)
        }
        fn fmt(&mut self, fmt: &FmtStr, chars: usize) -> Vec<u16> {
            let template = String::from_utf16_lossy(&self.ids(fmt.mad_lib_id));
            let mut out = String::new();
            let mut it = template.chars();
            while let Some(c) = it.next() {
                if c != '%' {
                    out.push(c);
                    continue;
                }
                let code = it.next().unwrap_or(' ');
                let index = it.next().and_then(|d| d.to_digit(10)).unwrap_or(0);
                for v in &fmt.values {
                    if let FmtValue::Value { tag, flags, value } = v
                        && u32::from(*flags) == index
                        && *tag == code as u16
                    {
                        out.push_str(&if code == 's' {
                            String::from_utf16_lossy(&self.ids(*value))
                        } else {
                            value.to_string()
                        });
                    }
                }
            }
            let mut units = wide(&out);
            units.truncate(chars - 1);
            units
        }
    }

    fn s(text: &[u16]) -> String {
        String::from_utf16_lossy(text)
    }

    #[test]
    fn a_ring_is_named_by_faction_and_kind_and_located_by_its_lane() {
        let ring = CaptionObject {
            type_bits: 0x80,
            ids_name: 99,
            eq_obj: true,
            affiliation: Some(1),
            short_name: 10,
            tradelane: Some((20, 21)),
            ..CaptionObject::default()
        };
        let mut ids = Table;
        assert_eq!(
            s(&build(&ring, 0, true, None, &mut ids).unwrap()),
            "Police Trade Lane Ring"
        );
        assert_eq!(
            s(&build(&ring, 1, true, None, &mut ids).unwrap()),
            "Planet Whiteharbor->West Point"
        );
    }

    #[test]
    fn a_docked_station_is_its_faction_base_at_its_name() {
        let station = CaptionObject {
            type_bits: 0x100,
            ids_name: 30,
            eq_obj: true,
            affiliation: Some(2),
            short_name: 11,
            docking_base: 5,
            ..CaptionObject::default()
        };
        let mut ids = Table;
        assert_eq!(
            s(&build(&station, 0, true, None, &mut ids).unwrap()),
            "Interspace Base"
        );
        assert_eq!(
            s(&build(&station, 1, true, None, &mut ids).unwrap()),
            "Newark Station"
        );
    }

    /// An NPC fighter's names as `BuildNpcName` makes them: a named
    /// leader's designation first, the pilot's first and last name second.
    fn pilot(first: Option<u32>) -> CaptionObject {
        let mut name1 = FmtStr::new(0);
        if let Some(desig) = first {
            name1 = FmtStr::new(0x3f24);
            name1.append_string(10);
            name1.append_string(desig);
            name1.append_int(3);
        }
        let mut name2 = FmtStr::new(0x3f23);
        name2.append_string(40);
        name2.append_string(41);
        CaptionObject {
            type_bits: 0x1_0000,
            ids_name: 50,
            eq_obj: true,
            affiliation: Some(1),
            short_name: 10,
            names: Some(VibeNames {
                name1,
                name2,
                display_name: Vec::new(),
            }),
            ..CaptionObject::default()
        }
    }

    #[test]
    fn an_npc_ship_is_named_by_its_reputation_instance() {
        let mut t = Table;
        // No first name: an empty name line, the faction's short name and
        // the pilot as the location line.
        let ship = pilot(None);
        assert_eq!(s(&build(&ship, 0, true, None, &mut t).unwrap()), "");
        assert_eq!(
            s(&build(&ship, 1, true, None, &mut t).unwrap()),
            "Police - Juni Hatcher"
        );
        assert_eq!(
            s(&build(&ship, 1, false, None, &mut t).unwrap()),
            "Juni Hatcher"
        );
        assert_eq!(
            s(&build(&ship, 2, true, None, &mut t).unwrap()),
            "Police - Juni Hatcher"
        );
        // A one-space short name is left out.
        let spaced = CaptionObject {
            short_name: 12,
            ..pilot(None)
        };
        assert_eq!(
            s(&build(&spaced, 1, true, None, &mut t).unwrap()),
            "Juni Hatcher"
        );
        // A leader: the designation, then the pilot without the faction.
        let leader = pilot(Some(42));
        assert_eq!(
            s(&build(&leader, 0, true, None, &mut t).unwrap()),
            "Police Alpha-3"
        );
        assert_eq!(
            s(&build(&leader, 1, true, None, &mut t).unwrap()),
            "Juni Hatcher"
        );
        assert_eq!(
            s(&build(&leader, 2, true, None, &mut t).unwrap()),
            "Police Alpha-3\nJuni Hatcher"
        );
    }

    #[test]
    fn a_player_ship_is_named_by_its_display_name() {
        let mut t = Table;
        let mut ship = pilot(None);
        ship.owner_player = 1;
        ship.names.as_mut().unwrap().display_name = wide("Trent");
        assert_eq!(s(&build(&ship, 1, true, None, &mut t).unwrap()), "Trent");
        // Without a faction only the display name answers, and only for
        // the location line.
        ship.affiliation = None;
        assert_eq!(build(&ship, 0, true, None, &mut t), None);
        assert_eq!(s(&build(&ship, 1, true, None, &mut t).unwrap()), "Trent");
        ship.owner_player = 0;
        assert_eq!(build(&ship, 1, true, None, &mut t), None);
    }

    #[test]
    fn a_ship_without_names_takes_the_base_captions() {
        let mut t = Table;
        let ship = CaptionObject {
            names: None,
            ..pilot(None)
        };
        // `HudObjectKindIds` has no ship kind: the faction and the
        // archetype's name.
        assert_eq!(
            s(&build(&ship, 0, true, None, &mut t).unwrap()),
            "Police Defender"
        );
    }

    /// `NavMapSectorName` fills "Sector %s%s" with the row band's caption
    /// (ids 0x515 + band, the numbers) and then the column band's (ids
    /// 0x506 + band, the letters), the row from `z * scale + 2700`.
    #[test]
    fn the_sector_name_takes_the_row_then_the_column_caption() {
        let name = |x: f32, z: f32, scale: f32| {
            String::from_utf16(&sector_name(Vector::new(x, 0.0, z), scale, &mut Table)).unwrap()
        };
        assert_eq!(name(0.0, 0.0, 1.0), "Sector 5E");
        assert_eq!(name(-150_000.0, -150_000.0, 1.0), "Sector 1A");
        assert_eq!(name(-40_000.0, 31_000.0, 1.0), "Sector 6C");
        assert_eq!(name(-40_000.0, 31_000.0, 0.5), "Sector 5D");
        assert_eq!(name(f32::MAX, f32::MAX, 1.0), "Sector 9I");
    }
}
