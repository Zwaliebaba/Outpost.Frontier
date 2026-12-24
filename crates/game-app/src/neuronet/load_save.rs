//! The NeuroNet load and save window (`nn_load_save.cpp`, the factory class
//! "NN_LoadSave"): the pause menu's save and load (modes 2 and 1) and the
//! mission log's load with no way back (mode 3). A list of the saved
//! characters (two embedded list boxes, the names and the dates), the info
//! panel of the selected one, the description edit box in save mode and
//! the save, load, delete, main menu and resume buttons.
//!
//! The window asks the client for what it cannot reach itself (decision
//! O70): the server's tick held and resumed (`NnModalPauseGame`,
//! `NnModalResumeGame`), the save (`IServer::SaveGame`) and the delete
//! (`G_LoginMgr.DestroyCharacter`), after which the client refills the list
//! ([`refresh`], `RefreshSaveList` over the new character list), and the
//! load (`QueueLoadGameCharacter` with its `FadeIn`), which the client's
//! frame takes after the interface update. The roster its owner opens it
//! with is the login manager's list with the records' dates (D1110).

use neuron_client::ui::children::{
    ButtonInit, StaticInit, TextInit, create_button_control, create_static_control,
    create_text_control, create_ui_scroll,
};
use neuron_client::ui::control::{WinControl, base};
use neuron_client::ui::controls::button::ButtonWidget;
use neuron_client::ui::controls::list_box::ListBox;
use neuron_client::ui::controls::rich_text_edit::UiTextEdit;
use neuron_client::ui::controls::scroll::UiScroll;
use neuron_client::ui::controls::text_control::TextControlWidget;
use neuron_client::ui::factory::Factory;
use neuron_client::ui::message::MouseButton;
use neuron_client::ui::page::EntryPayload;
use neuron_client::ui::pulse::{HUD_CHROME_RGBA, palette};
use neuron_client::ui::tree::{DrawHost, NodeId, Payload, Property, Ui, Widget};
use neuron_core::math::Vector;

use crate::intro::char_select_single::{Roster, RosterRow};

/// The factory class and the window's name.
pub const CLASS: &[u8] = b"NN_LoadSave";
const CLASS_NAME: &str = "NN_LoadSave";

/// Load.
pub const MODE_LOAD: i32 = 1;
/// Save.
pub const MODE_SAVE: i32 = 2;
/// The mission log's load: no delete, resume or close, and `USER_CANCEL`
/// ignored.
pub const MODE_STORY_STAR: i32 = 3;

/// "Overwrite?" (`SaveGame`'s question).
const IDS_OVERWRITE: u32 = 0x706;
/// "Delete %s?" (the delete button's question, formatted with the name).
const IDS_DELETE: u32 = 0x75c;
/// The error box of the saves that failed while away.
const IDS_SAVES_FAILED: u32 = 0x5cd;
/// `GetText(SaveName, 0x1f)`: at most 0x1e characters.
const SAVE_NAME_CHARS: i32 = 0x1f;

/// `swprintf(Text, 0x400, Format, Name)` for the delete question: the
/// format's first `%s` (or `%ls`) replaced by the name, `%%` by `%`, the
/// result cut to 0x3ff characters.
fn format_name(format: &[u16], name: &[u16]) -> Vec<u16> {
    let percent = u16::from(b'%');
    let mut out = Vec::with_capacity(format.len() + name.len());
    let mut used = false;
    let mut i = 0;
    while i < format.len() {
        let c = format[i];
        if c == percent && i + 1 < format.len() {
            let next = format[i + 1];
            if next == percent {
                out.push(percent);
                i += 2;
                continue;
            }
            let (spec, len) =
                if next == u16::from(b'l') && format.get(i + 2) == Some(&u16::from(b's')) {
                    (true, 3)
                } else {
                    (next == u16::from(b's'), 2)
                };
            if spec && !used {
                out.extend_from_slice(name);
                used = true;
                i += len;
                continue;
            }
        }
        out.push(c);
        i += 1;
    }
    out.truncate(0x3ff);
    out
}

const BLACK_PLANE_MESH: &[u8] = b"Interface\\NeuroNet\\MISC_bigblackplane.3db";
const FRAME_MESH: &[u8] = b"Interface\\LoadSave\\LS_background.cmp";
const BUTTON_MESH: &[u8] = b"Interface\\LoadSave\\FRONT_button.cmp";
const INFO_FRAME_MESH: &[u8] = b"Interface\\LoadSave\\FRONT_infowindow.cmp";
const DESCRIP_BUTTON_MESH: &[u8] = b"Interface\\LoadSave\\LS_bottomframe.3db";
const CLOSE_MESH: &[u8] = b"Interface\\NeuroNet\\Inventory\\x.3db";

/// The info panel's empty value ("--", ids 0x595).
const IDS_NO_VALUE: usize = 0x595;
/// The rows the lists hold.
const LIST_ROWS: usize = 0x100;

fn bits(b: u32) -> f32 {
    f32::from_bits(b)
}

fn v(x: f32, y: f32, z: f32) -> Vector {
    Vector::new(x, y, z)
}

/// `a - b` as the reference's `FSUB float`: in the 53-bit registers, stored
/// as a float.
fn sub(a: f32, b: u32) -> f32 {
    (f64::from(a) - f64::from(bits(b))) as f32
}

fn add(a: f32, b: u32) -> f32 {
    (f64::from(a) + f64::from(bits(b))) as f32
}

/// What the window reads of the client.
#[derive(Clone, Debug, Default)]
pub struct LoadSaveInput {
    /// `+0x334`: the factory payload's mode.
    pub mode: i32,
    /// `G_LoginMgr`'s character list (`RequestCharacterInfo`, then
    /// `Characters`), as the Load Game page reads it.
    pub roster: Roster,
    /// `G_LoginMgr.SaveFailureCount`: the saves that failed while away
    /// (the character list's).
    pub save_failures: u32,
}

/// The window (`NN_LoadSave`'s `WinControl` face and its state).
#[derive(Default)]
pub struct NnLoadSave {
    pub control: WinControl,
    pub input: LoadSaveInput,
    /// `+0x334`.
    pub mode: i32,
    /// The rows of the list (`+0x340`, the records that are not the
    /// restart save).
    pub entries: Vec<RosterRow>,
    /// `+0x364`: the number the next generated save name gets.
    pub next_save_number: i32,
    /// `+0x5a8` "LoadSave_Title".
    pub title: Option<NodeId>,
    /// `+0x5ac` save, load, delete, main menu and resume.
    pub buttons: [Option<NodeId>; 5],
    /// `+0x5c0` their captions.
    pub button_texts: [Option<NodeId>; 5],
    /// `+0x5d4`: whether each is enabled.
    pub button_enabled: [bool; 5],
    /// `+0x5dc` and `+0xe98`: the name and date lists.
    pub name_list: Option<NodeId>,
    pub time_list: Option<NodeId>,
    /// `+0xe8c`, `+0x1748`: their offsets from the window.
    pub name_list_offset: Vector,
    pub time_list_offset: Vector,
    /// `+0x1754`: 0x10 in save mode, else 0x14.
    pub visible_rows: i32,
    /// `+0x1758` "LoadSave_Scroll".
    pub scroll: Option<NodeId>,
    /// `+0x175c`, `+0x1760`, `+0x1764`: save mode only.
    pub descrip_text: Option<NodeId>,
    pub descrip_button: Option<NodeId>,
    pub descrip_edit: Option<NodeId>,
    /// `+0x1768`: location, credits, rank and ship titles.
    pub info_titles: [Option<NodeId>; 4],
    /// `+0x1778`: their values.
    pub info_values: [Option<NodeId>; 4],
    /// `+0x1788` "LoadSave_Close".
    pub close_button: Option<NodeId>,
    /// `+0x330`: the cursor's draw flag when the window opened.
    pub cursor_draw_flag: bool,
    /// `+0x338`: the question `NN_Confirm` is answering (1 delete, 2 the
    /// main menu, 4 overwrite), 0 for none.
    pub confirm_mode: i32,
    /// The main menu's question said yes: the next `Update` posts
    /// `USER_EXIT_GAME` and closes the window.
    pub exit_to_main_menu: bool,
    /// The window asked to close (`ResumeAndDelete`); its owner deletes it.
    pub close_pending: bool,
    /// `+0x34c`: the generated save names' prefix (ids 0x65d).
    pub save_name_prefix: Vec<u16>,
    /// `+0x368`: the record a save overwrites; empty for a new save.
    pub overwrite_id: Vec<u8>,
    /// `+0x568`: the save's name (at most 0x1e characters).
    pub save_name: Vec<u16>,
    /// `+0x33d`: Enter may save (`Draw` sets it once the list is back).
    pub save_allowed: bool,
    /// `+0x33e`: the list was refilled after the last save.
    pub list_refreshed: bool,
}

