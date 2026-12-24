//! The preferences window's edits (`nn_preferences.cpp`): the messages of
//! `SetProperty` (`:470-860`) past the column's clicks, the option setters
//! (`SetSliderOption`, `SetToggleOption`, `UpdateDirty`, `Revert`), the
//! "apply changes?", video mode and key dialogs, the video mode's change
//! (`TryApplyVideoMode`) and the key binding (`BeginKeyCapture`,
//! `TryBindKey`, `KeyEvent`, `MouseEvent`).
//!
//! What the reference does to the client's globals here (the performance
//! options' writes, the key map's bindings, `SaveUserKeyMapIni`,
//! `SetRenderModeWithFallback`, `IServer::ReqDifficultyScale`) is done on
//! the window's context and recorded in [`super::PreferencesChanges`] for
//! the client to take.

use neuron_client::ui::message::{KeyMods, MouseButton};
use neuron_client::ui::tree::{NodeId, Property, Ui, VISIBLE};
use neuron_core::msvcrt::{format_f, text_mode_write};
use neuron_core::num::trunc_to_i32;

use super::{
    GREY, IDLE, KEY_ROWS, MODE_COUNT, OPTION_ROWS, PreferencesState, hide, ids_text, property,
    property_other, r, set_text, set_text_ids, show, text_colour, wide, with_text, with_wire,
};
use crate::keymap::names::format_binding_name;
use crate::keymap::{KEY_MAP_PATH, KeyBinding};
use crate::perf_options::PerfOptions;
use crate::preferences::{KeyRow, KeyRowKey, PrefOption};

/// The keys `TryBindKey` refuses (Shift, Ctrl, Alt, Esc, F1, -1, LWin,
/// RWin).
const FORBIDDEN_KEYS: [i32; 8] = [0x10, 0x11, 0x12, 0x1b, 0x70, -1, 0x5b, 0x5c];

/// The audio page's three preview sounds.
const PREVIEW_SLOTS: [u32; 3] = [0x1e, 0x1f, 0x20];

/// `Source == Control` for a control that was made.
fn is(source: Option<NodeId>, control: Option<NodeId>) -> bool {
    control.is_some() && source == control
}

fn binding(key: KeyRowKey) -> KeyBinding {
    KeyBinding {
        virtual_key: key.virtual_key,
        modifiers: key.modifiers,
    }
}

impl PreferencesState {
    // ---- the performance options -------------------------------------------

    /// `SetPerfOptionValue` on option `index`.
    fn set_perf(&mut self, index: usize, value: f32) {
        self.ctx.perf.set_value(index, value);
        self.changes.client = true;
    }

    /// The device ability the gamma (1) and environment map (8) rows need.
    fn ability_missing(&self, id: i32) -> bool {
        match id {
            0x534 => self.ctx.gamma_ability == 0,
            0x657 => self.ctx.environment_map_ability == 0,
            _ => false,
        }
    }

    fn by_ids(id: i32) -> Option<usize> {
        u32::try_from(id).ok().and_then(PerfOptions::find_by_ids)
    }

    /// The row of the video mode cycle on the general page (`OptionsA`'s
    /// first 0x536 of the fourteen), -1 for none.
    fn video_mode_row(&self) -> i32 {
        (0..OPTION_ROWS)
            .find(|&i| self.lists.interface.get(i).copied().unwrap_or_default().id == 0x536)
            .map_or(-1, |i| i32::try_from(i).unwrap_or(-1))
    }

    fn row_control(list: &[Option<NodeId>; OPTION_ROWS], row: i32) -> Option<NodeId> {
        usize::try_from(row)
            .ok()
            .and_then(|r| list.get(r).copied().flatten())
    }

    /// `SetSliderOption(id, value, row)`: the option takes `value`
    /// hundredths (its partners too), the row's caption and preview follow
    /// (row -1: none), then `UpdateDirty(-1, -1)`.
    #[allow(clippy::too_many_lines)]
    pub(super) fn set_slider_option(&mut self, ui: &mut Ui, id: i32, value: i32, row: i32) {
        if self.ability_missing(id) {
            return;
        }
        let option = Self::by_ids(id);
        if let Some(index) = option
            && id != 0x57f
        {
            let scaled = r(f64::from(value) * 0.01);
            self.set_perf(index, scaled);
            let partners: &[i32] = match id {
                0x538 => &[0x583],
                0x539 => &[0x584],
                0x57c => &[0x57d, 0x5ca],
                _ => &[],
            };
            for &partner in partners {
                if let Some(p) = Self::by_ids(partner) {
                    self.set_perf(p, scaled);
                }
            }
        }

        let small = Self::row_control(&self.c.small_text, row);
        match id {
            0x581 if row >= 0 => ui.services.play_ui_sound_slot_flag1(0x1e),
            0x583 if row >= 0 => ui.services.play_ui_sound_slot_flag1(0x21),
            0x584 if row >= 0 => ui.services.play_ui_sound_slot_flag1(0x22),
            0x538 if row >= 0 => ui.services.play_ui_sound_slot_flag1(0x1f),
            0x539 if row >= 0 => {
                // The preview plays only when no background music is bound
                // (`BindClientBackgroundMusic`, asked now).
                if !ui.services.background_music_bound() {
                    ui.services.play_ui_sound_slot_flag1(0x20);
                }
            }
            0x687 => {
                if row >= 0 {
                    set_text(ui, small, &wide(&value.to_string()));
                }
            }
            0x767 => self.apply_preset(ui, value),
            0x534 => {
                if row >= 0 {
                    let text = format_f(f64::from(value) * f64::from(0.01_f32), 2);
                    set_text(ui, small, &wide(&text));
                }
            }
            0x536 => {
                // A negative value ends the call (no dirty update).
                if value < 0 {
                    return;
                }
                let found = (0..MODE_COUNT)
                    .rfind(|&m| self.cycle_index[m] == value)
                    .unwrap_or(0);
                let mode = self.modes[found];
                self.sel_width = mode.width;
                let mut text = format!("{} x {}", mode.width, mode.height);
                if self.big_vram {
                    self.sel32 = mode.bpp == 0x20;
                    text = format!("{text} x {}", if self.sel32 { 32 } else { 16 });
                }
                if row >= 0 {
                    set_text(ui, self.c.video_mode_text, &wide(&text));
                    self.refresh_rows(ui, 0x57e);
                }
            }
            0x57f => {
                // DIFFICULTY_SCALE = value * 0.5 when it differs from the
                // applied scale; then the server hears of it.
                let scale = r(f64::from(value) * 0.5);
                #[allow(clippy::float_cmp)]
                if self.ctx.perf.difficulty_slot() != scale {
                    if let Some(index) = option {
                        self.set_perf(index, scale);
                    }
                    self.changes.difficulty_scale = Some(scale);
                }
                if row >= 0 {
                    // The reference keeps the buffer as it was for any
                    // other value; the port blanks it (as the C++ port).
                    let text = match u32::try_from(value) {
                        Ok(v) if v <= 3 => ids_text(ui, 0x702 + v),
                        _ => Vec::new(),
                    };
                    set_text(ui, small, &text);
                }
            }
            _ => {}
        }
        self.update_dirty(ui, -1, -1.0);
    }

