//! `HudTargetableObjects` (`hud_targetable_objects.cpp`, the
//! `[Targetable_Objects]` section of `hud.ini`): the brackets, arrows and
//! reticle drawn over the objects in space, the range read-out under the
//! reticle and the four alert icons (missile, trail, radiation, lag).
//!
//! The port so far: the construction and the window tree (the
//! constructor, with `Create`'s body inlined, and its range read-out and
//! alerts), `Render`'s aim ([`aim`]), its contacts' rebuild ([`contacts`])
//! and the target's labels ([`targeting`]), and the pick of a click
//! (`OnEvent` 6, [`pick`]). The constructor's 19 mesh holders and their
//! boxes, the `ButtonMontage` tiles, the fonts and the waypoint captions,
//! which only the draw reads, come with the contacts' draw (the brackets,
//! arrows and reticle tiles) and the alerts' updates, with the HUD's draw
//! (P5.7, D2007).

use neuron_client::ui::children::{
    StaticInit, TextInit, create_static_control, create_text_control,
};
use neuron_client::ui::control::{WinControl, base};
use neuron_client::ui::message::MouseButton;
use neuron_client::ui::pulse::palette;
use neuron_client::ui::tree::{DrawHost, NodeId, Payload, Property, Ui, Widget};
use neuron_core::ini::IniReader;
use neuron_core::math::{Matrix, Vector};

use super::{HudItem, RenderCx};

pub mod aim;
pub mod contacts;
pub mod pick;
pub mod targeting;

/// The factory's section, the element's name and the window's name and
/// class name.
pub const SECTION: &[u8] = b"Targetable_Objects";
/// The HUD event the window registers for (a pick).
pub const EVENT: u32 = 6;
/// The range read-out's caption ("RANGE: ").
pub const RANGE_IDS: u32 = 0x453;

/// An alert: name, mesh, offset, tooltip (0: none).
type Alert = (&'static [u8], &'static [u8], [f32; 3], i32);

const ALERTS: [Alert; 4] = [
    (
        b"MissileAlert",
        b"Interface\\hud\\HUD_missilealert.3db",
        [0.126, 0.213, -0.6],
        0x4d0,
    ),
    (
        b"TrailAlert",
        b"Interface\\hud\\HUD_trailalert.3db",
        [-0.126, 0.213, -0.6],
        0x616,
    ),
    (
        b"RadiationAlert",
        b"Interface\\hud\\HUD_radiationalert.3db",
        [0.126, 0.177, -0.6],
        0x617,
    ),
    (
        b"LagAlert",
        b"Interface\\multiplayer\\MULTI_lag.3db",
        [-0.126, 0.177, -0.6],
        0,
    ),
];

/// The window (`HudTargetableObjects`'s `WinControl` face).
#[derive(Default)]
pub struct HudTargetableObjects {
    pub control: WinControl,
    pub reticle_range_text: Option<NodeId>,
    pub missile_alert: Option<NodeId>,
    pub trail_alert: Option<NodeId>,
    pub radiation_alert: Option<NodeId>,
    pub lag_alert: Option<NodeId>,
    /// The alerts' blink timers, periods and states after construction.
    pub missile_blink_timer: f32,
    pub missile_blink_period: f32,
    pub missile_blink_on: bool,
    pub trail_blink_timer: f32,
    pub trail_blink_period: f32,
    pub trail_blink_on: bool,
    pub radiation_blink_timer: f32,
    pub radiation_blink_on: bool,
    pub lag_timer: f32,
    pub lag_blink_on: bool,
    /// `PickSubObjId` (`SUBOBJ_ID_NONE`) and `PickId`.
    pub pick_sub_obj_id: u16,
    pub pick_id: u32,
    /// The targeting's state ([`targeting::Targeting`]).
    pub targeting: targeting::Targeting,
    /// `RayHit`: the camera ray under the cursor this frame.
    pub ray_hit: aim::CameraRayHit,
    /// `LeadMarkers`.
    pub lead_markers: Vec<aim::LeadMarker>,
    /// `AimPoint`.
    pub aim_point: Vector,
    /// The contacts' records and the hot contact (`RebuildContacts`).
    pub contacts: contacts::ContactState,
    /// The scene the last `Render` read, which the pick of a click reads
    /// (D1283); `None` when `Render` did not run its draw.
    pub scene: Option<contacts::ContactScene>,
    /// The waypoints the rebuild reads (none kept yet).
    pub nav: contacts::NavInputs,
    /// What the draw leaves the pick (nothing yet, D2007).
    pub hover: pick::PickHover,
    /// `bPickPending`: the key-down's quiet pick found something.
    pub pick_pending: bool,
    /// The select-target command 0x1c a click sends (`SpaceSendCommand`):
    /// the object and its sub-object, which [`super::apply_commands`]
    /// applies to the player's ship.
    pub pending_select: Option<(u32, u16)>,
    /// The waypoint a click selected (`HudWaypointSelectPlayerWaypoint`,
    /// `HudWaypointSelectBestPath`), for the waypoints to take.
    pub nav_select: Option<pick::NavSelect>,
    /// `IsMouseFlightUnlocked` and `IsMouseFlightHoldThresholdReached` as
    /// the HUD's last flight update read them.
    pub mouse_flight_unlocked: bool,
    pub mouse_flight_hold_reached: bool,
}

