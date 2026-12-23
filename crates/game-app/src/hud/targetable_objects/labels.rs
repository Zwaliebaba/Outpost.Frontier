//! The strings `HudTargetableObjects::Render` draws and feeds
//! (`hud_targetable_objects.cpp`): `DrawOnScreenTarget`'s caption of the
//! target with its name cache (`NameCacheSimpleId`, `NameCacheKey848`,
//! `NameCacheKey84c`, `NameCacheTimer`) and its toughness with its key
//! (`TargetInfoKey`), and `FeedObjectToolTip`'s record of the object under
//! the cursor, over what [`LabelObject::read`] takes of an object from the
//! shared world.
//!
//! The strings are the element's `Font::String`s (`TargetNameText`,
//! `TargetInfoText`, `RangeText`, kept in [`super::draw::Captions`]),
//! which the draw swaps into the range text control (D1284).

use std::collections::BTreeMap;

use game_sim::object::{KindData, ObjHandle, World, class};
use neuron_client::text::font::FontId;
use neuron_client::ui::services::{HoverKey, ToolTipHover};
use neuron_client::ui::tree::Ui;
use neuron_core::math::Vector;

use super::draw::{Captions, e, r};
use crate::hud::caption::{
    self, CaptionObject, CaptionSystem, CaptionText, ids_into, object_type_ids,
};
use crate::hud::target_view::{SolarNames, caption_object};

/// The captions' scale (`FontStringSetScale(.., 0.171, -1.0)`).
const LABEL_WIDTH: f32 = 0.171;
/// A type 0x80 object's caption is rebuilt after 10 seconds.
const NAME_CACHE_SECONDS: f32 = 10.0;
/// The toughness shown: 0 up to 9999.
const TOUGHNESS_LIMIT: i32 = 10000;
/// The faction short names a ship's caption leaves out.
const NO_SHORT_NAMES: [u32; 4] = [0, u32::MAX, 0x30386, 0x303b8];

/// What the caption, the toughness and the tooltip read of an object.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LabelObject {
    /// `CSimple::Id`.
    pub id: u32,
    /// `CLoot::Units` of a loot object, 1 for anything else.
    pub loot_units: i32,
    /// `HudIsUnvisitedSolar` (the client keeps no watch list).
    pub unvisited: bool,
    /// A ship (class 0x503).
    pub ship: bool,
    /// A `CEqObj` with a docking base (+0x160).
    pub docked: bool,
    /// `HudBuildObjectCaption`'s reads (its type bits, `ids_name`, owner
    /// player, affiliation and short name among them).
    pub caption: CaptionObject,
    /// `get_toughness`.
    pub toughness: i32,
}

impl LabelObject {
    /// The object `h` of the shared world as the labels read it, the
    /// player at `me` in `system`; `None` when the world has no such
    /// object.
    pub fn read(
        world: &mut World,
        h: ObjHandle,
        me: Vector,
        system: u32,
        names: &mut SolarNames,
        visited: &BTreeMap<u32, u8>,
    ) -> Option<Self> {
        let mut caption = caption_object(world, h, me, system, names)?;
        let toughness = world.toughness(h);
        let o = world.get(h)?;
        let id = o.simple.id;
        let loot_units = match &o.data {
            KindData::Loot(l) if o.is(class::LOOT) => l.units.cast_signed(),
            _ => 1,
        };
        if o.is(class::LOOT) {
            // `HudCaptionAppendLootCount` reads the same units.
            caption.loot_units = Some(loot_units.cast_unsigned());
        }
        let unvisited = o.is(class::SOLAR)
            && matches!(&o.data, KindData::Solar(s)
                if (visited.get(&id).copied().unwrap_or(0) | s.visit_value) & 1 == 0);
        Some(Self {
            id,
            loot_units,
            unvisited,
            ship: o.is(class::SHIP),
            docked: caption.eq_obj && caption.docking_base != 0,
            caption,
            toughness,
        })
    }
}

