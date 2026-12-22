//! A planet's ring (`FTexturePanels`, `texture_panels.cpp`; D1730, P5.8):
//! the solar's `ring = <zone>, <file>` in the system file
//! (`FClientSolarGameobj::ReadIni`) loads the file's `[Exterior]` and
//! builds a flat, textured ring about the zone in eight pieces, which
//! `EnqueueTexturePanelPieces` queues with the objects and `DrawPiece`
//! draws as triangle strips.
//!
//! The file's `[Clouds]` are the dust inside the ring: a nebula's local
//! clouds ([`super::clouds`]) whose zone is the ring itself, updated each
//! frame by the camera's immersion in it and drawn outside every nebula
//! between the near models and the asteroid fields.
//!
//! The comparisons keep the reference's unordered cases (a NaN goes the
//! way its `TEST AH` branch sends it), hence the negated comparisons.
#![allow(clippy::neg_cmp_op_on_partial_ord)]

use game_sim::data::zone::Zone;
use game_sim::data::{DataSource, open_ini};
use neuron_client::engine::{ModelPass, PanelStrip, PanelVertex, StarShape};
use neuron_core::ini::IniReader;
use neuron_core::math::{Transform, Vector, inverse_transform, transform_xform};
use neuron_core::num::{trunc_to_i32, trunc_to_i32_via_i64};
use neuron_core::rng::CrtRand;

use super::clouds::{CloudsFrame, CloudsLimits, Immersion, NebulaClouds};
use super::nebula::Clouds;

fn e(v: f32) -> f64 {
    f64::from(v)
}

#[allow(clippy::cast_possible_truncation)]
fn r(v: f64) -> f32 {
    v as f32
}

/// The pieces a ring is cut into (`PieceCount`).
const PIECES: i32 = 8;

/// The float 2π as the reference's step reads it.
const TWO_PI: f64 = 6.283_185_482_025_146_5;

/// The float 1e-4 added to a piece's end before it is truncated.
const LAST_BIAS: f32 = 1e-4;

/// The lowest applied value of the `high_detail_textures` option that keeps
/// a ring's detail shape.
const HIGH_DETAIL: f32 = 0.4;

/// A ring's dust: full at half immersion, whole at 0.9, and a respawned
/// puff always asks for its immersion.
const DUST_LIMITS: CloudsLimits = CloudsLimits {
    full: 0.5,
    budget: 0.9,
    accept: 1.1,
};

/// Each `ring` line of the system file's `[Object]` sections, in order:
/// the object's nickname, the ring's zone and its file. A name the line
/// does not give is empty.
#[must_use]
pub fn system_rings(contents: &[u8], path: &[u8]) -> Vec<(Vec<u8>, Vec<u8>, Vec<u8>)> {
    let mut reader = IniReader::new();
    if !reader.open(path, contents.to_vec()) {
        return Vec::new();
    }
    let mut out = Vec::new();
    while reader.read_header() {
        if !reader.is_header(b"Object") {
            continue;
        }
        let (mut nickname, mut rings) = (Vec::new(), Vec::new());
        while reader.read_value() {
            if reader.is_value(b"nickname") {
                nickname = reader.value_string();
            } else if reader.is_value(b"ring") {
                rings.push((reader.value_string_at(0), reader.value_string_at(1)));
            }
        }
        out.extend(
            rings
                .into_iter()
                .map(|(zone, file)| (nickname.clone(), zone, file)),
        );
    }
    out
}

/// A ring's file as `Load` reads it, over its defaults.
#[derive(Clone, Debug, PartialEq)]
pub struct PlanetRingFile {
    /// The `[TexturePanels]` shape files.
    pub texture_panels: Vec<Vec<u8>>,
    /// `color` over 255.
    pub color: [f32; 3],
    /// `shape`.
    pub shape: Option<Vec<u8>>,
    /// `detail_shape`.
    pub detail_shape: Option<Vec<u8>>,
    /// `detail_tile`: how often the detail repeats across the ring, and
    /// along each second segment.
    pub detail_tile: (f32, i32),
    /// `opacity`.
    pub opacity: f32,
    /// `thickness_edge`, `inner_edge` and `outer_edge`, which nothing
    /// reads after the load.
    pub edges: [f32; 3],
    /// `num_segments`.
    pub segments: i32,
    /// `transition_dist`: the clouds' fade at the ring's surface.
    pub transition_dist: f32,
    /// The `[Clouds]` sections.
    pub clouds: Vec<Clouds>,
}

