//! The server page (`page_server_select.cpp`, menu state 5):
//! `PageServerSelect` over `Interface\intro\PAGE_ServerSelect.page`, the
//! address book's table (P6.1; decisions O8, T17; D1311).
//!
//! The page slides in at 1.5 per second from -1.5 (the frame time capped
//! at 0.5 s): the buttons and the two boxes move, and once the slide
//! passes 0 the table side is shown and the slide parks at 2. Back slides
//! it out to -1.5 and gives the result 1. A row is a server; its details
//! are below the table, a header click sorts by the column and a second one
//! turns the order.
//!
//! `G_LoginMgr`'s part is the caller's [`ServerList`]: `PumpServerList`,
//! `ResetServerLists` and `GetFilteredServers` with the page's filter and
//! sort, and the table's saved edges (`HKCU\...\ServerTable`,
//! [`crate::table_layouts`]).
//!
//! Set Filter opens the filter box ([`super::server_filter_dialog`]); the
//! page takes its choice in each update and deletes it once it has closed.
//!
//! Any row can be selected; Connect is live for a server that can be
//! joined. Add server... and Remove, the port's own, stand in the place of
//! the reference's status line (D1311).
//!
//! Connect and a double click ask a locked server's password and leave the
//! rest to the client ([`PageServerSelect::connect_requested`]).

use std::cell::RefCell;
use std::rc::Rc;

use neuron_client::text::rdl::{
    Justify, RdlNode, RenderDisplayList, RichImage, TextAttributes, append_plain_text,
};
use neuron_client::ui::controls::fast_table::TableEdges;
use neuron_client::ui::controls::scroll::UiScroll;
use neuron_client::ui::controls::ui_rich_text::UiRichTextWin;
use neuron_client::ui::page::{EntryPayload, MasterWin, PageDesc, Style, WidgetEntry};
use neuron_client::ui::pulse::HUD_CHROME_RGBA;
use neuron_client::ui::tree::{
    ACTIVE, ChildMessage, DrawHost, NodeId, Payload, Property, Ui, Widget,
};
use neuron_core::math::Vector;
use neuron_core::net::pin::CertificateFingerprint;
use neuron_core::num::trunc_to_i32;

use super::page_util::{
    count, hide, ids_list, load_images, set_content, set_interactive, show, table, text, window,
};
use super::server_filter_dialog::{self, FilterChoice, ServerFilterDialog};
use super::type_select::{PACKED_VERSION, create_version_label};
use crate::address_book::{Column, Entry, EntryId, State};
use crate::login_history::LoginHistory;
use crate::neuronet::prompt::{self, ModalCaller};
use crate::remote::{CERTIFICATE_CHANGED, JoinTarget};

/// The page file (`EnterMenuState` case 5).
pub const PAGE_FILE: &[u8] = b"Interface\\intro\\PAGE_ServerSelect.page";
/// The table's name in the page file and in the saved layouts.
pub const TABLE_NAME: &str = "ServerTable";

/// The click message of the page's buttons.
pub const MSG_CLICK: u32 = 0x3004;
/// The commands of Back, Set Filter, Refresh and Connect.
pub const CMD_MAIN_MENU: u32 = 0x3e9;
pub const CMD_SET_FILTER: u32 = 0x3ea;
pub const CMD_REFRESH: u32 = 0x3eb;
pub const CMD_CONNECT: u32 = 0x3003;
/// The commands of the port's own Add server... and Remove.
pub const CMD_ADD: u32 = 0x3ec;
pub const CMD_REMOVE: u32 = 0x3ed;
/// The password prompt: its text, its OK box's tool tip and its tag.
const PASSWORD_IDS: u32 = 0x6_0071;
const PASSWORD_TIP: i32 = 0xd48;
const TAG_PASSWORD: u32 = 1;
/// The question for a new server's address, and its tag.
const ADD_TEXT: &str = "Type the address of the server: a name or an IP address, with a colon \
     and the port if it is not 14041.";
const TAG_ADD: u32 = 2;
/// The tag of the question before a server is removed.
const TAG_REMOVE: u32 = 3;
/// `USER_CANCEL`'s HUD event.
const EVENT_CANCEL: u32 = 0xf;
/// `ui_motion_swish`'s UI sound slot.
const SWISH_SLOT: u32 = 0x1b;

/// The columns, in the table's order.
const COLUMNS: [Column; 7] = [
    Column::Name,
    Column::Address,
    Column::KnownLogin,
    Column::Ping,
    Column::Players,
    Column::Version,
    Column::Lock,
];
/// `kColumnHeaderIds`, `kColumnHeaderTipIds`.
const HEADER_IDS: [u32; 7] = [0x747, 0x745, 0x746, 0x748, 0x749, 0x74a, 0x74c];
const HEADER_TIP_IDS: [i32; 7] = [0xac0, 0xabe, 0xabf, 0xac1, 0xac2, 0xac3, 0xac5];
/// `kDefaultColumnEdges`, without the LAN column's.
#[allow(clippy::excessive_precision)]
const DEFAULT_COLUMN_EDGES: [f32; 7] = [
    0.0,
    0.371_596_009,
    0.553_894_997,
    0.664_525_986,
    0.756_824_017,
    0.875_788_987,
    1.064_419_98,
];

/// The styles of the header (the sort column's, the others'), of a row
/// (another version's, the selected one's, the others'), of the details'
/// captions and of their text.
const HEADER_SORT_STYLE: u16 = 0xd190;
const HEADER_STYLE: u16 = 0xd824;
const ROW_OTHER_VERSION_STYLE: u16 = 0xbb80;
const ROW_SELECTED_STYLE: u16 = 0x3343;
const ROW_STYLE: u16 = 0x69f5;
const CAPTION_STYLE: u16 = 0x4433;
const TEXT_STYLE: u16 = 0x76ec;

