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
    /// Its lightning phase (+0x38), the drift timer; -1 without a
    /// lightning duration.
    pub lightning_phase: f32,
    /// `+0x50`: active; `+0x51`: hidden.
    pub active: bool,
    pub hidden: bool,
    /// `+0x20`: the drift's anchor; `+0x2c`: its direction.
    pub anchor: Vector,
    pub drift_dir: Vector,
    /// `+0x3c`, `+0x40`: the drift's randoms.
    pub wisp: f32,
    pub phase: f32,
    /// `+0x54`: the depth in the view the draw last gave it.
    pub key: f32,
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
    /// `+0x100`: the clouds' sphere, half the reach plus a puff's radius.
    pub sphere: f32,
    /// `+0xbc`: the near-fade reach; `+0xb8`: the centre's distance ahead.
    pub near_reach: f32,
    pub ahead: f32,
    /// `+0xf4`: the clouds' centre, ahead of the camera.
    pub centre: Vector,
    /// `+0xe0`: the fade; `+0x10`: the puffs allowed; `+0x14`: active.
    pub fade: f32,
    pub budget: i32,
    pub active: i32,
}

/// `+0x104`, `+0x108`, `+0x10c`: the constructor's visibilities of full
/// fade, of the whole budget and of an unchecked respawn.
const FULL_VISIBILITY: f32 = 0.1;
const BUDGET_VISIBILITY: f32 = 0.3;
const ACCEPT_VISIBILITY: f32 = 0.3;
/// `kCloudsCullSlack`, `kCloudsExclusionDepth`, `kCloudsDriftSpan`,
/// `kCloudsDriftBase`, `kCloudsTwoPi`, `kCloudsDriftSpeed`.
const CULL_SLACK: f32 = 1.02;
const EXCLUSION_DEPTH: f32 = 0.9;
const DRIFT_SPAN: f64 = 0.699_999_988_079_071;
const DRIFT_BASE: f64 = -0.800_000_011_920_929;
const TWO_PI: f64 = 6.283_185_482_025_146_5;
const DRIFT_SPEED: f32 = 5.0;

/// What one frame's update of the clouds reads.
pub struct CloudsFrame<'a> {
    /// The camera's transform (`GetOrientation`) and position.
    pub camera: &'a neuron_core::math::Transform,
    pub camera_pos: [f32; 3],
    pub dt: f32,
    /// The nebula's fog amount (`+0x294`).
    pub visibility: f32,
    /// The nebula's zone (`+0xc4`) and its exclusion manager.
    pub zone: &'a game_sim::data::zone::Zone,
    pub exclusions: Option<&'a game_sim::data::zone::exclusion::NebulaExclusionZoneMgr>,
}

impl NebulaClouds {
    /// The clouds of `params` at the nebula detail `detail`, their puffs
    /// built from `rand` (`LocalNebulaCloudsRebuildBits`).
    pub fn build(params: Clouds, detail: f32, rand: &mut CrtRand) -> Self {
        let mut clouds = NebulaClouds {
            factors: detail_factors(detail),
            params,
            puffs: Vec::new(),
            sphere: 0.0,
            near_reach: 0.0,
            ahead: 0.0,
            centre: Vector::new(0.0, 0.0, 0.0),
            fade: 0.0,
            budget: 0,
            active: 0,
        };
        clouds.rebuild(rand);
        clouds.near_reach = near_reach(clouds.sphere, &clouds.params);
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
        self.sphere = sphere;
        self.budget = count.max(0);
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
            puff.active = true;
            self.puffs.push(puff);
        }
    }
}