impl Default for PlanetRingFile {
    /// The constructor's values and those `Load` starts from.
    fn default() -> Self {
        PlanetRingFile {
            texture_panels: Vec::new(),
            color: [1.0; 3],
            shape: None,
            detail_shape: None,
            detail_tile: (10.0, 2),
            opacity: 1.0,
            edges: [0.1; 3],
            segments: 0x20,
            transition_dist: 150.0,
            clouds: Vec::new(),
        }
    }
}

impl PlanetRingFile {
    /// `Load`'s reading of `path`, relative to the data; the defaults when
    /// it does not open.
    #[must_use]
    pub fn load(source: &dyn DataSource, path: &[u8]) -> Self {
        let mut out = Self::default();
        if let Some(mut reader) = open_ini(source, path) {
            out.read(&mut reader);
        }
        out
    }

    fn read(&mut self, reader: &mut IniReader) {
        let float = |reader: &mut IniReader, i| r(reader.value_float(i));
        let int = |reader: &mut IniReader, i| trunc_to_i32_via_i64(e(r(reader.value_float(i))));
        while reader.read_header() {
            if reader.is_header(b"TexturePanels") {
                while reader.read_value() {
                    if reader.is_value(b"file") {
                        self.texture_panels.push(reader.value_string());
                    }
                }
            } else if reader.is_header(b"Exterior") {
                while reader.read_value() {
                    if reader.is_value(b"color") {
                        let k = e(r(1.0 / 255.0));
                        self.color = [0, 1, 2].map(|i| r(e(float(reader, i)) * k));
                    } else if reader.is_value(b"shape") {
                        self.shape = Some(reader.value_string());
                    } else if reader.is_value(b"detail_shape") {
                        self.detail_shape = Some(reader.value_string());
                    } else if reader.is_value(b"detail_tile") {
                        self.detail_tile = (float(reader, 0), int(reader, 1));
                    } else if reader.is_value(b"opacity") {
                        self.opacity = float(reader, 0);
                    } else if reader.is_value(b"thickness_edge") {
                        self.edges[0] = float(reader, 0);
                    } else if reader.is_value(b"inner_edge") {
                        self.edges[1] = float(reader, 0);
                    } else if reader.is_value(b"outer_edge") {
                        self.edges[2] = float(reader, 0);
                    } else if reader.is_value(b"num_segments") {
                        self.segments = int(reader, 0);
                    } else if reader.is_value(b"transition_dist") {
                        self.transition_dist = float(reader, 0);
                    }
                }
            } else if reader.is_header(b"Clouds") {
                self.clouds.push(Clouds::parse(reader));
            }
        }
    }
}

/// One of a ring's pieces (`FTexturePanelPiece`): its first and last
/// segments and the sphere about its vertices' box.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RingPiece {
    pub first: i32,
    pub last: i32,
    pub center: [f32; 3],
    pub radius: f32,
}

/// The shapes a ring draws with, as its load finds them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RingShapes {
    /// The ring's shape; a ring without one is not drawn.
    pub shape: Option<StarShape>,
    /// The detail's.
    pub detail: Option<StarShape>,
    /// The opacity: the file's, halved without a detail shape.
    pub opacity: f32,
}

/// The space a ring fills, faded over `transition` past its faces.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RingVolume {
    /// The zone's frame.
    pub frame: Transform,
    /// The zone's size: the outer radius, the inner one and half the
    /// height.
    pub size: Vector,
    /// `transition_dist`.
    pub transition: f32,
}

