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
