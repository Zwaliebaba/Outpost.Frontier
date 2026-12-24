//! `HUD_Core` (`hud_status_core.cpp`, the `[Core]` section of `hud.ini`):
//! the gauge window at the bottom of the screen, with the hull, shield and
//! power bars and the velocity and thrust read-outs.
//!
//! The port: the construction (`HUD_Core::HUD_Core` and `Create`) and
//! `Draw` with `DrawBars`: the number boxes, the window's mesh, the power,
//! shield and hull bars as screen quads (`core_bars`) and the velocity and
//! thrust read-outs. What `Draw` reads of the player ship is read before the
//! interface update ([`CoreInput`], [`set_input`]). The bars' quads are
//! flushed with the frame's other screen quads after the interface draw,
//! not inside `Draw` with the depth test forced to `ALWAYS` (D2038). The
//! event (`OnEvent` 0x6d) is served by `hud::on_event`.

use neuron_client::text::font::quad::ScreenQuadRecord;
use neuron_client::ui::children::{
    StaticInit, TextInit, create_static_control, create_text_control,
};
use neuron_client::ui::control::{WinControl, base};
use neuron_client::ui::controls::text_control::TextControlWidget;
use neuron_client::ui::message::MouseButton;
use neuron_client::ui::pulse::palette;
use neuron_client::ui::quad_batch::{DEFAULT_FRAME, QuadBatcher};
use neuron_client::ui::tree::{DrawHost, NodeId, Payload, Property, Ui, Widget};
use neuron_client::ui::widescreen::{Surface, equivalent_surface_width};
use neuron_client::ui::win3d_immediate::rs;
use neuron_core::hash::name_crc32;
use neuron_core::ini::IniReader;
use neuron_core::math::{Matrix, Vector};
use neuron_core::num::trunc_to_i32;

use super::HudItem;

/// The factory's section.
pub const SECTION: &[u8] = b"Core";
/// The window's name and class name.
pub const NAME: &[u8] = b"HUD_Core";
/// The window's mesh.
pub const MESH: &[u8] = b"Interface\\hud\\HUD_guagewindow.cmp";
/// The HUD event the window registers for.
pub const EVENT: u32 = 0x6d;

/// The window (`HUD_Core`'s `WinControl` face).
#[derive(Default)]
pub struct HudCore {
    pub control: WinControl,
    pub background2: Option<NodeId>,
    pub health_bar: Option<NodeId>,
    pub shield_bar: Option<NodeId>,
    pub power_bar: Option<NodeId>,
    pub velocity_text: Option<NodeId>,
    pub thrust_text: Option<NodeId>,
    /// The read-outs' caches: -999 and -1 after construction.
    pub last_velocity: i32,
    pub last_thrust: i32,
    /// The player ship as `Draw` reads it, handed over before the
    /// interface update ([`set_input`]); `None` without a ship.
    pub input: Option<CoreInput>,
}

/// What `HUD_Core::Draw` reads of the player ship (a `CShip`, class
/// 0x503), its ratios and read-outs computed as `Draw` computes them.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CoreInput {
    /// `Power / MaxPower` ([`power_ratio`]).
    pub power: f32,
    /// The shields' sample, current over maximum ([`shield_ratio`]).
    pub shield: f32,
    /// `get_relative_health`.
    pub hull: f32,
    /// The velocity read-out ([`speed_readout`]).
    pub speed: i32,
    /// The thrust read-out ([`thrust_readout`]).
    pub thrust: i32,
}

/// The ship `Draw` reads, `None` without one.
pub fn set_input(ui: &mut Ui, window: NodeId, input: Option<CoreInput>) {
    if let Some(w) = ui.widget_mut::<HudCore>(window) {
        w.input = input;
    }
}