/// The images, in `Create`'s order; the two last ones of the reference are
/// never drawn and not made.
const IMAGES: [&[u8]; 8] = [
    b"interface\\intro\\images\\uppip.bmp",
    b"interface\\intro\\images\\DownPip.bmp",
    b"interface\\intro\\images\\Locked.bmp",
    b"interface\\intro\\images\\Skull.bmp",
    b"interface\\intro\\images\\GrayLocked.bmp",
    b"interface\\intro\\images\\GraySkull.bmp",
    b"interface\\intro\\images\\BlueLocked.bmp",
    b"interface\\intro\\images\\BlueSkull.bmp",
];
const UP_PIP: usize = 0;
const DOWN_PIP: usize = 1;
const LOCKED: usize = 2;
const SKULL: usize = 3;
const GRAY_LOCK: usize = 4;
const GRAY_SKULL: usize = 5;
const BLUE_LOCK: usize = 6;
const BLUE_SKULL: usize = 7;

/// `ChromeColor()` as a dword.
const CHROME_COLOR: u32 = u32::from_le_bytes(HUD_CHROME_RGBA);

/// What a row shows of its server (`FServerInfo`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerRow {
    pub id: EntryId,
    pub name: String,
    pub address: String,
    pub known: bool,
    /// The round trip in milliseconds; -2 before an answer, -1 without one.
    pub ping: i64,
    pub players: u16,
    pub max_players: u16,
    pub version: u32,
    pub password: bool,
    pub pvp: bool,
    pub new_players: bool,
    pub description: String,
}

impl ServerRow {
    /// The row of an address-book entry. One without an answer has
    /// `FServerInfo`'s defaults, whose version 0 makes it grey.
    #[must_use]
    pub fn new(entry: &Entry, logins: &LoginHistory) -> Self {
        let mut row = Self {
            id: entry.id(),
            name: entry.display_name(),
            address: entry.address().to_string(),
            known: entry.known(logins),
            ping: -1,
            players: 0,
            max_players: 0,
            version: 0,
            password: false,
            pvp: true,
            new_players: true,
            description: String::new(),
        };
        match entry.state() {
            State::Unknown => row.ping = -2,
            State::Online(a) => {
                row.ping = i64::from(a.ping);
                row.players = a.status.players;
                row.max_players = a.status.max_players;
                row.version = a.status.build;
                row.password = a.status.password_required;
                row.pvp = a.status.pvp;
                row.new_players = a.status.new_players;
                row.description.clone_from(&a.status.description);
            }
            State::CertificateChanged => CERTIFICATE_CHANGED.clone_into(&mut row.description),
            State::Unreachable | State::Refused(_) => {}
        }
        row
    }

    /// Whether the server answered and runs the client's version: only then
    /// it can be joined.
    #[must_use]
    pub fn joinable(&self) -> bool {
        self.version == PACKED_VERSION
    }
}

/// `ConnectToServer(Server)` up to `G_LoginMgr`'s part.
#[derive(Clone, PartialEq, Eq)]
pub struct ConnectRequest {
    pub server: EntryId,
    /// `CLoginMgr +0x130`; empty for a server without one.
    pub password: String,
}

/// The password never reaches a log.
impl std::fmt::Debug for ConnectRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConnectRequest")
            .field("server", &self.server)
            .field("password", &(!self.password.is_empty()))
            .finish()
    }
}

/// How the table shows the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableView {
    /// `+0x2a4`.
    pub choice: FilterChoice,
    /// `+0x298`.
    pub sort_column: usize,
    /// `+0x29c`: per column.
    pub ascending: [bool; 7],
}

impl Default for TableView {
    /// The constructor's: the login column, everything ascending.
    fn default() -> Self {
        Self {
            choice: FilterChoice::default(),
            sort_column: 2,
            ascending: [true; 7],
        }
    }
}

impl TableView {
    /// The sort column and its direction.
    #[must_use]
    pub fn sort(&self) -> (Column, bool) {
        (COLUMNS[self.sort_column], self.ascending[self.sort_column])
    }
}

/// `G_LoginMgr`'s server list as the page uses it.
pub trait ServerList {
    /// `PumpServerList`: whether the table is to be rebuilt.
    fn pump(&mut self) -> bool;
    /// `ResetServerLists`.
    fn reset(&mut self);
    /// `GetFilteredServers`.
    fn rows(&self, view: &TableView) -> Vec<ServerRow>;
    /// `SetCurrentServer`: where and as whom to join the server; `None`
    /// for one that has not answered.
    fn target(&self, _server: EntryId) -> Option<JoinTarget> {
        None
    }
    /// A server the player names added to the list, or the one that is
    /// there; what to tell the player when it cannot be.
    ///
    /// # Errors
    /// Why the server was not added.
    fn add(&mut self, _address: &str) -> Result<EntryId, String> {
        Err(String::new())
    }
    /// A server taken off the list, with its certificate.
    fn remove(&mut self, _server: EntryId) {}
    /// A server joined under `certificate`: the first one is kept.
    fn joined(&mut self, _server: EntryId, _certificate: CertificateFingerprint) {}
    /// `CLoginMgr::SaveLogin`: the login kept in the history.
    fn logged_in(&mut self, _server_id: u32, _account: &str, _time: u32) {}
    /// What the player must be told of the list, once (port only).
    fn take_notice(&mut self) -> Option<String> {
        None
    }
    /// `FUiFastTableEdges::LoadFromRegistry`: the table's saved edges.
    fn edges(&self, _table: &str) -> Option<TableEdges> {
        None
    }
    /// `PageServerSelect::SaveEdges`.
    fn keep_edges(&mut self, _table: &str, _edges: &TableEdges) {}
}

