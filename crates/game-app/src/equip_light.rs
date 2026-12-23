//! A ship's or solar's running lights in space (work package P5.4b): the
//! light equipment's client wrapper (`FCliLightEquipFx`,
//! `client_equip_fx.cpp`), its effect (`CliEquipLight`,
//! `Client\space\FlashLight.cpp`) and the light archetypes' client
//! companions (`FCliEQLight`, `client_cliobj.cpp`).
//!
//! - **The companions** ([`LightArchDb`]): the `[Light]` sections of the
//!   `[Data] equipment` files, `inherit` copying a loaded record.
//! - **The effect** ([`EquipLight`]): made when an active light of a newly
//!   created ship or solar activates (`FCliLightEquipFx::Activate`), on
//!   the instance its hardpoint was found on, at the hardpoint's frame;
//!   `CliEquipLightInit` draws the blink period's jitter and its phase.
//!   Each frame its owner's effect list is swept (the owner is drawn) it
//!   ticks its blink (`TickDraw`) and, with the `FLASHLIGHTS` option at 1,
//!   draws its flare (`CliEquipLightDrawFlare`): a bulb and a glow quad
//!   through the screen-quad batch (`ScreenQuadEnqueueFlare`, the "shine"
//!   texture, additive).

use std::collections::BTreeMap;

use game_sim::data::DataSource;
use neuron_client::engine::{FanVertex, ScreenBatch};
use neuron_client::render::appearance::Camera;
use neuron_client::ui::immediate::primitive;
use neuron_core::id::create_id;
use neuron_core::math::{Transform, Vector, transform_xform};

use crate::objects::GameobjKey;

fn e(v: f32) -> f64 {
    f64::from(v)
}

fn r(v: f64) -> f32 {
    v as f32
}

/// `get_value_float`: the value as the C++ `float` it returns.
fn value_f32(reader: &mut neuron_core::ini::IniReader, index: u32) -> f32 {
    r(reader.value_float(index))
}

/// `kRandUnit`: `rand()`'s scale, 1/32768.
const RAND_UNIT: f64 = 3.051_757_812_5e-5;

/// `FCliEQLight`'s fields (the companion of a `[Light]` archetype).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LightArch {
    /// `+0x54` `color`, over 255.
    pub color: [f32; 3],
    /// `+0x60` `glow_color`, over 255; a `color` line seeds an unset one.
    pub glow_color: [f32; 3],
    /// `+0x6c` `min_color`, over 255.
    pub min_color: [f32; 3],
    /// `+0x78` `bulb_size` (1).
    pub bulb_size: f32,
    /// `+0x7c` `glow_size` (1).
    pub glow_size: f32,
    /// `+0x80` `avg_delay` (0).
    pub avg_delay: f32,
    /// `+0x84` `blink_duration` (0.3).
    pub blink_duration: f32,
    /// `+0x88` `intensity` (0).
    pub intensity: f32,
    /// `+0x8c`, `+0x90`: `flare_cone`'s cosines, the second value's first
    /// (-1, -1).
    pub flare_cone_cos: [f32; 2],
    /// `+0x94` `lightsource_cone` (180).
    pub lightsource_cone: f32,
}

impl Default for LightArch {
    /// `FCliEQLight::FCliEQLight`.
    fn default() -> Self {
        Self {
            color: [0.0; 3],
            glow_color: [0.0; 3],
            min_color: [0.0; 3],
            bulb_size: 1.0,
            glow_size: 1.0,
            avg_delay: 0.0,
            blink_duration: 0.3,
            intensity: 0.0,
            flare_cone_cos: [-1.0, -1.0],
            lightsource_cone: 180.0,
        }
    }
}

