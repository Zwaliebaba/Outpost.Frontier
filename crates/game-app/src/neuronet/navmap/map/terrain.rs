//! The terrain patches (D1170): `BuildTerrainPatches` and
//! `DrawTerrainPatches` (`nn_navmap_draw.cpp:2089`). Each map zone with a
//! terrain property (`0x3ffc0`) that the player has visited becomes a fan
//! of 32 triangles round its centre, its outline jittered by its own
//! position, textured with the terrain shape its first property bit names
//! (asteroids, debris, dust, mines, badlands, ice, lava, veilborn rock),
//! white, or a nebula's brightened fog colour, or black for an exclusion
//! zone. Zones in a row with the same shape form one patch, drawn with one
//! texture. The fans are rebuilt when the view changes, and otherwise once
//! a second when the count of visited terrain zones changed.

use neuron_client::ui::immediate::{capability, primitive};
use neuron_client::ui::tree::{DrawHost, Ui};
use neuron_core::math::{Transform, Vector, transform_xform};
use neuron_core::num::trunc_to_i32;

use super::MapState;
use super::lanes::{
    BLEND_INV_SRC_ALPHA, BLEND_SRC_ALPHA, BandVertex, RS_COLOR_VERTEX, RS_DIFFUSE_SOURCE,
    RS_LIGHTING, ZONE_DEPTH,
};
use super::shading::ShadeInput;
use game_sim::data::zone::ZoneShape;

/// `kNavMapTerrainShapeNames`: the terrain textures of `NavMapTextures.ini`.
pub(super) const SHAPE_NAMES: [&[u8]; 9] = [
    b"asteroidtest",
    b"nav_terrain_debris",
    b"dustcloud",
    b"nav_terrain_mines",
    b"nav_terrain_badlands",
    b"nav_terrain_ice",
    b"nav_terrain_lava",
    b"nav_terrain_veilbornast",
    b"nav_terrain_ice",
];
/// The zone properties that make terrain.
const TERRAIN_PROPS: u32 = 0x3_ffc0;
/// `kNavMapStep32`: a thirty-second of a turn.
const STEP32: f32 = 0.196_349_55;
/// `kNavMapTerrainUvScale`: the texture's scale per zoom.
const UV_SCALE: f32 = 0.09;
/// `kNavMapTerrainAlphaSpan`, `kNavMapTerrainAlphaBase`.
const ALPHA_SPAN: f32 = 191.0;
const ALPHA_BASE: f32 = 64.0;
/// `kNavMapZoneColourBoost`.
const COLOUR_BOOST: f32 = 1.5;
/// The buffers' sizes: 0x9000 bytes of 0x18-byte vertices, 0x2400 bytes
/// of indices, 16 patches.
const MAX_VERTICES: usize = 0x9000 / 0x18;
const MAX_INDICES: usize = 0x2400 / 2;
const MAX_PATCHES: usize = 16;

/// One patch: its terrain shape and its run of indices.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::neuronet::navmap) struct Patch {
    pub shape: usize,
    pub first_index: usize,
    pub index_count: usize,
}

/// `BuildTerrainPatches`' cache: the view it was built for, the recheck
/// timer, the visited terrain zones' count, the vertices, indices and
/// patches.
#[derive(Clone, Debug)]
pub(in crate::neuronet::navmap) struct TerrainCache {
    key: Option<([f32; 3], f32, u32)>,
    timer: f32,
    count: i32,
    pub vertices: Vec<BandVertex>,
    pub indices: Vec<u16>,
    pub patches: Vec<Patch>,
}

impl Default for TerrainCache {
    /// The constructor's values: the timer at 1, nothing counted.
    fn default() -> Self {
        Self {
            key: None,
            timer: 1.0,
            count: 0,
            vertices: Vec::new(),
            indices: Vec::new(),
            patches: Vec::new(),
        }
    }
}

/// `JitterTerrainPoint`: the point moved by bits of its whole x.
fn jitter(point: &mut [f32; 3]) {
    let whole = trunc_to_i32(f64::from(point[0]));
    let jitter_x = ((whole & 0xff) - 0x80) << 5;
    point[0] = (f64::from(jitter_x) + f64::from(point[0])) as f32;
    let jitter_y = ((whole >> 3) & 0x1fe0) - 0x1000;
    point[1] = (f64::from(jitter_y) + f64::from(point[1])) as f32;
}