/// The page's widgets, as `Create` finds them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Widgets {
    connect: NodeId,
    main_menu: NodeId,
    set_filter: NodeId,
    table: NodeId,
    scroll: NodeId,
    details: NodeId,
    status: NodeId,
    add: NodeId,
    remove: NodeId,
    refresh: NodeId,
    title: NodeId,
    info_box: NodeId,
    select_box: NodeId,
    subtitle: NodeId,
    legend: NodeId,
}

/// The lists `Create` loads.
#[derive(Clone, Debug, Default)]
struct Texts {
    headers: [Rc<RenderDisplayList>; 7],
    yes: Rc<RenderDisplayList>,
    no: Rc<RenderDisplayList>,
    details: Rc<RenderDisplayList>,
    restricted: Rc<RenderDisplayList>,
    password: Rc<RenderDisplayList>,
    no_new_players: Rc<RenderDisplayList>,
}

/// `PageServerSelect`.
#[derive(Default)]
pub struct PageServerSelect {
    /// The `UIPage::MasterWin` part, over the descriptor.
    pub master: MasterWin,
    /// `+0xb4`: the menu state next, 0 for none.
    pub result: i32,
    /// The caller's list, set before `Create`.
    pub list: Option<Rc<RefCell<dyn ServerList>>>,
    pub view: TableView,
    /// `+0x2c8`.
    pub selected: Option<EntryId>,
    /// The server Connect or a double click chose, with the password the
    /// player gave a locked one; the client takes it and connects.
    pub connect_requested: Option<ConnectRequest>,
    /// The locked server whose password is being asked.
    asking: Option<EntryId>,
    /// The server the player is asked to remove.
    removing: Option<EntryId>,
    /// `+0x108`: -1.5 to 0 sliding in, 2 at rest, 0 to -1.5 leaving.
    pub slide_t: f64,
    /// `+0x110`.
    pub leaving: bool,
    /// `LeaveDirection` 1: the page leaves for the login, not for the main
    /// menu.
    to_login: bool,
    widgets: Option<Widgets>,
    /// `+0xec`: "Version".
    version: Option<NodeId>,
    texts: Texts,
    images: Vec<Rc<RichImage>>,
    /// `+0xf0`, `+0xfc`: the boxes' places.
    homes: [Vector; 2],
    /// `+0x118`: the first server shown.
    first_visible: usize,
    /// The filter box, while it is up.
    dialog: Option<NodeId>,
}

impl PageServerSelect {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// `GetSelectedServer`: the selected row's server (a row without one
    /// gives none), else the remembered one while the list has it.
    fn selected_server(&self, ui: &mut Ui) -> Option<Rc<ServerRow>> {
        let id = self.widgets?.table;
        let selected = table(ui, id, |t| {
            let row = t.selected_row()?;
            Some(t.row_mut(row).and_then(|r| row_server(r)))
        })?;
        match selected {
            Some(server) => server,
            None => {
                let remembered = self.selected?;
                let rows = self.list.as_ref()?.borrow().rows(&TableView::default());
                rows.into_iter().find(|r| r.id == remembered).map(Rc::new)
            }
        }
    }

    /// `SetCell`.
    fn set_cell(&self, ui: &mut Ui, row: u32, column: usize, content: &[RdlNode], style: u16) {
        let Some(w) = self.widgets else { return };
        let header = row == 0;
        let justify = if header || column != 0 {
            Justify::Center
        } else {
            Justify::Left
        };
        let mut nodes = vec![RdlNode::Style(style), RdlNode::Justify(justify)];
        nodes.extend_from_slice(content);
        if header && column == self.view.sort_column {
            let arrow = if self.view.ascending[column] {
                DOWN_PIP
            } else {
                UP_PIP
            };
            nodes.push(self.image(arrow));
        }
        let column = u32::try_from(column).unwrap_or(u32::MAX);
        table(ui, w.table, |t| {
            if let Some(cell) = t.cell_mut(row, column) {
                cell.source.nodes = nodes;
                t.invalidate_cell(row, column);
            }
        });
    }

    fn image(&self, index: usize) -> RdlNode {
        RdlNode::Image(self.images.get(index).map(Rc::clone))
    }

    /// The header row's captions; it does not hover.
    fn set_headers(&self, ui: &mut Ui) {
        for (column, caption) in self.texts.headers.iter().enumerate() {
            let style = if column == self.view.sort_column {
                HEADER_SORT_STYLE
            } else {
                HEADER_STYLE
            };
            self.set_cell(ui, 0, column, &caption.nodes, style);
        }
        if let Some(w) = self.widgets {
            table(ui, w.table, |t| {
                if let Some(r) = t.row_mut(0) {
                    r.hoverable = false;
                }
            });
        }
    }

    /// `RefreshDetailsText`: the caption alone.
    fn reset_details(&self, ui: &mut Ui) {
        if let Some(w) = self.widgets {
            let caption = RdlNode::Ref(Rc::clone(&self.texts.details));
            let nodes = [RdlNode::Style(CAPTION_STYLE), caption, RdlNode::Paragraph];
            set_content(ui, w.details, &nodes);
        }
    }

    /// `ShowServerDetails`.
    fn show_details(&self, ui: &mut Ui, server: &ServerRow, new_server: bool) {
        let Some(w) = self.widgets else { return };
        let mut description = RenderDisplayList::new();
        let units: Vec<u16> = server.description.encode_utf16().collect();
        append_plain_text(&mut description, &units, false);
        let reference = |list: &Rc<RenderDisplayList>| RdlNode::Ref(Rc::clone(list));
        let mut nodes = vec![
            RdlNode::Style(CAPTION_STYLE),
            reference(&self.texts.details),
            RdlNode::Paragraph,
            RdlNode::Style(TEXT_STYLE),
        ];
        nodes.append(&mut description.nodes);
        nodes.push(RdlNode::Paragraph);
        if !server.new_players || server.password {
            nodes.extend([
                RdlNode::Style(CAPTION_STYLE),
                reference(&self.texts.restricted),
                RdlNode::Paragraph,
                RdlNode::Style(TEXT_STYLE),
            ]);
            if !server.new_players {
                nodes.extend([reference(&self.texts.no_new_players), RdlNode::Paragraph]);
            }
            if server.password {
                nodes.extend([reference(&self.texts.password), RdlNode::Paragraph]);
            }
        }
        set_content(ui, w.details, &nodes);
        if new_server {
            self.scroll_details_to_top(ui, w.details);
        }
    }

