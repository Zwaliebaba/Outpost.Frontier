//! `HUD_DamageIndicator` (`hud_damage_indicator.cpp`, the
//! `[DamageIndicator]` section of `hud.ini`): four copies of
//! `HUD_damagebottom.3db`, turned 180, 0, -90 and 90 degrees about Z, that
//! flash on the side of the screen a hit came from and fade over 0.7 s.
//! Its window has no children; `Update` shows it while the cursor is drawn
//! and there is a player ship, and fades the four flashes.
//!
//! The constructor (whose reader is not read) with the four arrows'
//! meshes and placement, `Create`, `Update`, `UpdateInactive`, `Draw` and
//! the hits (`FlashFromPosition`, `FlashAlongRay`, `FlashTowards`). The
//! client's callers of the hits (a ship's contact and munition hit, an
//! explosion reaching the player) are not wired yet (D1117).

use neuron_client::ui::control::{ControlMesh, WinControl, base};
use neuron_client::ui::message::MouseButton;
use neuron_client::ui::tree::{ACTIVE, DrawHost, MeshPass, NodeId, Payload, Property, Ui, Widget};
use neuron_core::ini::IniReader;
use neuron_core::math::{Matrix, Transform, Vector, inverse_transform, rotate};

use super::HudItem;
use super::waypoint::cursor_and_player;

/// The factory's section and `HUDItem::Name`.
pub const SECTION: &[u8] = b"DamageIndicator";
/// The window's name and class name.
pub const NAME: &[u8] = b"HUD_DamageIndicator";
/// `kDamageBottomMesh`, every arrow's mesh.
pub const MESH: &[u8] = b"interface\\hud\\HUD_damagebottom.3db";

/// `kFlashSeconds`: a hit's flash, and `Draw`'s divisor.
const FLASH_SECONDS: f32 = 0.7;
/// `kFlashAhead`: a hit from straight ahead adds this to every arrow.
const FLASH_AHEAD: f32 = 0.35;
/// `kAlphaMax`.
const ALPHA_MAX: f32 = 0.8;
/// `kQuadrantTurn` (pi/8).
const QUADRANT_TURN: f64 = 0.392_699_092_626_571_66;
/// `kInv255`.
const INV_255: f64 = 0.003_921_568_627_450_98;
/// `G_NnPaletteArgb_679ba8` (`nn_ui_pulse.cpp`), the red: the bytes BF,
/// 1D, 1D, FF.
const PALETTE_RED: u32 = 0xff1d_1dbf;
/// `kGameOptInterfaceGroup`, `kGameOptHud`.
const OPT_INTERFACE_GROUP: u32 = 6;
const OPT_HUD: u32 = 0xa;

/// An arrow's loaded instance.
pub struct PartMesh(pub Box<dyn ControlMesh>);

impl std::fmt::Debug for PartMesh {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PartMesh")
    }
}

/// `AddFlash`: the unrounded sum kept below 1, anything else (NaN too) 1.
fn add_flash(flash: &mut f32, amount: f32) {
    let sum = f64::from(amount) + f64::from(*flash);
    *flash = if sum < 1.0 { sum as f32 } else { 1.0 };
}

/// `FlashAlpha`: flash / 0.7 when above zero, capped at 0.8; `None` when
/// the arrow is not drawn.
fn flash_alpha(flash: f32) -> Option<f32> {
    let ratio = f64::from(flash) / f64::from(FLASH_SECONDS);
    if !matches!(ratio.partial_cmp(&0.0), Some(std::cmp::Ordering::Greater)) {
        return None;
    }
    Some(if ratio < f64::from(ALPHA_MAX) {
        ratio as f32
    } else {
        ALPHA_MAX
    })
}

/// `ClampByte` of a truncated value.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn byte(v: f64) -> u8 {
    (v as i32).clamp(0, 0xff) as u8
}

/// `InlineColour`: the palette's bytes 0, 2 and 1 and the alpha; byte 0's
/// round trip through /255 x255 stays unrounded, bytes 1 and 2 pass
/// through a float.
fn inline_colour(alpha: f32) -> [u8; 4] {
    let [b0, b1, b2, _] = PALETTE_RED.to_le_bytes();
    let b1f = (f64::from(b1) * INV_255) as f32;
    let b2f = (f64::from(b2) * INV_255) as f32;
    [
        byte(f64::from(b0) * INV_255 * 255.0),
        byte(f64::from(b2f) * 255.0),
        byte(f64::from(b1f) * 255.0),
        byte(f64::from(alpha) * 255.0),
    ]
}

