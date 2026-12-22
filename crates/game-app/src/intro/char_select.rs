//! The multiplayer character page (`page_character_select.cpp`, menu state
//! 9): `PageCharacterSelect` over `Interface\intro\PAGE_CharacterSelect.
//! page`: the player's characters on the server in a table, the server's
//! details and its message of the day.
//!
//! The page slides in at 1.3 per second from -1 (the frame time capped at
//! 0.5 s) and out at 1.5 to -0.9. Load slides it out and then takes the
//! selected character into the game (state 12), New goes to the character's
//! creation (state 14), Back to the server page through state 4 and Main
//! Menu to state 1, both without the server.
//!
//! `G_LoginMgr`'s part is the caller's: it hands the page the server
//! ([`ServerInfo`]) before `Create`, the characters when their list has
//! come ([`PageCharacterSelect::set_characters`]) and the message of the day
//! ([`PageCharacterSelect::set_motd`]), and takes what the page asks
//! ([`PageCharacterSelect::request`]).

use std::cell::RefCell;
use std::rc::Rc;

use neuron_client::text::layout::list::lex_compare;
use neuron_client::text::rdl::{Justify, RdlNode, RenderDisplayList, RichImage, append_plain_text};
use neuron_client::ui::controls::fast_table::{FastTableRow, UiFastTable};
use neuron_client::ui::controls::scroll::UiScroll;
use neuron_client::ui::page::{MasterWin, PageDesc};
use neuron_client::ui::pulse::HUD_CHROME_RGBA;
use neuron_client::ui::tree::{
    ACTIVE, ChildMessage, DrawHost, NodeId, Payload, Property, Ui, Widget,
};
use neuron_core::math::Vector;
use neuron_core::msvcrt::qsort;
use neuron_core::num::trunc_to_i32;

use super::page_util::{
    count, hide, ids_list, load_images, set_content, set_interactive, show, table, window,
};
use super::server_select::ServerList;

/// `kPageCharacterSelect`.
pub const PAGE_FILE: &[u8] = b"Interface\\intro\\PAGE_CharacterSelect.page";
/// The table's name in the page file and in the saved layouts.
pub const TABLE_NAME: &str = "CharacterTable";

/// The click message of the page's buttons and their commands.
pub const MSG_CLICK: u32 = 0x3004;
pub const CMD_BACK: u32 = 0x3e9;
pub const CMD_MAIN_MENU: u32 = 0x3ea;
pub const CMD_NEW: u32 = 0x3001;
pub const CMD_DELETE: u32 = 0x3002;
pub const CMD_LOAD: u32 = 0x3003;
/// The confirm box's answer.
const MSG_CONFIRM_ANSWER: u32 = 0x3006;
/// `USER_CANCEL`'s HUD event.
const EVENT_CANCEL: u32 = 0xf;
/// `ui_motion_swish`'s UI sound slot.
const SWISH_SLOT: u32 = 0x1b;
/// A server keeps five characters of an account.
const MAX_CHARACTERS: usize = 5;

/// The columns: the name, the rank, the money, the ship and the system.
const COLUMNS: usize = 5;
/// `kColumnHeaderIds`, `kColumnHeaderTipIds`, `kDefaultColumnEdges`.
const HEADER_IDS: [u32; COLUMNS] = [0xaf1, 0x6_002f, 0xaf2, 0x6_004a, 0x6_0049];
const HEADER_TIP_IDS: [i32; COLUMNS] = [0xad2, 0x1b64, 0xad3, 0x1b65, 0x1b66];
#[allow(clippy::excessive_precision)]
const DEFAULT_COLUMN_EDGES: [f32; COLUMNS] =
    [0.0, 0.228_489_995, 0.316_978_991, 0.413_801_998, 0.640_625];

const HEADER_SORT_STYLE: u16 = 0xd190;
const HEADER_STYLE: u16 = 0xd824;
const ROW_SELECTED_STYLE: u16 = 0x3343;
const ROW_STYLE: u16 = 0x69f5;
const CAPTION_STYLE: u16 = 0x4433;
const TEXT_STYLE: u16 = 0x76ec;
const TITLE_STYLE: u16 = 0x1df5;

