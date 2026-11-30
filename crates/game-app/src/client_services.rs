//! The services of the client's own state (`GetPlayerObjRW` and the
//! like): the context wraps the services the interface was given in
//! [`ClientServices`], which answers from the [`ClientServiceState`] the
//! client's states keep and forwards every other call. The HUD command
//! dispatcher's services ([`crate::hud_events::EventServices`]) wrap these
//! in turn.

use std::cell::RefCell;
use std::rc::Rc;

use neuron_client::ui::services::{ImeBox, MontageTile, SystemCursor, UiServices};
use neuron_client::ui::tree::NodeId;

/// What the client's states tell the services.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ClientServiceState {
    /// The client has the player's ship (`GetPlayerObjRW` not null). The
    /// space state sets it at the end of its update, from the client's
    /// objects, and clears it when it ends; the interface's update, the
    /// HUD's commands and the HUD's render read it after that and before
    /// the next change of the objects (D1116).
    pub player_ship: bool,
}

/// The given services, but the client's state.
pub struct ClientServices {
    /// The services the interface had.
    pub inner: Box<dyn UiServices>,
    /// The client's state.
    pub state: Rc<RefCell<ClientServiceState>>,
}

impl UiServices for ClientServices {
    fn find_ui_sound_slot(&mut self, name: &[u8]) -> i32 {
        self.inner.find_ui_sound_slot(name)
    }
    fn play_or_rewind_ui_sound_slot(&mut self, slot: u32) {
        self.inner.play_or_rewind_ui_sound_slot(slot);
    }
    fn play_ui_sound_slot(&mut self, slot: u32) {
        self.inner.play_ui_sound_slot(slot);
    }
    fn play_ui_sound_slot_flag1(&mut self, slot: u32) {
        self.inner.play_ui_sound_slot_flag1(slot);
    }
    fn stop_ui_sound_slot(&mut self, slot: u32) {
        self.inner.stop_ui_sound_slot(slot);
    }
    fn play_ui_rollover_sound(&mut self) {
        self.inner.play_ui_rollover_sound();
    }
    fn play_sound_arch(&mut self, name: &[u8]) {
        self.inner.play_sound_arch(name);
    }
    fn post_command(&mut self, command: u32) {
        self.inner.post_command(command);
    }
    fn montage_tile(&mut self, path: &[u8]) -> Option<MontageTile> {
        self.inner.montage_tile(path)
    }
    fn perf_option(&mut self, name: &[u8]) -> f32 {
        self.inner.perf_option(name)
    }
    fn key_binding_name(&mut self, command: i32) -> Option<Vec<u16>> {
        self.inner.key_binding_name(command)
    }
    fn set_system_cursor(&mut self, cursor: SystemCursor) {
        self.inner.set_system_cursor(cursor);
    }
    fn skip_local_server_tick(&mut self) -> bool {
        self.inner.skip_local_server_tick()
    }
    fn mouse_buttons(&mut self) -> u32 {
        self.inner.mouse_buttons()
    }
    fn letterbox_visible(&mut self) -> bool {
        self.inner.letterbox_visible()
    }
    fn intro_environment(&mut self) -> bool {
        self.inner.intro_environment()
    }
    /// The client's answer (D1116's player part removed).
    fn player_ship(&mut self) -> bool {
        self.state.borrow().player_ship
    }
    fn game_option(&mut self, index: u32) -> i32 {
        self.inner.game_option(index)
    }
    fn knowledge_map_reveal(&mut self, ids: u32) {
        self.inner.knowledge_map_reveal(ids);
    }
    fn data_file(&mut self, path: &[u8]) -> Option<Vec<u8>> {
        self.inner.data_file(path)
    }
    fn elapsed_time(&mut self) -> f64 {
        self.inner.elapsed_time()
    }
    fn mouse_set_cursor(&mut self, name: &[u8]) {
        self.inner.mouse_set_cursor(name);
    }
    fn input_focus(&mut self) -> Option<NodeId> {
        self.inner.input_focus()
    }
    fn push_input_focus(&mut self, node: NodeId) {
        self.inner.push_input_focus(node);
    }
    fn pop_input_focus(&mut self, node: NodeId) {
        self.inner.pop_input_focus(node);
    }
    fn register_event(&mut self, node: NodeId, msg: u32) {
        self.inner.register_event(node, msg);
    }
    fn unregister_event(&mut self, node: NodeId, msg: u32) {
        self.inner.unregister_event(node, msg);
    }
    fn create_ime_box(&mut self, owner: NodeId) -> Option<Box<dyn ImeBox>> {
        self.inner.create_ime_box(owner)
    }
    fn clear_ime_focus(&mut self) {
        self.inner.clear_ime_focus();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_player_ship_is_the_clients_and_the_rest_passes_through() {
        // An inner service whose answers differ from the trait's defaults, so
        // a missing forward (which would fall back to them) fails.
        struct Inner;
        impl UiServices for Inner {
            fn player_ship(&mut self) -> bool {
                true
            }
            fn game_option(&mut self, index: u32) -> i32 {
                0x100 + index as i32
            }
        }
        let mut services = ClientServices {
            inner: Box::new(Inner),
            state: Rc::default(),
        };
        assert!(!services.player_ship());
        services.state.borrow_mut().player_ship = true;
        assert!(services.player_ship());
        assert_eq!(services.game_option(7), 0x107);
    }
}