/// `CalledColour`: the same bytes, each rounded to a float first.
fn called_colour(alpha: f32) -> [u8; 4] {
    let [b0, b1, b2, _] = PALETTE_RED.to_le_bytes();
    let f = |b: u8| f64::from((f64::from(b) * INV_255) as f32) * 255.0;
    [
        byte(f(b0)),
        byte(f(b2)),
        byte(f(b1)),
        byte(f64::from(alpha) * 255.0),
    ]
}

/// The quadrant turn about Z both hits build.
fn quadrant_matrix() -> Matrix {
    let (c, s) = (QUADRANT_TURN.cos() as f32, QUADRANT_TURN.sin() as f32);
    Matrix::from_rows([[c, -s, 0.0], [s, c, 0.0], [0.0, 0.0, 1.0]])
}

/// `TransposeTransform(out, m, v)`: `v` by the matrix's transpose.
fn transpose_transform(m: &Matrix, v: Vector) -> Vector {
    let d = |c: usize| {
        (f64::from(m.m[0][c]) * f64::from(v.x)
            + f64::from(m.m[1][c]) * f64::from(v.y)
            + f64::from(m.m[2][c]) * f64::from(v.z)) as f32
    };
    Vector::new(d(0), d(1), d(2))
}

/// `FHudDamageIndicatorPart`: one arrow, its mesh and its flash timer.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Part {
    /// The mesh holder's path (`ClientMeshLoadFromPath(path, 0, 1)`).
    pub mesh: Vec<u8>,
    /// The instance's matrix: the turn about Z at (0, 0, -1).
    pub transform: Transform,
    /// `+0x28`: 0 to 1; +0.7 (or +0.35) per hit, less the frame time each
    /// frame.
    pub flash: f32,
}

impl Part {
    /// `FHudDamageIndicatorPart(Path, Degrees)`: the angle is stored as a
    /// float before `FSIN` reloads it, `FCOS` takes the unrounded product.
    #[must_use]
    pub fn new(path: &[u8], degrees: f32) -> Self {
        let angle = f64::from(degrees) * f64::from(0.017_453_292_f32);
        let angle_f = angle as f32;
        let cos = angle.cos() as f32;
        let sin = f64::from(angle_f).sin() as f32;
        Self {
            mesh: path.to_vec(),
            transform: Transform::new(
                Matrix::from_rows([[cos, -sin, 0.0], [sin, cos, 0.0], [0.0, 0.0, 1.0]]),
                Vector::new(0.0, 0.0, -1.0),
            ),
            flash: 0.0,
        }
    }

    /// `FadeFlash`: above zero the timer loses the frame time, otherwise
    /// (NaN too) it is 0.
    pub fn fade(&mut self, frame_time: f64) {
        self.flash = if self.flash > 0.0 {
            (f64::from(self.flash) - frame_time) as f32
        } else {
            0.0
        };
    }
}

/// The window (`HUD_DamageIndicator`'s `WinControl` face) and its arrows.
#[derive(Debug, Default)]
pub struct HudDamageIndicator {
    pub control: WinControl,
    /// `+0x364`, `+0x390`, `+0x3bc`, `+0x3e8`.
    pub part_180: Part,
    pub part_0: Part,
    pub part_minus_90: Part,
    pub part_90: Part,
    /// The four arrows' instances, in the parts' order (180, 0, -90, 90),
    /// their matrices set by the constructor.
    pub meshes: [Option<PartMesh>; 4],
}

impl HudDamageIndicator {
    /// The member constructors, in their order.
    fn new() -> Self {
        Self {
            control: WinControl::default(),
            part_180: Part::new(MESH, 180.0),
            part_0: Part::new(MESH, 0.0),
            part_minus_90: Part::new(MESH, -90.0),
            part_90: Part::new(MESH, 90.0),
            meshes: [None, None, None, None],
        }
    }

