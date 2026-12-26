//! The client's event receiver (`IClientImpl`, `client_iclient.cpp` and
//! `client_iclient_space.cpp`; work package P5.3, record 0009 point 4):
//! each message the server sends is one call of an `IClient` slot, handled
//! in delivery order. Where the C++ client's `+oracle` proxy logs the call
//! (`GetClientInterface`), the port's oracle mode logs it too
//! ([`crate::oracle::iclient`], the arguments through [`args`]).
//!
//! The slots so far are those of a single-player start-up and of a new
//! game up to entering space, as the C++ client's IClient logs of
//! `menu_walk.txt` and `single_player.txt` have them: `Startup` (slot 10),
//! `OnConnect` (11), `SendServerLoginResponse` (12),
//! `SendServerCharacterInfo` (13), `SendServerCharSelectVerified` (14),
//! `Shutdown` (15), the creates (46, 47), `SendServerLand` (59),
//! `SendServerLaunch` (60),
//! `SendServerRequestCreateShipResp` (61), `SendServerRequestSpaceScript`
//! (62), `SendServerSetReputation` (66), `SendServerSetMissionObjectives`
//! (72), `SendServerSetMissionObjectiveState` (73), `SendServerLoadHint` (81), the common blocks (1, 91, 92, 97, 98, 99),
//! `SendCommonSetTarget` (4),
//! the seven `MISCOBJUPDATE` slots (113 to 120), `SendServerSetMusic` (122)
//! and `SendServerPlaySoundEffect` (124), the story's `SendServerMissionSaveA`
//! (74, which asks the server for the save, `MissionSaveB`) and
//! `SendServerSetStoryCue` (90, a stub in the reference), the tractor and
//! item slots ([`tractor`]: 5, 64, 65), the trade lanes'
//! `SendCommonGoTradeLane` (6), `SendCommonStopTradeLane` (7) and
//! `SendServerActivateObject` (56) over [`crate::tradelane`],
//! `SendServerRequestReturned` (83), `SendServerFormationUpdate` (121), and the location controller's
//! `SETSTARTROOM` and `GF` slots (28 to 45), which also write into
//! [`location::LocationDb`].
//! A slot whose effect needs the session's world logs the call while there is
//! none, does what it can and counts the rest in
//! [`ClientReceiver::unported_effects`]. A message without a handler is counted
//! in [`ClientReceiver::unported`] and named on stderr the first time it
//! arrives: only `SendServerRepairObject` (84) has none, whose body is empty in
//! the reference.

mod args;
pub(crate) mod damage;
pub mod location;
pub mod own_objects;
pub mod player_equipment;
mod remote_equip;
pub(crate) use remote_equip::activate_thrusters;
pub mod tractor;

use std::collections::BTreeMap;

use game_sim::ai::behavior::{DirectiveOp, DockOp, FollowOp, GotoOp, LaneEvent};
use game_sim::ai::manager::PlayerInput;
use game_sim::object::World;
use game_sim::protocol::common::{
    ActivateCruise, ActivateEquip, ActivateThrusters, FireWeapon, GoTradeLane, JettisonCargo,
    PopUpDialog, RequestRankLevel, SetInterfaceState, SetMissionLog, SetTarget, SetVisitedState,
    SetWeaponGroup, StopTradeLane, UpdateObject,
};
use game_sim::protocol::fmtstr::FmtStr;
use game_sim::protocol::records::DamageList;
use game_sim::protocol::records::{CreateObject, EquipRecord};
use game_sim::protocol::to_client::{
    ActivateObject, AdjustAttitude, BurnFuse, CfgInterfaceNotification, CharSelectVerified,
    CharacterInfo, CharacterRecord, CreateCounter, CreateGuided, CreateLoot, CreateMine,
    DestroyObject, ExplodeAsteroidMine, FormationUpdate, Land, Launch, LoadHint, MarkObj,
    MiscObjUpdate, ObjectCargoUpdate, RemoteObjectCargoUpdate, ReplaceMissionObjective,
    RequestCreateShipResp, RequestReturned, RequestSpaceScript, SetAddItem, SetCamera,
    SetCollisionGroups, SetDirective, SetGroupFeelings, SetGuidedTarget, SetMissionMessage,
    SetMissionObjectiveState, SetMissionObjectives, SetMusic, SetRemoveItem, SetReputation,
    SystemSwitchIn, SystemSwitchOut,
};
use game_sim::protocol::to_server::MissionSaveB;
use game_sim::protocol::{ClientMessage, CommonMessage, ServerMessage, ToClient, ToServer};
use neuron_core::diag::{self, DumpFlags};
use neuron_core::net::transport::{ConnectionId, DisconnectReason, Transport, TransportEvent};

use crate::objects::{ClientObject, ClientObjectKind, ClientObjects};
use crate::oracle::iclient::IClientLog;
use crate::oracle::json::OracleJson;

/// `SetPlayerCreditsbaseline`'s UI sound slot (`PlayOrRewindUiSoundSlot(0x26)`),
/// played when the credits grow.
pub const CASH_SOUND_SLOT: u32 = 0x26;

/// `IClient` slot 0.
pub const SLOT_FIRE_WEAPON: i32 = 0;
/// `IClient` slot 1.
pub const SLOT_ACTIVATE_EQUIP: i32 = 1;
/// `IClient` slot 2.
pub const SLOT_ACTIVATE_CRUISE: i32 = 2;
/// `IClient` slot 3.
pub const SLOT_ACTIVATE_THRUSTERS: i32 = 3;
/// `IClient` slot 48, `SendServerCreateLoot`.
pub const SLOT_CREATE_LOOT: i32 = 48;
/// `IClient` slot 49.
pub const SLOT_CREATE_MINE: i32 = 49;
/// `IClient` slot 50.
pub const SLOT_CREATE_GUIDED: i32 = 50;
/// `IClient` slot 51.
pub const SLOT_CREATE_COUNTER: i32 = 51;
/// `IClient` slot 52.
pub const SLOT_EXPLODE_ASTEROID_MINE: i32 = 52;
/// `IClient` slot 53.
pub const SLOT_SET_GUIDED_TARGET: i32 = 53;
/// `IClient` slot 55.
pub const SLOT_DESTROY_OBJECT: i32 = 55;
/// `IClient` slot 57.
pub const SLOT_SYSTEM_SWITCH_OUT: i32 = 57;
/// `IClient` slot 58.
pub const SLOT_SYSTEM_SWITCH_IN: i32 = 58;
/// `IClient` slot 63.
pub const SLOT_DAMAGE_OBJECT: i32 = 63;
/// `IClient` slot 87.
pub const SLOT_BURN_FUSE: i32 = 87;
/// `IClient` slot 4.
pub const SLOT_SET_TARGET: i32 = 4;
/// `IClient` slot 10.
pub const SLOT_STARTUP: i32 = 10;
/// `IClient` slot 11.
pub const SLOT_ON_CONNECT: i32 = 11;
/// `IClient` slot 12.
pub const SLOT_LOGIN_RESPONSE: i32 = 12;
/// `IClient` slot 13.
pub const SLOT_CHARACTER_INFO: i32 = 13;
/// `IClient` slot 14.
pub const SLOT_CHAR_SELECT_VERIFIED: i32 = 14;
/// `IClient` slot 15.
pub const SLOT_SHUTDOWN: i32 = 15;
/// `IClient` slot 46.
pub const SLOT_CREATE_SOLAR: i32 = 46;
/// `IClient` slot 47.
pub const SLOT_CREATE_SHIP: i32 = 47;
/// `IClient` slot 60.
pub const SLOT_LAUNCH: i32 = 60;
/// `IClient` slot 61.
pub const SLOT_CREATE_SHIP_RESP: i32 = 61;
/// `IClient` slot 62.
pub const SLOT_REQUEST_SPACE_SCRIPT: i32 = 62;
/// `IClient` slot 66.
pub const SLOT_SET_REPUTATION: i32 = 66;
/// `IClient` slot 88.
pub const SLOT_SET_CAMERA: i32 = 88;
/// `IClient` slot 89.
pub const SLOT_REVERT_CAMERA: i32 = 89;
/// `IClient` slot 72.
pub const SLOT_SET_MISSION_OBJECTIVES: i32 = 72;
/// `IClient` slot 73.
pub const SLOT_SET_MISSION_OBJECTIVE_STATE: i32 = 73;
/// `IClient` slot 74.
pub const SLOT_MISSION_SAVE_A: i32 = 74;
/// `IClient` slot 81.
pub const SLOT_LOAD_HINT: i32 = 81;
/// `IClient` slot 83.
pub const SLOT_REQUEST_RETURNED: i32 = 83;
/// `IClient` slot 90.
pub const SLOT_SET_STORY_CUE: i32 = 90;
/// `IClient` slot 121.
pub const SLOT_FORMATION_UPDATE: i32 = 121;
/// `IClient` slot 91.
pub const SLOT_SET_WEAPON_GROUP: i32 = 91;
/// `SendServerSendComm`'s slot.
pub const SLOT_SEND_COMM: i32 = 68;
/// `IClient` slot 92.
pub const SLOT_SET_VISITED_STATE: i32 = 92;
/// `IClient` slot 97.
pub const SLOT_SET_MISSION_LOG: i32 = 97;
/// `SendCommonRequestBestPath`.
pub const SLOT_REQUEST_BEST_PATH: i32 = 93;
/// `SendCommonRequestPlayerStats`.
pub const SLOT_REQUEST_PLAYER_STATS: i32 = 94;
/// `SendCommonRequestGroupPositions`.
pub const SLOT_REQUEST_GROUP_POSITIONS: i32 = 96;
/// `IClient` slot 98.
pub const SLOT_SET_INTERFACE_STATE: i32 = 98;
/// `IClient` slot 99.
pub const SLOT_REQUEST_RANK_LEVEL: i32 = 99;
/// `IClient` slot 122.
pub const SLOT_SET_MUSIC: i32 = 122;
/// `IClient` slot 124.
pub const SLOT_PLAY_SOUND_EFFECT: i32 = 124;

/// What the receiver's slots write: `CLoginMgr`'s connection and response
/// state (`G_LoginMgr`) and the frame's connection flags.
#[derive(Clone, Debug, Default)]
pub struct LoginState {
    /// `GetPlayerConnectionId()`: the client id `OnConnect` gave.
    pub connection_id: u32,
    /// `bConnected`: the connect response arrived.
    pub connected: bool,
    /// `G_bServerConnected`.
    pub server_connected: bool,
    /// `G_bServerDisconnected`: the server dropped the client.
    pub server_disconnected: bool,
    /// `bLoginResponse`.
    pub login_response: bool,
    /// `LoginStatus`: the last login's status byte (3 logged in, 2 no
    /// such account).
    pub login_status: u8,
    /// `G_ChatServerMotd` and how often it was set.
    pub motd: Vec<u16>,
    pub motd_version: u32,
    /// `bCharacterInfoArrived`.
    pub character_info_arrived: bool,
    /// The characters the last `CHARACTERINFO` listed
    /// (`CharacterSelect_ReceiveCharacterInfo`'s copy).
    pub characters: Option<CharacterInfo>,
    /// `Field_0x21c`: the character selection was verified
    /// (`OnCharacterSelectResponse`).
    pub char_select_verified: bool,
    /// The verification's record (`NotifyCharacterSelectComplete`'s
    /// argument: the player's vibe and the server time).
    pub char_select: Option<CharSelectVerified>,
    /// The selected character's record (`ApplyCharacterSelectEquipFields`:
    /// the player globals it fills).
    pub selected: Option<CharacterRecord>,
}

/// A call the story star's data model takes (`crate::story_star_model`).
#[derive(Clone, Debug, PartialEq)]
pub enum StoryEvent {
    /// `SendServerSetMissionMessage` (slot 70): the text and its type.
    Message(game_sim::protocol::fmtstr::FmtStr, u32),
    /// `SendCommonSetMissionLog` (slot 97): the block.
    LoadHistory(Vec<u8>),
    /// `BestPathObjectivesChanged`'s one-shot requests (slot 72), in its
    /// records' order: `StoryStarReset` (bit 0x80),
    /// `StoryStarAddHistory(marker)` (0x20) and
    /// `StoryStarPushPending(marker)` (0x10).
    Reset,
    AddHistory(game_sim::protocol::fmtstr::FmtStr),
    PushPending(game_sim::protocol::fmtstr::FmtStr),
    /// `StoryStarSetRankUp` (slot 117, single player): the level the player
    /// has advanced to.
    RankUp(i32),
}

/// The player's counts slots 78 to 80 set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stat {
    Kills,
    MissionSuccesses,
    MissionFailures,
}

/// A call the server made on the system's music override
/// (`IClientImpl::SendServerSetMusic`, `SendServerCancelMusic`).
#[derive(Clone, Debug, PartialEq)]
pub enum MusicCommand {
    /// `StarSysSetMusicOverride` with the packet's tracks, fade and flag.
    Set(SetMusic),
    /// `StarSysClearMusicOverride`.
    Cancel,
}

/// The port-only `playership` oracle record's content
/// ([`crate::space_state::spawn_player_ship`]): the ship's id and
/// archetype, the world spawn's outcome, the items it was given, those
/// mounted on a hardpoint, and the lights seeded.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlayerShipNote {
    /// The ship's id.
    pub id: u32,
    /// Its archetype.
    pub archetype: u32,
    /// Whether the world had a session.
    pub world: bool,
    /// The spawn's error, or none when it spawned.
    pub error: Option<String>,
    /// The equipment items passed to the spawn.
    pub items: usize,
    /// The spawned ship's items connected to a hardpoint.
    pub mounted: usize,
    /// The lights seeded (`activate_lights`).
    pub lights: usize,
}

/// The player's state the space slots write (`player_spawn.cpp`'s globals,
/// the session flags and the blocks the server keeps for the client).
#[derive(Clone, Debug, Default)]
pub struct PlayerState {
    /// The group's mission and the member who took it (slot 114), and
    /// whether the server said so since the client last looked.
    pub group_mission: (u32, u32),
    pub group_mission_news: bool,
    /// The NeuroNet voice messages asked for since the client last took
    /// them (`NnVoiceEnqueue`'s message and flag, in order): slot 69's.
    pub nn_voice_requests: Vec<(u32, bool)>,
    /// The ship whose hull warning was spoken and has not recovered since
    /// (`FClientShipGameobj` +0x154).
    pub hull_warned: Option<game_sim::object::ObjHandle>,
    /// `G_bMusicBattleHit` raised since the music's last update: a hit
    /// between the player's ship and a hostile (`StarSysNoteDamage`), or a
    /// shot of it with a hostile as its target (`StarSysNoteTargetChange`).
    pub battle_noted: bool,
    /// `G_bPlayerCreateShipAnswered`: `REQUESTCREATESHIPRESP` arrived.
    pub create_ship_answered: bool,
    /// `G_PlayerCreateShipResult`, the answer's byte.
    pub create_ship_result: u8,
    /// `G_PlayerCharacterId`: the player's ship id from the answer.
    pub character_id: u32,
    /// `G_PendingJumpSystem`: the system a gate without a jump effect leads
    /// to (`SetPendingJumpSystem`, from `RequestSystemSwitch`); 0 for none.
    /// The space frame switches to it (`ProcessPendingSystemSwitch`,
    /// [`crate::space_state::process_pending_system_switch`]).
    pub pending_jump_system: u32,
    /// `G_bPlayerLaunchAcknowledged`: the player's ship launched
    /// (`SendServerLaunch` found it).
    pub launch_acknowledged: bool,
    /// What the last space entry's player ship creation did, for the
    /// oracle's port-only `playership` record; taken by the next space
    /// frame.
    pub ship_note: Option<PlayerShipNote>,
    /// The pose `SendServerLaunch` beams the ship to (a launch into open
    /// space; from a dock the launch sequence flies it out): the ship's id,
    /// the position and the orientation. The owner applies it
    /// ([`crate::space_state::apply_launch_placement`]) when the delivery
    /// returns.
    pub launch_placement: Option<(u32, neuron_core::math::Vector, neuron_core::math::Matrix)>,
    /// The game session flags (`AssignGameSessionFlags`, the interface
    /// state's first dword).
    pub session_flags: u32,
    /// `G_PlayerRankLevel` (`GetPlayerRankLevelbaseline`): 0 at load, -1
    /// while a rank request is pending ([`PlayerState::request_rank_refresh`]),
    /// then the server's answer (`SendCommonRequestRankLevel`, slot 99).
    pub rank_level: i32,
    /// The visit flags by id (`SetPlayerVisitFlags`).
    pub visited: BTreeMap<u32, u8>,
    /// The player's weapon groups (`G_WeaponGroups`), read from the
    /// server's block (`ReadFromServer`).
    pub weapon_groups: crate::hud::weapon_groups::WeaponGroups,
    /// The player's ship's request callback (`FClientShipGameobj` +0xec)
    /// while it is the maneuver bar's, and the answers slot 83 handed it.
    pub hud_request: crate::hud::maneuver_input::HudRequestSlot,
    /// The comm inboxes (`G_CommInboxPlayer`, `G_CommInboxOther`) the
    /// server's comm messages land in (`ClientSendComm`).
    pub comm: crate::hud::comm::CommInboxes,
    /// The costumes the server's hints say will speak, for the comm to load
    /// ahead (`HudCommPreloadCostume`); without a HUD they are dropped.
    pub comm_costume_hints: Vec<crate::hud::comm::CommCostume>,
    /// The mission log's block (`StoryStarLoadHistory`'s input).
    pub mission_log: Vec<u8>,
    /// The music override's calls since the space frame last took them,
    /// in order (`StarSysSetMusicOverride`, `StarSysClearMusicOverride`).
    pub music: Vec<MusicCommand>,
    /// The sound effects asked for, in order (`PlayClientSoundArch`), which
    /// the client plays right after the delivery
    /// (`ClientContext::tick_local_server`).
    pub sound_effects: Vec<u32>,
    /// The UI sound slots the delivery played (`PlayOrRewindUiSoundSlot`:
    /// `SetPlayerCreditsbaseline`'s 0x26 when the credits grow), in order,
    /// which the client plays right after it as it plays the windows'
    /// (D1306).
    pub ui_sound_slots: Vec<u32>,
    /// The space camera's requests (`SetupSpaceScriptCamera`, and
    /// `RequestSpaceCameraMode` from `SendServerRevertCamera`), in order,
    /// for the in-flight controller to take.
    pub space_scripts: Vec<crate::space_camera_script::SpaceCameraRequest>,
    /// The player's ship archetype (`SendServerSetShipArch`, and the
    /// selected character's, `ApplyCharacterSelectEquipFields`).
    pub ship_arch: u32,
    /// The player's credits (`GetPlayerCreditsbaseline`): the selected
    /// character's money, then `SendServerSetCash`'s.
    pub credits: u32,
    /// The player's equipment (`G_PlayerEquipDescList`: `SendServerSetEquipment`,
    /// and the list routines of [`player_equipment`]).
    pub equipment: Vec<EquipRecord>,
    /// The ships of the player's group in formation, the first its leader
    /// (`baselineU32QueuePushBack`, slot 120).
    pub formation: Vec<u32>,
    /// The trade's messages since the client last took them.
    pub trades: Vec<game_sim::protocol::common::PlayerTrade>,
    /// `G_EquipListGeneration`: bumped by each change of `equipment`
    /// (`GetPlayerEquipRevisionbaseline`).
    pub equip_generation: u32,
    /// The calls on the Gf ship (`GfObjectShip()`) since the location host
    /// last made them; `None` while no player's ship stands on a pad.
    pub gf_ship: Option<Vec<player_equipment::GfShipCall>>,
    /// The base and room the player starts in (`SendServerSetStartRoom`).
    pub start_room: Option<(u32, u32)>,
    /// The player's waypoints (`G_PlayerWaypoints`).
    pub waypoints: crate::best_path::PlayerWaypoints,
    /// The missions' objectives (`G_BestPaths`).
    pub best_paths: crate::best_path::BestPaths,
    /// `G_bNavMapNoBestPath`, the best-path answer's byte.
    pub nav_map_no_best_path: u8,
    /// How many best-path answers came: the navigation map takes the byte
    /// of an answer it has not seen, where the reference's map clears it.
    pub best_path_answers: u32,
    /// `G_NavMapGroupPositions`: where the group's other members are, as
    /// the server's last answer gives them.
    pub group_positions: Vec<crate::neuronet::navmap::GroupPosition>,
    /// The best path's base watch (`ResolveBaseObject`'s state).
    pub base_resolver: crate::best_path::BaseResolver,
    /// `G_SpaceNextState` (`space_state.cpp`): the client state the space
    /// state's update returns (0 stays). The update resets it at the start
    /// of its simulation half and returns it at its end;
    /// `EnterBaseFromDock` writes 4.
    pub space_next_state: i32,
    /// `G_PendingLandBase`: the base the player's ship asked to land in
    /// (`SetPendingLandBase`), taken at the end of the space state's update
    /// (`ProcessPendingSystemSwitch`), which then enters it (state 3).
    pub pending_land_base: u32,
    /// `SetFadeImmediate(level)`'s level, for the client to apply to its
    /// fade (`FadeToBlack::set_immediate`) when the delivery returns.
    pub fade_immediate: Option<f32>,
    /// The story star's messages and mission-log loads, in order, for the
    /// client's data model (`StoryStarOnMissionMessage`,
    /// `StoryStarLoadHistory`).
    pub story_events: Vec<StoryEvent>,
    /// `G_CollisionListGeneration`: counts the collision group list's
    /// syncs after the character select's.
    pub collision_generation: u32,
    /// `G_PlayerNumKills`, `G_PlayerMissionSuccesses` and
    /// `G_PlayerMissionFailures` (written only; no client code reads
    /// them).
    pub num_kills: u32,
    /// `G_UnknownFloat673568` and `G_UnknownFloat67356c`, the values slot
    /// 76 gives the target and the status window (written only; no client
    /// code reads them).
    pub target_window_value: f32,
    pub status_window_value: f32,
    pub mission_successes: u32,
    pub mission_failures: u32,
    /// The server's pop-ups (`SendCommonPopUpDialog`), queued for the
    /// client's mission message window: the title, the text and the
    /// button bits.
    pub pop_ups: Vec<(FmtStr, FmtStr, u32)>,
    /// The server's statistics blocks (`SendCommonRequestPlayerStats`),
    /// queued for the player information sheet.
    pub player_stats: Vec<Vec<u8>>,
    /// The scan notices (`SendServerScanNotify`) queued for the mission
    /// message window: the scanner and the good.
    pub scan_notices: Vec<(u32, u32)>,
    /// The seconds the player's collisions stay suppressed
    /// (`G_PlayerCollisionsSuppressedUntil` less `GetClientElapsedTime`),
    /// `None` for none.
    pub collision_pause: Option<f64>,
}

impl PlayerState {
    /// The lists `TeardownConnectLists` and `PreConnectReset` both clear:
    /// the equipment (its generation stays), the missions' objectives and
    /// the visit flags. The collision groups are the selected record's,
    /// which the next selection replaces.
    pub fn clear_connect_lists(&mut self) {
        self.equipment.clear();
        self.best_paths.paths.clear();
        self.visited.clear();
    }
}

/// A munition the server made (`CreateDroppedProjectile` and
/// `SendServerCreateGuided`), for the space frame: its object when the
/// shared world has it (`find`), and the launcher that let it go
/// (`FindRemoteLauncher`: an owner that is set and not the player's ship)
/// with the point it fires at (`FireDirect`).
#[derive(Clone, Debug, PartialEq)]
pub struct MunitionCreated {
    /// The munition's object id, when the world has it (`Slot170`).
    pub object: Option<u32>,
    /// The munition's archetype (the large id).
    pub archetype: u32,
    /// `OwnerId`.
    pub owner: u32,
    /// `SubObjId`: the launcher on the owner.
    pub launcher: u16,
    /// The point the launcher fires at: the position plus 1e10 times the
    /// velocity (a dropped munition) or minus 1e10 times the orientation's
    /// third column (a guided one).
    pub target: neuron_core::math::Vector,
}

/// `IClientImpl`: the client's handlers of the server's calls.
#[derive(Debug)]
pub struct ClientReceiver {
    /// The state the login's handlers write.
    pub login: LoginState,
    /// The state the space handlers write.
    pub player: PlayerState,
    /// The client's game objects.
    pub objects: ClientObjects,
    /// The client's trade-lane ring runtime (slots 6, 7 and 56).
    pub lanes: crate::tradelane::TradeLanes,
    /// `SinglePlayer()`.
    pub single_player: bool,
    /// The oracle mode's IClient log, when the mode is on.
    pub log: Option<IClientLog>,
    /// Messages no handler takes yet, by name, with their count.
    pub unported: BTreeMap<&'static str, u32>,
    /// Slots that ran but whose effect on a sub-system not ported yet was
    /// left out, by method, with their count.
    pub unported_effects: BTreeMap<&'static str, u32>,
    /// The location controller's mirrors the `GF` slots write.
    pub location: location::LocationDb,
    /// The jumps under way and the jump effect descriptors (D1425).
    pub jumps: crate::jump::Jumps,
    /// The player's landing at a dock asked for the docking camera
    /// (`RequestLand`): the dock's `HPDockCamA` frame (`get_hardpoint`;
    /// none when the dock has no such hardpoint), for the space frame.
    pub docking_camera: Option<Option<(neuron_core::math::Vector, neuron_core::math::Matrix)>>,
    /// The ships landing at a dock (`Action_Land` on their action list):
    /// each ship's id and whether it is the player's, in the order they
    /// asked.
    pub lands: Vec<(u32, bool)>,
    /// The targets a remote server gave the objects' items, by the object
    /// and the item (`FClientEquippedObj::SubTargets`): the target's id and
    /// its sub-object.
    pub sub_targets: BTreeMap<(u32, u16), (u32, u16)>,
    /// The ships whose bays jettisons opened (`FClientShipGameobj` +0xe4,
    /// +0xe8): the seconds until they close, and how often they opened.
    pub open_bays: BTreeMap<u32, (f32, u32)>,
    /// The player's ship's destroy, by its type, for the space frame: the
    /// hull's report (type 1) and `SpaceAppArmDeathCamera`, before the
    /// ship's death in [`Self::deaths`] (PT85).
    pub player_death: Option<u8>,
    /// The deaths `SendServerDestroyObject` queued for the space frame
    /// (`Slot19c` with type 1, [`crate::destruction`]).
    pub deaths: Vec<crate::destruction::Death>,
    /// The fields' mines `SendServerExplodeAsteroidMine` set off, each
    /// with the explosion's offset, for the space frame
    /// ([`crate::destruction::Destruction::explode_mine`]).
    pub mine_bursts: Vec<(crate::objects::GameobjKey, neuron_core::math::Vector)>,
    /// The deaths whose object the server announced but has yet to hand
    /// over (O64; a mission's `Act_Destroy` after the step's reap): each
    /// destroy's id, type and record, queued as a death once the object is
    /// held ([`Self::resolve_pending_deaths`]).
    pub pending_deaths: Vec<(u32, u8, crate::objects::GameobjKey)>,
    /// The owners whose jettisons `SendServerCreateLoot` (kind 1) queued
    /// for the space frame's cargo sound
    /// ([`crate::space_state::cargo_jettisons`]).
    pub cargo_jettisons: Vec<u32>,
    /// The client objects a type 0 `SendServerDestroyObject` of an object
    /// the server kept took away, for the space frame
    /// ([`crate::destruction::Destruction::vanish`]).
    pub vanished: Vec<crate::objects::GameobjKey>,
    /// The ids of single-player destroys whose object the client no longer
    /// has (a landed ship it reaped first): `connect(GetClientObjDb())`
    /// never runs, so the world lets go of the object the server held for
    /// the client (O64, [`Self::release_declined`]).
    pub declined: Vec<u32>,
    /// The shots `SendCommonFireWeapon` queued for the space frame
    /// (`slot_34` in single player, [`crate::space_state::remote_fire`]).
    pub remote_fires: Vec<FireWeapon>,
    /// The munitions `SendServerCreateMine`, `CreateGuided` and
    /// `CreateCounter` made in single player, for the space frame
    /// ([`crate::space_state::munitions_created`]): `Slot170`'s effects
    /// and the launcher's fire.
    pub munitions_created: Vec<MunitionCreated>,
    /// The fuse messages `SendServerBurnFuse` queued for the space frame
    /// (`Slot1c0` and `Slot1c4`, [`crate::client_fuse`]).
    pub fuse_messages: Vec<crate::client_fuse::FuseMessage>,
    /// The damage lists `SendServerDamageObject` queued for the space
    /// frame in single player, by object (`Slot198`'s
    /// `destroy_sub_objs(Damage, true)`, [`crate::destruction`]).
    pub damage_messages: Vec<(crate::objects::GameobjKey, DamageList)>,
    /// What the slots ask of the server (`LocalServer()`'s calls, which
    /// rpclocal queues for the server as the client's packets), in order,
    /// for the link to send when the slot returns.
    pub outbox: Vec<ToServer>,
    /// The string tables `FmtStrSprintf` reads (slot 66's display name);
    /// the client hands over its interface's.
    pub catalogs: Option<std::rc::Rc<neuron_core::catalog::TextCatalogs>>,
    /// The client's chat, which the player list, the players' updates and
    /// the messages go to.
    pub chat: crate::chat::state::ChatHandle,
    /// The names `FmtStrSprintf`'s name escapes read (`fmt_name_ids`),
    /// built from the session's game data at first use.
    fmt_names: Option<std::rc::Rc<crate::client_services::FmtNameTable>>,
}

impl Default for ClientReceiver {
    fn default() -> Self {
        Self::new(false)
    }
}

