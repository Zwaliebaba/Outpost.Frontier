//! The NeuroNet chat panel (`chat_control.cpp`, the factory class
//! "ChatControl"): the channels and the players on the left, every message
//! on the right. A click on a channel or a player makes it whom the input
//! line writes to; a click on a column's heading sorts the players by it.
//!
//! The bar opens it as panel 0x68 and keeps it, hidden, once closed.

use std::cell::Cell;
use std::rc::Rc;

use neuron_client::text::layout::list::lex_compare;
use neuron_client::text::rdl::{Justify, RdlNode, RenderDisplayList, RichImage, load_ids};
use neuron_client::ui::children::{ButtonInit, create_button_control, create_rich_text_win};
use neuron_client::ui::control::{WinControl, base};
use neuron_client::ui::controls::fast_table::{FastTableCell, UiFastTable, UiScrollTable};
use neuron_client::ui::controls::msg_win::MsgWin;
use neuron_client::ui::controls::rich_text_win::RichTextWin;
use neuron_client::ui::factory::Factory;
use neuron_client::ui::message::MouseButton;
use neuron_client::ui::page::EntryPayload;
use neuron_client::ui::pulse::HUD_CHROME_RGBA;
use neuron_client::ui::tree::{
    ACTIVE, ChildMessage, DrawHost, NodeId, Payload, Property, Ui, VISIBLE, Widget,
};
use neuron_core::math::{Matrix, Vector};
use neuron_core::msvcrt::qsort;

use super::state::{
    ChatHandle, GROUP, LOCAL, NONE, PlayerInfo, SYSTEM, UNIVERSE, append_ids_text, is_channel,
};
use super::{text_input, window};
use crate::intro::page_util::load_images;

/// The factory class, the window's name and the bar's panel id.
pub const CLASS: &str = "ChatControl";
pub const PANEL_ID: i32 = 0x68;

const BACKGROUND_MESH: &[u8] = b"Interface\\NeuroNet\\Chat\\CHAT_background.cmp";
const CLOSE_MESH: &[u8] = b"Interface\\NeuroNet\\Inventory\\X.3db";

/// The titles' style.
const TITLE_STYLE: u16 = 0xFAA9;
/// The columns' headings: the name, the group, the rank, the system.
const HEADERS: [u32; 4] = [0x6002E, 0x6002D, 0x6002F, 0x60030];
/// `kChatPrivateColumnEdges`.
const COLUMN_EDGES: [f32; 4] = [0.0, 0.086_143, 0.163_329, 0.234];
/// The rows of the two lists.
const CHANNEL_ROWS: i32 = 2;
const PLAYER_ROWS: i32 = 11;

/// The images, in the order `Create` loads them.
const IMAGES: [&[u8]; 5] = [
    b"interface\\intro\\images\\uppip.bmp",
    b"interface\\intro\\images\\DownPip.bmp",
    b"interface\\intro\\images\\GroupColor.bmp",
    b"interface\\intro\\images\\SystemColor.bmp",
    b"interface\\intro\\images\\InactiveColor.bmp",
];
const UP_PIP: usize = 0;
const DOWN_PIP: usize = 1;
const GROUP_COLOR: usize = 2;
const SYSTEM_COLOR: usize = 3;
const INACTIVE_COLOR: usize = 4;

/// `Flags &= 0xFC`.
const HIDE: u8 = !(ACTIVE | VISIBLE);

/// One line of a list (`FChatControlEntry`).
#[derive(Clone)]
struct Entry {
    id: u32,
    name: Rc<RenderDisplayList>,
    info: PlayerInfo,
    system: Rc<RenderDisplayList>,
}

/// Where a list's scroll bar went since its rows were last filled: the
/// first item and the visible rows (`FUiScrollTableCallback`).
type Scrolled = Rc<Cell<Option<(i32, u32)>>>;

/// The panel's windows.
#[derive(Clone, Copy, Debug, Default)]
struct Children {
    history: Option<NodeId>,
    close: Option<NodeId>,
    channels: Option<NodeId>,
    players: Option<NodeId>,
    players_title: Option<NodeId>,
}