impl LightArch {
    /// `FCliEQLight::ReadUnknown`: one key; false for a key it does not
    /// read.
    fn read(&mut self, reader: &mut neuron_core::ini::IniReader) -> bool {
        const COLOR_SCALE: f32 = 1.0 / 255.0;
        const DEG_TO_RAD: f32 = 0.017_453_292;
        let triplet = |reader: &mut neuron_core::ini::IniReader| {
            [0, 1, 2].map(|i| r(e(value_f32(reader, i)) * e(COLOR_SCALE)))
        };
        if reader.is_value(b"color") {
            self.color = triplet(reader);
            if self.glow_color == [0.0; 3] {
                self.glow_color = self.color;
            }
        } else if reader.is_value(b"glow_color") {
            self.glow_color = triplet(reader);
        } else if reader.is_value(b"min_color") {
            self.min_color = triplet(reader);
        } else if reader.is_value(b"avg_delay") {
            self.avg_delay = value_f32(reader, 0);
        } else if reader.is_value(b"intensity") {
            self.intensity = value_f32(reader, 0);
        } else if reader.is_value(b"bulb_size") {
            self.bulb_size = value_f32(reader, 0);
        } else if reader.is_value(b"glow_size") {
            self.glow_size = value_f32(reader, 0);
        } else if reader.is_value(b"blink_duration") {
            self.blink_duration = value_f32(reader, 0);
        } else if reader.is_value(b"flare_cone") {
            let (v0, v1) = (value_f32(reader, 0), value_f32(reader, 1));
            self.flare_cone_cos = [
                r((e(v1) * e(DEG_TO_RAD)).cos()),
                r((e(v0) * e(DEG_TO_RAD)).cos()),
            ];
        } else if reader.is_value(b"lightsource_cone") {
            self.lightsource_cone = value_f32(reader, 0);
        } else {
            return false;
        }
        true
    }
}

/// The light archetypes' companions, by nickname id.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LightArchDb {
    /// The records.
    pub records: BTreeMap<u32, LightArch>,
}

impl LightArchDb {
    /// The `[Light]` sections of every `[Data] equipment` file.
    #[must_use]
    pub fn from_config(
        source: &dyn DataSource,
        config: &game_sim::data::config::DataConfig,
    ) -> Self {
        let mut db = Self::default();
        for entry in &config.entries {
            if entry.key.eq_ignore_ascii_case(b"equipment") {
                db.load_ini(source, &entry.value);
            }
        }
        db
    }

    /// The `[Light]` sections of one file: `nickname` names the record,
    /// `inherit` copies a loaded one, the other keys are the companion's.
    pub fn load_ini(&mut self, source: &dyn DataSource, path: &[u8]) {
        let Some(mut reader) = game_sim::data::open_ini(source, path) else {
            return;
        };
        while reader.read_header() {
            if !reader.is_header(b"Light") {
                continue;
            }
            let mut nickname = None;
            let mut arch = LightArch::default();
            while reader.read_value() {
                if reader.is_value(b"nickname") {
                    nickname = Some(create_id(&reader.value_string()));
                } else if reader.is_value(b"inherit") {
                    if let Some(donor) = self.records.get(&create_id(&reader.value_string())) {
                        arch = *donor;
                    }
                } else {
                    let _ = arch.read(&mut reader);
                }
            }
            if let Some(id) = nickname {
                self.records.insert(id, arch);
            }
        }
    }
}

/// What `CliEquipLightInit` draws from the client's `rand()` for a light,
/// in order: the blink period's jitter, then the phase.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LightSeed {
    /// The light item's id.
    pub equip: u16,
    /// The light's archetype.
    pub arch: u32,
    /// The instance its hardpoint was found on (`GetParentConnector`).
    pub instance: Option<u32>,
    /// The hardpoint's frame in that instance's space (`GetHardPointInfo`).
    pub local: Transform,
    /// The first draw.
    pub period_rand: i32,
    /// The second draw.
    pub phase_rand: i32,
}

/// One running light (`CliEquipLight`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EquipLight {
    /// The owner (the effect's watch).
    pub owner: GameobjKey,
    /// The light item.
    pub equip: u16,
    /// The part instance it is attached to (`EffectAttach`).
    pub instance: Option<u32>,
    /// The hardpoint's frame in that instance's space.
    pub local: Transform,
    /// Its companion.
    pub arch: LightArch,
    /// `+0x70` the blinks per second, 0 without a period.
    pub blink_rate: f32,
    /// `+0x74` the lit part of the period.
    pub blink_duty: f32,
    /// `+0x7c` the blink level.
    pub blink_brightness: f32,
    /// `+0x78` where in its period the light is.
    pub blink_phase: f32,
    /// `+0x98` the real light source of a player-owned light with an
    /// intensity above zero ([`EquipLight::make_game_light`]).
    pub game_light: Option<crate::game_light::GameLightId>,
}