fn prop(ui: &mut Ui, id: Option<NodeId>, property: Property<'_>) {
    if let Some(id) = id {
        ui.property(id, property);
    }
}

fn flags(ui: &mut Ui, id: Option<NodeId>, shown: bool) {
    if let Some(n) = id.and_then(|i| ui.node_mut(i)) {
        if shown {
            n.flags |= 3;
        } else {
            n.flags &= 0xfc;
        }
    }
}

fn with_list<R>(
    ui: &mut Ui,
    id: Option<NodeId>,
    f: impl FnOnce(&mut ListBox, &mut Ui) -> R,
) -> Option<R> {
    let id = id?;
    let mut out = None;
    ui.with_widget(id, (), |w, ui| {
        if let Some(l) = w.as_any_mut().downcast_mut::<ListBox>() {
            out = Some(f(l, ui));
        }
    });
    out
}

fn with_edit(ui: &mut Ui, id: Option<NodeId>, f: impl FnOnce(&mut UiTextEdit, &mut Ui, NodeId)) {
    let Some(id) = id else { return };
    ui.with_widget(id, (), |w, ui| {
        if let Some(e) = w.as_any_mut().downcast_mut::<UiTextEdit>() {
            f(e, ui, id);
        }
    });
}

fn ids(n: usize) -> Property<'static> {
    Property::Other(0x1e, n, 0)
}

const EMPTY: &[u16] = &[];

impl NnLoadSave {
    /// `Create`'s children, in its order.
    fn build(&mut self, ui: &mut Ui, id: NodeId) {
        let z_far = bits(0xbf86_6666);
        let statics = |offset: Vector| StaticInit {
            offset,
            no_wire_render: true,
            no_coloring: true,
            no_clear_render: true,
            ..StaticInit::default()
        };
        let _ = create_static_control(
            ui,
            id,
            b"LoadSave_BlackPlane",
            Some(BLACK_PLANE_MESH),
            &statics(v(0.0, 0.0, -1.0)),
        );
        let _ = create_static_control(
            ui,
            id,
            b"LoadSave_Frame",
            Some(FRAME_MESH),
            &statics(v(bits(0x3e0f_5c29), 0.0, z_far)),
        );
        let text =
            |style: &'static [u8], position: Vector, width: f32, height: f32, just: i32| TextInit {
                style: Some(style),
                position,
                width,
                height,
                justification: just,
                ..TextInit::default()
            };
        let w27 = bits(0x3e8a_3d71);
        let h03 = bits(0x3cf5_c28f);
        self.title = create_text_control(
            ui,
            id,
            b"LoadSave_Title",
            &text(
                b"PageHeader",
                v(bits(0x3e14_7ae1), bits(0x3e80_0000), z_far),
                w27,
                h03,
                1,
            ),
        );
        prop(ui, self.title, ids(0x586));

        // The five buttons: save and load share the first row; delete, main
        // menu and resume step down.
        let button_x = bits(0xbea8_f5c2);
        let button_y = bits(0x3e8a_3d71);
        let half = v(bits(0x3db6_45a2), bits(0x3cac_0831), 0.0);
        let rows = [
            (b"LoadSave_SaveGame".as_slice(), button_y, 0x58c),
            (b"LoadSave_LoadGame", button_y, 0x58d),
            (b"LoadSave_Delete", sub(button_y, 0x3dbb_98c8), 0x58e),
            (b"LoadSave_MainMenu", sub(button_y, 0x3e3b_98c8), 0x58f),
            (b"LoadSave_ResumeGame", sub(button_y, 0x3e8c_b296), 0x590),
        ];
        for (index, (name, y, tooltip)) in rows.into_iter().enumerate() {
            self.buttons[index] = create_button_control(
                ui,
                id,
                name,
                Some(BUTTON_MESH),
                &ButtonInit {
                    position: v(button_x, y, z_far),
                    half_extents: half,
                    no_color_change: 1,
                    tooltip,
                    ..ButtonInit::default()
                },
            );
        }
        for b in self.buttons {
            montage_mode(ui, b);
        }
        let text_rows = [
            (
                b"LoadSave_SaveGameText".as_slice(),
                add(button_y, 0x3aeb_edfa),
            ),
            (b"LoadSave_LoadGameText", add(button_y, 0x3aeb_edfa)),
            (b"LoadSave_DeleteText", sub(button_y, 0x3db7_e910)),
            (b"LoadSave_MainMenuText", sub(button_y, 0x3e39_c0ec)),
            (b"LoadSave_ResumeGameText", sub(button_y, 0x3e8b_c6a8)),
        ];
        for (index, (name, y)) in text_rows.into_iter().enumerate() {
            self.button_texts[index] = create_text_control(
                ui,
                id,
                name,
                &text(b"ButtonText", v(button_x, y, z_far), w27, h03, 1),
            );
        }
        for (index, t) in self.button_texts.into_iter().enumerate() {
            prop(ui, t, ids(0x587 + index));
        }
        self.button_enabled = [false; 5];
        let amber = palette::AMBER.to_le_bytes();
        for t in self.button_texts {
            let Some(t) = t else { continue };
            ui.with_widget(t, (), |w, _| {
                if let Some(t) = w.as_any_mut().downcast_mut::<TextControlWidget>() {
                    t.text.blink_on = HUD_CHROME_RGBA;
                    t.text.blink_off = amber;
                }
            });
        }

        let _ = create_static_control(
            ui,
            id,
            b"LoadSave_InfoFrame",
            Some(INFO_FRAME_MESH),
            &statics(v(button_x, bits(0xbe4c_cccd), z_far)),
        );
        // The info texts, title then value, down from (-0.32, -0.125).
        let info_x = bits(0xbea3_d70a);
        let info_y = bits(0xbe00_0000);
        let info_w = bits(0x3e80_0000);
        let info_h = bits(0x3ca3_d70a);
        let names: [(&[u8], &[u8]); 4] = [
            (b"LoadSave_InfoLocationTitle", b"LoadSave_InfoLocationData"),
            (b"LoadSave_InfoCreditsTitle", b"LoadSave_InfoCreditsData"),
            (b"LoadSave_InfoRankTitle", b"LoadSave_InfoRankData"),
            (b"LoadSave_InfoShipTitle", b"LoadSave_InfoShipData"),
        ];
        let steps: [(u32, u32); 4] = [
            (0, 0x3ca3_d70a),
            (0x3d2e_147b, 0x3d80_0000),
            (0x3dae_147b, 0x3dd7_0a3e),
            (0x3e02_8f5c, 0x3e17_0a3e),
        ];
        for (index, ((title, data), (t_step, d_step))) in names.into_iter().zip(steps).enumerate() {
            let title_y = if t_step == 0 {
                info_y
            } else {
                sub(info_y, t_step)
            };
            self.info_titles[index] = create_text_control(
                ui,
                id,
                title,
                &text(b"Normal", v(info_x, title_y, z_far), info_w, info_h, 0),
            );
            self.info_values[index] = create_text_control(
                ui,
                id,
                data,
                &text(
                    b"Normal",
                    v(info_x, sub(info_y, d_step), z_far),
                    info_w,
                    info_h,
                    0,
                ),
            );
        }
        for (t, n) in self
            .info_titles
            .into_iter()
            .zip([0x593, 0x594, 0x5ec, 0x591])
        {
            prop(ui, t, ids(n));
        }
        for value in self.info_values {
            prop(ui, value, Property::SetText(Some(EMPTY)));
        }