    /// `SetScrollOrigin(x, 0)` on the details.
    fn scroll_details_to_top(&self, ui: &mut Ui, details: NodeId) {
        ui.with_widget(details, (), |w, ui| {
            if let Some(w) = w.as_any_mut().downcast_mut::<UiRichTextWin>() {
                w.win.base.scroll_to_top(ui);
            }
        });
    }

    /// `ClearRow`, and the row made inert.
    fn clear_row(&self, ui: &mut Ui, id: NodeId, row: u32) {
        table(ui, id, |t| {
            for column in 0..u32::try_from(t.column_edges.len()).unwrap_or(0) {
                t.clear_cell(row, column);
            }
            if let Some(r) = t.row_mut(row) {
                r.payload = None;
                r.selectable = false;
                r.hoverable = false;
            }
        });
    }

    /// `FillRow`: a server that cannot be joined is grey. The reference's
    /// is inert as well; here it can be selected, and so removed.
    fn fill_row(&self, ui: &mut Ui, row: u32, server: &Rc<ServerRow>) {
        let Some(w) = self.widgets else { return };
        let same = server.joinable();
        let selected = self.selected == Some(server.id);
        let style = match (same, selected) {
            (_, true) => ROW_SELECTED_STYLE,
            (false, false) => ROW_OTHER_VERSION_STYLE,
            (true, false) => ROW_STYLE,
        };
        let answer = |yes: bool| {
            let list = if yes { &self.texts.yes } else { &self.texts.no };
            list.nodes.clone()
        };
        let ping = match server.ping {
            -2 => "????".to_owned(),
            -1 => "-".to_owned(),
            ms => ms.to_string(),
        };
        let mut version = Vec::new();
        if !same {
            // `PackTextAttributes(0, 0, 0, 0, 0x1d1dbf)`.
            let red = TextAttributes::new(0x1d_1dbf << 8, 0xffff_ff00, 0);
            version.push(RdlNode::Attributes(red));
        }
        let (major, minor) = (server.version >> 24, (server.version >> 16) & 0xff);
        version.push(text(&format!("{major}.{minor}")));
        let mut icons = Vec::new();
        for (set, plain, blue, grey) in [
            (server.password, LOCKED, BLUE_LOCK, GRAY_LOCK),
            (server.pvp, SKULL, BLUE_SKULL, GRAY_SKULL),
        ] {
            if set {
                let index = match (selected, same) {
                    (true, _) => plain,
                    (false, true) => blue,
                    (false, false) => grey,
                };
                icons.push(self.image(index));
            }
        }
        let players = format!("{}/{}", server.players, server.max_players);
        let cells: [Vec<RdlNode>; 7] = [
            vec![text(&server.name)],
            vec![text(&server.address)],
            answer(server.known),
            vec![text(&ping)],
            vec![text(&players)],
            version,
            icons,
        ];
        for (column, content) in cells.iter().enumerate() {
            self.set_cell(ui, row, column, content, style);
        }
        let payload = Rc::clone(server);
        table(ui, w.table, |t| {
            if let Some(r) = t.row_mut(row) {
                r.selectable = true;
                r.hoverable = true;
                r.payload = Some(payload);
            }
        });
    }

    /// `RebuildTable`: the servers from the scroll bar's place on, the
    /// remembered one selected, the rows left over emptied.
    pub fn rebuild_table(&mut self, ui: &mut Ui) {
        let Some(w) = self.widgets else { return };
        let servers: Vec<Rc<ServerRow>> = self.list.as_ref().map_or_else(Vec::new, |list| {
            let rows = list.borrow().rows(&self.view);
            rows.into_iter().map(Rc::new).collect()
        });
        let rows = table(ui, w.table, |t| {
            t.clear_selection();
            t.row_edges.len()
        })
        .unwrap_or(0);
        let visible = rows.saturating_sub(1);
        if let Some(s) = ui.widget_mut::<UiScroll>(w.scroll) {
            s.set_range(0.0, count(servers.len()));
            s.set_page(count(visible));
            s.set_step(1.0);
            self.first_visible = usize::try_from(trunc_to_i32(f64::from(s.value))).unwrap_or(0);
        }
        if servers.len() > visible && !self.leaving {
            show(ui, w.scroll);
        } else {
            hide(ui, w.scroll);
        }
        let mut shown = servers.iter().skip(self.first_visible);
        for row in 1..u32::try_from(rows).unwrap_or(0) {
            let Some(server) = shown.next() else {
                self.clear_row(ui, w.table, row);
                continue;
            };
            self.fill_row(ui, row, server);
            if self.selected == Some(server.id) {
                // `SelectRow`, whose 0x300D shows the details again; this
                // page is at work, so the message would come too late.
                let selected = table(ui, w.table, |t| {
                    let on = t.row_mut(row).is_some_and(|r| r.selectable);
                    if on {
                        t.selected = true;
                        t.selected_row = row;
                    }
                    on
                });
                if selected == Some(true) {
                    self.show_details(ui, server, false);
                }
            }
        }
    }

    /// `SetToolTipsEnabled`: the legend's tip stays off.
    fn set_tool_tips(&self, ui: &mut Ui, on: bool) {
        let Some(w) = self.widgets else { return };
        for id in [
            w.table,
            w.connect,
            w.main_menu,
            w.set_filter,
            w.details,
            w.refresh,
            w.status,
        ] {
            window(ui, id, |b| b.tooltip_enabled = on);
        }
        window(ui, w.legend, |b| b.tooltip_enabled = false);
    }

