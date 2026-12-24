//! The universe view's map (D1170): `BuildUniverseItems`' stars, one per
//! system at its `[system] pos` scaled to the map, with their random sizes,
//! colours and pulses; `BuildJumpLinks` / `AddJumpLink`'s links between the
//! stars a visited connection joins; `AnimateItems`' pulse; and
//! `DrawJumpLinks`' bands (`nn_navmap.cpp:1213`, `nn_navmap_panels.cpp:37`,
//! `nn_navmap_update.cpp:411`, `nn_navmap_draw.cpp:438`, `:1085`).

use neuron_client::ui::controls::text_control::ControlText;
use neuron_client::ui::immediate::{capability, primitive};
use neuron_client::ui::pulse::palette;
use neuron_client::ui::tree::{DrawHost, Ui};
use neuron_core::math::{Matrix, Transform, Vector};

use super::{MapState, byte_to_unit, set_colour};
use crate::neuronet::navmap::NavMapUniverse;

/// `BuildUniverseItems`' extents.
const UNIVERSE_EXTENT: f32 = 112_000.0;
/// `NnFloatBits(0x3d888889)`: 1/15.
const POS_SCALE: f32 = f32::from_bits(0x3d88_8889);
/// `kNavMapMilli`, `kNavMapPulseSwing`, `kNavMapPulseAlphaScale`,
/// `kNavMapPulseBase`.
const MILLI: f32 = 0.001;
const PULSE_SWING: f64 = 1000.0;
const PULSE_ALPHA_SCALE: f32 = 64.0;
const PULSE_BASE: f32 = 191.0;
/// `kNavMapLinkWidth`.
pub(super) const LINK_WIDTH: f32 = 0.005;
/// `kNavMapQuarterTurn`.
const QUARTER_TURN: f64 = 1.570_796_326_75;
/// `kWin3DBlendSrcAlpha`, `kWin3DBlendInvSrcAlpha`.
const BLEND_SRC_ALPHA: u32 = 5;
const BLEND_INV_SRC_ALPHA: u32 = 6;

/// `FNavMapJumpLink`: two star items (their indices), whether the link
/// goes both ways and its kind (0 plain, 1 on the player's waypoints, 2 on
/// the best path).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::neuronet::navmap) struct JumpLink {
    pub from: usize,
    pub to: usize,
    pub both_ways: bool,
    pub kind: i32,
}

/// `MakeBand`'s four corners of the band either side of `from` to `to`.
fn make_band(from: [f32; 3], to: [f32; 3], width: f32) -> [[f32; 2]; 4] {
    let dx = f64::from(to[0]) - f64::from(from[0]);
    let dy = f64::from(to[1]) - f64::from(from[1]);
    let angle = dx.atan2(dy) + QUARTER_TURN;
    let cos_f = angle.cos() as f32;
    let side_x = angle.sin() * f64::from(width);
    let side_x_f = side_x as f32;
    let side_y_f = (f64::from(cos_f) * f64::from(width)) as f32;
    let r = |v: f64| v as f32;
    [
        [
            r(side_x + f64::from(from[0])),
            r(f64::from(side_y_f) + f64::from(from[1])),
        ],
        [
            r(f64::from(side_x_f) + f64::from(to[0])),
            r(f64::from(side_y_f) + f64::from(to[1])),
        ],
        [
            r(f64::from(from[0]) - f64::from(side_x_f)),
            r(f64::from(from[1]) - f64::from(side_y_f)),
        ],
        [
            r(f64::from(to[0]) - f64::from(side_x_f)),
            r(f64::from(to[1]) - f64::from(side_y_f)),
        ],
    ]
}

/// `NavMapDrawBand`'s twelve vertices (place and colour): two triangle
/// pairs either side of the line, `centre` on it and `edge` at the edges.
pub(super) fn band_vertices(
    from: [f32; 3],
    to: [f32; 3],
    centre: [u8; 4],
    edge: [u8; 4],
    width: f32,
) -> Vec<([f32; 3], [u8; 4])> {
    let [near1, far1, near2, far2] = make_band(from, to, width);
    let at = |p: [f32; 2], z: f32| [p[0], p[1], z];
    vec![
        (from, centre),
        (at(near1, from[2]), edge),
        (to, centre),
        (to, centre),
        (at(far1, to[2]), edge),
        (at(near1, from[2]), edge),
        (from, centre),
        (at(near2, from[2]), edge),
        (to, centre),
        (to, centre),
        (at(far2, to[2]), edge),
        (at(near2, from[2]), edge),
    ]
}

