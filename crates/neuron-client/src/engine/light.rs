//! An engine light (`FEngineLight`, `engine_light.cpp`): a light source
//! read from a `[LightSource]` section (`EngineLightReadValue`), its reach
//! test (`EngineLightAffectsPoint`) and what it gives a point it lights
//! (`EngineLightApplyNearby`: the direction toward the point for a dynamic
//! light, the colour through its curves, an ambient light's share of the
//! ambient). The pipeline light it stands for is its `D3DLIGHT8`
//! ([`EngineLight::light_data`]).
//!
//! The pipeline lights in view space (`GetPipelineState(7)`, the
//! `VIEWSPACE_LIGHTS` property, 1 on the reference's device and the
//! port's), so a light is taken into the camera's view before the device
//! gets it ([`camera_rewrite`], `SoftCameraRewriteLight`, which the frame
//! runs on every light it sets).
//!
//! Arithmetic follows the reference's x87 code (decision T11).

use std::sync::Arc;

use neuron_core::graph::{Graph, GraphLibrary, GraphRange};
use neuron_core::ini::{string_index, value_num};
use neuron_core::math::{Transform, Vector, rotate, transform_xform};
use neuron_core::num::trunc_to_i32;

use crate::render::ff::lights::LightData;

/// `Flags` bit 1: a dynamic light (a curve was set).
const FLAG_DYNAMIC: u8 = 2;
/// `Flags` bit 3: enabled (registered and lit).
const FLAG_ENABLED: u8 = 8;
/// `Flags` bit 5: its `D3DLIGHT8` was set whole (a scene script's light).
const FLAG_HAS_D3D: u8 = 0x20;

/// The light kinds (`Type`).
pub const LIGHT_POINT: i32 = 1;
/// `CONE`.
pub const LIGHT_CONE: i32 = 2;
/// `DIRECTIONAL`.
pub const LIGHT_DIRECTIONAL: i32 = 3;
/// `AMBIENT`.
pub const LIGHT_AMBIENT: i32 = -2;

/// `D3DLIGHT8`'s fields.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct D3dLight {
    /// `Type`.
    pub kind: u32,
    /// `Diffuse`.
    pub diffuse: [f32; 4],
    /// `Specular`.
    pub specular: [f32; 4],
    /// `Ambient`.
    pub ambient: [f32; 4],
    /// `Position` (Z negated from the light's own).
    pub position: [f32; 3],
    /// `Direction` (Z negated).
    pub direction: [f32; 3],
    /// `Range`.
    pub range: f32,
    /// `Falloff`.
    pub falloff: f32,
    /// `Attenuation0..2`.
    pub attenuation: [f32; 3],
    /// `Theta`.
    pub theta: f32,
    /// `Phi`.
    pub phi: f32,
}

impl D3dLight {
    /// The 26 words in memory order.
    #[must_use]
    pub fn to_data(&self) -> LightData {
        let mut words = [0u32; 26];
        words[0] = self.kind;
        let (range_falloff, theta_phi) = ([self.range, self.falloff], [self.theta, self.phi]);
        let floats = self
            .diffuse
            .iter()
            .chain(&self.specular)
            .chain(&self.ambient)
            .chain(&self.position)
            .chain(&self.direction)
            .chain(&range_falloff)
            .chain(&self.attenuation)
            .chain(&theta_phi);
        for (slot, value) in words[1..].iter_mut().zip(floats) {
            *slot = value.to_bits();
        }
        LightData(words)
    }
}

/// `FEngineLight`.
#[derive(Clone, Debug, PartialEq)]
pub struct EngineLight {
    /// `D3d`: the pipeline light.
    pub d3d: D3dLight,
    /// `Orient`: a 3x3 frame whose third column is the light's backward
    /// axis.
    pub orient: [f32; 9],
    /// `Position`.
    pub position: [f32; 3],
    /// `Color`.
    pub color: [f32; 3],
    /// `Type`: 1, 2, 3 or -2; -1 for anything else.
    pub kind: i32,
    /// `Flags`.
    pub flags: u8,
    /// `AmbientCurve`.
    pub ambient_curve: Option<Arc<Graph>>,
    /// `ZoneCurve` (`atten_curve`).
    pub zone_curve: Option<Arc<Graph>>,
    /// `ColorCurve`.
    pub color_curve: Option<Arc<Graph>>,
    /// `ColorCurvePeriod`.
    pub color_curve_period: f32,
    /// The reference's error messages, in order.
    pub reports: Vec<String>,
}

