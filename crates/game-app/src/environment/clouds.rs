//! A nebula's local clouds as its load builds them (`LocalNebulaClouds*`,
//! `cli_nebula.cpp`; work package P5.8): each `[Clouds]` section of a
//! nebula file makes a puff table at the nebula detail
//! (`LocalNebulaCloudsSetDetail`, then `LocalNebulaCloudsParseIni`'s
//! `LocalNebulaCloudsRebuildBits`). Every puff draws from the client's
//! shared `rand` (D1421): its place in the clouds' sphere (three draws),
//! its size, tint, shape and pick (four), its drift (three) and, with a
//! lightning duration, its lightning phase (one). A planet ring's dust is
//! the same clouds with a ring for its zone (D1730).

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
    /// The visibilities the update compares with.
    pub limits: CloudsLimits,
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
    /// `+0x6c`: the puffs' up vector, which each draw re-squares to the
    /// view; `(1, 1, 0)` normalised from the constructor.
    pub up: [f32; 3],
}

/// One `puff_shape` as the shape database found it: its frame-0 texture,
/// its `U0`, `V0`, `U1`, `V1` and whether its texture has alpha.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PuffShape {
    pub texture: u32,
    pub uv: [f32; 4],
    pub has_alpha: bool,
}

/// One puff's quad as `TexturePanelDrawClouds` writes it: its four corners
/// in the camera's frame (`C0` to `C3`, drawn as `C0 C1 C2`, `C2 C3 C0`),
/// its diffuse word's bytes (red, green, blue, alpha) and its shape.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PuffQuad {
    pub corners: [Vector; 4],
    pub color: [u8; 4],
    pub shape: PuffShape,
}

/// `InverseTransform`'s z of `at` in the camera's frame as the client's
/// draw computes it: every step rounded to 24 bits, the x87 precision
/// Direct3D 8 leaves the main thread at (D11 is the rule elsewhere). The
/// next update sorts the puffs by it, so two keys a rounding apart decide
/// which puff takes which draws of the shared `rand`.
fn view_z_single(camera: &neuron_core::math::Transform, at: Vector) -> f32 {
    let (m, t) = (&camera.rotation.m, camera.translation);
    let (x, y, z) = (at.x - t.x, at.y - t.y, at.z - t.z);
    (m[2][2] * z + m[0][2] * x) + m[1][2] * y
}

/// `CloudsInvSqrt`: the bit estimate `0x5f3759df - (bits >> 1)` and one
/// Newton step, on the FPU.
fn clouds_inv_sqrt(x: f32) -> f64 {
    let bits = i32::from_ne_bytes(x.to_ne_bytes());
    let y = f32::from_ne_bytes((0x5f37_59df_i32.wrapping_sub(bits >> 1)).to_ne_bytes());
    let (y, x) = (f64::from(y), f64::from(x));
    (1.5 - y * y * x * 0.5) * y
}

/// `CloudsFtol`'s low byte: truncation toward zero.
fn ftol_byte(v: f64) -> u8 {
    let [low, ..] = neuron_core::num::trunc_to_i32(v).to_le_bytes();
    low
}

/// `+0x104`, `+0x108`, `+0x10c`: the visibilities of full fade, of the
/// whole budget and of an unchecked respawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CloudsLimits {
    pub full: f32,
    pub budget: f32,
    pub accept: f32,
}

/// The parse's, which a nebula keeps.
const LIMITS: CloudsLimits = CloudsLimits {
    full: 0.1,
    budget: 0.3,
    accept: 0.3,
};

/// The clouds' owner (`+0xc4`, `IZoneImmersion`): a nebula's zone, or a
/// planet's ring.
pub trait Immersion {
    /// `GetImmersion(point)`.
    fn immersion(&self, point: Vector) -> f64;
}

impl Immersion for game_sim::data::zone::Zone {
    fn immersion(&self, point: Vector) -> f64 {
        game_sim::data::zone::Zone::immersion(self, point)
    }
}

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
    /// The nebula's fog amount (`+0x294`), or the camera's immersion in the
    /// ring.
    pub visibility: f32,
    /// The clouds' owner (`+0xc4`) and the nebula's exclusion manager.
    pub zone: &'a dyn Immersion,
    pub exclusions: Option<&'a game_sim::data::zone::exclusion::NebulaExclusionZoneMgr>,
}

