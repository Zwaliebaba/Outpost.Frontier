//! The client's frame (`TickClientFrame`, `client_frame_tick.cpp:188-293`;
//! work package P5.1, record 0009).
//!
//! The frame runs, in the C++ order: the oracle's tick, the global time, the
//! multiplayer disconnect check, the interface update of every registered
//! window root, the local server ([`crate::session::tick_local_server`]),
//! and the state machine. Each state draws and presents inside its own
//! update, before the frame enters another state; the port's draw is the
//! engine's, so the frame comes in two halves around it:
//! [`update_client_frame`] and [`enter_next_state`]. What the frame does
//! outside the state machine goes through [`FrameHost`].

use neuron_core::diag::tick_profile::{self, ClientTickSection};

use crate::client_state::{ClientStateId, ClientStates, EnvironmentKind, StateHost};

/// The text id of the "connection lost" box (`NnErrorRunModal(0x737, ...)`).
pub const CONNECTION_LOST_IDS: u32 = 0x737;

/// `MenuNavSetIntroModeRequest(3)`: back to the server list.
pub const INTRO_MODE_SERVER_SELECT: i32 = 3;

/// `MenuNavSetIntroModeRequest(2)`: the menu goes back to the character
/// page of the server the client is on.
pub const INTRO_MODE_CHARACTERS: i32 = 2;

/// `MenuNavSetIntroModeRequest(4)`: the character played last goes straight
/// back into the game.
pub const INTRO_MODE_RESPAWN: i32 = 4;

/// What `TickClientFrame` does outside the state machine.
pub trait FrameHost: StateHost {
    /// `OracleFrameTick` (oracle instrumentation, P0.5): the port's oracle
    /// mode's dumps and script (decision O53 (2)).
    /// `space` is the space state's controller, when it runs: what the
    /// script's lines make the client serve can fire through its weapons
    /// (decision O70, D1287).
    fn oracle_frame_tick(&mut self, space: Option<&mut crate::space_state::SpaceApp>);
    /// `OracleFrameTick` going on after a script line's call, which raised a
    /// prompt's modal loop, has returned: the line's record and the frame's
    /// remaining lines. Nothing by default.
    fn oracle_resume(&mut self, _space: Option<&mut crate::space_state::SpaceApp>) {}
    /// The state the oracle's tick asked for (`G_PendingClientStateId`,
    /// which `OracleFrameTick` sets for the script's `state` and its end),
    /// taken: the frame queues it on the state machine.
    fn take_pending_state(&mut self) -> Option<i32> {
        None
    }
    /// A load a window queued during the interface update
    /// (`QueueLoadGameCharacter(id, auto_save)`, the load and save
    /// window's), taken, with its `FadeIn(true)` made: the frame queues it on
    /// the state machine, whose answer this frame it replaces.
    fn take_queued_load(&mut self) -> Option<(Vec<u8>, bool)> {
        None
    }
    /// `ShouldSkipLocalServerTick`: the single-player server tick is paused.
    fn skip_local_server_tick(&self) -> bool;
    /// `Timing::UpdateGlobalTime(dt)`.
    fn update_global_time(&mut self, dt: f64);
    /// `SinglePlayer()`.
    fn single_player(&self) -> bool;
    /// `G_Server`'s identity: `None` without a server; a new value whenever
    /// the server changes.
    fn server(&self) -> Option<u64>;
    /// `G_bServerDisconnected`: the multiplayer server dropped the client.
    fn server_disconnected(&self) -> bool;
    /// `G_bServerConnected`: the connect response had arrived.
    fn server_connected(&self) -> bool;
    /// Both flags cleared.
    fn clear_server_flags(&mut self);
    /// `NnErrorRunModal(ids, update_server, nullptr)`: the error box and its
    /// modal frames until it closes.
    fn run_error_modal(&mut self, ids: u32, update_server: bool) -> bool;
    /// A modal box's frame (record 0009 point 5: the nested loop's body in
    /// place of the client's frame): true when one ran, and the frame does
    /// nothing more. None by default.
    fn modal_frame(&mut self, _dt: f64) -> bool {
        false
    }
    /// `MenuNavIsServerSelectActive`.
    fn server_select_active(&self) -> bool;
    /// `MenuNavSetIntroModeRequest(mode)`.
    fn set_intro_mode_request(&mut self, mode: i32);
    /// `Win3DUpdateAll(dt)`: the update of every registered window root.
    fn update_interface(&mut self, dt: f64);
    /// `TickLocalServer((float)dt)`, ordinarily
    /// [`crate::session::tick_local_server`] over the client's session, with
    /// the current state's space controller for the delivery's client
    /// effects (`RpcClientPump`'s handlers, before the server's frame).
    fn tick_local_server(&mut self, dt: f32, space: Option<&mut crate::space_state::SpaceApp>);
    /// After the states' update, and again after a state change: what the
    /// frame's scene sequences asked of the engine's effects. Nothing by
    /// default.
    fn end_client_frame(&mut self) {}
    /// A NeuroNet prompt's modal loop runs (`PumpWhilePromptUp`: the prompt
    /// an entry point raised is up). False by default.
    fn prompt_modal(&mut self) -> bool {
        false
    }
    /// The end of the loop's frame: a prompt that answered is closed and its
    /// caller gets the answer, which may raise the next prompt. Nothing by
    /// default.
    fn finish_prompt(&mut self) {}
}