/// What `Draw` reads of the ship `h` (`GetPlayerObjRW`'s object, a ship):
/// its power, its shields' sample (`HudSampleShieldHitPoints` through the
/// equipped object), its relative health, its speed (the trade lane's in a
/// lane, else along its forward axis, the cruise from its first engine) and
/// its thrust. `None` when the object is not an equipped ship.
#[must_use]
pub fn read_input(
    world: &game_sim::object::World,
    h: game_sim::object::ObjHandle,
) -> Option<CoreInput> {
    let object = world.get(h)?;
    let ship = object.as_ship()?;
    let equipped = object.as_equipped()?;
    let (max, cur) = super::shield::sample(object.simple.id, equipped);
    #[allow(clippy::cast_possible_truncation)]
    let hull = object.simple.relative_health() as f32;
    let cruise = equipped
        .equipment
        .first(game_sim::equip::types::ENGINE)
        .is_some_and(|e| match &e.kind {
            game_sim::equip::EquipKind::Engine(engine) => engine.cruise_active,
            _ => false,
        });
    let tradelane = world
        .is_using_tradelane(h)
        .then(|| world.tradelane_speed(h));
    let m = object.engine.orientation.m;
    let axis = [m[0][2], m[1][2], m[2][2]];
    Some(CoreInput {
        power: power_ratio(equipped.power, equipped.max_power),
        shield: shield_ratio(max, cur),
        hull,
        speed: speed_readout(tradelane, axis, world.velocity(h), cruise),
        thrust: thrust_readout(ship.flight.thrust_power, ship.flight.max_thrust_power),
    })
}

/// `Power / MaxPower`, divided when the maximum is above 0 or not a
/// number (`TEST AH,0x41 / JP`), else 0.
#[must_use]
pub fn power_ratio(power: f32, max_power: f32) -> f32 {
    if max_power <= 0.0 {
        return 0.0;
    }
    #[allow(clippy::cast_possible_truncation)]
    let ratio = (f64::from(power) / f64::from(max_power)) as f32;
    ratio
}

/// The shield bar's ratio from `HudSampleShieldHitPoints`' `(max, cur)`:
/// 0 without a maximum above 0, at most 1.
#[must_use]
pub fn shield_ratio(max: f32, cur: f32) -> f32 {
    if max <= 0.0 || max.is_nan() {
        return 0.0;
    }
    let quotient = f64::from(cur) / f64::from(max);
    if quotient > 1.0 {
        return 1.0;
    }
    #[allow(clippy::cast_possible_truncation)]
    let ratio = quotient as f32;
    ratio
}

/// The velocity read-out: the trade lane's speed in a lane, else the
/// velocity against the ship's forward axis (the orientation's column 2,
/// negated), capped at 300 in cruise; a speed under 1 either way is pushed
/// to ±1, then truncated (`ftol`).
#[must_use]
pub fn speed_readout(
    tradelane: Option<f32>,
    axis: [f32; 3],
    velocity: Vector,
    cruise: bool,
) -> i32 {
    let mut speed;
    let mut skip_positive = false;
    if let Some(lane) = tradelane {
        speed = lane;
    } else {
        let mut dot =
            f64::from(axis[2]) * f64::from(velocity.z) + f64::from(axis[1]) * f64::from(velocity.y);
        dot += f64::from(axis[0]) * f64::from(velocity.x);
        #[allow(clippy::cast_possible_truncation)]
        {
            speed = (-dot) as f32;
        }
        if cruise && speed > 300.0 {
            speed = 300.0;
            skip_positive = true;
        }
    }
    let mut rounded = false;
    if !skip_positive && speed > 1.0e-5_f32 && speed < 1.0 {
        speed = 1.0;
        rounded = true;
    }
    if !rounded && f64::from(speed) < -1.0e-5 && speed > -1.0 {
        speed = -1.0;
    }
    trunc_to_i32(f64::from(speed))
}

/// The thrust read-out: `ThrustPower / MaxThrustPower` (0 when the maximum
/// is at or below 0) times 100, truncated.
#[must_use]
pub fn thrust_readout(thrust_power: f32, max_thrust_power: f32) -> i32 {
    let ratio = if max_thrust_power <= 0.0 {
        0.0
    } else {
        f64::from(thrust_power) / f64::from(max_thrust_power)
    };
    trunc_to_i32(ratio * 100.0)
}

