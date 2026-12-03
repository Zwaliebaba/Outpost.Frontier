use std::any::Any;

use neuron_client::ui::immediate::{Immediate, ImmediateLog};
use neuron_client::ui::quad_batch::QuadBatcher;
use neuron_client::ui::widescreen::Surface;

use super::*;
use crate::hud::reputation::reputation_colour;

fn record(x: f32, y: f32, radius: f32) -> ContactRecord {
    ContactRecord {
        screen: Vector::new(x, y, 0.0),
        screen_radius: radius,
        ..ContactRecord::default()
    }
}

const RGBA: [u8; 4] = [0x10, 0x20, 0x30, 0x80];

#[test]
fn the_line_colours_are_argb_and_rgb() {
    assert_eq!(line_colours(RGBA), (0x8010_2030, 0x0010_2030));
}

#[test]
fn a_zero_radius_draws_no_bracket() {
    let mut list = DrawList::default();
    draw_contact_bracket(&mut list, &record(100.0, 100.0, 0.0), RGBA, true, true);
    assert!(list.items.is_empty());
}

#[test]
fn a_neutral_bracket_angles_its_four_corners() {
    // Radius 10: the arms are 0.2 of the side (20), 4 pixels.
    let mut list = DrawList::default();
    draw_contact_bracket(&mut list, &record(100.0, 200.0, 10.0), RGBA, false, false);
    let lines = list.lines();
    assert_eq!(lines.len(), 8);
    let c = (0x8010_2030, 0x0010_2030);
    let p = |x: f32, y: f32| Vector::new(x, y, 0.0);
    let expect = [
        (p(94.0, 190.0), p(90.0, 190.0)),
        (p(90.0, 190.0), p(90.0, 194.0)),
        (p(106.0, 210.0), p(110.0, 210.0)),
        (p(110.0, 210.0), p(110.0, 206.0)),
        (p(106.0, 190.0), p(110.0, 190.0)),
        (p(110.0, 190.0), p(110.0, 194.0)),
        (p(90.0, 206.0), p(90.0, 210.0)),
        (p(90.0, 210.0), p(94.0, 210.0)),
    ];
    for ((a, b, argb, rgb), (ea, eb)) in lines.iter().zip(expect) {
        assert_eq!((*a, *b), (ea, eb));
        assert_eq!((*argb, *rgb), c);
    }
    assert!(list.items.iter().all(|i| matches!(
        i,
        DrawItem::Imm(Call::ImmedLine(_, _, _, _, w)) if *w == LINE_WIDTH
    )));
}

#[test]
fn a_hostile_bracket_cuts_its_corners_and_a_watch_listed_one_adds_side_bars() {
    let mut list = DrawList::default();
    draw_contact_bracket(&mut list, &record(100.0, 200.0, 10.0), RGBA, true, false);
    let lines = list.lines();
    assert_eq!(lines.len(), 4);
    // The lower left cut: from (94, 190) to (90, 194).
    assert_eq!(
        (lines[0].0, lines[0].1),
        (Vector::new(94.0, 190.0, 0.0), Vector::new(90.0, 194.0, 0.0))
    );
    let mut list = DrawList::default();
    draw_contact_bracket(&mut list, &record(100.0, 200.0, 10.0), RGBA, true, true);
    let lines = list.lines();
    // The cuts, the side bars and the watch-listed marks.
    assert_eq!(lines.len(), 12);
    // The left bar from the lower cut up to one above the upper cut.
    assert_eq!(
        (lines[4].0, lines[4].1),
        (Vector::new(90.0, 194.0, 0.0), Vector::new(90.0, 207.0, 0.0))
    );
}

