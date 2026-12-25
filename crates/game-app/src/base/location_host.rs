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
//! its instance calls beside the UI and the sound). The base's solar and
//! the visit flags are the controller's, through its server. The rooms'
//! scene sequences are `room_scenes`'s and `script_sequence`'s
//! (divergences D1705 and D1706).

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use game_sim::data::config::GameData;
use game_sim::data::{DataSource, Reports};
use game_sim::protocol::base_props::CharacterProperties;
use neuron_client::scene_script::ScriptModule;
use neuron_client::ui::tree::{NodeId, Property, Ui};
use neuron_core::rng::CrtRand;

use super::body_calls::PoseSource;
use super::character_object::{
    CharacterCx, CharacterDesc, CharacterLod, CharacterObject, SharedCharacter, set_own_script,
    start_own_script, update_character,
};
use super::location_controller::LocationHost;
use super::market::ClientMarket;
use super::nav_bar::{self, NavBar, NavBarCalls};
use super::room_camera::{CameraDone, CameraMove};
use super::room_data::RoomCamera;
use super::room_data::{Frame, RoomData};
use super::room_lights;
use super::room_runtime::{self, CharacterFind, CharacterUpdate, RoomRuntime, RuntimeInputs};
use super::room_scenes::{SceneInputs, SceneSource};
use super::scene_components::{CameraWrite, ScriptArch, SharedPool, SoundCommand};
use super::script_sequence::{
    RoomPropRef, RoomSource, SavedCamera, ScriptCx, ScriptManager, SequenceHost, find_room_prop,
    runtime_player_ship, runtime_player_ship_summary,
};
use crate::audio::SoundCalls;
use crate::cinema::Cinema;
use crate::engine_instance::InstanceEngine;
use crate::gf_fog;
use crate::neuronet::inventory::{self, InventoryInput};
use crate::oracle::engine::engine_instance_line;
use crate::oracle::room::{
    RoomLightNote, RoomName, char_object_line, prop_load_lines, room_animations_line,
    room_char_line, room_flashlights_line, room_lines, room_object_light_line, room_pads_line,
    room_runtime_line, room_scenes_line, room_sequence_line, spawn_note_lines,
};
use crate::oracle::script::OracleScript;
use crate::receiver::location::LocationDb;
use game_sim::object::bounds::HardpointSummary;
use neuron_client::audio::client::SourceKey;
use neuron_core::scene::InstanceId;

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

/// The source file the scripts' voice reports name (`GScriptSoundFile`).
const SCRIPT_SOUND_FILE: &str = "Client\\Gf\\ScriptSound.cpp";

/// What the sequences asked of the gameflow during a step, for the
/// client's base flow to apply (`HoldGameflowTime`,
/// `SetGameflowArrivalDelayMs`, `LockHotspotInput`,
/// `SetClientMouseCursorDrawFlag`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GameflowEffects {
    /// The time held for two frames.
    pub hold: bool,
    /// The arrival caption's delay.
    pub arrival_delay_ms: Option<u32>,
    /// A scene's caption (`NnArrivalTextShowRaw`): its delay's bits and
    /// its resource id.
    pub arrival_raw: Option<(u32, u32)>,
    /// The hotspots locked (true) or unlocked.
    pub hotspot_lock: Option<bool>,
    /// The software cursor drawn or not.
    pub cursor_draw: Option<bool>,
    /// A stopped sequence's location to move to.
    pub location_change: Option<u32>,
    /// The stop callbacks of the sequences that stopped, in order: the
    /// bar's scripts' `NavBar::ScriptDone` and the clicked characters'
    /// `OnBehaviorScriptStopped`.
    pub sequence_callbacks: Vec<CameraDone>,
    /// The visit marks the bar's calls asked for, in order, which the base
    /// flow makes through the controller's server after the bar's step.
    pub visit_marks: Vec<super::location_controller::VisitMark>,
}

impl GameflowEffects {
    /// Nothing asked.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        *self == GameflowEffects::default()
    }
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
    /// The light archetypes' client companions (the player's ship's
    /// running lights in a room); `None` makes no light.
    pub light_archs: Option<std::rc::Rc<crate::equip_light::LightArchDb>>,
    /// The archetypes' level of detail companions and the option's
    /// globals; `None` leaves the models' own ranges.
    pub lods: Option<crate::arch_lod::ArchLods>,
    /// `GetPlayerEquipDescList`: the player's equipment, which the
    /// player's ship on its pad shows.
    pub player_equipment: Vec<super::equip_visuals::LoadoutItem>,
    /// `GetPlayerCollisionGroupListbaseline`: the player's collision
    /// groups, whose destroyed ones the player's ship on its pad has lost.
    pub player_collision_groups: Vec<game_sim::protocol::records::CollisionGroup>,
    /// `NnRepair::PlayerNeedsRepair`: the player's hull, a collision group
    /// or an item of equipment is damaged.
    pub player_needs_repair: bool,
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
    /// The scripts' sounds' sources, by their token.
    pub script_sources: &'a mut BTreeMap<u32, SourceKey>,
    /// The Gf script manager (`G_GfScriptManager`), which plays the rooms'
    /// scenes.
    pub sequences: &'a mut ScriptManager,
    /// `G_SharedCharacterLod`: the body every pc character shares.
    pub shared_character: &'a mut CharacterLod,
    /// `G_RoomControlLandingPending`.
    pub landing_pending: &'a mut bool,
    /// The oracle's `layout.jsonl` lines and the frame of its records, in
    /// the oracle mode.
    pub layout: Option<(&'a mut Vec<String>, u32)>,
    /// Single player (`SinglePlayer()`).
    pub single_player: bool,
    /// A synchronisation failed: single player asks to quit
    /// (`SetClientQuitRequested(true)`), multiplayer is disconnected
    /// (`G_bServerDisconnected`).
    pub sync_failed: bool,
    /// A base has loaded (`StoryStarForgetLastObjective`).
    pub forget_objective: bool,
    /// The last base change of the step.
    pub base_change: Option<BaseChange>,
    /// The RTC ids of the sequences that stopped during the step.
    pub rtc_done: Vec<u32>,
    /// The client's fade and letterbox, when the client keeps them.
    pub cinema: Option<&'a mut Cinema>,
    /// `GfScriptSequenceSkipLatch`: the sequences that may be skipped run
    /// their scripts out (the `skip_transition_scripts` option).
    pub skip_latch: bool,
    /// `GetPerfOptionSlot(0)`: the applied `use_environment_maps` (0: the
    /// room draws no environment maps).
    pub envmap_slot: f32,
    /// What the sequences asked of the gameflow.
    pub effects: GameflowEffects,
    /// The characters whose start behaviour ran (`RoomControlRunStartScript`'s
    /// `GFObjSelect`), for the server.
    pub obj_selects: Vec<u32>,
    /// The offer boxes' answers for the server (`IServer::MissionResponse`:
    /// the argument, the mission, accepted), in order.
    pub mission_responses: Vec<(u32, u32, bool)>,
    /// What the dealer windows the bar opens read
    /// (`NnInventoryOpenDealer`), when the client keeps it.
    pub dealer_input: Option<InventoryInput>,
    /// The HUD command dispatcher's registry the script manager's face
    /// registers with, when the client keeps one.
    pub events: Option<&'a RefCell<crate::hud_events::HudEvents>>,
    /// `CheckLaunchEquipment`'s finds in the player's equipment: an
    /// equipped engine, power plant and scanner (none without the list).
    pub launch_equipment: LaunchEquipment,
    /// The NavBar's launch since the last take.
    pub launched: Option<super::location_controller::Launch>,
    /// The player's engines' sounds (`StartEngineSound`).
    pub engine_sounds: EngineSounds,
    /// The Gf ship's engine sounds' sources.
    pub engine_sources: &'a mut BTreeMap<usize, (Option<SourceKey>, Option<SourceKey>)>,
    /// The NeuroNet voice lines the frame asked for (`NnVoiceEnqueue(id,
    /// 0)`), in order; the client's voice queue takes them.
    pub voice_requests: Vec<u32>,
}

/// What `CheckLaunchEquipment` finds among the player's equipped items.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LaunchEquipment {
    /// An equipped engine (`AClassEngine`).
    pub engine: bool,
    /// An equipped power plant (`AClassPower`).
    pub power: bool,
    /// An equipped scanner (`AClassScanner`).
    pub scanner: bool,
}

impl LaunchEquipment {
    /// The finds over `equipment` (`is_equipped`, then the archetype's
    /// class: power 0xb, engine 0xc, scanner 0x14).
    #[must_use]
    pub fn of(equipment: &[game_sim::protocol::records::EquipRecord], game: &GameData) -> Self {
        let mut out = Self::default();
        for item in equipment.iter().filter(|e| e.equipped != 0) {
            let Some(arch) = game.archetypes.equipment.get(&item.arch_id) else {
                continue;
            };
            match arch.class() {
                0xB => out.power = true,
                0xC => out.engine = true,
                0x14 => out.scanner = true,
                _ => {}
            }
        }
        out
    }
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
    /// The scripts' sounds' sources, by their token.
    pub script_sources: BTreeMap<u32, SourceKey>,
    /// The Gf script manager.
    pub sequences: ScriptManager,
    /// `G_SharedCharacterLod`.
    pub shared_character: CharacterLod,
    /// `G_RoomControlLandingPending`.
    pub landing_pending: bool,
    /// The Gf ship's engine sounds' sources (`+0xa4`, `+0xa8`), by
    /// hardpoint index: the loop's and the rumble's.
    pub engine_sources: BTreeMap<usize, (Option<SourceKey>, Option<SourceKey>)>,
}

/// What `FObjectShip::StartEngineSound` reads of the player: each engine
/// of the player's equipment (`GetPlayerEquipDescListbaseline`, an
/// `AClassEngine` archetype), its companion's `character_loop_sound` and
/// `rumble_sound`, in list order, and the ship archetype's
/// `num_exhaust_nozzles`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EngineSounds {
    pub engines: Vec<(u32, u32)>,
    pub nozzles: i32,
    /// `StartEngineEffects`' engine: the first engine of the player's list
    /// (`AClassEngine`), its companion's `flame_effect` (0 for none);
    /// `None` without an engine.
    pub flame: Option<u32>,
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
            light_archs: None,
            lods: None,
            player_equipment: Vec::new(),
            player_collision_groups: Vec::new(),
            player_needs_repair: false,
            player_connection: 0,
            engine: None,
            surface: (1024, 768),
            runtimes: &mut self.runtimes,
            script_sources: &mut self.script_sources,
            sequences: &mut self.sequences,
            shared_character: &mut self.shared_character,
            landing_pending: &mut self.landing_pending,
            layout: None,
            single_player,
            sync_failed: false,
            forget_objective: false,
            base_change: None,
            rtc_done: Vec::new(),
            cinema: None,
            skip_latch: false,
            envmap_slot: 0.0,
            effects: GameflowEffects::default(),
            obj_selects: Vec::new(),
            mission_responses: Vec::new(),
            dealer_input: None,
            events: None,
            launch_equipment: LaunchEquipment::default(),
            launched: None,
            engine_sounds: EngineSounds::default(),
            engine_sources: &mut self.engine_sources,
            voice_requests: Vec::new(),
        }
    }
}

/// The sequences' host over the room runtimes' cameras: a camera read
/// from the runtime (or from the copy of the room being entered, which is
/// out of the map while its scenes start), a restore queued with the
/// pool's writes, in their order. The other effects are not the host's yet
/// (D1705).
struct RoomCameras<'b> {
    /// The client's sound calls: the sequences' ducking and the Gf fade.
    sound: &'b mut dyn SoundCalls,
    /// The client's fade and letterbox.
    cinema: Option<&'b mut Cinema>,
    /// What the sequences ask of the gameflow.
    effects: &'b mut GameflowEffects,
    /// The scripts' sounds' sources, by their token.
    sources: &'b BTreeMap<u32, SourceKey>,
    runtimes: &'b BTreeMap<u32, RoomRuntime>,
    entering: Option<(u32, &'b RoomRuntime)>,
    pool: SharedPool,
    rtc_done: &'b mut Vec<u32>,
    /// The interface the offer boxes open in.
    ui: Option<&'b mut Ui>,
    mission_responses: &'b mut Vec<(u32, u32, bool)>,
    /// The rooms whose characters' start script a stopped sequence asked
    /// for (`RoomControlRequestCharacterScripts`).
    character_scripts: Vec<u32>,
    /// `GfScriptSequenceSkipLatch`.
    skip_latch: bool,
}

/// `kGameOptCharacters` (`CHARACTERS`), `kGameOptLikePetal` (`LIKE_PETAL`).
const OPT_CHARACTERS: u32 = 0x1c;
const OPT_LIKE_PETAL: u32 = 0x3e;

/// `kSequenceDuckDb`, `kSequenceDuckRate`: a slow duck's level and rate.
const SEQUENCE_DUCK_DB: f32 = -20.0;
const SEQUENCE_DUCK_RATE: f32 = 2.5;
/// `kUseDuckingConfig`: the background fade takes the ducking config.
const USE_DUCKING_CONFIG: f32 = 1.0e10;

impl SequenceHost for RoomCameras<'_> {
    fn skip_latch(&self) -> bool {
        self.skip_latch
    }
    fn duck_ambient(&mut self, slow: bool) {
        if slow {
            self.sound
                .fade_background_ambient(SEQUENCE_DUCK_DB, SEQUENCE_DUCK_RATE);
            self.sound
                .set_audio_fade_target_rate(SEQUENCE_DUCK_DB, SEQUENCE_DUCK_RATE);
        } else {
            self.sound
                .fade_background_ambient(USE_DUCKING_CONFIG, USE_DUCKING_CONFIG);
            let (down_by, down_time) = self.sound.ducking();
            self.sound
                .set_audio_fade(down_by, if down_time > 0.0 { down_time } else { 0.0 });
        }
    }
    fn duck_music(&mut self, slow: bool) {
        if slow {
            self.sound
                .fade_background_music(SEQUENCE_DUCK_DB, SEQUENCE_DUCK_RATE);
        } else {
            self.sound
                .fade_background_music(USE_DUCKING_CONFIG, USE_DUCKING_CONFIG);
        }
    }
    fn restore_ambient(&mut self, slow: bool) {
        if slow {
            self.sound.fade_background_ambient(0.0, SEQUENCE_DUCK_RATE);
            self.sound
                .set_audio_fade_target_rate(0.0, SEQUENCE_DUCK_RATE);
        } else {
            self.sound.fade_background_ambient(0.0, USE_DUCKING_CONFIG);
            let (_, down_time) = self.sound.ducking();
            self.sound
                .set_audio_fade(0.0, if down_time > 0.0 { down_time } else { 0.0 });
        }
    }
    fn restore_music(&mut self, slow: bool) {
        let rate = if slow {
            SEQUENCE_DUCK_RATE
        } else {
            USE_DUCKING_CONFIG
        };
        self.sound.fade_background_music(0.0, rate);
    }
    fn tick_audio_fade(&mut self, seconds: f32) -> bool {
        self.sound.tick_audio_fade(seconds)
    }
    fn script_sound_finished(&mut self, token: u32) -> bool {
        let Some(&key) = self.sources.get(&token) else {
            return false;
        };
        self.sound
            .script_sounds()
            .is_some_and(|s| s.is_finished(key))
    }
    fn sound_is_streamer(&mut self, sound_id: u32) -> bool {
        self.sound
            .script_sounds()
            .is_some_and(|s| s.is_streamer(sound_id))
    }
    fn voice_check(&mut self, profile: u32, msg: u32) -> Result<(), Option<Vec<u8>>> {
        self.sound
            .script_sounds()
            .map_or(Ok(()), |s| s.voice_check(profile, msg))
    }
    fn fade_duration(&self) -> f32 {
        self.cinema.as_deref().map_or(0.0, |c| c.fade.duration)
    }
    fn set_fade_target(&mut self, target: f32, speed: f32) {
        if let Some(c) = self.cinema.as_deref_mut() {
            c.fade.set_target(target, speed);
        }
    }
    fn set_fade_immediate(&mut self, level: f32) {
        if let Some(c) = self.cinema.as_deref_mut() {
            c.fade.set_immediate(level);
        }
    }
    fn letterbox(&mut self, target: f32, rate: f32) {
        if let Some(c) = self.cinema.as_deref_mut() {
            let opaque = c.fade.opaque();
            c.letterbox.set_target(target, rate, opaque);
        }
    }
    fn hold_time(&mut self) {
        self.effects.hold = true;
    }
    fn set_arrival_delay(&mut self, ms: u32) {
        self.effects.arrival_delay_ms = Some(ms);
    }
    fn arrival_text_show_raw(&mut self, delay: f32, ids: u32) {
        self.effects.arrival_raw = Some((delay.to_bits(), ids));
    }
    fn lock_hotspots(&mut self, locked: bool) {
        self.effects.hotspot_lock = Some(locked);
    }
    fn cursor_draw(&mut self, on: bool) {
        self.effects.cursor_draw = Some(on);
    }
    fn move_to_location(&mut self, location: u32) {
        self.effects.location_change = Some(location);
    }
    fn room_camera(&mut self, room: u32) -> Option<SavedCamera> {
        let runtime = match self.entering {
            Some((r, runtime)) if r == room => runtime,
            _ => self.runtimes.get(&room)?,
        };
        let c = &runtime.camera;
        let mut transform = [0.0; 12];
        transform[..9].copy_from_slice(&c.orientation);
        transform[9..].copy_from_slice(&c.position);
        Some(SavedCamera {
            transform,
            half_fov_x: c.half_fov_x_deg,
            z_near: c.z_near,
            z_far: c.z_far,
        })
    }
    fn rtc_done(&mut self, id: u32) {
        self.rtc_done.push(id);
    }
    fn sequence_done(&mut self, callback: CameraDone) {
        self.effects.sequence_callbacks.push(callback);
    }
    fn open_offer_dialog(
        &mut self,
        window: &[u8],
        kind: i32,
        text: &game_sim::protocol::fmtstr::FmtStr,
        single: bool,
    ) -> Option<NodeId> {
        let ui = self.ui.as_deref_mut()?;
        crate::neuronet::offer_dialog::open(ui, window, kind, text, single)
    }
    fn navmap_focus_text(&mut self, text: &game_sim::protocol::fmtstr::FmtStr) {
        if let Some(ui) = self.ui.as_deref_mut() {
            ui.request(crate::client::ClientRequest::NavMapFocusText(text.clone()));
        }
    }
    fn take_offer_answer(&mut self, dialog: NodeId) -> Option<i32> {
        let ui = self.ui.as_deref_mut()?;
        crate::neuronet::offer_dialog::take_answer(ui, dialog)
    }
    fn close_offer_dialog(&mut self, dialog: NodeId) {
        if let Some(ui) = self.ui.as_deref_mut()
            && ui.contains(dialog)
        {
            ui.delete_tree(dialog);
        }
    }
    fn mission_response(&mut self, arg: u32, mission_id: u32, accepted: bool) {
        self.mission_responses.push((arg, mission_id, accepted));
    }
    fn request_character_scripts(&mut self, room: u32) {
        self.character_scripts.push(room);
    }
    /// `RoomCameraSetTransform`, `SetHalfFovX`, `SetZNear`, `SetZFar`.
    fn restore_room_camera(&mut self, room: u32, camera: &SavedCamera) {
        let mut orient = [0.0; 9];
        orient.copy_from_slice(&camera.transform[..9]);
        let mut pos = [0.0; 3];
        pos.copy_from_slice(&camera.transform[9..]);
        for w in [
            CameraWrite::Orientation(orient),
            CameraWrite::Position(pos),
            CameraWrite::HalfFovX(camera.half_fov_x),
            CameraWrite::ZNear(camera.z_near),
            CameraWrite::ZFar(camera.z_far),
        ] {
            self.pool.borrow_mut().queue(room, w);
        }
    }
}