/// What a light gives a point ([`EngineLight::apply_nearby`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NearbyLight {
    /// It lights the point (`bLit`): the registered list takes it.
    pub lit: bool,
    /// The pipeline light as the pass left it.
    pub data: LightData,
}

impl EngineLight {
    /// `FEngineLight::FEngineLight(type)`: an identity frame, white, the
    /// pipeline light zeroed but for its linear attenuation 1 (its type is
    /// written before the clear, so it reads 0).
    #[must_use]
    pub fn new(kind: i32) -> Self {
        Self {
            d3d: D3dLight {
                attenuation: [0.0, 1.0, 0.0],
                ..D3dLight::default()
            },
            orient: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
            position: [0.0; 3],
            color: [1.0; 3],
            kind: store_kind(kind),
            flags: 0,
            ambient_curve: None,
            zone_curve: None,
            color_curve: None,
            color_curve_period: 0.0,
            reports: Vec::new(),
        }
    }

    /// The pipeline light.
    #[must_use]
    pub fn light_data(&self) -> LightData {
        self.d3d.to_data()
    }

    /// Whether the light is enabled (`Flags` bit 3).
    #[must_use]
    pub fn enabled(&self) -> bool {
        self.flags & FLAG_ENABLED != 0
    }

    /// `EngineLightRegister` (`Enable`): registered and enabled.
    pub fn enable(&mut self) {
        self.flags |= 4 | FLAG_ENABLED;
    }

    /// `EngineLightUnregister` (`Disable`): not enabled, and out of the
    /// pipeline's linked lights.
    pub fn disable(&mut self) {
        self.flags &= !(FLAG_ENABLED | 0x10);
    }

    /// `EngineLightSetType(type, bit0)`.
    pub fn set_type(&mut self, kind: i32, bit0: bool) {
        self.flags = (self.flags & 0xfe) | u8::from(bit0);
        self.kind = store_kind(kind);
        if matches!(kind, 1..=3) {
            self.d3d.kind = kind.cast_unsigned();
        }
    }

    /// `EngineLightSetColorBytesAlt(rgb)` (`SetColorFromBytes`): the
    /// colour mirror and the diffuse each byte times 1/255, the diffuse's
    /// alpha 1.
    pub fn set_color_bytes(&mut self, rgb: [u8; 3]) {
        let color = unpack_color(rgb);
        self.color = color;
        self.d3d.diffuse = [color[0], color[1], color[2], 1.0];
    }

    /// `EngineLightSetConeAngle(degrees)`: the falloff 1, the outer angle
    /// the full angle in radians (`kPi / 180` folded to a `float`), the
    /// inner half of it.
    pub fn set_cone_angle(&mut self, degrees: f32) {
        let per_degree = std::f32::consts::PI / 180.0;
        self.d3d.falloff = 1.0;
        self.d3d.phi = narrow(f64::from(degrees) * f64::from(per_degree));
        self.d3d.theta = narrow(f64::from(self.d3d.phi) * 0.5);
    }

    /// `EngineLightSetRadius(r)`: the range `r`, the attenuation
    /// `(1, 0, 16 / r²)`.
    pub fn set_radius(&mut self, radius: f32) {
        self.d3d.range = radius;
        let square = f64::from(radius) * f64::from(radius);
        self.d3d.attenuation = [1.0, 0.0, narrow(16.0 / square)];
    }

    /// `EngineLightSetPosition(pos)`: the position, and the pipeline's
    /// (Z negated) unless the light is directional.
    pub fn set_position(&mut self, pos: [f32; 3]) {
        self.position = pos;
        if self.kind != LIGHT_DIRECTIONAL {
            self.d3d.position = [pos[0], pos[1], -pos[2]];
        }
    }

