//! The star system's nebulae as fields (`star_sys.cpp`'s
//! `StarSysFindNebula`, `cli_nebula.cpp`'s `ZoneExteriorFactor`,
//! `space_scene_obj_draw.cpp`'s `SelectFieldControllers` and the
//! `GetSpaceField*` answers; work package P5.8): which nebula a point is
//! in and how deep, and which one controls the camera's frame.
//!
//! A nebula's fog far distance (`+0x2b0`) is its fog update's
//! ([`SpaceNebula::update_fog`], the fog part of `FNebulaEffect::Update`
//! with the exclusion zones); the field controller's radius is read from
//! it, so the update runs before the selection.

use std::collections::BTreeMap;

use game_sim::data::universe::Universe;
use game_sim::data::zone::Zone;
use game_sim::data::zone::exclusion::NebulaExclusionZoneMgr;
use game_sim::data::{DataSource, Reports};
use neuron_client::engine::light::LIGHT_DIRECTIONAL;
use neuron_core::diag::{self, DumpFlags};
use neuron_core::id::create_id;
use neuron_core::math::{Matrix, Transform, Vector, mul_transform};

use super::nebula::{ExclusionLine, NebulaFile};
use crate::game_light::{GameLightId, GameLights};
use crate::star_system::StarSystemFile;

fn e(v: f32) -> f64 {
    f64::from(v)
}

fn r(v: f64) -> f32 {
    v as f32
}

/// A nebula of the star system (`StarSysNebulaList`): its zone, its fog
/// and its fog far distance.
#[derive(Clone, Debug, PartialEq)]
pub struct SpaceNebula {
    /// The zone it fills.
    pub zone: Zone,
    /// Its file, relative to the data.
    pub file: Vec<u8>,
    /// `+0x298`: the fog's `distance`.
    pub fog_distance: f32,
    /// `+0x29c`: the fog's `near`.
    pub fog_near: f32,
    /// `+0x2b0`: the fog far distance (`GetFloat2B0`).
    pub fog_far: f32,
    /// `+0x2ac`: the fog near distance of the frame.
    pub fog_near_now: f32,
    /// `+0x294`: how far into its fog the camera is, 0 to 1.
    pub fog_amount: f32,
    /// The exclusion zones (`ExclusionMgr`), when the file has an
    /// `[Exclusion Zones]` section.
    pub exclusions: Option<NebulaExclusionZoneMgr>,
    /// The zone shells the sections named (`+0x38`), by name id.
    pub shells: BTreeMap<u32, ZoneShell>,
    /// `+0x24`: the exclusion zone the camera is in, by its slot in the
    /// manager. The reference keeps a pointer to the zone, and its sort
    /// moves pointers, so the slot is found again after each sort.
    pub exclusion: Option<usize>,
    /// `+0x28`: the camera's immersion in it.
    pub exclusion_immersion: f32,
    /// `+0x2c` and `+0x30`: the zone has a shell of this nebula, by id.
    pub exclusion_shell: Option<u32>,
    /// `+0x50`, `+0x54` and `+0x58`: the update's timers (0.1, 10 and 0.2
    /// from the constructor). `+0x54` above 1.15 sorts the exterior's
    /// bolts; `+0x58` above 1 re-aims them.
    pub timers: [f32; 3],
    /// `+0x2b4`: the clouds' largest reach.
    pub reach: f32,
    /// `+0x4c`: reloaded; the next update recomputes the reach.
    pub reloaded: bool,
    /// Each `[Clouds]`' reach (half its `max_distance` plus its
    /// `puff_radius`).
    pub cloud_reaches: Vec<f32>,
    /// `+0x2a0`: the `[Fog]` colour.
    pub fog_color: [f32; 3],
    /// `+0x2cc` and `+0x2cd`: the `[NebulaLight]` ambient bytes, when the
    /// file names them (`GetAmbientBytes`).
    pub ambient: Option<[u8; 3]>,
    /// `+0x2c4` and `+0x2c8`: the `[NebulaLight]`
    /// `sun_burnthrough_intensity` and `sun_burnthrough_scaler`.
    pub sun_burnthrough: [f32; 2],
    /// `[BackgroundLightning]` (`+0x250` to `+0x268`); its `timer` is
    /// `+0x258`, which [`SpaceNebula::fill_fog_rgb`] runs.
    pub background_lightning: crate::environment::nebula::BackgroundLightning,
    /// `+0x26c`: the background lightning flashes this frame.
    pub flashing: bool,
    /// `+0x2b8`: the fog overlay was drawn at its full amount, and is not
    /// drawn again until the amount falls below 1.
    pub overlay_full: bool,
    /// `+0x1c`: the frame time of the last update.
    pub dt: f32,
    /// The exterior the system entry made (D1724): its bolt anchors on the
    /// zone, its `[Exterior]` and base alpha; `None` until attached.
    pub exterior: Option<crate::environment::exterior::NebulaExterior>,
    /// The exterior's shapes as the engine resolved them: each of
    /// [`crate::environment::nebula::Exterior::shapes`], then the fill
    /// shape; `None` until resolved.
    pub exterior_shapes: Option<(
        Vec<Option<crate::environment::exterior::ExteriorShape>>,
        Option<crate::environment::exterior::ExteriorShape>,
    )>,
    /// The nebula file's `[TexturePanels]` shape files.
    pub shape_files: Vec<Vec<u8>>,
    /// The `[Clouds]`' puff tables the system entry made (`+0xf8`), in
    /// the file's order; empty until attached.
    pub clouds: Vec<crate::environment::clouds::NebulaClouds>,
    /// The camera's depth outside the zone's surface at the last update
    /// (negative inside); the clouds update below 300.
    pub depth: f32,
    /// `[DynamicLightning]` (`+0x274` to `+0x290`).
    pub dynamic_lightning: crate::environment::nebula::DynamicLightning,
    /// `+0x27c`: the ambient light's timer; -1 from the constructor.
    pub ambient_timer: f32,
    /// `+0x270`: the ambient light the load makes with a positive
    /// `duration`; `None` without one.
    pub ambient_light: Option<NebulaAmbientLight>,
}

/// An exclusion zone's shell (`FNebulaZoneShell`): the model lining the
/// clear pocket, with the values its section gives it. One a nebula's
/// sections name twice is the same shell, with the last values.
#[derive(Clone, Debug, PartialEq)]
pub struct ZoneShell {
    /// The `zone_shell` model file, relative to the data.
    pub path: Vec<u8>,
    /// `shell_scalar`, at least 1.
    pub scalar: f32,
    /// `max_alpha`, at most 1.
    pub max_alpha: f32,
    /// `exclusion_tint`, each at most 1. Without the key the reference
    /// reads memory nothing set; white here.
    pub tint: [f32; 3],
}

impl ZoneShell {
    fn new(path: &[u8]) -> Self {
        ZoneShell {
            path: path.to_vec(),
            scalar: 1.0,
            max_alpha: 1.0,
            tint: [1.0; 3],
        }
    }
}

