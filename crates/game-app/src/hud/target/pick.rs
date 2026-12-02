//! `HUD_Target_Base::PickSubTarget`'s sphere test (`hud_target.cpp:276-395`,
//! `:1904-1990`): the ray from the view camera through the cursor against
//! the part spheres of the view object's attached equipment and collision
//! groups (`FHudSpherePick`, `HudRaySphereClosest`), keeping the part of the
//! sphere nearest the ray's direction.
//!
//! The parts and their spheres are read from the world by the client
//! ([`super::super::target_view`]); the test is the reference's, with its
//! arithmetic per decision T11 (`f64` evaluation, a rounding to `f32` at
//! each store; `sqrtf` of the rounded sum).

use neuron_core::math::{Transform, Vector, transform_xform};

use super::tool_tip::SubTargetPick;

/// The slack `PickSubTarget` hands `FHudSpherePick::Test` (0x3ecccccd).
pub const SUB_TARGET_PICK_SLACK: f32 = 0.4;

fn r(v: f64) -> f32 {
    v as f32
}

fn e(v: f32) -> f64 {
    f64::from(v)
}

/// `sqrtf` of a sum: the sum rounded to the `float` it takes.
fn sqrtf(sum: f64) -> f32 {
    r(sum).sqrt()
}

/// One engine instance's own sphere (`GetInstanceExtent(instance, 1)`,
/// the centre in its space) with the instance's world transform.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PartSphere {
    pub radius: f32,
    pub center: Vector,
    pub transform: Transform,
}

/// A part `PickSubTarget` asks about: its sub-object id, the string id it
/// answers (an item's `ids_name`, a group's type name), its count (a
/// launcher's ammunition, else 1) and the spheres of its root instance's
/// subtree in `Test`'s order (each instance's children first, then the
/// instance).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PickPart {
    pub sub_id: u16,
    pub ids: u32,
    pub count: i32,
    pub spheres: Vec<PartSphere>,
}

/// `HudRaySphereClosest`: the sphere's centre through its transform; the
/// ray's point nearest it (the origin when it lies behind, with cosine 1)
/// and the cosine of the angle to it, the sphere's surface point toward
/// that ray point, and the ray point moved to the surface when inside.
/// Answers `(cosine, ray point, surface point)`.
#[must_use]
// The negated tests keep the reference's unordered (NaN) outcomes.
#[allow(clippy::neg_cmp_op_on_partial_ord)]
pub fn ray_sphere_closest(
    origin: Vector,
    dir: Vector,
    sphere: &PartSphere,
) -> (f32, Vector, Vector) {
    let world = transform_xform(&sphere.transform, sphere.center);
    let to_center = Vector::new(
        r(e(world.x) - e(origin.x)),
        r(e(world.y) - e(origin.y)),
        r(e(world.z) - e(origin.z)),
    );
    let along =
        r(e(to_center.x) * e(dir.x) + e(to_center.z) * e(dir.z) + e(to_center.y) * e(dir.y));
    let mut cosine = 1.0f32;
    let mut ray = origin;
    // FCOM 0.0 / TEST AH,5 / JP: only below zero.
    if !(along < 0.0) {
        ray = Vector::new(
            r(e(along) * e(dir.x) + e(origin.x)),
            r(e(along) * e(dir.y) + e(origin.y)),
            r(e(along) * e(dir.z) + e(origin.z)),
        );
        let length = sqrtf(
            e(to_center.z) * e(to_center.z)
                + e(to_center.y) * e(to_center.y)
                + e(to_center.x) * e(to_center.x),
        );
        cosine = r(e(along) / e(length));
    }
    let gap = Vector::new(
        r(e(ray.x) - e(world.x)),
        r(e(ray.y) - e(world.y)),
        r(e(ray.z) - e(world.z)),
    );
    let distance = sqrtf(e(gap.z) * e(gap.z) + e(gap.y) * e(gap.y) + e(gap.x) * e(gap.x));
    let scale = r(e(sphere.radius) / e(distance));
    let surface = Vector::new(
        r(e(world.x) + e(gap.x) * e(scale)),
        r(e(world.y) + e(gap.y) * e(scale)),
        r(e(world.z) + e(gap.z) * e(scale)),
    );
    if distance < sphere.radius {
        ray = surface;
    }
    (cosine, ray, surface)
}

/// `FHudSpherePick`: the ray and its best hit so far.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SpherePick {
    pub origin: Vector,
    /// The unit direction.
    pub dir: Vector,
    pub hit_count: i32,
    /// Minus the cosine of the best hit.
    pub best_key: f32,
    pub hit_point: Vector,
    pub hit_surface: Vector,
}

impl SpherePick {
    /// `Setup(from, to)`: the origin and the unit direction to `to`, no
    /// hit.
    #[must_use]
    pub fn setup(from: Vector, to: Vector) -> Self {
        let d = Vector::new(
            r(e(to.x) - e(from.x)),
            r(e(to.y) - e(from.y)),
            r(e(to.z) - e(from.z)),
        );
        let inverse = 1.0 / (e(d.x) * e(d.x) + e(d.y) * e(d.y) + e(d.z) * e(d.z)).sqrt();
        Self {
            origin: from,
            dir: Vector::new(
                r(inverse * e(d.x)),
                r(inverse * e(d.y)),
                r(inverse * e(d.z)),
            ),
            ..Self::default()
        }
    }

    /// `Test(instance, slack)` over an instance subtree's spheres in its
    /// order: a sphere hits when its cosine is above 0.5, the ray passes
    /// within `slack` of it and it is strictly nearer the ray's direction
    /// than the best hit so far, which it becomes. True when any did.
    #[allow(clippy::neg_cmp_op_on_partial_ord)]
    pub fn test(&mut self, spheres: &[PartSphere], slack: f32) -> bool {
        let mut hit = false;
        for sphere in spheres {
            let (cosine, ray, surface) = ray_sphere_closest(self.origin, self.dir, sphere);
            // FCOM 0.5 / TEST AH,0x41 / JNZ: strictly above.
            if !(e(cosine) > 0.5) {
                continue;
            }
            let key = -cosine;
            let dx = r(e(ray.x) - e(surface.x));
            let dy = r(e(ray.y) - e(surface.y));
            let dz = r(e(ray.z) - e(surface.z));
            let gap = sqrtf(e(dx) * e(dx) + e(dz) * e(dz) + e(dy) * e(dy));
            if !(gap <= slack) {
                continue;
            }
            if self.hit_count != 0 && !(key < self.best_key) {
                continue;
            }
            self.best_key = key;
            self.hit_point = ray;
            self.hit_surface = surface;
            self.hit_count += 1;
            hit = true;
        }
        hit
    }
}

/// `PickSubTarget`'s loop over the parts (the attached equipment, then the
/// collision groups): the last part whose test hit, which holds the
/// sphere nearest the ray from `from` to `to`; the default (no id) when
/// none did.
#[must_use]
pub fn pick_parts(parts: &[PickPart], from: Vector, to: Vector) -> SubTargetPick {
    let mut pick = SpherePick::setup(from, to);
    let mut out = SubTargetPick::default();
    for part in parts {
        if pick.test(&part.spheres, SUB_TARGET_PICK_SLACK) {
            out = SubTargetPick {
                sub_id: part.sub_id,
                ids: part.ids,
                count: part.count,
            };
        }
    }
    out
}
