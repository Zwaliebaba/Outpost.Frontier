//! The contact list's names and colours (`HUD_ContactList::Draw`,
//! `hud_contact_list.cpp:1757-2340`): what the draw reads of each row's
//! object every frame ([`RowLook`]), the name the layout pass gives a row
//! ([`row_name`]) and the label it builds for it (`ApplyRowLabel`,
//! [`ObjectLabel`]), the client object's own `Font::String` that the row's
//! name text borrows while it draws (`SwapRowLabels`).

use neuron_client::text::font::FontId;
use neuron_client::ui::controls::text_control::{ControlText, FontText};
use neuron_client::ui::tree::Ui;
use neuron_client::ui::widescreen::equivalent_surface_width;

use super::rebuild::ContactEntry;
use crate::hud::caption::{self, CaptionObject, CaptionSystem, CaptionText, VibeNames};

/// `kLabelScale`, the label's width.
pub const LABEL_SCALE: f32 = 0.16;
/// `kLabelWidthScale`, `kLabelWidthFactor`: the label's longest width is
/// the surface width times both.
const LABEL_WIDTH_SCALE: f32 = 125.0;
const LABEL_WIDTH_FACTOR: f32 = 0.00125;

/// What a ship's row reads for its name.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ShipName {
    /// `CShip::bIsPlayer`.
    pub is_player: bool,
    /// `Reputation::get_short_name` of the vibe's faction when
    /// `GetAffiliation` answers, else 0.
    pub short_name: u32,
    /// `Vibe::GetName`, `None` when it fails.
    pub names: Option<VibeNames>,
    /// `GetObjectIdsName`: the archetype's name.
    pub ids_name: u32,
    /// `TypeBits`.
    pub type_bits: u32,
}

/// What another `CSimple`'s row reads for its name.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SimpleName {
    /// `TypeBits`.
    pub type_bits: u32,
    /// `HudIsUnvisitedSolar`.
    pub unvisited: bool,
    /// `GetObjectIdsName`.
    pub ids_name: u32,
    /// A trade lane ring's caption fields (`HudBuildObjectCaption`'s
    /// reads), for its location line.
    pub caption: Option<CaptionObject>,
}

/// The object behind a row, by what names it.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum NameSource {
    /// A ship (class 0x503).
    Ship(ShipName),
    /// Another `CSimple` (class 3).
    Simple(SimpleName),
    /// An object that is not a `CSimple`.
    #[default]
    Other,
}

/// What the draw reads of a row's object each frame.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RowLook {
    /// `HudReputationColor(player, object)`.
    pub colour: u32,
    /// A ship no player flies whose vibe has no faction (`GetAffiliation`
    /// fails or answers 0xffffffff).
    pub unaffiliated_npc: bool,
    /// What names it.
    pub name: NameSource,
}

/// The name the layout pass gives a row.
#[derive(Clone, Debug, PartialEq)]
pub enum RowName {
    /// The row is left out (the next object takes it).
    Skip,
    /// The object's label (`ApplyRowLabel`) with this name, in the
    /// "PlayerName" font for a player's ship, else "HudSmall".
    Label { text: Vec<u16>, player_font: bool },
    /// The name text's own text (`SetProperty(0x1d)`).
    Text(Vec<u16>),
}

