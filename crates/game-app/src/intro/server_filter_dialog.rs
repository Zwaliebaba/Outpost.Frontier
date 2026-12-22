//! The server page's filter box (`server_filter_dialog.cpp`, the factory
//! class "ServerFilterDialog"): five criteria, each a toggle with its
//! label, the first with the greatest ping in an edit box, an OK button
//! and the X box. It captures the mouse over the page and edits the page's
//! filter live; the X box and Escape put the filter back as it was.
//!
//! The port: `Create`, `FServerFilterDialogRow::Build`, `ReadControls`,
//! `WriteControls`, `MouseEvent`, `KeyEvent`, `Slot23` and `SetProperty`.
//! `ServerFilterDialogRun` pumps frames until the box is gone; here the
//! client's own frames go on and the page looks at the box in its update
//! ([`super::server_select`]): it takes the choice, and deletes the box
//! once it has closed (D1311).

use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use neuron_client::text::rdl::{Justify, RdlNode, RenderDisplayList, load_ids};
use neuron_client::ui::children::{
    ButtonInit, StaticInit, WireButtonInit, create_button_control, create_rich_text_win,
    create_rich_text_wire_button_control, create_static_control, create_toggle_button_control,
};
use neuron_client::ui::control::{WinControl, base};
use neuron_client::ui::controls::rich_text_edit::RichTextEditWin;
use neuron_client::ui::controls::rich_text_win::RichTextWin;
use neuron_client::ui::factory::Factory;
use neuron_client::ui::message::{KeyMods, MouseButton};
use neuron_client::ui::pulse::HUD_CHROME_RGBA;
use neuron_client::ui::tree::{ChildMessage, DrawHost, NodeId, Payload, Property, Ui, Widget};
use neuron_core::math::Vector;
use neuron_core::msvcrt::wtoi;

use super::type_select::PACKED_VERSION;
use crate::address_book::ServerFilter;

/// The factory class and the window's name.
pub const CLASS: &[u8] = b"ServerFilterDialog";
const CLASS_NAME: &str = "ServerFilterDialog";

const CHECK_MESH: &[u8] = b"Interface\\NeuroNet\\Inventory\\check.3db";
const CHECK_ALT_MESH: &[u8] = b"Interface\\NeuroNet\\Inventory\\repairblackbox.3db";
const CHECK_SOUND: &[u8] = b"ui_shipview_select";
const BACK_PLANE_MESH: &[u8] = b"Interface\\NeuroNet\\MISC_bigblackplane.3db";
const BACKGROUND_MESH: &[u8] = b"Interface\\intro\\objects\\MULTI_attentionreq'd.cmp";
const CANCEL_MESH: &[u8] = b"Interface\\NeuroNet\\Inventory\\X.3db";
const SELECT_SOUND: &[u8] = b"ui_select_item";

const TITLE_IDS: u32 = 0x6_0079;
const TITLE_STYLES: [u16; 2] = [0x9ca4, 0x1df5];
const LABEL_STYLE: u16 = 0x5724;
const EDIT_STYLE: u16 = 0x9ca4;
const KEY_ESCAPE: u32 = 0x1b;

/// One row's description (`FServerFilterRowDesc`).
struct Row {
    y: f32,
    label_ids: u32,
    tooltip: i32,
}

/// `G_ServerFilterRows`: the greatest ping, a known login, the client's
/// version, no password, on the LAN. Only the first has an edit box.
const ROWS: [Row; 5] = [
    Row {
        y: 0.12,
        label_ids: 0x6_0078,
        tooltip: 0x1b58,
    },
    Row {
        y: 0.06,
        label_ids: 0x6_0074,
        tooltip: 0x1b59,
    },
    Row {
        y: 0.0,
        label_ids: 0x6_0073,
        tooltip: 0x1b5a,
    },
    Row {
        y: -0.06,
        label_ids: 0x6_0077,
        tooltip: 0x1b5c,
    },
    Row {
        y: -0.12,
        label_ids: 0x6_0075,
        tooltip: 0x1b5d,
    },
];
const CHECK_X: f32 = -0.2;
const ROW_HEIGHT: f32 = 0.03;
/// The edit box's x in the first row.
const PING_X: f32 = 0.12;

/// The number in the rows' names, raised by every row made.
static ROW_COUNTER: AtomicU32 = AtomicU32::new(1);

/// The page's filter as the box edits it: the criteria, and the greatest
/// ping, which stays while its criterion is off.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FilterChoice {
    pub filter: ServerFilter,
    pub ping_max: u32,
}

impl Default for FilterChoice {
    fn default() -> Self {
        Self {
            filter: ServerFilter::default(),
            ping_max: 1000,
        }
    }
}

