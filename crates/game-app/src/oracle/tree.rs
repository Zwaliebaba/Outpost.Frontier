//! The interface tree's node lines (`oracle_mode.cpp`: `FlattenFrom`,
//! `FlattenAll`, `NodeFields`), shared by `tree.jsonl`'s dumps and
//! `layout.jsonl`'s `winnode` records.
//!
//! A node's fields are its pre-order index, its parent's index, its depth,
//! the factory class name, `rtti`, the name, `flags` bits 0 to 3, whether it
//! and every ancestor are visible, the draw layer and sub-layer, the hit
//! priority, the position and the orientation; a `WinControl` adds `ctl`.
//!
//! `rtti` is the C++ type name, which decision O53 (4) leaves out of the
//! comparison: the port writes null. A `TextWin` adds `text` and `tw`, a
//! `TextControl` `text` and `tc`, found through the widgets' `text_win` and
//! `text_control` slots (the C++'s `dynamic_cast`s).
//!
//! `tree.jsonl`'s node lines ([`dump_nodes`]) and the script's `click`,
//! `clickat` and `row` targets ([`resolve_target`], [`click`],
//! [`click_at`], [`row`]) are here too.

use neuron_client::ui::controls::fast_table::UiFastTable;
use neuron_client::ui::controls::list_box::{ListBox, UiListBox};
use neuron_client::ui::message::{ButtonAction, MouseButton};
use neuron_client::ui::tree::{NodeId, UNREGISTERED, Ui, VISIBLE};

use super::json::OracleJson;

/// `kMaxTreeNodes`.
pub const MAX_NODES: usize = 100_000;
/// `kMaxTreeDepth`.
pub const MAX_DEPTH: i32 = 64;

/// One node of a flattened tree (`FNode`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlatNode {
    pub id: NodeId,
    /// The parent's index in the flattened list, -1 for a root.
    pub parent: i32,
    pub depth: i32,
    /// Its own and every ancestor's visible bit.
    pub visible: bool,
}

fn flatten_into(
    ui: &Ui,
    id: NodeId,
    parent: i32,
    depth: i32,
    parent_visible: bool,
    out: &mut Vec<FlatNode>,
) {
    let Some(node) = ui.node(id) else { return };
    if out.len() >= MAX_NODES || depth > MAX_DEPTH {
        return;
    }
    let visible = parent_visible && node.is(VISIBLE);
    let this = i32::try_from(out.len()).unwrap_or(i32::MAX);
    out.push(FlatNode {
        id,
        parent,
        depth,
        visible,
    });
    for &child in node.children() {
        if out.len() >= MAX_NODES {
            return;
        }
        flatten_into(ui, child, this, depth + 1, visible, out);
    }
}

/// `FlattenFrom(root, -1, 0, true)`: the subtree of `root` in pre-order.
#[must_use]
pub fn flatten_from(ui: &Ui, root: NodeId) -> Vec<FlatNode> {
    let mut out = Vec::new();
    flatten_into(ui, root, -1, 0, true, &mut out);
    out
}

/// `FlattenAll`: every registered root without a parent and not marked
/// unregistered, in registry order, each with its subtree.
#[must_use]
pub fn flatten_all(ui: &Ui) -> Vec<FlatNode> {
    let mut out = Vec::new();
    for id in ui.registered() {
        let Some(node) = ui.node(id) else { continue };
        if node.parent().is_some() || node.is(UNREGISTERED) {
            continue;
        }
        flatten_into(ui, id, -1, 0, true, &mut out);
    }
    out
}

fn floats(j: &mut OracleJson, name: &str, values: &[f32]) {
    j.begin_array(name);
    for &v in values {
        j.item_float(v);
    }
    j.end_array();
}