impl NebulaClouds {
    /// The clouds of `params` at the nebula detail `detail`, their puffs
    /// built from `rand` (`LocalNebulaCloudsRebuildBits`).
    pub fn build(params: Clouds, detail: f32, rand: &mut CrtRand) -> Self {
        let mut clouds = NebulaClouds {
            limits: LIMITS,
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
            up: {
                let inv = 1.0 / (1.0_f64 * 1.0 + 1.0 * 1.0 + 0.0).sqrt();
                [inv as f32, inv as f32, 0.0]
            },
        };
        clouds.rebuild(rand);
        clouds.near_reach = near_reach(clouds.sphere, &clouds.params);
        clouds
    }

    /// `LocalNebulaCloudsApplyDetail(detail)`, when the `Nebula` option is
    /// applied after the load: the puff table freed, the factors at the
    /// new detail and the puffs rebuilt from `rand`.
    pub fn apply_detail(&mut self, detail: f32, rand: &mut CrtRand) {
        self.puffs.clear();
        self.factors = detail_factors(detail);
        self.rebuild(rand);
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
            f64::from(f.visibility) / f64::from(self.limits.budget) * f64::from(count),
        );
        self.budget = budget.clamp(0, count);
        self.fade = if f.visibility > self.limits.full {
            1.0
        } else if f.visibility <= 0.0 {
            0.0
        } else {
            f.visibility / self.limits.full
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
        let accept_above = self.limits.accept;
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
                let accept =
                    f.visibility >= accept_above || (f.zone.immersion(p.position) as f32) > 0.0;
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
        zone: &dyn Immersion,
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

    /// `TexturePanelDrawClouds(camera, manager)`: with the camera cut the
    /// puffs placed afresh (`RegenExcluded`); then, while a puff is active
    /// and the first `puff_shape` was found (`shapes[0]`), the up vector
    /// squared to the view and each active, shown puff given its depth in
    /// the view (`+0x54`, which the next update sorts by), faded at the
    /// sphere's edge beyond 0.8 of the distance ahead and between the near
    /// fade distances, tinted (plus its wisp of the lightning colour while
    /// its timer runs), and its quad facing the camera, of its size, with
    /// its shape. Returns the quads in the table's order.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &mut self,
        camera: &neuron_core::math::Transform,
        cut: bool,
        shapes: &[Option<PuffShape>],
        zone: &dyn Immersion,
        exclusions: Option<&game_sim::data::zone::exclusion::NebulaExclusionZoneMgr>,
        rand: &mut CrtRand,
    ) -> Vec<PuffQuad> {
        if cut {
            self.regen_excluded(zone, exclusions, rand);
        }
        self.quads(camera, shapes)
    }