    /// `SetSliderOption(0x767, value)`'s preset: every video row with a
    /// range follows, then `general_graphics`.
    fn apply_preset(&mut self, ui: &mut Ui, value: i32) {
        let mut index = 0;
        while let Some(entry) = self.lists.video.get(index).copied() {
            index += 1;
            if entry.min == -1 || entry.id == 0x767 {
                continue;
            }
            if entry.slider {
                if value <= entry.min {
                    self.set_slider_option(ui, entry.id, 0, -1);
                } else if value >= entry.max {
                    self.set_slider_option(ui, entry.id, 100, -1);
                } else {
                    let scale = 100.0 / f64::from(entry.max - entry.min);
                    let v = trunc_to_i32(scale * f64::from(value - entry.min));
                    self.set_slider_option(ui, entry.id, v, -1);
                }
            } else {
                let on = i32::from(value >= entry.min && value <= entry.max);
                self.set_toggle_option(ui, entry.id, on, -1);
            }
        }
        if let Some(general) = PerfOptions::find(b"general_graphics") {
            self.set_perf(general, r(f64::from(value) * 0.01));
        }
        if self.lists.seed_mode {
            self.refresh_rows(ui, 0x767);
        } else {
            self.applying_preset = true;
            self.refresh_rows(ui, -1);
            self.applying_preset = false;
        }
    }

    /// `SetToggleOption(id, value, row)`: the option on (above 0.999) or
    /// off, the row's caption (row -1: the last toggle button, as the
    /// reference's unchecked index lands there), the video mode's apply
    /// (0x57e), then `UpdateDirty(id, on)`.
    pub(super) fn set_toggle_option(&mut self, ui: &mut Ui, id: i32, value: i32, row: i32) {
        if self.ability_missing(id) {
            return;
        }
        let on = f64::from(value) > 0.999;
        let state = if on { 1.0 } else { 0.0 };
        if let Some(index) = Self::by_ids(id) {
            self.set_perf(index, state);
            if !self.lists.seed_mode {
                let text = ids_text(ui, if on { 0x65f } else { 0x67a });
                let slot = if row >= 0 {
                    Self::row_control(&self.c.opt_toggle_text, row)
                } else {
                    Self::row_control(&self.c.opt_toggle, 14 + row)
                };
                set_text(ui, slot, &text);
            }
        }
        if id == 0x57e {
            if self.try_apply_video_mode(self.sel_width, self.sel32) {
                self.video_confirm = true;
                let text = ids_text(ui, 0x778);
                with_text(ui, self.c.dialog_text[0], |t, ui, id| {
                    t.set_text(ui, id, Some(&text));
                });
                let text = ids_text(ui, 0x779);
                with_text(ui, self.c.dialog_text[1], |t, ui, id| {
                    t.set_text(ui, id, Some(&text));
                });
                self.show_key_dialog(ui);
                for t in self.c.opt_text {
                    property_other(ui, t, 0x24, 0, 0);
                }
            } else {
                self.refresh_rows(ui, -1);
            }
        }
        self.update_dirty(ui, id, state);
    }

    /// The cancel button lit (`found`) or greyed.
    fn cancel_lit(&self, ui: &mut Ui, lit: bool) {
        text_colour(ui, self.c.cancel_text, if lit { IDLE } else { GREY });
        with_wire(ui, self.c.cancel_button, move |w| {
            w.use_colour = !lit;
            if let Some(b) = w.button.as_mut() {
                b.state = (b.state & 0xfb) | if lit { 4 } else { 0 };
            }
        });
    }

    /// `UpdateDirty(id, value)`: a pending video mode, or a row that no
    /// longer matches its snapshot, makes the page dirty and lights the
    /// cancel button.
    pub(super) fn update_dirty(&mut self, ui: &mut Ui, id: i32, value: f32) {
        if self.lists.seed_mode {
            return;
        }
        let mut found = self.cur_width != self.sel_width || self.cur32 != self.sel32;
        let mut row = PrefOption::default();
        for index in 0..OPTION_ROWS {
            if found {
                break;
            }
            if let Some(page_row) = self.page_row(index) {
                row = page_row;
            }
            if row.header {
                continue;
            }
            if row.slider {
                if row.id == 0x536 {
                    continue;
                }
                let scroll = property(ui, self.c.opt_scroll[index], Property::GetScrollValue);
                #[allow(clippy::cast_possible_truncation)]
                let scroll = scroll as u32;
                let snapshot = trunc_to_i32(f64::from(self.snapshot[index]));
                if snapshot != trunc_to_i32(f64::from(scroll)) {
                    found = true;
                }
                continue;
            }
            let toggle = self.c.opt_toggle[index];
            if !toggle.is_some_and(|t| ui.node(t).is_some_and(|n| n.flags & VISIBLE != 0)) {
                continue;
            }
            #[allow(clippy::float_cmp)]
            if row.id == id {
                // The reference marks the row when its snapshot equals the
                // new value.
                if self.snapshot[index] == value {
                    found = true;
                }
                continue;
            }
            let mut state = 0i32;
            property(
                ui,
                self.c.opt_toggle[index],
                Property::GetToggleState(&mut state),
            );
            let on = f64::from(state.cast_unsigned()) > 0.999;
            #[allow(clippy::float_cmp)]
            if (if on { 1.0 } else { 0.0 }) != self.snapshot[index] {
                found = true;
            }
        }
        self.dirty = found;
        self.cancel_lit(ui, found);
    }

