//! What the main window's activation and its close command do to the game
//! (`window.cpp`'s `OnActivateApp` and `OnSysCommandClose`, `main.cpp`'s
//! loop): in single player no frame runs while another application is in
//! front, and the close button and Alt+F4 open the exit question instead of
//! closing the window.

use neuron_client::ui::tree::Ui;
use neuron_client::window::WindowEvent;

use crate::neuronet::{error, exit, network_operation};

/// `G_bAppActive` and `G_bPresentAllowed`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowGate {
    active: bool,
    frame_runs: bool,
}

impl Default for WindowGate {
    fn default() -> Self {
        Self {
            active: true,
            frame_runs: true,
        }
    }
}

impl WindowGate {
    /// `ClientAppIsActive`.
    #[must_use]
    pub fn active(&self) -> bool {
        self.active
    }

    /// `ClientPresentAllowed`: whether the loop runs its frame.
    #[must_use]
    pub fn frame_runs(&self) -> bool {
        self.frame_runs
    }

    /// The window's events of one pump, in order. The close command asks
    /// nothing while the application is inactive or an error or connection
    /// box is up; a second one while the question is up does nothing. True:
    /// the window is to go, since there is no interface to ask with.
    pub fn events(
        &mut self,
        events: &[WindowEvent],
        single_player: bool,
        mut ui: Option<&mut Ui>,
    ) -> bool {
        let mut destroy = false;
        for event in events {
            match *event {
                WindowEvent::Activated(active) => {
                    self.active = active;
                    self.frame_runs = active || !single_player;
                }
                WindowEvent::CloseRequested if self.active => match ui.as_deref_mut() {
                    Some(ui) => {
                        if error::find(ui).is_none() && network_operation::find(ui).is_none() {
                            let _ = exit::open(ui, false);
                        }
                    }
                    None => destroy = true,
                },
                _ => {}
            }
        }
        destroy
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use neuron_client::ui::widescreen::Surface;

    fn ui() -> Ui {
        let mut ui = Ui::new(Surface::new(1024, 768));
        crate::neuronet::register(&mut ui.factory);
        ui
    }

    #[test]
    fn single_player_is_held_behind_another_window() {
        for single_player in [true, false] {
            let mut gate = WindowGate::default();
            assert!(gate.active() && gate.frame_runs());
            gate.events(&[WindowEvent::Activated(false)], single_player, None);
            assert!(!gate.active());
            assert_eq!(gate.frame_runs(), !single_player);
            gate.events(&[WindowEvent::Activated(true)], single_player, None);
            assert!(gate.active() && gate.frame_runs());
        }
        // Away and back within one pump.
        let mut gate = WindowGate::default();
        let events = [WindowEvent::Activated(false), WindowEvent::Activated(true)];
        gate.events(&events, true, None);
        assert!(gate.frame_runs());
    }

    #[test]
    fn the_close_command_asks_before_it_quits() {
        const CLOSE: &[WindowEvent] = &[WindowEvent::CloseRequested];
        let mut gate = WindowGate::default();
        let mut ui = ui();
        assert!(!gate.events(&[WindowEvent::FocusLost], true, Some(&mut ui)));
        assert!(exit::find(&ui).is_none());
        assert!(!gate.events(CLOSE, true, Some(&mut ui)));
        let question = exit::find(&ui).expect("the question");
        // Once more, while it is up.
        assert!(!gate.events(CLOSE, true, Some(&mut ui)));
        assert_eq!(exit::find(&ui), Some(question));
        assert_eq!(ui.registered().filter(|&n| n == question).count(), 1);
        // Without an interface the window goes.
        assert!(gate.events(CLOSE, true, None));
    }

    #[test]
    fn the_close_command_is_ignored_under_a_box_and_behind_another_window() {
        const CLOSE: &[WindowEvent] = &[WindowEvent::CloseRequested];
        let mut gate = WindowGate::default();
        let mut ui = ui();
        network_operation::open(&mut ui, 0x6b).expect("the connection box");
        gate.events(CLOSE, true, Some(&mut ui));
        assert!(exit::find(&ui).is_none());
        network_operation::close(&mut ui);

        let error = error::open(&mut ui, 0x73b, None).expect("the error box");
        gate.events(CLOSE, true, Some(&mut ui));
        assert!(exit::find(&ui).is_none());
        ui.delete_tree(error);

        gate.events(&[WindowEvent::Activated(false)], true, None);
        assert!(!gate.events(CLOSE, true, Some(&mut ui)));
        assert!(exit::find(&ui).is_none());
        gate.events(&[WindowEvent::Activated(true)], true, None);
        gate.events(CLOSE, true, Some(&mut ui));
        assert!(exit::find(&ui).is_some());
    }
}