impl ClientReceiver {
    /// A single-player receiver; with `oracle`, it logs every call.
    #[must_use]
    pub fn new(oracle: bool) -> Self {
        Self {
            login: LoginState::default(),
            player: PlayerState::default(),
            objects: ClientObjects::default(),
            lanes: crate::tradelane::TradeLanes::default(),
            single_player: true,
            log: oracle.then(IClientLog::new),
            unported: BTreeMap::new(),
            unported_effects: BTreeMap::new(),
            location: location::LocationDb::default(),
            jumps: crate::jump::Jumps::default(),
            lands: Vec::new(),
            docking_camera: None,
            sub_targets: BTreeMap::new(),
            open_bays: BTreeMap::new(),
            player_death: None,
            deaths: Vec::new(),
            mine_bursts: Vec::new(),
            pending_deaths: Vec::new(),
            cargo_jettisons: Vec::new(),
            vanished: Vec::new(),
            declined: Vec::new(),
            remote_fires: Vec::new(),
            munitions_created: Vec::new(),
            chat: crate::chat::state::ChatHandle::default(),
            fuse_messages: Vec::new(),
            damage_messages: Vec::new(),
            outbox: Vec::new(),
            catalogs: None,
            fmt_names: None,
        }
    }

    /// `IClientImpl::Startup(MaxPlayers, Port)` (slot 10): `MOV AL,1`, the
    /// arguments not read. The server's start-up calls it
    /// (`IServerImpl::Startup`'s `g_pClientInterface->Startup`), so the
    /// executable does when it starts the in-process server.
    pub fn startup(&mut self, max_players: u32, port: u32) -> bool {
        let seq = self.log.as_mut().map(|log| {
            log.call(SLOT_STARTUP, "Startup", |a| {
                a.uint("MaxPlayers", max_players).uint("Port", port);
            })
        });
        let answer = true;
        if let (Some(log), Some(seq)) = (self.log.as_mut(), seq) {
            log.answer_bool(SLOT_STARTUP, "Startup", seq, answer);
        }
        answer
    }

    /// `IClientImpl::Shutdown` (slot 15): nothing.
    pub fn shutdown(&mut self) {
        self.call(SLOT_SHUTDOWN, "Shutdown", |_| {});
    }

    /// One message from the server on `connection`, as the slot it calls;
    /// `world` is the session's (the shared one in single player), which
    /// the creates look their objects up in.
    pub fn deliver(&mut self, world: Option<&mut World>, connection: u32, message: ToClient) {
        let c = connection;
        match message {
            ToClient::Server(m) => match m {
                ServerMessage::ConnectResponse(m) => self.on_connect(m.value),
                ServerMessage::LoginResponse(m) => self.login_response(c, m.value),
                ServerMessage::CharacterInfo(m) => self.character_info(c, m),
                ServerMessage::CharSelectVerified(m) => self.char_select_verified(world, c, m),
                ServerMessage::CreateSolar(m) => {
                    let marked = m.marked_by != 0;
                    let own = |w: &mut World, system| own_objects::create_solar(w, system, &m);
                    self.create(world, c, &m.object, ClientObjectKind::Solar, marked, own);
                }
                ServerMessage::CreateShip(m) => {
                    let marked = m.marked_by;
                    let own = |w: &mut World, system| own_objects::create_ship(w, system, &m);
                    let mut world = world;
                    let kind = ClientObjectKind::Ship;
                    self.create(world.as_deref_mut(), c, &m.object, kind, marked, own);
                    if let Some(world) = world.filter(|_| !self.single_player) {
                        self.name_pilot(world, m.object.vibe_group_id.cast_signed());
                    }
                }
                ServerMessage::Launch(m) => self.launch(world, c, &m),
                ServerMessage::RequestCreateShipResp(m) => self.create_ship_resp(c, &m),
                ServerMessage::RequestSpaceScript(m) => self.request_space_script(c, &m),
                ServerMessage::SetCamera(m) => self.set_camera(c, &m),
                ServerMessage::RevertCamera(_) => self.revert_camera(c),
                ServerMessage::SetReputation(m) => self.set_reputation(world, c, &m),
                ServerMessage::SetMissionObjectives(m) => self.set_mission_objectives(c, &m),
                ServerMessage::ReplaceMissionObjective(m) => {
                    self.replace_mission_objective(c, &m);
                }
                ServerMessage::MarkObj(m) => self.mark_obj(c, &m),
                ServerMessage::SetMissionObjectiveState(m) => {
                    self.set_mission_objective_state(c, &m);
                }
                ServerMessage::LoadHint(m) => self.load_hint(c, &m),
                ServerMessage::SetDirective(m) => self.set_directive(world, c, &m),
                ServerMessage::PlayerList(m) => self.player_list(c, &m),
                ServerMessage::MiscObjUpdate(m) => self.misc_obj_update(world, c, &m),
                ServerMessage::SetMusic(m) => self.set_music(c, m),
                ServerMessage::PlaySoundEffect(m) => self.play_sound_effect(c, m.value),
                ServerMessage::SendNnMessage(m) => self.send_nn_message(c, m.value),
                ServerMessage::Land(m) => self.land(world, c, &m),
                ServerMessage::SetMissionMessage(m) => self.set_mission_message(c, &m),
                ServerMessage::SetShipArch(m) => self.set_ship_arch(world.as_deref(), c, m.value),
                ServerMessage::SetEquipment(m) => self.set_equipment(c, m.records),
                ServerMessage::SetCargo(m) => self.set_cargo(c, &m.records),
                ServerMessage::SetAddItem(m) => self.set_add_item(world.as_deref(), c, &m),
                ServerMessage::SetRemoveItem(m) => self.set_remove_item(c, &m),
                ServerMessage::SetCash(m) => self.set_cash(c, m.value),
                ServerMessage::ActivateObject(m) => self.activate_object(world, c, &m),
                ServerMessage::CancelMusic(_) => self.cancel_music(c),
                ServerMessage::SetStartRoom(m) => self.set_start_room(c, m.field_00, m.field_04),
                ServerMessage::SetHullStatus(m) => self.set_hull_status(c, m.value),
                ServerMessage::AdjustAttitude(m) => self.adjust_attitude(world, c, &m),
                ServerMessage::SetGroupFeelings(m) => self.set_group_feelings(world, c, &m),
                ServerMessage::CfgInterfaceNotification(m) => {
                    self.cfg_interface_notification(c, &m);
                }
                ServerMessage::SetNumKills(m) => self.set_stat(c, Stat::Kills, m.value),
                ServerMessage::SetMissionSuccesses(m) => {
                    self.set_stat(c, Stat::MissionSuccesses, m.value);
                }
                ServerMessage::SetMissionFailures(m) => {
                    self.set_stat(c, Stat::MissionFailures, m.value);
                }
                ServerMessage::SetCollisionGroups(m) => self.set_collision_groups(c, m),
                ServerMessage::SendComm(m) => self.send_comm(c, m),
                ServerMessage::ScanNotify(m) => self.scan_notify(c, m.field_00, m.field_04),
                ServerMessage::RemoteObjectCargoUpdate(m) => {
                    self.remote_object_cargo_update(world, c, &m)
                }
                ServerMessage::MissionSaveA(m) => self.mission_save_a(c, m.value),
                ServerMessage::SetStoryCue(m) => self.set_story_cue(c, m.value),
                ServerMessage::ItemTractored(m) => self.item_tractored(world, c, &m),
                ServerMessage::UseItem(m) => self.use_item(world, c, &m),
                ServerMessage::RequestReturned(m) => self.request_returned(world, c, &m),
                ServerMessage::FormationUpdate(m) => self.formation_update(world, c, &m),
                ServerMessage::DestroyObject(m) => self.destroy_object(world, c, &m),
                ServerMessage::DamageObject(m) => {
                    self.damage_object(world, c, m.object_id, &m.damage);
                }
                ServerMessage::BurnFuse(m) => self.burn_fuse(c, &m),
                ServerMessage::CreateLoot(m) => self.create_loot(world, c, &m),
                ServerMessage::CreateMine(m) => self.create_mine(world, c, &m),
                ServerMessage::CreateGuided(m) => self.create_guided(world, c, &m),
                ServerMessage::CreateCounter(m) => self.create_counter(world, c, &m),
                ServerMessage::ExplodeAsteroidMine(m) => self.explode_asteroid_mine(c, &m),
                ServerMessage::SetGuidedTarget(m) => self.set_guided_target(c, &m),
                ServerMessage::SystemSwitchOut(m) => self.system_switch_out(world, c, &m),
                ServerMessage::SystemSwitchIn(m) => self.system_switch_in(world, c, &m),
                ServerMessage::ObjectCargoUpdate(m) => {
                    self.object_cargo_update(world, c, &m);
                }
                m @ (ServerMessage::GfDestroyCharacter(_)
                | ServerMessage::GfUpdateChar(_)
                | ServerMessage::GfCompleteCharList(_)
                | ServerMessage::GfScriptBehavior(_)
                | ServerMessage::GfDestroyScriptBehavior(_)
                | ServerMessage::GfCompleteScriptBehaviorList(_)
                | ServerMessage::GfUpdateAmbientScript(_)
                | ServerMessage::GfDestroyAmbientScript(_)
                | ServerMessage::GfCompleteAmbientScriptList(_)
                | ServerMessage::GfDestroyMissionComputer(_)
                | ServerMessage::GfUpdateMissionComputer(_)
                | ServerMessage::GfCompleteMissionComputerList(_)
                | ServerMessage::GfMissionVendorAcceptance(_)
                | ServerMessage::GfMissionVendorWhyEmpty(_)
                | ServerMessage::GfDestroyNewsBroadcast(_)
                | ServerMessage::GfUpdateNewsBroadcast(_)
                | ServerMessage::GfCompleteNewsBroadcastList(_)) => self.gameflow(c, m),
                m => self.unported_message(m.name()),
            },
            ToClient::Common(m) => match m {
                CommonMessage::UpdateObject(m) => self.update_object(world, c, &m),
                CommonMessage::FireWeapon(m) => self.fire_weapon(c, &m),
                CommonMessage::ActivateEquip(m) => self.activate_equip(world, c, &m),
                CommonMessage::ActivateCruise(m) => self.activate_cruise(world, c, &m),
                CommonMessage::ActivateThrusters(m) => self.activate_thrusters(world, c, &m),
                CommonMessage::SetTarget(m) => self.set_target(world, c, &m),
                CommonMessage::GoTradeLane(m) => self.go_trade_lane(world, c, &m),
                CommonMessage::StopTradeLane(m) => self.stop_trade_lane(world, c, &m),
                CommonMessage::SetWeaponGroup(m) => self.set_weapon_group(c, m),
                CommonMessage::SetVisitedState(m) => self.set_visited_state(c, &m),
                CommonMessage::SetMissionLog(m) => self.set_mission_log(c, m),
                CommonMessage::RequestBestPath(m) => self.request_best_path(c, &m.data),
                CommonMessage::RequestGroupPositions(m) => self.request_group_positions(c, &m.data),
                CommonMessage::RequestPlayerStats(m) => self.request_player_stats(c, m.data),
                CommonMessage::SetInterfaceState(m) => self.set_interface_state(c, &m),
                CommonMessage::RequestRankLevel(m) => self.request_rank_level(c, &m),
                CommonMessage::PopUpDialog(m) => self.pop_up_dialog(c, &m),
                CommonMessage::TractorObjects(m) => self.tractor_objects(world, c, &m),
                CommonMessage::JettisonCargo(m) => self.jettison_cargo(world, c, &m),
                CommonMessage::ChatMsg(m) => self.chat_message(&m),
                CommonMessage::PlayerTrade(m) => self.player_trade(c, m),
            },
        }
    }

    /// The proxy's line of one call, when the mode is on.
    fn call(&mut self, slot: i32, method: &str, args: impl FnOnce(&mut OracleJson)) {
        if let Some(log) = self.log.as_mut() {
            log.call(slot, method, args);
        }
    }

    /// A message no handler takes: counted in [`Self::unported`], and
    /// named once on stderr the first time it arrives, so that a run shows
    /// every kind it met.
    fn unported_message(&mut self, name: &'static str) {
        let count = self.unported.entry(name).or_default();
        if *count == 0 {
            eprintln!("IClient: {name} arrived and is not handled");
        }
        *count += 1;
    }

    /// A slot's effect that was left out, for want of a world in most cases.
    fn unported_effect(&mut self, method: &'static str) {
        *self.unported_effects.entry(method).or_default() += 1;
    }

    /// `IClientImpl::OnConnect` (slot 11): `G_bServerConnected`, then
    /// `CLoginMgr::OnConnectResponse` (the connection id and `bConnected`).
    fn on_connect(&mut self, client_id: u32) {
        self.call(SLOT_ON_CONNECT, "OnConnect", |a| {
            a.uint("ClientId", client_id);
        });
        self.login.server_connected = true;
        self.login.connection_id = client_id;
        self.login.connected = true;
    }

    /// `IClientImpl::SendServerLoginResponse` (slot 12):
    /// `CLoginMgr::OnLoginResponse`.
    fn login_response(&mut self, client_id: u32, status: u8) {
        self.call(SLOT_LOGIN_RESPONSE, "SendServerLoginResponse", |a| {
            a.uint("ClientId", client_id)
                .uint("Status", u32::from(status));
        });
        self.login.login_status = status;
        self.login.login_response = true;
    }

    /// `IClientImpl::SendServerCharacterInfo` (slot 13):
    /// `CharacterSelect_ReceiveCharacterInfo`, which sets
    /// `bCharacterInfoArrived` first and copies the records.
    fn character_info(&mut self, client_id: u32, info: CharacterInfo) {
        self.call(SLOT_CHARACTER_INFO, "SendServerCharacterInfo", |a| {
            a.uint("ClientId", client_id).str("Characters", "present");
        });
        self.login.character_info_arrived = true;
        self.login.characters = Some(info);
    }

    /// `IClientImpl::SendServerCharSelectVerified` (slot 14):
    /// `CLoginMgr::OnCharacterSelectResponse` (`Field_0x21c`), then
    /// `NotifyCharacterSelectComplete` with the record, which on a
    /// server's client gives the player's vibe the connection's id
    /// (`Vibe::SetClientID`): the chat looks the player's changed
    /// affiliation up under it (PT252).
    fn char_select_verified(
        &mut self,
        world: Option<&mut World>,
        client_id: u32,
        info: CharSelectVerified,
    ) {
        let bytes = args::char_select_verified(&info);
        self.call(
            SLOT_CHAR_SELECT_VERIFIED,
            "SendServerCharSelectVerified",
            |a| {
                a.uint("ClientId", client_id).bytes("Info", &bytes);
            },
        );
        self.login.char_select_verified = true;
        self.login.char_select = Some(info);
        if !self.single_player
            && let Some(world) = world
        {
            let _ = world
                .vibes()
                .0
                .set_client_id(self.player_vibe(), self.login.connection_id);
        }
    }

    /// `IClientImpl::SendServerCreateSolar` (slot 46) and
    /// `SendServerCreateShip` (47): nothing while no system is entered
    /// (`PhySys::AnyActive`); in single player the shared world's object of
    /// the id (`Gameobj::find`, a warning and nothing when there is none),
    /// on a remote server an object of the client's own, made by `own` in
    /// the player's system ([`own_objects`]);
    /// then the object registered (`ClientObjDb_RegisterGameobj`). The
    /// record's mark (`bMarkedBy`) sets the watch-list byte; the game
    /// object's own set-up (companions, materials, collisions) is P5.4's.
    fn create(
        &mut self,
        mut world: Option<&mut World>,
        client_id: u32,
        object: &CreateObject,
        kind: ClientObjectKind,
        marked_by: bool,
        own: impl FnOnce(&mut World, u32) -> Option<game_sim::object::ObjHandle>,
    ) {
        let small = object.archetype;
        let archetype = world
            .as_deref()
            .map_or(0, |w| w.data().archetypes.small_to_large(small));
        let (slot, method, line, label) = if kind == ClientObjectKind::Solar {
            (SLOT_CREATE_SOLAR, "SendServerCreateSolar", 0x67, "Solar")
        } else {
            (SLOT_CREATE_SHIP, "SendServerCreateShip", 0xff, "Ship")
        };
        self.call(slot, method, |a| {
            a.uint("ClientId", client_id)
                .begin_object("Info")
                .uint("ObjId", object.obj_id)
                .uint("ArchetypeNickname", archetype)
                .end_object();
        });
        if !self.physics_any_active(world.as_deref()) {
            return;
        }
        // `new FClientShipGameobj()`, before the object is looked up.
        if kind == ClientObjectKind::Ship {
            self.objects.construct_ship();
        }
        let handle = if self.single_player {
            world.as_deref().and_then(|w| w.find(object.obj_id))
        } else {
            let system = self.player_system();
            world.as_deref_mut().and_then(|w| own(w, system))
        };
        if self.single_player && handle.is_none() {
            diag::dump(
                DumpFlags::WARNING,
                &format!(
                    "{ICLIENT_S_CPP}({line}) : *** WARNING: {label}Create - CObject {} not found.",
                    object.obj_id
                ),
            );
            return;
        }
        let object_id = object.obj_id;
        let object = ClientObject {
            id: object_id,
            kind,
            archetype,
            handle,
            remote_physics: false,
        };
        let key = match world.as_deref() {
            Some(world) => self.objects.register(object, world),
            None => self.objects.register(object, &()),
        };
        // `SetWatchListed(connection, Info.bMarkedBy)`: a mission's mark
        // from before the client knew the object.
        self.objects
            .set_watch_listed(object_id, i32::from(marked_by));
        // Outside single player a solar that appears over the player's
        // ship lifts it clear.
        if !self.single_player
            && kind == ClientObjectKind::Solar
            && let Some(solar) = handle
            && let Some(player) = self.player_ship_handle()
            && let Some(world) = world.as_deref_mut()
        {
            own_objects::lift_player_clear(world, solar, player);
        }
        // `EquippedObjRebuildEquipFx` (slot 92 of both kinds): its active
        // lights' blink init.
        if let (Some(world), Some(h)) = (world, handle) {
            let _ = self.objects.activate_lights(world, h, key);
        }
    }

    /// The system the player is in (`GetPlayerStarSystemIdbaseline`), where a
    /// remote server's objects are made.
    fn player_system(&self) -> u32 {
        self.login.selected.as_ref().map_or(0, |r| r.system_id)
    }

    /// The player's ship in the client's world (`GetPlayerObjRW`).
    fn player_ship_handle(&self) -> Option<game_sim::object::ObjHandle> {
        self.objects
            .get(self.player_ship_key()?)
            .and_then(|o| o.handle)
    }

    /// `IClientImpl::SendCommonUpdateObject` (slot 54): the object (any
    /// bucket) takes the sample of its remote control (`PhySys::RCSet`), a
    /// ship its throttle and its behaviour index too. Multiplayer only.
    fn update_object(&mut self, world: Option<&mut World>, client_id: u32, m: &UpdateObject) {
        self.call(54, "SendCommonUpdateObject", |a| {
            a.uint("ClientId", client_id).uint("ObjectId", m.object_id);
        });
        let handle = self
            .objects
            .find(m.object_id, 0)
            .and_then(|(_, o)| o.handle);
        let (Some(world), Some(h)) = (world, handle) else {
            return;
        };
        let [w, x, y, z] = game_sim::protocol::expand_orientation(m.orientation);
        let orientation = neuron_core::math::Quaternion { w, x, y, z };
        let position = neuron_core::math::Vector::from_words(m.position);
        world.rc_set(h, position, orientation, f64::from(m.update_time));
        if world
            .get(h)
            .is_none_or(|o| o.kind != game_sim::object::ObjectKind::Ship)
        {
            return;
        }
        let throttle = neuron_core::net::wire::quantise::expand_unit(m.extra);
        let _ = world.command(h, game_sim::object::Command::SetThrottle(throttle));
        if let Some(eq) = world.get_mut(h).and_then(|o| o.equipped.as_deref_mut()) {
            eq.behavior_index = i32::from(m.flags);
        }
    }

    /// `IClientImpl::SendServerLaunch` (slot 60,
    /// `client_iclient_space.cpp:1237-1281`): the ship (bucket 1), a
    /// warning and nothing when there is none. Launched from a dock
    /// (`Field_0x04`), outside single player the ship is first beamed to the
    /// pose, then the ship launches from the dock (any bucket) at the launch
    /// point (`LaunchFromDock`, [`Self::launch_from_dock`]); otherwise the
    /// ship is beamed to the pose (recorded for the owner,
    /// [`crate::space_state::apply_launch_placement`]). Then the launch is
    /// acknowledged.
    fn launch(&mut self, world: Option<&mut World>, client_id: u32, info: &Launch) {
        let bytes = args::launch(info);
        self.call(SLOT_LAUNCH, "SendServerLaunch", |a| {
            a.uint("ClientId", client_id).bytes("Info", &bytes);
        });
        let Some((_, ship)) = self.objects.find(info.field_00, 1) else {
            diag::dump(
                DumpFlags::WARNING,
                &format!(
                    "{ICLIENT_S_CPP}(1476) : *** WARNING: Launch (): launching object {} not found.",
                    info.field_00
                ),
            );
            return;
        };
        let ship_handle = ship.handle;
        let [w, x, y, z] = info.orientation;
        let orientation =
            neuron_core::math::quaternion_to_matrix(&neuron_core::math::Quaternion { w, x, y, z });
        let [px, py, pz] = info.position;
        let position = neuron_core::math::Vector::new(px, py, pz);
        if info.field_04 == 0 {
            self.player.launch_placement = Some((info.field_00, position, orientation));
        } else {
            let mut world = world;
            if !self.single_player
                && let (Some(w), Some(h)) = (world.as_deref_mut(), ship_handle)
            {
                w.beam_object(h, position, orientation);
            }
            let dock = self
                .objects
                .find(info.field_04, 0)
                .and_then(|(_, o)| o.handle);
            let is_player = info.field_00 == self.player.character_id;
            if let Some(w) = world {
                Self::launch_from_dock(w, is_player, ship_handle, dock, info.field_08);
                if is_player {
                    self.player.collision_pause = Some(7.0);
                }
                if is_player && let Some(request) = Self::launch_camera(w, dock, info.field_08) {
                    self.player.space_scripts.push(request);
                }
            }
        }
        self.player.launch_acknowledged = true;
    }

    /// `FClientShipGameobj::LaunchFromDock(dock, index)`
    /// (`client_gameobj.cpp:4376-4441`) of the player's ship (another
    /// ship's id returns at once): `CShip::launch` on the shared world's
    /// ship with the dock narrowed to an equipped object
    /// ([`World::launch`], whose `LaunchAction` holds the ship on the dock's
    /// launch path for its 3 s and then reports the launch to the server,
    /// `slot_70`'s `LaunchComplete`). The caller suppresses the player's
    /// collisions for 7 s (`StarSysSuppressPlayerCollisions`,
    /// [`PlayerState::collision_pause`]); the docking camera is
    /// [`Self::launch_camera`]'s.
    fn launch_from_dock(
        world: &mut World,
        is_player: bool,
        ship: Option<game_sim::object::ObjHandle>,
        dock: Option<game_sim::object::ObjHandle>,
        index: u32,
    ) {
        if !is_player {
            return;
        }
        if let (Some(ship), Some(dock)) = (ship, dock) {
            world.launch(ship, dock, index as i32);
        }
    }

    /// `LaunchFromDock`'s camera for the player's watched ship
    /// (`client_gameobj.cpp:4402-4440`): the dock's `HPLaunchCam` hardpoint
    /// of the launch point's letter (`'A' + index`, `"%s%c"`), else its
    /// `HPDockCam` of that letter, as the docking camera's frame
    /// (`SetDockingCameraTransform`, which switches to `docking`); with
    /// neither, `RequestSpaceCameraMode("player")`. Either closes the rear
    /// and turret views (`CloseRearAndTurretViewsForDocking`) as it is
    /// taken. `None` without the dock (the C++ reads through it).
    fn launch_camera(
        world: &World,
        dock: Option<game_sim::object::ObjHandle>,
        index: u32,
    ) -> Option<crate::space_camera_script::SpaceCameraRequest> {
        use crate::space_camera_script::SpaceCameraRequest;
        let dock = dock?;
        // `%c` prints the low byte of `'A' + index`.
        #[allow(clippy::cast_possible_truncation)]
        let letter = 0x41u32.wrapping_add(index) as u8;
        let hardpoint = |prefix: &[u8]| {
            let mut name = prefix.to_vec();
            name.push(letter);
            world.hardpoint_world(dock, &name)
        };
        Some(
            match hardpoint(b"HPLaunchCam").or_else(|| hardpoint(b"HPDockCam")) {
                Some((position, orientation)) => SpaceCameraRequest::Docking(position, orientation),
                None => SpaceCameraRequest::Mode(b"player"),
            },
        )
    }

    /// `IClientImpl::SendServerRequestCreateShipResp` (slot 61):
    /// `SetPlayerCreateShipResponse` (answered, the byte, the ship id).
    fn create_ship_resp(&mut self, client_id: u32, info: &RequestCreateShipResp) {
        self.call(
            SLOT_CREATE_SHIP_RESP,
            "SendServerRequestCreateShipResp",
            |a| {
                a.uint("ClientId", client_id)
                    .bool("bSuccess", info.field_00 != 0)
                    .uint("ShipId", info.field_04);
            },
        );
        self.player.create_ship_answered = true;
        self.player.create_ship_result = u8::from(info.field_00 != 0);
        self.player.character_id = info.field_04;
    }

    /// `IClientImpl::SendServerRequestSpaceScript` (slot 62): nothing
    /// without the object; mode 1 or 2 queues the script camera's setup
    /// (`SetupSpaceScriptCamera`) for the in-flight controller
    /// ([`PlayerState::space_scripts`]), which applies it when it exists.
    fn request_space_script(&mut self, client_id: u32, info: &RequestSpaceScript) {
        let bytes = args::request_space_script(info);
        self.call(
            SLOT_REQUEST_SPACE_SCRIPT,
            "SendServerRequestSpaceScript",
            |a| {
                a.uint("ClientId", client_id).bytes("Info", &bytes);
            },
        );
        // No object, nothing; mode 1 keeps the camera's transform, mode 2
        // gives an identity orientation at the position.
        let Some((_, object)) = self.objects.find(info.field_00, 0) else {
            return;
        };
        let transform = match info.priority() {
            1 => None,
            2 => {
                let [x, y, z] = info.position.map(f32::from_bits);
                Some([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, x, y, z])
            }
            _ => return,
        };
        let name = &info.name[..info.name.len().min(args::SPACE_SCRIPT_NAME_SIZE)];
        self.player
            .space_scripts
            .push(crate::space_camera_script::SpaceCameraRequest::Script(
                crate::space_camera_script::ScriptRequest {
                    object: object.handle,
                    name: neuron_core::hash::c_str(name).to_vec(),
                    transform,
                },
            ));
    }

    /// `IClientImpl::SendServerSetCamera` (slot 88,
    /// `client_iclient_space.cpp:1636`): `SetStaticCameraTransform` of the
    /// position and the orientation, queued for the in-flight controller
    /// ([`PlayerState::space_scripts`]); the field of view and the aspect
    /// are not read.
    fn set_camera(&mut self, client_id: u32, info: &SetCamera) {
        let bytes = args::set_camera(info);
        self.call(SLOT_SET_CAMERA, "SendServerSetCamera", |a| {
            a.uint("ClientId", client_id).bytes("Info", &bytes);
        });
        let [x, y, z] = info.position;
        let position = neuron_core::math::Vector::new(x, y, z);
        let [w, x, y, z] = info.orientation;
        let orientation =
            neuron_core::math::quaternion_to_matrix(&neuron_core::math::Quaternion { w, x, y, z });
        self.player
            .space_scripts
            .push(crate::space_camera_script::SpaceCameraRequest::Static(
                position,
                orientation,
            ));
    }

    /// `IClientImpl::SendServerRevertCamera` (slot 89,
    /// `client_iclient_space.cpp:1650`): `RequestSpaceCameraMode("player")`,
    /// queued for the in-flight controller
    /// ([`PlayerState::space_scripts`]), which switches to the player's
    /// camera when it exists (a mission's `Act_RevertCam`).
    fn revert_camera(&mut self, client_id: u32) {
        self.call(SLOT_REVERT_CAMERA, "SendServerRevertCamera", |a| {
            a.uint("ClientId", client_id);
        });
        self.player
            .space_scripts
            .push(crate::space_camera_script::SpaceCameraRequest::Mode(
                b"player",
            ));
    }

    /// `IClientImpl::SendServerSetReputation` (slot 66,
    /// `client_iclient.cpp:386-406`), on the session's vibe store (single
    /// player's is the in-process server's, which wrote the record before
    /// it sent this):
    ///
    /// - Multiplayer: `Vibe::EnsureExists`, `SetAttitudeTowardsPlayer`
    ///   (the record's attitude) and `SetAffiliation(.., false)`.
    /// - Single player: `Vibe::Set` of the whole record as the message
    ///   carries it: the affiliation, the record's own rank (`GetRank`; when
    ///   it fails `Set` fails too), the relations (the count a byte), the
    ///   two names, and the display name: the second name printed into 0x18
    ///   characters (`FmtStrSprintf`) when it has a mad-lib, else the
    ///   message's. The values are the store's as the server sent them, so
    ///   a change the server made since is written back over, and an NPC's
    ///   cached faction is set again (`Set`'s, not the server's).
    ///
    /// Without a world the effect is counted as unported.
    fn set_reputation(&mut self, world: Option<&mut World>, client_id: u32, info: &SetReputation) {
        let single_player = self.single_player;
        self.call(SLOT_SET_REPUTATION, "SendServerSetReputation", |a| {
            a.uint("ClientId", client_id);
            if single_player {
                // rpclocal's payload carries no attitude.
                let mut sp = info.clone();
                sp.attitude = 0.0;
                args::set_reputation(a, "Info", &sp);
            } else {
                args::set_reputation(a, "Info", info);
            }
        });
        let Some(world) = world else {
            self.unported_effect("SendServerSetReputation");
            return;
        };
        #[allow(clippy::cast_possible_wrap)]
        let key = info.target as i32;
        let (vibes, rep) = world.vibes();
        if !self.single_player {
            vibes.ensure_exists(key);
            vibes.set_attitude_towards_player(key, info.attitude);
            vibes.set_affiliation(key, info.affiliation, false, rep);
            return;
        }
        let name = |bytes: &[u8]| FmtStr::unflatten(bytes).map(|(f, _)| f).unwrap_or_default();
        let (name1, name2) = (name(&info.names.0), name(&info.names.1));
        let display = if name2.mad_lib_id == 0 {
            info.display_name.clone()
        } else {
            self.printed_name(world, &name2)
        };
        let (vibes, rep) = world.vibes();
        let rank = vibes.rank(key).1;
        let count = info.relations.len() % 0x100;
        let relations: Vec<(u32, f32)> = info.relations[..count]
            .iter()
            .map(|r| (r.group_id, r.feeling))
            .collect();
        vibes.set(
            key,
            info.affiliation,
            rank,
            &relations,
            &name1,
            &name2,
            &display,
            rep,
        );
    }