impl HudTargetableObjects {
    /// `PickUnderCursor(quiet)` over the scene the last `Render` read:
    /// `PickId` and `PickSubObjId` cleared, then set from the pick
    /// ([`pick::pick_under_cursor`]); false without a scene.
    pub fn pick_under_cursor(&mut self, cursor: (i32, i32), quiet: bool) -> bool {
        self.pick_sub_obj_id = SUBOBJ_ID_NONE;
        self.pick_id = 0;
        let Some(scene) = self.scene.as_ref() else {
            return false;
        };
        let result = pick::pick_under_cursor(&mut self.contacts, scene, &self.hover, cursor, quiet);
        self.pick_id = result.id;
        self.pick_sub_obj_id = result.sub_obj_id;
        if result.nav_select.is_some() {
            self.nav_select = result.nav_select;
        }
        result.picked
    }

    /// `OnEvent(msg)` past its gates (the mouse pick not blocked, no
    /// hovered window, event 6, mouse flight not held past its threshold
    /// while unlocked): a press re-picks quietly and remembers whether it
    /// found something; a release picks (unless the press found something
    /// or an id stands) and sends the select-target command for the
    /// picked object, which takes the event. The record's +0x1a flag (a
    /// double click) is clear on a release, so the port's record, which
    /// lacks it, reads it as clear.
    pub fn on_pick_event(&mut self, cursor: (i32, i32), down: bool) -> bool {
        if self.mouse_flight_hold_reached && self.mouse_flight_unlocked {
            return false;
        }
        if down {
            self.pick_pending = self.pick_under_cursor(cursor, true);
            return false;
        }
        if self.pick_id == 0 && !self.pick_pending {
            self.pick_under_cursor(cursor, false);
        }
        self.pick_pending = false;
        if self.pick_id == 0 {
            return false;
        }
        self.pending_select = Some((self.pick_id, self.pick_sub_obj_id));
        true
    }
}

/// `HudTargetableObjects::OnEvent(msg)` of the window `node`: with the
/// mouse pick blocked (`HudIsMousePickBlocked`) or a hovered window
/// (`Win3DGetHover`) nothing; else event 6 ([`HudTargetableObjects::on_pick_event`])
/// at the software cursor.
pub fn on_event(
    ui: &mut Ui,
    node: NodeId,
    msg: u32,
    record: &neuron_client::ui::services::HudRecord,
) -> bool {
    if super::contact_list::mouse_pick_blocked(ui) || ui.hover().is_some() || msg != EVENT {
        return false;
    }
    let cursor = ui.cursor;
    ui.widget_mut::<HudTargetableObjects>(node)
        .is_some_and(|t| t.on_pick_event(cursor, record.down))
}

/// The mouse flight's state the pick's gate reads.
pub fn set_mouse_flight(ui: &mut Ui, window: NodeId, unlocked: bool, hold_reached: bool) {
    if let Some(t) = ui.widget_mut::<HudTargetableObjects>(window) {
        t.mouse_flight_unlocked = unlocked;
        t.mouse_flight_hold_reached = hold_reached;
    }
}

