//! The gameflow state's base flow (`gameflow.cpp`, client state 3, work
//! package P5.9): its flags, entering and leaving the player's base
//! (`EnterGameflowBase`, `LeaveGameflowBase`), and the base frame's step
//! and result (`UpdateGameflowBaseFrame`, `TickGameflow`).
//!
//! The client state (`client::Gameflow`) owns a [`GameflowState`] and calls
//! these with the location controller, its server over the client's link
//! and its host over the client's parts.
//!
//! The base frame's other steps (the room's scripts, objects, lights, sounds
//! and drawing, the hotspots and the screens) are the room runtime's
//! ([`super::room_runtime`]) and the client state's.

use super::location_controller::{LocationController, LocationHost, LocationServer};
use super::nav_bar::{NavBar, NavBarCalls, NavBarClick, NavRoom};
use super::room_camera::CameraDone;
use super::room_runtime::RoomButtonHost;
use crate::receiver::location::LocationDb;
use game_sim::protocol::to_server::{ClientMessage, GfSelectObject, MissionResponse, RtcDone};
use neuron_client::ui::tree::Ui;

/// GF's flags (`+0x04..+0x06`) and the gameflow globals its base flow
/// reads.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GameflowState {
    /// `+0x04`: the next update is the first (it enters the base).
    pub first_frame_pending: bool,
    /// `+0x05`: the base was entered.
    pub base_entered: bool,
    /// `+0x06`: the state came from the intro (the argument's low byte).
    pub from_intro: bool,
    /// `G_GameflowHoldUntilFrame`: the base frame's time is 0 until the
    /// frame count passes it.
    pub hold_until_frame: u32,
    /// The last base frame's time (`UpdateGameflowBaseFrame`'s `Dt`): taken
    /// before its tick, so a hold the tick asks for (a room it loads)
    /// leaves it, and the material animations still tick by it.
    pub frame_time: f64,
    /// `G_GameflowMsRemainder`: the script manager's tick's sub-millisecond
    /// rest.
    pub ms_remainder: f32,
    /// `G_GameflowArrivalDelayMs`.
    pub arrival_delay_ms: u32,
    /// `G_bGameflowMissionBriefing`: the frame answers 8.
    pub mission_briefing: bool,
    /// `G_bGameflowStateFive`: the frame answers 5, once.
    pub state_five: bool,
    /// `G_bGameflowQuit`: the frame answers 1.
    pub quit: bool,
    /// `G_HotspotInputLock`: the room's hotspots take no clicks.
    pub hotspot_lock: bool,
}

impl GameflowState {
    /// `GF::Init(Param)`: the first frame pending, the base not entered,
    /// the intro flag from the argument's low byte; true.
    pub fn init(&mut self, param: i32) -> bool {
        self.first_frame_pending = true;
        self.base_entered = false;
        self.from_intro = param.to_le_bytes()[0] != 0;
        true
    }

    /// `GF::Destroy`'s flag: no first frame pending.
    pub fn destroy(&mut self) {
        self.first_frame_pending = false;
    }

    /// `UpdateGameflowBaseFrame`'s answer: 8 for the mission briefing,
    /// else 1 to quit or 0; 5 (once) over either.
    pub fn frame_result(&mut self) -> i32 {
        let mut result = if self.mission_briefing {
            8
        } else {
            i32::from(self.quit)
        };
        if self.state_five {
            self.state_five = false;
            result = 5;
        }
        result
    }
}

/// The split of a frame's time into whole milliseconds for the script
/// manager (`TickGameflow`'s `G_GameflowMsRemainder`, the intro menu's
/// `+0x230`): the remainder plus `dt`, floored at the millisecond, the rest
/// kept in `remainder` (rounded to `float` as the reference stores it).
pub fn script_milliseconds(remainder: &mut f32, dt: f64) -> i32 {
    let sum = f64::from(*remainder) + dt;
    let sum_as_float = sum as f32;
    let milliseconds = (sum * 1000.0).floor();
    *remainder = (f64::from(sum_as_float) - milliseconds * 0.001) as f32;
    neuron_core::num::trunc_to_i32_via_i64(milliseconds)
}

/// `EnterGameflowBase(Base, Location, FromIntro)`: the controller reset and
/// in transition, the player's base and location set, the screen faded in,
/// the script manager's `USER_CANCEL` registered, the flags cleared, the
/// next room's audio kept; then the base entered at its start location (no
/// location) or at the given one, after its audio. True.
pub fn enter_gameflow_base(
    state: &mut GameflowState,
    controller: &mut LocationController,
    base: u32,
    location: u32,
    server: &mut dyn LocationServer,
    host: &mut dyn LocationHost,
) -> bool {
    controller.reset();
    controller.in_transition = true;
    state.arrival_delay_ms = 0;
    host.base_changed(base, location);
    // `LoadFlashlightTextures()` (`gameflow.cpp:700`).
    host.load_flashlight_textures();
    // `PreloadClientSoundArchesByCategory(2)` (`gameflow.cpp:702`, PT203).
    host.sound().preload_category(2);
    // `SetPlayerBaseIdbaseline(base)`'s tail: the player's system is the
    // base's, whose own visit byte without 0x80 or 0x01 is marked with
    // bit 0 (the server told).
    if base & 0x3fff_ffff != 0
        && let Some((system, visit)) = server.base_system(base)
        && visit & 0x81 == 0
    {
        server.set_visit_flags(system, visit | 1);
    }
    // `SetClientAudioMode(3)` (`gameflow.cpp:704`).
    host.sound().set_audio_mode(3);
    host.fade_in_base();
    // `G_GfScriptManager.RegisterEvents()` (`gameflow.cpp:715`, O54 (1)).
    host.register_script_events();
    state.ms_remainder = 0.0;
    state.mission_briefing = false;
    state.state_five = false;
    state.quit = false;
    host.set_landing_pending(!state.from_intro);
    controller.keep_audio = true;
    if location == 0 {
        controller.enter_base(base, server, host);
    } else {
        controller.set_base(base, server, host);
        controller.apply_audio(location, host);
        controller.change_location(location, server, host);
    }
    send_obj_selects(server, host);
    // The arrival caption, unless the base was entered from the intro.
    if !state.from_intro {
        let delay = host
            .pending_arrival_delay()
            .unwrap_or(state.arrival_delay_ms);
        let room = controller.current_room;
        let base = controller.current_base;
        host.show_base_arrival(room, base, delay, &*controller);
    }
    true
}

