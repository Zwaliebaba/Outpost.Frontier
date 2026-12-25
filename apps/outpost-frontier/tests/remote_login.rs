//! From the main menu into a remote server and back (P6.1): Multiplayer,
//! the account page, the server page over the address book, the connect
//! and the login against a QUIC host that answers them, a wrong password,
//! a refused login and a changed certificate; and the login on the real
//! server's logic. On the original data in
//! `outdir/`; the frames are the client's own.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::fs;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use game_app::account_keys::{self, AccountKeys, RAW_KEY_LEN};
use game_app::account_store::ClientAccount;
use game_app::address_book::client_list::ClientServers;
use game_app::address_book::query::NetStatusSource;
use game_app::boot_interface;
use game_app::chat::state::Chat;
use game_app::client::{ClientContext, ClientRequest, client_states};
use game_app::client_state::{ClientStateId, ClientStates, EnvironmentKind};
use game_app::frame::{CONNECTION_LOST_IDS, FrameState, tick_client_frame};
use game_app::hud::contact_list;
use game_app::hud::receiver::HudReceiver;
use game_app::hud::target::HudTarget;
use game_app::hud_events::{USER_CHAT, USER_PAUSE, dispatch};
use game_app::intro::char_create::PageCharacterCreate;
use game_app::intro::char_select::{self, PageCharacterSelect};
use game_app::intro::server_select::ServerRow;
use game_app::intro::{account_select, server_select};
use game_app::login_history::{self, LoginHistory};
use game_app::neuronet::inventory::{self, NnInventory};
use game_app::neuronet::mission_vendor::{self, MissionVendorInput, NnMissionVendor};
use game_app::neuronet::player_info::NnPlayerInfo;
use game_app::neuronet::repair;
use game_app::neuronet::ship_hardpoints::{ShipModel, legal_hardpoints};
use game_app::neuronet::trade::{self, book::Side};
use game_app::neuronet::{self, error, network_operation, prompt};
use game_app::objects::ClientObjectKind;
use game_app::session::{LocalServerRequest, Session};
use game_app::table_layouts::TableLayouts;
use game_app::timing::ClientTiming;
use game_logic::admin::{self, Command, HostControl};
use game_logic::api::space_obj;
use game_logic::content::Instance;
use game_logic::content::random_mission::runtime::MachineKind;
use game_logic::host::ServerHost;
use game_logic::startup::{StartupInfo, startup};
use game_logic::trade::TradeOffer;
use game_logic::world::{MunitionHit, munition_collision};
use game_sim::ai::behavior::{DirectiveOp, DockOp};
use game_sim::data::config::GameData;
use game_sim::equip::{EquipKind, SubObjId};
use game_sim::object::world::{Assets, WorldConfig};
use game_sim::object::{KindData, ObjectKind, World};
use game_sim::protocol::common::{CommonMessage, PlayerTrade};
use game_sim::protocol::fmtstr::{FmtValue, TAG_REP_INSTANCE};
use game_sim::protocol::to_client::{
    CharacterInfo, CharacterRecord, ConnectResponse, LoginResponse, MiscObjUpdate,
};
use game_sim::protocol::to_server::{GfSelectObject, MissionResponse, MunCollision};
use game_sim::protocol::{
    ClientMessage, GAME_BUILD, MultiplayerToClient, MultiplayerToServer, ServerMessage, ToClient,
    ToServer,
};
use neuron_client::text::rdl::{RdlNode, RenderDisplayList};
use neuron_client::ui::control::{ControlMesh, MeshLoader};
use neuron_client::ui::controls::fast_table::{UiFastTable, UiScrollTable};
use neuron_client::ui::controls::msg_win::MsgWin;
use neuron_client::ui::controls::rich_text_edit::{RichTextEditWin, UiTextEdit};
use neuron_client::ui::controls::rich_text_win::RichTextWin;
use neuron_client::ui::controls::text_control::TextControlWidget;
use neuron_client::ui::controls::ui_rich_text::UiRichTextWin;
use neuron_client::ui::services::{HudRecord, UiServices};
use neuron_client::ui::tree::{
    ChildMessage, DrawHost, NodeId, Property, QuadHost, Ui, VISIBLE, Widget,
};
use neuron_client::ui::widescreen::Surface;
use neuron_client::user_state::{ProtectError, Protector, UserPaths, load};
use neuron_core::catalog::{CLIENT_MODULES, TextCatalog, TextCatalogs};
use neuron_core::id::create_id;
use neuron_core::math::{Matrix, Transform, Vector};
use neuron_core::net::transport::{
    ConnectionId, DisconnectReason, LOOPBACK_CONNECTION, LoopbackTransport, Transport,
    TransportEvent, loopback,
};
use neuron_core::time::ManualClock;
use neuron_core::vfs::Host;
use neuron_server::machine::{ClockSeed, PortableMachine};
use neuron_server::net::{HostConfig, HostSettings, HostTiming, QuicServer, ServerIdentity};

#[path = "support/real_clients.rs"]
mod real_clients;

const WAIT: Duration = Duration::from_secs(20);
const SIGNATURE: &str = "00010203-04050607-08090a0b-0c0d0e0f";

fn data_dir() -> PathBuf {
    std::env::var_os("OUTPOST_DATA_DIR").map_or_else(
        || Path::new(env!("CARGO_MANIFEST_DIR")).join("../../outdir/data"),
        PathBuf::from,
    )
}

/// The bar's mission log command.
const USER_MISSION_LOG: u32 = 0x67;

struct NoMesh;

impl ControlMesh for NoMesh {
    fn transform(&self) -> Transform {
        Transform::IDENTITY
    }
    fn set_position(&mut self, _: Vector) {}
    fn set_orientation(&mut self, _: Matrix) {}
    fn set_transform(&mut self, _: Transform) {}
    fn hardpoint(&self, _: &[u8]) -> Option<Transform> {
        None
    }
}

impl MeshLoader for NoMesh {
    fn load(&mut self, _: &[u8], _: &[u8]) -> Option<Box<dyn ControlMesh>> {
        Some(Box::new(NoMesh))
    }
}

struct DataFiles;

impl UiServices for DataFiles {
    fn data_file(&mut self, path: &[u8]) -> Option<Vec<u8>> {
        let path: Vec<u8> = path
            .iter()
            .map(|&b| if b == b'\\' { b'/' } else { b })
            .collect();
        let found = Host::new(data_dir()).locate(&path).ok().flatten()?;
        fs::read(found.path).ok()
    }
}

/// The in-process server of the main menu: it answers the connection, the
/// login and the character list.
struct LocalServer {
    world: World,
    end: LoopbackTransport<ToClient, ToServer>,
}

impl Session for LocalServer {
    fn world(&mut self) -> &mut World {
        &mut self.world
    }
    fn world_ref(&self) -> &World {
        &self.world
    }
    fn update(&mut self) {
        while let Some(event) = self.end.poll() {
            let answer: ServerMessage = match event {
                TransportEvent::Connected(_) => ConnectResponse { value: 1 }.into(),
                TransportEvent::Message {
                    message: ToServer::Client(ClientMessage::Login(_)),
                    ..
                } => LoginResponse { value: 3 }.into(),
                TransportEvent::Message {
                    message: ToServer::Client(ClientMessage::RequestCharInfo(_)),
                    ..
                } => CharacterInfo {
                    records: Vec::new(),
                    save_failure_count: 0,
                }
                .into(),
                _ => continue,
            };
            let _ = self.end.send(LOOPBACK_CONNECTION, ToClient::Server(answer));
        }
    }
    fn elapse_time(&mut self, _: f32) {}
    fn single_player(&self) -> bool {
        true
    }
}

type RemoteHost = QuicServer<MultiplayerToClient, MultiplayerToServer>;

/// The remote server: `OutpostServer`'s own logic, or only a host that
/// gives a login the answer the test wants.
struct Remote {
    host: Rc<RefCell<RemoteHost>>,
    logic: Option<Box<ServerHost<RemoteHost>>>,
    /// The login's answer.
    status: u8,
    /// The account names that logged in, and the clients that left.
    logins: Vec<String>,
    left: u32,
    /// The characters of the account.
    characters: Vec<CharacterRecord>,
    /// What it does with the next character's requests.
    characters_mode: Characters,
    /// The server keeps the connection and does nothing more.
    silent: bool,
    /// The test steps it once for each frame of its clients, whose clocks
    /// then leave it alone.
    in_step: bool,
}

/// What the scripted server does with the requests to create and delete a
/// character.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Characters {
    Served,
    /// No name is free.
    CreateRefused,
    /// A create gets no answer.
    CreateUnanswered,
    /// The list comes back as it was.
    DeleteRefused,
}

impl Remote {
    fn start(address: SocketAddr, identity: ServerIdentity, password: &str) -> Self {
        let host = QuicServer::bind(HostConfig {
            bind: address,
            identity,
            build: GAME_BUILD,
            settings: HostSettings {
                name: "Outpost One".to_owned(),
                password: password.to_owned(),
                server_id: 7,
                server_signature: SIGNATURE.to_owned(),
                ..HostSettings::default()
            },
            timing: HostTiming::default(),
        })
        .unwrap();
        Self {
            host: Rc::new(RefCell::new(host)),
            logic: None,
            status: 3,
            logins: Vec::new(),
            left: 0,
            characters: Vec::new(),
            characters_mode: Characters::Served,
            silent: false,
            in_step: false,
        }
    }

    fn list(&self) -> ServerMessage {
        CharacterInfo {
            records: self.characters.clone(),
            save_failure_count: 0,
        }
        .into()
    }

    /// `OutpostServer` over `outdir/` in this process, as its `run` makes
    /// it, its accounts under `user_data`.
    fn real(user_data: PathBuf) -> Self {
        Self::real_in(real_clients::outdir(), user_data, 1)
    }

    /// [`Remote::real`] started in `install_dir`, whose INI files say what
    /// it runs, from the random `seed`.
    fn real_in(install_dir: PathBuf, user_data: PathBuf, seed: u32) -> Self {
        let identity = ServerIdentity::generate().unwrap();
        Self::real_at(any_port(), identity, install_dir, user_data, seed)
    }

    /// [`Remote::real_in`] at an `address` of its own, with its certificate.
    fn real_at(
        address: SocketAddr,
        identity: ServerIdentity,
        install_dir: PathBuf,
        user_data: PathBuf,
        seed: u32,
    ) -> Self {
        let info = StartupInfo {
            install_dir,
            user_data,
            max_players: 4,
            allow_new_players: true,
            allow_pvp: false,
            seed,
        };
        let mut machine = PortableMachine::default();
        let started = startup(&info, &mut machine, &mut ClockSeed::default()).unwrap();
        let mut remote = Self::start(address, identity, "");
        remote.host.borrow_mut().set_settings(HostSettings {
            max_players: 4,
            new_players: true,
            server_id: started.account.id,
            server_signature: started.account.keys.signature.clone().unwrap(),
            ..HostSettings::default()
        });
        remote.logic = Some(Box::new(ServerHost::new(
            started.world,
            started.logic,
            started.files,
            Rc::clone(&remote.host),
        )));
        remote
    }

    fn pump(&mut self) {
        if self.silent {
            return;
        }
        if let Some(logic) = &mut self.logic {
            logic.frame(1.0 / 30.0, 1.0 / 30.0);
            return;
        }
        let mut host = self.host.borrow_mut();
        while let Some(event) = host.poll() {
            let (connection, answer): (_, ServerMessage) = match event {
                TransportEvent::Connected(c) => {
                    let motd = MiscObjUpdate {
                        flags: 0x10,
                        text: "Fly safe".encode_utf16().collect(),
                        ..MiscObjUpdate::default()
                    };
                    let motd = MultiplayerToClient(ToClient::Server(motd.into()));
                    let _ = host.send(c, motd);
                    (c, ConnectResponse { value: 1 }.into())
                }
                TransportEvent::Message {
                    connection,
                    message:
                        MultiplayerToServer(ToServer::Client(ClientMessage::RequestCharInfo(_))),
                } => (connection, self.list()),
                TransportEvent::Message {
                    connection,
                    message: MultiplayerToServer(ToServer::Client(ClientMessage::CreateNewChar(c))),
                } => {
                    // A name in use is refused with an empty list.
                    if self.characters_mode == Characters::CreateUnanswered {
                        continue;
                    }
                    if self.characters_mode == Characters::CreateRefused
                        || self.characters.iter().any(|o| o.name == c.name)
                    {
                        (connection, CharacterInfo::default().into())
                    } else {
                        self.characters.push(CharacterRecord {
                            character_id: String::from_utf16_lossy(&c.name).into_bytes(),
                            name: c.name,
                            ..CharacterRecord::default()
                        });
                        (connection, self.list())
                    }
                }
                TransportEvent::Message {
                    connection,
                    message: MultiplayerToServer(ToServer::Client(ClientMessage::DestroyChar(d))),
                } => {
                    if self.characters_mode != Characters::DeleteRefused {
                        self.characters.retain(|c| c.character_id != d.character_id);
                    }
                    (connection, self.list())
                }
                TransportEvent::Message {
                    connection,
                    message: MultiplayerToServer(ToServer::Client(ClientMessage::Login(login))),
                } => {
                    assert_eq!(login.create_flag, 1);
                    let name = String::from_utf16_lossy(&login.account_name);
                    self.logins.push(name);
                    let value = self.status;
                    (connection, LoginResponse { value }.into())
                }
                TransportEvent::Disconnected { .. } => {
                    self.left += 1;
                    continue;
                }
                TransportEvent::Message { .. } => continue,
            };
            let message = MultiplayerToClient(ToClient::Server(answer));
            let _ = host.send(connection, message);
        }
        host.flush();
    }
}

struct Plain;

impl Protector for Plain {
    fn protect(&self, plain: &[u8]) -> Result<Vec<u8>, ProtectError> {
        Ok(plain.to_vec())
    }
    fn unprotect(&self, sealed: &[u8]) -> Result<Vec<u8>, ProtectError> {
        Ok(sealed.to_vec())
    }
}

type Cx<'a> = ClientContext<'a, Ui, ManualClock>;

struct Game<'g, 'a> {
    states: &'g mut ClientStates<Cx<'a>>,
    cx: &'g mut Cx<'a>,
    frame: FrameState,
    remote: Rc<RefCell<Option<Remote>>>,
    /// How many seconds the client's waits count for a second.
    pace: Rc<Cell<f64>>,
    /// The seconds they have counted.
    clock: Rc<Cell<f64>>,
}

impl Game<'_, '_> {
    fn ui(&mut self) -> &mut Ui {
        &mut self.cx.interface
    }

