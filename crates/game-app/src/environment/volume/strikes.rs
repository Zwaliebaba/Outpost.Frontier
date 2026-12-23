//! The volume's lightning (`nebula_volume.cpp`, `UpdateLightning` and what
//! it calls): strikes inside the drawn nebulae's clouds, point lights of
//! the ray march with a few pulses each, timed and coloured from the
//! nebula's own lightning; and the light the nearest casts on ships. The
//! random numbers are its own, so the shared `rand` runs as without it.

use neuron_client::render::volume::{REGISTERS, limit, register as reg};

use super::medium::{
    Medium, NoiseFrame, Puffs, Shell, along, dot, e, length, sub, through_rows, wide, zone_axis,
    zone_radii, zone_rows,
};
use super::settings::Settings;
use super::{Entry, Eye};
use crate::environment::fields::SpaceNebula;

/// Strikes alive over all nebulae (`kMaxStrikes`).
const STRIKES: usize = limit::LIGHTS;
/// The reference's clouds flash puff by puff; the volume counts their gap
/// as this many sources (`kCloudLightningSources`).
const CLOUD_SOURCES: f64 = 4.0;

/// `xorshift32` (`Random01`).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Random(u32);

impl Default for Random {
    fn default() -> Self {
        Random(0x9e37_79b9)
    }
}

impl Random {
    /// 0 to 1.
    fn next(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        f64::from(self.0 >> 8) / 16_777_216.0
    }

    fn range(&mut self, low: f64, high: f64) -> f64 {
        low + (high - low) * self.next()
    }

    /// Evenly in the unit ball.
    fn in_ball(&mut self) -> [f64; 3] {
        for _ in 0..16 {
            let p = [(); 3].map(|()| self.range(-1.0, 1.0));
            if dot(p, p) <= 1.0 {
                return p;
            }
        }
        [0.0; 3]
    }

    /// Evenly over the directions.
    fn direction(&mut self) -> [f64; 3] {
        let z = self.range(-1.0, 1.0);
        let (sin, cos) = self.range(0.0, std::f64::consts::TAU).sin_cos();
        let ring = (1.0 - z * z).max(0.0).sqrt();
        [ring * cos, ring * sin, z]
    }
}

/// A nebula's lightning in time (`FRegisteredNebula`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Schedule {
    /// When the next strike comes; `None` before the first.
    next: Option<f64>,
    /// The strikes left in a burst, and where it is.
    burst: u32,
    place: [f64; 3],
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Pulse {
    start: f64,
    strength: f64,
    decay: f64,
    offset: [f64; 3],
}

/// One strike (`FLightningStrike`).
#[derive(Clone, Debug, PartialEq)]
struct Strike {
    nebula: usize,
    place: [f64; 3],
    start: f64,
    lifetime: f64,
    /// The hue, its brightest channel 1.
    hue: [f32; 3],
    peak: f32,
    /// The clouds there.
    cloud: f32,
    radius: f64,
    pulses: Vec<Pulse>,
    /// This frame's brightness, 0 to 1.25, and its strongest pulse.
    level: f32,
    pulse: usize,
    ships: Ships,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Ships {
    mode: f32,
    intensity: f64,
    reach: f64,
}

impl Strike {
    /// Where it lights from this frame.
    fn position(&self) -> [f64; 3] {
        let offset = self.pulses.get(self.pulse).map_or([0.0; 3], |p| p.offset);
        along(self.place, offset, 1.0)
    }

    /// `StrikeEnvelope`: each pulse rises in 8 ms and decays.
    fn shine(&mut self, now: f64) -> f64 {
        let mut sum = 0.0;
        let mut strongest = 0.0;
        self.pulse = 0;
        for (i, p) in self.pulses.iter().enumerate() {
            let age = now - self.start - p.start;
            if age < 0.0 {
                continue;
            }
            let value = p.strength * (age / 0.008).min(1.0) * (-age / p.decay).exp();
            sum += value;
            if value > strongest {
                strongest = value;
                self.pulse = i;
            }
        }
        sum.min(1.25)
    }

    /// How much it matters to the camera.
    fn importance(peak: f64, radius: f64, square: f64) -> f64 {
        peak * radius * radius / (square + radius * radius + 1.0)
    }
}

/// What a nebula's file gives its strikes (`FLightningSource`).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Source {
    gap: f64,
    duration: f64,
    hue: [f32; 3],
    intensity: f64,
}

