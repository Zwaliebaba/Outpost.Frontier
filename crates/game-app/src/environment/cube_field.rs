//! The asteroid field's near-field cube walk (`CliAsteroidDrawNearField`,
//! `cli_asteroid.cpp`; D1724, P6.8): the cubes of the field's grid
//! (`cube_size`) in front of the camera out to the fill distance, each one
//! the field's merged cube mesh under the cube's snap rotation, faded over
//! the last half cube.
//!
//! The walk is a function of the common field (its grid, rotations and
//! empty-cube frequency), the field's zone and exclusion zones, and the
//! camera. It bounds the cubes by five snapped seeds (one cube ahead of
//! the eye and the four far corners of the view at the fill distance),
//! visits every grid cube between them, and keeps a cube whose centre is
//! within the reach along the view, inside the view's side planes, inside
//! the zone, not excluded and not empty (`compute_cube_orientation`); a
//! cube past the fade start gets `((reach - depth) / half cube) *
//! max_alpha`. When the walk never met the camera's own cube, that cube is
//! added at the end with the full `max_alpha`.

use game_sim::data::asteroid::{compute_cube_id, compute_cube_orientation};
use game_sim::data::zone::Zone;
use game_sim::data::zone::exclusion::{AsteroidExclusionZoneMgr, ExcludeObjectType};
use game_sim::object::field::FieldRuntime;
use neuron_core::math::{Matrix, Transform, Vector};

/// `kDegToRad` (`0.017453292f`).
const DEG_TO_RAD: f32 = 0.017_453_292;
/// `pi / 2` as the reference's float (`1.5707964f`).
const HALF_PI: f32 = 1.570_796_4;

/// What the walk needs of the camera.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WalkCamera {
    /// The orientation's nine words (`GetOrientation`, row-major: the
    /// columns are the camera's right, up and back axes).
    pub orientation: [f32; 9],
    /// The position (`GetPosition`).
    pub position: [f32; 3],
    /// The vertical half angle in degrees (`GetFovYDeg`, slot 6).
    pub half_fov_y_deg: f32,
    /// The aspect ratio (`GetAspect`), for the Hor+ side planes of the
    /// reference build (`OUTPOST_FRONTIER_WIDESCREEN_SUPPORT`).
    pub aspect: f32,
}

/// What the walk needs of the field.
#[derive(Clone, Copy, Debug)]
pub struct WalkField<'a> {
    /// The common field: its grid, rotations and snap.
    pub common: &'a FieldRuntime,
    /// The field's zone.
    pub zone: &'a Zone,
    /// The field's exclusion zones.
    pub exclusion: Option<&'a AsteroidExclusionZoneMgr>,
    /// `[Field]`'s `cube_size`.
    pub cube_size: i32,
    /// `[Field]`'s `fill_dist` (`+0x24`).
    pub fill_dist: i32,
    /// The asteroid detail's scale (`+0x230`, `CliAsteroidApplyDetail`).
    pub detail_scale: f32,
    /// `[Field]`'s `empty_cube_frequency` (`+0x28`).
    pub empty_cube_frequency: f32,
    /// `[Field]`'s `max_alpha` (`+0xcc`).
    pub max_alpha: f32,
    /// Under the volumetric nebula the fill distance and the fade band in
    /// place of the field's (P6.4).
    pub extended: Option<crate::environment::replaced::ExtendedFill>,
}

/// One cube to draw: the cube's frame (its snap rotation at the cube's
/// centre) and the material's alpha.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CubeDraw {
    /// The cube's id (`compute_cube_id`).
    pub id: u32,
    /// The cube's frame in the world.
    pub transform: Transform,
    /// The material's alpha: `max_alpha`, or less in the fade band.
    pub alpha: f32,
}

/// The walk's outcome: the cubes in draw order and how many grid cubes it
/// visited (`G_AsteroidCubesVisited`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CubeWalk {
    /// The cubes to draw, in the walk's order.
    pub cubes: Vec<CubeDraw>,
    /// The grid cubes visited.
    pub visited: u32,
}

fn e(v: f32) -> f64 {
    f64::from(v)
}

#[allow(clippy::cast_possible_truncation)]
fn r(v: f64) -> f32 {
    v as f32
}

/// `AsteroidScale`: each component `float(component * s)`.
fn scale(v: Vector, s: f64) -> Vector {
    Vector::new(r(e(v.x) * s), r(e(v.y) * s), r(e(v.z) * s))
}

fn add(a: Vector, b: Vector) -> Vector {
    Vector::new(a.x + b.x, a.y + b.y, a.z + b.z)
}