    /// `FmtStrSprintf(name, buffer, 0x18)`: a pilot's name printed for the
    /// display name.
    fn printed_name(&mut self, world: &mut World, name: &FmtStr) -> Vec<u16> {
        let names = self.fmt_names.get_or_insert_with(|| {
            std::rc::Rc::new(crate::client_services::FmtNameTable::from_data(
                world.data(),
            ))
        });
        let names = std::rc::Rc::clone(names);
        let names = |tag, id| names.name_ids(tag, id);
        let catalogs = self.catalogs.as_deref();
        let store = std::cell::RefCell::new(world.vibes().0);
        crate::neuronet::news::fmt_sprintf_in(
            catalogs,
            &names,
            &|id| crate::neuronet::news::rep_instance_name_in(&store, catalogs, &names, id),
            name,
            0x18,
        )
    }

    /// The end of `SendServerCreateShip` outside single player
    /// (`client_iclient_space.cpp:676-693`): a pilot whose second name is a
    /// text of the game's gets it printed as the display name, which the
    /// server sends for players only.
    fn name_pilot(&mut self, world: &mut World, vibe: i32) {
        let Some((name1, name2, _)) = world.vibes().0.name(vibe) else {
            return;
        };
        if name2.mad_lib_id != 0 {
            let printed = self.printed_name(world, &name2);
            let vibes = world.vibes().0;
            vibes.set_name(vibe, &name1, &name2, Some(&printed));
        }
    }

    /// `IClientImpl::SendServerMiscObjUpdateAffiliation` (slot 116,
    /// `client_iclient_space.cpp:1938-1960`): the object (any bucket), when
    /// its object is a `CEqObj`, has its vibe's affiliation set
    /// (`Vibe::SetAffiliation(.., true)`), else nothing; without an object,
    /// the player's vibe (`GetPlayerSpawnSystemId`, the select answer's)
    /// when the id is the player's ship (`G_PlayerCharacterId`). Without a
    /// world the effect is counted as unported.
    fn misc_obj_update_affiliation(
        &mut self,
        world: Option<&mut World>,
        object: u32,
        affiliation: u32,
    ) {
        let Some(world) = world else {
            self.unported_effect("SendServerMiscObjUpdateAffiliation");
            return;
        };
        let vibe = match self.objects.find(object, 0) {
            Some((_, o)) => {
                let Some(vibe) = o
                    .handle
                    .and_then(|h| world.get(h))
                    .filter(|o| o.is(game_sim::object::class::EQ_OBJ))
                    .and_then(|o| o.as_equipped())
                    .map(|e| e.vibe)
                else {
                    return;
                };
                vibe
            }
            None if object == self.player.character_id => self.player_vibe(),
            None => return,
        };
        let (vibes, rep) = world.vibes();
        vibes.set_affiliation(vibe, affiliation, true, rep);
    }

    /// `GetPlayerSpawnSystemId`: the selected character's vibe from the
    /// select answer (`NotifyCharacterSelectComplete`), -1 before one.
    pub(crate) fn player_vibe(&self) -> i32 {
        #[allow(clippy::cast_possible_wrap)]
        self.login
            .char_select
            .as_ref()
            .map_or(-1, |c| c.rep_instance as i32)
    }

    /// `IClientImpl::SendServerSetMissionObjectives` (slot 72):
    /// `BestPathSetObjectives`.
    fn set_mission_objectives(&mut self, client_id: u32, info: &SetMissionObjectives) {
        self.call(
            SLOT_SET_MISSION_OBJECTIVES,
            "SendServerSetMissionObjectives",
            |a| {
                a.uint("ClientId", client_id);
                args::set_mission_objectives(a, "Info", info);
            },
        );
        let p = &mut self.player;
        p.best_paths.set_objectives(info, &mut p.waypoints);
        // The story star's calls, queued with the mission messages so they
        // keep their order.
        for request in std::mem::take(&mut p.best_paths.story_requests) {
            p.story_events.push(match request {
                crate::best_path::StoryRequest::Reset => StoryEvent::Reset,
                crate::best_path::StoryRequest::AddHistory(m) => StoryEvent::AddHistory(m),
                crate::best_path::StoryRequest::PushPending(m) => StoryEvent::PushPending(m),
            });
        }
    }

    /// `IClientImpl::SendServerSetMissionObjectiveState` (slot 73): the
    /// record as `DeliverSetMissionObjectiveState` hands it over (the index
    /// byte with its three pad bytes zeroed, the state word widened), then
    /// `BestPathSetObjectiveState`: the best path's record takes the state.
    fn set_mission_objective_state(&mut self, client_id: u32, m: &SetMissionObjectiveState) {
        let mut info = [0u8; 12];
        info[0..4].copy_from_slice(&m.field_00.to_le_bytes());
        info[4] = m.field_04.to_le_bytes()[0];
        info[8..12].copy_from_slice(&u32::from(m.field_08).to_le_bytes());
        self.call(
            SLOT_SET_MISSION_OBJECTIVE_STATE,
            "SendServerSetMissionObjectiveState",
            |a| {
                a.uint("ClientId", client_id).bytes("Info", &info);
            },
        );
        self.player.best_paths.set_objective_state(
            m.field_00,
            m.field_04 & 0xff,
            u32::from(m.field_08),
        );
    }

    /// `IClientImpl::SendServerReplaceMissionObjective` (slot 71):
    /// `BestPathReplaceObjective`, the best path's record (by the state's
    /// byte) taking the objective's text and type. The record is logged
    /// as the C++ oracle logs it (the text's presence, the type, the
    /// state's byte).
    fn replace_mission_objective(&mut self, client_id: u32, m: &ReplaceMissionObjective) {
        let objective_type = m.local_objective_type.unwrap_or(0);
        let state = m.state & 0xff;
        self.call(71, "SendServerReplaceMissionObjective", |a| {
            a.uint("ClientId", client_id)
                .begin_object("Info")
                .uint("Field_0x00", m.field_00)
                .str("Text", "present")
                .uint("ObjectiveType", objective_type)
                .uint("State", state)
                .end_object();
        });
        self.player
            .best_paths
            .replace_objective(m.field_00, state, &m.text, objective_type);
    }

    /// `IClientImpl::SendServerMarkObj` (slot 75): the object in bucket 1,
    /// else 2, else 7, has its watch-list byte set (`SetWatchListed`).
    fn mark_obj(&mut self, client_id: u32, m: &MarkObj) {
        #[allow(clippy::cast_possible_wrap)]
        let mark = i32::from(m.mark_type as i8);
        self.call(75, "SendServerMarkObj", |a| {
            a.uint("ClientId", client_id)
                .uint("ObjectId", m.object_id)
                .int("MarkType", mark);
        });
        let id = m.object_id;
        if [1, 2, 7]
            .iter()
            .any(|&b| self.objects.find(id, b).is_some())
        {
            self.objects.set_watch_listed(id, mark);
        }
    }

    /// `IClientImpl::SendServerSendNNMessage` (slot 69):
    /// `NnVoiceEnqueue(id, 0)`, which the client's voice queue takes.
    fn send_nn_message(&mut self, client_id: u32, message: u32) {
        self.call(69, "SendServerSendNNMessage", |a| {
            a.uint("ClientId", client_id).uint("MessageId", message);
        });
        self.player.nn_voice_requests.push((message, false));
    }

    /// `IClientImpl::SendServerLoadHint` (slot 81): a costume hint (kind 1),
    /// the `Costume`'s thirteen words, preloads the comm costume
    /// (`HudCommPreloadCostume`, [`PlayerState::comm_costume_hints`]).
    fn load_hint(&mut self, client_id: u32, hint: &LoadHint) {
        self.call(SLOT_LOAD_HINT, "SendServerLoadHint", |a| {
            a.uint("ClientId", client_id)
                .begin_object("Hint")
                .uint("Kind", hint.kind)
                .end_object();
        });
        let (words, _) = hint.data.as_chunks::<4>();
        if hint.kind == 1
            && let Some(words) = words.first_chunk::<13>()
        {
            let [parts @ .., _, _, _, _, _, _, _, _, count] = words.map(u32::from_le_bytes);
            let count = usize::try_from(count).map_or(8, |n| n.min(8));
            let accessories = words[4..4 + count].iter().map(|w| u32::from_le_bytes(*w));
            self.player
                .comm_costume_hints
                .push(crate::hud::comm::CommCostume {
                    parts,
                    accessories: accessories.collect(),
                });
        }
    }

    /// `PLAYERLIST`: a player there or come (slot 110), a player gone
    /// (111), or the start of a new list (112, which the reference's client
    /// answers with nothing). `G_PlayerListNames`, which the reference also
    /// fills, is read by nothing.
    fn player_list(&mut self, client_id: u32, m: &game_sim::protocol::to_client::PlayerList) {
        let end = m.name.iter().position(|&u| u == 0);
        let name = &m.name[..end.unwrap_or(m.name.len())];
        match m.kind {
            0 => self.call(112, "SendServerPlayerListClear", |a| {
                a.uint("ClientId", client_id);
            }),
            1 => {
                self.call(110, "SendServerPlayerListAdd", |a| {
                    a.uint("ClientId", client_id)
                        .wstr("Name", name)
                        .uint("PlayerId", m.player_id)
                        .bool("bAlreadyPresent", m.field_2c != 0);
                });
                self.chat
                    .borrow_mut()
                    .player_joined(name, m.player_id, m.field_2c == 0);
            }
            2 => {
                self.call(111, "SendServerPlayerListRemove", |a| {
                    a.uint("ClientId", client_id).uint("PlayerId", m.player_id);
                });
                self.chat.borrow_mut().player_left(m.player_id, true);
            }
            _ => {}
        }
    }

    /// `SendCommonPlayerTrade*` (slots 101 to 108), by the message's action:
    /// logged, and kept for the client, which has the window and the ships
    /// ([`PlayerState::trades`]).
    fn player_trade(&mut self, client_id: u32, m: game_sim::protocol::common::PlayerTrade) {
        let (slot, name) = match m.action {
            0x01 => (101, "SendCommonPlayerTradeInitiateTrade"),
            0x02 => (102, "SendCommonPlayerTradeTerminateTrade"),
            0x40 => (103, "SendCommonPlayerTradeAcceptTrade"),
            0x04 => (104, "SendCommonPlayerTradeSetTradeMoney"),
            0x08 => (105, "SendCommonPlayerTradeAddTradeEquip"),
            0x10 => (106, "SendCommonPlayerTradeDelTradeEquip"),
            0x20 => (107, "SendCommonPlayerTradeRequestTrade"),
            0x80 => (108, "SendCommonPlayerTradeStopTradeRequest"),
            _ => return,
        };
        self.call(slot, name, |a| {
            a.uint("ClientId", client_id);
            if m.action == 0x02 {
                a.int("Reason", i32::from(m.reason));
                return;
            }
            a.uint("ShipId", m.target_player);
            match m.action {
                0x40 => {
                    a.bool("bAccepted", m.accepted);
                }
                0x04 => {
                    a.uint("Money", m.money.cast_unsigned());
                }
                0x08 | 0x10 => {
                    let item = EquipRecord {
                        count: m.equip_count,
                        health: if m.action == 0x08 {
                            m.equip_health
                        } else {
                            1.0
                        },
                        arch_id: m.equip_arch_id,
                        id: m.equip_id,
                        equipped: 0,
                        field_0f: 0,
                        hardpoint: Vec::new(),
                    };
                    args::equip_desc(a, "Item", &item, false);
                }
                _ => {}
            }
        });
        self.player.trades.push(m);
    }

    /// `IChatClient::SendCommonChatMsg`: `ChatDispatchIncoming`, a text for
    /// the message windows, or a message about the player's group.
    fn chat_message(&mut self, m: &game_sim::protocol::common::ChatMsg) {
        self.call(0, "IChatClient::SendCommonChatMsg", |a| {
            a.uint("TargetId", 1)
                .uint("SenderId", m.field_04)
                .uint("Size", u32::try_from(m.data.len()).unwrap_or(u32::MAX))
                .bytes("Data", &m.data);
        });
        if m.field_04 == crate::chat::state::GROUP_CONTROL {
            self.chat.borrow_mut().group_message(&m.data);
        } else {
            self.chat.borrow_mut().receive(&m.data);
        }
    }

    /// `MISCOBJUPDATE`'s slots in the receiver's order
    /// (`rpc_server_channel_receive.cpp`, case 0x54): affiliation (116),
    /// player or object group (118, 113), mission (114), message of the day
    /// (115), rank (117), system (119), formation (120).
    fn misc_obj_update(&mut self, mut world: Option<&mut World>, c: u32, m: &MiscObjUpdate) {
        let f = m.flags;
        if f & 0x20 != 0 {
            self.call(116, "SendServerMiscObjUpdateAffiliation", |a| {
                a.uint("ClientId", c)
                    .uint("ObjectId", m.field_28)
                    .uint("Affiliation", m.field_54);
            });
            self.misc_obj_update_affiliation(world.as_deref_mut(), m.field_28, m.field_54);
        }
        if f & 0x01 != 0 {
            if f & 0x04 != 0 {
                self.call(118, "SendServerMiscObjUpdatePlayerGroup", |a| {
                    a.uint("ClientId", c)
                        .uint("PlayerId", m.field_24)
                        .uint("GroupId", m.field_34);
                });
                self.chat
                    .borrow_mut()
                    .set_player_group(m.field_24, m.field_34);
            } else {
                self.call(113, "SendServerMiscObjUpdateObjectGroup", |a| {
                    a.uint("ClientId", c)
                        .uint("ObjectId", m.field_28)
                        .uint("GroupId", m.field_34);
                });
                // `CShip`'s multiplayer group id.
                let object = self.objects.find(m.field_28, 0);
                if let Some(h) = object.and_then(|(_, o)| o.handle)
                    && let Some(world) = world.as_deref_mut()
                    && let Some(ship) = world.get_mut(h).and_then(|o| o.as_ship_mut())
                {
                    ship.group_id = m.field_34;
                }
            }
        }
        if f & 0x02 != 0 {
            self.call(114, "SendServerMiscObjUpdateMission", |a| {
                a.uint("ClientId", c)
                    .uint("MissionId", m.field_38)
                    .uint("MissionSetBy", m.field_3c);
            });
            // `SetMissionOfferAnswer`, and `OnMissionOfferAnswered` of the
            // offer that waits for it.
            self.player.group_mission = (m.field_38, m.field_3c);
            self.player.group_mission_news = true;
        }
        if f & 0x10 != 0 {
            self.call(115, "SendServerMiscObjUpdateMotd", |a| {
                a.uint("ClientId", c).wstr("Motd", &m.text);
            });
            // `ChatSetServerMotd`.
            self.login.motd = m.text.clone();
            self.login.motd_version += 1;
        }
        if f & 0x40 != 0 {
            self.call(117, "SendServerMiscObjUpdateRank", |a| {
                a.uint("ClientId", c)
                    .uint("PlayerId", m.field_24)
                    .int("Rank", i32::from(m.field_2c));
            });
            // The player's own rank is its vibe's too.
            if c == m.field_24
                && let Some(world) = world
            {
                let vibe = self.player_vibe();
                let _ = world
                    .vibes()
                    .0
                    .set_rank(vibe, i32::from(m.field_2c).cast_unsigned());
            }
            self.chat
                .borrow_mut()
                .set_player_rank(m.field_24, u32::from(m.field_2c));
            if self.single_player {
                let rank = i32::from(m.field_2c);
                self.player.story_events.push(StoryEvent::RankUp(rank));
            }
        }
        if f & 0x80 != 0 {
            self.call(119, "SendServerMiscObjUpdateSystem", |a| {
                a.uint("ClientId", c)
                    .uint("PlayerId", m.field_24)
                    .uint("SystemId", m.field_30);
            });
            self.chat
                .borrow_mut()
                .set_player_system(m.field_24, m.field_30);
        }
        if f & 0x100 != 0 {
            self.call(120, "SendServerMiscObjUpdateFormation", |a| {
                a.uint("ClientId", c).begin_array("MemberIds");
                for &id in &m.ids {
                    a.item_uint(id);
                }
                a.end_array();
            });
            self.player.formation.clone_from(&m.ids);
        }
    }

    /// `IClientImpl::SendServerLand` (slot 59, `client_iclient_space.cpp`
    /// 1199-1236; `FServerLandInfo`: the ship, the dock, the base). Without
    /// the ship (any bucket) nothing. With the dock (any bucket): the
    /// player's ship enters the dock's base at once (`EnterBaseFromDock`
    /// with the dock's `DockingPointBaseId`), any other ship is owned by
    /// this connection (`SetOwnerPlayer`, on the shared world's object in
    /// single player). Then the ship's `RequestLand(dock, base)`
    /// ([`Self::request_land`]). Outside single player the ship's
    /// remote-control session ends (`PhySys::RCEnd`).
    fn land(&mut self, world: Option<&mut World>, client_id: u32, info: &Land) {
        let mut bytes = Vec::with_capacity(12);
        for word in [info.field_00, info.field_04, info.field_08] {
            bytes.extend_from_slice(&word.to_le_bytes());
        }
        self.call(59, "SendServerLand", |a| {
            a.uint("ClientId", client_id).bytes("Info", &bytes);
        });
        // The server's unload of the system the player's ship docks out of
        // came just before, and in single player the world handed the ship
        // and its dock over to the client there (O64, D2043), as the
        // reference's client keeps their `CObject`s: their records follow
        // the new handles now, before the landing runs on them.
        if let Some(w) = world.as_deref() {
            for id in [info.field_00, info.field_04] {
                let (Some(new), Some(old)) = (
                    w.held_handle(id),
                    self.objects.find(id, 0).and_then(|(_, o)| o.handle),
                ) else {
                    continue;
                };
                let keys: Vec<_> = self
                    .objects
                    .iter()
                    .filter(|(_, o)| o.handle == Some(old))
                    .map(|(k, _)| k)
                    .collect();
                for key in keys {
                    if let Some(o) = self.objects.get_mut(key) {
                        o.handle = Some(new);
                    }
                }
            }
        }
        let Some((ship_key, ship)) = self.objects.find(info.field_00, 0) else {
            // A landed ship the client does not have: the world lets go of
            // what it held for the client (O64).
            if self.single_player && info.field_00 != self.player.character_id {
                self.declined.push(info.field_00);
            }
            return;
        };
        let ship_handle = ship.handle;
        let is_player = self.player_ship_key() == Some(ship_key);
        let dock = self.objects.find(info.field_04, 0).map(|(_, o)| o.handle);
        // The world keeps the ship for the client past the server's destroy
        // (O64), or will from its next reap on.
        let kept = self.single_player
            && world.as_deref().is_some_and(|w| {
                w.held_handle(info.field_00).is_some() || w.handing_over(info.field_00)
            });
        let mut world = world;
        if let Some(dock_handle) = dock {
            if is_player {
                // The dock narrowed to a `CEqObj` (0x303) with no test; an
                // object without one reads base 0 here.
                let base = dock_handle
                    .and_then(|h| world.as_deref()?.get(h))
                    .and_then(|o| o.equipped.as_deref())
                    .map_or(0, |e| e.docking_point_base);
                self.enter_base_from_dock(base, world.as_deref());
            } else if let (Some(h), Some(w)) = (ship_handle, world.as_deref_mut()) {
                if kept {
                    // The server destroyed the ship right after the landing
                    // (PT127): its behaviour manager goes with the server's
                    // wrapper (`CEqObj::disconnect(IObjRW*)`), and the
                    // client's reference alone keeps the ship, which updates
                    // as one of the player's own until its landing ends.
                    let _ = w.drop_behavior_manager(h);
                    w.client_takes(h);
                }
                if let Some(o) = w.get_mut(h) {
                    o.simple.owner_player = self.login.connection_id;
                }
            }
        }
        // Outside single player the ship no longer follows the server's
        // samples (`PhySys::RCEnd`).
        if !self.single_player
            && let (Some(h), Some(w)) = (ship_handle, world.as_deref_mut())
        {
            w.rc_end(h);
        }
        // `RequestLand` with a dock: `Action_Land` on the ship (the shared
        // world's), then the axis throttle zeroed.
        let shared = world.is_some();
        let mut landing = false;
        if let (Some(Some(dock_handle)), Some(ship), Some(w)) = (dock, ship_handle, world) {
            w.land(ship, dock_handle);
            let _ = w.command(
                ship,
                game_sim::object::Command::SetAxisThrottle(neuron_core::math::Vector::ZERO),
            );
            if w.land_state(ship).is_some() {
                self.lands.push((info.field_00, is_player));
                landing = true;
            }
            // The player's view: the dock's "HPDockCam" 'A' hardpoint.
            if is_player {
                self.docking_camera = Some(w.hardpoint_world(dock_handle, b"HPDockCamA"));
            }
        }
        // The player's landing at a dock found its ship or its dock gone
        // from the shared world: the server's unload of the system the
        // player left took them first (D613) without handing them over (a
        // world without the client's hand-over, O64), where the C++ client
        // keeps its `CObject`s and runs `Action_Land` on them. No landing
        // can run, so the player's ship asks for the land's base at once,
        // as a land without a dock does (PT60, D2043), with no docking
        // camera (PT69: the reference's lands without a dock start none).
        if shared && is_player && dock.is_some() && !landing {
            self.docking_camera = None;
            self.request_land(false, true, info.field_08);
            return;
        }
        if dock.is_none() && !is_player {
            // `Slot15c(true)` (`client_gameobj.cpp:4151`), as a destroy of
            // type 0 has it: the ship goes in the frame's reap.
            if kept {
                self.pending_deaths.push((info.field_00, 0, ship_key));
            } else if let (false, Some(handle)) = (self.single_player, ship_handle) {
                self.deaths.push(crate::destruction::Death {
                    id: info.field_00,
                    destroy_type: 0,
                    key: ship_key,
                    handle,
                });
            } else {
                self.vanished.push(ship_key);
            }
            return;
        }
        self.request_land(dock.is_some(), is_player, info.field_08);
    }

    /// `EnterBaseFromDock(&base)` (`space_state.cpp:716`): the player's base
    /// (`SetPlayerBaseIdbaseline`), its location 0
    /// (`SetPlayerFactionScratchbaseline`) and the space state's next
    /// state 4.
    fn enter_base_from_dock(&mut self, base: u32, world: Option<&World>) {
        self.set_player_base(base, world);
        self.player.space_next_state = 4;
    }

    /// `SetPlayerBaseIdbaseline(base)` and
    /// `SetPlayerFactionScratchbaseline(0)`: the selected character's base
    /// and location, which the base state reads, and for a base the
    /// player's star system, the base's (PT9; see [`set_player_base`]).
    pub fn set_player_base(&mut self, base: u32, world: Option<&World>) {
        if let Some(r) = self.login.selected.as_mut() {
            set_player_base(r, base, world);
            r.location_id = 0;
        }
    }

    /// `FClientShipGameobj::RequestLand(dock, &base)`
    /// (`client_gameobj.cpp:4080`), as far as the client's state goes. With
    /// a dock, the landing action (`Action_Land`, which asks for the base
    /// once its run ends), the zero axis throttle and the player's docking
    /// camera are [`Self::land`]'s; the flag bit 3 of +0x18c is not kept. Without one, the player's ship asks for the base
    /// (an error for base 0, the base asked for anyway:
    /// `SetPendingLandBase`) and the fade cuts to covered
    /// (`SetFadeImmediate(1.0f)`); any other ship goes at once
    /// ([`Self::land`]).
    fn request_land(&mut self, dock: bool, is_player: bool, base: u32) {
        if dock || !is_player {
            return;
        }
        if base == 0 {
            diag::dump(
                DumpFlags::ERROR,
                &format!("{SHIP_CPP}(680) : *** ERROR: Cannot land on BASE_ID_NONE"),
            );
        }
        self.player.pending_land_base = base;
        self.player.fade_immediate = Some(1.0);
    }

    /// `IClientImpl::SendServerSetDirective` (slot 100,
    /// `client_iclient_space.cpp:1771-1874`): with the player's ship, its
    /// behaviour manager takes the directive of the record's kind: 0 a
    /// cancel (`{0, 0, -1}`), 1 a delay (`{1, 0, 0x14}`), 2 a dock
    /// (`{1, 0, 7}`), 3 a follow (`{1, 0, 0x11}`), 4 a goto (`{1, 0, 2}`),
    /// each op built from its default with the record's fields over it; 5
    /// idle (`{1, 0, 6}`, no op), then the current behaviour's throttle 0
    /// and cruise off. Any other kind does nothing. Nothing without a world
    /// or without the ship's manager, which the C++
    /// reads without a test (the ship's slot 92 made it).
    fn set_directive(&mut self, world: Option<&mut World>, client_id: u32, info: &SetDirective) {
        let bytes = args::set_directive(&info.directive);
        self.call(100, "SendServerSetDirective", |a| {
            a.uint("ClientId", client_id).bytes("Info", &bytes);
        });
        let Some(world) = world else {
            self.unported_effect("SendServerSetDirective");
            return;
        };
        let Some(ship) = self
            .objects
            .find(self.player.character_id, 1)
            .and_then(|(_, o)| o.handle)
        else {
            return;
        };
        if world.behavior_manager(ship).is_none() {
            return;
        }
        let d = &info.directive;
        let _ = world.with_behavior_manager(ship, |m, w| match d.field_00 {
            0 => {
                m.set_current_directive(w, ship, [0, 0, -1], Some(&DirectiveOp::Cancel));
            }
            1 => {
                m.set_current_directive(
                    w,
                    ship,
                    [1, 0, 0x14],
                    Some(&DirectiveOp::Delay(d.field_0c)),
                );
            }
            2 => {
                let op = DockOp {
                    dock_object: d.field_10,
                    field_10: u32::from_ne_bytes(d.field_14.to_ne_bytes()),
                    field_14: d.field_08,
                    port: d.field_18,
                    field_1c: d.field_1c,
                    field_20: d.field_20,
                    field_24: d.field_24,
                    ..DockOp::default()
                };
                m.set_current_directive(w, ship, [1, 0, 7], Some(&DirectiveOp::Dock(op)));
            }
            3 => {
                let op = FollowOp {
                    target: d.field_28,
                    distance: d.field_2c,
                    offset: neuron_core::math::Vector::new(
                        d.field_30[0],
                        d.field_30[1],
                        d.field_30[2],
                    ),
                    range: d.field_3c,
                };
                m.set_current_directive(w, ship, [1, 0, 0x11], Some(&DirectiveOp::Follow(op)));
            }
            4 => {
                let mut words_20 = [0; 12];
                for (slot, word) in words_20.iter_mut().zip(d.blocks.iter().flatten()) {
                    *slot = *word;
                }
                let op = GotoOp {
                    kind: d.field_40,
                    destination: neuron_core::math::Vector::new(
                        d.field_44[0],
                        d.field_44[1],
                        d.field_44[2],
                    ),
                    field_1c: d.field_50,
                    words_20,
                    range: d.field_84,
                    field_54: d.field_88,
                    field_58: d.tail[0],
                    field_59: d.tail[1],
                    cruise: d.tail[2],
                    no_cruise: d.tail[3],
                    field_5c: d.field_1c,
                    field_60: d.field_20,
                    field_64: d.field_24,
                    field_6c: d.tail[4],
                    ..GotoOp::default()
                };
                m.set_current_directive(w, ship, [1, 0, 2], Some(&DirectiveOp::Goto(op)));
            }
            5 => {
                m.set_current_directive(w, ship, [1, 0, 6], None);
                m.update_current_behavior(w, ship, PlayerInput::Throttle(0.0));
                m.update_current_behavior_cruise(w, ship, false);
            }
            _ => {}
        });
    }

    /// `PhySys::AnyActive()`: in single player whether the shared world
    /// has a system's physics started (the server's launch loads the
    /// player's system before the client enters space, so the creates of
    /// that frame are made, with their `FClientShipGameobj` draws); without
    /// a world the flag the client's own system entry raised.
    fn physics_any_active(&self, world: Option<&World>) -> bool {
        match world {
            Some(w) => w.physics_any_active(),
            None => self.objects.physics_active,
        }
    }

    /// `GetPlayerObjRW()`'s game object: the player's ship
    /// (`G_PlayerCharacterId` in the ship bucket).
    fn player_ship_key(&self) -> Option<crate::objects::GameobjKey> {
        self.objects
            .find(self.player.character_id, 1)
            .map(|(k, _)| k)
    }

    /// `IClientImpl::SendServerSetMissionMessage` (slot 70):
    /// `StoryStarOnMissionMessage(text, type)`, queued for the client. A
    /// text that does not read as a format string is an empty one.
    fn set_mission_message(&mut self, client_id: u32, m: &SetMissionMessage) {
        self.call(70, "SendServerSetMissionMessage", |a| {
            a.uint("ClientId", client_id)
                .begin_object("Message")
                .str("Text", "present")
                .uint("Type", m.kind)
                .end_object();
        });
        let text = game_sim::protocol::fmtstr::FmtStr::unflatten(&m.text)
            .map(|(f, _)| f)
            .unwrap_or_default();
        self.player
            .story_events
            .push(StoryEvent::Message(text, m.kind));
    }

    /// `IClientImpl::SendServerMissionSaveA` (slot 74): a tail call into
    /// the local server's `MissionSaveB` with the slot's own arguments,
    /// which rpclocal queues as the client's `MISSIONSAVEB` (ch3 0x45,
    /// the mission id only); the server makes the story save. The client
    /// keeps nothing.
    fn mission_save_a(&mut self, client_id: u32, mission_id: u32) {
        self.call(SLOT_MISSION_SAVE_A, "SendServerMissionSaveA", |a| {
            a.uint("ClientId", client_id).uint("MissionId", mission_id);
        });
        self.outbox
            .push(ToServer::Client(ClientMessage::MissionSaveB(
                MissionSaveB { value: mission_id },
            )));
    }