    /// `Revert(apply)`: every row that moved away from its snapshot goes
    /// back (with `apply` the controls follow and the row is passed on);
    /// the preview sounds stop.
    pub(super) fn revert(&mut self, ui: &mut Ui, apply: bool) {
        if self.lists.seed_mode {
            return;
        }
        let mut row = PrefOption::default();
        for index in 0..OPTION_ROWS {
            if let Some(page_row) = self.page_row(index) {
                row = page_row;
            }
            if row.header {
                continue;
            }
            #[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]
            let at = index as i32;
            if row.slider {
                if row.id == 0x536 {
                    if self.cur_width == self.sel_width && self.cur32 == self.sel32 {
                        continue;
                    }
                    for mode in 0..MODE_COUNT {
                        if !self.mode_avail[mode] || self.modes[mode].width != self.cur_width {
                            continue;
                        }
                        if self.cur32 != (self.modes[mode].bpp == 0x20) {
                            continue;
                        }
                        let cycle = self.cycle_index[mode];
                        if apply {
                            property(ui, self.c.video_mode_cycle, Property::ScrollValue(cycle));
                            self.set_slider_option(ui, 0x536, cycle, at);
                        } else {
                            self.set_slider_option(ui, 0x536, cycle, -1);
                        }
                    }
                    continue;
                }
                let scroll = property(ui, self.c.opt_scroll[index], Property::GetScrollValue);
                #[allow(clippy::cast_possible_truncation)]
                let scroll = scroll as u32;
                #[allow(clippy::float_cmp)]
                if f64::from(scroll) == f64::from(self.snapshot[index]) {
                    continue;
                }
                let restored = trunc_to_i32(f64::from(self.snapshot[index]));
                if apply {
                    property(
                        ui,
                        self.c.opt_scroll[index],
                        Property::ScrollValue(restored),
                    );
                    self.set_slider_option(ui, row.id, restored, at);
                } else {
                    self.set_slider_option(ui, row.id, restored, -1);
                }
                continue;
            }
            let text = self.c.opt_toggle_text[index];
            if !text.is_some_and(|t| ui.node(t).is_some_and(|n| n.flags & VISIBLE != 0)) {
                continue;
            }
            // Below 0.999 (or unordered) is off; the button and the option
            // get the opposite.
            let on = f64::from(self.snapshot[index]) >= 0.999;
            let state = i32::from(!on);
            property_other(ui, self.c.opt_toggle[index], 0x30, usize::from(!on), 0);
            self.set_toggle_option(ui, row.id, state, if apply { at } else { -1 });
        }
        for slot in PREVIEW_SLOTS {
            ui.services.stop_ui_sound_slot(slot);
        }
    }

    // ---- the video mode ----------------------------------------------------

    /// `FindVideoMode`: the first device mode at least as wide as 4:3 of
    /// that width and height (0 for any) and bits per pixel (`bpp` above 0,
    /// else `out_bpp`), its size.
    pub(super) fn device_mode_size(
        &self,
        width: i32,
        height: i32,
        bpp: i32,
        out_bpp: i32,
    ) -> Option<(i32, i32)> {
        self.ctx
            .device_modes
            .iter()
            .find(|m| {
                !m.unknown_format
                    && (width == 0 || width == m.width)
                    && (height == 0 || height == m.height)
                    && (if bpp > 0 {
                        bpp == m.bpp
                    } else {
                        out_bpp == m.bpp
                    })
                    && m.width * 3 >= m.height * 4
            })
            .map(|m| (m.width, m.height))
            .filter(|&(w, h)| w != 0 && h != 0)
    }

    /// `TryApplyVideoMode(width, b32)`: the current mode noted, the mode of
    /// that width and depth asked of the renderer (the menu's room
    /// letterbox reset first), and ten seconds to keep it; false when the
    /// device has no such mode.
    pub(super) fn try_apply_video_mode(&mut self, width: i32, b32: bool) -> bool {
        let display = self.ctx.display;
        self.cur_width = display.width;
        self.cur32 = display.color_bpp == 0x20;
        let bpp = if b32 { 0x20 } else { 0x10 };
        let mut size = (0, 0);
        for index in 0..MODE_COUNT {
            let m = self.modes[index];
            if !self.mode_avail[index] || m.width != width || m.bpp != bpp {
                continue;
            }
            size = self
                .device_mode_size(m.width, m.height, -1, bpp)
                .unwrap_or((0, 0));
            if !self.in_game {
                self.changes.reset_room_letterbox = true;
            }
        }
        if size.0 == 0 || size.1 == 0 {
            return false;
        }
        let mode = super::DisplayMode {
            width: size.0,
            height: size.1,
            color_bpp: bpp,
        };
        self.ctx.display = mode;
        self.changes.video_modes.push(mode);
        self.confirm_countdown = 10.0;
        true
    }

