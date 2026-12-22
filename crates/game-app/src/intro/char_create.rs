//! The character creation page (`page_character_create.cpp`, menu state
//! 14): `PageCharacterCreate` over `Interface\intro\PAGE_CharacterCreate.
//! page`: a name for a new character, and the base, the money and the ship
//! it starts with.
//!
//! The page slides in at 1.5 per second from -1 and out to -0.9, to the
//! character page. The new character's pick ([`NewCharacter`]) and
//! `G_LoginMgr.CreateNewCharacter` are the caller's
//! ([`PageCharacterCreate::create_requested`],
//! [`PageCharacterCreate::created`]).
//!
//! The name of a character the player has on this server is asked about
//! before the new one takes its place (D1315).
//!
//! The pilot's preview ("BaseCostume", `UIWinDeform`) is an empty window
//! (D1313).

use std::rc::Rc;

use neuron_client::text::rdl::{Justify, RdlNode};
use neuron_client::ui::control::{WinControl, base};
use neuron_client::ui::controls::rich_text_edit::{RichTextEditWin, UiTextEdit};
use neuron_client::ui::controls::ui_rich_text::{UiRichTextWin, UiTextMsgButton};
use neuron_client::ui::factory::Factory;
use neuron_client::ui::message::MouseButton;
use neuron_client::ui::page::{MasterWin, PageDesc};
use neuron_client::ui::pulse::HUD_CHROME_RGBA;
use neuron_client::ui::tree::{
    ACTIVE, ChildMessage, DrawHost, NodeId, Payload, Property, Ui, Widget,
};
use neuron_core::math::Vector;

use crate::neuronet::prompt::{self, ModalCaller};

use super::page_util::{hide, ids_list, set_content, set_interactive, show, window};

/// `kPageCharacterCreate`.
pub const PAGE_FILE: &[u8] = b"Interface\\intro\\PAGE_CharacterCreate.page";
/// The click message of the page's buttons, and Back's and Select Ship's
/// commands.
pub const MSG_CLICK: u32 = 0x3004;
pub const CMD_BACK: u32 = 0x300c;
pub const CMD_CREATE: u32 = 0x300d;
/// `USER_CANCEL`'s HUD event.
const EVENT_CANCEL: u32 = 0xf;
/// `ui_motion_swish`'s UI sound slot.
const SWISH_SLOT: u32 = 0x1b;
/// The tag of the answer to the question about a character's replacement.
const TAG_REPLACE: u32 = 1;
/// The name is in use on the server.
const IDS_NAME_TAKEN: u32 = 0x738;
/// The longest name, and the characters it refuses (the reference's count
/// takes the terminator with them).
const NAME_LENGTH: i32 = 0x17;
const NAME_REFUSED: &str = " \t\r\n\0";
/// A name the reference writes in hiragana.
const HIGENEKO: (&str, &str) = ("higeneko", "\u{3072}\u{3052}\u{306d}\u{3053}");

const CAPTION_STYLE: u16 = 0x4433;
const TEXT_STYLE: u16 = 0x9ca4;
const TITLE_STYLE: u16 = 0x1df5;

/// `UIWinDeform` without its deformable body: a place on the page.
#[derive(Debug, Default)]
pub struct UiWinDeform {
    control: WinControl,
}

impl Widget for UiWinDeform {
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
    fn set_position(&mut self, ui: &mut Ui, id: NodeId, position: Vector) {
        base::set_position(ui, id, &mut self.control, position);
    }
    fn destroy(&mut self, ui: &mut Ui, id: NodeId) {
        base::destroy(ui, id, &mut self.control);
    }
    fn on_delete(&mut self, ui: &mut Ui, id: NodeId) {
        base::on_delete(ui, id, &mut self.control);
    }
}

/// `WINFACTORY<UIWinDeform>`.
pub fn register(factory: &mut Factory) {
    factory.register("UIWinDeform", || Box::new(UiWinDeform::default()));
}