#[test]
fn a_player_ships_bracket_gets_side_marks_blue_when_watch_listed() {
    let mut r = record(100.0, 200.0, 10.0);
    r.player_ship = true;
    let mut list = DrawList::default();
    draw_contact_bracket(&mut list, &r, RGBA, false, false);
    let lines = list.lines();
    assert_eq!(lines.len(), 14);
    // The left bar: 2 pixels (0.2 * 10) each way of the centre's height.
    assert_eq!(
        (lines[8].0, lines[8].1),
        (Vector::new(90.0, 198.0, 0.0), Vector::new(90.0, 202.0, 0.0))
    );
    // Its slant: 4 across, closing by 1.
    assert_eq!(lines[9].1, Vector::new(94.0, 199.0, 0.0));
    let mut list = DrawList::default();
    draw_contact_bracket(&mut list, &r, RGBA, false, true);
    let lines = list.lines();
    assert_eq!((lines[8].2, lines[8].3), (0x8000_00ff, 0xff));
    // A watch-listed object that is no player ship: marks closing to a
    // point.
    let mut list = DrawList::default();
    draw_contact_bracket(&mut list, &record(100.0, 200.0, 10.0), RGBA, false, true);
    let lines = list.lines();
    assert_eq!(lines.len(), 14);
    assert_eq!(lines[9].1, Vector::new(94.0, 200.0, 0.0));
}

#[test]
fn the_waypoint_diamond_joins_the_edge_midpoints() {
    let mut list = DrawList::default();
    draw_waypoint_marker(&mut list, &record(50.0, 60.0, 30.0), RGBA);
    let lines: Vec<_> = list.lines().iter().map(|l| (l.0, l.1)).collect();
    let p = |x: f32, y: f32| Vector::new(x, y, 0.0);
    assert_eq!(
        lines,
        [
            (p(50.0, 90.0), p(80.0, 60.0)),
            (p(80.0, 60.0), p(50.0, 30.0)),
            (p(50.0, 30.0), p(20.0, 60.0)),
            (p(20.0, 60.0), p(50.0, 90.0)),
        ]
    );
}

#[test]
fn the_lead_crosses_size_by_the_target_and_the_type() {
    assert_eq!(cross_size(640.0, true, 0), Some(6.0));
    assert_eq!(cross_size(640.0, false, 0x1_0000), Some(2.0));
    assert_eq!(cross_size(640.0, false, 0x200_0000), None);
    assert_eq!(cross_size(0.0, true, 0), None);
    let mut list = DrawList::default();
    draw_lead_cross(&mut list, Vector::new(10.0, 20.0, 5.0), 6.0);
    let red = line_colours(palette::RED.to_le_bytes());
    assert_eq!(
        list.lines(),
        [
            (
                Vector::new(4.0, 20.0, 0.0),
                Vector::new(16.0, 20.0, 0.0),
                red.0,
                red.1
            ),
            (
                Vector::new(10.0, 14.0, 0.0),
                Vector::new(10.0, 26.0, 0.0),
                red.0,
                red.1
            ),
        ]
    );
}

#[test]
fn the_marker_colours() {
    assert_eq!(
        target_marker_colour(None, Some(palette::RED)),
        palette::IDLE
    );
    assert_eq!(target_marker_colour(Some(0x200), None), palette::ORANGE);
    assert_eq!(target_marker_colour(Some(0x1000_0000), None), 0xffff_ffff);
    assert_eq!(target_marker_colour(Some(0x100_0000), None), palette::RED);
    assert_eq!(target_marker_colour(Some(0x400_0000), None), palette::RED);
    assert_eq!(
        target_marker_colour(Some(0x1_0000), Some(palette::GREEN)),
        palette::GREEN
    );
    assert_eq!(target_marker_colour(Some(0x1_0000), None), palette::IDLE);
    assert_eq!(reputation_colour(None, false), palette::WHITE);
    assert_eq!(reputation_colour(Some(-0.6), false), palette::RED);
    assert_eq!(reputation_colour(Some(-0.3), false), palette::WHITE);
    assert_eq!(reputation_colour(Some(0.59), false), palette::WHITE);
    assert_eq!(reputation_colour(Some(0.6), false), palette::GREEN);
    assert_eq!(reputation_colour(Some(-1.0), true), palette::PINK);
}

#[test]
fn the_vector_angle_turns_by_quadrant() {
    assert_eq!(vector_angle(0.0, 0.0), 0.0);
    assert_eq!(vector_angle(0.0, 1.0), 0.0);
    assert!((vector_angle(1.0, 0.0) + std::f32::consts::FRAC_PI_2).abs() < 1e-6);
    assert!((vector_angle(-1.0, 0.0) - std::f32::consts::FRAC_PI_2).abs() < 1e-6);
    assert!((vector_angle(0.0, -1.0) + std::f32::consts::PI).abs() < 1e-6);
}

fn camera() -> Camera {
    let mut cam = Camera::win3d(Surface::new(1024, 768));
    cam.set_viewport([0, 0, 1023, 767]);
    cam
}

