//! The space dust around the camera (`space_dust.cpp`, work package P5.8):
//! the system's dust and the dust of the zone the camera is in, each a
//! particle effect placed 60 units ahead of the camera, its intensity from
//! the dust detail, the zone's particle count and the camera's immersion
//! in the zone; a zone's dust fades out after the camera leaves it.
//!
//! The effects themselves are the particle system's (P5.6): this module
//! drives them through [`DustEffects`] and keeps what the reference keeps.

use neuron_core::math::{Matrix, Transform, Vector, mul_transform};

/// The dust frame's distance along the camera's Z axis.
const OFFSET_Z: f32 = -60.0;
/// The zone dust runs only above this detail.
const DETAIL_THRESHOLD: f32 = 0.75;
/// A particle's share of the intensity.
const INTENSITY_PER_PARTICLE: f32 = 0.002;
/// A zone flagged as a dust zone without a count has this many.
const DEFAULT_ZONE_PARTICLES: i32 = 0x32;
/// The fading dust dies at this level or below.
const FADE_CUTOFF: f64 = 1e-5;

/// What the dust asks the particle system: start an effect by archetype
/// name (none when the name has no archetype, which is reported), place it
/// with an intensity, and kill and release it.
pub trait DustEffects {
    /// An effect handle.
    type Effect;
    /// `ParticleEffectCreate` and `Start` on the archetype named `name`:
    /// the effect, started or not (an unknown name is reported).
    fn create(&mut self, name: &[u8]) -> Self::Effect;
    /// The effect placed on the dust frame with `intensity`, marked and
    /// linked for the frame.
    fn place(&mut self, effect: &mut Self::Effect, frame: &Transform, intensity: f32);
    /// `Kill`, then `ParticleEffectRelease`.
    fn release(&mut self, effect: Self::Effect);
}

/// The zone the dust frame is in, when it is a dust zone: its dust's
/// name, its particle count (0 for the default) and the frame's immersion
/// in it.
#[derive(Clone, Debug, PartialEq)]
pub struct DustZone {
    /// `GetSpacedust`'s name (empty without one).
    pub name: Vec<u8>,
    /// `spacedust_maxparticles`.
    pub particles: i32,
    /// `GetImmersion` at the dust frame.
    pub immersion: f32,
}

/// The dust's state (`G_SystemDust`, `G_ZoneDust` and the others).
#[derive(Debug)]
pub struct SpaceDust<E> {
    /// The system's dust name.
    pub system_dust: Vec<u8>,
    /// The system dust's particles at full detail (0x50 once set).
    pub at_full_detail: i32,
    /// At zero detail (0x1e once set).
    pub at_zero_detail: i32,
    /// The current zone's dust name.
    pub zone_dust: Vec<u8>,
    /// The current zone's particles.
    pub zone_particles: i32,
    /// The fading zone's particles.
    pub fading_particles: i32,
    /// The system's effect.
    pub system: Option<E>,
    /// The current zone's effect.
    pub zone: Option<E>,
    /// The previous zone's effect, fading.
    pub fading: Option<E>,
    /// The intensities placed this frame: fading, zone, system (`None`
    /// for an effect not placed).
    pub levels: [Option<f32>; 3],
}

impl<E> Default for SpaceDust<E> {
    fn default() -> Self {
        Self {
            system_dust: Vec::new(),
            at_full_detail: 0,
            at_zero_detail: 0,
            zone_dust: Vec::new(),
            zone_particles: 0,
            fading_particles: 0,
            system: None,
            zone: None,
            fading: None,
            levels: [None; 3],
        }
    }
}

/// The dust frame: the camera's transform times a step of 60 back along
/// its Z axis.
#[must_use]
pub fn dust_frame(camera: &Transform) -> Transform {
    let offset = Transform {
        rotation: Matrix::IDENTITY,
        translation: Vector::new(0.0, 0.0, OFFSET_Z),
    };
    mul_transform(camera, &offset)
}