fn peak(c: [f32; 3]) -> f32 {
    c[0].max(c[1]).max(c[2])
}

impl Source {
    /// `ReadLightningSource`: the clouds' lightning, else the background's,
    /// else a strike in 8 seconds; the colours, dim tints in the files,
    /// half toward white.
    fn new(n: &SpaceNebula, s: &Settings) -> Source {
        let clouds = n.clouds.first().map(|c| &c.params);
        let background = &n.background_lightning;
        let or_one = |v: f32| if v > 0.0 { e(v) } else { 1.0 };
        let (gap, duration, intensity) = clouds
            .and_then(|c| {
                let gap = c.lightning_gap.filter(|g| *g > 0.0)?;
                (c.lightning_duration > 0.0).then(|| {
                    (
                        e(gap) / CLOUD_SOURCES,
                        e(c.lightning_duration),
                        or_one(c.lightning_intensity),
                    )
                })
            })
            .or_else(|| {
                (background.gap > 0.0 && background.duration > 0.0).then(|| {
                    (
                        e(background.gap),
                        e(background.duration),
                        or_one(background.intensity),
                    )
                })
            })
            .unwrap_or((8.0, 0.4, 1.0));
        let dynamic = &n.dynamic_lightning;
        let lit = |c: &[f32; 3]| peak(*c) > 0.0;
        let hue = if lit(&s.lightning_colour) {
            let bright = peak(s.lightning_colour);
            s.lightning_colour.map(|c| c.max(0.0) / bright)
        } else {
            clouds
                .and_then(|c| c.lightning_color)
                .filter(lit)
                .or(Some(dynamic.color).filter(|c| dynamic.duration > 0.0 && lit(c)))
                .or(Some(background.color).filter(lit))
                .map_or([0.75, 0.85, 1.0], |c| {
                    c.map(|v| 0.5 + 0.5 * v.max(0.0) / peak(c))
                })
        };
        Source {
            gap: gap / e(s.lightning_frequency_scale.max(0.01)),
            duration: (duration * e(s.lightning_duration_scale.max(0.01))).clamp(0.08, 3.0),
            hue,
            intensity,
        }
    }
}

/// The light the strikes cast on ships about the camera this frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct ShipLight {
    /// From the strike toward the camera.
    pub direction: [f32; 3],
    pub colour: [u8; 3],
    /// The strike's nebula lights ships that have no light of their own.
    pub anywhere: bool,
}

/// A frame's drawn nebula as the lightning reads it.
pub(super) struct Struck<'a> {
    pub nebula: &'a SpaceNebula,
    pub entry: &'a Entry,
}

/// How far a strike's light reaches (`StrikeRadius`): to the surface of
/// the cloud it is in, about a cloud's size away.
fn reach(s: &Settings, cloud: f64) -> f64 {
    if s.lightning_radius > 0.0 {
        e(s.lightning_radius)
    } else {
        1.5 * cloud
    }
}

/// The strikes and their schedules.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Strikes {
    random: Random,
    schedules: Vec<Schedule>,
    strikes: Vec<Strike>,
    /// The cores are seen through everything (a debug switch).
    show_positions: bool,
}

