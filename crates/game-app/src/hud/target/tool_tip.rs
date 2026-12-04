//! `HUD_Target_Base`'s sub-target tool tip (`UpdateSubTargetToolTip`,
//! `hud_target.cpp:1816-1902`): while the target panel is open its update
//! names the part of the view object under the cursor, through the global
//! tool tip.
//!
//! The part comes from `PickSubTarget` ([`super::HudTarget::pick_sub_target`]),
//! which answers nothing until `SetupViewCamera` (the target view's draw,
//! `Slot14`) has enabled it. The status panel runs the same update on its
//! own branch (`hud::status::tool_tip`, with the same items): the two are
//! one function of `HUD_Target_Base` and are to be kept as one.

use neuron_client::ui::services::{HoverKey, ToolTipHover};
use neuron_client::ui::tree::Ui;

/// `SUBOBJ_ID_NONE`.
pub const SUBOBJ_ID_NONE: u16 = game_sim::equip::SUBOBJ_ID_NONE;

/// What `PickSubTarget` answers: the last part the cursor's sphere test
/// hit, the string id of its name (`Result`, 0 when nothing was hit) and
/// its count (a launcher's ammo, else 1).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SubTargetPick {
    pub sub_id: u16,
    pub ids: u32,
    pub count: i32,
}

/// The hover record `UpdateSubTargetToolTip` feeds for a pick with a name:
/// keyed by the part's id; with more than one of the part, the caption
/// `"(%d) %s"` (the name at most 0x3f units, the line at most 0x7f), else
/// the name's string id. The record's position and extents, stack garbage
/// in the reference, are zero (as `WinControl::ShowToolTip`'s).
#[must_use]
pub fn sub_target_hover(ui: &Ui, pick: SubTargetPick) -> ToolTipHover {
    let mut hover = ToolTipHover {
        key: HoverKey::Ids(i32::from(pick.sub_id)),
        ..ToolTipHover::default()
    };
    if pick.count > 1 {
        let mut name = ui.ids_string(pick.ids);
        if let Some(end) = name.iter().position(|&c| c == 0) {
            name.truncate(end);
        }
        name.truncate(0x3f);
        let mut text: Vec<u16> = format!("({}) ", pick.count).encode_utf16().collect();
        text.extend_from_slice(&name);
        text.truncate(0x7f);
        hover.caption = Some(text);
    } else {
        hover.ids_alt = pick.ids.cast_signed();
    }
    hover
}

/// `UpdateSubTargetToolTip`: none while the mouse may not pick or the pick
/// names nothing; else the picked part's record fed to the tool tip
/// (`NnToolTipFeedHover`). Answers the panel's new `SubTargetId`.
pub fn update_sub_target_tool_tip(
    ui: &mut Ui,
    pick_blocked: bool,
    pick: Option<SubTargetPick>,
) -> u16 {
    if pick_blocked {
        return SUBOBJ_ID_NONE;
    }
    let Some(pick) = pick.filter(|p| p.ids != 0) else {
        return SUBOBJ_ID_NONE;
    };
    let hover = sub_target_hover(ui, pick);
    ui.feed_tooltip_hover(&hover);
    pick.sub_id
}