/// The caption `DrawOnScreenTarget` builds for its target: the
/// `HudBuildObjectCaption` of mode 1 (with the location line) for a ship,
/// a docked `CEqObj` or the type bits 0x80 or 0x40, else of mode 0,
/// without the short name; `None` where that fails. An unvisited non-ship
/// shows its type caption (`HudObjectTypeIds`), a visited one the caption,
/// a ship "<faction short name> - " (unless its affiliation has none or one
/// of 0x30386 and 0x303b8, or a lone space) and the caption.
pub fn target_caption(
    o: &LabelObject,
    system: Option<CaptionSystem>,
    text: &mut dyn CaptionText,
) -> Option<Vec<u16>> {
    let bits = o.caption.type_bits;
    let mode = i32::from(o.ship || o.docked || bits & 0xc0 != 0);
    let caption = caption::build(&o.caption, mode, false, system, text)?;
    let mut out = Vec::new();
    if !o.ship {
        if o.unvisited {
            out = ids_into(text, object_type_ids(bits), 0x80);
        } else {
            out.extend(caption);
        }
        return Some(out);
    }
    if o.caption.affiliation.is_some() {
        out = faction_prefix(o.caption.short_name, text);
    }
    out.extend(caption);
    Some(out)
}

/// "<faction short name> - " of the name `short`, nothing for one of
/// [`NO_SHORT_NAMES`] or a lone space.
fn faction_prefix(short: u32, text: &mut dyn CaptionText) -> Vec<u16> {
    if NO_SHORT_NAMES.contains(&short) {
        return Vec::new();
    }
    let mut faction = ids_into(text, short, 0x80);
    if faction.as_slice() == [u16::from(b' ')] {
        return Vec::new();
    }
    faction.extend(" - ".encode_utf16());
    faction
}

/// The toughness text: "%d" for 0 to 9999, `None` (an empty string, the
/// key kept) otherwise.
#[must_use]
pub fn toughness_text(toughness: i32) -> Option<Vec<u16>> {
    (0..TOUGHNESS_LIMIT)
        .contains(&toughness)
        .then(|| toughness.to_string().encode_utf16().collect())
}

/// `FeedObjectToolTip(info, object, unvisited_ids)`'s record: an unvisited
/// solar its type caption (`HudObjectTypeIds`) keyed by `unvisited_ids`;
/// anything else its `HudBuildObjectCaption` (mode 2, or 1 for an object a
/// player owns, with the faction's short name) keyed by its id, with its
/// `ids_name`; `None` where the caption fails or the type has no caption.
/// The record starts as `ToolTipHoverInit` leaves it (key -1, not live).
pub fn object_tooltip(
    o: &LabelObject,
    unvisited_ids: i32,
    system: Option<CaptionSystem>,
    text: &mut dyn CaptionText,
) -> Option<ToolTipHover> {
    let mut info = ToolTipHover::default();
    info.reset();
    if o.unvisited {
        info.ids_alt = object_type_ids(o.caption.type_bits).cast_signed();
        if info.ids_alt == 0 {
            return None;
        }
        info.key = HoverKey::Ids(unvisited_ids);
        return Some(info);
    }
    let mode = if o.caption.owner_player == 0 { 2 } else { 1 };
    let caption = caption::build(&o.caption, mode, true, system, text)?;
    info.caption = Some(caption);
    info.key = HoverKey::Ids(o.id.cast_signed());
    info.ids_alt = o.caption.ids_name.cast_signed();
    Some(info)
}

/// Which of the target's captions the draw shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptionString {
    /// `TargetNameText`.
    Name,
    /// `TargetInfoText`, for a ship a player owns.
    Info,
}

/// The labels' state across frames: the caption's cache keys and timer,
/// the toughness's key, and the fonts the constructor found.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TargetLabels {
    /// `NameCacheSimpleId`, `NameCacheKey848` (loot units),
    /// `NameCacheKey84c` (visited), `NameCacheTimer`.
    pub cache_id: u32,
    pub cache_units: i32,
    pub cache_visited: i32,
    pub cache_timer: f32,
    /// `TargetInfoKey`.
    pub toughness_key: i32,
    /// `SmallFont` ("HudSmall"), `PlayerNameFont` ("PlayerName").
    pub small_font: Option<FontId>,
    pub player_name_font: Option<FontId>,
}