impl Immersion for RingVolume {
    /// `FTexturePanels::GetImmersion`: 1 in the ring, falling to 0 over
    /// the transition above and below it (by the distance) and past its
    /// outer and inner radii (by the squared distance).
    fn immersion(&self, point: Vector) -> f64 {
        let (outer, inner, half) = (e(self.size.x), e(self.size.y), e(self.size.z));
        let fade = e(self.transition);
        let outer_sq = e(r(outer * outer));
        let inner_sq = e(r(inner * inner));
        let soft_outer_sq = e(r((outer + fade) * (outer + fade)));
        let soft_inner_sq = e(r((inner - fade) * (inner - fade)));
        let local = inverse_transform(&self.frame, point);
        let above = e(local.y).abs();
        let mut factor = 1.0;
        if !(above < half) {
            let past = 1.0 - (above - half) / fade;
            factor = e(r(past));
            if !(past > 0.0) {
                return 0.0 * factor;
            }
        }
        let radial_sq = e(local.x) * e(local.x) + e(local.z) * e(local.z);
        let stored = e(r(radial_sq));
        if radial_sq > soft_outer_sq {
            0.0 * factor
        } else if stored > outer_sq {
            (soft_outer_sq - stored) / (soft_outer_sq - outer_sq) * factor
        } else if stored > inner_sq {
            factor
        } else if stored > soft_inner_sq {
            (stored - soft_inner_sq) / (inner_sq - soft_inner_sq) * factor
        } else {
            0.0 * factor
        }
    }
}

/// A planet's ring (`FTexturePanels`).
#[derive(Clone, Debug, PartialEq)]
pub struct PlanetRing {
    /// The zone's id.
    pub zone: u32,
    /// Its file.
    pub file: PlanetRingFile,
    /// The `high_detail_textures` option kept the detail shape at the load.
    pub detailed: bool,
    /// The ring's two edges, in the world: segment `i`'s vertex at the
    /// zone's first size at `2i` and at its second at `2i + 1`.
    pub mesh: Vec<[f32; 3]>,
    /// The pieces.
    pub pieces: Vec<RingPiece>,
    /// The shapes; `None` until the first frame looks them up.
    pub shapes: Option<RingShapes>,
    /// The space it fills.
    pub volume: RingVolume,
    /// Each `[Clouds]`' puffs.
    pub clouds: Vec<NebulaClouds>,
    /// The camera's immersion at the last update (`+0x70`).
    pub visibility: f32,
}

impl PlanetRing {
    /// `Load(path, zone)` up to the shapes' textures, which the first drawn
    /// frame looks up ([`Self::resolve`]). `high_detail` is the applied
    /// value of the `high_detail_textures` option; the dust draws from
    /// `rand`.
    #[must_use]
    pub fn load(
        source: &dyn DataSource,
        path: &[u8],
        zone: &Zone,
        high_detail: f32,
        rand: &mut CrtRand,
    ) -> Self {
        Self::build(PlanetRingFile::load(source, path), zone, high_detail, rand)
    }

    fn build(file: PlanetRingFile, zone: &Zone, high_detail: f32, rand: &mut CrtRand) -> Self {
        // Unlike a nebula's, the clouds are not given the `Nebula` option's
        // detail (`SetDetail`): the load makes every puff, whatever it is,
        // and only a later apply of the option thins them.
        let clouds = file
            .clouds
            .iter()
            .map(|c| NebulaClouds {
                limits: DUST_LIMITS,
                ..NebulaClouds::build(c.clone(), 1.0, rand)
            })
            .collect();
        let mesh = mesh(zone, file.segments);
        let pieces = pieces(&mesh, file.segments);
        PlanetRing {
            zone: zone.nickname,
            detailed: high_detail >= HIGH_DETAIL,
            volume: RingVolume {
                frame: frame(zone),
                size: zone.size,
                transition: file.transition_dist,
            },
            clouds,
            visibility: 0.0,
            file,
            mesh,
            pieces,
            shapes: None,
        }
    }

