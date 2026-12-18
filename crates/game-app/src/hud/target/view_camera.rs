//! The target view's camera (`HUD_Target_Base::SetupViewCamera`,
//! `hud_target.cpp:1554-1691`), which the target view's draw
//! (`HUD_Target::Slot14`) points at the view object each frame, and the
//! ray `PickSubTarget` casts through it at the cursor
//! (`hud_target.cpp:1904-1953`).
//!
//! The camera's viewport, angle and frame are set here; its Win3D state
//! (`Win3DSetViewport`, `Win3DApplyCameraPerspective`) is set by the view's
//! draw ([`super::view_draw`]).

use neuron_client::ui::camera::Camera;
use neuron_core::math::{Matrix, Transform, Vector, transform_xform};
use neuron_core::num::trunc_to_i32;

use super::pick::PickPart;

/// `kViewHalfFovX`.
pub const VIEW_HALF_FOV_X: f32 = 35.0;
/// `Slot14`'s sideways shift, in Win3D-camera widths.
pub const VIEW_SCREEN_SHIFT: f32 = -0.0125;
/// `Slot14`'s vertical angle for a wire-sphere view (type bits 7).
pub const WIRE_FOV_Y: f32 = 45.0;

fn r(v: f64) -> f32 {
    v as f32
}

fn e(v: f32) -> f64 {
    f64::from(v)
}

/// What the view camera and the pick read of the view object and the
/// player's ship, taken from the world by the client
/// ([`super::super::target_view`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ViewGeometry {
    /// The view object's transform (`get_transform`).
    pub transform: Transform,
    /// The player's ship's transform, `None` when it is not a ship.
    pub ship_transform: Option<Transform>,
    /// `FHudInstanceBounds` over the object's root instance without its
    /// shield parts, in the object's space: the box's centre and
    /// `SetViewObject`'s radius (half the box's wider span of x and z).
    pub bounds: Option<(Vector, f32)>,
    /// The parts `PickSubTarget` tests, in its order; empty for an object
    /// that is not a `CEqObj` (class 0x103).
    pub parts: Vec<PickPart>,
    /// `get_physical_radius_r`'s radius, a wire-sphere view's size.
    pub physical_radius: f32,
    /// The scan sweep's hardpoints in the world, in `HardpointNames`'
    /// order (`None`: `FindHardpoint_OS` finds none of that name).
    pub hardpoints: Vec<Option<Vector>>,
    /// `get_sub_obj_center_of_mass` of the player ship's sub-target
    /// (`None`: the bracket falls back to the object's position).
    pub sub_target_center: Option<Vector>,
    /// The wireframes of the object's models, which the client reads from
    /// the engine when the view object changes (`None` until then, or
    /// without a model).
    pub wires: Option<std::sync::Arc<super::part_cache::ViewWires>>,
    /// The collision groups with a root instance, for the part colours.
    pub groups: Vec<super::part_cache::GroupColour>,
    /// The mounted items with a root instance, for the part colours.
    pub equipment: Vec<super::part_cache::EquipColour>,
}

/// `1 / tan(35 degrees)`, the reference's static (`FPTAN` of
/// `35 * 0.0174533f`).
#[must_use]
pub fn inv_tan_half_fov() -> f32 {
    r(1.0 / (e(VIEW_HALF_FOV_X) * e(0.017_453_3_f32)).tan())
}

/// `HudProjectScreenRect`: the two corners through the Win3D camera, the
/// pixels truncated. A corner that does not project leaves 0 (the
/// reference's stack values, which its hit box never reaches).
#[must_use]
pub fn project_screen_rect(win3d: &Camera, a: Vector, b: Vector) -> [i32; 4] {
    let corner = |v: Vector| {
        win3d
            .project(v)
            .map_or((0, 0), |(x, y, _)| (trunc_to_i32(e(x)), trunc_to_i32(e(y))))
    };
    let (left, top) = corner(a);
    let (right, bottom) = corner(b);
    [left, top, right, bottom]
}

/// The panel's hit box (`HitCenter`, `HitHalfWidth`, `HitHalfHeight`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct HitBox {
    pub center: Vector,
    pub half_width: f32,
    pub half_height: f32,
}