    /// Frames of 1/30 s until `done`, with the remote server beside them.
    fn until(&mut self, what: &str, mut done: impl FnMut(&mut Self) -> bool) {
        let start = Instant::now();
        while !done(self) {
            assert!(start.elapsed() < WAIT, "no {what}");
            if let Some(remote) = &mut *self.remote.borrow_mut() {
                remote.pump();
            }
            self.tick();
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// The id of the player's ship.
    fn ship(&self) -> u32 {
        let link = self.cx.core.link.as_ref().unwrap();
        link.receiver.player.character_id
    }

    /// How far the player's ship is from object `id`; `None` while the
    /// client's world has no such object.
    fn distance(&self, id: u32) -> Option<f32> {
        let world = self.cx.core.session.as_ref()?.world_ref();
        let at = |id: u32| Some(world.get(world.find(id)?)?.engine.position);
        let (a, b) = (at(self.ship())?, at(id)?);
        let [x, y, z] = [a.x - b.x, a.y - b.y, a.z - b.z];
        Some((x * x + y * y + z * z).sqrt())
    }

    /// What the player's ship does (its behaviour's id).
    fn behavior(&self) -> Option<i32> {
        let world = self.cx.core.session.as_ref()?.world_ref();
        let manager = world.behavior_manager(world.find(self.ship())?)?;
        Some(manager.state.behavior)
    }

    /// The object chosen in the contact list, then the command `name`.
    fn order(&mut self, target: u32, name: &str) {
        let list = self.ui().find_by_name(contact_list::NAME).unwrap();
        let list = self.ui().widget_mut::<contact_list::HudContactList>(list);
        list.unwrap().pending_select = Some(target);
        self.press(name);
    }

    /// The key of the command `name`, down and up.
    fn press(&mut self, name: &str) {
        let command = game_app::keymap::nickname_id(name.as_bytes());
        let events = Rc::clone(&self.cx.core.events);
        for down in [true, false] {
            events.borrow_mut().record.down = down;
            assert!(dispatch(self.ui(), &events, command, 1), "{name}");
        }
    }

    /// One frame of the client alone.
    fn tick(&mut self) {
        tick_client_frame(&mut self.frame, self.states, self.cx, 1.0 / 30.0);
        self.states.after_draw_current(self.cx);
    }

    fn find<W: Widget>(&mut self) -> Option<NodeId> {
        let ui = self.ui();
        let ids: Vec<NodeId> = ui.registered().collect();
        ids.into_iter().find(|&id| ui.widget::<W>(id).is_some())
    }

    fn click(&mut self, command: u32) {
        self.ui().broadcast(server_select::MSG_CLICK, command, 0);
    }

    /// The prompt that is up answered with the box `which`.
    fn answer(&mut self, which: prompt::PromptBox) {
        self.until("prompt", |g| prompt::find(g.ui()).is_some());
        let id = prompt::find(self.ui()).unwrap();
        prompt::click(self.ui(), id, which);
    }

    /// The server page at rest with the server's row; the row pressed.
    fn choose_server(&mut self) {
        self.until("row of the server", |g| {
            g.find::<UiFastTable>().is_some_and(|table| {
                let t = g.ui().widget_mut::<UiFastTable>(table).unwrap();
                let row = t.row_mut(1).and_then(|r| r.payload.clone());
                let row = row.and_then(|r| r.downcast::<ServerRow>().ok());
                row.is_some_and(|r| r.joinable())
            })
        });
        let table = self.find::<UiFastTable>().unwrap();
        self.ui().with_widget(table, (), |w, ui| {
            let t = w.as_any_mut().downcast_mut::<UiFastTable>().unwrap();
            t.select_row(ui, table, 1);
        });
    }

    fn on_server_page(&mut self) -> bool {
        self.find::<server_select::PageServerSelect>().is_some()
    }

    /// The character page at rest.
    fn character_page(&mut self) -> NodeId {
        self.until("character page", |g| {
            g.find::<PageCharacterSelect>().is_some_and(|page| {
                let ui = g.ui();
                ui.capture().is_none()
                    && ui.widget::<PageCharacterSelect>(page).unwrap().slide_t == 2.0
            })
        });
        self.find::<PageCharacterSelect>().unwrap()
    }

    /// The creation page at rest, `name` typed and Enter pressed.
    fn type_name(&mut self, name: &str) {
        self.until("creation page", |g| {
            g.find::<PageCharacterCreate>().is_some_and(|page| {
                let ui = g.ui();
                ui.capture().is_none()
                    && ui.widget::<PageCharacterCreate>(page).unwrap().slide_t == 2.0
            })
        });
        let field = self.find::<UiTextEdit>().unwrap();
        let name: Vec<u16> = name.encode_utf16().collect();
        self.ui().with_widget(field, (), |w, ui| {
            let e = &mut w.as_any_mut().downcast_mut::<UiTextEdit>().unwrap().edit;
            e.set_text(&name, None);
            let enter = HudRecord {
                key: 0x0d,
                down: true,
                ..HudRecord::default()
            };
            e.on_key_down(ui, field, &enter);
        });
    }

    /// New on the character page, and a character `name` made beside the
    /// others.
    fn create_character(&mut self, name: &str, all: &[&str]) {
        self.click(char_select::CMD_NEW);
        self.type_name(name);
        let page = self.character_page();
        self.lists(page, all);
    }

    /// Back from the character page: the player is logged out.
    fn leave_character_page(&mut self) {
        self.character_page();
        self.click(char_select::CMD_BACK);
    }

    /// The page's table shows these names, now or soon, and goes on to.
    fn lists(&mut self, page: NodeId, names: &[&str]) {
        self.until("list of the characters", |g| g.characters(page).0 == names);
        self.frames(5);
        assert_eq!(self.characters(page).0, names);
    }

    /// The names in the page's table and the message of the day.
    fn characters(&mut self, page: NodeId) -> (Vec<String>, String) {
        let ui = self.ui();
        let p = ui.widget::<PageCharacterSelect>(page).unwrap();
        let find = |name: &[u8]| p.master.page.as_ref().unwrap().find(name).unwrap();
        let (table, motd) = (find(b"CharacterTable"), find(b"MOTD"));
        let t = ui.widget::<UiFastTable>(table).unwrap();
        let names = t.cells.chunks(t.column_edges.len()).skip(1);
        let names = names.map(|row| plain(&row[0].source));
        let motd = plain(&ui.widget::<UiRichTextWin>(motd).unwrap().win.content);
        (names.filter(|n| !n.is_empty()).collect(), motd)
    }

    /// Every ship the client has is near the server's: its own as the
    /// server follows it, the others as the client follows them, behind
    /// the network's delay (a frame of the test is far shorter than its
    /// 1/30 s).
    fn compare_ships(&mut self) {
        let remote = Rc::clone(&self.remote);
        let remote = remote.borrow();
        let server = &remote.as_ref().unwrap().logic.as_ref().unwrap().world;
        let core = &mut self.cx.core;
        let link = core.link.as_ref().unwrap();
        assert_eq!(
            link.receiver.unported.get("FLPACKET_COMMON_UPDATEOBJECT"),
            None
        );
        let player = link.receiver.player.character_id;
        let ships = link.receiver.objects.bucket(ClientObjectKind::Ship);
        let ids: Vec<u32> = ships.map(|(_, o)| o.id).collect();
        assert!(ids.len() > 5, "the launch's traffic: {ids:?}");
        let client = core.session.as_mut().unwrap().world();
        for id in ids {
            let at = |w: &World| w.find(id).and_then(|h| w.get(h)).map(|o| o.engine.position);
            // One that is gone on a side is on its way.
            let Some((c, s)) = at(client).zip(at(server)) else {
                assert_ne!(id, player);
                continue;
            };
            let [x, y, z] = [c.x - s.x, c.y - s.y, c.z - s.z];
            let apart = (x * x + y * y + z * z).sqrt();
            let most = if id == player { 100.0 } else { 1000.0 };
            assert!(apart < most, "ship {id}: {c:?} and {s:?}, {apart} m apart");
        }
        drop(remote);
        self.one_random_state();
    }

    /// The client's generators draw from the thread's one state on a remote
    /// server too (D1421): a draw of one moves them all.
    fn one_random_state(&mut self) {
        let receiver = self.find::<HudReceiver>().expect("the comm window");
        let core = &mut self.cx.core;
        let _ = core.location_parts.rand.rand();
        let state = core.location_parts.rand.clone();
        let objects = &core.link.as_ref().unwrap().receiver.objects;
        assert_eq!(objects.rand, state);
        assert_eq!(*core.session.as_mut().unwrap().world().rng(), state);
        let ui = self.ui();
        assert_eq!(ui.widget::<HudReceiver>(receiver).unwrap().rand, state);
    }

    /// The server gives the player another faction and the first one back:
    /// each time the chat tells of the lost one and the new one (PT252).
    /// Without the text catalogs the factions have no names here.
    fn change_sides(&mut self) {
        let chat = Rc::clone(&self.cx.core.chat);
        let link = self.cx.core.link.as_ref().unwrap();
        let connection = link.receiver.login.connection_id;
        for faction in [b"he_p_grp", b"he_n_grp"] {
            let before = chat.borrow().store.len();
            {
                let mut remote = self.remote.borrow_mut();
                let server = remote.as_mut().unwrap().logic.as_mut().unwrap();
                let vibe = server.logic.players.get(connection).unwrap().rep_vibe;
                let group = game_sim::data::reputation::group_id(faction);
                let (vibes, reputation) = server.world.vibes();
                assert_ne!(vibes.affiliation(vibe, false).1, group);
                assert_eq!(vibes.set_affiliation(vibe, group, true, reputation), 0);
            }
            self.until("faction's notice", |_| chat.borrow().store.len() > before);
            let chat = chat.borrow();
            assert_eq!(chat.store.len(), before + 2);
            let shown = plain(&chat.store.all.display);
            let told = "DEBUG - Lost affiliation:DEBUG - New affiliation:";
            assert!(shown.ends_with(told), "{shown}");
        }
    }

    /// A line typed into the chat and sent.
    fn type_line(&mut self, text: &str) {
        let events = Rc::clone(&self.cx.core.events);
        assert!(dispatch(self.ui(), &events, USER_CHAT, 1), "the line opens");
        for unit in text.encode_utf16() {
            events.borrow_mut().record.wparam = u32::from(unit);
            assert!(dispatch(self.ui(), &events, 2, 1));
        }
        {
            let mut events = events.borrow_mut();
            events.record.key = 0x0D;
            events.record.down = true;
        }
        assert!(dispatch(self.ui(), &events, 1, 1), "Enter");
    }

    /// A line in the chat, which comes back from the server with the
    /// player's name.
    fn say(&mut self, text: &str) {
        let chat = Rc::clone(&self.cx.core.chat);
        self.type_line(text);
        // The first line is the notice of the player's own arrival.
        self.until("chat answer", |_| chat.borrow().store.len() == 2);
        let chat = chat.borrow();
        let lines = plain(&chat.store.all.display);
        assert!(lines.ends_with(&format!("Trent: {text}")), "{lines}");
        assert!(chat.table.name(chat.own()).is_some(), "the player listed");
    }

    /// What the server keeps of the player's side of a trade.
    fn offer(&self) -> Option<TradeOffer> {
        let remote = self.remote.borrow();
        let logic = &remote.as_ref().unwrap().logic.as_ref().unwrap().logic;
        let player = logic.players.active_ids().next().unwrap();
        logic.players.get(player).unwrap().trade_offer.clone()
    }

    /// The player's money and count of equipment on the server.
    fn purse(&self) -> (i32, usize) {
        let remote = self.remote.borrow();
        let logic = &remote.as_ref().unwrap().logic.as_ref().unwrap().logic;
        let player = logic.players.active_ids().next().unwrap();
        let player = logic.players.get(player).unwrap();
        (player.cash, player.equipment.len())
    }

    /// The server begins a trade with the ship nearest to the player, which
    /// becomes the player's target; its id.
    fn begin_trade(&mut self) -> u32 {
        let core = &mut self.cx.core;
        let receiver = &core.link.as_ref().unwrap().receiver;
        let own = receiver.player.character_id;
        let ships = receiver.objects.bucket(ClientObjectKind::Ship);
        let ids: Vec<u32> = ships.map(|(_, o)| o.id).filter(|&id| id != own).collect();
        let world = core.session.as_mut().unwrap().world();
        let me = world.find(own).unwrap();
        let from = world.get(me).unwrap().engine.position;
        let near = |id: &u32| {
            let at = world.get(world.find(*id)?)?.engine.position;
            let [x, y, z] = [at.x - from.x, at.y - from.y, at.z - from.z];
            Some((x * x + y * y + z * z, *id))
        };
        let near = ids.iter().filter_map(near);
        let (_, other) = near.min_by(|a, b| a.0.total_cmp(&b.0)).unwrap();
        let target = world.find(other);
        let none = game_app::player_target::SUBOBJ_ID_NONE;
        let _ = game_app::player_target::set_target(world, me, target, none);
        // A new target would end the trade: the panel has to have it.
        self.until("target", |g| {
            let panel = g.find::<HudTarget>().unwrap();
            let panel = g.ui().widget::<HudTarget>(panel).unwrap();
            panel.view_id == Some(other)
        });
        {
            let mut remote = self.remote.borrow_mut();
            let remote = remote.as_mut().unwrap();
            let logic = &mut remote.logic.as_mut().unwrap().logic;
            let player = logic.players.active_ids().next().unwrap();
            logic.players.get_mut(player).unwrap().trade_offer = Some(TradeOffer {
                source: player,
                ..TradeOffer::default()
            });
            let begin = CommonMessage::PlayerTrade(PlayerTrade {
                action: 0x01,
                target_player: other,
                ..PlayerTrade::default()
            });
            let begin = MultiplayerToClient(ToClient::Common(begin));
            let mut host = remote.host.borrow_mut();
            host.send(ConnectionId::new(player), begin).unwrap();
        }
        self.until("trade", |g| {
            trade::book(g.ui()).is_some_and(|b| b.my_room.is_some())
        });
        other
    }

    /// A credit offered in the open trade.
    fn offer_a_credit(&mut self) {
        let book = trade::book(self.ui()).unwrap();
        assert!(book.their_room.is_some(), "the other ship is in the world");
        assert!(book.pick(Side::Mine, (0, 0)), "the credits");
        book.set_quantity(1);
        book.accept_quantity();
        self.until("offer", |g| g.offer().is_some_and(|o| o.money == 1));
    }

    /// Frames of the client, the server's with them.
    fn frames(&mut self, count: u32) {
        let mut left = count;
        self.until("frames", |_| {
            left = left.saturating_sub(1);
            left == 0
        });
    }

    /// A trade with a ship nearby: the server begins it, takes the offer of
    /// a credit and the acceptance, and the closed window ends it.
    fn trade(&mut self) {
        self.begin_trade();
        self.offer_a_credit();
        trade::book(self.ui()).unwrap().accept();
        self.until("acceptance", |g| g.offer().is_some_and(|o| o.accepted));
        let book = trade::book(self.ui()).unwrap();
        book.outbox.push(trade::book::terminate());
        self.until("end of the trade", |g| trade::find(g.ui()).is_none());
        assert!(self.offer().is_none());
    }

    /// The partner's ship disappears in the middle of a trade: the client
    /// gives the trade up, the server ends it, and nothing changes hands.
    /// While the server says nothing the window stays, and an acceptance
    /// takes nothing.
    fn lose_the_trade_partner(&mut self) {
        let before = self.purse();
        for silent in [false, true] {
            let other = self.begin_trade();
            self.offer_a_credit();
            self.frames(60);
            assert!(trade::find(self.ui()).is_some(), "the trade goes on");
            {
                let mut remote = self.remote.borrow_mut();
                let logic = remote.as_mut().unwrap().logic.as_mut().unwrap();
                let mut cx = logic.cx();
                let ship = cx.world.find(other).expect("the ship on the server");
                game_logic::world::destroy_object(&mut cx, ship, 0, 0);
            }
            if silent {
                // The ship's end arrives, and no word after it.
                self.until("the ship's end", |g| {
                    let link = g.cx.core.link.as_ref().unwrap();
                    link.receiver.objects.find(other, 1).is_none()
                });
                self.remote.borrow_mut().as_mut().unwrap().silent = true;
                self.frames(60);
                assert!(trade::find(self.ui()).is_some(), "the window stays");
                let credits = |g: &Self| {
                    let player = &g.cx.core.link.as_ref().unwrap().receiver.player;
                    (player.credits, player.equipment.len())
                };
                let mine = credits(self);
                trade::book(self.ui()).unwrap().accept();
                self.frames(60);
                assert_eq!(credits(self), mine);
                self.remote.borrow_mut().as_mut().unwrap().silent = false;
            }
            self.until("end of the trade", |g| trade::find(g.ui()).is_none());
            self.frames(30);
            assert!(self.offer().is_none(), "silent {silent}");
            assert_eq!(self.purse(), before, "silent {silent}");
        }
    }

    /// The navigation map's best path to a place of another system: the
    /// server answers with the way there, or that there is none.
    fn ask_for_the_best_path(&mut self) {
        let core = &mut self.cx.core;
        let own = core.link.as_ref().unwrap().receiver.player.character_id;
        let world = core.session.as_mut().unwrap().world();
        let ship = world.get(world.find(own).unwrap()).unwrap();
        let (here, from) = (ship.simple.system.unwrap(), ship.engine.position);
        for (name, reached) in [(b"he03", true), (b"none", false)] {
            let there = create_id(name);
            assert_ne!(here, there);
            self.ui().request(ClientRequest::NavMapRequestBestPath {
                from,
                to: Vector::new(1000.0, 0.0, 2000.0),
                tag: 7,
                system: there,
                player_system: here,
            });
            self.until("best path", |g| {
                let player = &g.cx.core.link.as_ref().unwrap().receiver.player;
                (player.waypoints.count() != 0) == reached
                    && (player.nav_map_no_best_path == 0) == reached
            });
            let player = &self.cx.core.link.as_ref().unwrap().receiver.player;
            let ways = (0..).map_while(|i| player.waypoints.get(i));
            let systems: Vec<u32> = ways.map(|w| w.system_id).collect();
            if reached {
                let ends = (systems.first(), systems.last());
                assert_eq!(ends, (Some(&here), Some(&there)), "{systems:?}");
            }
        }
    }

    /// A panel of the bar opened over a trade ends it.
    fn open_a_panel_in_a_trade(&mut self) {
        self.begin_trade();
        self.offer_a_credit();
        let events = Rc::clone(&self.cx.core.events);
        assert!(dispatch(self.ui(), &events, USER_MISSION_LOG, 1));
        assert_eq!(trade::find(self.ui()), None);
        self.until("end of the trade", |g| g.offer().is_none());
    }

    /// The remote server ends while the client is on it: the box, and once
    /// it is closed the server page.
    fn lose_the_server(&mut self) {
        *self.remote.borrow_mut() = None;
        self.back_to_the_server_page();
    }

    /// The box of a lost connection, and the server page after it.
    fn back_to_the_server_page(&mut self) {
        // (The test's interface has no texts.)
        self.until("lost connection", |g| {
            let pending = g.cx.core.pending_error;
            pending.is_some_and(|p| p.ids == CONNECTION_LOST_IDS && p.opened)
        });
        self.dismiss_error("lost connection");
        self.until("server page", Self::on_server_page);
        assert_eq!(self.states.current(), Some(EnvironmentKind::IntroFocus));
        assert!(self.cx.core.link.is_none());
        self.until("page's list", |g| g.find::<UiFastTable>().is_some());
    }

    /// The server joined and its first character loaded into its base; one
    /// is made for a new account.
    fn load_into_the_base(&mut self) {
        self.load_into_the_base_as("Juni");
    }

    /// The base of a character `name`, made when the account has none.
    fn load_into_the_base_as(&mut self, name: &str) {
        self.until("page's list", |g| g.find::<UiFastTable>().is_some());
        self.choose_server();
        self.click(server_select::CMD_CONNECT);
        let page = self.character_page();
        if self.characters(page).0.is_empty() {
            self.create_character(name, &[name]);
        }
        let table = self.find::<UiFastTable>().unwrap();
        self.ui().with_widget(table, (), |w, ui| {
            let t = w.as_any_mut().downcast_mut::<UiFastTable>().unwrap();
            t.select_row(ui, table, 1);
        });
        self.click(char_select::CMD_LOAD);
        self.until("base", |g| {
            g.states.current() == Some(EnvironmentKind::Gameflow)
        });
    }

    /// The row of the pause menu clicked, once the menu can open.
    fn pause_menu(&mut self, row: usize) {
        let events = Rc::clone(&self.cx.core.events);
        self.until("pause menu", |g| {
            let _ = dispatch(g.ui(), &events, USER_PAUSE, 1);
            neuronet::pause::find(g.ui()).is_some()
        });
        let menu = neuronet::pause::find(self.ui()).unwrap();
        let _ = neuronet::pause::click_row(self.ui(), menu, row);
    }

    /// The players on the real server.
    fn players(&self) -> usize {
        let remote = self.remote.borrow();
        let logic = remote.as_ref().unwrap().logic.as_ref().unwrap();
        logic.logic.players.active_ids().count()
    }

    /// Waits until the real server's saves are on the disk, which a thread
    /// of its own writes.
    fn saves_written(&self) {
        let mut remote = self.remote.borrow_mut();
        let logic = remote.as_mut().unwrap().logic.as_mut().unwrap();
        logic.logic.saves.files.finish();
    }

    /// The first character of the page loaded into its base.
    fn load_the_first(&mut self) {
        self.load_row(1);
    }

    /// The character in the page's table row loaded into its base.
    fn load_row(&mut self, row: u32) {
        self.ask_for_row(row);
        self.until("base", |g| {
            g.states.current() == Some(EnvironmentKind::Gameflow)
        });
        self.stand_in_the_base();
    }

    /// The load of the character in the page's table row.
    fn ask_for_row(&mut self, row: u32) {
        let table = self.find::<UiFastTable>().unwrap();
        self.ui().with_widget(table, (), |w, ui| {
            let t = w.as_any_mut().downcast_mut::<UiFastTable>().unwrap();
            t.select_row(ui, table, row);
        });
        self.click(char_select::CMD_LOAD);
        // The page's request leaves the menu's scene before the character is
        // asked for.
        self.until("the scene left", |g| g.cx.core.location.current_base == 0);
        let page = self.find::<PageCharacterSelect>().unwrap();
        let page = self.ui().widget::<PageCharacterSelect>(page).unwrap();
        assert_eq!((page.load_requested, page.result), (true, 0));
    }

    /// The solars of the player's system in the client's own world, and the
    /// client's records of them.
    fn solars(&mut self) -> (usize, usize) {
        let core = &mut self.cx.core;
        let link = core.link.as_ref().unwrap();
        let system = link.receiver.login.selected.as_ref().unwrap().system_id;
        let records = link.receiver.objects.solar_count();
        let world = core.session.as_mut().unwrap().world();
        let count = world
            .objects_in(system)
            .into_iter()
            .filter(|&h| world.get(h).is_some_and(|o| o.kind == ObjectKind::Solar))
            .count();
        assert!(count > 100, "a populated system: {count}");
        (count, records)
    }

    /// The mission log's first way on after the ship's loss: back to the base.
    fn respawn(&mut self) {
        use game_app::neuronet::story_star::{self, NeuroNetStoryStar};
        use neuron_client::ui::tree::Property;
        self.until("the mission log", |g| {
            let log = g.ui().find_by_name(story_star::CLASS);
            log.and_then(|l| g.ui().widget::<NeuroNetStoryStar>(l))
                .is_some_and(|l| l.main_menu_button.is_some())
        });
        let log = self.ui().find_by_name(story_star::CLASS).unwrap();
        let window = self.ui().widget::<NeuroNetStoryStar>(log).unwrap();
        let from = window.multiplayer_buttons[0].expect("the button");
        let click = Property::FromChild {
            msg: 0x26,
            from,
            value: 0,
        };
        self.ui().property(log, click);
        self.until("base again", |g| {
            g.states.current() == Some(EnvironmentKind::Gameflow)
        });
        self.stand_in_the_base();
    }

    /// The base's own load, which its first frame does, answered.
    fn stand_in_the_base(&mut self) {
        self.until("base's room", |g| {
            let core = &g.cx.core;
            let intro = create_id(core.intro_config.intro_base().as_bytes());
            core.location.current_base != intro && core.location.current_room != 0
        });
    }

    /// `state` entered while the server says nothing more; the seconds the
    /// client waited.
    fn enter_in_silence(&mut self, state: ClientStateId) -> f64 {
        self.remote.borrow_mut().as_mut().unwrap().silent = true;
        self.pace.set(20.0);
        let start = self.clock.get();
        self.states.set_pending(state.raw());
        self.until("end of the entry", |g| {
            let link = g.cx.core.link.as_ref();
            link.is_none_or(|l| l.receiver.login.server_disconnected)
        });
        let waited = self.clock.get() - start;
        self.pace.set(1.0);
        waited
    }

    /// The error box that comes up dismissed, with its text.
    fn click_error(&mut self, what: &str) -> String {
        self.until(what, |g| error::find(g.ui()).is_some());
        let ui = self.ui();
        let id = error::find(ui).unwrap();
        let text = ui.widget::<error::NnError>(id).unwrap().text.unwrap();
        let text = ui.widget::<TextControlWidget>(text).unwrap();
        let text = String::from_utf16_lossy(text.text.text.text().unwrap_or_default());
        assert!(error::click_okay(ui, id));
        text
    }

    /// The error box of a connection's end dismissed.
    fn dismiss_error(&mut self, what: &str) -> String {
        let text = self.click_error(what);
        self.until("end of the connection", |g| g.cx.core.link.is_none());
        text
    }

    fn saved_logins(&self, paths: &UserPaths) -> LoginHistory {
        load(&paths.file(login_history::FILE_NAME))
            .unwrap()
            .map(|t| LoginHistory::from_toml(&t, &Plain).unwrap())
            .unwrap_or_default()
    }
}

/// The client at its main menu with a new player's files in a folder of
/// its own and `remote` in the address book.
fn run(name: &str, remote: Remote, test: impl FnOnce(&mut Game<'_, '_>, &UserPaths)) {
    run_on(name, Rc::new(RefCell::new(Some(remote))), test);
}

/// A client beside the others of `shared`, the server.
fn run_on(
    name: &str,
    shared: Rc<RefCell<Option<Remote>>>,
    test: impl FnOnce(&mut Game<'_, '_>, &UserPaths),
) {
    run_with(name, shared, None, test);
}

/// [`run_on`] with the interface's texts.
fn run_with(
    name: &str,
    shared: Rc<RefCell<Option<Remote>>>,
    texts: Option<Rc<TextCatalogs>>,
    test: impl FnOnce(&mut Game<'_, '_>, &UserPaths),
) {
    if !data_dir().join("INTERFACE").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    }
    let dir = std::env::temp_dir().join(format!("outpost-remote-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let paths = UserPaths::at(dir);
    let mut ui = Ui::new(Surface::new(1024, 768));
    let windows = texts.is_some();
    ui.catalogs = texts;
    ui.services = Box::new(DataFiles);
    ui.mesh_loader = Some(Box::new(NoMesh));
    boot_interface::register(&mut ui.factory);
    neuronet::register(&mut ui.factory);
    if windows {
        boot_interface::create(&mut ui);
    }

    // The client's game data is its in-process server's.
    let (data, address) = {
        let remote = shared.borrow();
        let remote = remote.as_ref().unwrap();
        let data = remote.logic.as_ref().map(|l| l.world.data_arc());
        (data, remote.host.borrow().local_address())
    };
    let data: Arc<GameData> = data.unwrap_or_default();
    let mut start = |_: &LocalServerRequest| {
        let (client, end) = loopback();
        let world = World::new(Arc::clone(&data), WorldConfig::default())
            .with_assets(Assets::new(data_dir()));
        Some((
            Box::new(LocalServer { world, end }) as Box<dyn Session>,
            client,
        ))
    };
    let request = LocalServerRequest {
        install_dir: ".".into(),
        user_data: ".".into(),
        seed: 0,
        oracle: false,
    };
    let pace = Rc::new(Cell::new(1.0));
    let token = format!("-s{address}");
    let server = Rc::clone(&shared);
    let clock = Rc::new(Cell::new(0.0));
    let (mut last, seconds, at) = (Instant::now(), Rc::clone(&clock), Rc::clone(&pace));
    let mut cx = ClientContext::new(
        ui,
        ClientTiming::new(ManualClock::new(Some(1000))),
        None,
        &mut start,
        request,
        Box::new(move || {
            // The client's waits inside a frame, with the server beside
            // them.
            if let Ok(mut remote) = server.try_borrow_mut()
                && let Some(remote) = &mut *remote
                && !remote.in_step
            {
                remote.pump();
            }
            seconds.set(seconds.get() + last.elapsed().as_secs_f64() * at.get());
            last = Instant::now();
            seconds.get()
        }),
    );
    let source = NetStatusSource::new(GAME_BUILD, neuron_client::net::ClientTiming::default());
    let (servers, notices) = ClientServers::<NetStatusSource>::open(
        paths.clone(),
        &[token],
        (LoginHistory::default(), Box::new(Plain)),
        TableLayouts::default(),
        source,
    );
    assert!(notices.is_empty(), "{notices:?}");
    cx.core.servers = Some(Rc::new(RefCell::new(servers)));
    let account = ClientAccount::new(AccountKeys::default(), paths.clone());
    cx.core.account = Some(Rc::new(RefCell::new(account)));
    let ini = fs::read(data_dir().join("../OutpostFrontier.ini")).unwrap();
    cx.core.hud_ini = game_app::hud::hud_ini(&ini, b".\\data");
    assert!(cx.core.hud_ini.is_some(), "the HUD's file");
    let mut states = client_states();
    states.enter(&mut cx, 6);
    let mut game = Game {
        states: &mut states,
        cx: &mut cx,
        frame: FrameState::default(),
        remote: shared,
        pace,
        clock,
    };
    test(&mut game, &paths);
    let _ = fs::remove_dir_all(paths.root());
}

/// Multiplayer from the main menu: the notice, a new player's account
/// page, then the server page.
fn to_the_server_page(game: &mut Game<'_, '_>) {
    game.until("main menu", |g| {
        g.find::<game_app::intro::type_select::TypeSelect>()
            .is_some()
    });
    game.click(4);
    if !game_app::intro::type_select::notice_accepted() {
        game.answer(prompt::PromptBox::Yes);
    }
    game.until("account page", |g| {
        g.find::<account_select::PageAccountSelect>().is_some()
    });
    game.click(account_select::CMD_SELECT_SERVER);
    game.until("server page", Game::on_server_page);
}

/// The text of a list, its references followed.
fn plain(list: &RenderDisplayList) -> String {
    list.nodes
        .iter()
        .map(|n| match n {
            RdlNode::Text(t) | RdlNode::TextPtr(t) => String::from_utf16_lossy(t),
            RdlNode::Ref(l) => plain(l),
            _ => String::new(),
        })
        .collect()
}

fn any_port() -> SocketAddr {
    SocketAddr::from(([127, 0, 0, 1], 0))
}

#[test]
fn a_new_player_joins_a_server_and_the_client_remembers_it() {
    let identity = ServerIdentity::generate().unwrap();
    let remote = Remote::start(any_port(), identity.clone(), "");
    run("join", remote, |game, paths| {
        to_the_server_page(game);
        assert!(game.cx.core.link.is_none(), "no connection yet");
        // The intro's scene goes on behind the page.
        game.cx.core.cinema.fade.set_immediate(0.0);
        game.cx.core.cinema.fade.set_target(1.0, 1.0);
        game.until("scene's fade", |g| g.cx.core.cinema.fade.level > 0.1);
        game.cx.core.cinema.fade.set_immediate(0.0);
        assert!(game.cx.core.link.is_none() && game.cx.core.session.is_none());
        game.choose_server();
        game.click(server_select::CMD_CONNECT);
        game.until("login", |g| {
            g.remote
                .borrow()
                .as_ref()
                .is_some_and(|r| r.logins.len() == 1)
        });
        game.leave_character_page();
        game.until("logout", |g| {
            g.remote.borrow().as_ref().is_some_and(|r| r.left == 1)
        });
        game.until("server page", Game::on_server_page);
        let name = game.remote.borrow().as_ref().unwrap().logins[0].clone();
        assert_eq!(name.len(), RAW_KEY_LEN);
        let account = game.cx.core.account.clone().unwrap();
        let bound = account.borrow().login_name();
        assert_eq!(name, bound.for_server(identity.fingerprint()));
        let logins = game.saved_logins(paths);
        let record = logins.records.get(&7).expect("the login is kept");
        assert_eq!(String::from_utf16_lossy(&record.account), name);
        assert!(record.time > 0);
        let book = fs::read_to_string(paths.file("servers.toml")).unwrap();
        assert!(book.contains(&identity.fingerprint().to_string()), "{book}");

        // Back in the main menu single player runs again.
        game.until("page at rest", |g| g.find::<UiFastTable>().is_some());
        game.click(server_select::CMD_MAIN_MENU);
        game.until("main menu", |g| {
            g.find::<game_app::intro::type_select::TypeSelect>()
                .is_some()
        });
        let session = game.cx.core.session.as_ref().expect("a server");
        assert!(session.single_player());
    });
}

#[test]
fn the_character_page_lists_sorts_and_deletes_the_players_characters() {
    let mut remote = Remote::start(any_port(), ServerIdentity::generate().unwrap(), "");
    remote.characters = [("Juni", 9), ("trent", 3), ("King", 5)]
        .map(|(name, rank)| CharacterRecord {
            character_id: name.as_bytes().to_vec(),
            name: name.encode_utf16().collect(),
            rank,
            ..CharacterRecord::default()
        })
        .to_vec();
    run("characters", remote, |game, _| {
        // The boxes' texts, by their ids.
        let mut texts = TextCatalog::new();
        for id in [0x738, 0x73b, 0x73c] {
            texts.add_string(id, wide(&format!("{id:x}"))).unwrap();
        }
        let mut catalogs = TextCatalogs::new();
        catalogs.register(Some(texts));
        game.ui().catalogs = Some(Rc::new(catalogs));
        to_the_server_page(game);
        game.choose_server();
        game.click(server_select::CMD_CONNECT);
        let page = game.character_page();
        let (names, motd) = game.characters(page);
        assert_eq!(names, ["Juni", "King", "trent"]);
        assert!(motd.ends_with("Fly safe"), "{motd:?}");

        // By rank, then turned round.
        let table = game.find::<UiFastTable>().unwrap();
        for order in [["trent", "King", "Juni"], ["Juni", "King", "trent"]] {
            let cell = 1;
            let press = ChildMessage::TableCellPress { from: table, cell };
            game.ui().send_child_message(page, &press);
            game.lists(page, &order);
        }

        // King selected and deleted: no first, then yes.
        game.ui().with_widget(table, (), |w, ui| {
            let t = w.as_any_mut().downcast_mut::<UiFastTable>().unwrap();
            t.select_row(ui, table, 2);
        });
        for (answer, left) in [(0, 3), (1, 2)] {
            game.click(char_select::CMD_DELETE);
            let confirm = neuronet::confirm::find(game.ui()).expect("the question");
            assert_eq!(game.ui().parent(confirm), Some(page));
            neuronet::confirm::click(game.ui(), confirm, answer == 1);
            game.until("answer", |g| {
                g.remote.borrow().as_ref().unwrap().characters.len() == left
                    && g.ui().capture().is_none()
            });
            let shown = game.characters(page).0;
            assert_eq!(shown.len(), left, "{shown:?}");
        }
        game.lists(page, &["Juni", "trent"]);
        let p = game.ui().widget::<PageCharacterSelect>(page).unwrap();
        assert_eq!(p.selected, None);

        // A new one: a name the server refuses keeps the page.
        let mode = |game: &mut Game, mode| {
            game.remote.borrow_mut().as_mut().unwrap().characters_mode = mode;
        };
        game.click(char_select::CMD_NEW);
        mode(game, Characters::CreateRefused);
        game.type_name("Nova");
        let text = game.click_error("refused name");
        assert_eq!(text, "738", "the name is in use");
        mode(game, Characters::Served);
        game.type_name("Nova");
        let page = game.character_page();
        // Still by rank.
        game.lists(page, &["Nova", "trent", "Juni"]);

        // Juni replaced (D1315). The old one that stays leaves nothing
        // created and leads back to the character page.
        game.click(char_select::CMD_NEW);
        mode(game, Characters::DeleteRefused);
        game.type_name("Juni");
        game.answer(prompt::PromptBox::Yes);
        let text = game.click_error("refused delete");
        assert_eq!(text, "73b", "the character was not destroyed");
        let page = game.character_page();
        game.lists(page, &["Nova", "trent", "Juni"]);

        // A new one refused after the delete: the player is told and still
        // on the page, where Juni is no name of his any more.
        game.click(char_select::CMD_NEW);
        mode(game, Characters::CreateRefused);
        game.type_name("Juni");
        game.answer(prompt::PromptBox::Yes);
        let text = game.click_error("refused name after the delete");
        assert_eq!(text, "738", "the name is in use");
        mode(game, Characters::Served);
        game.type_name("Juni");
        let page = game.character_page();
        game.lists(page, &["Nova", "Juni", "trent"]);

        // No answer after the delete: the player is told before the server
        // page.
        game.click(char_select::CMD_NEW);
        mode(game, Characters::CreateUnanswered);
        game.type_name("Juni");
        game.answer(prompt::PromptBox::Yes);
        game.pace.set(20.0);
        let text = game.click_error("no answer after the delete");
        assert_eq!(text, "73c", "no list of the characters");
        game.pace.set(1.0);
        game.until("server page after it", Game::on_server_page);
        mode(game, Characters::Served);
        game.choose_server();
        game.click(server_select::CMD_CONNECT);
        let page = game.character_page();
        game.lists(page, &["Nova", "trent"]);

        // Escape leaves the server at once.
        let left = game.remote.borrow().as_ref().unwrap().left;
        game.ui()
            .widget_mut::<PageCharacterSelect>(page)
            .unwrap()
            .on_event(0xf);
        game.until("logout", |g| {
            g.remote
                .borrow()
                .as_ref()
                .is_some_and(|r| r.left == left + 1)
        });
        game.until("server page", Game::on_server_page);

        // On the page again, and the server goes away.
        game.choose_server();
        game.click(server_select::CMD_CONNECT);
        game.character_page();
        game.lose_the_server();
    });
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

/// The save files of characters named `name` in the server's accounts.
fn saves_of(server: &Path, name: &str) -> Vec<(PathBuf, Vec<u8>)> {
    let file = format!("{}.fl", neuron_server::account::hashed_name(&wide(name)));
    let accounts = fs::read_dir(server.join("Accts/MultiPlayer")).unwrap();
    accounts
        .map(|a| a.unwrap().path().join(&file))
        .filter_map(|p| fs::read(&p).ok().map(|bytes| (p, bytes)))
        .collect()
}

#[test]
fn the_real_server_takes_the_clients_login() {
    if !data_dir().join("INTERFACE").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    }
    let server = std::env::temp_dir().join(format!("outpost-server-{}", std::process::id()));
    let _ = fs::remove_dir_all(&server);
    let remote = Remote::real(server.clone());
    run("real", remote, |game, paths| {
        to_the_server_page(game);
        for join in 0..2 {
            game.choose_server();
            game.click(server_select::CMD_CONNECT);
            game.until("player on the server", |g| {
                let remote = g.remote.borrow();
                let logic = &remote.as_ref().unwrap().logic;
                logic.as_ref().unwrap().logic.players.active_ids().count() == 1
            });
            game.until("saved login", |g| !g.saved_logins(paths).records.is_empty());
            let page = game.character_page();
            if join == 0 {
                assert!(game.characters(page).0.is_empty(), "a new account");
                game.create_character("Trent", &["Trent"]);
                game.create_character("Juni", &["Juni", "Trent"]);
                // The name of one there is already: No stays on the page,
                // Yes puts the new character in its place, through a
                // delete, as the server refuses a name in use.
                let saves = || saves_of(&server, "Juni");
                game.saves_written();
                let old = saves();
                let [(file, bytes)] = old.as_slice() else {
                    panic!("one Juni: {old:?}");
                };
                let mut played = bytes.clone();
                played.extend_from_slice(b"; played\n");
                fs::write(file, &played).unwrap();
                game.click(char_select::CMD_NEW);
                game.type_name("juni");
                game.answer(prompt::PromptBox::No);
                let page = game.find::<PageCharacterCreate>();
                assert!(page.is_some(), "still on the page");
                game.saves_written();
                assert_eq!(saves()[0].1, played, "No keeps the old one");
                game.type_name("juni");
                game.answer(prompt::PromptBox::Yes);
                let page = game.character_page();
                game.lists(page, &["juni", "Trent"]);
                game.saves_written();
                let new = saves();
                assert_eq!(new.len(), 1);
                assert!(!new[0].1.ends_with(b"; played\n"), "a new one");
                let remote = game.remote.borrow();
                let accounts = &remote.as_ref().unwrap().logic.as_ref().unwrap().logic;
                let id = accounts.accounts.find_by_character_name(&wide("JUNI"));
                assert!(id.is_some(), "found by its name");
            }
            let page = game.character_page();
            game.lists(page, &["juni", "Trent"]);
            if join == 1 {
                let table = game.find::<UiFastTable>().unwrap();
                game.ui().with_widget(table, (), |w, ui| {
                    let t = w.as_any_mut().downcast_mut::<UiFastTable>().unwrap();
                    t.select_row(ui, table, 2);
                });
                game.click(char_select::CMD_LOAD);
                game.until("base", |g| {
                    g.states.current() == Some(EnvironmentKind::Gameflow)
                });
                let mut frames = 0;
                game.until("base frames", |_| {
                    frames += 1;
                    frames > 100
                });
                let core = &game.cx.core;
                let link = core.link.as_ref().expect("still connected");
                assert_eq!(link.dropped, None);
                let base = link.receiver.login.selected.as_ref().unwrap().base_id;
                assert_eq!(core.location.current_base, base);
                assert_ne!(core.location.current_room, 0, "a room of the base");
                assert_eq!(game.states.current(), Some(EnvironmentKind::Gameflow));
                game.say("hello");
                // Into space.
                game.states.set_pending(ClientStateId::Space.raw());
                game.until("space", |g| {
                    g.states.current() == Some(EnvironmentKind::Space)
                });
                {
                    let core = &mut game.cx.core;
                    let link = core.link.as_ref().unwrap();
                    assert_eq!(link.dropped, None);
                    let player = link.receiver.player.character_id;
                    let world = core.session.as_mut().unwrap().world();
                    let ship = world.find(player).and_then(|h| world.get(h));
                    let ship = ship.expect("the player's ship in the client's world");
                    assert_eq!(ship.kind, ObjectKind::Ship);
                }
                let mut frames = 0;
                game.until("space frames", |_| {
                    frames += 1;
                    frames > 100
                });
                assert_eq!(game.states.current(), Some(EnvironmentKind::Space));
                game.compare_ships();
                game.change_sides();
                game.ask_for_the_best_path();
                game.trade();
                game.lose_the_trade_partner();
                game.open_a_panel_in_a_trade();
                // The server goes away: the player is told, and goes back
                // to the server page.
                game.lose_the_server();
                let core = &game.cx.core;
                let intro = create_id(core.intro_config.intro_base().as_bytes());
                assert_eq!(core.location.current_base, intro, "the base left");
                return;
            }
            game.leave_character_page();
            game.until("logout", |g| {
                g.remote
                    .borrow()
                    .as_ref()
                    .unwrap()
                    .host
                    .borrow()
                    .connection_count()
                    == 0
            });
            game.until("server page", Game::on_server_page);
            assert_eq!(error::find(game.ui()), None, "join {join}");
            game.until("page's list", |g| g.find::<UiFastTable>().is_some());
            game.click(server_select::CMD_REFRESH);
        }
        assert_eq!(game.saved_logins(paths).records.len(), 1, "one account");
    });
    let _ = fs::remove_dir_all(server);
}

/// A pump of the window that finds these keys pressed at every look.
fn pressing(keys: &'static [u32]) -> game_app::entry_wait::WaitPump {
    use neuron_client::input::keyboard::{KeyEvent, KeyEventKind, Modifiers, WM_KEYDOWN, WM_KEYUP};
    Box::new(move |wait| {
        for &key in keys {
            for message in [WM_KEYDOWN, WM_KEYUP] {
                assert!(wait.key(&KeyEvent {
                    kind: KeyEventKind::Key,
                    key,
                    down: message == WM_KEYDOWN,
                    repeat: false,
                    modifiers: Modifiers(0),
                    message,
                    wparam: key,
                    lparam: 0,
                }));
            }
        }
        game_app::entry_wait::Pumped::default()
    })
}

/// D1312: a server that stops answering while a base or space is entered.
/// Escape after five seconds, the end of the 60 and the server's own end
/// each lead back to the server page.
#[test]
fn an_entry_on_a_silent_server_leads_back_to_the_server_page() {
    const ESCAPE: u32 = 0x1b;
    if !data_dir().join("INTERFACE").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    }
    let server = std::env::temp_dir().join(format!("outpost-silent-{}", std::process::id()));
    let _ = fs::remove_dir_all(&server);
    run("entry", Remote::real(server.clone()), |game, _| {
        to_the_server_page(game);
        for (state, cancelled) in [
            (ClientStateId::Base, true),
            (ClientStateId::Space, true),
            (ClientStateId::Base, false),
            (ClientStateId::Space, false),
        ] {
            game.load_into_the_base();
            if state == ClientStateId::Space {
                game.stand_in_the_base();
            }
            // Any other key does nothing.
            let keys: &[u32] = if cancelled { &[ESCAPE] } else { &[0x41, 0x0d] };
            game.cx.core.entry_wait.pump = Some(pressing(keys));
            let waited = game.enter_in_silence(state);
            println!("{state:?}, cancelled {cancelled}: {waited:.1} s");
            let expected = if cancelled { 5.0..15.0 } else { 60.0..80.0 };
            assert!(expected.contains(&waited), "{state:?}: {waited} s");
            let current = match state {
                ClientStateId::Space => EnvironmentKind::Space,
                _ => EnvironmentKind::Gameflow,
            };
            assert_eq!(game.states.current(), Some(current));
            assert!(!game.cx.core.quit_posted);
            game.remote.borrow_mut().as_mut().unwrap().silent = false;
            game.back_to_the_server_page();
        }
        // The server ends in the middle of the wait.
        game.load_into_the_base();
        game.stand_in_the_base();
        let (remote, mut looks) = (Rc::clone(&game.remote), 0);
        game.cx.core.entry_wait.pump = Some(Box::new(move |_| {
            looks += 1;
            if looks == 5 {
                *remote.borrow_mut() = None;
            }
            game_app::entry_wait::Pumped::default()
        }));
        let waited = game.enter_in_silence(ClientStateId::Space);
        println!("lost: {waited:.1} s");
        assert!(waited < 60.0, "{waited} s");
        game.back_to_the_server_page();
    });
    let _ = fs::remove_dir_all(server);
}

/// Leaving a base on a server: the address book row goes to the character
/// page of the same server, the disconnect asks first, then leaves it.
#[test]
fn the_pause_menu_leaves_a_server() {
    if !data_dir().join("INTERFACE").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    }
    let server = std::env::temp_dir().join(format!("outpost-leave-{}", std::process::id()));
    let _ = fs::remove_dir_all(&server);
    run("leave", Remote::real(server.clone()), |game, _| {
        to_the_server_page(game);
        game.load_into_the_base();
        game.stand_in_the_base();
        for _ in 0..2 {
            game.pause_menu(1);
            let page = game.character_page();
            game.lists(page, &["Juni"]);
            assert_eq!(game.players(), 1, "still on the server");
            game.load_the_first();
        }
        for yes in [false, true] {
            game.pause_menu(2);
            let question = neuronet::confirm::find(game.ui()).expect("the question");
            neuronet::confirm::click(game.ui(), question, yes);
            if !yes {
                let mut frames = 0;
                game.until("frames", |_| {
                    frames += 1;
                    frames > 30
                });
                assert_eq!(game.states.current(), Some(EnvironmentKind::Gameflow));
                assert_eq!(game.players(), 1);
                let menu = neuronet::pause::find(game.ui()).expect("the menu stays");
                neuronet::pause::click_row(game.ui(), menu, 0);
            }
        }
        game.until("server page", Game::on_server_page);
        assert!(game.cx.core.link.is_none());
        assert_eq!(error::find(game.ui()), None, "no box");

        // Back at once with the same character, in the frame the page comes:
        // the server has let it go.
        game.load_into_the_base();
        game.stand_in_the_base();
        assert_eq!(error::find(game.ui()), None, "not in use any more");
        assert_eq!(game.players(), 1, "the old login is gone");
        game.pause_menu(2);
        let question = neuronet::confirm::find(game.ui()).expect("the question");
        neuronet::confirm::click(game.ui(), question, true);
        game.until("logout", |g| g.players() == 0);
        game.until("server page", Game::on_server_page);
    });
    let _ = fs::remove_dir_all(server);
}

/// PT188: another character through the address book starts with its own
/// map, and what it discovers reaches the server and its own file.
#[test]
fn another_character_does_not_keep_the_firsts_map() {
    if !data_dir().join("INTERFACE").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    }
    let server = std::env::temp_dir().join(format!("outpost-visits-{}", std::process::id()));
    let _ = fs::remove_dir_all(&server);
    run("visits", Remote::real(server.clone()), |game, _| {
        // The client's flags and the server's know the system.
        fn known(game: &Game, system: u32) -> (bool, bool) {
            let player = &game.cx.core.link.as_ref().unwrap().receiver.player;
            let remote = game.remote.borrow();
            let logic = remote.as_ref().unwrap().logic.as_ref().unwrap();
            let players = &logic.logic.players;
            let slot = players.get(players.active_ids().next().unwrap()).unwrap();
            let pending = slot.pending_visits.iter().any(|(id, _)| *id == system);
            (
                player.visited.contains_key(&system),
                pending || slot.visits.contains_key(&system),
            )
        }
        fn discover(game: &mut Game, system: u32) {
            assert_eq!(known(game, system), (false, false));
            let core = &mut game.cx.core;
            let world = core.session.as_mut().unwrap().world();
            let link = core.link.as_mut().unwrap();
            game_app::login::mark_system_visited(link, world, system);
            game.until("the visit at the server", |g| known(g, system).1);
            assert_eq!(known(game, system), (true, true));
        }
        to_the_server_page(game);
        game.load_into_the_base();
        game.stand_in_the_base();
        // A system the game's data does not mark, which nobody was in.
        let world = game.cx.core.session.as_mut().unwrap().world();
        let systems = &world.data().universe.systems;
        let open: Vec<u32> = systems
            .iter()
            .filter(|(_, s)| s.visit & 0x81 == 0)
            .map(|(&id, _)| id)
            .collect();
        let new = open
            .into_iter()
            .find(|&id| known(game, id) == (false, false));
        let system = new.expect("a system to discover");
        let marked = format!("visit = {system}, ");
        discover(game, system);
        let waypoints = &mut game
            .cx
            .core
            .link
            .as_mut()
            .unwrap()
            .receiver
            .player
            .waypoints;
        assert!(waypoints.add(neuron_core::math::Vector::default(), system, 0));

        game.pause_menu(1);
        game.character_page();
        let player = &game.cx.core.link.as_ref().unwrap().receiver.player;
        assert!(player.visited.is_empty(), "{:?}", player.visited);
        assert!(player.equipment.is_empty() && player.best_paths.paths.is_empty());
        assert_eq!((player.ship_arch, player.waypoints.count()), (0, 0));

        game.create_character("Trent", &["Juni", "Trent"]);
        game.load_row(2);
        discover(game, system);
        // Its own server's file, once it has left.
        game.pause_menu(1);
        game.character_page();
        game.leave_character_page();
        game.until("logout", |g| g.players() == 0);
        game.saves_written();
        let mut files = 0;
        let accounts = server.join("Accts").join("MultiPlayer");
        for account in fs::read_dir(&accounts).unwrap().flatten() {
            for file in fs::read_dir(account.path()).into_iter().flatten().flatten() {
                if file.path().extension().is_some_and(|e| e == "fl") {
                    let text = fs::read(file.path()).unwrap();
                    let text = String::from_utf8_lossy(&text).into_owned();
                    assert_eq!(text.matches(&marked).count(), 1, "{text}");
                    files += 1;
                }
            }
        }
        assert_eq!(files, 2, "both characters' files");
    });
    let _ = fs::remove_dir_all(server);
}