/// The frame's own memory: the server of the previous frame
/// (`G_FrameLastServer`), and the frame a prompt's modal loop suspended.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FrameState {
    last_server: Option<u64>,
    suspended: Option<Suspended>,
    /// The state the frame enters after its draw (`NextState`), 0 to stay.
    next: i32,
    /// The state machine ran without a state's update, which holds the
    /// frame's draw.
    undrawn: bool,
}

impl FrameState {
    /// Whether the state's update, which holds the C++'s draw, ran in the
    /// frame [`update_client_frame`] ran last. It didn't when a quit or a
    /// lost server forced the intro, nor without a state; a modal loop's
    /// frame draws.
    #[must_use]
    pub fn drawn(&self) -> bool {
        !self.undrawn
    }
}

/// A frame that raised a prompt's modal loop: the reference's
/// `TickClientFrame` waits inside the call that raised it until the loop
/// returns, then goes on with its own frame time.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Suspended {
    dt: f64,
    stage: Stage,
}

/// Where the frame waits.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Stage {
    /// Inside the oracle's tick: a script line's click raised it.
    Oracle,
    /// Inside `Win3DUpdateAll`: a window's update raised it.
    Interface { server_changed: bool },
}

/// One client frame (`TickClientFrame(dt)`).
pub fn tick_client_frame<C: FrameHost>(
    frame: &mut FrameState,
    states: &mut ClientStates<C>,
    cx: &mut C,
    dt: f64,
) {
    update_client_frame(frame, states, cx, dt);
    enter_next_state(frame, states, cx);
}

/// `TickClientFrame` up to the state's update, whose draw follows (the
/// engine's frame); then [`enter_next_state`]. The state that asked for
/// another one is still current, so its last frame is drawn with its own
/// scene, as the C++ states draw inside their update.
pub fn update_client_frame<C: FrameHost>(
    frame: &mut FrameState,
    states: &mut ClientStates<C>,
    cx: &mut C,
    dt: f64,
) {
    frame.undrawn = false;
    // A modal box's loop runs in place of the frame, as the reference's
    // nested loop stops `TickClientFrame` (the oracle's script waits).
    if cx.modal_frame(dt) {
        return;
    }
    if let Some(suspended) = frame.suspended {
        prompt_loop_frame(frame, states, cx, dt, suspended);
        return;
    }
    cx.oracle_frame_tick(states.space_app());
    if let Some(id) = cx.take_pending_state() {
        states.set_pending(id);
    }
    // A script line's click raised a prompt's modal loop inside the tick:
    // the rest of the frame waits for it.
    if cx.prompt_modal() {
        frame.suspended = Some(Suspended {
            dt,
            stage: Stage::Oracle,
        });
        return;
    }
    after_oracle(frame, states, cx, dt);
}