/// The terrain shape of a zone's properties (the first bit that names
/// one), with a 0x8000 zone's colour; `None` when no bit names one.
fn terrain_shape(props: u32, fog: Vector) -> Option<(usize, [f32; 3])> {
    const BITS: [(u32, usize); 8] = [
        (0x40, 0),
        (0x80, 1),
        (0x100, 5),
        (0x200, 6),
        (0x400, 7),
        (0x800, 8),
        (0x1000, 3),
        (0x2000, 4),
    ];
    if let Some(&(_, shape)) = BITS.iter().find(|(bit, _)| props & bit != 0) {
        return Some((shape, [0.0; 3]));
    }
    (props & 0x8000 != 0).then(|| {
        let boost = |v: f32| {
            let c = (f64::from(v) * f64::from(COLOUR_BOOST)) as f32;
            if c > 1.0 { 1.0 } else { c }
        };
        (2, [boost(fog.x), boost(fog.y), boost(fog.z)])
    })
}

impl MapState {
    /// `BuildTerrainPatches`: false when the cached patches stand. `shown`
    /// says which of [`SHAPE_NAMES`] the shapes file has.
    pub(super) fn build_terrain_patches(
        &mut self,
        input: &ShadeInput,
        shown: [bool; 9],
        view_mode: i32,
        transition: bool,
    ) -> bool {
        let zones = &input.zones;
        let terrain = |i: usize| {
            zones.zones.get(i).filter(|z| {
                let visit = input.visits.get(i).copied().unwrap_or(0) | z.visit;
                z.property_flags & TERRAIN_PROPS != 0 && (input.show_all || visit & 1 != 0)
            })
        };
        let key = (self.pan_offset, self.zoom_scale, zones.system);
        if self.terrain.key == Some(key) {
            let sum = input.frame_time + f64::from(self.terrain.timer);
            self.terrain.timer = sum as f32;
            if sum < 1.0 {
                return false;
            }
            self.terrain.timer = (sum - 1.0) as f32;
            let count = self
                .map_zones
                .iter()
                .filter(|&&i| terrain(i).is_some())
                .count();
            let count = i32::try_from(count).unwrap_or(i32::MAX);
            if count == self.terrain.count {
                return false;
            }
            self.terrain.count = count;
        }
        self.terrain.key = Some(key);
        let frame = self.zone_frame();
        let scale = f64::from(self.system_scale);
        let mut vertices = std::mem::take(&mut self.terrain.vertices);
        let mut indices = std::mem::take(&mut self.terrain.indices);
        let mut patches = std::mem::take(&mut self.terrain.patches);
        vertices.clear();
        indices.clear();
        patches.clear();
        let mut previous = None;
        for &index in &self.map_zones {
            let Some(zone) = terrain(index) else {
                continue;
            };
            let props = zone.property_flags;
            let (shape, colour, no_jitter) = if props & 0x3_0000 != 0 {
                (2, [0.0; 3], true)
            } else if let Some((shape, colour)) = terrain_shape(props, zone.fog_color) {
                (shape, colour, false)
            } else {
                continue;
            };
            if !shown[shape] {
                continue;
            }
            let alpha = if transition {
                trunc_to_i32(
                    f64::from(ALPHA_SPAN) / f64::from(self.zoom_scale) + f64::from(ALPHA_BASE),
                )
            } else if view_mode == 2 {
                0x56
            } else {
                0xff
            };
            let xform = Transform::new(
                zone.orientation,
                Vector::new(
                    (f64::from(zone.pos.x) * scale) as f32,
                    0.0,
                    (f64::from(zone.pos.z) * scale) as f32,
                ),
            );
            let t = xform.translation;
            let mut points = [[0.0f32; 3]; 33];
            let mut angle = 0.0f32;
            match zone.shape {
                ZoneShape::Sphere => {
                    let r = f64::from((f64::from(zone.size.x) * scale) as f32);
                    for p in points.iter_mut().take(32) {
                        let x = (f64::from(angle).sin() * r) as f32;
                        let z = (f64::from(angle).cos() * r) as f32;
                        let w = transform_xform(&xform, Vector::new(x, 0.0, z));
                        *p = [w.x, w.y, w.z];
                        angle = (f64::from(angle) + f64::from(STEP32)) as f32;
                    }
                }
                ZoneShape::Ellipsoid => {
                    for p in points.iter_mut().take(32) {
                        let dir = Vector::new(
                            f64::from(angle).sin() as f32,
                            0.0,
                            f64::from(angle).cos() as f32,
                        );
                        let radius = zone.radius_along(dir) * scale;
                        let mid = (f64::from(dir.y) * radius) as f32;
                        let far = (f64::from(dir.z) * radius) as f32;
                        *p = [
                            (f64::from(dir.x) * radius + f64::from(t.x)) as f32,
                            (f64::from(mid) + f64::from(t.y)) as f32,
                            (f64::from(far) + f64::from(t.z)) as f32,
                        ];
                        angle = (f64::from(angle) + f64::from(STEP32)) as f32;
                    }
                }
                _ => continue,
            }
            // The reference writes past its buffers beyond 16 patches or
            // 46 zones; the port stops adding there.
            let new_patch = previous != Some(shape);
            if (new_patch && patches.len() >= MAX_PATCHES)
                || vertices.len() + 33 > MAX_VERTICES
                || indices.len() + 0x60 > MAX_INDICES
            {
                break;
            }
            if new_patch {
                patches.push(Patch {
                    shape,
                    first_index: indices.len(),
                    index_count: 0,
                });
                previous = Some(shape);
            }
            points[32] = [t.x, t.y, t.z];
            if !no_jitter {
                points.iter_mut().for_each(jitter);
            }
            let points = points.map(|p| self.project_to_frame(&frame, p));
            let alpha_byte = alpha.to_le_bytes()[0];
            let rgba = if shape == 2 {
                let byte = |c: f32| trunc_to_i32(f64::from(c) * 255.0).to_le_bytes()[0];
                [
                    byte(colour[0]),
                    byte(colour[1]),
                    byte(colour[2]),
                    alpha_byte,
                ]
            } else {
                [255, 255, 255, alpha_byte]
            };
            let uv_scale = 1.0 / (f64::from(self.zoom_scale) * f64::from(UV_SCALE));
            let centre = points[32];
            let base = u16::try_from(vertices.len()).unwrap_or(u16::MAX);
            vertices.extend(points[..32].iter().map(|&pos| BandVertex {
                pos,
                rgba,
                uv: [
                    ((f64::from(pos[0]) - f64::from(centre[0])) * uv_scale + 0.5) as f32,
                    ((f64::from(pos[1]) - f64::from(centre[1])) * uv_scale + 0.5) as f32,
                ],
            }));
            vertices.push(BandVertex {
                pos: centre,
                rgba,
                uv: [0.5, 0.5],
            });
            for fan in 0..32u16 {
                indices.extend([base + fan, base + (fan + 1) % 32, base + 32]);
            }
            if let Some(patch) = patches.last_mut() {
                patch.index_count += 0x60;
            }
        }
        self.terrain.vertices = vertices;
        self.terrain.indices = indices;
        self.terrain.patches = patches;
        true
    }