/// The new character's pick (`G_CharacterCreateSelection`: the first
/// faction's first base, package and pilot) with the texts the page shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NewCharacter {
    pub faction: u32,
    pub base: u32,
    pub package: u32,
    pub pilot: u32,
    /// `ChatGetBaseName`.
    pub base_name: Vec<u16>,
    /// The package's, `None` without one.
    pub start: Option<StartingPackage>,
    /// The names of the player's characters on the server.
    pub taken: Vec<Vec<u16>>,
}

/// What a package shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StartingPackage {
    pub money: i32,
    /// `ChatGetShipArchName`.
    pub ship_name: Vec<u16>,
    /// `strid_desc`.
    pub description_ids: u32,
}

/// Where the page slides out to (`LeaveDirection`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Leave {
    /// -1 and 1: the character page, through state 8.
    Characters,
    /// 2: the server page.
    Servers,
}

#[derive(Clone, Copy, Debug)]
struct Widgets {
    data_frame: NodeId,
    costume: NodeId,
    back: NodeId,
    create: NodeId,
    name: NodeId,
    start: NodeId,
    title: NodeId,
    name_label: NodeId,
}

/// `PageCharacterCreate`.
#[derive(Default)]
pub struct PageCharacterCreate {
    /// The `UIPage::MasterWin` part.
    pub master: MasterWin,
    /// `+0xb4`: the menu state next, 0 for none.
    pub result: i32,
    /// The caller's pick, set before `Create`.
    pub pick: NewCharacter,
    /// The name to create the character with, until the client takes it.
    pub create_requested: Option<Vec<u16>>,
    /// `+0xd8`: -1 to 0 sliding in, 2 at rest, 0 to -0.9 leaving.
    pub slide_t: f64,
    /// The name whose character the player is asked to replace.
    asking: Option<Vec<u16>>,
    leaving: Option<Leave>,
    home: Vector,
    widgets: Option<Widgets>,
}

/// The question before a character is replaced; port only (D1315).
fn replace_question(name: &str) -> String {
    format!(
        "You already have a character named {name} on this server. Do you want to replace it? \
         The old character is lost."
    )
}

/// Whether the server keeps both names in one file: they differ in `A` to
/// `Z` at most (`ComputeHashedCharacterID`).
fn same_character(a: &[u16], b: &[u16]) -> bool {
    let lower = |c: &u16| u8::try_from(*c).map_or(*c, |c| u16::from(c.to_ascii_lowercase()));
    a.iter().map(lower).eq(b.iter().map(lower))
}

/// The name box: the page's `UITextEdit`, or its bare edit box while it
/// tells the page of a key (`Ui::lend`).
fn with_name(ui: &mut Ui, id: NodeId, f: impl FnOnce(&mut RichTextEditWin, &mut Ui)) {
    ui.with_widget(id, (), |w, ui| {
        let w = w.as_any_mut();
        if w.is::<UiTextEdit>() {
            if let Some(e) = w.downcast_mut::<UiTextEdit>() {
                f(&mut e.edit, ui);
            }
        } else if let Some(e) = w.downcast_mut::<RichTextEditWin>() {
            f(e, ui);
        }
    });
}

impl PageCharacterCreate {
    fn buttons(w: &Widgets) -> [NodeId; 2] {
        [w.back, w.create]
    }

    /// The controls shown at rest only.
    fn at_rest(w: &Widgets) -> [NodeId; 5] {
        [w.name, w.costume, w.name_label, w.start, w.title]
    }

    fn set_tool_tips(ui: &mut Ui, w: &Widgets, on: bool) {
        with_name(ui, w.name, |e, _| e.win.base.tooltip_enabled = on);
        for id in Self::buttons(w) {
            window(ui, id, |b| b.tooltip_enabled = on);
        }
    }

    /// Back from the left, Select Ship from the right, the frame from
    /// below, at the slide's place.
    fn place(&self, ui: &mut Ui, w: &Widgets, t: f64) {
        #[allow(clippy::cast_possible_truncation)]
        let slide = t as f32;
        ui.property(w.back, Property::Offset(Vector::new(slide, 0.0, 0.0)));
        ui.property(w.create, Property::Offset(Vector::new(-slide, 0.0, 0.0)));
        let y = slide + self.home.y;
        ui.set_position(w.data_frame, Vector::new(self.home.x, y, self.home.z));
    }