/// The player's death in space on a server: the mission log's three ways
/// on, of which the respawn leads back into the base.
#[test]
fn a_dead_player_respawns_on_the_server() {
    use game_app::neuronet::story_star::{self, NeuroNetStoryStar};
    use neuron_client::ui::tree::Property;
    if !data_dir().join("INTERFACE").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    }
    let server = std::env::temp_dir().join(format!("outpost-respawn-{}", std::process::id()));
    let _ = fs::remove_dir_all(&server);
    run("respawn", Remote::real(server.clone()), |game, _| {
        to_the_server_page(game);
        game.load_into_the_base();
        let mut solars = Vec::new();
        for (life, button) in [0, 0, 1, 2].into_iter().enumerate() {
            game.stand_in_the_base();
            let base = game.cx.core.location.current_base;
            game.states.set_pending(ClientStateId::Space.raw());
            game.until("space", |g| {
                g.states.current() == Some(EnvironmentKind::Space)
            });
            let mut frames = 0;
            game.until("flight", |_| {
                frames += 1;
                frames > 60
            });
            // PT130: the client's own world left the system with the life
            // before, so its solars are there once.
            solars.push(game.solars());
            assert_eq!(solars[life], solars[0], "life {life}");
            let id = game
                .cx
                .core
                .link
                .as_ref()
                .unwrap()
                .receiver
                .player
                .character_id;
            {
                let mut remote = game.remote.borrow_mut();
                let logic = remote.as_mut().unwrap().logic.as_mut().unwrap();
                let mut cx = logic.cx();
                let ship = cx.world.find(id).expect("the ship on the server");
                game_logic::world::destroy_object(&mut cx, ship, 1, 0);
            }
            game.until("the mission log", |g| {
                let log = g.ui().find_by_name(story_star::CLASS);
                log.and_then(|l| g.ui().widget::<NeuroNetStoryStar>(l))
                    .is_some_and(|l| l.main_menu_button.is_some())
            });
            let log = game.ui().find_by_name(story_star::CLASS).unwrap();
            let window = game.ui().widget::<NeuroNetStoryStar>(log).unwrap();
            assert!(window.load_autosave_button.is_none(), "single player's");
            let from = window.multiplayer_buttons[button].expect("the button");
            let click = Property::FromChild {
                msg: 0x26,
                from,
                value: 0,
            };
            game.ui().property(log, click);
            match button {
                0 => {
                    game.until("base again", |g| {
                        g.states.current() == Some(EnvironmentKind::Gameflow)
                    });
                    game.stand_in_the_base();
                    assert_eq!(game.cx.core.location.current_base, base, "life {life}");
                    assert_eq!(game.players(), 1);
                }
                1 => {
                    let page = game.character_page();
                    game.lists(page, &["Juni"]);
                    game.load_the_first();
                }
                _ => {
                    game.until("server page", Game::on_server_page);
                    game.until("logout", |g| g.players() == 0);
                }
            }
        }
    });
    let _ = fs::remove_dir_all(server);
}

/// The asteroid fields' rocks in a client's own world, with their places and
/// radii, in every system it has, and how many records it has of them.
fn rocks(g: &mut Game<'_, '_>) -> (Vec<(u32, Vector, f32)>, usize) {
    let core = &mut g.cx.core;
    let world = core.session.as_mut().unwrap().world();
    let systems: Vec<u32> = world.data().universe.systems.keys().copied().collect();
    let rocks = systems
        .into_iter()
        .flat_map(|s| world.objects_in(s))
        .filter_map(|h| Some((h, world.get(h)?)))
        .filter(|(_, o)| o.kind == ObjectKind::Asteroid)
        .map(|(h, o)| (o.simple.id, o.engine.position, world.physical_radius_r(h).0))
        .collect();
    let objects = &core.link.as_ref().unwrap().receiver.objects;
    let records = objects.bucket(ClientObjectKind::Asteroid).count();
    (rocks, records)
}

/// The player's ship moved in its own client, which the server follows.
fn put(g: &mut Game<'_, '_>, at: Vector, velocity: Vector) {
    let id = g.ship();
    let world = g.cx.core.session.as_mut().unwrap().world();
    let ship = world.find(id).unwrap();
    world.beam_object(ship, at, Matrix::IDENTITY);
    world.add_to_velocity(ship, velocity);
}

/// PT242: on a server the client makes the asteroid fields' rocks in its own
/// world, about every ship it knows. The player's ship hits one, which the
/// server books once, and they go with the system.
#[test]
fn a_player_on_a_server_meets_the_asteroids() {
    if !data_dir().join("INTERFACE").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    }
    let server = std::env::temp_dir().join(format!("outpost-rocks-{}", std::process::id()));
    let _ = fs::remove_dir_all(&server);
    run("rocks", Remote::real(server.clone()), |game, _| {
        to_the_server_page(game);
        game.load_into_the_base();
        game.stand_in_the_base();
        game.states.set_pending(ClientStateId::Space.raw());
        game.until("space", |g| {
            g.states.current() == Some(EnvironmentKind::Space)
        });
        game.frames(200);
        assert!(rocks(game).0.is_empty(), "none at the base");
        let id = game.ship();
        let zone = create_id(b"Zone_he01_Detroit_high_density_debris");
        let centre = {
            let world = game.cx.core.session.as_ref().unwrap().world_ref();
            world.data().universe.zones[&zone].pos
        };
        put(game, centre, Vector::ZERO);
        game.until("rocks", |g| !rocks(g).0.is_empty());
        let (there, records) = rocks(game);
        println!("{} rocks", there.len());
        assert_eq!(there.len(), records, "each has its record");
        // The server's ship came along and has the same rocks.
        let booked = |g: &Game<'_, '_>| {
            let remote = g.remote.borrow();
            let logic = remote.as_ref().unwrap().logic.as_ref().unwrap();
            let ship = logic.world.get(logic.world.find(id).unwrap()).unwrap();
            let (_, shield, _) = shield_of(&logic.world, id);
            let far = there
                .iter()
                .filter(|r| logic.world.find_field_rock(r.0).is_none())
                .count();
            (ship.engine.position, shield, far)
        };
        game.until("the server's rocks", |g| booked(g).2 == 0);

        // Into the nearest.
        let away = |a: Vector| {
            let [x, y, z] = [a.x - centre.x, a.y - centre.y, a.z - centre.z];
            x * x + y * y + z * z
        };
        let near = there.iter().min_by(|a, b| away(a.1).total_cmp(&away(b.1)));
        let &(rock, at, radius) = near.expect("a rock");
        let full = booked(game).1;
        let from = Vector::new(at.x, at.y, at.z + radius + 60.0);
        put(game, from, Vector::new(0.0, 0.0, -150.0));
        game.until("the hit", |g| booked(g).1 < full);
        println!("rock {rock:#x}: the shield {full} to {}", booked(game).1);
        game.until("the client's own hit", |g| {
            shield_of(g.cx.core.session.as_ref().unwrap().world_ref(), id).1 < full
        });

        // The ship lost: base again, and the rocks gone.
        {
            let mut remote = game.remote.borrow_mut();
            let logic = remote.as_mut().unwrap().logic.as_mut().unwrap();
            let mut cx = logic.cx();
            let ship = cx.world.find(id).expect("the ship on the server");
            game_logic::world::destroy_object(&mut cx, ship, 1, 0);
        }
        game.respawn();
        assert_eq!(rocks(game), (Vec::new(), 0));
    });
    let _ = fs::remove_dir_all(server);
}

/// D1312: the window closed during an entry's wait ends the game.
/// A ship's shield: its hit points and whether it is up.
fn shield_of(world: &World, id: u32) -> (SubObjId, f32, bool) {
    let ship = world.find(id).expect("the ship");
    let equipped = world.get(ship).unwrap().equipped.as_deref().unwrap();
    let mut shields = equipped.equipment.iter().filter_map(|e| match &e.kind {
        EquipKind::Shield(s) => Some((e.id, s.hit_pts, s.online)),
        _ => None,
    });
    shields.next().expect("a shield")
}

/// PT131: the client's own world has the frame's time in multiplayer too
/// (`Timing::UpdateGlobalTime`, one clock per process), which the shield's
/// generator and its rebuild time read. A shield that was hit fills again on
/// the client as on the server, and one that went down comes back. Hits on
/// the hull meanwhile show on the client too.
#[test]
fn a_clients_shield_recovers_as_the_servers_does() {
    if !data_dir().join("INTERFACE").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    }
    let server = std::env::temp_dir().join(format!("outpost-shield-{}", std::process::id()));
    let _ = fs::remove_dir_all(&server);
    run("shield", Remote::real(server.clone()), |game, _| {
        to_the_server_page(game);
        game.load_into_the_base();
        game.stand_in_the_base();
        game.states.set_pending(ClientStateId::Space.raw());
        game.until("space", |g| {
            g.states.current() == Some(EnvironmentKind::Space)
        });
        // Out of the ring, where nothing hits the ship.
        game.frames(200);
        let link = game.cx.core.link.as_ref().unwrap();
        let id = link.receiver.player.character_id;
        let client = |g: &Game<'_, '_>| {
            let session = g.cx.core.session.as_ref().unwrap();
            let (_, hit_pts, online) = shield_of(session.world_ref(), id);
            (hit_pts, online)
        };
        let server = |g: &Game<'_, '_>| {
            let remote = g.remote.borrow();
            let logic = remote.as_ref().unwrap().logic.as_ref().unwrap();
            let (_, hit_pts, online) = shield_of(&logic.world, id);
            (hit_pts, online)
        };
        // Shots at the shield, or at the hull (sub-object 1).
        let hit = |g: &Game<'_, '_>, count: usize, at_hull: bool| {
            let mut remote = g.remote.borrow_mut();
            let logic = remote.as_mut().unwrap().logic.as_mut().unwrap();
            let (shield, _, _) = shield_of(&logic.world, id);
            let mut cx = logic.cx();
            let ship = cx.world.get(cx.world.find(id).unwrap()).unwrap();
            let (system, position) = (ship.physical.system, ship.engine.position);
            for _ in 0..count {
                let hit = MunitionHit {
                    munition: create_id(b"li_gun01_mark01_ammo"),
                    shooter: 0,
                    object: id,
                    sub_obj: if at_hull { 1 } else { shield },
                    position,
                };
                munition_collision(&mut cx, system, &hit);
            }
        };
        let full = client(game);
        assert_eq!((full, full.1), (server(game), true));

        hit(game, 6, false);
        game.until("the hit", |g| client(g).0 < full.0);
        assert!(client(game).1, "the shield holds");
        game.until("the server's full shield", |g| server(g) == full);
        game.until("the client's full shield", |g| client(g) == full);

        hit(game, 100, false);
        assert!(!server(game).1, "the server's shield is down");
        game.until("the client's shield down", |g| !client(g).1);
        // The hull takes the next shots, on both sides.
        let hull = |world: &World| {
            let ship = world.find(id).expect("the ship");
            world.get(ship).unwrap().simple.relative_health()
        };
        let own = |g: &Game<'_, '_>| hull(g.cx.core.session.as_ref().unwrap().world_ref());
        let booked = |g: &Game<'_, '_>| {
            let remote = g.remote.borrow();
            hull(&remote.as_ref().unwrap().logic.as_ref().unwrap().world)
        };
        assert_eq!((own(game), booked(game)), (1.0, 1.0));
        hit(game, 10, true);
        assert!((0.5..0.95).contains(&booked(game)), "{}", booked(game));
        game.until("the client's hull hit", |g| own(g) == booked(g));
        game.until("the server's shield up", |g| server(g).1);
        game.until("the client's shield up", |g| client(g).1);
    });
    let _ = fs::remove_dir_all(server);
}

#[test]
fn a_window_closed_during_an_entry_ends_the_game() {
    if !data_dir().join("INTERFACE").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    }
    let server = std::env::temp_dir().join(format!("outpost-closed-{}", std::process::id()));
    let _ = fs::remove_dir_all(&server);
    run("closed", Remote::real(server.clone()), |game, _| {
        to_the_server_page(game);
        game.load_into_the_base();
        game.stand_in_the_base();
        assert!(!game.cx.core.quit_posted);
        let looks = Rc::new(Cell::new(0));
        let count = Rc::clone(&looks);
        game.cx.core.entry_wait.pump = Some(Box::new(move |_| {
            count.set(count.get() + 1);
            game_app::entry_wait::Pumped {
                events: vec![neuron_client::window::WindowEvent::CloseRequested],
                quit: false,
            }
        }));
        game.enter_in_silence(ClientStateId::Space);
        assert_eq!(looks.get(), 1, "the wait ends at once");
        assert!(game.cx.core.quit_posted, "the client's loop ends");
    });
    let _ = fs::remove_dir_all(server);
}

#[test]
fn a_wrong_password_and_a_refused_login_leave_the_player_at_the_server_page() {
    let remote = Remote::start(any_port(), ServerIdentity::generate().unwrap(), "s3cret");
    run("password", remote, |game, paths| {
        to_the_server_page(game);
        let connect = |game: &mut Game<'_, '_>, password: &str| {
            game.choose_server();
            game.click(server_select::CMD_CONNECT);
            game.until("password prompt", |g| prompt::find(g.ui()).is_some());
            let id = prompt::find(game.ui()).unwrap();
            let edit = game.ui().widget::<prompt::NnPrompt>(id).unwrap().edit;
            let text: Vec<u16> = password.encode_utf16().collect();
            game.ui()
                .widget_mut::<RichTextEditWin>(edit.unwrap())
                .unwrap()
                .set_text(&text, None);
            prompt::click(game.ui(), id, prompt::PromptBox::Yes);
        };
        connect(game, "wrong");
        game.dismiss_error("box for the wrong password");
        assert!(game.on_server_page());
        assert!(game.remote.borrow().as_ref().unwrap().logins.is_empty());

        // The right one, but the server does not take the login.
        game.remote.borrow_mut().as_mut().unwrap().status = 1;
        connect(game, "s3cret");
        game.dismiss_error("box for the refused login");
        game.until("server page", Game::on_server_page);
        assert_eq!(game.remote.borrow().as_ref().unwrap().logins.len(), 1);
        assert!(game.saved_logins(paths).records.is_empty());
    });
}

#[test]
fn the_wait_for_a_silent_server_shows_its_window_and_can_be_cancelled() {
    let remote = Remote::start(any_port(), ServerIdentity::generate().unwrap(), "");
    let address = remote.host.borrow().local_address();
    run("silent", remote, |game, _| {
        to_the_server_page(game);
        game.choose_server();
        *game.remote.borrow_mut() = None;
        // Something is at the address and says nothing.
        let silent = std::net::UdpSocket::bind(address).unwrap();
        game.pace.set(20.0);
        game.click(server_select::CMD_CONNECT);
        game.until("blocked interface", |g| {
            let blocking = network_operation::BLOCKING_CLASS;
            g.ui().find_by_class_name(blocking).is_some()
        });
        assert_eq!(network_operation::find(game.ui()), None);
        game.until("window of the wait", |g| {
            network_operation::find(g.ui()).is_some()
        });
        let window = network_operation::find(game.ui()).unwrap();
        assert_eq!(game.ui().capture(), Some(window));
        assert!(network_operation::on_event(game.ui(), window, 0xf));
        game.dismiss_error("box for the failed connect");
        assert!(game.on_server_page());
        assert_eq!(game.ui().capture(), None);
        drop(silent);
    });
}

#[test]
fn a_server_that_goes_away_or_changes_its_certificate_is_not_joined() {
    let identity = ServerIdentity::generate().unwrap();
    let remote = Remote::start(any_port(), identity.clone(), "");
    let address = remote.host.borrow().local_address();
    run("certificate", remote, |game, paths| {
        to_the_server_page(game);
        game.choose_server();
        // Another server at the address once the status is known; the first
        // join would take it, so join the first one before.
        game.click(server_select::CMD_CONNECT);
        game.leave_character_page();
        game.until("logout", |g| {
            g.remote.borrow().as_ref().is_some_and(|r| r.left == 1)
        });
        game.until("server page", Game::on_server_page);
        game.choose_server();
        *game.remote.borrow_mut() = None;
        let again = Some(Remote::start(
            address,
            ServerIdentity::generate().unwrap(),
            "",
        ));
        *game.remote.borrow_mut() = again;
        game.click(server_select::CMD_CONNECT);
        let warning = game.dismiss_error("warning");
        assert_eq!(warning, game_app::remote::CERTIFICATE_CHANGED);
        // The first certificate stays the one the client accepts, and the
        // new server heard of no player.
        let book = fs::read_to_string(paths.file("servers.toml")).unwrap();
        assert!(book.contains(&identity.fingerprint().to_string()), "{book}");
        let remote = Rc::clone(&game.remote);
        let remote = remote.borrow();
        let remote = remote.as_ref().unwrap();
        assert_eq!(remote.host.borrow().connection_count(), 0);
        assert_eq!(remote.left, 0, "nobody was admitted");
        assert!(game.on_server_page());
        assert!(game.remote.borrow().as_ref().unwrap().logins.is_empty());
    });
}

