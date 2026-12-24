//! The gameflow's scene-script sequences (`gf_script_object.cpp`, work
//! package P5.9): the script manager (`FGfScriptManager`), its sequences
//! (`FGfScriptSequence`), their script slots (`FGfScriptEntry`) and the
//! script each slot runs (`FGfScript`), over the client's scene-script
//! engine (`SceneProgramLoad`).
//!
//! A sequence plays its entries one after another; an entry's kind picks
//! the next one (`NextEntryIndex`): 0 goes on, 5 (traffic) repeats, and the
//! offer kinds 1 to 4 and 6 branch on the player's answer. The script's
//! clock is the engine's; it finishes at the script's duration unless it
//! loops.
//!
//! What a sequence does to the rest of the client (the fade, the
//! letterbox, the cursor and the hotspots, the room camera, the ducking of
//! the room's audio, the location change and `RTCDone`) goes through the
//! [`SequenceHost`] the caller hands in. The scripts spawn no objects yet
//! (`FGfScript::Spawn` and the `SceneScript_*` components, divergence
//! D1705), so they play no sounds and no player pose is saved. The offer
//! and info entries open the offer box (`NN_OfferDialog`) through the host
//! and read its answer at the sequence's next update (D2016).

use game_sim::object::bounds::HardpointSummary;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;

use game_sim::data::config::GameData;
use game_sim::data::room::SetpointProps;
use game_sim::data::{DataSource, Reports};
use game_sim::protocol::base_props::CharacterProperties;
use game_sim::protocol::fmtstr::FmtStr;
use neuron_client::scene_script::playback::{EntityControls, Player};
use neuron_client::scene_script::{ScriptModule, build, load};
use neuron_client::ui::tree::NodeId;
use neuron_core::hash::{c_str, eq_ignore_case};
use neuron_core::num::trunc_to_i32;
use neuron_core::rng::CrtRand;

use super::body_calls::SharedBodies;
use super::character_object::{
    CharacterCx, CharacterDesc, CharacterLod, CharacterObject, SharedCharacter,
};
use super::room_camera::CameraDone;
use super::room_data::{RoomData, petal_category};
use super::room_runtime::{CharacterFind, LoadoutInputs, RoomRuntime, RuntimeProp, load_prop};
use super::scene_components::{
    Component, ComponentKind, Compound, Controls, Deformable, Frame, ScriptArch, ScriptLight,
    ScriptPsys, ScriptSound, SharedComponent, SharedPool, SharedSoundEvents, SharedSounds,
    SoundCommand, SoundEventNode, SpawnRecord, entity, key_flags,
};
use crate::engine_instance::InstanceEngine;
use neuron_core::anim::AnimScript;
use neuron_core::scene::InstanceId;

const SCENE_PROGRAM: &str = "Common\\SceneProgram.cpp";

/// `GScriptFile` of `gf_script_spawn.cpp`.
const SCRIPT_FILE: &str = "Client\\Gf\\Script.cpp";

/// `kSceneScriptEntitySound`.
const SOUND: i32 = 6;

/// The sequence's capacity (`new FGfScriptEntry[0x20]`).
pub const ENTRY_CAPACITY: usize = 0x20;

/// The entry kinds (`FGfScriptEntry::Kind`).
pub mod kind {
    /// A plain script.
    pub const PLAIN: i32 = 0;
    /// An offer (the offer dialog opens).
    pub const OFFER: i32 = 1;
    /// An Accept branch.
    pub const ACCEPT: i32 = 2;
    /// A Decline branch.
    pub const DECLINE: i32 = 3;
    /// An info box, then the Accept branch.
    pub const INFO: i32 = 4;
    /// A traffic script, which repeats.
    pub const TRAFFIC: i32 = 5;
    /// The branch of a group offer another player took.
    pub const OTHER: i32 = 6;
}

/// A loaded scene script (`IScriptEngine`, `SceneProgramLoad`).
pub struct SceneProgram {
    player: Player,
}

impl SceneProgram {
    /// `SceneProgramLoad(path)`: none for an empty path or a file that
    /// does not open (each with the reference's report); a file that does
    /// not run gives an engine with nothing in it, as the reference does
    /// not test `Slot4Load`.
    pub fn load(
        source: &dyn DataSource,
        path: &[u8],
        module: &mut ScriptModule,
        reports: &mut Reports,
    ) -> Option<SceneProgram> {
        let path = neuron_core::hash::c_str(path);
        if path.is_empty() {
            reports.push(
                SCENE_PROGRAM,
                0x18,
                "*** WARNING: Skipping null script filename...",
            );
            return None;
        }
        let Some(bytes) = source.read(path) else {
            reports.push(
                SCENE_PROGRAM,
                0x30,
                format!(
                    "*** ERROR: Cannot load script file {}",
                    String::from_utf8_lossy(path)
                ),
            );
            return None;
        };
        let mut player = Player::new();
        if let Ok(summary) = load(&mut module.vm, &bytes)
            && let Ok(scene) = build(&mut module.vm, &mut module.state, &bytes, summary, false)
        {
            player.load(&scene, summary.duration_ms);
        }
        Some(SceneProgram { player })
    }

    /// The engine's playback.
    #[must_use]
    pub fn player(&self) -> &Player {
        &self.player
    }

    /// The engine's playback, mutably.
    pub fn player_mut(&mut self) -> &mut Player {
        &mut self.player
    }

    /// `Slot17GetDuration`.
    #[must_use]
    pub fn duration(&self) -> i32 {
        self.player.duration()
    }

    /// `Slot19GetClock`.
    #[must_use]
    pub fn clock(&self) -> i32 {
        self.player.clock()
    }

    /// `SceneProgramGetCsys(engine, actor)`: the frame of the first
    /// DEFORMABLE entity whose `actor` property is `actor` (any case) or,
    /// for none, the first without one or with an actor other than
    /// `player`: its x and z, its floor height as y, its orientation; the
    /// identity when none matches.
    #[must_use]
    pub fn csys(&self, actor: Option<&[u8]>) -> Frame {
        let count = self.player.live_entity_count() as i32;
        for index in 0..count {
            let Some(e) = self.player.entity_snap(index) else {
                continue;
            };
            if e.kind != entity::DEFORMABLE {
                continue;
            }
            let own = self.player.user_prop(index, b"actor").map(c_str);
            let matched = match actor {
                None => own.is_none_or(|a| !eq_ignore_case(a, b"player")),
                Some(name) => own.is_some_and(|a| eq_ignore_case(a, c_str(name))),
            };
            if matched {
                return Frame {
                    pos: [e.pos[0], e.floor_height, e.pos[2]],
                    orient: e.orient,
                };
            }
        }
        Frame::IDENTITY
    }

    /// `GfScriptFindBackgroundAudio`: whether a SOUND entity's template
    /// is `BackgroundAmbient`, and whether one is `BackgroundMusic`.
    #[must_use]
    pub fn background_audio(&self) -> (bool, bool) {
        let mut ambient = false;
        let mut music = false;
        let count = self.player.live_entity_count() as i32;
        for index in 0..count {
            let Some(e) = self.player.entity_snap(index) else {
                continue;
            };
            if e.kind != SOUND {
                continue;
            }
            let template = e.template_name.unwrap_or_default();
            if eq_ignore_case(template, b"BackgroundAmbient") {
                ambient = true;
            } else if eq_ignore_case(template, b"BackgroundMusic") {
                music = true;
            }
        }
        (ambient, music)
    }
}

/// `FGfScript::ResolveCharacter(snap, actor)`: the character a DEFORMABLE
/// binds, taken over for the script (`TakeOverForScript` with the
/// script's `+0x55`; the own script it lets go is for the manager to
/// destroy). The `player` actor is the room's player character (none is
/// reported); a role (bartender, trader, shipdealer, equipment) the room's
/// character of that setpoint segment; otherwise by the binding mode: 1
/// the mirror's first, 2 the mirror's entry of the actor, 0 none (any
/// other is reported), then the sequence's own character of the actor;
/// still none, a new one from the template's costume at the entity's
/// pose, the sequence's own (its `Load`'s `rand()` step drawn).
#[allow(clippy::too_many_arguments)]
fn resolve_character(
    cx: &mut ScriptCx<'_>,
    room: Option<u32>,
    characters: &SharedSequenceCharacters,
    leftovers: &SharedLeftovers,
    bodies: &SharedBodies,
    bind_mode: i32,
    keep_own: bool,
    template: &[u8],
    pose: Frame,
    actor: Option<&[u8]>,
) -> Option<SharedCharacter> {
    let take = |c: SharedCharacter, host: &mut dyn SequenceHost| {
        super::walk_mode::release_for_script(bodies, &c, host);
        let letting_go = !keep_own && c.borrow().own_script.is_some();
        if letting_go {
            // The own script's DEFORMABLE `Stop` clears these before the take.
            let mut ch = c.borrow_mut();
            ch.light_group = 0;
            ch.layer = 0;
            ch.render_mode = 0;
        }
        let trace_mark = crate::oracle::trace::mark();
        if let Some(id) = c.borrow_mut().take_over_for_script(keep_own) {
            bodies.retire(id);
            leftovers.borrow_mut().doomed.push(Doomed {
                id,
                character: c.clone(),
                trace_mark,
            });
        }
        Some(c)
    };
    let is_player = actor.is_some_and(|a| eq_ignore_case(a, b"player"));
    let is_role = actor.is_some_and(|a| {
        [&b"bartender"[..], b"trader", b"shipdealer", b"equipment"]
            .iter()
            .any(|r| eq_ignore_case(a, r))
    });
    if is_player {
        let found = room.and_then(|r| {
            cx.rooms
                .room_character(r, CharacterFind::Player, cx.reports)
        });
        if found.is_none() {
            cx.reports.push(
                SCRIPT_FILE,
                0x358,
                "*** ERROR: Player hardpoint is missing, so script cannot connect to the player.",
            );
        }
        return found.and_then(|c| take(c, cx.host));
    }
    if is_role {
        let name = actor.unwrap_or_default();
        return room
            .and_then(|r| {
                cx.rooms
                    .room_character(r, CharacterFind::Name(name), cx.reports)
            })
            .and_then(|c| take(c, cx.host));
    }
    let mut found = match bind_mode {
        0 => None,
        1 => characters.borrow().first(),
        2 => actor.and_then(|a| characters.borrow().find(a)),
        _ => {
            cx.reports.push(
                SCRIPT_FILE,
                0x382,
                "*** ERROR: Invalid character binding method",
            );
            None
        }
    };
    if found.is_none() {
        found = characters.borrow().find_own(actor);
    }
    if found.is_none() {
        let game = cx.game?;
        let costume = game
            .costumes
            .get_costume(game_sim::data::costume::nickname_id(template), cx.reports);
        let props = CharacterProperties {
            costume: game_sim::protocol::costume::Costume {
                parts: costume.part_ids,
                accessories: costume.accessory_ids,
            },
            ..CharacterProperties::default()
        };
        let mut no_shared = CharacterLod::default();
        let object = CharacterObject::load(
            room.unwrap_or(0),
            &CharacterDesc {
                props: &props,
                placement: None,
                script_spatial: true,
                frame: pose,
            },
            &mut CharacterCx {
                game,
                engine: cx.engine.as_deref_mut(),
                reports: cx.reports,
                shared: &mut no_shared,
            },
        );
        // The rest of `FCharacterObject::Load` (`gf_character_object.cpp:
        // 665-675`): no self-update, no idle script (the costume's
        // properties name none), and the random fraction drawn
        // (`rand() / 32768`) whether or not there is a script to run on.
        let mut object = object;
        object.no_update = true;
        if let Some(rand) = cx.rand.as_deref_mut() {
            let _ = rand.rand();
        }
        let made = Rc::new(RefCell::new(object));
        characters
            .borrow_mut()
            .own
            .push((made.clone(), actor.map(<[u8]>::to_vec).unwrap_or_default()));
        found = Some(made);
    }
    found.and_then(|c| take(c, cx.host))
}

/// The source file the scripts' sounds' reports name (`GScriptSoundFile`).
const SCRIPT_SOUND_FILE: &str = "Client\\Gf\\ScriptSound.cpp";

/// `ScriptLight.cpp`, for the light reference's report.
const SCRIPT_LIGHT_FILE: &str = "Client\\GF\\ScriptLight.cpp";

/// The room camera a sequence saves at its setup and restores at its stop.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SavedCamera {
    /// The orientation (row-major), then the position.
    pub transform: [f32; 12],
    pub half_fov_x: f32,
    pub z_near: f32,
    pub z_far: f32,
}

/// What a sequence does to the rest of the client. Every call does
/// nothing by default.
pub trait SequenceHost {
    /// `GetFadeDuration`.
    fn fade_duration(&self) -> f32 {
        0.0
    }
    /// `SetFadeTarget(target, speed)`.
    fn set_fade_target(&mut self, _target: f32, _speed: f32) {}
    /// `SetFadeImmediate(level)`.
    fn set_fade_immediate(&mut self, _level: f32) {}
    /// `HoldGameflowTime`.
    fn hold_time(&mut self) {}
    /// `SetGameflowArrivalDelayMs`: the arrival caption waits for the
    /// script just added.
    fn set_arrival_delay(&mut self, _ms: u32) {}
    /// `NnArrivalTextShowRaw(delay, ids)`: a scene entity's caption
    /// (`TextStart` seconds, `TextString` resource id).
    fn arrival_text_show_raw(&mut self, _delay: f32, _ids: u32) {}
    /// The gameflow's skip latch (`GfScriptSequenceSkipLatch`).
    fn skip_latch(&self) -> bool {
        false
    }
    /// `SetLetterboxTarget(target, rate)`.
    fn letterbox(&mut self, _target: f32, _rate: f32) {}
    /// `LockHotspotInput` (true) or `UnlockHotspotInput`.
    fn lock_hotspots(&mut self, _locked: bool) {}
    /// `SetClientMouseCursorDrawFlag`.
    fn cursor_draw(&mut self, _on: bool) {}
    /// The room runtime's camera, for the room (`GetRoomRuntimeCamera`).
    fn room_camera(&mut self, _room: u32) -> Option<SavedCamera> {
        None
    }
    /// The room camera set back (`RoomCameraSetTransform` and its kin).
    fn restore_room_camera(&mut self, _room: u32, _camera: &SavedCamera) {}
    /// The room's ambience ducked (`FadeClientBackgroundAmbient(3, …)`
    /// and the Gf fade target), slowly or by the ducking config.
    fn duck_ambient(&mut self, _slow: bool) {}
    /// The room's ambience back to 0 dB.
    fn restore_ambient(&mut self, _slow: bool) {}
    /// The room's music ducked.
    fn duck_music(&mut self, _slow: bool) {}
    /// The room's music back to 0 dB.
    fn restore_music(&mut self, _slow: bool) {}
    /// `CharacterInfoDb::FlushQueuedScripts`.
    fn flush_queued_scripts(&mut self) {}
    /// The stop's location change: the mission briefing for the
    /// spaceflight location, else the room's change queued.
    fn move_to_location(&mut self, _location: u32) {}
    /// `RoomControlRequestCharacterScripts` on the room.
    fn request_character_scripts(&mut self, _room: u32) {}
    /// `IServer::RTCDone(session, id)`.
    fn rtc_done(&mut self, _id: u32) {}
    /// The stop's callback (`Callback(CallbackA, CallbackB, bArg)`).
    fn sequence_done(&mut self, _callback: CameraDone) {}
    /// Slot 29 (`IsFinished`) of the source a script sound's token holds;
    /// false without one.
    fn script_sound_finished(&mut self, _token: u32) -> bool {
        false
    }
    /// `Archetype::ISound::IsStreamer` of a `[Sound]` archetype.
    fn sound_is_streamer(&mut self, _sound_id: u32) -> bool {
        false
    }
    /// `ResolveVoice`'s `LookupClientVoice(profile)` and `FindMessage(msg)`:
    /// `Err(None)` without the profile, `Err(Some(name))` without the line
    /// (the profile's name); `Ok` without the client's sounds.
    ///
    /// # Errors
    ///
    /// As above.
    fn voice_check(&mut self, _profile: u32, _msg: u32) -> Result<(), Option<Vec<u8>>> {
        Ok(())
    }
    /// `WinFactoryCreate(window, "NN_OfferDialog", 0, 0)` and its `Open(kind,
    /// text, single, ...)`: the box, when the host has an interface.
    fn open_offer_dialog(
        &mut self,
        _window: &[u8],
        _kind: i32,
        _text: &FmtStr,
        _single: bool,
    ) -> Option<NodeId> {
        None
    }
    /// `KnowledgeMapLookupFmtStr(text)` and `NavMapRequestFocus` on what it
    /// names: the navigation map's pending focus, when the host has an
    /// interface.
    fn navmap_focus_text(&mut self, _text: &FmtStr) {}
    /// The answer the box's callback would have had since the last take
    /// (0 Accept, 1 Decline or Close).
    fn take_offer_answer(&mut self, _dialog: NodeId) -> Option<i32> {
        None
    }
    /// The box deleted (its slot 0 with 1).
    fn close_offer_dialog(&mut self, _dialog: NodeId) {}
    /// `IServer::MissionResponse(arg, mission, accepted, session)`.
    fn mission_response(&mut self, _arg: u32, _mission_id: u32, _accepted: bool) {}
    /// The Gf audio fade stepped (`TickClientAudioFade`); whether it
    /// moved.
    fn tick_audio_fade(&mut self, _seconds: f32) -> bool {
        false
    }
}

