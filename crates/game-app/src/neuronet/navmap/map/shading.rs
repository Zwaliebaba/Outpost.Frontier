//! The zones' shading (D1170): `BuildZoneShading` and `DrawZoneShading`
//! (`nn_navmap_draw.cpp:1725`). In the political (1), patrol (2), mission
//! (3) and mineable (5) filter modes, each zone the mode keeps and the
//! player knows is filled in the colour of its population's feeling
//! towards the player (amber in mode 5, half alpha outside modes 1 and 2):
//! a sphere or ellipsoid as a 16-point fan, a box as its top, a cylinder as
//! its side and both caps. The triangles are rebuilt when the view changes,
//! and otherwise once a second when the count of shaded zones changed.

use neuron_client::ui::immediate::{capability, primitive};
use neuron_client::ui::pulse::palette;
use neuron_client::ui::tree::DrawHost;
use neuron_core::math::{Matrix, Transform, Vector, transform_xform};

use super::MapState;
use super::lanes::{
    BLEND_INV_SRC_ALPHA, BLEND_SRC_ALPHA, RS_COLOR_VERTEX, RS_DIFFUSE_SOURCE, RS_LIGHTING,
    WIDTH_PER_ZOOM, ZONE_DEPTH,
};
use crate::neuronet::navmap::NavMapZones;
use game_sim::data::zone::{Zone, ZoneShape};

/// `kNavMapHostileFeel`, `kNavMapFriendlyFeel`.
const HOSTILE_FEEL: f32 = -0.6;
const FRIENDLY_FEEL: f32 = 0.6;
/// `kNavMapStep16`: a sixteenth of a turn.
const STEP16: f32 = std::f32::consts::FRAC_PI_8;
/// The vertex buffer's size (0x1770 vertices).
const MAX_VERTICES: usize = 0x1770;

/// What `BuildZoneShading` reads each frame: the open system's zones,
/// the visit map's flags and the population's feeling towards the player
/// of each, the filter modes and the mission's zones.
#[derive(Clone, Debug)]
pub struct ShadeInput {
    pub zones: std::rc::Rc<NavMapZones>,
    pub visits: Vec<u8>,
    pub feels: Vec<f32>,
    pub filter_mode: i32,
    pub zone_filter: i32,
    pub mission_zones: Vec<u32>,
    pub show_all: bool,
    pub frame_time: f64,
}

/// `BuildZoneShading`'s cache: the view it was built for, the recheck
/// timer, the shaded zones' count, and the triangles (place and colour).
#[derive(Clone, Debug, Default)]
pub(in crate::neuronet::navmap) struct ShadeCache {
    key: Option<([f32; 3], f32, u32, i32, i32)>,
    timer: f32,
    count: i32,
    pub vertices: Vec<([f32; 3], [u8; 4])>,
    pub indices: Vec<u16>,
}

/// `ShadeZoneQualifies`: modes 1 and 2 the populated zones without and
/// with a path label, mode 5 those with visit bit 2, mode 3 the populated
/// mission zones.
fn qualifies(zone: &Zone, visit: u8, mode: i32, mission: &[u32]) -> bool {
    let population = zone.population.len();
    match mode {
        1 => population != 0 && !zone.path_label,
        2 => population != 0 && zone.path_label,
        5 => visit & 4 != 0,
        _ => population != 0 && mission.contains(&zone.nickname),
    }
}

/// `TransformPoint`: a local point through the zone's map transform.
fn point(xform: &Transform, x: f32, y: f32, z: f32) -> [f32; 3] {
    let p = transform_xform(xform, Vector::new(x, y, z));
    [p.x, p.y, p.z]
}

impl MapState {
    /// `RefreshMissionZones`' `ShadeRecheckTimer = 1`: the next build
    /// recounts the zones.
    pub fn force_shade_recheck(&mut self) {
        self.shade.timer = 1.0;
    }