/// Frames of two clients, their server's between them, until `done`; at
/// most `limit` of them.
fn both(
    a: &mut Game<'_, '_>,
    b: &mut Game<'_, '_>,
    what: &str,
    limit: u32,
    mut done: impl FnMut(&mut Game<'_, '_>, &mut Game<'_, '_>) -> bool,
) {
    let in_step = |a: &Game<'_, '_>, on| a.remote.borrow_mut().as_mut().unwrap().in_step = on;
    in_step(a, true);
    for _ in 0..limit {
        if done(a, b) {
            in_step(a, false);
            return;
        }
        a.remote.borrow_mut().as_mut().unwrap().pump();
        a.tick();
        b.tick();
        std::thread::sleep(Duration::from_millis(1));
    }
    let does = (a.behavior(), b.behavior());
    panic!("no {what} in {limit} frames: {does:?}");
}

/// Two players on the server: Ann comes to Bob's ship and invites him to a
/// group, flies in formation with him to the trade lane, and both go through
/// it, at whose end each sees the other. (The jump to another system is in
/// Gate G6.2's second session, `g6_real_clients_together.rs`.)
#[test]
fn two_players_fly_together_through_a_lane() {
    const GO: &str = "USER_MANEUVER_GOTO";
    const DOCK: &str = "USER_MANEUVER_DOCK";
    /// `BEHAVIOR_FORMATION`.
    const FORMATION: i32 = 10;
    if !data_dir().join("INTERFACE").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    }
    let server = std::env::temp_dir().join(format!("outpost-together-{}", std::process::id()));
    let _ = fs::remove_dir_all(&server);
    let enter = |g: &mut Game<'_, '_>, name: &str| {
        to_the_server_page(g);
        g.load_into_the_base_as(name);
        g.stand_in_the_base();
        g.states.set_pending(ClientStateId::Space.raw());
        g.until("space", |g| {
            g.states.current() == Some(EnvironmentKind::Space)
        });
    };
    // The lane beside the base, and a ring near its other end.
    let entrance = create_id(b"he01_Trade_Lane_Ring_146");
    let beyond = create_id(b"he01_Trade_Lane_Ring_16");
    // No traffic and no pirates: a lane whose ring they shoot puts its ships
    // out half way (`LaneAction::do_simulation_controller`).
    let install = real_clients::install_dir(&server, false);
    run(
        "ann",
        Remote::real_in(install, server.clone(), 1),
        |ann, _| {
            enter(ann, "Ann");
            let shared = Rc::clone(&ann.remote);
            run_on("bob", shared, |bob, _| {
                enter(bob, "Bob");
                // Out of the ring, then to a stop: a ship that moves refuses
                // the way to it (`GotoBehavior::evaluate`).
                let wait = |ann: &mut Game<'_, '_>, bob: &mut Game<'_, '_>, count: u32| {
                    let mut left = count;
                    both(ann, bob, "wait", count + 1, |_, _| {
                        left = left.wrapping_sub(1);
                        left == 0
                    });
                };
                wait(ann, bob, 300);
                let throttle = game_app::keymap::nickname_id(b"USER_DEC_THROTTLE");
                for down in [true, false] {
                    let events = [&ann.cx.core.events, &bob.cx.core.events].map(Rc::clone);
                    for (g, events) in [ann.ui(), bob.ui()].into_iter().zip(events) {
                        events.borrow_mut().record.down = down;
                        assert!(dispatch(g, &events, throttle, 1));
                    }
                    wait(ann, bob, 100);
                }
                let (a, b) = (ann.ship(), bob.ship());
                ann.order(b, GO);
                wait(ann, bob, 2);
                both(ann, bob, "way to Bob", 900, |ann, bob| {
                    let near = |d: Option<f32>| d.is_some_and(|d| d < 150.0);
                    near(ann.distance(b)) && near(bob.distance(a))
                });

                ann.press("USER_GROUP_INVITE");
                let chat = Rc::clone(&bob.cx.core.chat);
                both(ann, bob, "invitation", 90, |_, _| {
                    !chat.borrow().requests.is_empty()
                });
                assert!(chat.borrow_mut().answer_request(true));
                both(ann, bob, "group", 90, |ann, bob| {
                    let in_group = |g: &Game<'_, '_>| !g.cx.core.chat.borrow().group.is_empty();
                    in_group(ann) && in_group(bob)
                });
                ann.press("USER_MANEUVER_FORMATION");
                both(ann, bob, "formation", 90, |ann, _| {
                    ann.behavior() == Some(FORMATION)
                });
                bob.order(entrance, GO);
                both(ann, bob, "lane's ring", 1200, |ann, bob| {
                    let near = |g: &Game<'_, '_>| g.distance(entrance).is_some_and(|d| d < 1500.0);
                    near(ann) && near(bob)
                });
                assert_eq!(ann.behavior(), Some(FORMATION));
                assert!(ann.distance(b).unwrap() < 250.0, "{:?}", ann.distance(b));

                ann.order(entrance, DOCK);
                bob.order(entrance, DOCK);
                both(ann, bob, "end of the lane", 1500, |ann, bob| {
                    let there = |g: &Game<'_, '_>| g.distance(beyond).is_some_and(|d| d < 2700.0);
                    there(ann) && there(bob)
                });
                both(ann, bob, "sight of each other", 150, |ann, bob| {
                    let near = |d: Option<f32>| d.is_some_and(|d| d < 1000.0);
                    near(ann.distance(b)) && near(bob.distance(a))
                });
            });
        },
    );
    let _ = fs::remove_dir_all(server);
}

/// The money of the game's player on the server.
fn purse(game: &Game<'_, '_>) -> i32 {
    let link = game.cx.core.link.as_ref().unwrap();
    let remote = game.remote.borrow();
    let logic = &remote.as_ref().unwrap().logic.as_ref().unwrap().logic;
    let id = link.receiver.login.connection_id;
    logic.players.get(id).unwrap().cash
}

/// The calls the client's receiver logged since [`start_log`] with all of
/// `parts`.
fn heard(game: &Game<'_, '_>, parts: &[&str]) -> usize {
    let log = &game.cx.core.link.as_ref().unwrap().receiver.log;
    let lines = log.as_ref().unwrap().lines().iter();
    lines
        .filter(|l| parts.iter().all(|p| l.contains(p)))
        .count()
}

fn start_log(game: &mut Game<'_, '_>) {
    let receiver = &mut game.cx.core.link.as_mut().unwrap().receiver;
    receiver.log = Some(game_app::oracle::iclient::IClientLog::new());
}

/// What the first waypoint of the job's route says (its text's id), marks
/// (the object, when it names one) and where it is.
fn route(g: &Game<'_, '_>) -> Option<(u32, Option<u32>, Vector)> {
    let player = &g.cx.core.link.as_ref().unwrap().receiver.player;
    let path = player.best_paths.paths.values().next()?;
    let marker = &path.waypoints.first()?.marker;
    let mut object = None;
    let mut at = None;
    for value in &marker.values {
        match value {
            FmtValue::Value { tag, value, .. } if *tag == TAG_REP_INSTANCE => {
                object = Some(*value);
            }
            FmtValue::NavMarker { data, .. } => {
                at = Some(Vector::new(
                    f32::from_bits(data[2]),
                    f32::from_bits(data[3]),
                    f32::from_bits(data[4]),
                ));
            }
            _ => {}
        }
    }
    Some((marker.mad_lib_id, object, at?))
}

/// The player flies the job's route as its texts say: to the waypoint in the
/// contact list by "Go To", and at a trade lane's marked ring by "Dock".
fn follow(g: &mut Game<'_, '_>) {
    /// The text of a waypoint with nothing to dock with.
    const WAYPOINT: u32 = 1;
    let Some((text, object, at)) = route(g) else {
        return;
    };
    // Whatever the ship does goes on.
    if g.behavior() != Some(19) {
        return;
    }
    let world = g.cx.core.session.as_ref().unwrap().world_ref();
    let p = world.find(g.ship()).and_then(|h| world.get(h));
    let p = p.expect("the ship").engine.position;
    let far = ((p.x - at.x).powi(2) + (p.y - at.y).powi(2) + (p.z - at.z).powi(2)).sqrt();
    match object {
        Some(ring) if text != WAYPOINT && far < 2000.0 => g.order(ring, "USER_MANEUVER_DOCK"),
        _ if far > 500.0 => {
            let list = g.ui().find_by_name(contact_list::NAME).unwrap();
            let list = g.ui().widget_mut::<contact_list::HudContactList>(list);
            list.unwrap().pending_waypoints.push((3, 0));
            g.press("USER_MANEUVER_GOTO");
        }
        _ => {}
    }
}

/// The ship docks with a lane's ring, a gate or a hole, whatever its contact
/// list has.
fn dock(g: &mut Game<'_, '_>, object: u32) {
    let id = g.ship();
    let world = g.cx.core.session.as_mut().unwrap().world();
    let ship = world.find(id).unwrap();
    let order = DockOp {
        dock_object: object,
        ..DockOp::default()
    };
    world.submit_directive(ship, &DirectiveOp::Dock(order));
}

fn in_system(g: &Game<'_, '_>, system: u32) -> bool {
    let world = g.cx.core.session.as_ref().unwrap().world_ref();
    let ship = world.find(g.ship()).and_then(|h| world.get(h));
    ship.is_some_and(|o| o.physical.system == system)
}

/// How far the server's copy of the player's ship is from the client's.
fn lag(game: &Game<'_, '_>) -> f32 {
    let at = |world: &World| {
        let ship = world.find(game.ship()).expect("the ship");
        world.get(ship).unwrap().engine.position
    };
    let own = at(game.cx.core.session.as_ref().unwrap().world_ref());
    let remote = game.remote.borrow();
    let server = at(&remote.as_ref().unwrap().logic.as_ref().unwrap().world);
    let [x, y, z] = [own.x - server.x, own.y - server.y, own.z - server.z];
    (x * x + y * y + z * z).sqrt()
}

/// What the server's job has made so far: each object with whether it is a
/// ship and its record's state (2 alive, 3 destroyed). `None` when there is
/// no job.
fn made(game: &Game<'_, '_>) -> Option<BTreeMap<u32, (bool, i32)>> {
    let remote = game.remote.borrow();
    let logic = &remote.as_ref().unwrap().logic.as_ref().unwrap().logic;
    let mission = logic.content.instances.values().find_map(|i| match i {
        Instance::RandomMission(r) => Some(r),
        _ => None,
    })?;
    let mut made = BTreeMap::new();
    for machine in mission.machines.values() {
        let (ships, records) = match &machine.kind {
            MachineKind::Ships(s) => (true, &s.records),
            MachineKind::Solars(s) => (false, &s.records),
            _ => continue,
        };
        let there = records.iter().filter(|r| r.object != 0);
        made.extend(there.map(|r| (r.object, (ships, r.state))));
    }
    Some(made)
}

/// The client reports three hits of the player's guns on `target`, when it
/// has the object.
fn shoot(game: &mut Game<'_, '_>, target: u32) {
    let world = game.cx.core.session.as_ref().unwrap().world_ref();
    let Some(o) = world.find(target).and_then(|h| world.get(h)) else {
        return;
    };
    let p = o.engine.position;
    let hit = MunCollision {
        field_00: create_id(b"li_gun01_mark01_ammo"),
        field_04: game.ship(),
        object_id: target,
        field_0c: 1,
        hit_position: [p.x, p.y, p.z],
    };
    let link = game.cx.core.link.as_mut().unwrap();
    for _ in 0..3 {
        link.send(ToServer::Client(ClientMessage::MunCollision(hit.clone())));
    }
}

/// A job of the board, from the window to the money: a group of two takes it
/// at a base, flies there and destroys everything it finds, ships and weapon
/// platforms (PT278). Both players hear of the success and get their share
/// (`FMissionObject::OnMissionSucceed`: the reward over the group's size),
/// nothing of the job is left on the server or a client, and the
/// money is still there after the next login.
///
/// The job is the first of `class` that the server offers with this random
/// `seed`. With `away` Bob is in he03 when Ann takes it: his route begins
/// there and leads through the jump gate.
fn fly_a_job(name: &str, seed: u32, class: u32, away: bool) {
    /// The money of a new character.
    const START: i32 = 2000;
    if !data_dir().join("INTERFACE").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    }
    let server = std::env::temp_dir().join(format!("outpost-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&server);
    let enter = |g: &mut Game<'_, '_>, name: &str| {
        to_the_server_page(g);
        g.load_into_the_base_as(name);
        g.stand_in_the_base();
    };
    let wait = |ann: &mut Game<'_, '_>, bob: &mut Game<'_, '_>, count: u32| {
        let mut left = count;
        both(ann, bob, "wait", count + 1, |_, _| {
            left = left.wrapping_sub(1);
            left == 0
        });
    };
    let launch = |g: &mut Game<'_, '_>| {
        g.states.set_pending(ClientStateId::Space.raw());
        g.until("space", |g| {
            g.states.current() == Some(EnvironmentKind::Space)
        });
    };
    // A ship set `up` above `at` and then down beside it: the server's copy
    // flies the whole way, and the straight one can lead through a planet.
    let set = |g: &mut Game<'_, '_>, at: Vector, up: f32| {
        put(g, Vector::new(at.x, at.y + up, at.z + 2000.0), Vector::ZERO);
    };
    let (he01, he03) = (create_id(b"he01"), create_id(b"he03"));
    let install = real_clients::install_dir(&server, false);
    let remote = Remote::real_in(install, server.clone(), seed);
    run("ann", remote, |ann, _| {
        enter(ann, "Ann");
        let shared = Rc::clone(&ann.remote);
        run_on("bob", shared, |bob, _| {
            enter(bob, "Bob");
            if away {
                launch(bob);
                wait(ann, bob, 300);
                let hole = create_id(b"he01_to_he03_hole");
                let at = {
                    let world = bob.cx.core.session.as_ref().unwrap().world_ref();
                    let hole = world.find(hole).expect("the hole");
                    world.get(hole).unwrap().engine.position
                };
                for up in [40_000.0, 0.0] {
                    set(bob, at, up);
                    wait(ann, bob, 90);
                }
                dock(bob, hole);
                both(ann, bob, "he03", 2000, |_, bob| in_system(bob, he03));
                wait(ann, bob, 300);
            }
            ann.type_line("/invite Bob");
            let chat = Rc::clone(&bob.cx.core.chat);
            both(ann, bob, "invitation", 90, |_, _| {
                !chat.borrow().requests.is_empty()
            });
            assert!(chat.borrow_mut().answer_request(true));
            both(ann, bob, "group", 90, |ann, bob| {
                let in_group = |g: &Game<'_, '_>| !g.cx.core.chat.borrow().group.is_empty();
                in_group(ann) && in_group(bob)
            });

            // The board with what the server offers at the base. (The bar's
            // scene, whose hotspot opens it, needs a renderer.)
            let base = ann.cx.core.location.current_base;
            let input = |ann: &Game<'_, '_>| {
                let location = &ann.cx.core.link.as_ref().unwrap().receiver.location;
                let offers = &location.base(base)?.mission_offers;
                offers.complete.then(|| MissionVendorInput {
                    offers: offers.values().cloned().collect(),
                    ship_arch_id: 1,
                    no_missions_reason: location.vendor_why_empty,
                })
            };
            both(ann, bob, "offers", 900, |ann, _| input(ann).is_some());
            let offers = input(ann).unwrap();
            let board = mission_vendor::open(ann.ui(), offers).expect("the board");
            let window = ann.ui().widget::<NnMissionVendor>(board).unwrap();
            let mut rows = window.offers.iter();
            let row = rows.position(|o| o.mission_class == class);
            let row = row.expect("such a job");
            // The field the window's reward line shows.
            let reward = window.offers[row].icon_texture_id as i32;
            let summary = window.summary_boxes[row].expect("on the first page");
            let accept = window.accept_button.unwrap();
            for from in [summary, accept] {
                let click = Property::FromChild {
                    msg: 0x26,
                    from,
                    value: 0,
                };
                ann.ui().property(board, click);
            }
            both(ann, bob, "answer", 300, |ann, _| {
                let ui = &ann.cx.interface;
                ui.find_by_class_name(mission_vendor::CLASS).is_none()
            });
            let given = |g: &Game<'_, '_>| {
                let receiver = &g.cx.core.link.as_ref().unwrap().receiver;
                !receiver.player.best_paths.paths.is_empty()
            };
            both(ann, bob, "objectives", 90, |ann, bob| {
                given(ann) && given(bob)
            });
            assert_eq!((purse(ann), purse(bob)), (START, START));

            launch(ann);
            wait(ann, bob, 90);
            if away {
                // His route: a lane to the gate, and the gate.
                let gate = create_id(b"he03_to_he01");
                let world = bob.cx.core.session.as_ref().unwrap().world_ref();
                let at = world.get(world.find(gate).unwrap()).unwrap();
                let at = at.engine.position;
                let player = &bob.cx.core.link.as_ref().unwrap().receiver.player;
                let path = player.best_paths.paths.values().next().unwrap();
                assert!(path.waypoints.iter().any(|w| {
                    let values = &w.marker.values;
                    values.iter().any(|v| {
                        matches!(v, FmtValue::NavMarker { data, .. }
                            if data[0] == he03 && [data[2], data[4]] == [at.x, at.z].map(f32::to_bits))
                    })
                }));
                for up in [40_000.0, 0.0] {
                    set(bob, at, up);
                    wait(ann, bob, 90);
                }
                dock(bob, gate);
                both(ann, bob, "he01", 2000, |_, bob| in_system(bob, he01));
                wait(ann, bob, 300);
                // Both near the job, whose place Ann's route has; what comes
                // there is to be in the log.
                start_log(ann);
                start_log(bob);
                let (_, _, at) = route(ann).expect("her route");
                for up in [40_000.0, 5000.0] {
                    set(ann, at, up);
                    set(bob, at, up);
                    wait(ann, bob, 90);
                }
            } else {
                launch(bob);
                wait(ann, bob, 300);
                start_log(ann);
                start_log(bob);
            }
            let mut frame = 0;
            let mut all = BTreeMap::new();
            both(ann, bob, "end of the job", 9000, |ann, bob| {
                frame += 1;
                if frame % 30 == 1 {
                    follow(ann);
                    follow(bob);
                }
                let Some(now) = made(ann) else {
                    return true;
                };
                for (&id, &(_, state)) in &now {
                    if state == 2 {
                        assert!(lag(ann) < 20.0 && lag(bob) < 20.0);
                        if id % 2 == 0 {
                            shoot(ann, id);
                        } else {
                            shoot(bob, id);
                        }
                    }
                }
                all.extend(now);
                false
            });
            let ships = all.values().filter(|(ship, _)| *ship).count();
            let platforms = all.len() - ships;
            println!("{name}: {ships} ships, {platforms} platforms");
            assert!(ships > 0);
            assert_eq!(platforms > 0, class == INSTALLATION);
            assert!(all.values().all(|&(_, state)| state == 3), "{all:?}");

            wait(ann, bob, 200);
            let money = START + reward / 2;
            let paid = |g: &Game<'_, '_>| {
                assert_eq!(purse(g), money);
                let victory = format!("\"OverrideMusic\":{}", create_id(b"music_victory"));
                assert_eq!(heard(g, &["SendServerSetMusic", &victory]), 1);
                assert_eq!(heard(g, &["SendServerSetMissionMessage", "\"Type\":3}"]), 1);
                let cash = format!("\"Cash\":{money}}}");
                assert_eq!(heard(g, &["SendServerSetCash", &cash]), 1);
                assert!(!given(g), "an objective is left");
                let client = g.cx.core.session.as_ref().unwrap().world_ref();
                let remote = g.remote.borrow();
                let server = &remote.as_ref().unwrap().logic.as_ref().unwrap().world;
                for &id in all.keys() {
                    assert_eq!((client.find(id), server.find(id)), (None, None), "{id:x}");
                }
            };
            paid(ann);
            paid(bob);
            // What one of them destroys out of the other's sight, the other
            // never hears of.
            for (id, &(ship, _)) in &all {
                let made = if ship { "Ship" } else { "Solar" };
                let made = [
                    &format!("SendServerCreate{made}\""),
                    &format!("\"ObjId\":{id},"),
                ];
                let made = made.map(String::as_str);
                let times = heard(ann, &made) + heard(bob, &made);
                assert!(times > 0, "nobody heard of {id:x}");
            }

            let back = |g: &mut Game<'_, '_>| {
                g.pause_menu(1);
                g.character_page();
                g.ask_for_row(1);
                // Who left in space comes back there.
                g.until("space", |g| {
                    g.states.current() == Some(EnvironmentKind::Space)
                });
                assert_eq!(purse(g), money, "after the login");
                let player = &g.cx.core.link.as_ref().unwrap().receiver.player;
                assert_eq!(player.credits, money as u32);
            };
            back(ann);
            back(bob);
        });
    });
    let _ = fs::remove_dir_all(server);
}

/// `FRandomMissionData`'s classes: ships to destroy, an installation with its
/// weapon platforms, one enemy to kill.
const SHIPS: u32 = 1;
const INSTALLATION: u32 = 2;
const ENEMY: u32 = 3;

/// A job of the board (see [`fly_a_job`]) whose weapon platforms shoot.
#[test]
fn a_group_flies_a_job_of_the_board() {
    fly_a_job("job", 3, INSTALLATION, false);
}

/// The way to this one begins with a trade lane, which the route names and
/// both ride.
#[test]
fn a_group_flies_a_job_behind_a_trade_lane() {
    fly_a_job("lane", 1, SHIPS, false);
}

/// No job of the shipped data is in another system than its base, but a
/// member of the group can be: the route leads him through the jump gate.
#[test]
fn a_member_in_another_system_comes_to_the_job() {
    fly_a_job("gate", 1, ENEMY, true);
}

/// Where the hole back to he01 is in he03.
fn he03_hole(g: &Game<'_, '_>) -> Vector {
    let world = g.cx.core.session.as_ref().unwrap().world_ref();
    let hole = world.find(create_id(b"he03_to_he01_hole")).expect("it");
    world.get(hole).unwrap().engine.position
}

/// A jump from one asteroid field into another, and back. The jumper's client
/// lets go of the old system's rocks and has the new system's, solid (PT242);
/// for who stays behind the jumper's ship goes as it enters the tunnel, and
/// comes again (PT257).
#[test]
fn a_jump_leaves_the_old_system_behind() {
    if !data_dir().join("INTERFACE").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    }
    let server = std::env::temp_dir().join(format!("outpost-jump-rocks-{}", std::process::id()));
    let _ = fs::remove_dir_all(&server);
    let enter = |g: &mut Game<'_, '_>, name: &str| {
        to_the_server_page(g);
        g.load_into_the_base_as(name);
        g.stand_in_the_base();
        g.states.set_pending(ClientStateId::Space.raw());
        g.until("space", |g| {
            g.states.current() == Some(EnvironmentKind::Space)
        });
    };
    let (he01, he03) = (create_id(b"he01"), create_id(b"he03"));
    let hole = create_id(b"he01_to_he03_hole");
    let install = real_clients::install_dir(&server, false);
    let remote = Remote::real_in(install, server.clone(), 1);
    run("ann", remote, |ann, _| {
        enter(ann, "Ann");
        let shared = Rc::clone(&ann.remote);
        run_on("bob", shared, |bob, _| {
            enter(bob, "Bob");
            let wait = |ann: &mut Game<'_, '_>, bob: &mut Game<'_, '_>, count: u32| {
                let mut left = count;
                both(ann, bob, "wait", count + 1, |_, _| {
                    left = left.wrapping_sub(1);
                    left == 0
                });
            };
            wait(ann, bob, 300);
            let at = {
                let world = ann.cx.core.session.as_ref().unwrap().world_ref();
                let hole = world.find(hole).expect("the hole");
                world.get(hole).unwrap().engine.position
            };
            // Over the planet: the server's ship goes the whole way, and the
            // straight one leads through the planet's death zone.
            for above in [40_000.0, 0.0] {
                put(
                    ann,
                    Vector::new(at.x, at.y + above, at.z + 1500.0),
                    Vector::ZERO,
                );
                put(
                    bob,
                    Vector::new(at.x + 300.0, at.y + above, at.z + 2500.0),
                    Vector::ZERO,
                );
                wait(ann, bob, 90);
            }
            let system = |g: &Game<'_, '_>| {
                let world = g.cx.core.session.as_ref().unwrap().world_ref();
                let ship = world.find(g.ship())?;
                Some(world.get(ship)?.physical.system)
            };
            // The ships near by in the client's world, and its records.
            let ships = |g: &Game<'_, '_>, system: u32| {
                let world = g.cx.core.session.as_ref().unwrap().world_ref();
                let of = |h: &_| world.get(*h).unwrap();
                let all = world.objects_in(system).into_iter();
                let mut ids: Vec<u32> = all
                    .filter(|h| of(h).kind == ObjectKind::Ship && !of(h).dead)
                    .map(|h| of(&h).simple.id)
                    .collect();
                ids.sort_unstable();
                let link = g.cx.core.link.as_ref().unwrap();
                let records = link.receiver.objects.bucket(ClientObjectKind::Ship);
                (ids, records.count())
            };
            // The docking order given to the ship itself: the hole is not
            // among the contacts of a player who never was there.
            let dock = |g: &mut Game<'_, '_>, hole: u32| {
                let id = g.ship();
                let world = g.cx.core.session.as_mut().unwrap().world();
                let ship = world.find(id).unwrap();
                let order = DockOp {
                    dock_object: hole,
                    ..DockOp::default()
                };
                world.submit_directive(ship, &DirectiveOp::Dock(order));
            };
            let (a, b) = (ann.ship(), bob.ship());
            let (anns, bobs) = (rocks(ann), rocks(bob));
            println!("Ann has {} rocks, Bob {}", anns.0.len(), bobs.0.len());
            assert!(!anns.0.is_empty() && !bobs.0.is_empty(), "in a field");
            assert_eq!(ships(bob, he01), (vec![a.min(b), a.max(b)], 2));

            dock(ann, hole);
            both(ann, bob, "jump", 900, |ann, _| system(ann) == Some(he03));
            // The old system went whole, and Bob has himself and his rocks.
            assert_eq!(rocks(ann).0, Vec::new(), "in the frame of the switch");
            let world = ann.cx.core.session.as_ref().unwrap().world_ref();
            assert!(!world.system_loaded(he01) && world.system_loaded(he03));
            assert_eq!(ships(bob, he01), (vec![b], 1), "Ann left (PT257)");
            assert!(!rocks(bob).0.is_empty());

            // Out of the tunnel among the rocks of he03, which hold.
            let there = he03_hole(ann);
            both(ann, bob, "arrival", 300, |ann, _| {
                let world = ann.cx.core.session.as_ref().unwrap().world_ref();
                let ship = world.get(world.find(a).unwrap()).unwrap();
                let p = ship.engine.position;
                (p.x - there.x).hypot(p.z - there.z) < 1000.0
            });
            let first = rocks(ann);
            assert!(!first.0.is_empty(), "with the arrival");
            wait(ann, bob, 3);
            assert_eq!(rocks(ann).0.len(), rocks(ann).1, "each has its record");
            let old: Vec<u32> = anns.0.iter().map(|r| r.0).collect();
            assert!(first.0.iter().all(|r| !old.contains(&r.0)), "he03's own");
            wait(ann, bob, 120);
            let &(rock, place, radius) = &rocks(ann).0[0];
            let shield = |g: &Game<'_, '_>| {
                let world = g.cx.core.session.as_ref().unwrap().world_ref();
                shield_of(world, a).1
            };
            let full = shield(ann);
            let from = Vector::new(place.x, place.y, place.z + radius + 25.0);
            put(ann, from, Vector::ZERO);
            // Without throttle the engine brakes the ship: pushed on.
            for _ in 0..60 {
                if shield(ann) < full {
                    break;
                }
                let world = ann.cx.core.session.as_mut().unwrap().world();
                let ship = world.find(a).unwrap();
                world.add_to_velocity(ship, Vector::new(0.0, 0.0, -30.0));
                wait(ann, bob, 2);
            }
            println!("rock {rock:#x}: the shield {full} to {}", shield(ann));
            assert!(shield(ann) < full, "the rock is solid");

            // Back again: Bob sees Ann come out.
            put(
                ann,
                Vector::new(there.x, there.y, there.z + 1500.0),
                Vector::ZERO,
            );
            // Bob flew on meanwhile; a player sees 5 km far.
            put(
                bob,
                Vector::new(at.x + 300.0, at.y, at.z + 2500.0),
                Vector::ZERO,
            );
            wait(ann, bob, 90);
            dock(ann, create_id(b"he03_to_he01_hole"));
            both(ann, bob, "jump back", 900, |ann, _| {
                system(ann) == Some(he01)
            });
            // On the server her ship is at the exit in the frame of the
            // switch, and then where her client, still in the tunnel, says.
            both(ann, bob, "arrival back", 300, |ann, _| {
                let world = ann.cx.core.session.as_ref().unwrap().world_ref();
                let ship = world.get(world.find(a).unwrap()).unwrap();
                let p = ship.engine.position;
                (p.x - at.x).hypot(p.z - at.z) < 1000.0
            });
            both(ann, bob, "sight of Ann", 400, |_, bob| {
                ships(bob, he01) == (vec![a.min(b), a.max(b)], 2)
            });
            wait(ann, bob, 150);
            assert_eq!(ships(bob, he01), (vec![a.min(b), a.max(b)], 2));
            assert!(!rocks(ann).0.is_empty(), "he01's rocks again");
        });
    });
    let _ = fs::remove_dir_all(server);
}

