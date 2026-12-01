//! `HUD_Status::Draw` with `RefreshWeaponRows`' colours and
//! `HUD_Target_Base::Draw`.

use neuron_client::ui::control::cursor_ray_inline;
use neuron_client::ui::pulse::palette;
use neuron_client::ui::tree::{DrawHost, NodeId, Property, Ui, VISIBLE};
use neuron_core::math::Vector;

use super::{Status, StatusInput};

/// Slot 4 (`HitTest`) of a row's text.
fn hit(ui: &mut Ui, node: Option<NodeId>, ray: Vector) -> bool {
    node.is_some_and(|n| ui.with_widget(n, false, |w, ui| w.hit_test(ui, n, ray)))
}

impl Status {
    /// `RefreshWeaponRows`: the list rebuilt and the top row clamped, then
    /// up to ten shown rows from the top coloured: the idle cyan, green
    /// while the launcher is active, pulsed round that while the cursor's
    /// ray hits one of the row's three texts (number, name, ammo) and the
    /// mouse may pick. The three texts take the colour as their override
    /// (property 0x33 with 1).
    pub(super) fn refresh_weapon_rows(&mut self, ui: &mut Ui, input: &StatusInput) {
        self.rebuild_and_clamp(input);
        let ray = cursor_ray_inline(ui);
        let top = usize::try_from(self.weapon_top_row).unwrap_or(usize::MAX);
        for (slot, weapon) in self.weapons.iter().skip(top).take(10).enumerate() {
            let texts = [
                self.weapon_number_text[slot],
                self.weapon_text[slot],
                self.ammo_text[slot],
            ];
            let mut colour = if weapon.active {
                palette::GREEN
            } else {
                palette::IDLE
            };
            if texts.into_iter().any(|t| hit(ui, t, ray))
                && !crate::hud::contact_list::mouse_pick_blocked(ui)
            {
                colour = ui.pulse.blend_from(colour);
            }
            for t in texts.into_iter().flatten() {
                ui.property(t, Property::Colour(colour.to_le_bytes(), true));
            }
        }
    }
}

/// What `Draw` reads of the panel before the rows' refresh.
#[derive(Clone, Copy, Debug)]
pub(super) struct DrawParts {
    pub mover_active: bool,
    pub scaler_active: bool,
    pub loot_button: Option<NodeId>,
    pub view_panel: Option<NodeId>,
}

impl DrawParts {
    pub(super) fn of(state: &Status) -> Self {
        Self {
            mover_active: state.mover.active,
            scaler_active: state.scaler.active,
            loot_button: state.loot_button,
            view_panel: state.view_panel,
        }
    }
}

/// `HUD_Status::Draw` (the space state's initialisation gate aside, D1286):
/// nothing behind the letterbox; while either animation runs the loot
/// button draws when shown, and while the scaler runs only the background
/// draws; otherwise the rows are coloured and `HUD_Target_Base::Draw`
/// draws the shown children in order (with the cursor drawn, a player
/// ship and no letterbox; its `Slot14` and `Slot39` do nothing here).
pub(super) fn draw(
    state: DrawParts,
    ui: &mut Ui,
    id: NodeId,
    host: &mut dyn DrawHost,
    refresh: impl FnOnce(&mut Ui),
) {
    if ui.services.letterbox_visible() {
        return;
    }
    let animating = state.mover_active || state.scaler_active;
    if animating
        && let Some(loot) = state.loot_button
        && ui.node(loot).is_some_and(|n| n.flags & VISIBLE != 0)
    {
        ui.draw_node(loot, host);
    }
    if state.scaler_active {
        if let Some(panel) = state.view_panel {
            ui.draw_node(panel, host);
        }
        return;
    }
    refresh(ui);
    if !crate::hud::target_base_hit_gate(ui) {
        return;
    }
    for child in ui.children(id) {
        if ui.node(child).is_some_and(|n| n.flags & VISIBLE != 0) {
            ui.draw_node(child, host);
        }
    }
}
