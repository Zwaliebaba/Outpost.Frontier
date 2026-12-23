//! What a nebula's volume is made of, from the nebula's own values and the
//! settings (`nebula_volume.cpp`: `ComputeMedium`, `ReadCloudParams`,
//! `ComputeNoiseFrame`, `ComputeShellFrame` and the CPU's evaluation of
//! the shader's shapes). World positions stay in `f64`; the shader sees
//! them relative to the camera.

use game_sim::data::zone::exclusion::NebulaExclusionZone;
use game_sim::data::zone::{Zone, ZoneShape};
use neuron_client::render::volume::noise::{BASE_CELLS, DETAIL_CELLS, noise};
use neuron_core::math::Vector;

use super::settings::Settings;
use crate::environment::fields::SpaceNebula;

pub(super) fn e(v: f32) -> f64 {
    f64::from(v)
}

pub(super) fn wide(v: Vector) -> [f64; 3] {
    [e(v.x), e(v.y), e(v.z)]
}

pub(super) fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub(super) fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

/// `a` plus `b` times `by`.
pub(super) fn along(a: [f64; 3], b: [f64; 3], by: f64) -> [f64; 3] {
    [a[0] + b[0] * by, a[1] + b[1] * by, a[2] + b[2] * by]
}

pub(super) fn length(a: [f64; 3]) -> f64 {
    dot(a, a).sqrt()
}

/// The unit vector of `a`, or `otherwise` for none.
pub(super) fn unit(a: [f64; 3], otherwise: [f64; 3]) -> [f64; 3] {
    let len = length(a);
    if len > 1.0e-6 {
        a.map(|v| v / len)
    } else {
        otherwise
    }
}

pub(super) fn narrow(v: [f64; 3]) -> [f32; 3] {
    v.map(|v| v as f32)
}

/// A setting that counts only above 0.
pub(super) fn positive(v: f32) -> f64 {
    e(v.max(0.0))
}

/// The zone's radii along its axes; a box, a cylinder and a ring give the
/// ellipsoid inside them (`ZoneRadii`).
pub(super) fn zone_radii(zone: &Zone) -> [f64; 3] {
    let [x, y, z] = wide(zone.size);
    match zone.shape {
        ZoneShape::Sphere => [x; 3],
        ZoneShape::Ellipsoid => [x, y, z],
        ZoneShape::Box => [x * 0.5, y * 0.5, z * 0.5],
        ZoneShape::Cylinder => [x, y * 0.5, x],
        ZoneShape::Ring => [x, z * 0.5, x],
        _ => [e(zone.radius()); 3],
    }
}

/// The zone's local axis `axis` in the world.
pub(super) fn zone_axis(zone: &Zone, axis: usize) -> [f64; 3] {
    let o = zone.orientation.to_words();
    [e(o[axis]), e(o[3 + axis]), e(o[6 + axis])]
}

/// The rows that take a point relative to the zone's centre into its unit
/// space, where the surface is at 1 (`ZoneLocalRows`).
pub(super) fn zone_rows(zone: &Zone) -> [[f64; 3]; 3] {
    let radii = zone_radii(zone);
    [0, 1, 2].map(|i| {
        let inverse = if radii[i] > 1.0e-3 {
            1.0 / radii[i]
        } else {
            0.0
        };
        zone_axis(zone, i).map(|v| v * inverse)
    })
}

pub(super) fn through_rows(rows: &[[f64; 3]; 3], v: [f64; 3]) -> [f64; 3] {
    [dot(rows[0], v), dot(rows[1], v), dot(rows[2], v)]
}

pub(super) fn largest_radius(zone: &Zone) -> f64 {
    zone_radii(zone).into_iter().fold(0.0, f64::max)
}

/// How far a point is outside the zone's surface scaled by `scale`, along
/// the line to its centre; 0 inside (`SurfaceDistance`).
pub(super) fn surface_distance(zone: &Zone, point: [f64; 3], scale: f64) -> f64 {
    let d = sub(point, wide(zone.pos));
    let len = length(d);
    if len <= 1.0e-3 {
        return 0.0;
    }
    let [x, y, z] = narrow(d.map(|v| v / len));
    (len - scale * zone.radius_along(Vector::new(x, y, z))).max(0.0)
}

/// The first `[Clouds]` as the volume reads it (`FCloudParams`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Puffs {
    pub radius: f64,
    pub colours: [[f32; 3]; 2],
    pub drift: f64,
    pub near_fade: [f32; 2],
}

impl Puffs {
    /// `ReadCloudParams`: without clouds, or colours of theirs, twice the
    /// fog's colour.
    pub fn new(n: &SpaceNebula) -> Puffs {
        let fog = n.fog_color.map(|c| (c * 2.0).clamp(0.0, 1.0));
        let mut out = Puffs {
            radius: 100.0,
            colours: [fog; 2],
            drift: 1.0,
            near_fade: [0.0; 2],
        };
        let Some(c) = n.clouds.first().map(|c| &c.params) else {
            return out;
        };
        if c.puff_radius > 1.0 {
            out.radius = e(c.puff_radius);
        }
        out.drift = e(c.puff_drift);
        out.near_fade = c.near_fade;
        if let Some(a) = c.puff_colors.first()
            && a.iter().sum::<f32>() > 0.0
        {
            let b = c.puff_colors.get(1).unwrap_or(a);
            out.colours = [*a, *b].map(|c| c.map(|v| v.clamp(0.0, 1.0)));
        }
        out
    }
}

