//! The account page (`game_app::intro::account_select`, menu state 6) and the
//! server page (`game_app::intro::server_select`, menu state 5) on the
//! original data in `outdir/`: its widgets, the slide, the table's rows and
//! order, the selection and its details, Refresh and Back.

use std::cell::{Cell, RefCell};
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use game_app::address_book::{AddressBook, EntryId};
use game_app::intro::account_select::{self, AccountStore, PageAccountSelect};
use game_app::intro::server_filter_dialog::{self, ServerFilterDialog};
use game_app::intro::server_select::{
    CMD_ADD, CMD_CONNECT, CMD_MAIN_MENU, CMD_REFRESH, CMD_REMOVE, CMD_SET_FILTER, ConnectRequest,
    MSG_CLICK, PageServerSelect, ServerList, ServerRow, TableView, enter_server_page, make_page,
};
use game_app::intro::type_select::PACKED_VERSION;
use game_app::neuronet::{error, prompt};
use neuron_client::net::LoginName;
use neuron_client::text::rdl::{RdlNode, RenderDisplayList};
use neuron_client::ui::control::{ControlMesh, MeshLoader};
use neuron_client::ui::controls::button::{ButtonWidget, ToggleButtonWidget};
use neuron_client::ui::controls::fast_table::{TableEdges, UiFastTable};
use neuron_client::ui::controls::rich_text_edit::{RichTextEditWin, UiTextEdit};
use neuron_client::ui::controls::rich_text_win::RichTextWin;
use neuron_client::ui::controls::text_control::TextControlWidget;
use neuron_client::ui::controls::ui_rich_text::{UiRichTextWin, UiTextMsgButton};
use neuron_client::ui::controls::wire::WireWidget;
use neuron_client::ui::message::{KeyMods, MouseButton};
use neuron_client::ui::services::{HudRecord, UiServices};
use neuron_client::ui::tree::{ACTIVE, ChildMessage, NodeId, Ui, VISIBLE};
use neuron_client::ui::widescreen::Surface;
use neuron_core::catalog::{CLIENT_MODULES, TextCatalog, TextCatalogs};
use neuron_core::math::{Matrix, Transform, Vector};
use neuron_core::vfs::Host;

/// The byte-order mark the catalog build puts before a card.
const CARD_BOM: [u8; 2] = [0xFF, 0xFE];

fn data_dir() -> PathBuf {
    std::env::var_os("OUTPOST_DATA_DIR").map_or_else(
        || PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../outdir/data"),
        PathBuf::from,
    )
}

/// A mesh instance that only exists.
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

/// The files, and who has the input focus.
struct DataFiles(PathBuf, Rc<Cell<Option<NodeId>>>);

impl UiServices for DataFiles {
    fn push_input_focus(&mut self, node: NodeId) {
        self.1.set(Some(node));
    }
    fn pop_input_focus(&mut self, node: NodeId) {
        if self.1.get() == Some(node) {
            self.1.set(None);
        }
    }
    fn data_file(&mut self, path: &[u8]) -> Option<Vec<u8>> {
        let rel: Vec<u8> = path
            .iter()
            .map(|&b| if b == b'\\' { b'/' } else { b })
            .collect();
        let found = Host::new(self.0.clone()).locate(&rel).ok().flatten()?;
        fs::read(found.path).ok()
    }
}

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
fn catalogs() -> Option<TextCatalogs> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../outdir/data/text");
    if !dir.is_dir() || !data_dir().join("INTERFACE").is_dir() {
        println!("notice: outdir/ has no data; nothing was built");
        return None;
    }
    let mut catalogs = TextCatalogs::new();
    for module in CLIENT_MODULES {
        let text = fs::read_to_string(dir.join(format!("{module}.toml"))).ok();
        catalogs.register(text.as_deref().map(catalog));
    }
    Some(catalogs)
}

fn ui(focus: &Rc<Cell<Option<NodeId>>>) -> Option<Ui> {
    let mut ui = Ui::new(Surface::new(1024, 768));
    ui.catalogs = Some(Rc::new(catalogs()?));
    ui.services = Box::new(DataFiles(data_dir(), Rc::clone(focus)));
    ui.mesh_loader = Some(Box::new(NoMesh));
    Some(ui)
}

