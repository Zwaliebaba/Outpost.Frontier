//! Frame helpers of Common the object model uses: `LookMatrix`
//! (`common_csys.cpp:207`), `RandomVector` (`common_misc.cpp:481`),
//! `random_inside_sphere` (`common_misc.cpp:527`), `random_inside_ring`
//! (`common_misc.cpp:601`) and
//! `RotateWorldToObjectSpace` (`common_cobject_internal.h`),
//! `Csys_interpolate` (`common_csys.cpp:676`) and `GetDirectionMatrix`
//! (`common_csys.cpp:454`).

use neuron_core::math::{
    Matrix, Transform, Vector, matrix_to_quaternion, quat_slerp, quaternion_to_matrix,
    transpose_transform,
};
use neuron_core::rng::CrtRand;

fn e(v: f32) -> f64 {
    f64::from(v)
}

fn r(v: f64) -> f32 {
    v as f32
}

/// `LookMatrix(direction)`: an orientation whose −Z column points along
/// `direction` (the third column is minus the normalised direction); a
/// direction shorter than 1e-4 looks along (1, 0, 0).
#[must_use]
pub fn look_matrix(direction: Vector) -> Matrix {
    let (x, y, z) = (e(direction.x), e(direction.y), e(direction.z));
    let length = ((x * x + y * y) + z * z).sqrt();
    let (look_x, look_y, look_z) = if length > 1e-4 {
        let inv = -1.0 / length;
        (r(inv * x), r(inv * y), r(inv * z))
    } else {
        (1.0f32, 0.0f32, 0.0f32)
    };
    let (side_x, side_y) = if !(e(look_x).abs() < 1e-4) || !(e(look_y).abs() < 1e-4) {
        (-e(look_x), e(look_y))
    } else {
        (0.0, 1.0)
    };
    let c0 = r(e(look_y) * 0.0 - e(look_z) * side_x);
    let c1 = r(e(look_z) * side_y - e(look_x) * 0.0);
    let c2 = r(side_x * e(look_x) - side_y * e(look_y));
    let inv_n = r(1.0 / ((e(c2) * e(c2) + e(c1) * e(c1)) + e(c0) * e(c0)).sqrt());
    let c0n = e(c0) * e(inv_n);
    let c1n = e(c1) * e(inv_n);
    let c2n = r(e(c2) * e(inv_n));
    let mut m = [[0.0f32; 3]; 3];
    m[2][2] = look_z;
    m[2][1] = c2n;
    m[0][0] = r(e(look_z) * c1n - e(c2n) * e(look_y));
    m[1][0] = r(e(c2n) * e(look_x) - e(look_z) * c0n);
    m[2][0] = r(c0n * e(look_y) - c1n * e(look_x));
    m[0][1] = r(c0n);
    m[1][1] = r(c1n);
    m[0][2] = look_x;
    m[1][2] = look_y;
    Matrix::from_rows(m)
}

/// `RandomVector(radius)`: three `rand() - 0x3fff` draws scaled to the
/// radius (no rejection; three equal draws of 0x3fff divide by zero, as in
/// the reference).
#[must_use]
pub fn random_vector(radius: f32, rng: &mut CrtRand) -> Vector {
    let x = (rng.rand() - 0x3fff) as f32;
    let y = (rng.rand() - 0x3fff) as f32;
    let z = f64::from(rng.rand() - 0x3fff);
    let scale = e(radius) / (z * z + e(y) * e(y) + e(x) * e(x)).sqrt();
    Vector::new(r(e(x) * scale), r(e(y) * scale), r(scale * z))
}

/// `random_inside_sphere(|velocity|)`: the angular velocity
/// `StarSystem::create_mine` and `create_counter_measure` give the new
/// object; the length is `(x*x + y*y) + z*z` rooted and stored as a float.
#[must_use]
pub fn launch_spin(velocity: Vector, rng: &mut CrtRand) -> Vector {
    let (x, y, z) = (
        f64::from(velocity.x),
        f64::from(velocity.y),
        f64::from(velocity.z),
    );
    let speed = (x * x + y * y + z * z).sqrt() as f32;
    random_inside_sphere(speed, rng)
}

