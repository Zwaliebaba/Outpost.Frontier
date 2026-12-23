use neuron_client::ui::controls::text_control::TextControlWidget;
use neuron_client::ui::immediate::Call;
use neuron_client::ui::tree::{ACTIVE, Payload, VISIBLE};
use neuron_client::ui::widescreen::Surface;

use super::super::draw::{Bars, DrawItem, line_colours};
use super::super::targeting::Projection;
use super::*;

fn tile(index: usize) -> Option<MontageTile> {
    Some(MontageTile {
        index,
        ..MontageTile::default()
    })
}

fn tiles() -> Tiles {
    Tiles {
        current_target_corner: tile(1),
        current_target_hat: tile(2),
        waypoint_target: tile(3),
        waypoint_arrow: tile(4),
        loot_arrow: tile(5),
        ns_target_arrow: tile(6),
        ns_target_hat: tile(7),
        player_arrow: tile(8),
        current_target_arrow: tile(9),
        current_target_arrow_outline: tile(10),
        current_target_arrow_hat: tile(11),
        ns_arrow_background: tile(12),
        loot_arrow_background: tile(13),
        waypoint_arrow_background: tile(14),
        player_arrow_background: tile(15),
    }
}

fn boxes() -> Boxes {
    let rect = MeshRect {
        left: -0.02,
        width: 0.04,
        top: 0.01,
        bottom: 0.0,
    };
    Boxes {
        health_bar: rect,
        shield_bar: rect,
        reticle: MeshRect {
            left: -0.05,
            width: 0.1,
            top: 0.1,
            bottom: -0.05,
        },
        reticle_health: rect,
        reticle_shields: rect,
        waypoint_reticle_width: 0.05,
        waypoint_reticle_height: 0.05,
    }
}

fn ui() -> (Ui, NodeId) {
    let mut ui = Ui::new(Surface::new(1024, 768));
    ui.camera.set_viewport([0, 0, 1023, 767]);
    let label = ui
        .create(
            Box::new(TextControlWidget::default()),
            Some("TextControl"),
            None,
            &mut Payload::None,
        )
        .expect("the label");
    ui.node_mut(label).unwrap().flags |= ACTIVE | VISIBLE;
    (ui, label)
}

fn h(i: u64) -> ObjHandle {
    ObjHandle::from_key(i)
}

/// A contact on screen at (x, y) with radius 20.
fn on_screen(
    id: u32,
    type_bits: u32,
    x: f32,
    y: f32,
    distance: f32,
) -> (ObjectLook, ContactRecord) {
    let screen = Vector::new(x, y, 0.0);
    let look = ObjectLook {
        id,
        type_bits: Some(type_bits),
        radius: 10.0,
        projection: Projection {
            point: Some(screen),
            screen_radius: Some(20.0),
            distance,
        },
        simple: true,
        reputation: Some(palette::GREEN),
        local: Vector::new(0.0, 0.0, -100.0),
        ..ObjectLook::default()
    };
    let record = ContactRecord {
        screen,
        screen_radius: 20.0,
        distance,
        object_id: id,
        type_flags: type_bits,
        on_screen: true,
        valid: true,
        ..ContactRecord::default()
    };
    (look, record)
}

struct Fixture {
    scene: LookScene,
    handles: Vec<Option<ObjHandle>>,
    contacts: ContactState,
    nav: NavInputs,
    comm_watched: [u32; 2],
    cursor: (i32, i32),
    target_label: Option<LabelObject>,
}

impl Fixture {
    fn new(entries: Vec<(ObjectLook, ContactRecord)>) -> Self {
        let mut contacts = ContactState::default();
        contacts.waypoint.valid = false;
        contacts.best_path.valid = false;
        let mut scene = LookScene {
            player: Some(1),
            player_ship: true,
            scanner: true,
            ..LookScene::default()
        };
        let mut handles = Vec::new();
        for (i, (look, record)) in entries.into_iter().enumerate() {
            scene.scans.push(Some(look));
            handles.push(Some(h(100 + i as u64)));
            contacts.contacts.push(record);
        }
        Self {
            scene,
            handles,
            contacts,
            nav: NavInputs::default(),
            comm_watched: [0; 2],
            cursor: (-1000, -1000),
            target_label: None,
        }
    }