/// The room being entered, out of the runtimes' map while its scenes
/// start: its data, base and props.
struct EnteringRoom<'b> {
    room: u32,
    data: &'b RoomData,
    runtime: &'b RoomRuntime,
}

impl RoomSource for EnteringRoom<'_> {
    fn room_data(&self, room: u32) -> Option<&RoomData> {
        (room == self.room).then_some(self.data)
    }
    fn room_base(&self, room: u32) -> u32 {
        if room == self.room {
            self.runtime.base
        } else {
            0
        }
    }
    fn player_ship(&self, room: u32) -> Option<Option<InstanceId>> {
        (room == self.room)
            .then(|| runtime_player_ship(self.runtime))
            .flatten()
    }
    fn player_ship_summary(&self, room: u32) -> Option<HardpointSummary> {
        (room == self.room)
            .then(|| runtime_player_ship_summary(self.runtime))
            .flatten()
    }
    fn room_prop(&self, room: u32, name: &[u8]) -> Option<RoomPropRef> {
        (room == self.room)
            .then(|| find_room_prop(self.runtime, name))
            .flatten()
    }
    fn room_character(
        &self,
        room: u32,
        find: CharacterFind<'_>,
        reports: &mut Reports,
    ) -> Option<SharedCharacter> {
        (room == self.room)
            .then(|| self.runtime.find_character(find, reports))
            .flatten()
    }
}

/// The controller's rooms with the host's runtimes (their bases and
/// props).
struct HostRooms<'b> {
    rooms: &'b dyn RoomSource,
    runtimes: &'b BTreeMap<u32, RoomRuntime>,
}

impl RoomSource for HostRooms<'_> {
    fn room_data(&self, room: u32) -> Option<&RoomData> {
        self.rooms.room_data(room)
    }
    fn room_base(&self, room: u32) -> u32 {
        self.runtimes.get(&room).map_or(0, |r| r.base)
    }
    fn room_prop(&self, room: u32, name: &[u8]) -> Option<RoomPropRef> {
        find_room_prop(self.runtimes.get(&room)?, name)
    }
    /// The room's player ship, else any runtime's of the base
    /// (`GfObjectShip`, the one player ship the pads made).
    fn player_ship(&self, room: u32) -> Option<Option<InstanceId>> {
        self.runtimes
            .get(&room)
            .and_then(runtime_player_ship)
            .or_else(|| self.runtimes.values().find_map(runtime_player_ship))
    }
    fn player_ship_summary(&self, room: u32) -> Option<HardpointSummary> {
        self.runtimes
            .get(&room)
            .and_then(runtime_player_ship_summary)
            .or_else(|| self.runtimes.values().find_map(runtime_player_ship_summary))
    }
    fn room_character(
        &self,
        room: u32,
        find: CharacterFind<'_>,
        reports: &mut Reports,
    ) -> Option<SharedCharacter> {
        self.runtimes.get(&room)?.find_character(find, reports)
    }
}

/// A write to a room runtime's camera (`RoomCameraSet*`).
fn apply_camera_write(runtimes: &mut BTreeMap<u32, RoomRuntime>, room: u32, write: CameraWrite) {
    let Some(runtime) = runtimes.get_mut(&room) else {
        return;
    };
    let c = &mut runtime.camera;
    match write {
        CameraWrite::Position(p) => c.set_position(p),
        CameraWrite::Orientation(o) => c.set_orientation(o),
        CameraWrite::HalfFovX(v) => c.set_half_fov_x(v),
        CameraWrite::ZNear(v) => c.set_z_near(v),
        CameraWrite::ZFar(v) => c.set_z_far(v),
    }
}

