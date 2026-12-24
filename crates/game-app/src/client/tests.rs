use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use game_sim::data::config::GameData;
use game_sim::object::World;
use game_sim::object::world::WorldConfig;
use game_sim::protocol::to_client::{CharacterInfo, ConnectResponse, LoginResponse};
use game_sim::protocol::{ClientMessage, ToClient, ToServer};
use neuron_client::ui::widescreen::Surface;
use neuron_core::net::transport::{
    LOOPBACK_CONNECTION, LoopbackTransport, Transport, TransportEvent, loopback,
};
use neuron_core::time::ManualClock;

use super::*;
use crate::frame::{FrameState, tick_client_frame};
use crate::oracle::script::OracleScript;

type Calls = Rc<RefCell<Vec<String>>>;
type Cx<'a> = ClientContext<'a, Ui, ManualClock>;

/// A recording single-player server: it answers the connection, the login
/// (status 3) and the character list (empty) in its pump, and records its
/// calls.
struct Server {
    world: World,
    end: LoopbackTransport<ToClient, ToServer>,
    calls: Calls,
    /// The mission records made since the last take (PT46), each a name
    /// the take stamps with the frame it is given.
    mission: Calls,
    /// The login's answer (3, or 6 for a restart save it cannot make).
    login_status: u8,
}

impl Server {
    fn reply(&mut self, message: impl Into<game_sim::protocol::ServerMessage>) {
        let _ = self
            .end
            .send(LOOPBACK_CONNECTION, ToClient::Server(message.into()));
    }
}

impl Session for Server {
    fn world(&mut self) -> &mut World {
        &mut self.world
    }
    fn world_ref(&self) -> &World {
        &self.world
    }
    fn update(&mut self) {
        while let Some(event) = self.end.poll() {
            match event {
                TransportEvent::Connected(_) => {
                    self.calls.borrow_mut().push("connect".into());
                    self.reply(ConnectResponse { value: 1 });
                }
                TransportEvent::Message {
                    message: ToServer::Client(m),
                    ..
                } => match m {
                    ClientMessage::Login(_) => {
                        self.calls.borrow_mut().push("login".into());
                        self.reply(LoginResponse {
                            value: self.login_status,
                        });
                    }
                    ClientMessage::RequestCharInfo(_) => {
                        self.calls.borrow_mut().push("character info".into());
                        self.reply(CharacterInfo {
                            records: Vec::new(),
                            save_failure_count: 0,
                        });
                    }
                    ClientMessage::DestroyChar(d) => {
                        self.calls.borrow_mut().push(format!(
                            "destroy {}",
                            String::from_utf8_lossy(&d.character_id)
                        ));
                        self.reply(CharacterInfo {
                            records: Vec::new(),
                            save_failure_count: 0,
                        });
                    }
                    m => self.calls.borrow_mut().push(format!("{m:?}")),
                },
                _ => {}
            }
        }
    }
    fn elapse_time(&mut self, _dt: f32) {
        self.calls.borrow_mut().push("elapse".into());
    }
    fn single_player(&self) -> bool {
        true
    }
    fn take_mission_trace(&mut self, frame: u32) -> Vec<String> {
        std::mem::take(&mut *self.mission.borrow_mut())
            .into_iter()
            .map(|name| format!("{name}@{frame}"))
            .collect()
    }
}

fn request() -> LocalServerRequest {
    LocalServerRequest {
        install_dir: ".".into(),
        user_data: ".".into(),
        seed: crate::oracle::script::RAND_SEED,
        oracle: true,
    }
}

fn oracle(script: &str) -> OracleRun {
    OracleRun {
        script: OracleScript::start(script, "s", "o"),
        out: "o".into(),
        keymap: Vec::new(),
        layout: Vec::new(),
        audio: crate::oracle::audio::AudioLog::new(),
        sources: Vec::new(),
        effects: Vec::new(),
        rand: Vec::new(),
        mission: Vec::new(),
        spill: None,
    }
}

/// The context over a plain interface, a recording server and `script`,
/// with state 6 entered as `WinMain` ends its start-up.
fn run_with(
    ui: Ui,
    script: &str,
    calls: &Calls,
    starter: StartLocalServer<'_>,
    test: impl for<'a> FnOnce(&mut ClientStates<Cx<'a>>, &mut Cx<'a>),
) {
    run_with_prefs(ui, script, calls, starter, |_| {}, test);
}

/// [`run_with`], `prefs` first changing the client's preferences (as the
/// start-up's load of `PerfOptions.ini` would) before state 6.
fn run_with_prefs(
    ui: Ui,
    script: &str,
    calls: &Calls,
    starter: StartLocalServer<'_>,
    prefs: impl FnOnce(&mut crate::perf_options::PerfOptions),
    test: impl for<'a> FnOnce(&mut ClientStates<Cx<'a>>, &mut Cx<'a>),
) {
    let _ = calls;
    let mut t = 0.0;
    let mut cx = ClientContext::new(
        ui,
        ClientTiming::new(ManualClock::new(Some(1000))),
        Some(oracle(script)),
        starter,
        request(),
        Box::new(move || {
            t += 0.001;
            t
        }),
    );
    prefs(&mut cx.core.preferences.perf);
    let mut states = client_states();
    states.enter(&mut cx, 6);
    test(&mut states, &mut cx);
}

fn starter(
    calls: &Calls,
) -> impl FnMut(&LocalServerRequest) -> Option<(Box<dyn Session>, crate::session::LocalClientEnd)> {
    starter_with(calls, 3)
}

/// [`starter`] whose server answers the login with `login_status`.
fn starter_with(
    calls: &Calls,
    login_status: u8,
) -> impl FnMut(&LocalServerRequest) -> Option<(Box<dyn Session>, crate::session::LocalClientEnd)> {
    let calls = Rc::clone(calls);
    move |_| {
        calls.borrow_mut().push("start".into());
        let (client, end) = loopback();
        let server = Server {
            world: World::new(Arc::new(GameData::default()), WorldConfig::default()),
            end,
            calls: Rc::clone(&calls),
            mission: Calls::default(),
            login_status,
        };
        Some((Box::new(server) as Box<dyn Session>, client))
    }
}

fn plain_ui() -> Ui {
    Ui::new(Surface::new(1024, 768))
}

fn frames<'a>(states: &mut ClientStates<Cx<'a>>, cx: &mut Cx<'a>, n: u32) {
    let mut frame = FrameState::default();
    for _ in 0..n {
        tick_client_frame(&mut frame, states, cx, crate::oracle::script::FRAME_SECONDS);
    }
}

fn screens(cx: &ClientContext<'_, Ui, ManualClock>) -> Vec<String> {
    cx.core
        .oracle
        .as_ref()
        .unwrap()
        .script
        .session()
        .iter()
        .filter(|l| l.contains("\"rec\":\"screen\""))
        .cloned()
        .collect()
}

/// PT46: a mission record the server makes after a frame's local-server
/// tick (the space entry's and the landing's loading waits pump it) is
/// stamped with that frame, as the C++ hook stamps a record as it is made,
/// not with the next frame's.
#[test]
fn a_mission_record_after_the_frames_tick_keeps_its_frame() {
    let calls = Calls::default();
    let mission = Calls::default();
    let mut start = {
        let calls = Rc::clone(&calls);
        let mission = Rc::clone(&mission);
        move |_: &LocalServerRequest| {
            let (client, end) = loopback();
            let server = Server {
                world: World::new(Arc::new(GameData::default()), WorldConfig::default()),
                end,
                calls: Rc::clone(&calls),
                mission: Rc::clone(&mission),
                login_status: 3,
            };
            Some((Box::new(server) as Box<dyn Session>, client))
        }
    };
    run_with(
        plain_ui(),
        "wait 1000\n",
        &calls,
        &mut start,
        |states, cx| {
            frames(states, cx, 2);
            let frame = cx.core.oracle.as_ref().unwrap().script.frame();
            // Made after the frame's tick, as a loading wait's pump makes it.
            mission.borrow_mut().push("launch".into());
            frames(states, cx, 1);
            let run = cx.core.oracle.as_ref().unwrap();
            assert_eq!(run.mission, [format!("launch@{frame}")]);
        },
    );
}

