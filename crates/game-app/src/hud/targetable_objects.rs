//! `HudTargetableObjects` (`hud_targetable_objects.cpp`, the
//! `[Targetable_Objects]` section of `hud.ini`): the brackets, arrows and
//! reticle drawn over the objects in space, the range read-out under the
//! reticle and the four alert icons (missile, trail, radiation, lag).
//!
//! The port: the construction and the window tree (the constructor, with
//! `Create`'s body inlined, its range read-out and alerts, the mesh boxes,
//! the `ButtonMontage` tiles and the waypoint captions the draw reads),
//! `Render` ([`render_frame`]: the aim of [`aim`], the contacts' rebuild of
//! [`contacts`], the marks of [`reticle`] over the objects' looks of
//! [`looks`], the lead markers' crosses and the alerts of [`alerts`]),
//! recorded as draw calls ([`draw`]) the window replays on the interface
//! pass (D1284), and the pick of a click (`OnEvent` 6, [`pick`]).
//!
//! The target's caption and toughness strings and the other players' name
//! labels are [`labels`]', `Render`'s cursor (with the fire attitude of
//! [`aim::update_aim`]) and object tooltip [`cursor`]'s.

use neuron_client::ui::children::{
    StaticInit, TextInit, create_static_control, create_text_control,
};
use neuron_client::ui::control::{WinControl, base};
use neuron_client::ui::controls::text_control::{ControlText, FontText};
use neuron_client::ui::message::MouseButton;
use neuron_client::ui::pulse::palette;
use neuron_client::ui::tree::{DrawHost, NodeId, Payload, Property, Ui, Widget};
use neuron_core::ini::IniReader;
use neuron_core::math::{Matrix, Vector};

use super::{HudItem, RenderCx};

pub mod aim;
pub mod alerts;
pub mod contacts;
pub mod cursor;
pub mod draw;
pub mod labels;
pub mod looks;
pub mod pick;
pub mod reticle;
pub mod targeting;

/// The factory's section, the element's name and the window's name and
/// class name.
pub const SECTION: &[u8] = b"Targetable_Objects";
/// The HUD event the window registers for (a pick).
pub const EVENT: u32 = 6;
/// The range read-out's caption ("RANGE: ").
pub const RANGE_IDS: u32 = 0x453;
/// The waypoint captions (`WaypointLabel`, `BestPathLabel`).
const WAYPOINT_IDS: u32 = 0x442;
const BEST_PATH_IDS: u32 = 0x443;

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
    /// The alerts' blink timers, periods and states.
    pub alerts: alerts::Alerts,
    /// The NeuroNet voice lines the alerts queued (`QueueHazardVoiceLine`)
    /// since the HUD's render took them ([`take_voices`]).
    pub voices: Vec<u32>,
    /// `G_HudTargetableBlinkTimer` and `G_bHudTargetableBlinkPhase`:
    /// `Render`'s half-second toggle (read nowhere).
    pub blink_timer: f32,
    pub blink_phase: bool,
    /// The `ButtonMontage` tiles and the meshes' boxes the draw reads.
    pub tiles: reticle::Tiles,
    pub boxes: reticle::Boxes,
    /// `WaypointLabel` and `BestPathLabel`.
    pub captions: draw::Captions,
    /// The calls the last `Render` recorded, which the window's draw
    /// replays (D1284).
    pub draw_list: draw::DrawList,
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
    /// The scene the last `Render` read; the pick of a click reads it
    /// again at the click (D1283). `None` when `Render` did not run its
    /// draw.
    pub scene: Option<contacts::ContactScene>,
    /// The view the last `Render` read the scene through: the listener
    /// camera, the star system and the player's ship, which nothing
    /// changes between that draw and the next frame's dispatch.
    pub pick_view: Option<PickView>,
    /// The waypoints the rebuild reads.
    pub nav: contacts::NavInputs,
    /// The comm's watched speakers (`HudCommIsWatchedObjectId`), set each
    /// frame from the receiver.
    pub comm_watched: [u32; 2],
    /// What the draw leaves the pick (`G_HudHoverRecord`,
    /// `G_HudPickOverrideId`).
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
    /// The target's caption cache, toughness key and fonts.
    pub labels: labels::TargetLabels,
    /// `bFireAttitude`, `FireAttitude`.
    pub fire: cursor::FireAttitude,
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

