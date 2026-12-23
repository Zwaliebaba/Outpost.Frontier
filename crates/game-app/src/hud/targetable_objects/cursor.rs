//! The end of `HudTargetableObjects::Render` (`hud_targetable_objects.cpp`):
//! the cursor (`MouseSetCursor` by the attitude of the ray's object or the
//! hot contact, or the fire attitude `UpdateAimPoint` latched) and the
//! object tooltip (`FeedObjectToolTip`), over what [`UnderCursor::read`]
//! takes of the shared world.
//!
//! `Render` reaches here only with a player (its gate), so the reference's
//! branches without one are not taken.

use std::collections::BTreeMap;

use game_sim::object::{KindData, ObjHandle, World, class};
use neuron_client::ui::controls::tooltip::ToolTip;
use neuron_client::ui::services::ToolTipHover;
use neuron_client::ui::tree::Ui;
use neuron_core::math::Vector;

use super::contacts::ContactState;
use super::draw::{e, r};
use super::labels::{LabelObject, object_tooltip};
use crate::hud::caption::{CaptionSystem, UiText};
use crate::hud::contact_list::source::attitude_class;
use crate::hud::known::Known;
use crate::hud::target_view::SolarNames;
use crate::objects::{ClientObjectKind, ClientObjects};

/// `kDefaultRadarRange`: a radar range under it limits the ray's object.
const DEFAULT_RADAR_RANGE: f32 = 2500.0;

/// The fire attitude `UpdateAimPoint` leaves (`bFireAttitude`,
/// `FireAttitude`): whether a lead marker under the cursor latched it, and
/// the attitude class (-1 hostile, 0 neutral, 1 friendly) of that marker's
/// object, else of the counted ray object, else 0.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FireAttitude {
    pub latched: bool,
    pub attitude: i32,
}

/// The cursor of an attitude class (none for another value).
fn attitude_cursor(attitude: i32) -> Option<&'static [u8]> {
    match attitude {
        -1 => Some(b"hostile"),
        0 => Some(b"neutral"),
        1 => Some(b"friendly"),
        _ => None,
    }
}

/// The fire cursor of an attitude class.
fn fire_cursor(attitude: i32) -> Option<&'static [u8]> {
    match attitude {
        -1 => Some(b"fire"),
        0 => Some(b"fire_neutral"),
        1 => Some(b"fire_friendly"),
        _ => None,
    }
}

/// `Render`'s `MouseSetCursor` calls, in order: over a control the arrow;
/// with an attitude to show its cursor, then the fire cursor when one is
/// latched; with a latched fire attitude alone its fire cursor; otherwise
/// the cross.
#[must_use]
pub fn cursor_calls(hover: bool, attitude: Option<i32>, fire: FireAttitude) -> Vec<&'static [u8]> {
    if hover {
        return vec![b"Arrow"];
    }
    let mut out = Vec::new();
    let fire_on = match attitude {
        Some(a) => {
            out.extend(attitude_cursor(a));
            fire.latched
        }
        None if fire.latched => true,
        None => {
            out.push(b"Cross");
            false
        }
    };
    if fire_on {
        out.extend(fire_cursor(fire.attitude));
    }
    out
}

/// What the cursor and the tooltip read of the object under the cursor.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct UnderCursor {
    /// The attitude class the cursor shows, `None` for none.
    pub attitude: Option<i32>,
    /// The object the tooltip names and the key of an unvisited solar.
    pub tooltip: Option<(LabelObject, i32)>,
}

/// What [`UnderCursor::read`] needs besides the world.
pub struct CursorInputs<'a> {
    pub objects: &'a ClientObjects,
    /// The player's ship.
    pub ship: Option<ObjHandle>,
    pub contacts: &'a ContactState,
    /// The scan entries' objects, by scan index.
    pub scans: &'a [Option<ObjHandle>],
    /// `Scanner->GetRadarRange()`, `None` without a scanner.
    pub radar_range: Option<f32>,
    pub system: u32,
    pub visited: Option<&'a BTreeMap<u32, u8>>,
}

/// A `CEqObj` cloaked to at least 1.
fn cloaked(world: &World, h: ObjHandle) -> bool {
    world
        .get(h)
        .filter(|o| o.is(class::EQ_OBJ))
        .and_then(|o| o.as_equipped())
        .is_some_and(|q| q.cloak_percent >= 1.0)
}

/// A solar's parent's client object (`ClientObjDb_FindObject(parent, 2)`)
/// and its object; `None` for no parent or one the client does not know.
fn known_parent(world: &World, objects: &ClientObjects, h: ObjHandle) -> Option<Option<ObjHandle>> {
    let o = world.get(h)?;
    if !o.is(class::SOLAR) {
        return None;
    }
    let KindData::Solar(s) = &o.data else {
        return None;
    };
    if s.parent_nickname == 0 {
        return None;
    }
    objects
        .find(s.parent_nickname, ClientObjectKind::Solar.bucket())
        .map(|(_, c)| c.handle.filter(|&p| world.get(p).is_some()))
}

