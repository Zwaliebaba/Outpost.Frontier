//! The account page (`page_account_select.cpp`, menu state 6):
//! `PageAccountSelect` over `Interface\intro\PAGE_AccountSelect.page`. A
//! player without a multiplayer account gets a new key in the field
//! and accepts it, or types the key of an account made on another machine
//! (decision T16).
//!
//! The page slides in as the server page does; Select Server submits the
//! key and slides it out to the server page, Back to the main menu. The
//! account values are the caller's [`AccountStore`] (`CPlayerAccount`).

use std::cell::RefCell;
use std::rc::Rc;

use neuron_client::net::LoginName;
use neuron_client::text::rdl::{Justify, RdlNode, RenderDisplayList, load_ids};
use neuron_client::ui::controls::rich_text_edit::{RichTextEditWin, UiTextEdit};
use neuron_client::ui::controls::rich_text_win::BaseRichTextWin;
use neuron_client::ui::controls::ui_rich_text::{UiRichTextWin, UiTextMsgButton};
use neuron_client::ui::page::{MasterWin, PageDesc};
use neuron_client::ui::pulse::HUD_CHROME_RGBA;
use neuron_client::ui::tree::{
    ACTIVE, ChildMessage, DrawHost, NodeId, Payload, Property, Ui, VISIBLE, Widget,
};
use neuron_core::math::Vector;

/// The page file (`EnterMenuState` case 6).
pub const PAGE_FILE: &[u8] = b"Interface\\intro\\PAGE_AccountSelect.page";
/// The click message of the page's buttons, and Back's and Select Server's
/// commands.
pub const MSG_CLICK: u32 = 0x3004;
pub const CMD_BACK: u32 = 0x3e9;
pub const CMD_SELECT_SERVER: u32 = 0x3ea;
/// `USER_CANCEL`'s HUD event.
const EVENT_CANCEL: u32 = 0xf;
/// `ui_motion_swish`'s UI sound slot.
const SWISH_SLOT: u32 = 0x1b;
/// "invalid key" (`NnErrorRunModal`).
const IDS_BAD_KEY: u32 = 0x76a;
const EXPLAIN_IDS: u32 = 0x6_0005;
/// The port's own last paragraph of the page's explanation (D1314).
const KEEP_THE_ID: &str = "    The ID is kept on this computer only, in the file account.toml. \
     Write it down: if the file is lost and you have no copy of the ID, your characters on all \
     servers are lost with it.";
const TEXT_STYLE: u16 = 0x9ca4;
/// The key field's characters and its longest text.
const KEY_CHARS: &str = "0123456789-ABCDEF";
const KEY_LENGTH: i32 = 0x28;

/// `CPlayerAccount` as the menu and the page use it.
pub trait AccountStore {
    /// `GenerateTextKey`: a new key.
    fn generate_text_key(&mut self) -> Option<String>;
    /// `SetTextKey`: the account of `key` kept; false for a bad key.
    fn set_text_key(&mut self, key: &str) -> bool;
    /// `LoadAccount` and `VerifyAccount`: there is an account and it is
    /// whole.
    fn valid(&self) -> bool;
    /// `GetServerSignature`: the login name for a server (D1314).
    fn login_name(&self) -> LoginName;
}

/// Where the page slides out to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Leave {
    /// The main menu (`LeaveDirection` -1).
    MainMenu,
    /// The server page (1).
    Servers,
}

#[derive(Clone, Copy, Debug)]
struct Widgets {
    account_id: NodeId,
    select_server: NodeId,
    back: NodeId,
    explain: NodeId,
    account_box: NodeId,
}

/// `PageAccountSelect`.
#[derive(Default)]
pub struct PageAccountSelect {
    /// The `UIPage::MasterWin` part.
    pub master: MasterWin,
    /// `+0xb4`: the menu state next, 0 for none.
    pub result: i32,
    /// The caller's account, set before `Create`.
    pub account: Option<Rc<RefCell<dyn AccountStore>>>,
    /// `+0xb8`: -1.5 to 0 sliding in, 2 at rest, 0 to -0.9 leaving.
    pub slide_t: f64,
    leaving: Option<Leave>,
    /// The box's place.
    home: Vector,
    widgets: Option<Widgets>,
}