/// `random_inside_sphere(radius)` (`Common/common_misc.cpp:527`): three
/// draws; the radius is `u1^(1/3) * radius` (stored), `cos(theta) = 2 u2 -
/// 1` (stored; the sine is taken of the unrounded value's arc cosine),
/// `phi = u3 * 2 pi`, and the result `(sin(phi) S, cos(theta) R', cos(phi)
/// S)` with `S = sin(theta) R'` stored.
#[must_use]
pub fn random_inside_sphere(radius: f32, rng: &mut CrtRand) -> Vector {
    // `GRandUnitScale` (1/32768) and `GRandTwoPi` (2 pi rounded through a
    // float).
    const UNIT: f64 = 3.051_757_812_5e-5;
    const TWO_PI: f64 = 6.283_185_482_025_146_5;
    let u1 = f64::from(rng.rand()) * UNIT;
    let scaled = r(u1.powf(1.0 / 3.0) * e(radius));
    let cos_raw = f64::from(rng.rand()) * UNIT * 2.0 - 1.0;
    let cos_theta = r(cos_raw);
    let sin_scaled = r(cos_raw.acos().sin() * e(scaled));
    let phi = f64::from(rng.rand()) * UNIT * TWO_PI;
    Vector::new(
        r(phi.sin() * e(sin_scaled)),
        r(e(cos_theta) * e(scaled)),
        r(phi.cos() * e(sin_scaled)),
    )
}

/// `random_inside_ring(outer, inner, half_height)`
/// (`Common/common_misc.cpp:601`): three draws; the radius
/// `sqrt(u1) * (outer - inner) + inner` (stored), the height
/// `(h - (-h)) * u2 + (-h)` and `phi = u3 * 2 pi`; the result
/// `(sin(phi) R, height, cos(phi) R)` around the y axis. The x87 `FSIN` and
/// `FCOS` are `f64`'s (D879).
#[must_use]
pub fn random_inside_ring(outer: f32, inner: f32, half_height: f32, rng: &mut CrtRand) -> Vector {
    const UNIT: f64 = 3.051_757_812_5e-5;
    const TWO_PI: f64 = 6.283_185_482_025_146_5;
    let u1 = f64::from(rng.rand()) * UNIT;
    let scaled = r(u1.sqrt() * (e(outer) - e(inner)) + e(inner));
    let neg_half = -half_height;
    let t = f64::from(rng.rand()) * UNIT;
    let phi = f64::from(rng.rand()) * UNIT * TWO_PI;
    Vector::new(
        r(phi.sin() * e(scaled)),
        r((e(half_height) - e(neg_half)) * t + e(neg_half)),
        r(phi.cos() * e(scaled)),
    )
}

/// `RotateWorldToObjectSpace(orientation, v)`: the transposed orientation
/// applied to `v` (`TransformMatrix` of the transpose).
#[must_use]
pub fn rotate_world_to_object(orientation: &Matrix, v: Vector) -> Vector {
    transpose_transform(orientation, v)
}

/// `Csys_interpolate(a, b, t)`: the position moved `t` of the way from
/// `a`'s to `b`'s, rounded where the reference's x87 code stores to
/// `float` (the z difference and `dx * t`, then each component), and the
/// orientation slerped between the two as quaternions.
#[must_use]
pub fn csys_interpolate(a: &Transform, b: &Transform, t: f32) -> Transform {
    let (pa, pb) = (a.translation, b.translation);
    let dx = e(pb.x) - e(pa.x);
    let dy = e(pb.y) - e(pa.y);
    let dz = r(e(pb.z) - e(pa.z));
    let dx_t = r(dx * e(t));
    let translation = Vector {
        x: r(e(dx_t) + e(pa.x)),
        y: r(dy * e(t) + e(pa.y)),
        z: r(e(dz) * e(t) + e(pa.z)),
    };
    let qb = matrix_to_quaternion(&b.rotation);
    let qa = matrix_to_quaternion(&a.rotation);
    let q = quat_slerp(&qa, &qb, t);
    Transform {
        rotation: quaternion_to_matrix(&q),
        translation,
    }
}

