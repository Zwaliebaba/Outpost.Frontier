//! The client's one owning value (decision O53, record 0009 point 1;
//! work package P5.1): [`ClientContext`], which the frame
//! ([`crate::frame::tick_client_frame`]) and the state machine
//! ([`crate::client_state::ClientStates`]) run over, and the four state
//! objects of `client_state.cpp` over it.
//!
//! The context holds the interface (the engine in `run`, a plain [`Ui`] in
//! tests, behind [`Interface`]) apart from the rest, [`ClientCore`], so a
//! state can hand the interface and the core to the menu side by side. The
//! core holds the session and the client's end of its transport side by
//! side for the same reason, with the client clock, the oracle run, the key
//! map, the loading screen, the intro mode's request and latch, the quit
//! flags and the state the oracle queued.
//!
//! The states:
//!
//! - [`IntroFocus`] (client state 6): `Init`, `Destroy` and `Update` of
//!   `client_state.cpp`'s `IntroFocus`, with the intro base entered at
//!   `Init` and left by the menu (`LeaveIntroBase`) without the server,
//!   its scene ticked and drawn behind the menu, the audio mode and the
//!   sound mixer's tick in each menu frame, and the logo image
//!   (`Nav.LogoImage`) loaded, drawn and released (D1108). What
//!   differs in its scene is D1107's.
//! - [`SpaceEnvironment`] (client state 2, `SpaceApp`):
//!   [`crate::space_state::enter_space`], then stream B's
//!   [`crate::space_state::SpaceApp`] with the "player" camera, updated by
//!   [`crate::space_state::update`]; its flight frame reads the HUD
//!   status panel's views, the letterbox and the bar's open panel.
//! - [`Gameflow`] (client state 3, `GF`, a base, stream C's P5.9): its
//!   first frame enters the player's base through the location controller
//!   (`crate::base::gameflow`), each later frame steps it, and `Destroy`
//!   leaves the base.
//! - [`MissionBriefing`] (client state 8): without a mission route its
//!   first frame leaves for space; with one it shows the route on the
//!   NeuroNet nav map until the player continues.
//!
//! The client's first two frames run at the x87's 24 bits (D1400's client
//! side): the context counts the frames ([`ClientCore::frame`]) and answers
//! [`ClientCore::single_precision`] for frames 1 and 2, which the main
//! menu's column reads when it is built and when it is updated.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use neuron_client::engine::Engine;
use neuron_client::render::ff::device::Backend;
use neuron_client::ui::page::PageDesc;
use neuron_client::ui::tree::{NodeId, Ui};
use neuron_client::ui::widescreen::Surface;
use neuron_core::diag::tick_profile::{self, ClientTickSection};
use neuron_core::time::Clock;

use game_sim::protocol::common::PopUpDialog;
use game_sim::protocol::fmtstr::FmtStr;
use game_sim::protocol::to_server::{CreateNewChar, SkipAutosave};
use game_sim::protocol::{ClientMessage, CommonMessage, ToServer};

use crate::address_book::EntryId;
use crate::audio::{Silent, SoundCalls, SoundLayer};
use crate::base::location_controller::{LocationController, LocationHost};
use crate::base::nav_bar;
use crate::client_services::{ClientServiceState, ClientServices};
use crate::client_state::{ClientStates, Environment, EnvironmentKind, StateHost};
use crate::engine_instance::InstanceEngine;
use crate::frame::FrameHost;
use crate::hud_events::{EventServices, HudEvents};
use crate::intro::char_create::{self, NewCharacter, PageCharacterCreate, StartingPackage};
use crate::intro::char_select::{self, CharacterRequest, CharacterRow, PageCharacterSelect};
use crate::intro::char_select_single::{
    self, PAGE_FILE, PageCharacterSelectSingle, PageLogin, Roster, RosterRow, RowDetails,
    enter_load_game_page,
};
use crate::intro::menu::{MenuHost, MenuNav};
use crate::intro::options;
use crate::intro::server_select::ConnectRequest;
use crate::intro::type_select::TypeSelect;
use crate::intro::{account_select, server_select};
use crate::keymap::KeyMap;
use crate::loading_screen::{LoadingCx, LoadingScreen, PresentLoading};
use crate::login::{self, LoginSettings};
use crate::neuronet::mission_message;
use crate::nn_preferences::PreferencesContext;
use crate::oracle::iclient::IClientLog;
use crate::oracle::{ClientHost, OracleRun};
use crate::receiver::{ClientLink, ClientReceiver};
use crate::remote::{
    CERTIFICATE_CHANGED, ClientEnd, JoinTarget, RemoteClientEnd, RemoteSession, RemoteWait,
    WAIT_LIMIT, WaitKind, WaitStep, refusal_ids,
};
use crate::session::{self, LocalServerRequest, Session, StartLocalServer};
use crate::space_state::{self, SpaceEntry};
use crate::timing::ClientTiming;
use game_sim::data::config::GameData;
use neuron_client::net::ConnectConfig;
use neuron_core::net::transport::DisconnectReason;

/// `IServerImpl::Startup`'s `g_pClientInterface->Startup(1, 0x36d9)`: the
/// players and the port `StartServer` gives.
const STARTUP: (u32, u32) = (1, 0x36d9);

/// The client's first frames that run at the x87's 24 bits (D1400).
const SINGLE_PRECISION_FRAMES: u32 = 2;

/// `Win3DFindByName`'s name of the preferences window.
const PREFERENCES_NAME: &[u8] = b"NN_Preferences";

/// The interface the client draws (the `Win3D` registry): the engine's UI
/// manager, or a plain [`Ui`] in tests.
pub trait Interface {
    /// The UI manager, when the interface has one.
    fn ui(&mut self) -> Option<&mut Ui>;
    /// `f` on the client's sound calls: without an engine, the calls of a
    /// client without sound ([`Silent`]).
    fn with_sound(&mut self, f: &mut dyn FnMut(&mut dyn SoundCalls)) {
        f(&mut Silent::default());
    }
    /// `f` on the UI manager and the client's sound calls together (a
    /// base's location change touches both).
    fn with_ui_and_sound(&mut self, f: &mut dyn FnMut(Option<&mut Ui>, &mut dyn SoundCalls)) {
        f(self.ui(), &mut Silent::default());
    }
    /// [`Interface::with_ui_and_sound`] with the engine's instance calls
    /// beside them (a base's rooms load their props); none without an
    /// engine.
    fn with_ui_sound_and_instances(&mut self, f: &mut UiSoundInstances<'_>) {
        self.with_ui_and_sound(&mut |ui, sound| f(ui, sound, None));
    }
    /// The perf options' sound applies on the client's sounds (D524):
    /// the `audio_*` masters (`SetClientAudio*Volume`), the sound level of
    /// detail (`SetClientSoundLod`) and the values the sound code reads.
    /// Nothing without an engine.
    fn apply_perf_sound(&mut self, _sound: &crate::perf_options::PerfSound) {}
    /// `GetGameOption(index)`: the reference's default without an engine.
    fn game_option(&self, index: u32) -> i32 {
        neuron_client::engine::options::GameOptions::default().get(index)
    }
    /// `GetKeyState(vk) < 0`: the key is down in the thread's key state;
    /// none without a window.
    fn key_down(&self, vk: u32) -> bool {
        let _ = vk;
        false
    }
    /// `f` on the engine's particle system and the client's sound sources
    /// (P5.6: the effects the space update starts and stops); without an
    /// engine, hosts that make none.
    fn with_fx(&mut self, f: &mut dyn FnMut(&mut dyn crate::fx_host::FxHost)) {
        f(&mut crate::fx_host::no_fx());
    }
    /// The `.ale` files the engine loaded since the last call, in order, for
    /// the oracle's records; none without an engine.
    fn take_effect_loads(&mut self) -> Vec<Vec<u8>> {
        Vec::new()
    }
    /// `f` on the engine's particle effects as the scene scripts' particle
    /// systems use them (`FSceneScriptPsys`); `None` without an engine.
    fn with_script_psys(
        &mut self,
        f: &mut dyn FnMut(Option<&mut dyn crate::base::script_psys::PsysEngine>),
    ) {
        f(None);
    }
    /// `f` on the engine's models of the space scene (P5.4c: the star
    /// sphere and the objects' models); nothing without an engine.
    fn with_scene(&mut self, f: &mut dyn FnMut(&mut dyn crate::space_scene::SceneModels)) {
        let _ = f;
    }
    /// `WarmUpEffectShapes`: the `[Data] effect_shapes` files loaded into
    /// the effects' shape database; the files that do not open. Nothing
    /// without an engine.
    fn warm_up_effect_shapes(&mut self, _files: &[Vec<u8>]) -> Vec<String> {
        Vec::new()
    }
    /// An effect shape's texture frame handle (`TexShapeGetGpuHandle` of
    /// `G_EffectShapeDB.Find(name)`); none without an engine.
    fn effect_shape_handle(&mut self, _name: &[u8], _frame: i32) -> Option<u32> {
        None
    }
    /// `SetClientAudioMode(mode)` on the client's sounds.
    fn set_client_audio_mode(&mut self, mode: i32) {
        self.with_sound(&mut |s| s.set_audio_mode(mode));
    }
    /// `TickClientSoundMixer(camera, dt)` at the state's place in its
    /// update, the listener taken from `camera` when there is one: whether
    /// the client's sounds were ticked (the engine's frame then leaves
    /// them, [`neuron_client::engine::FrameInput::sounds_ticked`]); nothing
    /// without an engine.
    fn tick_sound_mixer(
        &mut self,
        _dt: f32,
        _camera: Option<&neuron_client::audio::client::ListenerPose>,
    ) -> bool {
        false
    }
    /// `TickMaterialAnimationPlayback(dt)` at the state's place in its
    /// update (the intro menu's, the space and the base frames): the
    /// texture and material animations; the engine's frame leaves them
    /// ([`neuron_client::engine::FrameInput::materials_ticked_by_states`]).
    /// Nothing without an engine.
    fn tick_material_animations(&mut self, _dt: f32) {}
    /// The intro menu's logo (`IntroFocus +0x210`, `Image::Load`): the
    /// picture `name` under the data root's directory `dir` (the intro
    /// configuration's `TgaPath`); whether one is loaded. None without an
    /// engine.
    fn load_logo(&mut self, _dir: &[u8], _name: &[u8]) -> bool {
        false
    }
    /// `Image::Draw` of the logo in this frame's draw, between the room
    /// and the interface; nothing without a logo.
    fn draw_logo(&mut self) {}
    /// `Image::Release` of the logo.
    fn release_logo(&mut self) {}
    /// `f` on the UI manager beside the engine's loading frame for an
    /// interface held out of the engine (the intro menu's update, whose
    /// loading screen draws from inside it); without an engine the frame
    /// presents nothing. Nothing without a UI manager.
    fn with_ui_for_loading(&mut self, f: &mut dyn FnMut(&mut Ui, &mut PresentLoading<'_>)) {
        if let Some(ui) = self.ui() {
            f(ui, &mut |_, _| false);
        }
    }
    /// `LoadingScreenSetImage`'s load: the loading screen's picture `name`
    /// under the data root's directory `dir`; whether it loaded. None
    /// without an engine.
    fn load_loading_image(&mut self, _dir: &[u8], _name: &[u8]) -> bool {
        false
    }
    /// `LoadingScreenReleaseImage`'s release of the loading screen's
    /// picture.
    fn release_loading_image(&mut self) {}
    /// `InitializeEngine`'s startup picture: `frames` frames of the picture
    /// `name` under the data root's directory `dir`, when it loads; the
    /// frames presented. None without an engine.
    fn present_startup_picture(&mut self, _dir: &[u8], _name: &[u8], _frames: usize) -> usize {
        0
    }
    /// `LoadingScreen::Update`'s frame, begun, drawn and presented now,
    /// inside a load ([`neuron_client::engine::loading_frame`]). Nothing
    /// without an engine.
    /// Whether one was presented.
    fn present_loading_frame(
        &mut self,
        _frame: neuron_client::engine::loading_frame::LoadingFrame<'_>,
    ) -> bool {
        false
    }
    /// `f` on the UI manager beside the oracle mode's device (the
    /// renderer's screenshot, the window's posted keys); without an engine
    /// a device that has neither.
    fn with_oracle_device(
        &mut self,
        f: &mut dyn FnMut(Option<&mut Ui>, &mut dyn crate::oracle::OracleDevice),
    ) {
        f(self.ui(), &mut crate::oracle::NoDevice);
    }
}

/// The engine's [`crate::oracle::OracleDevice`]: its render device's
/// `PrintScreen` and, on Windows, the game window's posted keys.
struct EngineOracleDevice<'a, B: Backend + 'static> {
    screenshot: &'a mut dyn FnMut(
        &str,
    ) -> Result<
        Vec<u8>,
        neuron_client::render::ff::screenshot::ScreenshotError,
    >,
    /// The engine, with its interface taken out, for the effects host.
    engine: Option<&'a mut Engine<B>>,
}

impl<B: Backend + 'static> crate::oracle::OracleDevice for EngineOracleDevice<'_, B> {
    fn with_fx(&mut self, f: &mut dyn FnMut(&mut dyn crate::fx_host::FxHost)) {
        match self.engine.as_deref_mut() {
            Some(engine) => f(&mut crate::fx_host::EngineHosts(engine.effects_host())),
            None => f(&mut crate::fx_host::no_fx()),
        }
    }
    fn screenshot(&mut self, name: &str) -> Option<Vec<u8>> {
        (self.screenshot)(name).ok()
    }
    fn instance_pose(
        &mut self,
        instance: neuron_core::scene::InstanceId,
    ) -> Option<([f32; 3], [f32; 9])> {
        let scene = self.engine.as_deref()?.scene_handle();
        let p = scene.instance_position(Some(instance));
        let r = scene.instance_orientation(Some(instance)).m;
        Some((
            [p.x, p.y, p.z],
            [
                r[0][0], r[0][1], r[0][2], r[1][0], r[1][1], r[1][2], r[2][0], r[2][1], r[2][2],
            ],
        ))
    }
    #[cfg(windows)]
    fn post_key(&mut self, vk: u32, half: crate::oracle::KeyHalf) -> bool {
        neuron_client::platform::window::post_key(vk, half)
    }
    #[cfg(not(windows))]
    fn post_key(&mut self, _: u32, _: crate::oracle::KeyHalf) -> bool {
        false
    }
    #[cfg(windows)]
    fn set_software_cursor(&mut self, x: i32, y: i32) -> bool {
        neuron_client::platform::window::set_software_cursor(x, y)
    }
    #[cfg(windows)]
    fn software_cursor(&mut self) -> Option<(i32, i32)> {
        neuron_client::platform::window::software_cursor()
    }
}

impl Interface for Ui {
    fn ui(&mut self) -> Option<&mut Ui> {
        Some(self)
    }
}

impl<B: Backend + 'static> Interface for Engine<B> {
    fn ui(&mut self) -> Option<&mut Ui> {
        self.ui_mut()
    }
    fn with_sound(&mut self, f: &mut dyn FnMut(&mut dyn SoundCalls)) {
        self.with_client_sound(|sound, env| f(&mut SoundLayer { sound, env }));
    }
    fn with_ui_and_sound(&mut self, f: &mut dyn FnMut(Option<&mut Ui>, &mut dyn SoundCalls)) {
        self.with_ui_and_client_sound(|ui, sound, env| f(ui, &mut SoundLayer { sound, env }));
    }
    fn with_ui_sound_and_instances(&mut self, f: &mut UiSoundInstances<'_>) {
        self.with_ui_sound_and_instances(|ui, sound, env, mut instances| {
            f(ui, &mut SoundLayer { sound, env }, Some(&mut instances));
        });
    }
    fn apply_perf_sound(&mut self, perf: &crate::perf_options::PerfSound) {
        let options = self.sound_options_mut();
        if let Some(v) = perf.max_distance_scale {
            options.max_distance_scale = v;
        }
        if let Some(v) = perf.use_3d_sounds {
            options.use_3d_sounds = v;
        }
        if let Some(v) = perf.max_submitted_sounds {
            options.max_submitted_sounds = v;
        }
        self.with_client_sound(|sound, mut env| {
            for (which, volume) in (0u32..).zip(perf.volumes) {
                if let Some(v) = volume {
                    sound.set_category_volume(which, v);
                }
            }
            if let Some(lod) = perf.lod {
                sound.set_lod(&mut env, lod);
            }
        });
    }
    fn game_option(&self, index: u32) -> i32 {
        self.options.get(index)
    }
    #[cfg(windows)]
    fn key_down(&self, vk: u32) -> bool {
        neuron_client::platform::input::key_down(vk)
    }
    fn take_effect_loads(&mut self) -> Vec<Vec<u8>> {
        self.take_ale_loads()
    }
    fn with_fx(&mut self, f: &mut dyn FnMut(&mut dyn crate::fx_host::FxHost)) {
        let mut fx = crate::fx_host::EngineHosts(self.effects_host());
        f(&mut fx);
    }
    fn with_script_psys(
        &mut self,
        f: &mut dyn FnMut(Option<&mut dyn crate::base::script_psys::PsysEngine>),
    ) {
        f(Some(self));
    }
    fn with_scene(&mut self, f: &mut dyn FnMut(&mut dyn crate::space_scene::SceneModels)) {
        f(self);
    }
    fn warm_up_effect_shapes(&mut self, files: &[Vec<u8>]) -> Vec<String> {
        Engine::warm_up_effect_shapes(self, files)
    }
    fn effect_shape_handle(&mut self, name: &[u8], frame: i32) -> Option<u32> {
        Engine::effect_shape_handle(self, name, frame)
    }
    fn tick_sound_mixer(
        &mut self,
        dt: f32,
        camera: Option<&neuron_client::audio::client::ListenerPose>,
    ) -> bool {
        self.tick_client_sound_mixer(dt, camera);
        true
    }
    fn tick_material_animations(&mut self, dt: f32) {
        self.tick_material_animation_playback(dt);
    }
    fn load_logo(&mut self, dir: &[u8], name: &[u8]) -> bool {
        self.load_screen_image(dir, name)
    }
    /// With the reference build's widescreen support the menu's logo goes
    /// with the column to the left edge (`ImageSetWidescreenAlign(-1)`).
    fn draw_logo(&mut self) {
        self.draw_screen_image(neuron_client::engine::screen_image::ImageAlign::Left);
    }
    fn release_logo(&mut self) {
        self.release_screen_image();
    }
    fn with_ui_for_loading(&mut self, f: &mut dyn FnMut(&mut Ui, &mut PresentLoading<'_>)) {
        let _ = self.with_ui_taken(|ui, engine| {
            f(ui, &mut |ui, frame| {
                engine.present_loading_frame_in(Some(ui), frame).presented
            });
        });
    }
    fn load_loading_image(&mut self, dir: &[u8], name: &[u8]) -> bool {
        Engine::load_loading_image(self, dir, name)
    }
    fn release_loading_image(&mut self) {
        Engine::release_loading_image(self);
    }
    fn present_startup_picture(&mut self, dir: &[u8], name: &[u8], frames: usize) -> usize {
        Engine::present_startup_picture(self, dir, name, frames)
    }
    fn present_loading_frame(
        &mut self,
        frame: neuron_client::engine::loading_frame::LoadingFrame<'_>,
    ) -> bool {
        Engine::present_loading_frame(self, frame).presented
    }
    fn with_oracle_device(
        &mut self,
        f: &mut dyn FnMut(Option<&mut Ui>, &mut dyn crate::oracle::OracleDevice),
    ) {
        // The interface taken out for the call, so the device can lend the
        // effects host (which borrows the whole engine) beside it.
        let mut shot = self.screenshotter();
        let mut f = Some(f);
        let ran = self.with_ui_taken(|ui, engine| {
            if let Some(f) = f.take() {
                f(
                    Some(ui),
                    &mut EngineOracleDevice {
                        screenshot: &mut shot,
                        engine: Some(engine),
                    },
                );
            }
        });
        if ran.is_none()
            && let Some(f) = f.take()
        {
            f(
                None,
                &mut EngineOracleDevice::<B> {
                    screenshot: &mut shot,
                    engine: None,
                },
            );
        }
    }
}

/// What [`Interface::with_ui_sound_and_instances`] calls: the UI manager,
/// the sound calls and the instance calls.
pub type UiSoundInstances<'f> =
    dyn FnMut(Option<&mut Ui>, &mut dyn SoundCalls, Option<&mut dyn InstanceEngine>) + 'f;

/// `kGameOptInverseMouse`.
const OPT_INVERSE_MOUSE: u32 = 0x17;

/// A failed connect's or login's error box (`NnErrorRunModal`'s ids) and
/// whether a frame has opened it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PendingError {
    pub ids: u32,
    /// A text of the port in place of the ids'.
    pub text: Option<&'static str>,
    pub opened: bool,
    /// The box of a lost connection (0x737): its loop asks nothing of the
    /// server, and the frame it ends does the rest.
    pub lost: bool,
}

/// The rest of a failed `DestroyCharacter` on the multiplayer character page
/// (`page_character_select.cpp:836-848`), which the C++ runs in one call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DeleteFailed {
    /// The box 0x73b is up; the list is asked for once it is gone.
    Shown,
    /// The list is asked for again.
    Listing,
    /// The box 0x73c is up; the server page comes once it is gone.
    NoList,
}

/// How far the replacement of the player's own character has come: the old
/// one is deleted, then the new one created (D1315).
#[derive(Clone, Debug, PartialEq, Eq)]
enum Replacing {
    /// The delete is asked for; the character to create after it.
    Delete(CreateNewChar),
    /// The old one is gone and the new one asked for.
    Create,
    /// A box says what failed; [`PageCharacterCreate::created`]'s answer
    /// once it is gone.
    Told(i32),
}

/// `NnErrorRunModal`'s ids of a failed delete and of the list that does not
/// come after it.
const IDS_DELETE_FAILED: u32 = 0x73b;
const IDS_LIST_FAILED: u32 = 0x73c;

/// Everything of the client but its interface.
pub struct ClientCore<'a, C: Clock> {
    /// The client clock (`client_timing.cpp`), with the global time.
    pub clock: ClientTiming<C>,
    /// `G_Server`: the session, while the client has a server.
    pub session: Option<Box<dyn Session>>,
    /// The client's end of the session's transport and its receiver
    /// (`G_LoginMgr`'s and the event interface's state), beside the session.
    pub link: Option<ClientLink<ClientEnd>>,
    /// The oracle mode's run (decision O53 (2)).
    pub oracle: Option<OracleRun>,
    /// `G_KeyMap`.
    pub keymap: KeyMap,
    /// The HUD command dispatcher's registry, which the screens register
    /// with through the interface's services ([`EventServices`]).
    pub events: Rc<RefCell<HudEvents>>,
    /// The key map's held keys (`GHeldKeys`): a key down's live
    /// modifiers, which its key up borrows.
    pub held_keys: Vec<(u32, u32)>,
    /// The window during an entry's waits on a remote server (D1312).
    pub entry_wait: crate::entry_wait::EntryWait,
    /// The client's state the interface's services answer
    /// ([`ClientServices`]).
    pub services: Rc<RefCell<ClientServiceState>>,
    /// The location controller's maps and state (`menu_universe_base.cpp`,
    /// P5.9).
    pub location: LocationController,
    /// The location controller's host's own parts (the rooms' scene-script
    /// module, the reads' reports, `rand`).
    pub location_parts: crate::base::location_host::LocationParts,
    /// The comm's talking heads (`G_EngineCharacterCache`) and their
    /// animations.
    pub portraits: crate::hud::comm::PortraitBodies,
    /// The new character's pilot on the creation page.
    pilot_body: Option<neuron_client::engine::DeformableId>,
    /// The scene scripts' particle systems on the engine.
    pub script_psys: crate::base::script_psys::ScriptPsysRunner,
    /// The fade to black and the letterbox (`fade_to_black.cpp`,
    /// `space_letterbox.cpp`).
    pub cinema: crate::cinema::Cinema,
    /// The display modes the preferences window set
    /// (`SetRenderModeWithFallback(g_client.window, &Mode)`), in order, for
    /// the main loop to give the window and the engine.
    pub video_modes: Vec<crate::nn_preferences::DisplayMode>,
    /// `G_NnVoiceQueue`, the NeuroNet's voice queue.
    pub nn_voice: crate::nn_voice::NnVoice,
    /// `G_HudHazardWarning` and `G_bHudRadiationZoneWarning`, which the
    /// HUD camera's update runs after the visit scan.
    pub hud_hazard: crate::hud::hazard::HazardWarning,
    /// `G_PreloadSounds` and `G_PreloadVoices`: the system's preloads.
    pub system_preloads: crate::system_preloads::SystemPreloads,
    /// The voice messages asked for in the client's own passes (the HUD
    /// waypoint's "objective_reached"), for the queue's next step.
    pub nn_voice_requests: Vec<(u32, bool)>,
    /// `G_GameflowLocationBase`: the base the gameflow last entered
    /// (`SetGameflowLocationBase`, which leaving a base does not clear);
    /// the mission briefing makes it the player's base again.
    pub gameflow_location_base: u32,
    /// The ship view's model of the player's ship
    /// ([`ClientContext::load_ship_model`]).
    pub ship_model: Rc<crate::neuronet::ship_hardpoints::ShipModel>,
    /// The ship dealer's package requests not yet served, with the models
    /// loaded by hull archetype ([`ClientContext::serve_ship_packages`]).
    pub ship_packages: Vec<(NodeId, u32)>,
    /// The ship traders opened and not yet given their view's models
    /// ([`ClientContext::serve_ship_trader_views`]).
    pub ship_trader_views: Vec<NodeId>,
    pub ship_models:
        std::collections::BTreeMap<u32, Rc<crate::neuronet::ship_hardpoints::ShipModel>>,
    /// The loading screen.
    pub loading_screen: LoadingScreen,
    /// What the preferences window reads of the client (its key map is the
    /// client's, copied when the window opens).
    pub preferences: PreferencesContext,
    /// The per-user folder (`GetUserDataPath`), where the preferences
    /// window's `UserKeyMap.ini` and `PerfOptions.ini` are; `None` writes
    /// nothing.
    pub user_dir: Option<std::path::PathBuf>,
    /// The `[Display]` block `SavePerfOptions` writes: the mode the device
    /// took at start-up.
    pub perf_display: Option<crate::perf_options::PerfDisplay>,
    /// `GIntroModeRequest`.
    pub intro_mode_request: i32,
    /// `GIntroModeLatch`.
    pub intro_mode_latch: i32,
    /// `ClientQuitRequested()`.
    pub quit_requested: bool,
    /// `PostQuitMessage(0)` was called: the frame loop ends.
    pub quit_posted: bool,
    /// The state the oracle's script queued (`G_PendingClientStateId`).
    pub pending_state: Option<u32>,
    /// `TickClientFrame` calls so far (the oracle's frame number).
    pub frame: u32,
    /// The frame's time (`TickClientFrame`'s `DeltaSeconds`, which is
    /// `GetClientFrameTimeCapped()`, the oracle's fixed step included).
    pub frame_dt: f64,
    /// `GetClientMouseButtons` (bit n for button n held), as the frame's
    /// mouse update left it.
    pub mouse_buttons: u32,
    /// `!SinglePlayer()`.
    pub multiplayer: bool,
    /// `G_bNnScreenUp`.
    pub nn_screen_up: bool,
    /// Port only (PT9/PT45): the frames have skipped the server's tick with
    /// no pausing window in the tree since this was set, and the dump log
    /// has said so ([`ClientContext::note_unexplained_pause`]).
    pub unexplained_pause_logged: bool,
    /// Port only (PT9/PT45): the frames have run with the client timing's
    /// pause held since this was set, and the dump log has said so.
    pub timing_pause_logged: bool,
    /// The sound listener (`GetClientSoundListenerObject`, the active
    /// space camera) as the last space frame left it: its orientation's
    /// nine floats, then its position. The comm's voices pan by it.
    pub sound_listener: Option<[f32; 12]>,
    /// `GetSpaceScriptCameraLatch` as the last space frame left it: a
    /// scene's camera has the view, and no voice of the comm pans.
    pub script_camera: bool,
    /// `SetClientMouseCursorDrawFlag(1)` was called.
    pub cursor_drawn: bool,
    /// The oracle's count of the HUD elements' renders
    /// (`HudElementListRender`) since its last `hudgate` record.
    pub oracle_hud_renders: u32,
    /// The story star's data model (`nn_story_star.cpp`'s lists).
    pub story_star: crate::story_star_model::StoryStar,
    /// The server whose game data the services' name table came from.
    pub fmt_names_server: Option<u64>,
    /// The open scan notice's scanner and good (`G_NnMissionMessageScanner`,
    /// `G_NnMissionMessageGood`); `None` without a scan notice.
    pub scan_notice: Option<u32>,
    pub scan_notice_good: u32,
    /// `GUiSoundTable`: the UI sound slots' archetypes (D1306).
    pub ui_sound_table: crate::ui_sounds::UiSoundTable,
    /// The options screen moved a performance option's applied value
    /// since the space state last applied its options
    /// ([`apply_space_perf`]).
    pub space_perf_due: bool,
    /// The state's update asked for no frame this time: the intro menu
    /// entered a state (`MenuStateDriverUpdate`'s early return before
    /// `BeginClientRenderFrame`), so nothing is drawn or presented.
    pub skip_frame_draw: bool,
    /// A failed connect's or login's error box (`NnErrorRunModal(ids, true,
    /// nullptr)`), whose modal frames run in place of the client's frame
    /// until it closes; then the connection is shut down
    /// ([`ClientContext::modal_frame`]).
    pub pending_error: Option<PendingError>,
    /// The state's update ran the client's sound tick this frame
    /// (`TickClientSoundMixer` in `MenuStateDriverUpdate`): the engine's
    /// frame after it leaves the sounds ([`Interface::tick_sound_mixer`]).
    pub sounds_ticked: bool,
    /// `SetHudIniPath`: the `HUD` file of `[Data]`, which `run` sets at
    /// start-up; the space entry loads the HUD from it.
    pub hud_ini: Option<crate::hud::HudIni>,
    /// The data path (`[OutpostFrontier] data path`) the client's
    /// `GetFileSysPath` names its data files under, for the warnings.
    pub data_path: Vec<u8>,
    /// `GetIntroConfigState()`: what `LoadClientIniData`'s `intro` key read
    /// (`intro.ini`), which `run` sets at start-up; the start-up values
    /// when the file did not open, as with the shipped relative data path.
    pub intro_config: crate::intro::config::IntroConfigState,
    /// The menu asked to leave the intro base (`LeaveIntroBase`), which
    /// the intro's update does with the interface after the menu's driver.
    intro_base_leave: bool,
    /// `G_GateTunnels` and `[Data] gate_tunnels`, which `run` sets at
    /// start-up; the space entry loads the tunnels from it.
    pub gate_tunnels: crate::environment::gate_tunnel::GateTunnels,
    /// `G_SpaceColor`: the last system file's `space_color` (0, 0, 0x40
    /// until one sets it), kept from one space entry to the next (D1436).
    pub space_color: [u8; 3],
    /// `G_StarSphereBackground`'s layer names: the last `[Background]`
    /// section's (none until one is read), kept in the same way (PT248).
    pub star_layers: crate::star_system::Background,
    /// `SpaceApp::PlayerPreference` of the one controller the C++ keeps for
    /// the process: 0 the cockpit's camera, 1 the chase camera, the
    /// player's last choice.
    pub camera_preference: i32,
    /// The client's asteroid fields and nebula clouds of the system, and
    /// the `Asteroids` and `Nebula` options' details; the space entry
    /// makes them.
    pub entry_fields: crate::environment::entry::EntryFields,
    /// `G_NnMainButton`.
    pub nn_main_button: Option<NodeId>,
    /// What the bar's panels read as `OnScaleFinished` makes them, kept
    /// current each frame (D1260: the parts the client cannot fill yet).
    pub panel_inputs: Rc<RefCell<crate::neuronet::PanelInputs>>,
    /// The client's copies the panels' inputs are filled from (the
    /// infocard map, the docked base's market view and system object).
    pub panel_sources: crate::neuronet::panel_sources::PanelSources,
    /// `G_KnowledgeMap`: `NnSystemInit` reads it, `NnSystemShutdown`
    /// frees it.
    pub knowledge_map: Option<crate::neuronet::knowledge_map::KnowledgeMap>,
    /// `G_NnArrivalText`.
    pub nn_arrival_text: Option<NodeId>,
    /// The perf options' sound values last handed to the interface
    /// ([`Interface::apply_perf_sound`]).
    pub perf_sound: Option<crate::perf_options::PerfSound>,
    /// The ship companions' camera blocks (`[Data] ships`), read once, at
    /// the first space entry with a server's data.
    ship_cameras: Option<crate::space_camera_third::ShipCameraTable>,
    /// The weapons' data (`[Data] effects` and `[Data] equipment`), read
    /// once, at the first space entry with a server's data.
    weapon_data: Option<crate::weapons_fx::WeaponData>,
    /// The oracle's `fire` command, for the space state's next update.
    pub oracle_fire: Option<crate::weapons_fx::FireAim>,
    /// The oracle's `rock` command (PT94), served before the fire.
    pub oracle_rock: Option<u32>,
    /// The HUD's fire commands (`hud::apply_commands`), for the space
    /// state's `after_interface`, before the server's tick (D1287).
    pub hud_fires: Vec<crate::hud::fire::FireRequest>,
    /// The status panel's auto-level and auto-avoidance toggles
    /// (`G_StatusAutoLevel`, `G_StatusAutoAvoidance`).
    pub status_toggles: crate::hud::status::StatusToggles,
    /// The status panel's last mouse-flight states
    /// (`G_StatusLastMouseFlightUnlocked`,
    /// `G_StatusLastMouseFlightHoldReached`): process statics in the
    /// reference, so they outlive a HUD. Read back from the panel after
    /// each interface update and handed to every new one.
    pub status_latches: crate::hud::status::StatusLatches,
    /// `WarmUpEffectShapes` ran (the first space entry, D1413).
    pub effect_shapes_warm: bool,
    /// `Win3DFindByName("NN_Preferences") != nullptr` as the last interface
    /// update left it (the state machine asks without the interface).
    preferences_window: bool,
    /// The intro's column, which the frame's interface update reads the
    /// precision into.
    menu_column: Option<NodeId>,
    /// The Load Game page (`G_PageCharacterSelectSingle`), once made.
    load_game_page: Option<NodeId>,
    /// The server page (`G_PageServerSelect`), once made, and the server
    /// list it shows (`G_LoginMgr`'s); without a list the menu has no
    /// server page.
    server_page: Option<NodeId>,
    pub servers: Option<Rc<RefCell<dyn crate::intro::server_select::ServerList>>>,
    /// The account page (`G_PageAccountSelect`), once made, and the
    /// multiplayer account.
    account_page: Option<NodeId>,
    /// The game data of the last in-process server, which a remote
    /// server's client world runs over (the reference's client has its own
    /// data from its start on).
    game_data: Option<(Arc<GameData>, PathBuf)>,
    /// A session and a link that lead to no server, over [`Self::game_data`]:
    /// what the intro's scene runs on while multiplayer has no connection,
    /// and what a base is left over after the connection was lost (the
    /// reference needs none for either).
    between_servers: Option<(Box<dyn Session>, ClientLink<ClientEnd>)>,
    /// `GServerSelectActive`: the menu shows the server page.
    server_select_active: bool,
    /// `G_LoginMgr`'s current server, once the client connects to one.
    current_server: Option<(EntryId, JoinTarget)>,
    /// The connect or login the client waits for, and the answer of the
    /// last one until the menu takes it.
    remote_wait: Option<RemoteWait>,
    remote_answer: Option<bool>,
    /// The multiplayer character page (`G_PageCharacterSelect`), once made,
    /// the version of the message of the day it shows, the answer of its
    /// last request and where the rest of a failed delete stands.
    character_page: Option<NodeId>,
    motd_shown: u32,
    character_answer: Option<(WaitKind, i32)>,
    delete_failed: Option<DeleteFailed>,
    /// The character creation page (`G_PageCharacterCreate`), once made, and
    /// whether the server refused the name before the list was asked for
    /// again.
    create_page: Option<NodeId>,
    create_refused: bool,
    /// The replacement under way on the creation page.
    replacing: Option<Replacing>,
    /// The character whose selection the server is asked to verify.
    remote_selection: Option<game_sim::protocol::to_client::CharacterRecord>,
    pub account: Option<Rc<RefCell<dyn account_select::AccountStore>>>,
    /// The Options page (`G_PageOptions`), once made.
    options_page: Option<NodeId>,
    /// The menu asked for the loading screen; the interface sees it after
    /// the menu's driver.
    /// The server's identity: a new number for every server started.
    server_count: u64,
    /// The thread's CRT state: every generator of the client draws from it,
    /// and in single player the in-process server's world too (D1421).
    rand_state: neuron_core::rng::SharedCrtState,
    /// The IClient log between two servers.
    iclient_log: Option<IClientLog>,
    /// `G_WeaponGroups`' current group between two connections: the
    /// reference has one object for the program's run, whose groups the
    /// server fills anew but whose current group nothing resets.
    weapon_group: i32,
    /// The interface's string tables, for each new receiver
    /// ([`ClientReceiver::catalogs`]).
    text_catalogs: Option<Rc<neuron_core::catalog::TextCatalogs>>,
    /// The chat's state, shared with the receivers and the chat's windows.
    pub chat: crate::chat::state::ChatHandle,
    /// The character last chosen on a server (`PageCharacterSelect::
    /// CurrentCharacter`): another one starts a new chat.
    chat_character: Option<Vec<u8>>,
    /// The ship of the player the open trade is with (`TargetObjectId`).
    trade_partner: Option<u32>,
    /// The dropped links' receivers' counts of the messages no handler
    /// takes and of the slots' unported effects, by name, for the oracle's
    /// `unported.jsonl`.
    unported_kept: (
        std::collections::BTreeMap<&'static str, u32>,
        std::collections::BTreeMap<&'static str, u32>,
    ),
    start_server: StartLocalServer<'a>,
    request: LocalServerRequest,
    pub(crate) now: Box<dyn FnMut() -> f64 + 'a>,
}

/// The client's state (record 0009 point 1): the interface and the rest.
pub struct ClientContext<'a, I, C: Clock> {
    /// The interface.
    pub interface: I,
    /// The rest.
    pub core: ClientCore<'a, C>,
}

impl<'a, I: Interface, C: Clock> ClientContext<'a, I, C> {
    /// The performance options the start-up loaded (`PerfOptions.ini`):
    /// the preferences' copy, and the one the interface's services answer
    /// `FindPerfOption` from (the tooltip's and the rollover's switches).
    pub fn set_perf_options(&mut self, perf: crate::perf_options::PerfOptions) {
        self.core.services.borrow_mut().perf = Some(perf.clone());
        self.core.preferences.perf = perf;
    }

    /// The context before `EnterClientState`: no server yet, the
    /// interface's services wrapped so that the screens' event
    /// registrations reach [`ClientCore::events`]; `start_server`
    /// starts the in-process server with `request` when the intro connects,
    /// and `now` is the clock the login's waits read, in seconds.
    pub fn new(
        mut interface: I,
        clock: ClientTiming<C>,
        oracle: Option<OracleRun>,
        start_server: StartLocalServer<'a>,
        request: LocalServerRequest,
        now: Box<dyn FnMut() -> f64 + 'a>,
    ) -> Self {
        // The registry starts with the static constructors' handlers (the
        // Win3D input handler and the main command handler).
        let events = Rc::new(RefCell::new(HudEvents::with_static_handlers()));
        let services = Rc::new(RefCell::new(ClientServiceState::default()));
        let rand_state = neuron_core::rng::SharedCrtState::default();
        interface.with_sound(&mut |s| s.link_rand(&rand_state));
        let mut location_parts = crate::base::location_host::LocationParts::default();
        location_parts.rand.link(&rand_state);
        let panel_inputs = Rc::new(RefCell::new(crate::neuronet::PanelInputs {
            rand: rand_state.clone(),
            ..Default::default()
        }));
        let text_catalogs = interface.ui().and_then(|ui| ui.catalogs.clone());
        // `ChatInit`'s state.
        let chat = Rc::new(RefCell::new(crate::chat::state::Chat::new(
            text_catalogs.as_deref(),
        )));
        if let Some(ui) = interface.ui() {
            crate::chat::group_control::bind(ui, &chat);
        }
        // Its command handler (`FChatCommandHandler`).
        events.borrow_mut().chat = Rc::clone(&chat);
        if let Some(ui) = interface.ui() {
            let given = std::mem::replace(
                &mut ui.services,
                Box::new(neuron_client::ui::services::NoServices),
            );
            let inner = Box::new(ClientServices {
                inner: given,
                state: Rc::clone(&services),
            });
            ui.services = Box::new(EventServices {
                inner,
                events: Rc::clone(&events),
            });
        }
        Self {
            interface,
            core: ClientCore {
                clock,
                session: None,
                link: None,
                oracle,
                keymap: KeyMap::new(),
                events,
                held_keys: Vec::new(),
                entry_wait: crate::entry_wait::EntryWait::default(),
                services,
                location: LocationController::new(),
                location_parts,
                portraits: crate::hud::comm::PortraitBodies::default(),
                pilot_body: None,
                script_psys: crate::base::script_psys::ScriptPsysRunner::default(),
                cinema: crate::cinema::Cinema::default(),
                video_modes: Vec::new(),
                nn_voice: crate::nn_voice::NnVoice::default(),
                hud_hazard: crate::hud::hazard::HazardWarning::default(),
                system_preloads: crate::system_preloads::SystemPreloads::default(),
                nn_voice_requests: Vec::new(),
                ship_model: Rc::default(),
                ship_packages: Vec::new(),
                ship_trader_views: Vec::new(),
                ship_models: std::collections::BTreeMap::new(),
                gameflow_location_base: 0,
                loading_screen: LoadingScreen::default(),
                preferences: PreferencesContext::default(),
                user_dir: None,
                perf_display: None,
                intro_mode_request: 0,
                intro_mode_latch: 0,
                quit_requested: false,
                quit_posted: false,
                pending_state: None,
                frame: 0,
                frame_dt: 0.0,
                mouse_buttons: 0,
                multiplayer: false,
                nn_screen_up: false,
                unexplained_pause_logged: false,
                timing_pause_logged: false,
                sound_listener: None,
                script_camera: false,
                cursor_drawn: false,
                oracle_hud_renders: 0,
                story_star: crate::story_star_model::StoryStar::default(),
                fmt_names_server: None,
                scan_notice: None,
                scan_notice_good: 0,
                ui_sound_table: crate::ui_sounds::UiSoundTable::default(),
                space_perf_due: false,
                skip_frame_draw: false,
                pending_error: None,
                sounds_ticked: false,
                hud_ini: None,
                data_path: b".\\data".to_vec(),
                intro_config: crate::intro::config::IntroConfigState::default(),
                intro_base_leave: false,
                gate_tunnels: crate::environment::gate_tunnel::GateTunnels::default(),
                space_color: space_state::SPACE_COLOR,
                star_layers: crate::star_system::Background::default(),
                camera_preference: 1,
                entry_fields: crate::environment::entry::EntryFields::default(),
                nn_main_button: None,
                panel_inputs,
                panel_sources: crate::neuronet::panel_sources::PanelSources::default(),
                knowledge_map: None,
                nn_arrival_text: None,
                perf_sound: None,
                ship_cameras: None,
                weapon_data: None,
                oracle_fire: None,
                oracle_rock: None,
                hud_fires: Vec::new(),
                status_toggles: crate::hud::status::StatusToggles::default(),
                status_latches: crate::hud::status::StatusLatches::default(),
                effect_shapes_warm: false,
                preferences_window: false,
                menu_column: None,
                load_game_page: None,
                server_page: None,
                server_select_active: false,
                servers: None,
                account_page: None,
                game_data: None,
                between_servers: None,
                current_server: None,
                remote_wait: None,
                remote_answer: None,
                character_page: None,
                motd_shown: 0,
                character_answer: None,
                delete_failed: None,
                create_page: None,
                create_refused: false,
                replacing: None,
                remote_selection: None,
                account: None,
                options_page: None,
                server_count: 0,
                rand_state,
                iclient_log: None,
                weapon_group: 0,
                text_catalogs,
                chat,
                chat_character: None,
                trade_partner: None,
                unported_kept: (
                    std::collections::BTreeMap::new(),
                    std::collections::BTreeMap::new(),
                ),
                start_server,
                request,
                now,
            },
        }
    }
}

impl<C: Clock> ClientCore<'_, C> {
    /// `srand` and the draws the start-up made before the client's state:
    /// `rand`'s state becomes the thread's.
    pub fn set_thread_rand(&mut self, mut rand: neuron_core::rng::CrtRand) {
        rand.join(&self.rand_state);
    }

    /// A receiver whose game objects draw from the thread's CRT state.
    fn new_receiver(&self) -> ClientReceiver {
        let mut receiver = ClientReceiver::new(false);
        receiver.objects.rand.link(&self.rand_state);
        receiver.player.weapon_groups.current = self.weapon_group;
        receiver
    }

    /// The client's own world beside a remote server, drawing from the
    /// thread's CRT state as the client's Common.dll does.
    fn remote_session(&self, data: Arc<GameData>, root: &std::path::Path) -> Box<dyn Session> {
        let mut session = RemoteSession::new(data, root);
        session.world().rng().link(&self.rand_state);
        Box::new(session)
    }

    /// `ChatShowMsgWin(false)` of the menu's multiplayer pages.
    fn hide_chat_window(&mut self) {
        if self.multiplayer {
            self.chat.borrow_mut().show_window(false);
        }
    }

    /// Before the interface's update, what the chat reads of the client:
    /// the clock, the connection, the systems' names and (as `MsgWin::
    /// Update` does) the affiliation the player lost and got; then the
    /// calls its windows wait for.
    fn sync_chat(&mut self, ui: &mut Ui) {
        {
            let mut chat = self.chat.borrow_mut();
            chat.now_ms = neuron_core::num::trunc_to_i32(ui.services.elapsed_time() * 1000.0);
            chat.connection = self
                .link
                .as_ref()
                .map_or(0, |link| link.receiver.login.connection_id);
        }
        if self.multiplayer
            && crate::chat::window::find(ui).is_some()
            && let (Some(link), Some(session)) = (self.link.as_ref(), self.session.as_deref_mut())
        {
            let vibe = link.receiver.player_vibe();
            let connection = link.receiver.login.connection_id;
            let world = session.world();
            if self.chat.borrow().systems.is_empty() {
                self.chat.borrow_mut().systems = world
                    .data()
                    .universe
                    .systems
                    .iter()
                    .map(|(&id, s)| (id, s.strid_name.cast_unsigned()))
                    .collect();
            }
            let changed = std::mem::take(&mut world.vibes().0.changed_affiliations);
            if let Some(&lost) = changed.get(&connection) {
                let now = world.vibes().0.affiliation(vibe, false).1;
                let catalogs = self.text_catalogs.as_deref();
                let name = |group: u32| {
                    (group != u32::MAX).then(|| {
                        let ids = world.data().reputation.get_name(group);
                        crate::neuronet::arrival_text::ids_text(catalogs, ids, 0x80)
                    })
                };
                self.chat
                    .borrow_mut()
                    .affiliation_changed(name(lost).as_deref(), name(now).as_deref());
            }
        }
        crate::chat::window::sync(ui, &self.chat);
    }

    /// What the chat's windows submitted, to the server
    /// (`IChatServer::SubmitChat`).
    fn send_chat(&mut self) {
        let messages = std::mem::take(&mut self.chat.borrow_mut().outbox);
        let Some(link) = self.link.as_mut() else {
            return;
        };
        for message in messages {
            link.send(ToServer::Common(message));
        }
    }

    /// The bar's panel maker over [`Self::panel_inputs`], once
    /// `NnSystemInit` made the bar, and `NnSystemInit`'s
    /// `KnowledgeMapCreate` and `InfocardMapCreate` (the two maps read
    /// through the session's data).
    fn install_panel_maker(&mut self, ui: &mut Ui) {
        crate::neuronet::main_button::set_panel_maker(
            ui,
            self.nn_main_button,
            Box::new(crate::neuronet::SharedPanelMaker(
                Rc::clone(&self.panel_inputs),
                Rc::clone(&self.chat),
            )),
        );
        let world = self.session.as_deref().map(|s| s.world_ref());
        let source = world.and_then(|w| w.data_source());
        // `KnowledgeMapCreate`: unless it exists; empty without the file.
        if self.knowledge_map.is_none() {
            use crate::neuronet::knowledge_map::{KNOWLEDGE_MAP_INI, KnowledgeMap};
            let text = source.and_then(|s| s.read(KNOWLEDGE_MAP_INI));
            self.knowledge_map = Some(match (text, world) {
                (Some(text), Some(world)) => KnowledgeMap::load(&text, &world.data().reputation),
                _ => KnowledgeMap::default(),
            });
        }
        self.panel_sources.load_infocard_map(source);
    }

    /// The windows' reveals since the last time
    /// ([`crate::client_services::ClientServiceState::reveals`]), in
    /// order: each key's lines marked in the player's visit map through
    /// the KnowledgeMap (`KnowledgeMapReveal`; nothing without one) and
    /// each change sent to the server (`SetPlayerVisitFlagsbaseline`'s
    /// notice).
    pub(crate) fn apply_knowledge_reveals(&mut self) {
        let reveals = std::mem::take(&mut self.services.borrow_mut().reveals);
        let (Some(map), Some(link)) = (self.knowledge_map.as_ref(), self.link.as_mut()) else {
            return;
        };
        let mut notices = Vec::new();
        for key in reveals {
            map.mark_known(key, &mut link.receiver.player.visited, &mut notices);
        }
        for data in notices {
            link.send(ToServer::Common(
                game_sim::protocol::CommonMessage::SetVisitedState(
                    game_sim::protocol::common::SetVisitedState { data },
                ),
            ));
        }
    }

    /// Before the bar's frame and the commands that reach it: the gates its
    /// `OnEvent` and `Draw` read (`G_bNnScreenUp`, the location's
    /// transition, docked), and the panels' inputs from the client's state
    /// ([`crate::neuronet::panel_sources`]): the player's system (the
    /// base's when docked), the base with its market and system object, the
    /// player's money, ship, visit map and mission log, the game data's
    /// tables, and single player. The rest is D1260's.
    /// The dealers' queued purchases (`NN_Inventory::BuyFromDealer`): with
    /// the good in stock at the current base, the count capped by the
    /// stock (an unsigned compare), the market's stock lowered and the
    /// server asked to sell it (`ClientMarketRequestBuy`), the good added
    /// where the purchase says and its package price paid
    /// (`ReqPlayerSpendCashbaseline`), the ammunition package bought
    /// ([`crate::neuronet::inventory::buy_messages`]); then weapon group 0
    /// and the voice line the purchase asks for.
    fn apply_dealer_buys(&mut self) {
        let buys = std::mem::take(&mut self.services.borrow_mut().dealer_buys);
        let base = self.location.current_base;
        for buy in buys {
            let Some(market) = self.location.market_mut(base) else {
                continue;
            };
            let messages = crate::neuronet::inventory::buy_messages(market, base, &buy);
            if messages.is_empty() {
                continue;
            }
            if let Some(link) = self.link.as_mut() {
                for message in messages {
                    link.send(ToServer::Client(message));
                }
                // A gun on its hardpoint needing no ammunition joins weapon
                // group 0, and the groups are sent.
                if buy.weapon_group
                    && let crate::neuronet::inventory::BuyPlacement::Hardpoint(name) =
                        &buy.placement
                    && let Some(text) = link.receiver.player.weapon_groups.add_hardpoint(0, name)
                {
                    link.send(ToServer::Common(
                        game_sim::protocol::CommonMessage::SetWeaponGroup(
                            game_sim::protocol::common::SetWeaponGroup { data: text },
                        ),
                    ));
                }
            }
            // The equipment dealer's voice line (`NnVoiceEnqueue(id, 0)`).
            if let Some(voice) = buy.voice {
                self.nn_voice_requests.push((voice, false));
            }
        }
        // The sales, in order: the market and the server's calls, then the
        // item's count out of the player's list
        // (`RemovePlayerEquipbaseline`).
        let sells = std::mem::take(&mut self.services.borrow_mut().dealer_sells);
        for sell in sells {
            let Some(market) = self.location.market_mut(base) else {
                continue;
            };
            let messages = crate::neuronet::inventory::sell_messages(market, base, &sell);
            if messages.is_empty() {
                continue;
            }
            if let Some(link) = self.link.as_mut() {
                for message in messages {
                    link.send(ToServer::Client(message));
                }
                let _ = link
                    .receiver
                    .player
                    .remove_equipment(sell.item_id, sell.count);
            }
        }
    }

    /// The inventory's equip changes since the last update, in order: the
    /// weapon group's change (sent), the items each sent through the
    /// server (`ReqModifyItem`) and changed in the player's list
    /// (`ModifyPlayerEquipbaseline`), the list's moved items changed in
    /// place and the list sent whole (`ReqEquipment`), and the voice line.
    /// The reference changes the window's own copy of the list and leaves
    /// the player's to the server's answer (D1148).
    fn apply_equip_changes(&mut self) {
        use game_sim::protocol::to_server::{ReqEquipment, ReqModifyItem};
        let changes = std::mem::take(&mut self.services.borrow_mut().equip_changes);
        let data = self.session.as_deref().map(|s| s.world_ref().data());
        let combinable = |arch: u32| data.is_some_and(|d| d.goods.arch_is_combinable(arch));
        for change in changes {
            if let Some(link) = self.link.as_mut() {
                let groups = &mut link.receiver.player.weapon_groups;
                let text = match &change.weapon_group {
                    Some(crate::neuronet::inventory::GroupChange::Add(name)) => {
                        groups.add_hardpoint(0, name)
                    }
                    Some(crate::neuronet::inventory::GroupChange::Remove(name)) => {
                        Some(groups.remove_hardpoint(name))
                    }
                    None => None,
                };
                if let Some(text) = text {
                    link.send(ToServer::Common(
                        game_sim::protocol::CommonMessage::SetWeaponGroup(
                            game_sim::protocol::common::SetWeaponGroup { data: text },
                        ),
                    ));
                }
                let record_hardpoint = |h: &Option<Vec<u8>>| {
                    h.as_ref().map_or_else(Vec::new, |n| {
                        let mut v = n.clone();
                        v.push(0);
                        v
                    })
                };
                for item in &change.modify {
                    let player = &mut link.receiver.player;
                    let Some(record) = player.equipment.iter().find(|r| r.id == item.id).cloned()
                    else {
                        continue;
                    };
                    let hardpoint = record_hardpoint(&item.hardpoint);
                    link.send(ToServer::Client(
                        game_sim::protocol::ClientMessage::ReqModifyItem(ReqModifyItem {
                            equip_id: u32::from(item.id),
                            count: record.count,
                            health: record.health,
                            mounted: u8::from(item.equipped),
                            hardpoint: if hardpoint.is_empty() {
                                b"BAY\0".to_vec()
                            } else {
                                hardpoint.clone()
                            },
                        }),
                    ));
                    let _ = link.receiver.player.modify_equipment(
                        item.id,
                        &hardpoint,
                        record.count,
                        record.health,
                        u8::from(item.equipped),
                        &combinable,
                    );
                }
                if !change.loadout.is_empty() {
                    let mut records = link.receiver.player.equipment.clone();
                    for item in &change.loadout {
                        if let Some(record) = records.iter_mut().find(|r| r.id == item.id) {
                            record.hardpoint = record_hardpoint(&item.hardpoint);
                            record.equipped = u8::from(item.equipped);
                        }
                    }
                    crate::receiver::player_equipment::in_order(&mut records, &change.order);
                    link.send(ToServer::Client(
                        game_sim::protocol::ClientMessage::ReqEquipment(ReqEquipment {
                            records: crate::receiver::player_equipment::request_records(&records),
                        }),
                    ));
                    // `GfShip->SetEquipment(&Ship.Loadout)` and
                    // `RebuildModel()`.
                    link.receiver.player.tell_gf_ship(
                        crate::receiver::player_equipment::GfShipCall::Rebuild {
                            ship: None,
                            equipment: Some(records.clone()),
                        },
                    );
                    link.receiver.player.sync_equipment(records);
                }
                if !change.gf_ship.is_empty() {
                    let player = &mut link.receiver.player;
                    let equipment = change
                        .gf_ship
                        .iter()
                        .filter_map(|id| player.equipment.iter().find(|r| r.id == *id).cloned())
                        .collect();
                    player.tell_gf_ship(crate::receiver::player_equipment::GfShipCall::Rebuild {
                        ship: None,
                        equipment: Some(equipment),
                    });
                }
            }
            if let Some(voice) = change.voice {
                self.nn_voice_requests.push((voice, false));
            }
        }
    }

    /// `GetPlayerStarSystemIdbaseline`: the player's base's system while
    /// the player has a base (`SetPlayerBaseIdbaseline`, which the mission
    /// briefing's `SetPlayerBase` also reaches), else the character's
    /// system; 0 without a link.
    fn player_star_system(&self) -> u32 {
        let Some(link) = self.link.as_ref() else {
            return 0;
        };
        let base = link
            .receiver
            .login
            .selected
            .as_ref()
            .map_or(0, |r| r.base_id);
        if base & 0x3fff_ffff == 0 {
            return space_state::player_system(link);
        }
        self.session
            .as_deref()
            .and_then(|s| s.world_ref().data().universe.bases.get(&base))
            .map_or(0, |b| b.system)
    }

    fn sync_bar(&mut self, ui: &mut Ui) {
        let docked = self.location.current_base != 0;
        crate::neuronet::main_button::set_gates(
            ui,
            self.nn_main_button,
            crate::neuronet::main_button::BarGates {
                nn_screen_up: self.nn_screen_up,
                in_transition: self.location.in_transition,
                docked,
                navmap_requested: self.panel_sources.navmap_request.is_some(),
            },
        );
        let base_id = self.location.current_base;
        // The client archetype companions (the nav map's solar shapes),
        // read with the weapons' data the first time a session has them.
        let cli = self.session.is_some().then(|| self.weapon_data().cli);
        let world = self.session.as_deref().map(|s| s.world_ref());
        let space_system = self.player_star_system();
        // In space, the player's ship's pose (`GetPlayerObjRW`).
        let player_pose = if docked {
            None
        } else {
            self.link.as_ref().zip(world).and_then(|(link, world)| {
                let (_, object) = link
                    .receiver
                    .objects
                    .find(link.receiver.player.character_id, 1)?;
                crate::objects::ObjectView::pose(world, object).map(|p| (p.position, p.orientation))
            })
        };
        let player_position = player_pose.map(|(position, _)| position);
        let player_base = self.player_base_id();
        // The navigation map's route records as
        // `BestPathWaypointResolvePosition` answers them.
        let route_positions: Vec<Option<(neuron_core::math::Vector, u32)>> =
            match (self.link.as_mut(), world) {
                (Some(link), Some(world)) => {
                    let player = &mut link.receiver.player;
                    let places = crate::best_path::WorldPlaces {
                        world,
                        objects: &link.receiver.objects,
                        system: space_system,
                    };
                    player.best_paths.first().map_or_else(Vec::new, |route| {
                        route
                            .waypoints
                            .iter()
                            .map(|wp| {
                                crate::best_path::resolve_position(
                                    wp,
                                    &mut player.base_resolver,
                                    &places,
                                )
                            })
                            .collect()
                    })
                }
                _ => Vec::new(),
            };
        let frame = crate::neuronet::panel_sources::PanelFrame {
            data: world.map(|w| w.data()),
            source: world.and_then(|w| w.data_source()),
            cli: cli.as_deref(),
            server: self.server_count,
            player: self.link.as_ref().map(|l| &l.receiver.player),
            story_star: Some(&self.story_star),
            base_id,
            base_loads: self.location.base_loads(),
            market: self.location.market(base_id),
            space_system,
            player_position,
            ship_model: Some(&self.ship_model),
            single_player: !self.multiplayer,
            vibes: world.map(game_sim::object::World::vibe_store),
            player_vibe: self
                .link
                .as_ref()
                .and_then(|l| l.receiver.login.char_select.as_ref())
                .map_or(-1, |c| c.rep_instance.cast_signed()),
            player_base,
            player_pose,
            route_positions: &route_positions,
        };
        self.panel_sources
            .fill(&frame, &mut self.panel_inputs.borrow_mut());
        // `NnShipResaleValue(player ship, true)`: the player's ship's
        // trade-in at the docked base.
        let trade_in = (|| {
            let link = self.link.as_ref()?;
            let data = self.session.as_deref()?.world_ref().data();
            let market = self.location.market(base_id)?;
            let good = data
                .goods
                .find_by_ship_arch(link.receiver.player.ship_arch)?;
            let selected = link.receiver.login.selected.as_ref()?;
            let groups: Vec<f32> = selected.collision_groups.iter().map(|g| g.health).collect();
            Some(crate::neuronet::inventory::ship_resale_value(
                crate::base::market::price(market, good.id),
                selected.hull_status,
                &groups,
            ))
        })()
        .filter(|_| {
            base_id != 0
                && self
                    .link
                    .as_ref()
                    .is_some_and(|l| l.receiver.player.ship_arch != 0)
        })
        .unwrap_or(0);
        self.panel_inputs.borrow_mut().inventory.ship_trade_in = trade_in;
        // The player's ship's destroyed collision groups, made again when
        // the ship or its groups change.
        if let (Some(link), Some(session)) = (self.link.as_ref(), self.session.as_deref()) {
            let player = &link.receiver.player;
            let key = (player.ship_arch, player.collision_generation);
            let mut inputs = self.panel_inputs.borrow_mut();
            if inputs.inventory.ship_damage_key != key {
                let groups = link
                    .receiver
                    .login
                    .selected
                    .as_ref()
                    .map_or(&[][..], |r| &r.collision_groups);
                inputs.inventory.ship_damage = Rc::new(crate::ship_damage::ShipDamage::of(
                    session.world_ref().data(),
                    player.ship_arch,
                    groups,
                ));
                inputs.inventory.ship_damage_key = key;
            }
        }
        // In space, the ship's target for the information window's text
        // (`G_NnHelpPendingTargetId`): the target panel's view of it, lost
        // without its client object.
        self.panel_inputs.borrow_mut().help.target = if docked {
            None
        } else {
            crate::hud::target::player_target(ui)
                .flatten()
                .map(|view| (!view.lost).then(|| view.info.clone()))
        };
        // The open inventory and dealer read the client's state each frame,
        // as the reference's read its globals (a purchase's money and hold).
        crate::neuronet::inventory::refresh_input(ui, &self.panel_inputs.borrow().inventory);
        // So does the ship dealer, the rank level the server answers with.
        let rank_level = self.panel_inputs.borrow().inventory.rank_level;
        crate::neuronet::ship_trader::refresh_rank(ui, rank_level);
        // And the player information, the groups the player has met.
        crate::neuronet::player_info::refresh_visits(
            ui,
            &self.panel_inputs.borrow().player_info.visit_flags,
        );
        // The repair window reads the player's state each frame.
        let repair = match (self.link.as_ref(), self.session.as_deref()) {
            (Some(link), Some(session)) => {
                let player = &link.receiver.player;
                let selected = link.receiver.login.selected.as_ref();
                crate::neuronet::repair::repair_input(
                    session.world_ref().data(),
                    self.location.market(base_id),
                    base_id,
                    player.ship_arch,
                    player.credits,
                    selected.map_or(0.0, |r| r.hull_status),
                    selected.map_or(&[][..], |r| &r.collision_groups),
                    &player.equipment,
                    (player.equip_generation, player.collision_generation),
                )
            }
            _ => crate::neuronet::repair::RepairInput {
                docked,
                ..crate::neuronet::repair::RepairInput::default()
            },
        };
        crate::neuronet::repair::refresh_input(ui, &repair);
        self.panel_inputs.borrow_mut().repair = repair;
        // In space, the ship's target's id for the map's blink.
        self.panel_inputs.borrow_mut().navmap.target_id = if docked {
            0
        } else {
            crate::hud::target::player_target(ui)
                .flatten()
                .map_or(0, |view| view.id)
        };
        crate::neuronet::navmap::refresh_input(ui, &self.panel_inputs.borrow().navmap);
        // The open mission log reads the history and the best path as its
        // text is rebuilt.
        crate::neuronet::story_star::refresh_input(ui, &self.panel_inputs.borrow().story_star);
    }

    /// The current room's camera (`FRoomRuntime::Camera`), when a room's
    /// runtime is loaded.
    #[must_use]
    pub fn room_camera(&self) -> Option<neuron_client::engine::camera::ViewCamera> {
        self.location_parts
            .runtimes
            .get(&self.location.current_room)
            .map(|r| r.camera)
    }

    /// The frame's x87 precision is 24 bits: the client's frames 1 and 2
    /// (D1400).
    #[must_use]
    pub fn single_precision(&self) -> bool {
        (1..=SINGLE_PRECISION_FRAMES).contains(&self.frame)
    }

    /// The IClient log's lines so far (`iclient.jsonl`).
    #[must_use]
    pub fn iclient_lines(&self) -> Vec<String> {
        self.link
            .as_ref()
            .and_then(|l| l.receiver.log.as_ref())
            .or(self.iclient_log.as_ref())
            .map(|log| log.lines().to_vec())
            .unwrap_or_default()
    }

    /// The IClient log's lines so far, taken (`OracleRun::spill`).
    pub fn take_iclient_lines(&mut self) -> Vec<String> {
        self.link
            .as_mut()
            .and_then(|l| l.receiver.log.as_mut())
            .or(self.iclient_log.as_mut())
            .map(crate::oracle::iclient::IClientLog::take_lines)
            .unwrap_or_default()
    }

    /// The bytes of the IClient log's lines, held until the run writes
    /// `iclient.jsonl` at its end (the `mem` record's `held`, P6.6).
    #[must_use]
    pub fn iclient_held_bytes(&self) -> u64 {
        let bytes: usize = self
            .link
            .as_ref()
            .and_then(|l| l.receiver.log.as_ref())
            .or(self.iclient_log.as_ref())
            .map_or(0, |log| log.lines().iter().map(String::len).sum());
        u64::try_from(bytes).unwrap_or(u64::MAX)
    }

    /// The oracle's `unported.jsonl` (port only, no C++ counterpart): one
    /// line per message no receiver handler takes (`kind` "message") and per
    /// slot effect left unported (`kind` "effect"), with the run's count,
    /// over every link of the run, in name order.
    #[must_use]
    pub fn unported_lines(&self) -> Vec<String> {
        let mut messages = self.unported_kept.0.clone();
        let mut effects = self.unported_kept.1.clone();
        if let Some(l) = self.link.as_ref() {
            for (name, n) in &l.receiver.unported {
                *messages.entry(name).or_default() += n;
            }
            for (name, n) in &l.receiver.unported_effects {
                *effects.entry(name).or_default() += n;
            }
        }
        let mut lines = Vec::new();
        for (kind, map) in [("message", &messages), ("effect", &effects)] {
            for (name, n) in map {
                let mut j = crate::oracle::json::OracleJson::new();
                j.str("rec", "unported")
                    .str("kind", kind)
                    .str("name", name)
                    .uint("count", *n);
                lines.push(j.finish());
            }
        }
        lines
    }

    /// `PreConnectReset` where the link stays, as the character page is
    /// entered: nothing of the last character is left for the next one.
    /// Another server has a new receiver.
    fn pre_connect_reset(&mut self, ui: &mut Ui) {
        if let Some(link) = self.link.as_mut() {
            let player = &mut link.receiver.player;
            player.ship_arch = 0;
            let _ = player.waypoints.reset();
            player.clear_connect_lists();
        }
        let mut host = ClientStoryHost {
            ui: Some(ui),
            world: None,
            single: !self.multiplayer,
            sends: Vec::new(),
        };
        self.story_star.reset(&mut host);
        self.story_star.set_rank_up(0);
    }

    /// `ShutdownServerConnection`: unless an intro mode is requested, the
    /// server shut down (its `Shutdown` calls the client's) and dropped.
    /// The login manager's `Logout` asks the server to drop the connection,
    /// which the dropped session does.
    pub fn shutdown_server_connection(&mut self) {
        if self.intro_mode_request != 0 {
            // `TeardownConnectLists`: the link stays, the lists do not.
            if let Some(link) = self.link.as_mut() {
                link.receiver.player.clear_connect_lists();
            }
            return;
        }
        // `ChatResetForDisconnect`.
        if self.multiplayer {
            self.chat.borrow_mut().reset();
        }
        // `TeardownConnectLists`: no level is left to tell of.
        self.story_star.set_rank_up(0);
        if let Some(mut link) = self.link.take() {
            link.receiver.shutdown();
            self.iclient_log = link.receiver.log.take();
            self.weapon_group = link.receiver.player.weapon_groups.current;
            for (name, n) in &link.receiver.unported {
                *self.unported_kept.0.entry(name).or_default() += n;
            }
            for (name, n) in &link.receiver.unported_effects {
                *self.unported_kept.1.entry(name).or_default() += n;
            }
        }
        // `G_Server->Shutdown()`: the server's own shutdown, whose
        // controllers' teardown draws from the shared `rand`.
        if let Some(mut session) = self.session.take() {
            session.shutdown();
        }
    }

    /// `ConnectToServer` in single player: `StartServer` (the connection
    /// shut down, the in-process server started, whose start-up calls the
    /// client's `Startup`), then `CLoginMgr::Connect(true)`; the connection
    /// shut down again when either fails, after the failed connect's error
    /// box ([`login::connect_error_ids`], [`Self::fail_with_box`]).
    fn connect_to_server(&mut self) -> bool {
        self.shutdown_server_connection();
        self.multiplayer = false;
        let Some((mut session, client)) = (self.start_server)(&self.request) else {
            self.shutdown_server_connection();
            return false;
        };
        self.server_count += 1;
        let mut receiver = self.new_receiver();
        receiver.catalogs.clone_from(&self.text_catalogs);
        receiver.chat = Rc::clone(&self.chat);
        // `InitGameflowData`'s `BuildClientLocationMaps` (gameflow.cpp:504
        // `GF::PreInit`, gameflow.cpp:670), which the reference runs once at
        // start-up over the shared game data. The client's data is the
        // in-process server's, so the port builds the maps here, into the new
        // receiver's mirrors (D1702).
        let data = session.world().data_arc();
        // The new game data's slider: the reference's is the process's.
        self.apply_rtc_slider(&data);
        self.between_servers = None;
        self.game_data = session
            .world()
            .data_host()
            .map(|host| (Arc::clone(&data), host.cwd().to_path_buf()));
        self.location
            .build_maps(&data.bases, &data.goods, &mut receiver.location);
        receiver.log = self.iclient_log.take().or_else(|| {
            self.oracle.as_ref().map(|_| {
                let mut log = IClientLog::new();
                log.set_frame(self.frame);
                log
            })
        });
        receiver.startup(STARTUP.0, STARTUP.1);
        // One CRT state per thread in the reference: the server's `srand`
        // and its start-up's draws are the client's too (D1421).
        session.world().rng().join(&self.rand_state);
        self.session = Some(session);
        let link = self.link.insert(ClientLink::new(client.into(), receiver));
        let result = login::connect(link, self.session.as_deref_mut(), &mut *self.now);
        if result == 1 {
            return true;
        }
        let dropped = link.receiver.login.server_disconnected;
        self.fail_with_box(login::connect_error_ids(result, dropped));
        false
    }

    /// `RtcSlider::set_slider`, the `rtc_performance` option's apply (not
    /// before the option was applied): the process's one slider, which the
    /// rooms' props, scenes, fog and character detail read, here on the
    /// session's game data.
    fn apply_rtc_slider(&self, game: &game_sim::data::config::GameData) {
        if let Some(value) = self.preferences.perf.applied(b"rtc_performance")
            && value.to_bits() != (-1.0f32).to_bits()
        {
            game.rtc_slider.slider.set(value);
        }
    }

    /// [`Self::between_servers`] put in the place of the session and the link
    /// multiplayer does not have; false when it has them.
    fn enter_between_servers(&mut self) -> bool {
        if !self.multiplayer || self.session.is_some() || self.link.is_some() {
            return false;
        }
        let made = self.between_servers.take().or_else(|| {
            let (data, root) = self.game_data.clone()?;
            let mut receiver = self.new_receiver();
            receiver.single_player = false;
            receiver.catalogs.clone_from(&self.text_catalogs);
            receiver.chat = Rc::clone(&self.chat);
            self.location
                .build_maps(&data.bases, &data.goods, &mut receiver.location);
            let (end, _) = neuron_core::net::transport::loopback();
            let mut link = ClientLink::new(ClientEnd::Local(end), receiver);
            link.dropped = Some(DisconnectReason::Closed);
            let session = self.remote_session(data, &root);
            Some((session, link))
        });
        let Some((session, link)) = made else {
            return false;
        };
        (self.session, self.link) = (Some(session), Some(link));
        true
    }

    /// The end of [`Self::enter_between_servers`].
    fn leave_between_servers(&mut self) {
        if let (Some(session), Some(link)) = (self.session.take(), self.link.take()) {
            self.between_servers = Some((session, link));
        }
    }

    /// `ConnectToServer` in multiplayer up to `CLoginMgr::Connect`'s wait:
    /// the connection shut down, the client's own world made and the
    /// network connection begun with the account's login name for the
    /// server (D1314) and its `password`. False without data, an account or a started client.
    fn begin_connect(&mut self, server: EntryId, password: &str) -> bool {
        self.shutdown_server_connection();
        self.multiplayer = true;
        let target = self
            .servers
            .as_ref()
            .and_then(|s| s.borrow().target(server));
        let (Some(target), Some((data, root)), Some(name)) =
            (target, self.game_data.clone(), self.account.as_ref())
        else {
            return false;
        };
        let mut config = ConnectConfig::new(
            vec![target.address],
            game_sim::protocol::GAME_BUILD,
            name.borrow().login_name(),
            password,
            target.trust,
        );
        // The client's own wait ends the attempt, or the player.
        config.timing.handshake_timeout = WAIT_LIMIT;
        let client = match RemoteClientEnd::connect(config) {
            Ok(client) => client,
            Err(e) => {
                neuron_core::diag::dump(
                    neuron_core::diag::DumpFlags::ERROR,
                    &format!("*** ERROR: the network client did not start: {e}\n"),
                );
                return false;
            }
        };
        self.server_count += 1;
        let mut receiver = self.new_receiver();
        receiver.single_player = false;
        receiver.catalogs.clone_from(&self.text_catalogs);
        receiver.chat = Rc::clone(&self.chat);
        self.location
            .build_maps(&data.bases, &data.goods, &mut receiver.location);
        receiver.log = self.iclient_log.take();
        receiver.startup(STARTUP.0, STARTUP.1);
        self.session = Some(self.remote_session(data, &root));
        let end = ClientEnd::Remote(Box::new(client));
        self.link = Some(ClientLink::new(end, receiver));
        self.current_server = Some((server, target));
        true
    }

    /// `CLoginMgr::Login` in multiplayer up to its wait: the login name is
    /// the one of the connection ([`Self::login_name`]), with the create
    /// flag and no password (state 2).
    fn begin_login(&mut self) -> bool {
        let name = self.login_name();
        let (Some(link), Some(name)) = (self.link.as_mut(), name) else {
            return false;
        };
        login::send_login(link, &LoginSettings::remote(&name), true)
    }

    /// The account's name on the connected server (`GetServerSignature`;
    /// D1314).
    fn login_name(&self) -> Option<String> {
        let ClientEnd::Remote(end) = &self.link.as_ref()?.transport else {
            return None;
        };
        let certificate = end.server_fingerprint()?;
        let account = self.account.as_ref()?.borrow();
        Some(account.login_name().for_server(certificate))
    }

    /// The wait has the result `result` (`WaitForServerResponse`'s): what
    /// `ConnectToServer` and `LoginToServer` do next. A failure shows its
    /// box, which the menu waits for with the answer, and ends the
    /// connection.
    fn finish_wait(&mut self, kind: WaitKind, result: i32) {
        if matches!(
            kind,
            WaitKind::Characters | WaitKind::Delete | WaitKind::Create
        ) {
            self.character_answer = Some((kind, result));
            return;
        }
        if kind == WaitKind::Select {
            let world = self.session.as_deref().map(|s| s.world_ref());
            let selected = self.remote_selection.take().filter(|_| result == 1);
            self.remote_answer = Some(selected.is_some());
            if let (Some(record), Some(link)) = (selected, self.link.as_mut()) {
                login::apply_selected_character(link, world, &record);
            }
            return;
        }
        let Some(link) = self.link.as_ref() else {
            self.remote_answer = Some(false);
            return;
        };
        let login = &link.receiver.login;
        let ok = result == 1 && (kind == WaitKind::Connect || login.login_status == 3);
        self.remote_answer = Some(ok);
        if !ok {
            let dropped = login.server_disconnected && result == 0;
            let ids = match kind {
                WaitKind::Connect => {
                    refusal_ids(link.dropped).or_else(|| login::connect_error_ids(result, dropped))
                }
                _ => login::login_error_ids(0, login.login_status, dropped),
            };
            if link.dropped == Some(DisconnectReason::CertificateChanged) {
                self.pending_error = Some(PendingError {
                    ids: 0,
                    text: Some(CERTIFICATE_CHANGED),
                    opened: false,
                    lost: false,
                });
            } else {
                self.fail_with_box(ids);
            }
            return;
        }
        let (Some((server, target)), Some(list)) =
            (self.current_server.as_ref(), self.servers.as_ref())
        else {
            return;
        };
        // `ChatResetForConnect` after the login.
        if kind == WaitKind::Login {
            self.chat.borrow_mut().reset();
        }
        match kind {
            WaitKind::Connect => {
                if let ClientEnd::Remote(end) = &link.transport
                    && let Some(certificate) = end.server_fingerprint()
                {
                    list.borrow_mut().joined(*server, certificate);
                }
            }
            // `SaveLogin`.
            _ => {
                if let Some(name) = self.login_name() {
                    let time = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map_or(0, |d| u32::try_from(d.as_secs()).unwrap_or(u32::MAX));
                    list.borrow_mut().logged_in(target.server_id, &name, time);
                }
            }
        }
    }

    /// The failure's end (`NnErrorRunModal(ids, true, nullptr)`, then
    /// `ShutdownServerConnection`): with a box, the box is opened by the
    /// next frame and the connection shut down once it has closed; without
    /// one, the connection is shut down now.
    fn fail_with_box(&mut self, ids: Option<u32>) {
        match ids {
            Some(ids) => {
                self.pending_error = Some(PendingError {
                    ids,
                    text: None,
                    opened: false,
                    lost: false,
                });
            }
            None => self.shutdown_server_connection(),
        }
    }

    /// `LoginToServer` in single player: nothing without a server; the
    /// connection shut down when it fails, after the login's error box
    /// ([`login::login_error_ids`]). The difficulty it asks
    /// of the server (`ReqDifficultyScale`) is the applied
    /// `DIFFICULTY_SCALE` (`GetPerfOptionSlot(6)`, 0 before it was ever
    /// applied); the C++'s `+G`, which asks 0, has no port.
    fn login_to_server(&mut self) -> bool {
        let difficulty = self.preferences.perf.difficulty_slot();
        let Some(link) = self.link.as_mut() else {
            return false;
        };
        if self.session.is_none() {
            return false;
        }
        let settings = LoginSettings::single_player(difficulty);
        let result =
            login::login_to_server(link, self.session.as_deref_mut(), &settings, &mut *self.now);
        if result == 1 {
            return true;
        }
        let ids = login::login_error_ids(
            result,
            link.receiver.login.login_status,
            link.receiver.login.server_disconnected,
        );
        self.fail_with_box(ids);
        false
    }

    /// `G_LoginMgr.RequestCharacterInfo()`: 0 without a server.
    fn character_info(&mut self) -> i32 {
        match self.link.as_mut() {
            Some(link) => {
                login::request_character_info(link, self.session.as_deref_mut(), &mut *self.now)
            }
            None => 0,
        }
    }

    /// `CLoginMgr::Reset`'s flags.
    fn reset_login(&mut self) {
        if let Some(link) = self.link.as_mut() {
            link.receiver.login.login_response = false;
            link.receiver.login.character_info_arrived = false;
        }
    }

    /// `MenuNavStartSinglePlayer`: single player, the connection and the
    /// login, the login manager reset, then the character list; the chat's
    /// window goes. (The new game's factions, `ReloadFactions`, are read from
    /// the game's data where a character is made, [`Self::new_character`].)
    fn start_single_player(&mut self, nav: &mut MenuNav) -> bool {
        nav.flag_22d = false;
        self.restart_single()
    }

    /// `RequestCharacterInfo` in multiplayer.
    fn ask_characters(&mut self, ui: &mut Ui) {
        if let Some(link) = self.link.as_mut() {
            login::send_request_characters(link);
            self.begin_wait(ui, WaitKind::Characters);
        }
    }

    /// `G_CharacterCreateSelection` as the character page's New sets it:
    /// the first faction's first base, package and pilot, with the texts
    /// the creation page shows.
    fn new_character(&self, ui: &Ui) -> NewCharacter {
        let Some(data) = self.session.as_deref().map(|s| s.world_ref().data()) else {
            return NewCharacter::default();
        };
        let Some(faction) = data.new_char.factions.values().next() else {
            return NewCharacter {
                taken: self.character_names(),
                ..NewCharacter::default()
            };
        };
        let first = |ids: &std::collections::BTreeSet<u32>| ids.first().copied().unwrap_or(0);
        let text = |ids: i32| {
            crate::neuronet::arrival_text::ids_text(
                ui.catalogs.as_deref(),
                ids.cast_unsigned(),
                0x1000,
            )
        };
        let (base, package) = (first(&faction.bases), first(&faction.packages));
        let pilot = first(&faction.pilots);
        let look = data.new_char.pilots.get(&pilot);
        NewCharacter {
            faction: faction.nickname,
            base,
            package,
            pilot,
            look: look.map(|p| crate::intro::pilot_preview::PilotLook {
                body: p.body.clone(),
                anims: p.body_anims.clone(),
            }),
            base_name: data
                .universe
                .bases
                .get(&base)
                .map(|b| text(b.strid_name))
                .unwrap_or_default(),
            start: data
                .new_char
                .packages
                .get(&package)
                .map(|p| StartingPackage {
                    money: p.money,
                    ship_name: data
                        .archetypes
                        .ships
                        .get(&neuron_core::id::create_id(&p.ship))
                        .map(|s| text(s.eq_obj.root.ids_name))
                        .unwrap_or_default(),
                    description_ids: p.strid_desc.cast_unsigned(),
                }),
            taken: self.character_names(),
        }
    }

    /// The names of the player's characters on the server.
    fn character_names(&self) -> Vec<Vec<u16>> {
        let login = self.link.as_ref().map(|l| &l.receiver.login);
        login
            .and_then(|l| l.characters.as_ref())
            .map(|c| c.records.iter().map(|r| r.name.clone()).collect())
            .unwrap_or_default()
    }

    /// The id of the listed character the server keeps under `name`.
    fn own_character(&self, name: &[u16]) -> Option<Vec<u8>> {
        let login = &self.link.as_ref()?.receiver.login;
        let records = &login.characters.as_ref()?.records;
        let record = records
            .iter()
            .find(|r| char_create::same_character(&r.name, name))?;
        Some(record.character_id.clone())
    }

    /// The delete that makes room for a new character has the answer
    /// `result`: with the old one off the list the new one is asked for.
    /// Otherwise nothing is created, and the player is told as the
    /// character page tells it (0x73b) and goes back there; a cancelled
    /// wait leaves for the server page as any other's does. The answer for
    /// the page, if it has one already.
    fn old_character_deleted(&mut self, ui: &mut Ui, result: i32) -> Option<i32> {
        let Some(Replacing::Delete(new)) = self.replacing.take() else {
            return Some(result);
        };
        if result == 2 || self.connection_lost() {
            return Some(result);
        }
        if result == 1 && self.own_character(&new.name).is_none() {
            login::send_create_character(self.link.as_mut()?, new);
            self.replacing = Some(Replacing::Create);
            self.begin_wait(ui, WaitKind::Create);
        } else {
            crate::neuronet::error::run_modal(ui, IDS_DELETE_FAILED);
            self.replacing = Some(Replacing::Told(1));
        }
        None
    }

    /// The new character's answer. After a delete a missing one is not
    /// passed over in silence, as `Confirm` does: the old character is
    /// gone, so the box 0x73c comes before the server page.
    fn replacement_answered(&mut self, ui: &mut Ui, answer: i32) -> Option<i32> {
        let replaced = self.replacing.take() == Some(Replacing::Create);
        if !replaced || matches!(answer, 1 | 2 | 4) || self.connection_lost() {
            return Some(answer);
        }
        crate::neuronet::error::run_modal(ui, IDS_LIST_FAILED);
        self.replacing = Some(Replacing::Told(answer));
        None
    }

    /// The server is gone, which its own box (0x737) tells the player.
    fn connection_lost(&self) -> bool {
        self.link
            .as_ref()
            .is_none_or(|l| l.dropped.is_some() || l.receiver.login.server_disconnected)
    }

    /// The characters as the multiplayer page's table shows them.
    fn character_rows(&self, ui: &Ui) -> Vec<CharacterRow> {
        let records = self
            .link
            .as_ref()
            .and_then(|l| l.receiver.login.characters.as_ref())
            .map(|c| c.records.as_slice())
            .unwrap_or_default();
        self.roster(ui, 1)
            .rows
            .into_iter()
            .zip(records)
            .map(|(row, record)| CharacterRow {
                id: record.character_id.clone(),
                name: record.name.clone(),
                rank: record.rank,
                money: record.money.cast_signed(),
                ship: row.details.ship_name.unwrap_or_default(),
                system: row.details.location_name.unwrap_or_default(),
            })
            .collect()
    }

    /// The interface blocked and the wait for the server's answer begun.
    fn begin_wait(&mut self, ui: &mut Ui, kind: WaitKind) {
        crate::neuronet::network_operation::open_blocking(ui);
        self.remote_wait = Some(RemoteWait::new(kind, (self.now)()));
    }

    /// [`Self::start_single_player`] without the menu's flag.
    fn restart_single(&mut self) -> bool {
        self.multiplayer = false;
        self.chat.borrow_mut().destroy_window();
        if !self.connect_to_server() || !self.login_to_server() {
            return false;
        }
        self.reset_login();
        self.character_info() != 0
    }

    /// What the preferences window reads of the client
    /// ([`PreferencesContext`]): the client's copy with the key map, single
    /// player and the user folder's `UserKeyMap.ini`.
    pub(crate) fn preferences_context(&self) -> PreferencesContext {
        let mut context = self.preferences.clone();
        context.keymap = self.keymap.clone();
        context.single_player = !self.multiplayer;
        context.user_keymap = self
            .user_dir
            .as_ref()
            .and_then(|dir| std::fs::read(dir.join(crate::keymap::USER_KEY_MAP_FILE)).ok());
        context
    }

    /// The in-game preferences window after the interface's update (the
    /// main menu's own is the Options page's): its edits taken
    /// (`preferences_changed`), `G_bNnScreenUp` as it set it, and, once
    /// closed (which resumed the game), its last edits taken and the window
    /// deleted (`Destroy`, `delete this`).
    fn serve_in_game_preferences(&mut self, ui: &mut Ui) {
        let Some(id) = ui.find_by_name(PREFERENCES_NAME) else {
            return;
        };
        let mut closed = false;
        ui.with_widget(id, (), |w, _| {
            let Some(window) = w
                .as_any_mut()
                .downcast_mut::<crate::nn_preferences::NnPreferences>()
            else {
                return;
            };
            if !window.state.in_game {
                return;
            }
            self.preferences_changed(&mut window.state);
            self.nn_screen_up = window.state.screen_up;
            closed = window.state.closed;
        });
        if closed {
            ui.reparent(id, None);
            ui.delete_tree(id);
        }
    }

    /// `ResetGameflowRoomLetterbox`: the letterbox forgets its camera
    /// (`ForgetLetterboxCamera`), so its next update (`UpdateRoomLetterbox`
    /// on the room's camera, before the frame is drawn) sets the camera's
    /// viewport between the bars over the current surface.
    pub(crate) fn reset_room_letterbox(&mut self) {
        self.cinema.letterbox.last_camera = None;
    }

    /// The roster the Load Game page shows: the character list
    /// ([`roster_rows`]) with the status `RequestCharacterInfo` answered.
    fn roster(&self, ui: &Ui, status: i32) -> Roster {
        Roster {
            status,
            rows: roster_rows(
                self.link.as_ref(),
                self.session.as_deref().map(|s| s.world_ref().data()),
                ui,
            ),
        }
    }

    /// The reputation instances' names handed to the services the formats
    /// ask (`UiServices::rep_instance_name`), the names the formats rebuilt
    /// since the last time first stored in the vibe store (`Vibe::SetName`,
    /// D1303). No table without a session.
    pub(crate) fn sync_rep_names(&mut self) {
        let writes = std::mem::take(&mut self.services.borrow_mut().rep_name_writes);
        let fmt_names = self.services.borrow().fmt_names.clone();
        let table = self.session.as_deref_mut().map(|s| {
            let catalogs = self.text_catalogs.as_deref();
            let names = |tag, id| fmt_names.as_deref().and_then(|t| t.name_ids(tag, id));
            let (vibes, _) = s.world().vibes();
            for id in writes {
                if let Some((name1, name2, display)) = vibes.name(id)
                    && display.is_empty()
                {
                    let store = std::cell::RefCell::new(&mut *vibes);
                    let rebuilt = crate::neuronet::news::fmt_sprintf_in(
                        catalogs,
                        &names,
                        &|r| {
                            crate::neuronet::news::rep_instance_name_in(&store, catalogs, &names, r)
                        },
                        &name2,
                        0x18,
                    );
                    store
                        .borrow_mut()
                        .set_name(id, &name1, &name2, Some(&rebuilt));
                }
            }
            let store = std::cell::RefCell::new(vibes);
            let table = crate::client_services::RepNameTable::from_vibes(&store, &|name2| {
                crate::neuronet::news::fmt_sprintf_in(
                    catalogs,
                    &names,
                    &|r| crate::neuronet::news::rep_instance_name_in(&store, catalogs, &names, r),
                    name2,
                    0x18,
                )
            });
            Rc::new(table)
        });
        self.services.borrow_mut().rep_names = table;
    }

    /// What the pause menu's `Create` reads (`NN_Pause`'s rows): single
    /// player, docked (`GetClientLocationCurrentBase() != 0`) and
    /// `G_GfScriptManager.CanSkipAll()` over the base's script manager.
    pub(crate) fn pause_input(&self) -> crate::neuronet::pause::PauseInput {
        crate::neuronet::pause::PauseInput {
            single_player: !self.multiplayer,
            docked: self.location.current_base != 0,
            can_skip_scripts: self.location_parts.sequences.can_skip_all(),
        }
    }

    /// `ShouldSkipLocalServerTick` handed to the services the windows ask
    /// ([`ClientServiceState::skip_local_server_tick`]).
    pub(crate) fn sync_server_tick_pause(&mut self) {
        let skip = self.clock.skip_local_server_tick(!self.multiplayer);
        let paused = self.clock.server_tick_paused();
        let mut state = self.services.borrow_mut();
        state.skip_local_server_tick = skip;
        state.server_tick_paused = paused;
    }

    /// The Load Game page's call into the client after the interface
    /// update its `Update` ran in: whether it started the loading screen
    /// (`LoadingScreenSetClear(1)`, `LoadingScreenStart`), whose start the
    /// caller then runs with its frame. (Delete Game's is a request,
    /// [`ClientRequest::FinishDelete`].)
    fn serve_load_game_page(&mut self, ui: &mut Ui) -> bool {
        let single = self
            .load_game_page
            .and_then(|page| ui.widget_mut::<PageCharacterSelectSingle>(page))
            .is_some_and(|p| std::mem::take(&mut p.loading_screen_started));
        let multi = self
            .character_page
            .and_then(|page| ui.widget_mut::<PageCharacterSelect>(page))
            .is_some_and(|p| std::mem::take(&mut p.loading_screen_started));
        single || multi
    }

    /// The windows' requests a step of the client's own queued (the base's
    /// step: the navigation bar's `HudPostCommand`), served through
    /// [`RequestParts::serve`] as the step returns: a posted command goes
    /// through the HUD's registry (decision O70).
    pub(crate) fn serve_step_requests(&mut self, ui: &mut Ui) {
        let mut parts = self.request_parts();
        ui.drain_requests(&mut |ui, request| parts.serve(ui, None, request));
    }

    /// The parts of the client the windows' requests reach, borrowed apart
    /// from the rest (decision O70 (3)).
    pub(crate) fn request_parts(&mut self) -> RequestParts<'_> {
        RequestParts {
            link: &mut self.link,
            knowledge_map: self.knowledge_map.as_ref(),
            session: &mut self.session,
            now: &mut *self.now,
            nn_screen_up: &mut self.nn_screen_up,
            cursor_drawn: &mut self.cursor_drawn,
            clock: &mut self.clock,
            multiplayer: self.multiplayer,
            scan_notice: &mut self.scan_notice,
            scan_notice_good: self.scan_notice_good,
            story_star: &mut self.story_star,
            nn_main_button: self.nn_main_button,
            nn_arrival_text: self.nn_arrival_text,
            space: None,
            hud_fires: &mut self.hud_fires,
            status_toggles: &mut self.status_toggles,
            services: &self.services,
            events: &self.events,
            location: (self.location.current_base, self.location.current_room),
            nn_voice_requests: &mut self.nn_voice_requests,
            rand: &mut self.location_parts.rand,
            ship_packages: &mut self.ship_packages,
            ship_trader_views: &mut self.ship_trader_views,
            panel_inputs: &self.panel_inputs,
            panel_sources: &mut self.panel_sources,
        }
    }
}

/// A window's call on the client (decision O70): pushed with
/// [`Ui::request`] where the reference's window makes the call, served by
/// [`RequestParts::serve`] when the call that ran the window returns (the
/// input router's dispatch, the oracle's line, a top-level window's
/// update). The rows the channel serves add their requests here.
#[derive(Clone, Debug, PartialEq)]
pub enum ClientRequest {
    /// `NN_LoadSave`'s save (`IServer::SaveGame(id, name, connection)`,
    /// an empty id for a new save), then its `RefreshSaveList`.
    LoadSaveSave {
        character_id: Vec<u8>,
        description: Vec<u16>,
    },
    /// `NN_LoadSave`'s delete (`G_LoginMgr.DestroyCharacter(id)`), then
    /// its `RefreshSaveList`.
    LoadSaveDelete(Vec<u8>),
    /// The forced mission log's `LoadAutosave` (single player): the
    /// character list asked for, the first autosave queued to load
    /// (`QueueLoadGameCharacter(id, true)`, no fade); without one the
    /// load window in its mission-log mode (`OpenNnLoadSave(3)`).
    LoadAutosave,
    /// The forced mission log's main menu: `SetClientQuitRequested(true)`,
    /// which the client takes after the interface update.
    QuitRequested,
    /// `MenuNavSetIntroModeRequest(mode)`: where the menu starts after the
    /// `USER_EXIT_GAME` that follows.
    IntroMode(i32),
    /// `IServer::TerminateTrade(session, 0)`: a panel opened over a trade.
    TerminateTrade,
    /// The forced mission log's respawn: `G_bNnStoryStarKeepPending = 1`,
    /// the objectives still to be shown survive the way back into the game.
    KeepObjectives,
    /// `NN_Help::Create`'s goods (`NnHelpAppendBaseGoods`): the base's
    /// market drawn (`ClientMarketFill`, a `rand` per good) and the
    /// sections handed to the window ([`crate::neuronet::help::set_goods`]).
    HelpGoods {
        window: NodeId,
        base_id: u32,
        wanted: crate::neuronet::help::GoodsWanted,
    },
    /// The ship dealer's `ShowShipPackage(good)`: the package's hull, its
    /// model (loaded through the engine), its first addon list and the
    /// hull's price, handed to the window
    /// ([`crate::neuronet::inventory::set_ship_package`]) in the frame's
    /// model step.
    ShipPackage { window: NodeId, good_id: u32 },
    /// The repair window's `DoRepair`: the order's server calls over the
    /// player's lists ([`crate::neuronet::repair::repair_messages`]).
    Repair(crate::neuronet::repair::RepairOrder),
    /// An inventory window's card texts for an archetype in ship or item
    /// mode (`ShowInfoCard`'s reads of the archetype, the good, its stats
    /// and a commodity's trade report over the visit map), handed back
    /// ([`crate::neuronet::inventory::set_card_texts`]).
    InfoCardTexts {
        window: NodeId,
        arch: u32,
        ship: bool,
    },
    /// The ship trader's buy (`NavBarOpenDealer(index)`): the ship dealer
    /// opened with the base market's `index`-th ship package
    /// ([`crate::base::nav_services::open_ship_dealer`]) over the
    /// inventory's input.
    OpenShipDealer(i32),
    /// The navigation bar's ship dealer tab (`NavBar`, button type 7):
    /// `WinFactoryCreate("NN_ShipTrader")`, whose `Create` reads the
    /// client's state, made with the window's input
    /// ([`crate::neuronet::ship_trader::ship_trader_input`]) over the
    /// inventory's input.
    OpenShipTrader,
    /// `NN_LoadSave`'s load: `QueueLoadGameCharacter(id, auto_save)` and
    /// `FadeIn(true)`, which the client's frame takes after the interface's
    /// update.
    QueueLoadGame {
        character_id: Vec<u8>,
        auto_save: bool,
    },
    /// `NN_PlayerInfo::Draw`'s `IServer::RequestPlayerStats(connection,
    /// &0, 4)`: the statistics asked of the server, whose answer comes back
    /// through IClient slot 94.
    RequestPlayerStats,
    /// `SetPlayerVisitFlagsbaseline(id, flags, true)` from a window (the
    /// player information sheet's constructor): the player's visit map
    /// and, when it changed, the record sent to the server.
    SetPlayerVisitFlags(u32, u8),
    /// The mission message's answer (`IServer::PopUpDialog(connection,
    /// answer)`, `NeuroNetMissionMessage::SetProperty` and `Update`).
    PopUpAnswer(u32),
    /// The mission message's and the offer box's destructor's
    /// `G_bNnScreenUp = false`.
    NnScreenDown,
    /// The offer box's constructor's `G_bNnScreenUp = true`.
    NnScreenUp,
    /// The scan notice's Drop Cargo: the scanned good's first non-mission
    /// item, when it is not mounted, jettisoned whole.
    DropScannedCargo,
    /// The mission message's `Win3DDeleteTree(this)`, with its destructor's
    /// `NnModalResumeGame` when it paused the game.
    DeleteMissionMessage(NodeId),
    /// The objective banner's end (`MissionObjectiveWindow::Update`): its
    /// objective popped unless it was cut short, the banner deleted, and
    /// its destructor's flight of the icon.
    EndObjectiveBanner { window: NodeId, pop: bool },
    /// `StoryStarTick`, which `NN_MainButton::Update` runs after its
    /// slide and scale.
    StoryStarTick,
    /// The targetable objects' pick of a click (`HudTargetableObjects::
    /// OnEvent` 6, `PickUnderCursor`) in the window `window`, at `cursor`,
    /// a press or a release; served against the session's world, it takes
    /// the event when it picks (D1283).
    HudPick {
        window: NodeId,
        cursor: (i32, i32),
        down: bool,
    },
    /// What the target and status panels' handlers left
    /// (`HudTarget::OnEvent`, `HUD_Status::OnEvent`): their commands
    /// applied as the handler returns, inside the dispatch, the fires
    /// through the space state's weapons (`CliShipFireWeapons`; D1287,
    /// D2002).
    HudPanelCommands,
    /// The rest of Delete Game's "yes" on the Load Game page `page`
    /// (`PageCharacterSelectSingle::Slot23`, from `G_LoginMgr.
    /// DestroyCharacter` on; D1103).
    FinishDelete { page: NodeId },
    /// `StoryStarRequeueLastObjective`, from the NeuroNet bar's event 0x6e.
    RequeueLastObjective,
    /// `RequestMissionBriefingContinue`: the briefing's nav map asks the
    /// briefing (client state 8) to leave (`G_bMissionBriefingContinue`).
    MissionBriefingContinue,
    /// `NnModalPauseGame` (true) or `NnModalResumeGame` (false)'s server
    /// tick: `SetClientServerTickPause`, with the sounds' pause or resume
    /// it asks for; the window sets the cursor flag itself (D1190, D1220).
    ModalTick(bool),
    /// `PushClientTimingPause` (true) or `PopClientTimingPause` (false):
    /// the error box's constructor and destructor (D1220).
    TimingPause(bool),
    /// `NnMainButtonOnUnclaimedMouse(WM_LBUTTONDOWN)`: a left press no
    /// handler took (`MouseDispatchEvents`).
    UnclaimedPress,
    /// `OpenNnLoadSave(mode)` from the pause menu's save (2) and load (1)
    /// rows: the window over the login manager's character list
    /// (`RequestCharacterInfo`, then `Characters`).
    OpenLoadSave(i32),
    /// The pause menu's options row: the in-game preferences window, which
    /// the client opens with its context at the next interface update.
    OpenPreferences,
    /// A dealer's purchase (`NN_Inventory::BuyFromDealer`), which the client
    /// makes before its next interface update.
    DealerBuy(crate::neuronet::inventory::DealerBuy),
    /// A sale of the player's selected item (`NN_Inventory::SellSelected`),
    /// which the client makes before its next interface update.
    DealerSell(crate::neuronet::inventory::DealerSell),
    /// `NavMapRequestFocus(id, 0)`: the system named `id`, or the system of
    /// the system object whose nickname hashes to `id`, becomes the
    /// navigation map's pending focus (`G_NavMapRequestedSystem`).
    NavMapRequestFocus(u32),
    /// `FGfScriptSequence`'s info entry: the place its text names
    /// (`KnowledgeMapLookupFmtStr`) becomes the navigation map's pending
    /// focus (`NavMapRequestFocus(id, flags & 0x20)`: a zone with the
    /// flag, else a system or a system object).
    NavMapFocusText(game_sim::protocol::fmtstr::FmtStr),
    /// `FSpaceAppEventFace::OnEvent(msg)` for one of its arms
    /// ([`crate::hud_events::SPACE_APP_ARMS`]), with the command record's
    /// key state: served with the space state's controller
    /// ([`RequestParts::space_app_event`]), the event marked taken where
    /// the reference answers true.
    SpaceAppEvent { msg: u32, key_down: bool },
    /// The navigation map's `InitialShow` opened on this system (0: the map
    /// closed), which consumes a request for it.
    NavMapShows(u32),
    /// The navigation map's base list (`BuildBaseList`): every visited
    /// system's visited bases with a listed name, read from the system
    /// files and handed to the map ([`crate::neuronet::navmap::set_base_list`]).
    NavMapBaseList(NodeId),
    /// The navigation map's info card's goods (`NnHelpAppendBaseGoods`):
    /// the base's market drawn and the sections handed to the map
    /// ([`crate::neuronet::navmap::set_info_goods`]).
    NavMapInfoGoods {
        window: NodeId,
        base_id: u32,
        wanted: crate::neuronet::help::GoodsWanted,
    },
    /// The navigation map's set-waypoint tool:
    /// `AddPlayerWaypointbaseline(pos, system, 0)`.
    NavMapAddWaypoint {
        pos: neuron_core::math::Vector,
        system: u32,
    },
    /// The clear-waypoint tool: `RemovePlayerWaypointbaseline(index)`.
    NavMapRemoveWaypoint(i32),
    /// The "clear all" button: `ResetPlayerWaypointsbaseline`.
    NavMapResetWaypoints,
    /// The abort question's "yes": `IServer::AbortMission` with the first
    /// route's kind, then `StoryStarReset`.
    NavMapAbortMission(u32),
    /// The best-path tool: `RequestBestPathbaseline(from, to, tag,
    /// system)`, the tail tag set and the 0x34-byte request (the spawn
    /// system, 2, `from`, the player's system, `to`, `system`) sent as
    /// `RequestBestPath`.
    NavMapRequestBestPath {
        from: neuron_core::math::Vector,
        to: neuron_core::math::Vector,
        tag: u32,
        system: u32,
        player_system: u32,
    },
    /// The navigation map's `IServer::RequestGroupPositions` with one zero
    /// word.
    NavMapGroupPositions,
    /// The inventory's trade-route button: `NN_CommodityByBase` made with
    /// the commodity's archetype (`WinFactoryCreate`, its `Create` reading
    /// the universe's bases, their markets and the player's visit map).
    OpenCommodityByBase(u32),
    /// `NN_Inventory::SetMode` without a dealer: the filter the next
    /// inventory opens with (`G_NnInventoryLastMode`).
    InventoryLastMode(i32),
    /// The own inventory window's jettison (`JettisonSelected`, the
    /// panel's accept): `JettisonCargo(item, count)` from the player's ship
    /// when the client has it, and the "cargo_jettisoned" voice
    /// (`NnVoiceEnqueue(id, 0)`).
    Jettison { item_id: u16, count: i32 },
    /// `NN_Inventory::ToggleEquip`'s change of the player's list
    /// ([`ClientCore::apply_equip_changes`]).
    EquipChange(crate::neuronet::inventory::EquipChange),
    /// The ship dealer's purchase (`NnDealer::BuyShip`): its server calls
    /// ([`crate::neuronet::inventory::ship_purchase_messages`]) at the
    /// location's base, the weapon groups cleared and sent, then the
    /// "ship_purchase_complete" voice.
    BuyShip(crate::neuronet::inventory::ShipPurchase),
    /// A window's `NnVoiceEnqueue(id, 0)`.
    NnVoice(u32),
    /// `HudMessageQueueRequestRankRefresh`: the rank level pending (-1)
    /// and `IServer::RequestRankLevel` with a zeroed block.
    RequestRankRefresh,
    /// The mission vendor's accept: `IServer::MissionResponse(target,
    /// system, true, session)` for the selected offer.
    MissionVendorAccept { target_id: u32, system_id: u32 },
}

/// The client's server of the windows' requests with the engine's
/// particle system and sounds when its caller can lend them (the input
/// router's dispatch, the oracle's lines; decision O70): the HUD's fire
/// commands spawn their effects through them.
pub type ServeFx<'a> =
    dyn FnMut(&mut Ui, Option<&mut dyn crate::fx_host::FxHost>, Box<dyn std::any::Any>) + 'a;

/// The client's fields the requests act on, each its own `&mut`, so the
/// caller can lend them beside the ones it keeps (the input router's key
/// route, the oracle's script host).
pub struct RequestParts<'p> {
    pub link: &'p mut Option<ClientLink<ClientEnd>>,
    /// The KnowledgeMap (`G_KnowledgeMap`), once made.
    pub knowledge_map: Option<&'p crate::neuronet::knowledge_map::KnowledgeMap>,
    pub session: &'p mut Option<Box<dyn Session>>,
    pub now: &'p mut dyn FnMut() -> f64,
    /// `G_bNnScreenUp`.
    pub nn_screen_up: &'p mut bool,
    /// The client's cursor draw flag.
    pub cursor_drawn: &'p mut bool,
    /// The local server tick's pause (`SetClientServerTickPause`).
    pub clock: &'p mut dyn crate::timing::ServerTickPause,
    pub multiplayer: bool,
    /// The open scan notice's scanner (`G_NnMissionMessageScanner`) and
    /// good.
    pub scan_notice: &'p mut Option<u32>,
    pub scan_notice_good: u32,
    /// The story star's lists.
    pub story_star: &'p mut crate::story_star_model::StoryStar,
    /// `G_NnMainButton` and the arrival caption.
    pub nn_main_button: Option<NodeId>,
    pub nn_arrival_text: Option<NodeId>,
    /// The space state's controller, when it runs and the caller can lend
    /// it: the HUD's fire commands fire through its weapons.
    pub space: Option<&'p mut crate::space_state::SpaceApp>,
    /// The fires a caller without the controller or the effects leaves for
    /// the space state's `after_interface` (the frame's own pass).
    pub hud_fires: &'p mut Vec<crate::hud::fire::FireRequest>,
    /// The status panel's toggles ([`ClientCore::status_toggles`]).
    pub status_toggles: &'p mut crate::hud::status::StatusToggles,
    /// What the client tells the windows' services: the server tick's
    /// pause is handed over again when a request changes it
    /// ([`ClientServiceState::skip_local_server_tick`]).
    pub services: &'p RefCell<ClientServiceState>,
    /// The HUD's registry, which the windows' posted commands go through
    /// (`HudPostCommand`).
    pub events: &'p RefCell<HudEvents>,
    /// The location's base and room (`LocationController`'s current
    /// ones): docked when the base is set (`GetPlayerBaseId`), and the
    /// room the current room runtime has.
    pub location: (u32, u32),
    /// The voice messages asked for in the client's own passes
    /// (`NnVoiceEnqueue`, [`ClientCore::nn_voice_requests`]).
    pub nn_voice_requests: &'p mut Vec<(u32, bool)>,
    /// The client's C runtime `rand` (the location's generator, linked to
    /// the in-process server's in single player, D1421): the help window's
    /// market draws.
    pub rand: &'p mut neuron_core::rng::CrtRand,
    /// The ship dealer's package requests, served in the frame's model
    /// step ([`ClientContext::serve_ship_packages`]).
    pub ship_packages: &'p mut Vec<(NodeId, u32)>,
    /// The ship traders opened, given their view's models in the frame's
    /// model step ([`ClientContext::serve_ship_trader_views`]).
    pub ship_trader_views: &'p mut Vec<NodeId>,
    /// The panels' inputs (the ship dealer's open reads the inventory's).
    pub panel_inputs: &'p RefCell<crate::neuronet::PanelInputs>,
    /// The panels' sources: the navigation map's focus request and the
    /// system it shows.
    pub panel_sources: &'p mut crate::neuronet::panel_sources::PanelSources,
}

impl RequestParts<'_> {
    /// `FSpaceAppEventFace::OnEvent(msg)` (`space_state.cpp:419-551`), with
    /// the space state's controller (`false` without it):
    /// - `USER_CANCEL`: in single player while the docking is under way,
    ///   the server asked to dock at the docking port's dock target
    ///   (`IServer::Dock`; [`space_state::docking_dock_target`]);
    /// - 0x31, refused while the mouse pick is blocked
    ///   (`HudIsMousePickBlocked`): the first and third person toggled
    ///   (`SwitchSpaceCameraMode`), session flag 8 set for first person and
    ///   cleared for third; any other preference only takes the event;
    /// - 0xbf, refused while the mouse pick is blocked: the status panel's
    ///   turret view toggled; on, the player's behaviour drops its steering
    ///   direction and the `turret` camera comes; off, `HudPostCommand(0x36)`
    ///   and the `player` camera; then the special-mode captions;
    /// - 0x38: the rear view follows the key (refused while the mouse pick
    ///   is blocked unless the rear view is up); 0x39 turns it off. On, the
    ///   `rearview` camera and the captions; off, the captions alone unless
    ///   the rear-view camera is the active one, which goes back to the
    ///   turret or `player` camera (`SpaceAppRestoreViewAfterRear`).
    fn space_app_event(&mut self, ui: &mut Ui, msg: u32, key_down: bool) -> bool {
        use crate::space_camera::SpaceCameraMode;
        let Some(app) = self.space.as_deref_mut() else {
            return false;
        };
        let ship = self.link.as_ref().and_then(|link| {
            link.receiver
                .objects
                .find(link.receiver.player.character_id, 1)
                .and_then(|(_, o)| o.handle)
        });
        // `SwitchSpaceCameraMode(name, null)`: a camera it installs is
        // attached to the player's ship (`InstallSpaceCamera`'s
        // `Attach(GetPlayerObjRW())`).
        // The rear and turret views it closes close at once.
        let switch = |app: &mut space_state::SpaceApp,
                      ui: &mut Ui,
                      session: &mut Option<Box<dyn Session>>,
                      name: &[u8]| {
            if let Some(session) = session.as_deref_mut() {
                app.hud_views = hud_views(Some(ui), app.closed_views);
                app.switch_applied(session.world(), name, ship);
                close_hud_views(app, ui);
            } else {
                let _ = app.cameras.switch_mode(name);
            }
        };
        match msg {
            crate::hud_events::EVENT_CANCEL => {
                if self.multiplayer {
                    return false;
                }
                let (Some(link), Some(session)) = (self.link.as_mut(), self.session.as_deref())
                else {
                    return false;
                };
                let Some(value) = space_state::docking_dock_target(app, session.world_ref(), ship)
                else {
                    return false;
                };
                link.send(ToServer::Client(game_sim::protocol::ClientMessage::Dock(
                    game_sim::protocol::to_server::Dock { value },
                )));
                true
            }
            0x31 => {
                if crate::hud::contact_list::mouse_pick_blocked(ui) {
                    return false;
                }
                let first = match app.cameras.player_preference {
                    0 => false,
                    1 => true,
                    _ => return true,
                };
                app.cameras.player_preference = i32::from(!first);
                switch(
                    app,
                    ui,
                    self.session,
                    if first {
                        b"first_person"
                    } else {
                        b"third_person"
                    },
                );
                if let Some(link) = self.link.as_mut() {
                    let packet = crate::session_flags::set_game_session_flags(
                        &mut link.receiver.player.session_flags,
                        8,
                        first,
                    );
                    link.send(ToServer::Common(
                        game_sim::protocol::CommonMessage::SetInterfaceState(packet),
                    ));
                }
                true
            }
            0xbf => {
                if crate::hud::contact_list::mouse_pick_blocked(ui) {
                    return false;
                }
                let turret = !crate::hud::status_views(ui).0;
                crate::hud::status::set_views(ui, Some(turret), None);
                if turret {
                    if let (Some(h), Some(session)) = (ship, self.session.as_deref_mut()) {
                        let _ = session.world().with_behavior_manager(h, |m, w| {
                            m.reset_current_behavior_direction(w, h);
                        });
                    }
                    switch(app, ui, self.session, b"turret");
                } else {
                    ui.post_command(0x36);
                    switch(app, ui, self.session, b"player");
                }
                crate::hud::status::update_special_mode_captions(ui);
                true
            }
            0x38 | 0x39 => {
                let rear = msg == 0x38 && key_down;
                if msg == 0x38
                    && crate::hud::contact_list::mouse_pick_blocked(ui)
                    && !crate::hud::status_views(ui).1
                {
                    return false;
                }
                crate::hud::status::set_views(ui, None, Some(rear));
                if rear {
                    switch(app, ui, self.session, b"rearview");
                } else if app.cameras.active() == Some(SpaceCameraMode::Rearview) {
                    // `SpaceAppRestoreViewAfterRear`.
                    let back: &[u8] = if crate::hud::status_views(ui).0 {
                        b"turret"
                    } else {
                        b"player"
                    };
                    switch(app, ui, self.session, back);
                }
                crate::hud::status::update_special_mode_captions(ui);
                true
            }
            _ => false,
        }
    }
}

/// The views the space state closed (`HudPostCommand(0x39)`,
/// `HudPostCommand(0xbf)`) closed on the status panel; their cameras are
/// the space state's ([`space_state::SpaceApp::close_rear_and_turret_views`]).
fn close_hud_views(app: &mut space_state::SpaceApp, ui: &mut Ui) {
    let closed = std::mem::take(&mut app.closed_views);
    if closed == space_state::ClosedViews::default() {
        return;
    }
    crate::hud::status::set_views(
        ui,
        closed.turret.then_some(false),
        closed.rear.then_some(false),
    );
    if closed.turret {
        ui.post_command(0x36);
    }
    crate::hud::status::update_special_mode_captions(ui);
}

/// The status panel's views and the mouse pick's gate for the views' close;
/// a view in `closed` is still up on the panel but closed already.
fn hud_views(ui: Option<&mut Ui>, closed: space_state::ClosedViews) -> space_state::HudViews {
    ui.map(|ui| {
        let (turret, rear) = crate::hud::status_views(ui);
        space_state::HudViews {
            turret: turret && !closed.turret,
            rear: rear && !closed.rear,
            pick_blocked: crate::hud::contact_list::mouse_pick_blocked(ui),
        }
    })
    .unwrap_or_default()
}

/// `NavMapRequestFocus(id, 1)`'s walk of every system's zone list
/// (`Universe::GetFirstSystem` on, `ISystem::GetZones`): the first zone
/// whose id is `id` gives its system and position; `None` for none.
fn navmap_zone_focus(
    universe: &game_sim::data::universe::Universe,
    id: u32,
) -> Option<(u32, Option<[f32; 3]>)> {
    universe.systems.keys().find_map(|&system| {
        universe
            .system_zones(system)
            .find(|z| z.nickname == id)
            .map(|z| (system, Some([z.pos.x, z.pos.y, z.pos.z])))
    })
}

impl RequestParts<'_> {
    /// `OpenNnLoadSave(mode)`: the window in `mode` with the character list
    /// as the login manager answers it now (nothing without a server: an
    /// empty list with status 0).
    /// The load and save window's list after a save or a delete:
    /// `RequestCharacterInfo` and the rows ([`roster_rows`]) handed to the
    /// window ([`crate::neuronet::load_save::refresh`]) with the failure
    /// count.
    fn refresh_load_save(&mut self, ui: &mut Ui) {
        let status = match self.link.as_mut() {
            Some(link) => {
                login::request_character_info(link, self.session.as_deref_mut(), &mut *self.now)
            }
            None => 0,
        };
        let data = self.session.as_deref().map(|s| s.world_ref().data());
        let rows = roster_rows(self.link.as_ref(), data, ui);
        crate::neuronet::load_save::refresh(
            ui,
            Roster { status, rows },
            save_failures(self.link.as_ref()),
        );
    }

    fn open_load_save(&mut self, ui: &mut Ui, mode: i32) {
        let status = match self.link.as_mut() {
            Some(link) => {
                login::request_character_info(link, self.session.as_deref_mut(), &mut *self.now)
            }
            None => 0,
        };
        let data = self.session.as_deref().map(|s| s.world_ref().data());
        let rows = roster_rows(self.link.as_ref(), data, ui);
        let input = crate::neuronet::load_save::LoadSaveInput {
            mode,
            roster: Roster { status, rows },
            save_failures: save_failures(self.link.as_ref()),
        };
        let _ = crate::neuronet::load_save::open(ui, input);
    }

    /// `NnMainButtonOnUnclaimedMouse(WM_LBUTTONDOWN)`: nothing while the
    /// cursor is not drawn or a NeuroNet screen is up. In space the press
    /// goes to mouse flight (`OnMouseFlightRawMessage`, the steering's
    /// one-shot). Docked, with the bar up, no service window and no panel
    /// open, the rollover shows "click on characters and buttons" (ids
    /// 0x45e, 0x3a0 in the base's Cityscape) for eight seconds and the
    /// voice line is queued.
    fn unclaimed_press(&mut self, ui: &mut Ui) {
        use crate::neuronet::main_button;
        if !ui.cursor_drawn || *self.nn_screen_up {
            return;
        }
        let (base, room) = self.location;
        if base & 0x3fff_ffff == 0 {
            if let Some(space) = self.space.as_deref_mut() {
                space
                    .flight
                    .on_raw_message(crate::player_behavior::WM_LBUTTONDOWN);
            }
            return;
        }
        if !main_button::exists(ui, self.nn_main_button)
            || crate::base::nav_services::has_service_window(ui)
            || main_button::has_active_panel(ui, self.nn_main_button)
        {
            return;
        }
        let cityscape = room != 0 && room == neuron_core::id::make_location_id(base, b"Cityscape");
        let ids = if cityscape { 0x3a0 } else { 0x45e };
        ui.rollover_show_ids(ids, 8.0, None);
        self.nn_voice_requests.push((
            neuron_core::id::create_id(b"click_on_characters_and_buttons"),
            false,
        ));
    }

    /// The player's ship (`GetPlayerObjRW`) in the session's world.
    /// `NavMapRequestFocus(id, 0)`'s search: a system with the id, else the
    /// first system (in the universe's order) with an `[Object]` whose
    /// nickname hashes to it, with the object's position for the map's
    /// zoom (`G_NavMapRequestedPos`; a system has none); `None` for neither
    /// or without the data.
    fn navmap_focus_system(&self, id: u32) -> Option<(u32, Option<[f32; 3]>)> {
        let world = self.session.as_deref()?.world_ref();
        let data = world.data();
        if data.universe.systems.contains_key(&id) {
            return Some((id, None));
        }
        let source = world.data_source()?;
        data.universe.systems.iter().find_map(|(&system, sys)| {
            data.universe
                .system_objects(
                    source,
                    sys,
                    &data.strings,
                    &mut game_sim::data::Reports::default(),
                )
                .iter()
                .find(|o| neuron_core::id::create_id(&o.nickname) == id)
                .map(|o| (system, Some([o.pos.x, o.pos.y, o.pos.z])))
        })
    }

    /// `KnowledgeMapLookupFmtStr(text)` and, when it names a place,
    /// `NavMapRequestFocus(id, flags & 0x20)`: a zone's system and position
    /// with the flag ([`Self::navmap_zone_focus`]), else
    /// [`Self::navmap_focus_system`]'s. The lookup marks a text id it reads
    /// known in the player's visit map, each change sent to the server
    /// (`SetPlayerVisitFlagsbaseline`'s notice). Nothing without the
    /// KnowledgeMap or the server link.
    fn navmap_focus_text(&mut self, text: &game_sim::protocol::fmtstr::FmtStr) {
        let (Some(map), Some(link)) = (self.knowledge_map, self.link.as_mut()) else {
            return;
        };
        let fmt_names = self.services.borrow().fmt_names.clone();
        let mut notices = Vec::new();
        let found = map.lookup(
            text,
            |tag, id| fmt_names.as_deref().and_then(|t| t.name_ids(tag, id)),
            &mut link.receiver.player.visited,
            &mut notices,
        );
        for data in notices {
            link.send(ToServer::Common(
                game_sim::protocol::CommonMessage::SetVisitedState(
                    game_sim::protocol::common::SetVisitedState { data },
                ),
            ));
        }
        let Some((id, flags)) = found else {
            return;
        };
        let focus = if flags & 0x20 != 0 {
            self.navmap_zone_focus(id)
        } else {
            self.navmap_focus_system(id)
        };
        if let Some((system, pos)) = focus {
            self.panel_sources.navmap_request = Some(system);
            self.panel_sources.navmap_request_pos = pos;
        }
    }

    /// The bar's pending-focus gate, at once (the reference's global, which
    /// its map's `InitialShow` clears before the bar's next draw).
    fn sync_navmap_requested(&self, ui: &mut Ui) {
        crate::neuronet::main_button::set_navmap_requested(
            ui,
            self.nn_main_button,
            self.panel_sources.navmap_request.is_some(),
        );
    }

    /// `NavMapRequestFocus(id, 1)`'s search: the first system (in the
    /// universe's order) with a zone whose id is `id`, with the zone's
    /// position; `None` for none or without the data.
    fn navmap_zone_focus(&self, id: u32) -> Option<(u32, Option<[f32; 3]>)> {
        let data = self.session.as_deref()?.world_ref().data();
        navmap_zone_focus(&data.universe, id)
    }

    /// `BuildBaseList`'s reads: each system in id order whose visit bit 0
    /// is set (the visit map's flags joined to its own), its name, and its
    /// `[Object]`s with a base, their visit map's flags joined to their
    /// own; empty without the data.
    fn navmap_base_list(&self, ui: &Ui) -> crate::neuronet::navmap::NavMapBaseList {
        let Some(world) = self.session.as_deref().map(|s| s.world_ref()) else {
            return crate::neuronet::navmap::NavMapBaseList::default();
        };
        let data = world.data();
        let source = world.data_source();
        let visited = self.link.as_ref().map(|l| &l.receiver.player.visited);
        let flags = |id: u32| visited.and_then(|v| v.get(&id).copied()).unwrap_or(0);
        let catalogs = ui.catalogs.clone();
        let name = |ids: i32| {
            crate::neuronet::arrival_text::ids_text(
                catalogs.as_deref(),
                ids.cast_unsigned(),
                0x1000,
            )
        };
        let systems: Vec<crate::neuronet::navmap::BaseListSystem> = data
            .universe
            .systems
            .iter()
            .filter(|(id, sys)| (flags(**id) | sys.visit) & 1 != 0)
            .map(|(&id, sys)| crate::neuronet::navmap::BaseListSystem {
                id,
                name: name(sys.strid_name),
                bases: source.map_or_else(Vec::new, |source| {
                    data.universe
                        .system_objects(
                            source,
                            sys,
                            &data.strings,
                            &mut game_sim::data::Reports::default(),
                        )
                        .into_iter()
                        .filter(|o| o.base != 0)
                        .map(|o| {
                            let visit = flags(neuron_core::id::create_id(&o.nickname)) | o.visit;
                            ([o.pos.x, o.pos.y, o.pos.z], o.ids_name, visit)
                        })
                        .collect()
                }),
            })
            .collect();
        crate::neuronet::navmap::build_base_list(&systems, &name)
    }

    /// `NN_CommodityByBase::Create(arch_id)`: the commodity's name ids and
    /// rows over the universe's bases ([`crate::neuronet::commodity_by_base::build_rows`],
    /// the base's known by the player's visit map), docked when the player
    /// is at a base. Nothing without the game data.
    fn open_commodity_by_base(&mut self, ui: &mut Ui, arch_id: u32) {
        let Some(data) = self.session.as_deref().map(|s| s.world_ref().data()) else {
            return;
        };
        let visited = self.link.as_ref().map(|l| &l.receiver.player.visited);
        let flags = |id: u32| visited.and_then(|v| v.get(&id).copied()).unwrap_or(0);
        let input = crate::neuronet::commodity_by_base::CommodityByBaseInput {
            arch_id,
            equipment_name_ids: data
                .archetypes
                .equipment
                .get(&arch_id)
                .map(|e| e.root.ids_name),
            table: crate::neuronet::commodity_by_base::build_rows(
                data,
                ui.catalogs.as_deref(),
                arch_id,
                &flags,
            ),
        };
        let _ = crate::neuronet::commodity_by_base::open(ui, input);
    }

    fn player_ship(&self) -> Option<game_sim::object::ObjHandle> {
        let link = self.link.as_ref()?;
        link.receiver
            .objects
            .find(link.receiver.player.character_id, 1)
            .and_then(|(_, o)| o.handle)
    }

    /// [`crate::hud::apply_panel_commands`] as the panel's handler
    /// returns: its messages sent, and its fires fired at once through the
    /// space state's weapons with the lent effects
    /// ([`space_state::hud_fire`]), or left for the frame's pass without
    /// them.
    fn serve_panel_commands(&mut self, ui: &mut Ui, fx: Option<&mut dyn crate::fx_host::FxHost>) {
        let ship = self.player_ship();
        let (Some(session), Some(link)) = (self.session.as_deref_mut(), self.link.as_mut()) else {
            return;
        };
        let mut fires = Vec::new();
        let player = &mut link.receiver.player;
        let messages = crate::hud::apply_panel_commands(
            ui,
            session.world(),
            ship,
            crate::hud::PlayerCommandState {
                groups: &mut player.weapon_groups,
                equipment: &player.equipment,
                ship_arch: player.ship_arch,
                single_player: link.receiver.single_player,
                credits: player.credits,
                objects: Some(&link.receiver.objects),
                fires: &mut fires,
                voices: &mut *self.nn_voice_requests,
                toggles: &mut *self.status_toggles,
                hud_request: &mut player.hud_request,
                panel_inputs: Some(self.panel_inputs),
            },
        );
        for message in messages {
            link.send(message);
        }
        if fires.is_empty() {
            return;
        }
        match (self.space.as_deref_mut(), fx) {
            (Some(app), Some(fx)) => {
                let options = crate::effect_spawn::SpawnOptions {
                    effects: ui.services.game_option(crate::space_effects::OPT_EFFECTS) != 0,
                    particles: ui.services.game_option(crate::space_effects::OPT_PARTICLES) != 0,
                };
                space_state::hud_fire(
                    app,
                    link,
                    session,
                    space_state::WeaponsFrame { options, fx },
                    &fires,
                );
            }
            _ => self.hud_fires.extend(fires),
        }
    }

    /// One request served with the interface back (a request of another
    /// type is not the client's and is dropped).
    pub fn serve(
        &mut self,
        ui: &mut Ui,
        fx: Option<&mut dyn crate::fx_host::FxHost>,
        request: Box<dyn std::any::Any>,
    ) {
        // A window's `HudPostCommand`: dispatched through the HUD's registry,
        // its handlers' own requests served as they return.
        let request = match request.downcast::<neuron_client::ui::tree::PostedCommand>() {
            Ok(posted) => {
                // The effects the caller lent go on to the posted command's
                // handlers (the HUD's fire commands).
                let events = self.events;
                let mut fx = fx;
                crate::hud_events::post_command(
                    ui,
                    events,
                    posted.command,
                    posted.skip_mods,
                    Some(&mut |ui: &mut Ui, request| {
                        let fx = fx
                            .as_mut()
                            .map(|f| &mut **f as &mut dyn crate::fx_host::FxHost);
                        self.serve(ui, fx, request);
                    }),
                );
                return;
            }
            Err(request) => request,
        };
        let Ok(request) = request.downcast::<ClientRequest>() else {
            return;
        };
        match *request {
            ClientRequest::DealerBuy(buy) => {
                self.services.borrow_mut().dealer_buys.push(buy);
            }
            ClientRequest::DealerSell(sell) => {
                self.services.borrow_mut().dealer_sells.push(sell);
            }
            ClientRequest::NavMapRequestFocus(id) => {
                if let Some((system, pos)) = self.navmap_focus_system(id) {
                    self.panel_sources.navmap_request = Some(system);
                    self.panel_sources.navmap_request_pos = pos;
                }
                self.sync_navmap_requested(ui);
            }
            ClientRequest::NavMapFocusText(ref text) => {
                self.navmap_focus_text(text);
                self.sync_navmap_requested(ui);
            }
            ClientRequest::SpaceAppEvent { msg, key_down } => {
                if self.space_app_event(ui, msg, key_down) {
                    ui.mark_event_taken();
                }
            }
            ClientRequest::NavMapShows(system) => {
                self.panel_sources.navmap_shown = (system != 0).then_some(system);
                if system != 0 && self.panel_sources.navmap_request == Some(system) {
                    self.panel_sources.navmap_request = None;
                    self.panel_sources.navmap_request_pos = None;
                }
                self.sync_navmap_requested(ui);
            }
            ClientRequest::Jettison { item_id, count } => {
                if let Some(link) = self.link.as_mut() {
                    let character = link.receiver.player.character_id;
                    if link.receiver.objects.find(character, 1).is_some() {
                        let message = game_sim::protocol::common::JettisonCargo {
                            object_id: character,
                            item_id,
                            count: count.cast_unsigned(),
                        };
                        link.send(ToServer::Common(CommonMessage::JettisonCargo(message)));
                        self.nn_voice_requests
                            .push((neuron_core::id::create_id(b"cargo_jettisoned"), false));
                    }
                }
            }
            ClientRequest::EquipChange(change) => {
                self.services.borrow_mut().equip_changes.push(change);
            }
            ClientRequest::BuyShip(purchase) => {
                if let Some(link) = self.link.as_mut() {
                    let player = &link.receiver.player;
                    let groups = link
                        .receiver
                        .login
                        .selected
                        .as_ref()
                        .map(|r| r.collision_groups.clone())
                        .unwrap_or_default();
                    let messages = crate::neuronet::inventory::ship_purchase_messages(
                        &purchase,
                        self.location.0,
                        player.credits.cast_signed(),
                        &groups,
                    );
                    for message in messages {
                        link.send(ToServer::Client(message));
                    }
                    let text = link.receiver.player.weapon_groups.clear();
                    link.send(ToServer::Common(
                        game_sim::protocol::CommonMessage::SetWeaponGroup(
                            game_sim::protocol::common::SetWeaponGroup { data: text },
                        ),
                    ));
                }
                self.nn_voice_requests
                    .push((neuron_core::id::create_id(b"ship_purchase_complete"), false));
            }
            ClientRequest::Repair(order) => {
                if let Some(link) = self.link.as_mut() {
                    let groups = link
                        .receiver
                        .login
                        .selected
                        .as_ref()
                        .map(|r| r.collision_groups.clone())
                        .unwrap_or_default();
                    let messages = crate::neuronet::repair::repair_messages(
                        &order,
                        &groups,
                        &link.receiver.player.equipment,
                    );
                    for message in messages {
                        link.send(ToServer::Client(message));
                    }
                }
            }
            ClientRequest::NnVoice(voice) => self.nn_voice_requests.push((voice, false)),
            ClientRequest::RequestRankRefresh => {
                if let Some(link) = self.link.as_mut() {
                    let request = link.receiver.player.request_rank_refresh();
                    link.send(ToServer::Common(request.into()));
                }
            }
            ClientRequest::RequestPlayerStats => {
                if let Some(link) = self.link.as_mut() {
                    link.send(crate::neuronet::player_info::stats_request());
                }
            }
            ClientRequest::NavMapAddWaypoint { pos, system } => {
                if let Some(link) = self.link.as_mut() {
                    let _ = link.receiver.player.waypoints.add(pos, system, 0);
                }
            }
            ClientRequest::NavMapRemoveWaypoint(index) => {
                if let Some(link) = self.link.as_mut() {
                    link.receiver.player.waypoints.remove(index);
                }
            }
            ClientRequest::NavMapResetWaypoints => {
                if let Some(link) = self.link.as_mut() {
                    let _ = link.receiver.player.waypoints.reset();
                }
            }
            ClientRequest::NavMapAbortMission(kind) => {
                if let Some(link) = self.link.as_mut() {
                    link.send(ToServer::Client(ClientMessage::AbortMission(
                        game_sim::protocol::to_server::AbortMission { value: kind },
                    )));
                }
                let mut host = ClientStoryHost {
                    ui: Some(ui),
                    world: None,
                    single: !self.multiplayer,
                    sends: Vec::new(),
                };
                self.story_star.reset(&mut host);
            }
            ClientRequest::NavMapRequestBestPath {
                from,
                to,
                tag,
                system,
                player_system,
            } => {
                if let Some(link) = self.link.as_mut() {
                    link.receiver.player.waypoints.tail_tag = tag;
                    let spawn = link
                        .receiver
                        .login
                        .char_select
                        .as_ref()
                        .map_or(u32::MAX, |c| c.rep_instance);
                    let data =
                        crate::best_path::best_path_request(spawn, from, player_system, to, system);
                    link.send(ToServer::Common(CommonMessage::RequestBestPath(
                        game_sim::protocol::common::RequestBestPath { data },
                    )));
                }
            }
            ClientRequest::NavMapGroupPositions => {
                if let Some(link) = self.link.as_mut() {
                    link.send(ToServer::Common(CommonMessage::RequestGroupPositions(
                        game_sim::protocol::common::RequestGroupPositions { data: vec![0; 4] },
                    )));
                }
            }
            ClientRequest::SetPlayerVisitFlags(id, flags) => {
                if let Some(link) = self.link.as_mut() {
                    let mut notices = Vec::new();
                    crate::hud::visits::set_visit_flags(
                        &mut link.receiver.player.visited,
                        id,
                        flags,
                        &mut notices,
                    );
                    for data in notices {
                        link.send(ToServer::Common(CommonMessage::SetVisitedState(
                            game_sim::protocol::common::SetVisitedState { data },
                        )));
                    }
                }
            }
            ClientRequest::MissionVendorAccept {
                target_id,
                system_id,
            } => {
                if let Some(link) = self.link.as_mut() {
                    link.send(ToServer::Client(ClientMessage::MissionResponse(
                        game_sim::protocol::to_server::MissionResponse {
                            field_00: target_id,
                            mission_id: system_id,
                            accepted: 1,
                        },
                    )));
                }
            }
            ClientRequest::PopUpAnswer(answer) => {
                if let Some(link) = self.link.as_mut() {
                    link.send(ToServer::Common(CommonMessage::PopUpDialog(PopUpDialog {
                        data_a: Vec::new(),
                        data_b: Vec::new(),
                        field_10: answer,
                    })));
                }
            }
            // The windows' services read the flag the request left at once,
            // as the reference's windows read the one global.
            flag @ (ClientRequest::NnScreenDown | ClientRequest::NnScreenUp) => {
                let up = flag == ClientRequest::NnScreenUp;
                *self.nn_screen_up = up;
                self.services.borrow_mut().nn_screen_up = up;
            }
            ClientRequest::HudPanelCommands => self.serve_panel_commands(ui, fx),
            ClientRequest::HudPick {
                window,
                cursor,
                down,
            } => {
                let ship = self.player_ship();
                // The view at the click: the space state's listener camera
                // (its active camera), star system and the player's ship,
                // as `Render` reads them (D1283).
                let live = self.space.as_deref().and_then(|app| {
                    app.cameras
                        .active_camera()
                        .map(|c| crate::hud::targetable_objects::PickView {
                            listener: c.camera,
                            system: app.system,
                            ship,
                        })
                });
                let (Some(session), Some(link)) = (self.session.as_deref_mut(), self.link.as_mut())
                else {
                    return;
                };
                let world = session.world();
                if !crate::hud::targetable_objects::serve_pick(
                    ui,
                    window,
                    cursor,
                    down,
                    live,
                    world,
                    &link.receiver.objects,
                ) {
                    return;
                }
                ui.mark_event_taken();
                // The select-target command 0x1c (`SpaceSendCommand`) at
                // once, as the reference's handler sends it: unless the
                // local server's tick is skipped, the picked object and its
                // sub-object as the ship's target and every gun's.
                let picked = crate::hud::targetable_objects::take_pending_select(ui, window);
                if let (Some((id, sub)), Some(ship)) = (picked, ship)
                    && !ui.services.skip_local_server_tick()
                    && let Some(target) = world.find_for_client(id)
                {
                    let change =
                        crate::player_target::set_target_with_guns(world, ship, Some(target), sub);
                    for p in crate::hud::target::given(ui, change) {
                        link.send(ToServer::Common(CommonMessage::SetTarget(p)));
                    }
                }
            }
            ClientRequest::DropScannedCargo => self.drop_scanned_cargo(),
            ClientRequest::DeleteMissionMessage(id) => self.delete_mission_message(ui, id),
            ClientRequest::EndObjectiveBanner { window, pop } => {
                if pop {
                    self.story_star.pending.pop_front();
                }
                ui.delete_tree(window);
                crate::neuronet::mission_objective::on_banner_deleted(
                    ui,
                    self.story_star.pending.is_empty(),
                );
            }
            ClientRequest::StoryStarTick => self.story_star_tick(ui),
            ClientRequest::RequeueLastObjective => {
                let banner = crate::neuronet::mission_objective::find(ui).is_some();
                self.story_star.requeue_last_objective(banner);
            }
            ClientRequest::MissionBriefingContinue => {
                self.services.borrow_mut().mission_briefing_continue = true;
            }
            ClientRequest::ModalTick(pause) => {
                if let Some(sounds) = self.clock.set_server_tick_pause_logged(
                    pause,
                    !self.multiplayer,
                    "a NeuroNet modal (NN_Exit, NN_LoadSave, NN_Preferences, NN_Pause, NN_Error or \
                     the forced mission log)",
                ) {
                    self.services.borrow_mut().push_pause(sounds);
                }
                self.services.borrow_mut().skip_local_server_tick =
                    self.clock.skip_local_server_tick(!self.multiplayer);
                self.services.borrow_mut().server_tick_paused = self.clock.server_tick_paused();
                *self.cursor_drawn = ui.cursor_drawn;
            }
            ClientRequest::TimingPause(push) => self.clock.timing_pause(push),
            ClientRequest::UnclaimedPress => self.unclaimed_press(ui),
            ClientRequest::OpenLoadSave(mode) => self.open_load_save(ui, mode),
            ClientRequest::ShipPackage { window, good_id } => {
                self.ship_packages.push((window, good_id));
            }
            ClientRequest::InventoryLastMode(mode) => {
                self.panel_inputs.borrow_mut().inventory.last_mode = mode;
            }
            ClientRequest::OpenCommodityByBase(arch_id) => self.open_commodity_by_base(ui, arch_id),
            ClientRequest::InfoCardTexts { window, arch, ship } => {
                let Some(data) = self.session.as_deref().map(|s| s.world_ref().data()) else {
                    return;
                };
                let visited = self.link.as_ref().map(|l| &l.receiver.player.visited);
                let flags = |id: u32| visited.and_then(|v| v.get(&id).copied()).unwrap_or(0);
                let texts = crate::neuronet::inventory::card_texts_of(
                    data,
                    ui.catalogs.as_deref(),
                    &flags,
                    arch,
                    ship,
                );
                crate::neuronet::inventory::set_card_texts(ui, window, arch, ship, texts);
            }
            ClientRequest::OpenShipDealer(index) => {
                let input = self.panel_inputs.borrow().inventory.clone();
                crate::base::nav_services::open_ship_dealer(ui, index, &input);
            }
            ClientRequest::OpenShipTrader => {
                let Some(data) = self.session.as_deref().map(|s| s.world_ref().data()) else {
                    return;
                };
                let input = crate::neuronet::ship_trader::ship_trader_input(
                    data,
                    &self.panel_inputs.borrow().inventory,
                );
                if let Some(window) = crate::neuronet::ship_trader::open(ui, input) {
                    self.ship_trader_views.push(window);
                }
            }
            ClientRequest::HelpGoods {
                window,
                base_id,
                wanted,
            } => {
                let Some(data) = self.session.as_deref().map(|s| s.world_ref().data()) else {
                    return;
                };
                let rand = &mut *self.rand;
                let market =
                    crate::neuronet::market::client_market(data, base_id, &mut || rand.rand());
                let catalogs = ui.catalogs.clone();
                let name = |ids: u32| {
                    crate::neuronet::arrival_text::ids_text(catalogs.as_deref(), ids, 0x40)
                };
                let sections = crate::neuronet::help::base_goods(data, &market, wanted, &name);
                crate::neuronet::help::set_goods(ui, window, sections);
            }
            ClientRequest::NavMapBaseList(window) => {
                let list = self.navmap_base_list(ui);
                crate::neuronet::navmap::set_base_list(ui, window, list);
            }
            ClientRequest::NavMapInfoGoods {
                window,
                base_id,
                wanted,
            } => {
                let Some(data) = self.session.as_deref().map(|s| s.world_ref().data()) else {
                    return;
                };
                let rand = &mut *self.rand;
                let market =
                    crate::neuronet::market::client_market(data, base_id, &mut || rand.rand());
                let catalogs = ui.catalogs.clone();
                let name = |ids: u32| {
                    crate::neuronet::arrival_text::ids_text(catalogs.as_deref(), ids, 0x40)
                };
                let sections = crate::neuronet::help::base_goods(data, &market, wanted, &name);
                crate::neuronet::navmap::set_info_goods(ui, window, sections);
            }
            ClientRequest::LoadSaveSave {
                character_id,
                description,
            } => {
                if let Some(link) = self.link.as_mut() {
                    link.send(ToServer::Client(ClientMessage::SaveGame(
                        game_sim::protocol::to_server::SaveGame {
                            character_id,
                            description,
                        },
                    )));
                } else {
                    neuron_core::diag::dump(
                        neuron_core::diag::DumpFlags::ERROR,
                        "Client\\NeuroNet\\NN_LoadSave.cpp(870) : *** ERROR: No server, cannot save\n",
                    );
                }
                self.refresh_load_save(ui);
            }
            ClientRequest::LoadSaveDelete(id) => {
                let answer = match self.link.as_mut() {
                    Some(link) => login::destroy_character(
                        link,
                        self.session.as_deref_mut(),
                        &id,
                        &mut *self.now,
                    ),
                    None => 0,
                };
                if answer != 1 {
                    neuron_core::diag::dump(
                        neuron_core::diag::DumpFlags::ERROR,
                        "Client\\NeuroNet\\NN_LoadSave.cpp(939) : *** ERROR: Failed to delete character\n",
                    );
                }
                self.refresh_load_save(ui);
            }
            ClientRequest::LoadAutosave => {
                let id = self.link.as_mut().and_then(|link| {
                    let status = login::request_character_info(
                        link,
                        self.session.as_deref_mut(),
                        &mut *self.now,
                    );
                    if status != 1 {
                        neuron_core::diag::dump(
                            neuron_core::diag::DumpFlags::ERROR,
                            "Client\\nn\\NN_StoryStar.cpp(1745) : *** ERROR: Failed to retrieve available save games\n",
                        );
                        return None;
                    }
                    login::find_auto_save_character(&link.receiver).map(|r| r.character_id.clone())
                });
                match id.filter(|id| !id.is_empty()) {
                    Some(id) => {
                        self.services.borrow_mut().queued_load = Some((id, true, false));
                    }
                    None => {
                        neuron_core::diag::dump(
                            neuron_core::diag::DumpFlags::ERROR,
                            "Client\\nn\\NN_StoryStar.cpp(1755) : *** ERROR: Failed to find character to reload\n",
                        );
                        self.open_load_save(ui, crate::neuronet::load_save::MODE_STORY_STAR);
                    }
                }
            }
            ClientRequest::QuitRequested => {
                self.services.borrow_mut().quit_requested = true;
            }
            ClientRequest::IntroMode(mode) => {
                self.services.borrow_mut().intro_mode_request = Some(mode);
            }
            ClientRequest::KeepObjectives => self.story_star.keep_pending = true,
            ClientRequest::TerminateTrade => {
                if let Some(link) = self.link.as_mut() {
                    link.send(ToServer::Common(crate::neuronet::trade::book::terminate()));
                }
            }
            ClientRequest::QueueLoadGame {
                character_id,
                auto_save,
            } => {
                self.services.borrow_mut().queued_load = Some((character_id, auto_save, true));
            }
            ClientRequest::OpenPreferences => {
                self.services.borrow_mut().open_preferences = true;
            }
            ClientRequest::FinishDelete { page } => {
                let finish = |ui: &mut Ui, login: &mut dyn PageLogin| {
                    ui.with_widget(page, (), |w, ui| {
                        if let Some(p) = w.as_any_mut().downcast_mut::<PageCharacterSelectSingle>()
                        {
                            p.finish_delete(ui, login);
                        }
                    });
                };
                match self.link.as_mut() {
                    // `G_Server == nullptr`: both calls answer 0.
                    None => finish(ui, &mut NoServer),
                    Some(link) => finish(
                        ui,
                        &mut PageLoginMgr {
                            link,
                            session: self.session.as_deref_mut(),
                            now: &mut *self.now,
                        },
                    ),
                }
            }
        }
    }

    /// `Win3DDeleteTree` of the mission message, with its destructor's
    /// `NnModalResumeGame` when it paused the game: the tick resumed and
    /// the cursor flag it saved put back.
    pub(crate) fn delete_mission_message(&mut self, ui: &mut Ui, id: NodeId) {
        let (paused, saved) = ui
            .widget::<mission_message::NeuroNetMissionMessage>(id)
            .map_or((false, false), |w| {
                (w.paused_game, w.saved_cursor_draw_flag)
            });
        ui.delete_tree(id);
        *self.scan_notice = None;
        if paused {
            ui.cursor_drawn = saved;
            *self.cursor_drawn = saved;
            // `ResumePausedClientSounds` when the last pause goes, applied
            // as the call that served this returns.
            if let Some(sounds) = self.clock.set_server_tick_pause_logged(
                false,
                !self.multiplayer,
                "the mission pop-up's close",
            ) {
                self.services.borrow_mut().push_pause(sounds);
            }
            self.services.borrow_mut().skip_local_server_tick =
                self.clock.skip_local_server_tick(!self.multiplayer);
            self.services.borrow_mut().server_tick_paused = self.clock.server_tick_paused();
        }
    }

    /// The scan notice's Drop Cargo: the scanned good's archetype
    /// (`Good2Arch`, nothing for 0), the player's first non-mission item of
    /// it (`FindPlayerNonMissionEquipbaseline`) when it is not mounted, with the player's ship:
    /// `IServer::JettisonCargo` of the whole item.
    fn drop_scanned_cargo(&mut self) {
        let (Some(link), Some(session)) = (self.link.as_mut(), self.session.as_deref_mut()) else {
            return;
        };
        let arch = session
            .world()
            .data()
            .goods
            .good_to_arch(self.scan_notice_good);
        if arch == 0 {
            return;
        }
        let player = &link.receiver.player;
        let Some(item) =
            crate::receiver::player_equipment::first_non_mission(&player.equipment, arch)
        else {
            return;
        };
        if item.equipped != 0 || link.receiver.objects.find(player.character_id, 1).is_none() {
            return;
        }
        let message = game_sim::protocol::common::JettisonCargo {
            object_id: player.character_id,
            item_id: item.id,
            count: item.count.cast_unsigned(),
        };
        link.send(ToServer::Common(CommonMessage::JettisonCargo(message)));
    }

    /// `StoryStarTick`, from the NeuroNet bar's update: with the arrival
    /// caption showing or a banner up the idle time restarts; with nothing
    /// to show it runs; it waits while a NeuroNet screen is up, the local
    /// server is held, a bar panel or a base-service window is open
    /// (`NavBarHasServiceWindow`), the cursor is hidden, or the mission
    /// message, trade, scanner or commodity window shows. Then a pending
    /// rank-up goes to the queue's front (ids 0x3d3 with the rank, sound
    /// slot 0x27), the banner shows the front objective (remembered unless
    /// it is ids 0x762) and the idle time restarts.
    fn story_star_tick(&mut self, ui: &mut Ui) {
        use crate::neuronet::{arrival_text, main_button, mission_objective};
        use crate::story_star_model::IDS_RANK_UP;
        let skip = self.clock.skip_local_server_tick(!self.multiplayer);
        if !main_button::exists(ui, self.nn_main_button) {
            return;
        }
        let caption = self
            .nn_arrival_text
            .is_some_and(|c| arrival_text::is_caption_visible(ui, c));
        let story = &mut *self.story_star;
        if caption || mission_objective::find(ui).is_some() {
            story.idle_time = 0.0;
            return;
        }
        if story.pending.is_empty() && story.rank_up == 0 {
            story.idle_time = (ui.frame_time + f64::from(story.idle_time)) as f32;
            return;
        }
        let can_show = !(*self.nn_screen_up || skip);
        if main_button::has_active_panel(ui, self.nn_main_button)
            || crate::base::nav_services::has_service_window(ui)
            || !ui.cursor_drawn
            || !can_show
        {
            return;
        }
        let blocking: [&[u8]; 4] = [
            b"NeuroNetMissionMessage",
            b"NN_Trade",
            b"NN_Scanner",
            b"NN_CommodityByBase",
        ];
        if blocking.iter().any(|w| ui.find_by_name(w).is_some()) {
            return;
        }
        if story.rank_up != 0 {
            let mut rank = game_sim::protocol::fmtstr::FmtStr::new(IDS_RANK_UP);
            rank.append_int(story.rank_up.cast_unsigned());
            story.rank_up = 0;
            story.pending.push_front(rank);
            ui.services.play_or_rewind_ui_sound_slot(0x27);
        }
        let Some(front) = story.pending.front().cloned() else {
            return;
        };
        let text = crate::neuronet::mad_lib::format_fmt_str_mad_lib(
            ui.catalogs.as_deref(),
            &front,
            STORY_SCRATCH_CHARS,
            false,
        );
        let made =
            mission_objective::open(ui, front.mad_lib_id == IDS_RANK_UP, story.idle_time, &text);
        story.idle_time = 0.0;
        if made.is_none() {
            return;
        }
        if front.mad_lib_id != IDS_NO_LAST_OBJECTIVE {
            story.last_objective = front;
            story.has_last_objective = true;
        }
    }
}

/// `G_LoginMgr.SaveFailureCount`: the character list's count of the saves
/// that failed while away, 0 without a list.
fn save_failures(link: Option<&ClientLink<ClientEnd>>) -> u32 {
    link.and_then(|l| l.receiver.login.characters.as_ref())
        .map_or(0, |c| c.save_failure_count)
}

/// The Load Game page's rows: one per record of the character list, the
/// data word its place from 1. A record's text is its description or its
/// `DescripStrId` (`NnLoadSaveEntryText`), its time `filetime_to_wstring`'s
/// (the system locale's, D1301) and its ship's and system's names those
/// `ShowDetails` writes, from the session's game data.
fn roster_rows(
    link: Option<&ClientLink<ClientEnd>>,
    data: Option<&game_sim::data::config::GameData>,
    ui: &Ui,
) -> Vec<RosterRow> {
    let records = link
        .and_then(|l| l.receiver.login.characters.as_ref())
        .map(|c| c.records.as_slice())
        .unwrap_or_default();
    let catalogs = ui.catalogs.as_deref();
    // `ShowDetails`: the ship's name with a ship archetype that resolves
    // (`Archetype::GetShip`, its `ids_name` into 0x80 units, empty on a
    // miss); the system's (`Universe::get_system`, its `strid_name` into
    // 0x1000 units, "IDS?" on a miss).
    let ship_name = |arch: u32| {
        if arch == 0 {
            return None;
        }
        let ship = data?.archetypes.ships.get(&arch)?;
        Some(crate::neuronet::arrival_text::ids_text(
            catalogs,
            ship.eq_obj.root.ids_name.cast_unsigned(),
            0x80,
        ))
    };
    let location_name = |system: u32| {
        let system = data?.universe.systems.get(&system)?;
        let text = crate::neuronet::arrival_text::ids_text(
            catalogs,
            system.strid_name.cast_unsigned(),
            0x1000,
        );
        Some(if text.is_empty() {
            "IDS?".encode_utf16().collect()
        } else {
            text
        })
    };
    records
        .iter()
        .zip(1..)
        .map(|(r, data)| RosterRow {
            name: if r.descrip_str_id != 0 {
                ui.catalogs
                    .as_ref()
                    .map(|c| c.string(r.descrip_str_id).to_vec())
                    .unwrap_or_default()
            } else {
                r.description.clone()
            },
            time: neuron_client::text::time::filetime_to_wstring(r.timestamp_low, r.timestamp_high),
            data,
            is_restart: r.is_restart != 0,
            is_auto_save: r.is_auto_save != 0,
            details: RowDetails {
                money: r.money.cast_signed(),
                rank: r.rank.cast_signed(),
                ship_name: ship_name(r.ship_archetype),
                location_name: location_name(r.system_id),
            },
            character_id: r.character_id.clone(),
        })
        .collect()
}

/// `G_LoginMgr` for the Load Game page's delete, over the client's link and
/// server.
struct PageLoginMgr<'l> {
    link: &'l mut ClientLink<ClientEnd>,
    session: Option<&'l mut (dyn Session + 'static)>,
    now: &'l mut dyn FnMut() -> f64,
}

impl PageLogin for PageLoginMgr<'_> {
    fn destroy_character(&mut self, id: &[u8]) -> i32 {
        login::destroy_character(self.link, self.session.as_deref_mut(), id, self.now)
    }
    /// Nothing: [`ClientCore::new_character`] reads the game's data.
    fn reload_factions(&mut self) {}
    fn request_character_info(&mut self) -> i32 {
        login::request_character_info(self.link, self.session.as_deref_mut(), self.now)
    }
    fn characters(&mut self, ui: &Ui) -> Vec<RosterRow> {
        let data = self.session.as_deref().map(|s| s.world_ref().data());
        roster_rows(Some(self.link), data, ui)
    }
}

/// `G_LoginMgr` without a server: every request answers 0 and the list is
/// empty.
struct NoServer;

impl PageLogin for NoServer {
    fn destroy_character(&mut self, _id: &[u8]) -> i32 {
        0
    }
    fn reload_factions(&mut self) {}
    fn request_character_info(&mut self) -> i32 {
        0
    }
    fn characters(&mut self, _ui: &Ui) -> Vec<RosterRow> {
        Vec::new()
    }
}

impl<C: Clock> ClientCore<'_, C> {
    /// What the Gf script manager's face reads when an event reaches it
    /// (`FGfScriptManager::OnEvent`): whether a sequence is letterboxed,
    /// and the arrival caption; and the room runtimes': whether a room's
    /// camera moves. Set before the frame's dispatches (the
    /// message pump's and the oracle's commands).
    pub fn publish_script_events(&mut self) {
        let mut events = self.events.borrow_mut();
        events.gf_script.letterboxed = self.location_parts.sequences.letterboxed();
        events.gf_script.arrival_text = self.nn_arrival_text;
        let rooms = &mut self.location_parts.runtimes;
        events.room_camera.moving = rooms.values().any(|r| r.camera_move.moving);
    }

    /// After the dispatches: a `USER_CANCEL` the manager took marks the
    /// letterboxed sequences that play and may be skipped
    /// (`ScriptManager::skip`), and the caption its hurry deleted is gone.
    pub fn apply_script_events(&mut self) {
        let mut events = self.events.borrow_mut();
        if std::mem::take(&mut events.gf_script.skip) {
            self.location_parts.sequences.skip();
            self.nn_arrival_text = events.gf_script.arrival_text;
        }
        if std::mem::take(&mut events.room_camera.skip) {
            for room in self.location_parts.runtimes.values_mut() {
                room.camera_move.skip_asked = room.camera_move.moving;
            }
        }
    }
}

impl<C: Clock> MenuHost for ClientCore<'_, C> {
    fn note_menu_screen(&mut self, state: i32) {
        self.server_select_active = state == 5;
        if let Some(run) = self.oracle.as_mut() {
            run.script.note_screen("menu", state.cast_unsigned());
        }
    }
    /// `RefreshLoadingProgress` from inside the menu's update: the loading
    /// screen's `Refresh`, its frame drawn there.
    fn refresh_loading_progress(&mut self, ui: &mut Ui, present: &mut PresentLoading<'_>) {
        let now = (self.now)();
        self.loading_screen
            .refresh(&mut LoadingCx { ui, present }, now);
    }
    fn single_player(&self) -> bool {
        !self.multiplayer
    }
    fn show_cursor(&mut self) {
        self.cursor_drawn = true;
    }
    fn single_precision(&self) -> bool {
        ClientCore::single_precision(self)
    }
    /// State 18: the page's `Create` asks for the character list before it
    /// fills its lists, so the list is asked for when the page file loads.
    fn enter_load_game(&mut self, ui: &mut Ui) -> Option<NodeId> {
        let page = *self
            .load_game_page
            .get_or_insert_with(|| char_select_single::make_page(ui));
        let loads = ui
            .services
            .data_file(PAGE_FILE)
            .is_some_and(|bytes| PageDesc::load(&bytes).ok);
        let status = if loads { self.character_info() } else { 0 };
        let roster = self.roster(ui, status);
        enter_load_game_page(ui, page, roster).then_some(page)
    }
    fn enter_servers(&mut self, ui: &mut Ui) -> Option<NodeId> {
        self.chat_character = None;
        self.hide_chat_window();
        let list = Rc::clone(self.servers.as_ref()?);
        let page = *self
            .server_page
            .get_or_insert_with(|| server_select::make_page(ui));
        server_select::enter_server_page(ui, page, list).then_some(page)
    }
    fn enter_multiplayer(&mut self) {
        self.shutdown_server_connection();
        self.current_server = None;
        self.remote_answer = None;
        self.multiplayer = true;
        self.chat.borrow_mut().create_window();
    }
    fn restart_single_player(&mut self) -> bool {
        self.shutdown_server_connection();
        self.restart_single()
    }
    fn shutdown_server(&mut self) {
        self.shutdown_server_connection();
    }
    fn connect(&mut self, ui: &mut Ui, request: &ConnectRequest) {
        self.remote_answer = None;
        if self.begin_connect(request.server, &request.password) {
            self.begin_wait(ui, WaitKind::Connect);
        } else {
            self.remote_answer = Some(false);
            self.fail_with_box(login::connect_error_ids(0, false));
        }
    }
    fn login(&mut self, ui: &mut Ui) -> bool {
        self.remote_answer = None;
        let begun = self.begin_login();
        if begun {
            self.begin_wait(ui, WaitKind::Login);
        }
        begun
    }
    fn take_answer(&mut self) -> Option<bool> {
        self.remote_answer.take()
    }
    fn enter_characters(&mut self, ui: &mut Ui) -> Option<NodeId> {
        self.pre_connect_reset(ui);
        self.hide_chat_window();
        let info = self.current_server.as_ref()?.1.info.clone();
        let page = *self
            .character_page
            .get_or_insert_with(|| char_select::make_page(ui));
        if let Some(p) = ui.widget_mut::<PageCharacterSelect>(page) {
            p.layouts.clone_from(&self.servers);
        }
        if !char_select::enter_character_page(ui, page, info) {
            return None;
        }
        self.motd_shown = 0;
        self.character_answer = None;
        self.delete_failed = None;
        self.ask_characters(ui);
        Some(page)
    }
    fn ask_characters_again(&mut self, ui: &mut Ui) -> bool {
        self.character_answer = None;
        self.ask_characters(ui);
        self.link.is_some()
    }
    fn take_characters(&mut self) -> Option<bool> {
        let (_, result) = self.character_answer.take()?;
        Some(result == 1)
    }
    fn last_character(&self) -> Option<Vec<u8>> {
        self.chat_character.clone()
    }
    fn select_remote_character(&mut self, ui: &mut Ui, id: &[u8]) -> bool {
        self.remote_answer = None;
        let Some(link) = self.link.as_mut() else {
            return false;
        };
        let records = link.receiver.login.characters.as_ref().map(|c| &c.records);
        let record = records.and_then(|r| r.iter().find(|r| r.character_id == id).cloned());
        let found = record.is_some();
        if found {
            // `ChatResetForConnect` for another character than the last.
            if self.chat_character.as_deref() != Some(id) {
                self.chat.borrow_mut().reset();
                self.chat_character = Some(id.to_vec());
            }
            login::send_select_character(link, id);
            self.remote_selection = record;
            self.begin_wait(ui, WaitKind::Select);
        }
        found
    }
    fn enter_create(&mut self, ui: &mut Ui) -> Option<NodeId> {
        let pick = self.new_character(ui);
        let page = *self
            .create_page
            .get_or_insert_with(|| char_create::make_page(ui));
        self.character_answer = None;
        self.create_refused = false;
        self.replacing = None;
        char_create::enter_create_page(ui, page, pick).then_some(page)
    }
    fn serve_create(&mut self, ui: &mut Ui, page: NodeId) {
        let answer = match self.character_answer.take() {
            // An answer without characters is a refused name: the list is
            // asked for again, and its answer 1 becomes 4.
            Some((WaitKind::Create, 1)) if self.character_rows(ui).is_empty() => {
                self.create_refused = true;
                self.ask_characters(ui);
                None
            }
            Some((WaitKind::Delete, result)) => self.old_character_deleted(ui, result),
            Some((_, result)) => {
                let refused = std::mem::take(&mut self.create_refused);
                let answer = if refused && result == 1 { 4 } else { result };
                self.replacement_answered(ui, answer)
            }
            // The box that told of a failed replacement is gone.
            None => match self.replacing.take() {
                Some(Replacing::Told(answer)) => Some(answer),
                step => {
                    self.replacing = step;
                    None
                }
            },
        };
        let names = (answer == Some(4)).then(|| self.character_names());
        let mut request = None;
        ui.with_widget(page, (), |w, ui| {
            if let Some(p) = w.as_any_mut().downcast_mut::<PageCharacterCreate>() {
                if let Some(answer) = answer {
                    p.created(ui, answer);
                }
                if let Some(names) = names {
                    p.pick.taken = names;
                }
                request = p.create_requested.take().map(|r| (r, p.pick.clone()));
            }
        });
        let Some((request, pick)) = request else {
            return;
        };
        let new = CreateNewChar {
            name: request.name,
            faction: pick.faction,
            base: pick.base,
            package: pick.package,
            pilot: pick.pilot,
        };
        let old = request.replace.then(|| self.own_character(&new.name));
        let Some(link) = self.link.as_mut() else {
            return;
        };
        if let Some(Some(old)) = old {
            login::send_destroy_character(link, &old);
            self.replacing = Some(Replacing::Delete(new));
            self.begin_wait(ui, WaitKind::Delete);
        } else {
            login::send_create_character(link, new);
            self.begin_wait(ui, WaitKind::Create);
        }
    }
    fn serve_characters(&mut self, ui: &mut Ui, page: NodeId) {
        let motd = self
            .link
            .as_ref()
            .map(|l| &l.receiver.login)
            .filter(|l| l.motd_version != self.motd_shown);
        let motd = motd.map(|l| (l.motd_version, String::from_utf16_lossy(&l.motd)));
        let answer = self.character_answer.take();
        let rows = match answer {
            Some((_, 1)) => self.character_rows(ui),
            _ => Vec::new(),
        };
        // `DestroyCharacter`'s other answers: the box 0x73b, then the list
        // again, then the box 0x73c and the server page when that fails
        // too, each once the box before it is gone (its frames are the
        // modal ones, in which nothing is served).
        let mut leave = false;
        match (self.delete_failed.take(), answer) {
            (_, Some((WaitKind::Delete, result))) if result != 1 && result != 2 => {
                crate::neuronet::error::run_modal(ui, IDS_DELETE_FAILED);
                self.delete_failed = Some(DeleteFailed::Shown);
            }
            (Some(DeleteFailed::Shown), _) => {
                self.ask_characters(ui);
                self.delete_failed = Some(DeleteFailed::Listing);
            }
            (Some(DeleteFailed::Listing), Some((WaitKind::Characters, result))) => match result {
                1 => {}
                2 => leave = true,
                _ => {
                    crate::neuronet::error::run_modal(ui, IDS_LIST_FAILED);
                    self.delete_failed = Some(DeleteFailed::NoList);
                }
            },
            (Some(DeleteFailed::NoList), _) => leave = true,
            (step, _) => self.delete_failed = step,
        }
        let mut request = None;
        ui.with_widget(page, (), |w, ui| {
            let Some(p) = w.as_any_mut().downcast_mut::<PageCharacterSelect>() else {
                return;
            };
            if let Some((version, text)) = &motd {
                self.motd_shown = *version;
                p.set_motd(ui, text);
            }
            match answer {
                Some((WaitKind::Delete, 1)) => p.deleted(ui, rows),
                Some((WaitKind::Delete, 2)) => p.leave_for_servers(),
                Some((WaitKind::Characters, 1)) => p.set_characters(ui, rows),
                _ => {}
            }
            if leave {
                p.leave_for_servers();
            }
            request = p.request.take();
        });
        match request {
            Some(CharacterRequest::Delete(id)) => {
                if let Some(link) = self.link.as_mut() {
                    login::send_destroy_character(link, &id);
                    self.begin_wait(ui, WaitKind::Delete);
                }
            }
            Some(CharacterRequest::Disconnect) => self.shutdown_server_connection(),
            None => {}
        }
    }
    fn account_valid(&self) -> bool {
        self.account.as_ref().is_some_and(|a| a.borrow().valid())
    }
    fn enter_account(&mut self, ui: &mut Ui) -> Option<NodeId> {
        self.hide_chat_window();
        let account = Rc::clone(self.account.as_ref()?);
        let page = *self
            .account_page
            .get_or_insert_with(|| account_select::make_page(ui));
        account_select::enter_account_page(ui, page, account).then_some(page)
    }
    fn enter_options(&mut self, ui: &mut Ui) -> NodeId {
        let page = *self
            .options_page
            .get_or_insert_with(|| options::make_page(ui));
        let context = self.preferences_context();
        options::enter_options_page(ui, page, context);
        page
    }
    /// The window's edits reach the client: its options and key bindings,
    /// the files it writes, the difficulty scale it asks of the server,
    /// the room letterbox's reset and the video modes it sets, which the
    /// main loop gives the window and the engine.
    fn preferences_changed(&mut self, state: &mut crate::nn_preferences::PreferencesState) {
        let changes = std::mem::take(&mut state.changes);
        // `TryApplyVideoMode` from the menu: `ResetGameflowRoomLetterbox`,
        // then the mode (`SetRenderModeWithFallback`).
        if changes.reset_room_letterbox {
            self.reset_room_letterbox();
        }
        self.video_modes.extend(changes.video_modes.iter().copied());
        if changes.client {
            self.keymap.commands.clone_from(&state.ctx.keymap.commands);
            // `SetPerfOptionValue`'s apply of each option whose applied
            // value moved: the engine's and the window's by the main loop,
            // the space scene's by the space state's next update; the
            // others are read where the game uses them.
            let moved: Vec<(usize, f32)> = self
                .preferences
                .perf
                .options
                .iter()
                .zip(&state.ctx.perf.options)
                .enumerate()
                .filter(|(_, (old, new))| old.applied.to_bits() != new.applied.to_bits())
                .map(|(index, (_, new))| (index, new.applied))
                .collect();
            if !moved.is_empty() {
                self.space_perf_due = true;
                self.services.borrow_mut().perf_applies.extend(moved);
            }
            // `ApplyTurnSensitivity` when `TurnSensitivity`'s applied value
            // moved: the player's ship's behaviour manager, when there is
            // a ship with one (`set_turn_sensitivity`).
            if let Some(index) = crate::perf_options::PerfOptions::find(b"TurnSensitivity") {
                let (old, new) = (
                    self.preferences.perf.options[index].applied,
                    state.ctx.perf.options[index].applied,
                );
                let ship = self.link.as_ref().and_then(|l| {
                    l.receiver
                        .objects
                        .find(l.receiver.player.character_id, 1)
                        .and_then(|(_, o)| o.handle)
                });
                if old.to_bits() != new.to_bits()
                    && let (Some(ship), Some(session)) = (ship, self.session.as_deref_mut())
                {
                    session.world().set_turn_sensitivity(ship, new);
                }
            }
            self.preferences.perf = state.ctx.perf.clone();
            self.services.borrow_mut().perf = Some(state.ctx.perf.clone());
        }
        if let Some(bytes) = changes.user_keymap {
            self.preferences.user_keymap = Some(bytes.clone());
            if let Some(dir) = self.user_dir.as_ref() {
                let _ = std::fs::write(dir.join(crate::keymap::USER_KEY_MAP_FILE), bytes);
            }
        }
        if let Some(value) = changes.difficulty_scale
            && let Some(link) = self.link.as_mut()
            && link.receiver.login.connection_id != 0
        {
            link.send(ToServer::Client(
                game_sim::protocol::to_server::ReqDifficultyScale { value }.into(),
            ));
        }
        if std::mem::take(&mut state.save_perf_options_requested)
            && let (Some(dir), Some(display)) = (self.user_dir.as_ref(), self.perf_display)
        {
            let text = self.preferences.perf.save(&display);
            let _ = std::fs::write(dir.join(crate::perf_options::FILE_NAME), text);
        }
    }
    /// `LeaveIntroBase` when the intro draws its scripts
    /// (`GetIntroConfigState()->bDrawScripts`): the player's base and
    /// location cleared (`SetPlayerBaseIdbaseline(0)`,
    /// `SetPlayerFactionScratchbaseline(0)`) now, the base left with the
    /// interface after the menu's driver ([`IntroFocus::leave_intro_base`]).
    fn leave_intro_base(&mut self) {
        if !self.intro_config.draw_scripts {
            return;
        }
        self.intro_base_leave = true;
        if let Some(r) = self
            .link
            .as_mut()
            .and_then(|l| l.receiver.login.selected.as_mut())
        {
            r.base_id = 0;
            r.location_id = 0;
        }
    }
    /// The menu's `LoadingScreenSetClear(1)` and `LoadingScreenStart`: the
    /// start's frame drawn at once, from inside the menu's update.
    fn start_loading_screen(&mut self, ui: &mut Ui, present: &mut PresentLoading<'_>) {
        let now = (self.now)();
        self.loading_screen
            .start(&mut LoadingCx { ui, present }, now);
    }
    fn intro_mode_latch(&self) -> i32 {
        self.intro_mode_latch
    }
    /// The page's row data word is the record's place in the list, from 1
    /// ([`ClientCore::roster`]).
    fn select_character(&mut self, data: i32) -> bool {
        let Some(link) = self.link.as_mut() else {
            return false;
        };
        let id = usize::try_from(data - 1)
            .ok()
            .and_then(|i| link.receiver.login.characters.as_ref()?.records.get(i))
            .map(|r| r.character_id.clone());
        id.is_some_and(|id| {
            login::select_character_by_id(link, self.session.as_deref_mut(), &id, &mut *self.now)
        })
    }
    fn restart_character(&mut self) -> Option<i32> {
        let receiver = &self.link.as_ref()?.receiver;
        let restart = login::find_restart_character(receiver)?;
        let records = &receiver.login.characters.as_ref()?.records;
        let index = records.iter().position(|r| std::ptr::eq(r, restart))?;
        i32::try_from(index + 1).ok()
    }
    fn select_auto_save(&mut self) -> bool {
        let Some(link) = self.link.as_mut() else {
            return false;
        };
        let id = login::find_auto_save_character(&link.receiver).map(|r| r.character_id.clone());
        id.is_some_and(|id| {
            login::select_character_by_id(link, self.session.as_deref_mut(), &id, &mut *self.now)
        })
    }
    fn player_base_id(&self) -> u32 {
        self.link
            .as_ref()
            .and_then(|l| l.receiver.login.selected.as_ref())
            .map_or(0, |r| r.base_id)
    }
    /// `LoadingScreenCreateProgressBar`, `LoadingScreenReleaseImage` (the
    /// engine's picture released after the menu's update,
    /// [`LoadingScreen::finish_image_release`]) and
    /// `LoadingScreenSetClear(0)`.
    fn first_settled_frame(&mut self, ui: &mut Ui) {
        self.loading_screen.create_progress_bar(ui);
        self.loading_screen.release_image();
        self.loading_screen.clear = false;
    }
}

impl<I: Interface, C: Clock> StateHost for ClientContext<'_, I, C> {
    fn note_client_screen(&mut self, id: i32) {
        if let Some(run) = self.core.oracle.as_mut() {
            run.script.note_screen("client", id.cast_unsigned());
        }
    }
    /// `RefreshLoadingProgress`: the loading screen's `Refresh`.
    fn refresh_loading_progress(&mut self) {
        let now = (self.core.now)();
        self.core.loading_screen.refresh(&mut self.interface, now);
    }
    /// `LoadingScreenSetClear(1)` and `LoadingScreenStart`: the screen's
    /// frame drawn at once.
    fn start_loading_screen(&mut self) {
        let now = (self.core.now)();
        self.core.loading_screen.start(&mut self.interface, now);
    }
    fn post_quit(&mut self) {
        self.core.quit_posted = true;
    }
    fn preferences_open(&self) -> bool {
        self.core.preferences_window
    }
    fn clear_nn_screen_up(&mut self) {
        self.core.nn_screen_up = false;
    }
    fn shutdown_server_connection(&mut self) {
        self.core.shutdown_server_connection();
    }
    fn connect_and_login(&mut self) -> bool {
        self.core.connect_to_server() && self.core.login_to_server()
    }
    fn request_character_info(&mut self) -> bool {
        self.core.character_info() != 0
    }
    fn select_character(&mut self, id: &[u8]) -> bool {
        let core = &mut self.core;
        match core.link.as_mut() {
            Some(link) => {
                login::select_character_by_id(link, core.session.as_deref_mut(), id, &mut *core.now)
            }
            None => false,
        }
    }
    fn player_base_id(&self) -> u32 {
        self.core
            .link
            .as_ref()
            .and_then(|l| l.receiver.login.selected.as_ref())
            .map_or(0, |r| r.base_id)
    }
    fn skip_autosave(&mut self) {
        if let Some(link) = self.core.link.as_mut() {
            link.send(ToServer::Client(ClientMessage::SkipAutosave(
                SkipAutosave {},
            )));
        }
    }
    fn quit_requested(&self) -> bool {
        self.core.quit_requested
    }
    fn set_quit_requested(&mut self, quit: bool) {
        self.core.quit_requested = quit;
    }
    fn note_current_state(&mut self, current: Option<EnvironmentKind>) {
        self.core.services.borrow_mut().intro_environment =
            current == Some(EnvironmentKind::IntroFocus);
    }
}

impl<I: Interface, C: Clock> ClientContext<'_, I, C> {
    /// `OracleFrameTick`, or with `resume` its going on after a modal
    /// loop a line raised has returned.
    #[allow(clippy::too_many_lines)]
    fn oracle_tick(&mut self, mut space: Option<&mut space_state::SpaceApp>, resume: bool) {
        if let Some(ui) = self.interface.ui() {
            self.core.sync_bar(ui);
        }
        refresh_pause_gates(self);
        let core = &mut self.core;
        if !resume {
            core.frame += 1;
        }
        // What the script manager's face reads when a command reaches it.
        core.publish_script_events();
        let Some(run) = core.oracle.as_mut() else {
            return;
        };
        if !resume {
            // PT46: the mission records the server made after the last frame's
            // local-server tick, at that frame: the space entry and the landing
            // pump the server from their loading waits (`tick_modal_server`),
            // after it. The C++ hook stamps each record as it is made, with the
            // frame then (`OracleMissionTraceLive`).
            if let Some(session) = core.session.as_deref_mut() {
                run.mission
                    .extend(session.take_mission_trace(run.script.frame()));
                crate::oracle::trace::note_all(session.take_affect_trace());
            }
            // The effect files the last frame loaded (`OracleOnAleLoad`).
            let at = run.script.frame();
            run.effects.extend(
                self.interface
                    .take_effect_loads()
                    .iter()
                    .map(|file| crate::oracle::effects::ale_load_line(at, file)),
            );
            // The bolts the last frame made, at that frame (`OracleOnBoltFired`
            // writes each as it is made); the first tick in space starts the
            // keeping.
            if let Some(app) = space.as_deref_mut() {
                run.effects.extend(crate::weapons_fx::take_bolt_lines(
                    &mut app.weapons,
                    run.script.frame(),
                ));
            }
            // The sources the last frame started (`OracleOnSourceStart` writes
            // each as it is asked).
            self.interface.with_sound(&mut |s| {
                let frame = run.script.frame();
                run.sources.extend(
                    s.take_source_starts()
                        .iter()
                        .map(|start| crate::oracle::audio::source_start(frame, start)),
                );
            });
            // The fade as the earlier frames left it (`OracleFade`).
            let fade = &core.cinema.fade;
            run.script.set_fade(fade.level, fade.target, fade.colour);
            // The HUD's draw gate as the earlier frames left it
            // (`OracleHudGate`).
            let target = self
                .interface
                .ui()
                .and_then(|ui| {
                    let id = ui.find_by_name(crate::hud::target::NAME)?;
                    ui.widget::<crate::hud::target::HudTarget>(id)
                        .map(|t| t.get_mode(false))
                })
                .unwrap_or(-1);
            // `GetClientMouseCursorDrawFlag`: the interface's flag, which the
            // bases' cut scenes and navigation bar write and the HUD's gates
            // read (the core's copy follows only the space state's changes).
            let cursor = self
                .interface
                .ui()
                .map_or(core.cursor_drawn, |ui| ui.cursor_drawn);
            run.script.set_hud_gate(crate::oracle::script::HudGate {
                camera: space
                    .as_deref()
                    .and_then(|a| a.cameras.active())
                    .map_or("", |m| m.name()),
                letterbox: core.cinema.letterbox.amount,
                cursor,
                hud: core.oracle_hud_renders > 0,
                target,
            });
            core.oracle_hud_renders = 0;
            // The simulation units' PSIs the previous frame ran (`psiunit`,
            // PT10); the physics records them only while the script asks.
            if let Some(session) = core.session.as_deref_mut() {
                let on = run.script.watching_psi();
                let notes = session.world().take_psi_notes(on);
                if on {
                    run.script.set_psi_units(
                        notes
                            .into_iter()
                            .map(|(system, ids, n)| crate::oracle::script::PsiUnit {
                                system,
                                ids,
                                check: n.check,
                                movement: n.movement,
                                slept: n.slept,
                                counter: n.counter,
                                seed: n.seed,
                                last_motion: n.last_motion,
                                last_long_motion: n.last_long_motion,
                                now: n.now,
                                pos: n.pos,
                            })
                            .collect(),
                    );
                }
            }
            // The bodies' collision states and contacts of the previous
            // frame (`solid` and `contact`, D87), noted while the script asks.
            if let Some(session) = core.session.as_deref_mut() {
                let on = run.script.watching_bodies();
                let notes = session.world().take_body_notes(on);
                if on {
                    let world = session.world_ref();
                    run.script.set_body_rows(
                        notes
                            .iter()
                            .map(|(system, n)| crate::oracle::ai::body_row(world, *system, n))
                            .collect(),
                    );
                }
            }
            // The attack runs' ticks of the previous frame (`buzz`).
            if let Some(session) = core.session.as_deref_mut() {
                let on = run.script.watching_buzz();
                run.script
                    .set_buzz_notes(session.world().take_buzz_notes(on));
            }
            // The ships' behaviour managers as the earlier frames left them
            // (`OracleAi`, PT31).
            if let (Some(session), Some(link)) = (core.session.as_deref(), core.link.as_ref()) {
                run.script.set_ai(crate::oracle::ai::ai_rows(
                    session.world_ref(),
                    &link.receiver.objects,
                ));
                if run.script.watching_debris() {
                    run.script.set_debris_views(crate::oracle::ai::debris_views(
                        session.world_ref(),
                        &link.receiver.objects,
                    ));
                }
                if run.script.watching_players() {
                    let wall = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map_or(0.0, |d| d.as_secs_f64() * 1000.0);
                    let list = self.interface.ui().and_then(|ui| {
                        let id = ui.find_by_name(crate::hud::contact_list::NAME)?;
                        ui.widget::<crate::hud::contact_list::HudContactList>(id)
                    });
                    let name = |id: u32| {
                        let label = list.as_ref()?.labels.get(&id)?;
                        label.text.text().map(String::from_utf16_lossy)
                    };
                    run.script.set_players_view(crate::oracle::ai::players_view(
                        session.world_ref(),
                        &link.receiver.objects,
                        wall,
                        name,
                    ));
                }
                let watched = run.script.watched_ships();
                run.script.set_ship_views(crate::oracle::ai::ship_views(
                    session.world_ref(),
                    &link.receiver.objects,
                    &watched,
                ));
            }
            // `rand.jsonl`: the earlier frames' draws, then the new frame's.
            run.take_draws();
            neuron_core::rng::set_draw_frame(core.frame);
        }
        let (pending_state, keymap, events, fire, rock) = (
            &mut core.pending_state,
            &core.keymap,
            &core.events,
            &mut core.oracle_fire,
            &mut core.oracle_rock,
        );
        let (nn_screen_up, in_transition) = (core.nn_screen_up, core.location.in_transition);
        let room_view = oracle_room_view(&core.location_parts, core.location.current_base);
        let room_ship = room_view.as_ref().and_then(|_| {
            core.location_parts
                .runtimes
                .values()
                .find_map(crate::base::script_sequence::runtime_player_ship)
                .flatten()
        });
        let obj_views = if run.script.upcoming("objview") {
            oracle_obj_views(core.link.as_ref(), core.session.as_deref())
        } else {
            Vec::new()
        };
        let (contact_views, contact_entries) = if run.script.upcoming("contactview") {
            (
                oracle_contact_views(core.link.as_ref(), core.session.as_deref()),
                self.interface
                    .ui()
                    .map_or_else(Vec::new, |ui| oracle_contact_entries(ui)),
            )
        } else {
            (Vec::new(), Vec::new())
        };
        // `IsClientServerTickPaused` as each served request leaves it.
        let server_tick_paused =
            std::rc::Rc::new(std::cell::Cell::new(core.clock.server_tick_paused()));
        let player_ship = core
            .link
            .as_ref()
            .map(|link| link.receiver.player.character_id)
            .filter(|&id| id != 0);
        let other_player = core.link.as_ref().and_then(|link| {
            let world = core.session.as_deref()?.world_ref();
            let ships = link
                .receiver
                .objects
                .bucket(crate::objects::ClientObjectKind::Ship);
            let mut others = ships.filter(|(_, o)| Some(o.id) != player_ship);
            let owned = others.find(|(_, o)| {
                let object = o.handle.and_then(|h| world.get(h));
                object.is_some_and(|o| o.simple.owner_player != 0)
            });
            owned.map(|(_, o)| o.id)
        });
        let distance = run.script.near_wanted().and_then(|object| {
            let world = core.session.as_deref()?.world_ref();
            let at = |id: u32| Some(world.get(world.find(id)?)?.engine.position);
            let (a, b) = (at(player_ship?)?, at(object)?);
            let along = [a.x - b.x, a.y - b.y, a.z - b.z].map(f64::from);
            Some(along.iter().map(|v| v * v).sum::<f64>().sqrt())
        });
        let player_flies = core.link.as_ref().zip(player_ship).is_some_and(|(l, id)| {
            let ship = l.receiver.objects.find(id, 1);
            ship.is_some_and(|(_, o)| o.handle.is_some())
        });
        let out = run.out.clone();
        let oracle_frame = core.frame;
        let frame_seconds = core.clock.last_step();
        let mut realtime = false;
        // The IClient log's frame is the new one from here on
        // (`OracleFrameNumber`, which the tick advances first): the calls the
        // script's lines make carry it. A resumed tick keeps its frame.
        if !resume && let Some(log) = core.link.as_mut().and_then(|l| l.receiver.log.as_mut()) {
            log.set_frame(run.script.frame().wrapping_add(1));
        }
        let mut parts = RequestParts {
            link: &mut core.link,
            knowledge_map: core.knowledge_map.as_ref(),
            session: &mut core.session,
            now: &mut *core.now,
            nn_screen_up: &mut core.nn_screen_up,
            cursor_drawn: &mut core.cursor_drawn,
            clock: &mut core.clock,
            multiplayer: core.multiplayer,
            scan_notice: &mut core.scan_notice,
            scan_notice_good: core.scan_notice_good,
            story_star: &mut core.story_star,
            nn_main_button: core.nn_main_button,
            nn_arrival_text: core.nn_arrival_text,
            space,
            hud_fires: &mut core.hud_fires,
            status_toggles: &mut core.status_toggles,
            services: &core.services,
            events: &core.events,
            location: (core.location.current_base, core.location.current_room),
            nn_voice_requests: &mut core.nn_voice_requests,
            rand: &mut core.location_parts.rand,
            ship_packages: &mut core.ship_packages,
            ship_trader_views: &mut core.ship_trader_views,
            panel_inputs: &core.panel_inputs,
            panel_sources: &mut core.panel_sources,
        };
        self.interface.with_oracle_device(&mut |ui, device| {
            let paused_after = &server_tick_paused;
            let mut serve = |ui: &mut Ui,
                             fx: Option<&mut dyn crate::fx_host::FxHost>,
                             request: Box<dyn std::any::Any>| {
                parts.serve(ui, fx, request);
                paused_after.set(parts.clock.server_tick_paused());
            };
            let mut host = ClientHost {
                device,
                out: &out,
                ui,
                pending_state: &mut *pending_state,
                keymap,
                events,
                fire: &mut *fire,
                rock: &mut *rock,
                nn_screen_up,
                in_transition,
                server_tick_paused: std::rc::Rc::clone(&server_tick_paused),
                gates: None,
                room_ship,
                serve: Some(&mut serve),
                room_view: room_view.clone(),
                obj_views: obj_views.clone(),
                contact_views: contact_views.clone(),
                contact_entries: contact_entries.clone(),
                layout: Some(&mut run.layout),
                frame: oracle_frame,
                player_ship,
                other_player,
                distance,
                player_flies,
                frame_seconds,
                realtime: &mut realtime,
            };
            if resume {
                run.script.resume_after_modal(&mut host);
            } else {
                run.script.frame_tick(&mut host);
            }
        });
        if realtime {
            core.clock.set_oracle_realtime();
        }
        // `OracleDestroyPending` (PT10): the `destroy` lines' labels to the
        // server, after the script and before the local server's tick, as
        // `OracleFrameTick` ends; -2 without a server (no Content.dll).
        for label in run.script.take_destroys() {
            let count = core
                .session
                .as_deref_mut()
                .map_or(-2, |s| s.oracle_destroy_label(&label));
            run.script.note_destroy(&label, count);
        }
        // `srand` (D1425), before anything of the frame draws.
        if let (Some(seed), Some(link)) = (run.script.take_seed(), core.link.as_mut()) {
            link.receiver.objects.rand.seed(seed);
        }
        let frame = run.script.frame();
        // `USER_EXIT_GAME`'s quit request (`G_bClientQuitRequested`).
        if std::mem::take(&mut self.core.events.borrow_mut().main.quit_requested) {
            self.core.quit_requested = true;
        }
        // The sounds' pause or resume the script's lines' requests asked
        // for.
        apply_sound_pauses(self);
        // A `USER_CANCEL` the script manager took.
        self.core.apply_script_events();
        // The HUD's commands the script's lines gave, where the
        // reference's handlers act on them.
        self.apply_hud_commands();
        if let Some(log) = self
            .core
            .link
            .as_mut()
            .and_then(|l| l.receiver.log.as_mut())
        {
            log.set_frame(frame);
        }
    }

    /// Port only (PT9/PT45): a frame that skips the local server's tick
    /// while no window that pauses it is in the tree (a mission pop-up that
    /// paused the game, the forced mission log, `NN_Exit`, `NN_LoadSave`,
    /// `NN_Preferences`, `NN_Pause`, `NN_Error`) writes
    /// one error line to the dump log (`FLSpew.txt`) with the pause depth,
    /// once until the tick runs again. Such a pause is never resumed, so
    /// the server stands still under a live HUD; nothing is resumed here.
    fn note_unexplained_pause(&mut self, skip: bool) {
        // The client timing's pause zeroes the frame times, so the server's
        // tick runs with no time to elapse: one error line per episode.
        let depth = self.core.clock.pause_depth();
        if depth == 0 {
            self.core.timing_pause_logged = false;
        } else if !self.core.timing_pause_logged {
            self.core.timing_pause_logged = true;
            neuron_core::diag::dump(
                neuron_core::diag::DumpFlags::ERROR,
                &format!(
                    "*** ERROR: a client frame runs with the timing paused (depth {depth}): \
                     no game time passes\n"
                ),
            );
        }
        if !skip {
            self.core.unexplained_pause_logged = false;
            return;
        }
        if self.core.unexplained_pause_logged {
            return;
        }
        let Some(ui) = self.interface.ui() else {
            return;
        };
        let pop_up = ui
            .find_by_name(crate::neuronet::mission_message::CLASS)
            .and_then(|id| {
                ui.widget::<crate::neuronet::mission_message::NeuroNetMissionMessage>(id)
            })
            .is_some_and(|w| w.paused_game);
        // The forced mission log (a failed mission's or the player's
        // death's) pauses the game under it, as the C++'s does.
        let mission_log = ui
            .find_by_name(crate::neuronet::story_star::CLASS)
            .and_then(|id| ui.widget::<crate::neuronet::story_star::NeuroNetStoryStar>(id))
            .is_some_and(|w| w.paused_game);
        let modal = [
            crate::neuronet::exit::CLASS,
            crate::neuronet::load_save::CLASS,
            crate::nn_preferences::CLASS,
            crate::neuronet::pause::CLASS,
            crate::neuronet::error::CLASS,
        ]
        .iter()
        .any(|class| ui.find_by_name(class).is_some());
        if pop_up || mission_log || modal {
            return;
        }
        self.core.unexplained_pause_logged = true;
        neuron_core::diag::dump(
            neuron_core::diag::DumpFlags::ERROR,
            &format!(
                "*** ERROR: the server's tick is paused (depth {}) with no pop-up or NeuroNet \
                 window open: the game stays frozen\n",
                self.core.clock.server_tick_pause_depth()
            ),
        );
    }

    /// The ship view's model of the player's ship, once per ship
    /// archetype: `ShipViewControl::LoadShip`'s mesh (the archetype's
    /// `DA_archetype` with its companion's material files), whose
    /// `HardpointSummary` names the inventory's hardpoint reads take, and
    /// the archetype's legal hardpoints. The model is not kept: the view's
    /// draw is D1143's. Without an engine the model has no hardpoints.
    fn load_ship_model(&mut self) {
        let arch = self
            .core
            .link
            .as_ref()
            .map_or(0, |l| l.receiver.player.ship_arch);
        if self.core.ship_model.ship_arch_id == arch {
            return;
        }
        self.core.ship_model = Rc::new(self.ship_model_of(arch));
    }

    /// The ship dealer's package requests ([`ClientRequest::ShipPackage`]):
    /// the package and its hull (`GoodList::find_by_id`; an unknown one
    /// answers nothing), the hull's ship archetype with its model (loaded
    /// once per archetype), the package's first addon list as rows and
    /// the hull's price in the current base's market, truncated.
    fn serve_ship_packages(&mut self) {
        let requests = std::mem::take(&mut self.core.ship_packages);
        for (window, good_id) in requests {
            let resolved = self.core.session.as_deref().and_then(|s| {
                let data = s.world_ref().data();
                let package = data.goods.find_by_id(good_id)?;
                let hull = data.goods.find_by_id(package.hull_good_id)?;
                let base = self.core.location.current_base;
                let market = self.core.location.market(base);
                let addons =
                    crate::neuronet::panel_sources::addon_rows(data, &package.addon_low, market);
                let price = market.map_or(0.0, |m| crate::base::market::price(m, hull.id));
                let ship = data.archetypes.ships.get(&hull.ship_arch_id);
                Some((
                    hull.ship_arch_id,
                    addons,
                    neuron_core::num::trunc_to_i32(f64::from(price)),
                    ship.map_or((0.0, -1, -1), |s| {
                        (s.hold_size, s.nanobot_limit, s.shield_battery_limit)
                    }),
                ))
            });
            let Some((arch, addons, hull_price, (hold_size, nanobot_limit, battery_limit))) =
                resolved
            else {
                continue;
            };
            let model = match self.core.ship_models.get(&arch) {
                Some(m) => Rc::clone(m),
                None => {
                    let m = Rc::new(self.ship_model_of(arch));
                    self.core.ship_models.insert(arch, Rc::clone(&m));
                    m
                }
            };
            let Some(ui) = self.interface.ui() else {
                return;
            };
            crate::neuronet::inventory::set_ship_package(
                ui,
                window,
                crate::neuronet::inventory::ShipPackage {
                    good_id,
                    ship_arch_id: arch,
                    model,
                    addons,
                    hull_price,
                    hold_size,
                    nanobot_limit,
                    battery_limit,
                },
            );
        }
    }

    /// The ship traders opened since the last step: the view's models of
    /// their rows' and the current ship's archetypes (loaded once per
    /// archetype, as the ship dealer's packages are), before a row can be
    /// picked.
    fn serve_ship_trader_views(&mut self) {
        for window in std::mem::take(&mut self.core.ship_trader_views) {
            let Some(archs) = self.interface.ui().and_then(|ui| {
                ui.widget::<crate::neuronet::ship_trader::NnShipTrader>(window)
                    .map(|t| t.input.ship_arch_ids())
            }) else {
                continue;
            };
            let models = self.ship_trader_models(&archs);
            if let Some(trader) = self
                .interface
                .ui()
                .and_then(|ui| ui.widget_mut::<crate::neuronet::ship_trader::NnShipTrader>(window))
            {
                trader.input.models = models;
            }
        }
    }

    /// The ship trader's view models of `archs`.
    fn ship_trader_models(
        &mut self,
        archs: &[u32],
    ) -> std::collections::BTreeMap<u32, Rc<crate::neuronet::ship_hardpoints::ShipModel>> {
        let mut out = std::collections::BTreeMap::new();
        for &arch in archs {
            let model = match self.core.ship_models.get(&arch) {
                Some(m) => Rc::clone(m),
                None => {
                    let m = Rc::new(self.ship_model_of(arch));
                    self.core.ship_models.insert(arch, Rc::clone(&m));
                    m
                }
            };
            out.insert(arch, model);
        }
        out
    }

    /// `ShipViewControl::LoadShip`'s model of the ship archetype `arch`
    /// (its `DA_archetype` with its companion's material files), loaded
    /// for its `HardpointSummary` names and destroyed, with the
    /// archetype's legal hardpoints; without an engine, no names.
    fn ship_model_of(&mut self, arch: u32) -> crate::neuronet::ship_hardpoints::ShipModel {
        let mut model = crate::neuronet::ship_hardpoints::ShipModel {
            ship_arch_id: arch,
            ..Default::default()
        };
        let mut mesh = None;
        let mut materials: Vec<Vec<u8>> = Vec::new();
        if let Some(data) = self.core.session.as_deref().map(|s| s.world_ref().data())
            && let Some(ship) = data.archetypes.ships.get(&arch)
        {
            model.legal = crate::neuronet::ship_hardpoints::legal_hardpoints(ship, &data.strings);
            model.attachments =
                std::rc::Rc::new(crate::neuronet::ship_hardpoints::ship_attachments(data));
            let root = &ship.eq_obj.root;
            mesh = Some(data.strings.get(root.da_archetype).to_vec());
            materials = root
                .material_paths
                .iter()
                .map(|&(p, _)| data.strings.get(p).to_vec())
                .collect();
        }
        model.mesh.clone_from(mesh.as_ref().unwrap_or(&Vec::new()));
        model.materials.clone_from(&materials);
        if let Some(mesh) = mesh {
            let names = &mut model.names;
            self.interface
                .with_ui_sound_and_instances(&mut |_, _, engine| {
                    let Some(engine) = engine else {
                        return;
                    };
                    let mut reports = game_sim::data::Reports::default();
                    let loaded = engine.load_instance(&mesh, None, &materials, None, &mut reports);
                    let Some(instance) = loaded.instance else {
                        return;
                    };
                    let summary = engine.hardpoints(Some(instance));
                    names.extend(summary.entries.into_iter().map(|e| e.name));
                    engine.destroy_instance(instance);
                });
        }
        model
    }

    /// `HUD_Receiver::Update`'s comm step (not while the local server's
    /// tick is skipped): the receiver's slots over the inboxes, the client's
    /// sound layer and the shared world; the `CommComplete`s sent.
    /// The NeuroNet's voice queue: the messages asked for since the last
    /// frame (`NnVoiceEnqueue`: the receiver's slot 69, the client's own),
    /// then `NnVoiceTick`, which the NeuroNet's main button runs each frame.
    fn update_nn_voice(&mut self) {
        let core = &mut self.core;
        let mut requests = std::mem::take(&mut core.nn_voice_requests);
        if let Some(link) = core.link.as_mut() {
            requests.append(&mut link.receiver.player.nn_voice_requests);
        }
        let letterbox = core.cinema.letterbox.visible();
        let player_ship = core.services.borrow().player_ship;
        let queue = &mut core.nn_voice;
        let preloads = &mut core.system_preloads;
        self.interface.with_sound(&mut |sound| {
            struct Host<'a> {
                sound: &'a mut dyn crate::audio::SoundCalls,
                letterbox: bool,
                player_ship: bool,
                preloads: &'a mut crate::system_preloads::SystemPreloads,
            }
            impl crate::nn_voice::NnVoiceHost for Host<'_> {
                fn letterbox(&self) -> bool {
                    self.letterbox
                }
                fn play_if_idle(
                    &mut self,
                    profile: u32,
                    msg: u32,
                    key_bit2: bool,
                ) -> Option<neuron_client::audio::client::SourceKey> {
                    self.sound.play_voice_line_if_idle(profile, msg, key_bit2)
                }
                fn finished(&self, source: neuron_client::audio::client::SourceKey) -> bool {
                    self.sound.source_finished(source)
                }
                fn release(&mut self, source: neuron_client::audio::client::SourceKey) {
                    self.sound.release_source(source);
                }
                fn preload(&mut self, profile: u32, msg: u32) {
                    if !self.sound.has_voice(profile) || !self.player_ship {
                        return;
                    }
                    if !self.preloads.has_voice_message(profile, msg) {
                        self.preloads.preload_voice(
                            profile,
                            msg,
                            &mut crate::system_preloads::SoundPreloads(&mut *self.sound),
                        );
                    }
                }
                fn set_category(
                    &mut self,
                    source: neuron_client::audio::client::SourceKey,
                    category: i32,
                ) {
                    self.sound.set_source_category(source, category);
                }
            }
            let mut host = Host {
                sound,
                letterbox,
                player_ship,
                preloads: &mut *preloads,
            };
            for &(msg, key_bit2) in &requests {
                queue.enqueue(&mut host, msg, key_bit2);
            }
            queue.tick(&mut host);
        });
    }

    fn update_comm(&mut self) {
        if self.skip_local_server_tick() {
            return;
        }
        let single_player = !self.core.multiplayer;
        let listener = self.core.sound_listener;
        let script_camera = self.core.script_camera;
        let (interface, core) = (&mut self.interface, &mut self.core);
        let Some(link) = core.link.as_mut() else {
            return;
        };
        let world = core.session.as_deref_mut().map(|s| &*s.world());
        let receiver = &mut link.receiver;
        let character = receiver.player.character_id;
        let player = receiver
            .objects
            .find(character, 1)
            .and_then(|(_, o)| o.handle)
            .and_then(|h| world.and_then(|w| w.get(h)))
            .map(|o| (character, o.engine.position));
        let mut completed = Vec::new();
        let mut dispatches = Vec::new();
        let lb_state = core.services.borrow().letterbox;
        // The comm's sound calls (the talking head's ducking) logged in the
        // oracle mode, as `with_client_sounds` logs the others (PT20).
        let frame = core.frame;
        let mut audio_log = core.oracle.as_mut().map(|r| &mut r.audio);
        let game = world.map(game_sim::object::World::data);
        let portraits = &mut core.portraits;
        let hints = std::mem::take(&mut receiver.player.comm_costume_hints);
        interface.with_ui_sound_and_instances(&mut |ui, sound, mut instances| {
            let Some(ui) = ui else {
                return;
            };
            let mut logged;
            let sound: &mut dyn SoundCalls = match audio_log.as_deref_mut() {
                Some(log) => {
                    logged = crate::audio::Logged {
                        inner: sound,
                        log,
                        frame,
                    };
                    &mut logged
                }
                None => sound,
            };
            let Some(node) = crate::hud::receiver::find(ui) else {
                return;
            };
            let Some(mut slots) = ui
                .widget_mut::<crate::hud::receiver::HudReceiver>(node)
                .map(|r| std::mem::take(&mut r.slots))
            else {
                return;
            };
            let dt = ui.frame_time as f32;
            let letterbox = ui.services.letterbox_visible();
            let dynamic_comm_head = ui.services.perf_option(b"USE_DYNAMIC_COMM_HEAD") > 0.0;
            let ui_sounds = {
                let catalog = |ids: u32| ui.ids_string(ids);
                let ids_text = |ids: u32| {
                    let Some(c) = ui.catalogs.as_deref() else {
                        return Vec::new();
                    };
                    let mut buffer = [0u16; 0x100];
                    let n = c.string_with_card_fallback_into(ids, &mut buffer);
                    buffer[..n].to_vec()
                };
                let mut host = crate::hud::comm::ClientComm {
                    sound: &mut *sound,
                    world,
                    objects: &receiver.objects,
                    player,
                    letterbox,
                    ui_sounds: Vec::new(),
                    ids: &catalog,
                    dynamic_comm_head,
                    listener,
                    script_camera,
                    ids_text: &ids_text,
                    dispatches: Vec::new(),
                    instances: instances.as_deref_mut().map(|i| i as _),
                    game,
                    portraits: &mut *portraits,
                };
                crate::hud::comm::preload_costumes(&mut host, &hints);
                completed = slots.update(&mut host, &mut receiver.player.comm, dt, single_player);
                dispatches = std::mem::take(&mut host.dispatches);
                std::mem::take(&mut host.ui_sounds)
            };
            for slot in ui_sounds {
                ui.services.play_or_rewind_ui_sound_slot(slot);
            }
            // `FCommChannel::WindowTick`'s layout of channel A's window.
            let channel = &slots.a.channel;
            let window = channel
                .window_layout_due
                .then_some((channel.window_open, channel.window_fraction));
            let caption_ops = std::mem::take(&mut slots.a.channel.caption_ops);
            slots.b.channel.caption_ops.clear();
            crate::hud::receiver::apply_caption(ui, node, caption_ops);
            if let Some(r) = ui.widget_mut::<crate::hud::receiver::HudReceiver>(node) {
                r.slots = slots;
            }
            if let Some((open, fraction)) = window {
                crate::hud::receiver::layout_window(ui, node, open, fraction);
            }
        });
        if let Some(run) = core.oracle.as_mut() {
            let lb = &core.cinema.letterbox;
            for r in &dispatches {
                run.layout.push(crate::oracle::audio::comm_dispatch_line(
                    core.frame, r, lb_state, lb.amount, lb.target,
                ));
            }
        }
        for c in completed {
            neuron_core::diag::play_trace::line(|| {
                format!(
                    "client CommComplete {:#x} -> {:#x}, line {:#x}, {:?}",
                    c.sender, c.receiver, c.msg, c.result
                )
            });
            link.send(ToServer::Client(
                game_sim::protocol::ClientMessage::CommComplete(c.packet()),
            ));
        }
    }

    /// `f` on the story star with the client's host; the mission-log
    /// blocks it asked to send are sent after. `None` without a link.
    fn with_story_host<R>(
        &mut self,
        f: impl FnOnce(&mut crate::story_star_model::StoryStar, &mut ClientStoryHost<'_>) -> R,
    ) -> Option<R> {
        self.core.link.as_ref()?;
        let single = !self.core.multiplayer;
        let (interface, core) = (&mut self.interface, &mut self.core);
        let mut host = ClientStoryHost {
            ui: interface.ui(),
            world: core.session.as_deref_mut().map(|s| s.world()),
            single,
            sends: Vec::new(),
        };
        let out = f(&mut core.story_star, &mut host);
        let sends = std::mem::take(&mut host.sends);
        drop(host);
        if let Some(link) = core.link.as_mut() {
            for data in sends {
                link.send(ToServer::Common(
                    game_sim::protocol::CommonMessage::SetMissionLog(
                        game_sim::protocol::common::SetMissionLog { data },
                    ),
                ));
            }
        }
        Some(out)
    }

    /// The story star's calls the receiver queued, in order:
    /// `StoryStarLoadHistory` for a mission-log block,
    /// `StoryStarOnMissionMessage` for a mission message (its mission log
    /// brought up for types 0 and 5).
    fn apply_story_events(&mut self) {
        let Some(link) = self.core.link.as_mut() else {
            return;
        };
        let events = std::mem::take(&mut link.receiver.player.story_events);
        for event in events {
            match event {
                crate::receiver::StoryEvent::LoadHistory(data) => {
                    self.core.story_star.load_history(&data);
                }
                crate::receiver::StoryEvent::Message(text, kind) => {
                    let open = self
                        .with_story_host(|star, host| star.on_mission_message(&text, kind, host));
                    if open == Some(crate::story_star_model::MissionLogOpen::Open) {
                        self.open_mission_log();
                    }
                }
                // `BestPathObjectivesChanged`'s requests.
                crate::receiver::StoryEvent::Reset => {
                    let _ = self.with_story_host(|star, host| star.reset(host));
                }
                crate::receiver::StoryEvent::AddHistory(marker) => {
                    let _ =
                        self.with_story_host(|star, host| star.add_history(Some(&marker), host));
                }
                crate::receiver::StoryEvent::PushPending(marker) => {
                    let _ = self.with_story_host(|star, host| star.push_pending(&marker, host));
                }
                crate::receiver::StoryEvent::RankUp(rank) => {
                    self.core.story_star.set_rank_up(rank);
                }
            }
        }
    }

    /// `StoryStarOnMissionMessage`'s end for types 0 and 5: in multiplayer
    /// with a control holding the mouse, the bar opens the log on its own
    /// later (`SetForceMissionLog`) with the cursor drawn; otherwise the
    /// letterbox goes (`SetLetterboxTarget(0, 3)`), the arrow cursor is
    /// drawn, an open story star goes with the bar's panel reset, the bar
    /// forces the mission log and the mission-log command is posted
    /// (`HudPostCommand(0x67)`) with `G_bNnScreenUp` down around it and up
    /// after.
    fn open_mission_log(&mut self) {
        let multiplayer = self.core.multiplayer;
        let Some(ui) = self.interface.ui() else {
            return;
        };
        let bar = ui.find_by_name(crate::neuronet::main_button::CLASS);
        let force = |ui: &mut Ui| {
            if let Some(b) =
                bar.and_then(|b| ui.widget_mut::<crate::neuronet::main_button::NnMainButton>(b))
            {
                b.force_mission_log = true;
            }
        };
        if multiplayer && ui.any_captured() {
            force(ui);
            ui.cursor_drawn = true;
            self.core.cursor_drawn = true;
            return;
        }
        let opaque = self.core.cinema.fade.opaque();
        self.core.cinema.letterbox.set_target(0.0, 3.0, opaque);
        ui.cursor_drawn = true;
        self.core.cursor_drawn = true;
        ui.set_mouse_cursor(b"Arrow", false);
        if let Some(star) = ui.find_by_name(crate::neuronet::story_star::CLASS) {
            ui.reparent(star, None);
            ui.delete_tree(star);
            crate::neuronet::main_button::reset_panel(ui);
        }
        force(ui);
        self.post_mission_log();
    }

    /// `NN_MainButton::Update`'s first step: in multiplayer a forced
    /// mission log opens as soon as no panel is open and the server's tick
    /// runs, with the letterbox gone and the arrow cursor drawn. A control
    /// held the mouse when the message came, or a panel was still sliding.
    fn open_forced_mission_log(&mut self) {
        if !self.core.multiplayer {
            return;
        }
        let Some(ui) = self.interface.ui() else {
            return;
        };
        if !crate::neuronet::main_button::force_mission_log(ui) {
            return;
        }
        let bar = ui.find_by_name(crate::neuronet::main_button::CLASS);
        if crate::neuronet::main_button::has_active_panel(ui, bar)
            || ui.services.server_tick_paused()
        {
            return;
        }
        let opaque = self.core.cinema.fade.opaque();
        self.core.cinema.letterbox.set_target(0.0, 3.0, opaque);
        ui.cursor_drawn = true;
        self.core.cursor_drawn = true;
        ui.set_mouse_cursor(b"Arrow", false);
        self.post_mission_log();
    }

    /// The mission-log command (0x67) with `G_bNnScreenUp` down around it
    /// and up after.
    fn post_mission_log(&mut self) {
        let Some(ui) = self.interface.ui() else {
            return;
        };
        let bar = ui.find_by_name(crate::neuronet::main_button::CLASS);
        // `G_bNnScreenUp = false` around the post: the client's flag, the
        // bar's copy of it (its gates) and the services'; raised again
        // after, as the reference's global is.
        let set_screen_up = |ui: &mut Ui, up: bool| {
            let gates = crate::neuronet::main_button::gates(ui, bar);
            crate::neuronet::main_button::set_gates(
                ui,
                bar,
                crate::neuronet::main_button::BarGates {
                    nn_screen_up: up,
                    ..gates
                },
            );
        };
        set_screen_up(ui, false);
        self.core.services.borrow_mut().nn_screen_up = false;
        self.core.nn_screen_up = false;
        // `HudPostCommand(0x67, 0)`, its handlers' requests served as they
        // return (decision O70).
        let events = Rc::clone(&self.core.events);
        let mut parts = self.core.request_parts();
        crate::hud_events::post_command(
            ui,
            &events,
            0x67,
            false,
            Some(&mut |ui: &mut Ui, request| parts.serve(ui, None, request)),
        );
        set_screen_up(ui, true);
        self.core.services.borrow_mut().nn_screen_up = true;
        self.core.nn_screen_up = true;
    }

    /// `NnMissionMessagePopUp` for each pop-up the receiver queued: the
    /// NeuroNet bar's panel reset, the open message deleted (`NnMissionMessageDestroy`), then the window
    /// over the pop-up; its `Create` raises `G_bNnScreenUp` and the
    /// cursor flag, and in space pauses the server's tick
    /// (`NnModalPauseGame`). The player counts as docked while the client
    /// is in a base (`IsPlayerDockedbaseline`).
    fn open_pop_ups(&mut self) {
        let Some(link) = self.core.link.as_mut() else {
            return;
        };
        let stats = std::mem::take(&mut link.receiver.player.player_stats);
        if !stats.is_empty()
            && let Some(ui) = self.interface.ui()
        {
            crate::neuronet::player_info::deliver_player_stats(ui, &stats);
        }
        let Some(link) = self.core.link.as_mut() else {
            return;
        };
        let pop_ups = std::mem::take(&mut link.receiver.player.pop_ups);
        let scans = std::mem::take(&mut link.receiver.player.scan_notices);
        for (scanner, good) in scans {
            self.open_scan_notice(scanner, good);
        }
        for (title, text, buttons) in pop_ups {
            if let Some(ui) = self.interface.ui() {
                crate::neuronet::main_button::reset_panel(ui);
            }
            self.destroy_mission_message();
            let docked = self.core.location.current_base != 0;
            let Some(ui) = self.interface.ui() else {
                continue;
            };
            let window =
                mission_message::NeuroNetMissionMessage::pop_up(title, text, buttons, docked);
            let Some(id) = mission_message::open(ui, window) else {
                continue;
            };
            let paused = ui
                .widget::<mission_message::NeuroNetMissionMessage>(id)
                .is_some_and(|w| w.paused_game);
            self.core.nn_screen_up = true;
            self.core.cursor_drawn = true;
            if paused {
                // `PauseAllClientSounds` when it is the first pause.
                if let Some(sounds) = self.core.clock.set_server_tick_pause_logged(
                    true,
                    !self.core.multiplayer,
                    "a mission pop-up",
                ) {
                    self.core.services.borrow_mut().push_pause(sounds);
                }
                self.core.sync_server_tick_pause();
                apply_sound_pauses(self);
            }
        }
    }

    /// `SendServerGFMissionVendorAcceptance`'s
    /// `NN_MissionVendor::OnAcceptResult`: each answer the deliveries
    /// left, in order, for the open mission vendor.
    fn apply_vendor_acceptance(&mut self) {
        let results = self
            .core
            .link
            .as_mut()
            .map(|l| std::mem::take(&mut l.receiver.location.vendor_acceptances))
            .unwrap_or_default();
        if results.is_empty() {
            return;
        }
        if let Some(ui) = self.interface.ui() {
            for result in &results {
                crate::neuronet::mission_vendor::on_accept_result(ui, result);
            }
        }
    }

    /// `NnMissionMessageShowScanNotice(scanner, good)`: the count of the
    /// good in the player's first item of it (`Arch2Good` of each item's
    /// archetype, 0 without one) into mad-lib 0x51e {the good, ids 0x3ca,
    /// the count, ids 0x3cb}; the open message deleted; the notice opened
    /// with the scanner's pilot name for its title when the scanner is a
    /// ship (`GetShipPilotName`, its vibe's display name).
    fn open_scan_notice(&mut self, scanner: u32, good: u32) {
        let core = &mut self.core;
        let (Some(link), Some(session)) = (core.link.as_ref(), core.session.as_deref_mut()) else {
            return;
        };
        let world = session.world();
        let count = link
            .receiver
            .player
            .equipment
            .iter()
            .find(|e| world.data().goods.arch_to_good(e.arch_id) == good)
            .map_or(0, |e| e.count);
        let mut text = FmtStr::new(0x51e);
        text.append_good(good);
        text.append_string(0x3ca);
        text.append_int(count.cast_unsigned());
        text.append_string(0x3cb);
        let pilot = link
            .receiver
            .objects
            .find(scanner, 0)
            .and_then(|(_, o)| o.handle)
            .and_then(|h| world.get(h))
            .filter(|o| o.is(game_sim::object::class::SHIP))
            .and_then(|o| o.as_equipped().map(|e| e.vibe))
            .and_then(|vibe| crate::hud::target_view::vibe_names(world, vibe))
            .map(|n| n.display_name);
        self.destroy_mission_message();
        let Some(ui) = self.interface.ui() else {
            return;
        };
        let window = mission_message::NeuroNetMissionMessage::scan_notice(text, pilot);
        if mission_message::open(ui, window).is_some() {
            self.core.scan_notice = Some(scanner);
            self.core.scan_notice_good = good;
        }
    }

    /// The scan notice's scanner as its `Update` tests it, before the
    /// interface's update: found, a simple object, the player's ship
    /// there, and not hostile to the player (`GetAttitudeClass != -1`).
    fn refresh_scan_notice(&mut self) {
        let Some(scanner) = self.core.scan_notice else {
            return;
        };
        let core = &mut self.core;
        let ok = match (core.link.as_ref(), core.session.as_deref_mut()) {
            (Some(link), Some(session)) => {
                let world = session.world();
                let objects = &link.receiver.objects;
                let handle = |id: u32| objects.find(id, 0).and_then(|(_, o)| o.handle);
                let player = handle(link.receiver.player.character_id);
                handle(scanner)
                    .filter(|&h| {
                        world
                            .get(h)
                            .is_some_and(|o| o.is(game_sim::object::class::SIMPLE))
                    })
                    .is_some_and(|h| {
                        player.is_some()
                            && crate::hud::contact_list::source::attitude_class(world, h, player)
                                != -1
                    })
            }
            _ => false,
        };
        let Some(ui) = self.interface.ui() else {
            return;
        };
        let Some(id) = mission_message::find(ui) else {
            self.core.scan_notice = None;
            return;
        };
        if let Some(w) = ui.widget_mut::<mission_message::NeuroNetMissionMessage>(id) {
            w.scanner_ok = ok;
        }
    }

    /// `NnMissionMessageDestroy`: with a window, `G_bNnScreenUp` down and
    /// the window deleted.
    fn destroy_mission_message(&mut self) {
        let Some(id) = self.interface.ui().and_then(|ui| mission_message::find(ui)) else {
            return;
        };
        self.core.nn_screen_up = false;
        self.delete_mission_message(id);
    }

    /// `Win3DDeleteTree` of the mission message with its destructor's
    /// resume ([`RequestParts::delete_mission_message`]).
    fn delete_mission_message(&mut self, id: NodeId) {
        let Some(ui) = self.interface.ui() else {
            return;
        };
        self.core.request_parts().delete_mission_message(ui, id);
    }

    /// The HUD's commands that reach the player's ship applied in single
    /// player's shared world, their packets sent (`hud::apply_commands`).
    fn apply_hud_commands(&mut self) {
        let core = &mut self.core;
        // The panels' `SetGameSessionFlags` calls, in order: the client's
        // word and each new word sent to the server.
        core.apply_knowledge_reveals();
        let writes = std::mem::take(&mut core.services.borrow_mut().session_writes);
        if let Some(link) = core.link.as_mut() {
            let packets = crate::session_flags::apply_writes(
                &mut link.receiver.player.session_flags,
                &writes,
            );
            for packet in packets {
                link.send(ToServer::Common(
                    game_sim::protocol::CommonMessage::SetInterfaceState(packet),
                ));
            }
        }
        // The status panel's mouse-flight latches as its update left them.
        if let Some(latches) = self.interface.ui().and_then(crate::hud::status_latches) {
            core.status_latches = latches;
        }
        let (Some(ui), Some(session), Some(link)) = (
            self.interface.ui(),
            core.session.as_deref_mut(),
            core.link.as_mut(),
        ) else {
            return;
        };
        // The group left (`HandleInviteMessage`'s 7): a ship in formation
        // takes the free flight's maneuver.
        if std::mem::take(&mut core.chat.borrow_mut().left_group) {
            let player = link.receiver.player.character_id;
            let world = session.world();
            let formation = world
                .find(player)
                .and_then(|ship| world.behavior_manager(ship))
                .is_some_and(|m| m.state.behavior == 10);
            if formation {
                crate::hud::maneuvers::request(ui, 0x13);
            }
        }
        let ship = link
            .receiver
            .objects
            .find(link.receiver.player.character_id, 1)
            .and_then(|(_, o)| o.handle);
        // The contact list's waypoint rows clicked this frame target their
        // objects before the commands act, as the reference's click does
        // at once (PT65).
        {
            let system = crate::space_state::player_system(link);
            let player = &mut link.receiver.player;
            let mut host = crate::hud::waypoint::WorldWaypointHost {
                world: session.world(),
                objects: &mut link.receiver.objects,
                ship,
                system,
                route: crate::hud::waypoint::WaypointRoute {
                    waypoints: &mut player.waypoints,
                    best_paths: &player.best_paths,
                    resolver: &mut player.base_resolver,
                },
                paused: core.clock.skip_local_server_tick(!core.multiplayer),
                packets: Vec::new(),
                voices: 0,
            };
            crate::hud::waypoint::apply_row_selections(ui, &mut host);
            let (packets, voices) = (std::mem::take(&mut host.packets), host.voices);
            if !packets.is_empty() {
                crate::hud::target::refresh_labels(ui);
            }
            for message in packets {
                link.send(message);
            }
            for _ in 0..voices {
                core.nn_voice_requests
                    .push((neuron_core::id::create_id(b"objective_reached"), false));
            }
        }
        let player = &mut link.receiver.player;
        let messages = crate::hud::apply_commands(
            ui,
            session.world(),
            ship,
            crate::hud::PlayerCommandState {
                groups: &mut player.weapon_groups,
                equipment: &player.equipment,
                ship_arch: player.ship_arch,
                single_player: link.receiver.single_player,
                credits: player.credits,
                objects: Some(&link.receiver.objects),
                fires: &mut core.hud_fires,
                voices: &mut core.nn_voice_requests,
                toggles: &mut core.status_toggles,
                hud_request: &mut player.hud_request,
                panel_inputs: Some(&core.panel_inputs),
            },
        );
        for message in messages {
            link.send(message);
        }
    }
}

/// What the main command handler reads when `USER_PAUSE` reaches it,
/// from the keys or the oracle's script: `NnPauseOpen`'s gates (no
/// NeuroNet screen up, the server tick not held, no location in
/// transition, and with the cursor drawn a docked player or a player
/// object) and the pause menu's input ([`ClientCore::pause_input`]),
/// refreshed at the start of every frame, the oracle's or not.
fn refresh_pause_gates<I: Interface, C: Clock>(cx: &mut ClientContext<'_, I, C>) {
    let (paused, cursor_drawn, player_ship) =
        cx.interface.ui().map_or((false, false, false), |ui| {
            (
                ui.services.server_tick_paused(),
                ui.cursor_drawn,
                ui.services.player_ship(),
            )
        });
    let core = &mut cx.core;
    // `IsPlayerDockedbaseline`: the player's base, not the location's,
    // which is the intro's room under the main menu (PT186).
    let docked = core.player_base_id() & 0x3fff_ffff != 0;
    let pause = core.pause_input();
    let mut events = core.events.borrow_mut();
    events.main.pause_gates_open = !core.nn_screen_up
        && !paused
        && !core.location.in_transition
        && (!cursor_drawn || docked || player_ship);
    events.main.pause = pause;
}

impl<I: Interface, C: Clock> ClientContext<'_, I, C> {
    /// A frame of `NnErrorRunModal(ids, false, nullptr)`'s loop for a box a
    /// page raised ([`crate::neuronet::error::run_modal`]): the interface
    /// updated and drawn, with no state update and nothing asked of the
    /// server. True while the box is up.
    fn page_box_frame(&mut self, dt: f64) -> bool {
        if !self
            .interface
            .ui()
            .is_some_and(|ui| crate::neuronet::error::modal_up(ui))
        {
            return false;
        }
        self.update_interface(dt);
        self.core.skip_frame_draw = false;
        true
    }

    /// A frame of `WaitForServerResponse` in multiplayer: the network's
    /// messages delivered, a look at the wait and, while it goes on, the
    /// interface's update. False when the client waits for nothing.
    fn remote_wait_frame(&mut self, dt: f64) -> bool {
        use crate::neuronet::network_operation;
        let core = &mut self.core;
        let Some(wait) = core.remote_wait else {
            return false;
        };
        if let (Some(link), Some(session)) = (core.link.as_mut(), core.session.as_deref_mut()) {
            link.deliver_all(Some(session.world()));
        }
        let now = (core.now)();
        let ui = self.interface.ui();
        let window_up = ui
            .as_deref()
            .is_some_and(|ui| network_operation::find(ui).is_some());
        let step = core
            .link
            .as_ref()
            .map_or(WaitStep::Done(0), |link| wait.step(link, window_up, now));
        match step {
            WaitStep::Wait => {}
            WaitStep::OpenWindow => {
                if let Some(ui) = ui {
                    network_operation::close_blocking(ui);
                    let _ = network_operation::open(ui, network_operation::IDS_WAITING);
                }
                core.remote_wait = Some(RemoteWait {
                    window: true,
                    ..wait
                });
            }
            WaitStep::Done(result) => {
                if let Some(ui) = ui {
                    network_operation::close_blocking(ui);
                    network_operation::close(ui);
                }
                core.remote_wait = None;
                core.finish_wait(wait.kind, result);
                return false;
            }
        }
        self.update_interface(dt);
        self.core.skip_frame_draw = false;
        true
    }
}

impl<I: Interface, C: Clock> FrameHost for ClientContext<'_, I, C> {
    /// The frame counted (D1400's frames), then the oracle's dumps and
    /// script, which see the interface; the IClient log takes the frame.
    fn oracle_frame_tick(&mut self, space: Option<&mut space_state::SpaceApp>) {
        self.oracle_tick(space, false);
    }
    /// `OracleFrameTick` going on after the call of a line that raised a
    /// prompt's modal loop has returned: the line's record, then the frame's
    /// remaining lines, with no new frame.
    fn oracle_resume(&mut self, space: Option<&mut space_state::SpaceApp>) {
        self.oracle_tick(space, true);
    }
    /// `PumpWhilePromptUp`'s test: an entry point's prompt is up.
    fn prompt_modal(&mut self) -> bool {
        self.interface
            .ui()
            .is_some_and(|ui| crate::neuronet::prompt::modal_running(ui))
    }
    /// A prompt that answered closes and returns into its caller.
    fn finish_prompt(&mut self) {
        if let Some(ui) = self.interface.ui() {
            crate::neuronet::prompt::finish_modal(ui);
        }
    }
    fn take_pending_state(&mut self) -> Option<i32> {
        self.core.pending_state.take().map(u32::cast_signed)
    }
    /// The particle commands the frame's sequences queued, applied to the
    /// engine's effects before the frame is drawn.
    fn end_client_frame(&mut self) {
        // The frame's click and sequence trace (`gfseq`, `navclick`), dropped
        // without the oracle.
        let trace = crate::oracle::trace::take_lines();
        if let Some(run) = self.core.oracle.as_mut() {
            run.layout.extend(trace);
        }
        let sequences = &self.core.location_parts.sequences;
        let commands = std::mem::take(&mut *sequences.psys.borrow_mut());
        let effects = (!commands.is_empty()).then(|| self.core.weapon_data().effects);
        let runner = &mut self.core.script_psys;
        let serials = &self.core.location_parts.sequences.psys_draws;
        let mut commands = Some(commands);
        self.interface.with_script_psys(&mut |mut engine| {
            if let (Some(commands), Some(effects)) = (commands.take(), &effects) {
                runner.apply(
                    commands,
                    effects,
                    match engine.as_mut() {
                        Some(engine) => Some(&mut **engine),
                        None => None,
                    },
                );
            }
            if let Some(engine) = engine {
                engine.set_draws(runner.draws(serials));
            }
        });
    }
    fn take_queued_load(&mut self) -> Option<(Vec<u8>, bool)> {
        let (id, auto_save, fade) = self.core.services.borrow_mut().queued_load.take()?;
        // `LoadSave`'s `FadeIn(true)` after the queue and the close.
        if fade {
            self.core.cinema.fade.fade_in(true);
        }
        Some((id, auto_save))
    }
    fn skip_local_server_tick(&self) -> bool {
        self.core
            .clock
            .skip_local_server_tick(!self.core.multiplayer)
    }
    fn update_global_time(&mut self, dt: f64) {
        self.core.frame_dt = dt;
        self.core.clock.update_global_time(dt);
        // One process-wide clock in the reference: the objects read the same
        // global time, the shared world's in single player and the client's
        // own world's in multiplayer (PT131).
        if let Some(session) = self.core.session.as_deref_mut() {
            session.world().update_global_time(dt);
        }
    }
    fn single_player(&self) -> bool {
        !self.core.multiplayer
    }
    fn server(&self) -> Option<u64> {
        self.core.session.as_ref().map(|_| self.core.server_count)
    }
    fn server_disconnected(&self) -> bool {
        self.core
            .link
            .as_ref()
            .is_some_and(|l| l.receiver.login.server_disconnected)
    }
    fn server_connected(&self) -> bool {
        self.core
            .link
            .as_ref()
            .is_some_and(|l| l.receiver.login.server_connected)
    }
    fn clear_server_flags(&mut self) {
        if let Some(link) = self.core.link.as_mut() {
            link.receiver.login.server_disconnected = false;
            link.receiver.login.server_connected = false;
        }
    }
    /// `NnErrorRunModal(ids, update_server, nullptr)`: the box, whose frames
    /// [`Self::modal_frame`] runs. True: the frame waits for it.
    fn run_error_modal(&mut self, ids: u32, update_server: bool) -> bool {
        self.core.pending_error = Some(PendingError {
            ids,
            text: None,
            opened: false,
            lost: !update_server,
        });
        true
    }
    /// `NnErrorRunModal(ids, true, nullptr)`'s loop for a failed connect or
    /// login (record 0009 point 5): the first frame opens the box; while it
    /// is up each frame pumps the server ([`session::tick_modal_server`],
    /// no elapsed time), updates the interface and draws it, with no state
    /// update; once it has closed the connection is shut down
    /// (`ShutdownServerConnection`) and the frame goes on. The box of a lost
    /// connection asks nothing of the server and leaves the shutdown to the
    /// frame.
    fn modal_frame(&mut self, dt: f64) -> bool {
        if self.remote_wait_frame(dt) {
            return true;
        }
        let Some(pending) = self.core.pending_error else {
            return self.page_box_frame(dt);
        };
        if !pending.opened {
            let opened = self
                .interface
                .ui()
                .and_then(|ui| match pending.text {
                    Some(text) => crate::neuronet::error::open_message(ui, text.as_bytes()),
                    None => crate::neuronet::error::open(ui, pending.ids, None),
                })
                .is_some();
            self.core.pending_error = opened.then_some(PendingError {
                opened: true,
                ..pending
            });
        }
        let up = self.core.pending_error.is_some()
            && self
                .interface
                .ui()
                .is_some_and(|ui| crate::neuronet::error::find(ui).is_some());
        if !up {
            self.core.pending_error = None;
            if !pending.lost {
                self.core.shutdown_server_connection();
            } else if let Some(link) = self.core.link.as_mut() {
                link.receiver.login.server_connected = false;
            }
            return false;
        }
        let core = &mut self.core;
        if !pending.lost
            && let Some(link) = core.link.as_mut()
        {
            session::tick_modal_server(core.session.as_deref_mut(), true, |s| {
                link.deliver_all(Some(s.world()));
            });
        }
        self.update_interface(dt);
        self.core.skip_frame_draw = false;
        true
    }
    fn server_select_active(&self) -> bool {
        self.core.server_select_active
    }
    fn set_intro_mode_request(&mut self, mode: i32) {
        self.core.intro_mode_request = mode;
    }
    /// `Win3DUpdateAll(dt)`, with the frame's precision handed to the
    /// intro's column first.
    fn update_interface(&mut self, dt: f64) {
        let single = self.core.single_precision();
        // The services answer the options as the preferences left them.
        {
            let mut state = self.core.services.borrow_mut();
            if let Some(perf) = state.perf.as_mut()
                && *perf != self.core.preferences.perf
            {
                perf.clone_from(&self.core.preferences.perf);
            }
            state.nn_screen_up = self.core.nn_screen_up;
            state.location_in_transition = self.core.location.in_transition;
            // `IsLetterboxVisible`: the cinema's bars as they stand, in
            // any state (the space frame refreshes it after its own
            // update too); a base entered after a letterboxed space scene
            // has none (PT3).
            state.letterbox = self.core.cinema.letterbox.visible();
            // `GetPlayerBaseId() & 0x3fffffff`: the selected character's
            // base (`G_PlayerBaseId`, written at the character select only).
            state.docked = self
                .core
                .link
                .as_ref()
                .and_then(|l| l.receiver.login.selected.as_ref())
                .is_some_and(|r| r.base_id & 0x3fff_ffff != 0);
        }
        // The perf options' sound applies, once their applied values
        // changed (D524).
        let perf_sound = self.core.preferences.perf.sound();
        if self.core.perf_sound != Some(perf_sound) {
            self.interface.apply_perf_sound(&perf_sound);
            self.core.perf_sound = Some(perf_sound);
        }
        // `BindClientBackgroundMusic` as the preferences' music slider asks
        // it.
        let mut bound = false;
        self.interface
            .with_sound(&mut |s| bound = s.background_music_bound());
        self.core.services.borrow_mut().background_music_bound = bound;
        // The names a format string's values stand for, once per server.
        if self.core.fmt_names_server != Some(self.core.server_count) {
            let table = self.core.session.as_deref_mut().map(|s| {
                std::rc::Rc::new(crate::client_services::FmtNameTable::from_data(
                    s.world().data(),
                ))
            });
            if table.is_some() {
                self.core.fmt_names_server = Some(self.core.server_count);
            }
            self.core.services.borrow_mut().fmt_names = table;
        }
        // The reputation instances' names as the formats ask them.
        self.core.sync_rep_names();
        // `ShouldSkipLocalServerTick` as the windows ask it.
        self.core.sync_server_tick_pause();
        // And the game options as the engine holds them (`GetGameOption`).
        {
            let options = neuron_client::engine::options::GameOptions {
                values: std::array::from_fn(|i| self.interface.game_option(i as u32)),
            };
            let mut state = self.core.services.borrow_mut();
            if state.game_options.as_ref() != Some(&options) {
                state.game_options = Some(options);
            }
        }
        let Some(ui) = self.interface.ui() else {
            return;
        };
        if let Some(column) = self
            .core
            .menu_column
            .and_then(|c| ui.widget_mut::<TypeSelect>(c))
        {
            column.single_precision = single;
        }
        // The dealers' purchases since the last update, before the
        // windows read the market and the money.
        self.core.apply_dealer_buys();
        self.core.apply_equip_changes();
        self.load_ship_model();
        self.serve_ship_packages();
        self.serve_ship_trader_views();
        let Some(ui) = self.interface.ui() else {
            return;
        };
        self.core.sync_chat(ui);
        self.core.sync_trade(ui);
        self.core.sync_bar(ui);
        self.open_forced_mission_log();
        self.refresh_scan_notice();
        let Some(ui) = self.interface.ui() else {
            return;
        };
        // The pause menu's options row: the in-game preferences window with
        // the client's context, before the update that first runs it.
        if std::mem::take(&mut self.core.services.borrow_mut().open_preferences) {
            let context = self.core.preferences_context();
            let _ = crate::nn_preferences::open_in_game(ui, context);
        }
        let mut parts = self.core.request_parts();
        ui.update_all_serving(dt, &mut |ui, request| parts.serve(ui, None, request));
        apply_sound_pauses(self);
        self.core.send_chat();
        if let Some(ui) = self.interface.ui() {
            self.core.send_trade(ui);
        }
        // The mode a window left for the menu.
        let mode = self.core.services.borrow_mut().intro_mode_request.take();
        if let Some(mode) = mode {
            self.core.intro_mode_request = mode;
        }
        // A window's `SetClientQuitRequested(true)` (the forced mission
        // log's main menu), served in the update or the dispatch before it.
        if std::mem::take(&mut self.core.services.borrow_mut().quit_requested) {
            self.core.quit_requested = true;
        }
        // `USER_EXIT_GAME`'s (`G_bClientQuitRequested`: the pause menu's and
        // the save window's main menu), from a key, a click or the update.
        // The oracle's tick takes a script line's before this.
        if std::mem::take(&mut self.core.events.borrow_mut().main.quit_requested) {
            self.core.quit_requested = true;
        }
        let Some(ui) = self.interface.ui() else {
            return;
        };
        let load_started = self.core.serve_load_game_page(ui);
        self.core.serve_in_game_preferences(ui);
        self.core.preferences_window = ui.find_by_name(PREFERENCES_NAME).is_some();
        // The page's `LoadingScreenStart`: its frame drawn as the update
        // returns.
        if load_started {
            let now = (self.core.now)();
            self.core.loading_screen.start(&mut self.interface, now);
        }
        // The HUD's commands the interface's keys and clicks gave.
        self.apply_hud_commands();
        // `HUD_Receiver::Update`'s comm slots.
        self.update_comm();
        self.update_nn_voice();
        // The comm's UI sounds, queued after the drain above.
        apply_sound_pauses(self);
    }
    fn tick_local_server(&mut self, dt: f32, mut space: Option<&mut space_state::SpaceApp>) {
        let skip = self.skip_local_server_tick();
        self.note_unexplained_pause(skip);
        let single = self.core.single_precision();
        // The windows' calls on the Gf ship, made in the interface update.
        run_gf_ship_calls(self);
        let core = &mut self.core;
        if let Some(session) = core.session.as_deref_mut() {
            session.set_single_precision(single);
        }
        let Some(link) = core.link.as_mut() else {
            return;
        };
        let options = crate::effect_spawn::SpawnOptions {
            effects: self
                .interface
                .game_option(crate::space_effects::OPT_EFFECTS)
                != 0,
            particles: self
                .interface
                .game_option(crate::space_effects::OPT_PARTICLES)
                != 0,
        };
        let interface = &mut self.interface;
        session::deliver_to_client(core.session.as_deref_mut(), skip, |s| {
            // `HandlePacket`'s handlers draw inside the delivery, before the
            // server's frame, each before the next message's: the shots
            // (`slot_34`), the deaths, the munitions and the fuses.
            let single_player = s.single_player();
            if let Some(app) = space.as_deref_mut() {
                app.hud_views = hud_views(interface.ui(), app.closed_views);
            }
            link.deliver_each(Some(s.world()), |link, world| {
                if let (Some(app), Some(world)) = (space.as_deref_mut(), world) {
                    interface.with_fx(&mut |fx| {
                        space_state::delivered(
                            app,
                            link,
                            world,
                            space_state::WeaponsFrame { options, fx },
                            single_player,
                        );
                    });
                }
            });
            // `HUD_Maneuvers::OnResult` runs inside the delivery of its
            // `RequestReturned` (the player's ship's request callback): its
            // `SetManeuver` goes before the server's frame, as the
            // reference's RPC pump sends it (PT63).
            if !link.receiver.player.hud_request.answers.is_empty()
                && let Some(ui) = interface.ui()
            {
                let ship = link
                    .receiver
                    .objects
                    .find(link.receiver.player.character_id, 1)
                    .and_then(|(_, o)| o.handle);
                let packets = crate::hud::apply_request_answers(
                    ui,
                    s.world(),
                    ship,
                    &mut link.receiver.player.hud_request,
                );
                for message in packets {
                    link.send(message);
                }
            }
            // What waited for a camera, and the doors the delivery moved.
            if let Some(app) = space.as_deref_mut() {
                interface.with_fx(&mut |fx| {
                    space_state::delivered(
                        app,
                        link,
                        s.world(),
                        space_state::WeaponsFrame { options, fx },
                        single_player,
                    );
                });
            }
        });
        // The delivery's calls on the Gf ship, which draw from the shared
        // `rand` before the server's frame does.
        run_gf_ship_calls(self);
        let core = &mut self.core;
        let Some(link) = core.link.as_mut() else {
            return;
        };
        let interface = &mut self.interface;
        session::run_local_server(core.session.as_deref_mut(), skip, dt, |s| {
            if let Some(app) = space.as_deref_mut() {
                interface.with_fx(&mut |fx| {
                    let weapons = space_state::WeaponsFrame { options, fx };
                    space_state::server_pumped(app, link, s.world(), weapons);
                });
            }
        });
        // The doors the server's frame moved, in single player the solars'.
        // Without a space state no one hears them.
        if let Some(s) = core.session.as_deref_mut() {
            if let Some(app) = space {
                interface.with_fx(&mut |fx| {
                    let weapons = space_state::WeaponsFrame { options, fx };
                    space_state::hear_doors(app, link, s.world(), weapons);
                });
            } else {
                let _ = s.world().take_door_notices();
            }
        }
        // `mission.jsonl`: the server's live mission trace at the frame
        // whose local-server tick made it.
        if let (Some(run), Some(session)) = (core.oracle.as_mut(), core.session.as_deref_mut()) {
            session.start_mission_trace();
            run.mission
                .extend(session.take_mission_trace(run.script.frame()));
            // The server's `affect` notes of the tick, at this frame
            // (`layout.jsonl`, reported only).
            session.start_affect_trace();
            crate::oracle::trace::note_all(session.take_affect_trace());
        }
        // `SetFadeImmediate` from the delivery (`RequestLand`'s cut).
        if let Some(level) = link.receiver.player.fade_immediate.take() {
            core.cinema.fade.set_immediate(level);
        }
        // `SendServerPlaySoundEffect`'s `PlayClientSoundArch(arch, 0, 0, 0)`:
        // each sound the delivery asked for, in order; its random pitch is a
        // CRT draw (D1421).
        let sounds = std::mem::take(&mut link.receiver.player.sound_effects);
        if !sounds.is_empty() {
            self.interface.with_fx(&mut |fx| {
                for &id in &sounds {
                    fx.play_2d(id);
                }
            });
        }
        // `SetPlayerCreditsbaseline`'s `PlayOrRewindUiSoundSlot`: the UI
        // sound slots the delivery played, with the windows' (D1306).
        let slots = std::mem::take(&mut link.receiver.player.ui_sound_slots);
        if !slots.is_empty() {
            self.core
                .services
                .borrow_mut()
                .sound_requests
                .extend(slots.into_iter().map(|slot| {
                    crate::ui_sounds::ClientSoundRequest::Ui(
                        crate::ui_sounds::UiSoundCall::PlayOrRewind(slot),
                    )
                }));
            apply_sound_pauses(self);
        }
        self.apply_story_events();
        self.apply_vendor_acceptance();
        self.open_pop_ups();
    }
}

/// The space scene's options as their last applies left them:
/// `ApplyLevelOfDetail`, `ApplySpaceDustDetail`, `StarSphereApplyDetail`,
/// `ApplyGenericEffectPerf` and `ApplySunEffect` (an option never applied, below 0, leaves its
/// value). Run at the space entry and after the options screen moved one
/// (`SetPerfOptionValue`'s applies).
fn apply_space_perf(app: &mut space_state::SpaceApp, perf: &crate::perf_options::PerfOptions) {
    // The first-person camera reads `cockpit`'s applied value each frame.
    app.cockpit_option = cockpit_option(perf);
    if let Some(value) = perf.applied(b"level_of_detail")
        && value >= 0.0
    {
        app.scene.lod_globals = crate::arch_lod::LodContext::level_of_detail(value);
    }
    if let Some(value) = perf.applied(b"space_dust_detail")
        && value >= 0.0
    {
        app.dust_detail = value;
    }
    if let Some(value) = perf.applied(b"star_sphere")
        && value >= 0.0
    {
        app.scene.apply_detail(value);
    }
    // `ApplyGenericEffectPerf`: `G_GenericEffectPerf = 1 - value`, which
    // the effects' type and priority tests read (1 until the option is
    // applied).
    if let Some(value) = perf.applied(b"generic_effect_perf")
        && value.to_bits() != (-1.0f32).to_bits()
    {
        app.effects.walk.generic_effect_perf = crate::perf_options::generic_effect_perf(value);
    }
    // `ApplySunEffect`: the quality the suns' effects draw at, and each
    // sun's level of detail with it.
    if let Some(value) = perf.applied(b"SunEffect")
        && value >= 0.0
    {
        let quality = crate::sun_effect::sun_effect_quality(value);
        app.effects.sun_inputs.quality = quality;
        for sun in app.effects.suns.values_mut() {
            sun.apply_quality(quality);
        }
    }
}

/// `FindPerfOption("cockpit")->Applied`: -1 until applied.
fn cockpit_option(perf: &crate::perf_options::PerfOptions) -> f32 {
    perf.applied(b"cockpit").unwrap_or(-1.0)
}

/// `IntroFocus` (client state 6): the intro menu and its state machine.
#[derive(Debug, Default)]
pub struct IntroFocus {
    /// `FMenuNavState`.
    pub nav: MenuNav,
    /// `FMenuNavState+0x230`: the intro scene's script tick's
    /// sub-millisecond rest ([`crate::base::gameflow::script_milliseconds`]).
    pub script_ms_remainder: f32,
    /// The current room's camera after the intro scene's tick, which the
    /// frame draws the room through (`DrawClientLocation`).
    room_camera: Option<neuron_client::engine::camera::ViewCamera>,
}

/// The intro scene's frame time: the menu frame's `dt`, capped at 0.2 (a
/// greater value is replaced; an unordered one is kept, as the C++
/// `FCOMP` / `JNZ` keeps it).
fn intro_scene_dt(dt: f32) -> f64 {
    let dt = f64::from(dt);
    if dt > 0.2 { 0.2 } else { dt }
}

impl IntroFocus {
    /// `IntroFocus::Init`'s entry into the intro base, when the intro draws
    /// its scripts and the latch is not 4: no server calls or waits from
    /// the location controller (`SetClientLocationNoServerNotify(true)`),
    /// the base of the configuration's pick (`Universe::get_base_id`), the
    /// first settled frame cleared, the fade from black
    /// (`SetFadeImmediate(1.0)`, `SetFadeTarget(0, 1 / GetFadeDuration())`),
    /// then the controller reset, the base entered at its start room
    /// (`EnterClientLocationBase`) and the navigation bar destroyed
    /// (`NavBarDestroy`); the scene tick's rest (`+0x230`) zeroed. The
    /// audio mode is set to 3 (`SetClientAudioMode(3)`) before the fade.
    /// The Gf script manager registers for `USER_CANCEL` (`RegisterEvents`,
    /// `client_state.cpp:215`) between the fade and the controller's
    /// reset.
    fn enter_intro_base<I: Interface, C: Clock>(&mut self, cx: &mut ClientContext<'_, I, C>) {
        let core = &mut cx.core;
        core.location.no_server_notify = true;
        let base = neuron_core::id::create_id(core.intro_config.intro_base().as_bytes());
        self.nav.flag_22c = false;
        self.script_ms_remainder = 0.0;
        cx.interface.set_client_audio_mode(3);
        let core = &mut cx.core;
        fade_from_black(&mut core.cinema.fade);
        core.events.borrow_mut().register_handler(
            crate::hud_events::Handler::GfScriptManager,
            crate::hud_events::EVENT_CANCEL,
        );
        let _ = with_location_host(cx, |controller, server, host| {
            controller.reset();
            controller.enter_base(base, server, host);
            host.nav_bar_destroy();
        });
    }

    /// `LeaveIntroBase` (`menu_enter_state.cpp`, inlined in the driver at
    /// three places): the base left (`LeaveClientLocationBase`), the
    /// script manager shut down (`Shutdown`: its sequences destroyed, then
    /// its `USER_CANCEL` unregistered), the fade from black again, and the
    /// location controller back to its server calls.
    /// The player's base and location were cleared when the menu asked
    /// ([`ClientCore`]'s `MenuHost::leave_intro_base`). From then on the
    /// frame draws no room, as `DrawClientLocation` finds none current:
    /// the engine's room scene is emptied and the scene camera dropped.
    fn leave_intro_base<I: Interface, C: Clock>(&mut self, cx: &mut ClientContext<'_, I, C>) {
        let _ = with_location_host(cx, |controller, server, host| {
            controller.leave_base(server, host);
            host.destroy_all_sequences();
            host.publish_room_scene(controller.current_room);
        });
        cx.core.events.borrow_mut().unregister_handler_event(
            crate::hud_events::Handler::GfScriptManager,
            crate::hud_events::EVENT_CANCEL,
        );
        self.room_camera = None;
        fade_from_black(&mut cx.core.cinema.fade);
        cx.core.location.no_server_notify = false;
    }
}

/// `SetFadeImmediate(1.0)`, then `SetFadeTarget(0, (float)(1.0 /
/// GetFadeDuration()))`.
fn fade_from_black(fade: &mut crate::cinema::FadeToBlack) {
    fade.set_immediate(1.0);
    let speed = (1.0 / f64::from(fade.duration)) as f32;
    fade.set_target(0.0, speed);
}

impl<I: Interface, C: Clock> Environment<ClientContext<'_, I, C>> for IntroFocus {
    fn kind(&self) -> EnvironmentKind {
        EnvironmentKind::IntroFocus
    }

    /// `IntroFocus::Resize`: `ResetGameflowRoomLetterbox`.
    fn resize(&mut self, cx: &mut ClientContext<'_, I, C>, _width: i32, _height: i32) {
        cx.core.reset_room_letterbox();
    }

    /// `IntroFocus::Init`: the connection shut down, the login manager
    /// reset, the intro mode's request latched; latch 2 or 4 goes back to
    /// the game's return (state 0x13), 3 to the server list (5), 0 and 1 to
    /// the column (1), and every latch but 2, 3 and 4 starts single player,
    /// state 0xd when that fails. Then the logo loaded
    /// (`Nav.LogoImage.Load(GetIntroConfigState()->Logo)`, from the
    /// configuration's `TgaPath`: with CI's configuration the name is
    /// empty and nothing loads), the cursor, and the intro base entered
    /// when the intro draws its scripts and the latch is not 4
    /// ([`IntroFocus::enter_intro_base`]).
    fn init(&mut self, cx: &mut ClientContext<'_, I, C>, _param: i32) -> bool {
        let core = &mut cx.core;
        core.shutdown_server_connection();
        // `ResetMissionOfferAnswer`, where the link stays.
        if let Some(link) = core.link.as_mut() {
            link.receiver.player.group_mission = (0, 0);
            link.receiver.player.group_mission_news = false;
        }
        core.reset_login();
        self.nav.flag_20c = false;
        self.nav.prev = 0;
        core.intro_mode_latch = std::mem::take(&mut core.intro_mode_request);
        match core.intro_mode_latch {
            2 | 4 => self.nav.current = 0x13,
            3 => self.nav.current = 5,
            latch => {
                if latch == 0 || latch == 1 {
                    self.nav.current = 1;
                }
                if !core.start_single_player(&mut self.nav) {
                    self.nav.current = 0xd;
                }
            }
        }
        self.nav.active_page = None;
        // The result is not read.
        let config = &cx.core.intro_config;
        let _ = cx
            .interface
            .load_logo(config.tga_path.text(), config.logo.text());
        // MouseSetCursor("Arrow", true); SetClientMouseCursorDrawFlag(1).
        if let Some(ui) = cx.interface.ui() {
            ui.set_mouse_cursor(b"Arrow", true);
            ui.cursor_drawn = true;
        }
        cx.core.cursor_drawn = true;
        if cx.core.intro_config.draw_scripts && cx.core.intro_mode_latch != 4 {
            self.enter_intro_base(cx);
        }
        true
    }

    /// `IntroFocus::Destroy`: the shown page released, then the column and
    /// the pages destroyed, and the logo released (`Image::Release`).
    fn destroy(&mut self, cx: &mut ClientContext<'_, I, C>) {
        self.room_camera = None;
        if let Some(ui) = cx.interface.ui() {
            self.nav.release_active_page(ui);
            let pages = [
                self.nav.column,
                cx.core.load_game_page,
                cx.core.options_page,
            ];
            for page in pages.into_iter().flatten() {
                ui.destroy(page);
            }
        }
        serve_pilot_window(cx, false);
        cx.interface.release_logo();
    }

    /// Slot 10 is a bare `RET`.
    fn resume(&mut self, _cx: &mut ClientContext<'_, I, C>) {}

    /// The room the intro scene's tick left current, which the menu frame
    /// draws before its interface (`DrawClientLocation`).
    fn scene_camera(&mut self) -> Option<crate::client_state::SceneCamera> {
        self.room_camera.map(crate::client_state::SceneCamera::Room)
    }

    /// `MenuStateDriverUpdate`: the driver (with `LeaveIntroBase`), the
    /// audio mode and the sound mixer's tick (`SetClientAudioMode(3)`,
    /// `TickClientSoundMixer(nullptr, dt)` with the uncapped time), the
    /// early return of a call that entered a state (its frame is not
    /// drawn), then the intro scene's tick when the intro draws its
    /// scripts: the frame time capped at 0.2, the room scene's tick
    /// ([`crate::base::gameflow::tick_room_scene`]) with the `+0x230`
    /// rest. The menu's draw is the engine's frame after it: the room
    /// through its camera, the logo (`Nav->LogoImage.Draw()`), then the
    /// interface, then the fade (`DrawFade` over the room camera's
    /// viewport, the frame's `FadeOverlay`).
    fn update(&mut self, cx: &mut ClientContext<'_, I, C>, dt: f32) -> i32 {
        let ClientContext { interface, core } = &mut *cx;
        // The driver's loading screen draws its frames from inside it, in
        // the interface it holds.
        let mut code = None;
        let nav = &mut self.nav;
        interface.with_ui_for_loading(&mut |ui, present| {
            code = Some(nav.driver_update(ui, &mut *core, present));
        });
        let Some(code) = code else {
            return 0;
        };
        core.skip_frame_draw = self.nav.entered;
        core.menu_column = self.nav.column;
        cx.core
            .loading_screen
            .finish_image_release(&mut cx.interface);
        serve_pilot_window(cx, true);
        if std::mem::take(&mut cx.core.intro_base_leave) {
            self.leave_intro_base(cx);
        }
        cx.interface.set_client_audio_mode(3);
        if cx.interface.tick_sound_mixer(dt, None) {
            cx.core.sounds_ticked = true;
        }
        if self.nav.entered {
            return code;
        }
        // The frame's `LoadingScreenReset`, first in its draw.
        let now = (cx.core.now)();
        cx.core.loading_screen.reset(cx.interface.ui(), now);
        cx.interface.draw_logo();
        if cx.core.intro_config.draw_scripts {
            let uncapped = dt;
            let dt = intro_scene_dt(dt);
            let remainder = &mut self.script_ms_remainder;
            // A stopped sequence's server calls go out as the C++
            // `StopPlayback` and `OnOfferAnswer` make them (on `G_Server`,
            // not the controller's no-notify server); its mission briefing
            // and the gameflow's time hold are gameflow globals that
            // `EnterGameflowBase` sets again.
            let _ = with_location_host(cx, |controller, server, host| {
                crate::base::gameflow::tick_room_scene(
                    remainder, controller, dt, false, server, host,
                )
            });
            // `TickMaterialAnimationPlayback` with the uncapped time
            // (`menu_enter_state.cpp:909`).
            cx.interface.tick_material_animations(uncapped);
            self.room_camera = cx.core.room_camera();
        } else {
            self.room_camera = None;
        }
        code
    }
}

/// Client state 2 (`SpaceApp`): `InitSpaceState`'s dialogue with the server,
/// then the space controller (`space_state::SpaceApp`, stream B's) and its
/// frame (`space_state::update`, `UpdateSpaceState`).
#[derive(Default)]
pub struct SpaceEnvironment {
    /// The controller, made when the ship has launched.
    pub app: Option<space_state::SpaceApp>,
    /// The HUD's elements (`G_HudItemHead`), loaded with the cockpit.
    pub hud: Option<crate::hud::HudElements>,
    /// The HUD camera's visit scan (`HudCameraScanVisits`).
    pub visits: crate::hud::visits::VisitScan,
    /// A HUD camera is active: its accelerator group and command faces are
    /// registered (`HudCameraActivate`).
    pub hud_camera_active: bool,
    /// The turret camera's face is registered (its camera active).
    pub turret_face_active: bool,
    /// The HUD's target (`HudElementListSetTarget`'s, each element's
    /// `HUDItem::Target` and view object watchers): set by a HUD camera's
    /// attach (`HudCameraAttach`) and kept while another camera, such as
    /// the script camera, is active.
    pub hud_target: Option<game_sim::object::ObjHandle>,
}

/// `HudCameraActivate`'s and `HudCameraDerivedDeactivate`'s registrations,
/// made when the controller's active camera starts or stops being a HUD
/// camera: `IDR_COCKPIT`, then the nine command faces; on the way out the
/// faces, then the group.
/// `TurretCameraActivate`'s registration of the turret's ids on its face
/// and the deactivation's removal, as the turret camera becomes and stops
/// being the active one.
fn sync_turret_face(
    active: &mut bool,
    app: Option<&space_state::SpaceApp>,
    events: &RefCell<HudEvents>,
) {
    let turret =
        app.and_then(|a| a.cameras.active()) == Some(crate::space_camera::SpaceCameraMode::Turret);
    if turret == *active {
        return;
    }
    *active = turret;
    let handler = crate::hud_events::Handler::TurretCamera;
    let mut events = events.borrow_mut();
    if turret {
        for msg in crate::space_camera_turret::TURRET_EVENTS {
            events.register_handler(handler, msg);
        }
    } else {
        events.unregister_handler(handler);
    }
}

fn sync_hud_camera(
    active: &mut bool,
    app: Option<&space_state::SpaceApp>,
    keymap: &mut KeyMap,
    events: &RefCell<HudEvents>,
) {
    let hud = app
        .and_then(|a| a.cameras.active())
        .is_some_and(crate::hud_camera::is_hud_camera);
    if hud == *active {
        return;
    }
    *active = hud;
    let handler = crate::hud_events::Handler::HudCamera;
    if hud {
        let _ = keymap.register_group(
            crate::hud_camera::COCKPIT_GROUP,
            &mut LoadedKeyMap,
            &mut |_, _, _| {},
        );
        let mut events = events.borrow_mut();
        for msg in crate::hud_camera::COCKPIT_EVENTS {
            events.register_handler(handler, msg);
        }
    } else {
        events.borrow_mut().unregister_handler(handler);
        let _ = keymap.unregister_group(
            crate::hud_camera::COCKPIT_GROUP,
            &mut LoadedKeyMap,
            &mut |_, _, _| {},
        );
    }
}

/// `LoadHudElementsFromIni` from the client's HUD file, with the oracle's
/// `hud` and `huditem` records (`OracleOnHudElementsLoaded`).
/// `InitPlayerCockpitSlice`'s cockpit file (D2046): the player's ship
/// archetype's companion names it ([`crate::cockpit_load::cockpit_path`]),
/// the four cockpit cameras read it
/// ([`crate::cockpit_load::load`], their warnings to `FLSpew`), the first
/// person takes the cockpit mesh's `cam` part as its head and the rear view
/// its `view_position`; the turret's settings wait on its camera (D2045).
/// Nothing without the player's ship in the session's world.
fn load_cockpit<C: Clock>(app: &mut space_state::SpaceApp, core: &mut ClientCore<'_, C>) {
    use crate::space_camera::SpaceCameraMode;
    let ship = core.link.as_ref().and_then(|link| {
        link.receiver
            .objects
            .find(link.receiver.player.character_id, 1)
            .and_then(|(_, o)| o.handle)
    });
    let archetype = ship.and_then(|h| {
        core.session
            .as_deref()
            .and_then(|s| s.world_ref().get(h))
            .map(|o| o.archetype)
    });
    let Some(archetype) = archetype else {
        return;
    };
    let mut warn = |w: String| neuron_core::diag::dump(neuron_core::diag::DumpFlags::WARNING, &w);
    let tables = core.ship_cameras();
    let rel = crate::cockpit_load::cockpit_path(tables.cockpit(archetype), &mut warn);
    let full = crate::startup_config::file_sys_path(&core.data_path, &rel);
    let Some(source) = core
        .session
        .as_deref()
        .and_then(|s| s.world_ref().data_source())
    else {
        return;
    };
    let contents = source.read(&rel);
    let fov = |mode| {
        let c = &app.cameras.camera(mode).camera;
        crate::cockpit_load::Fov {
            half_x_deg: c.half_fov_x_deg,
            y_deg: c.fov_y_deg,
        }
    };
    let cockpit = crate::cockpit_load::load(
        &full,
        contents.as_deref(),
        fov(SpaceCameraMode::FirstPerson),
        fov(SpaceCameraMode::ThirdPerson),
        &mut warn,
    );
    if let Some((position, orientation)) = cockpit.mesh.as_deref().and_then(|mesh| {
        let bytes = source.read(mesh)?;
        crate::cockpit_load::head_from_mesh(mesh, bytes)
    }) {
        app.first_person.set_head(position, orientation);
    }
    app.rear_view.view_position = cockpit.rear_view_position;
    app.cockpit = cockpit;
}

/// The key names bound to the status panel's cancel commands
/// ([`crate::hud::PlayerView::key_bindings`]).
fn status_bindings(
    keymap: &KeyMap,
    names: &crate::keymap::names::KeyNames,
    catalogs: Option<&neuron_core::catalog::TextCatalogs>,
) -> Vec<(u32, Vec<u16>)> {
    crate::hud::status::CANCEL_COMMANDS
        .iter()
        .filter_map(|&command| {
            let binding = keymap.active_binding(command)?;
            let name = crate::keymap::names::format_binding_name(
                binding.virtual_key,
                binding.modifiers,
                names,
                catalogs,
            );
            Some((command, name))
        })
        .collect()
}

fn load_hud<C: Clock>(ui: &mut Ui, core: &mut ClientCore<'_, C>) -> crate::hud::HudElements {
    let (path, contents) = match &core.hud_ini {
        Some(ini) => (ini.path.clone(), ui.services.data_file(&ini.file)),
        None => (Vec::new(), None),
    };
    let hud = crate::hud::load_hud_elements(ui, &path, contents, crate::hud::FACTORIES, &mut |w| {
        neuron_core::diag::dump(neuron_core::diag::DumpFlags::WARNING, &w);
    });
    if let Some(run) = core.oracle.as_mut() {
        run.layout
            .extend(crate::hud::oracle_lines(core.frame, &path, &hud));
    }
    // `HUD_Status::Create`'s `RebuildWeaponList` over the player's ship.
    let ship = core.link.as_ref().and_then(|link| {
        link.receiver
            .objects
            .find(link.receiver.player.character_id, 1)
            .and_then(|(_, o)| o.handle)
    });
    let status_ship = match (core.session.as_deref_mut(), ship) {
        (Some(session), Some(h)) => crate::hud::status::live::ship_from_world(session.world(), h),
        _ => None,
    };
    crate::hud::status::rebuild_at_create(ui, status_ship.as_ref());
    // `CommDrawStatic` reads `G_HudStaticBlend`.
    if let Some(r) = crate::hud::receiver::find(ui)
        .and_then(|n| ui.widget_mut::<crate::hud::receiver::HudReceiver>(n))
    {
        r.static_blend = hud.config.static_blend;
        r.rand.link(&core.rand_state);
    }
    // What the panels' first updates read of the client: its session flags
    // and the status panel's mouse-flight latches.
    let flags = core.link.as_ref().map_or(crate::session_flags::START, |l| {
        l.receiver.player.session_flags
    });
    crate::hud::hand_client_state(ui, &hud, flags, core.status_latches);
    // `HUD_Receiver::Init`: both comm inboxes emptied.
    if hud
        .items
        .iter()
        .any(|i| i.name() == crate::hud::receiver::SECTION)
        && let Some(link) = core.link.as_mut()
    {
        link.receiver.player.comm.clear();
    }
    hud
}

/// `PlayerSystemStridName`: the player's system's `strid_name`, 0 without
/// the system.
fn player_system_strid(session: Option<&mut (dyn Session + '_)>, system: u32) -> i32 {
    session.map_or(0, |s| {
        s.world()
            .data()
            .universe
            .systems
            .get(&system)
            .map_or(0, |sys| sys.strid_name)
    })
}

/// The controller once the ship launched: in `system`, for the surface,
/// `bSpaceReady` raised and the "player" camera installed (`InitSpaceState`
/// switches to it when no camera is active, which a new controller never
/// has). It is the cockpit's camera when the save's session flags name it
/// (`space_state.cpp:988`), else the last choice's (`preference`).
fn launched_app(
    surface: Surface,
    system: u32,
    preference: i32,
    session_flags: u32,
) -> space_state::SpaceApp {
    let mut app = space_state::SpaceApp::new(surface, system);
    app.space_ready = true;
    app.cameras.player_preference =
        if crate::session_flags::test_game_session_flags(session_flags, 8) {
            0
        } else {
            preference
        };
    let _ = app.cameras.switch_mode(b"player");
    app
}

impl<C: Clock> ClientCore<'_, C> {
    /// The ship companions' camera blocks: `OutpostFrontier.ini`'s
    /// `[Data] ships` files (the install root's engine INI, the data root
    /// of the session's world), read the first time a session has them;
    /// empty without (the chase camera keeps its constructor's values).
    fn ship_cameras(&mut self) -> crate::space_camera_third::ShipCameraTable {
        if self.ship_cameras.is_none()
            && let Some(session) = self.session.as_deref_mut()
            && let Some(source) = session.world().data_source()
        {
            let install = neuron_core::vfs::Host::new(self.request.install_dir.clone());
            let config = game_sim::data::config::DataConfig::read(&install, b"OutpostFrontier.ini");
            self.ship_cameras = Some(config.map_or_else(Default::default, |config| {
                crate::space_camera_third::ShipCameraTable::from_config(source, &config)
            }));
        }
        self.ship_cameras.clone().unwrap_or_default()
    }

    /// The weapons' data: `OutpostFrontier.ini`'s `[Data] effects` and
    /// `[Data] equipment` files and `fx\lightanim.ini` over the session's
    /// data root, read the
    /// first time a session has them (the effect names interned in a copy
    /// of the world's string cache, the sound names taken as known); empty
    /// without.
    fn weapon_data(&mut self) -> crate::weapons_fx::WeaponData {
        if self.weapon_data.is_none()
            && let Some(session) = self.session.as_deref()
            && let Some(source) = session.world_ref().data_source()
        {
            let install = neuron_core::vfs::Host::new(self.request.install_dir.clone());
            let config = game_sim::data::config::DataConfig::read(&install, b"OutpostFrontier.ini");
            let mut strings = session.world_ref().data().strings.clone();
            self.weapon_data = Some(config.map_or_else(Default::default, |config| {
                crate::weapons_fx::WeaponData {
                    effects: std::rc::Rc::new(crate::effect_arch::EffectArchDb::from_config(
                        source,
                        &config,
                        &|_| true,
                        &mut strings,
                    )),
                    cli: std::rc::Rc::new(crate::cli_arch::CliArchDb::from_config(source, &config)),
                    debris: std::rc::Rc::new(crate::debris_arch::DebrisArchDb::from_config(
                        source, &config,
                    )),
                    fuses: std::rc::Rc::new(crate::client_fuse::ClientFuseDb::load_all(
                        source,
                        &session.world_ref().data().fuse_files,
                    )),
                    lights: std::rc::Rc::new(crate::equip_light::LightArchDb::from_config(
                        source, &config,
                    )),
                    light_anims: std::rc::Rc::new(
                        source
                            .read(crate::game_light::LIGHT_ANIM_PATH)
                            .map(|bytes| {
                                crate::game_light::LightAnimDb::load(
                                    crate::game_light::LIGHT_ANIM_PATH,
                                    bytes,
                                )
                            })
                            .unwrap_or_default(),
                    ),
                    lods: std::rc::Rc::new(crate::arch_lod::ArchLodDb::from_config(
                        source, &config,
                    )),
                }
            }));
        }
        self.weapon_data.clone().unwrap_or_default()
    }
}

/// The engine meshes of the asteroid fields dropped with their system.
fn destroy_dropped_meshes<I: Interface>(
    interface: &mut I,
    fields: &mut crate::environment::entry::EntryFields,
) {
    let meshes = std::mem::take(&mut fields.dropped_meshes);
    if meshes.is_empty() {
        return;
    }
    interface.with_scene(&mut |models| {
        for &mesh in &meshes {
            models.destroy_field_mesh(mesh);
        }
    });
}

/// The oracle's records of the asteroid field and nebula files the entry
/// into a system read, in the system file's order.
fn write_field_files(
    fields: &mut crate::environment::entry::EntryFields,
    oracle: Option<&mut OracleRun>,
) {
    let read = std::mem::take(&mut fields.read);
    let Some(run) = oracle else {
        return;
    };
    let frame = run.script.frame();
    for r in &read {
        run.layout.push(match r {
            crate::environment::entry::EntryFileRead::Asteroids(path, file) => {
                crate::oracle::environment::asteroid_field_line(frame, path, file)
            }
            crate::environment::entry::EntryFileRead::Nebula(path, file) => {
                crate::oracle::environment::nebula_line(frame, path, file)
            }
        });
    }
}

/// `GraphLibraryLoad` of the client INI's `[Data] igraph` file (a path of
/// the data), loaded for the space scene's lights; empty without the file
/// or a world to read it through.
fn graph_library<C: Clock>(core: &mut ClientCore<'_, C>) -> neuron_core::graph::GraphLibrary {
    let mut library = neuron_core::graph::GraphLibrary::default();
    let install = neuron_core::vfs::Host::new(core.request.install_dir.clone());
    let paths: Vec<Vec<u8>> =
        game_sim::data::config::DataConfig::read(&install, b"OutpostFrontier.ini")
            .map(|config| {
                config
                    .entries
                    .iter()
                    .filter(|e| e.key.eq_ignore_ascii_case(b"igraph"))
                    .map(|e| e.value.clone())
                    .collect()
            })
            .unwrap_or_default();
    if let Some(session) = core.session.as_deref_mut() {
        let world = session.world();
        for path in paths {
            if let Some(contents) = world.data_source().and_then(|s| s.read(&path)) {
                library.load(&path, contents);
            }
        }
    }
    for report in &library.reports {
        neuron_core::diag::dump(neuron_core::diag::DumpFlags::WARNING, report);
    }
    library
}

/// The `code_beam` texture the beams draw with (`G_BeamEffectTexture`'s
/// frame 0): the effect shapes warmed up the first time (`WarmUpEffectShapes`
/// over `OutpostFrontier.ini`'s `[Data] effect_shapes` files, in the
/// install root's engine INI), then the shape's handle; none without it,
/// and the beams stay frozen (D1413).
fn beam_texture<I: Interface, C: Clock>(
    interface: &mut I,
    core: &mut ClientCore<'_, C>,
) -> Option<u32> {
    if !core.effect_shapes_warm {
        core.effect_shapes_warm = true;
        let install = neuron_core::vfs::Host::new(core.request.install_dir.clone());
        let files: Vec<Vec<u8>> =
            game_sim::data::config::DataConfig::read(&install, b"OutpostFrontier.ini")
                .map(|config| {
                    config
                        .entries
                        .iter()
                        .filter(|e| e.key.eq_ignore_ascii_case(b"effect_shapes"))
                        .map(|e| e.value.clone())
                        .collect()
                })
                .unwrap_or_default();
        for notice in interface.warm_up_effect_shapes(&files) {
            neuron_core::diag::dump(neuron_core::diag::DumpFlags::WARNING, &notice);
        }
    }
    interface.effect_shape_handle(b"code_beam", 0)
}

/// The frame's values the player's mouse flight reads (`FlightFrame`):
/// the interface's hover, cursor and surface, the mouse buttons, the capped
/// frame time (zero while paused; the caller adds the inverse-mouse
/// option), the client's letterbox (`IsLetterboxVisible`, which the
/// script camera raises), the HUD status panel's turret and rear views
/// (`HudStatusIsTurretView`, `HudStatusIsRearView`) and the NeuroNet main
/// button's open panel (`NnMainButtonHasActivePanel`).
fn flight_frame<C: Clock>(
    ui: Option<&mut Ui>,
    core: &ClientCore<'_, C>,
) -> crate::player_behavior::FlightFrame {
    let mut frame = crate::player_behavior::FlightFrame {
        mouse_buttons: core.mouse_buttons,
        frame_time: if core.clock.paused() {
            0.0
        } else {
            core.frame_dt
        },
        letterbox: core.cinema.letterbox.visible(),
        ..crate::player_behavior::FlightFrame::default()
    };
    if let Some(ui) = ui {
        frame.win3d_hover = ui.hover().is_some();
        frame.cursor = ui.cursor;
        let s = ui.camera.surface;
        frame.surface = (s.width, s.height);
        (frame.turret_view, frame.rear_view) = crate::hud::status_views(ui);
        frame.main_button_panel =
            crate::neuronet::main_button::has_active_panel(ui, core.nn_main_button);
    }
    frame
}

impl SpaceEnvironment {
    /// The player's ship handed to the HUD at the space state's entry: the
    /// reference has it from `SpawnPlayerShip` on (`player_spawn.cpp:464`),
    /// so the first interface update, which comes before the first space
    /// frame, shows the HUD and lays out the maneuver bar.
    fn hand_hud_player<I: Interface, C: Clock>(&mut self, cx: &mut ClientContext<'_, I, C>) {
        let core = &mut cx.core;
        let (Some(app), Some(hud), Some(ui), Some(link)) = (
            self.app.as_ref(),
            self.hud.as_ref(),
            cx.interface.ui(),
            core.link.as_mut(),
        ) else {
            return;
        };
        let receiver = &mut link.receiver;
        let ship = receiver
            .objects
            .find(receiver.player.character_id, 1)
            .and_then(|(_, o)| o.handle);
        core.services.borrow_mut().player_ship = ship.is_some();
        let mut player = crate::hud::PlayerView {
            world: core.session.as_deref_mut().map(|s| s.world()),
            ship,
            group: &receiver.player.formation,
            session_flags: receiver.player.session_flags,
            status_latches: Some(core.status_latches),
            connection_id: receiver.login.connection_id,
            equipment: &receiver.player.equipment,
            mouse_flight_unlocked: app
                .flight
                .is_unlocked(&crate::player_behavior::FlightFrame::default()),
            mouse_flight_hold_reached: app.flight.hold_reached(),
            camera_ship: self.hud_target.is_some(),
            objects: Some(&receiver.objects),
            visited: Some(&receiver.player.visited),
            key_bindings: status_bindings(
                &core.keymap,
                &core.preferences.key_names,
                ui.catalogs.as_deref(),
            ),
            ..crate::hud::PlayerView::default()
        };
        crate::hud::update_player(ui, hud, &mut player);
    }
}

impl<I: Interface, C: Clock> Environment<ClientContext<'_, I, C>> for SpaceEnvironment {
    fn kind(&self) -> EnvironmentKind {
        EnvironmentKind::Space
    }

    /// `SpaceApp::Resize`: the cameras over the new surface, the active one
    /// with the whole of it as its viewport (`GameCameraApplyViewport`),
    /// and the letterbox's camera forgotten (`ForgetLetterboxCamera`).
    fn resize(&mut self, cx: &mut ClientContext<'_, I, C>, width: i32, height: i32) {
        let Some(app) = self.app.as_mut() else {
            return;
        };
        let surface = neuron_client::ui::widescreen::Surface::new(width, height);
        if app.cameras.resize(surface) {
            cx.core.cinema.letterbox.last_camera = None;
        }
    }

    /// `ClientObjDb_Reap` after the frame's draw, then a jump's switch to
    /// the next system (`ProcessPendingSystemSwitch`).
    fn after_draw(&mut self, cx: &mut ClientContext<'_, I, C>) {
        let (interface, core) = (&mut cx.interface, &mut cx.core);
        let (Some(app), Some(link), Some(session)) = (
            self.app.as_mut(),
            core.link.as_mut(),
            core.session.as_deref_mut(),
        ) else {
            return;
        };
        let options = crate::effect_spawn::SpawnOptions {
            effects: interface.game_option(crate::space_effects::OPT_EFFECTS) != 0,
            particles: interface.game_option(crate::space_effects::OPT_PARTICLES) != 0,
        };
        let mut switched = false;
        interface.with_fx(&mut |fx| {
            space_state::reap(
                app,
                link,
                session.world(),
                space_state::WeaponsFrame {
                    options,
                    fx: &mut *fx,
                },
            );
            switched = space_state::switch_system(
                app,
                link,
                session,
                space_state::WeaponsFrame { options, fx },
                &mut core.entry_fields,
            );
        });
        // `StarSysLeave` and `StarSysEnter`: the old fields' meshes and the
        // old system's preloads go, the new system's preloads are taken and
        // its fields' files recorded.
        if switched {
            destroy_dropped_meshes(interface, &mut core.entry_fields);
            let preloads = std::mem::take(&mut core.entry_fields.preloads);
            let system_preloads = &mut core.system_preloads;
            interface.with_sound(&mut |s| {
                let mut sounds = crate::system_preloads::SoundPreloads(s);
                system_preloads.leave(&mut sounds);
                system_preloads.load(&preloads, &mut sounds);
            });
            write_field_files(&mut core.entry_fields, core.oracle.as_mut());
        }
        if !space_state::finish_camera(app, link, session.world()) {
            return;
        }
        // What the camera's switch changes at once in the C++, before the
        // next frame's interface and input: the views it closes, the bars
        // and the cursor, the HUD camera's and the turret's handlers, and
        // the sound listener.
        if let Some(ui) = interface.ui() {
            close_hud_views(app, ui);
        }
        apply_camera_effects(
            app,
            &mut core.cinema,
            &mut core.cursor_drawn,
            interface.ui(),
        );
        core.services.borrow_mut().letterbox = core.cinema.letterbox.visible();
        sync_hud_camera(
            &mut self.hud_camera_active,
            Some(&*app),
            &mut core.keymap,
            &core.events,
        );
        sync_turret_face(&mut self.turret_face_active, Some(&*app), &core.events);
        core.sound_listener = listener_view(app);
        // And the comm's question for a scene's camera (PT245).
        core.script_camera = app.script_latch;
        // The ship-lost message (`NnExitPostShipLostMessage`) opens the
        // log at once.
        cx.apply_story_events();
    }

    /// The controller's effects, walked in the engine's draw phase
    /// (`SpaceEffectsDrawFrame`, P5.6).
    fn scene_effects(&mut self) -> Option<&mut crate::space_effects::SpaceEffects> {
        self.app.as_mut().map(|app| &mut app.effects)
    }

    /// The controller the client's served requests fire through.
    fn space_app(&mut self) -> Option<&mut space_state::SpaceApp> {
        self.app.as_mut()
    }

    /// The space camera's clear colour (`GameCameraClear`).
    fn scene_clear_color(&mut self) -> Option<[u8; 3]> {
        self.app.as_ref().map(|app| app.clear_color)
    }

    /// The active space camera, which the frame's scene draws through.
    fn scene_camera(&mut self) -> Option<crate::client_state::SceneCamera> {
        self.app
            .as_ref()
            .and_then(|app| app.cameras.active_camera())
            .map(|c| crate::client_state::SceneCamera::Space(c.camera))
    }

    /// `InitSpaceState`: the `IDR_SPACE` key group registered after the
    /// NeuroNet bar, the dialogue with the server, true once the ship
    /// launched (no answer in single player asks the client to quit); then
    /// the controller for the player's system with the "player" camera
    /// installed, as `InitSpaceState` installs it when none is.
    fn init(&mut self, cx: &mut ClientContext<'_, I, C>, _param: i32) -> bool {
        let single_player = !cx.core.multiplayer;
        // `LoadingScreenStart`: its frame drawn at once.
        let now = (cx.core.now)();
        cx.core.loading_screen.start_screen(&mut cx.interface, now);
        // `NnSystemInit(true)`: the NeuroNet bar, before the server's part.
        if let Some(ui) = cx.interface.ui() {
            crate::neuronet::main_button::system_init(
                ui,
                &mut cx.core.nn_main_button,
                true,
                single_player,
            );
            cx.core.install_panel_maker(ui);
            // `NnSystemInit`'s `G_bNnStoryStarKeepPending = 0`.
            cx.core.story_star.keep_pending = false;
        }
        // `RegisterAcceleratorGroup("IDR_SPACE")` (the map was loaded at
        // start-up: no file is read).
        // `RefreshLoadingProgress` after `NnSystemInit`.
        cx.refresh_loading_progress();
        let _ = cx
            .core
            .keymap
            .register_group(b"IDR_SPACE", &mut LoadedKeyMap, &mut |_, _, _| {});
        // `PreloadClientSoundArchesByCategory(1)` (`space_state.cpp:933`):
        // the sounds space keeps loaded (PT203).
        with_client_sounds(cx, &mut |s| s.preload_category(1));
        let ClientContext { interface, core } = &mut *cx;
        let Some(link) = core.link.as_mut() else {
            return false;
        };
        // `AsteroidDetailScalar` and `G_NebulaDetail`: the options' last
        // applies (`CliAsteroidApplyGlobalDetail`, `NebulaApplyGlobalDetail`).
        let perf = &core.preferences.perf;
        core.entry_fields
            .set_details(perf.applied(b"Asteroids"), perf.applied(b"Nebula"));
        core.entry_fields
            .set_texture_detail(perf.applied(b"high_detail_textures"));
        core.entry_fields.record = core.oracle.is_some();
        let loading_screen = &mut core.loading_screen;
        let entry_wait = &mut core.entry_wait;
        let entry = space_state::enter_space(
            link,
            core.session.as_deref_mut(),
            &mut core.gate_tunnels,
            &mut core.entry_fields,
            &mut *core.now,
            &mut |now| loading_screen.refresh(interface, now),
            &mut |elapsed| entry_wait.look(elapsed),
        );
        // A window closed in the waits: the game ends as from its frame.
        core.quit_posted |= core.entry_wait.end(&mut core.held_keys);
        // PT81 (owner, 2026-12-16; D1442): the player's saved Turn
        // Sensitivity on the launched ship's behaviour manager. The
        // reference applies the option only when it changes, so each launch
        // flies at the manager's default 0.75 until then.
        if let (Some(value), Some(session)) = (
            core.preferences.perf.saved_turn_sensitivity(),
            core.session.as_deref_mut(),
        ) && let Some(ship) = link
            .receiver
            .objects
            .find(link.receiver.player.character_id, 1)
            .and_then(|(_, o)| o.handle)
        {
            session.world().set_turn_sensitivity(ship, value);
        }
        // The entry's file records: `GateTunnelIniLoad`'s `gatetunnel` (each
        // entry loads the tunnels), then each asteroid field's and nebula's
        // file in the system file's order.
        if let Some(run) = core.oracle.as_mut() {
            let frame = run.script.frame();
            // The entry hands the loaded tunnels to the jumps.
            for (i, t) in link.receiver.jumps.tunnels.iter().enumerate() {
                run.layout
                    .push(crate::oracle::environment::gate_tunnel_line(frame, i, t));
            }
        }
        write_field_files(&mut core.entry_fields, core.oracle.as_mut());
        if entry == SpaceEntry::Quit {
            core.quit_requested = true;
        }
        // No answer: the space state is entered without its application
        // (`space_state.cpp:908`, "return true"), for the one frame until
        // the raised flag leads back to the menu or the server page. No
        // state at all would end the client.
        if entry != SpaceEntry::Entered {
            return true;
        }
        // `FadeIn(true)` (`space_state.cpp:966`, after the cameras' load):
        // the screen covered and fading in, whatever fade the state before
        // left (the launch script's fade to black).
        core.cinema.fade.fade_in(true);
        let system = space_state::player_system(link);
        let flags = link.receiver.player.session_flags;
        let surface = cx
            .interface
            .ui()
            .map_or_else(Surface::default, |ui| ui.camera.surface);
        let mut app = launched_app(surface, system, cx.core.camera_preference, flags);
        if cx.core.multiplayer {
            cx.core.chat.borrow_mut().show_window(true);
        }
        app.rand.link(&cx.core.rand_state);
        // The camera requests made during the entry (`enter_space` dropped
        // the earlier ones where `bCameraReady` rises): the opening's script
        // camera and the launch's docking camera (`LaunchFromDock`, after
        // the "player" camera `InitSpaceState` installed, as its launch
        // answer arrives in the last wait) find the cameras ready.
        if let (Some(link), Some(session)) = (cx.core.link.as_mut(), cx.core.session.as_deref_mut())
        {
            space_state::take_script_requests(&mut app, link, session.world());
        }
        cx.core.script_camera = app.script_latch;
        // Their letterbox and cursor at once, as `SetupSpaceScriptCamera`'s
        // activation sets them during the entry (`SetLetterboxTarget` under
        // the entry's opaque fade: the bars full; the script mode's cursor
        // hidden): the first frame's HUD gate sees them, as the C++'s does.
        apply_camera_effects(
            &mut app,
            &mut cx.core.cinema,
            &mut cx.core.cursor_drawn,
            cx.interface.ui(),
        );
        app.ship_cameras = cx.core.ship_cameras();
        app.weapon_data = cx.core.weapon_data();
        app.effects.light_anims = Some(app.weapon_data.light_anims.clone());
        // `G_SpaceColor` as the last space state left it.
        app.space_color = cx.core.space_color;
        app.clear_color = cx.core.space_color;
        app.clear_next = cx.core.space_color;
        app.scene.set_layer_names(&cx.core.star_layers);
        // The loaded effect types from the space state's first effect on.
        app.effects.types = crate::space_effects::walk_types(&app.weapon_data.effects.types);
        if let Some(link) = cx.core.link.as_mut() {
            link.receiver.lanes.set_companions(&app.weapon_data.cli);
        }
        app.effects.beam_texture = beam_texture(&mut cx.interface, &mut cx.core);
        app.scene.graphs = graph_library(&mut cx.core);
        app.scene.lods = (*app.weapon_data.lods).clone();
        apply_space_perf(&mut app, &cx.core.preferences.perf);
        cx.core.space_perf_due = false;
        // The system's scene libraries, which the port loads here rather
        // than in `StarSysEnter`: the refresh after it.
        cx.refresh_loading_progress();
        // The cockpit's load (`InitPlayerCockpitSlice`): the cockpit file
        // to the cockpit cameras, the HUD, then `ResetMouseFlightState`.
        load_cockpit(&mut app, &mut cx.core);
        // `FirstPersonCameraLoad`'s mesh, kept for the first-person view.
        cx.interface.with_scene(&mut |models| {
            app.scene.cockpit.load(
                models,
                app.cockpit.mesh.as_deref(),
                &app.cockpit.material_library,
            );
        });
        if let Some(ui) = cx.interface.ui() {
            self.hud = Some(load_hud(ui, &mut cx.core));
            app.flight.reset_mouse_flight();
        }
        // The refreshes around `InstallSpaceCamera` and the cameras' file,
        // and the one before `NnArrivalTextShowSystemNow`.
        cx.refresh_loading_progress();
        // The seven ids on the space app's face (`space_state.cpp:974`).
        {
            let mut events = cx.core.events.borrow_mut();
            for msg in crate::hud_events::SPACE_APP_EVENTS {
                events.register_handler(crate::hud_events::Handler::SpaceApp, msg);
            }
        }
        if let Some(ui) = cx.interface.ui() {
            let strid = player_system_strid(cx.core.session.as_deref_mut(), system);
            crate::neuronet::arrival_text::show_system_now(ui, &mut cx.core.nn_arrival_text, strid);
        }
        app.hud_camera = Rc::clone(&cx.core.events.borrow().camera);
        app.turret = Rc::clone(&cx.core.events.borrow().turret);
        // After the cockpit's load, `InitSpaceState`'s
        // `SwitchSpaceCameraMode("player")` installs a HUD camera, whose
        // install attaches it to the player's object (`InstallSpaceCamera`,
        // `Attach(GetPlayerObjRW())`, `HudCameraAttach`): the HUD's target
        // is the player's ship, which the script camera installed after it
        // leaves as it is.
        self.hud_target = cx.core.link.as_ref().and_then(|link| {
            link.receiver
                .objects
                .find(link.receiver.player.character_id, 1)
                .filter(|(_, o)| o.kind == crate::objects::ClientObjectKind::Ship)
                .and_then(|(_, o)| o.handle)
        });
        // That attach, made here: the "player" camera's reset solve from
        // the ship's pose before the launch's beam, which the C++ delivers
        // in the launch wait after the install: the pose the server's
        // launch and the mission's start left (o1d's `Act_MovePlayer`). The
        // attach's latch makes the first frame's update leave that pose, so
        // the first frame's `StarSysUpdate` reads the install pose, as the
        // C++'s does (PT76). The install's clear colour stays at the first
        // frame's end, where the port's nebulae exist (D1436). A script
        // camera requested in the entry keeps its install for the first
        // frame. Then the beam.
        if let (Some(session), Some(link)) = (cx.core.session.as_deref_mut(), cx.core.link.as_mut())
        {
            if matches!(
                app.cameras.active(),
                Some(
                    crate::space_camera::SpaceCameraMode::ThirdPerson
                        | crate::space_camera::SpaceCameraMode::FirstPerson
                )
            ) {
                app.attach_in_entry(session.world(), self.hud_target);
            }
            space_state::apply_launch_placement(link, session.world());
        }
        // `StarSysLoadIni`'s `snd` and `voice` preloads (the system file
        // read by the entry).
        // The nebulae's exteriors the entry made (D1724).
        app.entry_exteriors = space_state::entry_exteriors(&cx.core.entry_fields);
        let preloads = std::mem::take(&mut cx.core.entry_fields.preloads);
        let system_preloads = &mut cx.core.system_preloads;
        cx.interface.with_sound(&mut |s| {
            system_preloads.load(&preloads, &mut crate::system_preloads::SoundPreloads(s));
        });
        // The entry's objects made, under the loading screen: their material
        // files (PT300) and those of the effects they reference (PT286).
        if let (Some(link), Some(session)) = (cx.core.link.as_mut(), cx.core.session.as_deref_mut())
        {
            let fields = &cx.core.entry_fields;
            cx.interface.with_fx(&mut |fx| {
                space_state::load_system_files(
                    &mut app,
                    link,
                    session.world(),
                    fx,
                    &fields.solars,
                    &preloads,
                    &fields.fields,
                );
            });
        }
        self.app = Some(app);
        sync_hud_camera(
            &mut self.hud_camera_active,
            self.app.as_ref(),
            &mut cx.core.keymap,
            &cx.core.events,
        );
        sync_turret_face(
            &mut self.turret_face_active,
            self.app.as_ref(),
            &cx.core.events,
        );
        self.hand_hud_player(cx);
        // The last `RefreshLoadingProgress`.
        cx.refresh_loading_progress();
        true
    }
    /// `DestroySpaceState` (`space_state.cpp:1210`): the `IDR_SPACE` group
    /// dropped, the space application dropped (`InstallSpaceCamera(nullptr)`
    /// among it), the HUD's elements deleted (`HudElementListShutdown`,
    /// line 1240, after the camera's release), then `NnSystemShutdown`.
    fn destroy(&mut self, cx: &mut ClientContext<'_, I, C>) {
        let _ = cx
            .core
            .keymap
            .unregister_group(b"IDR_SPACE", &mut LoadedKeyMap, &mut |_, _, _| {});
        // The space app's face (`UnregisterAllEvents`).
        {
            let mut events = cx.core.events.borrow_mut();
            events.unregister_handler(crate::hud_events::Handler::SpaceApp);
        }
        // The debris goes with the space state: each live piece's
        // `debrislife` free (`~FClientDebrisGameobj`, PT48), written now.
        if let (Some(app), Some(session)) = (self.app.as_mut(), cx.core.session.as_deref_mut()) {
            app.destruction.free_all(session.world());
            let lives = std::mem::take(&mut app.destruction.life_notes);
            if let Some(run) = cx.core.oracle.as_mut() {
                let frame = run.script.frame();
                for note in &lives {
                    run.layout
                        .push(crate::oracle::environment::debris_life_line(frame, note));
                }
            }
        }
        // The scene's models go with the space state; `G_SpaceColor` and
        // the star sphere's layer names stay.
        if let Some(app) = self.app.as_mut() {
            cx.core.space_color = app.space_color;
            cx.core.star_layers = app.scene.layer_names();
            cx.core.camera_preference = app.cameras.player_preference;
            cx.interface
                .with_scene(&mut |models| app.scene.release(models));
            let effects = app.weapon_data.effects.clone();
            cx.interface
                .with_fx(&mut |fx| app.effect_refs.release_all(&effects, fx));
        }
        // `InstallSpaceCamera(nullptr)`: the active camera deactivated, the
        // script or docking camera's letterbox target 0 (at once under a
        // landing's opaque fade, so the bars are down before the base's
        // first frame), then the space app goes.
        if let Some(app) = self.app.as_mut() {
            app.cameras.install(None, false);
            if let Some(session) = cx.core.session.as_deref_mut() {
                app.apply_camera_installs(session.world(), None);
            }
            apply_camera_effects(
                app,
                &mut cx.core.cinema,
                &mut cx.core.cursor_drawn,
                cx.interface.ui(),
            );
        }
        // The NeuroNet's screen flag, which a jump left halfway keeps up
        // (`space_state.cpp:1248`).
        cx.core.nn_screen_up = false;
        cx.core.services.borrow_mut().nn_screen_up = false;
        let app = self.app.take();
        let system = app.as_ref().map(|app| app.system);
        // `GateTunnelsClear`: the tunnels go with the space state.
        cx.core.gate_tunnels.tunnels.clear();
        if let Some(link) = cx.core.link.as_mut() {
            link.receiver.jumps.tunnels.clear();
        }
        // `StarSysLeave`'s `TradeLaneShutdown`: the lanes' nodes go (with
        // the single-player world the rings' game objects are read from).
        if let (Some(link), Some(session)) = (cx.core.link.as_mut(), cx.core.session.as_deref_mut())
        {
            let receiver = &mut link.receiver;
            let player = receiver
                .objects
                .find(receiver.player.character_id, 1)
                .map(|(k, _)| k);
            receiver.lanes.shutdown(&crate::tradelane::LaneView {
                world: &*session.world(),
                objects: &receiver.objects,
                player,
            });
        }
        // `StarSysLeave(nullptr)`'s `ClientObjDb_ClearExcept` with no
        // player kept (`star_sys.cpp:913`): every client object goes with
        // the space state, so a later launch's records (the player's ship
        // under the same id among them) are the only ones (PT59).
        if let Some(link) = cx.core.link.as_mut() {
            link.receiver.objects.clear_except(&[]);
        }
        // What the objects' destructors stop and release, and the effects'
        // lists after them (PT316).
        if let (Some(mut app), Some(link), Some(session)) =
            (app, cx.core.link.as_mut(), cx.core.session.as_deref_mut())
        {
            let options = crate::effect_spawn::SpawnOptions {
                effects: cx.interface.game_option(crate::space_effects::OPT_EFFECTS) != 0,
                particles: cx
                    .interface
                    .game_option(crate::space_effects::OPT_PARTICLES)
                    != 0,
            };
            cx.interface.with_fx(&mut |fx| {
                space_state::end_effects(
                    &mut app,
                    link,
                    session.world(),
                    space_state::WeaponsFrame { options, fx },
                );
            });
        }
        if let Some(session) = cx.core.session.as_deref_mut() {
            session.world().keep_client_lights(None);
        }
        if let (Some(session), Some(system)) = (cx.core.session.as_deref_mut(), system) {
            crate::star_system::leave_own_system(session.world(), system, None);
        }
        // The flight's cursor goes with it: the arrow, the default again
        // (`space_state.cpp:1274`).
        if let Some(ui) = cx.interface.ui() {
            ui.set_mouse_cursor(b"Arrow", true);
        }
        // Deleting the game objects lets go of the last references on the
        // objects the server handed over to the client (O64): the world
        // frees them, and the physics world of a system the server
        // unloaded under them (the landing ship and its dock, D2043).
        if let Some(session) = cx.core.session.as_deref_mut() {
            session.world().release_all_held();
        }
        // The asteroid fields (their rocks and meshes released) and the
        // sound and voice preloads go with the system (`StarSysLeave`).
        if let Some(session) = cx.core.session.as_deref_mut() {
            cx.core.entry_fields.release_rocks(session.world());
        }
        cx.core.entry_fields.clear();
        destroy_dropped_meshes(&mut cx.interface, &mut cx.core.entry_fields);
        let system_preloads = &mut cx.core.system_preloads;
        cx.interface.with_sound(&mut |s| {
            system_preloads.leave(&mut crate::system_preloads::SoundPreloads(s));
        });
        sync_hud_camera(
            &mut self.hud_camera_active,
            None,
            &mut cx.core.keymap,
            &cx.core.events,
        );
        sync_turret_face(&mut self.turret_face_active, None, &cx.core.events);
        // `~HUD_Receiver`: its channels' lines and their ducking.
        if let Some(mut slots) = cx.interface.ui().and_then(|ui| {
            let node = crate::hud::receiver::find(ui)?;
            let r = ui.widget_mut::<crate::hud::receiver::HudReceiver>(node)?;
            Some(std::mem::take(&mut r.slots))
        }) {
            with_client_sounds(cx, &mut |s| slots.end(s));
        }
        // `HudElementListShutdown`: every element and its windows deleted.
        if let Some(mut hud) = self.hud.take()
            && let Some(ui) = cx.interface.ui()
        {
            crate::hud::shutdown(ui, &mut hud, &cx.core.events);
        }
        // `~HUD_Receiver`'s `G_EngineCharacterCache.DeleteAll`: the talking
        // heads' bodies go with the HUD.
        let portraits = &mut cx.core.portraits;
        cx.interface
            .with_ui_sound_and_instances(&mut |_, _, engine| {
                if let Some(engine) = engine {
                    portraits.delete_all(engine);
                }
            });
        self.hud_target = None;
        cx.core.services.borrow_mut().player_ship = false;
        // `StopAllClientSounds` (line 1312): every sound stopped.
        stop_all_client_sounds(cx);
        // `UnloadClientSoundArchesByCategory(1)` (line 1314).
        with_client_sounds(cx, &mut |s| s.unload_category(1));
        nn_system_shutdown(cx);
    }
    /// `ShutdownSpaceState` (slot 9, `space_state.cpp:1323`), from the
    /// client's at-exit teardown whether space is current or not:
    /// `StarSysLeaveWithoutPlayer`, then `Destroy` (slot 13, run again when
    /// the teardown already destroyed the current state), whose
    /// `StopAllClientSounds` and `NnSystemShutdown` are its observable
    /// calls; `CObject::ReleaseAll` and the draw queues' release free
    /// nothing the port keeps.
    fn shutdown(&mut self, cx: &mut ClientContext<'_, I, C>) {
        self.destroy(cx);
    }
    fn resume(&mut self, _cx: &mut ClientContext<'_, I, C>) {}
    /// The fires the frame's dispatch asked for, before the local server's
    /// tick, where the reference's `CliShipFireWeapons` runs inside the
    /// dispatch (D1287): the oracle's `rock` line (`DoRock`), its `fire`
    /// lines (`DoFire`) and the
    /// HUD's fire commands, in that order. Nothing without the space app or
    /// the client's link.
    fn after_interface(&mut self, cx: &mut ClientContext<'_, I, C>) {
        let (interface, core) = (&mut cx.interface, &mut cx.core);
        let (Some(app), Some(link)) = (self.app.as_mut(), core.link.as_mut()) else {
            return;
        };
        let options = crate::effect_spawn::SpawnOptions {
            effects: interface.game_option(crate::space_effects::OPT_EFFECTS) != 0,
            particles: interface.game_option(crate::space_effects::OPT_PARTICLES) != 0,
        };
        if let Some(distance) = core.oracle_rock.take()
            && let Some(session) = core.session.as_deref_mut()
            && let Some(run) = core.oracle.as_mut()
        {
            let at = run.script.frame();
            let line = space_state::oracle_rock(link, session, &core.entry_fields, distance, at);
            run.effects.extend(line);
        }
        if let Some(aim) = core.oracle_fire.take()
            && let Some(session) = core.session.as_deref_mut()
        {
            let at = core.oracle.as_ref().map_or(0, |r| r.script.frame());
            // The bolts made earlier in this frame come before the command's.
            let mut lines = crate::weapons_fx::take_bolt_lines(&mut app.weapons, at);
            interface.with_fx(&mut |fx| {
                lines.extend(space_state::oracle_fire(
                    app,
                    link,
                    session,
                    space_state::WeaponsFrame { options, fx },
                    aim,
                    at,
                ));
            });
            if let Some(run) = core.oracle.as_mut() {
                run.effects.extend(lines);
            }
        }
        // The HUD's fire commands.
        let fires = std::mem::take(&mut core.hud_fires);
        if !fires.is_empty()
            && let Some(session) = core.session.as_deref_mut()
        {
            interface.with_fx(&mut |fx| {
                space_state::hud_fire(
                    app,
                    link,
                    session,
                    space_state::WeaponsFrame { options, fx },
                    &fires,
                );
            });
        }
    }
    /// `UpdateSpaceState`: 0 to stay, 6 to leave space.
    fn update(&mut self, cx: &mut ClientContext<'_, I, C>, dt: f32) -> i32 {
        let skip = cx.core.clock.skip_local_server_tick(!cx.core.multiplayer);
        let inverse_mouse = cx.interface.game_option(OPT_INVERSE_MOUSE) != 0;
        let mut frame = flight_frame(cx.interface.ui(), &cx.core);
        frame.inverse_mouse = inverse_mouse;
        // What the HUD camera's update reads of the keys
        // (`KeyMapIsCommandHeld(0xc7)`, `GetKeyState(VK_SHIFT)`) and the
        // NeuroNet screen.
        frame.hud_camera = crate::hud_camera::HudCameraInput {
            fire_command_held: cx.core.keymap.is_command_held(
                crate::hud_camera::EVENT_FIRE,
                &|vk| cx.interface.key_down(vk),
                cx.core.mouse_buttons,
            ),
            shift: cx.interface.key_down(crate::keymap::VK_SHIFT),
            nn_screen_up: cx.core.nn_screen_up,
        };
        let (interface, core) = (&mut cx.interface, &mut cx.core);
        let (Some(app), Some(link)) = (self.app.as_mut(), core.link.as_mut()) else {
            return 6;
        };
        // The options the options screen moved since the last update
        // (`SetPerfOptionValue`'s applies), the fields' detail among them.
        if std::mem::take(&mut core.space_perf_due) {
            let bits = |(low, scale): (bool, f32)| (low, scale.to_bits());
            let before = bits(app.scene.lod_globals);
            apply_space_perf(app, &core.preferences.perf);
            app.scene.lod_globals_changed |= bits(app.scene.lod_globals) != before;
            let perf = &core.preferences.perf;
            space_state::apply_field_details(
                app,
                link,
                core.session.as_deref_mut().map(|s| s.world()),
                &mut core.entry_fields,
                perf.applied(b"Asteroids"),
                perf.applied(b"Nebula"),
                perf.applied(b"high_detail_textures"),
            );
        }
        // The world's asteroid fields are the client's common fields
        // (`CmnAsteroid`'s registry, which in single player the server's
        // walk fills): they take the client's empty-cube frequency, a float
        // where the server's load truncates it to an integer, and its fill
        // distance at the asteroid detail (`CliAsteroidCreateAndLoad`,
        // `CliAsteroidApplyDetail`; PT57).
        if let Some(session) = core.session.as_deref_mut() {
            let world = session.world();
            for (zone, fill, empty) in core.entry_fields.common_fills() {
                world.set_asteroid_field_fill(app.system, zone, fill, empty);
            }
        }
        // The lock toggles the HUD camera's 0xc8 asked for
        // (`ToggleMouseFlightLock`, its UI sound).
        let sounds =
            crate::hud_camera::take_lock_toggles(&mut app.hud_camera.borrow_mut(), &mut app.flight);
        if let Some(ui) = interface.ui() {
            for slot in sounds {
                ui.services.play_or_rewind_ui_sound_slot(slot);
            }
        }
        // StarSysUpdate's music on the sound layer: whether the background
        // music finished (`BindClientBackgroundMusic`, `IsFinished`) before
        // the frame, and the machine's change (`SetClientBackgroundMusic`)
        // after it.
        interface.with_sound(&mut |s| {
            app.background_music_finished = s.background_music_finished();
        });
        // The client's weapons (P5.6): the shots were fired before the
        // local server's tick (`after_interface`, D1287); the bolts' sweep
        // follows the frame's simulation.
        let options = crate::effect_spawn::SpawnOptions {
            effects: interface.game_option(crate::space_effects::OPT_EFFECTS) != 0,
            particles: interface.game_option(crate::space_effects::OPT_PARTICLES) != 0,
        };
        // `UpdateSpaceState` returns 6 at once without an active camera,
        // before its loading screen reset and its draw.
        let had_camera = app.cameras.active().is_some();
        if !had_camera {
            core.skip_frame_draw = true;
        }
        app.dust_background = interface.game_option(crate::space_scene::OPT_BACKGROUND) != 0;
        app.audio_option = interface.game_option(crate::engine_sound::OPT_AUDIO);
        app.surface_hits = interface.game_option(crate::hit_effects::OPT_SURFACE_HIT_EFFECTS) != 0;
        // The effects' walk: `GetGameOption(PARTICLEFX_LOD)` (the LOD
        // blend of `FParticleEffect::UpdateVisibility`) and
        // `ShouldSkipLocalServerTick()` (the frozen `TickDraw`).
        app.effects.walk.particle_lod =
            interface.game_option(crate::space_effects::OPT_PARTICLEFX_LOD) != 0;
        app.effects.walk.server_paused = core.clock.skip_local_server_tick(!core.multiplayer);
        app.splash_hits = interface.game_option(crate::hit_effects::OPT_SPLASH_HIT_EFFECTS) != 0;
        // The asteroid fields' options (`CliAsteroidUpdateFields`,
        // `CliDynamicAsteroidUpdate`).
        app.asteroid_options = crate::environment::dynamic_asteroids::AsteroidOptions {
            asteroids: interface.game_option(crate::environment::dynamic_asteroids::OPT_ASTEROIDS)
                != 0,
            objects: interface.game_option(crate::environment::dynamic_asteroids::OPT_OBJECTS) != 0,
            dynamic: interface
                .game_option(crate::environment::dynamic_asteroids::OPT_DYN_ASTEROIDS)
                != 0,
            effects: interface.game_option(crate::environment::dynamic_asteroids::OPT_EFFECTS) != 0,
            asteroid_ext: interface
                .game_option(crate::environment::dynamic_asteroids::OPT_ASTEROID_EXT),
        };
        // `GetFadeDuration`, which the docking camera's sequence reads.
        app.fade_duration = core.cinema.fade.duration;
        app.hud_views = hud_views(interface.ui(), app.closed_views);
        // The frame, with the engine's particle system for the HUD camera's
        // fire step; its 0x3006 broadcasts go to the interface after it.
        let mut next = 0;
        interface.with_fx(&mut |fx| {
            next = space_state::update(
                app,
                link,
                core.session.as_deref_mut(),
                &frame,
                skip,
                dt,
                space_state::WeaponsFrame { options, fx },
                &mut core.entry_fields,
            );
        });
        // `TickMaterialAnimationPlayback(dt)` at the end of the world step
        // (`space_state.cpp:1089`), which runs with an active camera unless
        // the local server's tick is skipped.
        if had_camera && !skip {
            let _profile = tick_profile::scope(ClientTickSection::WorldFx);
            interface.tick_material_animations(dt);
        }
        // The sound block (`space_state.cpp:1096-1101`): the active
        // camera's sound mode (`SetClientAudioMode(GetSoundMode())`), then
        // the mixer's tick with the camera (`TickClientSoundMixer`): the
        // listener takes its orientation, position and, from the camera as
        // the sound listener object, its velocity (PT73).
        if had_camera && let Some(mode) = app.cameras.active() {
            interface.set_client_audio_mode(mode.sound_mode());
            if let Some(camera) = app.cameras.active_camera() {
                let pose = camera.listener_pose();
                if interface.tick_sound_mixer(dt, Some(&pose)) {
                    core.sounds_ticked = true;
                }
            }
        }
        // The script camera's letterbox targets (`SetLetterboxTarget`),
        // then the bars on the active camera (`UpdateLetterbox`).
        // The last ring's exit in this frame's `TradeLaneDetachTick`:
        // `NnArrivalTextShowNamed` with the lane's space name.
        if let Some(name) = link.receiver.lanes.arrival_text.take() {
            let strid = player_system_strid(core.session.as_deref_mut(), app.system);
            if let Some(ui) = interface.ui() {
                crate::neuronet::arrival_text::show_named(
                    ui,
                    &mut core.nn_arrival_text,
                    name,
                    strid,
                );
            }
        }
        // The views the player's death (PT85), a dock's camera or a switch
        // to a piloting camera closed.
        if let Some(ui) = interface.ui() {
            close_hud_views(app, ui);
        }
        // The jump's tunnel fades, the arrival caption, and the NeuroNet's
        // screen flag, up while the player's ship jumps
        // (`FClientShipGameobj::SetJumpState` 1 and 0; PT204).
        for step in std::mem::take(&mut app.jump_presentation) {
            match step {
                crate::jump::JumpStep::FadeOut => core.cinema.fade.fade_out_coloured(
                    crate::jump::TUNNEL_FADE_COLOUR,
                    crate::jump::TUNNEL_FADE_OUT_TIME,
                ),
                crate::jump::JumpStep::FadeIn => core.cinema.fade.fade_in_coloured(
                    crate::jump::TUNNEL_FADE_COLOUR,
                    crate::jump::TUNNEL_FADE_IN_TIME,
                    true,
                ),
                crate::jump::JumpStep::PlayerCamera | crate::jump::JumpStep::Ended { .. } => {
                    let up = step == crate::jump::JumpStep::PlayerCamera;
                    core.nn_screen_up = up;
                    core.services.borrow_mut().nn_screen_up = up;
                }
                crate::jump::JumpStep::ArrivalCaption => {
                    let system = app.system;
                    let strid = player_system_strid(core.session.as_deref_mut(), system);
                    if let Some(ui) = interface.ui()
                        && let Some(id) =
                            crate::neuronet::arrival_text::ensure(ui, &mut core.nn_arrival_text)
                    {
                        crate::neuronet::arrival_text::show_system_arrival(ui, id, strid, false);
                    }
                }
                _ => {}
            }
        }
        apply_camera_effects(
            app,
            &mut core.cinema,
            &mut core.cursor_drawn,
            interface.ui(),
        );
        if let Some(mode) = app.cameras.active() {
            let camera = &mut app.cameras.camera_mut(mode).camera;
            let surface = (camera.surface.width, camera.surface.height);
            core.cinema.letterbox.update_space(
                Some((crate::cinema::space_camera_key(mode), camera)),
                surface,
                dt,
            );
        }
        // The camera-particles flashes of the space update and of the
        // scene's draw, then the space frame's `UpdateFade(dt)`, with a
        // positive step and the server's tick running
        // (`space_state.cpp:1125-1138`); its `DrawFade` is the engine
        // frame's.
        let camera = app.cameras.active().map(crate::cinema::space_camera_key);
        app.flashes.frame(
            &mut core.cinema.fade,
            dt,
            camera,
            !skip,
            dt > 0.0 && !core.clock.server_tick_paused(),
        );
        core.services.borrow_mut().letterbox = core.cinema.letterbox.visible();
        let broadcasts = std::mem::take(&mut app.hud_camera.borrow_mut().fire_broadcasts);
        if let Some(ui) = interface.ui() {
            for _ in 0..broadcasts {
                ui.broadcast(0x3006, 0, 0);
            }
        }
        sync_hud_camera(
            &mut self.hud_camera_active,
            Some(&*app),
            &mut core.keymap,
            &core.events,
        );
        sync_turret_face(&mut self.turret_face_active, Some(&*app), &core.events);
        if !skip && let Some(session) = core.session.as_deref_mut() {
            interface.with_fx(&mut |fx| {
                space_state::sweep_weapons(
                    app,
                    link,
                    session,
                    space_state::WeaponsFrame { options, fx },
                    dt,
                );
            });
        }
        // What the HUD reads of the player's ship at the next interface
        // update (`GetPlayerObjRW`; nothing changes the world before it).
        let ship = link
            .receiver
            .objects
            .find(link.receiver.player.character_id, 1)
            .and_then(|(_, o)| o.handle);
        core.services.borrow_mut().player_ship = ship.is_some();
        // The HUD camera's update: the visit scan, each visit told to the
        // server.
        if app
            .cameras
            .active_camera()
            .is_some_and(|c| !c.has_no_target())
            && let Some(session) = core.session.as_deref_mut()
        {
            let letterbox = interface
                .ui()
                .is_some_and(|ui| ui.services.letterbox_visible());
            let notices = self.visits.update(
                frame.frame_time,
                letterbox,
                session.world(),
                &link.receiver.objects,
                ship,
                &mut link.receiver.player.visited,
            );
            for data in notices {
                link.send(ToServer::Common(
                    game_sim::protocol::CommonMessage::SetVisitedState(
                        game_sim::protocol::common::SetVisitedState { data },
                    ),
                ));
            }
            // `UpdateHudHazardWarning(dt)`.
            #[allow(clippy::cast_possible_truncation)]
            core.hud_hazard.update(
                frame.frame_time as f32,
                session.world(),
                ship,
                &mut core.nn_voice_requests,
            );
        }
        // The HUD camera's draw (`HudCameraDraw`), which only the HUD
        // cameras' `DrawScene` runs (the script, death, static and docking
        // cameras draw the scene alone, `FGameCamera::DrawScene`): with the
        // camera watching an object and the interface and HUD options on,
        // the elements' `Render` (`HudElementListRender`).
        let watched = app.cameras.active_camera().and_then(|c| c.watched);
        let hud_camera = app
            .cameras
            .active()
            .is_some_and(crate::space_camera::SpaceCameraMode::is_hud_camera);
        let watching = watched.is_some() && hud_camera;
        core.script_camera = app.script_latch;
        core.sound_listener = listener_view(app);
        // `HudElementListSetTarget`: a HUD camera's attach targets the HUD
        // at the watched object when it is a client ship; another camera
        // (the script camera) leaves the target as it was. The watchers
        // let a target that died go.
        let is_ship = |h: game_sim::object::ObjHandle| {
            link.receiver.objects.iter().any(|(_, o)| {
                o.handle == Some(h) && o.kind == crate::objects::ClientObjectKind::Ship
            })
        };
        if app
            .cameras
            .active()
            .is_some_and(crate::hud_camera::is_hud_camera)
        {
            self.hud_target = watched.filter(|&w| is_ship(w));
        }
        // One the server destroyed is still there for the watchers (O64).
        if let (Some(h), Some(session)) = (self.hud_target, core.session.as_deref()) {
            self.hud_target = Some(session.world_ref().client_handle(h));
        }
        let camera_ship = self.hud_target.is_some_and(is_ship);
        let options = interface.game_option(crate::hud::maneuvers::OPT_INTERFACE_GROUP) != 0
            && interface.game_option(crate::hud::maneuvers::OPT_HUD) != 0;
        // The target view's wireframes (`SetViewObject`'s `PartCacheBuild`),
        // read from the engine when the player's target changes.
        if let (Some(session), Some(h)) = (core.session.as_deref_mut(), ship) {
            let world = session.world();
            let target = world
                .inspect(h)
                .and_then(|i| i.ship)
                .and_then(|s| s.target)
                .and_then(|t| world.get(t).map(|o| (o.simple.id, o.engine.instance)));
            match target {
                Some((id, root)) if app.view_wires.as_ref().is_none_or(|w| w.id != id) => {
                    if let Some((key, _)) = link.receiver.objects.find(id, 0) {
                        let mut built = None;
                        interface.with_scene(&mut |models| {
                            built = app.scene.view_wires(key, id, root, world.scene(), models);
                        });
                        app.view_wires = built.map(std::sync::Arc::new);
                    }
                }
                Some(_) => {}
                None => app.view_wires = None,
            }
        }
        let view_wires = app.view_wires.clone();
        let ship_wires = interface.game_option(neuron_client::engine::options::SHIP_WIRES) != 0;
        app.scene.waypoint = None;
        if let (Some(hud), Some(ui)) = (self.hud.as_mut(), interface.ui()) {
            let player = crate::hud::PlayerView {
                nav: Some(crate::best_path::NavView {
                    waypoints: &link.receiver.player.waypoints,
                    best_paths: &link.receiver.player.best_paths,
                    resolver: &mut link.receiver.player.base_resolver,
                }),
                world: core.session.as_deref_mut().map(|s| s.world()),
                ship,
                group: &link.receiver.player.formation,
                name: link
                    .receiver
                    .login
                    .selected
                    .as_ref()
                    .map_or(&[], |s| s.name.as_slice()),
                session_flags: link.receiver.player.session_flags,
                status_latches: Some(core.status_latches),
                connection_id: link.receiver.login.connection_id,
                equipment: &link.receiver.player.equipment,
                mouse_flight_unlocked: app.flight.is_unlocked(&frame),
                mouse_flight_hold_reached: app.flight.hold_reached(),
                camera_ship,
                // The render below (`if watching && options`).
                hud_renders: watching && options,
                objects: Some(&link.receiver.objects),
                visited: Some(&link.receiver.player.visited),
                frame_time: frame.frame_time,
                view_wires,
                key_bindings: status_bindings(
                    &core.keymap,
                    &core.preferences.key_names,
                    ui.catalogs.as_deref(),
                ),
            };
            crate::hud::update_flight(ui, hud, player);
            // The frame's hits on the player's ship flash the damage
            // arrows (`GetHudDamageIndicator()->Flash*`, D1117).
            let flashes = std::mem::take(&mut app.damage_flashes);
            if let (Some(session), Some(h)) = (core.session.as_deref_mut(), ship) {
                let world = session.world();
                if let Some(o) = world.get(h) {
                    let transform =
                        neuron_core::math::Transform::new(o.engine.orientation, o.engine.position);
                    let (radius, center) = world.physical_radius_r(h);
                    crate::hud::damage_indicator::apply_flashes(
                        ui, &flashes, &transform, radius, center,
                    );
                }
            }
            // The scene is drawn before the HUD's render in the reference
            // (`SpaceCameraRenderSlot78`), so its waypoint marker shows the
            // waypoint as the last frame's render left it.
            app.scene.waypoint = core
                .session
                .as_deref_mut()
                .and_then(|s| crate::hud::waypoint::mark(ui, s.world(), ship_wires));
            if watching && options {
                // What the steering arrow reads: the ship's behaviour
                // manager's +0x168 byte and its trade lane, the mouse
                // flight's lock and hold, the skipped tick.
                let world = core.session.as_deref_mut().map(|s| &*s.world());
                let ship_shows = match (world, ship) {
                    (Some(w), Some(h)) => {
                        let by_manager = w.behavior_manager(h).is_none_or(|m| m.state.field_168);
                        let in_lane = w
                            .get(h)
                            .and_then(|o| o.as_ship())
                            .is_some_and(|s| s.using_tradelane);
                        by_manager && !in_lane
                    }
                    _ => true,
                };
                let steer = crate::hud::steer::SteerFrame {
                    ship_shows,
                    locked: app.flight.is_locked(&frame),
                    hold_reached: app.flight.hold_reached(),
                    skip_tick: core.clock.skip_local_server_tick(!core.multiplayer),
                    ..Default::default()
                };
                // The scene: the shared world, the player's ship and the
                // listener camera (the active space camera).
                let scene = match (
                    core.session.as_deref_mut(),
                    app.cameras.active_camera().map(|c| c.camera),
                ) {
                    (Some(session), Some(listener)) => Some(crate::hud::RenderScene {
                        world: session.world(),
                        ship,
                        listener,
                        system: app.system,
                        objects: &mut link.receiver.objects,
                        visited: Some(&link.receiver.player.visited),
                        radiation_warning: core.hud_hazard.radiation,
                        ping: link.transport.ping_delay(),
                    }),
                    _ => None,
                };
                // The waypoint's route state (decision O66).
                // The player's fields are borrowed one by one: the scene
                // holds its visit flags.
                let waypoint_frame = crate::hud::WaypointFrame {
                    cleared: std::mem::take(&mut link.receiver.player.waypoints.cleared),
                    route: crate::hud::waypoint::WaypointRoute {
                        waypoints: &mut link.receiver.player.waypoints,
                        best_paths: &link.receiver.player.best_paths,
                        resolver: &mut link.receiver.player.base_resolver,
                    },
                    system: app.system,
                    paused: core.clock.skip_local_server_tick(!core.multiplayer),
                };
                core.oracle_hud_renders += 1;
                #[allow(clippy::cast_possible_truncation)]
                let out = crate::hud::render(
                    ui,
                    hud,
                    frame.frame_time as f32,
                    scene,
                    steer,
                    Some(waypoint_frame),
                );
                for message in out.packets {
                    link.send(message);
                }
                // The alerts' voice lines, then the waypoint's
                // `NnVoiceEnqueue("objective_reached", 0)`.
                for line in out.voice_lines {
                    core.nn_voice_requests.push((line, false));
                }
                for _ in 0..out.voices {
                    core.nn_voice_requests
                        .push((neuron_core::id::create_id(b"objective_reached"), false));
                }
                // `GetAimPoint`, read at the HUD camera's next update.
                if let Some(aim) = crate::hud::aim_point(ui, hud) {
                    app.hud_camera.borrow_mut().aim_point = aim;
                }
            }
            crate::hud::targetable_objects::hide_alerts_in_letterbox(ui);
        }
        // The space camera's scene (P5.4c): the star sphere and the
        // objects' models, posed after the frame's simulation.
        if let Some(session) = core.session.as_deref_mut() {
            let options = crate::space_scene::SceneOptions::read(|i| interface.game_option(i));
            let effects = interface.game_option(crate::space_effects::OPT_EFFECTS) != 0;
            let lighting = crate::scene_lights::LightingOptions {
                lighting: interface.game_option(crate::scene_lights::OPT_LIGHTING) != 0,
                ambient: interface.game_option(crate::scene_lights::OPT_AMBIENT),
                effects: 1.0 - f64::from(app.effects.walk.generic_effect_perf) >= 0.999,
            };
            #[allow(clippy::cast_possible_truncation)]
            let now = core.clock.elapsed() as f32;
            #[allow(clippy::cast_possible_truncation)]
            let dt = frame.frame_time as f32;
            let world = session.world();
            // The space draw's asteroid fields (`CliAsteroidTickFields` in
            // `SpaceObjDrawPass`): the billboards' rocks placed from the
            // shared `rand` for the frame the camera draws, while the
            // camera's cut is still up (PT75).
            // The jump arm draws the tunnel and returns before them.
            let tunnel = link
                .receiver
                .jumps
                .player_in_tunnel(link.receiver.player.character_id);
            let in_tunnel = tunnel.is_some();
            // `SelectFieldControllers` as the draw begins (PT77).
            space_state::select_draw_fields(app, in_tunnel);
            #[cfg(feature = "volumetric-nebula")]
            space_state::begin_volumes(app, in_tunnel, core.clock.elapsed());
            if !in_tunnel {
                let mut rng = std::mem::take(&mut link.receiver.objects.rand);
                space_state::regen_ring_dust(app, &mut core.entry_fields, &mut rng);
                let planes = space_state::extend_billboards(app, &mut core.entry_fields);
                place_space_billboards(app, Some(&*world), &mut core.entry_fields, &mut rng);
                for (field, planes) in planes {
                    if let Some(block) = core.entry_fields.fields[field].billboards.as_mut() {
                        block.fade_planes = planes;
                    }
                }
                link.receiver.objects.rand = rng;
                let fields = &mut core.entry_fields;
                interface.with_fx(&mut |fx| space_state::sweep_dynamic_rocks(app, fields, fx));
            }
            app.scene.record = core.oracle.is_some();
            app.scene.envmap_slot = core.preferences.perf.envmap_slot();
            let fields = &mut core.entry_fields;
            // The clouds' cut draws from the shared `rand` after the
            // billboards', as `DrawCloudsPanels` follows `CliAsteroidTickFields`.
            let mut rng = std::mem::take(&mut link.receiver.objects.rand);
            let cut = app.cameras.active_camera().is_some_and(|c| c.cut);
            let paused = core.clock.skip_local_server_tick(!core.multiplayer);
            interface.with_scene(&mut |models| {
                space_state::update_scene(
                    app, link, world, fields, models, options, lighting, now, dt,
                );
                // The fields' update runs with the frame's simulation.
                if !paused {
                    space_state::update_bands(app, fields, now);
                }
                if in_tunnel {
                    app.effects.band_pieces.clear();
                    app.effects.ring_pieces.clear();
                    app.effects.ring_dust.clear();
                    app.effects.exclusion_shell = None;
                    app.effects.asteroid_fields.clear();
                    app.effects.cloud_fans = (Vec::new(), None);
                    app.effects.tractor_beams.clear();
                } else {
                    space_state::load_field_meshes(fields, models);
                    space_state::billboard_fans(app, fields, models, lighting, now);
                    space_state::ring_pieces(app, fields, models);
                    space_state::ring_dust(app, fields, models);
                    let longest = space_state::field_cubes(app, fields, world, lighting, now);
                    #[cfg(feature = "volumetric-nebula")]
                    space_state::draw_volumes(
                        app,
                        longest.map(|(x, cube)| crate::environment::volume::AsteroidFade {
                            end: x.fill as f32,
                            band: x.band as f32,
                            cube: cube as f32,
                        }),
                    );
                    #[cfg(not(feature = "volumetric-nebula"))]
                    let _ = longest;
                    space_state::exclusion_shell(app, models);
                    space_state::draw_clouds(app, models, cut, &mut rng);
                    if effects {
                        space_state::draw_tractor_beams(app, world, &mut rng);
                    }
                }
            });
            space_state::end_scene(app, tunnel);
            link.receiver.objects.rand = rng;
            // The port-only `playership` record of the space entry's
            // player ship creation.
            if let Some(note) = link.receiver.player.ship_note.take()
                && let Some(run) = core.oracle.as_mut()
            {
                let frame = run.script.frame();
                run.layout
                    .push(crate::oracle::environment::player_ship_line(frame, &note));
            }
            // The `debrislife` records of this frame's debris (PT48).
            let lives = std::mem::take(&mut app.destruction.life_notes);
            if let Some(run) = core.oracle.as_mut() {
                let frame = run.script.frame();
                for note in &lives {
                    run.layout
                        .push(crate::oracle::environment::debris_life_line(frame, note));
                }
            }
            // The port-only `shatter` records of this frame's shatters.
            let shatters = std::mem::take(&mut app.destruction.shatter_notes);
            if let Some(run) = core.oracle.as_mut() {
                let frame = run.script.frame();
                for note in &shatters {
                    run.layout
                        .push(crate::oracle::environment::shatter_line(frame, note));
                }
            }
            // `SpaceDustUpdate`'s `spacedust` record, each update.
            if let (Some(run), Some((camera, detail, background))) =
                (core.oracle.as_mut(), app.dust_note.take())
            {
                let frame = run.script.frame();
                run.layout.push(crate::oracle::environment::space_dust_line(
                    frame, &camera, detail, background, &app.dust,
                ));
            }
            // `StarSysUpdate`'s `nebulaupdate`, after the dust, and
            // `SelectFieldControllers`' `spacefields`, once a frame where
            // the reference writes one per draw pass.
            if let Some(run) = core.oracle.as_mut() {
                let frame = run.script.frame();
                if let Some(byte) = app.nebula_flash.take() {
                    run.script.note_nebula_flash(byte);
                }
                if let Some((camera, cut, dt)) = app.nebula_update_note.take() {
                    run.layout
                        .push(crate::oracle::environment::nebula_update_line(
                            frame, camera, cut, dt,
                        ));
                }
                // `CliDynamicAsteroidUpdate`'s `dynast` (neb1 f364).
                for note in std::mem::take(&mut app.dynast_notes) {
                    run.layout
                        .push(crate::oracle::environment::dynast_line(frame, &note));
                    for place in &note.places {
                        run.layout
                            .push(crate::oracle::environment::dynplace_line(frame, place));
                    }
                    // The port-only `dyncontact` trace (neb1 f296).
                    run.layout
                        .push(crate::oracle::environment::dyncontact_line(frame, &note));
                }
                if let Some(camera) = app.fields_note.take() {
                    run.layout
                        .push(crate::oracle::environment::space_fields_line(
                            frame,
                            camera,
                            &app.fields,
                            app.nebulae.as_deref().unwrap_or_default(),
                        ));
                }
                // The end of `DrawScene`'s `fogclear` (D2037).
                if let Some(note) = app.fog_clear_note.take() {
                    run.layout
                        .push(crate::oracle::environment::fog_clear_line(frame, &note));
                }
            } else {
                app.nebula_update_note = None;
                app.nebula_flash = None;
                app.dynast_notes.clear();
                app.fields_note = None;
                app.fog_clear_note = None;
            }
            // PT10: the danger scan's `musicscan` session record.
            if let Some(note) = app.music_scan_note.take()
                && let Some(run) = core.oracle.as_mut()
            {
                run.script
                    .note_music_scan(note.scans, note.hostile, note.danger, note.state);
            }
            // The port-only `piecemodel` (PT48), as the scene makes a split
            // piece's entry.
            if let Some(run) = core.oracle.as_mut() {
                let frame = run.script.frame();
                for note in &app.scene.piece_notes {
                    run.layout
                        .push(crate::oracle::environment::piece_model_line(frame, note));
                }
            }
            // `OracleOnSpaceCamera` and `OracleOnEnqueue`: the scene's
            // records, which the next dump writes (D1435); the jump arm
            // returns before them, so the last scene's stay.
            if let Some(run) = core.oracle.as_mut()
                && !app.scene.jump_arm
                && let Some(camera) = app.cameras.active_camera()
            {
                let frame = run.script.frame();
                run.script.scene_begin();
                run.script
                    .scene_record(crate::oracle::environment::space_camera_line(
                        frame,
                        &camera.camera,
                        app.draw_range,
                    ));
                for note in &app.scene.notes {
                    run.script
                        .scene_record(crate::oracle::environment::space_object_line(frame, note));
                }
                let view = {
                    let mut view_camera = camera.camera;
                    view_camera.view_transform()
                };
                for (id, radius, flag, lighting) in &app.scene.light_notes {
                    run.script
                        .scene_record(crate::oracle::environment::object_light_line(
                            frame, *id, *radius, *flag, lighting, &view,
                        ));
                }
            }
        }
        if let Some(change) = app.music_change.take() {
            let frame = core.frame;
            let oracle = &mut core.oracle;
            interface.with_sound(&mut |s| {
                // In the oracle mode the call is logged (`audio.jsonl`).
                let mut logged;
                let s: &mut dyn SoundCalls = match oracle.as_mut() {
                    Some(r) => {
                        logged = crate::audio::Logged {
                            inner: s,
                            log: &mut r.audio,
                            frame,
                        };
                        &mut logged
                    }
                    None => s,
                };
                let _ =
                    s.set_background_music(change.track, u32::from(change.no_fade), change.fade);
            });
        }
        // `LoadingScreenReset` at the frame's end.
        if had_camera {
            let now = (core.now)();
            core.loading_screen.reset(interface.ui(), now);
        }
        // The frame's messages open the log in the frame that posts them.
        cx.apply_story_events();
        next
    }
}

/// The key map's files once start-up loaded the map (`run` registers
/// `IDR_ALWAYS_PRESENT` first): the space state's groups read none.
struct LoadedKeyMap;

impl crate::keymap::KeyMapFiles for LoadedKeyMap {
    fn base(&mut self) -> (Option<Vec<u8>>, String) {
        (None, crate::keymap::KEY_MAP_PATH.to_string())
    }
    fn user(&mut self) -> Option<Vec<u8>> {
        None
    }
}

/// `StopAllClientSounds` on the client's sounds, logged in the oracle mode
/// (`audio.jsonl`).
fn stop_all_client_sounds<I: Interface, C: Clock>(cx: &mut ClientContext<'_, I, C>) {
    with_client_sounds(cx, &mut |s| s.stop_all_except(0));
}

/// The windows' UI sound calls and the requests' sound pauses
/// ([`ClientServiceState::sound_requests`]), in call order, on the
/// client's sounds (D1306); the pauses logged in the oracle mode, the UI
/// sounds not (the reference's `audio.jsonl` has no hook in them).
pub(crate) fn apply_sound_pauses<I: Interface, C: Clock>(cx: &mut ClientContext<'_, I, C>) {
    let requests = std::mem::take(&mut cx.core.services.borrow_mut().sound_requests);
    if requests.is_empty() {
        return;
    }
    let mut table = std::mem::take(&mut cx.core.ui_sound_table);
    with_client_sounds(cx, &mut |s| {
        crate::ui_sounds::play_requests(s, &mut table, &requests);
    });
    cx.core.ui_sound_table = table;
}

/// `f` on the client's sounds, logged in the oracle mode (`audio.jsonl`).
fn with_client_sounds<I: Interface, C: Clock>(
    cx: &mut ClientContext<'_, I, C>,
    f: &mut dyn FnMut(&mut dyn SoundCalls),
) {
    let frame = cx.core.frame;
    let oracle = &mut cx.core.oracle;
    cx.interface.with_sound(&mut |s| {
        let mut logged;
        let s: &mut dyn SoundCalls = match oracle.as_mut() {
            Some(r) => {
                logged = crate::audio::Logged {
                    inner: s,
                    log: &mut r.audio,
                    frame,
                };
                &mut logged
            }
            None => s,
        };
        f(s);
    });
}

/// `NnSystemShutdown` over the client's two NeuroNet windows (nothing
/// without an interface), its two maps, the story star and its mission
/// message.
fn nn_system_shutdown<I: Interface, C: Clock>(cx: &mut ClientContext<'_, I, C>) {
    // The reveals made before the shutdown, while the map exists.
    cx.core.apply_knowledge_reveals();
    if let Some(ui) = cx.interface.ui() {
        crate::neuronet::system_shutdown(
            ui,
            &mut cx.core.nn_main_button,
            &mut cx.core.nn_arrival_text,
        );
        // What the bar's windows asked for as they went: the forced
        // mission log resumes the game it paused.
        cx.core.serve_step_requests(ui);
    }
    // `KnowledgeMapDestroy`, `InfocardMapDestroy`.
    cx.core.knowledge_map = None;
    cx.core.panel_sources.free_infocard_map();
    story_star_reset(cx);
    // `NnMissionMessageDestroy`, last: a window that paused the game
    // resumes it in its destructor, so its `ResumePausedClientSounds` is
    // made here, before what the caller does next (PT24: at the exit no
    // frame follows to apply it).
    cx.destroy_mission_message();
    apply_sound_pauses(cx);
}

/// The creation page's pilot ([`crate::intro::pilot_preview::serve`]), while
/// the menu is `up`; its body goes with it.
fn serve_pilot_window<I: Interface, C: Clock>(cx: &mut ClientContext<'_, I, C>, up: bool) {
    let core = &mut cx.core;
    if core.create_page.is_none() && core.pilot_body.is_none() {
        return;
    }
    let game = core.session.as_deref().map(|s| s.world_ref().data());
    let (portraits, body) = (&mut core.portraits, &mut core.pilot_body);
    cx.interface
        .with_ui_sound_and_instances(&mut |mut ui, _, engine| {
            let Some(engine) = engine else { return };
            let dt = ui.as_deref().map_or(0.0, |ui| ui.frame_time as f32);
            let ui = ui.as_deref_mut().filter(|_| up);
            crate::intro::pilot_preview::serve(ui, engine, game, portraits, body, dt);
        });
}

/// `StoryStarReset`: the queue (unless kept) and the banner.
fn story_star_reset<I: Interface, C: Clock>(cx: &mut ClientContext<'_, I, C>) {
    let single = !cx.core.multiplayer;
    let core = &mut cx.core;
    let mut host = ClientStoryHost {
        ui: cx.interface.ui(),
        world: core.session.as_deref_mut().map(|s| s.world()),
        single,
        sends: Vec::new(),
    };
    core.story_star.reset(&mut host);
}

/// Client state 3 (`GF`, a base; `gameflow.cpp:528-600`, P5.9): the first
/// frame enters the player's base (`EnterGameflowBase`), each frame after
/// it steps the base (`UpdateGameflowBaseFrame`), and `Destroy` leaves it
/// (`LeaveGameflowBase`). The first frame also starts the NeuroNet bar
/// (`NnSystemInit(true)`, `neuronet::main_button`) and `Destroy` ends it
/// (`NnSystemShutdown`, [`crate::neuronet::system_shutdown`]); the black
/// frame before the base is entered draws nothing yet.
#[derive(Debug, Default)]
pub struct Gameflow {
    state: crate::base::gameflow::GameflowState,
    /// The current room's camera after the frame's update, which the
    /// frame's scene is drawn through (`RoomControlDraw`'s camera).
    room_camera: Option<neuron_client::engine::camera::ViewCamera>,
}

/// `gameflow.cpp`, for the state's reports.
const GAMEFLOW_CPP: &str = "Client\\gf\\Gameflow.cpp";

impl Gameflow {
    /// [`with_location_host`] with the state's flags beside it; then what
    /// the sequences asked of the gameflow goes to the state.
    fn with_location<I: Interface, C: Clock, R>(
        &mut self,
        cx: &mut ClientContext<'_, I, C>,
        f: impl FnOnce(
            &mut crate::base::gameflow::GameflowState,
            &mut LocationController,
            &mut dyn crate::base::location_controller::LocationServer,
            &mut dyn crate::base::location_controller::LocationHost,
        ) -> R,
    ) -> Option<R> {
        let frame = cx.core.frame;
        let state = &mut self.state;
        let (out, effects) = with_location_host(cx, |controller, server, host| {
            f(state, controller, server, host)
        })?;
        // What the sequences asked of the gameflow (`HoldGameflowTime`:
        // two frames on from this one).
        if effects.hold {
            self.state.hold_until_frame = frame.wrapping_add(2);
        }
        if let Some(ms) = effects.arrival_delay_ms {
            self.state.arrival_delay_ms = ms;
        }
        if let Some(locked) = effects.hotspot_lock {
            self.state.hotspot_lock = locked;
            // `G_HotspotInputLock`, which the gameflow's hotspot handler
            // reads.
            let hotspots = Rc::clone(&cx.core.events.borrow().hotspots);
            hotspots.borrow_mut().locked = locked;
        }
        Some(out)
    }
}

/// The calls waiting on the Gf ship (`GfObjectShip()`), made by an empty
/// step of the location's host; nothing without one.
fn run_gf_ship_calls<I: Interface, C: Clock>(cx: &mut ClientContext<'_, I, C>) {
    let waiting = cx.core.link.as_ref().is_some_and(|l| {
        l.receiver
            .player
            .gf_ship
            .as_ref()
            .is_some_and(|calls| !calls.is_empty())
    });
    if waiting {
        let _ = with_location_host(cx, |_, _, _| ());
    }
}

/// `f` with the location controller, its server over the client's link and
/// its host over the client's parts; then the host's base change goes to
/// the selected character (`G_PlayerBaseId`, `G_PlayerFactionScratch`) and
/// a failed synchronisation asks single player to quit or disconnects
/// multiplayer. `f`'s answer and what the sequences asked of the gameflow;
/// without a link or a session's data, `f` does not run. On multiplayer's
/// pages without a connection it runs over [`ClientCore::between_servers`].
fn with_location_host<I: Interface, C: Clock, R>(
    cx: &mut ClientContext<'_, I, C>,
    f: impl FnOnce(
        &mut LocationController,
        &mut dyn crate::base::location_controller::LocationServer,
        &mut crate::base::location_host::ClientLocationHost<'_>,
    ) -> R,
) -> Option<(R, crate::base::location_host::GameflowEffects)> {
    let between = cx.core.enter_between_servers();
    let out = location_host_step(cx, f);
    if between {
        cx.core.leave_between_servers();
    }
    out
}

/// [`with_location_host`] over the session and the link there are.
fn location_host_step<I: Interface, C: Clock, R>(
    cx: &mut ClientContext<'_, I, C>,
    f: impl FnOnce(
        &mut LocationController,
        &mut dyn crate::base::location_controller::LocationServer,
        &mut crate::base::location_host::ClientLocationHost<'_>,
    ) -> R,
) -> Option<(R, crate::base::location_host::GameflowEffects)> {
    let (interface, core) = (&mut cx.interface, &mut cx.core);
    let source = core.session.as_mut()?.world().data_host()?;
    let game = core.session.as_mut()?.world().data_arc();
    core.apply_rtc_slider(&game);
    let single_player = !core.multiplayer;
    let frame = core.frame;
    // `GetPlayerShipArchetypeId`: the player's ship archetype as the
    // server last set it (`SendServerSetShipArch`), not the selected
    // character's record, which the story's later changes leave stale.
    let player_ship_archetype = core
        .link
        .as_ref()
        .map_or(0, |l| l.receiver.player.ship_arch);
    // `GetPlayerEquipDescList`: the player's equipment as the server last
    // set it, which the player's ship on its pad shows.
    let player_equipment: Vec<crate::base::equip_visuals::LoadoutItem> =
        core.link.as_ref().map_or_else(Vec::new, |l| {
            l.receiver
                .player
                .equipment
                .iter()
                .map(crate::base::equip_visuals::LoadoutItem::from_record)
                .collect()
        });
    let player_connection = core
        .link
        .as_ref()
        .map_or(0, |l| l.receiver.login.connection_id);
    // A group's mission on a server (slot 114).
    if let Some(player) = core.link.as_mut().map(|l| &mut l.receiver.player) {
        let (answered, acceptor) = player.group_mission;
        let offer = crate::base::script_sequence::GroupOffer {
            multiplayer: !single_player,
            answered,
            acceptor,
            connection: player_connection,
            news: std::mem::take(&mut player.group_mission_news),
            ..Default::default()
        };
        core.location_parts.sequences.set_group_offer(offer);
    }
    // `StartEngineSound`'s engines: each engine of the player's equipment,
    // its companion's loop and rumble sounds, and the ship's nozzles.
    let weapon_data = core.weapon_data();
    let cli = weapon_data.cli;
    let light_archs = weapon_data.lights;
    let lods = crate::arch_lod::ArchLods {
        db: weapon_data.lods,
        globals: core
            .preferences
            .perf
            .applied(b"level_of_detail")
            .filter(|&v| v >= 0.0)
            .map_or((false, 1.0), crate::arch_lod::LodContext::level_of_detail),
    };
    let engine_sounds = core.link.as_ref().map_or_else(Default::default, |l| {
        let engines = l
            .receiver
            .player
            .equipment
            .iter()
            .filter(|e| {
                game.archetypes
                    .equipment
                    .get(&e.arch_id)
                    .is_some_and(|a| a.class() == 0xC)
            })
            .filter_map(|e| match cli.equipment(e.arch_id) {
                Some(crate::cli_arch::EqCompanion::Engine(c)) => {
                    Some((c.character_loop_sound, c.rumble_sound))
                }
                _ => None,
            })
            .collect();
        // `StartEngineEffects`: the first engine of the list, its
        // companion's flame effect.
        let flame = l
            .receiver
            .player
            .equipment
            .iter()
            .find(|e| {
                game.archetypes
                    .equipment
                    .get(&e.arch_id)
                    .is_some_and(|a| a.class() == 0xC)
            })
            .map(|e| match cli.equipment(e.arch_id) {
                Some(crate::cli_arch::EqCompanion::Engine(c)) => c.flame_effect,
                _ => 0,
            });
        crate::base::location_host::EngineSounds {
            flame,
            engines,
            nozzles: game
                .archetypes
                .ships
                .get(&player_ship_archetype)
                .map_or(0, |s| s.num_exhaust_nozzles),
        }
    });
    // `NnRepair::PlayerNeedsRepair` over `G_PlayerHealthScale` (0 before
    // a character is selected), the collision groups and the equipment.
    let player_needs_repair = core.link.as_ref().is_some_and(|l| {
        let selected = l.receiver.login.selected.as_ref();
        crate::neuronet::repair::player_state_needs_repair(
            selected.map_or(0.0, |r| r.hull_status),
            selected.map_or(&[][..], |r| &r.collision_groups),
            &l.receiver.player.equipment,
            &game.archetypes.equipment,
        )
    });
    // The player's collision groups, whose destroyed ones the player's
    // ship on its pad has lost.
    let player_collision_groups = core
        .link
        .as_ref()
        .and_then(|l| l.receiver.login.selected.as_ref())
        .map_or_else(Vec::new, |r| r.collision_groups.clone());
    // The calls on the Gf ship since the last step.
    let gf_ship_calls = core
        .link
        .as_mut()
        .and_then(|l| l.receiver.player.gf_ship.take())
        .unwrap_or_default();
    // `CheckLaunchEquipment`'s finds in the player's equipment.
    let launch_equipment = core.link.as_ref().map_or_else(Default::default, |l| {
        crate::base::location_host::LaunchEquipment::of(&l.receiver.player.equipment, &game)
    });
    let mut f = Some(f);
    let mut out = None;
    let mut change = None;
    let mut failed = false;
    let mut forget_objective = false;
    let mut effects = crate::base::location_host::GameflowEffects::default();
    let mut voices = Vec::new();
    let mut gf_ship_stands = false;
    interface.with_ui_sound_and_instances(&mut |ui, sound, engine| {
        let (Some(link), Some(f)) = (core.link.as_mut(), f.take()) else {
            return;
        };
        let mut server = crate::base::location_controller::LinkServer {
            link,
            session: core.session.as_deref_mut(),
            now: &mut *core.now,
            look: &mut |elapsed| core.entry_wait.look(elapsed),
        };
        let (oracle, layout, audio) = match core.oracle.as_mut() {
            Some(r) => (
                Some(&mut r.script),
                Some((&mut r.layout, frame)),
                Some(&mut r.audio),
            ),
            None => (None, None, None),
        };
        let surface = ui.as_deref().map_or((1024, 768), |u| {
            let s = u.camera.surface;
            (s.width.cast_unsigned(), s.height.cast_unsigned())
        });
        // In the oracle mode every call into the client's sounds is
        // logged (`audio.jsonl`).
        let mut logged;
        let sound: &mut dyn crate::audio::SoundCalls = match audio {
            Some(log) => {
                logged = crate::audio::Logged {
                    inner: sound,
                    log,
                    frame,
                };
                &mut logged
            }
            None => sound,
        };
        let mut host = core
            .location_parts
            .host(&source, sound, ui, oracle, single_player);
        host.surface = surface;
        host.arrival_text = Some(&mut core.nn_arrival_text);
        host.game = Some(&game);
        host.player_ship_archetype = player_ship_archetype;
        host.light_archs = Some(light_archs.clone());
        host.lods = Some(lods.clone());
        host.player_equipment = player_equipment.clone();
        host.player_collision_groups = player_collision_groups.clone();
        host.player_needs_repair = player_needs_repair;
        host.player_connection = player_connection;
        host.engine = engine.map(|e| -> &mut dyn InstanceEngine { e });
        host.bind_reverb();
        host.layout = layout;
        host.cinema = Some(&mut core.cinema);
        host.skip_latch = core.preferences.perf.skip_transition_latch();
        host.envmap_slot = core.preferences.perf.envmap_slot();
        host.dealer_input = Some(core.panel_inputs.borrow().inventory.clone());
        host.launch_equipment = launch_equipment;
        host.engine_sounds = engine_sounds.clone();
        host.events = Some(&core.events);
        host.run_gf_ship_calls(&gf_ship_calls);
        out = Some(f(&mut core.location, &mut server, &mut host));
        gf_ship_stands = host.gf_ship_stands();
        change = host.base_change;
        failed = host.sync_failed;
        forget_objective = host.forget_objective;
        effects = host.effects;
        voices = std::mem::take(&mut host.voice_requests);
    });
    // A window closed in the waits: the game ends as from its frame.
    core.quit_posted |= core.entry_wait.end(&mut core.held_keys);
    if let Some(l) = core.link.as_mut() {
        l.receiver.player.gf_ship = gf_ship_stands.then(Vec::new);
    }
    // The windows' requests the base's step queued (the navigation bar's
    // `HudPostCommand`, decision O70), served as the step returns.
    if let Some(ui) = interface.ui() {
        core.serve_step_requests(ui);
    }
    // The base's `NnVoiceEnqueue(id, 0)` lines, for the client's queue.
    core.nn_voice_requests
        .extend(voices.into_iter().map(|id| (id, false)));
    // `StoryStarForgetLastObjective`: the base has loaded.
    if forget_objective {
        core.story_star.forget_last_objective();
    }
    // `SetGameflowLocationBase`, on a base's entry (its leave keeps it).
    if let Some(c) = change
        && c.base != 0
    {
        core.gameflow_location_base = c.base;
    }
    if let Some(c) = change
        && let Some(r) = core
            .link
            .as_mut()
            .and_then(|l| l.receiver.login.selected.as_mut())
    {
        let world = core.session.as_deref().map(|s| s.world_ref());
        crate::receiver::set_player_base(r, c.base, world);
        r.location_id = c.location;
    }
    if failed {
        if single_player {
            core.quit_requested = true;
        } else if let Some(l) = core.link.as_mut() {
            l.receiver.login.server_disconnected = true;
        }
    }
    out.map(|out| (out, effects))
}

impl<I: Interface, C: Clock> Environment<ClientContext<'_, I, C>> for Gameflow {
    fn kind(&self) -> EnvironmentKind {
        EnvironmentKind::Gameflow
    }
    /// `GF::Resize`: `ResetGameflowRoomLetterbox`.
    fn resize(&mut self, cx: &mut ClientContext<'_, I, C>, _width: i32, _height: i32) {
        cx.core.reset_room_letterbox();
    }
    /// `GF::Init(Param)`.
    fn init(&mut self, _cx: &mut ClientContext<'_, I, C>, param: i32) -> bool {
        self.state.init(param)
    }
    /// `GF::Destroy`: the base left, `NnSystemShutdown`, then no first frame
    /// pending.
    fn destroy(&mut self, cx: &mut ClientContext<'_, I, C>) {
        let _ = self.with_location(cx, |_, controller, server, host| {
            crate::base::gameflow::leave_gameflow_base(controller, server, host);
        });
        nn_system_shutdown(cx);
        self.state.destroy();
        self.room_camera = None;
    }
    fn resume(&mut self, _cx: &mut ClientContext<'_, I, C>) {}
    /// The navigation bar's click, before the interface's update as the
    /// reference runs it inside the input (D1721): the bar's update of the
    /// same frame finds a character's click it left pending, and moves its
    /// tabs.
    fn before_interface(&mut self, cx: &mut ClientContext<'_, I, C>) {
        if cx.core.quit_requested || !self.state.base_entered {
            return;
        }
        let bar = cx.interface.ui().map(|ui| nav_bar::input_due(ui));
        if !bar.is_some_and(|(clicked, _)| clicked) {
            return;
        }
        let _ = self.with_location(cx, |state, controller, server, host| {
            crate::base::gameflow::base_click(state, controller, server, host);
        });
    }
    /// The hotspot events of the interface update's input, and their
    /// `GFObjSelect`, before the local server's tick (D1723); the offer
    /// boxes answered in that update, and their `MissionResponse` (D2016);
    /// a click the update itself gave the navigation bar, and its pending
    /// character click once that update found it due (D1721).
    fn after_interface(&mut self, cx: &mut ClientContext<'_, I, C>) {
        if cx.core.quit_requested || !self.state.base_entered {
            return;
        }
        let pending = {
            let events = cx.core.events.borrow();
            let tracker = events.hotspots.borrow();
            !tracker.events.is_empty()
        } || cx
            .interface
            .ui()
            .is_some_and(|ui| crate::neuronet::offer_dialog::answer_pending(ui));
        let bar = cx.interface.ui().map(|ui| nav_bar::input_due(ui));
        let (clicked, character_due) = bar.unwrap_or_default();
        if !pending && !clicked && !character_due {
            return;
        }
        let _ = self.with_location(cx, |state, controller, server, host| {
            crate::base::gameflow::base_input(state, character_due, controller, server, host);
        });
    }
    /// The current room's camera, which `RoomControlDraw` draws the room
    /// through.
    fn scene_camera(&mut self) -> Option<crate::client_state::SceneCamera> {
        self.room_camera.map(crate::client_state::SceneCamera::Room)
    }
    /// `GF::Update`: the first frame enters the player's base (a location
    /// other than 0 in multiplayer is reported and dropped); then, unless
    /// the client is quitting, the base frame's answer; otherwise 0.
    fn update(&mut self, cx: &mut ClientContext<'_, I, C>, _dt: f32) -> i32 {
        if self.state.first_frame_pending {
            self.state.first_frame_pending = false;
            // `NnSystemInit(true)`: the NeuroNet bar.
            let single_player = !cx.core.multiplayer;
            if let Some(ui) = cx.interface.ui() {
                crate::neuronet::main_button::system_init(
                    ui,
                    &mut cx.core.nn_main_button,
                    true,
                    single_player,
                );
                cx.core.install_panel_maker(ui);
                // `NnSystemInit`'s `G_bNnStoryStarKeepPending = 0`.
                cx.core.story_star.keep_pending = false;
            }
            let (base, mut location) = cx
                .core
                .link
                .as_ref()
                .and_then(|l| l.receiver.login.selected.as_ref())
                .map_or((0, 0), |r| (r.base_id, r.location_id));
            if cx.core.multiplayer && location != 0 {
                neuron_core::diag::dump(
                    neuron_core::diag::DumpFlags::ERROR,
                    &format!(
                        "{GAMEFLOW_CPP}(167) : *** ERROR: Invalid non-empty location {location} in multiplayer\n"
                    ),
                );
                location = 0;
            }
            if base & 0x3fff_ffff != 0 {
                let _ = self.with_location(cx, |state, controller, server, host| {
                    crate::base::gameflow::enter_gameflow_base(
                        state, controller, base, location, server, host,
                    )
                });
            }
            self.state.base_entered = true;
            if cx.core.multiplayer && !cx.core.quit_requested {
                cx.core.chat.borrow_mut().show_window(true);
            }
        }
        if !cx.core.quit_requested && self.state.base_entered {
            let skip = cx.core.clock.skip_local_server_tick(!cx.core.multiplayer);
            let (frame, frame_dt) = (cx.core.frame, cx.core.frame_dt);
            let next = self
                .with_location(cx, |state, controller, server, host| {
                    crate::base::gameflow::base_frame(
                        state, controller, frame, frame_dt, skip, server, host,
                    )
                })
                .unwrap_or(0);
            // `TickMaterialAnimationPlayback` after `TickGameflow`, with the
            // same time, unless the local server's tick is skipped
            // (`gameflow.cpp:345`).
            if !skip {
                cx.interface
                    .tick_material_animations(self.state.frame_time as f32);
            }
            self.room_camera = cx.core.room_camera();
            // `UpdateGameflowBaseFrame`'s `LoadingScreenReset`.
            let now = (cx.core.now)();
            cx.core.loading_screen.reset(cx.interface.ui(), now);
            // Then, after `SetClientAudioMode(3)` (the base frame's end),
            // `TickClientSoundMixer(GetClientRoomCamera(), Dt)`
            // (`gameflow.cpp:373`): the listener takes the room camera's
            // orientation and position. No velocity: the sound listener
            // object is the space state's camera, which leaving space
            // cleared (`InstallSpaceCamera(nullptr)`), so the listener keeps
            // the one it had (PT73). `Dt` is the base frame's: 0 in the
            // frames a loaded room holds (`HoldGameflowTime`), so that the
            // time of the load passes for no fade.
            let pose = self.room_camera.map(|c| room_listener_pose(&c));
            #[allow(clippy::cast_possible_truncation)]
            if cx
                .interface
                .tick_sound_mixer(self.state.frame_time as f32, pose.as_ref())
            {
                cx.core.sounds_ticked = true;
            }
            return next;
        }
        // The black frame's `LoadingScreenReset`.
        let now = (cx.core.now)();
        cx.core.loading_screen.reset(cx.interface.ui(), now);
        0
    }
}

/// The billboards' placement of a drawn space frame
/// ([`crate::environment::dynamic_asteroids::place_billboards`]) about the
/// active camera, from the client objects' `rand` (linked to the shared
/// one), the fields' zones from the world's universe.
fn place_space_billboards(
    app: &space_state::SpaceApp,
    world: Option<&game_sim::object::World>,
    fields: &mut crate::environment::entry::EntryFields,
    rng: &mut neuron_core::rng::CrtRand,
) {
    let (Some(camera), Some(world)) = (app.cameras.active_camera(), world) else {
        return;
    };
    let universe = &world.data().universe;
    let zone_of = |id: u32| universe.zones.get(&id).cloned();
    let frame = crate::environment::dynamic_asteroids::FieldsFrame {
        camera_pos: camera.camera.world_pos.to_words(),
        camera_orientation: camera.camera.world.to_words(),
        cut: camera.cut,
        dt: 0.0,
        player_in_lane: false,
        system: app.system,
    };
    crate::environment::dynamic_asteroids::place_billboards(
        &mut fields.fields,
        app.asteroid_options,
        &frame,
        &zone_of,
        rng,
    );
}

/// What `TickClientSoundMixer` reads of the room camera
/// (`FRoomCamera::GetPosition`, `GetOrientation`): its position and its
/// row-major orientation; no velocity, as no sound listener object is set
/// in a base.
#[must_use]
pub fn room_listener_pose(
    camera: &neuron_client::engine::camera::ViewCamera,
) -> neuron_client::audio::client::ListenerPose {
    neuron_client::audio::client::ListenerPose {
        position: camera.position,
        orientation: camera.orientation,
        velocity: None,
    }
}

/// Client state 8 (the mission briefing, `mission_briefing.cpp`): `Init`
/// starts it. Its first frame leaves for space (2) when the player has no
/// mission route to brief (`BestPathGetWaypointCount` 0, no best path, or
/// the first path's text mad-lib 1 or 2); otherwise it shows the route:
/// the NeuroNet without its bar (`NnSystemInit(false)`), the
/// `BriefingParentWindow` the boot made with the NeuroNet nav map in its
/// briefing mode inside, the player's base back to the one the gameflow
/// last entered, the arrow cursor and the system's space music. It waits
/// for the map's continue (the button or event 0xf) and for the UI sounds
/// to end, then leaves for space.
#[derive(Debug)]
pub struct MissionBriefing {
    /// `+0x04`: `PreInit` sets it; the briefing's first frame clears it.
    first_frame_pending: bool,
    /// `+0x14`: `PreInit` sets it; `Init` clears it.
    idle: bool,
}

impl Default for MissionBriefing {
    /// As `PreInit` leaves it.
    fn default() -> Self {
        Self {
            first_frame_pending: true,
            idle: true,
        }
    }
}

/// `MissionBriefing::Update`'s first-frame test: no route to brief (no
/// waypoint, no best path, or the first path's text mad-lib 1 or 2).
#[must_use]
pub fn mission_briefing_skipped(paths: &crate::best_path::BestPaths) -> bool {
    paths.waypoint_count() == 0
        || paths
            .first()
            .is_none_or(|p| matches!(p.text.mad_lib_id, 1 | 2))
}

/// The boot's `BriefingParentWindow` (`MissionBriefing +0x08`).
fn briefing_parent(ui: &Ui) -> Option<NodeId> {
    ui.find_by_name(b"BriefingParentWindow")
}

impl MissionBriefing {
    /// `LeaveBriefing`: idle, the first frame pending again, no continue
    /// asked, the window hidden, the player's base cleared
    /// (`SetPlayerBaseIdbaseline(0)`) and the NeuroNet torn down
    /// (`NnSystemShutdown`).
    fn leave<I: Interface, C: Clock>(&mut self, cx: &mut ClientContext<'_, I, C>) {
        self.idle = true;
        self.first_frame_pending = true;
        cx.core.services.borrow_mut().mission_briefing_continue = false;
        if let Some(ui) = cx.interface.ui()
            && let Some(n) = briefing_parent(ui).and_then(|w| ui.node_mut(w))
        {
            n.flags &= 0xfc;
        }
        set_player_base(cx, 0);
        nn_system_shutdown(cx);
    }

    /// The first frame of a route's briefing: the window shown with the
    /// nav map in it.
    fn show<I: Interface, C: Clock>(&mut self, cx: &mut ClientContext<'_, I, C>) {
        self.first_frame_pending = false;
        let single_player = !cx.core.multiplayer;
        if let Some(ui) = cx.interface.ui() {
            // `NnSystemInit(false)`: no bar; the KnowledgeMap and the
            // InfocardMap.
            crate::neuronet::main_button::system_init(
                ui,
                &mut cx.core.nn_main_button,
                false,
                single_player,
            );
            cx.core.install_panel_maker(ui);
            // `NnSystemInit`'s `G_bNnStoryStarKeepPending = 0`.
            cx.core.story_star.keep_pending = false;
        }
        let base = cx.core.gameflow_location_base;
        set_player_base(cx, base);
        let (mut input, statics) = {
            let inputs = cx.core.panel_inputs.borrow();
            (inputs.navmap.clone(), Rc::clone(&inputs.navmap_statics))
        };
        let rand = cx.core.rand_state.clone();
        input.briefing = true;
        if let Some(ui) = cx.interface.ui()
            && let Some(parent) = briefing_parent(ui)
        {
            if let Some(n) = ui.node_mut(parent) {
                n.flags |= 3;
            }
            // The map built inside the window, then its first show and
            // shown (no null test on the create in the reference).
            if let Some(map) = crate::neuronet::navmap::make(ui, parent, input, &statics, &rand) {
                let _ = ui.with_widget(map, false, |w, ui| w.broadcast(ui, map, 0xef01, 0, 0));
                if let Some(n) = ui.node_mut(map) {
                    n.flags |= 3;
                }
            }
            // `MouseSetCursor("arrow", false)`,
            // `SetClientMouseCursorDrawFlag(1)`.
            ui.set_mouse_cursor(b"arrow", false);
            ui.cursor_drawn = true;
        }
        cx.core.cursor_drawn = true;
        // The player's system's `[Music] space` track; no system, no
        // change. The system is the briefing base's, which
        // `set_player_base` just made the player's (PT19).
        let system = cx.core.player_star_system();
        let music = cx.core.session.as_deref().and_then(|s| {
            s.world_ref()
                .data()
                .universe
                .systems
                .get(&system)
                .map(|sys| sys.space_music)
        });
        if let Some(music) = music {
            with_client_sounds(cx, &mut |s| {
                let _ = s.set_background_music(music, 1, -1.0);
            });
        }
    }
}

/// `SetPlayerBaseIdbaseline(base)` on the selected character.
fn set_player_base<I: Interface, C: Clock>(cx: &mut ClientContext<'_, I, C>, base: u32) {
    let world = cx.core.session.as_deref().map(|s| s.world_ref());
    if let Some(r) = cx
        .core
        .link
        .as_mut()
        .and_then(|l| l.receiver.login.selected.as_mut())
    {
        crate::receiver::set_player_base(r, base, world);
    }
}

impl<I: Interface, C: Clock> Environment<ClientContext<'_, I, C>> for MissionBriefing {
    fn kind(&self) -> EnvironmentKind {
        EnvironmentKind::MissionBriefing
    }
    /// `Init`: no longer idle; true.
    fn init(&mut self, _cx: &mut ClientContext<'_, I, C>, _param: i32) -> bool {
        self.idle = false;
        true
    }
    /// `Destroy`: with the briefing up (its first frame done), it is left,
    /// the story star reset and the nav map closed (0xEF02).
    fn destroy(&mut self, cx: &mut ClientContext<'_, I, C>) {
        let up = cx
            .interface
            .ui()
            .and_then(|ui| briefing_parent(ui))
            .is_some();
        if self.first_frame_pending || !up {
            return;
        }
        self.leave(cx);
        story_star_reset(cx);
        if let Some(ui) = cx.interface.ui()
            && let Some(map) = briefing_parent(ui).and_then(|w| ui.children(w).first().copied())
        {
            let _ = ui.with_widget(map, false, |w, ui| w.broadcast(ui, map, 0xef02, 0, 0));
        }
    }
    fn resume(&mut self, _cx: &mut ClientContext<'_, I, C>) {}
    /// `Update`: with the continue asked, nothing while a UI sound plays;
    /// nothing while idle; the first frame leaves for space without a
    /// route to brief, else shows the briefing; then, until the map asks
    /// to continue, the loading screen's timer reset and the cursor drawn
    /// (0); once it does, the briefing left and the story star reset (2).
    /// The frame itself is the client's ordinary draw of the interface.
    fn update(&mut self, cx: &mut ClientContext<'_, I, C>, _dt: f32) -> i32 {
        let continued = cx.core.services.borrow().mission_briefing_continue;
        if continued {
            let table = &cx.core.ui_sound_table;
            let mut playing = false;
            cx.interface
                .with_sound(&mut |s| playing = s.any_ui_sound_playing(table));
            if playing {
                return 0;
            }
        }
        if self.idle {
            return 0;
        }
        if self.first_frame_pending {
            let skipped = cx
                .core
                .link
                .as_ref()
                .is_none_or(|l| mission_briefing_skipped(&l.receiver.player.best_paths));
            if skipped {
                story_star_reset(cx);
                return 2;
            }
            self.show(cx);
        }
        if !cx.core.services.borrow().mission_briefing_continue {
            let now = (cx.core.now)();
            cx.core.loading_screen.reset(cx.interface.ui(), now);
            if let Some(ui) = cx.interface.ui() {
                ui.cursor_drawn = true;
            }
            cx.core.cursor_drawn = true;
            return 0;
        }
        self.leave(cx);
        story_star_reset(cx);
        2
    }
}

/// `ClientAtExitTeardown` (`main.cpp`, run from `atexit` once `WinMain`
/// returns), the steps of it the game's side has, in its order: the
/// current state's `Destroy` (none after the script's quit, whose state 1
/// destroyed it in the frame), `ShutdownServerConnection`, each state
/// object's `Shutdown` (slot 9), `NnSystemShutdown`, then
/// `StopAllClientSounds` (logged in the oracle mode, at the quit's
/// frame). The engine's part (`ClearButtonMontage`,
/// `Win3DShutdownManager`, the sounds' archetypes, ...) is its teardown
/// when it drops, after this (D1717).
pub fn client_at_exit_teardown<'a, I: Interface, C: Clock>(
    states: &mut ClientStates<ClientContext<'a, I, C>>,
    cx: &mut ClientContext<'a, I, C>,
) {
    // `CGunWrapper::Shutdown`, `LoadingScreenShutdown`, `Async::Shutdown`:
    // nothing the port keeps.
    states.destroy_current_at_exit(cx);
    cx.core.shutdown_server_connection();
    // `G_LoginMgr.Reset` and `DestroyGun`: the link went with the
    // connection.
    states.shutdown_all(cx);
    // `ShutdownCharacterInfo`, the tool tip's and the rollover's
    // `Destroy`, `ChatShutdown`: the interface's, at the engine's teardown.
    nn_system_shutdown(cx);
    // `ClearButtonMontage`, `Win3DShutdownManager`,
    // `ShutdownUiSoundTable`: the engine's teardown (D1717).
    cx.stop_all_client_sounds();
}

impl<I: Interface, C: Clock> ClientContext<'_, I, C> {
    /// `StopAllClientSounds`: `StopAllClientSoundsExceptArch(0)`, logged
    /// in the oracle mode (`audio.jsonl`).
    pub fn stop_all_client_sounds(&mut self) {
        let frame = self.core.frame;
        let oracle = &mut self.core.oracle;
        self.interface.with_sound(&mut |s| {
            let mut logged;
            let s: &mut dyn SoundCalls = match oracle.as_mut() {
                Some(r) => {
                    logged = crate::audio::Logged {
                        inner: s,
                        log: &mut r.audio,
                        frame,
                    };
                    &mut logged
                }
                None => s,
            };
            s.stop_all_except(0);
        });
    }
}

/// The four state objects over the context, none current.
#[must_use]
pub fn client_states<'a, I: Interface + 'a, C: Clock + 'a>() -> ClientStates<ClientContext<'a, I, C>>
{
    ClientStates::new(
        Box::new(SpaceEnvironment::default()),
        Box::new(Gameflow::default()),
        Box::new(IntroFocus::default()),
        Box::new(MissionBriefing::default()),
    )
}

/// The active space camera as the sound listener
/// (`GetClientSoundListenerObject`): its orientation's nine floats, then its
/// position.
fn listener_view(app: &space_state::SpaceApp) -> Option<[f32; 12]> {
    app.cameras.active_camera().map(|c| {
        let mut view = [0.0; 12];
        view[..9].copy_from_slice(&c.camera.world.to_words());
        view[9..].copy_from_slice(&c.camera.world_pos.to_words());
        view
    })
}

/// The space camera's queued effects applied to the client's cinema and
/// cursor, in the order the camera made them: the script and docking
/// cameras' letterbox targets and fade out (`SetLetterboxTarget`, which a
/// covered screen takes at once; `FadeOut`), then the camera switches'
/// cursor changes and `HudCameraUpdate`'s latch. The C++ makes each where
/// the camera does; the port's cameras queue them and the frame applies
/// them, and so does the space entry for the cameras it sets up.
fn apply_camera_effects(
    app: &mut space_state::SpaceApp,
    cinema: &mut crate::cinema::Cinema,
    cursor_drawn: &mut bool,
    mut ui: Option<&mut Ui>,
) {
    for effect in std::mem::take(&mut app.script_effects) {
        match effect {
            crate::space_camera_script::ScriptEffect::Letterbox { target, speed } => {
                let opaque = cinema.fade.opaque();
                cinema.letterbox.set_target(target, speed, opaque);
            }
            // The docking camera's `FadeOut`.
            crate::space_camera_script::ScriptEffect::FadeOut => cinema.fade.fade_out(),
            // The docking approach's bars and cursor, unless the bars show.
            crate::space_camera_script::ScriptEffect::DockingBars => {
                if !cinema.letterbox.visible() {
                    let opaque = cinema.fade.opaque();
                    cinema.letterbox.set_target(
                        1.0,
                        crate::space_camera_script::LETTERBOX_SPEED,
                        opaque,
                    );
                    *cursor_drawn = false;
                    if let Some(ui) = ui.as_deref_mut() {
                        ui.cursor_drawn = false;
                    }
                }
            }
            crate::space_camera_script::ScriptEffect::Cinematic(_) => {}
        }
    }
    // The camera switches' cursor changes, as `SwitchSpaceCameraMode`
    // makes them (the piloting modes' cross cursor drawn, the cinematic
    // modes' cursor not drawn), and `HudCameraUpdate`'s cursor and
    // letterbox latch, in the order the update made them. Nothing the
    // update ran after them reads the cursor flag or the bars'
    // visibility, which moves only with the bars' update below.
    let changes = std::mem::take(&mut app.cameras.cursor_changes);
    for step in crate::hud_camera::cursor_steps(&changes, app.hud_latch.take()) {
        match step {
            crate::hud_camera::CursorStep::Switch(change) => {
                let drawn = change == crate::space_camera::CursorChange::Cross;
                *cursor_drawn = drawn;
                if let Some(ui) = ui.as_deref_mut() {
                    if drawn {
                        ui.set_mouse_cursor(b"Cross", true);
                    }
                    ui.cursor_drawn = drawn;
                }
            }
            crate::hud_camera::CursorStep::Latch(latch) => {
                let (drawn, target) =
                    crate::hud_camera::apply_latch(latch, cinema.letterbox.visible());
                *cursor_drawn = drawn;
                if let Some(ui) = ui.as_deref_mut() {
                    ui.cursor_drawn = drawn;
                }
                if let Some(target) = target {
                    let opaque = cinema.fade.opaque();
                    cinema.letterbox.set_target(
                        target,
                        crate::hud_camera::LATCH_LETTERBOX_SPEED,
                        opaque,
                    );
                }
            }
        }
    }
}

mod trade;

#[cfg(test)]
mod tests;

/// The story star's data model over the client: the interface's text,
/// knowledge map and banner, the shared world's names, and the mission-log
/// blocks to send.
struct ClientStoryHost<'a> {
    ui: Option<&'a mut Ui>,
    world: Option<&'a mut game_sim::object::World>,
    single: bool,
    sends: Vec<Vec<u8>>,
}

/// `G_NnTextScratchCapacity`.
const STORY_SCRATCH_CHARS: usize = 0x1000;
/// The banner's window (`MissionObjectiveWindow`).
const MISSION_OBJECTIVE_WINDOW: &[u8] = b"MissionObjectiveWindow";
/// The objective the banner does not remember (`kIdsNoLastObjective`).
const IDS_NO_LAST_OBJECTIVE: u32 = 0x762;

impl crate::story_star_model::StoryStarHost for ClientStoryHost<'_> {
    fn single_player(&self) -> bool {
        self.single
    }
    fn letterbox_visible(&mut self) -> bool {
        self.ui
            .as_deref_mut()
            .is_some_and(|ui| ui.services.letterbox_visible())
    }
    fn format(&mut self, text: &game_sim::protocol::fmtstr::FmtStr) -> Vec<u16> {
        self.ui.as_deref().map_or_else(Vec::new, |ui| {
            crate::neuronet::mad_lib::format_fmt_str_mad_lib(
                ui.catalogs.as_deref(),
                text,
                STORY_SCRATCH_CHARS,
                true,
            )
        })
    }
    fn reveal(&mut self, text: &game_sim::protocol::fmtstr::FmtStr) {
        if let Some(ui) = self.ui.as_deref_mut() {
            crate::neuronet::news::reveal(ui, text);
        }
    }
    fn resolve(&mut self, tag: u16, id: u32) -> Option<u32> {
        let Some(world) = self.world.as_deref() else {
            return Some(0);
        };
        crate::story_star_model::resolve_name(world.data(), Some(world.vibe_store().0), tag, id)
    }
    fn send_mission_log(&mut self, block: Vec<u8>) {
        self.sends.push(block);
    }
    fn banner_up(&mut self) -> bool {
        self.ui
            .as_deref()
            .is_some_and(|ui| ui.find_by_name(MISSION_OBJECTIVE_WINDOW).is_some())
    }
    fn close_banner(&mut self, pending_empty: bool) {
        if let Some(ui) = self.ui.as_deref_mut()
            && let Some(id) = ui.find_by_name(MISSION_OBJECTIVE_WINDOW)
        {
            ui.reparent(id, None);
            ui.delete_tree(id);
            crate::neuronet::mission_objective::on_banner_deleted(ui, pending_empty);
        }
    }
}

/// The oracle's `roomview` state (PT4) in a base: the Gf camera pool's
/// active slot and the player ship's instance while a script's
/// `PlayerShip` compound drives it; none in space.
fn oracle_room_view(
    parts: &crate::base::location_host::LocationParts,
    base: u32,
) -> Option<crate::oracle::script::RoomView> {
    if base == 0 {
        return None;
    }
    let pool = parts.sequences.pool.borrow();
    let camera = usize::try_from(pool.active)
        .ok()
        .and_then(|a| pool.slots.get(a))
        .map(|s| (s.pos, s.orient, s.half_fov_x));
    let ship = parts
        .sequences
        .sequences()
        .flat_map(|(_, s)| s.entries.iter())
        .filter_map(|e| e.script.as_ref())
        .find_map(|script| script.player_ship_pose());
    let clocks = parts
        .sequences
        .sequences()
        .map(|(_, s)| {
            usize::try_from(s.current)
                .ok()
                .and_then(|c| s.entries.get(c))
                .filter(|e| e.script.is_some())
                .and_then(|e| e.engine.as_ref())
                .map_or(-1, |engine| engine.clock())
        })
        .collect();
    Some(crate::oracle::script::RoomView {
        slot: pool.active,
        camera,
        ship,
        clocks,
    })
}

/// The oracle's `contactview` ships (PT82): the client's ship bucket in
/// its order, each with its attitude cache's class and countdown as they
/// stand (read without the call, which would count down) and its attitude
/// towards the player's ship from the shared world.
/// The `contactview` command's list entries (PT82): the HUD contact list's
/// entries in its order, none without a list.
fn oracle_contact_entries(ui: &Ui) -> Vec<crate::oracle::script::ContactEntryView> {
    let list = ui
        .find_by_name(crate::hud::contact_list::NAME)
        .and_then(|id| ui.widget::<crate::hud::contact_list::HudContactList>(id));
    list.map_or_else(Vec::new, |list| {
        list.entries
            .iter()
            .zip(0..)
            .map(|(e, row)| crate::oracle::script::ContactEntryView {
                row,
                kind: e.kind,
                id: e.id,
                distance: e.distance,
            })
            .collect()
    })
}

fn oracle_contact_views(
    link: Option<&ClientLink<ClientEnd>>,
    session: Option<&dyn Session>,
) -> Vec<crate::oracle::script::ContactView> {
    use crate::objects::ClientObjectKind;
    use game_sim::ai::world::AiWorld as _;
    let (Some(link), Some(session)) = (link, session) else {
        return Vec::new();
    };
    let world = session.world_ref();
    let objects = &link.receiver.objects;
    let player = objects
        .find(link.receiver.player.character_id, 1)
        .and_then(|(_, o)| o.handle);
    objects
        .bucket(ClientObjectKind::Ship)
        .map(|(key, o)| {
            let (countdown, cached) = objects.attitude_cache.peek(key).unwrap_or((-1, 0));
            let attitude = match (o.handle, player) {
                (Some(h), Some(p)) => world.attitude(h, p),
                _ => None,
            };
            crate::oracle::script::ContactView {
                id: o.id,
                cached,
                countdown,
                attitude,
            }
        })
        .collect()
}

/// The oracle's `objview` objects (PT5): the client objects of buckets 7
/// (loot), 9 (dynamic asteroids) and 10 (plain objects, the debris), in
/// bucket and link order, with their world pose from the shared world.
fn oracle_obj_views(
    link: Option<&ClientLink<ClientEnd>>,
    session: Option<&dyn Session>,
) -> Vec<crate::oracle::script::ObjView> {
    use crate::objects::ClientObjectKind;
    let (Some(link), Some(session)) = (link, session) else {
        return Vec::new();
    };
    let world = session.world_ref();
    let mut out = Vec::new();
    for kind in [
        ClientObjectKind::Loot,
        ClientObjectKind::DynamicAsteroid,
        ClientObjectKind::Object,
    ] {
        for (_, o) in link.receiver.objects.bucket(kind) {
            let Some(w) = o.handle.and_then(|h| world.get(h)) else {
                continue;
            };
            let p = w.engine.position;
            let m = &w.engine.orientation.m;
            out.push(crate::oracle::script::ObjView {
                bucket: kind.bucket(),
                id: o.id,
                arch: o.archetype,
                pos: [p.x, p.y, p.z],
                orient: [
                    m[0][0], m[0][1], m[0][2], m[1][0], m[1][1], m[1][2], m[2][0], m[2][1], m[2][2],
                ],
            });
        }
    }
    out
}