fn set_shown(ui: &mut Ui, id: NodeId, shown: bool) {
    if let Some(n) = ui.node_mut(id) {
        if shown {
            n.flags |= ACTIVE | VISIBLE;
        } else {
            n.flags &= !(ACTIVE | VISIBLE);
        }
    }
}

fn with_edit(ui: &mut Ui, id: NodeId, f: impl FnOnce(&mut RichTextEditWin, &mut Ui)) {
    ui.with_widget(id, (), |w, ui| {
        if let Some(e) = w.as_any_mut().downcast_mut::<UiTextEdit>() {
            f(&mut e.edit, ui);
        }
    });
}

/// `f` on the rich-text window under a page widget.
fn window(ui: &mut Ui, id: NodeId, f: impl FnOnce(&mut BaseRichTextWin)) {
    if let Some(b) = ui.widget_mut::<UiTextMsgButton>(id) {
        f(&mut b.win.base);
    } else if let Some(e) = ui.widget_mut::<UiTextEdit>(id) {
        f(&mut e.edit.win.base);
    } else if let Some(e) = ui.widget_mut::<RichTextEditWin>(id) {
        // The field while it tells the page of a key (`Ui::lend`).
        f(&mut e.win.base);
    } else if let Some(w) = ui.widget_mut::<UiRichTextWin>(id) {
        f(&mut w.win.base);
    }
}

#[allow(clippy::cast_possible_truncation)]
fn float(v: f64) -> f32 {
    v as f32
}

impl PageAccountSelect {
    fn buttons(w: &Widgets) -> [NodeId; 2] {
        [w.back, w.select_server]
    }

    fn set_tool_tips(ui: &mut Ui, w: &Widgets, on: bool) {
        for id in [w.account_id, w.select_server, w.back] {
            window(ui, id, |b| b.tooltip_enabled = on);
        }
    }

    /// Back from the left, Select Server from the right, the box from
    /// below, at the slide's place.
    fn place(&self, ui: &mut Ui, w: &Widgets, t: f64) {
        let left = Vector::new(float(t), 0.0, 0.0);
        let right = Vector::new(float(-t), 0.0, 0.0);
        ui.property(w.back, Property::Offset(left));
        ui.property(w.select_server, Property::Offset(right));
        let y = float(f64::from(self.home.y) + f64::from(float(t)));
        ui.set_position(w.account_box, Vector::new(self.home.x, y, self.home.z));
    }

    /// `BeginLeave`.
    fn begin_leave(&mut self, ui: &mut Ui, to: Leave) {
        let Some(w) = self.widgets else { return };
        self.leaving = Some(to);
        self.slide_t = 0.0;
        for id in Self::buttons(&w) {
            if let Some(b) = ui.widget_mut::<UiTextMsgButton>(id) {
                b.interactive = false;
            }
            window(ui, id, |b| b.skip_upload = true);
        }
        set_shown(ui, w.account_id, false);
        set_shown(ui, w.explain, false);
        ui.services.play_ui_sound_slot(SWISH_SLOT);
        Self::set_tool_tips(ui, &w, false);
    }

    /// `SubmitTypedKey`: the typed key in lower case; a bad one shows the
    /// error box and the page stays.
    fn submit(&mut self, ui: &mut Ui) {
        let Some(w) = self.widgets else { return };
        // The field is its bare edit box while it tells of Enter.
        let field = ui
            .widget::<UiTextEdit>(w.account_id)
            .map(|e| &e.edit)
            .or_else(|| ui.widget::<RichTextEditWin>(w.account_id));
        let typed = field.map_or_else(Vec::new, |e| e.get_text(KEY_LENGTH + 1).0);
        let key = String::from_utf16_lossy(&typed).to_lowercase();
        let kept = self
            .account
            .as_ref()
            .is_some_and(|a| a.borrow_mut().set_text_key(&key));
        if kept {
            self.begin_leave(ui, Leave::Servers);
        } else {
            let _ = crate::neuronet::error::open(ui, IDS_BAD_KEY, None);
            self.leaving = None;
        }
    }