impl ClientLocationHost<'_> {
    /// The character side of `RoomControlUpdateCharacter` for `runtime`,
    /// which is out of the map meanwhile.
    fn character_object(
        &mut self,
        room: u32,
        runtime: &mut RoomRuntime,
        props: &CharacterProperties,
        update: CharacterUpdate,
        rooms: &dyn RoomSource,
    ) {
        let Some(game) = self.game else {
            return;
        };
        let snapshot = runtime.clone();
        let mut host = RoomCameras {
            skip_latch: self.skip_latch,
            sound: &mut *self.sound,
            cinema: self.cinema.as_deref_mut(),
            effects: &mut self.effects,
            sources: self.script_sources,
            runtimes: self.runtimes,
            entering: Some((room, &snapshot)),
            pool: self.sequences.pool.clone(),
            rtc_done: &mut self.rtc_done,
            ui: self.ui.as_deref_mut(),
            mission_responses: &mut self.mission_responses,
            character_scripts: Vec::new(),
        };
        let host_rooms = HostRooms {
            rooms,
            runtimes: self.runtimes,
        };
        let entering = rooms.room_data(room).map(|data| EnteringRoom {
            room,
            data,
            runtime: &snapshot,
        });
        let script_rooms: &dyn RoomSource = match entering.as_ref() {
            Some(e) => e,
            None => &host_rooms,
        };
        match update {
            CharacterUpdate::Updated { slot } => {
                let Some(shared) = runtime.character_objects[slot].clone() else {
                    return;
                };
                {
                    let mut object = shared.borrow_mut();
                    object.props = props.clone();
                    object.update_hotspot_enabled();
                }
                let mut cx = ScriptCx {
                    source: self.source,
                    module: self.scripts,
                    reports: self.reports,
                    host: &mut host,
                    game: self.game,
                    rooms: script_rooms,
                    engine: self
                        .engine
                        .as_deref_mut()
                        .map(|e| -> &mut dyn InstanceEngine { e }),
                    rand: Some(self.rand),
                    light_archs: self.light_archs.as_deref(),
                    lods: self.lods.as_ref(),
                };
                set_own_script(
                    &shared,
                    props.script.as_deref(),
                    false,
                    self.sequences,
                    &mut cx,
                );
            }
            CharacterUpdate::New {
                slot,
                created: true,
                placement,
            } => {
                let placed = placement.and_then(|i| runtime.placements.get(i).map(|p| (i, p)));
                let desc = CharacterDesc {
                    props,
                    placement: placed,
                    script_spatial: placed.is_none(),
                    frame: placed.map_or(Frame::IDENTITY, |(_, p)| p.frame),
                };
                let object = CharacterObject::load(
                    room,
                    &desc,
                    &mut CharacterCx {
                        game,
                        engine: self
                            .engine
                            .as_deref_mut()
                            .map(|e| -> &mut dyn InstanceEngine { e }),
                        reports: self.reports,
                        shared: self.shared_character,
                    },
                );
                if let Some((lines, frame)) = self.layout.as_mut() {
                    if let Some((list, pos)) = object.load_note {
                        lines.push(crate::oracle::room::char_load_line(
                            *frame,
                            object.props.key,
                            list,
                            pos,
                        ));
                    }
                    let engine = self.engine.as_deref_mut();
                    let pose = engine.and_then(|e| {
                        let root = object.root(Some(&*e))?;
                        Some(e.instance_transform(Some(root)))
                    });
                    lines.push(char_object_line(*frame, &object, pose.as_ref()));
                }
                let mut cx = ScriptCx {
                    source: self.source,
                    module: self.scripts,
                    reports: self.reports,
                    host: &mut host,
                    game: self.game,
                    rooms: script_rooms,
                    engine: self
                        .engine
                        .as_deref_mut()
                        .map(|e| -> &mut dyn InstanceEngine { e }),
                    rand: Some(self.rand),
                    light_archs: self.light_archs.as_deref(),
                    lods: self.lods.as_ref(),
                };
                let shared = Rc::new(RefCell::new(object));
                start_own_script(&shared, desc.script_spatial, self.sequences, &mut cx);
                // `OracleOnScriptSpawn`: the own script's spawn, as the
                // character's `Load` made it.
                if let Some(id) = shared.borrow().own_script {
                    write_spawn_of(self.sequences, &mut self.layout, id);
                }
                match slot {
                    Some(s) => runtime.character_objects[s] = Some(shared),
                    None => {
                        if let Some(engine) = self.engine.as_deref_mut() {
                            shared.borrow_mut().destroy(engine);
                        }
                    }
                }
            }
            CharacterUpdate::New { .. } => {}
        }
        for r in std::mem::take(&mut host.character_scripts) {
            if r == room {
                runtime.scene_flags[2] = true;
            } else if let Some(other) = self.runtimes.get_mut(&r) {
                other.scene_flags[2] = true;
            }
        }
    }

    /// The pool's queued writes (with the sequences' restores), in order,
    /// applied to the rooms' cameras.
    /// Every character's hotspot (`G_Hotspots`): the rooms' characters,
    /// then their sequences' own, each with its rectangle and enable flag.
    fn hotspot_characters(&self) -> Vec<SharedCharacter> {
        let mut all: Vec<SharedCharacter> = self
            .runtimes
            .values()
            .flat_map(|r| r.character_objects.iter().flatten().cloned())
            .chain(self.walk_avatar().map(|(_, c)| c))
            .collect();
        for (_, s) in self.sequences.sequences() {
            for (c, _) in &s.characters.borrow().own {
                if !all.iter().any(|a| Rc::ptr_eq(a, c)) {
                    all.push(c.clone());
                }
            }
        }
        all
    }

    /// The hotspots the draw left, to the gameflow's tracker, which then
    /// lets go of a hovered one that went and tests the last cursor point
    /// again (`RefreshHoveredHotspot`).
    fn publish_hotspots(&mut self, room: u32) {
        let Some(events) = self.events else {
            return;
        };
        let characters = self.hotspot_characters();
        let mut entries = Vec::with_capacity(characters.len());
        for c in &characters {
            let b = c.borrow();
            // `GetEngineInstance` (the body's first bone) and its engine
            // position and orientation, for the oracle's `charpos`.
            let pose = self.engine.as_deref_mut().and_then(|e| {
                let root = b.root(Some(&*e))?;
                let t = e.instance_transform(Some(root));
                let m = &t.rotation.m;
                Some((
                    [t.translation.x, t.translation.y, t.translation.z],
                    [
                        m[0][0], m[0][1], m[0][2], m[1][0], m[1][1], m[1][2], m[2][0], m[2][1],
                        m[2][2],
                    ],
                ))
            });
            entries.push(super::hotspot::HotspotEntry {
                key: Rc::as_ptr(c) as *const () as usize,
                rect: b.hotspot_rect,
                enabled: b.hotspot_enabled,
                character_key: b.props.key,
                room: b.room,
                script: b.props.script.clone().unwrap_or_default(),
                root: b.hotspot_root,
                name: b.props.name_ansi.clone(),
                offscreen: b.hotspot_offscreen,
                pose,
                costume: b.props.costume.clone(),
            });
        }
        let hotspots = Rc::clone(&events.borrow().hotspots);
        let mut tracker = hotspots.borrow_mut();
        tracker.hotspots = entries;
        tracker.current_room = room;
        tracker.forget_missing();
        tracker.refresh();
    }

    fn apply_camera_writes(&mut self) {
        let writes = self.sequences.pool.borrow_mut().take_writes();
        for (room, write) in writes {
            apply_camera_write(self.runtimes, room, write);
        }
    }

    /// The scripts' sound commands, in order, made on the client's
    /// sounds (`PlayClientSoundArch`, the handles' stop and release,
    /// `RefreshSound`, `SnapClientAudioFade`).
    /// The scripts' characters' pose writes made on their bodies, in
    /// order, and the characters deleted with their sequences destroyed.
    /// `OracleOnScriptSpawn`'s records of every spawn not yet written, in
    /// spawn order: the scripts a click, a story or RTC sequence, a
    /// sequence's next entry or anything else started (`FGfScript::Spawn`
    /// writes them whatever started the script). Taken in any mode, so the
    /// notes never pile up.
    fn write_spawns(&mut self) {
        let notes = self.sequences.take_spawns();
        if let Some((lines, frame)) = self.layout.as_mut() {
            for note in &notes {
                lines.extend(spawn_note_lines(*frame, note));
            }
        }
    }

    /// The material entries of the props deleted with their scripts,
    /// released.
    fn release_script_props(&mut self) {
        let Some(engine) = self.engine.as_deref_mut() else {
            return;
        };
        let released = std::mem::take(&mut self.sequences.room_props.borrow_mut().released);
        for entry in released {
            engine.release_material_entry(entry);
        }
    }

    /// The scripts' body calls go to the engine of this step, made at once
    /// ([`super::body_calls::BodyCalls`]).
    pub(super) fn begin_body_calls(&mut self) {
        self.sequences
            .bodies
            .set_walk(self.events.map(|e| Rc::clone(&e.borrow().walk)));
        // `FCharacterObject::Update` walks nothing with the OBJECTS or the
        // CHARACTERS option off.
        let walks = self.ui.as_deref_mut().is_none_or(|ui| {
            ui.services.game_option(GAME_OPT_OBJECTS) != 0
                && ui.services.game_option(GAME_OPT_CHARACTERS) != 0
        });
        self.sequences.bodies.begin(
            self.engine.as_deref().and_then(|e| e.scene_handle()),
            walks,
            self.layout.is_some(),
            self.game.map(|g| &g.costumes.animation_names[..]),
        );
    }

    /// `OracleOnPlayerPose`: the body calls of a DEFORMABLE whose character
    /// is its script room's player character (`RoomControlPlayerCharacter`,
    /// so not while `Load` runs, before the room holds it), and a
    /// sequence's restore.
    fn write_pose_notes(&mut self) {
        let notes = self.sequences.bodies.take_notes();
        let Some((lines, frame)) = self.layout.as_mut() else {
            return;
        };
        for n in notes {
            let (script, actor): (&[u8], &[u8]) = match &*n.source {
                PoseSource::Deformable {
                    room,
                    script,
                    actor,
                    character,
                } => {
                    let player = room.and_then(|r| self.runtimes.get(&r)).and_then(|r| {
                        r.find_character(
                            CharacterFind::Player,
                            &mut game_sim::data::Reports::default(),
                        )
                    });
                    if !player.is_some_and(|p| Rc::ptr_eq(&p, character)) {
                        continue;
                    }
                    (script, actor)
                }
                PoseSource::Restore => (b"", b""),
            };
            lines.push(crate::oracle::room::player_pose_line(
                *frame,
                script,
                actor,
                n.call,
                n.anim.as_deref(),
                &n.value,
                n.root,
            ));
        }
    }

    fn apply_room_changes(&mut self) {
        self.write_spawns();
        // `RoomControlAddProp`: the props the scripts gave to their rooms,
        // added after the room's own; one for a room out of the map (being
        // entered) waits for it.
        let changes = std::mem::take(&mut *self.sequences.room_props.borrow_mut());
        let mut waiting = super::script_sequence::RoomChanges::default();
        for (room, prop) in changes.props {
            match self.runtimes.get_mut(&room) {
                Some(runtime) => runtime.props.push(prop),
                None => waiting.props.push((room, prop)),
            }
        }
        // The compounds' writes to their room objects: the prop or ship of
        // that instance (one held by its script is the script's own).
        for write in changes.writes {
            let Some(runtime) = self.runtimes.get_mut(&write.room) else {
                if waiting.props.iter().any(|(r, _)| *r == write.room) {
                    waiting.writes.push(write);
                }
                continue;
            };
            let object = runtime
                .props
                .iter_mut()
                .map(|p| (p, false))
                .chain(runtime.ships.iter_mut().map(|s| (&mut s.object, true)))
                .find(|(p, _)| p.instance() == Some(write.instance));
            if let Some((p, ship)) = object {
                use super::scene_components::RoomObjectChange;
                match write.change {
                    RoomObjectChange::Flags(f) => {
                        p.light_group = f.light_group;
                        p.layer = f.layer;
                        p.render = f.render;
                        // A ship's `IsVisible` doesn't read the flag.
                        p.visible = f.visible && !ship;
                        p.lit = f.lit;
                        p.fog = f.fog;
                        p.running_lights = f.running_lights;
                    }
                    RoomObjectChange::NoScene => p.ambient_source = None,
                    RoomObjectChange::Reset => {
                        p.light_group = 3;
                        p.layer = 0;
                        p.render = 0;
                        p.running_lights = false;
                    }
                }
            }
        }
        {
            let mut shared = self.sequences.room_props.borrow_mut();
            shared.props.extend(waiting.props);
            shared.writes.extend(waiting.writes);
            shared.released.extend(changes.released);
        }
        self.release_script_props();
        if let Some(on) = self.effects.cursor_draw.take()
            && let Some(ui) = self.ui.as_deref_mut()
        {
            ui.cursor_drawn = on;
        }
        if let Some((delay, ids)) = self.effects.arrival_raw.take()
            && let (Some(ui), Some(window)) =
                (self.ui.as_deref_mut(), self.arrival_text.as_deref_mut())
        {
            crate::neuronet::arrival_text::show_raw(ui, window, f32::from_bits(delay), ids);
        }
        let dead = self.sequences.take_dead_characters();
        self.write_pose_notes();
        let Some(engine) = self.engine.as_deref_mut() else {
            return;
        };
        for character in dead {
            character.borrow_mut().destroy(engine);
        }
    }

    /// `FObjectShip::StartEngineSound` on the Gf ship (nothing without
    /// it): for every engine of the player's, each `HpEngine0N` hardpoint
    /// of the ship (N from 1 to the archetype's nozzles) plays the
    /// engine's loop and rumble sounds looping and positioned at the
    /// hardpoint's instance (`{0, loop | spatial, position}`); a later
    /// engine's sources take the earlier one's places without releasing
    /// them, as the reference's do.
    fn start_engine_sound(&mut self) {
        let Some(ship) = self
            .runtimes
            .values()
            .find_map(|r| r.ships.iter().find(|s| s.player))
        else {
            return;
        };
        let Some(scene) = self.engine.as_deref().and_then(|e| e.scene_handle()) else {
            return;
        };
        let summary = &ship.equipment.summary;
        let Some(s) = self.sound.script_sounds() else {
            return;
        };
        for &(loop_sound, rumble) in &self.engine_sounds.engines {
            for number in 1..=self.engine_sounds.nozzles {
                let name = format!("HpEngine0{number}");
                let Some(index) = summary.find_name(name.as_bytes()) else {
                    continue;
                };
                let at = scene.instance_position(summary.entries[index].instance);
                let position = [at.x, at.y, at.z];
                let lp = s.play_at(loop_sound, 3, position);
                let rb = s.play_at(rumble, 3, position);
                self.engine_sources.insert(index, (lp, rb));
            }
        }
    }

    /// The Gf ship's engine commands the scripts queued
    /// (`FSceneScriptPlayerEnginePsys`), turned in place into its flames'
    /// particle commands, as `StartEngineEffects`, `StopEngineEffects` and
    /// `SetEngineSparam` call them.
    fn expand_engine_commands(&mut self) {
        use super::scene_components::PsysCommand as P;
        let queue = self.sequences.psys.clone();
        if !queue
            .borrow()
            .iter()
            .any(|c| matches!(c, P::EngineStart | P::EngineStop | P::EngineSparam { .. }))
        {
            return;
        }
        let commands = std::mem::take(&mut *queue.borrow_mut());
        let mut out = Vec::with_capacity(commands.len());
        for command in commands {
            match command {
                P::EngineStart => self.start_engine_effects(&mut out),
                P::EngineStop => {
                    // `StopEngineEffects`: `Slot13(1)` on each live effect,
                    // each element stopping with no lifetime left.
                    if let Some(ship) = self.gf_ship_mut() {
                        for flame in &mut ship.flames {
                            out.push(P::Dispatch {
                                serial: flame.serial,
                                flags: 1,
                            });
                            flame.stopping = true;
                            flame.lifetime = 0.0;
                        }
                    }
                }
                P::EngineSparam { value } => {
                    // `SetEngineSparam`: each live effect's `Slot6`.
                    if let Some(ship) = self.gf_ship_mut() {
                        for flame in &ship.flames {
                            out.push(P::Sparam {
                                serial: flame.serial,
                                value,
                            });
                        }
                    }
                }
                other => out.push(other),
            }
        }
        *queue.borrow_mut() = out;
    }

    /// The particle systems `RoomControlDraw`'s effects pass draws, by
    /// serial and in its order: each room object's `DrawEffects`, layer by
    /// layer, which only the player's ship has (`FObjectShip::DrawEffects`:
    /// its engine flames by hardpoint, with `ships_on`), then the script
    /// manager's (`FGfScriptManager::DrawEffects`).
    fn room_effects(&self, room: u32, ships_on: bool) -> Vec<u32> {
        let mut ships: Vec<_> = self
            .runtimes
            .get(&room)
            .filter(|_| ships_on)
            .map(|r| r.ships.iter().filter(|s| s.player).collect())
            .unwrap_or_default();
        ships.sort_by_key(|s| (s.object.layer.cast_signed(), s.object.order));
        let mut serials = Vec::new();
        for ship in ships {
            let mut flames: Vec<_> = ship.flames.iter().collect();
            flames.sort_by_key(|f| f.hardpoint);
            serials.extend(flames.iter().map(|f| f.serial));
        }
        serials.extend(self.sequences.room_psys(room));
        serials
    }

    /// `RtcSlider::is_enabled("fog")` for the scripts' `GfFogSetOn` calls.
    /// Asked before each update: the slider follows an option, which no
    /// script moves.
    fn ask_fog_slider(&mut self) {
        if let Some(game) = self.game {
            self.sequences.pool.borrow_mut().fog.slider =
                game.rtc_slider.is_enabled(b"fog", self.reports);
        }
    }

    /// `GfObjectShip()`: the player's ship on a pad of a room runtime.
    fn gf_ship_mut(&mut self) -> Option<&mut room_runtime::RoomShip> {
        self.runtimes
            .values_mut()
            .find_map(|r| r.ships.iter_mut().find(|s| s.player))
    }

    /// `GfObjectShip() != nullptr`.
    #[must_use]
    pub fn gf_ship_stands(&self) -> bool {
        self.runtimes
            .values()
            .any(|r| r.ships.iter().any(|s| s.player))
    }

    /// The calls the client's messages and windows made on the Gf ship
    /// since the last step, in order (`SetEquipment`, `SetShipArchetype`,
    /// `RebuildModel`, `MountEquipment`, `UnmountEquipment`), with the
    /// player's collision groups as they are now.
    pub fn run_gf_ship_calls(&mut self, calls: &[crate::receiver::player_equipment::GfShipCall]) {
        use crate::receiver::player_equipment::GfShipCall as C;
        let Some(game) = self.game.filter(|_| !calls.is_empty()) else {
            return;
        };
        for call in calls {
            if matches!(call, C::Rebuild { .. })
                && let Some(ship) = self.gf_ship_mut()
            {
                let flames = std::mem::take(&mut ship.flames);
                self.drop_engine_arrays(&flames);
            }
            let Some(ship) = self
                .runtimes
                .values_mut()
                .find_map(|r| r.ships.iter_mut().find(|s| s.player))
            else {
                return;
            };
            let Some(engine) = self.engine.as_deref_mut() else {
                return;
            };
            match call {
                C::Rebuild {
                    ship: arch,
                    equipment,
                } => {
                    if let Some(equipment) = equipment {
                        ship.loadout = equipment
                            .iter()
                            .map(super::equip_visuals::LoadoutItem::from_record)
                            .collect();
                    }
                    if let Some(arch) = arch {
                        ship.archetype = *arch;
                    }
                    ship.rebuild_model(
                        &self.player_collision_groups,
                        self.light_archs.as_deref(),
                        self.lods.as_ref(),
                        game,
                        engine,
                        self.reports,
                        self.rand,
                    );
                    if let Some((lines, frame)) = self.layout.as_mut()
                        && let Some(l) = &ship.object.loaded
                    {
                        let mesh = ship.object.mesh.as_deref().unwrap_or_default();
                        lines.push(engine_instance_line(*frame, mesh, l, None, true));
                    }
                }
                C::Mount {
                    combined,
                    arch_id,
                    hardpoint,
                } => {
                    ship.mount_equipment(*combined, *arch_id, hardpoint, game, engine, self.reports)
                }
                C::Unmount { erased, hardpoint } => {
                    ship.unmount_equipment(*erased, hardpoint, engine);
                }
            }
        }
    }

    /// The Gf ship's `EngineFx`, `LoopSounds` and `RumbleSounds` deleted
    /// (`RebuildModel`, `~FObjectShip`): each flame's
    /// `Particles.Destroy()`, each sound's looping off.
    fn drop_engine_arrays(&mut self, flames: &[room_runtime::EngineFlame]) {
        self.sequences.psys.borrow_mut().extend(
            flames
                .iter()
                .map(|f| super::scene_components::PsysCommand::Release { serial: f.serial }),
        );
        let sources = std::mem::take(self.engine_sources);
        if let Some(s) = self.sound.script_sounds() {
            for (lp, rumble) in sources.into_values() {
                for key in [lp, rumble].into_iter().flatten() {
                    s.set_source_looping(key, false);
                }
            }
        }
    }

    /// `StartEngineEffects`: with an engine in the player's list, each
    /// `HpEngine0N` hardpoint of the ship's summary (N from 1 to the
    /// archetype's nozzles) starts its flame (`FObjectShipEngineFx::Start`
    /// with lifetime -1): the hardpoint's last effect destroyed, the
    /// engine's flame effect made, then placed at once (`Update(0)`).
    fn start_engine_effects(&mut self, out: &mut Vec<super::scene_components::PsysCommand>) {
        use super::scene_components::PsysCommand as P;
        let Some(flame_effect) = self.engine_sounds.flame else {
            return;
        };
        let nozzles = self.engine_sounds.nozzles;
        let mut engine = self.engine.as_deref_mut();
        let Some(ship) = self
            .runtimes
            .values_mut()
            .find_map(|r| r.ships.iter_mut().find(|s| s.player))
        else {
            return;
        };
        for number in 1..=nozzles {
            let name = format!("HpEngine0{number}");
            let Some(index) = ship.equipment.summary.find_name(name.as_bytes()) else {
                continue;
            };
            let entry = &ship.equipment.summary.entries[index];
            if let Some(old) = ship.flames.iter().position(|f| f.hardpoint == index) {
                // `Particles.Destroy()`.
                out.push(P::Release {
                    serial: ship.flames.remove(old).serial,
                });
            }
            let flame = room_runtime::EngineFlame {
                hardpoint: index,
                serial: super::scene_components::next_psys_serial(),
                instance: entry.instance,
                local: neuron_core::math::Transform {
                    rotation: entry.info.orientation(),
                    translation: entry.info.position(),
                },
                stopping: false,
                lifetime: -1.0,
            };
            if flame_effect != 0 {
                out.push(P::Flame {
                    serial: flame.serial,
                    effect_id: flame_effect,
                });
            }
            if let Some(engine) = engine.as_deref_mut() {
                out.push(flame_tick(engine, &flame, 0.0));
            }
            ship.flames.push(flame);
        }
    }

    fn apply_sound_commands(&mut self) {
        self.expand_engine_commands();
        let commands = std::mem::take(&mut self.sequences.sounds.borrow_mut().commands);
        for command in commands {
            match command {
                SoundCommand::SnapFade(v) => self.sound.snap_audio_fade(v),
                SoundCommand::EngineStart => self.start_engine_sound(),
                SoundCommand::EngineStop => {
                    // `StopEngineSound`: each source's looping off.
                    if let Some(s) = self.sound.script_sounds() {
                        for &(lp, rumble) in self.engine_sources.values() {
                            for key in [lp, rumble].into_iter().flatten() {
                                s.set_source_looping(key, false);
                            }
                        }
                    }
                }
                SoundCommand::EngineAttenuation(db) => {
                    // `SetEngineSoundAttenuation`.
                    if let Some(s) = self.sound.script_sounds() {
                        for &(lp, rumble) in self.engine_sources.values() {
                            for key in [lp, rumble].into_iter().flatten() {
                                s.set_source_db(key, db);
                            }
                        }
                    }
                }
                SoundCommand::Play {
                    token,
                    sound_id,
                    flags,
                    offset,
                } => {
                    let Some(s) = self.sound.script_sounds() else {
                        continue;
                    };
                    let flags = flags | if s.is_streamer(sound_id) { 4 } else { 0 };
                    if let Some(key) = s.play_keyed(sound_id, flags, offset) {
                        self.script_sources.insert(token, key);
                    }
                }
                SoundCommand::PlayVoice {
                    token,
                    profile,
                    msg,
                    name,
                    flags,
                    offset,
                } => {
                    let Some(s) = self.sound.script_sounds() else {
                        continue;
                    };
                    match s.play_voice(profile, msg, flags, offset) {
                        Ok(Some(key)) => {
                            self.script_sources.insert(token, key);
                        }
                        Ok(None) => {}
                        Err(None) => self.reports.push(
                            SCRIPT_SOUND_FILE,
                            0xe8,
                            format!("*** ERROR: Voice profile {profile} does not exist"),
                        ),
                        Err(Some(profile_name)) => self.reports.push(
                            SCRIPT_SOUND_FILE,
                            0xe3,
                            format!(
                                "*** ERROR: Voice profile {} ({profile:x}) does not support message {}",
                                String::from_utf8_lossy(&profile_name),
                                String::from_utf8_lossy(&name)
                            ),
                        ),
                    }
                }
                SoundCommand::Prestart {
                    token,
                    sound_id,
                    flags,
                } => {
                    if let Some(s) = self.sound.script_sounds()
                        && let Some(key) = s.prestart(sound_id, flags)
                    {
                        self.script_sources.insert(token, key);
                    }
                }
                SoundCommand::RestartStreamed {
                    token,
                    sound_id,
                    offset,
                } => {
                    if let (Some(&key), Some(s)) =
                        (self.script_sources.get(&token), self.sound.script_sounds())
                    {
                        s.restart_streamed(key, sound_id, offset);
                    }
                }
                SoundCommand::Acquire(arch) => {
                    let (id, voice) = arch_parts(arch);
                    if let Some(s) = self.sound.script_sounds() {
                        s.acquire_arch(id, voice);
                    }
                }
                SoundCommand::ReleaseArch(arch) => {
                    let (id, voice) = arch_parts(arch);
                    if let Some(s) = self.sound.script_sounds() {
                        s.release_arch(id, voice);
                    }
                }
                SoundCommand::Stop { token } => {
                    if let (Some(key), Some(s)) = (
                        self.script_sources.remove(&token),
                        self.sound.script_sounds(),
                    ) {
                        s.stop_release(key);
                    }
                }
                SoundCommand::Refresh {
                    token,
                    attenuation,
                    use_fade,
                    pan,
                    position,
                } => {
                    if let (Some(&key), Some(s)) =
                        (self.script_sources.get(&token), self.sound.script_sounds())
                    {
                        let fade = if use_fade { s.audio_fade() } else { 0.0 };
                        s.refresh(key, fade + attenuation, pan, position);
                    }
                }
                SoundCommand::BindBackground { token, music } => {
                    if let Some(s) = self.sound.script_sounds()
                        && let Some(key) = s.bind_background(music)
                    {
                        self.script_sources.insert(token, key);
                    }
                }
                SoundCommand::ReleaseBackground { token } => {
                    if let (Some(key), Some(s)) = (
                        self.script_sources.remove(&token),
                        self.sound.script_sounds(),
                    ) {
                        s.release_source(key);
                    }
                }
                SoundCommand::RefreshBackground {
                    token,
                    attenuation,
                    pan,
                    position,
                } => {
                    if let (Some(&key), Some(s)) =
                        (self.script_sources.get(&token), self.sound.script_sounds())
                    {
                        s.refresh(key, attenuation, pan, position);
                    }
                }
            }
        }
    }

    /// `G_GfScriptManager.Shutdown()`'s `DestroyAll` (the intro base's
    /// leave, `LeaveIntroBase`): every sequence stopped and deleted, then
    /// the writes, sounds and characters their release queued.
    pub fn destroy_all_sequences(&mut self) {
        self.ask_fog_slider();
        self.begin_body_calls();
        let mut host = RoomCameras {
            skip_latch: self.skip_latch,
            sound: &mut *self.sound,
            cinema: self.cinema.as_deref_mut(),
            effects: &mut self.effects,
            sources: self.script_sources,
            runtimes: self.runtimes,
            entering: None,
            pool: self.sequences.pool.clone(),
            rtc_done: &mut self.rtc_done,
            ui: self.ui.as_deref_mut(),
            mission_responses: &mut self.mission_responses,
            character_scripts: Vec::new(),
        };
        self.sequences.destroy_all(&mut host);
        self.apply_camera_writes();
        self.apply_sound_commands();
        self.apply_room_changes();
    }

    /// `f` on the sequences with a script's context over the rooms, then
    /// what it asked of the cameras, the sounds and the rooms done.
    pub(super) fn with_script_cx(
        &mut self,
        rooms: &dyn RoomSource,
        f: impl FnOnce(&mut ScriptManager, &mut ScriptCx<'_>),
    ) {
        self.begin_body_calls();
        let mut host = RoomCameras {
            skip_latch: self.skip_latch,
            sound: &mut *self.sound,
            cinema: self.cinema.as_deref_mut(),
            effects: &mut self.effects,
            sources: self.script_sources,
            runtimes: self.runtimes,
            entering: None,
            pool: self.sequences.pool.clone(),
            rtc_done: &mut self.rtc_done,
            ui: self.ui.as_deref_mut(),
            mission_responses: &mut self.mission_responses,
            character_scripts: Vec::new(),
        };
        let mut cx = ScriptCx {
            source: self.source,
            module: self.scripts,
            reports: self.reports,
            host: &mut host,
            game: self.game,
            rooms: &HostRooms {
                rooms,
                runtimes: self.runtimes,
            },
            engine: self
                .engine
                .as_deref_mut()
                .map(|e| -> &mut dyn InstanceEngine { e }),
            rand: Some(self.rand),
            light_archs: self.light_archs.as_deref(),
            lods: self.lods.as_ref(),
        };
        f(self.sequences, &mut cx);
        for r in std::mem::take(&mut host.character_scripts) {
            if let Some(runtime) = self.runtimes.get_mut(&r) {
                runtime.scene_flags[2] = true;
            }
        }
        self.apply_camera_writes();
        self.apply_sound_commands();
        self.apply_room_changes();
    }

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
    fn room_loaded(&mut self, name: RoomName<'_>, data: &RoomData) {
        if let Some((lines, frame)) = self.layout.as_mut() {
            lines.extend(room_lines(data, name, *frame));
        }
    }
    fn location_audio_record(&mut self, location: u32, keep_audio: bool) {
        self.sound.oracle_location_audio(location, keep_audio);
    }
    fn sound(&mut self) -> &mut dyn SoundCalls {
        &mut *self.sound
    }
    #[track_caller]
    fn rand(&mut self) -> i32 {
        self.rand.rand()
    }
    /// `StoryStarForgetLastObjective`, for the client to apply; the solar
    /// and its visit flags are the controller's.
    fn base_loaded(&mut self, _base: u32) {
        self.forget_objective = true;
    }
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
        // The runtime's constructor resets the room fog (`GfFogReset`).
        {
            let mut pool = self.sequences.pool.borrow_mut();
            pool.fog.reset();
            pool.fog.table_fog = true;
        }
        self.ask_fog_slider();
        let inputs = RuntimeInputs {
            game,
            market,
            player_ship_archetype: self.player_ship_archetype,
            player_equipment: &self.player_equipment,
            player_collision_groups: &self.player_collision_groups,
            surface: self.surface,
            light_archs: self.light_archs.as_deref(),
            lods: self.lods.as_ref(),
        };
        let runtime = room_runtime::create(
            room,
            base,
            data,
            &inputs,
            self.engine.as_deref_mut(),
            self.reports,
            self.rand,
        );
        if let Some((lines, frame)) = self.layout.as_mut() {
            // A PetalDB prop's instance loads before its record, an
            // archetype's after it (`FObjectProp::Load`).
            for prop in &runtime.props {
                lines.extend(prop_load_lines(*frame, prop));
            }
            lines.push(room_animations_line(*frame, &runtime, data));
            // `FRoomShipPadTable::Build`'s ships: each one's model
            // (`MiscUtilLoadEngineInstance`, no script set, its material
            // entries kept).
            for ship in &runtime.ships {
                if let Some(l) = &ship.object.loaded {
                    let mesh = ship.object.mesh.as_deref().unwrap_or_default();
                    lines.push(engine_instance_line(*frame, mesh, l, None, true));
                }
            }
            lines.push(room_pads_line(*frame, &runtime));
            lines.push(room_runtime_line(*frame, &runtime));
            lines.push(room_flashlights_line(*frame, &runtime));
        }
        self.runtimes.insert(room, runtime);
        // The runtime's face, the last registered for the event (0xf).
        self.room_camera_event(true);
        // The runtime's tail (`room_control.cpp:2424-2440`): the fade
        // opened at its duration's speed, the letterbox away, the cursor
        // drawn as the arrow, the time held and the hotspots unlocked. A scene the
        // room's entry starts after this can take the cursor away again.
        if let Some(c) = self.cinema.as_deref_mut() {
            let speed = (1.0 / f64::from(c.fade.duration)) as f32;
            c.fade.set_target(0.0, speed);
            let opaque = c.fade.opaque();
            c.letterbox.set_target(0.0, 3.0, opaque);
        }
        // Drawn now; an earlier request of this frame is overtaken.
        self.effects.cursor_draw = None;
        if let Some(ui) = self.ui.as_deref_mut() {
            ui.cursor_drawn = true;
            ui.set_mouse_cursor(b"arrow", false);
        }
        self.effects.hold = true;
        self.effects.hotspot_lock = Some(false);
    }
    /// `DestroyRoomRuntime`: `~FRoomRuntime` first deletes every script
    /// sequence, of any room (`G_GfScriptManager.DestroyAll()`), so a left
    /// room's scenes stop with their sounds; then its ships' engine flames
    /// are released, and its props' instances and material entries are
    /// given back to the engine.
    fn destroy_room_runtime(&mut self, room: u32) {
        self.walk_room_destroyed(room);
        self.destroy_all_sequences();
        self.release_script_props();
        let Some(mut runtime) = self.runtimes.remove(&room) else {
            return;
        };
        if self.runtimes.is_empty() {
            self.room_camera_event(false);
        }
        // `~NewsVendorButton` and `~MissionVendorButton`: the window of the
        // room's button, still open, closes with the bar's open tab.
        if let Some(ui) = self.ui.as_deref_mut() {
            for button in &runtime.buttons {
                let window = match button.behavior {
                    2 => crate::neuronet::news::CLASS,
                    3 => crate::neuronet::mission_vendor::CLASS,
                    _ => continue,
                };
                let _ = super::nav_services::close_window(ui, window);
            }
        }
        // `~FObjectShip`'s engine arrays.
        if let Some(ship) = runtime.ships.iter_mut().find(|s| s.player) {
            let flames = std::mem::take(&mut ship.flames);
            self.drop_engine_arrays(&flames);
        }
        if let Some(engine) = self.engine.as_deref_mut() {
            runtime.destroy(engine);
        }
    }
    /// `RoomControlUpdateCharacter`: the slot's character takes the record
    /// (the hotspot re-gated, the record's idle script made its own), or a
    /// new character is made (`CreateCharacterObject`) for the free slot;
    /// one made with every slot taken is destroyed (D1703). In the oracle
    /// mode the new character's `charobj` record and the `roomcharupd`
    /// record.
    fn update_room_character(&mut self, props: &CharacterProperties, rooms: &dyn RoomSource) {
        self.begin_body_calls();
        let room = props.room_id;
        let Some(mut runtime) = self.runtimes.remove(&room) else {
            return;
        };
        let update = runtime.update_character(props, self.player_connection);
        if let Some(update) = update {
            self.character_object(room, &mut runtime, props, update, rooms);
        }
        // A new character's `Load` (`CreatePlacedCharacter`) runs its own
        // script on before the room's slot holds it: its writes are made
        // while it is not yet the room's player character.
        if matches!(update, Some(CharacterUpdate::New { .. })) {
            self.apply_room_changes();
        }
        self.runtimes.insert(room, runtime);
        if let Some(update) = update
            && let Some((lines, frame)) = self.layout.as_mut()
        {
            lines.push(room_char_line(*frame, room, props.key, update));
        }
        self.apply_camera_writes();
        self.apply_sound_commands();
        self.apply_room_changes();
    }
    /// `RoomControlPlayScenes` on the room's runtime, in the oracle mode
    /// with its `roomscenes` and `roomseq` records; then `NavBarEnsure`:
    /// the bar, laid out for the room (`OnLocationEntered`).
    fn room_entered(&mut self, room: u32, data: Option<&RoomData>, db: &LocationDb) {
        self.begin_body_calls();
        let player_ship = self
            .runtimes
            .values()
            .any(|r| usize::try_from(r.pads.player_pad).is_ok_and(|p| r.pads.pads[p].player));
        if let (Some(game), Some(data), Some(mut runtime)) =
            (self.game, data, self.runtimes.remove(&room))
        {
            let inputs = SceneInputs {
                game,
                mirror: db.room(room),
                landing_pending: *self.landing_pending,
                player_ship,
            };
            let snapshot = runtime.clone();
            let mut host = RoomCameras {
                skip_latch: self.skip_latch,
                sound: &mut *self.sound,
                cinema: self.cinema.as_deref_mut(),
                effects: &mut self.effects,
                sources: self.script_sources,
                runtimes: self.runtimes,
                entering: Some((room, &snapshot)),
                pool: self.sequences.pool.clone(),
                rtc_done: &mut self.rtc_done,
                ui: self.ui.as_deref_mut(),
                mission_responses: &mut self.mission_responses,
                character_scripts: Vec::new(),
            };
            let rooms = EnteringRoom {
                room,
                data,
                runtime: &snapshot,
            };
            let mut cx = ScriptCx {
                source: self.source,
                module: self.scripts,
                reports: self.reports,
                host: &mut host,
                game: Some(game),
                rooms: &rooms,
                engine: self
                    .engine
                    .as_deref_mut()
                    .map(|e| -> &mut dyn InstanceEngine { e }),
                rand: Some(self.rand),
                light_archs: self.light_archs.as_deref(),
                lods: self.lods.as_ref(),
            };
            let played = runtime.play_scenes(data, &inputs, self.sequences, &mut cx);
            self.sequences.reap(cx.host);
            if let Some((character, _)) = played.start_script {
                self.obj_selects.push(character);
            }
            self.runtimes.insert(room, runtime);
            // `RoomControlStartScenes` ends, either way, with the landing
            // no longer pending.
            *self.landing_pending = false;
            if let Some((lines, frame)) = self.layout.as_mut() {
                lines.push(room_scenes_line(*frame, room, &played.lists));
                for (source, id) in &played.sequences {
                    if let Some(s) = self.sequences.sequence(*id)
                        && !matches!(source, SceneSource::Landing | SceneSource::Behavior)
                    {
                        let file = s
                            .current_entry()
                            .and_then(|e| e.script.as_ref())
                            .and_then(|g| g.script_file.clone());
                        if let Some(note) = self.sequences.take_spawn_of(file.as_deref()) {
                            lines.extend(spawn_note_lines(*frame, &note));
                        }
                        let s = self
                            .sequences
                            .sequence(*id)
                            .expect("the sequence just read");
                        lines.push(room_sequence_line(*frame, room, source.name(), s));
                    }
                }
            }
            self.apply_camera_writes();
            self.apply_sound_commands();
            self.apply_room_changes();
        }
        if let Some(ui) = self.ui.as_deref_mut()
            && let Some(bar) = nav_bar::ensure(ui)
            && let (Some(game), Some(data), Some(runtime)) =
                (self.game, data, self.runtimes.get(&room))
        {
            // `OnLocationEntered`: the room's nickname from the base list,
            // the base's news from the receiver.
            let base = runtime.base;
            let nickname = room_nickname(game, base, room);
            let inputs = nav_bar::LocationInputs {
                room: data,
                nickname: &nickname,
                base,
                location: room,
                news: db.base(base).map_or(0, |b| b.news.len()),
                player_ship: self.player_ship_archetype != 0,
                needs_repair: self.player_needs_repair,
            };
            nav_bar::location_entered(ui, bar, &inputs);
        }
    }
    fn base_walk_tick(&mut self, dt: f32, room: u32, rooms: &dyn RoomSource) {
        self.walk_tick(dt, room, rooms);
    }
    fn base_walk_after_world(&mut self, rooms: &dyn RoomSource) {
        self.walk_after_world(rooms);
    }
    fn base_walk_settle(&mut self, rooms: &dyn RoomSource) {
        self.walk_settle(rooms);
    }
    fn base_walk_leave(&mut self) {
        self.walk_leave();
    }
    /// `NavBarDestroy`: the "NavBar" window, if there is one, destroyed and
    /// deleted.
    fn nav_bar_destroy(&mut self) {
        if let Some((ui, id)) = self.find(nav_bar::NAME) {
            ui.destroy(id);
            ui.delete(id);
        }
    }
    /// `NnArrivalTextDestroy` on the client's arrival text window.
    fn pending_arrival_delay(&self) -> Option<u32> {
        self.effects.arrival_delay_ms
    }
    fn show_base_arrival(&mut self, room: u32, base: u32, delay_ms: u32, rooms: &dyn RoomSource) {
        let mut delay_ms = delay_ms;
        if let Some(runtime) = self.runtimes.get(&room) {
            // `RoomControlGetField517`.
            if runtime.scene_flags[3] {
                return;
            }
            // `RoomControlHasLandingScript`: the player's pad's placement
            // has a landing script.
            let landing = usize::try_from(runtime.pads.player_pad)
                .ok()
                .and_then(|pad| rooms.room_data(room)?.ships.get(pad).cloned())
                .is_some_and(|ship| ship.landing_script.is_some());
            if !landing {
                delay_ms = 0;
                self.effects.arrival_delay_ms = Some(0);
            }
        }
        // `FILD qword`, `FMUL 0.001f`, `FSTP float`.
        let seconds = (f64::from(delay_ms) * f64::from(0.001f32)) as f32;
        let (base_strid, system_strid) = self.game.map_or((0, 0), |g| {
            g.universe.bases.get(&base).map_or((0, 0), |b| {
                let system = g
                    .universe
                    .systems
                    .get(&b.system)
                    .map_or(0, |s| s.strid_name);
                (b.strid_name, system)
            })
        });
        // `IsPlayerDockedbaseline`: the player's base, masked.
        let docked = base & 0x3fff_ffff != 0;
        if let (Some(ui), Some(window)) = (self.ui.as_deref_mut(), self.arrival_text.as_deref_mut())
        {
            crate::neuronet::arrival_text::show_base(
                ui,
                window,
                docked,
                base_strid,
                system_strid,
                seconds,
            );
        }
    }
    fn stop_all_sounds(&mut self) {
        self.sound.stop_all_except(0);
    }
    fn shutdown_scripts(&mut self) {
        self.destroy_all_sequences();
    }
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
    fn load_flashlight_textures(&mut self) {
        if let Some(engine) = self.engine.as_deref_mut() {
            engine.load_flashlight_textures();
        }
    }
    fn release_flashlight_textures(&mut self) {
        if let Some(engine) = self.engine.as_deref_mut() {
            engine.release_flashlight_textures();
        }
    }
    fn screen_room(&mut self, location: u32) {
        if let Some(script) = self.oracle.as_deref_mut() {
            script.note_screen("room", location);
        }
    }
    fn take_rtc_done(&mut self) -> Vec<u32> {
        std::mem::take(&mut self.rtc_done)
    }
    fn take_visit_marks(&mut self) -> Vec<super::location_controller::VisitMark> {
        std::mem::take(&mut self.effects.visit_marks)
    }
    fn take_mission_responses(&mut self) -> Vec<(u32, u32, bool)> {
        std::mem::take(&mut self.mission_responses)
    }
    fn fade_in_base(&mut self) {
        if let Some(c) = self.cinema.as_deref_mut() {
            c.fade.set_immediate(1.0);
            // `SetFadeImmediate` puts the duration back to 1 first.
            let rate = (1.0 / f64::from(c.fade.duration)) as f32;
            c.fade.set_target(0.0, rate);
        }
    }
    fn set_landing_pending(&mut self, pending: bool) {
        *self.landing_pending = pending;
    }
    fn register_script_events(&mut self) {
        if let Some(events) = self.events {
            events.borrow_mut().register_handler(
                crate::hud_events::Handler::GfScriptManager,
                crate::hud_events::EVENT_CANCEL,
            );
        }
    }
    fn unregister_script_events(&mut self) {
        if let Some(events) = self.events {
            events.borrow_mut().unregister_handler_event(
                crate::hud_events::Handler::GfScriptManager,
                crate::hud_events::EVENT_CANCEL,
            );
        }
    }
    /// The scene sequences advanced; what they do to the rest of the
    /// client is not the host's yet (divergence D1705).
    fn update_scripts(&mut self, ms: i32, rooms: &dyn RoomSource) {
        self.begin_body_calls();
        let mut host = RoomCameras {
            skip_latch: self.skip_latch,
            sound: &mut *self.sound,
            cinema: self.cinema.as_deref_mut(),
            effects: &mut self.effects,
            sources: self.script_sources,
            runtimes: self.runtimes,
            entering: None,
            pool: self.sequences.pool.clone(),
            rtc_done: &mut self.rtc_done,
            ui: self.ui.as_deref_mut(),
            mission_responses: &mut self.mission_responses,
            character_scripts: Vec::new(),
        };
        let mut cx = ScriptCx {
            source: self.source,
            module: self.scripts,
            reports: self.reports,
            host: &mut host,
            game: self.game,
            rooms: &HostRooms {
                rooms,
                runtimes: self.runtimes,
            },
            engine: self
                .engine
                .as_deref_mut()
                .map(|e| -> &mut dyn InstanceEngine { e }),
            rand: Some(self.rand),
            light_archs: self.light_archs.as_deref(),
            lods: self.lods.as_ref(),
        };
        self.sequences.update(ms, &mut cx);
        // `RoomControlRequestCharacterScripts`: the runtime's `+0x516`.
        for room in std::mem::take(&mut host.character_scripts) {
            if let Some(runtime) = self.runtimes.get_mut(&room) {
                runtime.scene_flags[2] = true;
            }
        }
        self.apply_camera_writes();
        self.apply_sound_commands();
        self.apply_room_changes();
    }
    /// The boxes' answers through the same calls as the scripts' update:
    /// the boxes closed, the letterbox and the cursor, the responses kept
    /// for the server.
    fn poll_offer_dialogs(&mut self) {
        self.begin_body_calls();
        let mut host = RoomCameras {
            skip_latch: self.skip_latch,
            sound: &mut *self.sound,
            cinema: self.cinema.as_deref_mut(),
            effects: &mut self.effects,
            sources: self.script_sources,
            runtimes: self.runtimes,
            entering: None,
            pool: self.sequences.pool.clone(),
            rtc_done: &mut self.rtc_done,
            ui: self.ui.as_deref_mut(),
            mission_responses: &mut self.mission_responses,
            character_scripts: Vec::new(),
        };
        self.sequences.poll_dialogs(&mut host);
        for room in std::mem::take(&mut host.character_scripts) {
            if let Some(runtime) = self.runtimes.get_mut(&room) {
                runtime.scene_flags[2] = true;
            }
        }
        self.apply_camera_writes();
        self.apply_sound_commands();
        self.apply_room_changes();
    }
    /// `RoomControlDraw`'s room for the frames that follow: the frame's
    /// lights (`CollectRoomLights`), the room's fog (`GfFogApply`), and each
    /// prop whose type its options show (`FObjectProp::DrawOpaque`'s
    /// `IsPropTypeShown`) with its fog enable and lights
    /// (`ApplyObjectLighting` at its instance's position). A prop's
    /// `bVisible` does not hide it: `ApplyObjectLighting` gives a prop whose
    /// `IsVisible` answers false a black ambient.
    fn publish_room_scene(&mut self, room: u32) {
        let mut option = |id: u32| -> i32 {
            self.ui
                .as_deref_mut()
                .map_or(1, |ui| ui.services.game_option(id))
        };
        let lighting = option(room_lights::OPT_LIGHTING) != 0;
        // `RoomControlDraw`'s flashlight flares: `[EFFECTS]` on and
        // `FLASHLIGHTS` above 0.
        let flares_on =
            option(gf_fog::OPT_EFFECTS) != 0 && option(crate::flash_light::OPT_FLASHLIGHTS) > 0;
        // The flashlights of `FObjectShip::DrawTranslucent` and
        // `FObjectProp::DrawTranslucent`: `DrawFlashlightFlares`' own `[EFFECTS]` and nonzero `FLASHLIGHTS`.
        let ship_flares_on =
            option(gf_fog::OPT_EFFECTS) != 0 && option(crate::flash_light::OPT_FLASHLIGHTS) != 0;
        // `FLightsCameraParticles::Draw`'s options, and those
        // `FObjectShip::DrawEffects` asks before its flames.
        let particles_on =
            option(gf_fog::OPT_EFFECTS) != 0 && option(crate::space_effects::OPT_PARTICLES) != 0;
        let ships_on = option(room_lights::OPT_OBJECTS) != 0 && option(room_lights::OPT_SHIPS) != 0;
        // `RoomControlDrawShadow`'s gates: the `SHADOWS` option and the
        // `shadow_glare` slider (the room's shadow light below).
        let shadows_option = option(room_lights::OPT_SHADOWS) != 0;
        let fog_options = option(gf_fog::OPT_EFFECTS) != 0 && option(gf_fog::OPT_NEBULA) != 0;
        let shown: Vec<bool> = self.runtimes.get(&room).map_or_else(Vec::new, |r| {
            r.props
                .iter()
                .map(|p| room_lights::prop_type_shown(p.category, &mut option))
                .collect()
        });
        // The ships on the pads, made with the runtime after its props:
        // `FObjectShip::DrawOpaque` wants `[OBJECTS]` and `SHIPS` on and
        // `LIKE_PETAL` off; `FDealerShipObject::DrawOpaque` tests nothing.
        let player_ship_shown = option(room_lights::OPT_OBJECTS) != 0
            && option(room_lights::OPT_SHIPS) != 0
            && option(OPT_LIKE_PETAL) == 0;
        // The room's sequences' script props (`FObjectProp`s the spawn made
        // in this room), after the room's own in `G_RoomObjects`' order.
        // A detached prop (joined to a character's hand) is drawn with the
        // character's instance tree, not by its own draw
        // (`FObjectProp::DrawOpaque`'s `bDetached`).
        let script_props: Vec<&super::room_runtime::RuntimeProp> = self
            .sequences
            .sequences()
            .filter(|(_, s)| s.room == Some(room))
            .flat_map(|(_, s)| s.entries.iter())
            .filter_map(|e| e.script.as_ref())
            .flat_map(|script| {
                let detached = script.detached_instances();
                script
                    .props
                    .iter()
                    .filter(move |p| p.instance().is_none_or(|i| !detached.contains(&i)))
            })
            .collect();
        let script_shown: Vec<bool> = script_props
            .iter()
            .map(|p| room_lights::prop_type_shown(p.category, &mut option))
            .collect();
        // `FCharacterObject::DrawOpaque`'s options: `[OBJECTS]` and
        // `CHARACTERS` on, `LIKE_PETAL` off.
        let characters_on = option(room_lights::OPT_OBJECTS) != 0
            && option(OPT_CHARACTERS) != 0
            && option(OPT_LIKE_PETAL) == 0;
        // The room's characters: its slots', then its sequences' own (the
        // characters their DEFORMABLE entities made), as `G_RoomObjects`
        // holds them.
        let mut characters: Vec<SharedCharacter> = self
            .runtimes
            .get(&room)
            .map(|r| r.character_objects.iter().flatten().cloned().collect())
            .unwrap_or_default();
        characters.extend(
            self.walk_avatar()
                .filter(|(r, _)| *r == room)
                .map(|(_, c)| c),
        );
        for (_, s) in self
            .sequences
            .sequences()
            .filter(|(_, s)| s.room == Some(room))
        {
            characters.extend(s.characters.borrow().own.iter().map(|(c, _)| c.clone()));
        }
        let pool = self.sequences.pool.clone();
        let fog_state = {
            let mut pool = pool.borrow_mut();
            pool.fog.options = fog_options;
            pool.fog
        };
        let fog_active = fog_state.is_active();
        let mut scene = neuron_client::engine::RoomScene {
            objects: Vec::new(),
            fog: fog_state.apply(),
            characters: Some(Vec::new()),
            flashlights: Vec::new(),
        };
        // `RoomControlDrawObject`'s glare asks the slider alone.
        let glare_slider = self
            .game
            .is_some_and(|g| g.rtc_slider.is_enabled(b"shadow_glare", self.reports));
        let shadow_glare = shadows_option && glare_slider;
        // `OracleRoomBegin` (PT49): `RoomControlDraw` starts the room
        // pass's records, which the next dump writes, only for a current
        // room with its runtime (`DrawClientLocation`); a frame without
        // one keeps the last set.
        let oracle_frame = if self.runtimes.contains_key(&room) {
            self.oracle.as_deref_mut().map(|o| {
                o.room_begin();
                o.frame()
            })
        } else {
            None
        };
        // `OracleOnRoomLighting`'s lines, each with its object's layer:
        // `RoomControlDraw` lights the objects in its layer walk, so they
        // are written in that order below.
        let mut room_notes: Vec<(u8, u64, String)> = Vec::new();
        if let Some(runtime) = self.runtimes.get_mut(&room) {
            room_lights::collect_room_lights(runtime, lighting, &pool.borrow().lights);
            if flares_on {
                scene.flashlights = runtime
                    .flashlights
                    .iter()
                    .map(crate::flash_light::FlashLight::flare)
                    .collect();
            }
            let oracle_view = oracle_frame.map(|_| {
                use neuron_client::render::appearance::Camera as _;
                neuron_core::math::Transform::from_words(runtime.camera.view_transform())
            });
            let shadows = shadow_glare && runtime.shadow_light;
            let glare_light =
                (glare_slider && runtime.glare_light.on).then(|| runtime.glare_light.clone());
            // `FObjectProp::DrawOpaque`: a type-5 prop casts its shadow at
            // height 0; the ships on the pads at their shadow height
            // (`FObjectShip` and `FDealerShipObject`, both made with their
            // shadow on).
            let prop_shadow =
                |p: &super::room_runtime::RuntimeProp| (shadows && p.category == 5).then_some(0.0);
            let script = script_props
                .iter()
                .copied()
                .zip(script_shown)
                .map(|(p, shown)| (p, shown, prop_shadow(p), p.flares(ship_flares_on)));
            // `FObjectShip::DrawTranslucent`: `[OBJECTS]`, `SHIPS` and
            // `Flag14`, then at most 32 of the set's lights
            // (`FFlashLightSet::Draw`).
            let ships = runtime.ships.iter().map(|s| {
                let flares = if ship_flares_on && player_ship_shown && s.object.running_lights {
                    s.equipment
                        .lights
                        .iter()
                        .take(32)
                        .map(crate::flash_light::FlashLight::flare)
                        .collect()
                } else {
                    Vec::new()
                };
                (
                    &s.object,
                    !s.player || player_ship_shown,
                    shadows.then_some(s.shadow_height),
                    flares,
                )
            });
            let props = runtime
                .props
                .iter()
                .zip(shown)
                .map(|(p, shown)| (p, shown, prop_shadow(p), p.flares(ship_flares_on)));
            // `G_RoomObjects`' order across the kinds: the engine's stable
            // sort on the layer keeps it within each layer.
            let mut objects: Vec<_> = props.chain(ships).chain(script).collect();
            objects.sort_by_key(|(prop, _, _, _)| prop.order);
            for (prop, shown, shadow, flares) in objects {
                let Some(root) = prop.instance() else {
                    continue;
                };
                if !shown {
                    continue;
                }
                let pos = self.engine.as_deref_mut().map_or([0.0; 3], |e| {
                    let t = e.instance_transform(Some(root)).translation;
                    [t.x, t.y, t.z]
                });
                let lit = room_lights::object_lighting(runtime, prop, pos, lighting, fog_active);
                if let (Some(frame), Some(view)) = (oracle_frame, oracle_view.as_ref()) {
                    let name = self
                        .engine
                        .as_deref_mut()
                        .map(|e| e.instance_name(Some(root)))
                        .unwrap_or_default();
                    room_notes.push((
                        prop.layer,
                        prop.order,
                        room_object_light_line(
                            frame,
                            &RoomLightNote {
                                call: "draw",
                                room,
                                layer: prop.layer,
                                name: &name,
                                pos,
                                fog: lit.fog,
                                lit: prop.lit,
                                group: prop.light_group,
                                lighting: &lit.lighting,
                            },
                            view,
                        ),
                    ));
                }
                scene.objects.push(neuron_client::engine::RoomObjectDraw {
                    root,
                    layer: prop.layer as i8,
                    order: prop.order,
                    render: prop.render,
                    fog: lit.fog,
                    lighting: Some(lit.lighting),
                    shadow,
                    // `RoomControlDrawObject`: `bEnvMap` and perf slot 0
                    // above 0.
                    envmap: prop.env_map && self.envmap_slot > 0.0,
                    glare: glare_light.as_ref().map(|g| room_lights::glare(g, pos)),
                    flares,
                });
            }
            // Each character's levels (`PickLods`) at its root bone's
            // distance from the room camera.
            if characters_on && let Some(game) = self.game {
                use neuron_client::render::appearance::Camera as _;
                let eye = runtime.camera.position();
                let half_fov = runtime.camera.half_fov_x_deg();
                let low_lod = game
                    .rtc_slider
                    .is_enabled(b"low_character_lod", self.reports);
                let tables = &game.costumes.detail_switch_tables;
                let list = scene.characters.get_or_insert_with(Vec::new);
                for shared in &characters {
                    // `Hotspot->UpdateScreenRect(RoomCamera)`: the unit
                    // sphere at the root bone through the room camera.
                    // (`GetEngineInstance`: the body's first bone, asked
                    // each time.)
                    let root = self
                        .engine
                        .as_deref_mut()
                        .and_then(|e| shared.borrow().root(Some(&*e)));
                    let root_pos = self.engine.as_deref_mut().and_then(|e| {
                        let t = e.instance_transform(Some(root?)).translation;
                        Some([t.x, t.y, t.z])
                    });
                    let root_name = self
                        .engine
                        .as_deref_mut()
                        .and_then(|e| Some(e.instance_name(Some(root?))))
                        .unwrap_or_default();
                    if let Some(pos) = root_pos {
                        let (rect, offscreen) =
                            super::hotspot::character_screen_rect(&mut runtime.camera, pos);
                        let mut c = shared.borrow_mut();
                        c.hotspot_rect = rect;
                        c.hotspot_offscreen = offscreen;
                        c.hotspot_root = Some(pos);
                    }
                    let character = shared.borrow();
                    let Some(body) = character.lod.body else {
                        continue;
                    };
                    // The body's bounding sphere must touch the room
                    // camera's view (`MiscUtilSphereInView`): its centre
                    // through the view transform, classified 3 or more.
                    let (radius, centre) = self
                        .engine
                        .as_deref_mut()
                        .and_then(|e| e.character_bounds(body))
                        .unwrap_or((0.0, [0.0; 3]));
                    let view = runtime.camera.view_transform();
                    let in_view = runtime.camera.classify_sphere(
                        neuron_client::render::deformable::math::transform_xform12(&view, &centre),
                        radius,
                    ) >= 3;
                    if !in_view {
                        list.push(neuron_client::engine::RoomCharacterDraw {
                            body,
                            lods: None,
                            layer: character.layer.cast_signed(),
                            order: character.order,
                            shadow: None,
                            fog: false,
                            lighting: None,
                        });
                        continue;
                    }
                    let distance = self.engine.as_deref_mut().map_or(1.0, |e| {
                        e.character_root(body).map_or(1.0, |root| {
                            let t = e.instance_transform(Some(root)).translation;
                            let d = [
                                f64::from(t.x) - f64::from(eye[0]),
                                f64::from(t.y) - f64::from(eye[1]),
                                f64::from(t.z) - f64::from(eye[2]),
                            ];
                            (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt() as f32
                        })
                    });
                    let lods = super::character_object::pick_lods(
                        &character.lod,
                        tables,
                        distance,
                        half_fov,
                        low_lod,
                    );
                    // `RoomControlLightObject`: `ApplyObjectLighting` at the
                    // body's first bone.
                    let lit = room_lights::character_lighting(
                        runtime,
                        &character,
                        root_pos.unwrap_or([0.0; 3]),
                        lighting,
                        fog_active,
                    );
                    if let (Some(frame), Some(view)) = (oracle_frame, oracle_view.as_ref()) {
                        room_notes.push((
                            character.layer,
                            character.order,
                            room_object_light_line(
                                frame,
                                &RoomLightNote {
                                    call: "light",
                                    room,
                                    layer: character.layer,
                                    name: &root_name,
                                    pos: root_pos.unwrap_or([0.0; 3]),
                                    fog: lit.fog,
                                    lit: character.lit,
                                    group: character.light_group,
                                    lighting: &lit.lighting,
                                },
                                view,
                            ),
                        ));
                    }
                    list.push(neuron_client::engine::RoomCharacterDraw {
                        body,
                        lods: Some(lods),
                        layer: character.layer.cast_signed(),
                        order: character.order,
                        shadow: root
                            .filter(|_| shadows)
                            .map(|root| (root, character.height)),
                        fog: lit.fog,
                        lighting: Some(lit.lighting),
                    });
                }
            }
        }
        if let Some(oracle) = self.oracle.as_deref_mut() {
            for line in layer_walk(room_notes) {
                oracle.room_record(line);
            }
        }
        if let Some(engine) = self.engine.as_deref_mut() {
            engine.set_room_scene(scene);
        }
        self.sequences.psys_draws = if particles_on && self.runtimes.contains_key(&room) {
            self.room_effects(room, ships_on)
        } else {
            Vec::new()
        };
        self.publish_hotspots(room);
    }
    fn release_hovered_hotspot(&mut self) {
        if let Some(events) = self.events {
            events.borrow().hotspots.borrow_mut().release_hover();
        }
    }
    /// `FRoomRuntime::Update`'s start-script step on each room runtime: a
    /// requested character start script (`+0x516`) runs, unless the
    /// room's scenes already ran (`+0x514`), the start behaviour found
    /// (`RoomControlFindStartScript`, `RoomControlRunStartScript`); the
    /// scenes count as run either way. The camera move, the flashlights
    /// and the buttons of the same update are not the host's yet.
    fn take_hotspot_events(&mut self) -> Vec<(SharedCharacter, super::hotspot::HotspotEvent)> {
        let Some(events) = self.events else {
            return Vec::new();
        };
        let taken = {
            let hotspots = Rc::clone(&events.borrow().hotspots);
            let mut tracker = hotspots.borrow_mut();
            tracker.take_events()
        };
        if taken.is_empty() {
            return Vec::new();
        }
        let characters = self.hotspot_characters();
        taken
            .into_iter()
            .filter_map(|(key, event)| {
                characters
                    .iter()
                    .find(|c| Rc::as_ptr(c) as *const () as usize == key)
                    .map(|c| (c.clone(), event))
            })
            .collect()
    }
    fn take_launch(&mut self) -> Option<super::location_controller::Launch> {
        self.launched.take()
    }
    fn hold_requested(&self) -> bool {
        self.effects.hold
    }
    fn take_nav_click(&mut self) -> Option<super::nav_bar::NavBarClick> {
        let ui = self.ui.as_deref_mut()?;
        let id = ui.find_by_name(super::nav_bar::NAME)?;
        ui.widget_mut::<super::nav_bar::NavBar>(id)?.take_click()
    }
    fn with_nav_bar(
        &mut self,
        room: u32,
        rooms: &dyn RoomSource,
        db: &LocationDb,
        f: &mut dyn FnMut(&mut NavBar, &mut Ui, &mut dyn NavBarCalls),
    ) -> Vec<i32> {
        let Some(ui) = self.ui.as_deref_mut() else {
            return Vec::new();
        };
        let Some(bar) = ui.find_by_name(nav_bar::NAME) else {
            return Vec::new();
        };
        let cameras = rooms.room_data(room).map_or(&[][..], |d| &d.cameras[..]);
        let setpoints = rooms.room_data(room).map_or(&[][..], |d| &d.setpoints[..]);
        let fade_duration = self.cinema.as_deref().map_or(0.0, |c| c.fade.duration);
        let mut calls = NavCalls {
            runtime: self.runtimes.get_mut(&room),
            behaviors: db.room(room).map(|r| &r.script_behaviors),
            cameras,
            dealer_input: self.dealer_input.as_ref(),
            launch_equipment: self.launch_equipment,
            player_ship_archetype: self.player_ship_archetype,
            launch: false,
            voices: Vec::new(),
            notify: Vec::new(),
            starts: Vec::new(),
            visits: Vec::new(),
            setpoints,
            fade_duration,
            fades: Vec::new(),
            bodies: self.sequences.bodies.clone(),
            released: None,
        };
        let needs_repair = self.player_needs_repair;
        ui.with_widget(bar, (), |w, ui| {
            if let Some(nav) = w.as_any_mut().downcast_mut::<NavBar>() {
                // `PlayerNeedsRepair` as `RefreshRepairTab` reads it in the
                // bar's next update (a frame later than the reference).
                nav.needs_repair = needs_repair;
                f(nav, ui, &mut calls);
            }
        });
        let NavCalls {
            notify,
            starts,
            launch,
            visits,
            voices,
            fades,
            released,
            ..
        } = calls;
        // Before the click's own scripts, which take the character over.
        if let Some(player) = released {
            self.walk_resume(&player, rooms);
        }
        for (target, speed) in fades {
            if let Some(c) = self.cinema.as_deref_mut() {
                c.fade.set_target(target, speed);
            }
        }
        self.rebuild_nav_bar(room, rooms, db);
        self.effects.visit_marks.extend(visits);
        self.voice_requests.extend(voices);
        self.hand_panel_hold();
        if launch {
            // `GfObjectShip()`: the player's ship on the room's pad. With
            // its pad's launching script, `PlayLaunchScript`; else
            // `RequestGameflowMissionBriefing`. Then the bar destroyed with
            // its room controls, which are its children.
            let script = self.runtimes.get(&room).and_then(|r| {
                let ship = r.ships.iter().find(|s| s.player)?;
                rooms
                    .room_data(room)?
                    .ships
                    .get(ship.pad)?
                    .launching_script
                    .clone()
            });
            if let Some(script) = script {
                self.play_launch_script(room, &script, rooms);
                self.launched = Some(super::location_controller::Launch::Script);
            } else {
                self.set_fade_immediate(1.0);
                self.launched = Some(super::location_controller::Launch::Briefing);
            }
            self.nav_bar_destroy();
        }
        for start in starts {
            match start {
                NavStart::Script {
                    name,
                    fade,
                    letterbox,
                } => self.play_nav_script(room, &name, fade, letterbox, rooms),
                NavStart::Behavior {
                    room: owner,
                    character,
                    behavior,
                    role,
                } => {
                    self.play_behavior_script(
                        owner,
                        character,
                        behavior,
                        CameraDone::CharacterBehaviorStopped { role },
                        db,
                        rooms,
                    );
                }
                NavStart::Select(key) => self.obj_selects.push(key),
            }
        }
        notify
    }
    fn take_sequence_callbacks(&mut self) -> Vec<CameraDone> {
        std::mem::take(&mut self.effects.sequence_callbacks)
    }
    fn loaded_rooms(&self) -> Vec<u32> {
        self.runtimes.keys().copied().collect()
    }
    fn room_buttons(&mut self, room: u32) -> Vec<super::room_runtime::RoomButton> {
        self.runtimes
            .get(&room)
            .map(|r| r.buttons.clone())
            .unwrap_or_default()
    }
    fn set_room_buttons(&mut self, room: u32, buttons: Vec<super::room_runtime::RoomButton>) {
        if let Some(r) = self.runtimes.get_mut(&room) {
            r.buttons = buttons;
        }
    }
    fn fade_duration(&self) -> f32 {
        self.cinema.as_deref().map_or(0.0, |c| c.fade.duration)
    }
    fn set_fade_target(&mut self, target: f32, speed: f32) {
        if let Some(c) = self.cinema.as_deref_mut() {
            c.fade.set_target(target, speed);
        }
    }
    fn set_fade_immediate(&mut self, level: f32) {
        if let Some(c) = self.cinema.as_deref_mut() {
            c.fade.set_immediate(level);
        }
    }
    fn set_cursor_draw(&mut self, on: bool) {
        if let Some(ui) = self.ui.as_deref_mut() {
            ui.cursor_drawn = on;
        }
    }
    /// The news (`NewsVendorButton::Activate`) and the mission vendor
    /// (`MissionVendorButton::Activate`) made over the current base's
    /// records, the player's ship and the base's commodities, as their
    /// `Create` reads them.
    fn open_vendor_window(
        &mut self,
        name: &[u8],
        close_first: bool,
        source: &super::location_controller::VendorSource<'_>,
    ) {
        let Some(ui) = self.ui.as_deref_mut() else {
            return;
        };
        if close_first {
            let _ = super::nav_services::close_window(ui, name);
        }
        if name == crate::neuronet::news::CLASS {
            let ticker_goods = match (self.game, source.market) {
                (Some(game), Some(market)) => {
                    crate::neuronet::news::ticker_goods(&game.goods, market)
                }
                _ => Vec::new(),
            };
            let input = crate::neuronet::news::NewsInput {
                news: source.news.clone(),
                ticker_goods,
            };
            let _ = crate::neuronet::news::open(ui, input);
        } else if name == crate::neuronet::mission_vendor::CLASS {
            let input = crate::neuronet::mission_vendor::MissionVendorInput {
                offers: source.offers.clone(),
                ship_arch_id: self.player_ship_archetype,
                no_missions_reason: source.why_empty,
            };
            let _ = crate::neuronet::mission_vendor::open(ui, input);
        } else {
            let _ = ui.create_by_class(
                Some(name),
                name,
                None,
                &mut neuron_client::ui::tree::Payload::None,
            );
        }
    }
    fn take_obj_selects(&mut self) -> Vec<u32> {
        std::mem::take(&mut self.obj_selects)
    }
    fn take_location_change(&mut self) -> Option<u32> {
        self.effects.location_change.take()
    }
    fn take_room_move(&mut self) -> Option<u32> {
        let spaceflight = neuron_core::id::create_id(b"Spaceflight");
        self.effects.location_change.take_if(|l| *l != spaceflight)
    }
    fn update_cinema(&mut self, room: u32, dt: f32) {
        let looking = self.walk_looking();
        let Some(cinema) = self.cinema.as_deref_mut() else {
            return;
        };
        let surface = (
            i32::try_from(self.surface.0).unwrap_or(i32::MAX),
            i32::try_from(self.surface.1).unwrap_or(i32::MAX),
        );
        let camera = self.runtimes.get_mut(&room).map(|r| (room, &mut r.camera));
        cinema.letterbox.update_room(camera, surface, dt);
        cinema.fade.update(dt);
        // The cursor comes back once the letterbox and the fade are clear
        // in a room whose camera does not move (`+0x1338`).
        let clear = cinema.letterbox.target == 0.0
            && cinema.letterbox.amount == 0.0
            && cinema.fade.target == 0.0
            && cinema.fade.level == 0.0;
        if clear
            && self
                .runtimes
                .get(&room)
                .is_some_and(|r| !r.camera_move.moving)
            && !looking
            && let Some(ui) = self.ui.as_deref_mut()
            && !ui.cursor_drawn
        {
            ui.cursor_drawn = true;
        }
        self.walk_room_checked();
    }
    fn update_camera_moves(&mut self, dt: f32) -> Vec<(u32, super::room_camera::CameraDone)> {
        let mut done = Vec::new();
        for (room, runtime) in self.runtimes.iter_mut() {
            if let Some(d) = runtime
                .camera_move
                .update(&mut runtime.camera, dt, self.skip_latch)
            {
                done.push((*room, d));
            }
        }
        self.hand_panel_hold();
        done
    }
    fn update_flashlights(&mut self, dt: f32) {
        let Some(ui) = self.ui.as_deref_mut() else {
            return;
        };
        if ui.services.game_option(gf_fog::OPT_EFFECTS) == 0
            || ui.services.game_option(crate::flash_light::OPT_FLASHLIGHTS) <= 0
        {
            return;
        }
        for runtime in self.runtimes.values_mut() {
            for light in &mut runtime.flashlights {
                light.update(dt);
            }
        }
    }
    fn update_props(&mut self, dt: f32) {
        self.expand_engine_commands();
        // `FObjectShip::Update` under `[OBJECTS]` and `SHIPS`: each flame
        // (`FObjectShipEngineFx::Update`) placed at its hardpoint and
        // stepped; a stopping one dropped once it has finished.
        let ships_on = self.ui.as_deref_mut().is_some_and(|ui| {
            ui.services.game_option(room_lights::OPT_OBJECTS) != 0
                && ui.services.game_option(room_lights::OPT_SHIPS) != 0
        });
        if ships_on && let Some(engine) = self.engine.as_deref_mut() {
            use super::scene_components::PsysCommand as P;
            let mut out = Vec::new();
            for runtime in self.runtimes.values_mut() {
                for ship in &mut runtime.ships {
                    for flame in &mut ship.flames {
                        out.push(flame_tick(engine, flame, dt));
                        if flame.stopping {
                            out.push(P::Poll {
                                serial: flame.serial,
                                flags: 4,
                            });
                        } else if f64::from(flame.lifetime) >= 0.0 {
                            let remaining = f64::from(flame.lifetime) - f64::from(dt);
                            flame.lifetime = remaining as f32;
                            if !(remaining > 0.0 || remaining.is_nan()) {
                                out.push(P::Dispatch {
                                    serial: flame.serial,
                                    flags: 1,
                                });
                                flame.stopping = true;
                                flame.lifetime = 0.0;
                            }
                        }
                    }
                }
            }
            self.sequences.psys.borrow_mut().extend(out);
        }
        // Its engine sounds at their hardpoints' instances (slot 35), its
        // `MixerWalk` and `UpdateInstance`; a dealer's ship
        // (`FDealerShipObject::Update`) has the last alone, whatever the
        // options.
        if let Some(scene) = self.engine.as_deref().and_then(|e| e.scene_handle()) {
            for ship in self.runtimes.values().flat_map(|r| &r.ships) {
                if ship.player && !ships_on {
                    continue;
                }
                if ship.player
                    && let Some(s) = self.sound.script_sounds()
                {
                    for (&index, &(lp, rumble)) in &*self.engine_sources {
                        let Some(entry) = ship.equipment.summary.entries.get(index) else {
                            continue;
                        };
                        let at = scene.instance_position(entry.instance);
                        for key in [lp, rumble].into_iter().flatten() {
                            s.set_source_position(key, [at.x, at.y, at.z]);
                        }
                    }
                }
                let Some(instance) = ship.object.instance() else {
                    continue;
                };
                if ship.player {
                    scene.mixer_walk(Some(instance), dt);
                }
                scene.update_instance(Some(instance), 0);
            }
        }
        // `FObjectShip::Update`'s `Visuals.UpdateFlashLights(delta)` while
        // `Flag14` is set (a script's `running_lights`).
        if let Some(engine) = self.engine.as_deref_mut() {
            for runtime in self.runtimes.values_mut() {
                for ship in &mut runtime.ships {
                    if ships_on && ship.object.running_lights {
                        ship.equipment.update_flash_lights(engine, dt);
                    }
                }
            }
        }
        let Some(scene) = self.engine.as_deref().and_then(|e| e.scene_handle()) else {
            return;
        };
        // `FObjectProp::Update` of each: its flashlights, `MixerWalk` and
        // `UpdateInstance`.
        let runtime_props = self.runtimes.values_mut().flat_map(|r| r.props.iter_mut());
        let script_props = self
            .sequences
            .scripts_mut()
            .flat_map(|script| script.props.iter_mut());
        for prop in runtime_props.chain(script_props) {
            if let Some(engine) = self.engine.as_deref_mut() {
                prop.update_flash_lights(engine, dt);
            }
            if let Some(instance) = prop.instance() {
                scene.mixer_walk(Some(instance), dt);
                scene.update_instance(Some(instance), 2);
            }
        }
    }
    fn update_rooms(&mut self, db: &LocationDb, rooms: &dyn RoomSource, dt: f64) {
        self.begin_body_calls();
        let requested: Vec<u32> = self
            .runtimes
            .iter()
            .filter(|(_, r)| r.scene_flags[2])
            .map(|(room, _)| *room)
            .collect();
        for room in requested {
            let Some(mut runtime) = self.runtimes.remove(&room) else {
                continue;
            };
            if !runtime.scene_flags[0] {
                if let Some((character, behavior)) = RoomRuntime::find_start_script(db.room(room))
                    && let Some(data) = rooms.room_data(room)
                {
                    let snapshot = runtime.clone();
                    let mut host = RoomCameras {
                        skip_latch: self.skip_latch,
                        sound: &mut *self.sound,
                        cinema: self.cinema.as_deref_mut(),
                        effects: &mut self.effects,
                        sources: self.script_sources,
                        runtimes: self.runtimes,
                        entering: Some((room, &snapshot)),
                        pool: self.sequences.pool.clone(),
                        rtc_done: &mut self.rtc_done,
                        ui: self.ui.as_deref_mut(),
                        mission_responses: &mut self.mission_responses,
                        character_scripts: Vec::new(),
                    };
                    let entering = EnteringRoom {
                        room,
                        data,
                        runtime: &snapshot,
                    };
                    let mut cx = ScriptCx {
                        source: self.source,
                        module: self.scripts,
                        reports: self.reports,
                        host: &mut host,
                        game: self.game,
                        rooms: &entering,
                        engine: self
                            .engine
                            .as_deref_mut()
                            .map(|e| -> &mut dyn InstanceEngine { e }),
                        rand: Some(self.rand),
                        light_archs: self.light_archs.as_deref(),
                        lods: self.lods.as_ref(),
                    };
                    let _ = runtime.start_behavior_script(
                        character,
                        behavior.cast_unsigned(),
                        db.room(room),
                        None,
                        self.sequences,
                        &mut cx,
                    );
                    self.sequences.reap(cx.host);
                    self.obj_selects.push(character);
                    runtime.scene_flags[3] = true;
                }
                runtime.scene_flags[0] = true;
            }
            runtime.scene_flags[2] = false;
            self.runtimes.insert(room, runtime);
        }
        // The room objects that update themselves (`+0x04` clear): the
        // characters a script let go.
        let options_on = self.ui.as_deref_mut().is_none_or(|ui| {
            ui.services.game_option(GAME_OPT_OBJECTS) != 0
                && ui.services.game_option(GAME_OPT_CHARACTERS) != 0
        });
        let characters = self_updating(
            self.runtimes
                .values()
                .flat_map(|r| r.character_objects.iter().flatten().cloned())
                .chain(self.walk_avatar().map(|(_, c)| c)),
        );
        if !characters.is_empty() {
            let mut host = RoomCameras {
                skip_latch: self.skip_latch,
                sound: &mut *self.sound,
                cinema: self.cinema.as_deref_mut(),
                effects: &mut self.effects,
                sources: self.script_sources,
                runtimes: self.runtimes,
                entering: None,
                pool: self.sequences.pool.clone(),
                rtc_done: &mut self.rtc_done,
                ui: self.ui.as_deref_mut(),
                mission_responses: &mut self.mission_responses,
                character_scripts: Vec::new(),
            };
            let mut cx = ScriptCx {
                source: self.source,
                module: self.scripts,
                reports: self.reports,
                host: &mut host,
                game: self.game,
                rooms: &HostRooms {
                    rooms,
                    runtimes: self.runtimes,
                },
                engine: self
                    .engine
                    .as_deref_mut()
                    .map(|e| -> &mut dyn InstanceEngine { e }),
                rand: Some(self.rand),
                light_archs: self.light_archs.as_deref(),
                lods: self.lods.as_ref(),
            };
            for character in &characters {
                let made = self.sequences.spawns_made();
                update_character(character, options_on, self.sequences, &mut cx);
                // Then its body walked by the frame's time, in order with
                // what the restarted script asked of it.
                if options_on && let Some(body) = character.borrow().lod.body {
                    self.sequences.bodies.advance(body, dt as f32, None);
                }
                // `OracleOnScriptSpawn` at its turn: the spawn of the own
                // script `RestartOwnScript` made, or of a kept one it
                // plays for the first time (mp1 f2977's extra; a
                // `RestartCurrent` spawns nothing).
                let notes = self.sequences.take_spawns_since(made);
                if let Some((lines, frame)) = self.layout.as_mut() {
                    for note in &notes {
                        lines.extend(spawn_note_lines(*frame, note));
                    }
                }
            }
            for r in std::mem::take(&mut host.character_scripts) {
                if let Some(runtime) = self.runtimes.get_mut(&r) {
                    runtime.scene_flags[2] = true;
                }
            }
        }
        // `Update`'s tail, character by character: over a 3D window the
        // arrow and no hover; a hovered character with a name shows it.
        if options_on && let Some(ui) = self.ui.as_deref_mut() {
            for character in &characters {
                super::character_object::update_hover(character, ui);
            }
        }
        self.apply_camera_writes();
        self.apply_sound_commands();
        self.apply_room_changes();
    }
}