/// `kHalfThicknessPerLine` (1/192).
const HALF_THICKNESS_PER_LINE: f64 = 0.005_208_333_333_333_333;
/// `kSegmentWidthA`, `kSegmentWidthB`.
const SEGMENT_WIDTH_A: f64 = 0.085_449_218_75;
const SEGMENT_WIDTH_B: f64 = 0.125;
/// `kFirstChipScale`.
const FIRST_CHIP_SCALE: f64 = 0.8;
/// `kDesignLineToScreen` (1/768).
const DESIGN_LINE_TO_SCREEN: f64 = 0.001_302_083_333_333_333_3;
/// The bars' design lines and colours: power, shield, hull.
pub const POWER_BAR: (f32, u32) = (735.0, 0xffa7_a15e);
pub const SHIELD_BAR: (f32, u32) = (745.0, 0xff3e_3db5);
pub const HULL_BAR: (f32, u32) = (755.0, 0xff78_2a33);
/// The velocity read-out's text over 999 (`SetProperty(0x1e, 0x526)`: its
/// ids).
const VELOCITY_OVER_IDS: usize = 0x526;

/// `HUD_Core::DrawBars(DesignY, Color, Ratio)`'s records: up to sixteen
/// chips a segment apart from the bar's left end (the first 0.8 of a
/// segment wide), the bar centred on the surface (the 4:3 width's segments
/// on a wider one), the last chip cut at the fill's end.
#[must_use]
#[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
pub fn bar_records(
    surface: &Surface,
    design_y: f32,
    color: u32,
    ratio: f32,
) -> Vec<ScreenQuadRecord> {
    let (width, height) = (surface.width, surface.height);
    let half_thickness = (f64::from(height) * HALF_THICKNESS_PER_LINE) as f32;
    let basis = if surface.widescreen {
        equivalent_surface_width(surface)
    } else {
        f64::from(width)
    };
    let segment = trunc_to_i32(basis * SEGMENT_WIDTH_A * SEGMENT_WIDTH_B);
    let span_int = segment << 4;
    let segment_d = f64::from(segment);
    let first_chip = (segment_d * FIRST_CHIP_SCALE) as f32;
    let span = span_int as f32;
    let half_span = (f64::from(span_int) * 0.5) as f32;
    let mut left = ((f64::from(width / 2) - f64::from(half_span)) + segment_d * 0.5) as f32;
    let y0 = (f64::from(design_y) * DESIGN_LINE_TO_SCREEN * f64::from(height)) as f32;
    let mut right = (f64::from(left) + f64::from(first_chip)) as f32;
    let y1 = (f64::from(half_thickness) * 2.0 + f64::from(y0)) as f32;
    let fill_end = (f64::from(span) * f64::from(ratio) + f64::from(left)) as f32;
    if right > fill_end {
        right = fill_end;
    }
    let step = segment as f32;
    let mut records = Vec::new();
    for _ in 0..0x10 {
        let chip_left = left;
        let next_left = f64::from(step) + f64::from(left);
        left = next_left as f32;
        records.push(ScreenQuadRecord {
            x0: chip_left,
            y0,
            x1: right,
            y1,
            depth_a: 1.0,
            depth_b: 1.0,
            u0: DEFAULT_FRAME.u0,
            v0: DEFAULT_FRAME.v0,
            u1: DEFAULT_FRAME.u1,
            v1: DEFAULT_FRAME.v1,
            color,
        });
        // Only a strictly greater (ordered) next left edge ends the row.
        if next_left > f64::from(fill_end) {
            break;
        }
        let next_right = f64::from(step) + f64::from(right);
        right = next_right as f32;
        if next_right > f64::from(fill_end) {
            right = fill_end;
        }
    }
    records
}

/// `D3DCMP_ALWAYS`, the depth function forced around the bars' flush.
const CMP_ALWAYS: u32 = 8;