const IMAGES: [&[u8]; 2] = [
    b"interface\\intro\\images\\uppip.bmp",
    b"interface\\intro\\images\\DownPip.bmp",
];
const UP_PIP: usize = 0;
const DOWN_PIP: usize = 1;

/// `ChromeColor()` as a dword.
const CHROME_COLOR: u32 = u32::from_le_bytes(HUD_CHROME_RGBA);

/// `ScaleVec3(.., 1.20000005f)`: how far the side boxes slide.
const BOX_SCALE: f32 = 1.2;

/// A character as the table shows it (`CCharacterSet::CharacterInfo`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CharacterRow {
    /// `CHARACTER_ID`.
    pub id: Vec<u8>,
    pub name: Vec<u16>,
    pub rank: u32,
    pub money: i32,
    /// `ChatGetShipArchName`, `ChatGetSystemName`.
    pub ship: Vec<u16>,
    pub system: Vec<u16>,
}

/// The server's details the page shows (`GetCurrentServer`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ServerInfo {
    pub name: String,
    pub description: String,
    pub password: bool,
    pub new_players: bool,
}

/// What the page asks of the client.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CharacterRequest {
    /// `G_LoginMgr.DestroyCharacter`; the answer comes back through
    /// [`PageCharacterSelect::deleted`].
    Delete(Vec<u8>),
    /// `ShutdownServerConnection`.
    Disconnect,
}

/// Where the page slides out to (`LeaveDirection`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Leave {
    /// 1.
    Load,
    /// 2.
    New,
    /// -1.
    Back,
    /// -2.
    MainMenu,
}

#[derive(Clone, Copy, Debug)]
struct Widgets {
    table: NodeId,
    scroll: NodeId,
    load: NodeId,
    new: NodeId,
    delete: NodeId,
    back: NodeId,
    main_menu: NodeId,
    character_box: NodeId,
    motd_box: NodeId,
    details_box: NodeId,
    title: NodeId,
    details: NodeId,
    motd: NodeId,
}

impl Widgets {
    fn buttons(&self) -> [NodeId; 5] {
        [self.load, self.new, self.delete, self.back, self.main_menu]
    }
}

/// `PageCharacterSelect`.
#[derive(Default)]
pub struct PageCharacterSelect {
    /// The `UIPage::MasterWin` part.
    pub master: MasterWin,
    /// `+0x2b4`: the menu state next, 0 for none.
    pub result: i32,
    /// The caller's, set before `Create`: the server, and where the table's
    /// edges are kept.
    pub server: ServerInfo,
    pub layouts: Option<Rc<RefCell<dyn ServerList>>>,
    /// What the client is asked, until it takes it.
    pub request: Option<CharacterRequest>,
    /// `+0x399`: the selected character, then the one chosen.
    pub selected: Option<Vec<u8>>,
    /// `+0x5f8`: the menu's poll reads it.
    pub load_requested: bool,
    /// `+0x5f9`: the menu's poll sets it.
    pub intro_base_left: bool,
    /// The load's `Update` started the loading screen (as
    /// [`super::char_select_single::PageCharacterSelectSingle`]'s).
    pub loading_screen_started: bool,
    /// `+0x5e8`: -1 to 0 sliding in, 2 at rest, 0 to -0.9 leaving.
    pub slide_t: f64,
    /// `+0x390`, `+0x394`.
    pub sort_column: usize,
    pub ascending: [bool; COLUMNS],
    characters: Vec<Rc<CharacterRow>>,
    leaving: Option<Leave>,
    character_chosen: bool,
    widgets: Option<Widgets>,
    headers: [Rc<RenderDisplayList>; COLUMNS],
    images: Vec<Rc<RichImage>>,
    /// The boxes' places: characters, message, details.
    homes: [Vector; 3],
}

fn row_character(row: &FastTableRow) -> Option<Rc<CharacterRow>> {
    Rc::clone(row.payload.as_ref()?).downcast().ok()
}