/// `rand() * n / 32768` in the reference's `int` arithmetic.
fn scaled_rand(rng: &mut neuron_core::rng::CrtRand, n: i32) -> i32 {
    rng.rand().wrapping_mul(n) / 0x8000
}

impl MapState {
    /// The `Enter…View`s' clear: the jump links, the items and the marker
    /// slots. Each item's label gives its font pages back
    /// (`~FNavMapItem`'s `delete Label`).
    pub fn clear_items(&mut self, ui: &mut Ui) {
        self.jump_links.clear();
        for item in self.items.drain(..) {
            if let Some(mut label) = item.label {
                label.clear_contents(ui);
            }
        }
        self.player_item = None;
        self.waypoint_items.iter_mut().for_each(|s| *s = None);
        self.best_path_items.iter_mut().for_each(|s| *s = None);
    }

    /// `BuildUniverseItems`: scale 1 and the universe's extents, then a
    /// star (`AddItem(0, 4, .., "NAV_star", ..)`) for each system at its
    /// position scaled to the map, its radius 3000 plus a random part,
    /// its colour variant, pulse phase and rate random; the visit map's
    /// flags join its visit byte and bit 0 shows it. The jump links follow
    /// (`BuildJumpLinks`, `view_mode` 0). A star whose mesh is missing is
    /// left out (the reference uses the null item).
    pub fn build_universe_items(
        &mut self,
        ui: &mut Ui,
        universe: &NavMapUniverse,
        visits: &[u8],
        on_path: &dyn Fn(u32) -> (bool, bool),
    ) {
        self.system_scale = 1.0;
        self.map_extent_x = UNIVERSE_EXTENT;
        self.map_extent_z = UNIVERSE_EXTENT;
        for (index, system) in universe.systems.iter().enumerate() {
            let random = scaled_rand(&mut self.rng, 0x7d0) + 0xbb8;
            let radius = random as f32;
            let scaled_y = (f64::from(system.pos[1]) * f64::from(POS_SCALE)) as f32;
            let x =
                (f64::from(system.pos[0]) * f64::from(POS_SCALE) * 200_000.0 - 100_000.0) as f32;
            let z = (f64::from(scaled_y) * 200_000.0 - 100_000.0 + 5000.0) as f32;
            let Some(item) = self.add_item(
                ui,
                0,
                4,
                [x, 0.0, z],
                radius,
                b"NAV_star",
                system.strid_name,
                0.0,
                system.id,
                system.visit,
            ) else {
                continue;
            };
            let variant = scaled_rand(&mut self.rng, 7);
            let twinkle = scaled_rand(&mut self.rng, 0x384) + 0x64;
            let pulse = scaled_rand(&mut self.rng, 0x64) + 1;
            let item = &mut self.items[item];
            item.system = system.id;
            item.ids_info = system.ids_info;
            item.variant = variant;
            item.pulse_phase = (f64::from(twinkle) * f64::from(MILLI)) as f32;
            item.rest_size = radius;
            item.pulse_rate = (f64::from(pulse) * f64::from(0.01_f32)) as f32;
            if item.id != 0 {
                item.visit |= visits.get(index).copied().unwrap_or(0);
                item.shown = item.visit & 1 != 0;
            }
        }
        self.build_jump_links(universe, visits, on_path);
    }

    /// `BuildJumpLinks` (universe view only): for each shown star, each
    /// of its system's connections whose flags (the visit map's of its
    /// object with its own `visit`) have bit 0, a link to every shown star
    /// of the system it leads to. `on_path(system)` answers whether the
    /// system is on the best path and on the player's waypoints (or is the
    /// player's).
    pub fn build_jump_links(
        &mut self,
        universe: &NavMapUniverse,
        visits: &[u8],
        on_path: &dyn Fn(u32) -> (bool, bool),
    ) {
        self.jump_links.clear();
        let systems = universe.systems.len();
        let mut connection_visits = Vec::with_capacity(systems);
        let mut next = systems;
        for system in &universe.systems {
            connection_visits.push(next);
            next += system.connections.len();
        }
        let stars: Vec<usize> = (0..self.items.len())
            .filter(|&i| self.items[i].shown && self.items[i].item_type & 4 != 0)
            .collect();
        for &from in &stars {
            let Some(index) = universe
                .systems
                .iter()
                .position(|s| s.id == self.items[from].system)
            else {
                continue;
            };
            let system = &universe.systems[index];
            for (c, &(goto, _object, visit)) in system.connections.iter().enumerate() {
                let flags = visits
                    .get(connection_visits[index] + c)
                    .copied()
                    .unwrap_or(0)
                    | visit;
                if flags & 1 == 0 {
                    continue;
                }
                for &to in &stars {
                    if self.items[to].system == goto {
                        self.add_jump_link(from, to, on_path);
                    }
                }
            }
        }
    }