impl EquipLight {
    /// `CliEquipLightInit`: the period `(r / 32768 * 0.2 + 0.9) *
    /// avg_delay` from the first draw; above zero it gives the rate (its
    /// inverse) and the duty (the blink duration, at most the period,
    /// times the rate); the brightness starts at 1 and the phase is the
    /// second draw over 32768. The player's real light source for an
    /// intensity above zero is [`EquipLight::make_game_light`]'s.
    #[must_use]
    pub fn new(owner: GameobjKey, seed: LightSeed, arch: LightArch) -> Self {
        let mut light = Self {
            owner,
            equip: seed.equip,
            instance: seed.instance,
            local: seed.local,
            arch,
            blink_rate: 0.0,
            blink_duty: 1.0,
            blink_brightness: 1.0,
            blink_phase: 0.0,
            game_light: None,
        };
        let period_ext = (f64::from(seed.period_rand) * RAND_UNIT * 0.200_000_047_683_715_82
            + 0.899_999_976_158_142_1)
            * e(arch.avg_delay);
        let period = r(period_ext);
        if period_ext > 0.0 {
            let rate_ext = 1.0 / e(period);
            light.blink_rate = r(rate_ext);
            let lit = if arch.blink_duration > period {
                period
            } else {
                arch.blink_duration
            };
            light.blink_duty = r(rate_ext * e(lit));
        }
        light.blink_phase = r(f64::from(seed.phase_rand) * RAND_UNIT);
        light
    }

    /// `CliEquipLightInit`'s real light: an intensity above zero warns
    /// when the light also blinks ("real light sources so no longer
    /// blink"); a player-owned one then gets a game light of its colour
    /// (each component `floor(c * 255 + 0.5)`, the low byte) and the
    /// intensity as its radius, a spot of `lightsource_cone` degrees below
    /// 180 and a point light otherwise, enabled; one that does not enable
    /// is released.
    pub fn make_game_light(
        &mut self,
        player_owned: bool,
        lights: &mut crate::game_light::GameLights,
    ) {
        if self.arch.intensity <= 0.0 || self.arch.intensity.is_nan() {
            return;
        }
        if self.blink_rate != 0.0 {
            neuron_core::diag::dump(
                neuron_core::diag::DumpFlags::WARNING,
                "Client\\space\\FlashLight.cpp(141) : *** WARNING: CliEquipLight: real light sources so no longer blink",
            );
        }
        if !player_owned {
            return;
        }
        let id = lights.create();
        if let Some(g) = lights.get_mut(id) {
            let rgb = self.arch.color.map(|c| {
                let [low, ..] =
                    neuron_core::num::trunc_to_i32((e(c) * 255.0 + 0.5).floor()).to_le_bytes();
                low
            });
            g.light.set_color_bytes(rgb);
            g.light.set_radius(self.arch.intensity);
            if self.arch.lightsource_cone < 180.0 {
                g.light.set_type(2, true);
                g.light.set_cone_angle(self.arch.lightsource_cone);
            } else {
                g.light.set_type(1, true);
            }
        }
        if !lights.enable(id) {
            lights.release(id);
            return;
        }
        self.game_light = Some(id);
    }

    /// `~FCliEquipLight`: the real light disabled and released.
    pub fn drop_game_light(&mut self, lights: &mut crate::game_light::GameLights) {
        if let Some(id) = self.game_light.take() {
            lights.disable(id);
            lights.release(id);
        }
    }