/// The select-target command a click sent, taken.
pub fn take_pending_select(ui: &mut Ui, window: NodeId) -> Option<(u32, u16)> {
    ui.widget_mut::<HudTargetableObjects>(window)
        .and_then(|t| t.pending_select.take())
}

/// `kGameOptPlayerGroup` and `kGameOptAutoAim`.
const OPT_PLAYER_GROUP: u32 = 0x35;
const OPT_AUTO_AIM: u32 = 0x36;

/// `Render`'s aim, under the same gate as its draw (the interface and HUD
/// options on, the cursor drawn, a player): the camera ray under the
/// cursor past the player's object ([`aim::camera_ray_pick`]), the
/// contacts rebuilt ([`contacts::rebuild_contacts`] over the scene, which
/// the window keeps for the pick), the lead markers rebuilt
/// ([`aim::collect_lead_markers`]) and the aim point
/// ([`aim::update_aim_point`]). Without the draw the kept scene is
/// dropped.
pub fn update_aim(ui: &mut Ui, window: NodeId, scene: &mut super::RenderScene<'_>, player: bool) {
    let options = ui
        .services
        .game_option(super::maneuvers::OPT_INTERFACE_GROUP)
        != 0
        && ui.services.game_option(super::maneuvers::OPT_HUD) != 0;
    if !(options && ui.cursor_drawn && player) {
        if let Some(t) = ui.widget_mut::<HudTargetableObjects>(window) {
            t.scene = None;
        }
        return;
    }
    let auto_aim_5 =
        ui.services.game_option(OPT_PLAYER_GROUP) > 0 && ui.services.game_option(OPT_AUTO_AIM) == 5;
    let (cx, cy) = ui.cursor;
    let surface = ui.camera.surface;
    let Some(t) = ui.widget_mut::<HudTargetableObjects>(window) else {
        return;
    };
    #[allow(clippy::cast_precision_loss)]
    let at = (cx as f32, cy as f32);
    t.ray_hit = aim::camera_ray_pick(
        scene.world,
        &scene.listener,
        scene.system,
        at,
        scene.ship,
        true,
    );
    t.hover = pick::PickHover::default();
    let contact_scene = contacts::ContactScene::read(
        scene.world,
        scene.ship,
        &scene.listener,
        surface,
        scene.objects,
        &t.nav,
        &t.ray_hit,
    );
    contacts::rebuild_contacts(&mut t.contacts, &contact_scene, (cx, cy));
    t.scene = Some(contact_scene);
    t.lead_markers = aim::collect_lead_markers(
        scene.world,
        scene.ship,
        &scene.listener,
        surface,
        scene.objects,
    );
    let frame = aim::AimFrame {
        player: scene.ship,
        camera: &scene.listener,
        surface,
        cursor: (cx, cy),
        auto_aim_5,
    };
    if let Some(point) = aim::update_aim_point(scene.world, &frame, &t.lead_markers, &t.ray_hit) {
        t.aim_point = point;
    }
}

/// `SUBOBJ_ID_NONE`.
const SUBOBJ_ID_NONE: u16 = 0xffff;

/// `CreateAlert`: a static control with a 0.018 square box, red, its
/// tooltip unless 0, hidden.
fn create_alert(ui: &mut Ui, id: NodeId, (name, mesh, [x, y, z], ids): Alert) -> Option<NodeId> {
    let alert = create_static_control(
        ui,
        id,
        name,
        Some(mesh),
        &StaticInit {
            offset: Vector::new(x, y, z),
            half_extents: Vector::new(0.018, 0.018, 0.0),
            no_wire_render: true,
            no_clear_render: true,
            ..StaticInit::default()
        },
    )?;
    let red = palette::RED.to_le_bytes();
    ui.property(alert, Property::Colours(red, red));
    if ids != 0 {
        ui.property(alert, Property::ToolTip(ids));
    }
    ui.property(alert, Property::Hidden(true));
    Some(alert)
}

