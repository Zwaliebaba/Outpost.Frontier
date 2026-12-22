//! What the menu's pages share (`intro_page_util.h`): the widgets' flags,
//! the rich-text windows under them, the lists and the images they load.

use std::rc::Rc;

use neuron_client::text::layout::device::DeviceTrc;
use neuron_client::text::rdl::{RdlNode, RenderDisplayList, RichImage, load_ids};
use neuron_client::ui::controls::fast_table::UiFastTable;
use neuron_client::ui::controls::rich_text_win::BaseRichTextWin;
use neuron_client::ui::controls::ui_rich_text::{UiRichTextWin, UiTextMsgButton};
use neuron_client::ui::tree::{ACTIVE, NodeId, Ui, VISIBLE};

pub(super) fn hide(ui: &mut Ui, id: NodeId) {
    if let Some(n) = ui.node_mut(id) {
        n.flags &= !(ACTIVE | VISIBLE);
    }
}

pub(super) fn show(ui: &mut Ui, id: NodeId) {
    if let Some(n) = ui.node_mut(id) {
        n.flags |= ACTIVE | VISIBLE;
    }
}

/// `f` on the rich-text window under a page widget.
pub(super) fn window(ui: &mut Ui, id: NodeId, f: impl FnOnce(&mut BaseRichTextWin)) {
    if let Some(b) = ui.widget_mut::<UiTextMsgButton>(id) {
        f(&mut b.win.base);
    } else if let Some(t) = ui.widget_mut::<UiFastTable>(id) {
        f(&mut t.base);
    } else if let Some(w) = ui.widget_mut::<UiRichTextWin>(id) {
        f(&mut w.win.base);
    }
}

/// `UITextMsgButton +0x498`.
pub(super) fn set_interactive(ui: &mut Ui, id: NodeId, on: bool) {
    if let Some(b) = ui.widget_mut::<UiTextMsgButton>(id) {
        b.interactive = on;
    }
}

/// `f` on a page's table.
pub(super) fn table<R>(
    ui: &mut Ui,
    id: NodeId,
    f: impl FnOnce(&mut UiFastTable) -> R,
) -> Option<R> {
    ui.widget_mut::<UiFastTable>(id).map(f)
}

/// The window's content replaced by `nodes`.
pub(super) fn set_content(ui: &mut Ui, id: NodeId, nodes: &[RdlNode]) {
    if let Some(w) = ui.widget_mut::<UiRichTextWin>(id) {
        w.win.clear_content();
        for node in nodes {
            w.win.append_node(node);
        }
    }
}

/// `LoadIds`, and `LoadIdsCut` when `cut`.
pub(super) fn ids_list(ui: &Ui, ids: u32, cut: bool) -> Rc<RenderDisplayList> {
    let mut list = RenderDisplayList::new();
    if let Some(c) = ui.catalogs.as_deref()
        && load_ids(&mut list, c, ids)
        && cut
    {
        list.remove_last_paragraph();
    }
    Rc::new(list)
}

pub(super) fn text(text: &str) -> RdlNode {
    RdlNode::Text(text.encode_utf16().collect())
}

pub(super) fn count(n: usize) -> f32 {
    #[allow(clippy::cast_precision_loss)]
    let n = n as f32;
    n
}

/// `DeviceTRC::create_image` of each file.
pub(super) fn load_images(ui: &mut Ui, files: &[&[u8]]) -> Vec<Rc<RichImage>> {
    let Some(fonts) = ui.fonts.take() else {
        return Vec::new();
    };
    let services = &mut ui.services;
    let images = files
        .iter()
        .map(|name| {
            let mut read = |path: &[u8]| services.data_file(path);
            Rc::new(DeviceTrc::create_image(&fonts.rich, name, &mut read))
        })
        .collect();
    ui.fonts = Some(fonts);
    images
}