/// The one jump hole whose other end is in the same system (he01), there and
/// back, on a server (PT293's multiplayer side): the jumper keeps the system
/// and comes out at the other end, on the server too; who stays sees her go
/// and come.
#[test]
fn a_jump_hole_leads_to_another_place_of_the_same_system() {
    if !data_dir().join("INTERFACE").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    }
    let server = std::env::temp_dir().join(format!("outpost-same-{}", std::process::id()));
    let _ = fs::remove_dir_all(&server);
    let enter = |g: &mut Game<'_, '_>, name: &str| {
        to_the_server_page(g);
        g.load_into_the_base_as(name);
        g.stand_in_the_base();
        g.states.set_pending(ClientStateId::Space.raw());
        g.until("space", |g| {
            g.states.current() == Some(EnvironmentKind::Space)
        });
    };
    let he01 = create_id(b"he01");
    let holes = [b"he01a_to_he01b_hole", b"he01b_to_he01a_hole"].map(|n| create_id(n));
    let install = real_clients::install_dir(&server, false);
    let remote = Remote::real_in(install, server.clone(), 1);
    run("ann", remote, |ann, _| {
        enter(ann, "Ann");
        let shared = Rc::clone(&ann.remote);
        run_on("bob", shared, |bob, _| {
            enter(bob, "Bob");
            let wait = |ann: &mut Game<'_, '_>, bob: &mut Game<'_, '_>, count: u32| {
                let mut left = count;
                both(ann, bob, "wait", count + 1, |_, _| {
                    left = left.wrapping_sub(1);
                    left == 0
                });
            };
            wait(ann, bob, 300);
            let ends = holes.map(|id| {
                let world = ann.cx.core.session.as_ref().unwrap().world_ref();
                let hole = world.find(id).expect("the hole");
                world.get(hole).unwrap().engine.position
            });
            let a = ann.ship();
            let before = |at: Vector, up: f32| Vector::new(at.x, at.y + up, at.z + 700.0);
            // Bob stays at the first end, out of the way.
            let beside = |up: f32| Vector::new(ends[0].x, ends[0].y + up, ends[0].z + 2000.0);
            for up in [60_000.0, 0.0] {
                put(ann, before(ends[0], up), Vector::ZERO);
                put(bob, beside(up), Vector::ZERO);
                wait(ann, bob, 90);
            }
            let whole = (ann.solars(), bob.solars());
            // How far Ann's ship is from `at` in the world `w`; nothing when
            // it has none.
            let far = |w: &World, at: Vector| {
                let p = w.get(w.find(a)?)?.engine.position;
                let [x, y, z] = [p.x - at.x, p.y - at.y, p.z - at.z];
                Some((x * x + y * y + z * z).sqrt())
            };
            let own = |g: &Game<'_, '_>, at: Vector| {
                far(g.cx.core.session.as_ref().unwrap().world_ref(), at)
            };
            // Its ships in a client's world, and the client's records.
            let ships = |g: &Game<'_, '_>| {
                let world = g.cx.core.session.as_ref().unwrap().world_ref();
                let all = world.objects_in(he01).into_iter();
                let ships = all.filter(|&h| world.get(h).unwrap().kind == ObjectKind::Ship);
                let objects = &g.cx.core.link.as_ref().unwrap().receiver.objects;
                let records = objects.bucket(ClientObjectKind::Ship).count();
                (ships.count(), records)
            };
            assert!(own(bob, ends[0]).is_some(), "Bob sees Ann");

            for (hole, exit) in [(holes[0], ends[1]), (holes[1], ends[0])] {
                let id = ann.ship();
                let world = ann.cx.core.session.as_mut().unwrap().world();
                let order = DockOp {
                    dock_object: hole,
                    ..DockOp::default()
                };
                let ship = world.find(id).unwrap();
                world.submit_directive(ship, &DirectiveOp::Dock(order));
                both(ann, bob, "the other end", 1200, |ann, _| {
                    own(ann, exit).is_some_and(|d| d < 1000.0)
                });
                // The jump's end, and Bob on the spot again.
                put(bob, beside(0.0), Vector::ZERO);
                wait(ann, bob, 150);
                let near = |d: Option<f32>| d.is_some_and(|d| d < 1000.0);
                assert!(near(own(ann, exit)));
                {
                    let remote = ann.remote.borrow();
                    let logic = remote.as_ref().unwrap().logic.as_ref().unwrap();
                    assert!(near(far(&logic.world, exit)), "on the server");
                }
                let back = exit == ends[0];
                assert_eq!(near(own(bob, exit)), back, "Bob's sight of her");
                let count = if back { (2, 2) } else { (1, 1) };
                assert_eq!((ships(ann), ships(bob)), (count, count));
                assert_eq!((ann.solars(), bob.solars()), whole, "the system is whole");
                if !back {
                    put(ann, before(exit, 0.0), Vector::ZERO);
                    wait(ann, bob, 30);
                }
            }
        });
    });
    let _ = fs::remove_dir_all(server);
}

/// The player's equipment and cargo on the server and in the client, each
/// item's archetype, count and whether it is mounted; both the same.
fn hold(game: &Game<'_, '_>) -> Vec<(u32, i32, bool)> {
    let receiver = &game.cx.core.link.as_ref().unwrap().receiver;
    let remote = game.remote.borrow();
    let logic = &remote.as_ref().unwrap().logic.as_ref().unwrap().logic;
    let slot = logic.players.get(receiver.login.connection_id).unwrap();
    let server = slot.equipment.iter();
    let mut server: Vec<_> = server
        .map(|e| (e.arch_id, e.count, e.equipped != 0))
        .collect();
    let client = receiver.player.equipment.iter();
    let mut client: Vec<_> = client
        .map(|e| (e.arch_id, e.count, e.equipped != 0))
        .collect();
    server.sort_unstable();
    client.sort_unstable();
    assert_eq!(client, server, "the client's list and the server's");
    let cash = receiver.player.credits.cast_signed();
    assert_eq!(cash, slot.cash, "the client's money and the server's");
    server
}

/// The hardpoints of the ships' models, which the client reads with its
/// engine: every legal one of each ship.
fn give_ship_models(game: &mut Game<'_, '_>) {
    let core = &mut game.cx.core;
    let data = core.session.as_ref().unwrap().world_ref().data_arc();
    for (&arch, ship) in &data.archetypes.ships {
        let legal = legal_hardpoints(ship, &data.strings);
        let mut names: Vec<Vec<u8>> = Vec::new();
        for name in legal.iter().flat_map(|(_, hardpoints)| hardpoints) {
            if !names.iter().any(|n| n.eq_ignore_ascii_case(name)) {
                names.push(name.clone());
            }
        }
        let model = ShipModel {
            ship_arch_id: arch,
            legal,
            names,
            ..ShipModel::default()
        };
        core.ship_models.insert(arch, Rc::new(model));
    }
    let own = core.link.as_ref().unwrap().receiver.player.ship_arch;
    core.ship_model = Rc::clone(&core.ship_models[&own]);
}

/// The player's inventory beside a dealer: 1 commodities, 2 ships (its
/// `package`), 3 equipment.
struct Dealer {
    inventory: NodeId,
    dealer: NodeId,
}

impl Dealer {
    /// In a base entered anew. (The dealer's room, whose character opens
    /// the windows, needs a renderer.)
    fn open(game: &mut Game<'_, '_>, trade: i32, package: usize) -> Self {
        game.pause_menu(1);
        game.character_page();
        game.load_the_first();
        give_ship_models(game);
        game.frames(30);
        let input = game.cx.core.panel_inputs.borrow().inventory.clone();
        let ships = input.market.as_ref().expect("a market").collect_category(3);
        let ships: Vec<u32> = ships.map(|p| p.good_id).collect();
        let package = if trade == 2 { ships[package] } else { 0 };
        let button = game.ui().find_by_name(b"NNInventoryButton").unwrap();
        let inventory = inventory::open_dealer(game.ui(), button, trade, package, &input);
        let inventory = inventory.expect("the windows");
        game.frames(30);
        let window = game.ui().widget::<NnInventory>(inventory).unwrap();
        let dealer = window.dealer.expect("the dealer's");
        Self { inventory, dealer }
    }

    fn window<'a>(&self, game: &'a mut Game<'_, '_>, dealer: bool) -> &'a NnInventory {
        let id = if dealer { self.dealer } else { self.inventory };
        game.ui().widget::<NnInventory>(id).unwrap()
    }

    fn click(&self, game: &mut Game<'_, '_>, dealer: bool, from: Option<NodeId>) {
        let id = if dealer { self.dealer } else { self.inventory };
        let click = Property::FromChild {
            msg: 0x26,
            from: from.expect("the control"),
            value: 0,
        };
        game.ui().property(id, click);
        game.frames(30);
    }

    /// The dealer's button for the selected item, when it shows, clicked.
    /// The money it brought, or cost.
    fn deal(&self, game: &mut Game<'_, '_>) -> Option<i32> {
        let button = self.window(game, true).dealer_controls;
        let button = button.buy_sell_trade_button;
        let node = game.ui().node(button.unwrap());
        if node.is_none_or(|n| n.flags & VISIBLE == 0) {
            return None;
        }
        let before = purse(game);
        self.click(game, true, button);
        Some(purse(game) - before)
    }

    /// Buys the dealer's item in `row`.
    fn buy(&self, game: &mut Game<'_, '_>, row: usize) -> Option<i32> {
        let button = self.window(game, true).rows[row].button;
        self.click(game, true, button);
        self.deal(game)
    }

    /// Buys the good of an equipment archetype under the filter shown: the
    /// list scrolled to its row, which is clicked. What it brought.
    fn buy_good(&self, game: &mut Game<'_, '_>, name: &str) -> i32 {
        let arch = create_id(name.as_bytes());
        for index in 0..100 {
            let first = (index - 4).max(0);
            let window = game.ui().widget_mut::<NnInventory>(self.dealer).unwrap();
            (window.first_row, window.selected_index) = (first, index);
            game.frames(1);
            let ui = game.ui();
            let window = ui.widget::<NnInventory>(self.dealer).unwrap();
            let good = window.selected_market_good(ui);
            let market = window.input.market.as_ref().unwrap();
            let mut goods = market.stocked.iter().filter(|g| g.good_id == good);
            if goods.any(|g| g.arch_id == arch) {
                let row = usize::try_from(index - first).unwrap();
                return self.buy(game, row).expect(name);
            }
        }
        panic!("no {name}");
    }

    /// Sells the first of the player's items the dealer takes.
    fn sell(&self, game: &mut Game<'_, '_>) -> Option<i32> {
        (0..5).find_map(|row| {
            let button = self.window(game, false).rows[row].button;
            self.click(game, false, button);
            self.deal(game)
        })
    }
}

/// A player's deals with the traders of a base on a server, in the client's
/// own windows: a commodity bought and sold, a gun taken off its mount
/// (PT294: the ship's mounts have their rows), sold and another bought,
/// ammunition, and a ship, which then launches. After each deal the money
/// and the hold are the same on both sides.
#[test]
fn a_player_deals_with_the_traders_of_a_base() {
    if !data_dir().join("INTERFACE").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    }
    let server = std::env::temp_dir().join(format!("outpost-deal-{}", std::process::id()));
    let _ = fs::remove_dir_all(&server);
    run("deal", Remote::real(server.clone()), |game, _| {
        to_the_server_page(game);
        game.load_into_the_base();
        game.stand_in_the_base();
        game.frames(30);
        let start = hold(game);

        let commodities = Dealer::open(game, 1, 0);
        let price = -commodities.buy(game, 0).expect("something to buy");
        assert!(price > 0);
        assert_eq!(hold(game).len(), start.len() + 1);
        assert_eq!(commodities.sell(game), Some(price), "sold where bought");
        assert_eq!(hold(game), start);

        let equipment = Dealer::open(game, 3, 0);
        let weapons = equipment.window(game, false).filter_weapons;
        equipment.click(game, false, weapons);
        assert!(equipment.buy(game, 0).is_some_and(|money| money < 0));
        assert_eq!(equipment.buy(game, 0), None, "every mount is taken");
        let start = hold(game);
        let mounted = |hold: &[(u32, i32, bool)]| hold.iter().filter(|i| i.2).count();
        let toggle = equipment.window(game, false).rows[0].toggle;
        equipment.click(game, false, toggle);
        assert_eq!(mounted(&hold(game)), mounted(&start) - 1, "taken off");
        assert!(equipment.sell(game).is_some_and(|money| money > 0));
        let left = hold(game);
        assert_eq!(left.len(), start.len() - 1);
        assert!(equipment.buy(game, 0).is_some_and(|money| money < 0));
        assert_eq!(mounted(&hold(game)), mounted(&left) + 1, "mounted at once");
        let ammunition = equipment.window(game, false).filter_ammo;
        equipment.click(game, false, ammunition);
        assert!(equipment.buy(game, 0).is_some_and(|money| money < 0));
        assert_eq!(hold(game).len(), start.len() + 1);

        {
            let link = game.cx.core.link.as_ref().unwrap();
            let id = link.receiver.login.connection_id;
            let mut remote = game.remote.borrow_mut();
            let logic = remote.as_mut().unwrap().logic.as_mut().unwrap();
            game_logic::api::player::adjust_cash(&mut logic.cx(), id, 100_000).unwrap();
        }
        let ships = Dealer::open(game, 2, 1);
        let (before, old) = (purse(game), game.cx.core.ship_model.ship_arch_id);
        let window = ships.window(game, true);
        let (hull, trade_in) = (window.field_9f8, window.field_9fc);
        assert!(hull > trade_in && trade_in > 0);
        let buy = window.dealer_controls.continue_button;
        ships.click(game, true, buy);
        let _ = hold(game);
        let paid = before - purse(game);
        println!("a ship for {hull}, the old one {trade_in}, with its equipment {paid}");
        assert!(paid > 0 && paid < hull);
        let ship = |game: &Game<'_, '_>| {
            let receiver = &game.cx.core.link.as_ref().unwrap().receiver;
            let remote = game.remote.borrow();
            let logic = &remote.as_ref().unwrap().logic.as_ref().unwrap().logic;
            let slot = logic.players.get(receiver.login.connection_id).unwrap();
            assert_eq!(receiver.player.ship_arch, slot.ship_archetype);
            slot.ship_archetype
        };
        assert_ne!(ship(game), old);

        game.states.set_pending(ClientStateId::Space.raw());
        game.until("space", |g| {
            g.states.current() == Some(EnvironmentKind::Space)
        });
        game.frames(60);
        let world = game.cx.core.session.as_ref().unwrap().world_ref();
        let flown = world.get(world.find(game.ship()).unwrap()).unwrap();
        assert_eq!(flown.archetype, ship(game));
    });
    let _ = fs::remove_dir_all(server);
}

/// Two players and everything the equipment dealer sells for a fight: Ann
/// buys a missile launcher, a mine dropper and a counter-measure dropper
/// with their ammunition. Her missile finds Bob, whom it does not hurt on a
/// server without fights between players and does on another; a mine hits
/// him too; Bob's repair kits and shield batteries mend his ship. Both
/// clients see the same munitions and the same hull and shield as the
/// server.
#[test]
fn players_fight_with_missiles_and_mines_and_repair_their_ships() {
    /// What the server and both clients have of a ship: the hull, the
    /// shield.
    type Views = [(f64, f32); 3];
    if !data_dir().join("INTERFACE").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    }
    let server = std::env::temp_dir().join(format!("outpost-weapons-{}", std::process::id()));
    let _ = fs::remove_dir_all(&server);
    let enter = |g: &mut Game<'_, '_>, name: &str| {
        to_the_server_page(g);
        g.load_into_the_base_as(name);
        g.stand_in_the_base();
        g.frames(30);
    };
    let launch = |g: &mut Game<'_, '_>| {
        g.states.set_pending(ClientStateId::Space.raw());
        g.until("space", |g| {
            g.states.current() == Some(EnvironmentKind::Space)
        });
    };
    let wait = |ann: &mut Game<'_, '_>, bob: &mut Game<'_, '_>, count: u32| {
        let mut left = count + 1;
        both(ann, bob, "wait", count + 1, |_, _| {
            left -= 1;
            left == 0
        });
    };
    let world = |g: &Game<'_, '_>, look: &mut dyn FnMut(&World)| {
        look(g.cx.core.session.as_ref().unwrap().world_ref());
    };
    let served = |g: &Game<'_, '_>, look: &mut dyn FnMut(&World)| {
        look(
            &g.remote
                .borrow()
                .as_ref()
                .unwrap()
                .logic
                .as_ref()
                .unwrap()
                .world,
        );
    };
    let count = |g: &Game<'_, '_>, name: &str| {
        let arch = create_id(name.as_bytes());
        let hold = hold(g).into_iter();
        hold.filter(|i| i.0 == arch).map(|i| i.1).sum::<i32>()
    };
    run("ann", Remote::real(server.clone()), |ann, _| {
        enter(ann, "Ann");
        {
            let link = ann.cx.core.link.as_ref().unwrap();
            let id = link.receiver.login.connection_id;
            let mut remote = ann.remote.borrow_mut();
            let logic = remote.as_mut().unwrap().logic.as_mut().unwrap();
            game_logic::api::player::adjust_cash(&mut logic.cx(), id, 100_000).unwrap();
        }
        let dealer = Dealer::open(ann, 3, 0);
        let window = dealer.window(ann, false);
        let (weapons, ammunition) = (window.filter_weapons, window.filter_ammo);
        dealer.click(ann, false, weapons);
        for name in ["missile01_mark01", "mine01_mark01", "ge_s_cm_01"] {
            assert!(dealer.buy_good(ann, name) < 0, "{name}");
            assert_eq!(count(ann, name), 1);
        }
        dealer.click(ann, false, ammunition);
        assert!(dealer.buy_good(ann, "mine01_mark01_ammo") < 0);
        let shared = Rc::clone(&ann.remote);
        run_on("bob", shared, |bob, _| {
            enter(bob, "Bob");
            launch(ann);
            launch(bob);
            wait(ann, bob, 200);
            let (a, b) = (ann.ship(), bob.ship());
            let views = |ann: &Game<'_, '_>, bob: &Game<'_, '_>| -> Views {
                let mut views = Vec::new();
                let mut look = |w: &World| {
                    let ship = w.get(w.find(b).unwrap()).unwrap();
                    views.push((ship.simple.relative_health(), shield_of(w, b).1));
                };
                served(ann, &mut look);
                world(ann, &mut look);
                world(bob, &mut look);
                [views[0], views[1], views[2]]
            };
            // The munitions of a kind: the same ones everywhere.
            let flying = |ann: &Game<'_, '_>, bob: &Game<'_, '_>, kind: ObjectKind| {
                let mut all: Vec<Vec<u32>> = Vec::new();
                let mut look = |w: &World| {
                    let objects = w.objects_in(create_id(b"he01")).into_iter();
                    let objects = objects.filter_map(|h| w.get(h));
                    let objects = objects.filter(|o| o.kind == kind);
                    all.push(objects.map(|o| o.simple.id).collect());
                };
                served(ann, &mut look);
                world(ann, &mut look);
                world(bob, &mut look);
                (all[0] == all[1] && all[0] == all[2]).then(|| all[0].len())
            };
            // The server's hull and shield of Bob, both clients' the same
            // but for a few frames of the shield's recovery.
            let state = |ann: &Game<'_, '_>, bob: &Game<'_, '_>| {
                let [server, own, other] = views(ann, bob);
                for client in [own, other] {
                    let same = client.0 == server.0 && (client.1 - server.1).abs() < 2.0;
                    assert!(same, "{server:?}, the clients {own:?} and {other:?}");
                }
                server
            };
            const WHOLE: (f64, f32) = (1.0, 600.0);
            assert_eq!(state(ann, bob), WHOLE);
            let place = Vector::new(15000.0, 3000.0, -25000.0);
            put(ann, place, Vector::ZERO);
            put(
                bob,
                Vector::new(place.x, place.y, place.z - 300.0),
                Vector::ZERO,
            );
            ann.ui().cursor = (512, 384);
            wait(ann, bob, 60);
            let list = ann.ui().find_by_name(contact_list::NAME).unwrap();
            let list = ann.ui().widget_mut::<contact_list::HudContactList>(list);
            list.unwrap().pending_select = Some(b);
            wait(ann, bob, 10);

            for pvp in [false, true] {
                {
                    let mut remote = ann.remote.borrow_mut();
                    let logic = remote.as_mut().unwrap().logic.as_mut().unwrap();
                    logic.logic.server_world.forbid_pvp = !pvp;
                }
                let left = count(ann, "missile01_mark01_ammo");
                ann.press("USER_LAUNCH_MISSILES");
                let missiles =
                    |ann: &Game<'_, '_>, bob: &Game<'_, '_>| flying(ann, bob, ObjectKind::Guided);
                both(ann, bob, "missile", 60, |a, b| missiles(a, b) == Some(1));
                both(ann, bob, "blast", 300, |a, b| missiles(a, b) == Some(0));
                let (hull, shield) = state(ann, bob);
                assert!(hull >= 1.0 && (shield < 500.0) == pvp, "{shield}");
                assert_eq!(count(ann, "missile01_mark01_ammo"), left - 1);
            }

            // Ann's guns on his hull, then a kit and a battery.
            while state(ann, bob).0 > 0.7 {
                shoot(ann, b);
                wait(ann, bob, 5);
            }
            for (key, name) in [
                ("USER_REPAIR_HEALTH", "ge_s_repair_01"),
                ("USER_REPAIR_SHIELD", "ge_s_battery_01"),
            ] {
                let left = count(bob, name);
                bob.press(key);
                wait(ann, bob, 5);
                assert_eq!(state(ann, bob).0, 1.0);
                assert_eq!(count(bob, name), left - 1);
            }
            assert_eq!(state(ann, bob), WHOLE);

            // Bob flies into Ann's mine.
            let mut at = Vector::ZERO;
            world(ann, &mut |w| {
                at = w.get(w.find(a).unwrap()).unwrap().engine.position
            });
            put(bob, Vector::new(at.x, at.y, at.z + 200.0), Vector::ZERO);
            wait(ann, bob, 20);
            ann.press("USER_LAUNCH_MINES");
            let mines = |a: &Game<'_, '_>, b: &Game<'_, '_>| flying(a, b, ObjectKind::Mine);
            both(ann, bob, "mine", 60, |a, b| mines(a, b) == Some(1));
            both(ann, bob, "blast", 300, |a, b| mines(a, b) == Some(0));
            assert!(state(ann, bob).1 < 500.0, "the mine's blast");
            assert_eq!(count(ann, "mine01_mark01_ammo"), 10);

            let left = count(ann, "ge_s_cm_01_ammo");
            ann.press("USER_LAUNCH_COUNTERMEASURES");
            both(ann, bob, "flare", 60, |a, b| {
                flying(a, b, ObjectKind::CounterMeasure) == Some(1)
            });
            assert_eq!(count(ann, "ge_s_cm_01_ammo"), left - 1);
        });
    });
    let _ = fs::remove_dir_all(server);
}

/// A server that is stopped (`quit` logs everybody out) starts again with
/// the player's ship, hold and money where they were; one that died has
/// them as they were last saved (at the login's save, here). The client
/// goes back to the server page each time and joins again.
#[test]
fn a_character_outlives_its_server() {
    if !data_dir().join("INTERFACE").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    }
    let server = std::env::temp_dir().join(format!("outpost-restart-{}", std::process::id()));
    let _ = fs::remove_dir_all(&server);
    let identity = ServerIdentity::generate().unwrap();
    let start = |address: SocketAddr| {
        let outdir = real_clients::outdir();
        Remote::real_at(address, identity.clone(), outdir, server.clone(), 1)
    };
    let remote = start(any_port());
    let address = remote.host.borrow().local_address();
    run("restart", remote, |game, _| {
        to_the_server_page(game);
        game.load_into_the_base();
        game.stand_in_the_base();
        game.frames(30);
        let commodities = Dealer::open(game, 1, 0);
        assert!(commodities.buy(game, 0).is_some_and(|money| money < 0));
        game.states.set_pending(ClientStateId::Space.raw());
        game.until("space", |g| {
            g.states.current() == Some(EnvironmentKind::Space)
        });
        game.frames(200);
        let at = |g: &Game<'_, '_>| {
            let world = g.cx.core.session.as_ref().unwrap().world_ref();
            let ship = world.get(world.find(g.ship()).unwrap());
            ship.unwrap().engine.position
        };
        let far = |a: Vector, b: Vector| {
            let d = [a.x - b.x, a.y - b.y, a.z - b.z];
            d.iter().map(|d| d * d).sum::<f32>().sqrt()
        };
        put(game, Vector::new(15000.0, 3000.0, -25000.0), Vector::ZERO);
        let mut saved = (0, Vec::new(), Vector::ZERO);
        for quit in [true, false, true] {
            game.frames(60);
            let link = game.cx.core.link.as_ref().unwrap();
            let id = link.receiver.login.connection_id;
            {
                let mut remote = game.remote.borrow_mut();
                let logic = remote.as_mut().unwrap().logic.as_mut().unwrap();
                game_logic::api::player::adjust_cash(&mut logic.cx(), id, 1000).unwrap();
            }
            game.frames(30);
            if quit {
                saved = (purse(game), hold(game), at(game));
                let mut remote = game.remote.borrow_mut();
                let logic = remote.as_mut().unwrap().logic.as_mut().unwrap();
                game_logic::login::logout(&mut logic.cx(), id);
            }
            game.lose_the_server();
            *game.remote.borrow_mut() = Some(start(address));
            game.click(server_select::CMD_REFRESH);
            game.choose_server();
            game.click(server_select::CMD_CONNECT);
            let page = game.character_page();
            game.lists(page, &["Juni"]);
            game.ask_for_row(1);
            game.until("space", |g| {
                g.states.current() == Some(EnvironmentKind::Space)
            });
            game.frames(5);
            assert_eq!((purse(game), hold(game)), (saved.0, saved.1.clone()));
            assert!(
                far(at(game), saved.2) < 200.0,
                "{:?} {:?}",
                at(game),
                saved.2
            );
        }
    });
    let _ = fs::remove_dir_all(server);
}

/// What the console's commands ask of the host, as `OutpostServer` answers
/// it.
struct Control(Rc<RefCell<RemoteHost>>);

impl HostControl for Control {
    fn close(&mut self, client: u32) -> bool {
        let mut host = self.0.borrow_mut();
        host.disconnect(ConnectionId::new(client), DisconnectReason::Kicked)
            .is_ok()
    }

    fn connection_count(&self) -> usize {
        self.0.borrow().connection_count()
    }

    fn peer(&self, client: u32) -> Option<String> {
        let host = self.0.borrow();
        host.peer(ConnectionId::new(client))
            .map(|p| p.address.to_string())
    }

