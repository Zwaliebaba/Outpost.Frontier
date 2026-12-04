use std::sync::Arc;

use game_sim::data::config::GameData;
use game_sim::object::World;
use game_sim::object::world::WorldConfig;
use neuron_client::ui::services::UiServices;
use neuron_client::ui::widescreen::Surface;

use super::*;

/// The services of a client in flight: the player's ship is there.
struct InFlight;

impl UiServices for InFlight {
    fn player_ship(&mut self) -> bool {
        true
    }
}

fn ui() -> Ui {
    let mut ui = Ui::new(Surface::new(1024, 768));
    ui.services = Box::new(InFlight);
    ui.cursor_drawn = true;
    ui
}

fn record(down: bool) -> HudRecord {
    HudRecord {
        down,
        ..HudRecord::default()
    }
}

#[test]
fn the_events_set_the_halves_the_latch_and_the_toggles_and_only_0x5c_is_taken() {
    let mut ui = ui();
    let mut cam = HudCameraEvents::default();
    assert!(!on_event(&mut ui, &mut cam, 0x2a, &record(true)));
    assert!(!on_event(&mut ui, &mut cam, 0x2b, &record(true)));
    assert!(!on_event(&mut ui, &mut cam, 0x2f, &record(true)));
    assert_eq!(cam.steer, [1.0, -1.0, 0.0, 0.0, 0.0, -1.0]);
    assert!(!on_event(&mut ui, &mut cam, 0x2a, &record(false)));
    assert_eq!(cam.steer[0], 0.0);
    assert!(!on_event(&mut ui, &mut cam, EVENT_FIRE, &record(true)));
    assert!(cam.fire_held && cam.fire_changed);
    assert!(!on_event(&mut ui, &mut cam, 0xc8, &record(true)));
    assert_eq!(cam.lock_toggles, 1);
    assert!(on_event(&mut ui, &mut cam, 0x5c, &record(true)));
    assert!(!on_event(&mut ui, &mut cam, 0x30, &record(true)));
    // A blocked pick (no cursor) takes nothing and changes nothing.
    ui.cursor_drawn = false;
    assert!(!on_event(&mut ui, &mut cam, 0x5c, &record(true)));
    assert!(!on_event(&mut ui, &mut cam, 0x2c, &record(true)));
    assert_eq!(cam.steer[2], 0.0);
}

#[test]
fn the_lock_toggles_flip_the_lock_once_each_with_the_sound() {
    let mut cam = HudCameraEvents {
        lock_toggles: 2,
        ..HudCameraEvents::default()
    };
    let mut flight = PlayerFlight::default();
    let locked = flight.locked;
    let sounds = take_lock_toggles(&mut cam, &mut flight);
    assert_eq!(sounds.len(), 2);
    assert_eq!(flight.locked, locked, "two toggles");
    assert_eq!(cam.lock_toggles, 0);
}

#[test]
fn the_steering_ramps_up_and_is_sent_when_it_changes() {
    let mut world = World::new(Arc::new(GameData::default()), WorldConfig::default());
    let mut ship = PlayerShip {
        world: &mut world,
        ship: None,
    };
    let frame = FlightFrame::default();
    let mut cam = HudCameraEvents {
        steer: [1.0, 0.0, 0.0, 0.0, 0.0, 0.0],
        ..HudCameraEvents::default()
    };
    // The first frame: the change (length 1) drops the ramp, which then
    // grows by 2 * dt.
    update(&mut cam, &mut ship, &frame, HudCameraInput::default(), 0.25);
    assert_eq!(cam.ramp, 0.5);
    assert_eq!(cam.last_sent, Vector::new(0.5, 0.0, 0.0));
    // Held: the ramp caps at 1.
    update(&mut cam, &mut ship, &frame, HudCameraInput::default(), 0.5);
    update(&mut cam, &mut ship, &frame, HudCameraInput::default(), 0.5);
    assert_eq!(cam.ramp, 1.0);
    assert_eq!(cam.last_sent, Vector::new(1.0, 0.0, 0.0));
    // Released: no steering drops the ramp and sends zero.
    cam.steer = [0.0; 6];
    update(&mut cam, &mut ship, &frame, HudCameraInput::default(), 0.5);
    assert_eq!(cam.ramp, 0.0);
    assert_eq!(cam.last_sent, Vector::new(0.0, 0.0, 0.0));
}