/// A host that does nothing.
pub struct NoHost;

impl SequenceHost for NoHost {}

/// What a sequence's calls need: the data the scripts load from, the
/// script module, the reports and the host.
pub struct ScriptCx<'a> {
    pub source: &'a dyn DataSource,
    pub module: &'a mut ScriptModule,
    pub reports: &'a mut Reports,
    pub host: &'a mut dyn SequenceHost,
    /// The game data (the RtcSlider of the entities' priorities); without
    /// it every entity is enabled.
    pub game: Option<&'a GameData>,
    /// The rooms' data, for the setpoints and cameras a script names.
    pub rooms: &'a dyn RoomSource,
    /// The engine the scripts' props are made in; without it they have no
    /// instance.
    pub engine: Option<&'a mut dyn InstanceEngine>,
    /// The C runtime's `rand`, when the caller has it.
    pub rand: Option<&'a mut CrtRand>,
    /// The light archetypes' client companions, for the running lights of
    /// the scripts' ships; `None` makes none.
    pub light_archs: Option<&'a crate::equip_light::LightArchDb>,
    /// The archetypes' level of detail companions, whose ranges go onto the
    /// models as they load; `None` leaves the models' own.
    pub lods: Option<&'a crate::arch_lod::ArchLods>,
}

/// The rooms' data by id (`GetRoomRuntimeRoomData`).
pub trait RoomSource {
    fn room_data(&self, room: u32) -> Option<&RoomData>;
    /// The room's base (`GetRoomRuntimeBaseId`), 0 when unknown.
    fn room_base(&self, _room: u32) -> u32 {
        0
    }
    /// `RoomControlFindProp`: the room's first prop named `name` (byte
    /// for byte): its instance and main script.
    fn room_prop(&self, _room: u32, _name: &[u8]) -> Option<RoomPropRef> {
        None
    }
    /// `GfObjectShip()` as a script in `room` finds it: `None` without a
    /// player's ship on a pad; else its engine instance (`None` without
    /// an engine).
    fn player_ship(&self, _room: u32) -> Option<Option<InstanceId>> {
        None
    }
    /// `GfObjectShip()->GetHardpointSummary()`: the summary its
    /// `Visuals.Populate` made of the ship's model before the loadout was
    /// attached; `None` without the ship.
    fn player_ship_summary(&self, _room: u32) -> Option<HardpointSummary> {
        None
    }
    /// The room's character `find` names
    /// ([`RoomRuntime::find_character`]).
    fn room_character(
        &self,
        _room: u32,
        _find: CharacterFind<'_>,
        _reports: &mut Reports,
    ) -> Option<SharedCharacter> {
        None
    }
}

/// A room prop a script's reference entity drives: its engine instance and
/// main script.
#[derive(Clone)]
pub struct RoomPropRef {
    pub instance: Option<InstanceId>,
    pub script: Option<Arc<AnimScript>>,
}

/// The player's ship on one of the runtime's pads (`FRoomShipPad`'s
/// `FObjectShip`): its engine instance.
#[must_use]
pub fn runtime_player_ship(runtime: &RoomRuntime) -> Option<Option<InstanceId>> {
    runtime
        .ships
        .iter()
        .find(|s| s.player)
        .map(|s| s.object.instance())
}

/// The player's ship's `Visuals.Summary` on one of the runtime's pads.
#[must_use]
pub fn runtime_player_ship_summary(runtime: &RoomRuntime) -> Option<HardpointSummary> {
    runtime
        .ships
        .iter()
        .find(|s| s.player)
        .map(|s| s.equipment.summary.clone())
}

/// A room runtime's props as `RoomControlFindProp` reads them.
#[must_use]
pub fn find_room_prop(runtime: &RoomRuntime, name: &[u8]) -> Option<RoomPropRef> {
    runtime
        .props
        .iter()
        .find(|p| p.name == name)
        .map(|p| RoomPropRef {
            instance: p.instance(),
            script: p.scripts.script.clone(),
        })
}

/// No rooms.
pub struct NoRooms;

impl RoomSource for NoRooms {
    fn room_data(&self, _room: u32) -> Option<&RoomData> {
        None
    }
}

/// One room's data.
impl RoomSource for (u32, &RoomData) {
    fn room_data(&self, room: u32) -> Option<&RoomData> {
        (room == self.0).then_some(self.1)
    }
}

/// A sequence's characters: those it binds (`Mirror`, `FGfMirrorDatabase`)
/// and those its scripts made (`+0x124`), each with its name.
#[derive(Debug, Default)]
pub struct SequenceCharacters {
    /// `Mirror`: a character (none for a listed key no slot holds) and
    /// its name (empty for none).
    pub mirror: Vec<(Option<SharedCharacter>, Vec<u8>)>,
    /// `+0x124`: the characters made for the sequence's DEFORMABLE
    /// entities, deleted with it.
    pub own: Vec<(SharedCharacter, Vec<u8>)>,
}

impl SequenceCharacters {
    /// `FGfMirrorDatabase::First`.
    #[must_use]
    pub fn first(&self) -> Option<SharedCharacter> {
        self.mirror.first().and_then(|(c, _)| c.clone())
    }

    /// `FGfMirrorDatabase::Find(name)`: the first entry of that name (any
    /// case).
    #[must_use]
    pub fn find(&self, name: &[u8]) -> Option<SharedCharacter> {
        self.mirror
            .iter()
            .find(|(_, n)| eq_ignore_case(n, c_str(name)))
            .and_then(|(c, _)| c.clone())
    }

    /// `FindCharacter(name)`: none for no name; the first own character of
    /// that name (any case).
    #[must_use]
    pub fn find_own(&self, name: Option<&[u8]>) -> Option<SharedCharacter> {
        let name = c_str(name?);
        self.own
            .iter()
            .find(|(_, n)| eq_ignore_case(n, name))
            .map(|(c, _)| c.clone())
    }
}

/// The player character's pose a script binding it saved (`bPlayerActor`,
/// `PlayerCsys`, `PlayerField94`, `PlayerDeformInstance`,
/// `PlayerCharacter`), which its sequence restores at the stop.
#[derive(Clone, Debug, PartialEq)]
pub struct PlayerSave {
    pub character: SharedCharacter,
    pub frame: Frame,
    pub height: f32,
}

/// A sequence's characters, shared with its scripts' spawns.
pub type SharedSequenceCharacters = Rc<RefCell<SequenceCharacters>>;

/// What the scripts leave for the manager and its host: the own scripts a
/// take-over destroys (`TakeOverForScript`'s `DestroySequence`), and the
/// characters deleted with their sequence, whose bodies the host destroys.
#[derive(Debug, Default)]
pub struct Leftovers {
    pub doomed: Vec<Doomed>,
    pub dead: Vec<SharedCharacter>,
    /// The spawns made since the host last took them, in order: what the
    /// reference's `OracleOnScriptSpawn` writes at the end of every
    /// `FGfScript::Spawn`, whatever started the script.
    pub spawns: Vec<SpawnNote>,
}

/// One script's spawn as the oracle's `roompropload`, `engineinst`,
/// `charobj` and `gfspawn` records read it: the script file, the props it
/// loaded (`FObjectProp::Load`), the characters it made with their poses,
/// and its entities' records.
#[derive(Clone, Debug)]
pub struct SpawnNote {
    pub script_file: Option<Vec<u8>>,
    pub prop_loads: Vec<RuntimeProp>,
    pub made_characters: Vec<(CharacterObject, Option<Frame>)>,
    pub records: Vec<SpawnRecord>,
}

/// An own script a take-over let go (`TakeOverForScript(0)`), which the
/// reference destroys inside the take, before the character is taken:
/// its DEFORMABLE's `Stop` resets the character (`ResetScriptState`)
/// and stops its motions first. The manager destroys it after the step,
/// so the take stops those motions itself ([`super::body_calls::BodyCalls::retire`]), and the
/// late teardown puts its other effects back in that order: its `gfseq`
/// stop record at `trace_mark` in the oracle's trace, and the take's state
/// over the reset's.
#[derive(Debug)]
pub struct Doomed {
    pub id: SequenceId,
    pub character: SharedCharacter,
    /// The oracle trace's place at the take (`trace::mark`).
    pub trace_mark: u64,
}

/// The manager's leftovers, shared with its sequences.
pub type SharedLeftovers = Rc<RefCell<Leftovers>>;

/// The created objects of the findable sequences' running scripts, by
/// sequence (`FindCreatedEntity`'s walk).
pub type SharedCreated = Rc<RefCell<BTreeMap<SequenceId, Vec<SharedComponent>>>>;

/// What a script's spawn reads besides its engine.
/// What the scripts did to their rooms' objects, for the host: the props
/// they gave to the rooms (`RoomControlAddProp`) and the writes to room
/// objects (a referenced prop's, the Gf ship's, a given prop's), in order,
/// and the material entries of the props deleted with their scripts
/// (`~FRoomObject`), to be released.
#[derive(Debug, Default)]
pub struct RoomChanges {
    pub props: Vec<(u32, RuntimeProp)>,
    pub writes: Vec<super::scene_components::RoomObjectWrite>,
    pub released: Vec<neuron_client::engine::MaterialEntry>,
}

/// The changes, shared by the scripts and the host.
pub type SharedRoomProps = Rc<RefCell<RoomChanges>>;

struct SpawnCx<'b, 'a> {
    cx: &'b mut ScriptCx<'a>,
    room: Option<u32>,
    frame: Frame,
    pool: &'b SharedPool,
    created: &'b SharedCreated,
    sounds: &'b SharedSounds,
    characters: &'b SharedSequenceCharacters,
    leftovers: &'b SharedLeftovers,
    bodies: &'b SharedBodies,
    /// The sequence the script belongs to.
    sequence: SequenceId,
    room_props: &'b SharedRoomProps,
    psys: &'b super::scene_components::SharedPsys,
}

/// The rest of an entity's name after `prefix` (any case).
fn special_segment<'n>(name: &'n [u8], prefix: &[u8]) -> Option<&'n [u8]> {
    let (head, segment) = name.split_at_checked(prefix.len())?;
    eq_ignore_case(head, prefix).then_some(segment)
}

/// The spawn's writes to a compound's room object (`SpawnCompound`'s
/// light group, layer and render type, then the spawn's `SetFlags`).
fn spawn_write(
    snap: &neuron_client::scene_script::playback::EntitySnap<'_>,
    fog: bool,
    running_lights: bool,
) -> Option<super::scene_components::RoomObjectFlags> {
    let flags = snap.flags.cast_unsigned();
    Some(super::scene_components::RoomObjectFlags {
        light_group: snap.lt_grp,
        layer: snap.srt_grp,
        render: if snap.usr_flg & 2 != 0 {
            2
        } else {
            i32::from(snap.usr_flg & 1)
        },
        visible: (flags >> 1) & 1 != 0,
        lit: (flags >> 2) & 1 != 0,
        fog,
        running_lights,
    })
}

/// The script a slot runs (`FGfScript`); its engine is the slot's.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GfScript {
    /// `+0x40`.
    pub duration: i32,
    /// `+0x44`: the next update runs the script out.
    pub paused: bool,
    /// `+0x45`.
    pub torn_down: bool,
    /// `+0x50`.
    pub bind_mode: i32,
    /// `+0x54`.
    pub looping: bool,
    /// `+0x55`.
    pub field_55: bool,
    /// `+0x56`.
    pub apply_spatial: bool,
    /// `+0x58`.
    pub priority: i32,
    /// `+0x5c`.
    pub props_to_room: bool,
    /// `+0x5d`: fade to black at the end.
    pub fade: bool,
    /// `+0x5e`.
    pub fade_started: bool,
    /// `+0x5f`.
    pub finished: bool,
    /// `+0x60`.
    pub sounds_use_fade: bool,
    /// `+0xa0`.
    pub name: Option<Vec<u8>>,
    /// `+0xa4`.
    pub script_file: Option<Vec<u8>>,
    /// `+0x48`: one object per entity, or none.
    pub spawned: Vec<Option<SharedComponent>>,
    /// The props the script made (`FObjectProp`), which the sequence holds
    /// until the script's teardown drops them (`ClearProps`).
    pub props: Vec<RuntimeProp>,
    /// The engine the props live in.
    scene: Option<neuron_client::engine::SceneHandle>,
    /// The spawn's oracle records, taken before the script starts.
    pub spawn_records: Vec<SpawnRecord>,
    /// The props the spawn loaded, as each was loaded (the oracle's
    /// `roompropload` and `engineinst` records).
    pub prop_loads: Vec<RuntimeProp>,
    /// The characters the spawn made, as each was made, with its root
    /// bone's world pose (the oracle's `charobj` records).
    pub made_characters: Vec<(CharacterObject, Option<Frame>)>,
    /// `+0x61`, `+0x64`..`+0x9c`: the player character it binds.
    pub player: Option<PlayerSave>,
    /// `+0x34`'s list: its START_SOUND events (`FGfScriptSoundEvent`).
    pub sound_events: SharedSoundEvents,
}

/// `FGfScript::Start`'s flags.
#[derive(Clone, Debug, Default)]
struct StartFlags<'a> {
    bind_mode: i32,
    looping: bool,
    field_55: bool,
    apply_spatial: bool,
    priority: i32,
    fade: bool,
    name: Option<&'a [u8]>,
    props_to_room: bool,
    sounds_use_fade: bool,
}

impl GfScript {
    /// `Init` (`apply_spatial` 1, the rest cleared).
    fn new() -> GfScript {
        GfScript {
            apply_spatial: true,
            ..GfScript::default()
        }
    }

    /// `Start`: the flags kept; with an engine, the duration read, the
    /// loop set, the engine started and ticked by 0.
    fn start(
        &mut self,
        engine: Option<&mut SceneProgram>,
        file: Option<&[u8]>,
        f: StartFlags,
        spawn: SpawnCx<'_, '_>,
    ) {
        self.bind_mode = f.bind_mode;
        self.field_55 = f.field_55;
        self.apply_spatial = f.apply_spatial;
        self.looping = f.looping;
        self.props_to_room = f.props_to_room;
        self.fade = f.fade;
        self.priority = f.priority;
        self.fade_started = false;
        self.sounds_use_fade = f.sounds_use_fade;
        self.name = f.name.map(<[u8]>::to_vec);
        self.script_file = file.map(<[u8]>::to_vec);
        let Some(engine) = engine else {
            return;
        };
        self.duration = engine.duration();
        let sounds = spawn.sounds.clone();
        self.spawn(engine, spawn);
        self.collect_sound_events(engine);
        self.start_script_sounds(&sounds);
        engine.player.set_loop(self.looping);
        engine.player.start(0);
        engine.player.tick(0);
    }

