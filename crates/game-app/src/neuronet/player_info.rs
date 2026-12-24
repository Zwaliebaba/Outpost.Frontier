//! The NeuroNet player-information sheet (`nn_player_info.cpp`, the
//! factory class "NN_PlayerInfo"): "PLAYER STATUS", the player's statistics
//! on the right (level, worth, missions, kills by ship class, play time,
//! visits) and six rows of the factions the player has met on the left,
//! each with its reputation bars.
//!
//! The NeuroNet bar opens it as panel 0x65 (`NN_MainButton::OpenPanel`,
//! `OnScaleFinished`): the window made under the bar's player-information
//! button at the end of the bar's slide and scale ([`make`], through
//! [`crate::neuronet::SharedPanelMaker`]).
//!
//! The port so far: the construction (`NN_PlayerInfo::NN_PlayerInfo`,
//! `Create`), `Draw`'s rows (filled from the first row, the rest hidden,
//! the frame column joined), `SortFactions`, the statistics and the faction
//! list of `OnPlayerStats` over a [`PlayerStats`] and a [`PlayerInfoInput`]
//! its owner sets (the constructor's visit flags of "he_p_grp" stored in
//! its visit map), `SetProperty`'s scroll, close button, faction frames'
//! infocard (`ShowFactionInfocard`) and infocard close, the pulsed colour
//! of the player's own faction, the reputation bars' darkening quads, and
//! slot 23's 0xEF02 (the close).

use std::collections::BTreeMap;

use game_sim::data::reputation::{Reputation, group_id};

use neuron_client::ui::children::{
    ButtonInit, StaticInit, TextInit, WireButtonInit, create_button_control, create_rich_text_win,
    create_static_control, create_text_control, create_ui_scroll, create_wire_button_control,
};
use neuron_client::ui::control::{WinControl, base};
use neuron_client::ui::controls::wire::join_column;
use neuron_client::ui::factory::Factory;
use neuron_client::ui::message::MouseButton;
use neuron_client::ui::tree::{ACTIVE, DrawHost, NodeId, Payload, Property, Ui, VISIBLE, Widget};
use neuron_core::math::{Matrix, Vector};
use neuron_core::num::trunc_to_i32;

/// The factory class and the window's name.
pub const CLASS: &[u8] = b"NN_PlayerInfo";
const CLASS_NAME: &str = "NN_PlayerInfo";

/// The bar's panel id and the button it opens under.
pub const PANEL_ID: i32 = 0x65;
pub const PANEL_BUTTON: &[u8] = b"NNPlayerInfoButton";

/// The faction rows and the statistics.
pub const ROWS: usize = 6;
pub const STATS: usize = 13;

const INFO_WINDOW_MESH: &[u8] = b"Interface\\NeuroNet\\Inventory\\CHAR_infowindow.cmp";
const CLOSE_MESH: &[u8] = b"Interface\\NeuroNet\\Inventory\\x.3db";
const UNFRIENDLY_BAR_MESH: &[u8] = b"Interface\\NeuroNet\\Inventory\\PSTAT_grandienthate.3db";
const FRIENDLY_BAR_MESH: &[u8] = b"Interface\\NeuroNet\\Inventory\\PSTAT_grandientlove.3db";

/// `G_HudChromeColorRgba`.
const HUD_CHROME_RGBA: [u8; 4] = [0x87, 0xc3, 0xe0, 0xc0];

/// `Create`'s heading table: each statistic's ids, 1 for a gap of 0.015, 0
/// ends it.
const HEADING_IDS: [u32; 16] = [
    0x61d, 0x61e, 0x61f, 1, 0x64b, 0x641, 0x646, 0x647, 0x648, 0x649, 1, 0x64a, 0x64c, 0x64d,
    0x64e, 0,
];

/// The statistics heading ids 0x640 ("STATS"), the next level's "Max Level"
/// and "Mission".
pub const IDS_STATS: u32 = 0x640;
pub const IDS_MAX_LEVEL: u32 = 0x3e4;
pub const IDS_MISSION: u32 = 0x620;

/// The game option the draw reads (`kGameOptHud`).
const GAME_OPT_HUD: u32 = 10;

/// `G_NnPaletteArgb_679ba8`, `_679b84` and `_679bac`: red, white and green.
const PALETTE_RED: u32 = 0xff1d_1dbf;
const PALETTE_WHITE: u32 = 0xffff_ffff;
const PALETTE_GREEN: u32 = 0xff1d_bf3b;

/// The REQUEST_PLAYER_STATS block (`FNnPlayerStatsBlock` with its two
/// tables) as the server sends it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlayerStats {
    pub total_missions: i32,
    pub total_time_seconds: f32,
    pub systems_visited: i32,
    pub bases_visited: i32,
    pub jump_holes_found: i32,
    pub level: i32,
    pub worth: i32,
    /// `0x7fffffff` for the top level, `<= 0` for a mission.
    pub next_level_requirement: i32,
    /// Kills per ship archetype.
    pub ship_kills: Vec<(u32, i32)>,
    /// Feeling per reputation group.
    pub reputations: Vec<(u32, f32)>,
}

impl PlayerStats {
    /// The block as `SendCommonRequestPlayerStats` gives it: the 0x34-byte
    /// head (its two counts at +0x20 and +0x30), the ship kills, then the
    /// reputations, eight bytes each, little-endian. `None` when the bytes
    /// are fewer than the counts say.
    #[must_use]
    pub fn from_block(b: &[u8]) -> Option<Self> {
        let word = |at: usize| -> Option<u32> {
            Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
        };
        let int = |at: usize| word(at).map(u32::cast_signed);
        let kills = usize::try_from(word(0x20)?).ok()?;
        let reps = usize::try_from(word(0x30)?).ok()?;
        let entries = kills.checked_add(reps)?;
        if b.len() < 0x34usize.checked_add(entries.checked_mul(8)?)? {
            return None;
        }
        let pair = |n: usize| -> Option<(u32, u32)> {
            let at = 0x34 + 8 * n;
            Some((word(at)?, word(at + 4)?))
        };
        Some(Self {
            total_missions: int(0)?,
            total_time_seconds: f32::from_bits(word(0x10)?),
            systems_visited: int(0x14)?,
            bases_visited: int(0x18)?,
            jump_holes_found: int(0x1c)?,
            level: int(0x24)?,
            worth: int(0x28)?,
            next_level_requirement: int(0x2c)?,
            ship_kills: (0..kills)
                .map(|n| pair(n).map(|(a, c)| (a, c.cast_signed())))
                .collect::<Option<_>>()?,
            reputations: (kills..entries)
                .map(|n| pair(n).map(|(g, f)| (g, f32::from_bits(f))))
                .collect::<Option<_>>()?,
        })
    }
}

