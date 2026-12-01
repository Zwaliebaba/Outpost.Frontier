//! `HudTargetableObjects::Render`'s targeting so far: what the frame reads
//! of the space scene ([`TargetingInput::read`]: the player's scanner, its
//! ship's target and the target projected through the listener camera,
//! `ProjectContact`), and `DrawTargetReticle`'s target path with
//! `DrawOnScreenTarget`'s labels (the range read-out, `DrawRangeLabel`, and
//! the caption's place, `DrawReticleLabel`): the range text control shown
//! for the draw, moved and given the range, then hidden again.
//!
//! Not drawn yet (D2007): the contacts' brackets and arrows, the
//! waypoints and their labels, the other contacts' name labels, the
//! reticle's tiles and bars, the lead markers' crosses, the alerts'
//! updates and the cursor.

use game_sim::object::ObjHandle;
use game_sim::object::World;
use neuron_client::ui::camera::Camera;
use neuron_client::ui::controls::text_control::TextControlWidget;
use neuron_client::ui::tree::{NodeId, Property, Ui};
use neuron_client::ui::widescreen::Surface;
use neuron_core::math::Vector;

/// `ProjectContact`'s constants.
const PROJECT_SCALE_MUL: f32 = 10.0;
const PROJECT_NUMER_FAR: f32 = 3000.0;
const PROJECT_SCALE_GATE: f32 = 100.0;
const PROJECT_NUMER_NEAR_MUL: f64 = 10.0;
const PROJECT_NUMER_NEAR_ADD: f64 = 2000.0;
const PROJECT_RADIUS_MIN: f32 = 10.0;
const PROJECT_RADIUS_MAX: f32 = 100.0;

/// The select pulse's length (`DrawOnScreenTarget`).
const SELECT_PULSE_SECONDS: f32 = 0.3;

/// The lock sound the select pulse plays on its first frame.
const LOCK_SOUND: u32 = 0x24;

/// The type flags of a waypoint (`get_type`).
const TYPE_WAYPOINT: u32 = 0x200;

/// The ship type flags (a record of these needs an affiliated ship).
const TYPE_SHIPS: u32 = 0x7f_0000;

/// `f32` of an `f64` (a store to a `float`, T11).
#[allow(clippy::cast_possible_truncation)]
fn r(v: f64) -> f32 {
    v as f32
}

/// The ship's target as the frame's record has it (`FHudContactRecord`'s
/// parts the labels read).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TargetRecord {
    /// `get_id`.
    pub id: u32,
    /// `get_type`.
    pub type_flags: u32,
    /// On screen: the screen point and the bracket's screen radius.
    pub screen: Option<(Vector, f32)>,
    /// The distance to the player.
    pub distance: f32,
    /// The `CObject`'s physical radius (the range is to its surface).
    pub radius: f32,
    /// A ship (class 0x503).
    pub ship_class: bool,
    /// A ship whose vibe has an affiliation (`GetAffiliation == 0`).
    pub affiliated: bool,
    /// A `CSimple` (class & 3).
    pub simple: bool,
}

/// What the targeting reads of the frame's scene.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TargetingInput {
    /// The player's object (`GetPlayerObjRW`).
    pub player: bool,
    /// The player's object is a ship (class 0x503).
    pub player_ship: bool,
    /// The player's ship has a scanner (`Scanner`).
    pub scanner: bool,
    /// The ship's target (`get_target`).
    pub target: Option<TargetRecord>,
}

/// What `ProjectContact` writes: `OutScreen` (`point`: the projection
/// clamped into the surface, z zeroed; `None` where the camera does not
/// project, behind the near plane), the bracket's radius on screen (`None`
/// off screen, where `OutScreenRadius` is not written) and the distance to
/// the player, written every time.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Projection {
    pub point: Option<Vector>,
    pub screen_radius: Option<f32>,
    pub distance: f32,
}

impl Projection {
    /// On screen: the point and the radius.
    #[must_use]
    pub fn on_screen(&self) -> Option<(Vector, f32)> {
        Some((self.point?, self.screen_radius?))
    }
}

/// `ProjectContact(world, radius)` through the listener camera: on screen
/// (on or past the near plane, inside the surface without a clamp) the
/// screen point (z zeroed) and the bracket's radius, `10 * d / r` scaled
/// into [10, 100]; the distance to the player either way.
#[must_use]
pub fn project_contact(
    listener: &Camera,
    surface: Surface,
    world: Vector,
    radius: f32,
    player: Vector,
) -> (Option<(Vector, f32)>, f32) {
    let p = project_contact_writes(listener, surface, world, radius, player);
    (p.on_screen(), p.distance)
}