    /// `Advance(scale)`: the clock run on by `scale` of what remains of
    /// the duration (rounded, one more at a scale of 1 or above); nothing
    /// once it has run out. Without an engine nothing (the reference reads
    /// the clock through null).
    fn advance(
        &mut self,
        engine: Option<&mut SceneProgram>,
        scale: f32,
        host: &mut dyn SequenceHost,
    ) {
        let Some(clock) = engine.as_deref().map(SceneProgram::clock) else {
            return;
        };
        let remaining = self
            .duration
            .cast_unsigned()
            .wrapping_sub(clock.cast_unsigned());
        if remaining == 0 {
            return;
        }
        let scaled = f64::from(remaining) * f64::from(scale) + 0.5;
        let mut ms = trunc_to_i32(scaled.floor());
        if f64::from(scale) >= 1.0 {
            ms = ms.wrapping_add(1);
        }
        self.update(engine, ms, host);
    }

    /// `Update(ms)`: the clock advanced (or a paused script run out);
    /// true once finished.
    fn update(
        &mut self,
        engine: Option<&mut SceneProgram>,
        ms: i32,
        host: &mut dyn SequenceHost,
    ) -> bool {
        let Some(engine) = engine else {
            self.finished = true;
            return true;
        };
        if !self.finished {
            if self.paused {
                // Its sounds do not start while it is paused.
                for object in self.spawned.iter().flatten() {
                    if let ComponentKind::Sound(sound) = &mut object.borrow_mut().kind {
                        sound.script_paused = true;
                    }
                }
                let clock = engine.clock();
                engine.player.tick(self.duration.wrapping_sub(clock));
                if self.fade {
                    host.set_fade_immediate(1.0);
                    self.fade_started = true;
                }
                self.finished = true;
                self.paused = false;
            } else {
                let tail = self.sound_tail_ms(engine.clock(), host);
                engine.player.tick(tail.wrapping_add(ms));
                let clock = engine.clock();
                if !self.looping && clock.cast_unsigned() >= self.duration.cast_unsigned() {
                    self.finished = true;
                }
                if self.fade && !self.fade_started {
                    let remaining = self
                        .duration
                        .cast_unsigned()
                        .wrapping_sub(clock.cast_unsigned());
                    let exact = f64::from(remaining) * 0.001;
                    let seconds = exact as f32;
                    // Not above the fade duration (`!(exact > fade)`).
                    let fade = f64::from(host.fade_duration());
                    if exact.partial_cmp(&fade) != Some(std::cmp::Ordering::Greater) {
                        if seconds > 0.0 {
                            host.set_fade_target(1.0, (1.0 / f64::from(seconds)) as f32);
                        } else {
                            host.set_fade_immediate(1.0);
                        }
                        self.fade_started = true;
                    }
                }
            }
        }
        if self.finished {
            engine.player.tick(100);
            if self.fade {
                host.set_fade_immediate(1.0);
                self.fade_started = true;
            }
        }
        self.finished
    }

    /// `GetSoundTailMs(clock)`: over the events whose sound holds the
    /// script (`IsHoldingScript`: a holding line whose source has finished),
    /// the largest end less the clock above 0.
    fn sound_tail_ms(&self, clock: i32, host: &mut dyn SequenceHost) -> i32 {
        let mut tail = 0;
        for node in self.sound_events.borrow().iter() {
            let holding = match &node.sound.borrow().kind {
                ComponentKind::Sound(snd) => {
                    snd.holds && snd.playing && host.script_sound_finished(snd.token)
                }
                _ => false,
            };
            if !holding {
                continue;
            }
            let remaining = node.end_ms.wrapping_sub(clock);
            if remaining > tail {
                tail = remaining;
            }
        }
        tail
    }

    /// `CollectSoundEvents`: one node per START_SOUND event whose entity is
    /// a spawned SOUND (not a reference, not the player's engine): its
    /// archetype, times, loop and spatial flags.
    fn collect_sound_events(&mut self, engine: &SceneProgram) {
        let mut nodes = Vec::new();
        for (id, desc) in engine.player.events() {
            let c = &desc.common;
            if c.kind != neuron_core::scene_script::event::kind::START_SOUND {
                continue;
            }
            let Some(snap) = engine.player.entity_snap(c.primary) else {
                continue;
            };
            if snap.kind != entity::SOUND || snap.flags & 1 != 0 {
                continue;
            }
            if eq_ignore_case(snap.template_name.unwrap_or_default(), b"PlayerShipSound") {
                continue;
            }
            let Some(sound) = usize::try_from(c.primary)
                .ok()
                .and_then(|i| self.spawned.get(i).cloned().flatten())
            else {
                continue;
            };
            let (arch, streamer) = match &sound.borrow().kind {
                ComponentKind::Sound(snd) => (
                    snd.voice_line
                        .as_ref()
                        .map(|(p, m, _)| ScriptArch::Voice(*p, *m))
                        .or(snd.sound_id.map(ScriptArch::Sound)),
                    snd.streamer && snd.voice_line.is_none(),
                ),
                _ => continue,
            };
            nodes.push(SoundEventNode {
                event_id: id,
                arch,
                streamer,
                sound,
                start_ms: c.start_ms,
                end_ms: c.start_ms.wrapping_add(c.duration_ms),
                looping: (c.flags >> 3) & 1 != 0,
                spatial: (snap.flags >> 1) & 1 != 0,
                token: None,
                started: false,
            });
        }
        self.sound_events.borrow_mut().extend(nodes);
    }

    /// `StartScriptSounds`: each node not started: a sound that is not
    /// streamed preloaded, a streamed one started paused (`AltStart`) for
    /// its event to restart; started either way.
    fn start_script_sounds(&mut self, sounds: &SharedSounds) {
        let mut queue = sounds.borrow_mut();
        for node in self.sound_events.borrow_mut().iter_mut() {
            if node.started {
                continue;
            }
            match node.arch {
                Some(ScriptArch::Sound(sound_id)) if node.streamer => {
                    let token = queue.token();
                    queue.commands.push(SoundCommand::Prestart {
                        token,
                        sound_id,
                        flags: key_flags(true, node.spatial, node.looping),
                    });
                    node.token = Some(token);
                }
                Some(arch) => queue.commands.push(SoundCommand::Acquire(arch)),
                None => {}
            }
            node.started = true;
        }
    }

    /// `StopScriptSounds`: each started node: a preloaded sound released, a
    /// prestarted source stopped and released; not started.
    fn stop_script_sounds(&mut self, sounds: Option<&SharedSounds>) {
        let Some(sounds) = sounds else {
            return;
        };
        let mut queue = sounds.borrow_mut();
        for node in self.sound_events.borrow_mut().iter_mut() {
            if !node.started {
                continue;
            }
            match node.arch {
                Some(ScriptArch::Sound(_)) if node.streamer => {
                    if let Some(token) = node.token.take() {
                        queue.commands.push(SoundCommand::Stop { token });
                    }
                }
                Some(arch) => queue.commands.push(SoundCommand::ReleaseArch(arch)),
                None => {}
            }
            node.started = false;
        }
    }

    /// The engine the script's props live in.
    #[must_use]
    pub fn scene(&self) -> Option<&neuron_client::engine::SceneHandle> {
        self.scene.as_ref()
    }

    /// The world pose of the instance a `PlayerShip` compound (category 1)
    /// drives, when the script has one (the oracle's `roomview` record).
    #[must_use]
    pub fn player_ship_pose(&self) -> Option<([f32; 3], [f32; 9])> {
        self.spawned
            .iter()
            .flatten()
            .find_map(|o| match &o.borrow().kind {
                ComponentKind::Compound(k) if k.category == 1 => k.instance_pose(),
                _ => None,
            })
    }

    /// The instances of the script's props that are detached
    /// (`FObjectProp::bDetached`, set by the hardpoint connections): their
    /// own draw and their teardown leave them alone.
    #[must_use]
    pub fn detached_instances(&self) -> Vec<neuron_core::scene::InstanceId> {
        self.spawned
            .iter()
            .flatten()
            .filter_map(|o| match &o.borrow().kind {
                ComponentKind::Compound(k) if k.detached => k.instance,
                _ => None,
            })
            .collect()
    }

    /// `Teardown`, once: every spawned object stopped and detached from
    /// the engine, both names freed.
    fn teardown(
        &mut self,
        engine: Option<&mut SceneProgram>,
        pool: &SharedPool,
        sounds: &SharedSounds,
        room_props: &SharedRoomProps,
    ) {
        if self.torn_down {
            return;
        }
        self.stop_script_sounds(Some(sounds));
        self.torn_down = true;
        let mut engine = engine;
        for (index, object) in self.spawned.iter().enumerate() {
            let Some(object) = object else {
                continue;
            };
            // `SetScene(0)`: the character, or the prop a compound made,
            // is lit by its room's ambient again.
            match &object.borrow().kind {
                ComponentKind::Deformable(d) => d.character.borrow_mut().ambient_source = None,
                ComponentKind::Compound(k) => k.clear_scene(),
                _ => {}
            }
            object.borrow_mut().stop(&mut pool.borrow_mut());
            // `~FSceneScriptSound`: a background sound releases the source
            // it bound at the spawn.
            if let ComponentKind::Sound(s) = &mut object.borrow_mut().kind {
                s.release_background();
            }
            if let Some(engine) = engine.as_deref_mut() {
                engine.player.detach(index as i32);
            }
        }
        // `ClearProps`: each prop deleted with its instance, unless the prop
        // is detached (`~FObjectProp`: joined to another object, whose
        // instance tree it now belongs to), and its material entries
        // released (`~FRoomObject`), by the host after the step.
        let detached = self.detached_instances();
        for mut prop in self.props.drain(..) {
            room_props
                .borrow_mut()
                .released
                .extend(prop.entries.drain(..).flatten());
            if let (Some(scene), Some(instance)) = (self.scene.as_ref(), prop.instance())
                && !detached.contains(&instance)
            {
                for model in prop.loadout.instances.drain(..).flatten() {
                    scene.destroy_instance(model);
                }
                scene.destroy_instance(instance);
            }
        }
        self.name = None;
        self.script_file = None;
    }

    /// The room's name for a generic script's `segment`: the script's own
    /// name, its character's placement, with that segment. `None` for a
    /// script whose name is no setpoint's, for which the reference reads
    /// through null.
    fn mapped_name(&self, segment: &[u8], reports: &mut Reports) -> Option<Vec<u8>> {
        let mut props = SetpointProps::from_name(self.name.as_deref()?, reports);
        props.set_segment(segment);
        props.combine_to_name(reports)
    }

    /// `ApplySpecialMarker`: a marker named `special/<segment>` moved to the
    /// room's setpoint of the script's character with that segment, in the
    /// script frame; `special/p` also gives the player character its height
    /// (`SetFloat1C`), which the script's own floor height for the player
    /// overrides only when that entity comes later.
    fn apply_special_marker(
        &self,
        name: &[u8],
        marker: &mut Controls,
        cx: &mut ScriptCx<'_>,
        room: Option<u32>,
        frame: &Frame,
        bodies: &SharedBodies,
    ) {
        let (Some(segment), Some(room)) = (special_segment(name, b"special/"), room) else {
            return;
        };
        let file = self.script_file.as_deref().unwrap_or_default();
        let Some(mapped) = self.mapped_name(segment, cx.reports) else {
            return;
        };
        let found = cx
            .rooms
            .room_data(room)
            .and_then(|r| r.find_setpoint_generic(&mapped, file, cx.reports));
        let Some(setpoint) = found else {
            cx.reports.push(
                SCRIPT_FILE,
                0x80,
                format!(
                    "*** ERROR: Generic script {} applied on trigger {} uses special marker {} mapping to {} which not exist in setpoint layer",
                    String::from_utf8_lossy(file),
                    String::from_utf8_lossy(self.name.as_deref().unwrap_or_default()),
                    String::from_utf8_lossy(name),
                    String::from_utf8_lossy(&mapped)
                ),
            );
            return;
        };
        let local = frame.to_frame(&setpoint.frame);
        marker.set_position(local.pos);
        marker.set_orientation(local.orient);
        if eq_ignore_case(name, b"special/p")
            && let Some(player) = cx
                .rooms
                .room_character(room, CharacterFind::Player, cx.reports)
        {
            bodies.set_height(&player, local.pos[1]);
        }
    }

    /// `ApplySpecialCamera`: a camera named `camera/<segment>` moved to the
    /// room's camera of the script's character with that segment, in the
    /// script frame, with the entity's own field of view and planes.
    fn apply_special_camera(
        &self,
        name: &[u8],
        props: [f32; 4],
        camera: &mut Controls,
        cx: &mut ScriptCx<'_>,
        room: Option<u32>,
        frame: &Frame,
    ) {
        let (Some(segment), Some(room)) = (special_segment(name, b"camera/"), room) else {
            return;
        };
        let file = self.script_file.as_deref().unwrap_or_default();
        let Some(mapped) = self.mapped_name(segment, cx.reports) else {
            return;
        };
        let found = cx
            .rooms
            .room_data(room)
            .and_then(|r| r.find_camera_generic(&mapped, file, cx.reports));
        let Some(info) = found else {
            cx.reports.push(
                SCRIPT_FILE,
                0x121,
                format!(
                    "*** ERROR: Cannot find remapped special camera {} implied by special camera name {} and character hardpoint name {}",
                    String::from_utf8_lossy(&mapped),
                    String::from_utf8_lossy(name),
                    String::from_utf8_lossy(self.name.as_deref().unwrap_or_default())
                ),
            );
            return;
        };
        let local = frame.to_frame(&info.frame);
        camera.set_position(local.pos);
        camera.set_orientation(local.orient);
        camera.set_fov(props[0]);
        camera.set_near(props[1]);
        camera.set_far(props[2]);
    }