        // The lists: 0x10 rows in save mode, else 0x14; their height and
        // text scale from the rows, their Y 0.11 in save mode, else 0.21.
        self.visible_rows = if self.mode == MODE_SAVE { 0x10 } else { 0x14 };
        let list_height = (0.032538 * f64::from(self.visible_rows)) as f32;
        let text_scale = (0.01773 / f64::from(self.visible_rows)) as f32;
        let list_y = if self.mode == MODE_SAVE {
            bits(0x3de1_47ae)
        } else {
            bits(0x3e57_0a3d)
        };
        let rows = self.visible_rows;
        let list = |width: f32| {
            move |l: &mut ListBox, _: &mut Ui| {
                l.height = list_height;
                l.visible_rows = rows;
                l.draw_frame = false;
                l.draw_row_rules = true;
                l.width = width;
                l.text_scale = text_scale;
            }
        };
        self.name_list = ui.create(Box::new(ListBox::new()), None, Some(id), &mut Payload::None);
        with_list(ui, self.name_list, list(bits(0x3ecc_cccd)));
        self.name_list_offset = v(bits(0xbe11_6873), list_y, z_far);
        self.time_list = ui.create(Box::new(ListBox::new()), None, Some(id), &mut Payload::None);
        with_list(ui, self.time_list, list(bits(0x3e0f_5c2a)));
        self.time_list_offset = v(bits(0x3e84_1894), list_y, z_far);

        if self.mode == MODE_SAVE {
            let descrip_x = bits(0x3e00_0000);
            let descrip_y = bits(0x3e21_cac1);
            let payload = EntryPayload::Text {
                right: bits(0x3f05_1eb8),
                bottom: h03,
                caption: Vec::new(),
            };
            self.descrip_edit = ui.create_by_class(
                Some(b"LoadSave_Edit2"),
                b"UITextEdit",
                Some(id),
                &mut Payload::Page(&payload),
            );
            let edit_position = v(
                sub(descrip_x, 0x3e85_1eb8),
                add(descrip_y, 0x3c75_c28f),
                z_far,
            );
            with_edit(ui, self.descrip_edit, |e, ui, eid| {
                e.edit.win.base.set_attach_offset(ui, eid, edit_position);
                e.edit.set_max_length(0x1e);
                e.edit.activate(ui, eid);
            });
            self.descrip_button = create_button_control(
                ui,
                id,
                b"LoadSave_DescripButton",
                Some(DESCRIP_BUTTON_MESH),
                &ButtonInit {
                    position: v(descrip_x, descrip_y, z_far),
                    half_extents: v(w27, bits(0x3ced_9168), 0.0),
                    no_color_change: 1,
                    tooltip: 0x596,
                    ..ButtonInit::default()
                },
            );
            montage_mode(ui, self.descrip_button);
            prop(ui, self.descrip_button, Property::Other(0x32, 1, 0));
            self.descrip_text = create_text_control(
                ui,
                id,
                b"LoadSave_DescripText",
                &text(
                    b"ListText",
                    v(bits(0xbc13_74bc), bits(0x3e50_e560), z_far),
                    w27,
                    h03,
                    0,
                ),
            );
            prop(ui, self.descrip_text, ids(0x592));
        }

        // The scroll bar: (0.406, Y), 0.02 wide, H high, 0..100, a page of
        // the visible rows; Y and H 0.107 and 0.37 in save mode, else 0.21
        // and 0.465.
        let (scroll_y, scroll_h) = if self.mode == MODE_SAVE {
            (bits(0x3ddb_22d1), bits(0x3ebd_70a4))
        } else {
            (bits(0x3e57_0a3d), bits(0x3eee_147b))
        };
        self.scroll = create_ui_scroll(
            ui,
            id,
            b"LoadSave_Scroll",
            v(bits(0x3ecf_df3c), scroll_y, z_far),
            bits(0x3ca3_d70a),
            scroll_h,
            0,
            100,
            self.visible_rows,
            false,
        );
        self.close_button = create_button_control(
            ui,
            id,
            b"LoadSave_Close",
            Some(CLOSE_MESH),
            &ButtonInit {
                position: v(bits(0x3ed4_7ae2), bits(0x3e85_1eb8), z_far),
                half_extents: v(info_h, info_h, 0.0),
                action_button: 1,
                tooltip: 0x409,
                ..ButtonInit::default()
            },
        );
        montage_mode(ui, self.close_button);
        self.next_save_number = 1;