/// The bar's calls on the current room's runtime and data
/// ([`NavBarCalls`]): the camera moves on the runtime, the room
/// notifications and the scripts kept for after the bar's step, the dealer
/// opened in the interface the bar is lent with.
struct NavCalls<'b> {
    runtime: Option<&'b mut RoomRuntime>,
    /// The room's script behaviours
    /// (`GetClientLocationRoomScriptBehaviors`).
    behaviors:
        Option<&'b crate::receiver::location::MirrorBucket<game_sim::ai::script::ScriptBehavior>>,
    /// The room's cameras (`RoomData::cameras`).
    cameras: &'b [RoomCamera],
    dealer_input: Option<&'b InventoryInput>,
    /// `CheckLaunchEquipment`'s finds.
    launch_equipment: LaunchEquipment,
    /// `GetPlayerShipArchetypeId`.
    player_ship_archetype: u32,
    /// The launch the bar asked for.
    launch: bool,
    /// `NnVoiceEnqueue`'s lines, in order.
    voices: Vec<u32>,
    /// `RoomControlNotifyControllers`' values, in order.
    notify: Vec<i32>,
    /// The sequences the bar's step started, in order, played after it.
    starts: Vec<NavStart>,
    /// The visit marks of the bar's step, in order.
    visits: Vec<super::location_controller::VisitMark>,
    /// The room's setpoints (`RoomData::setpoints`).
    setpoints: &'b [super::room_data::Setpoint],
    /// `GetFadeDuration`.
    fade_duration: f32,
    /// The bar's `SetFadeTarget` calls, in order, made after its step.
    fades: Vec<(f32, f32)>,
    /// The body calls, which `PlacePlayerAtSetpoint` makes.
    bodies: super::body_calls::SharedBodies,
    /// A walking player a character's click let go: its idle script is
    /// still to come back.
    released: Option<super::walk_mode::WalkPlayer>,
}