fn units(text: &[u16]) -> RdlNode {
    RdlNode::Text(text.to_vec())
}

fn plain(text: &str) -> RenderDisplayList {
    let mut list = RenderDisplayList::new();
    let units: Vec<u16> = text.encode_utf16().collect();
    append_plain_text(&mut list, &units, false);
    list
}

/// `x` along the slide, in the C++'s floats.
fn scaled(x: f64, scale: f32) -> f32 {
    #[allow(clippy::cast_possible_truncation)]
    let x = x as f32;
    x * scale
}

/// The comparators of the five columns, ascending; the names through
/// `_wcsicoll` as the server page's (D1310), the ship's and the system's
/// through the lists' `lex_compare`.
fn compare(column: usize, a: &CharacterRow, b: &CharacterRow) -> i32 {
    let names = |a: &[u16], b: &[u16]| {
        let list = |t: &[u16]| {
            let mut l = RenderDisplayList::new();
            l.push(units(t));
            l
        };
        lex_compare(&list(a), &list(b), false)
    };
    match column {
        0 => {
            let lower = |t: &[u16]| String::from_utf16_lossy(t).to_lowercase();
            lower(&a.name).cmp(&lower(&b.name)) as i32
        }
        1 => a.rank.wrapping_sub(b.rank).cast_signed(),
        2 => a.money.wrapping_sub(b.money),
        3 => names(&a.ship, &b.ship),
        _ => names(&a.system, &b.system),
    }
}

impl PageCharacterSelect {
    /// The constructor's: sorted by name.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// `RequestCharacterInfo` answered 1: the list, and the table over it.
    pub fn set_characters(&mut self, ui: &mut Ui, characters: Vec<CharacterRow>) {
        self.characters = characters.into_iter().map(Rc::new).collect();
        self.rebuild_table(ui);
        self.update_buttons(ui);
    }

    /// `RefreshMotd` with a changed message of the day.
    pub fn set_motd(&mut self, ui: &mut Ui, text: &str) {
        let Some(w) = self.widgets else { return };
        let mut nodes = vec![
            RdlNode::Justify(Justify::Center),
            RdlNode::Style(CAPTION_STYLE),
            RdlNode::Ref(ids_list(ui, 0x6_0007, true)),
            RdlNode::Paragraph,
            RdlNode::Justify(Justify::Left),
            RdlNode::Style(TEXT_STYLE),
        ];
        nodes.extend(plain(text).nodes);
        set_content(ui, w.motd, &nodes);
    }

    /// `DestroyCharacter`'s answer: 1 deleted, with the list that is left;
    /// 2 leaves for the server page; anything else shows the error box
    /// 0x73b, over the list asked for again (`relisted`), or 0x73c and the
    /// server page without one.
    pub fn deleted(&mut self, ui: &mut Ui, answer: i32, relisted: Option<Vec<CharacterRow>>) {
        match answer {
            1 => {
                self.selected = None;
                self.set_characters(ui, relisted.unwrap_or_default());
            }
            2 => self.result = 5,
            _ => {
                let failed = if relisted.is_some() { 0x73b } else { 0x73c };
                let _ = crate::neuronet::error::open(ui, failed, None);
                match relisted {
                    Some(list) => self.set_characters(ui, list),
                    None => self.result = 5,
                }
            }
        }
    }

    /// `SetCell`.
    fn set_cell(&self, ui: &mut Ui, row: u32, column: usize, content: &[RdlNode], selected: bool) {
        let Some(w) = self.widgets else { return };
        let sorted = row == 0 && column == self.sort_column;
        let style = match (row, sorted, selected) {
            (0, true, _) => HEADER_SORT_STYLE,
            (0, false, _) => HEADER_STYLE,
            (_, _, true) => ROW_SELECTED_STYLE,
            (_, _, false) => ROW_STYLE,
        };
        let justify = if row == 0 || column != 0 {
            Justify::Center
        } else {
            Justify::Left
        };
        let mut nodes = vec![RdlNode::Style(style), RdlNode::Justify(justify)];
        nodes.extend_from_slice(content);
        if sorted {
            let arrow = if self.ascending[column] {
                DOWN_PIP
            } else {
                UP_PIP
            };
            nodes.push(RdlNode::Image(self.images.get(arrow).map(Rc::clone)));
        }
        let column = u32::try_from(column).unwrap_or(u32::MAX);
        table(ui, w.table, |t| {
            if let Some(cell) = t.cell_mut(row, column) {
                cell.source.nodes = nodes;
                t.invalidate_cell(row, column);
            }
        });
    }

