//! The client's side of the location controller (`menu_universe_base.cpp`,
//! work package P5.9): what a controller step does to the interface, the
//! sound and the player, over the client's parts.
//!
//! [`ClientLocationHost`] borrows the parts a step touches; the gameflow
//! state makes one for each step. The player's base change and a failed
//! synchronisation are kept on the host for the state to apply, since the
//! link they change is the controller's server during the step.
//!
//! The room runtimes are the data side of `CreateRoomRuntime`
//! (`room_runtime`), with their props' engine instances when the host has
//! an engine ([`ClientLocationHost::engine`]: the client's engine lends
//! its instance calls beside the UI and the sound). Not yet the host's: the base's solar and visit flags
//! after its load (`StoryStarForgetLastObjective` and the visit tail of
//! `SetPlayerBaseId`), the rest of the room's runtime and its scenes
//! (`RoomControlPlayScenes`), and the navigation bar's rooms
//! (`OnLocationEntered`). They are P5.9's next
//! increments; until then those calls do nothing.

use std::collections::BTreeMap;

use game_sim::data::config::GameData;
use game_sim::data::{DataSource, Reports};
use game_sim::protocol::base_props::CharacterProperties;
use neuron_client::scene_script::ScriptModule;
use neuron_client::ui::tree::{NodeId, Property, Ui};
use neuron_core::rng::CrtRand;

use super::location_controller::LocationHost;
use super::market::ClientMarket;
use super::nav_bar;
use super::room_data::RoomData;
use super::room_runtime::{self, RoomRuntime, RuntimeInputs};
use crate::audio::SoundCalls;
use crate::engine_instance::InstanceEngine;
use crate::oracle::engine::engine_instance_line;
use crate::oracle::room::{
    room_animations_line, room_char_line, room_flashlights_line, room_pads_line,
    room_prop_load_line, room_runtime_line,
};
use crate::oracle::script::OracleScript;

/// The inventory window `NotifyInventoryLocationLeft` tells.
const INVENTORY: &[u8] = b"NN_Inventory";

/// The property `NotifyInventoryLocationLeft` sets on it.
const INVENTORY_LOCATION_LEFT: i32 = 0x4b;

/// A base change's player state (`SetPlayerBaseId`,
/// `SetPlayerFactionScratch`, `SetGameflowLocationBase`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BaseChange {
    /// The new base (`G_PlayerBaseId`, `G_GameflowLocationBase`).
    pub base: u32,
    /// The location entered with it (`G_PlayerFactionScratch`).
    pub location: u32,
}

/// The controller's host over the client's parts.
pub struct ClientLocationHost<'a> {
    /// The data the rooms' files are read from.
    pub source: &'a dyn DataSource,
    /// The client's scene-script module, which the rooms' set scripts run in.
    pub scripts: &'a mut ScriptModule,
    /// The reports of the rooms' reads.
    pub reports: &'a mut Reports,
    /// The client's sound calls.
    pub sound: &'a mut dyn SoundCalls,
    /// The C runtime's `rand`.
    pub rand: &'a mut CrtRand,
    /// The interface, when the client has one.
    pub ui: Option<&'a mut Ui>,
    /// The oracle mode's script, which notes the room screens.
    pub oracle: Option<&'a mut OracleScript>,
    /// The arrival text's window (`G_NnArrivalText`), when the client keeps
    /// one.
    pub arrival_text: Option<&'a mut Option<NodeId>>,
    /// The game data the room runtimes read (the RtcSlider, the goods);
    /// without it no runtime is made.
    pub game: Option<&'a GameData>,
    /// `GetPlayerShipArchetypeId`: 0 without a ship.
    pub player_ship_archetype: u32,
    /// `GetPlayerConnectionId`: another session's character is an rpc.
    pub player_connection: u32,
    /// The engine the room props' instances are made in; without it the
    /// props have none.
    pub engine: Option<&'a mut dyn InstanceEngine>,
    /// The render surface's width and height (`G_RenderSurfaceWidth`,
    /// `G_RenderSurfaceHeight`), for the rooms' cameras.
    pub surface: (u32, u32),
    /// The room runtimes made, by room.
    pub runtimes: &'a mut BTreeMap<u32, RoomRuntime>,
    /// The oracle's `layout.jsonl` lines and the frame of its records, in
    /// the oracle mode.
    pub layout: Option<(&'a mut Vec<String>, u32)>,
    /// Single player (`SinglePlayer()`).
    pub single_player: bool,
    /// A synchronisation failed: single player asks to quit
    /// (`SetClientQuitRequested(true)`), multiplayer is disconnected
    /// (`G_bServerDisconnected`).
    pub sync_failed: bool,
    /// The last base change of the step.
    pub base_change: Option<BaseChange>,
}