/// A sequence a NavBar step started (D1721).
enum NavStart {
    /// `StartScript`'s script: the name, fade and letterbox.
    Script {
        name: Vec<u8>,
        fade: bool,
        letterbox: bool,
    },
    /// A clicked character's `StartCharacterBehaviorScript`: the
    /// character's room and key, the behaviour, and the role its stop
    /// opens the dealer of.
    Behavior {
        room: u32,
        character: u32,
        behavior: u32,
        role: i32,
    },
    /// The character's `GFObjSelect(key)`, sent after the step.
    Select(u32),
}

impl NavBarCalls for NavCalls<'_> {
    fn before_interaction(&mut self, ui: &mut Ui) {
        let Some(walk) = self.bodies.walk() else {
            return;
        };
        let player = walk.borrow_mut().take_player(ui);
        if let Some(player) = player {
            super::walk_mode::restore_player(&self.bodies, &player);
            if let Some(r) = self.runtime.as_deref_mut() {
                super::walk_mode::restore_camera(&mut r.camera, &player.camera);
            }
            self.released = Some(player);
        }
    }
    /// `FindBehaviorNode`: the room's behaviour with the id.
    fn behavior_kind(&mut self, behavior: u32) -> Option<(bool, u32)> {
        let b = self
            .behaviors?
            .values()
            .find(|b| b.behavior_id.cast_unsigned() == behavior)?;
        Some((b.flag_0a, b.field_220))
    }
    fn camera_moving(&self) -> bool {
        self.runtime.as_ref().is_some_and(|r| r.camera_move.moving)
    }
    fn set_camera_skippable(&mut self, on: bool) {
        if let Some(r) = self.runtime.as_deref_mut() {
            r.camera_move.skippable = on;
        }
    }
    fn stop_camera_move(&mut self) {
        if let Some(r) = self.runtime.as_deref_mut() {
            r.camera_move.stop();
        }
    }
    fn fade_duration(&self) -> f32 {
        self.fade_duration
    }
    fn set_fade_target(&mut self, target: f32, speed: f32) {
        self.fades.push((target, speed));
    }
    fn snap_camera(&mut self, name: &[u8]) -> bool {
        let Some(r) = self.runtime.as_deref_mut() else {
            return false;
        };
        r.camera_move.snap(&mut r.camera, self.cameras, name)
    }
    /// The setpoint's frame to the player character's body
    /// (`IDeformable::SetPosePos`, `SetPoseOri`) and its height
    /// (`SetFloat1C`).
    fn place_player_at_setpoint(&mut self, name: &[u8]) {
        let Some(setpoint) = self.setpoints.iter().find(|p| {
            p.name.as_deref().is_some_and(|n| {
                neuron_core::hash::eq_ignore_case(neuron_core::hash::c_str(n), name)
            })
        }) else {
            return;
        };
        let Some(player) = self.runtime.as_deref().and_then(|r| {
            r.find_character(
                CharacterFind::Player,
                &mut game_sim::data::Reports::default(),
            )
        }) else {
            return;
        };
        self.bodies.place_at(&player, &setpoint.frame);
    }
    fn track_camera(&mut self, name: &[u8]) -> bool {
        let Some(r) = self.runtime.as_deref_mut() else {
            return false;
        };
        let move_: &mut CameraMove = &mut r.camera_move;
        move_.track(
            &r.camera,
            self.cameras,
            name,
            Some(CameraDone::NavBarScriptDone),
        )
    }
    fn track_script_camera(&mut self) -> bool {
        let Some(r) = self.runtime.as_deref_mut() else {
            return false;
        };
        r.camera_move.track_script(
            &r.camera,
            self.cameras,
            false,
            Some(CameraDone::NavBarScriptDone),
            true,
        )
    }
    fn play_script(&mut self, name: &[u8], fade: bool, letterbox: bool) {
        self.starts.push(NavStart::Script {
            name: name.to_vec(),
            fade,
            letterbox,
        });
    }
    /// A value of -1 tells no button (`C == -1` returns).
    fn notify_room_buttons(&mut self, value: i32) {
        if value != -1 {
            self.notify.push(value);
        }
    }
    fn find_character_by_role(&self, role: i32) -> Option<SharedCharacter> {
        self.runtime.as_ref().and_then(|r| {
            r.character_objects
                .iter()
                .flatten()
                .find(|c| c.borrow().role == role)
                .cloned()
        })
    }
    fn start_character_behavior(&mut self, character: &SharedCharacter, behavior: u32) {
        let c = character.borrow();
        self.starts.push(NavStart::Behavior {
            room: c.room,
            character: c.props.key,
            behavior,
            role: c.role,
        });
    }
    fn select_object(&mut self, key: u32) {
        self.starts.push(NavStart::Select(key));
    }
    fn mark_base_visit(&mut self, flag: u8) {
        self.visits
            .push(super::location_controller::VisitMark::Base(flag));
    }
    fn mark_faction_met(&mut self, faction: u32) {
        self.visits
            .push(super::location_controller::VisitMark::Faction(faction));
    }
    /// `NnInventoryOpenDealer` under the NeuroNet bar's inventory button
    /// (`NnMainButtonGetPanelButton(0x66)`); the bar opens the panel when
    /// the inventory's posted 0x66 reaches it.
    /// `CheckLaunchEquipment` and the player's ship archetype: with both,
    /// the launch is asked for. The first missing item (engine, power
    /// plant, scanner) is voiced (`NnVoiceEnqueue`, its
    /// `must_have_mounted_*_to_launch` line) and its rollover shown for 8
    /// seconds (`NnRolloverShowIdsGlobal`, 0x49d to 0x49f), and nothing
    /// launches.
    fn launch(&mut self, ui: &mut Ui) {
        let e = self.launch_equipment;
        let missing: Option<(&[u8], i32)> = if !e.engine {
            Some((b"must_have_mounted_engine_to_launch", 0x49d))
        } else if !e.power {
            Some((b"must_have_mounted_power_plant_to_launch", 0x49e))
        } else if !e.scanner {
            Some((b"must_have_mounted_scanner_to_launch", 0x49f))
        } else {
            None
        };
        if let Some((voice, ids)) = missing {
            self.voices.push(neuron_core::id::create_id(voice));
            ui.rollover_show_ids(ids, 8.0, None);
            return;
        }
        if self.player_ship_archetype == 0 {
            return;
        }
        self.launch = true;
    }
    fn open_dealer(&mut self, ui: &mut Ui, trade_mode: i32) {
        let Some(button) = ui.find_by_name(b"NNInventoryButton") else {
            return;
        };
        let input = self.dealer_input.cloned().unwrap_or_default();
        let _ = inventory::open_dealer(ui, button, trade_mode, 0, &input);
    }
}