    /// The quadrant pick both hits end with: the point turned by pi/8,
    /// then by the signs of its y and x (zero and NaN count as not above).
    fn flash_quadrant(&mut self, local: Vector) {
        let turned = transpose_transform(&quadrant_matrix(), local);
        let part = match (turned.y > 0.0, turned.x > 0.0) {
            (true, true) => &mut self.part_180,
            (true, false) => &mut self.part_minus_90,
            (false, true) => &mut self.part_90,
            (false, false) => &mut self.part_0,
        };
        add_flash(&mut part.flash, FLASH_SECONDS);
    }

    /// `FlashFromPosition`: the arrow towards a world point in the player
    /// ship's frame.
    pub fn flash_from_position(&mut self, ship: &Transform, world: Vector) {
        self.flash_quadrant(inverse_transform(ship, world));
    }

    /// `FlashAlongRay`: the point 1000 back along the direction from the
    /// origin, then [`Self::flash_towards`].
    pub fn flash_along_ray(
        &mut self,
        ship: &Transform,
        radius: f32,
        center: Vector,
        origin: Vector,
        direction: Vector,
    ) {
        let k = -1000.0_f64;
        let z_scaled = (f64::from(direction.z) * k) as f32;
        let point = Vector::new(
            (f64::from(direction.x) * k + f64::from(origin.x)) as f32,
            (f64::from(direction.y) * k + f64::from(origin.y)) as f32,
            (f64::from(z_scaled) + f64::from(origin.z)) as f32,
        );
        self.flash_towards(ship, radius, center, point);
    }

    /// `FlashTowards` (and `FlashTowardsPoint`): the point in the frame of
    /// the ship's rotation at the back of its physical sphere; from
    /// straight ahead all four arrows gain 0.35 (from behind nothing
    /// happens), then the quadrant's arrow.
    pub fn flash_towards(&mut self, ship: &Transform, radius: f32, center: Vector, point: Vector) {
        let mut frame = Transform::new(ship.rotation, center);
        let back = rotate(&frame, Vector::new(0.0, 0.0, -radius));
        frame.translation = Vector::new(
            back.x + frame.translation.x,
            back.y + frame.translation.y,
            back.z + frame.translation.z,
        );
        let local = inverse_transform(&frame, point);
        let (ax, ay, az) = (local.x.abs(), local.y.abs(), local.z.abs());
        if az > ax && az > ay {
            if local.z < 0.0 {
                return;
            }
            add_flash(&mut self.part_180.flash, FLASH_AHEAD);
            add_flash(&mut self.part_0.flash, FLASH_AHEAD);
            add_flash(&mut self.part_minus_90.flash, FLASH_AHEAD);
            add_flash(&mut self.part_90.flash, FLASH_AHEAD);
        }
        self.flash_quadrant(local);
    }

    /// `Draw`'s arrows in its order (0, 180, -90, 90) with their colours:
    /// the mesh index and the tint of each one drawn.
    #[must_use]
    pub fn draws(&self) -> Vec<(usize, [u8; 4])> {
        let mut out = Vec::new();
        if let Some(a) = flash_alpha(self.part_0.flash) {
            out.push((1, inline_colour(a)));
        }
        if let Some(a) = flash_alpha(self.part_180.flash) {
            out.push((0, inline_colour(a)));
        }
        if let Some(a) = flash_alpha(self.part_minus_90.flash) {
            out.push((2, called_colour(a)));
        }
        if let Some(a) = flash_alpha(self.part_90.flash) {
            out.push((3, called_colour(a)));
        }
        out
    }

    /// The four fades of `Update` and `UpdateInactive`, in their order.
    fn fade(&mut self, frame_time: f64) {
        self.part_0.fade(frame_time);
        self.part_180.fade(frame_time);
        self.part_minus_90.fade(frame_time);
        self.part_90.fade(frame_time);
    }
}