    /// `Spawn`: one object per entity the script's kinds make, attached
    /// to its entity, then the initial writes with the remaps of a generic
    /// script's `special/` markers and `camera/` cameras
    /// ([`Self::apply_special_marker`], [`Self::apply_special_camera`]).
    fn spawn(&mut self, engine: &mut SceneProgram, sc: SpawnCx<'_, '_>) {
        let player = &engine.player;
        let count = player.live_entity_count() as i32;
        let handles: Vec<i32> = player.entity_handles().collect();
        let mut spawned: Vec<Option<SharedComponent>> = vec![None; count.max(0) as usize];
        // `LastScene`: the last SCENE entity's object, made or not.
        let mut last_scene: Option<SharedComponent> = None;
        // The compounds' own props, in spawn order, and whether each went
        // to the room's list (else the sequence's).
        let mut scene_props: Vec<(i32, bool)> = Vec::new();
        let file = self.script_file.clone().unwrap_or_default();
        self.prop_loads.clear();
        self.scene = sc.cx.engine.as_deref().and_then(|e| e.scene_handle());
        for index in 0..count {
            let Some(snap) = player.entity_snap(index) else {
                continue;
            };
            let handle = handles.get(index as usize).copied().unwrap_or(-1);
            let user = |key: &[u8]| player.user_prop(handle, key);
            if let Some(name) = user(b"priority")
                && let Some(game) = sc.cx.game
                && !game.rtc_slider.is_enabled(name, sc.cx.reports)
            {
                continue;
            }
            let reference = snap.flags & 1 != 0;
            let name = snap.name.map(<[u8]>::to_vec);
            let make = |kind| {
                Some(Rc::new(RefCell::new(Component {
                    frame: sc.frame,
                    name: name.clone(),
                    entity_type: snap.kind,
                    reference,
                    kind,
                })))
            };
            let room_data = sc.room.and_then(|r| sc.cx.rooms.room_data(r));
            let object = match snap.kind {
                entity::SCENE => {
                    // Both user values found: `NnArrivalTextShowRaw(TextStart,
                    // TextString)` (MSVCRT `atof` stored as a float, `atol`).
                    if let (Some(start), Some(string)) = (user(b"TextStart"), user(b"TextString")) {
                        let start = neuron_core::msvcrt::atof(start) as f32;
                        let string = msvcrt_atoi(string).cast_unsigned();
                        sc.cx.host.arrival_text_show_raw(start, string);
                    }
                    if let Some(p) = user(b"priority") {
                        self.priority = msvcrt_atoi(p);
                    }
                    let a = &snap.scene;
                    make(ComponentKind::Scene {
                        ambient: [
                            f32::from_bits(a[0]),
                            f32::from_bits(a[1]),
                            f32::from_bits(a[2]),
                        ],
                    })
                }
                entity::MARKER => {
                    let found = reference
                        .then(|| find_created(sc.created, entity::MARKER, name.as_deref()))
                        .flatten();
                    if let Some(target) = found {
                        make(ComponentKind::Reference {
                            target: Some(target),
                        })
                    } else {
                        let pose = if reference {
                            room_data
                                .and_then(|r| {
                                    r.find_setpoint(
                                        name.as_deref().unwrap_or_default(),
                                        &file,
                                        sc.cx.reports,
                                    )
                                })
                                .map(|s| sc.frame.to_frame(&s.frame))
                        } else {
                            None
                        };
                        let local = pose.unwrap_or(Frame {
                            pos: snap.pos,
                            orient: snap.orient,
                        });
                        make(ComponentKind::Marker {
                            world: Frame {
                                pos: sc.frame.pos_from_frame(local.pos),
                                orient: sc.frame.orient_from_frame(&local.orient),
                            },
                        })
                    }
                }
                entity::MONITOR if !reference => {
                    let slot = sc.pool.borrow_mut().allocate(self.priority, sc.room, true);
                    make(ComponentKind::Camera { slot })
                }
                entity::CAMERA if !reference => {
                    let slot = sc.pool.borrow_mut().allocate(self.priority, sc.room, false);
                    make(ComponentKind::Camera { slot })
                }
                entity::DEFORMABLE if !reference => {
                    let actor = user(b"Actor").map(|a| c_str(a).to_ascii_lowercase());
                    let made_before = sc.characters.borrow().own.len();
                    let found = resolve_character(
                        sc.cx,
                        sc.room,
                        sc.characters,
                        sc.leftovers,
                        sc.bodies,
                        self.bind_mode,
                        self.field_55,
                        snap.template_name.unwrap_or_default(),
                        Frame {
                            pos: snap.pos,
                            orient: snap.orient,
                        },
                        actor.as_deref(),
                    );
                    if let Some(made) = sc.characters.borrow().own.get(made_before) {
                        let c = made.0.borrow();
                        let pose = c.root.zip(self.scene.as_ref()).map(|(r, scene)| {
                            let p = scene.instance_position(Some(r));
                            let o = scene.instance_orientation(Some(r)).m;
                            Frame {
                                pos: [p.x, p.y, p.z],
                                orient: [
                                    o[0][0], o[0][1], o[0][2], o[1][0], o[1][1], o[1][2], o[2][0],
                                    o[2][1], o[2][2],
                                ],
                            }
                        });
                        self.made_characters.push((c.clone(), pose));
                    }
                    found.and_then(|character| {
                        {
                            let mut c = character.borrow_mut();
                            c.light_group = snap.lt_grp;
                            c.layer = snap.srt_grp;
                            c.render_mode = 0;
                            // The spawn's `SetFlags` (`FSceneScriptDeformable`:
                            // no null check): visible, lit, fog.
                            let flags = snap.flags.cast_unsigned();
                            c.visible = (flags >> 1) & 1 != 0;
                            c.lit = (flags >> 2) & 1 != 0;
                            c.fog = user(b"nofog").is_none();
                        }
                        let deformable = Deformable::new(
                            character.clone(),
                            name.clone(),
                            self.field_55,
                            self.scene.clone(),
                            sc.bodies.clone(),
                            (Some(sc.sequence), sc.room, &file),
                        );
                        if actor.as_deref() == Some(b"player") {
                            let frame = deformable
                                .character_pose()
                                .map_or(Frame::IDENTITY, |(pos, orient)| Frame { pos, orient });
                            let height = character.borrow().height;
                            self.player = Some(PlayerSave {
                                character: character.clone(),
                                frame,
                                height,
                            });
                        }
                        make(ComponentKind::Deformable(Box::new(deformable)))
                    })
                }
                entity::COMPOUND => {
                    let category =
                        petal_category(user(b"category").unwrap_or_default(), sc.cx.reports);
                    let template = snap.template_name.unwrap_or_default();
                    let scene = sc.cx.engine.as_deref().and_then(|e| e.scene_handle());
                    if category == 1 && eq_ignore_case(template, b"PlayerShip") {
                        // `SpawnCompound`: nothing without `GfObjectShip()`;
                        // else the ship's instance, no script, category 1,
                        // at its `HpMount` offset (`ResolveCompoundTarget`).
                        sc.room
                            .and_then(|r| sc.cx.rooms.player_ship(r))
                            .and_then(|ship| {
                                let summary =
                                    sc.room.and_then(|r| sc.cx.rooms.player_ship_summary(r));
                                let offset = scene.as_ref().map_or(Frame::IDENTITY, |s| {
                                    s.with_scene(|e| {
                                        super::scene_components::ship_mount_offset(
                                            e,
                                            summary.as_ref(),
                                            ship,
                                        )
                                    })
                                });
                                let mut c = Compound::new(ship, None, 1, false, offset, scene);
                                c.bind_room_object(
                                    sc.room,
                                    sc.room_props,
                                    spawn_write(
                                        &snap,
                                        user(b"nofog").is_none(),
                                        user(b"running_lights").is_some(),
                                    ),
                                );
                                make(ComponentKind::Compound(Box::new(c)))
                            })
                    } else if reference {
                        let found = sc.room.and_then(|r| {
                            sc.cx
                                .rooms
                                .room_prop(r, name.as_deref().unwrap_or_default())
                        });
                        let compound = if let Some(p) = found {
                            let mut c = Compound::new(
                                p.instance,
                                p.script,
                                6,
                                false,
                                Frame::IDENTITY,
                                scene,
                            );
                            c.bind_room_object(
                                sc.room,
                                sc.room_props,
                                spawn_write(
                                    &snap,
                                    user(b"nofog").is_none(),
                                    user(b"running_lights").is_some(),
                                ),
                            );
                            c
                        } else {
                            sc.cx.reports.push(
                                SCRIPT_FILE,
                                0x2b4,
                                format!(
                                    "*** ERROR: Cannot find referenced prop {} in the set layer",
                                    String::from_utf8_lossy(name.as_deref().unwrap_or_default())
                                ),
                            );
                            Compound::new(None, None, -1, false, Frame::IDENTITY, scene)
                        };
                        make(ComponentKind::Compound(Box::new(compound)))
                    } else {
                        let base = sc.room.map_or(0, |r| sc.cx.rooms.room_base(r));
                        let prop = sc.cx.game.map(|game| {
                            load_prop(
                                template,
                                name.as_deref().unwrap_or_default(),
                                category,
                                &Frame {
                                    pos: snap.pos,
                                    orient: snap.orient,
                                },
                                base,
                                game,
                                sc.cx.engine.as_deref_mut(),
                                sc.cx.lods,
                                sc.cx.reports,
                            )
                        });
                        let loadout = user(b"loadout").unwrap_or_default();
                        let prop = prop.map(|mut p| {
                            if let Some(game) = sc.cx.game {
                                p.load_loadout(
                                    loadout,
                                    &Frame {
                                        pos: snap.pos,
                                        orient: snap.orient,
                                    },
                                    game,
                                    sc.cx.engine.as_deref_mut(),
                                    LoadoutInputs {
                                        light_archs: sc.cx.light_archs,
                                        lods: sc.cx.lods,
                                        rand: sc.cx.rand.as_deref_mut(),
                                    },
                                    sc.cx.reports,
                                );
                            }
                            p
                        });
                        // The compound's object: its light group, sort group
                        // and render type (`SceneScriptGetRenderType`, bit 1
                        // over bit 0), then the spawn's `SetFlags` (visible,
                        // lit, fog, running lights).
                        let prop = prop.map(|mut p| {
                            p.light_group = snap.lt_grp;
                            p.layer = snap.srt_grp;
                            p.render = if snap.usr_flg & 2 != 0 {
                                2
                            } else {
                                i32::from(snap.usr_flg & 1)
                            };
                            let flags = snap.flags.cast_unsigned();
                            p.visible = (flags >> 1) & 1 != 0;
                            p.lit = (flags >> 2) & 1 != 0;
                            p.fog = user(b"nofog").is_none();
                            p.running_lights = user(b"running_lights").is_some();
                            p
                        });
                        self.prop_loads.extend(prop.iter().cloned());
                        let instance = prop.as_ref().and_then(RuntimeProp::instance);
                        let script = prop.as_ref().and_then(|p| p.scripts.script.clone());
                        // The sequence holds it until the script's teardown
                        // (`Sequence->AddProp`), unless the script's `+0x5c`
                        // gives it to the room (`RoomControlAddProp`), where
                        // it stays after the script.
                        if prop.is_some() {
                            scene_props.push((index, self.props_to_room && sc.room.is_some()));
                        }
                        match (self.props_to_room, sc.room) {
                            (true, Some(room)) => sc
                                .room_props
                                .borrow_mut()
                                .props
                                .extend(prop.map(|p| (room, p))),
                            _ => self.props.extend(prop),
                        }
                        let mut c =
                            Compound::new(instance, script, 6, true, Frame::IDENTITY, scene);
                        // Its room object's flags are the prop's own; `Stop`
                        // resets them where the prop outlives the script.
                        c.bind_room_object(sc.room, sc.room_props, None);
                        make(ComponentKind::Compound(Box::new(c)))
                    }
                }
                entity::SOUND if reference => {
                    // `SceneScript_SoundReference`: the created sound of the
                    // name in the running scripts, which its controls reach
                    // (never its start or stop).
                    let target = find_created(sc.created, entity::SOUND, name.as_deref());
                    if target.is_none() {
                        sc.cx.reports.push(
                            SCRIPT_SOUND_FILE,
                            0x2f2,
                            format!(
                                "*** WARNING: invalid sound reference to name {}",
                                String::from_utf8_lossy(name.as_deref().unwrap_or_default())
                            ),
                        );
                    }
                    make(ComponentKind::Reference { target })
                }
                entity::SOUND
                    if eq_ignore_case(
                        snap.template_name.unwrap_or_default(),
                        b"PlayerShipSound",
                    ) =>
                {
                    // `SceneScript_PlayerEngineSound`: the player ship's
                    // engine sounds, through the host.
                    make(ComponentKind::PlayerEngineSound {
                        attenuation: 0.0,
                        sounds: sc.sounds.clone(),
                    })
                }
                entity::SOUND => {
                    let full = snap.template_name.unwrap_or_default();
                    let prefix = b"VoiceProfile";
                    let voice =
                        full.len() >= prefix.len() && eq_ignore_case(&full[..prefix.len()], prefix);
                    let template = if voice {
                        full.get(prefix.len() + 1..).unwrap_or_default()
                    } else {
                        full
                    };
                    let mut sound = ScriptSound::new(template, voice, sc.sounds.clone());
                    if voice && user(b"speaker").is_none() {
                        sc.cx.reports.push(
                            SCRIPT_FILE,
                            0x21f,
                            format!(
                                "*** ERROR: Voice profile sound {} in script {} needs a speaker property",
                                String::from_utf8_lossy(full),
                                String::from_utf8_lossy(&file)
                            ),
                        );
                    }
                    sound.speaker = user(b"speaker").map(|v| c_str(v).to_vec());
                    sound.events = Some(self.sound_events.clone());
                    sound.streamer = sound
                        .sound_id
                        .is_some_and(|id| sc.cx.host.sound_is_streamer(id));
                    sound.use_script_fade = self.sounds_use_fade;
                    sound.spatial = (snap.flags >> 1) & 1 != 0;
                    make(ComponentKind::Sound(Box::new(sound)))
                }
                entity::CAMERA => {
                    if let Some(target) = find_created(sc.created, entity::CAMERA, name.as_deref())
                    {
                        make(ComponentKind::Reference {
                            target: Some(target),
                        })
                    } else if let Some(info) = room_data.and_then(|r| {
                        r.find_camera(name.as_deref().unwrap_or_default(), &file, sc.cx.reports)
                    }) {
                        let slot = sc.pool.borrow_mut().allocate(self.priority, sc.room, false);
                        let object = make(ComponentKind::Camera { slot });
                        if let Some(o) = &object {
                            let mut c = Controls {
                                component: o.clone(),
                                pool: sc.pool.clone(),
                                spawned: None,
                            };
                            c.set_position(info.frame.pos);
                            c.set_orientation(info.frame.orient);
                            c.set_fov(snap.camera[0]);
                            c.set_near(snap.camera[1]);
                            c.set_far(snap.camera[2]);
                        }
                        object
                    } else {
                        make(ComponentKind::Reference { target: None })
                    }
                }
                entity::LIGHT if reference => {
                    // `SceneScript_LightReference`: the created light of the
                    // name in the running scripts.
                    let target = find_created(sc.created, entity::LIGHT, name.as_deref());
                    if target.is_none() {
                        sc.cx.reports.push(
                            SCRIPT_LIGHT_FILE,
                            0x177,
                            format!(
                                "*** WARNING: invalid light reference to name {}",
                                String::from_utf8_lossy(name.as_deref().unwrap_or_default())
                            ),
                        );
                    }
                    make(ComponentKind::Reference { target })
                }
                entity::LIGHT => {
                    let light = ScriptLight::new(
                        snap.pos,
                        snap.orient,
                        snap.light,
                        snap.lt_grp,
                        &mut sc.pool.borrow_mut().lights,
                    );
                    make(ComponentKind::Light(Box::new(light)))
                }
                entity::PSYS => {
                    // Without a "priority" the "script_particles" slider
                    // decides.
                    let on = user(b"priority").is_some()
                        || sc.cx.game.is_none_or(|game| {
                            game.rtc_slider
                                .is_enabled(b"script_particles", sc.cx.reports)
                        });
                    let template = snap.template_name.unwrap_or_default();
                    if !on {
                        None
                    } else if eq_ignore_case(template, b"PlayerShipEngines") {
                        // `SpawnPlayerEnginePsys`: the Gf ship's engine
                        // flames, through the host.
                        make(ComponentKind::PlayerEnginePsys {
                            sparam: 0.0,
                            queue: sc.psys.clone(),
                        })
                    } else if eq_ignore_case(template, b"PlayerShipHover")
                        && sc.room.and_then(|r| sc.cx.rooms.player_ship(r)).is_none()
                    {
                        // "PlayerShipHover" only while the Gf ship exists.
                        None
                    } else if reference {
                        // `SpawnPsys`: nothing for a reference.
                        None
                    } else {
                        make(ComponentKind::Psys(Box::new(ScriptPsys::bind(
                            template,
                            sc.psys.clone(),
                        ))))
                    }
                }
                _ => None,
            };
            if snap.kind == entity::SCENE {
                last_scene.clone_from(&object);
            }
            spawned[index as usize] = object;
        }
        // `SetScene(LastScene)` on every object: a DEFORMABLE's character
        // takes the scene as its ambient source (`AmbientSource`, no gate),
        // cleared without a scene.
        for object in spawned.iter().flatten() {
            if let ComponentKind::Deformable(d) = &object.borrow().kind {
                d.character.borrow_mut().ambient_source = last_scene
                    .as_ref()
                    .map(super::character_object::AmbientSource::new);
            }
        }
        // A compound's own prop takes it too (`bUseScene`); a referenced
        // prop and the Gf ship keep theirs.
        if let Some(scene) = last_scene.as_ref() {
            let mut room_changes = sc.room_props.borrow_mut();
            let (mut own, mut given) = (self.props.len(), room_changes.props.len());
            for &(_, to_room) in scene_props.iter().rev() {
                let prop = if to_room {
                    given -= 1;
                    &mut room_changes.props[given].1
                } else {
                    own -= 1;
                    &mut self.props[own]
                };
                prop.ambient_source = Some(super::character_object::AmbientSource::new(scene));
            }
        }
        // `SetSpawnTable`: each voice line finds its speaker's character
        // among the spawned DEFORMABLE entities and resolves its message.
        let base = sc.room.map_or(0, |r| sc.cx.rooms.room_base(r));
        for object in spawned.iter().flatten() {
            let (speaker, template) = match &object.borrow().kind {
                ComponentKind::Sound(snd) if snd.voice => {
                    (snd.speaker.clone(), snd.template.clone())
                }
                _ => continue,
            };
            let actor = speaker.as_deref().and_then(|sp| {
                spawned
                    .iter()
                    .flatten()
                    .find_map(|e| match &e.try_borrow().ok()?.kind {
                        ComponentKind::Deformable(d)
                            if d.actor_name
                                .as_deref()
                                .is_some_and(|n| eq_ignore_case(c_str(n), c_str(sp))) =>
                        {
                            Some(d.character.clone())
                        }
                        _ => None,
                    })
            });
            if actor.is_none() {
                sc.cx.reports.push(
                    SCRIPT_SOUND_FILE,
                    0x123,
                    format!(
                        "*** ERROR: Speaker name {} for sound {} in script {} does not match any entity names, sound cannot play",
                        speaker.as_deref().map_or("(null)".into(), String::from_utf8_lossy),
                        String::from_utf8_lossy(&template),
                        String::from_utf8_lossy(&file)
                    ),
                );
            }
            let voice = actor.as_ref().map_or(0, |c| c.borrow().props.voice_id);
            let talker = actor.as_ref().map(|c| c.borrow());
            let game = sc.cx.game;
            let reports = &mut *sc.cx.reports;
            let mut rand = sc.cx.rand.as_deref_mut();
            let mut bgcs = |c: &CharacterObject, t: &[u8]| {
                game.map_or_else(|| t.to_vec(), |g| c.resolve_bgcs_token(t, base, g, reports))
            };
            let mut draw = || rand.as_deref_mut().map_or(0, CrtRand::rand);
            if let ComponentKind::Sound(snd) = &mut object.borrow_mut().kind {
                snd.resolve_voice(voice, talker.as_deref(), &mut bgcs, &mut draw);
                // `ResolveVoice`'s lookups, reported at the spawn: without
                // the profile or its line the sound keeps no archetype and
                // plays nothing.
                if let Some((profile, msg, name)) = snd.voice_line.clone()
                    && let Err(missing) = sc.cx.host.voice_check(profile, msg)
                {
                    let message = match missing {
                        None => (
                            0xe8,
                            format!("*** ERROR: Voice profile {profile} does not exist"),
                        ),
                        Some(profile_name) => (
                            0xe3,
                            format!(
                                "*** ERROR: Voice profile {} ({profile:x}) does not support message {}",
                                String::from_utf8_lossy(&profile_name),
                                String::from_utf8_lossy(&name)
                            ),
                        ),
                    };
                    sc.cx.reports.push(SCRIPT_SOUND_FILE, message.0, message.1);
                    snd.voice_line = None;
                }
            }
        }
        // `SetSpawnTable`: every object's controls reach the others by
        // index (the hardpoint connections).
        let table: super::scene_components::SpawnTable = Rc::new(spawned.clone());
        for (index, object) in spawned.iter().enumerate() {
            if let Some(o) = object {
                engine.player.attach(
                    index as i32,
                    Box::new(Controls {
                        component: o.clone(),
                        pool: sc.pool.clone(),
                        spawned: Some(table.clone()),
                    }),
                );
            }
        }
        for (index, object) in spawned.iter().enumerate() {
            let Some(o) = object else {
                continue;
            };
            let Some(snap) = engine.player.entity_snap(index as i32) else {
                continue;
            };
            if snap.flags & 1 != 0
                || !matches!(
                    snap.kind,
                    entity::CAMERA
                        | entity::MARKER
                        | entity::COMPOUND
                        | entity::SOUND
                        | entity::DEFORMABLE
                        | entity::PSYS
                )
            {
                continue;
            }
            // A background sound takes no initial writes.
            let background = matches!(&o.borrow().kind,
                ComponentKind::Sound(s) if s.ambient || s.music);
            if background {
                continue;
            }
            let mut c = Controls {
                component: o.clone(),
                pool: sc.pool.clone(),
                spawned: None,
            };
            if snap.kind == entity::CAMERA {
                c.set_fov(snap.camera[0]);
                c.set_near(snap.camera[1]);
                c.set_far(snap.camera[2]);
            } else if snap.kind == entity::SOUND {
                c.set_audio_props(snap.audio, -1);
            }
            if self.apply_spatial && snap.kind != entity::MARKER {
                c.set_position(snap.pos);
                c.set_orientation(snap.orient);
                if snap.kind == entity::DEFORMABLE {
                    c.set_floor_height(snap.floor_height);
                }
            }
            let name = snap.name.unwrap_or_default();
            if snap.kind == entity::MARKER {
                self.apply_special_marker(name, &mut c, sc.cx, sc.room, &sc.frame, sc.bodies);
            } else if snap.kind == entity::CAMERA {
                self.apply_special_camera(name, snap.camera, &mut c, sc.cx, sc.room, &sc.frame);
            }
        }
        // The oracle's `gfspawn` state, as `Spawn` leaves it.
        let pool = sc.pool.borrow();
        self.spawn_records = (0..count)
            .filter_map(|index| {
                let snap = engine.player.entity_snap(index)?;
                matches!(
                    snap.kind,
                    entity::SCENE
                        | entity::MARKER
                        | entity::CAMERA
                        | entity::MONITOR
                        | entity::COMPOUND
                        | entity::DEFORMABLE
                )
                .then(|| {
                    SpawnRecord::of(
                        index,
                        snap.kind,
                        snap.name.unwrap_or_default(),
                        snap.flags & 1 != 0,
                        spawned[index as usize].as_ref(),
                        &pool,
                    )
                })
            })
            .collect();
        drop(pool);
        self.spawned = spawned;
        sc.leftovers.borrow_mut().spawns.push(SpawnNote {
            script_file: self.script_file.clone(),
            prop_loads: self.prop_loads.clone(),
            made_characters: self.made_characters.clone(),
            records: self.spawn_records.clone(),
        });
    }
}

