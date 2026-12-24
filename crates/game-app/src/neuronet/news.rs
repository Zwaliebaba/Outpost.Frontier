//! The news vendor of a base (`nn_news.cpp`, the factory class "NN_News"):
//! five rows of the base's news (the location controller's news bucket,
//! copied and sorted once), a scroll bar, the selected item's headline and
//! story, its icon, a video window and a ticker scrolling the flagged
//! headlines and the base's commodity prices.
//!
//! The bar room's news hotspot makes it (`NewsVendorButton::Activate`:
//! `WinFactoryCreate("NN_News", "NN_News", 0, 0)`, no parent and no
//! placement): [`open`].
//!
//! The port so far: the construction and `Create` (every control, the
//! sorted news, the ticker, the rows and the selected item), `Update`'s
//! ticker scroll, `Draw`'s state (the row layers, the box column),
//! `SetProperty`'s hover, scroll, move, row click and closes, `OnEvent`'s
//! close and the cancel stack's push and removal, over a [`NewsInput`] its
//! owner gives (the base's news from the location controller's mirror,
//! the base's commodities from its client market), and the open sound,
//! started by `Create` and stopped by the destructor; the video screen's
//! material group and the selected logo's swap into it
//! ([`crate::swapped_material`]).

use std::cmp::Ordering;

use game_sim::data::goods::{GoodCategory, GoodList};
use game_sim::protocol::base_props::NewsBroadcastProperties;
use game_sim::protocol::fmtstr::{FmtStr, FmtValue};
use neuron_client::text::rdl::{RdlNode, RenderDisplayList, append_text_maybe_markup};
use neuron_client::ui::children::{
    ButtonInit, StaticInit, TextInit, WireButtonInit, create_button_control, create_rich_text_win,
    create_static_control, create_text_control, create_ui_scroll, create_wire_button_control,
};
use neuron_client::ui::control::{WinControl, base};
use neuron_client::ui::controls::rich_text_win::RichTextWin;
use neuron_client::ui::controls::text_control::TextControlWidget;
use neuron_client::ui::controls::wire::join_column;
use neuron_client::ui::factory::Factory;
use neuron_client::ui::message::MouseButton;
use neuron_client::ui::tree::{DrawHost, NodeId, Payload, Property, Ui, VISIBLE, Widget};
use neuron_client::ui::widescreen::equivalent_surface_width;
use neuron_core::math::{Matrix, Vector};

use super::arrival_text::{char_upper, ids_text};
use super::repair::format_grouped_number_in;
use crate::base::market::{self as client_market, ClientMarket};
use crate::swapped_material::SwappedMaterial;

/// The factory class and the window's name.
pub const CLASS: &[u8] = b"NN_News";
const CLASS_NAME: &str = "NN_News";

/// The rows.
pub const ROWS: usize = 5;

const BACKGROUND_MESH: &[u8] = b"Interface\\NeuroNet\\NewsVendor\\NEWS_background.cmp";
const HEADLINE_FRAME_MESH: &[u8] = b"Interface\\NeuroNet\\NewsVendor\\NEWS_headlineframe.3db";
const STORY_FRAME_MESH: &[u8] = b"Interface\\NeuroNet\\NewsVendor\\NEWS_textframe.3db";
const VIDEO_FRAME_MESH: &[u8] = b"Interface\\NeuroNet\\NewsVendor\\NEWS_videowindow.3db";
/// The video screen (the mission vendor's mesh).
pub(crate) const VIDEO_SCREEN_MESH: &[u8] =
    b"Interface\\NeuroNet\\MissionVendor\\MV_videoscreen.3db";
/// The video screen's material (`kVideoMaterialName`).
pub(crate) const VIDEO_MATERIAL: &[u8] = b"MV_vidmaterial";
/// The news logos' textures (`kVideoTextureLibrary`).
const NEWS_VIDEO_TEXTURES: &[u8] = b"Interface\\NeuroNet\\NewsVendor\\NewsVendor.txm";
const NEWS_VENDOR_CPP: &str = "Client\\nn\\NN_NewsVendor.cpp";

/// `MiscUtilLoadMaterialLibrary(path)` through the interface's mesh
/// loader; -1 without one.
pub(crate) fn load_material_group(ui: &mut Ui, path: &[u8]) -> i32 {
    ui.mesh_loader
        .as_deref_mut()
        .map_or(-1, |l| l.load_material_group(path))
}

/// `IMaterialLibrary::DeleteGroup(group)` through the mesh loader.
pub(crate) fn delete_material_group(ui: &mut Ui, group: i32) {
    if let Some(loader) = crate::swapped_material::mesh_loader(ui) {
        loader.delete_material_group(group);
    }
}

/// The report of a video screen without its material: "in News Vendor"
/// (the news, no line end) or "in vendor\n" (the mission vendor).
pub(crate) fn no_video_material(file: &str, line: u32, place: &str) {
    neuron_core::diag::dump(
        neuron_core::diag::DumpFlags::ERROR,
        &format!(
            "{file}({line}) : *** ERROR: Cannot find material {} in {place}",
            String::from_utf8_lossy(VIDEO_MATERIAL)
        ),
    );
}

pub(crate) const CLOSE_MESH: &[u8] = b"Interface\\NeuroNet\\Inventory\\x.3db";
pub(crate) const HEADLINE_ICON_MESH: &[u8] =
    b"Interface\\NeuroNet\\NewsVendor\\NEWS_headlineicon.3db";
pub(crate) const SELECT_SOUND: &[u8] = b"ui_select_item";
/// The ticker's text style and the font whose widths it scrolls by
/// (`G_NewsTickerStyle`).
const TICKER_STYLE: &[u8] = b"NewsTicker";
const OPEN_SOUND: &[u8] = b"news_vendor_open";

/// The seven icon meshes of the news categories (`IconPaths`).
const ICON_MESHES: [&[u8]; 7] = [
    HEADLINE_ICON_MESH,
    b"Interface\\NeuroNet\\NewsVendor\\NEWS_missioncriticalnews.3db",
    b"Interface\\NeuroNet\\NewsVendor\\NEWS_worldnews.3db",
    b"Interface\\NeuroNet\\NewsVendor\\NEWS_missionlead.3db",
    b"Interface\\NeuroNet\\NewsVendor\\NEWS_system.3db",
    b"Interface\\NeuroNet\\NewsVendor\\NEWS_faction.3db",
    b"Interface\\NeuroNet\\NewsVendor\\NEWS_universe.3db",
];
/// Their tooltips (`IconIds`).
const ICON_IDS: [i32; 7] = [0x4ae, 0x4af, 0x4b0, 0x4b1, 0x67c, 0x67d, 0x67e];
/// The tooltip of an unknown category.
const DEFAULT_ICON_IDS: i32 = 0x42b;
/// The story's style.
pub(crate) const STORY_STYLE: u16 = 0x9ca4;
/// The ticker's length: the text is built until it has at least this many
/// characters, and kept under `TICKER_CAPACITY`.
const TICKER_MIN: usize = 0x80;
const TICKER_CAPACITY: usize = 0x400;
/// The most characters the ticker shows (`TickerView`).
const TICKER_VIEW: usize = 0x100;
/// `L" --- "`.
const SEPARATOR: &str = " --- ";

/// A commodity of the base's market as the ticker reads it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TickerGood {
    /// The market entry's transaction type (`Info.Type`).
    pub transaction: i32,
    /// `floor(ClientMarketGetPrice)`.
    pub price: i32,
    /// The good's `ids_name` (`GoodInfo +0x88`).
    pub name_ids: i32,
}