/// `NodeFields`: the fields of node `index`, after the caller's own keys.
pub fn node_fields(j: &mut OracleJson, ui: &Ui, flat: &FlatNode, index: i32) {
    let Some(node) = ui.node(flat.id) else { return };
    j.int("i", index).int("p", flat.parent).int("d", flat.depth);
    match node.class_name {
        Some(class) => j.str("class", class),
        None => j.null("class"),
    };
    j.null("rtti")
        .str_bytes("name", node.name())
        .uint("flags", u32::from(node.flags & 0x0f))
        .bool("vis", flat.visible)
        .uint("layer", node.draw_layer)
        .int("sub", node.draw_sub_layer)
        .int("hit", node.hit_priority);
    let p = node.position;
    floats(j, "pos", &[p.x, p.y, p.z]);
    let m = node.orientation.m;
    floats(
        j,
        "orient",
        &[
            m[0][0], m[0][1], m[0][2], m[1][0], m[1][1], m[1][2], m[2][0], m[2][1], m[2][2],
        ],
    );
    if let Some(c) = ui.win_control(flat.id) {
        j.begin_object("ctl");
        floats(j, "offset", &[c.offset.x, c.offset.y, c.offset.z]);
        floats(
            j,
            "half",
            &[c.half_extents.x, c.half_extents.y, c.half_extents.z],
        );
        floats(
            j,
            "hitoff",
            &[c.hit_offset.x, c.hit_offset.y, c.hit_offset.z],
        );
        j.int("tooltip", c.tooltip_ids)
            .str_bytes("mesh", &c.mesh_path)
            .str_bytes("hp", &c.hardpoint)
            .uint("nz", u32::from(c.no_z_enable))
            .end_object();
    }
    let widget = node.widget();
    if let Some(t) = widget.and_then(|w| w.text_win()) {
        wide(j, "text", t.text.text());
        j.begin_object("tw")
            .float("scale", t.text_scale)
            .float("w", t.width)
            .float("h", t.height)
            .end_object();
    } else if let Some(t) = widget.and_then(|w| w.text_control()) {
        wide(j, "text", t.text.text());
        j.begin_object("tc")
            .float("w", t.width)
            .float("h", t.height)
            .end_object();
    }
}

fn wide(j: &mut OracleJson, name: &str, text: Option<&[u16]>) {
    match text {
        Some(t) => j.wstr(name, t),
        None => j.null(name),
    };
}

/// The text a `TextWin` or `TextControl` shows (`NodeText`), or `None`.
#[must_use]
pub fn node_text(ui: &Ui, id: NodeId) -> Option<&[u16]> {
    let w = ui.node(id)?.widget()?;
    if let Some(t) = w.text_win() {
        return t.text.text();
    }
    w.text_control()?.text.text()
}

/// `CaptionEquals`: the text equals the caption, ASCII case ignored; a
/// unit beyond ASCII never matches.
#[must_use]
pub fn caption_equals(text: Option<&[u16]>, caption: &str) -> bool {
    let Some(text) = text else {
        return false;
    };
    let caption = caption.as_bytes();
    let end = text.iter().position(|&u| u == 0).unwrap_or(text.len());
    let text = &text[..end];
    text.len() == caption.len()
        && text
            .iter()
            .zip(caption)
            .all(|(&u, &c)| u <= 0x7f && u8::try_from(u).is_ok_and(|b| b.eq_ignore_ascii_case(&c)))
}

/// `ResolveTarget(spec)`: `#<n>` is node n of the tree flattened now; else
/// the first node whose name (ASCII case ignored) or, after `text:`, whose
/// caption matches, visible ones first.
///
/// # Errors
///
/// The note: "no such node" or "not found".
pub fn resolve_target(ui: &Ui, spec: &str) -> Result<NodeId, String> {
    let nodes = flatten_all(ui);
    if let Some(n) = spec.strip_prefix('#') {
        return super::script::parse_unsigned(n)
            .and_then(|i| nodes.get(usize::try_from(i).ok()?))
            .map(|n| n.id)
            .ok_or_else(|| "no such node".to_string());
    }
    let caption = spec.strip_prefix("text:");
    let mut fallback = None;
    for node in &nodes {
        let matched = match caption {
            Some(c) => caption_equals(node_text(ui, node.id), c),
            None => ui
                .node(node.id)
                .is_some_and(|n| n.name().eq_ignore_ascii_case(spec.as_bytes())),
        };
        if !matched {
            continue;
        }
        if node.visible {
            return Ok(node.id);
        }
        fallback.get_or_insert(node.id);
    }
    fallback.ok_or_else(|| "not found".to_string())
}

/// Whether the target of a `waitfor` line is there and shown, itself and
/// all it lies in (the port's only).
#[must_use]
pub fn shown(ui: &Ui, spec: &str) -> bool {
    resolve_target(ui, spec).is_ok_and(|id| {
        let nodes = flatten_all(ui);
        nodes.iter().any(|n| n.id == id && n.visible)
    })
}