#[test]
fn the_fire_latch_drops_when_the_command_is_no_longer_held() {
    let mut world = World::new(Arc::new(GameData::default()), WorldConfig::default());
    let mut ship = PlayerShip {
        world: &mut world,
        ship: None,
    };
    let frame = FlightFrame::default();
    let mut cam = HudCameraEvents {
        fire_held: true,
        ..HudCameraEvents::default()
    };
    let held = HudCameraInput {
        fire_command_held: true,
        ..HudCameraInput::default()
    };
    update(&mut cam, &mut ship, &frame, held, 0.1);
    assert!(cam.fire_held);
    let screen = HudCameraInput {
        nn_screen_up: true,
        ..held
    };
    update(&mut cam, &mut ship, &frame, screen, 0.1);
    assert!(!cam.fire_held, "a NeuroNet window drops it");
    cam.fire_held = true;
    update(&mut cam, &mut ship, &frame, HudCameraInput::default(), 0.1);
    assert!(!cam.fire_held, "released");
}

#[test]
fn the_cockpit_cameras_are_hud_cameras() {
    assert!(is_hud_camera(SpaceCameraMode::FirstPerson));
    assert!(is_hud_camera(SpaceCameraMode::ThirdPerson));
    assert!(is_hud_camera(SpaceCameraMode::Turret));
    assert!(is_hud_camera(SpaceCameraMode::Rearview));
    assert!(!is_hud_camera(SpaceCameraMode::Script));
    assert!(!is_hud_camera(SpaceCameraMode::Death));
}

#[test]
fn the_fire_step_fires_the_first_frame_without_a_list_and_counts_the_broadcasts() {
    let mut world = World::new(Arc::new(GameData::default()), WorldConfig::default());
    let mut ship = PlayerShip {
        world: &mut world,
        ship: None,
    };
    let held = HudCameraInput {
        fire_command_held: true,
        ..HudCameraInput::default()
    };
    let mut cam = HudCameraEvents::default();
    assert_eq!(update_fire(&mut cam, &mut ship, held), HudFire::None);
    assert_eq!(cam.fire_broadcasts, 0, "no latch, no broadcast");
    cam.fire_held = true;
    cam.fire_changed = true;
    assert_eq!(update_fire(&mut cam, &mut ship, held), HudFire::NoList);
    assert!(!cam.fire_changed);
    // Then the guns' list, which is empty without a ship.
    assert_eq!(update_fire(&mut cam, &mut ship, held), HudFire::None);
    assert_eq!(cam.fire_broadcasts, 2);
    // Released: the latch drops before anything fires.
    assert_eq!(
        update_fire(&mut cam, &mut ship, HudCameraInput::default()),
        HudFire::None
    );
    assert!(!cam.fire_held);
    assert_eq!(cam.fire_broadcasts, 2);
}

#[test]
fn the_cinematic_latch_needs_a_watched_ship() {
    let world = World::new(Arc::new(GameData::default()), WorldConfig::default());
    assert_eq!(cinematic_latch(&world, None, false), None);
}

#[test]
fn the_latch_hides_the_cursor_and_brings_the_bars_in_only_when_they_are_out() {
    // Excluded: the cursor off; the bars to 1 unless they show.
    assert_eq!(
        apply_latch(CinematicLatch::Excluded, false),
        (false, Some(1.0))
    );
    assert_eq!(apply_latch(CinematicLatch::Excluded, true), (false, None));
    // Not excluded: the cursor on; the bars to 0 only while they show.
    assert_eq!(apply_latch(CinematicLatch::Clear, true), (true, Some(0.0)));
    assert_eq!(apply_latch(CinematicLatch::Clear, false), (true, None));
}

#[test]
fn the_latch_keeps_its_place_among_the_camera_switches() {
    use crate::space_camera::CursorChange::{Cross, Hidden};
    let latch = CinematicLatch::Clear;
    // A switch to a cinematic camera after the latch hides the cursor last.
    assert_eq!(
        cursor_steps(&[Cross, Hidden], Some((1, latch))),
        [
            CursorStep::Switch(Cross),
            CursorStep::Latch(latch),
            CursorStep::Switch(Hidden)
        ]
    );
    assert_eq!(
        cursor_steps(&[Hidden], Some((1, latch))),
        [CursorStep::Switch(Hidden), CursorStep::Latch(latch)]
    );
    assert_eq!(cursor_steps(&[], None), []);
}

#[test]
fn the_fire_command_is_ignored_while_the_cursor_is_the_arrow() {
    let mut ui = ui();
    let mut cam = HudCameraEvents::default();
    ui.current_cursor = Some(b"ARROW".to_vec());
    assert!(!on_event(&mut ui, &mut cam, EVENT_FIRE, &record(true)));
    assert!(!cam.fire_held && !cam.fire_changed, "the arrow ignores it");
    ui.current_cursor = Some(b"Cross".to_vec());
    assert!(!on_event(&mut ui, &mut cam, EVENT_FIRE, &record(true)));
    assert!(cam.fire_held && cam.fire_changed);
}