impl Widget for HudDamageIndicator {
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
    /// `HUD_DamageIndicator::Create` (`HUD_Waypoint`'s body): the offset
    /// (0, 0, -1), the position again, then `Win3D::Create`.
    fn create(
        &mut self,
        ui: &mut Ui,
        id: NodeId,
        parent: Option<NodeId>,
        _payload: &mut Payload<'_>,
    ) -> bool {
        base::set_offset(ui, id, self, Vector::new(0.0, 0.0, -1.0));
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
    /// `HUD_DamageIndicator::Update`: shown and active with the cursor drawn
    /// and a player ship, hidden otherwise; the fades; the child walk.
    fn update(&mut self, ui: &mut Ui, id: NodeId) {
        if cursor_and_player(ui) {
            base::set_hidden_with_children(ui, id, false);
            if let Some(n) = ui.node_mut(id) {
                n.flags |= ACTIVE;
            }
        } else {
            base::set_hidden_with_children(ui, id, true);
        }
        self.fade(ui.frame_time);
        ui.base_update(id);
    }
    /// `HUD_DamageIndicator::UpdateInactive`: the show half, the fades, the
    /// inactive child walk.
    fn update_inactive(&mut self, ui: &mut Ui, id: NodeId) {
        if cursor_and_player(ui) {
            base::set_hidden_with_children(ui, id, false);
        }
        self.fade(ui.frame_time);
        ui.base_update_inactive(id);
    }
    /// `HUD_DamageIndicator::Draw`: with the interface and HUD options on
    /// and a player ship, each flashing arrow in the palette's red at its
    /// alpha (`ClientMeshHolderSetColor`, `RenderInstance`). The window has
    /// no children.
    fn draw(&mut self, ui: &mut Ui, _id: NodeId, host: &mut dyn DrawHost) {
        if ui.services.game_option(OPT_INTERFACE_GROUP) == 0
            || ui.services.game_option(OPT_HUD) == 0
            || !ui.services.player_ship()
        {
            return;
        }
        for (index, tint) in self.draws() {
            if let Some(PartMesh(mesh)) = &self.meshes[index] {
                host.submit_mesh(&**mesh, MeshPass::Holder { tint, flags: 0 });
            }
        }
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

/// A hit on the player's ship that flashes the arrows, as the client's
/// objects report it in the frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DamageFlash {
    /// A collision's contact point (`FClientShipGameobj::Slot1a0`,
    /// `FlashFromPosition`).
    FromPosition(Vector),
    /// A munition's hit: the contact point and the munition's velocity
    /// (`FClientShipGameobj::Slot1a4`, `FlashAlongRay`).
    AlongRay {
        /// The contact point.
        origin: Vector,
        /// The munition's velocity.
        direction: Vector,
    },
    /// A blast reaching the ship (`Action_Explode::Create`,
    /// `FlashTowardsPoint`).
    Towards(Vector),
}

impl HudDamageIndicator {
    /// One hit's flash, with the player's ship's transform and physical
    /// sphere (`get_physical_radius`).
    pub fn flash(&mut self, hit: DamageFlash, ship: &Transform, radius: f32, center: Vector) {
        match hit {
            DamageFlash::FromPosition(at) => self.flash_from_position(ship, at),
            DamageFlash::AlongRay { origin, direction } => {
                self.flash_along_ray(ship, radius, center, origin, direction);
            }
            DamageFlash::Towards(at) => self.flash_towards(ship, radius, center, at),
        }
    }
}

/// The hits' flashes on the HUD's damage indicator, when it lives
/// (`GetHudDamageIndicator`), in order.
pub fn apply_flashes(
    ui: &mut Ui,
    hits: &[DamageFlash],
    ship: &Transform,
    radius: f32,
    center: Vector,
) {
    if hits.is_empty() {
        return;
    }
    let ids: Vec<NodeId> = ui.registered().collect();
    for id in ids {
        if let Some(indicator) = ui.widget_mut::<HudDamageIndicator>(id) {
            for &hit in hits {
                indicator.flash(hit, ship, radius, center);
            }
            return;
        }
    }
}

/// The element (`HUD_DamageIndicator`'s `HUDItem` face).
#[derive(Debug)]
pub struct HudDamageIndicatorItem {
    pub window: NodeId,
}

impl HudItem for HudDamageIndicatorItem {
    fn name(&self) -> &[u8] {
        SECTION
    }
    fn type_name(&self) -> &'static str {
        "class HUD_DamageIndicator"
    }
    fn window(&self) -> Option<NodeId> {
        Some(self.window)
    }
}

/// `HUDFACTORY<HUD_DamageIndicator>::Create`: the constructor, the four
/// arrows, `Create`'s body (`Create(0, 0)`), the window's name and class
/// name. The flags are not touched.
pub fn create(_reader: &mut IniReader, ui: &mut Ui) -> Option<Box<dyn HudItem>> {
    let mut indicator = HudDamageIndicator::new();
    // Each part's `ClientMeshLoadFromPath(path, 0, 1)` and its matrix
    // (`SetInstanceMatrix`, `UpdateInstance`); a missing one is the
    // reference's `FDUMP` "HUD_DamageIndicator is missing".
    let transforms = [
        indicator.part_180.transform,
        indicator.part_0.transform,
        indicator.part_minus_90.transform,
        indicator.part_90.transform,
    ];
    for (slot, transform) in indicator.meshes.iter_mut().zip(transforms) {
        *slot = ui
            .mesh_loader
            .as_mut()
            .and_then(|l| l.load(MESH, b""))
            .map(|mut m| {
                m.set_transform(transform);
                PartMesh(m)
            });
    }
    let id = ui.alloc(Some(Box::new(indicator)));
    ui.with_widget(id, false, |w, ui| {
        w.create(ui, id, None, &mut Payload::None)
    });
    if let Some(n) = ui.node_mut(id) {
        n.set_name(Some(NAME));
        n.class_name = Some("HUD_DamageIndicator");
    }
    Some(Box::new(HudDamageIndicatorItem { window: id }))
}

#[cfg(test)]
mod tests {
    use neuron_client::ui::services::UiServices;
    use neuron_client::ui::widescreen::Surface;