/// `DoClick(spec)`: a left press `{-1, 2}` and release `{-1, 1}` straight
/// to the target's slot 19; the note says which it took.
///
/// # Errors
///
/// The note of [`resolve_target`].
pub fn click(ui: &mut Ui, spec: &str) -> Result<String, String> {
    let target = resolve_target(ui, spec)?;
    let press = ui.mouse_event(target, MouseButton::LEFT_DOWN);
    let release = ui.mouse_event(
        target,
        MouseButton {
            index: 0,
            action: ButtonAction::Up,
        },
    );
    Ok(format!(
        "press={} release={}",
        u8::from(press),
        u8::from(release)
    ))
}

/// The pixel of the target control's hit box: its position, offset and hit
/// offset in `f64`, into the interface camera's frame through the
/// transpose of its orientation and projected, rounded half up.
///
/// # Errors
///
/// The note of [`resolve_target`], or "not a control", or "behind the
/// camera".
pub fn aim_at(ui: &Ui, spec: &str) -> Result<(i32, i32), String> {
    let target = resolve_target(ui, spec)?;
    let position = ui
        .node(target)
        .map_or_else(Default::default, |n| n.position);
    let Some(control) = ui.win_control(target) else {
        return Err("not a control".into());
    };
    let p = [
        f64::from(position.x) + f64::from(control.offset.x) + f64::from(control.hit_offset.x),
        f64::from(position.y) + f64::from(control.offset.y) + f64::from(control.hit_offset.y),
        f64::from(position.z) + f64::from(control.offset.z) + f64::from(control.hit_offset.z),
    ];
    pixel_of(ui, target, p)
}

/// The pixel at which a point of a node is drawn, with the shift of the
/// node's window on a wide surface.
///
/// # Errors
///
/// "behind the camera".
pub fn pixel_of(ui: &Ui, node: NodeId, p: [f64; 3]) -> Result<(i32, i32), String> {
    let cam = &ui.camera;
    let m = cam.world.m;
    let l: [f64; 3] = std::array::from_fn(|axis| {
        f64::from(m[0][axis]) * p[0] + f64::from(m[1][axis]) * p[1] + f64::from(m[2][axis]) * p[2]
    });
    if l[2] >= 0.0 || l[2].is_nan() {
        return Err("behind the camera".into());
    }
    // A window at the edge of a wide surface has all its points moved by the
    // same pixels.
    let x = f64::from(cam.screen_center_x)
        + l[0] * f64::from(cam.x_scale) / -l[2]
        + f64::from(ui.shift_pixels_for(node));
    let y = f64::from(cam.screen_center_y) + l[1] * f64::from(cam.y_scale) / -l[2];
    // `static_cast<int>(X + 0.5)`: truncation toward zero.
    Ok((
        neuron_core::num::trunc_to_i32(x + 0.5),
        neuron_core::num::trunc_to_i32(y + 0.5),
    ))
}

/// `DoClickAt(spec)`: the software cursor put over the target control
/// ([`aim_at`]), then [`click`]'s press and release; the
/// note adds the cursor. `SetClientSoftwareCursor` sets the one cursor the
/// C++ has: here the interface's (`ui.cursor`) and, through
/// `set_software_cursor`, the window's mouse, which the frame draws, both
/// before the click and kept if the click fails.
///
/// # Errors
///
/// The note of [`aim_at`].
pub fn click_at(
    ui: &mut Ui,
    spec: &str,
    set_software_cursor: &mut dyn FnMut((i32, i32)),
) -> Result<String, String> {
    let cursor = aim_at(ui, spec)?;
    ui.cursor = cursor;
    set_software_cursor(cursor);
    let note = click(ui, spec)?;
    Ok(format!("{note} cursor={},{}", cursor.0, cursor.1))
}

/// The `ListBox` part of a node's widget (the C++'s `dynamic_cast` to
/// `ListBox`, which a `UIListBox` is too).
fn list_box(ui: &mut Ui, id: NodeId) -> Option<&mut ListBox> {
    if ui.widget::<ListBox>(id).is_some() {
        return ui.widget_mut::<ListBox>(id);
    }
    ui.widget_mut::<UiListBox>(id).map(|l| &mut l.list)
}