/// A bar's chips queued on the `core_bars` list with the default frame,
/// then that list flushed in place with the depth function forced to
/// `ALWAYS` (`G_HudCoreListKey` is -1, the current list's key).
fn draw_bar(host: &mut dyn DrawHost, surface: &Surface, bar: (f32, u32), ratio: f32) {
    let quads = host.quads();
    quads.set_material_key(name_crc32(b"core_bars"));
    quads.begin_frame(DEFAULT_FRAME, 0, false);
    for record in bar_records(surface, bar.0, bar.1, ratio) {
        quads.append_record(record);
    }
    host.flush_quads_with_state(QuadBatcher::CURRENT_LIST, rs::ZFUNC, CMP_ALWAYS);
}

/// `SetNumberText(format)` on a read-out.
fn set_number_text(ui: &mut Ui, text: NodeId, format: &[u8]) {
    ui.with_widget(text, (), |w, ui| {
        if let Some(t) = w.as_any_mut().downcast_mut::<TextControlWidget>() {
            t.text.set_number_text(ui, text, format);
        }
    });
}

/// A bar: name, mesh, the offset, the tool tip (`SetProperty(3, ids, 0)`).
type Bar = (&'static [u8], &'static [u8], [f32; 3], i32);

const BARS: [Bar; 3] = [
    (
        b"HealthBar",
        b"Interface\\hud\\HUD_hullgauge.3db",
        [0.005, -0.376, -1.0],
        0x470,
    ),
    (
        b"ShieldBar",
        b"Interface\\hud\\HUD_shieldgauge.3db",
        [0.005, -0.366, -1.0],
        0x471,
    ),
    (
        b"PowerBar",
        b"Interface\\hud\\HUD_energygauge.3db",
        [0.005, -0.355, -1.0],
        0x3f2,
    ),
];

/// The children `Create` makes, in its order.
#[derive(Default)]
struct Children {
    background2: Option<NodeId>,
    bars: [Option<NodeId>; 3],
    velocity_text: Option<NodeId>,
    thrust_text: Option<NodeId>,
}

fn v([x, y, z]: [f32; 3]) -> Vector {
    Vector::new(x, y, z)
}

/// The static controls' arguments: no wire render and no clear render.
fn statics(offset: [f32; 3], half_extents: Vector) -> StaticInit<'static> {
    StaticInit {
        offset: v(offset),
        half_extents,
        no_wire_render: true,
        no_clear_render: true,
        ..StaticInit::default()
    }
}

/// A read-out: "Normal", 0.056 x 0.03, centred, anchored at its corner.
fn read_out(ui: &mut Ui, id: NodeId, name: &[u8], x: f32) -> Option<NodeId> {
    create_text_control(
        ui,
        id,
        name,
        &TextInit {
            style: Some(b"Normal"),
            position: Vector::new(x, 0.008, 0.0),
            width: 0.056,
            height: 0.03,
            ids: 0,
            justification: 1,
            tooltip: 0,
            corner_anchor: true,
            ..TextInit::default()
        },
    )
}

impl Children {
    fn create(ui: &mut Ui, id: NodeId) -> Self {
        let background2 = create_static_control(
            ui,
            id,
            b"Background2",
            Some(b"Interface\\hud\\HUD_numberboxes.cmp"),
            &statics([0.005, -0.365, -1.0], Vector::ZERO),
        );
        let half = Vector::new(0.085, 0.0055, 0.0);
        let bars = BARS.map(|(name, mesh, offset, tooltip)| {
            let bar = create_static_control(ui, id, name, Some(mesh), &statics(offset, half));
            if let Some(bar) = bar {
                ui.property(bar, Property::ToolTip(tooltip));
            }
            bar
        });
        let velocity_text = read_out(ui, id, b"VelocityText", 0.108);
        let thrust_text = read_out(ui, id, b"ThrustText", -0.16);
        Self {
            background2,
            bars,
            velocity_text,
            thrust_text,
        }
    }
}