    fn buttons(w: &Widgets) -> [NodeId; 4] {
        [w.connect, w.main_menu, w.set_filter, w.refresh]
    }

    /// The widgets shown at rest only, the scroll bar aside.
    fn table_side(&self, w: &Widgets) -> Vec<NodeId> {
        let mut side = vec![
            w.table, w.legend, w.details, w.title, w.subtitle, w.status, w.add, w.remove,
        ];
        side.extend(self.version);
        side
    }

    /// `ConnectToServer` came back connected: the page slides out to the
    /// login (state 2).
    pub fn leave_connected(&mut self, ui: &mut Ui) {
        self.begin_leave(ui);
        self.to_login = true;
    }

    /// `BeginLeave`.
    fn begin_leave(&mut self, ui: &mut Ui) {
        let Some(w) = self.widgets else { return };
        self.leaving = true;
        self.to_login = false;
        self.slide_t = 0.0;
        for id in self.table_side(&w) {
            hide(ui, id);
        }
        hide(ui, w.scroll);
        for id in Self::buttons(&w) {
            set_interactive(ui, id, false);
            window(ui, id, |b| b.skip_upload = true);
        }
        ui.services.play_ui_sound_slot(SWISH_SLOT);
        self.set_tool_tips(ui, false);
    }

    /// The buttons and the boxes at the slide's place: Back, Set Filter and
    /// the select box from the left, the others from the right.
    fn place(&self, ui: &mut Ui, w: &Widgets, t: f64) {
        #[allow(clippy::cast_possible_truncation)]
        let (right, left) = (
            Vector::new(t as f32, 0.0, 0.0),
            Vector::new(-t as f32, 0.0, 0.0),
        );
        for (id, offset) in [
            (w.main_menu, right),
            (w.set_filter, right),
            (w.connect, left),
            (w.refresh, left),
        ] {
            ui.property(id, Property::Offset(offset));
        }
        let moved = |home: Vector, by: Vector| {
            let x = f64::from(home.x) + f64::from(by.x);
            #[allow(clippy::cast_possible_truncation)]
            let x = x as f32;
            Vector::new(x, home.y, home.z)
        };
        ui.set_position(w.info_box, moved(self.homes[0], left));
        ui.set_position(w.select_box, moved(self.homes[1], right));
    }

    /// The slide's end.
    fn arrive(&mut self, ui: &mut Ui, w: &Widgets) {
        self.place(ui, w, 0.0);
        for id in self.table_side(w) {
            show(ui, id);
        }
        for id in Self::buttons(w) {
            window(ui, id, |b| b.skip_upload = false);
        }
        self.set_tool_tips(ui, true);
        self.slide_t = 2.0;
    }

    /// `Slot23`'s clicks (0x3004).
    fn click(&mut self, ui: &mut Ui, id: NodeId, command: u32) -> bool {
        ui.services.play_or_rewind_ui_sound_slot(0);
        let Some(w) = self.widgets else { return false };
        match command {
            CMD_MAIN_MENU => self.begin_leave(ui),
            CMD_SET_FILTER => self.open_filter(ui, id),
            CMD_REFRESH => {
                let rows = table(ui, w.table, |t| t.row_edges.len()).unwrap_or(0);
                for row in 1..u32::try_from(rows).unwrap_or(0) {
                    self.clear_row(ui, w.table, row);
                }
                self.reset_details(ui);
                self.scroll_details_to_top(ui, w.details);
                if let Some(list) = &self.list {
                    list.borrow_mut().reset();
                }
            }
            CMD_CONNECT => {
                self.connect(ui, id);
                return true;
            }
            CMD_ADD => {
                let caller = ModalCaller {
                    owner: id,
                    tag: TAG_ADD,
                };
                let _ = prompt::run_text_entry_text(ui, ADD_TEXT, caller);
                return true;
            }
            CMD_REMOVE => {
                self.ask_remove(ui, id);
                return true;
            }
            _ => {}
        }
        false
    }

    /// The address typed: OK adds the server and selects it.
    fn add_answer(&mut self, ui: &mut Ui, result: u32) {
        let text = prompt::take_entered_text().unwrap_or_default();
        let text = String::from_utf16_lossy(&text);
        if result != 1 || text.trim().is_empty() {
            return;
        }
        let Some(added) = self.list.as_ref().map(|l| l.borrow_mut().add(&text)) else {
            return;
        };
        match added {
            Ok(server) => {
                self.selected = Some(server);
                self.rebuild_table(ui);
            }
            Err(why) => {
                let _ = crate::neuronet::error::open_message(ui, why.as_bytes());
            }
        }
    }

    /// Remove asks first.
    fn ask_remove(&mut self, ui: &mut Ui, id: NodeId) {
        let Some(server) = self.selected_server(ui) else {
            return;
        };
        let question = format!(
            "Remove {} from the list? The client forgets its certificate. Your characters stay \
             on the server.",
            server.name
        );
        let caller = ModalCaller {
            owner: id,
            tag: TAG_REMOVE,
        };
        let style = super::type_select::PROMPT_STYLE;
        self.removing = prompt::run_yes_no_text(ui, &question, style, caller).map(|_| server.id);
    }

    /// The question answered: yes takes the server off the list.
    fn remove_answer(&mut self, ui: &mut Ui, result: u32) {
        let Some(server) = self.removing.take().filter(|_| result == 1) else {
            return;
        };
        if let Some(list) = &self.list {
            list.borrow_mut().remove(server);
        }
        if self.selected == Some(server) {
            self.selected = None;
            self.reset_details(ui);
        }
        self.rebuild_table(ui);
    }

