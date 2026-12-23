//! The base's mouse hotspots (`supt\Hotspot.cpp`'s `FHotspot` list and
//! `FindHotspotAt`, `FCharacterHotspot::UpdateScreenRect`, and
//! `gameflow.cpp`'s `FGameflowHotspotHandler`; P5.9).
//!
//! Each room character has a hotspot: a screen rectangle its draw updates
//! from its root bone through the room camera
//! ([`character_screen_rect`], `get_projected_bounding_sphere`). The
//! gameflow's handler takes the mouse's moves and left buttons
//! (`USER_MOVE`, `USER_BUTTON0`): the enabled hotspot whose rectangle
//! holds the software cursor and whose centre is nearest, relative to its
//! size, is hovered; the one hovered before gets a leave (event 2), the new
//! one an enter (event 1), and a button-down a click (event 3).
//!
//! In the reference the handler sends the events to the character at once
//! (`FHotspot::SendEvent`, its `Slot10` to `Slot12`); the port's tracker
//! keeps them; they run after the frame's interface update, before the
//! local server's tick (`gameflow::base_input`, D1723).

// The C++'s `!(a >= b)` tests send NaN to the failing side; the port
// spells them as the negated comparison.
#![allow(clippy::neg_cmp_op_on_partial_ord)]

use std::cell::RefCell;
use std::rc::Rc;

use neuron_client::render::appearance::Camera;
use neuron_core::math::{Transform, Vector, inverse_transform};
use neuron_core::util::rect::Rect;

/// `Rect::point_is_inside(x, y)`.
#[must_use]
pub fn point_is_inside(rect: &Rect, x: i32, y: i32) -> bool {
    x >= rect.left
        && x < rect.left.wrapping_add(rect.width)
        && y >= rect.top
        && y < rect.top.wrapping_add(rect.height)
}

/// `Rect::get_center`: `(2 * left + width - 1) / 2` and its vertical twin,
/// with C's truncating division.
#[must_use]
pub fn rect_center(rect: &Rect) -> (i32, i32) {
    (
        (2 * rect.left + rect.width - 1) / 2,
        (2 * rect.top + rect.height - 1) / 2,
    )
}

/// `get_projected_bounding_sphere(camera, centre, radius, x, y, r, z)`
/// (`common_misc.cpp:1134-1218`): the sphere's screen centre, projected
/// radius and depth, `None` when it is behind the near plane or wholly
/// outside the viewport. The arctangent and tangent are the host's
/// (decision T11) where the reference uses `FPATAN` and `FPTAN`.
#[must_use]
pub fn projected_bounding_sphere(
    camera: &mut dyn Camera,
    centre: [f32; 3],
    radius: f32,
) -> Option<(f32, f32, f32, f32)> {
    let xform = Transform::from_words(camera.orientation_block());
    let view = inverse_transform(&xform, Vector::new(centre[0], centre[1], centre[2]));
    let near = f64::from(camera.z_near());
    if !(-near >= f64::from(view.z)) {
        return None;
    }
    let depth = -view.z;
    let viewport = camera.viewport();
    let cx =
        (f64::from(viewport[2] - viewport[0]) * f64::from(0.5f32) + f64::from(viewport[0])) as f32;
    let cy =
        (f64::from(viewport[3] - viewport[1]) * f64::from(0.5f32) + f64::from(viewport[1])) as f32;
    let inv_z = (-1.0 / f64::from(view.z)) as f32;
    let x_over_z = (f64::from(view.x) * f64::from(inv_z)) as f32;
    let x_scale = camera.x_scale_over_near() as f32;
    let screen_x = (near * f64::from(x_scale) * f64::from(x_over_z) + f64::from(cx)) as f32;
    let y_scale = camera.y_scale_over_near() as f32;
    let screen_y_exact =
        near * f64::from(y_scale) * (f64::from(view.y) * f64::from(inv_z)) + f64::from(cy);
    let screen_y = screen_y_exact as f32;
    let (x, y, z) = (f64::from(view.x), f64::from(view.y), f64::from(view.z));
    let dist = ((x * x + z * z) + y * y).sqrt() as f32;
    let mut radius = radius;
    if radius > dist {
        radius = dist;
    }
    let delta_x = (f64::from(screen_x) - f64::from(cx)).abs() as f32;
    let delta_y = (screen_y_exact - f64::from(cy)).abs() as f32;
    let abs_x_over_z = f64::from(x_over_z).abs() as f32;
    let angle = f64::from(abs_x_over_z).atan();
    let half_angle = (f64::from(radius) / f64::from(dist)).asin();
    let delta = (f64::from(abs_x_over_z) - (angle - half_angle).tan()) as f32;
    let scaled_delta = (camera.x_scale_over_near() * f64::from(delta)) as f32;
    let screen_radius = near * f64::from(scaled_delta);
    let half_width = (viewport[2] - viewport[0] + 1) >> 1;
    if !(f64::from(half_width) + screen_radius > f64::from(delta_x)) {
        return None;
    }
    let half_height = (viewport[3] - viewport[1] + 1) >> 1;
    if !(f64::from(delta_y) < f64::from(half_height) + screen_radius) {
        return None;
    }
    Some((screen_x, screen_y, screen_radius as f32, depth))
}