#[test]
fn an_edge_arrow_sits_on_the_side_or_the_top() {
    let cam = camera();
    // Straight right: on the right edge at depth -1.3, y on the line.
    let p = edge_point(&cam, Vector::new(10.0, 0.0, -1.0), 0.89, 0.855);
    assert_eq!(p.z, -1.3);
    assert!(p.x > 0.0);
    assert_eq!(p.y, 0.0);
    // Straight down: the bottom edge.
    let p = edge_point(&cam, Vector::new(0.0, -10.0, -1.0), 0.89, 0.855);
    assert!(p.y < 0.0);
    // The arrow's roll points it out: right and up differ by a quarter
    // turn.
    let right = arrow_roll(&arrow_orientation(Vector::new(1.0, 0.0, 0.0)));
    let up = arrow_roll(&arrow_orientation(Vector::new(0.0, 1.0, 0.0)));
    let turn = (right - up).rem_euclid(std::f32::consts::TAU);
    let quarter = std::f32::consts::FRAC_PI_2;
    assert!((turn - quarter).abs() < 1e-5 || (turn - 3.0 * quarter).abs() < 1e-5);
}

#[test]
fn the_cursor_over_an_arrow_uses_the_scaled_pick_radius() {
    let cam = camera();
    let point = Vector::new(0.0, 0.0, -1.3);
    let (sx, sy, _) = cam.project(point).expect("in view");
    #[allow(clippy::cast_possible_truncation)]
    let at = (sx as i32, sy as i32);
    assert!(cursor_over(&cam, point, 0.03, at));
    assert!(!cursor_over(&cam, point, 0.03, (at.0 + 200, at.1)));
    // Behind the camera: a miss.
    assert!(!cursor_over(&cam, Vector::new(0.0, 0.0, 1.0), 0.03, at));
}

#[test]
fn the_bars_draw_backs_fills_and_frames() {
    let rect = MeshRect {
        left: -1.0,
        width: 2.0,
        top: 1.0,
        bottom: 0.0,
    };
    let bars = Bars {
        health_bar: true,
        health: 0.5,
        shield_active: false,
        shield_fraction: 0.0,
    };
    let mut list = DrawList::default();
    draw_bars(
        &mut list,
        Transform::IDENTITY,
        BarPlane::Xy,
        rect,
        rect,
        &bars,
    );
    let calls: Vec<Call> = list
        .items
        .iter()
        .filter_map(|i| match i {
            DrawItem::Imm(c) => Some(*c),
            _ => None,
        })
        .collect();
    let red = palette::RED.to_le_bytes();
    let dim = |c: u8| u8::try_from(u32::from(c) * 3 / 4).unwrap();
    assert_eq!(
        calls,
        [
            Call::BindModelview(Transform::IDENTITY),
            Call::Begin(primitive::QUADS),
            Call::Color4ubv([0, 0, 0, 0xff]),
            Call::Vertex(-1.0, 0.0, 0.0),
            Call::Vertex(1.0, 0.0, 0.0),
            Call::Vertex(1.0, 1.0, 0.0),
            Call::Vertex(-1.0, 1.0, 0.0),
            Call::Color4ubv([red[0], red[1], red[2], 0xff]),
            Call::Vertex(-1.0, 0.0, 0.0),
            Call::Vertex(0.0, 0.0, 0.0),
            Call::Vertex(0.0, 1.0, 0.0),
            Call::Vertex(-1.0, 1.0, 0.0),
            Call::End,
            Call::Begin(primitive::LINE_LOOP),
            Call::Color4ubv([dim(red[0]), dim(red[1]), dim(red[2]), 0xff]),
            Call::Vertex(-1.0, 0.0, 0.0),
            Call::Vertex(1.0, 0.0, 0.0),
            Call::Vertex(1.0, 1.0, 0.0),
            Call::Vertex(-1.0, 1.0, 0.0),
            Call::End,
        ]
    );
    // The arrow's bars lie in its x / z plane, coloured with three bytes.
    let mut list = DrawList::default();
    draw_bars(
        &mut list,
        Transform::IDENTITY,
        BarPlane::Xz,
        rect,
        rect,
        &bars,
    );
    assert!(
        list.items
            .contains(&DrawItem::Imm(Call::Vertex(-1.0, 0.0, 1.0)))
    );
    assert!(list.items.contains(&DrawItem::Imm(Call::Color3ub(0, 0, 0))));
}