/// `ChatControl`.
#[derive(Default)]
pub struct ChatControl {
    pub control: WinControl,
    chat: Option<ChatHandle>,
    children: Children,
    /// `+0x330`: the table's generation last shown.
    table_generation: i32,
    /// The titles of the channels, the messages and the players, and "None".
    titles: [Rc<RenderDisplayList>; 3],
    none: Rc<RenderDisplayList>,
    headers: [Rc<RenderDisplayList>; 4],
    images: Vec<Rc<RichImage>>,
    /// `+0x3a8`: the column the players are sorted by, less one here so
    /// that the reference's start (1, the group) is the default.
    sort_column: SortColumn,
    /// `+0x3ac`.
    ascending: [bool; 4],
    channels_scrolled: Scrolled,
    players_scrolled: Scrolled,
}

/// `+0x3a8`, 1 from the constructor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SortColumn(usize);

impl Default for SortColumn {
    fn default() -> Self {
        Self(1)
    }
}

fn units(text: &str) -> RdlNode {
    RdlNode::Text(text.encode_utf16().collect())
}

fn v(x: f32, y: f32) -> Vector {
    Vector::new(x, y, 0.0)
}

/// `f` on one of the lists.
fn table<R>(ui: &mut Ui, id: Option<NodeId>, f: impl FnOnce(&mut UiFastTable) -> R) -> Option<R> {
    ui.widget_mut::<UiScrollTable>(id?).map(|t| f(&mut t.table))
}

/// The cell emptied and given `nodes`.
fn fill(cell: Option<&mut FastTableCell>, nodes: Vec<RdlNode>) {
    if let Some(cell) = cell {
        cell.source.nodes = nodes;
    }
}

/// A row's three switches (`bHoverable`, `bSelectable`, `bRowLine`).
fn set_row(t: &mut UiFastTable, row: u32, live: bool, line: bool) {
    if let Some(r) = t.row_mut(row) {
        r.hoverable = live;
        r.selectable = live;
        r.row_line = line;
    }
}

/// Selects a row as the list's own `SelectRow` does (the parent hears it
/// after, and finds the target unchanged).
fn select_row(ui: &mut Ui, id: Option<NodeId>, row: u32) {
    let Some(id) = id else { return };
    ui.with_widget(id, (), |w, ui| {
        if let Some(t) = w.as_any_mut().downcast_mut::<UiScrollTable>() {
            t.select_row(ui, id, row);
        }
    });
}

/// The comparators by column, ascending.
fn compare(column: usize, a: &Entry, b: &Entry) -> i32 {
    let difference = |a: u32, b: u32| a.wrapping_sub(b).cast_signed();
    match column {
        0 => lex_compare(&a.name, &b.name, false),
        1 => difference(a.info.group, b.info.group),
        2 => difference(a.info.rank, b.info.rank),
        _ => lex_compare(&a.system, &b.system, false),
    }
}