        // The title and which buttons show, by mode.
        match self.mode {
            MODE_LOAD => {
                prop(ui, self.title, ids(0x588));
                self.show_load(ui);
            }
            MODE_SAVE => {
                prop(ui, self.title, ids(0x587));
                flags(ui, self.buttons[0], true);
                flags(ui, self.buttons[1], false);
                flags(ui, self.button_texts[0], true);
                flags(ui, self.button_texts[1], false);
            }
            MODE_STORY_STAR => {
                prop(ui, self.title, ids(0x588));
                self.show_load(ui);
                for hidden in [
                    self.buttons[2],
                    self.buttons[4],
                    self.button_texts[2],
                    self.button_texts[4],
                    self.close_button,
                ] {
                    flags(ui, hidden, false);
                }
            }
            // FDUMP "Invalid load/save mode" (the reports are D1181's).
            _ => {}
        }
    }

    fn show_load(&self, ui: &mut Ui) {
        flags(ui, self.buttons[0], false);
        flags(ui, self.buttons[1], true);
        flags(ui, self.button_texts[0], false);
        flags(ui, self.button_texts[1], true);
    }

    /// `RefreshSaveList` over the roster its owner gave the window: a row
    /// per record that is not the restart save (only with the request's
    /// answer 1), and with saves that failed while away the error box ids
    /// 0x5cd over the window (`+0x338 = 3`, the edit box put down); then the
    /// next generated number, at most 0x100 rows into the lists, and the
    /// scroll bar's range and visibility.
    pub fn refresh_save_list(&mut self, ui: &mut Ui, id: Option<NodeId>) {
        let prefix = self.save_name_prefix.clone();
        let prefix = prefix.as_slice();
        self.entries.clear();
        if self.input.roster.status == 1 {
            self.entries = self
                .input
                .roster
                .rows
                .iter()
                .filter(|r| !r.is_restart)
                .cloned()
                .collect();
            if self.input.save_failures != 0 {
                self.confirm_mode = 3;
                with_edit(ui, self.descrip_edit, |e, ui, eid| {
                    e.edit.deactivate(ui, eid, false);
                });
                let _ = super::error::open(ui, IDS_SAVES_FAILED, id);
            }
        } else {
            neuron_core::diag::dump(
                neuron_core::diag::DumpFlags::ERROR,
                "Client\\NeuroNet\\NN_LoadSave.cpp(1094) : *** ERROR: Failed to retrieve available save games\n",
            );
        }
        // The largest N of the rows named <prefix>N, plus 1.
        let mut largest = 0i64;
        for row in &self.entries {
            if !row.name.starts_with(prefix) {
                continue;
            }
            let rest = &row.name[prefix.len()..];
            let Ok(text) = String::from_utf16(rest) else {
                continue;
            };
            let Ok(value) = text.parse::<i64>() else {
                continue;
            };
            if value > 1_000_000_000 || value <= largest {
                continue;
            }
            largest = value;
        }
        self.next_save_number = i32::try_from(largest).unwrap_or(0) + 1;
        let count = self.entries.len().min(LIST_ROWS);
        let count_i = i32::try_from(count).unwrap_or(0);
        let names: Vec<Vec<u16>> = self.entries[..count]
            .iter()
            .map(|r| r.name.clone())
            .collect();
        let times: Vec<Vec<u16>> = self.entries[..count]
            .iter()
            .map(|r| r.time.clone())
            .collect();
        with_list(ui, self.name_list, |l, ui| {
            l.item_count = count_i;
            for (i, t) in names.iter().enumerate() {
                l.set_item_text(ui, i32::try_from(i).unwrap_or(0), t);
            }
        });
        with_list(ui, self.time_list, |l, ui| {
            l.item_count = count_i;
            for (i, t) in times.iter().enumerate() {
                l.set_item_text(ui, i32::try_from(i).unwrap_or(0), t);
            }
        });
        // `count - rows + 1 <= 1`.
        let fits = count_i - self.visible_rows < 1;
        if let Some(s) = self.scroll {
            ui.with_widget(s, (), |w, _| {
                if let Some(s) = w.as_any_mut().downcast_mut::<UiScroll>() {
                    if fits {
                        s.set_range(0.0, 1.0);
                    } else {
                        s.set_range(0.0, count_i as f32);
                    }
                }
            });
        }
        flags(ui, self.scroll, !fits);
    }

    /// `SelectSave`: -1 clears the info panel (ids 0x595, the description
    /// emptied, save, main menu and resume on, load and delete greyed);
    /// a row shows its record, and the restart and autosave records can't
    /// be saved over or deleted.
    pub fn select_save(&mut self, ui: &mut Ui, index: i32) {
        if index == -1 {
            for value in self.info_values {
                prop(ui, value, ids(IDS_NO_VALUE));
            }
            with_edit(ui, self.descrip_edit, |e, ui, eid| {
                e.edit.clear_text(ui, eid)
            });
            self.set_buttons(ui, [true, false, false, true, true]);
            return;
        }
        let Some(row) = usize::try_from(index)
            .ok()
            .and_then(|i| self.entries.get(i))
            .cloned()
        else {
            // FDUMP "Invalid index" (D1181).
            return;
        };
        let details = &row.details;
        let text = |ui: &mut Ui, id: Option<NodeId>, t: Option<&Vec<u16>>| {
            prop(
                ui,
                id,
                Property::SetText(Some(t.map_or(EMPTY, Vec::as_slice))),
            );
        };
        text(ui, self.info_values[0], details.location_name.as_ref());
        let number = |n: i32| n.to_string().encode_utf16().collect::<Vec<u16>>();
        text(ui, self.info_values[1], Some(&number(details.money)));
        text(ui, self.info_values[2], Some(&number(details.rank)));
        text(ui, self.info_values[3], details.ship_name.as_ref());
        let name = row.name.clone();
        with_edit(ui, self.descrip_edit, |e, ui, eid| {
            e.edit.clear_text(ui, eid);
            e.edit.set_text(&name, None);
        });
        // A restart or an autosave record cannot be saved over or deleted.
        if row.is_restart || row.is_auto_save {
            self.set_buttons(ui, [false, true, false, true, true]);
        } else {
            self.set_buttons(ui, [true; 5]);
        }
    }

    fn set_buttons(&mut self, ui: &mut Ui, enabled: [bool; 5]) {
        for (index, on) in enabled.into_iter().enumerate() {
            prop(ui, self.button_texts[index], Property::Inactive(!on));
            self.button_enabled[index] = on;
        }
    }

    /// `ResumeAndDelete`: `NnModalResumeGame` (the server's tick resumed by
    /// the client as the call returns, the cursor flag put back), the mouse
    /// released and the window marked for deletion (its caller's, or the
    /// next `Update`'s).
    /// `ClearListsAndSelection`: both lists emptied with no selection, then
    /// `SelectSave(-1)`.
    fn clear_lists_and_selection(&mut self, ui: &mut Ui) {
        for list in [self.name_list, self.time_list] {
            with_list(ui, list, |l, _| {
                l.item_count = 0;
                l.selected_index = -1;
            });
        }
        self.select_save(ui, -1);
    }

    /// The selected row of the name list, `-1` for none.
    fn selected(&self, ui: &mut Ui) -> i32 {
        with_list(ui, self.name_list, |l, _| l.selected_index).unwrap_or(-1)
    }

    /// The entry at `index`, when there is one.
    fn entry(&self, index: i32) -> Option<&RosterRow> {
        usize::try_from(index)
            .ok()
            .and_then(|i| self.entries.get(i))
    }

    /// A list click (0xF001) or double click (0xF002): the row selected in
    /// the lists it fits, the date list following the name list, then
    /// `SelectSave`; a double click loads the row, in the load and story
    /// star modes only.
    fn pick(&mut self, ui: &mut Ui, id: NodeId, row: i32, double_click: bool) {
        if double_click && self.mode != MODE_LOAD && self.mode != MODE_STORY_STAR {
            return;
        }
        let names = with_list(ui, self.name_list, |l, _| l.item_count).unwrap_or(0);
        let times = with_list(ui, self.time_list, |l, _| l.item_count).unwrap_or(0);
        if row >= -1 {
            if row < names {
                with_list(ui, self.name_list, |l, _| l.selected_index = row);
            }
            if row < times {
                with_list(ui, self.time_list, |l, _| l.selected_index = row);
            }
        }
        let selected = self.selected(ui);
        if selected >= -1 && selected < times {
            with_list(ui, self.time_list, |l, _| l.selected_index = selected);
        }
        self.select_save(ui, selected);
        if double_click && selected != -1 {
            self.load_save(ui, id, selected);
        }
    }

    /// `SaveGame`: the selected row's record is the one overwritten, unless
    /// the name differs from the row's; no name gives the prefix and the
    /// next number. An overwrite asks first ("overwrite?", ids 0x706, style
    /// "ConfirmText", `+0x338 = 4`, the edit box and lists put down);
    /// otherwise the save is made.
    fn save_game(&mut self, ui: &mut Ui, id: NodeId) {
        let selected = self.selected(ui);
        let selected_row = self.entry(selected).cloned();
        if let Some(row) = &selected_row {
            self.overwrite_id.clone_from(&row.character_id);
        }
        let mut name = Vec::new();
        with_edit(ui, self.descrip_edit, |e, _, _| {
            name = e.edit.get_text(SAVE_NAME_CHARS).0;
        });
        self.save_name = name;
        if let Some(row) = &selected_row
            && row.name != self.save_name
        {
            self.overwrite_id.clear();
        }
        if self.save_name.is_empty() {
            self.save_name.clone_from(&self.save_name_prefix);
            self.save_name
                .extend(self.next_save_number.to_string().encode_utf16());
        }
        if !self.overwrite_id.is_empty() {
            let text = super::arrival_text::ids_text(ui.catalogs.as_deref(), IDS_OVERWRITE, 0x400);
            self.confirm_mode = 4;
            self.put_down(ui);
            super::confirm::open(ui, Some(id), &text, Some(b"ConfirmText"));
            return;
        }
        self.make_save(ui);
    }

    /// The save itself: the record id taken, the rows and lists cleared, the
    /// save gate closed, and the save asked of the client
    /// (`IServer::SaveGame`), which refills the window's list
    /// ([`refresh`]) and so reopens the gate at the next `Draw`.
    fn make_save(&mut self, ui: &mut Ui) {
        let character_id = std::mem::take(&mut self.overwrite_id);
        self.entries.clear();
        self.clear_lists_and_selection(ui);
        self.save_allowed = false;
        self.list_refreshed = false;
        ui.request(crate::client::ClientRequest::LoadSaveSave {
            character_id,
            description: self.save_name.clone(),
        });
    }

    /// `LoadSave(index)`: an index out of the rows reports an error;
    /// otherwise the record is queued to load (`QueueLoadGameCharacter`,
    /// told the autosave flag), the window closes and the screen fades in
    /// (the client's, as it takes the queued load).
    fn load_save(&mut self, ui: &mut Ui, id: NodeId, index: i32) {
        let Some(row) = self.entry(index).cloned() else {
            neuron_core::diag::dump(
                neuron_core::diag::DumpFlags::ERROR,
                &format!(
                    "Client\\NeuroNet\\NN_LoadSave.cpp(1282) : *** ERROR: Invalid index {index} for savegame\n"
                ),
            );
            return;
        };
        ui.request(crate::client::ClientRequest::QueueLoadGame {
            character_id: row.character_id,
            auto_save: row.is_auto_save,
        });
        self.resume_and_delete(ui, id);
    }

    /// A question's start: the edit box put down and both lists made
    /// unselectable.
    fn put_down(&mut self, ui: &mut Ui) {
        with_edit(ui, self.descrip_edit, |e, ui, eid| {
            e.edit.deactivate(ui, eid, false);
        });
        with_list(ui, self.name_list, |l, _| l.selectable = false);
        with_list(ui, self.time_list, |l, _| l.selectable = false);
    }

    fn resume_and_delete(&mut self, ui: &mut Ui, id: NodeId) {
        ui.request(crate::client::ClientRequest::ModalTick(false));
        ui.cursor_drawn = self.cursor_draw_flag;
        if self.control.captured {
            self.control.captured = false;
            ui.remove_capture(id);
        }
        self.close_pending = true;
    }

    fn button_text_for(&self, from: NodeId) -> Option<NodeId> {
        let index = self.buttons.iter().position(|b| *b == Some(from))?;
        self.button_texts[index]
    }
}