fn sub(a: Vector, b: Vector) -> Vector {
    Vector::new(a.x - b.x, a.y - b.y, a.z - b.z)
}

/// `AsteroidPlaneDot`: `(d.x*v.x + d.z*v.z) + d.y*v.y` in double.
fn plane_dot(d: Vector, v: Vector) -> f64 {
    (e(d.x) * e(v.x) + e(d.z) * e(v.z)) + e(d.y) * e(v.y)
}

/// MSVCRT `_ftol`: truncation toward zero.
#[allow(clippy::cast_possible_truncation)]
fn ftol(x: f64) -> i32 {
    neuron_core::num::trunc_to_i32(x)
}

/// `AsteroidCubeCoord`: a snapped coordinate above 0 gets `+ 0.1f`,
/// anything else `- 0.1f`, then `_ftol`.
fn cube_coord(v: f32) -> i32 {
    if v > 0.0 {
        ftol(e(v) + e(0.1_f32))
    } else {
        ftol(e(v) - e(0.1_f32))
    }
}

/// `AsteroidExtend`: below the minimum replaces it, otherwise above the
/// maximum replaces that.
fn extend(v: i32, min: &mut i32, max: &mut i32) {
    if v < *min {
        *min = v;
    } else if v > *max {
        *max = v;
    }
}

/// The cube's frequency and whether it is kept: `empty_cube_frequency`,
/// replaced by the exclusion's distance when one is written and the cube
/// is not excluded (`is_excluded`, `EOT_CliAsteroid`).
fn frequency(field: &WalkField<'_>, pos: Vector) -> (f32, bool) {
    let mut freq = field.empty_cube_frequency;
    let mut kept = true;
    if let Some(mgr) = field.exclusion {
        let mut dist = -1.0_f32;
        kept = !mgr.is_excluded(pos, ExcludeObjectType::CliAsteroid, &mut dist);
        if kept && dist >= 0.0 {
            freq = dist;
        }
    }
    (freq, kept)
}

