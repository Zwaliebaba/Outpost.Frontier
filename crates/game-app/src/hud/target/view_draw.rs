//! The target view's draw (`HUD_Target::Slot14`,
//! `hud_target_panel.cpp:721-828`) on the Win3D immediate-mode layer: the
//! wire sphere of a view drawn as one (`Win3DDrawWireSphere`), the scan
//! sweep over the view's hardpoints while the scanner is open
//! (`HudTarget::DrawScanSweep`, `NextHardpointScreenPos`) and the bracket
//! round the flashing sub-target (`FHudSubTargetFlash::Draw`,
//! `DrawBracket`).
//!
//! The coloured part cache (`ColourViewParts`, `PartCacheDraw`), which
//! draws a view that is not a wire sphere, is [`super::part_cache`].

use neuron_client::ui::camera::Camera;
use neuron_client::ui::immediate::{Immediate, capability, primitive};
use neuron_client::ui::win3d_immediate::sphere_points;
use neuron_core::math::{Transform, Vector};
use neuron_core::num::trunc_to_i32;

/// `kSweepStep`: the seconds the sweep takes from one hardpoint to the
/// next.
const SWEEP_STEP: f32 = 0.3;
/// `kSweepRate`: `1 / kSweepStep`.
const SWEEP_RATE: f32 = 3.333_333_3;
/// `kSweepRound`.
const SWEEP_ROUND: f32 = 0.49999;
/// The trail's length.
const SWEEP_TRAIL: usize = 10;
/// `kFlashExponent`.
const FLASH_EXPONENT: f32 = 7.0;
/// `FHudSubTargetFlash`'s constants: `Duration`, `BaseSize`, `CornerFrac`,
/// `TickFrac`, `TickLenFrac` and `Color`.
pub const FLASH_DURATION: f32 = 0.6;
const FLASH_BASE_SIZE: f32 = 16.0;
const CORNER_FRAC: f32 = 0.227_272_73;
const TICK_FRAC: f32 = 0.272_727_28;
const TICK_LEN_FRAC: f32 = 0.363_636_37;
const FLASH_COLOUR: [u8; 3] = [0xff, 0, 0];
/// `Win3DDrawWireSphere`'s grid in `Slot14`.
const SPHERE_GRID: usize = 0x10;

fn r(v: f64) -> f32 {
    v as f32
}

fn e(v: f32) -> f64 {
    f64::from(v)
}

/// The scan sweep's state (`HardpointCursor`, `SweepTime`,
/// `bSweepRestart`, `SweepFrom`, `SweepTo`, `SweepTrail`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ScanSweep {
    /// `HardpointCursor`: the next hardpoint, reset by `Slot16`.
    pub cursor: usize,
    pub time: f32,
    pub restart: bool,
    pub from: [f32; 2],
    pub to: [f32; 2],
    /// The last points drawn, oldest first (at most ten).
    pub trail: Vec<[f32; 2]>,
}

impl ScanSweep {
    /// `NextHardpointScreenPos`: the hardpoint at the cursor (which wraps
    /// before and after the step) through the view camera, relative to its
    /// viewport, or the camera's screen centre when it does not project;
    /// `out` is left as it was when the hardpoint is not found.
    fn next_hardpoint(
        &mut self,
        camera: &Camera,
        hardpoints: &[Option<Vector>],
        out: &mut [f32; 2],
    ) {
        let count = hardpoints.len();
        if self.cursor >= count {
            self.cursor = 0;
        }
        let index = self.cursor;
        self.cursor = index + 1;
        if self.cursor >= count {
            self.cursor = 0;
        }
        let Some(Some(world)) = hardpoints.get(index).copied() else {
            return;
        };
        match camera.project(world) {
            Some((x, y, _)) => {
                *out = [
                    r(e(x) - f64::from(camera.viewport[0])),
                    r(e(y) - f64::from(camera.viewport[1])),
                ];
            }
            None => *out = [camera.screen_center_x, camera.screen_center_y],
        }
    }