/// The frame after the oracle's tick: the global time, the disconnect
/// check, the interface update, then the rest of the frame.
fn after_oracle<C: FrameHost>(
    frame: &mut FrameState,
    states: &mut ClientStates<C>,
    cx: &mut C,
    dt: f64,
) {
    if !cx.skip_local_server_tick() {
        cx.update_global_time(dt);
    }

    let server = cx.server();
    let server_changed = frame.last_server != server;
    frame.last_server = server;

    if !cx.quit_requested() && !cx.single_player() && cx.server_disconnected() {
        // The box's loop holds the frame ([`FrameHost::modal_frame`]); once
        // it has closed the connect response counts no more.
        if cx.server_connected() && cx.run_error_modal(CONNECTION_LOST_IDS, false) {
            return;
        }
        cx.clear_server_flags();
        cx.shutdown_server_connection();
        if !cx.server_select_active() {
            cx.set_intro_mode_request(INTRO_MODE_SERVER_SELECT);
            cx.set_quit_requested(true);
        }
    }

    {
        let _profile = tick_profile::scope(ClientTickSection::Ui);
        states.before_interface_current(cx);
        cx.update_interface(dt);
    }
    // A prompt's modal loop raised by the update (a caption's click): the
    // rest of this frame waits for it.
    if cx.prompt_modal() {
        frame.suspended = Some(Suspended {
            dt,
            stage: Stage::Interface { server_changed },
        });
        return;
    }
    finish_frame(frame, states, cx, dt, server_changed);
}

/// `PumpWhilePromptUp`'s iteration (`nn_prompt.cpp`), in place of the
/// client's frame while a prompt's modal loop runs: the oracle's tick (the
/// script runs under a prompt), `Win3DUpdateAll` and the current state's
/// update (`CallClientStateUpdateSlot`, its next state ignored), with
/// neither the global time, the local server's tick nor a state change.
/// The prompt that answered returns into its caller, which may raise the
/// next one; once none is up the suspended frame goes on with its own frame
/// time: its server tick, a second update of the state and the state
/// machine, as the reference's `TickClientFrame` does after the loop.
fn prompt_loop_frame<C: FrameHost>(
    frame: &mut FrameState,
    states: &mut ClientStates<C>,
    cx: &mut C,
    dt: f64,
    suspended: Suspended,
) {
    cx.oracle_frame_tick(states.space_app());
    if let Some(id) = cx.take_pending_state() {
        states.set_pending(id);
    }
    {
        let _profile = tick_profile::scope(ClientTickSection::Ui);
        cx.update_interface(dt);
    }
    {
        let _profile = tick_profile::scope(ClientTickSection::Game);
        #[allow(clippy::cast_possible_truncation)]
        let _ = states.update_current(cx, dt as f32);
    }
    cx.finish_prompt();
    if cx.prompt_modal() {
        cx.end_client_frame();
        return;
    }
    frame.suspended = None;
    match suspended.stage {
        Stage::Oracle => {
            cx.oracle_resume(states.space_app());
            if let Some(id) = cx.take_pending_state() {
                states.set_pending(id);
            }
            if cx.prompt_modal() {
                frame.suspended = Some(suspended);
                return;
            }
            after_oracle(frame, states, cx, suspended.dt);
        }
        Stage::Interface { server_changed } => {
            finish_frame(frame, states, cx, suspended.dt, server_changed);
        }
    }
}

