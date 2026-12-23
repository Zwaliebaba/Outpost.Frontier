//! The noise volume of the ray-marched nebula (`nebula_volume.cpp`,
//! `GenerateNoise`): 64 texels a side, tileable, made on the CPU once. Red
//! is Perlin noise remapped by Worley noise (the clouds' base shape, four
//! cells a tile), green and blue are Worley octaves (the edges' detail,
//! eight and sixteen cells) and alpha is another Perlin noise (the colour
//! blend and the shell's displacement).

use std::sync::OnceLock;

/// The volume's side in texels (`kNoiseSize`).
pub const SIZE: usize = 64;
/// The base shape's cells a tile (`kBaseCellsPerTile`).
pub const BASE_CELLS: f64 = 4.0;
/// The detail lookup's cells a tile (`kDetailCellsPerTile`).
pub const DETAIL_CELLS: f64 = 8.0;

/// The volume and what the CPU reads of it.
#[derive(Clone, PartialEq, Eq)]
pub struct Noise {
    /// The texels, blue, green, red, alpha, rows then slices.
    texels: Vec<u8>,
    /// How many texels have each red value: the clouds' coverage is cut
    /// from it.
    histogram: [u32; 256],
}

impl std::fmt::Debug for Noise {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Noise").finish_non_exhaustive()
    }
}

/// The volume, made on the first call.
#[must_use]
pub fn noise() -> &'static Noise {
    static NOISE: OnceLock<Noise> = OnceLock::new();
    NOISE.get_or_init(Noise::generate)
}

fn hash(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^ (x >> 16)
}

fn hash3(cell: [usize; 3], seed: u32) -> u32 {
    let [x, y, z] = cell.map(|v| v as u32);
    hash(x.wrapping_add(hash(y.wrapping_add(hash(z.wrapping_add(seed))))))
}

