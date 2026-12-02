//! Common's look orientation (`LookMatrix`, `common_csys.cpp:207`).
//!
//! The values the reference keeps on the x87 stack are `f64` here; every
//! `FSTP float` is a rounding to `f32` (decision T11).

use super::types::{Matrix, Vector};

/// `LookMatrix(direction)`: an orientation whose −Z column points along
/// `direction` (a direction of length 1e-4 or less looks along −X),
/// with its side taken from the direction's own X and Y.
#[must_use]
#[allow(clippy::cast_possible_truncation)]
pub fn look_matrix(direction: Vector) -> Matrix {
    let r = |v: f64| v as f32;
    let (x, y, z) = (
        f64::from(direction.x),
        f64::from(direction.y),
        f64::from(direction.z),
    );
    let length = ((x * x + y * y) + z * z).sqrt();
    let (look_x, look_y, look_z) = if length > 1e-4 {
        let inv = -1.0 / length;
        (r(inv * x), r(inv * y), r(inv * z))
    } else {
        (1.0f32, 0.0f32, 0.0f32)
    };
    let (lx, ly, lz) = (f64::from(look_x), f64::from(look_y), f64::from(look_z));
    // `TEST AH,0x5; JP`: greater, equal or unordered keeps the direction's
    // side; only both strictly below 1e-4 take (0, 1).
    let (side_x, side_y) = if lx.abs() < 1e-4 && ly.abs() < 1e-4 {
        (0.0, 1.0)
    } else {
        (-lx, ly)
    };
    // The `* 0.0` terms are real multiplies: they carry a NaN through.
    let c0 = r(ly * 0.0 - lz * side_x);
    let c1 = r(lz * side_y - lx * 0.0);
    let c2 = r(side_x * lx - side_y * ly);
    let (c0d, c1d, c2d) = (f64::from(c0), f64::from(c1), f64::from(c2));
    let inv_n = f64::from(r(1.0 / ((c2d * c2d + c1d * c1d) + c0d * c0d).sqrt()));
    let c0n = c0d * inv_n;
    let c1n = c1d * inv_n;
    let c2n = r(c2d * inv_n);
    let c2nd = f64::from(c2n);
    let mut m = [[0.0f32; 3]; 3];
    m[2][2] = look_z;
    m[2][1] = c2n;
    m[0][0] = r(lz * c1n - c2nd * ly);
    m[1][0] = r(c2nd * lx - lz * c0n);
    m[2][0] = r(c0n * ly - c1n * lx);
    m[0][1] = r(c0n);
    m[1][1] = r(c1n);
    m[0][2] = look_x;
    m[1][2] = look_y;
    Matrix::from_rows(m)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_look_column_points_along_the_direction() {
        let m = look_matrix(Vector::new(0.0, 0.0, -5.0));
        // Column 2 is minus the unit direction.
        let rows = m.m;
        assert_eq!((rows[0][2], rows[1][2], rows[2][2]), (0.0, 0.0, 1.0));
        // A forward look along -Z with its side from (0, 1): the identity.
        assert_eq!(rows[0][0], 1.0);
        assert_eq!(rows[1][1], 1.0);
    }

    #[test]
    fn a_zero_direction_looks_along_minus_x() {
        let rows = look_matrix(Vector::new(0.0, 0.0, 0.0)).m;
        assert_eq!((rows[0][2], rows[1][2], rows[2][2]), (1.0, 0.0, 0.0));
    }
}