    /// The header's captions; it does not hover.
    fn set_headers(&self, ui: &mut Ui) {
        for (column, caption) in self.headers.iter().enumerate() {
            self.set_cell(ui, 0, column, &caption.nodes, false);
        }
        if let Some(w) = self.widgets {
            table(ui, w.table, |t| {
                if let Some(r) = t.row_mut(0) {
                    r.hoverable = false;
                }
            });
        }
    }

    /// `ClearRow`, and the row made inert.
    fn clear_row(ui: &mut Ui, id: NodeId, row: u32) {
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

    /// `FillRow`.
    fn fill_row(&self, ui: &mut Ui, row: u32, character: &Rc<CharacterRow>) {
        let Some(w) = self.widgets else { return };
        let selected = self.selected.as_ref() == Some(&character.id);
        let number = |n: String| units(&n.encode_utf16().collect::<Vec<u16>>());
        let cells = [
            units(&character.name),
            number(character.rank.to_string()),
            number(character.money.to_string()),
            units(&character.ship),
            units(&character.system),
        ];
        for (column, content) in cells.into_iter().enumerate() {
            self.set_cell(ui, row, column, &[content], selected);
        }
        let payload = Rc::clone(character);
        table(ui, w.table, |t| {
            if let Some(r) = t.row_mut(row) {
                r.selectable = true;
                r.hoverable = true;
                r.payload = Some(payload);
            }
        });
    }

    /// The rows the table has below its header.
    fn visible_rows(ui: &mut Ui, w: &Widgets) -> usize {
        table(ui, w.table, |t| t.row_edges.len())
            .unwrap_or(0)
            .saturating_sub(1)
    }

    /// The bar is shown only when the list does not fit.
    fn show_scroll(&self, ui: &mut Ui, w: &Widgets) {
        if self.characters.len() > Self::visible_rows(ui, w) {
            show(ui, w.scroll);
        } else {
            hide(ui, w.scroll);
        }
    }

    /// `RebuildTable`: the sorted list from the scroll bar's place on, the
    /// selected character's row selected, the rows left over emptied.
    fn rebuild_table(&mut self, ui: &mut Ui) {
        let Some(w) = self.widgets else { return };
        table(ui, w.table, UiFastTable::clear_selection);
        let visible = Self::visible_rows(ui, &w);
        let mut first = 0;
        if let Some(s) = ui.widget_mut::<UiScroll>(w.scroll) {
            s.set_range(0.0, count(self.characters.len()));
            s.set_page(count(visible));
            s.set_step(1.0);
            first = usize::try_from(trunc_to_i32(f64::from(s.value))).unwrap_or(0);
        }
        self.show_scroll(ui, &w);
        let mut sorted = self.characters.clone();
        if sorted.is_empty() {
            self.selected = None;
        }
        let (column, up) = (self.sort_column, self.ascending[self.sort_column]);
        qsort(&mut sorted, |a, b| {
            let order = compare(column, a, b);
            if up { order } else { order.wrapping_neg() }
        });
        let mut shown = sorted.iter().skip(first);
        for row in 1..=u32::try_from(visible).unwrap_or(0) {
            let Some(character) = shown.next() else {
                Self::clear_row(ui, w.table, row);
                continue;
            };
            self.fill_row(ui, row, character);
            if self.selected.as_ref() == Some(&character.id) {
                // `SelectRow`; its 0x300D would find the same row.
                table(ui, w.table, |t| {
                    t.selected = true;
                    t.selected_row = row;
                });
            }
        }
    }

    /// `UpdateButtons`: Load and Delete live with a selection, New while
    /// the account has fewer than five characters.
    fn update_buttons(&self, ui: &mut Ui) {
        let Some(w) = self.widgets else { return };
        let chosen = self.selected.is_some();
        for (id, live) in [
            (w.load, chosen),
            (w.delete, chosen),
            (w.new, self.characters.len() < MAX_CHARACTERS),
        ] {
            if let Some(n) = ui.node_mut(id) {
                if live {
                    n.flags |= ACTIVE;
                } else {
                    n.flags &= !ACTIVE;
                }
            }
            set_interactive(ui, id, live);
        }
    }

    fn set_tool_tips(ui: &mut Ui, w: &Widgets, on: bool) {
        for id in w.buttons().into_iter().chain([w.details, w.motd]) {
            window(ui, id, |b| b.tooltip_enabled = on);
        }
    }

    /// The widgets shown at rest only, the scroll bar aside.
    fn texts(w: &Widgets) -> [NodeId; 4] {
        [w.details, w.motd, w.title, w.table]
    }

    /// `BeginLeave`.
    fn begin_leave(&mut self, ui: &mut Ui, to: Leave) {
        let Some(w) = self.widgets else { return };
        self.leaving = Some(to);
        self.slide_t = 0.0;
        for id in w.buttons() {
            set_interactive(ui, id, false);
            window(ui, id, |b| b.skip_upload = true);
        }
        for id in Self::texts(&w) {
            hide(ui, id);
        }
        hide(ui, w.scroll);
        ui.services.play_ui_sound_slot(SWISH_SLOT);
        Self::set_tool_tips(ui, &w, false);
    }

    /// The buttons and the details from the left, the characters from the
    /// right, the message from below, at the slide's place.
    fn place(&self, ui: &mut Ui, w: &Widgets, t: f64) {
        #[allow(clippy::cast_possible_truncation)]
        let along = t as f32;
        for id in w.buttons() {
            ui.property(id, Property::Offset(Vector::new(along, 0.0, 0.0)));
        }
        let [characters, motd, details] = self.homes;
        let add = |a: f32, b: f32| a + b;
        let moved =
            |home: Vector, x: f32, y: f32| Vector::new(add(home.x, x), add(home.y, y), home.z);
        ui.set_position(
            w.character_box,
            moved(characters, scaled(-t, BOX_SCALE), 0.0),
        );
        ui.set_position(w.motd_box, moved(motd, 0.0, along));
        ui.set_position(w.details_box, moved(details, scaled(t, BOX_SCALE), 0.0));
    }

    /// The slide's end.
    fn arrive(&mut self, ui: &mut Ui, w: &Widgets) {
        self.place(ui, w, 0.0);
        for id in w.buttons() {
            window(ui, id, |b| b.skip_upload = false);
        }
        for id in Self::texts(w) {
            show(ui, id);
        }
        self.show_scroll(ui, w);
        Self::set_tool_tips(ui, w, true);
        for (id, ids) in [
            (w.load, 0xad5),
            (w.new, 0xad6),
            (w.delete, 0xad7),
            (w.back, 0xad4),
            (w.main_menu, 0xac6),
            (w.details, 0xac8),
            (w.motd, 0xae4),
        ] {
            window(ui, id, |b| b.hover.ids_alt = ids);
        }
        self.slide_t = 2.0;
    }

    /// The slide out's end: everything hidden, then where it leads.
    fn left(&mut self, ui: &mut Ui, w: &Widgets, to: Leave) {
        for id in w.buttons().into_iter().chain([
            w.details,
            w.motd,
            w.title,
            w.character_box,
            w.motd_box,
            w.details_box,
        ]) {
            hide(ui, id);
        }
        self.leaving = None;
        match to {
            Leave::Load => self.load_requested = true,
            Leave::New => self.result = 0xe,
            Leave::MainMenu => {
                self.request = Some(CharacterRequest::Disconnect);
                self.result = 1;
            }
            Leave::Back => {
                self.request = Some(CharacterRequest::Disconnect);
                self.result = 4;
            }
        }
    }

    /// The character of the table's selected row.
    fn selected_character(ui: &mut Ui, w: &Widgets) -> Option<Rc<CharacterRow>> {
        table(ui, w.table, |t| {
            let row = t.selected_row()?;
            t.row_mut(row).and_then(|r| row_character(r))
        })
        .flatten()
    }

    /// `Slot23`'s clicks (0x3004).
    fn click(&mut self, ui: &mut Ui, id: NodeId, command: u32) -> bool {
        ui.services.play_or_rewind_ui_sound_slot(0);
        let Some(w) = self.widgets else { return false };
        let to = match command {
            CMD_BACK => Leave::Back,
            CMD_MAIN_MENU => Leave::MainMenu,
            CMD_NEW => Leave::New,
            CMD_LOAD => Leave::Load,
            CMD_DELETE => {
                if let Some(c) = Self::selected_character(ui, &w) {
                    let name = c.name.clone();
                    let _ = crate::neuronet::confirm::open_formatted(ui, Some(id), &name, None);
                }
                return true;
            }
            _ => return false,
        };
        self.begin_leave(ui, to);
        true
    }

    /// The row selected (0x300d): the new and the old row drawn again.
    fn select(&mut self, ui: &mut Ui) {
        let Some(w) = self.widgets else { return };
        let old = self.selected.take();
        if let Some(character) = Self::selected_character(ui, &w) {
            self.selected = Some(character.id.clone());
            let rows: Vec<Option<Rc<CharacterRow>>> = table(ui, w.table, |t| {
                (0..t.row_edges.len())
                    .map(|r| row_character(t.row_mut(u32::try_from(r).ok()?)?))
                    .collect()
            })
            .unwrap_or_default();
            for (row, shown) in (0u32..).zip(&rows) {
                if let Some(shown) = shown
                    && (shown.id == character.id || Some(&shown.id) == old.as_ref())
                {
                    self.fill_row(ui, row, shown);
                }
            }
        }
        self.update_buttons(ui);
    }

    /// A header click (0xf001).
    fn sort_by(&mut self, ui: &mut Ui, cell: u32) -> bool {
        let column = cell as usize;
        if column >= COLUMNS {
            return false;
        }
        if column == self.sort_column {
            self.ascending[column] = !self.ascending[column];
        } else {
            self.sort_column = column;
        }
        self.set_headers(ui);
        self.rebuild_table(ui);
        true
    }

    /// `OnEvent`: `USER_CANCEL` leaves the server at once for the server
    /// page. (The reference connects to the server again first and drops
    /// that connection in state 5.)
    pub fn on_event(&mut self, msg: u32) -> bool {
        if msg != EVENT_CANCEL {
            return false;
        }
        if self.leaving.is_none() {
            self.request = Some(CharacterRequest::Disconnect);
            self.result = 5;
        }
        true
    }

    fn find_widgets(&self) -> Option<Widgets> {
        let page = self.master.page.as_ref()?;
        Some(Widgets {
            table: page.find(TABLE_NAME.as_bytes())?,
            scroll: page.find(b"CharacterScroll")?,
            load: page.find(b"LoadCharacter")?,
            new: page.find(b"NewCharacter")?,
            delete: page.find(b"DeleteCharacter")?,
            back: page.find(b"Back")?,
            main_menu: page.find(b"MainMenu")?,
            character_box: page.find(b"CharacterBox")?,
            motd_box: page.find(b"MOTDBox")?,
            details_box: page.find(b"ServerDetailsBox")?,
            title: page.find(b"Title")?,
            details: page.find(b"ServerDetails")?,
            motd: page.find(b"MOTD")?,
        })
    }

    /// The table's look, its tips, its edges and its header, and the bar.
    fn set_up_table(&mut self, ui: &mut Ui, w: &Widgets) {
        let saved = self
            .layouts
            .as_ref()
            .and_then(|l| l.borrow().edges(TABLE_NAME));
        table(ui, w.table, |t| {
            t.set_tip_mode(w.table, 3);
            t.base.tooltip_enabled = true;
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
            let edges = saved.unwrap_or_else(|| {
                let mut edges = t.edges();
                for (edge, default) in edges.cols.iter_mut().zip(DEFAULT_COLUMN_EDGES) {
                    *edge = default;
                }
                edges
            });
            t.set_edges(&edges);
        });
        let rows = count(Self::visible_rows(ui, w));
        if let Some(s) = ui.widget_mut::<UiScroll>(w.scroll) {
            s.set_arrow_colors(CHROME_COLOR, CHROME_COLOR);
            s.set_bar_colors(CHROME_COLOR, CHROME_COLOR);
            s.set_range(0.0, rows);
            s.set_page(rows);
            s.set_step(1.0);
            s.set_value(0.0);
        }
        self.set_headers(ui);
    }

    /// The server's name, its description and what it restricts.
    fn show_server(&self, ui: &mut Ui, w: &Widgets) {
        let caption = |ui: &Ui, ids, cut| {
            [
                RdlNode::Justify(Justify::Center),
                RdlNode::Style(CAPTION_STYLE),
                RdlNode::Ref(ids_list(ui, ids, cut)),
                RdlNode::Paragraph,
                RdlNode::Justify(Justify::Left),
                RdlNode::Style(TEXT_STYLE),
            ]
        };
        let mut nodes = caption(ui, 0x729, false).to_vec();
        let name: Vec<u16> = self.server.name.encode_utf16().collect();
        nodes.extend([units(&name), RdlNode::Paragraph]);
        nodes.extend(caption(ui, 0x744, false));
        nodes.extend(plain(&self.server.description).nodes);
        nodes.push(RdlNode::Paragraph);
        if !self.server.new_players || self.server.password {
            nodes.extend(caption(ui, 0x6_007c, true));
            for (restricted, ids) in [
                (!self.server.new_players, 0x74f),
                (self.server.password, 0x750),
            ] {
                if restricted {
                    nodes.extend([RdlNode::Ref(ids_list(ui, ids, false)), RdlNode::Paragraph]);
                }
            }
        }
        set_content(ui, w.details, &nodes);
    }

    /// The intro base left (`+0x5f9`): the loading screen and the selected
    /// character into the game.
    fn load_selected(&mut self, ui: &mut Ui) {
        if !std::mem::take(&mut self.intro_base_left) {
            return;
        }
        self.load_requested = false;
        if self.character_chosen {
            return;
        }
        crate::loading_screen::start_from_interface(ui);
        self.loading_screen_started = true;
        let Some(w) = self.widgets else { return };
        if let Some(character) = Self::selected_character(ui, &w) {
            self.character_chosen = true;
            self.selected = Some(character.id.clone());
            self.result = 0xc;
        }
    }
}

impl Widget for PageCharacterSelect {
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
        self.result = 0;
        self.request = None;
        self.selected = None;
        self.character_chosen = false;
        self.load_requested = false;
        self.intro_base_left = false;
        self.characters.clear();
        self.ascending = [true; COLUMNS];
        self.widgets = self.find_widgets();
        let Some(w) = self.widgets else { return false };
        ui.services.register_event(id, EVENT_CANCEL);
        self.images = load_images(ui, &IMAGES);
        self.headers = HEADER_IDS.map(|ids| ids_list(ui, ids, true));
        self.set_up_table(ui, &w);
        for text in [w.details, w.motd] {
            window(ui, text, |b| b.set_auto_scrollbar(true));
        }
        let title = RdlNode::Ref(ids_list(ui, 0x6_004e, true));
        set_content(ui, w.title, &[RdlNode::Style(TITLE_STYLE), title]);
        self.show_server(ui, &w);
        for button in [w.new, w.load, w.delete] {
            show(ui, button);
        }
        self.rebuild_table(ui);
        self.update_buttons(ui);