/// The parts a host borrows that are the location's own until the client
/// keeps them: the scene-script module, the reads' reports and the `rand`
/// state.
#[derive(Default)]
pub struct LocationParts {
    /// The scene-script module the rooms' set scripts run in.
    pub scripts: ScriptModule,
    /// The reports of the rooms' reads.
    pub reports: Reports,
    /// The C runtime's `rand`.
    pub rand: CrtRand,
    /// The room runtimes made, by room.
    pub runtimes: BTreeMap<u32, RoomRuntime>,
}

impl LocationParts {
    /// A host over these parts and the given ones, with no change kept yet.
    pub fn host<'a>(
        &'a mut self,
        source: &'a dyn DataSource,
        sound: &'a mut dyn SoundCalls,
        ui: Option<&'a mut Ui>,
        oracle: Option<&'a mut OracleScript>,
        single_player: bool,
    ) -> ClientLocationHost<'a> {
        ClientLocationHost {
            source,
            scripts: &mut self.scripts,
            reports: &mut self.reports,
            sound,
            rand: &mut self.rand,
            ui,
            oracle,
            arrival_text: None,
            game: None,
            player_ship_archetype: 0,
            player_connection: 0,
            engine: None,
            surface: (1024, 768),
            runtimes: &mut self.runtimes,
            layout: None,
            single_player,
            sync_failed: false,
            base_change: None,
        }
    }
}

impl ClientLocationHost<'_> {
    /// The interface's window `name`, when there is one.
    fn find(&mut self, name: &[u8]) -> Option<(&mut Ui, NodeId)> {
        let ui = self.ui.as_deref_mut()?;
        let id = ui.find_by_name(name)?;
        Some((ui, id))
    }
}