/// The base's commodities in the order the ticker walks them
/// (`ClientMarketCollectCategory(market, &goods, 0)`): each with its
/// transaction type, its price and its name; a good the goods list does
/// not have is left out (the reference reads through null).
#[must_use]
pub fn ticker_goods(goods: &GoodList, market: &ClientMarket) -> Vec<TickerGood> {
    client_market::collect_category(market, goods, GoodCategory::Commodity)
        .into_iter()
        .filter_map(|id| {
            let good = goods.find_by_id(id)?;
            let price = client_market::price(market, id);
            Some(TickerGood {
                transaction: client_market::transaction_type(market, id),
                price: f64::from(price).floor() as i32,
                name_ids: good.ids_name,
            })
        })
        .collect()
}

/// What the window reads of the client at its `Create`; given by its owner
/// when it makes it.
#[derive(Clone, Debug, Default)]
pub struct NewsInput {
    /// The news of the base the player is in, in the bucket's list order
    /// (`GetClientLocationBaseNews(GetClientLocationCurrentBase())`).
    pub news: Vec<NewsBroadcastProperties>,
    /// The base's commodities ([`ticker_goods`]).
    pub ticker_goods: Vec<TickerGood>,
}

/// `FmtStrSprintf(fmt, buffer, chars)`: the mad-lib's text with each
/// `%<code><index>[v<digit>]` escape replaced by its value: `%s` a text id
/// (2 is none), `%d` a grouped number, `%S`, `%B` and `%G` a system's,
/// base's or good's name, `%F` a faction's name (its variant from the
/// variant table), `%Z` a zone's name (an unknown zone up to 0x3f as its
/// grid cell), `%N` a marker's text, `%I` and `%L` an installation's and a
/// loot's text by page, `%R` a reputation instance's name, `%!` a nested
/// string. The names come from the services (`UiServices::fmt_name_ids`,
/// `UiServices::rep_instance_name`). A string without a mad-lib is empty;
/// the text stops one short of `chars`.
pub(crate) fn fmt_sprintf(ui: &Ui, fmt: &FmtStr, chars: usize) -> Vec<u16> {
    fmt_sprintf_in(
        ui.catalogs.as_deref(),
        &|tag, id| ui.services.fmt_name_ids(tag, id),
        &|id| ui.services.rep_instance_name(id),
        fmt,
        chars,
    )
}

/// [`fmt_sprintf`] over the string tables `catalogs` (none: empty texts),
/// the name escapes' lookup `names` (`fmt_name_ids`) and the reputation
/// instances' names `reps` (`rep_instance_name`).
pub(crate) fn fmt_sprintf_in(
    catalogs: Option<&neuron_core::catalog::TextCatalogs>,
    names: &dyn Fn(u16, u32) -> Option<u32>,
    reps: &dyn Fn(i32) -> Option<Vec<u16>>,
    fmt: &FmtStr,
    chars: usize,
) -> Vec<u16> {
    let mut out = Vec::new();
    if chars == 0 || fmt.mad_lib_id == 0 {
        return out;
    }
    let template = ids_text(catalogs, fmt.mad_lib_id, 0x1000);
    let limit = chars - 1;
    let push = |out: &mut Vec<u16>, text: &[u16]| {
        let room = limit.saturating_sub(out.len());
        out.extend_from_slice(&text[..text.len().min(room)]);
    };
    let digit = |u: u16| (u16::from(b'0')..=u16::from(b'9')).contains(&u);
    let mut percent = false;
    let mut i = 0;
    while i < template.len() && out.len() < limit {
        let code = template[i];
        i += 1;
        if code == u16::from(b'%') {
            percent = true;
            continue;
        }
        if !percent {
            out.push(code);
            continue;
        }
        percent = false;
        let mut index: u32 = 0;
        let mut count = 0;
        while i < template.len() && digit(template[i]) && count < 0x3f {
            index = index
                .wrapping_mul(10)
                .wrapping_add(u32::from(template[i] - u16::from(b'0')));
            i += 1;
            count += 1;
        }
        let mut variant: i32 = -1;
        if template.get(i) == Some(&u16::from(b'v'))
            && let Some(next) = template.get(i + 1).copied()
            && digit(next & 0xff)
        {
            i += 2;
            variant = i32::from(next & 0xff) - i32::from(b'0');
        }
        let index = index as u8;
        let found = fmt
            .values
            .iter()
            .find(|v| v.tag() == code && v.flags() == index);
        match (code, found) {
            (0x73, Some(FmtValue::Value { value, .. })) if *value != 2 => {
                let text = ids_text(catalogs, *value, 0x400);
                push(&mut out, &text);
            }
            (0x64, Some(FmtValue::Value { value, .. })) => {
                let text = format_grouped_number_in(catalogs, value.cast_signed(), 0x1f);
                if out.len() + text.len() < limit + 1 {
                    push(&mut out, &text);
                }
            }
            (0x21, Some(FmtValue::Nested { fmt: nested, .. })) => {
                let room = chars - out.len();
                let text = fmt_sprintf_in(catalogs, names, reps, nested, room);
                push(&mut out, &text);
            }
            // `MiscUtilAppendRepInstanceName`: the name copied whole, past
            // the buffer's end for a long one (D1303).
            (0x52, Some(FmtValue::Value { value, .. })) => {
                if let Some(text) = reps(value.cast_signed()) {
                    push(&mut out, &text);
                }
            }
            (_, Some(found)) => {
                for ids in escape_ids(names, code, variant, found) {
                    let text = ids_text(catalogs, ids, 0x400);
                    push(&mut out, &text);
                }
            }
            _ => {}
        }
    }
    out
}

/// `MiscUtilAppendRepInstanceName` over the vibe store itself: the
/// instance's display name (`Vibe::GetName`), or, when it is empty, its
/// second name's text (`FmtStrSprintf(&Name2, Rebuilt, 0x18)`), which the
/// instance then keeps (`Vibe::SetName`). An unknown instance writes
/// nothing (the reference formats an empty second name and its `SetName`
/// finds no record).
pub(crate) fn rep_instance_name_in(
    vibes: &std::cell::RefCell<&mut game_sim::data::vibe::Vibes>,
    catalogs: Option<&neuron_core::catalog::TextCatalogs>,
    names: &dyn Fn(u16, u32) -> Option<u32>,
    id: i32,
) -> Option<Vec<u16>> {
    let (name1, name2, display) = vibes.borrow_mut().name(id)?;
    if !display.is_empty() {
        return Some(display);
    }
    let rebuilt = fmt_sprintf_in(
        catalogs,
        names,
        &|r| rep_instance_name_in(vibes, catalogs, names, r),
        &name2,
        0x18,
    );
    vibes
        .borrow_mut()
        .set_name(id, &name1, &name2, Some(&rebuilt));
    Some(rebuilt)
}