impl Widget for HudTargetableObjects {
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
    /// `HudTargetableObjects::Create`: the position again, `Win3D::Create`,
    /// and on success event 6.
    fn create(
        &mut self,
        ui: &mut Ui,
        id: NodeId,
        parent: Option<NodeId>,
        _payload: &mut Payload<'_>,
    ) -> bool {
        let position = ui.node(id).map_or(Vector::ZERO, |n| n.position);
        base::set_position(ui, id, &mut self.control, position);
        if !ui.base_create(id, parent) {
            return false;
        }
        ui.services.register_event(id, EVENT);
        true
    }
    fn destroy(&mut self, ui: &mut Ui, id: NodeId) {
        base::destroy(ui, id, &mut self.control);
    }
    fn on_delete(&mut self, ui: &mut Ui, id: NodeId) {
        base::on_delete(ui, id, &mut self.control);
    }
    fn draw(&mut self, ui: &mut Ui, id: NodeId, host: &mut dyn DrawHost) {
        ui.draw_children(id, host);
    }
    fn mouse_event(&mut self, ui: &mut Ui, id: NodeId, event: MouseButton) -> bool {
        base::mouse_event(ui, id, self, event)
    }
    fn broadcast(&mut self, ui: &mut Ui, id: NodeId, msg: u32, _a: u32, _b: u32) -> bool {
        base::broadcast(ui, id, self, msg)
    }
    fn property(&mut self, ui: &mut Ui, id: NodeId, property: Property<'_>) -> isize {
        base::property(ui, id, self, property)
    }
}

/// The element (`HudTargetableObjects`'s `HUDItem` face).
#[derive(Debug)]
pub struct HudTargetableObjectsItem {
    pub window: NodeId,
}

impl HudItem for HudTargetableObjectsItem {
    fn name(&self) -> &[u8] {
        SECTION
    }
    fn type_name(&self) -> &'static str {
        "class HudTargetableObjects"
    }
    fn window(&self) -> Option<NodeId> {
        Some(self.window)
    }
    /// `Render`: with the interface or the HUD option off, the cursor not
    /// drawn or no player, the alerts hidden and nothing else; otherwise
    /// the target's reticle labels ([`targeting::draw_target_reticle`]).
    fn render(&mut self, ui: &mut Ui, cx: &RenderCx) {
        let options = ui
            .services
            .game_option(super::maneuvers::OPT_INTERFACE_GROUP)
            != 0
            && ui.services.game_option(super::maneuvers::OPT_HUD) != 0;
        let input = cx.targeting.filter(|t| t.player);
        let (true, true, Some(input)) = (options, ui.cursor_drawn, input) else {
            let alerts = ui.widget::<HudTargetableObjects>(self.window).map(|t| {
                [
                    t.missile_alert,
                    t.trail_alert,
                    t.radiation_alert,
                    t.lag_alert,
                ]
            });
            for alert in alerts.into_iter().flatten().flatten() {
                ui.property(alert, Property::Hidden(true));
            }
            return;
        };
        let Some((label, mut state)) = ui
            .widget::<HudTargetableObjects>(self.window)
            .and_then(|t| Some((t.reticle_range_text?, t.targeting)))
        else {
            return;
        };
        targeting::draw_target_reticle(ui, label, &mut state, &input, f64::from(cx.dt));
        if let Some(t) = ui.widget_mut::<HudTargetableObjects>(self.window) {
            t.targeting = state;
        }
    }
}

/// `ClientMeshQueryAabb` of a mesh file through the interface's loader:
/// the box's height (y max - y min) and width (x max - x min); zero without
/// the loader, the mesh or a box.
fn mesh_extent(ui: &mut Ui, path: &[u8]) -> (f32, f32) {
    let aabb = ui
        .mesh_loader
        .as_mut()
        .and_then(|l| l.load(path, b""))
        .and_then(|m| m.aabb());
    aabb.map_or((0.0, 0.0), |b| {
        #[allow(clippy::cast_possible_truncation)]
        let d = |a: f32, b: f32| (f64::from(a) - f64::from(b)) as f32;
        (d(b[2], b[3]), d(b[0], b[1]))
    })
}