    /// `TickDraw`: without a rate nothing; otherwise the phase advances by
    /// `dt` times the rate (wrapped into [0, 1) at 1 or above), and the
    /// brightness is 0 past the duty, else the triangle `2 / duty *
    /// phase` folded above 1 as `2 - x`.
    pub fn tick(&mut self, dt: f32) {
        if self.blink_rate == 0.0 {
            return;
        }
        let phase = e(dt) * e(self.blink_rate) + e(self.blink_phase);
        self.blink_phase = r(phase);
        if phase >= 1.0 {
            self.blink_phase = r(phase - phase.floor());
        }
        if self.blink_phase > self.blink_duty {
            self.blink_brightness = 0.0;
            return;
        }
        let mut wave = 2.0 / e(self.blink_duty) * e(self.blink_phase);
        if wave > 1.0 {
            wave = 2.0 - wave;
        }
        self.blink_brightness = r(wave);
    }

    /// `BuildGeometry` with the `FLASHLIGHTS` option at 1
    /// (`CliEquipLightDrawFlare`): the glow faded by the flare cone (the
    /// direction from the camera against the frame's third column), the
    /// bulb `min_color + brightness * (color - min_color)`, the glow
    /// `brightness * glow_color * fade`, through `ScreenQuadEnqueueFlare`
    /// at the light's world position. A negative brightness draws nothing.
    pub fn flare(
        &self,
        world: &Transform,
        camera: &mut dyn Camera,
        shine: (u32, [f32; 4]),
        notes: Option<&mut Vec<FlareNote>>,
    ) -> Option<ScreenBatch> {
        if self.blink_brightness < 0.0 {
            return None;
        }
        let a = &self.arch;
        let p = world.translation;
        let mut fade = 1.0f32;
        if a.flare_cone_cos[0] > a.flare_cone_cos[1] {
            let cam = camera.position();
            let mut dir = [p.x - cam[0], p.y - cam[1], p.z - cam[2]];
            let length_sq =
                r(e(dir[2]) * e(dir[2]) + e(dir[1]) * e(dir[1]) + e(dir[0]) * e(dir[0]));
            let bits = 0x5f37_59df_i32.wrapping_sub(length_sq.to_bits().cast_signed() >> 1);
            let guess = f32::from_bits(bits.cast_unsigned());
            let inv = (1.5 - e(guess) * e(guess) * e(length_sq) * 0.5) * e(guess);
            for d in &mut dir {
                *d = r(e(*d) * inv);
            }
            let m = &world.rotation.m;
            let dot = r(e(dir[2]) * e(m[2][2]) + e(dir[1]) * e(m[1][2]) + e(dir[0]) * e(m[0][2]));
            if dot < a.flare_cone_cos[1] {
                fade = 0.0;
            } else if dot < a.flare_cone_cos[0] {
                fade = r((e(dot) - e(a.flare_cone_cos[1]))
                    / (e(a.flare_cone_cos[0]) - e(a.flare_cone_cos[1])));
            }
        }
        let b = self.blink_brightness;
        let glow = [0, 1, 2].map(|i| r(e(r(e(b) * e(a.glow_color[i]))) * e(fade)));
        let span = [0, 1, 2].map(|i| r(e(a.color[i]) - e(a.min_color[i])));
        let bulb = [
            r(e(r(e(b) * e(span[0]))) + e(a.min_color[0])),
            r(e(r(e(b) * e(span[1]))) + e(a.min_color[1])),
            r(e(b) * e(span[2]) + e(a.min_color[2])),
        ];
        if let Some(notes) = notes {
            notes.push(FlareNote {
                pos: [p.x, p.y, p.z],
                brightness: b,
                fade,
                bulb,
                glow,
                bulb_size: a.bulb_size,
                glow_size: a.glow_size,
            });
        }
        enqueue_flare(camera, p, bulb, glow, a.bulb_size, a.glow_size, shine)
    }
}

/// What the oracle's `eqflare` record (`CliEquipLightDrawFlare`, PT48)
/// says of a flare drawn: its world position, the blink brightness, the
/// cone's fade, the bulb and glow colours and their sizes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlareNote {
    pub pos: [f32; 3],
    pub brightness: f32,
    pub fade: f32,
    pub bulb: [f32; 3],
    pub glow: [f32; 3],
    pub bulb_size: f32,
    pub glow_size: f32,
}