    /// Set Filter: the tool tips off and the filter box up
    /// (`ServerFilterDialogRun`).
    fn open_filter(&mut self, ui: &mut Ui, id: NodeId) {
        if self.dialog.is_none() {
            self.set_tool_tips(ui, false);
            self.dialog = server_filter_dialog::open(ui, id, self.view.choice.clone());
            if self.dialog.is_none() {
                self.set_tool_tips(ui, true);
                self.rebuild_table(ui);
            }
        }
    }

    /// The filter box's choice taken; once it has closed, the box deleted,
    /// the tool tips on and the table built again.
    fn follow_filter(&mut self, ui: &mut Ui) {
        let Some(id) = self.dialog else { return };
        let mut closed = true;
        if let Some(d) = ui.widget::<ServerFilterDialog>(id) {
            self.view.choice.clone_from(&d.choice);
            closed = d.closed;
        }
        if closed {
            self.dialog = None;
            ui.delete_tree(id);
            self.set_tool_tips(ui, true);
            self.rebuild_table(ui);
        }
    }

    /// `ConnectToServer`: a locked server asks for its password first (ids
    /// 0x60071, the OK box's tip 0xd48).
    fn connect(&mut self, ui: &mut Ui, id: NodeId) {
        if self.leaving {
            return;
        }
        let Some(chosen) = self.selected_server(ui).filter(|s| s.joinable()) else {
            return;
        };
        let server = chosen.id;
        if !chosen.password {
            let password = String::new();
            self.connect_requested = Some(ConnectRequest { server, password });
            return;
        }
        let caller = ModalCaller {
            owner: id,
            tag: TAG_PASSWORD,
        };
        self.asking =
            prompt::run_text_entry(ui, PASSWORD_IDS, &[], PASSWORD_TIP, caller).map(|_| server);
    }

    /// The password prompt answered: OK connects with the text, anything
    /// else ends the connect.
    fn password_answer(&mut self, result: u32) {
        let text = prompt::take_entered_text().unwrap_or_default();
        if let Some(server) = self.asking.take()
            && result == 1
        {
            let password = String::from_utf16_lossy(&text);
            self.connect_requested = Some(ConnectRequest { server, password });
        }
    }

    /// A header click (0xf001): the same column turns its order, another
    /// becomes the sort column.
    fn sort_by(&mut self, ui: &mut Ui, cell: u32) -> bool {
        let column = cell as usize;
        if column >= COLUMNS.len() {
            return false;
        }
        if column == self.view.sort_column {
            self.view.ascending[column] = !self.view.ascending[column];
        } else {
            self.view.sort_column = column;
        }
        self.set_headers(ui);
        self.rebuild_table(ui);
        true
    }

    /// A row selected (0x300d): its details, and both rows drawn again.
    fn select(&mut self, ui: &mut Ui, id: NodeId, row: u32) {
        self.reset_details(ui);
        let previous = self.selected.take();
        let rows: Vec<Option<Rc<ServerRow>>> = table(ui, id, |t| {
            (0..t.row_edges.len())
                .map(|r| {
                    let r = t.row_mut(u32::try_from(r).ok()?)?;
                    row_server(r)
                })
                .collect()
        })
        .unwrap_or_default();
        let Some(Some(server)) = rows.get(row as usize) else {
            return;
        };
        self.show_details(ui, server, previous != Some(server.id));
        self.selected = Some(server.id);
        self.fill_row(ui, row, server);
        if previous == self.selected {
            return;
        }
        for (at, other) in (0u32..).zip(&rows) {
            if let Some(other) = other
                && previous == Some(other.id)
            {
                self.fill_row(ui, at, other);
                return;
            }
        }
    }

    /// `OnEvent`: `USER_CANCEL` goes back at once unless the page leaves.
    pub fn on_event(&mut self, ui: &mut Ui, msg: u32) -> bool {
        if msg != EVENT_CANCEL {
            return false;
        }
        if !self.leaving {
            self.result = 1;
            ui.services.mouse_set_cursor(b"Arrow");
        }
        true
    }

    fn find_widgets(&self) -> Option<Widgets> {
        let page = self.master.page.as_ref()?;
        Some(Widgets {
            connect: page.find(b"Connect")?,
            main_menu: page.find(b"MainMenu")?,
            set_filter: page.find(b"SetFilter")?,
            table: page.find(TABLE_NAME.as_bytes())?,
            scroll: page.find(b"ServerScroll")?,
            details: page.find(b"ServerDetails")?,
            status: page.find(b"ListServerStatus")?,
            add: page.find(ADD_NAME)?,
            remove: page.find(REMOVE_NAME)?,
            refresh: page.find(b"Refresh")?,
            title: page.find(b"Title")?,
            info_box: page.find(b"ServerInfoBox")?,
            select_box: page.find(b"ServerSelectBox")?,
            subtitle: page.find(b"SubTitle")?,
            legend: page.find(b"Legend")?,
        })
    }

    /// The images and the texts `Create` loads.
    fn load(&mut self, ui: &mut Ui) {
        self.images = load_images(ui, &IMAGES);
        self.texts = Texts {
            headers: HEADER_IDS.map(|ids| ids_list(ui, ids, false)),
            yes: ids_list(ui, 0x727, false),
            no: ids_list(ui, 0x728, false),
            details: ids_list(ui, 0x744, false),
            restricted: ids_list(ui, 0x6007c, true),
            password: ids_list(ui, 0x750, false),
            no_new_players: ids_list(ui, 0x74f, false),
        };
    }