    /// `DrawScanSweep`: with the scanner open and hardpoints, a red
    /// crosshair moving from hardpoint to hardpoint (0.3 s each, the
    /// frame time `dt`) in the view camera's 2D box, with a fading trail of
    /// its last ten points; otherwise the sweep restarts at the next draw.
    pub fn draw(
        &mut self,
        imm: &mut dyn Immediate,
        camera: &Camera,
        hardpoints: &[Option<Vector>],
        scanner_open: bool,
        dt: f32,
    ) {
        if !scanner_open || hardpoints.is_empty() {
            self.restart = true;
            return;
        }
        if self.restart {
            self.restart = false;
            let (mut from, mut to) = (self.from, self.to);
            self.next_hardpoint(camera, hardpoints, &mut from);
            self.next_hardpoint(camera, hardpoints, &mut to);
            (self.from, self.to) = (from, to);
            self.time = 0.0;
            self.trail.clear();
        }
        self.time = r(e(dt) + e(self.time));
        while self.time >= SWEEP_STEP {
            self.time = r(e(self.time) - e(SWEEP_STEP));
            self.from = self.to;
            let mut to = self.to;
            self.next_hardpoint(camera, hardpoints, &mut to);
            self.to = to;
        }
        let t = r(e(self.time) * e(SWEEP_RATE));
        let dx = r(e(self.to[0]) - e(self.from[0]));
        let dy = r(e(self.to[1]) - e(self.from[1]));
        let px = r(e(dx) * e(t) + e(self.from[0]));
        let py = r(e(dy) * e(t) + e(self.from[1]));
        let x = r((e(px) + e(SWEEP_ROUND)).floor());
        let y = r((e(py) + e(SWEEP_ROUND)).floor());

        imm.disable(capability::TEXTURE_2D);
        imm.disable(capability::DEPTH_TEST);
        imm.set_ortho_2d_for(camera.viewport);
        imm.enable(capability::BLEND);
        imm.set_blend_func(5, 6);
        imm.color4ubv([0xff, 0, 0, 0x80]);
        imm.begin(primitive::LINES);
        let v = camera.viewport;
        #[allow(clippy::cast_precision_loss)]
        let height = (v[3] - v[1] + 1) as f32;
        #[allow(clippy::cast_precision_loss)]
        let width = (v[2] - v[0] + 1) as f32;
        imm.vertex(x, 0.0, 0.0);
        imm.vertex(x, height, 0.0);
        imm.vertex(0.0, y, 0.0);
        imm.vertex(width, y, 0.0);
        let count = i32::try_from(self.trail.len()).unwrap_or(i32::MAX);
        let step = 0x80 / (count + 1);
        #[allow(clippy::cast_precision_loss)]
        let step = step as f32;
        let mut alpha = 128.0f32;
        for point in self.trail.iter().rev() {
            alpha = r(e(alpha) - e(step));
            let a = u8::try_from(trunc_to_i32(e(alpha)) & 0xff).unwrap_or(0);
            imm.color4ubv([0xff, 0, 0, a]);
            imm.vertex(point[0], 0.0, 0.0);
            imm.vertex(point[0], height, 0.0);
            imm.vertex(0.0, point[1], 0.0);
            imm.vertex(width, point[1], 0.0);
        }
        imm.end();
        if self.trail.len() >= SWEEP_TRAIL {
            self.trail.remove(0);
        }
        self.trail.push([x, y]);
    }
}

/// `Slot14`'s wire-sphere colour: the chrome colour at 80 % per byte.
#[must_use]
pub fn wire_colour(chrome: [u8; 4]) -> [u8; 4] {
    chrome.map(|b| {
        let v = trunc_to_i32(f64::from(b) * f64::from(0.8f32));
        u8::try_from(v.clamp(0, 0xff)).unwrap_or(0xff)
    })
}