/// What the window reads of the game and the player besides the block (the
/// reference's globals).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlayerInfoInput {
    /// `SinglePlayer()`.
    pub single_player: bool,
    /// The player's affiliation (`Vibe::GetAffiliation`; `u32::MAX` in
    /// single player).
    pub affiliation: u32,
    /// `GetPlayerVisitFlags` over the visit map: the groups with an entry.
    pub visit_flags: BTreeMap<u32, u8>,
    /// `Reputation::get_name`: each group's name ids.
    pub group_names: BTreeMap<u32, u32>,
    /// `Reputation::get_info_card`: each group's infocard ids (0 for none).
    pub group_infocards: BTreeMap<u32, u32>,
    /// `Archetype::GetShip(id)->ObjectType` of the ship archetypes.
    pub ship_types: BTreeMap<u32, u32>,
}

/// `HudReputationBand`.
#[must_use]
pub fn reputation_band(attitude: f32) -> i32 {
    if attitude <= -0.6 {
        0
    } else if attitude <= -0.2 {
        1
    } else if attitude >= 0.6 {
        4
    } else if attitude > 0.2 {
        3
    } else {
        2
    }
}

/// `NnReputationColorArgb`.
#[must_use]
pub fn reputation_colour(attitude: f32) -> u32 {
    if attitude <= -0.6 {
        PALETTE_RED
    } else if attitude >= 0.6 {
        PALETTE_GREEN
    } else {
        PALETTE_WHITE
    }
}

/// One faction row (`FNnPlayerInfoFaction`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Faction {
    pub group: u32,
    pub attitude: f32,
}

/// `SortFactions`: bubble passes until one swaps nothing, ascending by
/// attitude, the affiliation counted 10 higher; a pair swaps only when the
/// first is greater.
pub fn sort_factions(factions: &mut [Faction], affiliation: u32) {
    let key = |f: &Faction| {
        let mut k = f64::from(f.attitude);
        if f.group == affiliation {
            k += 10.0;
        }
        k
    };
    let mut sorted = false;
    while !sorted {
        sorted = true;
        for pair in 0..factions.len().saturating_sub(1) {
            if key(&factions[pair]) > key(&factions[pair + 1]) {
                factions.swap(pair, pair + 1);
                sorted = false;
            }
        }
    }
}

/// The window.
pub struct NnPlayerInfo {
    pub control: WinControl,
    pub input: PlayerInfoInput,
    pub close_button: Option<NodeId>,
    pub player_stats_title: Option<NodeId>,
    pub faction_frames: [Option<NodeId>; ROWS],
    pub faction_names: [Option<NodeId>; ROWS],
    pub unfriendly_bars: [Option<NodeId>; ROWS],
    pub friendly_bars: [Option<NodeId>; ROWS],
    pub scroll: Option<NodeId>,
    pub stat_values: [Option<NodeId>; STATS],
    pub stat_headings: [Option<NodeId>; STATS],
    pub faction_info_card: Option<NodeId>,
    pub close_infocard_button: Option<NodeId>,
    pub close_infocard_text: Option<NodeId>,
    /// `+0x410`.
    pub factions: Vec<Faction>,
    /// `+0x420`: the scroll's value.
    pub first_row: i32,
    /// `+0x424`.
    pub stats_request_timer: f32,
}

impl Default for NnPlayerInfo {
    fn default() -> Self {
        Self {
            control: WinControl::default(),
            // `GbSinglePlayer` starts true; a multiplayer sheet comes from
            // the factory `make` shadows the class with.
            input: PlayerInfoInput {
                single_player: true,
                affiliation: u32::MAX,
                ..PlayerInfoInput::default()
            },
            close_button: None,
            player_stats_title: None,
            faction_frames: [None; ROWS],
            faction_names: [None; ROWS],
            unfriendly_bars: [None; ROWS],
            friendly_bars: [None; ROWS],
            scroll: None,
            stat_values: [None; STATS],
            stat_headings: [None; STATS],
            faction_info_card: None,
            close_infocard_button: None,
            close_infocard_text: None,
            factions: Vec::new(),
            first_row: 0,
            stats_request_timer: 0.0,
        }
    }
}

fn v(x: f32, y: f32, z: f32) -> Vector {
    Vector::new(x, y, z)
}

fn prop(ui: &mut Ui, id: Option<NodeId>, property: Property<'_>) {
    if let Some(id) = id {
        ui.property(id, property);
    }
}

fn flags_and(ui: &mut Ui, id: Option<NodeId>, mask: u8) {
    if let Some(n) = id.and_then(|i| ui.node_mut(i)) {
        n.flags &= mask;
    }
}

fn flags_or(ui: &mut Ui, id: Option<NodeId>, bits: u8) {
    if let Some(n) = id.and_then(|i| ui.node_mut(i)) {
        n.flags |= bits;
    }
}

/// `ACTIVE | VISIBLE` cleared (`Flags &= 0xfc`).
const HIDE: u8 = !(ACTIVE | VISIBLE);

#[allow(clippy::too_many_arguments)]
fn text(
    ui: &mut Ui,
    id: NodeId,
    name: &[u8],
    style: &[u8],
    position: Vector,
    size: (f32, f32),
    ids: u32,
    justification: i32,
    corner_anchor: bool,
) -> Option<NodeId> {
    create_text_control(
        ui,
        id,
        name,
        &TextInit {
            style: Some(style),
            position,
            width: size.0,
            height: size.1,
            ids,
            justification,
            corner_anchor,
            ..TextInit::default()
        },
    )
}

/// The float `f64(a) + f64(b)` stored.
fn add(a: f32, b: f32) -> f32 {
    (f64::from(a) + f64::from(b)) as f32
}