    /// `OnEvent`: `USER_CANCEL` slides out to the main menu.
    pub fn on_event(&mut self, ui: &mut Ui, msg: u32) -> bool {
        if msg != EVENT_CANCEL {
            return false;
        }
        self.begin_leave(ui, Leave::MainMenu);
        true
    }

    fn find_widgets(&self) -> Option<Widgets> {
        let page = self.master.page.as_ref()?;
        Some(Widgets {
            account_id: page.find(b"AccountID")?,
            select_server: page.find(b"SelectServer")?,
            back: page.find(b"Back")?,
            explain: page.find(b"Explain")?,
            account_box: page.find(b"AccountBoxShort")?,
        })
    }

    /// The key field: 0x28 hexadecimal digits and dashes in upper case,
    /// centred, with a new key.
    fn set_up_field(&self, ui: &mut Ui, field: NodeId) {
        let key = self
            .account
            .as_ref()
            .and_then(|a| a.borrow_mut().generate_text_key());
        with_edit(ui, field, |e, ui| {
            e.set_fixed_style(true);
            e.set_ime_enabled(ui, field, false);
            Rc::make_mut(&mut e.fixed_style_list).push(RdlNode::Style(TEXT_STYLE));
            let prefix = Rc::make_mut(&mut e.prefix);
            prefix.push(RdlNode::Justify(Justify::Center));
            prefix.push(RdlNode::Text(vec![u16::from(b' ')]));
            e.set_max_length(KEY_LENGTH);
            e.win.base.draw_frame = true;
            e.win.base.frame_color = HUD_CHROME_RGBA;
            e.win.base.set_align_mode(2);
            let mut chars: Vec<u16> = KEY_CHARS.encode_utf16().collect();
            // The reference's count takes the terminator with them.
            chars.push(0);
            e.add_filter_chars(&chars);
            e.set_replacement_char(u16::from(b'-'));
            e.set_case_mode(1);
            e.set_filter_is_allow_list(true);
            if let Some(key) = key {
                let key: Vec<u16> = key.encode_utf16().collect();
                e.set_text(&key, None);
            }
            e.activate(ui, field);
        });
    }
}

impl Widget for PageAccountSelect {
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
        self.widgets = self.find_widgets();
        let Some(w) = self.widgets else { return false };
        for (widget, ids) in [
            (w.account_id, 0xaca),
            (w.select_server, 0xace),
            (w.back, 0xac6),
        ] {
            window(ui, widget, |b| b.hover.ids_alt = ids);
        }
        ui.services.register_event(id, EVENT_CANCEL);

        let mut text = RenderDisplayList::new();
        text.push(RdlNode::Style(TEXT_STYLE));
        if let Some(c) = ui.catalogs.as_deref()
            && load_ids(&mut text, c, EXPLAIN_IDS)
        {
            text.push(RdlNode::Justify(Justify::Left));
            text.push(RdlNode::Text(KEEP_THE_ID.encode_utf16().collect()));
        }
        if let Some(e) = ui.widget_mut::<UiRichTextWin>(w.explain) {
            e.win.clear_content();
            e.win.append_node(&RdlNode::Ref(Rc::new(text)));
            e.win.base.set_auto_scrollbar(true);
        }
        self.set_up_field(ui, w.account_id);