/// A host recording the immediate calls and the tiles.
#[derive(Default)]
struct Host {
    quads: QuadBatcher,
    imm: ImmediateLog,
    tiles: Vec<(Vector, i32, f32)>,
    lights: usize,
}

impl DrawHost for Host {
    fn quads(&mut self) -> &mut QuadBatcher {
        &mut self.quads
    }
    fn immediate(&mut self) -> Option<&mut dyn Immediate> {
        Some(&mut self.imm)
    }
    fn clear_engine_lights(&mut self) {
        self.lights += 1;
    }
    fn draw_montage_tile_at(
        &mut self,
        _tile: Option<MontageTile>,
        at: Vector,
        _rgba: [u8; 4],
        _size: f32,
        mode: i32,
        angle: f32,
    ) -> bool {
        self.tiles.push((at, mode, angle));
        true
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

#[test]
fn a_replay_makes_the_recorded_calls_on_the_host() {
    let mut ui = Ui::new(Surface::new(640, 480));
    let mut list = DrawList::default();
    flat_state(&mut list);
    draw_lead_cross(&mut list, Vector::new(1.0, 2.0, 0.0), 2.0);
    list.tile(None, Vector::new(0.0, 0.0, -1.0), RGBA, 0.05, 3, 1.5);
    let mut host = Host::default();
    let mut captions = Captions::default();
    replay(&mut ui, &mut host, &list.items, None, &mut captions);
    assert_eq!(host.lights, 1);
    assert_eq!(host.tiles, [(Vector::new(0.0, 0.0, -1.0), 3, 1.5)]);
    let lines = host
        .imm
        .calls
        .iter()
        .filter(|c| matches!(c, Call::ImmedLine(..)))
        .count();
    assert_eq!(lines, 2);
    assert!(host.imm.calls.contains(&Call::SetBlendFunc(5, 6)));
    assert!(
        host.imm
            .calls
            .contains(&Call::Disable(capability::DEPTH_TEST))
    );
}

#[test]
fn a_replayed_label_draws_its_string_and_leaves_the_controls_own() {
    use neuron_client::ui::controls::text_control::TextControlWidget;
    use neuron_client::ui::tree::{ACTIVE, Payload, VISIBLE};
    let mut ui = Ui::new(Surface::new(640, 480));
    let label = ui
        .create(
            Box::new(TextControlWidget::default()),
            Some("TextControl"),
            None,
            &mut Payload::None,
        )
        .expect("the label");
    ui.node_mut(label).unwrap().flags |= ACTIVE | VISIBLE;
    let wide = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
    let mut own = new_label_text();
    own.set_text(&mut ui, Some(&wide("1000 M")));
    let mut captions = Captions::default();
    for (slot, text) in [
        (LabelText::TargetName, "Newark Station"),
        (LabelText::Toughness, "12"),
    ] {
        let mut string = new_label_text();
        string.set_text(&mut ui, Some(&wide(text)));
        *captions.slot(slot).unwrap() = Some(string);
    }
    swap_text(&mut ui, label, &mut own);
    let mut list = DrawList::default();
    let (range, caption, toughness) = (
        Vector::new(0.0, -0.05, -1.0),
        Vector::new(0.0, 0.05, -1.0),
        Vector::new(0.04, -0.03, -1.0),
    );
    list.label(LabelText::Range, range);
    list.label(LabelText::TargetName, caption);
    list.label(LabelText::Toughness, toughness);
    let mut host = Host::default();
    replay(&mut ui, &mut host, &list.items, Some(label), &mut captions);
    // The control keeps the last label's place and its own string; the
    // strings swapped in are back in their places.
    assert_eq!(ui.node(label).unwrap().position, toughness);
    let text = ui
        .widget::<TextControlWidget>(label)
        .and_then(|t| t.text.text.text().map(<[u16]>::to_vec));
    assert_eq!(text, Some(wide("1000 M")));
    assert_eq!(
        captions.text(LabelText::TargetName),
        Some(wide("Newark Station").as_slice())
    );
    assert_eq!(
        captions.text(LabelText::Toughness),
        Some(wide("12").as_slice())
    );
    assert_eq!(captions.text(LabelText::Range), None);
}