impl NnPlayerInfo {
    /// `Create`'s children, in its order.
    #[allow(clippy::too_many_lines)]
    fn create_children(&mut self, ui: &mut Ui, id: NodeId) {
        self.close_button = create_button_control(
            ui,
            id,
            b"PlayerInfoCloseButton",
            Some(CLOSE_MESH),
            &ButtonInit {
                sound: Some(b"ui_select_item"),
                position: v(0.405, 0.239, 0.0),
                half_extents: v(0.018, 0.018, 0.0),
                tooltip: 0x409,
                ..ButtonInit::default()
            },
        );
        text(
            ui,
            id,
            b"PlayerInfoMainTitle",
            b"PageHeader",
            v(-0.418, 0.257, 0.0),
            (0.839, 0.03),
            0x3a3,
            1,
            true,
        );
        text(
            ui,
            id,
            b"PlayerInfoTitle",
            b"SubHeader",
            v(-0.405, 0.21, 0.0),
            (0.35, 0.03),
            0x632,
            1,
            true,
        );
        self.player_stats_title = text(
            ui,
            id,
            b"PlayerStatsTitle",
            b"SubHeader",
            v(0.009, 0.21, 0.0),
            (0.355, 0.03),
            IDS_STATS,
            1,
            true,
        );
        // The infocard, invisible.
        self.faction_info_card = create_rich_text_win(
            ui,
            id,
            b"FactionInfoCard",
            0.384,
            0.34,
            v(0.01, 0.172, 0.0),
            true,
        );
        flags_and(ui, self.faction_info_card, !VISIBLE);
        self.close_infocard_button = create_wire_button_control(
            ui,
            id,
            b"NavMapCloseInfocardButton",
            &WireButtonInit {
                sound: Some(b"ui_select_item"),
                position: v(0.2, -0.21, 0.0),
                half_extents: v(0.133, 0.026, 0.0),
                tooltip: 0x32b,
                ..WireButtonInit::default()
            },
        );
        self.close_infocard_text = text(
            ui,
            id,
            b"NavMapCloseInfocardText",
            b"ButtonText",
            v(0.07, -0.19, 0.0),
            (0.262, 0.03),
            0x3a1,
            1,
            true,
        );
        flags_and(ui, self.close_infocard_button, HIDE);
        flags_and(ui, self.close_infocard_text, HIDE);

        // Six faction rows: the row's base Y is -0.01f less the row times
        // 0.068f, kept wide for the frame and stored as a float for the
        // rest.
        let mut colour = HUD_CHROME_RGBA;
        colour[3] /= 3;
        for row in 0..ROWS {
            let row_y = f64::from(-0.01f32) - f64::from(row as u8) * f64::from(0.068f32);
            let row_yf = row_y as f32;
            self.faction_frames[row] = create_wire_button_control(
                ui,
                id,
                format!("PlayerInfoFactionFrame{row}").as_bytes(),
                &WireButtonInit {
                    sound: Some(b"ui_item_select"),
                    position: v(-0.231, (row_y + f64::from(0.149f32)) as f32, 0.0),
                    half_extents: v(0.173, 0.034, 0.0),
                    ..WireButtonInit::default()
                },
            );
            self.faction_names[row] = text(
                ui,
                id,
                format!("PlayerInfoFactionName{row}").as_bytes(),
                b"ItemName",
                v(f32::from_bits(0xbe66_6667), add(row_yf, 0.16), 0.0),
                (0.358, 0.04),
                0,
                1,
                false,
            );
            let bar_y = add(row_yf, 0.134);
            let bar = |x: f32| StaticInit {
                offset: v(x, bar_y, 0.0),
                half_extents: v(0.061, 0.014, 0.0),
                no_mesh_render: true,
                no_clear_render: true,
                ..StaticInit::default()
            };
            self.unfriendly_bars[row] = create_static_control(
                ui,
                id,
                format!("PlayerInfoUnfriendlyBar{row}").as_bytes(),
                Some(UNFRIENDLY_BAR_MESH),
                &bar(-0.292),
            );
            prop(
                ui,
                self.unfriendly_bars[row],
                Property::Colours(colour, colour),
            );
            self.friendly_bars[row] = create_static_control(
                ui,
                id,
                format!("PlayerInfofriendlyBar{row}").as_bytes(),
                Some(FRIENDLY_BAR_MESH),
                &bar(f32::from_bits(0xbe2e_7d57)),
            );
            prop(
                ui,
                self.friendly_bars[row],
                Property::Colours(colour, colour),
            );
        }
        self.scroll = create_ui_scroll(
            ui,
            id,
            b"PlayerInfoScroll",
            v(-0.045, 0.176, 0.0),
            0.019,
            0.412,
            0,
            5,
            6,
            false,
        );

        // The heading and value pairs, top down from 0.19; a 1 is a gap of
        // 0.015. Outside single player the worth and next-level pairs are
        // hidden and take no room.
        let mut y = 0.0f32;
        let mut pair = 0;
        for (index, &ids) in HEADING_IDS.iter().enumerate() {
            if ids == 0 {
                break;
            }
            if ids == 1 {
                y = add(y, 0.015);
                continue;
            }
            let pair_y = (f64::from(0.19f32) - f64::from(y) - f64::from(0.03f32)) as f32;
            let heading = text(
                ui,
                id,
                format!("PlayerInfoHeading{pair}").as_bytes(),
                b"ItemName",
                v(0.19, pair_y, 0.0),
                (0.358, 0.04),
                ids,
                0,
                false,
            );
            self.stat_headings[pair] = heading;
            self.stat_values[pair] = text(
                ui,
                id,
                format!("PlayerInfoStat{pair}").as_bytes(),
                b"ItemName",
                v(0.38, pair_y, 0.0),
                (0.188, 0.04),
                0,
                0,
                false,
            );
            if !self.input.single_player && (index == 1 || index == 2) {
                flags_and(ui, heading, HIDE);
                flags_and(ui, self.stat_values[pair], HIDE);
            } else {
                y = add(y, 0.03);
            }
            pair += 1;
        }
        prop(ui, self.scroll, Property::ScrollRange(0, -1));
    }

    fn set_text(ui: &mut Ui, id: Option<NodeId>, text: &[u16]) {
        prop(ui, id, Property::SetText(Some(text)));
    }

    fn set_int(ui: &mut Ui, id: Option<NodeId>, value: i32) {
        let text: Vec<u16> = value.to_string().encode_utf16().collect();
        Self::set_text(ui, id, &text);
    }

    /// `OnPlayerStats`: the statistics' texts, then the faction list rebuilt
    /// from the reputations (each group with a visit entry whose flags have
    /// bit 0 and that is no story faction), sorted, and the scroll's range.
    /// `Draw`'s statistics timer: the frame time added (the sum stored as a
    /// float, compared unrounded); past 1 s it loses 1 s and the server is
    /// asked for the statistics (`IServer::RequestPlayerStats` with a zero
    /// dword), which the answer is true for.
    pub fn step_stats_timer(&mut self, frame_time: f64) -> bool {
        let timer = frame_time + f64::from(self.stats_request_timer);
        self.stats_request_timer = timer as f32;
        if timer > 1.0 {
            self.stats_request_timer = (timer - 1.0) as f32;
            return true;
        }
        false
    }