impl Default for TargetLabels {
    /// The constructor's keys.
    fn default() -> Self {
        Self {
            cache_id: 0,
            cache_units: -1,
            cache_visited: -1,
            cache_timer: 0.0,
            toughness_key: -1,
            small_font: None,
            player_name_font: None,
        }
    }
}

impl TargetLabels {
    /// The name label of the player's ship `id` (`NameLabels`): made once,
    /// "<faction short name> - <pilot>" in the `PlayerName` font at 0.171,
    /// and kept as it was made.
    pub fn name_label(
        &self,
        ui: &mut Ui,
        captions: &mut Captions,
        id: u32,
        (faction, pilot): &(u32, Vec<u16>),
    ) {
        let slot = captions.names.entry(id).or_default();
        if slot.is_some() {
            return;
        }
        let mut text = faction_prefix(*faction, &mut caption::UiText(ui));
        text.extend_from_slice(pilot);
        let string = slot.insert(super::draw::new_label_text());
        string.set_font(ui, self.player_name_font);
        string.set_scale(ui, LABEL_WIDTH, -1.0);
        string.set_text(ui, Some(&text));
    }

    /// The caption's part of `DrawOnScreenTarget` for a `CSimple` target:
    /// unless the cache keys match (its id, loot units and visited), the
    /// caption rebuilt into the string a player-owned ship uses
    /// (`TargetInfoText`, in the `PlayerName` font) or the other
    /// (`TargetNameText`, `HudSmall`) at 0.171, the keys stored and the
    /// timer reset; a failed caption clears the keys and the string. A
    /// type 0x80 object's timer advances twice by the frame time, dropping
    /// the id past 10 seconds. Answers the string the draw shows.
    pub fn update_caption(
        &mut self,
        ui: &mut Ui,
        captions: &mut Captions,
        o: &LabelObject,
        system: Option<CaptionSystem>,
        frame_time: f64,
    ) -> CaptionString {
        let player_owned = o.ship && o.caption.owner_player != 0;
        let which = if player_owned {
            CaptionString::Info
        } else {
            CaptionString::Name
        };
        let visited = i32::from(!o.unvisited);
        if !(self.cache_id == o.id
            && self.cache_units == o.loot_units
            && self.cache_visited == visited)
        {
            let text = target_caption(o, system, &mut caption::UiText(ui));
            let font = if player_owned {
                self.player_name_font
            } else {
                self.small_font
            };
            let slot = match which {
                CaptionString::Info => &mut captions.target_info,
                CaptionString::Name => &mut captions.target_name,
            };
            let string = slot.get_or_insert_with(super::draw::new_label_text);
            if let Some(text) = text {
                self.cache_visited = visited;
                self.cache_id = o.id;
                self.cache_units = o.loot_units;
                self.cache_timer = 0.0;
                string.set_font(ui, font);
                string.set_scale(ui, LABEL_WIDTH, -1.0);
                string.set_text(ui, Some(&text));
            } else {
                self.cache_units = -1;
                self.cache_visited = -1;
                self.cache_id = 0;
                self.cache_timer = 0.0;
                string.clear_contents(ui);
            }
        }
        if o.caption.type_bits & 0x80 != 0 {
            for _ in 0..2 {
                let timer = frame_time + e(self.cache_timer);
                self.cache_timer = r(timer);
                if timer > e(NAME_CACHE_SECONDS) {
                    self.cache_id = 0;
                }
            }
        }
        which
    }

    /// The toughness's part of `DrawOnScreenTarget` for a ship target: when
    /// the value differs from the key, `RangeText` set in the `HudSmall`
    /// font at 0.171 to its text ([`toughness_text`], the key taking the
    /// value) or emptied (the key kept).
    pub fn update_toughness(&mut self, ui: &mut Ui, captions: &mut Captions, toughness: i32) {
        if toughness == self.toughness_key {
            return;
        }
        let text = toughness_text(toughness);
        if text.is_some() {
            self.toughness_key = toughness;
        }
        let string = captions
            .toughness
            .get_or_insert_with(super::draw::new_label_text);
        string.set_font(ui, self.small_font);
        string.set_scale(ui, LABEL_WIDTH, -1.0);
        string.set_text(ui, Some(&text.unwrap_or_default()));
    }
}

#[cfg(test)]
mod tests;
