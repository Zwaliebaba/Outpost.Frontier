//! The system view's trade lanes (D1170): `BuildLaneSegments`, the chains
//! of the lane rings `BuildSystemItems` gathers, joined end to end; and
//! `DrawTradeLanes` with `BuildTradeLanes`, each segment a band of two
//! quads either side of its line in the frame, textured with the animated
//! `TLRanimated_01` to `_16` shapes of `NavMapTextures.ini` and drawn at the
//! zones' depth (`nn_navmap_build.cpp:190`, `nn_navmap_draw.cpp:2375`).

use neuron_client::ui::immediate::{capability, primitive};
use neuron_client::ui::shape::ShapeDb;
use neuron_client::ui::tree::{DrawHost, Ui};
use neuron_core::math::{Matrix, Transform, Vector};

use super::MapState;
use crate::neuronet::navmap::NavMapSystem;

/// `NavMapTextures.ini`: the map's shapes.
const SHAPES_INI: &[u8] = b"Interface\\NeuroNet\\NavMap\\NewNavMap\\NavMapTextures.ini";
/// `kNavMapTradeLaneFrameTime`: one animation frame per 1/15 s.
const FRAME_TIME: f32 = 0.066_666_67;
/// `kNavMapLaneWidthPerZoom`, `kNavMapLaneWidthScale`,
/// `kNavMapLaneWidthBase`: the band's half width from the zoom.
pub(super) const WIDTH_PER_ZOOM: f32 = 0.131_578_95;
const WIDTH_SCALE: f32 = 0.002;
const WIDTH_BASE: f32 = 0.003;
/// `kNavMapQuarterTurn`.
const QUARTER_TURN: f64 = 1.570_796_326_75;
/// `kNavMapZoneDepth`: the lines' plane.
pub(super) const ZONE_DEPTH: f32 = -0.549_999_95;
/// A band's corner indices (two quads, six triangles' corners each side).
const BAND_INDICES: [usize; 12] = [0, 1, 2, 2, 3, 1, 4, 5, 6, 6, 7, 5];
/// The render states `kNavMapRsOn` sets: `D3DRS_COLORVERTEX` and
/// `D3DRS_DIFFUSEMATERIALSOURCE` (the vertex colour).
pub(super) const RS_COLOR_VERTEX: u32 = 0x8d;
pub(super) const RS_DIFFUSE_SOURCE: u32 = 0x91;
/// `D3DRS_LIGHTING`.
pub(super) const RS_LIGHTING: u32 = 0x89;
/// `kWin3DBlendSrcAlpha`, `kWin3DBlendInvSrcAlpha`.
pub(super) const BLEND_SRC_ALPHA: u32 = 5;
pub(super) const BLEND_INV_SRC_ALPHA: u32 = 6;

/// One band vertex (`FNavMapTexVertex`): the place, the colour bytes R, G,
/// B, A and the texture coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct BandVertex {
    pub pos: [f32; 3],
    pub rgba: [u8; 4],
    pub uv: [f32; 2],
}

/// `BuildLaneSegments` over `system`'s objects: each lane ring's chain from
/// its first ring (no `prev_ring`, a `next_ring`) through the unused rings
/// its `next_ring`s name (case-insensitively), one segment per link, both
/// ends scaled by `scale`. The reference searches without end for a ring a
/// link names that is missing or used; the port leaves that chain there.
/// A lane ring as `BuildLaneSegments` keeps it (`FNavMapRing`): its
/// nickname (emptied once used), position and links.
struct Ring {
    nickname: Vec<u8>,
    pos: [f32; 3],
    next: Vec<u8>,
    prev: Vec<u8>,
}