/// `ScreenQuadEnqueueFlare`: the position into camera space; nothing
/// unless it is in front of the near plane, or when both horizontal radii
/// are below a pixel; otherwise the bulb's quad and the glow's around the
/// projected centre, each clipped to the viewport (`EnqueueFlareQuad`),
/// with the frame's texture, additive (`ScreenQuadBeginBatchFrame(frame,
/// 1)`: one, one), at depth A (`1 - near / -z`), for the depth-tested
/// flush of the effects list.
fn enqueue_flare(
    camera: &mut dyn Camera,
    position: Vector,
    bulb_color: [f32; 3],
    glow_color: [f32; 3],
    bulb_size: f32,
    glow_size: f32,
    (texture, uv): (u32, [f32; 4]),
) -> Option<ScreenBatch> {
    let view = Transform::from_words(camera.view_transform());
    let cs = transform_xform(&view, position);
    let depth = r(e(cs.z) - e(cs.z) * 0.001);
    let z_near = camera.z_near();
    if e(depth) - e(z_near) >= 0.0 {
        return None;
    }
    let inv_depth = r(-1.0 / e(depth));
    let x_over_near = r(camera.x_scale_over_near());
    let scale_x = r(e(z_near) * e(x_over_near));
    let y_over_near = r(camera.y_scale_over_near());
    let scale_y = r(e(z_near) * e(y_over_near));
    let per_x = e(scale_x) * e(inv_depth);
    let per_y = e(scale_y) * e(inv_depth);
    let bulb_rx_ext = e(bulb_size) * per_x;
    let bulb_rx = r(bulb_rx_ext);
    let bulb_ry = r((e(bulb_size) * per_y).abs());
    let glow_rx = r(per_x * e(glow_size));
    let glow_ry = r((per_y * e(glow_size)).abs());
    if bulb_rx_ext < 1.0 && e(glow_rx) < 1.0 {
        return None;
    }
    let rect = camera.viewport();
    let half_x = f64::from(rect[2] - rect[0]) * 0.5;
    let sx = r((half_x + e(cs.x) * e(scale_x) * e(inv_depth)) + f64::from(rect[0]));
    let half_y = f64::from(rect[3] - rect[1]) * 0.5;
    let sy = r((half_y + e(cs.y) * e(scale_y) * e(inv_depth)) + f64::from(rect[1]));
    // depth A = 1 - near * InvDepth: the vertices' `Z` in the depth
    // buffer, tested against the hulls drawn (less or equal).
    let depth_a = r(1.0 - e(z_near) * e(inv_depth));
    let mut vertices = Vec::new();
    for (color, rx, ry) in [
        (bulb_color, bulb_rx, bulb_ry),
        (glow_color, glow_rx, glow_ry),
    ] {
        flare_quad(&mut vertices, rect, color, rx, ry, sx, sy, uv, depth_a);
    }
    if vertices.is_empty() {
        return None;
    }
    Some(ScreenBatch {
        texture,
        blend: (2, 2),
        primitive: primitive::QUADS,
        vertices,
    })
}

/// The black fog of the effects' pass ([`crate::space_effects::FieldFrame::
/// effect_fog`]) on a flare at `position`. The reference's quads are
/// pre-transformed, all their vertices at the flare's depth (`RHW`), so the
/// table fog is one factor for the whole quad, and under black fog the
/// factor times the colour. The port's quads go through a flat projection
/// without that depth, so they take the factor here.
pub fn fog_flare(
    batch: &mut ScreenBatch,
    camera: &mut dyn Camera,
    position: Vector,
    fog: &neuron_client::engine::light::ModelFog,
) {
    let view = Transform::from_words(camera.view_transform());
    let cs = transform_xform(&view, position);
    let depth = -r(e(cs.z) - e(cs.z) * 0.001);
    if fog.end.to_bits() == fog.start.to_bits() {
        return;
    }
    let factor = r(((e(fog.end) - e(depth)) / (e(fog.end) - e(fog.start))).clamp(0.0, 1.0));
    for vertex in &mut batch.vertices {
        for channel in &mut vertex.color[..3] {
            *channel = r(e(*channel) * e(factor));
        }
    }
}