    /// `BuildZoneShading`: false when the cached triangles stand.
    pub(super) fn build_zone_shading(
        &mut self,
        input: &ShadeInput,
        view_mode: i32,
        transition: bool,
    ) -> bool {
        let zones = &input.zones;
        let visit = |i: usize| input.visits.get(i).copied().unwrap_or(0) | zones.zones[i].visit;
        let mode = input.filter_mode;
        let key = (
            self.pan_offset,
            self.zoom_scale,
            zones.system,
            input.zone_filter,
            mode,
        );
        let shaded = |i: usize| {
            qualifies(&zones.zones[i], visit(i), mode, &input.mission_zones)
                && (input.show_all || visit(i) & 1 != 0)
        };
        if self.shade.key == Some(key) {
            let sum = input.frame_time + f64::from(self.shade.timer);
            self.shade.timer = sum as f32;
            if sum < 1.0 {
                return false;
            }
            self.shade.timer = (sum - 1.0) as f32;
            let count = (0..zones.zones.len()).filter(|&i| shaded(i)).count();
            let count = i32::try_from(count).unwrap_or(i32::MAX);
            if count == self.shade.count {
                return false;
            }
            self.shade.count = count;
        }
        self.shade.key = Some(key);
        self.shade.vertices.clear();
        self.shade.indices.clear();
        let frame = self.zone_frame();
        let scale = f64::from(self.system_scale);
        for (index, zone) in zones.zones.iter().enumerate() {
            if !shaded(index) {
                continue;
            }
            let feel = input.feels.get(index).copied().unwrap_or(0.0);
            if mode == 1 || mode == 2 {
                let keep = match input.zone_filter {
                    0 => feel > HOSTILE_FEEL && feel < FRIENDLY_FEEL,
                    1 => feel <= HOSTILE_FEEL,
                    2 => feel >= FRIENDLY_FEEL,
                    _ => true,
                };
                if !keep {
                    continue;
                }
            }
            let word = if mode == 5 {
                palette::AMBER
            } else {
                crate::neuronet::player_info::reputation_colour(feel)
            };
            let mut rgba = word.to_le_bytes();
            if mode != 1 && mode != 2 {
                rgba[3] = neuron_core::num::trunc_to_i32(f64::from(rgba[3]) * 0.5).to_le_bytes()[0];
            }
            let mut size = [
                (f64::from(zone.size.x) * scale) as f32,
                (f64::from(zone.size.y) * scale) as f32,
                (f64::from(zone.size.z) * scale) as f32,
            ];
            let xform = Transform::new(
                zone.orientation,
                Vector::new(
                    (f64::from(zone.pos.x) * scale) as f32,
                    0.0,
                    (f64::from(zone.pos.z) * scale) as f32,
                ),
            );
            let centre = [
                xform.translation.x,
                xform.translation.y,
                xform.translation.z,
            ];
            let mut points: Vec<[f32; 3]> = Vec::with_capacity(38);
            let ring = |points: &mut Vec<[f32; 3]>, f: &dyn Fn(f32) -> [f32; 3]| {
                let mut angle = 0.0f32;
                for _ in 0..16 {
                    points.push(f(angle));
                    angle = (f64::from(angle) + f64::from(STEP16)) as f32;
                }
            };
            match zone.shape {
                ZoneShape::Sphere => {
                    let r = size[0];
                    ring(&mut points, &|a| {
                        let x = (f64::from(a).sin() * f64::from(r)) as f32;
                        let z = (f64::from(a).cos() * f64::from(r)) as f32;
                        point(&xform, x, 0.0, z)
                    });
                    points.push(centre);
                }
                ZoneShape::Ellipsoid => {
                    ring(&mut points, &|a| {
                        let dir =
                            Vector::new(f64::from(a).sin() as f32, 0.0, f64::from(a).cos() as f32);
                        let radius = zone.radius_along(dir) * scale;
                        let mid = (f64::from(dir.y) * radius) as f32;
                        let far = (f64::from(dir.z) * radius) as f32;
                        [
                            (f64::from(dir.x) * radius + f64::from(centre[0])) as f32,
                            (f64::from(mid) + f64::from(centre[1])) as f32,
                            (f64::from(far) + f64::from(centre[2])) as f32,
                        ]
                    });
                    points.push(centre);
                }
                ZoneShape::Box => {
                    let half = size.map(|s| (f64::from(s) * 0.5) as f32);
                    points.push(point(&xform, half[0], half[1], half[2]));
                    points.push(point(&xform, -half[0], half[1], half[2]));
                    points.push(point(&xform, -half[0], half[1], -half[2]));
                    points.push(point(&xform, half[0], half[1], -half[2]));
                }
                ZoneShape::Cylinder => {
                    size[1] = (f64::from(size[1]) * 0.5) as f32;
                    if transition || view_mode == 2 {
                        let shrink = (f64::from(self.zoom_scale) - 1.0) * f64::from(WIDTH_PER_ZOOM);
                        size[0] = (f64::from(size[0]) / (shrink + shrink + 1.0)) as f32;
                    }
                    let (radius, half_len) = (size[0], size[1]);
                    points.push(point(&xform, radius, half_len, 0.0));
                    points.push(point(&xform, -radius, half_len, 0.0));
                    points.push(point(&xform, -radius, -half_len, 0.0));
                    points.push(point(&xform, radius, -half_len, 0.0));
                    let m = &xform.rotation.m;
                    let off_x = (f64::from(m[0][1]) * f64::from(half_len)) as f32;
                    let off_y = f64::from(m[1][1]) * f64::from(half_len);
                    let off_z = f64::from(m[2][1]) * f64::from(half_len);
                    let t = xform.translation;
                    let top = Transform::new(
                        Matrix::IDENTITY,
                        Vector::new(
                            (f64::from(off_x) + f64::from(t.x)) as f32,
                            (off_y + f64::from(t.y)) as f32,
                            (f64::from(t.z) + off_z) as f32,
                        ),
                    );
                    let bottom = Transform::new(
                        Matrix::IDENTITY,
                        Vector::new(
                            (f64::from(t.x) - f64::from(off_x)) as f32,
                            (f64::from(t.y) - off_y) as f32,
                            (f64::from(t.z) - off_z) as f32,
                        ),
                    );
                    let mut tops = Vec::with_capacity(16);
                    let mut bottoms = Vec::with_capacity(16);
                    let mut angle = 0.0f32;
                    for _ in 0..16 {
                        let (s, c) = (f64::from(angle).sin(), f64::from(angle).cos());
                        let r = f64::from(radius);
                        tops.push(point(&top, (s * r) as f32, 0.0, (c * r) as f32));
                        bottoms.push(point(&bottom, (r * s) as f32, 0.0, (r * c) as f32));
                        angle = (f64::from(angle) + f64::from(STEP16)) as f32;
                    }
                    points.extend(tops);
                    let tt = top.translation;
                    points.push([tt.x, tt.y, tt.z]);
                    points.extend(bottoms);
                    let bt = bottom.translation;
                    points.push([bt.x, bt.y, bt.z]);
                }
                _ => continue,
            }
            let points: Vec<[f32; 3]> = points
                .into_iter()
                .map(|p| self.project_to_frame(&frame, p))
                .collect();
            let count = points.len();
            if self.shade.vertices.len() + count >= MAX_VERTICES {
                return true;
            }
            let base = u16::try_from(self.shade.vertices.len()).unwrap_or(u16::MAX);
            self.shade
                .vertices
                .extend(points.into_iter().map(|p| (p, rgba)));
            let at = |i: usize| base + u16::try_from(i).unwrap_or(0);
            let idx = &mut self.shade.indices;
            if count == 4 {
                idx.extend([at(0), at(1), at(2), at(0), at(2), at(3)]);
            } else if zone.shape == ZoneShape::Cylinder {
                idx.extend([at(0), at(1), at(2), at(0), at(2), at(3)]);
                for r in 4..0x13 {
                    idx.extend([at(r), at(r + 1), at(0x14)]);
                }
                idx.extend([at(0x13), at(4), at(0x14)]);
                for r in 0x15..0x24 {
                    idx.extend([at(r), at(r + 1), at(0x25)]);
                }
                idx.extend([at(0x24), at(0x15), at(0x25)]);
            } else {
                for f in 0..count - 2 {
                    idx.extend([at(f), at(f + 1), at(count - 1)]);
                }
                idx.extend([at(count - 2), at(0), at(count - 1)]);
            }
        }
        true
    }