    /// `EngineLightSetOrientation(orient)`: the frame, and unless the light
    /// is a point light the pipeline's direction (Z negated) from it
    /// (`EngineLightComputeDirection` without a point).
    pub fn set_orientation(&mut self, orient: [f32; 9]) {
        self.orient = orient;
        if self.kind != LIGHT_POINT {
            let (dir, _) = self.compute_direction(None);
            self.d3d.direction = [dir[0], dir[1], -dir[2]];
        }
    }

    /// `EngineLightSetDirection(dir)`: unless the light is a point light
    /// the pipeline's direction (Z negated); every light's frame takes the
    /// negated direction as its third column.
    pub fn set_direction(&mut self, dir: [f32; 3]) {
        if self.kind != LIGHT_POINT {
            self.d3d.direction = [dir[0], dir[1], -dir[2]];
        }
        self.orient[2] = -dir[0];
        self.orient[5] = -dir[1];
        self.orient[8] = -dir[2];
    }

    /// `EngineLightSetTransform(orient, pos)`: the position, then the
    /// orientation.
    pub fn set_transform(&mut self, orient: [f32; 9], pos: [f32; 3]) {
        self.set_position(pos);
        self.set_orientation(orient);
    }

    /// `EngineLightReadValue(name, value)`: one value of a `[LightSource]`
    /// section; false for a key it does not know. Number lists are read
    /// last field first, as the reference reads them.
    pub fn read_value(&mut self, name: &[u8], value: &[u8], graphs: &mut GraphLibrary) -> bool {
        let num = |i| narrow(value_num(value, i));
        if name.eq_ignore_ascii_case(b"pos") {
            let pos = [num(0), num(1), num(2)];
            self.position = pos;
            if self.kind != LIGHT_DIRECTIONAL {
                self.d3d.position = [pos[0], pos[1], -pos[2]];
            }
        } else if name.eq_ignore_ascii_case(b"range") {
            self.d3d.range = num(0);
        } else if name.eq_ignore_ascii_case(b"color") {
            let rgb = unpack_color(pack_color([num(0), num(1), num(2)]));
            self.color = rgb;
            self.d3d.diffuse = [rgb[0], rgb[1], rgb[2], 1.0];
        } else if name.eq_ignore_ascii_case(b"type") {
            let kind = self.parse_type(value);
            self.set_type(kind, false);
        } else if name.eq_ignore_ascii_case(b"attenuation") {
            self.d3d.attenuation = [num(0), num(1), num(2)];
        } else if name.eq_ignore_ascii_case(b"direction") {
            let d = [num(0), num(1), num(2)];
            let length = (f64::from(d[0]) * f64::from(d[0])
                + f64::from(d[1]) * f64::from(d[1])
                + f64::from(d[2]) * f64::from(d[2]))
            .sqrt();
            let inv = 1.0 / length;
            let dir = d.map(|c| narrow(f64::from(c) * inv));
            if self.kind != LIGHT_POINT {
                self.d3d.direction = [dir[0], dir[1], -dir[2]];
            }
            self.set_backward(dir);
        } else if name.eq_ignore_ascii_case(b"ambient_curve") {
            self.ambient_curve = None;
            match graphs.find(value) {
                Some(g) => {
                    self.ambient_curve = Some(g);
                    self.flags |= FLAG_DYNAMIC;
                }
                None => self.unknown_graph(value),
            }
        } else if name.eq_ignore_ascii_case(b"atten_curve") {
            let type_name = string_index(value, 1);
            if !type_name.is_empty() {
                let kind = self.parse_type(type_name);
                self.set_type(kind, false);
            }
            self.set_atten_curve(string_index(value, 0), graphs);
        } else if name.eq_ignore_ascii_case(b"color_curve") {
            let mut curve = string_index(value, 0).to_vec();
            curve.truncate(0x7f);
            let period = num(1);
            self.color_curve = None;
            match graphs.find(&curve) {
                Some(g) => {
                    self.color_curve = Some(g);
                    self.color_curve_period = period;
                    self.flags |= FLAG_DYNAMIC;
                }
                None => self.unknown_graph(&curve),
            }
        } else {
            return false;
        }
        true
    }