/// `FCharacterHotspot::UpdateScreenRect(camera)`: the unit sphere at the
/// character's root projected through the camera; its rectangle is
/// `floor(x - 0.6r + 0.5)`, `floor(y - r + 0.5)`, `floor(1.2r + 0.5)` wide
/// and `floor(2r + 0.5)` high, or empty and offscreen when the sphere does
/// not project.
#[must_use]
pub fn character_screen_rect(camera: &mut dyn Camera, root: [f32; 3]) -> (Rect, bool) {
    let Some((x, y, r, _)) = projected_bounding_sphere(camera, root, 1.0) else {
        return (Rect::default(), true);
    };
    let (x, y, r) = (f64::from(x), f64::from(y), f64::from(r));
    let left = (x - r * f64::from(0.6f32) + 0.5).floor() as i32;
    let top = (y - r + 0.5).floor() as i32;
    let width = (r * f64::from(1.2f32) + 0.5).floor() as i32;
    let height = (r + r + 0.5).floor() as i32;
    (
        Rect {
            left,
            top,
            width,
            height,
        },
        false,
    )
}

/// A hotspot's owner: the character, by the address of its shared cell
/// (stable while it lives).
pub type HotspotKey = usize;

/// `FHotspot::SendEvent`'s events.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HotspotEvent {
    /// 1: the cursor came over it (`Slot10`).
    Enter,
    /// 2: the cursor left it (`Slot11`).
    Leave,
    /// 3: a left button went down over it (`Slot12`).
    Click,
}

/// One hotspot of `G_Hotspots`: its owner, rectangle and enable flag, in
/// the list's order.
#[derive(Clone, Debug, PartialEq)]
pub struct HotspotEntry {
    pub key: HotspotKey,
    pub rect: Rect,
    pub enabled: bool,
    /// The character's record key and its room (for the oracle's
    /// `clickchar`).
    pub character_key: u32,
    pub room: u32,
    /// The character's idle script (`CharacterProperties::Script`), for
    /// the oracle's `clickchar script:<text>`; empty without one.
    pub script: Vec<u8>,
    /// The root bone's world position the rectangle was made from (the
    /// oracle's `charpos`), none without a root.
    pub root: Option<[f32; 3]>,
    /// For the oracle's `charpos` records: the placement's name
    /// (`NameAnsi`), the hotspot's offscreen flag, the body's first bone's
    /// engine position and orientation when the tracker was filled, and
    /// the costume.
    pub name: Option<Vec<u8>>,
    pub offscreen: bool,
    pub pose: Option<([f32; 3], [f32; 9])>,
    pub costume: game_sim::protocol::costume::Costume,
}

/// The gameflow's hotspot tracking (`G_HoveredHotspot`,
/// `G_HotspotLastCursor`, `G_bHotspotTracking`, `G_HotspotInputLock`)
/// over the hotspots the last draw left, and the events for the base
/// frame.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HotspotTracker {
    /// The hotspots, as the rooms' draws left them.
    pub hotspots: Vec<HotspotEntry>,
    /// `G_HoveredHotspot`.
    pub hovered: Option<HotspotKey>,
    /// `G_HotspotLastCursor`.
    pub last_cursor: (i32, i32),
    /// `G_bHotspotTracking`.
    pub tracking: bool,
    /// `G_HotspotInputLock`.
    pub locked: bool,
    /// The events sent, for `gameflow::base_input` (or the base frame).
    pub events: Vec<(HotspotKey, HotspotEvent)>,
    /// The room the last draw drew (`GetClientLocationCurrentRoom`).
    pub current_room: u32,
}

/// The tracker the HUD events' handler and the base share.
pub type SharedHotspots = Rc<RefCell<HotspotTracker>>;