impl Children {
    /// `Create`'s windows, in its order.
    #[allow(clippy::too_many_lines)]
    fn create(
        ui: &mut Ui,
        id: NodeId,
        titles: &[Rc<RenderDisplayList>; 3],
        scrolled: [&Scrolled; 2],
    ) -> Self {
        let mut made = Self {
            history: Self::history(ui, id),
            ..Self::default()
        };
        made.close = create_button_control(
            ui,
            id,
            b"BtnCCClose",
            Some(CLOSE_MESH),
            &ButtonInit {
                sound: Some(b"ui_select_item"),
                position: v(0.44, 0.23),
                half_extents: v(0.02, 0.02),
                tooltip: 0x409,
                ..ButtonInit::default()
            },
        );
        let players_y = (f64::from(0.215f32) - 0.075 - f64::from(0.03f32)) as f32;
        made.channels = Self::list(
            ui,
            id,
            b"BroadcastList",
            (0.35, 0.05),
            (CHANNEL_ROWS, 1),
            v(-0.45, 0.215),
            scrolled[0],
        );
        table(ui, made.channels, |t| {
            t.set_layout_flag(true);
            t.set_borders(false, false, false, true);
            t.set_row_highlights(false);
        });
        if let Some(list) = made.channels {
            table(ui, made.channels, |t| t.set_tip_mode(list, 2));
        }
        made.players = Self::list(
            ui,
            id,
            b"PrivateList",
            (0.35, 0.235),
            (PLAYER_ROWS, 4),
            v(-0.45, players_y),
            scrolled[1],
        );
        table(ui, made.players, |t| {
            t.set_layout_flag(true);
            t.set_draw_column_lines(false);
            t.set_borders(false, false, false, true);
            t.set_row_highlights(false);
            t.set_cell_margins(2, 0);
            t.base.hover.ids_alt = 0x1B74;
            let mut edges = t.edges();
            for (edge, at) in edges.cols.iter_mut().zip(COLUMN_EDGES) {
                *edge = at;
            }
            t.set_edges(&edges);
        });
        let above = |y: f32| 0.03f32 + y;
        let mut title = |name: &[u8], x: f32, y: f32, text: &Rc<RenderDisplayList>| {
            let window = create_rich_text_win(ui, id, name, 0.35, 0.03, v(x, above(y)), false)?;
            if let Some(w) = ui.widget_mut::<RichTextWin>(window) {
                w.append_node(&RdlNode::Ref(Rc::clone(text)));
            }
            Some(window)
        };
        title(b"BroadcastTitle", -0.45, 0.215, &titles[0]);
        title(b"HistoryTitle", -0.05, 0.215, &titles[1]);
        made.players_title = title(b"PrivateTitle", -0.45, players_y, &titles[2]);
        made
    }

    /// Every message, on the right.
    fn history(ui: &mut Ui, id: NodeId) -> Option<NodeId> {
        let history = ui.create_by_class(
            Some(b"HistoryDisplay"),
            window::CLASS,
            Some(id),
            &mut Payload::None,
        )?;
        ui.with_widget(history, (), |w, ui| {
            let Some(w) = w.as_any_mut().downcast_mut::<MsgWin>() else {
                return;
            };
            let b = &mut w.win.base;
            b.set_attach_offset(ui, history, v(-0.05, 0.215));
            b.set_norm_size_in(ui, history, 0.46, 0.335);
            b.set_auto_scrollbar(true);
            b.frame_color = HUD_CHROME_RGBA;
            b.draw_frame = false;
            b.keep_scrolled_to_end = true;
            b.hover.ids_alt = 0x1B7C;
            b.tooltip_enabled = true;
        });
        Some(history)
    }

    /// What `BroadcastList` and `PrivateList` share.
    fn list(
        ui: &mut Ui,
        id: NodeId,
        name: &[u8],
        size: (f32, f32),
        (rows, columns): (i32, i32),
        offset: Vector,
        scrolled: &Scrolled,
    ) -> Option<NodeId> {
        let list = ui.create_by_class(
            Some(name),
            b"UIScrollTable",
            Some(id),
            &mut Payload::Page(&EntryPayload::Table {
                right: size.0,
                bottom: size.1,
                int5: rows,
                int6: columns,
            }),
        )?;
        let scrolled = Rc::clone(scrolled);
        ui.with_widget(list, (), |w, ui| {
            let Some(t) = w.as_any_mut().downcast_mut::<UiScrollTable>() else {
                return;
            };
            t.table.base.set_attach_offset(ui, list, offset);
            t.table.set_frame_color(HUD_CHROME_RGBA);
            t.table.set_resizable(false, false);
            t.table.base.tooltip_enabled = true;
            let gap = t.table.base.scroll_bar_gap * 4.0;
            t.set_scroll_bar_gap(ui, list, gap);
            t.set_callback(
                ui,
                Some(Box::new(move |first, visible| {
                    scrolled.set(Some((first, visible)));
                })),
            );
        });
        Some(list)
    }
}