/// [`project_contact`] with everything the call writes ([`Projection`]).
#[must_use]
pub fn project_contact_writes(
    listener: &Camera,
    surface: Surface,
    world: Vector,
    radius: f32,
    player: Vector,
) -> Projection {
    let mut point = None;
    let mut on_screen = false;
    if let Some((x, y, _)) = listener.project(world) {
        let max_x = (surface.width - 1) as f32;
        let max_y = (surface.height - 1) as f32;
        let mut clamped = false;
        let (mut sx, mut sy) = (x, y);
        if sx < 0.0 {
            sx = 0.0;
            clamped = true;
        } else if max_x < sx {
            sx = max_x;
            clamped = true;
        }
        if sy < 0.0 {
            sy = 0.0;
            clamped = true;
        } else if max_y < sy {
            sy = max_y;
            clamped = true;
        }
        on_screen = !clamped;
        point = Some(Vector::new(sx, sy, 0.0));
    }
    let dx = f64::from(player.x) - f64::from(world.x);
    let dy = f64::from(player.y) - f64::from(world.y);
    let dz = f64::from(player.z) - f64::from(world.z);
    let distance = (dx * dx + dz * dz + dy * dy).sqrt();
    let screen_radius = on_screen.then(|| {
        let scale = distance / f64::from(radius) * f64::from(PROJECT_SCALE_MUL);
        let numer = if scale < f64::from(PROJECT_SCALE_GATE) {
            PROJECT_NUMER_NEAR_MUL * scale + PROJECT_NUMER_NEAR_ADD
        } else {
            f64::from(PROJECT_NUMER_FAR)
        };
        let unrounded = numer / scale;
        if unrounded < f64::from(PROJECT_RADIUS_MIN) {
            PROJECT_RADIUS_MIN
        } else if unrounded > f64::from(PROJECT_RADIUS_MAX) {
            PROJECT_RADIUS_MAX
        } else {
            r(unrounded)
        }
    });
    Projection {
        point,
        screen_radius,
        distance: r(distance),
    }
}

impl TargetingInput {
    /// The frame's reading of the player's ship and its target, the target
    /// projected from its centre of mass with its `CObject`'s radius.
    pub fn read(
        world: &mut World,
        ship: Option<ObjHandle>,
        listener: &Camera,
        surface: Surface,
    ) -> Self {
        let Some(h) = ship.filter(|&h| world.get(h).is_some()) else {
            return Self::default();
        };
        let o = world.get(h).expect("checked");
        let player_ship = o.is(game_sim::object::class::SHIP);
        let scanner = o
            .as_equipped()
            .and_then(|e| e.equipment.first(game_sim::equip::types::SCANNER))
            .is_some();
        let player_pos = o.engine.position;
        let target = world
            .inspect(h)
            .and_then(|i| i.ship)
            .and_then(|s| s.target)
            .filter(|&t| world.get(t).is_some())
            .map(|t| {
                let type_flags = world.inspect(t).map_or(0, |v| v.type_bits);
                let center = world.center_of_mass(t);
                let (radius, _) = world.object_radius_r(t);
                let (screen, distance) =
                    project_contact(listener, surface, center, radius, player_pos);
                let o = world.get(t).expect("checked");
                let ship_class = o.is(game_sim::object::class::SHIP);
                let simple = o.is(game_sim::object::class::SIMPLE);
                let vibe = o.as_equipped().map(|e| e.vibe);
                let id = o.simple.id;
                let affiliated = vibe.is_some_and(|v| world.vibes().0.affiliation(v, false).0 == 0);
                TargetRecord {
                    id,
                    type_flags,
                    screen,
                    distance,
                    radius,
                    ship_class,
                    affiliated,
                    simple,
                }
            });
        Self {
            player: true,
            player_ship,
            scanner,
            target,
        }
    }
}

/// The targeting's state across frames.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Targeting {
    /// `LastTargetId`.
    pub last_target_id: u32,
    /// `SelectPulse`.
    pub select_pulse: f32,
    /// The reticle mesh's height and width (`ReticleRect.Top`, `Width`).
    pub reticle_height: f32,
    pub reticle_width: f32,
}

/// `ReticleLabelPoint(x, y)`: the screen point on the Win3D camera's near
/// plane, scaled to depth 1.
fn reticle_label_point(cam: &Camera, sx: f64, sy: f64) -> Vector {
    let x = r(
        (sx - f64::from(cam.screen_center_x)) * (f64::from(cam.z_near) / f64::from(cam.x_scale))
    );
    let y = r(
        (sy - f64::from(cam.screen_center_y)) * (f64::from(cam.z_near) / f64::from(cam.y_scale))
    );
    let z = -cam.z_near;
    let scale = -1.0 / f64::from(z);
    Vector::new(
        r(f64::from(x) * scale),
        r(f64::from(y) * scale),
        r(scale * f64::from(z)),
    )
}