/// What `DrawExclusionShell` draws a shell with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShellPose {
    /// The shell's key in [`SpaceNebula::shells`].
    pub key: u32,
    /// Its instance's matrix: the zone's, scaled by the zone's radius.
    pub transform: Transform,
    /// Its instance's user data: the tint, 1 and the opacity.
    pub user: [f32; 5],
}

/// The nebula's ambient light (`+0x270`, a directional game light of range
/// 500000): what `NebulaAmbientTick` leaves on it, which
/// [`SpaceNebula::light_scene`] gives its game light.
#[derive(Clone, Debug, PartialEq)]
pub struct NebulaAmbientLight {
    /// Its position, the camera's at the last tick.
    pub position: [f32; 3],
    /// Its direction, from the last re-arm's three draws; the
    /// constructor's until the first.
    pub direction: Option<[f32; 3]>,
    /// Its colour bytes; white from the load.
    pub color: [u8; 3],
    /// Lit (flag bit 3); off after the load.
    pub lit: bool,
    /// The game light among the effects', once made.
    pub light: Option<GameLightId>,
}

impl Default for NebulaAmbientLight {
    fn default() -> Self {
        NebulaAmbientLight {
            position: [0.0; 3],
            direction: None,
            color: [0xff; 3],
            lit: false,
            light: None,
        }
    }
}

/// `FNebulaEffect`'s `+0x2bc`, the constructor's floor of the far clamp.
const FOG_FAR_CLAMP_FLOOR: f32 = 5000.0;

impl SpaceNebula {
    /// `FNebulaEffect::DrawExclusionShell`: the shell of the exclusion zone
    /// the camera is in, on the zone's frame scaled by its radius times
    /// `shell_scalar` and a thousandth, in its tint, fading in from an
    /// immersion of 0.2 to `max_alpha` at 1; `None` outside a zone with a
    /// shell.
    #[must_use]
    pub fn shell_pose(&self) -> Option<ShellPose> {
        let key = self.exclusion_shell?;
        let shell = self.shells.get(&key)?;
        let zone = &self.exclusions.as_ref()?.zones.get(self.exclusion?)?.zone;
        let alpha = ((e(self.exclusion_immersion) - e(0.2)) * e(1.25)).clamp(0.0, 1.0);
        let scale = r(e(zone.radius()) * e(shell.scalar) * e(0.001));
        let rotation = Matrix {
            m: [[scale, 0.0, 0.0], [0.0, scale, 0.0], [0.0, 0.0, scale]],
        };
        let transform = mul_transform(
            &Transform::new(zone.orientation, zone.pos),
            &Transform::new(rotation, Vector::ZERO),
        );
        let [red, green, blue] = shell.tint;
        Some(ShellPose {
            key,
            transform,
            user: [red, green, blue, 1.0, r(alpha * e(shell.max_alpha))],
        })
    }

    /// `FNebulaEffect::DrawFogOverlay`'s quad: the fog's colour with the
    /// fog amount as its alpha, `None` when it draws none: with no fog
    /// amount, and once drawn at the full amount until it falls below 1.
    pub fn fog_overlay(&mut self) -> Option<[f32; 4]> {
        let amount = self.fog_amount;
        if amount < 1.0 {
            self.overlay_full = false;
        } else if self.overlay_full {
            return None;
        }
        if amount <= 0.0 || amount.is_nan() {
            return None;
        }
        if amount >= 1.0 {
            self.overlay_full = true;
        }
        let [r, g, b] = self.fog_color;
        Some([r, g, b, amount])
    }

    /// The fog of a colour and range as `FogApplyColorAndRange` sets it:
    /// the fog's colour, each channel times 255, truncated and clamped.
    #[must_use]
    pub fn fog(&self, start: f32, end: f32) -> neuron_client::engine::light::ModelFog {
        let [r, g, b] = self.fog_color.map(|c| {
            u32::try_from(neuron_core::num::trunc_to_i32(e(c) * 255.0).clamp(0, 0xff)).unwrap_or(0)
        });
        neuron_client::engine::light::ModelFog {
            color: 0xff00_0000 | r << 16 | g << 8 | b,
            start,
            end,
        }
    }

    /// `DrawBoltsPass`' fog: from the frame's near distance to `(t + 1) *
    /// distance` beyond it, `t` how far the near distance has moved out,
    /// `(now - near) * 20 / distance`, at least 0.
    #[must_use]
    pub fn exterior_fog(&self) -> neuron_client::engine::light::ModelFog {
        let (now, distance) = (e(self.fog_near_now), e(self.fog_distance));
        let mut t = (now - e(self.fog_near)) * 20.0 / distance;
        if t < 0.0 {
            t = 0.0;
        }
        self.fog(self.fog_near_now, r((t + 1.0) * distance + now))
    }

    /// `FNebulaEffect::Detail(detail)` when the `Nebula` option is applied
    /// (`NebulaApplyGlobalDetail`): each `[Clouds]`' puffs rebuilt at the
    /// detail (`LocalNebulaCloudsApplyDetail`), then the exterior's anchors
    /// (`NebulaRebuild`), their draws from `rand`.
    pub fn apply_detail(&mut self, detail: f32, rand: &mut neuron_core::rng::CrtRand) {
        for clouds in &mut self.clouds {
            clouds.apply_detail(detail, rand);
        }
        if let Some(exterior) = self.exterior.as_mut() {
            exterior.rebuild(detail, &self.zone, rand);
        }
    }

    /// `FNebulaEffect::FogFarClamp`, which `SpaceObjDrawPass` takes as its
    /// walk's far plane with the camera in the nebula's core: its fog far
    /// distance plus 500 (the sum compared unrounded), at least `+0x2bc`
    /// (5000); with an exclusion zone the camera is in, at least twice that
    /// zone's radius plus 500.
    #[must_use]
    pub fn fog_far_clamp(&self) -> f32 {
        let sum = e(self.fog_far) + 500.0;
        let mut clamp = r(sum);
        if sum < e(FOG_FAR_CLAMP_FLOOR) {
            clamp = FOG_FAR_CLAMP_FLOOR;
        }
        if let (Some(i), Some(mgr)) = (self.exclusion, self.exclusions.as_ref())
            && let Some(x) = mgr.zones.get(i)
        {
            let radius = e(x.zone.radius());
            let zone = radius + radius + 500.0;
            // `!(V > R)`: at or below the zone's (or unordered) takes it.
            if e(clamp).partial_cmp(&zone) != Some(std::cmp::Ordering::Greater) {
                return r(zone);
            }
        }
        clamp
    }
}