impl HotspotTracker {
    /// `FindHotspotAt(point)`: of the enabled hotspots holding the point,
    /// the one whose centre is nearest relative to its size
    /// (`((x - cx) / w)^2 + ((y - cy) / h)^2`, 1 for an empty one); a tie
    /// keeps the first.
    #[must_use]
    pub fn find_at(&self, point: (i32, i32)) -> Option<HotspotKey> {
        let mut best: Option<HotspotKey> = None;
        let mut best_score = 0.0f32;
        for h in &self.hotspots {
            if !h.enabled || !point_is_inside(&h.rect, point.0, point.1) {
                continue;
            }
            let (cx, cy) = rect_center(&h.rect);
            let mut score = 1.0f64;
            if h.rect.width > 0 && h.rect.height > 0 {
                let dx = f64::from(point.0 - cx) / f64::from(h.rect.width);
                let dy = f64::from(point.1 - cy) / f64::from(h.rect.height);
                score = dy * dy + dx * dx;
            }
            if best.is_none() || score < f64::from(best_score) {
                best_score = score as f32;
                best = Some(h.key);
            }
        }
        best
    }

    /// `MoveHotspotHover(point)`: the hover moved to the hotspot under the
    /// point, the old one left and the new one entered.
    pub fn move_hover(&mut self, point: (i32, i32)) {
        let hit = self.find_at(point);
        if hit == self.hovered {
            return;
        }
        if let Some(old) = self.hovered {
            self.events.push((old, HotspotEvent::Leave));
        }
        self.hovered = hit;
        if let Some(new) = hit {
            self.events.push((new, HotspotEvent::Enter));
        }
    }

    /// `FGameflowHotspotHandler::OnMove(point)`: unlocked, the point kept
    /// and the hover moved; true while something is hovered. Otherwise
    /// tracking stops and the hovered hotspot (only while locked) leaves.
    pub fn on_move(&mut self, point: (i32, i32)) -> bool {
        if !self.locked {
            self.last_cursor = point;
            self.tracking = true;
            self.move_hover(point);
            if self.hovered.is_some() {
                return true;
            }
        }
        self.tracking = false;
        if let Some(old) = self.hovered.take() {
            self.events.push((old, HotspotEvent::Leave));
        }
        false
    }

    /// `FGameflowHotspotHandler::OnButton(point)`: a button-down, unlocked,
    /// moves the hover to the point and clicks the hovered hotspot; true
    /// when one was clicked.
    pub fn on_button(&mut self, point: (i32, i32), down: bool) -> bool {
        if !down || self.locked {
            return false;
        }
        self.last_cursor = point;
        self.tracking = true;
        let hit = self.find_at(point);
        if hit != self.hovered {
            if let Some(old) = self.hovered {
                self.events.push((old, HotspotEvent::Leave));
            }
            self.hovered = hit;
            let Some(new) = hit else {
                return false;
            };
            self.events.push((new, HotspotEvent::Enter));
        }
        let Some(hovered) = self.hovered else {
            return false;
        };
        self.events.push((hovered, HotspotEvent::Click));
        true
    }

    /// `RefreshHoveredHotspot`: once a frame, while tracking and unlocked,
    /// the last cursor point tested again (the room may have moved under
    /// a still mouse).
    pub fn refresh(&mut self) {
        if !self.tracking || self.locked {
            return;
        }
        let point = self.last_cursor;
        self.move_hover(point);
    }

    /// `ClearHoveredHotspotIf(hotspot)` for every hotspot that went: the
    /// tracker lets go of a hovered one no longer in the list.
    pub fn forget_missing(&mut self) {
        if let Some(h) = self.hovered
            && !self.hotspots.iter().any(|e| e.key == h)
        {
            self.hovered = None;
        }
    }

    /// `ReleaseHoveredHotspot`: no tracking, and the hovered hotspot left.
    pub fn release_hover(&mut self) {
        self.tracking = false;
        if let Some(old) = self.hovered.take() {
            self.events.push((old, HotspotEvent::Leave));
        }
    }

    /// The oracle's `clickchar key` (`DoClickChar`): the current room's
    /// first character with the key, its hotspot's centre as the cursor,
    /// then a button-down there (`OracleClickHotspotAt`). The point and
    /// whether a hotspot took the click; `None` without such a character.
    pub fn click_character(&mut self, key: u32) -> Option<((i32, i32), bool)> {
        self.click_character_by(|e| e.character_key == key)
            .map(|(point, hit, _)| (point, hit))
    }

    /// The oracle's `clickchar script:<text>`: as [`Self::click_character`]
    /// for the current room's first character whose idle script contains
    /// `text`, ignoring ASCII case; the key it found comes with the point.
    pub fn click_character_by_script(&mut self, text: &[u8]) -> Option<((i32, i32), bool, u32)> {
        if text.is_empty() {
            return None;
        }
        let want = text.to_ascii_lowercase();
        self.click_character_by(|e| {
            e.script
                .to_ascii_lowercase()
                .windows(want.len())
                .any(|w| w == want.as_slice())
        })
    }

