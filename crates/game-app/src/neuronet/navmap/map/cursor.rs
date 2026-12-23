//! The map under the cursor (D1170): `MapPointUnderCursor`,
//! `CursorMapFraction` and `ItemAt` (`nn_navmap_update.cpp:696`, `:825`,
//! `nn_navmap_input.cpp:708`), through the map's own camera.

use neuron_client::engine::ui_host::window_camera;
use neuron_client::ui::camera::Camera;

use super::MapState;

/// `kNavMapPlaneDepth`: the map's plane on the camera ray.
const PLANE_DEPTH: f64 = -0.55;
/// `kNavMapSystemPickScale`, `kNavMapPickMargin`.
const SYSTEM_PICK_SCALE: f32 = 1.5;
pub(super) const PICK_MARGIN: f32 = 1.05;

impl MapState {
    /// `ScreenRect`'s test of the cursor: inside `[min, min + size)`.
    pub fn cursor_inside(&self, cursor: (i32, i32)) -> bool {
        let dx = f64::from(cursor.0) - f64::from(self.screen_rect_min[0]);
        let dy = (f64::from(cursor.1) - f64::from(self.screen_rect_min[1])) as f32;
        if dx.partial_cmp(&0.0).is_none_or(|o| o.is_lt())
            || dy.partial_cmp(&0.0).is_none_or(|o| o.is_lt())
        {
            return false;
        }
        dx < f64::from(self.screen_rect_size[0]) && dy < self.screen_rect_size[1]
    }

    /// The map's camera (`Camera`) as `Update` last set it.
    fn map_camera(&self, scene: &Camera) -> Option<Camera> {
        self.view.map(|view| window_camera(scene.surface, &view))
    }

    /// The camera ray under the cursor scaled to the map's plane.
    fn plane_point(&self, scene: &Camera, cursor: (i32, i32)) -> Option<(f64, f64)> {
        let camera = self.map_camera(scene)?;
        let ray = camera.unproject(cursor.0 as f32, cursor.1 as f32);
        let k = PLANE_DEPTH / f64::from(ray.z);
        Some((f64::from(ray.x) * k, f64::from(ray.y) * k))
    }

    /// `MapPointUnderCursor`: the cursor's point on the map in map units
    /// (y 0), `None` outside `ScreenRect`. Zoomed in, the point is taken
    /// in the zoomed frame less the pan.
    pub fn map_point_under_cursor(
        &self,
        scene: &Camera,
        cursor: (i32, i32),
        view_mode: i32,
    ) -> Option<[f32; 3]> {
        if !self.cursor_inside(cursor) {
            return None;
        }
        let size = self.map_size;
        let ext_x = f64::from(self.map_extent_x);
        let ext_z = f64::from(self.map_extent_z);
        if view_mode == 1 || view_mode == 0 {
            let (a, b) = self.plane_point(scene, cursor)?;
            let v = (-(b / (f64::from(size[1]) * 0.5))) as f32;
            return Some([
                (a / (f64::from(size[0]) * 0.5) * ext_x) as f32,
                0.0,
                (f64::from(v) * ext_z) as f32,
            ]);
        }
        if view_mode != 2 {
            return None;
        }
        let (a, b) = self.plane_point(scene, cursor)?;
        let b = b as f32;
        let u = a / (f64::from(size[0]) * 0.5) * 0.5 + 0.5;
        let v = -1.0 / (f64::from(size[1]) * 0.5) * f64::from(b) * 0.5 + 0.5;
        let inv_zoom = 1.0 / f64::from(self.zoom_scale);
        let zoomed_x = (f64::from(size[0]) * inv_zoom) as f32;
        let zoomed_y = (f64::from(size[1]) * inv_zoom) as f32;
        let frac_x = (u * f64::from(zoomed_x)) as f32;
        let half_zoomed_y = (f64::from(zoomed_y) * 0.5) as f32;
        let local_x = f64::from(frac_x) - f64::from(zoomed_x) * 0.5;
        let local_y = (v * f64::from(zoomed_y) - f64::from(half_zoomed_y)) as f32;
        let neg_pan_y = -self.pan_offset[1];
        let panned_x = local_x - f64::from(self.pan_offset[0]);
        let panned_y = f64::from(local_y) - f64::from(neg_pan_y);
        let half_y = (f64::from(size[1]) * 0.5) as f32;
        let sum_x = (f64::from(size[0]) * 0.5 + panned_x) as f32;
        let sum_y = f64::from(half_y) + panned_y;
        let frac_y = sum_y / f64::from(size[1]);
        Some([
            ((f64::from(sum_x) / f64::from(size[0]) * 2.0 - 1.0) * ext_x) as f32,
            0.0,
            ((frac_y * 2.0 - 1.0) * ext_z) as f32,
        ])
    }

