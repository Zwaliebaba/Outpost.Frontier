//! `HUD_Steer` (`hud_element_list.cpp`, the `[Steer]` section of
//! `hud.ini`): the mouse-flight steering arrow. It is an element without a
//! window: its `Render` draws the arrow's segments towards the cursor.
//!
//! The constructor with its section (`radius`, `range`) and the arrow's
//! mesh; `Init` is `HUDItem`'s (true); `Render` lays the arrow's segments
//! out from the screen's centre towards the cursor and queues their draws
//! for the interface's next draw pass (D2017).

use neuron_client::ui::tree::{MeshPass, QueuedMesh, SharedMesh, Ui};
use neuron_client::ui::widescreen::{Surface, equivalent_surface_width};
use neuron_core::ini::IniReader;
use neuron_core::math::{Matrix, Transform, Vector, scale, transform_matrix};

use super::{HudItem, RenderCx};

/// `kGameOptInverseMouse`.
const OPT_INVERSE_MOUSE: u32 = 0x17;
/// The segments' spacing along the arrow.
const STEP: f32 = 0.15;

/// The factory's section.
pub const SECTION: &[u8] = b"Steer";
/// `HUDItem::Name`.
pub const NAME: &[u8] = b"Steer";
/// The steering arrow's mesh (`ClientMeshLoadFromPath(path, 0, 1)`).
pub const MESH: &[u8] = b"interface\\hud\\HUD_steeringarrow.3db";

/// The element (`HUD_Steer`, 0x74 bytes).
#[derive(Clone, Debug, PartialEq)]
pub struct HudSteer {
    /// `+0x38`: the constructor clears it; nothing sets it (slot 1).
    pub byte_38: bool,
    /// `+0x3c` "radius": the dead zone's radius in pixels at 800 wide.
    pub radius: f32,
    /// `+0x40` "range": the full deflection's radius.
    pub range: f32,
    /// `+0x44`: 0.2, read by nothing.
    pub field_44: f32,
    /// `+0x48`: cleared, read by nothing.
    pub byte_48: bool,
    /// The mesh holder's path (`+0x4c`).
    pub mesh: &'static [u8],
    /// The mesh holder's instance, loaded by the constructor.
    pub instance: Option<SteerMesh>,
}

/// The arrow's loaded instance.
#[derive(Clone)]
pub struct SteerMesh(pub SharedMesh);

impl std::fmt::Debug for SteerMesh {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SteerMesh")
    }
}

impl PartialEq for SteerMesh {
    fn eq(&self, other: &Self) -> bool {
        std::rc::Rc::ptr_eq(&self.0, &other.0)
    }
}

/// What the arrow's `Render` reads of the frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SteerFrame {
    /// The player's ship lets the arrow show: its behaviour manager's
    /// +0x168 byte (true without a manager or a ship), and not in a trade
    /// lane.
    pub ship_shows: bool,
    /// `IsMouseFlightLocked`.
    pub locked: bool,
    /// `IsMouseFlightHoldThresholdReached`.
    pub hold_reached: bool,
    /// `ShouldSkipLocalServerTick`.
    pub skip_tick: bool,
    /// `HudStatusIsTurretView`, `HudStatusIsRearView`.
    pub turret_view: bool,
    pub rear_view: bool,
}

/// `HudVectorAngle(x, y)`: the angle of `(x, y)` from the +y axis, through
/// `atan` of the smaller over the larger magnitude.
#[must_use]
pub fn vector_angle(x: f32, y: f32) -> f32 {
    let (ax, ay) = (x.abs(), y.abs());
    if x == 0.0 && y == 0.0 {
        return 0.0;
    }
    let half_pi = f64::from(1.570_796_4_f32);
    let pi = f64::from(std::f32::consts::PI);
    if ax > ay {
        let a = (f64::from(y) / f64::from(ax)).atan();
        return if x > 0.0 {
            (a - half_pi) as f32
        } else {
            (half_pi - a) as f32
        };
    }
    let a = (-(f64::from(x) / f64::from(ay))).atan();
    if y >= 0.0 || y.is_nan() {
        a as f32
    } else if a > 0.0 {
        (pi - a) as f32
    } else {
        (-pi - a) as f32
    }
}