    /// [`Self::draw`] past the camera's cut.
    pub fn quads(
        &mut self,
        camera: &neuron_core::math::Transform,
        shapes: &[Option<PuffShape>],
    ) -> Vec<PuffQuad> {
        use neuron_core::math::{inverse_rotate, inverse_transform, rotate};
        let e = f64::from;
        let Some(Some(first)) = shapes.first().copied() else {
            return Vec::new();
        };
        if self.active == 0 {
            return Vec::new();
        }
        // The up vector squared to the view: W = Rotate((0, 0, 1)),
        // C1 = N x W, N = W x C1, normalised.
        let w = rotate(camera, Vector::new(0.0, 0.0, 1.0));
        let n = self.up;
        let c1 = [
            (e(w.z) * e(n[1]) - e(w.y) * e(n[2])) as f32,
            (e(w.x) * e(n[2]) - e(w.z) * e(n[0])) as f32,
            (e(w.y) * e(n[0]) - e(w.x) * e(n[1])) as f32,
        ];
        let c2 = [
            (e(w.y) * e(c1[2]) - e(w.z) * e(c1[1])) as f32,
            (e(w.z) * e(c1[0]) - e(w.x) * e(c1[2])) as f32,
            (e(w.x) * e(c1[1]) - e(w.y) * e(c1[0])) as f32,
        ];
        let len = ((e(c2[0]) * e(c2[0]) + e(c2[1]) * e(c2[1])) + e(c2[2]) * e(c2[2])) as f32;
        let inv = clouds_inv_sqrt(len);
        self.up = c2.map(|v| (inv * e(v)) as f32);

        let radius = self.sphere;
        let ahead_threshold = (e(self.ahead) * e(0.8_f32)) as f32;
        let inner = (e(radius) * e(0.7_f32)) as f32;
        let up = Vector::new(self.up[0], self.up[1], self.up[2]);
        let v = inverse_rotate(camera, up);
        let inv = clouds_inv_sqrt((e(v.x) * e(v.x) + e(v.y) * e(v.y)) as f32);
        let pz = inv * 0.0;
        let p = [(e(v.x) * inv) as f32, (e(v.y) * inv) as f32, pz as f32];
        let pz_zero = pz * 0.0;
        let mut q = [
            (e(p[1]) - pz_zero) as f32,
            (pz_zero - e(p[0])) as f32,
            (e(p[0]) * 0.0 - e(p[1]) * 0.0) as f32,
        ];
        let len = ((e(q[1]) * e(q[1]) + e(q[2]) * e(q[2])) + e(q[0]) * e(q[0])) as f32;
        let inv = clouds_inv_sqrt(len);
        q = q.map(|x| (e(x) * inv) as f32);

        let radius_sq = (e(radius) * e(radius)) as f32;
        let inner_sq = (e(inner) * e(inner)) as f32;
        let inv_ring = (1.0 / (e(radius_sq) - e(inner_sq))) as f32;
        let [near_lo, near_hi] = self.params.near_fade;
        let inv_near = (1.0 / (e(near_hi) - e(near_lo))) as f32;
        let wisp_color = self.params.lightning_color.unwrap_or([0.0; 3]);
        let intensity = self.params.lightning_intensity;
        let flash = self.params.disable_lightning_flash == 0 && intensity > 0.0;
        let alpha_shape = first.has_alpha;
        let (max_alpha, fade, ahead) = (self.params.puff_max_alpha, self.fade, self.ahead);

        let mut quads = Vec::new();
        for puff in &mut self.puffs {
            let alpha = (e(max_alpha) * e(fade)) as f32;
            if !puff.active || puff.hidden {
                continue;
            }
            let mut vp = inverse_transform(camera, puff.position);
            vp.z = view_z_single(camera, puff.position);
            let depth = -e(vp.z);
            puff.key = depth as f32;
            if depth < e(near_lo) {
                continue;
            }
            let mut alpha = alpha;
            if depth > e(ahead_threshold) {
                let d = [-vp.x, -vp.y, (e(-ahead) - e(vp.z)) as f32];
                let dist2 = (e(d[2]) * e(d[2]) + e(d[1]) * e(d[1])) + e(d[0]) * e(d[0]);
                let dist2f = dist2 as f32;
                if dist2 > e(radius_sq) {
                    continue;
                }
                if dist2f > inner_sq {
                    alpha = (((e(radius_sq) - e(dist2f)) * e(alpha)) * e(inv_ring)) as f32;
                }
            }
            if e(alpha) < 0.02 {
                continue;
            }
            let wisp1 = wisp_color.map(|c| (e(c) * e(puff.wisp)) as f32);
            let wisp2 = wisp1.map(|c| (e(c) * e(intensity)) as f32);
            let mut alpha2 = alpha;
            let key = puff.key;
            if key <= near_lo {
                continue;
            }
            if key < near_hi {
                alpha2 = (((e(key) - e(near_lo)) * e(alpha)) * e(inv_near)) as f32;
            }
            if e(alpha2) < 0.02 {
                continue;
            }
            let mut col = puff.tint;
            if flash && puff.lightning_phase >= 0.0 {
                for (c, w) in col.iter_mut().zip(wisp2) {
                    *c = (e(*c) + e(w)) as f32;
                    if !matches!((*c).partial_cmp(&1.0), Some(std::cmp::Ordering::Less)) {
                        *c = 1.0;
                    }
                }
            }
            let color = if alpha_shape {
                [
                    ftol_byte(e(col[0]) * 255.0),
                    ftol_byte(e(col[1]) * 255.0),
                    ftol_byte(e(col[2]) * 255.0),
                    ftol_byte(e(alpha2) * 255.0),
                ]
            } else {
                [
                    ftol_byte((e(col[0]) * e(alpha2)) * 255.0),
                    ftol_byte((e(col[1]) * e(alpha2)) * 255.0),
                    ftol_byte((e(col[2]) * e(alpha2)) * 255.0),
                    0xff,
                ]
            };
            let Some(Some(shape)) = usize::try_from(puff.shape)
                .ok()
                .and_then(|i| shapes.get(i))
                .copied()
            else {
                continue;
            };
            let size = e(puff.size);
            let sp = p.map(|x| (e(x) * size) as f32);
            let sq = q.map(|x| (e(x) * size) as f32);
            let vpw = [vp.x, vp.y, vp.z];
            let corner = |a: f64, b: f64| {
                let c: [f32; 3] = std::array::from_fn(|i| {
                    let t = (e(vpw[i]) + a * e(sq[i])) as f32;
                    (e(t) + b * e(sp[i])) as f32
                });
                Vector::new(c[0], c[1], c[2])
            };
            quads.push(PuffQuad {
                corners: [
                    corner(-1.0, -1.0),
                    corner(1.0, -1.0),
                    corner(1.0, 1.0),
                    corner(-1.0, 1.0),
                ],
                color,
                shape,
            });
        }
        quads
    }
}