    fn frame(&self) -> MarkFrame<'_> {
        MarkFrame {
            scene: &self.scene,
            handles: &self.handles,
            contacts: &self.contacts,
            nav: &self.nav,
            comm_watched: self.comm_watched,
            listener: Transform::IDENTITY,
            cursor: self.cursor,
            frame_time: 0.1,
            target_label: self.target_label.as_ref(),
            system: None,
        }
    }
}

struct Outs {
    list: DrawList,
    state: Targeting,
    hover: PickHover,
    leads: Vec<LeadMarker>,
    tiles: Tiles,
    boxes: Boxes,
    captions: Captions,
    labels: TargetLabels,
}

impl Outs {
    fn new() -> Self {
        Self {
            list: DrawList::default(),
            state: Targeting::default(),
            hover: PickHover::default(),
            leads: Vec::new(),
            tiles: tiles(),
            boxes: boxes(),
            captions: Captions {
                target_name: Some(super::super::draw::new_label_text()),
                target_info: Some(super::super::draw::new_label_text()),
                toughness: Some(super::super::draw::new_label_text()),
                ..Captions::default()
            },
            labels: TargetLabels::default(),
        }
    }

    fn out(&mut self) -> MarkOut<'_> {
        MarkOut {
            list: &mut self.list,
            state: &mut self.state,
            hover: &mut self.hover,
            leads: &mut self.leads,
            tiles: &self.tiles,
            boxes: &self.boxes,
            captions: &mut self.captions,
            labels: &mut self.labels,
        }
    }
}

#[test]
fn the_contact_markers_fade_with_distance_and_lead_hostile_ships() {
    let (ui, _) = ui();
    let (mut ship, ship_record) = on_screen(7, 0x1_0000, 200.0, 300.0, 2000.0);
    ship.hostile = true;
    ship.reputation = Some(palette::RED);
    ship.lead = Some((Vector::new(1.0, 2.0, 3.0), Vector::new(210.0, 300.0, 0.5)));
    let (loot, loot_record) = on_screen(8, 0x1000_0000, 400.0, 300.0, 100.0);
    let fixture = Fixture::new(vec![(ship, ship_record), (loot, loot_record)]);
    let mut o = Outs::new();
    draw_contact_markers(&ui, &fixture.frame(), &mut o.out(), false);
    // The 2D state first.
    assert_eq!(o.list.items[0], DrawItem::Imm(Call::Disable(0xB50)));
    let lines = o.list.lines();
    // The hostile ship's cut corners (4) and the loot's angles (8).
    assert_eq!(lines.len(), 12);
    // The ship's red at 1.25 - 2000 * 0.0004 = 0.45 of its alpha.
    let mut red = palette::RED.to_le_bytes();
    red[3] = (255.0 * 0.45_f64) as u8;
    assert_eq!((lines[0].2, lines[0].3), line_colours(red));
    // The loot's white at half its fade: 1.21 halved, 0.605.
    assert_eq!((lines[4].2, lines[4].3), (0x9aff_ffff, 0x00ff_ffff));
    // The hostile ship gets a lead marker; the loot does not.
    assert_eq!(o.leads.len(), 1);
    assert_eq!(o.leads[0].target, h(100));
    assert_eq!(o.leads[0].lead_screen, Vector::new(210.0, 300.0, 0.5));
}

#[test]
fn a_contact_the_comm_watches_is_amber_with_its_fade() {
    let (ui, _) = ui();
    let (ship, record) = on_screen(7, 0x1_0000, 200.0, 300.0, 2000.0);
    let mut fixture = Fixture::new(vec![(ship, record)]);
    // Channel A's speaker (the array's second id), as the receiver gives it.
    fixture.comm_watched = [0, 7];
    let mut o = Outs::new();
    draw_contact_markers(&ui, &fixture.frame(), &mut o.out(), false);
    let lines = o.list.lines();
    let mut amber = palette::AMBER.to_le_bytes();
    amber[3] = (255.0 * 0.45_f64) as u8;
    assert_eq!((lines[0].2, lines[0].3), line_colours(amber));
    // Another id: the reputation's green.
    fixture.comm_watched = [9, 0];
    let mut o = Outs::new();
    draw_contact_markers(&ui, &fixture.frame(), &mut o.out(), false);
    let mut green = palette::GREEN.to_le_bytes();
    green[3] = (255.0 * 0.45_f64) as u8;
    assert_eq!(
        (o.list.lines()[0].2, o.list.lines()[0].3),
        line_colours(green)
    );
}