/// `HudMatrixRotateRows01(m, angle)`: rows 0 and 1 rotated by `angle`.
pub(crate) fn rotate_rows_01(m: &mut Matrix, angle: f32) {
    let (c, s) = (f64::from(angle).cos(), f64::from(angle).sin());
    for col in 0..3 {
        let (a, b) = (f64::from(m.m[0][col]), f64::from(m.m[1][col]));
        m.m[0][col] = (a * c - s * b) as f32;
        m.m[1][col] = (c * b + a * s) as f32;
    }
}

/// `HudMatrixRotateRows12(m, angle)`: rows 1 and 2 rotated by `angle`.
pub(crate) fn rotate_rows_12(m: &mut Matrix, angle: f32) {
    let (c, s) = (f64::from(angle).cos(), f64::from(angle).sin());
    for col in 0..3 {
        let (a, b) = (f64::from(m.m[1][col]), f64::from(m.m[2][col]));
        m.m[1][col] = (a * c - s * b) as f32;
        m.m[2][col] = (a * s + c * b) as f32;
    }
}

/// `HudMatrixRotationY(m, angle)`.
pub(crate) fn rotation_y(angle: f32) -> Matrix {
    let (c, s) = (f64::from(angle).cos(), f64::from(angle).sin());
    Matrix {
        m: [
            [c as f32, 0.0, s as f32],
            [0.0, 1.0, 0.0],
            [(-s) as f32, 0.0, c as f32],
        ],
    }
}

/// `HudVec3ScaleByInverse(out, in, length)`: z by the unrounded reciprocal,
/// y and x by the rounded one.
fn scale_by_inverse(v: Vector, length: f32) -> Vector {
    let inv_exact = 1.0 / f64::from(length);
    let inv = inv_exact as f32;
    Vector::new(
        (f64::from(inv) * f64::from(v.x)) as f32,
        (f64::from(inv) * f64::from(v.y)) as f32,
        (inv_exact * f64::from(v.z)) as f32,
    )
}

impl HudSteer {
    /// `HUD_Steer::Render`'s layout: the segments' transforms, nearest
    /// first, for a cursor at `cursor` on a `width` x `height` surface
    /// (`inverse_y`: "INVERSE MOUSE" flips the cursor's y in flight view).
    #[must_use]
    pub fn segments(
        &self,
        cursor: (i32, i32),
        surface: &Surface,
        inverse_y: bool,
    ) -> Vec<Transform> {
        let (width, height) = (surface.width, surface.height);
        let cursor_y = if inverse_y {
            height.wrapping_sub(cursor.1)
        } else {
            cursor.1
        };
        let half_w = (width / 2) as f32;
        let half_h = (height / 2) as f32;
        // On a wide surface the width a 4:3 one of its height has.
        let range_pixels = (f64::from(self.range)
            * equivalent_surface_width(surface)
            * 0.001_249_999_972_060_322_8) as f32;
        let offset = Vector::new(cursor.0 as f32 - half_w, cursor_y as f32 - half_h, 0.0);
        let dir = scale_by_inverse(offset, -range_pixels);
        let dead_zone = (f64::from(self.radius) / f64::from(self.range)) as f32;
        let length_exact = (f64::from(dir.x) * f64::from(dir.x)
            + f64::from(dir.y) * f64::from(dir.y)
            + f64::from(dir.z) * f64::from(dir.z))
        .sqrt();
        let mut length = length_exact as f32;
        if length_exact > 1.0 {
            length = 1.0;
        }
        if length <= dead_zone {
            length = 0.0;
        }
        let dx = (cursor.0 - width / 2) as f32;
        let dy = (height / 2 - cursor_y) as f32;
        let angle = -vector_angle(dx, dy);
        let mut rotation = rotation_y(0.0);
        rotate_rows_12(&mut rotation, 0.0);
        rotate_rows_01(
            &mut rotation,
            (f64::from(angle) * -0.999_999_940_395_355_2) as f32,
        );
        let mut out = Vec::new();
        let mut t = STEP;
        if STEP < length {
            loop {
                let local = Vector::new(0.0, (f64::from(t) * 0.264_999_985_694_885_25) as f32, 0.0);
                let placed = transform_matrix(&rotation, local);
                let factor = (f64::from(t) * 0.5 + 0.100_000_001_490_116_12) as f32;
                out.push(Transform::new(
                    scale(&rotation, factor),
                    Vector::new(placed.x, placed.y, -1.0),
                ));
                let sum = f64::from(t) + f64::from(STEP);
                t = sum as f32;
                if sum >= f64::from(length) || sum.is_nan() {
                    break;
                }
            }
        }
        out
    }
}