/// The frame after its interface update: a queued load, the server's tick
/// and the state's update.
fn finish_frame<C: FrameHost>(
    frame: &mut FrameState,
    states: &mut ClientStates<C>,
    cx: &mut C,
    dt: f64,
    server_changed: bool,
) {
    if let Some((id, auto_save)) = cx.take_queued_load() {
        states.queue_load_game_character(cx, &id, auto_save);
    }
    {
        let _profile = tick_profile::scope(ClientTickSection::Ui);
        states.after_interface_current(cx);
    }
    // `(float)dt`: the C++ narrows the frame time for the server and the
    // states.
    #[allow(clippy::cast_possible_truncation)]
    let dt32 = dt as f32;
    {
        let _profile = tick_profile::scope(ClientTickSection::Server);
        cx.tick_local_server(dt32, states.space_app());
    }

    let mut next = 0;
    let mut force_intro = false;
    frame.undrawn = true;
    if server_changed
        && cx.server().is_none()
        && states.current() != Some(EnvironmentKind::IntroFocus)
    {
        if !cx.single_player() {
            cx.set_intro_mode_request(INTRO_MODE_SERVER_SELECT);
        }
        force_intro = true;
    } else {
        if states.current().is_some() {
            if cx.quit_requested() {
                force_intro = true;
            } else {
                let _profile = tick_profile::scope(ClientTickSection::Game);
                next = states.update_current(cx, dt32);
                frame.undrawn = false;
            }
        }
        if !force_intro && cx.quit_requested() {
            force_intro = true;
        }
    }
    if force_intro {
        next = ClientStateId::Intro.raw();
        cx.set_quit_requested(false);
    }
    frame.next = states.consume_pending(next);
    cx.end_client_frame();
}