/// `MsvcrtAtoi`: the leading decimal number, 0 for none.
fn msvcrt_atoi(text: &[u8]) -> i32 {
    let text = neuron_core::hash::c_str(text);
    let mut i = 0;
    while i < text.len() && matches!(text[i], b' ' | b'\t'..=b'\r') {
        i += 1;
    }
    let negative = text.get(i) == Some(&b'-');
    if matches!(text.get(i), Some(b'-' | b'+')) {
        i += 1;
    }
    let mut value: i32 = 0;
    while let Some(d) = text.get(i).filter(|c| c.is_ascii_digit()) {
        value = value.wrapping_mul(10).wrapping_add(i32::from(d - b'0'));
        i += 1;
    }
    if negative {
        value.wrapping_neg()
    } else {
        value
    }
}

/// `FGfScriptManager::FindCreatedEntity(type, name)`: the first created
/// object of that type and name among the findable sequences' running
/// scripts. The reference also finds one the spawning script has made
/// itself; the only findable script that refers to its own entity
/// (`br_02_cityscape_ambi_day_01.thn`'s `Marker_SpinCloud_120`) never uses
/// the reference.
fn find_created(
    created: &SharedCreated,
    entity_type: i32,
    name: Option<&[u8]>,
) -> Option<SharedComponent> {
    let name = name?;
    created
        .borrow()
        .values()
        .flatten()
        .find(|c| c.borrow().matches(entity_type, name))
        .cloned()
}

/// One script slot (`FGfScriptEntry`).
#[derive(Default)]
pub struct ScriptEntry {
    /// `+0x00`.
    pub script: Option<GfScript>,
    /// `+0x04`.
    pub engine: Option<SceneProgram>,
    /// `+0x08`.
    pub file: Option<Vec<u8>>,
    /// `+0x0c`: the script's frame.
    pub frame: Frame,
    /// `+0x3c`.
    pub kind: i32,
}

impl ScriptEntry {
    /// `Create`: a new script; a second run reloads the engine from the
    /// file first.
    fn create(&mut self, cx: &mut ScriptCx<'_>) {
        if self.script.is_some() {
            self.engine = None;
            self.script = None;
            self.engine = self
                .file
                .as_deref()
                .and_then(|f| SceneProgram::load(cx.source, f, cx.module, cx.reports));
        }
        self.script = Some(GfScript::new());
    }
}

/// A sequence (`FGfScriptSequence`).
pub struct ScriptSequence {
    /// `+0x00`.
    pub bind_mode: i32,
    /// `+0x04`.
    pub looping: bool,
    /// `+0x05`.
    pub field_05: bool,
    /// `+0x06`: letterbox, cursor and hotspot lock around playback.
    pub letterbox: bool,
    /// `+0x07`.
    pub fade: bool,
    /// `+0x08`.
    pub apply_spatial: bool,
    /// `+0x09`: the room camera restored at the stop.
    pub restore_camera: bool,
    /// `+0x0a`.
    pub duck_ambient: bool,
    /// `+0x0b`.
    pub duck_music: bool,
    /// `+0x0c`.
    pub duck_slow: bool,
    /// `+0x0d`.
    pub sounds_use_fade: bool,
    /// `+0x0e`.
    pub restore_player: bool,
    /// `+0x0f`.
    pub hold_time: bool,
    /// `+0x10`.
    pub priority: i32,
    /// `+0x14`.
    pub props_to_room: bool,
    /// `+0x15`.
    pub field_15: bool,
    /// `+0x16`.
    pub field_16: bool,
    /// `+0x24`: `RTCDone` at the stop when not 0.
    pub rtc_id: u32,
    /// `+0x28`: the location to move to at the stop, 0 for none.
    pub location: u32,
    /// `+0x2c`.
    pub stopped: bool,
    /// `+0x2d`.
    pub playing: bool,
    /// `+0x2e`: run the current script out.
    pub skip: bool,
    /// `+0x2f`.
    pub findable: bool,
    /// `+0x30`.
    pub player_saved: bool,
    /// `+0x34`..`+0x6c`: the player's pose saved from a script.
    pub player: Option<PlayerSave>,
    /// `+0x70`..`+0xa8`.
    pub camera: SavedCamera,
    /// `+0xac`.
    pub has_ambient: bool,
    /// `+0xad`.
    pub has_music: bool,
    /// `+0xb0`: the room's id, none for a sequence of no room.
    pub room: Option<u32>,
    /// `+0xb4`, `+0xbc`.
    pub entries: Vec<ScriptEntry>,
    /// `+0xc0`: -1 for none.
    pub current: i32,
    /// `+0xc4`.
    pub active: bool,
    /// `+0xc8`.
    pub offer_type: i32,
    /// `+0xcc`: `IServer::MissionResponse`'s first argument.
    pub offer_arg: i32,
    /// `+0xd0`: its mission id.
    pub offer_mission_id: i32,
    /// `+0xd4`: the offer text of types 1, 3 and 4.
    pub dialog_text_a: FmtStr,
    /// `+0xec`: the offer text of type 2, the info text.
    pub dialog_text_b: FmtStr,
    /// `+0x104`.
    pub offer_shown: bool,
    /// `+0x105`.
    pub offer_answered: bool,
    /// `+0x106`.
    pub offer_accepted: bool,
    /// `+0x10c`.
    pub info_shown: bool,
    /// `+0x10d`.
    pub info_closed: bool,
    /// `+0x108`: the offer box.
    pub offer_dialog: Option<NodeId>,
    /// `+0x110`: the info box.
    pub info_dialog: Option<NodeId>,
    /// `+0x120`.
    pub name: Option<Vec<u8>>,
    /// `Callback` (with `CallbackA` and `CallbackB`): called at the end of
    /// the stop. The only one the port keeps is the bar's
    /// (`NavBar::StartScript`); the others are D1705's.
    pub callback: Option<CameraDone>,
    /// Its handle in the manager.
    pub id: SequenceId,
    /// The manager's camera pool.
    pool: SharedPool,
    /// The manager's created objects of findable sequences.
    created: SharedCreated,
    /// The manager's sound commands.
    sounds: SharedSounds,
    /// Its characters.
    pub characters: SharedSequenceCharacters,
    /// The manager's leftovers.
    leftovers: SharedLeftovers,
    /// The manager's body calls.
    bodies: SharedBodies,
    /// The manager's props for the rooms.
    room_props: SharedRoomProps,
    psys: super::scene_components::SharedPsys,
    /// The manager's group offer.
    group_offer: SharedGroupOffer,
}

impl ScriptSequence {
    /// The constructor's defaults.
    fn new(
        id: SequenceId,
        room: Option<u32>,
        findable: bool,
        pool: SharedPool,
        created: SharedCreated,
    ) -> ScriptSequence {
        ScriptSequence {
            sounds: SharedSounds::default(),
            characters: SharedSequenceCharacters::default(),
            leftovers: SharedLeftovers::default(),
            bodies: SharedBodies::default(),
            room_props: SharedRoomProps::default(),
            psys: super::scene_components::SharedPsys::default(),
            group_offer: SharedGroupOffer::default(),
            id,
            pool,
            created,
            bind_mode: 0,
            looping: false,
            field_05: false,
            letterbox: true,
            fade: false,
            apply_spatial: true,
            restore_camera: true,
            duck_ambient: false,
            duck_music: false,
            duck_slow: false,
            sounds_use_fade: false,
            restore_player: true,
            hold_time: true,
            priority: 0,
            props_to_room: false,
            field_15: true,
            field_16: false,
            rtc_id: 0,
            location: 0,
            stopped: true,
            playing: false,
            skip: false,
            findable,
            player_saved: false,
            player: None,
            camera: SavedCamera::default(),
            has_ambient: false,
            has_music: false,
            room,
            entries: Vec::with_capacity(ENTRY_CAPACITY),
            current: -1,
            active: false,
            offer_type: 0,
            offer_arg: 0,
            offer_mission_id: 0,
            dialog_text_a: FmtStr::default(),
            dialog_text_b: FmtStr::default(),
            offer_shown: false,
            offer_answered: false,
            offer_accepted: false,
            info_shown: false,
            info_closed: false,
            offer_dialog: None,
            info_dialog: None,
            name: None,
            callback: None,
        }
    }

    /// `SetDialog(a, b, c, text_a, text_b)`.
    pub fn set_dialog(&mut self, a: i32, b: i32, c: i32, text_a: &FmtStr, text_b: &FmtStr) {
        self.offer_type = a;
        self.offer_arg = b;
        self.offer_mission_id = c;
        self.dialog_text_a = text_a.clone();
        self.dialog_text_b = text_b.clone();
    }

    /// `SetName`.
    pub fn set_name(&mut self, name: Option<&[u8]>) {
        self.name = name.map(<[u8]>::to_vec);
    }

    /// The number of entries (`+0xbc`).
    #[must_use]
    pub fn count(&self) -> i32 {
        self.entries.len() as i32
    }

    /// The current entry, if there is one.
    #[must_use]
    pub fn current_entry(&self) -> Option<&ScriptEntry> {
        usize::try_from(self.current)
            .ok()
            .and_then(|i| self.entries.get(i))
    }

    /// `AddScript(file, kind, frame, engine)`: an entry appended (framed
    /// by `frame`), its
    /// engine loaded from the file when none is given; the arrival caption
    /// waits for its duration. A file that does not load leaves an entry
    /// without an engine, whose script finishes at once (the reference
    /// reads the duration through null there; divergence D1705).
    pub fn add_script(
        &mut self,
        file: &[u8],
        kind: i32,
        frame: Frame,
        engine: Option<SceneProgram>,
        cx: &mut ScriptCx<'_>,
    ) {
        let engine = engine.or_else(|| SceneProgram::load(cx.source, file, cx.module, cx.reports));
        if let Some(engine) = engine.as_ref() {
            cx.host.set_arrival_delay(engine.duration().cast_unsigned());
        }
        self.entries.push(ScriptEntry {
            script: None,
            engine,
            file: Some(file.to_vec()),
            frame,
            kind,
        });
    }

    /// `Play`: the setup, the first entry, active.
    pub fn play(&mut self, cx: &mut ScriptCx<'_>) {
        self.playing = true;
        self.setup(cx);
        self.start_entry(0, cx);
        self.active = true;
        // The oracle's `gfseq` record of the start (seq 51).
        crate::oracle::trace::note(crate::oracle::trace::Trace::GfSeq {
            start: true,
            name: self.name.clone().unwrap_or_default(),
            skip: self.skip,
        });
    }