    /// `Update(camera, dt)`: the camera's immersion, then each cloud's
    /// update by it, its draws from `rand`.
    pub fn update(&mut self, camera: &Transform, dt: f32, rand: &mut CrtRand) {
        self.visibility = r(self.volume.immersion(camera.translation));
        let frame = CloudsFrame {
            camera,
            camera_pos: camera.translation.to_words(),
            dt,
            visibility: self.visibility,
            zone: &self.volume,
            exclusions: None,
        };
        for c in &mut self.clouds {
            c.update(&frame, rand);
        }
    }

    /// `ApplyDetail(detail)`, when the `Nebula` option is applied after the
    /// load.
    pub fn apply_detail(&mut self, detail: f32, rand: &mut CrtRand) {
        for c in &mut self.clouds {
            c.apply_detail(detail, rand);
        }
    }

    /// `DrawPanels`' start on a camera cut, with the camera in the ring:
    /// the puffs placed afresh.
    pub fn regen(&mut self, rand: &mut CrtRand) {
        if self.visibility > 0.0 {
            for c in &mut self.clouds {
                c.regen_excluded(&self.volume, None, rand);
            }
        }
    }

    /// `Load`'s end: the shapes looked up with `find`, one without a
    /// texture dropped, and the opacity halved for a ring that has a shape
    /// but no detail. (`Load` also asks the device whether it can draw the
    /// two textures at once; the port's can, D312.)
    pub fn resolve(&mut self, find: &mut dyn FnMut(&[u8]) -> Option<StarShape>) -> RingShapes {
        *self.shapes.get_or_insert_with(|| {
            let mut find = |name: Option<&Vec<u8>>| {
                name.and_then(|name| find(name)).filter(|s| s.texture != 0)
            };
            let shape = find(self.file.shape.as_ref());
            let detail = find(self.file.detail_shape.as_ref().filter(|_| self.detailed));
            let opacity = if shape.is_some() && detail.is_none() {
                r(e(self.file.opacity) * 0.5)
            } else {
                self.file.opacity
            };
            RingShapes {
                shape,
                detail,
                opacity,
            }
        })
    }

    /// `DrawPiece`'s strip: the segments of the piece, two vertices each.
    /// `None` without a shape.
    #[must_use]
    pub fn strip(&self, piece: &RingPiece) -> Option<PanelStrip> {
        let shapes = self.shapes?;
        let shape = shapes.shape?;
        // The products are truncated to their low byte, not clamped.
        let byte = |v: f32| trunc_to_i32(e(v) * 255.0).to_le_bytes()[0];
        let [red, green, blue] = self.file.color.map(byte);
        let color = [red, green, blue, byte(shapes.opacity)];
        let [u0, v0, u1, v1] = shape.uv;
        let (across, along) = self.file.detail_tile;
        let mut vertices = Vec::new();
        for i in piece.first..=piece.last {
            let (u, detail_u) = if i & 1 != 0 {
                (u1, r(f64::from(along)))
            } else {
                (u0, 0.0)
            };
            for (edge, v, detail_v) in [(0, v0, 0.0), (1, v1, across)] {
                let position = vertex(&self.mesh, i * 2 + edge)?;
                vertices.push(PanelVertex {
                    position,
                    uv: [u, v],
                    detail_uv: [detail_u, detail_v],
                });
            }
        }
        Some(PanelStrip {
            texture: shape.texture,
            detail: shapes.detail.map(|d| d.texture),
            color,
            vertices,
        })
    }
}

/// The mesh's vertex `index`, wrapped once past its end.
fn vertex(mesh: &[[f32; 3]], index: i32) -> Option<[f32; 3]> {
    let index = usize::try_from(index).ok()?;
    mesh.get(if index >= mesh.len() {
        index - mesh.len()
    } else {
        index
    })
    .copied()
}

/// The zone's frame.
fn frame(zone: &Zone) -> Transform {
    Transform {
        rotation: zone.orientation,
        translation: zone.pos,
    }
}