    fn click_character_by(
        &mut self,
        matches: impl Fn(&HotspotEntry) -> bool,
    ) -> Option<((i32, i32), bool, u32)> {
        let room = self.current_room;
        let entry = self
            .hotspots
            .iter()
            .find(|e| e.room == room && matches(e))?;
        let point = rect_center(&entry.rect);
        let key = entry.character_key;
        Some((point, self.on_button(point, true), key))
    }

    /// The events sent since the last call, in order.
    pub fn take_events(&mut self) -> Vec<(HotspotKey, HotspotEvent)> {
        std::mem::take(&mut self.events)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(key: usize, left: i32, top: i32, width: i32, height: i32) -> HotspotEntry {
        HotspotEntry {
            key,
            rect: Rect {
                left,
                top,
                width,
                height,
            },
            enabled: true,
            character_key: 0,
            room: 0,
            script: Vec::new(),
            root: None,
            name: None,
            offscreen: false,
            pose: None,
            costume: game_sim::protocol::costume::Costume::default(),
        }
    }

    #[test]
    fn the_centre_truncates_as_c_does() {
        let r = Rect {
            left: 0,
            top: 0,
            width: 4,
            height: 5,
        };
        assert_eq!(rect_center(&r), (1, 2));
        assert!(point_is_inside(&r, 3, 4) && !point_is_inside(&r, 4, 4));
    }

    #[test]
    fn clickchar_by_script_takes_the_rooms_first_character_whose_script_matches() {
        let character = |key, room, character_key, script: &[u8]| HotspotEntry {
            character_key,
            room,
            script: script.to_vec(),
            ..entry(key, 10 * key as i32, 0, 10, 10)
        };
        let mut t = HotspotTracker {
            hotspots: vec![
                character(1, 7, 2, b"scripts\\vendors\\li_bartender_fidget.thn"),
                character(2, 8, 13, b"scripts\\extras\\fidget_stand_female_NULL.thn"),
                character(3, 7, 14, b"scripts\\extras\\fidget_stand_female_NULL.thn"),
                character(4, 7, 15, b"scripts\\extras\\fidget_stand_female_NULL.thn"),
            ],
            current_room: 7,
            ..HotspotTracker::default()
        };
        // The other room's character is skipped; case is ignored.
        let (point, _, key) = t
            .click_character_by_script(b"FIDGET_stand_female_null")
            .expect("found");
        assert_eq!((point, key), ((34, 4), 14));
        assert_eq!(t.click_character_by_script(b"juni"), None);
        assert_eq!(t.click_character_by_script(b""), None);
    }

    #[test]
    fn the_nearest_centre_wins_and_a_tie_keeps_the_first() {
        let mut t = HotspotTracker {
            hotspots: vec![entry(1, 0, 0, 100, 100), entry(2, 80, 80, 20, 20)],
            ..HotspotTracker::default()
        };
        assert_eq!(
            t.find_at((89, 89)),
            Some(2),
            "nearer the small one's centre"
        );
        assert_eq!(t.find_at((82, 82)), Some(1), "relative to the size");
        assert_eq!(t.find_at((5, 5)), Some(1));
        t.hotspots[1].enabled = false;
        assert_eq!(t.find_at((89, 89)), Some(1), "a disabled one is skipped");
        t.hotspots = vec![entry(3, 0, 0, 10, 10), entry(4, 0, 0, 10, 10)];
        assert_eq!(t.find_at((4, 4)), Some(3));
    }

    #[test]
    fn moves_enter_and_leave_and_a_button_clicks() {
        let mut t = HotspotTracker {
            hotspots: vec![entry(7, 10, 10, 20, 20)],
            ..HotspotTracker::default()
        };
        assert!(t.on_move((15, 15)));
        assert!(!t.on_move((0, 0)));
        assert!(t.on_button((15, 15), true));
        assert_eq!(
            t.take_events(),
            [
                (7, HotspotEvent::Enter),
                (7, HotspotEvent::Leave),
                (7, HotspotEvent::Enter),
                (7, HotspotEvent::Click),
            ]
        );
        assert!(!t.on_button((15, 15), false), "only a button-down");
        t.locked = true;
        assert!(!t.on_button((15, 15), true), "locked");
        assert!(!t.on_move((15, 15)));
        assert_eq!(t.take_events(), [(7, HotspotEvent::Leave)]);
    }
}