impl ChatControl {
    fn image(&self, index: usize) -> RdlNode {
        RdlNode::Image(self.images.get(index).cloned())
    }

    /// `ChatControlRefreshAll`: the lists' lengths, then their rows.
    fn refresh_all(&mut self, ui: &mut Ui) {
        let Some(chat) = self.chat.clone() else {
            return;
        };
        let (channels, players) = {
            let chat = chat.borrow();
            let count = |channel: bool| {
                chat.table
                    .walk()
                    .filter(|&(id, _)| id != NONE && is_channel(id) == channel)
                    .count() as u32
            };
            (count(true), count(false))
        };
        for (list, items, fixed) in [
            (self.children.players, players.wrapping_mul(2), 1),
            (self.children.channels, channels, 0),
        ] {
            let Some(list) = list else { continue };
            ui.with_widget(list, (), |w, ui| {
                if let Some(t) = w.as_any_mut().downcast_mut::<UiScrollTable>() {
                    t.set_item_count(ui, items, fixed);
                }
            });
        }
        let at = |ui: &Ui, list: Option<NodeId>| {
            list.and_then(|l| ui.widget::<UiScrollTable>(l))
                .map_or((0, 0), |t| {
                    (t.first_item(ui), t.table.row_edges.len() as u32)
                })
        };
        self.players_scrolled.set(None);
        self.channels_scrolled.set(None);
        let (first, rows) = at(ui, self.children.players);
        self.fill_players(ui, &chat, first, rows);
        let (first, rows) = at(ui, self.children.channels);
        self.fill_channels(ui, &chat, first, rows);
    }

    /// The rows a scroll bar moved, filled again (the lists' callbacks).
    fn follow_scroll(&mut self, ui: &mut Ui) {
        let Some(chat) = self.chat.clone() else {
            return;
        };
        if let Some((first, rows)) = self.channels_scrolled.take() {
            self.fill_channels(ui, &chat, first, rows);
        }
        if let Some((first, rows)) = self.players_scrolled.take() {
            self.fill_players(ui, &chat, first, rows);
        }
    }

    /// `FillBroadcast`: a row per channel, the group's dead without a
    /// group, the target's selected; the rows left over emptied.
    fn fill_channels(&self, ui: &mut Ui, chat: &ChatHandle, first: i32, rows: u32) {
        let list = self.children.channels;
        let (target, in_group, channels) = {
            let chat = chat.borrow();
            let channels: Vec<(u32, Rc<RenderDisplayList>)> = chat
                .table
                .walk()
                .filter(|&(id, _)| is_channel(id))
                .map(|(id, name)| (id, Rc::clone(name)))
                .collect();
            (chat.target, !chat.group.is_empty(), channels)
        };
        table(ui, list, UiFastTable::clear_selection);
        let first = usize::try_from(first).unwrap_or(0);
        let mut shown = channels.into_iter().skip(first);
        for row in 0..rows {
            let Some((id, name)) = shown.next() else {
                table(ui, list, |t| {
                    t.clear_cell(row, 0);
                    set_row(t, row, false, false);
                });
                continue;
            };
            let live = id != GROUP || in_group;
            let nodes = self.channel_text(id, id == target, live, &name);
            let tip = match id {
                SYSTEM => 0x1B76,
                LOCAL => 0x1B77,
                GROUP => 0x1B78,
                _ => 0,
            };
            table(ui, list, |t| {
                fill(t.cell_mut(row, 0), nodes);
                if let Some(record) = t.row_tip_mut(row) {
                    record.ids_alt = tip;
                }
                set_row(t, row, live, true);
                if let Some(r) = t.row_mut(row) {
                    r.payload = Some(Rc::new(id));
                }
            });
            if id == target {
                select_row(ui, list, row);
            }
            table(ui, list, |t| t.invalidate_cell(row, 0));
        }
    }

