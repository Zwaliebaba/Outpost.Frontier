//! The multiplayer chat (`game_app::chat`, P6.1) on the original data in
//! `outdir/`: the message window, the input line opened by `USER_CHAT` and
//! the NeuroNet panel the bar opens on `USER_CHAT_WINDOW` (0x68), on the
//! engine's UI manager (the recording backend, the fake font backend).

use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use game_app::boot_interface;
use game_app::chat::control::ChatControl;
use game_app::chat::state::{Chat, ChatHandle, GROUP, SYSTEM};
use game_app::chat::{group, group_control, text_input, window};
use game_app::hud_events::{EventServices, HudEvents, USER_CHAT, dispatch};
use game_app::neuronet::main_button::BarGates;
use game_app::neuronet::{self, PanelInputs, SharedPanelMaker, main_button};
use game_sim::protocol::CommonMessage;
use game_sim::protocol::rdl::{RdlRecord, read_records, write_records};
use neuron_client::engine::{Engine, EngineConfig};
use neuron_client::render::ff::device::RecordingBackend;
use neuron_client::text::font::fake::FakeBackend;
use neuron_client::text::rdl::{RdlNode, RenderDisplayList};
use neuron_client::ui::controls::fast_table::UiScrollTable;
use neuron_client::ui::controls::msg_win::MsgWin;
use neuron_client::ui::controls::rich_text_win::RichTextWin;
use neuron_client::ui::montage;
use neuron_client::ui::services::UiServices;
use neuron_client::ui::shape::FixedTextures;
use neuron_client::ui::tree::{ACTIVE, ChildMessage, NodeId, Property, QuadHost, Ui, VISIBLE};
use neuron_client::window::DisplayMode;
use neuron_core::catalog::{CLIENT_MODULES, TextCatalog, TextCatalogs};
use neuron_core::vfs::Host;

fn data_dir() -> PathBuf {
    std::env::var_os("OUTPOST_DATA_DIR").map_or_else(
        || PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../outdir/data"),
        PathBuf::from,
    )
}

struct DataFiles(PathBuf);

impl UiServices for DataFiles {
    fn data_file(&mut self, path: &[u8]) -> Option<Vec<u8>> {
        let rel: Vec<u8> = path
            .iter()
            .map(|&b| if b == b'\\' { b'/' } else { b })
            .collect();
        let found = Host::new(self.0.clone()).locate(&rel).ok().flatten()?;
        fs::read(found.path).ok()
    }
}

/// The byte-order mark the catalog build puts before a card.
const CARD_BOM: [u8; 2] = [0xFF, 0xFE];

/// A module's catalog built from its TOML source as `cargo xtask catalog`
/// builds it.
fn catalog(text: &str) -> TextCatalog {
    let module: toml::Table = text.parse().expect("the module's TOML");
    let mut catalog = TextCatalog::new();
    let table = |name: &str| {
        module
            .get(name)
            .and_then(toml::Value::as_table)
            .cloned()
            .unwrap_or_default()
    };
    for (id, value) in table("strings") {
        let units = value.as_str().unwrap_or_default().encode_utf16().collect();
        catalog.add_string(id.parse().unwrap(), units).unwrap();
    }
    for (id, value) in table("cards") {
        let mut bytes = CARD_BOM.to_vec();
        bytes.extend(
            value
                .as_str()
                .unwrap_or_default()
                .encode_utf16()
                .flat_map(u16::to_le_bytes),
        );
        catalog.add_card(id.parse().unwrap(), bytes).unwrap();
    }
    catalog
}

/// The client's modules from `outdir/data/text`, in the client's order.
fn catalogs() -> TextCatalogs {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../outdir/data/text");
    let mut catalogs = TextCatalogs::new();
    for module in CLIENT_MODULES {
        let text = fs::read_to_string(dir.join(format!("{module}.toml"))).ok();
        catalogs.register(text.as_deref().map(catalog));
    }
    catalogs
}