impl NebulaClouds {
    /// `LocalNebulaCloudsUpdate(camera, dt, visibility, manager)`: the
    /// budget and fade from the visibility, the centre ahead of the camera,
    /// the puffs past the cull radius dropped, the table sorted by the
    /// draw's depth keys, then each puff respawned (while under the
    /// budget), drifted and moved, its draws from the shared `rand`.
    pub fn update(&mut self, f: &CloudsFrame<'_>, rand: &mut CrtRand) {
        let count = i32::try_from(self.puffs.len()).unwrap_or(i32::MAX);
        let budget = trunc_to_i32_via_i64(
            f64::from(f.visibility) / f64::from(BUDGET_VISIBILITY) * f64::from(count),
        );
        self.budget = budget.clamp(0, count);
        self.fade = if f.visibility > FULL_VISIBILITY {
            1.0
        } else if f.visibility <= 0.0 {
            0.0
        } else {
            f.visibility / FULL_VISIBILITY
        };
        let radius = self.sphere;
        let ahead = (f64::from(self.near_reach) + f64::from(radius)) as f32;
        self.ahead = ahead;
        let cull = (f64::from(radius) * f64::from(radius) * f64::from(CULL_SLACK)) as f32;
        self.centre = neuron_core::math::transform_xform(f.camera, Vector::new(0.0, 0.0, -ahead));
        let mut active = 0;
        let fade = self.fade;
        let centre = self.centre;
        for p in &mut self.puffs {
            if fade <= 0.0 {
                p.active = false;
                p.hidden = true;
            }
            if !p.active {
                continue;
            }
            let d = [
                f64::from(centre.x) - f64::from(p.position.x),
                f64::from(centre.y) - f64::from(p.position.y),
                f64::from(centre.z) - f64::from(p.position.z),
            ];
            if d[2] * d[2] + d[1] * d[1] + d[0] * d[0] > f64::from(cull) {
                p.active = false;
                p.hidden = true;
            } else {
                active += 1;
            }
        }
        let range = self.params.llight_range;
        let mut nearest = (f64::from(range) * f64::from(range)) as f32;
        // The bubble sort, descending by the key.
        if self.puffs.len() > 1 {
            loop {
                let mut swaps = 0;
                for j in 1..self.puffs.len() {
                    if self.puffs[j - 1].key < self.puffs[j].key {
                        self.puffs.swap(j - 1, j);
                        swaps += 1;
                    }
                }
                if swaps == 0 {
                    break;
                }
            }
        }
        let period = self.params.lightning_duration;
        let restart = self.params.lightning_gap.unwrap_or(0.0);
        let drift_radius = self.params.puff_drift;
        let cam = f.camera_pos;
        for p in &mut self.puffs {
            if !p.active && active < self.budget {
                let on = crate::explosion::random_on_unit_sphere(rand);
                let sz = (f64::from(radius) * f64::from(on.z)) as f32;
                p.position = Vector::new(
                    (f64::from(radius) * f64::from(on.x) + f64::from(centre.x)) as f32,
                    (f64::from(radius) * f64::from(on.y) + f64::from(centre.y)) as f32,
                    (f64::from(sz) + f64::from(centre.z)) as f32,
                );
                p.drift = random_inside_sphere(drift_radius, rand);
                let accept = f.visibility >= ACCEPT_VISIBILITY
                    || (f.zone.immersion(p.position) as f32) > 0.0;
                if accept {
                    active += 1;
                    p.active = true;
                    p.hidden = false;
                    if let Some(mgr) = f.exclusions
                        && let Some((_, depth)) = mgr.is_in_exclusion_zone(p.position, true)
                        && depth > EXCLUSION_DEPTH
                    {
                        p.hidden = true;
                    }
                }
            }
            if !p.active || p.hidden {
                continue;
            }
            if period > 0.0 {
                let old = p.lightning_phase;
                p.lightning_phase = (f64::from(f.dt) + f64::from(old)) as f32;
                if old >= 0.0 {
                    if range > 0.0 {
                        let a = [0, 1, 2].map(|i| {
                            f64::from([p.anchor.x, p.anchor.y, p.anchor.z][i]) - f64::from(cam[i])
                        });
                        let dist = a[2] * a[2] + a[1] * a[1] + a[0] * a[0];
                        if dist < f64::from(nearest) {
                            nearest = dist as f32;
                        }
                    }
                    if p.lightning_phase > period {
                        let r = f64::from(rand.rand());
                        p.lightning_phase = ((DRIFT_BASE - r * RAND_SCALE * DRIFT_SPAN)
                            * f64::from(restart))
                            as f32;
                    }
                } else if p.lightning_phase >= 0.0 {
                    p.anchor = p.position;
                    let to_anchor = Vector::new(
                        p.anchor.x - cam[0],
                        p.anchor.y - cam[1],
                        p.anchor.z - cam[2],
                    );
                    let look = neuron_core::math::look_matrix(to_anchor);
                    let angle = f64::from(rand.rand()) * RAND_SCALE * TWO_PI;
                    let in_plane = Vector::new(angle.cos() as f32, angle.sin() as f32, 0.0);
                    let dir = neuron_core::math::transform_matrix(&look, in_plane);
                    let len = (f64::from(dir.x) * f64::from(dir.x)
                        + f64::from(dir.y) * f64::from(dir.y)
                        + f64::from(dir.z) * f64::from(dir.z))
                    .sqrt();
                    let scale = f64::from(DRIFT_SPEED) / len;
                    p.drift_dir = Vector::new(
                        (scale * f64::from(dir.x)) as f32,
                        (scale * f64::from(dir.y)) as f32,
                        (scale * f64::from(dir.z)) as f32,
                    );
                    p.phase = (f64::from(rand.rand()) * RAND_SCALE) as f32;
                }
                if p.lightning_phase >= 0.0 {
                    let a = (f64::from(rand.rand()) * RAND_SCALE) as f32;
                    let b = f64::from(rand.rand());
                    p.wisp = (b * f64::from(a) * RAND_SCALE) as f32;
                }
            }
            let dt = f64::from(f.dt);
            let step_z = (dt * f64::from(p.drift.z)) as f32;
            p.position = Vector::new(
                (dt * f64::from(p.drift.x) + f64::from(p.position.x)) as f32,
                (dt * f64::from(p.drift.y) + f64::from(p.position.y)) as f32,
                (f64::from(step_z) + f64::from(p.position.z)) as f32,
            );
        }
        let _ = nearest;
        self.active = active;
    }

