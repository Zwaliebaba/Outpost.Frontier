//! The volumetric nebula (work package P6.4, decision O7;
//! `nebula_volume.cpp`): each frame it picks the nebulae it draws, from
//! inside and from outside, says which of the plain nebula's parts stay
//! out for them ([`Replaced`]), runs its lightning, and fills the ray
//! march's registers for [`neuron_client::render::volume`].
//!
//! Behind the feature `volumetric-nebula`, off by default as in the
//! reference client's build. Without it, with the setting off or with no
//! nebula near, everything draws as before.

mod medium;
mod registers;
pub mod settings;
mod strikes;

use neuron_client::engine::light::LIGHT_DIRECTIONAL;
use neuron_client::render::volume::VolumeDraw;

use self::medium::{Medium, Shell, e, surface_distance, wide};
use self::settings::{Settings, SettingsFile};
use self::strikes::{Strikes, Struck};
use super::fields::{SpaceFields, SpaceNebula};
use super::replaced::{AsteroidReach, Replaced, ReplacedNebula};
use crate::game_light::{GameLightId, GameLights};

pub use self::registers::KeyStar;

/// Nebulae a frame at most (`kMaxNebulae`).
const NEBULAE: usize = 4;

/// The camera as the volume reads it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Eye {
    /// Its world position.
    pub position: [f64; 3],
    /// Its right, up and back axes.
    pub axes: [[f64; 3]; 3],
    /// The tangents of its half angles, across and up.
    pub tangents: [f64; 2],
}

impl Eye {
    /// Of a space camera.
    #[must_use]
    pub fn of(camera: &neuron_client::ui::camera::Camera) -> Eye {
        let o = camera.world.to_words();
        let tan = e(camera.fov_y_deg).to_radians().tan();
        Eye {
            position: wide(camera.world_pos),
            axes: [0, 1, 2].map(|i| [e(o[i]), e(o[3 + i]), e(o[6 + i])]),
            tangents: [tan * e(camera.aspect), tan],
        }
    }
}

/// A nebula the volume draws this frame (`FVolumeEntry`).
#[derive(Clone, Debug, PartialEq)]
struct Entry {
    /// Its index in the system.
    nebula: usize,
    settings: Settings,
    /// From the camera to its drawn bound; 0 inside.
    distance: f32,
    /// 1 inside and near, falling to 0 at the farthest it is drawn.
    strength: f32,
    /// The camera is in the zone.
    inside: bool,
    /// Beyond the opaque scene: drawn among the far objects.
    background: bool,
}

/// A star's glow drawn this frame (`NoteStarGlow`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glow {
    /// The star's world position.
    pub position: [f32; 3],
    /// The sprite's half size.
    pub radius: f32,
    /// Its alpha.
    pub alpha: f32,
}

/// The asteroid cubes' fade at the end of the volume's reach
/// (`NoteAsteroidFade`), as view depths.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AsteroidFade {
    pub end: f32,
    pub band: f32,
    /// The cubes' size.
    pub cube: f32,
}

/// What the frame draws that the scene's depth does not hold.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Notes {
    pub glows: Vec<Glow>,
    /// The planets' centres and radii.
    pub spheres: Vec<([f32; 3], f32)>,
    /// The farthest of the fields'.
    pub asteroid_fade: Option<AsteroidFade>,
}

/// The frame's draws: those among the far objects by their nebula's index,
/// and those over the opaque scene, the farthest first.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct VolumeDraws {
    pub background: Vec<(usize, VolumeDraw)>,
    pub scene: Vec<VolumeDraw>,
}

/// The volumetric nebula's state (`nebula_volume.cpp`'s globals).
#[derive(Clone, Debug, Default)]
pub struct NebulaVolume {
    file: SettingsFile,
    /// The engine refused to draw it.
    refused: bool,
    entries: Vec<Entry>,
    strikes: Strikes,
    time: f64,
    eye: Option<Eye>,
    /// The volume's own light on ships, once made.
    ship_light: Option<GameLightId>,
    /// The nebula whose `[DynamicLightning]` light the strikes drive.
    driven: Option<usize>,
}

/// What [`NebulaVolume::begin_frame`] reads of the frame.
pub struct Frame<'a> {
    pub nebulae: &'a [SpaceNebula],
    /// `SelectFieldControllers`' answer.
    pub fields: SpaceFields,
    /// The camera; `None` draws nothing.
    pub eye: Option<Eye>,
    /// `[EFFECTS]` and `NEBULA` are on.
    pub enabled: bool,
    /// The far plane of the opaque scene outside a nebula's core.
    pub scene_far: f32,
    /// The client's clock in seconds.
    pub now: f64,
}