fn engine() -> Option<Engine<RecordingBackend>> {
    let top = data_dir().join("..");
    let (Ok(engine_ini), Ok(client_ini)) = (
        fs::read(top.join("NeuronComponents.ini")),
        fs::read(top.join("OutpostFrontier.ini")),
    ) else {
        println!("notice: outdir/ has no data; nothing was built");
        return None;
    };
    if !data_dir().join("INTERFACE").is_dir() {
        println!("notice: outdir/ has no data; nothing was built");
        return None;
    }
    let mode = DisplayMode {
        width: 1024,
        height: 768,
        fullscreen: false,
    };
    let mut config = EngineConfig::new(data_dir(), mode);
    config.engine_ini = Some(engine_ini);
    config.client_ini = Some(client_ini);
    config.font_backend = Some(Box::new(FakeBackend::default()));
    Some(Engine::new(config, RecordingBackend::default()).expect("the engine"))
}

/// The bar's chat command (`USER_CHAT_WINDOW`).
const USER_CHAT_WINDOW: u32 = 0x68;
/// The bar's group command.
const USER_GROUP_WINDOW: u32 = 0x69;
/// More frames than the bar's slide and scale take.
const PANEL_FRAMES: u32 = 120;

/// A multiplayer client's interface with a chat of three players: the
/// client itself (2), Ada (5) and Ben (6).
struct Client {
    engine: Engine<RecordingBackend>,
    events: Rc<RefCell<HudEvents>>,
    chat: ChatHandle,
}