    fn status_lines(&self) -> Vec<String> {
        Vec::new()
    }
}

/// The console's commands as the players on the server meet them: its lines
/// to all, to a system and to one player in their chat, the message of the
/// day on their character page, a kick and a ban with their boxes, and the
/// way back in, which a ban closes until it is lifted.
#[test]
fn the_console_reaches_the_players() {
    if !data_dir().join("INTERFACE").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    }
    let server = std::env::temp_dir().join(format!("outpost-console-{}", std::process::id()));
    let _ = fs::remove_dir_all(&server);
    run("console", Remote::real(server.clone()), |game, _| {
        let command = |game: &Game<'_, '_>, command: Command| {
            let mut remote = game.remote.borrow_mut();
            let remote = remote.as_mut().unwrap();
            let mut control = Control(Rc::clone(&remote.host));
            let logic = remote.logic.as_mut().unwrap();
            admin::execute(&mut logic.cx(), &mut control, &command)
        };
        let join = |game: &mut Game<'_, '_>| {
            game.frames(30);
            game.choose_server();
            game.click(server_select::CMD_CONNECT);
        };
        let news = |text: &str| Command::SetNews { text: text.into() };
        // The boxes' texts, by their ids.
        let mut texts = TextCatalog::new();
        for id in [0x737, 0x742] {
            texts.add_string(id, wide(&format!("{id:x}"))).unwrap();
        }
        let mut catalogs = TextCatalogs::new();
        catalogs.register(Some(texts));
        game.ui().catalogs = Some(Rc::new(catalogs));

        to_the_server_page(game);
        command(game, news("Fly safe"));
        game.load_into_the_base();
        game.stand_in_the_base();
        let players = command(game, Command::Players);
        assert!(players.len() == 1 && players[0].contains("Juni"));
        let text = |t: &str| t.to_owned();
        command(game, Command::ChatUniverse { text: text("one") });
        let system = text("he01");
        command(
            game,
            Command::ChatSystem {
                system,
                text: text("two"),
            },
        );
        let character = text("Juni");
        command(
            game,
            Command::ChatPlayer {
                character,
                text: text("three"),
            },
        );
        command(game, news("Fly well"));
        game.frames(30);
        let shown = plain(&game.cx.core.chat.borrow().store.all.display);
        let told = "CONSOLE: oneCONSOLE: twoCONSOLE: three";
        assert!(shown.ends_with(told), "{shown}");

        let account = {
            let remote = game.remote.borrow();
            let logic = &remote.as_ref().unwrap().logic.as_ref().unwrap().logic;
            let link = game.cx.core.link.as_ref().unwrap();
            let slot = logic.players.get(link.receiver.login.connection_id);
            String::from_utf16_lossy(&slot.unwrap().account_name)
        };
        let ban = |ban| Command::Ban {
            name: account.clone(),
            ban,
        };
        for banned in [false, true] {
            let name = account.clone();
            command(
                game,
                if banned {
                    ban(true)
                } else {
                    Command::Kick { name }
                },
            );
            assert_eq!(game.dismiss_error("end of the connection"), "737");
            game.until("server page", Game::on_server_page);
            join(game);
            if banned {
                assert_eq!(game.dismiss_error("refusal"), "742");
                command(game, ban(false));
                join(game);
            }
            let page = game.character_page();
            let (names, motd) = game.characters(page);
            assert_eq!(names, ["Juni"]);
            assert!(motd.ends_with("Fly well"), "{motd:?}");
            game.load_the_first();
        }
    });
    let _ = fs::remove_dir_all(server);
}

/// Two players and a hold of goods: Ann reads Bob's hold with her scanner;
/// Bob throws a part of it out, both reach for the container and one of them
/// gets it; the next one is Ann's. Then Ann talks to the system, to those
/// near and, once she is an admin, to all systems.
#[test]
fn players_scan_throw_out_and_take_in_cargo() {
    if !data_dir().join("INTERFACE").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    }
    let server = std::env::temp_dir().join(format!("outpost-cargo-{}", std::process::id()));
    let _ = fs::remove_dir_all(&server);
    let enter = |g: &mut Game<'_, '_>, name: &str| {
        to_the_server_page(g);
        g.load_into_the_base_as(name);
        g.stand_in_the_base();
        g.frames(30);
    };
    let launch = |g: &mut Game<'_, '_>| {
        g.states.set_pending(ClientStateId::Space.raw());
        g.until("space", |g| {
            g.states.current() == Some(EnvironmentKind::Space)
        });
    };
    let wait = |ann: &mut Game<'_, '_>, bob: &mut Game<'_, '_>, count: u32| {
        let mut left = count + 1;
        both(ann, bob, "wait", count + 1, |_, _| {
            left -= 1;
            left == 0
        });
    };
    let he01 = create_id(b"he01");
    run("ann", Remote::real(server.clone()), |ann, _| {
        enter(ann, "Ann");
        let shared = Rc::clone(&ann.remote);
        run_on("bob", shared, |bob, _| {
            enter(bob, "Bob");
            let before = hold(bob);
            let trader = Dealer::open(bob, 1, 0);
            for _ in 0..5 {
                assert!(trader.buy(bob, 0).is_some());
            }
            let mut bought = hold(bob).into_iter().filter(|i| !before.contains(i));
            let (good, 5, false) = bought.next().unwrap() else {
                panic!("five units in one row");
            };
            launch(ann);
            launch(bob);
            wait(ann, bob, 200);
            let b = bob.ship();
            let place = Vector::new(15000.0, 3000.0, -25000.0);
            put(ann, place, Vector::ZERO);
            put(
                bob,
                Vector::new(place.x, place.y, place.z - 200.0),
                Vector::ZERO,
            );
            wait(ann, bob, 60);
            let units = |g: &Game<'_, '_>| {
                let hold = hold(g).into_iter().filter(|i| i.0 == good);
                hold.map(|i| i.1).sum::<i32>()
            };
            // The containers' units, the same on the server and both
            // clients.
            let floating = |ann: &Game<'_, '_>, bob: &Game<'_, '_>| {
                let units = |w: &World| {
                    let objects = w.objects_in(he01).into_iter();
                    let objects = objects.filter_map(|h| w.get(h));
                    let loot = objects.filter_map(|o| match &o.data {
                        KindData::Loot(l) if l.contents_arch == good => Some(l.units),
                        _ => None,
                    });
                    loot.collect::<Vec<_>>()
                };
                let own = |g: &Game<'_, '_>| units(g.cx.core.session.as_ref().unwrap().world_ref());
                let remote = ann.remote.borrow();
                let served = units(&remote.as_ref().unwrap().logic.as_ref().unwrap().world);
                (served == own(ann) && served == own(bob)).then_some(served)
            };
            let list = ann.ui().find_by_name(contact_list::NAME).unwrap();
            let list = ann.ui().widget_mut::<contact_list::HudContactList>(list);
            list.unwrap().pending_select = Some(b);
            wait(ann, bob, 10);
            ann.press("USER_SCAN_CARGO");
            wait(ann, bob, 10);
            let id = ann.ui().find_by_name(b"NN_Scanner").expect("the scanner");
            let window = ann
                .ui()
                .widget::<game_app::neuronet::scanner::NnScanner>(id)
                .unwrap();
            let mut items = window.items.iter();
            assert!(items.any(|i| (i.view.arch_id, i.count) == (good, 5)));

            let throw = |ann: &mut Game<'_, '_>, bob: &mut Game<'_, '_>, count: i32| {
                let equipment = &bob.cx.core.link.as_ref().unwrap().receiver.player.equipment;
                let item_id = equipment.iter().find(|e| e.arch_id == good).unwrap().id;
                let jettison = ClientRequest::Jettison { item_id, count };
                bob.ui().request(jettison);
                both(ann, bob, "container", 150, |a, b| {
                    floating(a, b) == Some(vec![count.cast_unsigned()])
                });
                // A new object flies to its place on a client first.
                wait(ann, bob, 30);
            };
            throw(ann, bob, 3);
            assert_eq!((units(ann), units(bob)), (0, 2));
            ann.press("USER_COLLECT_LOOT");
            bob.press("USER_COLLECT_LOOT");
            both(ann, bob, "catch", 150, |a, b| {
                floating(a, b) == Some(Vec::new())
            });
            wait(ann, bob, 60);
            let held = (units(ann), units(bob));
            assert!(held == (3, 2) || held == (0, 5), "{held:?}");

            throw(ann, bob, 2);
            ann.press("USER_COLLECT_LOOT");
            both(ann, bob, "catch", 150, |a, b| {
                floating(a, b) == Some(Vec::new())
            });
            wait(ann, bob, 60);
            assert_eq!((units(ann), units(bob)), (held.0 + 2, held.1 - 2));

            let chat = |g: &Game<'_, '_>| plain(&g.cx.core.chat.borrow().store.all.display);
            for (line, heard) in [
                ("/s to the system", true),
                ("to those near", true),
                ("/u to nobody", false),
                ("/u to all", true),
            ] {
                if line == "/u to all" {
                    let mut remote = ann.remote.borrow_mut();
                    let remote = remote.as_mut().unwrap();
                    let mut control = Control(Rc::clone(&remote.host));
                    let logic = remote.logic.as_mut().unwrap();
                    let link = ann.cx.core.link.as_ref().unwrap();
                    let slot = logic.logic.players.get(link.receiver.login.connection_id);
                    let name = String::from_utf16_lossy(&slot.unwrap().account_name);
                    let right = Command::SetAdmin { name, admin: true };
                    admin::execute(&mut logic.cx(), &mut control, &right);
                }
                ann.type_line(line);
                wait(ann, bob, 15);
                let text = format!("Ann: {}", line.trim_start_matches(['/', 's', 'u', ' ']));
                assert_eq!(chat(ann).ends_with(&text), heard, "{}", chat(ann));
                assert_eq!(chat(bob).ends_with(&text), heard, "{}", chat(bob));
            }
        });
    });
    let _ = fs::remove_dir_all(server);
}

/// A ship of the computer's destroyed on a server: its faction and those who
/// like it think less of the player, as the player's window shows it, and
/// still do after the next login.
#[test]
fn a_kill_changes_the_players_standing() {
    if !data_dir().join("INTERFACE").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    }
    let server = std::env::temp_dir().join(format!("outpost-kill-{}", std::process::id()));
    let _ = fs::remove_dir_all(&server);
    run("kill", Remote::real(server.clone()), |game, _| {
        // The factions of the player's window and what they think.
        let standing = |game: &mut Game<'_, '_>| {
            let events = Rc::clone(&game.cx.core.events);
            assert!(dispatch(game.ui(), &events, 0x65, 1));
            game.frames(30);
            // The window asks for its numbers as it is drawn, which this
            // client does not do.
            game.ui().request(ClientRequest::RequestPlayerStats);
            game.frames(30);
            let id = game.ui().find_by_name(b"NN_PlayerInfo").unwrap();
            let window = game.ui().widget::<NnPlayerInfo>(id).unwrap();
            let factions = window.factions.iter().map(|f| (f.group, f.attitude));
            let factions: BTreeMap<u32, f32> = factions.collect();
            assert!(dispatch(game.ui(), &events, 0x65, 1));
            game.frames(60);
            assert!(game.ui().find_by_name(b"NN_PlayerInfo").is_none());
            factions
        };
        to_the_server_page(game);
        game.load_into_the_base();
        game.stand_in_the_base();
        game.states.set_pending(ClientStateId::Space.raw());
        game.until("space", |g| {
            g.states.current() == Some(EnvironmentKind::Space)
        });
        game.frames(200);

        // The nearest ship and its faction.
        let own = game.ship();
        let (target, faction) = {
            let objects = &game.cx.core.link.as_ref().unwrap().receiver.objects;
            let ships = objects.bucket(ClientObjectKind::Ship);
            let ids = ships.map(|(_, o)| o.id).filter(|&id| id != own);
            let far = |id: &u32| game.distance(*id).unwrap_or(f32::MAX);
            let nearest = ids.min_by(|a, b| far(a).total_cmp(&far(b)));
            let nearest = nearest.expect("traffic at the base");
            let remote = game.remote.borrow();
            let world = &remote.as_ref().unwrap().logic.as_ref().unwrap().world;
            let ship = world.get(world.find(nearest).unwrap()).unwrap();
            let vibe = ship.as_equipped().unwrap().vibe;
            (nearest, world.vibe_store().0.affiliation(vibe, false).1)
        };
        let start = standing(game);
        // The target's friends shoot back meanwhile, which is not looked at
        // here (`a_faction_turns_on_the_player_and_shoots` does).
        {
            let mut remote = game.remote.borrow_mut();
            let logic = remote.as_mut().unwrap().logic.as_mut().unwrap();
            let safe = space_obj::set_invincible(&mut logic.cx(), own, true, false, 0.0);
            safe.expect("the player's ship");
        }
        let alive = |g: &Game<'_, '_>| {
            let remote = g.remote.borrow();
            let logic = remote.as_ref().unwrap().logic.as_ref();
            logic.unwrap().world.find(target).is_some()
        };
        for _ in 0..300 {
            if !alive(game) {
                break;
            }
            shoot(game, target);
            game.frames(5);
        }
        assert!(!alive(game), "destroyed");
        game.frames(60);
        let after = standing(game);
        let change = after[&faction] - start[&faction];
        // `empathy.ini`'s `object_destruction`, -0.03 for most.
        assert!((-0.2..-0.01).contains(&change), "{change}");
        let less = start.iter().filter(|(f, was)| after[f] < **was);
        assert!(less.count() > 1, "{start:?} {after:?}");

        game.pause_menu(1);
        game.character_page();
        game.ask_for_row(1);
        game.until("space", |g| {
            g.states.current() == Some(EnvironmentKind::Space)
        });
        game.frames(60);
        let again = standing(game);
        for (faction, attitude) in &after {
            assert!((again[faction] - attitude).abs() < 1e-4, "{faction}");
        }
    });
    let _ = fs::remove_dir_all(server);
}

/// The bar of a base on a server, in the client that stands there: its news
/// and jobs, a bribe taken (the money goes, the faction it is for thinks
/// better of the player) and a rumour heard, which the server remembers.
#[test]
fn a_player_bribes_and_listens_in_a_bar() {
    if !data_dir().join("INTERFACE").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    }
    /// `ScriptBehavior`'s kinds (the cursors of `FCharacterObject::Slot10`).
    const BRIBE: u32 = 1;
    const RUMOR: u32 = 2;
    let server = std::env::temp_dir().join(format!("outpost-bar-{}", std::process::id()));
    let _ = fs::remove_dir_all(&server);
    run("bar", Remote::real(server.clone()), |game, _| {
        to_the_server_page(game);
        game.load_into_the_base();
        game.stand_in_the_base();
        {
            let link = game.cx.core.link.as_ref().unwrap();
            let id = link.receiver.login.connection_id;
            let mut remote = game.remote.borrow_mut();
            let logic = remote.as_mut().unwrap().logic.as_mut().unwrap();
            game_logic::api::player::adjust_cash(&mut logic.cx(), id, 1_000_000).unwrap();
        }
        let base = game.cx.core.location.current_base;
        let bar = {
            let world = game.cx.core.session.as_ref().unwrap().world_ref();
            let rooms = &world.data().bases.base(base).unwrap().rooms;
            let mut rooms = rooms.iter().flatten();
            let bar = rooms.find(|r| r.nickname.eq_ignore_ascii_case(b"bar"));
            bar.unwrap().room_id
        };
        game.cx.core.location.queue_change(bar, 0.0, false);
        game.frames(120);
        assert_eq!(game.cx.core.location.current_room, bar);
        {
            let db = &game.cx.core.link.as_ref().unwrap().receiver.location;
            let base = db.bases[&base].as_ref().unwrap();
            assert!(!base.news.is_empty() && !base.mission_offers.is_empty());
        }
        // The characters who would say something of the kind: the key and
        // the offer's argument and mission.
        let who = |game: &Game<'_, '_>, kind: u32| -> Vec<(u32, u32, u32)> {
            let db = &game.cx.core.link.as_ref().unwrap().receiver.location;
            let room = db.rooms[&bar].state.as_ref().unwrap();
            let characters = room.characters.values();
            let said = characters.filter_map(|c| {
                let behavior = room.script_behaviors.get(c.behavior_id)?;
                let said = (c.key, behavior.field_224, behavior.field_228);
                (behavior.field_220 == kind).then_some(said)
            });
            said.collect()
        };
        let send = |game: &mut Game<'_, '_>, message: ClientMessage| {
            let link = game.cx.core.link.as_mut().unwrap();
            link.send(ToServer::Client(message));
            game.frames(60);
        };
        // What everyone thinks of the player, on the server.
        let thoughts = |game: &Game<'_, '_>| -> Vec<f32> {
            let link = game.cx.core.link.as_ref().unwrap();
            let remote = game.remote.borrow();
            let logic = remote.as_ref().unwrap().logic.as_ref().unwrap();
            let id = link.receiver.login.connection_id;
            let vibe = logic.logic.players.get(id).unwrap().rep_vibe;
            let (vibes, reputation) = logic.world.vibe_store();
            let groups = reputation.groups().map(|(id, _)| id);
            groups
                .map(|g| vibes.group_feelings_towards(vibe, g, reputation).1)
                .collect()
        };

        let (key, field_00, mission_id) = who(game, BRIBE)[0];
        let (money, before) = (purse(game), thoughts(game));
        let select = |value| ClientMessage::GfSelectObject(GfSelectObject { value });
        send(game, select(key));
        assert_eq!(purse(game), money, "asked first");
        let answer = MissionResponse {
            field_00,
            mission_id,
            accepted: 1,
        };
        send(game, ClientMessage::MissionResponse(answer));
        assert!(purse(game) < money, "paid");
        let after = thoughts(game);
        let mut both = before.iter().zip(&after);
        // The faction paid for thinks of the player 0.6, its enemies less.
        assert!(both.any(|(b, a)| *b < 0.6 && (a - 0.6).abs() < 1e-3));
        assert!(before.iter().zip(&after).any(|(b, a)| a < b));
        assert!(who(game, BRIBE).iter().all(|b| b.0 != key), "once");

        let heard = |game: &Game<'_, '_>| {
            let link = game.cx.core.link.as_ref().unwrap();
            let remote = game.remote.borrow();
            let logic = &remote.as_ref().unwrap().logic.as_ref().unwrap().logic;
            let players = &logic.content.state.players;
            players[&link.receiver.login.connection_id].rumors.len()
        };
        let known = heard(game);
        let teller = who(game, RUMOR)[0].0;
        send(game, select(teller));
        assert_eq!(heard(game), known + 1);
    });
    let _ = fs::remove_dir_all(server);
}

/// The drifting rocks of a debris field, mined on a server: Ann shoots them
/// with her guns, the ore of some floats out for both, and she takes it in.
#[test]
fn two_players_mine_a_debris_field() {
    if !data_dir().join("INTERFACE").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    }
    let server = std::env::temp_dir().join(format!("outpost-mine-{}", std::process::id()));
    let _ = fs::remove_dir_all(&server);
    let enter = |g: &mut Game<'_, '_>, name: &str| {
        to_the_server_page(g);
        g.load_into_the_base_as(name);
        g.stand_in_the_base();
        g.states.set_pending(ClientStateId::Space.raw());
        g.until("space", |g| {
            g.states.current() == Some(EnvironmentKind::Space)
        });
    };
    let he01 = create_id(b"he01");
    run("ann", Remote::real(server.clone()), |ann, _| {
        enter(ann, "Ann");
        let shared = Rc::clone(&ann.remote);
        run_on("bob", shared, |bob, _| {
            enter(bob, "Bob");
            let wait = |ann: &mut Game<'_, '_>, bob: &mut Game<'_, '_>, count: u32| {
                let mut left = count + 1;
                both(ann, bob, "wait", count + 1, |_, _| {
                    left -= 1;
                    left == 0
                });
            };
            wait(ann, bob, 200);
            // `Zone_he01_Detroit_debris_001`: a crate of scrap in three rocks.
            let field = Vector::new(-53865.0, 0.0, 4297.0);
            put(ann, field, Vector::ZERO);
            put(
                bob,
                Vector::new(field.x, field.y + 300.0, field.z),
                Vector::ZERO,
            );
            ann.ui().cursor = (512, 384);
            wait(ann, bob, 100);
            // The containers in the system, the same everywhere.
            let crates = |ann: &Game<'_, '_>, bob: &Game<'_, '_>| {
                let all = |w: &World| -> Vec<u32> {
                    let objects = w.objects_in(he01).into_iter();
                    let objects = objects.filter_map(|h| w.get(h));
                    let loot = objects.filter(|o| o.kind == ObjectKind::Loot);
                    loot.map(|o| o.simple.id).collect()
                };
                let own = |g: &Game<'_, '_>| all(g.cx.core.session.as_ref().unwrap().world_ref());
                let remote = ann.remote.borrow();
                let served = all(&remote.as_ref().unwrap().logic.as_ref().unwrap().world);
                (served == own(ann) && served == own(bob)).then_some(served.len())
            };
            assert_eq!(crates(ann, bob), Some(0));
            for _ in 0..20 {
                // The first rock in play, held before one of the ship's two
                // guns: the rocks drift past too fast for a test's aim.
                let core = &mut ann.cx.core;
                let rocks = core.entry_fields.fields.iter().flat_map(|f| &f.dynamic);
                let rocks = rocks.filter_map(|m| m.slots.as_ref()).flatten().flatten();
                let rock = rocks.copied().find(|r| r.active).expect("a rock");
                let id = core.link.as_ref().unwrap().receiver.player.character_id;
                let world = core.session.as_mut().unwrap().world();
                let ship = world.get(world.find(id).unwrap()).unwrap();
                let (p, m) = (ship.engine.position, ship.engine.orientation.m);
                let to = |row: usize| 2.36 * m[row][0] - 80.0 * m[row][2];
                let before = Vector::new(p.x + to(0), p.y + to(1), p.z + to(2));
                world.beam_object(rock.handle, before, Matrix::IDENTITY);
                ann.press("USER_FIRE_FORWARD");
                wait(ann, bob, 10);
            }
            wait(ann, bob, 30);
            let mined = crates(ann, bob).expect("the same crates for all");
            assert!((1..20).contains(&mined), "{mined}");
            let scrap = |g: &Game<'_, '_>| hold(g).iter().map(|i| i.1).sum::<i32>();
            let before = scrap(ann);
            ann.press("USER_COLLECT_LOOT");
            both(ann, bob, "ore", 300, |a, b| {
                crates(a, b).is_some_and(|c| c < mined)
            });
            wait(ann, bob, 60);
            let left = crates(ann, bob).expect("the same crates for all");
            assert_eq!(scrap(ann) - before, i32::try_from(mined - left).unwrap());
        });
    });
    let _ = fs::remove_dir_all(server);
}

/// Three places of he01 that hurt a ship: the Badlands' radiation, which
/// takes 40 points of the hull a second and stops outside; the mines of
/// zone 21, and Manhattan's atmosphere, which destroy it. The client and
/// the server agree on the way, and each loss ends in the base.
#[test]
fn a_player_meets_the_dangers_of_space() {
    if !data_dir().join("INTERFACE").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    }
    let server = std::env::temp_dir().join(format!("outpost-danger-{}", std::process::id()));
    let _ = fs::remove_dir_all(&server);
    run("danger", Remote::real(server.clone()), |game, _| {
        let launch = |game: &mut Game<'_, '_>| {
            game.states.set_pending(ClientStateId::Space.raw());
            game.until("space", |g| {
                g.states.current() == Some(EnvironmentKind::Space)
            });
            game.frames(200);
            game.ship()
        };
        // The hull on the server and in the client.
        let hull = |g: &Game<'_, '_>, id: u32| {
            let look = |w: &World| Some(w.get(w.find(id)?)?.simple.relative_health());
            let remote = g.remote.borrow();
            let logic = remote.as_ref().unwrap().logic.as_ref().unwrap();
            let own = g.cx.core.session.as_ref().unwrap().world_ref();
            (look(&logic.world), look(own))
        };
        to_the_server_page(game);
        game.load_into_the_base();
        game.stand_in_the_base();
        let id = launch(game);
        assert_eq!(hull(game, id), (Some(1.0), Some(1.0)));

        let radiation = Vector::new(16310.0, 3500.0, 55141.0);
        put(game, radiation, Vector::ZERO);
        game.until("harm", |g| hull(g, id).0 < Some(0.95));
        let above = Vector::new(radiation.x, radiation.y + 10000.0, radiation.z);
        put(game, above, Vector::ZERO);
        game.frames(60);
        let harmed = hull(game, id);
        assert_eq!(harmed.0, harmed.1);
        game.frames(60);
        assert_eq!(hull(game, id), harmed, "no more outside");

        // The edge of the mine field, by the passage to he05. A mine goes off
        // for a ship 150 m away, and its blast's radius and hull damage
        // destroy this ship in the outer third too, as in the original
        // (`MedMine::update`, `EqObj::explosion_hit_hull`).
        let mines = Vector::new(81640.0, 0.0, 1300.0);
        // Before the planet, whose own zone is 4100 m, over its docking ring.
        let manhattan = Vector::new(-33270.0, 1500.0, -33039.0 + 4100.0);
        let mut id = id;
        for (place, at) in [("mines", mines), ("planet", manhattan)] {
            put(game, at, Vector::new(0.0, 0.0, -100.0));
            game.until(place, |g| hull(g, id).0.is_none());
            game.respawn();
            id = launch(game);
            assert_eq!(hull(game, id), (Some(1.0), Some(1.0)), "after {place}");
        }
    });
    let _ = fs::remove_dir_all(server);
}

/// A ship harmed in space comes to a base, whose repair window makes it
/// whole for its price: the hull, two parts and a gun, on the server and in
/// the client, and still after the launch.
#[test]
fn a_player_has_the_ship_repaired() {
    if !data_dir().join("INTERFACE").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    }
    let server = std::env::temp_dir().join(format!("outpost-repair-{}", std::process::id()));
    let _ = fs::remove_dir_all(&server);
    run("repair", Remote::real(server.clone()), |game, _| {
        to_the_server_page(game);
        game.load_into_the_base();
        game.stand_in_the_base();
        let base = game.cx.core.location.current_base;
        let link = game.cx.core.link.as_ref().unwrap();
        let player = link.receiver.login.connection_id;
        let launch = |game: &mut Game<'_, '_>| {
            game.states.set_pending(ClientStateId::Space.raw());
            game.until("space", |g| {
                g.states.current() == Some(EnvironmentKind::Space)
            });
            game.frames(200);
            game.ship()
        };
        // The hull, and how many parts and items are harmed; the client's
        // and the server's the same.
        let state = |g: &Game<'_, '_>| {
            let receiver = &g.cx.core.link.as_ref().unwrap().receiver;
            let record = receiver.login.selected.as_ref().unwrap();
            let parts = record.collision_groups.iter().filter(|c| c.health < 1.0);
            let items = receiver.player.equipment.iter();
            let items = items.filter(|e| e.health < 1.0);
            let own = (record.hull_status, parts.count(), items.count());
            let remote = g.remote.borrow();
            let logic = &remote.as_ref().unwrap().logic.as_ref().unwrap().logic;
            let slot = logic.players.get(player).unwrap();
            let parts = slot.collision_groups.iter().filter(|c| c.health < 1.0);
            let items = slot.equipment.iter().filter(|e| e.health < 1.0);
            let served = (slot.relative_health, parts.count(), items.count());
            assert_eq!(own, served, "the client's and the server's");
            served
        };
        let id = launch(game);
        assert_eq!(state(game), (1.0, 0, 0));
        {
            let mut remote = game.remote.borrow_mut();
            let logic = remote.as_mut().unwrap().logic.as_mut().unwrap();
            let mut cx = logic.cx();
            let (system, position, sub_objects) = {
                let ship = cx.world.get(cx.world.find(id).unwrap()).unwrap();
                let equipped = ship.as_equipped().unwrap();
                let gun = create_id(b"li_gun01_mark01");
                let mut items = equipped.equipment.iter();
                let gun = items.find(|e| e.arch_id == gun).unwrap().id;
                let parts = equipped.arch_groups.iter().map(|g| g.id);
                // Sub-object 1 is the hull.
                let hit: Vec<_> = parts.take(2).chain([1, 1, 1, gun]).collect();
                (ship.physical.system, ship.engine.position, hit)
            };
            for sub_obj in sub_objects {
                let hit = MunitionHit {
                    munition: create_id(b"li_gun01_mark01_ammo"),
                    shooter: 0,
                    object: id,
                    sub_obj,
                    position,
                };
                munition_collision(&mut cx, system, &hit);
            }
        }
        game.frames(60);
        let (hull, parts, items) = state(game);
        assert!(hull < 1.0 && (parts, items) == (2, 1), "{hull}");
        {
            let mut remote = game.remote.borrow_mut();
            let logic = remote.as_mut().unwrap().logic.as_mut().unwrap();
            game_logic::dock::force_land(&mut logic.cx(), base, player);
        }
        game.until("the base", |g| {
            g.states.current() == Some(EnvironmentKind::Gameflow)
        });
        game.stand_in_the_base();
        assert_eq!(state(game), (hull, 2, 1), "the landing mends nothing");

        let window = repair::open(game.ui()).expect("the window");
        game.frames(30);
        let shown = game.ui().widget::<repair::NnRepair>(window).unwrap();
        assert_eq!(shown.items.len(), 4);
        let (cost, from) = (shown.selected_total(), shown.ok_button.unwrap());
        assert!(cost > 0);
        let money = purse(game);
        let click = Property::FromChild {
            msg: 0x26,
            from,
            value: 0,
        };
        game.ui().property(window, click);
        game.frames(60);
        assert_eq!((state(game), purse(game)), ((1.0, 0, 0), money - cost));
        launch(game);
        assert_eq!(state(game), (1.0, 0, 0));
    });
    let _ = fs::remove_dir_all(server);
}