/// A list the test fills; it sorts by name only.
#[derive(Default)]
struct List {
    rows: Vec<ServerRow>,
    changed: bool,
    resets: u32,
    edges: Option<TableEdges>,
    notice: Option<String>,
    /// The ids of the servers the player adds.
    spare: Vec<EntryId>,
}

impl ServerList for List {
    fn pump(&mut self) -> bool {
        std::mem::take(&mut self.changed)
    }
    fn reset(&mut self) {
        self.resets += 1;
    }
    fn rows(&self, view: &TableView) -> Vec<ServerRow> {
        let mut rows = self.rows.clone();
        if let Some((_, most)) = view.choice.filter.ping {
            rows.retain(|r| r.ping <= i64::from(most));
        }
        rows.sort_by(|a, b| a.name.cmp(&b.name));
        if !view.sort().1 {
            rows.reverse();
        }
        rows
    }
    /// The new server has not answered yet.
    fn add(&mut self, address: &str) -> Result<EntryId, String> {
        let id = self.spare.pop().ok_or("The list is full.")?;
        self.rows.push(ServerRow {
            version: 0,
            ping: -2,
            ..row(id, address)
        });
        Ok(id)
    }
    fn remove(&mut self, server: EntryId) {
        self.rows.retain(|r| r.id != server);
    }
    fn take_notice(&mut self) -> Option<String> {
        self.notice.take()
    }
    fn edges(&self, _: &str) -> Option<TableEdges> {
        self.edges.clone()
    }
    fn keep_edges(&mut self, _: &str, edges: &TableEdges) {
        self.edges = Some(edges.clone());
    }
}

/// `n` ids of an address book.
fn ids(n: usize) -> Vec<EntryId> {
    let mut book = AddressBook::<()>::default();
    let mut id = |i| book.add(format!("h{i}.org").parse().unwrap()).unwrap();
    (0..n).map(&mut id).collect()
}

fn row(id: EntryId, name: &str) -> ServerRow {
    ServerRow {
        id,
        name: name.to_owned(),
        address: format!("{name}.org:14041"),
        known: false,
        ping: 25,
        players: 3,
        max_players: 16,
        version: PACKED_VERSION,
        password: false,
        pvp: false,
        new_players: true,
        description: format!("About {name}"),
    }
}

struct Page {
    ui: Ui,
    page: NodeId,
    list: Rc<RefCell<List>>,
    focus: Rc<Cell<Option<NodeId>>>,
}

impl Page {
    /// The page entered over `rows`.
    fn enter(rows: Vec<ServerRow>) -> Option<Page> {
        let focus = Rc::default();
        let mut ui = ui(&focus)?;
        game_app::neuronet::register(&mut ui.factory);
        let page = make_page(&mut ui);
        let list = Rc::new(RefCell::new(List {
            rows,
            changed: true,
            ..List::default()
        }));
        assert!(enter_server_page(&mut ui, page, list.clone()));
        assert_eq!(list.borrow().resets, 1);
        Some(Page {
            ui,
            page,
            list,
            focus,
        })
    }

    fn frames(&mut self, n: u32) {
        for _ in 0..n {
            self.ui.update_all(1.0 / 30.0);
        }
    }

    fn state(&mut self) -> &mut PageServerSelect {
        self.ui.widget_mut(self.page).unwrap()
    }

    fn widget(&mut self, name: &[u8]) -> NodeId {
        let page = self.state().master.page.as_ref().unwrap();
        page.find(name).unwrap()
    }

    fn shown(&mut self, name: &[u8]) -> bool {
        let id = self.widget(name);
        self.ui.node(id).unwrap().flags & (ACTIVE | VISIBLE) == ACTIVE | VISIBLE
    }

    /// Whether the button takes a click.
    fn live(&mut self, name: &[u8]) -> bool {
        let id = self.widget(name);
        self.ui.widget::<UiTextMsgButton>(id).unwrap().interactive
    }

    fn click(&mut self, command: u32) {
        let page = self.page;
        self.ui.with_widget(page, false, |w, ui| {
            w.broadcast(ui, page, MSG_CLICK, command, 0)
        });
    }