/// The puffs' quads as the engine's field fans (D1724, drawn after the
/// models and tested against their depth): each corner back
/// in the world through the camera, `U0 V0`, `U1 V0`, `U1 V1`, `U0 V1`, the
/// diffuse word's colour over 255, blended by source alpha with an alpha
/// texture, else (`ONE`, then `INVSRCCOLOR` named as the source blend) as
/// the reference's second push leaves it, with its destination taken as
/// `INVSRCALPHA`.
#[must_use]
pub fn fans(
    quads: &[PuffQuad],
    camera: &neuron_core::math::Transform,
) -> Vec<neuron_client::engine::SceneFan> {
    use neuron_client::engine::{FanVertex, SceneFan};
    quads
        .iter()
        .map(|q| {
            let [u0, v0, u1, v1] = q.shape.uv;
            let color = q.color.map(|c| f32::from(c) / 255.0);
            let uvs = [[u0, v0], [u1, v0], [u1, v1], [u0, v1]];
            SceneFan {
                texture: q.shape.texture,
                blend: if q.shape.has_alpha { (5, 6) } else { (4, 6) },
                vertices: q
                    .corners
                    .iter()
                    .zip(uvs)
                    .map(|(c, uv)| {
                        let w = neuron_core::math::transform_xform(camera, *c);
                        FanVertex {
                            position: [w.x, w.y, w.z],
                            color,
                            uv,
                        }
                    })
                    .collect(),
            }
        })
        .collect()
}

/// One `[Clouds]` of the field controller as its draw leaves it, for the
/// `clouds` record (D1724): the nebula's zone, the section's index, the
/// budget, the active count, the fade, the distance ahead and the centre;
/// each active, shown puff's position and depth key, in the table's order;
/// the active, hidden ones counted; the quads drawn.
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
    /// The puffs' quads the draw wrote.
    pub quads: usize,
}