    /// `BeginLeave`.
    fn begin_leave(&mut self, ui: &mut Ui, to: Leave) {
        let Some(w) = self.widgets else { return };
        self.leaving = Some(to);
        self.slide_t = 0.0;
        for id in Self::at_rest(&w) {
            hide(ui, id);
        }
        for id in Self::buttons(&w) {
            set_interactive(ui, id, false);
            window(ui, id, |b| b.skip_upload = true);
        }
        Self::set_tool_tips(ui, &w, false);
        ui.services.play_ui_sound_slot(SWISH_SLOT);
    }

    /// `ReadNameIntoSelection`: the typed name; the reference's one word in
    /// hiragana, in the box too.
    fn read_name(&self, ui: &mut Ui) -> Vec<u16> {
        let mut name = Vec::new();
        if let Some(w) = self.widgets {
            with_name(ui, w.name, |e, _| {
                name = e.get_text(NAME_LENGTH + 1).0;
                if String::from_utf16_lossy(&name) == HIGENEKO.0 {
                    name = HIGENEKO.1.encode_utf16().collect();
                    e.set_text(&name, None);
                }
            });
        }
        name
    }

    /// `Confirm`: nothing without a name; else the client is asked, after
    /// the player for the name of a character there is already (D1315).
    fn confirm(&mut self, ui: &mut Ui, id: NodeId) {
        let name = self.read_name(ui);
        if name.is_empty() {
            return;
        }
        let Some(old) = self.pick.taken.iter().find(|t| same_character(t, &name)) else {
            self.create_requested = Some(name);
            return;
        };
        let question = replace_question(&String::from_utf16_lossy(old));
        let caller = ModalCaller {
            owner: id,
            tag: TAG_REPLACE,
        };
        if prompt::run_yes_no_text(ui, &question, super::type_select::PROMPT_STYLE, caller)
            .is_some()
        {
            self.asking = Some(name);
            // The keys go to the prompt alone.
            if let Some(w) = self.widgets {
                with_name(ui, w.name, |e, ui| e.deactivate(ui, w.name, false));
            }
        }
    }

    /// The prompt's answer: yes creates the character, no goes back to the
    /// name.
    fn replace_answered(&mut self, ui: &mut Ui, yes: bool) {
        let name = self.asking.take();
        if yes {
            self.create_requested = name;
        }
        if let Some(w) = self.widgets {
            with_name(ui, w.name, |e, ui| e.activate(ui, w.name));
        }
    }

    /// `CreateNewCharacter`'s answer: 1 back to the character page, 4 the
    /// name is taken and the page stays, anything else to the server page.
    pub fn created(&mut self, ui: &mut Ui, answer: i32) {
        match answer {
            1 => self.begin_leave(ui, Leave::Characters),
            4 => {
                let _ = crate::neuronet::error::open(ui, IDS_NAME_TAKEN, None);
            }
            _ => self.begin_leave(ui, Leave::Servers),
        }
    }

    /// `OnEvent`: `USER_CANCEL` goes back.
    pub fn on_event(&mut self, ui: &mut Ui, msg: u32) -> bool {
        if msg != EVENT_CANCEL {
            return false;
        }
        self.begin_leave(ui, Leave::Characters);
        true
    }

    fn find_widgets(&self) -> Option<Widgets> {
        let page = self.master.page.as_ref()?;
        Some(Widgets {
            data_frame: page.find(b"DataFrame")?,
            costume: page.find(b"BaseCostume")?,
            back: page.find(b"Back")?,
            create: page.find(b"SelectShip")?,
            name: page.find(b"CharacterName")?,
            start: page.find(b"StartingDesc")?,
            title: page.find(b"Title")?,
            name_label: page.find(b"NameLabel")?,
        })
    }