    /// The table's look, its tips, its edges and its header.
    fn set_up_table(&mut self, ui: &mut Ui, w: &Widgets) {
        let saved = self
            .list
            .as_ref()
            .and_then(|l| l.borrow().edges(TABLE_NAME))
            // Not the reference's, with the LAN column.
            .filter(|e| e.cols.len() == COLUMNS.len());
        table(ui, w.table, |t| {
            t.set_tip_mode(w.table, 3);
            for (column, ids) in (0u32..).zip(HEADER_TIP_IDS) {
                if let Some(tip) = t.cell_tip_mut(0, column) {
                    tip.ids_alt = ids;
                }
            }
            t.set_frame_color(HUD_CHROME_RGBA);
            t.set_grab_distance(0.004);
            t.set_resizable(false, true);
            t.set_layout_flag(true);
            t.set_header_rows(1);
            t.set_borders(false, false, false, true);
            t.set_row_highlights(false);
            t.set_cell_margins(2, 2);
            let edges = saved.unwrap_or_else(|| {
                let mut edges = t.edges();
                for (edge, default) in edges.cols.iter_mut().zip(DEFAULT_COLUMN_EDGES) {
                    *edge = default;
                }
                edges
            });
            t.set_edges(&edges);
        });
        self.set_headers(ui);
        let rows = table(ui, w.table, |t| t.row_edges.len()).unwrap_or(0);
        for row in 1..u32::try_from(rows).unwrap_or(0) {
            self.clear_row(ui, w.table, row);
        }
        if let Some(s) = ui.widget_mut::<UiScroll>(w.scroll) {
            s.set_arrow_colors(CHROME_COLOR, CHROME_COLOR);
            s.set_bar_colors(CHROME_COLOR, CHROME_COLOR);
            s.set_range(0.0, count(rows.saturating_sub(1)));
            s.set_page(count(rows.saturating_sub(1)));
            s.set_step(1.0);
            s.set_value(0.0);
        }
    }

    /// The title, the subtitle and the legend.
    fn set_captions(&self, ui: &mut Ui, w: &Widgets) {
        let list = |ui: &Ui, ids| RdlNode::Ref(ids_list(ui, ids, true));
        let title = [
            RdlNode::Justify(Justify::Center),
            RdlNode::Style(0x1df5),
            list(ui, 0x60072),
        ];
        set_content(ui, w.title, &title);
        let subtitle = [
            RdlNode::Justify(Justify::Left),
            RdlNode::Style(0x43e0),
            list(ui, 0x6007d),
        ];
        set_content(ui, w.subtitle, &subtitle);
        let legend = [
            RdlNode::Style(TEXT_STYLE),
            RdlNode::Justify(Justify::Center),
            self.image(BLUE_LOCK),
            list(ui, 0x6007a),
            text(" "),
            self.image(BLUE_SKULL),
            list(ui, 0x6007b),
        ];
        set_content(ui, w.legend, &legend);
    }
}

/// The server of a table row.
fn row_server(
    row: &neuron_client::ui::controls::fast_table::FastTableRow,
) -> Option<Rc<ServerRow>> {
    Rc::clone(row.payload.as_ref()?).downcast().ok()
}