#[test]
fn start_up_enters_the_intro_and_logs_in() {
    let calls = Calls::default();
    let mut start = starter(&calls);
    run_with(
        plain_ui(),
        "wait 1000\n",
        &calls,
        &mut start,
        |states, cx| {
            assert_eq!(states.current(), Some(EnvironmentKind::IntroFocus));
            assert_eq!(
                screens(cx),
                [r#"{"frame":0,"rec":"screen","kind":"client","id":6}"#]
            );
            let login = &cx.core.link.as_ref().expect("a server").receiver.login;
            assert_eq!(login.login_status, 3);
            assert!(login.characters.is_some());
            assert_eq!(
                cx.core.iclient_lines(),
                [
                    r#"{"frame":0,"seq":1,"slot":10,"m":"Startup","a":{"MaxPlayers":1,"Port":14041}}"#,
                    r#"{"frame":0,"seq":1,"slot":10,"m":"Startup","r":true}"#,
                    r#"{"frame":0,"seq":2,"slot":11,"m":"OnConnect","a":{"ClientId":1}}"#,
                    r#"{"frame":0,"seq":3,"slot":12,"m":"SendServerLoginResponse","a":{"ClientId":1,"Status":3}}"#,
                    r#"{"frame":0,"seq":4,"slot":13,"m":"SendServerCharacterInfo","a":{"ClientId":1,"Characters":"present"}}"#,
                ]
            );
        },
    );
    let calls = calls.borrow();
    assert_eq!(calls[..3], ["start", "connect", "login"]);
    // The difficulty follows the login, then the list is asked for:
    // `GetPerfOptionSlot(6)`, 0 while `DIFFICULTY_SCALE` was never applied.
    assert_eq!(
        calls[3],
        "ReqDifficultyScale(ReqDifficultyScale { value: 0.0 })"
    );
    assert_eq!(calls[4], "character info");
}

/// The client's generators draw from the thread's one CRT state (D1421):
/// the start-up's `srand` before a server runs, and in single player the
/// server's after its start. A new receiver's objects do too, the one of a
/// remote server among them.
#[test]
fn every_generator_draws_from_the_threads_state() {
    use neuron_core::rng::CrtRand;
    let calls = Calls::default();
    let mut start = starter(&calls);
    run_with(plain_ui(), "wait 1000\n", &calls, &mut start, |_, cx| {
        cx.core.set_thread_rand(CrtRand::with_seed(5));
        let mut expected = CrtRand::with_seed(5);
        let shared = cx.core.panel_inputs.borrow().rand.clone();
        let mut map = CrtRand::default();
        map.link(&shared);
        let mut remote = cx.core.new_receiver();
        let session = cx.core.session.as_deref_mut().expect("the server");
        let objects = &mut cx.core.link.as_mut().expect("a link").receiver.objects;
        let drawn = [
            session.world().rng().rand(),
            cx.core.location_parts.rand.rand(),
            objects.rand.rand(),
            map.rand(),
            remote.objects.rand.rand(),
            session.world().rng().rand(),
        ];
        assert_eq!(drawn, std::array::from_fn(|_| expected.rand()));
    });
}

/// The single-player login asks the server for the applied
/// `DIFFICULTY_SCALE` (`LoginToServer`'s `GetPerfOptionSlot(6)`): a new
/// install's seed sets it to `optlist.ini`'s row default 2 times 0.5 (the
/// difficulty row's own path, not the others' 0.01), 1 ("Normal"); the
/// options screen's rows give 0, 0.5, 1 and 1.5. The server scales its
/// damage to the player's ship by it.
#[test]
fn the_login_asks_for_the_applied_difficulty_scale() {
    let calls = Calls::default();
    let mut start = starter(&calls);
    run_with_prefs(
        plain_ui(),
        "wait 1000\n",
        &calls,
        &mut start,
        |perf| {
            let index =
                crate::perf_options::PerfOptions::find(b"DIFFICULTY_SCALE").expect("the option");
            perf.options[index].value = 0.5;
            perf.apply_changed();
        },
        |_, _| {},
    );
    let calls = calls.borrow();
    assert_eq!(
        calls[3],
        "ReqDifficultyScale(ReqDifficultyScale { value: 0.5 })"
    );
}

#[test]
fn a_server_that_does_not_start_ends_the_client() {
    let calls = Calls::default();
    let mut start = |_: &LocalServerRequest| None;
    run_with(
        plain_ui(),
        "wait 1000\n",
        &calls,
        &mut start,
        |states, cx| {
            assert!(cx.core.session.is_none());
            frames(states, cx, 1);
            assert!(
                screens(cx)
                    .iter()
                    .any(|l| l.contains(r#""kind":"menu","id":13"#))
            );
            // The state's poll asks for client state 1.
            frames(states, cx, 1);
            assert!(cx.core.quit_posted);
        },
    );
}

/// A login the server answers with status 6 (single player's restart save
/// that cannot be made) shows `LoginToServer`'s box 0x739: the next frame
/// opens it, and while it is up the frames are the modal loop's (the
/// server pumped without elapsing, no state update: the menu's page 13 is
/// not built); once it is dismissed the connection is shut down and the
/// menu goes on to state 0xd, which quits.
#[test]
fn a_failed_login_shows_its_box_then_ends_the_client() {
    let calls = Calls::default();
    let mut start = starter_with(&calls, 6);
    let mut ui = plain_ui();
    crate::neuronet::register(&mut ui.factory);
    run_with(ui, "wait 1000\n", &calls, &mut start, |states, cx| {
        assert_eq!(
            cx.core.pending_error,
            Some(PendingError {
                ids: 0x739,
                text: None,
                opened: false,
                lost: false,
            })
        );
        assert!(cx.core.link.is_some(), "not shut down before the box");
        let menu_13 = |cx: &Cx<'_>| {
            screens(cx)
                .iter()
                .any(|l| l.contains(r#""kind":"menu","id":13"#))
        };
        let before = calls.borrow().len();
        frames(states, cx, 3);
        let ui = cx.interface.ui().expect("the interface");
        let error = crate::neuronet::error::find(ui).expect("the box is up");
        assert!(cx.core.link.is_some());
        assert!(!menu_13(cx), "no state update under the box");
        assert!(
            !calls.borrow()[before..].iter().any(|c| c == "elapse"),
            "the modal frames never elapse the server"
        );
        let ui = cx.interface.ui().expect("the interface");
        assert!(crate::neuronet::error::click_okay(ui, error));
        frames(states, cx, 2);
        assert_eq!(cx.core.pending_error, None);
        assert!(cx.core.link.is_none(), "shut down after the box");
        assert!(menu_13(cx));
        frames(states, cx, 1);
        assert!(cx.core.quit_posted);
    });
}

/// A delete the multiplayer server does not carry out: the character page
/// shows the box 0x73b, asks for the list once it is gone, shows 0x73c when
/// that fails too and goes to the server page after that box. While a box
/// is up the frames are the modal loop's: no state update, no oracle tick.
#[test]
fn a_failed_delete_goes_on_only_after_each_box() {
    let calls = Calls::default();
    let mut start = starter(&calls);
    let mut ui = plain_ui();
    crate::neuronet::register(&mut ui.factory);
    run_with(ui, "wait 1000\n", &calls, &mut start, |states, cx| {
        frames(states, cx, 2);
        cx.core.link = None;
        let page = char_select::make_page(cx.interface.ui().expect("the interface"));
        let serve = |cx: &mut Cx<'_>, answer| {
            cx.core.character_answer = answer;
            let ui = cx.interface.ui().expect("the interface");
            cx.core.serve_characters(ui, page);
            let result = ui.widget::<PageCharacterSelect>(page).unwrap().result;
            (result, crate::neuronet::error::modal_up(ui))
        };
        let dismiss = |cx: &mut Cx<'_>| {
            assert!(cx.modal_frame(1.0 / 30.0), "the box holds the frame");
            let ui = cx.interface.ui().expect("the interface");
            let error = crate::neuronet::error::find(ui).expect("the box");
            assert!(crate::neuronet::error::click_okay(ui, error));
            assert!(!cx.modal_frame(1.0 / 30.0), "the frames go on");
        };

        let answer = Some((WaitKind::Delete, 0));
        assert_eq!(serve(cx, answer), (0, true), "0x73b");
        assert_eq!(cx.core.delete_failed, Some(DeleteFailed::Shown));
        let before = cx.core.oracle.as_ref().map(|o| o.script.frame());
        frames(states, cx, 3);
        assert_eq!(before, cx.core.oracle.as_ref().map(|o| o.script.frame()));
        dismiss(cx);
        assert_eq!(serve(cx, None), (0, false));
        assert_eq!(cx.core.delete_failed, Some(DeleteFailed::Listing));
        let answer = Some((WaitKind::Characters, 0));
        assert_eq!(serve(cx, answer), (0, true), "0x73c");
        dismiss(cx);
        assert_eq!(serve(cx, None), (5, false), "the server page");
        assert_eq!(cx.core.delete_failed, None);

        // The list comes after all, or the connection is gone: no second box.
        for (result, page_result) in [(1, 0), (2, 5)] {
            let ui = cx.interface.ui().expect("the interface");
            ui.widget_mut::<PageCharacterSelect>(page).unwrap().result = 0;
            cx.core.delete_failed = Some(DeleteFailed::Listing);
            let answer = Some((WaitKind::Characters, result));
            assert_eq!(serve(cx, answer), (page_result, false));
            assert_eq!(cx.core.delete_failed, None);
        }

        // The creation page's box for a taken name holds the frames too.
        let ui = cx.interface.ui().expect("the interface");
        let page = char_create::make_page(ui);
        ui.with_widget(page, (), |w, ui| {
            let p = w.as_any_mut().downcast_mut::<PageCharacterCreate>();
            p.unwrap().created(ui, 4);
        });
        dismiss(cx);
    });
}

/// The interface's update hands the engine's game options to the services
/// the windows ask (`GetGameOption`, D1116 removed): a plain interface
/// answers the startup defaults.
#[test]
fn the_interface_update_hands_the_game_options_to_the_services() {
    let calls = Calls::default();
    let mut start = |_: &LocalServerRequest| None;
    run_with(
        plain_ui(),
        "wait 1000\n",
        &calls,
        &mut start,
        |states, cx| {
            assert!(cx.core.services.borrow().game_options.is_none());
            frames(states, cx, 1);
            assert_eq!(
                cx.core.services.borrow().game_options,
                Some(neuron_client::engine::options::GameOptions::default())
            );
        },
    );
}

#[test]
fn the_menu_reaches_state_one_builds_the_column_and_the_oracle_sees_it() {
    let calls = Calls::default();
    let mut start = starter(&calls);
    let script = "waitscreen menu 1 900\ntree main\n";
    run_with(plain_ui(), script, &calls, &mut start, |states, cx| {
        assert!(!cx.core.single_precision());
        frames(states, cx, 1);
        assert!(cx.core.single_precision(), "frame 1 is at 24 bits");
        assert_eq!(
            screens(cx)[1],
            r#"{"frame":1,"rec":"screen","kind":"menu","id":1}"#
        );
        let column = cx.core.menu_column.expect("the column");
        assert_eq!(cx.interface.children(column).len(), 11);
        // The entering frame ends before the first settled frame's step
        // (`MenuStateDriverUpdate`'s early return) and draws nothing.
        assert!(cx.core.loading_screen.progress_bar.is_none());
        assert!(cx.core.skip_frame_draw);
        // Frame 2: the wait matches and the tree is dumped through
        // `oracle::ClientHost`, with the column in it; the frame settles.
        frames(states, cx, 1);
        assert!(cx.core.single_precision());
        assert!(cx.core.loading_screen.progress_bar.is_some());
        assert!(!cx.core.skip_frame_draw);
        let tree = cx.core.oracle.as_ref().unwrap().script.tree().to_vec();
        assert!(tree[0].starts_with(
            r#"{"frame":2,"rec":"dump","dump":1,"label":"main","client":6,"menu":1,"#
        ));
        assert!(tree.iter().any(|l| l.contains(r#""name":"Version""#)));
        frames(states, cx, 1);
        assert!(!cx.core.single_precision(), "frame 3 is at 53 bits");
        // The server ran in each frame after the client's delivery.
        assert_eq!(calls.borrow().iter().filter(|c| *c == "elapse").count(), 3);
    });
}

#[test]
fn load_game_leads_to_menu_screens_three_two_and_eighteen() {
    let calls = Calls::default();
    let mut start = starter(&calls);
    run_with(
        plain_ui(),
        "wait 1000\n",
        &calls,
        &mut start,
        |states, cx| {
            frames(states, cx, 1);
            let column = cx.core.menu_column.unwrap();
            // What the column's slide-out hands the menu after a click on Load
            // Game (tests/client_context_data.rs clicks it on the data).
            cx.interface
                .widget_mut::<TypeSelect>(column)
                .unwrap()
                .next_state = 3;
            frames(states, cx, 2);
            let menus: Vec<String> = screens(cx)
                .into_iter()
                .filter(|l| l.contains("menu"))
                .collect();
            // The page file does not load without data: back to the column.
            assert_eq!(
                menus,
                [
                    r#"{"frame":1,"rec":"screen","kind":"menu","id":1}"#,
                    r#"{"frame":3,"rec":"screen","kind":"menu","id":3}"#,
                    r#"{"frame":3,"rec":"screen","kind":"menu","id":2}"#,
                    r#"{"frame":3,"rec":"screen","kind":"menu","id":18}"#,
                    r#"{"frame":3,"rec":"screen","kind":"menu","id":1}"#,
                ]
            );
        },
    );
}

#[test]
fn the_scripts_end_quits_through_state_one() {
    let calls = Calls::default();
    let mut start = starter(&calls);
    run_with(plain_ui(), "quit\n", &calls, &mut start, |states, cx| {
        frames(states, cx, 1);
        assert!(cx.core.quit_posted);
        assert_eq!(states.current(), None);
        assert_eq!(
            screens(cx).last().map(String::as_str),
            Some(r#"{"frame":1,"rec":"screen","kind":"client","id":1}"#)
        );
        cx.core.shutdown_server_connection();
        assert!(cx.core.session.is_none());
        assert_eq!(
            cx.core.iclient_lines().last().map(String::as_str),
            Some(r#"{"frame":1,"seq":5,"slot":15,"m":"Shutdown","a":{}}"#)
        );
    });
}

/// PT298: the number of the weapon group in use outlives the connection,
/// as `G_WeaponGroups` does, so it is the same after a load.
#[test]
fn the_weapon_group_in_use_is_kept_over_a_load() {
    let calls = Calls::default();
    let mut start = starter(&calls);
    run_with(plain_ui(), "quit\n", &calls, &mut start, |_, cx| {
        assert!(cx.core.connect_to_server());
        let groups = &mut cx.core.link.as_mut().unwrap().receiver.player.weapon_groups;
        assert_eq!(groups.current, 0);
        groups.current = 3;
        assert!(cx.core.connect_to_server());
        let groups = &cx.core.link.as_ref().unwrap().receiver.player.weapon_groups;
        assert_eq!(groups.current, 3);
        assert!(groups.groups.is_empty(), "the server fills them anew");
    });
}

#[test]
fn a_launched_controller_has_the_player_camera_and_the_system() {
    let launched = |preference, flags| {
        let app = launched_app(Surface::new(1024, 768), 7, preference, flags);
        assert!(app.cameras.active().is_some());
        assert_eq!(app.system, 7);
        app.cameras.player_preference
    };
    // The cockpit's camera by the last choice or by the save's flag.
    assert_eq!(launched(1, 3), 1);
    assert_eq!(launched(0, 3), 0);
    assert_eq!(launched(1, 3 | 8), 0);
}

#[test]
fn the_flight_frame_reads_the_interface_and_the_frame_time() {
    let calls = Calls::default();
    let mut start = starter(&calls);
    run_with(plain_ui(), "quit\n", &calls, &mut start, |_, cx| {
        cx.core.frame_dt = 0.25;
        cx.core.mouse_buttons = 1;
        cx.interface.cursor = (12, 34);
        let frame = flight_frame(Some(&mut cx.interface), &cx.core);
        assert_eq!(frame.cursor, (12, 34));
        assert_eq!(frame.mouse_buttons, 1);
        assert_eq!(frame.surface, (1024, 768));
        assert!(!frame.win3d_hover);
        assert!(frame.frame_time == 0.25);
        assert!(!frame.turret_view && !frame.rear_view && !frame.letterbox);
        assert!(!frame.main_button_panel);
        cx.core.clock.push_pause();
        let paused = flight_frame(Some(&mut cx.interface), &cx.core);
        assert!(paused.frame_time == 0.0);
        assert_eq!(flight_frame(None, &cx.core).surface, (0, 0));
    });
}

#[test]
fn space_without_a_controller_leaves_at_once() {
    let calls = Calls::default();
    let mut start = starter(&calls);
    run_with(plain_ui(), "quit\n", &calls, &mut start, |_, cx| {
        let mut space = SpaceEnvironment::default();
        assert_eq!(space.update(cx, 0.1), 6);
        assert!(cx.core.link.is_some());
        // The state is entered all the same, for the frame that leaves it.
        assert!(space.init(cx, 0));
        assert!(space.app.is_none());
        assert!(cx.core.quit_requested);
    });
}

/// `USER_EXIT_GAME`, which the pause menu's and the save window's "yes" post,
/// leads to the main menu in the game itself, which runs without a script.
#[test]
fn the_exit_command_leads_to_the_menu_without_a_script() {
    let calls = Calls::default();
    let mut start = starter(&calls);
    run_with(plain_ui(), "quit\n", &calls, &mut start, |states, cx| {
        cx.core.oracle = None;
        let mut frame = FrameState::default();
        let starts = || calls.borrow().iter().filter(|c| *c == "start").count();
        tick_client_frame(&mut frame, states, cx, 0.02);
        assert_eq!(starts(), 1, "the menu's server");
        cx.interface.post_command(crate::hud_events::USER_EXIT_GAME);
        tick_client_frame(&mut frame, states, cx, 0.02);
        assert_eq!(starts(), 2, "the menu entered again");
        tick_client_frame(&mut frame, states, cx, 0.02);
        assert_eq!(starts(), 2, "once");
        assert!(!cx.core.quit_posted);
    });
}

#[test]
fn the_inverse_mouse_option_defaults_to_off() {
    assert_eq!(plain_ui().game_option(OPT_INVERSE_MOUSE), 0);
}

#[test]
fn the_space_entry_makes_the_neuronet_bar_before_the_servers_part() {
    let calls = Calls::default();
    let mut start = starter(&calls);
    let mut ui = plain_ui();
    crate::neuronet::register(&mut ui.factory);
    run_with(ui, "quit\n", &calls, &mut start, |_, cx| {
        let mut space = SpaceEnvironment::default();
        assert!(!cx.core.loading_screen.started);
        // No answer to the ship request: the entry ends after the bar, with
        // the state entered (`space_state.cpp:910`).
        assert!(space.init(cx, 0));
        // `InitSpaceState`'s `LoadingScreenStart`: started, its frame
        // drawn (none presented without an engine).
        assert!(cx.core.loading_screen.started);
        assert!(cx.core.loading_screen.clear);
        assert_eq!(cx.core.loading_screen.presented, 0);
        let bar = cx.core.nn_main_button.expect("the NeuroNet bar");
        assert_eq!(cx.interface.node(bar).unwrap().name(), b"NN_MainButton");
        assert!(space.hud.is_none(), "no HUD without a launch");
        assert!(cx.core.nn_arrival_text.is_none());
    });
}

#[test]
fn the_cockpit_option_is_minus_one_until_applied() {
    let calls = Calls::default();
    let mut start = starter(&calls);
    run_with(plain_ui(), "quit\n", &calls, &mut start, |_, cx| {
        assert!(super::cockpit_option(&cx.core.preferences.perf) == -1.0);
        let perf = &mut cx.core.preferences.perf;
        let index = crate::perf_options::PerfOptions::find(b"cockpit").expect("cockpit");
        perf.options[index].value = 1.0;
        perf.apply_changed();
        assert!(super::cockpit_option(&cx.core.preferences.perf) == 1.0);
    });
}

#[test]
fn the_ship_cameras_are_empty_without_the_worlds_data() {
    let calls = Calls::default();
    let mut start = starter(&calls);
    run_with(plain_ui(), "quit\n", &calls, &mut start, |_, cx| {
        // The test server's world has no data root.
        assert!(cx.core.session.is_some());
        assert_eq!(
            cx.core.ship_cameras(),
            crate::space_camera_third::ShipCameraTable::default()
        );
    });
}

/// The Load Game page's calls reach the client in the interface update,
/// before the local server's tick: Delete Game's request (decision O70) is
/// served at the page's window boundary, sending the delete, and the page
/// takes the list the answer brought (D1103); the load's started loading
/// screen becomes `G_LoadingScreenStarted` after the update (D1105).
#[test]
fn the_load_game_pages_delete_and_loading_screen_reach_the_client_in_the_interface_update() {
    use crate::intro::char_select_single::{PageCharacterSelectSingle, RosterRow, make_page};
    let calls = Calls::default();
    let mut start = starter(&calls);
    run_with(
        plain_ui(),
        "wait 1000\n",
        &calls,
        &mut start,
        |states, cx| {
            let page = make_page(&mut cx.interface);
            cx.core.load_game_page = Some(page);
            {
                let p = cx
                    .interface
                    .widget_mut::<PageCharacterSelectSingle>(page)
                    .unwrap();
                p.roster.rows = vec![RosterRow {
                    data: 1,
                    ..RosterRow::default()
                }];
                p.delete_victim = Some(b"Save01.fl".to_vec());
                p.loading_screen_started = true;
            }
            cx.interface
                .ui()
                .expect("the interface")
                .request(crate::client::ClientRequest::FinishDelete { page });
            assert!(!cx.core.loading_screen.started);
            calls.borrow_mut().clear();
            frames(states, cx, 1);
            let calls = calls.borrow().clone();
            let destroy = calls.iter().position(|c| c == "destroy Save01.fl");
            let elapse = calls.iter().position(|c| c == "elapse");
            assert!(destroy.is_some(), "{calls:?}");
            assert!(destroy < elapse, "{calls:?}");
            let p = cx
                .interface
                .widget::<PageCharacterSelectSingle>(page)
                .unwrap();
            assert!(p.delete_victim.is_none());
            assert!(p.roster.rows.is_empty(), "the answer's list");
            assert_eq!(p.result, 0, "a delete that answered 1");
            assert!(!p.loading_screen_started);
            assert!(cx.core.loading_screen.started);
        },
    );
}

#[test]
fn the_unported_counts_are_listed_by_kind_and_name() {
    let calls: Calls = Rc::default();
    let mut start = starter(&calls);
    run_with(plain_ui(), "", &calls, &mut start, |_, cx| {
        assert!(cx.core.unported_lines().is_empty());
        cx.core
            .unported_kept
            .0
            .insert("FLPACKET_SERVER_SETNUMKILLS", 2);
        cx.core.unported_kept.1.insert("SendServerDamageObject", 6);
        cx.core.unported_kept.1.insert("PlayOrRewindUiSoundSlot", 1);
        assert_eq!(
            cx.core.unported_lines(),
            [
                r#"{"rec":"unported","kind":"message","name":"FLPACKET_SERVER_SETNUMKILLS","count":2}"#,
                r#"{"rec":"unported","kind":"effect","name":"PlayOrRewindUiSoundSlot","count":1}"#,
                r#"{"rec":"unported","kind":"effect","name":"SendServerDamageObject","count":6}"#,
            ]
        );
    });
}

/// The intro scene's frame time (`menu_enter_state.cpp`'s cap): above 0.2
/// it is 0.2 (the `float` 0.2 included, which is above the `double`), at
/// or below it the frame's own, an unordered time kept.
#[test]
fn the_intro_scene_caps_its_frame_time_at_a_fifth_of_a_second() {
    assert_eq!(intro_scene_dt(0.5), 0.2);
    assert_eq!(intro_scene_dt(0.2), 0.2);
    assert_eq!(intro_scene_dt(0.199_999_99), f64::from(0.199_999_99f32));
    assert_eq!(intro_scene_dt(1.0 / 30.0), f64::from(1.0f32 / 30.0));
    assert!(intro_scene_dt(f32::NAN).is_nan());
}

/// A plain interface that records the intro's logo and sound calls.
struct Recording {
    ui: Ui,
    calls: Calls,
}

impl Interface for Recording {
    fn ui(&mut self) -> Option<&mut Ui> {
        Some(&mut self.ui)
    }
    fn set_client_audio_mode(&mut self, mode: i32) {
        self.calls.borrow_mut().push(format!("mode {mode}"));
    }
    fn tick_sound_mixer(
        &mut self,
        dt: f32,
        camera: Option<&neuron_client::audio::client::ListenerPose>,
    ) -> bool {
        match camera {
            None => self.calls.borrow_mut().push(format!("tick {dt}")),
            Some(c) => self
                .calls
                .borrow_mut()
                .push(format!("tick {dt} camera {:?}", c.position)),
        }
        true
    }
    fn tick_material_animations(&mut self, dt: f32) {
        self.calls.borrow_mut().push(format!("materials {dt}"));
    }
    fn load_logo(&mut self, dir: &[u8], name: &[u8]) -> bool {
        self.calls.borrow_mut().push(format!(
            "load {:?} {:?}",
            String::from_utf8_lossy(dir),
            String::from_utf8_lossy(name)
        ));
        false
    }
    fn draw_logo(&mut self) {
        self.calls.borrow_mut().push("draw".into());
    }
    fn release_logo(&mut self) {
        self.calls.borrow_mut().push("release".into());
    }
}

/// `IntroFocus::Init` loads the logo of the intro configuration (CI's:
/// empty directory and name) before it enters the intro base, which sets
/// the audio mode to 3 (`client_state.cpp:185`, `:209`); each menu frame
/// sets the mode and ticks the sound mixer with the uncapped frame time
/// after the driver and before the entered frame's early return
/// (`menu_enter_state.cpp:864-865`), and draws the logo and ticks the
/// material animations only in a frame it draws (`:928`, `:909`);
/// `Destroy` releases it (`:243`).
#[test]
fn the_intro_sets_the_audio_mode_ticks_the_mixer_and_draws_the_logo_in_order() {
    let calls = Calls::default();
    let log = Calls::default();
    let mut start = starter(&calls);
    let mut t = 0.0;
    let mut cx = ClientContext::new(
        Recording {
            ui: plain_ui(),
            calls: Rc::clone(&log),
        },
        ClientTiming::new(ManualClock::new(Some(1000))),
        Some(oracle("waitscreen menu 1 900\nwait 1000\n")),
        &mut start,
        request(),
        Box::new(move || {
            t += 0.001;
            t
        }),
    );
    let mut states = client_states();
    states.enter(&mut cx, 6);
    assert_eq!(*log.borrow(), [r#"load "" """#, "mode 3"]);
    log.borrow_mut().clear();

    let mut frame = FrameState::default();
    let dt = crate::oracle::script::FRAME_SECONDS;
    let tick = format!("tick {}", dt as f32);
    // Frame 1 enters the column: no draw.
    tick_client_frame(&mut frame, &mut states, &mut cx, dt);
    assert!(cx.core.skip_frame_draw);
    assert_eq!(*log.borrow(), ["mode 3", tick.as_str()]);
    assert!(std::mem::take(&mut cx.core.sounds_ticked));
    log.borrow_mut().clear();
    // Frame 2 settles and is drawn.
    cx.core.skip_frame_draw = false;
    tick_client_frame(&mut frame, &mut states, &mut cx, dt);
    assert!(!cx.core.skip_frame_draw);
    // The scene's tick ends with `TickMaterialAnimationPlayback` and the
    // uncapped time (`menu_enter_state.cpp:909`).
    let materials = format!("materials {}", dt as f32);
    assert_eq!(
        *log.borrow(),
        ["mode 3", tick.as_str(), "draw", materials.as_str()]
    );
    assert!(cx.core.sounds_ticked);
    log.borrow_mut().clear();

    let mut focus = IntroFocus::default();
    Environment::destroy(&mut focus, &mut cx);
    assert_eq!(*log.borrow(), ["release"]);
}

/// The base ticks the sound mixer with its own frame's time
/// (`UpdateGameflowBaseFrame`'s `Dt`, `gameflow.cpp:373`), which is 0 in the
/// frames a loaded room holds: the time of the load passes for no fade.
#[test]
fn a_held_base_frame_passes_no_time_for_the_sounds() {
    let log = Calls::default();
    let calls = Calls::default();
    let mut start = starter(&calls);
    let mut cx = ClientContext::new(
        Recording {
            ui: plain_ui(),
            calls: Rc::clone(&log),
        },
        ClientTiming::new(ManualClock::new(Some(1000))),
        None,
        &mut start,
        request(),
        Box::new(|| 0.0),
    );
    cx.core.frame_dt = 0.25;
    let mut base = Gameflow::default();
    base.state.base_entered = true;
    for (time, tick) in [(0.0, "tick 0"), (0.25, "tick 0.25")] {
        base.state.frame_time = time;
        log.borrow_mut().clear();
        let _ = Environment::update(&mut base, &mut cx, 0.25);
        assert!(log.borrow().iter().any(|c| c == tick), "{:?}", log.borrow());
    }
}

/// The script's quit (state 1) destroys the current state in the frame;
/// the exit's teardown (`ClientAtExitTeardown`) then has none to destroy,
/// shuts the server down, runs the space state's `Shutdown` (its `Destroy`,
/// which stops every sound) and stops every sound (`main.cpp:474`), which
/// `audio.jsonl` logs at the quit's frame.
#[test]
fn the_exit_after_the_quit_stops_every_sound_at_the_quit_frame() {
    let calls = Calls::default();
    let mut start = starter(&calls);
    run_with(plain_ui(), "quit\n", &calls, &mut start, |states, cx| {
        let mut n = 0;
        while !cx.core.quit_posted {
            frames(states, cx, 1);
            n += 1;
            assert!(n < 100, "the script quits");
        }
        assert_eq!(states.current(), None);
        let quit = cx.core.frame;
        let run = cx.core.oracle.as_ref().unwrap();
        assert!(
            run.script
                .session()
                .iter()
                .any(|l| l.starts_with(&format!(r#"{{"frame":{quit},"rec":"quit""#))),
            "{:#?}",
            run.script.session()
        );
        let before = run.audio.lines.len();
        client_at_exit_teardown(states, cx);
        assert!(cx.core.link.is_none());
        assert_eq!(states.current(), None);
        let run = cx.core.oracle.as_ref().unwrap();
        // The space state's `Shutdown` (its `Destroy`, current or not),
        // then `main.cpp:474`'s.
        let stop = |seq: usize| {
            format!(
                r#"{{"frame":{quit},"rec":"snd","seq":{seq},"m":"StopAllClientSoundsExceptArch","a":[0],"r":null}}"#
            )
        };
        assert_eq!(
            run.audio.lines[before..],
            [stop(before + 1), stop(before + 2)]
        );
    });
}

/// The Gf script manager's `USER_CANCEL` (`FGfScriptManager::RegisterEvents`
/// at `IntroFocus::Init`, `OnEvent`): the intro entry registers it; an
/// oracle command reaching it with a letterboxed sequence marks the ones
/// that play and may be skipped and hurries the arrival caption; the intro
/// base's leave unregisters it. (Without a letterboxed sequence it falls
/// through: `hud_events`' tests.)
#[test]
fn the_intro_base_registers_the_script_manager_for_the_cancel() {
    use crate::hud_events::{EVENT_CANCEL, Handler};
    let calls = Calls::default();
    let mut start = starter(&calls);
    let mut ui = plain_ui();
    crate::neuronet::arrival_text::register(&mut ui.factory);
    let script = "command USER_CANCEL\nwait 1000\n";
    run_with(ui, script, &calls, &mut start, |states, cx| {
        let registered = |cx: &Cx<'_>| {
            cx.core
                .events
                .borrow()
                .handlers(EVENT_CANCEL, 0)
                .contains(&Handler::GfScriptManager)
        };
        assert!(registered(cx), "IntroFocus::Init's RegisterEvents");
        // A letterboxed sequence that plays, one that does not, and one
        // without the letterbox.
        let parts = &mut cx.core.location_parts.sequences;
        let (playing, held, quiet) = (
            parts.create_sequence(None, false),
            parts.create_sequence(None, false),
            parts.create_sequence(None, false),
        );
        parts.sequence_mut(playing).expect("made").playing = true;
        let q = parts.sequence_mut(quiet).expect("made");
        q.letterbox = false;
        q.playing = true;
        let ui = cx.interface.ui().expect("the interface");
        let caption = crate::neuronet::arrival_text::ensure(ui, &mut cx.core.nn_arrival_text)
            .expect("the caption");
        frames(states, cx, 1);
        let session = cx
            .core
            .oracle
            .as_ref()
            .expect("run")
            .script
            .session()
            .to_vec();
        assert!(
            session
                .iter()
                .any(|l| l.contains("USER_CANCEL") && l.contains("down=1")),
            "{session:#?}"
        );
        let parts = &cx.core.location_parts.sequences;
        assert!(parts.sequence(playing).expect("kept").skip);
        assert!(!parts.sequence(held).expect("kept").skip);
        assert!(!parts.sequence(quiet).expect("kept").skip);
        let ui = cx.interface.ui().expect("the interface");
        // `NnArrivalTextHurry` cut the delay of 4 to 1; the frame's
        // interface update then counted one frame off it.
        let delay = ui
            .widget::<crate::neuronet::arrival_text::NnArrivalText>(caption)
            .expect("live")
            .delay;
        assert!(delay > 0.9 && delay < 1.0, "{delay}");
        assert!(!cx.core.events.borrow().gf_script.skip, "taken");
        // LeaveIntroBase's Shutdown.
        IntroFocus::default().leave_intro_base(cx);
        assert!(!registered(cx));
    });
}

/// The navigation bar's `HudPostCommand(0x6b)` (the desk tab with the
/// dealer and the inventory shown) is posted through the interface
/// (`Ui::post_command`) and reaches the HUD's registry when the base's
/// step returns: the base host's requests are served through
/// `RequestParts::serve`, which dispatches a posted command.
#[test]
fn the_base_bars_posted_command_reaches_the_huds_registry() {
    let calls = Calls::default();
    let mut start = starter(&calls);
    run_with(
        plain_ui(),
        "wait 1000\n",
        &calls,
        &mut start,
        |_states, cx| {
            let ui = cx.interface.ui().expect("the interface");
            let node = ui.alloc(None);
            cx.core.events.borrow_mut().register(node, 0x6b);
            cx.core.events.borrow_mut().record.down = false;
            let mut calls = crate::base::nav_bar::tests_support::DefaultCalls;
            crate::base::nav_bar::NavBarCalls::hud_post_command(&mut calls, ui, 0x6b);
            assert_eq!(ui.pending_requests(), 1, "queued until the step returns");
            cx.core.serve_step_requests(ui);
            assert_eq!(ui.pending_requests(), 0);
            assert!(
                cx.core.events.borrow().record.down,
                "HudPostCommand's record: the command was dispatched"
            );
        },
    );
}

/// `MissionBriefing::Update`'s first frame: no route to brief without a
/// waypoint, or with the first path's text mad-lib 1 or 2; a route whose
/// text names its mission is briefed.
#[test]
fn the_briefing_is_skipped_without_a_route_to_brief() {
    use crate::best_path::{BestPath, BestPathWaypoint, BestPaths};
    let mut paths = BestPaths::default();
    assert!(super::mission_briefing_skipped(&paths), "no best path");
    let mut path = BestPath::default();
    paths.paths.insert(1, path.clone());
    assert!(super::mission_briefing_skipped(&paths), "no waypoint");
    path.waypoints.push(BestPathWaypoint::default());
    for (mad_lib, skipped) in [(0, false), (1, true), (2, true), (0x1234, false)] {
        path.text.mad_lib_id = mad_lib;
        paths.paths.insert(1, path.clone());
        assert_eq!(
            super::mission_briefing_skipped(&paths),
            skipped,
            "mad-lib {mad_lib}"
        );
    }
}

/// A route's briefing: the first frame shows the boot's parent window
/// with the nav map in its briefing mode inside and makes the gameflow's
/// last base the player's again; the state stays until the map asks to
/// continue, then hides the window, clears the base and leaves for space.
#[test]
fn a_routes_briefing_waits_for_its_continue() {
    use crate::best_path::{BestPath, BestPathWaypoint};
    use crate::client_state::Environment;
    let calls = Calls::default();
    let mut start = starter(&calls);
    run_with(plain_ui(), "wait 1000\n", &calls, &mut start, |_, cx| {
        let parent = crate::boot_interface::create_briefing_parent(cx.interface.ui().unwrap())
            .expect("the parent window");
        let link = cx.core.link.as_mut().unwrap();
        let mut path = BestPath::default();
        path.waypoints.push(BestPathWaypoint::default());
        link.receiver.player.best_paths.paths.insert(1, path);
        link.receiver.login.selected = Some(Default::default());
        cx.core.gameflow_location_base = 7;
        let base = |cx: &mut Cx<'_>| {
            cx.core
                .link
                .as_ref()
                .and_then(|l| l.receiver.login.selected.as_ref())
                .map(|r| r.base_id)
        };
        let mut briefing = MissionBriefing::default();
        assert!(Environment::init(&mut briefing, cx, 0));
        assert_eq!(Environment::update(&mut briefing, cx, 0.03), 0);
        let ui = cx.interface.ui().unwrap();
        assert_eq!(ui.node(parent).unwrap().flags & 3, 3, "shown");
        let map = ui.children(parent).first().copied().expect("the nav map");
        let w = ui
            .widget::<crate::neuronet::navmap::NeuroNetNavMap>(map)
            .expect("the nav map");
        assert!(w.input.briefing);
        assert_eq!(base(cx), Some(7));
        assert_eq!(Environment::update(&mut briefing, cx, 0.03), 0, "waits");
        cx.core.services.borrow_mut().mission_briefing_continue = true;
        assert_eq!(Environment::update(&mut briefing, cx, 0.03), 2);
        assert_eq!(
            cx.interface.ui().unwrap().node(parent).unwrap().flags & 3,
            0
        );
        assert_eq!(base(cx), Some(0));
        assert!(!cx.core.services.borrow().mission_briefing_continue);
        assert_eq!(Environment::update(&mut briefing, cx, 0.03), 0, "idle");
    });
}

/// PT59: leaving space (`DestroySpaceState`'s `StarSysLeave(nullptr)`)
/// clears the client's objects, so the next launch's player ship, under the
/// same id, is the only record of it.
#[test]
fn leaving_space_clears_the_client_objects() {
    use crate::client_state::Environment;
    use crate::objects::{ClientObject, ClientObjectKind};
    let calls = Calls::default();
    let mut start = {
        let calls = Rc::clone(&calls);
        move |_: &LocalServerRequest| {
            let (client, end) = loopback();
            let server = Server {
                world: World::new(Arc::new(GameData::default()), WorldConfig::default()),
                end,
                calls: Rc::clone(&calls),
                mission: Calls::default(),
                login_status: 3,
            };
            Some((Box::new(server) as Box<dyn Session>, client))
        }
    };
    run_with(plain_ui(), "wait 1000\n", &calls, &mut start, |_, cx| {
        let link = cx.core.link.as_mut().unwrap();
        link.receiver.player.character_id = 11;
        for (id, kind) in [(11, ClientObjectKind::Ship), (40, ClientObjectKind::Solar)] {
            link.receiver.objects.register(
                ClientObject {
                    id,
                    kind,
                    archetype: 0,
                    handle: None,
                    remote_physics: false,
                },
                &(),
            );
        }
        assert_eq!(link.receiver.objects.len(), 2);
        let mut space = SpaceEnvironment::default();
        Environment::destroy(&mut space, cx);
        let link = cx.core.link.as_ref().unwrap();
        assert_eq!(link.receiver.objects.len(), 0, "the player's ship too");
    });
}

/// PT19: the briefing's base is the player's (`SetPlayerBase`), so the
/// player's system (`GetPlayerStarSystemIdbaseline`), whose space music
/// the briefing's first frame starts, is that base's system; with the
/// base cleared at the continue it is the character's again.
#[test]
fn the_briefings_base_gives_the_player_its_system() {
    use crate::best_path::{BestPath, BestPathWaypoint};
    use crate::client_state::Environment;
    let calls = Calls::default();
    let mut start = {
        let calls = Rc::clone(&calls);
        move |_: &LocalServerRequest| {
            let (client, end) = loopback();
            let mut data = GameData::default();
            data.universe.bases.insert(
                7,
                game_sim::data::universe::Base {
                    nickname_id: 7,
                    system: 9,
                    ..Default::default()
                },
            );
            let server = Server {
                world: World::new(Arc::new(data), WorldConfig::default()),
                end,
                calls: Rc::clone(&calls),
                mission: Calls::default(),
                login_status: 3,
            };
            Some((Box::new(server) as Box<dyn Session>, client))
        }
    };
    run_with(plain_ui(), "wait 1000\n", &calls, &mut start, |_, cx| {
        let _ = crate::boot_interface::create_briefing_parent(cx.interface.ui().unwrap());
        let link = cx.core.link.as_mut().unwrap();
        let mut path = BestPath::default();
        path.waypoints.push(BestPathWaypoint::default());
        link.receiver.player.best_paths.paths.insert(1, path);
        link.receiver.login.selected = Some(Default::default());
        cx.core.gameflow_location_base = 7;
        assert_eq!(cx.core.player_star_system(), 0, "no base, no system");
        let mut briefing = MissionBriefing::default();
        assert!(Environment::init(&mut briefing, cx, 0));
        assert_eq!(Environment::update(&mut briefing, cx, 0.03), 0);
        assert_eq!(
            cx.core.player_star_system(),
            9,
            "the briefing base's system"
        );
        cx.core.services.borrow_mut().mission_briefing_continue = true;
        assert_eq!(Environment::update(&mut briefing, cx, 0.03), 2);
        // `SetPlayerBaseIdbaseline(0)` returns before the system: the
        // base's stays the player's (PT9).
        assert_eq!(cx.core.player_star_system(), 9);
    });
}

/// A NeuroNet window's calls on the client served in the interface's
/// update (decision O70; D2023): a scan notice whose scanner is gone closes
/// in its own update and is deleted before the update returns.
#[test]
fn a_scan_notice_closing_in_its_update_is_deleted_in_the_same_update() {
    let calls = Calls::default();
    let mut start = |_: &LocalServerRequest| None;
    run_with(
        plain_ui(),
        "wait 1000\n",
        &calls,
        &mut start,
        |states, cx| {
            mission_message::register(&mut cx.interface.factory);
            let window =
                mission_message::NeuroNetMissionMessage::scan_notice(FmtStr::new(0x51e), None);
            let id = mission_message::open(&mut cx.interface, window).expect("the notice");
            cx.core.scan_notice = Some(5);
            frames(states, cx, 1);
            assert!(!cx.interface.contains(id), "deleted in the update");
            assert_eq!(mission_message::find(&cx.interface), None);
            assert_eq!(cx.core.scan_notice, None);
            assert_eq!(cx.interface.pending_requests(), 0);
        },
    );
}

/// A pop-up in space that paused the game, closed by its Ok button: the
/// click's requests (the flag down, the answer, the delete) are served at
/// the next drain, which lowers `G_bNnScreenUp`, deletes the window and
/// resumes the server's tick with the cursor flag it saved.
#[test]
fn a_paused_pop_ups_close_lowers_the_flag_resumes_the_tick_and_deletes_it() {
    let calls = Calls::default();
    let mut start = |_: &LocalServerRequest| None;
    run_with(
        plain_ui(),
        "wait 1000\n",
        &calls,
        &mut start,
        |states, cx| {
            mission_message::register(&mut cx.interface.factory);
            cx.interface.cursor_drawn = false;
            cx.core.cursor_drawn = false;
            let window = mission_message::NeuroNetMissionMessage::pop_up(
                FmtStr::default(),
                FmtStr::default(),
                0x8,
                false,
            );
            let id = mission_message::open(&mut cx.interface, window).expect("the pop-up");
            cx.core.nn_screen_up = true;
            let _ = cx.core.clock.set_server_tick_pause(true, true);
            let ok = cx
                .interface
                .widget::<mission_message::NeuroNetMissionMessage>(id)
                .and_then(|w| w.ok_button)
                .expect("Ok");
            assert!(mission_message::click(&mut cx.interface, id, ok));
            assert_eq!(cx.interface.pending_requests(), 4);
            let before = cx.core.oracle.as_ref().unwrap().audio.lines.len();
            frames(states, cx, 1);
            assert!(!cx.interface.contains(id));
            assert!(!cx.core.nn_screen_up);
            assert!(!cx.core.clock.server_tick_paused());
            // The last resume resumes the paused sounds (`audio.jsonl`).
            let run = cx.core.oracle.as_ref().unwrap();
            assert!(
                run.audio.lines[before..]
                    .iter()
                    .any(|l| l.contains(r#""m":"ResumePausedClientSounds","a":[],"r":null"#)),
                "{:#?}",
                &run.audio.lines[before..]
            );
            assert!(cx.core.services.borrow().sound_requests.is_empty());
            // The windows read the resume at once (D1230's fix).
            assert!(!cx.interface.services.skip_local_server_tick());
            assert!(!cx.core.cursor_drawn);
            assert_eq!(cx.interface.pending_requests(), 0);
        },
    );
}

/// PT9/PT45: a frame that skips the server's tick with no pausing window in
/// the tree notes it once (the dump log's error line), until the tick runs
/// again; a paused pop-up in the tree explains the pause.
#[test]
fn a_server_tick_pause_without_a_pausing_window_is_noted_once() {
    let calls = Calls::default();
    let mut start = |_: &LocalServerRequest| None;
    run_with(
        plain_ui(),
        "wait 1000\n",
        &calls,
        &mut start,
        |states, cx| {
            mission_message::register(&mut cx.interface.factory);
            let _ = cx
                .core
                .clock
                .set_server_tick_pause_logged(true, true, "a test");
            assert_eq!(cx.core.clock.server_tick_pause_depth(), 1);
            frames(states, cx, 1);
            assert!(cx.core.unexplained_pause_logged);
            frames(states, cx, 1);
            assert!(cx.core.unexplained_pause_logged);
            let _ = cx
                .core
                .clock
                .set_server_tick_pause_logged(false, true, "a test");
            frames(states, cx, 1);
            assert!(!cx.core.unexplained_pause_logged);
            // A paused pop-up in the tree: the pause is explained.
            let window = mission_message::NeuroNetMissionMessage::pop_up(
                FmtStr::default(),
                FmtStr::default(),
                0x8,
                false,
            );
            let id = mission_message::open(&mut cx.interface, window).expect("the pop-up");
            if let Some(w) = cx
                .interface
                .widget_mut::<mission_message::NeuroNetMissionMessage>(id)
            {
                w.paused_game = true;
            }
            let _ = cx
                .core
                .clock
                .set_server_tick_pause_logged(true, true, "a test");
            frames(states, cx, 1);
            assert!(cx.interface.contains(id));
            assert!(!cx.core.unexplained_pause_logged);
            cx.interface.delete_tree(id);
            let _ = cx
                .core
                .clock
                .set_server_tick_pause_logged(false, true, "a test");
            frames(states, cx, 1);
            // PT68: the forced mission log (a failed mission's) pauses the
            // game under it, which explains the pause too.
            let log = cx
                .interface
                .create(
                    Box::new(crate::neuronet::story_star::NeuroNetStoryStar::new()),
                    None,
                    None,
                    &mut neuron_client::ui::tree::Payload::None,
                )
                .expect("the mission log");
            if let Some(n) = cx.interface.node_mut(log) {
                n.set_name(Some(crate::neuronet::story_star::CLASS));
            }
            if let Some(w) = cx
                .interface
                .widget_mut::<crate::neuronet::story_star::NeuroNetStoryStar>(log)
            {
                w.paused_game = true;
            }
            let _ = cx
                .core
                .clock
                .set_server_tick_pause_logged(true, true, "a test");
            frames(states, cx, 1);
            assert!(cx.interface.contains(log));
            assert!(!cx.core.unexplained_pause_logged);
            // The client timing's pause (the error box's) held over a
            // frame: noted once, cleared when it is popped.
            crate::timing::ServerTickPause::timing_pause(&mut cx.core.clock, true);
            frames(states, cx, 1);
            assert!(cx.core.timing_pause_logged);
            crate::timing::ServerTickPause::timing_pause(&mut cx.core.clock, false);
            frames(states, cx, 1);
            assert!(!cx.core.timing_pause_logged);
        },
    );
}

/// PT24: a pop-up that paused the game is still up at the exit. The
/// at-exit teardown's `NnSystemShutdown` destroys it last, and its
/// destructor's resume resumes the paused sounds there
/// (`ResumePausedClientSounds`), before the teardown's last
/// `StopAllClientSounds`: no frame follows to apply it later.
#[test]
fn a_paused_pop_up_left_at_the_exit_resumes_the_sounds_in_the_teardown() {
    let calls = Calls::default();
    let mut start = |_: &LocalServerRequest| None;
    run_with(
        plain_ui(),
        "wait 1000\n",
        &calls,
        &mut start,
        |states, cx| {
            mission_message::register(&mut cx.interface.factory);
            let window = mission_message::NeuroNetMissionMessage::pop_up(
                FmtStr::default(),
                FmtStr::default(),
                0x8,
                false,
            );
            let id = mission_message::open(&mut cx.interface, window).expect("the pop-up");
            cx.core.nn_screen_up = true;
            if let Some(sounds) = cx.core.clock.set_server_tick_pause(true, true) {
                cx.core.services.borrow_mut().push_pause(sounds);
            }
            apply_sound_pauses(cx);
            let before = cx.core.oracle.as_ref().unwrap().audio.lines.len();
            client_at_exit_teardown(states, cx);
            assert!(!cx.interface.contains(id));
            assert!(!cx.core.clock.server_tick_paused());
            assert!(cx.core.services.borrow().sound_requests.is_empty());
            let methods: Vec<String> = cx.core.oracle.as_ref().unwrap().audio.lines[before..]
                .iter()
                .map(|l| {
                    let at = l.find(r#""m":""#).unwrap() + 5;
                    l[at..at + l[at..].find('"').unwrap()].to_string()
                })
                .collect();
            let resume = methods
                .iter()
                .position(|m| m == "ResumePausedClientSounds")
                .unwrap_or_else(|| panic!("no resume: {methods:#?}"));
            assert_eq!(
                methods.last().map(String::as_str),
                Some("StopAllClientSoundsExceptArch"),
                "{methods:#?}"
            );
            assert!(resume < methods.len() - 1);
        },
    );
}

/// `SetClientServerTickPause`'s sounds (D2023): in single player the first
/// pause pauses every sound and the last resume resumes them, each logged
/// in `audio.jsonl` in its order; a nested pause or resume, and every one
/// outside single player, touches no sound.
#[test]
fn the_tick_pauses_first_and_last_change_pause_and_resume_the_sounds() {
    let calls = Calls::default();
    let mut start = |_: &LocalServerRequest| None;
    run_with(plain_ui(), "wait 1000\n", &calls, &mut start, |_, cx| {
        let records = |cx: &mut Cx<'_>, from: usize| -> Vec<String> {
            cx.core.oracle.as_ref().unwrap().audio.lines[from..]
                .iter()
                .map(|l| {
                    let at = l.find(r#""m":""#).unwrap() + 5;
                    l[at..at + l[at..].find('"').unwrap()].to_string()
                })
                .collect()
        };
        let before = cx.core.oracle.as_ref().unwrap().audio.lines.len();
        for (pause, single) in [(true, true), (true, true), (false, true), (false, true)] {
            if let Some(sounds) = cx.core.clock.set_server_tick_pause(pause, single) {
                cx.core.services.borrow_mut().push_pause(sounds);
            }
            apply_sound_pauses(cx);
        }
        assert_eq!(
            records(cx, before),
            ["PauseAllClientSounds", "ResumePausedClientSounds"]
        );
        // Outside single player: none.
        let before = cx.core.oracle.as_ref().unwrap().audio.lines.len();
        for pause in [true, false] {
            if let Some(sounds) = cx.core.clock.set_server_tick_pause(pause, false) {
                cx.core.services.borrow_mut().push_pause(sounds);
            }
            apply_sound_pauses(cx);
        }
        assert!(records(cx, before).is_empty());
    });
}

/// The objective banner's end served (D2029): its objective popped unless
/// cut short, the banner deleted, and no flight in while one is pending.
#[test]
fn the_banners_end_pops_its_objective_and_deletes_it_when_served() {
    use crate::neuronet::mission_objective;
    let calls = Calls::default();
    let mut start = |_: &LocalServerRequest| None;
    run_with(plain_ui(), "wait 1000\n", &calls, &mut start, |_, cx| {
        mission_objective::register(&mut cx.interface.factory);
        let id = mission_objective::open(&mut cx.interface, false, 0.0, &[]).expect("the banner");
        cx.core.story_star.pending.push_back(FmtStr::new(1));
        cx.core.story_star.pending.push_back(FmtStr::new(2));
        let mut parts = cx.core.request_parts();
        for pop in [false, true] {
            parts.serve(
                &mut cx.interface,
                None,
                Box::new(ClientRequest::EndObjectiveBanner { window: id, pop }),
            );
        }
        // The cut-short end keeps its objective; the full one pops it.
        assert_eq!(cx.core.story_star.pending.len(), 1);
        assert!(!cx.interface.contains(id));
        assert!(
            cx.interface
                .find_by_name(mission_objective::MOVE_TO_CLASS)
                .is_none(),
            "an objective is still pending: no flight in"
        );
    });
}

/// `ShouldSkipLocalServerTick` reaches the windows: the client hands the
/// server tick's pause to the services before each interface update, so a
/// window asking in the update reads the client's pause (D1230's `paused`
/// reads `IsClientServerTickPaused` itself).
#[test]
fn the_windows_read_the_server_tick_pause_in_the_interface_update() {
    let calls = Calls::default();
    let mut start = starter(&calls);
    run_with(
        plain_ui(),
        "wait 1000\n",
        &calls,
        &mut start,
        |states, cx| {
            let skip = |cx: &mut Cx<'_>| {
                cx.interface
                    .ui()
                    .expect("the interface")
                    .services
                    .skip_local_server_tick()
            };
            assert!(!skip(cx));
            let _ = cx.core.clock.set_server_tick_pause(true, true);
            frames(states, cx, 1);
            assert!(skip(cx), "handed over before the update");
            let _ = cx.core.clock.set_server_tick_pause(false, true);
            cx.core.sync_server_tick_pause();
            assert!(!skip(cx));
        },
    );
}

/// `NnSystemShutdown`'s maps and story star: the reveals queued before it
/// are marked through the KnowledgeMap first (`KnowledgeMapReveal`), then
/// the map and the InfocardMap are freed and `StoryStarReset` empties the
/// queue and forgets the last objective.
#[test]
fn the_neuronet_shutdown_applies_the_reveals_then_frees_the_maps_and_resets_the_story_star() {
    use crate::neuronet::knowledge_map::KnowledgeMap;
    use game_sim::data::reputation::Reputation;
    let calls = Calls::default();
    let mut start = starter(&calls);
    run_with(plain_ui(), "wait 1000\n", &calls, &mut start, |_, cx| {
        assert!(cx.core.link.is_some());
        cx.core.knowledge_map = Some(KnowledgeMap::load(
            b"[KnowledgeMapTable]\nmap = 5037, fc03, 1\n",
            &Reputation::default(),
        ));
        let fc03 = neuron_core::id::create_id(b"fc03");
        cx.core.services.borrow_mut().reveals.extend([5037, 9]);
        let objective = game_sim::protocol::fmtstr::FmtStr::new(0x51);
        cx.core.story_star.pending.push_back(objective.clone());
        cx.core.story_star.last_objective = objective;
        cx.core.story_star.has_last_objective = true;
        nn_system_shutdown(cx);
        let link = cx.core.link.as_ref().unwrap();
        assert_eq!(link.receiver.player.visited.get(&fc03), Some(&1));
        assert!(cx.core.services.borrow().reveals.is_empty());
        assert!(cx.core.knowledge_map.is_none());
        assert!(cx.core.panel_sources.infocard_map.is_none());
        assert!(cx.core.story_star.pending.is_empty());
        assert!(!cx.core.story_star.has_last_objective);
        // Without a map, a reveal marks nothing.
        cx.core.services.borrow_mut().reveals.push(5037);
        cx.core
            .link
            .as_mut()
            .unwrap()
            .receiver
            .player
            .visited
            .clear();
        cx.core.apply_knowledge_reveals();
        assert!(
            cx.core
                .link
                .as_ref()
                .unwrap()
                .receiver
                .player
                .visited
                .is_empty()
        );
        assert!(cx.core.services.borrow().reveals.is_empty());
    });
}

/// `StoryStarOnMissionMessage`'s open of the log with a NeuroNet screen
/// up: `G_bNnScreenUp` goes down around `HudPostCommand(0x67)` for the
/// client, the bar's gates and the services alike, so the bar takes the
/// command and opens the mission log's panel; the flag is up again after.
#[test]
fn the_mission_logs_open_reaches_the_bar_with_a_screen_up() {
    use crate::neuronet::main_button::{self, BarGates, NnMainButton};
    let calls = Calls::default();
    let mut start = |_: &LocalServerRequest| None;
    let mut ui = plain_ui();
    crate::neuronet::register(&mut ui.factory);
    run_with(ui, "wait 1000\n", &calls, &mut start, |_, cx| {
        let mut bar = None;
        main_button::system_init(&mut cx.interface, &mut bar, true, true);
        let bar = bar.expect("the NeuroNet bar");
        cx.core.nn_main_button = Some(bar);
        main_button::set_gates(
            &mut cx.interface,
            Some(bar),
            BarGates {
                nn_screen_up: true,
                docked: true,
                ..BarGates::default()
            },
        );
        cx.core.services.borrow_mut().nn_screen_up = true;
        cx.core.nn_screen_up = true;
        cx.open_mission_log();
        let b = cx.interface.widget::<NnMainButton>(bar).expect("the bar");
        assert_eq!(b.open_panel_id, 0x67, "the mission log's panel");
        assert!(b.open_button.is_some());
        assert!(main_button::gates(&cx.interface, Some(bar)).nn_screen_up);
        assert!(cx.core.services.borrow().nn_screen_up);
        assert!(cx.core.nn_screen_up);
    });
}

/// PT175: in multiplayer the log a message asks for while a control holds
/// the mouse opens by itself with the next interface update, and no second
/// time (`NN_MainButton::Update`'s first step).
#[test]
fn a_forced_mission_log_opens_once_the_mouse_is_free() {
    use crate::neuronet::main_button::{self, BarGates, NnMainButton};
    let calls = Calls::default();
    let mut start = |_: &LocalServerRequest| None;
    let mut ui = plain_ui();
    crate::neuronet::register(&mut ui.factory);
    run_with(ui, "wait 1000\n", &calls, &mut start, |_, cx| {
        let mut bar = None;
        main_button::system_init(&mut cx.interface, &mut bar, true, false);
        let bar = bar.expect("the NeuroNet bar");
        cx.core.nn_main_button = Some(bar);
        cx.core.multiplayer = true;
        let gates = BarGates {
            docked: true,
            ..BarGates::default()
        };
        main_button::set_gates(&mut cx.interface, Some(bar), gates);
        let panel = |cx: &Cx<'_>| {
            let b = cx.interface.widget::<NnMainButton>(bar).expect("the bar");
            b.open_button.map(|_| b.open_panel_id)
        };
        cx.open_forced_mission_log();
        assert_eq!(panel(cx), None, "nothing was asked for");
        cx.interface.win_control_mut(bar).unwrap().captured = true;
        cx.open_mission_log();
        assert_eq!(panel(cx), None, "a control holds the mouse");
        assert!(main_button::force_mission_log(&cx.interface));
        // Released, but a closed panel still slides: the bar refuses the
        // command, and the next update asks again.
        cx.interface.win_control_mut(bar).unwrap().captured = false;
        let slide = |cx: &mut Cx<'_>, on: bool| {
            let b = cx.interface.widget_mut::<NnMainButton>(bar);
            b.expect("the bar").mover.active = on;
        };
        slide(cx, true);
        cx.open_forced_mission_log();
        assert_eq!(panel(cx), None, "a panel slides");
        slide(cx, false);
        cx.open_forced_mission_log();
        assert_eq!(panel(cx), Some(0x67));
        assert!(cx.core.nn_screen_up && cx.core.cursor_drawn);
        cx.open_forced_mission_log();
        assert_eq!(panel(cx), Some(0x67), "it isn't closed again");
    });
}

/// PT172: the first ship dealer after a load. The player's rank is not
/// known yet, the window asks the server for it, and no ship is locked until
/// the answer comes; then the rows take it.
#[test]
fn the_first_ship_dealer_locks_by_the_servers_rank() {
    use crate::neuronet::ship_trader::{self, NnShipTrader, ShipRow, ShipTraderInput};
    let calls = Calls::default();
    let mut start = starter(&calls);
    run_with(plain_ui(), "wait 1000\n", &calls, &mut start, |_, cx| {
        crate::neuronet::register(&mut cx.interface.factory);
        let row = |good_id, min_level| ShipRow {
            good_id,
            package: true,
            min_level,
            ..ShipRow::default()
        };
        cx.core.sync_bar(cx.interface.ui().unwrap());
        let rank_level = cx.core.panel_inputs.borrow().inventory.rank_level;
        assert_eq!(rank_level, 0, "never asked for since the load");
        let input = ShipTraderInput {
            rows: vec![row(1, 5.0), row(2, 2.0)],
            single_player: true,
            rank_level,
            ..ShipTraderInput::default()
        };
        let id = ship_trader::open(cx.interface.ui().unwrap(), input).expect("the dealer");
        let rows = |cx: &mut Cx<'_>| {
            let ui = cx.interface.ui().unwrap();
            cx.core.sync_bar(ui);
            ui.with_widget(id, (), |w, ui| w.update(ui, id));
            let w = ui.widget::<NnShipTrader>(id).unwrap();
            [0, 1].map(|r| (w.row_good_ids[r], w.row_status[r]))
        };
        let w = cx.interface.widget::<NnShipTrader>(id).unwrap();
        assert_eq!(w.row_status[..2], [0, 0], "as it opens");
        let mut asked = Vec::new();
        cx.interface.drain_requests(&mut |_, r| asked.push(r));
        for request in asked {
            let ui = cx.interface.ui().unwrap();
            cx.core.request_parts().serve(ui, None, request);
        }
        assert_eq!(rows(cx), [(1, 0), (2, 0)], "the answer is on its way");
        let answer = game_sim::protocol::common::RequestRankLevel {
            data: 3i32.to_le_bytes().to_vec(),
        };
        let receiver = &mut cx.core.link.as_mut().unwrap().receiver;
        receiver.deliver(None, 1, game_sim::protocol::ToClient::Common(answer.into()));
        assert_eq!(rows(cx), [(2, 0), (1, 1)], "rank 3: the second is for sale");
    });
}

/// `NavMapPostPendingOpen`'s request, kept as the reference's global is:
/// the bar sees a focus request as soon as it is served and stops seeing
/// it as soon as the map shows the system (`InitialShow`'s clear), not
/// at the next frame's gates. A stale flag made the bar post the map's open
/// again on the frame the map first showed, and that post closed it
/// (#873's bar Know, port-bk1).
#[test]
fn the_bar_sees_the_maps_focus_request_end_when_the_map_shows() {
    use crate::neuronet::main_button;
    let calls = Calls::default();
    let mut start = starter(&calls);
    run_with(plain_ui(), "wait 1000\n", &calls, &mut start, |_, cx| {
        let ui = cx.interface.ui().unwrap();
        crate::neuronet::register(&mut ui.factory);
        main_button::system_init(ui, &mut cx.core.nn_main_button, true, true);
        let bar = cx.core.nn_main_button;
        cx.core.panel_sources.navmap_request = Some(7);
        cx.core.sync_bar(cx.interface.ui().unwrap());
        assert!(main_button::gates(&cx.interface, bar).navmap_requested);
        // Another system shown: the request still waits.
        let ui = cx.interface.ui().unwrap();
        cx.core
            .request_parts()
            .serve(ui, None, Box::new(ClientRequest::NavMapShows(9)));
        assert!(main_button::gates(&cx.interface, bar).navmap_requested);
        // The requested one: consumed, and the bar knows at once.
        let ui = cx.interface.ui().unwrap();
        cx.core
            .request_parts()
            .serve(ui, None, Box::new(ClientRequest::NavMapShows(7)));
        assert_eq!(cx.core.panel_sources.navmap_request, None);
        assert!(!main_button::gates(&cx.interface, bar).navmap_requested);
    });
}

/// `NnMainButtonOnUnclaimedMouse(WM_LBUTTONDOWN)` docked: with the bar up
/// and nothing open, the rollover shows the click hint for eight seconds
/// (0x3a0 in the base's Cityscape, else 0x45e) and the voice line is
/// queued; a NeuroNet screen or a hidden cursor keeps it quiet, and out of
/// a base without the space state nothing happens.
#[test]
fn an_unclaimed_press_docked_shows_the_click_hint() {
    use neuron_client::ui::controls::tooltip::Rollover;
    let calls = Calls::default();
    let mut start = starter(&calls);
    run_with(plain_ui(), "wait 1000\n", &calls, &mut start, |_, cx| {
        let ui = cx.interface.ui().unwrap();
        crate::neuronet::register(&mut ui.factory);
        crate::neuronet::main_button::system_init(ui, &mut cx.core.nn_main_button, true, true);
        assert!(cx.core.nn_main_button.is_some());
        let roll = ui
            .create_by_class(
                Some(b"Rollover"),
                b"Rollover",
                None,
                &mut neuron_client::ui::tree::Payload::None,
            )
            .unwrap();
        ui.cursor_drawn = true;
        let base = neuron_core::id::create_id(b"li01_01_base");
        cx.core.location.current_base = base;
        cx.core.location.current_room = neuron_core::id::make_location_id(base, b"Cityscape");
        let shown = |ui: &Ui| {
            let r = ui.widget::<Rollover>(roll).unwrap();
            (r.entry.ids_alt, r.hold_seconds)
        };
        let press = |cx: &mut Cx<'_>| {
            let ui = cx.interface.ui().unwrap();
            cx.core
                .request_parts()
                .serve(ui, None, Box::new(ClientRequest::UnclaimedPress));
        };
        press(cx);
        assert_eq!(shown(cx.interface.ui().unwrap()), (0x3a0, 8.0));
        let voice = neuron_core::id::create_id(b"click_on_characters_and_buttons");
        assert_eq!(cx.core.nn_voice_requests, [(voice, false)]);
        // Another room: the general hint.
        cx.core.location.current_room = 7;
        cx.core.nn_voice_requests.clear();
        let ui = cx.interface.ui().unwrap();
        ui.with_widget(roll, (), |w, ui| {
            w.as_any_mut()
                .downcast_mut::<Rollover>()
                .unwrap()
                .hide(ui, roll);
        });
        press(cx);
        assert_eq!(shown(cx.interface.ui().unwrap()), (0x45e, 8.0));
        // A NeuroNet screen up, or the cursor hidden: nothing.
        cx.core.nn_voice_requests.clear();
        cx.core.nn_screen_up = true;
        press(cx);
        cx.core.nn_screen_up = false;
        cx.interface.ui().unwrap().cursor_drawn = false;
        press(cx);
        // In space without the space state: nothing to steer.
        cx.interface.ui().unwrap().cursor_drawn = true;
        cx.core.location.current_base = 0;
        press(cx);
        assert!(cx.core.nn_voice_requests.is_empty());
        // With it, the press is mouse flight's raw message: the steering's
        // one-shot, and no hint.
        let mut app = crate::space_state::SpaceApp::new(Surface::new(1024, 768), 1);
        let ui = cx.interface.ui().unwrap();
        let mut parts = cx.core.request_parts();
        parts.space = Some(&mut app);
        parts.serve(ui, None, Box::new(ClientRequest::UnclaimedPress));
        assert!(app.flight.button_trigger);
        assert!(cx.core.nn_voice_requests.is_empty());
    });
}

/// `IntroFocus::Resize` after a new display mode:
/// `ResetGameflowRoomLetterbox`, the letterbox's camera forgotten so its
/// next update sets the room camera's viewport over the new surface.
#[test]
fn the_intros_resize_resets_the_room_letterbox() {
    let calls = Calls::default();
    let mut start = starter(&calls);
    run_with(
        plain_ui(),
        "wait 1000\n",
        &calls,
        &mut start,
        |states, cx| {
            assert_eq!(states.current(), Some(EnvironmentKind::IntroFocus));
            cx.core.cinema.letterbox.last_camera = Some(3);
            states.resize_current(cx, 1280, 720);
            assert_eq!(cx.core.cinema.letterbox.last_camera, None);
        },
    );
}

/// The Load Game page's rows (`roster_rows`): a record's ship and system
/// names come from the game data `ShowDetails` reads; a record without a
/// ship archetype, or whose ship or system the data does not know, has
/// none (the page's fallbacks).
#[test]
fn the_roster_names_only_what_the_data_knows() {
    let calls = Calls::default();
    let mut start = starter(&calls);
    run_with(plain_ui(), "wait 1000\n", &calls, &mut start, |_, cx| {
        let record =
            |ship_archetype: u32, system_id: u32| game_sim::protocol::to_client::CharacterRecord {
                character_id: b"save1".to_vec(),
                description: "Save".encode_utf16().collect(),
                ship_archetype,
                system_id,
                money: 5,
                rank: 2,
                ..Default::default()
            };
        cx.core.link.as_mut().unwrap().receiver.login.characters = Some(CharacterInfo {
            records: vec![record(0, 0), record(0x1234, 0x5678)],
            save_failure_count: 0,
        });
        let data = GameData::default();
        let ui = cx.interface.ui().unwrap();
        let rows = roster_rows(cx.core.link.as_ref(), Some(&data), ui);
        assert_eq!(rows.len(), 2);
        for row in &rows {
            assert_eq!((row.details.money, row.details.rank), (5, 2));
            assert_eq!(row.details.ship_name, None);
            assert_eq!(row.details.location_name, None);
        }
        // Without the game data, none either.
        let rows = roster_rows(cx.core.link.as_ref(), None, ui);
        assert!(rows.iter().all(|r| r.details.ship_name.is_none()));
    });
}

/// The pause menu's load row (`OpenNnLoadSave(1)`): the window opens in its
/// mode over the character list the login manager asks for now (the test
/// server answers status 3 with no records, so no row).
#[test]
fn the_pause_menus_load_row_opens_the_load_and_save_window() {
    let calls = Calls::default();
    let mut start = starter(&calls);
    run_with(plain_ui(), "wait 1000\n", &calls, &mut start, |_, cx| {
        let ui = cx.interface.ui().unwrap();
        cx.core
            .request_parts()
            .serve(ui, None, Box::new(ClientRequest::OpenLoadSave(1)));
        let ui = cx.interface.ui().unwrap();
        let id = crate::neuronet::load_save::find(ui).expect("the window");
        let window = ui
            .widget::<crate::neuronet::load_save::NnLoadSave>(id)
            .unwrap();
        assert_eq!(window.input.mode, 1);
        assert!(window.input.roster.rows.is_empty());
    });
}

/// The pause menu's options row (`OpenPreferences`): the in-game
/// preferences window opens at the next interface update with the client's
/// context, holds the server's tick (`NnModalPauseGame`) and raises the
/// NeuroNet screen; once it closes it resumes the game and the client
/// deletes it.
#[test]
fn the_pause_menus_options_row_opens_the_in_game_preferences_window() {
    use crate::nn_preferences::NnPreferences;
    let calls = Calls::default();
    let mut start = starter(&calls);
    run_with(plain_ui(), "wait 1000\n", &calls, &mut start, |_, cx| {
        assert!(!cx.core.clock.server_tick_paused());
        cx.core.services.borrow_mut().open_preferences = true;
        cx.update_interface(0.01);
        let ui = cx.interface.ui().unwrap();
        let id = ui.find_by_name(b"NN_Preferences").expect("the window");
        assert!(ui.widget::<NnPreferences>(id).unwrap().state.in_game);
        assert!(cx.core.nn_screen_up);
        assert!(cx.core.clock.server_tick_paused());
        // Main Menu in game: closed, the screen down.
        {
            let w = ui.widget_mut::<NnPreferences>(id).unwrap();
            w.state.closed = true;
            w.state.screen_up = false;
        }
        cx.update_interface(0.01);
        let ui = cx.interface.ui().unwrap();
        assert!(ui.find_by_name(b"NN_Preferences").is_none());
        assert!(!cx.core.nn_screen_up);
        assert!(!cx.core.clock.server_tick_paused());
    });
}

/// The options screen's edits reach the applies (`SetPerfOptionValue`): each option
/// whose applied value moved is queued, with its new value, for the main
/// loop's engine and window applies, and the space state's options are due;
/// an edit that moves no applied value queues nothing.
#[test]
fn the_options_screens_moved_options_are_queued_for_their_applies() {
    use crate::intro::menu::MenuHost;
    use crate::perf_options::PerfOptions;

    let calls = Calls::default();
    let mut start = |_: &LocalServerRequest| None;
    run_with(plain_ui(), "wait 1000\n", &calls, &mut start, |_, cx| {
        let textures = PerfOptions::find(b"high_detail_textures").expect("the option");
        let gamma = PerfOptions::find(b"gamma_ramp").expect("the option");
        let mut state = crate::nn_preferences::PreferencesState::default();
        state.ctx.perf = cx.core.preferences.perf.clone();
        assert!(state.ctx.perf.set_value(textures, 0.25));
        assert!(state.ctx.perf.set_value(gamma, 0.5));
        state.changes.client = true;
        cx.core.preferences_changed(&mut state);
        let mut expected = vec![(textures, 0.25), (gamma, 0.5)];
        expected.sort_by_key(|&(i, _)| i);
        assert_eq!(
            std::mem::take(&mut cx.core.services.borrow_mut().perf_applies),
            expected
        );
        assert!(cx.core.space_perf_due);
        assert_eq!(
            cx.core.preferences.perf.applied(b"high_detail_textures"),
            Some(0.25)
        );

        cx.core.space_perf_due = false;
        state.changes.client = true;
        cx.core.preferences_changed(&mut state);
        assert!(cx.core.services.borrow().perf_applies.is_empty());
        assert!(!cx.core.space_perf_due);
    });
}

/// PT9 (ng1's hudgate at f119): the script camera the space entry sets up
/// has its letterbox and cursor applied at once. Under the entry's opaque
/// fade the bars are full (`SetLetterboxTarget`'s snap) and the script
/// mode's cursor is hidden, so the first frame's HUD gate sees letterbox 1
/// and no cursor, as the C++'s does.
#[test]
fn the_entrys_camera_effects_apply_before_the_first_frame() {
    use crate::space_camera::CursorChange;
    use crate::space_camera_script::ScriptEffect;
    let mut app = space_state::SpaceApp::new(Surface::new(640, 480), 1);
    app.script_effects.push(ScriptEffect::Letterbox {
        target: 1.0,
        speed: 3.0,
    });
    app.script_effects.push(ScriptEffect::Cinematic(true));
    app.cameras.cursor_changes.push(CursorChange::Hidden);
    let mut cinema = crate::cinema::Cinema::default();
    cinema.fade.fade_in(true);
    assert!(cinema.fade.opaque(), "the entry's fade covers the screen");
    let mut cursor = true;
    let mut ui = Ui::new(Surface::new(640, 480));
    ui.cursor_drawn = true;
    apply_camera_effects(&mut app, &mut cinema, &mut cursor, Some(&mut ui));
    assert_eq!(
        (cinema.letterbox.amount, cinema.letterbox.target),
        (1.0, 1.0)
    );
    assert!(cinema.letterbox.visible());
    assert!(
        !cursor && !ui.cursor_drawn,
        "the cinematic mode's cursor is hidden"
    );
    assert!(app.script_effects.is_empty() && app.cameras.cursor_changes.is_empty());
}

/// PT9 (ng1's hudgate at f2176): the space state's destroy deactivates the
/// active camera (`InstallSpaceCamera(nullptr)`). A docking or script
/// camera's letterbox target goes to 0, at once under the landing's opaque
/// fade (`SetFadeImmediate(1.0)`), so the base's first frame sees no bars,
/// as the C++'s does.
#[test]
fn deactivating_the_space_camera_drops_the_letterbox() {
    use crate::space_camera::SpaceCameraMode;
    let mut world = World::new(Arc::new(GameData::new()), WorldConfig::default());
    let mut app = space_state::SpaceApp::new(Surface::new(640, 480), 1);
    app.cameras.install(Some(SpaceCameraMode::Docking), false);
    app.apply_camera_installs(&mut world, None);
    let mut cinema = crate::cinema::Cinema::default();
    cinema.fade.set_immediate(1.0);
    let mut cursor = false;
    apply_camera_effects(&mut app, &mut cinema, &mut cursor, None);
    assert_eq!(cinema.letterbox.amount, 1.0, "the docking camera's bars");
    app.cameras.install(None, false);
    app.apply_camera_installs(&mut world, None);
    apply_camera_effects(&mut app, &mut cinema, &mut cursor, None);
    assert_eq!(
        (cinema.letterbox.amount, cinema.letterbox.target),
        (0.0, 0.0)
    );
    assert!(!cinema.letterbox.visible());
}

/// The pause menu's input: docked with no sequence the save row shows
/// (rows 1 to 5); a letterboxed sequence that may not be skipped
/// (`CanSkipAll` false) takes it off, as `NN_Pause::Create` reads
/// `G_GfScriptManager.CanSkipAll()`; out of a base there is none either.
#[test]
fn the_pause_menu_reads_whether_the_bases_scripts_can_be_skipped() {
    use crate::neuronet::pause::row_actions;
    let calls = Calls::default();
    let mut start = starter(&calls);
    run_with(plain_ui(), "wait 1000\n", &calls, &mut start, |_, cx| {
        cx.core.location.current_base = neuron_core::id::create_id(b"li01_01_base");
        let input = cx.core.pause_input();
        assert!(input.docked && input.can_skip_scripts && input.single_player);
        assert_eq!(row_actions(input), [1, 2, 3, 4, 5]);
        let sequences = &mut cx.core.location_parts.sequences;
        let id = sequences.create_sequence(None, false);
        sequences.sequence_mut(id).expect("the sequence").field_15 = false;
        let input = cx.core.pause_input();
        assert!(!input.can_skip_scripts);
        assert_eq!(row_actions(input), [1, 3, 4, 5, 0]);
        cx.core.location.current_base = 0;
        assert!(!cx.core.pause_input().docked);
    });
}

/// The player docked: the location's base and the selected character's.
fn dock(cx: &mut Cx<'_>) {
    let base = neuron_core::id::create_id(b"li01_01_base");
    cx.core.location.current_base = base;
    let login = &mut cx.core.link.as_mut().expect("the server").receiver.login;
    login.selected.get_or_insert_default().base_id = base;
}

/// Without the oracle mode the frame still refreshes `NnPauseOpen`'s gates
/// and the menu's input, so `USER_PAUSE` from the keys opens the pause
/// menu in the shipped client (they were refreshed only in the oracle's
/// frame, after its early return).
#[test]
fn the_pause_gates_are_refreshed_without_the_oracle() {
    use crate::frame::FrameHost;
    let calls = Calls::default();
    let mut start = starter(&calls);
    run_with(plain_ui(), "wait 1000\n", &calls, &mut start, |_, cx| {
        cx.core.oracle = None;
        cx.interface.ui().unwrap().cursor_drawn = true;
        // The main menu's room is no base of the player's (PT186).
        cx.core.location.current_base = neuron_core::id::create_id(b"li01_01_base");
        cx.core.events.borrow_mut().main.pause_gates_open = true;
        cx.oracle_frame_tick(None);
        assert!(!cx.core.events.borrow().main.pause_gates_open);
        dock(cx);
        cx.oracle_frame_tick(None);
        let main = cx.core.events.borrow().main;
        assert!(main.pause_gates_open, "the gates read this frame");
        assert!(main.pause.docked);
    });
}

/// `NavMapRequestFocus(id, 1)`: the zones are walked system by system in
/// the universe's order; the first zone with the id gives its system and
/// position, and an id no zone has gives nothing.
#[test]
fn a_zone_focus_takes_the_first_system_with_the_zone() {
    use game_sim::data::string_cache::CacheString;
    use game_sim::data::universe::{System, Universe};
    use game_sim::data::zone::Zone;
    let system = |zones: Vec<u32>| System {
        nickname_id: 0,
        nickname: CacheString::EMPTY,
        msg_id_prefix: Vec::new(),
        file: CacheString::EMPTY,
        strid_name: 0,
        ids_info: 0,
        visit: 0,
        nav_map_scale: 1.0,
        pos: neuron_core::math::Vector::ZERO,
        connections: Vec::new(),
        zones,
        space_music: 0,
        zone_tree: Default::default(),
    };
    let mut universe = Universe::default();
    for (id, system_id, pos) in [(7, 20, (1.0, 2.0, 3.0)), (8, 30, (4.0, 5.0, 6.0))] {
        let mut zone = Zone::new(system_id);
        zone.nickname = id;
        zone.pos = neuron_core::math::Vector::new(pos.0, pos.1, pos.2);
        universe.zones.insert(id, zone);
    }
    universe.systems.insert(20, system(vec![7]));
    universe.systems.insert(30, system(vec![8]));
    assert_eq!(
        super::navmap_zone_focus(&universe, 8),
        Some((30, Some([4.0, 5.0, 6.0])))
    );
    assert_eq!(
        super::navmap_zone_focus(&universe, 7),
        Some((20, Some([1.0, 2.0, 3.0])))
    );
    assert_eq!(super::navmap_zone_focus(&universe, 9), None);
}

/// r1's pause menu and save window (`base_screens.txt`): `USER_PAUSE`,
/// the menu's save row (`clickat PauseButtonBox1`, `NN_LoadSave` in mode 2
/// with its read-only edit box holding the input focus), then
/// `USER_CANCEL`, which the edit box posts again in mode 0 and the window
/// takes: the window closes, the tick resumes and no focus is left.
#[test]
fn the_pause_menus_save_window_closes_on_cancel() {
    let calls = Calls::default();
    let mut start = starter(&calls);
    let script = "wait 3\ncommand USER_PAUSE\nwait 5\nclickat PauseButtonBox1\nwait 5\n\
                  command USER_CANCEL\nwait 5\n";
    run_with(plain_ui(), script, &calls, &mut start, |states, cx| {
        dock(cx);
        frames(states, cx, 11);
        let ui = cx.interface.ui().unwrap();
        assert!(
            crate::neuronet::load_save::find(ui).is_some(),
            "the save window"
        );
        frames(states, cx, 6);
        let ui = cx.interface.ui().unwrap();
        assert!(crate::neuronet::load_save::find(ui).is_none(), "closed");
        assert_eq!(cx.core.events.borrow().input_focus(), None);
        assert!(!cx.core.clock.server_tick_paused());
        let session = cx.core.oracle.as_ref().unwrap().script.session();
        let cancel = session
            .iter()
            .find(|l| l.contains("command USER_CANCEL"))
            .expect("the cancel's line");
        assert!(cancel.contains("down=1"), "{cancel}");
        let gates = session
            .iter()
            .filter(|l| l.contains("\"cmdgates\""))
            .nth(1)
            .expect("the cancel's gates");
        assert!(
            gates.contains("\"paused\":false") && gates.contains("\"focus\":false"),
            "{gates}"
        );
    });
}