    /// `Update`'s tail: the video mode's confirm countdown; at 0 the
    /// changes are cancelled.
    pub(super) fn count_down(&mut self, ui: &mut Ui, dt: f64) {
        if !self.video_confirm {
            return;
        }
        self.confirm_countdown -= dt;
        let left = self.confirm_countdown;
        if self.confirm_countdown <= 0.0 {
            self.cancel_changes(ui);
            return;
        }
        set_text(ui, self.c.dialog_text[2], &wide(&format_f(left, 0)));
    }

    // ---- the dialogs -------------------------------------------------------

    /// The dialog's eight controls hidden.
    fn hide_dialog(&self, ui: &mut Ui) {
        let c = &self.c;
        for w in [
            c.dialog_text[0],
            c.dialog_text[1],
            c.dialog_text[2],
            c.dialog_button_text[0],
            c.dialog_button_text[1],
            c.overwrite_button,
            c.dialog_cancel_button,
            c.set_key_frame,
        ] {
            hide(ui, w);
        }
    }

    /// `ShowKeyDialog`: the frame over the hidden rows, both buttons, the
    /// first line, and the other two while a video mode or a key waits.
    pub(super) fn show_key_dialog(&mut self, ui: &mut Ui) {
        let c = self.c.clone();
        set_text_ids(ui, c.dialog_button_text[0], 0x5e8);
        set_text_ids(ui, c.dialog_button_text[1], 0x2148);
        show(ui, c.set_key_frame);
        self.set_rows_hidden(ui, true);
        for w in [
            c.overwrite_button,
            c.dialog_cancel_button,
            c.dialog_button_text[0],
            c.dialog_button_text[1],
            c.dialog_text[0],
        ] {
            show(ui, w);
        }
        if self.video_confirm || self.key_capture {
            show(ui, c.dialog_text[1]);
            show(ui, c.dialog_text[2]);
        }
    }

    /// `CloseKeyDialogRestoreRows`.
    fn close_key_dialog(&mut self, ui: &mut Ui) {
        self.hide_dialog(ui);
        self.set_rows_hidden(ui, false);
        let c = self.c.clone();
        for i in 0..KEY_ROWS {
            show(ui, c.key_btn_rows[i]);
            show(ui, c.key_alt_btn_rows[i]);
            show(ui, c.static_rows[i]);
        }
        show(ui, c.key_btn_rows[0]);
    }

    /// `HideVideoConfirmDialog`.
    fn hide_video_confirm_dialog(&mut self, ui: &mut Ui) {
        self.hide_dialog(ui);
        self.set_rows_hidden(ui, false);
        for t in self.c.opt_text {
            property_other(ui, t, 0x24, 1, 0);
        }
    }

    /// `ShowConfirmDialog(show)`: "apply changes?" (a pending video mode
    /// tried first), or the dialog hidden and the rows back.
    pub(super) fn show_confirm_dialog(&mut self, ui: &mut Ui, show_it: bool) {
        if self.creating {
            return;
        }
        self.confirm_mode = show_it;
        if !show_it {
            self.hide_dialog(ui);
            self.set_rows_hidden(ui, false);
            return;
        }
        if self.cur_width != self.sel_width || self.cur32 != self.sel32 {
            if self.try_apply_video_mode(self.sel_width, self.sel32) {
                self.video_confirm = true;
                let text = ids_text(ui, 0x779);
                with_text(ui, self.c.dialog_text[1], |t, ui, id| {
                    t.set_text(ui, id, Some(&text));
                });
                hide(ui, self.c.credits_text);
            } else {
                self.refresh_rows(ui, 0x536);
            }
        }
        let text = ids_text(ui, 0x778);
        with_text(ui, self.c.dialog_text[0], |t, ui, id| {
            t.set_text(ui, id, Some(&text));
        });
        self.show_key_dialog(ui);
        set_text_ids(ui, self.c.dialog_button_text[0], 0x4dc);
        set_text_ids(ui, self.c.dialog_button_text[1], 0x4dd);
    }

    /// `LoadUserKeyMapIni(EnsureUserKeyMapPath())`, then the base map's
    /// keys when it loads no section (`GetKeyMapIniRelPath`).
    fn reload_user_keymap(&mut self, ui: &mut Ui) {
        if self.ctx.keymap.load_user(self.ctx.user_keymap.as_deref()) < 1 {
            self.load_default_keymap(ui);
        }
        self.changes.client = true;
    }

    /// `LoadUserKeyMapIni(GetKeyMapIniRelPath())`: the base map's keys.
    fn load_default_keymap(&mut self, ui: &mut Ui) {
        let text = ui.services.data_file(KEY_MAP_PATH.as_bytes());
        self.ctx.keymap.load_user(text.as_deref());
        self.changes.client = true;
    }

    fn key_scroll_value(&self, ui: &mut Ui) -> i32 {
        #[allow(clippy::cast_possible_truncation)]
        let v = property(ui, self.c.key_scroll, Property::GetScrollValue) as i32;
        v
    }

    /// The key list read again and the rows filled from the bar's row.
    fn reload_key_rows(&mut self, ui: &mut Ui) {
        self.load_key_list(ui);
        let first = self.key_scroll_value(ui);
        self.fill_key_rows(ui, first);
    }

    /// `MarkKeyMapDirtyAndReload`.
    fn mark_key_map_dirty(&mut self, ui: &mut Ui) {
        self.dirty = true;
        text_colour(ui, self.c.cancel_text, IDLE);
        with_wire(ui, self.c.cancel_button, move |w| {
            w.use_colour = false;
            if let Some(b) = w.button.as_mut() {
                b.state |= 4;
            }
        });
        self.reload_key_rows(ui);
    }

    /// The page made clean: the cancel button greyed.
    fn clean(&mut self, ui: &mut Ui) {
        self.dirty = false;
        self.cancel_lit(ui, false);
    }