    /// `CursorMapFraction`: the cursor as fractions of the map frame (u
    /// right, v up), `None` outside `ScreenRect`.
    pub fn cursor_map_fraction(&self, scene: &Camera, cursor: (i32, i32)) -> Option<(f32, f32)> {
        if !self.cursor_inside(cursor) {
            return None;
        }
        let (ray_x, ray_y) = self.plane_point(scene, cursor)?;
        let ray_y = ray_y as f32;
        let size = self.map_size;
        let u = (ray_x / (f64::from(size[0]) * 0.5)) as f32;
        let v = (-(f64::from(ray_y) / (f64::from(size[1]) * 0.5))) as f32;
        Some((
            (f64::from(u) * 0.5 + 0.5) as f32,
            (f64::from(v) * 0.5 + 0.5) as f32,
        ))
    }

    /// `ItemAt`: the first shown item (the markers left out with
    /// `skip_waypoints`) within its pick radius of `pos` in the map's
    /// plane: its size (1.5 times a system's), the markers' shrinking
    /// with the zoom, the rest by `SystemScale`, times 1.05.
    pub fn item_at(&self, pos: [f32; 3], skip_waypoints: bool) -> Option<usize> {
        self.items.iter().position(|item| {
            if skip_waypoints && matches!(item.kind, 3 | 4) {
                return false;
            }
            if !item.shown {
                return false;
            }
            let dx = f64::from(pos[0]) - f64::from(item.position[0]);
            let dz = f64::from(pos[2]) - f64::from(item.position[2]);
            let dist2 = dz * dz + dx * dx;
            let mut radius = f64::from(item.size);
            if item.item_type & 4 != 0 {
                radius *= f64::from(SYSTEM_PICK_SCALE);
            }
            if matches!(item.kind, 2..=4) {
                radius /= (f64::from(self.zoom_scale) * 0.5).max(1.0);
            } else {
                radius *= f64::from(self.system_scale);
            }
            radius *= f64::from(PICK_MARGIN);
            dist2 <= radius * radius
        })
    }

    /// The zoom out (`SetProperty`'s zoom buttons in view 2): from the
    /// pan back to the whole system over 1.5 s (`kNavMapZoomOutSeconds`),
    /// towards view 1.
    pub fn zoom_out(&mut self) {
        let distance = f64::from(self.map_extent_x) / f64::from(self.zoom_scale);
        self.transition_start = self.pan_offset;
        self.zoom_distance = distance as f32;
        self.transition_delta = [
            -self.pan_offset[0],
            -self.pan_offset[1],
            (f64::from(self.map_extent_x) - distance) as f32,
        ];
        self.transition_view = 1;
        self.transition_time = 0.0;
        self.transition_duration = super::ZOOM_SECONDS;
    }

    /// `Update`'s drag: the pan moved by twice the cursor's move over the
    /// frame's pixel size times half the zoomed frame, clamped to half
    /// `MapSize` (each bound only when strictly passed).
    pub fn drag(&mut self, dx: i32, dy: i32) {
        let move_x = f64::from(dx) * 2.0 / f64::from(self.screen_rect_size[0]);
        let move_y = f64::from(dy) * 2.0 / f64::from(self.screen_rect_size[1]);
        let pan_scale = (f64::from(self.map_size[0])
            / (f64::from(self.zoom_scale) + f64::from(self.zoom_scale)))
            as f32;
        let pan_x = (move_x * f64::from(pan_scale)) as f32;
        let pan_y = move_y * f64::from(pan_scale);
        let pan_z = f64::from(pan_scale) * 0.0;
        self.pan_offset[0] = (f64::from(pan_x) + f64::from(self.pan_offset[0])) as f32;
        self.pan_offset[1] = (pan_y + f64::from(self.pan_offset[1])) as f32;
        self.pan_offset[2] = (pan_z + f64::from(self.pan_offset[2])) as f32;
        let half_x = (f64::from(self.map_size[0]) * 0.5) as f32;
        let half_y = (f64::from(self.map_size[1]) * 0.5) as f32;
        if -half_x > self.pan_offset[0] {
            self.pan_offset[0] = -half_x;
        } else if self.pan_offset[0] > half_x {
            self.pan_offset[0] = half_x;
        }
        if -half_y > self.pan_offset[1] {
            self.pan_offset[1] = -half_y;
        } else if self.pan_offset[1] > half_y {
            self.pan_offset[1] = half_y;
        }
    }
}