impl Widget for HudCore {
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
    /// `HUD_Core::Create`: the mesh, the number boxes, the three bars with
    /// their tool tips, the two read-outs, the half extents (0.1, 0.02, 0)
    /// and hit offset (0.005, 0, 0), event 0x6d, the offset (0.005,
    /// -0.365, -1), the position again, then `Win3D::Create`.
    fn create(
        &mut self,
        ui: &mut Ui,
        id: NodeId,
        parent: Option<NodeId>,
        _payload: &mut Payload<'_>,
    ) -> bool {
        base::set_mesh(ui, id, &mut self.control, MESH, b"");
        // The children are made with the window back in its node, so that
        // they find it as their parent control.
        let mut made = Children::default();
        ui.lend(id, self, |ui| made = Children::create(ui, id));
        self.background2 = made.background2;
        [self.health_bar, self.shield_bar, self.power_bar] = made.bars;
        self.velocity_text = made.velocity_text;
        self.thrust_text = made.thrust_text;
        self.control.half_extents = Vector::new(0.1, 0.02, 0.0);
        self.control.hit_offset = Vector::new(0.005, 0.0, 0.0);
        ui.services.register_event(id, EVENT);
        base::set_offset(ui, id, self, Vector::new(0.005, -0.365, -1.0));
        let position = ui.node(id).map_or(Vector::ZERO, |n| n.position);
        base::set_position(ui, id, &mut self.control, position);
        ui.base_create(id, parent)
    }
    fn destroy(&mut self, ui: &mut Ui, id: NodeId) {
        base::destroy(ui, id, &mut self.control);
    }
    fn on_delete(&mut self, ui: &mut Ui, id: NodeId) {
        base::on_delete(ui, id, &mut self.control);
    }
    /// `HUD_Core::Draw`: its gates (the space state's initialisation aside,
    /// D1286: the interface and HUD options on, the cursor drawn, a player
    /// ship and no letterbox), the number boxes and the window's mesh; then
    /// for a ship the power, shield and hull bars and the two read-outs,
    /// each read-out's text set only when its value changed. The bars'
    /// static controls are not drawn (they carry the tool tips).
    fn draw(&mut self, ui: &mut Ui, id: NodeId, host: &mut dyn DrawHost) {
        let _ = id;
        if ui
            .services
            .game_option(super::maneuvers::OPT_INTERFACE_GROUP)
            == 0
            || ui.services.game_option(super::maneuvers::OPT_HUD) == 0
            || !ui.cursor_drawn
            || !ui.services.player_ship()
            || ui.services.letterbox_visible()
        {
            return;
        }
        if let Some(boxes) = self.background2 {
            ui.draw_node(boxes, host);
        }
        base::draw_static_mesh(&self.control, host);
        let Some(input) = self.input else {
            return;
        };
        let surface = ui.camera.surface;
        draw_bar(host, &surface, POWER_BAR, input.power);
        draw_bar(host, &surface, SHIELD_BAR, input.shield);
        draw_bar(host, &surface, HULL_BAR, input.hull);
        let (Some(velocity), Some(thrust)) = (self.velocity_text, self.thrust_text) else {
            return;
        };
        if self.last_velocity != input.speed {
            self.last_velocity = input.speed;
            if input.speed > 999 {
                ui.property(velocity, Property::Other(0x1e, VELOCITY_OVER_IDS, 0));
            } else {
                set_number_text(ui, velocity, input.speed.to_string().as_bytes());
            }
        }
        if self.last_thrust != input.thrust {
            self.last_thrust = input.thrust;
            let colour = if input.thrust < 25 {
                palette::RED
            } else {
                palette::IDLE
            };
            ui.property(thrust, Property::Colour(colour.to_le_bytes(), true));
            set_number_text(ui, thrust, format!("{}%%", input.thrust).as_bytes());
        }
        ui.draw_node(velocity, host);
        ui.draw_node(thrust, host);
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

/// The element (`HUD_Core`'s `HUDItem` face).
#[derive(Debug)]
pub struct HudCoreItem {
    pub window: NodeId,
}

impl HudItem for HudCoreItem {
    fn name(&self) -> &[u8] {
        SECTION
    }
    fn type_name(&self) -> &'static str {
        "class HUD_Core"
    }
    fn window(&self) -> Option<NodeId> {
        Some(self.window)
    }
}

/// `HUDFACTORY<HUD_Core>::Create`: the constructor, which makes the window
/// (`Create(0, 0)`), names it "HUD_Core" and sets the read-outs' caches.
pub fn create(_reader: &mut IniReader, ui: &mut Ui) -> Option<Box<dyn HudItem>> {
    let id = ui.alloc(Some(Box::new(HudCore::default())));
    ui.with_widget(id, false, |w, ui| {
        w.create(ui, id, None, &mut Payload::None)
    });
    if let Some(n) = ui.node_mut(id) {
        n.set_name(Some(NAME));
        n.class_name = Some("HUD_Core");
    }
    if let Some(core) = ui.widget_mut::<HudCore>(id) {
        core.last_velocity = -999;
        core.last_thrust = -1;
    }
    Some(Box::new(HudCoreItem { window: id }))
}

#[cfg(test)]
mod tests {
    use neuron_client::ui::services::UiServices;
    use neuron_client::ui::tree::QuadHost;

