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

use crate::ui_sounds::UiSoundCall;

/// What the client's states tell the services.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ClientServiceState {
    /// The client has the player's ship (`GetPlayerObjRW` not null). The
    /// space state sets it at the end of its update, from the client's
    /// objects, and clears it when it ends; the interface's update, the
    /// HUD's commands and the HUD's render read it after that and before
    /// the next change of the objects, so no reader sees it stale.
    pub player_ship: bool,
    /// `G_bNnScreenUp`, the location's transition and the player's base
    /// (`GetPlayerBaseId`), brought in line with the client before each
    /// interface update.
    pub nn_screen_up: bool,
    pub location_in_transition: bool,
    pub docked: bool,
    /// `G_bMissionBriefingContinue`: the briefing's nav map asked the
    /// briefing to leave.
    pub mission_briefing_continue: bool,
    /// The client's performance options (`FindPerfOption`'s registry) once
    /// the start-up loaded them; `None` leaves the question to the given
    /// services.
    pub perf: Option<crate::perf_options::PerfOptions>,
    /// The engine's game options (`GetGameOption`), brought in line with
    /// the client's interface before each interface update; `None` leaves
    /// the question to the given services.
    pub game_options: Option<neuron_client::engine::options::GameOptions>,
    /// `DestroyWindow(g_client.window)` was asked for (`NN_Exit`'s quit):
    /// the main loop destroys the window after the frame's tick, as it does
    /// for a close request.
    pub destroy_window: bool,
    /// The performance options whose applied value the options screen
    /// moved (`SetPerfOptionValue`'s apply), in registry order, with the
    /// new value: the main loop runs the applies of the engine and the
    /// window (`ApplyGammaRampOption`, `ApplyHighDetailTextures`,
    /// `ApplyMaterialRecordOption`, `ApplyMouseSpeedOption`).
    pub perf_applies: Vec<(usize, f32)>,
    /// The panels' `SetGameSessionFlags(mask, set)` calls since the client
    /// last applied them, in order: the client applies each to its word
    /// (`PlayerState::session_flags`) and sends the server the new word
    /// (`crate::session_flags::set_game_session_flags`).
    pub session_writes: Vec<(u32, bool)>,
    /// The cinematic letterbox is up (`IsLetterboxVisible`): the client
    /// sets it from its letterbox before each interface update, and the
    /// space state again after its own update.
    pub letterbox: bool,
    /// `ShouldSkipLocalServerTick` (the server tick's pause depth above
    /// zero, in single player): the client sets it whenever the depth
    /// changes ([`crate::timing::ClientTiming::set_server_tick_pause`]'s
    /// callers) and before each interface update.
    pub skip_local_server_tick: bool,
    /// The names a format string's values stand for, read from the
    /// session's game data once per server (`UiServices::fmt_name_ids`).
    pub fmt_names: Option<std::rc::Rc<FmtNameTable>>,
    /// The reputation instances' names as the vibe store held them when
    /// the client last brought the services in line (before each interface
    /// update and the story star's tick; `UiServices::rep_instance_name`).
    pub rep_names: Option<std::rc::Rc<RepNameTable>>,
    /// The instances whose name a format rebuilt from its second name since
    /// the client last applied them, in order: the client stores each
    /// rebuilt name in the vibe store (`Vibe::SetName`).
    pub rep_name_writes: Vec<i32>,
    /// `BindClientBackgroundMusic` finds a source: the client sets it from
    /// its sounds before each interface update.
    pub background_music_bound: bool,
    /// The keys the windows revealed (`KnowledgeMapReveal`) since the
    /// client last applied them, in order: the client marks each in the
    /// player's visit map through its KnowledgeMap
    /// ([`crate::neuronet::knowledge_map`]) and tells the server each
    /// change.
    pub reveals: Vec<u32>,
    /// The pause menu's options row asked for the in-game preferences
    /// window (`WinFactoryCreate("NN_Preferences", ..., 0, 0)`), which the
    /// client opens with its context at the next interface update.
    pub open_preferences: bool,
    /// `QueueLoadGameCharacter(id, auto_save)` from a window, which the
    /// client's frame takes after the interface update; the last flag is
    /// the load and save window's `FadeIn(true)` after it (the story star's
    /// autosave reload has none).
    pub queued_load: Option<(Vec<u8>, bool, bool)>,
    /// `SetClientQuitRequested(true)` from a window (the forced mission
    /// log's main menu), which the client takes after the interface update.
    pub quit_requested: bool,
    /// `MenuNavSetIntroModeRequest(mode)` from a window, which the client
    /// takes before the quit that follows it.
    pub intro_mode_request: Option<i32>,
    /// The windows' UI sound calls and the requests' sound pauses since
    /// the client last played them, in call order: the client plays them
    /// on its sounds after the update or the dispatch that made them
    /// ([`crate::ui_sounds::play_requests`], divergence D1306).
    pub sound_requests: Vec<crate::ui_sounds::ClientSoundRequest>,
    /// The dealers' purchases (`NN_Inventory::BuyFromDealer`'s market and
    /// server calls) since the client last made them, in order.
    pub dealer_buys: Vec<crate::neuronet::inventory::DealerBuy>,
    /// The inventory's sales (`NN_Inventory::SellSelected`) since the
    /// client last made them, in order.
    pub dealer_sells: Vec<crate::neuronet::inventory::DealerSell>,
    /// The inventory's equip changes (`NN_Inventory::ToggleEquip`) since
    /// the client last made them, in order.
    pub equip_changes: Vec<crate::neuronet::inventory::EquipChange>,
    /// `IsClientIntroEnvironment`: the intro menu is the current state, as
    /// the state machine last entered one.
    pub intro_environment: bool,
    /// `IsClientServerTickPaused` (the pause depth above zero, in single
    /// player and multiplayer alike), set with
    /// [`ClientServiceState::skip_local_server_tick`].
    pub server_tick_paused: bool,
}