#[test]
fn the_target_and_the_best_path_object_get_no_bracket() {
    let (ui, _) = ui();
    let (ship, record) = on_screen(7, 0x1_0000, 200.0, 300.0, 100.0);
    let mut fixture = Fixture::new(vec![(ship, record)]);
    fixture.scene.target = Some((h(100), ship));
    let mut o = Outs::new();
    draw_contact_markers(&ui, &fixture.frame(), &mut o.out(), false);
    assert!(o.list.lines().is_empty());
    let mut fixture = Fixture::new(vec![(ship, record)]);
    fixture.contacts.contacts[0].is_best_path = true;
    let mut o = Outs::new();
    draw_contact_markers(&ui, &fixture.frame(), &mut o.out(), false);
    assert!(o.list.lines().is_empty());
    // Without a scanner nothing at all.
    let mut fixture = Fixture::new(vec![(ship, record)]);
    fixture.scene.scanner = false;
    let mut o = Outs::new();
    draw_contact_markers(&ui, &fixture.frame(), &mut o.out(), false);
    assert!(o.list.items.is_empty());
}

#[test]
fn the_on_screen_target_gets_its_corners_bars_range_and_lead() {
    let (mut ui, label) = ui();
    let (mut ship, record) = on_screen(7, 0x1_0000, 512.0, 384.0, 1000.0);
    ship.ship = true;
    ship.affiliated = true;
    ship.bars = Bars {
        health_bar: true,
        health: 0.5,
        shield_active: true,
        shield_fraction: 0.25,
    };
    ship.lead = Some((Vector::new(1.0, 2.0, 3.0), Vector::new(500.0, 380.0, 0.5)));
    let mut fixture = Fixture::new(vec![(ship, record)]);
    fixture.scene.target = Some((h(100), ship));
    let mut o = Outs::new();
    o.state.last_target_id = 7;
    o.state.select_pulse = 1.0;
    draw_target_reticle(&mut ui, label, &fixture.frame(), &mut o.out());
    let tiles = o.list.tiles();
    // The four corners at 1 - (1 - 0.2) * 0.25 = 0.8 of 0.04, modes 1, 2,
    // 0, 3, in the marker colour.
    assert_eq!(tiles.len(), 4);
    let modes: Vec<i32> = tiles.iter().map(|t| t.4).collect();
    assert_eq!(modes, [1, 2, 0, 3]);
    assert!(tiles.iter().all(|t| t.0 == tile(1)));
    assert!(tiles.iter().all(|t| t.2 == palette::GREEN.to_le_bytes()));
    assert!((tiles[0].3 - 0.032).abs() < 1e-7);
    // The centre is the screen's: the corners sit at +-0.08, +-0.05.
    assert!((tiles[0].1.x - 0.08).abs() < 1e-6 && (tiles[0].1.y - 0.05).abs() < 1e-6);
    // The bars: quads and two frames.
    let begins = o
        .list
        .items
        .iter()
        .filter(|i| matches!(i, DrawItem::Imm(Call::Begin(_))))
        .count();
    assert_eq!(begins, 3);
    // The range read-out is drawn; the label hidden at the end.
    assert!(o.list.items.iter().any(|i| matches!(
        i,
        DrawItem::Label {
            text: LabelText::Range,
            ..
        }
    )));
    assert_eq!(ui.node(label).unwrap().flags & VISIBLE, 0);
    // A ship target's lead marker.
    assert_eq!(o.leads.len(), 1);
}

#[test]
fn a_new_target_restarts_the_pulse_with_its_lock_sound_and_eases_in() {
    let (mut ui, label) = ui();
    let (mut ship, record) = on_screen(9, 0x1_0000, 512.0, 384.0, 1000.0);
    ship.ship = true;
    ship.affiliated = true;
    let mut fixture = Fixture::new(vec![(ship, record)]);
    fixture.scene.target = Some((h(100), ship));
    let mut o = Outs::new();
    o.state.last_target_id = 7;
    o.state.select_pulse = 1.0;
    draw_target_reticle(&mut ui, label, &fixture.frame(), &mut o.out());
    assert_eq!(o.state.last_target_id, 9);
    assert!((o.state.select_pulse - 0.1).abs() < 1e-7);
    // A third of the pulse: the scale eases from 0.25 towards 0.8 and the
    // corners sit a third of the way out.
    let tiles = o.list.tiles();
    let fraction = 0.1_f64 / f64::from(0.3_f32);
    let scale = ((0.8_f64 - 0.25) * fraction + 0.25) as f32;
    assert!((tiles[0].3 - scale * 0.04).abs() < 1e-6);
    assert!((f64::from(tiles[0].1.x) - 0.08 * fraction).abs() < 1e-6);
}