/// A cell index wrapped into a period.
fn wrap(value: i32, period: usize) -> usize {
    value.rem_euclid(period as i32) as usize
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// The gradient of a lattice corner, one of a cube's twelve edge
/// directions, times the way to it.
fn gradient(h: u32, [x, y, z]: [f32; 3]) -> f32 {
    match h % 12 {
        0 => x + y,
        1 => -x + y,
        2 => x - y,
        3 => -x - y,
        4 => x + z,
        5 => -x + z,
        6 => x - z,
        7 => -x - z,
        8 => y + z,
        9 => -y + z,
        10 => y - z,
        _ => -y - z,
    }
}

/// Tileable gradient noise of `period` cells at a place in cells, about -1
/// to 1.
fn perlin(at: [f32; 3], period: usize, seed: u32) -> f32 {
    let cell = at.map(|v| v.floor() as i32);
    let f = [0, 1, 2].map(|i| at[i] - cell[i] as f32);
    let corner = |dx: usize, dy: usize, dz: usize| {
        let d = [dx, dy, dz];
        let h = hash3([0, 1, 2].map(|i| wrap(cell[i] + d[i] as i32, period)), seed);
        gradient(h, [0, 1, 2].map(|i| f[i] - d[i] as f32))
    };
    let [u, v, w] = f.map(|t| t * t * t * (t * (t * 6.0 - 15.0) + 10.0));
    let row = |dy, dz| lerp(corner(0, dy, dz), corner(1, dy, dz), u);
    lerp(
        lerp(row(0, 0), row(1, 0), v),
        lerp(row(0, 1), row(1, 1), v),
        w,
    )
}

/// An octave of Worley noise: one feature point in each cell.
struct Worley {
    period: usize,
    points: Vec<[f32; 3]>,
}

impl Worley {
    fn new(period: usize, seed: u32) -> Worley {
        let mut points = Vec::with_capacity(period * period * period);
        for z in 0..period {
            for y in 0..period {
                for x in 0..period {
                    let h = hash3([x, y, z], seed);
                    points.push([
                        x as f32 + (h & 0x3ff) as f32 / 1024.0,
                        y as f32 + ((h >> 10) & 0x3ff) as f32 / 1024.0,
                        z as f32 + ((h >> 20) & 0x3ff) as f32 / 1024.0,
                    ]);
                }
            }
        }
        Worley { period, points }
    }

    /// 1 at a feature point, 0 a cell away from every one, at a place in
    /// tiles.
    fn at(&self, tile: [f32; 3]) -> f32 {
        let p = tile.map(|v| v * self.period as f32);
        let cell = p.map(|v| v.floor() as i32);
        let mut best = f32::MAX;
        for dz in -1..=1 {
            for dy in -1..=1 {
                for dx in -1..=1 {
                    let c = [cell[0] + dx, cell[1] + dy, cell[2] + dz];
                    let w = c.map(|v| wrap(v, self.period));
                    let point = self.points[(w[2] * self.period + w[1]) * self.period + w[0]];
                    // The stored point is in the wrapped cell.
                    let square: f32 = (0..3)
                        .map(|i| {
                            let e = point[i] + (c[i] - w[i] as i32) as f32 - p[i];
                            e * e
                        })
                        .sum();
                    best = best.min(square);
                }
            }
        }
        1.0 - best.sqrt().clamp(0.0, 1.0)
    }
}

impl Noise {
    fn generate() -> Noise {
        let worley = [
            Worley::new(4, 0x1001),
            Worley::new(8, 0x2002),
            Worley::new(16, 0x3003),
            Worley::new(32, 0x4004),
        ];
        let mut channels = Vec::with_capacity(SIZE * SIZE * SIZE);
        let mut low = [f32::MAX; 4];
        let mut high = [f32::MIN; 4];
        for z in 0..SIZE {
            for y in 0..SIZE {
                for x in 0..SIZE {
                    // Texel centres.
                    let tile = [x, y, z].map(|v| (v as f32 + 0.5) / SIZE as f32);
                    let octave = |cells: usize, seed: u32| {
                        perlin(tile.map(|v| v * cells as f32), cells, seed)
                    };
                    let [w4, w8, w16, w32] = [0, 1, 2, 3].map(|i: usize| worley[i].at(tile));
                    let fbm = 0.5
                        + 0.5
                            * ((octave(4, 0x11) + 0.5 * octave(8, 0x22) + 0.25 * octave(16, 0x33))
                                / 1.75)
                            * 1.4;
                    let cells = 0.625 * w4 + 0.25 * w8 + 0.125 * w16;
                    let values = [
                        (fbm - (cells - 1.0)) / (2.0 - cells),
                        0.625 * w8 + 0.25 * w16 + 0.125 * w32,
                        0.625 * w16 + 0.375 * w32,
                        0.5 + 0.5 * (octave(4, 0x55) + 0.5 * octave(8, 0x66)) / 1.5 * 1.4,
                    ];
                    for i in 0..4 {
                        low[i] = low[i].min(values[i]);
                        high[i] = high[i].max(values[i]);
                    }
                    channels.push(values);
                }
            }
        }
        // Each channel stretched to the whole byte.
        let mut texels = Vec::with_capacity(channels.len() * 4);
        let mut histogram = [0; 256];
        for values in &channels {
            let [r, g, b, a] = [0, 1, 2, 3].map(|i: usize| {
                let range = high[i] - low[i];
                let part = if range > 1.0e-6 {
                    (values[i] - low[i]) / range
                } else {
                    0.5
                };
                (part.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
            });
            histogram[usize::from(r)] += 1;
            texels.extend([b, g, r, a]);
        }
        Noise { texels, histogram }
    }

    /// The texels for [`super::super::pass::ExFormat::Bgra8`].
    #[must_use]
    pub fn texels(&self) -> &[u8] {
        &self.texels
    }

    /// The volume sampled as the GPU does (linear, wrapped, texel centres
    /// at a half) at a place in tiles: red, green, blue and alpha, 0 to 1
    /// (`SampleNoiseVolume`).
    #[must_use]
    pub fn sample(&self, at: [f64; 3]) -> [f32; 4] {
        let coord = at.map(|v| v * SIZE as f64 - 0.5);
        let floor = coord.map(f64::floor);
        let part = [0, 1, 2].map(|i| coord[i] - floor[i]);
        let mut sum = [0.0; 4];
        for corner in 0..8 {
            let d = [corner & 1, (corner >> 1) & 1, (corner >> 2) & 1];
            let weight: f64 = (0..3)
                .map(|i| if d[i] == 1 { part[i] } else { 1.0 - part[i] })
                .product();
            let [x, y, z] =
                [0, 1, 2].map(|i| (floor[i] + d[i] as f64).rem_euclid(SIZE as f64) as usize % SIZE);
            let texel = ((z * SIZE + y) * SIZE + x) * 4;
            for (channel, byte) in [2, 1, 0, 3].into_iter().enumerate() {
                sum[channel] += weight * f64::from(self.texels[texel + byte]);
            }
        }
        sum.map(|v| (v / 255.0) as f32)
    }

    /// The base value where the clouds start and 1 over their ramp's width
    /// for a coverage (the part of space in clouds) and a softness (the
    /// part of a cloud that is ramp) (`CoverageRemap`).
    #[must_use]
    pub fn coverage(&self, coverage: f32, softness: f32) -> (f32, f32) {
        let coverage = coverage.clamp(0.0, 1.0);
        let softness = softness.clamp(0.02, 1.0);
        if coverage <= 0.0 {
            // Above every value: no clouds.
            return (2.0, 1.0);
        }
        let total = (SIZE * SIZE * SIZE) as f64;
        let low_target = f64::from(coverage) * total;
        let high_target = low_target * (1.0 - f64::from(softness));
        let mut above = 0.0;
        let mut low = 0;
        let mut high = None;
        for value in (0..256).rev() {
            above += f64::from(self.histogram[value]);
            if high.is_none() && above >= high_target {
                high = Some(value);
            }
            if above >= low_target {
                low = value;
                break;
            }
        }
        let low = low as f32 / 255.0;
        let high = (high.unwrap_or(255) as f32 / 255.0).max(low + 1.0 / 255.0);
        (low, 1.0 / (high - low))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_channel_spans_the_byte_and_the_volume_tiles() {
        let n = noise();
        assert_eq!(n.texels().len(), SIZE * SIZE * SIZE * 4);
        for channel in 0..4 {
            let values = n.texels().iter().skip(channel).step_by(4);
            assert_eq!(values.clone().min(), Some(&0));
            assert_eq!(values.max(), Some(&255));
        }
        let (a, b) = (n.sample([0.0, 0.3, 0.7]), n.sample([1.0, -0.7, 2.7]));
        for i in 0..4 {
            assert!((a[i] - b[i]).abs() < 1.0e-5, "{a:?} {b:?}");
        }
        // Across the tile's edge as smooth as inside it.
        let (a, b) = (n.sample([0.999, 0.5, 0.5]), n.sample([0.001, 0.5, 0.5]));
        assert!((a[0] - b[0]).abs() < 0.1);
    }

    #[test]
    fn a_texel_centre_reads_its_texel() {
        let n = noise();
        let at = |i: usize| (i as f64 + 0.5) / SIZE as f64;
        let texel = &n.texels()[((5 * SIZE + 9) * SIZE + 3) * 4..][..4];
        let s = n.sample([at(3), at(9), at(5)]);
        for (value, byte) in s.into_iter().zip([texel[2], texel[1], texel[0], texel[3]]) {
            assert!((value * 255.0 - f32::from(byte)).abs() < 1.0e-3);
        }
    }

    #[test]
    fn the_coverage_cuts_that_part_of_the_volume() {
        let n = noise();
        for coverage in [0.1, 0.4, 0.8] {
            let (low, slope) = n.coverage(coverage, 0.6);
            let inside = n
                .texels()
                .iter()
                .skip(2)
                .step_by(4)
                .filter(|&&r| f32::from(r) / 255.0 >= low)
                .count();
            let part = inside as f32 / (SIZE * SIZE * SIZE) as f32;
            assert!((part - coverage).abs() < 0.03, "{coverage}: {part}");
            assert!(slope > 1.0);
        }
        assert_eq!(n.coverage(0.0, 0.5), (2.0, 1.0));
    }
}
