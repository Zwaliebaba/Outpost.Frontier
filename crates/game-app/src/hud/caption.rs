//! `HudBuildObjectCaption` (`hud_target.cpp:997-1243`) with its helpers
//! (`HudObjectKindIds`, `HudCaptionPlain`, `HudCaptionLocationTail`,
//! `HudCaptionAppendLocation`, `HudCaptionAppendLootCount`,
//! `NavMapSectorName`): an object's caption, its name line (mode 0), its
//! location line (mode 1) or both (mode 2), over a [`CaptionObject`] the
//! caller reads from the client's objects and the world.

use neuron_core::math::Vector;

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
    ids: &'a mut dyn FnMut(u32) -> Vec<u16>,
    system: Option<CaptionSystem>,
}

impl Builder<'_> {
    /// `GetIdsStringWWithRawFallback` appended.
    fn push_ids(&mut self, ids: u32) {
        let text = (self.ids)(ids);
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
        let sector = sector_name(o.position, scale, self.ids);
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

/// `NavMapSectorName`: ids 0x54d's format with the row letter and the
/// column number of the position's band.
fn sector_name(pos: Vector, scale: f32, ids: &mut dyn FnMut(u32) -> Vec<u16>) -> Vec<u16> {
    let row_coord = (f64::from(scale) * f64::from(pos.z) + 2700.0) as f32;
    let column_coord = (f64::from(scale) * f64::from(pos.x)) as f32;
    let band = |coord: f32| {
        let mut index = 0;
        let mut bound = -99_999.0_f32;
        while index < 8 {
            if coord < bound {
                break;
            }
            bound += 33_333.0;
            index += 1;
        }
        index
    };
    let (row, column) = (band(row_coord), band(column_coord));
    let format = ids(0x54d);
    // The format's `%c` takes the row letter, `%d` the column number.
    let mut out = Vec::new();
    let mut chars = format.iter().copied().peekable();
    while let Some(c) = chars.next() {
        if c == u16::from(b'%') {
            match chars.next() {
                Some(x) if x == u16::from(b'c') => {
                    out.push(u16::from(b'A') + u16::try_from(row).unwrap_or(0).saturating_sub(1));
                }
                Some(x) if x == u16::from(b'd') => out.extend(wide(&column.to_string())),
                Some(x) => out.push(x),
                None => {}
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// `HudBuildObjectCaption(object, out, mode, faction_short_name)`: `None`
/// where the reference answers false. A ship with ship type bits
/// (0x7f0000) is named by its reputation instance's names (`Vibe::GetName`,
/// the pilot's), which the caption does not read yet: it answers `None`
/// for them (D2004).
pub fn build(
    o: &CaptionObject,
    mode: i32,
    faction_short_name: bool,
    system: Option<CaptionSystem>,
    ids: &mut dyn FnMut(u32) -> Vec<u16>,
) -> Option<Vec<u16>> {
    let _ = faction_short_name;
    let mut b = Builder {
        line: Vec::new(),
        ids,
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
        // A player's display name (D2004).
        return None;
    };
    let short = o.short_name;
    if bits & 0x7f_0000 != 0 {
        // The reputation instance's names (D2004); the reference falls
        // through to the base captions only when `GetName` fails.
        return None;
    }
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
        && let Some(caption) = tradelane_caption(first, second, b.ids)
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
fn tradelane_caption(
    first: u32,
    second: u32,
    ids: &mut dyn FnMut(u32) -> Vec<u16>,
) -> Option<Vec<u16>> {
    if first == 0 || second == 0 {
        return None;
    }
    let mut a = ids(first);
    a.truncate(0xfe);
    let mut out = a;
    out.extend(wide("->"));
    let mut c = ids(second);
    c.truncate(0xfe);
    out.extend(c);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(ids: u32) -> Vec<u16> {
        let text = match ids {
            0x4fa => "Trade Lane Ring",
            0x562 => " Base",
            10 => "Police",
            11 => "Interspace",
            20 => "Planet Whiteharbor",
            21 => "West Point",
            30 => "Newark Station",
            _ => "",
        };
        wide(text)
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
        let mut ids = table;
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
        let mut ids = table;
        assert_eq!(
            s(&build(&station, 0, true, None, &mut ids).unwrap()),
            "Interspace Base"
        );
        assert_eq!(
            s(&build(&station, 1, true, None, &mut ids).unwrap()),
            "Newark Station"
        );
    }
}