    /// `EngineLightSetAttenCurve`: an ambient light takes the graph as its
    /// ambient curve, any other as its zone curve.
    fn set_atten_curve(&mut self, name: &[u8], graphs: &mut GraphLibrary) {
        if self.kind == LIGHT_AMBIENT {
            self.ambient_curve = None;
            match graphs.find(name) {
                Some(g) => {
                    self.ambient_curve = Some(g);
                    self.flags |= FLAG_DYNAMIC;
                }
                None => self.unknown_graph(name),
            }
            return;
        }
        self.zone_curve = None;
        let Some(graph) = graphs.find(name) else {
            self.unknown_graph(name);
            return;
        };
        if !matches!(self.kind, 1..=3) {
            self.reports.push(format!(
                "Client\\cmn\\EngineLight.cpp(864) : *** ERROR: Invalid dynamic light type ({})",
                String::from_utf8_lossy(name)
            ));
        }
        self.zone_curve = Some(graph);
        self.flags |= FLAG_DYNAMIC;
    }

    fn unknown_graph(&mut self, name: &[u8]) {
        self.reports.push(format!(
            "Error: unknown graph name: {}",
            String::from_utf8_lossy(name)
        ));
    }

    /// `EngineLightParseType`.
    fn parse_type(&mut self, text: &[u8]) -> i32 {
        if text.eq_ignore_ascii_case(b"AMBIENT") {
            LIGHT_AMBIENT
        } else if text.eq_ignore_ascii_case(b"POINT") {
            LIGHT_POINT
        } else if text.eq_ignore_ascii_case(b"CONE") {
            LIGHT_CONE
        } else if text.eq_ignore_ascii_case(b"DIRECTIONAL") {
            LIGHT_DIRECTIONAL
        } else {
            self.reports.push(format!(
                "Client\\cmn\\EngineLight.cpp(748) : *** ERROR: invalid [LightSource] type = '{}'",
                String::from_utf8_lossy(text)
            ));
            -1
        }
    }

    /// The frame's third column set to the negated direction.
    fn set_backward(&mut self, dir: [f32; 3]) {
        self.orient[2] = -dir[0];
        self.orient[5] = -dir[1];
        self.orient[8] = -dir[2];
    }

    /// `EngineLightAffectsPoint(point, extra radius)`: enabled, and a plain
    /// directional light, or the point within the light's range plus the
    /// extra radius.
    #[must_use]
    pub fn affects_point(&self, point: [f32; 3], extra_radius: f32) -> bool {
        if !self.enabled() {
            return false;
        }
        if self.kind == LIGHT_DIRECTIONAL && self.flags & FLAG_DYNAMIC == 0 {
            return true;
        }
        let dx = f64::from(point[0]) - f64::from(self.position[0]);
        let dy = f64::from(point[1]) - f64::from(self.position[1]);
        let dz = f64::from(point[2]) - f64::from(self.position[2]);
        let reach = f64::from(self.d3d.range) + f64::from(extra_radius);
        reach * reach > (dx * dx + dz * dz) + dy * dy
    }

    /// `EngineLightComputeDirection(point, &dist)`: toward the point for a
    /// point light or a dynamic cone or directional light, else the frame's
    /// forward axis; the distance to the point.
    fn compute_direction(&self, point: Option<[f32; 3]>) -> ([f32; 3], Option<f32>) {
        let toward = self.kind == LIGHT_POINT
            || (self.flags & FLAG_DYNAMIC != 0
                && (self.kind == LIGHT_DIRECTIONAL || self.kind == LIGHT_CONE));
        let mut dist = None;
        if let Some(p) = point {
            let dx = f64::from(p[0]) - f64::from(self.position[0]);
            let dy = narrow(f64::from(p[1]) - f64::from(self.position[1]));
            let dz = f64::from(p[2]) - f64::from(self.position[2]);
            let len = ((dz * dz + dx * dx) + f64::from(dy) * f64::from(dy)).sqrt();
            dist = Some(narrow(len));
            if toward {
                let inv = 1.0 / len;
                return (
                    [
                        narrow(dx * inv),
                        narrow(f64::from(dy) * inv),
                        narrow(dz * inv),
                    ],
                    dist,
                );
            }
        }
        ([-self.orient[2], -self.orient[5], -self.orient[8]], dist)
    }

