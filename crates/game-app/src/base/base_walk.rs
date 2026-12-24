//! Walk mode's panel in the base (`base_walk.cpp`, a port-only feature,
//! decision O7; P6.3): the root `BaseWalkPanel` with its `BaseWalkToggle`
//! button on `nn_playerstatus`, made on the base's first tick
//! (`BaseWalkTick`), placed each tick beside the NavBar's room toolbar
//! (`FBaseWalkPanel::UpdatePlacement`, `FBaseWalkIconLayout`), hidden while
//! it cannot be placed, under a modal, the letterbox or a hidden cursor,
//! and deleted when the client leaves the base (`BaseWalkLeaveBase`). A
//! click flips walk mode's flag and the button's selection
//! (`FBaseWalkPanel::SetProperty(0x26)`, `RefreshSelection`).
//!
//! The walk itself (the room camera, the player's character, the keys and
//! the mouse look) is [`super::walk_mode`]'s. The toggle's own tooltip
//! (`FBaseWalkButton::ShowToolTip`, "Walk mode: ON" / "OFF") is the
//! button's caption tooltip.

use neuron_client::ui::children::{ButtonInit, create_button_control};
use neuron_client::ui::control::{WinControl, base};
use neuron_client::ui::controls::button::ButtonWidget;
use neuron_client::ui::factory::Factory;
use neuron_client::ui::tree::{NodeId, Payload, Property, Ui, Widget};
use neuron_core::math::{Matrix, Vector};

use super::nav_bar::NavBar;
use super::walk_mode::SharedWalk;

/// The panel's name and class.
pub const NAME: &[u8] = b"BaseWalkPanel";

/// The toggle's name.
pub const TOGGLE: &[u8] = b"BaseWalkToggle";

/// The toggle's mesh.
const TOGGLE_MESH: &[u8] = b"Interface\\NeuroNet\\Icons\\nn_playerstatus.3db";

/// `FBaseWalkIconLayout::IconScale`: the toggle's montage tile's scale.
pub const ICON_SCALE: f32 = 0.022;

/// `FBaseWalkIconLayout::IconHalfExtent` (`IconScale * 0.70710677f`, a
/// float constant expression).
pub const ICON_HALF_EXTENT: f32 = ICON_SCALE * 0.707_106_77;

/// `FBaseWalkPanel`: the panel's control, its toggle and walk mode's
/// controller (`G_BaseWalk`).
#[derive(Default)]
pub struct BaseWalkPanel {
    pub control: WinControl,
    pub button: Option<NodeId>,
    pub walk: SharedWalk,
}

/// Registers the "BaseWalkPanel" factory.
pub fn register(factory: &mut Factory) {
    factory.register("BaseWalkPanel", || Box::new(BaseWalkPanel::default()));
}

impl Widget for BaseWalkPanel {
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
    /// `FBaseWalkPanel::Create`: draw layer 0x6c, sub-layer 6,
    /// `Win3D::Create`, then the toggle at (0, 0, -1) with the icon's half
    /// extent (`Init(nn_playerstatus, 0, "ui_select_item", 0, pos, 0,
    /// extents, 0, 0, 0, 1, -1, 0, 0)`); without a montage tile the panel
    /// fails. Its tile keeps the shared one's place with the compact scale,
    /// and the selection follows the flag.
    fn create(
        &mut self,
        ui: &mut Ui,
        id: NodeId,
        parent: Option<NodeId>,
        _payload: &mut Payload<'_>,
    ) -> bool {
        if let Some(n) = ui.node_mut(id) {
            n.draw_layer = 0x6c;
            n.draw_sub_layer = 6;
        }
        if !ui.base_create(id, parent) {
            return false;
        }
        let init = ButtonInit {
            sound: Some(b"ui_select_item"),
            position: Vector::new(0.0, 0.0, -1.0),
            half_extents: Vector::new(ICON_HALF_EXTENT, ICON_HALF_EXTENT, 0.0),
            no_z_enable: true,
            tooltip: -1,
            ..ButtonInit::default()
        };
        let mut made = None;
        ui.lend(id, self, |ui| {
            made = create_button_control(ui, id, TOGGLE, Some(TOGGLE_MESH), &init);
        });
        let Some(button) = made else {
            return false;
        };
        // `new FBaseWalkButton` outside the factory: the toggle has no
        // class name (the oracle's tree writes null).
        if let Some(n) = ui.node_mut(button) {
            n.class_name = None;
        }
        let has_tile = ui
            .widget_mut::<ButtonWidget>(button)
            .and_then(|b| b.button.montage_tile.as_mut())
            .map(|tile| tile.scale = ICON_SCALE)
            .is_some();
        if !has_tile {
            return false;
        }
        self.button = Some(button);
        self.refresh_selection(ui);
        true
    }
    /// `FBaseWalkPanel::SetProperty`: the toggle's click (0x26) lets a
    /// walking player go (`ReleasePlayer(true)`), then flips walk mode's
    /// flag and the selection; every other message is the control's.
    fn property(&mut self, ui: &mut Ui, id: NodeId, property: Property<'_>) -> isize {
        if let Property::FromChild {
            msg: 0x26, from, ..
        } = property
            && Some(from) == self.button
        {
            {
                let mut walk = self.walk.borrow_mut();
                walk.release(ui);
                walk.enabled = !walk.enabled;
                walk.waiting_for_release = false;
            }
            self.refresh_selection(ui);
            return 1;
        }
        base::property(ui, id, self, property)
    }
}