    /// `CancelChanges`: the page's edits dropped (the key map read again,
    /// or a tried video mode undone and the rows reverted), then the
    /// requested page.
    pub(super) fn cancel_changes(&mut self, ui: &mut Ui) {
        if self.cur_page == 0 {
            self.reload_user_keymap(ui);
            self.reload_key_rows(ui);
        } else {
            if self.video_confirm {
                let (width, b32) = (self.cur_width, self.cur32);
                self.try_apply_video_mode(width, b32);
                self.sel32 = self.cur32;
                self.video_confirm = false;
                self.sel_width = self.cur_width;
                self.refresh_rows(ui, 0x536);
            }
            self.revert(ui, true);
        }
        self.clean(ui);
        self.show_confirm_dialog(ui, false);
        self.leave_current_page(ui);
        if !self.dirty {
            self.goto_requested_page(ui);
        }
    }

    /// `SaveUserKeyMapIni(EnsureUserKeyMapPath())`: the player's file
    /// written by the client (in text mode) and read back from here on.
    fn save_user_keymap(&mut self) {
        let bytes = text_mode_write(&self.ctx.keymap.user_text());
        self.ctx.user_keymap = Some(bytes.clone());
        self.changes.user_keymap = Some(bytes);
    }

    // ---- the messages ------------------------------------------------------

    /// `ShowRowTip(row)`: the row's info text in the rollover.
    fn show_row_tip(&self, ui: &mut Ui, row: usize) {
        let info = if self.cur_page == 0 {
            let first = property(ui, self.c.key_scroll, Property::GetScrollValue);
            // Past the group's rows the reference reads outside its vector
            // (D1288).
            usize::try_from(first)
                .ok()
                .and_then(|f| self.cur_group_rows().get(f + row))
                .map_or(0, |r| r.info_ids)
        } else {
            let Some(entry) = self.page_row(row) else {
                return;
            };
            if self.key_capture || self.video_confirm {
                return;
            }
            entry.info_ids
        };
        if info > 0 {
            ui.rollover_show_ids(info, 0.0, Some(0.2));
        }
    }

    /// Messages 0x46 and 0x25: the hit row's tooltip.
    fn row_tooltips(&self, ui: &mut Ui, source: Option<NodeId>) {
        let c = &self.c;
        if self.cur_page == 0 {
            for i in 0..KEY_ROWS {
                if is(source, c.key_rows[i]) || is(source, c.key_alt_rows[i]) {
                    ui.rollover_show_ids(0x68c, 0.0, Some(0.2));
                } else if is(source, c.command_rows[i]) {
                    self.show_row_tip(ui, i);
                }
            }
        } else if self.cur_page == 1
            && (is(source, c.video_mode_cycle) || is(source, c.video_mode_text))
        {
            for i in 0..OPTION_ROWS {
                if self.lists.interface.get(i).copied().unwrap_or_default().id == 0x536 {
                    self.show_row_tip(ui, i);
                }
            }
        } else {
            for i in 0..OPTION_ROWS {
                if [
                    c.opt_text[i],
                    c.opt_toggle[i],
                    c.opt_toggle_text[i],
                    c.opt_scroll[i],
                    c.small_text[i],
                    c.small_button[i],
                    c.small_button_text[i],
                ]
                .into_iter()
                .any(|w| is(source, w))
                {
                    self.show_row_tip(ui, i);
                }
            }
        }
    }

    /// `SetProperty(msg, source, b)`.
    pub(super) fn message(
        &mut self,
        ui: &mut Ui,
        msg: i32,
        source: Option<NodeId>,
        b: i32,
    ) -> isize {
        if msg == 0x30
            && let Some((row, id)) = self.pending_toggle
            && is(source, self.c.opt_toggle[row])
        {
            // The clicked toggle's new state: the state it had at its
            // click is the other one (D1289).
            self.pending_toggle = None;
            #[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]
            self.set_toggle_option(ui, id, i32::from(b == 0), row as i32);
            return 0;
        }
        if msg == 0x46 || msg == 0x25 {
            self.row_tooltips(ui, source);
        }
        if msg == 0x4f && self.anim < 0.0 {
            return 1;
        }
        if self.flipping {
            return 0;
        }
        if self.confirm_mode {
            return self.confirm_dialog_click(ui, msg, source);
        }
        if self.video_confirm {
            return self.video_dialog_click(ui, msg, source);
        }
        if self.key_capture {
            return self.key_dialog_click(ui, msg, source);
        }
        match msg {
            0x3e => {
                self.slider_moved(ui, source, b);
                0
            }
            0x29 => {
                self.slider_released(ui, source);
                0
            }
            0x26 => self.click(ui, source),
            _ => 0,
        }
    }

    /// The "apply changes?" dialog's buttons.
    fn confirm_dialog_click(&mut self, ui: &mut Ui, msg: i32, source: Option<NodeId>) -> isize {
        if msg != 0x26 {
            return 0;
        }
        if is(source, self.c.overwrite_button) {
            if self.cur_page == 0 {
                self.save_user_keymap();
            } else {
                if self.video_confirm {
                    self.cur32 = self.sel32;
                    self.video_confirm = false;
                    self.cur_width = self.sel_width;
                    self.refresh_rows(ui, 0x536);
                }
                self.take_snapshot(ui);
            }
            self.clean(ui);
            self.show_confirm_dialog(ui, false);
            self.leave_current_page(ui);
            if !self.dirty {
                self.goto_requested_page(ui);
            }
            self.save_perf_options_requested = true;
            return 1;
        }
        if is(source, self.c.dialog_cancel_button) {
            self.cancel_changes(ui);
            return 1;
        }
        0
    }

