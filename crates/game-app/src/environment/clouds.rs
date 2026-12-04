//! A nebula's local clouds as its load builds them (`LocalNebulaClouds*`,
//! `cli_nebula.cpp`; work package P5.8): each `[Clouds]` section of a
//! nebula file makes a puff table at the nebula detail
//! (`LocalNebulaCloudsSetDetail`, then `LocalNebulaCloudsParseIni`'s
//! `LocalNebulaCloudsRebuildBits`). Every puff draws from the client's
//! shared `rand` (D1421): its place in the clouds' sphere (three draws),
//! its size, tint, shape and pick (four), its drift (three) and, with a
//! lightning duration, its lightning phase (one). The puffs are not moved
//! or drawn here (D1724).

use game_sim::object::csys::random_inside_sphere;
use neuron_core::math::Vector;
use neuron_core::num::trunc_to_i32_via_i64;
use neuron_core::rng::CrtRand;

use super::nebula::Clouds;

/// `kCloudsRandScale`, 1/32768.
const RAND_SCALE: f64 = 3.051_757_812_5e-5;

/// `CloudsDetailFactors`: the puff count's factor (+0x08) and the puff
/// size's (+0xac) for the nebula detail `detail`.
#[must_use]
pub fn detail_factors(detail: f32) -> [f32; 2] {
    let d = f64::from(detail);
    let a = 1.0 - d;
    let count = (0.5 * a + d) as f32;
    let ease = 1.0 - a * a;
    let size = ((1.0 - ease) * f64::from(0.707_f32) + ease) as f32;
    [count, size]
}

/// One puff (a 0x58 block) as the rebuild leaves it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Puff {
    /// Its place in the clouds' sphere, about the nebula's zone.
    pub position: Vector,
    /// Its size (+0x18).
    pub size: f32,
    /// Its tint between the two puff colours (+0x0c).
    pub tint: [f32; 3],
    /// Its shape's index (+0x1c).
    pub shape: i32,
    /// Its drift (+0x44).
    pub drift: Vector,
    /// Its lightning phase (+0x38); -1 without a lightning duration.
    pub lightning_phase: f32,
}

/// A `[Clouds]` section's puff table.
#[derive(Clone, Debug, PartialEq)]
pub struct NebulaClouds {
    /// What the section read.
    pub params: Clouds,
    /// The detail factors (+0x08, +0xac).
    pub factors: [f32; 2],
    /// The puffs.
    pub puffs: Vec<Puff>,
}

impl NebulaClouds {
    /// The clouds of `params` at the nebula detail `detail`, their puffs
    /// built from `rand` (`LocalNebulaCloudsRebuildBits`).
    pub fn build(params: Clouds, detail: f32, rand: &mut CrtRand) -> Self {
        let mut clouds = NebulaClouds {
            factors: detail_factors(detail),
            params,
            puffs: Vec::new(),
        };
        clouds.rebuild(rand);
        clouds
    }

    /// `LocalNebulaCloudsRebuildBits`: `ftol(puff_count * factor + 0.5)`
    /// puffs.
    fn rebuild(&mut self, rand: &mut CrtRand) {
        let p = &self.params;
        let count =
            trunc_to_i32_via_i64(f64::from(p.puff_count) * f64::from(self.factors[0]) + 0.5);
        // +0x100: half the reach plus a puff's radius.
        let sphere = (f64::from(p.max_distance) * 0.5 + f64::from(p.puff_radius)) as f32;
        let scale = (f64::from(p.puff_radius) * f64::from(self.factors[1])) as f32;
        // The two colour slots (+0x78, +0x84): the first fills both until a
        // second comes. Without a colour key the slots are not set by the
        // reference; 0 here.
        let low = p.puff_colors.first().copied().unwrap_or([0.0; 3]);
        let high = p.puff_colors.get(1).copied().unwrap_or(low);
        let shapes = i32::try_from(p.puff_shapes.len()).unwrap_or(0);
        self.puffs.clear();
        for _ in 0..count.max(0) {
            let position = random_inside_sphere(sphere, rand);
            let mut puff = fill_puff(position, scale, low, high, &p.puff_weights, shapes, rand);
            puff.drift = random_inside_sphere(p.puff_drift, rand);
            if p.lightning_duration > 0.0 {
                // +0x9c, `lightning_gap`, which neither the constructor nor
                // the parse sets: 0 here without the key.
                let gap = f64::from(p.lightning_gap.unwrap_or(0.0));
                let r = f64::from(rand.rand()) * RAND_SCALE;
                puff.lightning_phase =
                    ((-0.800_000_011_920_929 - r * 0.699_999_988_079_071) * gap) as f32;
            }
            self.puffs.push(puff);
        }
    }
}

