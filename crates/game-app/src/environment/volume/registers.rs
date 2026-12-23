//! The ray march's registers of one nebula (`nebula_volume.cpp`,
//! `BuildRaymarchConstants`; the layout is `nebula_volume.hlsl`'s). The
//! camera's own and the targets' are the renderer's.

use neuron_client::render::volume::{REGISTERS, Tone, VolumeDraw, limit, register as reg};

use super::medium::{
    Lookup, Medium, NoiseFrame, Puffs, Shell, along, dot, e, largest_radius, length, narrow,
    positive, sub, through_rows, unit, wide, zone_axis, zone_rows,
};
use super::settings::View;
use super::{Entry, Notes, strikes::Strikes};
use crate::environment::fields::SpaceNebula;

/// Each shadow step is this much longer than the one before
/// (`kShadowStepGrowth`).
const SHADOW_GROWTH: f64 = 1.6;
/// The part of the key light the shaders' medium scatters. They are the
/// port's own (D1733): a quarter makes the inside of he01's Badlands about as
/// bright as the plain nebula there.
const KEY_SHARE: f32 = 0.25;

fn with(v: [f64; 3], w: f64) -> [f32; 4] {
    let [x, y, z] = narrow(v);
    [x, y, z, w as f32]
}

fn colour(c: [f32; 3], scale: f32, w: f32) -> [f32; 4] {
    [c[0] * scale, c[1] * scale, c[2] * scale, w]
}

fn peak(c: [f32; 3]) -> f32 {
    c[0].max(c[1]).max(c[2])
}

/// The system's first star as the key light sees it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct KeyStar {
    /// Its world position.
    pub position: [f32; 3],
    /// Its glow's inner colour.
    pub colour: [f32; 3],
}

/// The frame about one nebula.
pub(super) struct Scene<'a> {
    pub nebula: &'a SpaceNebula,
    pub entry: &'a Entry,
    pub camera: [f64; 3],
    pub star: Option<KeyStar>,
    pub notes: &'a Notes,
    pub strikes: &'a Strikes,
    pub view: View,
    pub time: f64,
}