impl NebulaVolume {
    /// The system's nebulae were loaded, with the settings as the file has
    /// them now: the strikes of the last ones go.
    pub fn enter_system(&mut self, source: Option<&dyn game_sim::data::DataSource>) {
        self.file = source.map(SettingsFile::load).unwrap_or_default();
        self.entries.clear();
        self.strikes.clear();
        self.driven = None;
    }

    /// The engine could not draw a volume: the plain nebulae from now on.
    pub fn refuse(&mut self) {
        self.refused = true;
    }

    /// `NebulaVolume::BeginFrame`: the nebulae drawn this frame, the
    /// lightning, and what the volume replaces.
    pub fn begin_frame(&mut self, frame: &Frame<'_>, lights: &mut GameLights) -> Replaced {
        self.time = frame.now;
        self.eye = frame.eye;
        self.entries = self.select(frame);
        let drawn: Vec<_> = self
            .entries
            .iter()
            .filter_map(|entry| {
                Some(Struck {
                    nebula: frame.nebulae.get(entry.nebula)?,
                    entry,
                })
            })
            .collect();
        self.strikes.update(
            &drawn,
            frame.eye.as_ref(),
            frame.now,
            self.file.lightning_force,
            self.file.lightning_show_positions,
        );
        self.light_ships(frame, lights);
        self.replaced(frame)
    }

    /// `SelectFrameEntries`: every nebula the camera is in and, with
    /// `exterior`, those near enough, the nearest first.
    fn select(&self, frame: &Frame<'_>) -> Vec<Entry> {
        let Some(eye) = frame.eye.filter(|_| frame.enabled && !self.refused) else {
            return Vec::new();
        };
        let mut out: Vec<Entry> = frame
            .nebulae
            .iter()
            .enumerate()
            .filter_map(|(index, n)| {
                let settings = self.file.of(&n.file);
                if settings.enabled <= 0.5 {
                    return None;
                }
                let inside = n.fog_amount > 0.0;
                let (mut distance, mut strength) = (0.0, 1.0);
                if !inside {
                    if settings.exterior <= 0.5 {
                        return None;
                    }
                    let bound = Shell::new(&n.zone, settings).bound;
                    distance = surface_distance(&n.zone, eye.position, bound);
                    let left = e(settings.exterior_max_distance) - distance;
                    strength = (left / e(settings.exterior_fade_distance.max(1.0))).min(1.0);
                    if strength <= 0.001 {
                        return None;
                    }
                }
                Some(Entry {
                    nebula: index,
                    settings: settings.clone(),
                    distance: distance as f32,
                    strength: strength as f32,
                    inside,
                    background: !inside
                        && frame.fields.controller != Some(index)
                        && distance > e(frame.scene_far),
                })
            })
            .collect();
        out.sort_by(|a, b| a.distance.total_cmp(&b.distance));
        out.truncate((self.file.nebula.max_nebulae + 0.5).clamp(1.0, NEBULAE as f32) as usize);
        out
    }

    /// The parts of the plain nebulae that stay out. From outside in the
    /// fade both are drawn.
    fn replaced(&self, frame: &Frame<'_>) -> Replaced {
        let mut out = Replaced::default();
        for entry in &self.entries {
            let Some(n) = frame.nebulae.get(entry.nebula) else {
                continue;
            };
            let s = &entry.settings;
            let full = entry.strength >= 1.0;
            out.nebulae.push(ReplacedNebula {
                nebula: entry.nebula,
                object_fog: full && s.replace_object_fog > 0.5,
                overlay: s.replace_fog_overlay > 0.5,
                clouds: s.replace_clouds > 0.5,
                bolts: full && s.replace_exterior_bits > 0.5,
                sheets: full && s.replace_fill_sheets > 0.5,
            });
            let medium = Medium::new(n, s);
            if s.asteroid_spawn > 0.5
                && let Some(eye) = self.eye
            {
                // Seen through the outer shell: from its middle on.
                let shell = Shell::new(&n.zone, s);
                let distance = surface_distance(&n.zone, eye.position, 1.0 - 0.5 * shell.width)
                    + medium.asteroid_reach(n, s, entry.inside);
                out.asteroids.push(AsteroidReach {
                    centre: n.zone.pos,
                    radius: (e(n.zone.radius()) * shell.bound) as f32,
                    reach: distance.min(e(s.asteroid_max_spawn_distance)) as f32,
                    fade: s.asteroid_fade_fraction.clamp(0.0, 0.9),
                });
            }
            if entry.inside && frame.fields.controller == Some(entry.nebula) {
                out.real_background = s.real_background > 0.5;
                if s.extend_far_plane > 0.5 {
                    // Past where the haze has hidden everything.
                    out.far_plane = Some((medium.march * 1.5) as f32);
                }
            }
        }
        if let Some(far) = &mut out.far_plane {
            for a in &out.asteroids {
                *far = far.max(a.reach * 1.1);
            }
        }
        out
    }