/// `Win3DDrawWireSphere(camera, xform, radius, 16, 16)`: the sphere's grid
/// points, the modelview the camera's view times `xform`, then the grid
/// (`Win3DDrawSphereGrid`: texturing off, every ring but the poles as a
/// line loop, then every column as a line strip).
pub fn draw_wire_sphere(imm: &mut dyn Immediate, view: &Transform, xform: &Transform, radius: f32) {
    let (cols, rows) = (SPHERE_GRID, SPHERE_GRID);
    let points = sphere_points(radius, cols, rows);
    imm.bind_modelview_in(view, xform);
    imm.disable(capability::TEXTURE_2D);
    for ring in 1..rows - 1 {
        imm.begin(primitive::LINE_LOOP);
        for p in &points[ring * cols..(ring + 1) * cols] {
            imm.vertex(p[0], p[1], p[2]);
        }
        imm.end();
    }
    for col in 0..cols {
        imm.begin(primitive::LINE_STRIP);
        for row in 0..rows {
            let p = points[row * cols + col];
            imm.vertex(p[0], p[1], p[2]);
        }
        imm.end();
    }
}

/// `FHudSubTargetFlash::DrawBracket`: one line list of four corner squares
/// and four inward ticks round `(px, py)`, half its size `s`.
fn draw_bracket(imm: &mut dyn Immediate, (px, py): (f32, f32), s: f32) {
    let a = r(e(s) * e(CORNER_FRAC) + e(s) * e(CORNER_FRAC));
    let b = r(e(s) * e(TICK_FRAC));
    let c = r(e(s) * e(TICK_LEN_FRAC) + e(s) * e(TICK_LEN_FRAC));
    let (px, py, s, a, b, c) = (e(px), e(py), e(s), e(a), e(b), e(c));
    imm.begin(primitive::LINES);
    let mut v = |x: f64, y: f64| imm.vertex(r(x), r(y), 0.0);
    // Top-left corner.
    v(px - s, py - s);
    v((px - s) + a, py - s);
    v((px - s) + a, py - s);
    v((px - s) + a, (py - s) + a);
    v((px - s) + a, (py - s) + a);
    v(px - s, (py - s) + a);
    v(px - s, (py - s) + a);
    v(px - s, py - s);
    // Top tick.
    v(px, (py - s) + c);
    v(px - b, py - s);
    v(px - b, py - s);
    v(b + px, py - s);
    v(b + px, py - s);
    v(px, (py - s) + c);
    // Top-right corner.
    v(s + px, py - s);
    v((px - a) + s, py - s);
    v((px - a) + s, py - s);
    v((px - a) + s, (py - s) + a);
    v((px - a) + s, (py - s) + a);
    v(s + px, (py - s) + a);
    v(s + px, (py - s) + a);
    v(s + px, py - s);
    // Right tick.
    let rx = (s + px) - c;
    v(rx, py);
    v(rx + c, py - b);
    v(rx + c, py - b);
    v(rx + c, b + py);
    v(rx + c, b + py);
    v(rx, py);
    // Bottom-right corner.
    v(s + px, s + py);
    v((px - a) + s, s + py);
    v((px - a) + s, s + py);
    v((px - a) + s, (py - a) + s);
    v((px - a) + s, (py - a) + s);
    v(s + px, (py - a) + s);
    v(s + px, (py - a) + s);
    v(s + px, s + py);
    // Bottom tick.
    let by = (s + py) - c;
    v(px, by);
    v(px + b, by + c);
    v(px + b, by + c);
    v(px - b, by + c);
    v(px - b, by + c);
    v(px, by);
    // Bottom-left corner.
    v(px - s, s + py);
    v((px - s) + a, s + py);
    v((px - s) + a, s + py);
    v((px - s) + a, (py - a) + s);
    v((px - s) + a, (py - a) + s);
    v(px - s, (py - a) + s);
    v(px - s, (py - a) + s);
    v(px - s, s + py);
    // Left tick.
    v((px - s) + c, py);
    v(px - s, py + b);
    v(px - s, py + b);
    v(px - s, py - b);
    v(px - s, py - b);
    v((px - s) + c, py);
    drop(v);
    imm.end();
}