/// The zone property flag of a dust zone.
pub const DUST_ZONE: u32 = 0x20_0000;

/// `SpaceDustUpdate`'s zone at `point` in `system`: the smallest zone
/// flagged [`DUST_ZONE`] there (`GetSmallestZoneWithPropertiesAt`), with
/// its dust name, its particle count and the point's immersion in it.
#[must_use]
pub fn dust_zone_at(
    data: &game_sim::data::config::GameData,
    system: u32,
    point: Vector,
) -> Option<DustZone> {
    let zone = data
        .universe
        .smallest_zone_with_properties_at(system, point, DUST_ZONE)
        .and_then(|z| data.universe.zones.get(&z))?;
    #[allow(clippy::cast_possible_truncation)]
    Some(DustZone {
        name: data.strings.get(zone.spacedust).to_vec(),
        particles: zone.spacedust_max_particles,
        immersion: zone.immersion(point) as f32,
    })
}

impl<E> SpaceDust<E> {
    /// `SpaceDustSetSystemDust`: the system's dust name, its counts set,
    /// the zone dust forgotten (its effects stay until the next update).
    pub fn set_system_dust(&mut self, name: &[u8]) {
        self.system_dust = name.to_vec();
        self.at_full_detail = 0x50;
        self.at_zero_detail = 0x1e;
        self.zone_dust.clear();
        self.zone_particles = 0;
        self.fading_particles = 0;
    }

    fn release_zone(&mut self, fx: &mut impl DustEffects<Effect = E>) {
        if let Some(e) = self.fading.take() {
            fx.release(e);
        }
        if let Some(e) = self.zone.take() {
            fx.release(e);
        }
        self.zone_dust.clear();
        self.zone_particles = 0;
        self.fading_particles = 0;
    }

    /// `SpaceDustShutdown`: every effect released, the names cleared.
    pub fn shutdown(&mut self, fx: &mut impl DustEffects<Effect = E>) {
        self.release_zone(fx);
        if let Some(e) = self.system.take() {
            fx.release(e);
        }
        self.system_dust.clear();
        self.at_full_detail = 0;
    }

