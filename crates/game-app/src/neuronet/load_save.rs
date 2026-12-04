//! The NeuroNet load and save window (`nn_load_save.cpp`, the factory class
//! "NN_LoadSave"): the pause menu's save and load (modes 2 and 1) and the
//! mission log's load with no way back (mode 3). A list of the saved
//! characters (two embedded list boxes, the names and the dates), the info
//! panel of the selected one, the description edit box in save mode and
//! the save, load, delete, main menu and resume buttons.
//!
//! The port so far: the construction (`Create`, with `RefreshSaveList` over
//! the roster its owner gives it and `SelectSave(-1)`), [`open`]
//! (`OpenNnLoadSave`'s make, offset, the lists' positions and the mouse
//! capture), `SelectSave` of a row, the list clicks, the scroll, the
//! buttons' hover and `OnEvent`'s close on `USER_CANCEL`. Left for later
//! (D1181): the save itself and its overwrite question (`IServer::SaveGame`),
//! the load (`QueueLoadGameCharacter` and the fade), the delete and main menu
//! questions and their answers (`NN_Confirm`, `G_LoginMgr.DestroyCharacter`,
//! `USER_EXIT_GAME`), the failed-saves error (`NN_Error`), the roster's
//! request (`G_LoginMgr.RequestCharacterInfo`, the dates through the
//! locale, D1110 and D1301), the server tick and the cursor flag
//! (`NnModalPauseGame`, `NnModalResumeGame`), the hover row in `Update`,
//! and `Draw`'s overlay flush and save gate.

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
    /// answer 1), the next generated number, at most 0x100 rows into the
    /// lists, and the scroll bar's range and visibility. (The failed-saves
    /// error is D1181's.)
    pub fn refresh_save_list(&mut self, ui: &mut Ui, prefix: &[u16]) {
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
        self.refresh_save_list(ui, &prefix);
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
    }
    fn mouse_event(&mut self, ui: &mut Ui, id: NodeId, event: MouseButton) -> bool {
        base::mouse_event(ui, id, self, event)
    }
    /// `Slot23`: `NN_Confirm`'s answer (0x3006) goes on to `SetProperty`.
    /// (The lists' clicks reach it as their own properties.) Always false.
    fn broadcast(&mut self, ui: &mut Ui, id: NodeId, msg: u32, a: u32, b: u32) -> bool {
        if msg == super::confirm::MSG_ANSWER {
            self.property(ui, id, Property::Other(0x3006, a as usize, b as usize));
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
                let row = value;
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
                let selected = with_list(ui, self.name_list, |l, _| l.selected_index).unwrap_or(-1);
                if selected >= -1 && selected < times {
                    with_list(ui, self.time_list, |l, _| l.selected_index = selected);
                }
                self.select_save(ui, selected);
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
                if self.confirm_mode == 2 && a == 1 {
                    self.exit_to_main_menu = true;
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
        };
        let id = open(&mut ui, input).expect("NN_LoadSave");
        (ui, id)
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