/// The ring's vertices: about the zone's axis, `segments` pairs at its
/// first and second sizes, the angle kept as a float between segments.
fn mesh(zone: &Zone, segments: i32) -> Vec<[f32; 3]> {
    let xform = frame(zone);
    let step = r(TWO_PI / f64::from(segments));
    let mut out = Vec::new();
    let mut angle = 0.0f32;
    for _ in 0..segments {
        let (sin, cos) = (e(angle).sin(), e(angle).cos());
        for size in [zone.size.x, zone.size.y] {
            let local = Vector::new(r(sin * e(size)), 0.0, r(cos * e(size)));
            out.push(transform_xform(&xform, local).to_words());
        }
        angle = r(e(angle) + e(step));
    }
    out
}

/// The pieces' segments and spheres. The box is carried from piece to
/// piece: one without a segment keeps the last's.
fn pieces(mesh: &[[f32; 3]], segments: i32) -> Vec<RingPiece> {
    let span = r(f64::from(segments) / f64::from(PIECES));
    let mut end = 0.0f64;
    let mut last = 0;
    let (mut min, mut max) = ([0.0f32; 3], [0.0f32; 3]);
    (0..PIECES)
        .map(|_| {
            end += e(span);
            let first = last;
            last = trunc_to_i32(e(LAST_BIAS) + end);
            for index in first * 2..=last * 2 + 1 {
                let Some(p) = vertex(mesh, index) else {
                    continue;
                };
                if index == first * 2 {
                    (min, max) = (p, p);
                }
                for axis in 0..3 {
                    if p[axis] < min[axis] {
                        min[axis] = p[axis];
                    } else if p[axis] > max[axis] {
                        max[axis] = p[axis];
                    }
                }
            }
            let center = [0, 1, 2].map(|i| r((e(max[i]) + e(min[i])) * 0.5));
            let [x, y, z] = [0, 1, 2].map(|i| e(max[i]) - e(center[i]));
            RingPiece {
                first,
                last,
                center,
                radius: r((x * x + y * y + z * z).sqrt()),
            }
        })
        .collect()
}