/// `CliAsteroidDrawNearField`'s walk (without its draw): the cubes to
/// draw for `camera`, in the reference's order. The negated comparisons
/// keep the reference's tests, which pass an unordered value.
#[must_use]
#[allow(clippy::neg_cmp_op_on_partial_ord)]
pub fn walk(field: &WalkField<'_>, camera: &WalkCamera) -> CubeWalk {
    let mut out = CubeWalk::default();
    let cube_size = field.cube_size;
    if cube_size <= 0 {
        return out;
    }
    let o = camera.orientation;
    // Slot 6 in radians, and the Hor+ horizontal half angle of the
    // reference build: atan(tan(fovy) * aspect).
    let fov_y = r(e(camera.half_fov_y_deg) * e(DEG_TO_RAD));
    let half_fov_x = r((e(fov_y).tan() * e(camera.aspect)).atan());
    let angle_x = e(HALF_PI) - e(half_fov_x);
    let angle_y = e(HALF_PI) - e(fov_y);
    let (sin_x, cos_x) = (r(angle_x.sin()), r(angle_x.cos()));
    let (sin_y, cos_y) = (r(angle_y.sin()), r(angle_y.cos()));

    let col0 = Vector::new(o[0], o[3], o[6]);
    let col1 = Vector::new(o[1], o[4], o[7]);
    let col2 = Vector::new(o[2], o[5], o[8]);
    let cam_pos = Vector::new(camera.position[0], camera.position[1], camera.position[2]);
    let eye = cam_pos;

    let back_x = scale(col2, e(cos_x));
    let d0 = sub(scale(col0, -e(sin_x)), back_x);
    let d1 = sub(scale(col0, e(sin_x)), back_x);
    let back_y = scale(col2, e(cos_y));
    let d2 = sub(scale(col1, -e(sin_y)), back_y);
    let d3 = sub(scale(col1, e(sin_y)), back_y);

    #[allow(clippy::cast_precision_loss)]
    let cube_f = cube_size as f32;
    let margin = r(f64::from(cube_size) * e(1.25_f32));
    let near_pt = add(eye, scale(col2, e(margin)));

    let tan_x = r(e(half_fov_x).tan());
    let tan_y = r(e(fov_y).tan());
    let fill = field.extended.map_or_else(
        || f64::from(field.fill_dist) * e(field.detail_scale),
        |x| x.fill,
    );
    let ext_x = ftol(e(tan_x) * fill);
    let ext_y = ftol(e(tan_y) * fill);

    let common = field.common;
    let seed = common.closest_cube_pos(add(scale(col2, e(cube_f)), eye));
    let (mut min_x, mut max_x) = (cube_coord(seed.x), cube_coord(seed.x));
    let (mut min_y, mut max_y) = (cube_coord(seed.y), cube_coord(seed.y));
    let (mut min_z, mut max_z) = (cube_coord(seed.z), cube_coord(seed.z));

    let neg_z = Vector::new(-col2.x, -col2.y, -col2.z);
    let far_centre = add(scale(neg_z, fill), eye);
    #[allow(clippy::cast_precision_loss)]
    let lat_x = scale(col0, f64::from(ext_x));
    #[allow(clippy::cast_precision_loss)]
    let lat_y = scale(col1, f64::from(ext_y));
    let far_xp = add(far_centre, lat_x);
    let far_xm = sub(far_centre, lat_x);
    for s in [
        add(far_xp, lat_y),
        sub(far_xp, lat_y),
        sub(far_xm, lat_y),
        add(far_xm, lat_y),
    ] {
        let snapped = common.closest_cube_pos(s);
        extend(cube_coord(snapped.x), &mut min_x, &mut max_x);
        extend(cube_coord(snapped.y), &mut min_y, &mut max_y);
        extend(cube_coord(snapped.z), &mut min_z, &mut max_z);
    }

    let half_cube = r(f64::from(cube_size) * e(0.5_f32));
    let reach_d = fill + e(margin);
    let reach = r(reach_d);
    let fade_band = field.extended.map_or(e(half_cube), |x| x.band);
    let fade_start = r(reach_d - fade_band);

    let player_snapped = common.closest_cube_pos(cam_pos);
    let player_id = compute_cube_id([player_snapped.x, player_snapped.y, player_snapped.z]);
    let mut player_seen = false;

    let mut x = min_x;
    while x <= max_x {
        let mut y = min_y;
        while y <= max_y {
            let mut z = min_z;
            while z <= max_z {
                #[allow(clippy::cast_precision_loss)]
                let pos = common.closest_cube_pos(Vector::new(x as f32, y as f32, z as f32));
                let delta = sub(pos, near_pt);
                out.visited += 1;
                z += cube_size;

                // The plane test (always on in the reference).
                let depth = plane_dot(neg_z, delta).abs();
                if depth > e(reach) {
                    continue;
                }
                let inv = 1.0 / depth;
                let slope_x = plane_dot(delta, col0) * inv;
                if !(e(tan_x) >= slope_x.abs()) {
                    let plane = if slope_x > 0.0 { d0 } else { d1 };
                    if plane_dot(plane, delta) < 0.0 {
                        continue;
                    }
                }
                let slope_y = plane_dot(delta, col1) * inv;
                if !(e(tan_y) >= slope_y.abs()) {
                    let plane = if slope_y > 0.0 { d2 } else { d3 };
                    if plane_dot(plane, delta) < 0.0 {
                        continue;
                    }
                }

                if !(field.zone.immersion(pos) > e(0.001_f32)) {
                    continue;
                }
                let (freq, kept) = frequency(field, pos);
                let id = compute_cube_id([pos.x, pos.y, pos.z]);
                if id == 0 || !kept {
                    continue;
                }
                if id == player_id {
                    player_seen = true;
                }
                let mut orient = Matrix::IDENTITY;
                if !compute_cube_orientation(id, &mut orient, &common.field.rotations, freq) {
                    continue;
                }
                let alpha = if e(fade_start) < depth {
                    let mut a = ((e(reach) - depth) / fade_band) * e(field.max_alpha);
                    if a > e(field.max_alpha) {
                        a = e(field.max_alpha);
                    } else if a < 0.0 {
                        a = 0.0;
                    }
                    if a <= e(0.001_f32) {
                        continue;
                    }
                    r(a)
                } else {
                    field.max_alpha
                };
                out.cubes.push(CubeDraw {
                    id,
                    transform: Transform::new(orient, pos),
                    alpha,
                });
            }
            y += cube_size;
        }
        x += cube_size;
    }

    if !player_seen && player_id != 0 && field.zone.immersion(player_snapped) > e(0.001_f32) {
        let (freq, kept) = frequency(field, player_snapped);
        let mut orient = Matrix::IDENTITY;
        if kept && compute_cube_orientation(player_id, &mut orient, &common.field.rotations, freq) {
            out.cubes.push(CubeDraw {
                id: player_id,
                transform: Transform::new(orient, player_snapped),
                alpha: field.max_alpha,
            });
        }
    }
    out
}