    use super::*;

    struct Player;
    impl UiServices for Player {
        fn player_ship(&mut self) -> bool {
            true
        }
    }

    /// A batcher host that logs each in-place flush: the key, the state
    /// and value forced, and the records then queued on `core_bars`. The
    /// lists stay queued, as no device draws them.
    #[derive(Default)]
    struct FlushLog {
        quads: QuadHost,
        flushes: Vec<(u32, u32, u32, usize)>,
    }

    impl DrawHost for FlushLog {
        fn quads(&mut self) -> &mut neuron_client::ui::quad_batch::QuadBatcher {
            &mut self.quads.quads
        }

        fn flush_quads_with_state(&mut self, key: u32, state: u32, value: u32) {
            let queued = self
                .quads
                .quads
                .list(name_crc32(b"core_bars"))
                .map_or(0, |l| l.live.iter().map(|n| n.records.len()).sum());
            self.flushes.push((key, state, value, queued));
        }

        fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
            self
        }
    }

    fn make() -> (Ui, NodeId) {
        let mut ui = Ui::new(Surface::new(1024, 768));
        ui.services = Box::new(Player);
        let mut reader = IniReader::new();
        let item = create(&mut reader, &mut ui).expect("an element");
        (ui, item.window().unwrap())
    }

    /// The chips' left and right edges.
    fn edges(records: &[ScreenQuadRecord]) -> Vec<(f32, f32)> {
        records.iter().map(|r| (r.x0, r.x1)).collect()
    }

    #[test]
    fn the_bars_chips_at_1024x768() {
        // Segment trunc(1024 × 0.08544921875 × 0.125) = 10, span 160, the
        // bar from 512 - 80 + 5 = 437, the first chip 8 wide; the power
        // bar's line 735 at 4 pixels' half thickness.
        let surface = Surface::new(1024, 768);
        let empty = bar_records(&surface, POWER_BAR.0, POWER_BAR.1, 0.0);
        assert_eq!(edges(&empty), [(437.0, 437.0)]);
        let r = &empty[0];
        assert_eq!((r.y0, r.y1, r.color), (735.0, 743.0, 0xffa7_a15e));
        assert_eq!(
            (r.depth_a, r.depth_b, r.u0, r.v0, r.u1, r.v1),
            (1.0, 1.0, 0.0, 0.0, 1.0, 1.0)
        );
        // Half: the fill ends at 517; after eight whole chips a ninth of no
        // width at the end, as the C++'s loop leaves it.
        let half = bar_records(&surface, SHIELD_BAR.0, SHIELD_BAR.1, 0.5);
        let mut want: Vec<(f32, f32)> = (0..8u8)
            .map(|k| {
                let k = f32::from(k);
                (437.0 + 10.0 * k, 445.0 + 10.0 * k)
            })
            .collect();
        want.push((517.0, 517.0));
        assert_eq!(edges(&half), want);
        assert_eq!((half[0].y0, half[0].y1), (745.0, 753.0));
        // Full: sixteen chips, the last from 587 to 595.
        let full = bar_records(&surface, HULL_BAR.0, HULL_BAR.1, 1.0);
        assert_eq!(full.len(), 16);
        assert_eq!(edges(&full)[15], (587.0, 595.0));
        assert_eq!(full[15].color, 0xff78_2a33);
    }