impl SpaceNebula {
    /// A nebula freshly loaded over `zone` with its fog's distance and
    /// near value, without exclusion zones or clouds.
    #[must_use]
    pub fn new(zone: Zone, fog_distance: f32, fog_near: f32) -> Self {
        SpaceNebula {
            zone,
            file: Vec::new(),
            fog_distance,
            fog_near,
            fog_far: 0.0,
            fog_near_now: 0.0,
            fog_amount: 0.0,
            exclusions: None,
            shells: BTreeMap::new(),
            exclusion: None,
            exclusion_immersion: 0.0,
            exclusion_shell: None,
            timers: [
                f32::from_bits(0x3dcc_cccd),
                f32::from_bits(0x4120_0000),
                f32::from_bits(0x3e4c_cccd),
            ],
            reach: 0.0,
            reloaded: true,
            cloud_reaches: Vec::new(),
            fog_color: [0.0; 3],
            ambient: None,
            sun_burnthrough: [0.5, 1.75],
            overlay_full: false,
            background_lightning: crate::environment::nebula::BackgroundLightning::default(),
            flashing: false,
            dt: 0.0,
            exterior: None,
            exterior_shapes: None,
            shape_files: Vec::new(),
            clouds: Vec::new(),
            depth: f32::INFINITY,
            dynamic_lightning: crate::environment::nebula::DynamicLightning::default(),
            ambient_timer: -1.0,
            ambient_light: None,
        }
    }

    /// `FillFogRgb` (`FNebulaEffect` slot 13): the fog colour, flashed by
    /// the background lightning. Without a positive `duration` the colour
    /// as it is. Otherwise the frame time is added to the timer; a timer
    /// that was above 0 flashes, and past the duration is re-armed below 0
    /// (`(rand / 32768 * 0.7 - 1.5) * gap`); one that just passed 0
    /// flashes too. A flash adds the lightning's colour times
    /// `rand * intensity * (rand / 32768) / 32768` to the fog's, each
    /// channel kept below 1.
    pub fn fill_fog_rgb(&mut self, rand: &mut neuron_core::rng::CrtRand) -> [f32; 3] {
        let b = &mut self.background_lightning;
        let period = b.duration;
        if period <= 0.0 {
            return self.fog_color;
        }
        let prev = b.timer;
        self.flashing = false;
        let acc = e(self.dt) + e(prev);
        b.timer = r(acc);
        if prev > 0.0 {
            self.flashing = true;
            if acc > e(period) {
                let rr = f64::from(rand.rand());
                b.timer = r((rr * e(3.051_757_8e-5) * e(0.7) - 1.5) * e(b.gap));
            }
        } else if acc > 0.0 {
            self.flashing = true;
        }
        if !self.flashing {
            return self.fog_color;
        }
        let u0 = r(f64::from(rand.rand()) * e(3.051_757_8e-5));
        let rand2 = f64::from(rand.rand());
        let scale = rand2 * e(b.intensity) * e(u0) * e(3.051_757_8e-5);
        let green = r(scale * e(b.color[1]));
        let blue = r(scale * e(b.color[2]));
        let red = r(scale * e(b.color[0]) + e(self.fog_color[0]));
        let green = r(e(green) + e(self.fog_color[1]));
        let blue = r(e(blue) + e(self.fog_color[2]));
        let keep = |v: f32| if v < 1.0 { v } else { 1.0 };
        [keep(red), keep(green), keep(blue)]
    }

    /// `FogFactor(pos)`: the fog end for an object at `pos`. With an
    /// exclusion zone the camera is in, the zone's immersion at `pos` blends
    /// `fog_near + fog_distance` toward the fog far distance; otherwise the
    /// far distance, over the square of the exterior factor (at least 1e-4)
    /// when that factor is below 1.
    #[must_use]
    pub fn fog_end_at(&self, pos: [f32; 3]) -> f32 {
        let far = self.fog_far;
        if let (Some(i), Some(mgr)) = (self.exclusion, self.exclusions.as_ref())
            && let Some(x) = mgr.zones.get(i)
        {
            let inside = x.zone.immersion(Vector {
                x: pos[0],
                y: pos[1],
                z: pos[2],
            });
            let span = r(e(self.fog_near) + e(self.fog_distance));
            return r((1.0 - inside) * e(span) + inside * e(far));
        }
        let f = e(self.zone_exterior_factor(pos));
        if f >= 1.0 || f.is_nan() {
            return far;
        }
        let mut f2 = f * f;
        if f2 < f64::from(0.0001f32) {
            f2 = f64::from(0.0001f32);
        }
        r(e(far) / f2)
    }

    /// `ZoneExteriorFactor(pos)`: 0 outside the zone's bounding sphere or
    /// beyond its surface, 1 near its centre or deeper than the fog
    /// distance, else the depth over the fog distance.
    #[must_use]
    pub fn zone_exterior_factor(&self, pos: [f32; 3]) -> f32 {
        let z = &self.zone;
        let d = [
            r(e(pos[0]) - e(z.pos.x)),
            r(e(pos[1]) - e(z.pos.y)),
            r(e(pos[2]) - e(z.pos.z)),
        ];
        let radius = e(z.radius());
        let dist_sq = r((e(d[0]) * e(d[0]) + e(d[2]) * e(d[2])) + e(d[1]) * e(d[1]));
        if e(dist_sq) > radius * radius {
            return 0.0;
        }
        if e(dist_sq) < 0.1 {
            return 1.0;
        }
        let dist = e(dist_sq).sqrt();
        let dist_f = r(dist);
        let inv = 1.0 / dist;
        let dir = Vector {
            x: r(e(d[0]) * inv),
            y: r(e(d[1]) * inv),
            z: r(e(d[2]) * inv),
        };
        let edge = e(r(z.radius_along(dir))) - e(dist_f);
        let edge_f = r(edge);
        if edge < 0.0 {
            return 0.0;
        }
        if edge_f > self.fog_distance {
            return 1.0;
        }
        r(e(edge_f) / e(self.fog_distance))
    }
}

/// `StarSysLoadIni`'s nebulae (`G_Nebulae`): one per `[Nebula]` that
/// names a file, in the file's order, each with the zone `FNebulaEffect::Load`
/// finds by name (`get_zone`) and its file's fog. A nebula whose zone is
/// missing is reported and left out (D1704).
#[must_use]
pub fn system_nebulae(
    universe: &Universe,
    file: &StarSystemFile,
    source: &dyn DataSource,
    reports: &mut Reports,
) -> Vec<SpaceNebula> {
    let mut out = Vec::new();
    for n in &file.nebulae {
        let shown = String::from_utf8_lossy(&n.zone).into_owned();
        let Some(zone) = universe.zones.get(&create_id(&n.zone)) else {
            diag::dump(
                DumpFlags::WARNING,
                &format!("Common\\Systems.cpp(3228) : *** WARNING: get_zone({shown}) failed"),
            );
            diag::dump(
                DumpFlags::ERROR,
                &format!(
                    "Client\\Space\\Nebula.cpp(494) : *** ERROR: Nebula linked to missing Zone ({shown})"
                ),
            );
            continue;
        };
        let nebula = NebulaFile::load(source, &n.file);
        let (exclusions, shells) = exclusion_zones(universe, zone, &nebula, reports);
        let mut made = SpaceNebula::new(zone.clone(), nebula.fog.distance, nebula.fog.near);
        made.file.clone_from(&n.file);
        made.exclusions = exclusions;
        made.shells = shells;
        made.fog_color = nebula.fog.color;
        made.ambient = nebula.light.ambient;
        made.sun_burnthrough = [
            nebula.light.sun_burnthrough_intensity,
            nebula.light.sun_burnthrough_scaler,
        ];
        made.background_lightning = nebula.background_lightning.clone();
        // `Load`'s end: the ambient light with a positive `duration` (its
        // enable taken as granted, then turned off).
        made.dynamic_lightning = nebula.dynamic_lightning.clone();
        if made.dynamic_lightning.duration > 0.0 {
            made.ambient_light = Some(NebulaAmbientLight::default());
        }
        made.cloud_reaches = nebula
            .clouds
            .iter()
            .map(|c| r(e(c.max_distance) * 0.5 + e(c.puff_radius)))
            .collect();
        out.push(made);
    }
    out
}

