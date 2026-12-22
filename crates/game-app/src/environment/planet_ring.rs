//! A planet's ring (`FTexturePanels`, `texture_panels.cpp`; D1730, P5.8):
//! the solar's `ring = <zone>, <file>` in the system file
//! (`FClientSolarGameobj::ReadIni`) loads the file's `[Exterior]` and
//! builds a flat, textured ring about the zone in eight pieces, which
//! `EnqueueTexturePanelPieces` queues with the objects and `DrawPiece`
//! draws as triangle strips.
//!
//! The file's `[Clouds]`, the dust inside the ring, are not made yet
//! (D1730).
//!
//! The comparisons keep the reference's unordered cases (a NaN goes the
//! way its `TEST AH` branch sends it), hence the negated comparisons.
#![allow(clippy::neg_cmp_op_on_partial_ord)]

use game_sim::data::zone::Zone;
use game_sim::data::{DataSource, open_ini};
use neuron_client::engine::{ModelPass, PanelStrip, PanelVertex, StarShape};
use neuron_core::ini::IniReader;
use neuron_core::math::{Transform, Vector, transform_xform};
use neuron_core::num::{trunc_to_i32, trunc_to_i32_via_i64};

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
const LAST_BIAS: f32 = 9.999_999_75e-05;

/// The lowest applied value of the `high_detail_textures` option that keeps
/// a ring's detail shape.
const HIGH_DETAIL: f32 = 0.4;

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
}

impl PlanetRing {
    /// `Load(path, zone)` up to the shapes' textures, which the first drawn
    /// frame looks up ([`Self::resolve`]). `high_detail` is the applied
    /// value of the `high_detail_textures` option.
    #[must_use]
    pub fn load(source: &dyn DataSource, path: &[u8], zone: &Zone, high_detail: f32) -> Self {
        Self::build(PlanetRingFile::load(source, path), zone, high_detail)
    }

    fn build(file: PlanetRingFile, zone: &Zone, high_detail: f32) -> Self {
        let mesh = mesh(zone, file.segments);
        let pieces = pieces(&mesh, file.segments);
        PlanetRing {
            zone: zone.nickname,
            detailed: high_detail >= HIGH_DETAIL,
            file,
            mesh,
            pieces,
            shapes: None,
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

/// The ring's vertices: about the zone's axis, `segments` pairs at its
/// first and second sizes, the angle kept as a float between segments.
fn mesh(zone: &Zone, segments: i32) -> Vec<[f32; 3]> {
    let xform = Transform {
        rotation: zone.orientation,
        translation: zone.pos,
    };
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
                ..PlanetRingFile::default()
            },
            &zone(),
            high_detail,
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