/// `IsShortNameShown`.
fn short_name_shown(short_name: u32) -> bool {
    short_name != 0 && short_name != u32::MAX && short_name != 0x30386 && short_name != 0x303b8
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

/// The faction's short name appended (`IdsInto(.., 0x80)`); a name that is
/// then one space is emptied. Answers whether it was kept.
fn push_short_name(name: &mut Vec<u16>, short_name: u32, text: &mut dyn CaptionText) -> bool {
    name.extend(caption::ids_into(text, short_name, 0x80));
    if name.as_slice() == [u16::from(b' ')] {
        name.clear();
        false
    } else {
        true
    }
}

/// The layout pass's name of a row whose object is `look` (`None`: gone,
/// a waypoint's row): `player` is the player's object id and `own_name`
/// the player's character name (`GetPlayerCharacterNamebaseline`);
/// `waypoints` the player's waypoints' `AutoId`s, in order.
#[must_use]
pub fn row_name(
    entry: &ContactEntry,
    look: Option<&RowLook>,
    player: u32,
    own_name: &[u16],
    system: Option<CaptionSystem>,
    waypoints: &[i32],
    text: &mut dyn CaptionText,
) -> RowName {
    let mut name: Vec<u16> = Vec::new();
    let Some(look) = look else {
        // A player waypoint's row: "Player Waypoint %d" (ids 0x444 as the
        // format, 0x40 characters) with its record's `AutoId`, or ids 0x442
        // past the list; the best path's: ids 0x443; a gone object's "???".
        if entry.kind == 4 {
            match usize::try_from(entry.index)
                .ok()
                .and_then(|i| waypoints.get(i))
            {
                Some(&auto_id) => {
                    let format = caption::ids_into(text, 0x444, 0x40);
                    name = crate::neuronet::navmap::format_number(&format, auto_id);
                    name.truncate(0xff);
                }
                None => name = caption::ids_into(text, 0x442, 0xff),
            }
        } else if entry.kind == 3 {
            name = caption::ids_into(text, 0x443, 0xff);
        } else {
            name = wide("???");
        }
        return RowName::Text(name);
    };
    let mut named = false;
    // The `CSimple` the second half reads: the ship itself for a ship.
    let simple = match &look.name {
        NameSource::Ship(ship) => {
            let mut own = false;
            if !ship.is_player && !entry.watch_listed {
                // An NPC: the faction's short name, then the pilot's
                // second name, or else the ship type's name.
                let pilot = ship
                    .names
                    .as_ref()
                    .filter(|n| n.name1.mad_lib_id == 0 && n.name2.mad_lib_id != 0);
                if let Some(names) = pilot {
                    if short_name_shown(ship.short_name) {
                        name.extend(caption::ids_into(text, ship.short_name, 0x80));
                        name.extend(wide(" - "));
                    }
                    name.extend(text.fmt(&names.name2, 0xff));
                    named = true;
                } else {
                    if short_name_shown(ship.short_name) {
                        named = push_short_name(&mut name, ship.short_name, text);
                    }
                    if named {
                        name.extend(wide(" - "));
                    }
                    name.extend(caption::ids_into(text, ship.ids_name, 0x80));
                }
            } else {
                // A player, or a watched NPC.
                if entry.watch_listed
                    && short_name_shown(ship.short_name)
                    && push_short_name(&mut name, ship.short_name, text)
                {
                    name.extend(wide(" - "));
                    named = true;
                }
                if entry.id == player {
                    name.extend_from_slice(own_name);
                    own = true;
                } else if let Some(names) = &ship.names {
                    name.extend_from_slice(&names.display_name);
                    named = true;
                }
            }
            if own || named {
                return RowName::Label {
                    text: name,
                    player_font: ship.is_player,
                };
            }
            Some(SimpleName {
                type_bits: ship.type_bits,
                unvisited: false,
                ids_name: ship.ids_name,
                caption: None,
            })
        }
        NameSource::Simple(s) => Some(s.clone()),
        NameSource::Other => None,
    };
    // Not a ship, or a ship without a name.
    if matches!(entry.kind, 0 | 8 | 9) {
        return RowName::Skip;
    }
    let Some(simple) = simple else {
        if !named {
            name.extend(wide("???"));
        }
        return RowName::Text(name);
    };
    if entry.kind == 0xa && simple.type_bits & 0x7f_0000 != 0 {
        return RowName::Skip;
    }
    if simple.unvisited {
        // An unvisited solar shows its type only, in the name text.
        name.extend(caption::ids_into(
            text,
            caption::object_type_ids(simple.type_bits),
            0x80,
        ));
        return RowName::Text(name);
    }
    if simple.type_bits & 0x80 != 0 {
        // A trade lane ring: its location line.
        match simple
            .caption
            .as_ref()
            .and_then(|c| caption::build(c, 1, false, system, text))
        {
            Some(line) => name = line,
            None => name.extend(caption::ids_into(text, simple.ids_name, 0x80)),
        }
    } else {
        name.extend(caption::ids_into(text, simple.ids_name, 0x80));
    }
    RowName::Label {
        text: name,
        player_font: false,
    }
}

/// The client object's label (`Font::String` at +0x48) with its flag 3 and
/// the surface width it was made for (+0x7c).
pub struct ObjectLabel {
    pub text: Box<dyn ControlText>,
    pub surface_width: i32,
}

impl Default for ObjectLabel {
    fn default() -> Self {
        Self {
            text: Box::new(FontText::default()),
            surface_width: 0,
        }
    }
}

impl std::fmt::Debug for ObjectLabel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ObjectLabel")
            .field("text", &self.text.text().map(String::from_utf16_lossy))
            .field("surface_width", &self.surface_width)
            .finish()
    }
}