/// The view a pick reads the scene through ([`HudTargetableObjects::pick_view`]).
#[derive(Clone, Debug, PartialEq)]
pub struct PickView {
    pub listener: neuron_client::ui::camera::Camera,
    pub system: u32,
    pub ship: Option<game_sim::object::ObjHandle>,
}

/// `HudTargetableObjects::OnEvent(msg)` of the window `node`: with the
/// mouse pick blocked (`HudIsMousePickBlocked`) or a hovered window
/// (`Win3DGetHover`) nothing; else event 6 at the software cursor, whose
/// pick reads the world: the window asks the client
/// ([`crate::client::ClientRequest::HudPick`], decision O70), which runs
/// [`serve_pick`] as the handler returns and takes the event when the
/// pick does.
pub fn on_event(
    ui: &mut Ui,
    node: NodeId,
    msg: u32,
    record: &neuron_client::ui::services::HudRecord,
) -> bool {
    if super::contact_list::mouse_pick_blocked(ui) || ui.hover().is_some() || msg != EVENT {
        return false;
    }
    if ui.widget::<HudTargetableObjects>(node).is_none() {
        return false;
    }
    let cursor = ui.cursor;
    ui.request(crate::client::ClientRequest::HudPick {
        window: node,
        cursor,
        down: record.down,
    });
    false
}