/// `EnqueueTexturePanelPieces`' node of a piece: past the draw range less
/// 5000 in the far bucket by its centre's squared distance, else in the
/// near one by that less its squared radius, 0 inside it.
#[must_use]
pub fn piece_key(piece: &RingPiece, camera: [f32; 3], draw_range: f32) -> (ModelPass, f32) {
    let range = e(draw_range) - 5000.0;
    let limit = r(range * range);
    let [x, y, z] = [0, 1, 2].map(|i| e(piece.center[i]) - e(camera[i]));
    let dist_sq = (x * x + z * z) + y * y;
    if dist_sq > e(limit) {
        return (ModelPass::Far, r(dist_sq));
    }
    let radius_sq = e(piece.radius) * e(piece.radius);
    let near = if dist_sq < radius_sq {
        0.0
    } else {
        dist_sq - radius_sq
    };
    (ModelPass::Near, r(near))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn zone() -> Zone {
        let mut zone = Zone::new(1);
        zone.nickname = 7;
        zone.pos = Vector::new(1000.0, 0.0, 0.0);
        zone.size = Vector::new(300.0, 100.0, 20.0);
        zone
    }

    fn shape(texture: u32) -> StarShape {
        StarShape {
            texture,
            uv: [0.25, 0.0, 0.5, 1.0],
            has_alpha: true,
        }
    }

    fn ring(high_detail: f32) -> PlanetRing {
        PlanetRing::build(
            PlanetRingFile {
                shape: Some(b"ring".to_vec()),
                detail_shape: Some(b"detail".to_vec()),
                detail_tile: (25.0, 5),
                opacity: 0.5,
                segments: 64,
                transition_dist: 50.0,
                clouds: vec![Clouds {
                    puff_count: 40,
                    ..Clouds::default()
                }],
                ..PlanetRingFile::default()
            },
            &zone(),
            high_detail,
            &mut CrtRand::with_seed(1),
        )
    }

    #[test]
    fn a_ring_is_eight_pieces_that_share_their_ends_and_close() {
        let ring = ring(1.0);
        assert_eq!(ring.mesh.len(), 128);
        let near = |a: [f32; 3], b: [f32; 3]| (0..3).all(|i| (a[i] - b[i]).abs() < 0.01);
        assert!(near(ring.mesh[0], [1000.0, 0.0, 300.0]));
        assert!(near(ring.mesh[1], [1000.0, 0.0, 100.0]));
        assert!(near(ring.mesh[32], [1300.0, 0.0, 0.0]), "a quarter on");
        let ends: Vec<_> = ring.pieces.iter().map(|p| (p.first, p.last)).collect();
        assert_eq!(ends[0], (0, 8));
        assert_eq!(ends[7], (56, 64));
        assert!(ends.windows(2).all(|w| w[0].1 == w[1].0));
        // Every vertex of a piece is in its sphere; the last wraps to the
        // ring's first segment.
        for p in &ring.pieces {
            for i in p.first * 2..=p.last * 2 + 1 {
                let v = vertex(&ring.mesh, i).unwrap();
                let d: f32 = (0..3).map(|a| (v[a] - p.center[a]).powi(2)).sum();
                assert!(d.sqrt() <= p.radius + 0.01);
            }
        }
        assert_eq!(vertex(&ring.mesh, 128), Some(ring.mesh[0]));
    }

    #[test]
    fn a_piece_is_a_strip_across_the_ring() {
        let mut ring = ring(1.0);
        assert_eq!(ring.strip(&ring.pieces[0]), None, "no shapes yet");
        let shapes = ring.resolve(&mut |name| Some(shape(if name == b"ring" { 3 } else { 4 })));
        assert_eq!(shapes.opacity, 0.5);
        let strip = ring.strip(&ring.pieces[7]).unwrap();
        assert_eq!((strip.texture, strip.detail), (3, Some(4)));
        assert_eq!(strip.color, [255, 255, 255, 127]);
        assert_eq!(strip.vertices.len(), 18);
        // Segment 56, even: the shape's left edge; 57 its right.
        assert_eq!(strip.vertices[0].position, ring.mesh[112]);
        assert_eq!(strip.vertices[0].uv, [0.25, 0.0]);
        assert_eq!(strip.vertices[0].detail_uv, [0.0, 0.0]);
        assert_eq!(strip.vertices[1].uv, [0.25, 1.0]);
        assert_eq!(strip.vertices[1].detail_uv, [0.0, 25.0]);
        assert_eq!(strip.vertices[3].uv, [0.5, 1.0]);
        assert_eq!(strip.vertices[3].detail_uv, [5.0, 25.0]);
        assert_eq!(strip.vertices[16].position, ring.mesh[0], "closed");
    }

    #[test]
    fn a_ring_without_its_detail_is_half_as_opaque() {
        // Low texture detail drops the detail shape, as a shape without a
        // texture is dropped.
        let mut low = ring(0.0);
        let shapes = low.resolve(&mut |_| Some(shape(3)));
        assert!(shapes.detail.is_none());
        assert_eq!(shapes.opacity, 0.25);
        let mut none = ring(1.0);
        let shapes = none.resolve(&mut |name| Some(shape(u32::from(name == b"ring"))));
        assert!(shapes.detail.is_none());
        assert_eq!(shapes.opacity, 0.25);
        // Without a shape there is nothing to draw.
        let mut bare = ring(1.0);
        bare.resolve(&mut |_| None);
        assert_eq!(bare.strip(&bare.pieces[0]), None);
    }

    #[test]
    fn the_immersion_fades_past_the_rings_faces() {
        // 300 to 100 about (1000, 0, 0), 20 up and down, over 50.
        let volume = ring(1.0).volume;
        let at = |x: f32, y: f32| volume.immersion(Vector::new(1000.0 + x, y, 0.0));
        assert_eq!(at(200.0, 0.0), 1.0);
        assert_eq!(at(200.0, -19.0), 1.0);
        assert_eq!(at(200.0, 45.0), 0.5);
        assert_eq!(at(200.0, 70.0), 0.0);
        let outer = (350.0 * 350.0 - 320.0 * 320.0) / (350.0 * 350.0 - 300.0 * 300.0);
        assert_eq!(at(320.0, 0.0), outer);
        assert_eq!(at(320.0, 45.0), outer * 0.5);
        assert_eq!(at(351.0, 0.0), 0.0);
        let inner = (80.0 * 80.0 - 50.0 * 50.0) / (100.0 * 100.0 - 50.0 * 50.0);
        assert_eq!(at(80.0, 0.0), inner);
        assert_eq!(at(40.0, 0.0), 0.0, "the hole");
    }

    #[test]
    fn the_dust_fills_as_the_camera_enters_the_ring() {
        let mut rand = CrtRand::with_seed(3);
        let mut ring = ring(1.0);
        assert_eq!(ring.clouds[0].puffs.len(), 40, "all, at any detail");
        let mut camera = Transform::IDENTITY;
        camera.translation = Vector::new(1200.0, 45.0, 0.0);
        ring.update(&camera, 0.03, &mut rand);
        // Half in: full fade, 0.5 / 0.9 of the puffs, which are where the
        // load left them, about the world's origin, so all respawn; one
        // placed outside the ring stays off.
        assert_eq!((ring.visibility, ring.clouds[0].fade), (0.5, 1.0));
        assert_eq!(ring.clouds[0].budget, 22);
        let shown = |ring: &PlanetRing| {
            let puffs = &ring.clouds[0].puffs;
            puffs.iter().filter(|p| p.active && !p.hidden).count()
        };
        assert!(shown(&ring) <= 22, "{}", shown(&ring));
        // Out of the ring nothing shows and nothing is drawn from `rand`.
        camera.translation = Vector::new(1200.0, 500.0, 0.0);
        ring.update(&camera, 0.03, &mut rand);
        assert_eq!((ring.visibility, shown(&ring)), (0.0, 0));
        let before = rand.clone();
        ring.update(&camera, 0.03, &mut rand);
        ring.regen(&mut rand);
        assert_eq!(rand, before);
        // The option's apply thins them, with the ring's own limits kept.
        ring.apply_detail(0.0, &mut rand);
        assert_eq!(ring.clouds[0].puffs.len(), 20);
        assert_eq!(ring.clouds[0].limits, DUST_LIMITS);
    }

    #[test]
    fn a_piece_is_queued_by_its_distance() {
        let piece = RingPiece {
            center: [0.0; 3],
            radius: 100.0,
            ..RingPiece::default()
        };
        let at = |x: f32| piece_key(&piece, [x, 0.0, 0.0], 20_000.0);
        assert_eq!(at(50.0), (ModelPass::Near, 0.0));
        assert_eq!(at(200.0), (ModelPass::Near, 30_000.0));
        assert_eq!(at(15_000.0), (ModelPass::Near, 224_990_000.0));
        assert_eq!(at(15_001.0), (ModelPass::Far, 225_030_001.0));
    }

    #[test]
    fn the_ring_lines_follow_their_objects() {
        let text = b"[Object]\nnickname = a\nring = z1, r1.ini\n\
            [Zone]\nring = no, no.ini\n\
            [Object]\nring = z2, r2.ini\nnickname = b\nring = z3\n";
        let rings = system_rings(text, b"s.ini");
        let want: [(&[u8], &[u8], &[u8]); 3] = [
            (b"a", b"z1", b"r1.ini"),
            (b"b", b"z2", b"r2.ini"),
            (b"b", b"z3", b""),
        ];
        assert_eq!(rings.len(), 3);
        for (got, want) in rings.iter().zip(want) {
            assert_eq!((&got.0[..], &got.1[..], &got.2[..]), want);
        }
    }
}