/// The text ids `FmtStrSprintf` appends for a value of the name escapes
/// (`S`, `B`, `G`, `F`, `Z`, `N`, `I`, `L`), in order; none for an unknown
/// name or another escape.
fn escape_ids(
    names: &dyn Fn(u16, u32) -> Option<u32>,
    code: u16,
    variant: i32,
    value: &FmtValue,
) -> Vec<u32> {
    let grid = |first: u32, id: u32| vec![first, 1, (id & 7) + 0x514, ((id >> 3) & 7) + 0x506];
    let page = variant.max(0).cast_unsigned();
    match (code, value) {
        (0x4e, FmtValue::NavMarker { data, .. }) => vec![data[1]],
        (_, FmtValue::Value { value: id, .. }) => {
            let id = *id;
            match code {
                0x53 | 0x42 | 0x47 => names(code, id).into_iter().collect(),
                0x46 => match names(code, id) {
                    None => Vec::new(),
                    Some(name) if variant < 0 => vec![name],
                    Some(name) => {
                        let offset = name.wrapping_sub(0x300ee);
                        if offset < 100 {
                            vec![page * 100 + offset + 0x503e8]
                        } else {
                            Vec::new()
                        }
                    }
                },
                0x5a => match (names(code, id), variant < 0) {
                    (Some(name), true) => vec![name],
                    (Some(name), false) => {
                        let offset = name.wrapping_sub(0x3fc58);
                        if offset < 0xc7 {
                            vec![page * 200 + offset + 0x50fa1]
                        } else {
                            Vec::new()
                        }
                    }
                    (None, _) if id > 0x3f => Vec::new(),
                    (None, true) => grid(0x331b, id),
                    (None, false) => grid(page * 200 + 0x50fa0, id),
                },
                0x49 | 0x4c if id < 100 => {
                    let base = if code == 0x49 { 0x507d0 } else { 0x50bb8 };
                    vec![page * 100 + id + base]
                }
                _ => Vec::new(),
            }
        }
        _ => Vec::new(),
    }
}

/// `KnowledgeMapRevealFmtStr`: the mad-lib, each text id value, each
/// system's, base's, faction's and existing zone's name, and each nested
/// string marked known. (The reference reads an unknown system or base
/// through null; the port marks nothing for it.)
pub(crate) fn reveal(ui: &mut Ui, fmt: &FmtStr) {
    ui.services.knowledge_map_reveal(fmt.mad_lib_id);
    for value in &fmt.values {
        match value {
            FmtValue::Value {
                tag: 0x73, value, ..
            } => ui.services.knowledge_map_reveal(*value),
            FmtValue::Value {
                tag: tag @ (0x53 | 0x42 | 0x46 | 0x5a),
                value,
                ..
            } => {
                if let Some(name) = ui.services.fmt_name_ids(*tag, *value) {
                    ui.services.knowledge_map_reveal(name);
                }
            }
            FmtValue::Nested { fmt, .. } => reveal(ui, fmt),
            _ => {}
        }
    }
}

/// The story's display list: style 0x9ca4 and the text (markup when it
/// parses).
pub(crate) fn story_list(text: &[u16]) -> RenderDisplayList {
    let mut list = RenderDisplayList::new();
    list.push(RdlNode::Style(STORY_STYLE));
    append_text_maybe_markup(&mut list, text, false);
    list
}

pub(crate) fn prop(ui: &mut Ui, id: Option<NodeId>, property: Property<'_>) {
    if let Some(id) = id {
        ui.property(id, property);
    }
}

pub(crate) fn v(x: f32, y: f32, z: f32) -> Vector {
    Vector::new(x, y, z)
}

/// `a + b` evaluated in double and stored as a float.
pub(crate) fn add(a: f32, b: f32) -> f32 {
    (f64::from(a) + f64::from(b)) as f32
}

/// Row `row`'s y: `FILD row`, `FMUL 0.0615f`, subtracted from `top`, stored
/// once as a float.
pub(crate) fn row_y(top: f32, row: usize) -> f32 {
    (f64::from(top) - row as f64 * f64::from(0.0615f32)) as f32
}

/// The static control idiom of the vendors' frames: wire render off, no
/// colouring, no clear render.
pub(crate) fn frame_static(ui: &mut Ui, id: NodeId, name: &[u8], mesh: &[u8], at: Vector) {
    create_background(ui, id, name, mesh, at);
}

/// [`frame_static`]'s control, kept (the vendors' backgrounds).
pub(crate) fn create_background(
    ui: &mut Ui,
    id: NodeId,
    name: &[u8],
    mesh: &[u8],
    at: Vector,
) -> Option<NodeId> {
    create_static_control(
        ui,
        id,
        name,
        Some(mesh),
        &StaticInit {
            offset: at,
            no_wire_render: true,
            no_coloring: true,
            no_clear_render: true,
            ..StaticInit::default()
        },
    )
}