/// The client's side of `OnEvent` 6 (`PickUnderCursor`): the camera ray
/// cast again at the click's cursor past the player's ship
/// (`CameraRayPick`, [`aim::camera_ray_pick`]) and the scene read as it
/// is now ([`contacts::ContactScene::read`]: the scan list, the
/// projections, the ray's object, the client's solars), through `live`
/// (the space state's listener camera, star system and player's ship at
/// the click, when the client can lend them) or else the view the last
/// `Render` kept, then the press's or release's pick
/// ([`HudTargetableObjects::on_pick_event`]); whether it takes the event.
/// With neither nothing is picked.
pub fn serve_pick(
    ui: &mut Ui,
    window: NodeId,
    cursor: (i32, i32),
    down: bool,
    live: Option<PickView>,
    world: &mut game_sim::object::World,
    objects: &crate::objects::ClientObjects,
) -> bool {
    let surface = ui.camera.surface;
    let Some(t) = ui.widget_mut::<HudTargetableObjects>(window) else {
        return false;
    };
    let Some(view) = live.or_else(|| t.pick_view.clone()) else {
        return false;
    };
    #[allow(clippy::cast_precision_loss)]
    let at = (cursor.0 as f32, cursor.1 as f32);
    t.ray_hit = aim::camera_ray_pick(world, &view.listener, view.system, at, view.ship, true);
    t.scene = Some(contacts::ContactScene::read(
        world,
        view.ship,
        &view.listener,
        surface,
        objects,
        &t.nav,
        &t.ray_hit,
    ));
    t.on_pick_event(cursor, down)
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

/// `Render`'s body ([`render_frame`]) under its gate (the interface and
/// HUD options on, the cursor drawn, a player); without it the kept scene
/// and the recorded calls are dropped.
pub fn update_aim(ui: &mut Ui, window: NodeId, scene: &mut super::RenderScene<'_>, player: bool) {
    let options = ui
        .services
        .game_option(super::maneuvers::OPT_INTERFACE_GROUP)
        != 0
        && ui.services.game_option(super::maneuvers::OPT_HUD) != 0;
    if !(options && ui.cursor_drawn && player) {
        if let Some(t) = ui.widget_mut::<HudTargetableObjects>(window) {
            t.scene = None;
            t.pick_view = None;
            t.draw_list.items.clear();
        }
        return;
    }
    render_frame(ui, window, scene);
}

/// `Render`'s half-second toggle: past 0.5 wound down, the phase flipped
/// once per 0.5 taken off.
fn advance_blink(timer: &mut f32, phase: &mut bool, dt: f32) {
    let mut t = f64::from(*timer) + f64::from(dt);
    *timer = draw::r(t);
    if t > 0.5 {
        while t > 0.5 {
            t -= 0.5;
            *phase = !*phase;
        }
        *timer = draw::r(t);
    }
}

/// `HudTargetableObjects::Render` past its gate: the camera ray under the
/// cursor past the player's object ([`aim::camera_ray_pick`]), the lead
/// markers cleared, the half-second toggle, the contacts rebuilt
/// ([`contacts::rebuild_contacts`] over the scene, which the window keeps
/// for the pick), the contacts' marks ([`reticle::draw_contact_markers`])
/// and the reticle ([`reticle::draw_target_reticle`]) over the objects'
/// looks ([`looks::LookReader`]), the bucket's lead markers
/// ([`aim::collect_lead_markers`]) and their crosses for a player ship
/// neither in a trade lane nor cruising, the aim point
/// ([`aim::update_aim_point`]) and the alerts ([`alerts`]). The draw's
/// calls are kept for the window's draw.
#[allow(clippy::too_many_lines)]
pub fn render_frame(ui: &mut Ui, window: NodeId, scene: &mut super::RenderScene<'_>) {
    let auto_aim_5 =
        ui.services.game_option(OPT_PLAYER_GROUP) > 0 && ui.services.game_option(OPT_AUTO_AIM) == 5;
    let pick_blocked = super::contact_list::mouse_pick_blocked(ui);
    let (cx, cy) = ui.cursor;
    let surface = ui.camera.surface;
    // `GetClientFrameTimeCapped`: the frame time the interface's update
    // ran with this frame (`DeltaSeconds` is the same, as a `float`).
    let dt = ui.frame_time;
    let hud_waypoint = super::waypoint::live_position(ui, scene.world);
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
    t.lead_markers.clear();
    #[allow(clippy::cast_possible_truncation)]
    advance_blink(&mut t.blink_timer, &mut t.blink_phase, dt as f32);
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
    t.pick_view = Some(PickView {
        listener: scene.listener,
        system: scene.system,
        ship: scene.ship,
    });
    let handles: Vec<Option<game_sim::object::ObjHandle>> = scan_handles(scene.world, scene.ship);
    let mut looks = looks::LookReader {
        world: scene.world,
        ship: scene.ship,
        listener: &scene.listener,
        surface,
        objects: scene.objects,
    }
    .read();
    let mut captions = std::mem::take(&mut t.captions);
    let mut target_labels = t.labels;
    let me = scene
        .ship
        .and_then(|h| scene.world.get(h))
        .map_or((Vector::ZERO, 0), |o| {
            (o.engine.position, o.simple.system.unwrap_or(0))
        });
    let known = crate::hud::known::Known {
        visited: scene.visited,
        objects: Some(scene.objects),
    };
    let target_label = looks
        .target
        .as_ref()
        .and_then(|(h, _)| labels::LabelObject::read(scene.world, *h, me.0, known));
    let system = crate::hud::target_view::caption_system(scene.world, me.1);
    looks.hud_waypoint = hud_waypoint;
    let mut list = draw::DrawList::default();
    let Some(t) = ui.widget_mut::<HudTargetableObjects>(window) else {
        return;
    };
    let mut state = t.targeting;
    let mut hover = t.hover;
    let mut leads = std::mem::take(&mut t.lead_markers);
    let contacts_state = t.contacts.clone();
    let nav = t.nav.clone();
    let (tiles, boxes) = (t.tiles, t.boxes);
    let label = t.reticle_range_text;
    let frame = reticle::MarkFrame {
        scene: &looks,
        handles: &handles,
        contacts: &contacts_state,
        nav: &nav,
        comm_watched: t.comm_watched,
        listener: scene.listener.world_transform(),
        cursor: (cx, cy),
        frame_time: dt,
        target_label: target_label.as_ref(),
        system,
    };
    {
        let mut out = reticle::MarkOut {
            list: &mut list,
            state: &mut state,
            hover: &mut hover,
            leads: &mut leads,
            tiles: &tiles,
            boxes: &boxes,
            captions: &mut captions,
            labels: &mut target_labels,
        };
        reticle::draw_contact_markers(ui, &frame, &mut out, pick_blocked);
        if let Some(label) = label {
            reticle::draw_target_reticle(ui, label, &frame, &mut out);
        }
    }
    leads.extend(aim::collect_lead_markers(
        scene.world,
        scene.ship,
        &scene.listener,
        surface,
        scene.objects,
    ));
    if looks.player_ship && !looks.lane_or_cruise {
        draw_lead_markers(&mut list, scene, &leads, surface);
    }
    let aim_frame = aim::AimFrame {
        player: scene.ship,
        camera: &scene.listener,
        surface,
        cursor: (cx, cy),
        auto_aim_5,
        objects: scene.objects,
    };
    let Some(t) = ui.widget_mut::<HudTargetableObjects>(window) else {
        return;
    };
    let aim = aim::update_aim(scene.world, &aim_frame, &leads, &t.ray_hit);
    t.targeting = state;
    t.hover = hover;
    t.lead_markers = leads;
    t.draw_list = list;
    t.captions = captions;
    t.labels = target_labels;
    if let Some((point, fire)) = aim {
        t.aim_point = point;
        t.fire = fire;
    }
    let fire = t.fire;
    let flight = (t.mouse_flight_unlocked, t.mouse_flight_hold_reached);
    update_alerts(ui, window, scene, &looks, &contacts_state, dt);
    let radar_range = ui
        .widget::<HudTargetableObjects>(window)
        .and_then(|t| t.scene.as_ref())
        .and_then(|s| s.radar_range);
    let inputs = cursor::CursorInputs {
        objects: scene.objects,
        ship: scene.ship,
        contacts: &contacts_state,
        scans: &handles,
        radar_range,
        system: me.1,
        visited: scene.visited,
    };
    let under = cursor::UnderCursor::read(scene.world, &inputs);
    cursor::apply(ui, &under, fire, system, flight.0, flight.1);
}

/// The player's scan list as handles (`None` for a gone object), in the
/// order [`looks::LookReader::read`] and [`contacts::ContactScene::read`]
/// read it.
fn scan_handles(
    world: &game_sim::object::World,
    ship: Option<game_sim::object::ObjHandle>,
) -> Vec<Option<game_sim::object::ObjHandle>> {
    let Some(o) = ship.and_then(|h| world.get(h)) else {
        return Vec::new();
    };
    o.as_equipped()
        .and_then(|e| e.equipment.first(game_sim::equip::types::SCANNER))
        .map(|s| match &s.kind {
            game_sim::equip::EquipKind::Scanner(sc) => sc.scans.clone(),
            _ => Vec::new(),
        })
        .unwrap_or_default()
        .into_iter()
        .map(|h| world.get(h).is_some().then_some(h))
        .collect()
}

/// `DrawLeadMarkers`: a cross on every marker whose object is still there,
/// 6 units on the player's ship's target, 2 on an object of the type
/// bits 0x55f0000, none otherwise.
fn draw_lead_markers(
    list: &mut draw::DrawList,
    scene: &mut super::RenderScene<'_>,
    leads: &[aim::LeadMarker],
    surface: neuron_client::ui::widescreen::Surface,
) {
    let target = scene
        .ship
        .and_then(|h| scene.world.inspect(h))
        .and_then(|i| i.ship)
        .and_then(|s| s.target);
    let width = neuron_client::ui::widescreen::equivalent_surface_width(&surface);
    for marker in leads {
        let Some(info) = scene.world.inspect(marker.target) else {
            continue;
        };
        let Some(size) = draw::cross_size(width, Some(marker.target) == target, info.type_bits)
        else {
            continue;
        };
        draw::draw_lead_cross(list, marker.lead_screen, size);
    }
}

/// `UpdateMissileAlert`, `UpdateTrailAlert`, the radiation alert's blink
/// and `UpdateLagAlert` (single player: nothing), each icon's hidden flag
/// set when its timer reached its period.
fn update_alerts(
    ui: &mut Ui,
    window: NodeId,
    scene: &mut super::RenderScene<'_>,
    looks: &looks::LookScene,
    contacts_state: &contacts::ContactState,
    dt: f64,
) {
    let player = scene
        .ship
        .and_then(|h| scene.world.get(h))
        .map(|o| o.engine.position);
    let mut missiles = Vec::new();
    if let Some(p) = player {
        for (index, look) in looks.scans.iter().enumerate() {
            let Some(look) = look else { continue };
            let Some(record) = contacts_state.contacts.get(index) else {
                continue;
            };
            if record.type_flags & 0x100_0000 == 0 || !look.targets_player {
                continue;
            }
            let m = look.position;
            let dx = f64::from(p.x) - f64::from(m.x);
            let dy = f64::from(p.y) - f64::from(m.y);
            let dz = f64::from(p.z) - f64::from(m.z);
            missiles.push((dz * dz + dy * dy + dx * dx, look.torpedo));
        }
    }
    let Some(t) = ui.widget_mut::<HudTargetableObjects>(window) else {
        return;
    };
    let mut alerts = t.alerts;
    let icons = (t.missile_alert, t.trail_alert, t.radiation_alert);
    let lag_icon = t.lag_alert;
    let missile = alerts.update_missile(dt, &missiles);
    // `get_behavior_interface()->get_closest_trailing_ship()` of the
    // player's ship (none without a manager).
    let trail = alerts.update_trail(dt, || {
        let ship = scene.ship?;
        scene
            .world
            .get(ship)
            .filter(|o| o.is(game_sim::object::class::SHIP))?;
        scene.world.closest_trailing_ship(ship)
    });
    let radiation = alerts.update_radiation(dt, scene.radiation_warning);
    // `UpdateLagAlert`: single player has no ping and updates none.
    let lag = alerts.update_lag(dt, scene.ping);
    t.alerts = alerts;
    // `QueueHazardVoiceLine`: `NnVoiceEnqueue(line, 0)`, queued by the
    // client after the render.
    if let Some(torpedo) = missile.warned {
        let line: &[u8] = if torpedo {
            b"incoming_torpedo"
        } else {
            b"incoming_missile"
        };
        t.voices.push(neuron_core::id::create_id(line));
    }
    if let (Some(hidden), Some(icon)) = (missile.hidden, icons.0) {
        ui.property(icon, Property::Hidden(hidden));
    }
    if missile.sound {
        ui.services
            .play_or_rewind_ui_sound_slot(alerts::MISSILE_SOUND);
    }
    if let (Some(hidden), Some(icon)) = (trail, icons.1) {
        ui.property(icon, Property::Hidden(hidden));
    }
    if let (Some(hidden), Some(icon)) = (radiation, icons.2) {
        ui.property(icon, Property::Hidden(hidden));
    }
    if let (Some(lag), Some(icon)) = (lag, lag_icon) {
        show_lag(ui, icon, lag);
    }
}

/// The lag icon in red or amber, shown or hidden ([`alerts::Alerts::update_lag`]).
fn show_lag(ui: &mut Ui, icon: NodeId, (red, hidden): (bool, bool)) {
    let colour = if red { palette::RED } else { palette::AMBER }.to_le_bytes();
    ui.property(icon, Property::Colours(colour, colour));
    ui.property(icon, Property::Hidden(hidden));
}

/// `HudTargetableObjectsHideAlertsInLetterbox`, before each frame's draw:
/// no alert icon is seen behind the letterbox.
pub fn hide_alerts_in_letterbox(ui: &mut Ui) {
    if !ui.services.letterbox_visible() {
        return;
    }
    let alerts = ui
        .find_by_name(SECTION)
        .and_then(|w| ui.widget::<HudTargetableObjects>(w))
        .map(|t| {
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
}

/// The voice lines the element's alerts queued since the last call.
pub fn take_voices(ui: &mut Ui, window: NodeId) -> Vec<u32> {
    ui.widget_mut::<HudTargetableObjects>(window)
        .map(|t| std::mem::take(&mut t.voices))
        .unwrap_or_default()
}

/// `SUBOBJ_ID_NONE`.
const SUBOBJ_ID_NONE: u16 = game_sim::equip::SUBOBJ_ID_NONE;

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
    /// The captions' font pages, then `WinControl`'s destructor.
    fn on_delete(&mut self, ui: &mut Ui, id: NodeId) {
        self.captions.release(ui);
        base::on_delete(ui, id, &mut self.control);
    }
    /// The calls the last `Render` recorded, replayed once before any
    /// window is drawn (D1284): every panel lies over the marks.
    fn draw_behind(&mut self, ui: &mut Ui, _id: NodeId, host: &mut dyn DrawHost) {
        let items = std::mem::take(&mut self.draw_list.items);
        draw::replay(
            ui,
            host,
            &items,
            self.reticle_range_text,
            &mut self.captions,
        );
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
    /// its body, which [`update_aim`] ran with the frame's scene.
    fn render(&mut self, ui: &mut Ui, cx: &RenderCx) {
        let options = ui
            .services
            .game_option(super::maneuvers::OPT_INTERFACE_GROUP)
            != 0
            && ui.services.game_option(super::maneuvers::OPT_HUD) != 0;
        let input = cx.targeting.filter(|t| t.player);
        if options && ui.cursor_drawn && input.is_some() {
            // The body ran with the scene ([`update_aim`]).
            return;
        }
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
    }
}

/// `ClientMeshQueryAabb` of a mesh file through the interface's loader
/// into the constructor's one buffer `{max x, min x, max y, min y, max z,
/// min z}`: a mesh without a box (or no loader, or no mesh) leaves the
/// buffer as the previous query left it (zeroes before the first).
fn query_aabb(ui: &mut Ui, path: &[u8], extents: &mut [f32; 6]) {
    if let Some(b) = ui
        .mesh_loader
        .as_mut()
        .and_then(|l| l.load(path, b""))
        .and_then(|m| m.aabb())
    {
        *extents = b;
    }
}

/// The constructor's mesh boxes: the off-screen bars from the target
/// health and shield meshes, the waypoint reticle's width and height, the
/// reticle's rectangle and its health and shield bars.
fn mesh_boxes(ui: &mut Ui) -> reticle::Boxes {
    let d = |a: f32, b: f32| draw::r(f64::from(a) - f64::from(b));
    let mut x = [0.0_f32; 6];
    let mut out = reticle::Boxes::default();
    query_aabb(ui, b"interface\\hud\\hud_targethealth.3db", &mut x);
    out.health_bar = draw::MeshRect {
        left: x[1],
        width: d(x[0], x[1]),
        top: x[4],
        bottom: x[5],
    };
    query_aabb(ui, b"interface\\hud\\hud_targetshields.3db", &mut x);
    out.shield_bar = draw::MeshRect {
        left: x[1],
        width: d(x[0], x[1]),
        top: x[4],
        bottom: x[5],
    };
    query_aabb(ui, b"interface\\hud\\hud_waypointreticle.3db", &mut x);
    out.waypoint_reticle_width = d(x[0], x[1]);
    out.waypoint_reticle_height = d(x[2], x[3]);
    query_aabb(ui, b"interface\\hud\\hud_reticle.3db", &mut x);
    out.reticle = draw::MeshRect {
        left: x[1],
        width: d(x[0], x[1]),
        top: d(x[2], x[3]),
        bottom: x[3],
    };
    query_aabb(ui, b"interface\\hud\\hud_reticle_health.3db", &mut x);
    out.reticle_health = draw::MeshRect {
        left: x[1],
        width: d(x[0], x[1]),
        top: x[2],
        bottom: x[3],
    };
    query_aabb(ui, b"interface\\hud\\hud_reticle_shields.3db", &mut x);
    out.reticle_shields = draw::MeshRect {
        left: x[1],
        width: d(x[0], x[1]),
        top: x[2],
        bottom: x[3],
    };
    out
}

/// A waypoint caption: the ids' string (at most 0x7f units) in the
/// `HudSmall` font, scaled to twice the waypoint reticle's width.
fn waypoint_caption(
    ui: &mut Ui,
    ids: u32,
    font: Option<neuron_client::text::font::FontId>,
    width: f32,
) -> Box<dyn ControlText> {
    let mut text = ids_text(ui, ids);
    text.truncate(0x7f);
    let mut caption = FontText::default();
    caption.set_font(ui, font);
    caption.set_scale(ui, draw::r(f64::from(width) + f64::from(width)), -1.0);
    caption.set_text(ui, Some(&text));
    Box::new(caption)
}

/// `GetIdsStringWWithRawFallback(ids)`.
fn ids_text(ui: &Ui, ids: u32) -> Vec<u16> {
    ui.ids_string(ids)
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
    ui.draw_first = Some(id);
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
    let boxes = mesh_boxes(ui);
    let tiles = reticle::Tiles::find(ui);
    let small_font = ui.fonts.as_ref().and_then(|f| f.find_font(b"HudSmall"));
    let player_name_font = ui.fonts.as_ref().and_then(|f| f.find_font(b"PlayerName"));
    let captions = draw::Captions {
        waypoint: Some(waypoint_caption(
            ui,
            WAYPOINT_IDS,
            small_font,
            boxes.waypoint_reticle_width,
        )),
        best_path: Some(waypoint_caption(
            ui,
            BEST_PATH_IDS,
            small_font,
            boxes.waypoint_reticle_width,
        )),
        target_name: Some(draw::new_label_text()),
        target_info: Some(draw::new_label_text()),
        toughness: Some(draw::new_label_text()),
        names: std::collections::BTreeMap::default(),
    };
    if let Some(t) = ui.widget_mut::<HudTargetableObjects>(id) {
        t.alerts = alerts::Alerts::default();
        t.blink_phase = true;
        t.boxes = boxes;
        t.tiles = tiles;
        t.captions = captions;
        t.labels = labels::TargetLabels {
            small_font,
            player_name_font,
            ..labels::TargetLabels::default()
        };
        t.fire = cursor::FireAttitude::default();
        t.pick_sub_obj_id = SUBOBJ_ID_NONE;
        (t.targeting.reticle_height, t.targeting.reticle_width) =
            (boxes.reticle.top, boxes.reticle.width);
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
        assert_eq!(ui.draw_first, Some(id), "the marks lie under every panel");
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

    /// PT163: a slow connection lights the icon, amber above 600 ms, red
    /// and blinking above 1200 ms.
    #[test]
    fn a_slow_connection_lights_the_lag_icon() {
        use neuron_client::ui::controls::static_control::StaticControlWidget;
        let mut ui = Ui::new(Surface::new(1024, 768));
        let mut reader = IniReader::new();
        let item = create(&mut reader, &mut ui).expect("an element");
        let icon = ui.children(item.window().unwrap())[4];
        let mut alerts = alerts::Alerts::default();
        let mut second = |ping: Option<u32>| {
            if let Some(lag) = alerts.update_lag(1.0, ping) {
                show_lag(&mut ui, icon, lag);
            }
            let w = ui.widget::<StaticControlWidget>(icon).unwrap();
            (ui.node(icon).unwrap().is(VISIBLE), w.control.mesh_colour)
        };
        let (amber, red) = (palette::AMBER.to_le_bytes(), palette::RED.to_le_bytes());
        assert_eq!(second(None), (false, red), "single player");
        assert_eq!(second(Some(600)), (false, amber));
        assert_eq!(second(Some(601)), (true, amber));
        assert_eq!(second(Some(1200)), (true, amber), "steady");
        assert_eq!(second(Some(1201)), (false, red));
        assert_eq!(second(Some(1201)), (true, red), "blinking");
        assert_eq!(second(Some(80)), (false, amber));
    }

    /// PT190: the alerts go behind the letterbox, and a lit one is back at
    /// its next blink after it.
    #[test]
    fn the_letterbox_hides_the_alerts() {
        struct Letterbox(std::rc::Rc<std::cell::Cell<bool>>);
        impl neuron_client::ui::services::UiServices for Letterbox {
            fn letterbox_visible(&mut self) -> bool {
                self.0.get()
            }
        }
        let mut ui = Ui::new(Surface::new(1024, 768));
        let up = std::rc::Rc::new(std::cell::Cell::new(false));
        ui.services = Box::new(Letterbox(up.clone()));
        let mut reader = IniReader::new();
        let item = create(&mut reader, &mut ui).expect("an element");
        let window = item.window().unwrap();
        let icons = ui.children(window)[1..].to_vec();
        let light = |ui: &mut Ui| {
            for &icon in &icons {
                ui.property(icon, Property::Hidden(false));
            }
        };
        let lit = |ui: &Ui| {
            icons
                .iter()
                .filter(|&&i| ui.node(i).unwrap().is(VISIBLE))
                .count()
        };
        light(&mut ui);
        hide_alerts_in_letterbox(&mut ui);
        assert_eq!(lit(&ui), 4);
        up.set(true);
        hide_alerts_in_letterbox(&mut ui);
        assert_eq!(lit(&ui), 0);
        up.set(false);
        light(&mut ui);
        hide_alerts_in_letterbox(&mut ui);
        assert_eq!(lit(&ui), 4);
    }

    /// The captions give their font pages back with the element.
    #[test]
    fn the_captions_give_their_font_pages_back_with_the_element() {
        use crate::test_fonts::{free_pages, paged_text};
        let mut ui = Ui::new(Surface::new(1024, 768));
        let id = ui.create_plain(None);
        let mut element = HudTargetableObjects::default();
        element.captions.waypoint = Some(Box::new(paged_text(&mut ui)));
        element.captions.target_name = Some(Box::new(paged_text(&mut ui)));
        assert_eq!(free_pages(&ui), 0);
        element.on_delete(&mut ui, id);
        assert_eq!(free_pages(&ui), 2);
        assert!(element.captions.waypoint.is_none());
    }
}