    fn send(&mut self, message: &ChildMessage) {
        let page = self.page;
        self.ui
            .with_widget(page, false, |w, ui| w.child_message(ui, page, message));
    }

    /// A press of the mouse on row `row` of the table.
    fn press(&mut self, row: u32) {
        let table = self.widget(b"ServerTable");
        self.ui.with_widget(table, (), |w, ui| {
            let t = w.as_any_mut().downcast_mut::<UiFastTable>().unwrap();
            t.hovered = true;
            t.hovered_row = row;
            t.mouse_event(ui, table, MouseButton::LEFT_DOWN);
        });
    }

    fn select(&mut self, row: u32) {
        let table = self.widget(b"ServerTable");
        self.ui.with_widget(table, (), |w, ui| {
            let t = w.as_any_mut().downcast_mut::<UiFastTable>().unwrap();
            t.select_row(ui, table, row);
        });
    }

    fn dialog(&self) -> Option<NodeId> {
        self.ui.find_by_class_name(server_filter_dialog::CLASS)
    }

    /// Set Filter clicked; the box.
    fn open_filter(&mut self) -> NodeId {
        self.click(CMD_SET_FILTER);
        self.dialog().expect("the filter box")
    }

    fn filter_box(&self) -> &ServerFilterDialog {
        self.ui.widget(self.dialog().unwrap()).unwrap()
    }

    /// The control clicked as a button's `Activate` does.
    fn activate(&mut self, id: NodeId) {
        self.ui.with_widget(id, (), |w, ui| {
            let w = w.as_any_mut();
            if let Some(t) = w.downcast_mut::<ToggleButtonWidget>() {
                t.button.activate(ui, id);
            } else if let Some(b) = w.downcast_mut::<ButtonWidget>() {
                b.button.activate(ui, id);
            } else if let Some(b) = w.downcast_mut::<WireWidget>() {
                b.wire.activate(ui, id);
            } else {
                panic!("not a button");
            }
        });
    }

    /// A key going down in the box's edit box.
    fn edit_key(&mut self, key: u32) {
        let data = self.filter_box().rows[0].data.unwrap();
        self.key_in(data, key);
    }

    /// A key going down in an edit box.
    fn key_in(&mut self, data: NodeId, key: u32) {
        let record = HudRecord {
            key,
            down: true,
            ..HudRecord::default()
        };
        self.ui.with_widget(data, (), |w, ui| {
            let e = w.as_any_mut().downcast_mut::<RichTextEditWin>().unwrap();
            e.on_key_down(ui, data, &record);
        });
    }

    fn type_ping(&mut self, text: &str) {
        let data = self.filter_box().rows[0].data.unwrap();
        self.type_in(data, text);
    }

    fn type_in(&mut self, data: NodeId, text: &str) {
        let text: Vec<u16> = text.encode_utf16().collect();
        self.ui
            .widget_mut::<RichTextEditWin>(data)
            .unwrap()
            .set_text(&text, None);
    }

    fn ping_text(&self) -> String {
        let data = self.filter_box().rows[0].data.unwrap();
        let e = self.ui.widget::<RichTextEditWin>(data).unwrap();
        String::from_utf16_lossy(&e.text())
    }

    /// The text of the rows below the header, a cell each, empty rows left
    /// out.
    fn rows(&mut self) -> Vec<Vec<String>> {
        let table = self.widget(b"ServerTable");
        let t = self.ui.widget_mut::<UiFastTable>(table).unwrap();
        let columns = t.column_edges.len();
        let cells: Vec<String> = t.cells.iter().map(|c| plain(&c.source)).collect();
        let rows = cells.chunks(columns).skip(1);
        rows.filter(|r| r.iter().any(|c| !c.is_empty()))
            .map(<[String]>::to_vec)
            .collect()
    }

    fn names(&mut self) -> Vec<String> {
        self.rows().into_iter().map(|mut r| r.remove(0)).collect()
    }

    fn details(&mut self) -> String {
        let id = self.widget(b"ServerDetails");
        plain(&self.ui.widget::<UiRichTextWin>(id).unwrap().win.content)
    }
}

