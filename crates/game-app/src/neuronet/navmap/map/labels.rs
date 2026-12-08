//! The system view's labels (PT22's third part, D1170): `DrawLabels`,
//! `EnsureItemLabel`, `DrawItemLabel`, `PlaceLabel` and `LabelRectFits`
//! (`nn_navmap_draw.cpp:1219-1606`). Each named, shown object takes its
//! name under its marker, in three passes by type, nudged clear of the
//! labels placed before it; in the system view a label that finds no spot
//! marks the labels it would have overlapped, which then show a `*`.

use neuron_client::text::font::FontId;
use neuron_client::text::font::string::DrawOrigin;
use neuron_client::ui::controls::text_control::{ControlText, FontText};
use neuron_client::ui::controls::text_win::{text_extent, text_point};
use neuron_client::ui::immediate::capability;
use neuron_client::ui::pulse::palette;
use neuron_client::ui::tree::{DrawHost, Ui};
use neuron_client::ui::widescreen::equivalent_surface_width;
use neuron_core::math::Vector;

use super::MapState;

/// `kNavMapLabelHeightScale`, `kNavMapLabelHeightFactor`.
const HEIGHT_SCALE: f32 = 33.333_336;
const HEIGHT_FACTOR: f32 = 0.018;
/// `kNavMapLabelFrameX`, `kNavMapLabelFrameY`: the label frame's half
/// width and height.
const FRAME_X: f32 = 0.2;
const FRAME_Y: f32 = 0.18;
/// `kNavMapLabelLift`, `kNavMapLabelBack`, `kNavMapLabelBoxH`.
const LIFT: f32 = 0.05;
const BACK: f32 = 0.1;
const BOX_H: f32 = 0.03;
/// `kNavMapLabelRectX`, `kNavMapLabelRectW`.
const RECT_X: f64 = 0.9;
const RECT_W: f64 = 1.2;
/// `kNavMapLabelReserve`: a placed label's spot, times its size.
const RESERVE: f32 = 1.4;
/// The label frame's bounds (`kNavMapLabelMaxRight`, `kNavMapLabelMinLeft`,
/// `kNavMapLabelMaxDrop`, `kNavMapLabelMinTop`).
const MAX_RIGHT: f32 = 0.21;
const MIN_LEFT: f32 = -0.21;
const MAX_DROP: f32 = 0.192;
const MIN_TOP: f32 = -0.198;
/// The three passes' type masks: planets first, then 0xc40, then
/// 0x200101.
const PASS_MASKS: [u32; 3] = [2, 0xc40, 0x20_0101];
/// `GetIdsStringWWithRawFallback(.., 0x80)`: the most characters kept.
const NAME_CAPACITY: usize = 0x7f;

/// One spot a label took (`FNavMapLabelRect`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct LabelRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    /// The label's item.
    pub item: usize,
}

/// The label font's name by the 4:3 width of the surface (the port's
/// Hor+ build: by range).
fn font_name(width: i32) -> &'static [u8] {
    if width >= 0x640 {
        b"NavMap1600"
    } else if width >= 0x480 {
        b"NavMap1280"
    } else if width >= 0x400 {
        b"NavMap1024"
    } else {
        b"NavMap800"
    }
}

/// `GetIdsStringWWithRawFallback(ids, name, 0x80)`.
fn item_name(ui: &Ui, ids: i32) -> Vec<u16> {
    let mut name = ui.ids_string(ids.cast_unsigned());
    name.truncate(NAME_CAPACITY);
    name
}

/// `IFont::MeasureString`'s width, read unsigned (0 without the font).
fn measure(ui: &mut Ui, font: Option<FontId>, text: &[u16]) -> f32 {
    let width = match (ui.fonts.as_mut(), font) {
        (Some(sys), Some(id)) => sys
            .font_cx(id)
            .map_or(0, |(f, mut cx)| f.measure_string(&mut cx, Some(text)).0),
        _ => 0,
    };
    width.cast_unsigned() as f32
}