/// The two densities and the longest march (`FMediumParams`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Medium {
    pub fog_near: f64,
    pub fog_distance: f64,
    /// The haze's extinction, per metre.
    pub haze: f64,
    /// A full cloud's.
    pub cloud: f64,
    /// Metres from where a ray enters.
    pub march: f64,
}

impl Medium {
    /// `ComputeMedium`.
    pub fn new(n: &SpaceNebula, s: &Settings) -> Medium {
        let fog_near = positive(n.fog_near);
        let fog_distance = e(n.fog_distance.max(1.0));
        let density = positive(s.density_scale);
        let left = e(s.haze_transmittance_at_fog_distance.clamp(1.0e-4, 0.9999));
        let haze = -left.ln() / fog_distance * density;
        let cloud = positive(s.cloud_density) / fog_distance * density;
        let march = if s.max_march_distance > 0.0 {
            e(s.max_march_distance)
        } else {
            // Where the haze alone leaves the wanted part, but some spans
            // of the clearest exclusion zone, and 1 to 30 fog distances.
            let end = e(s.march_end_transmittance.clamp(1.0e-4, 0.9));
            let span = if haze > 1.0e-9 {
                -end.ln() / haze
            } else {
                1.0e9
            };
            let clearest = n
                .exclusions
                .iter()
                .flat_map(|m| &m.zones)
                .map(|z| e(z.fog_far))
                .fold(0.0, f64::max);
            let clear = (clearest - fog_near) * e(s.auto_march_fog_distances.max(0.5));
            fog_near + span.max(clear).clamp(fog_distance, fog_distance * 30.0)
        };
        Medium {
            fog_near,
            fog_distance,
            haze,
            cloud,
            march,
        }
    }

    /// The haze's scale inside an exclusion zone: the same sight as its
    /// `fog_far` gives the plain fog (`ExclusionInsideScale`).
    pub fn inside_exclusion(&self, zone: &NebulaExclusionZone, s: &Settings) -> f64 {
        let span = e(zone.fog_far) - self.fog_near;
        let scale = if span > 0.0 {
            (self.fog_distance / span).clamp(0.0, 1.0)
        } else {
            1.0
        };
        (scale * e(s.exclusion_density_scale)).clamp(0.0, 1.0)
    }

    /// The length of haze that hides an asteroid's appearing, with the
    /// haze about the camera (`AsteroidHazeReach`).
    pub fn asteroid_reach(&self, n: &SpaceNebula, s: &Settings, inside: bool) -> f64 {
        let mut haze = self.haze;
        if inside
            && let Some(zone) = n
                .exclusion
                .and_then(|i| n.exclusions.as_ref()?.zones.get(i))
        {
            let immersion = e(n.exclusion_immersion.clamp(0.0, 1.0));
            haze *= 1.0 + (self.inside_exclusion(zone, s) - 1.0) * immersion;
        }
        if haze <= 1.0e-9 {
            return 1.0e9;
        }
        let left = e(s.asteroid_spawn_transmittance.clamp(1.0e-4, 0.9999));
        // About half of the clear radius holds haze.
        -left.ln() / haze + 0.5 * self.fog_near
    }
}

/// The three noise lookups.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Lookup {
    Base,
    Detail,
    Warp,
}

impl Lookup {
    pub const ALL: [Lookup; 3] = [Lookup::Base, Lookup::Detail, Lookup::Warp];

    /// Its drift's direction and speed (`kDriftDir`, `kDriftMul`): each
    /// another, so the clouds change shape too.
    fn drift(self) -> ([f64; 3], f64) {
        match self {
            Lookup::Base => ([0.80, 0.20, 0.56], 1.0),
            Lookup::Detail => ([-0.57, 0.35, 0.74], 1.7),
            Lookup::Warp => ([0.29, -0.91, 0.30], 2.6),
        }
    }
}

/// Where a nebula's cloud field is this frame (`FNoiseFrame`): the shader
/// and the lightning's placement see the same clouds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct NoiseFrame {
    /// The zone's up axis.
    pub up: [f64; 3],
    pub stretch: f64,
    /// A cloud's size in metres.
    pub cloud: f64,
    /// An edge detail's.
    pub detail: f64,
    /// Each lookup's tile in metres.
    pub tiles: [f64; 3],
    /// Metres a second.
    drift: f64,
    time: f64,
    /// Metres.
    pub warp: f64,
    /// The base value where clouds start, and 1 over their ramp's width.
    pub ramp: (f32, f32),
}