    /// `IClientImpl::SendServerSetStoryCue` (slot 90): `RET 8`, the cue
    /// not read (the reference's shared stub).
    fn set_story_cue(&mut self, client_id: u32, cue_id: u32) {
        self.call(SLOT_SET_STORY_CUE, "SendServerSetStoryCue", |a| {
            a.uint("ClientId", client_id).uint("CueId", cue_id);
        });
    }

    /// `IClientImpl::SendServerRequestReturned` (slot 83; rpclocal widens
    /// the type byte unsigned, the response and the extra byte signed):
    /// nothing without the ship (any bucket); otherwise its
    /// `SendServerRequestReturned` and `FClientShipGameobj::RequestReturned
    /// (type, response, extra)` on the found object: without a pending
    /// request ("stale request detected") nothing more; otherwise the
    /// requesting behaviour hears the answer (its `OnResult`, the world's
    /// `request_returned`, or the maneuver bar's while it holds the
    /// player's ship's callback, [`PlayerState::hud_request`]), and on the
    /// player's ship the docking voice line
    /// goes to the NeuroNet queue ([`dock_voice`]). In single player the
    /// player's ship's requests are the client's (D1292).
    fn request_returned(&mut self, world: Option<&mut World>, client_id: u32, m: &RequestReturned) {
        let request_type = i32::from(m.request_type);
        let response = i32::from(i8::from_ne_bytes([m.response]));
        let extra = i32::from(i8::from_ne_bytes([m.field_26]));
        self.call(SLOT_REQUEST_RETURNED, "SendServerRequestReturned", |a| {
            a.uint("ClientId", client_id)
                .uint("ShipId", m.object_id)
                .int("RequestType", request_type)
                .int("Response", response)
                .int("Extra", extra);
        });
        let Some((_, object)) = self.objects.find(m.object_id, 0) else {
            return;
        };
        // The player's ship's callback is the maneuver bar's while its
        // formation request waits (`HUD_Maneuvers::OnResult`, which the
        // bar runs with its next commands).
        let pending = if m.object_id == self.player.character_id
            && self.player.hud_request.hear(request_type, response, extra)
        {
            Some(false)
        } else {
            object
                .handle
                .zip(world)
                .and_then(|(h, w)| w.request_returned(h, request_type, response, extra))
        };
        if pending.is_none() {
            neuron_core::diag::dump(
                neuron_core::diag::DumpFlags::WARNING,
                "Client\\space\\ship.cpp(2147) : *** WARNING: stale request detected",
            );
            return;
        }
        if m.object_id != self.player.character_id {
            return;
        }
        if let Some(voice) = dock_voice(request_type, response) {
            self.player
                .nn_voice_requests
                .push((neuron_core::id::create_id(voice), false));
        }
    }

    /// `IClientImpl::SendServerFormationUpdate` (slot 121): with the
    /// player's ship (`GetPlayerObjRW`), its `set_formation_leader` with
    /// the leader's object (any bucket; none for an id not found) and its
    /// `set_formation_offset`: the ship's `CShip` (narrowed with no test)
    /// watches the leader (`+0x1b8`) and takes the offset (`+0x1c0`). In
    /// single player the ship is the shared world's, which
    /// [`crate::player_behavior::formation_members`] reads.
    fn formation_update(&mut self, world: Option<&mut World>, client_id: u32, m: &FormationUpdate) {
        self.call(SLOT_FORMATION_UPDATE, "SendServerFormationUpdate", |a| {
            a.uint("ClientId", client_id)
                .uint("LeaderId", m.leader_id)
                .float_array("Offset", &m.offset);
        });
        let Some(player) = self.player_ship_key() else {
            return;
        };
        let ship = self.objects.get(player).and_then(|o| o.handle);
        let leader = self
            .objects
            .find(m.leader_id, 0)
            .and_then(|(_, o)| o.handle);
        let [x, y, z] = m.offset;
        if let Some(s) = ship
            .and_then(|h| world?.get_mut(h))
            .and_then(|o| o.as_ship_mut())
        {
            s.formation_leader = leader;
            s.formation_offset = neuron_core::math::Vector::new(x, y, z);
        }
    }

    /// `IClientImpl::SendServerSetShipArch` (slot 21):
    /// `SetPlayerShipArchetypeIdbaseline` (`character_select_equip.cpp:315-345`).
    /// An unchanged archetype changes nothing; a new one is the player's,
    /// and the player's collision groups (`G_PlayerCollisionGroups`, kept
    /// in the selected character's record as slot 23 keeps them) are
    /// cleared and, for a real id, refilled with the archetype's groups at
    /// full health (`get_undamaged_collision_group_list`), or an error
    /// reported when it has none. The archetypes are the session's data
    /// (the shared world's); without it the groups are left. The Gf ship
    /// then takes the player's list and the archetype, and its model is
    /// built again.
    fn set_ship_arch(&mut self, world: Option<&World>, client_id: u32, arch: u32) {
        self.call(21, "SendServerSetShipArch", |a| {
            a.uint("ClientId", client_id).uint("ShipArchId", arch);
        });
        if self.player.ship_arch == arch {
            return;
        }
        self.player.ship_arch = arch;
        let equipment = Some(self.player.equipment.clone());
        self.player
            .tell_gf_ship(player_equipment::GfShipCall::Rebuild {
                ship: Some(arch),
                equipment,
            });
        let Some(world) = world else {
            return;
        };
        let mut groups = Vec::new();
        if arch & 0x3fff_ffff != 0 {
            match world.data().archetypes.ships.get(&arch) {
                Some(ship) => groups.extend(ship.eq_obj.collision_groups.iter().map(|g| {
                    game_sim::protocol::records::CollisionGroup {
                        id: g.id,
                        health: 1.0,
                    }
                })),
                None => neuron_core::diag::dump(
                    neuron_core::diag::DumpFlags::ERROR,
                    &format!(
                        "Client\\nn\\Player.cpp(174) : *** ERROR: Error retrieving ship type {arch}"
                    ),
                ),
            }
        }
        if let Some(record) = self.login.selected.as_mut() {
            record.collision_groups = groups;
        }
    }

    /// `IClientImpl::SendServerSetEquipment` (slot 24): the player's
    /// equipment, rebuilt as rpclocal's receiver rebuilds the
    /// `EquipDescVector` (`RpcEquipVectorFromHandle`).
    fn set_equipment(&mut self, client_id: u32, records: Vec<EquipRecord>) {
        self.call(24, "SendServerSetEquipment", |a| {
            a.uint("ClientId", client_id);
            args::equip_desc_vector(a, "Equipment", &records);
        });
        self.player.sync_equipment(records);
    }

    /// `IClientImpl::SendServerSetCargo` (slot 25): logged; the C++ handler
    /// returns at once (`client_iclient_space.cpp:151`).
    fn set_cargo(&mut self, client_id: u32, records: &[EquipRecord]) {
        self.call(25, "SendServerSetCargo", |a| {
            a.uint("ClientId", client_id);
            args::equip_desc_vector(a, "Cargo", records);
        });
    }

    /// `IClientImpl::SendServerSetAddItem` (slot 26): the item rpclocal
    /// builds (`DeliverSetAddItem`: the id's low word, the cargo bay for no
    /// hardpoint, a mission's item marked) added to the player's list
    /// (`AddPlayerEquipbaseline`), folded by the goods' `arch_is_combinable`.
    fn set_add_item(&mut self, world: Option<&World>, client_id: u32, info: &SetAddItem) {
        let item = EquipRecord {
            count: info.count,
            health: info.health,
            arch_id: info.arch_id,
            id: (info.id & 0xffff) as u16,
            equipped: info.equipped,
            field_0f: u8::from(info.mission != 0),
            hardpoint: info.hardpoint.clone(),
        };
        let add_result = info.field_0c as i32;
        self.call(26, "SendServerSetAddItem", |a| {
            a.uint("ClientId", client_id).int("AddResult", add_result);
            args::equip_desc(a, "Item", &item, info.mission != 0);
        });
        let combinable = |arch: u32| world.is_some_and(|w| w.data().goods.arch_is_combinable(arch));
        self.player.add_equipment(&item, &combinable);
    }

    /// `IClientImpl::SendServerSetRemoveItem` (slot 27): rpclocal's
    /// arguments (`DeliverSetRemoveItem`: the result from `+0x08`, the id's
    /// low word from `+0x00`, the count from `+0x04`), the item taken from
    /// the player's list (`RemovePlayerEquipbaseline`).
    fn set_remove_item(&mut self, client_id: u32, info: &SetRemoveItem) {
        let remove_result = info.field_08 as i32;
        let id = (info.field_00 & 0xffff) as u16;
        let count = info.field_04 as i32;
        self.call(27, "SendServerSetRemoveItem", |a| {
            a.uint("ClientId", client_id)
                .int("RemoveResult", remove_result)
                .uint("ItemId", u32::from(id))
                .int("Count", count);
        });
        self.player.remove_equipment(id, count);
    }

    /// `IClientImpl::SendServerSetCash` (slot 77): `SetPlayerCreditsbaseline(cash, 0)`,
    /// which plays the UI sound slot 0x26 when the amount grows (signed).
    fn set_cash(&mut self, client_id: u32, cash: u32) {
        self.call(77, "SendServerSetCash", |a| {
            a.uint("ClientId", client_id).int("Cash", cash as i32);
        });
        if (cash as i32) > (self.player.credits as i32) {
            self.player.ui_sound_slots.push(CASH_SOUND_SLOT);
        }
        self.player.credits = cash;
    }

    /// `IClientImpl::SendServerSetStartRoom` (slot 28).
    fn set_start_room(&mut self, client_id: u32, base: u32, room: u32) {
        self.call(28, "SendServerSetStartRoom", |a| {
            a.uint("ClientId", client_id)
                .uint("BaseId", base)
                .uint("RoomId", room);
        });
        self.player.start_room = Some((base, room));
        self.location.set_base_start_location(base, room);
    }

    /// The gameflow slots 29 to 45: each logged with the C++ proxy's
    /// arguments and handed to the base's location.
    fn gameflow(&mut self, c: u32, m: ServerMessage) {
        use ServerMessage as M;
        match &m {
            M::GfDestroyCharacter(p) => self.call(29, "SendServerGFDestroyCharacter", |a| {
                a.uint("ClientId", c)
                    .uint("RoomId", p.field_00)
                    .uint("Key", p.field_04);
            }),
            M::GfUpdateChar(p) => self.call(30, "SendServerGFUpdateChar", |a| {
                a.uint("ClientId", c)
                    .bytes("Data", &p.data)
                    .uint("Size", block_size(&p.data));
            }),
            M::GfCompleteCharList(p) => self.call(31, "SendServerGFCompleteCharList", |a| {
                a.uint("ClientId", c).uint("RoomId", p.value);
            }),
            M::GfScriptBehavior(p) => self.call(32, "SendServerGFScriptBehavior", |a| {
                a.uint("ClientId", c)
                    .bytes("Data", &p.data)
                    .uint("Size", block_size(&p.data));
            }),
            M::GfDestroyScriptBehavior(p) => {
                self.call(33, "SendServerGFDestroyScriptBehavior", |a| {
                    a.uint("ClientId", c)
                        .uint("RoomId", p.field_00)
                        .uint("BehaviorId", p.field_04);
                });
            }
            M::GfCompleteScriptBehaviorList(p) => {
                self.call(34, "SendServerGFCompleteScriptBehaviorList", |a| {
                    a.uint("ClientId", c).uint("RoomId", p.value);
                });
            }
            M::GfUpdateAmbientScript(p) => self.call(35, "SendServerGFUpdateAmbientScript", |a| {
                a.uint("ClientId", c)
                    .bytes("Data", &p.data)
                    .uint("Size", block_size(&p.data));
            }),
            M::GfDestroyAmbientScript(p) => {
                self.call(36, "SendServerGFDestroyAmbientScript", |a| {
                    a.uint("ClientId", c)
                        .uint("RoomId", p.field_00)
                        .uint("Key", p.field_04);
                });
            }
            M::GfCompleteAmbientScriptList(p) => {
                self.call(37, "SendServerGFCompleteAmbientScriptList", |a| {
                    a.uint("ClientId", c).uint("RoomId", p.value);
                });
            }
            M::GfDestroyMissionComputer(p) => {
                self.call(38, "SendServerGFDestroyMissionComputer", |a| {
                    a.uint("ClientId", c)
                        .uint("BaseId", p.field_00)
                        .uint("Key", p.field_04);
                });
            }
            M::GfUpdateMissionComputer(p) => {
                self.call(39, "SendServerGFUpdateMissionComputer", |a| {
                    a.uint("ClientId", c)
                        .bytes("Data", &p.data)
                        .uint("Size", block_size(&p.data));
                });
            }
            M::GfCompleteMissionComputerList(p) => {
                self.call(40, "SendServerGFCompleteMissionComputerList", |a| {
                    a.uint("ClientId", c).uint("BaseId", p.value);
                });
            }
            M::GfMissionVendorAcceptance(p) => {
                self.call(41, "SendServerGFMissionVendorAcceptance", |a| {
                    a.uint("ClientId", c)
                        .bytes("Data", &p.data)
                        .uint("Size", block_size(&p.data));
                });
            }
            M::GfMissionVendorWhyEmpty(p) => {
                self.call(42, "SendServerGFMissionVendorWhyEmpty", |a| {
                    a.uint("ClientId", c).uint("Reason", u32::from(p.value));
                });
            }
            M::GfDestroyNewsBroadcast(p) => {
                self.call(43, "SendServerGFDestroyNewsBroadcast", |a| {
                    a.uint("ClientId", c)
                        .uint("BaseId", p.field_00)
                        .uint("Key", p.field_04);
                });
            }
            M::GfUpdateNewsBroadcast(p) => self.call(44, "SendServerGFUpdateNewsBroadcast", |a| {
                a.uint("ClientId", c)
                    .bytes("Data", &p.data)
                    .uint("Size", block_size(&p.data));
            }),
            M::GfCompleteNewsBroadcastList(p) => {
                self.call(45, "SendServerGFCompleteNewsBroadcastList", |a| {
                    a.uint("ClientId", c).uint("BaseId", p.value);
                });
            }
            _ => {}
        }
        self.location_forward(&m);
    }

    /// `IClientImpl::SendServerSetMusic` (slot 122): the system's music
    /// override, which the space frame hands to the music state before its
    /// update (`StarSysSetMusicOverride`).
    fn set_music(&mut self, client_id: u32, m: SetMusic) {
        self.call(SLOT_SET_MUSIC, "SendServerSetMusic", |a| {
            a.uint("ClientId", client_id)
                .uint("SpaceMusic", m.field_20)
                .uint("DangerMusic", m.field_24)
                .uint("BattleMusic", m.field_28)
                .uint("OverrideMusic", m.field_2c)
                .bool("bFlag", m.field_30 != 0)
                .float("Fade", m.field_34);
        });
        self.player.music.push(MusicCommand::Set(m));
    }

    /// `IClientImpl::SendServerCancelMusic` (slot 123):
    /// `StarSysClearMusicOverride`, which the space frame hands to the
    /// music state with the overrides (`MusicCommand::Cancel`).
    fn cancel_music(&mut self, client_id: u32) {
        self.call(123, "SendServerCancelMusic", |a| {
            a.uint("ClientId", client_id);
        });
        self.player.music.push(MusicCommand::Cancel);
    }

    /// `IClientImpl::SendCommonGoTradeLane` (slot 6),
    /// `TradeLaneIClientGoTradelane` (`tradelane_fx.cpp:1469-1495`): the
    /// player's behaviour manager hears the ship enter the lane (the type-4
    /// event: entering, the fast exit, no speed, the ship and both rings),
    /// the ship uses the lane (`CShip::use_tradelane(true)`) and, with the
    /// ship and both rings found, the lane's start command
    /// ([`crate::tradelane::TradeLanes::start_command`]). Without a world
    /// the effect is counted as unported.
    fn go_trade_lane(&mut self, world: Option<&mut World>, client_id: u32, info: &GoTradeLane) {
        let bytes = args::go_trade_lane(info);
        self.call(6, "SendCommonGoTradeLane", |a| {
            a.uint("ClientId", client_id).bytes("Info", &bytes);
        });
        let Some(world) = world else {
            self.unported_effect("SendCommonGoTradeLane");
            return;
        };
        let event = LaneEvent {
            entering: true,
            exit_requested: false,
            fast_exit: info.field_0c != 0,
            speed: 0.0,
            ship: info.object_id,
            entrance: info.tradelane_ring1,
            exit: info.tradelane_ring2,
        };
        self.notify_player_behavior(world, &event);
        let ship = self
            .objects
            .find(info.object_id, 1)
            .map(|(k, o)| (k, o.handle));
        if let Some((_, Some(h))) = ship {
            world.use_tradelane(h, true);
        }
        let ring1 = self.objects.find(info.tradelane_ring1, 2).map(|(k, _)| k);
        let ring2 = self.objects.find(info.tradelane_ring2, 2).map(|(k, _)| k);
        if let (Some((ship, _)), Some(ring1), Some(ring2)) = (ship, ring1, ring2) {
            let view = crate::tradelane::LaneView {
                world: &*world,
                objects: &self.objects,
                player: self.player_ship_key(),
            };
            let _ = self
                .lanes
                .start_command(&view, ring1, ring2, ship, info.field_0c != 0);
        }
    }

    /// `IClientImpl::SendCommonStopTradeLane` (slot 7),
    /// `TradeLaneIClientStopTradelane(ship, entrance)`
    /// (`tradelane_fx.cpp:1497-1519`): the player's behaviour manager hears
    /// the ship leave the lane (the type-4 event with the ship and the
    /// entrance ring); then, with the ship found, it stops using the lane
    /// (`use_tradelane(false)`) and leaves its ring
    /// ([`crate::tradelane::TradeLanes::ship_stop`]). Without a world the
    /// effect is counted as unported.
    fn stop_trade_lane(&mut self, world: Option<&mut World>, client_id: u32, info: &StopTradeLane) {
        self.call(7, "SendCommonStopTradeLane", |a| {
            a.uint("ClientId", client_id)
                .uint("ShipId", info.ship_id)
                .uint("TradelaneRing1", info.tradelane_ring1)
                .uint("TradelaneRing2", info.tradelane_ring2);
        });
        let Some(world) = world else {
            self.unported_effect("SendCommonStopTradeLane");
            return;
        };
        let event = LaneEvent {
            ship: info.ship_id,
            entrance: info.tradelane_ring1,
            ..LaneEvent::default()
        };
        self.notify_player_behavior(world, &event);
        let Some((ship, handle)) = self
            .objects
            .find(info.ship_id, 1)
            .map(|(k, o)| (k, o.handle))
        else {
            return;
        };
        if let Some(h) = handle {
            world.use_tradelane(h, false);
        }
        let view = crate::tradelane::LaneView {
            world: &*world,
            objects: &self.objects,
            player: self.player_ship_key(),
        };
        self.lanes.ship_stop(&view, ship);
    }

    /// `TlNotifyPlayerBehavior`: the type-4 event to the behaviour manager
    /// of the player's ship, nothing without the ship or a manager.
    fn notify_player_behavior(&self, world: &mut World, event: &LaneEvent) {
        let player = self
            .player_ship_key()
            .and_then(|k| self.objects.get(k))
            .and_then(|o| o.handle);
        if let Some(h) = player {
            world.lane_event(h, event);
        }
    }

    /// `IClientImpl::SendServerActivateObject` (slot 56),
    /// `TradeLaneSPObjActivate(object, activate, ship)`
    /// (`tradelane_fx.cpp:1447-1467`): an object not found is reported; a
    /// solar runs `TradeLaneClientSolarActivate` (a lane ring's side
    /// command, [`crate::tradelane::TradeLanes::ring_side_command`], then
    /// outside single player `CSolar::activate` on the client's own solar:
    /// its gate or its dock opens or closes); a ship is reported as the
    /// combat mode no longer supported.
    fn activate_object(
        &mut self,
        world: Option<&mut World>,
        client_id: u32,
        info: &ActivateObject,
    ) {
        let bytes = args::activate_object(info);
        self.call(56, "SendServerActivateObject", |a| {
            a.uint("ClientId", client_id).bytes("Info", &bytes);
        });
        let found = self
            .objects
            .find(info.object_id, 0)
            .map(|(k, o)| (k, o.kind, o.handle));
        let Some((key, kind, handle)) = found else {
            diag::dump(
                DumpFlags::WARNING,
                &format!(
                    "{ICLIENT_S_CPP}(1520) : *** WARNING: SPObjActivate failed... probably \
                     jump-gate in old system closing?\n"
                ),
            );
            return;
        };
        match kind {
            ClientObjectKind::Solar => {
                let activate = info.activate != 0;
                let Some(world) = world else {
                    self.unported_effect("SendServerActivateObject");
                    return;
                };
                if handle.is_some_and(|h| world.is_lane_ring(h)) {
                    let view = crate::tradelane::LaneView {
                        world: &*world,
                        objects: &self.objects,
                        player: self.player_ship_key(),
                    };
                    self.lanes
                        .ring_side_command(&view, key, info.field_08, activate);
                }
                if !self.single_player
                    && let Some(h) = handle
                {
                    let _ = world.activate_object(h, activate, info.field_08);
                }
            }
            ClientObjectKind::Ship => diag::dump(
                DumpFlags::ERROR,
                &format!(
                    "{ICLIENT_S_CPP}(1512) : *** ERROR: Combat mode no longer supported! \
                     (Ignorable)"
                ),
            ),
            _ => {}
        }
    }

    /// `IClientImpl::SendServerPlaySoundEffect` (slot 124): the sound
    /// archetype played; queued for the client, which has the sounds and
    /// plays it right after the delivery.
    fn play_sound_effect(&mut self, client_id: u32, sound: u32) {
        self.call(SLOT_PLAY_SOUND_EFFECT, "SendServerPlaySoundEffect", |a| {
            a.uint("ClientId", client_id).uint("SoundId", sound);
        });
        self.player.sound_effects.push(sound);
    }

    /// `IClientImpl::SendServerSetHullStatus` (slot 22):
    /// `SetPlayerHealthScalebaseline`. The port keeps the player's health
    /// scale in the selected character's record, where the character
    /// select put it and the ship's spawn reads it (`G_PlayerHealthScale`);
    /// without a selected character there is nothing to keep it in.
    fn set_hull_status(&mut self, client_id: u32, hull_status: f32) {
        self.call(22, "SendServerSetHullStatus", |a| {
            a.uint("ClientId", client_id)
                .float("HullStatus", hull_status);
        });
        if let Some(record) = self.login.selected.as_mut() {
            record.hull_status = hull_status;
        }
    }

    /// `IClientImpl::SendServerSetCollisionGroups` (slot 23):
    /// `SyncPlayerCollisionGroupListbaseline`, the list replaced (in the
    /// selected character's record, as for slot 22), the generation
    /// counted and the Gf ship's model built again
    /// (`FObjectShip::RebuildModel`).
    fn set_collision_groups(&mut self, client_id: u32, m: SetCollisionGroups) {
        self.call(23, "SendServerSetCollisionGroups", |a| {
            a.uint("ClientId", client_id).begin_array("Groups");
            for g in &m.groups {
                a.begin_array_item()
                    .item_uint(u32::from(g.id))
                    .item_float(g.health)
                    .end_array();
            }
            a.end_array();
        });
        if let Some(record) = self.login.selected.as_mut() {
            record.collision_groups = m.groups;
        }
        self.player.collision_generation = self.player.collision_generation.wrapping_add(1);
        self.player
            .tell_gf_ship(player_equipment::GfShipCall::Rebuild {
                ship: None,
                equipment: None,
            });
    }

    /// `IClientImpl::SendServerSetNumKills` (slot 78),
    /// `SendServerSetMissionSuccesses` (79) and
    /// `SendServerSetMissionFailures` (80): the player's count stored.
    fn set_stat(&mut self, client_id: u32, stat: Stat, value: u32) {
        let (slot, method, arg) = match stat {
            Stat::Kills => (78, "SendServerSetNumKills", "NumKills"),
            Stat::MissionSuccesses => (79, "SendServerSetMissionSuccesses", "NumSuccesses"),
            Stat::MissionFailures => (80, "SendServerSetMissionFailures", "NumFailures"),
        };
        self.call(slot, method, |a| {
            a.uint("ClientId", client_id).int(arg, value.cast_signed());
        });
        let field = match stat {
            Stat::Kills => &mut self.player.num_kills,
            Stat::MissionSuccesses => &mut self.player.mission_successes,
            Stat::MissionFailures => &mut self.player.mission_failures,
        };
        *field = value;
    }

    /// `IClientImpl::SendServerAdjustAttitude` (slot 67):
    /// `Reputation::Vibe::AdjustAttitude(vibe, player vibe, change)` on the
    /// session's vibes. No server path sends it (the server's `SetAttitude`
    /// notifies with slot 66). Without a world the effect is counted as
    /// unported.
    fn adjust_attitude(&mut self, world: Option<&mut World>, client_id: u32, m: &AdjustAttitude) {
        let mut info = m.field_00.to_le_bytes().to_vec();
        info.extend_from_slice(&m.field_04.to_bits().to_le_bytes());
        self.call(67, "SendServerAdjustAttitude", |a| {
            a.uint("ClientId", client_id).bytes("Info", &info);
        });
        let Some(world) = world else {
            self.unported_effect("SendServerAdjustAttitude");
            return;
        };
        let (vibes, rep) = world.vibes();
        vibes.adjust_attitude(
            m.field_00.cast_signed(),
            self.player_vibe(),
            m.field_04,
            rep,
        );
    }

    /// `IClientImpl::SendServerSetGroupFeelings` (slot 82):
    /// `Reputation::set(name, relations)` on the session's reputation. No
    /// server path sends it. The record's name is the 16-byte field the
    /// receiver fills, the count a byte. Without a world the effect is
    /// counted as unported.
    fn set_group_feelings(
        &mut self,
        world: Option<&mut World>,
        client_id: u32,
        m: &SetGroupFeelings,
    ) {
        let mut name = [0u8; 0x10];
        let text = neuron_core::hash::c_str(&m.name);
        let n = text.len().min(0xf);
        name[..n].copy_from_slice(&text[..n]);
        self.call(82, "SendServerSetGroupFeelings", |a| {
            a.uint("ClientId", client_id)
                .begin_object("Info")
                .bytes("Name", &name)
                .uint("RelationCount", u32::from(m.relations.len() as u8))
                .begin_array("Relations");
            for r in m
                .relations
                .iter()
                .take(usize::from(m.relations.len() as u8))
            {
                a.begin_array_item()
                    .item_uint(r.group_id)
                    .item_float(r.feeling)
                    .end_array();
            }
            a.end_array().end_object();
        });
        let Some(world) = world else {
            self.unported_effect("SendServerSetGroupFeelings");
            return;
        };
        let count = usize::from(m.relations.len() as u8);
        let relations = m.relations.iter().take(count);
        let relations: Vec<_> = relations
            .map(|r| game_sim::data::reputation::Relation {
                group_id: r.group_id,
                feeling: r.feeling,
            })
            .collect();
        world.reputation_mut().set(&text[..n], &relations);
    }

    /// `IClientImpl::SendServerCfgInterfaceNotification` (slot 76): the
    /// parameter, read as float bits, kept for the target window
    /// (`MakeId("target_window")`) or the status window
    /// (`MakeId("status_window")`); any other type is ignored. The record
    /// is the 12-byte block (type, parameter, enable byte); the server
    /// leaves its three pad bytes unwritten, which the port's record
    /// writes as zeros.
    fn cfg_interface_notification(&mut self, client_id: u32, m: &CfgInterfaceNotification) {
        let mut info = m.notif_type.to_le_bytes().to_vec();
        info.extend_from_slice(&m.param.to_le_bytes());
        info.extend_from_slice(&[m.enable, 0, 0, 0]);
        self.call(76, "SendServerCfgInterfaceNotification", |a| {
            a.uint("ClientId", client_id).bytes("Info", &info);
        });
        let value = f32::from_bits(m.param);
        if m.notif_type == u32::from(neuron_core::id::make_id(b"target_window")) {
            self.player.target_window_value = value;
        } else if m.notif_type == u32::from(neuron_core::id::make_id(b"status_window")) {
            self.player.status_window_value = value;
        }
    }

    /// `IClientImpl::SendCommonPopUpDialog` (slot 95):
    /// `NnMissionMessagePopUp(title, text, buttons)`, queued for the
    /// client. A block that does not read as a string is an empty one.
    fn pop_up_dialog(&mut self, client_id: u32, m: &PopUpDialog) {
        self.call(95, "SendCommonPopUpDialog", |a| {
            a.uint("ClientId", client_id)
                .str("Title", "present")
                .str("Text", "present")
                .uint("Buttons", m.field_10);
        });
        let read = |bytes: &[u8]| FmtStr::unflatten(bytes).map(|(f, _)| f).unwrap_or_default();
        self.player
            .pop_ups
            .push((read(&m.data_a), read(&m.data_b), m.field_10));
    }

    /// `IClientImpl::SendServerScanNotify` (slot 109): with the player's
    /// ship, `NnMissionMessageShowScanNotice(scanner, good)`, queued for
    /// the client.
    fn scan_notify(&mut self, client_id: u32, scanner: u32, good: u32) {
        self.call(109, "SendServerScanNotify", |a| {
            a.uint("ClientId", client_id)
                .uint("ScannerId", scanner)
                .uint("GoodId", good);
        });
        if self.objects.find(self.player.character_id, 1).is_some() {
            self.player.scan_notices.push((scanner, good));
        }
    }

    /// `IClientImpl::SendServerRemoteObjectCargoUpdate` (slot 85): the
    /// object's cargo synced to the list (`CEqObj::sync_cargo`) when it is
    /// a ship; the flag is not read. In single player the object is the
    /// shared world's, whose cargo the server synced before it sent this,
    /// so the call changes nothing; on a remote server it is the client's
    /// own.
    fn remote_object_cargo_update(
        &mut self,
        world: Option<&mut World>,
        client_id: u32,
        m: &RemoteObjectCargoUpdate,
    ) {
        self.call(85, "SendServerRemoteObjectCargoUpdate", |a| {
            a.uint("ClientId", client_id).uint("ObjectId", m.object_id);
            args::equip_desc_vector(a, "Cargo", &m.records);
            a.uint("Flag", u32::from(m.flag));
        });
        let object = self.objects.find(m.object_id, 0);
        if !self.single_player
            && let Some(h) = object.and_then(|(_, o)| o.handle)
            && let Some(world) = world
            && world.get(h).is_some_and(|o| o.as_ship().is_some())
        {
            let cargo = own_objects::descriptions(world, &m.records);
            world.sync_cargo(h, &cargo);
        }
    }