/// The row icons' and the selected item's icon's static controls: wire
/// render off, no clear render.
pub(crate) fn icon_static(
    ui: &mut Ui,
    id: NodeId,
    name: &[u8],
    at: Vector,
    half: Vector,
) -> Option<NodeId> {
    create_static_control(
        ui,
        id,
        name,
        Some(HEADLINE_ICON_MESH),
        &StaticInit {
            offset: at,
            half_extents: half,
            no_wire_render: true,
            no_clear_render: true,
            ..StaticInit::default()
        },
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn text(
    ui: &mut Ui,
    id: NodeId,
    name: &[u8],
    style: &[u8],
    at: Vector,
    width: f32,
    ids: u32,
    justification: i32,
    corner_anchor: bool,
) -> Option<NodeId> {
    create_text_control(
        ui,
        id,
        name,
        &TextInit {
            style: Some(style),
            position: at,
            width,
            height: 0.03,
            ids,
            justification,
            corner_anchor,
            ..TextInit::default()
        },
    )
}

pub(crate) fn wire(
    ui: &mut Ui,
    id: NodeId,
    name: &[u8],
    sound: Option<&[u8]>,
    at: Vector,
    half: Vector,
    tooltip: i32,
) -> Option<NodeId> {
    create_wire_button_control(
        ui,
        id,
        name,
        &WireButtonInit {
            sound,
            position: at,
            half_extents: half,
            tooltip,
            ..WireButtonInit::default()
        },
    )
}

pub(crate) fn close_button(
    ui: &mut Ui,
    id: NodeId,
    name: &[u8],
    at: Vector,
    half: f32,
    tooltip: i32,
) -> Option<NodeId> {
    create_button_control(
        ui,
        id,
        name,
        Some(CLOSE_MESH),
        &ButtonInit {
            sound: Some(SELECT_SOUND),
            position: at,
            half_extents: v(half, half, 0.0),
            tooltip,
            ..ButtonInit::default()
        },
    )
}

/// The rich-text story pane: scrolled to the top, cleared and refilled
/// (`order_scroll_first`) or cleared, refilled and scrolled to the top.
pub(crate) fn fill_story(
    ui: &mut Ui,
    pane: Option<NodeId>,
    list: &RenderDisplayList,
    scroll_first: bool,
) {
    let Some(pane) = pane else { return };
    ui.with_widget(pane, (), |w, ui| {
        if let Some(r) = w.as_any_mut().downcast_mut::<RichTextWin>() {
            if scroll_first {
                r.base.set_scroll_origin(ui, 0, 0);
            }
            r.clear_content();
            r.append_content(list);
            if !scroll_first {
                r.base.set_scroll_origin(ui, 0, 0);
            }
        }
    });
}

/// The children `Create` makes, in its order.
#[derive(Default)]
struct Children {
    background: Option<NodeId>,
    close_button: Option<NodeId>,
    headline_icons: [Option<NodeId>; ROWS],
    icon_frames: [Option<NodeId>; ROWS],
    headline_boxes: [Option<NodeId>; ROWS],
    headlines: [Option<NodeId>; ROWS],
    headline_positions: [Vector; ROWS],
    scroll: Option<NodeId>,
    ticker: Option<NodeId>,
    story_icon: Option<NodeId>,
    story_headline: Option<NodeId>,
    story_text: Option<NodeId>,
    /// The video screen's material group.
    material_group: Option<i32>,
}

impl Children {
    fn create(ui: &mut Ui, id: NodeId, base_position: Vector) -> Self {
        let (x, y, z) = (base_position.x, base_position.y, base_position.z);
        let mut made = Self {
            background: create_background(
                ui,
                id,
                b"NewsBackground",
                BACKGROUND_MESH,
                v(add(x, 0.0), add(y, 0.0), add(z, 0.0)),
            ),
            ..Self::default()
        };
        frame_static(
            ui,
            id,
            b"NewsHeadlinesFrame",
            HEADLINE_FRAME_MESH,
            v(add(x, -0.215), add(y, 0.217), add(z, 0.0)),
        );
        frame_static(
            ui,
            id,
            b"NewsStoryFrame",
            STORY_FRAME_MESH,
            v(add(x, -0.006), add(y, -0.149), z),
        );
        frame_static(
            ui,
            id,
            b"NewsVideoFrame",
            VIDEO_FRAME_MESH,
            v(add(x, 0.364), add(y, 0.24), z),
        );
        text(
            ui,
            id,
            b"NewsTitle",
            b"PageHeader",
            v(add(x, -0.003), add(y, 0.471), z),
            1.22,
            0x4ab,
            1,
            false,
        );
        // The video screen's material group (`MiscUtilLoadMaterialLibrary`),
        // then the screen itself.
        made.material_group = Some(load_material_group(ui, VIDEO_SCREEN_MESH));
        frame_static(
            ui,
            id,
            b"NewsVideoScreen",
            VIDEO_SCREEN_MESH,
            v(add(x, 0.364), add(y, 0.24), z),
        );
        made.close_button = close_button(
            ui,
            id,
            b"NewsCloseButton",
            v(add(x, 0.591), add(y, 0.461), z),
            0.02,
            0x42a,
        );
        let top = v(add(x, -0.39), add(y, 0.36), z);
        for row in 0..ROWS {
            let ry = row_y(top.y, row);
            made.headline_icons[row] = icon_static(
                ui,
                id,
                format!("NewsHeadlineIcon{row}").as_bytes(),
                v(add(top.x, -0.125), ry, top.z),
                Vector::ZERO,
            );
            made.icon_frames[row] = wire(
                ui,
                id,
                format!("NewsHeadlineIconFrame{row}").as_bytes(),
                Some(SELECT_SOUND),
                v(add(top.x, -0.125), ry, top.z),
                v(0.03, 0.03, 0.0),
                0x42b,
            );
            made.headline_boxes[row] = wire(
                ui,
                id,
                format!("NewsHeadlineBox{row}").as_bytes(),
                None,
                v(add(top.x, 0.19), ry, top.z),
                v(0.245, 0.031, 0.0),
                0x42b,
            );
            let at = v(add(top.x, -0.045), add(ry, 0.036), top.z);
            made.headline_positions[row] = at;
            made.headlines[row] = text(
                ui,
                id,
                format!("NewsHeadlineHeadline{row}").as_bytes(),
                b"NewsMission",
                at,
                0.475,
                0,
                0,
                true,
            );
            // The headline's string goes multi-line unless it already is.
            if let Some(t) = made.headlines[row].and_then(|i| ui.widget_mut::<TextControlWidget>(i))
            {
                t.text.text.set_multi_line(true);
            }
        }
        made.scroll = create_ui_scroll(
            ui,
            id,
            b"NewsHeadlineScroll",
            v(add(x, 0.09), add(y, 0.397), z),
            0.019,
            0.317,
            0,
            5,
            5,
            false,
        );
        made.ticker = text(
            ui,
            id,
            b"NewsTicker",
            TICKER_STYLE,
            v(add(x, 0.105), add(y, -0.342), z),
            1.35,
            0,
            0,
            false,
        );
        made.story_icon = icon_static(
            ui,
            id,
            b"NewsStoryIcon",
            v(-0.535, -0.111, base_position.z),
            v(0.03, 0.03, 0.0),
        );
        made.story_headline = text(
            ui,
            id,
            b"NewsStoryHeadline",
            b"Normal",
            v(add(x, 0.02), add(y, -0.006), z),
            1.18,
            0,
            1,
            false,
        );
        made.story_text = create_rich_text_win(
            ui,
            id,
            b"NewsStoryText",
            1.08,
            0.27,
            v(add(x, -0.556), add(y, -0.051), z),
            true,
        );
        made
    }
}

/// The window (`NN_News`'s `WinControl` face and its state).
#[derive(Default)]
pub struct NnNews {
    pub control: WinControl,
    pub input: NewsInput,
    /// `+0x330` {0, -0.1, -1.498}, set by `Create`.
    pub base_position: Vector,
    /// `+0x344..+0x34c`: the ticker's text and its characters' widths.
    pub ticker_text: Vec<u16>,
    pub ticker_widths: Vec<i32>,
    /// `+0x350`: pixels into `ticker_text[ticker_index]`.
    pub ticker_scroll: f32,
    /// `+0x354`: the first character shown.
    pub ticker_index: usize,
    /// `+0x55c`: the video screen's material group, `None` before
    /// `Create`.
    pub material_group: Option<i32>,
    /// `+0x560`: the selected item's logo texture.
    pub video_texture: Option<Vec<u8>>,
    /// `+0x564`: the video screen's material with the logo swapped in.
    pub video_material: SwappedMaterial,
    /// `+0x578`: the first item in row 0.
    pub scroll_offset: i32,
    /// `+0x580`: the selected item, -1 none.
    pub selected: i32,
    /// `+0x584`: the sorted copy of the bucket.
    pub news: Vec<NewsBroadcastProperties>,
    /// `+0x660`: the item under the mouse, -1 none.
    pub hovered: i32,
    /// `+0x664`: the row last clicked, -1 none.
    pub clicked: i32,
    pub close_button: Option<NodeId>,
    pub ticker: Option<NodeId>,
    pub headline_icons: [Option<NodeId>; ROWS],
    pub icon_frames: [Option<NodeId>; ROWS],
    pub headline_boxes: [Option<NodeId>; ROWS],
    pub headlines: [Option<NodeId>; ROWS],
    pub headline_positions: [Vector; ROWS],
    pub scroll: Option<NodeId>,
    pub story_headline: Option<NodeId>,
    pub story_text: Option<NodeId>,
    pub story_icon: Option<NodeId>,
    pub background: Option<NodeId>,
    /// `+0x66c` (`bOpenSoundPlaying`): `Create` started the open sound,
    /// which the destructor stops.
    pub open_sound_playing: bool,
}

impl NnNews {
    /// `NN_News::NN_News`.
    #[must_use]
    pub fn new(input: NewsInput) -> Self {
        Self {
            input,
            hovered: -1,
            ..Self::default()
        }
    }

    /// The icon mesh and tooltip of a category: the first and 0x42b
    /// unless the category is one of the seven.
    fn icon_for(category: u32) -> (&'static [u8], i32) {
        let index = category as usize;
        if index < ICON_MESHES.len() {
            (ICON_MESHES[index], ICON_IDS[index])
        } else {
            (ICON_MESHES[0], DEFAULT_ICON_IDS)
        }
    }

    /// `LoadNews`: the bucket copied in four passes over its list (flag 2
    /// set, then category 1, then flag 1 set, then the rest), the rows from
    /// the top, item 0 selected, the scroll range.
    fn load_news(&mut self, ui: &mut Ui) {
        let source = &self.input.news;
        let mut taken = vec![false; source.len()];
        let mut sorted = Vec::with_capacity(source.len());
        for pass in 0..4 {
            for (index, item) in source.iter().enumerate() {
                if taken[index] {
                    continue;
                }
                let take = match pass {
                    0 => item.flag2,
                    1 => item.category == 1,
                    2 => item.flag1,
                    _ => true,
                };
                if take {
                    sorted.push(item.clone());
                    taken[index] = true;
                }
            }
        }
        self.news = sorted;
        self.scroll_offset = 0;
        self.selected = 0;
        let last = self.news.len() as i32 - 1;
        prop(ui, self.scroll, Property::ScrollRange(0, last));
    }

    /// `RefreshRows`' place of the headline of `row`: one of fewer than two
    /// lines 0.016 down.
    fn headline_place(&self, row: usize, lines: i32) -> Vector {
        let mut place = self.headline_positions[row];
        if lines.cast_unsigned() < 2 {
            place.y = (f64::from(place.y) - 0.016) as f32;
        }
        place
    }

    /// The shown headlines at their lines' places, before they draw.
    fn place_headlines(&self, ui: &mut Ui, host: &mut dyn DrawHost) {
        for (row, headline) in self.headlines.iter().enumerate() {
            let Some(headline) = *headline else { continue };
            if ui.node(headline).is_none_or(|n| n.flags & VISIBLE == 0) {
                continue;
            }
            let lines = ui.with_widget(headline, 0, |w, ui| {
                w.as_any_mut()
                    .downcast_mut::<TextControlWidget>()
                    .map_or(0, |t| t.text.measure_lines(ui, host))
            });
            ui.property(headline, Property::Offset(self.headline_place(row, lines)));
        }
    }

    /// `RefreshRows`: the rows from the scroll offset, each shown with its
    /// item's icon, tooltip, headline (a single line moved 0.016 down) and
    /// selection; every unused row hidden and cleared.
    fn refresh_rows(&self, ui: &mut Ui) {
        let mut row = 0;
        let start = self.scroll_offset.max(0) as usize;
        for (index, item) in self.news.iter().enumerate().skip(start) {
            let controls = [
                self.headline_icons[row],
                self.icon_frames[row],
                self.headline_boxes[row],
                self.headlines[row],
            ];
            for c in controls {
                prop(ui, c, Property::Inactive(false));
            }
            for c in controls {
                prop(ui, c, Property::Hidden(false));
            }
            let (mesh, ids) = Self::icon_for(item.category);
            prop(ui, self.headline_icons[row], Property::Mesh(mesh, b""));
            prop(ui, self.icon_frames[row], Property::ToolTip(ids));
            let headline = fmt_sprintf(ui, &item.body, 0x400);
            prop(ui, self.headlines[row], Property::SetText(Some(&headline)));
            // `FontStringChildCount` of the headline waits for the next
            // draw's layout (D437): `place_headlines` places it by its lines.
            prop(
                ui,
                self.headlines[row],
                Property::Offset(self.headline_place(row, 1)),
            );
            let selected = usize::from(index as i32 == self.selected);
            prop(ui, self.icon_frames[row], Property::Other(0xc, selected, 0));
            prop(
                ui,
                self.headline_boxes[row],
                Property::Other(0xc, selected, 0),
            );
            row += 1;
            if row >= ROWS {
                return;
            }
        }
        for row in row..ROWS {
            let controls = [
                self.headline_icons[row],
                self.icon_frames[row],
                self.headline_boxes[row],
                self.headlines[row],
            ];
            for c in controls {
                prop(ui, c, Property::Inactive(true));
            }
            for c in controls {
                prop(ui, c, Property::Hidden(true));
            }
            prop(
                ui,
                self.headline_icons[row],
                Property::Mesh(ICON_MESHES[0], b""),
            );
            prop(ui, self.headline_boxes[row], Property::Other(0x1e, 0, 0));
            prop(ui, self.headlines[row], Property::Other(0x1e, 0, 0));
        }
    }

    /// The selected item, when it is one of the news (the reference reads
    /// past the array for a selection outside it; D1297).
    fn selected_item(&self) -> Option<&NewsBroadcastProperties> {
        usize::try_from(self.selected)
            .ok()
            .and_then(|i| self.news.get(i))
    }

    /// `ShowSelected`: the item's headline, its story in the pane, its
    /// logo texture (swapped into the video screen) and its icon.
    fn show_selected(&mut self, ui: &mut Ui) {
        if self.selected == -1 {
            return;
        }
        let Some(item) = self.selected_item().cloned() else {
            return;
        };
        let headline = fmt_sprintf(ui, &item.body, 0x1000);
        prop(ui, self.story_headline, Property::SetText(Some(&headline)));
        let story = fmt_sprintf(ui, &item.logo, 0x1000);
        fill_story(ui, self.story_text, &story_list(&story), true);
        let texture = item
            .logo_texture
            .clone()
            .unwrap_or_else(|| b"genericnews".to_vec());
        // Unless it is the one already swapped in, the swap is released
        // and the logo swapped into "MV_vidmaterial".
        if self.video_texture.as_deref() != Some(texture.as_slice()) {
            self.video_material
                .release(crate::swapped_material::mesh_loader(ui));
            self.video_texture = Some(texture.clone());
            if !self
                .video_material
                .init(crate::swapped_material::mesh_loader(ui), VIDEO_MATERIAL)
            {
                no_video_material(NEWS_VENDOR_CPP, 0x426, "News Vendor");
            }
            self.video_material.swap(
                crate::swapped_material::mesh_loader(ui),
                &texture,
                NEWS_VIDEO_TEXTURES,
            );
        }
        let (mesh, ids) = Self::icon_for(item.category);
        prop(ui, self.story_icon, Property::Mesh(mesh, b""));
        prop(ui, self.story_icon, Property::ToolTip(ids));
    }

    /// The two reveals of the selected item's headline and story.
    fn reveal_selected(&self, ui: &mut Ui) {
        if let Some(item) = self.selected_item().cloned() {
            reveal(ui, &item.body);
            reveal(ui, &item.logo);
        }
    }

    /// `BuildTicker`: the flagged headlines and the base's commodities
    /// ("NAME price"), each followed by " --- " while it fits, repeated
    /// until the text has at least 0x80 characters (or is empty); then the
    /// characters' widths in the ticker's font and the slice from 0.
    fn build_ticker(&mut self, ui: &mut Ui) {
        let separator: Vec<u16> = SEPARATOR.encode_utf16().collect();
        let space = [u16::from(b' ')];
        let mut buffer: Vec<u16> = Vec::new();
        let mut total = 0usize;
        loop {
            for item in &self.news {
                if !item.flag1 {
                    continue;
                }
                let part = fmt_sprintf(ui, &item.body, 0x100);
                let length = separator.len() + part.len() + total;
                if length >= TICKER_CAPACITY {
                    continue;
                }
                buffer.extend_from_slice(&part);
                buffer.extend_from_slice(&separator);
                total = length;
            }
            for good in &self.input.ticker_goods {
                if good.transaction != 2 && good.transaction != 0 {
                    continue;
                }
                if good.price <= 0 || good.name_ids == 0 {
                    continue;
                }
                let name = ids_text(ui.catalogs.as_deref(), good.name_ids.cast_unsigned(), 0x100);
                let part = char_upper(&name);
                let number: Vec<u16> = good.price.to_string().encode_utf16().collect();
                let length = separator.len() + number.len() + space.len() + part.len() + total;
                if length >= TICKER_CAPACITY {
                    continue;
                }
                buffer.extend_from_slice(&part);
                buffer.extend_from_slice(&space);
                buffer.extend_from_slice(&number);
                buffer.extend_from_slice(&separator);
                total = length;
            }
            if total == 0 || total >= TICKER_MIN {
                break;
            }
        }
        self.ticker_widths = vec![0; buffer.len()];
        if let Some(fonts) = ui.fonts.as_mut()
            && let Some(id) = fonts.find_font(TICKER_STYLE)
            && let Some((font, mut cx)) = fonts.font_cx(id)
        {
            font.char_widths(&mut cx, &buffer, &mut self.ticker_widths);
        }
        self.ticker_text = buffer;
        self.ticker_show(ui, 0, 0.0);
    }

    /// `TickerShow(start, offset)`: the characters from `start` (wrapping)
    /// that fit 0.73125 of the surface's width from `-offset`, at most
    /// 0x100; then the slice and its trims (the left one `offset`, the
    /// right one the overhang).
    fn ticker_show(&self, ui: &mut Ui, start: usize, offset: f32) {
        let length = self.ticker_text.len();
        if length == 0 {
            return;
        }
        let mut x = -f64::from(offset);
        let surface_width = equivalent_surface_width(&ui.camera.surface);
        let limit = surface_width * f64::from(0.73125f32);
        let mut view = Vec::new();
        for count in 0..length {
            let index = (count + start) % length;
            // An unordered or not-less compare stops (`TEST AH,5` + `JP`).
            if count >= TICKER_VIEW || x.partial_cmp(&limit) != Some(Ordering::Less) {
                break;
            }
            view.push(self.ticker_text[index]);
            x += f64::from(self.ticker_widths[index]);
        }
        let overhang = (x - limit) as f32;
        prop(ui, self.ticker, Property::SetText(Some(&view)));
        prop(ui, self.ticker, Property::Other(0x22, 0, 1));
        prop(
            ui,
            self.ticker,
            Property::Other(0x23, offset.to_bits() as usize, overhang.to_bits() as usize),
        );
    }

    /// `Update`'s ticker: 50 pixels a second, whole characters dropped,
    /// the rest rounded to pixels.
    fn scroll_ticker(&mut self, ui: &mut Ui) {
        if self.ticker_text.is_empty() {
            return;
        }
        let dt = ui.frame_time;
        self.ticker_scroll = (dt * 50.0 + f64::from(self.ticker_scroll)) as f32;
        let mut width = self.ticker_widths[self.ticker_index];
        if f64::from(self.ticker_scroll) >= f64::from(width) {
            loop {
                self.ticker_scroll = (f64::from(self.ticker_scroll) - f64::from(width)) as f32;
                self.ticker_index += 1;
                if self.ticker_index >= self.ticker_text.len() {
                    self.ticker_index = 0;
                }
                width = self.ticker_widths[self.ticker_index];
                // `TEST AH,0x41` + `JNP`: repeats while the width is not above.
                if !matches!(
                    f64::from(width).partial_cmp(&f64::from(self.ticker_scroll)),
                    Some(Ordering::Less | Ordering::Equal)
                ) {
                    break;
                }
            }
        }
        let offset = (f64::from(self.ticker_scroll) + 0.5).floor() as i32 as f32;
        self.ticker_show(ui, self.ticker_index, offset);
    }

    /// `Draw`'s state: every child at layer 0x64, the hovered row's frame
    /// and box 0x65, the selected row's 0x66 (while a row was clicked);
    /// the box column joined, the background 0x63 and the story 0x67.
    fn draw_state(&self, ui: &mut Ui, id: NodeId) {
        let row_controls = |row: i32| -> [Option<NodeId>; 2] {
            usize::try_from(row)
                .ok()
                .filter(|&r| r < ROWS)
                .map_or([None, None], |r| {
                    [self.icon_frames[r], self.headline_boxes[r]]
                })
        };
        let hovered = row_controls(self.hovered - self.scroll_offset);
        let selected = row_controls(self.selected - self.scroll_offset);
        for child in ui.children(id) {
            let mut layer = 0x64;
            if self.hovered >= 0 && hovered.contains(&Some(child)) {
                layer = 0x65;
            }
            if self.clicked >= 0 && selected.contains(&Some(child)) {
                layer = 0x66;
            }
            if let Some(n) = ui.node_mut(child) {
                n.draw_layer = layer;
            }
        }
        let boxes: Vec<NodeId> = self.headline_boxes.iter().flatten().copied().collect();
        if boxes.len() == ROWS {
            join_column(ui, &boxes);
        }
        for (node, layer) in [(self.background, 0x63), (self.story_text, 0x67)] {
            if let Some(n) = node.and_then(|n| ui.node_mut(n)) {
                n.draw_layer = layer;
            }
        }
    }

    /// The row whose icon frame or box is `from`.
    fn row_of(&self, from: NodeId) -> Option<usize> {
        (0..ROWS)
            .find(|&r| self.icon_frames[r] == Some(from) || self.headline_boxes[r] == Some(from))
    }

    /// `SetProperty`'s hover walk (0x2c, 0x2d, and 0x3e after its scroll):
    /// the hovered item written (0x2c) or cleared on every pass until the
    /// sender's row is found; then the row's other wire button gets the
    /// same message.
    fn hover(&mut self, ui: &mut Ui, msg: i32, from: NodeId) {
        let found = self.row_of(from);
        let passes = found.map_or(ROWS, |r| r + 1);
        for row in 0..passes {
            let item = self.scroll_offset + row as i32;
            if msg == 0x2c {
                self.hovered = item;
            } else if self.hovered == item {
                self.hovered = -1;
            }
        }
        let Some(row) = found else { return };
        for other in [self.icon_frames[row], self.headline_boxes[row]] {
            if other != Some(from) {
                prop(ui, other, Property::Other(msg, 0, 0));
            }
        }
    }

    /// A row clicked (no match selects the scroll offset minus one, as the
    /// reference does): the rows, the selected item and its reveals.
    fn row_clicked(&mut self, ui: &mut Ui, from: NodeId) {
        self.clicked = self.row_of(from).map_or(-1, |r| r as i32);
        self.selected = self.scroll_offset + self.clicked;
        self.refresh_rows(ui);
        self.show_selected(ui);
        self.reveal_selected(ui);
    }
}

impl Widget for NnNews {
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
    fn hit_test(&mut self, ui: &mut Ui, id: NodeId, ray: Vector) -> bool {
        base::hit_test(ui, id, &self.control, ray)
    }
    fn set_position(&mut self, ui: &mut Ui, id: NodeId, position: Vector) {
        base::set_position(ui, id, &mut self.control, position);
    }
    fn set_orientation(&mut self, ui: &mut Ui, id: NodeId, orientation: Matrix) {
        base::set_orientation(ui, id, &mut self.control, orientation);
    }
    /// `NN_News::Create`: the extents, hit offset and base position, every
    /// control, layer 0x64, no offset at its position; the news, the
    /// ticker, the rows, the selected item and its reveals; the cancel
    /// handler and the open sound; then `Win3D::Create`.
    fn create(
        &mut self,
        ui: &mut Ui,
        id: NodeId,
        parent: Option<NodeId>,
        _payload: &mut Payload<'_>,
    ) -> bool {
        self.control.half_extents = v(0.43, 0.3, 0.0);
        self.control.hit_offset = v(0.0, 0.033, -1.0);
        self.base_position = v(0.0, -0.1, -1.498);
        let base_position = self.base_position;
        let mut made = Children::default();
        ui.lend(id, self, |ui| {
            made = Children::create(ui, id, base_position)
        });
        self.background = made.background;
        self.close_button = made.close_button;
        self.headline_icons = made.headline_icons;
        self.icon_frames = made.icon_frames;
        self.headline_boxes = made.headline_boxes;
        self.headlines = made.headlines;
        self.headline_positions = made.headline_positions;
        self.scroll = made.scroll;
        self.ticker = made.ticker;
        self.story_icon = made.story_icon;
        self.story_headline = made.story_headline;
        self.story_text = made.story_text;
        self.material_group = made.material_group;
        if let Some(n) = ui.node_mut(id) {
            n.draw_layer = 0x64;
        }
        base::set_offset(ui, id, self, Vector::ZERO);
        let position = ui.node(id).map_or(Vector::ZERO, |n| n.position);
        self.set_position(ui, id, position);
        self.load_news(ui);
        self.build_ticker(ui);
        self.refresh_rows(ui);
        self.show_selected(ui);
        self.reveal_selected(ui);
        ui.services.push_cancel_handler(id, 0);
        // The open sound stopped if it is still going, then (re)started
        // with a plain `PlayClientSoundArch`.
        if self.open_sound_playing {
            ui.services.stop_sound_arch(OPEN_SOUND);
        }
        ui.services.start_sound_arch(OPEN_SOUND);
        self.open_sound_playing = true;
        ui.base_create(id, parent)
    }
    fn destroy(&mut self, ui: &mut Ui, id: NodeId) {
        base::destroy(ui, id, &mut self.control);
    }
    /// The destructors: `NN_News`'s (the open sound stopped if it was
    /// started), `WinControl`'s, then `Event::Handler`'s (off the cancel
    /// stack).
    fn on_delete(&mut self, ui: &mut Ui, id: NodeId) {
        if self.open_sound_playing {
            ui.services.stop_sound_arch(OPEN_SOUND);
        }
        // The texture name freed, the swap released, the material group
        // deleted.
        self.video_texture = None;
        self.video_material
            .release(crate::swapped_material::mesh_loader(ui));
        if let Some(group) = self.material_group.take() {
            delete_material_group(ui, group);
        }
        base::on_delete(ui, id, &mut self.control);
        ui.services.remove_cancel_handler(id, 0);
    }
    /// `NN_News::Update`: the ticker, then `Win3D::Update`.
    fn update(&mut self, ui: &mut Ui, id: NodeId) {
        self.scroll_ticker(ui);
        ui.base_update(id);
    }
    /// `NN_News::Draw` (the button montage's flush is the renderer's).
    fn draw(&mut self, ui: &mut Ui, id: NodeId, host: &mut dyn DrawHost) {
        self.place_headlines(ui, host);
        self.draw_state(ui, id);
        ui.draw_children(id, host);
    }
    fn mouse_event(&mut self, ui: &mut Ui, id: NodeId, event: MouseButton) -> bool {
        base::mouse_event(ui, id, self, event)
    }
    fn broadcast(&mut self, ui: &mut Ui, id: NodeId, msg: u32, _a: u32, _b: u32) -> bool {
        base::broadcast(ui, id, self, msg)
    }
    /// `NN_News::SetProperty`: every message answers 0 and none reaches
    /// `WinControl`'s.
    fn property(&mut self, ui: &mut Ui, id: NodeId, property: Property<'_>) -> isize {
        match property {
            Property::Other(0x4e, _, _) => {
                ui.lend(id, self, |ui| delete_self(ui, id));
            }
            Property::ScrollChanged(from, value) => {
                if Some(from) == self.scroll && value != self.scroll_offset {
                    self.scroll_offset = value;
                    self.refresh_rows(ui);
                }
                self.hover(ui, 0x3e, from);
            }
            Property::FromChild {
                msg: msg @ (0x2c | 0x2d),
                from,
                ..
            } => self.hover(ui, msg, from),
            Property::FromChild {
                msg: 0x26, from, ..
            } => {
                if Some(from) == self.close_button {
                    // The result callback is never set in the reference.
                    crate::base::nav_services::close_open_service(ui, false);
                    ui.lend(id, self, |ui| delete_self(ui, id));
                } else {
                    self.row_clicked(ui, from);
                }
            }
            _ => {}
        }
        0
    }
}

/// `WINFACTORY<NN_News>`.
pub fn register(factory: &mut Factory) {
    factory.register(CLASS_NAME, || Box::new(NnNews::new(NewsInput::default())));
}

/// `NewsVendorButton::Activate`: an open news window closed through the
/// navigation bar (`NavBarCloseService(false)`) and its tree deleted, then
/// the window made with no parent, reading `input`.
pub fn open(ui: &mut Ui, input: NewsInput) -> Option<NodeId> {
    let _ = crate::base::nav_services::close_window(ui, CLASS);
    let id = ui.create(
        Box::new(NnNews::new(input)),
        Some(CLASS_NAME),
        None,
        &mut Payload::None,
    )?;
    if let Some(n) = ui.node_mut(id) {
        n.set_name(Some(CLASS));
    }
    Some(id)
}

/// Property 0x42: the window moved to `target` (`SetOffset`, then
/// `SetPosition` at its position).
pub fn place(ui: &mut Ui, id: NodeId, target: Vector) {
    ui.with_widget(id, (), |w, ui| {
        base::set_offset(ui, id, w, target);
        let position = ui.node(id).map_or(Vector::ZERO, |n| n.position);
        w.set_position(ui, id, position);
    });
}

/// `NN_News::OnEvent` (the `Event::Handler` face): `USER_CANCEL`'s close
/// (0x10, which the cancel stack sends) deletes the window with its
/// children (`DeleteSelf`) after the navigation bar's close
/// (`NavBarCloseService(false)`); any other event is not taken. (The result
/// callback before them is never set.)
pub fn on_event(ui: &mut Ui, id: NodeId, msg: u32) -> bool {
    if msg != 0x10 {
        return false;
    }
    crate::base::nav_services::close_open_service(ui, false);
    delete_self(ui, id);
    true
}

/// `DeleteSelf`: every child's tree deleted (the next sibling read first),
/// then `Destroy` (slot 10) and the window deleted.
pub(crate) fn delete_self(ui: &mut Ui, id: NodeId) {
    for child in ui.children(id) {
        ui.delete_tree(child);
    }
    ui.destroy(id);
    ui.delete(id);
}

#[cfg(test)]
mod fmt_tests {
    use super::*;
    use neuron_client::ui::services::UiServices;
    use neuron_client::ui::widescreen::Surface;

    /// Names: system 7 is 0x100, base 8 is 0x200, good 9 is 0x300, faction
    /// 10 is 0x300f0 (in the variant table), zone 11 is 0x3fc60; the reveals
    /// kept.
    #[derive(Default)]
    struct Names(std::rc::Rc<std::cell::RefCell<Vec<u32>>>);
    impl UiServices for Names {
        fn fmt_name_ids(&self, tag: u16, id: u32) -> Option<u32> {
            match (tag, id) {
                (0x53, 7) => Some(0x100),
                (0x42, 8) => Some(0x200),
                (0x47, 9) => Some(0x300),
                (0x46, 10) => Some(0x300f0),
                (0x5a, 11) => Some(0x3fc60),
                _ => None,
            }
        }
        fn knowledge_map_reveal(&mut self, ids: u32) {
            self.0.borrow_mut().push(ids);
        }
    }

    fn ui() -> (Ui, std::rc::Rc<std::cell::RefCell<Vec<u32>>>) {
        let mut ui = Ui::new(Surface::new(1024, 768));
        let names = Names::default();
        let revealed = names.0.clone();
        ui.services = Box::new(names);
        (ui, revealed)
    }

    fn value(tag: u16, value: u32) -> FmtValue {
        FmtValue::Value {
            tag,
            flags: 0,
            value,
        }
    }

    /// The sound calls the window makes.
    #[derive(Default)]
    struct Sounds(std::rc::Rc<std::cell::RefCell<Vec<String>>>);
    impl UiServices for Sounds {
        fn start_sound_arch(&mut self, name: &[u8]) {
            self.0
                .borrow_mut()
                .push(format!("start {}", String::from_utf8_lossy(name)));
        }
        fn stop_sound_arch(&mut self, name: &[u8]) {
            self.0
                .borrow_mut()
                .push(format!("stop {}", String::from_utf8_lossy(name)));
        }
        fn play_sound_arch(&mut self, name: &[u8]) {
            self.0
                .borrow_mut()
                .push(format!("play if idle {}", String::from_utf8_lossy(name)));
        }
    }

    /// `Create` starts the open sound with a plain play; the destructor
    /// stops it.
    #[test]
    fn the_open_sound_starts_with_the_window_and_stops_with_it() {
        let mut ui = Ui::new(Surface::new(1024, 768));
        let sounds = Sounds::default();
        let log = sounds.0.clone();
        ui.services = Box::new(sounds);
        let id = open(&mut ui, NewsInput::default()).expect("the window");
        assert!(
            ui.widget::<NnNews>(id)
                .is_some_and(|w| w.open_sound_playing)
        );
        assert_eq!(*log.borrow(), ["start news_vendor_open"]);
        ui.delete_tree(id);
        assert_eq!(
            *log.borrow(),
            ["start news_vendor_open", "stop news_vendor_open"]
        );
    }

    #[test]
    fn the_name_escapes_give_their_text_ids() {
        let (ui, _) = ui();
        let ids = |code: u16, variant: i32, v: FmtValue| {
            escape_ids(&|t, i| ui.services.fmt_name_ids(t, i), code, variant, &v)
        };
        assert_eq!(ids(0x53, -1, value(0x53, 7)), [0x100]);
        assert_eq!(ids(0x42, -1, value(0x42, 8)), [0x200]);
        assert_eq!(ids(0x47, -1, value(0x47, 9)), [0x300]);
        // Unknown names write nothing.
        assert!(ids(0x53, -1, value(0x53, 70)).is_empty());
        assert!(ids(0x46, -1, value(0x46, 70)).is_empty());
        // A faction's variant: page 2, offset 2.
        assert_eq!(ids(0x46, -1, value(0x46, 10)), [0x300f0]);
        assert_eq!(ids(0x46, 2, value(0x46, 10)), [200 + 2 + 0x503e8]);
        // A zone, its variant, and an unknown zone's grid cell.
        assert_eq!(ids(0x5a, -1, value(0x5a, 11)), [0x3fc60]);
        assert_eq!(ids(0x5a, 1, value(0x5a, 11)), [200 + 8 + 0x50fa1]);
        assert_eq!(
            ids(0x5a, -1, value(0x5a, 0x13)),
            [0x331b, 1, 3 + 0x514, 2 + 0x506]
        );
        assert_eq!(
            ids(0x5a, 1, value(0x5a, 0x13)),
            [200 + 0x50fa0, 1, 3 + 0x514, 2 + 0x506]
        );
        assert!(ids(0x5a, -1, value(0x5a, 0x40)).is_empty());
        // Installations and loot by page; 100 and up write nothing.
        assert_eq!(ids(0x49, 3, value(0x49, 5)), [305 + 0x507d0]);
        assert_eq!(ids(0x4c, -1, value(0x4c, 5)), [5 + 0x50bb8]);
        assert!(ids(0x49, -1, value(0x49, 100)).is_empty());
        // A marker's second dword.
        let marker = FmtValue::NavMarker {
            flags: 0,
            data: [1, 0x400, 0, 0, 0],
        };
        assert_eq!(ids(0x4e, -1, marker), [0x400]);
        // A reputation instance's name is no text id: `fmt_sprintf_in`
        // writes it from `rep_instance_name`.
        assert!(ids(0x52, -1, value(0x52, 1)).is_empty());
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    /// 0x50 "Hail, %R0.", 0x51 "Ace %s0", 0x52 "Juni".
    fn hail_catalogs() -> neuron_core::catalog::TextCatalogs {
        let mut catalog = neuron_core::catalog::TextCatalog::new();
        for (ids, text) in [(0x50_u16, "Hail, %R0."), (0x51, "Ace %s0"), (0x52, "Juni")] {
            catalog.add_string(ids, wide(text)).unwrap();
        }
        let mut catalogs = neuron_core::catalog::TextCatalogs::new();
        catalogs.register(Some(catalog));
        catalogs
    }

    /// Instance 5 named "Kira"; instance 6 with no display name and the
    /// second name "Ace %s0" of "Juni".
    fn named_vibes() -> game_sim::data::vibe::Vibes {
        use game_sim::data::vibe::{VibeDb, VibeMode, Vibes};
        let mut vibes = Vibes::new(VibeDb::default(), VibeMode::SinglePlayer);
        vibes.alloc(5);
        vibes.set_name(
            5,
            &FmtStr::new(0x40),
            &FmtStr::default(),
            Some(&wide("Kira")),
        );
        let mut second = FmtStr::new(0x51);
        second.append_string(0x52);
        vibes.alloc(6);
        vibes.set_name(6, &FmtStr::new(0x40), &second, None);
        vibes
    }

    #[test]
    fn a_reputation_instance_writes_its_name_or_its_second_names_text() {
        let catalogs = hail_catalogs();
        let mut vibes = named_vibes();
        let store = std::cell::RefCell::new(&mut vibes);
        let names = |_: u16, _: u32| None;
        let hail = |id: i32| {
            let mut text = FmtStr::new(0x50);
            text.append_rep_instance(id);
            fmt_sprintf_in(
                Some(&catalogs),
                &names,
                &|r| rep_instance_name_in(&store, Some(&catalogs), &names, r),
                &text,
                0x100,
            )
        };
        assert_eq!(hail(5), wide("Hail, Kira."));
        // The empty display name rebuilt from the second name, then kept
        // (`Vibe::SetName`).
        assert_eq!(hail(6), wide("Hail, Ace Juni."));
        assert_eq!(store.borrow_mut().name(6).unwrap().2, wide("Ace Juni"));
        // An unknown instance writes nothing.
        assert_eq!(hail(7), wide("Hail, ."));
    }

    #[test]
    fn the_services_answer_from_the_clients_table_and_keep_the_rebuilt_names() {
        use crate::client_services::{ClientServiceState, ClientServices, RepNameTable};
        let catalogs = hail_catalogs();
        let mut vibes = named_vibes();
        let store = std::cell::RefCell::new(&mut vibes);
        let table = RepNameTable::from_vibes(&store, &|second| {
            fmt_sprintf_in(Some(&catalogs), &|_, _| None, &|_| None, second, 0x18)
        });
        let state = std::rc::Rc::new(std::cell::RefCell::new(ClientServiceState {
            rep_names: Some(std::rc::Rc::new(table)),
            ..ClientServiceState::default()
        }));
        let mut ui = Ui::new(Surface::new(1024, 768));
        ui.catalogs = Some(std::rc::Rc::new(catalogs));
        ui.services = Box::new(ClientServices {
            inner: Box::new(Names::default()),
            state: state.clone(),
        });
        let mut text = FmtStr::new(0x50);
        text.append_rep_instance(6);
        assert_eq!(fmt_sprintf(&ui, &text, 0x100), wide("Hail, Ace Juni."));
        let mut text = FmtStr::new(0x50);
        text.append_rep_instance(5);
        assert_eq!(fmt_sprintf(&ui, &text, 0x100), wide("Hail, Kira."));
        // Only the rebuilt name is kept for the client to store.
        assert_eq!(state.borrow().rep_name_writes, [6]);
        // The store is unchanged until the client applies it.
        assert!(store.borrow_mut().name(6).unwrap().2.is_empty());
    }

    #[test]
    fn the_reveal_marks_the_named_places() {
        let (mut ui, revealed) = ui();
        let mut text = FmtStr::new(0x50);
        text.append_system(7);
        text.append_base(8);
        text.append_good(9);
        text.append_zone_id(70);
        reveal(&mut ui, &text);
        // The good and the unknown zone are not marked.
        assert_eq!(*revealed.borrow(), [0x50, 0x100, 0x200]);
    }
}