    /// `DrawTerrainPatches`: the patches at the zones' depth, depth test
    /// and culling off, blended by their alpha, each with its terrain
    /// texture modulated by the vertex colour.
    pub(super) fn draw_terrain_patches(
        &mut self,
        ui: &mut Ui,
        host: &mut dyn DrawHost,
        view_mode: i32,
        transition: bool,
    ) {
        let Some(input) = self.zone_shade.take() else {
            return;
        };
        self.ensure_shapes(ui, host);
        let shapes: [Option<neuron_client::ui::shape::TexShape>; 9] =
            SHAPE_NAMES.map(|name| self.shapes.as_ref().and_then(|db| db.find(name)).copied());
        let _ =
            self.build_terrain_patches(&input, shapes.map(|s| s.is_some()), view_mode, transition);
        self.zone_shade = Some(input);
        if self.terrain.vertices.is_empty() {
            return;
        }
        let textures: Vec<u32> = match host.shape_textures() {
            Some(lib) => shapes
                .iter()
                .map(|s| s.map_or(0, |s| s.gpu_handle(lib, 0)))
                .collect(),
            None => vec![0; SHAPE_NAMES.len()],
        };
        let Some(imm) = host.immediate() else {
            return;
        };
        imm.bind_modelview(&Transform::new(
            neuron_core::math::Matrix::IDENTITY,
            Vector::new(0.0, 0.0, ZONE_DEPTH),
        ));
        imm.disable(capability::LIGHTING);
        imm.disable(capability::DEPTH_TEST);
        imm.disable(capability::CULL_FACE);
        imm.enable(capability::BLEND);
        imm.set_blend_func(BLEND_SRC_ALPHA, BLEND_INV_SRC_ALPHA);
        imm.set_render_state(RS_COLOR_VERTEX, 1);
        imm.set_render_state(RS_DIFFUSE_SOURCE, 1);
        imm.set_render_state(RS_LIGHTING, 0);
        for patch in &self.terrain.patches {
            imm.bind_texture(textures.get(patch.shape).copied().unwrap_or(0));
            imm.enable(capability::TEXTURE_2D);
            imm.begin(primitive::TRIANGLES);
            let run = self
                .terrain
                .indices
                .iter()
                .skip(patch.first_index)
                .take(patch.index_count);
            for &i in run {
                if let Some(v) = self.terrain.vertices.get(usize::from(i)) {
                    imm.color4ubv(v.rgba);
                    imm.tex_coord(v.uv[0], v.uv[1]);
                    imm.vertex(v.pos[0], v.pos[1], v.pos[2]);
                }
            }
            imm.end();
        }
        imm.bind_texture(0);
        imm.disable(capability::TEXTURE_2D);
        imm.set_render_state(RS_COLOR_VERTEX, 0);
    }
}