impl ObjectLabel {
    /// `GetFlag3IfSurfaceWidthUnchanged`: the label is still good.
    #[must_use]
    pub fn valid(&self, ui: &Ui) -> bool {
        self.surface_width == ui.camera.surface.width
    }
}

/// The width `IFont::MeasureString` gives `text` in `font` (0 without the
/// font system).
fn measure(ui: &mut Ui, font: Option<FontId>, text: &[u16]) -> i32 {
    match (ui.fonts.as_mut(), font) {
        (Some(sys), Some(id)) => match sys.font_cx(id) {
            Some((f, mut cx)) => f.measure_string(&mut cx, Some(text)).0,
            None => 0,
        },
        _ => 0,
    }
}

/// `ApplyRowLabel(gameobj, font, name)`: the label flagged (made for the
/// surface's width), given the font, scaled, the name cut from its end
/// while its measured width is above the limit (the 4:3 equivalent of
/// the surface's width times 125 times 0.00125), then set.
pub fn apply_row_label(ui: &mut Ui, label: &mut ObjectLabel, font: Option<FontId>, name: &[u16]) {
    label.surface_width = ui.camera.surface.width;
    label.text.set_font(ui, font);
    label.text.set_scale(ui, LABEL_SCALE, -1.0);
    let mut name = name.to_vec();
    #[allow(clippy::cast_possible_truncation)]
    let limit = (equivalent_surface_width(&ui.camera.surface)
        * f64::from(LABEL_WIDTH_SCALE)
        * f64::from(LABEL_WIDTH_FACTOR)) as f32;
    let mut width = measure(ui, font, &name);
    // The width is measured unsigned; the loop leaves once it is not above
    // the limit.
    while f64::from(width.cast_unsigned()) > f64::from(limit) {
        let last = name.len().saturating_sub(1);
        if last == 0 {
            break;
        }
        name.truncate(last);
        width = measure(ui, font, &name);
    }
    label.text.set_text(ui, Some(&name));
}

#[cfg(test)]
mod tests {
    use game_sim::protocol::fmtstr::FmtStr;

    use super::*;
    use crate::hud::contact_list::rebuild::ContactObject;

    struct Table;

    impl CaptionText for Table {
        fn ids(&mut self, ids: u32) -> Vec<u16> {
            wide(match ids {
                0x442 => "Waypoint",
                0x443 => "Best Path",
                0x444 => "Player Waypoint %d",
                0x4a2 => "Unknown Station",
                10 => "Police",
                11 => " ",
                50 => "Defender",
                60 => "Newark Station",
                70 => "Trade Lane",
                _ => "",
            })
        }
        fn fmt(&mut self, fmt: &FmtStr, chars: usize) -> Vec<u16> {
            let mut out = wide(&format!("<{}>", fmt.mad_lib_id));
            out.truncate(chars - 1);
            out
        }
    }

    fn entry(kind: i32) -> ContactEntry {
        ContactEntry {
            kind,
            object: Some(ContactObject::default()),
            id: 7,
            ..ContactEntry::default()
        }
    }

    fn ship(short_name: u32, names: Option<VibeNames>) -> RowLook {
        RowLook {
            name: NameSource::Ship(ShipName {
                short_name,
                names,
                ids_name: 50,
                type_bits: 0x1_0000,
                ..ShipName::default()
            }),
            ..RowLook::default()
        }
    }

    fn pilot() -> Option<VibeNames> {
        Some(VibeNames {
            name2: FmtStr::new(0x3f23),
            ..VibeNames::default()
        })
    }