impl MapState {
    /// `DrawLabels`: none in the filter modes 4, 6 and 7; otherwise the
    /// last frame's spots dropped, lighting and the depth test off, the
    /// font by the surface's width, the idle colour (fading with a
    /// transition into this view), every label uncrowded in the zoomed
    /// view, then the named, shown objects in three passes by type.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_labels(
        &mut self,
        ui: &mut Ui,
        host: &mut dyn DrawHost,
        filter_mode: i32,
        view_mode: i32,
        transition: bool,
        transition_view: i32,
        transition_ease: f32,
    ) {
        if matches!(filter_mode, 4 | 6 | 7) {
            return;
        }
        self.label_rects.clear();
        if let Some(imm) = host.immediate() {
            imm.disable(capability::LIGHTING);
            imm.disable(capability::DEPTH_TEST);
        }
        let width =
            neuron_core::num::trunc_to_i32(equivalent_surface_width(&ui.camera.surface) + 0.5);
        let font = ui
            .fonts
            .as_ref()
            .and_then(|f| f.find_font(font_name(width)));
        let mut colour = palette::IDLE.to_le_bytes();
        if transition && (transition_view == 0 || view_mode == transition_view) {
            let fade = (1.0 - f64::from(transition_ease)) * 255.0;
            colour[3] = neuron_core::num::trunc_to_i32(fade) as u8;
        }
        if let Some(sys) = ui.fonts.as_mut() {
            sys.atlas.draw_color = u32::from_le_bytes(colour);
        }
        let zoomed = (view_mode != 1 && view_mode != 0) || (transition && transition_view == 2);
        if zoomed {
            for item in &mut self.items {
                item.label_crowded = false;
            }
        }
        for mask in PASS_MASKS {
            for index in 0..self.items.len() {
                let item = &self.items[index];
                if item.strid_name == 0
                    || !item.shown
                    || item.kind != 0
                    || item.item_type & mask == 0
                {
                    continue;
                }
                self.ensure_label(ui, font, index);
                self.draw_label(ui, host, font, index, zoomed);
            }
        }
    }

    /// `EnsureItemLabel`: a new label in the font at the labels' depth with
    /// the name and its width; or, when its crowded flag changed, the name
    /// again with a `*` in front while crowded.
    fn ensure_label(&mut self, ui: &mut Ui, font: Option<FontId>, index: usize) {
        let depth = self.label_depth;
        let item = &mut self.items[index];
        let Some(label) = item.label.as_mut() else {
            let mut label = FontText::default();
            label.set_font(ui, font);
            label.set_scale(ui, 1.0, depth);
            let name = item_name(ui, item.strid_name);
            label.set_text(ui, Some(&name));
            item.label_width = measure(ui, font, &name);
            item.label = Some(label);
            return;
        };
        if item.label_crowded == item.label_starred {
            return;
        }
        item.label_starred = item.label_crowded;
        let name = item_name(ui, item.strid_name);
        let text: Vec<u16> = if item.label_starred {
            [&[u16::from(b'*')][..], &name].concat()
        } else {
            name
        };
        label.set_text(ui, Some(&text));
        item.label_width = measure(ui, font, &text);
    }

    /// `DrawItemLabel`: the label's size (the font's fixed height, the
    /// width over the surface's), its place under the item in the label
    /// frame (from the extents, or through the zoomed frame), nudged clear
    /// of the others ([`Self::place_label`]); unplaced in the system view
    /// it marks the placed labels it overlaps crowded. Placed, it is drawn
    /// at its point projected through the Win3D camera, 0.05 higher.
    fn draw_label(
        &mut self,
        ui: &mut Ui,
        host: &mut dyn DrawHost,
        font: Option<FontId>,
        index: usize,
        zoomed: bool,
    ) {
        let fixed_height = match (ui.fonts.as_mut(), font) {
            (Some(sys), Some(id)) => sys.font_cx(id).map_or(0.0, |(f, _)| f.fixed_height()),
            _ => 0.0,
        };
        let height =
            (f64::from(fixed_height) * f64::from(HEIGHT_SCALE) * f64::from(HEIGHT_FACTOR)) as f32;
        let width_ext =
            f64::from(self.items[index].label_width) / equivalent_surface_width(&ui.camera.surface);
        let width = width_ext as f32;
        let depth = self.label_depth;
        let position = self.items[index].position;
        let (mut x, mut y);
        if zoomed {
            let zoom = f64::from(self.zoom_scale);
            let size = self.map_size;
            let half0 = size[0] * 0.5;
            let half1 = size[1] * 0.5;
            let zoom_m1 = zoom - 1.0;
            let zoom_m1_f = zoom_m1 as f32;
            let term0 = (zoom_m1 * f64::from(half0)) as f32;
            let term1 = f64::from(zoom_m1_f) * f64::from(half1);
            let base0 = (f64::from(-half0) - f64::from(term0)) as f32;
            let base1 = (f64::from(-half1) - term1) as f32;
            let pan0 = (f64::from(self.pan_offset[0]) * zoom) as f32;
            let pan1 = (f64::from(self.pan_offset[1]) * zoom) as f32;
            let origin_x = (f64::from(pan0) + f64::from(base0)) as f32;
            let origin_y = (f64::from(pan1) + f64::from(base1)) as f32;
            let size_x = (f64::from(size[0]) * zoom) as f32;
            let size_y = (f64::from(size[1]) * zoom) as f32;
            let ext_x = f64::from(self.map_extent_x);
            let ext_z = f64::from(self.map_extent_z);
            let frame_x = (f64::from(position[0]) + ext_x) / (ext_x + ext_x) * f64::from(size_x);
            let frame_y =
                (1.0 - (f64::from(position[2]) + ext_z) / (ext_z + ext_z)) * f64::from(size_y);
            let point_x = (f64::from(origin_x) + frame_x) as f32;
            let point_y = f64::from(origin_y) + frame_y;
            let screen_x = f64::from(point_x) / f64::from(size[0] * 0.5);
            let frame_y_f = (-(point_y / f64::from(size[1] * 0.5))) as f32;
            x = (screen_x * f64::from(FRAME_X) - width_ext * 0.5) as f32;
            y = (-(f64::from(frame_y_f) * f64::from(FRAME_Y))) as f32;
        } else {
            let x0 =
                (f64::from(position[0]) / f64::from(self.map_extent_x) * f64::from(FRAME_X)) as f32;
            let y0 = f64::from(position[2]) / f64::from(self.map_extent_z) * f64::from(FRAME_Y);
            x = (f64::from(x0) - width_ext * 0.5) as f32;
            y = (-y0) as f32;
        }
        if !self.place_label(ui, &mut x, &mut y, width, height, index) {
            if zoomed {
                return;
            }
            let rect_x = (f64::from(x) * RECT_X) as f32;
            let rect_w = (f64::from(width) * RECT_W) as f32;
            for rect in &self.label_rects {
                if f64::from(rect.w) + f64::from(rect.x) < f64::from(rect_x)
                    || f64::from(rect_x) + f64::from(rect_w) < f64::from(rect.x)
                    || f64::from(rect.h) + f64::from(rect.y) < f64::from(y)
                    || f64::from(y) + f64::from(height) < f64::from(rect.y)
                {
                    continue;
                }
                self.items[rect.item].label_crowded = true;
            }
            return;
        }
        let (box_w, box_h) = text_extent(ui, 1.0, BOX_H, depth);
        let lifted_y = (f64::from(y) + f64::from(LIFT)) as f32;
        let (ox, oy) = if zoomed {
            let front = Vector::new(x, lifted_y, (f64::from(depth) - f64::from(LIFT)) as f32);
            let back = Vector::new(x, lifted_y, (f64::from(depth) + f64::from(BACK)) as f32);
            (text_point(ui, front).0, text_point(ui, back).1)
        } else {
            text_point(ui, Vector::new(x, lifted_y, depth))
        };
        let origin = DrawOrigin {
            x: ox,
            y: oy,
            width: box_w,
            height: box_h,
            h_mode: 0,
            v_mode: 0,
        };
        if let Some(label) = self.items[index].label.as_mut() {
            label.draw_children(ui, host, origin, 0.0, 0.0);
        }
    }

    /// `PlaceLabel`: where it is, or nudged by 0 to 14 pixels up, down,
    /// right, left and along the diagonals, the first spot
    /// [`Self::label_rect_fits`] takes; the spot is reserved at 1.4 times
    /// the label's size.
    fn place_label(
        &mut self,
        ui: &Ui,
        x: &mut f32,
        y: &mut f32,
        w: f32,
        h: f32,
        item: usize,
    ) -> bool {
        let mut placed = self.label_rect_fits(*x, *y, w, h);
        if !placed {
            let inv_width = (1.0 / equivalent_surface_width(&ui.camera.surface)) as f32;
            let inv_height = (1.0 / f64::from(ui.camera.surface.height)) as f32;
            let mut step = 0;
            while step < 15 && !placed {
                let s = f64::from(step);
                let dy = (f64::from(inv_height) * s) as f32;
                let dx = (s * f64::from(inv_width)) as f32;
                let up = (f64::from(dy) + f64::from(*y)) as f32;
                let down = (f64::from(*y) - f64::from(dy)) as f32;
                let right = (f64::from(dx) + f64::from(*x)) as f32;
                let left = (f64::from(*x) - f64::from(dx)) as f32;
                let candidates = [
                    (*x, up),
                    (*x, down),
                    (right, *y),
                    (left, *y),
                    (right, up),
                    (left, down),
                    (right, down),
                    (left, up),
                ];
                if let Some(&(cx, cy)) = candidates
                    .iter()
                    .find(|&&(cx, cy)| self.label_rect_fits(cx, cy, w, h))
                {
                    *x = cx;
                    *y = cy;
                    placed = true;
                }
                step += 1;
            }
            if !placed {
                return false;
            }
        }
        self.label_rects.push(LabelRect {
            x: *x,
            y: *y,
            w: (f64::from(w) * f64::from(RESERVE)) as f32,
            h: (f64::from(h) * f64::from(RESERVE)) as f32,
            item,
        });
        true
    }

    /// `LabelRectFits`: the spot (x times 0.9, w times 1.2) inside the
    /// label frame and clear of every reserved one.
    fn label_rect_fits(&self, x: f32, y: f32, w: f32, h: f32) -> bool {
        let left = (f64::from(x) * RECT_X) as f32;
        let right = (f64::from(left) + f64::from(w) * RECT_W) as f32;
        if right > MAX_RIGHT || left < MIN_LEFT {
            return false;
        }
        if f64::from(h) - f64::from(y) > f64::from(MAX_DROP) {
            return false;
        }
        if -f64::from(y) < f64::from(MIN_TOP) {
            return false;
        }
        for rect in &self.label_rects {
            if f64::from(rect.w) + f64::from(rect.x) < f64::from(left) {
                continue;
            }
            if rect.x > right {
                continue;
            }
            if f64::from(rect.y) + f64::from(rect.h) < f64::from(y) {
                continue;
            }
            // Fails unless it ends above the spot (unordered fails too).
            if (f64::from(y) + f64::from(h)).partial_cmp(&f64::from(rect.y))
                != Some(std::cmp::Ordering::Less)
            {
                return false;
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state_with(rects: &[(f32, f32, f32, f32)]) -> MapState {
        MapState {
            label_rects: rects
                .iter()
                .map(|&(x, y, w, h)| LabelRect {
                    x,
                    y,
                    w,
                    h,
                    item: 0,
                })
                .collect(),
            ..MapState::default()
        }
    }

    /// The font by the 4:3 width.
    #[test]
    fn the_label_font_follows_the_surface_width() {
        assert_eq!(font_name(800), b"NavMap800");
        assert_eq!(font_name(1024), b"NavMap1024");
        assert_eq!(font_name(1152), b"NavMap1280");
        assert_eq!(font_name(1280), b"NavMap1280");
        assert_eq!(font_name(1600), b"NavMap1600");
    }

    /// A spot fits inside the frame and clear of the others; one that
    /// would overlap a reserved spot (not ending above it) does not.
    #[test]
    fn a_label_fits_inside_the_frame_and_clear_of_the_others() {
        let empty = state_with(&[]);
        assert!(empty.label_rect_fits(0.0, 0.0, 0.05, 0.02));
        // Past the right edge: 0.9 x + 1.2 w over 0.21.
        assert!(!empty.label_rect_fits(0.2, 0.0, 0.05, 0.02));
        // Past the left edge.
        assert!(!empty.label_rect_fits(-0.25, 0.0, 0.05, 0.02));
        // Too low (h - y over 0.192), too high (-y under -0.198).
        assert!(!empty.label_rect_fits(0.0, -0.18, 0.05, 0.02));
        assert!(!empty.label_rect_fits(0.0, 0.2, 0.05, 0.02));
        let taken = state_with(&[(0.0, 0.0, 0.07, 0.028)]);
        assert!(!taken.label_rect_fits(0.01, 0.01, 0.05, 0.02));
        // Ending above the reserved spot.
        assert!(taken.label_rect_fits(0.01, -0.05, 0.05, 0.02));
        // Right of it.
        assert!(taken.label_rect_fits(0.1, 0.0, 0.05, 0.02));
    }

    /// A taken spot nudges the label to the first free one, which is
    /// reserved at 1.4 times its size.
    #[test]
    fn a_crowded_label_is_nudged_and_its_spot_reserved() {
        let ui = Ui::new(neuron_client::ui::widescreen::Surface::new(1024, 768));
        let mut state = state_with(&[(0.0, 0.0, 0.07, 0.005)]);
        let (mut x, mut y) = (0.01f32, 0.0f32);
        assert!(state.place_label(&ui, &mut x, &mut y, 0.05, 0.005, 3));
        // Up first: 4 pixels of 768 clear the spot's 0.005.
        assert_eq!(y, (4.0f64 * f64::from((1.0f64 / 768.0) as f32)) as f32);
        assert_eq!(x, 0.01);
        let rect = *state.label_rects.last().unwrap();
        assert_eq!((rect.x, rect.y, rect.item), (x, y, 3));
        assert_eq!(rect.w, (f64::from(0.05f32) * f64::from(RESERVE)) as f32);
        // Nowhere to go: a spot covering the frame.
        let mut full = state_with(&[(-0.3, -0.3, 0.6, 0.6)]);
        let (mut x, mut y) = (0.0f32, 0.0f32);
        assert!(!full.place_label(&ui, &mut x, &mut y, 0.05, 0.02, 0));
        assert_eq!(full.label_rects.len(), 1);
    }
}