impl Strikes {
    /// `UpdateLightning`: strikes that are over or whose nebula is not
    /// drawn go; every drawn nebula's schedule runs; the brightness of
    /// each strike follows.
    pub fn update(
        &mut self,
        drawn: &[Struck<'_>],
        eye: Option<&Eye>,
        now: f64,
        force: bool,
        show_positions: bool,
    ) {
        self.show_positions = show_positions;
        let on = |i: usize| {
            drawn
                .iter()
                .find(|d| d.entry.nebula == i)
                .filter(|d| d.entry.settings.lightning_enabled > 0.5)
        };
        self.strikes
            .retain(|s| on(s.nebula).is_some() && now - s.start <= s.lifetime);
        if let Some(eye) = eye {
            for d in drawn {
                if d.entry.settings.lightning_enabled > 0.5 {
                    self.run(d, eye, now, force);
                }
            }
        }
        for strike in &mut self.strikes {
            let flicker = on(strike.nebula).map_or(0.0, |d| {
                e(d.entry.settings.lightning_flicker.clamp(0.0, 1.0))
            });
            let dip = 1.0 - flicker * 0.6 * self.random.next();
            strike.level = (strike.shine(now) * dip) as f32;
        }
    }

    /// One nebula's schedule.
    fn run(&mut self, d: &Struck<'_>, eye: &Eye, now: f64, force: bool) {
        let (n, s, index) = (d.nebula, &d.entry.settings, d.entry.nebula);
        if self.schedules.len() <= index {
            self.schedules.resize(index + 1, Schedule::default());
        }
        let source = Source::new(n, s);
        let mut plan = self.schedules[index];
        let mut next = match plan.next {
            Some(next) if force => {
                if next > now + 2.0 * source.duration + 0.1 {
                    now
                } else {
                    next
                }
            }
            None if force => now,
            // Not armed, or not drawn for long.
            Some(next) if now - next <= 2.0 * source.gap => next,
            _ => {
                plan.burst = 0;
                now + source.gap * 1.5 * self.random.next()
            }
        };
        if now >= next {
            let medium = Medium::new(n, s);
            let noise = NoiseFrame::new(&n.zone, s, &medium, &Puffs::new(n), now);
            let radius = reach(s, noise.cloud);
            let burst = plan.burst > 0 && !force;
            let far = !burst && !force && self.random.next() < e(s.lightning_far_chance);
            let about = burst.then_some(plan.place);
            next = match self.place(d, eye, &noise, medium.march, radius, far, about) {
                // Nothing cloudy enough: again shortly.
                None => {
                    plan.burst = 0;
                    now + 0.25
                }
                Some((place, cloud)) => {
                    let lifetime = self.strike(d, &source, place, cloud, radius, now, eye);
                    if burst {
                        plan.burst -= 1;
                    } else if !force && self.random.next() < e(s.lightning_burst_chance) {
                        plan.burst = if self.random.next() < 0.4 { 2 } else { 1 };
                        plan.place = place;
                    }
                    now + if plan.burst > 0 {
                        lifetime * self.random.range(0.5, 1.0) + self.random.range(0.05, 0.35)
                    } else if force {
                        lifetime * 1.1 + 0.05
                    } else {
                        source.gap * self.random.range(0.8, 1.5)
                    }
                }
            };
        }
        plan.next = Some(next);
        self.schedules[index] = plan;
    }

    /// `PlaceStrike`: of some random places the cloudiest, in no exclusion
    /// zone. From inside they lie about the camera, most of them in view;
    /// from outside anywhere in the zone, most on the camera's side; in a
    /// burst about its first strike.
    #[allow(clippy::too_many_arguments)]
    fn place(
        &mut self,
        d: &Struck<'_>,
        eye: &Eye,
        noise: &NoiseFrame,
        march: f64,
        radius: f64,
        far: bool,
        about: Option<[f64; 3]>,
    ) -> Option<([f64; 3], f32)> {
        let (n, s) = (d.nebula, &d.entry.settings);
        let zone = &n.zone;
        let centre = wide(zone.pos);
        let rows = zone_rows(zone);
        let shell = Shell::new(zone, s);
        let radii = zone_radii(zone);
        let nearest = e(s.lightning_min_distance.max(0.0));
        let farthest = e(s.lightning_max_distance).max(nearest + 1.0);
        let horizon = if s.lightning_far_distance > 0.0 {
            e(s.lightning_far_distance).max(farthest)
        } else {
            march.max(1.5 * farthest)
        };
        let bias = e(s.lightning_view_bias.clamp(0.0, 1.0));
        let side = through_rows(&rows, sub(eye.position, centre));
        let side = super::medium::unit(side, [0.0; 3]);
        let excluded: Vec<_> = n
            .exclusions
            .iter()
            .flat_map(|m| &m.zones)
            .map(|x| (wide(x.zone.pos), zone_rows(&x.zone)))
            .collect();
        let mut best: Option<([f64; 3], f32)> = None;
        for _ in 0..(s.lightning_candidates + 0.5).clamp(1.0, 32.0) as u32 {
            let place = if let Some(about) = about {
                along(about, self.random.in_ball(), radius * 0.6)
            } else if d.entry.inside {
                let direction = if self.random.next() < bias {
                    let [right, up, back] = eye.axes;
                    let x = self.random.range(-1.1, 1.1) * eye.tangents[0];
                    let y = self.random.range(-1.1, 1.1) * eye.tangents[1];
                    let ahead = along(along(back.map(|v| -v), right, x), up, y);
                    super::medium::unit(ahead, [0.0; 3])
                } else {
                    self.random.direction()
                };
                let part = self.random.next();
                let away = if far {
                    farthest + (horizon - farthest) * part
                } else {
                    nearest + (farthest - nearest) * part.sqrt()
                };
                along(eye.position, direction, away)
            } else {
                let mut p = self.random.in_ball();
                let facing = dot(p, side);
                if facing < 0.0 && self.random.next() < bias {
                    p = along(p, side, -2.0 * facing);
                }
                (0..3).fold(centre, |at, i| {
                    along(at, zone_axis(zone, i), 0.95 * radii[i] * p[i])
                })
            };
            let (body, outer) = shell.at(through_rows(&rows, sub(place, centre)));
            if body <= 0.0
                || excluded
                    .iter()
                    .any(|(at, rows)| length(through_rows(rows, sub(place, *at))) < 1.05)
            {
                continue;
            }
            let cloud = noise.base_cloud(place, outer * outer * shell.cloud_rise) * body;
            if best.is_none_or(|(_, most)| cloud > most) {
                best = Some((place, cloud));
            }
        }
        best.filter(|&(_, cloud)| far || about.is_some() || cloud >= s.lightning_min_density)
    }

    /// `SpawnStrike`: a new strike, in place of the least important one
    /// when all are alive and it matters more; its lifetime, 0 when it is
    /// dropped.
    #[allow(clippy::too_many_arguments)]
    fn strike(
        &mut self,
        d: &Struck<'_>,
        source: &Source,
        place: [f64; 3],
        cloud: f32,
        radius: f64,
        now: f64,
        eye: &Eye,
    ) -> f64 {
        let s = &d.entry.settings;
        let peak = source.intensity
            * e(s.lightning_intensity_scale.max(0.0))
            * self.random.range(0.6, 1.0);
        if self.strikes.len() >= STRIKES {
            let square = |p: [f64; 3]| {
                let to = sub(p, eye.position);
                dot(to, to)
            };
            let least = self
                .strikes
                .iter()
                .map(|s| Strike::importance(e(s.level * s.peak), s.radius, square(s.position())))
                .enumerate()
                .min_by(|a, b| a.1.total_cmp(&b.1));
            match least {
                Some((i, least)) if Strike::importance(peak, radius, square(place)) > least => {
                    self.strikes.swap_remove(i);
                }
                _ => return 0.0,
            }
        }
        // Two to four pulses: the first at once and strongest, the others
        // later, weaker, shorter and a little aside.
        let count = (2 + (self.random.next() * 3.0) as usize).min(4);
        let aside = radius * e(s.lightning_pulse_jitter.max(0.0));
        let mut pulses = vec![Pulse {
            start: 0.0,
            strength: 1.0,
            decay: source.duration * self.random.range(0.10, 0.22),
            offset: [0.0; 3],
        }];
        for _ in 1..count {
            pulses.push(Pulse {
                start: source.duration * self.random.range(0.12, 0.8),
                strength: self.random.range(0.35, 1.0),
                decay: source.duration * self.random.range(0.05, 0.15),
                offset: self.random.in_ball().map(|v| v * aside),
            });
        }
        for p in &mut pulses {
            p.decay = p.decay.max(0.015);
        }
        let lifetime = pulses
            .iter()
            .map(|p| p.start + 5.0 * p.decay)
            .fold(0.0, f64::max);
        self.strikes.push(Strike {
            nebula: d.entry.nebula,
            place,
            start: now,
            lifetime,
            hue: source.hue,
            peak: peak as f32,
            cloud,
            radius,
            pulses,
            level: 0.0,
            pulse: 0,
            ships: Ships {
                mode: s.lightning_lights_ships,
                intensity: e(s.lightning_ship_intensity.max(0.0)),
                reach: if s.lightning_ship_distance > 0.0 {
                    e(s.lightning_ship_distance)
                } else {
                    3.0 * radius
                },
            },
        });
        lifetime
    }

    /// The strikes' registers of one nebula, the nearest first; how many
    /// (`FillLightConstants`). All of them lift the haze's ambient a
    /// little.
    pub fn registers(
        &self,
        out: &mut [[f32; 4]; REGISTERS],
        entry: &Entry,
        camera: [f64; 3],
        cloud: f64,
        march: f64,
    ) -> usize {
        let s = &entry.settings;
        if s.lightning_enabled <= 0.5 {
            return 0;
        }
        let mut lights: Vec<_> = self
            .strikes
            .iter()
            .filter(|strike| strike.nebula == entry.nebula)
            .map(|strike| {
                let to = sub(strike.position(), camera);
                (dot(to, to), to, strike)
            })
            .collect();
        let cap = march.max(1.0);
        for (square, _, strike) in &lights {
            let flash = e(strike.level * strike.peak * s.lightning_haze_flash.max(0.0))
                / (1.0 + square / (cap * cap));
            for i in 0..3 {
                out[reg::AMBIENT][i] += strike.hue[i] * flash as f32;
            }
        }
        lights.retain(|(.., strike)| strike.level > 0.002 || self.show_positions);
        lights.sort_by(|a, b| a.0.total_cmp(&b.0));
        lights.truncate(limit::LIGHTS);
        for (i, (square, to, strike)) in lights.iter().enumerate() {
            let level = if self.show_positions {
                strike.level.max(0.3)
            } else {
                strike.level
            } * strike.peak;
            let [x, y, z] = super::medium::narrow(*to);
            out[reg::LIGHT_POSITIONS + i] = [x, y, z, strike.cloud];
            let [r, g, b] = strike.hue.map(|c| c * level);
            out[reg::LIGHT_COLOURS + i] = [r, g, b, *square as f32];
        }
        let radius = reach(s, cloud);
        let core = e(s.lightning_core_size.clamp(0.01, 1.0)) * radius;
        let glow = e(s.lightning_core_glow_size.max(0.001)) * radius;
        let g = s.lightning_phase_g.clamp(-0.9, 0.9);
        let shadow = s.lightning_shadow;
        out[reg::LIGHT_SHAPE] = [
            (core * core) as f32,
            (1.0 / (radius * radius)) as f32,
            1.0 - g * g,
            if shadow >= 0.5 {
                s.lightning_shadow_density.max(0.0)
            } else {
                0.0
            },
        ];
        out[reg::LIGHT_MORE] = [
            (1.0 / (glow * glow)) as f32,
            s.lightning_haze_scale.max(0.0),
            s.lightning_core_emission.max(0.0),
            f32::from(u8::from(shadow >= 1.5)),
        ];
        out[reg::LIGHT_EXTRA] = [
            f32::from(u8::from(self.show_positions)),
            (radius * radius) as f32,
            1.0 + g * g,
            2.0 * g,
        ];
        lights.len()
    }

    /// The strike that lights the camera's surroundings most, as a light
    /// (`DriveShipLight`).
    pub fn ship_light(&self, camera: [f64; 3]) -> Option<ShipLight> {
        let (level, strike) = self
            .strikes
            .iter()
            .filter(|s| s.ships.mode >= 0.5)
            .filter_map(|s| {
                let to = sub(s.position(), camera);
                let part = dot(to, to) / (s.ships.reach * s.ships.reach);
                let fade = 1.0 - part;
                (part < 1.0).then(|| {
                    let level = e(s.level) * s.ships.intensity;
                    let at = Strike::importance(level, s.radius, dot(to, to));
                    (at * fade * fade, s)
                })
            })
            .max_by(|a, b| a.0.total_cmp(&b.0))?;
        let colour = strike
            .hue
            .map(|c| ((e(c) * level).clamp(0.0, 1.0) * 255.0 + 0.5) as u8);
        colour.iter().any(|&c| c > 1).then(|| ShipLight {
            direction: super::medium::narrow(super::medium::unit(
                sub(camera, strike.position()),
                [0.0, -1.0, 0.0],
            )),
            colour,
            anywhere: strike.ships.mode >= 1.5,
        })
    }

    /// The brightest strike the camera sees, as a byte, of those nearer than
    /// `lightning_max_distance`.
    pub fn seen(&self, eye: &Eye, entries: &[Entry]) -> Option<u8> {
        let [right, up, back] = eye.axes;
        self.strikes
            .iter()
            .filter(|strike| {
                let to = sub(strike.position(), eye.position);
                let ahead = -dot(to, back);
                let farthest = entries
                    .iter()
                    .find(|entry| entry.nebula == strike.nebula)
                    .map_or(0.0, |entry| e(entry.settings.lightning_max_distance));
                ahead > 0.0
                    && length(to) <= farthest
                    && dot(to, right).abs() < ahead * eye.tangents[0]
                    && dot(to, up).abs() < ahead * eye.tangents[1]
            })
            .map(|strike| (strike.level.clamp(0.0, 1.0) * 255.0) as u8)
            .max()
    }

    /// Every strike goes, and the schedules (`UnregisterNebula`).
    pub fn clear(&mut self) {
        self.strikes.clear();
        self.schedules.clear();
    }
}