/// `ParseExclusionZonesSection` over the file's sections: the manager
/// (made by the first section), each `exclusion` zone found by name and
/// pushed (a missing one reported), `fog_far` on the last zone pushed and
/// `zone_shell` naming its shell, both once the section pushed a zone.
fn exclusion_zones(
    universe: &Universe,
    parent: &Zone,
    nebula: &NebulaFile,
    reports: &mut Reports,
) -> (Option<NebulaExclusionZoneMgr>, BTreeMap<u32, ZoneShell>) {
    let mut shells = BTreeMap::new();
    if nebula.exclusion_sections.is_empty() {
        return (None, shells);
    }
    let mut mgr = NebulaExclusionZoneMgr::default();
    for section in &nebula.exclusion_sections {
        let mut added = 0;
        // The current shell, which the keys after its `zone_shell` set.
        let mut current: Option<u32> = None;
        for line in section {
            match line {
                ExclusionLine::Zone(name) => {
                    let Some(zone) = universe.zones.get(&create_id(name)) else {
                        diag::dump(
                            DumpFlags::ERROR,
                            &format!(
                                "Client\\Space\\Nebula.cpp(690) : *** ERROR: AsteroidField linked to missing Exclusion Zone ({})",
                                String::from_utf8_lossy(name)
                            ),
                        );
                        continue;
                    };
                    mgr.push_back(zone, parent, reports);
                    added += 1;
                }
                ExclusionLine::FogFar(far) if added > 0 => {
                    if let Some(back) = mgr.back() {
                        back.fog_far = *far;
                    }
                }
                ExclusionLine::Shell(name) if added > 0 => {
                    if let Some(back) = mgr.back() {
                        back.set_zone_shell_name(name);
                    }
                    let key = create_id(name);
                    shells.entry(key).or_insert_with(|| ZoneShell::new(name));
                    current = Some(key);
                }
                ExclusionLine::Shell(_) => current = None,
                ExclusionLine::ShellScalar(v) => {
                    if let Some(shell) = current.and_then(|k| shells.get_mut(&k)) {
                        shell.scalar = if *v < 1.0 { 1.0 } else { *v };
                    }
                }
                ExclusionLine::ShellMaxAlpha(v) => {
                    if let Some(shell) = current.and_then(|k| shells.get_mut(&k)) {
                        shell.max_alpha = if *v > 1.0 { 1.0 } else { *v };
                    }
                }
                ExclusionLine::ShellTint(v) => {
                    if let Some(shell) = current.and_then(|k| shells.get_mut(&k)) {
                        shell.tint = v.map(|c| {
                            let c = r(e(c) * e(1.0 / 255.0));
                            if c < 1.0 { c } else { 1.0 }
                        });
                    }
                }
                _ => {}
            }
        }
    }
    (Some(mgr), shells)
}

impl SpaceNebula {
    /// The fog part of `FNebulaEffect::Update(camera, dt)`: after a load
    /// the clouds' reach (the exclusion manager's distance); the bolt
    /// timer restarted outside the fog when it passed 1 or the camera cut;
    /// the exclusion zones sorted around the camera on a cut, or in the
    /// fog every quarter second while the bolt timer runs; then the
    /// camera's depth into the zone gives the fog amount and the fog's
    /// near and far distances. In the fog the far distance blends toward
    /// the `fog_far` of the exclusion zone the camera is in; outside it
    /// both follow the depth. Then the timers advance.
    ///
    /// Not here: the clouds, the ambient light and its switch, which come
    /// with the nebula's drawing.
    pub fn update_fog(&mut self, camera: [f32; 3], cut: bool, dt: f32) {
        self.dt = dt;
        if self.reloaded {
            self.reach = 0.0;
            for &reach in &self.cloud_reaches {
                if reach > self.reach {
                    self.reach = reach;
                }
            }
            if let Some(mgr) = self.exclusions.as_mut() {
                mgr.set_max_distance(self.reach);
            }
            self.reloaded = false;
        }
        let cam = Vector {
            x: camera[0],
            y: camera[1],
            z: camera[2],
        };
        if e(self.fog_amount) < 1.0 && (self.timers[2] > 1.0 || cut) {
            // `NebulaOrientBolts(camera)`.
            if let Some(x) = self.exterior.as_mut() {
                x.orient(self.zone.pos, camera);
            }
            self.timers[2] = 0.0;
        }
        if e(self.fog_amount) > 0.0 {
            let sort = cut || (self.timers[0] > 0.25 && self.timers[2] != 0.0);
            if sort && let Some(mgr) = self.exclusions.as_mut() {
                // The slot follows its zone, as the reference's pointer does.
                let held = self
                    .exclusion
                    .and_then(|i| mgr.zones.get(i))
                    .map(|x| x.zone.nickname);
                mgr.sort(cam);
                self.exclusion =
                    held.and_then(|id| mgr.zones.iter().position(|x| x.zone.nickname == id));
            }
        }

        let z = &self.zone;
        let d = [
            r(e(camera[0]) - e(z.pos.x)),
            r(e(camera[1]) - e(z.pos.y)),
            r(e(camera[2]) - e(z.pos.z)),
        ];
        let len = r((e(d[1]) * e(d[1]) + e(d[2]) * e(d[2]) + e(d[0]) * e(d[0])).sqrt());
        let span = r(e(self.fog_distance) + e(self.fog_near));
        let inv = 1.0 / e(len);
        let dir = Vector {
            x: r(e(d[0]) * inv),
            y: r(e(d[1]) * inv),
            z: r(e(d[2]) * inv),
        };
        let depth = r(e(len) - z.radius_along(dir));
        self.depth = depth;
        self.fog_amount = if depth > 0.0 {
            0.0
        } else {
            let inside = -e(depth);
            if inside > e(span) {
                1.0
            } else {
                r(inside / e(span))
            }
        };

        if e(self.fog_amount) > 0.0 {
            self.fog_far = r(e(self.fog_distance) + e(self.fog_near));
            self.fog_near_now = self.fog_near;
            if let (Some(i), Some(mgr)) = (self.exclusion, self.exclusions.as_ref()) {
                let immersion = mgr
                    .zones
                    .get(i)
                    .map_or(0.0, |x| x.zone.immersion(cam) as f32);
                self.exclusion_immersion = immersion;
                if immersion < 1.0e-4 {
                    self.exclusion = None;
                    self.exclusion_immersion = 0.0;
                    self.exclusion_shell = None;
                }
            }
            if self.exclusion.is_none()
                && let Some(mgr) = self.exclusions.as_ref()
                && let Some((i, immersion)) = mgr.is_in_exclusion_zone(cam, true)
            {
                self.exclusion = Some(i);
                self.exclusion_immersion = immersion;
                let key = mgr.zones[i].zone_shell_name;
                if self.shells.contains_key(&key) {
                    self.exclusion_shell = Some(key);
                }
            }
            if let (Some(i), Some(mgr)) = (self.exclusion, self.exclusions.as_ref())
                && self.exclusion_immersion > 0.0
                && let Some(x) = mgr.zones.get(i)
                && x.fog_far > self.fog_near_now
            {
                let f = e(self.exclusion_immersion);
                self.fog_far = r((1.0 - f) * e(self.fog_far) + e(x.fog_far) * f);
            }
        } else {
            // An enabled ambient light is switched off.
            if let Some(light) = self.ambient_light.as_mut() {
                light.lit = false;
            }
            let near = e(depth) + e(self.fog_near);
            self.fog_near_now = r(near);
            self.fog_far = r(near + e(self.fog_distance));
        }

        self.timers[2] = r(e(dt) + e(self.timers[2]));
        self.timers[0] = r(e(dt) + e(self.timers[0]));
        self.timers[1] = r(e(dt) + e(self.timers[1]));
    }