    /// "Keep this video mode?"'s buttons.
    fn video_dialog_click(&mut self, ui: &mut Ui, msg: i32, source: Option<NodeId>) -> isize {
        if msg != 0x26 {
            return 0;
        }
        if is(source, self.c.overwrite_button) {
            self.video_confirm = false;
            self.hide_video_confirm_dialog(ui);
            self.cur_width = self.sel_width;
            self.cur32 = self.sel32;
        } else if is(source, self.c.dialog_cancel_button) {
            let (width, b32) = (self.cur_width, self.cur32);
            self.try_apply_video_mode(width, b32);
            self.video_confirm = false;
            self.hide_video_confirm_dialog(ui);
            self.sel_width = self.cur_width;
            self.sel32 = self.cur32;
        } else {
            return 0;
        }
        self.refresh_rows(ui, 0x536);
        self.update_dirty(ui, -1, -1.0);
        1
    }

    /// The key dialog's buttons: overwrite (the conflicting row's key moves
    /// to the captured row, or the captured key is cleared) or cancel.
    fn key_dialog_click(&mut self, ui: &mut Ui, msg: i32, source: Option<NodeId>) -> isize {
        if msg != 0x26 {
            return 0;
        }
        if is(source, self.c.overwrite_button) {
            let captured = if self.capture_alt {
                self.capture_row.alt
            } else {
                self.capture_row.primary
            };
            if self.conflict {
                let row = self
                    .category_rows(self.conflict_category)
                    .get(usize::try_from(self.conflict_row).unwrap_or(usize::MAX))
                    .copied()
                    .unwrap_or_default();
                let key = if self.conflict_alt {
                    row.alt
                } else {
                    row.primary
                };
                self.ctx.keymap.update_binding(
                    self.capture_row.command_id,
                    binding(key),
                    binding(captured),
                );
                self.ctx.keymap.update_binding(
                    self.conflict_command,
                    KeyBinding::default(),
                    binding(key),
                );
                self.changes.client = true;
                self.end_capture(ui);
                self.mark_key_map_dirty(ui);
                self.conflict = false;
                return 1;
            }
            self.ctx.keymap.update_binding(
                self.capture_row.command_id,
                KeyBinding::default(),
                binding(captured),
            );
            self.changes.client = true;
            self.mark_key_map_dirty(ui);
            self.end_capture(ui);
            return 1;
        }
        if is(source, self.c.dialog_cancel_button) {
            self.end_capture(ui);
            return 1;
        }
        0
    }

    /// The capture ended: `bKeyCapture` cleared, `Win3DRemoveCapture`, the
    /// dialog closed.
    fn end_capture(&mut self, ui: &mut Ui) {
        self.key_capture = false;
        if let Some(w) = self.window {
            ui.remove_capture(w);
        }
        self.close_key_dialog(ui);
    }

    /// Message 0x3e: a scroll bar moved.
    fn slider_moved(&mut self, ui: &mut Ui, source: Option<NodeId>, value: i32) {
        let list = match self.cur_page {
            0 => {
                if is(source, self.c.key_scroll) {
                    self.fill_key_rows(ui, value);
                }
                return;
            }
            1 => self.lists.interface.clone(),
            2 => self.lists.video.clone(),
            3 => self.lists.audio.clone(),
            _ => return,
        };
        for i in 0..OPTION_ROWS {
            if is(source, self.c.opt_scroll[i]) {
                let id = list.get(i).copied().unwrap_or_default().id;
                #[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]
                self.set_slider_option(ui, id, value, i as i32);
            }
        }
        if self.cur_page == 1 && is(source, self.c.video_mode_cycle) {
            let row = self.video_mode_row();
            self.set_slider_option(ui, 0x536, value, row);
        }
    }

    /// Message 0x29: a slider released on the audio page stops its
    /// preview.
    fn slider_released(&self, ui: &mut Ui, source: Option<NodeId>) {
        if self.cur_page != 3 {
            return;
        }
        for i in 0..OPTION_ROWS {
            if !is(source, self.c.opt_scroll[i]) {
                continue;
            }
            match self.lists.audio.get(i).copied().unwrap_or_default().id {
                0x581 => ui.services.stop_ui_sound_slot(0x1e),
                0x538 => ui.services.stop_ui_sound_slot(0x1f),
                0x539 => ui.services.stop_ui_sound_slot(0x20),
                _ => {}
            }
        }
    }

    /// Message 0x26: a click, per page, then the column and the close.
    fn click(&mut self, ui: &mut Ui, source: Option<NodeId>) -> isize {
        match self.cur_page {
            0 => self.key_page_click(ui, source),
            1..=3 => self.option_page_click(ui, source),
            4 if is(source, self.c.defaults_button) => self.credits_scroll = 0.0,
            _ => {}
        }
        for page in 0..5 {
            if !is(source, self.c.page_buttons[page]) {
                continue;
            }
            let page = i32::try_from(page).unwrap_or(0);
            if self.cur_page != page {
                self.req_page = page;
                self.leave_current_page(ui);
                if !self.dirty {
                    self.goto_requested_page(ui);
                }
            }
            break;
        }
        if is(source, self.c.close_button) || is(source, self.c.page_buttons[5]) {
            if self.cur_page == 5 {
                return 0;
            }
            self.req_page = 5;
            self.leave_current_page(ui);
            if !self.dirty {
                self.goto_requested_page(ui);
            }
        }
        0
    }

    /// The key map page's click: a group's tab, the defaults, the cancel,
    /// or a row's key button (its capture).
    fn key_page_click(&mut self, ui: &mut Ui, source: Option<NodeId>) {
        for group in 0..3 {
            if is(source, self.c.group_buttons[group]) {
                self.select_group(ui, i32::try_from(group).unwrap_or(0));
            }
        }
        if is(source, self.c.defaults_button) {
            self.load_default_keymap(ui);
            self.mark_key_map_dirty(ui);
        } else if is(source, self.c.cancel_button) {
            self.reload_user_keymap(ui);
            self.clean(ui);
            self.reload_key_rows(ui);
        } else {
            for i in 0..KEY_ROWS {
                #[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]
                let offset = i as i32;
                if is(source, self.c.key_btn_rows[i]) {
                    let first = self.key_scroll_value(ui);
                    self.begin_key_capture(ui, first + offset, false);
                } else if is(source, self.c.key_alt_btn_rows[i]) {
                    let first = self.key_scroll_value(ui);
                    self.begin_key_capture(ui, first + offset, true);
                }
            }
        }
    }