        self.slide_t = -1.0;
        self.leaving = None;
        for button in w.buttons() {
            window(ui, button, |b| b.skip_upload = true);
        }
        for text in Self::texts(&w) {
            hide(ui, text);
        }
        hide(ui, w.scroll);
        self.homes = [w.character_box, w.motd_box, w.details_box]
            .map(|b| ui.node(b).map_or(Vector::ZERO, |n| n.position));
        true
    }

    /// `Destroy`: the event dropped, the table's edges kept.
    fn destroy(&mut self, ui: &mut Ui, id: NodeId) {
        ui.services.unregister_event(id, EVENT_CANCEL);
        if let Some(w) = self.widgets.take() {
            let edges = table(ui, w.table, |t| t.edges());
            if let (Some(edges), Some(layouts)) = (edges, &self.layouts) {
                layouts.borrow_mut().keep_edges(TABLE_NAME, &edges);
            }
        }
        self.images.clear();
        self.master.destroy(ui, id);
    }

    fn on_delete(&mut self, ui: &mut Ui, id: NodeId) {
        self.master.on_delete(ui, id);
    }

    fn update(&mut self, ui: &mut Ui, id: NodeId) {
        ui.base_update(id);
        let Some(w) = self.widgets else { return };
        let dt = ui.frame_time;
        if let Some(to) = self.leaving {
            self.slide_t -= dt * 1.5;
            if self.slide_t > -0.9 {
                self.place(ui, &w, self.slide_t);
            } else {
                self.left(ui, &w, to);
            }
        } else if self.slide_t < 1.0 && !self.load_requested && self.result == 0 {
            self.slide_t += dt.min(0.5) * 1.3;
            if self.slide_t < 0.0 {
                self.place(ui, &w, self.slide_t);
            } else if self.slide_t > 0.0 {
                self.arrive(ui, &w);
            }
            if self.slide_t > -0.5 && self.slide_t < -0.1 {
                ui.services.play_ui_sound_slot(SWISH_SLOT);
            }
        }
        self.load_selected(ui);
    }