    /// `LocalNebulaCloudsRegenExcluded(manager)` (a camera cut, at the
    /// draw): the puffs past the budget hidden, the others placed afresh
    /// about the centre with a new drift, hidden outside the zone or deep
    /// in an exclusion zone.
    pub fn regen_excluded(
        &mut self,
        zone: &game_sim::data::zone::Zone,
        exclusions: Option<&game_sim::data::zone::exclusion::NebulaExclusionZoneMgr>,
        rand: &mut CrtRand,
    ) {
        let budget = usize::try_from(self.budget).unwrap_or(0);
        let (sphere, drift, centre) = (self.sphere, self.params.puff_drift, self.centre);
        for (i, p) in self.puffs.iter_mut().enumerate() {
            if i >= budget {
                p.active = false;
                p.hidden = true;
                continue;
            }
            let s = random_inside_sphere(sphere, rand);
            p.position = Vector::new(centre.x + s.x, centre.y + s.y, centre.z + s.z);
            p.drift = random_inside_sphere(drift, rand);
            if zone.immersion(p.position).partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater) {
                p.active = false;
                p.hidden = true;
                continue;
            }
            p.active = true;
            p.hidden = false;
            if let Some(mgr) = exclusions
                && let Some((_, depth)) = mgr.is_in_exclusion_zone(p.position, true)
                && depth > 0.9
            {
                p.hidden = true;
            }
        }
    }

    /// `TexturePanelDrawClouds`' part before its geometry: with the camera
    /// cut the puffs placed afresh, then, while the table is built, a puff
    /// active and the first shape found, each active, shown puff's depth in
    /// the view (`+0x54 = -InverseTransform(camera, position).z`), which the
    /// next update sorts by. The puffs' geometry is not drawn (D1724).
    pub fn draw_keys(
        &mut self,
        camera: &neuron_core::math::Transform,
        cut: bool,
        has_shape: bool,
        zone: &game_sim::data::zone::Zone,
        exclusions: Option<&game_sim::data::zone::exclusion::NebulaExclusionZoneMgr>,
        rand: &mut CrtRand,
    ) {
        if cut {
            self.regen_excluded(zone, exclusions, rand);
        }
        if self.active == 0 || !has_shape {
            return;
        }
        for p in &mut self.puffs {
            if !p.active || p.hidden {
                continue;
            }
            let v = neuron_core::math::inverse_transform(camera, p.position);
            p.key = (-f64::from(v.z)) as f32;
        }
    }
}