    pub fn on_player_stats(&mut self, ui: &mut Ui, stats: &PlayerStats) {
        Self::set_int(ui, self.stat_values[6], stats.systems_visited);
        Self::set_int(ui, self.stat_values[7], stats.bases_visited);
        Self::set_int(ui, self.stat_values[8], stats.jump_holes_found);
        let total = trunc_to_i32(f64::from(stats.total_time_seconds));
        let (seconds, minutes, hours) = (total % 60, total / 60 % 60, total / 60 / 60);
        let time: Vec<u16> = format!("{hours:02}:{minutes:02}:{seconds:02}")
            .encode_utf16()
            .collect();
        Self::set_text(ui, self.stat_values[5], &time);
        let (mut freighters, mut transports, mut battleships, mut fighters) = (0i32, 0, 0, 0);
        for &(arch, count) in &stats.ship_kills {
            let Some(&kind) = self.input.ship_types.get(&arch) else {
                continue;
            };
            let slot = if kind & 0x20000 != 0 {
                &mut freighters
            } else if kind & 0x10_0000 != 0 {
                &mut transports
            } else if kind & 0x28_0000 != 0 {
                &mut battleships
            } else {
                &mut fighters
            };
            *slot = slot.wrapping_add(count);
        }
        Self::set_int(ui, self.stat_values[9], fighters);
        Self::set_int(ui, self.stat_values[10], freighters);
        Self::set_int(ui, self.stat_values[11], transports);
        Self::set_int(ui, self.stat_values[12], battleships);
        let all = battleships
            .wrapping_add(transports)
            .wrapping_add(freighters)
            .wrapping_add(fighters);
        Self::set_int(ui, self.stat_values[4], all);
        Self::set_int(ui, self.stat_values[3], stats.total_missions);
        Self::set_int(ui, self.stat_values[0], stats.level);
        let worth = super::repair::format_grouped_number(ui, stats.worth, -1);
        Self::set_text(ui, self.stat_values[1], &worth);
        let next = match stats.next_level_requirement {
            0x7fff_ffff => ids_text(ui, IDS_MAX_LEVEL),
            r if r > 0 => super::repair::format_grouped_number(ui, r, -1),
            _ => ids_text(ui, IDS_MISSION),
        };
        Self::set_text(ui, self.stat_values[2], &next);

        self.factions.clear();
        for &(group, feeling) in &stats.reputations {
            let Some(&flags) = self.input.visit_flags.get(&group) else {
                continue;
            };
            if flags & 1 == 0 || Reputation::is_story_faction(group) {
                continue;
            }
            self.factions.push(Faction {
                group,
                attitude: feeling,
            });
        }
        sort_factions(&mut self.factions, self.input.affiliation);
        let last = (self.factions.len() as i32).wrapping_sub(1);
        prop(ui, self.scroll, Property::ScrollRange(0, last));
    }

    /// `Draw`'s rows (with the HUD option on): the six rows from the first
    /// row, a row past the count hidden; a shown row's name, colour and
    /// frame caption by its attitude. Then the frame column joined.
    fn draw_rows(&self, ui: &mut Ui) {
        let count = self.factions.len() as i32;
        for row in 0..ROWS {
            let index = self.first_row.wrapping_add(row as i32);
            let parts = [
                self.faction_names[row],
                self.faction_frames[row],
                self.unfriendly_bars[row],
                self.friendly_bars[row],
            ];
            if index >= count {
                for p in parts {
                    flags_and(ui, p, HIDE);
                }
                continue;
            }
            for p in parts {
                flags_or(ui, p, ACTIVE | VISIBLE);
            }
            let Some(faction) = usize::try_from(index)
                .ok()
                .and_then(|i| self.factions.get(i))
            else {
                continue;
            };
            let name = self
                .input
                .group_names
                .get(&faction.group)
                .copied()
                .unwrap_or(0);
            prop(
                ui,
                self.faction_names[row],
                Property::Other(0x1e, name as usize, 0),
            );
            // The player's own group pulses (`NnUiPulseBlendFromArgb`).
            let mut word = reputation_colour(faction.attitude);
            if self.input.affiliation == faction.group {
                word = ui.pulse.blend_from(word);
            }
            let colour = word.to_le_bytes();
            prop(ui, self.faction_names[row], Property::Colour(colour, true));
            let caption = match reputation_band(faction.attitude) {
                4 => 0x634,
                0 => 0x636,
                _ => 0x635,
            };
            prop(ui, self.faction_frames[row], Property::ToolTip(caption));
        }
        let frames: Vec<NodeId> = self.faction_frames.iter().flatten().copied().collect();
        if frames.len() == ROWS {
            join_column(ui, &frames);
        }
    }

    /// The bars' darkening (`Draw`, :489): for each shown row, the
    /// unfriendly bar for an attitude below 0 (else the friendly one) gets
    /// a quad of black at alpha 0x0a from the attitude's point to its far
    /// end, at z 0.001 in the bar's frame (its orientation at its offset
    /// plus position), drawn with the depth test always passing and the
    /// depth written; then the bar's mesh again with the depth function
    /// less-equal (`RenderInstance(camera, instance, 1.0, 0)`).
    fn draw_bars(&self, ui: &Ui, host: &mut dyn DrawHost) {
        use neuron_client::ui::immediate::{capability, primitive, render_state};
        use neuron_client::ui::tree::MeshPass;
        let count = self.factions.len() as i32;
        for row in 0..ROWS {
            let index = self.first_row.wrapping_add(row as i32);
            if index >= count {
                continue;
            }
            let Some(faction) = usize::try_from(index)
                .ok()
                .and_then(|i| self.factions.get(i))
            else {
                continue;
            };
            let unfriendly = faction.attitude < 0.0;
            let bar = if unfriendly {
                self.unfriendly_bars[row]
            } else {
                self.friendly_bars[row]
            };
            let (Some(bar), Some(node)) = (bar, bar.and_then(|b| ui.node(b))) else {
                continue;
            };
            let Some(control) = ui.win_control(bar) else {
                continue;
            };
            let half_x = control.half_extents.x;
            let half_y = control.half_extents.y;
            let span = f64::from(half_x + half_x) * f64::from(faction.attitude);
            let (left, right) = if unfriendly {
                // X = HalfX + 2 HalfX * Attitude; the quad from X to the
                // left end.
                ((f64::from(half_x) + span) as f32, -half_x)
            } else {
                // X = HalfX - 2 HalfX * Attitude; the quad from -X to the
                // right end.
                (-((f64::from(half_x) - span) as f32), half_x)
            };
            let o = control.offset;
            let p = node.position;
            let at = Vector::new(o.x + p.x, o.y + p.y, o.z + p.z);
            if let Some(imm) = host.immediate() {
                imm.set_render_state(render_state::ZENABLE, 1);
                imm.set_render_state(render_state::ZFUNC, 8);
                imm.set_render_state(render_state::ZWRITEENABLE, 1);
                imm.bind_modelview(&neuron_core::math::Transform::new(node.orientation, at));
                imm.disable(capability::TEXTURE_2D);
                imm.enable(capability::BLEND);
                imm.set_blend_func(2, 4);
                imm.color4ubv([0, 0, 0, 0x0a]);
                imm.begin(primitive::QUADS);
                imm.vertex(left, half_y, 0.001);
                imm.vertex(left, -half_y, 0.001);
                imm.vertex(right, -half_y, 0.001);
                imm.vertex(right, half_y, 0.001);
                imm.end();
                imm.set_render_state(render_state::ZFUNC, 4);
            }
            if let Some(mesh) = control.mesh.as_deref() {
                host.submit_mesh(mesh, MeshPass::Render { flags: 0 });
            }
        }
    }