impl BaseWalkPanel {
    /// `RefreshSelection`: the toggle's property 0xc from the flag, and
    /// its tooltip (`FBaseWalkButton::ShowToolTip`: "Walk mode: ON" with
    /// the label id -100002, else "Walk mode: OFF" with -100001).
    fn refresh_selection(&self, ui: &mut Ui) {
        if let Some(button) = self.button {
            let enabled = self.walk.borrow().enabled;
            ui.property(button, Property::Other(0xc, usize::from(enabled), 0));
            let (ids, caption) = if enabled {
                (-100_002, "Walk mode: ON")
            } else {
                (-100_001, "Walk mode: OFF")
            };
            // The toggle's own click changes it too.
            ui.write(button, move |w, _| {
                if let Some(b) = w.as_any_mut().downcast_mut::<ButtonWidget>() {
                    b.button.caption_tooltip = Some((ids, caption.encode_utf16().collect()));
                }
            });
        }
    }
}

/// `FBaseWalkIconLayout::Calculate`: the toggle's offset and half extents
/// on the Win3D z = -1 plane, left of the toolbar's left edge by a gap and
/// level with its centre, kept on the screen.
#[must_use]
pub fn icon_layout(
    half_width: f32,
    half_height: f32,
    x_scale: f32,
    y_scale: f32,
    toolbar_left: f32,
    toolbar_center_y: f32,
) -> (Vector, Vector) {
    let e = f64::from;
    let radius = ICON_HALF_EXTENT;
    let half_x = (e(radius) * e(x_scale)) as f32;
    let half_y = (e(radius) * -e(y_scale)) as f32;
    let gap = (e(0.008) * e(x_scale)) as f32;
    // `std::fmax` / `std::fmin` on their float arguments.
    let center_x = fmax(
        (e(half_x) + e(gap)) as f32,
        (e(toolbar_left) - e(gap) - e(half_x)) as f32,
    );
    let center_y = fmax(
        (e(half_y) + e(gap)) as f32,
        fmin(
            (e(half_height) * 2.0 - e(half_y) - e(gap)) as f32,
            toolbar_center_y,
        ),
    );
    let position = Vector::new(
        ((e(center_x) - e(half_width)) / e(x_scale)) as f32,
        ((e(center_y) - e(half_height)) / e(y_scale)) as f32,
        -1.0,
    );
    (position, Vector::new(radius, radius, 0.0))
}

/// `std::fmax`: a NaN argument gives the other.
fn fmax(a: f32, b: f32) -> f32 {
    a.max(b)
}

/// `std::fmin`: a NaN argument gives the other.
fn fmin(a: f32, b: f32) -> f32 {
    a.min(b)
}