    /// `DriveShipLight`: the strike that lights the camera's surroundings
    /// most drives the light of the nebula the camera is wholly in, else
    /// the volume's own.
    fn light_ships(&mut self, frame: &Frame<'_>, lights: &mut GameLights) {
        let entry = self.entries.iter().find(|entry| {
            entry.inside
                && frame.fields.controller == Some(entry.nebula)
                && entry.settings.lightning_enabled > 0.5
                && entry.settings.lightning_lights_ships > 0.5
        });
        let own = |i: usize| {
            let light = frame.nebulae.get(i)?.ambient_light.as_ref()?;
            light.light
        };
        let driven = entry
            .map(|entry| entry.nebula)
            .filter(|&i| frame.nebulae[i].fog_amount >= 1.0 && own(i).is_some());
        if let Some(last) = self.driven.filter(|_| self.driven != driven)
            && let Some(id) = own(last)
        {
            lights.disable(id);
        }
        self.driven = driven;
        let light = self
            .eye
            .and_then(|eye| self.strikes.ship_light(eye.position));
        let target = match (driven, light) {
            (Some(i), _) => own(i),
            (None, Some(light)) if light.anywhere => {
                Some(*self.ship_light.get_or_insert_with(|| {
                    let id = lights.create();
                    if let Some(l) = lights.get_mut(id) {
                        l.light.set_type(LIGHT_DIRECTIONAL, false);
                        l.light.d3d.range = 500_000.0;
                    }
                    id
                }))
            }
            _ => None,
        };
        if let Some(id) = self.ship_light.filter(|_| self.ship_light != target) {
            lights.disable(id);
        }
        let Some(id) = target else {
            return;
        };
        if let (Some(light), Some(eye), Some(l)) = (light, self.eye, lights.get_mut(id)) {
            l.light.set_position(medium::narrow(eye.position));
            l.light.set_direction(light.direction);
            l.light.set_color_bytes(light.colour);
            lights.enable(id);
        } else {
            lights.disable(id);
        }
    }

    /// Whether the strikes drive the nebula's `[DynamicLightning]` light,
    /// whose own flash then stays out (`DrivesNebulaLight`).
    #[must_use]
    pub fn drives_light(&self, nebula: usize) -> bool {
        self.driven == Some(nebula)
    }

    /// The brightest strike in view, not one of the far ones, as the byte
    /// the oracle's `waitflash` compares; `None` without one.
    #[must_use]
    pub fn flash(&self) -> Option<u8> {
        self.strikes.seen(&self.eye?, &self.entries)
    }

    /// The frame's draws (`DrawBackground` and `Draw`) once the rest of the
    /// frame is known.
    #[must_use]
    pub fn draws(
        &self,
        nebulae: &[SpaceNebula],
        star: Option<KeyStar>,
        notes: &Notes,
    ) -> VolumeDraws {
        let mut out = VolumeDraws::default();
        let Some(eye) = self.eye else {
            return out;
        };
        for entry in self.entries.iter().rev() {
            let Some(nebula) = nebulae.get(entry.nebula) else {
                continue;
            };
            let draw = registers::Scene {
                nebula,
                entry,
                camera: eye.position,
                star,
                notes,
                strikes: &self.strikes,
                view: self.file.view,
                time: self.time,
            }
            .draw();
            if entry.background {
                out.background.push((entry.nebula, draw));
            } else {
                out.scene.push(draw);
            }
        }
        out
    }

    /// The system is left: the volume's own light goes with its lights.
    pub fn leave_system(&mut self, lights: &mut GameLights) {
        self.entries.clear();
        self.strikes.clear();
        self.driven = None;
        if let Some(id) = self.ship_light.take() {
            lights.disable(id);
            lights.release(id);
        }
    }
}