/// A ship of the base's own guard shot at: it, its companions and the
/// faction's other ships turn on the player, in the client as on the
/// server, and shoot through the shield. After the ship's loss the next
/// launch from the same base meets the same feelings on both sides.
#[test]
fn a_faction_turns_on_the_player_and_shoots() {
    if !data_dir().join("INTERFACE").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    }
    /// `HandleDamageReputation` leaves who is that hostile alone.
    const HOSTILE: f32 = -0.6;
    let server = std::env::temp_dir().join(format!("outpost-hostile-{}", std::process::id()));
    let _ = fs::remove_dir_all(&server);
    run("hostile", Remote::real(server.clone()), |game, _| {
        let launch = |game: &mut Game<'_, '_>| {
            game.states.set_pending(ClientStateId::Space.raw());
            game.until("space", |g| {
                g.states.current() == Some(EnvironmentKind::Space)
            });
            game.frames(200);
            game.ship()
        };
        // The client's ships that the server has: the faction and what each
        // thinks of the player, once that is the same on both sides.
        let ships = |game: &Game<'_, '_>, own: u32| -> Option<BTreeMap<u32, (u32, f32)>> {
            let remote = game.remote.borrow();
            let served = &remote.as_ref().unwrap().logic.as_ref().unwrap().world;
            let mine = game.cx.core.session.as_ref().unwrap().world_ref();
            let vibe = |w: &World, id: u32| Some(w.get(w.find(id)?)?.as_equipped()?.vibe);
            let look = |w: &World, id: u32| {
                let (vibes, reputation) = w.vibe_store();
                let ship = vibe(w, id)?;
                let thinks = vibes.attitude_towards(ship, vibe(w, own)?, reputation);
                Some((vibes.affiliation(ship, false).1, thinks.1))
            };
            let objects = &game.cx.core.link.as_ref().unwrap().receiver.objects;
            let ids = objects.bucket(ClientObjectKind::Ship).map(|(_, o)| o.id);
            let mut same = true;
            let both = ids.filter(|&id| id != own).filter_map(|id| {
                let (server, client) = (look(served, id)?, look(mine, id)?);
                same &= server.1 == client.1;
                Some((id, server))
            });
            let both = both.collect();
            same.then_some(both)
        };
        let agreed = |game: &mut Game<'_, '_>, own: u32| {
            let mut seen = None;
            game.until("the same feelings on both sides", |g| {
                seen = ships(g, own);
                seen.is_some()
            });
            seen.unwrap()
        };
        let hull = |game: &Game<'_, '_>, id: u32| {
            let look = |w: &World| Some(w.get(w.find(id)?)?.simple.relative_health());
            let remote = game.remote.borrow();
            let served = &remote.as_ref().unwrap().logic.as_ref().unwrap().world;
            let mine = game.cx.core.session.as_ref().unwrap().world_ref();
            (look(served), look(mine))
        };
        to_the_server_page(game);
        game.load_into_the_base();
        game.stand_in_the_base();
        let own = launch(game);
        let before = agreed(game, own);
        let far = |id: &&u32| game.distance(**id).unwrap_or(f32::MAX);
        let nearest = before.keys().min_by(|a, b| far(a).total_cmp(&far(b)));
        let target = *nearest.expect("traffic at the base");
        let (faction, liked) = before[&target];
        assert!(liked > 0.6, "{liked}");
        for _ in 0..100 {
            shoot(game, target);
            game.frames(5);
            let feels =
                |s: BTreeMap<u32, (u32, f32)>| s.get(&target).is_none_or(|t| t.1 <= HOSTILE);
            if ships(game, own).is_some_and(feels) {
                break;
            }
        }
        game.frames(60);
        let after = agreed(game, own);
        // (The target may have docked since.)
        assert!(after.get(&target).is_none_or(|t| t.1 == -1.0), "provoked");
        let friends = after.values().filter(|s| s.0 == faction);
        assert!(friends.clone().count() > 2 && friends.clone().all(|s| s.1 <= HOSTILE));

        // Through the shield, which fills again meanwhile. Left alone they
        // destroy the ship; how long that takes hangs on the machine, and
        // they may be done already.
        game.until("harm to the hull", |g| {
            let (server, client) = hull(g, own);
            server < Some(1.0) && server == client
        });
        {
            let mut remote = game.remote.borrow_mut();
            let logic = remote.as_mut().unwrap().logic.as_mut().unwrap();
            let mut cx = logic.cx();
            if let Some(ship) = cx.world.find(own) {
                game_logic::world::destroy_object(&mut cx, ship, 1, 0);
            }
        }
        game.respawn();
        let own = launch(game);
        assert_eq!(hull(game, own), (Some(1.0), Some(1.0)));
        assert!(!agreed(game, own).is_empty());
    });
    let _ = fs::remove_dir_all(server);
}

/// One of several clients, whose games' lifetimes differ.
trait Player {
    fn step(&mut self);
    fn say(&mut self, line: &str);
    fn chat(&self) -> Rc<RefCell<Chat>>;
    /// The groups of the ships, by the client's world.
    fn groups_of(&self, ships: &[u32]) -> Vec<u32>;
    fn follow(&mut self, ship: u32);
    fn fly_to(&mut self, object: u32);
    /// What the own ship does, and where the ships are.
    fn flight(&self, ships: &[u32]) -> (Option<i32>, Vec<Vector>);
}

impl Player for Game<'_, '_> {
    fn step(&mut self) {
        self.tick();
    }

    fn say(&mut self, line: &str) {
        self.type_line(line);
    }

    fn chat(&self) -> Rc<RefCell<Chat>> {
        Rc::clone(&self.cx.core.chat)
    }

    fn groups_of(&self, ships: &[u32]) -> Vec<u32> {
        let world = self.cx.core.session.as_ref().unwrap().world_ref();
        let ship = |&id: &u32| world.get(world.find(id)?)?.as_ship();
        let groups = ships.iter().filter_map(ship).map(|s| s.group_id);
        groups.collect()
    }

    fn follow(&mut self, ship: u32) {
        self.order(ship, "USER_MANEUVER_FORMATION");
    }

    fn fly_to(&mut self, object: u32) {
        self.order(object, "USER_MANEUVER_GOTO");
    }

    fn flight(&self, ships: &[u32]) -> (Option<i32>, Vec<Vector>) {
        let world = self.cx.core.session.as_ref().unwrap().world_ref();
        let ship = |&id: &u32| Some(world.get(world.find(id)?)?.engine.position);
        (self.behavior(), ships.iter().filter_map(ship).collect())
    }
}

/// Three players and a group: Bob declines Ann's first invitation and takes
/// the second, then invites Cid himself. All three fly in one formation
/// behind Ann and talk to the group; Ann, who began it, leaves, and the
/// others stay together until Bob's connection ends, which leaves Cid
/// alone and free to join Ann again.
#[test]
fn three_players_form_a_group_and_part() {
    if !data_dir().join("INTERFACE").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    }
    /// `BEHAVIOR_FORMATION`.
    const FORMATION: i32 = 10;
    let server = std::env::temp_dir().join(format!("outpost-three-{}", std::process::id()));
    let _ = fs::remove_dir_all(&server);
    let enter = |g: &mut Game<'_, '_>, name: &str| {
        to_the_server_page(g);
        g.load_into_the_base_as(name);
        g.stand_in_the_base();
        g.states.set_pending(ClientStateId::Space.raw());
        g.until("space", |g| {
            g.states.current() == Some(EnvironmentKind::Space)
        });
    };
    let install = real_clients::install_dir(&server, false);
    let remote = Remote::real_in(install, server.clone(), 1);
    run("ann", remote, |ann, _| {
        enter(ann, "Ann");
        let shared = Rc::clone(&ann.remote);
        run_on("bob", Rc::clone(&shared), |bob, _| {
            enter(bob, "Bob");
            run_on("cid", Rc::clone(&shared), |cid, _| {
                enter(cid, "Cid");
                let ships = [ann.ship(), bob.ship(), cid.ship()];
                let mut games: [&mut dyn Player; 3] = [ann, bob, cid];
                let chats = [0, 1, 2].map(|i: usize| games[i].chat());
                let group = |i: usize| {
                    let chat = chats[i].borrow();
                    let names = chat.group.iter();
                    let names = names.map(|&p| plain(chat.table.name(p).unwrap()));
                    let mut names: Vec<String> = names.collect();
                    names.sort();
                    names.concat()
                };
                let groups = || [0, 1, 2].map(group);
                let last = |i: usize| plain(&chats[i].borrow().store.all.display);
                let wait = |games: &mut [&mut dyn Player; 3], count: u32| {
                    for _ in 0..count {
                        shared.borrow_mut().as_mut().unwrap().pump();
                        for game in &mut *games {
                            game.step();
                        }
                        std::thread::sleep(Duration::from_millis(1));
                    }
                };
                shared.borrow_mut().as_mut().unwrap().in_step = true;
                wait(&mut games, 200);
                let names = ["Ann", "Bob", "Cid"];
                let invite = |games: &mut [&mut dyn Player; 3], from: usize, to: usize, answer| {
                    games[from].say(&format!("/invite {}", names[to]));
                    wait(games, 30);
                    let asked = |count| assert_eq!(chats[to].borrow().requests.len(), count);
                    asked(1);
                    assert!(chats[to].borrow_mut().answer_request(answer));
                    wait(games, 30);
                    asked(0);
                };
                invite(&mut games, 0, 1, false);
                assert_eq!(groups(), ["", "", ""], "declined");
                invite(&mut games, 0, 1, true);
                assert_eq!(groups(), ["Bob", "Ann", ""]);
                invite(&mut games, 1, 2, true);
                assert_eq!(groups(), ["BobCid", "AnnCid", "AnnBob"]);
                let same = |games: &[&mut dyn Player; 3], together: [bool; 3]| {
                    for game in games {
                        let now = game.groups_of(&ships);
                        assert_eq!([0, 1, 2].map(|i| now[i] != 0), together, "{now:?}");
                    }
                };
                same(&games, [true; 3]);
                games[2].say("/g all here");
                wait(&mut games, 30);
                for i in 0..3 {
                    assert!(last(i).ends_with("Cid: all here"), "{}", last(i));
                }

                games[1].follow(ships[0]);
                games[2].follow(ships[0]);
                wait(&mut games, 600);
                games[0].fly_to(create_id(b"he01_Trade_Lane_Ring_146"));
                wait(&mut games, 600);
                for (i, game) in games.iter().enumerate() {
                    let (does, at) = game.flight(&ships);
                    assert_eq!(does == Some(FORMATION), i > 0, "{does:?}");
                    let far = |a: usize, b: usize| {
                        let (a, b) = (at[a], at[b]);
                        let [x, y, z] = [a.x - b.x, a.y - b.y, a.z - b.z];
                        (x * x + y * y + z * z).sqrt()
                    };
                    let apart = [far(0, 1), far(0, 2), far(1, 2)];
                    assert!(apart.iter().all(|d| (20.0..120.0).contains(d)), "{apart:?}");
                }

                chats[0].borrow_mut().leave_group();
                wait(&mut games, 30);
                assert_eq!(groups(), ["", "Cid", "Bob"]);
                same(&games, [false, true, true]);
                games[2].say("/g two here");
                wait(&mut games, 30);
                for (i, hears) in [false, true, true].into_iter().enumerate() {
                    assert_eq!(last(i).ends_with("Cid: two here"), hears, "{}", last(i));
                }

                {
                    let mut remote = shared.borrow_mut();
                    let remote = remote.as_mut().unwrap();
                    let mut control = Control(Rc::clone(&remote.host));
                    let players = remote.logic.as_mut().unwrap();
                    let bob = players.logic.players.active_ids().nth(1).unwrap();
                    let kick = Command::KickClient { client: bob };
                    admin::execute(&mut players.cx(), &mut control, &kick);
                }
                wait(&mut games, 60);
                assert_eq!((group(0), group(2)), (String::new(), String::new()));
                invite(&mut games, 0, 2, true);
                assert_eq!([group(0), group(2)], ["Cid", "Ann"]);
                let now = games[2].groups_of(&[ships[0], ships[2]]);
                assert!(now[0] != 0 && now[0] == now[1], "{now:?}");
            });
        });
    });
    let _ = fs::remove_dir_all(server);
}

/// The two heavier guided weapons, from a ship that carries both: Ann's
/// torpedo takes Bob's shield; her cruise disruptor ends his cruise and
/// keeps his engine from another for five seconds. On a server without
/// fights between players it only flies. The server and both clients
/// agree on each.
#[test]
fn a_torpedo_hits_and_a_disruptor_ends_a_cruise() {
    if !data_dir().join("INTERFACE").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    }
    const TORPEDO: &str = "USER_LAUNCH_TORPEDOS";
    const DISRUPTOR: &str = "USER_LAUNCH_CRUISE_DISRUPTORS";
    let server = std::env::temp_dir().join(format!("outpost-torpedo-{}", std::process::id()));
    let _ = fs::remove_dir_all(&server);
    let launch = |g: &mut Game<'_, '_>| {
        g.states.set_pending(ClientStateId::Space.raw());
        g.until("space", |g| {
            g.states.current() == Some(EnvironmentKind::Space)
        });
    };
    let wait = |ann: &mut Game<'_, '_>, bob: &mut Game<'_, '_>, count: u32| {
        let mut left = count + 1;
        both(ann, bob, "wait", count + 1, |_, _| {
            left -= 1;
            left == 0
        });
    };
    let install = real_clients::install_dir(&server, false);
    let remote = Remote::real_in(install, server.clone(), 1);
    run("ann", remote, |ann, _| {
        to_the_server_page(ann);
        ann.load_into_the_base_as("Ann");
        ann.stand_in_the_base();
        ann.frames(30);
        {
            let link = ann.cx.core.link.as_ref().unwrap();
            let id = link.receiver.login.connection_id;
            let mut remote = ann.remote.borrow_mut();
            let logic = remote.as_mut().unwrap().logic.as_mut().unwrap();
            let strings = logic.world.strings_mut();
            let [one, two, hold] = ["HpTorpedo01", "HpTorpedo02", "BAY"]
                .map(|name| strings.alloc(name.as_bytes(), false));
            // The one ship with two of these mounts.
            let ship = create_id(b"or_elite_msn01");
            game_logic::player::set_ship_arch(&mut logic.cx(), id, ship);
            for (name, at, count) in [
                ("torpedo01_mark01", one, 1),
                ("cruise_disruptor01_mark01", two, 1),
                ("torpedo01_mark01_ammo", hold, 5),
                ("cruise_disruptor01_mark01_ammo", hold, 5),
            ] {
                let arch = create_id(name.as_bytes());
                let mounted = u8::from(at != hold);
                let cx = &mut logic.cx();
                game_logic::player::add_equipment(
                    cx, id, arch, at, count, 1.0, mounted, false, true,
                );
            }
        }
        ann.frames(30);
        let shared = Rc::clone(&ann.remote);
        run_on("bob", shared, |bob, _| {
            to_the_server_page(bob);
            bob.load_into_the_base_as("Bob");
            bob.stand_in_the_base();
            launch(ann);
            launch(bob);
            wait(ann, bob, 300);
            let b = bob.ship();
            // Bob's hull, shield, cruise and the time since it began, and
            // the munitions in flight; `None` while the server and the
            // clients differ (by more than a frame of the shield and the
            // time).
            let state = |ann: &Game<'_, '_>, bob: &Game<'_, '_>| {
                let look = |w: &World| {
                    let ship = w.get(w.find(b).unwrap()).unwrap();
                    let mut equipment = ship.as_equipped().unwrap().equipment.iter();
                    let engine = equipment.find_map(|e| match &e.kind {
                        EquipKind::Engine(e) => Some((e.cruise_active, e.cruise_charge_elapsed)),
                        _ => None,
                    });
                    let (cruise, since) = engine.unwrap();
                    let objects = w.objects_in(create_id(b"he01")).into_iter();
                    let guided = objects
                        .filter_map(|h| w.get(h))
                        .filter(|o| o.kind == ObjectKind::Guided);
                    let hull = ship.simple.relative_health();
                    let (_, shield, _) = shield_of(w, b);
                    ((hull, cruise, guided.count()), shield, since)
                };
                let remote = ann.remote.borrow();
                let served = look(&remote.as_ref().unwrap().logic.as_ref().unwrap().world);
                let sessions = [&ann.cx.core.session, &bob.cx.core.session];
                let same = sessions.into_iter().all(|session| {
                    let own = look(session.as_ref().unwrap().world_ref());
                    let near = (own.1 - served.1).abs() < 1.5 && (own.2 - served.2).abs() < 0.1;
                    own.0 == served.0 && near
                });
                same.then_some(served)
            };
            let place = Vector::new(15000.0, 3000.0, -25000.0);
            let flying = |a: &Game<'_, '_>, b: &Game<'_, '_>, count| {
                state(a, b).is_some_and(|s| s.0.2 == count)
            };
            ann.ui().cursor = (512, 384);
            for (pvp, weapon) in [(true, TORPEDO), (true, DISRUPTOR), (false, DISRUPTOR)] {
                {
                    let mut remote = ann.remote.borrow_mut();
                    let logic = remote.as_mut().unwrap().logic.as_mut().unwrap();
                    logic.logic.server_world.forbid_pvp = !pvp;
                }
                put(ann, place, Vector::ZERO);
                let ahead = Vector::new(place.x, place.y, place.z - 200.0);
                put(bob, ahead, Vector::ZERO);
                wait(ann, bob, 60);
                let list = ann.ui().find_by_name(contact_list::NAME).unwrap();
                let list = ann.ui().widget_mut::<contact_list::HudContactList>(list);
                list.unwrap().pending_select = Some(b);
                if weapon == DISRUPTOR {
                    bob.press("USER_CRUISE");
                    wait(ann, bob, 160);
                }
                wait(ann, bob, 10);
                let before = state(ann, bob).expect("one state");
                assert_eq!(before.0.1, weapon == DISRUPTOR, "the cruise");
                ann.press(weapon);
                both(ann, bob, "munition", 30, |a, b| flying(a, b, 1));
                both(ann, bob, "blast", 400, |a, b| flying(a, b, 0));
                wait(ann, bob, 5);
                let ((_, cruise, _), shield, since) = state(ann, bob).expect("one state");
                if weapon == TORPEDO {
                    assert!(before.1 - shield > 500.0, "{shield}");
                } else {
                    assert_eq!(cruise, !pvp);
                    assert_eq!(since < -4.0, pvp, "{since}");
                }
            }
        });
    });
    let _ = fs::remove_dir_all(server);
}

/// The player's ship destroyed at two awkward moments. In the middle of a
/// trade, either side's: both windows close, no money moves, and the next
/// trade goes through. In a trade lane: the one behind rides on to its end,
/// and the lost one, back from the base, rides the whole lane.
#[test]
fn a_death_ends_a_trade_and_a_lane_ride() {
    if !data_dir().join("INTERFACE").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    }
    let server = std::env::temp_dir().join(format!("outpost-death-{}", std::process::id()));
    let _ = fs::remove_dir_all(&server);
    let launch = |g: &mut Game<'_, '_>| {
        g.states.set_pending(ClientStateId::Space.raw());
        g.until("space", |g| {
            g.states.current() == Some(EnvironmentKind::Space)
        });
    };
    let wait = |ann: &mut Game<'_, '_>, bob: &mut Game<'_, '_>, count: u32| {
        let mut left = count + 1;
        both(ann, bob, "wait", count + 1, |_, _| {
            left -= 1;
            left == 0
        });
    };
    let destroy = |game: &Game<'_, '_>| {
        let mut remote = game.remote.borrow_mut();
        let logic = remote.as_mut().unwrap().logic.as_mut().unwrap();
        let mut cx = logic.cx();
        let ship = cx.world.find(game.ship());
        let ship = ship.expect("the ship on the server");
        game_logic::world::destroy_object(&mut cx, ship, 1, 0);
    };
    // No traffic and no pirates, as in `two_players_fly_together_...`.
    let install = real_clients::install_dir(&server, false);
    let remote = Remote::real_in(install, server.clone(), 1);
    run("ann", remote, |ann, _| {
        to_the_server_page(ann);
        ann.load_into_the_base_as("Ann");
        ann.stand_in_the_base();
        ann.frames(30);
        let shared = Rc::clone(&ann.remote);
        run_on("bob", shared, |bob, _| {
            to_the_server_page(bob);
            bob.load_into_the_base_as("Bob");
            bob.stand_in_the_base();
            launch(ann);
            launch(bob);
            wait(ann, bob, 300);
            let money = (purse(ann), purse(bob));
            let trades = |ann: &mut Game<'_, '_>, bob: &mut Game<'_, '_>| {
                let open = [ann.ui(), bob.ui()].map(|ui| trade::find(ui).is_some());
                let remote = ann.remote.borrow();
                let players = &remote.as_ref().unwrap().logic.as_ref().unwrap();
                let players = &players.logic.players;
                let mut ids = players.active_ids();
                let kept = ids.any(|id| players.get(id).unwrap().trade_offer.is_some());
                (open, kept)
            };
            let place = Vector::new(15000.0, 3000.0, -25000.0);
            for death in [Some("Bob"), Some("Ann"), None] {
                put(ann, place, Vector::ZERO);
                let ahead = Vector::new(place.x, place.y, place.z - 200.0);
                put(bob, ahead, Vector::ZERO);
                wait(ann, bob, 60);
                let list = ann.ui().find_by_name(contact_list::NAME).unwrap();
                let list = ann.ui().widget_mut::<contact_list::HudContactList>(list);
                list.unwrap().pending_select = Some(bob.ship());
                wait(ann, bob, 10);
                ann.press("USER_TRADE_REQUEST");
                let chat = Rc::clone(&bob.cx.core.chat);
                both(ann, bob, "request", 150, |_, _| {
                    chat.borrow().requests.iter().any(|r| r.ship != 0)
                });
                assert!(chat.borrow_mut().answer_request(true));
                both(ann, bob, "trade", 90, |a, b| {
                    trades(a, b) == ([true; 2], true)
                });
                wait(ann, bob, 30);
                for (ui, credits) in [(ann.ui(), 100), (bob.ui(), 50)] {
                    let book = trade::book(ui).unwrap();
                    assert!(book.pick(Side::Mine, (0, 0)), "the credits");
                    book.set_quantity(credits);
                    book.accept_quantity();
                }
                wait(ann, bob, 30);
                trade::book(ann.ui()).unwrap().accept();
                wait(ann, bob, 30);
                assert_eq!(trades(ann, bob), ([true; 2], true));
                match death {
                    Some("Bob") => destroy(bob),
                    Some(_) => destroy(ann),
                    None => trade::book(bob.ui()).unwrap().accept(),
                }
                wait(ann, bob, 30);
                assert_eq!(trades(ann, bob), ([false; 2], false), "{death:?}");
                let now = (purse(ann), purse(bob));
                match death {
                    Some("Bob") => {
                        bob.respawn();
                        launch(bob);
                    }
                    Some(_) => {
                        ann.respawn();
                        launch(ann);
                    }
                    None => {
                        assert_eq!(now, (money.0 - 50, money.1 + 50));
                        break;
                    }
                }
                assert_eq!(now, money, "{death:?}");
                wait(ann, bob, 300);
            }

            let entrance = create_id(b"he01_Trade_Lane_Ring_146");
            let beyond = create_id(b"he01_Trade_Lane_Ring_16");
            let left = |g: &Game<'_, '_>| g.distance(beyond).unwrap_or(f32::MAX);
            let ring = {
                let world = ann.cx.core.session.as_ref().unwrap().world_ref();
                let ring = world.get(world.find(entrance).unwrap()).unwrap();
                ring.engine.position
            };
            let before = |away: f32, up: f32| Vector::new(ring.x - away, ring.y + up, ring.z);
            put(ann, before(600.0, 150.0), Vector::ZERO);
            put(bob, before(500.0, 0.0), Vector::ZERO);
            wait(ann, bob, 60);
            dock(ann, entrance);
            dock(bob, entrance);
            both(ann, bob, "ride", 1500, |ann, bob| {
                left(ann) < 30000.0 && left(bob) < 30000.0
            });
            destroy(bob);
            both(ann, bob, "end of Ann's ride", 1500, |ann, _| {
                left(ann) < 2700.0
            });
            bob.respawn();
            launch(bob);
            wait(ann, bob, 300);
            put(bob, before(500.0, 0.0), Vector::ZERO);
            wait(ann, bob, 60);
            dock(bob, entrance);
            both(ann, bob, "Bob's ride", 2500, |_, bob| left(bob) < 2700.0);
        });
    });
    let _ = fs::remove_dir_all(server);
}

/// Two games with one account: the second is told that the account is in
/// use, which does not touch the first; once the first has left, the second
/// joins and finds the character.
#[test]
fn an_account_is_in_use_until_its_player_leaves() {
    if !data_dir().join("INTERFACE").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    }
    let server = std::env::temp_dir().join(format!("outpost-account-{}", std::process::id()));
    let _ = fs::remove_dir_all(&server);
    run("first", Remote::real(server.clone()), |first, paths| {
        to_the_server_page(first);
        first.load_into_the_base_as("Ann");
        first.stand_in_the_base();
        let keys = load(&paths.file(account_keys::FILE_NAME)).unwrap();
        let keys = keys.and_then(|t| account_keys::from_toml(&t)).unwrap();
        let shared = Rc::clone(&first.remote);
        run_on("second", shared, |second, paths| {
            to_the_server_page(second);
            let account = ClientAccount::new(keys, paths.clone());
            second.cx.core.account = Some(Rc::new(RefCell::new(account)));
            second.until("page's list", |g| g.find::<UiFastTable>().is_some());
            second.choose_server();
            let mut texts = TextCatalog::new();
            texts.add_string(0x753, wide("in use")).unwrap();
            let mut catalogs = TextCatalogs::new();
            catalogs.register(Some(texts));
            second.ui().catalogs = Some(Rc::new(catalogs));
            for _ in 0..2 {
                second.click(server_select::CMD_CONNECT);
                assert_eq!(second.dismiss_error("refusal"), "in use");
                second.until("server page", Game::on_server_page);
                second.frames(30);
                second.choose_server();
            }

            assert_eq!(first.players(), 1);
            first.stand_in_the_base();
            first.pause_menu(1);
            first.character_page();
            first.leave_character_page();
            first.until("logout", |g| g.players() == 0);

            second.click(server_select::CMD_CONNECT);
            let page = second.character_page();
            second.lists(page, &["Ann"]);
            second.load_the_first();
        });
    });
    let _ = fs::remove_dir_all(server);
}