    /// `DrawZoneShading`: in filter modes 1, 2, 3 and 5, the shading's
    /// triangles at the zones' depth with the lines' state, the vertex
    /// colour as the diffuse.
    pub(super) fn draw_zone_shading(
        &mut self,
        host: &mut dyn DrawHost,
        view_mode: i32,
        transition: bool,
    ) {
        let Some(input) = self.zone_shade.take() else {
            return;
        };
        if !matches!(input.filter_mode, 1 | 2 | 3 | 5) {
            self.zone_shade = Some(input);
            return;
        }
        let _ = self.build_zone_shading(&input, view_mode, transition);
        self.zone_shade = Some(input);
        if self.shade.vertices.is_empty() {
            return;
        }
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
        imm.set_render_state(RS_COLOR_VERTEX, 1);
        imm.set_render_state(RS_DIFFUSE_SOURCE, 1);
        imm.set_render_state(RS_LIGHTING, 0);
        imm.begin(primitive::TRIANGLES);
        for &i in &self.shade.indices {
            if let Some(&(pos, rgba)) = self.shade.vertices.get(usize::from(i)) {
                imm.color4ubv(rgba);
                imm.vertex(pos[0], pos[1], pos[2]);
            }
        }
        imm.end();
        imm.set_render_state(RS_COLOR_VERTEX, 0);
    }
}