/// `EnqueueFlareQuad`: nothing unless the horizontal radius is above 1;
/// the colour's bytes (each `x * 255` truncated, its low byte kept),
/// nothing when the three sum to 1 or less; the square clipped to the
/// viewport's columns, then rows, with the UVs (`ScreenQuadClip1D`);
/// every vertex at the flare's depth A.
#[allow(clippy::too_many_arguments)]
fn flare_quad(
    out: &mut Vec<FanVertex>,
    rect: [i32; 4],
    color: [f32; 3],
    rx: f32,
    ry: f32,
    sx: f32,
    sy: f32,
    uv: [f32; 4],
    depth: f32,
) {
    if rx <= 1.0 || rx.is_nan() {
        return;
    }
    let bytes = color.map(|c| neuron_core::num::trunc_to_i32(e(c) * e(255.0_f32)).cast_unsigned());
    if bytes[0].wrapping_add(bytes[1]).wrapping_add(bytes[2]) <= 1 {
        return;
    }
    let [mut x0, mut x1] = [r(e(sx) - e(rx)), r(e(sx) + e(rx))];
    let [mut y0, mut y1] = [r(e(sy) - e(ry)), r(e(sy) + e(ry))];
    let [mut u0, mut v0, mut u1, mut v1] = uv;
    #[allow(clippy::cast_precision_loss)]
    let (left, top, right, bottom) = (
        rect[0] as f32,
        rect[1] as f32,
        rect[2] as f32,
        rect[3] as f32,
    );
    if clip_1d(
        &mut x0,
        &mut x1,
        &mut u0,
        &mut u1,
        left,
        right,
        r(e(rx) + e(rx)),
    ) == 0
    {
        return;
    }
    if clip_1d(
        &mut y0,
        &mut y1,
        &mut v0,
        &mut v1,
        top,
        bottom,
        r(e(ry) + e(ry)),
    ) == 0
    {
        return;
    }
    let rgba = [
        f32::from((bytes[0] & 0xff) as u8) / 255.0,
        f32::from((bytes[1] & 0xff) as u8) / 255.0,
        f32::from((bytes[2] & 0xff) as u8) / 255.0,
        1.0,
    ];
    for (x, y, u, v) in [
        (x0, y0, u0, v0),
        (x0, y1, u0, v1),
        (x1, y1, u1, v1),
        (x1, y0, u1, v0),
    ] {
        out.push(FanVertex {
            position: [x, y, depth],
            color: rgba,
            uv: [u, v],
        });
    }
}