/// The text of a list, its references followed.
fn plain(list: &RenderDisplayList) -> String {
    list.nodes
        .iter()
        .map(|n| match n {
            RdlNode::Text(t) | RdlNode::TextPtr(t) => String::from_utf16_lossy(t),
            RdlNode::Ref(l) => plain(l),
            RdlNode::Paragraph => "\n".to_owned(),
            RdlNode::Image(_) => "*".to_owned(),
            _ => String::new(),
        })
        .collect()
}

#[test]
fn the_page_slides_in_and_shows_its_list() {
    let id = ids(3);
    let mut old = row(id[2], "gamma");
    old.version = 0;
    old.ping = -2;
    old.password = true;
    let Some(mut p) = Page::enter(vec![row(id[0], "beta"), row(id[1], "alpha"), old]) else {
        return;
    };
    for name in [&b"ServerTable"[..], b"Title", b"ServerDetails", b"Legend"] {
        assert!(!p.shown(name));
    }
    let home = p.widget(b"ServerSelectBox");
    let home_x = p.ui.node(home).unwrap().position.x;
    p.frames(10);
    assert!(p.state().slide_t > -1.1 && p.state().slide_t < -0.9);
    assert!(p.ui.node(home).unwrap().position.x < home_x);
    p.frames(25);
    assert_eq!(p.state().slide_t, 2.0);
    assert_eq!(p.ui.node(home).unwrap().position.x, home_x);
    for name in [&b"ServerTable"[..], b"Title", b"ServerDetails", b"Legend"] {
        assert!(p.shown(name));
    }
    let rows = p.rows();
    assert_eq!(p.names(), ["alpha", "beta", "gamma"]);
    let no = rows[0][2].clone();
    assert_eq!(
        rows[0],
        ["alpha", "alpha.org:14041", &no, "25", "3/16", "1.0", ""]
    );
    assert_eq!(rows[2][3], "????");
    assert_eq!((rows[2][5].as_str(), rows[2][6].as_str()), ("0.0", "*"));
    // Without a selection Connect and Remove are off.
    assert_eq!(
        (p.live(b"Connect"), p.live(b"RemoveServer")),
        (false, false)
    );
    assert!(p.shown(b"AddServer"));
    // A server of another version can be selected, and removed, not joined.
    p.select(3);
    p.frames(1);
    assert_eq!(p.state().selected, Some(id[2]));
    assert_eq!((p.live(b"Connect"), p.live(b"RemoveServer")), (false, true));
    p.click(CMD_CONNECT);
    assert_eq!(p.state().connect_requested, None);
    p.select(1);
    p.frames(1);
    assert_eq!((p.live(b"Connect"), p.live(b"RemoveServer")), (true, true));
}

#[test]
fn the_player_adds_and_removes_servers() {
    let id = ids(2);
    let Some(mut p) = Page::enter(vec![row(id[0], "beta")]) else {
        return;
    };
    p.list.borrow_mut().spare = vec![id[1]];
    p.frames(40);
    let empty = p.details();
    // The address typed, what is typed shown, and Enter.
    let add = |p: &mut Page, address: &str, key| {
        p.click(CMD_ADD);
        let prompt = prompt::find(&p.ui).expect("the question");
        let edit = p.ui.widget::<prompt::NnPrompt>(prompt).unwrap().edit;
        let edit = edit.unwrap();
        let e = p.ui.widget::<RichTextEditWin>(edit).unwrap();
        assert!(!e.password_mode);
        p.type_in(edit, address);
        p.key_in(edit, key);
        assert!(prompt::finish_modal(&mut p.ui));
        assert_eq!(prompt::find(&p.ui), None);
    };
    add(&mut p, "alpha", 0x1b);
    add(&mut p, " ", 0x0d);
    assert_eq!(p.names(), ["beta"]);
    add(&mut p, "alpha", 0x0d);
    assert_eq!(p.names(), ["alpha", "beta"]);
    assert_eq!(p.state().selected, Some(id[1]));
    p.frames(1);
    assert_eq!((p.live(b"Connect"), p.live(b"RemoveServer")), (false, true));
    assert_eq!(error::find(&p.ui), None);
    add(&mut p, "gamma", 0x0d);
    let id_error = error::find(&p.ui).expect("the error box");
    assert!(error::modal_up(&p.ui), "it holds the client's frames");
    assert!(error::click_okay(&mut p.ui, id_error));
    p.frames(30);
    assert_eq!(p.state().selected, Some(id[1]), "the first stays");

    // Remove asks: No keeps the server, Yes takes it off.
    for (answer, left) in [
        (prompt::PromptBox::No, vec!["alpha", "beta"]),
        (prompt::PromptBox::Yes, vec!["beta"]),
    ] {
        p.click(CMD_REMOVE);
        let prompt = prompt::find(&p.ui).expect("the question");
        assert!(prompt::click(&mut p.ui, prompt, answer).is_some());
        assert_eq!(p.names(), left);
    }
    assert_eq!((p.state().selected, p.details()), (None, empty));
    p.frames(1);
    assert!(!p.live(b"RemoveServer"));
    p.click(CMD_REMOVE);
    assert_eq!(prompt::find(&p.ui), None, "nothing to remove");
}