    /// `AddJumpLink`: the same pair again is ignored and the reverse pair
    /// makes the link two-way; a new link is kind 2 with both ends on the
    /// best path, else 1 with both on the player's waypoints, else 0.
    fn add_jump_link(&mut self, from: usize, to: usize, on_path: &dyn Fn(u32) -> (bool, bool)) {
        for link in &mut self.jump_links {
            if link.from == from && link.to == to {
                return;
            }
            if link.from == to && link.to == from {
                link.both_ways = true;
                return;
            }
        }
        let (from_path, from_route) = on_path(self.items[from].system);
        let (to_path, to_route) = on_path(self.items[to].system);
        let kind = if from_path && to_path {
            2
        } else if from_route && to_route {
            1
        } else {
            0
        };
        self.jump_links.push(JumpLink {
            from,
            to,
            both_ways: false,
            kind,
        });
    }

    /// `AnimateItems`: the highlight timer re-armed (100 to 2100 ms, and a
    /// new highlighted index) once it runs out; each shown star's phase
    /// advanced and wrapped, its size the rest size plus the triangle wave
    /// times 1000, and its colour by its variant, the tint rising with the
    /// wave and the alpha opaque except on the highlighted one.
    pub fn animate_items(&mut self, frame_time: f64) {
        let dt = frame_time as f32;
        let remaining = f64::from(self.pulse_timer) - f64::from(dt);
        self.pulse_timer = remaining as f32;
        if remaining <= 0.0 {
            let delay = scaled_rand(&mut self.rng, 0x7d0) + 0x64;
            let count = i32::try_from(self.items.len()).unwrap_or(i32::MAX);
            self.pulse_timer = (f64::from(delay.cast_unsigned()) * f64::from(MILLI)
                + f64::from(self.pulse_timer)) as f32;
            self.pulse_index = self.rng.rand().wrapping_mul(count).wrapping_mul(3) / 0x8000;
        }
        for (index, item) in self.items.iter_mut().enumerate() {
            if !item.shown || item.kind != 0 {
                continue;
            }
            let mut phase =
                f64::from(dt) * f64::from(item.pulse_rate) + f64::from(item.pulse_phase);
            item.pulse_phase = phase as f32;
            if phase > 1.0 {
                while phase > 1.0 {
                    phase -= 1.0;
                }
                item.pulse_phase = phase as f32;
            }
            let tri = if item.pulse_phase < 0.5 {
                f64::from(item.pulse_phase)
            } else {
                1.0 - f64::from(item.pulse_phase)
            };
            let wave = tri + tri;
            item.size = (PULSE_SWING * wave + f64::from(item.rest_size)) as f32;
            let level = neuron_core::num::trunc_to_i32(wave * f64::from(PULSE_ALPHA_SCALE));
            let mut alpha = (level.wrapping_mul(4)).min(0xff);
            let tint = neuron_core::num::trunc_to_i32(f64::from(level) + f64::from(PULSE_BASE));
            if i32::try_from(index).ok() != Some(self.pulse_index) {
                alpha = 0xff;
            }
            let tint = tint.to_le_bytes()[0];
            let alpha = alpha.to_le_bytes()[0];
            let Some(mesh) = item.mesh.as_deref() else {
                continue;
            };
            let Some(floats) = mesh.user_floats() else {
                continue;
            };
            let mut f = floats.get();
            let t = byte_to_unit(tint);
            let a = byte_to_unit(alpha);
            match item.variant {
                0 => {
                    f[0] = 1.0;
                    f[1] = t;
                    f[2] = t;
                    f[4] = a;
                }
                1 => {
                    f[1] = 1.0;
                    f[0] = t;
                    f[2] = t;
                    f[4] = a;
                }
                2 => {
                    f[2] = 1.0;
                    f[0] = t;
                    f[1] = t;
                    f[4] = a;
                }
                3 => {
                    f[1] = 1.0;
                    f[2] = 1.0;
                    f[0] = t;
                    f[4] = a;
                }
                4 => {
                    f[0] = byte_to_unit(0xff);
                    f[1] = t;
                    f[2] = byte_to_unit(0xff);
                    f[4] = a;
                }
                5 => {
                    f[0] = byte_to_unit(0xff);
                    f[1] = byte_to_unit(0xff);
                    f[2] = t;
                    f[4] = a;
                }
                6 => {
                    set_colour(mesh, [tint, tint, tint, alpha]);
                    continue;
                }
                _ => continue,
            }
            floats.set(f);
        }
    }