    /// `IClientImpl::SendServerObjectCargoUpdate` (slot 86): outside single
    /// player the client's own object's cargo item first; then,
    /// for the player's ship (`IsPlayerShipId`), the player's own item: a
    /// new one added, one with a count changed (`ModifyPlayerEquipbaseline`
    /// in the bay, not mounted), one with none left removed. The record
    /// carries no hardpoint: the item is the bay's (`BAY`, an empty name
    /// here), as the server's cargo items are.
    fn object_cargo_update(
        &mut self,
        mut world: Option<&mut World>,
        client_id: u32,
        m: &ObjectCargoUpdate,
    ) {
        let count = i32::from(m.count);
        self.call(86, "SendServerObjectCargoUpdate", |a| {
            a.uint("ClientId", client_id)
                .uint("ObjectId", m.object_id)
                .begin_object("Item")
                .uint("Cached", 0)
                .uint("Id", u32::from(m.equip_id))
                .uint("ArchId", m.arch_id)
                .str_bytes("Hardpoint", b"BAY")
                .uint("bEquipped", 0)
                .float("Health", m.status)
                .int("Count", count)
                .bool("bMission", m.mission != 0)
                .uint("Owner", 0)
                .end_object();
        });
        let object = self.objects.find(m.object_id, 0);
        if !self.single_player
            && let Some(h) = object.and_then(|(_, o)| o.handle)
            && let Some(world) = world.as_deref_mut()
        {
            let item = own_objects::cargo_item(world, m);
            world.client_update_cargo(h, &item);
        }
        let world = world.as_deref();
        let ship = self.player.character_id;
        if m.object_id & 0x3fff_ffff == 0 || m.object_id != ship {
            return;
        }
        let combinable = |arch: u32| world.is_some_and(|w| w.data().goods.arch_is_combinable(arch));
        if !self.player.equipment.iter().any(|e| e.id == m.equip_id) {
            let desc = EquipRecord {
                count,
                health: m.status,
                arch_id: m.arch_id,
                id: m.equip_id,
                field_0f: u8::from(m.mission != 0),
                ..EquipRecord::default()
            };
            self.player.add_equipment(&desc, &combinable);
            return;
        }
        if count > 0 {
            self.player
                .modify_equipment(m.equip_id, b"", count, m.status, 0, &combinable);
            return;
        }
        self.player.remove_equipment(m.equip_id, -1);
    }

    /// `IClientImpl::SendCommonSetTarget` (slot 4): nothing without the
    /// object. The target goes to the object (`set_target` for the root: a
    /// ship's, or a seeking missile's; `slot_44` for a gun's). In single
    /// player the object is the shared world's, where the server set the
    /// same target before it sent this, so the call changes nothing. The
    /// ids are kept (`Slot1a8`), for a target the client gets to know later
    /// ([`Self::apply_sub_target`]).
    fn set_target(&mut self, world: Option<&mut World>, client_id: u32, info: &SetTarget) {
        let bytes = args::set_target(info);
        self.call(SLOT_SET_TARGET, "SendCommonSetTarget", |a| {
            a.uint("ClientId", client_id).bytes("Info", &bytes);
        });
        let handle = |id| self.objects.find(id, 0).and_then(|(_, o)| o.handle);
        let (Some(h), Some(world), false) = (handle(info.object_id), world, self.single_player)
        else {
            return;
        };
        let target = handle(info.target_id);
        let sub = info.target_sub_obj_id;
        self.sub_targets
            .insert((info.object_id, info.sub_obj_id), (info.target_id, sub));
        if info.sub_obj_id != game_sim::equip::SUBOBJ_ID_NONE {
            world.gun_set_target(h, info.sub_obj_id, target, sub);
            return;
        }
        match world.get_mut(h).map(|o| &mut o.data) {
            Some(game_sim::object::KindData::Guided(g)) if g.seeker != 0 => {
                (g.target, g.sub_target) = (target, sub);
            }
            Some(game_sim::object::KindData::Ship(_)) => {
                let _ = world.command(h, game_sim::object::Command::SetTarget(target, sub));
            }
            _ => {}
        }
    }

    /// `FClientEquippedObj::ApplySubTarget(gun)`, before a remote shot of
    /// the gun of `object`: it locks the target the server last gave it,
    /// when the client knows that one.
    pub fn apply_sub_target(&self, world: &mut World, object: u32, gun: u16) {
        let Some(&(target, sub)) = self.sub_targets.get(&(object, gun)) else {
            return;
        };
        let handle = |id| self.objects.find(id, 0).and_then(|(_, o)| o.handle);
        if let (Some(h), Some(target)) = (handle(object), handle(target)) {
            world.gun_set_target(h, gun, Some(target), sub);
        }
    }

    /// `IClientImpl::SendCommonJettisonCargo` (slot 8): the ship's cargo
    /// item loses the count (`FClientShipGameobj::slot_38`), and its bay
    /// opens for it ([`Self::open_bays`]); for the player's ship the
    /// player's item too.
    fn jettison_cargo(&mut self, world: Option<&mut World>, client_id: u32, info: &JettisonCargo) {
        let bytes = args::jettison_cargo(info);
        self.call(8, "SendCommonJettisonCargo", |a| {
            a.uint("ClientId", client_id).bytes("Info", &bytes);
        });
        let object = self.objects.find(info.object_id, 0);
        if let (Some(h), Some(world)) = (object.and_then(|(_, o)| o.handle), world)
            && world.get(h).is_some_and(|o| o.as_ship().is_some())
            && world.remove_cargo(h, info.item_id, info.count)
        {
            let opening = world.open_bay(h);
            let (left, count) = self.open_bays.entry(info.object_id).or_insert((0.0, 0));
            let clearance = f64::from(game_sim::object::ship::JETTISON_CLEARANCE_TIME);
            #[allow(clippy::cast_possible_truncation)]
            {
                *left = ((opening + clearance) + f64::from(*left)) as f32;
            }
            *count += 1;
        }
        if info.object_id == self.player.character_id {
            self.player
                .remove_equipment(info.item_id, info.count.cast_signed());
        }
    }

    /// `IClientImpl::SendCommonFireWeapon` (slot 0): the object's
    /// `IObjAffect` slot 13 (`slot_34`) with the hardpoints and the target,
    /// nothing without the object. The shot is queued for the space frame,
    /// which runs it as the client's side of another source's shot
    /// (`CliShipFireWeapons` with source 0: the launchers' effects and fire
    /// sounds, [`crate::space_state::remote_fire`]).
    fn fire_weapon(&mut self, client_id: u32, info: &FireWeapon) {
        self.call(SLOT_FIRE_WEAPON, "SendCommonFireWeapon", |a| {
            a.uint("ClientId", client_id);
            args::fire_weapon(a, "Info", info);
        });
        if self.objects.find(info.object_id, 0).is_some() {
            self.remote_fires.push(info.clone());
        }
    }

    /// `IClientImpl::SendCommonActivateCruise` (slot 2): the ship's
    /// `IObjAffect` slot 20 (`slot_50`) with the two bytes, nothing without
    /// the ship. In single player the ship is the shared world's, whose
    /// engine the server set before it sent this.
    fn activate_cruise(
        &mut self,
        world: Option<&mut World>,
        client_id: u32,
        info: &ActivateCruise,
    ) {
        let bytes = args::activate_cruise(info);
        self.call(SLOT_ACTIVATE_CRUISE, "SendCommonActivateCruise", |a| {
            a.uint("ClientId", client_id).bytes("Info", &bytes);
        });
        let object = self.objects.find(info.object_id, 1);
        if !self.single_player
            && let (Some(h), Some(world)) = (object.and_then(|(_, o)| o.handle), world)
        {
            remote_equip::engage_cruise(world, h, info.active != 0, info.field_05 != 0);
        }
    }

    /// `IClientImpl::SendCommonActivateThrusters` (slot 3): the ship's
    /// `IObjAffect` slot 21 (`slot_54`) with the active byte, nothing
    /// without the ship. In single player the ship is the shared world's,
    /// whose thrusters the server set before it sent this; the client's
    /// thruster effects read them from the world.
    fn activate_thrusters(
        &mut self,
        world: Option<&mut World>,
        client_id: u32,
        info: &ActivateThrusters,
    ) {
        let bytes = args::activate_thrusters(info);
        self.call(
            SLOT_ACTIVATE_THRUSTERS,
            "SendCommonActivateThrusters",
            |a| {
                a.uint("ClientId", client_id).bytes("Info", &bytes);
            },
        );
        let object = self.objects.find(info.object_id, 1);
        if !self.single_player
            && let (Some(h), Some(world)) = (object.and_then(|(_, o)| o.handle), world)
        {
            remote_equip::activate_thrusters(world, h, info.active != 0);
        }
    }

    /// `IClientImpl::SendServerDestroyObject` (slot 55): nothing without
    /// the object. The player's ship asks for a zero hull on type 1 and
    /// arms the death camera; any other object is taken over by the client
    /// (`connect(GetClientObjDb())`): in single player its record follows
    /// the world's hold (decision O64). Then its death (`Slot19c`): in
    /// single player a type 0 of an object the server kept (not held: a
    /// ship that left its system) takes the client's object away
    /// ([`Self::vanished`]); otherwise types 0 and 1, and a container's
    /// type 2, queue it for the space frame, which lets type 0's go,
    /// explodes type 1's and plays a container's tractored explosion
    /// ([`crate::destruction`]). On a remote server every death, the
    /// player's ship's too, is of the client's own object and is queued at
    /// once ([`Self::destroy_own_object`]).
    fn destroy_object(&mut self, world: Option<&mut World>, client_id: u32, info: &DestroyObject) {
        let bytes = args::destroy_object(info);
        self.call(SLOT_DESTROY_OBJECT, "SendServerDestroyObject", |a| {
            a.uint("ClientId", client_id).bytes("Info", &bytes);
        });
        let Some((key, _)) = self.objects.find(info.object_id, 0) else {
            if self.single_player && info.object_id != self.player.character_id {
                self.declined.push(info.object_id);
            }
            return;
        };
        if !self.single_player {
            self.destroy_own_object(world, key, info);
            return;
        }
        let world = world.as_deref();
        let players_ship = info.object_id == self.player.character_id;
        if players_ship {
            // The hull's report and the death camera, before the ship's
            // own death (PT85).
            self.player_death = Some(info.field_04);
        }
        if !players_ship
            && info.field_04 == 0
            && world.is_some_and(|w| {
                w.held_handle(info.object_id).is_none() && !w.handing_over(info.object_id)
            })
            && self
                .objects
                .get(key)
                .and_then(|o| o.handle)
                .is_some_and(|h| world.is_some_and(|w| w.get(h).is_some()))
        {
            // The server kept the object (a ship that left its system,
            // `StarSystem::remove_ship`; not one it destroyed and will hand
            // over at its reap, O64, whose death waits below): the client's
            // game object alone goes
            // (`Slot15c(true)`), and the world's object stays the server's.
            self.vanished.push(key);
            return;
        } else if self.single_player
            && let Some(held) = world.and_then(|w| w.held_handle(info.object_id))
            && let Some(o) = self.objects.get_mut(key)
        {
            o.handle = Some(held);
            // A container's type 2 is its own `Slot19c`'s (tractored in).
            if info.field_04 <= 1 || (info.field_04 == 2 && o.kind == ClientObjectKind::Loot) {
                self.deaths.push(crate::destruction::Death {
                    id: info.object_id,
                    destroy_type: info.field_04,
                    key,
                    handle: held,
                });
                return;
            }
        }
        // Announced but not yet handed over (the server's `Act_Destroy`
        // after the step's reap, O64): the reference's
        // `connect(GetClientObjDb())` keeps the object for the client at
        // once; here the death waits for the hand-over.
        if self.single_player
            && world.is_some_and(|w| w.handing_over(info.object_id))
            && self.objects.get(key).is_some_and(|o| {
                info.field_04 <= 1 || (info.field_04 == 2 && o.kind == ClientObjectKind::Loot)
            })
        {
            self.pending_deaths
                .push((info.object_id, info.field_04, key));
            return;
        }
        // A destroy that queues no death.
        self.unported_effect("SendServerDestroyObject");
    }

    /// [`Self::destroy_object`] on a remote server: the player's ship's
    /// is told to the space frame ([`Self::player_death`]); any other object
    /// becomes this connection's, so that its updates are the
    /// client's while it dies. Then its death is queued for the space
    /// frame; type 0 (`Slot15c(true)`, then the record and the object
    /// deleted) is the death that ends at once.
    fn destroy_own_object(
        &mut self,
        world: Option<&mut World>,
        key: crate::objects::GameobjKey,
        info: &DestroyObject,
    ) {
        let (kind, handle) = match self.objects.get(key) {
            Some(o) => (o.kind, o.handle),
            None => return,
        };
        let id = info.object_id;
        self.sub_targets.retain(|&(object, _), _| object != id);
        if info.object_id == self.player.character_id {
            // The zero hull and the death camera (PT85).
            self.player_death = Some(info.field_04);
        } else if let Some(o) = handle.and_then(|h| world?.get_mut(h)) {
            o.simple.owner_player = self.login.connection_id;
        }
        let Some(handle) = handle else {
            if info.field_04 == 0 {
                let _ = self.objects.unregister(key);
            }
            return;
        };
        // Any other type is "Invalid DestroyType!" (`Slot19c`).
        if info.field_04 <= 1 || (info.field_04 == 2 && kind == ClientObjectKind::Loot) {
            self.deaths.push(crate::destruction::Death {
                id: info.object_id,
                destroy_type: info.field_04,
                key,
                handle,
            });
        }
    }

    /// The destroys the client had no object for ([`Self::declined`]):
    /// the reference's server object loses its last reference and goes
    /// with its physics, so the world frees an object it holds for the
    /// client, or one it was to hand over at the next reap.
    pub fn release_declined(&mut self, world: &mut World) {
        for id in std::mem::take(&mut self.declined) {
            if let Some(h) = world.held_handle(id) {
                world.release_held(h);
            } else if world.handing_over(id)
                && let Some(h) = world.find(id)
            {
                world.cancel_hand_over(h);
            }
        }
    }

    /// The pending deaths go to [`Self::deaths`]: with the handle the world
    /// holds the object under once the server's reap handed it over, or,
    /// when its destroy reached the client before that reap (O64), with the
    /// server's handle, as the reference's client takes the object at the
    /// packet's receipt while the server's own object runs to the end of
    /// its tick (D2040); the client points what it keeps at the held handle
    /// after the reap ([`crate::space_state::follow_hand_overs`]). One whose
    /// object is neither held nor waiting any more is dropped.
    pub fn resolve_pending_deaths(&mut self, world: &World) {
        let pending = std::mem::take(&mut self.pending_deaths);
        for (id, destroy_type, key) in pending {
            let handle = world
                .held_handle(id)
                .or_else(|| world.handing_over(id).then(|| world.find(id)).flatten());
            if let Some(handle) = handle
                && let Some(o) = self.objects.get_mut(key)
            {
                o.handle = Some(handle);
                self.deaths.push(crate::destruction::Death {
                    id,
                    destroy_type,
                    key,
                    handle,
                });
            }
        }
    }

    /// `IClientImpl::SendServerDamageObject` (slot 63): nothing without
    /// the object. Its damage slot: a cruise disruptor's list on the
    /// player's ship ends its cruise ([`damage::stop_player_cruise`]), the
    /// groups ([`Self::queue_damage`]; D1429), the player's hull warning
    /// ([`Self::hull_warning`]). Then for the player's ship its records
    /// ([`Self::player_damage_records`]).
    fn damage_object(
        &mut self,
        world: Option<&mut World>,
        client_id: u32,
        object_id: u32,
        damage: &DamageList,
    ) {
        self.call(SLOT_DAMAGE_OBJECT, "SendServerDamageObject", |a| {
            a.uint("ClientId", client_id).uint("ObjectId", object_id);
            args::damage_list(a, "Damage", damage);
        });
        let Some(handle) = self.objects.find(object_id, 0).map(|(_, o)| o.handle) else {
            return;
        };
        let mut world = world;
        if !self.single_player
            && let (Some(world), Some(handle)) = (world.as_deref_mut(), handle)
        {
            damage::write_entries(world, handle, damage);
        }
        let own = handle.filter(|_| object_id == self.player.character_id);
        if damage.cause == damage::CAUSE_CRUISE_DISRUPTOR
            && let (Some(world), Some(ship)) = (world.as_deref_mut(), own)
            && damage::stop_player_cruise(world, ship)
            && !self.single_player
        {
            let stopped = CommonMessage::ActivateCruise(ActivateCruise {
                object_id,
                active: 0,
                field_05: 1,
            });
            self.outbox.push(ToServer::Common(stopped));
        }
        self.queue_damage(object_id, damage);
        let Some(world) = world else {
            return;
        };
        if let Some(ship) = own {
            for line in damage::notices(world, ship, damage) {
                let line = neuron_core::id::create_id(line);
                self.player.nn_voice_requests.push((line, false));
            }
            self.hull_warning(world, ship, damage.destroyed != 0);
        }
        if let Some(victim) = handle {
            self.note_damage(world, victim, damage.inflictor_id);
        }
        if let Some(ship) = own {
            self.player_damage_records(world, ship, damage);
        }
    }

    /// `SendServerDamageObject`'s loop over the player's ship
    /// (`client_iclient_space.cpp:1354-1390`), through its equipped object
    /// in the shared world, entry by entry:
    /// - an equipment id with a fate: the item taken from the player's
    ///   list (`RemovePlayerEquipbaseline(0, id, -1)`);
    /// - an equipment id without one: no item on the ship, the same; an
    ///   item whose `GetEquipDesc` answers, its id, hardpoint, count,
    ///   health and equipped byte to the list
    ///   (`ModifyPlayerEquipbaseline`); one whose `GetEquipDesc` fails, nothing;
    /// - a collision group: the group's relative health to the player's
    ///   groups' entry of its id, the generation counted
    ///   (`SetPlayerCollisionGroupHealthbaseline`);
    /// - the root: the ship's relative health as the hull scale
    ///   (`SetPlayerHealthScalebaseline`).
    ///
    /// The groups and the hull are kept in the selected character's record
    /// (slots 22 and 23); without one there is nothing to keep them in.
    fn player_damage_records(
        &mut self,
        world: &mut World,
        ship: game_sim::object::ObjHandle,
        damage: &DamageList,
    ) {
        use neuron_core::id::sub_object::{is_arch_group_id, is_equip_id};
        for entry in &damage.entries {
            let id = entry.sub_obj_id;
            if is_equip_id(id) {
                if entry.fate != 0 {
                    self.player.remove_equipment(id, -1);
                    continue;
                }
                let exists = world
                    .get(ship)
                    .and_then(|o| o.as_equipped())
                    .is_some_and(|e| e.equipment.by_id(id).is_some());
                if !exists {
                    self.player.remove_equipment(id, -1);
                    continue;
                }
                if let Some(desc) = world.equip_desc(ship, id) {
                    let hardpoint = world.strings().get(desc.hardpoint).to_vec();
                    let combinable = |arch: u32| world.data().goods.arch_is_combinable(arch);
                    self.player.modify_equipment(
                        desc.id,
                        &hardpoint,
                        desc.count,
                        desc.health,
                        desc.equipped,
                        &combinable,
                    );
                }
            } else if is_arch_group_id(id) {
                let health = world
                    .get(ship)
                    .and_then(|o| o.as_equipped())
                    .and_then(|e| e.arch_groups.iter().find(|g| g.id == id))
                    .map(|g| g.relative_health());
                if let Some(health) = health {
                    #[allow(clippy::cast_possible_truncation)]
                    let health = health as f32;
                    if let Some(record) = self.login.selected.as_mut()
                        && let Some(g) = record.collision_groups.iter_mut().find(|g| g.id == id)
                    {
                        g.health = health;
                    }
                    self.player.collision_generation =
                        self.player.collision_generation.wrapping_add(1);
                }
            } else if id == game_sim::equip::SUBOBJ_ID_ROOT {
                let health = world.get(ship).map(|o| o.simple.relative_health());
                if let (Some(health), Some(record)) = (health, self.login.selected.as_mut()) {
                    #[allow(clippy::cast_possible_truncation)]
                    {
                        record.hull_status = health as f32;
                    }
                }
            }
        }
    }

    /// `CreateDroppedProjectile` and `SendServerCreateGuided`'s body after
    /// the line: nothing while no system is entered (`PhySys::AnyActive`).
    /// In single player the object is the shared world's (`find`); a miss
    /// makes no record. The record is registered with the object, and the
    /// launcher that let it go fires toward it (`FindRemoteLauncher`,
    /// `FireDirect`): both queued for the space frame
    /// ([`ClientReceiver::munitions_created`]), the launcher whether or not
    /// the object was found. The companion's load and the instance
    /// materials are the renderer's; on a remote server the object is the
    /// client's own, made by `own` in the player's system
    /// ([`own_objects`]).
    fn create_projectile(
        &mut self,
        world: Option<&mut World>,
        own: impl FnOnce(&mut World, u32) -> Option<game_sim::object::ObjHandle>,
        kind: ClientObjectKind,
        obj_id: u32,
        archetype: u32,
        launch: (u32, u16, neuron_core::math::Vector),
    ) {
        if !self.physics_any_active(world.as_deref()) {
            return;
        }
        let Some(world) = world else {
            return;
        };
        let handle = if self.single_player {
            world.find(obj_id)
        } else {
            own(world, self.player_system())
        };
        let mut object = None;
        if let Some(handle) = handle {
            let record = ClientObject {
                id: obj_id,
                kind,
                archetype,
                handle: Some(handle),
                remote_physics: false,
            };
            self.objects.register(record, &*world);
            object = Some(obj_id);
        }
        let (owner, launcher, target) = launch;
        self.munitions_created.push(MunitionCreated {
            object,
            archetype,
            owner,
            launcher,
            target,
        });
    }

    /// `IClientImpl::SendServerCreateLoot` (slot 48): nothing while no
    /// system is entered (`PhySys::AnyActive`). In single player each
    /// container is the shared world's object of its loot id (`find`); a
    /// miss is warned of and the next follows; a found one is registered
    /// with the client's objects as a loot record, whose explosions
    /// (`Slot170`'s archetypes) its death reads. The record's
    /// mark (`bMarkedBy`) sets its watch-list byte. Its companion's load
    /// and the instance materials are not ported (D1432); on a remote
    /// server each container is one of the client's own
    /// ([`own_objects::create_loot`]).
    /// A jettison (kind 1) then queues the owner's cargo sound
    /// (`PlayCargoJettisonSound`, [`Self::cargo_jettisons`]).
    fn create_loot(&mut self, world: Option<&mut World>, client_id: u32, info: &CreateLoot) {
        let large = |small: u16| {
            world
                .as_deref()
                .map_or(0, |w| w.data().archetypes.small_to_large(small))
        };
        let items: Vec<Vec<u8>> = info
            .loot
            .iter()
            .map(|r| args::loot_desc(r, large(r.contents), large(r.container)))
            .collect();
        self.call(SLOT_CREATE_LOOT, "SendServerCreateLoot", |a| {
            a.uint("ClientId", client_id);
            args::create_loot_request(a, "Info", info, &items);
        });
        if !self.physics_any_active(world.as_deref()) {
            return;
        }
        if let Some(world) = world {
            self.register_loot(world, info);
        }
        if info.kind == 1 {
            self.cargo_jettisons.push(info.owner_id);
        }
    }

    /// [`Self::create_loot`]'s containers: in single player each the shared
    /// world's object of its loot id (`find`), on a remote server one made
    /// in the player's system.
    fn register_loot(&mut self, world: &mut World, info: &CreateLoot) {
        for r in &info.loot {
            let handle = if self.single_player {
                world.find(r.loot_id)
            } else {
                let system = self.player_system();
                own_objects::create_loot(world, system, info.owner_id, r)
            };
            let Some(handle) = handle else {
                diag::dump(
                    DumpFlags::WARNING,
                    &format!("{ICLIENT_S_CPP}(380) : *** WARNING: LootCreate - CObject not found."),
                );
                continue;
            };
            let object = ClientObject {
                id: r.loot_id,
                kind: ClientObjectKind::Loot,
                archetype: world.data().archetypes.small_to_large(r.container),
                handle: Some(handle),
                remote_physics: false,
            };
            self.objects.register(object, &*world);
            // `SetWatchListed(connection, Desc->bMarkedBy)`.
            self.objects
                .set_watch_listed(r.loot_id, i32::from(r.marked_by));
        }
    }

    /// `IClientImpl::SendServerCreateMine` (slot 49): the mine's record
    /// ([`Self::create_projectile`]).
    fn create_mine(&mut self, world: Option<&mut World>, client_id: u32, info: &CreateMine) {
        let archetype = world
            .as_deref()
            .map_or(0, |w| w.data().archetypes.small_to_large(info.archetype));
        let bytes = args::create_mine(info, archetype);
        self.call(SLOT_CREATE_MINE, "SendServerCreateMine", |a| {
            a.uint("ClientId", client_id).bytes("Info", &bytes);
        });
        self.create_projectile(
            world,
            |w, system| own_objects::create_mine(w, system, info),
            ClientObjectKind::Mine,
            info.obj_id,
            archetype,
            (
                info.owner_id,
                info.sub_obj_id,
                dropped_target(info.position, info.velocity),
            ),
        );
    }

    /// `IClientImpl::SendServerCreateGuided` (slot 50): the missile's
    /// record ([`Self::create_projectile`]).
    fn create_guided(&mut self, world: Option<&mut World>, client_id: u32, info: &CreateGuided) {
        // Outside single player the orientation travels as four bytes, which
        // the receiver expands into the record (PT272).
        let mut info = info.clone();
        if !self.single_player {
            info.orientation_sp = game_sim::protocol::expand_orientation(info.orientation);
        }
        let info = &info;
        let archetype = world
            .as_deref()
            .map_or(0, |w| w.data().archetypes.small_to_large(info.archetype));
        let bytes = args::create_guided(info, archetype);
        self.call(SLOT_CREATE_GUIDED, "SendServerCreateGuided", |a| {
            a.uint("ClientId", client_id).bytes("Info", &bytes);
        });
        let target = self
            .objects
            .find(info.target_id, 0)
            .and_then(|(_, o)| o.handle);
        self.create_projectile(
            world,
            |w, system| own_objects::create_guided(w, system, info, target),
            ClientObjectKind::Guided,
            info.obj_id,
            archetype,
            (
                info.owner_id,
                info.sub_obj_id,
                guided_target(info.position, info.orientation_sp),
            ),
        );
    }

    /// `IClientImpl::SendServerCreateCounter` (slot 51): the
    /// countermeasure's record ([`Self::create_projectile`]).
    fn create_counter(&mut self, world: Option<&mut World>, client_id: u32, info: &CreateCounter) {
        let bytes = args::create_counter(info);
        self.call(SLOT_CREATE_COUNTER, "SendServerCreateCounter", |a| {
            a.uint("ClientId", client_id).bytes("Info", &bytes);
        });
        self.create_projectile(
            world,
            |w, system| own_objects::create_counter(w, system, info),
            ClientObjectKind::CounterMeasure,
            info.obj_id,
            info.archetype,
            (
                info.owner_id,
                info.sub_obj_id,
                dropped_target(info.position, info.velocity),
            ),
        );
    }

    /// `IClientImpl::SendServerExplodeAsteroidMine` (slot 52): the asteroid
    /// mine (bucket 8) explodes at its position plus the offset
    /// (`Slot1b0`), queued for the space frame ([`Self::mine_bursts`]).
    fn explode_asteroid_mine(&mut self, client_id: u32, info: &ExplodeAsteroidMine) {
        let bytes = args::explode_asteroid_mine(info);
        self.call(
            SLOT_EXPLODE_ASTEROID_MINE,
            "SendServerExplodeAsteroidMine",
            |a| {
                a.uint("ClientId", client_id).bytes("Info", &bytes);
            },
        );
        if let Some((key, _)) = self.objects.find(info.field_00, 8) {
            let [x, y, z] = info.position;
            self.mine_bursts
                .push((key, neuron_core::math::Vector::new(x, y, z)));
        }
    }

    /// `IClientImpl::SendServerSetGuidedTarget` (slot 53): `RET 0x10`, the
    /// call only.
    fn set_guided_target(&mut self, client_id: u32, info: &SetGuidedTarget) {
        self.call(SLOT_SET_GUIDED_TARGET, "SendServerSetGuidedTarget", |a| {
            a.uint("ClientId", client_id)
                .uint("GuidedId", info.field_20)
                .uint("TargetId", info.field_24)
                .uint("TargetSubObjId", u32::from(info.field_28));
        });
    }