/// `FServerFilterDialogRow`.
#[derive(Clone, Copy, Debug, Default)]
pub struct RowControls {
    pub check: Option<NodeId>,
    pub label: Option<NodeId>,
    /// The first row's only.
    pub data: Option<NodeId>,
}

/// `ServerFilterDialog`.
#[derive(Debug, Default)]
pub struct ServerFilterDialog {
    pub control: WinControl,
    /// `+0x32c` "FilterOk".
    pub ok: Option<NodeId>,
    /// `+0x330` "FilterCancel".
    pub cancel: Option<NodeId>,
    /// `+0x338`.
    pub rows: [RowControls; 5],
    /// `*Target`.
    pub choice: FilterChoice,
    /// `+0x378`: the choice the box was opened with.
    pub backup: FilterChoice,
    /// The box has closed; the page deletes it.
    pub closed: bool,
}

/// `a + b` in the FPU, stored as a float.
fn sum(a: f64, b: f32) -> f32 {
    #[allow(clippy::cast_possible_truncation)]
    let sum = (a + f64::from(b)) as f32;
    sum
}

/// `offset` from the dialog's own.
fn placed(dialog: Vector, x: f32, y: f64) -> Vector {
    Vector::new(sum(f64::from(x), dialog.x), sum(y, dialog.y), dialog.z)
}

/// `nodes`, then the ids' text, as the window's content.
fn set_caption(ui: &mut Ui, id: Option<NodeId>, styles: &[u16], ids: u32) {
    let mut text = RenderDisplayList::new();
    if let Some(c) = ui.catalogs.as_deref() {
        let _ = load_ids(&mut text, c, ids);
    }
    if let Some(w) = id.and_then(|id| ui.widget_mut::<RichTextWin>(id)) {
        w.clear_content();
        for &style in styles {
            w.append_node(&RdlNode::Style(style));
        }
        w.append_content(&text);
    }
}

impl RowControls {
    /// `Build`: the toggle, its label and, with `edit`, the edit box.
    fn build(ui: &mut Ui, id: NodeId, offset: Vector, row: &Row, edit: bool) -> Self {
        let n = ROW_COUNTER.fetch_add(1, Ordering::Relaxed);
        let check = create_toggle_button_control(
            ui,
            id,
            format!("FilterCheck{n}").as_bytes(),
            Some(CHECK_MESH),
            &ButtonInit {
                mesh2: Some(CHECK_ALT_MESH),
                sound: Some(CHECK_SOUND),
                position: Vector::new(CHECK_X, row.y, 0.0),
                half_extents: Vector::new(0.012, 0.012, 0.0),
                tooltip: row.tooltip,
                tooltip2: row.tooltip,
                ..ButtonInit::default()
            },
        );
        if let Some(check) = check {
            ui.property(check, Property::Other(0x35, 1, 0));
        }

        let text_y = f64::from(ROW_HEIGHT) * 0.5 + f64::from(row.y);
        let label_x = sum(f64::from(CHECK_X), ROW_HEIGHT);
        let label = create_rich_text_win(
            ui,
            id,
            format!("FilterLabel{n}").as_bytes(),
            if edit { 0.28 } else { 0.38 },
            ROW_HEIGHT,
            placed(offset, label_x, text_y),
            false,
        );
        set_caption(ui, label, &[LABEL_STYLE], row.label_ids);
        if let Some(w) = label.and_then(|l| ui.widget_mut::<RichTextWin>(l)) {
            w.base.hover.ids_alt = row.tooltip;
            w.base.tooltip_enabled = true;
            w.base.set_align_mode(2);
        }

        let data = if edit {
            ui.create_by_class(
                Some(format!("FilterData{n}").as_bytes()),
                b"RichTextEditWin",
                Some(id),
                &mut Payload::None,
            )
        } else {
            None
        };
        if let Some(data) = data {
            with_edit(ui, data, |e, ui| {
                let window = &mut e.win.base;
                window.set_attach_offset(ui, data, placed(offset, PING_X, text_y));
                window.set_norm_size_in(ui, data, 0.1, ROW_HEIGHT);
                e.set_fixed_style(true);
                e.set_ime_enabled(ui, data, false);
                Rc::make_mut(&mut e.fixed_style_list).push(RdlNode::Style(EDIT_STYLE));
                let prefix = Rc::make_mut(&mut e.prefix);
                prefix.push(RdlNode::Justify(Justify::Center));
                prefix.push(RdlNode::Text(vec![u16::from(b' ')]));
                e.set_max_length(4);
                e.win.base.draw_frame = true;
                e.win.base.frame_color = HUD_CHROME_RGBA;
                e.win.base.set_align_mode(2);
            });
        }
        Self { check, label, data }
    }
}