impl ClientLocationHost<'_> {
    /// The scene scripts' scene objects answer their reverb through the
    /// engine's sound manager (`NeuronRuntime::Sound`), none without one.
    pub fn bind_reverb(&mut self) {
        let reverb = self.engine.as_deref().and_then(|e| e.scene_reverb());
        self.sequences.pool.borrow_mut().reverb = reverb;
    }
}

impl ClientLocationHost<'_> {
    /// `SelectRoomButton`'s `Rebuild` and `Refresh` of the bar
    /// ([`NavBar::rebuild_due`]) with the location's inputs, as its entry
    /// gives them.
    fn rebuild_nav_bar(&mut self, room: u32, rooms: &dyn RoomSource, db: &LocationDb) {
        let Some(ui) = self.ui.as_deref_mut() else {
            return;
        };
        let Some(bar) = ui.find_by_name(nav_bar::NAME) else {
            return;
        };
        let Some((due, needs_repair)) = ui
            .widget_mut::<NavBar>(bar)
            .map(|n| (std::mem::take(&mut n.rebuild_due), n.needs_repair))
        else {
            return;
        };
        if !due {
            return;
        }
        let (Some(game), Some(data), Some(runtime)) =
            (self.game, rooms.room_data(room), self.runtimes.get(&room))
        else {
            return;
        };
        let base = runtime.base;
        let nickname = room_nickname(game, base, room);
        let inputs = nav_bar::LocationInputs {
            room: data,
            nickname: &nickname,
            base,
            location: room,
            news: db.base(base).map_or(0, |b| b.news.len()),
            player_ship: self.player_ship_archetype != 0,
            needs_repair,
        };
        nav_bar::rebuild(ui, bar, &inputs);
    }

    /// The rooms' `Event::Handler` face for `USER_CANCEL`: the last made
    /// runtime's on top, or gone with the last of them.
    fn room_camera_event(&mut self, on: bool) {
        use crate::hud_events::{EVENT_CANCEL, Handler};
        let Some(events) = self.events else { return };
        let mut events = events.borrow_mut();
        events.unregister_handler_event(Handler::RoomCamera, EVENT_CANCEL);
        if on {
            events.register_handler(Handler::RoomCamera, EVENT_CANCEL);
        }
    }

    /// `G_bNnKeepPanelOpen` as the room camera moves last wrote it (the
    /// rooms in order, the last write kept), handed to the NeuroNet panel
    /// (`NN_MainButton`'s `keep_panel_open`). Nothing without a write.
    fn hand_panel_hold(&mut self) {
        let mut hold = None;
        for runtime in self.runtimes.values_mut() {
            if let Some(h) = runtime.camera_move.take_panel_hold() {
                hold = Some(h);
            }
        }
        let (Some(hold), Some(ui)) = (hold, self.ui.as_deref_mut()) else {
            return;
        };
        let Some(panel) = ui.find_by_name(crate::neuronet::main_button::CLASS) else {
            return;
        };
        ui.with_widget(panel, (), |w, _| {
            if let Some(bar) = w
                .as_any_mut()
                .downcast_mut::<crate::neuronet::main_button::NnMainButton>()
            {
                bar.keep_panel_open = hold;
            }
        });
    }

    /// `NavBar::StartScript`'s sequence on `room`: the script `name` at
    /// the identity frame, bind mode 0, the letterbox and fade flags,
    /// spatial on, no camera restore, priority 1 and `NavBar::ScriptDone`
    /// at its stop; then played. What the start did to the room camera,
    /// the sounds and the deformables applied after it, as after a step.
    fn play_nav_script(
        &mut self,
        room: u32,
        name: &[u8],
        fade: bool,
        letterbox: bool,
        rooms: &dyn RoomSource,
    ) {
        self.begin_body_calls();
        let mut host = RoomCameras {
            skip_latch: self.skip_latch,
            sound: &mut *self.sound,
            cinema: self.cinema.as_deref_mut(),
            effects: &mut self.effects,
            sources: self.script_sources,
            runtimes: self.runtimes,
            entering: None,
            pool: self.sequences.pool.clone(),
            rtc_done: &mut self.rtc_done,
            ui: self.ui.as_deref_mut(),
            mission_responses: &mut self.mission_responses,
            character_scripts: Vec::new(),
        };
        let mut cx = ScriptCx {
            source: self.source,
            module: self.scripts,
            reports: self.reports,
            host: &mut host,
            game: self.game,
            rooms: &HostRooms {
                rooms,
                runtimes: self.runtimes,
            },
            engine: self
                .engine
                .as_deref_mut()
                .map(|e| -> &mut dyn InstanceEngine { e }),
            rand: Some(self.rand),
            light_archs: self.light_archs.as_deref(),
            lods: self.lods.as_ref(),
        };
        let id = self.sequences.create_sequence(Some(room), false);
        if let Some(s) = self.sequences.sequence_mut(id) {
            s.add_script(name, 0, Frame::IDENTITY, None, &mut cx);
            s.bind_mode = 0;
            s.letterbox = letterbox;
            s.fade = fade;
            s.apply_spatial = true;
            s.restore_camera = false;
            s.priority = 1;
            s.callback = Some(CameraDone::NavBarScriptDone);
            s.play(&mut cx);
        }
        // A take-over of the play destroyed the taken characters' own
        // scripts inside the take, before the script's first writes.
        self.sequences.reap(cx.host);
        for r in std::mem::take(&mut host.character_scripts) {
            if let Some(runtime) = self.runtimes.get_mut(&r) {
                runtime.scene_flags[2] = true;
            }
        }
        self.apply_camera_writes();
        self.apply_sound_commands();
        self.apply_room_changes();
    }

    /// `FObjectShip::PlayLaunchScript` on `room`: a sequence with the
    /// ship's launching script at the identity frame, bind mode 0, the
    /// letterbox and fade, spatial on, no camera restore, priority 1,
    /// `+0x16` set, and `OnScriptStopped` (script state 1) at its stop;
    /// then what the start did applied, as after [`Self::play_nav_script`].
    fn play_launch_script(&mut self, room: u32, name: &[u8], rooms: &dyn RoomSource) {
        self.begin_body_calls();
        let mut host = RoomCameras {
            skip_latch: self.skip_latch,
            sound: &mut *self.sound,
            cinema: self.cinema.as_deref_mut(),
            effects: &mut self.effects,
            sources: self.script_sources,
            runtimes: self.runtimes,
            entering: None,
            pool: self.sequences.pool.clone(),
            rtc_done: &mut self.rtc_done,
            ui: self.ui.as_deref_mut(),
            mission_responses: &mut self.mission_responses,
            character_scripts: Vec::new(),
        };
        let mut cx = ScriptCx {
            source: self.source,
            module: self.scripts,
            reports: self.reports,
            host: &mut host,
            game: self.game,
            rooms: &HostRooms {
                rooms,
                runtimes: self.runtimes,
            },
            engine: self
                .engine
                .as_deref_mut()
                .map(|e| -> &mut dyn InstanceEngine { e }),
            rand: Some(self.rand),
            light_archs: self.light_archs.as_deref(),
            lods: self.lods.as_ref(),
        };
        let id = self.sequences.create_sequence(Some(room), false);
        if let Some(s) = self.sequences.sequence_mut(id) {
            s.add_script(name, 0, Frame::IDENTITY, None, &mut cx);
            s.bind_mode = 0;
            s.letterbox = true;
            s.fade = true;
            s.apply_spatial = true;
            s.restore_camera = false;
            s.priority = 1;
            s.field_16 = true;
            s.callback = Some(CameraDone::LaunchScriptStopped);
            s.play(&mut cx);
        }
        // As after the navigation bar's play: the taken player's own
        // script destroyed in the take (PT6b, f10312's launch).
        self.sequences.reap(cx.host);
        for r in std::mem::take(&mut host.character_scripts) {
            if let Some(runtime) = self.runtimes.get_mut(&r) {
                runtime.scene_flags[2] = true;
            }
        }
        self.apply_camera_writes();
        self.apply_sound_commands();
        self.apply_room_changes();
    }

    /// A clicked character's `StartCharacterBehaviorScript` on its room
    /// `room` ([`RoomRuntime::start_behavior_script`] with `callback` at
    /// its stop); then, as after [`Self::play_nav_script`], what the start
    /// did to the room camera, the sounds and the deformables applied.
    fn play_behavior_script(
        &mut self,
        room: u32,
        character: u32,
        behavior: u32,
        callback: CameraDone,
        db: &LocationDb,
        rooms: &dyn RoomSource,
    ) {
        self.begin_body_calls();
        // The start only reads the runtime (its characters are shared),
        // so a copy of it runs it while the scripts reach the rooms.
        let Some(runtime) = self.runtimes.get(&room).cloned() else {
            return;
        };
        let mut host = RoomCameras {
            skip_latch: self.skip_latch,
            sound: &mut *self.sound,
            cinema: self.cinema.as_deref_mut(),
            effects: &mut self.effects,
            sources: self.script_sources,
            runtimes: self.runtimes,
            entering: None,
            pool: self.sequences.pool.clone(),
            rtc_done: &mut self.rtc_done,
            ui: self.ui.as_deref_mut(),
            mission_responses: &mut self.mission_responses,
            character_scripts: Vec::new(),
        };
        let mut cx = ScriptCx {
            source: self.source,
            module: self.scripts,
            reports: self.reports,
            host: &mut host,
            game: self.game,
            rooms: &HostRooms {
                rooms,
                runtimes: self.runtimes,
            },
            engine: self
                .engine
                .as_deref_mut()
                .map(|e| -> &mut dyn InstanceEngine { e }),
            rand: Some(self.rand),
            light_archs: self.light_archs.as_deref(),
            lods: self.lods.as_ref(),
        };
        let _ = runtime.start_behavior_script(
            character,
            behavior,
            db.room(room),
            Some(callback),
            self.sequences,
            &mut cx,
        );
        self.sequences.reap(cx.host);
        for r in std::mem::take(&mut host.character_scripts) {
            if let Some(runtime) = self.runtimes.get_mut(&r) {
                runtime.scene_flags[2] = true;
            }
        }
        self.apply_camera_writes();
        self.apply_sound_commands();
        self.apply_room_changes();
    }
}