    /// `Setup`: the room camera saved, the scripts' background audio
    /// found, the room's audio ducked, the letterbox in.
    fn setup(&mut self, cx: &mut ScriptCx<'_>) {
        if let Some(camera) = self.room.and_then(|r| cx.host.room_camera(r)) {
            self.camera = camera;
        }
        self.has_ambient = false;
        self.has_music = false;
        for entry in &self.entries {
            // `GfScriptCharacterAnimations` and `GfScriptTouchEntities`
            // acquire nothing yet (D1705).
            let (ambient, music) = entry
                .engine
                .as_ref()
                .map_or((false, false), SceneProgram::background_audio);
            self.has_ambient |= ambient;
            self.has_music |= music;
        }
        cx.host.flush_queued_scripts();
        if self.duck_ambient && !self.has_ambient {
            cx.host.duck_ambient(self.duck_slow);
        }
        if self.duck_music && !self.has_music {
            cx.host.duck_music(self.duck_slow);
        }
        if self.letterbox {
            cx.host.letterbox(1.0, 3.0);
            cx.host.lock_hotspots(true);
            cx.host.cursor_draw(false);
        }
        self.stopped = false;
    }

    /// `StartEntry(index)`.
    fn start_entry(&mut self, index: i32, cx: &mut ScriptCx<'_>) {
        self.current = index;
        let Some(at) = usize::try_from(index)
            .ok()
            .filter(|&i| i < self.entries.len())
        else {
            return;
        };
        self.entries[at].create(cx);
        let mut fade = self.fade;
        if self.location != 0 && self.next_entry_index() >= self.count() {
            fade = true;
        }
        let flags = StartFlags {
            bind_mode: self.bind_mode,
            looping: self.looping,
            field_55: self.field_05,
            apply_spatial: self.apply_spatial,
            priority: self.priority,
            fade,
            name: self.name.as_deref(),
            props_to_room: self.props_to_room,
            sounds_use_fade: self.sounds_use_fade,
        };
        let entry = &mut self.entries[at];
        if let Some(script) = entry.script.as_mut() {
            let spawn = SpawnCx {
                cx,
                room: self.room,
                frame: entry.frame,
                pool: &self.pool,
                created: &self.created,
                sounds: &self.sounds,
                characters: &self.characters,
                leftovers: &self.leftovers,
                bodies: &self.bodies,
                sequence: self.id,
                room_props: &self.room_props,
                psys: &self.psys,
            };
            script.start(entry.engine.as_mut(), entry.file.as_deref(), flags, spawn);
            if self.findable {
                let objects = script.spawned.iter().flatten().cloned().collect();
                self.created.borrow_mut().insert(self.id, objects);
            }
        }
        if self.field_16 && cx.host.skip_latch() && self.playing && self.field_15 {
            self.skip = true;
        }
        if self.hold_time {
            cx.host.hold_time();
        }
        if !self.player_saved
            && let Some(save) = self.entries[at]
                .script
                .as_ref()
                .and_then(|s| s.player.clone())
        {
            self.player_saved = true;
            self.player = Some(save);
        }
        // The offer (kind 1) and info (kind 4) boxes open with their
        // letterbox out.
        let kind = self.entries[at].kind;
        if kind == kind::OFFER && !self.offer_shown {
            let (accept, decline) = self.offer_branches(at);
            self.show_offer_dialog(accept, decline, cx.host);
            if self.letterbox {
                cx.host.letterbox(0.0, 3.0);
                cx.host.cursor_draw(true);
            }
            self.offer_shown = true;
            self.offer_answered = false;
            self.offer_accepted = false;
        }
        if kind == kind::INFO && !self.info_shown {
            self.show_info_dialog(cx.host);
        }
    }

    /// The kind-4 entry's info box: the navigation map focused on the
    /// place its text names (`KnowledgeMapLookupFmtStr`,
    /// `NavMapRequestFocus`), the box "ScriptSequence_InfoDialog" opened
    /// with type 4, the text and a single button, and with the letterbox
    /// flag the bars out and the cursor on.
    fn show_info_dialog(&mut self, host: &mut dyn SequenceHost) {
        host.navmap_focus_text(&self.dialog_text_b);
        self.info_dialog = host.open_offer_dialog(
            crate::neuronet::offer_dialog::INFO_WINDOW,
            4,
            &self.dialog_text_b,
            true,
        );
        if self.letterbox {
            host.letterbox(0.0, 3.0);
            host.cursor_draw(true);
        }
        self.info_shown = true;
        self.info_closed = false;
    }

    /// The branches after the offer at `at`: the entries after it are
    /// scanned while their kinds are 2, 3, 4 or 6 (2 and 4 an Accept
    /// branch, 3 a Decline branch, 6 neither); none found, or no entry
    /// after it, counts as both. `(accept, decline)`.
    fn offer_branches(&self, at: usize) -> (bool, bool) {
        let (mut accept, mut decline) = (false, false);
        for entry in self.entries.iter().skip(at + 1) {
            match entry.kind {
                kind::ACCEPT | kind::INFO => accept = true,
                kind::DECLINE => decline = true,
                kind::OTHER => {}
                _ => break,
            }
        }
        if !accept && !decline {
            return (true, true);
        }
        (accept, decline)
    }

    /// `ShowOfferDialog(accept, decline)`: the box "ScriptSequence_
    /// OfferDialog" with the type and text of the offer type (the reference
    /// warns of a type it does not know), a single button without a Decline
    /// branch. `accept` is not read.
    fn show_offer_dialog(&mut self, _accept: bool, decline: bool, host: &mut dyn SequenceHost) {
        let (kind, second) = crate::neuronet::offer_dialog::dialog_args(self.offer_type);
        let text = if second {
            &self.dialog_text_b
        } else {
            &self.dialog_text_a
        };
        self.offer_dialog = host.open_offer_dialog(
            crate::neuronet::offer_dialog::OFFER_WINDOW,
            kind,
            text,
            !decline,
        );
    }

    /// The boxes' answers since the last update, as their callbacks take
    /// them (`OnOfferAnswer`, `OnInfoDialogClosed`).
    pub fn poll_dialogs(&mut self, host: &mut dyn SequenceHost) {
        if let Some(answer) = self.offer_dialog.and_then(|d| host.take_offer_answer(d)) {
            self.on_offer_answer(answer, host);
        }
        if let Some(answer) = self.info_dialog.and_then(|d| host.take_offer_answer(d)) {
            self.on_info_dialog_closed(answer, host);
        }
    }

    /// The end of an offer or info box's run: the box deleted, the
    /// letterbox back in and the cursor off, the current script run out.
    fn close_dialog(&mut self, dialog: Option<NodeId>, host: &mut dyn SequenceHost) {
        if let Some(d) = dialog {
            host.close_offer_dialog(d);
        }
        if self.letterbox {
            host.letterbox(1.0, 3.0);
            host.cursor_draw(false);
        }
        if let Some(script) = usize::try_from(self.current)
            .ok()
            .and_then(|i| self.entries.get_mut(i))
            .and_then(|e| e.script.as_mut())
        {
            script.paused = true;
        }
    }

    /// `OnOfferAnswer(answer)`: the first answer sets the flags and tells
    /// the server (`MissionResponse`); with the offer up, the box closes. A
    /// server's group offer (type 3) that is accepted stays up until the
    /// server says who has the mission, and tells it nothing when it has
    /// said so already. An answer other than 0 or 1 does nothing.
    pub fn on_offer_answer(&mut self, answer: i32, host: &mut dyn SequenceHost) {
        let accepted = match answer {
            0 => true,
            1 => false,
            _ => return,
        };
        if !self.offer_answered {
            self.offer_answered = true;
            self.offer_accepted = accepted;
            let group = self.group_offer();
            if !accepted || group.is_none_or(|g| g.answered == 0) {
                if accepted && let Some(group) = group {
                    self.group_offer.set(GroupOffer {
                        waiting: Some(self.id),
                        ..group
                    });
                }
                host.mission_response(
                    self.offer_arg.cast_unsigned(),
                    self.offer_mission_id.cast_unsigned(),
                    accepted,
                );
            }
        }
        if accepted && self.group_offer().is_some_and(|g| g.answered == 0) {
            return;
        }
        self.close_offer(host);
    }

    /// The offer's box closed, when it is up (`OnMissionOfferAnswered`'s
    /// part of the sequence, and `OnOfferAnswer`'s end).
    fn close_offer(&mut self, host: &mut dyn SequenceHost) {
        if !self.offer_shown {
            return;
        }
        let dialog = self.offer_dialog.take();
        self.close_dialog(dialog, host);
        self.offer_shown = false;
    }

    /// The manager's group offer, for this sequence's offer: `None` in
    /// single player and for another type than 3.
    fn group_offer(&self) -> Option<GroupOffer> {
        let group = self.group_offer.get();
        (group.multiplayer && self.offer_type == 3).then_some(group)
    }

    /// `OnInfoDialogClosed`: closed; with the box up, it closes.
    pub fn on_info_dialog_closed(&mut self, _answer: i32, host: &mut dyn SequenceHost) {
        self.info_closed = true;
        if !self.info_shown {
            return;
        }
        let dialog = self.info_dialog.take();
        self.close_dialog(dialog, host);
        self.info_shown = false;
    }

    /// `FindNextOfKinds`: how many entries ahead the next one of `kinds`
    /// is, one past the last when none is.
    fn find_next_of_kinds(&self, kinds: &[i32]) -> i32 {
        let span = self.count() - self.current - 1;
        if span < 1 {
            return span + 1;
        }
        for offset in 1..=span {
            let k = self.entries[(self.current + offset) as usize].kind;
            if kinds.contains(&k) {
                return offset;
            }
        }
        span + 1
    }

    /// `NextEntryIndex`: the entry after the current one, by its kind. A
    /// server's group offer (type 3) that was accepted waits for the
    /// server's word, then takes the Accept branch when the mission is this
    /// player's, and the kind-6 one when it is another member's.
    #[must_use]
    pub fn next_entry_index(&self) -> i32 {
        let k = self.entries[self.current as usize].kind;
        let step = match k {
            kind::PLAIN => 1,
            kind::OFFER if self.offer_answered => {
                if self.offer_accepted {
                    match self.group_offer() {
                        Some(g) if g.answered == 0 => 0,
                        Some(g) if g.acceptor != g.connection => self.find_next_of_kinds(&[0, 6]),
                        _ => self.find_next_of_kinds(&[0, 2, 4]),
                    }
                } else {
                    self.find_next_of_kinds(&[0, 3])
                }
            }
            kind::ACCEPT => self.find_next_of_kinds(&[0, 2, 4]),
            kind::DECLINE => self.find_next_of_kinds(&[0, 3]),
            kind::INFO if self.info_closed => self.find_next_of_kinds(&[0, 2, 4]),
            kind::OTHER => self.find_next_of_kinds(&[0, 6]),
            _ => 0,
        };
        self.current + step
    }

    fn current_parts(&mut self) -> (&mut GfScript, Option<&mut SceneProgram>) {
        let entry = &mut self.entries[self.current as usize];
        (
            entry.script.as_mut().expect("the current entry's script"),
            entry.engine.as_mut(),
        )
    }

    /// `AdvanceCurrent(scale)`: the current script advanced, while playing.
    pub fn advance_current(&mut self, scale: f32, host: &mut dyn SequenceHost) {
        if !self.playing || self.current < 0 {
            return;
        }
        let (script, engine) = self.current_parts();
        script.advance(engine, scale, host);
    }

    /// `Update(ms)`: true once the sequence is done.
    pub fn update(&mut self, ms: i32, cx: &mut ScriptCx<'_>) -> bool {
        self.poll_dialogs(cx.host);
        if !self.playing {
            return false;
        }
        if !self.active {
            return true;
        }
        let mut done = false;
        while self.skip && !done {
            let pool = self.pool.clone();
            let sounds = self.sounds.clone();
            let room_props = self.room_props.clone();
            let (script, engine) = self.current_parts();
            script.paused = true;
            let mut engine = engine;
            script.update(engine.as_deref_mut(), 0, cx.host);
            script.teardown(engine, &pool, &sounds, &room_props);
            self.created.borrow_mut().remove(&self.id);
            self.current = self.next_entry_index();
            if self.current >= self.count() {
                self.current = -1;
                done = true;
            } else {
                let k = self.entries[self.current as usize].kind;
                if k == kind::OFFER || k == kind::INFO {
                    self.skip = false;
                }
                self.start_entry(self.current, cx);
            }
        }
        if !done {
            let pool = self.pool.clone();
            let sounds = self.sounds.clone();
            let room_props = self.room_props.clone();
            let (script, engine) = self.current_parts();
            let mut engine = engine;
            if !script.update(engine.as_deref_mut(), ms, cx.host) {
                return !self.active;
            }
            script.teardown(engine, &pool, &sounds, &room_props);
            self.created.borrow_mut().remove(&self.id);
            let next = self.next_entry_index();
            self.current = next;
            if next < self.count() {
                self.start_entry(next, cx);
                return !self.active;
            }
            self.current = -1;
        }
        self.stop_playback(cx.host);
        self.current = -1;
        self.active = false;
        !self.active
    }

    /// `StopPlayback`, once: the location change, the letterbox out, the
    /// room's audio and camera back, `RTCDone`.
    pub fn stop_playback(&mut self, host: &mut dyn SequenceHost) {
        if self.stopped {
            return;
        }
        let moved = self.location != 0;
        if moved {
            host.move_to_location(self.location);
            host.set_fade_immediate(1.0);
            host.hold_time();
        }
        if self.restore_player
            && !moved
            && self.player_saved
            && let Some(save) = self.player.as_ref()
        {
            let mut c = save.character.borrow_mut();
            if let Some(body) = c.lod.body {
                self.bodies
                    .restore(body, save.frame.pos, save.frame.orient, save.height);
            }
            c.height = save.height;
        }
        if self.letterbox && !moved {
            host.letterbox(0.0, 3.0);
            host.lock_hotspots(false);
            host.cursor_draw(true);
            if let Some(room) = self.room {
                host.request_character_scripts(room);
            }
        }
        if self.duck_ambient && !moved {
            host.restore_ambient(self.duck_slow);
        }
        if self.duck_music && !moved {
            host.restore_music(self.duck_slow);
        }
        if self.restore_camera
            && !moved
            && let Some(room) = self.room
        {
            host.restore_room_camera(room, &self.camera);
        }
        self.stopped = true;
        // The oracle's `gfseq` record of the stop (seq 51).
        crate::oracle::trace::note(crate::oracle::trace::Trace::GfSeq {
            start: false,
            name: self.name.clone().unwrap_or_default(),
            skip: self.skip,
        });
        if self.rtc_id != 0 {
            host.rtc_done(self.rtc_id);
        }
        if let Some(callback) = self.callback {
            host.sequence_done(callback);
        }
    }

    /// The entries' scripts torn down as the sequence is deleted
    /// (`~FGfScriptEntry`), stopped first unless already.
    fn release(&mut self, host: &mut dyn SequenceHost) {
        self.stop_playback(host);
        // The destructor deletes the offer box (not the info box).
        if let Some(d) = self.offer_dialog.take() {
            host.close_offer_dialog(d);
        }
        for entry in &mut self.entries {
            if let Some(script) = entry.script.as_mut() {
                script.teardown(
                    entry.engine.as_mut(),
                    &self.pool,
                    &self.sounds,
                    &self.room_props,
                );
            }
        }
        self.created.borrow_mut().remove(&self.id);
        // The destructor deletes the characters the sequence made.
        let own = std::mem::take(&mut self.characters.borrow_mut().own);
        self.leftovers
            .borrow_mut()
            .dead
            .extend(own.into_iter().map(|(c, _)| c));
    }

    /// `RestartCurrent`: the current script restarted (`Restart`),
    /// playing again.
    pub fn restart_current(&mut self) {
        let entry = &mut self.entries[self.current as usize];
        if let Some(engine) = entry.engine.as_mut() {
            engine.player.stop();
            engine.player.start(0);
        }
        self.playing = true;
    }
}

/// A sequence's handle in the manager.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SequenceId(pub(super) u32);

/// What a server says of its group's mission (`G_MissionOfferAnswered`,
/// `G_MissionOfferAcceptorId`, IClient slot 114), and the sequence whose
/// accepted offer waits for it (`G_MissionOfferSequence`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GroupOffer {
    /// `!SinglePlayer()`.
    pub multiplayer: bool,
    /// The group's mission, 0 for none, and the member who took it.
    pub answered: u32,
    pub acceptor: u32,
    /// `GetPlayerConnectionId`.
    pub connection: u32,
    /// The server said so since the last poll.
    pub news: bool,
    /// The manager's: the sequence that waits.
    pub waiting: Option<SequenceId>,
}

