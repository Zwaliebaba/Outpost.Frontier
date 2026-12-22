//! The window during the waits of a base's or of space's entry on a remote
//! server (`WaitForServerResponse`, `connect_handshake.cpp:33-140`).
//!
//! The reference's wait is a loop inside the call: the window's messages
//! are pumped (`PumpMessages`) and, after five seconds, Escape closes
//! `NN_NetworkOperation`, which cancels the wait. The port's entries wait
//! inside the call too (D1312), and each look at the answer runs
//! [`EntryWait::look`]: the window's own messages are handled, a request to
//! close it ends the wait and the game, and Escape cancels. No key and no
//! click reaches the game, during the wait or after it.

use neuron_client::input::keyboard::{KeyEvent, KeyEventKind, WM_SYSKEYDOWN, WM_SYSKEYUP};
use neuron_client::window::WindowEvent;

/// The seconds before Escape cancels (`MpTimeout`, when the reference opens
/// `NN_NetworkOperation`).
pub const CANCEL_AFTER: f64 = 5.0;
const VK_ESCAPE: u32 = 0x1b;

/// What a pump of the window's messages leaves.
#[derive(Debug, Default)]
pub struct Pumped {
    /// The window's events, in order.
    pub events: Vec<WindowEvent>,
    /// `WM_QUIT` was among the messages.
    pub quit: bool,
}

/// `PumpMessages` with the wait's keys for its router.
pub type WaitPump = Box<dyn FnMut(&mut WaitKeys) -> Pumped>;

/// The router of the wait's pumps: it takes each key.
#[derive(Debug, Default)]
pub struct WaitKeys {
    /// The keys that went down in a wait and have not come up.
    down: Vec<u32>,
    /// The keys that came up in the wait.
    up: Vec<u32>,
    /// Escape came up in this pump, after it went down in the wait.
    escape: bool,
}

impl WaitKeys {
    /// A key message: taken, but for the system's keys (Alt+F4 closes the
    /// window).
    pub fn key(&mut self, event: &KeyEvent) -> bool {
        if matches!(event.message, WM_SYSKEYDOWN | WM_SYSKEYUP) {
            return false;
        }
        if event.kind == KeyEventKind::Key {
            if event.down {
                if !event.repeat && !self.down.contains(&event.key) {
                    self.down.push(event.key);
                }
            } else {
                let pressed = self.down.contains(&event.key);
                self.down.retain(|&k| k != event.key);
                self.up.push(event.key);
                self.escape |= pressed && event.key == VK_ESCAPE;
            }
        }
        true
    }
}

#[cfg(windows)]
impl neuron_client::platform::window::InputRouter for WaitKeys {
    fn key_event(&mut self, event: &KeyEvent) -> bool {
        self.key(event)
    }
}

/// The game's router with the keys of the waits kept from it.
#[cfg(windows)]
pub struct AfterWait<'r, 'g> {
    /// The waits' hold of the window.
    pub wait: &'r mut EntryWait,
    /// The game's router.
    pub router: &'r mut crate::input_router::GameRouter<'g>,
}

#[cfg(windows)]
impl neuron_client::platform::window::InputRouter for AfterWait<'_, '_> {
    fn mouse_event(&mut self, event: neuron_client::input::mouse::MouseEvent) {
        self.router.mouse_event(event);
    }

    fn key_event(&mut self, event: &KeyEvent) -> bool {
        self.wait.swallows(event) || self.router.key_event(event)
    }

    fn ime_char(&mut self, unit: u16) {
        self.router.ime_char(unit);
    }
}

/// The pump of the calling thread's windows.
#[cfg(windows)]
#[must_use]
pub fn window_pump() -> WaitPump {
    use neuron_client::platform::window::{Pump, pump_routed};
    Box::new(|keys| match pump_routed(keys) {
        Pump::Events(events) => Pumped {
            events,
            quit: false,
        },
        Pump::Quit(_, events) => Pumped { events, quit: true },
    })
}

/// The waits' hold of the window.
#[derive(Default)]
pub struct EntryWait {
    /// The window's pump; none without a window.
    pub pump: Option<WaitPump>,
    keys: WaitKeys,
    /// The window's events the game has still to see.
    events: Vec<WindowEvent>,
    /// The player closed the window.
    closed: bool,
}

impl EntryWait {
    /// One look `elapsed` seconds into the wait; false ends the wait
    /// without an answer.
    pub fn look(&mut self, elapsed: f64) -> bool {
        let Some(pump) = self.pump.as_mut() else {
            return !self.closed;
        };
        self.keys.escape = false;
        let pumped = pump(&mut self.keys);
        self.closed |= pumped.quit;
        for event in pumped.events {
            match event {
                WindowEvent::CloseRequested => self.closed = true,
                WindowEvent::Mouse(_) | WindowEvent::ImeChar(_) => {}
                event => self.events.push(event),
            }
        }
        !self.closed && !(self.keys.escape && CANCEL_AFTER < elapsed)
    }

    /// After an entry: whether the player closed the window, and the keys
    /// that came up during it, which the key map still holds as down.
    pub fn end(&mut self, held: &mut Vec<(u32, u32)>) -> bool {
        for key in self.keys.up.drain(..) {
            held.retain(|&(k, _)| k != key);
        }
        std::mem::take(&mut self.closed)
    }