/// A script sound's archetype as the sound calls take it.
/// `FObjectShipEngineFx::Update(dt)`'s placing: the effect's frame the
/// hardpoint's instance transform times its local frame (`MulTransform`),
/// through slot 0, then composed and updated by `dt`.
fn flame_tick(
    engine: &mut (dyn InstanceEngine + '_),
    flame: &room_runtime::EngineFlame,
    dt: f32,
) -> super::scene_components::PsysCommand {
    let world = engine.instance_transform(flame.instance);
    super::scene_components::PsysCommand::FlameTick {
        serial: flame.serial,
        xform: neuron_core::math::mul_transform(&world, &flame.local).to_words(),
        dt,
    }
}

fn arch_parts(arch: ScriptArch) -> (Option<u32>, Option<(u32, u32)>) {
    match arch {
        ScriptArch::Sound(id) => (Some(id), None),
        ScriptArch::Voice(p, m) => (None, Some((p, m))),
    }
}

/// `kGameOptObjectsGroup` and `kGameOptCharacters`.
const GAME_OPT_OBJECTS: u32 = 0x1b;
const GAME_OPT_CHARACTERS: u32 = 0x1c;

/// The room's nickname from the base list (`RoomData::Nickname`), empty
/// for none.
fn room_nickname(game: &GameData, base: u32, room: u32) -> Vec<u8> {
    game.bases
        .base(base)
        .and_then(|b| b.rooms.iter().flatten().find(|r| r.room_id == room))
        .map(|r| r.nickname.clone())
        .unwrap_or_default()
}

/// `RoomControlDraw`'s layer walk over `objects`, each with its layer byte
/// and its place in `G_RoomObjects` (the order it was made in, across
/// props, ships, script props and characters): the layers in signed order
/// (the `std::set<signed char>`), so a background layer (128 to 255) comes
/// before layer 0, and each layer's objects in the list's order. The
/// engine draws the room's props in the same order.
fn layer_walk<T>(mut objects: Vec<(u8, u64, T)>) -> impl Iterator<Item = T> {
    objects.sort_by_key(|&(layer, order, _)| (layer.cast_signed(), order));
    objects.into_iter().map(|(_, _, object)| object)
}

/// `OracleOnScriptSpawn`'s records of the sequence `id`'s current script,
/// if its spawn is still to be written; the other spawns stay for
/// `ClientLocationHost::write_spawns`.
fn write_spawn_of(
    sequences: &mut ScriptManager,
    layout: &mut Option<(&mut Vec<String>, u32)>,
    id: super::script_sequence::SequenceId,
) {
    let file = sequences
        .sequence(id)
        .and_then(|s| s.current_entry())
        .and_then(|e| e.script.as_ref())
        .and_then(|g| g.script_file.clone());
    let Some(note) = sequences.take_spawn_of(file.as_deref()) else {
        return;
    };
    if let Some((lines, frame)) = layout.as_mut() {
        lines.extend(spawn_note_lines(*frame, &note));
    }
}

/// The characters that update themselves (`+0x04` clear) in
/// `G_RoomObjects`' order, the order they were made in and not that of
/// their rooms' slots: two let go in one frame restart their own scripts in
/// it, and those draw from the shared `rand`.
fn self_updating(characters: impl Iterator<Item = SharedCharacter>) -> Vec<SharedCharacter> {
    let mut characters: Vec<_> = characters.filter(|c| !c.borrow().no_update).collect();
    characters.sort_by_key(|c| c.borrow().order);
    characters
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The player's character, made after an extra but in a slot before it,
    /// restarts its fidget after the extra does.
    #[test]
    fn characters_update_in_the_order_they_were_made() {
        use crate::base::character_object::test_character;
        let extra = test_character(1, 6, 0, 0, u32::MAX);
        let player = test_character(1, 7, 0, 0, u32::MAX);
        let held = test_character(1, 8, 0, 0, u32::MAX);
        for (c, no_update) in [(&extra, false), (&player, false), (&held, true)] {
            c.borrow_mut().no_update = no_update;
        }
        let slots = [player, held, extra];
        let keys: Vec<_> = self_updating(slots.into_iter())
            .iter()
            .map(|c| c.borrow().props.key)
            .collect();
        assert_eq!(keys, [6, 7]);
    }

    /// `RoomControlDraw` walks the signed layers in order and each layer's
    /// objects in `G_RoomObjects`' order across the kinds: e1's room at
    /// f30 lights its layers 156, 176 and 236 (−100, −80, −20) before its
    /// layer-0 objects; ng1 f2518's characters, made before the layer's
    /// later props, light before them, and la1 f221's script prop before
    /// the room's props made after it (run 50193273303).
    #[test]
    fn the_room_pass_walks_the_signed_layers_in_order() {
        let objects = vec![
            (0, 4, "prop a"),
            (0, 6, "prop b"),
            (236, 2, "far"),
            (156, 0, "sky"),
            (2, 3, "front"),
            (176, 1, "back"),
            (0, 5, "character"),
            (0, 7, "script prop"),
        ];
        assert_eq!(
            layer_walk(objects).collect::<Vec<_>>(),
            [
                "sky",
                "back",
                "far",
                "prop a",
                "character",
                "prop b",
                "script prop",
                "front"
            ]
        );
    }

    /// `CheckLaunchEquipment`'s refusal: the first missing item in the
    /// order engine, power plant, scanner is voiced (its
    /// `must_have_mounted_*_to_launch` line) and nothing launches; with all
    /// three and a ship the launch is asked for, voicing nothing.
    #[test]
    fn a_refused_launch_voices_the_first_missing_item() {
        use neuron_client::ui::widescreen::Surface;
        let mut ui = Ui::new(Surface::new(1024, 768));
        let calls = |equipment: LaunchEquipment| NavCalls {
            runtime: None,
            behaviors: None,
            cameras: &[],
            dealer_input: None,
            launch_equipment: equipment,
            player_ship_archetype: 7,
            launch: false,
            voices: Vec::new(),
            notify: Vec::new(),
            starts: Vec::new(),
            visits: Vec::new(),
            setpoints: &[],
            fade_duration: 0.0,
            fades: Vec::new(),
            released: None,
            bodies: crate::base::body_calls::SharedBodies::default(),
        };
        for (equipment, line) in [
            (
                LaunchEquipment {
                    engine: false,
                    power: false,
                    scanner: false,
                },
                &b"must_have_mounted_engine_to_launch"[..],
            ),
            (
                LaunchEquipment {
                    engine: true,
                    power: false,
                    scanner: false,
                },
                b"must_have_mounted_power_plant_to_launch",
            ),
            (
                LaunchEquipment {
                    engine: true,
                    power: true,
                    scanner: false,
                },
                b"must_have_mounted_scanner_to_launch",
            ),
        ] {
            let mut c = calls(equipment);
            c.launch(&mut ui);
            assert!(!c.launch);
            assert_eq!(c.voices, [neuron_core::id::create_id(line)]);
        }
        let mut c = calls(LaunchEquipment {
            engine: true,
            power: true,
            scanner: true,
        });
        c.launch(&mut ui);
        assert!(c.launch && c.voices.is_empty());
    }

    /// `CheckLaunchEquipment`'s finds: only equipped items count, by their
    /// archetype's class (power 0xb, engine 0xc, scanner 0x14).
    #[test]
    fn the_launch_needs_an_equipped_engine_power_plant_and_scanner() {
        use game_sim::protocol::records::EquipRecord;
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../outdir");
        let Some(config) = game_sim::data::config::DataConfig::read(
            &neuron_core::vfs::Host::new(&root),
            b"OutpostFrontier.ini",
        ) else {
            println!("notice: outdir/ has no data; nothing was checked");
            return;
        };
        let mut data = GameData::new();
        data.load(
            &neuron_core::vfs::Host::new(root.join("data")),
            &config,
            None,
        );
        let of_class = |class: u32| {
            data.archetypes
                .equipment
                .iter()
                .find(|(_, e)| e.class() == class)
                .map(|(&id, _)| id)
                .expect("an archetype of the class")
        };
        let item = |arch_id: u32, equipped: u8| EquipRecord {
            count: 1,
            health: 1.0,
            arch_id,
            id: 0,
            equipped,
            field_0f: 0,
            hardpoint: Vec::new(),
        };
        let all = [
            item(of_class(0xC), 1),
            item(of_class(0xB), 1),
            item(of_class(0x14), 1),
        ];
        assert_eq!(
            LaunchEquipment::of(&all, &data),
            LaunchEquipment {
                engine: true,
                power: true,
                scanner: true
            }
        );
        let mut cargo = all.clone();
        cargo[2].equipped = 0;
        assert!(
            !LaunchEquipment::of(&cargo, &data).scanner,
            "a scanner in the hold"
        );
    }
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
        host.room_entered(70, None, &LocationDb::default());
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

    /// `NavBarDestroy` deletes the bar and what hangs on it; the next base
    /// makes its own (PT160).
    #[test]
    fn the_nav_bar_is_deleted_with_the_base() {
        use neuron_client::ui::tree::Payload;
        use neuron_client::ui::widescreen::Surface;
        let source = Nothing;
        let mut parts = LocationParts::default();
        let mut sound = Silent::default();
        let mut ui = Ui::new(Surface::new(1024, 768));
        let before = ui.live_count();
        nav_bar::register(&mut ui.factory);
        let bar = ui.create_by_class(Some(nav_bar::NAME), b"NavBar", None, &mut Payload::None);
        let bar = bar.expect("the bar");
        let mut host = parts.host(&source, &mut sound, Some(&mut ui), None, true);
        host.nav_bar_destroy();
        assert!(!ui.contains(bar));
        assert_eq!(ui.live_count(), before);
    }

    #[test]
    fn the_room_camera_moves_hold_the_neuronet_panel_open() {
        use crate::neuronet::main_button::{CLASS, NnMainButton};
        use neuron_client::ui::tree::Payload;
        use neuron_client::ui::widescreen::Surface;
        let source = Nothing;
        let game = GameData::default();
        let mut parts = LocationParts::default();
        let mut sound = Silent::default();
        let mut ui = Ui::new(Surface::new(1024, 768));
        crate::neuronet::register(&mut ui.factory);
        let panel = ui
            .create_by_class(Some(CLASS), CLASS, None, &mut Payload::None)
            .expect("the NeuroNet bar");
        let held = |ui: &Ui| ui.widget::<NnMainButton>(panel).map(|b| b.keep_panel_open);
        let mut host = parts.host(&source, &mut sound, Some(&mut ui), None, true);
        host.game = Some(&game);
        host.create_room_runtime(5, 1, &RoomData::default(), None);
        host.runtimes.get_mut(&5).unwrap().camera_move.panel_hold = Some(true);
        host.hand_panel_hold();
        assert_eq!(held(host.ui.as_deref().unwrap()), Some(true));
        // No write since: the panel keeps what it was given.
        host.hand_panel_hold();
        assert_eq!(held(host.ui.as_deref().unwrap()), Some(true));
        host.runtimes.get_mut(&5).unwrap().camera_move.stop();
        let _ = host.update_camera_moves(0.1);
        assert_eq!(held(host.ui.as_deref().unwrap()), Some(false));
    }

    #[test]
    fn a_new_room_fades_in_and_gives_the_cursor_back() {
        use neuron_client::ui::widescreen::Surface;
        let source = Nothing;
        let game = GameData::default();
        let mut parts = LocationParts::default();
        let mut sound = Silent::default();
        let mut ui = Ui::new(Surface::new(1024, 768));
        let mut cinema = Cinema::default();
        // A door's fade has ended in black with the cursor off.
        cinema.fade.set_immediate(1.0);
        ui.cursor_drawn = false;
        let mut host = parts.host(&source, &mut sound, Some(&mut ui), None, true);
        host.game = Some(&game);
        host.cinema = Some(&mut cinema);
        host.effects.cursor_draw = Some(false);
        host.effects.hotspot_lock = Some(true);
        host.create_room_runtime(5, 1, &RoomData::default(), None);
        assert_eq!(host.effects.cursor_draw, None);
        assert_eq!(host.effects.hotspot_lock, Some(false));
        assert!(host.effects.hold);
        assert!(host.ui.as_deref().is_some_and(|u| u.cursor_drawn));
        // A scene of the room takes the cursor away; it comes back once
        // the fade is clear.
        host.ui.as_deref_mut().unwrap().cursor_drawn = false;
        for _ in 0..40 {
            host.update_cinema(5, 1.0 / 30.0);
        }
        let fade = host.cinema.as_deref().unwrap().fade;
        assert_eq!((fade.level, fade.target), (0.0, 0.0));
        assert!(host.ui.as_deref().is_some_and(|u| u.cursor_drawn));
    }

    /// PT250: the news and the job board belong to the bar's buttons: left
    /// open, they close with the room; another room's end leaves them.
    #[test]
    fn a_rooms_end_closes_its_news_and_job_board() {
        use super::super::room_runtime::RoomButton;
        use crate::neuronet::{mission_vendor, news};
        use neuron_client::ui::tree::Payload;
        use neuron_client::ui::widescreen::Surface;
        let source = Nothing;
        let game = GameData::default();
        let mut parts = LocationParts::default();
        let mut sound = Silent::default();
        let mut ui = Ui::new(Surface::new(1024, 768));
        neuron_client::ui::controls::register(&mut ui.factory);
        crate::neuronet::register(&mut ui.factory);
        let windows = [news::CLASS, mission_vendor::CLASS];
        for class in windows {
            let made = ui.create_by_class(Some(class), class, None, &mut Payload::None);
            assert!(made.is_some());
        }
        let mut host = parts.host(&source, &mut sound, Some(&mut ui), None, true);
        host.game = Some(&game);
        for (room, behaviors) in [(5, [1, 6]), (6, [2, 3])] {
            host.create_room_runtime(room, 1, &RoomData::default(), None);
            host.runtimes.get_mut(&room).expect("the room").buttons = behaviors
                .map(|behavior| RoomButton {
                    behavior,
                    ..RoomButton::default()
                })
                .to_vec();
            host.destroy_room_runtime(room);
            let ui = host.ui.as_deref().expect("the interface");
            let left = windows.map(|class| ui.find_by_name(class).is_some());
            assert_eq!(left, [room == 5; 2]);
        }
    }

    #[test]
    fn the_rooms_flashlights_blink_with_the_effects_on() {
        use crate::flash_light::FlashLight;
        use neuron_client::ui::widescreen::Surface;
        use neuron_core::math::Vector;
        let source = Nothing;
        let game = GameData::default();
        let mut parts = LocationParts::default();
        let mut sound = Silent::default();
        let mut ui = Ui::new(Surface::new(1024, 768));
        let mut host = parts.host(&source, &mut sound, Some(&mut ui), None, true);
        host.game = Some(&game);
        host.create_room_runtime(5, 1, &RoomData::default(), None);
        let white = Vector::new(1.0, 1.0, 1.0);
        let light = FlashLight::new(white, Vector::ZERO, 1.0, 0.0, 0.5, 0.5, 2.0);
        host.runtimes.get_mut(&5).expect("the room").flashlights = vec![light];
        // `[EFFECTS]` and `FLASHLIGHTS` are on by default: the phase moves
        // and the glow follows the blink.
        host.update_flashlights(0.125);
        let mut expected = light;
        expected.update(0.125);
        assert_eq!(host.runtimes[&5].flashlights[0], expected);
        assert_eq!(expected.glow_color.x, 0.5);
    }

    /// `ApplyObjectLighting` with `LIGHTING` off: a lit object's
    /// `EngineLightApplyList` turns the `LIGHTING` state off under the white
    /// ambient, an unlit object's cleared list leaves the state alone; with
    /// the option on no object touches it.
    #[test]
    fn the_lighting_option_off_draws_lit_objects_unlit() {
        let source = Nothing;
        let game = GameData::default();
        let mut parts = LocationParts::default();
        let mut sound = Silent::default();
        let mut host = parts.host(&source, &mut sound, None, None, true);
        host.game = Some(&game);
        host.create_room_runtime(5, 1, &RoomData::default(), None);
        let runtime = &host.runtimes[&5];
        let apply = |lit: bool, lighting: bool| {
            let object = room_lights::LitObject {
                visible: true,
                lit,
                fog: false,
                light_group: 0,
                ambient_override: None,
            };
            room_lights::apply_object_lighting(runtime, &object, [0.0; 3], lighting, false).lighting
        };
        assert!(apply(true, false).unlit);
        assert!(!apply(false, false).unlit);
        assert!(!apply(true, true).unlit && !apply(false, true).unlit);
        assert_eq!(apply(true, false).ambient, apply(false, false).ambient);
        assert_ne!(apply(true, false).ambient, apply(true, true).ambient);
    }

    /// `FObjectShip::IsVisible` and `FDealerShipObject::IsVisible` answer
    /// false whatever `bVisible` holds, so the room's ambient never reaches
    /// a ship, not even one whose script sets the flag; its other flags
    /// follow the script (PT309).
    #[test]
    fn a_rooms_ship_takes_no_ambient_light() {
        use super::super::room_runtime::{RoomShip, load_ship_model};
        use super::super::scene_components::{RoomObjectChange, RoomObjectFlags, RoomObjectWrite};
        let source = Nothing;
        let game = GameData::default();
        let mut parts = LocationParts::default();
        let mut sound = Silent::default();
        let mut reports = Reports::default();
        let instance = InstanceId::from_index(7);
        let mut object = load_ship_model(0, b"X/Shipcentre/01", &game, None, &mut reports);
        object.loaded = Some(crate::engine_instance::LoadedInstance {
            instance: Some(instance),
            archetype: None,
            found: true,
            missing: false,
            materials: None,
        });
        let mut host = parts.host(&source, &mut sound, None, None, true);
        host.game = Some(&game);
        host.create_room_runtime(5, 1, &RoomData::default(), None);
        let runtime = host.runtimes.get_mut(&5).expect("the room");
        runtime.ships.push(RoomShip {
            pad: 0,
            player: true,
            archetype: 0,
            shadow_height: 0.0,
            frame: Frame::IDENTITY,
            loadout: Vec::new(),
            object,
            equipment: super::super::equip_visuals::EquipVisuals::default(),
            flames: Vec::new(),
        });
        // `st01_01_equip.ini`'s room: ambient 117, 155, 164.
        let room = [117.0f32, 155.0, 164.0].map(|c| c / 255.0);
        let ambient = |runtime: &RoomRuntime| {
            let ship = &runtime.ships[0].object;
            room_lights::object_ambient(&room_lights::prop_lit_object(ship), room)
        };
        assert_eq!(ambient(&host.runtimes[&5]), [0.0; 3]);
        host.sequences
            .room_props
            .borrow_mut()
            .writes
            .push(RoomObjectWrite {
                room: 5,
                instance,
                change: RoomObjectChange::Flags(RoomObjectFlags {
                    light_group: 2,
                    layer: 1,
                    render: 0,
                    visible: true,
                    lit: true,
                    fog: false,
                    running_lights: true,
                }),
            });
        host.apply_room_changes();
        let ship = &host.runtimes[&5].ships[0].object;
        assert_eq!((ship.light_group, ship.running_lights), (2, true));
        assert_eq!(ambient(&host.runtimes[&5]), [0.0; 3]);
    }

    /// `GfFogSetOn` asks the "fog" slider: the host answers it anew before
    /// each update of the scripts, so an option changed in a room counts at
    /// the next one.
    #[test]
    fn the_fog_slider_is_asked_before_each_script_update() {
        let source = Nothing;
        let mut game = GameData::default();
        game.rtc_slider.settings.insert(
            neuron_core::id::create_id(b"fog"),
            game_sim::data::rtc_slider::Setting {
                name_id: neuron_core::id::create_id(b"fog"),
                threshold: 0.5,
                compare_mode: 0,
            },
        );
        let mut parts = LocationParts::default();
        let mut sound = Silent::default();
        let mut host = parts.host(&source, &mut sound, None, None, true);
        host.game = Some(&game);
        host.create_room_runtime(5, 1, &RoomData::default(), None);
        assert!(!host.sequences.pool.borrow().fog.slider);
        game.rtc_slider.slider.set(1.0);
        host.ask_fog_slider();
        assert!(host.sequences.pool.borrow().fog.slider);
    }

    /// `FSceneScriptPlayerEnginePsys` on the Gf ship (the room's player
    /// ship, D1706): `Start` makes a flame on each `HpEngine0N` hardpoint
    /// up to the ship's nozzles, `SetSparam` reaches each, `StopEffect`
    /// stops their emitters and polls them each update, a second `Start`
    /// destroys the hardpoint's flame first, and the room's destruction
    /// releases them; the queue keeps the scripts' other commands in place.
    #[test]
    fn the_gf_ships_engine_flames_follow_the_scripts_commands() {
        use super::super::room_runtime::{RoomShip, load_prop};
        use super::super::scene_components::PsysCommand as P;
        use game_sim::object::bounds::HardpointEntry;
        use neuron_client::ui::widescreen::Surface;
        let source = Nothing;
        let game = GameData::default();
        let mut parts = LocationParts::default();
        let mut sound = Silent::default();
        let mut ui = Ui::new(Surface::new(1024, 768));
        let mut reports = Reports::default();
        let object = load_prop(
            b"",
            b"ship",
            1,
            &Frame::IDENTITY,
            0,
            &game,
            None,
            None,
            &mut reports,
        );
        let mut host = parts.host(&source, &mut sound, Some(&mut ui), None, true);
        host.game = Some(&game);
        host.engine_sounds = EngineSounds {
            engines: Vec::new(),
            nozzles: 2,
            flame: Some(77),
        };
        host.create_room_runtime(5, 1, &RoomData::default(), None);
        let mut equipment = super::super::equip_visuals::EquipVisuals::default();
        for name in [&b"HpMount"[..], b"HpEngine02", b"HpEngine03", b"HpEngine01"] {
            equipment.summary.entries.push(HardpointEntry {
                name: name.to_vec(),
                info: neuron_core::scene::hardpoint::HardpointData::default(),
                instance: None,
            });
        }
        host.runtimes
            .get_mut(&5)
            .expect("the room")
            .ships
            .push(RoomShip {
                pad: 0,
                player: true,
                archetype: 0,
                shadow_height: 0.0,
                frame: Frame::IDENTITY,
                loadout: Vec::new(),
                object,
                equipment,
                flames: Vec::new(),
            });
        let queue = host.sequences.psys.clone();
        queue.borrow_mut().extend([
            P::Start { serial: 900 },
            P::EngineStart,
            P::EngineSparam { value: 0.5 },
        ]);
        host.apply_sound_commands();
        let flames = host.runtimes[&5].ships[0].flames.clone();
        assert_eq!(
            flames.iter().map(|f| f.hardpoint).collect::<Vec<_>>(),
            [3, 1],
            "HpEngine01, then HpEngine02; the third is past the nozzles"
        );
        let (a, b) = (flames[0].serial, flames[1].serial);
        assert_eq!(
            *queue.borrow(),
            [
                P::Start { serial: 900 },
                P::Flame {
                    serial: a,
                    effect_id: 77
                },
                P::Flame {
                    serial: b,
                    effect_id: 77
                },
                P::Sparam {
                    serial: a,
                    value: 0.5
                },
                P::Sparam {
                    serial: b,
                    value: 0.5
                },
            ]
        );
        queue.borrow_mut().clear();
        queue.borrow_mut().push(P::EngineStop);
        host.apply_sound_commands();
        assert_eq!(
            *queue.borrow(),
            [
                P::Dispatch {
                    serial: a,
                    flags: 1
                },
                P::Dispatch {
                    serial: b,
                    flags: 1
                },
            ]
        );
        assert!(host.runtimes[&5].ships[0].flames.iter().all(|f| f.stopping));
        // A second start destroys each hardpoint's flame before its new one.
        queue.borrow_mut().clear();
        queue.borrow_mut().push(P::EngineStart);
        host.apply_sound_commands();
        let renewed = host.runtimes[&5].ships[0].flames.clone();
        assert_eq!(queue.borrow()[0], P::Release { serial: a });
        assert_eq!(queue.borrow()[2], P::Release { serial: b });
        assert!(renewed.iter().all(|f| !f.stopping && f.lifetime == -1.0));
        // `RoomControlDraw`'s effects pass: the flames by hardpoint, while
        // the ships' options are on, then the scripts' particle systems.
        assert_eq!(
            host.room_effects(5, true),
            [renewed[1].serial, renewed[0].serial]
        );
        assert!(host.room_effects(5, false).is_empty());
        assert!(host.room_effects(6, true).is_empty(), "another room");
        queue.borrow_mut().clear();
        host.destroy_room_runtime(5);
        let released: Vec<_> = queue
            .borrow()
            .iter()
            .filter(|c| matches!(c, P::Release { .. }))
            .cloned()
            .collect();
        assert_eq!(
            released,
            renewed
                .iter()
                .map(|f| P::Release { serial: f.serial })
                .collect::<Vec<_>>()
        );
    }
}
