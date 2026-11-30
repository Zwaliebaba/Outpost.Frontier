//! The NeuroNet windows: the ones the client makes on entering space
//! (`nn_modal.cpp`, `nn_main_button.cpp`), the NeuroNet bar
//! ([`main_button`], "NN_MainButton") and the arrival caption
//! ([`arrival_text`], "NN_ArrivalText"); the base's repair window
//! ([`repair`], "NN_Repair") and the hold bar its rows use
//! ([`cargo_bar`], "CargoBarControl"); the base's ship dealer
//! ([`ship_trader`], "NN_ShipTrader") and the 3D ship view it shows
//! ([`ship_view`], "ShipViewControl"); the inventory and the commodity and
//! equipment dealers ([`inventory`], "NN_Inventory" and "NN_Dealer") over
//! the base's market ([`market`]).
//!
//! The reference keeps each window in a field (`G_NnMainButton`,
//! `G_NnArrivalText`) that the window's constructor sets and its destructor
//! clears. Here the caller holds the node in an `Option<NodeId>`; a node
//! that has been deleted no longer answers as the window, which is the
//! cleared field.

use neuron_client::ui::factory::Factory;
use neuron_client::ui::tree::{NodeId, Ui};

pub mod arrival_text;
pub mod cargo_bar;
pub mod inventory;
pub mod main_button;
pub mod market;
pub mod player_info;
pub mod repair;
pub mod ship_trader;
pub mod ship_view;

/// Registers the factory classes (`WINFACTORY<NN_MainButton>`,
/// `WINFACTORY<NN_ArrivalText>`, `WINFACTORY<NN_Repair>`,
/// `WINFACTORY<CargoBarControl>`, `WINFACTORY<NN_ShipTrader>`,
/// `WINFACTORY<ShipViewControl>`, `WINFACTORY<NN_Inventory>` and
/// `WINFACTORY<NN_Dealer>`).
pub fn register(factory: &mut Factory) {
    main_button::register(factory);
    arrival_text::register(factory);
    repair::register(factory);
    cargo_bar::register(factory);
    ship_trader::register(factory);
    ship_view::register(factory);
    inventory::register(factory);
    player_info::register(factory);
}

/// `NnSystemShutdown` (`nn_modal.cpp`), which `GF::Destroy`, the space
/// state's `DestroySpaceState` and the client's shutdown call: the bar's
/// `Destroy` (slot 10) and, the field re-read and still set, its deletion,
/// which deletes its children (`WinControl`'s destructor); then
/// `NnArrivalTextDestroy`.
///
/// Left out (D1149, the subsystems that come with P5.10's NeuroNet
/// panels): the trade window's `SetProperty(0xef02, 0, 0)`, the
/// KnowledgeMap and InfocardMap frees, `StoryStarReset` and
/// `NnMissionMessageDestroy`. None of them has a window here yet.
pub fn system_shutdown(
    ui: &mut Ui,
    main_button: &mut Option<NodeId>,
    arrival_text: &mut Option<NodeId>,
) {
    if let Some(id) = *main_button
        && main_button::exists(ui, Some(id))
    {
        ui.destroy(id);
        if ui.contains(id) {
            for child in ui.children(id) {
                ui.delete_tree(child);
            }
            ui.delete(id);
        }
    }
    *main_button = None;
    arrival_text::destroy(ui, arrival_text);
}

#[cfg(test)]
mod tests {
    use super::*;
    use neuron_client::ui::widescreen::Surface;

    #[test]
    fn shutdown_deletes_the_bar_and_the_caption() {
        let mut ui = Ui::new(Surface::new(1024, 768));
        register(&mut ui.factory);
        let mut bar = None;
        main_button::system_init(&mut ui, &mut bar, true, true);
        let id = bar.expect("the bar");
        let children = ui.children(id);
        assert!(!children.is_empty());
        let mut caption = None;
        arrival_text::ensure(&mut ui, &mut caption);
        let caption_id = caption.expect("the caption");
        system_shutdown(&mut ui, &mut bar, &mut caption);
        assert_eq!((bar, caption), (None, None));
        assert!(!ui.contains(id) && !ui.contains(caption_id));
        assert!(children.iter().all(|&c| !ui.contains(c)));
        // A second shutdown finds nothing to do, and the next
        // NnSystemInit makes a fresh bar.
        system_shutdown(&mut ui, &mut bar, &mut caption);
        main_button::system_init(&mut ui, &mut bar, true, true);
        assert!(main_button::exists(&ui, bar));
    }
}