#[test]
fn a_selected_server_shows_its_details_and_stays_selected() {
    let id = ids(2);
    let mut locked = row(id[0], "beta");
    locked.password = true;
    locked.new_players = false;
    let Some(mut p) = Page::enter(vec![locked, row(id[1], "alpha")]) else {
        return;
    };
    p.frames(40);
    let empty = p.details();
    p.select(2);
    assert_eq!(p.state().selected, Some(id[0]));
    let details = p.details();
    assert!(details.starts_with(&empty) && details.contains("About beta"));
    assert!(details.contains("requires a password") && details.contains("Account creation"));
    p.press(1);
    assert_eq!(p.state().selected, Some(id[1]));
    assert!(p.details().contains("About alpha") && !p.details().contains("password"));
    p.frames(1);
    let connect = p.widget(b"Connect");
    assert!(p.ui.widget::<UiTextMsgButton>(connect).unwrap().interactive);
    p.click(CMD_CONNECT);
    let request = |server, password: &str| {
        Some(ConnectRequest {
            server,
            password: password.to_owned(),
        })
    };
    assert_eq!(p.state().connect_requested.take(), request(id[1], ""));

    // The locked server asks for its password: OK or Enter connects with
    // it, Escape does not.
    p.press(2);
    for (key, typed) in [(0x0d, "s3cret"), (0x1b, "other")] {
        p.click(CMD_CONNECT);
        assert_eq!(p.state().connect_requested, None);
        let prompt = prompt::find(&p.ui).expect("the password prompt");
        let edit = p.ui.widget::<prompt::NnPrompt>(prompt).unwrap().edit;
        p.type_in(edit.unwrap(), typed);
        p.key_in(edit.unwrap(), key);
        assert!(prompt::finish_modal(&mut p.ui));
        assert_eq!(prompt::find(&p.ui), None);
        let expected = (key == 0x0d).then(|| request(id[0], typed)).flatten();
        assert_eq!(p.state().connect_requested.take(), expected);
    }
    p.press(1);

    // The header turns the order; the server stays selected in its new row.
    let table = p.widget(b"ServerTable");
    let header = ChildMessage::TableCellPress {
        from: table,
        cell: 2,
    };
    p.send(&header);
    assert_eq!(p.names(), ["beta", "alpha"]);
    let t = p.ui.widget::<UiFastTable>(table).unwrap();
    assert_eq!(t.selected_row(), Some(2));
    assert!(p.details().contains("About alpha"));

    // A press below the header sorts nothing.
    p.send(&ChildMessage::TableCellPress {
        from: table,
        cell: (1 << 16) | 2,
    });
    assert_eq!(p.names(), ["beta", "alpha"]);

    // Refresh empties the table and asks again.
    p.click(CMD_REFRESH);
    assert!(p.names().is_empty());
    assert_eq!(p.list.borrow().resets, 2);
    assert_eq!(p.details(), empty);
}