fn montage_mode(ui: &mut Ui, id: Option<NodeId>) {
    let Some(id) = id else { return };
    ui.with_widget(id, (), |w, _| {
        if let Some(b) = w.as_any_mut().downcast_mut::<ButtonWidget>() {
            b.button.montage_mode = 1;
        }
    });
}

impl Widget for NnLoadSave {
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
    /// `NN_LoadSave::Create`: the mode from the input, every child, the
    /// draw layer 110 and sub-layer 6, the event 0xf, `RefreshSaveList`
    /// and `SelectSave(-1)`; then `Win3D`'s.
    fn create(
        &mut self,
        ui: &mut Ui,
        id: NodeId,
        parent: Option<NodeId>,
        _payload: &mut Payload<'_>,
    ) -> bool {
        self.mode = self.input.mode;
        // The constructor's `bSaveAllowed` and `bListRefreshed`.
        self.save_allowed = true;
        self.list_refreshed = true;
        // The children are made with the window in its node (so that they
        // find it as their parent control), into a copy of its state.
        let mut built = NnLoadSave {
            input: std::mem::take(&mut self.input),
            mode: self.mode,
            ..NnLoadSave::default()
        };
        ui.lend(id, self, |ui| built.build(ui, id));
        let prefix = ui
            .catalogs
            .as_deref()
            .map(|c| {
                let mut buffer = vec![0u16; 0x100];
                let n = c.string_with_card_fallback_into(0x65d, &mut buffer);
                buffer.truncate(n);
                if let Some(end) = buffer.iter().position(|&u| u == 0) {
                    buffer.truncate(end);
                }
                buffer
            })
            .unwrap_or_default();
        built.control = std::mem::take(&mut self.control);
        built.save_allowed = true;
        built.list_refreshed = true;
        built.save_name_prefix = prefix;
        *self = built;
        if let Some(n) = ui.node_mut(id) {
            n.draw_layer = 0x6e;
            n.draw_sub_layer = 6;
        }
        // `NnModalPauseGame`: the server's tick held (the client's, as this
        // returns), the cursor flag kept and forced on.
        ui.request(crate::client::ClientRequest::ModalTick(true));
        self.cursor_draw_flag = ui.cursor_drawn;
        ui.cursor_drawn = true;
        ui.services.register_event(id, 0xf);
        self.refresh_save_list(ui, Some(id));
        self.select_save(ui, -1);
        ui.base_create(id, parent)
    }
    fn destroy(&mut self, ui: &mut Ui, id: NodeId) {
        base::destroy(ui, id, &mut self.control);
    }
    fn on_delete(&mut self, ui: &mut Ui, id: NodeId) {
        ui.services.unregister_event(id, 0xf);
        base::on_delete(ui, id, &mut self.control);
    }
    /// `Update`: `WinControl`'s; outside the main menu's question the row
    /// under the pointer in either list marked in both (`+0x80`); then a
    /// confirmed main menu posts `USER_EXIT_GAME` and closes, and a pending
    /// close deletes the window.
    fn update(&mut self, ui: &mut Ui, id: NodeId) {
        ui.base_update(id);
        if self.confirm_mode != 2 {
            let mut row = -1;
            let names = with_list(ui, self.name_list, |l, _| (l.hover_index, l.item_count));
            let times = with_list(ui, self.time_list, |l, _| (l.hover_index, l.item_count));
            if let Some((hover, _)) = names
                && hover != -1
            {
                row = hover;
            }
            if let Some((hover, _)) = times
                && hover != -1
            {
                row = hover;
            }
            if row >= -1 {
                if names.is_some_and(|(_, count)| row < count) {
                    with_list(ui, self.name_list, |l, _| l.field_80 = row);
                }
                if times.is_some_and(|(_, count)| row < count) {
                    with_list(ui, self.time_list, |l, _| l.field_80 = row);
                }
            }
        }
        if self.exit_to_main_menu {
            self.exit_to_main_menu = false;
            ui.post_command(0xc5);
            self.resume_and_delete(ui, id);
        }
        if self.close_pending {
            ui.lend(id, self, |ui| {
                ui.reparent(id, None);
                ui.delete_tree(id);
            });
        }
    }
    /// `Draw`: the software cursor forced on, the overlay batch flushed
    /// (`Win3DFlushBeforeOverlayDraw`), then `WinControl`'s.
    fn draw(&mut self, ui: &mut Ui, id: NodeId, host: &mut dyn DrawHost) {
        if !ui.cursor_drawn {
            ui.cursor_drawn = true;
        }
        host.flush_before_overlay();
        ui.draw_children(id, host);
        if self.list_refreshed {
            self.save_allowed = true;
        }
    }
    fn mouse_event(&mut self, ui: &mut Ui, id: NodeId, event: MouseButton) -> bool {
        base::mouse_event(ui, id, self, event)
    }
    /// `Slot23`: `NN_Confirm`'s answer (0x3006), the edit box's Escape
    /// (0xF003, `OnEvent(USER_CANCEL)`: closed outside the story star mode)
    /// and Enter (0xF004: a save, when allowed in the save mode) go on to
    /// `SetProperty`. Always false.
    fn broadcast(&mut self, ui: &mut Ui, id: NodeId, msg: u32, a: u32, b: u32) -> bool {
        match msg {
            super::confirm::MSG_ANSWER => {
                self.property(ui, id, Property::Other(0x3006, a as usize, b as usize));
            }
            0xf003 if self.mode != MODE_STORY_STAR => self.resume_and_delete(ui, id),
            0xf004 if self.save_allowed && self.mode == MODE_SAVE => self.save_game(ui, id),
            _ => {}
        }
        false
    }
    /// The lists' picks (their slot 23's 0xF001 and 0xF002) and the edit
    /// box's Escape and Enter (0xF003, 0xF004).
    fn child_message(
        &mut self,
        ui: &mut Ui,
        id: NodeId,
        message: &neuron_client::ui::tree::ChildMessage,
    ) -> bool {
        use neuron_client::ui::tree::ChildMessage;
        match message {
            ChildMessage::ListPick {
                double_click,
                index,
                ..
            } => self.pick(ui, id, *index, *double_click),
            ChildMessage::EditEscape { .. } => {
                let _ = self.broadcast(ui, id, 0xf003, 0, 0);
            }
            ChildMessage::EditEnter { .. } => {
                let _ = self.broadcast(ui, id, 0xf004, 0, 0);
            }
            _ => return false,
        }
        false
    }
    /// `SetProperty`: the lists' click (0xF001: the row in both lists and
    /// `SelectSave`), the close (0x26), main menu and resume buttons, the
    /// confirmation's answer for the main menu (0x3006), the buttons' hover
    /// (0x2c, 0x2d) and the scroll (0x3e). Save, load, delete and the double
    /// click are D1181's. Nothing reaches `WinControl`'s.
    fn property(&mut self, ui: &mut Ui, id: NodeId, property: Property<'_>) -> isize {
        match property {
            Property::FromChild {
                msg: 0xf001, value, ..
            } => {
                self.pick(ui, id, value, false);
                0
            }
            Property::FromChild {
                msg: 0xf002, value, ..
            } => {
                self.pick(ui, id, value, true);
                0
            }
            // The save button (0).
            Property::FromChild {
                msg: 0x26, from, ..
            } if Some(from) == self.buttons[0] => {
                if self.button_enabled[0] {
                    self.save_game(ui, id);
                }
                0
            }
            // The load button (1): the selected row.
            Property::FromChild {
                msg: 0x26, from, ..
            } if Some(from) == self.buttons[1] => {
                let selected = self.selected(ui);
                if self.button_enabled[1] && selected != -1 {
                    self.load_save(ui, id, selected);
                }
                0
            }
            // The delete button (2): "delete <name>?" (ids 0x75c with the
            // row's name), style "ConfirmPlayerText", the edit box put down.
            Property::FromChild {
                msg: 0x26, from, ..
            } if Some(from) == self.buttons[2] => {
                let selected = self.selected(ui);
                if !self.button_enabled[2] || selected == -1 {
                    return 0;
                }
                let name = self
                    .entry(selected)
                    .map(|r| r.name.clone())
                    .unwrap_or_default();
                self.confirm_mode = 1;
                with_edit(ui, self.descrip_edit, |e, ui, eid| {
                    e.edit.deactivate(ui, eid, false);
                });
                let format =
                    super::arrival_text::ids_text(ui.catalogs.as_deref(), IDS_DELETE, 0x400);
                let text = format_name(&format, &name);
                super::confirm::open(ui, Some(id), &text, Some(b"ConfirmPlayerText"));
                0
            }
            Property::FromChild {
                msg: 0x26, from, ..
            } if Some(from) == self.close_button => {
                self.resume_and_delete(ui, id);
                0
            }
            // The main menu button (3): "quit to the main menu?" (ids
            // 0x75b) under the window, the edit box deactivated and both
            // lists unselectable while it is up.
            Property::FromChild {
                msg: 0x26, from, ..
            } if Some(from) == self.buttons[3] => {
                if self.button_enabled[3] {
                    let text = super::arrival_text::ids_text(ui.catalogs.as_deref(), 0x75b, 0x400);
                    self.confirm_mode = 2;
                    with_edit(ui, self.descrip_edit, |e, ui, eid| {
                        e.edit.deactivate(ui, eid, false);
                    });
                    with_list(ui, self.name_list, |l, _| l.selectable = false);
                    with_list(ui, self.time_list, |l, _| l.selectable = false);
                    super::confirm::open(ui, Some(id), &text, None);
                }
                0
            }
            // The resume button (4): `NnModalResumeGame`, the window closed.
            Property::FromChild {
                msg: 0x26, from, ..
            } if Some(from) == self.buttons[4] => {
                if self.button_enabled[4] {
                    self.resume_and_delete(ui, id);
                }
                0
            }
            // `NN_Confirm`'s answer to the question `+0x338` names: the main
            // menu's yes closes at the next `Update`; then the question is
            // over (the edit box back, both lists selectable). (The delete's
            // and the overwrite's are D1181's.)
            Property::Other(0x3006, a, _) => {
                match self.confirm_mode {
                    // Delete the selected record: its id taken, the rows and
                    // lists cleared, and the delete asked of the client
                    // (`G_LoginMgr.DestroyCharacter`), which refills the
                    // list ([`refresh`]).
                    1 if a == 1 => {
                        let selected = self.selected(ui);
                        if let Some(row) = self.entry(selected).cloned() {
                            self.entries.clear();
                            self.clear_lists_and_selection(ui);
                            ui.request(crate::client::ClientRequest::LoadSaveDelete(
                                row.character_id,
                            ));
                        }
                    }
                    2 if a == 1 => self.exit_to_main_menu = true,
                    // The overwrite: the save the question held back.
                    4 if a == 1 => self.make_save(ui),
                    1..=4 => {}
                    mode => neuron_core::diag::dump(
                        neuron_core::diag::DumpFlags::ERROR,
                        &format!(
                            "Client\\NeuroNet\\NN_LoadSave.cpp(732) : *** ERROR: Invalid confirmation mode {mode}\n"
                        ),
                    ),
                }
                self.confirm_mode = 0;
                with_edit(ui, self.descrip_edit, |e, ui, eid| e.edit.activate(ui, eid));
                with_list(ui, self.name_list, |l, _| l.selectable = true);
                with_list(ui, self.time_list, |l, _| l.selectable = true);
                0
            }
            Property::FromChild {
                msg: 0x2c, from, ..
            } => {
                if let Some(t) = self.button_text_for(from)
                    && ui.node(t).is_some_and(|n| n.flags & 1 != 0)
                {
                    ui.property(t, Property::Other(0x51, 1, 0));
                }
                0
            }
            Property::FromChild {
                msg: 0x2d, from, ..
            } => {
                if let Some(t) = self.button_text_for(from)
                    && ui.node(t).is_some_and(|n| n.flags & 1 != 0)
                {
                    ui.property(t, Property::Other(0x51, 0, 0));
                    ui.property(t, Property::Colour(HUD_CHROME_RGBA, false));
                }
                0
            }
            Property::ScrollChanged(_, first) => {
                with_list(ui, self.name_list, |l, _| l.first_visible = first);
                with_list(ui, self.time_list, |l, _| l.first_visible = first);
                0
            }
            _ => 0,
        }
    }
}