    /// The window's events of the waits, for the game's next pump.
    pub fn take_events(&mut self) -> Vec<WindowEvent> {
        std::mem::take(&mut self.events)
    }

    /// Whether a key message after the wait belongs to a key that went down
    /// in it: its repeats and its coming up, which the game does not see.
    pub fn swallows(&mut self, event: &KeyEvent) -> bool {
        if event.kind != KeyEventKind::Key || !self.keys.down.contains(&event.key) {
            return false;
        }
        if event.down && event.repeat {
            return true;
        }
        self.keys.down.retain(|&k| k != event.key);
        !event.down
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use neuron_client::input::keyboard::{Modifiers, WM_KEYDOWN, WM_KEYUP};
    use std::cell::RefCell;
    use std::rc::Rc;

    fn key(message: u32, key: u32, repeat: bool) -> KeyEvent {
        KeyEvent {
            kind: KeyEventKind::Key,
            key,
            down: matches!(message, WM_KEYDOWN | WM_SYSKEYDOWN),
            repeat,
            modifiers: Modifiers(0),
            message,
            wparam: key,
            lparam: 0,
        }
    }

    /// A wait whose pump takes what the test queues.
    #[allow(clippy::type_complexity)]
    fn wait() -> (EntryWait, Rc<RefCell<(Vec<KeyEvent>, Pumped)>>) {
        let queue: Rc<RefCell<(Vec<KeyEvent>, Pumped)>> = Rc::default();
        let from = Rc::clone(&queue);
        let pump: WaitPump = Box::new(move |keys| {
            let (messages, pumped) = &mut *from.borrow_mut();
            for m in messages.drain(..) {
                keys.key(&m);
            }
            std::mem::take(pumped)
        });
        let wait = EntryWait {
            pump: Some(pump),
            ..EntryWait::default()
        };
        (wait, queue)
    }

    #[test]
    fn escape_cancels_after_five_seconds_only() {
        let (mut w, queue) = wait();
        let press = || {
            vec![
                key(WM_KEYDOWN, VK_ESCAPE, false),
                key(WM_KEYUP, VK_ESCAPE, false),
            ]
        };
        queue.borrow_mut().0 = press();
        assert!(w.look(4.9), "too early");
        assert!(w.look(6.0), "and it does not count later");
        queue.borrow_mut().0 = press();
        assert!(!w.look(6.1));
        // One that was down before the wait does not cancel as it comes up.
        let (mut w, queue) = wait();
        queue.borrow_mut().0 = vec![key(WM_KEYUP, VK_ESCAPE, false)];
        assert!(w.look(6.0));
    }

    #[test]
    fn a_closed_window_ends_the_wait() {
        let (mut w, queue) = wait();
        queue.borrow_mut().1.events = vec![WindowEvent::CloseRequested];
        assert!(!w.look(0.1));
        assert!(!w.look(0.2), "each later wait of the entry too");
        assert!(w.end(&mut Vec::new()));
        assert!(!w.end(&mut Vec::new()), "told once");
        let (mut w, queue) = wait();
        queue.borrow_mut().1.quit = true;
        assert!(!w.look(0.1));
    }

    /// Alt+F4 stays the window's; the focus is told to the game afterwards;
    /// a click and a typed character are gone.
    #[test]
    fn the_windows_own_messages_stay_its_own() {
        use neuron_client::input::mouse::MouseEvent;
        let mut keys = WaitKeys::default();
        assert!(!keys.key(&key(WM_SYSKEYDOWN, 0x73, false)));
        assert!(keys.key(&key(WM_KEYDOWN, 0x73, false)));
        let (mut w, queue) = wait();
        queue.borrow_mut().1.events = vec![
            WindowEvent::FocusLost,
            WindowEvent::Mouse(MouseEvent::Button {
                index: 0,
                down: true,
                double_click: false,
            }),
            WindowEvent::ImeChar(0x41),
            WindowEvent::FocusGained,
        ];
        assert!(w.look(0.1));
        assert_eq!(
            w.take_events(),
            [WindowEvent::FocusLost, WindowEvent::FocusGained]
        );
        assert!(w.take_events().is_empty());
    }

    #[test]
    fn no_key_of_the_wait_reaches_the_game() {
        const A: u32 = 0x41;
        const B: u32 = 0x42;
        let (mut w, queue) = wait();
        // B was held before; A goes down and stays down past the end.
        queue.borrow_mut().0 = vec![key(WM_KEYUP, B, false), key(WM_KEYDOWN, A, false)];
        assert!(w.look(1.0));
        let mut held = vec![(B, 0), (0x43, 0)];
        assert!(!w.end(&mut held));
        assert_eq!(held, [(0x43, 0)], "B is let go of");
        assert!(w.swallows(&key(WM_KEYDOWN, A, true)));
        assert!(w.swallows(&key(WM_KEYUP, A, false)));
        assert!(!w.swallows(&key(WM_KEYDOWN, A, false)), "a new press is");
        assert!(!w.swallows(&key(WM_KEYUP, A, false)));
        assert!(!w.swallows(&key(WM_KEYDOWN, B, false)));
    }
}
