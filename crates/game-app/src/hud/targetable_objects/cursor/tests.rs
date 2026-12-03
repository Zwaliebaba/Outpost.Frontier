use neuron_client::ui::widescreen::Surface;

use super::*;

const LATCHED_HOSTILE: FireAttitude = FireAttitude {
    latched: true,
    attitude: -1,
};

#[test]
fn the_cursor_shows_the_attitude_then_the_latched_fire_attitude() {
    let none = FireAttitude::default();
    // Over a control, the arrow alone.
    assert_eq!(
        cursor_calls(true, Some(-1), LATCHED_HOSTILE),
        [b"Arrow".as_slice()]
    );
    // Nothing to show: the cross.
    assert_eq!(cursor_calls(false, None, none), [b"Cross".as_slice()]);
    // The object's attitude.
    assert_eq!(cursor_calls(false, Some(-1), none), [b"hostile".as_slice()]);
    assert_eq!(cursor_calls(false, Some(0), none), [b"neutral".as_slice()]);
    assert_eq!(cursor_calls(false, Some(1), none), [b"friendly".as_slice()]);
    // A latched fire attitude follows the object's, or stands alone.
    assert_eq!(
        cursor_calls(false, Some(1), LATCHED_HOSTILE),
        [b"friendly".as_slice(), b"fire".as_slice()]
    );
    let friendly = FireAttitude {
        latched: true,
        attitude: 1,
    };
    assert_eq!(
        cursor_calls(false, None, friendly),
        [b"fire_friendly".as_slice()]
    );
    let neutral = FireAttitude {
        latched: true,
        attitude: 0,
    };
    assert_eq!(
        cursor_calls(false, None, neutral),
        [b"fire_neutral".as_slice()]
    );
    // The attitude unlatched is not shown.
    let unlatched = FireAttitude {
        latched: false,
        attitude: -1,
    };
    assert_eq!(cursor_calls(false, None, unlatched), [b"Cross".as_slice()]);
}

#[test]
fn the_tooltip_shows_only_past_its_gate() {
    assert!(tooltip_allowed(false, false, false, true, false));
    // Fed this frame, over a control, picking blocked, mouse flight locked
    // or held: none.
    assert!(!tooltip_allowed(true, false, false, true, false));
    assert!(!tooltip_allowed(false, true, false, true, false));
    assert!(!tooltip_allowed(false, false, true, true, false));
    assert!(!tooltip_allowed(false, false, false, false, false));
    assert!(!tooltip_allowed(false, false, false, true, true));
}

fn unvisited_planet() -> LabelObject {
    LabelObject {
        id: 0x200,
        loot_units: 1,
        unvisited: true,
        caption: crate::hud::caption::CaptionObject {
            type_bits: 0x1,
            ids_name: 31,
            ..crate::hud::caption::CaptionObject::default()
        },
        ..LabelObject::default()
    }
}

#[test]
fn render_sets_the_cursor_and_feeds_the_objects_tooltip() {
    use std::cell::RefCell;
    use std::rc::Rc;
    /// In flight, recording the cursor calls.
    struct InFlight(Rc<RefCell<Vec<Vec<u8>>>>);
    impl neuron_client::ui::services::UiServices for InFlight {
        fn player_ship(&mut self) -> bool {
            true
        }
        fn mouse_set_cursor(&mut self, name: &[u8]) {
            self.0.borrow_mut().push(name.to_vec());
        }
    }
    let calls = Rc::new(RefCell::new(Vec::new()));
    let mut ui = Ui::new(Surface::new(1024, 768));
    ui.services = Box::new(InFlight(Rc::clone(&calls)));
    let under = UnderCursor {
        attitude: Some(0),
        tooltip: Some((unvisited_planet(), !0x200)),
    };
    let fed = apply(&mut ui, &under, LATCHED_HOSTILE, None, true, false).unwrap();
    // Both calls are made; the engine takes the last.
    assert_eq!(*calls.borrow(), [b"neutral".to_vec(), b"fire".to_vec()]);
    assert_eq!(ui.cursor_requests, [(b"fire".to_vec(), false)]);
    assert_eq!(fed.key, neuron_client::ui::services::HoverKey::Ids(!0x200));
    assert_eq!(fed.ids_alt, 0x4a0);
    // With mouse flight locked the cursor is set but no tooltip fed.
    calls.borrow_mut().clear();
    assert_eq!(
        apply(&mut ui, &under, LATCHED_HOSTILE, None, false, false),
        None
    );
    assert_eq!(calls.borrow().len(), 2);
    // Nothing under the cursor: the cross and no tooltip.
    ui.cursor_requests.clear();
    let nothing = UnderCursor::default();
    assert_eq!(
        apply(
            &mut ui,
            &nothing,
            FireAttitude::default(),
            None,
            true,
            false
        ),
        None
    );
    assert_eq!(ui.cursor_requests, [(b"Cross".to_vec(), false)]);
    // Without the player's ship the mouse may not pick: no tooltip.
    ui.services = Box::new(neuron_client::ui::services::NoServices);
    assert_eq!(
        apply(&mut ui, &under, LATCHED_HOSTILE, None, true, false),
        None
    );
}