/// `GetDirectionMatrix(xform, target)` (`common_csys.cpp:454`): the
/// transform's rotation turned so its column 2 is the unit vector from
/// `target` back to the transform's position, columns 0 and 1 rebuilt
/// around it from the rotation's column 1 (column 0 when column 1's dot
/// with that vector truncates to a magnitude of 1 or more). Three exact
/// zero differences return the rotation unchanged.
#[must_use]
#[allow(clippy::cast_possible_truncation)]
pub fn direction_matrix(xform: &super::types::Transform, target: Vector) -> Matrix {
    let r = |v: f64| v as f32;
    let e = f64::from;
    let base = xform.rotation;
    let delta = [
        r(e(xform.translation.x) - e(target.x)),
        r(e(xform.translation.y) - e(target.y)),
        r(e(xform.translation.z) - e(target.z)),
    ];
    if delta[0] == 0.0 && delta[1] == 0.0 && delta[2] == 0.0 {
        return base;
    }
    let (dx, dy, dz) = (e(delta[0]), e(delta[1]), e(delta[2]));
    let inv_len = 1.0 / ((dz * dz + dy * dy) + dx * dx).sqrt();
    let dir = [r(dx * inv_len), r(dy * inv_len), r(inv_len * dz)];
    let (ex, ey, ez) = (e(dir[0]), e(dir[1]), e(dir[2]));
    let b = &base.m;
    let dot = (e(b[1][1]) * ey + e(b[2][1]) * ez) + e(b[0][1]) * ex;
    // `_ftol` to 64 bits, the low dword, the integer `abs`: a NaN or an
    // out-of-range value is 0x8000_0000_0000_0000, whose low dword is 0.
    let truncated = if dot.is_finite() && dot.abs() < 9.2e18 {
        (dot.trunc() as i64 as i32).unsigned_abs()
    } else {
        0
    };
    let ortho_unit = |re: [f32; 3]| {
        let along = r((e(re[2]) * ez + e(re[1]) * ey) + e(re[0]) * ex);
        let o = [
            r(e(re[0]) - e(along) * ex),
            r(e(re[1]) - e(along) * ey),
            r(e(re[2]) - e(along) * ez),
        ];
        let (ox, oy, oz) = (e(o[0]), e(o[1]), e(o[2]));
        let inv = 1.0 / ((ox * ox + oy * oy) + oz * oz).sqrt();
        [r(ox * inv), r(oy * inv), r(oz * inv)]
    };
    let (col0, col1) = if f64::from(truncated) <= 0.98 {
        let c1 = ortho_unit([b[0][1], b[1][1], b[2][1]]);
        let c0 = [
            r(e(c1[1]) * ez - e(c1[2]) * ey),
            r(e(c1[2]) * ex - e(c1[0]) * ez),
            r(e(c1[0]) * ey - e(c1[1]) * ex),
        ];
        (c0, c1)
    } else {
        let c0 = ortho_unit([b[0][0], b[1][0], b[2][0]]);
        // `Dir x Col0`, the opposite order from the other arm.
        let c1 = [
            r(e(c0[2]) * ey - e(c0[1]) * ez),
            r(e(c0[0]) * ez - e(c0[2]) * ex),
            r(e(c0[1]) * ex - e(c0[0]) * ey),
        ];
        (c0, c1)
    };
    Matrix::from_rows([
        [col0[0], col1[0], dir[0]],
        [col0[1], col1[1], dir[1]],
        [col0[2], col1[2], dir[2]],
    ])
}

#[cfg(test)]
mod direction_tests {
    use super::*;
    use crate::math::Transform;

    #[test]
    fn the_direction_matrix_points_column_2_back_at_the_position() {
        let xform = Transform::IDENTITY;
        let m = direction_matrix(&xform, Vector::new(0.0, 0.0, -2.0));
        assert_eq!(m, Matrix::IDENTITY, "already facing: unchanged columns");
        let m = direction_matrix(&xform, Vector::new(-3.0, 0.0, 0.0));
        assert_eq!([m.m[0][2], m.m[1][2], m.m[2][2]], [1.0, 0.0, 0.0]);
        assert_eq!([m.m[0][1], m.m[1][1], m.m[2][1]], [0.0, 1.0, 0.0]);
        assert_eq!([m.m[0][0], m.m[1][0], m.m[2][0]], [0.0, 0.0, -1.0]);
        // Column 1 parallel to the direction: column 0 is the reference.
        let m = direction_matrix(&xform, Vector::new(0.0, -1.0, 0.0));
        assert_eq!([m.m[0][2], m.m[1][2], m.m[2][2]], [0.0, 1.0, 0.0]);
        assert_eq!([m.m[0][0], m.m[1][0], m.m[2][0]], [1.0, 0.0, 0.0]);
        assert_eq!(
            direction_matrix(&xform, Vector::default()),
            Matrix::IDENTITY
        );
    }
}