#[test]
fn a_long_list_scrolls_and_back_slides_out() {
    let id = ids(30);
    let rows = (0..30).map(|n| row(id[n], &format!("s{n:02}"))).collect();
    let Some(mut p) = Page::enter(rows) else {
        return;
    };
    p.frames(40);
    let visible = p.names().len();
    assert!(visible < 30 && p.shown(b"ServerScroll"));
    let scroll = p.widget(b"ServerScroll");
    p.ui.widget_mut::<neuron_client::ui::controls::scroll::UiScroll>(scroll)
        .unwrap()
        .set_value(5.0);
    p.send(&ChildMessage::ScrollChanged {
        from: scroll,
        value: 5.0,
    });
    assert_eq!(p.names()[0], "s05");
    assert_eq!(p.names().len(), visible);
    p.click(CMD_MAIN_MENU);
    assert!(!p.shown(b"ServerTable") && !p.shown(b"ServerScroll"));
    p.frames(29);
    assert_eq!(p.state().result, 0);
    p.frames(3);
    assert_eq!(p.state().result, 1);
    // The page goes and comes back with the table's edges.
    let page = p.page;
    p.ui.destroy(page);
    let kept = p.list.borrow().edges.clone().expect("the table's edges");
    let list = p.list.clone();
    p.list.borrow_mut().edges.as_mut().unwrap().cols[3] += 0.01;
    assert!(enter_server_page(&mut p.ui, page, list));
    let table = p.widget(b"ServerTable");
    let edges = p.ui.widget::<UiFastTable>(table).unwrap().edges();
    assert_eq!(edges.cols[3], kept.cols[3] + 0.01);
    assert_eq!(p.state().result, 0);
}

/// Two servers, one with a ping of 300, and the page at rest.
fn slow_and_fast() -> Option<Page> {
    let id = ids(2);
    let mut slow = row(id[1], "slow");
    slow.ping = 300;
    let mut p = Page::enter(vec![row(id[0], "fast"), slow])?;
    p.frames(40);
    assert_eq!(p.names(), ["fast", "slow"]);
    Some(p)
}

#[test]
fn the_filter_box_edits_the_filter_and_ok_keeps_it() {
    let Some(mut p) = slow_and_fast() else {
        return;
    };
    let tips = |p: &mut Page| {
        let refresh = p.widget(b"Refresh");
        let b = p.ui.widget::<UiTextMsgButton>(refresh).unwrap();
        b.win.base.tooltip_enabled
    };
    assert!(tips(&mut p));
    let dialog = p.open_filter();
    assert!(!tips(&mut p));
    assert_eq!(p.ui.capture(), Some(dialog));
    assert_eq!(p.ping_text(), "1000");
    // A second click opens no second box.
    assert_eq!(p.open_filter(), dialog);

    // The labels.
    let labels: Vec<String> = p
        .filter_box()
        .rows
        .iter()
        .map(|r| {
            let w = p.ui.widget::<RichTextWin>(r.label.unwrap()).unwrap();
            plain(&w.content)
        })
        .collect();
    assert_eq!(labels.len(), 4);
    assert!(labels.iter().all(|l| !l.is_empty()), "{labels:?}");
    let rows = p.filter_box().rows;
    assert!(rows[1..].iter().all(|r| r.data.is_none()));

    // The ping's toggle and its box; the filter acts at once.
    p.activate(rows[0].check.unwrap());
    p.type_ping("100");
    p.edit_key(0x0d);
    assert_eq!(p.filter_box().choice.filter.ping, Some((0, 100)));
    p.list.borrow_mut().changed = true;
    p.frames(1);
    assert_eq!(p.names(), ["fast"]);
    assert_eq!(p.dialog(), Some(dialog));

    // The other toggles.
    for r in &rows[1..] {
        p.activate(r.check.unwrap());
    }
    let filter = p.filter_box().choice.filter.clone();
    assert_eq!(filter.known, Some(true));
    assert_eq!(filter.version, Some((PACKED_VERSION, PACKED_VERSION)));
    assert_eq!(filter.password, Some(false));
    for r in &rows[1..] {
        p.activate(r.check.unwrap());
    }

    let ok = p.filter_box().ok.unwrap();
    p.activate(ok);
    p.frames(1);
    assert_eq!((p.dialog(), p.ui.capture()), (None, None));
    assert!(tips(&mut p));
    assert_eq!(p.names(), ["fast"]);
    let choice = p.state().view.choice.clone();
    assert_eq!((choice.filter.ping, choice.ping_max), (Some((0, 100)), 100));
    assert_eq!(choice.filter.known, None);

    // Off again: the number stays.
    p.open_filter();
    assert_eq!(p.ping_text(), "100");
    let rows = p.filter_box().rows;
    p.activate(rows[0].check.unwrap());
    let ok = p.filter_box().ok.unwrap();
    p.activate(ok);
    p.frames(1);
    assert_eq!(p.names(), ["fast", "slow"]);
    assert_eq!(p.state().view.choice.ping_max, 100);
}