/// A reputation instance's name as `MiscUtilAppendRepInstanceName` writes
/// it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RepName {
    /// The display name, or the second name's text when it is empty.
    pub text: Vec<u16>,
    /// The display name was empty, so `text` is the rebuilt one, which the
    /// format stores (`Vibe::SetName`).
    pub rebuilt: bool,
}

/// The names of the vibe store's instances that write text, by key, as
/// `Vibe::GetName` finds them (a dynamic record before a static one).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RepNameTable {
    pub names: std::collections::BTreeMap<i32, RepName>,
}

impl RepNameTable {
    /// The table of `vibes`, rebuilding an empty display name from the
    /// second name with `rebuild` (`FmtStrSprintf(&Name2, Rebuilt, 0x18)`).
    /// An instance with neither writes nothing and is left out, as an
    /// unknown one.
    pub fn from_vibes(
        vibes: &RefCell<&mut game_sim::data::vibe::Vibes>,
        rebuild: &dyn Fn(&game_sim::protocol::fmtstr::FmtStr) -> Vec<u16>,
    ) -> Self {
        let writes = |v: &game_sim::data::vibe::VibeValue| {
            !v.display_name.is_empty() || v.name2.mad_lib_id != 0
        };
        let keys: Vec<i32> = {
            let store = vibes.borrow();
            store
                .statics
                .slots
                .iter()
                .filter(|slot| writes(&slot.value))
                .map(|slot| slot.key)
                .chain(
                    store
                        .dynamic
                        .iter()
                        .filter(|(_, v)| writes(v))
                        .map(|(&key, _)| key),
                )
                .collect()
        };
        let mut names = std::collections::BTreeMap::new();
        for key in keys {
            // The lookup `GetName` makes: the dynamic record first, the
            // static store's search else.
            let found = vibes.borrow_mut().name(key);
            let Some((_, name2, display)) = found else {
                continue;
            };
            let name = if display.is_empty() {
                RepName {
                    text: rebuild(&name2),
                    rebuilt: true,
                }
            } else {
                RepName {
                    text: display,
                    rebuilt: false,
                }
            };
            names.insert(key, name);
        }
        Self { names }
    }
}

/// The text ids of the game's systems, bases, goods, factions and zones,
/// by id, as `FmtStrSprintf` and `KnowledgeMapRevealFmtStr` read them
/// (`Universe::get_system(id)->GetStridName()`, `Universe::get_base`,
/// `GoodList::find_by_id`, `Reputation::get_name`, `Universe::get_zone`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FmtNameTable {
    pub systems: std::collections::BTreeMap<u32, u32>,
    pub bases: std::collections::BTreeMap<u32, u32>,
    pub goods: std::collections::BTreeMap<u32, u32>,
    pub factions: std::collections::BTreeMap<u32, u32>,
    pub zones: std::collections::BTreeMap<u32, u32>,
}