    /// The fog update's clouds (`NebulaUpdate` after the fog range): with
    /// the camera within 300 of the zone's surface (an unordered depth
    /// skips), each `[Clouds]`' `LocalNebulaCloudsUpdate` with the camera,
    /// the frame time, the fog amount and the exclusion manager, its draws
    /// from the shared `rand` (D1421).
    pub fn update_clouds(
        &mut self,
        camera: &neuron_core::math::Transform,
        camera_pos: [f32; 3],
        rand: &mut neuron_core::rng::CrtRand,
    ) {
        if e(self.depth).partial_cmp(&300.0) != Some(std::cmp::Ordering::Less)
            || self.clouds.is_empty()
        {
            return;
        }
        let frame = crate::environment::clouds::CloudsFrame {
            camera,
            camera_pos,
            dt: self.dt,
            visibility: self.fog_amount,
            zone: &self.zone,
            exclusions: self.exclusions.as_ref(),
        };
        for c in &mut self.clouds {
            c.update(&frame, rand);
        }
    }

    /// `NebulaAmbientTick(camera)`, the fog update's last step with the
    /// camera fully inside (a fog amount of at least 1): the ambient light
    /// at the camera; its timer advanced by the frame time; past the
    /// `duration` re-armed negative by `gap` and aimed along a random
    /// direction, then switched off (four shared draws); otherwise, once
    /// the timer is above 0, a flicker of `ambient_intensity` (plus
    /// `intensity_increase` while the background lightning flashes) times
    /// its `color` (two draws), then switched on. The colour of a flicker
    /// comes back.
    pub fn tick_ambient_light(
        &mut self,
        camera: [f32; 3],
        rand: &mut neuron_core::rng::CrtRand,
    ) -> Option<[u8; 3]> {
        const SCALE: f64 = 3.051_757_812_5e-5;
        if e(self.fog_amount) < 1.0 || self.fog_amount.is_nan() {
            return None;
        }
        let light = self.ambient_light.as_mut()?;
        let d = &self.dynamic_lightning;
        if d.duration <= 0.0 {
            return None;
        }
        light.position = camera;
        let prev = self.ambient_timer;
        let acc = e(self.dt) + e(prev);
        self.ambient_timer = r(acc);
        if prev > 0.0 {
            if acc > e(d.duration) {
                let arm = f64::from(rand.rand());
                self.ambient_timer = r((arm * SCALE * e(0.7) - 1.5) * e(d.gap));
                let first = f64::from(rand.rand()) * SCALE;
                let second = f64::from(rand.rand()) * SCALE;
                let third = f64::from(rand.rand()) * SCALE;
                let z = (third + third) - 1.0;
                let y = (second + second) - 1.0;
                let x = (first + first) - 1.0;
                let inv = r(1.0 / (x * x + y * y + z * z).sqrt());
                light.direction = Some([r(z * e(inv)), r(y * e(inv)), r(e(r(x)) * e(inv))]);
                light.lit = false;
                return None;
            }
        } else if acc <= 0.0 || acc.is_nan() {
            return None;
        }
        let mut intensity = d.ambient_intensity;
        if self.flashing {
            intensity = r(e(intensity) + e(d.intensity_increase));
        }
        let u0 = r(f64::from(rand.rand()) * SCALE);
        let flick = f64::from(rand.rand()) * e(u0) * e(intensity) * SCALE;
        let below = |v: f64| if v < 1.0 { v } else { 1.0 };
        let red = below(e(r(flick * e(d.color[0]))));
        let green = below(e(r(flick * e(d.color[1]))));
        let blue = below(flick * e(d.color[2]));
        let byte = |v: f64| {
            let [low, ..] = neuron_core::num::trunc_to_i32(v)
                .clamp(0, 255)
                .to_le_bytes();
            low
        };
        light.color = [
            byte(e(r(red * 255.0))),
            byte(e(r(green * 255.0))),
            byte(blue * 255.0),
        ];
        light.lit = true;
        Some(light.color)
    }

    /// The ambient light's calls on its game light (`+0x270`): made the
    /// first time as `Load` makes it (type 3 without bit 0, the range
    /// 500000, its enable taken as granted and turned off again), then
    /// given the update's position, direction and colour, and enabled at
    /// the list's end or disabled as the update left it.
    pub fn light_scene(&mut self, lights: &mut GameLights) {
        let Some(ambient) = self.ambient_light.as_mut() else {
            return;
        };
        let id = *ambient.light.get_or_insert_with(|| {
            let id = lights.create();
            if let Some(l) = lights.get_mut(id) {
                l.light.set_type(LIGHT_DIRECTIONAL, false);
                l.light.d3d.range = 500_000.0;
            }
            id
        });
        if let Some(l) = lights.get_mut(id) {
            l.light.set_position(ambient.position);
            if let Some(direction) = ambient.direction {
                l.light.set_direction(direction);
            }
            l.light.set_color_bytes(ambient.color);
        }
        if ambient.lit {
            lights.enable(id);
        } else {
            lights.disable(id);
        }
    }

    /// `Shutdown`'s ambient light: switched off and released.
    pub fn release_light(&mut self, lights: &mut GameLights) {
        if let Some(id) = self.ambient_light.as_mut().and_then(|l| l.light.take()) {
            lights.disable(id);
            lights.release(id);
        }
    }
}

/// The game options the fields read: `[EFFECTS]` (0x25) and `NEBULA`
/// (0x27).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FieldOptions {
    /// `[EFFECTS]`.
    pub effects: bool,
    /// `NEBULA`.
    pub nebula: bool,
}