    /// A channel's cell: its colour's square and its name.
    fn channel_text(
        &self,
        id: u32,
        target: bool,
        live: bool,
        name: &RenderDisplayList,
    ) -> Vec<RdlNode> {
        let mut nodes = vec![RdlNode::Justify(Justify::Left)];
        if target {
            nodes.push(RdlNode::Style(0x3343));
        } else {
            nodes.push(RdlNode::Style(0x8283));
            nodes.push(RdlNode::Style(match id {
                SYSTEM | GROUP => 0xD801,
                LOCAL => 0x1D9D,
                UNIVERSE => 0xD681,
                _ => 0x8283,
            }));
        }
        if !live {
            nodes.push(RdlNode::Style(0xBB80));
        }
        nodes.push(units("  "));
        match (live, id) {
            (false, _) => nodes.push(self.image(INACTIVE_COLOR)),
            (true, SYSTEM) => nodes.push(self.image(SYSTEM_COLOR)),
            (true, GROUP) => nodes.push(self.image(GROUP_COLOR)),
            _ => {}
        }
        nodes.push(units("  "));
        nodes.extend(name.nodes.iter().cloned());
        nodes
    }

    /// The players: the client's own first, then its group's, then the
    /// others, the last two sorted by the chosen column; with how many of
    /// them are the client's own.
    ///
    /// The reference leaves room for the whole group before the others and
    /// sorts and shows from where the found members end, so a member the
    /// table lacks leaves a gap it reads as a player without a name. Here
    /// the others follow the members that are there.
    fn players(&self, ui: &Ui, chat: &ChatHandle) -> (u32, Vec<Entry>) {
        let mut chat = chat.borrow_mut();
        let own = chat.own();
        let found: Vec<(u32, Rc<RenderDisplayList>, PlayerInfo)> = chat
            .table
            .walk()
            .filter(|&(id, _)| !is_channel(id) && id != NONE)
            .map(|(id, name)| (id, Rc::clone(name), chat.table.info(id)))
            .collect();
        let entries = found.into_iter().map(|(id, name, info)| {
            let system = chat.system_name(ui.catalogs.as_deref(), info.system);
            (
                chat.group.contains(&id),
                Entry {
                    id,
                    name,
                    info,
                    system,
                },
            )
        });
        let (mut first, mut group, mut others) = (Vec::new(), Vec::new(), Vec::new());
        for (member, entry) in entries {
            if entry.id == own {
                first.push(entry);
            } else if member {
                group.push(entry);
            } else {
                others.push(entry);
            }
        }
        let column = self.sort_column.0;
        let up = self.ascending[column];
        for block in [&mut group, &mut others] {
            qsort(block, |a, b| {
                let order = compare(column, a, b);
                if up { order } else { order.wrapping_neg() }
            });
        }
        first.append(&mut group);
        first.append(&mut others);
        (own, first)
    }

    /// `FillPrivate`: the headings, two rows a player from the item
    /// `first`, the rows left over emptied, and the players counted in the
    /// title.
    fn fill_players(&self, ui: &mut Ui, chat: &ChatHandle, first: i32, rows: u32) {
        let list = self.children.players;
        let (own, players) = self.players(ui, chat);
        let target = chat.borrow().target;
        let sorted = self.sort_column.0;
        let headings: Vec<Vec<RdlNode>> = (0..4)
            .map(|column| {
                let here = column == sorted;
                let mut nodes = vec![
                    RdlNode::Justify(Justify::Center),
                    RdlNode::Style(if here { 0xDA80 } else { 0x3DF7 }),
                    RdlNode::Ref(Rc::clone(&self.headers[column])),
                ];
                if here {
                    let up = self.ascending[column];
                    nodes.push(self.image(if up { DOWN_PIP } else { UP_PIP }));
                }
                nodes
            })
            .collect();
        table(ui, list, |t| {
            for (column, nodes) in (0..).zip(headings) {
                fill(t.cell_mut(0, column), nodes);
            }
            if let Some(r) = t.row_mut(0) {
                r.hoverable = false;
                r.selectable = false;
            }
            t.clear_selection();
        });
        let all_rows = table(ui, list, |t| t.row_edges.len() as u32).unwrap_or(0);
        let mut row = 1;
        for entry in players
            .iter()
            .skip(usize::try_from(first).unwrap_or(0) >> 1)
        {
            if row >= all_rows {
                break;
            }
            self.fill_player(ui, row, entry, target, entry.id != own);
            row += 2;
        }
        let mut line = true;
        table(ui, list, |t| {
            for row in row..rows {
                for column in 0..4 {
                    t.clear_cell(row, column);
                }
                set_row(t, row, false, line);
                line = false;
            }
        });
        if let Some(w) = self
            .children
            .players_title
            .and_then(|w| ui.widget_mut::<RichTextWin>(w))
        {
            w.clear_content();
            w.append_node(&RdlNode::Ref(Rc::clone(&self.titles[2])));
            w.append_node(&units(&format!(" ({})", players.len())));
        }
    }