impl FmtNameTable {
    /// The table of a session's game data.
    #[must_use]
    pub fn from_data(data: &game_sim::data::config::GameData) -> Self {
        let bits = |v: i32| v.cast_unsigned();
        let universe = &data.universe;
        Self {
            systems: universe
                .systems
                .iter()
                .map(|(&id, s)| (id, bits(s.strid_name)))
                .collect(),
            bases: universe
                .bases
                .iter()
                .map(|(&id, b)| (id, bits(b.strid_name)))
                .collect(),
            goods: data
                .goods
                .by_id()
                .map(|(id, g)| (id, bits(g.ids_name)))
                .collect(),
            factions: data
                .reputation
                .groups()
                .map(|(id, _)| (id, data.reputation.get_name(id)))
                .collect(),
            zones: universe
                .zones
                .iter()
                .map(|(&id, z)| (id, bits(z.ids_name)))
                .collect(),
        }
    }

    /// The text id of a value by its tag (`'S'`, `'B'`, `'G'`, `'F'`,
    /// `'Z'`); `None` for an unknown id or another tag.
    #[must_use]
    pub fn name_ids(&self, tag: u16, id: u32) -> Option<u32> {
        let map = match tag {
            0x53 => &self.systems,
            0x42 => &self.bases,
            0x47 => &self.goods,
            0x46 => &self.factions,
            0x5a => &self.zones,
            _ => return None,
        };
        map.get(&id).copied()
    }
}

/// The given services, but the client's state.
pub struct ClientServices {
    /// The services the interface had.
    pub inner: Box<dyn UiServices>,
    /// The client's state.
    pub state: Rc<RefCell<ClientServiceState>>,
}

impl ClientServiceState {
    /// A server tick pause's `PauseAllClientSounds` or
    /// `ResumePausedClientSounds`, queued after the sound calls made
    /// before it.
    pub fn push_pause(&mut self, pause: crate::timing::SoundPause) {
        self.sound_requests
            .push(crate::ui_sounds::ClientSoundRequest::Pause(pause));
    }
}

impl ClientServices {
    fn queue(&mut self, call: UiSoundCall) {
        self.state
            .borrow_mut()
            .sound_requests
            .push(crate::ui_sounds::ClientSoundRequest::Ui(call));
    }
}