    #[test]
    fn the_read_outs_values() {
        let forward = [0.0, 0.0, 1.0];
        let v = |z: f32| Vector::new(0.0, 0.0, z);
        assert_eq!(speed_readout(None, forward, v(-50.5), false), 50);
        assert_eq!(speed_readout(None, forward, v(-400.0), true), 300);
        assert_eq!(speed_readout(None, forward, v(-400.0), false), 400);
        assert_eq!(speed_readout(None, forward, v(-0.5), false), 1);
        assert_eq!(speed_readout(None, forward, v(0.5), false), -1);
        assert_eq!(speed_readout(None, forward, v(0.0), false), 0);
        assert_eq!(speed_readout(Some(1500.0), forward, v(-10.0), false), 1500);
        assert_eq!(thrust_readout(25.0, 100.0), 25);
        assert_eq!(thrust_readout(99.99, 100.0), 99);
        assert_eq!(thrust_readout(5.0, 0.0), 0);
        assert_eq!(power_ratio(50.0, 200.0), 0.25);
        assert_eq!(power_ratio(50.0, 0.0), 0.0);
        assert_eq!(shield_ratio(100.0, 150.0), 1.0);
        assert_eq!(shield_ratio(0.0, 10.0), 0.0);
        assert_eq!(shield_ratio(200.0, 50.0), 0.25);
    }

    #[test]
    fn draw_queues_the_bars_and_sets_the_read_outs_once() {
        let (mut ui, id) = make();
        let mut log = FlushLog::default();
        let host = &mut log;
        let mut draw = |ui: &mut Ui, input: Option<CoreInput>| {
            set_input(ui, id, input);
            ui.with_widget(id, (), |w, ui| w.draw(ui, id, &mut *host));
        };
        // Without a ship: the boxes and the mesh only.
        draw(&mut ui, None);
        let input = CoreInput {
            power: 1.0,
            shield: 0.5,
            hull: 0.0,
            speed: 12,
            thrust: 20,
        };
        draw(&mut ui, Some(input));
        let core = ui.widget::<HudCore>(id).unwrap();
        assert_eq!((core.last_velocity, core.last_thrust), (12, 20));
        let thrust = core.thrust_text.unwrap();
        let text = &ui.widget::<TextControlWidget>(thrust).unwrap().text;
        assert!(text.colour_override);
        assert_eq!(text.override_colour, palette::RED.to_le_bytes());
        // 25 and above: the idle colour.
        draw(
            &mut ui,
            Some(CoreInput {
                thrust: 25,
                ..input
            }),
        );
        let text = &ui.widget::<TextControlWidget>(thrust).unwrap().text;
        assert_eq!(text.override_colour, palette::IDLE.to_le_bytes());
        // Over 999 the velocity's text is its ids' string ("IDS?" without
        // the catalogs).
        draw(
            &mut ui,
            Some(CoreInput {
                speed: 1000,
                ..input
            }),
        );
        let velocity = ui.widget::<HudCore>(id).unwrap().velocity_text.unwrap();
        let shown = ui
            .widget::<TextControlWidget>(velocity)
            .and_then(|t| t.text.text.text().map(String::from_utf16_lossy));
        assert_eq!(shown.as_deref(), Some("IDS?"));
        // Three draws with a ship: each bar's list flushed in place after
        // its chips, under the depth function `ALWAYS`.
        let flushes: Vec<_> = (0..3)
            .flat_map(|draw| {
                [16, 9, 1].iter().scan(draw * 26, |queued, chips| {
                    *queued += chips;
                    Some((QuadBatcher::CURRENT_LIST, rs::ZFUNC, CMP_ALWAYS, *queued))
                })
            })
            .collect();
        assert_eq!(log.flushes, flushes);
        // The three bars' chips each time.
        let list = log
            .quads
            .quads
            .list(name_crc32(b"core_bars"))
            .expect("the core bars' list");
        let records: usize = list.live.iter().map(|n| n.records.len()).sum();
        assert_eq!(
            records,
            3 * (16 + 9 + 1),
            "the power, shield and hull chips"
        );
    }
}