    /// `IClientImpl::SendServerSystemSwitchOut` (slot 57): nothing without
    /// the ship (bucket 1). A missing gate (bucket 2) is an error and one
    /// that is no solar a warning; the C++ goes on through the null gate,
    /// the port stops there. A gate of type bit 0x40 or 0x800 (a jump gate
    /// or hole) starts the ship's jump out (`BeginJumpOut`: the jump in
    /// state 1, [`crate::jump`]; the player's ship takes control exclusion
    /// 7); any other asks for the system switch at once
    /// (`RequestSystemSwitch`: the gate's destination becomes the pending
    /// jump system). Before that the player's behaviour manager hears of the
    /// ship that goes (event 3): in a formation behind it the player's ship
    /// keeps the gate to follow through. Any other ship than the player's
    /// then becomes this connection's (`SetOwnerPlayer`) with control
    /// exclusion 1: the client's frame updates it as one of its own, without
    /// its behaviour, until it enters the tunnel
    /// ([`World::mark_jumped_out`] in single player, where the server left
    /// it to the client when its dock was complete).
    fn system_switch_out(
        &mut self,
        mut world: Option<&mut World>,
        client_id: u32,
        info: &SystemSwitchOut,
    ) {
        let bytes = args::system_switch_out(info);
        self.call(SLOT_SYSTEM_SWITCH_OUT, "SendServerSystemSwitchOut", |a| {
            a.uint("ClientId", client_id).bytes("Info", &bytes);
        });
        let Some((_, ship)) = self.objects.find(info.field_00, 1) else {
            return;
        };
        let ship = ship.handle;
        let gate_handle = self
            .objects
            .find(info.field_04, 2)
            .and_then(|(_, o)| o.handle);
        let gate = gate_handle.and_then(|h| {
            world.as_deref().and_then(|w| w.get(h)).map(|g| {
                let (dest, effect) = match &g.data {
                    game_sim::object::KindData::Solar(solar) => {
                        (solar.dest_system, solar.jump_effect)
                    }
                    _ => (0, 0),
                };
                (g.simple.type_bits, dest, effect)
            })
        });
        let Some((gate_type, dest_system, jump_effect)) = gate else {
            diag::dump(
                DumpFlags::ERROR,
                &format!(
                    "{ICLIENT_S_CPP}(1358) : *** ERROR: No facilitator found for SystemSwitchOut"
                ),
            );
            return;
        };
        let player = self.objects.find(self.player.character_id, 1);
        if let Some(player) = player.and_then(|(_, o)| o.handle)
            && let Some(world) = world.as_deref_mut()
        {
            let event = game_sim::ai::behavior::DockEvent {
                dock: info.field_04,
                dock_type: gate_type,
                ship: info.field_00,
            };
            // Its guns let go of their targets, which the player's client
            // tells the server itself (`CliEquippedObjSetGunTarget`), so
            // the player hears nothing of it.
            let requests = world.requests_of(|w| w.dock_event_of(player, &event));
            self.outbox
                .extend(crate::space_frame::server_messages(world, &requests));
        }
        // `IsPlayerGameobj(Ship)` fails: the ship is handed to this
        // connection, before either way on.
        if info.field_00 != self.player.character_id
            && let (Some(world), Some(h)) = (world.as_deref_mut(), ship)
        {
            if let Some(o) = world.get_mut(h) {
                o.simple.owner_player = self.login.connection_id;
            }
            world.set_control_exclusion(h, 1);
        }
        if gate_type & crate::jump::JUMP_TYPE_BITS != 0 {
            let player = info.field_00 == self.player.character_id;
            let frame =
                gate_handle.and_then(|g| world.as_deref().and_then(|w| w.jump_out_frame(g)));
            self.jumps.begin_out(
                &mut self.objects.rand,
                info.field_00,
                player,
                jump_effect,
                gate_type,
                dest_system,
                frame,
            );
            let jump_out_time = self
                .jumps
                .ships
                .get(&info.field_00)
                .map_or(0.0, |j| j.jump_out_time);
            if let (Some(world), Some(h)) = (world, ship) {
                if player {
                    world.set_control_exclusion(h, crate::jump::JUMP_EXCLUSION);
                }
                // `Action_JumpOut(ship, JumpOutTime, gate type)` toward the
                // gate's jump-out frame (`FJumpShipEffect`'s `+0xa8`).
                let end = gate_handle.and_then(|g| world.jump_out_frame(g));
                world.jump_out(h, jump_out_time, gate_type, end);
            }
        } else {
            self.player.pending_jump_system = dest_system;
        }
    }

    /// `IClientImpl::SendServerSystemSwitchIn` (slot 58): nothing without
    /// the object. Jump type bit 0x40 or 0x800 orders its jump in
    /// (`BeginJumpIn`): the player's jump takes the exit pose and moves on
    /// in the frame ([`crate::jump`]); any other ship arrives in state 4,
    /// beamed to the pose at once. Without the bits it arrives through the
    /// airlock at the pose (`CShip::airlock_in` on the shared world's
    /// ship).
    fn system_switch_in(
        &mut self,
        world: Option<&mut World>,
        client_id: u32,
        info: &SystemSwitchIn,
    ) {
        let bytes = args::system_switch_in(info);
        self.call(SLOT_SYSTEM_SWITCH_IN, "SendServerSystemSwitchIn", |a| {
            a.uint("ClientId", client_id).bytes("Info", &bytes);
        });
        let Some((_, object)) = self.objects.find(info.field_00, 0) else {
            return;
        };
        let handle = object.handle;
        let [w, x, y, z] = info.orientation;
        let orientation =
            neuron_core::math::quaternion_to_matrix(&neuron_core::math::Quaternion { w, x, y, z });
        let position = neuron_core::math::Vector::from_words(info.position);
        if info.field_04 & crate::jump::JUMP_TYPE_BITS != 0 {
            let player = info.field_00 == self.player.character_id;
            let _ = self
                .jumps
                .begin_in(info.field_00, player, (position, orientation));
            if !player && let (Some(world), Some(h)) = (world, handle) {
                world.beam_object(h, position, orientation);
            }
            return;
        }
        if let (Some(world), Some(h)) = (world, handle) {
            world.airlock_in(h, position, orientation);
        }
    }

    /// `IClientImpl::SendServerBurnFuse` (slot 87): nothing without the
    /// object. A lit fuse starts (`Slot1c0`), any other burn at its time is
    /// put out (`Slot1c4`); the message is queued for the space frame,
    /// which has the fuses and the effects ([`crate::client_fuse`]).
    fn burn_fuse(&mut self, client_id: u32, info: &BurnFuse) {
        let bytes = args::burn_fuse(info);
        self.call(SLOT_BURN_FUSE, "SendServerBurnFuse", |a| {
            a.uint("ClientId", client_id).bytes("Info", &bytes);
        });
        if let Some((key, _)) = self.objects.find(info.object_id, 0) {
            self.fuse_messages.push(crate::client_fuse::FuseMessage {
                key,
                info: info.clone(),
            });
        }
    }

    /// `IClientImpl::SendCommonActivateEquip` (slot 1): the object's
    /// equipment switch (`IObjAffect` slot 19, P5.4 and P5.6), nothing
    /// without the object.
    fn activate_equip(&mut self, world: Option<&mut World>, client_id: u32, info: &ActivateEquip) {
        let bytes = args::activate_equip(info);
        self.call(SLOT_ACTIVATE_EQUIP, "SendCommonActivateEquip", |a| {
            a.uint("ClientId", client_id).bytes("Info", &bytes);
        });
        let object = self.objects.find(info.object_id, 0);
        if !self.single_player
            && let (Some(h), Some(world)) = (object.and_then(|(_, o)| o.handle), world)
        {
            remote_equip::activate_equip(world, h, info.equip_id, info.active != 0);
        }
    }

    /// `IClientImpl::SendCommonSetWeaponGroup` (slot 91): the weapon
    /// groups' block (`G_WeaponGroups.ReadFromServer`).
    fn set_weapon_group(&mut self, client_id: u32, m: SetWeaponGroup) {
        self.call(SLOT_SET_WEAPON_GROUP, "SendCommonSetWeaponGroup", |a| {
            a.uint("ClientId", client_id)
                .bytes("Data", &m.data)
                .uint("Size", block_size(&m.data));
        });
        self.player.weapon_groups.read_from_server(&m.data);
    }

    /// `IClientImpl::SendServerSendComm` (slot 68): the comm into the
    /// player's inbox when the player's ship sends or receives it, else
    /// the others' (`ClientSendComm`; the mood is the play order's string
    /// id, the duration the linger). rpclocal's delivery (`caseD_4f`)
    /// reads the packet's float, unquantised in process (the wire's byte
    /// is expanded by `RpcServerSendCommExpand`: times 2/51, stored to a
    /// float), and pushes 0 for the last argument: the client is never told
    /// that the addressee is its own ship.
    fn send_comm(&mut self, client_id: u32, m: game_sim::protocol::to_client::SendComm) {
        let duration = m
            .local_duration
            .unwrap_or_else(|| neuron_core::net::wire::quantise::expand_tenths(m.duration));
        let mut costume = [0u8; 52];
        for (i, part) in m.costume.parts.iter().enumerate() {
            costume[i * 4..i * 4 + 4].copy_from_slice(&part.to_le_bytes());
        }
        for (i, a) in m.costume.accessories.iter().take(8).enumerate() {
            costume[16 + i * 4..20 + i * 4].copy_from_slice(&a.to_le_bytes());
        }
        let count = u32::try_from(m.costume.accessories.len().min(8)).unwrap_or(0);
        costume[48..52].copy_from_slice(&count.to_le_bytes());
        let text_count = i32::try_from(m.text_ids.len()).unwrap_or(i32::MAX);
        self.call(SLOT_SEND_COMM, "SendServerSendComm", |a| {
            a.uint("ClientId", client_id)
                .uint("SenderId", m.field_20)
                .uint("ReceiverId", m.field_24)
                .uint("VoiceId", m.field_28)
                .bytes("CommCostume", &costume)
                .uint("CommType", m.field_60);
            a.begin_array("TextIds");
            for &id in &m.text_ids {
                a.item_uint(id);
            }
            a.end_array()
                .int("TextCount", text_count)
                .uint("Mood", u32::from(m.mood))
                .float("Duration", duration)
                .bool("bReceiverIsOwnShip", false);
        });
        let player = self
            .objects
            .find(self.player.character_id, 1)
            .map(|_| self.player.character_id);
        let msg = crate::hud::comm::CommMessage {
            sender: m.field_20,
            receiver: m.field_24,
            costume: crate::hud::comm::CommCostume {
                parts: m.costume.parts,
                accessories: m.costume.accessories.iter().take(8).copied().collect(),
            },
            voice: m.field_28,
            caption_ids: m.field_60,
            text_ids: m.text_ids,
            permutation_ids: u32::from(m.mood),
            linger: duration,
            ..crate::hud::comm::CommMessage::default()
        };
        // "inbox overflow - too many comm messages".
        let _ = self.player.comm.send(player, msg);
    }

    /// `IClientImpl::SendCommonSetVisitedState` (slot 92): a count, then
    /// that many records of an id and a flag byte, each given to
    /// `SetPlayerVisitFlags`. A count past the block reads no further.
    fn set_visited_state(&mut self, client_id: u32, m: &SetVisitedState) {
        self.call(SLOT_SET_VISITED_STATE, "SendCommonSetVisitedState", |a| {
            a.uint("ClientId", client_id)
                .bytes("Data", &m.data)
                .uint("Size", block_size(&m.data));
        });
        let count = i32::from_le_bytes(dword(&m.data, 0));
        for index in 0..usize::try_from(count).unwrap_or(0) {
            let at = 4 + index * 5;
            let Some(&flags) = m.data.get(at + 4) else {
                break;
            };
            let id = u32::from_le_bytes(dword(&m.data, at));
            self.player.visited.insert(id, flags);
        }
    }

    /// `IClientImpl::SendCommonSetMissionLog` (slot 97): the story star's
    /// history (`StoryStarLoadHistory`, P5.7's reader).
    fn set_mission_log(&mut self, client_id: u32, m: SetMissionLog) {
        self.call(SLOT_SET_MISSION_LOG, "SendCommonSetMissionLog", |a| {
            a.uint("ClientId", client_id)
                .bytes("Data", &m.data)
                .uint("Size", block_size(&m.data));
        });
        self.player
            .story_events
            .push(StoryEvent::LoadHistory(m.data.clone()));
        self.player.mission_log = m.data;
    }

    /// `IClientImpl::SendCommonRequestBestPath` (slot 93): the no-path byte
    /// (`G_bNavMapNoBestPath`), then the route's records as the player's
    /// waypoints (`ResetPlayerWaypointsbaseline`, `AddPlayerWaypointbaseline`).
    fn request_best_path(&mut self, client_id: u32, data: &[u8]) {
        self.call(SLOT_REQUEST_BEST_PATH, "SendCommonRequestBestPath", |a| {
            a.uint("ClientId", client_id)
                .bytes("Data", data)
                .uint("Size", block_size(data));
        });
        let (no_path, _cleared) = self.player.waypoints.apply_best_path_block(data);
        self.player.nav_map_no_best_path = no_path;
        self.player.best_path_answers = self.player.best_path_answers.wrapping_add(1);
    }

    /// `IClientImpl::SendCommonRequestGroupPositions` (slot 96):
    /// `NavMapSetGroupPositions`.
    fn request_group_positions(&mut self, client_id: u32, data: &[u8]) {
        self.call(
            SLOT_REQUEST_GROUP_POSITIONS,
            "SendCommonRequestGroupPositions",
            |a| {
                a.uint("ClientId", client_id)
                    .bytes("Data", data)
                    .uint("Size", block_size(data));
            },
        );
        self.player.group_positions = crate::neuronet::navmap::group_positions(data);
    }

    /// `IClientImpl::SendCommonRequestPlayerStats` (slot 94):
    /// `NnPlayerInfoOnPlayerStats` over the block, queued for the client.
    fn request_player_stats(&mut self, client_id: u32, data: Vec<u8>) {
        self.call(
            SLOT_REQUEST_PLAYER_STATS,
            "SendCommonRequestPlayerStats",
            |a| {
                a.uint("ClientId", client_id)
                    .bytes("Data", &data)
                    .uint("Size", block_size(&data));
            },
        );
        self.player.player_stats.push(data);
    }

    /// `IClientImpl::SendCommonSetInterfaceState` (slot 98):
    /// `AssignGameSessionFlags` with the block's first dword.
    fn set_interface_state(&mut self, client_id: u32, m: &SetInterfaceState) {
        self.call(
            SLOT_SET_INTERFACE_STATE,
            "SendCommonSetInterfaceState",
            |a| {
                a.uint("ClientId", client_id)
                    .bytes("Data", &m.data)
                    .uint("Size", block_size(&m.data));
            },
        );
        self.player.session_flags = u32::from_le_bytes(dword(&m.data, 0));
    }

    /// `IClientImpl::SendCommonRequestRankLevel` (slot 99,
    /// `client_iclient_space.cpp` 1765-1769): `SetPlayerRankLevelbaseline`
    /// with the block's first dword, the server's answer to the dealers'
    /// rank request (`IServerImpl::RequestRankLevel`).
    fn request_rank_level(&mut self, client_id: u32, m: &RequestRankLevel) {
        self.call(SLOT_REQUEST_RANK_LEVEL, "SendCommonRequestRankLevel", |a| {
            a.uint("ClientId", client_id)
                .bytes("Data", &m.data)
                .uint("Size", block_size(&m.data));
        });
        self.player.rank_level = i32::from_le_bytes(dword(&m.data, 0));
    }
}

impl PlayerState {
    /// `StarSysEnter`'s music part (`star_sys.cpp:846-855`): what missions
    /// ordered before, as in a base or in the system a jump leaves, and a
    /// hit noted for the battle music are forgotten (PT266).
    pub fn forget_music(&mut self) {
        self.music.clear();
        self.battle_noted = false;
    }

    /// Whether the player's collisions are suppressed in the space frame of
    /// `dt` seconds, which it counts down (`StarSysCollisionFilter`'s test:
    /// up to and at the end).
    pub fn collisions_suppressed(&mut self, dt: f32) -> bool {
        let Some(left) = self.collision_pause.filter(|left| *left >= 0.0) else {
            self.collision_pause = None;
            return false;
        };
        self.collision_pause = Some(left - f64::from(dt));
        true
    }

    /// `HudMessageQueueRequestRankRefresh` (`menu_ui_widgets.cpp` 28-35,
    /// called by the dealer's constructor and `NN_ShipTrader::Create` in
    /// single player): the rank level becomes -1, pending, and the request
    /// with a zeroed four-byte block is returned for the caller to send
    /// (`IServer::RequestRankLevel`, slot 78).
    #[must_use]
    pub fn request_rank_refresh(&mut self) -> RequestRankLevel {
        self.rank_level = -1;
        RequestRankLevel { data: vec![0; 4] }
    }
}

/// The source file the client's space warnings name.
const ICLIENT_S_CPP: &str = "Client\\space\\IClientS.cpp";

/// `kShipSourceFile`, `RequestLand`'s report.
const SHIP_CPP: &str = "Client\\space\\ship.cpp";

/// A block's size as the slot's `Size` argument.
fn block_size(data: &[u8]) -> u32 {
    u32::try_from(data.len()).unwrap_or(u32::MAX)
}

/// The four bytes at `at`, zeros past the block's end.
fn dword(data: &[u8], at: usize) -> [u8; 4] {
    let mut word = [0; 4];
    for (i, out) in word.iter_mut().enumerate() {
        *out = data.get(at + i).copied().unwrap_or(0);
    }
    word
}

/// The client's end of the transport with its receiver.
pub struct ClientLink<T> {
    /// The transport to the server.
    pub transport: T,
    /// The receiver of what arrives.
    pub receiver: ClientReceiver,
    server: Option<ConnectionId>,
    /// Why the connection ended, or was never made.
    pub dropped: Option<DisconnectReason>,
}

impl<T> ClientLink<T>
where
    T: Transport<Outgoing = ToServer, Incoming = ToClient>,
{
    /// A link over `transport`.
    pub fn new(transport: T, receiver: ClientReceiver) -> Self {
        Self {
            transport,
            receiver,
            server: None,
            dropped: None,
        }
    }

    /// The server's half of `G_Server->Update()` that reaches the client:
    /// every event the transport holds, in order, to the receiver
    /// (rpclocal's client-bound drain, `rpclocal.cpp:536-550`). A closed
    /// connection is `G_bServerDisconnected`.
    pub fn deliver_all(&mut self, world: Option<&mut World>) {
        self.deliver_each(world, |_, _| {});
    }

    /// [`Self::deliver_all`] with `handled` after each message: what the
    /// message's handler does with more than the receiver, before the next
    /// message's handler runs, as rpclocal's `HandlePacket` calls one
    /// handler after the other (sp7 f432: the two `SendCommonFireWeapon`s'
    /// fire sounds draw their pitch before the `SendServerDestroyObject`
    /// that follows them makes its explosion).
    pub fn deliver_each(
        &mut self,
        mut world: Option<&mut World>,
        mut handled: impl FnMut(&mut Self, Option<&mut World>),
    ) {
        while let Some(event) = self.transport.poll() {
            match event {
                TransportEvent::Connected(connection) => self.server = Some(connection),
                TransportEvent::Disconnected { reason, .. } => {
                    self.receiver.login.server_disconnected = true;
                    self.dropped = Some(reason);
                }
                TransportEvent::Message {
                    connection,
                    message,
                } => {
                    self.receiver
                        .deliver(world.as_deref_mut(), connection.get(), message);
                    // The slot's calls of the local server, queued as it
                    // made them.
                    for message in std::mem::take(&mut self.receiver.outbox) {
                        let _ = self.send(message);
                    }
                    handled(self, world.as_deref_mut());
                }
            }
        }
    }

    /// One message to the server; false without a connection or when the
    /// transport refuses it.
    pub fn send(&mut self, message: impl Into<ToServer>) -> bool {
        let Some(connection) = self.server else {
            return false;
        };
        self.transport.send(connection, message.into()).is_ok()
    }
}

/// `FClientShipGameobj::RequestReturned`'s docking voice line: a dock
/// request's answer (type 0) by its response, denied hostile (0) or
/// locked (1), cannot dock (2 and 5), waiting (3) or granted (4); a
/// trade lane's (type 2) granted (4), nothing for waiting (3), cannot dock
/// otherwise; nothing for any other type or a response above 5.
#[must_use]
pub fn dock_voice(request_type: i32, response: i32) -> Option<&'static [u8]> {
    match (request_type, response) {
        (0, 0) => Some(b"dock_denied_hostile"),
        (0, 1) => Some(b"dock_denied_locked"),
        (0, 2 | 5) | (2, 0 | 1 | 2 | 5) => Some(b"cannot_dock"),
        (0, 3) => Some(b"waiting_to_dock"),
        (0 | 2, 4) => Some(b"dock_granted"),
        _ => None,
    }
}

/// `kIClientFarScale`.
const FAR_SCALE: f64 = 1.0e10;

/// A dropped munition's launcher target (`CreateDroppedProjectile`): the
/// position plus 1e10 times the velocity, x and y on the FPU, z's product
/// stored to a float before the add.
fn dropped_target(position: [f32; 3], velocity: [f32; 3]) -> neuron_core::math::Vector {
    let r = |v: f64| v as f32;
    let far_z = r(f64::from(velocity[2]) * FAR_SCALE);
    neuron_core::math::Vector::new(
        r(f64::from(velocity[0]) * FAR_SCALE + f64::from(position[0])),
        r(f64::from(velocity[1]) * FAR_SCALE + f64::from(position[1])),
        r(f64::from(far_z) + f64::from(position[2])),
    )
}

/// A guided munition's launcher target (`SendServerCreateGuided`): the
/// position minus 1e10 times the orientation's third column (the float
/// quaternion, w first), x and y's products stored to
/// floats before the add, z's kept on the FPU.
fn guided_target(position: [f32; 3], q: [f32; 4]) -> neuron_core::math::Vector {
    let r = |v: f64| v as f32;
    let m = neuron_core::math::quaternion_to_matrix(&neuron_core::math::Quaternion {
        w: q[0],
        x: q[1],
        y: q[2],
        z: q[3],
    })
    .m;
    let far_x = r(-f64::from(m[0][2]) * FAR_SCALE);
    let far_y = r(-f64::from(m[1][2]) * FAR_SCALE);
    neuron_core::math::Vector::new(
        r(f64::from(far_x) + f64::from(position[0])),
        r(f64::from(far_y) + f64::from(position[1])),
        r(-f64::from(m[2][2]) * FAR_SCALE + f64::from(position[2])),
    )
}

/// `SetPlayerBaseIdbaseline(base)` on a character record
/// (`character_select_equip.cpp:468`): the base, and for an id with any of
/// the low 30 bits set its system (`Universe::get_base(base)->SystemId`)
/// as the player's star system. The client steps the physics of that
/// system once in space, so a base the player lands at in another system
/// than the one it started in (NEW GAME's opening, then Manhattan) moves
/// it there (PT9). For a base the client's universe lacks the system
/// stays (D2042).
pub fn set_player_base(
    record: &mut game_sim::protocol::to_client::CharacterRecord,
    base: u32,
    world: Option<&World>,
) {
    record.base_id = base;
    if base & 0x3fff_ffff == 0 {
        return;
    }
    if let Some(system) = world.and_then(|w| base_system(w, base)) {
        record.system_id = system;
    }
}