#[test]
fn the_filter_box_puts_the_filter_back_when_cancelled() {
    let Some(mut p) = slow_and_fast() else {
        return;
    };
    let before = p.state().view.choice.clone();
    for way in ["x", "edit escape", "escape"] {
        let dialog = p.open_filter();
        p.type_ping("9");
        let rows = p.filter_box().rows;
        p.activate(rows[0].check.unwrap());
        p.list.borrow_mut().changed = true;
        p.frames(1);
        assert!(p.names().is_empty(), "{way}: the filter acts at once");
        match way {
            "x" => {
                let cancel = p.filter_box().cancel.unwrap();
                p.activate(cancel);
            }
            "edit escape" => p.edit_key(0x1b),
            _ => {
                let mut key = |mods| {
                    let mut mods = KeyMods(mods);
                    p.ui.with_widget(dialog, false, |w, ui| {
                        w.key_event(ui, dialog, 0x1b, &mut mods)
                    })
                };
                assert!(!key(KeyMods::DOWN), "Escape cancels as it goes up");
                assert!(key(KeyMods::UP));
            }
        }
        p.frames(1);
        assert_eq!(p.dialog(), None, "{way}");
        assert_eq!(p.state().view.choice, before, "{way}");
        assert_eq!(p.names(), ["fast", "slow"], "{way}");
    }

    // The page gone under the box: the box goes with it.
    p.open_filter();
    p.type_ping("9");
    let rows = p.filter_box().rows;
    p.activate(rows[0].check.unwrap());
    p.frames(1);
    let page = p.page;
    p.ui.destroy(page);
    assert_eq!((p.dialog(), p.ui.capture()), (None, None));
    assert_eq!(p.state().view.choice, before);
}

#[test]
fn a_press_in_the_filter_box_moves_the_ping_boxs_focus() {
    let Some(mut p) = slow_and_fast() else {
        return;
    };
    p.open_filter();
    let row = p.filter_box().rows[0];
    let data = row.data.unwrap();
    assert_eq!(p.focus.get(), Some(data), "the box opens with the focus");
    // The windows' sizes, which their first draw gives them.
    let size = [0.0, 0.0, 0.1, -0.03];
    p.ui.widget_mut::<RichTextEditWin>(data)
        .unwrap()
        .win
        .base
        .world_rect = size;
    p.ui.widget_mut::<RichTextWin>(row.label.unwrap())
        .unwrap()
        .base
        .world_rect = size;
    // Just inside a window's upper left corner.
    let inside = |p: &Page, id: NodeId| {
        let at = p.ui.node(id).unwrap().position;
        Vector::new(at.x + 0.01, at.y - 0.01, at.z)
    };
    let press = |p: &mut Page, at: Vector| {
        p.ui.set_mouse_ray(at);
        assert!(p.ui.dispatch_button(MouseButton::LEFT_DOWN));
        p.focus.get()
    };
    let title = Vector::new(0.0, 0.18, -1.0);
    assert_eq!(press(&mut p, title), None);
    let at = inside(&p, data);
    assert_eq!(press(&mut p, at), Some(data));
    assert_eq!(press(&mut p, title), None);
    let at = inside(&p, row.label.unwrap());
    assert_eq!(press(&mut p, at), Some(data));
}

#[test]
fn a_notice_of_the_list_opens_once_at_rest() {
    let Some(mut p) = slow_and_fast() else {
        return;
    };
    assert_eq!(error::find(&p.ui), None);
    p.list.borrow_mut().notice = Some("Left out: a.org".to_owned());
    p.frames(1);
    let id = error::find(&p.ui).expect("the box");
    assert!(error::modal_up(&p.ui), "it holds the client's frames");
    let text = p.ui.widget::<error::NnError>(id).unwrap().text.unwrap();
    let text = p.ui.widget::<TextControlWidget>(text).unwrap();
    assert_eq!(
        String::from_utf16_lossy(text.text.text.text().unwrap_or_default()),
        "Left out: a.org"
    );
    assert!(error::click_okay(&mut p.ui, id));
    p.frames(2);
    assert_eq!(error::find(&p.ui), None);
}