/// `NnTextControl::SetNumberText`.
fn set_number_text(ui: &mut Ui, id: NodeId, text: &[u8]) {
    ui.with_widget(id, (), |w, ui| {
        if let Some(t) = w.as_any_mut().downcast_mut::<TextControlWidget>() {
            t.text.set_number_text(ui, id, text);
        }
    });
}

/// `DrawRangeLabel(radius, distance, point)`: the range to the surface
/// ("%d M" up to 2000, else "%d.%d K") as the control's number text, the
/// control placed at the point (its draw is the interface's).
fn draw_range_label(ui: &mut Ui, label: NodeId, radius: f32, distance: i32, point: Vector) {
    let mut range = distance;
    if radius > 0.0 {
        range = neuron_core::num::trunc_to_i32(f64::from(distance) - f64::from(radius));
        if range < 0 {
            range = 0;
        }
    }
    let text = if range <= 2000 {
        format!("{range} M")
    } else {
        format!("{}.{} K", range / 1000, (range % 1000) / 100)
    };
    set_number_text(ui, label, text.as_bytes());
    ui.property(label, Property::Position(point));
}

/// `DrawTargetReticle`'s target path: the range text shown; without a
/// scanner or a player hidden again; without a player ship nothing more;
/// the target's change restarts the select pulse; an on-screen target gets
/// `DrawOnScreenTarget`'s labels; the text hidden at the end.
pub fn draw_target_reticle(
    ui: &mut Ui,
    label: NodeId,
    state: &mut Targeting,
    input: &TargetingInput,
    frame_time: f64,
) {
    ui.property(label, Property::Hidden(false));
    if !input.scanner || !input.player {
        ui.property(label, Property::Hidden(true));
        return;
    }
    if !input.player_ship {
        return;
    }
    match input.target {
        Some(t) => {
            if state.last_target_id != t.id {
                state.select_pulse = 0.0;
                state.last_target_id = t.id;
            }
        }
        None => state.last_target_id = 0,
    }
    if let Some(record) = input.target
        && record.screen.is_some()
    {
        draw_on_screen_target(ui, label, state, &record, frame_time);
    }
    ui.property(label, Property::Hidden(true));
}

/// `DrawOnScreenTarget`'s parts the tree keeps: a ship record without an
/// affiliated ship draws nothing; the select pulse (its lock sound on the
/// first frame) scales the reticle; a waypoint record gets the range at
/// 0.4 and its caption at 0.8 of the reticle's height, any other the range
/// below the centre (to the surface), for a `CSimple` its caption above
/// it and for a ship its toughness at the lower left. Not here yet: the
/// HUD waypoint's object (its caption 0.03 higher) and the best-path
/// object's second caption (D2007).
fn draw_on_screen_target(
    ui: &mut Ui,
    label: NodeId,
    state: &mut Targeting,
    record: &TargetRecord,
    frame_time: f64,
) {
    let Some((screen, screen_radius)) = record.screen else {
        return;
    };
    if record.type_flags & TYPE_SHIPS != 0 && !(record.ship_class && record.affiliated) {
        return;
    }
    let mut scale = r(1.0 - (1.0 - f64::from(screen_radius) / f64::from(100.0_f32)) * 0.25);
    if state.select_pulse < SELECT_PULSE_SECONDS {
        if state.select_pulse == 0.0 {
            ui.services.play_or_rewind_ui_sound_slot(LOCK_SOUND);
        }
        let pulse = frame_time + f64::from(state.select_pulse);
        state.select_pulse = r(pulse);
        let fraction = pulse / f64::from(SELECT_PULSE_SECONDS);
        if fraction < 1.0 && scale > 0.25 {
            scale = r((f64::from(scale) - f64::from(0.25_f32)) * fraction + f64::from(0.25_f32));
        }
    }
    let p = reticle_label_point(&ui.camera, f64::from(screen.x), f64::from(screen.y));
    let height = f64::from(state.reticle_height);
    let at_y = |y: f64| Vector::new(p.x, r(y), p.z);
    let distance = neuron_core::num::trunc_to_i32(f64::from(record.distance));
    if record.type_flags & TYPE_WAYPOINT != 0 {
        let range = at_y(height * f64::from(0.4_f32) * f64::from(scale) + f64::from(p.y));
        draw_range_label(ui, label, 0.0, distance, range);
        let caption = at_y(height * f64::from(0.8_f32) * f64::from(scale) + f64::from(p.y));
        ui.property(label, Property::Position(caption));
        return;
    }
    let range =
        at_y((height * f64::from(0.5_f32) - height * 0.1) * f64::from(scale) + f64::from(p.y));
    draw_range_label(ui, label, record.radius, distance, range);
    if record.simple {
        let caption =
            at_y((height * 0.05 + height * f64::from(0.5_f32)) * f64::from(scale) + f64::from(p.y));
        ui.property(label, Property::Position(caption));
    }
    // A ship's toughness at the reticle's lower left.
    if record.ship_class {
        let width = f64::from(state.reticle_width);
        let y =
            r((height * f64::from(0.5_f32) - height * 0.16) * f64::from(scale) + f64::from(p.y));
        let x = r((width * f64::from(0.5_f32) - width * 0.13) * f64::from(scale) + f64::from(p.x));
        ui.property(label, Property::Position(Vector::new(x, y, p.z)));
    }
}