#[test]
fn an_unaffiliated_ship_target_draws_no_reticle() {
    let (mut ui, label) = ui();
    let (mut ship, record) = on_screen(7, 0x1_0000, 512.0, 384.0, 1000.0);
    ship.ship = true;
    let mut fixture = Fixture::new(vec![(ship, record)]);
    fixture.scene.target = Some((h(100), ship));
    let mut o = Outs::new();
    draw_target_reticle(&mut ui, label, &fixture.frame(), &mut o.out());
    assert!(o.list.items.is_empty());
}

#[test]
fn an_off_screen_hostile_gets_its_turned_ns_arrow_and_forces_the_pick() {
    let (mut ui, label) = ui();
    let (mut look, mut record) = on_screen(7, 0x1_0000, 0.0, 0.0, 1000.0);
    look.ship = true;
    look.affiliated = true;
    look.attitude = -0.8;
    look.local = Vector::new(100.0, 0.0, -100.0);
    record.on_screen = false;
    let mut fixture = Fixture::new(vec![(look, record)]);
    // The cursor over the arrow's point.
    let point = edge_point(&ui.camera, look.local, 0.89, 0.855);
    let (sx, sy, _) = ui.camera.project(point).expect("in view");
    fixture.cursor = (sx as i32, sy as i32);
    let mut o = Outs::new();
    draw_target_reticle(&mut ui, label, &fixture.frame(), &mut o.out());
    let tiles = o.list.tiles();
    assert_eq!(tiles.len(), 2);
    // The background, then the arrow in the marker colour, full alpha
    // (within 1500), at 0.05, turned by the roll + 3/4 pi.
    assert_eq!(tiles[0].0, tile(12));
    assert_eq!(tiles[0].2, [0x0c, 0x3e, 0x7a, 0xff]);
    assert_eq!(tiles[1].0, tile(6));
    assert_eq!(tiles[1].2, palette::GREEN.to_le_bytes());
    assert_eq!(tiles[1].3, 0.05);
    assert_eq!(tiles[1].1, point);
    let roll = arrow_roll(&arrow_orientation(look.local));
    let angle = (f64::from(roll) + f64::from(std::f32::consts::PI)
        - f64::from(std::f32::consts::FRAC_PI_4)) as f32;
    assert_eq!(tiles[1].5, angle);
    assert_eq!(o.hover.override_id, 7);
    assert_eq!(o.hover.record, None);
    // A friendly one off screen draws nothing.
    let mut fixture = Fixture::new(vec![(look, record)]);
    fixture.scene.scans[0].as_mut().unwrap().attitude = 0.0;
    let mut o = Outs::new();
    draw_target_reticle(&mut ui, label, &fixture.frame(), &mut o.out());
    assert!(o.list.tiles().is_empty());
}

#[test]
fn an_off_screen_target_gets_its_target_arrow_and_bars_and_a_restarted_pulse() {
    let (mut ui, label) = ui();
    let (mut look, mut record) = on_screen(7, 0x1_0000, 0.0, 0.0, 9000.0);
    look.ship = true;
    look.affiliated = true;
    look.local = Vector::new(0.0, 100.0, -100.0);
    look.bars.health_bar = true;
    look.bars.health = 1.0;
    look.projection.point = None;
    look.projection.screen_radius = None;
    record.on_screen = false;
    let mut fixture = Fixture::new(vec![(look, record)]);
    fixture.scene.target = Some((h(100), look));
    let mut o = Outs::new();
    o.state.last_target_id = 7;
    o.state.select_pulse = 0.2;
    draw_target_reticle(&mut ui, label, &fixture.frame(), &mut o.out());
    assert_eq!(o.state.select_pulse, 0.0);
    let tiles = o.list.tiles();
    // The target arrow's background then its outline, at 0.1, full alpha.
    assert_eq!(tiles.len(), 2);
    assert_eq!((tiles[0].0, tiles[1].0), (tile(9), tile(10)));
    assert_eq!(tiles[0].3, 0.1);
    assert_eq!(tiles[1].2[3], 0xff);
    // Its health bar in the arrow's x / z plane.
    assert!(
        o.list
            .items
            .iter()
            .any(|i| matches!(i, DrawItem::Imm(Call::Color3ub(0, 0, 0))))
    );
}