impl UiServices for ClientServices {
    /// The client's table (`FindUiSoundSlot`).
    fn find_ui_sound_slot(&mut self, name: &[u8]) -> i32 {
        crate::ui_sounds::find_ui_sound_slot(name)
    }
    /// Queued for the client (D1306), as are the other slot calls.
    fn play_or_rewind_ui_sound_slot(&mut self, slot: u32) {
        self.queue(UiSoundCall::PlayOrRewind(slot));
    }
    fn play_ui_sound_slot(&mut self, slot: u32) {
        self.queue(UiSoundCall::Play(slot));
    }
    fn play_ui_sound_slot_flag1(&mut self, slot: u32) {
        self.queue(UiSoundCall::PlayFlag1(slot));
    }
    fn stop_ui_sound_slot(&mut self, slot: u32) {
        self.queue(UiSoundCall::Stop(slot));
    }
    /// `PlayUiRolloverSound`'s gate is tested now, as the window calls:
    /// only in the intro environment or with the server tick held.
    fn play_ui_rollover_sound(&mut self) {
        let open = {
            let state = self.state.borrow();
            state.intro_environment || state.server_tick_paused
        };
        if open {
            self.queue(UiSoundCall::Rollover);
        }
    }
    fn play_sound_arch(&mut self, name: &[u8]) {
        self.queue(UiSoundCall::Arch(name.to_vec()));
    }
    fn start_sound_arch(&mut self, name: &[u8]) {
        self.queue(UiSoundCall::ArchStart(name.to_vec()));
    }
    fn stop_sound_arch(&mut self, name: &[u8]) {
        self.queue(UiSoundCall::ArchStop(name.to_vec()));
    }
    fn posted_command(&mut self, command: u32) {
        self.inner.posted_command(command);
    }
    fn montage_tile(&mut self, path: &[u8]) -> Option<MontageTile> {
        self.inner.montage_tile(path)
    }
    /// `FindPerfOption(name)->Applied` from the client's options, when it
    /// has loaded them and knows the name.
    fn perf_option(&mut self, name: &[u8]) -> f32 {
        let applied = self
            .state
            .borrow()
            .perf
            .as_ref()
            .and_then(|perf| perf.applied(name));
        applied.unwrap_or_else(|| self.inner.perf_option(name))
    }
    fn key_binding_name(&mut self, command: i32) -> Option<Vec<u16>> {
        self.inner.key_binding_name(command)
    }
    fn set_system_cursor(&mut self, cursor: SystemCursor) {
        self.inner.set_system_cursor(cursor);
    }
    /// `ShouldSkipLocalServerTick` as the client set it, or the given
    /// services' answer.
    fn skip_local_server_tick(&mut self) -> bool {
        self.state.borrow().skip_local_server_tick || self.inner.skip_local_server_tick()
    }
    fn server_tick_paused(&mut self) -> bool {
        self.state.borrow().server_tick_paused || self.inner.server_tick_paused()
    }
    fn mouse_buttons(&mut self) -> u32 {
        self.inner.mouse_buttons()
    }
    fn letterbox_visible(&mut self) -> bool {
        self.state.borrow().letterbox || self.inner.letterbox_visible()
    }
    /// The client's answer.
    fn intro_environment(&mut self) -> bool {
        self.state.borrow().intro_environment || self.inner.intro_environment()
    }
    /// The client's answer.
    fn player_ship(&mut self) -> bool {
        self.state.borrow().player_ship
    }
    fn nn_screen_up(&mut self) -> bool {
        self.state.borrow().nn_screen_up
    }
    fn location_in_transition(&mut self) -> bool {
        self.state.borrow().location_in_transition
    }
    fn docked(&mut self) -> bool {
        self.state.borrow().docked
    }
    /// `GetGameOption(index)`: the engine's options once the client has
    /// handed them over, else the given services' answer.
    fn game_option(&mut self, index: u32) -> i32 {
        let option = self
            .state
            .borrow()
            .game_options
            .as_ref()
            .map(|options| options.get(index));
        option.unwrap_or_else(|| self.inner.game_option(index))
    }
    fn background_music_bound(&mut self) -> bool {
        self.state.borrow().background_music_bound || self.inner.background_music_bound()
    }
    /// Queued for the client ([`ClientServiceState::reveals`]).
    fn knowledge_map_reveal(&mut self, ids: u32) {
        self.state.borrow_mut().reveals.push(ids);
    }
    /// From the client's name table when it has one; otherwise the given
    /// services'.
    fn fmt_name_ids(&self, tag: u16, id: u32) -> Option<u32> {
        match self.state.borrow().fmt_names.as_deref() {
            Some(table) => table.name_ids(tag, id),
            None => self.inner.fmt_name_ids(tag, id),
        }
    }
    /// From the client's table when it has one (a rebuilt name kept for
    /// the client to store); otherwise the given services'.
    fn rep_instance_name(&self, id: i32) -> Option<Vec<u16>> {
        let mut state = self.state.borrow_mut();
        let Some(table) = state.rep_names.clone() else {
            drop(state);
            return self.inner.rep_instance_name(id);
        };
        let name = table.names.get(&id)?;
        if name.rebuilt {
            state.rep_name_writes.push(id);
        }
        Some(name.text.clone())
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
    /// The request kept for the main loop.
    fn destroy_window(&mut self) {
        self.state.borrow_mut().destroy_window = true;
    }
    /// The call kept, in order, for the client to apply to its flags.
    fn set_game_session_flags(&mut self, mask: u32, set: bool) {
        self.state.borrow_mut().session_writes.push((mask, set));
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

    #[test]
    fn the_engines_options_answer_get_game_option() {
        use neuron_client::engine::options::GameOptions;
        struct Inner;
        impl UiServices for Inner {
            fn game_option(&mut self, index: u32) -> i32 {
                0x100 + index as i32
            }
        }
        let state = Rc::new(RefCell::new(ClientServiceState::default()));
        let mut services = ClientServices {
            inner: Box::new(Inner),
            state: Rc::clone(&state),
        };
        assert_eq!(services.game_option(10), 0x10a, "nothing handed over");
        let mut options = GameOptions::default();
        options.set(10, 0);
        state.borrow_mut().game_options = Some(options);
        assert_eq!(services.game_option(10), 0, "the HUD turned off");
        assert_eq!(services.game_option(0x200), 0, "past the table");
    }

    /// The windows' `ShouldSkipLocalServerTick` is the client's: before
    /// it was handed over, every window read the trait's false.
    #[test]
    fn the_windows_read_the_clients_server_tick_pause() {
        let state = Rc::new(RefCell::new(ClientServiceState::default()));
        let mut services = crate::hud_events::EventServices {
            inner: Box::new(ClientServices {
                inner: Box::new(Given),
                state: Rc::clone(&state),
            }),
            events: Rc::default(),
        };
        assert!(!services.skip_local_server_tick());
        state.borrow_mut().skip_local_server_tick = true;
        assert!(services.skip_local_server_tick());
    }

    #[test]
    fn a_destroy_request_sets_the_clients_flag() {
        let state = Rc::new(RefCell::new(ClientServiceState::default()));
        let mut services = ClientServices {
            inner: Box::new(Given),
            state: Rc::clone(&state),
        };
        assert!(!state.borrow().destroy_window);
        services.destroy_window();
        assert!(state.borrow().destroy_window);
    }

    #[test]
    fn the_session_flag_calls_are_kept_in_order_for_the_client() {
        let state = Rc::new(RefCell::new(ClientServiceState::default()));
        let mut services = crate::hud_events::EventServices {
            inner: Box::new(ClientServices {
                inner: Box::new(Given),
                state: Rc::clone(&state),
            }),
            events: Rc::default(),
        };
        services.set_game_session_flags(1, true);
        services.set_game_session_flags(2, false);
        assert_eq!(state.borrow().session_writes, vec![(1, true), (2, false)]);
    }

    /// `BindClientBackgroundMusic` as the preferences' music slider asks
    /// it: the client's answer, through the HUD's wrapper too.
    #[test]
    fn the_background_music_binding_is_the_clients() {
        let state = Rc::new(RefCell::new(ClientServiceState::default()));
        let mut services = crate::hud_events::EventServices {
            inner: Box::new(ClientServices {
                inner: Box::new(Given),
                state: Rc::clone(&state),
            }),
            events: Rc::default(),
        };
        assert!(!services.background_music_bound());
        state.borrow_mut().background_music_bound = true;
        assert!(services.background_music_bound());
    }

    /// Given services that answer every option with 1, as the default does.
    struct Given;
    impl UiServices for Given {}

    #[test]
    fn the_options_the_client_loaded_answer_find_perf_option() {
        let state = Rc::new(RefCell::new(ClientServiceState::default()));
        let mut services = ClientServices {
            inner: Box::new(Given),
            state: Rc::clone(&state),
        };
        // Nothing loaded: the given services answer.
        assert_eq!(services.perf_option(b"enable_tooltips"), 1.0);
        let mut perf = crate::perf_options::PerfOptions::default();
        for name in [&b"enable_tooltips"[..], b"enable_rollover"] {
            let i = crate::perf_options::PerfOptions::find(name).expect("a known option");
            perf.options[i].applied = 0.0;
        }
        state.borrow_mut().perf = Some(perf);
        assert_eq!(services.perf_option(b"enable_tooltips"), 0.0);
        assert_eq!(services.perf_option(b"enable_rollover"), 0.0);
        // A name the registry does not know goes on to the given services.
        assert_eq!(services.perf_option(b"no_such_option"), 1.0);
    }

    /// The windows' UI sound calls reach the client's queue in order
    /// through the HUD's services; the slots are the client's table; the
    /// rollover is queued only in the intro environment or with the
    /// server tick held, as the window calls.
    #[test]
    fn the_windows_ui_sounds_are_queued_for_the_client() {
        use crate::ui_sounds::UiSoundCall;
        let state = Rc::new(RefCell::new(ClientServiceState::default()));
        let mut services = crate::hud_events::EventServices {
            inner: Box::new(ClientServices {
                inner: Box::new(Given),
                state: Rc::clone(&state),
            }),
            events: Rc::default(),
        };
        assert_eq!(services.find_ui_sound_slot(b"UI_ROLLOVER"), 0x1d);
        assert_eq!(services.find_ui_sound_slot(b"no_such_sound"), -1);
        services.play_ui_sound_slot_flag1(0xb);
        services.play_ui_rollover_sound();
        services.stop_ui_sound_slot(0xb);
        state.borrow_mut().intro_environment = true;
        assert!(services.intro_environment());
        services.play_ui_rollover_sound();
        state.borrow_mut().intro_environment = false;
        state.borrow_mut().server_tick_paused = true;
        services.play_ui_rollover_sound();
        services.play_ui_sound_slot(0x1b);
        services.play_or_rewind_ui_sound_slot(0);
        services.play_sound_arch(b"button_click");
        assert_eq!(
            std::mem::take(&mut state.borrow_mut().sound_requests),
            [
                UiSoundCall::PlayFlag1(0xb),
                UiSoundCall::Stop(0xb),
                UiSoundCall::Rollover,
                UiSoundCall::Rollover,
                UiSoundCall::Play(0x1b),
                UiSoundCall::PlayOrRewind(0),
                UiSoundCall::Arch(b"button_click".to_vec()),
            ]
            .map(crate::ui_sounds::ClientSoundRequest::Ui)
        );
    }
}