/// One `[Clouds]` of the field controller as its draw leaves it, for the
/// `clouds` record (D1724): the nebula's zone, the section's index, the
/// budget, the active count, the fade, the distance ahead and the centre;
/// each active, shown puff's position and depth key, in the table's order;
/// the active, hidden ones counted.
#[derive(Clone, Debug, PartialEq)]
pub struct CloudsNote {
    pub zone: u32,
    pub index: usize,
    pub puffs: usize,
    pub budget: i32,
    pub active: i32,
    pub fade: f32,
    pub ahead: f32,
    pub centre: [f32; 3],
    pub pos: Vec<f32>,
    pub keys: Vec<f32>,
    pub hidden: usize,
}

impl NebulaClouds {
    /// The `clouds` record's note of this table.
    #[must_use]
    pub fn note(&self, zone: u32, index: usize) -> CloudsNote {
        let shown = self.puffs.iter().filter(|p| p.active && !p.hidden);
        CloudsNote {
            zone,
            index,
            puffs: self.puffs.len(),
            budget: self.budget,
            active: self.active,
            fade: self.fade,
            ahead: self.ahead,
            centre: [self.centre.x, self.centre.y, self.centre.z],
            pos: shown
                .clone()
                .flat_map(|p| [p.position.x, p.position.y, p.position.z])
                .collect(),
            keys: shown.map(|p| p.key).collect(),
            hidden: self.puffs.iter().filter(|p| p.active && p.hidden).count(),
        }
    }
}