pub(super) fn lane_segments(system: &NavMapSystem, scale: f32) -> Vec<([f32; 3], [f32; 3])> {
    let mut rings: Vec<Ring> = system
        .objects
        .iter()
        .filter(|o| o.object_type & 0x80 != 0)
        .map(|o| Ring {
            nickname: o.nickname.clone(),
            pos: [o.pos.x, o.pos.y, o.pos.z],
            next: o.next_ring.clone(),
            prev: o.prev_ring.clone(),
        })
        .collect();
    let s = f64::from(scale);
    let scaled = |p: [f32; 3]| p.map(|v| (f64::from(v) * s) as f32);
    let mut segments = Vec::new();
    for chain in 0..rings.len() {
        if !rings[chain].prev.is_empty() || rings[chain].next.is_empty() {
            continue;
        }
        rings[chain].nickname.clear();
        let mut name = rings[chain].next.clone();
        let mut pos = rings[chain].pos;
        while let Some(next) = rings
            .iter()
            .position(|r| !r.nickname.is_empty() && r.nickname.eq_ignore_ascii_case(&name))
        {
            segments.push((scaled(pos), scaled(rings[next].pos)));
            rings[next].nickname.clear();
            pos = rings[next].pos;
            if rings[next].next.is_empty() {
                break;
            }
            name = rings[next].next.clone();
        }
    }
    segments
}

impl MapState {
    /// The zone builders' frame (`MakeZoneFrame`): the map's origin at the
    /// pan and zoom, and `MapSize` times the zoom.
    pub(super) fn zone_frame(&self) -> ([f32; 3], [f32; 3]) {
        let zoom = f64::from(self.zoom_scale);
        let size = self.map_size;
        let half = [size[0] * 0.5, size[1] * 0.5, size[2] * 0.5];
        let zoom_m1 = (zoom - 1.0) as f32;
        let term0 = (f64::from(half[0]) * f64::from(zoom_m1)) as f32;
        let term1 = f64::from(half[1]) * f64::from(zoom_m1);
        let term2 = f64::from(half[2]) * f64::from(zoom_m1);
        let base0 = (f64::from(-half[0]) - f64::from(term0)) as f32;
        let base1 = (f64::from(-half[1]) - term1) as f32;
        let base2 = f64::from(-half[2]) - term2;
        let pan0 = f64::from(self.pan_offset[0]) * zoom;
        let pan1 = (f64::from(self.pan_offset[1]) * zoom) as f32;
        let pan2 = (f64::from(self.pan_offset[2]) * zoom) as f32;
        (
            [
                (pan0 + f64::from(base0)) as f32,
                (f64::from(pan1) + f64::from(base1)) as f32,
                (f64::from(pan2) + base2) as f32,
            ],
            size.map(|v| (f64::from(v) * zoom) as f32),
        )
    }

    /// `ProjectToFrame`: a point in map units to the frame.
    pub(super) fn project_to_frame(
        &self,
        frame: &([f32; 3], [f32; 3]),
        point: [f32; 3],
    ) -> [f32; 3] {
        let (origin, size) = frame;
        let ext_x = self.map_extent_x;
        let ext_z = self.map_extent_z;
        let two_x = (f64::from(ext_x) + f64::from(ext_x)) as f32;
        let two_z = (f64::from(ext_z) + f64::from(ext_z)) as f32;
        let x = (f64::from(ext_x) + f64::from(point[0])) / f64::from(two_x) * f64::from(size[0]);
        let y = (1.0 - (f64::from(ext_z) + f64::from(point[2])) / f64::from(two_z))
            * f64::from(size[1]);
        [
            (f64::from(origin[0]) + x) as f32,
            (f64::from(origin[1]) + y) as f32,
            (f64::from(size[2]) + f64::from(origin[2])) as f32,
        ]
    }