impl NebulaClouds {
    /// The `clouds` record's note of this table.
    #[must_use]
    pub fn note(&self, zone: u32, index: usize, quads: usize) -> CloudsNote {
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
            quads,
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

    const SHAPE: PuffShape = PuffShape {
        texture: 7,
        uv: [0.0, 0.0, 1.0, 1.0],
        has_alpha: true,
    };

    /// The depth keys are the 24-bit draw's: each step of the transform
    /// rounded, where the 53-bit one rounds only at its end.
    #[test]
    fn the_depth_keys_round_every_step() {
        let camera =
            neuron_core::math::Transform::new(neuron_core::math::Matrix::IDENTITY, Vector::ZERO);
        assert_eq!(view_z_single(&camera, Vector::new(1.0, 2.0, -40.0)), -40.0);
        let mut turned = camera;
        turned.rotation.m[0][2] = 1.0 / 3.0;
        turned.rotation.m[1][2] = 2.0 / 3.0;
        turned.rotation.m[2][2] = 2.0 / 3.0;
        // Of a run of puffs some keys differ, by one rounding or two.
        let mut apart = 0;
        for i in 0..200u8 {
            let i = f32::from(i);
            let at = Vector::new(3.1 * i - 250.0, 7.7 - 1.3 * i, 2.9 * i + 11.0);
            let single = view_z_single(&turned, at);
            let double = neuron_core::math::inverse_transform(&turned, at).z;
            if single != double {
                apart += 1;
            }
            assert!((single - double).abs() <= 1.0e-4, "{single} {double}");
        }
        assert!(apart > 10, "{apart}");
    }

    /// The draw: nothing without the first shape or an active puff; then
    /// each shown puff's depth in the view, the one nearer than the near
    /// fade not drawn, the other a quad about it of its size, its tint and
    /// its alpha in the diffuse bytes.
    #[test]
    fn the_draw_keys_the_shown_puffs_and_writes_their_quads() {
        let mut rand = CrtRand::with_seed(1);
        let mut c = NebulaClouds::build(clouds(3, 0.0), 1.0, &mut rand);
        c.puffs[0].position = Vector::new(1.0, 2.0, -40.0);
        c.puffs[1].position = Vector::new(0.0, 0.0, -10.0);
        c.puffs[1].hidden = true;
        c.puffs[1].key = 3.0;
        c.puffs[2].position = Vector::new(5.0, -3.0, -200.0);
        c.puffs[2].size = 10.0;
        c.puffs[2].tint = [1.0, 0.5, 0.0];
        c.puffs[2].shape = 0;
        c.fade = 1.0;
        let (camera, zone) = (neuron_core::math::Transform::IDENTITY, big_zone());
        c.active = 2;
        let quads = c.draw(&camera, false, &[None, Some(SHAPE)], &zone, None, &mut rand);
        assert!(quads.is_empty());
        assert_eq!(c.puffs[0].key, 0.0);
        let quads = c.draw(&camera, false, &[Some(SHAPE)], &zone, None, &mut rand);
        assert_eq!(
            (c.puffs[0].key, c.puffs[1].key, c.puffs[2].key),
            (40.0, 3.0, 200.0)
        );
        assert_eq!(quads.len(), 1);
        let q = quads[0];
        assert_eq!(q.color, [255, 127, 0, 191]);
        let mid = q.corners.iter().fold([0.0_f64; 3], |a, v| {
            [
                a[0] + f64::from(v.x) / 4.0,
                a[1] + f64::from(v.y) / 4.0,
                a[2] + f64::from(v.z) / 4.0,
            ]
        });
        assert!((mid[0] - 5.0).abs() < 1e-3 && (mid[1] + 3.0).abs() < 1e-3);
        assert!((mid[2] + 200.0).abs() < 1e-3);
        // The reference's one-step inverse square root keeps the size within 0.2%.
        let (a, b) = (q.corners[0], q.corners[2]);
        let diag = f64::from((a.x - b.x).powi(2) + (a.y - b.y).powi(2)).sqrt();
        assert!(
            (diag - 20.0 * std::f64::consts::SQRT_2).abs() < 0.1,
            "{diag}"
        );
    }

    /// Between the near fade distances the alpha ramps up; a shape without
    /// alpha puts the alpha into the colour and the alpha byte at 0xff.
    #[test]
    fn the_near_fade_ramps_the_alpha() {
        let mut rand = CrtRand::with_seed(1);
        let mut c = NebulaClouds::build(clouds(1, 0.0), 1.0, &mut rand);
        c.puffs[0].position = Vector::new(0.0, 0.0, -75.0);
        c.puffs[0].size = 5.0;
        c.puffs[0].tint = [1.0, 1.0, 1.0];
        c.puffs[0].shape = 0;
        c.fade = 1.0;
        c.active = 1;
        let camera = neuron_core::math::Transform::IDENTITY;
        let opaque = PuffShape {
            has_alpha: false,
            ..SHAPE
        };
        let quads = c.draw(
            &camera,
            false,
            &[Some(opaque)],
            &big_zone(),
            None,
            &mut rand,
        );
        // (75 - 50) * 0.75 / 50 = 0.375.
        assert_eq!(quads[0].color, [95, 95, 95, 0xff]);
    }
}