/// `DoRow(rest)`: `<target> <index>`; the list's hover row set to the
/// index, then a left press `{-1, 2}` to the list; the note gives the
/// press's answer and the selected row. The port's addition (G6.2): a
/// `UIFastTable`'s row (the server page's and the character page's), selected
/// as a press on it does; its hovered row needs a mouse move, which a script
/// does not make.
///
/// # Errors
///
/// The usage, the note of [`resolve_target`], or "not a list box".
pub fn row(ui: &mut Ui, rest: &str) -> Result<String, String> {
    let (spec, index) = super::script::first_word(rest);
    let usage = || "usage: row <target> <index>".to_string();
    let index = super::script::parse_unsigned(index).ok_or_else(usage)?;
    let target = resolve_target(ui, spec)?;
    let mut selected = None;
    ui.with_widget(target, (), |w, ui| {
        if let Some(t) = w.as_any_mut().downcast_mut::<UiFastTable>() {
            selected = Some(t.select_row(ui, target, index));
        }
    });
    match selected {
        Some(true) => return Ok("selected".into()),
        Some(false) => return Err("not selectable".into()),
        None => {}
    }
    let Some(list) = list_box(ui, target) else {
        return Err("not a list box".into());
    };
    list.hover_index = index.cast_signed();
    let press = ui.mouse_event(target, MouseButton::LEFT_DOWN);
    let selected = list_box(ui, target).map_or(-1, |l| l.selected_index);
    Ok(format!("press={} selected={selected}", u8::from(press)))
}

/// What a tree dump hands the script: the node lines and the root count.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TreeDump {
    pub roots: u32,
    /// One line per node: `dump`, then `NodeFields`.
    pub nodes: Vec<String>,
    /// `WriteButtons`' buttons: every `ButtonControl` node's state, in the
    /// nodes' order (D2034).
    pub buttons: Vec<ButtonState>,
}

/// A button's state at a dump (`WriteButtons`' `button` record): its node
/// index and name, `+0x330` and `+0x331`, the spin, blink, blink phase,
/// montage mode, colour and glow bytes, and a toggle's state.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ButtonState {
    pub index: i32,
    pub name: Vec<u8>,
    pub bits: u8,
    pub bits2: u8,
    pub spin: bool,
    pub blink: bool,
    pub phase: bool,
    pub montage: u8,
    pub colour: bool,
    pub glow: bool,
    pub toggle: Option<i32>,
}

/// The `button` record's fields after its head and `dump`.
pub fn button_fields(j: &mut OracleJson, b: &ButtonState) {
    j.int("i", b.index)
        .str_bytes("name", &b.name)
        .uint("bits", u32::from(b.bits))
        .uint("bits2", u32::from(b.bits2))
        .bool("spin", b.spin)
        .bool("blink", b.blink)
        .bool("phase", b.phase)
        .uint("montage", u32::from(b.montage))
        .bool("colour", b.colour)
        .bool("glow", b.glow);
    match b.toggle {
        Some(state) => j.int("toggle", state),
        None => j.null("toggle"),
    };
}

/// `WriteTree`'s node lines for dump `dump`.
#[must_use]
pub fn dump_nodes(ui: &Ui, dump: u32) -> TreeDump {
    let nodes = flatten_all(ui);
    let roots = nodes.iter().filter(|n| n.parent < 0).count();
    TreeDump {
        roots: u32::try_from(roots).unwrap_or(u32::MAX),
        nodes: nodes
            .iter()
            .enumerate()
            .map(|(i, node)| {
                let mut j = OracleJson::new();
                j.uint("dump", dump);
                node_fields(&mut j, ui, node, i32::try_from(i).unwrap_or(i32::MAX));
                j.finish()
            })
            .collect(),
        buttons: nodes
            .iter()
            .enumerate()
            .filter_map(|(i, node)| {
                let b = ui.node(node.id)?.widget()?.button_control()?;
                Some(ButtonState {
                    index: i32::try_from(i).unwrap_or(i32::MAX),
                    name: ui.node(node.id)?.name().to_vec(),
                    bits: b.bits,
                    bits2: b.bits2,
                    spin: b.spin,
                    blink: b.blink,
                    phase: b.blink_phase,
                    montage: b.montage_mode,
                    colour: b.use_colour,
                    glow: b.glow,
                    toggle: b.toggle.as_ref().map(|t| t.state),
                })
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests;