/// `StarSysFindNebula(pos, &factor, hint)`: with both options on, the hint
/// when the point is in it, else the first nebula of the list it is in,
/// with its exterior factor; none (factor 0) otherwise.
#[must_use]
pub fn find_nebula(
    nebulae: &[SpaceNebula],
    options: FieldOptions,
    pos: [f32; 3],
    hint: Option<usize>,
) -> (Option<usize>, f32) {
    if options.effects && options.nebula {
        if let Some(h) = hint.filter(|&h| h < nebulae.len()) {
            let factor = nebulae[h].zone_exterior_factor(pos);
            if factor > 0.0 {
                return (Some(h), factor);
            }
        }
        for (i, n) in nebulae.iter().enumerate() {
            let factor = n.zone_exterior_factor(pos);
            if factor > 0.0 {
                return (Some(i), factor);
            }
        }
    }
    (None, 0.0)
}

/// The field controller of the camera's frame (`G_FieldController`,
/// `G_FieldEnclosure`, `G_FieldRadiusSq`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SpaceFields {
    /// `GetSpaceFieldController`: the controlling nebula.
    pub controller: Option<usize>,
    /// `GetSpaceFieldEnclosure`: 0 outside, 1 partly inside, 2 fully
    /// inside.
    pub enclosure: i32,
    /// `GetSpaceFieldRadiusSq`: the controller's fog far distance squared
    /// once the camera is in it.
    pub radius_sq: f32,
}

/// `SelectFieldControllers`: the camera's field controller among the
/// nebulae, and the others with their scores in the order the reference
/// queues them for the far pass (`PushNebulaZItem`; a nebula that fully
/// encloses the camera empties the queue).
///
/// With both options on, each nebula is scored by how far the camera is
/// beyond its zone along the line to its centre (squared, 0 when inside;
/// the distance by the reference's one-step inverse square root). The
/// first that fully encloses the camera controls it at level 2; one that
/// partly does takes over at level 1 until another fully does; otherwise
/// the nearest within the draw range controls it at level 0.
#[must_use]
pub fn select_field_controllers(
    nebulae: &[SpaceNebula],
    options: FieldOptions,
    camera: [f32; 3],
    draw_range: f32,
) -> (SpaceFields, Vec<(f32, usize)>) {
    let mut fields = SpaceFields::default();
    let mut queue = Vec::new();
    let mut best = r(e(draw_range) * e(draw_range));
    if !options.effects || !options.nebula {
        return (fields, queue);
    }
    for (i, n) in nebulae.iter().enumerate() {
        let z = &n.zone;
        let dz = e(z.pos.z) - e(camera[2]);
        let dy = e(z.pos.y) - e(camera[1]);
        let dx = e(z.pos.x) - e(camera[0]);
        let sum = dx * dx + dy * dy + dz * dz;
        let sum_f = r(sum);
        let estimate = f32::from_bits(
            0x5f37_59dfu32.wrapping_sub(
                sum_f
                    .to_bits()
                    .cast_signed()
                    .wrapping_shr(1)
                    .cast_unsigned(),
            ),
        );
        let newton = (1.5 - e(estimate) * e(estimate) * sum * 0.5) * e(estimate);
        let dist = r(newton * sum);
        let inv = r(1.0 / e(dist));
        let dir = Vector {
            x: r(e(inv) * dx),
            y: r(e(inv) * dy),
            z: r(e(inv) * dz),
        };
        let hit = r(z.radius_along(dir));
        let score = if dist <= hit {
            0.0
        } else {
            let beyond = e(dist) - e(hit);
            r(beyond * beyond)
        };
        if fields.enclosure != 0 {
            queue.push((score, i));
            continue;
        }
        let enclose = n.zone_exterior_factor(camera);
        if enclose >= 1.0 {
            fields.enclosure = 2;
            fields.controller = Some(i);
            fields.radius_sq = r(e(n.fog_far) * e(n.fog_far));
            queue.clear();
            return (fields, queue);
        }
        if enclose > 0.0 {
            if let Some(c) = fields.controller {
                queue.push((best, c));
            }
            fields.enclosure = 1;
            fields.controller = Some(i);
            fields.radius_sq = r(e(n.fog_far) * e(n.fog_far));
            continue;
        }
        if score >= best || score.is_nan() || best.is_nan() {
            queue.push((score, i));
            continue;
        }
        if let Some(c) = fields.controller {
            queue.push((best, c));
        }
        best = score;
        fields.controller = Some(i);
    }
    (fields, queue)
}

#[cfg(test)]
mod tests {
    use super::*;
    use game_sim::data::zone::ZoneShape;

    /// `FNebulaEffect::FogFarClamp`: the fog far plus 500, at least 5000.
    #[test]
    fn the_far_clamp_is_the_fog_far_plus_500_at_least_5000() {
        let mut n = sphere([0.0; 3], 1000.0);
        n.fog_far = 8000.0;
        assert_eq!(n.fog_far_clamp(), 8500.0);
        n.fog_far = 1200.0;
        assert_eq!(n.fog_far_clamp(), 5000.0);
    }

    /// `DrawFogOverlay`: the fog's colour at the fog amount, once at the
    /// full amount until the camera comes out of it again; none outside.
    #[test]
    fn the_fog_overlay_is_drawn_once_at_the_full_amount() {
        let mut n = sphere([0.0; 3], 1000.0);
        n.fog_color = [0.1, 0.2, 0.3];
        assert_eq!(n.fog_overlay(), None, "no amount");
        n.fog_amount = 0.4;
        assert_eq!(n.fog_overlay(), Some([0.1, 0.2, 0.3, 0.4]));
        assert_eq!(n.fog_overlay(), Some([0.1, 0.2, 0.3, 0.4]));
        n.fog_amount = 1.0;
        assert_eq!(n.fog_overlay(), Some([0.1, 0.2, 0.3, 1.0]));
        assert_eq!(n.fog_overlay(), None, "already covered");
        n.fog_amount = 0.9;
        assert!(n.fog_overlay().is_some());
        n.fog_amount = 1.0;
        assert!(n.fog_overlay().is_some(), "again after coming out");
    }

    /// `DrawBoltsPass`' fog range: from the near distance of the frame, one
    /// fog distance deep at the file's near distance, and deeper by 20
    /// times how far the near distance has moved out.
    #[test]
    fn the_exterior_fog_deepens_as_the_near_distance_moves_out() {
        let mut n = sphere([0.0; 3], 1000.0);
        n.fog_color = [1.0, 0.5, 0.0];
        n.fog_distance = 1000.0;
        n.fog_near = 100.0;
        n.fog_near_now = 100.0;
        let fog = n.exterior_fog();
        assert_eq!(fog.color, 0xffff_7f00);
        assert_eq!((fog.start, fog.end), (100.0, 1100.0));
        n.fog_near_now = 600.0;
        let fog = n.exterior_fog();
        assert_eq!((fog.start, fog.end), (600.0, 11_600.0));
        n.fog_near_now = 50.0;
        assert_eq!(n.exterior_fog().end, 1050.0, "never below one distance");
    }