    /// `EngineLightSample(point, &dir, &ambient, &color)`: for an enabled
    /// light, its direction toward the point ([`Self::compute_direction`])
    /// and its effective colour at the point's distance; an ambient light
    /// also adds its colour, scaled by its ambient curve, to `ambient`.
    /// `None` for a disabled light, whose outputs the reference leaves as
    /// they were.
    #[must_use]
    pub fn sample(
        &self,
        point: [f32; 3],
        ambient: &mut [f32; 3],
        now: f32,
    ) -> Option<([f32; 3], [f32; 3])> {
        if !self.enabled() {
            return None;
        }
        let (dir, dist) = self.compute_direction(Some(point));
        let dist = dist.unwrap_or(-1.0);
        let (color, _) = self.effective_color(dist, now);
        if self.kind == LIGHT_AMBIENT {
            let scale = self.ambient_curve.as_ref().map_or(1.0, |curve| {
                let reach = GraphRange {
                    clamp: true,
                    min: 0.0,
                    max: self.d3d.range,
                };
                curve.evaluate(dist, Some(&reach))
            });
            for (a, c) in ambient.iter_mut().zip(color) {
                *a = narrow(f64::from(narrow(scale * f64::from(c))) + f64::from(*a));
            }
        }
        Some((dir, color))
    }

    /// `EngineLightGetEffectiveColor(dist)`: the colour tinted by the colour
    /// curve at `now` (the client's elapsed time) and scaled by the zone
    /// curve at `dist`; whether a curve changed it.
    fn effective_color(&self, dist: f32, now: f32) -> ([f32; 3], bool) {
        const INV_255: f64 = 1.0 / 255.0;
        let mut out = self.color;
        let mut modified = false;
        if let Some(curve) = &self.color_curve {
            let period = GraphRange {
                clamp: false,
                min: 0.0,
                max: self.color_curve_period,
            };
            let packed = curve.evaluate_color(now, Some(&period));
            for (c, shift) in out.iter_mut().zip([16, 8, 0]) {
                *c = narrow(f64::from((packed >> shift) & 0xff) * INV_255 * f64::from(*c));
            }
            modified = true;
        }
        if let Some(curve) = &self.zone_curve {
            let reach = GraphRange {
                clamp: true,
                min: 0.0,
                max: self.d3d.range,
            };
            let scale = curve.evaluate(dist, Some(&reach));
            for c in &mut out {
                *c = narrow(scale * f64::from(*c));
            }
            modified = true;
        }
        (out, modified)
    }

    /// `EngineLightApplyNearby(camera, point, &ambient)`: the light made
    /// ready to light the point. A dynamic directional or cone light turns
    /// toward it; a curve-changed colour becomes the diffuse; an ambient
    /// light adds its colour (scaled by its ambient curve) to `ambient`. It
    /// lights the point when its colour sums to at least 1/255 (a light
    /// set whole always does); a disabled light never does.
    pub fn apply_nearby(
        &mut self,
        point: [f32; 3],
        ambient: &mut [f32; 3],
        now: f32,
    ) -> NearbyLight {
        let mut lit = false;
        if self.enabled() {
            if self.flags & FLAG_HAS_D3D != 0 {
                lit = true;
            } else {
                let (dir, dist) = self.compute_direction(Some(point));
                let dist = dist.unwrap_or(-1.0);
                if self.flags & FLAG_DYNAMIC != 0
                    && (self.kind == LIGHT_DIRECTIONAL || self.kind == LIGHT_CONE)
                {
                    self.d3d.direction = [dir[0], dir[1], -dir[2]];
                    self.set_backward(dir);
                }
                let (color, modified) = self.effective_color(dist, now);
                if modified {
                    self.d3d.diffuse = [color[0], color[1], color[2], 1.0];
                }
                if self.kind == LIGHT_AMBIENT {
                    let scale = self.ambient_curve.as_ref().map_or(1.0, |curve| {
                        let reach = GraphRange {
                            clamp: true,
                            min: 0.0,
                            max: self.d3d.range,
                        };
                        narrow(curve.evaluate(dist, Some(&reach)))
                    });
                    for (a, c) in ambient.iter_mut().zip(color) {
                        *a = narrow(
                            f64::from(*a) + f64::from(narrow(f64::from(c) * f64::from(scale))),
                        );
                    }
                }
                let sum = (f64::from(color[2]) + f64::from(color[1])) + f64::from(color[0]);
                lit = sum >= f64::from(1.0f32 / 255.0);
            }
        }
        NearbyLight {
            lit,
            data: self.light_data(),
        }
    }
}