/// `LeaveGameflowBase`: the base left through the controller, the Gf script
/// manager shut down (`G_GfScriptManager.Shutdown`: every sequence stopped,
/// a ducked one's sounds restored, and deleted, then `USER_CANCEL`
/// unregistered), every client sound stopped (`StopAllClientSounds`), then
/// the player's base and location cleared.
pub fn leave_gameflow_base(
    controller: &mut LocationController,
    server: &mut dyn LocationServer,
    host: &mut dyn LocationHost,
) {
    // `BaseWalkLeaveBase()` (`gameflow.cpp:772`).
    host.base_walk_leave();
    controller.leave_base(server, host);
    // `G_GfScriptManager.Shutdown()` (`gameflow.cpp:777`): every sequence
    // deleted, then `UnregisterEvent(0xf)` (O54 (1)).
    host.shutdown_scripts();
    // The stopped sequences' calls, made at once as the C++'s
    // `StopPlayback` makes them: `RTCDone`, the callbacks and the location
    // change on the controller that has left. The briefing they may ask
    // for is the leaving state's; its fade is the sequence's own.
    let _ = stopped_sequences(controller, server, host);
    host.unregister_script_events();
    host.stop_all_sounds();
    // `UnloadClientSoundArchesByCategory(2)` (`gameflow.cpp:787`).
    host.sound().unload_category(2);
    // `ReleaseFlashlightTextures()` (`gameflow.cpp:788`).
    host.release_flashlight_textures();
    host.base_changed(0, 0);
}

/// A room button's calls on the client: the fade and the cursor through
/// the host, the location's audio and its queued change through the
/// controller.
struct ButtonCx<'a> {
    controller: &'a mut LocationController,
    host: &'a mut dyn LocationHost,
    /// The mirrors a vendor window reads, `None` where no button can be
    /// activated (the buttons' update).
    db: Option<&'a LocationDb>,
}

impl RoomButtonHost for ButtonCx<'_> {
    fn fade_duration(&self) -> f32 {
        self.host.fade_duration()
    }
    fn set_fade_target(&mut self, target: f32, speed: f32) {
        self.host.set_fade_target(target, speed);
    }
    fn set_fade_immediate(&mut self, level: f32) {
        self.host.set_fade_immediate(level);
    }
    fn cursor_draw(&mut self, on: bool) {
        self.host.set_cursor_draw(on);
    }
    fn apply_location_audio(&mut self, location: u32) {
        self.controller.apply_audio(location, self.host);
    }
    fn queue_location_change(&mut self, location: u32) {
        self.controller.queue_change(location, 0.0, false);
    }
    /// The ship's launch script is not the host's yet (D1710).
    fn play_launch_script(&mut self) {}
    fn open_vendor_window(&mut self, name: &[u8], close_first: bool) {
        let source = self
            .db
            .map(|db| self.controller.vendor_source(db))
            .unwrap_or_default();
        self.host.open_vendor_window(name, close_first, &source);
    }
}

/// `RoomControlUpdateButtons` on every loaded room's runtime
/// (`FRoomRuntime::Update`'s button step, the frame's time as a float).
fn update_room_buttons(dt: f32, controller: &mut LocationController, host: &mut dyn LocationHost) {
    for room in host.loaded_rooms() {
        let mut buttons = host.room_buttons(room);
        let mut cx = ButtonCx {
            controller: &mut *controller,
            host: &mut *host,
            db: None,
        };
        for b in &mut buttons {
            b.update(dt, &mut cx);
        }
        host.set_room_buttons(room, buttons);
    }
}

/// `RoomControlNotifyControllers(room, -1, 3, value)`: each of the room's
/// buttons whose location or behaviour is `value` activated.
fn notify_room_buttons(
    room: u32,
    value: i32,
    controller: &mut LocationController,
    server: &mut dyn LocationServer,
    host: &mut dyn LocationHost,
) {
    let mut buttons = host.room_buttons(room);
    let db: &LocationDb = server.db();
    let mut cx = ButtonCx {
        controller,
        host,
        db: Some(db),
    };
    for b in &mut buttons {
        if b.location.cast_signed() == value || b.behavior == value {
            b.activate(&mut cx);
        }
    }
    cx.host.set_room_buttons(room, buttons);
}