    fn sphere(at: [f32; 3], radius: f32) -> SpaceNebula {
        let mut zone = Zone::new(0);
        zone.shape = ZoneShape::Sphere;
        zone.pos = Vector {
            x: at[0],
            y: at[1],
            z: at[2],
        };
        zone.size = Vector {
            x: radius,
            y: radius,
            z: radius,
        };
        let mut n = SpaceNebula::new(zone, 100.0, 0.0);
        n.fog_far = 50.0;
        n
    }

    /// A camera cut from one clear pocket straight into another takes the
    /// other's shell: the sort of a cut puts the new pocket where the old
    /// one was, and the zone held is still the old one, which is left.
    #[test]
    fn a_cut_between_two_pockets_changes_the_shell() {
        let mut n = sphere([0.0; 3], 10_000.0);
        let mut mgr = NebulaExclusionZoneMgr::default();
        for (id, x) in [(1, -3000.0), (2, 3000.0)] {
            let mut zone = Zone::new(0);
            zone.nickname = id;
            zone.shape = ZoneShape::Sphere;
            zone.pos = Vector::new(x, 0.0, 0.0);
            zone.size = Vector::new(500.0, 500.0, 500.0);
            let (mut pocket, _) = game_sim::data::zone::exclusion::NebulaExclusionZone::new(
                &zone,
                &n.zone,
                &mut game_sim::data::Reports::default(),
            );
            pocket.zone_shell_name = 10 + id;
            mgr.zones.push(pocket);
            n.shells.insert(10 + id, ZoneShell::new(b"shell"));
        }
        n.exclusions = Some(mgr);
        // The first update finds the camera inside the nebula; the zones
        // are sorted from the second on.
        for _ in 0..2 {
            n.update_fog([-3000.0, 0.0, 0.0], true, 0.1);
        }
        assert_eq!(n.exclusion_shell, Some(11));
        n.update_fog([3000.0, 0.0, 0.0], true, 0.1);
        assert_eq!(n.exclusion_shell, Some(12));
        assert!(n.exclusion_immersion > 0.99);
    }

    /// `FogFactor(pos)` without an exclusion zone: the far distance from
    /// an exterior factor of 1, else the far distance over its square (at
    /// least 1e-4).
    #[test]
    fn the_fog_end_grows_toward_the_nebulas_edge() {
        let n = sphere([0.0; 3], 1000.0);
        let deep = n.zone_exterior_factor([0.0; 3]);
        assert!(deep >= 1.0);
        assert_eq!(n.fog_end_at([0.0; 3]), 50.0);
        let p = (0..1000)
            .map(|x| [x as f32, 0.0, 0.0])
            .find(|&p| {
                let f = n.zone_exterior_factor(p);
                f > 0.0 && f < 1.0
            })
            .expect("a point in the nebula's edge");
        let f = f64::from(n.zone_exterior_factor(p));
        let want = (50.0 / (f * f).max(f64::from(0.0001f32))) as f32;
        assert_eq!(n.fog_end_at(p), want);
    }

    /// `FillFogRgb`: the fog colour until the timer passes 0, then
    /// flashes (each channel the fog's or more, below 1) until it passes
    /// the duration, which re-arms it below 0 from `rand`; without a
    /// positive duration the colour as it is, the timer untouched.
    #[test]
    fn the_background_lightning_flashes_the_fog() {
        let mut n = sphere([0.0; 3], 100.0);
        n.fog_color = [0.1, 0.2, 0.3];
        n.background_lightning.gap = 1.0;
        n.background_lightning.timer = -0.25;
        n.background_lightning.duration = 0.5;
        n.dt = 0.1;
        let mut rand = neuron_core::rng::CrtRand::with_seed(7);
        let mut colours = Vec::new();
        let mut flashes = Vec::new();
        let mut timers = Vec::new();
        for _ in 0..9 {
            colours.push(n.fill_fog_rgb(&mut rand));
            flashes.push(n.flashing);
            timers.push(n.background_lightning.timer);
        }
        // -0.15, -0.05: still dark; 0.05 to 0.55: lit; then re-armed.
        assert_eq!(&flashes[..2], [false, false]);
        assert_eq!(&colours[..2], [n.fog_color; 2]);
        assert!(flashes[2..8].iter().all(|&f| f), "{flashes:?}");
        for c in &colours[2..8] {
            for (v, fog) in c.iter().zip(n.fog_color) {
                assert!(*v >= fog && *v < 1.0, "{c:?}");
            }
        }
        // The eighth step (0.45 + 0.1 past 0.5) re-arms at
        // (rand / 32768 * 0.7 - 1.5) * gap, then the timer runs on.
        assert!(
            (-1.5..=-0.8).contains(&timers[7]),
            "re-armed below 0: {timers:?}"
        );
        assert!(!flashes[8]);
        assert_eq!(colours[8], n.fog_color);

        n.background_lightning.duration = 0.0;
        let timer = n.background_lightning.timer;
        assert_eq!(n.fill_fog_rgb(&mut rand), n.fog_color);
        assert_eq!(n.background_lightning.timer.to_bits(), timer.to_bits());
    }

    const ON: FieldOptions = FieldOptions {
        effects: true,
        nebula: true,
    };

    #[test]
    fn the_exterior_factor_ramps_over_the_fog_distance() {
        let n = sphere([0.0; 3], 1000.0);
        assert_eq!(n.zone_exterior_factor([0.0; 3]), 1.0, "at the centre");
        assert_eq!(n.zone_exterior_factor([950.0, 0.0, 0.0]), 0.5);
        assert_eq!(
            n.zone_exterior_factor([500.0, 0.0, 0.0]),
            1.0,
            "deep inside"
        );
        assert_eq!(n.zone_exterior_factor([1001.0, 0.0, 0.0]), 0.0, "outside");
    }

    #[test]
    fn a_point_finds_the_hint_first_then_the_list_order() {
        let list = [sphere([0.0; 3], 1000.0), sphere([500.0, 0.0, 0.0], 1000.0)];
        assert_eq!(find_nebula(&list, ON, [400.0, 0.0, 0.0], None).0, Some(0));
        assert_eq!(
            find_nebula(&list, ON, [400.0, 0.0, 0.0], Some(1)).0,
            Some(1)
        );
        let off = FieldOptions {
            effects: true,
            nebula: false,
        };
        assert_eq!(find_nebula(&list, off, [0.0; 3], None), (None, 0.0));
    }

    #[test]
    fn the_enclosing_nebula_controls_and_the_others_queue() {
        let list = [
            sphere([5000.0, 0.0, 0.0], 1000.0),
            sphere([0.0; 3], 1000.0),
            sphere([9000.0, 0.0, 0.0], 1000.0),
        ];
        let (f, queue) = select_field_controllers(&list, ON, [0.0; 3], 20_000.0);
        assert_eq!(
            (f.controller, f.enclosure, f.radius_sq),
            (Some(1), 2, 2500.0)
        );
        assert!(queue.is_empty(), "full enclosure empties the queue");
        // Outside every zone the nearest controls at level 0.
        let (f, queue) = select_field_controllers(&list, ON, [3000.0, 0.0, 0.0], 20_000.0);
        assert_eq!((f.controller, f.enclosure), (Some(0), 0));
        assert_eq!(queue.len(), 2);
    }