    /// `ShowSelection`'s texts: the base, and the package's money, ship and
    /// description.
    fn show_start(&self, ui: &mut Ui, w: &Widgets) {
        let caption = |ui: &Ui, ids| {
            [
                RdlNode::Style(CAPTION_STYLE),
                RdlNode::Ref(ids_list(ui, ids, true)),
                RdlNode::Paragraph,
                RdlNode::Style(TEXT_STYLE),
                RdlNode::Justify(Justify::Center),
            ]
        };
        let value = |text: Vec<u16>| [RdlNode::Text(text), RdlNode::Paragraph, RdlNode::Paragraph];
        let mut nodes = caption(ui, 0x6_006b).to_vec();
        nodes.extend(value(self.pick.base_name.clone()));
        if let Some(start) = &self.pick.start {
            nodes.extend(caption(ui, 0x6_0063));
            nodes.extend(value(start.money.to_string().encode_utf16().collect()));
            nodes.extend(caption(ui, 0x6_006e));
            nodes.extend(value(start.ship_name.clone()));
            let description = ids_list(ui, start.description_ids, false);
            if !description.nodes.is_empty() {
                nodes.extend([
                    RdlNode::Style(TEXT_STYLE),
                    RdlNode::Justify(Justify::Left),
                    RdlNode::Ref(description),
                ]);
            }
        }
        set_content(ui, w.start, &nodes);
    }

    /// The name box: empty, at most 0x17 characters without white space.
    fn set_up_name(ui: &mut Ui, id: NodeId) {
        with_name(ui, id, |e, ui| {
            e.clear_text(ui, id);
            e.activate(ui, id);
            e.set_max_length(NAME_LENGTH);
            let refused: Vec<u16> = NAME_REFUSED.encode_utf16().collect();
            e.add_filter_chars(&refused);
            e.set_fixed_style(true);
            Rc::make_mut(&mut e.fixed_style_list).push(RdlNode::Style(TEXT_STYLE));
            let prefix = Rc::make_mut(&mut e.prefix);
            prefix.push(RdlNode::Justify(Justify::Center));
            prefix.push(RdlNode::Text(vec![u16::from(b' ')]));
            e.win.base.draw_frame = true;
            e.win.base.frame_color = HUD_CHROME_RGBA;
            e.win.base.set_align_mode(2);
        });
    }
}

impl Widget for PageCharacterCreate {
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
        self.create_requested = None;
        self.asking = None;
        self.widgets = self.find_widgets();
        let Some(w) = self.widgets else { return false };
        ui.services.register_event(id, EVENT_CANCEL);
        with_name(ui, w.name, |e, _| e.win.base.hover.ids_alt = 0xad8);
        for (button, ids) in [(w.back, 0xadc), (w.create, 0xadd)] {
            window(ui, button, |b| b.hover.ids_alt = ids);
        }

        let label = RdlNode::Ref(ids_list(ui, 0x6_006c, true));
        if let Some(l) = ui.widget_mut::<UiRichTextWin>(w.name_label) {
            // Not emptied first.
            for node in [
                RdlNode::Justify(Justify::Center),
                RdlNode::Style(TEXT_STYLE),
                label,
            ] {
                l.win.append_node(&node);
            }
        }
        let title = RdlNode::Ref(ids_list(ui, 0x6_0034, true));
        set_content(ui, w.title, &[RdlNode::Style(TITLE_STYLE), title]);
        let back = ids_list(ui, 0x6_0029, true);
        if let Some(b) = ui.widget_mut::<UiTextMsgButton>(w.back) {
            b.text_body = back;
            b.apply_caption_layout();
        }
        window(ui, w.start, |b| b.set_auto_scrollbar(true));
        self.show_start(ui, &w);
        Self::set_up_name(ui, w.name);