        self.slide_t = -1.5;
        self.leaving = None;
        for button in Self::buttons(&w) {
            window(ui, button, |b| b.skip_upload = true);
        }
        set_shown(ui, w.account_id, false);
        set_shown(ui, w.explain, false);
        self.home = ui.node(w.account_box).map_or(Vector::ZERO, |n| n.position);
        true
    }

    fn destroy(&mut self, ui: &mut Ui, id: NodeId) {
        ui.services.unregister_event(id, EVENT_CANCEL);
        self.master.destroy(ui, id);
        self.widgets = None;
    }

    fn on_delete(&mut self, ui: &mut Ui, id: NodeId) {
        self.master.on_delete(ui, id);
    }

    fn update(&mut self, ui: &mut Ui, id: NodeId) {
        let Some(w) = self.widgets else {
            ui.base_update(id);
            return;
        };
        let dt = ui.frame_time;
        if self.slide_t <= 1.0 && self.leaving.is_none() {
            self.slide_t += dt.min(0.5) * 1.5;
            if self.slide_t < 0.0 {
                self.place(ui, &w, self.slide_t);
            } else {
                self.place(ui, &w, 0.0);
                set_shown(ui, w.explain, true);
                set_shown(ui, w.account_id, true);
                for button in Self::buttons(&w) {
                    window(ui, button, |b| b.skip_upload = false);
                }
                Self::set_tool_tips(ui, &w, true);
                self.slide_t = 2.0;
            }
            if self.slide_t > -0.8 && self.slide_t < -0.1 {
                ui.services.play_ui_sound_slot(SWISH_SLOT);
            }
        }
        if let Some(to) = self.leaving {
            self.slide_t -= dt * 1.5;
            self.place(ui, &w, self.slide_t);
            if self.slide_t <= -0.9 {
                for widget in [
                    w.back,
                    w.explain,
                    w.select_server,
                    w.account_id,
                    w.account_box,
                ] {
                    set_shown(ui, widget, false);
                }
                self.result = match to {
                    Leave::Servers => 5,
                    Leave::MainMenu => 1,
                };
                self.leaving = None;
            }
        }
        ui.base_update(id);
    }

    fn draw(&mut self, ui: &mut Ui, id: NodeId, host: &mut dyn DrawHost) {
        self.master.draw(ui, id, host);
    }

    /// `Slot23`: the buttons' clicks.
    fn broadcast(&mut self, ui: &mut Ui, _id: NodeId, msg: u32, a: u32, _b: u32) -> bool {
        if msg != MSG_CLICK {
            return false;
        }
        ui.services.play_or_rewind_ui_sound_slot(0);
        match a {
            CMD_BACK => self.begin_leave(ui, Leave::MainMenu),
            CMD_SELECT_SERVER => self.submit(ui),
            _ => return false,
        }
        true
    }

    /// `Slot23` from the key field: Escape goes back, Enter submits.
    fn child_message(&mut self, ui: &mut Ui, _id: NodeId, message: &ChildMessage) -> bool {
        match message {
            ChildMessage::EditEscape { .. } => self.begin_leave(ui, Leave::MainMenu),
            ChildMessage::EditEnter { .. } => self.submit(ui),
            _ => return false,
        }
        true
    }

    fn property(&mut self, _ui: &mut Ui, _id: NodeId, _property: Property<'_>) -> isize {
        0
    }
}

/// The page's node: made once, without a class name, as the reference's
/// static `G_PageAccountSelect`.
pub fn make_page(ui: &mut Ui) -> NodeId {
    ui.alloc(Some(Box::new(PageAccountSelect::default())))
}

/// `EnterMenuState` case 6's page part: the page file loaded and the page
/// created over `account`. False when the file does not load or a widget is
/// missing.
pub fn enter_account_page(
    ui: &mut Ui,
    page: NodeId,
    account: Rc<RefCell<dyn AccountStore>>,
) -> bool {
    let desc = ui
        .services
        .data_file(PAGE_FILE)
        .map(|bytes| PageDesc::load(&bytes));
    let Some(desc) = desc.filter(|d| d.ok) else {
        return false;
    };
    if let Some(p) = ui.widget_mut::<PageAccountSelect>(page) {
        p.master = MasterWin::new(&desc);
        p.account = Some(account);
    }
    ui.with_widget(page, false, |w, ui| {
        w.create(ui, page, None, &mut Payload::None)
    })
}