/// `f` on the NavBar with the current room's hotspots and location and
/// the bar's calls on its runtime; then the room notifications `f` asked
/// for, in order (the bar's calls end with them, so running them after
/// keeps the reference's order).
fn with_nav_bar(
    controller: &mut LocationController,
    server: &mut dyn LocationServer,
    host: &mut dyn LocationHost,
    f: &mut dyn FnMut(&mut NavBar, &mut Ui, &NavRoom<'_>, &mut dyn NavBarCalls),
) {
    let room = controller.current_room;
    let notify = {
        let hotspots = controller.room(room).map_or(&[][..], |r| &r.hotspots[..]);
        let nav_room = NavRoom {
            hotspots,
            location: room,
        };
        host.with_nav_bar(room, &*controller, server.db(), &mut |nav, ui, calls| {
            f(nav, ui, &nav_room, calls);
        })
    };
    // The visit flags the bar's calls marked, in order, with the server
    // told.
    for mark in host.take_visit_marks() {
        controller.mark_visit(mark, server);
    }
    // A clicked character's `IServer::GFObjSelect`, which `Slot12` sends
    // after starting its behaviour script.
    send_obj_selects(server, host);
    for value in notify {
        notify_room_buttons(room, value, controller, server, host);
    }
}

/// `NavBar::SetProperty(0x26)`'s action on the click the bar took
/// ([`NavBar::click`]): a dealer tab's character clicked, else
/// `ActivateButton` for a stateful hotspot, else `OnButtonClicked`, whose
/// room switch tells the current room's buttons (the door fades out and
/// queues the change). The virtual rooms, `SelectRoomButton` and the
/// service tabs are D1710.
fn nav_button_clicked(
    click: &NavBarClick,
    controller: &mut LocationController,
    server: &mut dyn LocationServer,
    host: &mut dyn LocationHost,
) {
    with_nav_bar(controller, server, host, &mut |nav, ui, room, calls| {
        nav.click(ui, click.index, room, calls);
    });
}

/// A finished camera move's or a stopped sequence's callback:
/// `NavBar::ScriptDone`, or `OnBehaviorScriptStopped`'s `OpenRoleDealer`
/// (nothing without a bar, as `NavBarOpenButton`).
fn run_callback(
    done: CameraDone,
    controller: &mut LocationController,
    server: &mut dyn LocationServer,
    host: &mut dyn LocationHost,
) {
    with_nav_bar(
        controller,
        server,
        host,
        &mut |nav, ui, room, calls| match done {
            CameraDone::NavBarScriptDone => nav.script_done(ui, room, calls),
            CameraDone::CharacterBehaviorStopped { role } => {
                nav.open_role_dealer(ui, role, room, calls);
            }
            // `tick_room_scene` takes the launch script's stop itself; the
            // landing's sets the ship's script state back, which only walk
            // mode reads.
            CameraDone::LaunchScriptStopped | CameraDone::LandingScriptStopped => {}
        },
    );
}

/// `RoomControlRunStartScript`'s `IServer::GFObjSelect(key, session)` of
/// each character whose start behaviour ran.
fn send_obj_selects(server: &mut dyn LocationServer, host: &mut dyn LocationHost) {
    for key in host.take_obj_selects() {
        server.send(ClientMessage::GfSelectObject(GfSelectObject { value: key }));
    }
}

/// What the sequences that stopped asked for, in `StopPlayback`'s order:
/// `IServer::RTCDone(session, id)`, the stop callbacks
/// (`NavBar::ScriptDone`, `OnBehaviorScriptStopped`), the answered offer
/// boxes' `IServer::MissionResponse`, then the location change. True when
/// a stopped sequence asked for the mission briefing (the spaceflight
/// location or the launch script, `RequestGameflowMissionBriefing`).
fn stopped_sequences(
    controller: &mut LocationController,
    server: &mut dyn LocationServer,
    host: &mut dyn LocationHost,
) -> bool {
    let mut mission_briefing = false;
    // `IServer::RTCDone(session, id)` of each sequence that stopped.
    for id in host.take_rtc_done() {
        server.send(ClientMessage::RtcDone(RtcDone { value: id }));
    }
    // Then the sequences' stop callbacks (`NavBar::ScriptDone`,
    // `OnBehaviorScriptStopped`).
    for done in host.take_sequence_callbacks() {
        if done == CameraDone::LaunchScriptStopped {
            // `RequestGameflowMissionBriefing`.
            host.set_fade_immediate(1.0);
            mission_briefing = true;
            continue;
        }
        run_callback(done, controller, server, host);
    }
    send_mission_responses(server, host);
    // The stopped sequence's location change: the mission briefing for the
    // spaceflight location, else the room's change queued (with its audio
    // when the room is not loaded).
    if let Some(location) = host.take_location_change() {
        if location == neuron_core::id::create_id(b"Spaceflight") {
            mission_briefing = true;
        } else {
            controller.sequence_move(location, host);
        }
    }
    mission_briefing
}

/// The room scene's tick, which `TickGameflow` and the intro menu's frame
/// (`menu_enter_state.cpp`, with the intro's base) share: the script
/// manager's whole milliseconds out of `remainder` and `dt`, the stopped
/// sequences' server calls and location change, the controller's tick,
/// the room objects' updates, the letterbox and the fade, the room's scene
/// published, and the started characters' selections. True when a stopped
/// sequence asked for the mission briefing (the spaceflight location,
/// `RequestGameflowMissionBriefing`). `gameflow` is the base's own tick,
/// whose walk mode panel the intro's lacks (`BaseWalkTick` returns outside
/// the GF state, `IsBase`).
pub(crate) fn tick_room_scene(
    remainder: &mut f32,
    controller: &mut LocationController,
    dt: f64,
    gameflow: bool,
    server: &mut dyn LocationServer,
    host: &mut dyn LocationHost,
) -> bool {
    let ms = script_milliseconds(remainder, dt);
    host.update_scripts(ms, &*controller);
    let mission_briefing = stopped_sequences(controller, server, host);
    controller.tick(dt as f32, server, host);
    // `BaseWalkTick(Dt)` (`gameflow.cpp:282`), in the GF state only.
    if gameflow {
        host.base_walk_tick(dt as f32, controller.current_room, &*controller);
    }
    // The room objects' updates (`FRoomRuntime::Update`).
    // The callbacks of the moves that ended: `NavBar::ScriptDone`.
    for (_, done) in host.update_camera_moves(dt as f32) {
        run_callback(done, controller, server, host);
    }
    host.update_rooms(server.db(), &*controller, dt);
    // `FRoomRuntime::Update`'s start script selects its character inside
    // the update (`RoomControlRunStartScript`).
    send_obj_selects(server, host);
    host.update_flashlights(dt as f32);
    update_room_buttons(dt as f32, controller, host);
    // Then the props, which register after their runtime.
    host.update_props(dt as f32);
    // `BaseWalkAfterWorldUpdate()` (`gameflow.cpp:295`).
    if gameflow {
        host.base_walk_after_world(&*controller);
    }
    host.update_cinema(controller.current_room, dt as f32);
    host.publish_room_scene(controller.current_room);
    send_obj_selects(server, host);
    mission_briefing
}

/// The characters' hotspot events of the input (`FHotspot::SendEvent`:
/// `Slot10`, `Slot11`, `Slot12`; D1723).
fn run_hotspot_events(
    controller: &mut LocationController,
    server: &mut dyn LocationServer,
    host: &mut dyn LocationHost,
) {
    for (character, event) in host.take_hotspot_events() {
        with_nav_bar(controller, server, host, &mut |nav, ui, room, calls| {
            nav.character_hotspot_event(ui, &character, event, room, calls);
        });
    }
}

/// The bar's click before the interface's update, with the script of the
/// character it clicks and that one's selection (D1721).
pub fn base_click(
    state: &mut GameflowState,
    controller: &mut LocationController,
    server: &mut dyn LocationServer,
    host: &mut dyn LocationHost,
) {
    host.base_walk_settle(&*controller);
    if let Some(click) = host.take_nav_click() {
        nav_button_clicked(&click, controller, server, host);
    }
    take_launch(state, host);
    send_obj_selects(server, host);
}

/// The gameflow's hotspot handler's work inside the interface update's
/// input dispatch: the characters' hotspot events run, and a click's
/// `GFObjSelect` is sent before the local server's tick, as the
/// reference's `Slot12` sends it from inside the dispatch (D1723).
///
/// A click the update itself gave the bar runs here as well (one of the
/// input before it is [`base_click`]'s). With `character_due`, the update
/// found the bar's pending character click due: it follows, after what else that update left for
/// the base frame, in the reference's order (D1721,
/// [`super::nav_bar::input_due`]).
pub fn base_input(
    state: &mut GameflowState,
    character_due: bool,
    controller: &mut LocationController,
    server: &mut dyn LocationServer,
    host: &mut dyn LocationHost,
) {
    host.base_walk_settle(&*controller);
    if let Some(click) = host.take_nav_click() {
        nav_button_clicked(&click, controller, server, host);
    }
    run_hotspot_events(controller, server, host);
    if character_due {
        run_update_actions(controller, server, host);
    }
    take_launch(state, host);
    send_obj_selects(server, host);
    // The offer boxes' callbacks, which run inside the answering click
    // (D2016): their `IServer::MissionResponse` before the server's tick.
    host.poll_offer_dialogs();
    send_mission_responses(server, host);
}

/// What the interface update's `NavBar::Update` left (D1721).
fn run_update_actions(
    controller: &mut LocationController,
    server: &mut dyn LocationServer,
    host: &mut dyn LocationHost,
) {
    with_nav_bar(controller, server, host, &mut |nav, ui, room, calls| {
        nav.run_update_actions(ui, room, calls);
    });
}

/// The launch tab's `RequestGameflowMissionBriefing`, or the launch
/// script's `RequestGameflowStateFive`.
fn take_launch(state: &mut GameflowState, host: &mut dyn LocationHost) {
    match host.take_launch() {
        Some(super::location_controller::Launch::Briefing) => state.mission_briefing = true,
        Some(super::location_controller::Launch::Script) => state.state_five = true,
        None => {}
    }
}

/// `IServer::MissionResponse` of each offer box answered.
fn send_mission_responses(server: &mut dyn LocationServer, host: &mut dyn LocationHost) {
    for (arg, mission_id, accepted) in host.take_mission_responses() {
        server.send(ClientMessage::MissionResponse(MissionResponse {
            field_00: arg,
            mission_id,
            accepted: u8::from(accepted),
        }));
    }
}

/// `UpdateGameflowBaseFrame`'s step and answer: the frame's time (0 until
/// the frame count passes the hold), `TickGameflow` unless the local
/// server's tick is skipped ([`tick_room_scene`]), and the answer.
pub fn base_frame(
    state: &mut GameflowState,
    controller: &mut LocationController,
    frame_count: u32,
    frame_dt: f64,
    skip_local_server_tick: bool,
    server: &mut dyn LocationServer,
    host: &mut dyn LocationHost,
) -> i32 {
    // What the interface update's `NavBar::Update` left, unless `base_input`
    // ran it before a pending character's click (D1721), after a click of
    // the NavBar's it did not take.
    if let Some(click) = host.take_nav_click() {
        nav_button_clicked(&click, controller, server, host);
    }
    // The characters' hotspot events the interface update left after
    // `base_input` ran (none in a frame that ran it).
    run_hotspot_events(controller, server, host);
    run_update_actions(controller, server, host);
    take_launch(state, host);
    // The frame's time, zero while the frame count has not passed the
    // hold. The reference's click ran in the interface update, before this
    // frame: a `HoldGameflowTime` it made (two frames on from this one)
    // already holds this frame, as one the port's click made above does.
    let dt = if frame_count > state.hold_until_frame && !host.hold_requested() {
        frame_dt
    } else {
        0.0
    };
    state.frame_time = dt;
    if skip_local_server_tick {
        // `DrawClientLocation` draws the room each frame, a paused one too,
        // with the options as they are. No character is hovered under what
        // pauses it (`gameflow.cpp:347`, PT191).
        host.publish_room_scene(controller.current_room);
        host.release_hovered_hotspot();
        run_hotspot_events(controller, server, host);
    } else if tick_room_scene(&mut state.ms_remainder, controller, dt, true, server, host) {
        state.mission_briefing = true;
    }
    // `SetClientAudioMode(3)` after the draw (`gameflow.cpp:372`); the
    // mixer's tick with the room camera follows in the base state's
    // update (`gameflow.cpp:373`).
    host.sound().set_audio_mode(3);
    state.frame_result()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::{Silent, SoundCalls};
    use crate::base::market::ClientMarket;
    use crate::base::room_data::RoomData;
    use crate::base::script_sequence::RoomSource;
    use crate::receiver::location::LocationDb;
    use game_sim::protocol::base_props::CharacterProperties;

    /// Records what it was sent.
    #[derive(Default)]
    struct Server {
        db: LocationDb,
        sent: Vec<String>,
    }

    impl LocationServer for Server {
        fn has_server(&self) -> bool {
            true
        }
        fn send(&mut self, message: ClientMessage) {
            self.sent.push(format!("{message:?}"));
        }
        fn db(&mut self) -> &mut LocationDb {
            &mut self.db
        }
        fn wait(&mut self, done: &dyn Fn(&LocationDb) -> bool) -> bool {
            done(&self.db)
        }
    }

    /// Records the tick's calls, and yields one stopped sequence's RTC id,
    /// one offer's answer, a location change and a started character.
    #[derive(Default)]
    struct Host {
        events: Vec<String>,
        sound: Silent,
        location_change: Option<u32>,
        launch: Option<crate::base::location_controller::Launch>,
        callbacks: Vec<CameraDone>,
        fade: Option<f32>,
        /// The characters the rooms' update started the scripts of, until
        /// taken.
        selects: Vec<u32>,
        /// The character the bar's step clicks (`Slot12`'s selection) and
        /// the room notification it asks for.
        nav_click: Option<(u32, i32)>,
        /// The current room's buttons.
        buttons: Vec<crate::base::room_runtime::RoomButton>,
        /// `HoldGameflowTime` was called in the frame's calls.
        held: bool,
        /// The tick's scripts call `HoldGameflowTime`.
        hold_in_tick: bool,
    }

    impl LocationHost for Host {
        fn base_walk_tick(&mut self, _dt: f32, _room: u32, _rooms: &dyn RoomSource) {
            self.events.push("base walk".to_owned());
        }
        fn hold_requested(&self) -> bool {
            self.held
        }
        fn read_room(&mut self, _: &[u8]) -> RoomData {
            RoomData::default()
        }
        fn sound(&mut self) -> &mut dyn SoundCalls {
            &mut self.sound
        }
        fn rand(&mut self) -> i32 {
            0
        }
        fn base_loaded(&mut self, _: u32) {}
        fn sync_failed(&mut self) {}
        fn create_room_runtime(&mut self, _: u32, _: u32, _: &RoomData, _: Option<&ClientMarket>) {}
        fn destroy_room_runtime(&mut self, _: u32) {}
        fn update_room_character(&mut self, _: &CharacterProperties, _: &dyn RoomSource) {}
        fn room_entered(&mut self, _: u32, _: Option<&RoomData>, _: &LocationDb) {}
        fn nav_bar_destroy(&mut self) {}
        fn arrival_text_destroy(&mut self) {}
        fn inventory_location_left(&mut self) {}
        fn base_changed(&mut self, _: u32, _: u32) {}
        fn screen_room(&mut self, _: u32) {}
        fn update_scripts(&mut self, ms: i32, _: &dyn RoomSource) {
            self.events.push(format!("scripts {ms}"));
            self.held |= self.hold_in_tick;
        }
        fn take_rtc_done(&mut self) -> Vec<u32> {
            self.events.push("rtc done".into());
            vec![7]
        }
        fn take_mission_responses(&mut self) -> Vec<(u32, u32, bool)> {
            self.events.push("mission responses".into());
            vec![(1, 2, true)]
        }
        fn take_location_change(&mut self) -> Option<u32> {
            self.events.push("location change".into());
            self.location_change.take()
        }
        fn with_nav_bar(
            &mut self,
            _room: u32,
            _rooms: &dyn RoomSource,
            _db: &LocationDb,
            _f: &mut dyn FnMut(&mut NavBar, &mut Ui, &mut dyn NavBarCalls),
        ) -> Vec<i32> {
            let Some((key, notify)) = self.nav_click.take() else {
                return Vec::new();
            };
            self.events.push("nav bar".into());
            self.selects.push(key);
            vec![notify]
        }
        fn update_rooms(&mut self, _: &LocationDb, _: &dyn RoomSource, _: f64) {
            self.events.push("rooms".into());
            self.selects.push(9);
        }
        fn update_cinema(&mut self, room: u32, dt: f32) {
            self.events.push(format!("cinema {room} {dt}"));
        }
        fn publish_room_scene(&mut self, room: u32) {
            self.events.push(format!("room scene {room}"));
        }
        fn release_hovered_hotspot(&mut self) {
            self.events.push("hover released".to_owned());
        }
        fn take_obj_selects(&mut self) -> Vec<u32> {
            if self.selects.is_empty() {
                return Vec::new();
            }
            self.events.push("obj selects".into());
            std::mem::take(&mut self.selects)
        }
        fn take_launch(&mut self) -> Option<crate::base::location_controller::Launch> {
            self.launch.take()
        }
        fn take_sequence_callbacks(&mut self) -> Vec<CameraDone> {
            std::mem::take(&mut self.callbacks)
        }
        fn set_fade_immediate(&mut self, level: f32) {
            self.fade = Some(level);
        }
        fn room_buttons(&mut self, _room: u32) -> Vec<crate::base::room_runtime::RoomButton> {
            self.buttons.clone()
        }
        fn open_vendor_window(
            &mut self,
            name: &[u8],
            close_first: bool,
            source: &crate::base::location_controller::VendorSource<'_>,
        ) {
            let keys = |k: Vec<i32>| k.iter().map(i32::to_string).collect::<Vec<_>>().join(",");
            self.events.push(format!(
                "open {} {close_first} offers {} news {} why {}",
                String::from_utf8_lossy(name),
                keys(source.offers.iter().map(|o| o.key).collect()),
                keys(source.news.iter().map(|n| n.key).collect()),
                source.why_empty,
            ));
        }
    }

    /// The launch script's start answers 5 once (`RequestGameflowStateFive`);
    /// its stop (`OnScriptStopped`, script state 1) answers the briefing
    /// with the screen faded at once; a launch without the script answers
    /// the briefing at once.
    #[test]
    fn the_launch_answers_five_then_the_briefing_at_the_scripts_stop() {
        use crate::base::location_controller::Launch;
        let mut state = GameflowState::default();
        let mut controller = LocationController::default();
        let mut server = Server::default();
        let mut host = Host {
            launch: Some(Launch::Script),
            ..Host::default()
        };
        let frame = |state: &mut GameflowState,
                     server: &mut Server,
                     host: &mut Host,
                     c: &mut LocationController| {
            base_frame(state, c, 20, 0.1, false, server, host)
        };
        assert_eq!(
            frame(&mut state, &mut server, &mut host, &mut controller),
            5
        );
        assert_eq!(
            frame(&mut state, &mut server, &mut host, &mut controller),
            0
        );
        host.callbacks.push(CameraDone::LaunchScriptStopped);
        assert_eq!(
            frame(&mut state, &mut server, &mut host, &mut controller),
            8
        );
        assert_eq!(host.fade, Some(1.0));
        let mut state = GameflowState::default();
        host.launch = Some(Launch::Briefing);
        assert_eq!(
            frame(&mut state, &mut server, &mut host, &mut controller),
            8
        );
    }

    /// `BaseWalkTick` runs in the base's own tick, after the controller's
    /// and before the rooms (`gameflow.cpp:282`), and not in the intro
    /// menu's (`IsBase`: the GF state only).
    #[test]
    fn walk_modes_panel_ticks_in_the_base_only() {
        let mut server = Server::default();
        let mut controller = LocationController::default();
        controller.current_room = 5;
        let mut rest = 0.0f32;
        let mut host = Host::default();
        let _ = tick_room_scene(
            &mut rest,
            &mut controller,
            0.1,
            false,
            &mut server,
            &mut host,
        );
        assert!(
            !host.events.iter().any(|e| e == "base walk"),
            "{:?}",
            host.events
        );
        let mut host = Host::default();
        let _ = tick_room_scene(
            &mut rest,
            &mut controller,
            0.1,
            true,
            &mut server,
            &mut host,
        );
        let at = |name: &str| host.events.iter().position(|e| e == name);
        assert!(at("base walk").is_some(), "{:?}", host.events);
        assert!(at("base walk") < at("rooms"), "{:?}", host.events);
    }

    /// The shared tick's order, which the gameflow's base frame and the
    /// intro menu's frame both make: the scripts with the whole
    /// milliseconds, the stopped sequences' server calls, the location
    /// change, the rooms and their start scripts' selections, the
    /// letterbox and fade, the scene, the later selections; the
    /// spaceflight location answers the briefing.
    #[test]
    fn the_room_scene_tick_keeps_the_order_and_its_server_calls() {
        let mut server = Server::default();
        let mut host = Host {
            location_change: Some(neuron_core::id::create_id(b"Spaceflight")),
            ..Host::default()
        };
        let mut controller = LocationController::default();
        controller.current_room = 5;
        let mut rest = 0.0005f32;
        let briefing = tick_room_scene(
            &mut rest,
            &mut controller,
            0.1,
            false,
            &mut server,
            &mut host,
        );
        assert!(briefing);
        assert_eq!(
            host.events,
            [
                "scripts 100",
                "rtc done",
                "mission responses",
                "location change",
                "rooms",
                "obj selects",
                "cinema 5 0.1",
                "room scene 5",
            ]
        );
        assert_eq!(server.sent.len(), 3);
        assert!(server.sent[0].starts_with("RtcDone"), "{:?}", server.sent);
        assert!(server.sent[1].starts_with("MissionResponse"));
        assert!(server.sent[2].starts_with("GfSelectObject"));
        assert!(!tick_room_scene(
            &mut rest,
            &mut controller,
            0.1,
            false,
            &mut server,
            &mut host
        ));
    }

    /// A character the bar's step clicks is selected on the server right
    /// after the step (`Slot12`'s `GFObjSelect`), before the room
    /// notifications the step asked for.
    #[test]
    fn the_bars_character_click_is_selected_after_its_step() {
        let mut server = Server::default();
        let mut host = Host {
            nav_click: Some((7, 3)),
            ..Host::default()
        };
        let mut controller = LocationController::default();
        controller.current_room = 5;
        with_nav_bar(
            &mut controller,
            &mut server,
            &mut host,
            &mut |_, _, _, _| {},
        );
        assert_eq!(host.events, ["nav bar", "obj selects"]);
        assert_eq!(server.sent.len(), 1);
        assert!(server.sent[0].starts_with("GfSelectObject"));
        assert!(host.selects.is_empty());
    }

    /// The base frame through the shared tick: the hold's zero time, the
    /// rest in the state, the briefing answered (8); nothing with the
    /// local server's tick skipped.
    #[test]
    fn the_base_frame_ticks_the_room_scene_unless_skipped() {
        let mut state = GameflowState {
            hold_until_frame: 10,
            ..GameflowState::default()
        };
        let mut controller = LocationController::default();
        let mut server = Server::default();
        let mut host = Host {
            location_change: Some(neuron_core::id::create_id(b"Spaceflight")),
            ..Host::default()
        };
        let skipped = base_frame(
            &mut state,
            &mut controller,
            20,
            0.1,
            true,
            &mut server,
            &mut host,
        );
        assert_eq!(skipped, 0);
        // A paused frame ticks nothing and draws its room.
        assert!(server.sent.is_empty());
        // The hovered character is let go of (PT191).
        assert_eq!(
            std::mem::take(&mut host.events),
            ["room scene 0", "hover released"]
        );
        // `SetClientAudioMode(3)` in every base frame, skipped or not.
        assert_eq!(host.sound.audio_mode, 3);
        host.sound.audio_mode = 1;
        let held = base_frame(
            &mut state,
            &mut controller,
            10,
            0.1,
            false,
            &mut server,
            &mut host,
        );
        assert_eq!(held, 8);
        assert_eq!(host.events[0], "scripts 0");
        // `BaseWalkTick` after the controller's tick, before the
        // rooms.
        let at = |name: &str| host.events.iter().position(|e| e == name);
        assert_eq!(
            at("base walk"),
            at("location change").map(|i| i + 1),
            "{:?}",
            host.events
        );
        assert!(
            host.events.iter().any(|e| e == "cinema 0 0"),
            "{:?}",
            host.events
        );
        host.events.clear();
        let _ = base_frame(
            &mut state,
            &mut controller,
            11,
            0.0335,
            false,
            &mut server,
            &mut host,
        );
        assert_eq!(host.events[0], "scripts 33");
        assert!((0.0004..0.0006).contains(&state.ms_remainder));
        assert_eq!(host.sound.audio_mode, 3);
    }

    /// PT4: a `HoldGameflowTime` the frame's click made (the launch tab's)
    /// holds this frame's room scene too, as the reference's click ran in
    /// the interface update before the base frame read the hold: the
    /// sequences take no time. Without it they take the frame's.
    #[test]
    fn a_hold_the_click_made_holds_its_own_frame() {
        for (held, ticked) in [(true, "scripts 0"), (false, "scripts 100")] {
            let mut state = GameflowState::default();
            let mut controller = LocationController::default();
            let mut server = Server::default();
            let mut host = Host {
                held,
                ..Host::default()
            };
            let _ = base_frame(
                &mut state,
                &mut controller,
                20,
                0.1,
                false,
                &mut server,
                &mut host,
            );
            assert_eq!(host.events[0], ticked, "held {held}");
            assert_eq!(state.frame_time, if held { 0.0 } else { 0.1 });
        }
    }

    /// `Dt` is taken before `TickGameflow` (`gameflow.cpp:337-345`): the
    /// frame whose tick loads a room and holds the time still ticks the
    /// material animations by it, so the new room's scrolling textures are
    /// one step on when the hold begins.
    #[test]
    fn a_hold_the_tick_made_leaves_its_own_frames_time() {
        let mut state = GameflowState::default();
        let mut host = Host {
            hold_in_tick: true,
            ..Host::default()
        };
        let _ = base_frame(
            &mut state,
            &mut LocationController::default(),
            20,
            0.1,
            false,
            &mut Server::default(),
            &mut host,
        );
        assert_eq!(host.events[0], "scripts 100");
        assert!(host.held);
        assert_eq!(state.frame_time, 0.1);
    }

    /// `EnterGameflowBase` sets the audio mode to 3 (`gameflow.cpp:704`),
    /// whatever the space state's camera left.
    #[test]
    fn the_gameflow_base_entry_sets_audio_mode_3() {
        let mut state = GameflowState::default();
        let mut controller = LocationController::default();
        let mut server = Server::default();
        let mut host = Host::default();
        host.sound.audio_mode = 2;
        assert!(enter_gameflow_base(
            &mut state,
            &mut controller,
            neuron_core::id::create_id(b"Li01_01_Base"),
            0,
            &mut server,
            &mut host,
        ));
        assert_eq!(host.sound.audio_mode, 3);
        // The bases' category of `persistent` sounds is loaded for the
        // stay (PT203).
        assert_eq!(host.sound.categories, 2);
        leave_gameflow_base(&mut controller, &mut server, &mut host);
        assert_eq!(host.sound.categories, 0);
    }

    #[test]
    fn init_takes_the_low_byte_and_destroy_clears_the_first_frame() {
        let mut s = GameflowState::default();
        assert!(s.init(0x100));
        assert!(s.first_frame_pending && !s.base_entered && !s.from_intro);
        s.init(1);
        assert!(s.from_intro);
        s.destroy();
        assert!(!s.first_frame_pending);
    }

    #[test]
    fn the_frame_answers_briefing_quit_and_five_once() {
        let mut s = GameflowState::default();
        assert_eq!(s.frame_result(), 0);
        s.quit = true;
        assert_eq!(s.frame_result(), 1);
        s.mission_briefing = true;
        assert_eq!(s.frame_result(), 8);
        s.state_five = true;
        assert_eq!(s.frame_result(), 5);
        assert_eq!(s.frame_result(), 8, "five is answered once");
    }

    #[test]
    fn the_script_milliseconds_keep_the_rest() {
        let mut rest = 0.0f32;
        let dt = f64::from(1.0f32 / 30.0);
        let ms: Vec<i32> = (0..3).map(|_| script_milliseconds(&mut rest, dt)).collect();
        assert_eq!(ms, [33, 33, 34]);
        assert!((0.0..0.001).contains(&rest));
    }

    /// A box answered in the interface update: its callback runs and its
    /// `MissionResponse` goes to the server in the input pass, before the
    /// server's tick (D2016).
    #[test]
    fn the_offer_answer_is_sent_with_the_input() {
        struct Offer(Host, Vec<(u32, u32, bool)>);
        impl LocationHost for Offer {
            fn read_room(&mut self, p: &[u8]) -> RoomData {
                self.0.read_room(p)
            }
            fn sound(&mut self) -> &mut dyn SoundCalls {
                self.0.sound()
            }
            fn rand(&mut self) -> i32 {
                0
            }
            fn base_loaded(&mut self, _: u32) {}
            fn sync_failed(&mut self) {}
            fn create_room_runtime(
                &mut self,
                _: u32,
                _: u32,
                _: &RoomData,
                _: Option<&ClientMarket>,
            ) {
            }
            fn destroy_room_runtime(&mut self, _: u32) {}
            fn update_room_character(&mut self, _: &CharacterProperties, _: &dyn RoomSource) {}
            fn room_entered(&mut self, _: u32, _: Option<&RoomData>, _: &LocationDb) {}
            fn nav_bar_destroy(&mut self) {}
            fn arrival_text_destroy(&mut self) {}
            fn inventory_location_left(&mut self) {}
            fn base_changed(&mut self, _: u32, _: u32) {}
            fn screen_room(&mut self, _: u32) {}
            fn poll_offer_dialogs(&mut self) {
                self.1.push((4, 8, true));
            }
            fn take_mission_responses(&mut self) -> Vec<(u32, u32, bool)> {
                std::mem::take(&mut self.1)
            }
        }
        let mut server = Server::default();
        let mut host = Offer(Host::default(), Vec::new());
        let mut controller = LocationController::default();
        let mut state = GameflowState::default();
        base_input(&mut state, false, &mut controller, &mut server, &mut host);
        assert_eq!(server.sent.len(), 1);
        assert!(server.sent[0].starts_with("MissionResponse"));
        assert!(server.sent[0].contains("field_00: 4"), "{}", server.sent[0]);
    }

    /// A pending character's click the bar found due goes to the server in
    /// the input pass, before the server's tick; without one the bar's
    /// actions stay for the base frame (D1721).
    #[test]
    fn a_due_character_click_is_sent_with_the_input() {
        let mut server = Server::default();
        let mut host = Host {
            nav_click: Some((0x55, 0)),
            ..Host::default()
        };
        let mut controller = LocationController::default();
        let mut state = GameflowState::default();
        // (The test host answers an offer in every pass.)
        let selects = |s: &Server| {
            let sent = s.sent.iter();
            sent.filter(|m| m.starts_with("GfSelectObject")).count()
        };
        base_input(&mut state, false, &mut controller, &mut server, &mut host);
        assert!(selects(&server) == 0 && host.nav_click.is_some());
        base_input(&mut state, true, &mut controller, &mut server, &mut host);
        assert_eq!(selects(&server), 1);
        assert!(host.nav_click.is_none());
        // The click's own pass, before the interface's update, leaves what
        // that update decides alone.
        host.nav_click = Some((0x55, 0));
        base_click(&mut state, &mut controller, &mut server, &mut host);
        assert!(selects(&server) == 1 && host.nav_click.is_some());
    }

    /// The bar's vendor hotspots open their windows over the current
    /// base's offers and news in their buckets' list order (an upsert
    /// moves a record to the tail) and the server's reason for an empty
    /// board.
    #[test]
    fn the_vendor_hotspots_read_the_current_base() {
        use crate::base::room_runtime::RoomButton;
        use crate::receiver::location::BaseMirror;
        use game_sim::protocol::base_props::{MissionVendorProperties, NewsBroadcastProperties};

        let mut server = Server::default();
        let mut base = BaseMirror::default();
        for key in [9, 2, 9] {
            let offer = MissionVendorProperties {
                key,
                base_id: 4,
                ..MissionVendorProperties::default()
            };
            base.mission_offers.upsert(key.cast_unsigned(), offer);
        }
        for key in [5, 1] {
            let news = NewsBroadcastProperties {
                key,
                base_id: 4,
                ..NewsBroadcastProperties::default()
            };
            base.news.upsert(key.cast_unsigned(), news);
        }
        server.db.bases.insert(4, Some(base));
        server.db.bases.insert(6, Some(BaseMirror::default()));
        server.db.vendor_why_empty = 3;
        let mut controller = LocationController::default();
        controller.current_base = 4;
        controller.current_room = 5;
        for (behavior, notify) in [(3, 3), (2, 2)] {
            let mut host = Host {
                nav_click: Some((7, notify)),
                buttons: vec![RoomButton {
                    behavior,
                    ..RoomButton::default()
                }],
                ..Host::default()
            };
            with_nav_bar(
                &mut controller,
                &mut server,
                &mut host,
                &mut |_, _, _, _| {},
            );
            let open = if behavior == 3 {
                "open NN_MissionVendor false offers 2,9 news 5,1 why 3"
            } else {
                "open NN_News true offers 2,9 news 5,1 why 3"
            };
            assert!(host.events.iter().any(|e| e == open), "{:?}", host.events);
        }
    }
}