impl Widget for PageServerSelect {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }

    /// `Create`. False when a widget is missing (the reference would use a
    /// null pointer).
    fn create(
        &mut self,
        ui: &mut Ui,
        id: NodeId,
        parent: Option<NodeId>,
        _payload: &mut Payload<'_>,
    ) -> bool {
        if !self.master.create(ui, id, parent, &mut Payload::None) {
            return false;
        }
        self.selected = None;
        self.connect_requested = None;
        self.asking = None;
        self.removing = None;
        self.result = 0;
        self.widgets = self.find_widgets();
        let Some(w) = self.widgets else { return false };
        self.version = create_version_label(ui, id);
        ui.services.register_event(id, EVENT_CANCEL);
        self.load(ui);
        for (widget, ids) in [
            (w.connect, 0xac7),
            (w.main_menu, 0xac6),
            (w.set_filter, 0xaf0),
            (w.details, 0xac8),
            (w.status, 0xade),
            (w.refresh, 0xac9),
        ] {
            window(ui, widget, |b| b.hover.ids_alt = ids);
        }
        self.set_up_table(ui, &w);
        window(ui, w.details, |b| b.set_auto_scrollbar(true));
        self.set_captions(ui, &w);
        set_interactive(ui, w.refresh, true);
        self.reset_details(ui);

        self.slide_t = -1.5;
        self.leaving = false;
        for widget in self.table_side(&w) {
            hide(ui, widget);
        }
        hide(ui, w.scroll);
        for button in Self::buttons(&w) {
            window(ui, button, |b| b.skip_upload = true);
        }
        self.homes =
            [w.info_box, w.select_box].map(|b| ui.node(b).map_or(Vector::ZERO, |n| n.position));
        true
    }

    /// `Destroy`: the event dropped, the table's edges kept, the widgets
    /// gone.
    fn destroy(&mut self, ui: &mut Ui, id: NodeId) {
        ui.services.unregister_event(id, EVENT_CANCEL);
        // The page left under its filter box, by Escape: the filter as it
        // was, as the box's own Escape puts it back.
        if let Some(dialog) = self.dialog.take() {
            if let Some(d) = ui.widget::<ServerFilterDialog>(dialog) {
                self.view.choice.clone_from(&d.backup);
            }
            ui.delete_tree(dialog);
        }
        if let Some(w) = self.widgets.take() {
            let edges = table(ui, w.table, |t| t.edges());
            if let (Some(edges), Some(list)) = (edges, &self.list) {
                list.borrow_mut().keep_edges(TABLE_NAME, &edges);
            }
        }
        self.master.destroy(ui, id);
        if let Some(version) = self.version.take() {
            ui.delete(version);
        }
        self.images.clear();
        ui.services.mouse_set_cursor(b"Arrow");
    }

    fn on_delete(&mut self, ui: &mut Ui, id: NodeId) {
        self.master.on_delete(ui, id);
    }

    fn update(&mut self, ui: &mut Ui, id: NodeId) {
        let Some(w) = self.widgets else {
            ui.base_update(id);
            return;
        };
        self.follow_filter(ui);
        // At rest: the list pumped, Connect live only with a server. (The
        // slide in has parked at 2; a leave does not pump.)
        if self.slide_t > 1.0 && !self.leaving {
            let changed = self.list.as_ref().is_some_and(|l| l.borrow_mut().pump());
            if changed {
                self.rebuild_table(ui);
            }
            let chosen = self.selected_server(ui);
            let joinable = chosen.as_ref().is_some_and(|s| s.joinable());
            for (button, live) in [(w.connect, joinable), (w.remove, chosen.is_some())] {
                if let Some(n) = ui.node_mut(button) {
                    if live {
                        n.flags |= ACTIVE;
                    } else {
                        n.flags &= !ACTIVE;
                    }
                }
                set_interactive(ui, button, live);
            }
            let notice = self
                .list
                .as_ref()
                .and_then(|l| l.borrow_mut().take_notice());
            if let Some(notice) = notice {
                let _ = crate::neuronet::error::open_message(ui, notice.as_bytes());
            }
        }

        let dt = ui.frame_time;
        if self.slide_t <= 1.0 && !self.leaving {
            self.slide_t += dt.min(0.5) * 1.5;
            if self.slide_t <= 0.0 {
                self.place(ui, &w, self.slide_t);
            } else {
                self.arrive(ui, &w);
            }
            if self.slide_t > -0.8 && self.slide_t < -0.1 {
                ui.services.play_ui_sound_slot(SWISH_SLOT);
            }
        }
        if self.leaving {
            self.slide_t -= dt * 1.5;
            self.place(ui, &w, self.slide_t);
            if self.slide_t <= -1.5 {
                for widget in Self::buttons(&w) {
                    hide(ui, widget);
                }
                hide(ui, w.info_box);
                hide(ui, w.select_box);
                self.result = if self.to_login { 2 } else { 1 };
                self.leaving = false;
            }
        }
        ui.base_update(id);
    }

    fn draw(&mut self, ui: &mut Ui, id: NodeId, host: &mut dyn DrawHost) {
        self.master.draw(ui, id, host);
    }

    /// `Slot23`: the buttons' clicks.
    fn broadcast(&mut self, ui: &mut Ui, id: NodeId, msg: u32, a: u32, b: u32) -> bool {
        if msg == prompt::MSG_MODAL_ANSWER {
            match a {
                TAG_PASSWORD => self.password_answer(b),
                TAG_ADD => self.add_answer(ui, b),
                TAG_REMOVE => self.remove_answer(ui, b),
                _ => return false,
            }
            return true;
        }
        msg == MSG_CLICK && self.click(ui, id, a)
    }

    /// The table's and the scroll bar's messages, as their slot 23 ones.
    fn child_message(&mut self, ui: &mut Ui, id: NodeId, message: &ChildMessage) -> bool {
        let Some(w) = self.widgets else { return false };
        match *message {
            ChildMessage::TableCellPress { from, cell } if from == w.table => {
                self.sort_by(ui, cell)
            }
            ChildMessage::TableSelect { from, row } if from == w.table => {
                self.select(ui, w.table, row);
                true
            }
            ChildMessage::TableDoubleClick { from, .. } if from == w.table => {
                self.connect(ui, id);
                true
            }
            ChildMessage::ScrollChanged { from, .. } if from == w.scroll => {
                self.rebuild_table(ui);
                true
            }
            _ => false,
        }
    }

    fn property(&mut self, _ui: &mut Ui, _id: NodeId, _property: Property<'_>) -> isize {
        0
    }
}

/// The page's node: made once, without a class name, as the reference's
/// static `G_PageServerSelect`.
pub fn make_page(ui: &mut Ui) -> NodeId {
    ui.alloc(Some(Box::new(PageServerSelect::new())))
}

/// The names of the port's own buttons.
const ADD_NAME: &[u8] = b"AddServer";
const REMOVE_NAME: &[u8] = b"RemoveServer";

/// The page file's widgets as the port shows them: the table without the
/// LAN column, and Add server... and Remove in the place of the status
/// line, which has nothing to say without a list server (D1311).
fn with_own_widgets(mut desc: PageDesc) -> PageDesc {
    for e in &mut desc.entries {
        if e.name == TABLE_NAME.as_bytes()
            && let EntryPayload::Table { int6, .. } = &mut e.payload
        {
            *int6 = 7;
        }
    }
    for (name, caption, command, left, width) in [
        (ADD_NAME, "Add server...", CMD_ADD, 0.130_859_38, 0.25),
        (
            REMOVE_NAME,
            "Remove",
            CMD_REMOVE,
            0.380_859_38,
            0.215_494_79,
        ),
    ] {
        desc.entries.push(WidgetEntry {
            type_name: b"UITextMsgButton".to_vec(),
            name: name.to_vec(),
            left,
            top: 0.307_291_67,
            right: width,
            bottom: 0.071_625,
            payload: EntryPayload::TextMsgButton {
                right: width,
                bottom: 0.071_625,
                caption: caption.encode_utf16().collect(),
                extra_int: command.cast_signed(),
                extra_id: 0,
                style: Style::None,
            },
        });
    }
    desc
}

/// `EnterMenuState` case 5's page part: the list reset, the page file
/// loaded and the page created over `list`. False when the file does not
/// load or a widget is missing.
pub fn enter_server_page(ui: &mut Ui, page: NodeId, list: Rc<RefCell<dyn ServerList>>) -> bool {
    list.borrow_mut().reset();
    let desc = ui
        .services
        .data_file(PAGE_FILE)
        .map(|bytes| PageDesc::load(&bytes));
    let Some(desc) = desc.filter(|d| d.ok) else {
        return false;
    };
    let desc = with_own_widgets(desc);
    if let Some(p) = ui.widget_mut::<PageServerSelect>(page) {
        p.master = MasterWin::new(&desc);
        p.list = Some(list);
    }
    ui.with_widget(page, false, |w, ui| {
        w.create(ui, page, None, &mut Payload::None)
    })
}