/// The group offer, shared by the manager's sequences.
type SharedGroupOffer = Rc<std::cell::Cell<GroupOffer>>;

/// The script manager (`FGfScriptManager`): its sequences in order.
#[derive(Default)]
pub struct ScriptManager {
    sequences: Vec<(SequenceId, ScriptSequence)>,
    next_id: u32,
    /// The Gf camera pool (`G_GfCameraPool`).
    pub pool: SharedPool,
    created: SharedCreated,
    /// The scripts' sound commands, for the host.
    pub sounds: SharedSounds,
    /// The scripts' leftovers.
    leftovers: SharedLeftovers,
    /// The scripts' calls on their characters' bodies.
    pub bodies: SharedBodies,
    /// The props the scripts gave to their rooms, for the host.
    pub room_props: SharedRoomProps,
    /// The scripts' particle systems' commands, for the client.
    pub psys: super::scene_components::SharedPsys,
    /// The particle systems of the room being drawn, by serial and in
    /// `RoomControlDraw`'s order, for the client.
    pub psys_draws: Vec<u32>,
    group_offer: SharedGroupOffer,
}

impl ScriptManager {
    /// `FGfScriptManager::DrawEffects(room)`: the particle systems of the
    /// current script of each sequence of `room` that plays, by serial and
    /// in the order their entities were spawned.
    pub fn room_psys(&self, room: u32) -> impl Iterator<Item = u32> + '_ {
        self.sequences
            .iter()
            .map(|(_, s)| s)
            .filter(move |s| s.room == Some(room) && s.playing)
            .filter_map(|s| s.entries.get(usize::try_from(s.current).ok()?))
            .filter_map(|entry| entry.script.as_ref())
            .flat_map(|script| script.spawned.iter().flatten())
            .filter_map(|component| match &component.borrow().kind {
                ComponentKind::Psys(p) => Some(p.serial),
                _ => None,
            })
    }

    /// `CreateSequence(room, findable)`: a new sequence with room for
    /// 0x20 entries, appended.
    pub fn create_sequence(&mut self, room: Option<u32>, findable: bool) -> SequenceId {
        let id = SequenceId(self.next_id);
        self.next_id = self.next_id.wrapping_add(1);
        let mut sequence =
            ScriptSequence::new(id, room, findable, self.pool.clone(), self.created.clone());
        sequence.sounds = self.sounds.clone();
        sequence.leftovers = self.leftovers.clone();
        sequence.bodies = self.bodies.clone();
        sequence.room_props = self.room_props.clone();
        sequence.psys = self.psys.clone();
        sequence.group_offer = self.group_offer.clone();
        self.sequences.push((id, sequence));
        id
    }

    /// The sequence, if it is listed.
    #[must_use]
    pub fn sequence(&self, id: SequenceId) -> Option<&ScriptSequence> {
        self.sequences
            .iter()
            .find(|(i, _)| *i == id)
            .map(|(_, s)| s)
    }

    /// The sequence, if it is listed.
    pub fn sequence_mut(&mut self, id: SequenceId) -> Option<&mut ScriptSequence> {
        self.sequences
            .iter_mut()
            .find(|(i, _)| *i == id)
            .map(|(_, s)| s)
    }

    /// The sequences in order.
    pub fn sequences(&self) -> impl Iterator<Item = (SequenceId, &ScriptSequence)> {
        self.sequences.iter().map(|(i, s)| (*i, s))
    }

    /// Every sequence's scripts.
    pub fn scripts_mut(&mut self) -> impl Iterator<Item = &mut GfScript> {
        self.sequences
            .iter_mut()
            .flat_map(|(_, s)| s.entries.iter_mut())
            .filter_map(|e| e.script.as_mut())
    }

    /// The group offer as the client has it now; the waiting sequence and
    /// news not polled yet are kept.
    pub fn set_group_offer(&self, offer: GroupOffer) {
        let old = self.group_offer.get();
        self.group_offer.set(GroupOffer {
            news: old.news || offer.news,
            waiting: old.waiting,
            ..offer
        });
    }

    /// The offer and info boxes' answers of every sequence, as the boxes'
    /// callbacks run them inside the click that answers
    /// (`OnOfferAnswer`, `OnInfoDialogClosed`): the client polls them as
    /// the interface update returns, before the local server's tick. Before
    /// them the server's word of a group's mission, when there is one: the
    /// offer that waits for it closes (`OnMissionOfferAnswered`).
    pub fn poll_dialogs(&mut self, host: &mut dyn SequenceHost) {
        let offer = self.group_offer.get();
        if offer.news {
            self.group_offer.set(GroupOffer {
                news: false,
                waiting: None,
                ..offer
            });
            if let Some(s) = offer.waiting.and_then(|id| self.sequence_mut(id)) {
                s.close_offer(host);
            }
        }
        for (_, s) in &mut self.sequences {
            s.poll_dialogs(host);
        }
    }

    /// `Update(ms)`: every sequence advanced, the finished ones deleted
    /// (stopped first), then the Gf audio fade stepped.
    pub fn update(&mut self, ms: i32, cx: &mut ScriptCx<'_>) {
        self.reap(cx.host);
        let mut at = 0;
        while at < self.sequences.len() {
            if self.sequences[at].1.update(ms, cx) {
                let (_, mut sequence) = self.sequences.remove(at);
                sequence.release(cx.host);
            } else {
                at += 1;
            }
            // A take-over during the step destroyed those own scripts.
            for p in self.destroy_doomed(cx.host) {
                if p < at {
                    at -= 1;
                }
            }
        }
        let seconds = (f64::from(ms) * 0.001) as f32;
        // The Gf fade moved: each sequence whose sounds use it refreshes
        // its current script's spawned objects (slot 21, `RefreshSound`).
        if cx.host.tick_audio_fade(seconds) {
            for (_, s) in &self.sequences {
                if !s.sounds_use_fade {
                    continue;
                }
                let Some(script) = s.current_entry().and_then(|e| e.script.as_ref()) else {
                    continue;
                };
                for object in script.spawned.iter().flatten() {
                    if let ComponentKind::Sound(sound) = &mut object.borrow_mut().kind {
                        sound.refresh();
                    }
                }
            }
        }
    }

    /// `CanSkipAll`: false while a letterboxed sequence that cannot be
    /// skipped exists.
    #[must_use]
    pub fn can_skip_all(&self) -> bool {
        !self
            .sequences
            .iter()
            .any(|(_, s)| s.letterbox && !s.field_15)
    }

    /// A sequence is letterboxed: `OnEvent(0xf)` takes the event.
    #[must_use]
    pub fn letterboxed(&self) -> bool {
        self.sequences.iter().any(|(_, s)| s.letterbox)
    }

    /// `OnEvent(0xf)`: every letterboxed sequence that plays and can be
    /// skipped is marked to skip; whether there was a letterboxed one.
    pub fn skip(&mut self) -> bool {
        let mut any = false;
        for (_, s) in &mut self.sequences {
            if !s.letterbox {
                continue;
            }
            if s.playing && s.field_15 {
                s.skip = true;
            }
            any = true;
        }
        any
    }

    /// The own scripts a take-over destroyed outside the manager's update
    /// (a sequence played by the room or a character): stopped and taken
    /// out.
    pub fn reap(&mut self, host: &mut dyn SequenceHost) {
        let _ = self.destroy_doomed(host);
    }

    /// The own scripts the take-overs let go, destroyed as the reference
    /// destroys them inside the take (`Doomed`), which has stopped what
    /// they played: the light group, layer, render mode and ambient
    /// source the character had before the teardown (what the taking script
    /// set) kept, its `gfseq` stop record moved back to the take's place in the
    /// oracle's trace, and the take's state put over the reset's (no
    /// self-update, state 1). The positions the destroyed sequences had,
    /// in order.
    fn destroy_doomed(&mut self, host: &mut dyn SequenceHost) -> Vec<usize> {
        let mut doomed = std::mem::take(&mut self.leftovers.borrow_mut().doomed);
        let mut removed = Vec::new();
        for n in 0..doomed.len() {
            let Some(p) = self.sequences.iter().position(|(i, _)| *i == doomed[n].id) else {
                continue;
            };
            let kept = {
                let c = doomed[n].character.borrow();
                (
                    c.light_group,
                    c.layer,
                    c.render_mode,
                    c.ambient_source.clone(),
                )
            };
            let traced = crate::oracle::trace::mark();
            let (_, mut sequence) = self.sequences.remove(p);
            sequence.release(host);
            removed.push(p);
            let trace_mark = doomed[n].trace_mark.min(traced);
            crate::oracle::trace::move_since(traced, trace_mark);
            let trace_moved = crate::oracle::trace::mark() - traced;
            for later in &mut doomed[n + 1..] {
                if later.trace_mark >= trace_mark {
                    later.trace_mark += trace_moved;
                }
            }
            let mut c = doomed[n].character.borrow_mut();
            (c.light_group, c.layer, c.render_mode, c.ambient_source) = kept;
            c.no_update = true;
            c.script_state = 1;
        }
        removed
    }

    /// The characters deleted with their sequences, whose bodies the
    /// host destroys.
    pub fn take_dead_characters(&mut self) -> Vec<SharedCharacter> {
        std::mem::take(&mut self.leftovers.borrow_mut().dead)
    }

    /// The spawns made since the last take, in order (the oracle's
    /// `OracleOnScriptSpawn`).
    pub fn take_spawns(&mut self) -> Vec<SpawnNote> {
        std::mem::take(&mut self.leftovers.borrow_mut().spawns)
    }

    /// How many spawns are not yet taken, for [`Self::take_spawns_since`].
    #[must_use]
    pub fn spawns_made(&self) -> usize {
        self.leftovers.borrow().spawns.len()
    }

    /// The spawns made since [`Self::spawns_made`] answered `made`, taken.
    pub fn take_spawns_since(&mut self, made: usize) -> Vec<SpawnNote> {
        let spawns = &mut self.leftovers.borrow_mut().spawns;
        spawns.split_off(made.min(spawns.len()))
    }

    /// The first spawn not yet taken of the script `file`, taken.
    pub fn take_spawn_of(&mut self, file: Option<&[u8]>) -> Option<SpawnNote> {
        let mut leftovers = self.leftovers.borrow_mut();
        let at = leftovers
            .spawns
            .iter()
            .position(|n| n.script_file.as_deref() == file)?;
        Some(leftovers.spawns.remove(at))
    }

    /// `DestroySequence`: the sequence stopped and taken out, if listed.
    pub fn destroy_sequence(&mut self, id: SequenceId, host: &mut dyn SequenceHost) {
        if let Some(at) = self.sequences.iter().position(|(i, _)| *i == id) {
            let (_, mut sequence) = self.sequences.remove(at);
            sequence.release(host);
        }
    }

    /// `DestroyAll`: every sequence stopped and deleted.
    pub fn destroy_all(&mut self, host: &mut dyn SequenceHost) {
        for (_, mut sequence) in std::mem::take(&mut self.sequences) {
            sequence.release(host);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::character_object::AmbientSource;
    use super::*;

    struct Nothing;

    impl DataSource for Nothing {
        fn read(&self, _: &[u8]) -> Option<Vec<u8>> {
            None
        }
    }

    #[derive(Default)]
    struct Log(Vec<String>);

    impl SequenceHost for Log {
        fn letterbox(&mut self, target: f32, _rate: f32) {
            self.0.push(format!("letterbox {target}"));
        }
        fn hold_time(&mut self) {
            self.0.push("hold".into());
        }
        fn rtc_done(&mut self, id: u32) {
            self.0.push(format!("rtc {id}"));
        }
        fn sequence_done(&mut self, callback: CameraDone) {
            self.0.push(format!("{callback:?}"));
        }
    }

    fn sequence(kinds: &[i32]) -> ScriptSequence {
        let mut s = ScriptSequence::new(
            SequenceId(0),
            Some(1),
            false,
            SharedPool::default(),
            SharedCreated::default(),
        );
        for &k in kinds {
            s.entries.push(ScriptEntry {
                kind: k,
                ..ScriptEntry::default()
            });
        }
        s.current = 0;
        s
    }

    #[test]
    fn the_next_entry_follows_the_kinds() {
        let mut s = sequence(&[kind::OFFER, kind::ACCEPT, kind::DECLINE, kind::PLAIN]);
        assert_eq!(s.next_entry_index(), 0, "an unanswered offer waits");
        s.offer_answered = true;
        s.offer_accepted = true;
        assert_eq!(s.next_entry_index(), 1);
        s.offer_accepted = false;
        assert_eq!(s.next_entry_index(), 2);
        s.current = 1;
        assert_eq!(
            s.next_entry_index(),
            3,
            "an Accept branch skips the Decline"
        );
        s.current = 3;
        assert_eq!(s.next_entry_index(), 4);
        let s = sequence(&[kind::TRAFFIC]);
        assert_eq!(s.next_entry_index(), 0, "traffic repeats");
        let mut s = sequence(&[kind::INFO, kind::DECLINE]);
        assert_eq!(s.next_entry_index(), 0);
        s.info_closed = true;
        assert_eq!(s.next_entry_index(), 2, "no Accept branch: past the end");
    }

    #[test]
    fn a_sequence_without_engines_runs_out_and_stops_once() {
        let source = Nothing;
        let mut module = ScriptModule::new();
        let mut reports = Reports::default();
        let mut host = Log::default();
        let mut manager = ScriptManager::default();
        let id = manager.create_sequence(Some(7), true);
        {
            let mut cx = ScriptCx {
                source: &source,
                module: &mut module,
                reports: &mut reports,
                host: &mut host,
                game: None,
                rooms: &NoRooms,
                engine: None,
                rand: None,
                light_archs: None,
                lods: None,
            };
            let s = manager.sequence_mut(id).expect("listed");
            s.add_script(b"missing.thn", kind::PLAIN, Frame::IDENTITY, None, &mut cx);
            s.add_script(b"", kind::PLAIN, Frame::IDENTITY, None, &mut cx);
            s.rtc_id = 9;
            s.callback = Some(CameraDone::NavBarScriptDone);
            s.play(&mut cx);
            assert_eq!(s.current, 0);
            assert!(s.active && s.playing && !s.stopped);
            manager.update(16, &mut cx);
            assert_eq!(
                manager.sequence(id).expect("listed").current,
                1,
                "the first script finished, the second started"
            );
            manager.update(16, &mut cx);
        }
        assert!(manager.sequence(id).is_none(), "both scripts ran out");
        assert_eq!(
            host.0,
            [
                "letterbox 1",
                "hold",
                "hold",
                "letterbox 0",
                "rtc 9",
                "NavBarScriptDone"
            ],
            "the callback last, once"
        );
        assert_eq!(reports.0.len(), 2);
    }

    /// A host over a real interface: the offer boxes open in it.
    struct UiHost {
        ui: neuron_client::ui::tree::Ui,
        log: Vec<String>,
    }

    impl UiHost {
        fn new() -> UiHost {
            let mut ui = neuron_client::ui::tree::Ui::new(
                neuron_client::ui::widescreen::Surface::new(1024, 768),
            );
            crate::neuronet::offer_dialog::register(&mut ui.factory);
            UiHost {
                ui,
                log: Vec::new(),
            }
        }
    }

    impl SequenceHost for UiHost {
        fn letterbox(&mut self, target: f32, _rate: f32) {
            self.log.push(format!("letterbox {target}"));
        }
        fn cursor_draw(&mut self, on: bool) {
            self.log.push(format!("cursor {on}"));
        }
        fn open_offer_dialog(
            &mut self,
            window: &[u8],
            kind: i32,
            text: &FmtStr,
            single: bool,
        ) -> Option<NodeId> {
            self.log.push(format!(
                "open {} {kind} {single}",
                String::from_utf8_lossy(window)
            ));
            crate::neuronet::offer_dialog::open(&mut self.ui, window, kind, text, single)
        }
        fn navmap_focus_text(&mut self, text: &FmtStr) {
            self.log.push(format!("focus {:#x}", text.mad_lib_id));
        }
        fn take_offer_answer(&mut self, dialog: NodeId) -> Option<i32> {
            crate::neuronet::offer_dialog::take_answer(&mut self.ui, dialog)
        }
        fn close_offer_dialog(&mut self, dialog: NodeId) {
            self.ui.delete_tree(dialog);
        }
        fn mission_response(&mut self, arg: u32, mission_id: u32, accepted: bool) {
            self.log
                .push(format!("response {arg} {mission_id} {accepted}"));
        }
    }

    fn click(host: &mut UiHost, dialog: NodeId, accept: bool) {
        let d = host
            .ui
            .widget::<crate::neuronet::offer_dialog::NnOfferDialog>(dialog)
            .expect("the box");
        let button = if accept {
            d.accept_button
        } else {
            d.decline_button
        };
        assert!(crate::neuronet::offer_dialog::click(
            &mut host.ui,
            dialog,
            button.expect("the button")
        ));
    }

    #[test]
    fn the_offer_scans_its_branches() {
        assert_eq!(sequence(&[kind::OFFER]).offer_branches(0), (true, true));
        assert_eq!(
            sequence(&[kind::OFFER, kind::ACCEPT, kind::DECLINE]).offer_branches(0),
            (true, true)
        );
        assert_eq!(
            sequence(&[kind::OFFER, kind::ACCEPT, kind::PLAIN, kind::DECLINE]).offer_branches(0),
            (true, false),
            "a plain entry ends the scan"
        );
        assert_eq!(
            sequence(&[kind::OFFER, kind::OTHER, kind::DECLINE]).offer_branches(0),
            (false, true)
        );
        assert_eq!(
            sequence(&[kind::OFFER, kind::INFO]).offer_branches(0),
            (true, false)
        );
        assert_eq!(
            sequence(&[kind::OFFER, kind::PLAIN]).offer_branches(0),
            (true, true),
            "no branch counts as both"
        );
    }

    /// `ShowOfferDialog` and `OnOfferAnswer`: the box of the offer type, a
    /// single button without a Decline branch; the first answer tells the
    /// server and closes the box with the letterbox back in; a later
    /// answer does nothing. The destructor deletes a box still up.
    #[test]
    fn an_offer_opens_the_box_and_its_answer_closes_it() {
        let mut host = UiHost::new();
        let mut s = sequence(&[kind::OFFER, kind::ACCEPT, kind::DECLINE]);
        s.set_dialog(1, 7, 42, &FmtStr::new(0x5cd), &FmtStr::new(0x5ce));
        let (accept, decline) = s.offer_branches(0);
        s.show_offer_dialog(accept, decline, &mut host);
        s.offer_shown = true;
        let dialog = s.offer_dialog.expect("the box");
        assert!(host.ui.contains(dialog));
        s.poll_dialogs(&mut host);
        assert!(!s.offer_answered, "no answer yet");
        click(&mut host, dialog, false);
        s.poll_dialogs(&mut host);
        assert!(s.offer_answered && !s.offer_accepted && !s.offer_shown);
        assert!(s.offer_dialog.is_none() && !host.ui.contains(dialog));
        assert_eq!(s.next_entry_index(), 2, "the Decline branch");
        s.on_offer_answer(0, &mut host);
        assert!(!s.offer_accepted, "the first answer stands");
        assert_eq!(
            host.log,
            [
                "open ScriptSequence_OfferDialog 1 false",
                "response 7 42 false",
                "letterbox 1",
                "cursor false",
            ]
        );

        // Type 2 (the second text), no Decline branch: one button.
        let mut s = sequence(&[kind::OFFER, kind::ACCEPT]);
        s.set_dialog(2, 0, 0, &FmtStr::new(0x5cd), &FmtStr::new(0x5ce));
        let (accept, decline) = s.offer_branches(0);
        host.log.clear();
        s.show_offer_dialog(accept, decline, &mut host);
        let dialog = s.offer_dialog.expect("the box");
        assert!(
            host.ui
                .widget::<crate::neuronet::offer_dialog::NnOfferDialog>(dialog)
                .unwrap()
                .single_button
        );
        assert_eq!(host.log, ["open ScriptSequence_OfferDialog 2 true"]);
        s.release(&mut host);
        assert!(!host.ui.contains(dialog), "the destructor deletes the box");
    }

    /// A group's offer on a server: accepted, it stays up until the server
    /// says whose the mission is, then runs on by that.
    #[test]
    fn a_groups_offer_waits_for_the_servers_word() {
        for (acceptor, next) in [(5, 1), (6, 2)] {
            let mut host = UiHost::new();
            let mut manager = ScriptManager::default();
            let id = manager.create_sequence(Some(1), false);
            let set = |manager: &ScriptManager, answered, news| {
                manager.set_group_offer(GroupOffer {
                    multiplayer: true,
                    answered,
                    acceptor,
                    connection: 5,
                    news,
                    ..GroupOffer::default()
                });
            };
            set(&manager, 0, false);
            let s = manager.sequence_mut(id).unwrap();
            for kind in [kind::OFFER, kind::ACCEPT, kind::OTHER] {
                s.entries.push(ScriptEntry {
                    kind,
                    ..ScriptEntry::default()
                });
            }
            s.current = 0;
            s.set_dialog(3, 7, 42, &FmtStr::new(0x5cd), &FmtStr::new(0x5ce));
            s.show_offer_dialog(true, false, &mut host);
            s.offer_shown = true;
            let dialog = s.offer_dialog.expect("the box");
            host.log.clear();
            click(&mut host, dialog, true);
            manager.poll_dialogs(&mut host);
            assert_eq!(host.log, ["response 7 42 true"]);
            assert!(host.ui.contains(dialog), "it waits");
            assert_eq!(manager.sequence(id).unwrap().next_entry_index(), 0);
            // Another frame, then the server's word.
            set(&manager, 0, false);
            manager.poll_dialogs(&mut host);
            assert!(host.ui.contains(dialog));
            set(&manager, 42, true);
            manager.poll_dialogs(&mut host);
            assert!(!host.ui.contains(dialog));
            let s = manager.sequence(id).unwrap();
            assert!(!s.offer_shown);
            assert_eq!(s.next_entry_index(), next, "acceptor {acceptor}");
        }
    }

    /// The kind-4 info box: the map focused on its text first, then the box
    /// opened; closed by its button, the box deleted.
    #[test]
    fn the_info_box_closes() {
        let mut host = UiHost::new();
        let mut s = sequence(&[kind::INFO, kind::ACCEPT]);
        s.set_dialog(1, 0, 0, &FmtStr::new(0x5cd), &FmtStr::new(0x5ce));
        s.show_info_dialog(&mut host);
        assert!(s.info_shown && !s.info_closed);
        assert_eq!(
            host.log,
            [
                "focus 0x5ce",
                "open ScriptSequence_InfoDialog 4 true",
                "letterbox 0",
                "cursor true",
            ]
        );
        let dialog = s.info_dialog.expect("the box");
        click(&mut host, dialog, true);
        s.poll_dialogs(&mut host);
        assert!(s.info_closed && !s.info_shown);
        assert!(!host.ui.contains(dialog));
        assert_eq!(s.next_entry_index(), 1);
    }

    #[test]
    fn a_skip_marks_the_letterboxed_sequences_that_play() {
        let mut manager = ScriptManager::default();
        let a = manager.create_sequence(None, false);
        let b = manager.create_sequence(None, false);
        manager.sequence_mut(a).expect("a").playing = true;
        manager.sequence_mut(b).expect("b").letterbox = false;
        assert!(manager.letterboxed());
        assert!(manager.can_skip_all());
        assert!(manager.skip());
        assert!(manager.sequence(a).expect("a").skip);
        assert!(!manager.sequence(b).expect("b").skip);
        manager.sequence_mut(a).expect("a").field_15 = false;
        assert!(!manager.can_skip_all());
        manager.destroy_all(&mut NoHost);
        assert_eq!(manager.sequences().count(), 0);
        assert!(!manager.letterboxed());
    }

    /// A scene component.
    fn scene() -> SharedComponent {
        Rc::new(RefCell::new(Component {
            frame: Frame::IDENTITY,
            name: None,
            entity_type: entity::SCENE,
            reference: false,
            kind: ComponentKind::Scene { ambient: [0.5; 3] },
        }))
    }

    /// A character of room 1 without a body, lit by `scene`, and a script
    /// whose DEFORMABLE it is.
    fn character_and_script(scene: &SharedComponent) -> (SharedCharacter, GfScript) {
        let props = CharacterProperties::default();
        let desc = CharacterDesc {
            props: &props,
            placement: None,
            script_spatial: true,
            frame: Frame::IDENTITY,
        };
        let mut character = CharacterObject::load(
            1,
            &desc,
            &mut CharacterCx {
                game: &GameData::default(),
                engine: None,
                reports: &mut Reports::default(),
                shared: &mut CharacterLod::default(),
            },
        );
        character.ambient_source = Some(AmbientSource::new(scene));
        let character: SharedCharacter = Rc::new(RefCell::new(character));
        let deformable = Deformable::new(
            character.clone(),
            None,
            false,
            None,
            SharedBodies::default(),
            (None, Some(1), b"own.thn"),
        );
        let mut script = GfScript::new();
        script.spawned = vec![Some(Rc::new(RefCell::new(Component {
            frame: Frame::IDENTITY,
            name: None,
            entity_type: entity::DEFORMABLE,
            reference: false,
            kind: ComponentKind::Deformable(Box::new(deformable)),
        })))];
        (character, script)
    }

    /// `Teardown`: `SetScene(0)` takes the scene's ambient from the
    /// character, and `ClearProps` hands the deleted props' material
    /// entries to the host, once.
    #[test]
    fn a_teardown_lets_the_scene_and_the_material_entries_go() {
        let scene = scene();
        let (character, mut script) = character_and_script(&scene);
        let entry = neuron_client::engine::MaterialEntry::of_path(b"a.mat");
        let mut prop = load_prop(
            b"gun",
            b"gun",
            4,
            &Frame::IDENTITY,
            0,
            &GameData::default(),
            None,
            None,
            &mut Reports::default(),
        );
        prop.entries = vec![None, Some(entry)];
        script.props = vec![prop];
        let changes = SharedRoomProps::default();
        for _ in 0..2 {
            script.teardown(None, &Rc::default(), &SharedSounds::default(), &changes);
            assert_eq!(character.borrow().ambient_source, None);
            assert_eq!(changes.borrow().released, [entry]);
        }
    }

    /// An own script a take-over destroyed is torn down after the step, but
    /// as if inside the take: the taking script's scene stays the
    /// character's ambient source.
    #[test]
    fn a_doomed_scripts_teardown_keeps_the_taking_scripts_scene() {
        let taking = scene();
        let (character, script) = character_and_script(&taking);
        character.borrow_mut().light_group = 5;
        let mut manager = ScriptManager::default();
        let id = manager.create_sequence(Some(1), false);
        let own = manager.sequence_mut(id).expect("listed");
        own.entries.push(ScriptEntry {
            script: Some(script),
            ..ScriptEntry::default()
        });
        manager.leftovers.borrow_mut().doomed.push(Doomed {
            id,
            character: character.clone(),
            trace_mark: 0,
        });
        manager.reap(&mut Log::default());
        assert!(manager.sequence(id).is_none(), "destroyed");
        let c = character.borrow();
        assert_eq!(c.light_group, 5);
        assert_eq!(c.ambient_source, Some(AmbientSource::new(&taking)));
    }

    /// `ApplySpecialMarker`: a `special/` marker goes to the room's last
    /// setpoint of the script's character with its segment, in the script
    /// frame, and `special/p` gives the player character its height; a
    /// marker without such a setpoint is reported and stays, one of another
    /// name stays.
    #[test]
    fn a_special_marker_takes_the_rooms_setpoint() {
        struct Room(RoomData, SharedCharacter);
        impl RoomSource for Room {
            fn room_data(&self, room: u32) -> Option<&RoomData> {
                (room == 1).then_some(&self.0)
            }
            fn room_character(
                &self,
                _: u32,
                find: CharacterFind<'_>,
                _: &mut Reports,
            ) -> Option<SharedCharacter> {
                (find == CharacterFind::Player).then(|| self.1.clone())
            }
        }
        let (player, _) = character_and_script(&scene());
        let setpoint = |name: &[u8], y: f32| super::super::room_data::Setpoint {
            name: Some(name.to_vec()),
            frame: Frame {
                pos: [10.0, y, 20.0],
                ..Frame::IDENTITY
            },
            props: SetpointProps::default(),
        };
        let data = RoomData {
            setpoints: vec![
                setpoint(b"Zs/NPC/Bar/01/P/Stand", 3.0),
                setpoint(b"Zs/npc/bar/01/p/Special", 4.0),
                setpoint(b"Zs/NPC/Bar/02/P/Stand", 5.0),
            ],
            ..RoomData::default()
        };
        let rooms = Room(data, player.clone());
        let mut script = GfScript::new();
        script.name = Some(b"Zg/NPC/Bar/1/A/Stand".to_vec());
        let frame = Frame {
            pos: [1.0, 1.0, 1.0],
            ..Frame::IDENTITY
        };
        let mut module = ScriptModule::new();
        let mut reports = Reports::default();
        let mut place = |name: &[u8]| {
            let marker = Rc::new(RefCell::new(Component {
                frame,
                name: Some(name.to_vec()),
                entity_type: entity::MARKER,
                reference: false,
                kind: ComponentKind::Marker { world: frame },
            }));
            let mut controls = Controls {
                component: marker.clone(),
                pool: Rc::default(),
                spawned: None,
            };
            let before = reports.0.len();
            let mut cx = ScriptCx {
                source: &Nothing,
                module: &mut module,
                reports: &mut reports,
                host: &mut NoHost,
                game: None,
                rooms: &rooms,
                engine: None,
                rand: None,
                light_archs: None,
                lods: None,
            };
            script.apply_special_marker(
                name,
                &mut controls,
                &mut cx,
                Some(1),
                &frame,
                &SharedBodies::default(),
            );
            let ComponentKind::Marker { world } = marker.borrow().kind.clone() else {
                unreachable!()
            };
            (world.pos, reports.0.len() - before)
        };
        assert_eq!(place(b"Special/P"), ([10.0, 4.0, 20.0], 0), "the last");
        assert_eq!(player.borrow().height, 3.0, "in the script frame");
        assert_eq!(place(b"Special/A"), (frame.pos, 2), "no such setpoint");
        assert_eq!(place(b"Prop_marker"), (frame.pos, 0));
    }

    /// `FGfScriptManager::DrawEffects(room)`: the particle systems of the
    /// current script of each playing sequence of the room, sequence by
    /// sequence in the order their entities were spawned.
    #[test]
    fn a_rooms_particle_systems_are_its_playing_sequences() {
        let psys = |queue: &super::super::scene_components::SharedPsys| {
            let bound = ScriptPsys::bind(b"smoke", queue.clone());
            let serial = bound.serial;
            let component = Rc::new(RefCell::new(Component {
                frame: Frame::IDENTITY,
                name: None,
                entity_type: entity::PSYS,
                reference: false,
                kind: ComponentKind::Psys(Box::new(bound)),
            }));
            (serial, Some(component))
        };
        let mut manager = ScriptManager::default();
        let queue = manager.psys.clone();
        let mut add = |room: u32, playing: bool| {
            let id = manager.create_sequence(Some(room), false);
            let s = manager.sequence_mut(id).expect("listed");
            let mut serials = Vec::new();
            for _ in 0..2 {
                let (a, first) = psys(&queue);
                let (b, second) = psys(&queue);
                serials.push([a, b]);
                let mut script = GfScript::new();
                script.spawned = vec![first, None, second];
                s.entries.push(ScriptEntry {
                    script: Some(script),
                    ..ScriptEntry::default()
                });
            }
            s.playing = playing;
            s.current = 1;
            serials[1]
        };
        let first = add(1, true);
        add(1, false);
        let other = add(2, true);
        let last = add(1, true);
        assert_eq!(
            manager.room_psys(1).collect::<Vec<_>>(),
            [first, last].concat()
        );
        assert_eq!(manager.room_psys(2).collect::<Vec<_>>(), other);
        // A playing sequence without a current script draws nothing.
        for (_, s) in &mut manager.sequences {
            s.current = -1;
        }
        assert_eq!(manager.room_psys(1).count(), 0);
    }
}