#[test]
fn the_waypoints_get_their_diamond_and_caption_or_their_arrow_and_hover() {
    let (mut ui, label) = ui();
    let mut fixture = Fixture::new(Vec::new());
    fixture.contacts.waypoint = ContactRecord {
        valid: true,
        on_screen: true,
        screen: Vector::new(300.0, 300.0, 0.0),
        screen_radius: 30.0,
        type_flags: 0x200,
        is_waypoint: true,
        ..ContactRecord::default()
    };
    fixture.contacts.best_path = ContactRecord {
        valid: true,
        on_screen: false,
        world: Vector::new(100.0, 0.0, -100.0),
        type_flags: 0x200,
        is_best_path: true,
        ..ContactRecord::default()
    };
    // The cursor over the best path's arrow.
    let point = edge_point(&ui.camera, Vector::new(100.0, 0.0, -100.0), 0.945, 0.945);
    let (sx, sy, _) = ui.camera.project(point).expect("in view");
    fixture.cursor = (sx as i32, sy as i32);
    let mut o = Outs::new();
    draw_target_reticle(&mut ui, label, &fixture.frame(), &mut o.out());
    // The diamond in violet.
    let lines = o.list.lines();
    assert_eq!(lines.len(), 4);
    assert_eq!(
        (lines[0].2, lines[0].3),
        line_colours(palette::ORANGE.to_le_bytes())
    );
    // The waypoint caption 1.1 radii above.
    let expected = reticle_label_point(&ui.camera, 300.0, 300.0 - 30.0 * 1.1);
    assert!(o.list.items.contains(&DrawItem::Label {
        text: LabelText::Waypoint,
        point: expected
    }));
    // The best path's arrow at 0.06, and the hover pick.
    let tiles = o.list.tiles();
    assert_eq!(tiles.len(), 2);
    assert_eq!((tiles[0].0, tiles[1].0), (tile(14), tile(4)));
    assert_eq!(tiles[1].3, 0.06);
    assert_eq!(o.hover.record, Some(HoverRecord::BestPath));
}

#[test]
fn the_waypoint_object_follows_the_player_waypoint_and_the_best_path() {
    let mut nav = NavInputs::default();
    assert!(!is_waypoint_object_id(&nav, None, 5));
    nav.player_waypoints
        .push(super::super::contacts::PlayerWaypoint {
            system_id: 1,
            position: Vector::new(10.0, 0.0, 0.0),
            object_id: 5,
        });
    assert!(is_waypoint_object_id(&nav, None, 5));
    assert!(!is_waypoint_object_id(&nav, None, 6));
    // On the HUD waypoint (within 2 on each axis).
    assert!(is_waypoint_object_id(
        &nav,
        Some(Vector::new(11.5, 1.0, -1.0)),
        6
    ));
    assert!(!is_waypoint_object_id(
        &nav,
        Some(Vector::new(12.0, 0.0, 0.0)),
        6
    ));
    let nav = NavInputs {
        player_waypoints: Vec::new(),
        best_path: vec![Some(super::super::contacts::BestPathWaypoint {
            resolved: Some((Vector::ZERO, 1)),
            object_id: 6,
        })],
    };
    assert!(is_waypoint_object_id(&nav, None, 6));
    assert!(is_waypoint_object_id(&nav, Some(Vector::ZERO), 1));
}