/// `SetupViewCamera`'s viewport: the hit box's corners projected, moved
/// `shift` Win3D-camera widths sideways and inset by an eighth of the box
/// (its width at the left, right and bottom, its height at the top).
#[must_use]
pub fn view_viewport(win3d: &Camera, hit: HitBox, shift: f32) -> [i32; 4] {
    let c0 = Vector::new(
        r(e(hit.center.x) - e(hit.half_width)),
        r(e(hit.center.y) + e(hit.half_height)),
        hit.center.z,
    );
    let c1 = Vector::new(
        r(e(hit.center.x) + e(hit.half_width)),
        r(e(hit.center.y) - e(hit.half_height)),
        hit.center.z,
    );
    let [left, top, right, bottom] = project_screen_rect(win3d, c0, c1);
    let screen = win3d.viewport;
    let screen_width = f64::from(screen[2] - screen[0] + 1);
    let width_inset = f64::from(right - left) * 0.125;
    let height_inset = f64::from(bottom - top) * 0.125;
    let shifted_left = trunc_to_i32(screen_width * e(shift) + f64::from(left));
    let shifted_right = trunc_to_i32(screen_width * e(shift) + f64::from(right));
    [
        trunc_to_i32(f64::from(shifted_left) + width_inset),
        trunc_to_i32(height_inset + f64::from(top)),
        trunc_to_i32(f64::from(shifted_right) - width_inset),
        trunc_to_i32(f64::from(bottom) - width_inset),
    ]
}

/// `SetupViewCamera(fixed_orbit, -0.0125)` on the view camera `camera`,
/// the Win3D camera `win3d` given: the viewport ([`view_viewport`]), the half
/// angle of 35 degrees, and the camera `radius * 1.1 / tan(35)` from the
/// object's centre `center` (object space) — along the direction from the
/// view object to the player's ship (`GetDirectionMatrix`), four times as
/// far for loot; or, with `fixed_orbit`, along the object's own y axis
/// turned by -90 degrees. `None` (nothing set) without the player's ship
/// as a ship, which the reference dereferences as null.
pub fn setup_view_camera(
    camera: &mut Camera,
    win3d: &Camera,
    hit: HitBox,
    fixed_orbit: bool,
    view: &ViewGeometry,
    (center, radius): (Vector, f32),
    loot: bool,
) -> Option<()> {
    let viewport = view_viewport(win3d, hit, VIEW_SCREEN_SHIFT);
    camera.surface = win3d.surface;
    camera.set_viewport(viewport);
    let inv_tan = inv_tan_half_fov();
    camera.set_half_fov_x(VIEW_HALF_FOV_X);
    let distance = r(e(inv_tan) * e(radius) * e(1.1f32));
    let (rotation, translation) = if fixed_orbit {
        let mut m = view.transform.rotation.m;
        let angle = e(-std::f32::consts::FRAC_PI_2);
        let (sin, cos) = angle.sin_cos();
        for row in &mut m {
            let (m1, m2) = (e(row[1]), e(row[2]));
            row[1] = r(m1 * cos + sin * m2);
            row[2] = r(cos * m2 - m1 * sin);
        }
        let c = transform_xform(&view.transform, center);
        let offset = [
            r(e(m[0][2]) * e(distance)),
            r(e(m[1][2]) * e(distance)),
            r(e(m[2][2]) * e(distance)),
        ];
        (
            Matrix::from_rows(m),
            Vector::new(
                r(e(c.x) + e(offset[0])),
                r(e(c.y) + e(offset[1])),
                r(e(c.z) + e(offset[2])),
            ),
        )
    } else {
        let ship = view.ship_transform?;
        let facing = game_sim::object::csys::direction_matrix(&ship, view.transform.translation);
        let c = transform_xform(&view.transform, center);
        let m = facing.m;
        let mut offset = [
            r(e(m[0][2]) * e(distance)),
            r(e(m[1][2]) * e(distance)),
            r(e(m[2][2]) * e(distance)),
        ];
        if loot {
            for o in &mut offset {
                *o = r(e(*o) * 4.0);
            }
        }
        (
            facing,
            Vector::new(
                r(e(c.x) + e(offset[0])),
                r(e(c.y) + e(offset[1])),
                r(e(c.z) + e(offset[2])),
            ),
        )
    };
    camera.set_world(rotation, translation);
    Some(())
}

/// `PickSubTarget`'s ray: the cursor unprojected through the view camera,
/// from the camera's position to that point offset by it.
#[must_use]
pub fn view_ray(camera: &Camera, (x, y): (f32, f32)) -> (Vector, Vector) {
    let d = camera.unproject(x, y);
    let p = camera.world_pos;
    (
        p,
        Vector::new(r(e(d.x) + e(p.x)), r(e(d.y) + e(p.y)), r(e(d.z) + e(p.z))),
    )
}