impl UnderCursor {
    /// Without a hot contact, the ray's object (`RayObject`): its attitude
    /// towards the player when its client object is known, its surface
    /// within a radar range under 2500 and it is not cloaked; its tooltip
    /// within that range and uncloaked, an unvisited solar keyed by its
    /// id's complement. With one, the hot contact (a solar's known parent
    /// standing in): its attitude unless cloaked; its tooltip when it is a
    /// `CSimple`, a known parent being a solar, and uncloaked. The player
    /// is passed to the attitude only from the client's ship bucket.
    pub fn read(world: &mut World, inputs: &CursorInputs<'_>, names: &mut SolarNames) -> Self {
        let mut out = Self::default();
        let Some(ship) = inputs.ship.filter(|&h| world.get(h).is_some()) else {
            return out;
        };
        let me = world.get(ship).map_or(Vector::ZERO, |o| o.engine.position);
        let in_ships = inputs
            .objects
            .bucket(ClientObjectKind::Ship)
            .any(|(_, c)| c.handle == Some(ship));
        let player_or_null = in_ships.then_some(ship);
        let range = inputs.radar_range.unwrap_or(DEFAULT_RADAR_RANGE);
        let known = Known {
            visited: inputs.visited,
            objects: Some(inputs.objects),
        };
        let label = |world: &mut World, h: ObjHandle, names: &mut SolarNames| {
            LabelObject::read(world, h, me, inputs.system, names, known)
        };
        if inputs.contacts.hot_index < 0 {
            let Some(h) = inputs.contacts.ray_object.and_then(|id| world.find(id)) else {
                return out;
            };
            let id = world.get(h).map_or(0, |o| o.simple.id);
            let known = inputs.objects.find(id, 0).is_some();
            let attitude = known.then(|| attitude_class(world, h, player_or_null));
            let mut out_of_range = false;
            if range < DEFAULT_RADAR_RANGE {
                let (radius, center) = world.object_radius_r(h);
                let x = e(r(e(center.x) - e(me.x)));
                let y = e(r(e(center.y) - e(me.y)));
                let z = e(r(e(center.z) - e(me.z)));
                let length = (x * x + y * y + z * z).sqrt();
                out_of_range = (length - e(radius)).abs() > e(range);
            }
            let blocked = cloaked(world, h);
            if !blocked && !out_of_range {
                out.attitude = attitude;
                out.tooltip = label(world, h, names).map(|o| (o, (!id).cast_signed()));
            }
            return out;
        }
        let index = usize::try_from(inputs.contacts.hot_index).unwrap_or(usize::MAX);
        let Some(&Some(contact)) = inputs.scans.get(index) else {
            return out;
        };
        let parent = known_parent(world, inputs.objects, contact);
        let stand_in = match parent {
            Some(p) => p,
            None => Some(contact),
        };
        if !stand_in.is_some_and(|h| cloaked(world, h)) {
            out.attitude = Some(stand_in.map_or(0, |h| attitude_class(world, h, player_or_null)));
        }
        if !world.get(contact).is_some_and(|o| o.is(class::SIMPLE)) {
            return out;
        }
        let target = match parent {
            None => contact,
            Some(Some(p)) if world.get(p).is_some_and(|o| o.is(class::SOLAR)) => p,
            Some(_) => return out,
        };
        if !cloaked(world, target) {
            out.tooltip = label(world, target, names).map(|o| {
                let id = o.id.cast_signed();
                (o, id)
            });
        }
        out
    }
}

/// `NnToolTipWasFedThisFrame`.
fn tooltip_fed(ui: &Ui) -> bool {
    ui.tooltip
        .and_then(|t| ui.widget::<ToolTip>(t))
        .is_some_and(|t| t.fed_this_frame)
}

/// The tooltip's gate: none when a tooltip was fed this frame, over a
/// control, while the mouse may not pick, with mouse flight locked or its
/// hold engaged.
#[must_use]
pub fn tooltip_allowed(
    fed: bool,
    hover: bool,
    pick_blocked: bool,
    mouse_flight_unlocked: bool,
    hold_reached: bool,
) -> bool {
    !(fed || hover || pick_blocked || !mouse_flight_unlocked || hold_reached)
}

/// `Render`'s cursor and tooltip: the cursor calls ([`cursor_calls`]), then
/// past the tooltip's gate ([`tooltip_allowed`]) the object's record
/// ([`object_tooltip`]) fed to the tooltip. Answers the record fed.
#[allow(clippy::fn_params_excessive_bools)]
pub fn apply(
    ui: &mut Ui,
    under: &UnderCursor,
    fire: FireAttitude,
    system: Option<CaptionSystem>,
    mouse_flight_unlocked: bool,
    hold_reached: bool,
) -> Option<ToolTipHover> {
    let hover = ui.hover().is_some();
    for name in cursor_calls(hover, under.attitude, fire) {
        ui.set_mouse_cursor(name, false);
    }
    let blocked = crate::hud::contact_list::mouse_pick_blocked(ui);
    if !tooltip_allowed(
        tooltip_fed(ui),
        hover,
        blocked,
        mouse_flight_unlocked,
        hold_reached,
    ) {
        return None;
    }
    let (object, unvisited_ids) = under.tooltip.as_ref()?;
    let info = object_tooltip(object, *unvisited_ids, system, &mut UiText(ui))?;
    ui.feed_tooltip_hover(&info);
    Some(info)
}

#[cfg(test)]
mod tests;