fn with_edit(ui: &mut Ui, id: NodeId, f: impl FnOnce(&mut RichTextEditWin, &mut Ui)) {
    ui.with_widget(id, (), |w, ui| {
        if let Some(e) = w.as_any_mut().downcast_mut::<RichTextEditWin>() {
            f(e, ui);
        }
    });
}

impl ServerFilterDialog {
    /// The controls `Create` makes under the dialog.
    fn build(ui: &mut Ui, id: NodeId, offset: Vector) -> Self {
        let mut made = Self::default();
        let background = StaticInit {
            offset: Vector::new(offset.x, offset.y, sum(f64::from(offset.z), 0.01)),
            no_wire_render: true,
            no_coloring: true,
            no_clear_render: true,
            ..StaticInit::default()
        };
        let _ = create_static_control(ui, id, b"Filter_BG", Some(BACKGROUND_MESH), &background);

        let title = create_rich_text_win(
            ui,
            id,
            b"FilterTitle",
            0.3,
            0.04,
            placed(offset, -0.15, f64::from(0.19_f32)),
            false,
        );
        set_caption(ui, title, &TITLE_STYLES, TITLE_IDS);

        made.cancel = create_button_control(
            ui,
            id,
            b"FilterCancel",
            Some(CANCEL_MESH),
            &ButtonInit {
                sound: Some(SELECT_SOUND),
                position: Vector::new(0.225, 0.175, -1.0),
                half_extents: Vector::new(0.02, 0.02, 0.0),
                tooltip: 0x409,
                ..ButtonInit::default()
            },
        );
        made.ok = create_rich_text_wire_button_control(
            ui,
            id,
            b"FilterOk",
            &WireButtonInit {
                sound: Some(SELECT_SOUND),
                position: Vector::new(0.0, -0.17, -1.0),
                half_extents: Vector::new(0.05, 0.017, 0.0),
                tooltip: 0xbdb,
                caption_ids: 0x411,
                ..WireButtonInit::default()
            },
        );
        for (at, row) in ROWS.iter().enumerate() {
            made.rows[at] = RowControls::build(ui, id, offset, row, at == 0);
        }
        made
    }

    /// `ReadControls`: the toggles (state 0 is on) and the ping box. `told`
    /// is a toggle at work, which tells its new state itself.
    fn read_controls(&mut self, ui: &mut Ui, told: Option<(NodeId, i32)>) {
        let mut on = [false; 5];
        for (on, row) in on.iter_mut().zip(&self.rows) {
            let mut state = 0;
            match (row.check, told) {
                (Some(check), Some((from, value))) if check == from => state = value,
                (Some(check), _) => {
                    ui.property(check, Property::GetToggleState(&mut state));
                }
                (None, _) => {}
            }
            *on = state == 0;
        }
        let text = self.rows[0]
            .data
            .and_then(|d| ui.widget::<RichTextEditWin>(d))
            .map_or_else(Vec::new, |e| e.get_text(0x10).0);
        self.choice.ping_max = wtoi(&text).cast_unsigned();
        let filter = &mut self.choice.filter;
        filter.ping = on[0].then_some((0, self.choice.ping_max));
        filter.known = on[1].then_some(true);
        filter.version = on[2].then_some((PACKED_VERSION, PACKED_VERSION));
        filter.password = on[3].then_some(false);
        filter.listed = on[4].then_some(true);
    }

    /// `WriteControls`.
    fn write_controls(&self, ui: &mut Ui) {
        let filter = &self.choice.filter;
        let on = [
            filter.ping.is_some(),
            filter.known.is_some(),
            filter.version.is_some(),
            filter.password.is_some(),
            filter.listed.is_some(),
        ];
        for (on, row) in on.into_iter().zip(&self.rows) {
            if let Some(check) = row.check {
                ui.property(check, Property::Other(0x30, usize::from(on), 0));
            }
        }
        let text: Vec<u16> = self.choice.ping_max.to_string().encode_utf16().collect();
        if let Some(data) = self.rows[0].data {
            with_edit(ui, data, |e, _| e.set_text(&text, None));
        }
    }

    /// `Close`: the mouse released; the page deletes the box.
    fn close(&mut self, ui: &mut Ui, id: NodeId) {
        base::release_mouse(ui, id, &mut self.control);
        self.closed = true;
    }

    /// The cancel paths: the filter put back, the box closed.
    fn dismiss(&mut self, ui: &mut Ui, id: NodeId) {
        self.choice = self.backup.clone();
        self.close(ui, id);
    }
}