/// The end of `TickClientFrame`, after the frame's draw: the state the
/// frame asked for is entered (`EnterClientState`), and without a state the
/// quit is posted. Nothing while a prompt's modal loop holds the frame.
pub fn enter_next_state<C: FrameHost>(
    frame: &mut FrameState,
    states: &mut ClientStates<C>,
    cx: &mut C,
) {
    if frame.suspended.is_some() {
        return;
    }
    let next = std::mem::take(&mut frame.next);
    if next != 0 {
        states.enter(cx, next);
        cx.end_client_frame();
    }
    if states.current().is_none() {
        cx.post_quit();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client_state::Environment;

    #[derive(Default)]
    struct Host {
        log: Vec<String>,
        single_player: bool,
        server: Option<u64>,
        disconnected: bool,
        connected: bool,
        quit: bool,
        server_select: bool,
        skip: bool,
        answer: i32,
        queued_load: Option<(Vec<u8>, bool)>,
        /// The next interface update raises a modal prompt.
        raise_prompt: bool,
        /// The next oracle tick (a script line's click) raises one.
        raise_in_oracle: bool,
        /// A prompt's modal loop runs; the loop's frames left before it
        /// answers.
        modal: bool,
        frames_to_answer: u32,
        /// The states log their shares of the interface's input.
        log_input: bool,
    }

    impl StateHost for Host {
        fn note_client_screen(&mut self, id: i32) {
            self.log.push(format!("enter {id}"));
        }
        fn refresh_loading_progress(&mut self) {}
        fn start_loading_screen(&mut self) {}
        fn post_quit(&mut self) {
            self.log.push("post quit".into());
        }
        fn preferences_open(&self) -> bool {
            false
        }
        fn clear_nn_screen_up(&mut self) {}
        fn shutdown_server_connection(&mut self) {
            self.log.push("shutdown server".into());
        }
        fn connect_and_login(&mut self) -> bool {
            false
        }
        fn request_character_info(&mut self) -> bool {
            false
        }
        fn select_character(&mut self, _: &[u8]) -> bool {
            false
        }
        fn player_base_id(&self) -> u32 {
            0
        }
        fn skip_autosave(&mut self) {
            self.log.push("skip autosave".into());
        }
        fn quit_requested(&self) -> bool {
            self.quit
        }
        fn set_quit_requested(&mut self, quit: bool) {
            self.quit = quit;
            self.log.push(format!("quit {quit}"));
        }
    }

    impl FrameHost for Host {
        fn oracle_frame_tick(&mut self, _: Option<&mut crate::space_state::SpaceApp>) {
            self.log.push("oracle".into());
            if std::mem::take(&mut self.raise_in_oracle) {
                self.modal = true;
            }
        }
        fn oracle_resume(&mut self, _: Option<&mut crate::space_state::SpaceApp>) {
            self.log.push("resume".into());
        }
        fn skip_local_server_tick(&self) -> bool {
            self.skip
        }
        fn update_global_time(&mut self, dt: f64) {
            self.log.push(format!("time {dt}"));
        }
        fn single_player(&self) -> bool {
            self.single_player
        }
        fn server(&self) -> Option<u64> {
            self.server
        }
        fn server_disconnected(&self) -> bool {
            self.disconnected
        }
        fn server_connected(&self) -> bool {
            self.connected
        }
        fn clear_server_flags(&mut self) {
            self.disconnected = false;
            self.connected = false;
            self.log.push("clear flags".into());
        }
        fn run_error_modal(&mut self, ids: u32, update_server: bool) -> bool {
            self.log.push(format!("error {ids:#x} {update_server}"));
            false
        }
        fn server_select_active(&self) -> bool {
            self.server_select
        }
        fn set_intro_mode_request(&mut self, mode: i32) {
            self.log.push(format!("intro mode {mode}"));
        }
        fn update_interface(&mut self, dt: f64) {
            self.log.push(format!("ui {dt}"));
            if std::mem::take(&mut self.raise_prompt) {
                self.modal = true;
            }
        }
        fn prompt_modal(&mut self) -> bool {
            self.modal
        }
        fn finish_prompt(&mut self) {
            if self.frames_to_answer == 0 {
                self.log.push("answered".into());
                self.modal = false;
            } else {
                self.frames_to_answer -= 1;
            }
        }
        fn take_queued_load(&mut self) -> Option<(Vec<u8>, bool)> {
            self.queued_load.take()
        }
        fn tick_local_server(&mut self, dt: f32, _: Option<&mut crate::space_state::SpaceApp>) {
            self.log.push(format!("server {dt}"));
        }
    }

    struct State(EnvironmentKind);

    impl Environment<Host> for State {
        fn kind(&self) -> EnvironmentKind {
            self.0
        }
        fn init(&mut self, cx: &mut Host, _: i32) -> bool {
            cx.log.push(format!("{:?} init", self.0));
            true
        }
        fn destroy(&mut self, cx: &mut Host) {
            cx.log.push(format!("{:?} destroy", self.0));
        }
        fn resume(&mut self, _: &mut Host) {}
        fn before_interface(&mut self, cx: &mut Host) {
            if cx.log_input {
                cx.log.push("before the interface".into());
            }
        }
        fn after_interface(&mut self, cx: &mut Host) {
            if cx.log_input {
                cx.log.push("after the interface".into());
            }
        }
        fn update(&mut self, cx: &mut Host, dt: f32) -> i32 {
            cx.log.push(format!("{:?} update {dt}", self.0));
            cx.answer
        }
    }

    fn states() -> ClientStates<Host> {
        ClientStates::new(
            Box::new(State(EnvironmentKind::Space)),
            Box::new(State(EnvironmentKind::Gameflow)),
            Box::new(State(EnvironmentKind::IntroFocus)),
            Box::new(State(EnvironmentKind::MissionBriefing)),
        )
    }

    fn frame(f: &mut FrameState, s: &mut ClientStates<Host>, h: &mut Host) -> Vec<String> {
        h.log.clear();
        tick_client_frame(f, s, h, 0.25);
        std::mem::take(&mut h.log)
    }

    #[test]
    fn a_frame_runs_time_ui_server_then_the_state() {
        let (mut f, mut s) = (FrameState::default(), states());
        let mut h = Host {
            single_player: true,
            server: Some(1),
            ..Host::default()
        };
        s.enter(&mut h, 6);
        assert_eq!(
            frame(&mut f, &mut s, &mut h),
            [
                "oracle",
                "time 0.25",
                "ui 0.25",
                "server 0.25",
                "IntroFocus update 0.25"
            ]
        );
        h.skip = true;
        h.answer = 2;
        assert_eq!(
            frame(&mut f, &mut s, &mut h),
            [
                "oracle",
                "ui 0.25",
                "server 0.25",
                "IntroFocus update 0.25",
                "enter 2",
                "IntroFocus destroy",
                "Space init"
            ]
        );
    }

    /// A prompt's modal loop raised by the interface update suspends the
    /// frame after it; the loop's frames tick the oracle, update the
    /// interface and the state, with no time, server or state change; once
    /// the prompt has answered the suspended frame goes on with its own
    /// frame time: the server's tick and the state's second update.
    /// D1721: the state's share of the input runs around the interface's
    /// update, both before the server's tick.
    #[test]
    fn the_states_input_runs_around_the_interfaces_update() {
        let (mut f, mut s) = (FrameState::default(), states());
        let mut h = Host {
            single_player: true,
            server: Some(1),
            log_input: true,
            ..Host::default()
        };
        s.enter(&mut h, 6);
        let log = frame(&mut f, &mut s, &mut h);
        let at = |what: &str| {
            let found = log.iter().position(|l| l.starts_with(what));
            found.unwrap_or_else(|| panic!("{what}: {log:?}"))
        };
        let interface = at("ui");
        assert_eq!(at("before the interface") + 1, interface);
        assert_eq!(at("after the interface"), interface + 1);
        assert!(interface < at("server"));
    }

    #[test]
    fn a_prompts_modal_loop_runs_in_place_of_the_frame() {
        let (mut f, mut s) = (FrameState::default(), states());
        let mut h = Host {
            single_player: true,
            server: Some(1),
            ..Host::default()
        };
        s.enter(&mut h, 6);
        h.raise_prompt = true;
        h.frames_to_answer = 1;
        h.log.clear();
        tick_client_frame(&mut f, &mut s, &mut h, 0.5);
        assert_eq!(h.log, ["oracle", "time 0.5", "ui 0.5"], "suspended");
        assert_eq!(
            frame(&mut f, &mut s, &mut h),
            ["oracle", "ui 0.25", "IntroFocus update 0.25"],
            "the loop's frame, the prompt still up"
        );
        h.answer = 2;
        assert_eq!(
            frame(&mut f, &mut s, &mut h),
            [
                "oracle",
                "ui 0.25",
                "IntroFocus update 0.25",
                "answered",
                "server 0.5",
                "IntroFocus update 0.5",
                "enter 2",
                "IntroFocus destroy",
                "Space init"
            ],
            "the loop's last frame, then the suspended frame with its time"
        );
        assert_eq!(
            frame(&mut f, &mut s, &mut h)[..3],
            ["oracle", "time 0.25", "ui 0.25"],
            "the frames go on"
        );
    }

    /// A script line's click raising the loop inside the oracle's tick: the
    /// frame waits right after the tick; once the loop ends the tick goes on
    /// (`resume`), then the rest of the frame with its own time.
    #[test]
    fn a_modal_loop_raised_by_the_script_waits_inside_the_tick() {
        let (mut f, mut s) = (FrameState::default(), states());
        let mut h = Host {
            single_player: true,
            server: Some(1),
            ..Host::default()
        };
        s.enter(&mut h, 6);
        h.raise_in_oracle = true;
        h.log.clear();
        tick_client_frame(&mut f, &mut s, &mut h, 0.5);
        assert_eq!(h.log, ["oracle"], "suspended inside the tick");
        assert_eq!(
            frame(&mut f, &mut s, &mut h),
            [
                "oracle",
                "ui 0.25",
                "IntroFocus update 0.25",
                "answered",
                "resume",
                "time 0.5",
                "ui 0.5",
                "server 0.5",
                "IntroFocus update 0.5"
            ]
        );
    }

    /// The states draw inside their update, before `EnterClientState`: the
    /// frame that asks for another state ends with the asking one current,
    /// and only the second half enters the other.
    #[test]
    fn the_next_state_is_entered_after_the_frames_draw() {
        let (mut f, mut s) = (FrameState::default(), states());
        let mut h = Host {
            single_player: true,
            answer: 3,
            ..Host::default()
        };
        s.enter(&mut h, 2);
        update_client_frame(&mut f, &mut s, &mut h, 0.25);
        assert!(f.drawn());
        assert_eq!(s.current(), Some(EnvironmentKind::Space), "still drawn");
        assert_eq!(h.log.last().map(String::as_str), Some("Space update 0.25"));
        enter_next_state(&mut f, &mut s, &mut h);
        assert_eq!(s.current(), Some(EnvironmentKind::Gameflow));
        // Entered once.
        h.log.clear();
        enter_next_state(&mut f, &mut s, &mut h);
        assert_eq!(h.log, [""; 0]);
        // A quit forces the intro without the update, so without a draw.
        h.quit = true;
        update_client_frame(&mut f, &mut s, &mut h, 0.25);
        assert!(!f.drawn());
        assert_eq!(s.current(), Some(EnvironmentKind::Gameflow));
        enter_next_state(&mut f, &mut s, &mut h);
        assert_eq!(s.current(), Some(EnvironmentKind::IntroFocus));
    }

    #[test]
    fn a_pending_state_wins_over_the_answer() {
        let (mut f, mut s) = (FrameState::default(), states());
        let mut h = Host {
            single_player: true,
            answer: 2,
            ..Host::default()
        };
        s.enter(&mut h, 6);
        s.set_pending(8);
        let log = frame(&mut f, &mut s, &mut h);
        assert_eq!(
            log[log.len() - 3..],
            ["enter 8", "IntroFocus destroy", "MissionBriefing init"]
        );
    }

    #[test]
    fn a_quit_request_returns_to_the_intro_without_the_update() {
        let (mut f, mut s) = (FrameState::default(), states());
        let mut h = Host {
            single_player: true,
            ..Host::default()
        };
        s.enter(&mut h, 2);
        h.quit = true;
        let log = frame(&mut f, &mut s, &mut h);
        assert_eq!(
            log,
            [
                "oracle",
                "time 0.25",
                "ui 0.25",
                "server 0.25",
                "quit false",
                "enter 6",
                "Space destroy",
                "IntroFocus init"
            ]
        );
    }

    #[test]
    fn a_lost_server_drops_a_multiplayer_game_to_the_server_list() {
        let (mut f, mut s) = (FrameState::default(), states());
        let mut h = Host {
            server: Some(7),
            ..Host::default()
        };
        s.enter(&mut h, 2);
        frame(&mut f, &mut s, &mut h);
        h.disconnected = true;
        h.connected = true;
        let log = frame(&mut f, &mut s, &mut h);
        assert_eq!(
            log,
            [
                "oracle",
                "time 0.25",
                "error 0x737 false",
                "clear flags",
                "shutdown server",
                "intro mode 3",
                "quit true",
                "ui 0.25",
                "server 0.25",
                "quit false",
                "enter 6",
                "Space destroy",
                "IntroFocus init"
            ]
        );
    }

    #[test]
    fn a_server_gone_this_frame_forces_the_intro_and_no_state_posts_the_quit() {
        let (mut f, mut s) = (FrameState::default(), states());
        let mut h = Host {
            single_player: true,
            server: Some(1),
            ..Host::default()
        };
        s.enter(&mut h, 2);
        frame(&mut f, &mut s, &mut h);
        h.server = None;
        let log = frame(&mut f, &mut s, &mut h);
        assert_eq!(
            log[4..],
            ["quit false", "enter 6", "Space destroy", "IntroFocus init"]
        );
        // A frame with no current state posts the quit.
        let mut empty = states();
        let log = frame(&mut f, &mut empty, &mut h);
        assert_eq!(log.last().map(String::as_str), Some("post quit"));
    }

    /// A load the interface queued (the load and save window's) replaces
    /// the state's answer in the same frame: state 7 is entered, and an
    /// autosave tells the server to skip its autosave.
    #[test]
    fn a_queued_load_enters_the_load_state_in_its_frame() {
        let (mut f, mut s) = (FrameState::default(), states());
        let mut h = Host {
            single_player: true,
            server: Some(1),
            ..Host::default()
        };
        s.enter(&mut h, 2);
        h.queued_load = Some((b"auto".to_vec(), true));
        let log = frame(&mut f, &mut s, &mut h);
        let ui = log
            .iter()
            .position(|l| l == "ui 0.25")
            .expect("the interface");
        let skip = log
            .iter()
            .position(|l| l == "skip autosave")
            .expect("the skip");
        assert!(ui < skip, "{log:?}");
        assert!(log.iter().any(|l| l == "enter 7"), "{log:?}");
    }
}