fn units(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

/// A list's text.
fn text_of(list: &RenderDisplayList) -> String {
    let mut out = String::new();
    for node in &list.nodes {
        match node {
            RdlNode::Text(t) | RdlNode::TextPtr(t) => out.push_str(&String::from_utf16_lossy(t)),
            RdlNode::Ref(inner) => out.push_str(&text_of(inner)),
            RdlNode::Paragraph => out.push('\n'),
            _ => {}
        }
    }
    out
}

impl Client {
    fn new() -> Option<Self> {
        let mut engine = engine()?;
        let ui = engine.ui_mut().expect("the UI manager");
        let mut files = DataFiles(data_dir());
        let textures = files.data_file(montage::BUTTON_TEXTURES_INI);
        let tiles = files.data_file(montage::BUTTON_MONTAGE_INI);
        ui.montage.load(
            textures.as_deref(),
            tiles.as_deref(),
            &mut FixedTextures {
                size: (256, 256),
                ..FixedTextures::default()
            },
        );
        ui.catalogs = Some(Rc::new(catalogs()));
        let mut chat = Chat::new(ui.catalogs.as_deref());
        chat.connection = 2;
        for (player, name, rank) in [(2, "Me", 1), (5, "Ada", 10), (6, "Ben", 3)] {
            chat.player_joined(&units(name), player, false);
            chat.set_player_rank(player, rank);
        }
        let chat: ChatHandle = Rc::new(RefCell::new(chat));
        let events = Rc::new(RefCell::new(HudEvents::with_static_handlers()));
        events.borrow_mut().chat = Rc::clone(&chat);
        ui.services = Box::new(EventServices {
            inner: Box::new(files),
            events: Rc::clone(&events),
        });
        boot_interface::register(&mut ui.factory);
        neuronet::register(&mut ui.factory);
        boot_interface::create(ui);
        group_control::bind(ui, &chat);
        let mut bar = None;
        main_button::system_init(ui, &mut bar, true, false);
        ui.cursor_drawn = true;
        main_button::set_gates(
            ui,
            bar,
            BarGates {
                docked: true,
                ..BarGates::default()
            },
        );
        main_button::set_panel_maker(
            ui,
            bar,
            Box::new(SharedPanelMaker(
                Rc::new(RefCell::new(PanelInputs::default())),
                Rc::clone(&chat),
            )),
        );
        Some(Self {
            engine,
            events,
            chat,
        })
    }

    fn ui(&mut self) -> &mut Ui {
        self.engine.ui_mut().expect("the UI manager")
    }

    /// The chat's calls, an update and a draw.
    fn frame(&mut self) {
        let chat = Rc::clone(&self.chat);
        let ui = self.ui();
        window::sync(ui, &chat);
        ui.update_all(1.0 / 30.0);
        ui.draw_all(&mut QuadHost::default());
    }

    fn shown(&mut self, name: &[u8]) -> bool {
        let ui = self.ui();
        ui.find_by_name(name)
            .and_then(|id| ui.node(id))
            .is_some_and(|n| n.flags & VISIBLE != 0)
    }

    /// A key down (event 1).
    fn key(&mut self, key: u32) {
        let events = Rc::clone(&self.events);
        {
            let mut e = events.borrow_mut();
            e.record.key = key;
            e.record.down = true;
        }
        assert!(dispatch(self.ui(), &events, 1, 1), "the line takes the key");
    }

    fn type_text(&mut self, text: &str) {
        let events = Rc::clone(&self.events);
        for unit in text.encode_utf16() {
            events.borrow_mut().record.wparam = u32::from(unit);
            assert!(dispatch(self.ui(), &events, 2, 1));
        }
    }

    /// One of the bar's commands, and the frames the panel's way takes.
    fn toggle_panel(&mut self, command: u32) {
        let events = Rc::clone(&self.events);
        events.borrow_mut().record.down = true;
        assert!(dispatch(self.ui(), &events, command, 1));
        for _ in 0..PANEL_FRAMES {
            self.frame();
        }
    }

    fn list(&mut self, name: &[u8]) -> NodeId {
        self.ui().find_by_name(name).expect("the list")
    }

    fn cell(&mut self, list: NodeId, row: u32, column: u32) -> String {
        let table = &mut self
            .ui()
            .widget_mut::<UiScrollTable>(list)
            .expect("a scroll table")
            .table;
        text_of(&table.cell_mut(row, column).expect("a cell").source)
    }

    /// The names of the players' list from the top.
    fn names(&mut self) -> Vec<String> {
        let list = self.list(b"PrivateList");
        [1, 3, 5].map(|row| self.cell(list, row, 0)).to_vec()
    }

    /// A press on a list's row, as its window tells its parent.
    fn press_row(&mut self, list: NodeId, row: u32) {
        self.ui().with_widget(list, (), |w, ui| {
            let table = w.as_any_mut().downcast_mut::<UiScrollTable>().unwrap();
            assert!(table.select_row(ui, list, row));
        });
    }
}

#[test]
fn the_message_window_shows_the_recent_messages_while_it_is_wanted() {
    let Some(mut client) = Client::new() else {
        return;
    };
    client.chat.borrow_mut().create_window();
    client.chat.borrow_mut().show_window(false);
    client.frame();
    assert!(!client.shown(window::CLASS));
    client.chat.borrow_mut().show_window(true);
    let (data, _) = write_records(&[RdlRecord::Text(units("Ada: hello"))], 0x400);
    client.chat.borrow_mut().receive(&data);
    client.frame();
    assert!(client.shown(window::CLASS));
    let ui = client.ui();
    let id = window::find(ui).unwrap();
    let content = |ui: &Ui| text_of(&ui.widget::<MsgWin>(id).unwrap().win.content);
    assert_eq!(content(ui), "Ada: hello\n");
    client.chat.borrow_mut().now_ms = 11_000;
    client.frame();
    assert_eq!(content(client.ui()), "");
    // A new connection hides it, a single-player game drops it.
    client.chat.borrow_mut().reset();
    client.frame();
    assert!(!client.shown(window::CLASS));
    client.chat.borrow_mut().destroy_window();
    client.frame();
    assert!(window::find(client.ui()).is_none());
}

#[test]
fn a_typed_line_goes_to_its_target_and_closes() {
    let Some(mut client) = Client::new() else {
        return;
    };
    let events = Rc::clone(&client.events);
    // Without a wanted window (single player) the command is not taken.
    assert!(!dispatch(client.ui(), &events, USER_CHAT, 1));
    client.chat.borrow_mut().create_window();
    client.chat.borrow_mut().show_window(true);
    client.frame();
    assert!(dispatch(client.ui(), &events, USER_CHAT, 1));
    client.frame();
    assert!(client.shown(text_input::NAME));
    client.type_text("hi");
    client.key(0x0D);
    assert!(!client.shown(text_input::NAME));
    let sent = client.chat.borrow_mut().outbox.pop();
    let Some(CommonMessage::ChatMsg(sent)) = sent else {
        panic!("no message");
    };
    assert_eq!(sent.target_id, SYSTEM);
    assert_eq!(
        read_records(&sent.data).0,
        [RdlRecord::Style(0xD801), RdlRecord::Text(units("hi"))]
    );
    // Down goes to the player with the highest id; Escape sends nothing.
    assert!(dispatch(client.ui(), &events, USER_CHAT, 1));
    client.key(0x28);
    let ui = client.ui();
    let line = ui.find_by_name(text_input::NAME).unwrap();
    let line = ui.widget::<text_input::ChatTextInput>(line).unwrap();
    assert_eq!(line.target, 6);
    assert_eq!(text_of(&line.edit.prefix), " Ben->");
    client.type_text("x");
    client.key(0x1B);
    assert!(!client.shown(text_input::NAME));
    assert!(client.chat.borrow().outbox.is_empty());
    // The game's keys reach the game again.
    assert!(events.borrow().input_focus().is_none());
}

#[test]
fn the_panel_lists_the_players_and_a_row_sets_the_target() {
    let Some(mut client) = Client::new() else {
        return;
    };
    client.chat.borrow_mut().create_window();
    client.chat.borrow_mut().show_window(true);
    client.toggle_panel(USER_CHAT_WINDOW);
    assert!(client.shown(b"ChatControl"));
    // The message window makes way for the panel.
    assert!(!client.shown(window::CLASS));
    let title = client.list(b"PrivateTitle");
    let title = text_of(&client.ui().widget::<RichTextWin>(title).unwrap().content);
    assert!(title.ends_with(" (3)"), "{title}");
    // The client first; the others by the group, which is none's, so in
    // the C runtime's order.
    let players = client.list(b"PrivateList");
    assert_eq!(client.names()[0], "Me");
    let panel = client.list(b"ChatControl");
    // A press on the rank's heading sorts by it, from the highest down; a
    // second one turns the order round.
    let press = ChildMessage::TableCellPress {
        from: players,
        cell: 2,
    };
    assert!(client.ui().send_child_message(panel, &press));
    assert_eq!(client.names(), ["Me", "Ada", "Ben"]);
    assert_eq!(client.cell(players, 4, 2), "10");
    assert!(client.ui().send_child_message(panel, &press));
    assert_eq!(client.names(), ["Me", "Ben", "Ada"]);
    // A press on Ben's row writes to Ben; his row stays selected.
    client.press_row(players, 3);
    assert_eq!(client.chat.borrow().target, 6);
    let selected = |c: &mut Client, list| {
        let table = &c.ui().widget::<UiScrollTable>(list).unwrap().table;
        table.selected_row()
    };
    assert_eq!(selected(&mut client, players), Some(3));
    // The group's channel is dead without a group, the system's is not.
    let channels = client.list(b"BroadcastList");
    let live = |c: &mut Client, row| {
        let table = &mut c.ui().widget_mut::<UiScrollTable>(channels).unwrap().table;
        table.row_mut(row).unwrap().selectable
    };
    assert_eq!((live(&mut client, 0), live(&mut client, 1)), (false, true));
    client.press_row(channels, 1);
    assert_eq!(client.chat.borrow().target, SYSTEM);
    assert_eq!(selected(&mut client, players), None);
    client.chat.borrow_mut().group.insert(5);
    // Ben leaves: the table changed, so the lists are filled again.
    client.chat.borrow_mut().player_left(6, true);
    client.frame();
    assert!(live(&mut client, 0), "the group's channel ({GROUP:#x})");
    assert_eq!(client.names(), ["Me", "Ada", ""]);
    // Closed, the panel is kept and the message window comes back.
    client.toggle_panel(USER_CHAT_WINDOW);
    assert!(!client.shown(b"ChatControl"));
    assert!(client.shown(window::CLASS));
    let ui = client.ui();
    assert!(ui.widget::<ChatControl>(panel).is_some());
    client.toggle_panel(USER_CHAT_WINDOW);
    assert_eq!(client.list(b"ChatControl"), panel);
    assert!(client.shown(b"ChatControl"));
}

#[test]
fn an_invitation_lights_the_bar_and_is_answered_in_the_group_window() {
    let Some(mut client) = Client::new() else {
        return;
    };
    let display = |c: &mut Client| {
        let id = c.list(b"RequestDisplay");
        text_of(&c.ui().widget::<RichTextWin>(id).unwrap().content)
    };
    let mesh = |c: &mut Client| {
        let button = c.list(b"NNGroupButton");
        let path = c.ui().win_control(button).unwrap().mesh_path.clone();
        String::from_utf8(path).unwrap()
    };
    let active = |c: &mut Client, name: &[u8]| {
        let id = c.list(name);
        c.ui().node(id).unwrap().flags & ACTIVE != 0
    };
    client.frame();
    let none = display(&mut client);
    assert!(mesh(&mut client).ends_with("NN_request.3db"));
    assert!(!active(&mut client, b"BtnAccept") && !active(&mut client, b"BtnLeave"));
    let wire = |opcode: u32, player: u32| [opcode.to_le_bytes(), player.to_le_bytes()].concat();
    client.chat.borrow_mut().group_message(&wire(4, 5));
    client.chat.borrow_mut().group_message(&wire(4, 6));
    client.frame();
    assert!(display(&mut client).ends_with("\nAda"));
    assert!(mesh(&mut client).ends_with("NN_grouprequest.3db"));
    // The window keeps the oldest one while it is open.
    client.toggle_panel(USER_GROUP_WINDOW);
    assert!(client.shown(group_control::CLASS));
    client.chat.borrow_mut().now_ms = 60_000;
    client.frame();
    let click = |c: &mut Client, name: &[u8]| {
        let window = c.list(group_control::CLASS);
        let from = c.list(name);
        let property = Property::FromChild {
            msg: 0x26,
            from,
            value: 0,
        };
        c.ui().property(window, property);
    };
    click(&mut client, b"BtnDecline");
    assert!(display(&mut client).ends_with("\nBen"));
    assert!(client.chat.borrow().outbox.is_empty());
    click(&mut client, b"BtnAccept");
    assert_eq!(
        client.chat.borrow_mut().outbox.pop(),
        Some(group::message(group::command::JOIN, 6))
    );
    assert_eq!(display(&mut client), none);
    // The last answer closes the panel; the button is plain again.
    for _ in 0..PANEL_FRAMES {
        client.frame();
    }
    assert!(!client.shown(group_control::CLASS));
    assert!(mesh(&mut client).ends_with("NN_request.3db"));
    client.chat.borrow_mut().group_message(&wire(5, 6));
    client.frame();
    assert!(active(&mut client, b"BtnLeave"));
    click(&mut client, b"BtnLeave");
    assert_eq!(
        client.chat.borrow_mut().outbox.pop(),
        Some(group::message(group::command::LEAVE, 2))
    );
}