/// `FBaseWalkPanel::UpdatePlacement`: with the NavBar, its maneuver frame
/// and a room button, the toolbar's left edge (the frame's bounding sphere
/// projected through the Win3D camera) and the room buttons' centre line
/// give the toggle's offset and half extents ([`icon_layout`]); then the
/// panel is placed again at its own position. False when one is missing
/// or the frame has no extent.
fn update_placement(ui: &mut Ui, panel: NodeId) -> bool {
    let Some(bar) = ui.find_by_name(super::nav_bar::NAME) else {
        return false;
    };
    let Some((frame, room)) = ui.widget::<NavBar>(bar).and_then(|nav| {
        let room = nav.buttons.iter().find(|b| b.room_switch)?.control;
        Some((nav.maneuver_frame?, room))
    }) else {
        return false;
    };
    let Some((radius, local, transform)) = ui
        .win_control(frame)
        .and_then(|c| c.mesh.as_deref())
        .map(|m| {
            let (radius, local) = m.extent(0);
            (radius, local, m.transform())
        })
    else {
        return false;
    };
    if radius <= 0.0 {
        return false;
    }
    let Some(room_at) = ui
        .win_control(room)
        .and_then(|c| c.mesh.as_deref())
        .map(|m| m.position())
    else {
        return false;
    };
    let e = f64::from;
    let m = &transform.rotation.m;
    let t = transform.translation;
    let centre = |row: usize, t: f32| {
        (e(t) + e(m[row][0]) * e(local.x) + e(m[row][1]) * e(local.y) + e(m[row][2]) * e(local.z))
            as f32
    };
    let (cx, cz) = (centre(0, t.x), centre(2, t.z));
    let camera = &ui.camera;
    let (half_width, half_height, x_scale, y_scale) = (
        camera.half_width,
        camera.half_height,
        camera.x_scale,
        camera.y_scale,
    );
    let toolbar_left = (e(half_width) + (e(cx) - e(radius)) * e(x_scale) / -e(cz)) as f32;
    let toolbar_center_y = (e(half_height) + e(room_at.y) * e(y_scale) / -e(room_at.z)) as f32;
    let (offset, half_extents) = icon_layout(
        half_width,
        half_height,
        x_scale,
        y_scale,
        toolbar_left,
        toolbar_center_y,
    );
    let Some(button) = ui.widget::<BaseWalkPanel>(panel).and_then(|p| p.button) else {
        return false;
    };
    if let Some(c) = ui.win_control_mut(button) {
        c.offset = offset;
        c.half_extents = half_extents;
    }
    let position = ui.node(panel).map(|n| n.position);
    if let Some(position) = position {
        ui.set_position(panel, position);
    }
    true
}

/// `BaseWalkTick`'s panel part: the panel made on the first tick in the
/// base (a failed one deleted), then placed and hidden with its children
/// while it cannot be placed, a modal holds the capture, the letterbox is
/// out (`letterbox_amount`) or the software cursor is off, unless a look
/// hid it and the interface still fades.
pub fn tick(ui: &mut Ui, walk: &SharedWalk, letterbox_amount: f32) {
    let panel = match ui.find_by_name(NAME) {
        Some(id) => id,
        None => match ui.create_by_class(Some(NAME), NAME, None, &mut Payload::None) {
            Some(id) => {
                if let Some(panel) = ui.widget_mut::<BaseWalkPanel>(id) {
                    panel.walk = walk.clone();
                }
                id
            }
            None => return,
        },
    };
    let placed = update_placement(ui, panel);
    let hide = !placed
        || ui.modal_capture_count != 0
        || letterbox_amount != 0.0
        || (!ui.cursor_drawn && !draws_interface(ui));
    base::set_hidden_with_children(ui, panel, hide);
}

/// `BaseWalkShouldDrawInterface`: a look hid the cursor and the base's
/// interface still shows while it fades, with no NeuroNet screen, modal or
/// pause and no location in transition.
pub fn draws_interface(ui: &mut Ui) -> bool {
    ui.look_shows_interface
        && !ui.services.nn_screen_up()
        && ui.modal_capture_count == 0
        && !ui.services.server_tick_paused()
        && !ui.services.location_in_transition()
}

