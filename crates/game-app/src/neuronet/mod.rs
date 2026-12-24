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
use std::cell::RefCell;
use std::rc::Rc;

use crate::chat::control;
use crate::chat::state::ChatHandle;

pub mod arrival_text;
pub mod cargo_bar;
pub mod commodity_by_base;
pub mod confirm;
pub mod dealer_limits;
pub mod equip_stats;
pub mod error;
pub mod exit;
pub mod help;
pub mod inventory;
pub mod knowledge_map;
pub mod load_save;
pub mod mad_lib;
pub mod main_button;
pub mod market;
pub mod mission_message;
pub mod mission_objective;
pub mod mission_vendor;
pub mod navmap;
pub mod network_operation;
pub mod news;
pub mod offer_dialog;
pub mod panel_sources;
pub mod pause;
pub mod player_info;
pub mod prompt;
pub mod repair;
pub mod scanner;
pub mod ship_hardpoints;
pub mod ship_trader;
pub mod ship_view;
pub mod story_star;
pub mod trade;

/// Registers the factory classes (`WINFACTORY<NN_MainButton>`,
/// `WINFACTORY<NN_ArrivalText>`, `WINFACTORY<NN_Repair>`,
/// `WINFACTORY<CargoBarControl>`, `WINFACTORY<NN_ShipTrader>`,
/// `WINFACTORY<ShipViewControl>`, `WINFACTORY<NN_Inventory>`,
/// `WINFACTORY<NN_Dealer>`, `WINFACTORY<NeuroNetStoryStar>`,
/// `WINFACTORY<NN_Help>`, `WINFACTORY<NN_News>`,
/// `WINFACTORY<NN_MissionVendor>` and `WINFACTORY<NN_Error>`).
pub fn register(factory: &mut Factory) {
    main_button::register(factory);
    arrival_text::register(factory);
    repair::register(factory);
    cargo_bar::register(factory);
    ship_trader::register(factory);
    ship_view::register(factory);
    inventory::register(factory);
    story_star::register(factory);
    help::register(factory);
    navmap::register(factory);
    pause::register(factory);
    load_save::register(factory);
    confirm::register(factory);
    exit::register(factory);
    prompt::register(factory);
    crate::intro::server_filter_dialog::register(factory);
    crate::intro::char_create::register(factory);
    error::register(factory);
    network_operation::register(factory);
    offer_dialog::register(factory);
    mission_message::register(factory);
    player_info::register(factory);
    news::register(factory);
    mission_vendor::register(factory);
    mission_objective::register(factory);
    commodity_by_base::register(factory);
    scanner::register(factory);
    trade::register(factory);
}

/// What the panels' windows read when the bar makes them (the client's
/// globals each window's `Create` reads in the reference).
#[derive(Clone, Debug, Default)]
pub struct PanelInputs {
    pub navmap: navmap::NavMapInput,
    /// Kept over the map's windows, as the reference's file statics are.
    pub navmap_statics: navmap::SharedNavMapStatics,
    pub inventory: inventory::InventoryInput,
    pub story_star: story_star::StoryStarInput,
    pub player_info: player_info::PlayerInfoInput,
    pub help: help::HelpInput,
    /// The repair window's (`NN_Repair`, opened by the navigation bar's
    /// repair tab).
    pub repair: repair::RepairInput,
    /// The thread's CRT state, for the navigation map's draws (D1421).
    pub rand: neuron_core::rng::SharedCrtState,
}

/// The bar's [`main_button::PanelMaker`] over shared [`PanelInputs`], which
/// the owner keeps current: the navigation map, the own inventory, the
/// mission log, the player information, the help window and, over the chat,
/// the chat panel. (The group's window is there from the start.)
pub struct SharedPanelMaker(pub Rc<RefCell<PanelInputs>>, pub ChatHandle);

impl main_button::PanelMaker for SharedPanelMaker {
    fn make(&mut self, ui: &mut Ui, panel_id: i32, button: NodeId) -> Option<NodeId> {
        let inputs = self.0.borrow().clone();
        match panel_id {
            0x63 => navmap::make(
                ui,
                button,
                inputs.navmap,
                &inputs.navmap_statics,
                &inputs.rand,
            ),
            0x66 => inventory::open_own(ui, button, &inputs.inventory),
            0x67 => {
                let input = story_star::StoryStarInput {
                    force_mission_log: main_button::force_mission_log(ui),
                    ..inputs.story_star
                };
                story_star::make(ui, button, input)
            }
            0x65 => player_info::make(ui, button, inputs.player_info),
            0x6a => help::make(ui, button, inputs.help),
            control::PANEL_ID => control::make(ui, button, &self.1),
            _ => None,
        }
    }
}

/// `NnSystemShutdown` (`nn_modal.cpp`), which `GF::Destroy`, the space
/// state's `DestroySpaceState` and the client's shutdown call: the bar's
/// `Destroy` (slot 10) and, the field re-read and still set, its deletion,
/// which deletes its children (`WinControl`'s destructor); then
/// `NnArrivalTextDestroy`.
///
/// The client frees the KnowledgeMap and the InfocardMap, runs
/// `StoryStarReset` and makes `NnMissionMessageDestroy` after this, since
/// the maps, the story star and the window's pause are the client's. An
/// open trade window is closed after the bar (its 0xEF02, D1149).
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
    // The trade window's close (0xEF02).
    if let Some(trade) = trade::find(ui) {
        trade::close(ui, trade);
    }
    arrival_text::destroy(ui, arrival_text);
}

#[cfg(test)]
mod frame_tests;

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