/// A base's star system (`Universe::IBase::SystemId`).
#[must_use]
pub fn base_system(world: &World, base: u32) -> Option<u32> {
    world.data().universe.bases.get(&base).map(|b| b.system)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_base_entry_slots_read_as_the_cpp_log() {
        use game_sim::protocol::to_client::{
            GfCompleteNewsBroadcastList, GfDestroyScriptBehavior, SetEquipment, SetShipArch,
            SetStartRoom,
        };
        let mut r = ClientReceiver::new(true);
        let land = Land {
            field_00: 11,
            field_04: 0,
            field_08: 0xabd2_2f43,
        };
        for m in [
            ServerMessage::from(land),
            SetShipArch { value: 0 }.into(),
            SetEquipment::default().into(),
            SetStartRoom {
                field_00: 2_882_678_595,
                field_04: 2_695_128_518,
            }
            .into(),
            GfCompleteNewsBroadcastList {
                value: 2_882_678_595,
            }
            .into(),
            GfDestroyScriptBehavior {
                field_00: 2_695_128_518,
                field_04: 2,
            }
            .into(),
        ] {
            r.deliver(None, 1, ToClient::Server(m));
        }
        assert_eq!(r.player.start_room, Some((2_882_678_595, 2_695_128_518)));
        // single_player.txt's lines at frames 2175 to 2178 (seq renumbered).
        assert_eq!(
            r.log.as_ref().map(IClientLog::lines).unwrap_or_default(),
            [
                r#"{"frame":0,"seq":1,"slot":59,"m":"SendServerLand","a":{"ClientId":1,"Info":"0b00000000000000432fd2ab"}}"#,
                r#"{"frame":0,"seq":2,"slot":21,"m":"SendServerSetShipArch","a":{"ClientId":1,"ShipArchId":0}}"#,
                r#"{"frame":0,"seq":3,"slot":24,"m":"SendServerSetEquipment","a":{"ClientId":1,"Equipment":[]}}"#,
                r#"{"frame":0,"seq":4,"slot":28,"m":"SendServerSetStartRoom","a":{"ClientId":1,"BaseId":2882678595,"RoomId":2695128518}}"#,
                r#"{"frame":0,"seq":5,"slot":45,"m":"SendServerGFCompleteNewsBroadcastList","a":{"ClientId":1,"BaseId":2882678595}}"#,
                r#"{"frame":0,"seq":6,"slot":33,"m":"SendServerGFDestroyScriptBehavior","a":{"ClientId":1,"RoomId":2695128518,"BehaviorId":2}}"#,
            ]
        );
    }
    #[test]
    fn the_item_and_cash_slots_change_the_players_list() {
        use game_sim::protocol::to_client::{SetCargo, SetCash};
        let mut r = ClientReceiver::new(true);
        r.player.credits = 500;
        let add = SetAddItem {
            arch_id: 77,
            id: 0x1_0003,
            count: 2,
            health: 1.0,
            equipped: 0,
            mission: 1,
            field_0c: 0,
            hardpoint: Vec::new(),
        };
        let remove = SetRemoveItem {
            field_00: 3,
            field_04: 1,
            field_08: 1,
        };
        for m in [
            ServerMessage::from(SetCargo::default()),
            add.into(),
            remove.into(),
            SetCash { value: 400 }.into(),
            SetCash { value: 900 }.into(),
        ] {
            r.deliver(None, 1, ToClient::Server(m));
        }
        // The id's low word; one of the two taken.
        assert_eq!(r.player.equipment.len(), 1);
        assert_eq!(
            (r.player.equipment[0].id, r.player.equipment[0].count),
            (3, 1)
        );
        // The mission's mark stays with it.
        assert!(player_equipment::is_mission(&r.player.equipment[0]));
        assert_eq!(r.player.equip_generation, 2);
        assert_eq!(r.player.credits, 900);
        // Only the rise plays the UI sound (`PlayOrRewindUiSoundSlot(0x26)`).
        assert_eq!(r.player.ui_sound_slots, [CASH_SOUND_SLOT]);
        assert!(!r.unported_effects.contains_key("PlayOrRewindUiSoundSlot"));
        let lines = r.log.as_ref().map(IClientLog::lines).unwrap_or_default();
        assert_eq!(
            lines[0],
            r#"{"frame":0,"seq":1,"slot":25,"m":"SendServerSetCargo","a":{"ClientId":1,"Cargo":[]}}"#
        );
        assert!(lines[1].contains(r#""slot":26,"m":"SendServerSetAddItem","a":{"ClientId":1,"AddResult":0,"Item":{"Cached":0,"Id":3,"ArchId":77,"Hardpoint":"BAY""#));
        assert!(lines[1].contains(r#""bMission":true,"Owner":0}}"#));
        assert_eq!(
            lines[2],
            r#"{"frame":0,"seq":3,"slot":27,"m":"SendServerSetRemoveItem","a":{"ClientId":1,"RemoveResult":1,"ItemId":3,"Count":1}}"#
        );
        assert_eq!(
            lines[4],
            r#"{"frame":0,"seq":5,"slot":77,"m":"SendServerSetCash","a":{"ClientId":1,"Cash":900}}"#
        );
    }

    /// A game object and its world object.
    type LaneObject = (crate::objects::GameobjKey, game_sim::object::ObjHandle);

    /// A receiver whose player flies ship 11, over a world of three lane
    /// rings with the ship before the first.
    fn lane_receiver() -> (ClientReceiver, World, [LaneObject; 3], LaneObject) {
        use crate::tradelane::tests as lanes;
        let mut r = ClientReceiver::new(true);
        r.player.character_id = 11;
        let mut world = lanes::world();
        let rings = lanes::rings(&mut world, &mut r.objects);
        let ship = lanes::ship(&mut world, &mut r.objects, 11, 100.0);
        (r, world, rings, ship)
    }

    #[test]
    fn a_go_trade_lane_uses_the_lane_and_starts_the_ships_run() {
        let (mut r, mut world, [(a, _), (b, _), _], (ship, h)) = lane_receiver();
        let ids = crate::tradelane::tests::RINGS;
        let go = GoTradeLane {
            object_id: 11,
            tradelane_ring1: ids[0],
            tradelane_ring2: ids[1],
            field_0c: 0,
        };
        r.deliver(Some(&mut world), 1, ToClient::Common(go.into()));
        assert!(world.is_using_tradelane(h));
        let lane = r.lanes.ship(ship);
        assert!(lane.riding() && lane.on_ring());
        assert_eq!(r.lanes.ring_ships(a, 1), Some(&[11][..]));
        assert_eq!(r.lanes.ring_ships(b, 1), None);
        assert!(r.unported_effects.is_empty());
        // Rings that are not neighbours: the lane is used, no run starts.
        let (mut r, mut world, _, (ship, h)) = lane_receiver();
        let skip = GoTradeLane {
            object_id: 11,
            tradelane_ring1: ids[0],
            tradelane_ring2: ids[2],
            field_0c: 1,
        };
        r.deliver(Some(&mut world), 1, ToClient::Common(skip.into()));
        assert!(world.is_using_tradelane(h));
        assert!(!r.lanes.ship(ship).on_ring());
        assert_eq!(r.lanes.live_count(), 0);
    }

    #[test]
    fn a_stop_trade_lane_stops_the_lane_use_and_leaves_the_ring() {
        let (mut r, mut world, [(a, _), ..], (ship, h)) = lane_receiver();
        let ids = crate::tradelane::tests::RINGS;
        let go = GoTradeLane {
            object_id: 11,
            tradelane_ring1: ids[0],
            tradelane_ring2: ids[1],
            field_0c: 0,
        };
        let stop = StopTradeLane {
            ship_id: 11,
            tradelane_ring1: ids[0],
            tradelane_ring2: ids[1],
        };
        r.deliver(Some(&mut world), 1, ToClient::Common(go.into()));
        r.deliver(Some(&mut world), 1, ToClient::Common(stop.into()));
        assert!(!world.is_using_tradelane(h));
        assert_eq!(r.lanes.ship(ship), crate::tradelane::ShipLane::default());
        assert_eq!(r.lanes.ring_ships(a, 1), Some(&[][..]));
        // An unknown ship: logged, nothing else.
        let stop = StopTradeLane {
            ship_id: 99,
            tradelane_ring1: ids[0],
            tradelane_ring2: 0,
        };
        r.deliver(Some(&mut world), 1, ToClient::Common(stop.into()));
        assert!(r.unported_effects.is_empty());
        let lines = log_lines(&r);
        assert_eq!(lines.len(), 3);
        assert_eq!(
            lines[2],
            r#"{"frame":0,"seq":3,"slot":7,"m":"SendCommonStopTradeLane","a":{"ClientId":1,"ShipId":99,"TradelaneRing1":257,"TradelaneRing2":0}}"#
        );
    }

    #[test]
    fn an_activate_object_on_a_lane_ring_activates_it_for_the_ship() {
        let (mut r, mut world, [(a, _), ..], (ship, h)) = lane_receiver();
        let ids = crate::tradelane::tests::RINGS;
        let on = ActivateObject {
            object_id: ids[0],
            activate: 1,
            field_08: 11,
        };
        r.deliver(Some(&mut world), 1, ToClient::Server(on.clone().into()));
        // In front of the ring: its side 1, the ship on the node, not
        // riding and not using the lane.
        assert_eq!(r.lanes.ring_ships(a, 1), Some(&[11][..]));
        assert!(r.lanes.ship(ship).on_ring() && !r.lanes.ship(ship).riding());
        assert!(!world.is_using_tradelane(h));
        let off = ActivateObject {
            activate: 0,
            ..on.clone()
        };
        r.deliver(Some(&mut world), 1, ToClient::Server(off.into()));
        assert_eq!(r.lanes.ring_ships(a, 1), Some(&[][..]));
        assert!(!r.lanes.ship(ship).on_ring());
        // An object not found, and a ship: reported, nothing else.
        for object_id in [0x777, 11] {
            let m = ActivateObject {
                object_id,
                ..on.clone()
            };
            r.deliver(Some(&mut world), 1, ToClient::Server(m.into()));
        }
        assert!(!r.lanes.ship(ship).on_ring());
        assert!(r.unported_effects.is_empty());
        assert_eq!(
            log_lines(&r)[0],
            r#"{"frame":0,"seq":1,"slot":56,"m":"SendServerActivateObject","a":{"ClientId":1,"Info":"01010000010000000b000000"}}"#
        );
        // Outside single player the solar is activated too, which a ring
        // keeps nothing of.
        r.single_player = false;
        r.deliver(Some(&mut world), 1, ToClient::Server(on.into()));
        assert!(r.lanes.ship(ship).on_ring());
        assert!(r.unported_effects.is_empty());
    }

    #[test]
    fn the_lane_and_music_slots_are_logged() {
        use game_sim::protocol::to_client::CancelMusic;
        let mut r = ClientReceiver::new(true);
        r.deliver(None, 1, ToClient::Server(CancelMusic::default().into()));
        let go = GoTradeLane {
            object_id: 11,
            tradelane_ring1: 2,
            tradelane_ring2: 3,
            field_0c: 0,
        };
        let stop = StopTradeLane {
            ship_id: 11,
            tradelane_ring1: 3,
            tradelane_ring2: 0,
        };
        r.deliver(None, 1, ToClient::Common(go.into()));
        r.deliver(None, 1, ToClient::Common(stop.into()));
        assert_eq!(r.player.music, [MusicCommand::Cancel]);
        assert_eq!(r.unported_effects.get("SendCommonGoTradeLane"), Some(&1));
        let lines = r.log.as_ref().map(IClientLog::lines).unwrap_or_default();
        assert_eq!(
            lines,
            [
                r#"{"frame":0,"seq":1,"slot":123,"m":"SendServerCancelMusic","a":{"ClientId":1}}"#,
                r#"{"frame":0,"seq":2,"slot":6,"m":"SendCommonGoTradeLane","a":{"ClientId":1,"Info":"0b000000020000000300000000000000"}}"#,
                r#"{"frame":0,"seq":3,"slot":7,"m":"SendCommonStopTradeLane","a":{"ClientId":1,"ShipId":11,"TradelaneRing1":3,"TradelaneRing2":0}}"#,
            ]
        );
    }

    use game_sim::protocol::to_client::{ConnectResponse, LoginResponse};

    /// A receiver whose player has the ship `id` registered (no world) and
    /// a selected character in base 7, location 9.
    fn landing_receiver(id: u32) -> ClientReceiver {
        struct NoView;
        impl crate::objects::ObjectView for NoView {
            fn pose(&self, _: &ClientObject) -> Option<crate::objects::ObjectPose> {
                None
            }
        }
        let mut r = ClientReceiver::new(false);
        r.login.connection_id = 1;
        r.login.selected = Some(CharacterRecord {
            base_id: 7,
            location_id: 9,
            ..CharacterRecord::default()
        });
        r.player.character_id = id;
        r.objects.register(
            ClientObject {
                id,
                kind: ClientObjectKind::Ship,
                archetype: 0,
                handle: None,
                remote_physics: false,
            },
            &NoView,
        );
        r
    }

    fn land(r: &mut ClientReceiver, ship: u32, dock: u32, base: u32) {
        let m = Land {
            field_00: ship,
            field_04: dock,
            field_08: base,
        };
        r.deliver(None, 1, ToClient::Server(m.into()));
    }

    #[test]
    fn a_land_without_the_ship_does_nothing() {
        let mut r = landing_receiver(11);
        land(&mut r, 12, 11, 0xabd2_2f43);
        assert_eq!(r.player.pending_land_base, 0);
        assert_eq!(r.player.space_next_state, 0);
        assert_eq!(r.player.fade_immediate, None);
        assert!(r.unported_effects.is_empty());
        let selected = r.login.selected.as_ref().unwrap();
        assert_eq!((selected.base_id, selected.location_id), (7, 9));
    }

    #[test]
    fn the_players_ship_without_a_dock_asks_for_the_base() {
        // basic_play.txt's land at frame 2175: ship 0xb, no dock.
        let mut r = landing_receiver(11);
        land(&mut r, 11, 0, 0xabd2_2f43);
        assert_eq!(r.player.pending_land_base, 0xabd2_2f43);
        assert_eq!(r.player.fade_immediate, Some(1.0));
        // The base becomes the player's at the space state's update.
        assert_eq!(r.player.space_next_state, 0);
        assert_eq!(r.login.selected.as_ref().unwrap().base_id, 7);
        assert!(r.unported_effects.is_empty());
    }

    #[test]
    fn the_players_ship_at_a_dock_enters_the_docks_base() {
        let mut r = landing_receiver(11);
        // The dock: any registered object (here the ship itself); without
        // a world object its docking point's base reads as 0.
        land(&mut r, 11, 11, 0xabd2_2f43);
        assert_eq!(r.player.space_next_state, 4);
        let selected = r.login.selected.as_ref().unwrap();
        assert_eq!((selected.base_id, selected.location_id), (0, 0));
        assert_eq!(r.player.pending_land_base, 0);
        // Without a world there is no landing or docking camera to ask for.
        assert!(r.unported_effects.is_empty());
        assert_eq!(r.docking_camera, None);
    }

    /// PT60: in single player the server's unload of the system the
    /// player docked out of takes the ship (and the dock) from the shared
    /// world before the land arrives (D613); with no landing to run, the
    /// player's ship asks for the land's base at once (D2043).
    #[test]
    fn the_players_ship_gone_from_the_shared_world_asks_for_the_lands_base() {
        let mut r = landing_receiver(11);
        let mut world = World::new(
            std::sync::Arc::new(game_sim::data::config::GameData::default()),
            game_sim::object::world::WorldConfig::default(),
        );
        let m = Land {
            field_00: 11,
            field_04: 11,
            field_08: 0xabdd_ef44,
        };
        r.deliver(Some(&mut world), 1, ToClient::Server(m.into()));
        assert!(r.lands.is_empty(), "no landing to run");
        assert_eq!(r.player.pending_land_base, 0xabdd_ef44);
        assert_eq!(r.player.fade_immediate, Some(1.0));
    }

    /// PT69: with the player's ship still in the shared world but its dock
    /// gone (D613), the land asks for the base at once (D2043) and, as a
    /// land without a dock, starts no docking camera: before, it queued one
    /// with no frame, whose fade wrote `static docking camera must be the
    /// active camera` to the dump log at M01A's landing.
    #[test]
    fn a_land_at_a_dock_gone_from_the_shared_world_asks_for_no_docking_camera() {
        use crate::player_behavior::formation_tests::{ship, world};
        let mut world = world();
        let me = ship(&mut world, 11);
        let dock = ship(&mut world, 13);
        world.destroy(dock, 0);
        world.reap();
        assert!(world.get(dock).is_none());
        let mut r = ClientReceiver::new(false);
        r.login.connection_id = 1;
        r.login.selected = Some(CharacterRecord::default());
        r.player.character_id = 11;
        for (id, h) in [(11, me), (13, dock)] {
            r.objects.register(
                ClientObject {
                    id,
                    kind: ClientObjectKind::Ship,
                    archetype: 0,
                    handle: Some(h),
                    remote_physics: false,
                },
                &world,
            );
        }
        let m = Land {
            field_00: 11,
            field_04: 13,
            field_08: 0xabdd_ef44,
        };
        r.deliver(Some(&mut world), 1, ToClient::Server(m.into()));
        assert!(r.lands.is_empty(), "no landing to run");
        assert_eq!(r.player.pending_land_base, 0xabdd_ef44);
        assert_eq!(r.docking_camera, None);
    }

    #[test]
    fn the_landing_enters_the_base_from_the_space_states_update() {
        use crate::space_state::{SpaceApp, WeaponsFrame, update};
        let (client, _server) = neuron_core::net::transport::loopback::<ToServer, ToClient>();
        let mut link = ClientLink::new(client, landing_receiver(11));
        let mut app = SpaceApp::new(Default::default(), 0);
        let _ = app.cameras.switch_mode(b"player");
        let frame = |link: &mut ClientLink<_>, app: &mut SpaceApp, skip: bool| {
            update(
                app,
                link,
                None::<&mut dyn crate::session::Session>,
                &crate::player_behavior::FlightFrame::default(),
                skip,
                1.0 / 30.0,
                WeaponsFrame {
                    options: crate::effect_spawn::SpawnOptions {
                        effects: false,
                        particles: false,
                    },
                    fx: &mut crate::fx_host::no_fx(),
                },
                &mut Default::default(),
            )
        };
        // A land delivered before the update (the frame's TickLocalServer)
        // enters the base in the same frame's update.
        land(&mut link.receiver, 11, 0, 0xabd2_2f43);
        assert_eq!(frame(&mut link, &mut app, false), 3);
        let selected = link.receiver.login.selected.as_ref().unwrap();
        assert_eq!((selected.base_id, selected.location_id), (0xabd2_2f43, 0));
        assert_eq!(link.receiver.player.pending_land_base, 0);
        // EnterBaseFromDock's 4 is dropped by the reset at the start of the
        // simulation half...
        link.receiver.player.space_next_state = 4;
        assert_eq!(frame(&mut link, &mut app, false), 0);
        // ...but kept while the local server's tick is held.
        link.receiver.player.space_next_state = 4;
        assert_eq!(frame(&mut link, &mut app, true), 4);
        // A requested leave overrides it.
        app.leave_requested = true;
        land(&mut link.receiver, 11, 0, 0xabd2_2f43);
        assert_eq!(frame(&mut link, &mut app, false), 6);
    }

    fn log_lines(r: &ClientReceiver) -> &[String] {
        r.log.as_ref().map(IClientLog::lines).unwrap_or_default()
    }

    #[test]
    fn a_mission_save_asks_the_server_for_the_save() {
        use game_sim::protocol::to_client::MissionSaveA;
        let mut r = ClientReceiver::new(true);
        let m = MissionSaveA { value: 0x0001_86a1 };
        r.deliver(None, 1, ToClient::Server(m.into()));
        assert!(r.unported.is_empty() && r.unported_effects.is_empty());
        assert_eq!(
            log_lines(&r),
            [
                r#"{"frame":0,"seq":1,"slot":74,"m":"SendServerMissionSaveA","a":{"ClientId":1,"MissionId":100001}}"#,
            ]
        );
        assert_eq!(
            r.outbox,
            [ToServer::Client(ClientMessage::MissionSaveB(
                MissionSaveB { value: 100_001 }
            ))]
        );
    }

    #[test]
    fn the_link_sends_the_mission_save_on_to_the_server() {
        use game_sim::protocol::to_client::MissionSaveA;
        use neuron_core::net::transport::LOOPBACK_CONNECTION;
        let (client, mut server) = neuron_core::net::transport::loopback::<ToServer, ToClient>();
        let mut link = ClientLink::new(client, ClientReceiver::new(false));
        let m = ToClient::Server(MissionSaveA { value: 7 }.into());
        server.send(LOOPBACK_CONNECTION, m).unwrap();
        link.deliver_all(None);
        assert!(link.receiver.outbox.is_empty());
        let mut got = Vec::new();
        while let Some(event) = server.poll() {
            if let TransportEvent::Message { message, .. } = event {
                got.push(message);
            }
        }
        assert_eq!(
            got,
            [ToServer::Client(ClientMessage::MissionSaveB(
                MissionSaveB { value: 7 }
            ))]
        );
    }

    #[test]
    fn a_story_cue_is_logged_and_changes_nothing() {
        use game_sim::protocol::to_client::SetStoryCue;
        let mut r = ClientReceiver::new(true);
        r.deliver(None, 1, ToClient::Server(SetStoryCue { value: 3 }.into()));
        assert!(r.unported.is_empty() && r.unported_effects.is_empty());
        assert!(r.outbox.is_empty());
        assert_eq!(
            log_lines(&r),
            [
                r#"{"frame":0,"seq":1,"slot":90,"m":"SendServerSetStoryCue","a":{"ClientId":1,"CueId":3}}"#,
            ]
        );
    }

    #[test]
    fn the_tractor_slots_read_as_the_cpp_log() {
        use game_sim::protocol::common::TractorObjects;
        use game_sim::protocol::to_client::{ItemTractored, UseItem};
        let mut r = landing_receiver(11);
        r.log = Some(IClientLog::new());
        let tractor = TractorObjects {
            object_id: 11,
            tractor_equip_id: 0x22,
            target_ids: vec![0x4c, 0x4d],
        };
        r.deliver(None, 1, ToClient::Common(tractor.into()));
        let tractored = ItemTractored {
            loot_id: 0x4c,
            ship_id: 11,
            tractor_id: 0x22,
            units: 3,
        };
        r.deliver(None, 1, ToClient::Server(tractored.into()));
        let used = UseItem {
            object_id: 11,
            equip_id: 0x13,
            count: 1,
        };
        r.deliver(None, 1, ToClient::Server(used.into()));
        assert!(r.unported.is_empty());
        // Single player refuses the remote tractor request.
        assert!(r.unported_effects.is_empty());
        assert_eq!(
            log_lines(&r),
            [
                r#"{"frame":0,"seq":1,"slot":5,"m":"SendCommonTractorObjects","a":{"ClientId":1,"Info":{"ObjectId":11,"TractorEquipId":34,"TargetIds":[76,77]}}}"#,
                r#"{"frame":0,"seq":2,"slot":64,"m":"SendServerItemTractored","a":{"ClientId":1,"Info":"4c0000000b00000022000300"}}"#,
                r#"{"frame":0,"seq":3,"slot":65,"m":"SendServerUseItem","a":{"ClientId":1,"Info":"0b00000013000100"}}"#,
            ]
        );
    }

    #[test]
    fn a_used_item_leaves_the_players_list() {
        use game_sim::protocol::to_client::UseItem;
        let mut r = landing_receiver(11);
        let item = |id: u16, count: i32| EquipRecord {
            id,
            count,
            health: 0.5,
            ..EquipRecord::default()
        };
        r.player.equipment = vec![item(0x13, 3), item(0x14, 1)];
        let use_item = |r: &mut ClientReceiver, object_id: u32, equip_id: u16, count: u16| {
            let m = UseItem {
                object_id,
                equip_id,
                count,
            };
            r.deliver(None, 1, ToClient::Server(m.into()));
        };
        // Another ship's use, and an item the player has not: nothing.
        use_item(&mut r, 12, 0x13, 1);
        use_item(&mut r, 11, 0x15, 1);
        assert_eq!(r.player.equipment, [item(0x13, 3), item(0x14, 1)]);
        assert_eq!(r.player.equip_generation, 0);
        // Part of a stack: the rest counts as undamaged.
        use_item(&mut r, 11, 0x13, 2);
        let mut rest = item(0x13, 1);
        rest.health = 1.0;
        assert_eq!(r.player.equipment, [rest, item(0x14, 1)]);
        // The last one: the item goes.
        use_item(&mut r, 11, 0x14, 1);
        assert_eq!(r.player.equipment.len(), 1);
        assert_eq!(r.player.equipment[0].id, 0x13);
        assert_eq!(r.player.equip_generation, 2, "one for each removal");
        assert!(r.unported_effects.is_empty());
        // The same outside single player, where the object's cargo goes
        // too (`remote_objects`).
        r.single_player = false;
        use_item(&mut r, 11, 0x13, 1);
        assert!(r.player.equipment.is_empty());
        assert!(r.unported_effects.is_empty());
    }

    #[test]
    fn a_request_answer_is_logged_with_its_bytes_widened() {
        let mut r = landing_receiver(11);
        r.log = Some(IClientLog::new());
        for object_id in [12, 11] {
            let m = RequestReturned {
                object_id,
                request_type: 0xfe,
                response: 4,
                field_26: 0xff,
            };
            r.deliver(None, 1, ToClient::Server(m.into()));
        }
        assert!(r.unported.is_empty());
        // The found ship has no pending request (no world, no behaviour):
        // the answer is stale, nothing is voiced (D1292).
        assert!(r.unported_effects.is_empty());
        assert!(r.player.nn_voice_requests.is_empty());
        assert_eq!(
            log_lines(&r),
            [
                r#"{"frame":0,"seq":1,"slot":83,"m":"SendServerRequestReturned","a":{"ClientId":1,"ShipId":12,"RequestType":254,"Response":4,"Extra":-1}}"#,
                r#"{"frame":0,"seq":2,"slot":83,"m":"SendServerRequestReturned","a":{"ClientId":1,"ShipId":11,"RequestType":254,"Response":4,"Extra":-1}}"#,
            ]
        );
    }

    /// While the maneuver bar holds the player's ship's callback (its
    /// formation request), the ship's next answer is the bar's, whatever
    /// its type; the callback answers false and is dropped; the docking
    /// voice line still follows the answer. Another ship's answer is not
    /// the bar's.
    #[test]
    fn the_maneuver_bar_hears_the_players_answer() {
        let mut r = landing_receiver(11);
        let answer = |object_id, request_type, response| {
            ToClient::Server(
                RequestReturned {
                    object_id,
                    request_type,
                    response,
                    field_26: 0,
                }
                .into(),
            )
        };
        r.player.hud_request.pending = true;
        r.deliver(None, 1, answer(12, 1, 0));
        assert!(r.player.hud_request.pending);
        assert!(r.player.hud_request.answers.is_empty());
        r.deliver(None, 1, answer(11, 1, 0xff));
        assert!(!r.player.hud_request.pending);
        assert_eq!(r.player.hud_request.answers, [[1, -1, 0]]);
        // A dock answer heard by the bar is still voiced.
        r.player.hud_request.pending = true;
        r.deliver(None, 1, answer(11, 0, 4));
        assert_eq!(r.player.hud_request.answers, [[1, -1, 0], [0, 4, 0]]);
        assert_eq!(
            r.player.nn_voice_requests,
            [(neuron_core::id::create_id(b"dock_granted"), false)]
        );
        // Without the bar's callback the answer goes to the world (none
        // here: stale).
        r.deliver(None, 1, answer(11, 1, 0));
        assert_eq!(r.player.hud_request.answers.len(), 2);
    }

    #[test]
    fn the_docking_voice_lines_follow_the_answer() {
        assert_eq!(dock_voice(0, 0), Some(&b"dock_denied_hostile"[..]));
        assert_eq!(dock_voice(0, 1), Some(&b"dock_denied_locked"[..]));
        assert_eq!(dock_voice(0, 2), Some(&b"cannot_dock"[..]));
        assert_eq!(dock_voice(0, 3), Some(&b"waiting_to_dock"[..]));
        assert_eq!(dock_voice(0, 4), Some(&b"dock_granted"[..]));
        assert_eq!(dock_voice(0, 5), Some(&b"cannot_dock"[..]));
        assert_eq!(dock_voice(0, 6), None);
        assert_eq!(dock_voice(1, 4), None, "a formation's answer");
        assert_eq!(dock_voice(2, 3), None);
        assert_eq!(dock_voice(2, 4), Some(&b"dock_granted"[..]));
        assert_eq!(dock_voice(2, 1), Some(&b"cannot_dock"[..]));
    }

    #[test]
    fn a_formation_update_sets_the_players_leader_and_offset() {
        use crate::player_behavior::formation_tests::{ship, world};
        let mut world = world();
        let me = ship(&mut world, 11);
        let lead = ship(&mut world, 12);
        let mut r = ClientReceiver::new(true);
        r.player.character_id = 11;
        for (id, h, kind) in [
            (11, me, ClientObjectKind::Ship),
            (12, lead, ClientObjectKind::Ship),
        ] {
            r.objects.register(
                ClientObject {
                    id,
                    kind,
                    archetype: 0,
                    handle: Some(h),
                    remote_physics: false,
                },
                &world,
            );
        }
        let update = |r: &mut ClientReceiver, world: &mut World, leader_id: u32| {
            let m = FormationUpdate {
                leader_id,
                offset: [1.5, -2.0, 30.0],
            };
            r.deliver(Some(world), 1, ToClient::Server(m.into()));
        };
        update(&mut r, &mut world, 12);
        let s = world.get(me).and_then(|o| o.as_ship()).unwrap();
        assert_eq!(s.formation_leader, Some(lead));
        assert_eq!(
            s.formation_offset,
            neuron_core::math::Vector::new(1.5, -2.0, 30.0)
        );
        assert_eq!(
            crate::player_behavior::formation_members(&world, Some(me)),
            [lead]
        );
        // No such leader: none watched.
        update(&mut r, &mut world, 0);
        let s = world.get(me).and_then(|o| o.as_ship()).unwrap();
        assert_eq!(s.formation_leader, None);
        assert!(r.unported.is_empty() && r.unported_effects.is_empty());
        assert_eq!(
            log_lines(&r)[0],
            r#"{"frame":0,"seq":1,"slot":121,"m":"SendServerFormationUpdate","a":{"ClientId":1,"LeaderId":12,"Offset":["3fc00000","c0000000","41f00000"]}}"#
        );
        // Without the player's ship: nothing.
        r.player.character_id = 13;
        update(&mut r, &mut world, 12);
        let s = world.get(me).and_then(|o| o.as_ship()).unwrap();
        assert_eq!(s.formation_leader, None);
    }

    #[test]
    fn a_munition_is_logged_and_waits_for_a_system() {
        let mut r = ClientReceiver::new(true);
        let counter = game_sim::protocol::to_client::CreateCounter {
            obj_id: 0x21,
            ..Default::default()
        };
        r.deliver(None, 1, ToClient::Server(counter.into()));
        let target = game_sim::protocol::to_client::SetGuidedTarget {
            field_20: 0x22,
            field_24: 0x11,
            field_28: 0xffff,
        };
        r.deliver(None, 1, ToClient::Server(target.into()));
        assert!(r.unported.is_empty(), "{:?}", r.unported);
        // No system entered: no record, nothing counted.
        assert!(r.objects.find(0x21, 0).is_none());
        assert!(r.unported_effects.is_empty());
        let lines = r.log.as_ref().map(IClientLog::lines).unwrap_or_default();
        assert_eq!(lines.len(), 2);
        assert!(lines[0].contains(r#""slot":51,"m":"SendServerCreateCounter""#));
        assert!(lines[0].contains(r#""Info":"21000000"#));
        assert_eq!(
            lines[1],
            r#"{"frame":0,"seq":2,"slot":53,"m":"SendServerSetGuidedTarget","a":{"ClientId":1,"GuidedId":34,"TargetId":17,"TargetSubObjId":65535}}"#
        );
    }

    #[test]
    fn a_jettison_queues_the_owners_cargo_sound_in_a_system() {
        let mut r = ClientReceiver::new(true);
        let loot = |kind| CreateLoot {
            owner_id: 0x44,
            kind,
            loot: Vec::new(),
        };
        // No system entered: logged, nothing queued.
        r.deliver(None, 1, ToClient::Server(loot(1).into()));
        assert!(r.cargo_jettisons.is_empty());
        r.objects.physics_active = true;
        // A drop (kind 0) plays nothing; a jettison (kind 1) the owner's.
        r.deliver(None, 1, ToClient::Server(loot(0).into()));
        r.deliver(None, 1, ToClient::Server(loot(1).into()));
        assert_eq!(r.cargo_jettisons, [0x44]);
        let lines = r.log.as_ref().map(IClientLog::lines).unwrap_or_default();
        assert_eq!(lines.len(), 3);
    }

    #[test]
    fn set_camera_asks_for_the_static_camera_at_the_frame() {
        let mut r = ClientReceiver::new(true);
        // Half a turn about Y.
        let set = SetCamera {
            position: [1.0, 2.0, 3.0],
            orientation: [0.0, 0.0, 1.0, 0.0],
            fov: 70.0,
            aspect: 1.0,
        };
        r.deliver(None, 1, ToClient::Server(set.into()));
        assert_eq!(
            r.player.space_scripts,
            [crate::space_camera_script::SpaceCameraRequest::Static(
                neuron_core::math::Vector::new(1.0, 2.0, 3.0),
                neuron_core::math::Matrix::from_rows([
                    [-1.0, 0.0, 0.0],
                    [0.0, 1.0, 0.0],
                    [0.0, 0.0, -1.0],
                ]),
            )]
        );
        assert!(r.unported.is_empty(), "{:?}", r.unported);
        let lines = r.log.as_ref().map(IClientLog::lines).unwrap_or_default();
        assert_eq!(lines.len(), 1);
        assert!(
            lines[0].contains(concat!(
                "\"slot\":88,\"m\":\"SendServerSetCamera\",\"a\":{\"ClientId\":1,\"Info\":\"",
                "0000803f0000004000004040",
                "00000000000000000000803f0000000000008c420000803f\""
            )),
            "{lines:?}"
        );
    }

    #[test]
    fn revert_camera_asks_for_the_player_camera() {
        let mut r = ClientReceiver::new(true);
        let revert = game_sim::protocol::to_client::RevertCamera::default();
        r.deliver(None, 1, ToClient::Server(revert.into()));
        assert_eq!(
            r.player.space_scripts,
            [crate::space_camera_script::SpaceCameraRequest::Mode(
                b"player"
            )]
        );
        assert!(r.unported.is_empty(), "{:?}", r.unported);
        let lines = r.log.as_ref().map(IClientLog::lines).unwrap_or_default();
        assert_eq!(lines.len(), 1);
        assert!(
            lines[0].contains("\"slot\":89,\"m\":\"SendServerRevertCamera\""),
            "{lines:?}"
        );
    }

    #[test]
    fn an_unhandled_message_is_counted_and_writes_no_line() {
        let mut r = ClientReceiver::new(true);
        for _ in 0..2 {
            let repair = game_sim::protocol::to_client::RepairObject::default();
            r.deliver(None, 1, ToClient::Server(repair.into()));
        }
        assert_eq!(
            r.unported.get("FLPACKET_SERVER_REPAIROBJECT"),
            Some(&2),
            "{:?}",
            r.unported
        );
        assert!(
            r.log
                .as_ref()
                .map(IClientLog::lines)
                .unwrap_or_default()
                .is_empty()
        );
    }

    #[test]
    fn a_target_is_logged_as_the_cpp_client_logs_it() {
        let mut r = ClientReceiver::new(true);
        let target = SetTarget {
            object_id: 0x12,
            target_id: 0xc,
            sub_obj_id: 0xffff,
            target_sub_obj_id: 0xffff,
        };
        r.deliver(None, 1, ToClient::Common(target.into()));
        assert!(r.unported.is_empty());
        // In single player the shared world already holds the target.
        assert!(r.unported_effects.is_empty());
        assert_eq!(
            r.log.as_ref().map(IClientLog::lines).unwrap_or_default(),
            [
                r#"{"frame":0,"seq":1,"slot":4,"m":"SendCommonSetTarget","a":{"ClientId":1,"Info":"12000000ffff00000c000000ffff0000"}}"#,
            ]
        );
    }

    /// `HudMessageQueueRequestRankRefresh` makes the rank pending (-1) and
    /// asks with a zeroed block; slot 99's answer (as run r1 of
    /// `base_screens.txt` logs it at each dealer's open) stores its first
    /// dword (`SetPlayerRankLevelbaseline`).
    #[test]
    fn the_rank_answer_sets_the_rank_level_as_the_cpp_client_logs_it() {
        let mut r = ClientReceiver::new(true);
        assert_eq!(r.player.rank_level, 0);
        let request = r.player.request_rank_refresh();
        assert_eq!(request.data, [0; 4]);
        assert_eq!(r.player.rank_level, -1);
        let answer = RequestRankLevel {
            data: vec![0, 0, 0, 0],
        };
        r.deliver(None, 1, ToClient::Common(answer.into()));
        assert_eq!(r.player.rank_level, 0);
        r.deliver(
            None,
            1,
            ToClient::Common(
                RequestRankLevel {
                    data: 7i32.to_le_bytes().to_vec(),
                }
                .into(),
            ),
        );
        assert_eq!(r.player.rank_level, 7);
        assert!(r.unported.is_empty() && r.unported_effects.is_empty());
        assert_eq!(
            r.log.as_ref().map(IClientLog::lines).unwrap_or_default(),
            [
                r#"{"frame":0,"seq":1,"slot":99,"m":"SendCommonRequestRankLevel","a":{"ClientId":1,"Data":"00000000","Size":4}}"#,
                r#"{"frame":0,"seq":2,"slot":99,"m":"SendCommonRequestRankLevel","a":{"ClientId":1,"Data":"07000000","Size":4}}"#,
            ]
        );
    }

    /// Slot 72's `BestPathObjectivesChanged`: a record's bits 0x80, 0x20
    /// and 0x10 reach the story star (`StoryStarReset`,
    /// `StoryStarAddHistory`, `StoryStarPushPending`) after the messages
    /// queued before it, in order (D2018).
    #[test]
    fn the_objectives_story_requests_are_queued_for_the_story_star() {
        use game_sim::protocol::fmtstr::FmtStr;
        use game_sim::protocol::to_client::MissionObjective;
        let mut r = ClientReceiver::new(true);
        let message = SetMissionMessage {
            kind: 8,
            text: FmtStr::new(0x1234).flatten().expect("flattens"),
        };
        r.deliver(None, 1, ToClient::Server(message.into()));
        let mut marker = FmtStr::new(100);
        marker.append_base(0x77);
        let info = SetMissionObjectives {
            field_00: 9,
            state: 3,
            text_a: FmtStr::new(50).flatten().unwrap(),
            text_b: FmtStr::new(51).flatten().unwrap(),
            objectives: vec![MissionObjective {
                state: 0xb3,
                text: marker.flatten().expect("flattens"),
            }],
        };
        r.deliver(None, 1, ToClient::Server(info.into()));
        assert_eq!(
            r.player.story_events,
            [
                StoryEvent::Message(FmtStr::new(0x1234), 8),
                StoryEvent::Reset,
                StoryEvent::AddHistory(marker.clone()),
                StoryEvent::PushPending(marker),
            ]
        );
        assert!(r.player.best_paths.story_requests.is_empty());
    }

    /// PT159: the level the server sets goes to the story star's banner in
    /// single player, and only there.
    #[test]
    fn a_new_level_is_queued_for_the_story_star() {
        let rank = MiscObjUpdate {
            flags: 0x44,
            field_24: 1,
            field_2c: 7,
            ..MiscObjUpdate::default()
        };
        for (single, events) in [(true, vec![StoryEvent::RankUp(7)]), (false, Vec::new())] {
            let mut r = ClientReceiver::new(single);
            r.single_player = single;
            r.deliver(None, 1, ToClient::Server(rank.clone().into()));
            assert_eq!(r.player.story_events, events);
        }
    }

    #[test]
    fn mission_messages_and_logs_are_queued_for_the_story_star_in_order() {
        use game_sim::protocol::common::SetMissionLog;
        use game_sim::protocol::fmtstr::FmtStr;
        let mut r = ClientReceiver::new(true);
        let message = SetMissionMessage {
            kind: 8,
            text: FmtStr::new(0x1234).flatten().expect("flattens"),
        };
        r.deliver(None, 1, ToClient::Server(message.into()));
        r.deliver(
            None,
            1,
            ToClient::Common(SetMissionLog { data: vec![0; 8] }.into()),
        );
        assert!(r.unported_effects.is_empty());
        assert_eq!(
            r.player.story_events,
            [
                StoryEvent::Message(FmtStr::new(0x1234), 8),
                StoryEvent::LoadHistory(vec![0; 8]),
            ]
        );
    }

    /// The ship standing on its pad is built again with each collision
    /// group list, and with a new archetype and the player's equipment.
    #[test]
    fn the_gf_ship_is_rebuilt_with_the_groups_and_the_archetype() {
        use player_equipment::GfShipCall::Rebuild;
        let mut r = ClientReceiver::new(true);
        let groups = || ToClient::Server(SetCollisionGroups { groups: Vec::new() }.into());
        r.deliver(None, 1, groups());
        assert_eq!(r.player.gf_ship, None, "no ship stands");
        r.player.gf_ship = Some(Vec::new());
        r.deliver(None, 1, groups());
        r.set_ship_arch(None, 1, 0x1234);
        r.set_ship_arch(None, 1, 0x1234);
        assert_eq!(
            r.player.gf_ship,
            Some(vec![
                Rebuild {
                    ship: None,
                    equipment: None
                },
                Rebuild {
                    ship: Some(0x1234),
                    equipment: Some(Vec::new())
                },
            ])
        );
    }

    #[test]
    fn hull_status_and_collision_groups_go_to_the_selected_record() {
        use game_sim::protocol::records::CollisionGroup;
        use game_sim::protocol::to_client::SetHullStatus;
        let mut r = ClientReceiver::new(true);
        // Without a selected character only the log and the count change.
        r.deliver(
            None,
            1,
            ToClient::Server(SetHullStatus { value: 0.5 }.into()),
        );
        r.login.selected = Some(CharacterRecord {
            hull_status: 1.0,
            ..CharacterRecord::default()
        });
        r.deliver(
            None,
            1,
            ToClient::Server(SetHullStatus { value: 0.75 }.into()),
        );
        let groups = vec![
            CollisionGroup { id: 3, health: 1.0 },
            CollisionGroup {
                id: 7,
                health: 0.25,
            },
        ];
        let message = SetCollisionGroups {
            groups: groups.clone(),
        };
        r.deliver(None, 1, ToClient::Server(message.into()));
        assert!(r.unported.is_empty() && r.unported_effects.is_empty());
        let record = r.login.selected.as_ref().expect("the record");
        assert_eq!(record.hull_status, 0.75);
        assert_eq!(record.collision_groups, groups);
        assert_eq!(r.player.collision_generation, 1);
        assert_eq!(
            r.log.as_ref().map(IClientLog::lines).unwrap_or_default(),
            [
                r#"{"frame":0,"seq":1,"slot":22,"m":"SendServerSetHullStatus","a":{"ClientId":1,"HullStatus":"3f000000"}}"#,
                r#"{"frame":0,"seq":2,"slot":22,"m":"SendServerSetHullStatus","a":{"ClientId":1,"HullStatus":"3f400000"}}"#,
                r#"{"frame":0,"seq":3,"slot":23,"m":"SendServerSetCollisionGroups","a":{"ClientId":1,"Groups":[[3,"3f800000"],[7,"3e800000"]]}}"#,
            ]
        );
    }

    #[test]
    fn a_pop_up_is_logged_and_queued_for_the_mission_message() {
        let mut r = ClientReceiver::new(true);
        let title = FmtStr::new(0x1234);
        let text = FmtStr::new(0x5678);
        let pop_up = PopUpDialog {
            data_a: title.flatten().expect("the title"),
            data_b: text.flatten().expect("the text"),
            field_10: 5,
        };
        r.deliver(None, 1, ToClient::Common(pop_up.into()));
        assert!(r.unported.is_empty() && r.unported_effects.is_empty());
        assert_eq!(
            r.log.as_ref().map(IClientLog::lines).unwrap_or_default(),
            [
                r#"{"frame":0,"seq":1,"slot":95,"m":"SendCommonPopUpDialog","a":{"ClientId":1,"Title":"present","Text":"present","Buttons":5}}"#,
            ]
        );
        let queued = &r.player.pop_ups;
        assert_eq!(queued.len(), 1);
        assert_eq!(
            (queued[0].0.mad_lib_id, queued[0].1.mad_lib_id, queued[0].2),
            (0x1234, 0x5678, 5)
        );
    }

    #[test]
    fn a_scan_notice_needs_the_player_ship_and_the_cargo_sync_is_logged() {
        use game_sim::protocol::to_client::ScanNotify;
        let mut r = ClientReceiver::new(true);
        let scan = ScanNotify {
            field_00: 0x55,
            field_04: 0x1234,
        };
        r.deliver(None, 1, ToClient::Server(scan.into()));
        // No player ship: logged, not queued.
        assert!(r.player.scan_notices.is_empty());
        let cargo = RemoteObjectCargoUpdate {
            object_id: 0x55,
            flag: 1,
            records: Vec::new(),
        };
        r.deliver(None, 1, ToClient::Server(cargo.into()));
        // In single player the shared world holds the cargo.
        assert!(r.unported.is_empty() && r.unported_effects.is_empty());
        assert_eq!(
            r.log.as_ref().map(IClientLog::lines).unwrap_or_default(),
            [
                r#"{"frame":0,"seq":1,"slot":109,"m":"SendServerScanNotify","a":{"ClientId":1,"ScannerId":85,"GoodId":4660}}"#,
                r#"{"frame":0,"seq":2,"slot":85,"m":"SendServerRemoteObjectCargoUpdate","a":{"ClientId":1,"ObjectId":85,"Cargo":[],"Flag":1}}"#,
            ]
        );
    }

    /// A costume hint's thirteen words: the parts, eight accessories and
    /// their count. Another kind, or fewer bytes, asks for nothing.
    #[test]
    fn a_costume_hint_is_kept_for_the_comm() {
        let mut r = ClientReceiver::new(true);
        let words = [1u32, 2, 3, 4, 10, 11, 0, 0, 0, 0, 0, 0, 2];
        let data: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        for hint in [
            LoadHint {
                kind: 1,
                data: data.clone(),
            },
            LoadHint {
                kind: 2,
                data: data.clone(),
            },
            LoadHint {
                kind: 1,
                data: data[..48].to_vec(),
            },
        ] {
            r.deliver(None, 1, ToClient::Server(hint.into()));
        }
        let kept = crate::hud::comm::CommCostume {
            parts: [1, 2, 3, 4],
            accessories: vec![10, 11],
        };
        assert_eq!(r.player.comm_costume_hints, [kept]);
        assert!(r.unported_effects.is_empty());
    }

    #[test]
    fn the_objective_mark_and_voice_slots_are_logged_as_the_oracle_logs_them() {
        use game_sim::protocol::to_client::SendNnMessage;
        let mut r = ClientReceiver::new(true);
        let replace = ReplaceMissionObjective {
            field_00: 7,
            state: 0x102,
            text: game_sim::protocol::fmtstr::FmtStr::new(0x1234)
                .flatten()
                .expect("flattens"),
            local_objective_type: Some(3),
        };
        r.deliver(None, 1, ToClient::Server(replace.into()));
        let state = SetMissionObjectiveState {
            field_00: 7,
            field_04: 2,
            field_08: 1,
        };
        r.deliver(None, 1, ToClient::Server(state.into()));
        // No such object: logged, nothing marked.
        let mark = MarkObj {
            object_id: 0x55,
            mark_type: 0xff,
        };
        r.deliver(None, 1, ToClient::Server(mark.into()));
        r.deliver(None, 1, ToClient::Server(SendNnMessage { value: 9 }.into()));
        assert!(r.unported.is_empty() && r.unported_effects.is_empty());
        assert_eq!(r.player.nn_voice_requests, [(9, false)]);
        assert!(r.objects.watch_list.is_empty());
        assert_eq!(
            r.log.as_ref().map(IClientLog::lines).unwrap_or_default(),
            [
                r#"{"frame":0,"seq":1,"slot":71,"m":"SendServerReplaceMissionObjective","a":{"ClientId":1,"Info":{"Field_0x00":7,"Text":"present","ObjectiveType":3,"State":2}}}"#,
                r#"{"frame":0,"seq":2,"slot":73,"m":"SendServerSetMissionObjectiveState","a":{"ClientId":1,"Info":"070000000200000001000000"}}"#,
                r#"{"frame":0,"seq":3,"slot":75,"m":"SendServerMarkObj","a":{"ClientId":1,"ObjectId":85,"MarkType":-1}}"#,
                r#"{"frame":0,"seq":4,"slot":69,"m":"SendServerSendNNMessage","a":{"ClientId":1,"MessageId":9}}"#,
            ]
        );
    }

    #[test]
    fn the_player_counts_are_stored_and_logged() {
        use game_sim::protocol::to_client::{SetMissionFailures, SetMissionSuccesses, SetNumKills};
        let mut r = ClientReceiver::new(true);
        r.deliver(None, 1, ToClient::Server(SetNumKills { value: 12 }.into()));
        r.deliver(
            None,
            1,
            ToClient::Server(SetMissionSuccesses { value: 3 }.into()),
        );
        r.deliver(
            None,
            1,
            ToClient::Server(SetMissionFailures { value: u32::MAX }.into()),
        );
        assert!(r.unported.is_empty() && r.unported_effects.is_empty());
        let p = &r.player;
        assert_eq!(
            (p.num_kills, p.mission_successes, p.mission_failures),
            (12, 3, u32::MAX)
        );
        assert_eq!(
            r.log.as_ref().map(IClientLog::lines).unwrap_or_default(),
            [
                r#"{"frame":0,"seq":1,"slot":78,"m":"SendServerSetNumKills","a":{"ClientId":1,"NumKills":12}}"#,
                r#"{"frame":0,"seq":2,"slot":79,"m":"SendServerSetMissionSuccesses","a":{"ClientId":1,"NumSuccesses":3}}"#,
                r#"{"frame":0,"seq":3,"slot":80,"m":"SendServerSetMissionFailures","a":{"ClientId":1,"NumFailures":-1}}"#,
            ]
        );
    }

    #[test]
    fn the_interface_notification_keeps_the_window_values() {
        let mut r = ClientReceiver::new(true);
        let target = u32::from(neuron_core::id::make_id(b"target_window"));
        let status = u32::from(neuron_core::id::make_id(b"status_window"));
        for (notif_type, value) in [(target, 0.5f32), (status, 2.0), (7, 9.0)] {
            let m = CfgInterfaceNotification {
                notif_type,
                enable: 1,
                param: value.to_bits(),
            };
            r.deliver(None, 1, ToClient::Server(m.into()));
        }
        assert!(r.unported.is_empty() && r.unported_effects.is_empty());
        assert_eq!(
            (r.player.target_window_value, r.player.status_window_value),
            (0.5, 2.0)
        );
        let lines = r.log.as_ref().map(IClientLog::lines).unwrap_or_default();
        assert_eq!(
            lines[2],
            r#"{"frame":0,"seq":3,"slot":76,"m":"SendServerCfgInterfaceNotification","a":{"ClientId":1,"Info":"070000000000104101000000"}}"#
        );
    }

    #[test]
    fn the_reputation_slots_are_logged() {
        use game_sim::protocol::to_client::Relation;
        let mut r = ClientReceiver::new(true);
        let attitude = AdjustAttitude {
            field_00: 5,
            field_04: -0.25,
        };
        r.deliver(None, 1, ToClient::Server(attitude.into()));
        let feelings = SetGroupFeelings {
            name: b"li_n_grp\0".to_vec(),
            relations: vec![Relation {
                feeling: 1.0,
                group_id: 9,
            }],
        };
        r.deliver(None, 1, ToClient::Server(feelings.into()));
        assert_eq!(
            r.log.as_ref().map(IClientLog::lines).unwrap_or_default(),
            [
                r#"{"frame":0,"seq":1,"slot":67,"m":"SendServerAdjustAttitude","a":{"ClientId":1,"Info":"05000000000080be"}}"#,
                r#"{"frame":0,"seq":2,"slot":82,"m":"SendServerSetGroupFeelings","a":{"ClientId":1,"Info":{"Name":"6c695f6e5f6772700000000000000000","RelationCount":1,"Relations":[[9,"3f800000"]]}}}"#,
            ]
        );
        assert_eq!(r.unported_effects.len(), 2);
    }

    #[test]
    fn a_cargo_update_of_the_player_ship_adds_changes_or_removes_the_item() {
        let mut r = ClientReceiver::new(true);
        r.player.character_id = 0x12;
        let update = |count: u16, object_id: u32| ObjectCargoUpdate {
            object_id,
            arch_id: 0xabc,
            equip_id: 7,
            count,
            status: 1.0,
            mission: 0,
        };
        // Another ship's cargo: logged only.
        r.deliver(None, 1, ToClient::Server(update(5, 0x13).into()));
        assert!(r.player.equipment.is_empty());
        r.deliver(None, 1, ToClient::Server(update(5, 0x12).into()));
        assert_eq!(
            r.player
                .equipment
                .iter()
                .map(|e| (e.id, e.arch_id, e.count, e.hardpoint.clone()))
                .collect::<Vec<_>>(),
            [(7, 0xabc, 5, Vec::new())]
        );
        r.deliver(None, 1, ToClient::Server(update(2, 0x12).into()));
        assert_eq!(r.player.equipment[0].count, 2);
        r.deliver(None, 1, ToClient::Server(update(0, 0x12).into()));
        assert!(r.player.equipment.is_empty());
        assert_eq!(r.player.equip_generation, 3);
        // A mission's cargo keeps its mark.
        let mission = ObjectCargoUpdate {
            mission: 1,
            ..update(1, 0x12)
        };
        r.deliver(None, 1, ToClient::Server(mission.into()));
        assert!(player_equipment::is_mission(&r.player.equipment[0]));
        assert!(r.unported_effects.is_empty());
        let lines = r.log.as_ref().map(IClientLog::lines).unwrap_or_default();
        assert_eq!(
            lines[1],
            r#"{"frame":0,"seq":2,"slot":86,"m":"SendServerObjectCargoUpdate","a":{"ClientId":1,"ObjectId":18,"Item":{"Cached":0,"Id":7,"ArchId":2748,"Hardpoint":"BAY","bEquipped":0,"Health":"3f800000","Count":5,"bMission":false,"Owner":0}}}"#
        );
    }

    #[test]
    fn the_start_up_calls_are_logged_and_set_the_login_state() {
        let mut r = ClientReceiver::new(true);
        assert!(r.startup(1, 0x36d9));
        r.deliver(
            None,
            1,
            ToClient::Server(ConnectResponse { value: 1 }.into()),
        );
        r.deliver(None, 1, ToClient::Server(LoginResponse { value: 3 }.into()));
        r.deliver(None, 1, ToClient::Server(CharacterInfo::default().into()));
        r.shutdown();
        assert!(r.login.connected && r.login.server_connected);
        assert_eq!((r.login.connection_id, r.login.login_status), (1, 3));
        assert!(r.login.character_info_arrived && r.login.login_response);
        assert_eq!(
            r.log.as_ref().map(IClientLog::lines).unwrap_or_default(),
            [
                r#"{"frame":0,"seq":1,"slot":10,"m":"Startup","a":{"MaxPlayers":1,"Port":14041}}"#,
                r#"{"frame":0,"seq":1,"slot":10,"m":"Startup","r":true}"#,
                r#"{"frame":0,"seq":2,"slot":11,"m":"OnConnect","a":{"ClientId":1}}"#,
                r#"{"frame":0,"seq":3,"slot":12,"m":"SendServerLoginResponse","a":{"ClientId":1,"Status":3}}"#,
                r#"{"frame":0,"seq":4,"slot":13,"m":"SendServerCharacterInfo","a":{"ClientId":1,"Characters":"present"}}"#,
                r#"{"frame":0,"seq":5,"slot":15,"m":"Shutdown","a":{}}"#,
            ]
        );
    }

    /// A single-player world with the factions `A` and `B`, the dynamic
    /// vibes 100 (an NPC's) and 200 (the player's, client 1) and a ship
    /// (id 11, vibe 100); the factions' ids.
    fn vibe_world() -> (World, game_sim::object::ObjHandle, u32, u32) {
        use game_sim::data::archetype::eq_obj::Ship;
        use game_sim::data::config::GameData;
        use game_sim::data::reputation::group_id;
        use game_sim::object::world::{ShipSpawn, WorldConfig};
        let mut data = GameData::default();
        let ship = Ship::new(&mut data.strings);
        data.archetypes.ships.insert(0x1234, ship);
        let config = WorldConfig {
            single_player: true,
            ..WorldConfig::default()
        };
        let mut world = World::new(std::sync::Arc::new(data), config);
        world.load_system(7);
        world.reputation_mut().set(b"fc_a_grp", &[]);
        world.reputation_mut().set(b"fc_b_grp", &[]);
        let (a, b) = (group_id(b"fc_a_grp"), group_id(b"fc_b_grp"));
        let (vibes, _) = world.vibes();
        vibes.alloc(100);
        vibes.alloc(200);
        vibes.set_client_id(200, 1);
        let h = world
            .spawn_ship(
                7,
                &ShipSpawn {
                    id: Some(11),
                    vibe: 100,
                    ..ShipSpawn::new(
                        0x1234,
                        0,
                        neuron_core::math::Vector::ZERO,
                        neuron_core::math::Matrix::IDENTITY,
                    )
                },
            )
            .unwrap();
        (world, h, a, b)
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    #[test]
    fn the_reputation_messages_change_the_sessions_store() {
        use game_sim::protocol::to_client::Relation;
        let (mut world, _, a, b) = vibe_world();
        let mut r = ClientReceiver::new(false);
        r.login.char_select = Some(game_sim::protocol::to_client::CharSelectVerified {
            rep_instance: 200,
            time: 0.0,
        });
        let feelings = SetGroupFeelings {
            name: b"fc_a_grp\0".to_vec(),
            relations: vec![Relation {
                feeling: 0.75,
                group_id: b,
            }],
        };
        r.deliver(Some(&mut world), 1, ToClient::Server(feelings.into()));
        assert_eq!(world.reputation().feelings_towards(a, b), (0, Some(0.75)));
        let attitude = AdjustAttitude {
            field_00: 100,
            field_04: -0.25,
        };
        r.deliver(Some(&mut world), 1, ToClient::Server(attitude.into()));
        // The change is the attitude the ship's vibe then has.
        let (vibes, rep) = world.vibes();
        assert_eq!(vibes.attitude_towards(100, 200, rep), (0, -0.25));
        assert!(r.unported_effects.is_empty());
    }

    #[test]
    fn a_single_player_reputation_sets_the_shared_vibe_as_vibe_set_would() {
        use game_sim::protocol::to_client::Relation;
        let (mut world, _, a, b) = vibe_world();
        let mut r = ClientReceiver::new(true);
        let mut catalog = neuron_core::catalog::TextCatalog::new();
        catalog
            .add_string(77, wide("Hawkins of the Far Reach"))
            .unwrap();
        let mut catalogs = neuron_core::catalog::TextCatalogs::new();
        catalogs.register(Some(catalog));
        r.catalogs = Some(std::rc::Rc::new(catalogs));
        // The server's record, which the client's write replaces: a rank
        // and a delta the message does not carry.
        let (vibes, rep) = world.vibes();
        vibes.set_rank(100, 9);
        vibes.adjust_attitude(100, 200, 0.25, rep);
        let mut display = wide("Trent");
        display.push(0);
        let mut info = SetReputation {
            target: 100,
            affiliation: a,
            display_name: display,
            names: (
                FmtStr::new(0x111).flatten().unwrap(),
                FmtStr::new(0).flatten().unwrap(),
            ),
            relations: vec![
                Relation {
                    group_id: b,
                    feeling: -0.5,
                },
                Relation {
                    group_id: 0xdead,
                    feeling: 0.75,
                },
            ],
            attitude: 0.0,
        };
        let mut expected = world.vibes().0.clone();
        expected.set(
            100,
            a,
            9,
            &[(b, -0.5), (0xdead, 0.75)],
            &FmtStr::new(0x111),
            &FmtStr::new(0),
            &wide("Trent"),
            world.vibes().1,
        );
        r.deliver(Some(&mut world), 1, ToClient::Server(info.clone().into()));
        let v = world.vibes().0.dynamic[&100].clone();
        assert_eq!(v, expected.dynamic[&100]);
        assert_eq!(v.affiliation, a);
        assert_eq!(v.affiliation_group, Some(a));
        assert_eq!(v.rank, 9);
        assert_eq!(v.group_feelings, [(b, -0.5)]);
        assert_eq!(v.display_name, wide("Trent"));
        assert_eq!(v.deltas, [(200, 0.25)]);
        // A second name with a mad-lib is printed into 0x18 characters as
        // the display name.
        info.names.1 = FmtStr::new(77).flatten().unwrap();
        r.deliver(Some(&mut world), 1, ToClient::Server(info.into()));
        let v = &world.vibes().0.dynamic[&100];
        assert_eq!(v.display_name, wide("Hawkins of the Far Reac"));
        assert_eq!(v.name2.mad_lib_id, 77);
        assert!(r.unported_effects.is_empty());
        // The call is logged as before, without the attitude.
        assert!(log_lines(&r)[0].contains(r#""m":"SendServerSetReputation""#));
    }

    #[test]
    fn a_reputation_for_an_unknown_vibe_or_without_a_world_changes_nothing() {
        let (mut world, _, a, _) = vibe_world();
        let mut r = ClientReceiver::new(false);
        let before = world.vibes().0.clone();
        let info = SetReputation {
            target: 300,
            affiliation: a,
            ..SetReputation::default()
        };
        r.deliver(Some(&mut world), 1, ToClient::Server(info.clone().into()));
        assert_eq!(world.vibes().0.dynamic, before.dynamic);
        assert!(r.unported_effects.is_empty());
        r.deliver(None, 1, ToClient::Server(info.into()));
        assert_eq!(r.unported_effects.get("SendServerSetReputation"), Some(&1));
    }

    #[test]
    fn a_multiplayer_reputation_sets_the_attitude_and_affiliation() {
        let (mut world, _, a, _) = vibe_world();
        let mut r = ClientReceiver::new(false);
        r.single_player = false;
        let info = SetReputation {
            target: 300,
            affiliation: a,
            attitude: -0.75,
            ..SetReputation::default()
        };
        r.deliver(Some(&mut world), 1, ToClient::Server(info.into()));
        let v = &world.vibes().0.dynamic[&300];
        assert_eq!(v.attitude_towards_player, -0.75);
        assert_eq!(v.affiliation, a);
    }

    /// `NotifyCharacterSelectComplete` outside single player: the player's
    /// vibe, which the reputation before it made, takes the connection's
    /// id, so a later change of the player's affiliation is kept under it
    /// for the chat (PT252).
    #[test]
    fn the_selected_players_vibe_takes_the_connections_id() {
        use game_sim::protocol::to_client::CharSelectVerified;
        for single_player in [false, true] {
            let (mut world, _, a, b) = vibe_world();
            world.vibes().0.mode = if single_player {
                game_sim::data::vibe::VibeMode::SinglePlayer
            } else {
                game_sim::data::vibe::VibeMode::MultiplayerClient
            };
            let mut r = ClientReceiver::new(false);
            r.single_player = single_player;
            r.login.connection_id = 9;
            world.vibes().0.alloc(300);
            let reputation = SetReputation {
                target: 300,
                affiliation: a,
                ..SetReputation::default()
            };
            r.deliver(Some(&mut world), 9, ToClient::Server(reputation.into()));
            let verified = CharSelectVerified {
                rep_instance: 300,
                time: 0.0,
            };
            r.deliver(Some(&mut world), 9, ToClient::Server(verified.into()));
            let own = if single_player { 0 } else { 9 };
            assert_eq!(world.vibes().0.client_id(300), own);
            if single_player {
                continue;
            }
            r.player.character_id = 12;
            let update = MiscObjUpdate {
                flags: 0x28,
                field_28: 12,
                field_54: b,
                ..MiscObjUpdate::default()
            };
            r.deliver(Some(&mut world), 9, ToClient::Server(update.into()));
            let vibes = world.vibes().0;
            assert_eq!(vibes.affiliation(300, false).1, b);
            assert_eq!(vibes.changed_affiliations.get(&9), Some(&a));
        }
    }

    #[test]
    fn an_affiliation_update_sets_the_objects_or_the_players_vibe() {
        let (mut world, h, a, b) = vibe_world();
        let mut r = ClientReceiver::new(true);
        r.objects.register(
            ClientObject {
                id: 11,
                kind: ClientObjectKind::Ship,
                archetype: 0,
                handle: Some(h),
                remote_physics: false,
            },
            &world,
        );
        r.login.char_select = Some(game_sim::protocol::to_client::CharSelectVerified {
            rep_instance: 200,
            time: 0.0,
        });
        r.player.character_id = 12;
        let update = |r: &mut ClientReceiver, world: Option<&mut World>, object: u32, aff: u32| {
            let m = MiscObjUpdate {
                flags: 0x28,
                field_28: object,
                field_54: aff,
                ..MiscObjUpdate::default()
            };
            r.deliver(world, 1, ToClient::Server(m.into()));
        };
        let affiliation = |world: &mut World, vibe: i32| world.vibes().0.affiliation(vibe, false).1;
        // The object's vibe, as `SetAffiliation(.., true)` sets it.
        let mut expected = world.vibes().0.clone();
        expected.set_affiliation(100, a, true, world.vibes().1);
        update(&mut r, Some(&mut world), 11, a);
        assert_eq!(world.vibes().0.dynamic, expected.dynamic);
        assert_eq!(world.vibes().0.dynamic[&100].affiliation_group, Some(a));
        assert_eq!(
            affiliation(&mut world, 200),
            game_sim::data::vibe::NO_AFFILIATION
        );
        // Not an object: the player's vibe when the id is the player's
        // ship, else nothing.
        update(&mut r, Some(&mut world), 13, b);
        assert_eq!(
            affiliation(&mut world, 200),
            game_sim::data::vibe::NO_AFFILIATION
        );
        update(&mut r, Some(&mut world), 12, b);
        assert_eq!(affiliation(&mut world, 200), b);
        assert_eq!(affiliation(&mut world, 100), a);
        // An unknown faction is refused (-3).
        update(&mut r, Some(&mut world), 12, 0xdead);
        assert_eq!(affiliation(&mut world, 200), b);
        assert!(r.unported_effects.is_empty());
        // Without a world: counted.
        update(&mut r, None, 11, b);
        assert_eq!(
            r.unported_effects.get("SendServerMiscObjUpdateAffiliation"),
            Some(&1)
        );
        assert_eq!(affiliation(&mut world, 100), a);
        assert!(log_lines(&r)[0].contains(r#""slot":116"#));
    }

    /// The launchers' targets of the munition creates: a dropped one's
    /// position plus 1e10 times its velocity, a guided one's position
    /// minus 1e10 times its orientation's third column (the identity's is
    /// +z, so the target lies far down -z).
    #[test]
    fn the_munitions_launchers_fire_far_along_them() {
        let t = dropped_target([1.0, 2.0, 3.0], [0.0, 0.5, -1.0]);
        assert_eq!((t.x, t.y, t.z), (1.0, 5.0e9, -1.0e10));
        let g = guided_target([10.0, 0.0, 0.0], [1.0, 0.0, 0.0, 0.0]);
        assert_eq!((g.x, g.y, g.z), (10.0, 0.0, -1.0e10));
    }
}