/// `ScreenQuadClip1D`: 0 when the span is outside `[lo, hi)`; otherwise
/// each edge beyond a bound moves to it with its attribute moved in
/// proportion (−1), or 1 when nothing moved.
fn clip_1d(
    edge0: &mut f32,
    edge1: &mut f32,
    attr0: &mut f32,
    attr1: &mut f32,
    lo: f32,
    hi: f32,
    span: f32,
) -> i32 {
    if *edge1 < lo {
        return 0;
    }
    if e(*edge0) >= e(hi) {
        return 0;
    }
    let mut result = 1;
    let delta_lo = e(lo) - e(*edge0);
    if delta_lo > 0.0 {
        result = -1;
        *edge0 = r(delta_lo + e(*edge0));
        *attr0 = r((e(*attr1) - e(*attr0)) * (delta_lo / e(span)) + e(*attr0));
    }
    let delta_hi = e(hi) - e(*edge1);
    if delta_hi >= 0.0 || delta_hi.is_nan() {
        return result;
    }
    *edge1 = r(delta_hi + e(*edge1));
    *attr1 = r((e(*attr1) - e(*attr0)) * (delta_hi / e(span)) + e(*attr1));
    -1
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key() -> GameobjKey {
        let mut objects = crate::objects::ClientObjects::default();
        objects.register(
            crate::objects::ClientObject {
                id: 1,
                kind: crate::objects::ClientObjectKind::Ship,
                archetype: 0,
                handle: None,
                remote_physics: false,
            },
            &(),
        )
    }

    fn seed(period_rand: i32, phase_rand: i32) -> LightSeed {
        LightSeed {
            equip: 34,
            arch: 0,
            instance: None,
            local: Transform::IDENTITY,
            period_rand,
            phase_rand,
        }
    }

    /// `CliEquipLightInit` with `avg_delay` 2 and `blink_duration` 3: the
    /// period jitter 0.9 + r * 0.2 / 32768 of 2, its inverse the rate, the
    /// duty 1 (the duration capped by the period), the phase r / 32768; a
    /// light without `avg_delay` never blinks.
    #[test]
    fn a_players_bright_light_is_a_real_light_source() {
        let arch = LightArch {
            color: [1.0, 0.5, 0.0],
            intensity: 30.0,
            lightsource_cone: 40.0,
            ..LightArch::default()
        };
        let mut lights = crate::game_light::GameLights::default();
        // Another's light: none.
        let mut other = EquipLight::new(key(), seed(0, 0), arch);
        other.make_game_light(false, &mut lights);
        assert!(other.game_light.is_none() && lights.is_empty());
        // The player's: a spot of the colour and the intensity, enabled.
        let mut own = EquipLight::new(key(), seed(0, 0), arch);
        own.make_game_light(true, &mut lights);
        let id = own.game_light.expect("a game light");
        let g = lights.get(id).expect("live");
        assert!(g.light.enabled());
        assert_eq!(g.light.d3d.kind, 2);
        assert_eq!(g.light.d3d.range, 30.0);
        assert_eq!(g.light.color, [1.0, 128.0 / 255.0, 0.0]);
        let phi = (40.0f64 * f64::from(std::f32::consts::PI / 180.0)) as f32;
        assert_eq!(g.light.d3d.phi, phi);
        assert_eq!(g.light.d3d.theta, (f64::from(phi) * 0.5) as f32);
        assert_eq!(lights.enabled_lights().len(), 1);
        // A full cone is a point light; no intensity, no light.
        let mut point = EquipLight::new(
            key(),
            seed(0, 0),
            LightArch {
                lightsource_cone: 180.0,
                ..arch
            },
        );
        point.make_game_light(true, &mut lights);
        let p = point
            .game_light
            .and_then(|id| lights.get(id))
            .expect("point");
        assert_eq!(p.light.d3d.kind, 1);
        let mut dark = EquipLight::new(key(), seed(0, 0), LightArch::default());
        dark.make_game_light(true, &mut lights);
        assert!(dark.game_light.is_none());
        // The light's end takes its source with it.
        own.drop_game_light(&mut lights);
        point.drop_game_light(&mut lights);
        assert!(lights.is_empty());
    }

    #[test]
    fn a_light_blinks_by_its_drawn_period() {
        let arch = LightArch {
            avg_delay: 2.0,
            blink_duration: 3.0,
            ..LightArch::default()
        };
        let light = EquipLight::new(key(), seed(16384, 8192), arch);
        let period =
            (16384.0 * RAND_UNIT * 0.200_000_047_683_715_82 + 0.899_999_976_158_142_1) * 2.0;
        assert_eq!(light.blink_rate, (1.0 / f64::from(period as f32)) as f32);
        assert_eq!(light.blink_duty, 1.0);
        assert_eq!(light.blink_phase, 0.25);
        let steady = EquipLight::new(key(), seed(5, 9), LightArch::default());
        assert_eq!(steady.blink_rate, 0.0);
        let mut ticked = steady;
        ticked.tick(0.5);
        assert_eq!(ticked.blink_brightness, 1.0, "no rate: no blink");
    }

    /// `TickDraw`: the triangle wave over the duty, dark after it, the
    /// phase wrapped at 1.
    #[test]
    fn the_blink_is_a_triangle_over_the_duty() {
        let mut light = EquipLight::new(key(), seed(0, 0), LightArch::default());
        light.blink_rate = 1.0;
        light.blink_duty = 0.5;
        light.blink_phase = 0.0;
        light.tick(0.125);
        assert_eq!(light.blink_brightness, 0.5);
        light.tick(0.25);
        assert_eq!(light.blink_brightness, 0.5, "folded: 2 - 1.5");
        light.tick(0.25);
        assert_eq!(light.blink_brightness, 0.0, "past the duty");
        light.tick(0.5);
        assert_eq!(light.blink_phase, 0.125, "wrapped");
    }

    /// `ScreenQuadEnqueueFlare`'s depth A, `1 - near / -z` with `z`
    /// pulled in by a thousandth: every vertex of both quads carries it,
    /// so the depth-tested flush hides a flare behind a nearer hull.
    #[test]
    fn a_flares_quads_carry_its_depth() {
        let mut camera = neuron_client::ui::camera::Camera::default();
        camera.set_viewport([0, 0, 640, 480]);
        let near = camera.z_near;
        let batch = enqueue_flare(
            &mut camera,
            Vector::new(0.0, 0.0, -100.0),
            [1.0, 1.0, 1.0],
            [0.5, 0.5, 0.5],
            2.0,
            8.0,
            (7, [0.0, 0.0, 1.0, 1.0]),
        )
        .expect("a flare in front of the camera");
        let depth = r(-100.0 - -100.0 * 0.001);
        let expected = r(1.0 - e(near) * e(r(-1.0 / e(depth))));
        assert_eq!(batch.vertices.len(), 8);
        assert!(batch.vertices.iter().all(|v| v.position[2] == expected));
        assert!(expected > 0.0 && expected < 1.0);
    }

    /// In a nebula a flare fades to black with its depth, whole before the
    /// fog's start and gone past its end; its alpha stays.
    #[test]
    fn a_flare_fades_in_the_effects_fog() {
        let mut camera = neuron_client::ui::camera::Camera::default();
        camera.set_viewport([0, 0, 640, 480]);
        let fog = neuron_client::engine::light::ModelFog {
            color: 0xff00_0000,
            start: 100.0,
            end: 1100.0,
        };
        for (z, factor) in [(-50.0f32, 1.0), (-600.0, 0.5006), (-2000.0, 0.0)] {
            let at = Vector::new(0.0, 0.0, z);
            let mut batch = ScreenBatch {
                texture: 7,
                blend: (2, 2),
                primitive: primitive::QUADS,
                vertices: vec![
                    FanVertex {
                        position: [0.0; 3],
                        color: [1.0, 0.5, 0.25, 1.0],
                        uv: [0.0; 2],
                    };
                    4
                ],
            };
            fog_flare(&mut batch, &mut camera, at, &fog);
            for v in &batch.vertices {
                for (got, full) in v.color.iter().zip([1.0, 0.5, 0.25]) {
                    assert!((got - full * factor).abs() < 1e-5, "{z}: {:?}", v.color);
                }
                assert_eq!(v.color[3], 1.0);
            }
        }
    }

    /// `ScreenQuadClip1D`: inside, a clipped edge with its UV, and outside.
    #[test]
    fn a_quad_is_clipped_to_the_viewport() {
        let (mut x0, mut x1, mut u0, mut u1) = (-10.0, 30.0, 0.0, 1.0);
        assert_eq!(
            clip_1d(&mut x0, &mut x1, &mut u0, &mut u1, 0.0, 100.0, 40.0),
            -1
        );
        assert_eq!((x0, u0, x1, u1), (0.0, 0.25, 30.0, 1.0));
        let (mut x0, mut x1, mut u0, mut u1) = (10.0, 30.0, 0.0, 1.0);
        assert_eq!(
            clip_1d(&mut x0, &mut x1, &mut u0, &mut u1, 0.0, 100.0, 20.0),
            1
        );
        let (mut x0, mut x1, mut u0, mut u1) = (110.0, 130.0, 0.0, 1.0);
        assert_eq!(
            clip_1d(&mut x0, &mut x1, &mut u0, &mut u1, 0.0, 100.0, 20.0),
            0
        );
    }
}