    use super::*;

    struct Player(bool);
    impl UiServices for Player {
        fn player_ship(&mut self) -> bool {
            self.0
        }
    }

    fn make(player: bool) -> (Ui, NodeId) {
        let mut ui = Ui::new(Surface::new(1024, 768));
        ui.services = Box::new(Player(player));
        let mut reader = IniReader::new();
        let item = create(&mut reader, &mut ui).expect("an element");
        assert_eq!(item.name(), b"DamageIndicator");
        (ui, item.window().unwrap())
    }

    #[test]
    fn the_arrows_turn_about_z_one_metre_ahead() {
        let bits = |m: &Matrix| m.m.map(|r| r.map(f32::to_bits));
        let p = Part::new(MESH, 0.0);
        assert_eq!(p.transform.rotation, Matrix::IDENTITY);
        assert_eq!(p.transform.translation, Vector::new(0.0, 0.0, -1.0));
        let p = Part::new(MESH, 90.0);
        // cos(pi/2 as rounded) and sin of the float angle.
        let angle = f64::from(90.0_f32) * f64::from(0.017_453_292_f32);
        assert_eq!(p.transform.rotation.m[0][0], angle.cos() as f32);
        assert_eq!(p.transform.rotation.m[1][0], 1.0);
        assert_eq!(p.transform.rotation.m[0][1], -1.0);
        let p = Part::new(MESH, -90.0);
        assert_eq!(p.transform.rotation.m[1][0], -1.0);
        let p = Part::new(MESH, 180.0);
        assert_eq!(p.transform.rotation.m[0][0], -1.0);
        assert_eq!(bits(&p.transform.rotation)[2], [0, 0, 1.0_f32.to_bits()]);
        assert_eq!(p.mesh, MESH);
    }

    #[test]
    fn a_flash_fades_by_the_frame_time_and_stops_at_zero() {
        let mut p = Part::new(MESH, 0.0);
        p.flash = 0.7;
        p.fade(0.25);
        assert_eq!(p.flash, (f64::from(0.7_f32) - 0.25) as f32);
        p.flash = -0.1;
        p.fade(0.25);
        assert_eq!(p.flash, 0.0);
    }

    #[test]
    fn update_hides_the_window_without_a_player_ship() {
        let (mut ui, id) = make(false);
        let node = ui.node(id).unwrap();
        assert_eq!((node.name(), node.flags), (NAME, 0x0b));
        ui.update_all(0.0);
        assert_eq!(ui.node(id).unwrap().flags, 0x08);
    }