    /// `DrawJumpLinks`: at depth 0 with the lines' state, a band of width
    /// 0.005 between each link's stars, a plain link blue fading to clear,
    /// one on a route in the palette's orange, clear at the edges.
    pub(super) fn draw_jump_links(&self, host: &mut dyn DrawHost) {
        let mut vertices = Vec::with_capacity(self.jump_links.len() * 12);
        for link in &self.jump_links {
            let position = |i: usize| {
                self.items[i].mesh.as_deref().map_or([0.0; 3], |m| {
                    let p = m.position();
                    [p.x, p.y, p.z]
                })
            };
            let (from, to) = (position(link.from), position(link.to));
            match link.kind {
                0 => vertices.extend(band_vertices(
                    from,
                    to,
                    [0x00, 0x40, 0x80, 0xff],
                    [0x00, 0x10, 0x20, 0x00],
                    LINK_WIDTH,
                )),
                1 | 2 => {
                    let centre = palette::ORANGE.to_le_bytes();
                    let mut edge = centre;
                    edge[3] = 0;
                    vertices.extend(band_vertices(from, to, centre, edge, LINK_WIDTH));
                }
                _ => {}
            }
        }
        let Some(imm) = host.immediate() else {
            return;
        };
        imm.bind_modelview(&Transform::new(
            Matrix::IDENTITY,
            Vector::new(0.0, 0.0, 0.0),
        ));
        imm.disable(capability::LIGHTING);
        imm.disable(capability::DEPTH_TEST);
        imm.disable(capability::CULL_FACE);
        imm.disable(capability::TEXTURE_2D);
        imm.enable(capability::BLEND);
        imm.set_blend_func(BLEND_SRC_ALPHA, BLEND_INV_SRC_ALPHA);
        imm.begin(primitive::TRIANGLES);
        for (pos, rgba) in vertices {
            imm.color4ubv(rgba);
            imm.vertex(pos[0], pos[1], pos[2]);
        }
        imm.end();
    }

    /// `EnterUniverseView`'s marker: the player's marker onto the star of
    /// the player's system.
    pub fn player_marker_to_star(&mut self, player_system: u32) {
        let Some(player) = self.player_item else {
            return;
        };
        if let Some(star) = self
            .items
            .iter()
            .position(|i| i.kind == 0 && i.system == player_system)
        {
            self.items[player].position = self.items[star].position;
        }
    }

    /// The star of `system` (`Items` with `System == Pending`), if any.
    pub fn has_star(&self, system: u32) -> bool {
        self.items.iter().any(|i| i.kind == 0 && i.system == system)
    }

    /// `Draw`'s view-switch fade: the zoomed map again at the ease's alpha
    /// (`ftol(ease * 255)`'s byte), white, then put back to opaque white.
    pub fn draw_switch_fade(&self, host: &mut dyn DrawHost, ease: f32) {
        let Some(mesh) = self.zoomed.as_deref() else {
            return;
        };
        let Some(view) = self.view else {
            return;
        };
        let whole = neuron_core::num::trunc_to_i32(f64::from(ease) * 255.0);
        let alpha = byte_to_unit(whole.to_le_bytes()[0]);
        if let Some(floats) = mesh.user_floats() {
            let mut f = floats.get();
            f[0] = 1.0;
            f[1] = 1.0;
            f[2] = 1.0;
            f[4] = alpha;
            floats.set(f);
        }
        host.window_view(Some(view));
        host.submit_mesh(
            mesh,
            neuron_client::ui::tree::MeshPass::Render {
                flags: super::MAP_FLAGS,
            },
        );
        host.window_view(None);
        if let Some(floats) = mesh.user_floats() {
            let mut f = floats.get();
            f[0] = 1.0;
            f[1] = 1.0;
            f[2] = 1.0;
            f[4] = 1.0;
            floats.set(f);
        }
    }
}