impl Scene<'_> {
    /// The draw.
    pub fn draw(&self) -> VolumeDraw {
        let (n, s) = (self.nebula, &self.entry.settings);
        let zone = &n.zone;
        let mut out = Box::new([[0.0; 4]; REGISTERS]);
        let medium = Medium::new(n, s);
        let puffs = Puffs::new(n);
        let noise = NoiseFrame::new(zone, s, &medium, &puffs, self.time);
        let (haze, cloud) = match self.view {
            View::Haze => (medium.haze, 0.0),
            View::Clouds => (0.0, medium.cloud),
            _ => (medium.haze, medium.cloud),
        };
        let debug = match self.view {
            View::Density => 1.0,
            View::Shadow => 2.0,
            _ => 0.0,
        };

        let centre = sub(wide(zone.pos), self.camera);
        let rows = zone_rows(zone);
        out[reg::ZONE_CENTRE] = with(centre, 0.0);
        for i in 0..3 {
            out[reg::ZONE_ROWS + i] = with(rows[i], 0.0);
        }
        self.shell(&mut out, &rows, centre, &noise);
        let exclusions = self.exclusions(&mut out, &medium);

        out[reg::MARCH] = [
            s.step_count.clamp(1.0, limit::STEPS as f32),
            medium.march as f32,
            s.step_distribution.clamp(0.25, 4.0),
            s.jitter.clamp(0.0, 1.0),
        ];
        out[reg::MEDIUM] = [haze as f32, cloud as f32, medium.fog_near as f32, debug];

        // The noise space about the camera; each lookup's place there.
        out[reg::NOISE_UP] = with(noise.up, noise.stretch - 1.0);
        let camera = noise.stretched(self.camera);
        for lookup in Lookup::ALL {
            let index = lookup as usize;
            out[reg::TILE_OFFSETS + index] =
                with(noise.tile(lookup, camera), 1.0 / noise.tiles[index]);
        }
        let (low, slope) = noise.ramp;
        out[reg::SHAPE] = [
            low,
            slope,
            s.erosion.clamp(0.0, 0.95),
            s.wispiness.clamp(0.0, 1.0),
        ];
        let near = s.cloud_near_fade_scale.max(0.0);
        let [fade_a, fade_b] = puffs.near_fade;
        let fade_b = if fade_b > fade_a {
            fade_b
        } else {
            fade_a + 1.0
        };
        let (fade_a, fade_b) = (fade_a * near, fade_b * near);
        out[reg::WARP] = [
            noise.warp as f32,
            fade_a,
            fade_b,
            f32::from(u8::from(s.haze_tail > 0.5)),
        ];

        self.colours(
            &mut out,
            &puffs,
            &noise,
            cloud,
            1.0 / (fade_b - fade_a).max(1.0),
        );
        out[reg::HAZE_GLOW][3] = if medium.fog_near > 0.0 {
            (1.0 / medium.fog_near) as f32
        } else {
            0.0
        };
        self.key_light(&mut out, &puffs, &noise, &rows);
        self.shadow_steps(&mut out, &noise, cloud);

        let lights = if debug > 0.0 {
            0
        } else {
            self.strikes
                .registers(&mut out, self.entry, self.camera, noise.cloud, medium.march)
        };
        out[reg::COUNTS] = [exclusions as f32, lights as f32, 0.0, 1.0];

        let range = s.lod_end_distance - s.lod_start_distance;
        out[reg::LOD] = [
            s.lod_start_distance.max(0.0),
            if range > 1.0 { 1.0 / range } else { 0.0 },
            s.lod_min_step_fraction.clamp(0.05, 1.0),
            s.lod_shadow_switch.clamp(0.001, 2.0),
        ];
        let texel = noise.tiles[Lookup::Detail as usize]
            / neuron_client::render::volume::noise::SIZE as f64;
        out[reg::EXTERIOR] = [
            self.entry.strength.clamp(0.0, 1.0),
            0.0,
            if s.lod_detail_fade > 0.5 && texel > 1.0e-3 {
                (1.0 / texel) as f32
            } else {
                0.0
            },
            0.0,
        ];
        if s.exterior_shadow_density > 0.0 {
            out[reg::BUDGET][3] = 1.0 / s.exterior_shadow_fade_in.max(1.0);
            out[reg::MACRO_SHADOW][0] = (medium.haze * e(s.exterior_shadow_density)) as f32;
        }
        self.notes(&mut out);

        VolumeDraw {
            registers: out,
            scale: s.resolution_scale,
            tone: if debug > 0.0 {
                Tone::NONE
            } else {
                Tone {
                    exposure: s.exposure.max(0.0),
                    mode: s.tonemap.clamp(0.0, 2.0),
                    white: s.tonemap_white,
                }
            },
            depth_threshold: s.upsample_depth_threshold,
        }
    }

    /// The outer shell and the halo, and how much the shell thins with the
    /// camera outside: not in the core, wholly at the drawn bound.
    fn shell(
        &self,
        out: &mut [[f32; 4]; REGISTERS],
        rows: &[[f64; 3]; 3],
        centre: [f64; 3],
        noise: &NoiseFrame,
    ) {
        let s = &self.entry.settings;
        let shell = Shell::new(&self.nebula.zone, s);
        out[reg::SHELL] = [
            (1.0 / shell.width) as f32,
            shell.displacement as f32,
            shell.noise_start as f32,
            shell.cloud_rise,
        ];
        out[reg::HALO] = [
            shell.halo_end as f32,
            shell.inverse_halo as f32,
            shell.halo_density,
            (shell.bound * shell.bound) as f32,
        ];
        out[reg::SHELL_NOISE] = with(shell.offset, shell.frequency);
        let inner = 1.0 - shell.width;
        let radius = length(through_rows(rows, centre));
        let outside = ((radius - inner) / (shell.bound - inner)).clamp(0.0, 1.0);
        let outside = outside * outside * (3.0 - 2.0 * outside);
        let (low, slope) = noise.ramp;
        out[reg::SHELL_MORE] = [
            ((e(s.exterior_shell_density.clamp(0.0, 4.0)) - 1.0) * outside) as f32,
            s.far_cloud_softening.max(0.0),
            s.far_detail_fade.clamp(0.0, 1.0),
            // The middle of the ramp; without clouds above every value.
            if low < 1.5 { low + 0.5 / slope } else { 1000.0 },
        ];
    }

    /// The exclusion zones nearest the camera, the nearest first; how
    /// many.
    fn exclusions(&self, out: &mut [[f32; 4]; REGISTERS], medium: &Medium) -> usize {
        let s = &self.entry.settings;
        let mut picks: Vec<_> = self
            .nebula
            .exclusions
            .iter()
            .flat_map(|m| &m.zones)
            .map(|x| {
                let to = sub(wide(x.zone.pos), self.camera);
                (length(to) - e(x.zone.radius()), to, x)
            })
            .collect();
        picks.sort_by(|a, b| a.0.total_cmp(&b.0));
        picks.truncate(limit::EXCLUSIONS);
        for (i, (_, to, x)) in picks.iter().enumerate() {
            out[reg::EXCLUSION_CENTRES + i] =
                with(*to, 1.0 / e(x.zone.edge_fraction.clamp(0.001, 1.0)));
            let rows = zone_rows(&x.zone);
            let last = [
                medium.inside_exclusion(x, s) - 1.0,
                // A hair larger, against the span test's rounding.
                largest_radius(&x.zone) * 1.001 + 1.0,
                0.0,
            ];
            for row in 0..3 {
                out[reg::EXCLUSION_ROWS[row] + i] = with(rows[row], last[row]);
            }
        }
        picks.len()
    }

    /// The colours: the haze scatters the fog colour's hue and glows in
    /// it, the clouds have the puffs' colours; the ambient is the
    /// nebula's; the occlusion looks up the zone's axis.
    fn colours(
        &self,
        out: &mut [[f32; 4]; REGISTERS],
        puffs: &Puffs,
        noise: &NoiseFrame,
        cloud: f64,
        inverse_fade: f32,
    ) {
        let (n, s) = (self.nebula, &self.entry.settings);
        let fog = n.fog_color;
        let bright = peak(fog);
        let hue = if bright > 1.0e-4 {
            s.haze_albedo / bright
        } else {
            0.0
        };
        out[reg::HAZE_ALBEDO] = colour(fog, hue, 0.0);
        out[reg::HAZE_GLOW] = colour(fog, s.haze_emission, 0.0);
        out[reg::CLOUD_GLOW] = colour(fog, s.emission, s.powder_strength.clamp(0.0, 1.0));
        let [a, b] = puffs.colours;
        let powder = (cloud * 2.0 * noise.detail) as f32;
        out[reg::PUFF_COLOUR_A] = colour(a, s.cloud_brightness, powder);
        out[reg::PUFF_COLOUR_B] = colour(b, s.cloud_brightness, inverse_fade);
        let delta = [0, 1, 2].map(|i| b[i] - a[i]);
        out[reg::PUFF_COLOUR_DELTA] = colour(delta, s.cloud_brightness, 0.0);
        let above = if s.ao_distance > 0.0 {
            e(s.ao_distance)
        } else {
            0.5 * noise.cloud / noise.stretch
        };
        out[reg::AMBIENT] = colour(
            n.ambient.unwrap_or_default().map(|c| f32::from(c) / 255.0),
            s.ambient_scale,
            (cloud * above * positive(s.ao_strength)) as f32,
        );
        out[reg::OCCLUSION_PROBE] = with(noise.up.map(|v| v * above * noise.stretch), 0.0);
    }

    /// The key light's direction and colour (`c25` to `c27`): the star the
    /// nebula lets through, or the fixed one.
    fn key(&self, puffs: &Puffs) -> ([f64; 3], [f32; 3]) {
        let (n, s) = (self.nebula, &self.entry.settings);
        let zone = &n.zone;
        let [burn, _] = n.sun_burnthrough;
        if s.key_light_source < 0.5
            && burn > 0.0
            && let Some(star) = self.star
        {
            // From far outside a nebula is lit from its own place.
            let outside = e(self.entry.distance);
            let weight = outside / (outside + largest_radius(zone) + 1.0);
            let from = along(self.camera, sub(wide(zone.pos), self.camera), weight);
            let to = sub(star.position.map(e), from);
            if length(to) > 1.0 {
                let bright = peak(star.colour);
                let intensity = burn * s.key_light_intensity.max(0.0);
                let tint = star.colour.map(|c| {
                    let hue = if bright > 0.0 { c / bright } else { 1.0 };
                    (0.5 + 0.5 * hue) * intensity
                });
                return (unit(to, [0.0, 1.0, 0.0]), tint);
            }
        }
        let local = unit(s.key_light_dir.map(e), [0.0, 1.0, 0.0]);
        let mut world = [0.0; 3];
        for (axis, by) in local.into_iter().enumerate() {
            world = along(world, zone_axis(zone, axis), by);
        }
        let mut tint = s.key_light_colour;
        if tint.iter().sum::<f32>() <= 0.0 {
            let [a, _] = puffs.colours;
            let bright = peak(a);
            tint = a.map(|c| {
                if bright > 0.0 {
                    0.5 + 0.5 * c / bright
                } else {
                    1.0
                }
            });
        }
        let intensity = s.key_light_fixed_intensity.max(0.0);
        (unit(world, [0.0, 1.0, 0.0]), tint.map(|c| c * intensity))
    }

    fn key_light(
        &self,
        out: &mut [[f32; 4]; REGISTERS],
        puffs: &Puffs,
        noise: &NoiseFrame,
        rows: &[[f64; 3]; 3],
    ) {
        let s = &self.entry.settings;
        let (direction, tint) = self.key(puffs);
        out[reg::KEY_DIR] = with(direction, e(s.phase_g.clamp(0.0, 0.95)));
        out[reg::KEY_COLOUR] = colour(tint, KEY_SHARE, s.phase_back_g.clamp(0.0, 0.95));
        out[reg::KEY_NOISE] = with(
            noise.stretched(direction),
            e(s.phase_back_weight.clamp(0.0, 1.0)),
        );
        let extinction = s.ms_extinction.clamp(0.0, 1.0);
        out[reg::SCATTER] = [
            s.ms_strength.clamp(0.0, 1.0),
            extinction,
            s.ms_phase.clamp(0.0, 1.0),
            extinction * extinction,
        ];
        let local = through_rows(rows, direction);
        out[reg::KEY_LOCAL] = with(local, dot(local, local).max(1.0e-12));
    }

    /// The samples toward the key light, each in its step's middle with
    /// the optical depth of a full cloud there; for the lower level of
    /// detail the steps in pairs.
    fn shadow_steps(&self, out: &mut [[f32; 4]; REGISTERS], noise: &NoiseFrame, cloud: f64) {
        let s = &self.entry.settings;
        let steps = (s.shadow_steps.clamp(0.0, limit::SHADOW_STEPS as f32) + 0.5) as usize;
        if steps == 0 {
            return;
        }
        let reach = if s.shadow_distance > 0.0 {
            e(s.shadow_distance)
        } else {
            noise.cloud
        };
        let sigma = cloud * positive(s.shadow_density);
        let parts: Vec<f64> = (0..steps as i32).map(|i| SHADOW_GROWTH.powi(i)).collect();
        let first = reach / parts.iter().sum::<f64>();
        let mut covered = 0.0;
        for (pair, two) in parts.chunks(2).enumerate() {
            let start = covered;
            for (i, part) in two.iter().enumerate() {
                let step = first * part;
                out[reg::SHADOW_STEPS + pair * 2 + i] = [
                    (covered + 0.5 * step) as f32,
                    (sigma * step) as f32,
                    0.0,
                    0.0,
                ];
                covered += step;
            }
            let span = covered - start;
            out[reg::SHADOW_STEPS_HALF + pair] =
                [(start + 0.5 * span) as f32, (sigma * span) as f32, 0.0, 0.0];
        }
    }

    /// What the scene's depth does not hold: the far planets, the stars'
    /// glows, the fading asteroids.
    fn notes(&self, out: &mut [[f32; 4]; REGISTERS]) {
        let s = &self.entry.settings;
        let mut spheres: Vec<_> = self
            .notes
            .spheres
            .iter()
            .filter_map(|&(centre, radius)| {
                let to = sub(centre.map(e), self.camera);
                let (away, radius) = (length(to), e(radius));
                // A camera inside: the depth has it.
                (radius > 0.0 && away > radius).then_some((radius / away, to, radius))
            })
            .collect();
        // The largest on screen.
        spheres.sort_by(|a, b| b.0.total_cmp(&a.0));
        for i in 0..limit::FAR_SPHERES {
            out[reg::FAR_SPHERES + i] = match spheres.get(i) {
                Some(&(_, to, radius)) => with(to, dot(to, to) - radius * radius),
                None => [0.0, 0.0, 0.0, 1.0e30],
            };
        }
        out[reg::STAR_DISTANCES] = [-1.0, -1.0, -1.0, 0.0];
        let weight = s.star_glow_weight.max(0.0);
        for (i, glow) in self.notes.glows.iter().take(limit::STAR_GLOWS).enumerate() {
            let to = sub(glow.position.map(e), self.camera);
            let away = length(to);
            if glow.radius <= 1.0 || away <= 1.0 {
                continue;
            }
            out[reg::STAR_GLOWS + i] = with(to, 1.0 / e(glow.radius));
            out[reg::STAR_DISTANCES][i] = away as f32;
            out[reg::STAR_WEIGHTS][i] = weight * glow.alpha.clamp(0.0, 1.0);
        }
        // A pixel's depth is its rock's surface, up to a cube before the
        // cube's centre, which the rock faded by.
        if let Some(fade) = self.notes.asteroid_fade
            && fade.band > 0.0
        {
            out[reg::ASTEROID_FADE] = [
                fade.end - fade.cube,
                1.0 / fade.band,
                fade.end + fade.cube,
                0.0,
            ];
        }
    }
}