/// `+0xbc`, the near-fade reach (`LocalNebulaCloudsParseIni`'s end): 0
/// without a near fade; otherwise from the clouds' sphere, the near fade
/// and the puff radius through `tan(35 degrees)`.
fn near_reach(sphere: f32, p: &Clouds) -> f32 {
    let near = p.near_fade[0];
    if near.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater) {
        return 0.0;
    }
    let tan = 0.610_865_255_196_889_3_f64.tan();
    let reach = f64::from(sphere);
    let a = (reach * f64::from(0.8_f32) / tan - f64::from(near)) as f32;
    let b = (tan * f64::from(near) + f64::from(p.puff_radius) * f64::from(1.2_f32))
        * f64::from(1.25_f32);
    let mut x = if b > reach {
        f64::from(a)
    } else {
        (reach * reach - b * b).sqrt()
    };
    if x > f64::from(a) {
        x = f64::from(a);
    }
    let result = (x + f64::from(near)) - reach;
    if result < 0.0 { 0.0 } else { result as f32 }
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
        active: false,
        hidden: false,
        anchor: Vector::new(0.0, 0.0, 0.0),
        drift_dir: Vector::new(0.0, 0.0, 0.0),
        wisp: 0.0,
        phase: 0.0,
        key: 0.0,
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

    fn big_zone() -> game_sim::data::zone::Zone {
        let mut zone = game_sim::data::zone::Zone::new(7);
        zone.shape = game_sim::data::zone::ZoneShape::Sphere;
        zone.size = Vector::new(100_000.0, 100_000.0, 100_000.0);
        zone
    }

    fn frame<'a>(
        camera: &'a neuron_core::math::Transform,
        zone: &'a game_sim::data::zone::Zone,
        visibility: f32,
    ) -> CloudsFrame<'a> {
        CloudsFrame {
            camera,
            camera_pos: [0.0; 3],
            dt: 0.25,
            visibility,
            zone,
            exclusions: None,
        }
    }

    /// `+0xbc` from the parser's defaults: a sphere of 800 and a near fade
    /// of 50 reach 41.135485 (`0x42248abd`); no near fade reaches 0.
    #[test]
    fn the_near_reach_follows_the_near_fade() {
        let mut rand = CrtRand::with_seed(1);
        let c = NebulaClouds::build(clouds(4, 0.0), 1.0, &mut rand);
        assert_eq!(c.sphere, 800.0);
        assert_eq!(c.near_reach.to_bits(), 0x4224_8abd);
        let none = Clouds {
            near_fade: [0.0, 100.0],
            ..clouds(4, 0.0)
        };
        assert_eq!(NebulaClouds::build(none, 1.0, &mut rand).near_reach, 0.0);
    }

    /// No fog hides every puff and draws nothing from `rand`.
    #[test]
    fn no_visibility_hides_every_puff() {
        let mut rand = CrtRand::with_seed(1);
        let mut c = NebulaClouds::build(clouds(6, 0.0), 1.0, &mut rand);
        let (camera, zone) = (neuron_core::math::Transform::IDENTITY, big_zone());
        let before = rand.clone();
        c.update(&frame(&camera, &zone, 0.0), &mut rand);
        assert_eq!((c.budget, c.active, c.fade), (0, 0, 0.0));
        assert!(c.puffs.iter().all(|p| !p.active && p.hidden));
        assert_eq!(rand, before);
    }

    /// Full fog: the centre ahead of the camera, the whole budget active
    /// on the sphere about it, the table sorted by the keys, deepest first.
    #[test]
    fn full_visibility_fills_the_budget_about_the_centre() {
        let mut rand = CrtRand::with_seed(3);
        let mut c = NebulaClouds::build(clouds(6, 0.0), 1.0, &mut rand);
        for (i, p) in c.puffs.iter_mut().enumerate() {
            p.key = i as f32;
        }
        let (camera, zone) = (neuron_core::math::Transform::IDENTITY, big_zone());
        c.update(&frame(&camera, &zone, 1.0), &mut rand);
        assert_eq!((c.budget, c.active, c.fade), (6, 6, 1.0));
        assert_eq!(c.ahead, c.near_reach + c.sphere);
        assert_eq!(c.centre, Vector::new(0.0, 0.0, -c.ahead));
        let keys: Vec<f32> = c.puffs.iter().map(|p| p.key).collect();
        assert!(keys.windows(2).all(|w| w[0] >= w[1]), "{keys:?}");
        let cull = f64::from(c.sphere) * f64::from(c.sphere) * 1.02;
        for p in &c.puffs {
            assert!(p.active && !p.hidden);
            let d = [p.position.x, p.position.y, p.position.z + c.ahead]
                .map(|v| f64::from(v) * f64::from(v));
            assert!(d.iter().sum::<f64>() <= cull + 1.0);
        }
    }

    /// The cut's regen: past the budget hidden, the rest placed in the
    /// sphere about the centre, hidden outside the zone.
    #[test]
    fn the_regen_hides_past_the_budget_and_outside_the_zone() {
        let mut rand = CrtRand::with_seed(5);
        let mut c = NebulaClouds::build(clouds(4, 0.0), 1.0, &mut rand);
        c.budget = 2;
        c.centre = Vector::new(10.0, 0.0, 0.0);
        let zone = big_zone();
        c.regen_excluded(&zone, None, &mut rand);
        let flags: Vec<(bool, bool)> = c.puffs.iter().map(|p| (p.active, p.hidden)).collect();
        assert_eq!(
            flags,
            [(true, false), (true, false), (false, true), (false, true)]
        );
        let mut far = big_zone();
        far.pos = Vector::new(1.0e7, 0.0, 0.0);
        c.regen_excluded(&far, None, &mut rand);
        assert!(c.puffs.iter().all(|p| !p.active && p.hidden));
    }

    /// The draw's keys: each shown puff's depth in the view, only with a
    /// puff active and a shape found.
    #[test]
    fn the_draw_keys_the_shown_puffs_by_depth() {
        let mut rand = CrtRand::with_seed(1);
        let mut c = NebulaClouds::build(clouds(2, 0.0), 1.0, &mut rand);
        c.puffs[0].position = Vector::new(1.0, 2.0, -40.0);
        c.puffs[1].position = Vector::new(0.0, 0.0, -10.0);
        c.puffs[1].hidden = true;
        c.puffs[1].key = 3.0;
        let (camera, zone) = (neuron_core::math::Transform::IDENTITY, big_zone());
        c.active = 1;
        c.draw_keys(&camera, false, false, &zone, None, &mut rand);
        assert_eq!(c.puffs[0].key, 0.0);
        c.draw_keys(&camera, false, true, &zone, None, &mut rand);
        assert_eq!((c.puffs[0].key, c.puffs[1].key), (40.0, 3.0));
    }
}