impl LocationHost for ClientLocationHost<'_> {
    fn read_room(&mut self, file: &[u8]) -> RoomData {
        RoomData::read(self.source, file, self.scripts, self.reports)
    }
    fn sound(&mut self) -> &mut dyn SoundCalls {
        &mut *self.sound
    }
    fn rand(&mut self) -> i32 {
        self.rand.rand()
    }
    /// The base's solar and visit flags are not the host's yet (module
    /// documentation).
    fn base_loaded(&mut self, _base: u32) {}
    fn sync_failed(&mut self) {
        self.sync_failed = true;
    }
    /// `CreateRoomRuntime`'s data side (`room_runtime::create`), kept by
    /// room; in the oracle mode its `roompads` and `roomruntime` records.
    fn create_room_runtime(
        &mut self,
        room: u32,
        base: u32,
        data: &RoomData,
        market: Option<&ClientMarket>,
    ) {
        let Some(game) = self.game else {
            return;
        };
        let inputs = RuntimeInputs {
            game,
            market,
            player_ship_archetype: self.player_ship_archetype,
            surface: self.surface,
        };
        let runtime = room_runtime::create(
            room,
            base,
            data,
            &inputs,
            self.engine.as_deref_mut(),
            self.reports,
        );
        if let Some((lines, frame)) = self.layout.as_mut() {
            // A PetalDB prop's instance loads before its record, an
            // archetype's after it (`FObjectProp::Load`).
            for prop in &runtime.props {
                let instance = prop.loaded.as_ref().map(|l| {
                    let mesh = prop.mesh.as_deref().unwrap_or_default();
                    engine_instance_line(*frame, mesh, l, Some(&prop.scripts), true)
                });
                let petal = matches!(prop.category, 0 | 5 | 6);
                if petal && let Some(l) = &instance {
                    lines.push(l.clone());
                }
                lines.push(room_prop_load_line(*frame, prop));
                if !petal && let Some(l) = instance {
                    lines.push(l);
                }
            }
            lines.push(room_animations_line(*frame, &runtime, data));
            lines.push(room_pads_line(*frame, &runtime));
            lines.push(room_runtime_line(*frame, &runtime));
            lines.push(room_flashlights_line(*frame, &runtime));
        }
        self.runtimes.insert(room, runtime);
    }
    /// `DestroyRoomRuntime`: its props' instances and material entries
    /// given back to the engine.
    fn destroy_room_runtime(&mut self, room: u32) {
        if let Some(mut runtime) = self.runtimes.remove(&room)
            && let Some(engine) = self.engine.as_deref_mut()
        {
            runtime.destroy(engine);
        }
    }
    /// `RoomControlUpdateCharacter`; in the oracle mode its `roomcharupd`
    /// record.
    fn update_room_character(&mut self, props: &CharacterProperties) {
        let Some(runtime) = self.runtimes.get_mut(&props.room_id) else {
            return;
        };
        if let Some(update) = runtime.update_character(props, self.player_connection)
            && let Some((lines, frame)) = self.layout.as_mut()
        {
            lines.push(room_char_line(*frame, props.room_id, props.key, update));
        }
    }
    /// `NavBarEnsure`'s window; the room's scenes and the bar's rooms are
    /// not the host's yet (module documentation).
    fn room_entered(&mut self, _room: u32) {
        if let Some(ui) = self.ui.as_deref_mut() {
            let _ = nav_bar::ensure(ui);
        }
    }
    /// `NavBarDestroy`: the "NavBar" window, if there is one, destroyed.
    fn nav_bar_destroy(&mut self) {
        if let Some((ui, id)) = self.find(nav_bar::NAME) {
            ui.destroy(id);
        }
    }
    /// `NnArrivalTextDestroy` on the client's arrival text window.
    fn arrival_text_destroy(&mut self) {
        if let (Some(ui), Some(window)) = (self.ui.as_deref_mut(), self.arrival_text.as_deref_mut())
        {
            crate::neuronet::arrival_text::destroy(ui, window);
        }
    }
    /// `NotifyInventoryLocationLeft`: property 0x4b on "NN_Inventory", when
    /// it is a control.
    fn inventory_location_left(&mut self) {
        if let Some((ui, id)) = self.find(INVENTORY)
            && ui.win_control(id).is_some()
        {
            let _ = ui.property(id, Property::Other(INVENTORY_LOCATION_LEFT, 0, 0));
        }
    }
    fn base_changed(&mut self, base: u32, location: u32) {
        self.base_change = Some(BaseChange { base, location });
    }
    fn screen_room(&mut self, location: u32) {
        if let Some(script) = self.oracle.as_deref_mut() {
            script.note_screen("room", location);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::Silent;

    /// No files.
    struct Nothing;

    impl DataSource for Nothing {
        fn read(&self, _: &[u8]) -> Option<Vec<u8>> {
            None
        }
    }

    #[test]
    fn the_host_keeps_the_player_state_for_the_gameflow_state() {
        let source = Nothing;
        let mut parts = LocationParts::default();
        let mut sound = Silent::default();
        let mut host = parts.host(&source, &mut sound, None, None, true);
        assert_eq!(host.rand(), 41, "the CRT's first rand");
        host.base_changed(7, 70);
        host.sync_failed();
        // Without an interface the window calls do nothing.
        host.nav_bar_destroy();
        host.inventory_location_left();
        host.room_entered(70);
        assert_eq!(
            host.base_change,
            Some(BaseChange {
                base: 7,
                location: 70
            })
        );
        assert!(host.sync_failed);
        assert_eq!(host.read_room(b"missing.ini"), RoomData::default());
    }
}
