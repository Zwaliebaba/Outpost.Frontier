//! The route lines (D1170): `DrawRouteLines` (`nn_navmap_draw.cpp:1122`).
//! In a system, once the map has drawn, the player's waypoints are joined
//! by orange bands from the player's marker through each shown marker in
//! turn, and the best path's markers the same way at the jump links'
//! width, all with the waypath texture.

use neuron_client::ui::immediate::{capability, primitive};
use neuron_client::ui::pulse::palette;
use neuron_client::ui::tree::{DrawHost, Ui};
use neuron_core::math::{Matrix, Transform, Vector};

use super::MapState;
use super::lanes::{BLEND_INV_SRC_ALPHA, BLEND_SRC_ALPHA, BandVertex};
use super::universe::{LINK_WIDTH, band_vertices};

/// `kNavMapRouteWidth`: the waypoints' band half width.
const ROUTE_WIDTH: f32 = 0.0035;
/// `NavMapDrawTexturedBand`'s texture coordinates, in the band's order.
const BAND_UVS: [[f32; 2]; 6] = [
    [0.5, 0.0],
    [1.0, 0.0],
    [0.5, 1.0],
    [0.5, 1.0],
    [1.0, 1.0],
    [1.0, 0.0],
];

/// What `DrawRouteLines` reads of the client each frame: the player's
/// waypoint count, the best path's count, and whether the map shows the
/// player's system.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RouteInput {
    pub waypoints: usize,
    pub best_path: usize,
    pub player_system_shown: bool,
}

/// `NavMapDrawTexturedBand`: the band's twelve corners with their
/// texture coordinates, u 0.5 on the line and 1 at the edges, v 0 at the
/// start and 1 at the end.
pub(super) fn textured_band(
    from: [f32; 3],
    to: [f32; 3],
    centre: [u8; 4],
    edge: [u8; 4],
    width: f32,
) -> Vec<BandVertex> {
    band_vertices(from, to, centre, edge, width)
        .into_iter()
        .zip(BAND_UVS.iter().cycle())
        .map(|((pos, rgba), &uv)| BandVertex { pos, rgba, uv })
        .collect()
}

impl MapState {
    /// The legs of `DrawRouteLines`: for the waypoints (`best_path`
    /// false) and the best path, the marker pairs a band joins, the first
    /// leg from the player's marker (a waypoint's only in the player's
    /// system), then each pair of neighbours when both are shown.
    pub(super) fn route_legs(&self, input: &RouteInput, best_path: bool) -> Vec<(usize, usize)> {
        let (slots, count) = if best_path {
            (&self.best_path_items, input.best_path)
        } else {
            (&self.waypoint_items, input.waypoints)
        };
        let shown = |slot: Option<usize>| slot.filter(|&i| self.items[i].shown);
        let mut legs = Vec::new();
        if let Some(first) = slots.first().copied().flatten()
            && count > 0
            && self.items[first].shown
            && (best_path || input.player_system_shown)
            && let Some(player) = self.player_item
        {
            legs.push((player, first));
        }
        for index in 0..count.saturating_sub(1).min(slots.len().saturating_sub(1)) {
            if let (Some(from), Some(to)) = (shown(slots[index]), shown(slots[index + 1])) {
                legs.push((from, to));
            }
        }
        legs
    }

    /// `DrawRouteLines`: nothing before the first draw or on the universe
    /// view; else the waypoints' and the best path's bands with the
    /// waypath texture, orange on the line and clear at the edges.
    pub(super) fn draw_route_lines(
        &mut self,
        ui: &mut Ui,
        host: &mut dyn DrawHost,
        view_mode: i32,
        drawn_once: bool,
    ) {
        if !drawn_once || view_mode == 0 {
            return;
        }
        let input = self.route_input;
        let centre = palette::ORANGE.to_le_bytes();
        let mut edge = centre;
        edge[3] = 0;
        let position = |i: usize| {
            self.items[i].mesh.as_deref().map_or([0.0; 3], |m| {
                let p = m.position();
                [p.x, p.y, p.z]
            })
        };
        let mut bands = Vec::new();
        for (best_path, width) in [(false, ROUTE_WIDTH), (true, LINK_WIDTH)] {
            for (from, to) in self.route_legs(&input, best_path) {
                bands.extend(textured_band(
                    position(from),
                    position(to),
                    centre,
                    edge,
                    width,
                ));
            }
        }
        self.ensure_shapes(ui, host);
        let shape = self
            .shapes
            .as_ref()
            .and_then(|db| db.find(b"nav_waypathtexture"))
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
            Vector::new(0.0, 0.0, 0.0),
        ));
        imm.disable(capability::LIGHTING);
        imm.disable(capability::DEPTH_TEST);
        imm.disable(capability::CULL_FACE);
        imm.disable(capability::TEXTURE_2D);
        imm.enable(capability::BLEND);
        imm.set_blend_func(BLEND_SRC_ALPHA, BLEND_INV_SRC_ALPHA);
        imm.bind_texture(texture);
        imm.color4ubv([0xff; 4]);
        imm.begin(primitive::TRIANGLES);
        for v in &bands {
            imm.color4ubv(v.rgba);
            imm.tex_coord(v.uv[0], v.uv[1]);
            imm.vertex(v.pos[0], v.pos[1], v.pos[2]);
        }
        imm.end();
    }
}