    /// `ShowFactionInfocard(row)`: nothing without factions, for a row past
    /// them (the reference reads it untested) or for a group without an
    /// infocard; else the title is the group's name, the statistics are
    /// hidden, and the card (style 0x9ca4 and the infocard), its close
    /// button and caption are shown.
    fn show_faction_infocard(&self, ui: &mut Ui, row: i32) {
        let Some(faction) = usize::try_from(row).ok().and_then(|r| self.factions.get(r)) else {
            return;
        };
        let infocard = self
            .input
            .group_infocards
            .get(&faction.group)
            .copied()
            .unwrap_or(0);
        if infocard == 0 {
            return;
        }
        let name = self
            .input
            .group_names
            .get(&faction.group)
            .copied()
            .unwrap_or(0);
        prop(
            ui,
            self.player_stats_title,
            Property::Other(0x1e, name as usize, 0),
        );
        for stat in 0..STATS {
            flags_and(ui, self.stat_values[stat], HIDE);
            flags_and(ui, self.stat_headings[stat], HIDE);
        }
        flags_or(ui, self.faction_info_card, VISIBLE);
        flags_or(ui, self.close_infocard_button, ACTIVE | VISIBLE);
        flags_or(ui, self.close_infocard_text, ACTIVE | VISIBLE);
        let mut list = neuron_client::text::rdl::RenderDisplayList::new();
        list.push(neuron_client::text::rdl::RdlNode::Style(
            super::help::CARD_STYLE,
        ));
        if let Some(c) = ui.catalogs.clone() {
            let _ = neuron_client::text::rdl::load_ids(&mut list, &c, infocard);
        }
        if let Some(card) = self.faction_info_card {
            ui.with_widget(card, (), |w, ui| {
                if let Some(r) =
                    w.as_any_mut()
                        .downcast_mut::<neuron_client::ui::controls::rich_text_win::RichTextWin>()
                {
                    r.clear_content();
                    r.append_content(&list);
                    r.base.set_scroll_origin(ui, 0, 0);
                }
            });
        }
    }

    /// The infocard's close button: the card, its button and caption
    /// hidden, the statistics shown again (outside single player not the
    /// worth and next-level pairs), the title back to "STATS".
    fn close_infocard(&self, ui: &mut Ui) {
        flags_and(ui, self.faction_info_card, !VISIBLE);
        flags_and(ui, self.close_infocard_button, HIDE);
        flags_and(ui, self.close_infocard_text, HIDE);
        for stat in 0..STATS {
            if self.input.single_player || (stat != 1 && stat != 2) {
                flags_or(ui, self.stat_values[stat], ACTIVE | VISIBLE);
                flags_or(ui, self.stat_headings[stat], ACTIVE | VISIBLE);
            }
        }
        prop(
            ui,
            self.player_stats_title,
            Property::Other(0x1e, IDS_STATS as usize, 0),
        );
    }
}

/// `GetIdsStringWWithRawFallback` into a scratch of 0x100 characters.
fn ids_text(ui: &Ui, ids: u32) -> Vec<u16> {
    let Some(c) = ui.catalogs.as_deref() else {
        return Vec::new();
    };
    let mut buffer = [0u16; 0x100];
    let n = c.string_with_card_fallback_into(ids, &mut buffer);
    let mut text = buffer[..n].to_vec();
    if let Some(end) = text.iter().position(|&u| u == 0) {
        text.truncate(end);
    }
    text
}