/// `FHudSubTargetFlash::Draw` on the interface camera's box `rect`: the
/// point rounded, the bracket's size `2 ^ (7 / 0.6 * timer) * 16`, the two
/// dimmed wide brackets while the flash runs, then the bracket in full red,
/// and the interface camera put back (`Win3DApplyCamera`).
pub fn draw_flash(imm: &mut dyn Immediate, rect: [i32; 4], screen: (f32, f32), timer: f32) {
    imm.disable(capability::TEXTURE_2D);
    imm.disable(capability::DEPTH_TEST);
    imm.set_ortho_2d_for(rect);
    imm.enable(capability::BLEND);
    imm.set_blend_func(2, 4);
    #[allow(clippy::cast_precision_loss)]
    let round = |v: f32| trunc_to_i32(e(v) + 0.5) as f32;
    let at = (round(screen.0), round(screen.1));
    let size = r(2f64.powf(e(FLASH_EXPONENT) / e(FLASH_DURATION) * e(timer)) * e(FLASH_BASE_SIZE));
    let dim = |k: f64| {
        FLASH_COLOUR
            .map(|b| u8::try_from(trunc_to_i32(f64::from(b) * k).clamp(0, 0xff)).unwrap_or(0))
    };
    if timer > 0.0 {
        let [cr, cg, cb] = dim(0.25);
        imm.color3ub(cr, cg, cb);
        draw_bracket(imm, at, r(e(size) * 1.4));
        let [cr, cg, cb] = dim(0.5);
        imm.color3ub(cr, cg, cb);
        draw_bracket(imm, at, r(e(size) * 1.2));
    }
    let [cr, cg, cb] = FLASH_COLOUR;
    imm.color3ub(cr, cg, cb);
    draw_bracket(imm, at, size);
    imm.apply_interface_camera();
}

#[cfg(test)]
mod tests {
    use super::*;
    use neuron_client::ui::immediate::{Call, ImmediateLog};
    use neuron_client::ui::widescreen::Surface;

    fn vertices(calls: &[Call]) -> Vec<(f32, f32)> {
        calls
            .iter()
            .filter_map(|c| match *c {
                Call::Vertex(x, y, _) => Some((x, y)),
                _ => None,
            })
            .collect()
    }

    /// A camera at the origin looking down -z, its viewport at (100, 50).
    fn view_camera() -> Camera {
        let mut c = Camera::new(Surface::new(1024, 768));
        c.set_viewport([100, 50, 299, 249]);
        c.set_half_fov_x(35.0);
        c
    }

    #[test]
    fn a_settled_flash_draws_one_red_bracket_and_puts_the_camera_back() {
        let mut log = ImmediateLog::default();
        draw_flash(&mut log, [0, 0, 1023, 767], (200.4, 99.6), 0.0);
        let calls = &log.calls;
        assert_eq!(
            &calls[..6],
            &[
                Call::Disable(capability::TEXTURE_2D),
                Call::Disable(capability::DEPTH_TEST),
                Call::SetOrtho2DFor([0, 0, 1023, 767]),
                Call::Enable(capability::BLEND),
                Call::SetBlendFunc(2, 4),
                Call::Color3ub(0xff, 0, 0),
            ]
        );
        assert_eq!(calls[6], Call::Begin(primitive::LINES));
        let v = vertices(calls);
        assert_eq!(v.len(), 56);
        // The point rounded to (200, 100); the base size 16.
        assert_eq!(v[0], (184.0, 84.0));
        assert_eq!(v[14], (216.0, 84.0));
        assert_eq!(calls.last(), Some(&Call::ApplyInterfaceCamera));
    }

    #[test]
    fn a_running_flash_adds_two_dimmed_wider_brackets() {
        let mut log = ImmediateLog::default();
        draw_flash(&mut log, [0, 0, 1023, 767], (0.0, 0.0), 0.3);
        let colours: Vec<_> = log
            .calls
            .iter()
            .filter(|c| matches!(c, Call::Color3ub(..)))
            .collect();
        assert_eq!(
            colours,
            [
                &Call::Color3ub(63, 0, 0),
                &Call::Color3ub(127, 0, 0),
                &Call::Color3ub(0xff, 0, 0)
            ]
        );
        let v = vertices(&log.calls);
        assert_eq!(v.len(), 3 * 56);
        let size = r(2f64.powf(7.0 / f64::from(0.6f32) * f64::from(0.3f32)) * 16.0);
        assert_eq!(v[0].0, r(-f64::from(r(f64::from(size) * 1.4))));
        assert_eq!(v[2 * 56].0, -size);
    }

