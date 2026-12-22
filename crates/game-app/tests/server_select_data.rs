//! The server page (`game_app::intro::server_select`, menu state 5) on the
//! original data in `outdir/`: its widgets, the slide, the table's rows and
//! order, the selection and its details, Refresh and Back.

use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use game_app::address_book::{AddressBook, EntryId};
use game_app::intro::server_select::{
    CMD_CONNECT, CMD_MAIN_MENU, CMD_REFRESH, MSG_CLICK, PageServerSelect, ServerList, ServerRow,
    TableView, enter_server_page, make_page,
};
use game_app::intro::type_select::PACKED_VERSION;
use neuron_client::text::rdl::{RdlNode, RenderDisplayList};
use neuron_client::ui::control::{ControlMesh, MeshLoader};
use neuron_client::ui::controls::fast_table::UiFastTable;
use neuron_client::ui::controls::ui_rich_text::{UiRichTextWin, UiTextMsgButton};
use neuron_client::ui::message::MouseButton;
use neuron_client::ui::services::UiServices;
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

fn ui() -> Option<Ui> {
    let mut ui = Ui::new(Surface::new(1024, 768));
    ui.catalogs = Some(Rc::new(catalogs()?));
    ui.services = Box::new(DataFiles(data_dir()));
    ui.mesh_loader = Some(Box::new(NoMesh));
    Some(ui)
}

/// A list the test fills; it sorts by name only.
#[derive(Default)]
struct List {
    rows: Vec<ServerRow>,
    changed: bool,
    resets: u32,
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
        rows.sort_by(|a, b| a.name.cmp(&b.name));
        if !view.sort().1 {
            rows.reverse();
        }
        rows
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
}

impl Page {
    /// The page entered over `rows`.
    fn enter(rows: Vec<ServerRow>) -> Option<Page> {
        let mut ui = ui()?;
        let page = make_page(&mut ui);
        let list = Rc::new(RefCell::new(List {
            rows,
            changed: true,
            ..List::default()
        }));
        assert!(enter_server_page(&mut ui, page, list.clone(), None));
        assert_eq!(list.borrow().resets, 1);
        Some(Page { ui, page, list })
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
        [
            "alpha",
            "alpha.org:14041",
            &no,
            "25",
            "3/16",
            "1.0",
            &no,
            ""
        ]
    );
    // Another version: grey, its icons too, and it cannot be selected.
    assert_eq!(rows[2][3], "????");
    assert_eq!((rows[2][5].as_str(), rows[2][7].as_str()), ("0.0", "*"));
    p.select(3);
    assert_eq!(p.state().selected, None);
    // Without a selection Connect is off.
    let connect = p.widget(b"Connect");
    assert!(!p.ui.widget::<UiTextMsgButton>(connect).unwrap().interactive);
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
    assert_eq!(p.state().connect_requested, Some(id[1]));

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
    let edges = p.state().edges.clone().expect("the table's edges");
    let list = p.list.clone();
    assert!(enter_server_page(&mut p.ui, page, list, Some(edges)));
    assert_eq!(p.state().result, 0);
}