impl Widget for NnPlayerInfo {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
    fn win_control(&self) -> Option<&WinControl> {
        Some(&self.control)
    }
    fn win_control_mut(&mut self) -> Option<&mut WinControl> {
        Some(&mut self.control)
    }
    fn hit_test(&mut self, ui: &mut Ui, id: NodeId, ray: Vector) -> bool {
        base::hit_test(ui, id, &self.control, ray)
    }
    fn set_position(&mut self, ui: &mut Ui, id: NodeId, position: Vector) {
        base::set_position(ui, id, &mut self.control, position);
    }
    fn set_orientation(&mut self, ui: &mut Ui, id: NodeId, orientation: Matrix) {
        base::set_orientation(ui, id, &mut self.control, orientation);
    }
    /// `NN_PlayerInfo::Create`: the window's mesh and hit box, every
    /// control, then `SetOffset(0, 0, 0)`, `SetPosition` at its position,
    /// the stats timer 1.0 and `Win3D::Create`.
    fn create(
        &mut self,
        ui: &mut Ui,
        id: NodeId,
        parent: Option<NodeId>,
        _payload: &mut Payload<'_>,
    ) -> bool {
        let _ = base::set_mesh(ui, id, &mut self.control, INFO_WINDOW_MESH, b"");
        let _ = self.control.half_extents_from_mesh();
        let mut children = NnPlayerInfo {
            input: self.input.clone(),
            ..NnPlayerInfo::default()
        };
        ui.lend(id, self, |ui| children.create_children(ui, id));
        self.close_button = children.close_button;
        self.player_stats_title = children.player_stats_title;
        self.faction_frames = children.faction_frames;
        self.faction_names = children.faction_names;
        self.unfriendly_bars = children.unfriendly_bars;
        self.friendly_bars = children.friendly_bars;
        self.scroll = children.scroll;
        self.stat_values = children.stat_values;
        self.stat_headings = children.stat_headings;
        self.faction_info_card = children.faction_info_card;
        self.close_infocard_button = children.close_infocard_button;
        self.close_infocard_text = children.close_infocard_text;
        self.factions.clear();
        base::set_offset(ui, id, self, Vector::ZERO);
        let position = ui.node(id).map_or(Vector::ZERO, |n| n.position);
        self.set_position(ui, id, position);
        self.stats_request_timer = 1.0;
        ui.base_create(id, parent)
    }
    fn destroy(&mut self, ui: &mut Ui, id: NodeId) {
        base::destroy(ui, id, &mut self.control);
    }
    fn on_delete(&mut self, ui: &mut Ui, id: NodeId) {
        base::on_delete(ui, id, &mut self.control);
    }
    /// `NN_PlayerInfo::Draw` (`nn_player_info.cpp:429`): nothing with the
    /// HUD option off; else the rows, then `WinControl::Draw` (:486): the
    /// info window's frame mesh `Create` set (:182), then the children;
    /// then each shown row's bar darkened past its attitude
    /// ([`NnPlayerInfo::draw_bars`]); last the statistics' timer (:549).
    fn draw(&mut self, ui: &mut Ui, id: NodeId, host: &mut dyn DrawHost) {
        if ui.services.game_option(GAME_OPT_HUD) == 0 {
            return;
        }
        self.draw_rows(ui);
        base::draw(ui, id, &self.control, host);
        self.draw_bars(ui, host);
        if self.step_stats_timer(ui.frame_time) {
            ui.request(crate::client::ClientRequest::RequestPlayerStats);
        }
    }
    fn mouse_event(&mut self, ui: &mut Ui, id: NodeId, event: MouseButton) -> bool {
        base::mouse_event(ui, id, self, event)
    }
    /// `NN_PlayerInfo::Slot23` (the body `NN_Help`'s is folded with): 0xEF02
    /// unlinks and deletes the window with its subtree; anything else is
    /// `WinControl`'s.
    fn broadcast(&mut self, ui: &mut Ui, id: NodeId, msg: u32, _a: u32, _b: u32) -> bool {
        if msg == 0xef02 {
            // The window's own destructor runs: it is back in its node.
            ui.lend(id, self, |ui| {
                ui.reparent(id, None);
                ui.delete_tree(id);
            });
            return true;
        }
        base::broadcast(ui, id, self, msg)
    }
    /// `NN_PlayerInfo::SetProperty`: the scroll's value; a click on the
    /// close button (the bar's panel closed, `NnMainButtonOnModalOpen`),
    /// the infocard's close button or a faction frame (its row's infocard);
    /// everything else answers 0.
    fn property(&mut self, ui: &mut Ui, id: NodeId, property: Property<'_>) -> isize {
        match property {
            Property::ScrollChanged(from, value) if Some(from) == self.scroll => {
                self.first_row = value;
                1
            }
            Property::FromChild {
                msg: 0x26, from, ..
            } if Some(from) == self.close_infocard_button => {
                self.close_infocard(ui);
                1
            }
            Property::FromChild {
                msg: 0x26, from, ..
            } if Some(from) == self.close_button => {
                ui.lend(id, self, super::main_button::on_modal_open);
                1
            }
            Property::FromChild {
                msg: 0x26, from, ..
            } => {
                let Some(row) = self.faction_frames.iter().position(|&f| f == Some(from)) else {
                    return 0;
                };
                let row = self.first_row.wrapping_add(i32::try_from(row).unwrap_or(0));
                self.show_faction_infocard(ui, row);
                1
            }
            _ => 0,
        }
    }
}

/// `WINFACTORY<NN_PlayerInfo>`: the single-player sheet (`Create` reads
/// `SinglePlayer()`, whose flag starts true); [`make`] shadows the
/// class with the multiplayer one around a multiplayer open.
pub fn register(factory: &mut Factory) {
    factory.register(CLASS_NAME, || Box::new(NnPlayerInfo::default()));
}

fn multiplayer_sheet() -> Box<dyn Widget> {
    let mut sheet = NnPlayerInfo::default();
    sheet.input.single_player = false;
    Box::new(sheet)
}

/// The visit flags the constructor gives the "he_p_grp" group.
pub const HE_P_GRP_VISIT_FLAGS: u8 = 0x41;

/// `SetPlayerVisitFlags(id, flags, ...)` on a visit map: an entry that
/// already has every bit of `flags` stays; otherwise `flags` is stored (not
/// or-ed).
pub fn set_player_visit_flags(map: &mut BTreeMap<u32, u8>, id: u32, flags: u8) {
    if map.get(&id).is_some_and(|&f| f & flags == flags) {
        return;
    }
    map.insert(id, flags);
}

/// The bar's make of the panel's window (`NN_MainButton::OnScaleFinished`:
/// `WinFactoryCreate("NN_PlayerInfo", ..., button, 0)`): the window made
/// under the button `button` with `input`, its constructor's visit flags
/// of "he_p_grp" stored in the player's visit map (`input`'s, which the
/// window reads) and asked of the client, which stores them in its own and
/// tells the server (`SetPlayerVisitFlagsbaseline(.., true)`).
pub fn make(ui: &mut Ui, button: NodeId, mut input: PlayerInfoInput) -> Option<NodeId> {
    let he_p_grp = group_id(b"he_p_grp");
    set_player_visit_flags(&mut input.visit_flags, he_p_grp, HE_P_GRP_VISIT_FLAGS);
    ui.request(crate::client::ClientRequest::SetPlayerVisitFlags(
        he_p_grp,
        HE_P_GRP_VISIT_FLAGS,
    ));
    if !input.single_player {
        ui.factory.register(CLASS_NAME, multiplayer_sheet);
    }
    let id = ui.create_by_class(Some(CLASS), CLASS, Some(button), &mut Payload::None);
    if !input.single_player {
        ui.factory.unregister(CLASS_NAME);
    }
    let id = id?;
    if let Some(w) = ui.widget_mut::<NnPlayerInfo>(id) {
        w.input = input;
    }
    Some(id)
}

/// The open sheet reads the player's visit map as it is now, as
/// `OnPlayerStats` reads it with each block (`GetPlayerVisitFlags`): a
/// group met while the sheet is open joins its list.
pub fn refresh_visits(ui: &mut Ui, visited: &BTreeMap<u32, u8>) {
    if let Some(id) = find(ui)
        && let Some(w) = ui.widget_mut::<NnPlayerInfo>(id)
        && w.input.visit_flags != *visited
    {
        w.input.visit_flags.clone_from(visited);
        // The constructor's, which the client may not have stored yet.
        set_player_visit_flags(
            &mut w.input.visit_flags,
            group_id(b"he_p_grp"),
            HE_P_GRP_VISIT_FLAGS,
        );
    }
}

/// `NnPlayerInfoOnPlayerStats` with an open window `id`.
pub fn on_player_stats(ui: &mut Ui, id: NodeId, stats: &PlayerStats) {
    ui.with_widget(id, (), |w, ui| {
        if let Some(w) = w.as_any_mut().downcast_mut::<NnPlayerInfo>() {
            w.on_player_stats(ui, stats);
        }
    });
}