    #[test]
    fn the_sweep_waits_for_the_open_scanner_and_its_hardpoints() {
        let mut sweep = ScanSweep::default();
        let mut log = ImmediateLog::default();
        let camera = view_camera();
        sweep.draw(&mut log, &camera, &[Some(Vector::ZERO)], false, 0.1);
        sweep.draw(&mut log, &camera, &[], true, 0.1);
        assert!(log.calls.is_empty());
        assert!(sweep.restart);
    }

    #[test]
    fn the_sweep_moves_between_hardpoints_and_leaves_a_trail() {
        let camera = view_camera();
        let centre = (camera.screen_center_x, camera.screen_center_y);
        // One hardpoint in front of the camera, one behind it (the screen
        // centre).
        let ahead = Vector::new(0.0, 0.0, -10.0);
        let hardpoints = [Some(ahead), Some(Vector::new(0.0, 0.0, 10.0))];
        let (ax, ay, _) = camera.project(ahead).unwrap();
        let ahead_local = (ax - 100.0, ay - 50.0);
        let mut sweep = ScanSweep {
            restart: true,
            ..ScanSweep::default()
        };
        let mut log = ImmediateLog::default();
        sweep.draw(&mut log, &camera, &hardpoints, true, 0.0);
        assert_eq!(sweep.from, [ahead_local.0, ahead_local.1]);
        assert_eq!(sweep.to, [centre.0, centre.1]);
        assert_eq!(sweep.cursor, 0);
        assert_eq!(
            &log.calls[..7],
            &[
                Call::Disable(capability::TEXTURE_2D),
                Call::Disable(capability::DEPTH_TEST),
                Call::SetOrtho2DFor([100, 50, 299, 249]),
                Call::Enable(capability::BLEND),
                Call::SetBlendFunc(5, 6),
                Call::Color4ubv([0xff, 0, 0, 0x80]),
                Call::Begin(primitive::LINES),
            ]
        );
        let x = r((f64::from(ahead_local.0) + f64::from(SWEEP_ROUND)).floor());
        assert_eq!(vertices(&log.calls)[0], (x, 0.0));
        assert_eq!(vertices(&log.calls)[1], (x, 200.0));
        assert_eq!(sweep.trail.len(), 1);
        // A full step later the sweep starts from the second hardpoint;
        // the trail's point fades at alpha 64.
        log.calls.clear();
        sweep.draw(&mut log, &camera, &hardpoints, true, 0.3);
        assert_eq!(sweep.from, [centre.0, centre.1]);
        assert!(log.calls.contains(&Call::Color4ubv([0xff, 0, 0, 64])));
        assert_eq!(vertices(&log.calls).len(), 8);
        for _ in 0..20 {
            sweep.draw(&mut log, &camera, &hardpoints, true, 0.05);
        }
        assert_eq!(sweep.trail.len(), SWEEP_TRAIL);
    }

    #[test]
    fn the_wire_colour_is_the_chrome_at_80_percent() {
        assert_eq!(wire_colour([0x87, 0xc3, 0xe0, 0xc0]), [108, 156, 179, 153]);
    }

    #[test]
    fn the_wire_sphere_is_fourteen_rings_and_sixteen_columns() {
        let mut log = ImmediateLog::default();
        let xform = Transform::new(
            neuron_core::math::Matrix::IDENTITY,
            Vector::new(1.0, 2.0, 3.0),
        );
        draw_wire_sphere(&mut log, &Transform::IDENTITY, &xform, 5.0);
        assert_eq!(
            log.calls[0],
            Call::BindModelviewIn(Transform::IDENTITY, xform)
        );
        assert_eq!(log.calls[1], Call::Disable(capability::TEXTURE_2D));
        let loops = log
            .calls
            .iter()
            .filter(|c| **c == Call::Begin(primitive::LINE_LOOP))
            .count();
        let strips = log
            .calls
            .iter()
            .filter(|c| **c == Call::Begin(primitive::LINE_STRIP))
            .count();
        assert_eq!((loops, strips), (14, 16));
        assert_eq!(vertices(&log.calls).len(), 14 * 16 + 16 * 16);
    }
}