/// The lights a model is drawn with (what `StarSysApplyObjectLighting`
/// leaves on the pipeline for one object): the `AMBIENT` render state and
/// the registered list's lights in link order, each its pipeline key and
/// light.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ModelLighting {
    /// The packed `AMBIENT`.
    pub ambient: u32,
    /// The lights linked into the registered list.
    pub lights: Vec<(u64, LightData)>,
    /// The nebula's fog over the object (`FogApplyColorAndRange`); `None`
    /// draws without fog (`Win3DDisable(fog)`).
    pub fog: Option<ModelFog>,
    /// `EngineLightApplyList` with the `LIGHTING` option off, which turns
    /// the `LIGHTING` state off as well (nothing turns it on again but the
    /// draws that set it themselves). `StarSysApplyObjectLighting` never
    /// does.
    pub unlit: bool,
}

/// `FogApplyColorAndRange(rgb, start, end)` on a device without W-fog
/// (ability 0xd 0): linear vertex fog (`FOGTABLEMODE` 0, `FOGVERTEXMODE` 3)
/// of the packed colour from `start` to `end`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ModelFog {
    /// `FOGCOLOR`: `0xff` then the colour's bytes.
    pub color: u32,
    /// `FOGSTART`.
    pub start: f32,
    /// `FOGEND`.
    pub end: f32,
}

/// `StoreType`: 1, 2, 3 and -2 kept, anything else -1.
fn store_kind(kind: i32) -> i32 {
    match kind {
        1..=3 | LIGHT_AMBIENT => kind,
        _ => -1,
    }
}

/// A store to a `float`.
#[allow(clippy::cast_possible_truncation)]
fn narrow(value: f64) -> f32 {
    value as f32
}

/// `EngineLightPackColorBytes`: each channel truncated and clamped to a
/// byte.
fn pack_color(rgb: [f32; 3]) -> [u8; 3] {
    rgb.map(|c| u8::try_from(trunc_to_i32(f64::from(c)).clamp(0, 0xff)).unwrap_or(0))
}

/// `EngineLightUnpackColorBytes`: each byte times 1/255.
fn unpack_color(bytes: [u8; 3]) -> [f32; 3] {
    bytes.map(|b| narrow(f64::from(b) * f64::from(1.0f32 / 255.0)))
}

/// `EngineLightApplyList`'s ambient: the `AMBIENT` render state's bytes as
/// fractions.
#[must_use]
pub fn ambient_fractions(packed: u32) -> [f32; 3] {
    [16, 8, 0].map(|shift| narrow(f64::from((packed >> shift) & 0xff) * f64::from(1.0f32 / 255.0)))
}

/// `EngineLightApplyList`'s ambient back: each fraction times 255,
/// truncated, clamped and packed with an opaque alpha.
#[must_use]
pub fn pack_ambient(ambient: [f32; 3]) -> u32 {
    let [r, g, b] = ambient.map(|c| {
        trunc_to_i32(f64::from(c) * 255.0)
            .clamp(0, 0xff)
            .cast_unsigned()
    });
    ((r | 0xffff_ff00) << 8 | g) << 8 | b
}

/// `EngineLightSetAmbientRgbBytes`: the packed `AMBIENT` of three bytes.
#[must_use]
pub fn ambient_bytes(rgb: [u8; 3]) -> u32 {
    ((u32::from(rgb[0]) | 0xffff_ff00) << 8 | u32::from(rgb[1])) << 8 | u32::from(rgb[2])
}