    fn draw(&mut self, ui: &mut Ui, id: NodeId, host: &mut dyn DrawHost) {
        self.master.draw(ui, id, host);
    }

    /// `Slot23`: the clicks, and the delete's confirm box, whose yes asks
    /// the client.
    fn broadcast(&mut self, ui: &mut Ui, id: NodeId, msg: u32, a: u32, _b: u32) -> bool {
        match msg {
            MSG_CLICK => self.click(ui, id, a),
            MSG_CONFIRM_ANSWER => {
                if a == 1
                    && let Some(w) = self.widgets
                    && let Some(c) = Self::selected_character(ui, &w)
                {
                    self.request = Some(CharacterRequest::Delete(c.id.clone()));
                }
                true
            }
            _ => false,
        }
    }

    /// `Slot23`: the table's and the scroll bar's messages.
    fn child_message(&mut self, ui: &mut Ui, _id: NodeId, message: &ChildMessage) -> bool {
        let Some(w) = self.widgets else { return false };
        match *message {
            ChildMessage::TableCellPress { from, cell } if from == w.table => {
                self.sort_by(ui, cell)
            }
            ChildMessage::TableSelect { from, .. } if from == w.table => {
                self.select(ui);
                true
            }
            ChildMessage::TableDoubleClick { from, .. } if from == w.table => {
                self.begin_leave(ui, Leave::Load);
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
/// static `G_PageCharacterSelect`.
pub fn make_page(ui: &mut Ui) -> NodeId {
    ui.alloc(Some(Box::new(PageCharacterSelect::new())))
}

/// `EnterMenuState` case 9's page part: the page file loaded and the page
/// created for `server`. False when the file does not load or a widget is
/// missing.
pub fn enter_character_page(ui: &mut Ui, page: NodeId, server: ServerInfo) -> bool {
    let desc = ui
        .services
        .data_file(PAGE_FILE)
        .map(|bytes| PageDesc::load(&bytes));
    let Some(desc) = desc.filter(|d| d.ok) else {
        return false;
    };
    if let Some(p) = ui.widget_mut::<PageCharacterSelect>(page) {
        p.master = MasterWin::new(&desc);
        p.server = server;
    }
    ui.with_widget(page, false, |w, ui| {
        w.create(ui, page, None, &mut Payload::None)
    })
}