    /// `SpaceDustUpdate`: with the background option off every effect
    /// goes. Above the detail threshold, the dust zone at the dust frame
    /// (`zone_at`) gives the zone dust: a new name moves the current
    /// effect to the fading slot (killing the one there) and starts its
    /// own; the fading effect follows the leftover share of the camera's
    /// immersion until its level is gone; the current one its zone's
    /// particles times the immersion. At or below the threshold the zone
    /// dust goes. The system's effect is placed at a level between its
    /// counts at zero and full detail, or started once named.
    pub fn update(
        &mut self,
        camera: &Transform,
        detail: f32,
        background: bool,
        zone_at: impl FnOnce(Vector) -> Option<DustZone>,
        fx: &mut impl DustEffects<Effect = E>,
    ) {
        self.levels = [None; 3];
        if !background && (self.system.is_some() || self.zone.is_some() || self.fading.is_some()) {
            self.release_zone(fx);
            if let Some(e) = self.system.take() {
                fx.release(e);
            }
        }
        let frame = dust_frame(camera);
        if detail > DETAIL_THRESHOLD {
            let (name, particles, blend) = match zone_at(frame.translation) {
                Some(z) => {
                    let particles = if z.particles == 0 {
                        DEFAULT_ZONE_PARTICLES
                    } else {
                        z.particles
                    };
                    (z.name, particles, z.immersion)
                }
                None => (Vec::new(), 0, 1.0),
            };
            if name != self.zone_dust {
                self.zone_dust.clone_from(&name);
                if let Some(e) = self.fading.take() {
                    fx.release(e);
                }
                self.fading = self.zone.take();
                self.fading_particles = self.zone_particles;
                if !name.is_empty() {
                    self.zone = Some(fx.create(&name));
                }
            }
            self.zone_particles = particles;
            if let Some(mut e) = self.fading.take() {
                let fade = (f64::from(self.fading_particles) * f64::from(INTENSITY_PER_PARTICLE))
                    * (1.0 - f64::from(blend));
                if fade > FADE_CUTOFF || fade.is_nan() {
                    let level = fade as f32;
                    fx.place(&mut e, &frame, level);
                    self.levels[0] = Some(level);
                    self.fading = Some(e);
                } else {
                    fx.release(e);
                }
            }
            if let Some(e) = self.zone.as_mut() {
                let level = ((f64::from(self.zone_particles) * f64::from(INTENSITY_PER_PARTICLE))
                    * f64::from(blend)) as f32;
                fx.place(e, &frame, level);
                self.levels[1] = Some(level);
            }
        } else {
            self.release_zone(fx);
        }
        if let Some(e) = self.system.as_mut() {
            let d = f64::from(detail);
            let level = (((1.0 - d) * f64::from(self.at_zero_detail)
                + f64::from(self.at_full_detail) * d)
                * 0.002) as f32;
            fx.place(e, &frame, level);
            self.levels[2] = Some(level);
            return;
        }
        if !self.system_dust.is_empty() {
            self.system = Some(fx.create(&self.system_dust.clone()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Effects as numbers, with the calls logged.
    #[derive(Default)]
    struct Log {
        next: u32,
        calls: Vec<String>,
    }

    impl DustEffects for Log {
        type Effect = u32;
        fn create(&mut self, name: &[u8]) -> u32 {
            self.next += 1;
            self.calls.push(format!(
                "create {} {}",
                String::from_utf8_lossy(name),
                self.next
            ));
            self.next
        }
        fn place(&mut self, e: &mut u32, _: &Transform, level: f32) {
            self.calls.push(format!("place {e} {level}"));
        }
        fn release(&mut self, e: u32) {
            self.calls.push(format!("release {e}"));
        }
    }

    fn zone(name: &str, immersion: f32) -> Option<DustZone> {
        Some(DustZone {
            name: name.as_bytes().to_vec(),
            particles: 0,
            immersion,
        })
    }

    #[test]
    fn the_zone_dust_fades_after_the_camera_leaves() {
        let mut dust: SpaceDust<u32> = SpaceDust::default();
        let mut fx = Log::default();
        dust.set_system_dust(b"sys");
        let cam = Transform::IDENTITY;
        // The first frame starts the zone's and the system's effects.
        dust.update(
            &cam,
            1.0,
            true,
            |p| {
                assert_eq!(p, Vector::new(0.0, 0.0, -60.0), "60 ahead");
                zone("gas", 1.0)
            },
            &mut fx,
        );
        assert_eq!(fx.calls, ["create gas 1", "place 1 0.1", "create sys 2"]);
        fx.calls.clear();
        dust.update(&cam, 1.0, true, |_| zone("gas", 0.5), &mut fx);
        assert_eq!(fx.calls, ["place 1 0.05", "place 2 0.16"]);
        assert_eq!(dust.levels, [None, Some(0.05), Some(0.16)]);
        fx.calls.clear();
        // Into another zone a quarter deep: the gas fades on the
        // leftover share while the ice starts.
        dust.update(&cam, 1.0, true, |_| zone("ice", 0.25), &mut fx);
        assert_eq!(
            fx.calls,
            [
                "create ice 3",
                "place 1 0.075",
                "place 3 0.025",
                "place 2 0.16"
            ]
        );
        fx.calls.clear();
        // Out of every zone (immersion 1): the ice dies at once.
        dust.update(&cam, 1.0, true, |_| None, &mut fx);
        assert_eq!(fx.calls, ["release 1", "release 3", "place 2 0.16"]);
        fx.calls.clear();
        // Low detail: the zone dust goes; the system's level follows the
        // detail.
        dust.update(&cam, 0.5, true, |_| None, &mut fx);
        assert!(dust.zone.is_none() && dust.fading.is_none());
        assert_eq!(dust.levels[2], Some(0.11));
    }
}