/// `WINFACTORY<NN_LoadSave>`.
pub fn register(factory: &mut Factory) {
    factory.register(CLASS_NAME, || Box::new(NnLoadSave::default()));
}

/// `Win3DFindByClassName("NN_LoadSave")`.
#[must_use]
pub fn find(ui: &Ui) -> Option<NodeId> {
    ui.find_by_class_name(CLASS)
}

/// The window's list after the client served its save or delete: the new
/// roster and failure count, `RefreshSaveList`, and (after a save)
/// `bListRefreshed`, which reopens the save gate at the next `Draw`.
pub fn refresh(ui: &mut Ui, roster: Roster, save_failures: u32) {
    let Some(id) = find(ui) else {
        return;
    };
    ui.with_widget(id, (), |w, ui| {
        if let Some(w) = w.as_any_mut().downcast_mut::<NnLoadSave>() {
            w.input.roster = roster;
            w.input.save_failures = save_failures;
            w.refresh_save_list(ui, Some(id));
            w.list_refreshed = true;
        }
    });
}

/// `OpenNnLoadSave(mode)`: nothing while an `NN_LoadSave` exists;
/// otherwise `WinFactoryCreate("NN_LoadSave", "NN_LoadSave", 0, &mode)` with
/// `input`, slot 42's 0x42 with a zero offset (the window at its position,
/// each list at the window's position plus its offset) and the mouse
/// captured.
pub fn open(ui: &mut Ui, input: LoadSaveInput) -> Option<NodeId> {
    if find(ui).is_some() {
        return None;
    }
    let window = NnLoadSave {
        input,
        ..NnLoadSave::default()
    };
    let id = ui.create(Box::new(window), Some(CLASS_NAME), None, &mut Payload::None)?;
    if let Some(n) = ui.node_mut(id) {
        n.set_name(Some(CLASS));
    }
    let mut lists = None;
    ui.with_widget(id, (), |w, ui| {
        if let Some(l) = w.as_any_mut().downcast_mut::<NnLoadSave>() {
            base::set_offset(ui, id, l, Vector::ZERO);
            let position = ui.node(id).map_or(Vector::ZERO, |n| n.position);
            l.set_position(ui, id, position);
            lists = Some((
                position,
                [
                    (l.name_list, l.name_list_offset),
                    (l.time_list, l.time_list_offset),
                ],
            ));
            base::capture_mouse(ui, id, &mut l.control);
        }
    });
    if let Some((position, lists)) = lists {
        for (list, offset) in lists {
            let Some(list) = list else { continue };
            // FADD float per component.
            let at = v(
                (f64::from(position.x) + f64::from(offset.x)) as f32,
                (f64::from(position.y) + f64::from(offset.y)) as f32,
                (f64::from(position.z) + f64::from(offset.z)) as f32,
            );
            ui.set_position(list, at);
        }
    }
    Some(id)
}