    /// `RenderPrivateRow`: the name over the row, and below it the group
    /// ("None" without one), the rank and the system.
    fn fill_player(&self, ui: &mut Ui, row: u32, entry: &Entry, target: u32, live: bool) {
        let list = self.children.players;
        let chosen = entry.id == target;
        let mut name = vec![
            RdlNode::Justify(Justify::Left),
            RdlNode::Style(if chosen { 0x3343 } else { 0x69F5 }),
        ];
        if !live {
            name.push(RdlNode::Style(0xBB80));
        }
        name.extend(entry.name.nodes.iter().cloned());
        let payload: Rc<dyn std::any::Any> = Rc::new(entry.id);
        table(ui, list, |t| {
            fill(t.cell_mut(row, 0), name);
            t.set_cell_span_to_end(row, 0, true);
            t.invalidate_cell(row, 0);
            for column in 1..4 {
                fill(t.cell_mut(row, column), Vec::new());
            }
            set_row(t, row, live, true);
            if let Some(r) = t.row_mut(row) {
                r.group_id = row;
                r.payload = Some(Rc::clone(&payload));
            }
        });
        if chosen {
            select_row(ui, list, row);
        }
        let details = [
            if entry.info.group == 0 {
                RdlNode::Ref(Rc::clone(&self.none))
            } else {
                units(&entry.info.group.to_string())
            },
            units(&entry.info.rank.to_string()),
            RdlNode::Ref(Rc::clone(&entry.system)),
        ];
        table(ui, list, |t| {
            let detail = row + 1;
            if t.row_mut(detail).is_none() {
                return;
            }
            for (column, text) in (1..).zip(details) {
                fill(
                    t.cell_mut(detail, column),
                    vec![
                        RdlNode::Justify(Justify::Center),
                        RdlNode::Style(if chosen { 0x3DBC } else { 0x5203 }),
                        text,
                    ],
                );
                t.set_cell_span_to_end(detail, column, false);
                t.invalidate_cell(detail, column);
            }
            set_row(t, detail, live, false);
            if let Some(r) = t.row_mut(detail) {
                r.group_id = row;
                r.payload = Some(payload);
            }
        });
    }

    /// `Slot23(0xEF01)`: at the bar's button, the lists filled, shown, the
    /// history at its end, the message window hidden.
    fn opened(&mut self, ui: &mut Ui, id: NodeId) {
        if let Some(position) = ui.parent(id).and_then(|p| ui.node(p)).map(|n| n.position) {
            self.set_position(ui, id, position);
        }
        self.refresh_all(ui);
        if let Some(n) = ui.node_mut(id) {
            n.flags |= ACTIVE | VISIBLE;
        }
        if let Some(history) = self.children.history {
            ui.with_widget(history, (), |w, ui| {
                if let Some(w) = w.as_any_mut().downcast_mut::<MsgWin>() {
                    w.show_end(ui, history);
                }
            });
        }
        window::set_shown(ui, false);
    }