/// An account whose good keys end in "1".
#[derive(Default)]
struct Account {
    kept: Vec<String>,
}

impl AccountStore for Account {
    fn generate_text_key(&mut self) -> Option<String> {
        Some("0a1b2c3d-4e5f0011".to_owned())
    }
    fn set_text_key(&mut self, key: &str) -> bool {
        let good = key.ends_with('1');
        if good {
            self.kept.push(key.to_owned());
        }
        good
    }
    fn valid(&self) -> bool {
        !self.kept.is_empty()
    }
    fn login_name(&self) -> LoginName {
        "account".into()
    }
}

#[test]
fn the_account_page_offers_a_new_key_and_checks_the_typed_one() {
    let focus = Rc::default();
    let Some(mut ui) = ui(&focus) else {
        return;
    };
    game_app::neuronet::register(&mut ui.factory);
    let page = account_select::make_page(&mut ui);
    let account = Rc::new(RefCell::new(Account::default()));
    let frames = |ui: &mut Ui, n: u32| {
        for _ in 0..n {
            ui.update_all(1.0 / 30.0);
        }
    };
    let field = |ui: &Ui| {
        let p = ui.widget::<PageAccountSelect>(page).unwrap();
        p.master.page.as_ref().unwrap().find(b"AccountID").unwrap()
    };
    let shown = |ui: &Ui, id| ui.node(id).unwrap().flags & VISIBLE != 0;
    let click = |ui: &mut Ui, command| {
        ui.with_widget(page, false, |w, ui| {
            w.broadcast(ui, page, account_select::MSG_CLICK, command, 0)
        })
    };
    let result = |ui: &Ui| ui.widget::<PageAccountSelect>(page).unwrap().result;

    assert!(account_select::enter_account_page(
        &mut ui,
        page,
        account.clone()
    ));
    let id = field(&ui);
    assert!(!shown(&ui, id));
    assert_eq!(focus.get(), Some(id));
    frames(&mut ui, 35);
    assert!(shown(&ui, id));
    let text =
        |ui: &Ui| String::from_utf16_lossy(&ui.widget::<UiTextEdit>(id).unwrap().edit.text());
    assert_eq!(text(&ui), "0A1B2C3D-4E5F0011");

    // A bad key: the error box, the page stays.
    let type_key = |ui: &mut Ui, key: &str| {
        let key: Vec<u16> = key.encode_utf16().collect();
        let e = &mut ui.widget_mut::<UiTextEdit>(id).unwrap().edit;
        e.set_text(&key, None);
    };
    type_key(&mut ui, "ab z2");
    assert_eq!(text(&ui), "AB--2", "only the key's characters");
    assert!(click(&mut ui, account_select::CMD_SELECT_SERVER));
    let id_error = error::find(&ui).expect("the error box");
    assert!(error::modal_up(&ui), "it holds the client's frames");
    assert!(error::click_okay(&mut ui, id_error));
    frames(&mut ui, 30);
    assert!(shown(&ui, id) && result(&ui) == 0);

    // A good one by Enter: in lower case, and on to the server page.
    type_key(&mut ui, "ABCD-1");
    let enter = HudRecord {
        key: 0x0d,
        down: true,
        ..HudRecord::default()
    };
    ui.with_widget(id, (), |w, ui| {
        let e = w.as_any_mut().downcast_mut::<UiTextEdit>().unwrap();
        e.edit.on_key_down(ui, id, &enter);
    });
    assert_eq!(account.borrow().kept, ["abcd-1"]);
    assert!(!shown(&ui, id));
    frames(&mut ui, 19);
    assert_eq!(result(&ui), 5);

    // Back.
    ui.destroy(page);
    assert!(account_select::enter_account_page(&mut ui, page, account));
    frames(&mut ui, 35);
    assert!(click(&mut ui, account_select::CMD_BACK));
    frames(&mut ui, 19);
    assert_eq!(result(&ui), 1);
}