impl NoiseFrame {
    /// `ComputeNoiseFrame`.
    pub fn new(zone: &Zone, s: &Settings, medium: &Medium, puffs: &Puffs, time: f64) -> NoiseFrame {
        let smallest = zone_radii(zone).into_iter().fold(f64::MAX, f64::min);
        let detail = puffs.radius * e(s.detail_scale.max(0.05));
        let cloud = if s.cloud_scale_m > 0.0 {
            e(s.cloud_scale_m)
        } else {
            let mut cloud = medium.fog_distance * e(s.cloud_scale_fog_distances.max(0.05));
            if smallest > 1.0 {
                cloud = cloud.min(0.25 * smallest);
            }
            cloud.max(2.0 * detail)
        }
        .max(10.0);
        let base_tile = cloud * BASE_CELLS;
        NoiseFrame {
            up: unit(zone_axis(zone, 1), [0.0, 1.0, 0.0]),
            stretch: e(s.layer_stretch.max(0.05)),
            cloud,
            detail,
            tiles: [base_tile, detail * DETAIL_CELLS, base_tile * 0.5],
            drift: puffs.drift * e(s.drift_scale),
            time,
            warp: cloud * positive(s.warp),
            ramp: noise().coverage(s.coverage, s.cloud_softness),
        }
    }

    /// A point or a direction in noise space, where the zone's up axis is
    /// stretched.
    pub fn stretched(&self, p: [f64; 3]) -> [f64; 3] {
        along(p, self.up, dot(p, self.up) * (self.stretch - 1.0))
    }

    /// The place in a lookup's tile, 0 to 1, of a point in noise space
    /// (`NoiseTileCoordinate`).
    pub fn tile(&self, lookup: Lookup, at: [f64; 3]) -> [f64; 3] {
        let (direction, speed) = lookup.drift();
        let index = lookup as usize;
        let moved = along(at, direction, -self.drift * speed * self.time);
        moved.map(|v| (v / self.tiles[index] + 0.37 * index as f64).rem_euclid(1.0))
    }

    /// The shader's base cloud amount at a world point (`WorldBaseCloud`);
    /// `rise` is the shell's coverage rise there.
    pub fn base_cloud(&self, world: [f64; 3], rise: f32) -> f32 {
        let at = self.stretched(world);
        let [r, g, b, _] = noise().sample(self.tile(Lookup::Warp, at));
        let bent = along(at, [r, g, b].map(|v| e(v) - 0.5), self.warp);
        let [value, ..] = noise().sample(self.tile(Lookup::Base, bent));
        let (low, slope) = self.ramp;
        ((value - low - rise * (1.0 - low)) * slope).clamp(0.0, 1.0)
    }
}

/// The outer shell and the halo in the zone's unit space (`FShellFrame`):
/// over the shell the medium thins out and the clouds get sparse, its
/// radius displaced by low noise; past the surface a thin haze.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Shell {
    pub width: f64,
    pub displacement: f64,
    /// Below this radius the displacement does not reach the shell.
    pub noise_start: f64,
    pub cloud_rise: f32,
    pub halo_end: f64,
    pub inverse_halo: f64,
    pub halo_density: f32,
    /// The drawn bound.
    pub bound: f64,
    /// Noise tiles in a unit of the radius.
    pub frequency: f64,
    /// Each nebula has another outline.
    pub offset: [f64; 3],
}

impl Shell {
    /// `ComputeShellFrame`.
    pub fn new(zone: &Zone, s: &Settings) -> Shell {
        let edge = s.edge_softness.clamp(0.001, 1.0);
        let width = e(s.shell_width.max(edge).clamp(0.001, 1.0));
        let displacement = e(s.shell_noise.clamp(0.0, 0.5));
        let density = s.halo_density.clamp(0.0, 1.0);
        let halo = s.halo_extent > 0.001 && density > 0.0;
        let extent = if halo { e(s.halo_extent) } else { 0.0 };
        let [x, y, z] = wide(zone.pos);
        Shell {
            width,
            displacement,
            noise_start: if displacement > 0.0 {
                1.0 - width - displacement
            } else {
                1.0e9
            },
            cloud_rise: s.shell_cloud_falloff.clamp(0.0, 4.0),
            halo_end: 1.0 + extent,
            inverse_halo: if halo { 1.0 / extent } else { 1.0 },
            halo_density: if halo { density } else { 0.0 },
            bound: 1.0 + extent + displacement,
            // The noise's alpha has four cells a tile.
            frequency: 1.0 / (4.0 * e(s.shell_noise_scale.max(0.05))),
            offset: [
                (x * 1.37e-4 + 0.13).rem_euclid(1.0),
                (y * 1.71e-4 + 0.47).rem_euclid(1.0),
                (z * 1.19e-4 + 0.79).rem_euclid(1.0),
            ],
        }
    }

    /// The medium's density at a point of the unit space, and how far out
    /// in the shell it is: 0 in the core, 1 at the surface
    /// (`ShellProfileAt`).
    pub fn at(&self, local: [f64; 3]) -> (f32, f32) {
        let mut radius = length(local);
        if radius > self.noise_start {
            let at = along(self.offset, local, self.frequency);
            let [.., a] = noise().sample(at);
            radius += self.displacement * (2.0 * e(a) - 1.0);
        }
        let outer = ((radius - 1.0) / self.width + 1.0).clamp(0.0, 1.0) as f32;
        (1.0 - outer * outer, outer)
    }
}
