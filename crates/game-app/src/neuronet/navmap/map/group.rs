//! The other members of the player's group on a remote server
//! (`nn_navmap_draw.cpp:1608` and `nn_navmap_update.cpp:601`): their
//! markers in the open system and the member under the cursor.

use neuron_client::ui::pulse::palette;
use neuron_client::ui::tree::{DrawHost, MeshPass, Ui};
use neuron_core::math::{Matrix, Transform, Vector, scale};

use super::cursor::PICK_MARGIN;
use super::lanes::ZONE_DEPTH;
use super::{ITEM_FLAGS, MapState, load, palette_bytes, set_colour};
use super::{SPACE_OBJECTS_MAT, space_object_path};
use crate::neuronet::navmap::GroupMember;

/// `kNavMapGroupMarkerMesh`.
const MARKER_MESH: &[u8] = b"NAV_playership";
/// `kNavMapGroupMarkerFactor`.
const MARKER_FACTOR: f32 = 60.0;

impl MapState {
    /// `GroupMemberAt`: the first member of the open system within the player
    /// marker's pick radius of the map point `pos`. The reference compares
    /// the point, which is in map units, with the member's place in system
    /// units.
    pub fn group_member_at(&self, pos: [f32; 3]) -> Option<&GroupMember> {
        let half = (f64::from(self.zoom_scale) * 0.5).max(1.0);
        let radius = f64::from(self.ship_marker_size) / half * f64::from(PICK_MARGIN);
        let radius2 = (radius * radius) as f32;
        self.group.iter().find(|m| {
            let d = |i: usize| f64::from(pos[i]) - f64::from(m.position[i]);
            d(0) * d(0) + d(2) * d(2) + d(1) * d(1) <= f64::from(radius2)
        })
    }

    /// The members shown in the open system, with their marker loaded at the
    /// first of them. The reference loads it in `DrawGroupMarkers`; here the
    /// draw holds the renderer, which a load needs (PT138), so the map's
    /// update does it.
    pub(in crate::neuronet::navmap) fn set_group(&mut self, ui: &mut Ui, group: Vec<GroupMember>) {
        self.group = group;
        if self.group.is_empty() || self.group_marker.is_some() {
            return;
        }
        self.group_marker = load(ui, &space_object_path(MARKER_MESH), SPACE_OBJECTS_MAT);
        if let Some(mesh) = self.group_marker.as_deref() {
            set_colour(mesh, palette_bytes(palette::GREEN));
        }
    }

    /// `DrawGroupMarkers`: a marker for each member in the open system, of the
    /// player marker's size over the zoom (eased while a transition runs).
    pub(in crate::neuronet::navmap) fn draw_group(
        &mut self,
        host: &mut dyn DrawHost,
        transition: bool,
    ) {
        if self.group.is_empty() {
            return;
        }
        let frame = self.zone_frame();
        let ship = f64::from(self.ship_marker_size);
        let extent = f64::from(self.map_extent_x);
        let size = if transition {
            let at = |distance: f64| ship / (extent / distance * 0.5).max(1.0);
            let start = at(f64::from(self.zoom_distance));
            let end = at(f64::from(self.transition_delta[2]) + f64::from(self.zoom_distance));
            (end - start) * f64::from(self.transition_ease) + start
        } else {
            ship / (f64::from(self.zoom_scale) * 0.5).max(1.0)
        };
        let extent_z = f64::from(self.map_extent_z);
        let frame_x = f64::from(frame.1[0]);
        let factor = (size / (extent_z + extent_z) * frame_x * f64::from(MARKER_FACTOR)) as f32;
        let map_scale = f64::from(self.system_scale);
        for member in &self.group {
            let point = member.position.map(|v| (map_scale * f64::from(v)) as f32);
            let [x, y, _] = self.project_to_frame(&frame, point);
            if let Some(mesh) = self.group_marker.as_deref_mut() {
                mesh.set_transform(Transform::new(
                    scale(&Matrix::IDENTITY, factor),
                    Vector::new(x, y, ZONE_DEPTH),
                ));
                host.submit_mesh(&*mesh, MeshPass::Render { flags: ITEM_FLAGS });
            }
        }
    }
}