impl Default for HudSteer {
    fn default() -> Self {
        Self {
            byte_38: false,
            radius: 40.0,
            range: 200.0,
            field_44: 0.2,
            byte_48: false,
            mesh: MESH,
            instance: None,
        }
    }
}

impl HudSteer {
    /// The constructor's section loop: `radius` and `range` (a float each,
    /// `get_value_float(0)`); every other key is skipped.
    pub fn read(reader: &mut IniReader) -> Self {
        let mut steer = Self::default();
        while reader.read_value() {
            if reader.is_value(b"radius") {
                steer.radius = reader.value_float(0) as f32;
            } else if reader.is_value(b"range") {
                steer.range = reader.value_float(0) as f32;
            }
        }
        steer
    }
}

impl HudItem for HudSteer {
    fn name(&self) -> &[u8] {
        NAME
    }
    fn type_name(&self) -> &'static str {
        "struct HUD_Steer"
    }
    /// `Render`: shown unless the player's ship, a trade lane or the
    /// letterbox hides it; only in a locked or held mouse flight, not in
    /// the turret or rear view, not while the server's tick is skipped;
    /// then the arrow's segments in the HUD's chrome colour.
    fn render(&mut self, ui: &mut Ui, cx: &RenderCx) {
        let f = cx.steer;
        let show = f.ship_shows && !ui.services.letterbox_visible();
        if !f.hold_reached && !f.locked {
            return;
        }
        if f.turret_view || f.rear_view || f.skip_tick || !show {
            return;
        }
        let Some(SteerMesh(mesh)) = self.instance.clone() else {
            return;
        };
        let inverse = ui.services.game_option(OPT_INVERSE_MOUSE) != 0;
        let surface = ui.camera.surface;
        for transform in self.segments(ui.cursor, &surface, inverse) {
            ui.queued_meshes.push(QueuedMesh {
                mesh: std::rc::Rc::clone(&mesh),
                transform,
                pass: MeshPass::Holder {
                    tint: super::receiver::HUD_CHROME,
                    flags: 0,
                },
            });
        }
    }
}

/// `HUD_SteerFactory::Create`: the constructor over the section.
pub fn create(reader: &mut IniReader, ui: &mut Ui) -> Option<Box<dyn HudItem>> {
    let mut steer = HudSteer::read(reader);
    // `ClientMeshLoadFromPath(path, 0, 1)`.
    steer.instance = ui
        .mesh_loader
        .as_mut()
        .and_then(|l| l.load(MESH, b""))
        .map(|m| SteerMesh(std::rc::Rc::new(std::cell::RefCell::new(m))));
    Some(Box::new(steer))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> HudSteer {
        let mut reader = IniReader::new();
        assert!(reader.open(b"hud.ini", text.as_bytes().to_vec()));
        assert!(reader.read_header());
        HudSteer::read(&mut reader)
    }

    #[test]
    fn the_section_sets_the_radius_and_the_range() {
        let steer =
            read("[Steer]\nradius = 30\nrange = 250.5\ncolor = 255, 255, 0, 255\nsize = 6\n");
        assert_eq!(steer.radius, 30.0);
        assert_eq!(steer.range, 250.5);
        assert_eq!(steer.field_44, 0.2);
        assert!(!steer.byte_38 && !steer.byte_48);
        assert_eq!(steer.mesh, MESH);
        assert_eq!(steer.name(), b"Steer");
    }

    #[test]
    fn an_empty_section_keeps_the_defaults() {
        assert_eq!(read("[Steer]\n"), HudSteer::default());
    }
}

#[cfg(test)]
mod render_tests {
    use super::*;

    #[test]
    fn the_angle_is_measured_from_up_and_turns_left_positive() {
        assert_eq!(vector_angle(0.0, 0.0), 0.0);
        assert_eq!(vector_angle(0.0, 5.0), 0.0);
        let right = vector_angle(5.0, 0.0);
        assert!(
            (f64::from(right) + std::f64::consts::FRAC_PI_2).abs() < 1e-6,
            "{right}"
        );
        let left = vector_angle(-5.0, 0.0);
        assert!(
            (f64::from(left) - std::f64::consts::FRAC_PI_2).abs() < 1e-6,
            "{left}"
        );
        let down = vector_angle(0.0, -5.0);
        assert!(
            (f64::from(down).abs() - std::f64::consts::PI).abs() < 1e-6,
            "{down}"
        );
    }