/// `LocalNebulaCloudsFillPuff`: the size, the tint between the colours,
/// the shape index, then the weighted pick of the shape.
fn fill_puff(
    position: Vector,
    scale: f32,
    low: [f32; 3],
    high: [f32; 3],
    weights: &[f32; 8],
    shapes: i32,
    rand: &mut CrtRand,
) -> Puff {
    let size = ((f64::from(rand.rand()) * RAND_SCALE * 0.400_000_035_762_786_87
        + 0.800_000_011_920_929)
        * f64::from(scale)) as f32;
    let d = [0, 1, 2].map(|i| high[i] - low[i]);
    let t = f64::from(rand.rand()) * RAND_SCALE;
    let py = (f64::from(d[1]) * t) as f32;
    let pz = (f64::from(d[2]) * t) as f32;
    let tint = [
        (f64::from(d[0]) * t + f64::from(low[0])) as f32,
        py + low[1],
        pz + low[2],
    ];
    let mut shape = rand.rand().wrapping_mul(shapes) / 32768;
    let pick = (f64::from(rand.rand()) * RAND_SCALE) as f32;
    let mut running = 0.0_f64;
    for (i, &w) in weights.iter().enumerate().take(shapes.max(0) as usize) {
        running += f64::from(w);
        if f64::from(pick) < running {
            shape = i32::try_from(i).unwrap_or(0);
            break;
        }
    }
    Puff {
        position,
        size,
        tint,
        shape,
        drift: Vector::new(0.0, 0.0, 0.0),
        lightning_phase: -1.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clouds(count: i32, duration: f32) -> Clouds {
        Clouds {
            puff_count: count,
            lightning_duration: duration,
            ..Clouds::default()
        }
    }

    #[test]
    fn the_detail_sets_the_count_and_size_factors() {
        assert_eq!(detail_factors(1.0), [1.0, 1.0]);
        assert_eq!(detail_factors(0.0), [0.5, 0.707]);
    }

    #[test]
    fn the_count_rounds_half_up_at_half_detail() {
        let mut rand = CrtRand::with_seed(1);
        assert_eq!(
            NebulaClouds::build(clouds(15, 0.5), 0.0, &mut rand)
                .puffs
                .len(),
            8
        );
        assert_eq!(
            NebulaClouds::build(clouds(10, 0.5), 0.0, &mut rand)
                .puffs
                .len(),
            5
        );
        assert_eq!(
            NebulaClouds::build(clouds(10, 0.5), 1.0, &mut rand)
                .puffs
                .len(),
            10
        );
    }

    #[test]
    fn a_puff_draws_ten_and_one_more_with_lightning() {
        for (duration, draws) in [(0.0, 10), (0.5, 11)] {
            let mut rand = CrtRand::with_seed(9);
            let c = NebulaClouds::build(clouds(1, duration), 1.0, &mut rand);
            let mut expect = CrtRand::with_seed(9);
            for _ in 0..draws {
                let _ = expect.rand();
            }
            assert_eq!(rand.rand(), expect.rand(), "{draws} draws");
            assert_eq!(c.puffs.len(), 1);
        }
    }

    #[test]
    fn the_pick_takes_the_first_weight_sum_above_it() {
        let mut weights = [0.0; 8];
        weights[0] = 0.25;
        weights[1] = 0.75;
        // Draws: size, tint, index, pick.
        let mut rand = CrtRand::with_seed(5);
        let mut copy = CrtRand::with_seed(5);
        let puff = fill_puff(
            Vector::new(0.0, 0.0, 0.0),
            1.0,
            [0.0; 3],
            [1.0; 3],
            &weights,
            2,
            &mut rand,
        );
        let _size = copy.rand();
        let t = f64::from(copy.rand()) * RAND_SCALE;
        let _index = copy.rand();
        let pick = (f64::from(copy.rand()) * RAND_SCALE) as f32;
        assert_eq!(puff.shape, i32::from(f64::from(pick) >= 0.25));
        assert_eq!(puff.tint[0], t as f32);
    }
}