#[cfg(test)]
mod tests {
    use neuron_client::ui::tree::{ACTIVE, VISIBLE};

    use super::*;

    fn camera() -> Camera {
        let surface = Surface::new(1024, 768);
        let mut cam = Camera::new(surface);
        cam.set_viewport([0, 0, 1023, 767]);
        cam
    }

    #[test]
    fn a_contact_ahead_projects_on_screen_with_a_clamped_radius() {
        let cam = camera();
        let surface = cam.surface;
        // 1000 ahead (the camera looks down -z), radius 50: 10 * d / r =
        // 200, so the numerator is 3000 and the radius 15.
        let (screen, distance) = project_contact(
            &cam,
            surface,
            Vector::new(0.0, 0.0, -1000.0),
            50.0,
            Vector::ZERO,
        );
        let (point, radius) = screen.expect("on screen");
        assert_eq!((point.x, point.y, point.z), (512.0, 384.0, 0.0));
        assert_eq!(radius, 15.0);
        assert_eq!(distance, 1000.0);
        // Close and large: the radius caps at 100.
        let (screen, _) = project_contact(
            &cam,
            surface,
            Vector::new(0.0, 0.0, -100.0),
            500.0,
            Vector::ZERO,
        );
        assert_eq!(screen.map(|s| s.1), Some(100.0));
        // Behind the camera, or past the surface's edge: off screen, the
        // distance still measured.
        let (screen, distance) = project_contact(
            &cam,
            surface,
            Vector::new(0.0, 0.0, 1000.0),
            50.0,
            Vector::ZERO,
        );
        assert_eq!((screen, distance), (None, 1000.0));
        let (screen, _) = project_contact(
            &cam,
            surface,
            Vector::new(5000.0, 0.0, -1000.0),
            50.0,
            Vector::ZERO,
        );
        assert_eq!(screen, None);
    }

    fn label_ui() -> (Ui, NodeId) {
        let mut ui = Ui::new(Surface::new(1024, 768));
        let label = ui
            .create(
                Box::new(TextControlWidget::default()),
                Some("TextControl"),
                None,
                &mut neuron_client::ui::tree::Payload::None,
            )
            .expect("the label");
        ui.node_mut(label).unwrap().flags |= ACTIVE | VISIBLE;
        (ui, label)
    }

    #[test]
    fn without_a_scanner_the_label_is_hidden_and_without_a_player_ship_left_shown() {
        let (mut ui, label) = label_ui();
        let mut state = Targeting::default();
        let input = TargetingInput {
            player: true,
            ..TargetingInput::default()
        };
        draw_target_reticle(&mut ui, label, &mut state, &input, 0.1);
        assert_eq!(ui.node(label).unwrap().flags & VISIBLE, 0);
        let input = TargetingInput {
            player: true,
            scanner: true,
            ..TargetingInput::default()
        };
        draw_target_reticle(&mut ui, label, &mut state, &input, 0.1);
        assert_ne!(ui.node(label).unwrap().flags & VISIBLE, 0);
    }

    #[test]
    fn a_target_change_restarts_the_select_pulse() {
        let (mut ui, label) = label_ui();
        let mut state = Targeting {
            last_target_id: 7,
            select_pulse: 0.3,
            ..Targeting::default()
        };
        let record = TargetRecord {
            id: 9,
            type_flags: 0,
            screen: None,
            distance: 100.0,
            radius: 10.0,
            ship_class: false,
            affiliated: false,
            simple: true,
        };
        let input = TargetingInput {
            player: true,
            player_ship: true,
            scanner: true,
            target: Some(record),
        };
        draw_target_reticle(&mut ui, label, &mut state, &input, 0.1);
        assert_eq!((state.last_target_id, state.select_pulse), (9, 0.0));
        assert_eq!(
            ui.node(label).unwrap().flags & VISIBLE,
            0,
            "hidden at the end"
        );
    }
}