    #[test]
    fn segments_run_from_the_centre_towards_the_cursor_up_to_full_range() {
        let steer = HudSteer::default();
        let surface = Surface::new(800, 600);
        // Inside the dead zone (40 of 200 at 800 wide): none.
        assert!(steer.segments((420, 300), &surface, false).is_empty());
        // Straight up at full range: six segments at 0.15 steps (t < 1).
        let up = steer.segments((400, 0), &surface, false);
        assert_eq!(up.len(), 6);
        for (k, s) in up.iter().enumerate() {
            let t = 0.15 * (k as f64 + 1.0);
            assert!(s.translation.x.abs() < 1e-6);
            assert!(
                (f64::from(s.translation.y) - t * 0.265).abs() < 1e-5,
                "{s:?}"
            );
            assert_eq!(s.translation.z, -1.0);
            assert!((f64::from(s.rotation.m[1][1]) - (t * 0.5 + 0.1)).abs() < 1e-5);
        }
        // To the right: the segments lie on +x.
        let right = steer.segments((800, 300), &surface, false);
        assert!(
            right
                .iter()
                .all(|s| s.translation.x > 0.0 && s.translation.y.abs() < 1e-5)
        );
        // "INVERSE MOUSE" flips the cursor: the top becomes the bottom.
        let flipped = steer.segments((400, 0), &surface, true);
        assert!(flipped.iter().all(|s| s.translation.y < 0.0));
    }

    /// PT222: on a wide surface the range is that of a 4:3 one of its
    /// height, so the arrow grows with the cursor as it does there.
    #[test]
    fn a_wide_surface_keeps_the_range_of_its_height() {
        let steer = HudSteer::default();
        let arrow = |width: i32, pixels: i32| {
            let cursor = (width / 2 + pixels, 540);
            steer.segments(cursor, &Surface::new(width, 1080), false)
        };
        for pixels in [40, 100, 200, 300, 360] {
            assert_eq!(arrow(1920, pixels), arrow(1440, pixels), "{pixels}");
        }
        assert_eq!(arrow(1920, 360).len(), 6, "full at a quarter of 1440");
    }

    #[test]
    fn the_arrow_draws_only_in_a_locked_or_held_mouse_flight() {
        struct Mesh(Transform);
        impl neuron_client::ui::control::ControlMesh for Mesh {
            fn transform(&self) -> Transform {
                self.0
            }
            fn set_position(&mut self, p: Vector) {
                self.0.translation = p;
            }
            fn set_orientation(&mut self, o: Matrix) {
                self.0.rotation = o;
            }
            fn set_transform(&mut self, t: Transform) {
                self.0 = t;
            }
            fn hardpoint(&self, _: &[u8]) -> Option<Transform> {
                None
            }
        }
        let mut ui = Ui::new(Surface::new(800, 600));
        ui.cursor = (400, 0);
        let mut steer = HudSteer {
            instance: Some(SteerMesh(std::rc::Rc::new(std::cell::RefCell::new(
                Box::new(Mesh(Transform::IDENTITY)),
            )))),
            ..HudSteer::default()
        };
        let mut cx = RenderCx {
            steer: SteerFrame {
                ship_shows: true,
                ..SteerFrame::default()
            },
            ..RenderCx::default()
        };
        steer.render(&mut ui, &cx);
        assert!(ui.queued_meshes.is_empty(), "neither locked nor held");
        cx.steer.locked = true;
        cx.steer.rear_view = true;
        steer.render(&mut ui, &cx);
        assert!(ui.queued_meshes.is_empty(), "the rear view");
        cx.steer.rear_view = false;
        steer.render(&mut ui, &cx);
        assert_eq!(ui.queued_meshes.len(), 6);
        assert_eq!(
            ui.queued_meshes[0].pass,
            MeshPass::Holder {
                tint: super::super::receiver::HUD_CHROME,
                flags: 0
            }
        );
    }
}