/// Ann shoots a ring half way down a trade lane while Bob rides towards
/// it: its shield fails and Bob leaves the lane before it, his client where
/// the server has him. Left alone the ring works again, and takes Bob to
/// the lane's end.
#[test]
fn a_shot_ring_ends_a_ride_through_a_lane() {
    /// `BEHAVIOR_DOCK`.
    const DOCKING: Option<i32> = Some(7);
    if !data_dir().join("INTERFACE").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    }
    let server = std::env::temp_dir().join(format!("outpost-ring-{}", std::process::id()));
    let _ = fs::remove_dir_all(&server);
    let launch = |g: &mut Game<'_, '_>| {
        g.states.set_pending(ClientStateId::Space.raw());
        g.until("space", |g| {
            g.states.current() == Some(EnvironmentKind::Space)
        });
    };
    let wait = |ann: &mut Game<'_, '_>, bob: &mut Game<'_, '_>, count: u32| {
        let mut left = count + 1;
        both(ann, bob, "wait", count + 1, |_, _| {
            left -= 1;
            left == 0
        });
    };
    // No pirates who shoot another ring.
    let install = real_clients::install_dir(&server, false);
    let remote = Remote::real_in(install, server.clone(), 1);
    run("ann", remote, |ann, _| {
        to_the_server_page(ann);
        ann.load_into_the_base_as("Ann");
        ann.stand_in_the_base();
        ann.frames(30);
        let shared = Rc::clone(&ann.remote);
        run_on("bob", shared, |bob, _| {
            to_the_server_page(bob);
            bob.load_into_the_base_as("Bob");
            bob.stand_in_the_base();
            launch(ann);
            launch(bob);
            wait(ann, bob, 300);
            // The lane beside the base from this end.
            let entrance = create_id(b"he01_Trade_Lane_Ring_146");
            let mut rings: Vec<(u32, Vector)> = Vec::new();
            {
                let world = ann.cx.core.session.as_ref().unwrap().world_ref();
                let mut at = entrance;
                while let Some(o) = world.find(at).and_then(|h| world.get(h)) {
                    rings.push((at, o.engine.position));
                    let KindData::Solar(ring) = &o.data else {
                        panic!("a ring");
                    };
                    at = ring.prev_ring;
                }
            }
            assert_eq!(rings.len(), 6);
            let ((ring, there), (end, _)) = (rings[3], rings[5]);
            let start = rings[0].1;
            // The ring works, on the server and for both clients.
            let works = |ann: &Game<'_, '_>, bob: &Game<'_, '_>| {
                let look = |w: &World| w.ring_health(w.find(ring).unwrap()) >= 1.0;
                let remote = ann.remote.borrow();
                let served = look(&remote.as_ref().unwrap().logic.as_ref().unwrap().world);
                let sessions = [&ann.cx.core.session, &bob.cx.core.session];
                let own = sessions.map(|s| look(s.as_ref().unwrap().world_ref()));
                (own == [served; 2]).then_some(served)
            };
            put(
                ann,
                Vector::new(there.x, there.y + 400.0, there.z),
                Vector::ZERO,
            );
            put(
                bob,
                Vector::new(start.x - 500.0, start.y, start.z),
                Vector::ZERO,
            );
            wait(ann, bob, 60);
            assert_eq!(works(ann, bob), Some(true));
            dock(bob, entrance);
            wait(ann, bob, 30);
            // Ann goes on until Bob is out.
            let mut frames = 0;
            while bob.behavior() == DOCKING {
                let hit = {
                    let world = ann.cx.core.session.as_ref().unwrap().world_ref();
                    MunCollision {
                        field_00: create_id(b"li_gun01_mark01_ammo"),
                        field_04: ann.ship(),
                        object_id: ring,
                        field_0c: shield_of(world, ring).0,
                        hit_position: [there.x, there.y, there.z],
                    }
                };
                let link = ann.cx.core.link.as_mut().unwrap();
                for _ in 0..3 {
                    let hit = ClientMessage::MunCollision(hit.clone());
                    link.send(ToServer::Client(hit));
                }
                wait(ann, bob, 4);
                frames += 4;
                assert!(frames < 2000, "Bob rides on");
            }
            wait(ann, bob, 30);
            assert_eq!(works(ann, bob), Some(false));
            let away = bob.distance(ring).unwrap();
            assert!((1000.0..4500.0).contains(&away), "{away}");
            assert!(lag(bob) < 20.0, "{}", lag(bob));

            both(ann, bob, "ring's recovery", 3000, |a, b| {
                works(a, b) == Some(true)
            });
            let direction = Vector::new(there.x - start.x, 0.0, there.z - start.z);
            let length = (direction.x * direction.x + direction.z * direction.z).sqrt();
            let back = 500.0 / length;
            let before = Vector::new(
                there.x - direction.x * back,
                there.y,
                there.z - direction.z * back,
            );
            put(bob, before, Vector::ZERO);
            wait(ann, bob, 60);
            dock(bob, ring);
            both(ann, bob, "lane's end", 1500, |_, bob| {
                bob.distance(end).is_some_and(|d| d < 1500.0)
            });
        });
    });
    let _ = fs::remove_dir_all(server);
}

/// What a player keeps whose ship another player destroys: the gun bought
/// just before the launch and the kits, not the goods, which are lost and
/// not left in space (`PlayerData_ReloadShipData`, `EqObj::destroy`). The
/// money stays.
#[test]
fn a_destroyed_player_loses_the_goods_and_keeps_the_guns() {
    if !data_dir().join("INTERFACE").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    }
    let server = std::env::temp_dir().join(format!("outpost-goods-{}", std::process::id()));
    let _ = fs::remove_dir_all(&server);
    let launch = |g: &mut Game<'_, '_>| {
        g.states.set_pending(ClientStateId::Space.raw());
        g.until("space", |g| {
            g.states.current() == Some(EnvironmentKind::Space)
        });
    };
    let wait = |ann: &mut Game<'_, '_>, bob: &mut Game<'_, '_>, count: u32| {
        let mut left = count + 1;
        both(ann, bob, "wait", count + 1, |_, _| {
            left -= 1;
            left == 0
        });
    };
    let install = real_clients::install_dir(&server, false);
    let remote = Remote::real_in(install, server.clone(), 1);
    run("ann", remote, |ann, _| {
        to_the_server_page(ann);
        ann.load_into_the_base_as("Ann");
        ann.stand_in_the_base();
        ann.frames(30);
        let shared = Rc::clone(&ann.remote);
        run_on("bob", shared, |bob, _| {
            to_the_server_page(bob);
            bob.load_into_the_base_as("Bob");
            bob.stand_in_the_base();
            bob.frames(30);
            {
                let link = bob.cx.core.link.as_ref().unwrap();
                let id = link.receiver.login.connection_id;
                let mut remote = ann.remote.borrow_mut();
                let logic = remote.as_mut().unwrap().logic.as_mut().unwrap();
                logic.logic.server_world.forbid_pvp = false;
                game_logic::api::player::adjust_cash(&mut logic.cx(), id, 100_000).unwrap();
            }
            let trader = Dealer::open(bob, 1, 0);
            assert!(trader.buy_good(bob, "commodity_oxygen") < 0);
            let dealer = Dealer::open(bob, 3, 0);
            let weapons = dealer.window(bob, false).filter_weapons;
            dealer.click(bob, false, weapons);
            assert!(dealer.buy_good(bob, "missile01_mark01") < 0);
            let has = |g: &Game<'_, '_>, name: &str| {
                let arch = create_id(name.as_bytes());
                let hold = hold(g).into_iter().filter(|i| i.0 == arch);
                hold.map(|i| i.1).sum::<i32>()
            };
            let all = ["missile01_mark01", "ge_s_repair_01", "commodity_oxygen"];
            assert_eq!(all.map(|name| has(bob, name)), [1, 3, 1]);
            launch(ann);
            launch(bob);
            wait(ann, bob, 300);
            let place = Vector::new(15000.0, 3000.0, -25000.0);
            put(ann, place, Vector::ZERO);
            let ahead = Vector::new(place.x, place.y, place.z - 200.0);
            put(bob, ahead, Vector::ZERO);
            wait(ann, bob, 60);
            let (b, money) = (bob.ship(), purse(bob));
            let there = |g: &Game<'_, '_>| {
                let world = g.cx.core.session.as_ref().unwrap().world_ref();
                world.find(b).is_some()
            };
            for _ in 0..200 {
                if !there(ann) && !there(bob) {
                    break;
                }
                shoot(ann, b);
                wait(ann, bob, 4);
            }
            assert!(!there(ann) && !there(bob), "destroyed");
            wait(ann, bob, 60);
            let world = ann.cx.core.session.as_ref().unwrap().world_ref();
            let objects = world.objects_in(create_id(b"he01")).into_iter();
            let mut objects = objects.filter_map(|h| world.get(h));
            assert!(!objects.any(|o| o.kind == ObjectKind::Loot));

            bob.respawn();
            assert_eq!(all.map(|name| has(bob, name)), [1, 3, 0]);
            assert_eq!(purse(bob), money);
        });
    });
    let _ = fs::remove_dir_all(server);
}

/// The client's texts from their sources in `outdir/data/text`, as `cargo
/// xtask catalog` builds them.
fn real_texts() -> Rc<TextCatalogs> {
    let catalog = |text: String| {
        let module: toml::Table = text.parse().expect("the module's TOML");
        let mut catalog = TextCatalog::new();
        let table = |name: &str| module.get(name).and_then(toml::Value::as_table);
        for (id, value) in table("strings").into_iter().flatten() {
            let text = wide(value.as_str().unwrap_or_default());
            catalog.add_string(id.parse().unwrap(), text).unwrap();
        }
        for (id, value) in table("cards").into_iter().flatten() {
            // The cards keep their byte order mark.
            let units = wide(&format!("\u{feff}{}", value.as_str().unwrap_or_default()));
            let bytes = units.into_iter().flat_map(u16::to_le_bytes).collect();
            catalog.add_card(id.parse().unwrap(), bytes).unwrap();
        }
        catalog
    };
    let mut catalogs = TextCatalogs::new();
    for module in CLIENT_MODULES {
        let file = data_dir().join("text").join(format!("{module}.toml"));
        catalogs.register(fs::read_to_string(file).ok().map(catalog));
    }
    Rc::new(catalogs)
}

/// What the shown widgets below `root` say, each with its name.
fn shown(ui: &Ui, root: NodeId) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut open = vec![root];
    while let Some(id) = open.pop() {
        let Some(node) = ui.node(id).filter(|n| n.flags & VISIBLE != 0) else {
            continue;
        };
        open.extend(ui.children(id));
        let table = |t: &UiFastTable| {
            let rows = t.cells.chunks(t.column_edges.len());
            let rows = rows.map(|row| {
                row.iter()
                    .map(|c| plain(&c.source))
                    .collect::<Vec<_>>()
                    .join(";")
            });
            rows.collect::<Vec<_>>().join(" / ")
        };
        let text = if let Some(t) = ui.widget::<UiFastTable>(id) {
            table(t)
        } else if let Some(t) = ui.widget::<UiScrollTable>(id) {
            table(&t.table)
        } else if let Some(t) = ui.widget::<UiRichTextWin>(id) {
            plain(&t.win.content)
        } else if let Some(t) = ui.widget::<MsgWin>(id) {
            plain(&t.win.content)
        } else if let Some(t) = ui.widget::<RichTextWin>(id) {
            plain(&t.content)
        } else {
            let text = game_app::oracle::tree::node_text(ui, id);
            text.map(String::from_utf16_lossy).unwrap_or_default()
        };
        if !text.trim_matches([' ', ';', '/', '\0']).is_empty() {
            out.push((String::from_utf8_lossy(node.name()).into_owned(), text));
        }
    }
    out
}

/// A draw without a renderer: some windows ask for their numbers and lay
/// themselves out as they are drawn.
struct Draws(QuadHost);

impl DrawHost for Draws {
    fn quads(&mut self) -> &mut neuron_client::ui::quad_batch::QuadBatcher {
        &mut self.0.quads
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

/// The panels of the bar by their commands.
const MAP: u32 = 0x63;
const STATUS: u32 = 0x65;
const INVENTORY: u32 = 0x66;
const LOG: u32 = 0x67;
const CHAT: u32 = 0x68;
const GROUP: u32 = 0x69;
const INFO: u32 = 0x6a;

/// Everything the client's windows say now, once with each of `texts`.
fn says(game: &mut Game<'_, '_>, what: &str, texts: &[&str]) {
    for _ in 0..2 {
        game.frames(30);
        game.ui().draw_all(&mut Draws(QuadHost::default()));
    }
    let roots: Vec<NodeId> = game.ui().registered().collect();
    let roots = roots
        .into_iter()
        .filter(|&id| game.cx.interface.parent(id).is_none());
    let said: Vec<_> = roots.flat_map(|id| shown(&game.cx.interface, id)).collect();
    for text in texts {
        let there = said.iter().any(|(_, t)| t.contains(text));
        assert!(there, "{what} does not say {text:?}: {said:#?}");
    }
}

/// The panel opened, read and closed.
fn panel(game: &mut Game<'_, '_>, what: &str, command: u32, texts: &[&str]) {
    let events = Rc::clone(&game.cx.core.events);
    assert!(dispatch(game.ui(), &events, command, 1), "{what} opens");
    says(game, what, texts);
    assert!(dispatch(game.ui(), &events, command, 1), "{what} closes");
    game.frames(60);
}

/// Every window two players use on a server, with the interface's own
/// texts and something in it: the dealers, the job board, the bar's seven
/// panels in the base and in space, the cargo scanner and the trade. (How
/// they look is in the pictures of `g6_real_clients_windows.rs`.)
#[test]
fn every_window_says_what_it_should() {
    if !data_dir().join("INTERFACE").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    }
    let server = std::env::temp_dir().join(format!("outpost-windows-{}", std::process::id()));
    let _ = fs::remove_dir_all(&server);
    let install = real_clients::install_dir(&server, false);
    let remote = Remote::real_in(install, server.clone(), 1);
    let remote = Rc::new(RefCell::new(Some(remote)));
    let texts = real_texts();
    let wait = |ann: &mut Game<'_, '_>, bob: &mut Game<'_, '_>, count: u32| {
        let mut left = count + 1;
        both(ann, bob, "wait", count + 1, |_, _| {
            left -= 1;
            left == 0
        });
    };
    let launch = |g: &mut Game<'_, '_>| {
        g.states.set_pending(ClientStateId::Space.raw());
        g.until("space", |g| {
            g.states.current() == Some(EnvironmentKind::Space)
        });
    };
    let own = [
        "INVENTORY",
        "SHIP INFOCARD",
        "Civilian Starflier",
        "Justice Mk I (Class 1)",
        "Gun/Missile-Class 2",
        "Gun/Missile-Class 3",
        "Mine",
        "Countermeasure",
        "Cargo Space",
    ];
    let first = Some(Rc::clone(&texts));
    run_with("ann", Rc::clone(&remote), first, |ann, _| {
        to_the_server_page(ann);
        ann.load_into_the_base_as("Ann");
        ann.stand_in_the_base();
        ann.frames(30);
        let trader = Dealer::open(ann, 1, 0);
        let welcome = ["DEALER", "WELCOME TO THE", "PLANET WHITEHARBOR"];
        says(ann, "the commodity trader", &welcome);
        says(ann, "its list", &["COMMODITY TRADER", "Boron", "$155"]);
        assert!(trader.buy_good(ann, "commodity_oxygen") < 0);
        let bought = [
            "Oxygen",
            "BUY",
            "Select Quantity",
            "Total:",
            "CREDITS $1,995",
        ];
        says(ann, "a purchase", &bought);
        Dealer::open(ann, 3, 0);
        says(ann, "the equipment dealer", &welcome);
        says(
            ann,
            "its list",
            &["EQUIPMENT DEALER", "Lavablade Mk I (Class 1)", "$500"],
        );
        // The player's own mounts beside it (PT294).
        says(ann, "the own list", &own[3..]);
        Dealer::open(ann, 2, 0);
        let package = [
            "Cargo Transfer",
            "SHIP PRICE $7,600",
            "more credits to purchase the ship.",
            "Cruise Disruptor",
            "Justice Mk I (Class 1)",
        ];
        says(ann, "the ship dealer's package", &package);
        ann.pause_menu(1);
        ann.character_page();
        ann.load_the_first();
        ann.stand_in_the_base();

        run_with("bob", remote, Some(texts), |bob, _| {
            to_the_server_page(bob);
            bob.load_into_the_base_as("Bob");
            bob.stand_in_the_base();
            wait(ann, bob, 60);
            give_ship_models(ann);
            give_ship_models(bob);
            ann.type_line("/invite Bob");
            wait(ann, bob, 30);
            let invitation = [
                "ATTENTION REQUIRED",
                "You have received a group invitation from:",
                "ACCEPT INVITATION",
                "DECLINE INVITATION",
            ];
            panel(bob, "the invitation", GROUP, &invitation);
            assert!(bob.cx.core.chat.borrow_mut().answer_request(true));
            wait(ann, bob, 30);
            ann.type_line("/g hello group");
            wait(ann, bob, 30);

            // The board, whose first job Ann takes for both.
            let base = ann.cx.core.location.current_base;
            let input = |ann: &Game<'_, '_>| {
                let location = &ann.cx.core.link.as_ref().unwrap().receiver.location;
                let offers = &location.base(base)?.mission_offers;
                offers.complete.then(|| MissionVendorInput {
                    offers: offers.values().cloned().collect(),
                    ship_arch_id: 1,
                    no_missions_reason: location.vendor_why_empty,
                })
            };
            both(ann, bob, "offers", 900, |ann, _| input(ann).is_some());
            let offers = input(ann).unwrap();
            let board = mission_vendor::open(ann.ui(), offers).expect("the board");
            let window = ann.ui().widget::<NnMissionVendor>(board).unwrap();
            let summary = window.summary_boxes[0].expect("on the first page");
            let accept = window.accept_button.unwrap();
            for from in [summary, accept] {
                if from == accept {
                    let job = [
                        "JOB BOARD",
                        "ACCEPT JOB",
                        "Cinderwell System",
                        "Difficulty : ",
                    ];
                    says(ann, "the job board", &job);
                }
                let click = Property::FromChild {
                    msg: 0x26,
                    from,
                    value: 0,
                };
                ann.ui().property(board, click);
            }
            wait(ann, bob, 120);

            let chat = [
                "PRIVATE CHANNELS (2)",
                "BROADCAST CHANNELS",
                "Group Channel",
                "System Channel",
                "Ann;;;",
                "Bob;;;",
                ";1;1;Cinderwell",
                "Ann: hello group",
            ];
            let group = ["LEAVE GROUP", "There are no outstanding trade requests"];
            let map = ["CINDERWELL", "OBJECTIVE 1", "Abort Mission"];
            let status = [
                "PLAYER STATUS",
                "REPUTATION",
                "Helion Police, Inc.",
                "Current Level:",
                "Bases Visited:",
            ];
            let log = ["NEURAL NET LOG", "OBJECTIVE:", "Reward : "];
            let base = [
                "CURRENT INFORMATION",
                "Planet Whiteharbor",
                "Ships For Sale",
            ];
            // Bob, who did not take the job himself, and Ann in space.
            panel(
                bob,
                "the map in the base",
                MAP,
                &[&map[..], &["Launch to space"]].concat(),
            );
            panel(bob, "the status", STATUS, &status);
            panel(
                bob,
                "the inventory",
                INVENTORY,
                &[&own[..], &["CREDITS $2,000"]].concat(),
            );
            panel(bob, "the log", LOG, &log);
            panel(bob, "the chat", CHAT, &chat);
            panel(bob, "the group", GROUP, &group);
            panel(bob, "the information", INFO, &base);

            launch(ann);
            launch(bob);
            wait(ann, bob, 200);
            let meet = |ann: &mut Game<'_, '_>, bob: &mut Game<'_, '_>| {
                let place = Vector::new(15000.0, 3000.0, -25000.0);
                put(ann, place, Vector::ZERO);
                put(
                    bob,
                    Vector::new(place.x, place.y, place.z - 200.0),
                    Vector::ZERO,
                );
                wait(ann, bob, 60);
                let list = ann.ui().find_by_name(contact_list::NAME).unwrap();
                let list = ann.ui().widget_mut::<contact_list::HudContactList>(list);
                list.unwrap().pending_select = Some(bob.ship());
                wait(ann, bob, 10);
            };
            meet(ann, bob);
            panel(ann, "the map in space", MAP, &map);
            panel(ann, "the status", STATUS, &status);
            panel(
                ann,
                "the inventory",
                INVENTORY,
                &[&own[..], &["CREDITS $1,995"]].concat(),
            );
            panel(ann, "the log", LOG, &log);
            panel(ann, "the chat", CHAT, &chat);
            panel(ann, "the group", GROUP, &group);
            let target = ["STARFLIER", "Pilot: Bob", "ATTITUDE: ", "Shield: 100"];
            panel(ann, "the target's information", INFO, &target);

            meet(ann, bob);
            ann.press("USER_SCAN_CARGO");
            wait(ann, bob, 30);
            says(ann, "the scanner", &["SCAN CARGO", "Civilian Starflier"]);
            ann.press("USER_CANCEL");
            wait(ann, bob, 60);

            // The ships drift meanwhile, and a request ends beyond 1500 m.
            meet(ann, bob);
            ann.press("USER_TRADE_REQUEST");
            wait(ann, bob, 30);
            let request = ["You have received a trade request from:", "ACCEPT REQUEST"];
            panel(bob, "the trade request", GROUP, &request);
            assert!(bob.cx.core.chat.borrow_mut().answer_request(true));
            wait(ann, bob, 90);
            let book = trade::book(ann.ui()).expect("the trade");
            assert!(book.pick(Side::Mine, (0, 0)), "the credits");
            book.set_quantity(123);
            book.accept_quantity();
            wait(ann, bob, 60);
            let trade = [
                "TRADE",
                "Ann",
                "Bob",
                "NOT ACCEPTED",
                "ACCEPT TRADE",
                "CREDITS $",
                "123",
                "Shield Battery",
                "Nanobots",
            ];
            says(ann, "Ann's trade", &trade);
            says(bob, "Bob's trade", &trade);
        });
    });
    let _ = fs::remove_dir_all(server);
}

/// The loot of a computer's ship that two players destroyed: each container
/// is there for both, both reach for it at once, and what was in it is in
/// one hold afterwards.
#[test]
fn two_players_reach_for_a_destroyed_ships_loot() {
    if !data_dir().join("INTERFACE").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    }
    let server = std::env::temp_dir().join(format!("outpost-npc-loot-{}", std::process::id()));
    let _ = fs::remove_dir_all(&server);
    let launch = |g: &mut Game<'_, '_>| {
        g.states.set_pending(ClientStateId::Space.raw());
        g.until("space", |g| {
            g.states.current() == Some(EnvironmentKind::Space)
        });
    };
    let wait = |ann: &mut Game<'_, '_>, bob: &mut Game<'_, '_>, count: u32| {
        let mut left = count + 1;
        both(ann, bob, "wait", count + 1, |_, _| {
            left -= 1;
            left == 0
        });
    };
    run("ann", Remote::real(server.clone()), |ann, _| {
        to_the_server_page(ann);
        ann.load_into_the_base_as("Ann");
        ann.stand_in_the_base();
        ann.frames(30);
        let shared = Rc::clone(&ann.remote);
        run_on("bob", shared, |bob, _| {
            to_the_server_page(bob);
            bob.load_into_the_base_as("Bob");
            bob.stand_in_the_base();
            bob.frames(30);
            launch(ann);
            launch(bob);
            wait(ann, bob, 200);
            // The richer the players near by, the more a ship drops
            // (`FSpaceSupport::PrepareLoot`).
            {
                let mut remote = ann.remote.borrow_mut();
                let logic = remote.as_mut().unwrap().logic.as_mut().unwrap();
                let ids: Vec<u32> = logic.logic.players.active_ids().collect();
                for id in ids {
                    let cx = &mut logic.cx();
                    game_logic::api::player::adjust_cash(cx, id, 2_000_000).unwrap();
                }
            }
            // The ships the two destroyed. Others fight in the system too, and
            // what those drop is no part of this: a client hears of a
            // container only from 2500 m on.
            let targets = std::cell::RefCell::new(Vec::new());
            // Their containers with the contents, the same everywhere.
            let floating = |ann: &Game<'_, '_>, bob: &Game<'_, '_>| {
                let look = |w: &World| {
                    let objects = w.objects_in(create_id(b"he01")).into_iter();
                    let objects = objects.filter_map(|h| w.get(h));
                    let loot = objects.filter_map(|o| match &o.data {
                        KindData::Loot(l) if targets.borrow().contains(&l.owner_id) => {
                            Some((o.simple.id, l.contents_arch, l.units))
                        }
                        _ => None,
                    });
                    loot.collect::<Vec<_>>()
                };
                let remote = ann.remote.borrow();
                let served = look(&remote.as_ref().unwrap().logic.as_ref().unwrap().world);
                let sessions = [&ann.cx.core.session, &bob.cx.core.session];
                let own = sessions.map(|s| look(s.as_ref().unwrap().world_ref()));
                (own[0] == served && own[1] == served).then_some(served)
            };
            let mut loot = Vec::new();
            for _ in 0..20 {
                let players = [ann.ship(), bob.ship()];
                let objects = &ann.cx.core.link.as_ref().unwrap().receiver.objects;
                let ids = objects.bucket(ClientObjectKind::Ship).map(|(_, o)| o.id);
                let far = |id: &u32| ann.distance(*id).unwrap_or(f32::MAX);
                let nearest = ids
                    .filter(|id| !players.contains(id))
                    .min_by(|a, b| far(a).total_cmp(&far(b)));
                let target = nearest.expect("traffic at the base");
                targets.borrow_mut().push(target);
                for shots in 0..200 {
                    let world = ann.cx.core.session.as_ref().unwrap().world_ref();
                    let Some(ship) = world.find(target).and_then(|h| world.get(h)) else {
                        break;
                    };
                    let at = ship.engine.position;
                    if shots % 20 == 0 {
                        put(ann, Vector::new(at.x, at.y + 150.0, at.z), Vector::ZERO);
                        put(
                            bob,
                            Vector::new(at.x, at.y + 150.0, at.z + 60.0),
                            Vector::ZERO,
                        );
                    }
                    shoot(ann, target);
                    shoot(bob, target);
                    wait(ann, bob, 4);
                }
                wait(ann, bob, 40);
                loot = floating(ann, bob).expect("the same for all");
                if !loot.is_empty() {
                    break;
                }
            }
            assert!(!loot.is_empty(), "a ship that drops something");
            let has = |g: &Game<'_, '_>, arch: u32| {
                let hold = hold(g).into_iter().filter(|i| i.0 == arch);
                hold.map(|i| i.1).sum::<i32>()
            };
            let archs: std::collections::BTreeSet<u32> = loot.iter().map(|l| l.1).collect();
            let held = |ann: &Game<'_, '_>, bob: &Game<'_, '_>| {
                let count = |&arch: &u32| has(ann, arch) + has(bob, arch);
                archs.iter().map(count).collect::<Vec<i32>>()
            };
            let before = held(ann, bob);
            ann.press("USER_COLLECT_LOOT");
            bob.press("USER_COLLECT_LOOT");
            both(ann, bob, "catch", 300, |ann, bob| {
                floating(ann, bob).is_some_and(|l| l.is_empty())
            });
            wait(ann, bob, 60);
            let caught = archs.iter().map(|arch| {
                let units = loot.iter().filter(|l| l.1 == *arch).map(|l| l.2);
                i32::try_from(units.sum::<u32>()).unwrap()
            });
            let after: Vec<i32> = before.iter().zip(caught).map(|(b, c)| b + c).collect();
            assert_eq!(held(ann, bob), after, "{loot:x?}");
        });
    });
    let _ = fs::remove_dir_all(server);
}