    fn name(entry: &ContactEntry, look: Option<&RowLook>) -> RowName {
        row_name(entry, look, 1, &wide("Trent"), None, &[3, 8], &mut Table)
    }

    fn label(text: &str, player_font: bool) -> RowName {
        RowName::Label {
            text: wide(text),
            player_font,
        }
    }

    /// A player waypoint's row is "Player Waypoint %d" with its record's
    /// `AutoId`, "Waypoint" (ids 0x442) past the list; the best path's
    /// "Best Path"; a gone object's "???".
    #[test]
    fn the_waypoint_rows_are_named() {
        let row = |kind: i32, index: i32| ContactEntry {
            kind,
            index,
            ..ContactEntry::default()
        };
        let text = |s: &str| RowName::Text(wide(s));
        assert_eq!(name(&row(4, 1), None), text("Player Waypoint 8"));
        assert_eq!(name(&row(4, 2), None), text("Waypoint"));
        assert_eq!(name(&row(3, 0), None), text("Best Path"));
        assert_eq!(name(&row(5, 0), None), text("???"));
    }

    #[test]
    fn an_npc_ship_is_its_faction_and_pilot() {
        assert_eq!(
            name(&entry(5), Some(&ship(10, pilot()))),
            label("Police - <16163>", false)
        );
        // A hidden short name leaves the pilot alone.
        assert_eq!(
            name(&entry(5), Some(&ship(0x30386, pilot()))),
            label("<16163>", false)
        );
        // Without a pilot's second name: the faction and the ship type.
        assert_eq!(
            name(&entry(5), Some(&ship(10, None))),
            label("Police - Defender", false)
        );
        // A one-space short name is not a name: the ship type's name, and
        // the unnamed ship falls to the simple path, which adds it again.
        assert_eq!(
            name(&entry(5), Some(&ship(11, None))),
            label("DefenderDefender", false)
        );
        // An unnamed fighter, freighter or transport's row is left out.
        for kind in [0, 8, 9] {
            assert_eq!(name(&entry(kind), Some(&ship(11, None))), RowName::Skip);
        }
    }

    #[test]
    fn a_player_ship_is_its_display_name_and_the_own_row_the_character() {
        let mut look = ship(10, pilot());
        if let NameSource::Ship(s) = &mut look.name {
            s.is_player = true;
            s.names.as_mut().unwrap().display_name = wide("Juni");
        }
        assert_eq!(name(&entry(0xe), Some(&look)), label("Juni", true));
        let own = ContactEntry {
            id: 1,
            ..entry(0xf)
        };
        assert_eq!(name(&own, Some(&look)), label("Trent", true));
    }

    #[test]
    fn solars_rings_and_the_rest() {
        let solar = |unvisited: bool, type_bits: u32| RowLook {
            name: NameSource::Simple(SimpleName {
                type_bits,
                unvisited,
                ids_name: 60,
                caption: None,
            }),
            ..RowLook::default()
        };
        assert_eq!(
            name(&entry(2), Some(&solar(false, 0x4))),
            label("Newark Station", false)
        );
        assert_eq!(
            name(&entry(2), Some(&solar(true, 0x4))),
            RowName::Text(wide("Unknown Station"))
        );
        // A ring without a caption takes its name.
        assert_eq!(
            name(&entry(7), Some(&solar(false, 0x80))),
            label("Newark Station", false)
        );
        let ring = RowLook {
            name: NameSource::Simple(SimpleName {
                type_bits: 0x80,
                ids_name: 70,
                caption: Some(CaptionObject {
                    type_bits: 0x80,
                    ids_name: 70,
                    ..CaptionObject::default()
                }),
                ..SimpleName::default()
            }),
            ..RowLook::default()
        };
        // The plain caption of a ring outside any faction: its location
        // line, the sector alone here.
        assert!(matches!(
            name(&entry(7), Some(&ring)),
            RowName::Label { .. }
        ));
        assert_eq!(
            name(&entry(2), Some(&RowLook::default())),
            RowName::Text(wide("???"))
        );
        assert_eq!(name(&entry(1), None), RowName::Text(wide("???")));
        assert_eq!(name(&entry(3), None), RowName::Text(wide("Best Path")));
    }
}