    #[test]
    fn the_fog_follows_the_depth_into_the_zone() {
        let mut n = sphere([0.0; 3], 1000.0);
        n.fog_near = 10.0;
        // Outside: near and far follow the depth.
        n.update_fog([1100.0, 0.0, 0.0], false, 0.1);
        assert_eq!(
            (n.fog_amount, n.fog_near_now, n.fog_far),
            (0.0, 110.0, 210.0)
        );
        // Half way through the fog span (distance plus near).
        n.update_fog([945.0, 0.0, 0.0], false, 0.1);
        assert_eq!(
            (n.fog_amount, n.fog_near_now, n.fog_far),
            (0.5, 10.0, 110.0)
        );
        n.update_fog([0.0, 0.0, 10.0], false, 0.1);
        assert_eq!(n.fog_amount, 1.0, "deep inside");
        assert!(!n.reloaded && n.timers[0] > 0.29);
        // Its radius is the controller's once the camera is inside.
        let (f, _) = select_field_controllers(&[n], ON, [0.0, 0.0, 10.0], 20_000.0);
        assert_eq!((f.enclosure, f.radius_sq), (2, 12_100.0));
    }

    fn ambient_nebula() -> SpaceNebula {
        let mut n = sphere([0.0; 3], 1000.0);
        n.ambient_light = Some(NebulaAmbientLight::default());
        n.fog_amount = 1.0;
        n.dt = 0.25;
        n
    }

    fn draws(rand: &neuron_core::rng::CrtRand, before: &neuron_core::rng::CrtRand) -> usize {
        let mut probe = before.clone();
        (0..16)
            .find(|_| {
                let same = probe == *rand;
                if !same {
                    probe.rand();
                }
                same
            })
            .unwrap_or(usize::MAX)
    }

    /// `NebulaAmbientTick`: nothing below full fog or while the timer
    /// stays at or below 0; past 0 a flicker of two draws that lights it;
    /// past the duration a re-arm of four draws that turns it off.
    #[test]
    fn the_ambient_light_flickers_and_rearms() {
        let mut rand = neuron_core::rng::CrtRand::with_seed(9);
        let mut n = ambient_nebula();
        n.fog_amount = 0.5;
        let before = rand.clone();
        n.tick_ambient_light([1.0, 2.0, 3.0], &mut rand);
        assert_eq!((draws(&rand, &before), n.ambient_timer), (0, -1.0));

        n.fog_amount = 1.0;
        n.tick_ambient_light([1.0, 2.0, 3.0], &mut rand);
        assert_eq!((draws(&rand, &before), n.ambient_timer), (0, -0.75));

        n.ambient_timer = -0.125;
        n.tick_ambient_light([1.0, 2.0, 3.0], &mut rand);
        let light = n.ambient_light.clone().unwrap_or_default();
        assert_eq!(draws(&rand, &before), 2);
        assert_eq!(n.ambient_timer, 0.125);
        assert!(light.lit);
        assert_eq!(light.position, [1.0, 2.0, 3.0]);

        let before = rand.clone();
        n.ambient_timer = 0.375;
        n.tick_ambient_light([1.0, 2.0, 3.0], &mut rand);
        let light = n.ambient_light.clone().unwrap_or_default();
        assert_eq!(draws(&rand, &before), 4);
        assert!(!light.lit);
        assert!(n.ambient_timer < 0.0 && n.ambient_timer >= -4.5);
        let direction = light.direction.expect("aimed by the re-arm");
        let len: f32 = direction.iter().map(|v| v * v).sum();
        assert!((len - 1.0).abs() < 1e-5, "{len}");
    }

    /// The flicker's colour: the two draws' product times the intensity
    /// (raised while the background lightning flashes) and the colour,
    /// each channel below 1 and truncated to a byte.
    #[test]
    fn the_ambient_flicker_scales_the_colour() {
        let mut n = ambient_nebula();
        n.ambient_timer = 0.125;
        n.dynamic_lightning.color = [1.0, 0.5, 0.0];
        let mut rand = neuron_core::rng::CrtRand::with_seed(4);
        let mut probe = rand.clone();
        let (a, b) = (f64::from(probe.rand()), f64::from(probe.rand()));
        n.tick_ambient_light([0.0; 3], &mut rand);
        let u0 = f64::from((a * 3.051_757_812_5e-5) as f32);
        let flick = b * u0 * 0.25 * 3.051_757_812_5e-5;
        let red = f64::from((flick * 255.0) as f32);
        let light = n.ambient_light.clone().unwrap_or_default();
        assert_eq!(light.color[0], red as u8);
        assert_eq!(light.color[2], 0);
        assert!(light.color[1] <= light.color[0]);
    }

    /// The ambient light is a game light: it lights the scene's objects
    /// with its flicker while it is lit, along its direction, and none
    /// when it is off; the nebula's end releases it.
    #[test]
    fn the_ambient_light_lights_the_scene_while_it_is_lit() {
        let mut lights = GameLights::default();
        let mut n = ambient_nebula();
        n.light_scene(&mut lights);
        assert_eq!((lights.len(), lights.enabled_lights().len()), (1, 0));
        if let Some(l) = n.ambient_light.as_mut() {
            *l = NebulaAmbientLight {
                position: [1.0, 2.0, 3.0],
                direction: Some([0.0, -1.0, 0.0]),
                color: [255, 0, 255],
                lit: true,
                light: l.light,
            };
        }
        n.light_scene(&mut lights);
        n.light_scene(&mut lights);
        let mut scene = crate::scene_lights::SceneLights::default();
        scene.game.extend(lights.enabled_lights());
        scene.rebuild_grid();
        // Far from the camera as near it: a directional light.
        let near = scene.nearby([90_000.0, 0.0, 0.0], 10.0, false);
        assert_eq!(near, [0]);
        let light = &scene.game[0];
        assert_eq!(light.position, [1.0, 2.0, 3.0]);
        assert_eq!(light.d3d.direction, [0.0, -1.0, 0.0]);
        assert_eq!(light.color, [1.0, 0.0, 1.0]);
        if let Some(l) = n.ambient_light.as_mut() {
            l.lit = false;
        }
        n.light_scene(&mut lights);
        assert!(lights.enabled_lights().is_empty());
        assert_eq!(lights.len(), 1, "kept for the next flash");
        n.release_light(&mut lights);
        assert!(lights.is_empty());
    }

    /// Outside the nebula the fog update switches a lit light off.
    #[test]
    fn leaving_the_fog_switches_the_ambient_light_off() {
        let mut n = ambient_nebula();
        if let Some(l) = n.ambient_light.as_mut() {
            l.lit = true;
        }
        n.update_fog([5000.0, 0.0, 0.0], false, 0.25);
        assert_eq!(n.ambient_light.map(|l| l.lit), Some(false));
    }
}