    /// An option page's click: the cancel, the defaults, a toggle, or the
    /// general page's apply button.
    fn option_page_click(&mut self, ui: &mut Ui, source: Option<NodeId>) {
        let list = match self.cur_page {
            1 => self.lists.interface.clone(),
            2 => self.lists.video.clone(),
            _ => self.lists.audio.clone(),
        };
        if is(source, self.c.cancel_button) {
            self.revert(ui, true);
            self.clean(ui);
        } else if is(source, self.c.defaults_button) {
            self.defaults(ui, &list);
        } else {
            for i in 0..OPTION_ROWS {
                let id = list.get(i).copied().unwrap_or_default().id;
                #[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]
                let row = i as i32;
                if is(source, self.c.opt_toggle[i]) {
                    let toggle = self.c.opt_toggle[i];
                    if toggle.is_some_and(|t| ui.node(t).is_some_and(|n| n.widget().is_none())) {
                        // The toggle's own activation tells the window: its
                        // state is read when it tells its flip (D1289).
                        self.pending_toggle = Some((i, id));
                        continue;
                    }
                    let mut value = 0;
                    property(ui, toggle, Property::GetToggleState(&mut value));
                    self.set_toggle_option(ui, id, value, row);
                } else if self.cur_page == 1 && is(source, self.c.small_button[i]) {
                    self.set_toggle_option(ui, id, 0, row);
                }
            }
        }
    }

    /// `ApplyPercent(percent)`: every row of the three sections with a
    /// default (`OptionsA`, `OptionsB`, `OptionsC` in that order) takes it,
    /// sliders through `SetSliderOption` and toggles through
    /// `SetToggleOption`, both with row -1; then the graphics preset takes
    /// `percent` (-1: `default_graphics`' applied value in hundredths).
    pub(super) fn apply_percent(&mut self, ui: &mut Ui, percent: i32) {
        for section in 0..3 {
            let mut index = 0;
            loop {
                let list = match section {
                    0 => &self.lists.interface,
                    1 => &self.lists.audio,
                    _ => &self.lists.video,
                };
                // The size is read again every pass.
                let Some(entry) = list.get(index).copied() else {
                    break;
                };
                index += 1;
                if entry.default == -1 {
                    continue;
                }
                if entry.slider {
                    self.set_slider_option(ui, entry.id, entry.default, -1);
                } else {
                    self.set_toggle_option(ui, entry.id, entry.default, -1);
                }
            }
        }
        let percent = if percent == -1 {
            let graphics = self.ctx.perf.applied(b"default_graphics").unwrap_or(0.0);
            trunc_to_i32(f64::from(graphics) * 100.0)
        } else {
            percent
        };
        self.set_slider_option(ui, 0x767, percent, -1);
    }

    /// The defaults button of an option page: every row's default, the
    /// graphics preset's, and on the general page the device's default
    /// video mode.
    fn defaults(&mut self, ui: &mut Ui, list: &[PrefOption]) {
        for entry in list {
            if entry.header || entry.default == -1 {
                continue;
            }
            if entry.slider {
                self.set_slider_option(ui, entry.id, entry.default, -1);
            } else {
                self.set_toggle_option(ui, entry.id, entry.default, -1);
            }
        }
        // `FindPerfOption("default_graphics")` is not null-tested; the
        // registry always has it.
        let graphics = self.ctx.perf.applied(b"default_graphics").unwrap_or(0.0);
        let preset = trunc_to_i32(f64::from(graphics) * 100.0);
        self.set_slider_option(ui, 0x767, preset, -1);
        if self.cur_page == 1 {
            let megabytes = self.ctx.video_memory >> 20;
            self.refresh_rows(ui, -1);
            let (width, bpp) = if self.ctx.transform_ability != 0 {
                (0x400, 0x20)
            } else if megabytes > 0x10 {
                (0x320, 0x20)
            } else {
                (0x320, 0x10)
            };
            self.sel_width = width;
            let cycle = (0..MODE_COUNT)
                .find(|&m| {
                    self.mode_avail[m] && self.modes[m].width == width && self.modes[m].bpp == bpp
                })
                .map_or(0, |m| match self.cycle_index[m] {
                    -1 => 0,
                    c => c,
                });
            let row = self.video_mode_row();
            if row >= 0 {
                property(
                    ui,
                    self.c.video_mode_cycle,
                    Property::ScrollRange(0, self.mode_count - 1),
                );
                property(ui, self.c.video_mode_cycle, Property::ScrollValue(cycle));
                self.set_slider_option(ui, 0x536, cycle, row);
            }
        } else {
            self.refresh_rows(ui, -1);
        }
        self.update_dirty(ui, -1, -1.0);
    }

    // ---- the key binding ---------------------------------------------------

    /// `GetCategoryRows(category)`: groups 0 to 2, none for any other.
    fn category_rows(&self, category: i32) -> &[KeyRow] {
        usize::try_from(category)
            .ok()
            .and_then(|g| self.lists.key_groups.get(g))
            .map_or(&[], Vec::as_slice)
    }