    /// `BuildTradeLanes`' bands: for each segment, its ends in the frame and
    /// eight vertices, opaque on the line at u 0.5 and clear at the band's
    /// edges at u 1, v 0 at the start and 1 at the end; the half width
    /// grows with the zoom. In triangle-list order (`BAND_INDICES`).
    pub(super) fn lane_bands(&self) -> Vec<BandVertex> {
        let frame = self.zone_frame();
        let zoom_m1 = (f64::from(self.zoom_scale) - 1.0) as f32;
        let half_width = (f64::from(zoom_m1) * f64::from(WIDTH_PER_ZOOM) * f64::from(WIDTH_SCALE)
            + f64::from(WIDTH_BASE)) as f32;
        let mut out = Vec::with_capacity(self.lane_segments.len() * BAND_INDICES.len());
        for &(start, end) in &self.lane_segments {
            let from = self.project_to_frame(&frame, start);
            let to = self.project_to_frame(&frame, end);
            let dx = f64::from(to[0]) - f64::from(from[0]);
            let dy = f64::from(to[1]) - f64::from(from[1]);
            let angle = dx.atan2(dy) + QUARTER_TURN;
            let side_x = angle.sin() * f64::from(half_width);
            let cos_f = angle.cos() as f32;
            let side_y = f64::from(cos_f) * f64::from(half_width);
            let side_y_f = side_y as f32;
            let r = |v: f64| v as f32;
            let solid = [255, 255, 255, 255];
            let clear = [255, 255, 255, 0];
            let v = |pos: [f32; 3], rgba: [u8; 4], u: f32, v: f32| BandVertex {
                pos,
                rgba,
                uv: [u, v],
            };
            let band = [
                v(from, solid, 0.5, 0.0),
                v(
                    [
                        r(side_x + f64::from(from[0])),
                        r(f64::from(from[1]) + side_y),
                        from[2],
                    ],
                    clear,
                    1.0,
                    0.0,
                ),
                v(to, solid, 0.5, 1.0),
                v(
                    [
                        r(side_x + f64::from(to[0])),
                        r(f64::from(to[1]) + side_y),
                        to[2],
                    ],
                    clear,
                    1.0,
                    1.0,
                ),
                v(from, solid, 0.5, 0.0),
                v(
                    [
                        r(-side_x + f64::from(from[0])),
                        r(f64::from(from[1]) + f64::from(-side_y_f)),
                        from[2],
                    ],
                    clear,
                    1.0,
                    0.0,
                ),
                v(to, solid, 0.5, 1.0),
                v(
                    [
                        r(-side_x + f64::from(to[0])),
                        r(f64::from(to[1]) + f64::from(-side_y_f)),
                        to[2],
                    ],
                    clear,
                    1.0,
                    1.0,
                ),
            ];
            out.extend(BAND_INDICES.iter().map(|&i| band[i]));
        }
        out
    }

    /// Loads `NavMapTextures.ini`'s shapes at the first draw that has the
    /// texture library (the reference loads them in `LoadMapResources`).
    pub(super) fn ensure_shapes(&mut self, ui: &mut Ui, host: &mut dyn DrawHost) {
        if self.shapes.is_none()
            && let Some(lib) = host.shape_textures()
        {
            let mut db = ShapeDb::new();
            if let Some(text) = ui.services.data_file(SHAPES_INI) {
                db.load(&text, lib);
            }
            self.shapes = Some(db);
        }
    }