        self.slide_t = -1.0;
        self.leaving = None;
        self.home = ui.node(w.data_frame).map_or(Vector::ZERO, |n| n.position);
        for control in Self::at_rest(&w) {
            hide(ui, control);
        }
        for button in Self::buttons(&w) {
            window(ui, button, |b| b.skip_upload = true);
        }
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
        // Select Ship is live while the name box shows a text.
        let mut named = false;
        with_name(ui, w.name, |e, _| named = !e.text_display.nodes.is_empty());
        if let Some(n) = ui.node_mut(w.create) {
            n.flags = (n.flags & !ACTIVE) | if named { ACTIVE } else { 0 };
        }
        set_interactive(ui, w.create, named);

        let dt = ui.frame_time;
        if self.slide_t <= 1.0 && self.leaving.is_none() {
            // A long frame does not move it.
            if dt < 0.5 {
                self.slide_t += dt * 1.5;
            }
            if self.slide_t < 0.0 {
                self.place(ui, &w, self.slide_t);
            } else {
                self.place(ui, &w, 0.0);
                for control in Self::at_rest(&w) {
                    show(ui, control);
                }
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
                self.result = match to {
                    Leave::Characters => 8,
                    Leave::Servers => 5,
                };
                self.leaving = None;
            }
        }
        ui.base_update(id);
    }

    fn draw(&mut self, ui: &mut Ui, id: NodeId, host: &mut dyn DrawHost) {
        self.master.draw(ui, id, host);
    }

    /// `MouseEvent`: a press gives the name box the focus only under the
    /// mouse. Never taken.
    fn mouse_event(&mut self, ui: &mut Ui, _id: NodeId, event: MouseButton) -> bool {
        if event.field1() == 2
            && let Some(w) = self.widgets
        {
            with_name(ui, w.name, |e, ui| e.deactivate(ui, w.name, false));
            let ray = ui.mouse_ray();
            if ui.with_widget(w.name, false, |e, ui| e.hit_test(ui, w.name, ray)) {
                with_name(ui, w.name, |e, ui| e.activate(ui, w.name));
            }
        }
        false
    }

    /// `Slot23`: the buttons' clicks, and the prompt's answer.
    fn broadcast(&mut self, ui: &mut Ui, id: NodeId, msg: u32, a: u32, b: u32) -> bool {
        if msg == prompt::MSG_MODAL_ANSWER && a == TAG_REPLACE {
            self.replace_answered(ui, b == 1);
            return true;
        }
        if msg != MSG_CLICK {
            return false;
        }
        ui.services.play_or_rewind_ui_sound_slot(0);
        match a {
            CMD_BACK => self.begin_leave(ui, Leave::Characters),
            CMD_CREATE => self.confirm(ui, id),
            _ => return false,
        }
        true
    }

    /// `Slot23` from the name box: Escape goes back, Enter confirms.
    fn child_message(&mut self, ui: &mut Ui, id: NodeId, message: &ChildMessage) -> bool {
        match message {
            ChildMessage::EditEscape { .. } => self.begin_leave(ui, Leave::Characters),
            ChildMessage::EditEnter { .. } => self.confirm(ui, id),
            _ => return false,
        }
        true
    }

    fn property(&mut self, _ui: &mut Ui, _id: NodeId, _property: Property<'_>) -> isize {
        0
    }
}

/// The page's node: made once, without a class name, as the reference's
/// static `G_PageCharacterCreate`.
pub fn make_page(ui: &mut Ui) -> NodeId {
    ui.alloc(Some(Box::new(PageCharacterCreate::default())))
}

/// `PageCharacterCreate::Load`: the page file loaded and the page created
/// for `pick`. False when the file does not load or a widget is missing.
pub fn enter_create_page(ui: &mut Ui, page: NodeId, pick: NewCharacter) -> bool {
    let desc = ui
        .services
        .data_file(PAGE_FILE)
        .map(|bytes| PageDesc::load(&bytes));
    let Some(desc) = desc.filter(|d| d.ok) else {
        return false;
    };
    if let Some(p) = ui.widget_mut::<PageCharacterCreate>(page) {
        p.master = MasterWin::new(&desc);
        p.pick = pick;
    }
    ui.with_widget(page, false, |w, ui| {
        w.create(ui, page, None, &mut Payload::None)
    })
}