/// `GetDirectionMatrix(xform, target)`: the transform's rotation turned so
/// that its third column is the unit vector from `target` back to the
/// transform's position, the other two columns rebuilt around it from the
/// rotation's second column (or its first, when the second's dot with the
/// direction truncates to a non-zero integer). Three exact zeros of the
/// difference keep the rotation.
#[must_use]
pub fn direction_matrix(xform: &Transform, target: Vector) -> Matrix {
    let base = xform.rotation.m;
    let p = xform.translation;
    let delta = Vector::new(p.x - target.x, p.y - target.y, p.z - target.z);
    // `TEST AH,0x44; JP`: unordered goes on to the rebuild.
    #[allow(clippy::float_cmp)]
    if delta.x == 0.0 && delta.y == 0.0 && delta.z == 0.0 {
        return xform.rotation;
    }
    let (dx, dy, dz) = (e(delta.x), e(delta.y), e(delta.z));
    let inv_len = 1.0 / ((dz * dz + dy * dy) + dx * dx).sqrt();
    let dir = [r(dx * inv_len), r(dy * inv_len), r(inv_len * dz)];
    let (dir_x, dir_y, dir_z) = (e(dir[0]), e(dir[1]), e(dir[2]));
    let dot = (e(base[1][1]) * dir_y + e(base[2][1]) * dir_z) + e(base[0][1]) * dir_x;
    // `_ftol` (64 bits, the low dword) and the integer `abs`.
    let truncated = neuron_core::num::trunc_to_i32_via_i64(dot).wrapping_abs();
    let ortho_unit = |reference: [f32; 3]| {
        let along =
            r((e(reference[2]) * dir_z + e(reference[1]) * dir_y) + e(reference[0]) * dir_x);
        let o = [
            r(e(reference[0]) - e(along) * dir_x),
            r(e(reference[1]) - e(along) * dir_y),
            r(e(reference[2]) - e(along) * dir_z),
        ];
        let (ox, oy, oz) = (e(o[0]), e(o[1]), e(o[2]));
        let inv = 1.0 / ((ox * ox + oy * oy) + oz * oz).sqrt();
        [r(ox * inv), r(oy * inv), r(oz * inv)]
    };
    let (col0, col1) = if f64::from(truncated) <= 0.98 {
        let col1 = ortho_unit([base[0][1], base[1][1], base[2][1]]);
        let (c1x, c1y, c1z) = (e(col1[0]), e(col1[1]), e(col1[2]));
        let col0 = [
            r(c1y * dir_z - c1z * dir_y),
            r(c1z * dir_x - c1x * dir_z),
            r(c1x * dir_y - c1y * dir_x),
        ];
        (col0, col1)
    } else {
        let col0 = ortho_unit([base[0][0], base[1][0], base[2][0]]);
        let (c0x, c0y, c0z) = (e(col0[0]), e(col0[1]), e(col0[2]));
        let col1 = [
            r(c0z * dir_y - c0y * dir_z),
            r(c0x * dir_z - c0z * dir_x),
            r(c0y * dir_x - c0x * dir_y),
        ];
        (col0, col1)
    };
    Matrix::from_rows([
        [col0[0], col1[0], dir[0]],
        [col0[1], col1[1], dir[1]],
        [col0[2], col1[2], dir[2]],
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_direction_matrix_turns_its_third_column_away_from_the_target() {
        let xform = Transform::new(Matrix::IDENTITY, Vector::new(0.0, 0.0, 10.0));
        let m = direction_matrix(&xform, Vector::ZERO);
        // The third column points from the target back to the position.
        assert_eq!([m.m[0][2], m.m[1][2], m.m[2][2]], [0.0, 0.0, 1.0]);
        // Column 1 kept from the identity's (its dot truncates to 0 ... 0.98),
        // column 0 their cross product.
        assert_eq!([m.m[0][1], m.m[1][1], m.m[2][1]], [0.0, 1.0, 0.0]);
        assert_eq!([m.m[0][0], m.m[1][0], m.m[2][0]], [1.0, 0.0, 0.0]);
        // At the target itself the rotation stays.
        let same = direction_matrix(&xform, Vector::new(0.0, 0.0, 10.0));
        assert_eq!(same, Matrix::IDENTITY);
    }

    #[test]
    fn the_direction_matrix_takes_column_0_when_column_1_is_along_the_direction() {
        // Looking along y: the identity's column 1 is the direction itself.
        let xform = Transform::new(Matrix::IDENTITY, Vector::new(0.0, 5.0, 0.0));
        let m = direction_matrix(&xform, Vector::ZERO);
        assert_eq!([m.m[0][2], m.m[1][2], m.m[2][2]], [0.0, 1.0, 0.0]);
        assert_eq!([m.m[0][0], m.m[1][0], m.m[2][0]], [1.0, 0.0, 0.0]);
        // Column 1 = direction x column 0 = (0, 0, -1).
        assert_eq!([m.m[0][1], m.m[1][1], m.m[2][1]], [0.0, 0.0, -1.0]);
    }

    #[test]
    fn look_matrix_points_minus_z_along_the_direction() {
        let m = look_matrix(Vector::new(0.0, 0.0, -10.0));
        assert_eq!(m, Matrix::IDENTITY);
        let m = look_matrix(Vector::new(1.0, 0.0, 0.0));
        assert_eq!((m.m[0][2], m.m[1][2], m.m[2][2]), (-1.0, 0.0, 0.0));
        let degenerate = look_matrix(Vector::ZERO);
        assert_eq!(degenerate.m[0][2], 1.0);
    }

    #[test]
    fn random_inside_sphere_draws_three_and_stays_inside() {
        let mut rng = CrtRand::with_seed(7);
        let mut copy = rng.clone();
        let v = random_inside_sphere(5.0, &mut rng);
        for _ in 0..3 {
            let _ = copy.rand();
        }
        assert_eq!(rng, copy);
        let len = (e(v.x) * e(v.x) + e(v.y) * e(v.y) + e(v.z) * e(v.z)).sqrt();
        assert!(len <= 5.0 + 1e-5, "{len}");
        assert_eq!(random_inside_sphere(0.0, &mut rng), Vector::ZERO);
    }

    #[test]
    fn random_vector_has_the_radius() {
        let mut rng = CrtRand::with_seed(7);
        let v = random_vector(2.0, &mut rng);
        let len = (e(v.x) * e(v.x) + e(v.y) * e(v.y) + e(v.z) * e(v.z)).sqrt();
        assert!((len - 2.0).abs() < 1e-5);
    }

    #[test]
    fn interpolation_moves_the_position_and_turns_the_orientation() {
        let a = Transform::IDENTITY;
        let mut b = Transform::IDENTITY;
        b.translation = Vector::new(2.0, 4.0, -8.0);
        // A quarter turn about z.
        b.rotation = Matrix::from_rows([[0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]]);
        let mid = super::csys_interpolate(&a, &b, 0.5);
        assert_eq!(mid.translation, Vector::new(1.0, 2.0, -4.0));
        let m = mid.rotation.m;
        assert!((m[0][0] - core::f32::consts::FRAC_1_SQRT_2).abs() < 1e-6);
        assert!((m[2][2] - 1.0).abs() < 1e-6);
        let end = super::csys_interpolate(&a, &b, 1.0);
        assert_eq!(end.translation, b.translation);
    }
}