impl Widget for ServerFilterDialog {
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
    /// `Create`: the black plane at z -1, the controls over it, the choice
    /// shown, the mouse captured and the ping box activated.
    /// (`ServerFilterDialogRun` then sends 0x42, which `WinControl` does not
    /// handle.)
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
        self.control.offset.z = -1.0;
        base::set_mesh(ui, id, &mut self.control, BACK_PLANE_MESH, b"");
        let offset = self.control.offset;
        let mut made = Self::default();
        ui.lend(id, self, |ui| made = Self::build(ui, id, offset));
        self.ok = made.ok;
        self.cancel = made.cancel;
        self.rows = made.rows;
        self.backup = self.choice.clone();
        self.write_controls(ui);
        base::capture_mouse(ui, id, &mut self.control);
        if let Some(data) = self.rows[0].data {
            with_edit(ui, data, |e, ui| e.activate(ui, data));
        }
        true
    }
    fn destroy(&mut self, ui: &mut Ui, id: NodeId) {
        base::destroy(ui, id, &mut self.control);
    }
    fn on_delete(&mut self, ui: &mut Ui, id: NodeId) {
        base::on_delete(ui, id, &mut self.control);
    }
    fn draw(&mut self, ui: &mut Ui, id: NodeId, host: &mut dyn DrawHost) {
        base::draw(ui, id, &self.control, host);
    }
    /// `MouseEvent`: a button going down drops the ping box's focus, which
    /// it takes again under the mouse or with the mouse on its label. Every
    /// event is taken.
    fn mouse_event(&mut self, ui: &mut Ui, _id: NodeId, event: MouseButton) -> bool {
        if event.field1() == 2
            && let Some(data) = self.rows[0].data
        {
            with_edit(ui, data, |e, ui| e.deactivate(ui, data, false));
            let ray = ui.mouse_ray();
            let mut hit = |id: NodeId| ui.with_widget(id, false, |w, ui| w.hit_test(ui, id, ray));
            if hit(data) || self.rows[0].label.is_some_and(&mut hit) {
                with_edit(ui, data, |e, ui| e.activate(ui, data));
            }
        }
        true
    }
    /// `KeyEvent`: Escape going up (without modifier bit 1) cancels.
    fn key_event(&mut self, ui: &mut Ui, id: NodeId, key: u32, mods: &mut KeyMods) -> bool {
        if mods.0 & KeyMods::DOWN != 0 || key != KEY_ESCAPE {
            return false;
        }
        self.dismiss(ui, id);
        true
    }
    /// `Slot23`: the ping box's Enter (0xf004) drops its focus and reads
    /// the controls, its Escape (0xf003) cancels.
    fn child_message(&mut self, ui: &mut Ui, id: NodeId, message: &ChildMessage) -> bool {
        match *message {
            ChildMessage::EditEnter { from } if Some(from) == self.rows[0].data => {
                with_edit(ui, from, |e, ui| e.deactivate(ui, from, false));
                self.read_controls(ui, None);
                true
            }
            ChildMessage::EditEscape { .. } => {
                self.dismiss(ui, id);
                true
            }
            _ => false,
        }
    }
    fn broadcast(&mut self, ui: &mut Ui, id: NodeId, msg: u32, _a: u32, _b: u32) -> bool {
        base::broadcast(ui, id, self, msg)
    }
    /// `SetProperty`: OK (0x26) reads the controls and closes, the X box
    /// cancels, a toggle (0x30) reads the controls.
    fn property(&mut self, ui: &mut Ui, id: NodeId, property: Property<'_>) -> isize {
        match property {
            Property::FromChild {
                msg: 0x26, from, ..
            } if Some(from) == self.ok => {
                self.read_controls(ui, None);
                self.close(ui, id);
                0
            }
            Property::FromChild {
                msg: 0x26, from, ..
            } if Some(from) == self.cancel => {
                self.dismiss(ui, id);
                0
            }
            Property::FromChild {
                msg: 0x30,
                from,
                value,
            } => {
                self.read_controls(ui, Some((from, value)));
                0
            }
            other => base::property(ui, id, self, other),
        }
    }
}

/// `WINFACTORY<ServerFilterDialog>`.
pub fn register(factory: &mut Factory) {
    factory.register(CLASS_NAME, || Box::new(ServerFilterDialog::default()));
}

/// `ServerFilterDialogRun` up to its loop: the box over `parent`, on
/// `choice`.
pub fn open(ui: &mut Ui, parent: NodeId, choice: FilterChoice) -> Option<NodeId> {
    let dialog = ServerFilterDialog {
        choice,
        ..ServerFilterDialog::default()
    };
    let id = ui.create(
        Box::new(dialog),
        Some(CLASS_NAME),
        Some(parent),
        &mut Payload::None,
    )?;
    if let Some(n) = ui.node_mut(id) {
        n.set_name(Some(CLASS));
    }
    Some(id)
}