/// `BaseWalkLeaveBase`'s panel part: walk mode off with the panel deleted.
pub fn leave(ui: &mut Ui) {
    if let Some(id) = ui.find_by_name(NAME) {
        ui.delete_tree(id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use neuron_client::ui::services::{MontageTile, UiServices};
    use neuron_client::ui::tree::{ACTIVE, VISIBLE};
    use neuron_client::ui::widescreen::Surface;

    /// Services that answer a montage tile of scale 0.04 for every mesh.
    struct Tiles;
    impl UiServices for Tiles {
        fn montage_tile(&mut self, _path: &[u8]) -> Option<MontageTile> {
            Some(MontageTile {
                index: 3,
                scale: 0.04,
                ..MontageTile::default()
            })
        }
    }

    fn ui(tiles: bool) -> Ui {
        let mut ui = Ui::new(Surface::new(1024, 768));
        neuron_client::ui::controls::register(&mut ui.factory);
        register(&mut ui.factory);
        if tiles {
            ui.services = Box::new(Tiles);
        }
        ui
    }

    /// `FBaseWalkPanel::Create`: the root at layer 0x6c / 6 with its toggle
    /// on the shared tile at the compact scale, not selected, its tooltip
    /// "Walk mode: OFF"; the toggle's click turns walk mode on, selects it
    /// and makes the tooltip "Walk mode: ON", a second turns it off.
    /// Without the room's NavBar the tick hides the panel, and leaving the
    /// base deletes it.
    #[test]
    fn the_toggle_flips_walk_mode_and_its_selection() {
        let mut ui = ui(true);
        let walk = SharedWalk::default();
        tick(&mut ui, &walk, 0.0);
        let panel = ui.find_by_name(NAME).expect("the panel");
        let node = ui.node(panel).expect("its node");
        assert_eq!((node.draw_layer, node.draw_sub_layer), (0x6c, 6));
        assert_eq!(node.flags & (ACTIVE | VISIBLE), 0, "hidden: no NavBar");
        let button = ui.find_by_name(TOGGLE).expect("the toggle");
        assert_eq!(ui.node(button).and_then(|n| n.class_name), None);
        let tile = ui
            .widget::<ButtonWidget>(button)
            .and_then(|b| b.button.montage_tile)
            .expect("its tile");
        assert_eq!((tile.index, tile.scale), (3, ICON_SCALE));
        let selected = |ui: &Ui| {
            ui.widget::<ButtonWidget>(button)
                .is_some_and(|b| b.button.bits & 0x40 != 0)
        };
        assert!(!selected(&ui));
        let tip = |ui: &Ui| {
            ui.widget::<ButtonWidget>(button)
                .and_then(|b| b.button.caption_tooltip.clone())
                .map(|(ids, caption)| (ids, String::from_utf16_lossy(&caption)))
        };
        assert_eq!(tip(&ui), Some((-100_001, "Walk mode: OFF".to_owned())));
        // The toggle's own click, during which the panel changes it.
        let click = |ui: &mut Ui| {
            ui.with_widget(button, (), |w, ui| {
                let b = w.as_any_mut().downcast_mut::<ButtonWidget>().unwrap();
                b.button.activate(ui, button);
            });
        };
        click(&mut ui);
        assert!(walk.borrow().enabled);
        assert!(selected(&ui));
        assert_eq!(tip(&ui), Some((-100_002, "Walk mode: ON".to_owned())));
        click(&mut ui);
        assert!(!walk.borrow().enabled);
        assert!(!selected(&ui));
        assert_eq!(tip(&ui), Some((-100_001, "Walk mode: OFF".to_owned())));
        tick(&mut ui, &walk, 0.0);
        assert_eq!(ui.find_by_name(NAME), Some(panel), "made once");
        leave(&mut ui);
        assert_eq!(ui.find_by_name(NAME), None);
        assert_eq!(ui.find_by_name(TOGGLE), None);
        assert!(!ui.contains(panel) && !ui.contains(button), "deleted");
    }

    /// Without the toggle's montage tile the panel is not made.
    #[test]
    fn no_tile_makes_no_panel() {
        let mut ui = ui(false);
        let walk = SharedWalk::default();
        tick(&mut ui, &walk, 0.0);
        assert_eq!(ui.find_by_name(NAME), None);
    }

    /// `FBaseWalkIconLayout::Calculate` at 1024 x 768 behind a toolbar whose
    /// left edge is at x 300 and centre at y 700: the icon's centre 8 units
    /// of x scale left of the edge, at the toolbar's height, on the z = -1
    /// plane; with the toolbar off the screen's left it stays on it.
    #[test]
    fn the_icon_sits_left_of_the_toolbar_on_the_screen() {
        let (hw, hh) = (512.0f32, 384.0f32);
        let (xs, ys) = (886.81f32, -886.81f32);
        let (at, half) = icon_layout(hw, hh, xs, ys, 300.0, 700.0);
        let r = ICON_HALF_EXTENT;
        assert_eq!(half, Vector::new(r, r, 0.0));
        assert_eq!(at.z, -1.0);
        let screen_x = f64::from(at.x) * f64::from(xs) + f64::from(hw);
        let expect = 300.0 - 0.008 * f64::from(xs) - f64::from(r) * f64::from(xs);
        assert!((screen_x - expect).abs() < 1e-3, "{screen_x} {expect}");
        let screen_y = f64::from(at.y) * f64::from(ys) + f64::from(hh);
        assert!((screen_y - 700.0).abs() < 1e-3, "{screen_y}");
        let (left, _) = icon_layout(hw, hh, xs, ys, -50.0, 700.0);
        let left_x = f64::from(left.x) * f64::from(xs) + f64::from(hw);
        let min = f64::from(r) * f64::from(xs) + 0.008 * f64::from(xs);
        assert!((left_x - min).abs() < 1e-2, "{left_x} {min}");
    }
}