    #[test]
    fn the_frames_hits_flash_the_live_indicator() {
        let (mut ui, id) = make(true);
        let flashes = |ui: &Ui| {
            let w = ui.widget::<HudDamageIndicator>(id).unwrap();
            [
                w.part_180.flash,
                w.part_0.flash,
                w.part_minus_90.flash,
                w.part_90.flash,
            ]
        };
        apply_flashes(&mut ui, &[], &Transform::IDENTITY, 5.0, Vector::ZERO);
        assert_eq!(flashes(&ui), [0.0; 4]);
        let hits = [
            DamageFlash::FromPosition(Vector::new(10.0, 10.0, 0.0)),
            DamageFlash::AlongRay {
                origin: Vector::new(0.0, 0.0, 5.0),
                direction: Vector::new(0.0, 0.0, -100.0),
            },
            DamageFlash::Towards(Vector::new(0.1, 0.0, 100.0)),
        ];
        apply_flashes(&mut ui, &hits, &Transform::IDENTITY, 5.0, Vector::ZERO);
        let lit = flashes(&ui);
        assert!(lit.iter().any(|&f| f > 0.0), "{lit:?}");
        // The same hits on a bare indicator give the same arrows.
        let mut bare = HudDamageIndicator::new();
        for hit in hits {
            bare.flash(hit, &Transform::IDENTITY, 5.0, Vector::ZERO);
        }
        assert_eq!(
            lit,
            [
                bare.part_180.flash,
                bare.part_0.flash,
                bare.part_minus_90.flash,
                bare.part_90.flash
            ]
        );
    }

    #[test]
    fn update_shows_the_window_with_a_player_ship() {
        let (mut ui, id) = make(true);
        ui.widget_mut::<HudDamageIndicator>(id)
            .unwrap()
            .part_90
            .flash = 0.5;
        ui.update_all(0.125);
        assert_eq!(ui.node(id).unwrap().flags, 0x0b);
        let w = ui.widget::<HudDamageIndicator>(id).unwrap();
        assert_eq!(w.part_90.flash, 0.375);
    }
}

#[cfg(test)]
mod draw_tests {
    use super::*;

    #[test]
    fn a_hit_flashes_its_quadrant_and_fades() {
        let mut d = HudDamageIndicator::new();
        let ship = Transform::IDENTITY;
        // Above and right (after the pi/8 turn): the 180 arrow.
        d.flash_from_position(&ship, Vector::new(10.0, 10.0, 0.0));
        assert_eq!(d.part_180.flash, FLASH_SECONDS);
        // Below and left: the 0 arrow; twice is capped at 1.
        d.flash_from_position(&ship, Vector::new(-10.0, -10.0, 0.0));
        d.flash_from_position(&ship, Vector::new(-10.0, -10.0, 0.0));
        assert_eq!(d.part_0.flash, 1.0);
        assert_eq!(d.part_minus_90.flash, 0.0);
        d.fade(0.5);
        assert!((d.part_0.flash - 0.5).abs() < 1e-6);
    }

    #[test]
    fn a_hit_from_ahead_flashes_all_four_and_from_behind_none() {
        let mut d = HudDamageIndicator::new();
        let ship = Transform::IDENTITY;
        // Ahead (+z beyond the ship's back at z = -5): all four by 0.35,
        // then its quadrant.
        d.flash_towards(&ship, 5.0, Vector::ZERO, Vector::new(0.1, 0.0, 100.0));
        let flashes = [
            d.part_180.flash,
            d.part_0.flash,
            d.part_minus_90.flash,
            d.part_90.flash,
        ];
        assert_eq!(flashes.iter().filter(|&&f| f == FLASH_AHEAD).count(), 3);
        assert_eq!(flashes.iter().filter(|&&f| f == 1.0).count(), 1);
        // Behind: nothing.
        let mut d = HudDamageIndicator::new();
        d.flash_towards(&ship, 5.0, Vector::ZERO, Vector::new(0.0, 0.0, -100.0));
        assert_eq!(d.draws(), []);
    }

    #[test]
    fn the_draw_takes_the_arrows_in_order_with_the_reds_alpha() {
        let mut d = HudDamageIndicator::new();
        d.part_90.flash = 0.35;
        d.part_0.flash = 1.0;
        let draws = d.draws();
        // 0 first (mesh 1), then 90 (mesh 3).
        assert_eq!(draws.len(), 2);
        assert_eq!(draws[0].0, 1);
        assert_eq!(draws[1].0, 3);
        // Alpha capped at 0.8 (204), and 0.35 / 0.7 = 0.5 (127).
        assert_eq!(draws[0].1[3], 204);
        assert_eq!(draws[1].1[3], 127);
        // The red's bytes 0, 2 and 1 (0xbf survives the unrounded /255 x255
        // round trip; the reference notes 24 byte values that do not).
        assert_eq!(&draws[0].1[..3], &[0xbf, 0x1d, 0x1d]);
        assert_eq!(&draws[1].1[..3], &[0xbf, 0x1d, 0x1d]);
    }
}