/// `HUDFACTORY<HudTargetableObjects>::Create`: the constructor (the
/// section's keys are not read), which runs `Create`'s body (`Create(0,
/// 0)`), names the window "Targetable_Objects", sets the blink timers, then
/// makes the range read-out, hidden and white, and the four alerts.
pub fn create(_reader: &mut IniReader, ui: &mut Ui) -> Option<Box<dyn HudItem>> {
    let id = ui.alloc(Some(Box::new(HudTargetableObjects::default())));
    ui.with_widget(id, false, |w, ui| {
        w.create(ui, id, None, &mut Payload::None)
    });
    if let Some(n) = ui.node_mut(id) {
        n.set_name(Some(SECTION));
        n.class_name = Some("Targetable_Objects");
    }
    let range = create_text_control(
        ui,
        id,
        b"ReticleRangeText",
        &TextInit {
            style: Some(b"HudSmall"),
            position: Vector::new(0.003, 0.0, 0.0),
            width: 0.171,
            height: 0.03,
            ids: RANGE_IDS,
            justification: 1,
            tooltip: 0,
            corner_anchor: false,
            ..TextInit::default()
        },
    );
    if let Some(range) = range {
        ui.property(range, Property::Hidden(true));
        ui.property(range, Property::Colour([0xff; 4], true));
    }
    let [missile, trail, radiation, lag] = ALERTS.map(|alert| create_alert(ui, id, alert));
    // `ReticleRect` from the reticle mesh's box.
    let reticle = mesh_extent(ui, b"interface\\hud\\hud_reticle.3db");
    if let Some(t) = ui.widget_mut::<HudTargetableObjects>(id) {
        t.missile_blink_timer = 0.1;
        t.missile_blink_period = 0.1;
        t.missile_blink_on = true;
        t.trail_blink_timer = 0.5;
        t.trail_blink_period = 0.5;
        t.trail_blink_on = true;
        t.radiation_blink_timer = 0.7;
        t.radiation_blink_on = true;
        t.lag_timer = 1.0;
        t.lag_blink_on = false;
        t.pick_sub_obj_id = SUBOBJ_ID_NONE;
        (t.targeting.reticle_height, t.targeting.reticle_width) = reticle;
        t.pick_id = 0;
        t.reticle_range_text = range;
        t.missile_alert = missile;
        t.trail_alert = trail;
        t.radiation_alert = radiation;
        t.lag_alert = lag;
    }
    Some(Box::new(HudTargetableObjectsItem { window: id }))
}

#[cfg(test)]
mod tests {
    use neuron_client::ui::tree::VISIBLE;
    use neuron_client::ui::widescreen::Surface;

    use super::*;

    #[test]
    fn the_constructor_makes_the_range_read_out_and_the_alerts_hidden() {
        let mut ui = Ui::new(Surface::new(1024, 768));
        let mut reader = IniReader::new();
        assert!(reader.open(b"hud.ini", b"[Targetable_Objects]\n".to_vec()));
        assert!(reader.read_header());
        let item = create(&mut reader, &mut ui).expect("an element");
        assert_eq!(item.name(), b"Targetable_Objects");
        assert_eq!(item.type_name(), "class HudTargetableObjects");
        let id = item.window().unwrap();
        let node = ui.node(id).unwrap();
        assert_eq!(node.name(), b"Targetable_Objects");
        assert_eq!(node.class_name, Some("Targetable_Objects"));
        assert!(node.is(VISIBLE));
        let children = ui.children(id);
        let names: Vec<_> = children
            .iter()
            .map(|&c| String::from_utf8_lossy(ui.node(c).unwrap().name()).into_owned())
            .collect();
        assert_eq!(
            names,
            [
                "ReticleRangeText",
                "MissileAlert",
                "TrailAlert",
                "RadiationAlert",
                "LagAlert"
            ]
        );
        assert!(children.iter().all(|&c| !ui.node(c).unwrap().is(VISIBLE)));
        let t = ui.widget::<HudTargetableObjects>(id).unwrap();
        assert_eq!(t.lag_alert, Some(children[4]));
        assert_eq!(ui.win_control(children[1]).unwrap().tooltip_ids, 0x4d0);
        assert_eq!(ui.win_control(children[4]).unwrap().tooltip_ids, 0);
        assert_eq!(
            ui.win_control(children[3]).unwrap().half_extents,
            Vector::new(0.018, 0.018, 0.0)
        );
    }
}