    /// `Slot23(0xEF02)`: taken from the bar and hidden, the message window
    /// back when it is wanted.
    fn closed(&mut self, ui: &mut Ui, id: NodeId) {
        if ui.parent(id).is_some() {
            ui.lend(id, self, |ui| ui.reparent(id, None));
        }
        if let Some(n) = ui.node_mut(id) {
            n.flags &= HIDE;
        }
        let wanted = self.chat.as_ref().is_some_and(|c| c.borrow().window_wanted);
        window::set_shown(ui, wanted);
    }

    /// `Slot23(0x300D)`: the chosen row's address (the system's channel
    /// without one) becomes the chat's target; a new one goes to the input
    /// line and fills the lists again.
    fn chosen(&mut self, ui: &mut Ui, list: NodeId) {
        let Some(chat) = self.chat.clone() else {
            return;
        };
        let target = table(ui, Some(list), |t| {
            let row = t.selected_row()?;
            let payload = t.row_mut(row)?.payload.clone()?;
            payload.downcast_ref::<u32>().copied()
        })
        .flatten()
        .unwrap_or(SYSTEM);
        if target != chat.borrow().target {
            chat.borrow_mut().target = target;
            text_input::follow_target(ui, target);
            self.refresh_all(ui);
        }
    }

    /// `Slot23(0xF001)` of the players: a press on a heading sorts by its
    /// column, one on the sorted column's turns the order round.
    fn sort_by(&mut self, ui: &mut Ui, cell: u32) {
        let column = (cell & 0xFFFF) as usize;
        if cell >> 16 != 0 || column >= self.ascending.len() {
            return;
        }
        if column == self.sort_column.0 {
            self.ascending[column] = !self.ascending[column];
        } else {
            self.sort_column = SortColumn(column);
        }
        self.refresh_all(ui);
    }
}