    /// `BeginKeyCapture(row, alt)`: an editable row's capture, the dialog
    /// asking for the key (with the clear button when the row has that
    /// key).
    fn begin_key_capture(&mut self, ui: &mut Ui, row: i32, alt: bool) {
        // Past the group's rows the reference reads outside its vector
        // (D1288).
        let Some(entry) = usize::try_from(row)
            .ok()
            .and_then(|r| self.cur_group_rows().get(r))
            .copied()
        else {
            return;
        };
        if entry.binding_kind == 0 || !entry.editable {
            return;
        }
        self.key_capture = true;
        if let Some(w) = self.window {
            ui.push_capture(w);
        }
        self.capture_row = entry;
        let c = self.c.clone();
        set_text_ids(ui, c.dialog_text[0], 0x5e6);
        set_text_ids(ui, c.dialog_text[1], entry.name_ids.cast_unsigned());
        set_text_ids(ui, c.dialog_button_text[0], 0x698);
        set_text_ids(ui, c.dialog_button_text[1], 0x2148);
        self.set_rows_hidden(ui, true);
        for w in [
            c.set_key_frame,
            c.dialog_text[0],
            c.dialog_text[1],
            c.dialog_cancel_button,
            c.dialog_button_text[1],
        ] {
            show(ui, w);
        }
        self.capture_alt = alt;
        let overwrite = if alt {
            entry.binding_kind == 2
        } else {
            entry.binding_kind != 3
        };
        if overwrite {
            show(ui, c.overwrite_button);
            show(ui, c.dialog_button_text[0]);
        }
    }

    /// `TryBindKey(vk, mods)`: a free key is bound at once; a key another
    /// row has opens the conflict dialog. False for the refused keys.
    fn try_bind_key(&mut self, ui: &mut Ui, vk: i32, mods: u32) -> bool {
        if FORBIDDEN_KEYS.contains(&vk) {
            return false;
        }
        self.conflict_row = -1;
        self.conflict_alt = false;
        for category in 0..4 {
            let rows = self.category_rows(category).to_vec();
            for (index, row) in rows.iter().enumerate() {
                if self.conflict_row != -1 {
                    continue;
                }
                let alt = if vk == row.primary.virtual_key && row.primary.modifiers == mods {
                    false
                } else if vk == row.alt.virtual_key && row.alt.modifiers == mods {
                    true
                } else {
                    continue;
                };
                self.conflict_row = i32::try_from(index).unwrap_or(i32::MAX);
                self.conflict_category = category;
                self.conflict_command = row.command_id;
                self.conflict_alt = alt;
                self.conflict = true;
            }
        }

        if self.conflict_row < 0 {
            let captured = if self.capture_alt {
                self.capture_row.alt
            } else {
                self.capture_row.primary
            };
            self.ctx.keymap.update_binding(
                self.capture_row.command_id,
                KeyBinding {
                    virtual_key: vk,
                    modifiers: mods,
                },
                binding(captured),
            );
            self.changes.client = true;
            self.mark_key_map_dirty(ui);
            self.end_capture(ui);
            return true;
        }

        let c = self.c.clone();
        for i in 0..KEY_ROWS {
            hide(ui, c.key_btn_rows[i]);
            hide(ui, c.key_alt_btn_rows[i]);
            hide(ui, c.static_rows[i]);
        }
        hide(ui, c.key_btn_rows[0]);
        let row = self
            .category_rows(self.conflict_category)
            .get(usize::try_from(self.conflict_row).unwrap_or(usize::MAX))
            .copied()
            .unwrap_or_default();
        let key = if self.conflict_alt {
            row.alt
        } else {
            row.primary
        };
        let catalogs = ui.catalogs.clone();
        let mut name = format_binding_name(
            key.virtual_key,
            key.modifiers,
            &self.ctx.key_names,
            catalogs.as_deref(),
        );
        name.truncate(0xff);
        with_text(ui, c.dialog_text[0], |t, ui, id| {
            t.set_text(ui, id, Some(&name))
        });
        set_text_ids(ui, c.dialog_text[1], 0x5eb);
        set_text_ids(ui, c.dialog_text[2], row.name_ids.cast_unsigned());
        set_text_ids(ui, c.dialog_button_text[0], 0x5e8);
        self.show_key_dialog(ui);
        true
    }

    /// `KeyEvent(key, mods)`: while a key is captured, a key down is bound
    /// (Escape ends the capture, Alt+F4 and 0x2a pass); otherwise Escape
    /// answers the "apply changes?" dialog's cancel or closes the window.
    /// The modifiers are the event's (the key state when it was sent).
    pub(super) fn key_event(&mut self, ui: &mut Ui, key: u32, mods: KeyMods) -> bool {
        let down = mods.0 & KeyMods::DOWN != 0;
        let shift = mods.0 & KeyMods::SHIFT != 0;
        let control = mods.0 & KeyMods::CONTROL != 0;
        let alt = mods.0 & KeyMods::ALT != 0;
        if self.key_capture {
            if !down {
                return false;
            }
            let state = u32::from(shift) | if control { 4 } else { 0 } | if alt { 0x10 } else { 0 };
            if key == 0x73 {
                if state == 0x10 {
                    return false;
                }
            } else {
                if key == 0x2a {
                    return false;
                }
                if key == 0x1b {
                    self.end_capture(ui);
                    return true;
                }
            }
            let modifiers = if shift {
                1
            } else if control {
                4
            } else if alt {
                0x10
            } else {
                0
            };
            self.try_bind_key(ui, key.cast_signed(), modifiers);
            return true;
        }
        if !down || key != 0x1b {
            return false;
        }
        if self.confirm_mode {
            self.cancel_changes(ui);
            return true;
        }
        if self.cur_page != 6 {
            self.req_page = 6;
            self.leave_current_page(ui);
            if !self.dirty {
                self.goto_requested_page(ui);
            }
        }
        for slot in PREVIEW_SLOTS {
            ui.services.stop_ui_sound_slot(slot);
        }
        true
    }

    /// `MouseEvent`: while a key is captured, a press of a button other
    /// than the left is bound; every other event is taken.
    pub(super) fn mouse_event(&mut self, ui: &mut Ui, event: MouseButton) -> bool {
        if !self.key_capture {
            return false;
        }
        if event.field0() == -1 || event.field1() != 2 {
            return true;
        }
        self.try_bind_key(ui, event.field0(), 0)
    }
}