    /// `DrawTradeLanes`: the animation frame advanced once per 1/15 s
    /// (16 frames), then the bands at the zones' depth with the frame's
    /// shape, blended by their alpha, the texture modulated by the vertex
    /// colour. The shapes are loaded at the first draw that has the
    /// texture library (the reference loads them in `LoadMapResources`).
    pub(super) fn draw_lanes(&mut self, ui: &mut Ui, host: &mut dyn DrawHost) {
        let sum = ui.frame_time + f64::from(self.lane_frame_timer);
        self.lane_frame_timer = sum as f32;
        if sum > f64::from(FRAME_TIME) {
            self.lane_frame_timer = (sum - f64::from(FRAME_TIME)) as f32;
            self.lane_frame += 1;
            if self.lane_frame >= 0x10 {
                self.lane_frame = 0;
            }
        }
        let bands = self.lane_bands();
        if bands.is_empty() {
            return;
        }
        self.ensure_shapes(ui, host);
        let name = format!("TLRanimated_{:02}", self.lane_frame + 1);
        let shape = self
            .shapes
            .as_ref()
            .and_then(|db| db.find(name.as_bytes()))
            .copied();
        let texture = match (shape, host.shape_textures()) {
            (Some(shape), Some(lib)) => shape.gpu_handle(lib, 0),
            _ => 0,
        };
        let Some(imm) = host.immediate() else {
            return;
        };
        imm.bind_modelview(&Transform::new(
            Matrix::IDENTITY,
            Vector::new(0.0, 0.0, ZONE_DEPTH),
        ));
        imm.disable(capability::LIGHTING);
        imm.disable(capability::DEPTH_TEST);
        imm.disable(capability::CULL_FACE);
        imm.disable(capability::TEXTURE_2D);
        imm.enable(capability::BLEND);
        imm.set_blend_func(BLEND_SRC_ALPHA, BLEND_INV_SRC_ALPHA);
        imm.bind_texture(texture);
        imm.enable(capability::TEXTURE_2D);
        imm.set_render_state(RS_COLOR_VERTEX, 1);
        imm.set_render_state(RS_DIFFUSE_SOURCE, 1);
        imm.set_render_state(RS_LIGHTING, 0);
        imm.begin(primitive::TRIANGLES);
        for vertex in &bands {
            imm.color4ubv(vertex.rgba);
            imm.tex_coord(vertex.uv[0], vertex.uv[1]);
            imm.vertex(vertex.pos[0], vertex.pos[1], vertex.pos[2]);
        }
        imm.end();
        imm.bind_texture(0);
        imm.disable(capability::TEXTURE_2D);
        imm.set_render_state(RS_COLOR_VERTEX, 0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::neuronet::navmap::NavMapObject;

    fn ring(name: &[u8], z: f32, prev: &[u8], next: &[u8]) -> NavMapObject {
        NavMapObject {
            nickname: name.to_vec(),
            object_type: 0x80,
            pos: Vector::new(0.0, 0.0, z),
            prev_ring: prev.to_vec(),
            next_ring: next.to_vec(),
            ..NavMapObject::default()
        }
    }

    /// A lane of three rings gives two segments from its first ring on,
    /// scaled, whatever the rings' order in the file; a link to a missing
    /// ring ends its chain.
    #[test]
    fn a_lane_joins_its_rings_from_the_first() {
        let system = NavMapSystem {
            objects: vec![
                ring(b"Ring_B", 100.0, b"ring_a", b"ring_c"),
                ring(b"ring_c", 200.0, b"ring_b", b""),
                ring(b"ring_a", 0.0, b"", b"RING_B"),
                ring(b"lone", 0.0, b"", b"nowhere"),
            ],
            ..NavMapSystem::default()
        };
        let segments = lane_segments(&system, 2.0);
        assert_eq!(
            segments,
            [
                ([0.0, 0.0, 0.0], [0.0, 0.0, 200.0]),
                ([0.0, 0.0, 200.0], [0.0, 0.0, 400.0]),
            ]
        );
    }

    /// A segment's band: twelve corners, opaque on the line at u 0.5, clear
    /// at the edges at u 1, the line's ends in the frame.
    #[test]
    fn a_segment_becomes_a_band_across_its_line() {
        let state = MapState {
            lane_segments: vec![([0.0, 0.0, 56_000.0], [0.0, 0.0, -56_000.0])],
            ..MapState::default()
        };
        let bands = state.lane_bands();
        assert_eq!(bands.len(), 12);
        // x: -0.234 + 0.5 * 0.468; y: -0.234 + 0.25 * 0.468 then 0.75.
        let from = bands[0].pos;
        let to = bands[2].pos;
        assert!(
            from[0].abs() < 1e-6 && (from[1] + 0.117).abs() < 1e-6,
            "{from:?}"
        );
        assert!((to[1] - 0.117).abs() < 1e-6, "{to:?}");
        assert_eq!((bands[0].rgba[3], bands[0].uv), (255, [0.5, 0.0]));
        assert_eq!((bands[1].rgba[3], bands[1].uv), (0, [1.0, 0.0]));
        // The edges sit 0.003 either side of the vertical line.
        assert!(
            (bands[1].pos[0].abs() - 0.003).abs() < 1e-6,
            "{:?}",
            bands[1]
        );
        assert!((bands[1].pos[0] + bands[7].pos[0]).abs() < 1e-6);
    }
}