impl Widget for ChatControl {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
    fn win_control(&self) -> Option<&WinControl> {
        Some(&self.control)
    }
    fn win_control_mut(&mut self) -> Option<&mut WinControl> {
        Some(&mut self.control)
    }
    /// `Create`: `Win3D::Create`, the offset, the mesh, the texts, the
    /// windows and the images. The lists are filled when [`make`] binds the
    /// window to the chat.
    fn create(
        &mut self,
        ui: &mut Ui,
        id: NodeId,
        parent: Option<NodeId>,
        _payload: &mut Payload<'_>,
    ) -> bool {
        if !ui.base_create(id, parent) {
            return false;
        }
        self.control.offset = Vector::new(0.0, 0.056, 0.0);
        base::set_mesh(ui, id, &mut self.control, BACKGROUND_MESH, b"");
        self.control.field_2d2 = true;
        self.titles = [
            (0x6002C, "DEBUG - Broadcast Channels"),
            (0x60032, "DEBUG - Chat History"),
            (0x60033, "DEBUG - Private Channels"),
        ]
        .map(|(ids, debug)| {
            let mut list = RenderDisplayList::new();
            list.push(RdlNode::Style(TITLE_STYLE));
            append_ids_text(ui.catalogs.as_deref(), &mut list, ids, debug);
            Rc::new(list)
        });
        let mut none = RenderDisplayList::new();
        append_ids_text(ui.catalogs.as_deref(), &mut none, 0x60054, "DEBUG - None");
        self.none = Rc::new(none);
        self.headers = HEADERS.map(|ids| {
            let mut list = RenderDisplayList::new();
            if let Some(c) = ui.catalogs.as_deref()
                && load_ids(&mut list, c, ids)
            {
                list.remove_last_paragraph();
            }
            Rc::new(list)
        });
        self.images = load_images(ui, &IMAGES);
        let titles = self.titles.clone();
        let (channels, players) = (
            Rc::clone(&self.channels_scrolled),
            Rc::clone(&self.players_scrolled),
        );
        let mut made = Children::default();
        ui.lend(id, self, |ui| {
            made = Children::create(ui, id, &titles, [&channels, &players]);
        });
        self.children = made;
        let _ = self.control.half_extents_from_mesh();
        true
    }
    fn hit_test(&mut self, ui: &mut Ui, id: NodeId, ray: Vector) -> bool {
        base::hit_test(ui, id, &self.control, ray)
    }
    fn set_position(&mut self, ui: &mut Ui, id: NodeId, position: Vector) {
        base::set_position(ui, id, &mut self.control, position);
    }
    fn set_orientation(&mut self, ui: &mut Ui, id: NodeId, orientation: Matrix) {
        base::set_orientation(ui, id, &mut self.control, orientation);
    }
    fn destroy(&mut self, ui: &mut Ui, id: NodeId) {
        base::destroy(ui, id, &mut self.control);
    }
    fn on_delete(&mut self, ui: &mut Ui, id: NodeId) {
        base::on_delete(ui, id, &mut self.control);
    }
    /// `Update`: the lists filled again when the table changed.
    fn update(&mut self, ui: &mut Ui, id: NodeId) {
        let generation = self.chat.as_ref().map(|c| c.borrow().table.generation);
        if let Some(generation) = generation
            && generation != self.table_generation
        {
            self.refresh_all(ui);
            self.table_generation = generation;
        }
        ui.base_update(id);
    }
    fn draw(&mut self, ui: &mut Ui, id: NodeId, host: &mut dyn DrawHost) {
        self.follow_scroll(ui);
        base::draw(ui, id, &self.control, host);
    }
    fn mouse_event(&mut self, ui: &mut Ui, id: NodeId, event: MouseButton) -> bool {
        base::mouse_event(ui, id, self, event)
    }
    fn broadcast(&mut self, ui: &mut Ui, id: NodeId, msg: u32, _a: u32, _b: u32) -> bool {
        match msg {
            0xEF01 => self.opened(ui, id),
            0xEF02 => self.closed(ui, id),
            _ => return base::broadcast(ui, id, self, msg),
        }
        true
    }
    fn child_message(&mut self, ui: &mut Ui, _id: NodeId, message: &ChildMessage) -> bool {
        let Children {
            channels, players, ..
        } = self.children;
        let ours = |from: NodeId| Some(from) == channels || Some(from) == players;
        match *message {
            ChildMessage::TableSelect { from, .. } if ours(from) => self.chosen(ui, from),
            ChildMessage::TableCellPress { from, cell } if ours(from) => {
                if Some(from) == players {
                    self.sort_by(ui, cell);
                }
            }
            ChildMessage::TableDoubleClick { from, .. } if ours(from) => {}
            _ => return false,
        }
        true
    }
    /// `SetProperty`: the close button closes the bar's panel.
    fn property(&mut self, ui: &mut Ui, id: NodeId, property: Property<'_>) -> isize {
        if let Property::FromChild {
            msg: 0x26, from, ..
        } = property
            && Some(from) == self.children.close
        {
            ui.lend(id, self, crate::neuronet::main_button::on_modal_open);
            return 1;
        }
        base::property(ui, id, self, property)
    }
}

/// `WINFACTORY<ChatControl>`.
pub fn register(factory: &mut Factory) {
    factory.register(CLASS, || Box::new(ChatControl::default()));
}

/// The panel under the bar's chat button, bound to the chat (the end of
/// `Create`: the table, the history's messages, the lists filled).
pub fn make(ui: &mut Ui, button: NodeId, chat: &ChatHandle) -> Option<NodeId> {
    let id = ui.create_by_class(
        Some(CLASS.as_bytes()),
        CLASS.as_bytes(),
        Some(button),
        &mut Payload::None,
    )?;
    ui.with_widget(id, (), |w, ui| {
        let Some(w) = w.as_any_mut().downcast_mut::<ChatControl>() else {
            return;
        };
        w.chat = Some(Rc::clone(chat));
        if let Some(history) = w.children.history.and_then(|h| ui.widget_mut::<MsgWin>(h)) {
            history.bind(Box::new(window::Feed {
                chat: Rc::clone(chat),
                all: true,
            }));
        }
        w.refresh_all(ui);
    });
    Some(id)
}