/// `SoftCameraRewriteLight`: the pipeline light taken into the camera's
/// `view`. A light other than a directional one has its position
/// transformed (`TransformXform`), one other than a point light its
/// direction rotated (`Rotate`), each read in world space (the light's
/// own, Z negated back) and stored with Z negated.
///
/// The reference rotates the direction `EngineLightComputeDirection` gives,
/// which is the one the pipeline light holds for every light that has one
/// (a `direction` key or a dynamic direction; every directional light of
/// the original data has one).
#[must_use]
pub fn camera_rewrite(data: LightData, view: &Transform) -> LightData {
    let mut words = data.0;
    let kind = words[0];
    let mut store = |at: usize, v: Vector| {
        words[at] = v.x.to_bits();
        words[at + 1] = v.y.to_bits();
        words[at + 2] = (-v.z).to_bits();
    };
    if kind != 3 {
        let [x, y, z] = data.position();
        store(13, transform_xform(view, Vector::new(x, y, -z)));
    }
    if kind != 1 {
        let [x, y, z] = data.direction();
        store(16, rotate(view, Vector::new(x, y, -z)));
    }
    LightData(words)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn graphs() -> GraphLibrary {
        let mut lib = GraphLibrary::default();
        lib.load(
            b"igraph.ini",
            b"[IGraph]\nnickname = DYNAMIC_DIRECTION\ntype = FLOAT\npoint = 0, 1\npoint = 5, 0\n"
                .to_vec(),
        );
        lib
    }

    fn read(light: &mut EngineLight, lines: &[(&str, &str)], lib: &mut GraphLibrary) {
        for (k, v) in lines {
            assert!(light.read_value(k.as_bytes(), v.as_bytes(), lib), "{k}");
        }
        light.enable();
    }

    #[test]
    fn a_point_light_reads_its_section() {
        let mut lib = graphs();
        let mut light = EngineLight::new(-1);
        read(
            &mut light,
            &[
                ("pos", "-33520, 0, -30946"),
                ("color", "184, 194, 218"),
                ("range", "8000"),
                ("type", "POINT"),
                ("attenuation", "1, 0, 2.49999999e-07"),
            ],
            &mut lib,
        );
        assert_eq!(light.kind, LIGHT_POINT);
        assert_eq!(light.d3d.kind, 1);
        assert_eq!(light.d3d.position, [-33520.0, 0.0, 30946.0], "Z negated");
        assert!((light.color[0] - 184.0 / 255.0).abs() < 1e-6);
        assert!(!light.read_value(b"nickname", b"x", &mut lib));
        // Within 8000 plus the extra radius only.
        assert!(light.affects_point([-33520.0, 0.0, -25000.0], 100.0));
        assert!(!light.affects_point([0.0, 0.0, 0.0], 100.0));
        let mut ambient = [0.0; 3];
        let near = light.apply_nearby([-33520.0, 0.0, -30000.0], &mut ambient, 0.0);
        assert!(near.lit);
        assert_eq!(ambient, [0.0; 3]);
    }

    #[test]
    fn a_dynamic_directional_light_turns_toward_the_point() {
        let mut lib = graphs();
        let mut light = EngineLight::new(-1);
        read(
            &mut light,
            &[
                ("pos", "0, 0, 0"),
                ("color", "255, 255, 255"),
                ("range", "100"),
                ("type", "DIRECTIONAL"),
                ("atten_curve", "DYNAMIC_DIRECTION"),
            ],
            &mut lib,
        );
        assert!(light.zone_curve.is_some());
        // Dynamic: no longer lights everything.
        assert!(!light.affects_point([0.0, 0.0, 500.0], 1.0));
        let mut ambient = [0.0; 3];
        let near = light.apply_nearby([0.0, 0.0, 50.0], &mut ambient, 0.0);
        // Toward +Z, stored with Z negated; at half range the curve gives 0.5.
        assert_eq!(light.d3d.direction, [0.0, 0.0, -1.0]);
        assert!((light.d3d.diffuse[0] - 0.5).abs() < 1e-3);
        assert!(near.lit);
        // At the range's end the colour is (almost) gone: unlit.
        let far = light.apply_nearby([0.0, 0.0, 100.0], &mut ambient, 0.0);
        assert!(!far.lit);
    }

    /// `EngineLightSample` (D1724's billboards): an enabled dynamic
    /// directional light gives its direction toward the point and its
    /// colour by the zone curve at the point's distance, without changing
    /// the light; a disabled one gives nothing.
    #[test]
    fn a_sample_gives_the_direction_and_colour_at_the_point() {
        let mut lib = graphs();
        let mut light = EngineLight::new(-1);
        read(
            &mut light,
            &[
                ("pos", "0, 0, 0"),
                ("color", "255, 255, 255"),
                ("range", "100"),
                ("type", "DIRECTIONAL"),
                ("atten_curve", "DYNAMIC_DIRECTION"),
            ],
            &mut lib,
        );
        let mut ambient = [0.0; 3];
        let read_flags = light.flags;
        light.flags &= !FLAG_ENABLED;
        assert_eq!(
            light.sample([0.0, 0.0, 50.0], &mut ambient, 0.0),
            None,
            "not enabled"
        );
        light.flags = read_flags;
        let (dir, color) = light
            .sample([0.0, 0.0, 50.0], &mut ambient, 0.0)
            .expect("enabled");
        assert_eq!(dir, [0.0, 0.0, 1.0]);
        assert!((color[0] - 0.5).abs() < 1e-3, "{color:?}");
        assert_eq!(ambient, [0.0; 3], "not an ambient light");
    }

    #[test]
    fn in_view_space_the_lights_turn_with_the_camera() {
        let mut lib = graphs();
        // A camera at (10, 0, 0) looking down world -X: its view maps
        // world +Z to view +X and world -X to view +Z.
        let world = neuron_core::math::Matrix::from_rows([
            [0.0, 0.0, -1.0],
            [0.0, 1.0, 0.0],
            [1.0, 0.0, 0.0],
        ]);
        let view = Transform::new(world.transpose(), Vector::ZERO);
        let view = Transform::new(view.rotation, rotate(&view, Vector::new(-10.0, 0.0, 0.0)));
        let mut light = EngineLight::new(-1);
        read(
            &mut light,
            &[
                ("pos", "0, 0, 0"),
                ("color", "255, 255, 255"),
                ("range", "100"),
                ("type", "DIRECTIONAL"),
                ("atten_curve", "DYNAMIC_DIRECTION"),
            ],
            &mut lib,
        );
        let mut ambient = [0.0; 3];
        let near = light.apply_nearby([0.0, 0.0, 50.0], &mut ambient, 0.0);
        let lit = camera_rewrite(near.data, &view);
        // Toward world +Z: view +X, Z negated (0 here). A directional
        // light keeps its position.
        let d = lit.direction();
        assert!(
            (d[0] - 1.0).abs() < 1e-6 && d[1].abs() < 1e-6 && d[2].abs() < 1e-6,
            "{d:?}"
        );
        assert_eq!(lit.position(), near.data.position());

        let mut point = EngineLight::new(-1);
        read(
            &mut point,
            &[("pos", "0, 0, 0"), ("range", "100"), ("type", "POINT")],
            &mut lib,
        );
        let near = point.apply_nearby([0.0, 0.0, 5.0], &mut ambient, 0.0);
        let lit = camera_rewrite(near.data, &view);
        // The world origin is 10 ahead of the camera (view (0, 0, 10)),
        // stored as (0, 0, -10); a point light keeps its direction.
        let p = lit.position();
        assert!(
            p[0].abs() < 1e-5 && p[1].abs() < 1e-5 && (p[2] + 10.0).abs() < 1e-5,
            "{p:?}"
        );
        assert_eq!(lit.direction(), near.data.direction());
    }

    #[test]
    fn the_ambient_round_trips_through_its_bytes() {
        let packed = ambient_bytes([30, 50, 80]);
        assert_eq!(packed, 0xff1e_3250);
        assert_eq!(pack_ambient(ambient_fractions(packed)), packed);
    }
}