#[test]
fn the_on_screen_target_draws_its_caption_and_toughness_at_their_places() {
    let (mut ui, label) = ui();
    let (mut ship, record) = on_screen(7, 0x1_0000, 512.0, 384.0, 1000.0);
    ship.ship = true;
    ship.affiliated = true;
    let mut fixture = Fixture::new(vec![(ship, record)]);
    fixture.scene.target = Some((h(100), ship));
    fixture.target_label = Some(LabelObject {
        id: 7,
        loot_units: 1,
        ship: true,
        toughness: 12,
        caption: crate::hud::caption::CaptionObject {
            type_bits: 0x1_0000,
            ids_name: 50,
            ..crate::hud::caption::CaptionObject::default()
        },
        ..LabelObject::default()
    });
    let mut o = Outs::new();
    o.state.last_target_id = 7;
    o.state.select_pulse = 1.0;
    draw_target_reticle(&mut ui, label, &fixture.frame(), &mut o.out());
    let labels: Vec<(LabelText, Vector)> = o
        .list
        .items
        .iter()
        .filter_map(|i| match *i {
            DrawItem::Label { text, point } => Some((text, point)),
            _ => None,
        })
        .collect();
    let kinds: Vec<LabelText> = labels.iter().map(|l| l.0).collect();
    assert_eq!(
        kinds,
        [
            LabelText::Range,
            LabelText::TargetName,
            LabelText::Toughness
        ]
    );
    // The scale is 0.8 (radius 20) and the reticle 0.1 high and wide: the
    // caption 0.55 of the height above the centre, the toughness 0.34
    // below and 0.37 of the width to the right.
    let (centre, caption, toughness) = (labels[0].1, labels[1].1, labels[2].1);
    assert!(
        (caption.y - (0.1 * 0.55 * 0.8 + 0.0)).abs() < 1e-6,
        "{caption:?}"
    );
    assert_eq!(caption.x, centre.x);
    assert!(
        (toughness.y - 0.1 * 0.34 * 0.8).abs() < 1e-6,
        "{toughness:?}"
    );
    assert!(
        (toughness.x - 0.1 * 0.37 * 0.8).abs() < 1e-6,
        "{toughness:?}"
    );
    // The cache took the target, and the toughness string its value.
    assert_eq!(o.labels.cache_id, 7);
    assert_eq!(o.labels.toughness_key, 12);
    let toughness_text = o
        .captions
        .text(LabelText::Toughness)
        .map(String::from_utf16_lossy);
    assert_eq!(toughness_text.as_deref(), Some("12"));
    // Another object's label is not read for the target.
    fixture.target_label.as_mut().unwrap().id = 8;
    let mut o = Outs::new();
    o.state.last_target_id = 7;
    o.state.select_pulse = 1.0;
    draw_target_reticle(&mut ui, label, &fixture.frame(), &mut o.out());
    assert_eq!(o.labels.toughness_key, -1);
}

/// Each player's ship within 3000 that is not the target has its name 2
/// pixels above its bracket, made once and kept.
#[test]
fn a_players_ship_nearby_has_its_name() {
    let (mut ui, label) = ui();
    let player = |id, x, distance| {
        let (mut look, mut record) = on_screen(id, 0x1_0000, x, 300.0, distance);
        (look.ship, look.player_ship, record.player_ship) = (true, true, true);
        (look, record)
    };
    let mut npc = on_screen(12, 0x1_0000, 100.0, 300.0, 500.0);
    npc.0.ship = true;
    let mut fixture = Fixture::new(vec![
        player(10, 400.0, 2999.0),
        player(11, 600.0, 3000.0),
        npc,
    ]);
    let name = |s: &str| (0, s.encode_utf16().collect::<Vec<u16>>());
    fixture.scene.pilots.insert(10, name("Juni"));
    fixture.scene.pilots.insert(11, name("King"));
    let mut o = Outs::new();
    let drawn = |ui: &mut Ui, fixture: &Fixture, o: &mut Outs| {
        o.list = DrawList::default();
        draw_target_reticle(ui, label, &fixture.frame(), &mut o.out());
        let labels = o.list.items.iter().filter_map(|i| match *i {
            DrawItem::Label { text, point } => Some((text, point)),
            _ => None,
        });
        labels.collect::<Vec<_>>()
    };
    let text = |o: &Outs, id| {
        let text = o.captions.text(LabelText::PlayerName(id));
        text.map(String::from_utf16_lossy)
    };
    let labels = drawn(&mut ui, &fixture, &mut o);
    let above = reticle_label_point(&ui.camera, 400.0, 300.0 - 20.0 - 2.0);
    assert_eq!(labels, [(LabelText::PlayerName(10), above)]);
    assert_eq!(text(&o, 10).as_deref(), Some("Juni"));
    assert_eq!(text(&o, 11), None);
    // A new name does not reach the label that is there.
    fixture.scene.pilots.insert(10, name("Trent"));
    assert_eq!(drawn(&mut ui, &fixture, &mut o).len(), 1);
    assert_eq!(text(&o, 10).as_deref(), Some("Juni"));
    o.captions.release(&mut ui);
    assert_eq!(text(&o, 10), None);
}