/// `OnEvent`'s `USER_CANCEL` on the window `id`: outside mode 3 it closes
/// (the owner deletes it); taken either way.
pub fn cancel(ui: &mut Ui, id: NodeId) -> bool {
    let Some(mode) = ui.widget::<NnLoadSave>(id).map(|w| w.mode) else {
        return false;
    };
    if mode != MODE_STORY_STAR {
        ui.with_widget(id, (), |w, ui| {
            if let Some(w) = w.as_any_mut().downcast_mut::<NnLoadSave>() {
                w.resume_and_delete(ui, id);
            }
        });
        ui.reparent(id, None);
        ui.delete_tree(id);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::ClientRequest::{self, ModalTick};
    use neuron_client::ui::tree::PostedCommand;
    use neuron_client::ui::widescreen::Surface;

    /// The requests the window made, the client's and the posted commands.
    #[derive(Debug, PartialEq)]
    enum Asked {
        Client(ClientRequest),
        Posted(u32),
    }

    fn asked(ui: &mut Ui) -> Vec<Asked> {
        let mut asked = Vec::new();
        ui.drain_requests(&mut |_, request| {
            let request = match request.downcast::<ClientRequest>() {
                Ok(r) => Asked::Client(*r),
                Err(other) => Asked::Posted(
                    other
                        .downcast::<PostedCommand>()
                        .expect("a command")
                        .command,
                ),
            };
            asked.push(request);
        });
        asked
    }

    /// The save window opened over an empty roster with the cursor off.
    fn opened(mode: i32) -> (Ui, NodeId) {
        let mut ui = Ui::new(Surface::new(1024, 768));
        ui.cursor_drawn = false;
        let input = LoadSaveInput {
            mode,
            roster: Roster::default(),
            save_failures: 0,
        };
        let id = open(&mut ui, input).expect("NN_LoadSave");
        (ui, id)
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    /// Two saves, the second an autosave, under `mode`.
    fn with_saves(mode: i32) -> (Ui, NodeId) {
        let mut ui = Ui::new(Surface::new(1024, 768));
        let row = |name: &str, id: &[u8], auto: bool| RosterRow {
            name: wide(name),
            time: wide("today"),
            character_id: id.to_vec(),
            is_auto_save: auto,
            ..RosterRow::default()
        };
        let input = LoadSaveInput {
            mode,
            roster: Roster {
                status: 1,
                rows: vec![row("Trent", b"save1", false), row("Auto", b"auto", true)],
            },
            save_failures: 0,
        };
        let id = open(&mut ui, input).expect("NN_LoadSave");
        let _ = asked(&mut ui);
        (ui, id)
    }

    /// PT208: the scroll bar's arrow held down takes the list of saves
    /// along, both of its columns.
    #[test]
    fn a_held_scroll_arrow_takes_the_saves_along() {
        let mut ui = Ui::new(Surface::new(1024, 768));
        let row = |i: u32| RosterRow {
            name: wide(&format!("Save {i}")),
            ..RosterRow::default()
        };
        let input = LoadSaveInput {
            mode: MODE_LOAD,
            roster: Roster {
                status: 1,
                rows: (0..60).map(row).collect(),
            },
            save_failures: 0,
        };
        let id = open(&mut ui, input).expect("NN_LoadSave");
        ui.frame_time = 1.0 / 30.0;
        let w = ui.widget::<NnLoadSave>(id).unwrap();
        let (bar, lists) = (w.scroll.unwrap(), [w.name_list, w.time_list]);
        let firsts = |ui: &mut Ui| {
            ui.draw_all(&mut neuron_client::ui::tree::QuadHost::default());
            lists.map(|l| with_list(ui, l, |l, _| l.first_visible))
        };
        assert_eq!(firsts(&mut ui), [Some(0), Some(0)]);
        let hold = ui.widget_mut::<UiScroll>(bar).unwrap();
        (hold.drag_part, hold.repeat_timer) = (1, -0.1);
        for first in 1..=3 {
            assert_eq!(firsts(&mut ui), [Some(first), Some(first)]);
        }
    }

    fn pick_row(ui: &mut Ui, id: NodeId, index: i32, double_click: bool) {
        let from = ui
            .widget::<NnLoadSave>(id)
            .unwrap()
            .name_list
            .expect("the list");
        let _ = ui.send_child_message(
            id,
            &neuron_client::ui::tree::ChildMessage::ListPick {
                from,
                double_click,
                text: None,
                index,
            },
        );
    }

    #[test]
    fn the_delete_question_names_the_save() {
        let format = wide("Delete %s? 100%%");
        assert_eq!(
            format_name(&format, &wide("Trent")),
            wide("Delete Trent? 100%")
        );
        assert_eq!(format_name(&wide("%ls!"), &wide("A")), wide("A!"));
    }

    #[test]
    fn a_new_save_is_asked_of_the_client_and_the_refill_reopens_the_gate() {
        let (mut ui, id) = with_saves(MODE_SAVE);
        let w = ui.widget::<NnLoadSave>(id).unwrap();
        assert_eq!(w.entries.len(), 2);
        assert_eq!(w.next_save_number, 1);
        click(&mut ui, id, 0);
        // No row selected and no name: the prefix (none here) and the next
        // number, a new record.
        assert_eq!(
            asked(&mut ui),
            [Asked::Client(ClientRequest::LoadSaveSave {
                character_id: Vec::new(),
                description: wide("1"),
            })]
        );
        let w = ui.widget::<NnLoadSave>(id).unwrap();
        assert!(w.entries.is_empty() && !w.save_allowed && !w.list_refreshed);
        // Enter cannot save while the gate is shut.
        let _ = ui.send_broadcast(id, 0xf004, 0, 0);
        assert!(asked(&mut ui).is_empty());
        // The client's refill, then the next draw.
        let rows = vec![RosterRow {
            name: wide("1"),
            character_id: b"new".to_vec(),
            ..RosterRow::default()
        }];
        refresh(&mut ui, Roster { status: 1, rows }, 0);
        let w = ui.widget::<NnLoadSave>(id).unwrap();
        assert_eq!((w.entries.len(), w.next_save_number), (1, 2));
        assert!(w.list_refreshed && !w.save_allowed);
        let mut host = neuron_client::ui::tree::QuadHost::default();
        ui.draw_node(id, &mut host);
        assert!(ui.widget::<NnLoadSave>(id).unwrap().save_allowed);
        let _ = ui.send_broadcast(id, 0xf004, 0, 0);
        assert!(matches!(
            asked(&mut ui)[..],
            [Asked::Client(ClientRequest::LoadSaveSave { .. })]
        ));
    }

    #[test]
    fn an_overwrite_saves_over_the_record_once_confirmed() {
        let (mut ui, id) = with_saves(MODE_SAVE);
        ui.with_widget(id, (), |w, _| {
            let w = w.as_any_mut().downcast_mut::<NnLoadSave>().unwrap();
            w.confirm_mode = 4;
            w.overwrite_id = b"save1".to_vec();
            w.save_name = wide("Trent");
        });
        let _ = ui.send_broadcast(id, super::super::confirm::MSG_ANSWER, 1, 0);
        assert_eq!(
            asked(&mut ui),
            [Asked::Client(ClientRequest::LoadSaveSave {
                character_id: b"save1".to_vec(),
                description: wide("Trent"),
            })]
        );
        assert_eq!(ui.widget::<NnLoadSave>(id).unwrap().confirm_mode, 0);
    }

    #[test]
    fn the_delete_asks_first_and_a_yes_asks_the_client() {
        let (mut ui, id) = with_saves(MODE_SAVE);
        pick_row(&mut ui, id, 0, false);
        click(&mut ui, id, 2);
        assert!(super::super::confirm::find(&ui).is_some(), "the question");
        assert_eq!(ui.widget::<NnLoadSave>(id).unwrap().confirm_mode, 1);
        let _ = ui.send_broadcast(id, super::super::confirm::MSG_ANSWER, 1, 0);
        assert_eq!(
            asked(&mut ui),
            [Asked::Client(ClientRequest::LoadSaveDelete(
                b"save1".to_vec()
            ))]
        );
        assert!(ui.widget::<NnLoadSave>(id).unwrap().entries.is_empty());
        // An autosave cannot be deleted: the button is greyed.
        pick_row(&mut ui, id, 1, false);
        assert!(!ui.widget::<NnLoadSave>(id).unwrap().button_enabled[2]);
    }

    #[test]
    fn a_double_click_loads_in_the_load_mode_only() {
        let (mut ui, id) = with_saves(MODE_SAVE);
        pick_row(&mut ui, id, 1, true);
        assert!(asked(&mut ui).is_empty(), "no load in the save mode");

        let (mut ui, id) = with_saves(MODE_LOAD);
        pick_row(&mut ui, id, 1, true);
        assert_eq!(
            asked(&mut ui),
            [
                Asked::Client(ClientRequest::QueueLoadGame {
                    character_id: b"auto".to_vec(),
                    auto_save: true,
                }),
                Asked::Client(ModalTick(false)),
            ]
        );
        assert!(ui.widget::<NnLoadSave>(id).unwrap().close_pending);
    }

    #[test]
    fn failed_saves_raise_the_error_over_the_window() {
        let mut ui = Ui::new(Surface::new(1024, 768));
        super::super::error::register(&mut ui.factory);
        let input = LoadSaveInput {
            mode: MODE_LOAD,
            roster: Roster {
                status: 1,
                rows: Vec::new(),
            },
            save_failures: 2,
        };
        let id = open(&mut ui, input).expect("NN_LoadSave");
        assert_eq!(ui.widget::<NnLoadSave>(id).unwrap().confirm_mode, 3);
        let error = super::super::error::find(&ui).expect("the error box");
        assert_eq!(ui.parent(error), Some(id));
    }

    fn click(ui: &mut Ui, id: NodeId, button: usize) {
        let from = ui.widget::<NnLoadSave>(id).unwrap().buttons[button].expect("the button");
        let _ = ui.property(
            id,
            Property::FromChild {
                msg: 0x26,
                from,
                value: 0,
            },
        );
    }

    #[test]
    fn the_window_holds_the_tick_and_resume_gives_it_back() {
        let (mut ui, id) = opened(MODE_LOAD);
        assert!(ui.cursor_drawn, "forced on");
        assert_eq!(asked(&mut ui), [Asked::Client(ModalTick(true))]);
        click(&mut ui, id, 4);
        assert!(!ui.cursor_drawn, "the flag it found put back");
        assert_eq!(asked(&mut ui), [Asked::Client(ModalTick(false))]);
        ui.update_node(id);
        assert!(!ui.contains(id), "deleted at its update");
    }

    #[test]
    fn the_main_menu_asks_first_and_a_yes_exits_at_the_next_update() {
        let (mut ui, id) = opened(MODE_SAVE);
        let _ = asked(&mut ui);
        click(&mut ui, id, 3);
        let dialog = super::super::confirm::find(&ui).expect("NN_Confirm");
        assert_eq!(ui.parent(dialog), Some(id));
        let w = ui.widget::<NnLoadSave>(id).unwrap();
        assert_eq!(w.confirm_mode, 2);
        let (names, times) = (w.name_list, w.time_list);
        let selectable = |ui: &mut Ui, list| with_list(ui, list, |l, _| l.selectable);
        assert_eq!(selectable(&mut ui, names), Some(false));
        assert_eq!(selectable(&mut ui, times), Some(false));
        // A no: the question over, nothing more.
        let _ = ui.send_broadcast(id, super::super::confirm::MSG_ANSWER, 0, 0);
        assert_eq!(ui.widget::<NnLoadSave>(id).unwrap().confirm_mode, 0);
        assert_eq!(selectable(&mut ui, names), Some(true));
        ui.update_node(id);
        assert!(ui.contains(id));
        assert!(asked(&mut ui).is_empty());
        // A yes: USER_EXIT_GAME and the tick resumed at the next update.
        click(&mut ui, id, 3);
        let _ = ui.send_broadcast(id, super::super::confirm::MSG_ANSWER, 1, 0);
        assert!(ui.contains(id));
        ui.update_node(id);
        assert_eq!(
            asked(&mut ui),
            [Asked::Posted(0xc5), Asked::Client(ModalTick(false))]
        );
        assert!(!ui.contains(id));
    }

    #[test]
    fn the_steps_are_taken_in_the_53_bit_registers() {
        // FSUB float: the difference of the two floats, rounded once.
        let button_y = bits(0x3e8a_3d71);
        let expect = (f64::from(button_y) - f64::from(bits(0x3dbb_98c8))) as f32;
        assert_eq!(sub(button_y, 0x3dbb_98c8), expect);
        assert_eq!(add(1.0, 0x3f80_0000), 2.0);
    }
}