/// `IServer::RequestPlayerStats(connection, &0, 4)`: the request the
/// sheet's `Draw` makes once a second, a zero dword.
#[must_use]
pub fn stats_request() -> game_sim::protocol::ToServer {
    game_sim::protocol::ToServer::Common(game_sim::protocol::CommonMessage::RequestPlayerStats(
        game_sim::protocol::common::RequestPlayerStats {
            data: 0u32.to_le_bytes().to_vec(),
        },
    ))
}

/// `G_NnPlayerInfo`: the open sheet, found by its class.
#[must_use]
pub fn find(ui: &Ui) -> Option<NodeId> {
    ui.find_by_class_name(CLASS)
}

/// `NnPlayerInfoOnPlayerStats` for each block the server answered with
/// (`SendCommonRequestPlayerStats`, IClient slot 94), in order: an open
/// sheet takes it (`OnPlayerStats`), else an open dealer its reputations
/// ([`super::inventory::apply_player_stats_feeling`]); a block shorter than
/// its counts is dropped.
/// The number of blocks a sheet took.
pub fn deliver_player_stats(ui: &mut Ui, blocks: &[Vec<u8>]) -> usize {
    let mut taken = 0;
    for block in blocks {
        let Some(stats) = PlayerStats::from_block(block) else {
            continue;
        };
        if let Some(id) = find(ui) {
            on_player_stats(ui, id, &stats);
            taken += 1;
        } else {
            super::inventory::apply_player_stats_feeling(ui, &stats.reputations);
        }
    }
    taken
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(kills: &[(u32, i32)], reps: &[(u32, f32)]) -> Vec<u8> {
        let mut b = vec![0u8; 0x34];
        let put =
            |b: &mut Vec<u8>, at: usize, v: u32| b[at..at + 4].copy_from_slice(&v.to_le_bytes());
        put(&mut b, 0, 3);
        put(&mut b, 0x10, 90.5f32.to_bits());
        put(&mut b, 0x20, kills.len() as u32);
        put(&mut b, 0x24, 4);
        put(&mut b, 0x28, 12_000);
        put(&mut b, 0x2c, 0x7fff_ffff);
        put(&mut b, 0x30, reps.len() as u32);
        for &(a, c) in kills {
            b.extend_from_slice(&a.to_le_bytes());
            b.extend_from_slice(&c.to_le_bytes());
        }
        for &(g, f) in reps {
            b.extend_from_slice(&g.to_le_bytes());
            b.extend_from_slice(&f.to_bits().to_le_bytes());
        }
        b
    }

    /// A draw host that records the immediate calls.
    #[derive(Default)]
    struct LogHost {
        quads: neuron_client::ui::quad_batch::QuadBatcher,
        log: neuron_client::ui::immediate::ImmediateLog,
    }

    impl DrawHost for LogHost {
        fn quads(&mut self) -> &mut neuron_client::ui::quad_batch::QuadBatcher {
            &mut self.quads
        }
        fn immediate(&mut self) -> Option<&mut dyn neuron_client::ui::immediate::Immediate> {
            Some(&mut self.log)
        }
        fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
            self
        }
    }

    /// The statistics go to an open sheet; without one an open dealer takes
    /// its base's group's feeling from them.
    #[test]
    fn a_dealer_takes_the_feeling_when_no_sheet_is_open() {
        use crate::neuronet::inventory::NnInventory;
        let mut ui = Ui::new(neuron_client::ui::widescreen::Surface::new(1024, 768));
        crate::neuronet::register(&mut ui.factory);
        let make = |ui: &mut Ui, class: &[u8]| {
            let parent = ui.alloc(None);
            ui.create_by_class(Some(class), class, Some(parent), &mut Payload::None)
                .expect("the window")
        };
        let dealer = make(&mut ui, b"NN_Dealer");
        let set = |ui: &mut Ui, group| {
            let w = ui.widget_mut::<NnInventory>(dealer).unwrap();
            w.input.base_group = group;
            w.base_feeling = 1.0;
        };
        let feeling = |ui: &Ui| ui.widget::<NnInventory>(dealer).unwrap().base_feeling;
        let stats = [block(
            &[],
            &[(7, 0.25), (8, -0.5), (8, 0.75), (u32::MAX, 0.1)],
        )];
        for (group, expected) in [
            (Some(8), -0.5),
            (Some(9), 1.0),
            (Some(u32::MAX), 1.0),
            (None, 1.0),
        ] {
            set(&mut ui, group);
            assert_eq!(deliver_player_stats(&mut ui, &stats), 0);
            assert_eq!(feeling(&ui), expected, "{group:?}");
        }
        set(&mut ui, Some(8));
        make(&mut ui, CLASS);
        assert_eq!(deliver_player_stats(&mut ui, &stats), 1);
        assert_eq!(feeling(&ui), 1.0, "the sheet's");
    }

    /// A group met while the sheet is open is listed with the next block
    /// (PT198).
    #[test]
    fn a_group_met_with_the_sheet_open_is_listed() {
        let mut ui = Ui::new(neuron_client::ui::widescreen::Surface::new(1024, 768));
        crate::neuronet::register(&mut ui.factory);
        let button = ui.alloc(None);
        let mut input = PlayerInfoInput::default();
        input.visit_flags.insert(7, 1);
        let id = make(&mut ui, button, input).expect("the sheet");
        let stats = [block(&[], &[(7, 0.25), (8, -0.5)])];
        let listed = |ui: &mut Ui| -> Vec<u32> {
            assert_eq!(deliver_player_stats(ui, &stats), 1);
            let sheet = ui.widget::<NnPlayerInfo>(id).unwrap();
            sheet.factions.iter().map(|f| f.group).collect()
        };
        assert_eq!(listed(&mut ui), [7]);
        refresh_visits(&mut ui, &BTreeMap::from([(7, 1), (8, 0x41)]));
        let mut groups = listed(&mut ui);
        groups.sort_unstable();
        assert_eq!(groups, [7, 8]);
        let sheet = ui.widget::<NnPlayerInfo>(id).unwrap();
        let own = group_id(b"he_p_grp");
        assert_eq!(
            sheet.input.visit_flags.get(&own),
            Some(&HE_P_GRP_VISIT_FLAGS)
        );
    }

    /// Each shown row darkens its bar past the attitude: below 0 the
    /// unfriendly bar from the attitude's point to its left end, else the
    /// friendly bar from the mirrored point to its right end, black at
    /// alpha 0x0a, the depth test always passing; a row past the factions
    /// draws nothing.
    #[test]
    fn the_bars_darken_past_the_attitude() {
        use neuron_client::ui::immediate::{Call, primitive, render_state};
        let mut ui = Ui::new(neuron_client::ui::widescreen::Surface::new(1024, 768));
        crate::neuronet::register(&mut ui.factory);
        let parent = ui.alloc(None);
        let id = ui
            .create_by_class(Some(CLASS), CLASS, Some(parent), &mut Payload::None)
            .expect("NN_PlayerInfo");
        let w = ui.widget_mut::<NnPlayerInfo>(id).unwrap();
        w.factions = vec![
            Faction {
                group: 7,
                attitude: -0.25,
            },
            Faction {
                group: 8,
                attitude: 0.5,
            },
        ];
        let w = ui.widget::<NnPlayerInfo>(id).unwrap();
        let half = |bar: Option<NodeId>| ui.win_control(bar.unwrap()).unwrap().half_extents;
        let (h0, h1) = (half(w.unfriendly_bars[0]), half(w.friendly_bars[1]));
        let mut host = LogHost::default();
        w.draw_bars(&ui, &mut host);
        let quads: Vec<Vec<(f32, f32, f32)>> = host
            .log
            .calls
            .split(|c| *c == Call::Begin(primitive::QUADS))
            .skip(1)
            .map(|q| {
                q.iter()
                    .filter_map(|c| match *c {
                        Call::Vertex(x, y, z) => Some((x, y, z)),
                        _ => None,
                    })
                    .collect()
            })
            .collect();
        assert_eq!(quads.len(), 2, "two rows");
        // -0.25: X = hx - hx / 2.
        let x0 = (f64::from(h0.x) + f64::from(h0.x + h0.x) * -0.25) as f32;
        assert_eq!(
            quads[0],
            [
                (x0, h0.y, 0.001),
                (x0, -h0.y, 0.001),
                (-h0.x, -h0.y, 0.001),
                (-h0.x, h0.y, 0.001)
            ]
        );
        let x1 = (f64::from(h1.x) - f64::from(h1.x + h1.x) * 0.5) as f32;
        assert_eq!(quads[1][0], (-x1, h1.y, 0.001));
        assert_eq!(quads[1][2], (h1.x, -h1.y, 0.001));
        assert!(host.log.calls.contains(&Call::Color4ubv([0, 0, 0, 0x0a])));
        assert!(
            host.log
                .calls
                .contains(&Call::SetRenderState(render_state::ZFUNC, 8))
        );
    }

    /// A faction frame's click shows its row's infocard (the statistics
    /// hidden, the card and its close button shown); the infocard's close
    /// shows the statistics again; a group without an infocard shows
    /// nothing.
    #[test]
    fn a_faction_frame_opens_its_infocard() {
        let mut ui = Ui::new(neuron_client::ui::widescreen::Surface::new(1024, 768));
        crate::neuronet::register(&mut ui.factory);
        let parent = ui.alloc(None);
        let id = ui
            .create_by_class(Some(CLASS), CLASS, Some(parent), &mut Payload::None)
            .expect("NN_PlayerInfo");
        let shown = |ui: &Ui, n: Option<NodeId>| ui.node(n.unwrap()).unwrap().flags & VISIBLE != 0;
        let (frames, card, stat) = {
            let w = ui.widget_mut::<NnPlayerInfo>(id).unwrap();
            w.factions = vec![
                Faction {
                    group: 7,
                    attitude: 0.0,
                },
                Faction {
                    group: 8,
                    attitude: 0.0,
                },
            ];
            w.input.group_infocards.insert(7, 0x1234);
            w.input.group_names.insert(7, 0x99);
            (w.faction_frames, w.faction_info_card, w.stat_values[0])
        };
        let click = |ui: &mut Ui, from: Option<NodeId>| {
            ui.property(
                id,
                Property::FromChild {
                    msg: 0x26,
                    from: from.unwrap(),
                    value: 0,
                },
            )
        };
        assert!(!shown(&ui, card));
        assert_eq!(click(&mut ui, frames[1]), 1, "the group without a card");
        assert!(!shown(&ui, card) && shown(&ui, stat));
        assert_eq!(click(&mut ui, frames[0]), 1);
        assert!(shown(&ui, card) && !shown(&ui, stat));
        let close = ui.widget::<NnPlayerInfo>(id).unwrap().close_infocard_button;
        assert_eq!(click(&mut ui, close), 1);
        assert!(!shown(&ui, card) && shown(&ui, stat));
    }

    #[test]
    fn the_block_reads_its_head_and_both_tables() {
        let b = block(&[(7, 2)], &[(11, -0.3), (12, 0.65)]);
        let stats = PlayerStats::from_block(&b).expect("a whole block");
        assert_eq!(stats.total_missions, 3);
        assert_eq!(stats.total_time_seconds, 90.5);
        assert_eq!((stats.level, stats.worth), (4, 12_000));
        assert_eq!(stats.next_level_requirement, 0x7fff_ffff);
        assert_eq!(stats.ship_kills, [(7, 2)]);
        assert_eq!(stats.reputations, [(11, -0.3), (12, 0.65)]);
        // Fewer bytes than the counts say: dropped.
        assert_eq!(PlayerStats::from_block(&b[..b.len() - 1]), None);
        assert_eq!(PlayerStats::from_block(&b[..0x30]), None);
    }

    #[test]
    fn the_request_timer_asks_once_a_second() {
        let mut sheet = NnPlayerInfo {
            stats_request_timer: 1.0,
            ..NnPlayerInfo::default()
        };
        // The constructor's 1 s: the first frame asks.
        assert!(sheet.step_stats_timer(0.25));
        assert_eq!(sheet.stats_request_timer, 0.25);
        assert!(!sheet.step_stats_timer(0.5));
        assert!(!sheet.step_stats_timer(0.25), "exactly 1 s waits");
        assert!(sheet.step_stats_timer(0.5));
        assert_eq!(sheet.stats_request_timer, 0.5);
    }

    #[test]
    fn bands_and_colours_follow_the_attitude() {
        assert_eq!(
            [-0.6, -0.5, -0.2, 0.0, 0.2, 0.3, 0.6].map(reputation_band),
            [0, 1, 1, 2, 2, 3, 4]
        );
        assert_eq!(reputation_colour(-0.6), PALETTE_RED);
        assert_eq!(reputation_colour(0.0), PALETTE_WHITE);
        assert_eq!(reputation_colour(0.6), PALETTE_GREEN);
    }

    #[test]
    fn the_sort_puts_the_affiliation_last() {
        let f = |group, attitude| Faction { group, attitude };
        let mut list = vec![f(1, 0.5), f(2, -0.3), f(3, 0.9), f(4, -0.3)];
        sort_factions(&mut list, 2);
        assert_eq!(
            list.iter().map(|f| f.group).collect::<Vec<_>>(),
            [4, 1, 3, 2]
        );
    }
}
